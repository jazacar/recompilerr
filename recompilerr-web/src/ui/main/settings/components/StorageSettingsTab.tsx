import { useState } from 'react';
import { useLocation } from 'react-router-dom';
import type { AppSettings } from '../../../../data/model/AppSettings';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { CloudOAuthExchangeRequest } from '../../../../data/model/CloudOAuthExchangeRequest';
import type { CloudOAuthStartRequest } from '../../../../data/model/CloudOAuthStartRequest';
import type { CloudOAuthStartResponse } from '../../../../data/model/CloudOAuthStartResponse';
import type { CloudStatusResponse } from '../../../../data/model/CloudStatusResponse';
import type { CloudProviderId } from '../../../../data/model/CloudProviderId';
import type { CloudTestResponse } from '../../../../data/model/CloudTestResponse';
import type { ServerStatus } from '../../../../data/model/ServerStatus';
import type { StorageBackendMode } from '../../../../data/model/StorageBackendMode';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import type { WebdavConnectRequest } from '../../../../data/model/WebdavConnectRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { useCloudExports } from '../../../app/useCloudExports';
import { useCloudImports } from '../../../app/useCloudImports';
import type { SettingsDraft } from '../SettingsDraft';
import type { SettingsTarget } from '../SettingsTarget';
import type { WebdavTestOutcome } from '../WebdavTestOutcome';
import { BuildCacheCard } from './BuildCacheCard';
import { CloudProvidersPanel } from './CloudProvidersPanel';
import { LocalStoragePanel } from './LocalStoragePanel';
import { StorageActivationCard } from './StorageActivationCard';
import { StorageModeSelectorCard } from './StorageModeSelectorCard';

const DEFAULT_CLOUD: CloudConfig = {
  storage_backend: 'local',
  active_provider: 'google_drive',
  connected: false,
  client_secret_set: false,
  refresh_token_set: false,
  zip_password_set: false,
  roms_folder_name: 'Recompilerr/roms',
  builds_folder_name: 'Recompilerr/builds',
  exports_folder_name: 'Recompilerr/downloads',
};

