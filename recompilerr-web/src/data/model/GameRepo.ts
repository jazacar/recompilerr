export interface GameRepo {
  name: string;
  url: string;
  commit_hash: string;
  version: string;
  last_check_at?: string | null;
  next_check_at?: string | null;
}
