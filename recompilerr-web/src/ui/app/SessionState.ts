import type { CloudStatusResponse } from '../../data/model/CloudStatusResponse';
import type { ServerStatus } from '../../data/model/ServerStatus';
import type { User } from '../../data/model/User';

export interface SessionState {
  isLoading: boolean;
  needsSetup: boolean;
  version: string;
  currentUser: User | null;
  serverStatus: ServerStatus | null;
  cloudStatus: CloudStatusResponse | null;
}
