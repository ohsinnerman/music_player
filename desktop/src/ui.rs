//! Building blocks for Aura's pages: song rows, cover cards, shelves, headers.

use std::collections::HashMap;
use std::rc::Rc;

use rust_glass::prelude::*;
use rust_glass::text::TextLayout;

use crate::art::ArtCache;
use crate::jobs::Jobs;
use crate::library::Library;
use crate::model::*;

pub const ROW_H: f32 = 58.0;
pub const EMBER: Color = Color::hex(0xFF5A36);

/// Where an action came from and what it should do (applied after the frame is drawn).
#[derive(Clone, Debug)]
pub enum Action {
    Play { list: Vec<Track>, index: usize, context: String },
    Shuffle { list: Vec<Track>, context: String },
    PlayNext(Track),
    AddToQueue(Track),
    ToggleLike(Track),
    Open(Route),
    AddToPlaylist(String, Track),
    NewPlaylistWith(Track),
    RemoveFromPlaylist(String, String),
    Radio(Track),
    QueueJump(usize),
    QueueRemove(usize),
    Seek(f64),
    AddFolder,
    RemoveFolder(usize),
    Rescan,
    NewPlaylist,
    DeletePlaylist(String),
    RenamePlaylist(String),
    /// Send a clip of a song on this PC to be identified (AI).
    Listen(Track),
    /// Look the song up again (after fixing its tags, say).
    FindLyricsAgain(Track),
    OpenCast,
    SignIn,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Home,
    Search,
    Library,
    Liked,
    Local,
    History,
    Album(String),
    Artist(String),
    Playlist(String),
    Genre(String),
    MyPlaylist(String),
    Settings,
    Sound,
    LocalAlbum(String),
    LocalArtist(String),
}

/// What every page and widget needs besides the `Ui`.
pub struct Kit<'a> {
    pub art: &'a mut ArtCache,
    pub jobs: &'a Jobs,
    pub lib: &'a Library,
    pub acts: &'a mut Vec<Action>,
    pub now_id: Option<&'a str>,
    pub playing: bool,
    pub trunc: &'a mut HashMap<(String, u32, String), String>,
}

/* ───────────── Text ───────────── */

pub fn style(size: f32, weight: Weight) -> TextStyle {
    TextStyle::new(size).weight(weight)
}

/// Lays out `s` on one line, cut with "…" to fit `max_w`.
pub fn fit(ui: &mut Ui, trunc: &mut HashMap<(String, u32, String), String>, s: &str, st: &TextStyle, max_w: f32) -> Rc<TextLayout> {
    let full = ui.layout_text(s, st);
    if full.size.x <= max_w || s.is_empty() || max_w <= 8.0 {
        return full;
    }
    let key = (s.to_owned(), max_w as u32, format!("{}{:?}", st.size, st.weight));
    if let Some(t) = trunc.get(&key) {
        let t = t.clone();
        return ui.layout_text(&t, st);
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand = format!("{}…", chars[..mid].iter().collect::<String>().trim_end());
        if ui.layout_text(&cand, st).size.x <= max_w { lo = mid } else { hi = mid - 1 }
    }
    let out = format!("{}…", chars[..lo].iter().collect::<String>().trim_end());
    if trunc.len() > 4000 {
        trunc.clear();
    }
    trunc.insert(key, out.clone());
    ui.layout_text(&out, st)
}

/// Draws one line of text at `pos` (top-left), cut to `max_w`. Returns its size.
pub fn text(ui: &mut Ui, k: &mut Kit, pos: Vec2, s: &str, st: &TextStyle, color: Color, max_w: f32) -> Vec2 {
    let l = fit(ui, k.trunc, s, st, max_w);
    let size = l.size;
    ui.painter().text(pos, &l, color);
    size
}

pub fn page_title(ui: &mut Ui, title: &str) {
    let st = style(30.0, Weight::Bold);
    let c = ui.surface.text_color();
    ui.styled_text(title, st, c);
    ui.space(6.0);
}

pub fn section_title(ui: &mut Ui, title: &str, subtitle: Option<&str>) {
    ui.space(10.0);
    let c = ui.surface.text_color();
    ui.styled_text(title, style(20.0, Weight::Bold), c);
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        ui.secondary(s);
    }
    ui.space(4.0);
}

