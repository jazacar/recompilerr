import type { ApiToken } from './ApiToken';

export interface CreateApiTokenResponse {
  token: string;
  api_token: ApiToken;
}
