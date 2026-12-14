//! Songs on this PC as albums and artists, with details from the web (/enrich: Deezer,
//! MusicBrainz, Wikipedia via your server) — like the phone's "On this phone".

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use rust_glass::prelude::*;

use super::AuraApp;
use crate::jobs::Msg;
use crate::model::*;
use crate::pages::Load;
use crate::ui::*;

pub struct LocalAlbum {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub year: Option<String>,
    pub tracks: Vec<Track>,
}

pub struct LocalArtist {
    pub name: String,
    pub tracks: Vec<Track>,
    pub albums: Vec<String>,
}

fn album_artist(t: &Track) -> String {
    t.file.as_ref().and_then(|f| f.album_artist.clone()).unwrap_or_else(|| t.artists.first().map(|a| a.name.clone()).unwrap_or_default())
}

fn songs(n: usize) -> String {
    if n == 1 { "1 song".into() } else { format!("{n} songs") }
}

pub fn album_key(t: &Track) -> Option<String> {
    let a = t.album.as_ref()?;
    Some(format!("{}\u{1}{}", album_artist(t).to_lowercase(), a.title.to_lowercase()))
}

/// Groups songs into albums (album artist + title) and artists (first artist).
pub fn group(tracks: &[Track]) -> (Vec<LocalAlbum>, Vec<LocalArtist>) {
    let mut albums: HashMap<String, LocalAlbum> = HashMap::new();
    let mut artists: HashMap<String, LocalArtist> = HashMap::new();
    for t in tracks {
        if let Some(k) = album_key(t) {
            let e = albums.entry(k.clone()).or_insert_with(|| LocalAlbum {
                key: k,
                title: t.album.as_ref().map(|a| a.title.clone()).unwrap_or_default(),
                artist: album_artist(t),
                year: None,
                tracks: vec![],
            });
            if e.year.is_none() {
                e.year = t.file.as_ref().and_then(|f| f.year.clone());
            }
            e.tracks.push(t.clone());
        }
        if let Some(a) = t.artists.first().filter(|a| !a.name.is_empty()) {
            let e = artists.entry(a.name.to_lowercase()).or_insert_with(|| LocalArtist { name: a.name.clone(), tracks: vec![], albums: vec![] });
            e.tracks.push(t.clone());
            if let Some(k) = album_key(t)
                && !e.albums.contains(&k)
            {
                e.albums.push(k);
            }
        }
    }
    let mut albums: Vec<LocalAlbum> = albums.into_values().collect();
    for a in &mut albums {
        a.tracks.sort_by_key(|t| {
            let f = t.file.as_deref();
            (f.and_then(|f| f.disc_no).unwrap_or(1), f.and_then(|f| f.track_no).unwrap_or(999), t.title.to_lowercase())
        });
    }
    albums.sort_by(|a, b| (a.artist.to_lowercase(), a.year.clone(), a.title.to_lowercase()).cmp(&(b.artist.to_lowercase(), b.year.clone(), b.title.to_lowercase())));
    let mut artists: Vec<LocalArtist> = artists.into_values().collect();
    artists.sort_by_key(|a| a.name.to_lowercase());
    (albums, artists)
}

impl AuraApp {
    /// Albums and artists of the songs on this PC (regrouped when the songs change).
    pub(super) fn groups(&mut self) -> (Rc<Vec<LocalAlbum>>, Rc<Vec<LocalArtist>>) {
        if self.x.groups.as_ref().is_none_or(|g| g.0 != self.lib.generation) {
            let (a, b) = group(&self.lib.local);
            self.x.groups = Some((self.lib.generation, Rc::new(a), Rc::new(b)));
        }
        let g = self.x.groups.as_ref().unwrap();
        (g.1.clone(), g.2.clone())
    }

