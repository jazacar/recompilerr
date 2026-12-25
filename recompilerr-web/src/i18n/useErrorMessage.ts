import { useCallback } from 'react';
import { describeError } from './describeError';
import { useI18n } from './useI18n';

/** `describeError` in the language of the user. */
export function useErrorMessage(): (err: unknown, fallbackKey?: string) => string {
  const { lang, t } = useI18n();
  return useCallback(
    (err: unknown, fallbackKey?: string) => describeError(err, { lang, t }, fallbackKey),
    [lang, t],
  );
}
