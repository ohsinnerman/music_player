import { Canvas, Fill, Shader, Skia, useClock } from '@shopify/react-native-skia';
import { memo, useEffect, useMemo, useState } from 'react';
import { PermissionsAndroid, Platform, StyleSheet, View } from 'react-native';
import Animated, { FadeIn, FadeOut, useDerivedValue, useReducedMotion, useSharedValue, type SharedValue } from 'react-native-reanimated';
import { VIZ_BANDS, vizAvailable, vizFrame, vizSystem } from '../../../../modules/aura-audio-route';
import { logEvent } from '@/lib/diagnostics';
import type { Palette } from '@/lib/palette';
import { usePlayer } from '@/player/store';
import { useSettings } from '@/settings/store';
import { AsciiViz } from './ascii/AsciiViz';
import { vizColors } from './colors';
import { VIZ_SKSL } from './shader';

const effect = (() => {
  try {
    const e = Skia.RuntimeEffect.Make(VIZ_SKSL);
    if (!e) logEvent('error', 'viz', 'Visualizer shader failed to compile');
    return e;
  } catch (e) {
    logEvent('error', 'viz', 'Visualizer shader failed to compile', e);
    return null;
  }
})();

/** Frame layout from the native analyzer: [source, level, bass, mid, high, kick, ...24 bands]. */
const LEN = 6 + 12;
export type VizSource = 'aura' | 'phone' | 'none';

/**
 * Polls the analyzer once per screen frame on the JS thread and hands the
 * numbers to the UI thread. Where there's no analyzer (iOS, web, casting),
 * a soft made-up motion keeps the scene alive while something plays.
 */
