import { createContext } from 'react';
import type { I18nContextValue } from './I18nContextValue';

export const i18nReactContext = createContext<I18nContextValue>({
  lang: 'en',
  availableLanguages: [
    { code: 'en', name: 'English' },
    { code: 'es', name: 'Español' },
  ],
  setLang: () => undefined,
  t: (key) => key,
});