/* ───────────── Images ───────────── */

/// A cover (or a quiet placeholder while it loads).
pub fn cover(ui: &mut Ui, k: &mut Kit, key: Option<&str>, r: Rect, corner: impl Into<Corner> + Copy) {
    let id = key.and_then(|key| k.art.get(k.jobs, key));
    let mut p = ui.painter();
    match id {
        Some(id) => p.image(r, corner, id, rect(0.0, 0.0, 1.0, 1.0), Color::WHITE),
        None => {
            p.gradient(r, corner, Color::gray(0.22), Color::gray(0.12), vec2(0.3, 1.0));
            p.icon(r.center(), (r.width() * 0.32).min(40.0), Icon::Music, Color::white(0.28));
        }
    }
}

/* ───────────── Song rows ───────────── */

pub struct RowOpts<'a> {
    pub number: Option<usize>,
    pub show_album: bool,
    pub context: &'a str,
    /// User playlist the row belongs to (adds "Remove from this playlist").
    pub playlist: Option<&'a str>,
}

/// One song. Click plays it (with the rest of `list` queued after it); right click for more.
pub fn track_row(ui: &mut Ui, k: &mut Kit, list: &[Track], i: usize, o: &RowOpts) {
    let t = &list[i];
    let w = ui.available_width();
    let r = ui.allocate_response(vec2(w, ROW_H), Sense::Click);
    let rr = r.rect;
    let current = k.now_id == Some(t.id.as_str());
    let hover = ui.ctx.animate_bool(r.id.with("hov"), r.hovered, Tuning::SNAP);
    let fill = ui.surface.fill_color();
    let (fg, fg2) = (ui.surface.text_color(), ui.surface.secondary_color());
    if hover > 0.01 || current {
        let a = if current { 0.9f32.max(hover) } else { hover };
        ui.painter().fill(rr, Corner::Radius(12.0), fill.fade(a));
    }
    let mut x = rr.min.x + 10.0;
    if let Some(n) = o.number {
        let st = style(14.0, Weight::Medium);
        if current {
            ui.painter().icon(vec2(x + 12.0, rr.center().y), 16.0, if k.playing { Icon::Volume } else { Icon::Pause }, EMBER);
        } else {
            let l = ui.layout_text(&n.to_string(), &st);
            ui.painter().text(vec2(x + 12.0 - l.size.x / 2.0, rr.center().y - l.size.y / 2.0), &l, fg2);
        }
        x += 36.0;
    } else {
        let c = rect(x, rr.min.y + 8.0, ROW_H - 16.0, ROW_H - 16.0);
        cover(ui, k, t.art_key(0).as_deref(), c, Corner::Radius(8.0));
        x += ROW_H - 4.0;
    }
    let dur_w = 56.0;
    let heart_w = 40.0;
    let album_w = if o.show_album && w > 760.0 { (w * 0.28).min(320.0) } else { 0.0 };
    let title_w = (rr.max.x - x - dur_w - heart_w - album_w - 20.0).max(60.0);
    let title_color = if current { EMBER } else { fg };
    let mut tx = x;
    if t.explicit {
        let e = rect(tx, rr.center().y - 18.0, 14.0, 14.0);
        ui.painter().fill(e, Corner::Radius(3.0), fg2.fade(0.6));
        let l = ui.layout_text("E", &style(9.5, Weight::Bold));
        ui.painter().text(vec2(e.center().x - l.size.x / 2.0, e.center().y - l.size.y / 2.0), &l, Color::BLACK);
        tx += 19.0;
    }
    text(ui, k, vec2(tx, rr.center().y - 19.0), &t.title, &style(14.5, Weight::Semibold), title_color, title_w - (tx - x));
    let mut sub = t.artist_names();
    if t.is_preview() {
        sub = format!("Preview · {sub}");
    }
    text(ui, k, vec2(x, rr.center().y + 2.0), &sub, &style(12.5, Weight::Regular), fg2, title_w);
    if album_w > 0.0
        && let Some(a) = &t.album
    {
        text(ui, k, vec2(rr.max.x - dur_w - heart_w - album_w, rr.center().y - 9.0), &a.title, &style(13.0, Weight::Regular), fg2, album_w - 16.0);
    }
    // Heart.
    let liked = k.lib.is_liked(&t.id);
    let hr = rect(rr.max.x - dur_w - heart_w, rr.min.y, heart_w, ROW_H);
    let hid = ui.make_id(("heart", &t.id, i));
    let hres = ui.interact(hid, hr, Sense::Click);
    if liked || hover > 0.05 || hres.hovered {
        let c = if liked { EMBER } else { fg2.fade(if hres.hovered { 1.0 } else { hover }) };
        ui.painter().icon(hr.center(), 17.0, Icon::Heart, if liked { c } else { c.fade(0.7) });
    }
    if hres.clicked {
        k.acts.push(Action::ToggleLike(t.clone()));
    }
    // Duration.
    if t.duration_ms > 0 {
        let l = ui.layout_text(&fmt_time(t.duration_ms as f64 / 1000.0), &style(12.5, Weight::Regular));
        ui.painter().text(vec2(rr.max.x - 14.0 - l.size.x, rr.center().y - l.size.y / 2.0), &l, fg2);
    }
    if r.clicked && !hres.clicked {
        k.acts.push(Action::Play { list: list.to_vec(), index: i, context: o.context.to_owned() });
    }
    track_menu(ui, k, &r, t, o.playlist);
}

