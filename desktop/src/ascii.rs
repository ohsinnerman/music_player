//! "Element": an image rendered as audio-reactive ASCII on white paper — a port of the
//! `design.py` / `design.toml` design (ATHS).
//!
//! Tone matching: every printable ASCII glyph's ink coverage was measured in DejaVu Sans Mono
//! (assets/ascii, made by gen.py); each cell picks a glyph whose coverage matches the image's
//! darkness there, and past the densest glyph the cell background itself shades toward black.
//!
//! Audio: bass → the element pulses around its core; beats → shockwave ripples from the core;
//! level → the soft fades bleed outward; highs → glyphs flicker between same-density characters.
//!
//! Canvas flow: the white canvas is ASCII too, draining into the black core along a gentle
//! spiral — crawling far out, rushing in near the core as streaks, sparse far out and denser
//! near the core, morphing as they go. Louder music pulls harder; big beats surge. (Computed
//! per cell from a stream function rather than simulated particles, so the phone's GPU shader
//! draws exactly the same thing.)

use rust_glass::Painter;
use rust_glass::prelude::*;

use crate::viz::Frame;

pub const LEVELS: usize = 96;
pub const VARIANTS: usize = 3;
const ATLAS_COLS: usize = 16;
const GLYPHS: usize = 94;
const TAU: f32 = std::f32::consts::TAU;

/// Glyph indices sorted lightest → densest ink (from gen.py).
const RAMP: [u8; GLYPHS] = [
    63, 13, 12, 6, 11, 25, 93, 1, 62, 61, 26, 0, 9, 81, 10, 59, 14, 7, 8, 28, 27, 29, 91, 30, 75, 66, 85, 72, 60, 58, 89, 43, 22, 87, 73, 83, 69, 82, 51, 16, 92, 41, 56, 90, 77, 84,
    34, 40, 88, 37, 4, 78, 17, 86, 18, 53, 68, 74, 71, 20, 57, 64, 19, 50, 55, 47, 36, 38, 76, 3, 79, 32, 80, 65, 67, 52, 42, 5, 21, 24, 39, 46, 70, 35, 2, 49, 15, 23, 48, 33,
    54, 44, 45, 31,
];

/// design.toml [params], same names and defaults.
#[derive(Clone, Debug)]
pub struct Params {
    pub scale: f32,
    pub threshold: f32,
    pub gamma: f32,
    pub cell_aspect: f32,
    pub pulse: f32,
    pub ripple: f32,
    pub bleed: f32,
    pub churn: f32,
    pub canvas: bool,
    pub density: f32,
    pub canvas_tone: f32,
    pub flow: f32,
    pub travel: f32,
    pub swirl: f32,
    pub streak: f32,
    pub trail: f32,
    pub surge: f32,
    pub densify: f32,
    pub spread: f32,
    pub morph: f32,
    /// Grid columns per 1280 px of width (213 → 6×12 px cells).
    pub columns_per_1280: f32,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            scale: 0.95,
            threshold: 0.02,
            gamma: 1.0,
            cell_aspect: 2.0,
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
            trail: 4.0,
            surge: 2.0,
            densify: 1.0,
            spread: 0.25,
            morph: 1.5,
            columns_per_1280: 213.0,
        }
    }
}

/* ───────────── The image ───────────── */

/// The element: darkness 0..1 (paper subtracted so white is exactly 0), its pivot (centre of the
/// solid core, image pixels) and the core's radius.
pub struct Element {
    pub w: usize,
    pub h: usize,
    pub dark: Vec<f32>,
    pub pivot: (f32, f32),
    pub core_px: f32,
}

