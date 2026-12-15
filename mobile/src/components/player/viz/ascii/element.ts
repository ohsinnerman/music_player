import { AlphaType, ColorType, Skia, type SkImage } from '@shopify/react-native-skia';
import { Image } from 'react-native';
import { LEVELS, coverage, encodeCells, encodeLut, encodeMap, loadDarkness, type Layout, type Source } from './core';

/** An original stand-in (a soft black mass on white) until the user picks their own image. */
export const STANDIN = require('../../../../../assets/ascii/element-default.png') as number;
/** Glyph masks by cell width (made by desktop/assets/ascii/gen.py). */
export const ATLASES: Record<number, number> = {
  6: require('../../../../../assets/ascii/ascii-atlas-6x12.png') as number,
  9: require('../../../../../assets/ascii/ascii-atlas-9x18.png') as number,
  12: require('../../../../../assets/ascii/ascii-atlas-12x24.png') as number,
};

/** The largest picture side we read (the design samples a ≤ 2 × 120-cell map anyway). */
const MAX_SIDE = 1024;

export async function decode(src: string | number): Promise<SkImage | null> {
  const uri = typeof src === 'string' ? src : (Image.resolveAssetSource(src)?.uri ?? '');
  const data = await Skia.Data.fromURI(uri);
  return Skia.Image.MakeImageFromEncoded(data);
}

/** Unpremultiplied RGBA pixels of an image, scaled down to MAX_SIDE if it's bigger. */
function pixels(img: SkImage, maxSide = Infinity) {
  let src = img;
  const k = Math.min(1, maxSide / Math.max(img.width(), img.height()));
  if (k < 1) {
    const w = Math.max(1, Math.round(img.width() * k));
    const h = Math.max(1, Math.round(img.height() * k));
    const surface = Skia.Surface.Make(w, h);
    if (!surface) return null;
    surface.getCanvas().drawImageRect(img, Skia.XYWHRect(0, 0, img.width(), img.height()), Skia.XYWHRect(0, 0, w, h), Skia.Paint());
    surface.flush();
    src = surface.makeImageSnapshot();
  }
  const w = src.width();
  const h = src.height();
  const px = src.readPixels(0, 0, { width: w, height: h, colorType: ColorType.RGBA_8888, alphaType: AlphaType.Unpremul });
  return px ? { px: px as Uint8Array, w, h } : null;
}

/** The picture → darkness with its paper subtracted (PORTING.md §6.1). */
export async function loadSource(src: string | number): Promise<Source | null> {
  const img = await decode(src);
  const p = img && pixels(img, MAX_SIDE);
  return p ? loadDarkness(p.px, p.w, p.h) : null;
}

/** Glyph masks at cell width `cw`, and their coverage measured from these exact pixels (§4.3). */
export async function loadMasks(cw: number) {
  const img = await decode(ATLASES[cw] ?? ATLASES[9]!);
  const p = img && pixels(img);
  if (!img || !p) return null;
  return { image: img, cw, cov: coverage(p.px, p.w, cw) };
}

/** Raw RGBA bytes → an image the shader reads exactly (opaque data, no premultiply). */
export function rgbaImage(bytes: Uint8Array, w: number, h: number) {
  return Skia.Image.MakeImage({ width: w, height: h, colorType: ColorType.RGBA_8888, alphaType: AlphaType.Unpremul }, Skia.Data.fromBytes(bytes), w * 4);
}

/** The darkness map texture. */
export const mapImage = (lay: Layout) => rgbaImage(encodeMap(lay), lay.mapW, lay.mapH);
/** Per-cell flicker phase and variant. */
export const cellsImage = (phase: Float64Array, flicker: Uint8Array, cols: number, rows: number) => rgbaImage(encodeCells(phase, flicker), cols, rows);
/** The tone LUT: LEVELS × variants. */
export const lutImage = (lut: { chars: Uint8Array; covs: Float64Array }, variants: number) => rgbaImage(encodeLut(lut, variants), LEVELS, variants);
