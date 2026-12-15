//! App settings, saved as JSON in %APPDATA%\Aura\settings.json.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub server: String,
    /// 0–1, applied on a perceptual curve.
    pub volume: f32,
    /// How tinted the glass is: 0 clear … 1 frosted.
    pub glass_tint: f32,
    /// Cover behind everything (else a calm gradient from its colours).
    pub art_wallpaper: bool,
    pub reduce_motion: bool,
    /// Last window size in points.
    pub window: (f32, f32),
    /// Let the server listen to a 20 s clip (Whisper, on your server's Groq key) when a song on
    /// this PC can't be identified from its tags and name.
    pub ai_listen: bool,
    pub sound: Sound,
    /// Google Cast app id of Aura's TV screen (empty = the standard receiver).
    pub tv_app_id: String,
    pub recent_searches: Vec<String>,
    /// Visualizer scene: 0 Currents, 1 Drift, 2 Halo, 3 Element.
    pub viz_style: usize,
    /// The image the Element visualizer draws (None = the stand-in shape).
    pub viz_element: Option<String>,
}

/// Equalizer and loudness, applied live in the output stage.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Sound {
    /// "off" | "track" | "album"
    pub replay_gain: String,
    /// Added to the ReplayGain value (dB).
    pub preamp_db: f32,
    /// Used when ReplayGain is on but the song has no tags (dB).
    pub no_tag_db: f32,
    pub prevent_clip: bool,
    pub eq_enabled: bool,
    pub bands: [f32; 10],
    pub preset: Option<String>,
    pub headphone: Option<crate::model::HeadphoneProfile>,
}

impl Default for Sound {
    fn default() -> Self {
        Self { replay_gain: "off".into(), preamp_db: 0.0, no_tag_db: 0.0, prevent_clip: true, eq_enabled: false, bands: [0.0; 10], preset: Some("flat".into()), headphone: None }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server: crate::api::DEFAULT_SERVER.into(),
            volume: 0.8,
            glass_tint: 0.3,
            art_wallpaper: true,
            reduce_motion: false,
            window: (1320.0, 860.0),
            ai_listen: true,
            sound: Sound::default(),
            tv_app_id: String::new(),
            recent_searches: Vec::new(),
            viz_style: 0,
            viz_element: None,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read(crate::library::data_dir().join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(crate::library::data_dir().join("settings.json"), b);
        }
    }
}
