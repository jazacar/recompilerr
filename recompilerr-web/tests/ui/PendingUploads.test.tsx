import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { PendingUpload } from '../../src/data/model/PendingUpload';
import type { User } from '../../src/data/model/User';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const T = RecompilerrTestTags;
const DIAGNOSIS =
  'The build is ready, but it could not be uploaded yet. The package (0.1 GB) stays on the disk of the server.';
const upload = (patch: Partial<PendingUpload> = {}): PendingUpload => ({
  id: 'art-1',
  target_os: 'linux',
  version: 'v1.0.0',
  commit_hash: 'abc1234',
  file_name: 'sample-linux.zip',
  size_bytes: 5_000_000,
  attempts: 2,
  next_attempt_at: new Date(Date.now() + 3_600_000).toISOString(),
  last_error: 'The WebDAV server has no space left.',
  ...patch,
});

async function open(
  options: {
    patch?: Partial<Game>;
    /** Another game before it, with these differences. */
    other?: Partial<Game>;
    uploads?: PendingUpload[];
    lang?: LanguageCode;
    role?: User['role'];
    path?: string;
  } = {},
) {
  const currentUser: User = {
    id: 'u1',
    username: 'u1',
    display_name: 'U1',
    initials: 'U1',
    role: options.role ?? 'ADMIN',
    active: true,
  };
  const game: Game = {
    id: 'sample',
    console_id: 'switch',
    title: 'Sample Game',
    title_id: '0100ABCDEF012000',
    status: 'failed',
    progress: 0,
    progress_label: 'Waiting for its upload',
    error_diagnosis: DIAGNOSIS,
    phase_index: 5,
    updated_at: '2026-12-28T12:00:00Z',
    has_build: false,
    os_ready: { windows: false, linux: false, macos: false },
    builds: [],
    pending_uploads: options.uploads,
    ...options.patch,
  };
  const gameRepository = new FakeGameRepository({
    games: options.other ? [{ ...game, ...options.other }, game] : [game],
  });
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: currentUser }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([currentUser]),
    },
    initialEntries: [options.path ?? '/games/sample'],
    lang: options.lang,
  });
  return { gameRepository, ui: userEvent.setup() };
}

