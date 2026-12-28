import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import type { WebdavConfig } from '../../../../data/model/WebdavConfig';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';
import type { SettingsTarget } from '../SettingsTarget';
import { ZipPasswordField } from './ZipPasswordField';

/** Encryption is optional in WebDAV, and only new files get it. */
export function WebdavEncryptionCard({
  cloud,
  webdav,
  isPending,
  onSave,
}: {
  cloud: CloudConfig;
  webdav: WebdavConfig;
  isPending: (target: SettingsTarget) => boolean;
  onSave: (
    target: SettingsTarget,
    patch: UpdateSettingsRequest,
    toastKey: string,
  ) => Promise<boolean>;
}) {
  const { t } = useI18n();
  const isSaving = isPending('webdav-encryption');
  // The new value is shown at once, and goes back if it is not saved
  const isOn = isSaving ? !webdav.encrypt_files : webdav.encrypt_files;
  const needsPassword = !cloud.zip_password_set && !webdav.encrypt_files;

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '16px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_ENCRYPTION}
    >
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <div
          className="od-row od-fill"
          style={{ '--od-gap': '10px', minWidth: 'min(240px, 100%)' } as React.CSSProperties}
        >
          <AppIcon name="lock" size="18px" />
          <div className="od-field">
            <h2 className="t-h2">{t('main_settings_webdav_encryption_title')}</h2>
            <span className="t-caption">{t('main_settings_webdav_encryption_desc')}</span>
          </div>
        </div>
        <span className="status-badge" data-tone={isOn ? 'ready' : 'idle'}>
          {t(isOn ? 'main_settings_webdav_encryption_on' : 'main_settings_webdav_encryption_off')}
        </span>
      </div>

      <div className="od-field" style={{ '--od-gap': '6px' } as React.CSSProperties}>
        <label className="rec-switch">
          <input
            type="checkbox"
            role="switch"
            checked={isOn}
            disabled={needsPassword}
            aria-busy={isSaving}
            aria-describedby={needsPassword ? 'webdav-encryption-needs-password' : undefined}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_ENCRYPT_TOGGLE}
            onChange={(e) =>
              void onSave(
                'webdav-encryption',
                { cloud_encrypt_files: e.target.checked },
                'main_settings_storage_toast_saved',
              )
            }
          />
          <span className="t-body">{t('main_settings_webdav_encrypt_label')}</span>
        </label>
        {needsPassword ? (
          <span id="webdav-encryption-needs-password" className="form-hint">
            {t('main_settings_webdav_encryption_needs_password')}
          </span>
        ) : null}
      </div>

      {isOn ? null : (
        <div className="info-banner">
          <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
            {t('main_settings_webdav_plain_warning')}
          </span>
        </div>
      )}

      <ZipPasswordField
        cloud={cloud}
        hint={t('main_settings_webdav_zip_pw_hint')}
        isSaving={isPending('cloud-zip-password')}
        onSave={onSave}
      />
    </section>
  );
}
