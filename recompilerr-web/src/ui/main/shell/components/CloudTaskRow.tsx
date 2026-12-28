import type { ReactNode } from 'react';
import type { CloudImport } from '../../../../data/model/CloudImport';
import { ApiError } from '../../../../data/remote/ApiError';
import { useErrorMessage } from '../../../../i18n/useErrorMessage';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { ProgressBar } from '../../../components/ProgressBar';

/** What the server does with a file of the cloud: an import or an export. */
export function CloudTaskRow({
  task,
  completedLabel,
  failedLabel,
  interruptedReason,
  note,
  testId,
  hideTestId,
  onHide,
  children,
}: {
  task: Pick<CloudImport, 'file_name' | 'size_bytes' | 'status' | 'step' | 'error'>;
  completedLabel: string;
  failedLabel: string;
  interruptedReason: string;
  /** After the reason of a failure. */
  note?: string | null;
  testId: string;
  hideTestId?: string;
  onHide?: () => void;
  children?: ReactNode;
}) {
  const { t } = useI18n();
  const describeError = useErrorMessage();
  const isRunning = task.status === 'running';
  const isFailed = task.status === 'failed' || task.status === 'interrupted';

  const reason = !isFailed
    ? null
    : task.status === 'interrupted' || !task.error
      ? interruptedReason
      : describeError(
          new ApiError(400, task.error.error, task.error.code, undefined, task.error.params),
        );

  return (
    <li className="cloud-import" data-status={task.status} data-testid={testId}>
      <div className="od-row-top" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <AppIcon
          name={isRunning ? 'cloud' : isFailed ? 'alertCircle' : 'checkCircle'}
          size="16px"
        />
        <div className="od-field od-fill" style={{ '--od-gap': '2px', minWidth: 0 } as React.CSSProperties}>
          <span className="t-body od-truncate" title={task.file_name}>
            {task.file_name}
          </span>
          <span className="t-caption">
            {isRunning
              ? t(`main_upload_import_step_${task.step}`)
              : isFailed
                ? failedLabel
                : completedLabel}
            {isRunning && task.size_bytes ? ` · ${FormatHelper.formatBytes(task.size_bytes)}` : null}
          </span>
        </div>
        {onHide ? (
          <AppButton
            variant="ghost"
            size="sm"
            icon="x"
            iconSize="14px"
            aria-label={t('main_upload_import_hide_aria', { file: task.file_name })}
            style={{ minHeight: '30px', padding: '0 6px' }}
            data-testid={hideTestId}
            onClick={onHide}
          />
        ) : null}
      </div>
      {isRunning ? (
        <ProgressBar value={0} indeterminate ariaLabel={task.file_name} />
      ) : reason ? (
        <span className="t-caption cloud-import__reason">
          {reason}
          {note ? ` ${note}` : null}
        </span>
      ) : null}
      {children}
    </li>
  );
}
