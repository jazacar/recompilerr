import { createContext } from 'react';
import type { I18nContextValue } from './I18nContextValue';

export const i18nReactContext = createContext<I18nContextValue>({
  lang: 'es',
  setLang: () => undefined,
  t: (key) => key,
});
