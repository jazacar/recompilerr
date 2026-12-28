import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { Game } from '../../../data/model/Game';
import type { GameStatus } from '../../../data/model/GameStatus';
import type { LibraryFilter } from '../../../data/model/LibraryFilter';
import type { LibrarySort } from '../../../data/model/LibrarySort';
import type { LibraryViewMode } from '../../../data/model/LibraryViewMode';
import type { RequestOptions } from '../../../data/remote/RequestOptions';
import { useAppContainer } from '../../../di/useAppContainer';
import { useErrorMessage } from '../../../i18n/useErrorMessage';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { ClientOsHelper } from '../../../util/ClientOsHelper';
import { openDownload } from '../../../util/openDownload';
import { usePendingActions } from '../../app/usePendingActions';
import { useSession } from '../../app/useSession';
import { useStorageMode } from '../../app/useStorageMode';
import { useUpload } from '../../app/useUpload';
import { useToast } from '../../components/useToast';
import type { LibraryState } from './LibraryState';

const TAG = 'useLibraryViewModel';

const STATUS_ORDER: Record<GameStatus, number> = {
  recompiling: 0,
  update_available: 1,
  ready: 2,
  preparing: 3,
  searching: 4,
  queued: 5,
  failed: 6,
  uncompiled: 7,
  no_project_found: 8,
};

