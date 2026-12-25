export interface ApiToken {
  id: string;
  user_id: string;
  owner_username?: string | null;
  name: string;
  token_prefix: string;
  created_at: string;
  last_used_at?: string | null;
  expires_at?: string | null;
}
