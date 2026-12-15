import { describe, expect, it } from 'vitest';
import { CanvasFlow, Listener, STREAK, darkness, layout } from './core';

function disc(w: number, h: number) {
  const px = new Uint8Array(w * h * 4);
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const inside = Math.hypot(x - w / 2, y - h / 2) < w / 4;
      const v = inside ? 0 : 250; // off-white paper
      px.set([v, v, v, 255], (y * w + x) * 4);
    }
  return px;
}

describe('ATHS element', () => {
  it('subtracts the paper and finds the core', () => {
    const { dark, info } = darkness(disc(128, 128), 128, 128);
    expect(dark[0]).toBe(0);
    expect(dark[64 * 128 + 64]).toBe(1);
    expect(Math.abs(info.pivot[0] - 64)).toBeLessThan(1);
    expect(info.corePx).toBeGreaterThan(28);
  });

  it('lays out a 213 × 60 grid at 1280 × 720', () => {
    const { info } = darkness(disc(128, 128), 128, 128);
    const l = layout(1280, 720, info);
    expect([l.cols, l.rows]).toEqual([213, 60]);
  });

  it('drains inward and stays full; streaks near the core', () => {
    const { info } = darkness(disc(128, 128), 128, 128);
    const l = layout(1280, 720, info);
    const f = new CanvasFlow(7);
    f.setup(l);
    const start = f.n;
    for (let i = 0; i < 600; i++) f.update(1 / 60, 1, 1);
    expect(Math.abs(f.n - start)).toBeLessThan(start * 0.15);
    const grid = new Uint8Array(l.cols * l.rows * 4);
    f.points(grid);
    let filled = 0;
    let streaks = 0;
    for (let i = 0; i < l.cols * l.rows; i++) {
      if (grid[i * 4] !== 255) filled++;
      if (STREAK.includes(grid[i * 4]!)) streaks++;
    }
    expect(filled).toBeGreaterThan((l.cols * l.rows) / 6);
    expect(streaks).toBeGreaterThan(0);
  });

  it('beats make ripples', () => {
    const l = new Listener();
    const quiet = new Array(12).fill(0);
    let d = l.step(0, 0, quiet);
    for (let i = 1; i < 30; i++) d = l.step(i / 60, 0, quiet);
    d = l.step(0.6, 0.5, [1, 1, ...new Array(10).fill(0)]);
    d = l.step(0.62, 0.5, [1, 1, ...new Array(10).fill(0)]);
    expect(d.ripples[1]).toBeGreaterThan(0);
  });
});