export function useLibraryViewModel() {
  const { gameRepository } = useAppContainer();
  const { subscribeEvents } = useSession();
  const { scope: storageScope } = useStorageMode();
  const { subscribeUploadCompleted } = useUpload();
  const { showToast } = useToast();
  const { t } = useI18n();
  const errorMessage = useErrorMessage();
  const { pendingAction, run } = usePendingActions();

  const [state, setState] = useState<LibraryState>({
    isLoading: true,
    errorMessage: null,
    consoles: [],
    games: [],
    selectedConsole: 'switch',
    searchQuery: '',
    filter: 'all',
    sort: 'updated',
    viewMode: 'grid',
    pendingDeleteGame: null,
  });

  const lastLoadRef = useRef(0);
  /** Games of the events since the last load started, or null if deleted: its answer can be older. */
  const liveGamesRef = useRef(new Map<string, Game | null>());

  const loadData = useCallback(async (options?: RequestOptions) => {
    const load = ++lastLoadRef.current;
    const liveGames = new Map<string, Game | null>();
    liveGamesRef.current = liveGames;
    AppLogger.debug(TAG, 'loadData - fetching consoles and games');
    if (!options?.background) {
      setState((prev) => ({ ...prev, isLoading: true, errorMessage: null }));
    }
    try {
      const [consoles, loadedGames] = await Promise.all([
        gameRepository.listConsoles(options),
        gameRepository.listGames(undefined, options),
      ]);
      if (load !== lastLoadRef.current) return;
      const loadedIds = new Set(loadedGames.map((g) => g.id));
      const games = [
        ...[...liveGames.values()].filter((g) => g !== null && !loadedIds.has(g.id)),
        ...loadedGames.map((g) => (liveGames.has(g.id) ? liveGames.get(g.id) : g)),
      ].filter((g) => g != null);
      setState((prev) => {
        const hasSelected = consoles.some((c) => c.id === prev.selectedConsole);
        const defaultConsole = hasSelected
          ? prev.selectedConsole
          : consoles[0]?.id || 'switch';
        return {
          ...prev,
          isLoading: false,
          errorMessage: null,
          consoles,
          games,
          selectedConsole: defaultConsole,
        };
      });
    } catch (err) {
      if (load !== lastLoadRef.current) return;
      AppLogger.error(TAG, 'loadData - failed', err);
      setState((prev) =>
        // The user did not ask for a background load, so the games on the screen stay
        options?.background && !prev.isLoading
          ? prev
          : { ...prev, isLoading: false, errorMessage: errorMessage(err) },
      );
    }
  }, [errorMessage, gameRepository]);

  // The server shows the games of one storage at a time
  useEffect(() => {
    setState((prev) => ({ ...prev, pendingDeleteGame: null }));
    void loadData();
  }, [loadData, storageScope]);

  useEffect(() => {
    return subscribeEvents((event) => {
      if (event.type === 'game_updated') {
        const updated = event.payload;
        liveGamesRef.current.set(updated.id, updated);
        setState((prev) => {
          const exists = prev.games.some((g) => g.id === updated.id);
          const nextGames = exists
            ? prev.games.map((g) => (g.id === updated.id ? updated : g))
            : [updated, ...prev.games];
          return { ...prev, games: nextGames };
        });
      } else if (event.type === 'game_deleted') {
        const deletedId = event.payload.id;
        liveGamesRef.current.set(deletedId, null);
        setState((prev) => ({
          ...prev,
          games: prev.games.filter((g) => g.id !== deletedId),
        }));
      } else if (event.type === 'reconnected') {
        void loadData({ background: true });
      }
    });
  }, [loadData, subscribeEvents]);

  useEffect(() => {
    return subscribeUploadCompleted((createdGame) => {
      setState((prev) => {
        const exists = prev.games.some((g) => g.id === createdGame.id);
        const nextGames = exists
          ? prev.games.map((g) => (g.id === createdGame.id ? createdGame : g))
          : [createdGame, ...prev.games];
        return { ...prev, games: nextGames };
      });
    });
  }, [subscribeUploadCompleted]);

  const selectConsole = useCallback((consoleId: string) => {
    AppLogger.debug(TAG, `selectConsole - consoleId=${consoleId}`);
    setState((prev) => ({
      ...prev,
      selectedConsole: consoleId,
      filter: 'all',
      searchQuery: '',
    }));
  }, []);

  const setSearchQuery = useCallback((searchQuery: string) => {
    setState((prev) => ({ ...prev, searchQuery }));
  }, []);

  const setFilter = useCallback((filter: LibraryFilter) => {
    setState((prev) => ({ ...prev, filter }));
  }, []);

  const setSort = useCallback((sort: LibrarySort) => {
    setState((prev) => ({ ...prev, sort }));
  }, []);

  const setViewMode = useCallback((viewMode: LibraryViewMode) => {
    setState((prev) => ({ ...prev, viewMode }));
  }, []);

  const clearFilters = useCallback(() => {
    setState((prev) => ({ ...prev, filter: 'all', searchQuery: '' }));
  }, []);

  const downloadGame = useCallback(
    async (game: Game) => {
      const targetOs = ClientOsHelper.resolvePreferredOs(game);
      AppLogger.debug(TAG, `downloadGame - gameId=${game.id} os=${targetOs}`);
      try {
        openDownload(await gameRepository.createDownloadUrl(game.id, targetOs));
        showToast(t('main_library_toast_download_started', { title: game.title }), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'downloadGame - failed', err);
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, gameRepository, showToast, t],
  );

  const exportGameToCloud = useCallback(
    async (game: Game) => {
      const targetOs = ClientOsHelper.resolvePreferredOs(game);
      AppLogger.debug(TAG, `exportGameToCloud - gameId=${game.id} os=${targetOs}`);
      try {
        const res = await gameRepository.exportBuildToCloud(game.id, targetOs);
        const toastKey = res.encrypted_aes256
          ? 'main_game_detail_toast_export_cloud_ok'
          : 'main_game_detail_toast_export_cloud_plain_ok';
        showToast(t(toastKey, { file: res.file_name }), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'exportGameToCloud - failed', err);
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, gameRepository, showToast, t],
  );

  const searchGame = useCallback(
    async (game: Game) => {
      AppLogger.debug(TAG, `searchGame - gameId=${game.id}`);
      try {
        const updated = await gameRepository.searchGame(game.id);
        setState((prev) => ({
          ...prev,
          games: prev.games.map((g) => (g.id === updated.id ? updated : g)),
        }));
        showToast(t('main_library_toast_search_started', { title: game.title }), 'info');
      } catch (err) {
        AppLogger.error(TAG, 'searchGame - failed', err);
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, gameRepository, showToast, t],
  );

  const recompileGame = useCallback(
    async (game: Game, force = false) => {
      AppLogger.debug(TAG, `recompileGame - gameId=${game.id} force=${force}`);
      try {
        const updated = await gameRepository.recompileGame(game.id, { force });
        setState((prev) => ({
          ...prev,
          games: prev.games.map((g) => (g.id === updated.id ? updated : g)),
        }));
        showToast(t('main_library_toast_recompile_started', { title: game.title }), 'info');
      } catch (err) {
        AppLogger.error(TAG, 'recompileGame - failed', err);
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, gameRepository, showToast, t],
  );

  const requestDeleteGame = useCallback((game: Game) => {
    setState((prev) => ({ ...prev, pendingDeleteGame: game }));
  }, []);

  const dismissDeleteGame = useCallback(() => {
    setState((prev) => ({ ...prev, pendingDeleteGame: null }));
  }, []);

  const confirmDeleteGame = useCallback(async () => {
    const target = state.pendingDeleteGame;
    if (!target) return;
    AppLogger.debug(TAG, `confirmDeleteGame - gameId=${target.id}`);
    try {
      await gameRepository.deleteGame(target.id);
      setState((prev) => ({
        ...prev,
        games: prev.games.filter((g) => g.id !== target.id),
        // The dialog can be open for another game by now
        pendingDeleteGame: prev.pendingDeleteGame?.id === target.id ? null : prev.pendingDeleteGame,
      }));
      showToast(t('main_library_toast_deleted', { title: target.title }), 'warning');
    } catch (err) {
      AppLogger.error(TAG, 'confirmDeleteGame - failed', err);
      showToast(errorMessage(err), 'error');
    }
  }, [errorMessage, gameRepository, showToast, state.pendingDeleteGame, t]);

  const gamesInConsole = useMemo(
    () => state.games.filter((g) => g.console_id === state.selectedConsole),
    [state.games, state.selectedConsole],
  );

  const filteredGames = useMemo(() => {
    const query = state.searchQuery.trim().toLowerCase();
    let list = gamesInConsole;

    if (query) {
      list = list.filter(
        (g) =>
          g.title.toLowerCase().includes(query) ||
          g.title_id.toLowerCase().includes(query),
      );
    }

    if (state.filter === 'ready') {
      list = list.filter((g) => g.status === 'ready');
    } else if (state.filter === 'working') {
      list = list.filter((g) =>
        ['searching', 'preparing', 'queued', 'recompiling'].includes(g.status),
      );
    } else if (state.filter === 'update') {
      list = list.filter((g) => g.status === 'update_available');
    } else if (state.filter === 'uncompiled') {
      list = list.filter((g) => ['uncompiled', 'no_project_found'].includes(g.status));
    } else if (state.filter === 'error') {
      list = list.filter((g) => g.status === 'failed');
    }

    return [...list].sort((a, b) => {
      if (state.sort === 'alpha') return a.title.localeCompare(b.title);
      if (state.sort === 'status') {
        return (STATUS_ORDER[a.status] ?? 99) - (STATUS_ORDER[b.status] ?? 99);
      }
      return (b.updated_at || '').localeCompare(a.updated_at || '');
    });
  }, [gamesInConsole, state.searchQuery, state.filter, state.sort]);

  const consoleCounts = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const game of state.games) {
      counts[game.console_id] = (counts[game.console_id] || 0) + 1;
    }
    return counts;
  }, [state.games]);

  return {
    state,
    gamesInConsoleCount: gamesInConsole.length,
    filteredGames,
    consoleCounts,
    reload: loadData,
    selectConsole,
    setSearchQuery,
    setFilter,
    setSort,
    setViewMode,
    clearFilters,
    downloadGame: (game: Game) => run(`download:${game.id}`, 'download', () => downloadGame(game)),
    isGameBusy: (gameId: string) => pendingAction(gameId) !== undefined,
    isExportingGame: (gameId: string) => pendingAction(`export:${gameId}`) !== undefined,
    isDeleting: pendingAction(`delete:${state.pendingDeleteGame?.id}`) !== undefined,
    exportGameToCloud: (game: Game) =>
      run(`export:${game.id}`, 'export', () => exportGameToCloud(game)),
    searchGame: (game: Game) => run(game.id, 'search', () => searchGame(game)),
    recompileGame: (game: Game, force?: boolean) =>
      run(game.id, 'recompile', () => recompileGame(game, force)),
    requestDeleteGame,
    dismissDeleteGame,
    confirmDeleteGame: () =>
      run(`delete:${state.pendingDeleteGame?.id}`, 'delete', confirmDeleteGame),
  };
}
