import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import type { ClientNavigatorInfo } from '../../src/util/ClientNavigatorInfo';
import { HttpError } from '../../src/data/remote/HttpError';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const STANDARD_USER: User = {
  id: 'u-elena',
  username: 'elena',
  display_name: 'Elena Ruiz',
  initials: 'ER',
  role: 'USER',
  active: true,
};

const MULTI_OS_GAME: Game = {
  id: 'zelda-botw',
  console_id: 'switch',
  title: 'The Legend of Zelda: Breath of the Wild',
  initials: 'ZB',
  title_id: '01007EF00011E000',
  status: 'ready',
  progress: 100,
  phase_index: 5,
  updated_at: '2026-12-24',
  latest_build_size_bytes: 1_524_713_390,
  latest_build_at: '2026-12-24T08:00:00Z',
  has_build: true,
  os_ready: { windows: true, linux: true, steamdeck: true, macos: false },
  builds: [
    {
      id: 'b-win',
      version: 'v1.0.0',
      commit_hash: 'aaa1111',
      target_os: 'windows',
      size_bytes: 1_524_713_390, // 1.42 GB
      created_at: '2026-12-24T08:00:00Z',
      is_current: true,
    },
    {
      id: 'b-linux',
      version: 'v1.0.0',
      commit_hash: 'bbb2222',
      target_os: 'linux',
      size_bytes: 1_309_965_025, // 1.22 GB
      created_at: '2026-12-24T08:05:00Z',
      is_current: true,
    },
    {
      id: 'b-deck',
      version: 'v1.0.0',
      commit_hash: 'ccc3333',
      target_os: 'steamdeck',
      size_bytes: 1_191_853_424, // 1.11 GB
      created_at: '2026-12-24T08:10:00Z',
      is_current: true,
    },
  ],
  logs: [],
};

const T = RecompilerrTestTags;

const originalDescriptors = {
  userAgent: Object.getOwnPropertyDescriptor(window.navigator, 'userAgent'),
  platform: Object.getOwnPropertyDescriptor(window.navigator, 'platform'),
  userAgentData: Object.getOwnPropertyDescriptor(window.navigator, 'userAgentData'),
};

function stubClientNavigator(info: ClientNavigatorInfo) {
  Object.defineProperty(window.navigator, 'userAgent', {
    configurable: true,
    value: info.userAgent ?? '',
  });
  Object.defineProperty(window.navigator, 'platform', {
    configurable: true,
    value: info.platform ?? '',
  });
  Object.defineProperty(window.navigator, 'userAgentData', {
    configurable: true,
    value: info.userAgentData,
  });
}

function restoreClientNavigator() {
  for (const key of ['userAgent', 'platform', 'userAgentData'] as const) {
    const desc = originalDescriptors[key];
    if (desc) {
      Object.defineProperty(window.navigator, key, desc);
    } else {
      delete (window.navigator as unknown as Record<string, unknown>)[key];
    }
  }
}

const downloads: string[] = [];
const recordDownload = (event: MouseEvent) => {
  if (event.target instanceof HTMLAnchorElement && event.target.href.includes('/download?')) {
    const parsed = new URL(event.target.href);
    downloads.push(`${parsed.pathname}${parsed.search}`);
    event.preventDefault();
  }
};

function renderApp({
  path,
  game = MULTI_OS_GAME,
  lang = 'en',
  cloudMode = false,
}: {
  path: string;
  game?: Game;
  lang?: LanguageCode;
  cloudMode?: boolean;
}) {
  const gameRepository = new FakeGameRepository({ games: [game] });
  const settingsRepository = new FakeSettingsRepository(
    cloudMode ? { cloudConnected: true, storageBackend: 'cloud' } : undefined,
  );
  document.addEventListener('click', recordDownload);
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
      gameRepository,
      settingsRepository,
      userRepository: new FakeUserRepository([STANDARD_USER]),
    },
    initialEntries: [path],
    lang,
  });
  return { gameRepository, ui: userEvent.setup() };
}

afterEach(() => {
  document.removeEventListener('click', recordDownload);
  downloads.length = 0;
  restoreClientNavigator();
});

