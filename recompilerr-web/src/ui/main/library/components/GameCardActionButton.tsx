import type { Game } from '../../../../data/model/Game';
import { useI18n } from '../../../../i18n/useI18n';
import { ClientOsHelper } from '../../../../util/ClientOsHelper';
import { FormatHelper } from '../../../../util/FormatHelper';
import { isWaitingForUpload } from '../../../../util/isWaitingForUpload';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';

export function GameCardActionButton({
  game,
  isAdmin,
  compact = false,
  canExportCloud = false,
  isExportingCloud = false,
  isBusy = false,
  onOpen,
  onDownload,
  onExportCloud,
  onRecompile,
}: {
  game: Game;
  isAdmin: boolean;
  compact?: boolean;
  canExportCloud?: boolean;
  isExportingCloud?: boolean;
  isBusy?: boolean;
  onOpen: (gameId: string) => void;
  onDownload: (game: Game) => void;
  onExportCloud?: (game: Game) => void;
  onRecompile: (game: Game) => void;
}) {
  const { t } = useI18n();
  const preferredOs = ClientOsHelper.resolvePreferredOs(game);
  const matchingBuild = ClientOsHelper.findBuildForOs(game, preferredOs);
  const sizeBytes =
    matchingBuild?.size_bytes || game.latest_build_size_bytes || game.builds?.[0]?.size_bytes || 0;
  const sizeLabel = sizeBytes > 0 ? FormatHelper.formatBytes(sizeBytes) : '—';
  const osLabel = t(`common_os_${preferredOs}`);
  const downloadLabel = t('main_library_download_for_os', { os: osLabel });
  const downloadAria = t('main_library_download_for_os_aria', {
    title: game.title,
    os: osLabel,
  });

  if (game.has_build) {
    const downloadButton = (
      <AppButton
        variant="download"
        size={compact ? 'sm' : 'md'}
        fullWidth={!compact}
        className={compact ? undefined : 'app-btn--card-download'}
        icon={preferredOs}
        iconSize="14px"
        aria-label={downloadAria}
        title={downloadLabel}
        data-testid={`${RecompilerrTestTags.MAIN_LIBRARY_GAME_ACTION_PREFIX}${game.id}`}
        onClick={() => onDownload(game)}
      >
        {compact ? (
          <>
            <span>{t('common_download')}</span>
            <span className="app-btn__meta od-nowrap">{sizeLabel}</span>
          </>
        ) : (
          <span className="app-btn__stack">
            <span className="app-btn__label">{downloadLabel}</span>
            <span className="app-btn__meta od-nowrap">{sizeLabel}</span>
          </span>
        )}
      </AppButton>
    );

    if (canExportCloud && onExportCloud) {
      return (
        <div
          className="od-row"
          style={
            {
              '--od-gap': '6px',
              width: compact ? 'auto' : '100%',
              alignItems: compact ? 'center' : 'stretch',
            } as React.CSSProperties
          }
        >
          <div className="od-fill">{downloadButton}</div>
          <AppButton
            variant="secondary"
            size={compact ? 'sm' : 'md'}
            icon="cloud"
            iconSize="15px"
            loading={isExportingCloud}
            aria-label={t('main_library_export_cloud_aria', { title: game.title, os: osLabel })}
            title={t('main_library_export_cloud_os_title', { os: osLabel })}
            data-testid={`${RecompilerrTestTags.MAIN_LIBRARY_GAME_EXPORT_PREFIX}${game.id}`}
            onClick={() => onExportCloud(game)}
          />
        </div>
      );
    }

    return downloadButton;
  }

  if (['recompiling', 'searching', 'preparing', 'queued'].includes(game.status)) {
    return (
      <AppButton
        variant="secondary"
        size={compact ? 'sm' : 'md'}
        fullWidth={!compact}
        icon="terminal"
        iconSize="14px"
        onClick={() => onOpen(game.id)}
      >
        <span>{t('main_library_view_progress')}</span>
      </AppButton>
    );
  }

  // A finished build that waits for its upload must not be built again
  if (game.status === 'failed' && isAdmin && !isWaitingForUpload(game)) {
    return (
      <AppButton
        variant="secondary"
        size={compact ? 'sm' : 'md'}
        fullWidth={!compact}
        icon="refresh"
        iconSize="14px"
        loading={isBusy}
        data-testid={`${RecompilerrTestTags.MAIN_LIBRARY_GAME_ACTION_PREFIX}${game.id}`}
        onClick={() => onRecompile(game)}
      >
        <span>{t('common_retry')}</span>
      </AppButton>
    );
  }

  if (game.status === 'uncompiled' && isAdmin) {
    return (
      <AppButton
        variant="secondary"
        size={compact ? 'sm' : 'md'}
        fullWidth={!compact}
        icon="sparkles"
        iconSize="14px"
        loading={isBusy}
        data-testid={`${RecompilerrTestTags.MAIN_LIBRARY_GAME_ACTION_PREFIX}${game.id}`}
        onClick={() => onRecompile(game)}
      >
        <span>{t('main_library_recompile')}</span>
      </AppButton>
    );
  }

  return (
    <AppButton
      variant="secondary"
      size={compact ? 'sm' : 'md'}
      fullWidth={!compact}
      onClick={() => onOpen(game.id)}
    >
      <span>{t('main_library_view_detail')}</span>
    </AppButton>
  );
}
