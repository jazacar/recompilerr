import type { FormEvent } from 'react';
import { useI18n } from '../../../../i18n/useI18n';
import { FormValidationHelper } from '../../../../util/FormValidationHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { BrandLogo } from '../../../components/BrandLogo';
import { FormErrorMessage } from '../../../components/FormErrorMessage';

export function LoginFormCard({
  version,
  username,
  password,
  remember,
  showPassword,
  isSubmitting,
  errorMessage,
  onUsernameChange,
  onPasswordChange,
  onRememberChange,
  onToggleShowPassword,
  onSubmit,
}: {
  version: string;
  username: string;
  password: string;
  remember: boolean;
  showPassword: boolean;
  isSubmitting: boolean;
  errorMessage: string | null;
  onUsernameChange: (value: string) => void;
  onPasswordChange: (value: string) => void;
  onRememberChange: (checked: boolean) => void;
  onToggleShowPassword: () => void;
  onSubmit: () => void;
}) {
  const { t } = useI18n();

  const handleSubmit = (ev: FormEvent<HTMLFormElement>) => {
    ev.preventDefault();
    if (!FormValidationHelper.markFormFieldsInvalid(ev.currentTarget)) {
      return;
    }
    onSubmit();
  };

  return (
    <section className="auth-form-pane">
      <div className="auth-card">
        <div className="od-stack" style={{ '--od-gap': '6px' } as React.CSSProperties}>
          <div style={{ marginBottom: '8px' }}>
            <BrandLogo height={30} />
          </div>
          <h2 className="t-h1">{t('auth_login_title')}</h2>
          <p className="t-caption">{t('common_tagline')}</p>
        </div>

        <form
          className="od-stack"
          style={{ '--od-gap': '16px' } as React.CSSProperties}
          onSubmit={handleSubmit}
          noValidate
        >
          {errorMessage ? (
            <div
              className="info-banner info-banner--error"
              role="alert"
              style={{ padding: '10px 12px', fontSize: '0.8125rem' }}
              data-testid={RecompilerrTestTags.AUTH_LOGIN_ERROR_BANNER}
            >
              <span className="od-row">
                <AppIcon name="alertCircle" size="16px" />
                <span>{errorMessage}</span>
              </span>
            </div>
          ) : null}

          <div className="form-field">
            <label className="form-label" htmlFor="login-username">
              {t('auth_login_username_label')}
            </label>
            <input
              className="form-input"
              id="login-username"
              name="username"
              type="text"
              required
              autoComplete="username"
              aria-invalid="false"
              data-error="login-user-err"
              data-testid={RecompilerrTestTags.AUTH_LOGIN_USERNAME_INPUT}
              value={username}
              onChange={(e) => onUsernameChange(e.target.value)}
            />
            <FormErrorMessage id="login-user-err" message={t('auth_login_username_error')} />
          </div>

          <div className="form-field">
            <label className="form-label" htmlFor="login-password">
              {t('auth_login_password_label')}
            </label>
            <div className="form-input-wrap">
              <input
                className="form-input"
                id="login-password"
                name="password"
                type={showPassword ? 'text' : 'password'}
                required
                minLength={4}
                autoComplete="current-password"
                aria-invalid="false"
                data-error="login-pass-err"
                data-testid={RecompilerrTestTags.AUTH_LOGIN_PASSWORD_INPUT}
                value={password}
                onChange={(e) => onPasswordChange(e.target.value)}
              />
              <button
                type="button"
                className="form-input-action"
                aria-label={t('common_toggle_password_visibility')}
                data-testid={RecompilerrTestTags.AUTH_LOGIN_TOGGLE_PASSWORD}
                onClick={onToggleShowPassword}
              >
                <AppIcon name={showPassword ? 'eyeOff' : 'eye'} size="16px" />
              </button>
            </div>
            <FormErrorMessage id="login-pass-err" message={t('auth_login_password_error')} />
          </div>

          <label
            className="od-row"
            style={{ '--od-gap': '8px', cursor: 'pointer', fontSize: '0.875rem' } as React.CSSProperties}
          >
            <input
              type="checkbox"
              checked={remember}
              onChange={(e) => onRememberChange(e.target.checked)}
              data-testid={RecompilerrTestTags.AUTH_LOGIN_REMEMBER_CHECKBOX}
              style={{ width: '16px', height: '16px', accentColor: 'var(--brand-primary)' }}
            />
            <span>{t('auth_login_keep_signed_in')}</span>
          </label>

          <AppButton
            type="submit"
            variant="primary"
            size="lg"
            fullWidth
            loading={isSubmitting}
            data-testid={RecompilerrTestTags.AUTH_LOGIN_BTN_SUBMIT}
          >
            <span>{t('auth_login_cta')}</span>
          </AppButton>
        </form>

        <div
          className="od-row"
          style={{
            justifyContent: 'space-between',
            paddingTop: '12px',
            borderTop: '1px solid var(--border-subtle)',
          }}
        >
          <span className="t-mono" style={{ fontSize: '0.75rem', color: 'var(--text-muted)' }}>
            {`${t('common_app_name')} ${version}`}
          </span>
        </div>
      </div>
    </section>
  );
}
