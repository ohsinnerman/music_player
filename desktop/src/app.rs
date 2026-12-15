//! Aura for Windows: the window, navigation, the queue and the player.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rust_glass::prelude::*;
use rust_glass::input::Key;
use rust_glass::widgets::scroll::set_scroll_offset;

use crate::api::{Api, Session, SharedSession};
use crate::art::ArtCache;
use crate::audio::{Player, Snapshot, Source, Status};
use crate::jobs::{Jobs, Msg};
use crate::library::{self, Library};
use crate::media_keys::{MediaKey, MediaKeys};
use crate::model::*;
use crate::pages::{self, Load};
use crate::palette::{FALLBACK, Palette};
use crate::settings::Settings;
use crate::ui::*;
use crate::viz::{self, Analyser, Frame, Loopback, Tap};
use crate::viz2;
use account_ui::Extra;

#[cfg(feature = "shot")]
#[path = "demo.rs"]
pub mod demo;
pub(crate) use local_ui::{LocalAlbum, LocalArtist};
#[path = "app_account.rs"]
mod account_ui;
#[path = "app_ai.rs"]
mod ai_ui;
#[path = "app_local.rs"]
pub(crate) mod local_ui;
#[path = "app_sound.rs"]
mod sound_ui;
#[path = "app_cast.rs"]
mod cast_ui;

pub const LABEL: &str = concat!(env!("CARGO_PKG_VERSION"), "-beta");

const SIDEBAR_W: f32 = 236.0;
const BAR_H: f32 = 92.0;
const M: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Default)]
struct Queue {
    tracks: Vec<Track>,
    index: usize,
    context: String,
    shuffle: bool,
    repeat: Repeat,
    /// Order before shuffling, to restore it.
    original: Option<Vec<Track>>,
}

impl Queue {
    fn current(&self) -> Option<&Track> {
        self.tracks.get(self.index)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Lyrics,
    Queue,
    Visualizer,
}

pub struct AuraApp {
    settings: Settings,
    api: Arc<Api>,
    session: SharedSession,
    session_seen: u64,
    user: Option<User>,
    server_cfg: Option<ServerConfig>,
    /// UI state of the newer screens (accounts, AI, sound, casting, PC albums).
    x: Extra,
    jobs: Jobs,
    art: ArtCache,
    lib: Library,
    player: Player,
    tap: Arc<Tap>,
    analyser: Analyser,
    frame: Frame,
    loopback: Option<Loopback>,
    media: MediaKeys,

    route: Route,
    back: Vec<Route>,
    reset_scroll: bool,

    home: Option<Load<Vec<Section>>>,
    albums: HashMap<String, Load<Album>>,
    artists: HashMap<String, Load<ArtistDetail>>,
    playlists: HashMap<String, Load<Playlist>>,
    genres: HashMap<String, Load<GenrePage>>,
    lyrics: HashMap<String, Load<Option<Lyrics>>>,

    query: String,
    query_sent: String,
    search_due: Option<f64>,
    search_seq: u64,
    search: Option<Load<SearchResults>>,

    queue: Queue,
    snap: Snapshot,
    last_ended: u64,
    last_error: Option<String>,
    seek_drag: Option<f32>,
    radio_seed: Option<Track>,
    rng: u64,

    now_open: bool,
    tab: Tab,
    viz_pc: bool,

    scanning: bool,
    new_pl_open: bool,
    new_pl_name: String,
    new_pl_track: Option<Track>,
    server_edit: String,
    server_note: Option<Result<String, String>>,

    trunc: HashMap<(String, u32, String), String>,
    save_at: f64,
    media_at: f64,
    frame_time: f32,
    /// Fixed playhead for screenshots.
    demo_pos: Option<f64>,
}

impl AuraApp {
    pub fn new(settings: Settings) -> Self {
        let jobs = Jobs::new();
        let tap = Arc::new(Tap::default());
        let player = Player::new(tap.clone(), jobs.wake.clone());
        player.set_volume(settings.volume);
        let session: SharedSession = Arc::new(parking_lot::Mutex::new(Session { refresh: crate::account::load_refresh(), ..Default::default() }));
        let api = Arc::new(Api::new(&settings.server, session.clone()));
        let lib = Library::load();
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1;
        let server_edit = settings.server.clone();
        let mut app = Self {
            settings,
            api,
            session,
            session_seen: 0,
            user: None,
            server_cfg: None,
            x: Extra::default(),
            jobs,
            art: ArtCache::new(),
            lib,
            player,
            tap,
            analyser: Analyser::default(),
            frame: Frame::default(),
            loopback: None,
            media: MediaKeys::new(),
            route: Route::Home,
            back: Vec::new(),
            reset_scroll: false,
            home: None,
            albums: HashMap::new(),
            artists: HashMap::new(),
            playlists: HashMap::new(),
            genres: HashMap::new(),
            lyrics: HashMap::new(),
            query: String::new(),
            query_sent: String::new(),
            search_due: None,
            search_seq: 0,
            search: None,
            queue: Queue::default(),
            snap: Snapshot::default(),
            last_ended: 0,
            last_error: None,
            seek_drag: None,
            radio_seed: None,
            rng: seed,
            now_open: false,
            tab: Tab::Lyrics,
            viz_pc: false,
            scanning: false,
            new_pl_open: false,
            new_pl_name: String::new(),
            new_pl_track: None,
            server_edit,
            server_note: None,
            trunc: HashMap::new(),
            save_at: 0.0,
            media_at: 0.0,
            frame_time: 0.0,
            demo_pos: None,
        };
        app.x.idents = crate::ident::Store::load();
        app.x.web = local_ui::WebInfo::load();
        for (k, c) in &app.x.web.albums {
            if let Some(d) = &c.data {
                app.x.album_info.insert(k.clone(), Load::Ready(d.clone()));
            }
        }
        for (k, c) in &app.x.web.artists {
            if let Some(d) = &c.data {
                app.x.artist_info.insert(k.clone(), Load::Ready(d.clone()));
            }
        }
        app.apply_covers();
        app.load_home();
        if !app.lib.folders.is_empty() {
            app.rescan();
        }
        app.boot_account();
        app.apply_sound();
        app
    }

    /* ───────────── Loading ───────────── */

    fn load_home(&mut self) {
        self.home = Some(Load::Loading);
        let api = self.api.clone();
        self.jobs.spawn(move || Some(Msg::Home(api.home())));
    }

    fn ensure(&mut self, r: &Route) {
        let api = self.api.clone();
        match r {
            Route::Album(id) if !self.albums.contains_key(id) => {
                self.albums.insert(id.clone(), Load::Loading);
                let id = id.clone();
                self.jobs.spawn(move || Some(Msg::Album(id.clone(), api.album(&id))));
            }
            Route::Artist(id) if !self.artists.contains_key(id) => {
                self.artists.insert(id.clone(), Load::Loading);
                let id = id.clone();
                self.jobs.spawn(move || Some(Msg::Artist(id.clone(), api.artist(&id))));
            }
            Route::Playlist(id) if !self.playlists.contains_key(id) => {
                self.playlists.insert(id.clone(), Load::Loading);
                let id = id.clone();
                self.jobs.spawn(move || Some(Msg::Playlist(id.clone(), api.playlist(&id))));
            }
            Route::Genre(id) if !self.genres.contains_key(id) => {
                self.genres.insert(id.clone(), Load::Loading);
                let id = id.clone();
                self.jobs.spawn(move || Some(Msg::Genre(id.clone(), api.genre(&id))));
            }
            _ => {}
        }
    }

    fn retry(&mut self) {
        match self.route.clone() {
            Route::Home => self.load_home(),
            Route::Search => {
                self.query_sent.clear();
                self.search_due = Some(0.0);
            }
            r => {
                match &r {
                    Route::Album(id) => {
                        let _ = self.albums.remove(id);
                    }
                    Route::Artist(id) => {
                        let _ = self.artists.remove(id);
                    }
                    Route::Playlist(id) => {
                        let _ = self.playlists.remove(id);
                    }
                    Route::Genre(id) => {
                        let _ = self.genres.remove(id);
                    }
                    _ => {}
                }
                self.ensure(&r);
            }
        }
    }

    fn go(&mut self, r: Route) {
        if r == self.route {
            return;
        }
        self.ensure(&r);
        match &r {
            Route::MyPlaylist(id) => self.ensure_playlist_tracks(&id.clone()),
            Route::LocalAlbum(key) => {
                let (albums, _) = self.groups();
                if let Some(a) = albums.iter().find(|a| &a.key == key) {
                    let (artist, title) = (a.artist.clone(), a.title.clone());
                    self.ensure_album_info(&artist, &title, key);
                }
            }
            Route::LocalArtist(name) => self.ensure_artist_info(&name.clone()),
            _ => {}
        }
        let old = std::mem::replace(&mut self.route, r);
        self.back.push(old);
        if self.back.len() > 50 {
            self.back.remove(0);
        }
        self.reset_scroll = true;
        self.now_open = false;
    }

    fn go_back(&mut self) {
        if let Some(r) = self.back.pop() {
            self.route = r;
            self.reset_scroll = true;
        }
    }

    fn rescan(&mut self) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        let folders = self.lib.folders.clone();
        self.jobs.spawn(move || {
            let (tracks, errors) = library::scan(&folders);
            Some(Msg::LocalScan(tracks, errors))
        });
    }

    fn add_folder(&mut self, ctx: &mut Context, p: &Path) {
        if self.lib.add_folder(p) {
            ctx.toast(Some(Icon::Folder), format!("Added {}", p.display()));
            self.rescan();
        } else {
            ctx.toast(Some(Icon::Info), "That folder is already in your library");
        }
    }

    /* ───────────── Playback ───────────── */

