//! The pages of the main area.

use rust_glass::prelude::*;

use crate::model::*;
use crate::ui::*;

pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// Card size for shelves at this width.
fn card_size(w: f32) -> f32 {
    if w > 1100.0 { 180.0 } else { 160.0 }
}

/* ───────────── Home ───────────── */

pub fn home(ui: &mut Ui, k: &mut Kit, home: Option<&Load<Vec<Section>>>) -> bool {
    let hour = hour_now();
    page_title(ui, if hour < 5 { "Late night" } else if hour < 12 { "Good morning" } else if hour < 18 { "Good afternoon" } else { "Good evening" });
    match home {
        None | Some(Load::Loading) => loading(ui),
        Some(Load::Failed(e)) => return failed(ui, e),
        Some(Load::Ready(sections)) => {
            let w = ui.available_width();
            for (si, s) in sections.iter().enumerate() {
                section(ui, k, s, si, w);
            }
        }
    }
    false
}

fn hour_now() -> u32 {
    // Local hour without a time-zone crate: the offset isn't known, so use UTC+05:30-agnostic system time
    // through the OS's local clock where available.
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTime {
            y: u16,
            m: u16,
            dow: u16,
            d: u16,
            h: u16,
            min: u16,
            s: u16,
            ms: u16,
        }
        unsafe extern "system" {
            fn GetLocalTime(t: *mut SystemTime);
        }
        let mut t = SystemTime { y: 0, m: 0, dow: 0, d: 0, h: 12, min: 0, s: 0, ms: 0 };
        unsafe { GetLocalTime(&mut t) };
        t.h as u32
    }
    #[cfg(not(windows))]
    {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        ((secs / 3600) % 24) as u32
    }
}

const SHELF_IDS: [&str; 16] = ["s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "s12", "s13", "s14", "s15"];

fn section(ui: &mut Ui, k: &mut Kit, s: &Section, si: usize, w: f32) {
    let tracks: Vec<Track> = s.items.iter().filter_map(|i| if let Item::Track(t) = i { Some(t.clone()) } else { None }).collect();
    let id = SHELF_IDS[si.min(SHELF_IDS.len() - 1)];
    section_title(ui, &s.title, s.subtitle.as_deref());
    let size = card_size(w);
    match s.layout.as_str() {
        "chart" | "quickpicks" if !tracks.is_empty() => {
            let n = tracks.len().min(10);
            let cols = if w > 900.0 { 2 } else { 1 };
            let per = n.div_ceil(cols);
            ui.grid(cols, 18.0, |ui, col| {
                for i in col * per..((col + 1) * per).min(n) {
                    let o = RowOpts { number: (s.layout == "chart").then_some(i + 1), show_album: false, context: &s.title, playlist: None };
                    track_row(ui, k, &tracks, i, &o);
                }
            });
        }
        "genres" => {
            let cols = ((w / 220.0) as usize).clamp(2, 6);
            let genres: Vec<&Genre> = s.items.iter().filter_map(|i| if let Item::Genre(g) = i { Some(g) } else { None }).collect();
            let tile = (w - 16.0 * (cols as f32 - 1.0)) / cols as f32;
            for row in genres.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing = 16.0;
                    for g in row {
                        genre_tile(ui, k, g, tile);
                    }
                });
                ui.space(6.0);
            }
        }
        _ => {
            let big = s.layout == "hero";
            let size = if big { size * 1.45 } else { size };
            shelf(ui, id, size + 56.0, |ui| {
                for (i, item) in s.items.iter().enumerate() {
                    match item {
                        Item::Track(t) => {
                            let idx = tracks.iter().position(|x| x.id == t.id).unwrap_or(0);
                            let _ = i;
                            track_card(ui, k, &tracks, idx, size, &s.title);
                        }
                        Item::Album(a) => album_card(ui, k, a, size),
                        Item::Artist(a) => artist_card(ui, k, a, size),
                        Item::Playlist(p) => playlist_card(ui, k, p, size),
                        Item::Genre(g) => genre_tile(ui, k, g, size),
                        Item::Unknown => {}
                    }
                }
            });
        }
    }
}

/* ───────────── Search ───────────── */

