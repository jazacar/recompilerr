import type { ServerMode } from './ServerMode';
import type { StorageStatus } from './StorageStatus';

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
  storage: StorageStatus;
}
