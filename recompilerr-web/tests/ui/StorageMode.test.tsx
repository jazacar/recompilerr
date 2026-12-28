import { act, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { StorageBackendMode } from '../../src/data/model/StorageBackendMode';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const ADMIN_USER: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin',
  initials: 'AD',
  role: 'ADMIN',
  active: true,
};
const STANDARD_USER: User = { ...ADMIN_USER, id: 'u-user', username: 'reader', role: 'USER' };

const game = (id: string, title: string): Game => ({
  id,
  console_id: 'switch',
  title,
  title_id: '0100000000010000',
  status: 'ready',
  progress: 100,
  phase_index: 5,
  has_build: true,
  os_ready: { windows: true, linux: false, steamdeck: false, macos: false },
  builds: [
    {
      id: `${id}-build`,
      version: 'v1.0.0',
      commit_hash: 'abc1234',
      target_os: 'windows',
      size_bytes: 1000,
      created_at: '2026-12-20T10:00:00Z',
      is_current: true,
    },
  ],
  logs: [],
  created_at: '2026-12-20T10:00:00Z',
  updated_at: '2026-12-20T10:00:00Z',
} as unknown as Game);

const T = RecompilerrTestTags;
const LOCAL_CARD = `${T.MAIN_SETTINGS_STORAGE_MODE_PREFIX}local`;
const CLOUD_CARD = `${T.MAIN_SETTINGS_STORAGE_MODE_PREFIX}cloud`;

function open(
  path: string,
  options: {
    mode?: StorageBackendMode;
    connected?: boolean;
    user?: User;
    lang?: LanguageCode;
    games?: Game[];
  } = {},
) {
  const user = options.user ?? ADMIN_USER;
  const settingsRepository = new FakeSettingsRepository({
    storageBackend: options.mode,
    cloudConnected: options.connected ?? options.mode === 'cloud',
  });
  const gameRepository = new FakeGameRepository({ games: options.games ?? [] });
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: user }),
      gameRepository,
      settingsRepository,
      userRepository: new FakeUserRepository([user]),
    },
    initialEntries: [path],
    lang: options.lang,
  });
  /** What the server does when another administrator changes the mode. */
  const changeModeElsewhere = async (mode: StorageBackendMode, games: Game[]) => {
    settingsRepository.settings.cloud.storage_backend = mode;
    gameRepository.games = games;
    const payload = await settingsRepository.getServerStatus();
    act(() => gameRepository.emitEvent({ type: 'server_status', payload }));
  };
  return { settingsRepository, gameRepository, changeModeElsewhere, ui: userEvent.setup() };
}

