import type { LibrarySort } from '../../../../data/model/LibrarySort';
import type { LibraryViewMode } from '../../../../data/model/LibraryViewMode';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

export function LibraryToolbar({
  searchQuery,
  sort,
  viewMode,
  onSearchChange,
  onSortChange,
  onViewModeChange,
}: {
  searchQuery: string;
  sort: LibrarySort;
  viewMode: LibraryViewMode;
  onSearchChange: (value: string) => void;
  onSortChange: (sort: LibrarySort) => void;
  onViewModeChange: (mode: LibraryViewMode) => void;
}) {
  const { t } = useI18n();

  return (
    <div className="library-toolbar">
      <div className="search-box">
        <span className="search-box__icon">
          <AppIcon name="search" size="16px" />
        </span>
        <input
          id="library-search-input"
          className="search-box__input"
          type="search"
          value={searchQuery}
          placeholder={t('main_library_search_placeholder')}
          aria-label={t('main_library_search_placeholder')}
          data-testid={RecompilerrTestTags.MAIN_LIBRARY_SEARCH_INPUT}
          onChange={(e) => onSearchChange(e.target.value)}
        />
      </div>

      <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <label className="visually-hidden" htmlFor="library-sort-select">
          {t('main_library_sort_label')}
        </label>
        <select
          id="library-sort-select"
          className="form-select"
          style={{ width: 'auto', minHeight: '40px', fontSize: '0.875rem' }}
          value={sort}
          data-testid={RecompilerrTestTags.MAIN_LIBRARY_SORT_SELECT}
          onChange={(e) => onSortChange(e.target.value as LibrarySort)}
        >
          <option value="updated">{t('main_library_sort_updated')}</option>
          <option value="alpha">{t('main_library_sort_alpha')}</option>
          <option value="status">{t('main_library_sort_status')}</option>
        </select>

        <div className="segmented" role="group" aria-label={t('main_library_view_mode_aria')}>
          <button
            type="button"
            className="segmented__btn"
            aria-pressed={viewMode === 'grid'}
            aria-label={t('main_library_view_grid')}
            data-testid={RecompilerrTestTags.MAIN_LIBRARY_VIEW_GRID_BTN}
            onClick={() => onViewModeChange('grid')}
          >
            <AppIcon name="grid" size="15px" />
          </button>
          <button
            type="button"
            className="segmented__btn"
            aria-pressed={viewMode === 'list'}
            aria-label={t('main_library_view_list')}
            data-testid={RecompilerrTestTags.MAIN_LIBRARY_VIEW_LIST_BTN}
            onClick={() => onViewModeChange('list')}
          >
            <AppIcon name="list" size="15px" />
          </button>
        </div>
      </div>
    </div>
  );
}
