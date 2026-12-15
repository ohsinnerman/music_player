//! "Element": the ATHS visualizer — an exact port of `design.py`, `flow.py` and `design.toml`
//! following `PORTING.md` (section numbers below refer to it).
//!
//! A fixed 16:9 frame covered by a 213 × 60 grid of 1:2 character cells, white paper, no colour.
//! Layer 1 is the image, reproduced by tone matching: every cell picks a glyph whose measured ink
//! coverage matches the image's darkness there, and past the densest glyph the cell background
//! itself darkens, so white fades through sparse ASCII and dense ASCII into a solid black core.
//! Bass makes it breathe, beats send shockwaves out of the core, loudness bleeds the fades, highs
//! make the glyphs flicker. Layer 2 is the canvas: the white paper is itself light-grey glyphs, all
//! draining into the core (speed ∝ 1/r), denser and faster as they close in, turning into white
//! `- \ | /` streaks near the core and dissolving into it, refilled at the rim as fast as they drain.
//!
//! The simulation is in cell units, so it doesn't depend on the drawing size: the grid is drawn
//! from glyph masks at 6 × 12, 9 × 18 or 12 × 24 px (whichever is closest to the screen size), and
//! coverage is measured from those exact masks.

use std::sync::Arc;

use rust_glass::prelude::*;
use rust_glass::{ImageId, Painter};
use rustfft::num_complex::Complex64;
use rustfft::{Fft, FftPlanner};

/// Glyphs: printable ASCII 33..=126; glyph `i` is `chr(33 + i)`.
pub const GLYPHS: usize = 94;
/// A blank cell.
pub const SPACE: u8 = 255;
/// Tone steps in the glyph lookup table (§7.4).
const LEVELS: usize = 96;
const ASPECT: f64 = 2.0;
/// Streak glyph by screen direction (y down): 0° '-', 45° '\', 90° '|', 135° '/' (§8.7).
const STREAK: [u8; 4] = [b'-' - 33, b'\\' - 33, b'|' - 33, b'/' - 33];
const ATLAS_COLS: usize = 16;

/* ───────────── Parameters (§10) ───────────── */

/// `design.toml` `[params]`, same names and values.
#[derive(Clone, Debug)]
pub struct Params {
    /// "pixel" style: solid grey cells instead of glyphs.
    pub pixel: bool,
    pub scale: f64,
    pub threshold: f64,
    pub gamma: f64,
    pub variants: usize,
    pub pulse: f64,
    pub ripple: f64,
    pub bleed: f64,
    pub churn: f64,
    pub canvas: bool,
    pub density: f64,
    pub canvas_tone: f64,
    pub flow: f64,
    pub travel: f64,
    pub swirl: f64,
    pub streak: f64,
    pub trail: usize,
    pub surge: f64,
    pub densify: f64,
    pub spread: f64,
    pub morph: f64,
    pub seed: u64,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            pixel: false,
            scale: 0.95,
            threshold: 0.02,
            gamma: 1.0,
            variants: 3,
            pulse: 0.05,
            ripple: 1.0,
            bleed: 0.6,
            churn: 1.0,
            canvas: true,
            density: 0.35,
            canvas_tone: 0.18,
            flow: 1.0,
            travel: 14.0,
            swirl: 0.3,
            streak: 35.0,
            trail: 4,
            surge: 2.0,
            densify: 1.0,
            spread: 0.25,
            morph: 1.5,
            seed: 7,
        }
    }
}

/// The 16:9 grid (§3.1): 213 columns, 60 rows.
pub const GRID: (usize, usize) = (213, 60);

/* ───────────── Random numbers ───────────── */

/// xoshiro256**, seeded through splitmix64 (§2: any good seeded PRNG, same distributions).
#[derive(Clone)]
pub struct Rng([u64; 4]);

impl Rng {
    pub fn new(seed: u64) -> Self {
        let mut z = seed;
        let mut s = [0u64; 4];
        for v in &mut s {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            *v = x ^ (x >> 31);
        }
        Self(s)
    }
    fn next(&mut self) -> u64 {
        let s = &mut self.0;
        let out = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        out
    }
    /// Uniform [0, 1).
    pub fn random(&mut self) -> f64 {
        (self.next() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }
    fn uniform(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.random()
    }
    /// Uniform integer in [0, n).
    fn below(&mut self, n: usize) -> usize {
        ((self.random() * n as f64) as usize).min(n - 1)
    }
    /// Poisson(λ), exactly: a sum of Poisson draws of at most λ = 30 each (Knuth's method).
    pub fn poisson(&mut self, lambda: f64) -> usize {
        let mut left = lambda.max(0.0);
        let mut n = 0;
        while left > 0.0 {
            let l = left.min(30.0);
            left -= l;
            let limit = (-l).exp();
            let mut p = 1.0;
            loop {
                p *= self.random();
                if p <= limit {
                    break;
                }
                n += 1;
            }
        }
        n
    }
}

/* ───────────── Glyph masks and coverage (§4) ───────────── */

/// The glyph masks at one cell size (assets/ascii, made by gen.py the way pygame renders text:
/// the full line box, centred in the cell and clipped). Coverage is measured from these masks.
pub struct Masks {
    pub cw: usize,
    pub ch: usize,
    /// White glyphs, alpha = mask; 16 slots across, each (cw + 2) × (ch + 2) with the glyph at +1.
    pub atlas_w: u32,
    pub atlas_h: u32,
    pub atlas: Vec<u8>,
    pub cov: [f64; GLYPHS],
}

/// The fonts the design asks for, in order (`design.toml`: "consolas,dejavusansmono,…"): Consolas
/// from Windows when it's there, else the bundled DejaVu Sans Mono.
fn system_font() -> Option<&'static (String, Vec<u8>)> {
    static FONT: std::sync::OnceLock<Option<(String, Vec<u8>)>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        let windir = std::env::var("WINDIR").or_else(|_| std::env::var("SystemRoot")).unwrap_or_else(|_| "C:\\Windows".into());
        let path = std::path::Path::new(&windir).join("Fonts").join("consola.ttf");
        std::fs::read(&path).ok().filter(|b| swash::FontRef::from_index(b, 0).is_some()).map(|b| ("Consolas".to_string(), b))
    })
    .as_ref()
}

impl Masks {
    /// Masks of cell width `cw` (height 2·cw) in the design's font: Consolas if Windows has it,
    /// else the bundled DejaVu Sans Mono (the next font in `design.toml`).
    pub fn load(cw: usize) -> Self {
        let cw = cw.max(3);
        if let Some((name, data)) = system_font()
            && let Some(m) = Self::from_font(data, cw)
        {
            static LOGGED: std::sync::Once = std::sync::Once::new();
            LOGGED.call_once(|| crate::log::line(format!("Element visualizer: glyphs in {name}")));
            return m;
        }
        Self::dejavu(cw)
    }

    /// The bundled DejaVu Sans Mono masks.
    pub fn dejavu(cw: usize) -> Self {
        Self::from_font(include_bytes!("../assets/ascii/fonts/DejaVuSansMono.ttf"), cw.max(3)).expect("bundled font")
    }