    /// Details for a PC album (cover, summary…), from the disk cache or the web.
    pub(super) fn ensure_album_info(&mut self, artist: &str, title: &str, key: &str) {
        if artist.is_empty() || title.is_empty() || matches!(self.x.album_info.get(key), Some(Load::Loading)) {
            return;
        }
        if !stale(self.x.web.albums.get(key)) {
            if let Some(d) = self.x.web.albums.get(key).and_then(|c| c.data.clone()) {
                self.x.album_info.insert(key.to_owned(), Load::Ready(d));
            }
            return;
        }
        self.x.album_info.insert(key.to_owned(), Load::Loading);
        let (a, t, k) = (artist.to_owned(), title.to_owned(), key.to_owned());
        self.bg(move |api| api.album_info(&a, &t), move |app, _, r| app.store_album_info(k, r));
    }

    pub(super) fn ensure_artist_info(&mut self, name: &str) {
        let key = name.to_lowercase();
        if name.is_empty() || matches!(self.x.artist_info.get(&key), Some(Load::Loading)) {
            return;
        }
        if !stale(self.x.web.artists.get(&key)) {
            if let Some(d) = self.x.web.artists.get(&key).and_then(|c| c.data.clone()) {
                self.x.artist_info.insert(key, Load::Ready(d));
            }
            return;
        }
        self.x.artist_info.insert(key.clone(), Load::Loading);
        let n = name.to_owned();
        self.bg(move |api| api.artist_info(&n), move |app, _, r| app.store_artist_info(key, r));
    }

    fn store_album_info(&mut self, key: String, r: Result<AlbumInfo, String>) {
        match r {
            Ok(info) => {
                self.x.web.put_album(&key, Some(info.clone()));
                self.x.album_info.insert(key, Load::Ready(info));
                self.apply_covers();
            }
            // "Not found" is remembered (asked again tomorrow); a network problem isn't.
            Err(e) if e.contains("404") || e.contains("ot found") => {
                self.x.web.put_album(&key, None);
                self.x.album_info.insert(key, Load::Failed(e));
            }
            Err(e) => {
                self.x.album_info.insert(key, Load::Failed(e));
            }
        }
    }

    fn store_artist_info(&mut self, key: String, r: Result<ArtistInfo, String>) {
        match r {
            Ok(info) => {
                self.x.web.put_artist(&key, Some(info.clone()));
                self.x.artist_info.insert(key, Load::Ready(info));
            }
            Err(e) if e.contains("404") || e.contains("ot found") => {
                self.x.web.put_artist(&key, None);
                self.x.artist_info.insert(key, Load::Failed(e));
            }
            Err(e) => {
                self.x.artist_info.insert(key, Load::Failed(e));
            }
        }
    }

    /// Puts web album covers on songs on this PC (used when the file has no cover of its own).
    pub(super) fn apply_covers(&mut self) {
        let covers: HashMap<&String, &String> = self.x.web.albums.iter().filter_map(|(k, c)| Some((k, c.data.as_ref()?.cover.as_ref()?))).collect();
        if covers.is_empty() {
            return;
        }
        let fill = |t: &mut Track| -> bool {
            if !t.is_local() {
                return false;
            }
            let Some(url) = album_key(t).and_then(|k| covers.get(&k).map(|u| (*u).clone())) else { return false };
            if t.artwork.large.as_deref() == Some(url.as_str()) {
                return false;
            }
            t.artwork = Artwork { small: Some(url.clone()), medium: Some(url.clone()), large: Some(url) };
            true
        };
        let mut changed = false;
        for t in self.lib.local.iter_mut().chain(self.lib.liked.iter_mut()).chain(self.lib.history.iter_mut()) {
            changed |= fill(t);
        }
        for p in self.lib.playlists.iter_mut() {
            for t in p.tracks.iter_mut() {
                changed |= fill(t);
            }
        }
        for t in self.queue.tracks.iter_mut() {
            changed |= fill(t);
        }
        if changed {
            self.lib.generation += 1;
            self.lib.mark_dirty();
        }
    }

