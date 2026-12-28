import { act, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { GameBuildArtifact } from '../../src/data/model/GameBuildArtifact';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { Deferred } from '../fakes/Deferred';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const T = RecompilerrTestTags;
const build = (id: string, target_os: string, version: string): GameBuildArtifact => ({
  id,
  target_os,
  version,
  commit_hash: 'abc1234',
  size_bytes: 5_000_000,
  created_at: '2026-12-28T12:00:00Z',
  is_current: true,
});

async function open(
  options: { patch?: Partial<Game>; lang?: LanguageCode; role?: User['role'] } = {},
) {
  const currentUser: User = {
    id: 'u1',
    username: 'u1',
    display_name: 'U1',
    initials: 'U1',
    role: options.role ?? 'ADMIN',
    active: true,
  };
  const gameRepository = new FakeGameRepository({
    games: [
      {
        id: 'sample',
        console_id: 'switch',
        title: 'Sample Game',
        title_id: '0100ABCDEF012000',
        status: 'ready',
        progress: 100,
        phase_index: 5,
        updated_at: '2026-12-28T12:00:00Z',
        has_build: true,
        os_ready: { windows: true, linux: true, macos: false },
        builds: [build('win', 'windows', 'v2.0.0'), build('lin', 'linux', 'v1.0.0')],
        ...options.patch,
      },
    ],
  });
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: currentUser }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([currentUser]),
    },
    initialEntries: ['/games/sample'],
    lang: options.lang,
  });
  const history = await screen.findByTestId(T.MAIN_GAME_DETAIL_BUILD_HISTORY);
  return { gameRepository, history, ui: userEvent.setup() };
}

const deleteButton = (id: string) =>
  screen.getByTestId(`${T.MAIN_GAME_DETAIL_DELETE_BUILD_PREFIX}${id}`);

const dialogWith = (text: string) =>
  screen.getAllByTestId(T.MODAL_CONFIRM_DIALOG).find((one) => one.textContent?.includes(text))!;

