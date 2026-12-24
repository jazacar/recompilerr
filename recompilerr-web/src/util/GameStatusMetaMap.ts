import type { GameStatus } from '../data/model/GameStatus';
import type { IconName } from '../ui/components/IconName';

export const GameStatusMetaMap: Record<
  GameStatus,
  {
    tone: 'idle' | 'working' | 'compiling' | 'update' | 'ready' | 'error';
    icon: IconName;
    animated?: boolean;
    allowPrevDownload: boolean;
  }
> = {
  uncompiled: { tone: 'idle', icon: 'circleDashed', allowPrevDownload: false },
  searching: { tone: 'working', icon: 'radar', animated: true, allowPrevDownload: true },
  preparing: { tone: 'working', icon: 'sparkles', animated: true, allowPrevDownload: true },
  queued: { tone: 'update', icon: 'clock', allowPrevDownload: true },
  recompiling: { tone: 'compiling', icon: 'cpu', animated: true, allowPrevDownload: true },
  ready: { tone: 'ready', icon: 'checkCircle', allowPrevDownload: true },
  update_available: { tone: 'update', icon: 'arrowUpCircle', allowPrevDownload: true },
  no_project_found: { tone: 'idle', icon: 'circleSlash', allowPrevDownload: false },
  failed: { tone: 'error', icon: 'alertTriangle', allowPrevDownload: true },
};
