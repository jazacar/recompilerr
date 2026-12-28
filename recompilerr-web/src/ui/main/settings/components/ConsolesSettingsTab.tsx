import { useRef, useState } from 'react';
import type { ChangeEvent } from 'react';
import type { AppSettings } from '../../../../data/model/AppSettings';
import type { ConsoleInfo } from '../../../../data/model/ConsoleInfo';
import type { TargetOsConfig } from '../../../../data/model/TargetOsConfig';
import { useI18n } from '../../../../i18n/useI18n';
import { ConsoleVisualMap } from '../../../../util/ConsoleVisualMap';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { ConsoleFirmwareField } from './ConsoleFirmwareField';

export function ConsolesSettingsTab({
  settings,
  consoles,
  savedTargetOs,
  isUploadingKeys,
  firmwareUploads,
  isDeletingFirmware,
  onToggleTargetOs,
  onUploadConsoleKeys,
  onUploadConsoleFirmware,
  onDeleteConsoleFirmware,
}: {
  settings: AppSettings;
  consoles: ConsoleInfo[];
  savedTargetOs: TargetOsConfig;
  isUploadingKeys: (consoleId: string) => boolean;
  firmwareUploads: Record<string, number>;
  isDeletingFirmware: (consoleId: string) => boolean;
  onToggleTargetOs: (os: 'windows' | 'linux' | 'steamdeck', enabled: boolean) => void;
  onUploadConsoleKeys: (consoleId: string, file: File) => void;
  onUploadConsoleFirmware: (consoleId: string, file: File) => void;
  onDeleteConsoleFirmware: (consoleId: string) => void;
}) {
  const { t } = useI18n();
  const fileInputsRef = useRef<Record<string, HTMLInputElement | null>>({});

  const winEnabled = Boolean(settings.target_os.windows);
  const linuxEnabled = Boolean(settings.target_os.linux);
  const steamdeckEnabled = Boolean(settings.target_os.steamdeck);
  const activeCount = Number(winEnabled) + Number(linuxEnabled) + Number(steamdeckEnabled);

  // Only while the save has gone through and the platform stays enabled
  const [turnedOn, setTurnedOn] = useState<('windows' | 'linux' | 'steamdeck')[]>([]);
  const newlyEnabled = turnedOn.filter((os) => settings.target_os[os] && savedTargetOs[os]);

  const handleToggle = (os: 'windows' | 'linux' | 'steamdeck', enabled: boolean) => {
    setTurnedOn((prev) => [...prev.filter((other) => other !== os), ...(enabled ? [os] : [])]);
    onToggleTargetOs(os, enabled);
  };

  const handleKeysFileChange = (consoleId: string, ev: ChangeEvent<HTMLInputElement>) => {
    const file = ev.target.files?.[0];
    if (file) {
      onUploadConsoleKeys(consoleId, file);
    }
    ev.target.value = '';
  };

  return (
    <>
      <section className="panel-card od-stack" style={{ '--od-gap': '14px' } as React.CSSProperties}>
        <div className="od-field">
          <h2 className="t-h2">{t('main_settings_consoles_os_title')}</h2>
          <span className="t-caption">{t('main_settings_consoles_os_min_one')}</span>
        </div>

        {newlyEnabled.length > 0 ? (
          <div
            className="info-banner"
            role="status"
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_OS_ENABLED_NOTICE}
          >
            <span>
              {t('main_settings_consoles_os_enabled_notice', {
                platforms: newlyEnabled.map((os) => t(`common_os_${os}`)).join(', '),
              })}
            </span>
          </div>
        ) : null}

        <div className="setting-row">
          <div className="od-row" style={{ '--od-gap': '12px' } as React.CSSProperties}>
            <AppIcon name="windows" size="20px" />
            <div className="od-field">
              <span className="t-title">{t('main_settings_consoles_os_win_title')}</span>
              <span className="t-caption">{t('main_settings_consoles_os_win_desc')}</span>
            </div>
          </div>
          <label className="rec-switch">
            <input
              type="checkbox"
              checked={winEnabled}
              disabled={winEnabled && activeCount <= 1}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_OS_WINDOWS}
              aria-label={t('common_os_windows')}
              onChange={(e) => handleToggle('windows', e.target.checked)}
            />
          </label>
        </div>

        <div className="setting-row">
          <div className="od-row" style={{ '--od-gap': '12px' } as React.CSSProperties}>
            <AppIcon name="linux" size="20px" />
            <div className="od-field">
              <span className="t-title">{t('main_settings_consoles_os_linux_title')}</span>
              <span className="t-caption">{t('main_settings_consoles_os_linux_desc')}</span>
            </div>
          </div>
          <label className="rec-switch">
            <input
              type="checkbox"
              checked={linuxEnabled}
              disabled={linuxEnabled && activeCount <= 1}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_OS_LINUX}
              aria-label={t('common_os_linux')}
              onChange={(e) => handleToggle('linux', e.target.checked)}
            />
          </label>
        </div>

        <div className="setting-row">
          <div className="od-row" style={{ '--od-gap': '12px' } as React.CSSProperties}>
            <AppIcon name="steamdeck" size="20px" />
            <div className="od-field">
              <span className="t-title">{t('main_settings_consoles_os_steamdeck_title')}</span>
              <span className="t-caption">{t('main_settings_consoles_os_steamdeck_desc')}</span>
            </div>
          </div>
          <label className="rec-switch">
            <input
              type="checkbox"
              checked={steamdeckEnabled}
              disabled={steamdeckEnabled && activeCount <= 1}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_OS_STEAMDECK}
              aria-label={t('common_os_steamdeck')}
              onChange={(e) => handleToggle('steamdeck', e.target.checked)}
            />
          </label>
        </div>

        <div className="setting-row">
          <div className="od-row" style={{ '--od-gap': '12px' } as React.CSSProperties}>
            <AppIcon name="macos" size="20px" />
            <div className="od-field">
              <span className="t-title">{t('main_settings_consoles_os_macos_title')}</span>
              <span className="t-caption">{t('main_settings_consoles_os_macos_desc')}</span>
            </div>
          </div>
          <span className="status-badge" data-tone="idle">
            {t('common_coming_soon')}
          </span>
        </div>
      </section>

      <section className="panel-card od-stack" style={{ '--od-gap': '14px' } as React.CSSProperties}>
        <h2 className="t-h2">{t('main_settings_consoles_list_title')}</h2>
        {consoles.map((consoleItem) => {
          const visual = ConsoleVisualMap[consoleItem.id] ?? ConsoleVisualMap.switch;
          const isConfigured = consoleItem.aux_status === 'configured';
          return (
            <div
              key={consoleItem.id}
              className="panel-card panel-card--compact"
              style={{ background: 'var(--bg-elevated)' }}
            >
              <div
                className="od-row"
                style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '12px' }}
              >
                <div className="od-row" style={{ '--od-gap': '12px' } as React.CSSProperties}>
                  <span style={{ color: visual.accentText }}>
                    <AppIcon name={visual.icon} size="22px" />
                  </span>
                  <div className="od-field">
                    <span className="t-title">{consoleItem.name}</span>
                    <span
                      className="t-mono"
                      style={{ fontSize: '0.75rem', color: 'var(--text-secondary)' }}
                    >
                      {consoleItem.aux_file_summary}
                    </span>
                  </div>
                </div>

                <div className="od-cluster">
                  {consoleItem.future ? (
                    <span className="status-badge" data-tone="idle">
                      {t('common_coming_soon')}
                    </span>
                  ) : (
                    <>
                      <span
                        className="status-badge"
                        data-tone={isConfigured ? 'ready' : 'update'}
                      >
                        <AppIcon name="key" size="13px" />
                        <span>
                          {isConfigured
                            ? t('main_settings_consoles_configured')
                            : t('main_settings_consoles_pending')}
                        </span>
                      </span>
                      <input
                        ref={(node) => {
                          fileInputsRef.current[consoleItem.id] = node;
                        }}
                        type="file"
                        accept=".keys,.txt"
                        className="visually-hidden"
                        onChange={(ev) => handleKeysFileChange(consoleItem.id, ev)}
                      />
                      <AppButton
                        variant="secondary"
                        size="sm"
                        icon="upload"
                        iconSize="14px"
                        loading={isUploadingKeys(consoleItem.id)}
                        onClick={() => fileInputsRef.current[consoleItem.id]?.click()}
                      >
                        <span>{t('main_settings_consoles_update_keys')}</span>
                      </AppButton>
                    </>
                  )}
                </div>
              </div>
              {consoleItem.enabled && consoleItem.firmware_status ? (
                <ConsoleFirmwareField
                  consoleInfo={consoleItem}
                  uploadPercent={firmwareUploads[consoleItem.id]}
                  isDeleting={isDeletingFirmware(consoleItem.id)}
                  onUpload={(file) => onUploadConsoleFirmware(consoleItem.id, file)}
                  onDelete={() => onDeleteConsoleFirmware(consoleItem.id)}
                />
              ) : null}
            </div>
          );
        })}
      </section>
    </>
  );
}
