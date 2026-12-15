/**
 * "Element": an image as audio-reactive ASCII on white paper — the ATHS design (design.py /
 * design.toml / flow.py), shared with the Windows app (desktop/src/ascii.rs). This file is the
 * part that runs on the JS thread: listening to the music and the canvas flow (particles); the
 * shader (shader.ts) draws the tone-matched glyphs on the GPU.
 */
import { RAMP } from './glyphs';

/** design.toml [params], same names and defaults. */
export const PARAMS = {
  scale: 0.95,
  threshold: 0.02,
  gamma: 1.0,
  cellAspect: 2.0,
  pulse: 0.05,
  ripple: 1.0,
  bleed: 0.6,
  churn: 1.0,
  canvas: true,
  density: 0.35,
  canvasTone: 0.18,
  flow: 1.0,
  travel: 14.0,
  swirl: 0.3,
  streak: 35.0,
  trail: 4,
  surge: 2.0,
  densify: 1.0,
  spread: 0.25,
  morph: 1.5,
  /** Grid columns per 1280 px of width (213 → 6 × 12 cells). */
  columnsPer1280: 213,
};
export type Params = typeof PARAMS;

/** What the image gives the design: size, pivot (centre of the solid core) and core radius, in image px. */
export interface ElementInfo {
  w: number;
  h: number;
  pivot: [number, number];
  corePx: number;
}

export interface Layout {
  cols: number;
  rows: number;
  cellW: number;
  cellH: number;
  /** Element placement in cells. */
  ex: number;
  ey: number;
  ecols: number;
  erows: number;
  /** Flow frame in cell widths (y scaled by the cell aspect). */
  pivot: [number, number];
  core: number;
}

export function layout(areaW: number, areaH: number, el: ElementInfo, p: Params = PARAMS): Layout {
  const cols = Math.max(20, Math.round((areaW / 1280) * p.columnsPer1280));
  const cellW = areaW / cols;
  const cellH = cellW * p.cellAspect;
  const rows = Math.max(10, Math.round(areaH / cellH));
  let erows = Math.min(rows, Math.max(1, Math.round(rows * p.scale)));
  let ecols = Math.max(1, Math.round((erows * p.cellAspect * el.w) / el.h));
  if (ecols > cols) {
    ecols = cols;
    erows = Math.max(1, Math.round((ecols * el.h) / (el.w * p.cellAspect)));
  }
  const ex = (cols - ecols) / 2;
  const ey = (rows - erows) / 2;
  const pxToCells = ecols / el.w;
  return {
    cols,
    rows,
    cellW,
    cellH,
    ex,
    ey,
    ecols,
    erows,
    pivot: [ex + el.pivot[0] * pxToCells, (ey + (el.pivot[1] * erows) / el.h) * p.cellAspect],
    core: el.corePx * pxToCells,
  };
}

/** Image darkness 0..1 with the paper subtracted (white = 0), plus pivot and core. */
export function darkness(rgba: Uint8Array | Float32Array, w: number, h: number): { dark: Float32Array; info: ElementInfo } {
  const scale = rgba instanceof Float32Array ? 1 : 255;
  const dark = new Float32Array(w * h);
  for (let i = 0; i < w * h; i++) {
    const a = rgba[i * 4 + 3]! / scale;
    const lum = (rgba[i * 4]! + rgba[i * 4 + 1]! + rgba[i * 4 + 2]!) / (3 * scale);
    dark[i] = 1 - (lum * a + (1 - a));
  }
  const border: number[] = [];
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) if (x < 8 || y < 8 || x + 8 >= w || y + 8 >= h) border.push(dark[y * w + x]!);
  border.sort((a, b) => a - b);
  const paper = Math.min(0.95, border[Math.floor(border.length * 0.75)] ?? 0);
  let sx = 0;
  let sy = 0;
  let sw = 0;
  let solid = 0;
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const i = y * w + x;
      const d = Math.min(1, Math.max(0, (dark[i]! - paper) / (1 - paper)));
      dark[i] = d;
      const wt = d ** 6;
      sx += x * wt;
      sy += y * wt;
      sw += wt;
      if (d > 0.85) solid++;
    }
  const pivot: [number, number] = sw > 0 ? [sx / sw + 0.5, sy / sw + 0.5] : [w / 2, h / 2];
  return { dark, info: { w, h, pivot, corePx: Math.sqrt(solid / Math.PI) } };
}

