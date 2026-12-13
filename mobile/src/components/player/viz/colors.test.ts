import { describe, expect, it } from 'vitest';
import { hexToRgb, hslToRgb, rgbToHsl, vizColors } from './colors';

const near = (a: number[], b: number[]) => a.forEach((x, i) => expect(x).toBeCloseTo(b[i]!, 2));

describe('colour conversions', () => {
  it('round-trips hex → hsl → rgb', () => {
    for (const hex of ['#FF5A36', '#3FA7FF', '#2A2A35', '#7FDB8A']) {
      const rgb = hexToRgb(hex);
      near(hslToRgb(rgbToHsl(rgb)), rgb);
    }
  });
});

describe('vizColors', () => {
  it('keeps the cover hue for the field, bright enough to glow', () => {
    const c = vizColors({ dominant: '#14233F', vibrant: '#3F7BFF', dark: '#0A0F1C', light: '#CFE0FF' });
    const [h, s, l] = rgbToHsl(c.field);
    expect(h).toBeGreaterThan(210);
    expect(h).toBeLessThan(230);
    expect(s).toBeGreaterThanOrEqual(0.5);
    expect(l).toBeCloseTo(0.68, 2);
    expect(rgbToHsl(c.deep)[2]).toBeCloseTo(0.09, 2);
    expect(c.hot).toEqual(hexToRgb('#FF4A3A'));
  });

  it('switches the hot line to ice blue on warm covers', () => {
    const c = vizColors({ dominant: '#3A1208', vibrant: '#FF6A2A', dark: '#120604', light: '#FFE0D0' });
    expect(c.hot).toEqual(hexToRgb('#3FD7FF'));
  });

  it('gives grey covers a steel-blue field', () => {
    const c = vizColors({ dominant: '#333333', vibrant: '#888888', dark: '#111111', light: '#EEEEEE' });
    const [h] = rgbToHsl(c.field);
    expect(h).toBeCloseTo(228, 0);
  });
});
