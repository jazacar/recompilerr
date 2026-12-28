import type { CloudExport } from '../../../../data/model/CloudExport';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { usePendingActions } from '../../../app/usePendingActions';
import { AppButton } from '../../../components/AppButton';
import { CloudTaskRow } from './CloudTaskRow';

/** Where the file is, without the ID of the storage that comes first. */
const pathOf = (fileId: string) => fileId.slice(fileId.indexOf('/') + 1);

export function CloudExportItem({
  item,
  onRetry,
  onHide,
}: {
  item: CloudExport;
  onRetry: () => Promise<void>;
  onHide: () => void;
}) {
  const { t } = useI18n();
  const { pendingAction, run } = usePendingActions();

  return (
    <CloudTaskRow
      task={item}
      completedLabel={t(
        item.result?.encrypted_aes256 ? 'main_export_completed_encrypted' : 'main_export_completed',
      )}
      failedLabel={t(item.status === 'interrupted' ? 'main_export_unknown' : 'main_export_failed')}
      interruptedReason={t('main_export_interrupted')}
      testId={`${RecompilerrTestTags.MAIN_SHELL_EXPORT_PREFIX}${item.id}`}
      hideTestId={`${RecompilerrTestTags.MAIN_SHELL_EXPORT_HIDE_PREFIX}${item.id}`}
      onHide={onHide}
    >
      {item.status === 'completed' && item.result ? (
        <span className="t-caption" style={{ overflowWrap: 'anywhere' }}>
          {t('main_export_path')} <span className="t-mono">{pathOf(item.result.file_id)}</span>
        </span>
      ) : null}
      {item.status === 'failed' || item.status === 'interrupted' ? (
        <AppButton
          variant="secondary"
          size="sm"
          loading={pendingAction('retry') !== undefined}
          data-testid={`${RecompilerrTestTags.MAIN_SHELL_EXPORT_RETRY_PREFIX}${item.id}`}
          onClick={() => void run('retry', 'retry', onRetry)}
        >
          <span>{t('main_export_retry')}</span>
        </AppButton>
      ) : null}
    </CloudTaskRow>
  );
}
