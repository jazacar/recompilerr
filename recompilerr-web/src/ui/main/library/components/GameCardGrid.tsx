import type { Game } from '../../../../data/model/Game';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { isWaitingForUpload } from '../../../../util/isWaitingForUpload';
import { osLabelKey } from '../../../../util/osLabelKey';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { statusLabelKey } from '../../../../util/statusLabelKey';
import { CoverVisual } from '../../../components/CoverVisual';
import { OsBadge } from '../../../components/OsBadge';
import { ProgressBar } from '../../../components/ProgressBar';
import { StatusBadge } from '../../../components/StatusBadge';
import { GameAdminMenu } from './GameAdminMenu';
import { GameCardActionButton } from './GameCardActionButton';

export function GameCardGrid({
  game,
  isAdmin,
  canExportCloud = false,
  isExportingCloud = false,
  isBusy = false,
  onOpen,
  onDownload,
  onExportCloud,
  onSearch,
  onRecompile,
  onDelete,
}: {
  game: Game;
  isAdmin: boolean;
  canExportCloud?: boolean;
  isExportingCloud?: boolean;
  isBusy?: boolean;
  onOpen: (gameId: string) => void;
  onDownload: (game: Game) => void;
  onExportCloud?: (game: Game) => void;
  onSearch: (game: Game) => void;
  onRecompile: (game: Game, force?: boolean) => void;
  onDelete: (game: Game) => void;
}) {
  const { t, lang } = useI18n();
  const hasProgress = game.status === 'recompiling' && !game.build_activity?.indeterminate;
  const isWorking = ['recompiling', 'searching', 'preparing'].includes(game.status);
  const activeTarget =
    game.status === 'recompiling' ? (game.build_activity?.target_os ?? null) : null;
  const activeTargetLabel = activeTarget
    ? `${t(osLabelKey(activeTarget))}${
        game.build_activity?.target_total &&
        game.build_activity.target_total > 1 &&
        game.build_activity.target_index
          ? ` (${game.build_activity.target_index}/${game.build_activity.target_total})`
          : ''
      }`
    : null;
  const liveLabel = activeTargetLabel
    ? hasProgress
      ? t('main_library_compiling_target', { os: activeTargetLabel, progress: game.progress })
      : t('main_library_compiling_target_indeterminate', { os: activeTargetLabel })
    : hasProgress
      ? t('main_library_compiling_pct', { progress: game.progress })
      : `${t(`common_status_${game.status}`)}...`;
  const metaLabel = game.latest_build_at
    ? `${game.repo?.version ? `${game.repo.version} · ` : ''}${FormatHelper.formatDateTime(game.latest_build_at, lang)}`
    : t(statusLabelKey(game));

  return (
    <article
      className={`game-card ${isWorking ? 'game-card--working' : ''}`}
      data-testid={`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}${game.id}`}
    >
      <div className="game-card__media">
        <button
          type="button"
          className="game-card__media-btn"
          aria-label={game.title}
          onClick={() => onOpen(game.id)}
        >
          <CoverVisual game={game} />
        </button>

        <div className="game-card__cover-badge">
          <StatusBadge status={game.status} isWaitingForUpload={isWaitingForUpload(game)} overlay />
        </div>

        {isAdmin ? (
          <div className="game-card__menu-wrap">
            <GameAdminMenu
              isBusy={isBusy}
              game={game}
              onSearch={onSearch}
              onRecompile={onRecompile}
              onOpen={onOpen}
              onDelete={onDelete}
            />
          </div>
        ) : null}

        {isWorking ? (
          <div className="game-card__live-bar">
            <span className="game-card__live-label od-truncate">{liveLabel}</span>
            <ProgressBar
              value={game.progress}
              indeterminate={!hasProgress}
              ariaLabel={liveLabel}
            />
          </div>
        ) : null}
      </div>

      <div className="game-card__body">
        <h3 className="game-card__title">
          <button
            type="button"
            className="game-card__title-btn od-clamp-2"
            onClick={() => onOpen(game.id)}
          >
            {game.title}
          </button>
        </h3>
        <div className="game-card__os-row">
          <OsBadge osReady={game.os_ready} pendingUploads={game.pending_uploads} />
        </div>
        <div className="game-card__meta od-truncate">{metaLabel}</div>
        <div className="game-card__footer">
          <GameCardActionButton
            game={game}
            isAdmin={isAdmin}
            canExportCloud={canExportCloud}
            isExportingCloud={isExportingCloud}
            isBusy={isBusy}
            onOpen={onOpen}
            onDownload={onDownload}
            onExportCloud={onExportCloud}
            onRecompile={onRecompile}
          />
        </div>
      </div>
    </article>
  );
}