describe('Settings → Storage', () => {
  it('shows only the local settings in local mode, and none of them in Performance', async () => {
    const { settingsRepository, ui } = open('/settings/storage');

    const local = await screen.findByTestId(LOCAL_CARD);
    expect(within(screen.getByRole('radiogroup', { name: 'Storage mode' })).getAllByRole('radio')).toHaveLength(2);
    expect(local).toHaveAttribute('aria-checked', 'true');
    expect(local).toHaveTextContent('Active');
    expect(screen.getByTestId(CLOUD_CARD)).toHaveAttribute('aria-checked', 'false');
    const paths = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_PATHS);
    for (const folder of ['data', 'roms', 'builds', 'work']) {
      expect(paths).toHaveTextContent(`/var/lib/recompilerr/${folder}`);
    }
    expect(screen.queryByTestId(T.MAIN_SETTINGS_STORAGE_CLOUD_PANEL)).not.toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATION)).not.toBeInTheDocument();

    await ui.selectOptions(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_RETENTION), 'last3');
    await waitFor(() => expect(settingsRepository.settings.retention).toBe('last3'));

    await ui.click(screen.getByTestId(`${T.MAIN_SETTINGS_TAB_PREFIX}perf`));
    expect(await screen.findByTestId(T.MAIN_SETTINGS_CPU_SLIDER)).toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SETTINGS_STORAGE_PATHS)).not.toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SETTINGS_STORAGE_RETENTION)).not.toBeInTheDocument();
  });

  it('guides the setup of the cloud while local stays active, until it is activated', async () => {
    const { settingsRepository, ui } = open('/settings/storage');

    await ui.click(await screen.findByTestId(CLOUD_CARD));
    const activation = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATION);
    const activate = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATE_BTN);
    expect(screen.getByTestId(LOCAL_CARD)).toHaveAttribute('aria-checked', 'true');
    expect(within(activation).getAllByText('Pending')).toHaveLength(2);
    expect(activate).toBeDisabled();
    expect(screen.queryByTestId(T.MAIN_SETTINGS_STORAGE_LOCAL_PANEL)).not.toBeInTheDocument();
    const providers = screen.getByTestId(T.MAIN_SETTINGS_CLOUD_PROVIDERS);
    expect(providers.querySelector('.is-active')).toBeNull();

    await ui.type(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_ZIP_PW_INPUT), 'synthetic-password');
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_ZIP_PW_SAVE));
    expect(await within(activation).findAllByText('Done')).toHaveLength(1);
    expect(activate).toBeDisabled();

    await ui.type(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_OAUTH_CODE_INPUT), 'synthetic-code');
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_OAUTH_EXCHANGE_BTN));
    await waitFor(() => expect(activate).toBeEnabled());
    expect(providers.querySelectorAll('.is-active')).toHaveLength(1);
    expect(settingsRepository.settings.cloud.storage_backend).toBe('local');

    await ui.click(activate);
    await waitFor(() =>
      expect(screen.getByTestId(CLOUD_CARD)).toHaveAttribute('aria-checked', 'true'),
    );
    expect(settingsRepository.settings.cloud.storage_backend).toBe('cloud');
    expect(screen.queryByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATION)).not.toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SETTINGS_STORAGE_PATHS)).not.toBeInTheDocument();
    expect(await screen.findByTestId(T.MAIN_SHELL_STORAGE_LINK)).toHaveTextContent('Cloud · Drive');
  });

  it.each([
    ['en', 'while builds are queued or running (2)'],
    ['es', 'mientras hay compilaciones en cola o en curso (2)'],
  ] as const)('keeps the mode and says why the server rejects the change in %s', async (lang, reason) => {
    const { settingsRepository, ui } = open('/settings/storage', { mode: 'cloud', lang });
    settingsRepository.switchError = new ApiError(409, 'raw', 'storage_busy_builds', undefined, {
      count: 2,
    });

    await ui.click(await screen.findByTestId(LOCAL_CARD));
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATE_BTN));

    const activation = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATION);
    expect(await within(activation).findByRole('alert')).toHaveTextContent(reason);
    expect(screen.getByTestId(CLOUD_CARD)).toHaveAttribute('aria-checked', 'true');
  });

  it('moves the focus between the modes with the arrow keys without changing anything', async () => {
    const { settingsRepository, ui } = open('/settings/storage', { connected: true });

    (await screen.findByTestId(LOCAL_CARD)).focus();
    await ui.keyboard('{ArrowRight}');
    expect(screen.getByTestId(CLOUD_CARD)).toHaveFocus();
    expect(screen.queryByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATION)).not.toBeInTheDocument();
    await ui.keyboard('{Enter}');
    expect(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATE_BTN)).toBeEnabled();
    expect(settingsRepository.settings.cloud.storage_backend).toBe('local');
  });

  it('follows a change made by another administrator', async () => {
    const { changeModeElsewhere } = open('/settings/storage', { connected: true });

    expect(await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_LOCAL_PANEL)).toBeInTheDocument();
    await changeModeElsewhere('cloud', []);

    expect(await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_CLOUD_PANEL)).toBeInTheDocument();
    expect(screen.getByTestId(CLOUD_CARD)).toHaveAttribute('aria-checked', 'true');
  });

  it('continues an authorization that returns to the old address of the tab', async () => {
    const { settingsRepository, ui } = open('/settings/cloud?code=synthetic-code');

    const codeInput = await screen.findByTestId(T.MAIN_SETTINGS_CLOUD_OAUTH_CODE_INPUT);
    expect(codeInput).toHaveValue('synthetic-code');
    expect(screen.getByTestId(`${T.MAIN_SETTINGS_TAB_PREFIX}storage`)).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_OAUTH_EXCHANGE_BTN));

    // The provider only accepts the URI that the authorization was asked for
    await waitFor(() =>
      expect(settingsRepository.exchangeCalls).toEqual([
        { code: 'synthetic-code', redirect_uri: `${window.location.origin}/settings/cloud` },
      ]),
    );
    await waitFor(() => expect(codeInput).toHaveValue(''));
  });
});

