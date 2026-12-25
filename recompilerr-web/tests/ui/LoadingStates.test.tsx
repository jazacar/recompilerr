import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { AuthStatus } from '../../src/data/model/AuthStatus';
import type { ConsoleInfo } from '../../src/data/model/ConsoleInfo';
import type { Game } from '../../src/data/model/Game';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { NetworkError } from '../../src/data/remote/NetworkError';
import { RequestActivity } from '../../src/data/remote/RequestActivity';
import { RecompilerrTestTags as T } from '../../src/util/RecompilerrTestTags';
import { Deferred } from '../fakes/Deferred';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { SlowGameRepository } from '../fakes/SlowGameRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const ADMIN: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin',
  initials: 'AD',
  role: 'ADMIN',
  active: true,
};

const game = (id: string, status: Game['status'] = 'uncompiled'): Game => ({
  id,
  console_id: 'switch',
  title: `Game ${id}`,
  title_id: '0100000000010000',
  status,
  progress: 0,
  phase_index: 0,
  updated_at: '2026-12-20T10:00:00Z',
  has_build: false,
  os_ready: { windows: false, linux: false, macos: false },
  builds: [],
  logs: [],
});

function open(
  path: string,
  gameRepository: FakeGameRepository = new FakeGameRepository(),
  authRepository: FakeAuthRepository = new FakeAuthRepository({ initialUser: ADMIN }),
  lang?: LanguageCode,
) {
  const requestActivity = new RequestActivity();
  const view = renderWithProviders({
    container: {
      authRepository,
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN]),
      requestActivity,
    },
    initialEntries: [path],
    lang,
  });
  return { requestActivity, view };
}

function expectAnnouncedSkeleton(skeleton: HTMLElement, label: string) {
  expect(skeleton).toHaveAttribute('aria-busy', 'true');
  expect(within(skeleton).getByRole('status')).toHaveTextContent(label);
  for (const block of skeleton.querySelectorAll('.skeleton-block')) {
    expect(block.closest('[aria-hidden="true"]')).not.toBeNull();
  }
}

describe('Global loading bar', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('shows only for requests that take a moment, and joins consecutive ones', async () => {
    const { requestActivity } = open('/library');
    await screen.findByTestId(T.MAIN_LIBRARY_EMPTY_STATE);
    vi.useFakeTimers();
    const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms));
    const bar = () => screen.queryByTestId(T.MAIN_SHELL_TOP_LOADING_BAR);
    const begin = () => {
      let end = () => undefined as void;
      act(() => {
        end = requestActivity.begin();
      });
      return () => act(() => end());
    };

    const endQuick = begin();
    wait(100);
    endQuick();
    wait(1000);
    expect(bar()).not.toBeInTheDocument();

    const endSlow = begin();
    wait(149);
    expect(bar()).not.toBeInTheDocument();
    wait(1);
    expect(within(bar()!).getByRole('progressbar', { name: 'Loading...' })).toBeInTheDocument();
    endSlow();
    wait(100);
    const endNext = begin();
    wait(1000);
    expect(bar()).toBeInTheDocument();
    endNext();
    wait(200);
    expect(bar()).not.toBeInTheDocument();
  });
});

describe('Loading placeholders', () => {
  it('shows a progress bar while the application starts', async () => {
    const status = new Deferred<AuthStatus>();
    const auth = new FakeAuthRepository({ initialUser: ADMIN });
    auth.getStatus = () => status.promise;
    open('/library', undefined, auth);

    const boot = screen.getByTestId(T.APP_BOOT_PROGRESS);
    expect(within(boot).getByRole('progressbar', { name: 'Loading...' })).toBeInTheDocument();
    status.resolve({ needs_setup: false, version: 'v1' });
    expect(await screen.findByTestId(T.MAIN_LIBRARY_SCREEN)).toBeInTheDocument();
  });

  it('follows the view mode of the library', async () => {
    const consoles = new Deferred<ConsoleInfo[]>();
    const games = new FakeGameRepository({ games: [game('a')] });
    const list = await games.listConsoles();
    games.listConsoles = () => consoles.promise;
    open('/library', games);

    expectAnnouncedSkeleton(
      await screen.findByTestId(T.MAIN_LIBRARY_GRID_SKELETON),
      'Loading library',
    );
    expect(screen.getByTestId(T.MAIN_LIBRARY_TABS_SKELETON)).toBeInTheDocument();
    fireEvent.click(screen.getByTestId(T.MAIN_LIBRARY_VIEW_LIST_BTN));
    expectAnnouncedSkeleton(
      screen.getByTestId(T.MAIN_LIBRARY_LIST_SKELETON),
      'Loading library',
    );
    expect(screen.queryByTestId(T.MAIN_LIBRARY_GRID_SKELETON)).not.toBeInTheDocument();

    consoles.resolve(list);
    expect(await screen.findByTestId(T.MAIN_LIBRARY_GAMES_LIST)).toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_LIBRARY_LIST_SKELETON)).not.toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_LIBRARY_TABS_SKELETON)).not.toBeInTheDocument();
  });

  it('shows the skeleton of a game until it arrives', async () => {
    const answer = new Deferred<Game>();
    const games = new FakeGameRepository();
    games.getGame = () => answer.promise;
    open('/games/a', games);

    expectAnnouncedSkeleton(
      await screen.findByTestId(T.MAIN_GAME_DETAIL_SKELETON),
      'Loading game',
    );
    answer.resolve(game('a'));
    expect(await screen.findByTestId(T.MAIN_GAME_DETAIL_SCREEN)).toBeInTheDocument();
  });
});

