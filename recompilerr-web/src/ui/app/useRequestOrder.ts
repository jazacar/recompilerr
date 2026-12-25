import { useCallback, useEffect, useRef } from 'react';

/**
 * Gives a function that marks the start of a request of some kind, and returns whether its answer
 * can still be used: there is no newer request of that kind and the screen is still open.
 */
export function useRequestOrder(): (kind: string) => () => boolean {
  const countRef = useRef(0);
  const latestRef = useRef(new Map<string, number>());
  const openRef = useRef(true);

  useEffect(() => {
    const latest = latestRef.current;
    openRef.current = true;
    return () => {
      openRef.current = false;
      latest.clear();
    };
  }, []);

  return useCallback((kind: string) => {
    const request = ++countRef.current;
    latestRef.current.set(kind, request);
    return () => openRef.current && latestRef.current.get(kind) === request;
  }, []);
}