    fn rand(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    fn shuffle_after(&mut self, from: usize) {
        let n = self.queue.tracks.len();
        if n <= from + 1 {
            return;
        }
        for i in (from + 2..n).rev() {
            let j = from + 1 + self.rand() as usize % (i - from);
            self.queue.tracks.swap(i, j);
        }
    }

    fn set_queue(&mut self, list: Vec<Track>, index: usize, context: String) {
        self.queue.tracks = list;
        self.queue.index = index.min(self.queue.tracks.len().saturating_sub(1));
        self.queue.context = context;
        self.queue.original = None;
        if self.queue.shuffle {
            self.queue.original = Some(self.queue.tracks.clone());
            let cur = self.queue.tracks.remove(self.queue.index);
            self.queue.tracks.insert(0, cur);
            self.queue.index = 0;
            self.shuffle_after(0);
        }
        self.play_current(true);
    }

    fn play_current(&mut self, autoplay: bool) {
        let Some(t) = self.queue.current().cloned() else {
            self.player.stop();
            return;
        };
        self.player.set_track_gain_db(crate::dsp::replay_gain_db(&self.settings.sound, t.file.as_deref()));
        // Lyrics first, so a TV screen can get them with the song.
        self.fetch_lyrics(&t);
        if self.casting() {
            self.player.stop();
            self.cast_load(&t, 0.0, autoplay);
        } else {
            let src = match &t.local_path {
                Some(p) => Source::File(PathBuf::from(p)),
                None => Source::Url(self.api.play_url(&t.id)),
            };
            self.player.load(src, 0.0, autoplay, t.duration_ms as f64 / 1000.0);
        }
        self.last_error = None;
        self.lib.played(&t);
        self.cloud_played(&t);
    }

    fn fetch_lyrics(&mut self, t: &Track) {
        if self.lyrics.contains_key(&t.id) {
            return;
        }
        if t.is_local() {
            self.local_lyrics(t, false, false);
            return;
        }
        self.lyrics.insert(t.id.clone(), Load::Loading);
        let api = self.api.clone();
        let t = t.clone();
        self.jobs.spawn(move || Some(Msg::Lyrics(t.id.clone(), api.lyrics(&t))));
    }

    fn next(&mut self, auto: bool) {
        let n = self.queue.tracks.len();
        if n == 0 {
            return;
        }
        if auto && self.queue.repeat == Repeat::One {
            self.play_current(true);
            return;
        }
        if self.queue.index + 1 < n {
            self.queue.index += 1;
        } else if self.queue.repeat == Repeat::All || !auto {
            self.queue.index = 0;
        } else {
            self.player.stop();
            self.cast_cmd(crate::cast::Cmd::Pause);
            return;
        }
        self.play_current(true);
    }

    fn seek_to(&mut self, t: f64) {
        if self.casting() {
            self.cast_cmd(crate::cast::Cmd::Seek(t));
        } else {
            self.player.seek(t);
        }
    }

    fn prev(&mut self) {
        if self.snap.position > 3.0 || self.queue.index == 0 {
            self.seek_to(0.0);
            return;
        }
        self.queue.index -= 1;
        self.play_current(true);
    }

    fn toggle(&mut self) {
        if self.casting() {
            match self.snap.status {
                Status::Playing | Status::Loading => self.cast_cmd(crate::cast::Cmd::Pause),
                Status::Paused if self.x.cast.as_ref().is_some_and(|c| c.status().state != crate::cast::State::Idle) => self.cast_cmd(crate::cast::Cmd::Play),
                _ => {
                    if let Some(t) = self.queue.current().cloned() {
                        let at = self.snap.position;
                        self.cast_load(&t, at, true);
                    }
                }
            }
            return;
        }
        match self.snap.status {
            Status::Playing | Status::Loading => self.player.pause(),
            Status::Paused => self.player.play(),
            Status::Idle | Status::Error => {
                if self.queue.current().is_some() {
                    self.play_current(true);
                }
            }
        }
    }

    fn toggle_shuffle(&mut self) {
        self.queue.shuffle = !self.queue.shuffle;
        if self.queue.shuffle {
            self.queue.original = Some(self.queue.tracks.clone());
            let i = self.queue.index;
            self.shuffle_after(i);
        } else if let Some(orig) = self.queue.original.take() {
            let cur = self.queue.current().map(|t| t.id.clone());
            self.queue.tracks = orig;
            self.queue.index = cur.and_then(|id| self.queue.tracks.iter().position(|t| t.id == id)).unwrap_or(0);
        }
    }

    fn cycle_repeat(&mut self) {
        self.queue.repeat = match self.queue.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
    }

    fn playing(&self) -> bool {
        self.demo_pos.is_some() || matches!(self.snap.status, Status::Playing | Status::Loading)
    }

    fn position(&self) -> f64 {
        self.seek_drag.map(|v| v as f64).or(self.demo_pos).unwrap_or(self.snap.position)
    }

    fn duration(&self) -> f64 {
        if self.snap.duration > 0.0 {
            self.snap.duration
        } else {
            self.queue.current().map(|t| t.duration_ms as f64 / 1000.0).unwrap_or(0.0)
        }
    }

    /* ───────────── Actions ───────────── */

    fn apply(&mut self, ctx: &mut Context, a: Action) {
        match a {
            Action::Play { list, index, context } => self.set_queue(list, index, context),
            Action::Shuffle { list, context } => {
                if list.is_empty() {
                    return;
                }
                self.queue.shuffle = true;
                let i = self.rand() as usize % list.len();
                self.set_queue(list, i, context);
            }
            Action::PlayNext(t) => {
                if self.queue.tracks.is_empty() {
                    self.set_queue(vec![t], 0, "Queue".into());
                } else {
                    let at = self.queue.index + 1;
                    self.queue.tracks.insert(at, t);
                    ctx.toast(Some(Icon::Forward), "Playing next");
                }
            }
            Action::AddToQueue(t) => {
                if self.queue.tracks.is_empty() {
                    self.set_queue(vec![t], 0, "Queue".into());
                } else {
                    self.queue.tracks.push(t);
                    ctx.toast(Some(Icon::Layers), "Added to queue");
                }
            }
            Action::ToggleLike(t) => {
                let on = self.lib.toggle_like(&t);
                self.cloud_like(&t, on);
                ctx.toast(Some(Icon::Heart), if on { "Added to Liked Songs" } else { "Removed from Liked Songs" });
            }
            Action::Open(r) => self.go(r),
            Action::AddToPlaylist(pid, t) => {
                if !self.cloud_playlist_add(ctx, &pid, &t) {
                    return;
                }
                if let Some(i) = self.lib.playlists.iter().position(|p| p.id == pid) {
                    let title = self.lib.playlists[i].title.clone();
                    if self.lib.add_to_playlist(i, &t) {
                        ctx.toast(Some(Icon::Check), format!("Added to {title}"));
                    } else {
                        ctx.toast(Some(Icon::Info), format!("Already in {title}"));
                    }
                }
            }
            Action::NewPlaylistWith(t) => {
                self.new_pl_track = Some(t);
                self.new_pl_name.clear();
                self.new_pl_open = true;
            }
            Action::NewPlaylist => {
                self.new_pl_track = None;
                self.new_pl_name.clear();
                self.new_pl_open = true;
            }
            Action::DeletePlaylist(pid) => {
                if self.route == Route::MyPlaylist(pid.clone()) {
                    self.route = Route::Library;
                }
                if !self.cloud_playlist_delete(&pid) {
                    return;
                }
                if let Some(i) = self.lib.playlists.iter().position(|p| p.id == pid) {
                    self.lib.delete_playlist(i);
                    if self.route == Route::MyPlaylist(pid) {
                        self.route = Route::Library;
                    }
                }
            }
            Action::RemoveFromPlaylist(pid, tid) => {
                if !self.cloud_playlist_remove(&pid, &tid) {
                    return;
                }
                if let Some(i) = self.lib.playlists.iter().position(|p| p.id == pid) {
                    self.lib.remove_from_playlist(i, &tid);
                }
            }
            Action::Radio(t) => {
                self.radio_seed = Some(t.clone());
                let api = self.api.clone();
                ctx.toast(Some(Icon::Wifi), format!("Starting radio from {}", t.title));
                self.jobs.spawn(move || Some(Msg::Radio(t.id.clone(), api.radio(&t.id))));
            }
            Action::QueueJump(i) => {
                if i < self.queue.tracks.len() {
                    self.queue.index = i;
                    self.play_current(true);
                }
            }
            Action::QueueRemove(i) => {
                if i < self.queue.tracks.len() && i != self.queue.index {
                    self.queue.tracks.remove(i);
                    if i < self.queue.index {
                        self.queue.index -= 1;
                    }
                }
            }
            Action::Seek(t) => self.seek_to(t),
            Action::RenamePlaylist(pid) => {
                let name = self.lib.playlists.iter().find(|p| p.id == pid).map(|p| p.title.clone()).unwrap_or_default();
                self.x.rename_pl = Some((pid, name));
            }
            Action::Listen(t) => {
                ctx.toast(Some(Icon::Flash), format!("Listening to “{}”…", t.title));
                self.local_lyrics(&t, true, false);
            }
            Action::FindLyricsAgain(t) => {
                self.x.idents.forget(&t.id);
                self.local_lyrics(&t, false, true);
            }
            Action::OpenCast => self.open_cast_sheet(),
            Action::SignIn => self.account_event(ctx, account_ui::AcctEv::SignIn),
            Action::AddFolder => {
                #[cfg(windows)]
                if let Some(p) = rfd::FileDialog::new().set_title("Add a music folder").pick_folder() {
                    self.add_folder(ctx, &p);
                }
                #[cfg(not(windows))]
                ctx.toast(Some(Icon::Folder), "Drop a folder onto the window to add it");
            }
            Action::RemoveFolder(i) => {
                self.lib.remove_folder(i);
                self.rescan();
            }
            Action::Rescan => self.rescan(),
        }
    }

    /* ───────────── Messages from workers ───────────── */

    fn pump(&mut self, ctx: &mut Context) {
        while let Ok(m) = self.jobs.rx.try_recv() {
            match m {
                Msg::Home(_) if self.demo_pos.is_some() => {}
                Msg::Home(r) => {
                    if let Err(e) = &r {
                        crate::log::line(format!("home failed: {e}"));
                    }
                    self.home = Some(to_load(r));
                }
                Msg::Search(seq, r) if seq == self.search_seq => self.search = Some(to_load(r)),
                Msg::Search(..) => {}
                Msg::Album(id, r) => {
                        let _ = self.albums.insert(id, to_load(r));
                    }
                Msg::Artist(id, r) => {
                        let _ = self.artists.insert(id, to_load(r));
                    }
                Msg::Playlist(id, r) => {
                        let _ = self.playlists.insert(id, to_load(r));
                    }
                Msg::Genre(id, r) => {
                        let _ = self.genres.insert(id, to_load(r));
                    }
                Msg::Lyrics(id, r) => {
                        let _ = self.lyrics.insert(id, to_load(r));
                    }
                Msg::Radio(id, r) => match r {
                    Ok(list) => {
                        let seed = self.radio_seed.take().filter(|t| t.id == id);
                        let mut q: Vec<Track> = seed.into_iter().collect();
                        q.extend(list.into_iter().filter(|t| t.id != id));
                        let title = q.first().map(|t| t.title.clone()).unwrap_or_default();
                        self.set_queue(q, 0, format!("{title} Radio"));
                    }
                    Err(e) => ctx.toast(Some(Icon::Warning), format!("Radio isn't available: {e}")),
                },
                Msg::Image { key, img } => self.art.arrived(ctx, key, img),
                Msg::LocalScan(tracks, errors) => {
                    self.scanning = false;
                    let n = tracks.len();
                    self.lib.set_local(tracks);
                    self.apply_covers();
                    self.enrich_all(false);
                    let extra = if errors.is_empty() { String::new() } else { format!(" ({} couldn't be read)", errors.len()) };
                    ctx.toast(Some(Icon::Folder), format!("{n} songs on this PC{extra}"));
                }
                Msg::ServerCheck(r) => {
                    self.server_note = Some(match r {
                        Ok(()) => {
                            let s = self.server_edit.trim().trim_end_matches('/').to_owned();
                            self.settings.server = s.clone();
                            self.settings.save();
                            self.api = Arc::new(Api::new(&s, self.session.clone()));
                            self.albums.clear();
                            self.artists.clear();
                            self.playlists.clear();
                            self.genres.clear();
                            self.load_home();
                            Ok("Connected and saved.".into())
                        }
                        Err(e) => {
                            crate::log::line(format!("server check failed: {e}"));
                            Err(e)
                        }
                    })
                }
                Msg::Toast(s) => ctx.toast(None, s),
                Msg::Apply(f) => f(self, ctx),
            }
        }
        while let Ok(k) = self.media.rx.try_recv() {
            match k {
                MediaKey::Play => self.player.play(),
                MediaKey::Pause | MediaKey::Stop => self.player.pause(),
                MediaKey::Toggle => self.toggle(),
                MediaKey::Next => self.next(false),
                MediaKey::Previous => self.prev(),
                MediaKey::SeekTo(t) => self.player.seek(t),
                MediaKey::SeekBy(d) => self.player.seek((self.snap.position + d).max(0.0)),
            }
        }
        self.snap = self.player.snapshot();
        if self.snap.ended != self.last_ended {
            self.last_ended = self.snap.ended;
            crate::log::line(format!("song finished at {:.1}s of {:.1}s", self.snap.position, self.snap.duration));
            self.next(true);
            self.snap = self.player.snapshot();
        }
        if self.casting() {
            self.cast_tick(ctx);
        }
        self.watch_session(ctx);
        if self.route == Route::Sound {
            self.eq_search_tick(ctx);
        }
        if self.snap.status == Status::Error && self.snap.error != self.last_error {
            self.last_error = self.snap.error.clone();
            let title = self.queue.current().map(|t| t.title.clone()).unwrap_or_default();
            let why = self.snap.error.clone().unwrap_or_default();
            crate::log::line(format!("playback error on {title}: {why}"));
            ctx.toast(Some(Icon::Warning), format!("Couldn't play {title}: {why}"));
        }
        // Search as you type, 300 ms after the last key.
        if self.query.trim() != self.query_sent.trim() && self.search_due.is_none() {
            self.search_due = Some(ctx.time + 0.3);
        }
        if let Some(due) = self.search_due {
            if ctx.time >= due {
                self.search_due = None;
                self.query_sent = self.query.clone();
                let q = self.query.trim().to_owned();
                if q.is_empty() {
                    self.search = None;
                } else {
                    self.search_seq += 1;
                    let seq = self.search_seq;
                    let api = self.api.clone();
                    if self.search.is_none() {
                        self.search = Some(Load::Loading);
                    }
                    self.jobs.spawn(move || Some(Msg::Search(seq, api.search(&q))));
                }
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64((due - ctx.time).max(0.01)));
            }
        }
    }

