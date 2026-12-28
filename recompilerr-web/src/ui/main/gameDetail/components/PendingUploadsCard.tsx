import type { PendingUpload } from '../../../../data/model/PendingUpload';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';

const OS_KEYS: Record<string, 'common_os_linux' | 'common_os_steamdeck' | 'common_os_macos'> = {
  linux: 'common_os_linux',
  steamdeck: 'common_os_steamdeck',
  macos: 'common_os_macos',
};

/** The builds that are finished, but not in the cloud yet. */
export function PendingUploadsCard({
  uploads,
  isAdmin,
  isRetrying,
  onRetry,
  onDelete,
}: {
  uploads: PendingUpload[];
  isAdmin: boolean;
  isRetrying: boolean;
  onRetry: () => void;
  onDelete: (upload: PendingUpload) => void;
}) {
  const { t, lang } = useI18n();

  const stateOf = ({ next_attempt_at }: PendingUpload) =>
    next_attempt_at && Date.parse(next_attempt_at) > Date.now()
      ? t('main_pending_upload_next', { date: FormatHelper.formatDayAndTime(next_attempt_at, lang) })
      : t('main_pending_upload_now');

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '14px', marginBottom: '24px' } as React.CSSProperties}
      aria-labelledby="pending-uploads-title"
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_PENDING_UPLOADS}
    >
      <div className="od-field" style={{ '--od-gap': '4px' } as React.CSSProperties}>
        <h2 id="pending-uploads-title" className="t-h2">
          {t('main_pending_upload_title')}
        </h2>
        <p className="t-caption">{t('main_pending_upload_desc')}</p>
      </div>
      {uploads.map((upload) => (
        <div
          key={upload.id}
          className="build-history-item"
          data-testid={`${RecompilerrTestTags.MAIN_GAME_DETAIL_PENDING_UPLOAD_PREFIX}${upload.id}`}
        >
          <div className="od-field" style={{ '--od-gap': '4px' } as React.CSSProperties}>
            <span className="od-row t-title">
              <AppIcon name="cloud" size="16px" />
              <span>
                {t(OS_KEYS[upload.target_os] ?? 'common_os_windows')} · {upload.version}
              </span>
            </span>
            <span className="t-caption" role="status">
              {stateOf(upload)}
            </span>
            <span className="t-caption">
              {t('main_pending_upload_size', { size: FormatHelper.formatBytes(upload.size_bytes) })}
            </span>
            {upload.last_error ? (
              <span className="t-caption cloud-import__reason">
                {t('main_pending_upload_error', { error: upload.last_error })}
              </span>
            ) : null}
          </div>
          {isAdmin ? (
            <AppButton
              variant="danger"
              size="sm"
              icon="trash"
              iconSize="14px"
              aria-label={t('main_pending_upload_delete_aria', { file: upload.file_name })}
              data-testid={`${RecompilerrTestTags.MAIN_GAME_DETAIL_PENDING_DELETE_PREFIX}${upload.id}`}
              onClick={() => onDelete(upload)}
            >
              <span>{t('common_delete')}</span>
            </AppButton>
          ) : null}
        </div>
      ))}
      {isAdmin ? (
        <div className="od-cluster">
          <AppButton
            variant="primary"
            size="sm"
            icon="refresh"
            iconSize="14px"
            loading={isRetrying}
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_PENDING_RETRY}
            onClick={onRetry}
          >
            <span>{t('main_pending_upload_retry')}</span>
          </AppButton>
        </div>
      ) : null}
    </section>
  );
}
