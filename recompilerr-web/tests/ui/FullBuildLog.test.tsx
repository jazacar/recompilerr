import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { User } from '../../src/data/model/User';
import { HttpError } from '../../src/data/remote/HttpError';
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
  title_id: '0100000000010000',
  status: 'failed',
  progress: 60,
  phase_index: 3,
  updated_at: '2026-12-24T08:15:00Z',
  has_build: false,
  os_ready: { windows: false, linux: false, macos: false },
};

const downloads: string[] = [];
const recordDownload = (event: MouseEvent) => {
  if (event.target instanceof HTMLAnchorElement && event.target.href.includes('/build-logs/')) {
    downloads.push(new URL(event.target.href).pathname);
    event.preventDefault();
  }
};

async function renderGame(role: User['role'], logIds: string[]) {
  const user: User = {
    id: 'u-1',
    username: 'tester',
    display_name: 'Tester',
    initials: 'TE',
    role,
    active: true,
  };
  const gameRepository = new FakeGameRepository({ games: [GAME] });
  gameRepository.buildLogs = logIds.map((id) => ({
    id,
    started_at: '2026-12-24T08:00:00Z',
    size_bytes: 10,
  }));
  document.addEventListener('click', recordDownload);
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: user }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([user]),
    },
    initialEntries: [`/games/${GAME.id}`],
  });
  await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_SCREEN);
  return gameRepository;
}

describe('Full build log', () => {
  afterEach(() => {
    document.removeEventListener('click', recordDownload);
    downloads.length = 0;
  });

  it('downloads the log of the latest build', async () => {
    await renderGame('ADMIN', ['newest', 'older']);
    await userEvent.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_FULL_LOG));
    await expect.poll(() => downloads).toEqual(['/api/v1/games/sample-game/build-logs/newest']);
  });

  it('says why the log could not be downloaded', async () => {
    const gameRepository = await renderGame('ADMIN', ['newest']);
    gameRepository.downloadError = new HttpError(405);
    await userEvent.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_FULL_LOG));
    expect(await screen.findByText(/does not have this function yet/)).toBeInTheDocument();
    expect(downloads).toEqual([]);
  });

  it('explains when there is no log yet', async () => {
    await renderGame('ADMIN', []);
    await userEvent.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_FULL_LOG));
    expect(await screen.findByText('This game has no full build log yet.')).toBeInTheDocument();
    expect(downloads).toEqual([]);
  });

  it('is not offered to a standard USER', async () => {
    await renderGame('USER', ['newest']);
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_FULL_LOG),
    ).not.toBeInTheDocument();
  });
});
