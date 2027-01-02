import type { GpuVendor } from './GpuVendor';

export interface GameBuildArtifact {
  id: string;
  game_id?: string;
  version: string;
  commit_hash: string;
  target_os: string;
  gpu_vendor?: GpuVendor | null;
  file_name?: string;
  size_bytes?: number;
  sha256?: string;
  created_at?: string | null;
  is_current: boolean;
  /** Whether its .zip has the ZIP password. Older servers do not say it. */
  encrypted?: boolean;
  repo_name?: string | null;
  repo_url?: string | null;
}