function useVizFeed(active: boolean) {
  const feed = useSharedValue<number[]>(new Array(LEN).fill(0));
  const [source, setSource] = useState<VizSource>('none');
  useEffect(() => {
    if (!active) return;
    let raf = 0;
    let last: VizSource = 'none';
    const tick = () => {
      const f = vizFrame();
      const out = new Array<number>(LEN);
      let src: VizSource = 'none';
      if (f && f.length >= 6 + VIZ_BANDS && f[0]! > 0) {
        src = f[0] === 1 ? 'aura' : 'phone';
        for (let i = 0; i < 6; i++) out[i] = f[i]!;
        // 24 native bands → 12 for the shader (pairs averaged).
        for (let i = 0; i < 12; i++) out[6 + i] = (f[6 + i * 2]! + f[7 + i * 2]!) / 2;
      } else {
        const playing = usePlayer.getState().isPlaying;
        const t = Date.now() / 1000;
        const a = playing ? 1 : 0.25;
        out[0] = 0;
        out[1] = 0.28 * a;
        out[2] = (0.3 + 0.15 * Math.sin(t * 1.7)) * a;
        out[3] = (0.3 + 0.12 * Math.sin(t * 1.1 + 1)) * a;
        out[4] = (0.22 + 0.1 * Math.sin(t * 2.3 + 2)) * a;
        out[5] = 0;
        for (let i = 0; i < 12; i++) out[6 + i] = Math.max(0, (0.32 + 0.16 * Math.sin(t * 0.9 + i * 0.7)) * a - i * 0.012);
      }
      feed.set(out);
      if (src !== last) {
        last = src;
        setSource(src);
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [active, feed]);
  return { feed, source };
}

/** Starts / stops Android's output-mix listener while the visualizer is up and "Phone output" is on. */
function usePhoneOutput(active: boolean) {
  const enabled = useSettings((s) => s.vizPhone);
  const [status, setStatus] = useState<'off' | 'on' | 'denied' | 'unsupported'>('off');
  const possible = active && enabled && Platform.OS === 'android' && vizAvailable;
  useEffect(() => {
    if (!possible) return;
    let cancelled = false;
    void (async () => {
      const res = await PermissionsAndroid.request(PermissionsAndroid.PERMISSIONS.RECORD_AUDIO, {
        title: 'Visualize the phone’s sound',
        message: 'Lets Aura’s visualizer follow music from other apps (Apple Music, Spotify…). Aura only reads the sound level per frequency to draw it — nothing is recorded or sent anywhere.',
        buttonPositive: 'Allow',
        buttonNegative: 'Not now',
      });
      if (cancelled) return;
      if (res !== PermissionsAndroid.RESULTS.GRANTED) {
        setStatus('denied');
        return;
      }
      const r = vizSystem(true);
      if (r === 'on') setStatus('on');
      else {
        setStatus('unsupported');
        logEvent('warn', 'viz', `Phone output isn’t available on this phone — ${r}`);
      }
    })();
    return () => {
      cancelled = true;
      vizSystem(false);
    };
  }, [possible]);
  return possible ? status : 'off';
}

export interface VisualizerProps {
  palette: Palette;
  /** Mounted and drawing (off-screen it should be unmounted or inactive). */
  active: boolean;
  width: number;
  height: number;
  /** Where the ball sits, 0–1 of the canvas. */
  ballAt?: [number, number];
  onSource?: (s: VizSource, phone: 'off' | 'on' | 'denied' | 'unsupported') => void;
  /** Scene: 0 Currents, 1 Element (see VIZ_SCENES). */
  scene?: number;
  /** Where the Element "screen" sits (it's white paper, so it stays clear of the header and controls). */
  card?: { x: number; y: number; w: number; h: number };
}

/** The visualizer scenes, swiped through in the player. */
export const VIZ_SCENES = ['Currents', 'Element'] as const;

/** One analyzer feed for whichever scene is showing. */
export const Visualizer = memo(function Visualizer({ palette, active, width, height, ballAt = [0.6, 0.4], onSource, scene = 0, card }: VisualizerProps) {
  const { feed, source } = useVizFeed(active);
  const phone = usePhoneOutput(active);
  useEffect(() => onSource?.(source, phone), [source, phone, onSource]);
  const c = card ?? { x: 0, y: 0, w: width, h: height };
  return (
    <View style={{ width, height, backgroundColor: '#000' }} pointerEvents="none">
      {scene === 1 ? (
        <Animated.View key="element" entering={FadeIn.duration(320)} exiting={FadeOut.duration(180)} style={[styles.card, { left: c.x, top: c.y, width: c.w, height: c.h }]}>
          <AsciiViz feed={feed} active={active} width={c.w} height={c.h} />
        </Animated.View>
      ) : (
        <Animated.View key="currents" entering={FadeIn.duration(320)} exiting={FadeOut.duration(180)} style={StyleSheet.absoluteFill}>
          <Currents palette={palette} feed={feed} active={active} width={width} height={height} ballAt={ballAt} />
        </Animated.View>
      )}
    </View>
  );
});

const styles = StyleSheet.create({
  card: { position: 'absolute', borderRadius: 18, overflow: 'hidden', backgroundColor: '#fff' },
});

/** The braille-dot "currents" scene (see shader.ts). */
const Currents = memo(function Currents({
  palette,
  feed,
  active,
  width,
  height,
  ballAt,
}: {
  palette: Palette;
  feed: SharedValue<number[]>;
  active: boolean;
  width: number;
  height: number;
  ballAt: [number, number];
}) {
  const reduceMotion = useReducedMotion();
  const clock = useClock();
  const c = useMemo(() => vizColors(palette), [palette]);
  // ~2.4 dp dot pitch: about 85 braille cells across a phone, like the reference.
  const pitch = Math.max(2.2, Math.min(3, width / 170));

  const uniforms = useDerivedValue(() => {
    const f = feed.value;
    return {
      res: [width, height],
      // Reduce motion: the scene still answers the music but doesn't drift on its own.
      t: reduceMotion ? 0 : clock.value / 1000,
      level: f[1]!,
      bass: f[2]!,
      mid: f[3]!,
      high: f[4]!,
      kick: reduceMotion ? 0 : f[5]!,
      bands: f.slice(6, 18),
      cField: c.field,
      cDeep: c.deep,
      cHot: c.hot,
      cTrail: c.trail,
      ballAt,
      pitch,
    };
  });

  if (!effect || !active) return <View style={[StyleSheet.absoluteFill, { backgroundColor: '#000' }]} />;
  return (
    <Canvas style={{ width, height }} pointerEvents="none">
      <Fill>
        <Shader source={effect} uniforms={uniforms} />
      </Fill>
    </Canvas>
  );
});