    /* ───────────── Drawing ───────────── */

    fn background(&mut self, ctx: &mut Context) {
        let key = self.queue.current().and_then(|t| t.art_key(2));
        let art = if self.settings.art_wallpaper { key.as_deref().and_then(|k| self.art.get_with_palette(&self.jobs, k)) } else { None };
        let pal = art.map(|a| a.1).unwrap_or(FALLBACK);
        let tint = ctx.animate(Id::new("wall"), art.is_some() as u32 as f32, Tuning::SMOOTH);
        let screen = ctx.screen;
        let mut p = ctx.background();
        let full = screen.expand(64.0);
        p.fill(full, 0.0, Color::hex(0x0A0A0D));
        if let Some((img, _)) = art {
            let side = screen.width().max(screen.height()) * 1.15;
            let r = Rect::from_center_size(screen.center(), vec2(side, side));
            p.image(r, 0.0, img, rect(0.0, 0.0, 1.0, 1.0), Color::white(0.55 * tint));
            p.blur(full, 0.0, 90.0);
        }
        // Ember glow from the cover's colours, then a dark veil so text stays readable.
        let glow = pal.vibrant.alpha(0.22 * tint + 0.10);
        p.gradient(full, 0.0, glow, Color::TRANSPARENT, vec2(0.6, 1.0));
        p.gradient(full, 0.0, Color::black(0.45), Color::black(0.82), vec2(0.0, 1.0));
    }

