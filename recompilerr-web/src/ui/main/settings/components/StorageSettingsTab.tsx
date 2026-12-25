import { useState } from 'react';
import { useLocation } from 'react-router-dom';
import type { AppSettings } from '../../../../data/model/AppSettings';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { CloudStatusResponse } from '../../../../data/model/CloudStatusResponse';
import type { CloudTestResponse } from '../../../../data/model/CloudTestResponse';
import type { ServerStatus } from '../../../../data/model/ServerStatus';
import type { StorageBackendMode } from '../../../../data/model/StorageBackendMode';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import type { SettingsDraft } from '../SettingsDraft';
import type { SettingsTarget } from '../SettingsTarget';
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
  onStartOAuth: (params: {
    client_id?: string;
    client_secret?: string;
    redirect_uri?: string;
  }) => Promise<string | null>;
  onExchangeOAuth: (code: string, redirectUri: string) => Promise<boolean>;
  onTestConnection: () => void;
  onDisconnect: () => void;
}) {
  const { search } = useLocation();
  const cloud = settings.cloud ?? DEFAULT_CLOUD;
  const activeMode = cloud.storage_backend;
  // Null follows the active mode. A provider that returns with a code continues the cloud setup.
  const [chosenMode, setChosenMode] = useState<StorageBackendMode | null>(() =>
    new URLSearchParams(search).has('code') ? 'cloud' : null,
  );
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
    </>
  );
}
