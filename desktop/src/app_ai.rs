//! AI for songs on this PC (same pipeline as the phone):
//!   1. lyrics that came with the file (.lrc next to it, LYRICS tag) or found before (cached),
//!   2. the server's /identify: tags + file name → LRCLIB, with Groq AI cleaning up messy names,
//!   3. /identify/audio: a 20-second clip → Whisper → AI → LRCLIB (once per song, if allowed).
//! What the server learns (the real title / artist) fills in what the file's own tags lacked.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rust_glass::prelude::*;

use super::AuraApp;
use crate::api::Api;
use crate::ident;
use crate::jobs::Msg;
use crate::library;
use crate::model::*;
use crate::pages::Load;

/// What one lookup found.
struct Outcome {
    lyrics: Option<Lyrics>,
    /// From /identify, then (maybe) from /identify/audio.
    found: Option<Identification>,
    heard: Option<Identification>,
    listened: bool,
    error: Option<String>,
}

fn lookup(api: &Api, t: &Track, prev: Option<Ident>, listen: bool, force: bool, allow_listen: bool) -> Outcome {
    let mut out = Outcome { lyrics: None, found: None, heard: None, listened: false, error: None };
    if !force {
        if let Some(l) = ident::cached_lyrics(&t.id) {
            out.lyrics = Some(l);
            return out;
        }
    }
    if let Some(p) = &t.local_path
        && let Some(l) = library::file_lyrics(std::path::Path::new(p))
    {
        ident::cache_lyrics(&t.id, &l);
        out.lyrics = Some(l);
        return out;
    }
    let recent = prev.as_ref().is_some_and(|i| ident::now().saturating_sub(i.at) < ident::RETRY_SECS);
    if !listen && !force && prev.as_ref().is_some_and(|i| i.status == "nolyrics") && recent && !(allow_listen && prev.as_ref().is_some_and(|i| i.can_listen && !i.listened)) {
        return out;
    }
    let h = ident::hints(t);
    let mut can_listen = prev.as_ref().is_some_and(|i| i.can_listen);
    if !listen {
        if h.title.is_none() && h.filename.is_none() {
            return out;
        }
        match api.identify(&h) {
            Ok(res) => {
                can_listen = res.can_listen;
                if let Some(l) = &res.lyrics {
                    ident::cache_lyrics(&t.id, l);
                    out.lyrics = Some(l.clone());
                }
                out.found = Some(res);
                if out.lyrics.is_some() {
                    return out;
                }
            }
            Err(e) => {
                out.error = Some(e);
                return out;
            }
        }
    }
    let already = prev.as_ref().is_some_and(|i| i.listened);
    if listen || (can_listen && allow_listen && !already) {
        out.listened = true;
        let Some(path) = &t.local_path else { return out };
        match ident::make_clip(std::path::Path::new(path)).and_then(|clip| api.identify_audio(&clip, "audio/wav", &h)) {
            Ok(res) => {
                if let Some(l) = &res.lyrics {
                    ident::cache_lyrics(&t.id, l);
                    out.lyrics = Some(l.clone());
                }
                out.heard = Some(res);
            }
            Err(e) => out.error = Some(e),
        }
    }
    out
}

