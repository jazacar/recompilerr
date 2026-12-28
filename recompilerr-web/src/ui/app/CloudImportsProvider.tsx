import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { CloudImport } from '../../data/model/CloudImport';
import { useAppContainer } from '../../di/useAppContainer';
import { useI18n } from '../../i18n/useI18n';
import { AppLogger } from '../../util/AppLogger';
import { useToast } from '../components/useToast';
import { cloudImportsReactContext } from './cloudImportsReactContext';
import { useRequestOrder } from './useRequestOrder';
import { useSession } from './useSession';
import { useStorageMode } from './useStorageMode';

const TAG = 'CloudImportsProvider';
const HIDDEN_KEY = 'recompilerr.hidden-imports';
const RUNNING_INTERVAL_MS = 2_500;
/** Finds the imports of other administrators: there is no event for them. */
const IDLE_INTERVAL_MS = 30_000;
const FAILURE_NOTICE_MS = 24 * 60 * 60 * 1000;

const noticeKey = ({ id, status }: CloudImport) => `${id}:${status}`;

function loadHidden(): string[] {
  try {
    const saved: unknown = JSON.parse(window.localStorage.getItem(HIDDEN_KEY) ?? '[]');
    return Array.isArray(saved) ? saved.filter((key) => typeof key === 'string') : [];
  } catch {
    return [];
  }
}

function saveHidden(keys: string[]): void {
  try {
    window.localStorage.setItem(HIDDEN_KEY, JSON.stringify(keys));
  } catch {
    // Storage blocked: they are hidden until the page is loaded again
  }
}

function isNotice(item: CloudImport, all: CloudImport[]): boolean {
  if (item.status === 'running') return true;
  if (item.status === 'completed') return false;
  const finishedAt = Date.parse(item.finished_at ?? item.started_at);
  const wasTriedAgain = all.some(
    (other) =>
      other.file_id === item.file_id && Date.parse(other.started_at) > Date.parse(item.started_at),
  );
  return !wasTriedAgain && Date.now() - finishedAt < FAILURE_NOTICE_MS;
}

/** Follows the imports of the server, also the ones that started before this page or in another one. */
export function CloudImportsProvider({ children }: { children: ReactNode }) {
  const { gameRepository } = useAppContainer();
  const { isAdmin } = useSession();
  const { isWebdav, cloudConnected, scope } = useStorageMode();
  const { showToast } = useToast();
  const { t } = useI18n();
  const startRequest = useRequestOrder();
  const [imports, setImports] = useState<CloudImport[]>([]);
  const [hidden, setHidden] = useState(loadHidden);
  const [consoleQuestion, askConsole] = useState<CloudImport | null>(null);

  const importsRef = useRef<CloudImport[]>([]);
  const wakeRef = useRef<() => void>(() => undefined);
  const isEnabled = isAdmin && isWebdav && cloudConnected;

  const updateImports = useCallback((next: CloudImport[]) => {
    importsRef.current = next;
    setImports(next);
  }, []);

  const refresh = useCallback(async () => {
    const isCurrent = startRequest('imports');
    try {
      const next = await gameRepository.listCloudImports({ background: true });
      if (!isCurrent()) return;
      const wasRunning = new Set(
        importsRef.current.filter((item) => item.status === 'running').map((item) => item.id),
      );
      updateImports(next);
      next
        .filter((item) => item.status === 'completed' && wasRunning.has(item.id))
        .forEach((item) =>
          showToast(t('main_upload_cloud_toast_imported', { title: item.file_name }), 'success'),
        );
    } catch (err) {
      AppLogger.warn(TAG, `refresh - failed: ${String(err)}`);
    }
  }, [gameRepository, showToast, startRequest, t, updateImports]);

  // The language changes `refresh`, but it must not start the polling again
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;

  useEffect(() => {
    if (!isEnabled) return undefined;
    let active = true;
    let timer: number | undefined;
    const poll = async () => {
      window.clearTimeout(timer);
      if (document.visibilityState !== 'hidden') await refreshRef.current();
      if (!active) return;
      window.clearTimeout(timer);
      const isRunning = importsRef.current.some((item) => item.status === 'running');
      timer = window.setTimeout(() => void poll(), isRunning ? RUNNING_INTERVAL_MS : IDLE_INTERVAL_MS);
    };
    const wake = () => void poll();
    const handleVisibility = () => {
      if (document.visibilityState !== 'hidden') wake();
    };
    wakeRef.current = wake;
    document.addEventListener('visibilitychange', handleVisibility);
    wake();
    return () => {
      active = false;
      window.clearTimeout(timer);
      wakeRef.current = () => undefined;
      document.removeEventListener('visibilitychange', handleVisibility);
      startRequest('imports'); // an answer on its way is of the earlier storage
      updateImports([]);
    };
  }, [isEnabled, scope, startRequest, updateImports]);

  const followImport = useCallback(
    (started: CloudImport) => {
      updateImports([started, ...importsRef.current.filter((item) => item.id !== started.id)]);
      wakeRef.current();
    },
    [updateImports],
  );

  const refreshImports = useCallback(() => wakeRef.current(), []);

  const hideNotice = useCallback((item: CloudImport) => {
    setHidden((prev) => {
      // Only of the imports that the server still has
      const known = new Set(importsRef.current.map(({ id }) => id));
      const next = [...prev.filter((key) => known.has(key.split(':')[0])), noticeKey(item)];
      saveHidden(next);
      return next;
    });
  }, []);

  const value = useMemo(
    () => ({
      imports,
      notices: imports.filter((item) => isNotice(item, imports) && !hidden.includes(noticeKey(item))),
      isRunning: imports.some((item) => item.status === 'running'),
      followImport,
      refreshImports,
      consoleQuestion,
      askConsole,
      hideNotice,
    }),
    [consoleQuestion, followImport, hidden, hideNotice, imports, refreshImports],
  );

  return (
    <cloudImportsReactContext.Provider value={value}>{children}</cloudImportsReactContext.Provider>
  );
}
