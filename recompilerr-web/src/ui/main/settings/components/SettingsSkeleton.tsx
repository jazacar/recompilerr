import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { LoadingRegion } from '../../../components/LoadingRegion';
import { SkeletonBlock } from '../../../components/SkeletonBlock';

const ROWS_PER_CARD = [3, 2];

export function SettingsSkeleton() {
  const { t } = useI18n();

  return (
    <LoadingRegion
      label={t('main_settings_loading_aria')}
      className="settings-panel"
      testId={RecompilerrTestTags.MAIN_SETTINGS_SKELETON}
    >
      {ROWS_PER_CARD.map((rows) => (
        <div
          key={rows}
          className="panel-card od-stack"
          style={{ '--od-gap': '18px' } as React.CSSProperties}
        >
          <div className="od-stack">
            <SkeletonBlock width="38%" height="26px" />
            <SkeletonBlock width="70%" height="14px" />
          </div>
          {Array.from({ length: rows }).map((_, index) => (
            <div key={index} className="setting-row">
              <div className="od-stack od-fill">
                <SkeletonBlock width="45%" height="18px" />
                <SkeletonBlock width="75%" height="14px" />
              </div>
              <SkeletonBlock width="92px" height="42px" radius="var(--radius-input)" />
            </div>
          ))}
        </div>
      ))}
    </LoadingRegion>
  );
}
