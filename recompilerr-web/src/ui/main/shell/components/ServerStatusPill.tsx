import { Link } from 'react-router-dom';
import type { ServerStatus } from '../../../../data/model/ServerStatus';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { useStorageMode } from '../../../app/useStorageMode';
import { AppIcon } from '../../../components/AppIcon';
import { MainRoute } from '../../route/MainRoute';

export function ServerStatusPill({
  serverStatus,
  isAdmin,
}: {
  serverStatus: ServerStatus | null;
  isAdmin: boolean;
}) {
  const { t } = useI18n();
  const storage = useStorageMode();
  const mode = serverStatus?.mode ?? 'idle';
  const cpuTotal = serverStatus?.cpu_total ?? 0;
  const cpuAssigned =
    serverStatus && cpuTotal > 0
      ? Math.max(1, Math.min(serverStatus.cpu_assigned, cpuTotal))
      : 0;
  const concurrency = serverStatus?.concurrency ?? 1;
  const running = serverStatus?.active_jobs ?? 0;
  const queueCount = serverStatus?.queue_count ?? 0;
  const resumeTime = serverStatus?.quiet_resume_time || '23:00';

  if (!isAdmin) {
    const label =
      mode === 'compiling'
        ? t('main_shell_server_user_compiling')
        : t('main_shell_server_user_online');
    return (
      <div
        className="server-pill"
        data-mode={mode === 'compiling' ? 'compiling' : 'idle'}
        role="status"
        data-testid={RecompilerrTestTags.MAIN_SHELL_SERVER_PILL}
      >
        <div className="server-pill__head">
          <span className="server-pill__dot" aria-hidden="true" />
          <span className="od-truncate">{label}</span>
        </div>
      </div>
    );
  }

  const storageLabel = storage.isCloud
    ? t('main_shell_storage_cloud', { provider: storage.providerShortName })
    : t('main_shell_storage_local');
  const adminLabel =
    mode === 'compiling'
      ? t('main_shell_server_compiling', { running, concurrency })
      : mode === 'quiet'
        ? t('main_shell_server_quiet', { time: resumeTime })
        : t('main_shell_server_idle');

  return (
    <div
      className="server-pill"
      data-mode={mode}
      role="status"
      data-testid={RecompilerrTestTags.MAIN_SHELL_SERVER_PILL}
    >
      <div className="server-pill__head">
        <span className="server-pill__dot" aria-hidden="true" />
        <span className="od-truncate">{adminLabel}</span>
      </div>
      <div className="server-pill__metrics">
        <span className="od-row" style={{ '--od-gap': '5px' } as React.CSSProperties}>
          <AppIcon name="cpu" size="13px" />
          <span className="od-nowrap">
            {`${cpuAssigned}/${cpuTotal} ${t('common_cores_label')}`}
          </span>
        </span>
        <span className="od-nowrap">{`${queueCount} ${t('common_in_queue')}`}</span>
      </div>
      <Link
        to={MainRoute.settingsTabPath('storage')}
        className="server-pill__storage"
        aria-label={t('main_shell_storage_aria', { mode: storageLabel })}
        data-testid={RecompilerrTestTags.MAIN_SHELL_STORAGE_LINK}
      >
        <AppIcon name={storage.isCloud ? 'cloud' : 'hardDrive'} size="14px" />
        <span className="od-truncate od-fill">{storageLabel}</span>
        <AppIcon name="chevronRight" size="13px" />
      </Link>
    </div>
  );
}
