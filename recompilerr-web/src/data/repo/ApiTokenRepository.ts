import type { ApiToken } from '../model/ApiToken';
import type { CreateApiTokenRequest } from '../model/CreateApiTokenRequest';
import type { CreateApiTokenResponse } from '../model/CreateApiTokenResponse';

export interface ApiTokenRepository {
  listApiTokens(): Promise<ApiToken[]>;
  createApiToken(req: CreateApiTokenRequest): Promise<CreateApiTokenResponse>;
  revokeApiToken(id: string): Promise<void>;
}
