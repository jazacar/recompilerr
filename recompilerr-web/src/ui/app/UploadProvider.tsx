import { useCallback, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { ActiveUploadState } from '../../data/model/ActiveUploadState';
import type { Game } from '../../data/model/Game';
import { ApiError } from '../../data/remote/ApiError';
import { useAppContainer } from '../../di/useAppContainer';
import { useErrorMessage } from '../../i18n/useErrorMessage';
import { useI18n } from '../../i18n/useI18n';
import { AppLogger } from '../../util/AppLogger';
import { useToast } from '../components/useToast';
import { uploadReactContext } from './uploadReactContext';

const TAG = 'UploadProvider';
const DEFAULT_CHUNK_SIZE = 8 * 1024 * 1024;

export function UploadProvider({ children }: { children: ReactNode }) {
  const { gameRepository } = useAppContainer();
  const { showToast } = useToast();
  const { t } = useI18n();
  const errorMessage = useErrorMessage();

  const [modalOpen, setModalOpen] = useState(false);
  const [activeUpload, setActiveUpload] = useState<ActiveUploadState | null>(null);

  const uploadRef = useRef<ActiveUploadState | null>(null);
  const abortControllerRef = useRef<AbortController | null>(null);
  const pausedRef = useRef(false);
  const canceledRef = useRef(false);
  const completionListenersRef = useRef<Set<(game: Game) => void>>(new Set());

  const updateUpload = useCallback((next: ActiveUploadState | null) => {
    uploadRef.current = next;
    setActiveUpload(next);
  }, []);

  const runChunkLoop = useCallback(async () => {
    const initial = uploadRef.current;
    if (!initial) return;
    pausedRef.current = false;
    canceledRef.current = false;

    let currentOffset = initial.uploaded_bytes;
    const totalBytes = initial.total_bytes;
    const chunkSize = initial.chunk_size || DEFAULT_CHUNK_SIZE;

    while (currentOffset < totalBytes) {
      if (pausedRef.current || canceledRef.current) {
        return;
      }

      const slice = initial.file.slice(
        currentOffset,
        Math.min(totalBytes, currentOffset + chunkSize),
      );
      const controller = new AbortController();
      abortControllerRef.current = controller;
      const startedAt = performance.now();

      try {
        const updatedSession = await gameRepository.uploadChunk(
          initial.id,
          currentOffset,
          slice,
          controller.signal,
        );
        const elapsedSec = Math.max(0.05, (performance.now() - startedAt) / 1000);
        const nextOffset =
          updatedSession.uploaded_bytes > currentOffset
            ? updatedSession.uploaded_bytes
            : currentOffset + slice.size;
        const speed = slice.size / elapsedSec;
        const remainingBytes = Math.max(0, totalBytes - nextOffset);
        const etaSeconds = speed > 0 ? remainingBytes / speed : null;

        currentOffset = nextOffset;

        if (uploadRef.current && uploadRef.current.id === initial.id) {
          updateUpload({
            ...uploadRef.current,
            uploaded_bytes: currentOffset,
            speed_bytes_per_sec: speed,
            eta_seconds: etaSeconds,
            error: null,
          });
        }
      } catch (err) {
        if (pausedRef.current || canceledRef.current) {
          AppLogger.debug(TAG, 'runChunkLoop - chunk aborted due to pause or cancel');
          return;
        }
        AppLogger.error(TAG, 'runChunkLoop - chunk upload failed', err);
        const message = errorMessage(err, 'main_upload_error_failed');
        if (uploadRef.current && uploadRef.current.id === initial.id) {
          updateUpload({
            ...uploadRef.current,
            paused: true,
            error: message,
          });
        }
        showToast(message, 'error');
        return;
      } finally {
        abortControllerRef.current = null;
      }
    }

    if (pausedRef.current || canceledRef.current) return;

    if (uploadRef.current && uploadRef.current.id === initial.id) {
      updateUpload({ ...uploadRef.current, completing: true });
    }

    try {
      const createdGame = await gameRepository.completeUpload(initial.id);
      AppLogger.info(TAG, `runChunkLoop - completed upload gameId=${createdGame.id}`);
      updateUpload(null);
      setModalOpen(false);
      if (createdGame.console_warning) {
        showToast(t('main_upload_toast_console_warning', { title: createdGame.title }), 'warning');
      } else {
        showToast(t('main_upload_toast_done', { title: createdGame.title }), 'success');
      }
      completionListenersRef.current.forEach((listener) => listener(createdGame));
    } catch (err) {
      AppLogger.error(TAG, 'runChunkLoop - completeUpload failed', err);
      const message = errorMessage(err, 'main_upload_error_failed');
      if (uploadRef.current && uploadRef.current.id === initial.id) {
        updateUpload({ ...uploadRef.current, completing: false, paused: true, error: message });
      }
      showToast(message, 'error');
    }
  }, [errorMessage, gameRepository, showToast, t, updateUpload]);

  const startUpload = useCallback(
    async ({
      file,
      consoleId,
      gameName,
      autoRecompile,
    }: {
      file: File;
      consoleId: string;
      gameName: string;
      autoRecompile: boolean;
    }) => {
      AppLogger.debug(TAG, `startUpload - initiating session file=${file.name}`);
      const session = await gameRepository.createUploadSession({
        file_name: file.name,
        total_bytes: file.size,
        console_id: consoleId,
        game_name: gameName.trim() || undefined,
        auto_recompile: autoRecompile,
      });

      const nextState: ActiveUploadState = {
        id: session.id,
        file,
        file_name: session.file_name || file.name,
        game_name:
          gameName.trim() ||
          session.game_name ||
          file.name.replace(/\.zip$/i, '').replace(/[_-]+/g, ' '),
        console_id: session.console_id || consoleId,
        total_bytes: session.total_bytes || file.size,
        uploaded_bytes: session.uploaded_bytes || 0,
        chunk_size: session.chunk_size || DEFAULT_CHUNK_SIZE,
        speed_bytes_per_sec: 0,
        eta_seconds: null,
        paused: false,
        minimized: false,
        auto_recompile: autoRecompile,
        completing: false,
        canceling: false,
        error: null,
      };

      updateUpload(nextState);
      void runChunkLoop();
    },
    [gameRepository, runChunkLoop, updateUpload],
  );

  const pauseUpload = useCallback(() => {
    if (!uploadRef.current || uploadRef.current.canceling) return;
    AppLogger.debug(TAG, `pauseUpload - id=${uploadRef.current.id}`);
    pausedRef.current = true;
    abortControllerRef.current?.abort();
    updateUpload({
      ...uploadRef.current,
      paused: true,
      speed_bytes_per_sec: 0,
      eta_seconds: null,
    });
  }, [updateUpload]);

  const resumeUpload = useCallback(() => {
    if (!uploadRef.current || uploadRef.current.canceling) return;
    AppLogger.debug(TAG, `resumeUpload - id=${uploadRef.current.id}`);
    updateUpload({
      ...uploadRef.current,
      paused: false,
      error: null,
    });
    void runChunkLoop();
  }, [runChunkLoop, updateUpload]);

  const cancelUpload = useCallback(async () => {
    const current = uploadRef.current;
    if (!current || current.completing || current.canceling) return;
    AppLogger.debug(TAG, `cancelUpload - id=${current.id}`);
    canceledRef.current = true;
    abortControllerRef.current?.abort();
    updateUpload({ ...current, canceling: true });

    let toast = t('main_upload_toast_canceled');
    try {
      await gameRepository.cancelUpload(current.id);
    } catch (err) {
      AppLogger.warn(TAG, `cancelUpload - failed: ${String(err)}`);
      const code = err instanceof ApiError ? err.code : undefined;
      if (code === 'upload_already_completed') {
        // Too late: its game is in the library
        toast = errorMessage(err);
      } else if (code !== 'upload_not_found') {
        // The server still has the upload, so keep it here to cancel it again or resume it
        const message = t('main_upload_error_cancel_failed', { reason: errorMessage(err) });
        updateUpload({
          ...(uploadRef.current ?? current),
          canceling: false,
          paused: true,
          speed_bytes_per_sec: 0,
          eta_seconds: null,
          error: message,
        });
        showToast(message, 'error');
        return;
      }
    }
    updateUpload(null);
    setModalOpen(false);
    showToast(toast, 'warning');
  }, [errorMessage, gameRepository, showToast, t, updateUpload]);

  const openModal = useCallback(() => {
    if (uploadRef.current) {
      updateUpload({ ...uploadRef.current, minimized: false });
    }
    setModalOpen(true);
  }, [updateUpload]);

  const closeModal = useCallback(() => {
    if (uploadRef.current) {
      updateUpload({ ...uploadRef.current, minimized: true });
    }
    setModalOpen(false);
  }, [updateUpload]);

  const minimizeUpload = useCallback(() => {
    if (uploadRef.current) {
      updateUpload({ ...uploadRef.current, minimized: true });
    }
    setModalOpen(false);
  }, [updateUpload]);

  const expandUpload = useCallback(() => {
    if (uploadRef.current) {
      updateUpload({ ...uploadRef.current, minimized: false });
    }
    setModalOpen(true);
  }, [updateUpload]);

  const notifyGameImported = useCallback((game: Game) => {
    setModalOpen(false);
    completionListenersRef.current.forEach((listener) => listener(game));
  }, []);

  const subscribeUploadCompleted = useCallback((listener: (game: Game) => void) => {
    completionListenersRef.current.add(listener);
    return () => {
      completionListenersRef.current.delete(listener);
    };
  }, []);

  const value = useMemo(
    () => ({
      modalOpen,
      activeUpload,
      openModal,
      closeModal,
      minimizeUpload,
      expandUpload,
      startUpload,
      pauseUpload,
      resumeUpload,
      cancelUpload,
      notifyGameImported,
      subscribeUploadCompleted,
    }),
    [
      modalOpen,
      activeUpload,
      openModal,
      closeModal,
      minimizeUpload,
      expandUpload,
      startUpload,
      pauseUpload,
      resumeUpload,
      cancelUpload,
      notifyGameImported,
      subscribeUploadCompleted,
    ],
  );

  return <uploadReactContext.Provider value={value}>{children}</uploadReactContext.Provider>;
}