    fn sidebar(&mut self, ctx: &mut Context, acts: &mut Vec<Action>) {
        let s = ctx.screen;
        let r = rect(M, M, SIDEBAR_W, s.height() - BAR_H - M * 3.0);
        let route = self.route.clone();
        let mut sel = match route {
            Route::Home | Route::Genre(_) => 0,
            Route::Search | Route::Album(_) | Route::Artist(_) | Route::Playlist(_) => 1,
            Route::Library => 2,
            Route::Liked => 3,
            Route::Local => 4,
            Route::History => 5,
            Route::Settings | Route::Sound => 6,
            Route::LocalAlbum(_) | Route::LocalArtist(_) => 4,
            Route::MyPlaylist(_) => usize::MAX,
        };
        let lib = &self.lib;
        let who = self.user.as_ref().map(|u| (u.display_name.clone(), u.email.clone()));
        let syncing = self.x.syncing;
        Panel::new("sidebar", r).corner(26.0).padding(12.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.space(6.0);
                let c = rect(ui.cursor.x, ui.cursor.y + 4.0, 26.0, 26.0);
                ui.allocate(vec2(28.0, 34.0));
                let mut p = ui.painter();
                p.gradient(c, Corner::Radius(8.0), Color::hex(0xFF7A45), Color::hex(0xD8321E), vec2(0.4, 1.0));
                p.icon(c.center(), 15.0, Icon::Music, Color::WHITE);
                drop(p);
                ui.styled_text("Aura", style(21.0, Weight::Bold), Color::WHITE);
            });
            ui.space(8.0);
            let before = sel;
            let items = [
                (Icon::Home, "Home"),
                (Icon::Search, "Search"),
                (Icon::Grid, "Library"),
                (Icon::Heart, "Liked Songs"),
                (Icon::Folder, "On this PC"),
                (Icon::Calendar, "Recently played"),
                (Icon::Gear, "Settings"),
            ];
            let mut shown = if sel == usize::MAX { 99 } else { sel };
            if nav_list(ui, &mut shown, &items) && shown != before {
                sel = shown;
                acts.push(Action::Open(match sel {
                    0 => Route::Home,
                    1 => Route::Search,
                    2 => Route::Library,
                    3 => Route::Liked,
                    4 => Route::Local,
                    5 => Route::History,
                    _ => Route::Settings,
                }));
            }
            ui.space(12.0);
            ui.horizontal(|ui| {
                ui.space(8.0);
                let fg2 = ui.surface.secondary_color();
                ui.styled_text("PLAYLISTS", style(11.5, Weight::Bold), fg2);
            });
            ui.space(2.0);
            let h = ui.available_height() - 98.0;
            ScrollArea::new().id("side-playlists").height(h.max(40.0)).fade(0.0, 18.0).show(ui, |ui| {
                ui.spacing = 2.0;
                for p in &lib.playlists {
                    let w = ui.available_width();
                    let rr = ui.allocate_response(vec2(w, 34.0), Sense::Press);
                    let on = route == Route::MyPlaylist(p.id.clone());
                    if on || rr.hovered {
                        let c = if on { ui.surface.strong_fill_color() } else { ui.surface.fill_color() };
                        ui.painter().fill(rr.rect, Corner::Capsule, c);
                    }
                    let fg = ui.surface.text_color();
                    let l = ui.layout_text(&p.title, &style(14.0, Weight::Medium).wrap(w - 28.0));
                    ui.painter().text(vec2(rr.rect.min.x + 14.0, rr.rect.center().y - l.size.y.min(18.0) / 2.0), &l, fg);
                    if rr.clicked {
                        acts.push(Action::Open(Route::MyPlaylist(p.id.clone())));
                    }
                    let pid = p.id.clone();
                    let mut pick = None;
                    context_menu(ui.ctx, &rr, 200.0, |ui| {
                        if ui.add(MenuItem::new("Rename").icon(Icon::Pencil)).clicked() {
                            pick = Some(Action::RenamePlaylist(pid.clone()));
                        }
                        if ui.add(MenuItem::new("Delete playlist").icon(Icon::Trash).destructive()).clicked() {
                            pick = Some(Action::DeletePlaylist(pid.clone()));
                        }
                    });
                    if let Some(a) = pick {
                        ui.ctx.set_popup(rr.id.with("ctx"), false);
                        acts.push(a);
                    }
                }
            });
            if ui.add(Button::new("New playlist").icon(Icon::Plus).plain().small()).clicked() {
                acts.push(Action::NewPlaylist);
            }
            // Account.
            let w = ui.available_width();
            let ar = ui.allocate_response(vec2(w, 46.0), Sense::Click);
            if ar.hovered {
                let c = ui.surface.fill_color();
                ui.painter().fill(ar.rect, Corner::Radius(14.0), c);
            }
            let dot = Rect::from_center_size(vec2(ar.rect.min.x + 22.0, ar.rect.center().y), vec2(30.0, 30.0));
            let (fg, fg2) = (ui.surface.text_color(), ui.surface.secondary_color());
            match &who {
                Some((name, email)) => {
                    let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "A".into());
                    ui.painter().gradient(dot, Corner::Capsule, Color::hex(0xFF7A45), Color::hex(0x7A1FD6), vec2(1.0, 1.0));
                    let l = ui.layout_text(&initial, &style(14.0, Weight::Bold));
                    ui.painter().text(dot.center() - l.size / 2.0, &l, Color::WHITE);
                    let n = ui.layout_text(name, &style(13.5, Weight::Semibold).wrap(w - 60.0));
                    ui.painter().text(vec2(dot.max.x + 10.0, ar.rect.min.y + 6.0), &n, fg);
                    let sub = if syncing { "Syncing…" } else { email.as_str() };
                    let e = ui.layout_text(sub, &style(11.0, Weight::Regular).wrap(w - 60.0));
                    ui.painter().text(vec2(dot.max.x + 10.0, ar.rect.min.y + 25.0), &e, fg2);
                    if ar.clicked {
                        acts.push(Action::Open(Route::Settings));
                    }
                }
                None => {
                    ui.painter().fill(dot, Corner::Capsule, Color::white(0.1));
                    ui.painter().icon(dot.center(), 16.0, Icon::User, fg2);
                    let n = ui.layout_text("Sign in", &style(13.5, Weight::Semibold));
                    ui.painter().text(vec2(dot.max.x + 10.0, ar.rect.min.y + 6.0), &n, fg);
                    let e = ui.layout_text("Sync with your phone", &style(11.0, Weight::Regular));
                    ui.painter().text(vec2(dot.max.x + 10.0, ar.rect.min.y + 25.0), &e, fg2);
                    if ar.clicked {
                        acts.push(Action::SignIn);
                    }
                }
            }
        });
    }

    fn page(&mut self, ctx: &mut Context, acts: &mut Vec<Action>) {
        let s = ctx.screen;
        let r = rect(SIDEBAR_W + M * 2.0 + 8.0, 0.0, s.width() - SIDEBAR_W - M * 3.0 - 8.0, s.height());
        let bottom = BAR_H + M * 2.0 + 12.0;
        let reset = std::mem::take(&mut self.reset_scroll);
        let route = self.route.clone();
        let (lalbums, lartists) = self.groups();
        let mut local_ev = None;
        let has_back = !self.back.is_empty();
        let now_id = self.queue.current().map(|t| t.id.clone());
        let playing = self.playing();
        let mut retry = false;
        let mut go_back = false;
        let scanning = self.scanning;
        let mut k = Kit {
            art: &mut self.art,
            jobs: &self.jobs,
            lib: &self.lib,
            acts,
            now_id: now_id.as_deref(),
            playing,
            trunc: &mut self.trunc,
        };
        let (albums, artists, playlists, genres) = (&self.albums, &self.artists, &self.playlists, &self.genres);
        let (home, search, query) = (&self.home, &self.search, &mut self.query);
        let (ltab, lfilter, batch, enrich) = (&mut self.x.local_tab, &mut self.x.local_filter, self.x.batch.as_ref(), self.x.enrich.as_ref());
        let (album_info, artist_info) = (&self.x.album_info, &self.x.artist_info);
        region(ctx, "page", r, |ui| {
            if reset {
                for id in ["page", "liked", "local", "history", "myplaylist", "local-albums", "local-artists", "sound"] {
                    set_scroll_offset(ui, id, Vec2::ZERO);
                }
            }
            let back_btn = |ui: &mut Ui, go_back: &mut bool| {
                if has_back {
                    ui.space(4.0);
                    if ui.add(Button::icon_only(Icon::ChevronLeft).small()).clicked() {
                        *go_back = true;
                    }
                }
            };
            let long = |ui: &mut Ui, k: &mut Kit, go_back: &mut bool, id: &'static str, title: &str, sub: &str, tracks: &[Track], pl: Option<&str>| {
                ui.space(26.0);
                back_btn(ui, go_back);
                pages::long_list(ui, k, id, title, sub, tracks, pl, bottom);
            };
            match &route {
                Route::Liked => {
                    let t: Vec<Track> = k.lib.liked.clone();
                    long(ui, &mut k, &mut go_back, "liked", "Liked Songs", &format!("{} songs", t.len()), &t, None);
                }
                Route::History => {
                    let t: Vec<Track> = k.lib.history.clone();
                    long(ui, &mut k, &mut go_back, "history", "Recently played", &format!("{} songs", t.len()), &t, None);
                }
                Route::MyPlaylist(id) => match k.lib.playlists.iter().find(|p| &p.id == id).cloned() {
                    Some(p) => {
                        let sub = if p.remote { format!("Synced playlist · {} songs", p.len()) } else { format!("Playlist on this PC · {} songs", p.len()) };
                        long(ui, &mut k, &mut go_back, "myplaylist", &p.title, &sub, &p.tracks, Some(&p.id));
                    }
                    None => {
                        ui.space(40.0);
                        ui.label("This playlist was deleted.");
                    }
                },
                Route::Settings | Route::Sound => {}
                Route::Local => {
                    ui.space(26.0);
                    back_btn(ui, &mut go_back);
                    local_ui::local_page(ui, &mut k, ltab, lfilter, &lalbums, &lartists, scanning, batch, enrich, artist_info, &mut local_ev, bottom);
                }
                _ => {
                    ScrollArea::new().id("page").insets(26.0, bottom).fade(0.0, 30.0).show(ui, |ui| {
                        back_btn(ui, &mut go_back);
                        retry = match &route {
                            Route::Home => pages::home(ui, &mut k, home.as_ref()),
                            Route::Search => pages::search(ui, &mut k, query, search.as_ref()),
                            Route::Album(id) => pages::album(ui, &mut k, albums.get(id)),
                            Route::Artist(id) => pages::artist(ui, &mut k, artists.get(id)),
                            Route::Playlist(id) => pages::playlist(ui, &mut k, playlists.get(id)),
                            Route::Genre(id) => pages::genre(ui, &mut k, genres.get(id)),
                            Route::Library => {
                                pages::library(ui, &mut k);
                                false
                            }
                            Route::LocalAlbum(key) => {
                                local_ui::local_album_page(ui, &mut k, lalbums.iter().find(|a| &a.key == key), album_info.get(key));
                                false
                            }
                            Route::LocalArtist(name) => {
                                let a = lartists.iter().find(|a| &a.name == name);
                                local_ui::local_artist_page(ui, &mut k, a, &lalbums, artist_info.get(&name.to_lowercase()));
                                false
                            }
                            _ => false,
                        };
                    });
                }
            }
        });
        if route == Route::Settings {
            self.settings_page(ctx, r, bottom);
        }
        if route == Route::Sound {
            self.sound_page(ctx, r, bottom);
        }
        match local_ev {
            Some(local_ui::LocalEv::FindLyrics) => self.find_all_lyrics(ctx),
            Some(local_ui::LocalEv::Covers) => self.enrich_all(true),
            None => {}
        }
        if retry {
            self.retry();
        }
        if go_back {
            self.go_back();
        }
    }

    fn settings_page(&mut self, ctx: &mut Context, r: Rect, bottom: f32) {
        let mut test = false;
        let mut changed = false;
        let mut add = false;
        let mut remove: Option<usize> = None;
        let mut rescan = false;
        let mut open_log = false;
        let snap_dev = self.snap.device.clone();
        let st = &mut self.settings;
        let folders = self.lib.folders.clone();
        let note = self.server_note.clone();
        let edit = &mut self.server_edit;
        let local_n = self.lib.local.len();
        let user = self.user.clone();
        let syncing = self.x.syncing;
        let mut acct_ev: Option<account_ui::AcctEv> = None;
        let mut open_sound = false;
        let mut open_cast = false;
        let casting_to = self.x.cast.as_ref().map(|c| c.device.name.clone());
        let features = self.server_cfg.as_ref().map(|c| c.features.clone());
        let looked_up = self.x.idents.map.len();
        let mut find_all = false;
        let eq_on = st.sound.eq_enabled;
        region(ctx, "settings", r, |ui| {
            ScrollArea::new().id("settings").insets(26.0, bottom).show(ui, |ui| {
                ui.vertical(760.0_f32.min(ui.available_width()), |ui| {
                    page_title(ui, "Settings");
                    section_title(ui, "Account", None);
                    account_ui::account_card(ui, user.as_ref(), syncing, &mut acct_ev);
                    section_title(ui, "Server", Some("The Aura backend the app talks to. Your PC app and your phone use the same one."));
                    ui.card(|ui| {
                        ui.add(TextEdit::new(edit).hint(crate::api::DEFAULT_SERVER).icon(Icon::Link));
                        ui.horizontal(|ui| {
                            if ui.add(Button::new("Test & save").prominent()).clicked() {
                                test = true;
                            }
                            if ui.add(Button::new("Use default").plain()).clicked() {
                                *edit = crate::api::DEFAULT_SERVER.to_owned();
                                test = true;
                            }
                        });
                        match &note {
                            Some(Ok(m)) => {
                                ui.styled_text(m, style(13.0, Weight::Medium), Color::GREEN);
                            }
                            Some(Err(e)) => {
                                ui.styled_text(e, style(13.0, Weight::Medium), Color::hex(0xFF6B5A));
                            }
                            None => {}
                        }
                    });
                    section_title(ui, "Look", None);
                    ui.card(|ui| {
                        ui.label("Glass tint");
                        if ui.add(Slider::new(&mut st.glass_tint, 0.0..=1.0).tint(EMBER)).changed() {
                            changed = true;
                        }
                        if ui.add(Toggle::new(&mut st.art_wallpaper).label("Cover art behind everything").tint(EMBER)).changed() {
                            changed = true;
                        }
                        if ui.add(Toggle::new(&mut st.reduce_motion).label("Reduce motion").tint(EMBER)).changed() {
                            changed = true;
                        }
                    });
                    section_title(ui, "Music on this PC", Some(&format!("{local_n} songs")));
                    ui.card(|ui| {
                        for (i, f) in folders.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(f);
                                if ui.add(Button::new("Remove").plain().small()).clicked() {
                                    remove = Some(i);
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            if ui.add(Button::new("Add a folder").icon(Icon::Folder)).clicked() {
                                add = true;
                            }
                            if !folders.is_empty() && ui.add(Button::new("Rescan").plain()).clicked() {
                                rescan = true;
                            }
                        });
                    });
                    section_title(ui, "Songs on this PC — AI", Some("When a song's tags and file name aren't enough, your server can identify it (Groq AI) and find its lyrics."));
                    ui.card(|ui| {
                        if ui.add(Toggle::new(&mut st.ai_listen).label("Listen to identify songs (sends a 20-second clip)").tint(EMBER)).changed() {
                            changed = true;
                        }
                        match &features {
                            Some(f) if !f.ai => {
                                ui.caption("This server has no AI key, so only tags and file names are used.");
                            }
                            Some(f) if !f.listen => {
                                ui.caption("This server can't listen to clips (no Whisper access).");
                            }
                            _ => {}
                        }
                        ui.horizontal(|ui| {
                            if ui.add(Button::new("Find lyrics for all songs").icon(Icon::Flash).small()).clicked() {
                                find_all = true;
                            }
                            ui.caption(&format!("{looked_up} songs looked up so far"));
                        });
                    });
                    section_title(ui, "Sound", None);
                    ui.card(|ui| {
                        ui.label(&format!("Output: {}", snap_dev.as_deref().unwrap_or("default device")));
                        ui.secondary("Aura follows the Windows default output device. Lossless files play bit-for-bit at the device's mix rate.");
                        if ui.add(Button::new(if eq_on { "Sound & equalizer (EQ on)" } else { "Sound & equalizer" }).icon(Icon::Sliders).small()).clicked() {
                            open_sound = true;
                        }
                    });
                    section_title(ui, "Play on TVs & speakers", None);
                    ui.card(|ui| {
                        ui.secondary("Google Cast (Chromecast, Google TV, Nest) and DLNA receivers and speakers, including Yamaha MusicCast controls.");
                        let label = match &casting_to {
                            Some(n) => format!("Playing on {n} — change"),
                            None => "Choose a TV, speaker or receiver".into(),
                        };
                        if ui.add(Button::new(&label).icon(Icon::Wifi).small()).clicked() {
                            open_cast = true;
                        }
                    });
                    section_title(ui, "About", None);
                    ui.card(|ui| {
                        ui.label(&format!("Aura for Windows {LABEL}"));
                        if ui.add(Button::new("Open the log").icon(Icon::Folder).plain()).clicked() {
                            open_log = true;
                        }
                        ui.secondary("Shortcuts: Space play/pause · Ctrl+→ next · Ctrl+← previous · Ctrl+L like · Esc close the player · Alt+← back");
                    });
                });
            });
        });
        if test {
            self.server_note = Some(Ok("Checking…".into()));
            let api = Api::new(self.server_edit.trim(), SharedSession::default());
            self.jobs.spawn(move || Some(Msg::ServerCheck(api.health())));
        }
        if changed {
            ctx.theme.glass_tint = self.settings.glass_tint;
            ctx.theme.reduce_motion = self.settings.reduce_motion;
            self.settings.save();
        }
        if add {
            self.apply(ctx, Action::AddFolder);
        }
        if let Some(i) = remove {
            self.apply(ctx, Action::RemoveFolder(i));
        }
        if rescan {
            self.rescan();
        }
        if let Some(ev) = acct_ev {
            self.account_event(ctx, ev);
        }
        if open_sound {
            self.go(Route::Sound);
        }
        if open_cast {
            self.open_cast_sheet();
        }
        if find_all {
            self.find_all_lyrics(ctx);
        }
        if open_log {
            let p = crate::log::path();
            crate::log::line("log opened from Settings");
            #[cfg(windows)]
            {
                let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{}", p.display())).spawn();
            }
            #[cfg(not(windows))]
            ctx.toast(Some(Icon::Info), p.display().to_string());
        }
    }

    /* ───────────── Player bar ───────────── */

    fn player_bar(&mut self, ctx: &mut Context, acts: &mut Vec<Action>) {
        let s = ctx.screen;
        let r = rect(M, s.height() - BAR_H - M, s.width() - M * 2.0, BAR_H);
        let cur = self.queue.current().cloned();
        let pos = self.position() as f32;
        let dur = self.duration() as f32;
        let playing = self.playing();
        let loading = self.snap.status == Status::Loading;
        let (shuffle, repeat) = (self.queue.shuffle, self.queue.repeat);
        let mut ev = BarEv::default();
        let mut seek_v = pos;
        let casting_to = self.x.cast.as_ref().map(|c| c.device.name.clone());
        let mut vol = self.cast_volume().unwrap_or(self.settings.volume);
        let liked = cur.as_ref().is_some_and(|t| self.lib.is_liked(&t.id));
        let art = cur.as_ref().and_then(|t| t.art_key(0)).and_then(|k| self.art.get(&self.jobs, &k));
        let now_open = self.now_open;
        let tab = self.tab;
        let fmt = match &casting_to {
            Some(n) => Some(format!("PLAYING ON {}", n.to_uppercase())),
            None => self.snap.format.clone().or_else(|| cur.as_ref().and_then(|t| t.format.clone())),
        };
        let trunc = &mut self.trunc;
        Panel::new("bar", r).corner(28.0).padding(12.0).show(ctx, |ui| {
            let inner = ui.max_rect;
            let (fg, fg2) = (ui.surface.text_color(), ui.surface.secondary_color());
            // Left: cover, title, artist.
            let left_w = (inner.width() * 0.28).clamp(200.0, 360.0);
            let cr = rect(inner.min.x, inner.center().y - 30.0, 60.0, 60.0);
            let cres = ui.interact(Id::new("bar-cover"), rect(inner.min.x, inner.min.y, left_w, inner.height()), Sense::Click);
            {
                let mut p = ui.painter();
                match art {
                    Some(id) => p.image(cr, Corner::Radius(10.0), id, rect(0.0, 0.0, 1.0, 1.0), Color::WHITE),
                    None => {
                        p.fill(cr, Corner::Radius(10.0), Color::white(0.08));
                        p.icon(cr.center(), 22.0, Icon::Music, Color::white(0.35));
                    }
                }
            }
            if cres.clicked {
                ev.open = true;
            }
            if let Some(t) = &cur {
                let tx = cr.max.x + 14.0;
                let tw = left_w - 74.0 - 34.0;
                let mut put = |ui: &mut Ui, s: &str, y: f32, st: TextStyle, c: Color| {
                    let l = fit(ui, trunc, s, &st, tw);
                    ui.painter().text(vec2(tx, y), &l, c);
                };
                put(ui, &t.title, inner.center().y - 22.0, style(15.0, Weight::Semibold), fg);
                put(ui, &t.artist_names(), inner.center().y - 1.0, style(13.0, Weight::Regular), fg2);
                if let Some(f) = &fmt {
                    put(ui, f, inner.center().y + 17.0, style(10.5, Weight::Bold), EMBER.alpha(0.9));
                }
                let hr = rect(inner.min.x + left_w - 34.0, inner.center().y - 16.0, 32.0, 32.0);
                if glyph_btn(ui, "bar-like", hr, Glyph::Icon(Icon::Heart), 17.0, if liked { EMBER } else { fg2 }).clicked {
                    ev.like = true;
                }
            } else {
                let l = ui.layout_text("Pick something to play", &style(14.0, Weight::Medium));
                ui.painter().text(vec2(cr.max.x + 14.0, inner.center().y - l.size.y / 2.0), &l, fg2);
            }
            // Centre: transport and seek bar.
            let cw = (inner.width() * 0.40).clamp(320.0, 620.0);
            let cx = inner.center().x;
            let row_y = inner.min.y + 18.0;
            let b = |dx: f32, size: f32| Rect::from_center_size(vec2(cx + dx, row_y), vec2(size, size));
            let on = |x: bool| if x { EMBER } else { fg2 };
            if glyph_btn(ui, "bar-shuffle", b(-118.0, 32.0), Glyph::Shuffle, 16.0, on(shuffle)).clicked {
                ev.shuffle = true;
            }
            if glyph_btn(ui, "bar-prev", b(-60.0, 36.0), Glyph::Icon(Icon::Backward), 20.0, fg).clicked {
                ev.prev = true;
            }
            if play_btn(ui, "bar-play", b(0.0, 40.0), playing, loading).clicked {
                ev.toggle = true;
            }
            if glyph_btn(ui, "bar-next", b(60.0, 36.0), Glyph::Icon(Icon::Forward), 20.0, fg).clicked {
                ev.next = true;
            }
            let rep = match repeat {
                Repeat::Off => Glyph::Repeat(false),
                Repeat::All => Glyph::Repeat(false),
                Repeat::One => Glyph::Repeat(true),
            };
            if glyph_btn(ui, "bar-repeat", b(118.0, 32.0), rep, 16.0, on(repeat != Repeat::Off)).clicked {
                ev.repeat = true;
            }
            let sy = inner.min.y + 44.0;
            let tst = style(11.5, Weight::Medium);
            let lt = ui.layout_text(&fmt_time(pos as f64), &tst);
            let rt = ui.layout_text(&fmt_time(dur as f64), &tst);
            ui.painter().text(vec2(cx - cw / 2.0 - lt.size.x - 10.0, sy + 6.0), &lt, fg2);
            ui.painter().text(vec2(cx + cw / 2.0 + 10.0, sy + 6.0), &rt, fg2);
            let res = ui.in_rect("bar-seek", rect(cx - cw / 2.0, sy - 4.0, cw, 30.0), |ui| {
                ui.add(Slider::new(&mut seek_v, 0.0..=dur.max(1.0)).width(cw).scale(0.72).tint(EMBER))
            });
            ev.seek_held = res.held;
            // Right: lyrics, queue, visualizer, volume.
            let rx = inner.max.x;
            let ry = inner.center().y;
            let vw = 110.0;
            ui.in_rect("bar-vol", rect(rx - vw, ry - 15.0, vw, 30.0), |ui| {
                if ui.add(Slider::new(&mut vol, 0.0..=1.0).width(vw).scale(0.6).tint(Color::WHITE)).changed() {
                    ev.volume = true;
                }
            });
            let vr = Rect::from_center_size(vec2(rx - vw - 20.0, ry), vec2(32.0, 32.0));
            if glyph_btn(ui, "bar-mute", vr, Glyph::Icon(Icon::Volume), 17.0, fg2).clicked {
                ev.mute = true;
            }
            let tabs = [(Glyph::Viz, Tab::Visualizer, "bar-viz"), (Glyph::Icon(Icon::Layers), Tab::Queue, "bar-queue"), (Glyph::Lyrics, Tab::Lyrics, "bar-lyrics")];
            for (i, (g, t, id)) in tabs.into_iter().enumerate() {
                let br = Rect::from_center_size(vec2(rx - vw - 64.0 - i as f32 * 40.0, ry), vec2(34.0, 34.0));
                let active = now_open && tab == t;
                if glyph_btn(ui, id, br, g, 17.0, if active { EMBER } else { fg2 }).clicked {
                    ev.tab = Some(t);
                }
            }
            let cb = Rect::from_center_size(vec2(rx - vw - 64.0 - 3.0 * 40.0, ry), vec2(34.0, 34.0));
            if glyph_btn(ui, "bar-cast", cb, Glyph::Cast, 17.0, if casting_to.is_some() { EMBER } else { fg2 }).clicked {
                ev.cast = true;
            }
        });
        if ev.cast {
            self.open_cast_sheet();
        }
        // Apply.
        if ev.seek_held {
            self.seek_drag = Some(seek_v);
        } else if let Some(v) = self.seek_drag.take() {
            acts.push(Action::Seek(v as f64));
        }
        if ev.volume {
            if self.casting() {
                self.cast_cmd(crate::cast::Cmd::Volume(vol));
            } else {
                self.settings.volume = vol;
                self.player.set_volume(vol);
            }
        }
        if ev.mute {
            if self.casting() {
                let v = if vol > 0.0 { 0.0 } else { 0.4 };
                self.cast_cmd(crate::cast::Cmd::Volume(v));
            } else {
                let v = if self.settings.volume > 0.0 { 0.0 } else { 0.8 };
                self.settings.volume = v;
                self.player.set_volume(v);
            }
        }
        if ev.toggle {
            self.toggle();
        }
        if ev.next {
            self.next(false);
        }
        if ev.prev {
            self.prev();
        }
        if ev.shuffle {
            self.toggle_shuffle();
        }
        if ev.repeat {
            self.cycle_repeat();
        }
        if ev.like
            && let Some(t) = cur
        {
            acts.push(Action::ToggleLike(t));
        }
        if ev.open && self.queue.current().is_some() {
            self.now_open = !self.now_open;
        }
        if let Some(t) = ev.tab {
            if self.now_open && self.tab == t {
                self.now_open = false;
            } else {
                self.tab = t;
                self.now_open = true;
            }
        }
    }

    /* ───────────── Now playing ───────────── */

    fn now_playing(&mut self, ctx: &mut Context, acts: &mut Vec<Action>) {
        let t = ctx.animate_bool(Id::new("now-open"), self.now_open, Tuning::SMOOTH);
        let viz_on = self.now_open && self.tab == Tab::Visualizer;
        if self.viz_pc && viz_on && self.loopback.is_none() {
            match Loopback::start(self.tap.clone()) {
                Ok(l) => self.loopback = Some(l),
                Err(e) => {
                    self.viz_pc = false;
                    ctx.toast(Some(Icon::Warning), e);
                }
            }
        }
        if (!self.viz_pc || !viz_on) && self.loopback.is_some() {
            self.loopback = None;
        }
        if t < 0.002 {
            return;
        }
        let Some(cur) = self.queue.current().cloned() else {
            self.now_open = false;
            return;
        };
        let screen = ctx.screen;
        let r = rect(0.0, (1.0 - t) * screen.height(), screen.width(), screen.height() - BAR_H - M * 2.0 + 6.0);
        let id = Id::new("now");
        let layer = ctx.layer(id, Order::Window);
        ctx.interact(id.with("block"), r, Rect::EVERYTHING, layer, Sense::Hover);
        let art = cur.art_key(2).and_then(|k| self.art.get_with_palette(&self.jobs, &k));
        let pal: Palette = art.map(|a| a.1).unwrap_or(FALLBACK);
        let tab = self.tab;
        if tab == Tab::Visualizer {
            self.frame = self.analyser.frame(&self.tap);
        }
        // Visualizer scenes: the current one, and its neighbour while sliding.
        let mut viz_slots: Vec<(usize, Rect)> = Vec::new();
        if tab == Tab::Visualizer {
            let n = viz2::STYLES.len();
            let style = self.settings.viz_style.min(n - 1);
            let at = ctx.animate(Id::new("viz-style"), style as f32, Tuning::SMOOTH) - self.x.viz_drag / r.width().max(1.0);
            let t = self.frame_time;
            self.x.scenes.step(t, &self.frame);
            for i in 0..n {
                let off = i as f32 - at;
                if off.abs() < 1.0 {
                    viz_slots.push((i, r.translate(vec2(off * r.width(), 0.0))));
                }
            }
            let colors = viz::viz_colors(&pal);
            if let Some((_, rr)) = viz_slots.iter().find(|s| s.0 == 1) {
                self.x.scenes.prepare_drift(ctx, *rr, t, &self.frame, &colors);
            }
            if viz_slots.iter().any(|s| s.0 == 3) {
                self.ensure_ascii();
                let dt = self.x.ascii_last.map_or(1.0 / 60.0, |l| (t - l).max(0.0)) as f64;
                self.x.ascii_last = Some(t);
                self.x.ascii_wave.resize(crate::ascii::WINDOW, 0.0);
                let rate = self.tap.latest(&mut self.x.ascii_wave);
                if let Some(a) = self.x.ascii.as_mut() {
                    a.prepare(ctx, r);
                    a.frame(dt, rate.map(|rate| crate::ascii::Audio { samples: &self.x.ascii_wave, rate }));
                }
            }
        }
        {
            // Clipped to the view so the cover wash never spills over the player bar.
            let full = r.expand2(vec2(64.0, 0.0));
            let clip = rect(full.min.x, full.min.y - 64.0, full.width(), full.height() + 64.0);
            let mut p = ctx.painter(layer, clip);
            p.fill(full, 0.0, Color::hex(0x08080B));
            if tab == Tab::Visualizer {
                drop(p);
                let colors = viz::viz_colors(&pal);
                let t = self.frame_time;
                for (i, rr) in &viz_slots {
                    let clip = rr.intersect(r);
                    let mut p = ctx.painter(layer, clip);
                    match i {
                        0 => {
                            let pitch = (r.width() / 300.0).max(4.2);
                            let ball = (0.62 + 0.08 * (t * 0.21).sin(), 0.46 + 0.06 * (t * 0.17).cos());
                            viz::draw(&mut p, *rr, t, &self.frame, &colors, ball, pitch);
                        }
                        1 => self.x.scenes.draw_drift(&mut p, *rr),
                        2 => self.x.scenes.draw_halo(&mut p, *rr, t, &self.frame, &colors),
                        _ => {
                            if let Some(a) = &self.x.ascii {
                                a.draw(&mut p, *rr);
                            }
                        }
                    }
                }
            } else {
                if let Some((img, _)) = art {
                    let side = r.width().max(r.height()) * 1.2;
                    let cr = Rect::from_center_size(r.center(), vec2(side, side));
                    p.image(cr, 0.0, img, rect(0.0, 0.0, 1.0, 1.0), Color::white(0.7));
                    p.blur(full, 0.0, 110.0);
                }
                p.gradient(full, 0.0, pal.dark.alpha(0.35), Color::black(0.78), vec2(0.0, 1.0));
            }
        }
        let pos = self.position();
        let listening_now = self.x.listening.contains(&cur.id);
        let ident_now = self.x.idents.map.get(&cur.id).cloned();
        let listen_ok = self.server_cfg.as_ref().is_none_or(|c| c.features.listen);
        let lyr = self.lyrics.get(&cur.id);
        let queue = &self.queue;
        let mut close = false;
        let mut new_tab = None;
        let mut viz_pc = self.viz_pc;
        let mut k = Kit {
            art: &mut self.art,
            jobs: &self.jobs,
            lib: &self.lib,
            acts,
            now_id: Some(cur.id.as_str()),
            playing: matches!(self.snap.status, Status::Playing | Status::Loading),
            trunc: &mut self.trunc,
        };
        let mut ui = Ui::new(ctx, layer, id, r.shrink2(vec2(40.0, 24.0)));
        ui.opacity = t.clamp(0.0, 1.0);
        let area = ui.max_rect;
        // Top row: close + tabs.
        let cl = rect(area.min.x, area.min.y, 36.0, 36.0);
        // The Element scene is white paper: dark chrome on it.
        let light_page = tab == Tab::Visualizer && self.settings.viz_style == 3;
        if light_page {
            ui.surface = rust_glass::Surface::Content { dark: false };
        }
        let fg = if light_page { Color::gray(0.08) } else { Color::WHITE };
        if glyph_btn(&mut ui, "now-close", cl, Glyph::Icon(Icon::ChevronDown), 20.0, fg).clicked {
            close = true;
        }
        let mut sel = match tab {
            Tab::Lyrics => 0,
            Tab::Queue => 1,
            Tab::Visualizer => 2,
        };
        ui.in_rect("now-tabs", Rect::from_center_size(vec2(area.center().x, area.min.y + 18.0), vec2(330.0, 36.0)), |ui| {
            if ui.add(Segmented::new(&mut sel, &["Lyrics", "Queue", "Visualizer"]).width(330.0)).changed() {
                new_tab = Some(match sel {
                    0 => Tab::Lyrics,
                    1 => Tab::Queue,
                    _ => Tab::Visualizer,
                });
            }
        });
        if tab == Tab::Visualizer {
            ui.in_rect("now-pc", rect(area.max.x - 190.0, area.min.y + 4.0, 190.0, 30.0), |ui| {
                ui.add(Toggle::new(&mut viz_pc).label("PC output").tint(EMBER));
            });
        }
        let body = rect(area.min.x, area.min.y + 56.0, area.width(), area.height() - 56.0);
        let mut viz_to: Option<usize> = None;
        let (mut element_pick, mut element_reset) = (false, false);
        let element_custom = self.settings.viz_element.is_some();
        let mut viz_drag = self.x.viz_drag;
        if tab == Tab::Visualizer {
            let n = viz2::STYLES.len();
            let style = self.settings.viz_style.min(n - 1);
            // Drag sideways anywhere on the scene to slide to the next one.
            let sw = ui.interact(id.with("viz-swipe"), rect(r.min.x, body.min.y, r.width(), body.height() - 100.0), Sense::Drag);
            if sw.held {
                viz_drag += ui.ctx.input.delta.x;
                // Resist past the ends.
                if (style == 0 && viz_drag > 0.0) || (style == n - 1 && viz_drag < 0.0) {
                    viz_drag *= 0.92;
                }
            } else if viz_drag.abs() > 0.5 {
                if viz_drag < -r.width() * 0.12 && style + 1 < n {
                    viz_to = Some(style + 1);
                } else if viz_drag > r.width() * 0.12 && style > 0 {
                    viz_to = Some(style - 1);
                }
                viz_drag = 0.0;
            }
            // Arrows at the sides.
            let mid = body.center().y - 40.0;
            if style > 0 && glyph_btn(&mut ui, "viz-prev", Rect::from_center_size(vec2(area.min.x + 22.0, mid), vec2(44.0, 44.0)), Glyph::Icon(Icon::ChevronLeft), 22.0, Color::white(0.8)).clicked {
                viz_to = Some(style - 1);
            }
            if style + 1 < n && glyph_btn(&mut ui, "viz-next", Rect::from_center_size(vec2(area.max.x - 22.0, mid), vec2(44.0, 44.0)), Glyph::Icon(Icon::ChevronRight), 22.0, Color::white(0.8)).clicked {
                viz_to = Some(style + 1);
            }
            // Name and dots, bottom centre (dark on the white Element page).
            let ink = if style == 3 { Color::black(0.75) } else { Color::white(0.85) };
            let name = ui.layout_text(viz2::STYLES[style], &crate::ui::style(13.0, Weight::Semibold));
            let cy = body.max.y - 26.0;
            ui.painter().text(vec2(body.center().x - name.size.x / 2.0, cy - 26.0), &name, ink);
            if style == 3 {
                ui.in_rect("viz-element", rect(area.max.x - 330.0, body.max.y - 50.0, 330.0, 40.0), |ui| {
                    ui.horizontal(|ui| {
                        if ui.add(Button::new("Choose image").icon(Icon::Photo).small()).clicked() {
                            element_pick = true;
                        }
                        if element_custom && ui.add(Button::new("Default image").small()).clicked() {
                            element_reset = true;
                        }
                    });
                });
            }
            for i in 0..n {
                let on = i == style;
                let dr = Rect::from_center_size(vec2(body.center().x + (i as f32 - (n - 1) as f32 / 2.0) * 18.0, cy), vec2(if on { 18.0 } else { 7.0 }, 7.0));
                let hit = ui.interact(id.with(("viz-dot", i)), dr.expand(6.0), Sense::Click);
                let a = if on { 0.9 } else if hit.hovered { 0.6 } else { 0.35 };
                ui.painter().fill(dr, Corner::Capsule, if style == 3 { Color::black(a * 0.8) } else { Color::white(a) });
                if hit.clicked {
                    viz_to = Some(i);
                }
            }
        }
        if tab == Tab::Visualizer {
            // A small glass card with the song over the scene.
            let card = rect(body.min.x, body.max.y - 92.0, 420.0_f32.min(body.width()), 84.0);
            let mut g = Glass::new(card, Corner::Radius(24.0), ui.ctx.theme.regular);
            ui.ctx.prepare_glass(id.with("viz-card"), &mut g, true);
            ui.painter().glass(&g);
            let c = rect(card.min.x + 12.0, card.min.y + 12.0, 60.0, 60.0);
            cover(&mut ui, &mut k, cur.art_key(1).as_deref(), c, Corner::Radius(10.0));
            text(&mut ui, &mut k, vec2(c.max.x + 14.0, c.min.y + 8.0), &cur.title, &style(16.0, Weight::Semibold), fg, card.width() - 100.0);
            let sub = if light_page { Color::black(0.6) } else { Color::white(0.7) };
            text(&mut ui, &mut k, vec2(c.max.x + 14.0, c.min.y + 32.0), &cur.artist_names(), &style(13.0, Weight::Regular), sub, card.width() - 100.0);
        } else {
            let colw = (body.width() * 0.40).clamp(280.0, 520.0);
            let size = colw.min(body.height() - 120.0).max(160.0);
            let c = rect(body.min.x + (colw - size) / 2.0, body.min.y + 10.0, size, size);
            ui.painter().shadow(c, Corner::Radius(18.0), 40.0, Color::black(0.5));
            cover(&mut ui, &mut k, cur.art_key(2).as_deref(), c, Corner::Radius(18.0));
            let ty = c.max.y + 22.0;
            text(&mut ui, &mut k, vec2(c.min.x, ty), &cur.title, &style(24.0, Weight::Bold), fg, size);
            let ar = ui.interact(id.with("artist"), rect(c.min.x, ty + 34.0, size, 22.0), Sense::Click);
            text(&mut ui, &mut k, vec2(c.min.x, ty + 34.0), &cur.artist_names(), &style(16.0, Weight::Regular), Color::white(if ar.hovered { 0.95 } else { 0.7 }), size);
            if ar.clicked
                && let Some(a) = cur.artists.first().filter(|a| !a.id.is_empty() && !cur.is_local())
            {
                k.acts.push(Action::Open(Route::Artist(a.id.clone())));
            }
            let right = rect(body.min.x + colw + 48.0, body.min.y, body.width() - colw - 48.0, body.height());
            match tab {
                Tab::Lyrics => {
                    let local = cur.is_local().then(|| LocalLyr { track: &cur, listening: listening_now, ident: ident_now.as_ref(), can_listen: listen_ok });
                    lyrics_view(&mut ui, &mut k, right, lyr, pos, local)
                }
                Tab::Queue => queue_view(&mut ui, &mut k, right, queue),
                Tab::Visualizer => {}
            }
        }
        drop(ui);
        if close || (self.now_open && ctx.input.take_key(Key::Escape)) {
            self.now_open = false;
        }
        if let Some(t) = new_tab {
            self.tab = t;
        }
        self.viz_pc = viz_pc;
        self.x.viz_drag = viz_drag;
        if element_pick {
            self.pick_element(ctx);
        }
        if element_reset {
            self.settings.viz_element = None;
            self.settings.save();
            self.drop_ascii(ctx);
        }
        if let Some(v) = viz_to {
            self.settings.viz_style = v;
            self.settings.save();
        }
        if self.now_open && self.tab == Tab::Visualizer {
            ctx.request_repaint();
        }
    }

    fn dialogs(&mut self, ctx: &mut Context) {
        let mut create = false;
        let name = &mut self.new_pl_name;
        let with = self.new_pl_track.as_ref().map(|t| t.title.clone());
        modal(ctx, Id::new("new-playlist"), &mut self.new_pl_open, 380.0, |ui| {
            ui.heading("New playlist");
            if let Some(t) = &with {
                ui.secondary(&format!("Starting with “{t}”"));
            }
            ui.add(TextEdit::new(name).hint("My playlist"));
            ui.horizontal(|ui| {
                if ui.add(Button::new("Create").prominent()).clicked() || ui.ctx.input.key(Key::Enter) {
                    create = true;
                }
            });
        });
        if create {
            let title = if self.new_pl_name.trim().is_empty() { "My playlist".to_owned() } else { self.new_pl_name.trim().to_owned() };
            let first = self.new_pl_track.take();
            self.new_pl_open = false;
            self.create_playlist(ctx, title, first);
        }
        self.account_dialogs(ctx);
        self.cast_sheet(ctx);
    }

    fn shortcuts(&mut self, ctx: &mut Context) {
        let typing = matches!(self.route, Route::Search | Route::Settings | Route::Sound | Route::Local)
            || self.new_pl_open
            || self.x.auth_open
            || self.x.acct.is_some()
            || self.x.rename_pl.is_some()
            || self.x.cast_open;
        let keys = ctx.input.keys.clone();
        for (key, m) in keys {
            match key {
                Key::Space if !typing && !m.command => self.toggle(),
                Key::Right if m.command => self.next(false),
                Key::Left if m.command => self.prev(),
                Key::Left if m.alt => self.go_back(),
                Key::Left | Key::Right if !typing && self.now_open && self.tab == Tab::Visualizer => {
                    let n = viz2::STYLES.len();
                    let s = self.settings.viz_style.min(n - 1);
                    self.settings.viz_style = if key == Key::Right { (s + 1).min(n - 1) } else { s.saturating_sub(1) };
                    self.settings.save();
                }
                Key::Char('l') if m.command => {
                    if let Some(t) = self.queue.current().cloned() {
                        self.apply(ctx, Action::ToggleLike(t));
                    }
                }
                Key::Char('f') if m.command => {
                    if self.route != Route::Search {
                        self.go(Route::Search);
                    }
                }
                _ => {}
            }
        }
    }
}

