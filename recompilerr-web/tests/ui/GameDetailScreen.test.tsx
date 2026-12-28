import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { User } from '../../src/data/model/User';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const ADMIN_USER: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Carlos Méndez',
  initials: 'CM',
  role: 'ADMIN',
  active: true,
};

const STANDARD_USER: User = {
  id: 'u-elena',
  username: 'elena',
  display_name: 'Elena Ruiz',
  initials: 'ER',
  role: 'USER',
  active: true,
};

const DETAILED_GAME: Game = {
  id: 'zelda-botw',
  console_id: 'switch',
  title: 'The Legend of Zelda: Breath of the Wild',
  initials: 'ZB',
  title_id: '01007EF00011E000',
  status: 'ready',
  progress: 100,
  phase_index: 5,
  updated_at: '2026-12-19',
  latest_build_size_bytes: 1_524_713_390,
  latest_build_at: '2026-12-19T02:29:04Z',
  has_build: true,
  os_ready: { windows: true, linux: false, macos: false },
  repo: {
    name: 'nx-static/botw-recomp',
    url: 'https://github.com/nx-static/botw-recomp',
    commit_hash: 'a84c91f',
    version: 'v0.9.4',
  },
  improvements: ['Stable 60 FPS via AOT shader cache.'],
  strategy: {
    deps: 'Clang 19, Ninja, SDL3',
    command: 'cmake -B build && ninja -C build',
    packaging: 'Portable Win64 zip',
  },
  builds: [
    {
      id: 'b-1',
      version: 'v0.9.4',
      commit_hash: 'a84c91f',
      target_os: 'windows',
      size_bytes: 1_524_713_390,
      created_at: '2026-12-19T02:29:04Z',
      is_current: true,
    },
  ],
  logs: [{ level: 'ok', ts: '02:29:04', msg: '[Packager] Created portable zip.' }],
};

