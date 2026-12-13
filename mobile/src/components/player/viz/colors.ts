import type { Palette } from '@/lib/palette';

/** Colours for the visualizer, taken from the cover. Pure (unit-tested). */
export interface VizColors {
  field: [number, number, number];
  deep: [number, number, number];
  hot: [number, number, number];
  trail: [number, number, number];
}

type Hsl = [number, number, number];

export function hexToRgb(hex: string): [number, number, number] {
  const h = hex.replace('#', '');
  const full = h.length === 3 ? h.replace(/./g, (c) => c + c) : h.padEnd(6, '0').slice(0, 6);
  const n = Number.parseInt(full, 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

export function rgbToHsl([r, g, b]: [number, number, number]): Hsl {
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  h *= 60;
  return [h, s, l];
}

export function hslToRgb([h, s, l]: Hsl): [number, number, number] {
  const k = (n: number) => (n + h / 30) % 12;
  const a = s * Math.min(l, 1 - l);
  const f = (n: number) => l - a * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1));
  return [f(0), f(8), f(4)];
}

/**
 * Field in the cover's most vivid hue (lifted so it glows on black), shadows in
 * a deep version of it, and a hot line + trail that stand out against it: Aura's
 * ember → gold, or ice blue when the cover itself is red / orange / yellow.
 * Grey covers get a cool steel field so the picture never goes muddy.
 */
export function vizColors(p: Palette): VizColors {
  let [h, s] = rgbToHsl(hexToRgb(p.vibrant));
  const [dh, ds] = rgbToHsl(hexToRgb(p.dominant));
  if (s < 0.18) {
    // Colourless cover: borrow the dominant colour's hue if it has one, else steel blue.
    if (ds >= 0.18) {
      h = dh;
      s = ds;
    } else {
      h = 228;
      s = 0.35;
    }
  }
  const field = hslToRgb([h, Math.min(0.9, Math.max(0.5, s)), 0.68]);
  const deep = hslToRgb([h, Math.min(0.7, Math.max(0.4, s)), 0.09]);
  const warm = h < 55 || h >= 330;
  return warm
    ? { field, deep, hot: hexToRgb('#3FD7FF'), trail: hexToRgb('#D8F8FF') }
    : { field, deep, hot: hexToRgb('#FF4A3A'), trail: hexToRgb('#FFC94D') };
}
