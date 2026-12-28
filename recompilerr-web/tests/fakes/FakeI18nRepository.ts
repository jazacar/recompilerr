import type { LanguageBundle } from '../../src/data/model/LanguageBundle';
import type { LanguageInfo } from '../../src/data/model/LanguageInfo';
import { ApiError } from '../../src/data/remote/ApiError';
import type { I18nRepository } from '../../src/data/repo/I18nRepository';
import enDict from '../../src/i18n/en.json';
import esDict from '../../src/i18n/es.json';

const DEFAULT_LANGUAGES: LanguageInfo[] = [
  { code: 'en', name: 'English' },
  { code: 'es', name: 'Español' },
];

const DEFAULT_BUNDLES: Record<string, Record<string, string>> = {
  en: enDict,
  es: esDict,
};

export class FakeI18nRepository implements I18nRepository {
  languages: LanguageInfo[];
  bundles: Record<string, Record<string, string>>;
  shouldFailList = false;
  shouldFailBundle = false;
  requestedBundles: string[] = [];

  constructor(
    languages?: LanguageInfo[],
    bundles?: Record<string, Record<string, string>>,
  ) {
    this.languages = languages ? languages.map((l) => ({ ...l })) : DEFAULT_LANGUAGES.map((l) => ({ ...l }));
    this.bundles = {
      ...DEFAULT_BUNDLES,
      ...(bundles ?? {}),
    };
  }

  async listLanguages(): Promise<LanguageInfo[]> {
    if (this.shouldFailList) {
      throw new ApiError(503, 'Languages unavailable');
    }
    return this.languages.map((l) => ({ ...l }));
  }

  async getLanguageBundle(code: string): Promise<LanguageBundle> {
    this.requestedBundles.push(code);
    if (this.shouldFailBundle) {
      throw new ApiError(503, 'Language bundle unavailable');
    }
    const info = this.languages.find((l) => l.code === code);
    const messages = this.bundles[code];
    if (!info || !messages) {
      throw new ApiError(404, `Language not found: ${code}`, 'language_not_found');
    }
    return {
      code: info.code,
      name: info.name,
      messages: { ...messages },
    };
  }
}
