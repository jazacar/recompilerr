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

const GAME: Game = {
  id: 'sample-game',
  console_id: 'switch',
  title: 'Sample Game',
  title_id: '01000000DEAD0000',
  status: 'ready',
  progress: 100,
  phase_index: 5,
  updated_at: '2026-12-24T08:15:00Z',
  has_build: true,
  os_ready: { windows: true, linux: false, macos: false },
};

const ADMIN: User = {
  id: 'u-1',
  username: 'tester',
  display_name: 'Tester',
  initials: 'TE',
  role: 'ADMIN',
  active: true,
};

async function openForm(game: Partial<Game> = {}) {
  const gameRepository = new FakeGameRepository({ games: [{ ...GAME, ...game }] });
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN]),
    },
    initialEntries: [`/games/${GAME.id}`],
  });
  const user = userEvent.setup();
  await user.click(await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_EDIT));
  const select = await screen.findByTestId(RecompilerrTestTags.MODAL_EDIT_GAME_CONSOLE_SELECT);
  const save = () => user.click(screen.getByTestId(RecompilerrTestTags.MODAL_EDIT_GAME_SAVE_BTN));
  return { gameRepository, user, select, save };
}

function openConfirmation(): HTMLElement | undefined {
  return screen
    .queryAllByTestId(RecompilerrTestTags.MODAL_CONFIRM_DIALOG)
    .find((dialog) => dialog.hasAttribute('open'));
}

function confirmation() {
  const dialog = openConfirmation();
  if (!dialog) throw new Error('no confirmation is open');
  return within(dialog);
}

describe('Console of an existing game', () => {
  it('changes only after a confirmation that says what happens to the builds', async () => {
    const { gameRepository, user, select, save } = await openForm();
    expect(within(select).queryByRole('option', { name: 'Nintendo 64' })).not.toBeInTheDocument();

    await user.selectOptions(select, 'switch2');
    await save();
    expect(gameRepository.updateRequests).toEqual([]);
    expect(confirmation().getByText(/may not work/)).toBeInTheDocument();
    expect(confirmation().getByText(/to Nintendo Switch 2\?/)).toBeInTheDocument();

    await user.click(confirmation().getByTestId(RecompilerrTestTags.MODAL_CONFIRM_CANCEL));
    expect(gameRepository.updateRequests).toEqual([]);

    await save();
    await user.click(confirmation().getByTestId(RecompilerrTestTags.MODAL_CONFIRM_ACCEPT));
    await waitFor(() => expect(gameRepository.games[0].console_id).toBe('switch2'));
    await waitFor(() => expect(gameRepository.searchCalls).toEqual([GAME.id]));
  });

  it('does not search again if the admin turns it off, nor names builds that do not exist', async () => {
    const { gameRepository, user, select, save } = await openForm({
      status: 'uncompiled',
      has_build: false,
    });
    await user.selectOptions(select, 'switch2');
    await user.click(screen.getByTestId(RecompilerrTestTags.MODAL_EDIT_GAME_SEARCH_AGAIN));
    await save();
    expect(confirmation().queryByText(/may not work/)).not.toBeInTheDocument();
    await user.click(confirmation().getByTestId(RecompilerrTestTags.MODAL_CONFIRM_ACCEPT));

    await screen.findByText('Game details updated');
    expect(gameRepository.games[0].console_id).toBe('switch2');
    expect(gameRepository.searchCalls).toEqual([]);
  });

  it('saves the other changes without a confirmation and without the console', async () => {
    const { gameRepository, user, select, save } = await openForm();
    await user.selectOptions(select, 'switch2');
    await user.selectOptions(select, 'switch');
    await user.type(screen.getByLabelText('Game title'), ' 2');
    await save();

    await waitFor(() => expect(gameRepository.games[0].title).toBe('Sample Game 2'));
    expect(gameRepository.updateRequests[0].console_id).toBeUndefined();
    expect(gameRepository.searchCalls).toEqual([]);
  });

  it('cannot change while the game is being built', async () => {
    const { select } = await openForm({ status: 'recompiling', progress: 50 });
    expect(select).toBeDisabled();
    expect(select).toHaveAccessibleDescription(/not being searched or built/);
  });

  it('says so if the server is too old to change it', async () => {
    const { gameRepository, user, select, save } = await openForm();
    gameRepository.changesConsoles = false;
    await user.selectOptions(select, 'switch2');
    await save();
    await user.click(confirmation().getByTestId(RecompilerrTestTags.MODAL_CONFIRM_ACCEPT));

    await screen.findByText(/This server cannot change the console/);
    expect(gameRepository.searchCalls).toEqual([]);
  });
});
