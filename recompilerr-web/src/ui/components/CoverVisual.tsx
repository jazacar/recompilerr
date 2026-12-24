import type { Game } from '../../data/model/Game';
import { useI18n } from '../../i18n/useI18n';
import { ConsoleVisualMap } from '../../util/ConsoleVisualMap';
import { FormatHelper } from '../../util/FormatHelper';
import { AppIcon } from './AppIcon';

export function CoverVisual({
  game,
  compact = false,
}: {
  game: Game;
  compact?: boolean;
}) {
  const { t } = useI18n();
  const coverSrc = FormatHelper.resolveApiUrl(game.cover_url);
  const initials = game.initials || FormatHelper.computeInitials(game.title);
  const consoleVisual = ConsoleVisualMap[game.console_id] ?? ConsoleVisualMap.switch;

  if (coverSrc) {
    return (
      <img
        className="game-card__cover od-media"
        src={coverSrc}
        width={500}
        height={809}
        alt={game.title}
        loading="lazy"
      />
    );
  }

  if (compact) {
    return (
      <div className="game-row__thumb-placeholder" aria-hidden="true">
        {initials}
      </div>
    );
  }

  return (
    <div
      className="cover-placeholder"
      aria-label={`${game.title} — ${t('main_library_no_cover')}`}
    >
      <span className="cover-placeholder__console">
        <AppIcon name={consoleVisual.icon} size="14px" />
        <span>{game.console_id}</span>
      </span>
      <div className="cover-placeholder__monogram">{initials}</div>
      <span className="cover-placeholder__title od-clamp-2">{game.title}</span>
      <span className="t-mono" style={{ fontSize: '0.6875rem', color: '#94A3B8' }}>
        {game.title_id}
      </span>
    </div>
  );
}
