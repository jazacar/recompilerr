import type { CloudImport } from '../../../../data/model/CloudImport';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { CloudTaskRow } from './CloudTaskRow';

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

  return (
    <CloudTaskRow
      task={item}
      completedLabel={t('main_upload_import_completed')}
      failedLabel={t('main_upload_import_failed')}
      interruptedReason={t('main_upload_import_interrupted')}
      note={item.cleanup_pending ? t('main_upload_import_cleanup') : null}
      testId={`${RecompilerrTestTags.MAIN_SHELL_IMPORT_PREFIX}${item.id}`}
      hideTestId={`${RecompilerrTestTags.MAIN_SHELL_IMPORT_HIDE_PREFIX}${item.id}`}
      onHide={onHide}
    >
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
    </CloudTaskRow>
  );
}
