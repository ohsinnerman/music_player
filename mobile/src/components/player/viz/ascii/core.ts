/**
 * "Element": the ATHS visualizer — an exact port of design.py / flow.py / design.toml following
 * PORTING.md (section numbers below refer to it), shared maths with the Windows app
 * (desktop/src/ascii.rs).
 *
 * The phone shows the design in a 9:16 frame: the same 1:2 cells at the same size relative to the
 * frame's short side as the 16:9 original (120 columns × 106 rows instead of 213 × 60). Everything
 * is in cell units, so the design is unchanged.
 *
 * This file is the part that runs on the JS thread: the image preparation, the glyph tables,
 * listening (envelopes, beats, ripples) and the canvas particles. The shader (shader.ts) does the
 * per-cell element sampling and tone matching, and composites the glyphs.
 */

/** Printable ASCII 33..126; glyph i = chr(33 + i). */
export const GLYPHS = 94;
/** A blank cell. */
export const SPACE = 255;
export const LEVELS = 96;
export const ASPECT = 2;
/** The 9:16 grid: 120 columns (720 px / 6 px cells), 106 rows. */
export const GRID_9_16 = { cols: 120, rows: 106 };
/** Mask sizes there are atlases for (cell width; height is twice that). */
export const MASK_SIZES = [6, 9, 12] as const;
export const ATLAS_COLS = 16;

/** design.toml [params], same names and values. */
export const PARAMS = {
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
  seed: 7,
};
export type Params = typeof PARAMS;

/* ───────────── Random numbers (§2: any good seeded PRNG, same distributions) ───────────── */

/** xoshiro128** seeded through splitmix32; doubles from 53 random bits. */
export class Rng {
  private s = new Uint32Array(4);
  constructor(seed: number) {
    let z = seed >>> 0;
    for (let i = 0; i < 4; i++) {
      z = (z + 0x9e3779b9) >>> 0;
      let x = z;
      x = Math.imul(x ^ (x >>> 16), 0x85ebca6b) >>> 0;
      x = Math.imul(x ^ (x >>> 13), 0xc2b2ae35) >>> 0;
      this.s[i] = (x ^ (x >>> 16)) >>> 0;
    }
  }
  private next() {
    const s = this.s;
    const r = Math.imul(rotl(Math.imul(s[1]!, 5), 7), 9) >>> 0;
    const t = (s[1]! << 9) >>> 0;
    s[2]! ^= s[0]!;
    s[3]! ^= s[1]!;
    s[1]! ^= s[2]!;
    s[0]! ^= s[3]!;
    s[2]! ^= t;
    s[3] = rotl(s[3]!, 11);
    return r;
  }
  /** Uniform [0, 1). */
  random() {
    return ((this.next() >>> 5) * 67108864 + (this.next() >>> 6)) / 9007199254740992;
  }
  uniform(lo: number, hi: number) {
    return lo + (hi - lo) * this.random();
  }
  below(n: number) {
    return Math.min(n - 1, Math.floor(this.random() * n));
  }
  /** Poisson(λ), exactly: a sum of Poisson draws of at most λ = 30 each (Knuth). */
  poisson(lambda: number) {
    let left = Math.max(0, lambda);
    let n = 0;
    while (left > 0) {
      const l = Math.min(30, left);
      left -= l;
      const limit = Math.exp(-l);
      let p = 1;
      for (;;) {
        p *= this.random();
        if (p <= limit) break;
        n++;
      }
    }
    return n;
  }
}

function rotl(x: number, k: number) {
  return ((x << k) | (x >>> (32 - k))) >>> 0;
}

/** numpy-style round half to even. */
export function roundEven(x: number) {
  const r = Math.round(x);
  return Math.abs(x % 1) === 0.5 && r % 2 !== 0 ? r - 1 : r;
}

/* ───────────── Glyphs (§4.3, §7.4, §8.6) ───────────── */

/** Top-left pixel of glyph i in an atlas of cw × 2cw masks (1-px gutters). */
export function slot(i: number, cw: number) {
  const ch = cw * 2;
  return [(i % ATLAS_COLS) * (cw + 2) + 1, Math.floor(i / ATLAS_COLS) * (ch + 2) + 1] as const;
}

