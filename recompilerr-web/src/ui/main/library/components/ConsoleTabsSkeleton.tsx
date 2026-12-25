import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { SkeletonBlock } from '../../../components/SkeletonBlock';

/** The skeleton of the games next to it announces the loading. */
export function ConsoleTabsSkeleton() {
  return (
    <div
      className="od-rail console-tabs-rail loading-region"
      aria-hidden="true"
      data-testid={RecompilerrTestTags.MAIN_LIBRARY_TABS_SKELETON}
    >
      <SkeletonBlock width="210px" height="44px" radius="var(--radius-input)" />
      <SkeletonBlock width="170px" height="44px" radius="var(--radius-input)" />
    </div>
  );
}
