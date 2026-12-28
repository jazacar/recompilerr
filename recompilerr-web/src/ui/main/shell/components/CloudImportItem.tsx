import type { CloudImport } from '../../../../data/model/CloudImport';
import { ApiError } from '../../../../data/remote/ApiError';
import { useErrorMessage } from '../../../../i18n/useErrorMessage';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { ProgressBar } from '../../../components/ProgressBar';

export function CloudImportItem({
  item,
  onChooseConsole,
  onHide,
}: {
  item: CloudImport;
  /** To try again, if the import failed because its console is not known. */
  onChooseConsole?: () => void;
  onHide?: () => void;
}) {
  const { t } = useI18n();
  const describeError = useErrorMessage();
  const isRunning = item.status === 'running';
  const isFailed = item.status === 'failed' || item.status === 'interrupted';

  const reason = !isFailed
    ? null
    : item.status === 'interrupted' || !item.error
      ? t('main_upload_import_interrupted')
      : describeError(
          new ApiError(400, item.error.error, item.error.code, undefined, item.error.params),
        );

  return (
    <li
      className="cloud-import"
      data-status={item.status}
      data-testid={`${RecompilerrTestTags.MAIN_SHELL_IMPORT_PREFIX}${item.id}`}
    >
      <div className="od-row-top" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <AppIcon
          name={isRunning ? 'cloud' : isFailed ? 'alertCircle' : 'checkCircle'}
          size="16px"
        />
        <div className="od-field od-fill" style={{ '--od-gap': '2px', minWidth: 0 } as React.CSSProperties}>
          <span className="t-body od-truncate" title={item.file_name}>
            {item.file_name}
          </span>
          <span className="t-caption">
            {isRunning
              ? t(`main_upload_import_step_${item.step}`)
              : t(isFailed ? 'main_upload_import_failed' : 'main_upload_import_completed')}
            {isRunning && item.size_bytes ? ` · ${FormatHelper.formatBytes(item.size_bytes)}` : null}
          </span>
        </div>
        {onHide ? (
          <AppButton
            variant="ghost"
            size="sm"
            icon="x"
            iconSize="14px"
            aria-label={t('main_upload_import_hide_aria', { file: item.file_name })}
            style={{ minHeight: '30px', padding: '0 6px' }}
            data-testid={`${RecompilerrTestTags.MAIN_SHELL_IMPORT_HIDE_PREFIX}${item.id}`}
            onClick={onHide}
          />
        ) : null}
      </div>
      {isRunning ? (
        <ProgressBar value={0} indeterminate ariaLabel={item.file_name} />
      ) : reason ? (
        <span className="t-caption cloud-import__reason">
          {reason}
          {item.cleanup_pending ? ` ${t('main_upload_import_cleanup')}` : null}
        </span>
      ) : null}
      {onChooseConsole && item.status === 'failed' && item.error?.code === 'console_undetermined' ? (
        <AppButton
          variant="secondary"
          size="sm"
          data-testid={`${RecompilerrTestTags.MAIN_SHELL_IMPORT_CONSOLE_PREFIX}${item.id}`}
          onClick={onChooseConsole}
        >
          <span>{t('main_upload_import_choose_console')}</span>
        </AppButton>
      ) : null}
    </li>
  );
}