    /// Renders the 94 glyph masks from a TrueType font the way the design's host (pygame / SDL_ttf)
    /// does (PORTING.md §4.1–4.2): the largest size whose line height fits the cell, each glyph
    /// anti-aliased and hinted into its advance × line-height box, centred in the cell with floor
    /// division and clipped.
    pub fn from_font(data: &[u8], cw: usize) -> Option<Self> {
        use swash::scale::{Render, ScaleContext, Source as GlyphSource};
        use swash::zeno::Format;
        let font = swash::FontRef::from_index(data, 0)?;
        let ch = cw * 2;
        let head = font.table(swash::tag_from_bytes(b"head"))?;
        let hhea = font.table(swash::tag_from_bytes(b"hhea"))?;
        let upem = u16::from_be_bytes([*head.get(18)?, *head.get(19)?]) as f64;
        let asc = i16::from_be_bytes([*hhea.get(4)?, *hhea.get(5)?]) as f64;
        let desc = i16::from_be_bytes([*hhea.get(6)?, *hhea.get(7)?]) as f64;
        // SDL_ttf: height = ceil((ascender − descender) · scale), ascent = ceil(ascender · scale)
        let height = |size: f64| ((asc - desc) * size / upem).ceil() as i32;
        let mut size = ch as f64;
        while size > 1.0 && height(size) > ch as i32 {
            size -= 1.0;
        }
        let line_h = height(size);
        let ascent = (asc * size / upem).ceil() as i32;
        let mut ctx = ScaleContext::new();
        let mut scaler = ctx.builder(font).size(size as f32).hint(true).build();
        let metrics = font.glyph_metrics(&[]).scale(size as f32);
        let charmap = font.charmap();
        let (pw, ph) = (cw + 2, ch + 2);
        let (atlas_w, atlas_h) = ((ATLAS_COLS * pw) as u32, (GLYPHS.div_ceil(ATLAS_COLS) * ph) as u32);
        let mut atlas = vec![0u8; (atlas_w * atlas_h * 4) as usize];
        for px in atlas.chunks_exact_mut(4) {
            px[..3].fill(255);
        }
        for i in 0..GLYPHS {
            let gid = charmap.map((33 + i) as u8 as char);
            let advance = metrics.advance_width(gid).round() as i32;
            let img = Render::new(&[GlyphSource::Outline]).format(Format::Alpha).render(&mut scaler, gid)?;
            let pl = img.placement;
            // the text surface: [minx, maxx) around the pen, the glyph at its bearing
            let minx = pl.left.min(0);
            let maxx = (pl.left + pl.width as i32).max(advance);
            let gw = maxx - minx;
            let dx = (cw as i32 - gw).div_euclid(2);
            let dy = (ch as i32 - line_h).div_euclid(2);
            let (x0, y0) = Self::slot(i, cw, ch);
            for y in 0..pl.height as i32 {
                for x in 0..pl.width as i32 {
                    let cx = dx + (pl.left - minx) + x;
                    let cy = dy + (ascent - pl.top) + y;
                    if cx < 0 || cy < 0 || cx >= cw as i32 || cy >= ch as i32 {
                        continue;
                    }
                    let a = img.data[(y * pl.width as i32 + x) as usize];
                    atlas[((y0 + cy as usize) * atlas_w as usize + x0 + cx as usize) * 4 + 3] = a;
                }
            }
        }
        Some(Self::from_atlas(cw, atlas_w, atlas_h, atlas))
    }

    fn from_atlas(cw: usize, atlas_w: u32, atlas_h: u32, atlas: Vec<u8>) -> Self {
        let ch = cw * 2;
        let mut cov = [0.0; GLYPHS];
        for (i, c) in cov.iter_mut().enumerate() {
            let (x0, y0) = Self::slot(i, cw, ch);
            let mut sum = 0u64;
            for y in 0..ch {
                for x in 0..cw {
                    sum += atlas[((y0 + y) * atlas_w as usize + x0 + x) * 4 + 3] as u64;
                }
            }
            *c = sum as f64 / (cw * ch * 255) as f64;
        }
        Self { cw, ch, atlas_w, atlas_h, atlas, cov }
    }

    /// Top-left pixel of glyph `i` in the atlas.
    pub fn slot(i: usize, cw: usize, ch: usize) -> (usize, usize) {
        ((i % ATLAS_COLS) * (cw + 2) + 1, (i / ATLAS_COLS) * (ch + 2) + 1)
    }

    #[cfg(test)]
    pub fn alpha(&self, g: usize, x: usize, y: usize) -> u8 {
        let (x0, y0) = Self::slot(g, self.cw, self.ch);
        self.atlas[((y0 + y) * self.atlas_w as usize + x0 + x) * 4 + 3]
    }
}

/// For each tone level, the `variants` glyphs whose coverage is closest to it (§7.4); ties keep
/// charset order. Level 0 is blank.
pub fn build_lut(cov: &[f64; GLYPHS], variants: usize) -> (Vec<u8>, Vec<f64>) {
    let max = cov.iter().cloned().fold(0.0, f64::max);
    let mut chars = vec![SPACE; LEVELS * variants];
    let mut covs = vec![0.0; LEVELS * variants];
    let mut order: Vec<usize> = (0..GLYPHS).collect();
    for k in 1..LEVELS {
        let target = (k as f64 / (LEVELS - 1) as f64).min(max);
        order.sort_by(|&a, &b| (cov[a] - target).abs().total_cmp(&(cov[b] - target).abs()).then(a.cmp(&b)));
        for v in 0..variants {
            chars[k * variants + v] = order[v] as u8;
            covs[k * variants + v] = cov[order[v]];
        }
    }
    (chars, covs)
}

/// The charset sorted lightest → densest ink (the canvas ramp, §8.6).
pub fn ramp(cov: &[f64; GLYPHS]) -> [u8; GLYPHS] {
    let mut order: Vec<usize> = (0..GLYPHS).collect();
    order.sort_by(|&a, &b| cov[a].total_cmp(&cov[b]).then(a.cmp(&b)));
    std::array::from_fn(|i| order[i] as u8)
}

/* ───────────── The image (§6) ───────────── */

/// The image as darkness 0..1 with its paper subtracted (§6.1).
pub struct Source {
    pub w: usize,
    pub h: usize,
    pub dark: Vec<f64>,
}

