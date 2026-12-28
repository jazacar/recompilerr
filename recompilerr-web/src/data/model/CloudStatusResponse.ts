import type { CloudOAuthMode } from './CloudOAuthMode';
import type { CloudProviderId } from './CloudProviderId';
import type { CloudProviderInfo } from './CloudProviderInfo';
import type { StorageBackendMode } from './StorageBackendMode';
import type { WebdavInfo } from './WebdavInfo';

export interface CloudStatusResponse {
  storage_backend: StorageBackendMode;
  active_provider: CloudProviderId;
  oauth_mode?: CloudOAuthMode;
  oauth_broker_available?: boolean;
  picker_available?: boolean;
  connected: boolean;
  zip_password_set: boolean;
  account_email?: string | null;
  roms_folder_name: string;
  builds_folder_name: string;
  exports_folder_name: string;
  providers: CloudProviderInfo[];
  webdav?: WebdavInfo | null;
}
