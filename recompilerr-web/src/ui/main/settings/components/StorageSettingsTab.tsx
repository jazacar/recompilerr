import { useState } from 'react';
import { useLocation } from 'react-router-dom';
import type { AppSettings } from '../../../../data/model/AppSettings';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { CloudOAuthExchangeRequest } from '../../../../data/model/CloudOAuthExchangeRequest';
import type { CloudOAuthStartRequest } from '../../../../data/model/CloudOAuthStartRequest';
import type { CloudOAuthStartResponse } from '../../../../data/model/CloudOAuthStartResponse';
import type { CloudStatusResponse } from '../../../../data/model/CloudStatusResponse';
import type { CloudTestResponse } from '../../../../data/model/CloudTestResponse';
import type { ServerStatus } from '../../../../data/model/ServerStatus';
import type { StorageBackendMode } from '../../../../data/model/StorageBackendMode';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import type { SettingsDraft } from '../SettingsDraft';
import type { SettingsTarget } from '../SettingsTarget';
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
}: {
  settings: AppSettings;
  serverStatus: ServerStatus | null;
  cloudStatus: CloudStatusResponse | null;
  cloudTestLoading: boolean;
  cloudTestResult: CloudTestResponse | null;
  isPending: (target: SettingsTarget) => boolean;
  modeSwitchLoading: boolean;
  modeSwitchError: string | null;
  onSwitchMode: (mode: StorageBackendMode) => void;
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
}) {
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

  const cloudSteps = [
    { labelKey: 'main_settings_storage_step_connect', done: cloud.connected },
    { labelKey: 'main_settings_storage_step_password', done: cloud.zip_password_set },
  ];

  const handleShowMode = (mode: StorageBackendMode) => {
    setChosenMode(mode === activeMode ? null : mode);
    onDismissSwitchError();
  };

  return (
    <>
      <StorageModeSelectorCard
        activeMode={activeMode}
        shownMode={shownMode}
        cloudReady={cloudSteps.every((step) => step.done)}
        onShowMode={handleShowMode}
      />

      {shownMode !== activeMode ? (
        <StorageActivationCard
          mode={shownMode}
          steps={shownMode === 'cloud' ? cloudSteps : []}
          loading={modeSwitchLoading}
          error={modeSwitchError}
          onActivate={() => onSwitchMode(shownMode)}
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
          cloudTestLoading={cloudTestLoading}
          cloudTestResult={cloudTestResult}
          isPending={isPending}
          onSave={onSave}
          onAdjust={onAdjust}
          onStartOAuth={onStartOAuth}
          onExchangeOAuth={onExchangeOAuth}
          onTestConnection={onTestConnection}
          onDisconnect={onDisconnect}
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