/** Coverage of each glyph, measured from the atlas's alpha (RGBA, width `aw`). */
export function coverage(rgba: ArrayLike<number>, aw: number, cw: number) {
  const ch = cw * 2;
  const cov = new Float64Array(GLYPHS);
  for (let i = 0; i < GLYPHS; i++) {
    const [x0, y0] = slot(i, cw);
    let sum = 0;
    for (let y = 0; y < ch; y++) for (let x = 0; x < cw; x++) sum += rgba[((y0 + y) * aw + x0 + x) * 4 + 3]!;
    cov[i] = sum / (cw * ch * 255);
  }
  return cov;
}

/** Per tone level, the `variants` glyphs closest in coverage (ties in charset order). Level 0 is blank. */
export function buildLut(cov: Float64Array, variants: number) {
  let max = 0;
  for (const c of cov) max = Math.max(max, c);
  const chars = new Uint8Array(LEVELS * variants).fill(SPACE);
  const covs = new Float64Array(LEVELS * variants);
  const order = Array.from({ length: GLYPHS }, (_, i) => i);
  for (let k = 1; k < LEVELS; k++) {
    const target = Math.min(k / (LEVELS - 1), max);
    order.sort((a, b) => Math.abs(cov[a]! - target) - Math.abs(cov[b]! - target) || a - b);
    for (let v = 0; v < variants; v++) {
      chars[k * variants + v] = order[v]!;
      covs[k * variants + v] = cov[order[v]!]!;
    }
  }
  return { chars, covs };
}

/** The charset sorted lightest → densest (ties in charset order). */
export function ramp(cov: Float64Array) {
  return Uint8Array.from(Array.from({ length: GLYPHS }, (_, i) => i).sort((a, b) => cov[a]! - cov[b]! || a - b));
}

/* ───────────── The image (§6) ───────────── */

export interface Source {
  w: number;
  h: number;
  /** Darkness 0..1, paper subtracted. */
  dark: Float64Array;
}

/** numpy's default (linear) percentile. */
function percentile(v: Float64Array, q: number) {
  const s = Float64Array.from(v).sort();
  const pos = (q / 100) * (s.length - 1);
  const lo = Math.floor(pos);
  const hi = Math.min(lo + 1, s.length - 1);
  return s[lo]! + (s[hi]! - s[lo]!) * (pos - lo);
}

/** RGBA pixels (unpremultiplied) → darkness with the paper subtracted (§6.1). */
export function loadDarkness(rgba: ArrayLike<number>, w: number, h: number): Source {
  const dark = new Float64Array(w * h);
  for (let i = 0; i < w * h; i++) {
    const lum = (rgba[i * 4]! + rgba[i * 4 + 1]! + rgba[i * 4 + 2]!) / 3 / 255;
    const a = rgba[i * 4 + 3]! / 255;
    dark[i] = 1 - (lum * a + (1 - a));
  }
  const b = Math.min(8, w, h);
  const border: number[] = [];
  for (const y of [...Array(b).keys(), ...Array.from({ length: b }, (_, i) => h - b + i)])
    for (let x = 0; x < w; x++) border.push(dark[y * w + x]!);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < b; x++) border.push(dark[y * w + x]!);
    for (let x = w - b; x < w; x++) border.push(dark[y * w + x]!);
  }
  const paper = percentile(Float64Array.from(border), 75);
  for (let i = 0; i < dark.length; i++) dark[i] = Math.min(1, Math.max(0, (dark[i]! - paper) / (1 - paper)));
  return { w, h, dark };
}

/** Centre of the solid core: weights = darkness⁶, integer pixel indices (§6.2). */
export function pivotOf(s: Source): [number, number] {
  let sx = 0;
  let sy = 0;
  let sw = 0;
  for (let y = 0; y < s.h; y++)
    for (let x = 0; x < s.w; x++) {
      const wgt = s.dark[y * s.w + x]! ** 6;
      sx += x * wgt;
      sy += y * wgt;
      sw += wgt;
    }
  return sw > 0 ? [sx / sw, sy / sw] : [s.w / 2, s.h / 2];
}

