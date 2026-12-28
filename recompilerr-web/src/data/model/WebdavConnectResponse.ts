import type { AppSettings } from './AppSettings';
import type { WebdavTestStep } from './WebdavTestStep';

export interface WebdavConnectResponse {
  settings: AppSettings;
  /** False if the server already knew the storage, or if it has files of Recompilerr. */
  is_new_storage: boolean;
  insecure_http: boolean;
  steps: WebdavTestStep[];
  storage_used_bytes?: number | null;
  storage_limit_bytes?: number | null;
}