/// Right-click menu for a song.
pub fn track_menu(ui: &mut Ui, k: &mut Kit, r: &Response, t: &Track, playlist: Option<&str>) {
    let mut chosen: Option<Action> = None;
    let menu_id = r.id.with("ctx");
    let lib = k.lib;
    context_menu(ui.ctx, r, 250.0, |ui| {
        if ui.add(MenuItem::new("Play next").icon(Icon::Forward)).clicked() {
            chosen = Some(Action::PlayNext(t.clone()));
        }
        if ui.add(MenuItem::new("Add to queue").icon(Icon::Layers)).clicked() {
            chosen = Some(Action::AddToQueue(t.clone()));
        }
        if !t.is_local() && ui.add(MenuItem::new("Start radio").icon(Icon::Wifi)).clicked() {
            chosen = Some(Action::Radio(t.clone()));
        }
        ui.separator();
        let liked = lib.is_liked(&t.id);
        if ui.add(MenuItem::new(if liked { "Remove from Liked Songs" } else { "Add to Liked Songs" }).icon(Icon::Heart)).clicked() {
            chosen = Some(Action::ToggleLike(t.clone()));
        }
        for p in &lib.playlists {
            if Some(p.id.as_str()) != playlist && ui.add(MenuItem::new(&format!("Add to “{}”", p.title)).icon(Icon::Plus)).clicked() {
                chosen = Some(Action::AddToPlaylist(p.id.clone(), t.clone()));
            }
        }
        if ui.add(MenuItem::new("New playlist with this song").icon(Icon::Plus)).clicked() {
            chosen = Some(Action::NewPlaylistWith(t.clone()));
        }
        if let Some(pid) = playlist
            && ui.add(MenuItem::new("Remove from this playlist").icon(Icon::Trash).destructive()).clicked()
        {
            chosen = Some(Action::RemoveFromPlaylist(pid.to_owned(), t.id.clone()));
        }
        if !t.is_local() {
            ui.separator();
            if let Some(a) = t.album.as_ref().filter(|a| !a.id.is_empty())
                && ui.add(MenuItem::new("Go to album").icon(Icon::Grid)).clicked()
            {
                chosen = Some(Action::Open(Route::Album(a.id.clone())));
            }
            if let Some(a) = t.artists.first().filter(|a| !a.id.is_empty())
                && ui.add(MenuItem::new("Go to artist").icon(Icon::User)).clicked()
            {
                chosen = Some(Action::Open(Route::Artist(a.id.clone())));
            }
        }
    });
    if let Some(a) = chosen {
        ui.ctx.set_popup(menu_id, false);
        k.acts.push(a);
    }
}