describe('Active storage mode in the rest of the app', () => {
  it.each([
    { lang: 'en', mode: 'local', label: 'Local' },
    { lang: 'en', mode: 'cloud', label: 'Cloud · Drive' },
    { lang: 'es', mode: 'cloud', label: 'Nube · Drive' },
  ] as const)('links the sidebar to the settings of $mode in $lang', async ({ lang, mode, label }) => {
    const { ui } = open('/library', { lang, mode });

    const link = await screen.findByTestId(T.MAIN_SHELL_STORAGE_LINK);
    await waitFor(() => expect(link).toHaveTextContent(label));
    await ui.click(link);
    expect(await screen.findByTestId(`${T.MAIN_SETTINGS_STORAGE_MODE_PREFIX}local`)).toBeInTheDocument();
  });

  it('does not show the storage mode in the sidebar of regular users', async () => {
    open('/library', { user: STANDARD_USER });

    expect(await screen.findByTestId(T.MAIN_SHELL_SERVER_PILL)).toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SHELL_STORAGE_LINK)).not.toBeInTheDocument();
  });

  it('offers nothing of the cloud in local mode, even with a connected provider', async () => {
    const { ui } = open('/library', { connected: true, games: [game('local-game', 'Local Game')] });

    expect((await screen.findAllByText('Local Game')).length).toBeGreaterThan(0);
    expect(screen.queryByRole('button', { name: /to the cloud/i })).not.toBeInTheDocument();
    await ui.click(screen.getByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
    const dialog = within(await screen.findByTestId(T.MODAL_UPLOAD_DIALOG));
    expect(dialog.getByTestId(T.MODAL_UPLOAD_FILE_INPUT)).toBeInTheDocument();
    expect(dialog.queryByTestId(T.MODAL_UPLOAD_SOURCE_CLOUD)).not.toBeInTheDocument();
    expect(dialog.queryByTestId(T.MODAL_UPLOAD_CLOUD_HINT)).not.toBeInTheDocument();
  });

  it('hides the cloud actions of a game in local mode and offers them in cloud mode', async () => {
    const sample = game('sample', 'Sample');
    const { changeModeElsewhere } = open('/games/sample', { connected: true, games: [sample] });

    const history = await screen.findByTestId(T.MAIN_GAME_DETAIL_BUILD_HISTORY);
    expect(within(history).queryByRole('button', { name: /to the cloud/i })).toBeNull();
    expect(screen.queryByTestId(T.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD)).not.toBeInTheDocument();

    await changeModeElsewhere('cloud', [sample]);
    expect(await screen.findByTestId(T.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD)).toBeInTheDocument();
    expect(
      within(screen.getByTestId(T.MAIN_GAME_DETAIL_BUILD_HISTORY)).getByRole('button', {
        name: /to the cloud/i,
      }),
    ).toBeInTheDocument();
  });

  it('says in the upload dialog that cloud mode stores the ROM encrypted in the provider', async () => {
    const { ui } = open('/library', { mode: 'cloud' });

    await ui.click(await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
    const hint = await screen.findByTestId(T.MODAL_UPLOAD_CLOUD_HINT);
    expect(hint).toHaveTextContent('Google Drive');
    expect(hint).toHaveTextContent('AES-256');
    expect(screen.getByTestId(T.MODAL_UPLOAD_SOURCE_LOCAL)).toBeInTheDocument();
    expect(screen.getByTestId(T.MODAL_UPLOAD_SOURCE_CLOUD)).toBeInTheDocument();
  });

  it('shows the games of the new mode as soon as the server announces it', async () => {
    const { changeModeElsewhere } = open('/library', {
      connected: true,
      games: [game('local-game', 'Local Game')],
    });

    expect((await screen.findAllByText('Local Game')).length).toBeGreaterThan(0);
    await changeModeElsewhere('cloud', [game('cloud-game', 'Cloud Game')]);

    expect((await screen.findAllByText('Cloud Game')).length).toBeGreaterThan(0);
    expect(screen.queryByText('Local Game')).not.toBeInTheDocument();
  });

  it('shows the games of another storage of the same provider', async () => {
    const { settingsRepository, gameRepository } = open('/library', {
      mode: 'cloud',
      games: [game('drive-game', 'Drive Game')],
    });
    expect((await screen.findAllByText('Drive Game')).length).toBeGreaterThan(0);
    const status = await settingsRepository.getServerStatus();
    const changeStorage = (storage_id: string, title: string) => {
      gameRepository.games = [game(storage_id, title)];
      act(() =>
        gameRepository.emitEvent({
          type: 'server_status',
          payload: { ...status, active_cloud_provider: 'webdav', storage_id },
        }),
      );
    };

    changeStorage('storage-1', 'First Game');
    expect((await screen.findAllByText('First Game')).length).toBeGreaterThan(0);
    changeStorage('storage-2', 'Second Game');

    expect((await screen.findAllByText('Second Game')).length).toBeGreaterThan(0);
    expect(screen.queryByText('First Game')).not.toBeInTheDocument();
  });

  it('closes the page of a game that the new mode does not have', async () => {
    const { changeModeElsewhere } = open('/games/local-game', {
      connected: true,
      games: [game('local-game', 'Local Game')],
    });

    expect(await screen.findByTestId(T.MAIN_GAME_DETAIL_SCREEN)).toBeInTheDocument();
    await changeModeElsewhere('cloud', []);
    await waitFor(() =>
      expect(screen.queryByTestId(T.MAIN_GAME_DETAIL_SCREEN)).not.toBeInTheDocument(),
    );
  });
});
