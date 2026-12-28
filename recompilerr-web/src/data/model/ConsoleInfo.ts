import type { FirmwareSummary } from './FirmwareSummary';

export interface ConsoleInfo {
  id: string;
  name: string;
  short_name: string;
  enabled: boolean;
  future: boolean;
  aux_status: string;
  aux_file_summary: string;
  /** `configured`, `missing` or `pending`. Older servers do not have it. */
  firmware_status?: string;
  firmware_summary?: FirmwareSummary | null;
  game_count: number;
}