    /// Covers and details for every album and artist on this PC that hasn't been looked up
    /// recently — one request every ~0.8 s (inside the server's limits). `force` asks again
    /// about the ones that had nothing; a second call stops it.
    pub(super) fn enrich_all(&mut self, force: bool) {
        if self.x.enrich.is_some() {
            if force {
                self.x.enrich_cancel.store(true, Ordering::SeqCst);
            }
            return;
        }
        let (albums, artists) = self.groups();
        fn want<T>(c: Option<&Cached<T>>, force: bool) -> bool {
            if force { c.is_none_or(|c| c.data.is_none()) || stale(c) } else { stale(c) }
        }
        let todo_albums: Vec<(String, String, String)> = albums
            .iter()
            .filter(|a| !a.artist.is_empty() && want(self.x.web.albums.get(&a.key), force))
            .map(|a| (a.key.clone(), a.artist.clone(), a.title.clone()))
            .collect();
        let todo_artists: Vec<(String, String)> = artists
            .iter()
            .filter(|a| want(self.x.web.artists.get(&a.name.to_lowercase()), force))
            .map(|a| (a.name.to_lowercase(), a.name.clone()))
            .collect();
        let total = todo_albums.len() + todo_artists.len();
        if total == 0 {
            return;
        }
        crate::log::line(format!("looking up {} albums and {} artists on the web", todo_albums.len(), todo_artists.len()));
        let cancel = Arc::new(AtomicBool::new(false));
        self.x.enrich_cancel = cancel.clone();
        self.x.enrich = Some((0, total, String::new()));
        let api = self.api.clone();
        let post = self.jobs.poster();
        std::thread::Builder::new()
            .name("aura-covers".into())
            .spawn(move || {
                let mut done = 0;
                let mut stop = |e: &str| e.contains("429") || e.contains("busy") || e.contains("Can't reach");
                for (key, artist, title) in todo_albums {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let label = title.clone();
                    post.post(Msg::Apply(Box::new(move |app, _| app.x.enrich = Some((done, total, label)))));
                    let r = api.album_info(&artist, &title);
                    let halt = r.as_ref().err().is_some_and(|e| stop(e));
                    post.post(Msg::Apply(Box::new(move |app, _| app.store_album_info(key, r))));
                    done += 1;
                    if halt {
                        cancel.store(true, Ordering::SeqCst);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(800));
                }
                for (key, name) in todo_artists {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let label = name.clone();
                    post.post(Msg::Apply(Box::new(move |app, _| app.x.enrich = Some((done, total, label)))));
                    let r = api.artist_info(&name);
                    let halt = r.as_ref().err().is_some_and(|e| stop(e));
                    post.post(Msg::Apply(Box::new(move |app, _| app.store_artist_info(key, r))));
                    done += 1;
                    if halt {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(800));
                }
                post.post(Msg::Apply(Box::new(move |app, _| {
                    app.x.enrich = None;
                    crate::log::line(format!("web lookup finished: {done} of {total}"));
                })));
            })
            .ok();
    }
}

/* ───────────── Web details cache ───────────── */

const FRESH_SECS: u64 = 30 * 24 * 3600;
const RETRY_EMPTY_SECS: u64 = 24 * 3600;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cached<T> {
    pub at: u64,
    pub data: Option<T>,
}

fn stale<T>(c: Option<&Cached<T>>) -> bool {
    match c {
        None => true,
        Some(c) => crate::ident::now().saturating_sub(c.at) > if c.data.is_some() { FRESH_SECS } else { RETRY_EMPTY_SECS },
    }
}

/// Album / artist details from the web, kept between runs (`web-info.json`).
#[derive(Default, Serialize, Deserialize)]
pub struct WebInfo {
    #[serde(default)]
    pub albums: HashMap<String, Cached<AlbumInfo>>,
    #[serde(default)]
    pub artists: HashMap<String, Cached<ArtistInfo>>,
    #[serde(skip)]
    dirty: bool,
}