pub fn search(ui: &mut Ui, k: &mut Kit, query: &mut String, res: Option<&Load<SearchResults>>) -> bool {
    page_title(ui, "Search");
    let w = ui.available_width();
    ui.add(TextEdit::new(query).hint("Songs, albums, artists").search().width(w.min(560.0)));
    ui.space(8.0);
    if query.trim().is_empty() {
        ui.secondary("Type to search the catalogue. Songs from your PC are under On this PC.");
        let mine: Vec<Track> = k.lib.history.iter().take(12).cloned().collect();
        if !mine.is_empty() {
            section_title(ui, "Recently played", None);
            track_list(ui, k, &mine, false, true, "Recently played");
        }
        return false;
    }
    // Songs on this PC that match, first.
    let q = query.to_lowercase();
    let local: Vec<Track> = k
        .lib
        .local
        .iter()
        .filter(|t| t.title.to_lowercase().contains(&q) || t.artist_names().to_lowercase().contains(&q) || t.album.as_ref().is_some_and(|a| a.title.to_lowercase().contains(&q)))
        .take(6)
        .cloned()
        .collect();
    if !local.is_empty() {
        section_title(ui, "On this PC", None);
        track_list(ui, k, &local, false, true, "On this PC");
    }
    match res {
        None | Some(Load::Loading) => loading(ui),
        Some(Load::Failed(e)) => return failed(ui, e),
        Some(Load::Ready(r)) => {
            let size = card_size(w);
            if r.tracks.is_empty() && r.albums.is_empty() && r.artists.is_empty() && local.is_empty() {
                ui.space(20.0);
                ui.secondary(&format!("Nothing found for “{}”.", query.trim()));
            }
            if !r.tracks.is_empty() {
                section_title(ui, "Songs", None);
                let n = r.tracks.len().min(10);
                track_list(ui, k, &r.tracks[..n], false, true, &format!("Search: {}", query.trim()));
            }
            if !r.artists.is_empty() {
                section_title(ui, "Artists", None);
                shelf(ui, "search-artists", size + 56.0, |ui| {
                    for a in &r.artists {
                        artist_card(ui, k, a, size);
                    }
                });
            }
            if !r.albums.is_empty() {
                section_title(ui, "Albums", None);
                shelf(ui, "search-albums", size + 56.0, |ui| {
                    for a in &r.albums {
                        album_card(ui, k, a, size);
                    }
                });
            }
            if !r.playlists.is_empty() {
                section_title(ui, "Playlists", None);
                shelf(ui, "search-playlists", size + 56.0, |ui| {
                    for p in &r.playlists {
                        playlist_card(ui, k, p, size);
                    }
                });
            }
        }
    }
    false
}

/* ───────────── Album / artist / playlist / genre ───────────── */

pub fn album(ui: &mut Ui, k: &mut Kit, a: Option<&Load<Album>>) -> bool {
    match a {
        None | Some(Load::Loading) => loading(ui),
        Some(Load::Failed(e)) => return failed(ui, e),
        Some(Load::Ready(a)) => {
            let tracks = a.tracks.clone().unwrap_or_default();
            let artist = a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ");
            let year = a.release_date.as_deref().and_then(|d| d.get(..4)).unwrap_or("");
            let total: u64 = tracks.iter().map(|t| t.duration_ms).sum();
            let meta = [artist.as_str(), year, &format!("{} songs", tracks.len()), &fmt_minutes(total)].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ");
            let kind = a.album_type.as_deref().unwrap_or("album");
            header(ui, k, a.artwork.pick(2), false, kind, &a.title, &meta, &tracks, &a.title);
            track_list(ui, k, &tracks, true, false, &a.title);
            if let Some(d) = a.description.as_deref().filter(|d| !d.trim().is_empty()) {
                ui.space(16.0);
                ui.secondary(d);
            }
        }
    }
    false
}

fn fmt_minutes(ms: u64) -> String {
    let m = ms / 60_000;
    if m >= 60 { format!("{} hr {} min", m / 60, m % 60) } else { format!("{m} min") }
}

pub fn artist(ui: &mut Ui, k: &mut Kit, a: Option<&Load<ArtistDetail>>) -> bool {
    match a {
        None | Some(Load::Loading) => loading(ui),
        Some(Load::Failed(e)) => return failed(ui, e),
        Some(Load::Ready(a)) => {
            let meta = a.followers.map(|f| format!("{} followers", group(f))).unwrap_or_default();
            header(ui, k, a.image.pick(2), true, "Artist", &a.name, &meta, &a.top_tracks, &a.name);
            if !a.top_tracks.is_empty() {
                section_title(ui, "Popular", None);
                let n = a.top_tracks.len().min(10);
                track_list(ui, k, &a.top_tracks[..n], true, true, &a.name);
            }
            if !a.albums.is_empty() {
                section_title(ui, "Discography", None);
                let size = card_size(ui.available_width());
                shelf(ui, "artist-albums", size + 56.0, |ui| {
                    for al in &a.albums {
                        album_card(ui, k, al, size);
                    }
                });
            }
            if let Some(b) = a.bio.as_deref().filter(|b| !b.trim().is_empty()) {
                section_title(ui, "About", None);
                ui.card(|ui| {
                    ui.label(b);
                });
            }
        }
    }
    false
}

fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn playlist(ui: &mut Ui, k: &mut Kit, p: Option<&Load<Playlist>>) -> bool {
    match p {
        None | Some(Load::Loading) => loading(ui),
        Some(Load::Failed(e)) => return failed(ui, e),
        Some(Load::Ready(p)) => {
            let tracks = p.tracks.clone().unwrap_or_default();
            let owner = p.owner.as_ref().map(|o| o.name.clone()).unwrap_or_default();
            let meta = [owner, format!("{} songs", tracks.len())].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
            header(ui, k, p.artwork.pick(2), false, "Playlist", &p.title, &meta, &tracks, &p.title);
            if let Some(d) = p.description.as_deref().filter(|d| !d.trim().is_empty()) {
                ui.secondary(d);
                ui.space(8.0);
            }
            track_list(ui, k, &tracks, false, true, &p.title);
        }
    }
    false
}

pub fn genre(ui: &mut Ui, k: &mut Kit, g: Option<&Load<GenrePage>>) -> bool {
    match g {
        None | Some(Load::Loading) => loading(ui),
        Some(Load::Failed(e)) => return failed(ui, e),
        Some(Load::Ready(g)) => {
            let art = g.tracks.first().and_then(|t| t.art_key(2));
            header(ui, k, art.as_deref(), false, "Genre", &g.genre.name, &format!("{} songs", g.tracks.len()), &g.tracks, &g.genre.name);
            track_list(ui, k, &g.tracks, false, true, &g.genre.name);
        }
    }
    false
}

/* ───────────── Library ───────────── */

pub fn library(ui: &mut Ui, k: &mut Kit) {
    page_title(ui, "Library");
    let w = ui.available_width();
    let tile = ((w - 32.0) / 3.0).min(300.0);
    let (liked, local, hist) = (k.lib.liked.len(), k.lib.local.len(), k.lib.history.len());
    ui.horizontal(|ui| {
        ui.spacing = 16.0;
        big_tile(ui, k, tile, "Liked Songs", &format!("{liked} songs"), Icon::Heart, Color::hex(0xFF2D6F), Color::hex(0x7A1FD6), Route::Liked);
        big_tile(ui, k, tile, "On this PC", &format!("{local} songs"), Icon::Folder, Color::hex(0x2B7CFF), Color::hex(0x1B3A8C), Route::Local);
        big_tile(ui, k, tile, "Recently played", &format!("{hist} songs"), Icon::Calendar, Color::hex(0xFF8A3D), Color::hex(0x9A2E12), Route::History);
    });
    section_title(ui, "Your playlists", None);
    if k.lib.playlists.is_empty() {
        ui.secondary("No playlists yet. Right-click any song → New playlist with this song.");
    }
    let pls: Vec<(String, String, usize, Option<String>)> =
        k.lib.playlists.iter().map(|p| (p.id.clone(), p.title.clone(), p.tracks.len(), p.tracks.first().and_then(|t| t.art_key(1)))).collect();
    for (id, title, n, art) in pls {
        let r = ui.allocate_response(vec2(w, 64.0), Sense::Click);
        if r.hovered {
            let f = ui.surface.fill_color();
            ui.painter().fill(r.rect, Corner::Radius(12.0), f);
        }
        cover(ui, k, art.as_deref(), rect(r.rect.min.x + 8.0, r.rect.min.y + 8.0, 48.0, 48.0), Corner::Radius(8.0));
        let (fg, fg2) = (ui.surface.text_color(), ui.surface.secondary_color());
        text(ui, k, vec2(r.rect.min.x + 68.0, r.rect.min.y + 13.0), &title, &style(15.0, Weight::Semibold), fg, w - 90.0);
        text(ui, k, vec2(r.rect.min.x + 68.0, r.rect.min.y + 34.0), &format!("Playlist · {n} songs"), &style(12.5, Weight::Regular), fg2, w - 90.0);
        if r.clicked {
            k.acts.push(Action::Open(Route::MyPlaylist(id)));
        }
    }
    ui.space(8.0);
    if ui.add(Button::new("New playlist").icon(Icon::Plus)).clicked() {
        k.acts.push(Action::NewPlaylist);
    }
}

