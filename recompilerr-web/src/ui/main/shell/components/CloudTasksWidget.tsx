import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { useCloudExports } from '../../../app/useCloudExports';
import { useCloudImports } from '../../../app/useCloudImports';
import { useSession } from '../../../app/useSession';
import { useUpload } from '../../../app/useUpload';
import { CloudExportItem } from './CloudExportItem';
import { CloudImportItem } from './CloudImportItem';

/** The imports and exports that run in the server, and how they ended until they are hidden. */
export function CloudTasksWidget() {
  const { notices, hideNotice, askConsole } = useCloudImports();
  const { exports, isRunning: isExportRunning, retryExport, hideExport } = useCloudExports();
  const { activeUpload } = useUpload();
  const { isAdmin } = useSession();
  const { t } = useI18n();

  if (notices.length === 0 && exports.length === 0) return null;

  return (
    <aside
      className="upload-widget"
      aria-label={t('main_shell_cloud_tasks_aria')}
      data-testid={RecompilerrTestTags.MAIN_SHELL_CLOUD_TASKS_WIDGET}
    >
      <div role="status">
        <ul className="cloud-imports">
          {notices.map((item) => (
            <CloudImportItem
              key={item.id}
              item={item}
              // The dialog only shows the upload while there is one
              onChooseConsole={activeUpload ? undefined : () => askConsole(item)}
              onHide={() => hideNotice(item)}
            />
          ))}
          {exports.map((item) => (
            <CloudExportItem
              key={item.id}
              item={item}
              onRetry={() => retryExport(item)}
              onHide={() => hideExport(item)}
            />
          ))}
        </ul>
      </div>
      {isAdmin && (isExportRunning || notices.some((item) => item.status === 'running')) ? (
        <span className="t-caption cloud-imports__note">{t('main_shell_cloud_tasks_blocked')}</span>
      ) : null}
    </aside>
  );
}
