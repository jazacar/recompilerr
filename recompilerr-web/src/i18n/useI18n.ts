import { useContext } from 'react';
import type { I18nContextValue } from './I18nContextValue';
import { i18nReactContext } from './i18nReactContext';

export function useI18n(): I18nContextValue {
  return useContext(i18nReactContext);
}
