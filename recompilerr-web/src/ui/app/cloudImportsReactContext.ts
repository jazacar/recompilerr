import { createContext } from 'react';
import type { CloudImportsContextValue } from './CloudImportsContextValue';

export const cloudImportsReactContext = createContext<CloudImportsContextValue>({
  imports: [],
  notices: [],
  isRunning: false,
  followImport: () => undefined,
  refreshImports: () => undefined,
  consoleQuestion: null,
  askConsole: () => undefined,
  hideNotice: () => undefined,
});