impl AuraApp {
    /// Lyrics for a song on this PC (into `self.lyrics`), identifying it on the way.
    pub(super) fn local_lyrics(&mut self, t: &Track, listen: bool, force: bool) {
        if force {
            ident::forget_lyrics(&t.id);
        }
        self.lyrics.insert(t.id.clone(), Load::Loading);
        if listen {
            self.x.listening.insert(t.id.clone());
        }
        let prev = self.x.idents.map.get(&t.id).cloned();
        let allow = self.settings.ai_listen && self.server_cfg.as_ref().is_none_or(|c| c.features.listen);
        let t2 = t.clone();
        self.bg(
            move |api| lookup(api, &t2, prev, listen, force, allow),
            {
                let t = t.clone();
                move |app: &mut AuraApp, ctx: &mut Context, o: Outcome| {
                    app.x.listening.remove(&t.id);
                    if let Some(res) = &o.found {
                        app.apply_ident(&t, res, false);
                    }
                    if let Some(res) = &o.heard {
                        app.apply_ident(&t, res, true);
                        if res.r#match.is_some() && res.lyrics.is_none() {
                            ctx.toast(Some(Icon::Info), "Aura recognised the song, but there are no lyrics for it");
                        }
                    } else if o.listened && o.error.is_none() {
                        let mut i = app.x.idents.map.get(&t.id).cloned().unwrap_or_default();
                        i.listened = true;
                        i.can_listen = false;
                        i.at = ident::now();
                        if i.status.is_empty() {
                            i.status = "nolyrics".into();
                        }
                        app.x.idents.set(&t.id, i);
                    }
                    match (o.lyrics, o.error) {
                        (Some(l), _) => {
                            app.lyrics.insert(t.id.clone(), Load::Ready(Some(l)));
                        }
                        (None, Some(e)) if listen => {
                            ctx.toast(Some(Icon::Warning), format!("Couldn't listen to it: {e}"));
                            app.lyrics.insert(t.id.clone(), Load::Ready(None));
                        }
                        (None, Some(e)) => {
                            app.lyrics.insert(t.id.clone(), Load::Failed(e));
                        }
                        (None, None) => {
                            app.lyrics.insert(t.id.clone(), Load::Ready(None));
                        }
                    }
                }
            },
        );
    }

    /// Records the server's answer and fills in a name the file's tags didn't have.
    fn apply_ident(&mut self, t: &Track, res: &Identification, listened: bool) {
        let prev = self.x.idents.map.get(&t.id).cloned();
        self.x.idents.set(
            &t.id,
            Ident {
                status: if res.lyrics.is_some() { "found".into() } else { "nolyrics".into() },
                matched: res.r#match.clone().or(prev.as_ref().and_then(|p| p.matched.clone())),
                can_listen: res.can_listen,
                listened: listened || prev.is_some_and(|p| p.listened),
                at: ident::now(),
            },
        );
        let Some(m) = &res.r#match else { return };
        let f = t.file.as_deref();
        let has_title = f.is_none_or(|f| !f.title_from_name);
        let has_artist = f.is_none_or(|f| !f.artist_from_name);
        if has_title && has_artist {
            return;
        }
        if m.confidence == "low" && m.source != "audio" && res.lyrics.is_none() {
            return;
        }
        let title = if has_title { t.title.clone() } else { m.title.clone() };
        let artist = if has_artist { t.artists.first().map(|a| a.name.clone()).unwrap_or_default() } else { m.artist.clone() };
        if let Some(nt) = self.lib.patch_local(&t.id, &title, &artist, m.album.as_deref()) {
            for q in self.queue.tracks.iter_mut().filter(|q| q.id == nt.id) {
                *q = nt.clone();
            }
        }
    }

    /// Identify every song on this PC that has no lyrics yet, one every couple of seconds
    /// (well inside the server's limits). Listening is left for when a song is played.
    pub(super) fn find_all_lyrics(&mut self, ctx: &mut Context) {
        if self.x.batch.is_some() {
            self.x.batch_cancel.store(true, Ordering::SeqCst);
            return;
        }
        let todo: Vec<Track> = self
            .lib
            .local
            .iter()
            .filter(|t| {
                let st = self.x.idents.map.get(&t.id).map(|i| i.status.as_str()).unwrap_or("");
                st != "found" && st != "nolyrics"
            })
            .cloned()
            .collect();
        if todo.is_empty() {
            ctx.toast(Some(Icon::Check), "Every song on this PC has been looked up");
            return;
        }
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.x.batch_cancel = cancel.clone();
        self.x.batch = Some((0, todo.len(), String::new()));
        let api = self.api.clone();
        let post = self.jobs.poster();
        std::thread::Builder::new()
            .name("aura-lyrics-batch".into())
            .spawn(move || {
                let total = todo.len();
                let mut found = 0;
                for (i, t) in todo.into_iter().enumerate() {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let label = t.title.clone();
                    post.post(Msg::Apply(Box::new(move |app, _| app.x.batch = Some((i, total, label)))));
                    let o = lookup(&api, &t, None, false, false, false);
                    if o.lyrics.is_some() {
                        found += 1;
                    }
                    let stop = o.error.as_deref().is_some_and(|e| e.contains("429") || e.contains("Can't reach") || e.contains("busy"));
                    post.post(Msg::Apply(Box::new(move |app, _| {
                        if let Some(res) = &o.found {
                            app.apply_ident(&t, res, false);
                        }
                        if let Some(l) = o.lyrics {
                            app.lyrics.insert(t.id.clone(), Load::Ready(Some(l)));
                        }
                    })));
                    if stop {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2200));
                }
                post.post(Msg::Apply(Box::new(move |app, ctx| {
                    app.x.batch = None;
                    ctx.toast(Some(Icon::Check), format!("Found lyrics for {found} of {total} songs"));
                })));
            })
            .ok();
    }
}
