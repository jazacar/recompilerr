import { useEffect, useState } from 'react';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { AppButton } from '../../../components/AppButton';
import { StorageRetentionSetting } from './StorageRetentionSetting';

export function CloudFoldersCard({
  cloud,
  retention,
  onSavePatch,
}: {
  cloud: CloudConfig;
  retention: string;
  onSavePatch: (patch: UpdateSettingsRequest, toastKey?: string) => void;
}) {
  const { t } = useI18n();
  const [romsFolder, setRomsFolder] = useState(cloud.roms_folder_name);
  const [buildsFolder, setBuildsFolder] = useState(cloud.builds_folder_name);
  const [exportsFolder, setExportsFolder] = useState(cloud.exports_folder_name);

  useEffect(() => {
    setRomsFolder(cloud.roms_folder_name);
    setBuildsFolder(cloud.builds_folder_name);
    setExportsFolder(cloud.exports_folder_name);
  }, [cloud.roms_folder_name, cloud.builds_folder_name, cloud.exports_folder_name]);

  const folders = [
    { id: 'roms', value: romsFolder, onChange: setRomsFolder },
    { id: 'builds', value: buildsFolder, onChange: setBuildsFolder },
    { id: 'exports', value: exportsFolder, onChange: setExportsFolder },
  ];

  return (
    <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
      <div className="od-field">
        <h2 className="t-h2">{t('main_settings_cloud_folders_title')}</h2>
        <span className="t-caption">{t('main_settings_cloud_folders_desc')}</span>
      </div>
      <div className="quota-grid">
        {folders.map((folder) => (
          <div key={folder.id} className="form-field">
            <label className="form-hint" htmlFor={`cloud-${folder.id}-folder`}>
              {t(`main_settings_cloud_folder_${folder.id}`)}
            </label>
            <input
              id={`cloud-${folder.id}-folder`}
              className="form-input t-mono"
              value={folder.value}
              onChange={(e) => folder.onChange(e.target.value)}
            />
          </div>
        ))}
      </div>
      <div>
        <AppButton
          variant="secondary"
          size="sm"
          onClick={() =>
            onSavePatch(
              {
                cloud_roms_folder_name: romsFolder.trim(),
                cloud_builds_folder_name: buildsFolder.trim(),
                cloud_exports_folder_name: exportsFolder.trim(),
              },
              'main_settings_storage_toast_saved',
            )
          }
        >
          <span>{t('main_settings_cloud_folders_save')}</span>
        </AppButton>
      </div>

      <StorageRetentionSetting retention={retention} onSavePatch={onSavePatch} />
    </section>
  );
}