impl Element {
    pub fn standin() -> Self {
        Self::from_bytes(include_bytes!("../assets/ascii/element-default.png")).expect("bundled element")
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self, String> {
        let img = image::load_from_memory(b).map_err(|e| format!("Can't read that image: {e}"))?;
        Ok(Self::from_image(img))
    }

    pub fn from_image(img: image::DynamicImage) -> Self {
        // Work at ≤512 px: plenty for a 213-column grid, quick to sample.
        let img = img.resize(512, 512, image::imageops::FilterType::Triangle).to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let mut dark = Vec::with_capacity(w * h);
        for p in img.pixels() {
            let [r, g, b, a] = p.0;
            let lum = (r as f32 + g as f32 + b as f32) / (3.0 * 255.0);
            let a = a as f32 / 255.0;
            dark.push(1.0 - (lum * a + (1.0 - a)));
        }
        // The paper: 75th percentile of an 8-px border's darkness.
        let mut border: Vec<f32> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if x < 8 || y < 8 || x + 8 >= w || y + 8 >= h {
                    border.push(dark[y * w + x]);
                }
            }
        }
        border.sort_by(f32::total_cmp);
        let paper = border.get(border.len() * 3 / 4).copied().unwrap_or(0.0).min(0.95);
        for d in dark.iter_mut() {
            *d = ((*d - paper) / (1.0 - paper)).clamp(0.0, 1.0);
        }
        let (mut sx, mut sy, mut sw, mut solid) = (0.0f64, 0.0f64, 0.0f64, 0usize);
        for y in 0..h {
            for x in 0..w {
                let d = dark[y * w + x];
                let wt = (d as f64).powi(6);
                sx += x as f64 * wt;
                sy += y as f64 * wt;
                sw += wt;
                if d > 0.85 {
                    solid += 1;
                }
            }
        }
        let pivot = if sw > 0.0 { ((sx / sw) as f32 + 0.5, (sy / sw) as f32 + 0.5) } else { (w as f32 / 2.0, h as f32 / 2.0) };
        let core_px = (solid as f32 / std::f32::consts::PI).sqrt();
        Element { w, h, dark, pivot, core_px }
    }

    /// Bilinear sample at image pixel coords; outside is white (0).
    fn sample(&self, x: f32, y: f32) -> f32 {
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let at = |xi: i32, yi: i32| -> f32 {
            if xi < 0 || yi < 0 || xi >= self.w as i32 || yi >= self.h as i32 { 0.0 } else { self.dark[yi as usize * self.w + xi as usize] }
        };
        let (xi, yi) = (x0 as i32, y0 as i32);
        let top = at(xi, yi) * (1.0 - fx) + at(xi + 1, yi) * fx;
        let bot = at(xi, yi + 1) * (1.0 - fx) + at(xi + 1, yi + 1) * fx;
        top * (1.0 - fy) + bot * fy
    }
}

/* ───────────── Small helpers ───────────── */

/// Follows a signal: fast attack, slower release.
#[derive(Clone, Copy)]
struct Envelope {
    attack: f32,
    release: f32,
    value: f32,
}

impl Envelope {
    const fn new(attack: f32, release: f32) -> Self {
        Envelope { attack, release, value: 0.0 }
    }
    fn step(&mut self, x: f32, dt: f32) -> f32 {
        let rate = if x > self.value { self.attack } else { self.release };
        self.value += (x - self.value) * (1.0 - (-dt * rate).exp());
        self.value
    }
}

#[inline]
pub fn hash3(a: i32, b: i32, c: i32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x8da6_b343) ^ (b as u32).wrapping_mul(0xd816_3841) ^ (c as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_216.0
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The geometry of one frame: grid, where the element sits, and the flow's frame.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub cols: usize,
    pub rows: usize,
    pub cell_w: f32,
    pub cell_h: f32,
    /// Element placement in cells: origin and size (columns × rows).
    pub ex: f32,
    pub ey: f32,
    pub ecols: f32,
    pub erows: f32,
    /// Flow frame, in cell-width units (y scaled by the cell aspect so circles are round).
    pub pivot: (f32, f32),
    pub core: f32,
    pub far: f32,
}

