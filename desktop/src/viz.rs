//! Visualizer: the sound tap, the analyser (same as the phone's Viz.kt) and the
//! "currents" scene (same as the phone's SkSL shader), drawn as braille-style dots.
//!
//! Sources, never song recognition:
//!  - Aura's own output (what the output callback actually played), or
//!  - "PC output": WASAPI loopback of everything the PC plays (Apple Music, Spotify, a browser…).

use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;
use rust_glass::{Color, Corner, Painter, Rect, rect, vec2};
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::palette::{Palette, hsl, rgb_to_hsl};

pub const BANDS: usize = 24;
const N: usize = 2048;
const RING: usize = 1 << 15;

/* ───────────── Tap ───────────── */

struct TapInner {
    ring: Vec<f32>,
    w: usize,
    rate: u32,
    last: Option<Instant>,
    source: u8,
}

/// Recent mono samples, written by the output callback (or the loopback capture).
pub struct Tap(Mutex<TapInner>);

impl Default for Tap {
    fn default() -> Self {
        Self(Mutex::new(TapInner { ring: vec![0.0; RING], w: 0, rate: 48_000, last: None, source: 0 }))
    }
}

impl Tap {
    /// From Aura's output callback (never blocks: skips a write if the UI is reading).
    pub fn push(&self, mono: &[f32], rate: u32) {
        self.write(mono, rate, 1);
    }
    pub fn push_loopback(&self, mono: &[f32], rate: u32) {
        // Aura's own playback wins while it's running.
        if let Some(g) = self.0.try_lock()
            && g.source == 1
            && g.last.is_some_and(|t| t.elapsed().as_millis() < 300)
        {
            return;
        }
        self.write(mono, rate, 2);
    }
    /// The latest `out.len()` samples (oldest first) and their rate, while sound is arriving;
    /// `None` when nothing has played for a moment.
    pub fn latest(&self, out: &mut [f32]) -> Option<u32> {
        let g = self.0.lock();
        if !g.last.is_some_and(|t| t.elapsed().as_millis() < 400) {
            return None;
        }
        let n = out.len().min(RING);
        for (i, o) in out.iter_mut().take(n).enumerate() {
            *o = g.ring[(g.w + RING - n + i) & (RING - 1)];
        }
        Some(g.rate)
    }

    fn write(&self, mono: &[f32], rate: u32, source: u8) {
        if let Some(mut g) = self.0.try_lock() {
            for &v in mono {
                let w = g.w;
                g.ring[w] = v;
                g.w = (w + 1) & (RING - 1);
            }
            g.rate = rate;
            g.last = Some(Instant::now());
            g.source = source;
        }
    }
}

/* ───────────── Analyser ───────────── */

#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    /// 0 none, 1 Aura, 2 PC output.
    pub source: u8,
    pub level: f32,
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    pub kick: f32,
    pub bands: [f32; BANDS],
}

pub struct Analyser {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    buf: Vec<Complex32>,
    out: Frame,
    prev_bass: f32,
    bass_avg: f32,
    last: Option<Instant>,
}

impl Default for Analyser {
    fn default() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let window = (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (N - 1) as f32).cos()).collect();
        Self { fft, window, buf: vec![Complex32::default(); N], out: Frame::default(), prev_bass: 0.0, bass_avg: 0.0, last: None }
    }
}

fn edges(b: usize) -> f64 {
    40.0 * (16000.0f64 / 40.0).powf(b as f64 / BANDS as f64)
}

