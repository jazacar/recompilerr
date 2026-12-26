import type { AiModelsResponse } from '../model/AiModelsResponse';
import type { AiProviderId } from '../model/AiProviderId';
import type { AiProviderInfo } from '../model/AiProviderInfo';
import type { AiTransportMode } from '../model/AiTransportMode';
import type { AiUsageResponse } from '../model/AiUsageResponse';
import type { AppSettings } from '../model/AppSettings';
import type { CloudFileEntry } from '../model/CloudFileEntry';
import type { CloudOAuthStartResponse } from '../model/CloudOAuthStartResponse';
import type { CloudProviderId } from '../model/CloudProviderId';
import type { CloudStatusResponse } from '../model/CloudStatusResponse';
import type { CloudTestResponse } from '../model/CloudTestResponse';
import type { OpenCodeModelsResponse } from '../model/OpenCodeModelsResponse';
import type { OpenCodeUsageResponse } from '../model/OpenCodeUsageResponse';
import type { ServerStatus } from '../model/ServerStatus';
import type { TestAiRequest } from '../model/TestAiRequest';
import type { TestOpenCodeResult } from '../model/TestOpenCodeResult';
import type { UpdateSettingsRequest } from '../model/UpdateSettingsRequest';
import type { UpdateUserAiRequest } from '../model/UpdateUserAiRequest';
import type { UserAiSettingsResponse } from '../model/UserAiSettingsResponse';
import type { RequestOptions } from '../remote/RequestOptions';

export interface SettingsRepository {
  getServerStatus(): Promise<ServerStatus>;
  getSettings(options?: RequestOptions): Promise<AppSettings>;
  updateSettings(req: UpdateSettingsRequest): Promise<AppSettings>;
  listOpenCodeModels(): Promise<OpenCodeModelsResponse>;
  getOpenCodeUsage(): Promise<OpenCodeUsageResponse>;
  testOpenCode(token?: string, model?: string): Promise<TestOpenCodeResult>;
  listAiProviders(): Promise<AiProviderInfo[]>;
  listAiModels(provider: AiProviderId, transport: AiTransportMode): Promise<AiModelsResponse>;
  getAiUsage(provider: AiProviderId, transport: AiTransportMode): Promise<AiUsageResponse>;
  testAiConnection(req: TestAiRequest): Promise<TestOpenCodeResult>;
  getMyAiSettings(): Promise<UserAiSettingsResponse>;
  updateMyAiSettings(req: UpdateUserAiRequest): Promise<UserAiSettingsResponse>;
  clearMyAiSettings(): Promise<UserAiSettingsResponse>;
  listMyAiProviders(): Promise<AiProviderInfo[]>;
  listMyAiModels(provider?: AiProviderId, transport?: AiTransportMode): Promise<AiModelsResponse>;
  getMyAiUsage(provider?: AiProviderId, transport?: AiTransportMode): Promise<AiUsageResponse>;
  testMyAiConnection(req: TestAiRequest): Promise<TestOpenCodeResult>;
  getCloudStatus(options?: RequestOptions): Promise<CloudStatusResponse>;
  startCloudOAuth(params: {
    provider_id?: CloudProviderId;
    client_id?: string;
    client_secret?: string;
    redirect_uri?: string;
  }): Promise<CloudOAuthStartResponse>;
  exchangeCloudOAuth(params: {
    provider_id?: CloudProviderId;
    code: string;
    redirect_uri?: string;
  }): Promise<AppSettings>;
  testCloudConnection(): Promise<CloudTestResponse>;
  disconnectCloud(): Promise<AppSettings>;
  listCloudFiles(folderId?: string, query?: string): Promise<CloudFileEntry[]>;
}
