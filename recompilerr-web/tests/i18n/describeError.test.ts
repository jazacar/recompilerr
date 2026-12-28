import { describe, expect, it } from 'vitest';
import { API_ERROR_CODES } from '../../src/data/model/ApiErrorCode';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import { ApiError } from '../../src/data/remote/ApiError';
import { HttpError } from '../../src/data/remote/HttpError';
import { NetworkError } from '../../src/data/remote/NetworkError';
import { describeError } from '../../src/i18n/describeError';
import enDict from '../../src/i18n/en.json';
import esDict from '../../src/i18n/es.json';

const DICTS: Record<LanguageCode, Record<string, string>> = { en: enDict, es: esDict };

const i18n = (lang: LanguageCode) => ({
  lang,
  t: (key: string, params: Record<string, string | number> = {}) =>
    (DICTS[lang][key] ?? key).replace(/\{\{(\w+)\}\}/g, (token, name) => String(params[name] ?? token)),
});

const errorKeys = (lang: LanguageCode) =>
  Object.keys(DICTS[lang]).filter((key) => key.startsWith('common_error_') && key !== 'common_error_label');

const placeholders = (text: string) => [...text.matchAll(/\{\{\w+\}\}/g)].map(([p]) => p).sort();

describe('translations of the API errors', () => {
  it.each(API_ERROR_CODES)('has %s in both languages', (code) => {
    const key = `common_error_${code}`;
    expect(DICTS.en[key]).toBeTruthy();
    expect(DICTS.es[key]).toBeTruthy();
  });

  it('has the same keys and placeholders in both languages', () => {
    expect(errorKeys('es').sort()).toEqual(errorKeys('en').sort());
    for (const key of errorKeys('en')) {
      expect(placeholders(DICTS.es[key]), key).toEqual(placeholders(DICTS.en[key]));
    }
  });
});

describe('describeError', () => {
  it('fills in the values of the error', () => {
    const err = new ApiError(400, 'raw', 'password_too_short', undefined, { min: 8 });
    expect(describeError(err, i18n('en'))).toBe('The password must have at least 8 characters.');
    expect(describeError(err, i18n('es'))).toBe('La contraseña debe tener al menos 8 caracteres.');
  });

  it('keeps the text of the server if the code is unknown or a value is missing', () => {
    for (const code of [undefined, 'code_of_a_newer_server', 'password_too_short', 'label', 'network']) {
      expect(describeError(new ApiError(400, 'server text', code), i18n('es'))).toBe('server text');
    }
  });

  it.each([
    [30, { retry_after_secs: 60 }, 'en 30 segundos'],
    [undefined, { retry_after_secs: 45 }, 'en 45 segundos'],
    [undefined, {}, 'más tarde'],
  ])('tells how long the login limit lasts (header %s, values %o)', (header, params, message) => {
    const err = new ApiError(429, 'raw', 'too_many_login_attempts', header, params);
    expect(describeError(err, i18n('es'))).toContain(message);
  });

  it.each([
    ['disk_space_insufficient', 'en', 'not enough disk space on the server (3.20 GB missing)'],
    ['disk_space_insufficient', 'es', 'faltan 3.20 GB'],
    ['disk_space_reserved', 'en', 'Other builds or transfers need the disk space'],
    ['disk_space_reserved', 'es', 'faltan 3.20 GB'],
  ] as const)('tells how much space is missing (%s, %s)', (code, lang, message) => {
    const params = { missing_bytes: 3.2 * 1024 ** 3 };
    expect(describeError(new ApiError(507, 'raw', code, undefined, params), i18n(lang))).toContain(message);
    expect(describeError(new ApiError(507, 'server text', code), i18n(lang))).toBe('server text');
  });

  it.each([
    ['en', 'are using the disk of the server now'],
    ['es', 'están usando ahora el disco'],
  ] as const)('does not tell a size if the server does not know it (%s)', (lang, message) => {
    expect(describeError(new ApiError(507, 'server text', 'disk_busy'), i18n(lang))).toContain(message);
  });

  it('shows what the cloud provider answered', () => {
    const err = new ApiError(400, 'HTTP 403: quota exceeded', 'cloud_provider_error');
    expect(describeError(err, i18n('es'))).toContain('HTTP 403: quota exceeded');
  });

  it.each([
    [new NetworkError(new TypeError('Failed to fetch')), 'No se ha podido conectar'],
    [new HttpError(405), 'Actualízalo a la última versión'],
    [new HttpError(413), 'demasiado grande'],
    [new HttpError(429), 'Demasiadas peticiones'],
    [new HttpError(502), 'El servidor no responde'],
    [new HttpError(422), 'HTTP 422'],
    [new Error('bug in the page'), 'Ha ocurrido un error inesperado'],
  ])('explains %s', (err, message) => {
    expect(describeError(err, i18n('es'))).toContain(message);
  });

  it('uses the fallback of the caller for other errors', () => {
    expect(describeError('?', i18n('en'), 'main_upload_error_failed')).toBe('Upload failed.');
  });
});