impl Analyser {
    pub fn frame(&mut self, tap: &Tap) -> Frame {
        let now = Instant::now();
        let dt = self.last.map_or(1.0 / 60.0, |l| (now - l).as_secs_f32().min(0.1));
        self.last = Some(now);
        let mut raw = [0f32; BANDS];
        let mut got = false;
        let mut source = 0u8;
        {
            let g = tap.0.lock();
            if g.last.is_some_and(|t| t.elapsed().as_millis() < 400) {
                got = true;
                source = g.source;
                for i in 0..N {
                    let idx = (g.w + RING - N + i) & (RING - 1);
                    self.buf[i] = Complex32::new(g.ring[idx] * self.window[i], 0.0);
                }
                let rate = g.rate as f64;
                drop(g);
                self.fft.process(&mut self.buf);
                let hz_per_bin = rate / N as f64;
                for (b, out) in raw.iter_mut().enumerate() {
                    let lo = ((edges(b) / hz_per_bin) as usize).max(1);
                    let hi = ((edges(b + 1) / hz_per_bin) as usize).max(lo + 1).min(N / 2);
                    let mut peak = 0f32;
                    for k in lo..hi {
                        peak = peak.max(self.buf[k].norm() * (4.0 / N as f32));
                    }
                    let db = 20.0 * (peak.max(1e-7) as f64).log10() + 3.0 * (1.0 + b as f64).ln();
                    *out = ((db + 70.0) / 60.0).clamp(0.0, 1.0) as f32;
                }
            }
        }
        let up = 1.0 - (-dt / 0.035).exp();
        let down = 1.0 - (-dt / 0.22).exp();
        let f = &mut self.out;
        let mut sum = 0.0;
        for b in 0..BANDS {
            let target = if got { raw[b] } else { 0.0 };
            f.bands[b] += (target - f.bands[b]) * if target > f.bands[b] { up } else { down };
            sum += f.bands[b];
        }
        let avg = |a: &[f32]| a.iter().sum::<f32>() / a.len() as f32;
        let (nb, nm, nh) = if got { (avg(&raw[0..6]), avg(&raw[6..16]), avg(&raw[16..])) } else { (0.0, 0.0, 0.0) };
        f.bass += (nb - f.bass) * if nb > f.bass { up } else { down };
        f.mid += (nm - f.mid) * if nm > f.mid { up } else { down };
        f.high += (nh - f.high) * if nh > f.high { up } else { down };
        f.level += (sum / BANDS as f32 - f.level) * 0.25;
        self.bass_avg += (nb - self.bass_avg) * (1.0 - (-dt / 0.45).exp());
        let flux = nb - self.prev_bass;
        self.prev_bass = nb;
        if got && flux > 0.06 && nb > self.bass_avg * 1.12 + 0.05 {
            f.kick = f.kick.max((0.55 + flux * 2.5).min(1.0));
        }
        f.kick *= (-dt / 0.16).exp();
        f.source = source;
        *f
    }
}

/* ───────────── PC output (WASAPI loopback) ───────────── */

/// Captures what the PC plays. Windows only (cpal opens an output device as a loopback input).
pub struct Loopback {
    _stream: cpal::Stream,
}

impl Loopback {
    pub fn start(tap: Arc<Tap>) -> Result<Self, String> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or("no output device")?;
        let cfg = device.default_output_config().map_err(|e| e.to_string())?;
        let ch = cfg.channels() as usize;
        let rate = cfg.sample_rate().0;
        if cfg.sample_format() != cpal::SampleFormat::F32 {
            return Err(format!("unsupported loopback format {:?}", cfg.sample_format()));
        }
        let mut mono = Vec::with_capacity(4096);
        let stream = device
            .build_input_stream(
                &cfg.into(),
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    mono.clear();
                    for f in data.chunks(ch.max(1)) {
                        mono.push(f.iter().take(2).sum::<f32>() / ch.clamp(1, 2) as f32);
                    }
                    tap.push_loopback(&mono, rate);
                },
                |e| eprintln!("loopback error: {e}"),
                None,
            )
            .map_err(|e| format!("PC output isn't available here: {e}"))?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self { _stream: stream })
    }
}

/* ───────────── Colours (as mobile viz/colors.ts) ───────────── */

#[derive(Clone, Copy, Debug)]
pub struct VizColors {
    pub field: [f32; 3],
    pub deep: [f32; 3],
    pub hot: [f32; 3],
    pub trail: [f32; 3],
}