describe('Deletion of a build', () => {
  it.each<[LanguageCode, string, RegExp, string, RegExp]>([
    ['en', 'Delete this build?', /its ROM and its other builds are kept/, 'Delete', /Linux build v1.0.0 was deleted. The ROM is kept/],
    ['es', '¿Eliminar esta compilación?', /su ROM y sus otras compilaciones se conservan/, 'Eliminar', /Se eliminó la compilación v1.0.0 de Linux. La ROM se conserva/],
  ])('asks first, says that the ROM is kept, and tells the result: %s', async (lang, title, kept, accept, done) => {
    const { gameRepository, history, ui } = await open({ lang });
    await ui.click(deleteButton('lin'));
    const dialog = dialogWith(title);
    expect(dialog).toHaveAttribute('open');
    expect(dialog).toHaveTextContent(kept);
    expect(gameRepository.deletedBuilds).toEqual([]);

    await ui.click(within(dialog).getByText(accept));
    expect(await screen.findByText(done)).toBeInTheDocument();
    expect(gameRepository.deletedBuilds).toEqual(['lin']);
    expect(history).toHaveTextContent('v2.0.0');
    expect(history).not.toHaveTextContent('v1.0.0');
    expect(dialog).not.toHaveAttribute('open');
  });

  it('deletes nothing if it is not confirmed', async () => {
    const { gameRepository, history, ui } = await open();
    await ui.click(deleteButton('lin'));
    await ui.click(within(dialogWith('Delete this build?')).getByText('Cancel'));
    expect(gameRepository.deletedBuilds).toEqual([]);
    expect(history).toHaveTextContent('v1.0.0');
  });

  it('shows the progress only in that build', async () => {
    const { gameRepository, ui } = await open();
    let finish = () => {};
    gameRepository.deleteBuildGate = new Promise<void>((resolve) => (finish = resolve));
    await ui.click(deleteButton('lin'));
    await ui.click(within(dialogWith('Delete this build?')).getByText('Delete'));
    await waitFor(() => expect(deleteButton('lin')).toHaveAttribute('aria-busy', 'true'));
    expect(deleteButton('win')).not.toHaveAttribute('aria-busy');
    expect(deleteButton('win')).toBeEnabled();
    await act(async () => finish());
    await waitFor(() =>
      expect(
        screen.queryByTestId(`${T.MAIN_GAME_DETAIL_DELETE_BUILD_PREFIX}lin`),
      ).not.toBeInTheDocument(),
    );
  });

  it.each([
    ['in order', ['lin', 'win']],
    ['the other way round', ['win', 'lin']],
  ])('never shows a deleted build again when two answers arrive %s', async (_name, arrivals) => {
    const { gameRepository, history, ui } = await open();
    const [game] = gameRepository.games;
    const answers: Record<string, Deferred<Game>> = { lin: new Deferred(), win: new Deferred() };
    gameRepository.deleteBuild = (_id, buildId) => answers[buildId].promise;
    for (const id of ['lin', 'win']) {
      await ui.click(deleteButton(id));
      await ui.click(within(dialogWith('Delete this build?')).getByText('Delete'));
    }
    // The server deleted first the one for Linux
    const none = { ...game, builds: [], has_build: false, status: 'uncompiled' as const };
    const afterFirst = { ...game, builds: [build('win', 'windows', 'v2.0.0')] };
    gameRepository.games = [none];
    for (const id of arrivals) {
      await act(async () => answers[id].resolve(id === 'lin' ? afterFirst : none));
    }
    await waitFor(() => expect(screen.queryByText('v2.0.0')).not.toBeInTheDocument());
    expect(history).not.toHaveTextContent('v1.0.0');
  });

  it('cannot be closed with Escape while it deletes', async () => {
    const { gameRepository, ui } = await open();
    const gate = new Deferred<void>();
    gameRepository.deleteBuildGate = gate.promise;
    const escape = (dialog: HTMLElement) =>
      dialog.dispatchEvent(new Event('cancel', { cancelable: true }));
    await ui.click(deleteButton('lin'));
    const dialog = dialogWith('Delete this build?');
    expect(dialog).toHaveAttribute('closedby', 'closerequest');
    expect(escape(dialog)).toBe(true);

    await ui.click(within(dialog).getByText('Delete'));
    await waitFor(() => expect(dialog).toHaveAttribute('closedby', 'none'));
    expect(escape(dialog)).toBe(false);
    await act(async () => gate.resolve());
    await waitFor(() => expect(dialog).not.toHaveAttribute('open'));
  });

  it.each<[LanguageCode, RegExp]>([
    ['en', /This build is being exported/],
    ['es', /Esta compilación se está exportando/],
  ])('keeps the build and says why if the server refuses: %s', async (lang, reason) => {
    const { gameRepository, history, ui } = await open({ lang });
    gameRepository.deleteBuildError = new ApiError(409, 'the build is being exported', 'build_in_use');
    await ui.click(deleteButton('lin'));
    const dialog = dialogWith(lang === 'en' ? 'Delete this build?' : '¿Eliminar esta compilación?');
    await ui.click(within(dialog).getByText(lang === 'en' ? 'Delete' : 'Eliminar'));
    expect(await screen.findByText(reason)).toBeInTheDocument();
    expect(history).toHaveTextContent('v1.0.0');
    expect(deleteButton('lin')).toBeEnabled();
  });

  it('shows what is left if somebody else deleted it before', async () => {
    const { gameRepository, history, ui } = await open();
    await ui.click(deleteButton('lin'));
    const [game] = gameRepository.games;
    gameRepository.games = [{ ...game, builds: [build('win', 'windows', 'v2.0.0')] }];
    await ui.click(within(dialogWith('Delete this build?')).getByText('Delete'));
    expect(await screen.findByText('This build was already deleted.')).toBeInTheDocument();
    await waitFor(() => expect(history).not.toHaveTextContent('v1.0.0'));
  });

  it('is not possible while the game is being built, and says it', async () => {
    const { history } = await open({ patch: { status: 'queued' } });
    expect(deleteButton('win')).toBeDisabled();
    expect(history).toHaveTextContent('Builds cannot be deleted while the game is being searched or built.');
  });

  it('is only for administrators', async () => {
    const { history } = await open({ role: 'USER' });
    expect(within(history).getAllByRole('button', { name: 'Download' })).toHaveLength(2);
    expect(within(history).queryByRole('button', { name: /Delete/ })).not.toBeInTheDocument();
  });
});
