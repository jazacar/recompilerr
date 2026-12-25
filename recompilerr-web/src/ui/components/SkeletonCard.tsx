import { SkeletonBlock } from './SkeletonBlock';

/** Same structure as a card of the library grid, so that the content takes the same space. */
export function SkeletonCard() {
  return (
    <div className="skeleton-card">
      <div className="skeleton-block skeleton-card__media" />
      <div className="game-card__body">
        <div className="game-card__title">
          <SkeletonBlock width="84%" height="1em" />
        </div>
        <div className="game-card__os-row">
          <SkeletonBlock width="92px" height="23px" radius="var(--radius-pill)" />
        </div>
        <div className="game-card__meta">
          <SkeletonBlock width="60%" height="1em" />
        </div>
        <div className="game-card__footer">
          <SkeletonBlock height="40px" radius="var(--radius-control)" />
        </div>
      </div>
    </div>
  );
}
