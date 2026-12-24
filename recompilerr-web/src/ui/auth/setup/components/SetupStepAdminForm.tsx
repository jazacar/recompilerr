import { useRef } from 'react';
import type { FormEvent } from 'react';
import { useI18n } from '../../../../i18n/useI18n';
import { FormValidationHelper } from '../../../../util/FormValidationHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { FormErrorMessage } from '../../../components/FormErrorMessage';

export function SetupStepAdminForm({
  username,
  displayName,
  password,
  confirmPassword,
  passwordMismatch,
  onUsernameChange,
  onDisplayNameChange,
  onPasswordChange,
  onConfirmPasswordChange,
  onNext,
}: {
  username: string;
  displayName: string;
  password: string;
  confirmPassword: string;
  passwordMismatch: boolean;
  onUsernameChange: (value: string) => void;
  onDisplayNameChange: (value: string) => void;
  onPasswordChange: (value: string) => void;
  onConfirmPasswordChange: (value: string) => void;
  onNext: () => boolean;
}) {
  const { t } = useI18n();
  const confirmRef = useRef<HTMLInputElement | null>(null);

  const handleSubmit = (ev: FormEvent<HTMLFormElement>) => {
    ev.preventDefault();
    const form = ev.currentTarget;
    const valid = FormValidationHelper.markFormFieldsInvalid(form);
    if (!valid) return;

    if (password !== confirmPassword) {
      FormValidationHelper.setCustomFieldInvalid(confirmRef.current, true);
      confirmRef.current?.focus();
      onNext();
      return;
    }

    FormValidationHelper.setCustomFieldInvalid(confirmRef.current, false);
    onNext();
  };

  return (
    <form className="od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties} onSubmit={handleSubmit} noValidate>
      <div className="form-field">
        <label className="form-label" htmlFor="setup-user">
          {t('auth_setup_username_label')}
        </label>
        <span id="setup-user-hint" className="form-hint">
          {t('auth_setup_username_hint')}
        </span>
        <input
          className="form-input"
          id="setup-user"
          name="username"
          type="text"
          required
          minLength={3}
          maxLength={24}
          pattern={'[a-zA-Z0-9._\\-]{3,24}'}
          autoComplete="username"
          aria-describedby="setup-user-hint"
          aria-invalid="false"
          data-error="setup-user-err"
          data-testid={RecompilerrTestTags.AUTH_SETUP_USERNAME_INPUT}
          value={username}
          onChange={(e) => onUsernameChange(e.target.value)}
        />
        <FormErrorMessage id="setup-user-err" message={t('auth_setup_username_error')} />
      </div>

      <div className="form-field">
        <label className="form-label" htmlFor="setup-display-name">
          {t('auth_setup_display_name_label')}
        </label>
        <span id="setup-display-hint" className="form-hint">
          {t('auth_setup_display_name_hint')}
        </span>
        <input
          className="form-input"
          id="setup-display-name"
          name="display_name"
          type="text"
          autoComplete="name"
          aria-describedby="setup-display-hint"
          aria-invalid="false"
          placeholder={t('auth_setup_display_name_placeholder')}
          data-testid={RecompilerrTestTags.AUTH_SETUP_DISPLAY_NAME_INPUT}
          value={displayName}
          onChange={(e) => onDisplayNameChange(e.target.value)}
        />
      </div>

      <div className="form-field">
        <label className="form-label" htmlFor="setup-pass">
          {t('auth_setup_password_label')}
        </label>
        <span id="setup-pass-hint" className="form-hint">
          {t('auth_setup_password_hint')}
        </span>
        <input
          className="form-input"
          id="setup-pass"
          name="password"
          type="password"
          required
          pattern={FormValidationHelper.NEW_PASSWORD_PATTERN}
          autoComplete="new-password"
          aria-describedby="setup-pass-hint"
          aria-invalid="false"
          data-error="setup-pass-err"
          data-testid={RecompilerrTestTags.AUTH_SETUP_PASSWORD_INPUT}
          value={password}
          onChange={(e) => onPasswordChange(e.target.value)}
        />
        <FormErrorMessage id="setup-pass-err" message={t('auth_setup_password_error')} />
      </div>

      <div className="form-field">
        <label className="form-label" htmlFor="setup-pass2">
          {t('auth_setup_confirm_password_label')}
        </label>
        <input
          ref={confirmRef}
          className="form-input"
          id="setup-pass2"
          name="password2"
          type="password"
          required
          pattern={FormValidationHelper.NEW_PASSWORD_PATTERN}
          autoComplete="new-password"
          aria-invalid={passwordMismatch ? 'true' : 'false'}
          data-error="setup-pass2-err"
          data-testid={RecompilerrTestTags.AUTH_SETUP_CONFIRM_PASSWORD_INPUT}
          value={confirmPassword}
          onChange={(e) => {
            FormValidationHelper.setCustomFieldInvalid(e.currentTarget, false);
            onConfirmPasswordChange(e.target.value);
          }}
        />
        <FormErrorMessage
          id="setup-pass2-err"
          message={t('auth_setup_confirm_password_error')}
          visible={passwordMismatch}
        />
      </div>

      <div className="od-row" style={{ justifyContent: 'flex-end', marginTop: '4px' }}>
        <AppButton
          type="submit"
          variant="primary"
          data-testid={RecompilerrTestTags.AUTH_SETUP_BTN_NEXT}
        >
          <span>{t('auth_setup_btn_continue')}</span>
          <AppIcon name="chevronRight" size="15px" />
        </AppButton>
      </div>
    </form>
  );
}
