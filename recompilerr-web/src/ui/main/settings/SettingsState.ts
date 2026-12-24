import type { AppSettings } from '../../../data/model/AppSettings';
import type { CloudStatusResponse } from '../../../data/model/CloudStatusResponse';
import type { CloudTestResponse } from '../../../data/model/CloudTestResponse';
import type { ConsoleInfo } from '../../../data/model/ConsoleInfo';
import type { OpenCodeUsageResponse } from '../../../data/model/OpenCodeUsageResponse';
import type { ServerStatus } from '../../../data/model/ServerStatus';
import type { TestOpenCodeResult } from '../../../data/model/TestOpenCodeResult';
import type { User } from '../../../data/model/User';

export interface SettingsState {
  isLoading: boolean;
  settings: AppSettings | null;
  serverStatus: ServerStatus | null;
  consoles: ConsoleInfo[];
  users: User[];
  isChangingPassword: boolean;
  aiTestLoading: boolean;
  aiTestResult: TestOpenCodeResult | null;
  opencodeModels: string[];
  opencodeModelsSource: string | null;
  opencodeModelsLoading: boolean;
  opencodeUsage: OpenCodeUsageResponse | null;
  opencodeUsageLoading: boolean;
  cloudStatus: CloudStatusResponse | null;
  cloudTestLoading: boolean;
  cloudTestResult: CloudTestResponse | null;
  cloudAuthLoading: boolean;
  storageSwitchLoading: boolean;
  storageSwitchError: string | null;
  uploadingKeysConsoleId: string | null;
  newUserModalOpen: boolean;
  isCreatingUser: boolean;
  pendingDeleteUser: User | null;
  isDeletingUser: boolean;
}