/// numpy's default (linear) percentile.
fn percentile(v: &mut [f64], q: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    let pos = q / 100.0 * (v.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(v.len() - 1);
    v[lo] + (v[hi] - v[lo]) * (pos - lo as f64)
}

impl Source {
    /// The design's own element (`element.png` from the ATHS design).
    pub fn element() -> Self {
        Self::from_bytes(include_bytes!("../assets/ascii/element.png")).expect("bundled element")
    }

    /// A soft black shape (used by the tests).
    #[cfg(test)]
    pub fn standin() -> Self {
        Self::from_bytes(include_bytes!("../assets/ascii/element-default.png")).expect("bundled stand-in")
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self, String> {
        Ok(Self::from_image(&image::load_from_memory(b).map_err(|e| e.to_string())?))
    }

    pub fn from_image(img: &image::DynamicImage) -> Self {
        // Very large pictures are scaled down first (the design samples a ≤ 2 × 213-cell map anyway).
        let img = if img.width().max(img.height()) > 2048 { img.resize(2048, 2048, image::imageops::FilterType::Triangle) } else { img.clone() };
        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width() as usize, rgba.height() as usize);
        let mut dark = vec![0.0; w * h];
        for (i, p) in rgba.pixels().enumerate() {
            let lum = (p[0] as f64 + p[1] as f64 + p[2] as f64) / 3.0 / 255.0;
            let a = p[3] as f64 / 255.0;
            dark[i] = 1.0 - (lum * a + (1.0 - a));
        }
        let b = 8.min(h).min(w);
        let mut border = Vec::with_capacity(2 * b * (w + h));
        for y in (0..b).chain(h - b..h) {
            border.extend_from_slice(&dark[y * w..(y + 1) * w]);
        }
        for y in 0..h {
            border.extend_from_slice(&dark[y * w..y * w + b]);
            border.extend_from_slice(&dark[y * w + w - b..(y + 1) * w]);
        }
        let paper = percentile(&mut border, 75.0);
        for d in &mut dark {
            *d = ((*d - paper) / (1.0 - paper)).clamp(0.0, 1.0);
        }
        Self { w, h, dark }
    }

    /// The centre of the solid core: weights = darkness⁶, integer pixel indices (§6.2).
    pub fn pivot(&self) -> (f64, f64) {
        let (mut sx, mut sy, mut sw) = (0.0, 0.0, 0.0);
        for y in 0..self.h {
            for x in 0..self.w {
                let wgt = self.dark[y * self.w + x].powi(6);
                sx += x as f64 * wgt;
                sy += y as f64 * wgt;
                sw += wgt;
            }
        }
        if sw > 0.0 { (sx / sw, sy / sw) } else { (self.w as f64 / 2.0, self.h as f64 / 2.0) }
    }
}

/// Area-average downscale (§6.4). Returns (map, cols, rows).
fn resample(src: &Source, rows: usize, cols: usize) -> (Vec<f64>, usize, usize) {
    let (rows, cols) = (rows.min(src.h), cols.min(src.w));
    // numpy.linspace(0, n, k + 1).astype(int)
    let edges = |n: usize, k: usize| -> Vec<usize> {
        let step = n as f64 / k as f64;
        (0..=k).map(|i| if i == k { n } else { (i as f64 * step) as usize }).collect()
    };
    let (ys, xs) = (edges(src.h, rows), edges(src.w, cols));
    let mut out = vec![0.0; rows * cols];
    for r in 0..rows {
        for c in 0..cols {
            let mut s = 0.0;
            for y in ys[r]..ys[r + 1] {
                for x in xs[c]..xs[c + 1] {
                    s += src.dark[y * src.w + x];
                }
            }
            out[r * cols + c] = s / ((ys[r + 1] - ys[r]) * (xs[c + 1] - xs[c])) as f64;
        }
    }
    (out, cols, rows)
}

/// Samples the map at float pixel coordinates; pixel i covers [i, i + 1), outside is 0 (§6.6).
fn sample_bilinear(m: &[f64], w: usize, h: usize, x: f64, y: f64) -> f64 {
    let p = |xi: usize, yi: usize| if xi == 0 || yi == 0 || xi > w || yi > h { 0.0 } else { m[(yi - 1) * w + xi - 1] };
    let x = (x + 0.5).clamp(0.0, w as f64 + 1.0);
    let y = (y + 0.5).clamp(0.0, h as f64 + 1.0);
    let x0 = (x.floor() as usize).min(w);
    let y0 = (y.floor() as usize).min(h);
    let (fx, fy) = (x - x0 as f64, y - y0 as f64);
    let top = p(x0, y0) * (1.0 - fx) + p(x0 + 1, y0) * fx;
    let bot = p(x0, y0 + 1) * (1.0 - fx) + p(x0 + 1, y0 + 1) * fx;
    top * (1.0 - fy) + bot * fy
}

/* ───────────── Audio (§5) ───────────── */

/// The audio window: 2048 samples.
pub const WINDOW: usize = 2048;

/// RMS level and 32 log bands, 0..1 (§5.2, §5.3).
pub struct Analysis {
    fft: Arc<dyn Fft<f64>>,
    window: Vec<f64>,
    buf: Vec<Complex64>,
}

impl Default for Analysis {
    fn default() -> Self {
        let n = WINDOW;
        let window = (0..n).map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / (n - 1) as f64).cos()).collect();
        Self { fft: FftPlanner::new().plan_fft_forward(n), window, buf: vec![Complex64::default(); n] }
    }
}

impl Analysis {
    pub fn level(samples: &[f32]) -> f64 {
        if samples.is_empty() {
            return 0.0;
        }
        (samples.iter().map(|&s| s as f64 * s as f64).sum::<f64>() / samples.len() as f64).sqrt()
    }

    pub fn spectrum(&mut self, samples: &[f32], sr: f64) -> [f64; 32] {
        const BANDS: usize = 32;
        let mut out = [0.0; BANDS];
        let n = samples.len();
        if n != WINDOW {
            return out;
        }
        for i in 0..n {
            self.buf[i] = Complex64::new(samples[i] as f64 * self.window[i], 0.0);
        }
        self.fft.process(&mut self.buf);
        let bins = n / 2 + 1;
        let mag: Vec<f64> = self.buf[..bins].iter().map(|c| c.norm() / (n as f64 * 0.25)).collect();
        let val = 1.0 / (n as f64 * (1.0 / sr));
        let freq = |k: usize| k as f64 * val;
        // numpy.geomspace(40, min(16000, sr / 2), 33)
        let (start, stop) = (40.0f64, 16000f64.min(sr / 2.0));
        let (ls, le) = (start.log10(), stop.log10());
        let step = (le - ls) / BANDS as f64;
        let edges: Vec<f64> = (0..=BANDS)
            .map(|i| match i {
                0 => start,
                i if i == BANDS => stop,
                i => 10f64.powf(i as f64 * step + ls),
            })
            .collect();
        let idx: Vec<usize> = edges.iter().map(|&e| (0..bins).find(|&k| freq(k) >= e).unwrap_or(bins).min(bins - 1)).collect();
        for (i, o) in out.iter_mut().enumerate() {
            let (lo, hi) = (idx[i], idx[i + 1].max(idx[i] + 1));
            let raw = mag[lo..hi].iter().cloned().fold(f64::MIN, f64::max);
            let db = 20.0 * (raw + 1e-12).log10();
            *o = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        }
        out
    }
}

/// Fast attack, slower release, frame-rate independent (§5.4).
#[derive(Clone, Copy, Default)]
struct Envelope {
    attack: f64,
    release: f64,
    value: f64,
}

impl Envelope {
    const fn new(attack: f64, release: f64) -> Self {
        Self { attack, release, value: 0.0 }
    }
    fn step(&mut self, x: f64, dt: f64) -> f64 {
        let rate = if x > self.value { self.attack } else { self.release };
        self.value += (x - self.value) * (1.0 - (-dt * rate).exp());
        self.value
    }
}

/// One frame of sound: the latest 2048 mono samples and their rate, or nothing.
pub struct Audio<'a> {
    pub samples: &'a [f32],
    pub rate: u32,
}

