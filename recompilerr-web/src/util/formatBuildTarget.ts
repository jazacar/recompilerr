import type { BuildActivity } from '../data/model/BuildActivity';

/** Appends `(index/total)` to a localized platform label during multi-platform builds. */
export function formatBuildTarget(label: string, activity?: BuildActivity | null): string {
  if (activity?.target_total && activity.target_total > 1 && activity.target_index) {
    return `${label} (${activity.target_index}/${activity.target_total})`;
  }
  return label;
}