impl WebInfo {
    pub fn load() -> Self {
        std::fs::read(crate::library::data_dir().join("web-info.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn put_album(&mut self, key: &str, data: Option<AlbumInfo>) {
        self.albums.insert(key.to_owned(), Cached { at: crate::ident::now(), data });
        self.dirty = true;
    }
    fn put_artist(&mut self, key: &str, data: Option<ArtistInfo>) {
        self.artists.insert(key.to_owned(), Cached { at: crate::ident::now(), data });
        self.dirty = true;
    }
    pub fn save_if_dirty(&mut self) {
        if self.dirty {
            self.dirty = false;
            let _ = std::fs::write(crate::library::data_dir().join("web-info.json"), serde_json::to_vec(self).unwrap_or_default());
        }
    }
}

/* ───────────── Pages ───────────── */

pub enum LocalEv {
    FindLyrics,
    Covers,
}

/// "On this PC": songs / albums / artists, folders, and the lyrics finder.
#[allow(clippy::too_many_arguments)]
pub fn local_page(
    ui: &mut Ui,
    k: &mut Kit,
    tab: &mut usize,
    filter: &mut String,
    albums: &[LocalAlbum],
    artists: &[LocalArtist],
    scanning: bool,
    batch: Option<&(usize, usize, String)>,
    enrich: Option<&(usize, usize, String)>,
    artist_info: &HashMap<String, Load<ArtistInfo>>,
    ev: &mut Option<LocalEv>,
    bottom: f32,
) {
    let folders = k.lib.folders.clone();
    page_title(ui, "On this PC");
    ui.horizontal(|ui| {
        if ui.add(Button::new("Add a music folder").icon(Icon::Folder).prominent()).clicked() {
            k.acts.push(Action::AddFolder);
        }
        if !folders.is_empty() && ui.add(Button::new(if scanning { "Scanning…" } else { "Rescan" }).icon(Icon::Download)).clicked() && !scanning {
            k.acts.push(Action::Rescan);
        }
        if !k.lib.local.is_empty() {
            let label = match batch {
                Some((i, n, _)) => format!("Finding lyrics {}/{} — Stop", i + 1, n),
                None => "Find lyrics for all songs".into(),
            };
            if ui.add(Button::new(&label).icon(Icon::Flash)).clicked() {
                *ev = Some(LocalEv::FindLyrics);
            }
            let label = match enrich {
                Some((i, n, _)) => format!("Getting covers {}/{} — Stop", i + 1, n),
                None => "Get covers & details".into(),
            };
            if ui.add(Button::new(&label).icon(Icon::Photo)).clicked() {
                *ev = Some(LocalEv::Covers);
            }
        }
    });
    if let Some((_, _, label)) = enrich.filter(|b| !b.2.is_empty()) {
        ui.caption(&format!("Looking up “{label}” on the web — covers, artist photos, album details"));
    }
    if let Some((_, _, label)) = batch.filter(|b| !b.2.is_empty()) {
        ui.caption(&format!("Looking up “{label}” — tags and file names first, AI when they're messy"));
    }
    if folders.is_empty() {
        ui.space(12.0);
        ui.secondary("Add the folders your music is in (FLAC, ALAC, WAV, AIFF, MP3, AAC, Ogg). You can also drop a folder onto the window.");
        return;
    }
    for (i, f) in folders.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.caption(f);
            if ui.add(Button::new("Remove").plain().small()).clicked() {
                k.acts.push(Action::RemoveFolder(i));
            }
        });
    }
    ui.space(6.0);
    ui.horizontal(|ui| {
        let labels = [format!("Songs · {}", k.lib.local.len()), format!("Albums · {}", albums.len()), format!("Artists · {}", artists.len())];
        let l: Vec<&str> = labels.iter().map(String::as_str).collect();
        ui.add(Segmented::new(tab, &l).width(420.0));
        ui.add(TextEdit::new(filter).hint("Filter").search().width(240.0));
    });
    ui.space(6.0);
    let q = filter.trim().to_lowercase();
    let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
    match *tab {
        0 => {
            let tracks: Vec<Track> = k
                .lib
                .local
                .iter()
                .filter(|t| hit(&t.title) || hit(&t.artist_names()) || t.album.as_ref().is_some_and(|a| hit(&a.title)))
                .cloned()
                .collect();
            if !tracks.is_empty() && ui.add(Button::new("Play all").icon(Icon::Play).small()).clicked() {
                k.acts.push(Action::Play { list: tracks.clone(), index: 0, context: "On this PC".into() });
            }
            ScrollArea::new().id("local").insets(0.0, bottom).show_rows(ui, ROW_H, tracks.len(), |ui, range| {
                for i in range {
                    let o = RowOpts { number: None, show_album: true, context: "On this PC", playlist: None };
                    track_row(ui, k, &tracks, i, &o);
                }
            });
        }
        1 => {
            let list: Vec<&LocalAlbum> = albums.iter().filter(|a| hit(&a.title) || hit(&a.artist)).collect();
            grid(ui, bottom, "local-albums", list.len(), |ui, i, size| {
                let a = list[i];
                let art = a.tracks.first().and_then(|t| t.art_key(1));
                let sub = match &a.year {
                    Some(y) => format!("{y} · {}", a.artist),
                    None => a.artist.clone(),
                };
                if card(ui, k, size, art.as_deref(), &a.title, &sub, CardShape::Square).clicked {
                    k.acts.push(Action::Open(Route::LocalAlbum(a.key.clone())));
                }
            });
        }
        _ => {
            let list: Vec<&LocalArtist> = artists.iter().filter(|a| hit(&a.name)).collect();
            grid(ui, bottom, "local-artists", list.len(), |ui, i, size| {
                let a = list[i];
                let photo = match artist_info.get(&a.name.to_lowercase()) {
                    Some(Load::Ready(info)) => info.image.clone(),
                    _ => None,
                };
                let art = photo.or_else(|| a.tracks.first().and_then(|t| t.art_key(1)));
                let sub = songs(a.tracks.len());
                if card(ui, k, size, art.as_deref(), &a.name, &sub, CardShape::Round).clicked {
                    k.acts.push(Action::Open(Route::LocalArtist(a.name.clone())));
                }
            });
        }
    }
}

