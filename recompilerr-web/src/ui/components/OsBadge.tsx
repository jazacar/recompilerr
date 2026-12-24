import type { GameOsReady } from '../../data/model/GameOsReady';
import { useI18n } from '../../i18n/useI18n';
import { AppIcon } from './AppIcon';

export function OsBadge({
  osReady,
  showFuture = false,
}: {
  osReady?: GameOsReady;
  showFuture?: boolean;
}) {
  const { t } = useI18n();
  const winReady = Boolean(osReady?.windows);
  const linuxReady = Boolean(osReady?.linux);
  const steamdeckReady = Boolean(osReady?.steamdeck);
  const anyReady = winReady || linuxReady || steamdeckReady;

  return (
    <>
      {winReady || !anyReady ? (
        <span className={`os-badge ${winReady ? 'os-badge--ready' : 'os-badge--unavailable'}`}>
          <AppIcon name="windows" size="12px" />
          <span>{t('common_os_windows')}</span>
        </span>
      ) : null}
      {linuxReady ? (
        <span className="os-badge os-badge--ready">
          <AppIcon name="linux" size="12px" />
          <span>{t('common_os_linux')}</span>
        </span>
      ) : null}
      {steamdeckReady ? (
        <span className="os-badge os-badge--ready">
          <AppIcon name="steamdeck" size="12px" />
          <span>{t('common_os_steamdeck')}</span>
        </span>
      ) : null}
      {showFuture ? (
        <span className="os-badge os-badge--future">
          <AppIcon name="macos" size="12px" />
          <span>{t('common_os_macos')}</span>
        </span>
      ) : null}
    </>
  );
}