/** Follows a signal: fast attack, slower release. */
class Envelope {
  value = 0;
  constructor(
    private attack: number,
    private release: number,
  ) {}
  step(x: number, dt: number) {
    const rate = x > this.value ? this.attack : this.release;
    this.value += (x - this.value) * (1 - Math.exp(-dt * rate));
    return this.value;
  }
}

export interface Drive {
  t: number;
  bass: number;
  level: number;
  highs: number;
  pull: number;
  dt: number;
  /** Up to 6 live ripples: [age, strength] pairs (strength 0 = none). */
  ripples: number[];
}

/** Listening: envelopes, beats (→ ripples, surges). `bands` is the 12-band spectrum. */
export class Listener {
  private bass = new Envelope(30, 6);
  private slow = new Envelope(2, 2);
  private level = new Envelope(10, 2);
  private highs = new Envelope(20, 4);
  private surge = new Envelope(40, 2.5);
  private ripples: [number, number][] = [];
  private lastBeat = -1;
  private lastT: number | null = null;

  step(t: number, level: number, bands: ArrayLike<number>, p: Params = PARAMS): Drive {
    const dt = this.lastT === null ? 1 / 60 : Math.min(0.1, Math.max(1e-3, t - this.lastT));
    this.lastT = t;
    // 24 bands on the desktop = 12 here: bass = first 2, highs = 7..12.
    let b = 0;
    for (let i = 0; i < 2; i++) b += bands[i] ?? 0;
    let hi = 0;
    for (let i = 7; i < 12; i++) hi += bands[i] ?? 0;
    const bass = this.bass.step(b / 2, dt);
    const slow = this.slow.step(bass, dt);
    const lvl = this.level.step(Math.min(1, level * 3), dt);
    const highs = this.highs.step(hi / 5, dt);
    let beat = 0;
    if (bass - slow > 0.12 && t - this.lastBeat > 0.25) {
      this.lastBeat = t;
      beat = Math.min(1, (bass - slow) * 4);
      if (p.ripple > 0) this.ripples.push([t, beat]);
    }
    this.ripples = this.ripples.filter(([s]) => t - s <= 1.2).slice(-6);
    const surge = this.surge.step(beat, dt);
    const ripples: number[] = [];
    for (let i = 0; i < 6; i++) {
      const r = this.ripples[i];
      ripples.push(r ? t - r[0] : 0, r ? r[1] : 0);
    }
    return { t, bass, level: lvl, highs, pull: p.flow * (1 + 1.5 * lvl + p.surge * surge), dt, ripples };
  }
}

/* ───────────── Canvas flow (a port of flow.py) ───────────── */

/** Streak glyph (atlas index) by screen direction (y down): 0° '-', 45° '\', 90° '|', 135° '/'. */
export const STREAK = ['-', '\\', '|', '/'].map((c) => c.charCodeAt(0) - 33);

function smoothstep(e0: number, e1: number, x: number) {
  const t = Math.min(1, Math.max(0, (x - e0) / (e1 - e0)));
  return t * t * (3 - 2 * t);
}

/**
 * The white canvas as ASCII, flowing into the black core. Every glyph is a particle; the field
 * drains toward the core with speed ~ 1/r and new glyphs enter at the rim as fast as they drain.
 * Positions in cell widths; a cell is `aspect` units tall.
 */
export class CanvasFlow {
  private rng: number;
  private jitter: Float32Array;
  private nextUid = 0;
  n = 0;
  private cap = 0;
  private x = new Float32Array(0);
  private y = new Float32Array(0);
  private vx = new Float32Array(0);
  private vy = new Float32Array(0);
  private seed = new Float32Array(0);
  private uid = new Float64Array(0);
  private tick = new Float32Array(0);
  private pivot: [number, number] = [0, 0];
  private rCore = 1;
  private rKill = 0.1;
  private rMax = 10;
  private rho = 0.1;
  private baseC = 1;
  private cols = 1;
  private rows = 1;
  private aspect = 2;
  key = '';

