export interface CloudTestResponse {
  ok: boolean;
  email?: string | null;
  display_name?: string | null;
  storage_used_bytes?: number | null;
  storage_limit_bytes?: number | null;
  message: string;
}
