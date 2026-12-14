//! What Aura knows about songs on this PC beyond their tags: identities found by the server
//! (tags/file name → LRCLIB, Groq AI when that fails, Whisper on a short clip as a last resort),
//! and their lyrics, cached on disk so each song is looked up once.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

use crate::api::Hints;
use crate::library::data_dir;
use crate::model::{Ident, Lyrics, Track};

/// Don't ask the server again about a song with no lyrics for three days.
pub const RETRY_SECS: u64 = 3 * 24 * 3600;

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[derive(Default)]
pub struct Store {
    pub map: HashMap<String, Ident>,
    dirty: bool,
}

impl Store {
    pub fn load() -> Self {
        let map = std::fs::read(data_dir().join("identities.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Store { map, dirty: false }
    }
    pub fn set(&mut self, id: &str, i: Ident) {
        self.map.insert(id.to_owned(), i);
        self.dirty = true;
    }
    pub fn forget(&mut self, id: &str) {
        self.map.remove(id);
        self.dirty = true;
    }
    pub fn save_if_dirty(&mut self) {
        if self.dirty {
            self.dirty = false;
            let _ = std::fs::write(data_dir().join("identities.json"), serde_json::to_vec(&self.map).unwrap_or_default());
        }
    }
}

fn lyrics_file(id: &str) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    data_dir().join("lyrics").join(format!("{:016x}.json", h.finish()))
}

pub fn cached_lyrics(id: &str) -> Option<Lyrics> {
    serde_json::from_slice(&std::fs::read(lyrics_file(id)).ok()?).ok()
}

pub fn cache_lyrics(id: &str, l: &Lyrics) {
    let p = lyrics_file(id);
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")));
    let _ = std::fs::write(p, serde_json::to_vec(l).unwrap_or_default());
}

pub fn forget_lyrics(id: &str) {
    let _ = std::fs::remove_file(lyrics_file(id));
}

/// What the file itself says (never the guesses made from its name).
pub fn hints(t: &Track) -> Hints {
    let f = t.file.as_deref();
    let title_ok = f.is_none_or(|f| !f.title_from_name);
    let artist_ok = f.is_none_or(|f| !f.artist_from_name);
    Hints {
        title: title_ok.then(|| t.title.clone()).filter(|s| !s.is_empty()),
        artist: if artist_ok { t.artists.first().map(|a| a.name.clone()).filter(|s| !s.is_empty()) } else { None },
        album: t.album.as_ref().map(|a| a.title.clone()).filter(|s| !s.is_empty()),
        duration: (t.duration_ms >= 1000).then_some(t.duration_ms / 1000),
        filename: f.map(|f| f.file_name.clone()).filter(|s| !s.is_empty()),
    }
}

/// About 20 seconds from 30% into the song, mono 16 kHz 16-bit WAV (~640 KB) — enough for
/// Whisper to hear the words, well under the server's 4 MB limit.
pub fn make_clip(path: &Path) -> Result<Vec<u8>, String> {
    const SECONDS: f64 = 20.0;
    const RATE: u32 = 16_000;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions { enable_gapless: false, ..Default::default() }, &MetadataOptions::default())
        .map_err(|e| format!("Can't read this file: {e}"))?;
    let mut fmt = probed.format;
    let track = fmt.default_track().ok_or("No audio in this file")?.clone();
    let rate = track.codec_params.sample_rate.ok_or("Unknown sample rate")?;
    let total = track.codec_params.n_frames.map(|n| n as f64 / rate as f64).unwrap_or(0.0);
    let mut dec = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).map_err(|e| e.to_string())?;
    if total > SECONDS + 5.0 {
        let at = ((total - SECONDS) * 0.3).max(0.0);
        let _ = fmt.seek(SeekMode::Coarse, SeekTo::Time { time: Time::from(at), track_id: Some(track.id) });
    }
    let want = (SECONDS * rate as f64) as usize;
    let mut mono: Vec<f32> = Vec::with_capacity(want);
    while mono.len() < want {
        let packet = match fmt.next_packet() {
            Ok(p) => p,
            Err(_) => break,
        };
        if packet.track_id() != track.id {
            continue;
        }
        let Ok(buf) = dec.decode(&packet) else { continue };
        let spec = *buf.spec();
        let ch = spec.channels.count().max(1);
        let mut sb = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
        sb.copy_interleaved_ref(buf);
        for f in sb.samples().chunks(ch) {
            mono.push(f.iter().sum::<f32>() / ch as f32);
        }
    }
    if mono.len() < rate as usize * 3 {
        return Err("The song is too short to listen to".into());
    }
    let out = resample_linear(&mono, rate, RATE);
    Ok(wav16(&out, RATE))
}

/// Box-filtered linear resampling (fine for speech recognition).
fn resample_linear(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return x.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let n = (x.len() as f64 / ratio) as usize;
    let w = ratio.ceil().max(1.0) as usize;
    (0..n)
        .map(|i| {
            let c = (i as f64 * ratio) as usize;
            let a = c.saturating_sub(w / 2);
            let b = (c + w / 2 + 1).min(x.len());
            x[a..b].iter().sum::<f32>() / (b - a).max(1) as f32
        })
        .collect()
}

fn wav16(x: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (x.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data_len as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    // Normalise gently so quiet masters still reach Whisper clearly.
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-4);
    let g = (0.9 / peak).min(4.0);
    for v in x {
        w.extend_from_slice(&(((v * g).clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FileInfo, NamedRef};

    #[test]
    fn hints_skip_file_name_guesses() {
        let t = Track {
            id: "local:1".into(),
            title: "Numb".into(),
            artists: vec![NamedRef { id: String::new(), name: "Linkin Park".into() }],
            duration_ms: 185_000,
            local_path: Some("x.mp3".into()),
            file: Some(Box::new(FileInfo { title_from_name: true, artist_from_name: true, file_name: "Linkin Park - Numb.mp3".into(), ..Default::default() })),
            ..Default::default()
        };
        let h = hints(&t);
        assert!(h.title.is_none() && h.artist.is_none());
        assert_eq!(h.filename.as_deref(), Some("Linkin Park - Numb.mp3"));
        assert_eq!(h.duration, Some(185));
    }

    #[test]
    fn wav_header_and_length() {
        let w = wav16(&vec![0.5; 16_000], 16_000);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + 32_000);
        assert_eq!(resample_linear(&vec![1.0; 48_000], 48_000, 16_000).len(), 16_000);
    }

    #[test]
    #[ignore = "needs /tmp/flac test files"]
    fn clip_from_flac() {
        let c = make_clip(Path::new("/tmp/flac/b_24_96.flac")).unwrap();
        assert!(c.len() > 600_000 && c.len() < 700_000, "{}", c.len());
    }
}