/// A list of songs (all laid out; for very long lists use `ScrollArea::show_rows` with `track_row`).
pub fn track_list(ui: &mut Ui, k: &mut Kit, list: &[Track], numbered: bool, show_album: bool, context: &str) {
    for i in 0..list.len() {
        let o = RowOpts { number: numbered.then_some(i + 1), show_album, context, playlist: None };
        track_row(ui, k, list, i, &o);
    }
}

/* ───────────── Cards ───────────── */

pub enum CardShape {
    Square,
    Round,
}

/// Cover + two lines. Returns true when clicked. A hover lifts it slightly.
pub fn card(ui: &mut Ui, k: &mut Kit, size: f32, art: Option<&str>, title: &str, sub: &str, shape: CardShape) -> Response {
    let r = ui.allocate_response(vec2(size, size + 48.0), Sense::Click);
    let lift = ui.ctx.animate_bool(r.id.with("lift"), r.hovered, Tuning::PRESS);
    let c = rect(r.rect.min.x, r.rect.min.y, size, size).translate(vec2(0.0, -3.0 * lift));
    let corner = match shape {
        CardShape::Square => Corner::Radius(12.0),
        CardShape::Round => Corner::Capsule,
    };
    if lift > 0.01 {
        ui.painter().shadow(c, corner, 18.0, Color::black(0.35 * lift));
    }
    cover(ui, k, art, c, corner);
    if lift > 0.01 && matches!(shape, CardShape::Square) {
        let b = Rect::from_center_size(vec2(c.max.x - 26.0, c.max.y - 26.0), vec2(40.0, 40.0));
        let mut p = ui.painter();
        p.fill(b, Corner::Capsule, EMBER.fade(lift));
        p.icon(b.center() + vec2(1.5, 0.0), 18.0, Icon::Play, Color::WHITE.fade(lift));
    }
    let (fg, fg2) = (ui.surface.text_color(), ui.surface.secondary_color());
    let center = matches!(shape, CardShape::Round);
    let tl = fit(ui, k.trunc, title, &style(14.0, Weight::Semibold), size);
    let sl = fit(ui, k.trunc, sub, &style(12.5, Weight::Regular), size);
    let tx = if center { r.rect.center().x - tl.size.x / 2.0 } else { r.rect.min.x };
    let sx = if center { r.rect.center().x - sl.size.x / 2.0 } else { r.rect.min.x };
    let mut p = ui.painter();
    p.text(vec2(tx, r.rect.min.y + size + 8.0), &tl, fg);
    p.text(vec2(sx, r.rect.min.y + size + 27.0), &sl, fg2);
    r
}

pub fn album_card(ui: &mut Ui, k: &mut Kit, a: &Album, size: f32) {
    let year = a.release_date.as_deref().and_then(|d| d.get(..4)).unwrap_or("");
    let artist = a.artists.first().map(|x| x.name.as_str()).unwrap_or("");
    let sub = if year.is_empty() { artist.to_owned() } else { format!("{year} · {artist}") };
    if card(ui, k, size, a.artwork.pick(1), &a.title, &sub, CardShape::Square).clicked {
        k.acts.push(Action::Open(Route::Album(a.id.clone())));
    }
}

pub fn artist_card(ui: &mut Ui, k: &mut Kit, a: &Artist, size: f32) {
    if card(ui, k, size, a.image.pick(1), &a.name, "Artist", CardShape::Round).clicked {
        k.acts.push(Action::Open(Route::Artist(a.id.clone())));
    }
}

pub fn playlist_card(ui: &mut Ui, k: &mut Kit, p: &Playlist, size: f32) {
    let sub = p.owner.as_ref().map(|o| o.name.clone()).unwrap_or_else(|| "Playlist".into());
    if card(ui, k, size, p.artwork.pick(1), &p.title, &sub, CardShape::Square).clicked {
        k.acts.push(Action::Open(Route::Playlist(p.id.clone())));
    }
}

pub fn track_card(ui: &mut Ui, k: &mut Kit, list: &[Track], i: usize, size: f32, context: &str) {
    let t = &list[i];
    let r = card(ui, k, size, t.art_key(1).as_deref(), &t.title, &t.artist_names(), CardShape::Square);
    if r.clicked {
        k.acts.push(Action::Play { list: list.to_vec(), index: i, context: context.to_owned() });
    }
    track_menu(ui, k, &r, t, None);
}