describe('Builds that wait for their upload', () => {
  it('shows the state, the space and the reason, and uploads it now', async () => {
    const { ui } = await open({ uploads: [upload()] });
    const item = await screen.findByTestId(`${T.MAIN_GAME_DETAIL_PENDING_UPLOAD_PREFIX}art-1`);
    expect(item).toHaveTextContent('Linux · v1.0.0');
    expect(item).toHaveTextContent(/Next try: .*\d:\d\d/);
    expect(item).toHaveTextContent(/It uses .*MB of the disk/);
    expect(item).toHaveTextContent('The WebDAV server has no space left.');

    await ui.click(screen.getByTestId(T.MAIN_GAME_DETAIL_PENDING_RETRY));
    await waitFor(() => expect(item).toHaveTextContent('It is being uploaded'));
    expect(item).not.toHaveTextContent('Next try:');
  });

  it('does not look like a failure that has to be built again', async () => {
    await open({ uploads: [upload({ target_os: 'windows' })] });
    expect(await screen.findByTestId(T.MAIN_GAME_DETAIL_PENDING_UPLOADS)).toBeInTheDocument();
    expect(screen.getAllByText('Waiting for its upload')[0]).toBeInTheDocument();
    expect(screen.queryByText('Error')).not.toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_GAME_DETAIL_BTN_COMPILE_TARGET)).not.toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Retry' })).not.toBeInTheDocument();
  });

  it.each<[string, Partial<Game>, LanguageCode]>([
    ['without other builds', {}, 'en'],
    ['without other builds', {}, 'es'],
    ['with another build', { status: 'ready', has_build: true, progress: 100 }, 'en'],
    ['with another build', { status: 'ready', has_build: true, progress: 100 }, 'es'],
  ])('says it only once, translated, in a game %s: %s %s', async (_case, patch, lang) => {
    await open({ uploads: [upload()], patch, lang });
    expect(await screen.findByTestId(T.MAIN_GAME_DETAIL_PENDING_UPLOADS)).toHaveTextContent(
      lang === 'en' ? 'Finished, but not in the cloud yet' : 'Terminado, pero todavía no está en la nube',
    );
    expect(screen.getAllByText(/not in the cloud yet|todavía no está en la nube/)).toHaveLength(1);
    expect(screen.queryByText(/could not be uploaded yet/)).not.toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_GAME_DETAIL_PARTIAL_FAILURE)).not.toBeInTheDocument();
  });

  it.each<[string, Partial<Game>]>([
    ['without other builds', {}],
    ['with another build', { status: 'ready', has_build: true, progress: 100 }],
  ])('still tells why another platform failed in a game %s', async (_case, patch) => {
    const error_diagnosis = 'Could not build for Windows.';
    await open({ uploads: [upload()], patch: { ...patch, error_diagnosis } });
    expect(await screen.findByText(error_diagnosis)).toBeInTheDocument();
  });

  it.each<[LanguageCode, 'grid' | 'list', string]>([
    ['en', 'grid', 'Waiting for its upload'],
    ['en', 'list', 'Waiting for its upload'],
    ['es', 'grid', 'Pendiente de subir'],
    ['es', 'list', 'Pendiente de subir'],
  ])('has its state and platform in the library (%s, %s)', async (lang, view, label) => {
    const { ui } = await open({ uploads: [upload()], path: '/library', lang });
    await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_CARD_PREFIX}sample`);
    if (view === 'list') await ui.click(screen.getByTestId(T.MAIN_LIBRARY_VIEW_LIST_BTN));
    const card = screen.getByTestId(`${T.MAIN_LIBRARY_GAME_CARD_PREFIX}sample`);
    expect(card.className).toContain(view === 'list' ? 'game-row' : 'game-card');
    expect(within(card).getAllByText(label, { exact: false })).toHaveLength(2);
    expect(card).not.toHaveTextContent('Error');
    expect(within(card).getByText('Linux')).toBeInTheDocument();
    expect(card).not.toHaveTextContent('Windows');
  });

  it('is in progress, not an error, for the filters', async () => {
    const { ui } = await open({ uploads: [upload()], path: '/library' });
    const card = () => screen.queryByTestId(`${T.MAIN_LIBRARY_GAME_CARD_PREFIX}sample`);
    await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_CARD_PREFIX}sample`);
    await ui.click(screen.getByTestId(`${T.MAIN_LIBRARY_FILTER_CHIP_PREFIX}error`));
    expect(card()).not.toBeInTheDocument();
    await ui.click(screen.getByTestId(`${T.MAIN_LIBRARY_FILTER_CHIP_PREFIX}working`));
    expect(card()).toBeInTheDocument();
  });

  it('is before the errors in the order by status', async () => {
    const { ui } = await open({
      uploads: [upload()],
      path: '/library',
      // Newer, so it is the first one until the order changes
      other: { id: 'failed', title: 'Failed Game', pending_uploads: [], updated_at: '2026-12-29T12:00:00Z' },
    });
    await screen.findByRole('heading', { name: 'Failed Game' });
    const titles = () => screen.getAllByRole('heading', { level: 3 }).map((one) => one.textContent);
    expect(titles()).toEqual(['Failed Game', 'Sample Game']);
    await ui.selectOptions(screen.getByTestId(T.MAIN_LIBRARY_SORT_SELECT), 'status');
    expect(titles()).toEqual(['Sample Game', 'Failed Game']);
  });

  it('is not built again from the library', async () => {
    await open({ uploads: [upload()], path: '/library' });
    const card = await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_CARD_PREFIX}sample`);
    expect(card).toHaveTextContent('Waiting for its upload');
    expect(within(card).queryByRole('button', { name: 'Retry' })).not.toBeInTheDocument();
  });

  it('is deleted only after a confirmation', async () => {
    const { gameRepository, ui } = await open({ uploads: [upload()] });
    await ui.click(await screen.findByTestId(`${T.MAIN_GAME_DETAIL_PENDING_DELETE_PREFIX}art-1`));
    expect(gameRepository.games[0].pending_uploads).toHaveLength(1);
    const dialog = screen
      .getAllByTestId(T.MODAL_CONFIRM_DIALOG)
      .find((one) => one.textContent?.includes('Delete this finished build?'))!;
    expect(dialog).toHaveTextContent('it is lost');
    await ui.click(within(dialog).getByText('Delete'));
    await waitFor(() =>
      expect(screen.queryByTestId(T.MAIN_GAME_DETAIL_PENDING_UPLOADS)).not.toBeInTheDocument(),
    );
    expect(gameRepository.games[0].pending_uploads).toEqual([]);
  });

  it.each<[LanguageCode, string]>([
    ['en', 'No finished build of this game waits for its upload.'],
    ['es', 'Ninguna compilación terminada de este juego espera su subida.'],
  ])('tells it if the build was uploaded meanwhile, and shows the game of now (%s)', async (lang, text) => {
    const { gameRepository, ui } = await open({ uploads: [upload()], lang });
    const retry = await screen.findByTestId(T.MAIN_GAME_DETAIL_PENDING_RETRY);
    gameRepository.games = [{ ...gameRepository.games[0], pending_uploads: [] }];
    await ui.click(retry);
    expect(await screen.findByText(text)).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.queryByTestId(T.MAIN_GAME_DETAIL_PENDING_UPLOADS)).not.toBeInTheDocument(),
    );
  });

  it('keeps a build whose upload ended before the deletion, and shows it', async () => {
    const { gameRepository, ui } = await open({ uploads: [upload()] });
    await ui.click(await screen.findByTestId(`${T.MAIN_GAME_DETAIL_PENDING_DELETE_PREFIX}art-1`));
    const { id, target_os, version, commit_hash } = upload();
    gameRepository.games = [
      {
        ...gameRepository.games[0],
        status: 'ready',
        has_build: true,
        builds: [{ id, target_os, version, commit_hash, is_current: true }],
        pending_uploads: [],
      },
    ];
    const dialog = screen
      .getAllByTestId(T.MODAL_CONFIRM_DIALOG)
      .find((one) => one.textContent?.includes('Delete this finished build?'))!;
    await ui.click(within(dialog).getByText('Delete'));
    expect(await screen.findByText(/No finished build of this game waits/)).toBeInTheDocument();
    const history = screen.getByTestId(T.MAIN_GAME_DETAIL_BUILD_HISTORY);
    await waitFor(() => expect(history).toHaveTextContent('v1.0.0'));
    expect(screen.queryByTestId(T.MAIN_GAME_DETAIL_PENDING_UPLOADS)).not.toBeInTheDocument();
    expect(screen.queryByText('The finished build was deleted.')).not.toBeInTheDocument();
  });

  it('only informs users who are not administrators', async () => {
    await open({ uploads: [upload({ last_error: null })], role: 'USER' });
    const card = await screen.findByTestId(T.MAIN_GAME_DETAIL_PENDING_UPLOADS);
    expect(within(card).queryByRole('button')).not.toBeInTheDocument();
    expect(card).not.toHaveTextContent('Why the last try failed');
  });

  it.each([[undefined], [[]]])('shows a normal failure without them: %s', async (uploads) => {
    await open({ uploads });
    expect(await screen.findByRole('alert')).toHaveTextContent(DIAGNOSIS);
    expect(screen.queryByTestId(T.MAIN_GAME_DETAIL_PENDING_UPLOADS)).not.toBeInTheDocument();
  });
});
