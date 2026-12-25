import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { LoadingRegion } from '../../../components/LoadingRegion';
import { SkeletonRow } from '../../../components/SkeletonRow';

export function LibrarySkeletonList() {
  const { t } = useI18n();

  return (
    <LoadingRegion
      label={t('main_library_loading_aria')}
      className="games-list"
      testId={RecompilerrTestTags.MAIN_LIBRARY_LIST_SKELETON}
    >
      {Array.from({ length: 6 }).map((_, index) => (
        <SkeletonRow key={index} />
      ))}
    </LoadingRegion>
  );
}