#[allow(clippy::too_many_arguments)]
fn big_tile(ui: &mut Ui, k: &mut Kit, w: f32, title: &str, sub: &str, icon: Icon, a: Color, b: Color, to: Route) {
    let r = ui.allocate_response(vec2(w, 120.0), Sense::Click);
    let lift = ui.ctx.animate_bool(r.id.with("lift"), r.hovered, Tuning::PRESS);
    let rr = r.rect.expand(2.0 * lift);
    let mut p = ui.painter();
    p.gradient(rr, Corner::Radius(18.0), a, b, vec2(1.0, 1.0));
    p.icon(vec2(rr.min.x + 30.0, rr.min.y + 30.0), 24.0, icon, Color::WHITE);
    drop(p);
    text(ui, k, vec2(rr.min.x + 18.0, rr.max.y - 52.0), title, &style(19.0, Weight::Bold), Color::WHITE, w - 30.0);
    text(ui, k, vec2(rr.min.x + 18.0, rr.max.y - 27.0), sub, &style(13.0, Weight::Medium), Color::white(0.8), w - 30.0);
    if r.clicked {
        k.acts.push(Action::Open(to));
    }
}

/// A long song list under a header (only visible rows are laid out).
pub fn long_list(ui: &mut Ui, k: &mut Kit, id: &'static str, title: &str, sub: &str, tracks: &[Track], playlist: Option<&str>, bottom: f32) {
    let (fg2, w) = (ui.surface.secondary_color(), ui.available_width());
    page_title(ui, title);
    ui.horizontal(|ui| {
        let _ = ui.styled_text(sub, style(13.0, Weight::Regular), fg2);
        if !tracks.is_empty() {
            if ui.add(Button::new("Play").icon(Icon::Play).prominent().small()).clicked() {
                k.acts.push(Action::Play { list: tracks.to_vec(), index: 0, context: title.to_owned() });
            }
            if ui.add(Button::new("Shuffle").small()).clicked() {
                k.acts.push(Action::Shuffle { list: tracks.to_vec(), context: title.to_owned() });
            }
        }
    });
    ui.space(6.0);
    if tracks.is_empty() {
        return;
    }
    let _ = w;
    ScrollArea::new().id(id).insets(0.0, bottom).show_rows(ui, ROW_H, tracks.len(), |ui, range| {
        for i in range {
            let o = RowOpts { number: None, show_album: true, context: title, playlist };
            track_row(ui, k, tracks, i, &o);
        }
    });
}

pub fn local(ui: &mut Ui, k: &mut Kit, scanning: bool, bottom: f32) {
    let folders = k.lib.folders.clone();
    let tracks = k.lib.local.clone();
    page_title(ui, "On this PC");
    ui.horizontal(|ui| {
        if ui.add(Button::new("Add a music folder").icon(Icon::Folder).prominent()).clicked() {
            k.acts.push(Action::AddFolder);
        }
        if !folders.is_empty() && ui.add(Button::new(if scanning { "Scanning…" } else { "Rescan" }).icon(Icon::Download)).clicked() && !scanning {
            k.acts.push(Action::Rescan);
        }
        if !tracks.is_empty() {
            if ui.add(Button::new("Play all").icon(Icon::Play)).clicked() {
                k.acts.push(Action::Play { list: tracks.clone(), index: 0, context: "On this PC".into() });
            }
            if ui.add(Button::new("Shuffle")).clicked() {
                k.acts.push(Action::Shuffle { list: tracks.clone(), context: "On this PC".into() });
            }
        }
    });
    if folders.is_empty() {
        ui.space(12.0);
        ui.secondary("Add the folders your music is in (FLAC, ALAC, WAV, MP3, AAC…). You can also drop a folder onto the window.");
        return;
    }
    ui.space(4.0);
    for (i, f) in folders.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.caption(f);
            if ui.add(Button::new("Remove").plain().small()).clicked() {
                k.acts.push(Action::RemoveFolder(i));
            }
        });
    }
    ui.space(6.0);
    ui.secondary(&format!("{} songs", tracks.len()));
    ui.space(4.0);
    ScrollArea::new().id("local").insets(0.0, bottom).show_rows(ui, ROW_H, tracks.len(), |ui, range| {
        for i in range {
            let o = RowOpts { number: None, show_album: true, context: "On this PC", playlist: None };
            track_row(ui, k, &tracks, i, &o);
        }
    });
}
