import { useEffect, useState } from 'react';
import type { BuildActivity } from '../../../../data/model/BuildActivity';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';

/** Current step of a running build, with clocks that advance without new data from the server. */
export function BuildActivityLine({
  activity,
  step,
}: {
  activity: BuildActivity;
  step?: string | null;
}) {
  const { t } = useI18n();
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);

  return (
    <p className="t-caption" data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_ACTIVITY}>
      {step || t('main_game_detail_phase_3')}
      {' · '}
      {t('main_game_detail_build_elapsed', {
        time: FormatHelper.formatElapsed(activity.started_at, now),
      })}
      {' · '}
      {t('main_game_detail_build_last_activity', {
        time: FormatHelper.formatElapsed(activity.last_activity_at, now),
      })}
    </p>
  );
}
