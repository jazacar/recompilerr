import type { AppSettings } from '../../../../data/model/AppSettings';
import type { StorageStatus } from '../../../../data/model/StorageStatus';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { StorageRetentionSetting } from './StorageRetentionSetting';

export function LocalStoragePanel({
  settings,
  storage,
  onSavePatch,
}: {
  settings: AppSettings;
  storage: StorageStatus | undefined;
  onSavePatch: (patch: UpdateSettingsRequest, toastKey?: string) => void;
}) {
  const { t } = useI18n();
  const totalBytes = Math.max(1, storage?.total_bytes ?? 1);
  const romsBytes = storage?.roms_bytes ?? 0;
  const buildsBytes = storage?.builds_bytes ?? 0;
  const cacheBytes = storage?.cache_bytes ?? 0;
  const usedBytes = romsBytes + buildsBytes + cacheBytes;
  const freeBytes = storage?.free_bytes ?? Math.max(0, totalBytes - usedBytes);
  const pct = (bytes: number) => `${Math.min(100, (bytes / totalBytes) * 100).toFixed(1)}%`;

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '16px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_LOCAL_PANEL}
    >
      <div className="od-row" style={{ justifyContent: 'space-between' }}>
        <h2 className="t-h2">{t('main_settings_storage_disk_title')}</h2>
        <span className="t-mono">
          {`${FormatHelper.formatGb(usedBytes)} / ${FormatHelper.formatGb(totalBytes)}`}
        </span>
      </div>

      <div
        className="storage-bar"
        role="img"
        aria-label={t('main_settings_storage_disk_aria', {
          used: FormatHelper.formatGb(usedBytes),
          total: FormatHelper.formatGb(totalBytes),
        })}
      >
        <div className="storage-seg--roms" style={{ width: pct(romsBytes) }} />
        <div className="storage-seg--builds" style={{ width: pct(buildsBytes) }} />
        <div className="storage-seg--cache" style={{ width: pct(cacheBytes) }} />
      </div>

      <div className="storage-legend">
        <span>
          <span className="legend-dot" style={{ background: 'var(--brand-primary)' }} />
          {`${t('main_settings_storage_disk_roms')} `}
          <strong className="t-mono">{FormatHelper.formatGb(romsBytes)}</strong>
        </span>
        <span>
          <span className="legend-dot" style={{ background: 'var(--status-ready)' }} />
          {`${t('main_settings_storage_disk_builds')} `}
          <strong className="t-mono">{FormatHelper.formatGb(buildsBytes)}</strong>
        </span>
        <span>
          <span className="legend-dot" style={{ background: 'var(--status-update)' }} />
          {`${t('main_settings_storage_disk_cache')} `}
          <strong className="t-mono">{FormatHelper.formatGb(cacheBytes)}</strong>
        </span>
        <span>
          <span className="legend-dot" style={{ background: 'var(--border-strong)' }} />
          {`${t('main_settings_storage_disk_free')} `}
          <strong className="t-mono">{FormatHelper.formatGb(freeBytes)}</strong>
        </span>
      </div>

      {storage ? (
        <div
          className="storage-paths"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_PATHS}
        >
          <div className="storage-path-row">
            <span className="storage-path-row__label">{t('main_settings_storage_paths_data')}</span>
            <span className="storage-path-row__val" title={storage.data_dir}>
              {storage.data_dir}
            </span>
          </div>
          <div className="storage-path-row">
            <span className="storage-path-row__label">{t('main_settings_storage_paths_roms')}</span>
            <span className="storage-path-row__val" title={storage.roms_dir}>
              {storage.roms_dir}
            </span>
          </div>
          <div className="storage-path-row">
            <span className="storage-path-row__label">
              {t('main_settings_storage_paths_builds')}
            </span>
            <span className="storage-path-row__val" title={storage.builds_dir}>
              {storage.builds_dir}
            </span>
          </div>
          <div className="storage-path-row">
            <span className="storage-path-row__label">{t('main_settings_storage_paths_work')}</span>
            <span className="storage-path-row__val" title={storage.work_dir}>
              {storage.work_dir}
            </span>
          </div>
        </div>
      ) : null}

      <StorageRetentionSetting retention={settings.retention} onSavePatch={onSavePatch} />
    </section>
  );
}
