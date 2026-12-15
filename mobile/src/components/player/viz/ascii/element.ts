import { AlphaType, ColorType, Skia, type SkImage } from '@shopify/react-native-skia';
import { Image } from 'react-native';
import { darkness, type ElementInfo } from './core';

/** An original stand-in (a soft black mass on white) until the user picks their own image. */
export const STANDIN = require('../../../../../assets/ascii/element-default.png') as number;
export const LUT = require('../../../../../assets/ascii/ascii-lut.png') as number;
export const ATLAS = require('../../../../../assets/ascii/ascii-atlas.png') as number;

export interface LoadedElement {
  /** Darkness map (grey, white paper = 0) the shader samples. */
  map: SkImage;
  info: ElementInfo;
}

const MAX = 256;

export async function decode(src: string | number): Promise<SkImage | null> {
  const uri = typeof src === 'string' ? src : (Image.resolveAssetSource(src)?.uri ?? '');
  const data = await Skia.Data.fromURI(uri);
  return Skia.Image.MakeImageFromEncoded(data);
}

/** Decodes an image, fits it within 256 px on white, and turns it into the darkness map. */
export async function loadElement(src: string | number): Promise<LoadedElement | null> {
  const img = await decode(src);
  if (!img) return null;
  const k = Math.min(1, MAX / Math.max(img.width(), img.height()));
  const w = Math.max(8, Math.round(img.width() * k));
  const h = Math.max(8, Math.round(img.height() * k));
  const surface = Skia.Surface.Make(w, h);
  if (!surface) return null;
  const canvas = surface.getCanvas();
  canvas.clear(Skia.Color('white'));
  const paint = Skia.Paint();
  canvas.drawImageRect(img, Skia.XYWHRect(0, 0, img.width(), img.height()), Skia.XYWHRect(0, 0, w, h), paint);
  surface.flush();
  const px = surface.makeImageSnapshot().readPixels(0, 0, {
    width: w,
    height: h,
    colorType: ColorType.RGBA_8888,
    alphaType: AlphaType.Unpremul,
  });
  if (!px) return null;
  const { dark, info } = darkness(px as Uint8Array, w, h);
  const bytes = new Uint8Array(w * h * 4);
  for (let i = 0; i < w * h; i++) {
    const v = Math.round(dark[i]! * 255);
    bytes[i * 4] = v;
    bytes[i * 4 + 1] = v;
    bytes[i * 4 + 2] = v;
    bytes[i * 4 + 3] = 255;
  }
  const map = rgbaImage(bytes, w, h);
  return map ? { map, info } : null;
}

/** Raw RGBA bytes → an image the shader can read exactly (no premultiply). */
export function rgbaImage(bytes: Uint8Array, w: number, h: number) {
  return Skia.Image.MakeImage(
    { width: w, height: h, colorType: ColorType.RGBA_8888, alphaType: AlphaType.Unpremul },
    Skia.Data.fromBytes(bytes),
    w * 4,
  );
}
