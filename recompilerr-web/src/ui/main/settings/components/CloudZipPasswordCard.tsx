import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { AppIcon } from '../../../components/AppIcon';
import type { SettingsTarget } from '../SettingsTarget';
import { ZipPasswordField } from './ZipPasswordField';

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

      <ZipPasswordField cloud={cloud} isSaving={isSaving} onSave={onSave} />
    </section>
  );
}
