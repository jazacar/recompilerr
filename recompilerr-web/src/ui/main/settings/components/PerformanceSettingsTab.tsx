import type { AppSettings } from '../../../../data/model/AppSettings';
import type { QuietRule } from '../../../../data/model/QuietRule';
import type { ServerStatus } from '../../../../data/model/ServerStatus';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import { useI18n } from '../../../../i18n/useI18n';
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
    </>
  );
}
