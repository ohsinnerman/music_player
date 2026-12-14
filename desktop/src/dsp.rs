//! Equalizer and loudness maths — the same RBJ cookbook biquads as the phone (eq.ts / Dsp.kt),
//! so a curve sounds the same on both.

use crate::model::{EqFilter, HeadphoneProfile};
use crate::settings::Sound;

/// 10-band graphic EQ centre frequencies.
pub const BANDS: [f64; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
pub const BAND_LABELS: [&str; 10] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
pub const BAND_RANGE: f32 = 12.0;
const BAND_Q: f64 = 1.41;

pub const PRESETS: [(&str, &str, [f32; 10]); 10] = [
    ("flat", "Flat", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("bass", "Bass boost", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("less-bass", "Less bass", [-5.0, -4.0, -3.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("treble", "Treble boost", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 4.0, 5.0]),
    ("vocal", "Vocal", [-2.0, -2.0, -1.0, 0.0, 2.0, 3.0, 3.0, 2.0, 0.0, -1.0]),
    ("loudness", "Loudness", [5.0, 4.0, 2.0, 0.0, -1.0, -1.0, 0.0, 1.0, 3.0, 4.0]),
    ("acoustic", "Acoustic", [3.0, 3.0, 2.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 1.0]),
    ("electronic", "Electronic", [4.0, 4.0, 1.0, 0.0, -2.0, 1.0, 0.0, 1.0, 3.0, 4.0]),
    ("classical", "Classical", [3.0, 2.0, 1.0, 0.0, 0.0, 0.0, -1.0, -1.0, 1.0, 2.0]),
    ("spoken", "Podcast", [-4.0, -3.0, -1.0, 1.0, 3.0, 4.0, 3.0, 1.0, -1.0, -3.0]),
];

pub fn bands_to_filters(bands: &[f32; 10]) -> Vec<EqFilter> {
    BANDS
        .iter()
        .zip(bands)
        .filter(|(_, g)| g.abs() >= 0.05)
        .map(|(fc, g)| EqFilter { kind: "PK".into(), fc: *fc, gain_db: *g as f64, q: BAND_Q })
        .collect()
}

/// Headphone correction first, then the graphic bands.
pub fn chain(bands: &[f32; 10], headphone: Option<&HeadphoneProfile>) -> Vec<EqFilter> {
    let mut v: Vec<EqFilter> = headphone.map(|h| h.filters.clone()).unwrap_or_default();
    v.extend(bands_to_filters(bands));
    v
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Coeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

pub fn design(f: &EqFilter, rate: f64) -> Option<Coeffs> {
    if f.gain_db.abs() < 0.01 || f.fc <= 0.0 || f.fc >= rate / 2.0 || f.q <= 0.0 {
        return None;
    }
    let a = 10f64.powf(f.gain_db / 40.0);
    let w = 2.0 * std::f64::consts::PI * f.fc / rate;
    let cw = w.cos();
    let alpha = w.sin() / (2.0 * f.q);
    let (b0, b1, b2, a0, a1, a2);
    if f.kind == "LSC" || f.kind == "HSC" {
        let s = 2.0 * a.sqrt() * alpha;
        let sign = if f.kind == "LSC" { 1.0 } else { -1.0 };
        b0 = a * (a + 1.0 - sign * (a - 1.0) * cw + s);
        b1 = sign * 2.0 * a * (a - 1.0 - sign * (a + 1.0) * cw);
        b2 = a * (a + 1.0 - sign * (a - 1.0) * cw - s);
        a0 = a + 1.0 + sign * (a - 1.0) * cw + s;
        a1 = -sign * 2.0 * (a - 1.0 + sign * (a + 1.0) * cw);
        a2 = a + 1.0 + sign * (a - 1.0) * cw - s;
    } else {
        b0 = 1.0 + alpha * a;
        b1 = -2.0 * cw;
        b2 = 1.0 - alpha * a;
        a0 = 1.0 + alpha / a;
        a1 = -2.0 * cw;
        a2 = 1.0 - alpha / a;
    }
    Some(Coeffs { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 })
}

/// Combined magnitude (dB) of a chain at `f` Hz.
pub fn response_db(filters: &[EqFilter], f: f64, rate: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * f / rate;
    let (c1, s1, c2, s2) = (w.cos(), -w.sin(), (2.0 * w).cos(), -(2.0 * w).sin());
    filters
        .iter()
        .filter_map(|x| design(x, rate))
        .map(|q| {
            let nr = q.b0 + q.b1 * c1 + q.b2 * c2;
            let ni = q.b1 * s1 + q.b2 * s2;
            let dr = 1.0 + q.a1 * c1 + q.a2 * c2;
            let di = q.a1 * s1 + q.a2 * s2;
            10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()
        })
        .sum()
}

/// Log-spaced 20 Hz – 20 kHz.
pub fn freqs(n: usize) -> impl Iterator<Item = f64> {
    (0..n).map(move |i| 20.0 * 1000f64.powf(i as f64 / (n - 1) as f64))
}

/// Negative preamp that keeps the loudest boost at 0 dBFS.
pub fn auto_preamp(filters: &[EqFilter]) -> f64 {
    let peak = freqs(160).map(|f| response_db(filters, f, 48_000.0)).fold(0.0f64, f64::max);
    -(peak * 10.0).round() / 10.0
}

/// What the output stage needs, computed from the settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub filters: Vec<EqFilter>,
    pub eq_preamp_db: f64,
    pub enabled: bool,
}

pub fn config(s: &Sound) -> Config {
    let filters = chain(&s.bands, s.headphone.as_ref());
    let enabled = s.eq_enabled && !filters.is_empty();
    // Like the phone: the preamp is whatever keeps the combined curve's loudest point at 0 dBFS
    // (it already accounts for the headphone filters, so AutoEq's own preamp isn't added).
    Config { eq_preamp_db: auto_preamp(&filters).min(0.0), filters, enabled }
}

/// ReplayGain for one song, in dB (mode "off" | "track" | "album").
pub fn replay_gain_db(s: &Sound, rg: Option<&crate::model::FileInfo>) -> f64 {
    if s.replay_gain == "off" {
        return 0.0;
    }
    let album = s.replay_gain == "album" && rg.and_then(|f| f.rg_album).is_some();
    let gain = rg.and_then(|f| if album { f.rg_album } else { f.rg_track });
    let Some(g) = gain else { return s.no_tag_db as f64 };
    let mut db = g as f64 + s.preamp_db as f64;
    let peak = rg.and_then(|f| if album { f.rg_album_peak.or(f.rg_track_peak) } else { f.rg_track_peak });
    if s.prevent_clip
        && let Some(p) = peak.filter(|p| *p > 0.0)
    {
        db = db.min(-20.0 * (p as f64).log10());
    }
    db
}

/// The running filter chain (stereo), owned by the output callback.
pub struct Chain {
    rate: f64,
    cfg: Config,
    coeffs: Vec<Coeffs>,
    /// Per filter, per channel: (x1, x2, y1, y2).
    state: Vec<[[f64; 4]; 2]>,
    pre: f32,
}

impl Chain {
    pub fn new() -> Self {
        Chain { rate: 0.0, cfg: Config::default(), coeffs: vec![], state: vec![], pre: 1.0 }
    }

    /// Rebuilds coefficients when settings or the rate change; keeps filter memory (click-free).
    pub fn update(&mut self, cfg: &Config, rate: f64) {
        if *cfg == self.cfg && rate == self.rate {
            return;
        }
        self.cfg = cfg.clone();
        self.rate = rate;
        self.coeffs = if cfg.enabled { cfg.filters.iter().filter_map(|f| design(f, rate)).collect() } else { vec![] };
        self.state.resize(self.coeffs.len(), [[0.0; 4]; 2]);
        self.pre = if cfg.enabled { 10f64.powf(cfg.eq_preamp_db / 20.0) as f32 } else { 1.0 };
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        if self.coeffs.is_empty() {
            return (l, r);
        }
        let mut s = [(l * self.pre) as f64, (r * self.pre) as f64];
        for (c, st) in self.coeffs.iter().zip(self.state.iter_mut()) {
            for ch in 0..2 {
                let x = s[ch];
                let m = &mut st[ch];
                let y = c.b0 * x + c.b1 * m[0] + c.b2 * m[1] - c.a1 * m[2] - c.a2 * m[3];
                m[1] = m[0];
                m[0] = x;
                m[3] = m[2];
                m[2] = if y.abs() < 1e-25 { 0.0 } else { y };
                s[ch] = y;
            }
        }
        (s[0] as f32, s[1] as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaking_band_hits_its_gain() {
        let f = vec![EqFilter { kind: "PK".into(), fc: 1000.0, gain_db: 6.0, q: 1.41 }];
        assert!((response_db(&f, 1000.0, 48_000.0) - 6.0).abs() < 0.05);
        assert!(response_db(&f, 50.0, 48_000.0).abs() < 0.3);
        assert!((auto_preamp(&f) + 6.0).abs() < 0.1);
    }

    #[test]
    fn chain_boosts_a_sine() {
        let mut c = Chain::new();
        let cfg = Config { filters: vec![EqFilter { kind: "PK".into(), fc: 1000.0, gain_db: 6.0, q: 1.41 }], eq_preamp_db: 0.0, enabled: true };
        c.update(&cfg, 48_000.0);
        let mut peak = 0.0f32;
        for i in 0..48_000 {
            let x = (i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / 48_000.0).sin() * 0.25;
            let (y, _) = c.process(x, x);
            if i > 4000 {
                peak = peak.max(y.abs());
            }
        }
        assert!((peak / 0.25 - 2.0).abs() < 0.05, "{peak}");
    }

    #[test]
    fn replay_gain_rules() {
        let mut s = Sound { replay_gain: "track".into(), ..Default::default() };
        let f = crate::model::FileInfo { rg_track: Some(-8.0), rg_track_peak: Some(1.2), rg_album: Some(-6.0), ..Default::default() };
        assert_eq!(replay_gain_db(&s, Some(&f)), -8.0);
        s.preamp_db = 10.0;
        // +2 dB would clip a 1.2 peak: held at -1.58 dB.
        assert!((replay_gain_db(&s, Some(&f)) + 1.58).abs() < 0.01);
        s.replay_gain = "album".into();
        s.preamp_db = 0.0;
        assert_eq!(replay_gain_db(&s, Some(&f)), -6.0);
        assert_eq!(replay_gain_db(&s, None), 0.0);
    }
}
