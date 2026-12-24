import type { AuthSession } from '../model/AuthSession';
import type { AuthStatus } from '../model/AuthStatus';
import type { ChangePasswordRequest } from '../model/ChangePasswordRequest';
import type { LoginRequest } from '../model/LoginRequest';
import type { SetupRequest } from '../model/SetupRequest';
import type { User } from '../model/User';

export interface AuthRepository {
  getStatus(): Promise<AuthStatus>;
  setup(req: SetupRequest): Promise<AuthSession>;
  login(req: LoginRequest): Promise<AuthSession>;
  getMe(): Promise<User>;
  changePassword(req: ChangePasswordRequest): Promise<void>;
  logout(): void;
  getToken(): string | null;
  onUnauthorized(listener: () => void): () => void;
}
