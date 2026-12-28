import { AppLogger } from '../../util/AppLogger';
import type { LanguageBundle } from '../model/LanguageBundle';
import type { LanguageInfo } from '../model/LanguageInfo';
import type { ApiClient } from '../remote/ApiClient';
import type { I18nRepository } from './I18nRepository';

const TAG = 'I18nRepositoryImpl';

export class I18nRepositoryImpl implements I18nRepository {
  private readonly apiClient: ApiClient;

  constructor(apiClient: ApiClient) {
    this.apiClient = apiClient;
  }

  async listLanguages(): Promise<LanguageInfo[]> {
    AppLogger.trace(TAG, 'listLanguages - loading available languages');
    return this.apiClient.requestJson<LanguageInfo[]>('/api/v1/i18n/languages', {
      background: true,
    });
  }

  async getLanguageBundle(code: string): Promise<LanguageBundle> {
    AppLogger.trace(TAG, `getLanguageBundle - loading bundle for code=${code}`);
    return this.apiClient.requestJson<LanguageBundle>(
      `/api/v1/i18n/${encodeURIComponent(code)}`,
      { background: true },
    );
  }
}
