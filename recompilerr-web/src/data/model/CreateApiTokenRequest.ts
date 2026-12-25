export interface CreateApiTokenRequest {
  name: string;
  expires_at?: string;
  expires_in_days?: number;
}
