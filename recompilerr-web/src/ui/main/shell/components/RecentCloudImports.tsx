import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { useCloudImports } from '../../../app/useCloudImports';
import { CloudImportItem } from './CloudImportItem';

const MAX_ITEMS = 3;

/** Also the hidden ones, so the reason of a failure can be read again. */
export function RecentCloudImports() {
  const { imports, askConsole } = useCloudImports();
  const { t } = useI18n();

  if (imports.length === 0) return null;

  return (
    <div className="form-field">
      <span className="form-label" id="recent-imports-label">
        {t('main_upload_import_recent')}
      </span>
      <ul
        className="cloud-imports panel-card panel-card--compact"
        aria-labelledby="recent-imports-label"
        data-testid={RecompilerrTestTags.MODAL_UPLOAD_CLOUD_IMPORTS}
      >
        {imports.slice(0, MAX_ITEMS).map((item) => {
          const wasTriedAgain = imports.find(({ file_id }) => file_id === item.file_id) !== item;
          return (
            <CloudImportItem
              key={item.id}
              item={item}
              onChooseConsole={wasTriedAgain ? undefined : () => askConsole(item)}
            />
          );
        })}
      </ul>
    </div>
  );
}
