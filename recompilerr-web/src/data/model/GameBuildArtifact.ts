export interface GameBuildArtifact {
  id: string;
  game_id?: string;
  version: string;
  commit_hash: string;
  target_os: string;
  file_name?: string;
  size_bytes?: number;
  sha256?: string;
  created_at?: string | null;
  is_current: boolean;
  repo_name?: string | null;
  repo_url?: string | null;
}
