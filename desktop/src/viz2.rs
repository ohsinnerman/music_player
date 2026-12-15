//! More visualizer scenes, next to the braille-dot "Currents" (viz.rs). All take their colours
//! from the playing song's cover and move with the music; the player swipes between them.
//!
//! - Drift: a slow, grainy field of colour folding over itself (domain-warped noise), breathing
//!   with the bass; kicks send a soft ripple through it.
//! - Halo: the spectrum bent into a ring of light, with shockwaves on kicks and sparks orbiting.

use rust_glass::Painter;
use rust_glass::prelude::*;

use crate::viz::{Frame, VizColors};

pub const STYLES: [&str; 4] = ["Currents", "Drift", "Halo", "Element"];

/* ───────────── Noise ───────────── */

#[inline]
fn hash(x: i32, y: i32, s: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ s.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_215.0
}

#[inline]
fn noise(x: f32, y: f32, s: u32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (xf, yf) = (x - x.floor(), y - y.floor());
    let (u, v) = (xf * xf * (3.0 - 2.0 * xf), yf * yf * (3.0 - 2.0 * yf));
    let a = hash(xi, yi, s);
    let b = hash(xi + 1, yi, s);
    let c = hash(xi, yi + 1, s);
    let d = hash(xi + 1, yi + 1, s);
    a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v
}

