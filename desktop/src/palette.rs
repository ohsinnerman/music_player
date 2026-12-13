//! Colours from a cover — the same algorithm as the phone (mobile/src/lib/palette.ts).

use rust_glass::Color;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dominant: Color,
    pub vibrant: Color,
    pub dark: Color,
    pub light: Color,
}

pub const FALLBACK: Palette = Palette {
    dominant: Color::hex(0x2A2A35),
    vibrant: Color::hex(0xFF5A36),
    dark: Color::hex(0x121218),
    light: Color::hex(0xE8E8EE),
};

pub fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

pub fn hsl(h: f32, s: f32, l: f32) -> Color {
    let k = |n: f32| (n + h / 30.0).rem_euclid(12.0);
    let a = s * l.min(1.0 - l);
    let f = |n: f32| l - a * (-1.0f32).max((k(n) - 3.0).min((9.0 - k(n)).min(1.0)));
    Color::rgb(f(0.0), f(8.0), f(4.0))
}

/// RGBA pixels (any size; a ~64 px thumbnail is plenty) → palette.
pub fn compute(rgba: &[u8]) -> Palette {
    let mut buckets: std::collections::HashMap<u16, (u32, u32, u32, u32)> = std::collections::HashMap::new();
    for p in rgba.chunks_exact(4) {
        if p[3] < 128 {
            continue;
        }
        let key = ((p[0] as u16 >> 5) << 6) | ((p[1] as u16 >> 5) << 3) | (p[2] as u16 >> 5);
        let e = buckets.entry(key).or_insert((0, 0, 0, 0));
        e.0 += 1;
        e.1 += p[0] as u32;
        e.2 += p[1] as u32;
        e.3 += p[2] as u32;
    }
    if buckets.is_empty() {
        return FALLBACK;
    }
    let mut groups: Vec<(u32, [f32; 3])> = buckets
        .values()
        .map(|&(n, r, g, b)| (n, [r as f32 / n as f32 / 255.0, g as f32 / n as f32 / 255.0, b as f32 / n as f32 / 255.0]))
        .collect();
    groups.sort_by(|a, b| b.0.cmp(&a.0));
    let dominant = groups[0];
    let (dh, ds, dl) = rgb_to_hsl(dominant.1[0], dominant.1[1], dominant.1[2]);
    let mut best = dominant;
    let mut best_score = -1.0f32;
    for g in &groups {
        let (_, s, l) = rgb_to_hsl(g.1[0], g.1[1], g.1[2]);
        if !(0.18..=0.85).contains(&l) {
            continue;
        }
        let score = s * 1.6 + (1.0 - (l - 0.55).abs()) + (g.0 as f32 / 40.0).min(0.5);
        if score > best_score {
            best_score = score;
            best = *g;
        }
    }
    let (vh, vs, vl) = rgb_to_hsl(best.1[0], best.1[1], best.1[2]);
    Palette {
        dominant: hsl(dh, ds, dl),
        vibrant: hsl(vh, vs.max(0.45), vl.clamp(0.5, 0.66)),
        dark: hsl(dh, ds.min(0.55), dl.min(0.16) * 0.9 + 0.04),
        light: hsl(vh, vs.min(0.35), 0.9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_round_trip() {
        for c in [Color::hex(0xFF5A36), Color::hex(0x3FA7FF), Color::hex(0x7FDB8A)] {
            let [r, g, b, _] = c.to_array();
            let (h, s, l) = rgb_to_hsl(r, g, b);
            let back = hsl(h, s, l).to_array();
            for i in 0..3 {
                assert!((back[i] - [r, g, b][i]).abs() < 0.01);
            }
        }
    }

    #[test]
    fn blue_cover_gives_blue_vibrant() {
        let mut px = Vec::new();
        for i in 0..400 {
            if i % 4 == 0 { px.extend_from_slice(&[20, 30, 60, 255]) } else { px.extend_from_slice(&[40, 110, 240, 255]) }
        }
        let p = compute(&px);
        let [r, g, b, _] = p.vibrant.to_array();
        assert!(b > r && b > g);
    }
}
