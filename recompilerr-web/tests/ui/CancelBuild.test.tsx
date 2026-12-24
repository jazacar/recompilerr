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

const BUILDING_GAME: Game = {
  id: 'sample-game',
  console_id: 'switch',
  title: 'Sample Game',
  title_id: '0100000000010000',
  status: 'recompiling',
  progress: 65,
  progress_label: 'OpenCode building...',
  phase_index: 3,
  stalled_since: '2026-12-24T08:00:00Z',
  updated_at: '2026-12-24T08:15:00Z',
  has_build: true,
  os_ready: { windows: true, linux: false, macos: false },
};

function renderGame(role: User['role'], game: Game) {
  const user: User = {
    id: 'u-1',
    username: 'tester',
    display_name: 'Tester',
    initials: 'TE',
    role,
    active: true,
  };
  const gameRepository = new FakeGameRepository({ games: [game] });
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: user }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([user]),
    },
    initialEntries: [`/games/${game.id}`],
  });
  return gameRepository;
}

describe('Build cancellation and stall notice', () => {
  it('cancels a silent build only after confirmation', async () => {
    const gameRepository = renderGame('ADMIN', BUILDING_GAME);
    const user = userEvent.setup();

    const notice = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_STALL_NOTICE);
    expect(notice).toHaveTextContent('OpenCode building...');

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_CANCEL_BUILD));
    expect(gameRepository.games[0].status).toBe('recompiling');
    const dialogs = screen.getAllByTestId(RecompilerrTestTags.MODAL_CONFIRM_ACCEPT);
    await user.click(dialogs[dialogs.length - 1]);

    await waitFor(() => expect(gameRepository.games[0].status).toBe('ready'));
    await waitFor(() => {
      expect(
        screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_CANCEL_BUILD),
      ).not.toBeInTheDocument();
    });
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_STALL_NOTICE),
    ).not.toBeInTheDocument();
  });

  it('shows the notice but not the cancel button to a standard USER', async () => {
    renderGame('USER', BUILDING_GAME);
    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_STALL_NOTICE),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_CANCEL_BUILD),
    ).not.toBeInTheDocument();
  });

  it('offers to cancel a queued build', async () => {
    renderGame('ADMIN', { ...BUILDING_GAME, status: 'queued', stalled_since: null });
    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_CANCEL_BUILD),
    ).toBeInTheDocument();
  });
});
