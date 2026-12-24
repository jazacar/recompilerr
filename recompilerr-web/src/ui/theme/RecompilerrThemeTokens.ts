import { createContext } from 'react';
import type { ThemeMode } from '../../data/model/ThemeMode';
import { RecompilerrColors } from './RecompilerrColors';
import { RecompilerrDimens } from './RecompilerrDimens';

export const RecompilerrThemeTokens = createContext<{
  mode: ThemeMode;
  resolvedTheme: 'dark' | 'light';
  systemTheme: 'dark' | 'light';
  setMode: (mode: ThemeMode) => void;
  colors: (typeof RecompilerrColors)['dark'] | (typeof RecompilerrColors)['light'];
  dimens: typeof RecompilerrDimens;
}>({
  mode: 'dark',
  resolvedTheme: 'dark',
  systemTheme: 'dark',
  setMode: () => undefined,
  colors: RecompilerrColors.dark,
  dimens: RecompilerrDimens,
});