/** Area-average downscale (§6.4). */
export function resample(s: Source, rows: number, cols: number) {
  rows = Math.min(rows, s.h);
  cols = Math.min(cols, s.w);
  const edges = (n: number, k: number) => {
    const step = n / k;
    return Array.from({ length: k + 1 }, (_, i) => (i === k ? n : Math.floor(i * step)));
  };
  const ys = edges(s.h, rows);
  const xs = edges(s.w, cols);
  const out = new Float64Array(rows * cols);
  for (let r = 0; r < rows; r++)
    for (let c = 0; c < cols; c++) {
      let sum = 0;
      for (let y = ys[r]!; y < ys[r + 1]!; y++) for (let x = xs[c]!; x < xs[c + 1]!; x++) sum += s.dark[y * s.w + x]!;
      out[r * cols + c] = sum / ((ys[r + 1]! - ys[r]!) * (xs[c + 1]! - xs[c]!));
    }
  return { map: out, w: cols, h: rows };
}

/** Samples a map at float pixel coords; pixel i covers [i, i + 1), outside is 0 (§6.6). */
export function sampleBilinear(m: Float64Array, w: number, h: number, x: number, y: number) {
  const p = (xi: number, yi: number) => (xi === 0 || yi === 0 || xi > w || yi > h ? 0 : m[(yi - 1) * w + xi - 1]!);
  x = Math.min(w + 1, Math.max(0, x + 0.5));
  y = Math.min(h + 1, Math.max(0, y + 0.5));
  const x0 = Math.min(Math.floor(x), w);
  const y0 = Math.min(Math.floor(y), h);
  const fx = x - x0;
  const fy = y - y0;
  const top = p(x0, y0) * (1 - fx) + p(x0 + 1, y0) * fx;
  const bot = p(x0, y0 + 1) * (1 - fx) + p(x0 + 1, y0 + 1) * fx;
  return top * (1 - fy) + bot * fy;
}

/** Where the element sits on a cols × rows grid, and the flow's frame (§6.3–6.5, §8.3). */
export interface Layout {
  cols: number;
  rows: number;
  rowsE: number;
  colsE: number;
  x0: number;
  y0: number;
  map: Float64Array;
  mapW: number;
  mapH: number;
  mapScale: [number, number];
  pivot: [number, number];
  imgW: number;
  imgH: number;
  imgDiag: number;
  /** Flow pivot (units) and core radius. */
  pivotC: [number, number];
  rCore: number;
}

export function layout(s: Source, cols: number, rows: number, p: Params = PARAMS): Layout {
  let rowsE = Math.max(1, Math.min(rows, roundEven(rows * p.scale)));
  let colsE = Math.max(1, roundEven((rowsE * ASPECT * s.w) / s.h));
  if (colsE > cols) {
    colsE = cols;
    rowsE = Math.max(1, roundEven((colsE * s.h) / (s.w * ASPECT)));
  }
  const x0 = (cols - colsE) / 2;
  const y0 = (rows - rowsE) / 2;
  const { map, w: mapW, h: mapH } = resample(s, rowsE * 2, colsE * 2);
  const pivot = pivotOf(s);
  const pxToCells = colsE / s.w;
  let core = 0;
  for (const d of s.dark) if (d > 0.85) core++;
  return {
    cols,
    rows,
    rowsE,
    colsE,
    x0,
    y0,
    map,
    mapW,
    mapH,
    mapScale: [mapW / s.w, mapH / s.h],
    pivot,
    imgW: s.w,
    imgH: s.h,
    imgDiag: Math.hypot(s.w, s.h),
    pivotC: [x0 + pivot[0] * pxToCells, (y0 + (pivot[1] * rowsE) / s.h) * ASPECT],
    rCore: Math.sqrt(core / Math.PI) * pxToCells,
  };
}

/* ───────────── Listening (§5.4–5.5, §7.2) ───────────── */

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

export interface Heard {
  bass: number;
  level: number;
  highs: number;
  beat: number;
}

export const MAX_RIPPLES = 8;

