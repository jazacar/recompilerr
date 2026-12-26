import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { GameOsReady } from '../../src/data/model/GameOsReady';
import { ClientOsHelper } from '../../src/util/ClientOsHelper';

const ALL_READY: GameOsReady = { windows: true, linux: true, steamdeck: true, macos: false };

function makeGame(
  osReady: GameOsReady,
  builds: Game['builds'] = [],
): Pick<Game, 'os_ready' | 'builds'> {
  return { os_ready: osReady, builds };
}

describe('ClientOsHelper.detectClientOs', () => {
  it('detects Windows from userAgentData, userAgent, and platform', () => {
    expect(ClientOsHelper.detectClientOs({ userAgentData: { platform: 'Windows' } })).toBe(
      'windows',
    );
    expect(
      ClientOsHelper.detectClientOs({
        userAgentData: { platform: 'Windows' },
        userAgent: 'Mozilla/5.0 (X11; Linux x86_64)',
      }),
    ).toBe('windows');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent:
          'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36',
      }),
    ).toBe('windows');
    expect(ClientOsHelper.detectClientOs({ platform: 'Win32' })).toBe('windows');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) Valve Steam Client',
      }),
    ).toBe('windows');
  });

  it('detects Linux desktop from userAgentData, userAgent, and platform', () => {
    expect(
      ClientOsHelper.detectClientOs({ userAgentData: { platform: 'Linux', mobile: false } }),
    ).toBe('linux');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent: 'Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0',
      }),
    ).toBe('linux');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent: 'Mozilla/5.0 (Wayland; Linux x86_64) AppleWebKit/537.36 Chrome/126.0.0.0',
      }),
    ).toBe('linux');
    expect(ClientOsHelper.detectClientOs({ platform: 'Linux x86_64' })).toBe('linux');
    expect(
      ClientOsHelper.detectClientOs({
        userAgentData: { platform: 'Unknown' },
        userAgent: 'Mozilla/5.0 (X11; Linux x86_64)',
      }),
    ).toBe('linux');
  });

  it('detects SteamOS / Steam Deck even when userAgentData reports Linux', () => {
    expect(ClientOsHelper.detectClientOs({ userAgentData: { platform: 'SteamOS' } })).toBe(
      'steamdeck',
    );
    expect(
      ClientOsHelper.detectClientOs({
        userAgentData: { platform: 'Linux', mobile: false },
        userAgent:
          'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Valve Steam Gamepad/1700000000 Chrome/109.0.5414.120 Safari/537.36',
      }),
    ).toBe('steamdeck');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent: 'Mozilla/5.0 (X11; Linux x86_64) Chrome/126.0.0.0 Safari/537.36 SteamOS/3.6',
      }),
    ).toBe('steamdeck');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent: 'Mozilla/5.0 (X11; Linux x86_64; Steam Deck) AppleWebKit/537.36',
      }),
    ).toBe('steamdeck');
  });

  it('does not classify Android, ChromeOS, iOS, or mobile browsers as Linux desktop or macOS', () => {
    expect(
      ClientOsHelper.detectClientOs({
        userAgentData: { platform: 'Android', mobile: true },
        userAgent:
          'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36',
        platform: 'Linux armv8l',
      }),
    ).toBe('other');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent:
          'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36',
        platform: 'Linux armv8l',
      }),
    ).toBe('other');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent:
          'Mozilla/5.0 (Linux; Android 14; Pixel Tablet) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36',
        platform: 'Linux aarch64',
      }),
    ).toBe('other');
    expect(
      ClientOsHelper.detectClientOs({
        userAgentData: { platform: 'Linux', mobile: true },
        userAgent: 'Mozilla/5.0 (X11; Linux x86_64)',
      }),
    ).toBe('other');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent: 'Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 Chrome/126.0.0.0',
        platform: 'Linux x86_64',
      }),
    ).toBe('other');
    expect(
      ClientOsHelper.detectClientOs({
        userAgentData: { platform: 'Chrome OS' },
      }),
    ).toBe('other');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent:
          'Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1',
        platform: 'iPhone',
      }),
    ).toBe('other');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent: 'Mozilla/5.0 (iPad; CPU OS 17_5 like Mac OS X) AppleWebKit/605.1.15',
        platform: 'iPad',
      }),
    ).toBe('other');
  });

  it('detects macOS and treats unknown or BSD platforms as other (never matching darwin as Windows)', () => {
    expect(ClientOsHelper.detectClientOs({ userAgentData: { platform: 'macOS' } })).toBe('macos');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent:
          'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Safari/605.1.15',
        platform: 'MacIntel',
      }),
    ).toBe('macos');
    expect(ClientOsHelper.detectClientOs({ platform: 'MacIntel' })).toBe('macos');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent: 'Mozilla/5.0 (darwin) AppleWebKit/537.36 jsdom/31.3.0',
      }),
    ).toBe('other');
    expect(
      ClientOsHelper.detectClientOs({
        userAgent: 'Mozilla/5.0 (X11; FreeBSD amd64; rv:128.0) Gecko/20100101 Firefox/128.0',
        platform: 'FreeBSD amd64',
      }),
    ).toBe('other');
    expect(ClientOsHelper.detectClientOs({})).toBe('other');
  });
});

