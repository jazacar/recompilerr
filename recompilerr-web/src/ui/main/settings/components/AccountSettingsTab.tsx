import { useState } from 'react';
import type { FormEvent } from 'react';
import type { User } from '../../../../data/model/User';
import { useI18n } from '../../../../i18n/useI18n';
import { FormValidationHelper } from '../../../../util/FormValidationHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { FormErrorMessage } from '../../../components/FormErrorMessage';
import { useRecompilerrTheme } from '../../../theme/useRecompilerrTheme';

export function AccountSettingsTab({
  user,
  isAdmin,
  isChangingPassword,
  onChangePassword,
  onLogout,
}: {
  user: User;
  isAdmin: boolean;
  isChangingPassword: boolean;
  onChangePassword: (currentPassword: string, newPassword: string) => Promise<boolean>;
  onLogout: () => void;
}) {
  const { t, lang, setLang } = useI18n();
  const { mode, systemTheme, setMode } = useRecompilerrTheme();

  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');

  const systemThemeLabel =
    systemTheme === 'light' ? t('main_settings_theme_light') : t('main_settings_theme_dark');

  const handlePasswordSubmit = async (ev: FormEvent<HTMLFormElement>) => {
    ev.preventDefault();
    const form = ev.currentTarget;
    if (!FormValidationHelper.markFormFieldsInvalid(form)) return;
    const ok = await onChangePassword(currentPassword, newPassword);
    if (ok) {
      setCurrentPassword('');
      setNewPassword('');
      form.reset();
    }
  };

  return (
    <>
      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
          <div className="od-row" style={{ '--od-gap': '14px' } as React.CSSProperties}>
            <span
              className="avatar-circle"
              style={{ width: '48px', height: '48px', fontSize: '1rem' }}
            >
              {user.initials}
            </span>
            <div className="od-field">
              <span className="t-h2">{user.display_name}</span>
              <span className="t-caption">
                {`@${user.username} · `}
                <span className={`role-tag ${isAdmin ? '' : 'role-tag--user'}`}>
                  {isAdmin ? t('common_role_admin') : t('common_role_user')}
                </span>
              </span>
            </div>
          </div>
          <AppButton variant="danger" size="sm" icon="logout" iconSize="15px" onClick={onLogout}>
            <span>{t('main_shell_sign_out')}</span>
          </AppButton>
        </div>

        <div className="setting-row">
          <div className="od-field">
            <span className="t-title">{t('main_settings_theme_label')}</span>
            <span className="t-caption">
              {t('main_settings_theme_hint', { systemTheme: systemThemeLabel })}
            </span>
          </div>
          <div className="segmented" role="group" aria-label={t('main_settings_theme_label')}>
            <button
              type="button"
              className="segmented__btn"
              aria-pressed={mode === 'auto'}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_THEME_PREFIX}auto`}
              onClick={() => setMode('auto')}
            >
              <AppIcon name="monitor" size="14px" />
              <span>{t('main_settings_theme_auto')}</span>
            </button>
            <button
              type="button"
              className="segmented__btn"
              aria-pressed={mode === 'dark'}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_THEME_PREFIX}dark`}
              onClick={() => setMode('dark')}
            >
              <AppIcon name="moon" size="14px" />
              <span>{t('main_settings_theme_dark')}</span>
            </button>
            <button
              type="button"
              className="segmented__btn"
              aria-pressed={mode === 'light'}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_THEME_PREFIX}light`}
              onClick={() => setMode('light')}
            >
              <AppIcon name="sun" size="14px" />
              <span>{t('main_settings_theme_light')}</span>
            </button>
          </div>
        </div>

        <div className="setting-row">
          <div className="od-field">
            <span className="t-title">{t('main_settings_lang_label')}</span>
            <span className="t-caption">{t('main_settings_lang_hint')}</span>
          </div>
          <div className="segmented" role="group" aria-label={t('main_settings_lang_label')}>
            <button
              type="button"
              className="segmented__btn"
              aria-pressed={lang === 'es'}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_LANG_PREFIX}es`}
              onClick={() => setLang('es')}
            >
              {t('main_settings_lang_es')}
            </button>
            <button
              type="button"
              className="segmented__btn"
              aria-pressed={lang === 'en'}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_LANG_PREFIX}en`}
              onClick={() => setLang('en')}
            >
              {t('main_settings_lang_en')}
            </button>
          </div>
        </div>
      </section>

      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <h2 className="t-h2">{t('main_settings_security_title')}</h2>
        <form
          className="od-stack"
          style={{ '--od-gap': '14px', maxWidth: '440px' } as React.CSSProperties}
          onSubmit={(ev) => void handlePasswordSubmit(ev)}
          noValidate
        >
          <div className="form-field">
            <label className="form-label" htmlFor="pw-current">
              {t('main_settings_pw_current_label')}
            </label>
            <input
              className="form-input"
              id="pw-current"
              type="password"
              required
              autoComplete="current-password"
              aria-invalid="false"
              data-error="pw-current-err"
              value={currentPassword}
              onChange={(e) => setCurrentPassword(e.target.value)}
            />
            <FormErrorMessage id="pw-current-err" message={t('main_settings_pw_current_error')} />
          </div>

          <div className="form-field">
            <label className="form-label" htmlFor="pw-new">
              {t('main_settings_pw_new_label')}
            </label>
            <span id="pw-new-hint" className="form-hint">
              {t('main_settings_pw_new_hint')}
            </span>
            <input
              className="form-input"
              id="pw-new"
              type="password"
              required
              pattern={FormValidationHelper.NEW_PASSWORD_PATTERN}
              autoComplete="new-password"
              aria-describedby="pw-new-hint"
              aria-invalid="false"
              data-error="pw-new-err"
              value={newPassword}
              onChange={(e) => setNewPassword(e.target.value)}
            />
            <FormErrorMessage id="pw-new-err" message={t('main_settings_pw_new_error')} />
          </div>

          <div>
            <AppButton type="submit" variant="primary" loading={isChangingPassword}>
              <span>{t('main_settings_pw_submit')}</span>
            </AppButton>
          </div>
        </form>
      </section>
    </>
  );
}
