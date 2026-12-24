import type { ServerEvent } from '../../data/model/ServerEvent';
import type { User } from '../../data/model/User';
import type { SessionState } from './SessionState';

export interface SessionContextValue {
  state: SessionState;
  isAdmin: boolean;
  completeAuth: (user: User) => Promise<void>;
  logout: () => void;
  refreshServerStatus: () => Promise<void>;
  subscribeEvents: (listener: (event: ServerEvent) => void) => () => void;
}