describe('ClientOsHelper.resolvePreferredOs', () => {
  const LINUX = { userAgent: 'Mozilla/5.0 (X11; Linux x86_64)' };
  const WINDOWS = { userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)' };
  const STEAMDECK = { userAgent: 'Mozilla/5.0 (X11; Linux x86_64) SteamOS/3.6' };
  const MACOS = { userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)' };
  const ANDROID = { userAgent: 'Mozilla/5.0 (Linux; Android 14; Pixel 8) Mobile Safari/537.36' };
  const UNKNOWN = {};

  it('prefers linux -> steamdeck -> windows on Linux desktop', () => {
    expect(ClientOsHelper.resolvePreferredOs(makeGame(ALL_READY), LINUX)).toBe('linux');
    expect(
      ClientOsHelper.resolvePreferredOs(
        makeGame({ windows: true, linux: false, steamdeck: true, macos: false }),
        LINUX,
      ),
    ).toBe('steamdeck');
    expect(
      ClientOsHelper.resolvePreferredOs(
        makeGame({ windows: true, linux: false, steamdeck: false, macos: false }),
        LINUX,
      ),
    ).toBe('windows');
  });

  it('prefers steamdeck -> linux -> windows on SteamOS / Steam Deck', () => {
    expect(ClientOsHelper.resolvePreferredOs(makeGame(ALL_READY), STEAMDECK)).toBe('steamdeck');
    expect(
      ClientOsHelper.resolvePreferredOs(
        makeGame({ windows: true, linux: true, steamdeck: false, macos: false }),
        STEAMDECK,
      ),
    ).toBe('linux');
    expect(
      ClientOsHelper.resolvePreferredOs(
        makeGame({ windows: true, linux: false, steamdeck: false, macos: false }),
        STEAMDECK,
      ),
    ).toBe('windows');
  });

  it('prefers windows -> linux -> steamdeck on Windows, Android, and unknown clients', () => {
    for (const env of [WINDOWS, ANDROID, UNKNOWN]) {
      expect(ClientOsHelper.resolvePreferredOs(makeGame(ALL_READY), env)).toBe('windows');
      expect(
        ClientOsHelper.resolvePreferredOs(
          makeGame({ windows: false, linux: true, steamdeck: true, macos: false }),
          env,
        ),
      ).toBe('linux');
      expect(
        ClientOsHelper.resolvePreferredOs(
          makeGame({ windows: false, linux: false, steamdeck: true, macos: false }),
          env,
        ),
      ).toBe('steamdeck');
    }
  });

  it('prefers macos when ready on macOS, and otherwise falls back to windows -> linux -> steamdeck', () => {
    expect(ClientOsHelper.resolvePreferredOs(makeGame(ALL_READY), MACOS)).toBe('windows');
    expect(
      ClientOsHelper.resolvePreferredOs(
        makeGame({ windows: false, linux: true, steamdeck: true, macos: false }),
        MACOS,
      ),
    ).toBe('linux');
    expect(
      ClientOsHelper.resolvePreferredOs(
        makeGame({ windows: true, linux: true, steamdeck: true, macos: true }),
        MACOS,
      ),
    ).toBe('macos');
    expect(
      ClientOsHelper.resolvePreferredOs(
        makeGame({ windows: true, linux: true, steamdeck: true, macos: true }),
        MACOS,
        ['windows', 'linux', 'steamdeck'] as const,
      ),
    ).toBe('windows');
  });

  it('falls back cleanly when no os_ready flag is true', () => {
    const emptyOs: GameOsReady = { windows: false, linux: false, steamdeck: false, macos: false };
    const withBuilds = makeGame(emptyOs, [
      {
        id: 'b-win',
        version: 'v1.0',
        commit_hash: 'aaa',
        target_os: 'windows',
        size_bytes: 1000,
        is_current: true,
      },
      {
        id: 'b-linux',
        version: 'v1.0',
        commit_hash: 'bbb',
        target_os: 'linux',
        size_bytes: 900,
        is_current: true,
      },
    ]);

    expect(ClientOsHelper.resolvePreferredOs(withBuilds, LINUX)).toBe('linux');
    expect(ClientOsHelper.resolvePreferredOs(withBuilds, WINDOWS)).toBe('windows');
    expect(ClientOsHelper.resolvePreferredOs(makeGame(emptyOs), LINUX)).toBe('linux');
    expect(ClientOsHelper.resolvePreferredOs(makeGame(emptyOs), STEAMDECK)).toBe('steamdeck');
    expect(ClientOsHelper.resolvePreferredOs(makeGame(emptyOs), WINDOWS)).toBe('windows');
    expect(ClientOsHelper.resolvePreferredOs(makeGame(emptyOs), MACOS)).toBe('windows');
    expect(ClientOsHelper.resolvePreferredOs(makeGame(emptyOs), UNKNOWN)).toBe('windows');
  });
});

describe('ClientOsHelper.findBuildForOs', () => {
  it('prefers the current build for the requested target OS and falls back to older ones', () => {
    const builds: Game['builds'] = [
      {
        id: 'linux-old',
        version: 'v0.9',
        commit_hash: '111',
        target_os: 'linux',
        size_bytes: 1_000,
        is_current: false,
      },
      {
        id: 'linux-cur',
        version: 'v1.0',
        commit_hash: '222',
        target_os: 'linux',
        size_bytes: 2_000,
        is_current: true,
      },
      {
        id: 'win-old',
        version: 'v0.9',
        commit_hash: '333',
        target_os: 'windows',
        size_bytes: 3_000,
        is_current: false,
      },
    ];

    expect(ClientOsHelper.findBuildForOs({ builds }, 'linux')?.id).toBe('linux-cur');
    expect(ClientOsHelper.findBuildForOs({ builds }, 'windows')?.id).toBe('win-old');
    expect(ClientOsHelper.findBuildForOs({ builds }, 'steamdeck')).toBeUndefined();
  });
});
