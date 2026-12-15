import { Canvas, Fill, FilterMode, ImageShader, MipmapMode, Shader, Skia, type SkImage } from '@shopify/react-native-skia';
import { memo, useEffect, useMemo, useState } from 'react';
import { StyleSheet, View } from 'react-native';
import { useDerivedValue, useReducedMotion, useSharedValue, type SharedValue } from 'react-native-reanimated';
import { logEvent } from '@/lib/diagnostics';
import { useSettings } from '@/settings/store';
import { CanvasFlow, Listener, PARAMS, layout, type Drive } from './core';
import { ATLAS, LUT, STANDIN, decode, loadElement, rgbaImage, type LoadedElement } from './element';
import { ASCII_SKSL } from './shader';

const effect = (() => {
  try {
    const e = Skia.RuntimeEffect.Make(ASCII_SKSL);
    if (!e) logEvent('error', 'viz', 'Element shader failed to compile');
    return e;
  } catch (e) {
    logEvent('error', 'viz', 'Element shader failed to compile', e);
    return null;
  }
})();

const NEAREST = { filter: FilterMode.Nearest, mipmap: MipmapMode.None };
const LINEAR = { filter: FilterMode.Linear, mipmap: MipmapMode.None };

/** The picked image (or the stand-in), the LUT and the glyph atlas, loaded once each. */
function useAssets() {
  const uri = useSettings((s) => s.vizElement);
  const [element, setElement] = useState<LoadedElement | null>(null);
  const [tables, setTables] = useState<{ lut: SkImage; atlas: SkImage } | null>(null);
  useEffect(() => {
    let live = true;
    void Promise.all([decode(LUT), decode(ATLAS)])
      .then(([lut, atlas]) => live && lut && atlas && setTables({ lut, atlas }))
      .catch((e) => logEvent('error', 'viz', 'Element tables failed to load', e));
    return () => {
      live = false;
    };
  }, []);
  useEffect(() => {
    let live = true;
    const fallback = () => loadElement(STANDIN).then((el) => live && setElement(el));
    (uri ? loadElement(uri) : Promise.resolve(null))
      .then((el) => {
        if (!live) return;
        if (el) setElement(el);
        else {
          if (uri) logEvent('warn', 'viz', 'Couldn’t read the chosen image; using the stand-in');
          return fallback();
        }
      })
      .catch((e) => {
        logEvent('warn', 'viz', 'Couldn’t read the chosen image; using the stand-in', e);
        return fallback();
      });
    return () => {
      live = false;
    };
  }, [uri]);
  return element && tables ? { element, ...tables } : null;
}

export interface AsciiVizProps {
  /** [source, level, bass, mid, high, kick, ...12 bands] from the analyzer feed. */
  feed: SharedValue<number[]>;
  active: boolean;
  width: number;
  height: number;
}

/**
 * "Element" — the ATHS design (design.py + flow.py): an image as tone-matched ASCII on white paper,
 * pulsing with the bass, rippling on beats, while the canvas flows in as glyph streaks.
 */
export const AsciiViz = memo(function AsciiViz({ feed, active, width, height }: AsciiVizProps) {
  const assets = useAssets();
  const reduceMotion = useReducedMotion();
  const lay = useMemo(() => (assets ? layout(width, height, assets.element.info) : null), [assets, width, height]);
  const drive = useSharedValue<Drive>({ t: 0, bass: 0, level: 0, highs: 0, pull: 1, dt: 1 / 60, ripples: new Array(12).fill(0) });
  const flowImage = useSharedValue<SkImage | null>(null);

  // Listening + the canvas particles run on the JS thread, once per screen frame.
  useEffect(() => {
    if (!active || !lay) return;
    const listener = new Listener();
    const flow = new CanvasFlow(7);
    flow.setup(lay);
    const grid = new Uint8Array(lay.cols * lay.rows * 4);
    const t0 = Date.now();
    let raf = 0;
    const tick = () => {
      const f = feed.value;
      const t = (Date.now() - t0) / 1000;
      const d = listener.step(t, f[1] ?? 0, f.slice(6, 18));
      if (reduceMotion) {
        d.ripples = new Array(12).fill(0);
        d.bass = 0;
      }
      flow.update(d.dt, reduceMotion ? 0.2 * PARAMS.flow : d.pull, 1 + 3 * d.highs);
      flow.points(grid);
      const img = rgbaImage(grid, lay.cols, lay.rows);
      if (img) flowImage.set(img);
      drive.set(d);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [active, lay, feed, drive, flowImage, reduceMotion]);

  const info = assets?.element.info;
  const uniforms = useDerivedValue(() => {
    const d = drive.value;
    const l = lay;
    const P = PARAMS;
    return {
      res: [width, height],
      grid: [l?.cols ?? 1, l?.rows ?? 1],
      cell: [l?.cellW ?? 1, l?.cellH ?? 1],
      place: [l?.ex ?? 0, l?.ey ?? 0, l?.ecols ?? 1, l?.erows ?? 1],
      img: [info?.w ?? 1, info?.h ?? 1],
      pivot: info?.pivot ?? [0, 0],
      t: d.t,
      bass: d.bass,
      level: d.level,
      highs: d.highs,
      rip: [0, 1, 2, 3, 4, 5].map((i) => [d.ripples[i * 2]!, d.ripples[i * 2 + 1]!]),
      pulse: P.pulse,
      ripple: P.ripple,
      bleed: P.bleed,
      gamma: P.gamma,
      threshold: P.threshold,
      churn: reduceMotion ? 0 : P.churn,
      canvasTone: P.canvasTone,
    };
  });

  if (!effect || !active || !assets || !lay) return <View style={[StyleSheet.absoluteFill, { backgroundColor: '#fff' }]} />;
  return (
    <Canvas style={{ width, height }} pointerEvents="none">
      <Fill>
        <Shader source={effect} uniforms={uniforms}>
          <ImageShader image={assets.element.map} tx="decal" ty="decal" sampling={LINEAR} />
          <ImageShader image={assets.lut} tx="clamp" ty="clamp" sampling={NEAREST} />
          <ImageShader image={assets.atlas} tx="clamp" ty="clamp" sampling={LINEAR} />
          <ImageShader image={flowImage} tx="clamp" ty="clamp" sampling={NEAREST} />
        </Shader>
      </Fill>
    </Canvas>
  );
});