#[inline]
fn fbm(mut x: f32, mut y: f32, s: u32) -> f32 {
    let mut v = 0.0;
    let mut a = 0.5;
    for o in 0..4 {
        v += a * noise(x, y, s + o);
        x = x * 2.03 + 17.1;
        y = y * 2.03 - 9.7;
        a *= 0.5;
    }
    v
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn col(c: [f32; 3], a: f32) -> Color {
    Color::rgba(c[0], c[1], c[2], a)
}

/* ───────────── State shared by the scenes ───────────── */

struct Ripple {
    born: f32,
    strength: f32,
}

struct Spark {
    angle: f32,
    radius: f32,
    speed: f32,
    born: f32,
    life: f32,
    size: f32,
}

pub struct Scenes {
    image: Option<ImageId>,
    buf: Vec<u8>,
    w: usize,
    h: usize,
    ripples: Vec<Ripple>,
    sparks: Vec<Spark>,
    last_kick: f32,
    smooth: [f32; 24],
    level: f32,
    seed: u32,
}

impl Default for Scenes {
    fn default() -> Self {
        Scenes { image: None, buf: Vec::new(), w: 0, h: 0, ripples: vec![], sparks: vec![], last_kick: 0.0, smooth: [0.0; 24], level: 0.0, seed: 1 }
    }
}

impl Scenes {
    /// Once per frame, before drawing: onsets, smoothing, particles.
    pub fn step(&mut self, t: f32, f: &Frame) {
        let onset = f.kick > self.last_kick + 0.25 && f.kick > 0.5;
        self.last_kick = f.kick;
        for (s, b) in self.smooth.iter_mut().zip(f.bands.iter()) {
            *s += (b - *s) * if *b > *s { 0.55 } else { 0.18 };
        }
        self.level += (f.level - self.level) * 0.2;
        if onset {
            self.ripples.push(Ripple { born: t, strength: f.kick });
            for _ in 0..(6.0 + 10.0 * f.kick) as usize {
                self.seed = self.seed.wrapping_add(1);
                let r = |k: u32| hash(self.seed as i32, k as i32, 77);
                self.sparks.push(Spark {
                    angle: r(1) * std::f32::consts::TAU,
                    radius: 0.9 + 0.3 * r(2),
                    speed: (0.25 + 0.9 * r(3)) * if r(4) > 0.5 { 1.0 } else { -1.0 },
                    born: t,
                    life: 1.2 + 1.6 * r(5),
                    size: 1.5 + 2.5 * r(6),
                });
            }
        }
        self.ripples.retain(|r| t - r.born < 2.2);
        self.sparks.retain(|s| t - s.born < s.life);
        if self.sparks.len() > 400 {
            let n = self.sparks.len() - 400;
            self.sparks.drain(..n);
        }
    }

    /// Drift renders into a texture on the CPU; call before painting with the area's size.
    pub fn prepare_drift(&mut self, ctx: &mut Context, area: Rect, t: f32, f: &Frame, c: &VizColors) {
        // ~3.4 screen px per texel: soft shapes, visible grain.
        let w = ((area.width() / 3.4) as usize).clamp(64, 480);
        let h = ((area.height() / 3.4) as usize).clamp(36, 300);
        if (w, h) != (self.w, self.h) {
            self.w = w;
            self.h = h;
            self.buf = vec![0; w * h * 4];
        }
        let bass = f.bass;
        let level = self.level;
        let slow = t * 0.045;
        let aspect = w as f32 / h as f32;
        let ripples: Vec<(f32, f32)> = self.ripples.iter().map(|r| ((t - r.born) * 0.55, r.strength)).collect();
        let grain_seed = (t * 30.0) as u32;
        let deep = c.deep;
        let field = c.field;
        let hot = c.hot;
        let trail = c.trail;
        let rows_per = h.div_ceil(4).max(1);
        std::thread::scope(|sc| {
            for (chunk_i, chunk) in self.buf.chunks_mut(w * 4 * rows_per).enumerate() {
                let ripples = &ripples;
                sc.spawn(move || {
                    for (ry, row) in chunk.chunks_mut(w * 4).enumerate() {
                        let y = chunk_i * rows_per + ry;
                        let v = y as f32 / h as f32;
                        for x in 0..w {
                            let u = x as f32 / w as f32;
                            let (px, py) = (u * aspect * 1.6, v * 1.6);
                            // Two layers of warping make the folds.
                            let qx = fbm(px + slow, py - slow * 0.7, 3);
                            let qy = fbm(px - 4.3 - slow * 0.6, py + 1.7 + slow, 11);
                            let warp = 1.6 + 0.9 * bass;
                            let mut n = fbm(px + warp * qx + slow * 0.4, py + warp * qy, 23);
                            // Kicks: soft rings from the centre.
                            let (dx, dy) = ((u - 0.5) * aspect, v - 0.5);
                            let d = (dx * dx + dy * dy).sqrt();
                            for (age, s) in ripples {
                                let e = (d - age).abs();
                                n += s * 0.22 * (-e * e * 260.0).exp() * (1.0 - age / 1.2).max(0.0);
                            }
                            // Colour: deep → field → hot, with a thin bright crest.
                            let k = ((n - 0.32) * 2.4).clamp(0.0, 1.0);
                            let mut rgb = if k < 0.55 { mix(deep, field, k / 0.55) } else { mix(field, hot, (k - 0.55) / 0.45) };
                            let crest = (1.0 - ((n - 0.62).abs() * 22.0)).max(0.0) * (0.35 + 0.65 * level);
                            rgb = mix(rgb, trail, crest * 0.7);
                            let vign = (1.0 - d * 1.05).clamp(0.25, 1.0);
                            let bright = (0.55 + 0.6 * level + 0.25 * bass) * vign;
                            // Film grain.
                            let g = (hash(x as i32, y as i32, grain_seed) - 0.5) * 0.16;
                            let o = x * 4;
                            for ch in 0..3 {
                                row[o + ch] = ((rgb[ch] * bright + g).clamp(0.0, 1.0) * 255.0) as u8;
                            }
                            row[o + 3] = 255;
                        }
                    }
                });
            }
        });
        if let Some(old) = self.image.take() {
            ctx.remove_image(old);
        }
        self.image = Some(ctx.add_image(w as u32, h as u32, self.buf.clone()));
    }

    pub fn draw_drift(&self, p: &mut Painter, area: Rect) {
        p.fill(area, 0.0, Color::BLACK);
        if let Some(id) = self.image {
            p.image(area, 0.0, id, rect(0.0, 0.0, 1.0, 1.0), Color::WHITE);
        }
    }

    pub fn draw_halo(&self, p: &mut Painter, area: Rect, t: f32, f: &Frame, c: &VizColors) {
        p.fill(area, 0.0, col([c.deep[0] * 0.35, c.deep[1] * 0.35, c.deep[2] * 0.35], 1.0));
        let centre = area.center() + vec2(0.0, -area.height() * 0.02);
        let base = area.width().min(area.height()) * 0.17 * (1.0 + 0.06 * f.bass + 0.05 * f.kick);
        // Glow behind the ring.
        for i in 0..6 {
            let r = base * (1.9 - i as f32 * 0.16);
            let a = 0.035 + 0.05 * self.level;
            p.fill(Rect::from_center_size(centre, vec2(r * 2.0, r * 2.0)), Corner::Capsule, col(mix(c.deep, c.field, 0.4 + i as f32 * 0.08), a));
        }
        // Shockwaves.
        for rp in &self.ripples {
            let age = t - rp.born;
            let r = base * (1.05 + age * 1.8);
            let a = (1.0 - age / 2.2).max(0.0).powi(2) * rp.strength * 0.7;
            p.arc(centre, r, 2.0 + 3.0 * rp.strength * (1.0 - age / 2.2).max(0.0), 0.0, std::f32::consts::TAU, col(c.hot, a), col(c.trail, a));
        }
        // The spectrum as rays: 24 bands mirrored and interpolated to 120 rays.
        let n = 120;
        let rot = t * 0.06;
        for i in 0..n {
            let half = n / 2;
            let k = if i < half { i } else { n - 1 - i };
            let pos = k as f32 / half as f32 * 23.0;
            let (j, fr) = (pos.floor() as usize, pos.fract());
            let v = self.smooth[j.min(23)] * (1.0 - fr) + self.smooth[(j + 1).min(23)] * fr;
            let ang = rot + i as f32 / n as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let dir = vec2(ang.cos(), ang.sin());
            let len = base * (0.05 + 0.75 * v.powf(0.8));
            let a = centre + dir * (base * 1.04);
            let b = centre + dir * (base * 1.04 + len);
            let tint = mix(c.field, c.hot, (v * 1.3).min(1.0));
            p.line(a, b, (base * 0.028).max(2.0), col(tint, 0.55 + 0.45 * v));
            if v > 0.55 {
                p.fill(Rect::from_center_size(b, vec2(5.0, 5.0)), Corner::Capsule, col(c.trail, (v - 0.55) * 2.0));
            }
        }
        // The ring itself.
        p.arc(centre, base, 3.0 + 3.0 * f.kick, 0.0, std::f32::consts::TAU, col(c.trail, 0.9), col(c.field, 0.9));
        p.fill(Rect::from_center_size(centre, vec2(base * 1.6, base * 1.6)), Corner::Capsule, col(c.deep, 0.55));
        // A soft core that swells with the bass.
        let core = base * (0.22 + 0.3 * f.bass + 0.15 * f.kick);
        for i in 0..5 {
            let r = core * (1.0 - i as f32 * 0.18);
            p.fill(Rect::from_center_size(centre, vec2(r * 2.0, r * 2.0)), Corner::Capsule, col(mix(c.hot, c.trail, i as f32 / 5.0), 0.06 + 0.1 * self.level));
        }
        // Sparks thrown off by kicks.
        for s in &self.sparks {
            let age = t - s.born;
            let life = age / s.life;
            let ang = s.angle + s.speed * age;
            let r = base * (s.radius + 0.9 * life);
            let pt = centre + vec2(ang.cos(), ang.sin()) * r;
            let a = (1.0 - life).max(0.0);
            p.fill(Rect::from_center_size(pt, vec2(s.size, s.size)), Corner::Capsule, col(mix(c.trail, c.hot, life), a));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_bounded_and_smooth() {
        for i in 0..200 {
            let x = i as f32 * 0.137;
            let v = fbm(x, x * 0.7, 3);
            assert!((0.0..=1.0).contains(&v));
            let d = (fbm(x + 0.001, x * 0.7, 3) - v).abs();
            assert!(d < 0.02, "{d}");
        }
    }

    #[test]
    fn kicks_make_ripples_and_sparks() {
        let mut s = Scenes::default();
        let mut f = Frame::default();
        s.step(0.0, &f);
        f.kick = 0.9;
        s.step(0.02, &f);
        assert_eq!(s.ripples.len(), 1);
        assert!(!s.sparks.is_empty());
        s.step(5.0, &Frame::default());
        assert!(s.ripples.is_empty() && s.sparks.is_empty());
    }
}