pub(crate) fn to_load<T>(r: Result<T, String>) -> Load<T> {
    match r {
        Ok(v) => Load::Ready(v),
        Err(e) => Load::Failed(e),
    }
}

#[derive(Default)]
struct BarEv {
    open: bool,
    like: bool,
    toggle: bool,
    next: bool,
    prev: bool,
    shuffle: bool,
    repeat: bool,
    seek_held: bool,
    volume: bool,
    mute: bool,
    cast: bool,
    tab: Option<Tab>,
}

/* ───────────── Little buttons ───────────── */

#[derive(Clone, Copy)]
enum Glyph {
    Icon(Icon),
    Shuffle,
    Repeat(bool),
    Lyrics,
    Viz,
    Cast,
}

fn glyph_btn(ui: &mut Ui, id: &str, r: Rect, g: Glyph, size: f32, color: Color) -> Response {
    let res = ui.interact(Id::new(("glyph", id)), r, Sense::Click);
    let h = ui.ctx.animate_bool(res.id.with("h"), res.hovered, Tuning::SNAP);
    let press = ui.ctx.animate_bool(res.id.with("p"), res.held, Tuning::SNAP);
    if res.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
    }
    let mut p = ui.painter();
    if h > 0.01 {
        p.fill(r.scale_from_center(1.0 - 0.08 * press, 1.0 - 0.08 * press), Corner::Capsule, Color::white(0.10 * h));
    }
    let c = r.center();
    let s = size * (1.0 - 0.1 * press);
    let w = (s * 0.1).max(1.4);
    match g {
        Glyph::Icon(i) => p.icon(c, s, i, color),
        Glyph::Shuffle => {
            let (a, b) = (s * 0.42, s * 0.3);
            p.line(c + vec2(-a, -b), c + vec2(a, b), w, color);
            p.line(c + vec2(-a, b), c + vec2(a, -b), w, color);
            for (tip, dy) in [(c + vec2(a, b), -1.0f32), (c + vec2(a, -b), 1.0)] {
                p.line(tip, tip + vec2(-s * 0.2, 0.0), w, color);
                p.line(tip, tip + vec2(0.0, s * 0.2 * dy), w, color);
            }
        }
        Glyph::Repeat(one) => {
            let box_ = Rect::from_center_size(c, vec2(s * 0.95, s * 0.6));
            p.stroke(box_, Corner::Radius(s * 0.2), w, color);
            let tip = vec2(box_.max.x - s * 0.28, box_.min.y);
            p.line(tip, tip + vec2(-s * 0.16, -s * 0.14), w, color);
            p.line(tip, tip + vec2(-s * 0.16, s * 0.14), w, color);
            if one {
                p.fill(Rect::from_center_size(c, vec2(w * 1.2, s * 0.34)), Corner::Capsule, color);
            }
        }
        Glyph::Lyrics => {
            for (i, f) in [1.0f32, 0.75, 0.9, 0.5].iter().enumerate() {
                let y = c.y - s * 0.36 + i as f32 * s * 0.24;
                let lw = s * 0.9 * f;
                p.fill(rect(c.x - s * 0.45, y - w / 2.0, lw, w), Corner::Capsule, color);
            }
        }
        Glyph::Cast => {
            // A screen with waves coming from its corner.
            let scr = Rect::from_center_size(c + vec2(s * 0.05, -s * 0.05), vec2(s * 0.9, s * 0.68));
            p.stroke(scr, Corner::Radius(s * 0.1), w, color);
            let o = vec2(scr.min.x, scr.max.y);
            p.arc(o, s * 0.22, w, -std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2, color, color);
            p.arc(o, s * 0.42, w, -std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2, color, color);
            p.fill(Rect::from_center_size(o, vec2(w * 1.6, w * 1.6)), Corner::Capsule, color);
        }
        Glyph::Viz => {
            for (i, f) in [0.45f32, 0.9, 0.65, 1.0, 0.4].iter().enumerate() {
                let x = c.x - s * 0.44 + i as f32 * s * 0.22;
                let hh = s * 0.9 * f;
                p.fill(rect(x - w / 2.0, c.y - hh / 2.0, w * 1.1, hh), Corner::Capsule, color);
            }
        }
    }
    res
}

