import { useCallback, useEffect, useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import type { LanguageCode } from '../data/model/LanguageCode';
import { AppLogger } from '../util/AppLogger';
import enDict from './en.json';
import esDict from './es.json';
import { i18nReactContext } from './i18nReactContext';

const TAG = 'I18nProvider';
const STORAGE_KEY = 'recompilerr.lang';
const DICTS: Record<LanguageCode, Record<string, string>> = {
  es: esDict,
  en: enDict,
};

export function I18nProvider({
  initialLang,
  children,
}: {
  initialLang?: LanguageCode;
  children: ReactNode;
}) {
  const [lang, setLangState] = useState<LanguageCode>(() => {
    if (initialLang) return initialLang;
    try {
      const saved = window.localStorage.getItem(STORAGE_KEY);
      if (saved === 'en' || saved === 'es') return saved;
    } catch {
      // Ignore storage access errors
    }
    return 'en';
  });

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

  const setLang = useCallback((next: LanguageCode) => {
    AppLogger.debug(TAG, `setLang - switching language to ${next}`);
    setLangState(next);
    try {
      window.localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // Ignore storage write errors
    }
  }, []);

  const t = useCallback(
    (key: string, params?: Record<string, string | number>): string => {
      const template = DICTS[lang][key] ?? DICTS.en[key] ?? key;
      if (!params) return template;
      return template.replace(/\{\{(\w+)\}\}/g, (_, token: string) =>
        params[token] !== undefined ? String(params[token]) : `{{${token}}}`,
      );
    },
    [lang],
  );

  const value = useMemo(() => ({ lang, setLang, t }), [lang, setLang, t]);

  return <i18nReactContext.Provider value={value}>{children}</i18nReactContext.Provider>;
}
