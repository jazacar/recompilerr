import { useCallback, useEffect, useRef } from 'react';

/**
 * Repeats `ask` while the tab is visible, and at once when it is visible again. Gives a function to
 * ask now.
 */
export function usePolling(
  ask: () => Promise<void>,
  {
    isEnabled,
    restartKey,
    getDelay,
  }: {
    isEnabled: boolean;
    /** Starts again when it changes. */
    restartKey: string;
    /** Milliseconds until the next time. Null to wait until something asks. */
    getDelay: () => number | null;
  },
): () => void {
  // They change with the language, for example, but that must not start the polling again
  const askRef = useRef(ask);
  askRef.current = ask;
  const getDelayRef = useRef(getDelay);
  getDelayRef.current = getDelay;
  const wakeRef = useRef<() => void>(() => undefined);

  useEffect(() => {
    if (!isEnabled) return undefined;
    let active = true;
    let timer: number | undefined;
    const poll = async () => {
      window.clearTimeout(timer);
      if (document.visibilityState !== 'hidden') await askRef.current();
      if (!active) return;
      window.clearTimeout(timer);
      const delay = getDelayRef.current();
      if (delay !== null) timer = window.setTimeout(() => void poll(), delay);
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
    };
  }, [isEnabled, restartKey]);

  return useCallback(() => wakeRef.current(), []);
}