fn play_btn(ui: &mut Ui, id: &str, r: Rect, playing: bool, loading: bool) -> Response {
    let res = ui.interact(Id::new(("play", id)), r, Sense::Click);
    let h = ui.ctx.animate_bool(res.id.with("h"), res.hovered, Tuning::SNAP);
    let press = ui.ctx.animate_bool(res.id.with("p"), res.held, Tuning::PRESS);
    let rr = r.scale_from_center(1.0 + 0.06 * h - 0.1 * press, 1.0 + 0.06 * h - 0.1 * press);
    let time = ui.ctx.time;
    let mut p = ui.painter();
    p.fill(rr, Corner::Capsule, Color::WHITE);
    if loading {
        let a = (time * 5.0) as f32;
        p.arc(rr.center(), rr.width() * 0.26, 2.4, a, 4.2, Color::black(0.05), Color::black(0.85));
    } else if playing {
        p.icon(rr.center(), rr.width() * 0.44, Icon::Pause, Color::BLACK);
    } else {
        p.icon(rr.center() + vec2(1.5, 0.0), rr.width() * 0.44, Icon::Play, Color::BLACK);
    }
    drop(p);
    if loading {
        ui.ctx.request_repaint();
    }
    res
}

/* ───────────── Lyrics and queue ───────────── */

