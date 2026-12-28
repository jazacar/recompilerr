import { AppLogger } from '../../util/AppLogger';
import type { AiModelsResponse } from '../model/AiModelsResponse';
import type { AiProviderId } from '../model/AiProviderId';
import type { AiProviderInfo } from '../model/AiProviderInfo';
import type { AiTransportMode } from '../model/AiTransportMode';
import type { AiUsageResponse } from '../model/AiUsageResponse';
import type { AppSettings } from '../model/AppSettings';
import type { CloudFileEntry } from '../model/CloudFileEntry';
import type { CloudOAuthExchangeRequest } from '../model/CloudOAuthExchangeRequest';
import type { CloudOAuthStartRequest } from '../model/CloudOAuthStartRequest';
import type { CloudOAuthStartResponse } from '../model/CloudOAuthStartResponse';
import type { CloudPickerSession } from '../model/CloudPickerSession';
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
import type { WebdavConnectRequest } from '../model/WebdavConnectRequest';
import type { WebdavConnectResponse } from '../model/WebdavConnectResponse';
import type { ApiClient } from '../remote/ApiClient';
import type { RequestOptions } from '../remote/RequestOptions';
import type { SettingsRepository } from './SettingsRepository';

const TAG = 'SettingsRepositoryImpl';

export class SettingsRepositoryImpl implements SettingsRepository {
  private readonly apiClient: ApiClient;

  constructor(apiClient: ApiClient) {
    this.apiClient = apiClient;
  }

  async getServerStatus(): Promise<ServerStatus> {
    AppLogger.debug(TAG, 'getServerStatus - loading server telemetry');
    return this.apiClient.requestJson<ServerStatus>('/api/v1/server/status');
  }

  async getSettings(options?: RequestOptions): Promise<AppSettings> {
    AppLogger.debug(TAG, 'getSettings - loading application settings');
    return this.apiClient.requestJson<AppSettings>('/api/v1/settings', options);
  }

  async updateSettings(req: UpdateSettingsRequest): Promise<AppSettings> {
    AppLogger.debug(TAG, 'updateSettings - saving application settings');
    return this.apiClient.requestJson<AppSettings>('/api/v1/settings', {
      method: 'PUT',
      body: req,
    });
  }

  async listOpenCodeModels(): Promise<OpenCodeModelsResponse> {
    AppLogger.debug(TAG, 'listOpenCodeModels - loading available OpenCode models');
    return this.apiClient.requestJson<OpenCodeModelsResponse>('/api/v1/settings/opencode-models');
  }

  async getOpenCodeUsage(): Promise<OpenCodeUsageResponse> {
    AppLogger.debug(TAG, 'getOpenCodeUsage - loading OpenCode quota & local stats');
    return this.apiClient.requestJson<OpenCodeUsageResponse>('/api/v1/settings/opencode-usage');
  }

  async testOpenCode(token?: string, model?: string): Promise<TestOpenCodeResult> {
    AppLogger.debug(TAG, 'testOpenCode - testing OpenCode connection');
    const body: Record<string, string> = {};
    if (token !== undefined) body.token = token;
    if (model !== undefined) body.model = model;
    return this.apiClient.requestJson<TestOpenCodeResult>('/api/v1/settings/test-opencode', {
      method: 'POST',
      body,
    });
  }

  async listAiProviders(): Promise<AiProviderInfo[]> {
    AppLogger.debug(TAG, 'listAiProviders - loading AI providers & CLI status');
    return this.apiClient.requestJson<AiProviderInfo[]>('/api/v1/settings/ai/providers');
  }

  async listAiModels(
    provider: AiProviderId,
    transport: AiTransportMode,
  ): Promise<AiModelsResponse> {
    const qs = new URLSearchParams({ provider, transport }).toString();
    AppLogger.debug(TAG, `listAiModels - ${qs}`);
    return this.apiClient.requestJson<AiModelsResponse>(`/api/v1/settings/ai/models?${qs}`);
  }

  async getAiUsage(
    provider: AiProviderId,
    transport: AiTransportMode,
  ): Promise<AiUsageResponse> {
    const qs = new URLSearchParams({ provider, transport }).toString();
    AppLogger.debug(TAG, `getAiUsage - ${qs}`);
    return this.apiClient.requestJson<AiUsageResponse>(`/api/v1/settings/ai/usage?${qs}`);
  }

  async testAiConnection(req: TestAiRequest): Promise<TestOpenCodeResult> {
    AppLogger.debug(TAG, `testAiConnection - provider=${req.provider ?? 'active'}`);
    return this.apiClient.requestJson<TestOpenCodeResult>('/api/v1/settings/ai/test', {
      method: 'POST',
      body: req,
    });
  }

  async getMyAiSettings(): Promise<UserAiSettingsResponse> {
    AppLogger.debug(TAG, 'getMyAiSettings - loading personal AI settings');
    return this.apiClient.requestJson<UserAiSettingsResponse>('/api/v1/me/ai');
  }

