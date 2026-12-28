import type { LanguageCode } from '../data/model/LanguageCode';
import type { LanguageInfo } from '../data/model/LanguageInfo';

export interface I18nContextValue {
  lang: LanguageCode;
  availableLanguages: LanguageInfo[];
  setLang: (lang: LanguageCode) => void;
  t: (key: string, params?: Record<string, string | number>) => string;
}
