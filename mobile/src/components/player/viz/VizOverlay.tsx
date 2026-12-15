import { memo } from 'react';
import { Platform, StyleSheet, View } from 'react-native';
import Animated, { FadeIn, FadeOut } from 'react-native-reanimated';
import { haptic } from '@/lib/haptics';
import { useSettings } from '@/settings/store';
import { darkColors } from '@/theme';
import { PressableScale } from '../../ui/PressableScale';
import { Text } from '../../ui/Text';
import { pickElement, resetElement } from './ascii/pick';
import { VIZ_SCENES, type VizSource } from './Visualizer';

const MONO = Platform.select({ android: 'monospace', ios: 'Menlo', default: 'monospace' });

/**
 * The small terminal-style readout over the visualizer: where the sound comes
 * from, and the switch for following other apps ("phone output").
 */
export const VizOverlay = memo(function VizOverlay({ source, phone, onPaper }: { source: VizSource; phone: 'off' | 'on' | 'denied' | 'unsupported'; onPaper?: boolean }) {
  const enabled = useSettings((s) => s.vizPhone);
  const toggle = useSettings((s) => s.toggle);
  const label =
    source === 'aura'
      ? 'aura output'
      : source === 'phone'
        ? 'phone output'
        : phone === 'denied'
          ? 'phone output · permission needed'
          : phone === 'unsupported'
            ? 'phone output · not on this phone'
            : enabled
              ? 'listening…'
              : 'waiting for sound';
  return (
    <Animated.View entering={FadeIn.duration(260)} exiting={FadeOut.duration(160)} style={[styles.row, onPaper && styles.paper]} pointerEvents="box-none">
      <View style={[styles.dot, { backgroundColor: source === 'none' ? darkColors.textTertiary : darkColors.accent }]} />
      <Text style={styles.mono} numberOfLines={1}>
        {label}
      </Text>
      <View style={{ flex: 1 }} />
      {Platform.OS === 'android' ? (
        <PressableScale
          onPress={() => {
            haptic.tap();
            toggle('vizPhone');
          }}
          scaleTo={0.94}
          accessibilityRole="switch"
          accessibilityState={{ checked: enabled }}
          accessibilityLabel="Also follow other apps (phone output)"
          style={[styles.chip, enabled && styles.chipOn]}
        >
          <Text style={[styles.mono, { color: enabled ? darkColors.text : darkColors.textSecondary }]}>{enabled ? '● phone' : '○ phone'}</Text>
        </PressableScale>
      ) : null}
    </Animated.View>
  );
});

/**
 * Under the visualizer: which scene this is (swipe sideways to change), and for Element the
 * image it draws — the user's own, or the stand-in.
 */
export const VizScenesBar = memo(function VizScenesBar({ onPaper }: { onPaper?: boolean }) {
  const scene = useSettings((s) => s.vizStyle);
  const setScene = useSettings((s) => s.setVizStyle);
  const custom = useSettings((s) => s.vizElement !== null);
  return (
    <View style={[styles.bar, onPaper && styles.paper]} pointerEvents="box-none">
      <PressableScale
        onPress={() => {
          haptic.tap();
          setScene((scene + 1) % VIZ_SCENES.length);
        }}
        scaleTo={0.96}
        accessibilityRole="button"
        accessibilityLabel={`Visualizer: ${VIZ_SCENES[scene] ?? ''}. Swipe sideways or tap for the next one`}
        style={styles.scenes}
      >
        {VIZ_SCENES.map((name, i) => (
          <View key={name} style={[styles.pip, i === scene && styles.pipOn]} />
        ))}
        <Text style={[styles.mono, { color: darkColors.text, marginLeft: 4 }]}>{VIZ_SCENES[scene]?.toLowerCase()}</Text>
      </PressableScale>
      <View style={{ flex: 1 }} />
      {scene === 1 ? (
        <>
          {custom ? (
            <PressableScale
              onPress={() => {
                haptic.tap();
                resetElement();
              }}
              scaleTo={0.94}
              accessibilityRole="button"
              accessibilityLabel="Use the stand-in image"
              style={styles.chip}
            >
              <Text style={styles.mono}>stand-in</Text>
            </PressableScale>
          ) : null}
          <PressableScale
            onPress={() => {
              haptic.tap();
              void pickElement();
            }}
            scaleTo={0.94}
            accessibilityRole="button"
            accessibilityLabel="Choose the image the visualizer draws"
            style={[styles.chip, styles.chipOn]}
          >
            <Text style={[styles.mono, { color: darkColors.text }]}>choose image</Text>
          </PressableScale>
        </>
      ) : null}
    </View>
  );
});

const styles = StyleSheet.create({
  bar: { flexDirection: 'row', alignItems: 'center', gap: 8, paddingHorizontal: 4 },
  /** Over the Element scene's white paper: a dark backdrop keeps the readout legible. */
  paper: { backgroundColor: 'rgba(0,0,0,0.62)', borderRadius: 18, paddingHorizontal: 10, paddingVertical: 4 },
  scenes: { flexDirection: 'row', alignItems: 'center', gap: 5, paddingVertical: 6, paddingRight: 8 },
  pip: { width: 6, height: 6, borderRadius: 3, backgroundColor: 'rgba(255,255,255,0.28)' },
  pipOn: { width: 16, backgroundColor: darkColors.text },
  row: { flexDirection: 'row', alignItems: 'center', gap: 8, paddingHorizontal: 4 },
  dot: { width: 6, height: 6, borderRadius: 3 },
  mono: { fontFamily: MONO, fontSize: 12, letterSpacing: 0.3, color: darkColors.textSecondary },
  chip: {
    paddingHorizontal: 10,
    paddingVertical: 5,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth * 2,
    borderColor: 'rgba(255,255,255,0.18)',
    backgroundColor: 'rgba(0,0,0,0.35)',
  },
  chipOn: { borderColor: 'rgba(255,90,54,0.55)', backgroundColor: 'rgba(255,90,54,0.16)' },
});