  async updateMyAiSettings(req: UpdateUserAiRequest): Promise<UserAiSettingsResponse> {
    AppLogger.debug(TAG, 'updateMyAiSettings - saving personal AI settings');
    return this.apiClient.requestJson<UserAiSettingsResponse>('/api/v1/me/ai', {
      method: 'PUT',
      body: req,
    });
  }

  async clearMyAiSettings(): Promise<UserAiSettingsResponse> {
    AppLogger.debug(TAG, 'clearMyAiSettings - clearing personal AI settings');
    return this.apiClient.requestJson<UserAiSettingsResponse>('/api/v1/me/ai', {
      method: 'DELETE',
    });
  }

  async listMyAiProviders(): Promise<AiProviderInfo[]> {
    AppLogger.debug(TAG, 'listMyAiProviders - loading AI providers for user');
    return this.apiClient.requestJson<AiProviderInfo[]>('/api/v1/me/ai/providers');
  }

  async listMyAiModels(
    provider?: AiProviderId,
    transport?: AiTransportMode,
  ): Promise<AiModelsResponse> {
    const qs = new URLSearchParams();
    if (provider) qs.set('provider', provider);
    if (transport) qs.set('transport', transport);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    AppLogger.debug(TAG, `listMyAiModels - ${suffix}`);
    return this.apiClient.requestJson<AiModelsResponse>(`/api/v1/me/ai/models${suffix}`);
  }

  async getMyAiUsage(
    provider?: AiProviderId,
    transport?: AiTransportMode,
  ): Promise<AiUsageResponse> {
    const qs = new URLSearchParams();
    if (provider) qs.set('provider', provider);
    if (transport) qs.set('transport', transport);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    AppLogger.debug(TAG, `getMyAiUsage - ${suffix}`);
    return this.apiClient.requestJson<AiUsageResponse>(`/api/v1/me/ai/usage${suffix}`);
  }

  async testMyAiConnection(req: TestAiRequest): Promise<TestOpenCodeResult> {
    AppLogger.debug(TAG, `testMyAiConnection - provider=${req.provider ?? 'active'}`);
    return this.apiClient.requestJson<TestOpenCodeResult>('/api/v1/me/ai/test', {
      method: 'POST',
      body: req,
    });
  }

  async getCloudStatus(options?: RequestOptions): Promise<CloudStatusResponse> {
    AppLogger.debug(TAG, 'getCloudStatus - loading cloud storage providers & status');
    return this.apiClient.requestJson<CloudStatusResponse>('/api/v1/cloud/providers', options);
  }

  async startCloudOAuth(params: CloudOAuthStartRequest): Promise<CloudOAuthStartResponse> {
    AppLogger.debug(TAG, 'startCloudOAuth - requesting OAuth URL');
    return this.apiClient.requestJson<CloudOAuthStartResponse>('/api/v1/cloud/oauth/start', {
      method: 'POST',
      body: params,
    });
  }

  async exchangeCloudOAuth(params: CloudOAuthExchangeRequest): Promise<AppSettings> {
    AppLogger.debug(TAG, 'exchangeCloudOAuth - exchanging authorization code');
    return this.apiClient.requestJson<AppSettings>('/api/v1/cloud/oauth/exchange', {
      method: 'POST',
      body: params,
    });
  }

  async createCloudPickerSession(): Promise<CloudPickerSession> {
    AppLogger.debug(TAG, 'createCloudPickerSession - requesting Google Picker session');
    return this.apiClient.requestJson<CloudPickerSession>('/api/v1/cloud/picker-session', {
      method: 'POST',
      body: {},
    });
  }

  async testCloudConnection(signal?: AbortSignal): Promise<CloudTestResponse> {
    AppLogger.debug(TAG, 'testCloudConnection - testing cloud provider connection');
    return this.apiClient.requestJson<CloudTestResponse>('/api/v1/cloud/test', {
      method: 'POST',
      signal,
      body: {},
    });
  }

  async connectWebdav(
    req: WebdavConnectRequest,
    signal?: AbortSignal,
  ): Promise<WebdavConnectResponse> {
    AppLogger.debug(TAG, 'connectWebdav - testing and saving the WebDAV connection');
    return this.apiClient.requestJson<WebdavConnectResponse>('/api/v1/cloud/webdav/connect', {
      method: 'POST',
      body: req,
      signal,
    });
  }

  async disconnectCloud(): Promise<AppSettings> {
    AppLogger.debug(TAG, 'disconnectCloud - disconnecting cloud provider');
    return this.apiClient.requestJson<AppSettings>('/api/v1/cloud/disconnect', {
      method: 'POST',
      body: {},
    });
  }

  async listCloudFiles(folderId?: string, query?: string): Promise<CloudFileEntry[]> {
    const qs = new URLSearchParams();
    if (folderId) qs.set('folder_id', folderId);
    if (query) qs.set('q', query);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    AppLogger.debug(TAG, `listCloudFiles - path=/api/v1/cloud/files${suffix}`);
    return this.apiClient.requestJson<CloudFileEntry[]>(`/api/v1/cloud/files${suffix}`);
  }
}
