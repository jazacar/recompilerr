import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { useStorageMode } from '../../../app/useStorageMode';
import { useUpload } from '../../../app/useUpload';
import { AppButton } from '../../../components/AppButton';
import { ProgressBar } from '../../../components/ProgressBar';

export function UploadFloatingWidget() {
  const { activeUpload, pauseUpload, resumeUpload, expandUpload, cancelUpload } = useUpload();
  const { isCloud, providerName } = useStorageMode();
  const { t } = useI18n();

  if (!activeUpload || !activeUpload.minimized) {
    return null;
  }

  const pct =
    activeUpload.total_bytes > 0
      ? Math.min(100, Math.round((activeUpload.uploaded_bytes / activeUpload.total_bytes) * 100))
      : 0;

  return (
    <aside
      className="upload-widget"
      aria-label={t('main_upload_widget_aria')}
      data-testid={RecompilerrTestTags.MAIN_SHELL_UPLOAD_WIDGET}
    >
      <div className="upload-widget__top">
        <div className="od-field od-fill" style={{ '--od-gap': '2px' } as React.CSSProperties}>
          <span className="t-title od-truncate" style={{ fontSize: '0.875rem' }}>
            {activeUpload.file_name}
          </span>
          <span className="t-caption">
            {activeUpload.completing
              ? t(isCloud ? 'main_upload_completing_cloud' : 'main_upload_completing', {
                  provider: providerName,
                })
              : activeUpload.paused
                ? t('main_upload_widget_paused')
                : t('main_upload_widget_uploading', {
                    console: activeUpload.console_id,
                    speed: FormatHelper.formatSpeed(activeUpload.speed_bytes_per_sec),
                  })}
          </span>
        </div>
        <div className="od-row" style={{ '--od-gap': '4px' } as React.CSSProperties}>
          <AppButton
            variant="ghost"
            size="sm"
            icon={activeUpload.paused ? 'play' : 'pause'}
            iconSize="14px"
            aria-label={activeUpload.paused ? t('common_resume') : t('common_pause')}
            style={{ minHeight: '30px', padding: '0 6px' }}
            disabled={activeUpload.completing || activeUpload.canceling}
            onClick={activeUpload.paused ? resumeUpload : pauseUpload}
          />
          <AppButton
            variant="ghost"
            size="sm"
            icon="maximize"
            iconSize="14px"
            aria-label={t('main_upload_widget_expand_aria')}
            style={{ minHeight: '30px', padding: '0 6px' }}
            onClick={expandUpload}
          />
          <AppButton
            variant="ghost"
            size="sm"
            icon="x"
            iconSize="14px"
            aria-label={t('common_cancel')}
            style={{ minHeight: '30px', padding: '0 6px' }}
            disabled={activeUpload.completing}
            loading={activeUpload.canceling}
            onClick={() => void cancelUpload()}
          />
        </div>
      </div>

      <ProgressBar
        value={pct}
        indeterminate={activeUpload.completing}
        ariaLabel={activeUpload.file_name}
      />

      <div className="upload-widget__stats">
        <span className="od-nowrap">
          {`${FormatHelper.formatBytes(activeUpload.uploaded_bytes)} / ${FormatHelper.formatBytes(activeUpload.total_bytes)} · ${pct}%`}
        </span>
        <span className="od-nowrap">
          {activeUpload.completing
            ? null
            : activeUpload.paused
              ? t('main_upload_paused')
              : FormatHelper.formatEta(activeUpload.eta_seconds)}
        </span>
      </div>
    </aside>
  );
}
