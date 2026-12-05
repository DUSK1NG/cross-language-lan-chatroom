import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { usePrefersReducedMotion } from '../lib/motion';

export type ThemePreference = 'system' | 'light' | 'dark';
export type AccentPreset = 'blue' | 'green' | 'violet' | 'orange' | 'rose';
export type SizePreference = 'small' | 'medium' | 'large';
export type MotionPreference = 'system' | 'on' | 'off';
export type NewTextMotion = 'fade' | 'instant';
export type BubbleMotion = 'pop' | 'morph' | 'rise' | 'fly';
export type ScrollMotion = 'smooth' | 'jump';
/** Where the desktop app looks for updates: GitHub releases, or the mirror for networks that cannot reach it. */
export type UpdateSource = 'github' | 'mirror';

export type AppSettings = {
  showSendTime: boolean;
  theme: ThemePreference;
  accent: AccentPreset;
  messageSize: SizePreference;
  bubbleRadius: SizePreference;
  motionPreference: MotionPreference;
  newText: NewTextMotion;
  bubbleMotion: BubbleMotion;
  scrollMotion: ScrollMotion;
  caretMotion: boolean;
  updateSource: UpdateSource;
  mutedConversations: string[];
  autoReceiveOwnDevices: boolean;
};

const STORAGE_KEY = 'lan-chat.settings';
const SETTINGS_EVENT = 'lan-chat-settings-changed';
const defaults: AppSettings = {
  showSendTime: true, theme: 'system', accent: 'orange', messageSize: 'medium', bubbleRadius: 'medium',
  motionPreference: 'system',
  newText: 'fade', bubbleMotion: 'fly', scrollMotion: 'smooth', caretMotion: true, updateSource: 'github',
  mutedConversations: [], autoReceiveOwnDevices: false
};
const themes: ThemePreference[] = ['system', 'light', 'dark'];
export const accentPresets: AccentPreset[] = ['blue', 'green', 'violet', 'orange', 'rose'];
const sizes: SizePreference[] = ['small', 'medium', 'large'];
const motionPreferences: MotionPreference[] = ['system', 'on', 'off'];
const newTextMotions: NewTextMotion[] = ['fade', 'instant'];
const bubbleMotions: BubbleMotion[] = ['pop', 'morph', 'rise', 'fly'];
const scrollMotions: ScrollMotion[] = ['smooth', 'jump'];
const updateSources: UpdateSource[] = ['github', 'mirror'];

/** Resolves whether UI animations/effects should play, allowing explicit in-app override over OS reduced motion. */
export function resolveEffectiveEffects(
  preference: MotionPreference,
  performanceEffectsEnabled: boolean,
  systemReducedMotion: boolean
): boolean {
  if (!performanceEffectsEnabled) return false;
  if (preference === 'off') return false;
  if (preference === 'on') return true;
  return !systemReducedMotion;
}

/** Reactive effective motion gate shared by App, MessageList, and Settings. */
export function useResolvedEffects(preference: MotionPreference, performanceEffectsEnabled: boolean): boolean {
  const reducedMotion = usePrefersReducedMotion();
  return resolveEffectiveEffects(preference, performanceEffectsEnabled, reducedMotion);
}

/** Drops unknown values from storage so a hand-edited or older entry cannot break the UI. */
function sanitize(settings: AppSettings): AppSettings {
  return {
    showSendTime: settings.showSendTime !== false,
    theme: themes.includes(settings.theme) ? settings.theme : defaults.theme,
    accent: accentPresets.includes(settings.accent) ? settings.accent : defaults.accent,
    messageSize: sizes.includes(settings.messageSize) ? settings.messageSize : defaults.messageSize,
    bubbleRadius: sizes.includes(settings.bubbleRadius) ? settings.bubbleRadius : defaults.bubbleRadius,
    motionPreference: motionPreferences.includes(settings.motionPreference) ? settings.motionPreference : defaults.motionPreference,
    newText: newTextMotions.includes(settings.newText) ? settings.newText : defaults.newText,
    bubbleMotion: bubbleMotions.includes(settings.bubbleMotion) ? settings.bubbleMotion
      : (settings.bubbleMotion as string) === 'grow' ? 'pop' : defaults.bubbleMotion,
    scrollMotion: scrollMotions.includes(settings.scrollMotion) ? settings.scrollMotion : defaults.scrollMotion,
    caretMotion: settings.caretMotion !== false,
    updateSource: updateSources.includes(settings.updateSource) ? settings.updateSource : defaults.updateSource,
    mutedConversations: Array.isArray(settings.mutedConversations)
      ? Array.from(new Set(settings.mutedConversations.filter((key): key is string => typeof key === 'string' && key.trim().length > 0)))
      : defaults.mutedConversations,
    autoReceiveOwnDevices: settings.autoReceiveOwnDevices === true
  };
}

