import type { AiConfigMode } from '../../../../data/model/AiConfigMode';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

export function AiConfigModeCard({
  mode,
  buildsIsolated,
  isSaving,
  onSelectMode,
}: {
  mode: AiConfigMode;
  buildsIsolated?: boolean;
  isSaving: boolean;
  onSelectMode: (mode: AiConfigMode) => void;
}) {
  const { t } = useI18n();

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '14px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_MODE_CARD}
    >
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '8px' }}>
        <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <AppIcon name="users" size="20px" />
          <div className="od-field">
            <h2 className="t-h2">{t('main_settings_ai_mode_title')}</h2>
            <p className="t-caption">{t('main_settings_ai_mode_desc')}</p>
          </div>
        </div>
        <span className="status-badge" data-tone={mode === 'per_user' ? 'update' : 'ready'}>
          {mode === 'per_user'
            ? t('main_settings_ai_mode_badge_per_user')
            : t('main_settings_ai_mode_badge_global')}
        </span>
      </div>

      <div className="ai-transport-grid" role="radiogroup" aria-label={t('main_settings_ai_mode_title')}>
        <button
          type="button"
          role="radio"
          aria-checked={mode === 'global'}
          disabled={isSaving}
          className={`ai-transport-card ${mode === 'global' ? 'ai-transport-card--active' : ''}`}
          data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_MODE_PREFIX}global`}
          onClick={() => onSelectMode('global')}
        >
          <span className="t-title">{t('main_settings_ai_mode_global_title')}</span>
          <span className="t-caption">{t('main_settings_ai_mode_global_desc')}</span>
        </button>

        <button
          type="button"
          role="radio"
          aria-checked={mode === 'per_user'}
          disabled={isSaving}
          className={`ai-transport-card ${mode === 'per_user' ? 'ai-transport-card--active' : ''}`}
          data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_MODE_PREFIX}per_user`}
          onClick={() => onSelectMode('per_user')}
        >
          <span className="t-title">{t('main_settings_ai_mode_per_user_title')}</span>
          <span className="t-caption">{t('main_settings_ai_mode_per_user_desc')}</span>
        </button>
      </div>

      {mode === 'per_user' ? (
        <div className="info-banner info-banner--warning" role="status">
          <div className="od-row" style={{ '--od-gap': '10px', alignItems: 'flex-start' } as React.CSSProperties}>
            <AppIcon name="alertTriangle" size="18px" />
            <span className="t-caption">
              {buildsIsolated
                ? t('main_settings_ai_mode_per_user_security_isolated')
                : t('main_settings_ai_mode_per_user_security_unisolated')}
            </span>
          </div>
        </div>
      ) : null}
    </section>
  );
}
