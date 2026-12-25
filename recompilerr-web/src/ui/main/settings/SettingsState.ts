import type { AppSettings } from '../../../data/model/AppSettings';
import type { CloudStatusResponse } from '../../../data/model/CloudStatusResponse';
import type { CloudTestResponse } from '../../../data/model/CloudTestResponse';
import type { ConsoleInfo } from '../../../data/model/ConsoleInfo';
import type { OpenCodeUsageResponse } from '../../../data/model/OpenCodeUsageResponse';
import type { ServerStatus } from '../../../data/model/ServerStatus';
import type { TestOpenCodeResult } from '../../../data/model/TestOpenCodeResult';
import type { User } from '../../../data/model/User';
import type { SettingsDraft } from './SettingsDraft';

export interface SettingsState {
  isLoading: boolean;
  loadError: string | null;
  settings: AppSettings | null;
  draft: SettingsDraft;
  serverStatus: ServerStatus | null;
  consoles: ConsoleInfo[];
  users: User[];
  isChangingPassword: boolean;
  aiTestLoading: boolean;
  aiTestResult: TestOpenCodeResult | null;
  opencodeModels: string[];
  opencodeModelsSource: string | null;
  opencodeModelsLoading: boolean;
  opencodeModelsFailed: boolean;
  opencodeUsage: OpenCodeUsageResponse | null;
  opencodeUsageLoading: boolean;
  opencodeUsageFailed: boolean;
  cloudStatus: CloudStatusResponse | null;
  cloudTestLoading: boolean;
  cloudTestResult: CloudTestResponse | null;
  storageSwitchLoading: boolean;
  storageSwitchError: string | null;
  newUserModalOpen: boolean;
  isCreatingUser: boolean;
  pendingDeleteUser: User | null;
}
