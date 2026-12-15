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
        self.lib.local = tracks
            .iter()
            .rev()
            .cloned()
            .map(|mut t| {
                t.id = format!("local:{}", t.title);
                t.local_path = Some(format!("D:/Music/{}.flac", t.title));
                t.format = Some("FLAC 24/96".into());
                t.file = Some(Box::new(crate::model::FileInfo { track_no: Some((t.title.len() % 9) as u32 + 1), year: Some("2024".into()), ..Default::default() }));
                t
            })
            .collect();
        self.lib.generation += 1;
        for (i, t) in self.lib.local.iter().enumerate() {
            if let Some(k) = t.art_key(0) {
                self.art.arrived(ctx, k, Some(art(i as u32 % 9)));
            }
        }
        self.lib.folders = vec!["D:\\Music".into()];
        self.lib.playlists = vec![
            crate::library::UserPlaylist { id: "p1".into(), title: "Late night drive".into(), tracks: tracks[2..9].to_vec(), remote: true, ..Default::default() },
            crate::library::UserPlaylist { id: "p2".into(), title: "Focus".into(), tracks: tracks[..4].to_vec(), ..Default::default() },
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
    // AURA_SHOT_SIZE=1920x1080 for another window size.
    let (w, hh) = std::env::var("AURA_SHOT_SIZE")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))))
        .unwrap_or((1440u32, 900u32));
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
    // Any picture for the Element scene (the stand-in otherwise).
    app.settings.viz_element = std::env::var("AURA_SHOT_ELEMENT").ok();
    for (style, name) in [(1usize, "6b-drift"), (2, "6c-halo"), (3, "6e-element")] {
        app.settings.viz_style = style;

        let t0 = std::time::Instant::now();
        for _ in 0..60 {
            signal(&app.tap, t);
            t += 1.0 / 60.0;
            h.step(&mut app, 1.0 / 60.0, &[]);
        }
        println!("{name}: {:.1} ms/frame (software GPU)", t0.elapsed().as_secs_f64() * 1000.0 / 60.0);
        save(&h, w, hh, &format!("{dir}/{name}.png"));
    }
    // Halfway through a swipe back to Drift.
    app.settings.viz_style = 1;
    for _ in 0..7 {
        signal(&app.tap, t);
        t += 1.0 / 60.0;
        h.step(&mut app, 1.0 / 60.0, &[]);
    }
    save(&h, w, hh, &format!("{dir}/6d-sliding.png"));
    let t0 = std::time::Instant::now();
    let f = app.frame;
    let colors = crate::viz::viz_colors(&crate::palette::FALLBACK);
    for i in 0..30 {
        app.x.scenes.prepare_drift(&mut h.ctx, rect(0.0, 0.0, 1440.0, 786.0), i as f32 * 0.016, &f, &colors);
    }
    println!("drift field: {:.1} ms on 2 cores", t0.elapsed().as_secs_f64() * 1000.0 / 30.0);
    app.settings.viz_style = 0;

    app.now_open = false;
    // Sound & equalizer.
    app.settings.sound.eq_enabled = true;
    app.settings.sound.bands = [5.0, 4.0, 2.0, 0.0, -1.0, -1.0, 0.0, 1.0, 3.0, 4.0];
    app.settings.sound.preset = Some("loudness".into());
    app.settings.sound.replay_gain = "album".into();
    app.x.eq_query = "HD 6".into();
    app.x.eq_sent = "HD 6".into();
    app.x.eq_results = Some(Load::Ready(vec![
        crate::model::HeadphoneProfile { name: "Sennheiser HD 600".into(), source: "oratory1990".into(), path: "a".into(), ..Default::default() },
        crate::model::HeadphoneProfile { name: "Sennheiser HD 650".into(), source: "oratory1990".into(), path: "b".into(), ..Default::default() },
        crate::model::HeadphoneProfile { name: "Sennheiser HD 660 S".into(), source: "Rtings".into(), path: "c".into(), ..Default::default() },
    ]));
    app.go(Route::Sound);
    h.settle(&mut app, 1.2);
    save(&h, w, hh, &format!("{dir}/9-sound.png"));

    app.x.local_tab = 1;
    app.go(Route::Local);
    h.settle(&mut app, 1.2);
    save(&h, w, hh, &format!("{dir}/10-local-albums.png"));

    let key = app.groups().0.first().map(|a| a.key.clone()).unwrap();
    app.x.album_info.insert(key.clone(), Load::Ready(crate::model::AlbumInfo { summary: Some("The second album, recorded over a winter in a converted church. Warm tape saturation, long reverb tails and songs about night driving.".into()), genres: vec!["Indie".into(), "Dream pop".into()], label: Some("Harbor Records".into()), ..Default::default() }));
    app.go(Route::LocalAlbum(key));
    h.settle(&mut app, 1.2);
    save(&h, w, hh, &format!("{dir}/11-local-album.png"));

    // A song on this PC with no lyrics: the AI offer.
    let lt = app.lib.local[0].clone();
    app.queue.tracks.insert(0, lt.clone());
    app.queue.index = 0;
    app.lyrics.insert(lt.id.clone(), Load::Ready(None));
    app.x.idents.set(&lt.id, crate::model::Ident { status: "nolyrics".into(), can_listen: true, ..Default::default() });
    app.tab = Tab::Lyrics;
    app.now_open = true;
    h.settle(&mut app, 1.4);
    save(&h, w, hh, &format!("{dir}/12-lyrics-ai.png"));
    app.now_open = false;
    app.queue.tracks.remove(0);

    app.x.auth_open = true;
    app.go(Route::Home);
    h.settle(&mut app, 1.2);
    save(&h, w, hh, &format!("{dir}/13-signin.png"));
    app.x.auth_open = false;

    app.x.cast_devices = vec![
        crate::cast::Device { id: "gc:1".into(), name: "Living Room TV".into(), kind: crate::cast::Kind::Gcast { ip: "192.168.1.20".parse().unwrap(), port: 8009, model: "Chromecast with Google TV".into(), group: false } },
        crate::cast::Device { id: "gc:2".into(), name: "Kitchen speaker".into(), kind: crate::cast::Kind::Gcast { ip: "192.168.1.21".parse().unwrap(), port: 8009, model: "Nest Audio".into(), group: false } },
        crate::cast::Device { id: "uuid:3".into(), name: "RX-V685".into(), kind: crate::cast::Kind::Dlna(crate::cast::upnp::Renderer { manufacturer: Some("Yamaha".into()), model: Some("RX-V685".into()), yxc: Some("http://x/".into()), ..Default::default() }) },
    ];
    app.x.cast_open = true;
    h.settle(&mut app, 1.2);
    save(&h, w, hh, &format!("{dir}/14-cast.png"));
    app.x.cast_open = false;

    app.user = Some(crate::model::User { id: "1".into(), email: "akki@example.com".into(), display_name: "Akki".into(), created_at: String::new() });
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
