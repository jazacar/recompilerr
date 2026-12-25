import type { RequestActivity } from '../data/remote/RequestActivity';
import type { AuthRepository } from '../data/repo/AuthRepository';
import type { GameRepository } from '../data/repo/GameRepository';
import type { SettingsRepository } from '../data/repo/SettingsRepository';
import type { UserRepository } from '../data/repo/UserRepository';

export interface AppContainerType {
  authRepository: AuthRepository;
  gameRepository: GameRepository;
  settingsRepository: SettingsRepository;
  userRepository: UserRepository;
  requestActivity: RequestActivity;
}
