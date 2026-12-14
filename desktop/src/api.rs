//! Client for Aura's backend (same API as the phone app). Blocking; called from worker threads.

use std::io::Read;
use std::time::Duration;

use serde::de::DeserializeOwned;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::model::*;

pub const DEFAULT_SERVER: &str = "https://aura-music-api-seven.vercel.app";

#[derive(Clone)]
pub struct Api {
    base: String,
    agent: Agent,
}

/// One HTTP agent for everything (connection reuse), using the OS's own TLS.
pub fn agent(timeout: Option<Duration>) -> Agent {
    Agent::config_builder()
        // Windows' own certificate store. (ureq's default with native-tls is its bundled Mozilla list
        // *instead of* the system store, which Windows' TLS rejects: "unable to find any
        // user-specified roots in the final cert chain".)
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .timeout_global(timeout)
        .user_agent(concat!("Aura-Desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

impl Api {
    pub fn new(server: &str) -> Self {
        let s = server.trim().trim_end_matches('/');
        let base = if s.ends_with("/v1") { s.to_owned() } else { format!("{s}/v1") };
        Self { base, agent: agent(Some(Duration::from_secs(25))) }
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T, String> {
        let mut req = self.agent.get(format!("{}{}", self.base, path));
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        let mut res = req.call().map_err(|e| describe(&e))?;
        let env: Envelope<T> = res.body_mut().with_config().limit(16 * 1024 * 1024).read_json().map_err(|e| format!("Bad answer from the server: {e}"))?;
        Ok(env.data)
    }

    pub fn health(&self) -> Result<(), String> {
        self.get::<serde_json::Value>("/health", &[]).map(|_| ())
    }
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
        let dur = (t.duration_ms / 1000).to_string();
        let artist = t.artists.first().map(|a| a.name.clone()).unwrap_or_default();
        let album = t.album.as_ref().map(|a| a.title.clone()).unwrap_or_default();
        let q: Vec<(&str, &str)> = if t.is_local() {
            let mut q = vec![("title", t.title.as_str()), ("artist", artist.as_str()), ("duration", dur.as_str())];
            if !album.is_empty() {
                q.push(("album", album.as_str()));
            }
            q
        } else {
            vec![("trackId", t.id.as_str())]
        };
        match self.get::<Lyrics>("/lyrics", &q) {
            Ok(l) => Ok(Some(l)),
            Err(e) if e.contains("404") => Ok(None),
            Err(e) => Err(e),
        }
    }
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

fn describe(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(404) => "Not found (404)".into(),
        ureq::Error::StatusCode(429) => "The server is busy — try again in a minute (429)".into(),
        ureq::Error::StatusCode(c) => format!("The server answered {c}"),
        ureq::Error::Timeout(_) => "The server took too long to answer".into(),
        ureq::Error::Io(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => "Can't reach the server — check your connection".into(),
        other => format!("Network error: {other}"),
    }
}

/// Download a URL fully (artwork). Capped at 20 MB.
pub fn download(agent: &Agent, url: &str) -> Result<Vec<u8>, String> {
    let res = agent.get(url).call().map_err(|e| describe(&e))?;
    let mut buf = Vec::new();
    res.into_body().into_reader().take(20 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the network"]
    fn tls_uses_the_system_store() {
        let a = agent(Some(Duration::from_secs(20)));
        let r = a.get("https://api.github.com/zen").call();
        // Any HTTP answer (even 403) means the TLS handshake worked.
        assert!(r.is_ok() || matches!(r, Err(ureq::Error::StatusCode(_))), "{r:?}");
        let old: Agent = Agent::config_builder().tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build()).build().into();
        println!("old config: {:?}", old.get("https://api.github.com/zen").call().map(|r| r.status()));
    }
    #[test]
    fn base_url() {
        assert_eq!(Api::new("https://x.app/").base, "https://x.app/v1");
        assert_eq!(Api::new("https://x.app/v1").base, "https://x.app/v1");
    }
    #[test]
    fn encodes_ids() {
        assert_eq!(enc("audius:D7KyD"), "audius:D7KyD");
        assert_eq!(enc("a b/c"), "a%20b%2Fc");
    }
}
