import { useContext } from 'react';
import { RecompilerrThemeTokens } from './RecompilerrThemeTokens';

export function useRecompilerrTheme() {
  return useContext(RecompilerrThemeTokens);
}
