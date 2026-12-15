import { Canvas, Fill, FilterMode, ImageShader, MipmapMode, Shader, Skia, type SkImage } from '@shopify/react-native-skia';
import { memo, useEffect, useMemo, useState } from 'react';
import { PixelRatio, View } from 'react-native';
import { useDerivedValue, useSharedValue } from 'react-native-reanimated';
import { logEvent } from '@/lib/diagnostics';
import { useSettings } from '@/settings/store';
import { vizAths } from '../../../../../modules/aura-audio-route';
import { CanvasFlow, GRID_9_16, Listener, MASK_SIZES, PARAMS, Rng, SPACE, buildLut, encodeFlow, layout, ramp, type Layout } from './core';
import { STANDIN, cellsImage, loadMasks, loadSource, lutImage, mapImage, rgbaImage } from './element';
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
const { cols: COLS, rows: ROWS } = GRID_9_16;

/** The 9:16 frame for masks of width cw: 720 × 1280 at 6 × 12 cells. */
function frameSize(cw: number) {
  return [(720 * cw) / 6, (1280 * cw) / 6] as const;
}

interface Scene {
  lay: Layout;
  masks: { image: SkImage; cw: number };
  map: SkImage;
  cells: SkImage;
  lut: SkImage;
  rng: Rng;
  flow: CanvasFlow;
}

/** Everything that changes only with the picture or the mask size. */
function useScene(cw: number) {
  const uri = useSettings((s) => s.vizElement);
  const [scene, setScene] = useState<Scene | null>(null);
  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const masks = await loadMasks(cw);
        let source = uri ? await loadSource(uri).catch(() => null) : null;
        if (uri && !source) logEvent('warn', 'viz', 'Couldn’t read the chosen image; using the stand-in');
        source ??= await loadSource(STANDIN);
        if (!masks || !source || !live) return;
        const p = PARAMS;
        const v = Math.max(1, p.variants);
        const lay = layout(source, COLS, ROWS);
        // The original's order of random draws: the flow's table, the cells, then the canvas.
        const rng = new Rng(p.seed);
        const flow = new CanvasFlow(rng);
        const phase = Float64Array.from({ length: COLS * ROWS }, () => rng.random());
        const flicker = Uint8Array.from({ length: COLS * ROWS }, () => rng.below(v));
        flow.ramp = ramp(masks.cov);
        flow.setup(rng, lay);
        const map = mapImage(lay);
        const cells = cellsImage(phase, flicker, COLS, ROWS);
        const lut = lutImage(buildLut(masks.cov, v), v);
        if (map && cells && lut && live) setScene({ lay, masks, map, cells, lut, rng, flow });
      } catch (e) {
        logEvent('error', 'viz', 'Element visualizer failed to load', e);
      }
    })();
    return () => {
      live = false;
    };
  }, [uri, cw]);
  return scene;
}

export interface AsciiVizProps {
  active: boolean;
  width: number;
  height: number;
}

/**
 * "Element" — the ATHS design (design.py + flow.py, PORTING.md) in a 9:16 frame: a picture as
 * tone-matched ASCII on white paper, breathing with the bass, rippling on beats, while the whole
 * canvas drains into its core as glyph streaks.
 */
