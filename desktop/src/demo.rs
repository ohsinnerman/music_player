//! Screenshots of the UI with made-up content (`cargo run --features shot -- <dir>`).

use rust_glass::headless::Headless;
use rust_glass::input::Event;
use rust_glass::prelude::*;

use super::*;
use crate::art::Decoded;

fn art(seed: u32) -> Decoded {
    let (w, h) = (320u32, 320u32);
    let hues = [(255, 90, 54), (88, 86, 214), (48, 176, 199), (255, 45, 111), (52, 199, 89), (255, 204, 0), (175, 82, 222), (10, 132, 255)];
    let a = hues[seed as usize % hues.len()];
    let b = hues[(seed as usize * 3 + 1) % hues.len()];
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let t = (fx * 0.6 + fy * 0.4).clamp(0.0, 1.0);
            let cx = fx - 0.35 - (seed % 3) as f32 * 0.12;
            let cy = fy - 0.4;
            let ring = ((cx * cx + cy * cy).sqrt() * (14.0 + seed as f32)).sin() * 0.5 + 0.5;
            let k = 0.75 + 0.25 * ring;
            let mix = |i: usize| ((a_(a, i) * (1.0 - t) + a_(b, i) * t) * k) as u8;
            rgba.extend_from_slice(&[mix(0), mix(1), mix(2), 255]);
        }
    }
    let palette = crate::palette::compute(&rgba);
    Decoded { w, h, rgba, palette }
}

fn a_(c: (u8, u8, u8), i: usize) -> f32 {
    [c.0, c.1, c.2][i] as f32
}

fn track(i: u32, title: &str, artist: &str, album: &str, secs: u64) -> Track {
    let key = format!("demo:{}", i % 9);
    Track {
        id: format!("t{i}"),
        title: title.into(),
        artists: vec![NamedRef { id: format!("ar{}", i % 4), name: artist.into() }],
        album: Some(AlbumRef { id: format!("al{}", i % 5), title: album.into() }),
        duration_ms: secs * 1000,
        artwork: Artwork { small: Some(key.clone()), medium: Some(key.clone()), large: Some(key) },
        explicit: i % 5 == 2,
        stream_kind: "full".into(),
        ..Default::default()
    }
}

fn demo_tracks() -> Vec<Track> {
    let names = [
        ("Midnight Static", "Neon Harbor", "Afterglow"),
        ("Paper Planets", "Lumen", "Orbit Songs"),
        ("Cold Fire", "The Velvet Hours", "Embers"),
        ("Glass Garden", "Mira Sol", "Glass Garden"),
        ("Undertow", "Harbor Lights", "Tides"),
        ("Satellite Hearts", "Neon Harbor", "Afterglow"),
        ("Low Sun", "Juniper", "Low Sun"),
        ("Echo Chamber", "Static Bloom", "Rooms"),
        ("Gold Rush", "Copperline", "Frontier"),
        ("Late Train", "Mira Sol", "Glass Garden"),
        ("Signal Fade", "Lumen", "Orbit Songs"),
        ("Wildflower Road", "Juniper", "Low Sun"),
    ];
    names.iter().enumerate().map(|(i, (t, a, al))| track(i as u32, t, a, al, 170 + (i as u64 * 37) % 120)).collect()
}

impl AuraApp {
    fn demo(&mut self, ctx: &mut Context) {
        for i in 0..9 {
            self.art.arrived(ctx, format!("demo:{i}"), Some(art(i)));
        }
        let tracks = demo_tracks();
        let album = |i: u32, t: &str, a: &str| Album {
            id: format!("al{i}"),
            title: t.into(),
            artists: vec![NamedRef { id: "ar".into(), name: a.into() }],
            artwork: Artwork { small: Some(format!("demo:{}", i % 9)), medium: Some(format!("demo:{}", i % 9)), large: Some(format!("demo:{}", i % 9)) },
            release_date: Some(format!("{}-01-01", 2019 + i)),
            ..Default::default()
        };
        let albums: Vec<Item> = [("Afterglow", "Neon Harbor"), ("Orbit Songs", "Lumen"), ("Embers", "The Velvet Hours"), ("Glass Garden", "Mira Sol"), ("Tides", "Harbor Lights"), ("Low Sun", "Juniper"), ("Rooms", "Static Bloom")]
            .iter()
            .enumerate()
            .map(|(i, (t, a))| Item::Album(album(i as u32 + 1, t, a)))
            .collect();
        let artists: Vec<Item> = ["Neon Harbor", "Lumen", "Mira Sol", "Juniper", "Copperline", "Static Bloom"]
            .iter()
            .enumerate()
            .map(|(i, n)| Item::Artist(Artist { id: format!("ar{i}"), name: (*n).into(), image: Artwork { medium: Some(format!("demo:{}", (i + 4) % 9)), ..Default::default() }, ..Default::default() }))
            .collect();
        let genres: Vec<Item> = [("Indie", "#FF5A36", "#7A1FD6"), ("Electronic", "#0A84FF", "#1B3A8C"), ("Hip-Hop", "#FF9500", "#9A2E12"), ("Chill", "#30B0C7", "#14505C"), ("Rock", "#FF3B30", "#5C0A0A"), ("Jazz", "#AF52DE", "#3A1A5C")]
            .iter()
            .enumerate()
            .map(|(i, (n, a, b))| Item::Genre(Genre { id: format!("g{i}"), name: (*n).into(), colors: vec![(*a).into(), (*b).into()], image: None }))
            .collect();
        let sec = |id: &str, title: &str, layout: &str, items: Vec<Item>| Section { id: id.into(), title: title.into(), subtitle: None, layout: layout.into(), items };
        self.home = Some(Load::Ready(vec![
            sec("new", "New releases", "shelf", albums.clone()),
            sec("quick", "Quick picks", "quickpicks", tracks.iter().cloned().map(Item::Track).collect()),
            sec("artists", "Artists you might like", "artists", artists),
            sec("genres", "Moods & genres", "genres", genres),
        ]));
        for t in tracks.iter().take(7) {
            self.lib.liked.push(t.clone());
        }
        self.lib.local = tracks.iter().rev().cloned().map(|mut t| {
            t.local_path = Some(format!("D:/Music/{}.flac", t.title));
            t.format = Some("FLAC 24/96".into());
            t
        }).collect();
        self.lib.folders = vec!["D:\\Music".into()];
        self.lib.playlists = vec![
            crate::library::UserPlaylist { id: "p1".into(), title: "Late night drive".into(), tracks: tracks[2..9].to_vec() },
            crate::library::UserPlaylist { id: "p2".into(), title: "Focus".into(), tracks: tracks[..4].to_vec() },
        ];
        let lines = [
            "Streetlights hum a static song",
            "I've been driving all night long",
            "Every signal fading out",
            "Midnight static, sing it loud",
            "",
            "Hold the frequency, hold me close",
            "Tune me in where the quiet goes",
            "All the stations blur to one",
            "Midnight static till the sun",
            "Midnight static till the sun",
        ];
        let synced = lines.iter().enumerate().map(|(i, l)| LyricLine { time_ms: 20_000.0 + i as f64 * 5_000.0, text: (*l).into() }).collect();
        self.lyrics.insert("t0".into(), Load::Ready(Some(Lyrics { synced: Some(synced), plain: None, instrumental: false })));
        self.queue.tracks = tracks.clone();
        self.queue.index = 0;
        self.queue.context = "Quick picks".into();
        self.demo_pos = Some(47.0);
        self.snap.format = Some("FLAC 24/96".into());
    }
}

