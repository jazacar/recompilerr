import { API_ERROR_CODES } from '../data/model/ApiErrorCode';
import { ApiError } from '../data/remote/ApiError';
import { HttpError } from '../data/remote/HttpError';
import { NetworkError } from '../data/remote/NetworkError';
import { FormatHelper } from '../util/FormatHelper';
import type { I18nContextValue } from './I18nContextValue';

const KNOWN_CODES: ReadonlySet<string> = new Set(API_ERROR_CODES);

/**
 * Text of an error in the selected language. An API error with a code or values that this version
 * does not know keeps the English text of the server.
 */
export function describeError(
  err: unknown,
  { lang, t }: Pick<I18nContextValue, 'lang' | 't'>,
  fallbackKey = 'common_unknown_error',
): string {
  if (err instanceof NetworkError) return t('common_error_network');
  if (err instanceof HttpError) {
    // The server is older than this web, and does not have the function yet
    if (err.status === 405) return t('common_error_server_outdated');
    if (err.status === 413) return t('common_error_request_too_large');
    if (err.status === 429) return t('common_error_too_many_requests');
    if ([502, 503, 504].includes(err.status)) return t('common_error_server_unavailable');
    return t('common_error_http', { status: err.status });
  }
  if (!(err instanceof ApiError)) return t(fallbackKey);
  if (!err.code || !KNOWN_CODES.has(err.code)) return err.message;

  let key = `common_error_${err.code}`;
  // `detail` is for the errors of other services, which nobody can translate
  const params: Record<string, string | number> = { ...err.params, detail: err.message };
  if (err.code === 'too_many_login_attempts') {
    // A proxy can remove the header
    const seconds = err.retryAfterSeconds ?? Number(err.params.retry_after_secs);
    if (seconds > 0) params.wait = FormatHelper.formatWait(seconds, lang);
    else key += '_no_wait';
  }
  if (err.params.missing_bytes !== undefined) {
    params.missing = FormatHelper.formatBytes(Number(err.params.missing_bytes));
  }
  const placeholders = [...t(key).matchAll(/\{\{(\w+)\}\}/g)].map(([, name]) => name);
  return placeholders.every((name) => params[name] !== undefined) ? t(key, params) : err.message;
}