/// Virtualised grid of cards.
fn grid(ui: &mut Ui, bottom: f32, id: &'static str, n: usize, mut cell: impl FnMut(&mut Ui, usize, f32)) {
    let w = ui.available_width();
    let cols = ((w + 18.0) / 196.0).floor().max(2.0) as usize;
    let size = (w - 18.0 * (cols as f32 - 1.0)) / cols as f32;
    let rows = n.div_ceil(cols);
    ScrollArea::new().id(id).insets(0.0, bottom).show_rows(ui, size + 66.0, rows, |ui, range| {
        for r in range {
            ui.horizontal(|ui| {
                ui.spacing = 18.0;
                for c in 0..cols {
                    let i = r * cols + c;
                    if i < n {
                        cell(ui, i, size);
                    }
                }
            });
            ui.space(18.0);
        }
    });
}

pub fn local_album_page(ui: &mut Ui, k: &mut Kit, a: Option<&LocalAlbum>, info: Option<&Load<AlbumInfo>>) {
    let Some(a) = a else {
        ui.space(40.0);
        ui.label("This album isn't on this PC any more.");
        return;
    };
    let total: u64 = a.tracks.iter().map(|t| t.duration_ms).sum();
    let info = match info {
        Some(Load::Ready(i)) => Some(i),
        _ => None,
    };
    let year = a.year.clone().or_else(|| info.and_then(|i| i.year.clone()));
    let mut meta = vec![a.artist.clone()];
    if let Some(y) = year {
        meta.push(y);
    }
    meta.push(songs(a.tracks.len()));
    meta.push(format!("{} min", total / 60_000));
    let art = a.tracks.first().and_then(|t| t.art_key(2));
    header(ui, k, art.as_deref(), false, "Album · on this PC", &a.title, &meta.join(" · "), &a.tracks, &a.title);
    for i in 0..a.tracks.len() {
        let n = a.tracks[i].file.as_ref().and_then(|f| f.track_no).map(|n| n as usize).unwrap_or(i + 1);
        let o = RowOpts { number: Some(n), show_album: false, context: &a.title, playlist: None };
        track_row(ui, k, &a.tracks, i, &o);
    }
    about(ui, info.and_then(|i| i.summary.as_deref()), info.and_then(|i| i.summary_source.as_ref()), info.map(|i| (i.genres.as_slice(), i.label.as_deref())));
}

