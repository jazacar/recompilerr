import type { AiProviderId } from './AiProviderId';
import type { AiTransportMode } from './AiTransportMode';
import type { OpenCodeLocalStats } from './OpenCodeLocalStats';
import type { OpenCodeQuotaWindow } from './OpenCodeQuotaWindow';

export interface AiUsageResponse {
  provider: AiProviderId;
  transport: AiTransportMode;
  quota_available: boolean;
  quota_source: string;
  quota_message?: string | null;
  rolling_5h?: OpenCodeQuotaWindow | null;
  weekly?: OpenCodeQuotaWindow | null;
  monthly?: OpenCodeQuotaWindow | null;
  key_usage_usd?: number | null;
  key_limit_usd?: number | null;
  key_remaining_usd?: number | null;
  local_stats?: OpenCodeLocalStats | null;
  fetched_at: string;
}