pub fn layout(area_w: f32, area_h: f32, el: &Element, p: &Params) -> Layout {
    let cols = ((area_w / 1280.0 * p.columns_per_1280).round() as usize).max(20);
    let cell_w = area_w / cols as f32;
    let cell_h = cell_w * p.cell_aspect;
    let rows = ((area_h / cell_h).round() as usize).max(10);
    let (iw, ih) = (el.w as f32, el.h as f32);
    let mut erows = (rows as f32 * p.scale).round().clamp(1.0, rows as f32);
    let mut ecols = (erows * p.cell_aspect * iw / ih).round().max(1.0);
    if ecols > cols as f32 {
        ecols = cols as f32;
        erows = (ecols * ih / (iw * p.cell_aspect)).round().max(1.0);
    }
    let ex = (cols as f32 - ecols) / 2.0;
    let ey = (rows as f32 - erows) / 2.0;
    let px_to_cells = ecols / iw;
    let pivot = (ex + el.pivot.0 * px_to_cells, (ey + el.pivot.1 * erows / ih) * p.cell_aspect);
    let core = el.core_px * px_to_cells;
    let (w, h) = (cols as f32, rows as f32 * p.cell_aspect);
    let far = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].iter().map(|(x, y)| ((x - pivot.0).powi(2) + (y - pivot.1).powi(2)).sqrt()).fold(0.0, f32::max);
    Layout { cols, rows, cell_w, cell_h, ex, ey, ecols, erows, pivot, core, far: far.max(core + 4.0) }
}

/// Audio-derived state for one frame (also what the phone's shader gets as uniforms).
#[derive(Clone, Copy, Debug, Default)]
pub struct Drive {
    pub t: f32,
    pub bass: f32,
    pub level: f32,
    pub highs: f32,
    /// How far the canvas has drained, in journeys (0..∞).
    pub progress: f32,
    pub pull: f32,
}

/// What one cell shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// Glyph index into the atlas, or None for blank.
    pub glyph: Option<u8>,
    /// Glyph grey (0 black … 1 white).
    pub fg: f32,
    /// Background grey.
    pub bg: f32,
}

pub struct Ascii {
    pub params: Params,
    pub element: Element,
    lut: Vec<[u8; 2]>, // [glyph, coverage*255] per (variant * LEVELS + level)
    atlas: Option<ImageId>,
    bass: Envelope,
    bass_slow: Envelope,
    level: Envelope,
    highs: Envelope,
    surge: Envelope,
    ripples: Vec<(f32, f32)>,
    last_beat: f32,
    progress: f32,
    last_t: Option<f32>,
    pub dt: f32,
    flow: CanvasFlow,
}

impl Ascii {
    pub fn new(element: Element) -> Self {
        let lut_img = image::load_from_memory(include_bytes!("../assets/ascii/ascii-lut.png")).expect("bundled LUT").to_rgba8();
        let mut lut = vec![[255u8, 0u8]; LEVELS * VARIANTS];
        for v in 0..VARIANTS {
            for l in 0..LEVELS {
                let p = lut_img.get_pixel(l as u32, v as u32).0;
                lut[v * LEVELS + l] = [p[0], p[1]];
            }
        }
        Ascii {
            params: Params::default(),
            element,
            lut,
            atlas: None,
            bass: Envelope::new(30.0, 6.0),
            bass_slow: Envelope::new(2.0, 2.0),
            level: Envelope::new(10.0, 2.0),
            highs: Envelope::new(20.0, 4.0),
            surge: Envelope::new(40.0, 2.5),
            ripples: Vec::new(),
            last_beat: -1.0,
            progress: 0.0,
            last_t: None,
            dt: 1.0 / 60.0,
            flow: CanvasFlow::new(7),
        }
    }

