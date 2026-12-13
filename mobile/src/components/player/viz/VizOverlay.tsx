import { memo } from 'react';
import { Platform, StyleSheet, View } from 'react-native';
import Animated, { FadeIn, FadeOut } from 'react-native-reanimated';
import { haptic } from '@/lib/haptics';
import { useSettings } from '@/settings/store';
import { darkColors } from '@/theme';
import { PressableScale } from '../../ui/PressableScale';
import { Text } from '../../ui/Text';
import type { VizSource } from './Visualizer';

const MONO = Platform.select({ android: 'monospace', ios: 'Menlo', default: 'monospace' });

/**
 * The small terminal-style readout over the visualizer: where the sound comes
 * from, and the switch for following other apps ("phone output").
 */
export const VizOverlay = memo(function VizOverlay({ source, phone }: { source: VizSource; phone: 'off' | 'on' | 'denied' | 'unsupported' }) {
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
    <Animated.View entering={FadeIn.duration(260)} exiting={FadeOut.duration(160)} style={styles.row} pointerEvents="box-none">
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

const styles = StyleSheet.create({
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