  constructor(seed = 7) {
    this.rng = (seed * 2654435761) >>> 0 || 1;
    this.jitter = new Float32Array(4096);
    for (let i = 0; i < 4096; i++) this.jitter[i] = this.random();
  }

  private random() {
    // xorshift32
    let s = this.rng;
    s ^= s << 13;
    s >>>= 0;
    s ^= s >>> 17;
    s ^= s << 5;
    this.rng = s >>> 0;
    return this.rng / 4294967296;
  }

  private poisson(lambda: number) {
    if (lambda <= 0) return 0;
    if (lambda > 30) {
      const u1 = Math.max(1e-7, this.random());
      const z = Math.sqrt(-2 * Math.log(u1)) * Math.cos(2 * Math.PI * this.random());
      return Math.max(0, Math.round(lambda + z * Math.sqrt(lambda)));
    }
    const l = Math.exp(-lambda);
    let k = 0;
    let p = 1;
    for (;;) {
      p *= this.random();
      if (p <= l) return k;
      k++;
    }
  }

  private grow(n: number) {
    if (n <= this.cap) return;
    const cap = Math.max(n, this.cap * 2, 1024);
    const g32 = (a: Float32Array) => {
      const b = new Float32Array(cap);
      b.set(a.subarray(0, this.n));
      return b;
    };
    this.x = g32(this.x);
    this.y = g32(this.y);
    this.vx = g32(this.vx);
    this.vy = g32(this.vy);
    this.seed = g32(this.seed);
    this.tick = g32(this.tick);
    const u = new Float64Array(cap);
    u.set(this.uid.subarray(0, this.n));
    this.uid = u;
    this.cap = cap;
  }

  setup(lay: Layout, p: Params = PARAMS) {
    this.cols = lay.cols;
    this.rows = lay.rows;
    this.aspect = p.cellAspect;
    this.pivot = lay.pivot;
    this.rCore = Math.max(1, lay.core);
    this.rKill = 0.12 * this.rCore;
    const w = lay.cols;
    const h = lay.rows * this.aspect;
    const corners = [
      [0, 0],
      [w, 0],
      [0, h],
      [w, h],
    ];
    this.rMax = Math.max(...corners.map(([x, y]) => Math.hypot(x! - this.pivot[0], y! - this.pivot[1]))) + 2;
    this.rho = p.density / this.aspect;
    this.baseC = (this.rMax * this.rMax) / (2 * Math.max(0.5, p.travel));
    this.n = 0;
    const n = Math.floor(this.rho * Math.PI * (this.rMax ** 2 - this.rKill ** 2));
    for (let i = 0; i < n; i++) {
      const r = Math.sqrt(this.rKill ** 2 + (this.rMax ** 2 - this.rKill ** 2) * this.random());
      this.add(r, this.random() * 2 * Math.PI);
    }
  }

  private add(r: number, ang: number) {
    this.grow(this.n + 1);
    const i = this.n++;
    this.x[i] = this.pivot[0] + Math.cos(ang) * r;
    this.y[i] = this.pivot[1] + Math.sin(ang) * r;
    this.vx[i] = 0;
    this.vy[i] = 0;
    this.seed[i] = this.random();
    this.uid[i] = this.nextUid++;
    this.tick[i] = this.random();
  }

  /** 0 at the far edge, 1 at the core's rim. */
  private closeness(r: number) {
    return Math.min(1, Math.max(0, (this.rMax - r) / Math.max(1e-3, this.rMax - this.rCore)));
  }