pub fn local_artist_page(ui: &mut Ui, k: &mut Kit, a: Option<&LocalArtist>, albums: &[LocalAlbum], info: Option<&Load<ArtistInfo>>) {
    let Some(a) = a else {
        ui.space(40.0);
        ui.label("No songs by this artist on this PC any more.");
        return;
    };
    let info = match info {
        Some(Load::Ready(i)) => Some(i),
        _ => None,
    };
    let mut meta = vec![format!("{} on this PC", songs(a.tracks.len()))];
    if let Some(f) = info.and_then(|i| i.fans).filter(|f| *f > 0) {
        meta.push(format!("{} fans on Deezer", f));
    }
    let art = info.and_then(|i| i.image.clone()).or_else(|| a.tracks.first().and_then(|t| t.art_key(2)));
    header(ui, k, art.as_deref(), true, "Artist · on this PC", &a.name, &meta.join(" · "), &a.tracks, &a.name);
    let mine: Vec<&LocalAlbum> = albums.iter().filter(|x| a.albums.contains(&x.key)).collect();
    if !mine.is_empty() {
        section_title(ui, "Albums", None);
        let size = 170.0;
        shelf(ui, "local-artist-albums", size + 56.0, |ui| {
            for al in &mine {
                let art = al.tracks.first().and_then(|t| t.art_key(1));
                if card(ui, k, size, art.as_deref(), &al.title, al.year.as_deref().unwrap_or(""), CardShape::Square).clicked {
                    k.acts.push(Action::Open(Route::LocalAlbum(al.key.clone())));
                }
            }
        });
    }
    section_title(ui, "Songs", None);
    track_list(ui, k, &a.tracks, false, true, &a.name);
    about(ui, info.and_then(|i| i.summary.as_deref()), info.and_then(|i| i.summary_source.as_ref()), info.map(|i| (i.genres.as_slice(), None)));
}

fn about(ui: &mut Ui, summary: Option<&str>, src: Option<&SummarySource>, extra: Option<(&[String], Option<&str>)>) {
    let genres = extra.map(|e| e.0).unwrap_or(&[]);
    let label = extra.and_then(|e| e.1);
    if summary.is_none() && genres.is_empty() && label.is_none() {
        return;
    }
    section_title(ui, "About", None);
    ui.card(|ui| {
        if let Some(s) = summary {
            ui.label(s);
        }
        let mut bits = Vec::new();
        if !genres.is_empty() {
            bits.push(genres.join(", "));
        }
        if let Some(l) = label {
            bits.push(format!("Label: {l}"));
        }
        if !bits.is_empty() {
            ui.secondary(&bits.join(" · "));
        }
        if let Some(s) = src.filter(|s| !s.url.is_empty()) {
            ui.hyperlink(&format!("From {}", if s.name.is_empty() { "the web" } else { &s.name }), &s.url);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(title: &str, artist: &str, album: &str, no: u32) -> Track {
        Track {
            id: format!("local:{title}"),
            title: title.into(),
            artists: vec![NamedRef { id: String::new(), name: artist.into() }],
            album: Some(AlbumRef { id: String::new(), title: album.into() }),
            local_path: Some(format!("/m/{title}.flac")),
            file: Some(Box::new(FileInfo { track_no: Some(no), ..Default::default() })),
            ..Default::default()
        }
    }

    #[test]
    fn groups_albums_in_track_order() {
        let (albums, artists) = group(&[t("B", "X", "One", 2), t("A", "X", "One", 1), t("C", "Y", "Two", 1)]);
        assert_eq!(albums.len(), 2);
        let one = albums.iter().find(|a| a.title == "One").unwrap();
        assert_eq!(one.tracks[0].title, "A");
        assert_eq!(artists.len(), 2);
        assert_eq!(artists[0].albums.len(), 1);
    }
}
