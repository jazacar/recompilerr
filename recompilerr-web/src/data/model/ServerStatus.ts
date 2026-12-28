import type { AiConfigMode } from './AiConfigMode';
import type { CloudProviderId } from './CloudProviderId';
import type { ServerMode } from './ServerMode';
import type { StorageBackendMode } from './StorageBackendMode';
import type { StorageStatus } from './StorageStatus';
import type { TargetOsConfig } from './TargetOsConfig';

export interface ServerStatus {
  version: string;
  mode: ServerMode;
  cpu_assigned: number;
  cpu_total: number;
  concurrency: number;
  queue_count: number;
  /** Jobs running now. */
  active_jobs: number;
  quiet_active: boolean;
  quiet_resume_time?: string | null;
  runner_mode: string;
  /** Whether builds run away from the data of the server. Only administrators get it. */
  builds_isolated?: boolean;
  /** Whether the build worker is connected. Only administrators get it, if the server uses one. */
  worker_online?: boolean;
  /** Enabled platforms. Older servers do not send it. */
  target_os?: TargetOsConfig;
  storage: StorageStatus;
  /** Active storage mode. Older servers do not send it. */
  storage_backend?: StorageBackendMode;
  /** Provider that stores the games, or null in local mode. */
  active_cloud_provider?: CloudProviderId | null;
  /** WebDAV storage that has the games, or null with any other. Older servers do not send it. */
  storage_id?: string | null;
  cloud_connected?: boolean;
  ai_config_mode?: AiConfigMode;
}