export function StorageSettingsTab({
  settings,
  serverStatus,
  cloudStatus,
  cloudTestLoading,
  cloudTestResult,
  webdavOutcome,
  isPending,
  modeSwitchLoading,
  modeSwitchError,
  onSwitchMode,
  onDismissSwitchError,
  onSave,
  onAdjust,
  onStartOAuth,
  onExchangeOAuth,
  onTestConnection,
  onDisconnect,
  onConnectWebdav,
  onCancelWebdavTest,
  onDismissWebdavOutcome,
}: {
  settings: AppSettings;
  serverStatus: ServerStatus | null;
  cloudStatus: CloudStatusResponse | null;
  cloudTestLoading: boolean;
  cloudTestResult: CloudTestResponse | null;
  webdavOutcome: WebdavTestOutcome | null;
  isPending: (target: SettingsTarget) => boolean;
  modeSwitchLoading: boolean;
  modeSwitchError: string | null;
  /** With the provider, if it is not the active one. */
  onSwitchMode: (mode: StorageBackendMode, provider?: CloudProviderId) => void;
  onDismissSwitchError: () => void;
  onSave: (
    target: SettingsTarget,
    patch: UpdateSettingsRequest,
    toastKey: string,
  ) => Promise<boolean>;
  onAdjust: (draft: SettingsDraft, toastKey?: string) => void;
  onStartOAuth: (params: CloudOAuthStartRequest) => Promise<CloudOAuthStartResponse | null>;
  onExchangeOAuth: (params: CloudOAuthExchangeRequest) => Promise<boolean>;
  onTestConnection: () => void;
  onDisconnect: () => void;
  onConnectWebdav: (req: WebdavConnectRequest) => Promise<boolean>;
  onCancelWebdavTest: () => void;
  onDismissWebdavOutcome: () => void;
}) {
  const { t } = useI18n();
  const { isRunning: isImportRunning } = useCloudImports();
  const { isRunning: isExportRunning } = useCloudExports();
  const { search, hash } = useLocation();
  const cloud = settings.cloud ?? DEFAULT_CLOUD;
  const activeMode = cloud.storage_backend;
  // Null follows the active mode. A provider that returns with a code or broker handoff continues the cloud setup.
  const [chosenMode, setChosenMode] = useState<StorageBackendMode | null>(() => {
    const searchParams = new URLSearchParams(search);
    const hashParams = new URLSearchParams(hash.startsWith('#') ? hash.slice(1) : hash);
    return searchParams.has('code') ||
      searchParams.has('gdrive_handoff') ||
      hashParams.has('gdrive_handoff')
      ? 'cloud'
      : null;
  });
  const shownMode = chosenMode ?? activeMode;

  const providers = cloudStatus?.providers ?? [];
  const canUse = (id: CloudProviderId) => providers.some((prov) => prov.id === id && prov.enabled);
  // Null follows the active provider. Only Google Drive returns to this page to continue its setup.
  const [chosenProvider, setChosenProvider] = useState<CloudProviderId | null>(
    chosenMode === 'cloud' ? 'google_drive' : null,
  );
  const activeProvider = canUse(cloud.active_provider) ? cloud.active_provider : 'google_drive';
  const shownProvider = chosenProvider ?? activeProvider;

  const isConnected = (id: CloudProviderId) =>
    id === cloud.active_provider
      ? cloud.connected
      : Boolean(providers.find((prov) => prov.id === id)?.has_connection);
  const encryptsFiles = (id: CloudProviderId) => id !== 'webdav' || Boolean(cloud.webdav?.encrypt_files);
  const stepsOf = (id: CloudProviderId) => [
    { labelKey: 'main_settings_storage_step_connect', done: isConnected(id) },
    ...(encryptsFiles(id)
      ? [{ labelKey: 'main_settings_storage_step_password', done: cloud.zip_password_set }]
      : []),
  ];
  const cloudSteps = stepsOf(shownProvider);
  // With WebDAV on offer, encryption is only sure once a provider that uses it is connected
  const isCloudEncrypted =
    !canUse('webdav') || (cloud.connected && encryptsFiles(cloud.active_provider));

  const handleShowMode = (mode: StorageBackendMode) => {
    setChosenMode(mode === activeMode ? null : mode);
    onDismissSwitchError();
  };

  return (
    <>
      {isImportRunning || isExportRunning ? (
        <div
          className="info-banner info-banner--info"
          role="status"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_BUSY_BANNER}
        >
          <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
            {t('main_shell_cloud_tasks_blocked')}
          </span>
        </div>
      ) : null}
      <StorageModeSelectorCard
        activeMode={activeMode}
        shownMode={shownMode}
        cloudReady={stepsOf(activeProvider).every((step) => step.done)}
        cloudEncrypted={isCloudEncrypted}
        onShowMode={handleShowMode}
      />

      {shownMode !== activeMode ? (
        <StorageActivationCard
          mode={shownMode}
          steps={shownMode === 'cloud' ? cloudSteps : []}
          loading={modeSwitchLoading}
          error={modeSwitchError}
          onActivate={() =>
            shownMode === 'cloud' && shownProvider !== cloud.active_provider
              ? onSwitchMode(shownMode, shownProvider)
              : onSwitchMode(shownMode)
          }
        />
      ) : null}

      {shownMode === 'local' ? (
        <LocalStoragePanel
          settings={settings}
          storage={serverStatus?.storage}
          onAdjust={onAdjust}
        />
      ) : (
        <CloudProvidersPanel
          settings={settings}
          cloud={cloud}
          cloudStatus={cloudStatus}
          shownProvider={shownProvider}
          cloudTestLoading={cloudTestLoading}
          cloudTestResult={cloudTestResult}
          webdavOutcome={webdavOutcome}
          isPending={isPending}
          onShowProvider={setChosenProvider}
          onSave={onSave}
          onAdjust={onAdjust}
          onStartOAuth={onStartOAuth}
          onExchangeOAuth={onExchangeOAuth}
          onTestConnection={onTestConnection}
          onDisconnect={onDisconnect}
          onConnectWebdav={onConnectWebdav}
          onCancelWebdavTest={onCancelWebdavTest}
          onDismissWebdavOutcome={onDismissWebdavOutcome}
        />
      )}

      {settings.build_cache_mode ? (
        <BuildCacheCard
          mode={settings.build_cache_mode}
          cacheBytes={serverStatus?.storage.build_cache_bytes}
          isSaving={isPending('build-cache-mode')}
          onChangeMode={(mode) =>
            onSave(
              'build-cache-mode',
              { build_cache_mode: mode },
              `main_settings_build_cache_toast_${mode}`,
            )
          }
        />
      ) : null}
    </>
  );
}
