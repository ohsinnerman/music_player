//! Casting from the PC: choose a TV or speaker, then the queue plays there (Aura's TV screen
//! with lyrics on Google Cast; title/artist/cover on DLNA). Songs on this PC are served from
//! this PC; catalogue songs go straight from the internet (Cast) or through this PC (DLNA).

use rust_glass::prelude::*;
use serde_json::json;

use super::AuraApp;
use crate::audio::Status;
use crate::cast::{self, Cmd, Device, LoadReq, Session, State, server::MediaServer, yxc};
use crate::model::Track;
use crate::pages::Load;
use crate::ui::*;

fn hex(c: Color) -> String {
    format!("#{:06x}", c.to_hex())
}

impl AuraApp {
    pub(super) fn casting(&self) -> bool {
        self.x.cast.is_some()
    }

    pub(super) fn scan_cast(&mut self) {
        if self.x.cast_scanning {
            return;
        }
        self.x.cast_scanning = true;
        self.bg(
            |_| cast::discover(std::time::Duration::from_secs(5)),
            |app, _, list| {
                app.x.cast_scanning = false;
                crate::log::line(format!("cast scan found {}", list.len()));
                app.x.cast_devices = list;
            },
        );
    }

    pub(super) fn connect_cast(&mut self, ctx: &mut Context, dev: Device) {
        if self.x.media.is_none() {
            match MediaServer::start() {
                Ok(m) => self.x.media = Some(m),
                Err(e) => {
                    ctx.toast(Some(Icon::Warning), e);
                    return;
                }
            }
        }
        let pos = self.snap.position;
        let was_playing = self.playing();
        self.player.pause();
        self.x.cast = Some(Session::start(dev.clone(), self.settings.tv_app_id.clone(), self.jobs.wake.clone()));
        self.x.cast_finished = 0;
        self.x.cast_error = None;
        self.x.cast_lyrics_sent = None;
        self.x.mc = None;
        if dev.yxc().is_some() {
            self.refresh_mc();
        }
        crate::log::line(format!("casting to {} ({})", dev.name, dev.subtitle()));
        ctx.toast(Some(Icon::Wifi), format!("Playing on {}", dev.name));
        if let Some(t) = self.queue.current().cloned() {
            self.cast_load(&t, pos, was_playing || self.snap.status == Status::Idle);
        }
    }

    /// Back to this PC, at the same spot.
    pub(super) fn disconnect_cast(&mut self, ctx: &mut Context) {
        let Some(s) = self.x.cast.take() else { return };
        let st = s.status();
        let name = s.device.name.clone();
        drop(s);
        if let Some(m) = &self.x.media {
            m.clear();
        }
        ctx.toast(Some(Icon::Wifi), format!("Stopped playing on {name}"));
        if let Some(t) = self.queue.current().cloned() {
            let src = match &t.local_path {
                Some(p) => crate::audio::Source::File(p.into()),
                None => crate::audio::Source::Url(self.api.play_url(&t.id)),
            };
            self.player.load(src, st.now_position(), false, t.duration_ms as f64 / 1000.0);
        }
    }

