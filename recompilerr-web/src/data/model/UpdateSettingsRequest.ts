import type { AiConfigMode } from './AiConfigMode';
import type { AiProviderId } from './AiProviderId';
import type { AiTransportMode } from './AiTransportMode';
import type { BuildCacheMode } from './BuildCacheMode';
import type { CloudProviderId } from './CloudProviderId';
import type { QuietRule } from './QuietRule';
import type { StorageBackendMode } from './StorageBackendMode';
import type { TargetOsConfig } from './TargetOsConfig';

export interface UpdateSettingsRequest {
  opencode_token?: string;
  opencode_model?: string;
  opencode_fallback_model?: string;
  ai_provider?: AiProviderId;
  ai_transport?: AiTransportMode;
  ai_model?: string;
  ai_api_key?: string;
  ai_config_mode?: AiConfigMode;
  github_token?: string;
  cpu_assigned?: number;
  concurrency?: number;
  check_frequency?: string;
  auto_recompile?: boolean;
  retention?: string;
  build_cache_mode?: BuildCacheMode;
  quiet_enabled?: boolean;
  quiet_rules?: QuietRule[];
  target_os?: TargetOsConfig;
  cloud_storage_backend?: StorageBackendMode;
  cloud_active_provider?: CloudProviderId;
  cloud_client_id?: string;
  cloud_client_secret?: string;
  cloud_zip_password?: string;
  cloud_encrypt_files?: boolean;
  cloud_roms_folder_name?: string;
  cloud_builds_folder_name?: string;
  cloud_exports_folder_name?: string;
  api_auth_required?: boolean;
}
