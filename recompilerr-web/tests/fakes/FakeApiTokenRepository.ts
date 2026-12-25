import type { ApiToken } from '../../src/data/model/ApiToken';
import type { CreateApiTokenRequest } from '../../src/data/model/CreateApiTokenRequest';
import type { CreateApiTokenResponse } from '../../src/data/model/CreateApiTokenResponse';
import { ApiError } from '../../src/data/remote/ApiError';
import type { ApiTokenRepository } from '../../src/data/repo/ApiTokenRepository';

export class FakeApiTokenRepository implements ApiTokenRepository {
  tokens: ApiToken[];
  private seq = 1;

  constructor(initial?: ApiToken[]) {
    this.tokens = initial ? [...initial] : [];
  }

  async listApiTokens(): Promise<ApiToken[]> {
    return this.tokens.map((tok) => ({ ...tok }));
  }

  async createApiToken(req: CreateApiTokenRequest): Promise<CreateApiTokenResponse> {
    const name = req.name.trim();
    if (!name) {
      throw new ApiError(400, 'API token name cannot be empty', 'api_token_name_empty');
    }
    const id = `tok-fake-${this.seq++}`;
    const raw = `rcp_fake_${id}_0123456789abcdef`;
    const now = new Date();
    const expiresAt =
      req.expires_in_days && req.expires_in_days > 0
        ? new Date(now.getTime() + req.expires_in_days * 86_400_000).toISOString()
        : (req.expires_at ?? null);
    const created: ApiToken = {
      id,
      user_id: 'u-admin',
      owner_username: 'admin',
      name,
      token_prefix: 'rcp_fake••••cdef',
      created_at: now.toISOString(),
      last_used_at: null,
      expires_at: expiresAt,
    };
    this.tokens = [created, ...this.tokens];
    return { token: raw, api_token: { ...created } };
  }

  async revokeApiToken(id: string): Promise<void> {
    const prev = this.tokens.length;
    this.tokens = this.tokens.filter((t) => t.id !== id);
    if (this.tokens.length === prev) {
      throw new ApiError(404, 'API token not found', 'api_token_not_found');
    }
  }
}
