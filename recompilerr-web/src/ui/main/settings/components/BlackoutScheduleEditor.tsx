import type { QuietRule } from '../../../../data/model/QuietRule';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';

const WEEK_DAYS = ['L', 'M', 'X', 'J', 'V', 'S', 'D'];

export function BlackoutScheduleEditor({
  quietEnabled,
  quietActive,
  rules,
  onToggleEnabled,
  onRulesChange,
}: {
  quietEnabled: boolean;
  quietActive: boolean;
  rules: QuietRule[];
  onToggleEnabled: (enabled: boolean) => void;
  onRulesChange: (nextRules: QuietRule[]) => void;
}) {
  const { t } = useI18n();

  const handleTimeChange = (ruleId: string, field: 'start' | 'end', value: string) => {
    onRulesChange(
      rules.map((r) => (r.id === ruleId ? { ...r, [field]: value } : r)),
    );
  };

  const handleToggleDay = (ruleId: string, day: string) => {
    onRulesChange(
      rules.map((r) => {
        if (r.id !== ruleId) return r;
        const exists = r.days.includes(day);
        return {
          ...r,
          days: exists ? r.days.filter((d) => d !== day) : [...r.days, day],
        };
      }),
    );
  };

  const handleRemoveRule = (ruleId: string) => {
    onRulesChange(rules.filter((r) => r.id !== ruleId));
  };

  const handleAddRule = () => {
    const next: QuietRule = {
      id: `rule-${Date.now()}`,
      start: '14:00',
      end: '18:00',
      days: ['S', 'D'],
    };
    onRulesChange([...rules, next]);
  };

  return (
    <section className="panel-card blackout-editor">
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <div className="od-field">
          <h2 className="t-h2">{t('main_settings_perf_quiet_title')}</h2>
          <span className="t-caption">{t('main_settings_perf_quiet_desc')}</span>
        </div>
        <div className="od-cluster">
          <span className="status-badge" data-tone={quietActive ? 'update' : 'ready'}>
            <AppIcon name={quietActive ? 'moon' : 'checkCircle'} size="13px" />
            <span>
              {quietActive
                ? t('main_settings_perf_quiet_active')
                : t('main_settings_perf_quiet_allowed')}
            </span>
          </span>
          <label className="rec-switch">
            <input
              type="checkbox"
              checked={quietEnabled}
              aria-label={t('main_settings_perf_quiet_toggle_aria')}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_QUIET_TOGGLE}
              onChange={(e) => onToggleEnabled(e.target.checked)}
            />
          </label>
        </div>
      </div>

      <div className="blackout-timeline">
        <div className="blackout-timeline__bar" aria-hidden="true">
          {quietEnabled
            ? rules.map((r) => {
                const startP = FormatHelper.toDayPercent(r.start);
                const endP = FormatHelper.toDayPercent(r.end);
                const widthP = Math.max(2, endP - startP);
                return (
                  <div
                    key={r.id}
                    className="blackout-timeline__block"
                    style={{ left: `${startP}%`, width: `${widthP}%` }}
                  />
                );
              })
            : null}
        </div>
        <div className="blackout-timeline__ticks">
          <span>00:00</span>
          <span>06:00</span>
          <span>12:00</span>
          <span>18:00</span>
          <span>24:00</span>
        </div>
      </div>

      <div
        className="od-stack"
        style={{ '--od-gap': '10px', opacity: quietEnabled ? 1 : 0.55 } as React.CSSProperties}
      >
        {rules.map((rule) => (
          <div key={rule.id} className="blackout-rule">
            <div className="od-row" style={{ '--od-gap': '8px' } as React.CSSProperties}>
              <input
                type="time"
                className="form-input t-mono"
                style={{ width: 'auto', minHeight: '36px' }}
                value={rule.start}
                disabled={!quietEnabled}
                aria-label={t('main_settings_perf_quiet_start_aria')}
                onChange={(e) => handleTimeChange(rule.id, 'start', e.target.value)}
              />
              <span className="t-mono">—</span>
              <input
                type="time"
                className="form-input t-mono"
                style={{ width: 'auto', minHeight: '36px' }}
                value={rule.end}
                disabled={!quietEnabled}
                aria-label={t('main_settings_perf_quiet_end_aria')}
                onChange={(e) => handleTimeChange(rule.id, 'end', e.target.value)}
              />
            </div>

            <div
              className="blackout-days"
              role="group"
              aria-label={t('main_settings_perf_quiet_days_aria')}
            >
              {WEEK_DAYS.map((day) => (
                <button
                  key={day}
                  type="button"
                  className="day-chip"
                  aria-pressed={rule.days.includes(day)}
                  disabled={!quietEnabled}
                  onClick={() => handleToggleDay(rule.id, day)}
                >
                  {t(`common_day_${day}`)}
                </button>
              ))}
            </div>

            <AppButton
              variant="ghost"
              size="sm"
              icon="trash"
              iconSize="14px"
              aria-label={t('main_settings_perf_quiet_remove_aria')}
              disabled={!quietEnabled || rules.length <= 1}
              onClick={() => handleRemoveRule(rule.id)}
            />
          </div>
        ))}

        <div>
          <AppButton
            variant="secondary"
            size="sm"
            icon="plus"
            iconSize="14px"
            disabled={!quietEnabled}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_QUIET_ADD_BTN}
            onClick={handleAddRule}
          >
            <span>{t('main_settings_perf_quiet_add')}</span>
          </AppButton>
        </div>
      </div>
    </section>
  );
}
