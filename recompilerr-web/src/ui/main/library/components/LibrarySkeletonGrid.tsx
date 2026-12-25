import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { LoadingRegion } from '../../../components/LoadingRegion';
import { SkeletonCard } from '../../../components/SkeletonCard';

export function LibrarySkeletonGrid() {
  const { t } = useI18n();

  return (
    <LoadingRegion
      label={t('main_library_loading_aria')}
      className="games-grid"
      testId={RecompilerrTestTags.MAIN_LIBRARY_GRID_SKELETON}
    >
      {Array.from({ length: 8 }).map((_, index) => (
        <SkeletonCard key={index} />
      ))}
    </LoadingRegion>
  );
}
