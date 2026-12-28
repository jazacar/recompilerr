import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CloudFileEntry } from '../../src/data/model/CloudFileEntry';
import type { CloudImport } from '../../src/data/model/CloudImport';
import type { Game } from '../../src/data/model/Game';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { Deferred } from '../fakes/Deferred';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { FakeWebdavServer } from '../fakes/FakeWebdavServer';
import { renderWithProviders } from '../fakes/renderWithProviders';

const T = RecompilerrTestTags;
const ADMIN: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin',
  initials: 'AD',
  role: 'ADMIN',
  active: true,
};
const entry = (id: string, is_folder = false): CloudFileEntry => ({
  id,
  name: id.split('/').pop() ?? id,
  is_folder,
  size_bytes: is_folder ? 0 : 5000,
  mime_type: is_folder ? 'folder' : 'application/zip',
});
const FILE = entry('/Games/Sample Game.zip');

const cloudImport = (patch: Partial<CloudImport> = {}): CloudImport => ({
  id: 'import-other',
  file_id: '/Games/Other Game.zip',
  file_name: 'Other Game.zip',
  size_bytes: 5000,
  status: 'running',
  step: 'downloading',
  cleanup_pending: false,
  started_at: new Date(Date.now() - 60_000).toISOString(),
  ...patch,
});

const sampleGame = (patch: Partial<Game>): Game => ({
  id: 'sample',
  console_id: 'switch',
  title: 'Sample Game',
  title_id: '0100ABCDEF012000',
  status: 'uncompiled',
  progress: 0,
  phase_index: 0,
  updated_at: '2026-12-28T12:00:00Z',
  has_build: false,
  os_ready: { windows: false, linux: false, macos: false },
  builds: [],
  ...patch,
});

/** The server stops at the last step of an upload, when it saves the file in the storage. */
class SavingGameRepository extends FakeGameRepository {
  saved = new Deferred<void>();
  async completeUpload(uploadId: string): Promise<Game> {
    await this.saved.promise;
    return super.completeUpload(uploadId);
  }
}

async function open(
  options: {
    imports?: CloudImport[];
    provider?: 'webdav' | 'google_drive';
    backend?: 'local' | 'cloud';
    user?: User;
    lang?: LanguageCode;
    path?: string;
    encrypts?: boolean;
    uploadsInParts?: boolean;
    gameRepository?: FakeGameRepository;
  } = {},
) {
  const user = options.user ?? ADMIN;
  const server = new FakeWebdavServer();
  server.uploadsInParts = options.uploadsInParts;
  server.folders.set('/Recompilerr', 'storage-known');
  const settingsRepository = new FakeSettingsRepository({
    cloudConnected: true,
    webdavServer: server,
    cloudFiles: [entry('/Games', true), FILE],
  });
  if (options.provider !== 'google_drive') {
    await settingsRepository.connectWebdav({
      url: server.url,
      username: server.username,
      password: server.password,
      encrypt_files: options.encrypts ?? false,
    });
  }
  settingsRepository.settings.cloud.storage_backend = options.backend ?? 'cloud';
  settingsRepository.settings.cloud.zip_password_set = true;
  const gameRepository = options.gameRepository ?? new FakeGameRepository({ games: [] });
  gameRepository.importsInBackground = options.provider !== 'google_drive';
  gameRepository.cloudImports = options.imports ?? [];
  const view = renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: user }),
      gameRepository,
      settingsRepository,
      userRepository: new FakeUserRepository([user]),
    },
    initialEntries: [options.path ?? '/library'],
    lang: options.lang,
  });
  return { settingsRepository, gameRepository, view, ui: userEvent.setup() };
}

/** Coming back to the page asks the server at once, without waiting for the next poll. */
async function comeBack() {
  await act(async () => {
    fireEvent(document, new Event('visibilitychange'));
  });
}

/** What a browser says when the tab is in the background, or again in front. */
async function setHiddenTab(isHidden: boolean) {
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(isHidden ? 'hidden' : 'visible');
  await comeBack();
}

async function openCloudFiles(ui: ReturnType<typeof userEvent.setup>) {
  await ui.click(await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
  await ui.click(await screen.findByTestId(T.MODAL_UPLOAD_SOURCE_CLOUD));
}

const clearHidden = () => window.localStorage.removeItem('recompilerr.hidden-imports');
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});
beforeEach(clearHidden);
afterEach(clearHidden);

