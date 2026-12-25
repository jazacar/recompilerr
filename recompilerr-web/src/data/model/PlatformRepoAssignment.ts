import type { GameRepo } from './GameRepo';
import type { GameStrategy } from './GameStrategy';
import type { PlatformRepoStatus } from './PlatformRepoStatus';
import type { TargetOsId } from './TargetOsId';
import type { UpstreamProjectMetadata } from './UpstreamProjectMetadata';

export interface PlatformRepoAssignment {
  target_os: TargetOsId;
  status: PlatformRepoStatus;
  repo?: GameRepo | null;
  strategy?: GameStrategy | null;
  selection_reason?: string | null;
  compatibility_note?: string | null;
  improvements: string[];
  upstream?: UpstreamProjectMetadata | null;
}
