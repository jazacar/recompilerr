import { AppLogger } from '../../util/AppLogger';
import type { ApiToken } from '../model/ApiToken';
import type { CreateApiTokenRequest } from '../model/CreateApiTokenRequest';
import type { CreateApiTokenResponse } from '../model/CreateApiTokenResponse';
import type { ApiClient } from '../remote/ApiClient';
import type { ApiTokenRepository } from './ApiTokenRepository';

const TAG = 'ApiTokenRepositoryImpl';

export class ApiTokenRepositoryImpl implements ApiTokenRepository {
  private readonly apiClient: ApiClient;

  constructor(apiClient: ApiClient) {
    this.apiClient = apiClient;
  }

  async listApiTokens(): Promise<ApiToken[]> {
    AppLogger.debug(TAG, 'listApiTokens - loading active admin API tokens');
    return this.apiClient.requestJson<ApiToken[]>('/api/v1/api-tokens');
  }

  async createApiToken(req: CreateApiTokenRequest): Promise<CreateApiTokenResponse> {
    AppLogger.debug(TAG, `createApiToken - name=${req.name}`);
    return this.apiClient.requestJson<CreateApiTokenResponse>('/api/v1/api-tokens', {
      method: 'POST',
      body: req,
    });
  }

  async revokeApiToken(id: string): Promise<void> {
    AppLogger.debug(TAG, `revokeApiToken - id=${id}`);
    await this.apiClient.requestJson<{ revoked: boolean }>(
      `/api/v1/api-tokens/${encodeURIComponent(id)}`,
      { method: 'DELETE' },
    );
  }
}
