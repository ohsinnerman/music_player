import Constants from 'expo-constants';
import { create } from 'zustand';
import { persist } from 'zustand/middleware';
import { persistStorage } from '@/lib/storage';

const extra = (Constants.expoConfig?.extra ?? {}) as { apiUrl?: string; allowCleartext?: boolean };
export const BUILD_API_URL = (extra.apiUrl ?? '').replace(/\/+$/, '');
export const ALLOW_CLEARTEXT = !!extra.allowCleartext;

export type ThemeMode = 'system' | 'light' | 'dark';

export type UrlProblem = 'empty' | 'invalid' | 'insecure' | null;

/** Validate a server URL. Plain http is refused unless the build explicitly allows it (LAN testing). */
export function checkServerUrl(raw: string): { url: string; problem: UrlProblem } {
  const trimmed = raw.trim().replace(/\/+$/, '');
  if (!trimmed) return { url: '', problem: 'empty' };
  let u: URL;
  try {
    u = new URL(trimmed);
  } catch {
    return { url: trimmed, problem: 'invalid' };
  }
  if (u.protocol !== 'https:' && u.protocol !== 'http:') return { url: trimmed, problem: 'invalid' };
  if (u.username || u.password) return { url: trimmed, problem: 'invalid' };
  if (u.protocol === 'http:' && !ALLOW_CLEARTEXT) return { url: trimmed, problem: 'insecure' };
  return { url: `${u.protocol}//${u.host}${u.pathname.replace(/\/+$/, '')}`, problem: null };
}

interface SettingsState {
  serverUrl: string;
  onboarded: boolean;
  haptics: boolean;
  /** Animated artwork background in the player. */
  livingBackground: boolean;
  /** Let the server "listen" to a short clip of an imported song to identify it. */
  aiListen: boolean;
  /** Visualizer: also follow the phone's output (other apps), not only Aura's own playback. */
  vizPhone: boolean;
  /** Visualizer scene: 0 Currents (dots), 1 Element (ASCII). */
  vizStyle: number;
  /** Image the Element visualizer draws (a copy in the app's files), or null for the stand-in. */
  vizElement: string | null;
  setVizStyle: (n: number) => void;
  setVizElement: (uri: string | null) => void;
  recentSearches: string[];
  themeMode: ThemeMode;
  setThemeMode: (m: ThemeMode) => void;
  setServerUrl: (url: string) => void;
  setOnboarded: (v: boolean) => void;
  toggle: (key: 'haptics' | 'livingBackground' | 'aiListen' | 'vizPhone') => void;
  pushRecentSearch: (q: string) => void;
  clearRecentSearches: () => void;
}

export const useSettings = create<SettingsState>()(
  persist(
    (set) => ({
      serverUrl: BUILD_API_URL,
      onboarded: false,
      haptics: true,
      livingBackground: true,
      aiListen: true,
      vizPhone: false,
      vizStyle: 0,
      vizElement: null,
      setVizStyle: (vizStyle) => set({ vizStyle }),
      setVizElement: (vizElement) => set({ vizElement }),
      recentSearches: [],
      themeMode: 'system',
      setThemeMode: (themeMode) => set({ themeMode }),
      setServerUrl: (serverUrl) => set({ serverUrl }),
      setOnboarded: (onboarded) => set({ onboarded }),
      toggle: (key) => set((s) => ({ [key]: !s[key] }) as Partial<SettingsState>),
      pushRecentSearch: (q) =>
        set((s) => {
          const v = q.trim();
          if (!v) return s;
          return { recentSearches: [v, ...s.recentSearches.filter((x) => x.toLowerCase() !== v.toLowerCase())].slice(0, 12) };
        }),
      clearRecentSearches: () => set({ recentSearches: [] }),
    }),
    {
      name: 'aura.settings',
      storage: persistStorage,
      version: 3,
      // v1 "Reduce transparency" and v2 "glass" / "hazeGlass" belonged to the glass chrome, removed in 1.2.6.
      migrate: (persisted) => {
        const s = (persisted ?? {}) as Record<string, unknown>;
        delete s.reduceTransparency;
        delete s.glass;
        delete s.hazeGlass;
        return s as unknown as SettingsState;
      },
      partialize: ({ serverUrl, onboarded, haptics, livingBackground, aiListen, vizPhone, vizStyle, vizElement, recentSearches, themeMode }) => ({
        aiListen,
        vizPhone,
        vizStyle,
        vizElement,
        themeMode,
        serverUrl,
        onboarded,
        haptics,
        livingBackground,
        recentSearches,
      }),
    },
  ),
);

export const getServerUrl = () => useSettings.getState().serverUrl || BUILD_API_URL;
