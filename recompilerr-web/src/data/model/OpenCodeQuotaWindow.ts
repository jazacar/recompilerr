export interface OpenCodeQuotaWindow {
  status: string;
  used_percent: number;
  remaining_percent: number;
  resets_at?: string | null;
}