/// Extra state for a song on this PC (AI identification).
struct LocalLyr<'a> {
    track: &'a Track,
    listening: bool,
    ident: Option<&'a Ident>,
    can_listen: bool,
}

fn lyrics_view(ui: &mut Ui, k: &mut Kit, area: Rect, lyr: Option<&Load<Option<Lyrics>>>, pos: f64, local: Option<LocalLyr>) {
    let msg = |ui: &mut Ui, s: &str| {
        let l = ui.layout_text(s, &style(20.0, Weight::Semibold).wrap(area.width()));
        ui.painter().text(vec2(area.min.x, area.min.y + 40.0), &l, Color::white(0.6));
        l.size.y
    };
    // Songs on this PC without lyrics: offer the AI.
    let missing = |ui: &mut Ui, k: &mut Kit, text: &str| {
        let h = msg(ui, text);
        let Some(l) = &local else { return };
        if l.listening {
            let t = ui.layout_text("Listening — sending a 20-second clip to your server…", &style(14.0, Weight::Medium));
            ui.painter().text(vec2(area.min.x, area.min.y + 52.0 + h), &t, EMBER);
            return;
        }
        if let Some(m) = l.ident.and_then(|i| i.matched.as_ref()) {
            let src = if m.source == "audio" { "by listening" } else if m.source == "ai" { "by AI" } else { "from tags" };
            let t = ui.layout_text(&format!("Identified as “{}” — {} ({src})", m.title, m.artist), &style(14.0, Weight::Regular).wrap(area.width()));
            ui.painter().text(vec2(area.min.x, area.min.y + 52.0 + h), &t, Color::white(0.55));
        }
        ui.in_rect("lyr-ai", rect(area.min.x, area.min.y + 84.0 + h, area.width(), 44.0), |ui| {
            ui.horizontal(|ui| {
                if l.can_listen && !l.ident.is_some_and(|i| i.listened) && ui.add(Button::new("Listen to identify it (AI)").icon(Icon::Flash).prominent()).clicked() {
                    k.acts.push(Action::Listen(l.track.clone()));
                }
                if ui.add(Button::new("Search again")).clicked() {
                    k.acts.push(Action::FindLyricsAgain(l.track.clone()));
                }
            });
        });
    };
    let ly = match lyr {
        None | Some(Load::Loading) => {
            let busy = local.as_ref().is_some_and(|l| l.listening);
            msg(ui, if busy { "Listening to the song…" } else { "Finding lyrics…" });
            return;
        }
        Some(Load::Failed(e)) => return missing(ui, k, &format!("Lyrics aren't available ({e}).")),
        Some(Load::Ready(None)) => return missing(ui, k, "No lyrics for this song."),
        Some(Load::Ready(Some(l))) => l,
    };
    if ly.instrumental {
        msg(ui, "♪ Instrumental");
        return;
    }
    let st = style(28.0, Weight::Bold).wrap(area.width().min(760.0));
    if let Some(lines) = ly.synced.as_ref().filter(|l| !l.is_empty()) {
        let now_ms = pos * 1000.0 + 250.0;
        let cur = lines.iter().rposition(|l| l.time_ms <= now_ms);
        // Lay out every line, then slide so the current one sits at 38% height.
        let mut ys = Vec::with_capacity(lines.len());
        let mut y = 0.0;
        let gap = 20.0;
        let layouts: Vec<_> = lines
            .iter()
            .map(|l| {
                let txt = if l.text.trim().is_empty() { "♪" } else { l.text.as_str() };
                let lay = ui.layout_text(txt, &st);
                ys.push(y);
                y += lay.size.y + gap;
                lay
            })
            .collect();
        let target = cur.map(|i| ys[i] + layouts[i].size.y / 2.0).unwrap_or(0.0);
        let id = ui.make_id("lyrics-scroll");
        let off = ui.ctx.animate(id, target, Tuning::SMOOTH);
        let base = area.min.y + area.height() * 0.38 - off;
        let clip = area;
        for (i, lay) in layouts.iter().enumerate() {
            let top = base + ys[i];
            if top + lay.size.y < clip.min.y - 40.0 || top > clip.max.y + 40.0 {
                continue;
            }
            let lr = rect(area.min.x, top, lay.size.x.max(40.0), lay.size.y);
            let res = ui.interact(id.with(i), lr.intersect(clip), Sense::Click);
            let dist = cur.map(|c| (i as i32 - c as i32).abs()).unwrap_or(3) as f32;
            let mut a = if Some(i) == cur { 1.0 } else { (0.5 - 0.06 * dist).max(0.2) };
            if res.hovered && Some(i) != cur {
                a = 0.8;
            }
            // Fade at the edges of the area.
            let edge = ((top - clip.min.y) / 80.0).clamp(0.0, 1.0) * ((clip.max.y - top - lay.size.y) / 80.0).clamp(0.0, 1.0);
            let color = if Some(i) == cur { Color::WHITE } else { Color::white(a) };
            ui.painter().text(vec2(area.min.x, top), lay, color.fade(edge));
            if res.clicked {
                k.acts.push(Action::Seek(lines[i].time_ms / 1000.0));
            }
        }
        ui.ctx.request_repaint_after(Duration::from_millis(120));
    } else if let Some(plain) = &ly.plain {
        let plain = plain.clone();
        ui.in_rect("lyrics-plain", area, |ui| {
            ScrollArea::new().id("lyrics-plain").fade(20.0, 40.0).show(ui, |ui| {
                ui.styled_text(&plain, style(20.0, Weight::Semibold), Color::white(0.85));
            });
        });
    } else {
        missing(ui, k, "No lyrics for this song.");
    }
}