/// What the music did this frame (§5.5).
#[derive(Clone, Copy, Debug, Default)]
pub struct Heard {
    pub bass: f64,
    pub level: f64,
    pub highs: f64,
    pub beat: f64,
}

/* ───────────── The design ───────────── */

pub struct Aths {
    pub params: Params,
    source: Source,
    pivot: (f64, f64),
    core: usize,
    analysis: Analysis,
    rng: Rng,
    // glyphs
    lut_chars: Vec<u8>,
    lut_cov: Vec<f64>,
    // grid (§6.3–6.5)
    pub cols: usize,
    pub rows: usize,
    map: Vec<f64>,
    map_w: usize,
    map_h: usize,
    map_scale: (f64, f64),
    dx: Vec<f64>,
    dy: Vec<f64>,
    dist: Vec<f64>,
    img_diag: f64,
    phase: Vec<f64>,
    flicker: Vec<u8>,
    // listening
    bass: Envelope,
    slow: Envelope,
    level: Envelope,
    highs: Envelope,
    surge: Envelope,
    ripples: Vec<(f64, f64)>,
    last_beat: f64,
    pub flow: CanvasFlow,
    /// Seconds since start (accumulated frame times).
    pub t: f64,
    /// This frame's cells: glyph (or [`SPACE`]), foreground and background grey 0..255.
    pub chars: Vec<u8>,
    pub fg: Vec<u8>,
    pub bg: Vec<u8>,
    pub heard: Heard,
    d: Vec<f64>,
    bg_lum: Vec<f64>,
    weight: Vec<f64>,
    // drawing
    masks: Option<Masks>,
    atlas: Option<ImageId>,
    ppp: f32,
}

impl Aths {
    /// The design for `source` on a `cols × rows` grid, with glyph coverage `cov`.
    pub fn new(source: Source, params: Params, cols: usize, rows: usize, cov: &[f64; GLYPHS]) -> Self {
        let mut rng = Rng::new(params.seed);
        let flow = CanvasFlow::new(&mut rng, &params);
        let pivot = source.pivot();
        let core = source.dark.iter().filter(|&&d| d > 0.85).count();
        let mut a = Self {
            params,
            source,
            pivot,
            core,
            analysis: Analysis::default(),
            rng,
            lut_chars: vec![],
            lut_cov: vec![],
            cols: 0,
            rows: 0,
            map: vec![],
            map_w: 0,
            map_h: 0,
            map_scale: (1.0, 1.0),
            dx: vec![],
            dy: vec![],
            dist: vec![],
            img_diag: 1.0,
            phase: vec![],
            flicker: vec![],
            bass: Envelope::new(30.0, 6.0),
            slow: Envelope::new(2.0, 2.0),
            level: Envelope::new(10.0, 2.0),
            highs: Envelope::new(20.0, 4.0),
            surge: Envelope::new(40.0, 2.5),
            ripples: vec![],
            last_beat: -1.0,
            flow,
            t: 0.0,
            chars: vec![],
            fg: vec![],
            bg: vec![],
            heard: Heard::default(),
            d: vec![],
            bg_lum: vec![],
            weight: vec![],
            masks: None,
            atlas: None,
            ppp: 1.0,
        };
        a.set_coverage(cov);
        a.setup(cols, rows);
        a
    }

    /// The tone LUT and canvas ramp for glyphs with these coverages (when the mask size changes).
    pub fn set_coverage(&mut self, cov: &[f64; GLYPHS]) {
        let v = self.params.variants.max(1);
        (self.lut_chars, self.lut_cov) = build_lut(cov, v);
        self.flow.ramp = ramp(cov);
    }

    /// Places the element on the grid and fills the canvas (§6.3–6.5, §8.3).
    pub fn setup(&mut self, cols: usize, rows: usize) {
        let p = &self.params;
        let (img_w, img_h) = (self.source.w as f64, self.source.h as f64);
        let mut rows_e = ((rows as f64 * p.scale).round_ties_even() as usize).min(rows).max(1);
        let mut cols_e = ((rows_e as f64 * ASPECT * img_w / img_h).round_ties_even() as usize).max(1);
        if cols_e > cols {
            cols_e = cols;
            rows_e = ((cols_e as f64 * img_h / (img_w * ASPECT)).round_ties_even() as usize).max(1);
        }
        let x0 = (cols as f64 - cols_e as f64) / 2.0;
        let y0 = (rows as f64 - rows_e as f64) / 2.0;
        (self.map, self.map_w, self.map_h) = resample(&self.source, rows_e * 2, cols_e * 2);
        self.map_scale = (self.map_w as f64 / img_w, self.map_h as f64 / img_h);
        let n = cols * rows;
        self.dx = vec![0.0; n];
        self.dy = vec![0.0; n];
        self.dist = vec![0.0; n];
        for r in 0..rows {
            let cy = (r as f64 + 0.5 - y0) / rows_e as f64 * img_h;
            for c in 0..cols {
                let cx = (c as f64 + 0.5 - x0) / cols_e as f64 * img_w;
                let i = r * cols + c;
                self.dx[i] = cx - self.pivot.0;
                self.dy[i] = cy - self.pivot.1;
                self.dist[i] = self.dx[i].hypot(self.dy[i]);
            }
        }
        self.img_diag = img_w.hypot(img_h);
        self.phase = (0..n).map(|_| self.rng.random()).collect();
        let v = self.params.variants.max(1);
        self.flicker = (0..n).map(|_| self.rng.below(v) as u8).collect();
        let px_to_cells = cols_e as f64 / img_w;
        let pivot_c = (x0 + self.pivot.0 * px_to_cells, (y0 + self.pivot.1 * rows_e as f64 / img_h) * ASPECT);
        let r_core = (self.core as f64 / std::f64::consts::PI).sqrt() * px_to_cells;
        self.flow.setup(&mut self.rng, &self.params, cols, rows, pivot_c, r_core);
        (self.cols, self.rows) = (cols, rows);
        self.chars = vec![SPACE; n];
        self.fg = vec![255; n];
        self.bg = vec![255; n];
        self.d = vec![0.0; n];
        self.bg_lum = vec![255.0; n];
        self.weight = vec![0.0; n];
    }

    /// Listening (§5.5).
    fn listen(&mut self, t: f64, dt: f64, audio: Option<Audio>) -> Heard {
        let dt = dt.max(1e-3);
        let (spec, level) = match audio {
            Some(a) => (self.analysis.spectrum(a.samples, a.rate as f64), Analysis::level(a.samples)),
            None => ([0.0; 32], 0.0),
        };
        let bass = self.bass.step(spec[..5].iter().sum::<f64>() / 5.0, dt);
        let slow = self.slow.step(bass, dt);
        let lvl = self.level.step((level * 3.0).min(1.0), dt);
        let highs = self.highs.step(spec[18..].iter().sum::<f64>() / 14.0, dt);
        let mut beat = 0.0;
        if bass - slow > 0.12 && t - self.last_beat > 0.25 {
            self.last_beat = t;
            beat = ((bass - slow) * 4.0).min(1.0);
            if self.params.ripple > 0.0 {
                self.ripples.push((t, beat));
            }
        }
        Heard { bass, level: lvl, highs, beat }
    }