    /// Listen: envelopes, beats (→ ripples, surges) and the drain's progress.
    pub fn step(&mut self, t: f32, f: &Frame) -> Drive {
        let dt = self.last_t.map(|l| (t - l).clamp(1e-3, 0.1)).unwrap_or(1.0 / 60.0);
        self.last_t = Some(t);
        self.dt = dt;
        let p = &self.params;
        let bass_in = f.bands[..4].iter().sum::<f32>() / 4.0;
        let highs_in = f.bands[14..].iter().sum::<f32>() / 10.0;
        let bass = self.bass.step(bass_in, dt);
        let slow = self.bass_slow.step(bass, dt);
        let level = self.level.step((f.level * 3.0).min(1.0), dt);
        let highs = self.highs.step(highs_in, dt);
        let mut beat = 0.0;
        if bass - slow > 0.12 && t - self.last_beat > 0.25 {
            self.last_beat = t;
            beat = ((bass - slow) * 4.0).min(1.0);
            if p.ripple > 0.0 {
                self.ripples.push((t, beat));
            }
        }
        self.ripples.retain(|(s, _)| t - s <= 1.2);
        if self.ripples.len() > 6 {
            let n = self.ripples.len() - 6;
            self.ripples.drain(..n);
        }
        let surge = self.surge.step(beat, dt);
        let pull = p.flow * (1.0 + 1.5 * level + p.surge * surge);
        self.progress += dt * pull / p.travel.max(0.1);
        Drive { t, bass, level, highs, progress: self.progress, pull }
    }

    pub fn ripples(&self) -> &[(f32, f32)] {
        &self.ripples
    }

    /// Darkness of the element seen through the pulse and the ripples, at a cell.
    fn darkness(&self, lay: &Layout, d: &Drive, c: usize, r: usize) -> f32 {
        let p = &self.params;
        let el = &self.element;
        let (iw, ih) = (el.w as f32, el.h as f32);
        // Cell centre in image pixels, relative to the pivot.
        let gx = (c as f32 + 0.5 - lay.ex) / lay.ecols * iw;
        let gy = (r as f32 + 0.5 - lay.ey) / lay.erows * ih;
        let (dx, dy) = (gx - el.pivot.0, gy - el.pivot.1);
        let dist = (dx * dx + dy * dy).sqrt().max(1e-3);
        let diag = (iw * iw + ih * ih).sqrt();
        let mut off = 0.0;
        let (speed, width, life) = (0.9 * diag, 0.04 * diag, 1.2);
        for (start, strength) in &self.ripples {
            let age = d.t - start;
            if !(0.0..=life).contains(&age) {
                continue;
            }
            let fade = (1.0 - age / life).powi(2);
            let amp = 0.05 * diag * p.ripple * strength * fade;
            off += amp * (-((dist - speed * age) / width).powi(2)).exp();
        }
        let s = 1.0 + p.pulse * d.bass;
        let factor = 1.0 / s - off / dist;
        let mut v = el.sample(el.pivot.0 + dx * factor, el.pivot.1 + dy * factor);
        v = 1.0 - (1.0 - v).powf(1.0 + p.bleed * d.level);
        v = v.clamp(0.0, 1.0).powf(p.gamma);
        if v < p.threshold { 0.0 } else { v }
    }

    /// Everything one cell shows (`flow` is this cell's canvas glyph, from `CanvasFlow::points`).
    pub fn cell(&self, lay: &Layout, d: &Drive, c: usize, r: usize, flow: Option<(u8, f32)>) -> Cell {
        let p = &self.params;
        let dk = self.darkness(lay, d, c, r);
        let level = (dk * (LEVELS - 1) as f32).round() as usize;
        let rate = p.churn * (0.3 + 6.0 * d.highs);
        let phase = hash3(c as i32, r as i32, 5);
        let flick = (hash3(c as i32, r as i32, 6) * VARIANTS as f32) as i64;
        let variant = ((flick + (d.t * rate + phase).floor() as i64).rem_euclid(VARIANTS as i64)) as usize;
        let [g, cov] = self.lut[variant * LEVELS + level.min(LEVELS - 1)];
        let cov = cov as f32 / 255.0;
        let ink = if dk <= cov { dk / cov.max(1e-6) } else { 1.0 };
        let bgd = if dk > cov { (dk - cov) / (1.0 - cov).max(1e-6) } else { 0.0 };
        let bg = 1.0 - bgd;
        let mut out = Cell { glyph: if g == 255 { None } else { Some(g) }, fg: 1.0 - ink, bg };
        if let Some((cg, w)) = flow {
            // Light grey on the paper, rising to white over the black; weak glyphs melt in.
            let target = 1.0 - (1.0 - dk.sqrt()) * p.canvas_tone;
            out.glyph = Some(cg);
            out.fg = bg + (target - bg) * w;
        }
        out
    }

