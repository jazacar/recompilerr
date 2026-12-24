import type { LibraryFilter } from '../../../../data/model/LibraryFilter';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';

const FILTER_OPTIONS: { id: LibraryFilter; labelKey: string }[] = [
  { id: 'all', labelKey: 'main_library_filter_all' },
  { id: 'ready', labelKey: 'main_library_filter_ready' },
  { id: 'working', labelKey: 'main_library_filter_working' },
  { id: 'update', labelKey: 'main_library_filter_update' },
  { id: 'uncompiled', labelKey: 'main_library_filter_uncompiled' },
  { id: 'error', labelKey: 'main_library_filter_error' },
];

export function LibraryFilterBar({
  activeFilter,
  onSelectFilter,
}: {
  activeFilter: LibraryFilter;
  onSelectFilter: (filter: LibraryFilter) => void;
}) {
  const { t } = useI18n();

  return (
    <div className="filter-bar">
      <div
        className="od-rail filter-chips-rail"
        role="group"
        aria-label={t('main_library_filters_aria')}
      >
        {FILTER_OPTIONS.map((option) => (
          <button
            key={option.id}
            type="button"
            className="filter-chip"
            aria-pressed={activeFilter === option.id}
            data-testid={`${RecompilerrTestTags.MAIN_LIBRARY_FILTER_CHIP_PREFIX}${option.id}`}
            onClick={() => onSelectFilter(option.id)}
          >
            {t(option.labelKey)}
          </button>
        ))}
      </div>
    </div>
  );
}
