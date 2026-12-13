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
    let bytes = if let Some(path) = key.strip_prefix("file-art:") {
        crate::library::embedded_cover(std::path::Path::new(path))?
    } else {
        let cached = dir.map(|d| d.join(cache_name(key)));
        match cached.as_ref().and_then(|p| std::fs::read(p).ok()) {
            Some(b) => b,
            None => {
                let b = crate::api::download(agent, key).ok()?;
                if let Some(p) = cached {
                    let _ = std::fs::write(p, &b);
                }
                b
            }
        }
    };
    decode(&bytes)
}

pub fn decode(bytes: &[u8]) -> Option<Decoded> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width().max(img.height()) > MAX_EDGE { img.thumbnail(MAX_EDGE, MAX_EDGE) } else { img };
    let rgba = img.to_rgba8();
    let thumb = image::imageops::thumbnail(&rgba, 48, 48);
    let palette = palette::compute(thumb.as_raw());
    Some(Decoded { w: rgba.width(), h: rgba.height(), rgba: rgba.into_raw(), palette })
}
