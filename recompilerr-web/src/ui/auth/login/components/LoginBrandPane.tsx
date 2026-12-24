import { useI18n } from '../../../../i18n/useI18n';
import { AppIcon } from '../../../components/AppIcon';
import { BrandLogo } from '../../../components/BrandLogo';

export function LoginBrandPane({ version }: { version: string }) {
  const { t } = useI18n();

  return (
    <aside className="auth-brand-pane" aria-label={t('common_app_name')}>
      <div className="od-stack" style={{ '--od-gap': '20px' } as React.CSSProperties}>
        <div>
          <BrandLogo height={40} />
        </div>
        <div
          className="od-stack"
          style={{ '--od-gap': '12px', marginTop: '24px' } as React.CSSProperties}
        >
          <h1 className="t-display">{t('common_tagline')}</h1>
          <p className="t-body" style={{ color: 'var(--text-secondary)', maxWidth: '48ch' }}>
            {t('auth_login_brand_desc')}
          </p>
        </div>
        <div className="auth-feature-grid">
          <div className="auth-feature-card">
            <span style={{ color: 'var(--console-switch-text)' }}>
              <AppIcon name="switch" size="20px" />
            </span>
            <span className="t-title">{t('auth_login_feature_console_title')}</span>
            <span className="t-caption">{t('auth_login_feature_console_desc')}</span>
          </div>
          <div className="auth-feature-card">
            <span style={{ color: 'var(--brand-text)' }}>
              <AppIcon name="opencode" size="20px" />
            </span>
            <span className="t-title">{t('auth_login_feature_ai_title')}</span>
            <span className="t-caption">{t('auth_login_feature_ai_desc')}</span>
          </div>
          <div className="auth-feature-card">
            <span style={{ color: 'var(--status-ready-text)' }}>
              <AppIcon name="windows" size="18px" />
            </span>
            <span className="t-title">{t('auth_login_feature_portable_title')}</span>
            <span className="t-caption">{t('auth_login_feature_portable_desc')}</span>
          </div>
          <div className="auth-feature-card">
            <span style={{ color: 'var(--status-update-text)' }}>
              <AppIcon name="clock" size="20px" />
            </span>
            <span className="t-title">{t('auth_login_feature_control_title')}</span>
            <span className="t-caption">{t('auth_login_feature_control_desc')}</span>
          </div>
        </div>
      </div>
      <div className="t-mono" style={{ color: 'var(--text-muted)' }}>
        {t('auth_login_footer_engine', { version })}
      </div>
    </aside>
  );
}
