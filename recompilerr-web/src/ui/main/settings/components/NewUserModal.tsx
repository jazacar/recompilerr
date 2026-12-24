import { useEffect, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import type { CreateUserRequest } from '../../../../data/model/CreateUserRequest';
import type { UserRole } from '../../../../data/model/UserRole';
import { useI18n } from '../../../../i18n/useI18n';
import { FormValidationHelper } from '../../../../util/FormValidationHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppDialog } from '../../../components/AppDialog';
import { FormErrorMessage } from '../../../components/FormErrorMessage';
import { useToast } from '../../../components/useToast';

export function NewUserModal({
  open,
  isCreating,
  onClose,
  onCreate,
}: {
  open: boolean;
  isCreating: boolean;
  onClose: () => void;
  onCreate: (req: CreateUserRequest) => void;
}) {
  const { t } = useI18n();
  const { showToast } = useToast();
  const formRef = useRef<HTMLFormElement | null>(null);

  const [username, setUsername] = useState('');
  const [displayName, setDisplayName] = useState('');
  const [password, setPassword] = useState('');
  const [role, setRole] = useState<UserRole>('USER');

  const generatePassword = () => {
    const chars = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789!@#$%';
    let generated = '';
    for (let i = 0; i < 14; i += 1) {
      generated += chars[Math.floor(Math.random() * chars.length)];
    }
    setPassword(generated);
  };

  useEffect(() => {
    if (open) {
      setUsername('');
      setDisplayName('');
      setRole('USER');
      generatePassword();
    }
  }, [open]);

  const handleCopyPassword = () => {
    try {
      void navigator.clipboard?.writeText(password);
    } catch {
      // Clipboard unavailable
    }
    showToast(t('common_copied'), 'info');
  };

  const handleSubmit = (ev: FormEvent<HTMLFormElement>) => {
    ev.preventDefault();
    if (!FormValidationHelper.markFormFieldsInvalid(ev.currentTarget)) return;
    onCreate({
      username: username.trim().toLowerCase(),
      display_name: displayName.trim(),
      password,
      role,
    });
  };

  return (
    <AppDialog
      open={open}
      title={t('main_settings_users_new_btn')}
      closedby="any"
      size="sm"
      onClose={onClose}
      testId={RecompilerrTestTags.MODAL_NEW_USER_DIALOG}
      footer={
        <>
          <AppButton variant="ghost" onClick={onClose} disabled={isCreating}>
            <span>{t('common_cancel')}</span>
          </AppButton>
          <AppButton
            variant="primary"
            loading={isCreating}
            data-testid={RecompilerrTestTags.MODAL_NEW_USER_SUBMIT}
            onClick={() => formRef.current?.requestSubmit()}
          >
            <span>{t('main_settings_users_new_btn')}</span>
          </AppButton>
        </>
      }
    >
      <form
        ref={formRef}
        className="od-stack"
        style={{ '--od-gap': '14px' } as React.CSSProperties}
        onSubmit={handleSubmit}
        noValidate
      >
        <div className="form-field">
          <label className="form-label" htmlFor="nu-username">
            {t('main_settings_new_user_username_label')}
          </label>
          <span id="nu-user-hint" className="form-hint">
            {t('main_settings_new_user_username_hint')}
          </span>
          <input
            id="nu-username"
            className="form-input"
            type="text"
            required
            minLength={3}
            maxLength={24}
            pattern={'[a-zA-Z0-9._\\-]{3,24}'}
            autoFocus
            aria-describedby="nu-user-hint"
            aria-invalid="false"
            data-error="nu-user-err"
            data-testid={RecompilerrTestTags.MODAL_NEW_USER_USERNAME}
            value={username}
            onChange={(e) => setUsername(e.target.value)}
          />
          <FormErrorMessage
            id="nu-user-err"
            message={t('main_settings_new_user_username_error')}
          />
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="nu-name">
            {t('main_settings_new_user_name_label')}
          </label>
          <input
            id="nu-name"
            className="form-input"
            type="text"
            required
            minLength={2}
            aria-invalid="false"
            data-error="nu-name-err"
            data-testid={RecompilerrTestTags.MODAL_NEW_USER_DISPLAY_NAME}
            value={displayName}
            onChange={(e) => setDisplayName(e.target.value)}
          />
          <FormErrorMessage id="nu-name-err" message={t('main_settings_new_user_name_error')} />
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="nu-pass">
            {t('main_settings_new_user_pass_label')}
          </label>
          <span id="nu-pass-hint" className="form-hint">
            {t('main_settings_new_user_pass_hint')}
          </span>
          <div className="od-row" style={{ '--od-gap': '8px' } as React.CSSProperties}>
            <input
              id="nu-pass"
              className="form-input t-mono od-fill"
              type="text"
              required
              minLength={8}
              aria-describedby="nu-pass-hint"
              aria-invalid="false"
              data-error="nu-pass-err"
              data-testid={RecompilerrTestTags.MODAL_NEW_USER_PASSWORD}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
            <AppButton
              variant="secondary"
              size="sm"
              icon="refresh"
              iconSize="14px"
              aria-label={t('main_settings_new_user_gen_pass')}
              title={t('main_settings_new_user_gen_pass')}
              onClick={generatePassword}
            />
            <AppButton
              variant="secondary"
              size="sm"
              icon="copy"
              iconSize="14px"
              aria-label={t('main_settings_new_user_copy_pass')}
              title={t('main_settings_new_user_copy_pass')}
              onClick={handleCopyPassword}
            />
          </div>
          <FormErrorMessage id="nu-pass-err" message={t('main_settings_new_user_pass_error')} />
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="nu-role">
            {t('main_settings_new_user_role_label')}
          </label>
          <select
            id="nu-role"
            className="form-select"
            data-testid={RecompilerrTestTags.MODAL_NEW_USER_ROLE}
            value={role}
            onChange={(e) => setRole(e.target.value as UserRole)}
          >
            <option value="USER">{t('main_settings_new_user_role_user_opt')}</option>
            <option value="ADMIN">{t('main_settings_new_user_role_admin_opt')}</option>
          </select>
        </div>
      </form>
    </AppDialog>
  );
}