pub fn genre_tile(ui: &mut Ui, k: &mut Kit, g: &Genre, w: f32) {
    let r = ui.allocate_response(vec2(w, 96.0), Sense::Click);
    let a = parse_hex(g.colors.first()).unwrap_or(Color::hex(0x5856D6));
    let b = parse_hex(g.colors.get(1)).unwrap_or(Color::hex(0xFF5A36));
    let lift = ui.ctx.animate_bool(r.id.with("lift"), r.hovered, Tuning::PRESS);
    let rr = r.rect.expand(2.0 * lift);
    ui.painter().gradient(rr, Corner::Radius(16.0), a, b, vec2(1.0, 1.0));
    let st = style(18.0, Weight::Bold);
    text(ui, k, vec2(rr.min.x + 16.0, rr.min.y + 14.0), &g.name, &st, Color::WHITE, w - 32.0);
    if r.clicked {
        k.acts.push(Action::Open(Route::Genre(g.id.clone())));
    }
}

fn parse_hex(s: Option<&String>) -> Option<Color> {
    let s = s?.trim_start_matches('#');
    let s = if s.len() == 3 { s.chars().flat_map(|c| [c, c]).collect::<String>() } else { s.to_owned() };
    u32::from_str_radix(s.get(..6)?, 16).ok().map(Color::hex)
}

/// A horizontal shelf of cards.
pub fn shelf(ui: &mut Ui, id: &'static str, height: f32, f: impl FnOnce(&mut Ui)) {
    ScrollArea::horizontal().id(id).height(height).fade_sides(0.0, 40.0).show(ui, |ui| {
        ui.spacing = 18.0;
        f(ui);
    });
}

/// Big header for album / playlist / artist pages: art, kind, title, meta, buttons.
pub fn header(ui: &mut Ui, k: &mut Kit, art: Option<&str>, round: bool, kind: &str, title: &str, meta: &str, tracks: &[Track], context: &str) {
    let w = ui.available_width();
    let size = if w > 700.0 { 220.0 } else { 160.0 };
    let r = ui.allocate(vec2(w, size));
    let corner = if round { Corner::Capsule } else { Corner::Radius(16.0) };
    let c = rect(r.min.x, r.min.y, size, size);
    ui.painter().shadow(c, corner, 30.0, Color::black(0.45));
    cover(ui, k, art, c, corner);
    let x = c.max.x + 28.0;
    let tw = r.max.x - x;
    let (fg, fg2) = (ui.surface.text_color(), ui.surface.secondary_color());
    let kind_st = style(12.0, Weight::Bold);
    text(ui, k, vec2(x, r.min.y + size - 168.0), &kind.to_uppercase(), &kind_st, fg2, tw);
    let tst = style(if title.chars().count() > 22 { 30.0 } else { 40.0 }, Weight::Bold);
    text(ui, k, vec2(x, r.min.y + size - 146.0), title, &tst, fg, tw);
    text(ui, k, vec2(x, r.min.y + size - 92.0), meta, &style(14.0, Weight::Regular), fg2, tw);
    if !tracks.is_empty() {
        ui.in_rect(("hdr-btns", title), rect(x, r.min.y + size - 50.0, tw, 44.0), |ui| {
            ui.horizontal(|ui| {
                if ui.add(Button::new("Play").icon(Icon::Play).prominent()).clicked() {
                    k.acts.push(Action::Play { list: tracks.to_vec(), index: 0, context: context.to_owned() });
                }
                if ui.add(Button::new("Shuffle").icon(Icon::ChevronsUpDown)).clicked() {
                    k.acts.push(Action::Shuffle { list: tracks.to_vec(), context: context.to_owned() });
                }
            });
        });
    }
    ui.space(18.0);
}

pub fn loading(ui: &mut Ui) {
    ui.space(40.0);
    ui.horizontal_centered(|ui| ui.spinner());
}

/// Shows an error with a retry button; returns true when retry was clicked.
pub fn failed(ui: &mut Ui, msg: &str) -> bool {
    ui.space(30.0);
    ui.label(&format!("Couldn't load this — {msg}"));
    ui.space(8.0);
    ui.button("Try again").clicked()
}
