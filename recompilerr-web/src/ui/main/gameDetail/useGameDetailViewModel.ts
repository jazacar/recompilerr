import { useCallback, useEffect, useRef, useState } from 'react';
import type { Game } from '../../../data/model/Game';
import type { GameBuildArtifact } from '../../../data/model/GameBuildArtifact';
import type { GpuVendor } from '../../../data/model/GpuVendor';
import type { RecompileRequest } from '../../../data/model/RecompileRequest';
import type { TargetOsId } from '../../../data/model/TargetOsId';
import { ApiError } from '../../../data/remote/ApiError';
import type { RequestOptions } from '../../../data/remote/RequestOptions';
import { useAppContainer } from '../../../di/useAppContainer';
import { useErrorMessage } from '../../../i18n/useErrorMessage';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { ClientOsHelper } from '../../../util/ClientOsHelper';
import { openDownload } from '../../../util/openDownload';
import { osLabelKey } from '../../../util/osLabelKey';
import { useCloudExports } from '../../app/useCloudExports';
import { usePendingActions } from '../../app/usePendingActions';
import { useRequestOrder } from '../../app/useRequestOrder';
import { useSession } from '../../app/useSession';
import { useStorageMode } from '../../app/useStorageMode';
import { useToast } from '../../components/useToast';
import type { GameBuildAction } from './GameBuildAction';
import type { GameDetailState } from './GameDetailState';

const TAG = 'useGameDetailViewModel';

