import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { LoadingRegion } from '../../../components/LoadingRegion';
import { SkeletonBlock } from '../../../components/SkeletonBlock';

// Like the real ones, so that they wrap into the same rows on a small screen
const ACTION_WIDTHS = ['143px', '144px', '142px', '92px'];
const BADGE_WIDTHS = ['132px', '174px', '125px'];

export function GameDetailSkeleton({ isAdmin }: { isAdmin: boolean }) {
  const { t } = useI18n();

  return (
    <LoadingRegion
      label={t('main_game_detail_loading_aria')}
      testId={RecompilerrTestTags.MAIN_GAME_DETAIL_SKELETON}
    >
      <div className="detail-hero">
        <div className="detail-hero__content">
          <div className="detail-hero__topbar">
            <SkeletonBlock width="93px" height="34px" radius="var(--radius-control)" />
            {isAdmin ? (
              <div className="od-cluster">
                {ACTION_WIDTHS.map((width) => (
                  <SkeletonBlock
                    key={width}
                    width={width}
                    height="34px"
                    radius="var(--radius-control)"
                  />
                ))}
              </div>
            ) : null}
          </div>
          <div className="detail-hero__grid">
            <div className="detail-hero__poster">
              <SkeletonBlock height="100%" radius="0" />
            </div>
            <div className="od-stack" style={{ '--od-gap': '12px' } as React.CSSProperties}>
              <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
                {BADGE_WIDTHS.map((width) => (
                  <SkeletonBlock
                    key={width}
                    width={width}
                    height="29px"
                    radius="var(--radius-pill)"
                  />
                ))}
              </div>
              <SkeletonBlock width="60%" height="41px" />
              <div className="download-hero-box">
                <SkeletonBlock width="70%" height="48px" radius="var(--radius-input)" />
                <SkeletonBlock width="50%" height="40px" />
              </div>
            </div>
          </div>
        </div>
      </div>

      <div className="detail-sections">
        <div className="od-stack" style={{ '--od-gap': '24px' } as React.CSSProperties}>
          <div className="panel-card opencode-card">
            <SkeletonBlock width="45%" height="26px" />
            <div className="opencode-repo-grid">
              <SkeletonBlock height="98px" radius="var(--radius-card)" />
              <SkeletonBlock height="98px" radius="var(--radius-card)" />
            </div>
            <SkeletonBlock width="80%" height="48px" />
          </div>
          <div
            className="panel-card od-stack"
            style={{ '--od-gap': '16px' } as React.CSSProperties}
          >
            <SkeletonBlock width="40%" height="26px" />
            <div className="pipeline-stepper">
              {Array.from({ length: 6 }).map((_, index) => (
                <SkeletonBlock key={index} height="62px" radius="var(--radius-input)" />
              ))}
            </div>
            <SkeletonBlock height="120px" radius="var(--radius-input)" />
          </div>
        </div>
        <div className="panel-card od-stack" style={{ '--od-gap': '14px' } as React.CSSProperties}>
          <SkeletonBlock width="50%" height="26px" />
          <SkeletonBlock height="72px" radius="var(--radius-input)" />
          <SkeletonBlock height="72px" radius="var(--radius-input)" />
        </div>
      </div>
    </LoadingRegion>
  );
}