    /// Uploads the glyph atlas once.
    pub fn prepare(&mut self, ctx: &mut Context) {
        if self.atlas.is_none() {
            let img = image::load_from_memory(include_bytes!("../assets/ascii/ascii-atlas.png")).expect("bundled atlas").to_rgba8();
            let (w, h) = (img.width(), img.height());
            self.atlas = Some(ctx.add_image(w, h, img.into_raw()));
        }
    }

    /// Advances the canvas flow for this frame and lays its glyphs onto the grid.
    pub fn flow_grid(&mut self, area: Rect, d: &Drive, dt: f32) -> (Layout, Vec<Option<(u8, f32)>>) {
        let lay = layout(area.width(), area.height(), &self.element, &self.params);
        let mut grid = vec![None; lay.cols * lay.rows];
        if !self.params.canvas {
            return (lay, grid);
        }
        let key = (lay.cols, lay.rows, (lay.pivot.0 * 10.0) as i32, (lay.pivot.1 * 10.0) as i32);
        if self.flow.key != Some(key) {
            self.flow.setup(&self.params, &lay);
            self.flow.key = Some(key);
        }
        self.flow.update(&self.params, dt, d.pull, 1.0 + 3.0 * d.highs);
        self.flow.points(&self.params, &lay, &mut grid);
        (lay, grid)
    }

    pub fn draw(&self, painter: &mut Painter, area: Rect, d: &Drive, lay: &Layout, flow: &[Option<(u8, f32)>]) {
        painter.fill(area, 0.0, Color::WHITE);
        let Some(atlas) = self.atlas else { return };
        let lay = *lay;
        let rows_atlas = GLYPHS.div_ceil(ATLAS_COLS) as f32;
        let (gw, gh) = (1.0 / ATLAS_COLS as f32, 1.0 / rows_atlas);
        let oy = area.min.y + (area.height() - lay.rows as f32 * lay.cell_h) / 2.0;
        for r in 0..lay.rows {
            for c in 0..lay.cols {
                let cell = self.cell(&lay, d, c, r, flow.get(r * lay.cols + c).copied().flatten());
                let cr = rect(area.min.x + c as f32 * lay.cell_w, oy + r as f32 * lay.cell_h, lay.cell_w, lay.cell_h);
                if cell.bg < 0.997 {
                    painter.fill(cr.expand(0.3), 0.0, Color::gray(cell.bg));
                }
                if let Some(g) = cell.glyph {
                    if (cell.fg - cell.bg).abs() < 0.004 {
                        continue;
                    }
                    let (gx, gy) = ((g as usize % ATLAS_COLS) as f32, (g as usize / ATLAS_COLS) as f32);
                    painter.image(cr, 0.0, atlas, rect(gx * gw, gy * gh, gw, gh), Color::gray(cell.fg));
                }
            }
        }
    }
}


/* ───────────── Canvas flow (a port of flow.py) ───────────── */

/// Streak glyph by screen direction (y down): 0° '-', 45° '\', 90° '|', 135° '/'.
const STREAK: [u8; 4] = [b'-' - 33, b'\\' - 33, b'|' - 33, b'/' - 33];

