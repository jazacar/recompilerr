import { SkeletonBlock } from './SkeletonBlock';

/** Same grid as a row of the library list. */
export function SkeletonRow() {
  return (
    <div className="game-row">
      <div className="game-row__thumb">
        <SkeletonBlock height="100%" radius="0" />
      </div>
      <div className="od-stack">
        <SkeletonBlock width="60%" height="18px" />
        <SkeletonBlock width="85%" height="13px" />
      </div>
      <div className="game-row__hide-sm">
        <SkeletonBlock width="84px" height="24px" radius="var(--radius-pill)" />
      </div>
      <div className="game-row__hide-sm">
        <SkeletonBlock width="92px" height="22px" radius="var(--radius-pill)" />
      </div>
      <SkeletonBlock width="112px" height="34px" radius="var(--radius-control)" />
      <div className="game-row__hide-sm">
        <SkeletonBlock width="32px" height="32px" radius="var(--radius-control)" />
      </div>
    </div>
  );
}