describe('Imports from WebDAV', () => {
  it('starts in the background, shows each step and tells when the game is ready', async () => {
    const { gameRepository, ui } = await open();
    await openCloudFiles(ui);
    await ui.click(await screen.findByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${FILE.id}`));
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN));

    const widget = await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    expect(gameRepository.importedCloudRequests[0]).toMatchObject({
      file_id: FILE.id,
      background: true,
    });
    expect(widget).toHaveTextContent('Checking the file');
    expect(widget).toHaveTextContent('you cannot change the storage');

    gameRepository.cloudImports[0].step = 'copying';
    await comeBack();
    await waitFor(() => expect(widget).toHaveTextContent('Copying it inside your storage'));

    gameRepository.cloudImports[0].status = 'completed';
    await comeBack();
    expect(await screen.findByText('Imported from the cloud: Sample Game.zip')).toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).not.toBeInTheDocument();
  });

  it('shows the game at once if the import had already ended', async () => {
    const { gameRepository, ui } = await open();
    await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME);
    // No event says it: this page did not see the import
    expect(screen.queryByTestId(`${T.MAIN_LIBRARY_GAME_CARD_PREFIX}ended`)).not.toBeInTheDocument();
    gameRepository.games = [sampleGame({ id: 'ended', title: 'Ended Game' })];
    gameRepository.importAnswer = { status: 'completed', game_id: 'ended' };
    await openCloudFiles(ui);
    await ui.click(await screen.findByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${FILE.id}`));
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN));

    expect(await screen.findByText('Imported from the cloud: Ended Game')).toBeInTheDocument();
    expect(await screen.findByTestId(`${T.MAIN_LIBRARY_GAME_CARD_PREFIX}ended`)).toBeInTheDocument();
    expect(screen.queryByText(/Import started/)).not.toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).not.toBeInTheDocument();
  });

  it.each([
    ['[Ingest] WARNING: the file looks like a game of another console', true],
    ['[Ingest] Console: Nintendo Switch, chosen in the request.', false],
  ])('tells if the file can be of another console: %s', async (msg, isWarned) => {
    const { gameRepository } = await open({ imports: [cloudImport()] });
    await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    gameRepository.games = [
      sampleGame({ id: 'ended', title: 'Ended Game', logs: [{ ts: '12:00:00', level: 'warn', msg }] }),
    ];
    gameRepository.cloudImports = [cloudImport({ status: 'completed', game_id: 'ended' })];
    await comeBack();
    expect(
      await screen.findByText(
        isWarned ? /Ended Game was added, but/ : 'Imported from the cloud: Ended Game',
      ),
    ).toBeInTheDocument();
  });

  it('says that an import ended although its game cannot be read', async () => {
    const { gameRepository, ui } = await open();
    gameRepository.importAnswer = { status: 'completed', game_id: 'deleted' };
    await openCloudFiles(ui);
    await ui.click(await screen.findByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${FILE.id}`));
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN));
    expect(await screen.findByText('Imported from the cloud: Sample Game.zip')).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('asks for the console if the server cannot tell it, and the second try works', async () => {
    const { gameRepository, ui } = await open();
    gameRepository.detection = { console_id: null };
    await openCloudFiles(ui);
    await ui.click(await screen.findByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${FILE.id}`));
    await ui.type(screen.getByLabelText('Game title (optional)'), 'My Name');
    await ui.click(screen.getByRole('checkbox'));
    const importButton = screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN);
    await waitFor(() => expect(importButton).toBeEnabled());
    await ui.click(importButton);

    // It fails in the background, when the dialog is closed
    const widget = await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    await comeBack();
    await waitFor(() => expect(widget).toHaveTextContent('could not tell the console'));
    await ui.click(within(widget).getByRole('button', { name: 'Choose the console' }));

    // The dialog keeps the file and what was written, and guesses nothing
    expect(await screen.findByRole('alert')).toHaveTextContent('Choose it and try again');
    const select = screen.getByTestId(T.MODAL_UPLOAD_CONSOLE_SELECT);
    expect(select).toHaveValue('');
    expect(within(select).queryByText('Detect automatically')).not.toBeInTheDocument();
    expect(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN)).toBeDisabled();
    await ui.selectOptions(select, 'switch2');
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN));

    await waitFor(() => expect(gameRepository.importedCloudRequests).toHaveLength(2));
    const [first, second] = gameRepository.importedCloudRequests;
    expect([first.console_id, second.console_id]).toEqual(['auto', 'switch2']);
    expect(second).toEqual({ ...first, console_id: 'switch2' });
    expect(second).toMatchObject({ file_id: FILE.id, game_name: 'My Name', auto_recompile: false });
    await waitFor(() => expect(widget).toHaveTextContent('Checking the file'));
    expect(within(widget).getAllByRole('listitem')).toHaveLength(1);
  });

  it('asks for the console after a reload, also if the console cannot be checked', async () => {
    const failed = cloudImport({
      status: 'failed',
      error: { error: 'raw', code: 'console_undetermined' },
      finished_at: new Date().toISOString(),
    });
    const gameRepository = new FakeGameRepository({ games: [] });
    gameRepository.detectError = new ApiError(404, 'raw');
    const { ui } = await open({ imports: [failed], gameRepository });
    await ui.click(await screen.findByTestId(`${T.MAIN_SHELL_IMPORT_CONSOLE_PREFIX}${failed.id}`));
    const select = await screen.findByTestId(T.MODAL_UPLOAD_CONSOLE_SELECT);
    expect(select).toHaveValue('');
    // It is not in the open folder
    expect(await screen.findByTestId(T.MODAL_UPLOAD_CLOUD_PICKER_SELECTED)).toHaveTextContent(
      failed.file_name,
    );
    await ui.selectOptions(select, 'switch');
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN));
    await waitFor(() =>
      expect(gameRepository.importedCloudRequests[0]).toMatchObject({
        file_id: failed.file_id,
        file_name: failed.file_name,
        console_id: 'switch',
      }),
    );
  });

  it('does not say that an import started if it had already failed', async () => {
    const { gameRepository, ui } = await open();
    gameRepository.importAnswer = {
      status: 'failed',
      error: { error: 'raw', code: 'cloud_storage_full' },
      finished_at: new Date().toISOString(),
    };
    await openCloudFiles(ui);
    await ui.click(await screen.findByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${FILE.id}`));
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN));
    expect(await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).toHaveTextContent('no space left');
    expect(screen.queryByText(/Import started/)).not.toBeInTheDocument();
  });

  it('does not ask for the imports in a hidden tab', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { gameRepository } = await open({ imports: [cloudImport()] });
    await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(gameRepository.listImportsCalls).toBeGreaterThan(2);

    await setHiddenTab(true);
    const before = gameRepository.listImportsCalls;
    await act(() => vi.advanceTimersByTimeAsync(120_000));
    expect(gameRepository.listImportsCalls).toBe(before);
    await setHiddenTab(false);
    expect(gameRepository.listImportsCalls).toBe(before + 1);
  });

  it('shows an import that was already running, also in the settings that it blocks', async () => {
    await open({ imports: [cloudImport()], path: '/settings/storage' });
    expect(await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).toHaveTextContent(
      /Other Game\.zip.*Downloading it to the server/,
    );
    expect(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_BUSY_BANNER)).toHaveTextContent(
      'ZIP password',
    );
  });

  it.each([
    ['en', 'no space left'],
    ['es', 'No queda espacio'],
  ] as const)('says why an import failed until it is hidden, in %s', async (lang, reason) => {
    const failed = cloudImport({
      status: 'failed',
      error: { error: 'raw', code: 'cloud_storage_full' },
      finished_at: new Date().toISOString(),
    });
    const first = await open({ imports: [failed], lang });
    expect(await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).toHaveTextContent(reason);
    await first.ui.click(screen.getByTestId(`${T.MAIN_SHELL_IMPORT_HIDE_PREFIX}${failed.id}`));
    expect(screen.queryByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).not.toBeInTheDocument();
    first.view.unmount();

    // It stays hidden, but the dialog still has the reason
    const second = await open({ imports: [failed], lang });
    await openCloudFiles(second.ui);
    expect(await screen.findByTestId(T.MODAL_UPLOAD_CLOUD_IMPORTS)).toHaveTextContent(reason);
    expect(screen.queryByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).not.toBeInTheDocument();
  });

  it('shows a hidden import again if it fails', async () => {
    const { gameRepository, ui } = await open({ imports: [cloudImport()] });
    await ui.click(await screen.findByTestId(`${T.MAIN_SHELL_IMPORT_HIDE_PREFIX}import-other`));
    expect(screen.queryByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).not.toBeInTheDocument();

    gameRepository.cloudImports = [cloudImport({ status: 'interrupted', cleanup_pending: true })];
    await comeBack();
    expect(await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).toHaveTextContent(
      'The server stopped before the end',
    );
  });

  it('leaves out old failures and the ones that were tried again', async () => {
    const old = new Date(Date.now() - 48 * 3600_000).toISOString();
    await open({
      imports: [
        cloudImport({ id: 'again', status: 'completed', started_at: new Date().toISOString() }),
        cloudImport({ id: 'first', status: 'failed' }),
        cloudImport({ id: 'old', file_id: '/x.zip', status: 'failed', started_at: old, finished_at: old }),
        cloudImport({ id: 'running', file_id: '/y.zip' }),
      ],
    });
    const widget = await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    expect(within(widget).getAllByRole('listitem')).toHaveLength(1);
  });

  it('does not treat an import that goes on as an error', async () => {
    const { gameRepository, ui } = await open();
    gameRepository.importError = new ApiError(409, 'raw', 'cloud_import_running');
    await openCloudFiles(ui);
    await ui.click(await screen.findByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${FILE.id}`));
    gameRepository.cloudImports = [cloudImport()];
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN));

    expect(await screen.findByText(/it goes on in the server/)).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).toBeInTheDocument();
  });

  it('searches in the open folder', async () => {
    const { settingsRepository, ui } = await open();
    await openCloudFiles(ui);
    await ui.click(await screen.findByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}/Games`));
    const search = screen.getByPlaceholderText('Search by name in this folder...');
    await ui.type(search, 'sample{Enter}');
    await waitFor(() =>
      expect(settingsRepository.listFilesCalls.at(-1)).toEqual({ folderId: '/Games', query: 'sample' }),
    );
  });
});

describe('Imports of other storages and users', () => {
  it('keeps the import of Google Drive as it was', async () => {
    const { settingsRepository, ui } = await open({
      provider: 'google_drive',
      imports: [cloudImport()],
    });
    await openCloudFiles(ui);
    await ui.type(screen.getByPlaceholderText('Search .zip files in the cloud...'), 'sample{Enter}');
    await waitFor(() =>
      expect(settingsRepository.listFilesCalls.at(-1)).toEqual({ folderId: undefined, query: 'sample' }),
    );
    await ui.click(await screen.findByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${FILE.id}`));
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN));
    expect(await screen.findByText('Imported from the cloud: Sample Game')).toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).not.toBeInTheDocument();
  });

  it.each([
    ['as a normal user', { user: { ...ADMIN, role: 'USER' as const } }],
    ['with Google Drive', { provider: 'google_drive' as const }],
    ['in local mode', { backend: 'local' as const }],
  ])('does not ask for the imports %s', async (_case, options) => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { gameRepository } = await open({ ...options, imports: [cloudImport()] });
    await screen.findByRole('main');
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    await comeBack();
    expect(gameRepository.listImportsCalls).toBe(0);
    expect(screen.queryByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).not.toBeInTheDocument();
  });
});

