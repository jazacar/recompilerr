import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { LoadingRegion } from '../../../components/LoadingRegion';
import { SkeletonBlock } from '../../../components/SkeletonBlock';

export function OpenCodeUsageSkeleton() {
  const { t } = useI18n();

  return (
    <LoadingRegion
      label={t('main_settings_ai_usage_loading_aria')}
      className="od-stack"
      style={{ '--od-gap': '18px' } as React.CSSProperties}
      testId={RecompilerrTestTags.MAIN_SETTINGS_AI_USAGE_SKELETON}
    >
      <div className="quota-grid">
        {Array.from({ length: 3 }).map((_, index) => (
          <div key={index} className="quota-card">
            <div className="quota-card__head">
              <SkeletonBlock width="45%" height="18px" />
              <SkeletonBlock width="64px" height="24px" radius="var(--radius-pill)" />
            </div>
            <SkeletonBlock width="55%" height="27px" />
            <SkeletonBlock height="8px" radius="var(--radius-pill)" />
            {/* In a narrow card the real text takes two lines */}
            <div className="od-cluster" style={{ '--od-gap': '0 8px' } as React.CSSProperties}>
              <SkeletonBlock width="110px" height="19px" />
              <SkeletonBlock width="110px" height="19px" />
            </div>
          </div>
        ))}
      </div>
      <div className="od-stack" style={{ '--od-gap': '10px' } as React.CSSProperties}>
        <SkeletonBlock width="180px" height="20px" />
        <div className="usage-stats-grid">
          {Array.from({ length: 5 }).map((_, index) => (
            <div key={index} className="usage-stat">
              <SkeletonBlock width="70%" height="19px" />
              <SkeletonBlock width="45%" height="23px" />
            </div>
          ))}
        </div>
      </div>
    </LoadingRegion>
  );
}
