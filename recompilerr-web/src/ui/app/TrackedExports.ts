import type { CloudExport } from '../../data/model/CloudExport';

const KEY = 'recompilerr.cloud-exports';
const ENDED_NOTICE_MS = 24 * 60 * 60 * 1000;

export interface TrackedExport {
  /** The user and the storage: the list of another one does not have it. */
  owner: string;
  item: CloudExport;
  isHidden?: boolean;
}

function isTracked(value: unknown): value is TrackedExport {
  const { owner, item } = (value ?? {}) as Partial<TrackedExport>;
  return typeof owner === 'string' && typeof item?.id === 'string' && typeof item.status === 'string';
}

function isRecent({ item }: TrackedExport): boolean {
  if (item.status === 'running') return true;
  return Date.now() - Date.parse(item.finished_at ?? item.started_at) < ENDED_NOTICE_MS;
}

/** The exports that this browser started. The server forgets them when it restarts. */
export class TrackedExports {
  static load(): TrackedExport[] {
    try {
      const saved: unknown = JSON.parse(window.localStorage.getItem(KEY) ?? '[]');
      return Array.isArray(saved) ? saved.filter(isTracked).filter(isRecent) : [];
    } catch {
      return [];
    }
  }

  /** Tells when another tab changes them. */
  static subscribe(onChange: (tracked: TrackedExport[]) => void): () => void {
    const handleStorage = (event: StorageEvent) => {
      if (event.key === KEY) onChange(TrackedExports.load());
    };
    window.addEventListener('storage', handleStorage);
    return () => window.removeEventListener('storage', handleStorage);
  }

  static save(tracked: TrackedExport[]): void {
    try {
      window.localStorage.setItem(KEY, JSON.stringify(tracked));
    } catch {
      // Storage blocked: they are known until the page is loaded again
    }
  }
}