export class Listener {
  private bass = new Envelope(30, 6);
  private slow = new Envelope(2, 2);
  private lvl = new Envelope(10, 2);
  private highs = new Envelope(20, 4);
  private surgeEnv = new Envelope(40, 2.5);
  ripples: [number, number][] = [];
  private lastBeat = -1;

  /** `spec` = 32 bands (or null for no sound), `level` = RMS. */
  step(t: number, dt: number, spec: ArrayLike<number> | null, level: number, p: Params = PARAMS): Heard {
    dt = Math.max(dt, 1e-3);
    let b = 0;
    let hi = 0;
    if (spec) {
      for (let i = 0; i < 5; i++) b += spec[i]!;
      for (let i = 18; i < 32; i++) hi += spec[i]!;
    }
    const bass = this.bass.step(b / 5, dt);
    const slow = this.slow.step(bass, dt);
    const lvl = this.lvl.step(Math.min(1, (spec ? level : 0) * 3), dt);
    const highs = this.highs.step(hi / 14, dt);
    let beat = 0;
    if (bass - slow > 0.12 && t - this.lastBeat > 0.25) {
      this.lastBeat = t;
      beat = Math.min(1, (bass - slow) * 4);
      if (p.ripple > 0) this.ripples.push([t, beat]);
    }
    return { bass, level: lvl, highs, beat };
  }

  /** The canvas pull this frame (§8.5); `dt` is the flow's (≤ 0.1 s). */
  pull(beat: number, dt: number, level: number, p: Params = PARAMS) {
    const surge = this.surgeEnv.step(beat, Math.max(dt, 1e-3));
    return p.flow * (1 + 1.5 * level + p.surge * surge);
  }

  /** Live shockwaves as (ring radius, amplitude) in image px, padded to MAX_RIPPLES (§7.2). */
  rings(t: number, imgDiag: number, p: Params = PARAMS): number[] {
    const life = 1.2;
    this.ripples = this.ripples.filter(([s]) => t - s <= life);
    const out: number[] = [];
    for (const [start, strength] of this.ripples.slice(-MAX_RIPPLES)) {
      const age = t - start;
      out.push(0.9 * imgDiag * age, 0.05 * imgDiag * p.ripple * strength * (1 - age / life) ** 2);
    }
    while (out.length < MAX_RIPPLES * 2) out.push(0, 0);
    return out;
  }
}

/* ───────────── The canvas flow (flow.py, §8) ───────────── */

/** Streak glyph by screen direction (y down): 0° '-', 45° '\', 90° '|', 135° '/'. */
export const STREAK = ['-', '\\', '|', '/'].map((c) => c.charCodeAt(0) - 33);

function smoothstep(e0: number, e1: number, x: number) {
  const t = Math.min(1, Math.max(0, (x - e0) / (e1 - e0)));
  return t * t * (3 - 2 * t);
}

/** Every canvas glyph is a particle draining into the core. Units: 1 = a cell width. */
export class CanvasFlow {
  n = 0;
  private cap = 0;
  private x = new Float64Array(0);
  private y = new Float64Array(0);
  private vx = new Float64Array(0);
  private vy = new Float64Array(0);
  private seed = new Float64Array(0);
  private uid = new Float64Array(0);
  private tick = new Float64Array(0);
  private jitter: Float64Array;
  private nextUid = 0;
  ramp: Uint8Array = Uint8Array.from({ length: GLYPHS }, (_, i) => i);
  private cols = 1;
  private rows = 1;
  pivot: [number, number] = [0, 0];
  rCore = 1;
  rKill = 0.12;
  rMax = 1;
  private rho = 0;
  baseC = 1;

  constructor(rng: Rng) {
    this.jitter = Float64Array.from({ length: 4096 }, () => rng.random());
  }

  private grow(n: number) {
    if (n <= this.cap) return;
    const cap = Math.max(n, this.cap * 2, 1024);
    const g = (a: Float64Array) => {
      const b = new Float64Array(cap);
      b.set(a.subarray(0, this.n));
      return b;
    };
    this.x = g(this.x);
    this.y = g(this.y);
    this.vx = g(this.vx);
    this.vy = g(this.vy);
    this.seed = g(this.seed);
    this.uid = g(this.uid);
    this.tick = g(this.tick);
    this.cap = cap;
  }