/// The white canvas as ASCII, flowing into the black core. Every canvas glyph is a particle; the
/// field drains toward the core with speed ~ 1/r (evenly filled in steady state, crawling far
/// out, rushing in near the core) and new glyphs enter at the rim as fast as they drain.
/// Positions are in cell widths; a cell is `aspect` units tall.
pub struct CanvasFlow {
    rng: u64,
    jitter: Vec<f32>,
    next_uid: u64,
    pos: Vec<[f32; 2]>,
    vel: Vec<[f32; 2]>,
    seed: Vec<f32>,
    uid: Vec<u64>,
    tick: Vec<f32>,
    pivot: [f32; 2],
    r_core: f32,
    r_kill: f32,
    r_max: f32,
    rho: f32,
    base_c: f32,
    cols: usize,
    rows: usize,
    aspect: f32,
    pub key: Option<(usize, usize, i32, i32)>,
}

impl CanvasFlow {
    pub fn new(seed: u64) -> Self {
        let mut f = CanvasFlow {
            rng: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            jitter: Vec::new(),
            next_uid: 0,
            pos: vec![],
            vel: vec![],
            seed: vec![],
            uid: vec![],
            tick: vec![],
            pivot: [0.0; 2],
            r_core: 1.0,
            r_kill: 0.1,
            r_max: 10.0,
            rho: 0.1,
            base_c: 1.0,
            cols: 1,
            rows: 1,
            aspect: 2.0,
            key: None,
        };
        f.jitter = (0..4096).map(|_| f.random()).collect();
        f
    }

    fn random(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    fn poisson(&mut self, lambda: f32) -> usize {
        if lambda <= 0.0 {
            return 0;
        }
        if lambda > 30.0 {
            // Normal approximation.
            let (u1, u2) = (self.random().max(1e-7), self.random());
            let z = (-2.0 * u1.ln()).sqrt() * (TAU * u2).cos();
            return (lambda + z * lambda.sqrt()).round().max(0.0) as usize;
        }
        let l = (-lambda).exp();
        let (mut k, mut p) = (0usize, 1.0f32);
        loop {
            p *= self.random();
            if p <= l {
                return k;
            }
            k += 1;
        }
    }

    pub fn len(&self) -> usize {
        self.pos.len()
    }

    pub fn setup(&mut self, p: &Params, lay: &Layout) {
        self.cols = lay.cols;
        self.rows = lay.rows;
        self.aspect = p.cell_aspect;
        self.pivot = [lay.pivot.0, lay.pivot.1];
        self.r_core = lay.core.max(1.0);
        self.r_kill = 0.12 * self.r_core;
        let (w, h) = (lay.cols as f32, lay.rows as f32 * self.aspect);
        self.r_max = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].iter().map(|(x, y)| ((x - self.pivot[0]).powi(2) + (y - self.pivot[1]).powi(2)).sqrt()).fold(0.0, f32::max) + 2.0;
        self.rho = p.density / self.aspect;
        self.base_c = self.r_max * self.r_max / (2.0 * p.travel.max(0.5));
        self.pos.clear();
        self.vel.clear();
        self.seed.clear();
        self.uid.clear();
        self.tick.clear();
        // Start with a full canvas: uniform density over the whole disc.
        let n = (self.rho * std::f32::consts::PI * (self.r_max.powi(2) - self.r_kill.powi(2))) as usize;
        for _ in 0..n {
            let (a, b) = (self.r_kill.powi(2), self.r_max.powi(2));
            let r = (a + (b - a) * self.random()).sqrt();
            let ang = self.random() * TAU;
            self.add(r, ang);
        }
    }

    fn add(&mut self, r: f32, ang: f32) {
        self.pos.push([self.pivot[0] + ang.cos() * r, self.pivot[1] + ang.sin() * r]);
        self.vel.push([0.0, 0.0]);
        let s = self.random();
        self.seed.push(s);
        self.uid.push(self.next_uid);
        self.next_uid += 1;
        let t = self.random();
        self.tick.push(t);
    }

