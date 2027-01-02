import type { CloudExport } from '../../data/model/CloudExport';

export interface CloudExportsContextValue {
  /** The exports that this browser started in the active storage, until they are hidden. */
  exports: CloudExport[];
  /** One of them is running, also if it is hidden. */
  isRunning: boolean;
  /** Saves a build in the cloud and tells how it goes. Without `artifactId`, the current one. */
  exportBuild: (gameId: string, os?: string, artifactId?: string, gpu?: string) => Promise<void>;
  /** Starts again one that did not end well. */
  retryExport: (item: CloudExport) => Promise<void>;
  /** Until its state changes. */
  hideExport: (item: CloudExport) => void;
}