export function getAppSettings(): AppSettings {
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (!saved) {
      const showSendTime = window.localStorage.getItem('lan-chat.showSendTime');
      return showSendTime === null ? defaults : { ...defaults, showSendTime: showSendTime !== 'false' };
    }
    return sanitize({ ...defaults, ...(JSON.parse(saved) as Partial<AppSettings>) });
  } catch {
    return defaults;
  }
}

export function saveAppSettings(settings: AppSettings) {
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
  window.localStorage.setItem('lan-chat.showSendTime', String(settings.showSendTime));
  window.dispatchEvent(new CustomEvent(SETTINGS_EVENT));
}

export function toggleConversationMuted(conversationKey: string): boolean {
  const current = getAppSettings();
  const exists = current.mutedConversations.includes(conversationKey);
  const mutedConversations = exists
    ? current.mutedConversations.filter((key) => key !== conversationKey)
    : [...current.mutedConversations, conversationKey];
  saveAppSettings({ ...current, mutedConversations });
  return !exists;
}

export function useAppSettings() {
  const [settings, setSettings] = useState<AppSettings>(() => getAppSettings());

  useEffect(() => {
    const refresh = () => setSettings(getAppSettings());
    window.addEventListener(SETTINGS_EVENT, refresh);
    window.addEventListener('storage', refresh);
    return () => {
      window.removeEventListener(SETTINGS_EVENT, refresh);
      window.removeEventListener('storage', refresh);
    };
  }, []);

  return settings;
}

/** Mirrors the appearance settings onto `<html>` so tokens.css can switch presets. */
export function useAppearanceAttributes(settings: AppSettings) {
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.dataset.accent = settings.accent;
    root.dataset.messageSize = settings.messageSize;
    root.dataset.bubbleRadius = settings.bubbleRadius;
    root.dataset.newText = settings.newText;
    root.dataset.bubbleMotion = settings.bubbleMotion;
    root.dataset.scrollMotion = settings.scrollMotion;
  }, [settings.accent, settings.messageSize, settings.bubbleRadius, settings.newText, settings.bubbleMotion, settings.scrollMotion]);
}

/**
 * Resolves the theme preference, keeps `<html data-theme>` in sync (following the OS when set
 * to "system") and returns the resolved theme.
 */
export function useResolvedTheme(preference: ThemePreference): 'dark' | 'light' {
  const media = useMemo(() => (typeof window.matchMedia === 'function' ? window.matchMedia('(prefers-color-scheme: dark)') : null), []);
  const [systemDark, setSystemDark] = useState(() => media?.matches ?? true);
  const firstRunRef = useRef(true);

  useEffect(() => {
    if (!media) return undefined;
    const update = () => setSystemDark(media.matches);
    update();
    media.addEventListener?.('change', update);
    return () => media.removeEventListener?.('change', update);
  }, [media]);

  const resolved = preference === 'system' ? (systemDark ? 'dark' : 'light') : preference;

  useEffect(() => {
    const root = document.documentElement;
    // Cross-fade colours only when the user actually switches theme, never on first paint.
    if (!firstRunRef.current) {
      root.classList.add('theme-transition');
      window.setTimeout(() => root.classList.remove('theme-transition'), 300);
    }
    firstRunRef.current = false;
    root.dataset.theme = resolved;
  }, [resolved]);

  return resolved;
}
