import { createContext } from 'react';
import type { CloudExportsContextValue } from './CloudExportsContextValue';

export const cloudExportsReactContext = createContext<CloudExportsContextValue>({
  exports: [],
  isRunning: false,
  exportBuild: async () => undefined,
  retryExport: async () => undefined,
  hideExport: () => undefined,
});
