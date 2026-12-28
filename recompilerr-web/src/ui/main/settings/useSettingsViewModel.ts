import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { AiProviderId } from '../../../data/model/AiProviderId';
import type { AiTransportMode } from '../../../data/model/AiTransportMode';
import type { ApiToken } from '../../../data/model/ApiToken';
import type { CloudOAuthExchangeRequest } from '../../../data/model/CloudOAuthExchangeRequest';
import type { CloudOAuthStartRequest } from '../../../data/model/CloudOAuthStartRequest';
import type { CloudOAuthStartResponse } from '../../../data/model/CloudOAuthStartResponse';
import type { CloudProviderId } from '../../../data/model/CloudProviderId';
import type { AppSettings } from '../../../data/model/AppSettings';
import type { CreateApiTokenRequest } from '../../../data/model/CreateApiTokenRequest';
import type { CreateUserRequest } from '../../../data/model/CreateUserRequest';
import { MAX_FIRMWARE_GIB } from '../../../data/model/MaxFirmwareGib';
import type { StorageBackendMode } from '../../../data/model/StorageBackendMode';
import type { UpdateSettingsRequest } from '../../../data/model/UpdateSettingsRequest';
import type { UpdateUserAiRequest } from '../../../data/model/UpdateUserAiRequest';
import type { User } from '../../../data/model/User';
import type { WebdavConnectRequest } from '../../../data/model/WebdavConnectRequest';
import { ApiError } from '../../../data/remote/ApiError';
import { useAppContainer } from '../../../di/useAppContainer';
import { useErrorMessage } from '../../../i18n/useErrorMessage';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { usePendingActions } from '../../app/usePendingActions';
import { useRequestOrder } from '../../app/useRequestOrder';
import { useSession } from '../../app/useSession';
import { useToast } from '../../components/useToast';
import type { SettingsDraft } from './SettingsDraft';
import type { SettingsState } from './SettingsState';
import type { SettingsTarget } from './SettingsTarget';
import type { UserAction } from './UserAction';
import type { WebdavTestOutcome } from './WebdavTestOutcome';

const TAG = 'useSettingsViewModel';

