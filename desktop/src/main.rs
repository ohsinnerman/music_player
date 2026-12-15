#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Aura for Windows — the same Aura backend, a native Rust player with Liquid Glass UI.

mod api;
mod app;
mod art;
mod audio;
mod jobs;
mod library;
mod log;
mod lrc;
mod account;
mod ident;
mod dsp;
mod cast;
mod media_keys;
mod model;
mod pages;
mod palette;
mod settings;
mod ui;
mod viz;
mod viz2;
mod ascii;

use rust_glass::{Options, WindowIcon};

fn icon() -> Option<WindowIcon> {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png")).ok()?.resize_exact(64, 64, image::imageops::FilterType::Triangle).to_rgba8();
    Some(WindowIcon { width: 64, height: 64, rgba: img.into_raw() })
}

fn main() {
    #[cfg(feature = "shot")]
    if let Some(dir) = std::env::args().nth(1) {
        app::demo::shots(&dir);
        return;
    }
    log::line(format!("Aura {} starting", app::LABEL));
    let settings = settings::Settings::load();
    let (w, h) = settings.window;
    let opts = Options {
        title: "Aura".into(),
        size: (w.max(960.0), h.max(640.0)),
        min_size: (960.0, 640.0),
        icon: icon(),
        title_bar_follows_theme: true,
        ..Options::default()
    };
    if let Err(e) = rust_glass::run(opts, app::AuraApp::new(settings)) {
        log::line(format!("couldn't start: {e}"));
        #[cfg(windows)]
        {
            let _ = rfd::MessageDialog::new().set_title("Aura").set_description(format!("Aura couldn't start:\n{e}")).set_level(rfd::MessageLevel::Error).show();
        }
        std::process::exit(1);
    }
}
