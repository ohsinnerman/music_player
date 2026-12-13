//! Your library on this PC: liked songs, playlists, history, music folders — saved as JSON
//! in %APPDATA%\Aura. Plus the folder scanner for songs on this PC.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use lofty::prelude::*;
use serde::{Deserialize, Serialize};

use crate::model::{AlbumRef, Artwork, NamedRef, Track};

pub const AUDIO_EXT: &[&str] = &["flac", "mp3", "m4a", "aac", "alac", "wav", "aif", "aiff", "ogg", "oga", "mp4", "caf"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UserPlaylist {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub tracks: Vec<Track>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Library {
    #[serde(default)]
    pub liked: Vec<Track>,
    #[serde(default)]
    pub playlists: Vec<UserPlaylist>,
    #[serde(default)]
    pub history: Vec<Track>,
    #[serde(default)]
    pub folders: Vec<String>,
    /// Last scan of the folders (so they show at once on start).
    #[serde(default)]
    pub local: Vec<Track>,
    #[serde(skip)]
    liked_ids: HashSet<String>,
    #[serde(skip)]
    dirty: bool,
}

pub fn data_dir() -> PathBuf {
    let d = dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Aura");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl Library {
    pub fn load() -> Self {
        let mut lib: Library = std::fs::read(data_dir().join("library.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        lib.liked_ids = lib.liked.iter().map(|t| t.id.clone()).collect();
        lib
    }

    /// Writes when something changed (called every few seconds and on exit).
    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Ok(b) = serde_json::to_vec(self) {
            let p = data_dir().join("library.json");
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, b).is_ok() {
                let _ = std::fs::rename(tmp, p);
            }
        }
    }

    pub fn is_liked(&self, id: &str) -> bool {
        self.liked_ids.contains(id)
    }

    /// Returns the new state.
    pub fn toggle_like(&mut self, t: &Track) -> bool {
        self.dirty = true;
        if self.liked_ids.remove(&t.id) {
            self.liked.retain(|x| x.id != t.id);
            false
        } else {
            self.liked_ids.insert(t.id.clone());
            self.liked.insert(0, t.clone());
            true
        }
    }

    pub fn played(&mut self, t: &Track) {
        self.history.retain(|x| x.id != t.id);
        self.history.insert(0, t.clone());
        self.history.truncate(200);
        self.dirty = true;
    }

    pub fn new_playlist(&mut self, title: &str) -> usize {
        let id = format!("pl-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
        self.playlists.push(UserPlaylist { id, title: title.to_owned(), tracks: vec![] });
        self.dirty = true;
        self.playlists.len() - 1
    }

    pub fn add_to_playlist(&mut self, i: usize, t: &Track) -> bool {
        let Some(p) = self.playlists.get_mut(i) else { return false };
        if p.tracks.iter().any(|x| x.id == t.id) {
            return false;
        }
        p.tracks.push(t.clone());
        self.dirty = true;
        true
    }

    pub fn remove_from_playlist(&mut self, i: usize, id: &str) {
        if let Some(p) = self.playlists.get_mut(i) {
            p.tracks.retain(|x| x.id != id);
            self.dirty = true;
        }
    }

    pub fn delete_playlist(&mut self, i: usize) {
        if i < self.playlists.len() {
            self.playlists.remove(i);
            self.dirty = true;
        }
    }

    pub fn add_folder(&mut self, f: &Path) -> bool {
        let s = f.to_string_lossy().to_string();
        if self.folders.contains(&s) {
            return false;
        }
        self.folders.push(s);
        self.dirty = true;
        true
    }

    pub fn remove_folder(&mut self, i: usize) {
        if i < self.folders.len() {
            let gone = self.folders.remove(i);
            self.local.retain(|t| t.local_path.as_deref().is_some_and(|p| !p.starts_with(&gone)));
            self.dirty = true;
        }
    }

    pub fn set_local(&mut self, tracks: Vec<Track>) {
        self.local = tracks;
        self.dirty = true;
    }
}

fn local_id(path: &Path) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    format!("local:{:016x}", h.finish())
}

/// Walks the folders and reads tags. Returns songs and folders that couldn't be read.
pub fn scan(folders: &[String]) -> (Vec<Track>, Vec<String>) {
    let mut out = Vec::new();
    let mut missing = Vec::new();
    for f in folders {
        if !Path::new(f).is_dir() {
            missing.push(f.clone());
            continue;
        }
        for e in walkdir::WalkDir::new(f).follow_links(true).into_iter().filter_map(Result::ok) {
            let p = e.path();
            let ok = p.is_file() && p.extension().and_then(|x| x.to_str()).is_some_and(|x| AUDIO_EXT.contains(&x.to_ascii_lowercase().as_str()));
            if ok && let Some(t) = read_file(p) {
                out.push(t);
            }
        }
    }
    out.sort_by(|a, b| {
        let ka = (a.artist_names().to_lowercase(), a.album.as_ref().map(|x| x.title.to_lowercase()), a.title.to_lowercase());
        let kb = (b.artist_names().to_lowercase(), b.album.as_ref().map(|x| x.title.to_lowercase()), b.title.to_lowercase());
        ka.cmp(&kb)
    });
    (out, missing)
}

/// One file → a Track (tags, or the file name when there are none).
pub fn read_file(p: &Path) -> Option<Track> {
    let stem = p.file_stem()?.to_string_lossy().to_string();
    let (mut title, mut artist, mut album) = (None, None, None);
    let mut duration_ms = 0u64;
    let mut format = p.extension().map(|e| e.to_string_lossy().to_uppercase());
    if let Ok(tf) = lofty::read_from_path(p) {
        let props = tf.properties();
        duration_ms = props.duration().as_millis() as u64;
        let rate = props.sample_rate();
        let bits = props.bit_depth();
        let codec = format.clone().unwrap_or_default();
        format = Some(match (bits, rate) {
            (Some(b), Some(r)) => format!("{codec} {b}/{}", khz(r)),
            (None, Some(r)) => format!("{codec} {}", khz(r)),
            _ => codec,
        });
        if let Some(tag) = tf.primary_tag().or_else(|| tf.first_tag()) {
            title = tag.title().map(|s| s.to_string()).filter(|s| !s.trim().is_empty());
            artist = tag.artist().map(|s| s.to_string()).filter(|s| !s.trim().is_empty());
            album = tag.album().map(|s| s.to_string()).filter(|s| !s.trim().is_empty());
        }
    }
    // "Artist - Title" file names when there are no tags.
    if title.is_none() {
        if let Some((a, t)) = stem.split_once(" - ") {
            artist = artist.or(Some(a.trim().to_owned()));
            title = Some(t.trim().to_owned());
        } else {
            title = Some(stem.clone());
        }
    }
    let path = p.to_string_lossy().to_string();
    let artist_name = artist.unwrap_or_default();
    Some(Track {
        id: local_id(p),
        title: title.unwrap_or(stem),
        artists: if artist_name.is_empty() { vec![] } else { vec![NamedRef { id: String::new(), name: artist_name }] },
        album: album.map(|a| AlbumRef { id: String::new(), title: a }),
        duration_ms,
        artwork: Artwork::default(),
        explicit: false,
        stream_kind: "full".into(),
        provider: "local".into(),
        genre: None,
        local_path: Some(path),
        format,
    })
}

fn khz(r: u32) -> String {
    if r % 1000 == 0 { format!("{}", r / 1000) } else { format!("{:.1}", r as f32 / 1000.0) }
}

/// The cover inside a file's tags, or cover.jpg / folder.jpg next to it.
pub fn embedded_cover(p: &Path) -> Option<Vec<u8>> {
    if let Ok(tf) = lofty::read_from_path(p) {
        for tag in tf.tags() {
            if let Some(pic) = tag.pictures().first() {
                return Some(pic.data().to_vec());
            }
        }
    }
    let dir = p.parent()?;
    for name in ["cover.jpg", "cover.png", "folder.jpg", "front.jpg", "Cover.jpg", "Folder.jpg", "AlbumArt.jpg"] {
        if let Ok(b) = std::fs::read(dir.join(name)) {
            return Some(b);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn likes_toggle_and_persist_shape() {
        let mut lib = Library::default();
        let t = Track { id: "audius:1".into(), title: "A".into(), ..Default::default() };
        assert!(lib.toggle_like(&t));
        assert!(lib.is_liked("audius:1"));
        assert!(!lib.toggle_like(&t));
        assert!(lib.liked.is_empty());
        let json = serde_json::to_string(&lib).unwrap();
        let back: Library = serde_json::from_str(&json).unwrap();
        assert!(back.liked.is_empty());
    }

    #[test]
    fn untagged_file_name_gives_artist_and_title() {
        let dir = std::env::temp_dir().join("aura-test-scan");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("Linkin Park - Numb.mp3");
        std::fs::write(&p, b"not really audio").unwrap();
        let t = read_file(&p).unwrap();
        assert_eq!(t.title, "Numb");
        assert_eq!(t.artist_names(), "Linkin Park");
        assert!(t.is_local());
    }

    #[test]
    fn history_dedupes_and_caps() {
        let mut lib = Library::default();
        for i in 0..250 {
            lib.played(&Track { id: format!("x:{i}"), title: "t".into(), ..Default::default() });
        }
        lib.played(&Track { id: "x:10".into(), title: "t".into(), ..Default::default() });
        assert_eq!(lib.history.len(), 200);
        assert_eq!(lib.history[0].id, "x:10");
    }
}
