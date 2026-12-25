import { useState } from 'react';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import type { SettingsDraft } from '../SettingsDraft';
import type { SettingsTarget } from '../SettingsTarget';
import { StorageRetentionSetting } from './StorageRetentionSetting';

const FOLDER_IDS = ['roms', 'builds', 'exports'] as const;
type FolderId = (typeof FOLDER_IDS)[number];

export function CloudFoldersCard({
  cloud,
  retention,
  isSaving,
  onSave,
  onAdjust,
}: {
  cloud: CloudConfig;
  retention: string;
  isSaving: boolean;
  onSave: (
    target: SettingsTarget,
    patch: UpdateSettingsRequest,
    toastKey: string,
  ) => Promise<boolean>;
  onAdjust: (draft: SettingsDraft, toastKey?: string) => void;
}) {
  const { t } = useI18n();
  // Only what the user has changed, so that an answer of the server does not replace it
  const [edits, setEdits] = useState<Partial<Record<FolderId, string>>>({});
  const names: Record<FolderId, string> = {
    roms: edits.roms ?? cloud.roms_folder_name,
    builds: edits.builds ?? cloud.builds_folder_name,
    exports: edits.exports ?? cloud.exports_folder_name,
  };

  const handleSave = async () => {
    const saved = await onSave(
      'cloud-folders',
      {
        cloud_roms_folder_name: names.roms.trim(),
        cloud_builds_folder_name: names.builds.trim(),
        cloud_exports_folder_name: names.exports.trim(),
      },
      'main_settings_storage_toast_saved',
    );
    if (!saved) return;
    setEdits((current) => {
      const rest = { ...current };
      for (const id of FOLDER_IDS) {
        if (rest[id] === names[id]) delete rest[id];
      }
      return rest;
    });
  };

  return (
    <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
      <div className="od-field">
        <h2 className="t-h2">{t('main_settings_cloud_folders_title')}</h2>
        <span className="t-caption">{t('main_settings_cloud_folders_desc')}</span>
      </div>
      <div className="quota-grid">
        {FOLDER_IDS.map((id) => (
          <div key={id} className="form-field">
            <label className="form-hint" htmlFor={`cloud-${id}-folder`}>
              {t(`main_settings_cloud_folder_${id}`)}
            </label>
            <input
              id={`cloud-${id}-folder`}
              className="form-input t-mono"
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_CLOUD_FOLDER_PREFIX}${id}`}
              value={names[id]}
              onChange={(e) => setEdits((current) => ({ ...current, [id]: e.target.value }))}
            />
          </div>
        ))}
      </div>
      <div>
        <AppButton
          variant="secondary"
          size="sm"
          loading={isSaving}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_FOLDERS_SAVE}
          onClick={() => void handleSave()}
        >
          <span>{t('main_settings_cloud_folders_save')}</span>
        </AppButton>
      </div>

      <StorageRetentionSetting retention={retention} onAdjust={onAdjust} />
    </section>
  );
}