fn rgb(c: Color) -> [f32; 3] {
    let a = c.to_array();
    [a[0], a[1], a[2]]
}

pub fn viz_colors(p: &Palette) -> VizColors {
    let v = p.vibrant.to_array();
    let d = p.dominant.to_array();
    let (mut h, mut s, _) = rgb_to_hsl(v[0], v[1], v[2]);
    let (dh, ds, _) = rgb_to_hsl(d[0], d[1], d[2]);
    if s < 0.18 {
        if ds >= 0.18 {
            h = dh;
            s = ds;
        } else {
            h = 228.0;
            s = 0.35;
        }
    }
    let field = rgb(hsl(h, s.clamp(0.5, 0.9), 0.68));
    let deep = rgb(hsl(h, s.clamp(0.4, 0.7), 0.09));
    let warm = !(55.0..330.0).contains(&h);
    if warm {
        VizColors { field, deep, hot: rgb(Color::hex(0x3FD7FF)), trail: rgb(Color::hex(0xD8F8FF)) }
    } else {
        VizColors { field, deep, hot: rgb(Color::hex(0xFF4A3A)), trail: rgb(Color::hex(0xFFC94D)) }
    }
}

/* ───────────── Scene ───────────── */

/// GLSL smoothstep (works with edge0 > edge1 too).
fn ss(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn hash(n: f32) -> f32 {
    ((n * 127.1).sin() * 43758.547).rem_euclid(1.0)
}

struct SceneIn<'a> {
    w: f32,
    h: f32,
    t: f32,
    f: &'a Frame,
    spec12: [f32; 12],
    c: &'a VizColors,
    ball: (f32, f32),
}