fn queue_view(ui: &mut Ui, k: &mut Kit, area: Rect, q: &Queue) {
    let tracks = q.tracks.clone();
    let index = q.index;
    let context = q.context.clone();
    ui.in_rect("queue", area, |ui| {
        let fg2 = Color::white(0.6);
        ui.styled_text(&format!("Playing from {}", if context.is_empty() { "your queue" } else { &context }), style(13.0, Weight::Medium), fg2);
        ui.space(6.0);
        ScrollArea::new().id("queue").fade(10.0, 30.0).show_rows(ui, ROW_H, tracks.len(), |ui, range| {
            for i in range {
                let t = &tracks[i];
                let w = ui.available_width();
                let r = ui.allocate_response(vec2(w, ROW_H), Sense::Click);
                let rr = r.rect;
                let cur = i == index;
                if cur || r.hovered {
                    ui.painter().fill(rr, Corner::Radius(12.0), Color::white(if cur { 0.12 } else { 0.06 }));
                }
                let c = rect(rr.min.x + 8.0, rr.min.y + 8.0, ROW_H - 16.0, ROW_H - 16.0);
                cover(ui, k, t.art_key(0).as_deref(), c, Corner::Radius(8.0));
                let x = c.max.x + 12.0;
                let tw = rr.max.x - x - 70.0;
                let tc = if cur { EMBER } else if i < index { Color::white(0.45) } else { Color::WHITE };
                text(ui, k, vec2(x, rr.center().y - 19.0), &t.title, &style(14.5, Weight::Semibold), tc, tw);
                text(ui, k, vec2(x, rr.center().y + 2.0), &t.artist_names(), &style(12.5, Weight::Regular), Color::white(0.55), tw);
                if t.duration_ms > 0 {
                    let l = ui.layout_text(&fmt_time(t.duration_ms as f64 / 1000.0), &style(12.5, Weight::Regular));
                    ui.painter().text(vec2(rr.max.x - 14.0 - l.size.x, rr.center().y - l.size.y / 2.0), &l, Color::white(0.55));
                }
                if r.clicked && !cur {
                    k.acts.push(Action::QueueJump(i));
                }
                let mut chosen = None;
                context_menu(ui.ctx, &r, 220.0, |ui| {
                    if !cur && ui.add(MenuItem::new("Play now").icon(Icon::Play)).clicked() {
                        chosen = Some(Action::QueueJump(i));
                    }
                    if !cur && ui.add(MenuItem::new("Remove from queue").icon(Icon::Trash).destructive()).clicked() {
                        chosen = Some(Action::QueueRemove(i));
                    }
                    if ui.add(MenuItem::new("Add to Liked Songs").icon(Icon::Heart)).clicked() {
                        chosen = Some(Action::ToggleLike(t.clone()));
                    }
                });
                if let Some(a) = chosen {
                    ui.ctx.set_popup(r.id.with("ctx"), false);
                    k.acts.push(a);
                }
            }
        });
    });
}

impl AuraApp {
    /// The Element visualizer, built on first use (the picked image, or the design's element).
    fn ensure_ascii(&mut self) {
        if self.x.ascii.is_some() {
            return;
        }
        let el = self
            .settings
            .viz_element
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| crate::ascii::Source::from_bytes(&b).ok())
            .unwrap_or_else(crate::ascii::Source::element);
        self.x.ascii = Some(Self::new_aths(el));
    }

    fn new_aths(el: crate::ascii::Source) -> crate::ascii::Aths {
        let (cols, rows) = crate::ascii::GRID;
        let m = crate::ascii::Masks::dejavu(9);
        crate::ascii::Aths::new(el, crate::ascii::Params::default(), cols, rows, &m.cov)
    }

    /// Drops the Element scene (its glyph atlas too); it's rebuilt when next shown.
    fn drop_ascii(&mut self, ctx: &mut Context) {
        if let Some(mut a) = self.x.ascii.take() {
            a.release(ctx);
        }
        self.x.ascii_last = None;
    }

    fn set_element(&mut self, ctx: &mut Context, path: &Path) {
        match std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| crate::ascii::Source::from_bytes(&b)) {
            Ok(el) => {
                self.settings.viz_element = Some(path.display().to_string());
                self.settings.viz_style = 3;
                self.settings.save();
                self.drop_ascii(ctx);
                self.x.ascii = Some(Self::new_aths(el));
                self.tab = Tab::Visualizer;
                self.now_open = self.queue.current().is_some();
                ctx.toast(Some(Icon::Photo), "The Element visualizer now draws that image");
            }
            Err(e) => ctx.toast(Some(Icon::Warning), e),
        }
    }

    fn pick_element(&mut self, ctx: &mut Context) {
        #[cfg(windows)]
        if let Some(p) = rfd::FileDialog::new().set_title("Image for the Element visualizer").add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp"]).pick_file() {
            self.set_element(ctx, &p);
        }
        #[cfg(not(windows))]
        ctx.toast(Some(Icon::Photo), "Drop an image onto the window");
    }
}

impl App for AuraApp {
    fn setup(&mut self, ctx: &mut Context) {
        ctx.theme.dark = true;
        ctx.theme.accent = EMBER;
        ctx.theme.glass_tint = self.settings.glass_tint;
        ctx.theme.reduce_motion = self.settings.reduce_motion;
        self.jobs.wake.set(ctx.waker());
    }

    fn update(&mut self, ctx: &mut Context, _info: &FrameInfo) {
        self.frame_time = ctx.time as f32;
        self.pump(ctx);
        self.art.tick(ctx);
        self.background(ctx);
        let mut acts = Vec::new();
        self.sidebar(ctx, &mut acts);
        self.page(ctx, &mut acts);
        self.player_bar(ctx, &mut acts);
        self.now_playing(ctx, &mut acts);
        self.dialogs(ctx);
        self.shortcuts(ctx);
        for a in acts {
            self.apply(ctx, a);
        }
        // Keep the clock moving while something plays.
        if self.playing() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if ctx.time - self.save_at > 3.0 {
            self.save_at = ctx.time;
            self.lib.save_if_dirty();
            self.x.idents.save_if_dirty();
            self.x.web.save_if_dirty();
        }
        if ctx.time - self.media_at > 1.0 {
            self.media_at = ctx.time;
            let (pos, dur, playing) = (self.snap.position, self.duration(), self.playing());
            self.media.update(self.queue.current(), playing, pos, dur);
        }
    }

    fn file_dropped(&mut self, ctx: &mut Context, path: &Path) {
        let is_image = path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["png", "jpg", "jpeg", "webp", "bmp", "gif"].contains(&e.to_ascii_lowercase().as_str()));
        if is_image {
            self.set_element(ctx, path);
            return;
        }
        if path.is_dir() {
            self.add_folder(ctx, path);
        } else if let Some(t) = library::read_file(path) {
            self.set_queue(vec![t], 0, "Dropped file".into());
        } else {
            ctx.toast(Some(Icon::Warning), "That isn't a music file Aura can play");
        }
    }

    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        self.lib.save_if_dirty();
        self.settings.window = (ctx.screen.width(), ctx.screen.height());
        self.settings.save();
        true
    }

    fn window_created(&mut self, window: &rust_glass::winit::window::Window) {
        self.media.attach(window, self.jobs.wake.clone());
    }
}
