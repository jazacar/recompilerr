import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';

export function SetupStepOpenCodeForm({
  opencodeToken,
  isSubmitting,
  onTokenChange,
  onBack,
  onSkip,
  onFinish,
}: {
  opencodeToken: string;
  isSubmitting: boolean;
  onTokenChange: (value: string) => void;
  onBack: () => void;
  onSkip: () => void;
  onFinish: () => void;
}) {
  const { t } = useI18n();

  return (
    <div className="od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
      <div className="panel-card panel-card--compact" style={{ background: 'var(--bg-elevated)' }}>
        <div className="od-row" style={{ '--od-gap': '12px' } as React.CSSProperties}>
          <div className="empty-state__icon" style={{ width: '42px', height: '42px' }}>
            <AppIcon name="opencode" size="22px" />
          </div>
          <div className="od-field od-fill">
            <span className="t-title">{t('auth_setup_opencode_card_title')}</span>
            <span className="t-caption">{t('auth_setup_opencode_card_desc')}</span>
          </div>
        </div>
      </div>

      <div className="form-field">
        <label className="form-label" htmlFor="setup-token">
          {t('auth_setup_opencode_token_label')}
        </label>
        <span id="setup-token-hint" className="form-hint">
          {t('auth_setup_opencode_token_hint')}
        </span>
        <input
          className="form-input t-mono"
          id="setup-token"
          type="password"
          aria-describedby="setup-token-hint"
          aria-invalid="false"
          placeholder={t('auth_setup_opencode_token_placeholder')}
          data-testid={RecompilerrTestTags.AUTH_SETUP_OPENCODE_INPUT}
          value={opencodeToken}
          onChange={(e) => onTokenChange(e.target.value)}
        />
      </div>

      <div
        className="od-row"
        style={{ justifyContent: 'space-between', flexWrap: 'wrap', marginTop: '4px' }}
      >
        <AppButton
          variant="ghost"
          icon="arrowLeft"
          iconSize="15px"
          disabled={isSubmitting}
          data-testid={RecompilerrTestTags.AUTH_SETUP_BTN_BACK}
          onClick={onBack}
        >
          <span>{t('auth_setup_btn_back')}</span>
        </AppButton>
        <div className="od-cluster">
          <AppButton
            variant="secondary"
            disabled={isSubmitting}
            data-testid={RecompilerrTestTags.AUTH_SETUP_BTN_SKIP}
            onClick={onSkip}
          >
            <span>{t('auth_setup_btn_later')}</span>
          </AppButton>
          <AppButton
            variant="primary"
            icon="sparkles"
            loading={isSubmitting}
            data-testid={RecompilerrTestTags.AUTH_SETUP_BTN_FINISH}
            onClick={onFinish}
          >
            <span>{t('auth_setup_btn_finish')}</span>
          </AppButton>
        </div>
      </div>
    </div>
  );
}