    /// Sends a song to the TV / speaker.
    pub(super) fn cast_load(&mut self, t: &Track, start: f64, autoplay: bool) {
        let Some(s) = &self.x.cast else { return };
        let dev = s.device.clone();
        let Some(media) = self.x.media.clone() else { return };
        let host = dev.ip().and_then(cast::server::local_ip_for).unwrap_or_else(|| "127.0.0.1".into());
        media.clear();
        let (mime, ext) = cast::media_type(t);
        // Google Cast decodes up to 96 kHz.
        if dev.is_gcast()
            && let Some(rate) = t.format.as_deref().and_then(|f| f.split('/').nth(1)).and_then(|k| k.parse::<f32>().ok())
            && rate > 96.0
        {
            self.x.cast_error = Some(format!("Google Cast plays up to 96 kHz — this file is {rate} kHz. Play it on a DLNA receiver instead."));
            return;
        }
        let url = match &t.local_path {
            Some(p) => media.serve_file(p.into(), mime, ext, &host),
            None if dev.is_gcast() => self.api.play_url(&t.id),
            None => media.serve_remote(&self.api.play_url(&t.id), "audio/mpeg", "mp3", &host),
        };
        let art = match &t.local_path {
            Some(p) => crate::library::embedded_cover(std::path::Path::new(p))
                .map(|b| media.serve_bytes(b, "image/jpeg", "jpg", &host))
                .or_else(|| t.artwork.pick(2).map(|u| if dev.is_gcast() { u.to_owned() } else { media.serve_remote(u, "image/jpeg", "jpg", &host) })),
            None => t.artwork.pick(2).map(|u| if dev.is_gcast() { u.to_owned() } else { media.serve_remote(u, "image/jpeg", "jpg", &host) }),
        };
        // Aura's TV screen: colours, quality, lyrics if we have them, what's next.
        let pal = t.art_key(2).and_then(|k| self.art.palette(&k));
        let lyrics = match self.lyrics.get(&t.id) {
            Some(Load::Ready(Some(l))) => l.synced.as_ref().map(|s| s.iter().take(600).map(|x| json!([x.time_ms.round() as i64, x.text.chars().take(200).collect::<String>()])).collect::<Vec<_>>()),
            _ => None,
        };
        if lyrics.is_some() {
            self.x.cast_lyrics_sent = Some(t.id.clone());
        }
        let next = self.queue.tracks.get(self.queue.index + 1).map(|n| json!({ "title": n.title, "artist": n.artist_names() }));
        let quality = t.format.clone().map(|f| f.to_uppercase());
        let custom = json!({
            "aura": 1,
            "palette": pal.map(|p| vec![hex(p.dark), hex(p.dominant), hex(p.vibrant)]).unwrap_or_default(),
            "quality": quality,
            "lyrics": lyrics,
            "next": next,
        });
        let req = LoadReq {
            url,
            mime: if t.local_path.is_some() { mime.into() } else { "audio/mpeg".into() },
            title: t.title.clone(),
            artist: t.artist_names(),
            album: t.album.as_ref().map(|a| a.title.clone()),
            art,
            duration: t.duration_ms as f64 / 1000.0,
            start,
            autoplay,
            custom,
        };
        self.x.cast_error = None;
        if let Some(s) = &self.x.cast {
            s.send(Cmd::Load(Box::new(req)));
        }
    }

