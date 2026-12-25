import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { GameLogEntry } from '../../../data/model/GameLogEntry';
import type { TerminalLogScrollAnchor } from './TerminalLogScrollAnchor';

const NEAR_BOTTOM_THRESHOLD_PX = 24;
const MAX_ANCHOR_CANDIDATES = 16;
const MATCH_CONTEXT_WINDOW = 64;

function getMaxScrollTop(el: HTMLElement): number {
  return Math.max(0, el.scrollHeight - el.clientHeight);
}

function isNearBottom(el: HTMLElement): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight <= NEAR_BOTTOM_THRESHOLD_PX;
}

function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return false;
  }
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function sameLogEntry(a: GameLogEntry, b: GameLogEntry): boolean {
  return a === b || (a.ts === b.ts && a.level === b.level && a.msg === b.msg);
}

function logsEqual(prev: GameLogEntry[], next: GameLogEntry[]): boolean {
  if (prev === next) return true;
  if (prev.length !== next.length) return false;
  for (let i = 0; i < prev.length; i += 1) {
    if (!sameLogEntry(prev[i], next[i])) return false;
  }
  return true;
}

function getOffsetWithinContainer(child: HTMLElement, container: HTMLElement): number {
  if (child.offsetParent && child.offsetParent === container.offsetParent) {
    return child.offsetTop - container.offsetTop;
  }
  return child.offsetTop;
}

function captureAnchor(
  el: HTMLElement,
  filtered: GameLogEntry[],
): TerminalLogScrollAnchor | null {
  if (filtered.length === 0) return null;

  const children = el.children;
  const count = Math.min(children.length, filtered.length);
  const firstChild = children[0] as HTMLElement | undefined;
  const lastChild = children[count - 1] as HTMLElement | undefined;

  const hasLayout =
    count > 0 &&
    firstChild !== undefined &&
    lastChild !== undefined &&
    (firstChild.offsetHeight > 0 ||
      getOffsetWithinContainer(lastChild, el) > getOffsetWithinContainer(firstChild, el));

  if (hasLayout) {
    const scrollTop = el.scrollTop;
    const viewportBottom = scrollTop + el.clientHeight;
    const candidates: TerminalLogScrollAnchor['candidates'] = [];

    for (let i = 0; i < count; i += 1) {
      const child = children[i] as HTMLElement;
      const top = getOffsetWithinContainer(child, el);
      const bottom = top + child.offsetHeight;
      if (bottom > scrollTop) {
        candidates.push({ index: i, offsetWithinViewport: top - scrollTop });
        if (top >= viewportBottom || candidates.length >= MAX_ANCHOR_CANDIDATES) {
          break;
        }
      }
    }

    if (candidates.length === 0) {
      const lastIdx = count - 1;
      const child = children[lastIdx] as HTMLElement;
      const top = getOffsetWithinContainer(child, el);
      candidates.push({ index: lastIdx, offsetWithinViewport: top - scrollTop });
    }

    return {
      hasLayout: true,
      prevScrollHeight: el.scrollHeight,
      prevCount: filtered.length,
      candidates,
    };
  }

  const scrollHeight = el.scrollHeight;
  const approxIndex =
    scrollHeight > 0
      ? Math.max(
          0,
          Math.min(filtered.length - 1, Math.floor((el.scrollTop / scrollHeight) * filtered.length)),
        )
      : 0;
  const candidates: TerminalLogScrollAnchor['candidates'] = [];
  const limit = Math.min(filtered.length, approxIndex + MAX_ANCHOR_CANDIDATES);
  for (let i = approxIndex; i < limit; i += 1) {
    candidates.push({ index: i, offsetWithinViewport: 0 });
  }

  return {
    hasLayout: false,
    prevScrollHeight: scrollHeight,
    prevCount: filtered.length,
    candidates,
  };
}

function isDuplicateEntry(logs: GameLogEntry[], target: GameLogEntry): boolean {
  let matches = 0;
  for (let i = 0; i < logs.length; i += 1) {
    if (sameLogEntry(logs[i], target)) {
      matches += 1;
      if (matches > 1) return true;
    }
  }
  return false;
}

