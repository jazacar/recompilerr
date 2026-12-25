import { AppLogger } from '../../util/AppLogger';
import type { AppSettings } from '../model/AppSettings';
import type { CloudFileEntry } from '../model/CloudFileEntry';
import type { CloudOAuthStartResponse } from '../model/CloudOAuthStartResponse';
import type { CloudProviderId } from '../model/CloudProviderId';
import type { CloudStatusResponse } from '../model/CloudStatusResponse';
import type { CloudTestResponse } from '../model/CloudTestResponse';
import type { OpenCodeModelsResponse } from '../model/OpenCodeModelsResponse';
import type { OpenCodeUsageResponse } from '../model/OpenCodeUsageResponse';
import type { ServerStatus } from '../model/ServerStatus';
import type { TestOpenCodeResult } from '../model/TestOpenCodeResult';
import type { UpdateSettingsRequest } from '../model/UpdateSettingsRequest';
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

  async getCloudStatus(options?: RequestOptions): Promise<CloudStatusResponse> {
    AppLogger.debug(TAG, 'getCloudStatus - loading cloud storage providers & status');
    return this.apiClient.requestJson<CloudStatusResponse>('/api/v1/cloud/providers', options);
  }

  async startCloudOAuth(params: {
    provider_id?: CloudProviderId;
    client_id?: string;
    client_secret?: string;
    redirect_uri?: string;
  }): Promise<CloudOAuthStartResponse> {
    AppLogger.debug(TAG, 'startCloudOAuth - requesting OAuth URL');
    return this.apiClient.requestJson<CloudOAuthStartResponse>('/api/v1/cloud/oauth/start', {
      method: 'POST',
      body: params,
    });
  }

  async exchangeCloudOAuth(params: {
    provider_id?: CloudProviderId;
    code: string;
    redirect_uri?: string;
  }): Promise<AppSettings> {
    AppLogger.debug(TAG, 'exchangeCloudOAuth - exchanging authorization code');
    return this.apiClient.requestJson<AppSettings>('/api/v1/cloud/oauth/exchange', {
      method: 'POST',
      body: params,
    });
  }

  async testCloudConnection(): Promise<CloudTestResponse> {
    AppLogger.debug(TAG, 'testCloudConnection - testing cloud provider connection');
    return this.apiClient.requestJson<CloudTestResponse>('/api/v1/cloud/test', {
      method: 'POST',
      body: {},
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
