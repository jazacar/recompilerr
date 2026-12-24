import type { AuthSession } from '../../src/data/model/AuthSession';
import type { AuthStatus } from '../../src/data/model/AuthStatus';
import type { ChangePasswordRequest } from '../../src/data/model/ChangePasswordRequest';
import type { LoginRequest } from '../../src/data/model/LoginRequest';
import type { SetupRequest } from '../../src/data/model/SetupRequest';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import type { AuthRepository } from '../../src/data/repo/AuthRepository';
import { FormatHelper } from '../../src/util/FormatHelper';

export class FakeAuthRepository implements AuthRepository {
  needsSetup = false;
  version = 'v1.0.0-test';
  token: string | null = null;
  currentUser: User | null = null;
  credentials: Record<string, { password: string; user: User }> = {};
  /** Error of the next logins, as when the server refuses them without checking the password. */
  loginError: ApiError | null = null;
  lastPasswordChange: ChangePasswordRequest | null = null;
  private unauthorizedListeners = new Set<() => void>();

  constructor(options?: {
    needsSetup?: boolean;
    initialUser?: User | null;
    credentials?: Record<string, { password: string; user: User }>;
  }) {
    if (options?.needsSetup !== undefined) this.needsSetup = options.needsSetup;
    if (options?.initialUser) {
      this.currentUser = options.initialUser;
      this.token = `fake-token-${options.initialUser.username}`;
    }
    if (options?.credentials) {
      this.credentials = { ...options.credentials };
    }
  }

  async getStatus(): Promise<AuthStatus> {
    return { needs_setup: this.needsSetup, version: this.version };
  }

  async setup(req: SetupRequest): Promise<AuthSession> {
    const displayName = req.display_name || req.username;
    const user: User = {
      id: 'u-setup-admin',
      username: req.username,
      display_name: displayName,
      initials: FormatHelper.computeInitials(displayName),
      role: 'ADMIN',
      active: true,
      last_login_at: '2026-12-21T10:00:00Z',
    };
    this.needsSetup = false;
    this.currentUser = user;
    this.token = 'fake-setup-token';
    this.credentials[req.username] = { password: req.password, user };
    return { token: this.token, user };
  }

  async login(req: LoginRequest): Promise<AuthSession> {
    if (this.loginError) throw this.loginError;
    const entry = this.credentials[req.username];
    if (!entry || entry.password !== req.password || !entry.user.active) {
      throw new ApiError(401, 'Invalid credentials');
    }
    this.currentUser = entry.user;
    this.token = `fake-token-${entry.user.username}`;
    return { token: this.token, user: entry.user };
  }

  async getMe(): Promise<User> {
    if (!this.currentUser || !this.token) {
      throw new ApiError(401, 'Unauthorized');
    }
    return this.currentUser;
  }

  async changePassword(req: ChangePasswordRequest): Promise<void> {
    this.lastPasswordChange = req;
  }

  logout(): void {
    this.token = null;
    this.currentUser = null;
  }

  getToken(): string | null {
    return this.token;
  }

  onUnauthorized(listener: () => void): () => void {
    this.unauthorizedListeners.add(listener);
    return () => {
      this.unauthorizedListeners.delete(listener);
    };
  }
}
