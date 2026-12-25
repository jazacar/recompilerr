import { useCallback, useRef, useState } from 'react';
import type { PendingActions } from './PendingActions';

/**
 * Actions that wait for the server, at most one per target (a game, a user, a form...).
 * A second click is ignored even if it arrives before React renders the disabled button.
 */
export function usePendingActions(): PendingActions {
  const runningRef = useRef(new Map<string, string>());
  const [running, setRunning] = useState<ReadonlyMap<string, string>>(new Map());

  const run = useCallback(
    async <T>(target: string, action: string, task: () => Promise<T>): Promise<T | undefined> => {
      if (runningRef.current.has(target)) return undefined;
      runningRef.current.set(target, action);
      setRunning(new Map(runningRef.current));
      try {
        return await task();
      } finally {
        runningRef.current.delete(target);
        setRunning(new Map(runningRef.current));
      }
    },
    [],
  );

  const pendingAction = useCallback((target: string) => running.get(target), [running]);

  return { pendingAction, run };
}