    /// One frame: `dt` seconds since the last one, and the sound (§9).
    pub fn frame(&mut self, dt: f64, audio: Option<Audio>) {
        self.t += dt;
        let t = self.t;
        let h = self.listen(t, dt, audio);
        self.heard = h;
        let p = self.params.clone();

        // live shockwaves (§7.2)
        let (speed, width, life) = (0.9 * self.img_diag, 0.04 * self.img_diag, 1.2);
        self.ripples.retain(|&(start, _)| t - start <= life);
        let rings: Vec<(f64, f64)> = self
            .ripples
            .iter()
            .map(|&(start, strength)| {
                let age = t - start;
                let fade = (1.0 - age / life).powi(2);
                (speed * age, 0.05 * self.img_diag * p.ripple * strength * fade)
            })
            .collect();

        // the element (§7.1, §7.3, §7.5)
        let s = 1.0 + p.pulse * h.bass;
        let variants = p.variants.max(1);
        let rate = p.churn * (0.3 + 6.0 * h.highs);
        for i in 0..self.cols * self.rows {
            let dist = self.dist[i];
            let mut off = 0.0;
            for &(ring, amp) in &rings {
                off += amp * (-((dist - ring) / width).powi(2)).exp();
            }
            let factor = 1.0 / s - off / dist.max(1e-3);
            let sx = (self.pivot.0 + self.dx[i] * factor) * self.map_scale.0;
            let sy = (self.pivot.1 + self.dy[i] * factor) * self.map_scale.1;
            let mut d = sample_bilinear(&self.map, self.map_w, self.map_h, sx, sy);
            d = 1.0 - (1.0 - d).powf(1.0 + p.bleed * h.level);
            d = d.clamp(0.0, 1.0).powf(p.gamma);
            if d < p.threshold {
                d = 0.0;
            }
            self.d[i] = d;
            if p.pixel {
                self.chars[i] = SPACE;
                self.fg[i] = 255;
                self.bg_lum[i] = 255.0 * (1.0 - d);
            } else {
                let level = (d * (LEVELS - 1) as f64).round_ties_even() as usize;
                let step = (t * rate + self.phase[i]).floor() as i64;
                let variant = (self.flicker[i] as i64 + step).rem_euclid(variants as i64) as usize;
                let k = level * variants + variant;
                let cov = self.lut_cov[k];
                let ink = if d <= cov { d / cov.max(1e-6) } else { 1.0 };
                let bgd = if d > cov { (d - cov) / (1.0 - cov).max(1e-6) } else { 0.0 };
                self.chars[i] = self.lut_chars[k];
                self.fg[i] = (255.0 * (1.0 - ink)).round_ties_even() as u8;
                self.bg_lum[i] = 255.0 * (1.0 - bgd);
            }
            self.bg[i] = self.bg_lum[i].round_ties_even() as u8;
        }

        // the canvas (§8.5, §8.8)
        if p.canvas {
            let dt = dt.min(0.1);
            let surge = self.surge.step(h.beat, dt.max(1e-3));
            let pull = p.flow * (1.0 + 1.5 * h.level + p.surge * surge);
            self.flow.update(&mut self.rng, &p, dt, pull, 1.0 + 3.0 * h.highs);
            self.weight.fill(0.0);
            self.flow.points(&p, &mut self.weight, &mut self.chars);
            for i in 0..self.cols * self.rows {
                let w = self.weight[i];
                if w > 0.0 {
                    let target = 255.0 * (1.0 - (1.0 - self.d[i].sqrt()) * p.canvas_tone);
                    self.fg[i] = (self.bg_lum[i] + (target - self.bg_lum[i]) * w).round_ties_even() as u8;
                }
            }
        }
    }

    /* ───── drawing ───── */

    /// Fits the design to `area` the way its host does (PORTING.md §3.1), at the screen's own
    /// pixels: 213 columns across the full width → whole-pixel 1:2 cells (9 × 18 at 1920 px wide),
    /// as many columns and rows as fill the view. Masks are drawn at exactly that cell size, so
    /// nothing is scaled. Re-lays the grid when the size changes.
    pub fn prepare(&mut self, ctx: &mut Context, area: Rect) {
        let ppp = ctx.pixels_per_point.max(0.5);
        self.ppp = ppp;
        let (pw, ph) = ((area.width() * ppp).round().max(1.0) as usize, (area.height() * ppp).round().max(1.0) as usize);
        let cw = ((pw as f64 / GRID.0 as f64).round() as usize).max(3);
        let ch = (cw as f64 * ASPECT).round() as usize;
        let (cols, rows) = ((pw / cw).max(8), (ph / ch).max(4));
        if self.masks.as_ref().is_none_or(|m| m.cw != cw) || self.atlas.is_none() {
            let m = Masks::load(cw);
            self.set_coverage(&m.cov);
            if let Some(old) = self.atlas.take() {
                ctx.remove_image(old);
            }
            self.atlas = Some(ctx.add_image(m.atlas_w, m.atlas_h, m.atlas.clone()));
            self.masks = Some(m);
        }
        if (cols, rows) != (self.cols, self.rows) {
            self.setup(cols, rows);
        }
    }

    /// Draws the grid over the whole of `area` on white paper: each cell's background, then its glyph
    /// (pixel = bg + (fg − bg) · mask, §4.4), at whole screen pixels.
    pub fn draw(&self, painter: &mut Painter, area: Rect) {
        painter.fill(area, 0.0, Color::WHITE);
        let (Some(m), Some(atlas)) = (&self.masks, self.atlas) else { return };
        let ppp = self.ppp;
        let (pw, ph) = ((area.width() * ppp).round() as usize, (area.height() * ppp).round() as usize);
        // the grid centred in the view, on whole pixels
        let ox = (area.min.x * ppp).round() + (pw.saturating_sub(self.cols * m.cw) / 2) as f32;
        let oy = (area.min.y * ppp).round() + (ph.saturating_sub(self.rows * m.ch) / 2) as f32;
        let (cw, ch) = (m.cw as f32, m.ch as f32);
        let (aw, ah) = (m.atlas_w as f32, m.atlas_h as f32);
        let px = |x: f32, y: f32, w: f32, h: f32| rect(x / ppp, y / ppp, w / ppp, h / ppp);
        // Backgrounds: runs of equal grey per row, one rectangle each.
        for r in 0..self.rows {
            let mut c = 0;
            while c < self.cols {
                let g = self.bg[r * self.cols + c];
                let mut e = c + 1;
                while e < self.cols && self.bg[r * self.cols + e] == g {
                    e += 1;
                }
                if g < 255 {
                    painter.fill(px(ox + c as f32 * cw, oy + r as f32 * ch, (e - c) as f32 * cw, ch), 0.0, Color::gray(g as f32 / 255.0));
                }
                c = e;
            }
        }
        for r in 0..self.rows {
            for c in 0..self.cols {
                let i = r * self.cols + c;
                let g = self.chars[i];
                if g == SPACE || self.fg[i] == self.bg[i] {
                    continue;
                }
                let (sx, sy) = Masks::slot(g as usize, m.cw, m.ch);
                let uv = rect(sx as f32 / aw, sy as f32 / ah, cw / aw, ch / ah);
                painter.image(px(ox + c as f32 * cw, oy + r as f32 * ch, cw, ch), 0.0, atlas, uv, Color::gray(self.fg[i] as f32 / 255.0));
            }
        }
    }