  update(dt: number, pull: number, morph: number, p: Params = PARAMS) {
    if (dt > 0 && morph > 0)
      for (let i = 0; i < this.n; i++) {
        const r = Math.hypot(this.x[i]! - this.pivot[0], this.y[i]! - this.pivot[1]);
        this.tick[i]! += dt * p.morph * morph * (1 + 5 * this.closeness(r) ** 2);
      }
    if (pull <= 0 || dt <= 0) {
      this.vx.fill(0, 0, this.n);
      this.vy.fill(0, 0, this.n);
      return;
    }
    const c = this.baseC * pull;
    const nNew = this.poisson(this.rho * 2 * Math.PI * c * dt);
    for (let k = 0; k < nNew; k++) this.add(this.rMax - this.random() * (c / this.rMax) * dt, this.random() * 2 * Math.PI);
    let keep = 0;
    for (let i = 0; i < this.n; i++) {
      const rx = this.x[i]! - this.pivot[0];
      const ry = this.y[i]! - this.pivot[1];
      const r = Math.max(1e-6, Math.hypot(rx, ry));
      const ix = -rx / r;
      const iy = -ry / r;
      const speed = Math.min(c / Math.max(r, 1), 220);
      const vx = (ix - iy * p.swirl) * speed;
      const vy = (iy + ix * p.swirl) * speed;
      const nx = this.x[i]! + vx * dt;
      const ny = this.y[i]! + vy * dt;
      if (Math.hypot(nx - this.pivot[0], ny - this.pivot[1]) > this.rKill) {
        this.x[keep] = nx;
        this.y[keep] = ny;
        this.vx[keep] = vx;
        this.vy[keep] = vy;
        this.seed[keep] = this.seed[i]!;
        this.uid[keep] = this.uid[i]!;
        this.tick[keep] = this.tick[i]!;
        keep++;
      }
    }
    this.n = keep;
  }

  private glyph(r: number, i: number, p: Params) {
    const step = Math.floor(this.tick[i]!);
    const idx = (((this.uid[i]! * 7919 + step * 104729) % 4096) + 4096) % 4096;
    const jit = this.jitter[idx]! - 0.5;
    const place = p.densify * this.closeness(r) + (1 - p.densify) * this.seed[i]!;
    const rank = Math.min(1, Math.max(0, place + p.spread * jit)) * (RAMP.length - 1);
    return RAMP[Math.round(rank)]!;
  }

  /**
   * Lays the glyphs (and streak trails) onto a cols × rows RGBA grid: R = glyph (255 = none),
   * G = weight × 255. The strongest glyph wins each cell.
   */
  points(out: Uint8Array, p: Params = PARAMS) {
    out.fill(0);
    for (let i = 0; i < this.cols * this.rows; i++) {
      out[i * 4] = 255;
      out[i * 4 + 3] = 255;
    }
    const m = p.trail + 1;
    const W = this.cols;
    const H = this.rows * this.aspect;
    const put = (x: number, y: number, w: number, g: number) => {
      if (w <= 0.02) return;
      const c = Math.floor(x);
      const r = Math.floor(y / this.aspect);
      if (c < 0 || r < 0 || c >= this.cols || r >= this.rows) return;
      const o = (r * this.cols + c) * 4;
      const wb = Math.round(w * 255);
      if (out[o] === 255 || wb >= out[o + 1]!) {
        out[o] = g;
        out[o + 1] = wb;
      }
    };
    for (let i = 0; i < this.n; i++) {
      const x = this.x[i]!;
      const y = this.y[i]!;
      if (x <= -m || x >= W + m || y <= -m || y >= H + m) continue;
      const r = Math.hypot(x - this.pivot[0], y - this.pivot[1]);
      const weight = smoothstep(this.rKill, 0.85 * this.rCore, r);
      const vx = this.vx[i]!;
      const vy = this.vy[i]!;
      const speed = Math.hypot(vx, vy);
      if (speed > p.streak) {
        const ux = vx / speed;
        const uy = vy / speed;
        const g = STREAK[(((Math.round(Math.atan2(uy, ux) / (Math.PI / 4)) % 4) + 4) % 4)]!;
        const length = Math.min(p.trail, speed / p.streak);
        put(x, y, weight, g);
        for (let k = 1; k < p.trail; k++) put(x - ux * k, y - uy * k, weight * Math.min(1, Math.max(0, 1 - k / length)), g);
      } else put(x, y, weight, this.glyph(r, i, p));
    }
  }
}