fn signal(tap: &Tap, t: f64) {
    let rate = 48_000u32;
    let n = 800;
    let mut buf = Vec::with_capacity(n);
    for i in 0..n {
        let s = t + i as f64 / rate as f64;
        let beat = (s * 125.0 / 60.0).fract();
        let kick = (-(beat * 18.0)).exp() * (std::f64::consts::TAU * (55.0 + 90.0 * (-(beat * 30.0)).exp()) * s).sin();
        let bass = 0.35 * (std::f64::consts::TAU * 82.4 * s).sin();
        let pad = 0.15 * (std::f64::consts::TAU * 440.0 * s).sin() + 0.1 * (std::f64::consts::TAU * 1320.0 * s).sin();
        let hat = if (s * 125.0 / 30.0).fract() < 0.03 { 0.2 * ((i * 7919) % 97) as f64 / 97.0 } else { 0.0 };
        buf.push((0.6 * kick + bass + pad + hat) as f32);
    }
    tap.push(&buf, rate);
}

fn save(h: &Headless, w: u32, hh: u32, path: &str) {
    let px = h.pixels();
    image::save_buffer(path, &px, w, hh, image::ColorType::Rgba8).expect("save");
    println!("wrote {path}");
}

pub fn shots(dir: &str) {
    let (w, hh) = (1440u32, 900u32);
    let mut h = Headless::new(w, hh, 1.0).expect("gpu");
    println!("gpu: {}", h.describe());
    let mut app = AuraApp::new(Settings::default());
    app.setup(&mut h.ctx);
    app.demo(&mut h.ctx);
    h.settle(&mut app, 1.5);
    save(&h, w, hh, &format!("{dir}/1-home.png"));

    app.go(Route::Library);
    h.settle(&mut app, 1.0);
    save(&h, w, hh, &format!("{dir}/2-library.png"));

    app.go(Route::Liked);
    h.settle(&mut app, 1.0);
    save(&h, w, hh, &format!("{dir}/3-liked.png"));

    app.tab = Tab::Lyrics;
    app.now_open = true;
    h.settle(&mut app, 1.6);
    save(&h, w, hh, &format!("{dir}/4-lyrics.png"));

    app.tab = Tab::Queue;
    h.settle(&mut app, 1.0);
    save(&h, w, hh, &format!("{dir}/5-queue.png"));

    app.tab = Tab::Visualizer;
    let mut t = 0.0;
    for _ in 0..40 {
        signal(&app.tap, t);
        t += 1.0 / 60.0;
        h.step(&mut app, 1.0 / 60.0, &[]);
    }
    save(&h, w, hh, &format!("{dir}/6-visualizer.png"));

    app.now_open = false;
    app.go(Route::Settings);
    h.settle(&mut app, 1.2);
    save(&h, w, hh, &format!("{dir}/7-settings.png"));

    // Hover + right click a song row on Home for the context menu.
    app.go(Route::Home);
    h.settle(&mut app, 1.0);
    let at = vec2(560.0, 520.0);
    h.step(&mut app, 1.0 / 60.0, &[Event::PointerMoved(at)]);
    h.step(&mut app, 1.0 / 60.0, &[Event::SecondaryDown]);
    h.settle(&mut app, 1.0);
    save(&h, w, hh, &format!("{dir}/8-menu.png"));
}
