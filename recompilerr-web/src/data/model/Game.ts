import type { BuildActivity } from './BuildActivity';
import type { GameBuildArtifact } from './GameBuildArtifact';
import type { GameLogEntry } from './GameLogEntry';
import type { GameOsReady } from './GameOsReady';
import type { GameRepo } from './GameRepo';
import type { GameStatus } from './GameStatus';
import type { GameStrategy } from './GameStrategy';
import type { PendingUpload } from './PendingUpload';
import type { PlatformRepoAssignment } from './PlatformRepoAssignment';

export interface Game {
  id: string;
  console_id: string;
  title: string;
  initials?: string;
  title_id: string;
  cover_url?: string | null;
  status: GameStatus;
  progress: number;
  progress_label?: string | null;
  queue_position?: number | null;
  phase_index: number;
  /** Time of the last build output, while a running build stays silent for too long */
  stalled_since?: string | null;
  /** Only while a build is running */
  build_activity?: BuildActivity | null;
  updated_at: string;
  latest_build_at?: string | null;
  latest_build_size_bytes?: number;
  rom_file_name?: string | null;
  rom_size_bytes?: number;
  has_build: boolean;
  os_ready: GameOsReady;
  repo?: GameRepo | null;
  platform_repos?: PlatformRepoAssignment[];
  update_summary?: string | null;
  error_diagnosis?: string | null;
  improvements?: string[];
  strategy?: GameStrategy | null;
  builds?: GameBuildArtifact[];
  /** Finished builds that are not in the cloud yet. Older servers do not send it. */
  pending_uploads?: PendingUpload[];
  logs?: GameLogEntry[];
}