    /// 0 at the far edge, 1 at the core's rim.
    fn closeness(&self, r: f32) -> f32 {
        ((self.r_max - r) / (self.r_max - self.r_core).max(1e-3)).clamp(0.0, 1.0)
    }

    /// Advance the drain: `pull` scales its speed (1 = calm; music pushes it higher), `morph`
    /// how fast characters change.
    pub fn update(&mut self, p: &Params, dt: f32, pull: f32, morph: f32) {
        if dt > 0.0 && morph > 0.0 {
            for i in 0..self.pos.len() {
                let r = ((self.pos[i][0] - self.pivot[0]).powi(2) + (self.pos[i][1] - self.pivot[1]).powi(2)).sqrt();
                self.tick[i] += dt * p.morph * morph * (1.0 + 5.0 * self.closeness(r).powi(2));
            }
        }
        if pull <= 0.0 || dt <= 0.0 {
            self.vel.iter_mut().for_each(|v| *v = [0.0, 0.0]);
            return;
        }
        let c = self.base_c * pull;
        // Inflow at the rim equals the outflow at the core: rho·v·2πr = rho·c·2π.
        let n_new = self.poisson(self.rho * TAU * c * dt);
        for _ in 0..n_new {
            let depth = self.random() * (c / self.r_max) * dt;
            let ang = self.random() * TAU;
            self.add(self.r_max - depth, ang);
        }
        let mut keep = 0;
        for i in 0..self.pos.len() {
            let rel = [self.pos[i][0] - self.pivot[0], self.pos[i][1] - self.pivot[1]];
            let r = (rel[0] * rel[0] + rel[1] * rel[1]).sqrt().max(1e-6);
            let inward = [-rel[0] / r, -rel[1] / r];
            let side = [-inward[1], inward[0]];
            let speed = (c / r.max(1.0)).min(220.0);
            let v = [(inward[0] + side[0] * p.swirl) * speed, (inward[1] + side[1] * p.swirl) * speed];
            let np = [self.pos[i][0] + v[0] * dt, self.pos[i][1] + v[1] * dt];
            let nr = ((np[0] - self.pivot[0]).powi(2) + (np[1] - self.pivot[1]).powi(2)).sqrt();
            if nr > self.r_kill {
                self.pos[keep] = np;
                self.vel[keep] = v;
                self.seed[keep] = self.seed[i];
                self.uid[keep] = self.uid[i];
                self.tick[keep] = self.tick[i];
                keep += 1;
            }
        }
        self.pos.truncate(keep);
        self.vel.truncate(keep);
        self.seed.truncate(keep);
        self.uid.truncate(keep);
        self.tick.truncate(keep);
    }

    /// A glyph's character: its density band (by distance) plus a re-roll per tick.
    fn glyph(&self, p: &Params, r: f32, i: usize) -> u8 {
        let step = self.tick[i].floor() as i64;
        let idx = ((self.uid[i] as i64).wrapping_mul(7919).wrapping_add(step.wrapping_mul(104_729))).rem_euclid(self.jitter.len() as i64) as usize;
        let jit = self.jitter[idx] - 0.5;
        let place = p.densify * self.closeness(r) + (1.0 - p.densify) * self.seed[i];
        let rank = (place + p.spread * jit).clamp(0.0, 1.0) * (GLYPHS - 1) as f32;
        RAMP[rank.round() as usize]
    }

