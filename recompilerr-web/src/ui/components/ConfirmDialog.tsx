import { useI18n } from '../../i18n/useI18n';
import { RecompilerrTestTags } from '../../util/RecompilerrTestTags';
import { AppButton } from './AppButton';
import { AppDialog } from './AppDialog';

export function ConfirmDialog({
  open,
  title,
  message,
  confirmLabel,
  loading = false,
  onCancel,
  onConfirm,
}: {
  open: boolean;
  title: string;
  message: string;
  confirmLabel?: string;
  loading?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useI18n();

  return (
    <AppDialog
      open={open}
      title={title}
      closedby={loading ? 'none' : 'closerequest'}
      size="sm"
      showCloseButton={false}
      onClose={onCancel}
      testId={RecompilerrTestTags.MODAL_CONFIRM_DIALOG}
      footer={
        <>
          <AppButton
            variant="secondary"
            autoFocus
            onClick={onCancel}
            disabled={loading}
            data-testid={RecompilerrTestTags.MODAL_CONFIRM_CANCEL}
          >
            <span>{t('common_cancel')}</span>
          </AppButton>
          <AppButton
            variant="danger"
            loading={loading}
            onClick={onConfirm}
            data-testid={RecompilerrTestTags.MODAL_CONFIRM_ACCEPT}
          >
            <span>{confirmLabel ?? t('common_confirm')}</span>
          </AppButton>
        </>
      }
    >
      <p className="t-body" style={{ color: 'var(--text-secondary)' }}>
        {message}
      </p>
    </AppDialog>
  );
}