    /// While casting, the TV's clock drives the player bar; a finished song moves the queue on.
    pub(super) fn cast_tick(&mut self, ctx: &mut Context) {
        let Some(s) = &self.x.cast else { return };
        let st = s.status();
        self.snap.status = match st.state {
            State::Connecting | State::Buffering => Status::Loading,
            State::Playing => Status::Playing,
            State::Paused => Status::Paused,
            State::Idle => {
                if self.queue.current().is_some() {
                    Status::Paused
                } else {
                    Status::Idle
                }
            }
            State::Error => Status::Error,
        };
        self.snap.position = st.now_position();
        if st.duration > 0.0 {
            self.snap.duration = st.duration;
        }
        if st.finished != self.x.cast_finished {
            self.x.cast_finished = st.finished;
            self.next(true);
        }
        if st.ended {
            // The connection is over (device off, app closed on the TV…): back to this PC.
            if let Some(e) = &st.error {
                ctx.toast(Some(Icon::Warning), e.clone());
            }
            self.disconnect_cast(ctx);
            return;
        }
        if let Some(e) = st.error.clone()
            && self.x.cast_error.as_ref() != Some(&e)
        {
            crate::log::line(format!("cast: {e}"));
            ctx.toast(Some(Icon::Warning), e.clone());
            self.x.cast_error = Some(e);
        }
        if let Some(n) = st.note.clone()
            && self.x.cast_error.as_deref() != Some(n.as_str())
        {
            ctx.toast(Some(Icon::Info), n.clone());
            self.x.cast_error = Some(n);
        }
        // Lyrics that arrived after the song started go to the TV screen.
        if let Some(t) = self.queue.current()
            && self.x.cast_lyrics_sent.as_deref() != Some(t.id.as_str())
            && let Some(Load::Ready(Some(l))) = self.lyrics.get(&t.id)
            && let Some(sync) = &l.synced
        {
            let lines: Vec<_> = sync.iter().take(600).map(|x| json!([x.time_ms.round() as i64, x.text])).collect();
            self.x.cast_lyrics_sent = Some(t.id.clone());
            if let Some(c) = &self.x.cast {
                c.send(Cmd::Aura(json!({ "type": "lyrics", "lyrics": lines })));
            }
        }
        if matches!(st.state, State::Playing | State::Buffering) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    pub(super) fn cast_cmd(&self, c: Cmd) {
        if let Some(s) = &self.x.cast {
            s.send(c);
        }
    }

    pub(super) fn cast_volume(&self) -> Option<f32> {
        self.x.cast.as_ref().map(|s| s.status().volume)
    }

    fn refresh_mc(&mut self) {
        let Some(base) = self.x.cast.as_ref().and_then(|c| c.device.yxc().map(str::to_owned)) else { return };
        self.bg(move |_| yxc::status(&base), |app, _, r| app.x.mc = Some(crate::app::to_load(r)));
    }

    fn mc_do(&mut self, f: impl FnOnce(&str) -> Result<(), String> + Send + 'static) {
        let Some(base) = self.x.cast.as_ref().and_then(|c| c.device.yxc().map(str::to_owned)) else { return };
        self.bg(
            move |_| f(&base).and_then(|_| yxc::status(&base)),
            |app, ctx, r| match r {
                Ok(s) => app.x.mc = Some(Load::Ready(s)),
                Err(e) => ctx.toast(Some(Icon::Warning), e),
            },
        );
    }

    /// The "Play on…" sheet: devices, the TV-screen app id, MusicCast receiver controls.
    pub(super) fn cast_sheet(&mut self, ctx: &mut Context) {
        if !self.x.cast_open {
            return;
        }
        enum Ev {
            Connect(Device),
            Disconnect,
            Scan,
            SaveApp,
            Power(bool),
            Input(String),
            Program(String),
            Volume(i64),
            Mute(bool),
        }
        let mut ev: Option<Ev> = None;
        let mut open = true;
        let active = self.x.cast.as_ref().map(|c| c.device.id.clone());
        let devices = self.x.cast_devices.clone();
        let scanning = self.x.cast_scanning;
        let app_edit = &mut self.x.tv_app_edit;
        let mc = &self.x.mc;
        let err = self.x.cast_error.clone();
        modal(ctx, Id::new("cast-sheet"), &mut open, 520.0, |ui| {
            ui.heading("Play on a TV or speaker");
            ui.secondary("Google Cast (Chromecast, Google TV, Nest, Cast TVs) and DLNA receivers and speakers on your network. The original file is sent — lossless stays lossless.");
            ui.space(4.0);
            let row = |ui: &mut Ui, name: &str, sub: &str, on: bool| -> bool {
                let w = ui.available_width();
                let r = ui.allocate_response(vec2(w, 52.0), Sense::Click);
                if on || r.hovered {
                    let c = if on { EMBER.alpha(0.18) } else { ui.surface.fill_color() };
                    ui.painter().fill(r.rect, Corner::Radius(12.0), c);
                }
                let (fg, fg2) = (ui.surface.text_color(), ui.surface.secondary_color());
                let a = ui.layout_text(name, &style(15.0, Weight::Semibold));
                let b = ui.layout_text(sub, &style(12.0, Weight::Regular));
                ui.painter().text(vec2(r.rect.min.x + 14.0, r.rect.min.y + 8.0), &a, if on { EMBER } else { fg });
                ui.painter().text(vec2(r.rect.min.x + 14.0, r.rect.min.y + 29.0), &b, fg2);
                r.clicked
            };
            if row(ui, "This PC", "Speakers / headphones on this computer", active.is_none()) && active.is_some() {
                ev = Some(Ev::Disconnect);
            }
            for d in &devices {
                let on = active.as_deref() == Some(d.id.as_str());
                if row(ui, &d.name, &d.subtitle(), on) && !on {
                    ev = Some(Ev::Connect(d.clone()));
                }
            }
            if devices.is_empty() && !scanning {
                ui.caption("Nothing found yet. TVs and speakers must be on the same network as this PC, and Windows must allow Aura through the firewall (it asks the first time).");
            }
            ui.horizontal(|ui| {
                if ui.add(Button::new(if scanning { "Searching…" } else { "Search again" }).icon(Icon::Wifi).small()).clicked() && !scanning {
                    ev = Some(Ev::Scan);
                }
            });
            if let Some(e) = &err {
                ui.styled_text(e, style(13.0, Weight::Medium), Color::hex(0xFF6B5A));
            }
            // MusicCast receiver controls.
            if let Some(m) = mc {
                ui.separator();
                ui.styled_text("Receiver", style(15.0, Weight::Semibold), ui.surface.text_color());
                match m {
                    Load::Loading => {
                        ui.caption("Asking the receiver…");
                    }
                    Load::Failed(e) => {
                        ui.caption(&format!("MusicCast: {e}"));
                    }
                    Load::Ready(s) => {
                        ui.horizontal(|ui| {
                            if ui.add(Button::new(if s.power_on { "Power: on" } else { "Power: standby" }).small().selected(s.power_on)).clicked() {
                                ev = Some(Ev::Power(!s.power_on));
                            }
                            if ui.add(Button::new(if s.mute { "Muted" } else { "Mute" }).small().selected(s.mute)).clicked() {
                                ev = Some(Ev::Mute(!s.mute));
                            }
                        });
                        let mut v = s.volume as f32;
                        ui.label(&format!("Volume {} / {}", s.volume, s.max_volume));
                        let res = ui.add(Slider::new(&mut v, 0.0..=s.max_volume.max(1) as f32).tint(EMBER));
                        if res.released || (res.changed && !res.held) {
                            ev = Some(Ev::Volume(v.round() as i64));
                        }
                        ui.caption("Input");
                        for chunk in s.inputs.chunks(4) {
                            ui.horizontal(|ui| {
                                for (label, id) in chunk {
                                    if ui.add(Button::new(label).small().selected(*id == s.input)).clicked() {
                                        ev = Some(Ev::Input(id.clone()));
                                    }
                                }
                            });
                        }
                        if !s.programs.is_empty() {
                            ui.caption("Sound program");
                            for chunk in s.programs.chunks(4) {
                                ui.horizontal(|ui| {
                                    for (label, id) in chunk {
                                        if ui.add(Button::new(label).small().selected(*id == s.program)).clicked() {
                                            ev = Some(Ev::Program(id.clone()));
                                        }
                                    }
                                });
                            }
                        }
                    }
                }
            }
            ui.separator();
            ui.caption("Aura's TV screen (Google Cast app id — lyrics and colours on the TV). Leave empty for Google's standard screen.");
            ui.horizontal(|ui| {
                ui.add(TextEdit::new(app_edit).hint("e.g. 1A2B3C4D").width(200.0));
                if ui.add(Button::new("Save").small()).clicked() {
                    ev = Some(Ev::SaveApp);
                }
            });
        });
        if !open {
            self.x.cast_open = false;
        }
        match ev {
            Some(Ev::Connect(d)) => {
                if self.casting() {
                    self.disconnect_cast(ctx);
                }
                self.connect_cast(ctx, d);
            }
            Some(Ev::Disconnect) => self.disconnect_cast(ctx),
            Some(Ev::Scan) => self.scan_cast(),
            Some(Ev::SaveApp) => {
                self.settings.tv_app_id = self.x.tv_app_edit.trim().to_uppercase();
                self.settings.save();
                ctx.toast(Some(Icon::Check), if self.settings.tv_app_id.is_empty() { "Using Google's standard TV screen" } else { "Saved — reconnect to the TV to use it" });
            }
            Some(Ev::Power(on)) => self.mc_do(move |b| yxc::power(b, on)),
            Some(Ev::Mute(on)) => self.mc_do(move |b| yxc::mute(b, on)),
            Some(Ev::Volume(v)) => self.mc_do(move |b| yxc::volume(b, v)),
            Some(Ev::Input(i)) => self.mc_do(move |b| yxc::input(b, &i)),
            Some(Ev::Program(p)) => self.mc_do(move |b| yxc::program(b, &p)),
            None => {}
        }
    }

    pub(super) fn open_cast_sheet(&mut self) {
        self.x.cast_open = true;
        self.x.tv_app_edit = self.settings.tv_app_id.clone();
        if self.x.cast_devices.is_empty() {
            self.scan_cast();
        }
        if self.x.cast.as_ref().is_some_and(|c| c.device.yxc().is_some()) {
            self.refresh_mc();
        }
    }
}
