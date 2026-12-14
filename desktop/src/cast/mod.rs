//! Play on TVs and speakers: Google Cast and UPnP/DLNA renderers (with Yamaha MusicCast
//! extras), like the phone app. Each connection runs on its own thread; the UI sends commands
//! and reads a shared status.

pub mod gcast;
pub mod server;
pub mod upnp;
pub mod yxc;

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::jobs::Wake;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Dlna(upnp::Renderer),
    Gcast { ip: IpAddr, port: u16, model: String, group: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: Kind,
}

impl Device {
    pub fn is_gcast(&self) -> bool {
        matches!(self.kind, Kind::Gcast { .. })
    }
    pub fn subtitle(&self) -> String {
        match &self.kind {
            Kind::Gcast { model, group: true, .. } => format!("Google Cast group · {model}"),
            Kind::Gcast { model, .. } => format!("Google Cast · {model}"),
            Kind::Dlna(r) => {
                let what = [r.manufacturer.clone(), r.model.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ");
                if r.yxc.is_some() { format!("DLNA · MusicCast · {what}") } else { format!("DLNA · {what}") }
            }
        }
    }
    pub fn ip(&self) -> Option<IpAddr> {
        match &self.kind {
            Kind::Gcast { ip, .. } => Some(*ip),
            Kind::Dlna(r) => {
                let s = r.location.split("://").nth(1)?.split(['/', ':']).next()?;
                s.parse().ok()
            }
        }
    }
    pub fn yxc(&self) -> Option<&str> {
        match &self.kind {
            Kind::Dlna(r) => r.yxc.as_deref(),
            _ => None,
        }
    }
}

/// Finds Cast devices (mDNS) and DLNA renderers (SSDP) on the network, in parallel.
pub fn discover(wait: Duration) -> Vec<Device> {
    let gc = std::thread::spawn(move || {
        let mut out = Vec::new();
        let Ok(d) = mdns_sd::ServiceDaemon::new() else { return out };
        let Ok(rx) = d.browse("_googlecast._tcp.local.") else { return out };
        let until = Instant::now() + wait;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                    let Some(ip) = info.get_addresses_v4().into_iter().next().copied() else { continue };
                    let name = info.get_property_val_str("fn").unwrap_or("Chromecast").to_owned();
                    let model = info.get_property_val_str("md").unwrap_or("Chromecast").to_owned();
                    let id = info.get_property_val_str("id").map(str::to_owned).unwrap_or_else(|| info.get_fullname().to_owned());
                    let group = model.contains("Group") || info.get_property_val_str("ca").and_then(|c| c.parse::<u32>().ok()).is_some_and(|c| c & 32 != 0);
                    let dev = Device { id: format!("gc:{id}"), name, kind: Kind::Gcast { ip: IpAddr::V4(ip), port: info.get_port(), model, group } };
                    if !out.iter().any(|x: &Device| x.id == dev.id) {
                        out.push(dev);
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let _ = d.shutdown();
        out
    });
    let dl = std::thread::spawn(move || {
        let locs = upnp::search(wait.min(Duration::from_secs(4)));
        let handles: Vec<_> = locs.into_iter().map(|l| std::thread::spawn(move || upnp::describe(&l))).collect();
        let mut out: Vec<Device> = Vec::new();
        for h in handles {
            if let Ok(Some(r)) = h.join()
                && !out.iter().any(|d| d.id == r.udn)
            {
                // Google Cast TVs also announce DLNA; the Cast entry is the better one.
                out.push(Device { id: r.udn.clone(), name: r.name.clone(), kind: Kind::Dlna(r) });
            }
        }
        out
    });
    let mut all = gc.join().unwrap_or_default();
    for d in dl.join().unwrap_or_default() {
        if !all.iter().any(|g| g.name == d.name && g.is_gcast()) {
            all.push(d);
        }
    }
    all.sort_by_key(|d| (!d.is_gcast(), d.name.to_lowercase()));
    all
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Connecting,
    Buffering,
    Playing,
    Paused,
    Idle,
    Error,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub state: State,
    pub position: f64,
    /// When `position` was read (to move the clock between polls).
    pub at: Option<Instant>,
    pub duration: f64,
    /// 0–1
    pub volume: f32,
    pub error: Option<String>,
    /// Bumped each time a song plays to its end.
    pub finished: u64,
    /// The TV screen app couldn't start; Google's standard screen is used.
    pub note: Option<String>,
    /// The connection is over (error or the device went away).
    pub ended: bool,
}

impl Status {
    pub fn now_position(&self) -> f64 {
        let p = match (self.state, self.at) {
            (State::Playing, Some(at)) => self.position + at.elapsed().as_secs_f64(),
            _ => self.position,
        };
        if self.duration > 0.0 { p.min(self.duration) } else { p }
    }
}

#[derive(Clone, Debug)]
pub struct LoadReq {
    pub url: String,
    pub mime: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub art: Option<String>,
    pub duration: f64,
    pub start: f64,
    pub autoplay: bool,
    /// Aura TV screen data (palette, quality, lyrics, next).
    pub custom: Value,
}

pub enum Cmd {
    Load(Box<LoadReq>),
    Play,
    Pause,
    Seek(f64),
    Volume(f32),
    /// A message for Aura's TV screen (e.g. lyrics that arrived late).
    Aura(Value),
    Stop,
}

pub struct Session {
    tx: Sender<Cmd>,
    pub status: Arc<Mutex<Status>>,
    pub device: Device,
    alive: Arc<AtomicBool>,
}

impl Session {
    pub fn start(device: Device, tv_app: String, wake: Wake) -> Self {
        let (tx, rx) = unbounded();
        let status = Arc::new(Mutex::new(Status { volume: 0.5, ..Default::default() }));
        let alive = Arc::new(AtomicBool::new(true));
        let (st, al, dev) = (status.clone(), alive.clone(), device.clone());
        std::thread::Builder::new()
            .name("aura-cast".into())
            .spawn(move || {
                let r = match &dev.kind {
                    Kind::Gcast { ip, port, .. } => run_gcast(*ip, *port, &tv_app, &rx, &st, &al, &wake),
                    Kind::Dlna(r) => run_dlna(r, &rx, &st, &al, &wake),
                };
                let mut s = st.lock();
                s.ended = true;
                if let Err(e) = r {
                    crate::log::line(format!("cast to {} ended: {e}", dev.name));
                    s.state = State::Error;
                    s.error = Some(format!("{}: {e}", dev.name));
                }
                drop(s);
                wake.wake();
            })
            .ok();
        Session { tx, status, device, alive }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    pub fn status(&self) -> Status {
        self.status.lock().clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        self.alive.store(false, Ordering::SeqCst);
    }
}

fn set(st: &Mutex<Status>, wake: &Wake, f: impl FnOnce(&mut Status)) {
    f(&mut st.lock());
    wake.wake();
}

/// Takes the waiting commands, keeping only the last of a run of volume / seek changes
/// (dragging a slider sends dozens).
fn pending(rx: &Receiver<Cmd>) -> Vec<Cmd> {
    let all: Vec<Cmd> = rx.try_iter().collect();
    let n = all.len();
    let mut out = Vec::with_capacity(n);
    let mut it = all.into_iter().peekable();
    while let Some(c) = it.next() {
        let superseded = match (&c, it.peek()) {
            (Cmd::Volume(_), Some(Cmd::Volume(_))) | (Cmd::Seek(_), Some(Cmd::Seek(_))) => true,
            _ => false,
        };
        if !superseded {
            out.push(c);
        }
    }
    out
}

/* ───────────── Google Cast ───────────── */

fn run_gcast(ip: IpAddr, port: u16, tv_app: &str, rx: &Receiver<Cmd>, st: &Mutex<Status>, alive: &AtomicBool, wake: &Wake) -> Result<(), String> {
    let mut c = gcast::Conn::open(ip, port)?;
    let mut app = if tv_app.trim().is_empty() { gcast::DEFAULT_APP.to_owned() } else { tv_app.trim().to_uppercase() };
    let (transport, level) = match c.launch(&app) {
        Ok(t) => t,
        Err(e) if app != gcast::DEFAULT_APP => {
            set(st, wake, |s| s.note = Some(format!("Aura's TV screen didn't open ({e}) — using the standard screen")));
            app = gcast::DEFAULT_APP.to_owned();
            c.launch(&app)?
        }
        Err(e) => return Err(e),
    };
    set(st, wake, |s| {
        s.state = State::Idle;
        if let Some(l) = level {
            s.volume = l as f32;
        }
    });
    let _ = c.receiver(json!({ "type": "GET_STATUS" }));
    let mut session: Option<u64> = None;
    let mut loaded_url = String::new();
    let mut counted_end = false;
    let mut saw_playing = false;
    let mut last_poll = Instant::now();
    while alive.load(Ordering::SeqCst) {
        // Commands from the app.
        for cmd in pending(rx) {
            match cmd {
                Cmd::Load(r) => {
                    let mut media = json!({
                        "contentId": r.url,
                        "contentType": r.mime,
                        "streamType": "BUFFERED",
                        "metadata": { "metadataType": 3, "title": r.title, "artist": r.artist },
                        "customData": r.custom,
                    });
                    if let Some(a) = &r.album {
                        media["metadata"]["albumName"] = json!(a);
                    }
                    if let Some(a) = &r.art {
                        media["metadata"]["images"] = json!([{ "url": a }]);
                    }
                    if r.duration > 0.0 {
                        media["duration"] = json!(r.duration);
                    }
                    c.media(&transport, json!({ "type": "LOAD", "media": media, "autoplay": r.autoplay, "currentTime": r.start, "customData": r.custom }))?;
                    loaded_url = r.url.clone();
                    counted_end = false;
                    saw_playing = false;
                    set(st, wake, |s| {
                        s.state = State::Buffering;
                        s.position = r.start;
                        s.at = None;
                        s.duration = r.duration;
                        s.error = None;
                    });
                }
                Cmd::Play | Cmd::Pause if session.is_none() => {}
                Cmd::Play => {
                    let _ = c.media(&transport, json!({ "type": "PLAY", "mediaSessionId": session }));
                }
                Cmd::Pause => {
                    let _ = c.media(&transport, json!({ "type": "PAUSE", "mediaSessionId": session }));
                }
                Cmd::Seek(t) => {
                    if session.is_some() {
                        let _ = c.media(&transport, json!({ "type": "SEEK", "mediaSessionId": session, "currentTime": t }));
                        set(st, wake, |s| {
                            s.position = t;
                            s.at = Some(Instant::now());
                        });
                    }
                }
                Cmd::Volume(v) => {
                    let _ = c.receiver(json!({ "type": "SET_VOLUME", "volume": { "level": v.clamp(0.0, 1.0) } }));
                    set(st, wake, |s| s.volume = v);
                }
                Cmd::Aura(v) => {
                    if app != gcast::DEFAULT_APP {
                        let _ = c.send(&transport, gcast::NS_AURA, &v);
                    }
                }
                Cmd::Stop => {
                    let _ = c.receiver(json!({ "type": "STOP" }));
                    return Ok(());
                }
            }
        }
        // News from the device.
        for m in c.poll()? {
            let v: Value = serde_json::from_str(&m.payload).unwrap_or(Value::Null);
            if m.ns == gcast::ns_receiver() && v["type"] == "RECEIVER_STATUS" {
                if let Some(level) = v["status"]["volume"]["level"].as_f64() {
                    set(st, wake, |s| s.volume = level as f32);
                }
                let running = v["status"]["applications"].as_array().is_some_and(|a| a.iter().any(|x| x["appId"] == app.as_str()));
                if !running && v["status"]["applications"].is_array() {
                    return Err("the TV closed Aura".into());
                }
            }
            if m.ns == gcast::ns_media() {
                match v["type"].as_str() {
                    Some("MEDIA_STATUS") => {
                        for ms in v["status"].as_array().into_iter().flatten() {
                            if let Some(id) = ms["mediaSessionId"].as_u64() {
                                session = Some(id);
                            }
                            let content = ms["media"]["contentId"].as_str();
                            if content.is_some_and(|c| c != loaded_url) {
                                continue; // an older song still reporting
                            }
                            let state = ms["playerState"].as_str().unwrap_or("");
                            if state == "PLAYING" {
                                saw_playing = true;
                            }
                            let finished = state == "IDLE" && ms["idleReason"] == "FINISHED" && saw_playing && !counted_end;
                            let failed = state == "IDLE" && ms["idleReason"] == "ERROR";
                            if finished {
                                counted_end = true;
                            }
                            set(st, wake, |s| {
                                if let Some(t) = ms["currentTime"].as_f64() {
                                    s.position = t;
                                    s.at = Some(Instant::now());
                                }
                                if let Some(d) = ms["media"]["duration"].as_f64().filter(|d| *d > 0.0) {
                                    s.duration = d;
                                }
                                s.state = match state {
                                    "PLAYING" => State::Playing,
                                    "PAUSED" => State::Paused,
                                    "BUFFERING" | "LOADING" => State::Buffering,
                                    _ => State::Idle,
                                };
                                if finished {
                                    s.finished += 1;
                                }
                                if failed {
                                    s.error = Some("The TV couldn't play this song".into());
                                }
                            });
                        }
                    }
                    Some("LOAD_FAILED") | Some("LOAD_CANCELLED") | Some("INVALID_REQUEST") => {
                        let why = v["reason"].as_str().or(v["detailedErrorCode"].as_str()).unwrap_or("load failed").to_owned();
                        set(st, wake, |s| {
                            s.state = State::Error;
                            s.error = Some(format!("The TV couldn't play this song ({why})"));
                        });
                    }
                    _ => {}
                }
            }
        }
        if last_poll.elapsed() > Duration::from_secs(1) && session.is_some() {
            last_poll = Instant::now();
            let _ = c.media(&transport, json!({ "type": "GET_STATUS", "mediaSessionId": session }));
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    Ok(())
}

/* ───────────── DLNA ───────────── */

fn run_dlna(r: &upnp::Renderer, rx: &Receiver<Cmd>, st: &Mutex<Status>, alive: &AtomicBool, wake: &Wake) -> Result<(), String> {
    let t = Duration::from_secs(5);
    let av = |action: &str, args: &[(&str, String)]| {
        let mut a = vec![("InstanceID", "0".to_owned())];
        a.extend(args.iter().cloned());
        upnp::soap(&r.av, &r.av_type, action, &a, t)
    };
    let rc = |action: &str, args: &[(&str, String)]| -> Result<Vec<(String, String)>, String> {
        let (Some(url), Some(ty)) = (&r.rc, &r.rc_type) else { return Err("no volume control".into()) };
        let mut a = vec![("InstanceID", "0".to_owned()), ("Channel", "Master".to_owned())];
        a.extend(args.iter().cloned());
        upnp::soap(url, ty, action, &a, t)
    };
    if let Some(y) = &r.yxc {
        let _ = yxc::power(y, true);
    }
    av("GetTransportInfo", &[])?; // reachable?
    if let Ok(v) = rc("GetVolume", &[]) {
        let vol = v.iter().find(|x| x.0 == "CurrentVolume").and_then(|x| x.1.parse::<f32>().ok()).unwrap_or(30.0);
        set(st, wake, |s| s.volume = vol / 100.0);
    }
    set(st, wake, |s| s.state = State::Idle);
    let mut saw_playing = false;
    let mut counted = false;
    let mut last_poll = Instant::now() - Duration::from_secs(5);
    while alive.load(Ordering::SeqCst) {
        for cmd in pending(rx) {
            let res = match cmd {
                Cmd::Load(q) => {
                    saw_playing = false;
                    counted = false;
                    set(st, wake, |s| {
                        s.state = State::Buffering;
                        s.position = q.start;
                        s.at = None;
                        s.duration = q.duration;
                        s.error = None;
                    });
                    let meta = upnp::didl(&upnp::Didl {
                        id: "aura",
                        title: &q.title,
                        artist: &q.artist,
                        album: q.album.as_deref(),
                        art: q.art.as_deref(),
                        url: &q.url,
                        mime: &q.mime,
                        duration: q.duration,
                    });
                    let _ = av("Stop", &[]);
                    av("SetAVTransportURI", &[("CurrentURI", q.url.clone()), ("CurrentURIMetaData", meta)])
                        .and_then(|_| if q.autoplay { av("Play", &[("Speed", "1".into())]) } else { Ok(vec![]) })
                        .map(|_| {
                            if q.start > 2.0 {
                                std::thread::sleep(Duration::from_millis(1500));
                                let _ = av("Seek", &[("Unit", "REL_TIME".into()), ("Target", upnp::fmt_time(q.start))]);
                            }
                        })
                }
                Cmd::Play => av("Play", &[("Speed", "1".into())]).map(|_| ()),
                Cmd::Pause => av("Pause", &[]).map(|_| ()),
                Cmd::Seek(s) => av("Seek", &[("Unit", "REL_TIME".into()), ("Target", upnp::fmt_time(s))]).map(|_| {
                    set(st, wake, |x| {
                        x.position = s;
                        x.at = Some(Instant::now());
                    })
                }),
                Cmd::Volume(v) => {
                    set(st, wake, |s| s.volume = v);
                    rc("SetVolume", &[("DesiredVolume", ((v.clamp(0.0, 1.0) * 100.0).round() as u32).to_string())]).map(|_| ())
                }
                Cmd::Aura(_) => Ok(()),
                Cmd::Stop => {
                    let _ = av("Stop", &[]);
                    return Ok(());
                }
            };
            if let Err(e) = res {
                set(st, wake, |s| s.error = Some(format!("{} {e}", r.name)));
            }
        }
        if last_poll.elapsed() >= Duration::from_secs(1) {
            last_poll = Instant::now();
            if let Ok(info) = av("GetTransportInfo", &[]) {
                let state = info.iter().find(|x| x.0 == "CurrentTransportState").map(|x| x.1.clone()).unwrap_or_default();
                let pos = av("GetPositionInfo", &[]).unwrap_or_default();
                let rel = pos.iter().find(|x| x.0 == "RelTime").map(|x| upnp::parse_time(&x.1));
                let dur = pos.iter().find(|x| x.0 == "TrackDuration").map(|x| upnp::parse_time(&x.1)).filter(|d| *d > 0.0);
                if state == "PLAYING" {
                    saw_playing = true;
                }
                let ended = saw_playing && !counted && (state == "STOPPED" || state == "NO_MEDIA_PRESENT");
                if ended {
                    counted = true;
                }
                set(st, wake, |s| {
                    s.state = match state.as_str() {
                        "PLAYING" => State::Playing,
                        "PAUSED_PLAYBACK" => State::Paused,
                        "TRANSITIONING" => State::Buffering,
                        _ if s.state == State::Buffering && !saw_playing => State::Buffering,
                        _ => State::Idle,
                    };
                    if let Some(p) = rel {
                        s.position = p;
                        s.at = Some(Instant::now());
                    }
                    if let Some(d) = dur {
                        s.duration = d;
                    }
                    if ended {
                        s.finished += 1;
                    }
                });
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// MIME type and extension for a song (what receivers want to see).
pub fn media_type(t: &crate::model::Track) -> (&'static str, &'static str) {
    let ext = t.local_path.as_deref().and_then(|p| std::path::Path::new(p).extension()).and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("flac") => ("audio/flac", "flac"),
        Some("m4a") | Some("alac") | Some("mp4") => ("audio/mp4", "m4a"),
        Some("aac") => ("audio/aac", "aac"),
        Some("wav") => ("audio/wav", "wav"),
        Some("aif") | Some("aiff") => ("audio/aiff", "aif"),
        Some("ogg") | Some("oga") => ("audio/ogg", "ogg"),
        _ => ("audio/mpeg", "mp3"),
    }
}

#[cfg(test)]
mod fake_receivers {
    //! A pretend Chromecast (TLS + CASTV2) and a pretend DLNA renderer, to check the sessions.
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn read_frame(s: &mut impl Read) -> Option<gcast::Message> {
        let mut len = [0u8; 4];
        s.read_exact(&mut len).ok()?;
        let mut b = vec![0u8; u32::from_be_bytes(len) as usize];
        s.read_exact(&mut b).ok()?;
        gcast::decode(&b)
    }

    #[test]
    #[ignore = "needs /tmp/castcert/id.p12 (openssl)"]
    fn chromecast_session() {
        let der = std::fs::read("/tmp/castcert/id.p12").unwrap();
        let id = native_tls::Identity::from_pkcs12(&der, "aura").unwrap();
        let acceptor = native_tls::TlsAcceptor::new(id).unwrap();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            let mut s = acceptor.accept(tcp).unwrap();
            let send = |s: &mut native_tls::TlsStream<std::net::TcpStream>, src: &str, ns: &str, v: Value| {
                s.write_all(&gcast::encode(src, "sender-0", ns, &v.to_string())).unwrap();
            };
            while let Some(m) = read_frame(&mut s) {
                let v: Value = serde_json::from_str(&m.payload).unwrap_or(Value::Null);
                let ty = v["type"].as_str().unwrap_or("").to_owned();
                seen2.lock().push(format!("{}:{}", m.dest, ty));
                match ty.as_str() {
                    "LAUNCH" => send(&mut s, "receiver-0", "urn:x-cast:com.google.cast.receiver", json!({ "type": "RECEIVER_STATUS", "requestId": v["requestId"], "status": { "applications": [{ "appId": v["appId"], "transportId": "web-7" }], "volume": { "level": 0.35 } } })),
                    "LOAD" => {
                        let url = v["media"]["contentId"].clone();
                        send(&mut s, "web-7", "urn:x-cast:com.google.cast.media", json!({ "type": "MEDIA_STATUS", "status": [{ "mediaSessionId": 3, "playerState": "PLAYING", "currentTime": 1.0, "media": { "contentId": url, "duration": 200.0 } }] }));
                        std::thread::sleep(Duration::from_millis(300));
                        send(&mut s, "web-7", "urn:x-cast:com.google.cast.media", json!({ "type": "MEDIA_STATUS", "status": [{ "mediaSessionId": 3, "playerState": "IDLE", "idleReason": "FINISHED", "media": { "contentId": url } }] }));
                    }
                    "PING" => send(&mut s, "receiver-0", "urn:x-cast:com.google.cast.tp.heartbeat", json!({ "type": "PONG" })),
                    "STOP" => break,
                    _ => {}
                }
            }
        });
        let dev = Device { id: "gc:test".into(), name: "Test TV".into(), kind: Kind::Gcast { ip: "127.0.0.1".parse().unwrap(), port, model: "Chromecast".into(), group: false } };
        let s = Session::start(dev, String::new(), Wake::default());
        let wait = |f: &dyn Fn(&Status) -> bool| {
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until {
                if f(&s.status()) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        assert!(wait(&|st| st.state == State::Idle), "{:?}", s.status());
        assert!((s.status().volume - 0.35).abs() < 0.01);
        s.send(Cmd::Load(Box::new(LoadReq {
            url: "http://192.168.1.2:5000/m/1.flac".into(),
            mime: "audio/flac".into(),
            title: "Numb".into(),
            artist: "Linkin Park".into(),
            album: None,
            art: None,
            duration: 185.0,
            start: 0.0,
            autoplay: true,
            custom: json!({ "aura": 1 }),
        })));
        assert!(wait(&|st| st.finished == 1), "{:?}", s.status());
        assert_eq!(s.status().duration, 200.0);
        drop(s);
        std::thread::sleep(Duration::from_millis(200));
        let seen = seen.lock().clone();
        assert!(seen.contains(&"receiver-0:CONNECT".into()) && seen.contains(&"receiver-0:LAUNCH".into()) && seen.contains(&"web-7:CONNECT".into()) && seen.contains(&"web-7:LOAD".into()), "{seen:?}");
    }

    #[test]
    fn dlna_session() {
        // Minimal AVTransport: remembers the state, reports PLAYING then STOPPED.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(("STOPPED".to_owned(), 0u32)));
        let actions = Arc::new(Mutex::new(Vec::<String>::new()));
        let (st2, ac2) = (state.clone(), actions.clone());
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (st, ac) = (st2.clone(), ac2.clone());
                std::thread::spawn(move || {
                    let mut c = c;
                    let mut buf = vec![0u8; 65536];
                    let mut got = Vec::new();
                    loop {
                        let n = c.read(&mut buf).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        got.extend_from_slice(&buf[..n]);
                        let t = String::from_utf8_lossy(&got);
                        if let Some(h) = t.find("\r\n\r\n") {
                            let len: usize = t[..h].lines().find_map(|x| x.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
                            if got.len() >= h + 4 + len {
                                break;
                            }
                        }
                    }
                    let t = String::from_utf8_lossy(&got).to_string();
                    let action = t.split("#").nth(1).and_then(|x| x.split('"').next()).unwrap_or("").to_owned();
                    ac.lock().push(action.clone());
                    let mut s = st.lock();
                    let inner = match action.as_str() {
                        "Play" => {
                            s.0 = "PLAYING".into();
                            String::new()
                        }
                        "GetTransportInfo" => {
                            s.1 += 1;
                            if s.0 == "PLAYING" && s.1 > 3 {
                                s.0 = "STOPPED".into();
                            }
                            format!("<CurrentTransportState>{}</CurrentTransportState>", s.0)
                        }
                        "GetPositionInfo" => "<RelTime>0:00:42</RelTime><TrackDuration>0:03:20</TrackDuration>".into(),
                        "GetVolume" => "<CurrentVolume>25</CurrentVolume>".into(),
                        _ => String::new(),
                    };
                    let body = format!("<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:{action}Response xmlns:u=\"x\">{inner}</u:{action}Response></s:Body></s:Envelope>");
                    let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        let base = format!("http://127.0.0.1:{port}");
        let r = upnp::Renderer {
            udn: "uuid:1".into(),
            name: "Receiver".into(),
            location: format!("{base}/desc.xml"),
            av: format!("{base}/av"),
            av_type: "urn:schemas-upnp-org:service:AVTransport:1".into(),
            rc: Some(format!("{base}/rc")),
            rc_type: Some("urn:schemas-upnp-org:service:RenderingControl:1".into()),
            ..Default::default()
        };
        let s = Session::start(Device { id: "uuid:1".into(), name: "Receiver".into(), kind: Kind::Dlna(r) }, String::new(), Wake::default());
        let until = Instant::now() + Duration::from_secs(3);
        while s.status().state != State::Idle && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!((s.status().volume - 0.25).abs() < 0.01, "{:?}", s.status());
        s.send(Cmd::Load(Box::new(LoadReq {
            url: "http://127.0.0.1/m/1.flac".into(),
            mime: "audio/flac".into(),
            title: "T".into(),
            artist: "A".into(),
            album: None,
            art: None,
            duration: 200.0,
            start: 0.0,
            autoplay: true,
            custom: Value::Null,
        })));
        let until = Instant::now() + Duration::from_secs(8);
        while s.status().finished == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        let st = s.status();
        assert_eq!(st.finished, 1, "{st:?} {:?}", actions.lock());
        assert_eq!(st.duration, 200.0);
        let a = actions.lock().clone();
        assert!(a.contains(&"SetAVTransportURI".into()) && a.contains(&"Play".into()), "{a:?}");
    }
}