  setup(rng: Rng, lay: Layout, p: Params = PARAMS) {
    this.cols = lay.cols;
    this.rows = lay.rows;
    this.pivot = lay.pivotC;
    this.rCore = Math.max(1, lay.rCore);
    this.rKill = 0.12 * this.rCore;
    const w = lay.cols;
    const h = lay.rows * ASPECT;
    const [px, py] = this.pivot;
    this.rMax = Math.max(Math.hypot(-px, -py), Math.hypot(w - px, -py), Math.hypot(-px, h - py), Math.hypot(w - px, h - py)) + 2;
    this.rho = p.density / ASPECT;
    this.baseC = this.rMax ** 2 / (2 * Math.max(0.5, p.travel));
    this.n = 0;
    const n = Math.floor(this.rho * Math.PI * (this.rMax ** 2 - this.rKill ** 2));
    const r = Array.from({ length: n }, () => Math.sqrt(rng.uniform(this.rKill ** 2, this.rMax ** 2)));
    const ang = Array.from({ length: n }, () => rng.uniform(0, 2 * Math.PI));
    this.add(rng, r, ang);
  }

  private add(rng: Rng, r: number[], ang: number[]) {
    const m = r.length;
    this.grow(this.n + m);
    const base = this.n;
    for (let k = 0; k < m; k++) {
      this.x[base + k] = this.pivot[0] + Math.cos(ang[k]!) * r[k]!;
      this.y[base + k] = this.pivot[1] + Math.sin(ang[k]!) * r[k]!;
      this.vx[base + k] = 0;
      this.vy[base + k] = 0;
    }
    for (let k = 0; k < m; k++) this.seed[base + k] = rng.random();
    for (let k = 0; k < m; k++) this.uid[base + k] = this.nextUid++;
    for (let k = 0; k < m; k++) this.tick[base + k] = rng.random();
    this.n += m;
  }

  /** 0 at the rim, 1 at the core's edge. */
  private closeness(r: number) {
    return Math.min(1, Math.max(0, (this.rMax - r) / (this.rMax - this.rCore)));
  }

