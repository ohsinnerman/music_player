//! Artwork: download (or read from a local file's tags), disk cache, decode, palette, upload.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use rust_glass::{Context, ImageId};
use ureq::Agent;

use crate::jobs::{Jobs, Msg};
use crate::palette::{self, Palette};

/// A decoded cover, ready to upload.
pub struct Decoded {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub palette: Palette,
}

enum Slot {
    Loading,
    Ready { id: ImageId, palette: Palette, used: u64 },
    Failed,
}

pub struct ArtCache {
    slots: HashMap<String, Slot>,
    agent: Agent,
    dir: Option<PathBuf>,
    frame: u64,
}

/// Biggest edge kept in memory: covers are shown up to ~420 pt, the background a little blurred.
const MAX_EDGE: u32 = 720;
const KEEP: usize = 260;

impl ArtCache {
    pub fn new() -> Self {
        let dir = dirs::cache_dir().map(|d| d.join("Aura").join("art"));
        if let Some(d) = &dir {
            let _ = std::fs::create_dir_all(d);
        }
        Self { slots: HashMap::new(), agent: crate::api::agent(Some(std::time::Duration::from_secs(30))), dir, frame: 0 }
    }

    /// The image for `key` (URL, or `file-art:<path>`), starting the load if needed.
    pub fn get(&mut self, jobs: &Jobs, key: &str) -> Option<ImageId> {
        self.get_with_palette(jobs, key).map(|(id, _)| id)
    }

    pub fn get_with_palette(&mut self, jobs: &Jobs, key: &str) -> Option<(ImageId, Palette)> {
        let frame = self.frame;
        match self.slots.get_mut(key) {
            Some(Slot::Ready { id, palette, used }) => {
                *used = frame;
                Some((*id, *palette))
            }
            Some(_) => None,
            None => {
                self.slots.insert(key.to_owned(), Slot::Loading);
                let key = key.to_owned();
                let agent = self.agent.clone();
                let dir = self.dir.clone();
                jobs.spawn_image(move || {
                    let img = load(&agent, dir.as_deref(), &key);
                    Some(Msg::Image { key, img })
                });
                None
            }
        }
    }

    pub fn palette(&self, key: &str) -> Option<Palette> {
        match self.slots.get(key) {
            Some(Slot::Ready { palette, .. }) => Some(*palette),
            _ => None,
        }
    }

    /// A finished load from a worker.
    pub fn arrived(&mut self, ctx: &mut Context, key: String, img: Option<Decoded>) {
        let slot = match img {
            Some(d) => Slot::Ready { id: ctx.add_image(d.w, d.h, d.rgba), palette: d.palette, used: self.frame },
            None => Slot::Failed,
        };
        self.slots.insert(key, slot);
    }

    /// Once per frame: frees covers nobody has drawn for a while when there are too many.
    pub fn tick(&mut self, ctx: &mut Context) {
        self.frame += 1;
        if self.frame % 120 != 0 || self.slots.len() <= KEEP {
            return;
        }
        let mut ready: Vec<(u64, String)> =
            self.slots.iter().filter_map(|(k, s)| if let Slot::Ready { used, .. } = s { Some((*used, k.clone())) } else { None }).collect();
        ready.sort();
        let excess = self.slots.len().saturating_sub(KEEP);
        for (used, k) in ready.into_iter().take(excess) {
            if self.frame - used < 600 {
                break;
            }
            if let Some(Slot::Ready { id, .. }) = self.slots.remove(&k) {
                ctx.remove_image(id);
            }
        }
    }
}

fn cache_name(key: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    format!("{:016x}.img", h.finish())
}

fn load(agent: &Agent, dir: Option<&std::path::Path>, key: &str) -> Option<Decoded> {
    let bytes = if let Some(rest) = key.strip_prefix("file-art:") {
        // "file-art:<path>" or "file-art:<path>\n<web cover url>".
        let (path, web) = match rest.split_once('\n') {
            Some((p, u)) => (p, Some(u)),
            None => (rest, None),
        };
        match crate::library::embedded_cover(std::path::Path::new(path)) {
            Some(b) => b,
            None => fetch(agent, dir, web?)?,
        }
    } else {
        fetch(agent, dir, key)?
    };
    let d = decode(&bytes);
    if d.is_none() {
        note_failure(key, "not an image this app can read");
    }
    d
}

/// A URL, from the disk cache or the network.
fn fetch(agent: &Agent, dir: Option<&std::path::Path>, url: &str) -> Option<Vec<u8>> {
    let cached = dir.map(|d| d.join(cache_name(url)));
    if let Some(b) = cached.as_ref().and_then(|p| std::fs::read(p).ok()) {
        return Some(b);
    }
    match crate::api::download(agent, url) {
        Ok(b) => {
            if let Some(p) = cached {
                let _ = std::fs::write(p, &b);
            }
            Some(b)
        }
        Err(e) => {
            note_failure(url, &e);
            None
        }
    }
}

/// Logs the first few covers that couldn't be loaded (enough to diagnose, never a flood).
fn note_failure(key: &str, why: &str) {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 25 {
        let short: String = key.chars().take(140).collect();
        crate::log::line(format!("cover failed: {short} — {why}"));
    }
}

pub fn decode(bytes: &[u8]) -> Option<Decoded> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width().max(img.height()) > MAX_EDGE { img.thumbnail(MAX_EDGE, MAX_EDGE) } else { img };
    let rgba = img.to_rgba8();
    let thumb = image::imageops::thumbnail(&rgba, 48, 48);
    let palette = palette::compute(thumb.as_raw());
    Some(Decoded { w: rgba.width(), h: rgba.height(), rgba: rgba.into_raw(), palette })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_cover_for_a_file_without_one() {
        let dir = std::env::temp_dir().join("aura-art-test");
        let _ = std::fs::create_dir_all(&dir);
        let song = dir.join("no-cover.mp3");
        std::fs::write(&song, b"not audio").unwrap();
        // A red 8x8 PNG "on the web".
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([220, 30, 30, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let server = crate::cast::server::MediaServer::start().unwrap();
        let url = server.serve_bytes(png, "image/png", "png", "127.0.0.1");
        let t = crate::model::Track { id: "local:x".into(), title: "x".into(), local_path: Some(song.to_string_lossy().into()), artwork: crate::model::Artwork { small: Some(url.clone()), medium: Some(url.clone()), large: Some(url) }, ..Default::default() };
        let key = t.art_key(1).unwrap();
        assert!(key.starts_with("file-art:") && key.contains('\n'));
        let agent = crate::api::agent(Some(std::time::Duration::from_secs(5)));
        let d = load(&agent, None, &key).expect("web cover");
        assert_eq!((d.w, d.h), (8, 8));
        // No web cover and none in the file: nothing (placeholder).
        let bare = crate::model::Track { artwork: Default::default(), ..t };
        assert!(load(&agent, None, &bare.art_key(1).unwrap()).is_none());
    }
}
