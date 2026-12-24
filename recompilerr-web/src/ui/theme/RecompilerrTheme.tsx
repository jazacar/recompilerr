import { useCallback, useEffect, useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import type { ThemeMode } from '../../data/model/ThemeMode';
import { AppLogger } from '../../util/AppLogger';
import { RecompilerrColors } from './RecompilerrColors';
import { RecompilerrDimens } from './RecompilerrDimens';
import { RecompilerrThemeTokens } from './RecompilerrThemeTokens';

const TAG = 'RecompilerrTheme';
const STORAGE_KEY = 'recompilerr.color-scheme';

export function RecompilerrTheme({ children }: { children: ReactNode }) {
  const [systemTheme, setSystemTheme] = useState<'dark' | 'light'>(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
      return 'dark';
    }
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  });

  const [mode, setModeState] = useState<ThemeMode>(() => {
    if (typeof window === 'undefined') return 'dark';
    try {
      const saved = window.localStorage.getItem(STORAGE_KEY);
      if (saved === 'light') return 'light';
      if (saved === 'light dark') return 'auto';
      if (saved === 'dark') return 'dark';
    } catch {
      // Storage blocked
    }
    return 'dark';
  });

  const resolvedTheme: 'dark' | 'light' = mode === 'auto' ? systemTheme : mode;

  useEffect(() => {
    const metaContent = mode === 'auto' ? 'light dark' : mode;
    const meta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
    if (meta) {
      meta.content = metaContent;
    }
    document.documentElement.dataset.theme = resolvedTheme;
  }, [mode, resolvedTheme]);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(prefers-color-scheme: light)');
    const handleMediaChange = (event: MediaQueryListEvent) => {
      // Never clear a pinned user choice when the OS changes scheme!
      setSystemTheme(event.matches ? 'light' : 'dark');
    };
    mq.addEventListener('change', handleMediaChange);
    return () => {
      mq.removeEventListener('change', handleMediaChange);
    };
  }, []);

  useEffect(() => {
    if (typeof window === 'undefined') return;
    const handleStorage = (event: StorageEvent) => {
      if (event.key !== STORAGE_KEY) return;
      const next: ThemeMode =
        event.newValue === 'light'
          ? 'light'
          : event.newValue === 'light dark'
            ? 'auto'
            : 'dark';
      AppLogger.debug(TAG, `handleStorage - synced theme across tabs mode=${next}`);
      setModeState(next);
    };
    window.addEventListener('storage', handleStorage);
    return () => {
      window.removeEventListener('storage', handleStorage);
    };
  }, []);

  const setMode = useCallback((next: ThemeMode) => {
    AppLogger.debug(TAG, `setMode - setting theme mode=${next}`);
    setModeState(next);
    try {
      const stored = next === 'auto' ? 'light dark' : next;
      window.localStorage.setItem(STORAGE_KEY, stored);
    } catch {
      // Storage blocked; theme still applies in DOM
    }
  }, []);

  const value = useMemo(
    () => ({
      mode,
      resolvedTheme,
      systemTheme,
      setMode,
      colors: resolvedTheme === 'light' ? RecompilerrColors.light : RecompilerrColors.dark,
      dimens: RecompilerrDimens,
    }),
    [mode, resolvedTheme, systemTheme, setMode],
  );

  return (
    <RecompilerrThemeTokens.Provider value={value}>{children}</RecompilerrThemeTokens.Provider>
  );
}
