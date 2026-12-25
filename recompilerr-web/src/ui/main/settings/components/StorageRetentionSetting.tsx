import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import type { SettingsDraft } from '../SettingsDraft';

export function StorageRetentionSetting({
  retention,
  onAdjust,
}: {
  retention: string;
  onAdjust: (draft: SettingsDraft, toastKey?: string) => void;
}) {
  const { t } = useI18n();

  return (
    <div className="setting-row">
      <div className="od-field">
        <span className="t-title">{t('main_settings_storage_retention_title')}</span>
        <span className="t-caption">{t('main_settings_storage_retention_desc')}</span>
      </div>
      <select
        className="form-select"
        style={{ width: 'auto' }}
        value={retention}
        aria-label={t('main_settings_storage_retention_title')}
        data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_RETENTION}
        onChange={(e) =>
          onAdjust({ retention: e.target.value }, 'main_settings_storage_toast_saved')
        }
      >
        <option value="last1">{t('main_settings_storage_retention_last1')}</option>
        <option value="last2">{t('main_settings_storage_retention_last2')}</option>
        <option value="last3">{t('main_settings_storage_retention_last3')}</option>
      </select>
    </div>
  );
}
