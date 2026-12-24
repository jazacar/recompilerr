import { createContext } from 'react';
import type { SessionContextValue } from './SessionContextValue';

export const sessionReactContext = createContext<SessionContextValue>({
  state: {
    isLoading: true,
    needsSetup: false,
    version: `v${__APP_VERSION__}`,
    currentUser: null,
    serverStatus: null,
    cloudStatus: null,
  },
  isAdmin: false,
  completeAuth: async () => undefined,
  logout: () => undefined,
  refreshServerStatus: async () => undefined,
  subscribeEvents: () => () => undefined,
});
