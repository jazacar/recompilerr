import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { LanguageCode } from '../data/model/LanguageCode';
import type { LanguageInfo } from '../data/model/LanguageInfo';
import { useAppContainer } from '../di/useAppContainer';
import { AppLogger } from '../util/AppLogger';
import enDict from './en.json';
import esDict from './es.json';
import { i18nReactContext } from './i18nReactContext';

const TAG = 'I18nProvider';
const STORAGE_KEY = 'recompilerr.lang';
const FALLBACK_LANGUAGES: LanguageInfo[] = [
  { code: 'en', name: 'English' },
  { code: 'es', name: 'Español' },
];
const BUNDLED_DICTS: Record<string, Record<string, string>> = {
  es: esDict,
  en: enDict,
};

function sanitizeLanguages(items: LanguageInfo[]): LanguageInfo[] {
  const seen = new Set<string>();
  const valid: LanguageInfo[] = [];
  for (const item of items) {
    const code = typeof item?.code === 'string' ? item.code.trim() : '';
    const name = typeof item?.name === 'string' ? item.name.trim() : '';
    if (!code || !name || seen.has(code)) continue;
    seen.add(code);
    valid.push({ code, name });
  }
  return valid;
}

function persistLang(code: LanguageCode): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, code);
  } catch {
    // Ignore storage write errors
  }
}

export function I18nProvider({
  initialLang,
  children,
}: {
  initialLang?: LanguageCode;
  children: ReactNode;
}) {
  const { i18nRepository } = useAppContainer();

  const [availableLanguages, setAvailableLanguages] = useState<LanguageInfo[]>(FALLBACK_LANGUAGES);
  const [remoteDicts, setRemoteDicts] = useState<Record<string, Record<string, string>>>({});
  const [lang, setLangState] = useState<LanguageCode>(() => {
    if (initialLang) return initialLang;
    try {
      const saved = window.localStorage.getItem(STORAGE_KEY)?.trim();
      if (saved) return saved;
    } catch {
      // Ignore storage access errors
    }
    return 'en';
  });

  const langRef = useRef(lang);
  langRef.current = lang;
  const remoteDictsRef = useRef(remoteDicts);
  remoteDictsRef.current = remoteDicts;
  const latestBundleRequestRef = useRef(0);

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

  useEffect(() => {
    let cancelled = false;

    void i18nRepository
      .listLanguages()
      .then((items) => {
        if (cancelled || !Array.isArray(items)) return;
        const valid = sanitizeLanguages(items);
        if (valid.length === 0) return;

        setAvailableLanguages(valid);
        const current = langRef.current;
        if (!valid.some((item) => item.code === current)) {
          const fallback = valid.find((item) => item.code === 'en')?.code ?? valid[0].code;
          AppLogger.debug(
            TAG,
            `listLanguages - saved language "${current}" unavailable, falling back to "${fallback}"`,
          );
          setLangState(fallback);
          persistLang(fallback);
        }
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          AppLogger.debug(TAG, `listLanguages - keeping fallback languages: ${String(err)}`);
          const current = langRef.current;
          if (!BUNDLED_DICTS[current]) {
            AppLogger.debug(
              TAG,
              `listLanguages - saved language "${current}" is not bundled, falling back to "en"`,
            );
            setLangState('en');
            persistLang('en');
          }
        }
      });

    return () => {
      cancelled = true;
    };
  }, [i18nRepository]);

  useEffect(() => {
    if (remoteDictsRef.current[lang]) return;

    let cancelled = false;
    const requestId = ++latestBundleRequestRef.current;

    void i18nRepository
      .getLanguageBundle(lang)
      .then((bundle) => {
        if (cancelled || latestBundleRequestRef.current !== requestId) return;
        if (!bundle || typeof bundle.messages !== 'object' || bundle.messages === null) return;
        setRemoteDicts((prev) => ({
          ...prev,
          [lang]: bundle.messages,
        }));
      })
      .catch((err: unknown) => {
        if (!cancelled && latestBundleRequestRef.current === requestId) {
          AppLogger.debug(
            TAG,
            `getLanguageBundle - using bundled fallback for "${lang}": ${String(err)}`,
          );
        }
      });

    return () => {
      cancelled = true;
    };
  }, [i18nRepository, lang]);

  const setLang = useCallback((next: LanguageCode) => {
    AppLogger.debug(TAG, `setLang - switching language to ${next}`);
    setLangState(next);
    persistLang(next);
  }, []);

  const t = useCallback(
    (key: string, params?: Record<string, string | number>): string => {
      const template =
        remoteDicts[lang]?.[key] ??
        BUNDLED_DICTS[lang]?.[key] ??
        remoteDicts.en?.[key] ??
        BUNDLED_DICTS.en?.[key] ??
        key;
      if (!params) return template;
      return template.replace(/\{\{(\w+)\}\}/g, (_, token: string) =>
        params[token] !== undefined ? String(params[token]) : `{{${token}}}`,
      );
    },
    [lang, remoteDicts],
  );

  const value = useMemo(
    () => ({ lang, availableLanguages, setLang, t }),
    [lang, availableLanguages, setLang, t],
  );

  return <i18nReactContext.Provider value={value}>{children}</i18nReactContext.Provider>;
}
