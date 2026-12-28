import type { GameStatus } from '../../data/model/GameStatus';
import { useI18n } from '../../i18n/useI18n';
import { GameStatusMetaMap } from '../../util/GameStatusMetaMap';
import { AppIcon } from './AppIcon';

export function StatusBadge({
  status,
  isWaitingForUpload = false,
  large = false,
  overlay = false,
}: {
  status: GameStatus;
  /** Its build is ready, but it is not in the cloud yet. */
  isWaitingForUpload?: boolean;
  large?: boolean;
  overlay?: boolean;
}) {
  const { t } = useI18n();
  const meta = isWaitingForUpload
    ? GameStatusMetaMap.queued
    : (GameStatusMetaMap[status] ?? GameStatusMetaMap.uncompiled);
  const label = t(isWaitingForUpload ? 'main_pending_upload_status' : `common_status_${status}`);

  const classes = [
    'status-badge',
    large ? 'status-badge--lg' : '',
    overlay ? 'status-badge--overlay' : '',
    meta.animated ? 'status-badge--animated' : '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <span className={classes} data-tone={meta.tone}>
      <AppIcon name={meta.icon} size={large ? '15px' : '13px'} />
      <span className="od-nowrap">{label}</span>
    </span>
  );
}