impl SceneIn<'_> {
    fn spectrum(&self, x: f32) -> f32 {
        let (mut s, mut w) = (0.0, 0.0);
        for i in 0..12 {
            let c = (i as f32 + 0.5) / 12.0;
            let d = (x - c) * 9.0;
            let k = (-d * d).exp();
            s += self.spec12[i] * k;
            w += k;
        }
        s / w.max(0.001)
    }

    /// Colour and brightness at a point (points, window space minus the area's origin).
    fn at(&self, x: f32, y: f32) -> ([f32; 3], f32) {
        let (w, h, t, f, c) = (self.w, self.h, self.t, self.f, self.c);
        let qx = x / w;
        let qy = y / h;
        let br = 0.12 * w.min(h * 0.9) * (1.0 + 0.2 * f.bass + 0.1 * f.kick);
        let (bcx, bcy) = (self.ball.0 * w, self.ball.1 * h);
        let (bdx, bdy) = ((x - bcx) / br, (y - bcy) / br);
        let bdist = (bdx * bdx + bdy * bdy).sqrt();

        let dl0 = (0.52f32 * 0.52 + 1.0).sqrt();
        let dir = (0.52 / dl0, 1.0 / dl0);
        let nrm = (-dir.1, dir.0);
        let (rx, ry) = (x - bcx, y - bcy);
        let along = rx * dir.0 + ry * dir.1;
        let across = rx * nrm.0 + ry * nrm.1;
        let r_ = br * 1.12;
        let d2 = (rx * rx + ry * ry).max(0.01);
        let mut psi = across * (1.0 - r_ * r_ / d2.max(r_ * r_ * 1.02));
        let rd = d2.sqrt() / w;
        psi += f.kick * 7.0 * (rd * 55.0 - t * 9.0).sin() * (-rd * 5.0).exp();
        let depth = 1.7 + (0.85 - 1.7) * qy;
        let spacing = 9.0;
        let li = (psi * depth / spacing + 0.5).floor();
        let h1 = hash(li);
        let mut wig = (1.0 + 7.0 * f.mid) * (along / w * (10.0 + h1 * 8.0) - t * (1.2 + h1 * 1.5) + h1 * std::f32::consts::TAU).sin();
        let behind = ss(0.0, br * 0.8, along) * (-across.abs() / (br * 0.9)).exp();
        wig += behind * (2.0 + 9.0 * f.high) * (along / w * 70.0 - t * 6.0 + li * 1.3).sin();
        let fr = ((psi + wig) * depth / spacing).rem_euclid(1.0);
        let dl = (fr - 0.5).abs();

        let spec = self.spectrum(qx.clamp(0.0, 1.0));
        let width = 0.22 + 0.08 * spec;
        let line = ss(width, width * 0.45, dl);
        let ridge = (1.0 - (dl / width) * (dl / width)).max(0.0).sqrt();

        let near = 0.4 + 0.6 * ss(-0.05, 0.55, qy);
        let light = ss(1.35, 0.0, qx * 0.9 + (1.0 - qy) * 0.45);
        let lift = 0.7 + 0.55 * spec + 0.2 * f.level;
        let mut b = line * (0.35 + 0.65 * ridge) * (0.45 + 0.55 * light) * near * lift;
        let mut col = mix3(c.deep, c.field, (0.35 + light * 0.65).clamp(0.0, 1.0));
        col = mix3(col, [1.0; 3], 0.3 * ridge * ridge * light * light);

        let on_line = ss(spacing * 0.75, spacing * 0.25, (psi + wig * 0.5).abs()) * ss(-0.25, 0.0, -along / br);
        let hot = on_line * ss(-r_ * 0.95, -r_ * 1.25, along);
        let tw = (1.0 + 0.8 * f.high) * spacing;
        let tail = ss(0.0, h * 0.55, along);
        let tr = ss(tw * (1.2 + 2.5 * tail), 0.0, (across + (3.0 + 8.0 * f.high) * (along / w * 30.0 - t * 4.0).sin() * tail).abs())
            * ss(br * 0.6, br * 1.1, along)
            * (1.0 - tail);
        let trail_col = mix3(c.hot, c.trail, ss(0.0, 0.7, tail));
        col = mix3(col, c.hot, hot);
        b = b.max(hot * 0.98);
        col = mix3(col, trail_col, (tr * 1.5).clamp(0.0, 1.0));
        b = b.max(tr * (0.75 + 0.25 * f.high));

        let sdx = (x - bcx - 0.3 * br) / (br * 1.4);
        let sdy = (y - bcy - 0.75 * br) / (br * 0.8);
        b *= 1.0 - 0.75 * (-(sdx * sdx + sdy * sdy) * 1.5).exp();

        if bdist < 1.0 {
            let n = [bdx, bdy, (1.0 - bdist * bdist).max(0.0).sqrt()];
            let sky = ss(0.35, -0.55, n[1]);
            let bands_b = 0.6 + 0.4 * (n[1] * 30.0 + n[0] * 4.0 - t * 0.7).sin();
            let l = {
                let v = [-0.5f32, -0.65, 0.6];
                let m = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                [v[0] / m, v[1] / m, v[2] / m]
            };
            let hl = (n[0] * l[0] + n[1] * l[1] + n[2] * l[2]).max(0.0).powf(28.0);
            let rim = ss(0.8, 1.0, bdist);
            let floor_col = mix3(c.deep, c.field, 0.8);
            let mut bcol = mix3(floor_col, [0.94, 0.93, 1.0], sky).map(|v| v * bands_b);
            bcol = mix3(bcol, c.hot, 0.3 * ss(0.3, 0.95, n[1]) * (1.0 - rim) * (0.5 + 0.5 * f.bass));
            bcol = bcol.map(|v| v + hl);
            let lum = ((0.62 + 0.36 * sky) * bands_b + 1.2 * hl - 0.35 * rim).clamp(0.0, 1.0);
            let edge = ss(1.0, 0.95, bdist);
            col = mix3(col, bcol, edge);
            b += (lum - b) * edge;
        }
        (col, b.clamp(0.0, 1.0))
    }
}

const BAYER: [[f32; 4]; 4] = [[0.0, 8.0, 2.0, 10.0], [12.0, 4.0, 14.0, 6.0], [3.0, 11.0, 1.0, 9.0], [15.0, 7.0, 13.0, 5.0]];