describe('GameDetailScreen (ADMIN vs USER)', () => {
  it('shows admin controls, build strategy accordion, and technical logs for ADMIN', async () => {
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository({ games: [DETAILED_GAME] }),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/games/zelda-botw'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_SCREEN),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_ADMIN_ACTIONS),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_STRATEGY_ACCORDION),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_CONSOLE),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_DOWNLOAD),
    ).toBeInTheDocument();

    const user = userEvent.setup();
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_EDIT));
    const fetchBtn = await screen.findByTestId(
      RecompilerrTestTags.MODAL_EDIT_GAME_FETCH_COVER_BTN,
    );
    await user.click(fetchBtn);
    await waitFor(() => {
      expect(container.gameRepository.games[0].cover_url).toBe(
        '/api/v1/games/zelda-botw/cover?v=online',
      );
    });
  });

  it('hides technical logs and strategy for standard USER and shows simplified summary + download', async () => {
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
      gameRepository: new FakeGameRepository({ games: [DETAILED_GAME] }),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([STANDARD_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/games/zelda-botw'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_SCREEN),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_DOWNLOAD),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_SIMPLIFIED),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_ADMIN_ACTIONS),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_STRATEGY_ACCORDION),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_CONSOLE),
    ).not.toBeInTheDocument();
  });

  it('shows the save to the cloud action in cloud mode and exports build for standard USER', async () => {
    const user = userEvent.setup();
    const gameRepository = new FakeGameRepository({ games: [DETAILED_GAME] });
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository({
        cloudConnected: true,
        storageBackend: 'cloud',
      }),
      userRepository: new FakeUserRepository([STANDARD_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/games/zelda-botw'] });

    const exportBtn = await screen.findByTestId(
      RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD,
    );
    await user.click(exportBtn);

    await waitFor(() => {
      expect(gameRepository.exportedCloudCalls).toEqual([
        { gameId: 'zelda-botw', os: 'windows', artifactId: undefined, background: false },
      ]);
    });
  });

  it('switches between Windows, Linux and Steam Deck targets and exports selected Steam Deck build to Drive', async () => {
    const user = userEvent.setup();
    const multiOsGame: Game = {
      ...DETAILED_GAME,
      os_ready: { windows: true, linux: true, steamdeck: true, macos: false },
      builds: [
        ...(DETAILED_GAME.builds ?? []),
        {
          id: 'b-linux',
          version: 'v0.9.4',
          commit_hash: 'a84c91f',
          target_os: 'linux',
          size_bytes: 1_310_000_000,
          created_at: '2026-12-24T08:00:00Z',
          is_current: true,
        },
        {
          id: 'b-deck',
          version: 'v0.9.4',
          commit_hash: 'a84c91f',
          target_os: 'steamdeck',
          size_bytes: 1_295_000_000,
          created_at: '2026-12-24T08:15:00Z',
          is_current: true,
        },
      ],
    };

    const gameRepository = new FakeGameRepository({ games: [multiOsGame] });
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository({
        cloudConnected: true,
        storageBackend: 'cloud',
      }),
      userRepository: new FakeUserRepository([STANDARD_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/games/zelda-botw'] });

    const deckTab = await screen.findByTestId(
      `${RecompilerrTestTags.MAIN_GAME_DETAIL_OS_PREFIX}steamdeck`,
    );
    expect(deckTab).toBeEnabled();
    await user.click(deckTab);

    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_DOWNLOAD),
    ).toHaveTextContent('Steam Deck');

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD));

    await waitFor(() => {
      expect(gameRepository.exportedCloudCalls).toEqual([
        { gameId: 'zelda-botw', os: 'steamdeck', artifactId: undefined, background: false },
      ]);
    });
  });

  it.each([
    { lang: 'en', label: 'Packaging' },
    { lang: 'es', label: 'Empaquetando' },
  ] as const)('names the packaging step without a platform file type in $lang', async ({ lang, label }) => {
    const linuxGame: Game = {
      ...DETAILED_GAME,
      status: 'recompiling',
      progress: 90,
      phase_index: 4,
      os_ready: { windows: false, linux: true, macos: false },
      builds: [{ ...DETAILED_GAME.builds![0], target_os: 'linux' }],
    };
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository({ games: [linuxGame] }),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/games/zelda-botw'], lang });

    const detail = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_SCREEN);
    expect(screen.getByText(label)).toBeInTheDocument();
    expect(detail).not.toHaveTextContent('.exe');
  });

  it('applies truncation link class to per-platform repository links in OpenCode Intelligence', async () => {
    const multiPlatformGame: Game = {
      ...DETAILED_GAME,
      platform_repos: [
        {
          target_os: 'windows',
          status: 'found',
          repo: {
            name: 'some-org/very-long-windows-recompilation-project-repository',
            url: 'https://github.com/some-org/very-long-windows-recompilation-project-repository',
            commit_hash: 'a84c91f',
            version: 'v0.9.4',
          },
          improvements: [],
        },
        {
          target_os: 'linux',
          status: 'found',
          repo: {
            name: 'some-org/very-long-linux-recompilation-project-repository',
            url: 'https://github.com/some-org/very-long-linux-recompilation-project-repository',
            commit_hash: 'c0ffee1',
            version: 'v0.9.5',
          },
          improvements: [],
        },
      ],
    };
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository({ games: [multiPlatformGame] }),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/games/zelda-botw'] });

    const windowsRepoLink = await screen.findByRole('link', {
      name: /very-long-windows-recompilation-project-repository · a84c91f/,
    });
    const linuxRepoLink = screen.getByRole('link', {
      name: /very-long-linux-recompilation-project-repository · c0ffee1/,
    });
    expect(windowsRepoLink.closest('.opencode-platform-row')).not.toBeNull();
    expect(linuxRepoLink.closest('.opencode-platform-row')).not.toBeNull();
    expect(windowsRepoLink).toHaveClass('opencode-platform-row__repo-link');
    expect(linuxRepoLink).toHaveClass('opencode-platform-row__repo-link');
    expect(windowsRepoLink.querySelector('.od-truncate')).not.toBeNull();
    expect(linuxRepoLink.querySelector('.od-truncate')).not.toBeNull();
  });

  it.each([
    {
      lang: 'en',
      label: 'Search projects now',
      hint: 'Checks the current repository for updates and searches for new or better upstream projects.',
    },
    {
      lang: 'es',
      label: 'Buscar proyectos ahora',
      hint: 'Comprueba actualizaciones en el repositorio actual y busca proyectos nuevos o mejores.',
    },
  ] as const)(
    'labels the project search button consistently with the Library menu in $lang',
    async ({ lang, label, hint }) => {
      const container = {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository: new FakeGameRepository({ games: [DETAILED_GAME] }),
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository([ADMIN_USER]),
      };

      renderWithProviders({ container, initialEntries: ['/games/zelda-botw'], lang });

      const searchBtn = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_SEARCH);
      expect(searchBtn).toHaveTextContent(label);
      expect(searchBtn).toHaveAttribute('title', hint);
    },
  );
});