describe('Uploads to WebDAV', () => {
  it.each([
    ['does not say how it uploads', undefined, true],
    ['sends files at once', false, true],
    ['sends files in parts', true, false],
  ])('warns about a large file if Recompilerr %s: %s', async (_case, inParts, isWarned) => {
    const { ui } = await open({ uploadsInParts: inParts });
    await ui.click(await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
    const input = await screen.findByTestId(T.MODAL_UPLOAD_FILE_INPUT);
    const large = new File(['a'], 'Large.zip');
    Object.defineProperty(large, 'size', { value: 2 * 1024 ** 3 });
    await ui.upload(input, new File(['a'], 'Small.zip'));
    expect(screen.queryByTestId(T.MODAL_UPLOAD_LIMIT_HINT)).not.toBeInTheDocument();
    await ui.upload(input, large);
    expect(screen.getByText('Large.zip')).toBeInTheDocument();
    if (isWarned) {
      expect(screen.getByTestId(T.MODAL_UPLOAD_LIMIT_HINT)).toHaveTextContent('more than 1 GB');
    } else {
      expect(screen.queryByTestId(T.MODAL_UPLOAD_LIMIT_HINT)).not.toBeInTheDocument();
    }
  });

  it('says that the file is being saved in the storage, not only verified', async () => {
    const gameRepository = new SavingGameRepository({ games: [] });
    const { ui } = await open({ gameRepository });
    await ui.click(await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
    await ui.upload(await screen.findByTestId(T.MODAL_UPLOAD_FILE_INPUT), new File(['a'], 'Small.zip'));
    await ui.click(screen.getByRole('button', { name: 'Start upload' }));

    expect(await screen.findByText('Saving...')).toBeInTheDocument();
    expect(screen.getByText(/checks it and saves it in WebDAV/)).toBeInTheDocument();
    expect(screen.queryByText('Verifying archive...')).not.toBeInTheDocument();
    await ui.click(screen.getByRole('button', { name: 'Continue in background' }));
    expect(screen.getByTestId(T.MAIN_SHELL_UPLOAD_WIDGET)).toHaveTextContent(
      'Checking and saving in WebDAV...',
    );
    await act(async () => gameRepository.saved.resolve());
    expect(await screen.findByText(/Upload completed/)).toBeInTheDocument();
  });
});
