import type { OpenCodeLocalStats } from './OpenCodeLocalStats';
import type { OpenCodeQuotaWindow } from './OpenCodeQuotaWindow';

export interface OpenCodeUsageResponse {
  quota_available: boolean;
  quota_source: string;
  quota_message?: string | null;
  rolling_5h?: OpenCodeQuotaWindow | null;
  weekly?: OpenCodeQuotaWindow | null;
  monthly?: OpenCodeQuotaWindow | null;
  local_stats?: OpenCodeLocalStats | null;
  fetched_at: string;
}
