import type { ServerStatus } from '../../../../data/model/ServerStatus';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

export function ServerStatusPill({
  serverStatus,
  isAdmin,
}: {
  serverStatus: ServerStatus | null;
  isAdmin: boolean;
}) {
  const { t } = useI18n();
  const mode = serverStatus?.mode ?? 'idle';
  const cpuAssigned = serverStatus?.cpu_assigned ?? 0;
  const cpuTotal = serverStatus?.cpu_total ?? 0;
  const concurrency = serverStatus?.concurrency ?? 1;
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

  const adminLabel =
    mode === 'compiling'
      ? t('main_shell_server_compiling', { concurrency })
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
    </div>
  );
}
