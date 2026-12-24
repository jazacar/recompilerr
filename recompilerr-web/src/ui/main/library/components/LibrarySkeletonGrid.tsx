import { useI18n } from '../../../../i18n/useI18n';
import { SkeletonCard } from '../../../components/SkeletonCard';

export function LibrarySkeletonGrid() {
  const { t } = useI18n();

  return (
    <div className="games-grid" aria-busy="true" aria-label={t('main_library_loading_aria')}>
      {Array.from({ length: 8 }).map((_, index) => (
        <SkeletonCard key={index} />
      ))}
    </div>
  );
}