export function useSettingsViewModel(isAdmin: boolean) {
  const { authRepository, apiTokenRepository, gameRepository, settingsRepository, userRepository } =
    useAppContainer();
  const { state: sessionState, refreshServerStatus, subscribeEvents } = useSession();
  const { showToast } = useToast();
  const { t } = useI18n();
  const errorMessage = useErrorMessage();
  const { pendingAction, run } = usePendingActions();
  const startRequest = useRequestOrder();

  const [state, setState] = useState<SettingsState>({
    isLoading: isAdmin,
    loadError: null,
    settings: null,
    draft: {},
    serverStatus: null,
    consoles: [],
    firmwareUploads: {},
    users: [],
    apiTokens: [],
    createApiTokenModalOpen: false,
    createdApiToken: null,
    isChangingPassword: false,
    aiProviders: [],
    aiTestLoading: false,
    aiTestResult: null,
    userAiSettings: null,
    userAiLoading: true,
    userAiModels: [],
    userAiModelsSource: null,
    userAiModelsLoading: false,
    userAiModelsFailed: false,
    userAiUsage: null,
    userAiUsageLoading: false,
    userAiUsageFailed: false,
    userAiTestLoading: false,
    userAiTestResult: null,
    opencodeModels: [],
    opencodeModelsSource: null,
    opencodeModelsLoading: isAdmin,
    opencodeModelsFailed: false,
    opencodeUsage: null,
    opencodeUsageLoading: isAdmin,
    opencodeUsageFailed: false,
    cloudStatus: null,
    cloudTestLoading: false,
    cloudTestResult: null,
    webdavOutcome: null,
    storageSwitchLoading: false,
    storageSwitchError: null,
    newUserModalOpen: false,
    isCreatingUser: false,
    pendingDeleteUser: null,
  });

  const loadAdminData = useCallback(async () => {
    if (!isAdmin) {
      setState((prev) => ({ ...prev, isLoading: false }));
      return;
    }
    AppLogger.debug(TAG, 'loadAdminData - loading settings, server status, consoles, users');
    const isCurrent = startRequest('settings');
    setState((prev) => ({ ...prev, isLoading: true, loadError: null }));
    try {
      const [settings, serverStatus, consoles, users, cloudStatus, aiProviders, apiTokens] =
        await Promise.all([
          settingsRepository.getSettings(),
          settingsRepository.getServerStatus(),
          gameRepository.listConsoles(),
          userRepository.listUsers(),
          settingsRepository.getCloudStatus().catch(() => null),
          settingsRepository.listAiProviders().catch(() => []),
          apiTokenRepository.listApiTokens().catch(() => [] as ApiToken[]),
        ]);
      if (!isCurrent()) return;
      setState((prev) => ({
        ...prev,
        isLoading: false,
        settings,
        serverStatus,
        consoles,
        users,
        cloudStatus,
        aiProviders,
        apiTokens,
      }));
    } catch (err) {
      if (!isCurrent()) return;
      AppLogger.error(TAG, 'loadAdminData - failed', err);
      const loadError = errorMessage(err);
      setState((prev) => ({ ...prev, isLoading: false, loadError }));
      showToast(loadError, 'error');
    }
  }, [
    apiTokenRepository,
    errorMessage,
    gameRepository,
    isAdmin,
    settingsRepository,
    showToast,
    startRequest,
    userRepository,
  ]);

  const activeProviderRef = useRef<AiProviderId>('opencode');
  const activeTransportRef = useRef<AiTransportMode>('cli');
  activeProviderRef.current = state.settings?.ai?.provider ?? 'opencode';
  activeTransportRef.current = state.settings?.ai?.transport ?? 'cli';

  // Both ask the AI provider, which takes seconds. Nothing else in Settings waits for them.
  const loadOpenCodeModels = useCallback(
    async (
      notifyError: boolean,
      providerOverride?: AiProviderId,
      transportOverride?: AiTransportMode,
    ) => {
      const provider = providerOverride ?? activeProviderRef.current;
      const transport = transportOverride ?? activeTransportRef.current;
      AppLogger.debug(
        TAG,
        `loadOpenCodeModels - querying models provider=${provider} transport=${transport}`,
      );
      const isCurrent = startRequest('opencode-models');
      setState((prev) => ({ ...prev, opencodeModelsLoading: true, opencodeModelsFailed: false }));
      try {
        const modelsRes =
          provider === 'opencode' && transport === 'cli'
            ? await settingsRepository.listOpenCodeModels()
            : await settingsRepository.listAiModels(provider, transport);
        if (!isCurrent()) return;
        setState((prev) => ({
          ...prev,
          opencodeModels: modelsRes.models,
          opencodeModelsSource: modelsRes.source,
          opencodeModelsLoading: false,
        }));
      } catch (err) {
        if (!isCurrent()) return;
        AppLogger.error(TAG, 'loadOpenCodeModels - failed', err);
        setState((prev) => ({ ...prev, opencodeModelsLoading: false, opencodeModelsFailed: true }));
        if (!notifyError) return;
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, settingsRepository, showToast, startRequest],
  );

  const loadOpenCodeUsage = useCallback(
    async (
      notifyError: boolean,
      providerOverride?: AiProviderId,
      transportOverride?: AiTransportMode,
    ) => {
      const provider = providerOverride ?? activeProviderRef.current;
      const transport = transportOverride ?? activeTransportRef.current;
      AppLogger.debug(
        TAG,
        `loadOpenCodeUsage - loading usage provider=${provider} transport=${transport}`,
      );
      const isCurrent = startRequest('opencode-usage');
      setState((prev) => ({ ...prev, opencodeUsageLoading: true, opencodeUsageFailed: false }));
      try {
        const usageRes =
          provider === 'opencode' && transport === 'cli'
            ? await settingsRepository.getOpenCodeUsage()
            : await settingsRepository.getAiUsage(provider, transport);
        if (!isCurrent()) return;
        setState((prev) => ({ ...prev, opencodeUsage: usageRes, opencodeUsageLoading: false }));
      } catch (err) {
        if (!isCurrent()) return;
        AppLogger.error(TAG, 'loadOpenCodeUsage - failed', err);
        setState((prev) => ({ ...prev, opencodeUsageLoading: false, opencodeUsageFailed: true }));
        if (!notifyError) return;
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, settingsRepository, showToast, startRequest],
  );

  const userAiProviderRef = useRef<AiProviderId>('opencode');
  const userAiTransportRef = useRef<AiTransportMode>('cli');
  userAiProviderRef.current = state.userAiSettings?.ai?.provider ?? 'opencode';
  userAiTransportRef.current = state.userAiSettings?.ai?.transport ?? 'cli';

  const loadMyAiModels = useCallback(
    async (
      notifyError: boolean,
      providerOverride?: AiProviderId,
      transportOverride?: AiTransportMode,
    ) => {
      const provider = providerOverride ?? userAiProviderRef.current;
      const transport = transportOverride ?? userAiTransportRef.current;
      const isCurrent = startRequest('user-ai-models');
      setState((prev) => ({ ...prev, userAiModelsLoading: true, userAiModelsFailed: false }));
      try {
        const res = await settingsRepository.listMyAiModels(provider, transport);
        if (!isCurrent()) return;
        setState((prev) => ({
          ...prev,
          userAiModels: res.models,
          userAiModelsSource: res.source,
          userAiModelsLoading: false,
        }));
      } catch (err) {
        if (!isCurrent()) return;
        AppLogger.error(TAG, 'loadMyAiModels - failed', err);
        setState((prev) => ({ ...prev, userAiModelsLoading: false, userAiModelsFailed: true }));
        if (notifyError) showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, settingsRepository, showToast, startRequest],
  );

  const loadMyAiUsage = useCallback(
    async (
      notifyError: boolean,
      providerOverride?: AiProviderId,
      transportOverride?: AiTransportMode,
    ) => {
      const provider = providerOverride ?? userAiProviderRef.current;
      const transport = transportOverride ?? userAiTransportRef.current;
      const isCurrent = startRequest('user-ai-usage');
      setState((prev) => ({ ...prev, userAiUsageLoading: true, userAiUsageFailed: false }));
      try {
        const res = await settingsRepository.getMyAiUsage(provider, transport);
        if (!isCurrent()) return;
        setState((prev) => ({ ...prev, userAiUsage: res, userAiUsageLoading: false }));
      } catch (err) {
        if (!isCurrent()) return;
        AppLogger.error(TAG, 'loadMyAiUsage - failed', err);
        setState((prev) => ({ ...prev, userAiUsageLoading: false, userAiUsageFailed: true }));
        if (notifyError) showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, settingsRepository, showToast, startRequest],
  );

  const loadUserAiData = useCallback(async () => {
    const isCurrent = startRequest('user-ai');
    setState((prev) => ({ ...prev, userAiLoading: true }));
    try {
      const userAiSettings = await settingsRepository.getMyAiSettings();
      if (!isCurrent()) return;
      const providers =
        !isAdmin && userAiSettings.mode === 'per_user'
          ? await settingsRepository.listMyAiProviders().catch(() => [])
          : isAdmin
            ? null
            : [];
      if (!isCurrent()) return;
      setState((prev) => ({
        ...prev,
        userAiLoading: false,
        userAiSettings,
        aiProviders: providers !== null ? providers : prev.aiProviders,
      }));
      if (userAiSettings.mode === 'per_user') {
        const p = userAiSettings.ai?.provider ?? 'opencode';
        const tr = userAiSettings.ai?.transport ?? 'cli';
        void loadMyAiModels(false, p, tr);
        void loadMyAiUsage(false, p, tr);
      }
    } catch (err) {
      if (!isCurrent()) return;
      AppLogger.warn(TAG, `loadUserAiData - failed: ${String(err)}`);
      setState((prev) => ({ ...prev, userAiLoading: false }));
    }
  }, [isAdmin, loadMyAiModels, loadMyAiUsage, settingsRepository, startRequest]);

  // Through a ref: a change of language gives new functions, but it is no reason to load again
  const loadAllRef = useRef<() => void>(() => undefined);
  loadAllRef.current = () => {
    void loadAdminData();
    void loadUserAiData();
    if (!isAdmin) return;
    void loadOpenCodeModels(false);
    void loadOpenCodeUsage(false);
  };
  useEffect(() => {
    loadAllRef.current();
  }, [isAdmin]);

  // One at a time, so that the last change is also the last one that the server saves. The answer
  // has every setting, and it is newer than any reading that has not arrived yet.
  const writeQueueRef = useRef<Promise<unknown>>(Promise.resolve());
  const writeSettings = useCallback(
    (write: () => Promise<AppSettings>): Promise<AppSettings> => {
      const result = writeQueueRef.current.then(write).then((settings) => {
        startRequest('settings');
        setState((prev) => ({ ...prev, settings }));
        return settings;
      });
      writeQueueRef.current = result.catch(() => undefined);
      return result;
    },
    [startRequest],
  );

  const reloadSettings = useCallback(async () => {
    const isCurrent = startRequest('settings');
    try {
      const settings = await settingsRepository.getSettings();
      if (isCurrent()) setState((prev) => ({ ...prev, settings }));
    } catch (err) {
      AppLogger.warn(TAG, `reloadSettings - failed: ${String(err)}`);
    }
  }, [settingsRepository, startRequest]);

  const reloadStatus = useCallback(async () => {
    void refreshServerStatus();
    const isCurrent = startRequest('status');
    try {
      const [serverStatus, cloudStatus] = await Promise.all([
        settingsRepository.getServerStatus(),
        settingsRepository.getCloudStatus().catch(() => null),
      ]);
      if (!isCurrent()) return;
      setState((prev) => ({
        ...prev,
        serverStatus,
        cloudStatus: cloudStatus ?? prev.cloudStatus,
      }));
    } catch (err) {
      AppLogger.warn(TAG, `reloadStatus - failed: ${String(err)}`);
    }
  }, [refreshServerStatus, settingsRepository, startRequest]);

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
        showToast(errorMessage(err), 'error');
        return false;
      }
    },
    [authRepository, errorMessage, showToast, t],
  );

  /** For the buttons: gives whether it was saved. */
  const saveSettingsPatch = useCallback(
    async (patch: UpdateSettingsRequest, toastKey?: string): Promise<boolean> => {
      AppLogger.debug(TAG, 'saveSettingsPatch - updating settings');
      try {
        const updated = await writeSettings(() => settingsRepository.updateSettings(patch));
        void reloadStatus();
        const nextProvider = updated.ai?.provider ?? activeProviderRef.current;
        const nextTransport = updated.ai?.transport ?? activeTransportRef.current;
        if (
          patch.opencode_token !== undefined ||
          patch.ai_api_key !== undefined ||
          patch.ai_provider !== undefined ||
          patch.ai_transport !== undefined
        ) {
          setState((prev) => ({ ...prev, opencodeUsage: null, aiTestResult: null }));
          void loadOpenCodeModels(false, nextProvider, nextTransport);
          void loadOpenCodeUsage(false, nextProvider, nextTransport);
        }
        if (patch.ai_config_mode !== undefined) {
          void loadUserAiData();
        }
        if (toastKey) {
          showToast(t(toastKey), 'success');
        }
        return true;
      } catch (err) {
        AppLogger.error(TAG, 'saveSettingsPatch - failed', err);
        showToast(errorMessage(err), 'error');
        return false;
      }
    },
    [
      errorMessage,
      loadOpenCodeModels,
      loadOpenCodeUsage,
      loadUserAiData,
      reloadStatus,
      settingsRepository,
      showToast,
      t,
      writeSettings,
    ],
  );

  // For the switches, lists and sliders: the value is shown at once, and goes back if it is not
  // saved. While a field is being saved only its last value waits, as a slider gives many.
  const waitingRef = useRef(new Map<string, { draft: SettingsDraft; toastKey?: string }>());
  const adjustSettings = useCallback(
    (draft: SettingsDraft, toastKey?: string) => {
      const fields = Object.keys(draft) as (keyof SettingsDraft)[];
      const target = `adjust:${fields.join()}`;
      waitingRef.current.set(target, { draft, toastKey });
      setState((prev) => ({ ...prev, draft: { ...prev.draft, ...draft } }));
      void run(target, 'save', async () => {
        for (;;) {
          const next = waitingRef.current.get(target);
          if (!next) break;
          waitingRef.current.delete(target);
          await saveSettingsPatch(next.draft, next.toastKey);
        }
        setState((prev) => {
          const rest = { ...prev.draft };
          fields.forEach((field) => delete rest[field]);
          return { ...prev, draft: rest };
        });
      });
    },
    [run, saveSettingsPatch],
  );

  const testOpenCode = useCallback(
    async (token?: string, model?: string) => {
      const provider = activeProviderRef.current;
      const transport = activeTransportRef.current;
      AppLogger.debug(TAG, `testOpenCode - testing provider=${provider} transport=${transport}`);
      setState((prev) => ({ ...prev, aiTestLoading: true }));
      try {
        const result =
          provider === 'opencode' && transport === 'cli'
            ? await settingsRepository.testOpenCode(token, model)
            : await settingsRepository.testAiConnection({
                provider,
                transport,
                api_key: token,
                model,
                persist: true,
              });
        setState((prev) => ({ ...prev, aiTestLoading: false, aiTestResult: result }));
        void reloadSettings();
        void loadOpenCodeUsage(false, provider, transport);
        showToast(
          result.ok ? t('main_settings_ai_test_ok', { ms: result.latency_ms }) : result.message,
          result.ok ? 'success' : 'error',
        );
      } catch (err) {
        AppLogger.error(TAG, 'testOpenCode - failed', err);
        const msg = errorMessage(err, 'main_settings_ai_test_fail');
        setState((prev) => ({
          ...prev,
          aiTestLoading: false,
          aiTestResult: {
            ok: false,
            latency_ms: 0,
            message: msg,
            cli_detected: false,
            provider,
            transport,
          },
        }));
        showToast(msg, 'error');
      }
    },
    [errorMessage, loadOpenCodeUsage, reloadSettings, settingsRepository, showToast, t],
  );

  const startCloudOAuth = useCallback(
    async (params: CloudOAuthStartRequest): Promise<CloudOAuthStartResponse | null> => {
      AppLogger.debug(TAG, 'startCloudOAuth - requesting auth url');
      try {
        const res = await settingsRepository.startCloudOAuth(params);
        if (res.mode !== 'broker') {
          await reloadSettings();
        }
        return res;
      } catch (err) {
        AppLogger.error(TAG, 'startCloudOAuth - failed', err);
        showToast(errorMessage(err), 'error');
        return null;
      }
    },
    [errorMessage, reloadSettings, settingsRepository, showToast],
  );

  const exchangeCloudOAuth = useCallback(
    async (params: CloudOAuthExchangeRequest): Promise<boolean> => {
      AppLogger.debug(TAG, 'exchangeCloudOAuth - completing OAuth exchange');
      try {
        await writeSettings(() => settingsRepository.exchangeCloudOAuth(params));
        void reloadStatus();
        showToast(t('main_settings_cloud_toast_connected'), 'success');
        return true;
      } catch (err) {
        AppLogger.error(TAG, 'exchangeCloudOAuth - failed', err);
        showToast(errorMessage(err), 'error');
        return false;
      }
    },
    [errorMessage, reloadStatus, settingsRepository, showToast, t, writeSettings],
  );

  const loadedCloudRef = useRef(state.settings?.cloud);
  loadedCloudRef.current = state.settings?.cloud;

  const webdavFailure = useCallback(
    (err: unknown): WebdavTestOutcome => {
      const code = err instanceof ApiError ? err.code : undefined;
      const params: ApiError['params'] = err instanceof ApiError ? err.params : {};
      return {
        ok: false,
        message: errorMessage(err),
        code,
        step: params.step === undefined ? undefined : String(params.step),
        folder: params.folder === undefined ? undefined : String(params.folder),
        canRestore: params.storage_id !== undefined,
      };
    },
    [errorMessage],
  );

  const webdavAbortRef = useRef<AbortController | null>(null);
  /** Gives whether it was connected. A failure stays on the screen, next to the form. */
  const connectWebdav = useCallback(
    async (req: WebdavConnectRequest): Promise<boolean> => {
      AppLogger.debug(TAG, 'connectWebdav - testing the connection');
      const controller = new AbortController();
      webdavAbortRef.current = controller;
      startRequest('cloud-test'); // a test that has not answered yet was for the earlier connection
      setState((prev) => ({ ...prev, webdavOutcome: null }));
      try {
        const res = await settingsRepository.connectWebdav(req, controller.signal);
        startRequest('settings');
        const webdavOutcome = {
          ok: true,
          message: t(
            res.is_new_storage
              ? 'main_settings_webdav_connected_new'
              : 'main_settings_webdav_connected_known',
          ),
          usedBytes: res.storage_used_bytes,
          limitBytes: res.storage_limit_bytes,
        };
        setState((prev) => ({ ...prev, settings: res.settings, cloudTestResult: null, webdavOutcome }));
        void reloadStatus();
        showToast(t('main_settings_webdav_toast_connected'), 'success');
        return true;
      } catch (err) {
        if (controller.signal.aborted) {
          AppLogger.debug(TAG, 'connectWebdav - canceled');
          // It can have been saved at the last moment
          void reloadSettings();
          void reloadStatus();
          showToast(t('main_settings_webdav_toast_canceled'), 'info');
          return false;
        }
        AppLogger.error(TAG, 'connectWebdav - failed', err);
        const webdavOutcome = webdavFailure(err);
        setState((prev) => ({ ...prev, webdavOutcome }));
        return false;
      } finally {
        webdavAbortRef.current = null;
      }
    },
    [reloadSettings, reloadStatus, settingsRepository, showToast, startRequest, t, webdavFailure],
  );

  /** Of a new connection or of the saved one. */
  const cancelWebdavTest = useCallback(() => webdavAbortRef.current?.abort(), []);

  const dismissWebdavOutcome = useCallback(() => {
    setState((prev) => (prev.webdavOutcome ? { ...prev, webdavOutcome: null } : prev));
  }, []);

  const testCloudConnection = useCallback(async () => {
    AppLogger.debug(TAG, 'testCloudConnection - testing active provider');
    const isCurrent = startRequest('cloud-test');
    const isWebdav = loadedCloudRef.current?.active_provider === 'webdav';
    const controller = new AbortController();
    if (isWebdav) webdavAbortRef.current = controller;
    setState((prev) => ({ ...prev, cloudTestLoading: true }));
    try {
      const result = await settingsRepository.testCloudConnection(controller.signal);
      // A failed test has the same fields as an error
      const failure = new ApiError(400, result.message, result.code, undefined, result.params);
      setState((prev) => ({ ...prev, cloudTestLoading: false }));
      if (!isCurrent()) return;
      if (isWebdav) {
        const webdavOutcome = result.ok
          ? {
              ok: true,
              message: t('main_settings_webdav_test_ok'),
              usedBytes: result.storage_used_bytes,
              limitBytes: result.storage_limit_bytes,
            }
          : webdavFailure(failure);
        setState((prev) => ({ ...prev, webdavOutcome }));
        return;
      }
      const message = result.ok ? result.message : errorMessage(failure);
      setState((prev) => ({ ...prev, cloudTestResult: { ...result, message } }));
      showToast(message, result.ok ? 'success' : 'error');
    } catch (err) {
      if (controller.signal.aborted) {
        setState((prev) => ({ ...prev, cloudTestLoading: false }));
        showToast(t('main_settings_webdav_toast_canceled'), 'info');
        return;
      }
      AppLogger.error(TAG, 'testCloudConnection - failed', err);
      setState((prev) => ({ ...prev, cloudTestLoading: false }));
      if (!isCurrent()) return;
      showToast(errorMessage(err), 'error');
    }
  }, [errorMessage, settingsRepository, showToast, startRequest, t, webdavFailure]);

  const disconnectCloud = useCallback(async () => {
    AppLogger.debug(TAG, 'disconnectCloud - disconnecting cloud provider');
    const isWebdav = loadedCloudRef.current?.active_provider === 'webdav';
    try {
      await writeSettings(() => settingsRepository.disconnectCloud());
      startRequest('cloud-test'); // a test that has not answered yet was for this connection
      setState((prev) => ({ ...prev, cloudTestResult: null, webdavOutcome: null }));
      void reloadStatus();
      showToast(
        t(isWebdav ? 'main_settings_webdav_toast_disconnected' : 'main_settings_cloud_toast_disconnected'),
        'warning',
      );
    } catch (err) {
      AppLogger.error(TAG, 'disconnectCloud - failed', err);
      showToast(errorMessage(err), 'error');
    }
  }, [errorMessage, reloadStatus, settingsRepository, showToast, startRequest, t, writeSettings]);

  const switchStorageMode = useCallback(
    async (mode: StorageBackendMode, provider?: CloudProviderId) => {
      AppLogger.debug(TAG, `switchStorageMode - mode=${mode}`);
      setState((prev) => ({ ...prev, storageSwitchLoading: true, storageSwitchError: null }));
      try {
        await writeSettings(() =>
          settingsRepository.updateSettings({
            cloud_storage_backend: mode,
            ...(provider ? { cloud_active_provider: provider } : {}),
          }),
        );
        setState((prev) => ({ ...prev, storageSwitchLoading: false }));
        void (provider ? reloadStatus() : refreshServerStatus());
        showToast(t(`main_settings_storage_toast_${mode}`), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'switchStorageMode - failed', err);
        setState((prev) => ({
          ...prev,
          storageSwitchLoading: false,
          storageSwitchError: errorMessage(err),
        }));
      }
    },
    [errorMessage, refreshServerStatus, reloadStatus, settingsRepository, showToast, t, writeSettings],
  );

  const dismissStorageSwitchError = useCallback(() => {
    setState((prev) => ({ ...prev, storageSwitchError: null }));
  }, []);

  useEffect(() => {
    if (!isAdmin) return undefined;
    return subscribeEvents((event) => {
      if (event.type !== 'server_status') return;
      const nextStatus = event.payload;
      setState((prev) => {
        const nextTotal = Math.max(1, nextStatus.cpu_total);
        const nextAssigned = Math.max(1, Math.min(nextStatus.cpu_assigned, nextTotal));
        const nextSettings =
          prev.settings && prev.settings.cpu_assigned !== nextAssigned
            ? { ...prev.settings, cpu_assigned: nextAssigned }
            : prev.settings;
        const nextDraft =
          prev.draft.cpu_assigned !== undefined && prev.draft.cpu_assigned > nextTotal
            ? { ...prev.draft, cpu_assigned: Math.min(prev.draft.cpu_assigned, nextTotal) }
            : prev.draft;
        return {
          ...prev,
          serverStatus: nextStatus,
          settings: nextSettings,
          draft: nextDraft,
        };
      });
    });
  }, [isAdmin, subscribeEvents]);

  // Another administrator can change the AI configuration mode while this screen is open
  const serverAiConfigMode = sessionState.serverStatus?.ai_config_mode;
  const loadedUserAiModeRef = useRef(state.userAiSettings?.mode);
  loadedUserAiModeRef.current = state.userAiSettings?.mode;
  const userAiLoadingRef = useRef(state.userAiLoading);
  userAiLoadingRef.current = state.userAiLoading;
  const loadUserAiDataRef = useRef(loadUserAiData);
  loadUserAiDataRef.current = loadUserAiData;
  useEffect(() => {
    const loadedMode = loadedUserAiModeRef.current;
    if (!loadedMode || !serverAiConfigMode || userAiLoadingRef.current) return;
    if (loadedMode === serverAiConfigMode) return;
    void loadUserAiDataRef.current();
  }, [serverAiConfigMode]);

  // Another administrator can change the storage while this screen is open
  const storageBackend = sessionState.serverStatus?.storage_backend;
  const cloudConnected = sessionState.serverStatus?.cloud_connected;
  const activeProvider = sessionState.serverStatus?.active_cloud_provider;
  const storageId = sessionState.serverStatus?.storage_id;
  useEffect(() => {
    const loaded = loadedCloudRef.current;
    if (!loaded || !storageBackend) return;
    const isSameProvider = !activeProvider || loaded.active_provider === activeProvider;
    const isSameStorage = !storageId || loaded.webdav?.storage_id === storageId;
    if (
      loaded.storage_backend === storageBackend &&
      loaded.connected === cloudConnected &&
      isSameProvider &&
      isSameStorage
    ) {
      return;
    }
    const isCurrent = startRequest('settings');
    void Promise.all([
      settingsRepository.getSettings({ background: true }),
      settingsRepository.getCloudStatus({ background: true }),
    ])
      .then(([settings, cloudStatus]) => {
        if (isCurrent()) setState((prev) => ({ ...prev, settings, cloudStatus }));
      })
      .catch((err) => AppLogger.warn(TAG, `storage change - reload failed: ${String(err)}`));
  }, [activeProvider, cloudConnected, settingsRepository, startRequest, storageBackend, storageId]);

  const uploadConsoleKeys = useCallback(
    async (consoleId: string, file: File) => {
      AppLogger.debug(TAG, `uploadConsoleKeys - consoleId=${consoleId} file=${file.name}`);
      try {
        const updatedConsole = await gameRepository.uploadConsoleKeys(consoleId, file);
        setState((prev) => ({
          ...prev,
          consoles: prev.consoles.map((c) => (c.id === updatedConsole.id ? updatedConsole : c)),
        }));
        showToast(t('main_settings_consoles_keys_toast_ok', { console: updatedConsole.name }), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'uploadConsoleKeys - failed', err);
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, gameRepository, showToast, t],
  );

  const uploadConsoleFirmware = useCallback(
    async (consoleId: string, file: File) => {
      AppLogger.debug(TAG, `uploadConsoleFirmware - consoleId=${consoleId} bytes=${file.size}`);
      if (file.size > MAX_FIRMWARE_GIB * 1024 ** 3) {
        showToast(t('common_error_firmware_too_large', { max_gib: MAX_FIRMWARE_GIB }), 'error');
        return;
      }
      const showPercent = (percent: number) =>
        setState((prev) => ({
          ...prev,
          firmwareUploads: { ...prev.firmwareUploads, [consoleId]: percent },
        }));
      showPercent(0);
      try {
        const updated = await gameRepository.uploadConsoleFirmware(consoleId, file, showPercent);
        setState((prev) => ({
          ...prev,
          consoles: prev.consoles.map((c) => (c.id === updated.id ? updated : c)),
        }));
        showToast(t('main_settings_consoles_firmware_toast_ok', { console: updated.name }), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'uploadConsoleFirmware - failed', err);
        showToast(errorMessage(err), 'error');
      } finally {
        setState((prev) => {
          const { [consoleId]: _ended, ...firmwareUploads } = prev.firmwareUploads;
          return { ...prev, firmwareUploads };
        });
      }
    },
    [errorMessage, gameRepository, showToast, t],
  );

  const deleteConsoleFirmware = useCallback(
    async (consoleId: string) => {
      AppLogger.debug(TAG, `deleteConsoleFirmware - consoleId=${consoleId}`);
      try {
        const updated = await gameRepository.deleteConsoleFirmware(consoleId);
        setState((prev) => ({
          ...prev,
          consoles: prev.consoles.map((c) => (c.id === updated.id ? updated : c)),
        }));
        showToast(
          t('main_settings_consoles_firmware_toast_deleted', { console: updated.name }),
          'success',
        );
      } catch (err) {
        AppLogger.error(TAG, 'deleteConsoleFirmware - failed', err);
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, gameRepository, showToast, t],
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
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, showToast, t, userRepository],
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
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, showToast, t, userRepository],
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
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, showToast, t, userRepository],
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
    try {
      await userRepository.deleteUser(target.id);
      setState((prev) => ({
        ...prev,
        users: prev.users.filter((u) => u.id !== target.id),
        // The dialog can be open for another user by now
        pendingDeleteUser: prev.pendingDeleteUser?.id === target.id ? null : prev.pendingDeleteUser,
      }));
      showToast(t('main_settings_users_toast_deleted', { username: target.username }), 'warning');
    } catch (err) {
      AppLogger.error(TAG, 'confirmDeleteUser - failed', err);
      showToast(errorMessage(err), 'error');
    }
  }, [errorMessage, showToast, state.pendingDeleteUser, t, userRepository]);

  const openCreateApiTokenModal = useCallback(() => {
    setState((prev) => ({ ...prev, createApiTokenModalOpen: true, createdApiToken: null }));
  }, []);

  const closeCreateApiTokenModal = useCallback(() => {
    setState((prev) => ({ ...prev, createApiTokenModalOpen: false, createdApiToken: null }));
  }, []);

  const createApiToken = useCallback(
    async (req: CreateApiTokenRequest) => {
      AppLogger.debug(TAG, `createApiToken - name=${req.name}`);
      try {
        const res = await apiTokenRepository.createApiToken(req);
        setState((prev) => ({
          ...prev,
          apiTokens: [res.api_token, ...prev.apiTokens],
          createdApiToken: res,
        }));
        showToast(t('main_settings_api_token_toast_created'), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'createApiToken - failed', err);
        showToast(errorMessage(err), 'error');
      }
    },
    [apiTokenRepository, errorMessage, showToast, t],
  );

  const revokeApiToken = useCallback(
    async (token: ApiToken) => {
      AppLogger.debug(TAG, `revokeApiToken - id=${token.id}`);
      try {
        await apiTokenRepository.revokeApiToken(token.id);
        setState((prev) => ({
          ...prev,
          apiTokens: prev.apiTokens.filter((item) => item.id !== token.id),
        }));
        showToast(t('main_settings_api_token_toast_revoked', { name: token.name }), 'warning');
      } catch (err) {
        AppLogger.error(TAG, 'revokeApiToken - failed', err);
        showToast(errorMessage(err), 'error');
      }
    },
    [apiTokenRepository, errorMessage, showToast, t],
  );

  const updateMyAiSettings = useCallback(
    async (req: UpdateUserAiRequest, toastKey: string): Promise<boolean> => {
      try {
        const res = await settingsRepository.updateMyAiSettings(req);
        setState((prev) => ({ ...prev, userAiSettings: res, userAiTestResult: null }));
        if (res.mode === 'per_user') {
          const p = res.ai?.provider ?? 'opencode';
          const tr = res.ai?.transport ?? 'cli';
          if (req.provider !== undefined || req.transport !== undefined || req.api_key !== undefined) {
            void loadMyAiModels(false, p, tr);
            void loadMyAiUsage(false, p, tr);
          }
        }
        showToast(t(toastKey), 'success');
        return true;
      } catch (err) {
        AppLogger.error(TAG, 'updateMyAiSettings - failed', err);
        showToast(errorMessage(err), 'error');
        return false;
      }
    },
    [errorMessage, loadMyAiModels, loadMyAiUsage, settingsRepository, showToast, t],
  );

  const clearMyAiSettings = useCallback(async (): Promise<boolean> => {
    try {
      const res = await settingsRepository.clearMyAiSettings();
      setState((prev) => ({
        ...prev,
        userAiSettings: res,
        userAiTestResult: null,
        userAiUsage: null,
      }));
      showToast(t('main_settings_ai_user_toast_cleared'), 'warning');
      return true;
    } catch (err) {
      AppLogger.error(TAG, 'clearMyAiSettings - failed', err);
      showToast(errorMessage(err), 'error');
      return false;
    }
  }, [errorMessage, settingsRepository, showToast, t]);

  const testMyAiConnection = useCallback(
    async (token?: string, model?: string) => {
      const provider = userAiProviderRef.current;
      const transport = userAiTransportRef.current;
      setState((prev) => ({ ...prev, userAiTestLoading: true }));
      try {
        const result = await settingsRepository.testMyAiConnection({
          provider,
          transport,
          api_key: token,
          model,
          persist: true,
        });
        setState((prev) => ({ ...prev, userAiTestLoading: false, userAiTestResult: result }));
        void loadUserAiData();
        showToast(
          result.ok ? t('main_settings_ai_test_ok', { ms: result.latency_ms }) : result.message,
          result.ok ? 'success' : 'error',
        );
      } catch (err) {
        AppLogger.error(TAG, 'testMyAiConnection - failed', err);
        const msg = errorMessage(err, 'main_settings_ai_test_fail');
        setState((prev) => ({
          ...prev,
          userAiTestLoading: false,
          userAiTestResult: {
            ok: false,
            latency_ms: 0,
            message: msg,
            cli_detected: false,
            provider,
            transport,
          },
        }));
        showToast(msg, 'error');
      }
    },
    [errorMessage, loadUserAiData, settingsRepository, showToast, t],
  );

  const settings = useMemo(
    () => state.settings && { ...state.settings, ...state.draft },
    [state.settings, state.draft],
  );

  return {
    state,
    /** With the changes that are being saved. `state.settings` has only the saved ones. */
    settings,
    isPending: (target: SettingsTarget) => pendingAction(target) !== undefined,
    userAction: (userId: string) => pendingAction(`user:${userId}`) as UserAction | undefined,
    isUploadingKeys: (consoleId: string) => pendingAction(`keys:${consoleId}`) !== undefined,
    isDeletingFirmware: (consoleId: string) => pendingAction(`firmware:${consoleId}`) === 'delete',
    isCreatingApiToken: pendingAction('api-token-create') !== undefined,
    isRevokingApiToken: (tokenId: string) => pendingAction(`api-token-revoke:${tokenId}`) !== undefined,
    isDeletingUser: pendingAction(`delete:${state.pendingDeleteUser?.id}`) !== undefined,
    reload: loadAdminData,
    changePassword: async (currentPassword: string, newPassword: string) =>
      (await run('password', 'change', () => changePassword(currentPassword, newPassword))) ??
      false,
    /** Gives false if it was not saved or the same target is already being saved. */
    saveSettings: async (
      target: SettingsTarget,
      patch: UpdateSettingsRequest,
      toastKey: string,
    ): Promise<boolean> =>
      (await run(target, 'save', () => saveSettingsPatch(patch, toastKey))) ?? false,
    adjustSettings,
    refreshOpenCodeModels: () =>
      run('opencode-models', 'refresh', () => loadOpenCodeModels(true)),
    refreshOpenCodeUsage: () => run('opencode-usage', 'refresh', () => loadOpenCodeUsage(true)),
    testOpenCode: (token?: string, model?: string) =>
      run('opencode-test', 'test', () => testOpenCode(token, model)),
    saveMyAiSettings: async (
      target: SettingsTarget,
      patch: UpdateUserAiRequest,
      toastKey: string,
    ): Promise<boolean> =>
      (await run(target, 'save', () => updateMyAiSettings(patch, toastKey))) ?? false,
    clearMyAiSettings: async (): Promise<boolean> =>
      (await run('user-ai-clear', 'clear', clearMyAiSettings)) ?? false,
    refreshMyAiModels: () => run('user-ai-models', 'refresh', () => loadMyAiModels(true)),
    refreshMyAiUsage: () => run('user-ai-usage', 'refresh', () => loadMyAiUsage(true)),
    testMyAiConnection: (token?: string, model?: string) =>
      run('user-ai-test', 'test', () => testMyAiConnection(token, model)),
    startCloudOAuth: async (params: CloudOAuthStartRequest) =>
      (await run('cloud-oauth-start', 'start', () => startCloudOAuth(params))) ?? null,
    exchangeCloudOAuth: async (params: CloudOAuthExchangeRequest) =>
      (await run('cloud-oauth-exchange', 'exchange', () => exchangeCloudOAuth(params))) ?? false,
    testCloudConnection: () => run('cloud-test', 'test', testCloudConnection),
    disconnectCloud: () => run('cloud-disconnect', 'disconnect', disconnectCloud),
    connectWebdav: async (req: WebdavConnectRequest) =>
      (await run('webdav-connect', 'connect', () => connectWebdav(req))) ?? false,
    cancelWebdavTest,
    dismissWebdavOutcome,
    switchStorageMode: (mode: StorageBackendMode, provider?: CloudProviderId) =>
      run('storage-mode', 'switch', () => switchStorageMode(mode, provider)),
    dismissStorageSwitchError,
    uploadConsoleKeys: (consoleId: string, file: File) =>
      run(`keys:${consoleId}`, 'upload', () => uploadConsoleKeys(consoleId, file)),
    uploadConsoleFirmware: (consoleId: string, file: File) =>
      run(`firmware:${consoleId}`, 'upload', () => uploadConsoleFirmware(consoleId, file)),
    deleteConsoleFirmware: (consoleId: string) =>
      run(`firmware:${consoleId}`, 'delete', () => deleteConsoleFirmware(consoleId)),
    openNewUserModal,
    closeNewUserModal,
    createUser: (req: CreateUserRequest) => run('new-user', 'create', () => createUser(req)),
    toggleUserRole: (user: User) =>
      run(`user:${user.id}`, 'role' satisfies UserAction, () => toggleUserRole(user)),
    toggleUserActive: (user: User) =>
      run(`user:${user.id}`, 'active' satisfies UserAction, () => toggleUserActive(user)),
    requestDeleteUser,
    dismissDeleteUser,
    confirmDeleteUser: () =>
      run(`delete:${state.pendingDeleteUser?.id}`, 'delete', confirmDeleteUser),
    openCreateApiTokenModal,
    closeCreateApiTokenModal,
    createApiToken: async (req: CreateApiTokenRequest) => {
      await run('api-token-create', 'create', () => createApiToken(req));
    },
    revokeApiToken: async (token: ApiToken) => {
      await run(`api-token-revoke:${token.id}`, 'revoke', () => revokeApiToken(token));
    },
  };
}
