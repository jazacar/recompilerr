import type { GameOsReady } from '../../data/model/GameOsReady';
import type { PendingUpload } from '../../data/model/PendingUpload';
import { useI18n } from '../../i18n/useI18n';
import { AppIcon } from './AppIcon';

const SHOWN_OS = ['windows', 'linux', 'steamdeck'] as const;

export function OsBadge({
  osReady,
  pendingUploads = [],
  showFuture = false,
}: {
  osReady?: GameOsReady;
  /** Their platforms are shown too, but not as ready. */
  pendingUploads?: PendingUpload[];
  showFuture?: boolean;
}) {
  const { t } = useI18n();
  const known = SHOWN_OS.filter(
    (os) => osReady?.[os] || pendingUploads.some(({ target_os }) => target_os === os),
  );
  const shown = known.length > 0 ? known : (['windows'] as const);

  return (
    <>
      {shown.map((os) => (
        <span
          key={os}
          className={`os-badge ${osReady?.[os] ? 'os-badge--ready' : 'os-badge--unavailable'}`}
        >
          <AppIcon name={os} size="12px" />
          <span>{t(`common_os_${os}`)}</span>
        </span>
      ))}
      {showFuture ? (
        <span className="os-badge os-badge--future">
          <AppIcon name="macos" size="12px" />
          <span>{t('common_os_macos')}</span>
        </span>
      ) : null}
    </>
  );
}
