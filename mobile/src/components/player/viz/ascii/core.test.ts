import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { PNG } from 'pngjs';
import { describe, expect, it } from 'vitest';
import { CanvasFlow, Listener, PARAMS, Rng, SPACE, STREAK, buildLut, cellsCpu, coverage, layout, loadDarkness, ramp } from './core';

// Ground truth from the Python original (design.py + flow.py, run headless; see PORTING.md §13),
// for the stand-in image and the 6 × 12 masks.
const FIX = join(__dirname, '__fixtures__');
const ASSETS = join(__dirname, '../../../../../assets/ascii');
const png = (path: string) => PNG.sync.read(readFileSync(path));
const fixture = JSON.parse(readFileSync(join(FIX, 'aths.json'), 'utf8'));

const standin = (() => {
  const p = png(join(ASSETS, 'element-default.png'));
  return loadDarkness(p.data, p.width, p.height);
})();
const atlas = png(join(ASSETS, 'ascii-atlas-6x12.png'));
const cov = coverage(atlas.data, atlas.width, 6);
const lut = buildLut(cov, 3);

describe.each([
  ['16x9', 213, 60],
  ['9x16', 120, 106],
] as const)('ATHS %s grid', (key, cols, rows) => {
  const e = fixture[key];
  const lay = layout(standin, cols, rows);

  it('places the element like the original', () => {
    expect(e.rows).toBe(rows);
    expect(Math.abs(lay.pivot[0] - e.pivot[0])).toBeLessThan(1e-3);
    expect(Math.abs(lay.pivot[1] - e.pivot[1])).toBeLessThan(1e-3);
    expect([lay.mapW, lay.mapH]).toEqual(e.map);
    expect(Math.abs(lay.pivotC[0] - e.flowPivot[0])).toBeLessThan(1e-3);
    expect(Math.abs(lay.pivotC[1] - e.flowPivot[1])).toBeLessThan(1e-3);
    expect(Math.abs(lay.rCore - e.rCore)).toBeLessThan(1e-3);
    const flow = new CanvasFlow(new Rng(7));
    flow.setup(new Rng(8), lay);
    expect(Math.abs(flow.rMax - e.rMax)).toBeLessThan(1e-3);
    expect(Math.abs(flow.baseC - e.baseC)).toBeLessThan(1e-2);
    expect(flow.n).toBe(e.initial);
  });

  it('builds the same tone table and ramp from the same masks', () => {
    const want = (e.lutCov as number[][]).flat();
    want.forEach((c, k) => expect(Math.abs(lut.covs[k]! - c)).toBeLessThan(1e-6));
    expect(ramp(cov).length).toBe(94);
  });

  it('pixel style matches', () => {
    const want = png(join(FIX, `pixel-${key}.png`));
    const out = cellsCpu(lay, lut, new Float64Array(cols * rows), new Uint8Array(cols * rows), 0, { bass: 0, level: 0, highs: 0, beat: 0 }, [], null, { ...PARAMS, pixel: true });
    let worst = 0;
    for (let i = 0; i < cols * rows; i++) worst = Math.max(worst, Math.abs(want.data[i * 4]! - out.bg[i]!));
    expect(worst).toBeLessThanOrEqual(1);
  });

  it('tone-matched ASCII matches', () => {
    const want = png(join(FIX, `ascii-${key}.png`));
    const out = cellsCpu(lay, lut, new Float64Array(cols * rows), new Uint8Array(cols * rows), 0, { bass: 0, level: 0, highs: 0, beat: 0 }, [], null);
    let worst = 0;
    let other = 0;
    for (let i = 0; i < cols * rows; i++) {
      worst = Math.max(worst, Math.abs(want.data[i * 4 + 1]! - out.fg[i]!), Math.abs(want.data[i * 4 + 2]! - out.bg[i]!));
      const mine = out.chars[i] === SPACE ? 0 : out.chars[i]! + 33;
      if (mine !== want.data[i * 4]) other++;
    }
    expect(worst).toBeLessThanOrEqual(1);
    expect(other * 50).toBeLessThan(cols * rows); // numpy's argsort isn't stable: equal-coverage glyphs may swap
  });
});

describe('ATHS listening and flow', () => {
  it('envelopes and beats follow the original', () => {
    const l = new Listener();
    for (const f of fixture.audio.frames) {
      const h = l.step(f.t, 1 / 60, f.spec, f.level);
      expect(Math.abs(h.bass - f.bass)).toBeLessThan(1e-9);
      expect(Math.abs(h.level - f.lvl)).toBeLessThan(1e-9);
      expect(Math.abs(h.highs - f.highs)).toBeLessThan(1e-9);
      expect(Math.abs(h.beat - f.beat)).toBeLessThan(1e-9);
    }
  });

  it('drains inward and stays full, with streaks at the core', () => {
    const lay = layout(standin, 120, 106);
    const rng = new Rng(7);
    const flow = new CanvasFlow(rng);
    flow.ramp = ramp(cov);
    flow.setup(rng, lay);
    const start = flow.n;
    for (let i = 0; i < 600; i++) flow.update(rng, 1 / 60, 1, 1);
    expect(Math.abs(flow.n - start)).toBeLessThan(start * 0.05);
    const chars = new Uint8Array(120 * 106);
    const weight = new Float64Array(120 * 106);
    flow.points(chars, weight);
    expect(chars.filter((c) => STREAK.includes(c)).length).toBeGreaterThan(20);
  });

  it('draws Poisson counts with the right mean and spread', () => {
    const r = new Rng(1);
    for (const lambda of [3, 11.6, 58]) {
      const xs = Array.from({ length: 20000 }, () => r.poisson(lambda));
      const mean = xs.reduce((a, b) => a + b, 0) / xs.length;
      const v = xs.reduce((a, b) => a + (b - mean) ** 2, 0) / xs.length;
      expect(Math.abs(mean - lambda)).toBeLessThan(lambda * 0.03);
      expect(Math.abs(v - lambda)).toBeLessThan(lambda * 0.08);
    }
  });
});