export function useGameDetailViewModel(gameId: string, onDeleted: () => void) {
  const { gameRepository } = useAppContainer();
  const { isAdmin, subscribeEvents } = useSession();
  const { scope: storageScope } = useStorageMode();
  const { exportBuild } = useCloudExports();
  const { showToast } = useToast();
  const { t } = useI18n();
  const errorMessage = useErrorMessage();
  const { pendingAction, run } = usePendingActions();
  const startRequest = useRequestOrder();

  const [state, setState] = useState<GameDetailState>({
    isLoading: true,
    game: null,
    buildMetrics: null,
    errorMessage: null,
    logsExpanded: true,
    logsErrorsOnly: false,
    editModalOpen: false,
    consoles: [],
    isSavingEdit: false,
    isFetchingOnlineCover: false,
    deleteConfirmOpen: false,
    isDeleting: false,
    cancelBuildConfirmOpen: false,
    isCancellingBuild: false,
    needsUserAiSetup: false,
  });

  /** The last event of the open game: it can be newer than the answer of a load in flight. */
  const liveGameRef = useRef<Game | null>(null);
  const openGameIdRef = useRef(gameId);
  openGameIdRef.current = gameId;

  const loadGame = useCallback(async (options?: RequestOptions) => {
    AppLogger.debug(TAG, `loadGame - fetching gameId=${gameId}`);
    const isCurrent = startRequest('game');
    liveGameRef.current = null;
    if (!options?.background) {
      setState((prev) => ({
        ...prev,
        isLoading: true,
        // A reload of the same game keeps the CPU use until the next sample
        buildMetrics: isAdmin && prev.buildMetrics?.game_id === gameId ? prev.buildMetrics : null,
        errorMessage: null,
      }));
    }
    try {
      const loaded = await gameRepository.getGame(gameId, options);
      if (!isCurrent()) return;
      const game = liveGameRef.current ?? loaded;
      setState((prev) => ({
        ...prev,
        isLoading: false,
        errorMessage: null,
        game,
        buildMetrics:
          isAdmin && game.status === 'recompiling' && prev.buildMetrics?.game_id === game.id
            ? prev.buildMetrics
            : null,
      }));
    } catch (err) {
      if (!isCurrent()) return;
      AppLogger.error(TAG, `loadGame - failed gameId=${gameId}`, err);
      const isGone = err instanceof ApiError && err.status === 404;
      setState((prev) =>
        // The user did not ask for a background load, so the game on the screen stays
        options?.background && !prev.isLoading && !isGone
          ? prev
          : {
              ...prev,
              isLoading: false,
              game: null,
              buildMetrics: null,
              errorMessage: errorMessage(err),
            },
      );
    }
  }, [errorMessage, gameId, gameRepository, isAdmin, startRequest]);

  // Reset console toggles when navigating to a different game
  useEffect(() => {
    setState((prev) =>
      prev.logsExpanded && !prev.logsErrorsOnly
        ? prev
        : { ...prev, logsExpanded: true, logsErrorsOnly: false },
    );
  }, [gameId]);

  // The game is not available while the server works with another storage
  useEffect(() => {
    void loadGame();
  }, [loadGame, storageScope]);

  useEffect(() => {
    return subscribeEvents((event) => {
      if (event.type === 'game_updated' && event.payload.id === gameId) {
        liveGameRef.current = event.payload;
        setState((prev) => ({
          ...prev,
          game: event.payload,
          buildMetrics: event.payload.status === 'recompiling' ? prev.buildMetrics : null,
        }));
      } else if (event.type === 'game_deleted' && event.payload.id === gameId) {
        onDeleted();
      } else if (event.type === 'build_metrics' && isAdmin && event.payload.game_id === gameId) {
        setState((prev) => {
          if (prev.game && prev.game.status !== 'recompiling') {
            return prev.buildMetrics ? { ...prev, buildMetrics: null } : prev;
          }
          return { ...prev, buildMetrics: event.payload };
        });
      } else if (event.type === 'reconnected') {
        void loadGame({ background: true });
      }
    });
  }, [gameId, isAdmin, loadGame, onDeleted, subscribeEvents]);

  const downloadBuild = useCallback(
    async (artifactId?: string, targetOs?: TargetOsId, gpuVendor?: GpuVendor) => {
      if (!state.game) return;
      const resolvedOs = targetOs ?? ClientOsHelper.resolvePreferredOs(state.game);
      AppLogger.debug(
        TAG,
        `downloadBuild - gameId=${state.game.id} os=${resolvedOs} gpu=${gpuVendor ?? 'any'} artifactId=${artifactId ?? 'latest'}`,
      );
      try {
        openDownload(
          await gameRepository.createDownloadUrl(state.game.id, resolvedOs, artifactId, gpuVendor),
        );
        showToast(t('main_library_toast_download_started', { title: state.game.title }), 'success');
      } catch (err) {
        AppLogger.error(TAG, 'downloadBuild - failed', err);
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, gameRepository, showToast, state.game, t],
  );

  const exportToCloud = useCallback(
    async (artifactId?: string, targetOs?: TargetOsId, gpuVendor?: GpuVendor) => {
      if (!state.game) return;
      const resolvedOs = targetOs ?? ClientOsHelper.resolvePreferredOs(state.game);
      AppLogger.debug(
        TAG,
        `exportToCloud - gameId=${state.game.id} os=${resolvedOs} gpu=${gpuVendor ?? 'any'} artifactId=${artifactId ?? 'latest'}`,
      );
      await exportBuild(state.game.id, resolvedOs, artifactId, gpuVendor);
    },
    [exportBuild, state.game],
  );

  const triggerSearch = useCallback(async () => {
    if (!state.game) return;
    AppLogger.debug(TAG, `triggerSearch - gameId=${state.game.id}`);
    setState((prev) => ({ ...prev, needsUserAiSetup: false }));
    try {
      const updated = await gameRepository.searchGame(state.game.id);
      setState((prev) => ({ ...prev, game: updated }));
      showToast(t('main_library_toast_search_started', { title: updated.title }), 'info');
    } catch (err) {
      AppLogger.error(TAG, 'triggerSearch - failed', err);
      if (err instanceof ApiError && err.code === 'user_ai_not_configured') {
        setState((prev) => ({ ...prev, needsUserAiSetup: true }));
      }
      showToast(errorMessage(err), 'error');
    }
  }, [errorMessage, gameRepository, showToast, state.game, t]);

  const refreshProjects = useCallback(async () => {
    if (!state.game) return;
    AppLogger.debug(TAG, `refreshProjects - gameId=${state.game.id}`);
    try {
      const updated = await gameRepository.refreshGameProjects(state.game.id);
      setState((prev) => ({ ...prev, game: updated }));
      showToast(t('main_game_detail_toast_upstream_refreshed'), 'success');
    } catch (err) {
      AppLogger.error(TAG, 'refreshProjects - failed', err);
      showToast(errorMessage(err), 'error');
    }
  }, [errorMessage, gameRepository, showToast, state.game, t]);

  const triggerRecompile = useCallback(
    async (request: Omit<RecompileRequest, 'force'> = {}) => {
      if (!state.game) return;
      AppLogger.debug(
        TAG,
        `triggerRecompile - gameId=${state.game.id} request=${JSON.stringify(request)}`,
      );
      setState((prev) => ({ ...prev, needsUserAiSetup: false }));
      try {
        const updated = await gameRepository.recompileGame(state.game.id, {
          ...request,
          force: true,
        });
        setState((prev) => ({ ...prev, game: updated }));
        showToast(t('main_library_toast_recompile_started', { title: updated.title }), 'info');
      } catch (err) {
        AppLogger.error(TAG, 'triggerRecompile - failed', err);
        if (err instanceof ApiError && err.code === 'user_ai_not_configured') {
          setState((prev) => ({ ...prev, needsUserAiSetup: true }));
        }
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, gameRepository, showToast, state.game, t],
  );

  const openCancelBuildConfirm = useCallback(() => {
    setState((prev) => ({ ...prev, cancelBuildConfirmOpen: true }));
  }, []);

  const closeCancelBuildConfirm = useCallback(() => {
    setState((prev) => ({ ...prev, cancelBuildConfirmOpen: false }));
  }, []);

  const confirmCancelBuild = useCallback(async () => {
    if (!state.game) return;
    AppLogger.debug(TAG, `confirmCancelBuild - gameId=${state.game.id}`);
    setState((prev) => ({ ...prev, isCancellingBuild: true }));
    try {
      const updated = await gameRepository.cancelBuild(state.game.id);
      setState((prev) => ({
        ...prev,
        game: updated,
        buildMetrics: updated.status === 'recompiling' ? prev.buildMetrics : null,
      }));
      showToast(t('main_game_detail_toast_build_cancelled', { title: updated.title }), 'warning');
    } catch (err) {
      AppLogger.error(TAG, 'confirmCancelBuild - failed', err);
      showToast(errorMessage(err), 'error');
    } finally {
      setState((prev) => ({ ...prev, isCancellingBuild: false, cancelBuildConfirmOpen: false }));
    }
  }, [errorMessage, gameRepository, showToast, state.game, t]);

  const toggleLogsExpanded = useCallback(() => {
    setState((prev) => ({ ...prev, logsExpanded: !prev.logsExpanded }));
  }, []);

  const toggleLogsErrorsOnly = useCallback(() => {
    setState((prev) => ({ ...prev, logsErrorsOnly: !prev.logsErrorsOnly }));
  }, []);

  const copyLogs = useCallback(() => {
    const logs = state.game?.logs ?? [];
    const text = logs.map((line) => `${line.ts} ${line.msg}`).join('\n');
    try {
      void navigator.clipboard?.writeText(text);
    } catch {
      // Clipboard API unavailable
    }
    showToast(t('main_game_detail_logs_copied'), 'success');
  }, [showToast, state.game?.logs, t]);

  const downloadFullLog = useCallback(async () => {
    if (!state.game) return;
    AppLogger.debug(TAG, `downloadFullLog - gameId=${state.game.id}`);
    try {
      const [latest] = await gameRepository.getBuildLogs(state.game.id);
      if (latest) {
        openDownload(await gameRepository.createBuildLogUrl(state.game.id, latest.id));
      } else {
        showToast(t('main_game_detail_full_log_empty'), 'info');
      }
    } catch (err) {
      AppLogger.error(TAG, 'downloadFullLog - failed', err);
      showToast(errorMessage(err), 'error');
    }
  }, [errorMessage, gameRepository, showToast, state.game, t]);

  const openEditModal = useCallback(() => {
    setState((prev) => ({ ...prev, editModalOpen: true }));
    gameRepository
      .listConsoles()
      .then((consoles) => setState((prev) => ({ ...prev, consoles })))
      // Without them, the form does not offer the change
      .catch((err) => AppLogger.error(TAG, 'openEditModal - listConsoles failed', err));
  }, [gameRepository]);

  const closeEditModal = useCallback(() => {
    setState((prev) => ({ ...prev, editModalOpen: false }));
  }, []);

  const saveEdit = useCallback(
    async ({
      title,
      coverFile,
      clearCover,
      newConsoleId,
      searchAgain,
    }: {
      title: string;
      coverFile: File | null;
      clearCover: boolean;
      newConsoleId: string | null;
      searchAgain: boolean;
    }) => {
      if (!state.game) return;
      AppLogger.debug(TAG, `saveEdit - gameId=${state.game.id} clearCover=${clearCover}`);
      setState((prev) => ({ ...prev, isSavingEdit: true }));
      try {
        let updated = state.game;
        const titleTrimmed = title.trim();
        if ((titleTrimmed && titleTrimmed !== state.game.title) || clearCover || newConsoleId) {
          updated = await gameRepository.updateGame(state.game.id, {
            title: titleTrimmed || undefined,
            clear_cover: clearCover ? true : undefined,
            console_id: newConsoleId ?? undefined,
          });
          if (newConsoleId && updated.console_id !== newConsoleId) {
            setState((prev) => ({ ...prev, game: updated, isSavingEdit: false }));
            showToast(t('main_game_detail_edit_console_unsupported'), 'error');
            return;
          }
        }
        if (coverFile) {
          updated = await gameRepository.uploadGameCover(state.game.id, coverFile);
        }
        setState((prev) => ({
          ...prev,
          game: updated,
          isSavingEdit: false,
          editModalOpen: false,
        }));
        showToast(
          coverFile ? t('main_game_detail_toast_cover_updated') : t('main_game_detail_toast_updated'),
          'success',
        );
        if (newConsoleId && searchAgain) {
          void run('build', 'search' satisfies GameBuildAction, triggerSearch);
        }
      } catch (err) {
        AppLogger.error(TAG, 'saveEdit - failed', err);
        setState((prev) => ({ ...prev, isSavingEdit: false }));
        showToast(errorMessage(err), 'error');
      }
    },
    [errorMessage, gameRepository, run, showToast, state.game, t, triggerSearch],
  );

  const fetchOnlineCover = useCallback(async () => {
    if (!state.game) return;
    AppLogger.debug(TAG, `fetchOnlineCover - gameId=${state.game.id}`);
    setState((prev) => ({ ...prev, isFetchingOnlineCover: true }));
    try {
      const updated = await gameRepository.fetchOnlineCover(state.game.id);
      setState((prev) => ({ ...prev, game: updated, isFetchingOnlineCover: false }));
      showToast(t('main_game_detail_toast_cover_fetched'), 'success');
    } catch (err) {
      AppLogger.error(TAG, 'fetchOnlineCover - failed', err);
      setState((prev) => ({ ...prev, isFetchingOnlineCover: false }));
      showToast(errorMessage(err), 'error');
    }
  }, [errorMessage, gameRepository, showToast, state.game, t]);

  const retryUploads = useCallback(async () => {
    if (!state.game) return;
    try {
      const updated = await gameRepository.retryPendingUploads(state.game.id);
      setState((prev) => ({ ...prev, game: updated }));
      showToast(t('main_pending_upload_toast_retry'), 'info');
    } catch (err) {
      AppLogger.error(TAG, 'retryUploads - failed', err);
      showToast(errorMessage(err), 'error');
      // It can have been uploaded meanwhile
      void loadGame({ background: true });
    }
  }, [errorMessage, gameRepository, loadGame, showToast, state.game, t]);

  const deleteUpload = useCallback(
    async (uploadId: string) => {
      if (!state.game) return;
      try {
        const updated = await gameRepository.deletePendingUpload(state.game.id, uploadId);
        setState((prev) => ({ ...prev, game: updated }));
        showToast(t('main_pending_upload_toast_deleted'), 'warning');
      } catch (err) {
        AppLogger.error(TAG, 'deleteUpload - failed', err);
        showToast(errorMessage(err), 'error');
        // If its upload ended before, the build stays
        void loadGame({ background: true });
      }
    },
    [errorMessage, gameRepository, loadGame, showToast, state.game, t],
  );

  const deleteBuild = useCallback(
    async ({ id, target_os, version }: GameBuildArtifact) => {
      if (!state.game) return;
      AppLogger.debug(TAG, `deleteBuild - gameId=${state.game.id} buildId=${id}`);
      const reload = () => {
        if (openGameIdRef.current === gameId) void loadGame({ background: true });
      };
      const isCurrent = startRequest('game');
      try {
        const updated = await gameRepository.deleteBuild(state.game.id, id);
        if (isCurrent()) {
          setState((prev) => (prev.game?.id === updated.id ? { ...prev, game: updated } : prev));
        } else {
          // Another deletion or load started meanwhile, and any of the answers can be the older one
          reload();
        }
        showToast(
          t('main_game_detail_toast_build_deleted', { os: t(osLabelKey(target_os)), version }),
          'success',
        );
      } catch (err) {
        AppLogger.error(TAG, 'deleteBuild - failed', err);
        if (err instanceof ApiError && err.code === 'build_not_found') {
          showToast(t('main_game_detail_delete_build_gone'), 'info');
        } else {
          showToast(errorMessage(err), 'error');
        }
        // Its builds or its status are not the ones on the screen
        reload();
      }
    },
    [errorMessage, gameId, gameRepository, loadGame, showToast, startRequest, state.game, t],
  );

  const openDeleteConfirm = useCallback(() => {
    setState((prev) => ({ ...prev, deleteConfirmOpen: true }));
  }, []);

  const closeDeleteConfirm = useCallback(() => {
    setState((prev) => ({ ...prev, deleteConfirmOpen: false }));
  }, []);

  const confirmDelete = useCallback(async () => {
    if (!state.game) return;
    const deletedTitle = state.game.title;
    AppLogger.debug(TAG, `confirmDelete - gameId=${state.game.id}`);
    setState((prev) => ({ ...prev, isDeleting: true }));
    try {
      await gameRepository.deleteGame(state.game.id);
      showToast(t('main_library_toast_deleted', { title: deletedTitle }), 'warning');
      onDeleted();
    } catch (err) {
      AppLogger.error(TAG, 'confirmDelete - failed', err);
      setState((prev) => ({ ...prev, isDeleting: false, deleteConfirmOpen: false }));
      showToast(errorMessage(err), 'error');
    }
  }, [errorMessage, gameRepository, onDeleted, showToast, state.game, t]);

  return {
    state,
    buildAction: pendingAction('build') as GameBuildAction | undefined,
    isExportingLatest: pendingAction('export:latest') !== undefined,
    isExportingArtifact: (artifactId: string) =>
      pendingAction(`export:${artifactId}`) !== undefined,
    isDeletingBuild: (buildId: string) => pendingAction(`delete-build:${buildId}`) !== undefined,
    deleteBuild: (build: GameBuildArtifact) =>
      run(`delete-build:${build.id}`, 'delete', () => deleteBuild(build)),
    isRetryingUploads: pendingAction('uploads') === 'retry',
    isDeletingUpload: pendingAction('uploads') === 'delete',
    retryUploads: () => run('uploads', 'retry', retryUploads),
    deleteUpload: (uploadId: string) => run('uploads', 'delete', () => deleteUpload(uploadId)),
    isOpeningFullLog: pendingAction('full-log') !== undefined,
    isRefreshingProjects: pendingAction('upstream-refresh') !== undefined,
    reload: loadGame,
    downloadBuild: (artifactId?: string, targetOs?: TargetOsId, gpuVendor?: GpuVendor) =>
      run(`download:${artifactId ?? 'latest'}`, 'download', () =>
        downloadBuild(artifactId, targetOs, gpuVendor),
      ),
    exportToCloud: (artifactId?: string, targetOs?: TargetOsId, gpuVendor?: GpuVendor) =>
      run(`export:${artifactId ?? 'latest'}`, 'export', () =>
        exportToCloud(artifactId, targetOs, gpuVendor),
      ),
    triggerSearch: () => run('build', 'search' satisfies GameBuildAction, triggerSearch),
    refreshProjects: () => run('upstream-refresh', 'refresh', refreshProjects),
    triggerRecompile: (request: Omit<RecompileRequest, 'force'> = {}) => {
      const action: GameBuildAction = request.targets
        ? 'target'
        : request.only_missing
          ? 'missing'
          : 'recompile';
      return run('build', action, () => triggerRecompile(request));
    },
    toggleLogsExpanded,
    toggleLogsErrorsOnly,
    copyLogs,
    downloadFullLog: () => run('full-log', 'open', downloadFullLog),
    openEditModal,
    closeEditModal,
    saveEdit: (params: Parameters<typeof saveEdit>[0]) =>
      run('edit', 'save', () => saveEdit(params)),
    fetchOnlineCover: () => run('cover', 'fetch', fetchOnlineCover),
    openDeleteConfirm,
    closeDeleteConfirm,
    confirmDelete: () => run('delete', 'delete', confirmDelete),
    openCancelBuildConfirm,
    closeCancelBuildConfirm,
    confirmCancelBuild: () => run('cancel-build', 'cancel', confirmCancelBuild),
  };
}
