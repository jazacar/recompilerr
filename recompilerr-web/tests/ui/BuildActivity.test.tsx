import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { User } from '../../src/data/model/User';
import { I18nProvider } from '../../src/i18n/I18nContext';
import { BuildActivityLine } from '../../src/ui/main/gameDetail/components/BuildActivityLine';
import { FormatHelper } from '../../src/util/FormatHelper';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const BUILDING_GAME: Game = {
  id: 'sample-game',
  console_id: 'switch',
  title: 'Sample Game',
  title_id: '0100000000010000',
  status: 'recompiling',
  progress: 40,
  progress_label: 'OpenCode building...',
  phase_index: 3,
  build_activity: {
    started_at: '2026-12-24T08:00:00Z',
    last_activity_at: '2026-12-24T08:11:52Z',
    indeterminate: true,
  },
  updated_at: '2026-12-24T08:11:52Z',
  has_build: false,
  os_ready: { windows: false, linux: false, macos: false },
};

const ADMIN: User = {
  id: 'u-1',
  username: 'tester',
  display_name: 'Tester',
  initials: 'TE',
  role: 'ADMIN',
  active: true,
};

function renderApp(game: Game, path: string) {
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
      gameRepository: new FakeGameRepository({ games: [game] }),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN]),
    },
    initialEntries: [path],
  });
}

const progressBar = () => screen.findByRole('progressbar', { name: /Sample Game|compiling/i });

describe('Activity of a running build', () => {
  afterEach(() => vi.useRealTimers());

  it('shows no percentage while the progress is unknown', async () => {
    renderApp(BUILDING_GAME, `/games/${BUILDING_GAME.id}`);
    expect(await progressBar()).not.toHaveAttribute('aria-valuenow');
    expect(screen.queryByText('40%')).not.toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_ACTIVITY),
    ).toHaveTextContent('OpenCode building...');
  });

  it('shows no percentage in the library either', async () => {
    renderApp(BUILDING_GAME, '/library');
    await screen.findByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}sample-game`);
    expect(await progressBar()).not.toHaveAttribute('aria-valuenow');
    expect(screen.queryByText(/40%/)).not.toBeInTheDocument();
  });

  it('shows the percentage of a known step', async () => {
    const activity = { ...BUILDING_GAME.build_activity!, indeterminate: false };
    renderApp({ ...BUILDING_GAME, build_activity: activity }, `/games/${BUILDING_GAME.id}`);
    expect(await progressBar()).toHaveAttribute('aria-valuenow', '40');
    expect(screen.getByText('40%')).toBeInTheDocument();
  });

  it('advances the clocks without new data', () => {
    vi.useFakeTimers({ now: new Date('2026-12-24T08:12:00Z') });
    render(
      <I18nProvider initialLang="en">
        <BuildActivityLine activity={BUILDING_GAME.build_activity!} step="Compiling..." />
      </I18nProvider>,
    );
    const line = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_ACTIVITY);
    expect(line).toHaveTextContent('Running for 12m 0s · Last output 8s ago');
    act(() => vi.advanceTimersByTime(3000));
    expect(line).toHaveTextContent('Running for 12m 3s · Last output 11s ago');
  });

  it('never shows a negative time', () => {
    const now = Date.parse('2026-12-24T07:59:00Z');
    expect(FormatHelper.formatElapsed('2026-12-24T08:00:00Z', now)).toBe('0s');
    expect(FormatHelper.formatElapsed('2026-12-24T05:55:00Z', now)).toBe('2h 4m');
  });

  it('shows the active target platform and position in Game Detail for both ADMIN and USER', async () => {
    const multiGame: Game = {
      ...BUILDING_GAME,
      build_activity: {
        ...BUILDING_GAME.build_activity!,
        indeterminate: false,
        target_os: 'linux',
        target_index: 2,
        target_total: 3,
      },
    };
    const standardUser: User = {
      id: 'u-2',
      username: 'user',
      display_name: 'Standard User',
      initials: 'SU',
      role: 'USER',
      active: true,
    };

    const { unmount } = renderWithProviders({
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
        gameRepository: new FakeGameRepository({ games: [multiGame] }),
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository([ADMIN]),
      },
      initialEntries: [`/games/${multiGame.id}`],
      lang: 'en',
    });
    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_TARGET),
    ).toHaveTextContent('Building for Linux (2/3)');
    unmount();

    renderWithProviders({
      container: {
        authRepository: new FakeAuthRepository({ initialUser: standardUser }),
        gameRepository: new FakeGameRepository({ games: [multiGame] }),
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository([standardUser]),
      },
      initialEntries: [`/games/${multiGame.id}`],
      lang: 'es',
    });
    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_TARGET),
    ).toHaveTextContent('Compilando para Linux (2/3)');
  });

  it('shows the active target platform in the Library grid and list views', async () => {
    const multiGame: Game = {
      ...BUILDING_GAME,
      build_activity: {
        ...BUILDING_GAME.build_activity!,
        indeterminate: false,
        target_os: 'steamdeck',
        target_index: 2,
        target_total: 2,
      },
    };
    const { unmount } = renderWithProviders({
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
        gameRepository: new FakeGameRepository({ games: [multiGame] }),
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository([ADMIN]),
      },
      initialEntries: ['/library'],
      lang: 'en',
    });
    expect(await screen.findByText('Steam Deck (2/2) · 40%')).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_VIEW_LIST_BTN));
    expect(await screen.findByText('Building for Steam Deck (2/2)')).toBeInTheDocument();
    unmount();

    const indeterminateGame: Game = {
      ...BUILDING_GAME,
      build_activity: {
        ...BUILDING_GAME.build_activity!,
        indeterminate: true,
        target_os: 'windows',
        target_index: 1,
        target_total: 1,
      },
    };
    renderWithProviders({
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
        gameRepository: new FakeGameRepository({ games: [indeterminateGame] }),
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository([ADMIN]),
      },
      initialEntries: ['/library'],
      lang: 'en',
    });
    expect(await screen.findByText('Compiling Windows...')).toBeInTheDocument();
  });
});
