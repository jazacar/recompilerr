export interface CloudTestResponse {
  ok: boolean;
  email?: string | null;
  display_name?: string | null;
  storage_used_bytes?: number | null;
  storage_limit_bytes?: number | null;
  /** In English. */
  message: string;
  /** Why it failed, as in the body of an error. */
  code?: string;
  params?: Record<string, string | number>;
}
