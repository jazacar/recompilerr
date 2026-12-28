import { useNavigate } from 'react-router-dom';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { RecompilerrTestTags } from '../../../util/RecompilerrTestTags';
import { useSession } from '../../app/useSession';
import { useStorageMode } from '../../app/useStorageMode';
import { useUpload } from '../../app/useUpload';
import { AppButton } from '../../components/AppButton';
import { ConfirmDialog } from '../../components/ConfirmDialog';
import { EmptyState } from '../../components/EmptyState';
import { MainRoute } from '../route/MainRoute';
import { ConsoleTabsBar } from './components/ConsoleTabsBar';
import { GameCardGrid } from './components/GameCardGrid';
import { GameRowList } from './components/GameRowList';
import { LibraryFilterBar } from './components/LibraryFilterBar';
import { LibrarySkeletonGrid } from './components/LibrarySkeletonGrid';
import { LibrarySkeletonList } from './components/LibrarySkeletonList';
import { LibraryToolbar } from './components/LibraryToolbar';
import { useLibraryViewModel } from './useLibraryViewModel';

const TAG = 'LibraryScreen';

export function LibraryScreen() {
  AppLogger.trace(TAG, 'LibraryScreen - rendering library');
  const { isAdmin } = useSession();
  const { isCloud } = useStorageMode();
  const { openModal } = useUpload();
  const { t } = useI18n();
  const navigate = useNavigate();
  const vm = useLibraryViewModel();

  const selectedConsoleName =
    vm.state.consoles.find((c) => c.id === vm.state.selectedConsole)?.name ||
    vm.state.selectedConsole;

  const handleOpenGame = (gameId: string) => {
    navigate(MainRoute.gameDetailPath(gameId));
  };

  return (
    <div data-testid={RecompilerrTestTags.MAIN_LIBRARY_SCREEN}>
      <ConsoleTabsBar
        consoles={vm.state.consoles}
        isLoading={vm.state.isLoading}
        selectedConsole={vm.state.selectedConsole}
        consoleCounts={vm.consoleCounts}
        isAdmin={isAdmin}
        onSelectConsole={vm.selectConsole}
        onOpenUpload={openModal}
      />

      <LibraryToolbar
        searchQuery={vm.state.searchQuery}
        sort={vm.state.sort}
        viewMode={vm.state.viewMode}
        onSearchChange={vm.setSearchQuery}
        onSortChange={vm.setSort}
        onViewModeChange={vm.setViewMode}
      />

      <LibraryFilterBar activeFilter={vm.state.filter} onSelectFilter={vm.setFilter} />

      {vm.state.errorMessage ? (
        <EmptyState
          icon="alertCircle"
          title={t('main_library_error_load')}
          description={vm.state.errorMessage}
          testId={RecompilerrTestTags.MAIN_LIBRARY_EMPTY_STATE}
          action={
            <AppButton variant="secondary" icon="refresh" onClick={() => void vm.reload()}>
              <span>{t('common_retry')}</span>
            </AppButton>
          }
        />
      ) : vm.state.isLoading ? (
        vm.state.viewMode === 'grid' ? (
          <LibrarySkeletonGrid />
        ) : (
          <LibrarySkeletonList />
        )
      ) : vm.gamesInConsoleCount === 0 ? (
        isAdmin ? (
          <EmptyState
            icon="gamepad"
            title={t('main_library_empty_admin_title')}
            description={t('main_library_empty_admin_desc')}
            testId={RecompilerrTestTags.MAIN_LIBRARY_EMPTY_STATE}
            action={
              <AppButton variant="primary" size="lg" icon="plus" iconSize="18px" onClick={openModal}>
                <span>{t('main_library_empty_admin_cta')}</span>
              </AppButton>
            }
          />
        ) : (
          <EmptyState
            icon="gamepad"
            title={t('main_library_empty_user_title')}
            description={t('main_library_empty_user_desc')}
            testId={RecompilerrTestTags.MAIN_LIBRARY_EMPTY_STATE}
          />
        )
      ) : vm.filteredGames.length === 0 ? (
        <EmptyState
          icon="search"
          title={t('main_library_empty_filter_title')}
          description={t('main_library_empty_filter_desc')}
          testId={RecompilerrTestTags.MAIN_LIBRARY_EMPTY_STATE}
          action={
            <AppButton variant="secondary" onClick={vm.clearFilters}>
              <span>{t('main_library_clear_filters')}</span>
            </AppButton>
          }
        />
      ) : vm.state.viewMode === 'grid' ? (
        <div className="games-grid" data-testid={RecompilerrTestTags.MAIN_LIBRARY_GAMES_GRID}>
          {vm.filteredGames.map((game) => (
            <GameCardGrid
              key={game.id}
              game={game}
              isAdmin={isAdmin}
              canExportCloud={isCloud}
              isExportingCloud={vm.isExportingGame(game.id)}
              isBusy={vm.isGameBusy(game.id)}
              onOpen={handleOpenGame}
              onDownload={(g) => void vm.downloadGame(g)}
              onExportCloud={(g) => void vm.exportGameToCloud(g)}
              onSearch={(g) => void vm.searchGame(g)}
              onRecompile={(g, force) => void vm.recompileGame(g, force)}
              onDelete={vm.requestDeleteGame}
            />
          ))}
        </div>
      ) : (
        <div className="games-list" data-testid={RecompilerrTestTags.MAIN_LIBRARY_GAMES_LIST}>
          {vm.filteredGames.map((game) => (
            <GameRowList
              key={game.id}
              game={game}
              consoleName={selectedConsoleName}
              isAdmin={isAdmin}
              canExportCloud={isCloud}
              isExportingCloud={vm.isExportingGame(game.id)}
              isBusy={vm.isGameBusy(game.id)}
              onOpen={handleOpenGame}
              onDownload={(g) => void vm.downloadGame(g)}
              onExportCloud={(g) => void vm.exportGameToCloud(g)}
              onSearch={(g) => void vm.searchGame(g)}
              onRecompile={(g, force) => void vm.recompileGame(g, force)}
              onDelete={vm.requestDeleteGame}
            />
          ))}
        </div>
      )}

      <ConfirmDialog
        open={vm.state.pendingDeleteGame !== null}
        title={t('main_library_delete_confirm_title', {
          title: vm.state.pendingDeleteGame?.title ?? '',
        })}
        message={t('main_library_delete_confirm_desc')}
        confirmLabel={t('common_delete')}
        loading={vm.isDeleting}
        onCancel={vm.dismissDeleteGame}
        onConfirm={() => void vm.confirmDeleteGame()}
      />
    </div>
  );
}
