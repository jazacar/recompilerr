import { useCallback, useEffect, useRef, useState } from 'react';
import type { CreateUserRequest } from '../../../data/model/CreateUserRequest';
import type { QuietRule } from '../../../data/model/QuietRule';
import type { StorageBackendMode } from '../../../data/model/StorageBackendMode';
import type { UpdateSettingsRequest } from '../../../data/model/UpdateSettingsRequest';
import type { User } from '../../../data/model/User';
import { useAppContainer } from '../../../di/useAppContainer';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { useSession } from '../../app/useSession';
import { useToast } from '../../components/useToast';
import type { SettingsState } from './SettingsState';

const TAG = 'useSettingsViewModel';

export function useSettingsViewModel(isAdmin: boolean) {
  const { authRepository, gameRepository, settingsRepository, userRepository } = useAppContainer();
  const { state: sessionState, refreshServerStatus } = useSession();
  const { showToast } = useToast();
  const { t } = useI18n();

  const [state, setState] = useState<SettingsState>({
    isLoading: isAdmin,
    settings: null,
    serverStatus: null,
    consoles: [],
    users: [],
    isChangingPassword: false,
    aiTestLoading: false,
    aiTestResult: null,
    opencodeModels: [],
    opencodeModelsSource: null,
    opencodeModelsLoading: false,
    opencodeUsage: null,
    opencodeUsageLoading: false,
    cloudStatus: null,
    cloudTestLoading: false,
    cloudTestResult: null,
    cloudAuthLoading: false,
    storageSwitchLoading: false,
    storageSwitchError: null,
    uploadingKeysConsoleId: null,
    newUserModalOpen: false,
    isCreatingUser: false,
    pendingDeleteUser: null,
    isDeletingUser: false,
  });

  const loadAdminData = useCallback(async () => {
    if (!isAdmin) {
      setState((prev) => ({ ...prev, isLoading: false }));
      return;
    }
    AppLogger.debug(TAG, 'loadAdminData - loading settings, server status, consoles, users');
    setState((prev) => ({ ...prev, isLoading: true }));
    try {
      const [settings, serverStatus, consoles, users, modelsRes, usageRes, cloudStatus] =
        await Promise.all([
          settingsRepository.getSettings(),
          settingsRepository.getServerStatus(),
          gameRepository.listConsoles(),
          userRepository.listUsers(),
          settingsRepository.listOpenCodeModels().catch(() => ({
            models: [],
            current_model: 'opencode/big-pickle',
            source: 'fallback',
          })),
          settingsRepository.getOpenCodeUsage().catch(() => null),
          settingsRepository.getCloudStatus().catch(() => null),
        ]);
      setState((prev) => ({
        ...prev,
        isLoading: false,
        settings,
        serverStatus,
        consoles,
        users,
        opencodeModels: modelsRes.models,
        opencodeModelsSource: modelsRes.source,
        opencodeUsage: usageRes,
        cloudStatus,
      }));
    } catch (err) {
      AppLogger.error(TAG, 'loadAdminData - failed', err);
      setState((prev) => ({ ...prev, isLoading: false }));
      showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
    }
  }, [gameRepository, isAdmin, settingsRepository, showToast, t, userRepository]);

  useEffect(() => {
    void loadAdminData();
  }, [loadAdminData]);

  const changePassword = useCallback(
    async (currentPassword: string, newPassword: string): Promise<boolean> => {
      AppLogger.debug(TAG, 'changePassword - submitting password change');
      setState((prev) => ({ ...prev, isChangingPassword: true }));
      try {
        await authRepository.changePassword({
          current_password: currentPassword,
          new_password: newPassword,
        });
        setState((prev) => ({ ...prev, isChangingPassword: false }));
        showToast(t('main_settings_pw_toast_ok'), 'success');
        return true;
      } catch (err) {
        AppLogger.error(TAG, 'changePassword - failed', err);
        setState((prev) => ({ ...prev, isChangingPassword: false }));
        showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
        return false;
      }
    },
    [authRepository, showToast, t],
  );

  const saveSettingsPatch = useCallback(
    async (patch: UpdateSettingsRequest, toastKey?: string) => {
      AppLogger.debug(TAG, 'saveSettingsPatch - updating settings');
      try {
        const updated = await settingsRepository.updateSettings(patch);
        const [serverStatus, cloudStatus] = await Promise.all([
          settingsRepository.getServerStatus(),
          settingsRepository.getCloudStatus().catch(() => null),
        ]);
        let nextModels = undefined;
        let nextSource = undefined;
        let nextUsage = undefined;
        if (patch.opencode_token !== undefined) {
          const [modelsRes, usageRes] = await Promise.all([
            settingsRepository.listOpenCodeModels().catch(() => null),
            settingsRepository.getOpenCodeUsage().catch(() => null),
          ]);
          if (modelsRes) {
            nextModels = modelsRes.models;
            nextSource = modelsRes.source;
          }
          if (usageRes) {
            nextUsage = usageRes;
          }
        }
        setState((prev) => ({
          ...prev,
          settings: updated,
          serverStatus,
          cloudStatus: cloudStatus ?? prev.cloudStatus,
          opencodeModels: nextModels ?? prev.opencodeModels,
          opencodeModelsSource: nextSource ?? prev.opencodeModelsSource,
          opencodeUsage: nextUsage ?? prev.opencodeUsage,
        }));
        await refreshServerStatus();
        if (toastKey) {
          showToast(t(toastKey), 'success');
        }
      } catch (err) {
        AppLogger.error(TAG, 'saveSettingsPatch - failed', err);
        showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
      }
    },
    [refreshServerStatus, settingsRepository, showToast, t],
  );

  const refreshOpenCodeModels = useCallback(async () => {
    AppLogger.debug(TAG, 'refreshOpenCodeModels - querying available models');
    setState((prev) => ({ ...prev, opencodeModelsLoading: true }));
    try {
      const modelsRes = await settingsRepository.listOpenCodeModels();
      setState((prev) => ({
        ...prev,
        opencodeModels: modelsRes.models,
        opencodeModelsSource: modelsRes.source,
        opencodeModelsLoading: false,
      }));
    } catch (err) {
      AppLogger.error(TAG, 'refreshOpenCodeModels - failed', err);
      setState((prev) => ({ ...prev, opencodeModelsLoading: false }));
      showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
    }
  }, [settingsRepository, showToast, t]);

  const refreshOpenCodeUsage = useCallback(async () => {
    AppLogger.debug(TAG, 'refreshOpenCodeUsage - reloading OpenCode quota & local stats');
    setState((prev) => ({ ...prev, opencodeUsageLoading: true }));
    try {
      const usageRes = await settingsRepository.getOpenCodeUsage();
      setState((prev) => ({
        ...prev,
        opencodeUsage: usageRes,
        opencodeUsageLoading: false,
      }));
    } catch (err) {
      AppLogger.error(TAG, 'refreshOpenCodeUsage - failed', err);
      setState((prev) => ({ ...prev, opencodeUsageLoading: false }));
      showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
    }
  }, [settingsRepository, showToast, t]);

  const testOpenCode = useCallback(
    async (token?: string, model?: string) => {
      AppLogger.debug(TAG, 'testOpenCode - testing connection');
      setState((prev) => ({ ...prev, aiTestLoading: true }));
      try {
        const result = await settingsRepository.testOpenCode(token, model);
        const [updatedSettings, usageRes] = await Promise.all([
          settingsRepository.getSettings(),
          settingsRepository.getOpenCodeUsage().catch(() => null),
        ]);
        setState((prev) => ({
          ...prev,
          aiTestLoading: false,
          aiTestResult: result,
          settings: updatedSettings,
          opencodeUsage: usageRes ?? prev.opencodeUsage,
        }));
        showToast(
          result.ok ? t('main_settings_ai_test_ok', { ms: result.latency_ms }) : result.message,
          result.ok ? 'success' : 'error',
        );
      } catch (err) {
        AppLogger.error(TAG, 'testOpenCode - failed', err);
        setState((prev) => ({
          ...prev,
          aiTestLoading: false,
          aiTestResult: {
            ok: false,
            latency_ms: 0,
            message: err instanceof Error ? err.message : t('main_settings_ai_test_fail'),
            cli_detected: false,
          },
        }));
        showToast(t('main_settings_ai_test_fail'), 'error');
      }
    },
    [settingsRepository, showToast, t],
  );

  const startCloudOAuth = useCallback(
    async (params: {
      client_id?: string;
      client_secret?: string;
      redirect_uri?: string;
    }): Promise<string | null> => {
      AppLogger.debug(TAG, 'startCloudOAuth - requesting auth url');
      setState((prev) => ({ ...prev, cloudAuthLoading: true }));
      try {
        const res = await settingsRepository.startCloudOAuth(params);
        const updatedSettings = await settingsRepository.getSettings();
        setState((prev) => ({
          ...prev,
          cloudAuthLoading: false,
          settings: updatedSettings,
        }));
        return res.auth_url;
      } catch (err) {
        AppLogger.error(TAG, 'startCloudOAuth - failed', err);
        setState((prev) => ({ ...prev, cloudAuthLoading: false }));
        showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
        return null;
      }
    },
    [settingsRepository, showToast, t],
  );

  const exchangeCloudOAuth = useCallback(
    async (code: string, redirectUri: string): Promise<boolean> => {
      AppLogger.debug(TAG, 'exchangeCloudOAuth - completing OAuth exchange');
      setState((prev) => ({ ...prev, cloudAuthLoading: true }));
      try {
        const updated = await settingsRepository.exchangeCloudOAuth({
          code,
          redirect_uri: redirectUri,
        });
        const cloudStatus = await settingsRepository.getCloudStatus().catch(() => null);
        setState((prev) => ({
          ...prev,
          cloudAuthLoading: false,
          settings: updated,
          cloudStatus: cloudStatus ?? prev.cloudStatus,
        }));
        await refreshServerStatus();
        showToast(t('main_settings_cloud_toast_connected'), 'success');
        return true;
      } catch (err) {
        AppLogger.error(TAG, 'exchangeCloudOAuth - failed', err);
        setState((prev) => ({ ...prev, cloudAuthLoading: false }));
        showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
        return false;
      }
    },
    [refreshServerStatus, settingsRepository, showToast, t],
  );

  const testCloudConnection = useCallback(async () => {
    AppLogger.debug(TAG, 'testCloudConnection - testing active provider');
    setState((prev) => ({ ...prev, cloudTestLoading: true }));
    try {
      const result = await settingsRepository.testCloudConnection();
      setState((prev) => ({ ...prev, cloudTestLoading: false, cloudTestResult: result }));
      showToast(result.message, result.ok ? 'success' : 'error');
    } catch (err) {
      AppLogger.error(TAG, 'testCloudConnection - failed', err);
      setState((prev) => ({ ...prev, cloudTestLoading: false }));
      showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
    }
  }, [settingsRepository, showToast, t]);

  const disconnectCloud = useCallback(async () => {
    AppLogger.debug(TAG, 'disconnectCloud - disconnecting cloud provider');
    try {
      const updated = await settingsRepository.disconnectCloud();
      const cloudStatus = await settingsRepository.getCloudStatus().catch(() => null);
      setState((prev) => ({
        ...prev,
        settings: updated,
        cloudStatus: cloudStatus ?? prev.cloudStatus,
        cloudTestResult: null,
      }));
      await refreshServerStatus();
      showToast(t('main_settings_cloud_toast_disconnected'), 'warning');
    } catch (err) {
      AppLogger.error(TAG, 'disconnectCloud - failed', err);
      showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
    }
  }, [refreshServerStatus, settingsRepository, showToast, t]);

  const switchStorageMode = useCallback(
    async (mode: StorageBackendMode) => {
      AppLogger.debug(TAG, `switchStorageMode - mode=${mode}`);
      setState((prev) => ({ ...prev, storageSwitchLoading: true, storageSwitchError: null }));
      try {
        const updated = await settingsRepository.updateSettings({ cloud_storage_backend: mode });
        setState((prev) => ({ ...prev, storageSwitchLoading: false, settings: updated }));
        await refreshServerStatus();
        showToast(t(`main_settings_storage_toast_${mode}`), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'switchStorageMode - failed', err);
        setState((prev) => ({
          ...prev,
          storageSwitchLoading: false,
          storageSwitchError: err instanceof Error ? err.message : t('common_unknown_error'),
        }));
      }
    },
    [refreshServerStatus, settingsRepository, showToast, t],
  );

  const dismissStorageSwitchError = useCallback(() => {
    setState((prev) => ({ ...prev, storageSwitchError: null }));
  }, []);

  // Another administrator can change the storage while this screen is open
  const storageBackend = sessionState.serverStatus?.storage_backend;
  const cloudConnected = sessionState.serverStatus?.cloud_connected;
  const loadedCloudRef = useRef(state.settings?.cloud);
  loadedCloudRef.current = state.settings?.cloud;
  useEffect(() => {
    const loaded = loadedCloudRef.current;
    if (!loaded || !storageBackend) return;
    if (loaded.storage_backend === storageBackend && loaded.connected === cloudConnected) return;
    void Promise.all([settingsRepository.getSettings(), settingsRepository.getCloudStatus()])
      .then(([settings, cloudStatus]) => setState((prev) => ({ ...prev, settings, cloudStatus })))
      .catch((err) => AppLogger.warn(TAG, `storage change - reload failed: ${String(err)}`));
  }, [cloudConnected, settingsRepository, storageBackend]);

  const updateQuietRules = useCallback(
    (rules: QuietRule[]) => {
      setState((prev) =>
        prev.settings ? { ...prev, settings: { ...prev.settings, quiet_rules: rules } } : prev,
      );
      void saveSettingsPatch({ quiet_rules: rules });
    },
    [saveSettingsPatch],
  );

  const uploadConsoleKeys = useCallback(
    async (consoleId: string, file: File) => {
      AppLogger.debug(TAG, `uploadConsoleKeys - consoleId=${consoleId} file=${file.name}`);
      setState((prev) => ({ ...prev, uploadingKeysConsoleId: consoleId }));
      try {
        const updatedConsole = await gameRepository.uploadConsoleKeys(consoleId, file);
        setState((prev) => ({
          ...prev,
          uploadingKeysConsoleId: null,
          consoles: prev.consoles.map((c) => (c.id === updatedConsole.id ? updatedConsole : c)),
        }));
        showToast(t('main_settings_consoles_keys_toast_ok', { console: updatedConsole.name }), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'uploadConsoleKeys - failed', err);
        setState((prev) => ({ ...prev, uploadingKeysConsoleId: null }));
        showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
      }
    },
    [gameRepository, showToast, t],
  );

  const openNewUserModal = useCallback(() => {
    setState((prev) => ({ ...prev, newUserModalOpen: true }));
  }, []);

  const closeNewUserModal = useCallback(() => {
    setState((prev) => ({ ...prev, newUserModalOpen: false }));
  }, []);

  const createUser = useCallback(
    async (req: CreateUserRequest) => {
      AppLogger.debug(TAG, `createUser - username=${req.username}`);
      setState((prev) => ({ ...prev, isCreatingUser: true }));
      try {
        const created = await userRepository.createUser(req);
        setState((prev) => ({
          ...prev,
          isCreatingUser: false,
          newUserModalOpen: false,
          users: [...prev.users, created],
        }));
        showToast(t('main_settings_users_toast_created', { username: created.username }), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'createUser - failed', err);
        setState((prev) => ({ ...prev, isCreatingUser: false }));
        showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
      }
    },
    [showToast, t, userRepository],
  );

  const toggleUserRole = useCallback(
    async (user: User) => {
      const nextRole = user.role === 'ADMIN' ? 'USER' : 'ADMIN';
      AppLogger.debug(TAG, `toggleUserRole - userId=${user.id} nextRole=${nextRole}`);
      try {
        const updated = await userRepository.updateUser(user.id, { role: nextRole });
        setState((prev) => ({
          ...prev,
          users: prev.users.map((u) => (u.id === updated.id ? updated : u)),
        }));
        showToast(t('main_settings_users_toast_updated'), 'info');
      } catch (err) {
        AppLogger.error(TAG, 'toggleUserRole - failed', err);
        showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
      }
    },
    [showToast, t, userRepository],
  );

  const toggleUserActive = useCallback(
    async (user: User) => {
      AppLogger.debug(TAG, `toggleUserActive - userId=${user.id} nextActive=${!user.active}`);
      try {
        const updated = await userRepository.updateUser(user.id, { active: !user.active });
        setState((prev) => ({
          ...prev,
          users: prev.users.map((u) => (u.id === updated.id ? updated : u)),
        }));
        showToast(t('main_settings_users_toast_updated'), 'info');
      } catch (err) {
        AppLogger.error(TAG, 'toggleUserActive - failed', err);
        showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
      }
    },
    [showToast, t, userRepository],
  );

  const requestDeleteUser = useCallback((user: User) => {
    setState((prev) => ({ ...prev, pendingDeleteUser: user }));
  }, []);

  const dismissDeleteUser = useCallback(() => {
    setState((prev) => ({ ...prev, pendingDeleteUser: null }));
  }, []);

  const confirmDeleteUser = useCallback(async () => {
    const target = state.pendingDeleteUser;
    if (!target) return;
    AppLogger.debug(TAG, `confirmDeleteUser - userId=${target.id}`);
    setState((prev) => ({ ...prev, isDeletingUser: true }));
    try {
      await userRepository.deleteUser(target.id);
      setState((prev) => ({
        ...prev,
        users: prev.users.filter((u) => u.id !== target.id),
        pendingDeleteUser: null,
        isDeletingUser: false,
      }));
      showToast(t('main_settings_users_toast_deleted', { username: target.username }), 'warning');
    } catch (err) {
      AppLogger.error(TAG, 'confirmDeleteUser - failed', err);
      setState((prev) => ({ ...prev, isDeletingUser: false }));
      showToast(err instanceof Error ? err.message : t('common_unknown_error'), 'error');
    }
  }, [showToast, state.pendingDeleteUser, t, userRepository]);

  return {
    state,
    changePassword,
    saveSettingsPatch,
    refreshOpenCodeModels,
    refreshOpenCodeUsage,
    testOpenCode,
    startCloudOAuth,
    exchangeCloudOAuth,
    testCloudConnection,
    disconnectCloud,
    switchStorageMode,
    dismissStorageSwitchError,
    updateQuietRules,
    uploadConsoleKeys,
    openNewUserModal,
    closeNewUserModal,
    createUser,
    toggleUserRole,
    toggleUserActive,
    requestDeleteUser,
    dismissDeleteUser,
    confirmDeleteUser,
  };
}
