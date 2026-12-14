//! Client for Aura's backend (same API as the phone app). Blocking; called from worker threads.
//!
//! Requests carry the signed-in user's access token when there is one; a 401 refreshes the
//! session once (single-flight) and retries, exactly like the phone's client.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::model::*;

pub const DEFAULT_SERVER: &str = "https://aura-music-api-seven.vercel.app";

/// The signed-in session, shared by every `Api` built from the same server.
#[derive(Default)]
pub struct Session {
    pub access: Option<String>,
    pub refresh: Option<String>,
    /// Bumped whenever tokens change (the app persists the refresh token then).
    pub version: u64,
    /// The refresh token was rejected: the user has to sign in again.
    pub expired: bool,
}

pub type SharedSession = Arc<Mutex<Session>>;

#[derive(Clone)]
pub struct Api {
    base: String,
    agent: Agent,
    pub session: SharedSession,
    refreshing: Arc<Mutex<()>>,
}

/// One HTTP agent for everything (connection reuse), using the OS's own TLS.
pub fn agent(timeout: Option<Duration>) -> Agent {
    Agent::config_builder()
        // Windows' own certificate store. (ureq's default with native-tls is its bundled Mozilla list
        // *instead of* the system store, which Windows' TLS rejects: "unable to find any
        // user-specified roots in the final cert chain".)
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .timeout_global(timeout)
        .http_status_as_error(false)
        .user_agent(concat!("Aura-Desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// An HTTP status that came back with the server's own explanation.
#[derive(Debug)]
pub struct Failure {
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

enum Body<'a> {
    None,
    Json(serde_json::Value),
    Bytes(&'a [u8], &'a str),
}

impl Api {
    pub fn new(server: &str, session: SharedSession) -> Self {
        let s = server.trim().trim_end_matches('/');
        let base = if s.ends_with("/v1") { s.to_owned() } else { format!("{s}/v1") };
        Self { base, agent: agent(Some(Duration::from_secs(25))), session, refreshing: Arc::new(Mutex::new(())) }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn signed_in(&self) -> bool {
        let s = self.session.lock();
        s.refresh.is_some() && !s.expired
    }

    /// One request; JSON in, `{data}` out. `Ok(None)` for 204.
    fn send<T: DeserializeOwned>(&self, method: &str, path: &str, query: &[(&str, &str)], body: Body, auth: bool) -> Result<Option<T>, Failure> {
        let mut retried = false;
        loop {
            let token = if auth { self.session.lock().access.clone() } else { None };
            let url = format!("{}{}", self.base, path);
            let mut res = {
                let with = |mut r: ureq::RequestBuilder<ureq::typestate::WithBody>| {
                    for (k, v) in query {
                        r = r.query(*k, *v);
                    }
                    if let Some(t) = &token {
                        r = r.header("Authorization", &format!("Bearer {t}"));
                    }
                    r.header("Accept", "application/json")
                };
                let without = |mut r: ureq::RequestBuilder<ureq::typestate::WithoutBody>| {
                    for (k, v) in query {
                        r = r.query(*k, *v);
                    }
                    if let Some(t) = &token {
                        r = r.header("Authorization", &format!("Bearer {t}"));
                    }
                    r.header("Accept", "application/json")
                };
                let r = match (method, &body) {
                    ("GET", _) => without(self.agent.get(&url)).call(),
                    ("DELETE", Body::None) => without(self.agent.delete(&url)).call(),
                    ("DELETE", Body::Json(v)) => with(self.agent.delete(&url).force_send_body()).send_json(v),
                    (m, b) => {
                        let rb = match m {
                            "POST" => self.agent.post(&url),
                            "PUT" => self.agent.put(&url),
                            _ => self.agent.patch(&url),
                        };
                        let rb = with(rb);
                        match b {
                            Body::None => rb.send_empty(),
                            Body::Json(v) => rb.send_json(v),
                            Body::Bytes(bytes, mime) => rb.header("Content-Type", *mime).send(*bytes),
                        }
                    }
                };
                r.map_err(|e| Failure { status: 0, message: describe(&e) })?
            };
            let status = res.status().as_u16();
            if status == 401 && auth && token.is_some() && !retried {
                retried = true;
                if self.refresh_now() {
                    continue;
                }
            }
            if status == 204 {
                return Ok(None);
            }
            let text = res.body_mut().with_config().limit(32 * 1024 * 1024).read_to_string().unwrap_or_default();
            if !(200..300).contains(&status) {
                return Err(Failure { status, message: server_message(status, &text) });
            }
            let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| Failure { status, message: format!("Bad answer from the server: {e}") })?;
            let data = v.get("data").cloned().unwrap_or(serde_json::Value::Null);
            return serde_json::from_value(data).map(Some).map_err(|e| Failure { status, message: format!("Unexpected answer from the server: {e}") });
        }
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T, String> {
        self.send::<T>("GET", path, query, Body::None, true).map_err(|f| f.message)?.ok_or_else(|| "Empty answer from the server".into())
    }

    fn me<T: DeserializeOwned>(&self, method: &str, path: &str, body: Option<serde_json::Value>) -> Result<Option<T>, String> {
        self.send(method, path, &[], body.map(Body::Json).unwrap_or(Body::None), true).map_err(|f| f.message)
    }

    /// Exchanges the refresh token for a new pair. Concurrent callers share one refresh.
    pub fn refresh_now(&self) -> bool {
        let before = self.session.lock().version;
        let _guard = self.refreshing.lock();
        if self.session.lock().version != before {
            return true; // someone else refreshed while we waited
        }
        let Some(rt) = self.session.lock().refresh.clone() else { return false };
        match self.send::<AuthPayload>("POST", "/auth/refresh", &[], Body::Json(json!({ "refreshToken": rt })), false) {
            Ok(Some(p)) => {
                let mut s = self.session.lock();
                s.access = Some(p.access_token);
                s.refresh = Some(p.refresh_token);
                s.version += 1;
                s.expired = false;
                true
            }
            Err(f) if f.status == 401 => {
                let mut s = self.session.lock();
                s.access = None;
                s.refresh = None;
                s.version += 1;
                s.expired = true;
                false
            }
            _ => false,
        }
    }

    fn accept(&self, p: AuthPayload) -> Result<User, String> {
        let mut s = self.session.lock();
        s.access = Some(p.access_token);
        s.refresh = Some(p.refresh_token);
        s.version += 1;
        s.expired = false;
        p.user.ok_or_else(|| "The server didn't send the account".into())
    }

    /* ───────────── Server ───────────── */

    pub fn health(&self) -> Result<(), String> {
        self.get::<serde_json::Value>("/health", &[]).map(|_| ())
    }
    pub fn config(&self) -> Result<ServerConfig, String> {
        self.get("/config", &[])
    }

    /* ───────────── Account ───────────── */

    pub fn login(&self, email: &str, password: &str) -> Result<User, String> {
        let p = self.send::<AuthPayload>("POST", "/auth/login", &[], Body::Json(json!({ "email": email, "password": password })), false).map_err(|f| f.message)?;
        self.accept(p.ok_or("Empty answer from the server")?)
    }
    pub fn register(&self, email: &str, password: &str, name: &str) -> Result<User, String> {
        let body = json!({ "email": email, "password": password, "displayName": name });
        let p = self.send::<AuthPayload>("POST", "/auth/register", &[], Body::Json(body), false).map_err(|f| f.message)?;
        self.accept(p.ok_or("Empty answer from the server")?)
    }
    /// Revokes a refresh token on the server (the local session is cleared by the caller).
    pub fn revoke(&self, rt: &str) {
        let _ = self.send::<serde_json::Value>("POST", "/auth/logout", &[], Body::Json(json!({ "refreshToken": rt })), false);
    }

    pub fn logout(&self) {
        let rt = self.session.lock().refresh.clone();
        if let Some(rt) = rt {
            let _ = self.send::<serde_json::Value>("POST", "/auth/logout", &[], Body::Json(json!({ "refreshToken": rt })), false);
        }
        let mut s = self.session.lock();
        s.access = None;
        s.refresh = None;
        s.version += 1;
    }
    /// Confirms the session at start-up (refreshes first: access tokens aren't stored).
    pub fn whoami(&self) -> Result<User, String> {
        if self.session.lock().access.is_none() && !self.refresh_now() {
            return Err(if self.session.lock().expired { "Your session ended — sign in again".into() } else { "Can't reach the server".into() });
        }
        self.me::<User>("GET", "/me", None)?.ok_or_else(|| "Empty answer".into())
    }
    pub fn rename(&self, name: &str) -> Result<User, String> {
        self.me::<User>("PATCH", "/me", Some(json!({ "displayName": name })))?.ok_or_else(|| "Empty answer".into())
    }
    pub fn change_password(&self, current: &str, new: &str) -> Result<(), String> {
        let p = self.me::<AuthPayload>("POST", "/me/password", Some(json!({ "currentPassword": current, "newPassword": new })))?;
        if let Some(p) = p {
            let mut s = self.session.lock();
            s.access = Some(p.access_token);
            s.refresh = Some(p.refresh_token);
            s.version += 1;
        }
        Ok(())
    }
    pub fn logout_all(&self) -> Result<(), String> {
        self.me::<serde_json::Value>("POST", "/me/logout-all", None).map(|_| ())
    }
    pub fn delete_account(&self, password: &str) -> Result<(), String> {
        self.me::<serde_json::Value>("DELETE", "/me", Some(json!({ "password": password }))).map(|_| ())
    }

    /* ───────────── Synced library ───────────── */

    pub fn likes(&self) -> Result<Vec<Track>, String> {
        self.get("/me/likes", &[("limit", "500")])
    }
    pub fn like(&self, id: &str, on: bool) -> Result<(), String> {
        self.me::<serde_json::Value>(if on { "PUT" } else { "DELETE" }, &format!("/me/likes/{}", enc(id)), None).map(|_| ())
    }
    pub fn my_playlists(&self) -> Result<Vec<AccountPlaylist>, String> {
        self.get("/me/playlists", &[])
    }
    pub fn my_playlist(&self, id: &str) -> Result<AccountPlaylist, String> {
        self.get(&format!("/me/playlists/{}", enc(id)), &[])
    }
    pub fn create_playlist(&self, title: &str, ids: &[String]) -> Result<AccountPlaylist, String> {
        self.me("POST", "/me/playlists", Some(json!({ "title": title, "trackIds": ids })))?.ok_or_else(|| "Empty answer".into())
    }
    pub fn add_to_playlist(&self, id: &str, ids: &[String]) -> Result<AccountPlaylist, String> {
        self.me("POST", &format!("/me/playlists/{}/tracks", enc(id)), Some(json!({ "trackIds": ids })))?.ok_or_else(|| "Empty answer".into())
    }
    pub fn remove_from_playlist(&self, id: &str, track: &str) -> Result<AccountPlaylist, String> {
        self.me("DELETE", &format!("/me/playlists/{}/tracks/{}", enc(id), enc(track)), None)?.ok_or_else(|| "Empty answer".into())
    }
    pub fn rename_playlist(&self, id: &str, title: &str) -> Result<AccountPlaylist, String> {
        self.me("PATCH", &format!("/me/playlists/{}", enc(id)), Some(json!({ "title": title })))?.ok_or_else(|| "Empty answer".into())
    }
    pub fn delete_playlist(&self, id: &str) -> Result<(), String> {
        self.me::<serde_json::Value>("DELETE", &format!("/me/playlists/{}", enc(id)), None).map(|_| ())
    }
    pub fn history(&self) -> Result<Vec<Track>, String> {
        self.get("/me/history", &[("limit", "100")])
    }
    pub fn record_play(&self, id: &str) -> Result<(), String> {
        self.me::<serde_json::Value>("POST", "/me/history", Some(json!({ "trackId": id }))).map(|_| ())
    }

    /* ───────────── Catalogue ───────────── */

    pub fn home(&self) -> Result<Vec<Section>, String> {
        self.get("/browse/home", &[])
    }
    pub fn search(&self, q: &str) -> Result<SearchResults, String> {
        self.get("/search", &[("q", q), ("limit", "30")])
    }
    pub fn album(&self, id: &str) -> Result<Album, String> {
        self.get(&format!("/albums/{}", enc(id)), &[])
    }
    pub fn artist(&self, id: &str) -> Result<ArtistDetail, String> {
        self.get(&format!("/artists/{}", enc(id)), &[])
    }
    pub fn playlist(&self, id: &str) -> Result<Playlist, String> {
        self.get(&format!("/playlists/{}", enc(id)), &[])
    }
    pub fn genre(&self, id: &str) -> Result<GenrePage, String> {
        self.get(&format!("/browse/genres/{}", enc(id)), &[])
    }
    pub fn radio(&self, id: &str) -> Result<Vec<Track>, String> {
        self.get(&format!("/tracks/{}/radio", enc(id)), &[])
    }
    pub fn stream(&self, id: &str) -> Result<StreamInfo, String> {
        self.get(&format!("/tracks/{}/stream", enc(id)), &[])
    }

    /// The URL the player streams from (302 to a fresh source URL).
    pub fn play_url(&self, id: &str) -> String {
        format!("{}/tracks/{}/play", self.base, enc(id))
    }

    /// Lyrics for a catalogue track, or by name for a local file. `None` when there are none.
    pub fn lyrics(&self, t: &Track) -> Result<Option<Lyrics>, String> {
        let dur = (t.duration_ms / 1000).max(1).to_string();
        let artist = t.artists.first().map(|a| a.name.clone()).unwrap_or_default();
        let album = t.album.as_ref().map(|a| a.title.clone()).unwrap_or_default();
        let q: Vec<(&str, &str)> = if t.is_local() {
            if artist.is_empty() {
                return Ok(None);
            }
            let mut q = vec![("title", t.title.as_str()), ("artist", artist.as_str()), ("duration", dur.as_str())];
            if !album.is_empty() {
                q.push(("album", album.as_str()));
            }
            q
        } else {
            vec![("trackId", t.id.as_str())]
        };
        match self.send::<Lyrics>("GET", "/lyrics", &q, Body::None, true) {
            Ok(l) => Ok(l),
            Err(f) if f.status == 404 => Ok(None),
            Err(f) => Err(f.message),
        }
    }

    /* ───────────── Songs on this PC ───────────── */

    /// Tags + file name → the real song and its lyrics (AI only when the cheap paths fail).
    pub fn identify(&self, h: &Hints) -> Result<Identification, String> {
        self.me("POST", "/identify", Some(serde_json::to_value(h).unwrap_or_default()))?.ok_or_else(|| "Empty answer".into())
    }

    /// A short clip → Whisper → AI → lyrics.
    pub fn identify_audio(&self, clip: &[u8], mime: &str, h: &Hints) -> Result<Identification, String> {
        let dur = h.duration.map(|d| d.to_string()).unwrap_or_default();
        let mut q: Vec<(&str, &str)> = Vec::new();
        for (k, v) in [("title", &h.title), ("artist", &h.artist), ("album", &h.album), ("filename", &h.filename)] {
            if let Some(v) = v {
                q.push((k, v.as_str()));
            }
        }
        if !dur.is_empty() {
            q.push(("duration", &dur));
        }
        self.send("POST", "/identify/audio", &q, Body::Bytes(clip, mime), true).map_err(|f| f.message)?.ok_or_else(|| "Empty answer".into())
    }

    pub fn album_info(&self, artist: &str, album: &str) -> Result<AlbumInfo, String> {
        self.get("/enrich/album", &[("artist", artist), ("album", album)])
    }
    pub fn artist_info(&self, name: &str) -> Result<ArtistInfo, String> {
        self.get("/enrich/artist", &[("name", name)])
    }

    /* ───────────── Headphone EQ ───────────── */

    pub fn eq_search(&self, q: &str) -> Result<Vec<HeadphoneProfile>, String> {
        self.get("/eq/search", &[("q", q)])
    }
    pub fn eq_profile(&self, path: &str) -> Result<HeadphoneProfile, String> {
        self.get("/eq/profile", &[("path", path)])
    }
}

/// What a file says about itself, sent to `/identify`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Hints {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
}

/// Percent-encode a path segment (ids look like `audius:D7KyD`).
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The server's `{error:{message}}`, or a plain description of the status.
fn server_message(status: u16, body: &str) -> String {
    let msg = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.pointer("/error/message").and_then(|m| m.as_str()).map(str::to_owned))
        .filter(|m| !m.is_empty());
    match (status, msg) {
        (_, Some(m)) => m,
        (404, None) => "Not found (404)".into(),
        (429, None) => "The server is busy — try again in a minute (429)".into(),
        (s, None) => format!("The server answered {s}"),
    }
}

fn describe(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(c) => server_message(*c, ""),
        ureq::Error::Timeout(_) => "The server took too long to answer".into(),
        ureq::Error::Io(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => "Can't reach the server — check your connection".into(),
        other => format!("Network error: {other}"),
    }
}

/// Download a URL fully (artwork). Capped at 20 MB.
pub fn download(agent: &Agent, url: &str) -> Result<Vec<u8>, String> {
    let res = agent.get(url).call().map_err(|e| describe(&e))?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    let mut buf = Vec::new();
    res.into_body().into_reader().take(20 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(base: &str) -> Api {
        Api::new(base, SharedSession::default())
    }

    #[test]
    #[ignore = "needs the network"]
    fn tls_uses_the_system_store() {
        let a = agent(Some(Duration::from_secs(20)));
        let r = a.get("https://api.github.com/zen").call();
        assert!(r.is_ok(), "{r:?}");
    }

    #[test]
    fn encodes_ids() {
        assert_eq!(enc("audius:D7KyD"), "audius:D7KyD");
        assert_eq!(enc("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn base_url() {
        assert_eq!(api("https://x.app/").base, "https://x.app/v1");
        assert_eq!(api("https://x.app/v1").base, "https://x.app/v1");
    }

    #[test]
    fn server_errors_are_readable() {
        assert_eq!(server_message(401, r#"{"error":{"code":"unauthorized","message":"Email or password is incorrect"}}"#), "Email or password is incorrect");
        assert_eq!(server_message(500, "<html>"), "The server answered 500");
    }
}

#[cfg(test)]
mod live {
    //! Against a locally running backend: `PORT=4077 STORE=memory npx tsx src/index.ts`.
    use super::*;

    #[test]
    #[ignore = "needs the backend on localhost:4077"]
    fn account_flow() {
        let session = SharedSession::default();
        let api = Api::new("http://127.0.0.1:4077", session.clone());
        let cfg = api.config().unwrap();
        assert!(cfg.registration);
        // Server-side validation comes back readable.
        let e = api.register("x@example.com", "short", "X").unwrap_err();
        assert!(e.contains("8 characters"), "{e}");
        let email = format!("desk{}@example.com", std::process::id());
        let u = api.register(&email, "correct horse battery staple", "Desk Test").unwrap();
        assert_eq!(u.display_name, "Desk Test");
        assert!(api.signed_in());
        assert_eq!(api.whoami().unwrap().email, email);
        // Wrong password message.
        let other = Api::new("http://127.0.0.1:4077", SharedSession::default());
        assert_eq!(other.login(&email, "nope nope nope").unwrap_err(), "Email or password is incorrect");
        // Playlists.
        let p = api.create_playlist("Late night drive", &[]).unwrap();
        assert_eq!(api.my_playlists().unwrap().len(), 1);
        assert_eq!(api.rename_playlist(&p.id, "Late night").unwrap().title, "Late night");
        api.delete_playlist(&p.id).unwrap();
        assert!(api.my_playlists().unwrap().is_empty());
        assert!(api.likes().unwrap().is_empty());
        assert!(api.history().unwrap().is_empty());
        // An expired access token is refreshed transparently.
        session.lock().access = Some("garbage".into());
        let v = session.lock().version;
        assert_eq!(api.whoami().unwrap().email, email);
        assert!(session.lock().version > v);
        // Rename, change password (other sessions end), sign in again.
        assert_eq!(api.rename("Desk Two").unwrap().display_name, "Desk Two");
        api.change_password("correct horse battery staple", "another long pass phrase").unwrap();
        assert!(api.whoami().is_ok());
        let again = Api::new("http://127.0.0.1:4077", SharedSession::default());
        again.login(&email, "another long pass phrase").unwrap();
        // A revoked refresh token marks the session expired.
        api.logout();
        assert!(!api.signed_in());
        again.delete_account("another long pass phrase").unwrap();
        let e = Api::new("http://127.0.0.1:4077", SharedSession::default()).login(&email, "another long pass phrase").unwrap_err();
        assert_eq!(e, "Email or password is incorrect");
    }

    #[test]
    #[ignore = "needs the backend on localhost:4077"]
    fn identify_without_ai() {
        let api = Api::new("http://127.0.0.1:4077", SharedSession::default());
        // Without internet the server can't reach LRCLIB, but the contract must hold.
        let h = Hints { title: None, artist: None, album: None, duration: Some(200), filename: Some("Linkin Park - Numb.flac".into()) };
        match api.identify(&h) {
            Ok(r) => println!("identify: match={:?} lyrics={} canListen={}", r.r#match, r.lyrics.is_some(), r.can_listen),
            Err(e) => println!("identify error (expected offline): {e}"),
        }
        let clip = crate::ident::make_clip(std::path::Path::new("/tmp/flac/a_16_44_300s.flac")).unwrap();
        match api.identify_audio(&clip, "audio/wav", &h) {
            Ok(r) => println!("listen: {:?}", r.r#match),
            Err(e) => println!("listen error: {e}"),
        }
    }
}
