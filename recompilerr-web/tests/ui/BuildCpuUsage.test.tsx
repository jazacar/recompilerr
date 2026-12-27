import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { Link } from 'react-router-dom';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { GameStatus } from '../../src/data/model/GameStatus';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { AppRouter } from '../../src/ui/main/route/AppRouter';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { HeldDetailGameRepository } from '../fakes/HeldDetailGameRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const ADMIN: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin User',
  initials: 'AU',
  role: 'ADMIN',
  active: true,
};

const PLAYER: User = {
  id: 'u-player',
  username: 'player',
  display_name: 'Standard Player',
  initials: 'SP',
  role: 'USER',
  active: true,
};

function makeGame(status: GameStatus, id = 'game-cpu-1'): Game {
  return {
    id,
    console_id: 'switch',
    title: 'Metroid Sample',
    title_id: '0100000000010000',
    status,
    progress: status === 'recompiling' ? 60 : status === 'ready' ? 100 : 0,
    progress_label: status === 'recompiling' ? 'Compiling...' : undefined,
    phase_index: status === 'recompiling' ? 3 : status === 'ready' ? 5 : 0,
    build_activity:
      status === 'recompiling'
        ? {
            started_at: '2026-12-25T10:00:00Z',
            last_activity_at: '2026-12-25T10:02:00Z',
            indeterminate: false,
          }
        : null,
    updated_at: '2026-12-25T10:02:00Z',
    has_build: status === 'ready',
    os_ready: { windows: status === 'ready', linux: false, macos: false },
  };
}

function renderGameDetail(game: Game, user: User = ADMIN, lang: LanguageCode = 'en') {
  const gameRepository = new FakeGameRepository({ games: [game] });
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: user }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN, PLAYER]),
    },
    initialEntries: [`/games/${game.id}`],
    lang,
  });
  return { gameRepository };
}

function emitCpu(gameRepository: FakeGameRepository, gameId: string) {
  act(() => {
    gameRepository.emitEvent({
      type: 'build_metrics',
      payload: { game_id: gameId, cpu_percent: 78, cpu_cores_used: 3.1, cpu_cores_assigned: 4 },
    });
  });
}

/** Shows the game page of an admin with a build in progress and one CPU sample. */
async function renderCompilingGame(gameRepository: HeldDetailGameRepository) {
  const settingsRepository = new FakeSettingsRepository();
  const [first] = gameRepository.games;
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
      gameRepository,
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN]),
    },
    initialEntries: [`/games/${first.id}`],
    // The app routes wait for the session, so the page knows from the start that it is an admin
    ui: (
      <>
        <Link to="/games/game-cpu-2">other game</Link>
        <AppRouter />
      </>
    ),
  });
  await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_ACTIVITY);
  emitCpu(gameRepository, first.id);
  screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU);

  /** A change of storage mode makes the page load the same game again. */
  const reload = async () => {
    const held = gameRepository.holdDetail();
    const before = gameRepository.detailRequests;
    const status = await settingsRepository.getServerStatus();
    act(() => {
      gameRepository.emitEvent({
        type: 'server_status',
        payload: { ...status, storage_backend: 'cloud', active_cloud_provider: 'google_drive' },
      });
    });
    await waitFor(() => expect(gameRepository.detailRequests).toBe(before + 1));
    return held;
  };
  return { reload };
}