  /** Advances the drain (§8.5). */
  update(rng: Rng, dt: number, pull: number, morph: number, p: Params = PARAMS) {
    const [px, py] = this.pivot;
    if (dt > 0 && morph > 0)
      for (let i = 0; i < this.n; i++) {
        const r = Math.hypot(this.x[i]! - px, this.y[i]! - py);
        this.tick[i]! += dt * p.morph * morph * (1 + 5 * this.closeness(r) ** 2);
      }
    if (pull <= 0 || dt <= 0) {
      this.vx.fill(0, 0, this.n);
      this.vy.fill(0, 0, this.n);
      return;
    }
    const c = this.baseC * pull;
    const nNew = rng.poisson(this.rho * 2 * Math.PI * c * dt);
    if (nNew > 0) {
      const r = Array.from({ length: nNew }, () => this.rMax - rng.uniform(0, 1) * (c / this.rMax) * dt);
      const ang = Array.from({ length: nNew }, () => rng.uniform(0, 2 * Math.PI));
      this.add(rng, r, ang);
    }
    const swirl = p.swirl;
    let keep = 0;
    for (let i = 0; i < this.n; i++) {
      const rx = this.x[i]! - px;
      const ry = this.y[i]! - py;
      const r = Math.max(Math.hypot(rx, ry), 1e-6);
      const ix = -rx / r;
      const iy = -ry / r;
      const speed = Math.min(c / Math.max(r, 1), 220);
      const vx = (ix - iy * swirl) * speed;
      const vy = (iy + ix * swirl) * speed;
      const nx = this.x[i]! + vx * dt;
      const ny = this.y[i]! + vy * dt;
      if (Math.hypot(nx - px, ny - py) > this.rKill) {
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

  /** Density band by distance plus a re-roll per morph tick (§8.6). */
  private glyph(r: number, i: number, p: Params) {
    const step = Math.floor(this.tick[i]!);
    // (uid·7919 + step·104729) mod 4096, exact for any size (BigInt-free: reduce the factors first)
    const idx = ((((this.uid[i]! % 4096) * 7919) % 4096) + (((step % 4096) + 4096) % 4096) * (104729 % 4096)) % 4096;
    const jit = this.jitter[idx]! - 0.5;
    const place = p.densify * this.closeness(r) + (1 - p.densify) * this.seed[i]!;
    const rank = Math.min(1, Math.max(0, place + p.spread * jit)) * (GLYPHS - 1);
    return this.ramp[roundEven(rank)]!;
  }

  /**
   * Lays the glyphs and trails onto a cols × rows grid (§8.7): `chars` (SPACE = none) and
   * `weight`. The strongest wins a cell; on a tie the later (heads first, then trails).
   */
  points(chars: Uint8Array, weight: Float64Array, p: Params = PARAMS) {
    chars.fill(SPACE);
    weight.fill(0);
    const trail = Math.max(1, p.trail);
    const m = trail + 1;
    const W = this.cols;
    const H = this.rows * ASPECT;
    const [px, py] = this.pivot;
    const put = (x: number, y: number, w: number, g: number) => {
      if (w <= 0.02) return;
      const c = Math.floor(x);
      const r = Math.floor(y / ASPECT);
      if (c < 0 || r < 0 || c >= this.cols || r >= this.rows) return;
      const o = r * this.cols + c;
      if (w >= weight[o]!) {
        weight[o] = w;
        chars[o] = g;
      }
    };
    const streaks: number[] = [];
    for (let i = 0; i < this.n; i++) {
      const x = this.x[i]!;
      const y = this.y[i]!;
      if (!(x > -m && x < W + m && y > -m && y < H + m)) continue;
      const r = Math.hypot(x - px, y - py);
      const w = smoothstep(this.rKill, 0.85 * this.rCore, r);
      const speed = Math.hypot(this.vx[i]!, this.vy[i]!);
      let head = this.glyph(r, i, p);
      if (speed > p.streak) {
        const ux = this.vx[i]! / speed;
        const uy = this.vy[i]! / speed;
        const sg = STREAK[(((roundEven(Math.atan2(uy, ux) / (Math.PI / 4)) % 4) + 4) % 4)]!;
        head = sg;
        streaks.push(x, y, ux, uy, w, Math.min(trail, speed / p.streak), sg);
      }
      put(x, y, w, head);
    }
    for (let s = 0; s < streaks.length; s += 7) {
      const [x, y, ux, uy, w, length, sg] = streaks.slice(s, s + 7) as [number, number, number, number, number, number, number];
      for (let k = 1; k < trail; k++) put(x - ux * k, y - uy * k, w * Math.min(1, Math.max(0, 1 - k / length)), sg);
    }
  }
}

/* ───────────── The CPU reference of the shader (for tests) ───────────── */

/**
 * One frame of cells exactly as the shader computes them (§7, §8.8): chars, fg, bg. Used by the
 * tests to check the maths against the Python original; the phone runs this on the GPU.
 */
export function cellsCpu(
  lay: Layout,
  lut: { chars: Uint8Array; covs: Float64Array },
  phase: Float64Array,
  flicker: Uint8Array,
  t: number,
  heard: Heard,
  rings: number[],
  flow: { chars: Uint8Array; weight: Float64Array } | null,
  p: Params = PARAMS,
) {
  const n = lay.cols * lay.rows;
  const chars = new Uint8Array(n).fill(SPACE);
  const fg = new Uint8Array(n).fill(255);
  const bg = new Uint8Array(n).fill(255);
  const s = 1 + p.pulse * heard.bass;
  const width = 0.04 * lay.imgDiag;
  const rate = p.churn * (0.3 + 6 * heard.highs);
  const v = Math.max(1, p.variants);
  const [pvx, pvy] = lay.pivot;
  const { imgW, imgH } = lay;
  for (let r = 0; r < lay.rows; r++)
    for (let c = 0; c < lay.cols; c++) {
      const i = r * lay.cols + c;
      const dx = ((c + 0.5 - lay.x0) / lay.colsE) * imgW - pvx;
      const dy = ((r + 0.5 - lay.y0) / lay.rowsE) * imgH - pvy;
      const dist = Math.hypot(dx, dy);
      let off = 0;
      for (let k = 0; k < rings.length; k += 2) if (rings[k + 1]! > 0) off += rings[k + 1]! * Math.exp(-(((dist - rings[k]!) / width) ** 2));
      const factor = 1 / s - off / Math.max(dist, 1e-3);
      let d = sampleBilinear(lay.map, lay.mapW, lay.mapH, (pvx + dx * factor) * lay.mapScale[0], (pvy + dy * factor) * lay.mapScale[1]);
      d = 1 - (1 - d) ** (1 + p.bleed * heard.level);
      d = Math.min(1, Math.max(0, d)) ** p.gamma;
      if (d < p.threshold) d = 0;
      let bgLum: number;
      if (p.pixel) bgLum = 255 * (1 - d);
      else {
        const level = roundEven(d * (LEVELS - 1));
        const variant = (flicker[i]! + Math.floor(t * rate + phase[i]!)) % v;
        const k = level * v + variant;
        const cov = lut.covs[k]!;
        const ink = d <= cov ? d / Math.max(cov, 1e-6) : 1;
        const bgd = d > cov ? (d - cov) / Math.max(1 - cov, 1e-6) : 0;
        chars[i] = lut.chars[k]!;
        fg[i] = roundEven(255 * (1 - ink));
        bgLum = 255 * (1 - bgd);
      }
      bg[i] = roundEven(bgLum);
      if (flow && flow.weight[i]! > 0) {
        const target = 255 * (1 - (1 - Math.sqrt(d)) * p.canvasTone);
        chars[i] = flow.chars[i]!;
        fg[i] = roundEven(bgLum + (target - bgLum) * flow.weight[i]!);
      }
    }
  return { chars, fg, bg };
}

/* ───────────── Data textures for the shader (bytes = round(v · 255), opaque) ───────────── */

function put16(bytes: Uint8Array, o: number, v: number) {
  const q = Math.round(Math.min(1, Math.max(0, v)) * 65535);
  bytes[o] = q >> 8;
  bytes[o + 1] = q & 255;
}

/** Darkness map: R·256 + G = darkness · 65535. */
export function encodeMap(lay: Layout) {
  const b = new Uint8Array(lay.mapW * lay.mapH * 4);
  for (let i = 0; i < lay.mapW * lay.mapH; i++) {
    put16(b, i * 4, lay.map[i]!);
    b[i * 4 + 3] = 255;
  }
  return b;
}

/** Cells: R·256 + G = flicker phase · 65535, B = flicker variant. */
export function encodeCells(phase: Float64Array, flicker: Uint8Array) {
  const b = new Uint8Array(phase.length * 4);
  for (let i = 0; i < phase.length; i++) {
    put16(b, i * 4, phase[i]!);
    b[i * 4 + 2] = flicker[i]!;
    b[i * 4 + 3] = 255;
  }
  return b;
}

/** Tone LUT, LEVELS wide × variants tall: R = glyph, G·256 + B = coverage · 65535. */
export function encodeLut(lut: { chars: Uint8Array; covs: Float64Array }, variants: number) {
  const b = new Uint8Array(LEVELS * variants * 4);
  for (let k = 0; k < LEVELS; k++)
    for (let v = 0; v < variants; v++) {
      const o = (v * LEVELS + k) * 4;
      b[o] = lut.chars[k * variants + v]!;
      put16(b, o + 1, lut.covs[k * variants + v]!);
      b[o + 3] = 255;
    }
  return b;
}

/** This frame's canvas: R = glyph (SPACE = none), G·256 + B = weight · 65535. */
export function encodeFlow(chars: Uint8Array, weight: Float64Array, out: Uint8Array) {
  for (let i = 0; i < chars.length; i++) {
    out[i * 4] = chars[i]!;
    put16(out, i * 4 + 1, weight[i]!);
    out[i * 4 + 3] = 255;
  }
  return out;
}
