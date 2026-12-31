import type { Game } from '../../../../data/model/Game';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { isWaitingForUpload } from '../../../../util/isWaitingForUpload';
import { osLabelKey } from '../../../../util/osLabelKey';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { statusLabelKey } from '../../../../util/statusLabelKey';
import { AppIcon } from '../../../components/AppIcon';
import { CoverVisual } from '../../../components/CoverVisual';
import { OsBadge } from '../../../components/OsBadge';
import { ProgressBar } from '../../../components/ProgressBar';
import { StatusBadge } from '../../../components/StatusBadge';
import { GameAdminMenu } from './GameAdminMenu';
import { GameCardActionButton } from './GameCardActionButton';

export function GameRowList({
  game,
  consoleName,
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
  consoleName: string;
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
  const metaLabel = game.latest_build_at
    ? `${game.repo?.version ? `${game.repo.version} · ` : ''}${FormatHelper.formatDateTime(game.latest_build_at, lang)}`
    : t(statusLabelKey(game));

  return (
    <article
      className="game-row"
      data-testid={`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}${game.id}`}
    >
      <button
        type="button"
        className="game-row__thumb"
        aria-label={game.title}
        onClick={() => onOpen(game.id)}
      >
        <CoverVisual game={game} compact />
      </button>

      <div className="od-field" style={{ '--od-gap': '3px' } as React.CSSProperties}>
        <button
          type="button"
          className="game-card__title-btn t-title od-truncate"
          onClick={() => onOpen(game.id)}
        >
          {game.title}
        </button>
        <span className="t-caption od-truncate">
          {consoleName}
          {' · '}
          <span className="t-mono">{game.title_id}</span>
          {' · '}
          {metaLabel}
        </span>
        {isWorking ? (
          <div style={{ maxWidth: '220px', marginTop: '4px' }}>
            {activeTarget && activeTargetLabel ? (
              <span
                className="t-caption od-row"
                style={{ '--od-gap': '4px', marginBottom: '2px' } as React.CSSProperties}
              >
                <AppIcon name={activeTarget} size="12px" />
                <span>{t('main_game_detail_build_target', { os: activeTargetLabel })}</span>
              </span>
            ) : null}
            <ProgressBar
              value={game.progress}
              indeterminate={!hasProgress}
              ariaLabel={game.title}
            />
          </div>
        ) : null}
      </div>

      <div className="game-row__hide-sm">
        <StatusBadge status={game.status} isWaitingForUpload={isWaitingForUpload(game)} />
      </div>

      <div className="game-row__hide-sm">
        <OsBadge osReady={game.os_ready} pendingUploads={game.pending_uploads} />
      </div>

      <div>
        <GameCardActionButton
          game={game}
          isAdmin={isAdmin}
          compact
          canExportCloud={canExportCloud}
          isExportingCloud={isExportingCloud}
          isBusy={isBusy}
          onOpen={onOpen}
          onDownload={onDownload}
          onExportCloud={onExportCloud}
          onRecompile={onRecompile}
        />
      </div>

      {isAdmin ? (
        <div className="game-row__hide-sm" style={{ position: 'relative' }}>
          <GameAdminMenu
            isBusy={isBusy}
            game={game}
            onSearch={onSearch}
            onRecompile={onRecompile}
            onOpen={onOpen}
            onDelete={onDelete}
          />
        </div>
      ) : (
        <div className="game-row__hide-sm" />
      )}
    </article>
  );
}
