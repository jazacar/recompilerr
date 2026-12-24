import type { ServerMode } from './ServerMode';
import type { StorageStatus } from './StorageStatus';
import type { TargetOsConfig } from './TargetOsConfig';

export interface ServerStatus {
  version: string;
  mode: ServerMode;
  cpu_assigned: number;
  cpu_total: number;
  concurrency: number;
  queue_count: number;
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
}