/// Draws the scene into `area` as braille-style dots. `pitch` is the dot spacing in points.
pub fn draw(p: &mut Painter, area: Rect, t: f32, f: &Frame, c: &VizColors, ball: (f32, f32), pitch: f32) {
    p.fill(area, Corner::Radius(0.0), Color::rgb(c.deep[0] * 0.12, c.deep[1] * 0.12, c.deep[2] * 0.12));
    let mut spec12 = [0f32; 12];
    for (i, s) in spec12.iter_mut().enumerate() {
        *s = (f.bands[i * 2] + f.bands[i * 2 + 1]) * 0.5;
    }
    let scene = SceneIn { w: area.width(), h: area.height(), t, f, spec12, c, ball };
    let px = pitch;
    let py = pitch * 1.15;
    let cols = (area.width() / px) as i32;
    let rows = (area.height() / py) as i32;
    for cy in 0..rows {
        for cx in 0..cols {
            let mut x = (cx as f32 + 0.5) * px;
            let mut y = (cy as f32 + 0.5) * py;
            x += if cx % 2 == 0 { px * 0.12 } else { -px * 0.12 };
            y += if cy % 4 < 2 { py * 0.06 } else { -py * 0.06 };
            let (col, a) = scene.at(x, y);
            let th = (BAYER[(cy & 3) as usize][(cx & 3) as usize] + 0.5) / 16.0 * 0.92 + 0.04;
            if a < th {
                continue;
            }
            let r = px * (0.36 + 0.12 * a);
            let k = 0.7 + 0.55 * a;
            let color = Color::rgb((col[0] * k).min(1.0), (col[1] * k).min(1.0), (col[2] * k).min(1.0));
            p.fill(rect(area.min.x + x - r, area.min.y + y - r, r * 2.0, r * 2.0), Corner::Capsule, color);
        }
    }
    let _ = vec2(0.0, 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_settles_to_zero() {
        let tap = Tap::default();
        let mut a = Analyser::default();
        let f = a.frame(&tap);
        assert_eq!(f.source, 0);
        assert!(f.level < 0.01);
    }

    #[test]
    fn a_bass_tone_lights_the_bass_bands() {
        let tap = Tap::default();
        let rate = 48_000u32;
        let tone: Vec<f32> = (0..8192).map(|i| (std::f32::consts::TAU * 80.0 * i as f32 / rate as f32).sin() * 0.5).collect();
        tap.push(&tone, rate);
        let mut a = Analyser::default();
        let mut f = Frame::default();
        for _ in 0..30 {
            f = a.frame(&tap);
        }
        assert_eq!(f.source, 1);
        assert!(f.bass > f.high + 0.2, "bass {} high {}", f.bass, f.high);
    }

    #[test]
    fn warm_cover_gets_ice_blue_line() {
        let p = Palette { dominant: Color::hex(0x3A1208), vibrant: Color::hex(0xFF6A2A), dark: Color::hex(0x120604), light: Color::hex(0xFFE0D0) };
        let c = viz_colors(&p);
        assert!(c.hot[2] > c.hot[0]);
    }

    #[test]
    fn scene_is_bright_on_the_ball_and_bounded() {
        let f = Frame { level: 0.5, bass: 0.5, mid: 0.4, high: 0.3, ..Default::default() };
        let c = viz_colors(&crate::palette::FALLBACK);
        let s = SceneIn { w: 1000.0, h: 700.0, t: 1.0, f: &f, spec12: [0.5; 12], c: &c, ball: (0.6, 0.4) };
        let (_, top_of_ball) = s.at(600.0 - 30.0, 280.0 - 40.0);
        assert!(top_of_ball > 0.4);
        for i in 0..200 {
            let (col, b) = s.at(i as f32 * 5.0, (i * 3) as f32);
            assert!((0.0..=1.0).contains(&b));
            assert!(col.iter().all(|v| v.is_finite()));
        }
    }
}