    /// Frees the glyph atlas.
    pub fn release(&mut self, ctx: &mut Context) {
        if let Some(id) = self.atlas.take() {
            ctx.remove_image(id);
        }
        self.masks = None;
    }

}

/* ───────────── The canvas flow (flow.py, §8) ───────────── */

fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Every canvas glyph is a particle draining into the core. Units: 1 = a cell width; a cell is
/// `ASPECT` units tall.
pub struct CanvasFlow {
    x: Vec<f64>,
    y: Vec<f64>,
    vx: Vec<f64>,
    vy: Vec<f64>,
    seed: Vec<f64>,
    uid: Vec<i64>,
    tick: Vec<f64>,
    jitter: Vec<f64>,
    next_uid: i64,
    pub ramp: [u8; GLYPHS],
    cols: usize,
    rows: usize,
    pivot: (f64, f64),
    r_core: f64,
    r_kill: f64,
    r_max: f64,
    rho: f64,
    base_c: f64,
}

impl CanvasFlow {
    fn new(rng: &mut Rng, _p: &Params) -> Self {
        Self {
            x: vec![],
            y: vec![],
            vx: vec![],
            vy: vec![],
            seed: vec![],
            uid: vec![],
            tick: vec![],
            jitter: (0..4096).map(|_| rng.random()).collect(),
            next_uid: 0,
            ramp: std::array::from_fn(|i| i as u8),
            cols: 1,
            rows: 1,
            pivot: (0.0, 0.0),
            r_core: 1.0,
            r_kill: 0.12,
            r_max: 1.0,
            rho: 0.0,
            base_c: 1.0,
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.x.len()
    }

    #[cfg(test)]
    pub fn r_core(&self) -> f64 {
        self.r_core
    }

    #[cfg(test)]
    pub fn r_max(&self) -> f64 {
        self.r_max
    }

    #[cfg(test)]
    pub fn base_c(&self) -> f64 {
        self.base_c
    }

    #[cfg(test)]
    pub fn pivot(&self) -> (f64, f64) {
        self.pivot
    }

    fn setup(&mut self, rng: &mut Rng, p: &Params, cols: usize, rows: usize, pivot: (f64, f64), r_core: f64) {
        (self.cols, self.rows, self.pivot) = (cols, rows, pivot);
        self.r_core = r_core.max(1.0);
        self.r_kill = 0.12 * self.r_core;
        let (w, h) = (cols as f64, rows as f64 * ASPECT);
        self.r_max = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].iter().map(|&(x, y)| (x - pivot.0).hypot(y - pivot.1)).fold(0.0, f64::max) + 2.0;
        self.rho = p.density / ASPECT;
        self.base_c = self.r_max * self.r_max / (2.0 * p.travel.max(0.5));
        for v in [&mut self.x, &mut self.y, &mut self.vx, &mut self.vy, &mut self.seed, &mut self.tick] {
            v.clear();
        }
        self.uid.clear();
        let n = (self.rho * std::f64::consts::PI * (self.r_max.powi(2) - self.r_kill.powi(2))) as usize;
        let (k2, m2) = (self.r_kill.powi(2), self.r_max.powi(2));
        let r: Vec<f64> = (0..n).map(|_| rng.uniform(k2, m2).sqrt()).collect();
        let ang: Vec<f64> = (0..n).map(|_| rng.uniform(0.0, std::f64::consts::TAU)).collect();
        self.add(rng, &r, &ang);
    }

    fn add(&mut self, rng: &mut Rng, r: &[f64], ang: &[f64]) {
        for (&r, &a) in r.iter().zip(ang) {
            self.x.push(self.pivot.0 + a.cos() * r);
            self.y.push(self.pivot.1 + a.sin() * r);
            self.vx.push(0.0);
            self.vy.push(0.0);
        }
        for _ in r {
            self.seed.push(rng.random());
        }
        for _ in r {
            self.uid.push(self.next_uid);
            self.next_uid += 1;
        }
        for _ in r {
            self.tick.push(rng.random());
        }
    }

    /// 0 at the rim, 1 at the core's edge.
    fn closeness(&self, r: f64) -> f64 {
        ((self.r_max - r) / (self.r_max - self.r_core)).clamp(0.0, 1.0)
    }

    /// Advances the drain (§8.5).
    fn update(&mut self, rng: &mut Rng, p: &Params, dt: f64, pull: f64, morph: f64) {
        if dt > 0.0 && morph > 0.0 {
            for i in 0..self.x.len() {
                let r = (self.x[i] - self.pivot.0).hypot(self.y[i] - self.pivot.1);
                self.tick[i] += dt * p.morph * morph * (1.0 + 5.0 * self.closeness(r).powi(2));
            }
        }
        if pull <= 0.0 || dt <= 0.0 {
            self.vx.fill(0.0);
            self.vy.fill(0.0);
            return;
        }
        let c = self.base_c * pull;
        let n_new = rng.poisson(self.rho * std::f64::consts::TAU * c * dt);
        if n_new > 0 {
            let r: Vec<f64> = (0..n_new).map(|_| self.r_max - rng.uniform(0.0, 1.0) * (c / self.r_max) * dt).collect();
            let ang: Vec<f64> = (0..n_new).map(|_| rng.uniform(0.0, std::f64::consts::TAU)).collect();
            self.add(rng, &r, &ang);
        }
        let swirl = p.swirl;
        let mut keep = 0;
        for i in 0..self.x.len() {
            let (rx, ry) = (self.x[i] - self.pivot.0, self.y[i] - self.pivot.1);
            let r = rx.hypot(ry).max(1e-6);
            let (ix, iy) = (-rx / r, -ry / r);
            let (sx, sy) = (-iy, ix);
            let speed = (c / r.max(1.0)).min(220.0);
            let (vx, vy) = ((ix + sx * swirl) * speed, (iy + sy * swirl) * speed);
            let (nx, ny) = (self.x[i] + vx * dt, self.y[i] + vy * dt);
            if (nx - self.pivot.0).hypot(ny - self.pivot.1) > self.r_kill {
                self.x[keep] = nx;
                self.y[keep] = ny;
                self.vx[keep] = vx;
                self.vy[keep] = vy;
                self.seed[keep] = self.seed[i];
                self.uid[keep] = self.uid[i];
                self.tick[keep] = self.tick[i];
                keep += 1;
            }
        }
        for v in [&mut self.x, &mut self.y, &mut self.vx, &mut self.vy, &mut self.seed, &mut self.tick] {
            v.truncate(keep);
        }
        self.uid.truncate(keep);
    }

    /// A glyph's character: its density band (by distance) plus a re-roll per morph tick (§8.6).
    fn glyph(&self, p: &Params, r: f64, i: usize) -> u8 {
        let step = self.tick[i].floor() as i64;
        let idx = (self.uid[i].wrapping_mul(7919).wrapping_add(step.wrapping_mul(104_729))).rem_euclid(self.jitter.len() as i64) as usize;
        let jit = self.jitter[idx] - 0.5;
        let place = p.densify * self.closeness(r) + (1.0 - p.densify) * self.seed[i];
        let rank = (place + p.spread * jit).clamp(0.0, 1.0) * (GLYPHS - 1) as f64;
        self.ramp[rank.round_ties_even() as usize]
    }

