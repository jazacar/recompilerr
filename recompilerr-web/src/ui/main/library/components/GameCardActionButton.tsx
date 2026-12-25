import type { Game } from '../../../../data/model/Game';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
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
  const sizeBytes = game.latest_build_size_bytes || game.builds?.[0]?.size_bytes || 0;
  const sizeLabel = sizeBytes > 0 ? FormatHelper.formatBytes(sizeBytes) : '—';
  const primaryOsIcon = game.os_ready?.windows
    ? 'windows'
    : game.os_ready?.linux
      ? 'linux'
      : game.os_ready?.steamdeck
        ? 'steamdeck'
        : 'windows';

  if (game.has_build) {
    if (canExportCloud && onExportCloud) {
      return (
        <div className="od-row" style={{ '--od-gap': '6px', width: compact ? 'auto' : '100%' } as React.CSSProperties}>
          <div className="od-fill">
            <AppButton
              variant="download"
              size={compact ? 'sm' : 'md'}
              fullWidth={!compact}
              icon={primaryOsIcon}
              iconSize="14px"
              onClick={() => onDownload(game)}
            >
              <span>{t('common_download')}</span>
              <span className="app-btn__meta od-nowrap">{sizeLabel}</span>
            </AppButton>
          </div>
          <AppButton
            variant="secondary"
            size={compact ? 'sm' : 'md'}
            icon="cloud"
            iconSize="15px"
            loading={isExportingCloud}
            aria-label={t('main_library_export_cloud_aria', { title: game.title })}
            title={t('main_game_detail_export_cloud')}
            onClick={() => onExportCloud(game)}
          />
        </div>
      );
    }

    return (
      <AppButton
        variant="download"
        size={compact ? 'sm' : 'md'}
        fullWidth={!compact}
        icon={primaryOsIcon}
        iconSize="14px"
        onClick={() => onDownload(game)}
      >
        <span>{t('common_download')}</span>
        <span className="app-btn__meta od-nowrap">{sizeLabel}</span>
      </AppButton>
    );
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

  if (game.status === 'failed' && isAdmin) {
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
