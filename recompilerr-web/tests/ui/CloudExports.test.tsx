import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CloudExport } from '../../src/data/model/CloudExport';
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
import { FakeWebdavServer } from '../fakes/FakeWebdavServer';
import { renderWithProviders } from '../fakes/renderWithProviders';

const T = RecompilerrTestTags;
const KEY = 'recompilerr.cloud-exports';
const FILE = 'sample-windows-portable.zip';
const user = (id: string, role: User['role']): User => ({
  id,
  username: id,
  display_name: id,
  initials: 'US',
  role,
  active: true,
});
const USER = user('u-user', 'USER');
const ADMIN = user('u-admin', 'ADMIN');

const build = (id: string, patch: Partial<GameBuildArtifact> = {}): GameBuildArtifact => ({
  id,
  version: id,
  commit_hash: 'abc1234',
  target_os: 'windows',
  size_bytes: 5000,
  created_at: '2026-12-24T08:00:00Z',
  is_current: false,
  ...patch,
});

const game = (builds: GameBuildArtifact[]): Game => ({
  id: 'sample',
  console_id: 'switch',
  title: 'Sample Game',
  title_id: '0100ABCDEF012000',
  status: 'ready',
  progress: 100,
  phase_index: 4,
  updated_at: '2026-12-28T12:00:00Z',
  has_build: true,
  os_ready: { windows: true, linux: false, macos: false },
  builds,
});

/** The next list of exports waits for `gate`, and has what there was when it was asked for. */
class SlowListRepository extends FakeGameRepository {
  gate: Deferred<void> | null = null;
  async listCloudExports(): Promise<CloudExport[]> {
    const list = await super.listCloudExports();
    await this.gate?.promise;
    return list;
  }
}

async function open(
  options: {
    provider?: 'webdav' | 'google_drive';
    currentUser?: User;
    lang?: LanguageCode;
    path?: string;
    builds?: GameBuildArtifact[];
    gameRepository?: FakeGameRepository;
  } = {},
) {
  const currentUser = options.currentUser ?? USER;
  const server = new FakeWebdavServer();
  server.folders.set('/Recompilerr', 'storage-known');
  const settingsRepository = new FakeSettingsRepository({
    cloudConnected: true,
    webdavServer: server,
  });
  if (options.provider !== 'google_drive') {
    await settingsRepository.connectWebdav({
      url: server.url,
      username: server.username,
      password: server.password,
      encrypt_files: false,
    });
  }
  settingsRepository.settings.cloud.storage_backend = 'cloud';
  settingsRepository.settings.cloud.zip_password_set = true;
  const gameRepository = options.gameRepository ?? new FakeGameRepository();
  gameRepository.games = [game(options.builds ?? [build('b1', { is_current: true })])];
  gameRepository.exportsInBackground = options.provider !== 'google_drive';
  const view = renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: currentUser }),
      gameRepository,
      settingsRepository,
      userRepository: new FakeUserRepository([currentUser]),
    },
    initialEntries: [options.path ?? '/games/sample'],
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

const exportNow = async (ui: ReturnType<typeof userEvent.setup>) =>
  ui.click(await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD));
const panel = () => screen.queryByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);