describe('Client OS default download platform (Library & Game Detail)', () => {
  it('defaults Library (grid + compact list) to Linux on Linux desktop, including icon, size, URL, and cloud export', async () => {
    stubClientNavigator({
      userAgent: 'Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0',
      platform: 'Linux x86_64',
    });

    const { gameRepository, ui } = renderApp({ path: '/library', cloudMode: true });

    const actionBtn = await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}zelda-botw`);
    expect(actionBtn).toHaveTextContent('Download for Linux');
    expect(actionBtn).toHaveTextContent('1.22 GB');
    expect(actionBtn).toHaveAccessibleName(
      'Download for Linux — The Legend of Zelda: Breath of the Wild',
    );
    expect(actionBtn).toHaveAttribute('title', 'Download for Linux');
    expect(actionBtn.querySelector('[data-icon="linux"]')).toBeInTheDocument();

    await ui.click(actionBtn);
    await expect.poll(() => downloads).toEqual(['/api/v1/games/zelda-botw/download?os=linux']);

    const exportBtn = screen.getByTestId(`${T.MAIN_LIBRARY_GAME_EXPORT_PREFIX}zelda-botw`);
    expect(exportBtn).toHaveAccessibleName(
      'Save The Legend of Zelda: Breath of the Wild (Linux) to the cloud',
    );
    await ui.click(exportBtn);
    await waitFor(() => {
      expect(gameRepository.exportedCloudCalls).toEqual([
        { gameId: 'zelda-botw', os: 'linux', artifactId: undefined, background: false },
      ]);
    });

    // Compact list keeps compact visible text while preserving Linux icon, size, aria-label, and title
    await ui.click(screen.getByTestId(T.MAIN_LIBRARY_VIEW_LIST_BTN));
    const listBtn = await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}zelda-botw`);
    expect(listBtn).toHaveTextContent('Download');
    expect(listBtn).not.toHaveTextContent('Download for Linux');
    expect(listBtn).toHaveTextContent('1.22 GB');
    expect(listBtn).toHaveAccessibleName(
      'Download for Linux — The Legend of Zelda: Breath of the Wild',
    );
    expect(listBtn).toHaveAttribute('title', 'Download for Linux');
    expect(listBtn.querySelector('[data-icon="linux"]')).toBeInTheDocument();
  });

  it('opens Game Detail on Linux with the Linux tab active and downloads/exports Linux', async () => {
    stubClientNavigator({
      userAgentData: { platform: 'Linux', mobile: false },
      userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/126.0.0.0',
    });

    const { gameRepository, ui } = renderApp({ path: '/games/zelda-botw', cloudMode: true });

    const downloadBtn = await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_DOWNLOAD);
    expect(downloadBtn).toHaveTextContent('Download for Linux');
    expect(screen.getByTestId(`${T.MAIN_GAME_DETAIL_OS_PREFIX}linux`)).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.getByTestId(`${T.MAIN_GAME_DETAIL_OS_PREFIX}windows`)).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    expect(screen.getByText(/Linux x86_64.*1\.22 GB/)).toBeInTheDocument();

    await ui.click(downloadBtn);
    await expect.poll(() => downloads).toEqual(['/api/v1/games/zelda-botw/download?os=linux']);

    await ui.click(screen.getByTestId(T.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD));
    await waitFor(() => {
      expect(gameRepository.exportedCloudCalls).toEqual([
        { gameId: 'zelda-botw', os: 'linux', artifactId: undefined, background: false },
      ]);
    });

    // Manual override stays active after synchronous default derivation
    await ui.click(screen.getByTestId(`${T.MAIN_GAME_DETAIL_OS_PREFIX}windows`));
    expect(screen.getByTestId(`${T.MAIN_GAME_DETAIL_OS_PREFIX}windows`)).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.getByTestId(T.MAIN_GAME_DETAIL_BTN_DOWNLOAD)).toHaveTextContent(
      'Download for Windows',
    );
    await ui.click(screen.getByTestId(T.MAIN_GAME_DETAIL_BTN_DOWNLOAD));
    await expect.poll(() => downloads).toEqual([
      '/api/v1/games/zelda-botw/download?os=linux',
      '/api/v1/games/zelda-botw/download?os=windows',
    ]);
  });

  it('falls back to Windows on Linux when no Linux or Steam Deck build is ready', async () => {
    stubClientNavigator({
      userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/126.0.0.0',
    });
    const windowsOnlyGame: Game = {
      ...MULTI_OS_GAME,
      os_ready: { windows: true, linux: false, steamdeck: false, macos: false },
      builds: [MULTI_OS_GAME.builds![0]],
    };

    const { ui } = renderApp({ path: '/library', game: windowsOnlyGame });
    const actionBtn = await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}zelda-botw`);
    expect(actionBtn).toHaveTextContent('Download for Windows');
    expect(actionBtn).toHaveTextContent('1.42 GB');
    expect(actionBtn.querySelector('[data-icon="windows"]')).toBeInTheDocument();

    await ui.click(actionBtn);
    await expect.poll(() => downloads).toEqual(['/api/v1/games/zelda-botw/download?os=windows']);
  });

  it('falls back to Windows in Game Detail on Linux when only Windows is ready', async () => {
    stubClientNavigator({
      userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/126.0.0.0',
    });
    const windowsOnlyGame: Game = {
      ...MULTI_OS_GAME,
      os_ready: { windows: true, linux: false, steamdeck: false, macos: false },
      builds: [MULTI_OS_GAME.builds![0]],
    };

    renderApp({ path: '/games/zelda-botw', game: windowsOnlyGame });
    const downloadBtn = await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_DOWNLOAD);
    expect(downloadBtn).toHaveTextContent('Download for Windows');
    expect(screen.getByTestId(`${T.MAIN_GAME_DETAIL_OS_PREFIX}windows`)).toHaveAttribute(
      'aria-pressed',
      'true',
    );
  });

  it('defaults Library and Game Detail to Windows on Windows clients', async () => {
    stubClientNavigator({
      userAgentData: { platform: 'Windows', mobile: false },
      userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0',
    });

    const { ui } = renderApp({ path: '/library' });
    const actionBtn = await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}zelda-botw`);
    expect(actionBtn).toHaveTextContent('Download for Windows');
    expect(actionBtn).toHaveTextContent('1.42 GB');
    expect(actionBtn.querySelector('[data-icon="windows"]')).toBeInTheDocument();

    await ui.click(actionBtn);
    await expect.poll(() => downloads).toEqual(['/api/v1/games/zelda-botw/download?os=windows']);
  });

  it('opens Game Detail on Windows with Windows selected by default', async () => {
    stubClientNavigator({
      userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0',
    });

    renderApp({ path: '/games/zelda-botw' });
    const downloadBtn = await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_DOWNLOAD);
    expect(downloadBtn).toHaveTextContent('Download for Windows');
    expect(screen.getByTestId(`${T.MAIN_GAME_DETAIL_OS_PREFIX}windows`)).toHaveAttribute(
      'aria-pressed',
      'true',
    );
  });

  it('prefers Steam Deck on SteamOS / Steam Deck clients and falls back to Linux then Windows', async () => {
    stubClientNavigator({
      userAgentData: { platform: 'Linux', mobile: false },
      userAgent:
        'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Valve Steam Gamepad/1700000000 Chrome/109.0.5414.120',
    });

    const { gameRepository, ui } = renderApp({ path: '/library', cloudMode: true });
    const actionBtn = await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}zelda-botw`);
    expect(actionBtn).toHaveTextContent('Download for Steam Deck');
    expect(actionBtn).toHaveTextContent('1.11 GB');
    expect(actionBtn.querySelector('[data-icon="steamdeck"]')).toBeInTheDocument();

    await ui.click(actionBtn);
    await expect.poll(() => downloads).toEqual(['/api/v1/games/zelda-botw/download?os=steamdeck']);

    await ui.click(screen.getByTestId(`${T.MAIN_LIBRARY_GAME_EXPORT_PREFIX}zelda-botw`));
    await waitFor(() => {
      expect(gameRepository.exportedCloudCalls).toEqual([
        { gameId: 'zelda-botw', os: 'steamdeck', artifactId: undefined, background: false },
      ]);
    });
  });

  it('opens Game Detail on Steam Deck with Steam Deck active and downloads Steam Deck', async () => {
    stubClientNavigator({
      userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 SteamOS/3.6',
    });

    const { ui } = renderApp({ path: '/games/zelda-botw' });
    const downloadBtn = await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_DOWNLOAD);
    expect(downloadBtn).toHaveTextContent('Download for Steam Deck');
    expect(screen.getByTestId(`${T.MAIN_GAME_DETAIL_OS_PREFIX}steamdeck`)).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.getByText(/Steam Deck.*1\.11 GB/)).toBeInTheDocument();

    await ui.click(downloadBtn);
    await expect.poll(() => downloads).toEqual(['/api/v1/games/zelda-botw/download?os=steamdeck']);
  });

  it('falls back to Linux in Game Detail on Steam Deck when Steam Deck build is missing', async () => {
    stubClientNavigator({
      userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 SteamOS/3.6',
    });
    const noDeckGame: Game = {
      ...MULTI_OS_GAME,
      os_ready: { windows: true, linux: true, steamdeck: false, macos: false },
    };

    renderApp({ path: '/games/zelda-botw', game: noDeckGame });
    const downloadBtn = await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_DOWNLOAD);
    expect(downloadBtn).toHaveTextContent('Download for Linux');
    expect(screen.getByTestId(`${T.MAIN_GAME_DETAIL_OS_PREFIX}linux`)).toHaveAttribute(
      'aria-pressed',
      'true',
    );
  });

  it('falls back to Windows on Steam Deck when neither Steam Deck nor Linux build is ready', async () => {
    stubClientNavigator({
      userAgent: 'Mozilla/5.0 (X11; Linux x86_64; Steam Deck) AppleWebKit/537.36',
    });
    const windowsOnlyGame: Game = {
      ...MULTI_OS_GAME,
      os_ready: { windows: true, linux: false, steamdeck: false, macos: false },
      builds: [MULTI_OS_GAME.builds![0]],
    };

    renderApp({ path: '/games/zelda-botw', game: windowsOnlyGame });
    const downloadBtn = await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_DOWNLOAD);
    expect(downloadBtn).toHaveTextContent('Download for Windows');
    expect(screen.getByTestId(`${T.MAIN_GAME_DETAIL_OS_PREFIX}windows`)).toHaveAttribute(
      'aria-pressed',
      'true',
    );
  });

  it('treats Android as default Windows preference rather than Linux desktop', async () => {
    stubClientNavigator({
      userAgent:
        'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36',
      platform: 'Linux armv8l',
    });

    renderApp({ path: '/library' });
    const actionBtn = await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}zelda-botw`);
    expect(actionBtn).toHaveTextContent('Download for Windows');
    expect(actionBtn.querySelector('[data-icon="windows"]')).toBeInTheDocument();
  });

  it.each([
    {
      lang: 'en' as const,
      ua: 'Mozilla/5.0 (X11; Linux x86_64)',
      expected: 'Download for Linux',
      aria: 'Download for Linux — The Legend of Zelda: Breath of the Wild',
    },
    {
      lang: 'es' as const,
      ua: 'Mozilla/5.0 (X11; Linux x86_64)',
      expected: 'Descargar para Linux',
      aria: 'Descargar para Linux — The Legend of Zelda: Breath of the Wild',
    },
    {
      lang: 'es' as const,
      ua: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)',
      expected: 'Descargar para Windows',
      aria: 'Descargar para Windows — The Legend of Zelda: Breath of the Wild',
    },
    {
      lang: 'es' as const,
      ua: 'Mozilla/5.0 (X11; Linux x86_64) SteamOS/3.6',
      expected: 'Descargar para Steam Deck',
      aria: 'Descargar para Steam Deck — The Legend of Zelda: Breath of the Wild',
    },
  ])(
    'renders localized Library button label "$expected" in $lang',
    async ({ lang, ua, expected, aria }) => {
      stubClientNavigator({ userAgent: ua });

      renderApp({ path: '/library', lang });
      const actionBtn = await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}zelda-botw`);
      expect(actionBtn).toHaveTextContent(expected);
      expect(actionBtn).toHaveAccessibleName(aria);
    },
  );

  it.each([
    {
      lang: 'en' as const,
      ua: 'Mozilla/5.0 (X11; Linux x86_64)',
      expected: 'Download for Linux',
    },
    {
      lang: 'es' as const,
      ua: 'Mozilla/5.0 (X11; Linux x86_64)',
      expected: 'Descargar para Linux',
    },
    {
      lang: 'es' as const,
      ua: 'Mozilla/5.0 (X11; Linux x86_64) SteamOS/3.6',
      expected: 'Descargar para Steam Deck',
    },
  ])(
    'renders localized Game Detail button label "$expected" in $lang',
    async ({ lang, ua, expected }) => {
      stubClientNavigator({ userAgent: ua });

      renderApp({ path: '/games/zelda-botw', lang });
      const downloadBtn = await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_DOWNLOAD);
      expect(downloadBtn).toHaveTextContent(expected);
    },
  );

  it.each(['/library', '/games/zelda-botw'])('says in %s why a download could not start', async (path) => {
    const { gameRepository, ui } = renderApp({ path });
    gameRepository.downloadError = new HttpError(405);
    const testId = path === '/library' ? `${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}zelda-botw` : T.MAIN_GAME_DETAIL_BTN_DOWNLOAD;
    await ui.click(await screen.findByTestId(testId));
    expect(await screen.findByText(/does not have this function yet/)).toBeInTheDocument();
    expect(downloads).toEqual([]);
  });
});
