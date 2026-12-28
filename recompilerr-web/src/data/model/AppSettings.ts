import type { AiConfig } from './AiConfig';
import type { AiConfigMode } from './AiConfigMode';
import type { BuildCacheMode } from './BuildCacheMode';
import type { CloudConfig } from './CloudConfig';
import type { QuietRule } from './QuietRule';
import type { TargetOsConfig } from './TargetOsConfig';

export interface AppSettings {
  opencode_connected: boolean;
  opencode_model: string;
  opencode_fallback_model: string;
  opencode_token_masked: string;
  opencode_token_set: boolean;
  github_token_masked: string;
  github_token_set: boolean;
  cpu_assigned: number;
  concurrency: number;
  check_frequency: string;
  auto_recompile: boolean;
  retention: string;
  /** Older servers do not send it. */
  build_cache_mode?: BuildCacheMode;
  quiet_enabled: boolean;
  quiet_rules: QuietRule[];
  target_os: TargetOsConfig;
  ai?: AiConfig;
  ai_config_mode?: AiConfigMode;
  cloud?: CloudConfig;
  api_auth_required?: boolean;
  api_unauthenticated_admin_user_id?: string | null;
  api_unauthenticated_admin_username?: string | null;
  api_auth_forced_by_env?: boolean;
}
