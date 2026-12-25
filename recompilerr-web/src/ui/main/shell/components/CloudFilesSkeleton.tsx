import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { LoadingRegion } from '../../../components/LoadingRegion';
import { SkeletonBlock } from '../../../components/SkeletonBlock';

const NAME_WIDTHS = ['46%', '62%', '38%', '55%', '50%'];

export function CloudFilesSkeleton() {
  const { t } = useI18n();

  return (
    <LoadingRegion
      label={t('main_upload_cloud_loading_aria')}
      className="cloud-file-list"
      testId={RecompilerrTestTags.MODAL_UPLOAD_CLOUD_SKELETON}
    >
      {NAME_WIDTHS.map((width) => (
        <div key={width} className="cloud-file-item">
          <span className="od-row od-fill" style={{ '--od-gap': '10px' } as React.CSSProperties}>
            <SkeletonBlock width="16px" height="16px" />
            <SkeletonBlock width={width} height="1.55em" />
          </span>
          <SkeletonBlock width="56px" height="14px" />
        </div>
      ))}
    </LoadingRegion>
  );
}