export const AsciiViz = memo(function AsciiViz({ active, width, height }: AsciiVizProps) {
  // The frame fits the view; masks are picked so a frame pixel is about a screen pixel.
  const fitW = Math.min(width, (height * 9) / 16);
  const want = (fitW * PixelRatio.get()) / COLS;
  const cw = MASK_SIZES.reduce((a, b) => (Math.abs(b - want) < Math.abs(a - want) ? b : a));
  const scene = useScene(cw);
  const [fw, fh] = frameSize(cw);
  const scale = fitW / fw;
  const origin: [number, number] = [(width - fw * scale) / 2, (height - fh * scale) / 2];

  const drive = useSharedValue({ t: 0, bass: 0, level: 0, highs: 0, rings: new Array<number>(16).fill(0) });
  const flowImage = useSharedValue<SkImage | null>(null);

  useEffect(() => {
    if (!active || !scene) return;
    const { lay, rng, flow } = scene;
    const p = PARAMS;
    const listener = new Listener();
    const chars = new Uint8Array(COLS * ROWS).fill(SPACE);
    const weight = new Float64Array(COLS * ROWS);
    const bytes = new Uint8Array(COLS * ROWS * 4);
    let t = drive.value.t;
    let last: number | null = null;
    let raf = 0;
    const tick = (now: number) => {
      const dt = last === null ? 1 / 60 : Math.max(0, (now - last) / 1000);
      last = now;
      t += dt;
      const a = vizAths();
      const sound = a && a.length >= 34 && a[0]! > 0;
      const h = listener.step(t, dt, sound ? Array.from({ length: 32 }, (_, i) => a[2 + i]!) : null, sound ? a[1]! : 0);
      if (p.canvas) {
        const fdt = Math.min(dt, 0.1);
        flow.update(rng, fdt, listener.pull(h.beat, fdt, h.level), 1 + 3 * h.highs);
        flow.points(chars, weight);
        const img = rgbaImage(encodeFlow(chars, weight, bytes), COLS, ROWS);
        if (img) flowImage.set(img);
      }
      drive.set({ t, bass: h.bass, level: h.level, highs: h.highs, rings: listener.rings(t, lay.imgDiag) });
      raf = requestAnimationFrame(tick);
    };
    if (!p.canvas) flowImage.set(rgbaImage(encodeFlow(chars, weight, bytes), COLS, ROWS));
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [active, scene, drive, flowImage]);

  const fixed = useMemo(() => {
    if (!scene) return null;
    const l = scene.lay;
    const ch = cw * 2;
    return {
      frame: [fw, fh],
      cell: [cw, ch],
      gridOff: [Math.floor((fw - COLS * cw) / 2), Math.floor((fh - ROWS * ch) / 2)],
      grid: [COLS, ROWS],
      place: [l.x0, l.y0, l.colsE, l.rowsE],
      img: [l.imgW, l.imgH],
      pivot: l.pivot,
      mapSize: [l.mapW, l.mapH],
      mapScale: l.mapScale,
      rwidth: 0.04 * l.imgDiag,
    };
  }, [scene, cw, fw, fh]);

  const uniforms = useDerivedValue(() => {
    const d = drive.value;
    const P = PARAMS;
    const f = fixed;
    const rip: number[][] = [];
    for (let i = 0; i < 8; i++) rip.push([d.rings[i * 2]!, d.rings[i * 2 + 1]!]);
    return {
      origin,
      scale,
      frame: f?.frame ?? [1, 1],
      cell: f?.cell ?? [1, 2],
      gridOff: f?.gridOff ?? [0, 0],
      grid: f?.grid ?? [1, 1],
      place: f?.place ?? [0, 0, 1, 1],
      img: f?.img ?? [1, 1],
      pivot: f?.pivot ?? [0, 0],
      mapSize: f?.mapSize ?? [1, 1],
      mapScale: f?.mapScale ?? [1, 1],
      rwidth: f?.rwidth ?? 1,
      rip,
      t: d.t,
      bass: d.bass,
      level: d.level,
      rate: P.churn * (0.3 + 6 * d.highs),
      pulse: P.pulse,
      bleed: P.bleed,
      gamma: P.gamma,
      threshold: P.threshold,
      canvasTone: P.canvasTone,
      variants: Math.max(1, P.variants),
      pixelStyle: P.pixel ? 1 : 0,
    };
  });

  if (!effect || !active || !scene || !fixed) return <View style={{ width, height, backgroundColor: '#000' }} />;
  return (
    <Canvas style={{ width, height }} pointerEvents="none">
      <Fill>
        <Shader source={effect} uniforms={uniforms}>
          <ImageShader image={scene.map} tx="decal" ty="decal" sampling={NEAREST} />
          <ImageShader image={scene.cells} tx="clamp" ty="clamp" sampling={NEAREST} />
          <ImageShader image={scene.lut} tx="clamp" ty="clamp" sampling={NEAREST} />
          <ImageShader image={flowImage} tx="clamp" ty="clamp" sampling={NEAREST} />
          <ImageShader image={scene.masks.image} tx="decal" ty="decal" sampling={LINEAR} />
        </Shader>
      </Fill>
    </Canvas>
  );
});

