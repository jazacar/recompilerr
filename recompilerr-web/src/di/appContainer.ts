import { ApiClient } from '../data/remote/ApiClient';
import { EventStreamClient } from '../data/remote/EventStreamClient';
import { TokenStore } from '../data/remote/TokenStore';
import { ApiTokenRepositoryImpl } from '../data/repo/ApiTokenRepositoryImpl';
import { AuthRepositoryImpl } from '../data/repo/AuthRepositoryImpl';
import { GameRepositoryImpl } from '../data/repo/GameRepositoryImpl';
import { I18nRepositoryImpl } from '../data/repo/I18nRepositoryImpl';
import { SettingsRepositoryImpl } from '../data/repo/SettingsRepositoryImpl';
import { UserRepositoryImpl } from '../data/repo/UserRepositoryImpl';
import type { AppContainerType } from './AppContainerType';

const tokenStore = new TokenStore();
const apiClient = new ApiClient(tokenStore);
const eventStreamClient = new EventStreamClient(apiClient);

export const appContainer: AppContainerType = {
  authRepository: new AuthRepositoryImpl(apiClient, eventStreamClient),
  apiTokenRepository: new ApiTokenRepositoryImpl(apiClient),
  gameRepository: new GameRepositoryImpl(apiClient, eventStreamClient),
  i18nRepository: new I18nRepositoryImpl(apiClient),
  settingsRepository: new SettingsRepositoryImpl(apiClient),
  userRepository: new UserRepositoryImpl(apiClient),
  requestActivity: apiClient.activity,
};
