import type { AppSettings } from '../../../../data/model/AppSettings';
import type { QuietRule } from '../../../../data/model/QuietRule';
import type { ServerStatus } from '../../../../data/model/ServerStatus';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';
import { BlackoutScheduleEditor } from './BlackoutScheduleEditor';

export function PerformanceSettingsTab({
  settings,
  serverStatus,
  onSavePatch,
  onQuietRulesChange,
}: {
  settings: AppSettings;
  serverStatus: ServerStatus | null;
  onSavePatch: (patch: UpdateSettingsRequest, toastKey?: string) => void;
  onQuietRulesChange: (rules: QuietRule[]) => void;
}) {
  const { t } = useI18n();
  const cpuTotal = Math.max(1, serverStatus?.cpu_total ?? Math.max(settings.cpu_assigned, 8));
  const presetCandidates = [2, 4, 6, 8, 12, 16].filter((n) => n <= cpuTotal);
  const presets = presetCandidates.length > 0 ? presetCandidates : [cpuTotal];

  const storage = serverStatus?.storage;
  const totalBytes = Math.max(1, storage?.total_bytes ?? 1);
  const romsBytes = storage?.roms_bytes ?? 0;
  const buildsBytes = storage?.builds_bytes ?? 0;
  const cacheBytes = storage?.cache_bytes ?? 0;
  const usedBytes = romsBytes + buildsBytes + cacheBytes;
  const freeBytes = storage?.free_bytes ?? Math.max(0, totalBytes - usedBytes);
  const pct = (bytes: number) => `${Math.min(100, (bytes / totalBytes) * 100).toFixed(1)}%`;

  return (
    <>
      <section className="panel-card od-stack" style={{ '--od-gap': '18px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
          <div className="od-field">
            <h2 className="t-h2">{t('main_settings_perf_cpu_title')}</h2>
            <span className="t-caption">
              {t('main_settings_perf_cpu_desc', {
                assigned: settings.cpu_assigned,
                total: cpuTotal,
              })}
            </span>
          </div>
          <span className="status-badge" data-tone="working">
            <AppIcon name="cpu" size="13px" />
            <span className="t-mono od-nowrap">
              {t('main_settings_perf_concurrency', { count: settings.concurrency })}
            </span>
          </span>
        </div>

        <input
          type="range"
          min={1}
          max={cpuTotal}
          step={1}
          value={settings.cpu_assigned}
          aria-label={t('main_settings_perf_cpu_slider_aria')}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_CPU_SLIDER}
          style={{ width: '100%', accentColor: 'var(--brand-primary)' }}
          onChange={(e) =>
            onSavePatch({ cpu_assigned: Number(e.target.value) })
          }
        />

        <div className="od-cluster">
          {presets.map((cores) => (
            <button
              key={cores}
              type="button"
              className="filter-chip"
              aria-pressed={settings.cpu_assigned === cores}
              onClick={() => onSavePatch({ cpu_assigned: cores })}
            >
              <span className="t-mono od-nowrap">{`${cores} ${t('common_cores_label')}`}</span>
            </button>
          ))}
        </div>

        <div className="setting-row">
          <div className="od-field">
            <span className="t-title">{t('main_settings_perf_freq_title')}</span>
            <span className="t-caption">{t('main_settings_perf_freq_desc')}</span>
          </div>
          <select
            className="form-select"
            style={{ width: 'auto' }}
            value={settings.check_frequency}
            aria-label={t('main_settings_perf_freq_title')}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_CHECK_FREQUENCY}
            onChange={(e) =>
              onSavePatch({ check_frequency: e.target.value }, 'main_settings_perf_toast_saved')
            }
          >
            <option value="daily">{t('main_settings_perf_freq_daily')}</option>
            <option value="3days">{t('main_settings_perf_freq_3days')}</option>
            <option value="weekly">{t('main_settings_perf_freq_weekly')}</option>
            <option value="biweekly">{t('main_settings_perf_freq_biweekly')}</option>
            <option value="manual">{t('main_settings_perf_freq_manual')}</option>
          </select>
        </div>

        <div className="setting-row">
          <div className="od-field od-fill">
            <span className="t-title">{t('main_settings_perf_auto_title')}</span>
            <span className="t-caption">{t('main_settings_perf_auto_desc')}</span>
          </div>
          <label className="rec-switch">
            <input
              type="checkbox"
              checked={settings.auto_recompile}
              aria-label={t('main_settings_perf_auto_aria')}
              onChange={(e) => onSavePatch({ auto_recompile: e.target.checked })}
            />
          </label>
        </div>
      </section>

      <BlackoutScheduleEditor
        quietEnabled={settings.quiet_enabled}
        quietActive={Boolean(serverStatus?.quiet_active ?? settings.quiet_enabled)}
        rules={settings.quiet_rules ?? []}
        onToggleEnabled={(enabled) => onSavePatch({ quiet_enabled: enabled })}
        onRulesChange={onQuietRulesChange}
      />

      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between' }}>
          <h2 className="t-h2">{t('main_settings_perf_storage_title')}</h2>
          <span className="t-mono">
            {`${FormatHelper.formatGb(usedBytes)} / ${FormatHelper.formatGb(totalBytes)}`}
          </span>
        </div>

        <div
          className="storage-bar"
          role="img"
          aria-label={t('main_settings_perf_storage_aria', {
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
            {`${t('main_settings_perf_storage_roms')} `}
            <strong className="t-mono">{FormatHelper.formatGb(romsBytes)}</strong>
          </span>
          <span>
            <span className="legend-dot" style={{ background: 'var(--status-ready)' }} />
            {`${t('main_settings_perf_storage_builds')} `}
            <strong className="t-mono">{FormatHelper.formatGb(buildsBytes)}</strong>
          </span>
          <span>
            <span className="legend-dot" style={{ background: 'var(--status-update)' }} />
            {`${t('main_settings_perf_storage_cache')} `}
            <strong className="t-mono">{FormatHelper.formatGb(cacheBytes)}</strong>
          </span>
          <span>
            <span className="legend-dot" style={{ background: 'var(--border-strong)' }} />
            {`${t('main_settings_perf_storage_free')} `}
            <strong className="t-mono">{FormatHelper.formatGb(freeBytes)}</strong>
          </span>
        </div>

        {storage ? (
          <div
            className="storage-paths"
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_PATHS}
          >
            <div className="storage-path-row">
              <span className="storage-path-row__label">{t('main_settings_perf_paths_data')}</span>
              <span className="storage-path-row__val" title={storage.data_dir}>
                {storage.data_dir}
              </span>
            </div>
            <div className="storage-path-row">
              <span className="storage-path-row__label">{t('main_settings_perf_paths_roms')}</span>
              <span className="storage-path-row__val" title={storage.roms_dir}>
                {storage.roms_dir}
              </span>
            </div>
            <div className="storage-path-row">
              <span className="storage-path-row__label">
                {t('main_settings_perf_paths_builds')}
              </span>
              <span className="storage-path-row__val" title={storage.builds_dir}>
                {storage.builds_dir}
              </span>
            </div>
            <div className="storage-path-row">
              <span className="storage-path-row__label">{t('main_settings_perf_paths_work')}</span>
              <span className="storage-path-row__val" title={storage.work_dir}>
                {storage.work_dir}
              </span>
            </div>
          </div>
        ) : null}

        <div className="setting-row">
          <div className="od-field">
            <span className="t-title">{t('main_settings_perf_retention_title')}</span>
            <span className="t-caption">{t('main_settings_perf_retention_desc')}</span>
          </div>
          <select
            className="form-select"
            style={{ width: 'auto' }}
            value={settings.retention}
            aria-label={t('main_settings_perf_retention_title')}
            onChange={(e) =>
              onSavePatch({ retention: e.target.value }, 'main_settings_perf_toast_saved')
            }
          >
            <option value="last1">{t('main_settings_perf_retention_last1')}</option>
            <option value="last2">{t('main_settings_perf_retention_last2')}</option>
            <option value="last3">{t('main_settings_perf_retention_last3')}</option>
          </select>
        </div>
      </section>
    </>
  );
}
