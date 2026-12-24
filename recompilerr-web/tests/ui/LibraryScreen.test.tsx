import { screen, waitFor, within } from '@testing-library/react';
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

const SAMPLE_GAMES: Game[] = [
  {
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
  },
  {
    id: 'mario-odyssey',
    console_id: 'switch',
    title: 'Super Mario Odyssey',
    initials: 'MO',
    title_id: '0100000000010000',
    status: 'recompiling',
    progress: 64,
    phase_index: 3,
    updated_at: '2026-12-21',
    latest_build_size_bytes: 1_267_015_680,
    latest_build_at: '2026-12-11T02:29:04Z',
    has_build: true,
    os_ready: { windows: true, linux: false, macos: false },
  },
  {
    id: 'smash-ultimate',
    console_id: 'switch',
    title: 'Super Smash Bros. Ultimate',
    initials: 'SS',
    title_id: '01006A800016E000',
    status: 'failed',
    progress: 78,
    phase_index: 3,
    updated_at: '2026-12-20',
    has_build: false,
    os_ready: { windows: false, linux: false, macos: false },
  },
];

describe('LibraryScreen (RBAC, filters, search, sort, grid/list, consoles)', () => {
  it('shows admin controls and supports search, filter, sort, view mode, and console tabs for ADMIN', async () => {
    const user = userEvent.setup();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository({ games: SAMPLE_GAMES }),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER, STANDARD_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/library'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_LIBRARY_GAMES_GRID),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_BTN_ADD_GAME),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_MENU_PREFIX}zelda-botw`),
    ).toBeInTheDocument();

    // Filter by status: error
    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_FILTER_CHIP_PREFIX}error`),
    );
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}smash-ultimate`),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}zelda-botw`),
    ).not.toBeInTheDocument();

    // Reset filter to all and search by TitleID
    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_FILTER_CHIP_PREFIX}all`),
    );
    await user.type(
      screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_SEARCH_INPUT),
      '0100000000010000',
    );
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}mario-odyssey`),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}zelda-botw`),
    ).not.toBeInTheDocument();

    // Clear search and sort alphabetically
    await user.clear(screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_SEARCH_INPUT));
    await user.selectOptions(
      screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_SORT_SELECT),
      'alpha',
    );
    const grid = screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_GAMES_GRID);
    const cards = within(grid).getAllByRole('article');
    expect(cards[0]).toHaveTextContent('Super Mario Odyssey');

    // Switch to list view
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_VIEW_LIST_BTN));
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_GAMES_LIST)).toBeInTheDocument();

    // Switch console tab to N64 (empty)
    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_CONSOLE_TAB_PREFIX}n64`),
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_EMPTY_STATE)).toBeInTheDocument();
  });

  it('forces the build only from the "Force recompilation" menu entry', async () => {
    const user = userEvent.setup();
    const gameRepository = new FakeGameRepository({
      games: [{ ...SAMPLE_GAMES[0], id: 'new-game', status: 'uncompiled', has_build: false }],
    });
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };
    renderWithProviders({ container, initialEntries: ['/library'] });

    await user.click(await screen.findByRole('button', { name: 'Recompile' }));
    await waitFor(() => {
      expect(gameRepository.recompileCalls).toEqual([{ id: 'new-game', force: false }]);
    });
    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_MENU_PREFIX}new-game`),
    );
    await user.click(await screen.findByText('Force recompilation'));
    await waitFor(() => {
      expect(gameRepository.recompileCalls[1]).toEqual({ id: 'new-game', force: true });
    });
  });

  it('hides admin upload button and card menus for standard USER', async () => {
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
      gameRepository: new FakeGameRepository({ games: SAMPLE_GAMES }),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER, STANDARD_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/library'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_LIBRARY_GAMES_GRID),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_LIBRARY_BTN_ADD_GAME),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_MENU_PREFIX}zelda-botw`),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_SHELL_NAV_USERS),
    ).not.toBeInTheDocument();
  });

  it('allows ADMIN to import a ROM directly from Google Drive inside Upload modal', async () => {
    const user = userEvent.setup();
    const gameRepository = new FakeGameRepository({ games: SAMPLE_GAMES });
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository({
        cloudConnected: true,
        storageBackend: 'cloud',
      }),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/library'] });

    const addBtn = await screen.findByTestId(RecompilerrTestTags.MAIN_LIBRARY_BTN_ADD_GAME);
    await user.click(addBtn);

    const cloudSourceBtn = await screen.findByTestId(
      RecompilerrTestTags.MODAL_UPLOAD_SOURCE_CLOUD,
    );
    await user.click(cloudSourceBtn);

    const driveZipBtn = await screen.findByTestId(
      `${RecompilerrTestTags.MODAL_UPLOAD_CLOUD_FILE_PREFIX}drive-file-1`,
    );
    await user.click(driveZipBtn);

    await user.click(screen.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_CLOUD_IMPORT_BTN));

    await waitFor(() => {
      expect(gameRepository.importedCloudRequests).toHaveLength(1);
      expect(gameRepository.importedCloudRequests[0].file_id).toBe('drive-file-1');
    });
    expect((await screen.findAllByText('Pikmin 4')).length).toBeGreaterThan(0);
  });
});
