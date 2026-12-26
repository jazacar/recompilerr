import type { Game } from '../data/model/Game';
import type { GameBuildArtifact } from '../data/model/GameBuildArtifact';
import type { TargetOsId } from '../data/model/TargetOsId';
import type { ClientNavigatorInfo } from './ClientNavigatorInfo';
import type { DetectedClientOs } from './DetectedClientOs';

const STEAMDECK_RE = /\bsteamos\b|steam\s?deck|valve\s+steam\s+gamepad/i;
const NON_DESKTOP_RE =
  /\b(android|iphone|ipad|ipod|cros|iemobile|mobile)\b|chrome\s?os|chromium\s?os|windows\s+phone|windows\s+mobile/i;
const WINDOWS_RE = /\b(?:windows|win32|win64|wow64)\b|^win/i;
const LINUX_RE = /\blinux\b/i;
const MACOS_RE = /\b(?:macintosh|macos|mac\s+os(?:\s+x)?|os\s+x)\b|^mac/i;

const PREFERENCE_ORDERS: Record<DetectedClientOs, readonly TargetOsId[]> = {
  steamdeck: ['steamdeck', 'linux', 'windows'],
  linux: ['linux', 'steamdeck', 'windows'],
  windows: ['windows', 'linux', 'steamdeck'],
  macos: ['macos', 'windows', 'linux', 'steamdeck'],
  other: ['windows', 'linux', 'steamdeck'],
};

function classifyToken(value: string): DetectedClientOs | null {
  if (!value) return null;
  if (STEAMDECK_RE.test(value)) return 'steamdeck';
  if (NON_DESKTOP_RE.test(value)) return 'other';
  if (WINDOWS_RE.test(value)) return 'windows';
  if (LINUX_RE.test(value)) return 'linux';
  if (MACOS_RE.test(value)) return 'macos';
  return null;
}

function getDefaultNavigator(): ClientNavigatorInfo | undefined {
  return (globalThis as { navigator?: ClientNavigatorInfo }).navigator;
}

export const ClientOsHelper = {
  detectClientOs(nav?: ClientNavigatorInfo): DetectedClientOs {
    const source = nav ?? getDefaultNavigator();
    if (!source) return 'other';

    const uaDataPlatform = (source.userAgentData?.platform ?? '').trim();
    const ua = source.userAgent ?? '';
    const platform = source.platform ?? '';
    const isMobileHint = Boolean(source.userAgentData?.mobile);

    if (uaDataPlatform && uaDataPlatform.toLowerCase() !== 'unknown') {
      const fromUaData = classifyToken(uaDataPlatform);
      if (fromUaData === 'linux') {
        if (STEAMDECK_RE.test(ua) || STEAMDECK_RE.test(platform)) return 'steamdeck';
        if (isMobileHint || NON_DESKTOP_RE.test(ua) || NON_DESKTOP_RE.test(platform)) {
          return 'other';
        }
        return 'linux';
      }
      if (fromUaData !== null) {
        if (fromUaData === 'steamdeck') return 'steamdeck';
        if (isMobileHint) return 'other';
        return fromUaData;
      }
    }

    if (STEAMDECK_RE.test(ua) || STEAMDECK_RE.test(platform)) {
      return 'steamdeck';
    }
    if (isMobileHint) {
      return 'other';
    }

    const fromUa = classifyToken(ua);
    if (fromUa === 'linux' && NON_DESKTOP_RE.test(platform)) {
      return 'other';
    }
    if (fromUa !== null) {
      return fromUa;
    }

    return classifyToken(platform) ?? 'other';
  },

  getOsPreferenceOrder(clientOs: DetectedClientOs): readonly TargetOsId[] {
    return PREFERENCE_ORDERS[clientOs];
  },

  resolvePreferredOs<T extends TargetOsId = TargetOsId>(
    game: Pick<Game, 'os_ready' | 'builds'>,
    nav?: ClientNavigatorInfo,
    supported?: readonly T[],
  ): T {
    const clientOs = ClientOsHelper.detectClientOs(nav);
    const baseOrder = ClientOsHelper.getOsPreferenceOrder(clientOs);
    const order: readonly T[] = supported
      ? baseOrder.filter((os): os is T => (supported as readonly TargetOsId[]).includes(os))
      : (baseOrder as readonly T[]);

    for (const os of order) {
      if (game.os_ready?.[os]) {
        return os;
      }
    }

    const builds = game.builds;
    if (builds && builds.length > 0) {
      for (const os of order) {
        if (builds.some((b) => b.target_os === os && b.is_current)) {
          return os;
        }
      }
      for (const os of order) {
        if (builds.some((b) => b.target_os === os)) {
          return os;
        }
      }
    }

    const activeFallback = order.find((os) => os !== 'macos');
    return activeFallback ?? order[0] ?? ('windows' as T);
  },

  findBuildForOs(
    game: Pick<Game, 'builds'>,
    targetOs: TargetOsId,
  ): GameBuildArtifact | undefined {
    const builds = game.builds;
    if (!builds || builds.length === 0) return undefined;
    return (
      builds.find((b) => b.target_os === targetOs && b.is_current) ??
      builds.find((b) => b.target_os === targetOs)
    );
  },
};