function findMatchedIndex(
  prevLogs: GameLogEntry[],
  prevIndex: number,
  nextLogs: GameLogEntry[],
): number {
  const target = prevLogs[prevIndex];
  if (!target || nextLogs.length === 0) return -1;

  const maxIndex = Math.min(prevIndex, nextLogs.length - 1);

  for (let i = maxIndex; i >= 0; i -= 1) {
    if (nextLogs[i] === target) {
      return i;
    }
  }

  let bestIndex = -1;
  let bestScore = -1;

  for (let i = maxIndex; i >= 0; i -= 1) {
    if (!sameLogEntry(nextLogs[i], target)) continue;

    let score = 0;
    for (let d = 1; d <= MATCH_CONTEXT_WINDOW; d += 1) {
      if (prevIndex + d >= prevLogs.length || i + d >= nextLogs.length) break;
      if (!sameLogEntry(prevLogs[prevIndex + d], nextLogs[i + d])) break;
      score += 1;
    }
    for (let d = 1; d <= MATCH_CONTEXT_WINDOW; d += 1) {
      if (prevIndex - d < 0 || i - d < 0) break;
      if (!sameLogEntry(prevLogs[prevIndex - d], nextLogs[i - d])) break;
      score += 1;
    }

    if (score > bestScore) {
      bestScore = score;
      bestIndex = i;
    }
  }

  if (
    bestIndex !== -1 &&
    bestScore === 0 &&
    prevLogs.length > 1 &&
    nextLogs.length > 1 &&
    (isDuplicateEntry(prevLogs, target) || isDuplicateEntry(nextLogs, target))
  ) {
    return -1;
  }

  return bestIndex;
}

function restoreReadingPosition(
  el: HTMLElement,
  anchor: TerminalLogScrollAnchor,
  prevFiltered: GameLogEntry[],
  nextFiltered: GameLogEntry[],
): void {
  const maxScrollTop = getMaxScrollTop(el);

  for (const candidate of anchor.candidates) {
    const newIndex = findMatchedIndex(prevFiltered, candidate.index, nextFiltered);
    if (newIndex === -1) continue;

    if (anchor.hasLayout) {
      const targetEl = el.children[newIndex] as HTMLElement | undefined;
      if (targetEl) {
        const nextTop = getOffsetWithinContainer(targetEl, el) - candidate.offsetWithinViewport;
        el.scrollTop = Math.max(0, Math.min(maxScrollTop, nextTop));
      }
      return;
    }

    const removedAbove = candidate.index - newIndex;
    if (removedAbove > 0 && anchor.prevCount > 0 && anchor.prevScrollHeight > 0) {
      const avgLineHeight = anchor.prevScrollHeight / anchor.prevCount;
      const nextTop = el.scrollTop - removedAbove * avgLineHeight;
      el.scrollTop = Math.max(0, Math.min(maxScrollTop, nextTop));
    } else if (el.scrollTop > maxScrollTop) {
      el.scrollTop = maxScrollTop;
    }
    return;
  }

  // Every visible line was evicted from the top; clamp to the start of the surviving buffer.
  el.scrollTop = 0;
}

/**
 * Manages auto-following and scroll-anchor preservation for the technical build log console.
 * Only ever scrolls the console container itself (never the page).
 */
