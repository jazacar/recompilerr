import type { LanguageBundle } from '../model/LanguageBundle';
import type { LanguageInfo } from '../model/LanguageInfo';

export interface I18nRepository {
  listLanguages(): Promise<LanguageInfo[]>;
  getLanguageBundle(code: string): Promise<LanguageBundle>;
}