    /// Lays the glyphs and streak trails onto the grid (§8.7): the strongest wins each cell (on a
    /// tie, the later one — heads first, then trails, as Python's stable sort leaves them).
    fn points(&self, p: &Params, weight: &mut [f64], chars: &mut [u8]) {
        let trail = p.trail.max(1);
        let m = (trail + 1) as f64;
        let (w_units, h_units) = (self.cols as f64, self.rows as f64 * ASPECT);
        let mut put = |x: f64, y: f64, w: f64, g: u8| {
            if w <= 0.02 {
                return;
            }
            let (c, r) = (x.floor(), (y / ASPECT).floor());
            if c < 0.0 || r < 0.0 || c >= self.cols as f64 || r >= self.rows as f64 {
                return;
            }
            let i = r as usize * self.cols + c as usize;
            if w >= weight[i] {
                weight[i] = w;
                chars[i] = g;
            }
        };
        let mut streaks: Vec<(f64, f64, f64, f64, f64, f64, u8)> = vec![];
        for i in 0..self.x.len() {
            let (x, y) = (self.x[i], self.y[i]);
            if !(x > -m && x < w_units + m && y > -m && y < h_units + m) {
                continue;
            }
            let r = (x - self.pivot.0).hypot(y - self.pivot.1);
            let weight = smoothstep(self.r_kill, 0.85 * self.r_core, r);
            let speed = self.vx[i].hypot(self.vy[i]);
            let mut head = self.glyph(p, r, i);
            if speed > p.streak {
                let (ux, uy) = (self.vx[i] / speed, self.vy[i] / speed);
                let angle = uy.atan2(ux);
                let sg = STREAK[((angle / (std::f64::consts::PI / 4.0)).round_ties_even() as i64).rem_euclid(4) as usize];
                head = sg;
                streaks.push((x, y, ux, uy, weight, (trail as f64).min(speed / p.streak), sg));
            }
            put(x, y, weight, head);
        }
        for (x, y, ux, uy, weight, length, sg) in streaks {
            for k in 1..trail {
                let k = k as f64;
                put(x - ux * k, y - uy * k, weight * (1.0 - k / length).clamp(0.0, 1.0), sg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> serde_json::Value {
        serde_json::from_str(include_str!("../tests/aths/aths.json")).unwrap()
    }

    fn png(bytes: &[u8]) -> image::RgbaImage {
        image::load_from_memory(bytes).unwrap().to_rgba8()
    }

    fn design(cols: usize, rows: usize, p: Params) -> Aths {
        let m = Masks::dejavu(6);
        Aths::new(Source::standin(), p, cols, rows, &m.cov)
    }

    #[test]
    fn geometry_matches_python() {
        let f = fixture();
        for (key, cols, rows) in [("16x9", 213, 60), ("9x16", 120, 106)] {
            let e = &f[key];
            let a = design(cols, rows, Params::default());
            assert_eq!(e["rows"].as_u64().unwrap() as usize, rows);
            let pv = a.pivot;
            assert!((pv.0 - e["pivot"][0].as_f64().unwrap()).abs() < 1e-3 && (pv.1 - e["pivot"][1].as_f64().unwrap()).abs() < 1e-3, "{pv:?}");
            assert_eq!([a.map_w, a.map_h], [e["map"][0].as_u64().unwrap() as usize, e["map"][1].as_u64().unwrap() as usize]);
            let fp = a.flow.pivot();
            assert!((fp.0 - e["flowPivot"][0].as_f64().unwrap()).abs() < 1e-3 && (fp.1 - e["flowPivot"][1].as_f64().unwrap()).abs() < 1e-3);
            assert!((a.flow.r_core() - e["rCore"].as_f64().unwrap()).abs() < 1e-3);
            assert!((a.flow.r_max() - e["rMax"].as_f64().unwrap()).abs() < 1e-3);
            assert!((a.flow.base_c() - e["baseC"].as_f64().unwrap()).abs() < 1e-2);
            assert_eq!(a.flow.len(), e["initial"].as_u64().unwrap() as usize);
            // LUT coverage and ramp from the same masks
            let lc: Vec<f64> = e["lutCov"].as_array().unwrap().iter().flat_map(|r| r.as_array().unwrap().iter().map(|v| v.as_f64().unwrap())).collect();
            for (k, (&mine, theirs)) in a.lut_cov.iter().zip(&lc).enumerate() {
                assert!((mine - theirs).abs() < 1e-6, "lut cov {k}: {mine} vs {theirs}");
            }
        }
    }

    #[test]
    fn pixel_style_matches_python() {
        for (cols, rows, file) in [(213, 60, &include_bytes!("../tests/aths/pixel-16x9.png")[..]), (120, 106, &include_bytes!("../tests/aths/pixel-9x16.png")[..])] {
            let want = image::load_from_memory(file).unwrap().to_luma8();
            let mut a = design(cols, rows, Params { pixel: true, canvas: false, ..Params::default() });
            a.frame(0.0, None);
            let mut worst = 0;
            for (i, px) in want.pixels().enumerate() {
                worst = worst.max((px[0] as i32 - a.bg[i] as i32).abs());
            }
            assert!(worst <= 1, "pixel style differs by {worst}");
        }
    }

    #[test]
    fn ascii_tones_match_python() {
        for (cols, rows, file) in [(213, 60, &include_bytes!("../tests/aths/ascii-16x9.png")[..]), (120, 106, &include_bytes!("../tests/aths/ascii-9x16.png")[..])] {
            let want = png(file);
            let mut a = design(cols, rows, Params { canvas: false, ..Params::default() });
            a.flicker.fill(0);
            a.phase.fill(0.0);
            a.frame(0.0, None);
            let (mut worst, mut glyphs) = (0, 0);
            for (i, px) in want.pixels().enumerate() {
                worst = worst.max((px[1] as i32 - a.fg[i] as i32).abs()).max((px[2] as i32 - a.bg[i] as i32).abs());
                let mine = if a.chars[i] == SPACE { 0 } else { a.chars[i] + 33 };
                glyphs += (mine != px[0]) as usize;
            }
            assert!(worst <= 1, "tones differ by {worst}");
            // numpy's argsort isn't stable, so equal-coverage glyphs may swap: allow a few
            assert!(glyphs * 50 < cols * rows, "{glyphs} cells pick another glyph");
        }
    }

    #[test]
    fn audio_matches_python() {
        let f = fixture();
        let au = &f["audio"];
        let sr = au["rate"].as_u64().unwrap() as u32;
        let mut a = design(213, 60, Params { canvas: false, ..Params::default() });
        let signal = |n0: i64, n: usize| -> Vec<f32> {
            (0..n)
                .map(|i| {
                    let t = (n0 + i as i64) as f64 / sr as f64;
                    let ph = t.rem_euclid(0.5);
                    let kick = (std::f64::consts::TAU * (50.0 + 60.0 * (-ph * 30.0).exp()) * ph).sin() * (-ph * 9.0).exp();
                    let bass = 0.25 * (std::f64::consts::TAU * 82.4 * t).sin();
                    let hats = 0.08 * (std::f64::consts::TAU * 9000.0 * t).sin() * if (std::f64::consts::TAU * 8.0 * t).sin() > 0.6 { 1.0 } else { 0.0 };
                    (0.6 * kick + bass + hats) as f32
                })
                .collect()
        };
        a.frame(0.0, None);
        a.t = 0.0;
        for fr in au["frames"].as_array().unwrap() {
            let t = fr["t"].as_f64().unwrap();
            let end = (t * sr as f64).round() as i64;
            let s = if end >= 2048 {
                signal(end - 2048, 2048)
            } else {
                let mut v = vec![0.0; (2048 - end) as usize];
                v.extend(signal(0, end as usize));
                v
            };
            let spec = a.analysis.spectrum(&s, sr as f64);
            for (k, v) in fr["spec"].as_array().unwrap().iter().enumerate() {
                assert!((spec[k] - v.as_f64().unwrap()).abs() < 1e-6, "band {k} at {t}");
            }
            assert!((Analysis::level(&s) - fr["level"].as_f64().unwrap()).abs() < 1e-6);
            let h = a.listen(t, 1.0 / 60.0, Some(Audio { samples: &s, rate: sr }));
            for (mine, key) in [(h.bass, "bass"), (h.level, "lvl"), (h.highs, "highs"), (h.beat, "beat")] {
                assert!((mine - fr[key].as_f64().unwrap()).abs() < 1e-6, "{key} at {t}: {mine}");
            }
        }
    }

    #[test]
    fn the_canvas_drains_inward_and_stays_full() {
        let mut a = design(213, 60, Params::default());
        let start = a.flow.len();
        for _ in 0..600 {
            a.frame(1.0 / 60.0, None);
        }
        let n = a.flow.len();
        assert!((n as f64 - start as f64).abs() < start as f64 * 0.05, "{start} → {n}");
        let streaks = a.chars.iter().filter(|c| STREAK.contains(c)).count();
        assert!(streaks > 20, "streaks near the core: {streaks}");
    }

    /// The frame as pixels (§4.4), for comparing with the Python original's reference frames.
    fn raster(a: &Aths, m: &Masks) -> image::GrayImage {
        let (fw, fh) = if a.cols > a.rows * 2 { (1280 * m.cw as u32 / 6, 720 * m.cw as u32 / 6) } else { (720 * m.cw as u32 / 6, 1280 * m.cw as u32 / 6) };
        let mut img = image::GrayImage::from_pixel(fw, fh, image::Luma([255]));
        let (gx, gy) = ((fw as usize - a.cols * m.cw) / 2, (fh as usize - a.rows * m.ch) / 2);
        for r in 0..a.rows {
            for c in 0..a.cols {
                let i = r * a.cols + c;
                let (bg, fg) = (a.bg[i] as f64, a.fg[i] as f64);
                for y in 0..m.ch {
                    for x in 0..m.cw {
                        let al = if a.chars[i] == SPACE { 0.0 } else { m.alpha(a.chars[i] as usize, x, y) as f64 / 255.0 };
                        let v = (bg + (fg - bg) * al).round_ties_even();
                        img.put_pixel((gx + c * m.cw + x) as u32, (gy + r * m.ch + y) as u32, image::Luma([v as u8]));
                    }
                }
            }
        }
        img
    }

    /// `ATHS_IMAGE=path ATHS_OUT=dir cargo test --release render_reference -- --ignored`
    #[test]
    #[ignore]
    fn render_reference() {
        let (Ok(path), Ok(out)) = (std::env::var("ATHS_IMAGE"), std::env::var("ATHS_OUT")) else { return };
        let src = || Source::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
        for (cw, cols, rows, tag) in [(6, 213, 60, "16x9"), (6, 120, 106, "9x16")] {
            let m = std::env::var("ATHS_FONT").ok().and_then(|f| Masks::from_font(&std::fs::read(f).unwrap(), cw)).unwrap_or_else(|| Masks::dejavu(cw));
            let mut a = Aths::new(src(), Params { canvas: false, ..Params::default() }, cols, rows, &m.cov);
            a.frame(0.0, None);
            raster(&a, &m).save(format!("{out}/rs-{tag}-01_element_only.png")).unwrap();
            let mut a = Aths::new(src(), Params::default(), cols, rows, &m.cov);
            a.frame(0.0, None);
            raster(&a, &m).save(format!("{out}/rs-{tag}-03_full_t0.png")).unwrap();
            for _ in 0..360 {
                a.frame(1.0 / 60.0, None);
            }
            raster(&a, &m).save(format!("{out}/rs-{tag}-04_full_t6_silent.png")).unwrap();
        }
    }

    /// Writes the 6 × 12 DejaVu masks the Python fixtures are made with (docs/aths/check):
    /// `cargo test --release write_test_atlas -- --ignored`.
    #[test]
    #[ignore]
    fn write_test_atlas() {
        let m = Masks::dejavu(6);
        image::save_buffer("tests/aths/atlas-6x12.png", &m.atlas, m.atlas_w, m.atlas_h, image::ColorType::Rgba8).unwrap();
        let r = ramp(&m.cov);
        println!("densest {:.3} ramp {}", m.cov.iter().cloned().fold(0.0, f64::max), r.iter().map(|&g| (g + 33) as char).collect::<String>());
    }

    /// With Consolas (Windows), the masks measure like the original's (PORTING.md §13.1): the
    /// densest glyph `g` ≈ 0.330. Prints the table so CI logs show how close it is.
    #[test]
    fn consolas_measures_like_the_original() {
        let Some((name, data)) = system_font() else { return };
        let m = Masks::from_font(data, 6).unwrap();
        let (chars, covs) = build_lut(&m.cov, 3);
        let row = |k: usize| (0..3).map(|v| format!("{} {:.3}", (chars[k * 3 + v] + 33) as char, covs[k * 3 + v])).collect::<Vec<_>>().join(", ");
        let r = ramp(&m.cov);
        println!("{name} 6x12: densest {:.3}; LUT 95 [{}] (original: g 0.330, @ 0.289, & 0.271); LUT 10 [{}] (original: / 0.107, T 0.104, 7 0.107)", m.cov.iter().cloned().fold(0.0, f64::max), row(95), row(10));
        println!("ramp     {}", r.iter().map(|&g| (g + 33) as char).collect::<String>());
        println!("original {}", r#"`'.-":^_,~!T/7\*?;><+()=J|CZrFv][LlI{cf}Yiz35yS1xtj2PsEMVnUouKOGwDkAh4XHW96emdbaN$qR%p08BQ#&@g"#);
        assert!(m.cov.iter().cloned().fold(0.0, f64::max) > 0.2);
    }

    #[test]
    fn poisson_has_the_right_mean_and_spread() {
        let mut r = Rng::new(1);
        for lambda in [3.0, 11.6, 58.0] {
            let xs: Vec<f64> = (0..20000).map(|_| r.poisson(lambda) as f64).collect();
            let mean = xs.iter().sum::<f64>() / xs.len() as f64;
            let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / xs.len() as f64;
            assert!((mean - lambda).abs() < lambda * 0.03 && (var - lambda).abs() < lambda * 0.08, "{lambda}: {mean} {var}");
        }
    }
}
