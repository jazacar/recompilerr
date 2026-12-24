import { AppLogger } from '../../util/AppLogger';
import type { AuthSession } from '../model/AuthSession';
import type { AuthStatus } from '../model/AuthStatus';
import type { ChangePasswordRequest } from '../model/ChangePasswordRequest';
import type { LoginRequest } from '../model/LoginRequest';
import type { SetupRequest } from '../model/SetupRequest';
import type { User } from '../model/User';
import type { ApiClient } from '../remote/ApiClient';
import type { EventStreamClient } from '../remote/EventStreamClient';
import type { AuthRepository } from './AuthRepository';

const TAG = 'AuthRepositoryImpl';

export class AuthRepositoryImpl implements AuthRepository {
  private readonly apiClient: ApiClient;
  private readonly eventStreamClient: EventStreamClient;

  constructor(apiClient: ApiClient, eventStreamClient: EventStreamClient) {
    this.apiClient = apiClient;
    this.eventStreamClient = eventStreamClient;
  }

  async getStatus(): Promise<AuthStatus> {
    AppLogger.debug(TAG, 'getStatus - fetching server setup status');
    return this.apiClient.requestJson<AuthStatus>('/api/v1/auth/status', {
      skipAuthRedirect: true,
    });
  }

  async setup(req: SetupRequest): Promise<AuthSession> {
    AppLogger.debug(TAG, `setup - creating initial admin username=${req.username}`);
    const session = await this.apiClient.requestJson<AuthSession>('/api/v1/auth/setup', {
      method: 'POST',
      body: req,
      skipAuthRedirect: true,
    });
    this.apiClient.setToken(session.token, true);
    return session;
  }

  async login(req: LoginRequest): Promise<AuthSession> {
    AppLogger.debug(TAG, `login - authenticating username=${req.username}`);
    const session = await this.apiClient.requestJson<AuthSession>('/api/v1/auth/login', {
      method: 'POST',
      body: req,
      skipAuthRedirect: true,
    });
    this.apiClient.setToken(session.token, req.remember ?? true);
    return session;
  }

  async getMe(): Promise<User> {
    AppLogger.debug(TAG, 'getMe - fetching active user profile');
    return this.apiClient.requestJson<User>('/api/v1/auth/me');
  }

  async changePassword(req: ChangePasswordRequest): Promise<void> {
    AppLogger.debug(TAG, 'changePassword - updating user password');
    await this.apiClient.requestJson<{ ok: boolean }>('/api/v1/auth/change-password', {
      method: 'POST',
      body: req,
    });
  }

  logout(): void {
    AppLogger.debug(TAG, 'logout - clearing token and closing SSE stream');
    this.eventStreamClient.disconnect();
    this.apiClient.clearToken();
  }

  getToken(): string | null {
    return this.apiClient.getToken();
  }

  onUnauthorized(listener: () => void): () => void {
    return this.apiClient.onUnauthorized(listener);
  }
}