export function useTerminalAutoScroll({
  gameId,
  expanded,
  errorsOnly,
  filtered,
}: {
  gameId?: string;
  expanded: boolean;
  errorsOnly: boolean;
  filtered: GameLogEntry[];
}) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [isFollowing, setIsFollowing] = useState(true);
  const isFollowingRef = useRef(true);
  const prevContextRef = useRef<{
    gameId?: string;
    expanded: boolean;
    errorsOnly: boolean;
    filtered: GameLogEntry[];
  } | null>(null);
  const anchorRef = useRef<TerminalLogScrollAnchor | null>(null);
  const smoothScrollRef = useRef<{ lastTop: number } | null>(null);
  const filteredRef = useRef<GameLogEntry[]>(filtered);

  const handleScroll = useCallback(() => {
    const el = containerRef.current;
    if (!el) return;

    const atBottom = isNearBottom(el);

    if (smoothScrollRef.current) {
      if (atBottom) {
        smoothScrollRef.current = null;
      } else if (el.scrollTop < smoothScrollRef.current.lastTop) {
        smoothScrollRef.current = null;
      } else {
        smoothScrollRef.current.lastTop = el.scrollTop;
        return;
      }
    }

    if (atBottom) {
      if (!isFollowingRef.current) {
        isFollowingRef.current = true;
        setIsFollowing(true);
      }
      anchorRef.current = null;
    } else {
      if (isFollowingRef.current) {
        isFollowingRef.current = false;
        setIsFollowing(false);
      }
      anchorRef.current = captureAnchor(el, filteredRef.current);
    }
  }, []);

  const handleGoToLatest = useCallback(() => {
    const el = containerRef.current;
    if (!el) return;

    const targetTop = getMaxScrollTop(el);
    isFollowingRef.current = true;
    setIsFollowing(true);
    anchorRef.current = null;

    if (!prefersReducedMotion() && typeof el.scrollTo === 'function') {
      smoothScrollRef.current = { lastTop: el.scrollTop };
      el.scrollTo({ top: targetTop, behavior: 'smooth' });
      if (isNearBottom(el)) {
        smoothScrollRef.current = null;
      }
    } else {
      smoothScrollRef.current = null;
      el.scrollTop = targetTop;
    }
  }, []);

  useEffect(() => {
    const el = containerRef.current;
    if (!expanded || !el) return;

    const onScrollEnd = () => {
      if (!smoothScrollRef.current) return;
      smoothScrollRef.current = null;
      handleScroll();
    };

    el.addEventListener('scrollend', onScrollEnd);
    return () => el.removeEventListener('scrollend', onScrollEnd);
  }, [expanded, handleScroll]);

  useLayoutEffect(() => {
    filteredRef.current = filtered;
    const prev = prevContextRef.current;
    const el = containerRef.current;

    const contextReset =
      prev === null ||
      prev.gameId !== gameId ||
      prev.expanded !== expanded ||
      prev.errorsOnly !== errorsOnly;

    if (contextReset) {
      smoothScrollRef.current = null;
      anchorRef.current = null;
      isFollowingRef.current = true;
      setIsFollowing(true);
      if (expanded && el) {
        el.scrollTop = getMaxScrollTop(el);
      }
      prevContextRef.current = { gameId, expanded, errorsOnly, filtered };
      return;
    }

    if (!expanded || !el) {
      prevContextRef.current = { gameId, expanded, errorsOnly, filtered };
      return;
    }

    const logsChanged = !logsEqual(prev.filtered, filtered);
    if (!logsChanged) {
      prevContextRef.current = { gameId, expanded, errorsOnly, filtered };
      return;
    }

    if (isFollowingRef.current) {
      smoothScrollRef.current = null;
      anchorRef.current = null;
      el.scrollTop = getMaxScrollTop(el);
    } else if (
      filtered.length === 0 ||
      el.scrollHeight <= el.clientHeight + NEAR_BOTTOM_THRESHOLD_PX
    ) {
      smoothScrollRef.current = null;
      anchorRef.current = null;
      el.scrollTop = getMaxScrollTop(el);
      isFollowingRef.current = true;
      setIsFollowing(true);
    } else {
      if (anchorRef.current && prev.filtered.length > 0) {
        restoreReadingPosition(el, anchorRef.current, prev.filtered, filtered);
      }
      anchorRef.current = captureAnchor(el, filtered);
    }

    prevContextRef.current = { gameId, expanded, errorsOnly, filtered };
  }, [errorsOnly, expanded, filtered, gameId]);

  return {
    containerRef,
    isFollowing,
    handleScroll,
    handleGoToLatest,
  };
}
