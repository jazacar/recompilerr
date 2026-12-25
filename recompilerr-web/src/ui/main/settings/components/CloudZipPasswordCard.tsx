import { useState } from 'react';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import type { SettingsTarget } from '../SettingsTarget';

export function CloudZipPasswordCard({
  cloud,
  isSaving,
  onSave,
}: {
  cloud: CloudConfig;
  isSaving: boolean;
  onSave: (
    target: SettingsTarget,
    patch: UpdateSettingsRequest,
    toastKey: string,
  ) => Promise<boolean>;
}) {
  const { t } = useI18n();
  const [zipPasswordInput, setZipPasswordInput] = useState('');
  const [revealZipPw, setRevealZipPw] = useState(false);

  const handleSave = async () => {
    const saved = await onSave(
      'cloud-zip-password',
      { cloud_zip_password: zipPasswordInput.trim() },
      'main_settings_storage_toast_saved',
    );
    // Keeps what was typed in the meantime
    if (saved) setZipPasswordInput((current) => (current === zipPasswordInput ? '' : current));
  };

  return (
    <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <AppIcon name="lock" size="18px" />
          <div className="od-field">
            <h2 className="t-h2">{t('main_settings_cloud_zip_pw_title')}</h2>
            <span className="t-caption">{t('main_settings_cloud_zip_pw_desc')}</span>
          </div>
        </div>
        <span className="status-badge" data-tone={cloud.zip_password_set ? 'ready' : 'update'}>
          <span>
            {cloud.zip_password_set
              ? t('main_settings_cloud_zip_pw_set')
              : t('main_settings_cloud_zip_pw_missing')}
          </span>
        </span>
      </div>

      <div className="form-field">
        <label className="form-label" htmlFor="cloud-zip-password-input">
          {t('main_settings_cloud_zip_pw_label')}
        </label>
        <div className="od-row" style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}>
          <div className="form-input-wrap od-fill" style={{ minWidth: 'min(200px, 100%)' }}>
            <input
              id="cloud-zip-password-input"
              className="form-input t-mono"
              type={revealZipPw ? 'text' : 'password'}
              placeholder={
                cloud.zip_password_set
                  ? cloud.zip_password_masked || '••••••••'
                  : t('main_settings_cloud_zip_pw_placeholder')
              }
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_ZIP_PW_INPUT}
              value={zipPasswordInput}
              onChange={(e) => setZipPasswordInput(e.target.value)}
            />
            <button
              type="button"
              className="form-input-action"
              aria-label={t('main_settings_ai_reveal_token_aria')}
              onClick={() => setRevealZipPw((prev) => !prev)}
            >
              <AppIcon name={revealZipPw ? 'eyeOff' : 'eye'} size="16px" />
            </button>
          </div>
          <AppButton
            variant="secondary"
            loading={isSaving}
            disabled={zipPasswordInput.trim().length < 4}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_ZIP_PW_SAVE}
            onClick={() => void handleSave()}
          >
            <span>{t('common_save')}</span>
          </AppButton>
        </div>
      </div>
    </section>
  );
}