const clear = () => window.localStorage.removeItem(KEY);
beforeEach(clear);
afterEach(() => {
  clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('Exports to WebDAV', () => {
  it('goes on in the background for any user, and says where the file is', async () => {
    const { gameRepository, ui } = await open();
    await exportNow(ui);

    const widget = await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    expect(widget).toHaveTextContent('Checking the file');
    expect(screen.getByText(/It goes on in the server/)).toBeInTheDocument();
    // Only administrators have those settings
    expect(widget).not.toHaveTextContent('you cannot change the storage');

    gameRepository.cloudExports[0].step = 'copying';
    await comeBack();
    await waitFor(() => expect(widget).toHaveTextContent('Copying it inside your storage'));

    gameRepository.completeExport('export-1');
    await comeBack();
    expect(await screen.findByText(`Saved to the cloud: ${FILE}`)).toBeInTheDocument();
    expect(widget).toHaveTextContent(`downloads/export-1/${FILE}`);
    expect(widget).not.toHaveTextContent('storage-known');
    expect(widget).not.toHaveTextContent('AES-256');
  });

  it('says that the file is encrypted only if it is', async () => {
    const { gameRepository, ui } = await open();
    await exportNow(ui);
    await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    gameRepository.completeExport('export-1', true);
    await comeBack();
    expect(
      await screen.findByText(`Saved to the cloud (AES-256 encrypted ZIP): ${FILE}`),
    ).toBeInTheDocument();
    expect(panel()).toHaveTextContent('Saved in the cloud (AES-256 encrypted ZIP)');
  });

  it('asks again by itself while an export runs, and stops when it ends', async () => {
    const { gameRepository, ui } = await open();
    await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD);
    // Nothing to follow: a server that does not have the list is never asked for it
    expect(gameRepository.listExportsCalls).toBe(0);
    await exportNow(ui);
    await waitFor(() => expect(gameRepository.listExportsCalls).toBe(1));
    vi.useFakeTimers();
    await comeBack();
    expect(gameRepository.listExportsCalls).toBe(2);
    await act(() => vi.advanceTimersByTimeAsync(5_100));
    expect(gameRepository.listExportsCalls).toBe(4);
    gameRepository.completeExport('export-1');
    await comeBack();
    const calls = gameRepository.listExportsCalls;
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    expect(gameRepository.listExportsCalls).toBe(calls);
  });

  it('is still known after the page is loaded again', async () => {
    const first = await open();
    await exportNow(first.ui);
    await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    first.view.unmount();

    first.gameRepository.completeExport('export-1');
    await open({ gameRepository: first.gameRepository });
    expect(await screen.findByText(`Saved to the cloud: ${FILE}`)).toBeInTheDocument();
  });

  it('does not show the exports of another user of the same browser', async () => {
    const first = await open();
    await exportNow(first.ui);
    await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    first.view.unmount();

    await open({ gameRepository: first.gameRepository, currentUser: ADMIN });
    await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD);
    expect(panel()).not.toBeInTheDocument();
  });

  it.each<[LanguageCode, string]>([
    ['en', 'Look for the file in the downloads folder'],
    ['es', 'Busca el archivo en la carpeta downloads'],
  ])('does not say how it ended if the server restarted, and can repeat it (%s)', async (lang, text) => {
    const { gameRepository, ui } = await open({ lang });
    await exportNow(ui);
    const widget = await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    gameRepository.cloudExports = [];
    await comeBack();
    await waitFor(() => expect(widget).toHaveTextContent(text));
    // It can have ended before, while the page was closed
    expect(widget).not.toHaveTextContent(lang === 'en' ? 'Not saved' : 'No guardado');

    await ui.click(screen.getByTestId(`${T.MAIN_SHELL_EXPORT_RETRY_PREFIX}export-1`));
    expect(await screen.findByTestId(`${T.MAIN_SHELL_EXPORT_PREFIX}export-2`)).toBeInTheDocument();
    expect(screen.queryByTestId(`${T.MAIN_SHELL_EXPORT_PREFIX}export-1`)).not.toBeInTheDocument();
    expect(gameRepository.exportedCloudCalls[1]).toMatchObject({
      gameId: 'sample',
      artifactId: 'current-windows',
    });
  });

  it('keeps the failed export if it cannot be repeated', async () => {
    const { gameRepository, ui } = await open();
    await exportNow(ui);
    const widget = await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET);
    gameRepository.cloudExports[0].status = 'failed';
    gameRepository.cloudExports[0].error = { error: 'full', code: 'cloud_storage_full' };
    await comeBack();
    await waitFor(() => expect(widget).toHaveTextContent('Not saved in the cloud'));
    expect(widget).not.toHaveTextContent('The server stopped');

    gameRepository.exportError = new ApiError(503, 'The storage does not answer');
    await ui.click(screen.getByTestId(`${T.MAIN_SHELL_EXPORT_RETRY_PREFIX}export-1`));
    expect(await screen.findByText('The storage does not answer')).toBeInTheDocument();
    expect(screen.getByTestId(`${T.MAIN_SHELL_EXPORT_PREFIX}export-1`)).toBeInTheDocument();
  });

  it('does not take a new export for a lost one because of an earlier list', async () => {
    const gameRepository = new SlowListRepository();
    const { ui } = await open({
      gameRepository,
      builds: [build('b1', { is_current: true }), build('b2')],
    });
    await exportNow(ui);
    await waitFor(() => expect(gameRepository.listExportsCalls).toBe(1));
    const gate = new Deferred<void>();
    gameRepository.gate = gate;
    await comeBack(); // this list only has the first export
    // The tab goes to the background, so the new export does not ask for a newer list
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
    const history = within(screen.getByTestId(T.MAIN_GAME_DETAIL_BUILD_HISTORY));
    await ui.click(history.getAllByRole('button', { name: 'Save to the cloud' })[1]);
    const second = await screen.findByTestId(`${T.MAIN_SHELL_EXPORT_PREFIX}export-2`);
    await act(async () => gate.resolve());
    expect(second).toHaveAttribute('data-status', 'running');
  });

  it('comes back to the panel when a hidden export ends', async () => {
    const { gameRepository, ui } = await open();
    await exportNow(ui);
    await ui.click(await screen.findByTestId(`${T.MAIN_SHELL_EXPORT_HIDE_PREFIX}export-1`));
    expect(panel()).not.toBeInTheDocument();
    gameRepository.completeExport('export-1');
    await comeBack();
    const item = await screen.findByTestId(`${T.MAIN_SHELL_EXPORT_PREFIX}export-1`);
    await ui.click(within(item).getByRole('button', { name: `Hide ${FILE}` }));
    expect(panel()).not.toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toBe('[]');
  });

  it('takes the changes of another tab', async () => {
    const { ui } = await open();
    await exportNow(ui);
    await screen.findByTestId(`${T.MAIN_SHELL_EXPORT_PREFIX}export-1`);
    const [mine] = JSON.parse(window.localStorage.getItem(KEY) ?? '[]');
    const other = { ...mine, item: { ...mine.item, id: 'other-tab' } };
    window.localStorage.setItem(KEY, JSON.stringify([other, mine]));
    act(() => void window.dispatchEvent(new StorageEvent('storage', { key: KEY })));

    await ui.click(screen.getByTestId(`${T.MAIN_SHELL_EXPORT_HIDE_PREFIX}export-1`));
    expect(screen.getByTestId(`${T.MAIN_SHELL_EXPORT_PREFIX}other-tab`)).toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toContain('other-tab');
  });

  it('tells administrators in Settings that the storage cannot change', async () => {
    const first = await open({ currentUser: ADMIN });
    await exportNow(first.ui);
    expect(await screen.findByTestId(T.MAIN_SHELL_CLOUD_TASKS_WIDGET)).toHaveTextContent(
      'you cannot change the storage',
    );
    first.view.unmount();
    await open({
      gameRepository: first.gameRepository,
      currentUser: ADMIN,
      path: '/settings/storage',
    });
    expect(await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_BUSY_BANNER)).toBeInTheDocument();
  });

  it('works as before with Google Drive', async () => {
    const { gameRepository, ui } = await open({ provider: 'google_drive' });
    await exportNow(ui);
    expect(
      await screen.findByText(`Saved to the cloud (AES-256 encrypted ZIP): ${FILE}`),
    ).toBeInTheDocument();
    expect(panel()).not.toBeInTheDocument();
    expect(gameRepository.exportedCloudCalls[0].background).toBe(false);
    expect(gameRepository.listExportsCalls).toBe(0);
  });
});

describe('Builds with the ZIP password', () => {
  it('says it for each build, whatever the settings are', async () => {
    await open({
      builds: [build('b1', { is_current: true, encrypted: false }), build('b2', { encrypted: true })],
    });
    const history = await screen.findByTestId(T.MAIN_GAME_DETAIL_BUILD_HISTORY);
    const [first, second] = history.querySelectorAll('.build-history-item');
    expect(first).not.toHaveTextContent('ZIP with password');
    expect(second).toHaveTextContent('ZIP with password');
    expect(screen.queryByText(/you need the ZIP password/)).not.toBeInTheDocument();
  });

  it('says next to the download that the password is needed', async () => {
    await open({ builds: [build('b1', { is_current: true, encrypted: true })] });
    expect(await screen.findByText(/you need the ZIP password/)).toBeInTheDocument();
  });

  it('says nothing if the server does not know it', async () => {
    await open({ provider: 'google_drive' });
    const history = await screen.findByTestId(T.MAIN_GAME_DETAIL_BUILD_HISTORY);
    expect(history).toHaveTextContent('b1');
    expect(history).not.toHaveTextContent('ZIP with password');
    expect(screen.queryByText(/you need the ZIP password/)).not.toBeInTheDocument();
  });
});