describe('Real-time build CPU usage indicator', () => {
  it('keeps the last sample while it reloads the same compiling game', async () => {
    const gameRepository = new HeldDetailGameRepository({ games: [makeGame('recompiling')] });
    const { reload } = await renderCompilingGame(gameRepository);

    const held = await reload();
    await act(async () => held.resolve());

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU),
    ).toHaveTextContent('CPU: 78% (3.1 / 4 cores)');
  });

  it('drops the sample when the reloaded game no longer compiles', async () => {
    const gameRepository = new HeldDetailGameRepository({ games: [makeGame('recompiling')] });
    const { reload } = await renderCompilingGame(gameRepository);

    const held = await reload();
    gameRepository.games = [makeGame('ready')];
    await act(async () => held.resolve());

    await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_SCREEN);
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU),
    ).not.toBeInTheDocument();
  });

  it('does not carry the sample over to another compiling game', async () => {
    const gameRepository = new HeldDetailGameRepository({
      games: [makeGame('recompiling'), makeGame('recompiling', 'game-cpu-2')],
    });
    await renderCompilingGame(gameRepository);

    fireEvent.click(screen.getByRole('link', { name: 'other game' }));

    await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_ACTIVITY);
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU),
    ).not.toBeInTheDocument();
  });

  it('stays hidden for standard USER accounts even if build_metrics arrives', async () => {
    const game = makeGame('recompiling');
    const { gameRepository } = renderGameDetail(game, PLAYER);
    await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_SCREEN);

    act(() => {
      gameRepository.emitEvent({
        type: 'build_metrics',
        payload: {
          game_id: game.id,
          cpu_percent: 78,
          cpu_cores_used: 3.12,
          cpu_cores_assigned: 4,
        },
      });
    });

    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU),
    ).not.toBeInTheDocument();
  });

  it.each<GameStatus>(['ready', 'queued', 'failed', 'uncompiled'])(
    'stays hidden when game status is %s',
    async (status) => {
      const game = makeGame(status);
      const { gameRepository } = renderGameDetail(game, ADMIN);
      await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_SCREEN);

      act(() => {
        gameRepository.emitEvent({
          type: 'build_metrics',
          payload: {
            game_id: game.id,
            cpu_percent: 82,
            cpu_cores_used: 3.3,
            cpu_cores_assigned: 4,
          },
        });
      });

      expect(
        screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU),
      ).not.toBeInTheDocument();
    },
  );

  it('renders, updates live for the open game, and ignores metrics from other games', async () => {
    const game = makeGame('recompiling');
    const { gameRepository } = renderGameDetail(game, ADMIN, 'en');
    await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_ACTIVITY);

    // Hidden before any sample arrives
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU),
    ).not.toBeInTheDocument();

    // Ignore events for another game_id
    act(() => {
      gameRepository.emitEvent({
        type: 'build_metrics',
        payload: {
          game_id: 'other-game',
          cpu_percent: 95,
          cpu_cores_used: 3.8,
          cpu_cores_assigned: 4,
        },
      });
    });
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU),
    ).not.toBeInTheDocument();

    // First sample for the open game
    act(() => {
      gameRepository.emitEvent({
        type: 'build_metrics',
        payload: {
          game_id: game.id,
          cpu_percent: 78,
          cpu_cores_used: 3.12,
          cpu_cores_assigned: 4,
        },
      });
    });
    const cpuPill = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU);
    expect(cpuPill).toHaveTextContent('CPU: 78% (3.1 / 4 cores)');
    expect(cpuPill).toHaveAttribute('data-load', 'high');

    // Live update dropping to idle load
    act(() => {
      gameRepository.emitEvent({
        type: 'build_metrics',
        payload: {
          game_id: game.id,
          cpu_percent: 5,
          cpu_cores_used: 0.2,
          cpu_cores_assigned: 4,
        },
      });
    });
    expect(cpuPill).toHaveTextContent('CPU: 5% (0.2 / 4 cores)');
    expect(cpuPill).toHaveAttribute('data-load', 'idle');

    // Singular core phrasing
    act(() => {
      gameRepository.emitEvent({
        type: 'build_metrics',
        payload: {
          game_id: game.id,
          cpu_percent: 85,
          cpu_cores_used: 0.85,
          cpu_cores_assigned: 1,
        },
      });
    });
    expect(cpuPill).toHaveTextContent('CPU: 85% (0.9 / 1 core)');
  });

  it.each<GameStatus>(['ready', 'failed', 'uncompiled'])(
    'disappears cleanly when game_updated transitions status to %s',
    async (nextStatus) => {
      const game = makeGame('recompiling');
      const { gameRepository } = renderGameDetail(game, ADMIN, 'en');
      await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_ACTIVITY);

      act(() => {
        gameRepository.emitEvent({
          type: 'build_metrics',
          payload: {
            game_id: game.id,
            cpu_percent: 78,
            cpu_cores_used: 3.1,
            cpu_cores_assigned: 4,
          },
        });
      });
      expect(
        screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU),
      ).toHaveTextContent('CPU: 78% (3.1 / 4 cores)');

      act(() => {
        gameRepository.emitEvent({
          type: 'game_updated',
          payload: makeGame(nextStatus, game.id),
        });
      });
      expect(
        screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU),
      ).not.toBeInTheDocument();
    },
  );

  it('renders localized Spanish labels in ES mode', async () => {
    const game = makeGame('recompiling');
    const { gameRepository } = renderGameDetail(game, ADMIN, 'es');
    await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_ACTIVITY);

    act(() => {
      gameRepository.emitEvent({
        type: 'build_metrics',
        payload: {
          game_id: game.id,
          cpu_percent: 78,
          cpu_cores_used: 3.1,
          cpu_cores_assigned: 4,
        },
      });
    });
    const cpuPill = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU);
    expect(cpuPill).toHaveTextContent('CPU: 78% (3.1 / 4 núcleos)');

    act(() => {
      gameRepository.emitEvent({
        type: 'build_metrics',
        payload: {
          game_id: game.id,
          cpu_percent: 85,
          cpu_cores_used: 0.9,
          cpu_cores_assigned: 1,
        },
      });
    });
    expect(cpuPill).toHaveTextContent('CPU: 85% (0.9 / 1 núcleo)');
  });
});