    /// Lays the glyphs (and streak trails) onto the grid; the strongest glyph wins each cell.
    pub fn points(&self, p: &Params, lay: &Layout, grid: &mut [Option<(u8, f32)>]) {
        let m = p.trail + 1.0;
        let (w_units, h_units) = (self.cols as f32, self.rows as f32 * self.aspect);
        let mut put = |x: f32, y: f32, w: f32, g: u8, grid: &mut [Option<(u8, f32)>]| {
            if w <= 0.02 {
                return;
            }
            let (c, r) = (x.floor(), (y / self.aspect).floor());
            if c < 0.0 || r < 0.0 || c >= lay.cols as f32 || r >= lay.rows as f32 {
                return;
            }
            let cell = &mut grid[r as usize * lay.cols + c as usize];
            if cell.is_none_or(|(_, cw)| w >= cw) {
                *cell = Some((g, w));
            }
        };
        for i in 0..self.pos.len() {
            let [x, y] = self.pos[i];
            if x <= -m || x >= w_units + m || y <= -m || y >= h_units + m {
                continue;
            }
            let r = ((x - self.pivot[0]).powi(2) + (y - self.pivot[1]).powi(2)).sqrt();
            let weight = smooth(self.r_kill, 0.85 * self.r_core, r); // melt into the core
            let [vx, vy] = self.vel[i];
            let speed = (vx * vx + vy * vy).sqrt();
            if speed > p.streak {
                // Fast glyphs turn into streaks and leave a trail, longer the faster they go.
                let unit = [vx / speed, vy / speed];
                let angle = unit[1].atan2(unit[0]);
                let g = STREAK[((angle / (std::f32::consts::PI / 4.0)).round() as i32).rem_euclid(4) as usize];
                let length = p.trail.min(speed / p.streak);
                put(x, y, weight, g, grid);
                for k in 1..(p.trail as i32) {
                    let k = k as f32;
                    let tw = weight * (1.0 - k / length).clamp(0.0, 1.0);
                    put(x - unit[0] * k, y - unit[1] * k, tw, g, grid);
                }
            } else {
                put(x, y, weight, self.glyph(p, r, i), grid);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standin_has_a_core_and_white_paper() {
        let e = Element::standin();
        assert!(e.core_px > 20.0, "{}", e.core_px);
        assert_eq!(e.dark[0], 0.0);
        let (px, py) = e.pivot;
        assert!(e.sample(px, py) > 0.95);
    }

    #[test]
    fn tones_match_darkness() {
        let a = Ascii::new(Element::standin());
        let lay = layout(1280.0, 720.0, &a.element, &a.params);
        assert_eq!(lay.cols, 213);
        assert_eq!(lay.rows, 60);
        let d = Drive { t: 1.0, progress: 0.3, pull: 1.0, ..Default::default() };
        // Far corner: paper.
        let corner = a.cell(&lay, &d, 0, 0, None);
        assert!(corner.bg > 0.99);
        // At the pivot: solid black background.
        let (pc, pr) = (lay.pivot.0 as usize, (lay.pivot.1 / a.params.cell_aspect) as usize);
        let core = a.cell(&lay, &d, pc, pr, None);
        assert!(core.bg < 0.05, "{core:?}");
    }

    #[test]
    fn the_canvas_drains_inward_and_stays_full() {
        let a = Ascii::new(Element::standin());
        let lay = layout(1280.0, 720.0, &a.element, &a.params);
        let mut f = CanvasFlow::new(7);
        f.setup(&a.params, &lay);
        let start = f.len();
        assert!(start > 3000, "{start}");
        for _ in 0..600 {
            f.update(&a.params, 1.0 / 60.0, 1.0, 1.0);
        }
        // Inflow matches outflow: about as many glyphs ten seconds later.
        let later = f.len();
        assert!((later as f32 - start as f32).abs() < start as f32 * 0.15, "{start} → {later}");
        let mut grid = vec![None; lay.cols * lay.rows];
        f.points(&a.params, &lay, &mut grid);
        let filled = grid.iter().filter(|c| c.is_some()).count();
        assert!(filled > lay.cols * lay.rows / 6, "{filled}");
        // Some glyphs near the core are streaks.
        assert!(grid.iter().flatten().any(|(g, _)| STREAK.contains(g)));
    }
}
