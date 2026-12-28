import type { CloudOAuthMode } from './CloudOAuthMode';
import type { CloudProviderId } from './CloudProviderId';
import type { StorageBackendMode } from './StorageBackendMode';
import type { WebdavConfig } from './WebdavConfig';

export interface CloudConfig {
  storage_backend: StorageBackendMode;
  active_provider: CloudProviderId;
  oauth_mode?: CloudOAuthMode;
  connected: boolean;
  account_email?: string | null;
  client_id?: string | null;
  client_secret_set: boolean;
  client_secret_masked?: string | null;
  refresh_token_set: boolean;
  zip_password_set: boolean;
  zip_password_masked?: string | null;
  roms_folder_id?: string | null;
  roms_folder_name: string;
  builds_folder_id?: string | null;
  builds_folder_name: string;
  exports_folder_id?: string | null;
  exports_folder_name: string;
  /** Also while another provider is active. Older servers do not send it. */
  webdav?: WebdavConfig | null;
}
