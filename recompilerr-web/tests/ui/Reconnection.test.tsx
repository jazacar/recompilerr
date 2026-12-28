import { act, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { NetworkError } from '../../src/data/remote/NetworkError';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { Deferred } from '../fakes/Deferred';
import { renderWithProviders } from '../fakes/renderWithProviders';

const game = (id: string, title: string): Game => ({
  id,
  console_id: 'switch',
  title,
  title_id: '0100000000010000',
  status: 'ready',
  progress: 100,
  phase_index: 5,
  updated_at: '2026-12-25T10:02:00Z',
  has_build: true,
  os_ready: { windows: true, linux: false, macos: false },
});

const USER: User = {
  id: 'u-player',
  username: 'player',
  display_name: 'Standard Player',
  initials: 'SP',
  role: 'USER',
  active: true,
};

let games: FakeGameRepository;

const open = (path: string) =>
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: USER }),
      gameRepository: games,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository(),
    },
    initialEntries: [path],
  });

const reconnect = () => act(async () => games.emitEvent({ type: 'reconnected' }));

beforeEach(() => {
  games = new FakeGameRepository({ games: [game('a', 'Alpha'), game('b', 'Beta')] });
});

describe('Data after a reconnection', () => {
  it('loads the library again in the background', async () => {
    open('/library');
    await screen.findByRole('heading', { name: 'Alpha' });
    games.games = [game('a', 'Alpha Two'), game('c', 'Gamma')];
    games.listOptions = [];

    await reconnect();
    expect(await screen.findByRole('heading', { name: 'Alpha Two' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Gamma' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Beta' })).not.toBeInTheDocument();
    expect(games.listOptions).toEqual([{ background: true }]);
  });

  it('keeps the events that arrive before an older list', async () => {
    open('/library');
    await screen.findByRole('heading', { name: 'Alpha' });
    const answer = new Deferred<Game[]>();
    games.listGames = () => answer.promise;

    await reconnect();
    act(() => {
      games.emitEvent({ type: 'game_updated', payload: game('a', 'Alpha Newer') });
      games.emitEvent({ type: 'game_updated', payload: game('d', 'Delta') });
      games.emitEvent({ type: 'game_deleted', payload: { id: 'b' } });
    });
    await act(async () => answer.resolve([game('a', 'Alpha Old'), game('b', 'Beta'), game('c', 'Gamma')]));

    expect(await screen.findByRole('heading', { name: 'Gamma' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Alpha Newer' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Delta' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Beta' })).not.toBeInTheDocument();
  });

  it('keeps the library on the screen if it cannot be loaded, and recovers one that failed', async () => {
    const listGames = games.listGames.bind(games);
    const offline = () => Promise.reject(new NetworkError('offline'));
    const { unmount } = open('/library');
    await screen.findByRole('heading', { name: 'Alpha' });
    games.listGames = offline;
    await reconnect();
    expect(screen.getByRole('heading', { name: 'Alpha' })).toBeInTheDocument();
    expect(screen.queryByText(/could not connect/i)).not.toBeInTheDocument();

    unmount();
    open('/library');
    await screen.findByText(/could not connect/i);
    games.listGames = listGames;
    await reconnect();
    expect(await screen.findByRole('heading', { name: 'Alpha' })).toBeInTheDocument();
  });

  it('loads the open game again in the background', async () => {
    open('/games/a');
    await screen.findByRole('heading', { name: 'Alpha' });
    games.games = [game('a', 'Alpha Two')];
    await reconnect();
    expect(await screen.findByRole('heading', { name: 'Alpha Two' })).toBeInTheDocument();

    const answer = new Deferred<Game>();
    games.getGame = () => answer.promise;
    await reconnect();
    // The page stays while it loads
    expect(screen.getByRole('heading', { name: 'Alpha Two' })).toBeInTheDocument();
    act(() => games.emitEvent({ type: 'game_updated', payload: game('a', 'Alpha Newer') }));
    await act(async () => answer.resolve(game('a', 'Alpha Old')));
    expect(screen.getByRole('heading', { name: 'Alpha Newer' })).toBeInTheDocument();
  });

  it('keeps the open game after a failure, unless it no longer exists', async () => {
    open('/games/a');
    await screen.findByRole('heading', { name: 'Alpha' });
    games.getGame = () => Promise.reject(new NetworkError('offline'));
    await reconnect();
    expect(screen.getByRole('heading', { name: 'Alpha' })).toBeInTheDocument();

    games.getGame = () => Promise.reject(new ApiError(404, 'Game not found'));
    await reconnect();
    await waitFor(() => expect(screen.queryByRole('heading', { name: 'Alpha' })).not.toBeInTheDocument());
    expect(screen.getByText('Game not found')).toBeInTheDocument();
  });
});
