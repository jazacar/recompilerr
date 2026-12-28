import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { useCloudImports } from '../../../app/useCloudImports';
import { CloudImportItem } from './CloudImportItem';

/** The imports that run in the server, and the ones that failed until they are hidden. */
export function CloudImportsWidget() {
  const { notices, hideNotice } = useCloudImports();
  const { t } = useI18n();

  if (notices.length === 0) return null;

  return (
    <aside
      className="upload-widget"
      aria-label={t('main_upload_import_widget_aria')}
      data-testid={RecompilerrTestTags.MAIN_SHELL_IMPORTS_WIDGET}
    >
      <div role="status">
        <ul className="cloud-imports">
          {notices.map((item) => (
            <CloudImportItem key={item.id} item={item} onHide={() => hideNotice(item)} />
          ))}
        </ul>
      </div>
      {notices.some((item) => item.status === 'running') ? (
        <span className="t-caption cloud-imports__note">{t('main_upload_import_blocked')}</span>
      ) : null}
    </aside>
  );
}
