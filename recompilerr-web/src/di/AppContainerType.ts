import type { RequestActivity } from '../data/remote/RequestActivity';
import type { ApiTokenRepository } from '../data/repo/ApiTokenRepository';
import type { AuthRepository } from '../data/repo/AuthRepository';
import type { GameRepository } from '../data/repo/GameRepository';
import type { SettingsRepository } from '../data/repo/SettingsRepository';
import type { UserRepository } from '../data/repo/UserRepository';

export interface AppContainerType {
  authRepository: AuthRepository;
  apiTokenRepository: ApiTokenRepository;
  gameRepository: GameRepository;
  settingsRepository: SettingsRepository;
  userRepository: UserRepository;
  requestActivity: RequestActivity;
}
