import { useEffect, useState } from 'react';
import type { BuildActivity } from '../../../../data/model/BuildActivity';
import { useI18n } from '../../../../i18n/useI18n';
import { formatBuildTarget } from '../../../../util/formatBuildTarget';
import { FormatHelper } from '../../../../util/FormatHelper';
import { osLabelKey } from '../../../../util/osLabelKey';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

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

  const targetOs = activity.target_os ?? null;

  return (
    <p className="t-caption" data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_ACTIVITY}>
      {targetOs ? (
        <>
          <span
            className="od-row"
            style={{ display: 'inline-flex', '--od-gap': '4px', verticalAlign: 'middle' } as React.CSSProperties}
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_TARGET}
          >
            <AppIcon name={targetOs} size="13px" />
            <span>
              {t('main_game_detail_build_target', {
                os: formatBuildTarget(t(osLabelKey(targetOs)), activity),
              })}
            </span>
          </span>
          {' · '}
        </>
      ) : null}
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
