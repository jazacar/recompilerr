import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { CloudExport } from '../../data/model/CloudExport';
import type { CloudExportResult } from '../../data/model/CloudExportResult';
import { useAppContainer } from '../../di/useAppContainer';
import { useErrorMessage } from '../../i18n/useErrorMessage';
import { useI18n } from '../../i18n/useI18n';
import { AppLogger } from '../../util/AppLogger';
import { useToast } from '../components/useToast';
import { cloudExportsReactContext } from './cloudExportsReactContext';
import { TrackedExports } from './TrackedExports';
import type { TrackedExport } from './TrackedExports';
import { usePolling } from './usePolling';
import { useRequestOrder } from './useRequestOrder';
import { useSession } from './useSession';
import { useStorageMode } from './useStorageMode';

const TAG = 'CloudExportsProvider';
const RUNNING_INTERVAL_MS = 2_500;

/** Saves builds in the cloud. With WebDAV, it follows the ones that this browser started. */
export function CloudExportsProvider({ children }: { children: ReactNode }) {
  const { gameRepository } = useAppContainer();
  const { state } = useSession();
  const { isWebdav, cloudConnected, scope } = useStorageMode();
  const { showToast } = useToast();
  const { t } = useI18n();
  const errorMessage = useErrorMessage();
  const startRequest = useRequestOrder();
  const [tracked, setTracked] = useState(TrackedExports.load);
  const trackedRef = useRef(tracked);

  const userId = state.currentUser?.id;
  const isEnabled = userId !== undefined && isWebdav && cloudConnected;
  const owner = `${userId ?? ''}|${scope}`;
  const ownerRef = useRef(owner);
  ownerRef.current = owner;

  const update = useCallback((next: TrackedExport[]) => {
    trackedRef.current = next;
    TrackedExports.save(next);
    setTracked(next);
  }, []);

  // Another tab changed them. Without this, each tab would delete the ones of the others
  useEffect(
    () =>
      TrackedExports.subscribe((next) => {
        trackedRef.current = next;
        setTracked(next);
      }),
    [],
  );

  const isRunning = () =>
    trackedRef.current.some((one) => one.owner === ownerRef.current && one.item.status === 'running');

  const showSaved = useCallback(
    ({ file_name, encrypted_aes256 }: CloudExportResult) => {
      const key = encrypted_aes256
        ? 'main_game_detail_toast_export_cloud_ok'
        : 'main_game_detail_toast_export_cloud_plain_ok';
      showToast(t(key, { file: file_name }), 'success');
    },
    [showToast, t],
  );

  const refresh = async () => {
    // The list is only needed for the ones that did not end
    if (!isRunning()) return;
    const isCurrent = startRequest('exports');
    const asked = ownerRef.current;
    try {
      const list = await gameRepository.listCloudExports({ background: true });
      if (!isCurrent() || ownerRef.current !== asked) return;
      const ended: CloudExport[] = [];
      update(
        trackedRef.current.map((one) => {
          if (one.owner !== asked || one.item.status !== 'running') return one;
          const found = list.find(({ id }) => id === one.item.id);
          if (found?.status === 'running') return { ...one, item: found };
          // The server restarted. It can have ended before, while this page was closed
          const item: CloudExport = found ?? {
            ...one.item,
            status: 'interrupted',
            finished_at: new Date().toISOString(),
          };
          ended.push(item);
          return { owner: one.owner, item };
        }),
      );
      ended.forEach(({ result }) => result && showSaved(result));
    } catch (err) {
      AppLogger.warn(TAG, `refresh - failed: ${String(err)}`);
    }
  };

  const wake = usePolling(refresh, {
    isEnabled,
    restartKey: owner,
    getDelay: () => (isRunning() ? RUNNING_INTERVAL_MS : null),
  });

  const start = useCallback(
    async (gameId: string, os?: string, artifactId?: string, gpu?: string): Promise<boolean> => {
      AppLogger.debug(TAG, `start - gameId=${gameId} os=${os} artifactId=${artifactId ?? 'latest'} gpu=${gpu ?? 'any'}`);
      const asked = ownerRef.current;
      try {
        const res = await gameRepository.exportBuildToCloud(gameId, os, artifactId, isWebdav, gpu);
        if (!('status' in res)) {
          showSaved(res);
          return true;
        }
        startRequest('exports'); // a list on its way does not have it yet
        // The same build again joins the export that is running
        const others = trackedRef.current.filter(({ item }) => item.id !== res.id);
        update([{ owner: asked, item: res }, ...others]);
        if (res.result) showSaved(res.result);
        else if (res.status === 'running') showToast(t('main_export_toast_started'), 'info');
        wake();
        return true;
      } catch (err) {
        AppLogger.error(TAG, 'start - failed', err);
        showToast(errorMessage(err), 'error');
        return false;
      }
    },
    [errorMessage, gameRepository, isWebdav, showSaved, showToast, startRequest, t, update, wake],
  );

  const exportBuild = useCallback(
    async (gameId: string, os?: string, artifactId?: string, gpu?: string) => {
      await start(gameId, os, artifactId, gpu);
    },
    [start],
  );

  const retryExport = useCallback(
    async ({ id, game_id, artifact_id }: CloudExport) => {
      if (await start(game_id, undefined, artifact_id)) {
        update(trackedRef.current.filter(({ item }) => item.id !== id));
      }
    },
    [start, update],
  );

  const hideExport = useCallback(
    ({ id, status }: CloudExport) =>
      update(
        status === 'running'
          ? trackedRef.current.map((one) => (one.item.id === id ? { ...one, isHidden: true } : one))
          : trackedRef.current.filter(({ item }) => item.id !== id),
      ),
    [update],
  );

  const value = useMemo(
    () => {
      const own = isEnabled ? tracked.filter((one) => one.owner === owner) : [];
      return {
        exports: own.filter(({ isHidden }) => !isHidden).map(({ item }) => item),
        isRunning: own.some(({ item }) => item.status === 'running'),
        exportBuild,
        retryExport,
        hideExport,
      };
    },
    [exportBuild, hideExport, isEnabled, owner, retryExport, tracked],
  );

  return (
    <cloudExportsReactContext.Provider value={value}>{children}</cloudExportsReactContext.Provider>
  );
}