describe('Pending game actions', () => {
  it('blocks only the busy game of the library, from the first click', async () => {
    const games = new SlowGameRepository({ games: [game('a'), game('b', 'failed')] });
    open('/library', games);
    const button = (id: string) =>
      screen.getByTestId(`${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}${id}`);

    await screen.findByTestId(T.MAIN_LIBRARY_GAMES_GRID);
    const a = button('a');
    // Two clicks before React can render the disabled button
    act(() => {
      a.click();
      a.click();
    });
    expect(games.calls).toEqual(['recompile:a']);
    expect(a).toBeDisabled();
    expect(a).toHaveAttribute('aria-busy', 'true');
    expect(a).toHaveAccessibleName('Recompile');
    const menu = screen.getByTestId(`${T.MAIN_LIBRARY_GAME_MENU_PREFIX}a`);
    expect(menu).toHaveAttribute('aria-busy', 'true');
    expect(menu).toHaveAccessibleName(/Game a/);

    expect(button('b')).toBeEnabled();
    fireEvent.click(button('b'));
    expect(games.calls).toEqual(['recompile:a', 'recompile:b']);

    await act(async () => games.releaseNext());
    await waitFor(() => expect(menu).not.toHaveAttribute('aria-busy'));
    expect(button('b')).toBeDisabled();
  });

  it.each([
    ['/library', 'en', /could not connect to the server/i],
    ['/library', 'es', /no se ha podido conectar con el servidor/i],
    ['/games/a', 'en', /could not connect to the server/i],
    ['/games/a', 'es', /no se ha podido conectar con el servidor/i],
  ] as const)('says why %s could not be loaded in %s', async (path, lang, message) => {
    const games = new FakeGameRepository({ games: [game('a')] });
    const offline = () => Promise.reject(new NetworkError('offline'));
    games.listGames = offline;
    games.getGame = offline;
    open(path, games, undefined, lang);
    expect(await screen.findByText(message)).toBeInTheDocument();
  });

  it('lets the action be tried again after an error', async () => {
    const games = new FakeGameRepository({ games: [game('a')] });
    const answer = new Deferred<Game>();
    games.recompileGame = () => answer.promise;
    open('/library', games);
    const a = await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_ACTION_PREFIX}a`);

    fireEvent.click(a);
    expect(a).toBeDisabled();
    await act(async () => answer.reject(new ApiError(503, 'Server is busy')));
    expect(await screen.findByText('Server is busy')).toBeInTheDocument();
    expect(a).toBeEnabled();
  });

  it('spins the pressed button of the game page and blocks the other build requests', async () => {
    const ui = userEvent.setup();
    const games = new SlowGameRepository({ games: [game('a')] });
    open('/games/a', games);
    const search = await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_SEARCH);
    const recompile = screen.getByTestId(T.MAIN_GAME_DETAIL_BTN_RECOMPILE);
    const name = search.textContent!;

    act(() => {
      search.click();
      search.click();
      recompile.click();
    });
    expect(games.calls).toEqual(['search:a']);
    expect(search).toHaveAttribute('aria-busy', 'true');
    expect(search).toHaveAccessibleName(name);
    expect(recompile).toBeDisabled();
    expect(recompile).not.toHaveAttribute('aria-busy');
    expect(screen.getByTestId(T.MAIN_GAME_DETAIL_BTN_EDIT)).toBeEnabled();

    await act(async () => games.releaseNext());
    await waitFor(() => expect(recompile).toBeEnabled());
    await ui.click(recompile);
    expect(recompile).toHaveAttribute('aria-busy', 'true');
    expect(games.calls).toEqual(['search:a', 'recompile:a']);
  });
});
