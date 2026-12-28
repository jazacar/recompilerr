import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { CloudTestResponse } from '../../src/data/model/CloudTestResponse';
import type { StorageBackendMode } from '../../src/data/model/StorageBackendMode';
import type { User } from '../../src/data/model/User';
import type { WebdavConnectRequest } from '../../src/data/model/WebdavConnectRequest';
import type { WebdavConnectResponse } from '../../src/data/model/WebdavConnectResponse';
import { ApiError } from '../../src/data/remote/ApiError';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { FakeWebdavServer } from '../fakes/FakeWebdavServer';
import { renderWithProviders } from '../fakes/renderWithProviders';

const ADMIN: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin',
  initials: 'AD',
  role: 'ADMIN',
  active: true,
};
const T = RecompilerrTestTags;
const CLOUD_CARD = `${T.MAIN_SETTINGS_STORAGE_MODE_PREFIX}cloud`;
const PROVIDER = T.MAIN_SETTINGS_CLOUD_PROVIDER_PREFIX;
const PEM = '-----BEGIN CERTIFICATE-----\nc3ludGhldGlj\n-----END CERTIFICATE-----';

/** The connection test waits until it is canceled. */
class HangingSettingsRepository extends FakeSettingsRepository {
  async connectWebdav(
    req: WebdavConnectRequest,
    signal?: AbortSignal,
  ): Promise<WebdavConnectResponse> {
    this.webdavConnectCalls.push(req);
    return new Promise((_resolve, reject) => {
      signal?.addEventListener('abort', () => reject(signal.reason as Error));
    });
  }
}

class HangingTestSettingsRepository extends FakeSettingsRepository {
  async testCloudConnection(signal?: AbortSignal): Promise<CloudTestResponse> {
    return new Promise((_resolve, reject) => {
      signal?.addEventListener('abort', () => reject(signal.reason as Error));
    });
  }
}

async function open(
  options: {
    offered?: boolean;
    /** With the connection that `connect` makes already saved. */
    saved?: Partial<WebdavConnectRequest>;
    googleConnected?: boolean;
    mode?: StorageBackendMode;
    zipPassword?: boolean;
    lang?: LanguageCode;
    hangs?: 'connect' | 'test';
    path?: string;
  } = {},
) {
  const server = new FakeWebdavServer();
  server.folders.set('/Recompilerr', 'storage-known');
  server.games.set('/Recompilerr', 'storage-known');
  const Repository =
    options.hangs === 'connect'
      ? HangingSettingsRepository
      : options.hangs === 'test'
        ? HangingTestSettingsRepository
        : FakeSettingsRepository;
  const settingsRepository = new Repository({
    cloudConnected: options.googleConnected,
    webdavServer: options.offered === false ? undefined : server,
  });
  if (options.saved) {
    await settingsRepository.connectWebdav({
      url: server.url,
      username: server.username,
      password: server.password,
      ...options.saved,
    });
    settingsRepository.webdavConnectCalls = [];
  }
  settingsRepository.settings.cloud.storage_backend = options.mode ?? 'local';
  settingsRepository.settings.cloud.zip_password_set = options.zipPassword ?? false;
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
      gameRepository: new FakeGameRepository({ games: [] }),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN]),
    },
    initialEntries: [options.path ?? '/settings/storage'],
    lang: options.lang,
  });
  const ui = userEvent.setup();
  if (!options.path) await ui.click(await screen.findByTestId(CLOUD_CARD));
  return { server, settingsRepository, ui };
}

type Ui = ReturnType<typeof userEvent.setup>;

async function showWebdav(ui: Ui) {
  await ui.click(await screen.findByTestId(`${PROVIDER}webdav`));
}

async function fill(ui: Ui, testId: string, value: string) {
  await ui.clear(screen.getByTestId(testId));
  await ui.paste(value);
}

async function fillAccount(ui: Ui, server: FakeWebdavServer) {
  await fill(ui, T.MAIN_SETTINGS_WEBDAV_URL, server.url);
  await fill(ui, T.MAIN_SETTINGS_WEBDAV_USERNAME, server.username);
  await fill(ui, T.MAIN_SETTINGS_WEBDAV_PASSWORD, server.password);
}

const connect = (ui: Ui) => ui.click(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CONNECT_BTN));

describe('WebDAV in a server that does not offer it', () => {
  it('stays as a provider for later, without anything to choose', async () => {
    await open({ offered: false });

    const providers = await screen.findByTestId(T.MAIN_SETTINGS_CLOUD_PROVIDERS);
    expect(within(providers).getByText('WebDAV').closest('.cloud-provider-card')).toHaveTextContent(
      'Coming soon',
    );
    expect(within(providers).queryAllByRole('button')).toHaveLength(0);
    expect(screen.getByText(/Google Drive is available today/)).toBeInTheDocument();
    expect(screen.getByTestId(CLOUD_CARD)).toHaveTextContent('AES-256');
    expect(screen.queryByTestId(T.MAIN_SETTINGS_WEBDAV_CARD)).not.toBeInTheDocument();
    expect(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_ZIP_PW_INPUT)).toBeInTheDocument();
  });
});

describe('Connecting WebDAV', () => {
  it('connects without encryption by default, and the cloud can be activated without a ZIP password', async () => {
    const { server, settingsRepository, ui } = await open();
    await showWebdav(ui);

    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_FORM_ENCRYPT)).not.toBeChecked();
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CARD)).toHaveTextContent(
      'anyone with access to that storage can open them',
    );
    expect(screen.getByTestId(CLOUD_CARD)).not.toHaveTextContent('AES-256');
    const activation = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATION);
    expect(within(activation).getAllByRole('listitem')).toHaveLength(1);

    await fillAccount(ui, server);
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_PASSWORD)).toHaveAttribute('type', 'password');
    await connect(ui);

    expect(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_SUMMARY)).toHaveTextContent(server.url);
    expect(settingsRepository.webdavConnectCalls).toEqual([
      {
        url: server.url,
        username: server.username,
        password: server.password,
        root_folder: 'Recompilerr',
        ca_certificate: '',
        encrypt_files: false,
      },
    ]);
    expect(screen.queryByDisplayValue(server.password)).not.toBeInTheDocument();
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_USED)).toHaveTextContent(
      /without shared folders: 3(\.0+)? GB/,
    );

    const activate = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATE_BTN);
    await waitFor(() => expect(activate).toBeEnabled());
    await ui.click(activate);
    await waitFor(() => expect(settingsRepository.settings.cloud.storage_backend).toBe('cloud'));
    expect(await screen.findByTestId(T.MAIN_SHELL_STORAGE_LINK)).toHaveTextContent('Cloud · WebDAV');
  });

  it('asks for the ZIP password only if the files are encrypted', async () => {
    const { server, settingsRepository, ui } = await open();
    await showWebdav(ui);
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_FORM_ENCRYPT));
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CARD)).toHaveTextContent('set the ZIP password');
    await fillAccount(ui, server);
    await connect(ui);

    await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_ENCRYPTION);
    const activation = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATION);
    expect(within(activation).getAllByRole('listitem')).toHaveLength(2);
    expect(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATE_BTN)).toBeDisabled();

    await fill(ui, T.MAIN_SETTINGS_CLOUD_ZIP_PW_INPUT, 'synthetic-password');
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_ZIP_PW_SAVE));
    await waitFor(() =>
      expect(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_ACTIVATE_BTN)).toBeEnabled(),
    );
    expect(settingsRepository.settings.cloud.webdav?.encrypt_files).toBe(true);
  });

  it('warns about http:// and checks the fields before the server is asked', async () => {
    const { settingsRepository, ui } = await open();
    await showWebdav(ui);
    await connect(ui);
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_URL)).toHaveFocus();
    expect(settingsRepository.webdavConnectCalls).toHaveLength(0);

    expect(screen.queryByTestId(T.MAIN_SETTINGS_WEBDAV_HTTP_WARNING)).not.toBeInTheDocument();
    await fill(ui, T.MAIN_SETTINGS_WEBDAV_URL, 'http://nas.local/dav');
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_HTTP_WARNING)).toHaveTextContent(
      'without protection',
    );
  });

  it('sends the certificate of the authority, and rejects other text', async () => {
    const { server, settingsRepository, ui } = await open();
    await showWebdav(ui);
    await fillAccount(ui, server);
    await ui.type(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CA_INPUT), 'something else');
    await connect(ui);
    expect(settingsRepository.webdavConnectCalls).toHaveLength(0);
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CA_TOGGLE)).toHaveAttribute('open');

    await ui.upload(
      screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CA_FILE),
      new File([`${PEM}\n`], 'ca.pem'),
    );
    await waitFor(() =>
      expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CA_INPUT)).toHaveValue(PEM),
    );
    await connect(ui);
    await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_SUMMARY);
    expect(settingsRepository.webdavConnectCalls[0].ca_certificate).toBe(PEM);
  });

  it.each([
    ['en', 'does not accept the user or the password', 'Failed'],
    ['es', 'no acepta el usuario o la contraseña', 'Ha fallado'],
  ] as const)('shows the step that failed and why in %s', async (lang, message, failed) => {
    const { server, ui } = await open({ lang });
    await showWebdav(ui);
    await fillAccount(ui, server);
    await fill(ui, T.MAIN_SETTINGS_WEBDAV_PASSWORD, 'wrong');
    await connect(ui);

    expect(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_ERROR)).toHaveTextContent(message);
    const steps = within(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_STEPS)).getAllByRole('listitem');
    expect(steps).toHaveLength(10);
    expect(steps[0]).toHaveTextContent(failed);
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_PASSWORD)).toHaveFocus();

    // It was about the earlier values
    await ui.type(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_PASSWORD), 'x');
    expect(screen.queryByTestId(T.MAIN_SETTINGS_WEBDAV_ERROR)).not.toBeInTheDocument();
  });

  it('marks the steps before the one that failed as done', async () => {
    const { server, ui } = await open();
    server.failure = new ApiError(400, 'raw', 'cloud_rename_failed', undefined, { step: 'rename' });
    await showWebdav(ui);
    await fillAccount(ui, server);
    await connect(ui);

    const steps = within(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_STEPS)).getAllByRole(
      'listitem',
    );
    expect(steps.map((step) => step.dataset.state)).toEqual([
      ...Array<string>(5).fill('done'),
      'failed',
      ...Array<string>(4).fill('pending'),
    ]);
  });

  it('asks before it creates the folder', async () => {
    const { server, settingsRepository, ui } = await open();
    await showWebdav(ui);
    await fillAccount(ui, server);
    await fill(ui, T.MAIN_SETTINGS_WEBDAV_FOLDER, 'Games');
    await connect(ui);

    const question = await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_QUESTION);
    expect(question).toHaveTextContent('/Games does not exist yet');
    expect(question).toHaveFocus();
    expect(server.folders.has('/Games')).toBe(false);

    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CREATE_FOLDER_BTN));
    await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_SUMMARY);
    expect(server.folders.has('/Games')).toBe(true);
    expect(settingsRepository.webdavConnectCalls[1]).toMatchObject({
      root_folder: 'Games',
      password: server.password,
      create_root_folder: true,
    });
  });

  it('only offers a new storage if the server never had one', async () => {
    const { server, ui } = await open();
    server.folders.set('/Recompilerr', null);
    await showWebdav(ui);
    await fillAccount(ui, server);
    await connect(ui);

    await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_QUESTION);
    expect(screen.queryByTestId(T.MAIN_SETTINGS_WEBDAV_RESTORE_BTN)).not.toBeInTheDocument();
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_START_NEW_BTN));
    await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_SUMMARY);
  });

  it('can cancel the test and keeps what was typed', async () => {
    const { server, settingsRepository, ui } = await open({ hangs: 'connect' });
    await showWebdav(ui);
    await fillAccount(ui, server);
    await connect(ui);
    expect(await screen.findByText(/Testing the connection/)).toBeInTheDocument();
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_URL)).toBeDisabled();

    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CANCEL_BTN));
    await waitFor(() => expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_URL)).toBeEnabled());
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_URL)).toHaveValue(server.url);
    expect(screen.queryByTestId(T.MAIN_SETTINGS_WEBDAV_ERROR)).not.toBeInTheDocument();
    expect(settingsRepository.settings.cloud.active_provider).toBe('google_drive');
  });
});

describe('A saved WebDAV connection', () => {
  it('asks for the password again only if the server or the user changes', async () => {
    const { server, settingsRepository, ui } = await open({ saved: {} });
    await ui.click(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_CHANGE_BTN));
    const password = screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_PASSWORD);
    expect(password).toHaveValue('');
    expect(password).not.toBeRequired();
    // The form has its own switch
    expect(screen.queryByTestId(T.MAIN_SETTINGS_WEBDAV_ENCRYPTION)).not.toBeInTheDocument();

    await fill(ui, T.MAIN_SETTINGS_WEBDAV_URL, 'https://other.example.com/dav/');
    expect(password).toBeRequired();
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_CARD)).toHaveTextContent(
      'not sent to another server',
    );
    await connect(ui);
    expect(settingsRepository.webdavConnectCalls).toHaveLength(0);
    expect(password).toHaveFocus();

    await fill(ui, T.MAIN_SETTINGS_WEBDAV_URL, server.url);
    await connect(ui);
    await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_SUMMARY);
    expect(settingsRepository.webdavConnectCalls[0]).not.toHaveProperty('password');
  });

  it('lets choose what to do if the storage lost its ID, from the test of the connection', async () => {
    const { server, settingsRepository, ui } = await open({ saved: {}, lang: 'es' });
    server.folders.set('/Recompilerr', null);
    await ui.click(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_TEST_BTN));

    expect(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_QUESTION)).toHaveTextContent(
      'parece el mismo almacenamiento',
    );
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_RESTORE_BTN));
    await waitFor(() => expect(server.folders.get('/Recompilerr')).toBe('storage-known'));
    expect(settingsRepository.webdavConnectCalls).toHaveLength(1);
    expect(settingsRepository.webdavConnectCalls[0].missing_id_action).toBe('restore');
    expect(await screen.findByText(/Mantienen|mantienen/)).toBeInTheDocument();
  });

  it('does not offer to keep the games in a folder that has none of them', async () => {
    const { server, ui } = await open({ saved: {} });
    server.folders.set('/Other', null);
    await ui.click(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_CHANGE_BTN));
    await fill(ui, T.MAIN_SETTINGS_WEBDAV_FOLDER, 'Other');
    await connect(ui);

    expect(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_QUESTION)).toHaveTextContent(
      'stay hidden until',
    );
    expect(screen.queryByTestId(T.MAIN_SETTINGS_WEBDAV_RESTORE_BTN)).not.toBeInTheDocument();
    expect(server.folders.get('/Other')).toBeNull();
  });

  it('says that the test worked, with the used space', async () => {
    const { server, ui } = await open({ saved: {} });
    server.limitBytes = 10 * 1024 ** 3;
    await ui.click(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_TEST_BTN));
    expect(await screen.findByText('The connection works.')).toBeInTheDocument();
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_USED)).toHaveTextContent(
      'Limit of the account: 10.00 GB',
    );
  });

  it('shows the step of a test that failed', async () => {
    const { server, ui } = await open({ saved: {} });
    server.failure = new ApiError(400, 'raw', 'cloud_storage_full', undefined, { step: 'upload' });
    await ui.click(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_TEST_BTN));
    expect(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_ERROR)).toHaveTextContent('no space left');
    const steps = within(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_STEPS)).getAllByRole('listitem');
    expect(steps[3]).toHaveTextContent(/Upload a test file.*Failed/);
    // The connection is still saved
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_SUMMARY)).toBeInTheDocument();
  });

  it('can cancel the test', async () => {
    const { ui } = await open({ saved: {}, hangs: 'test' });
    await ui.click(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_TEST_BTN));
    await ui.click(await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_CANCEL_BTN));
    expect(await screen.findByText('Connection test canceled')).toBeInTheDocument();
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_TEST_BTN)).toBeEnabled();
    expect(screen.queryByTestId(T.MAIN_SETTINGS_WEBDAV_ERROR)).not.toBeInTheDocument();
  });

  it('is disconnected after a confirmation, and only needs the password to come back', async () => {
    const { settingsRepository, ui } = await open({ saved: {}, mode: 'cloud' });
    await ui.click(await screen.findByTestId(T.MAIN_SETTINGS_CLOUD_DISCONNECT_BTN));
    const dialog = await screen.findByRole('dialog', { name: 'Disconnect WebDAV?' });
    expect(settingsRepository.settings.cloud.connected).toBe(true);
    await ui.click(within(dialog).getByRole('button', { name: 'Disconnect' }));

    expect(await screen.findByText('WebDAV disconnected')).toBeInTheDocument();
    expect(settingsRepository.settings.cloud.storage_backend).toBe('local');
    await ui.click(screen.getByTestId(CLOUD_CARD));
    await showWebdav(ui);
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_URL)).toHaveValue(
      settingsRepository.settings.cloud.webdav?.url,
    );
    expect(screen.getByTestId(T.MAIN_SETTINGS_WEBDAV_PASSWORD)).toBeRequired();
  });

  it('turns the encryption on only with a ZIP password', async () => {
    const { settingsRepository, ui } = await open({ saved: {} });
    const toggle = await screen.findByTestId(T.MAIN_SETTINGS_WEBDAV_ENCRYPT_TOGGLE);
    expect(toggle).toBeDisabled();
    await fill(ui, T.MAIN_SETTINGS_CLOUD_ZIP_PW_INPUT, 'synthetic-password');
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_ZIP_PW_SAVE));
    await waitFor(() => expect(toggle).toBeEnabled());
    await ui.click(toggle);
    await waitFor(() =>
      expect(settingsRepository.settings.cloud.webdav?.encrypt_files).toBe(true),
    );
    expect(screen.getByTestId(CLOUD_CARD)).toHaveTextContent('AES-256');
  });

  it('can go back to Google Drive without signing in again', async () => {
    const { settingsRepository, ui } = await open({
      saved: {},
      googleConnected: true,
      mode: 'cloud',
      zipPassword: true,
    });
    await ui.click(await screen.findByTestId(`${PROVIDER}google_drive`));
    // What the settings say is of WebDAV
    expect(screen.queryByTestId(T.MAIN_SETTINGS_CLOUD_DISCONNECT_BTN)).not.toBeInTheDocument();
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_USE_BTN));
    await waitFor(() =>
      expect(settingsRepository.settings.cloud.active_provider).toBe('google_drive'),
    );
    expect(settingsRepository.settings.cloud.storage_backend).toBe('cloud');
  });
});

describe('The upload dialog with WebDAV', () => {
  it.each([
    [false, 'without encryption'],
    [true, 'AES-256'],
  ])('says how the files are stored (encrypted: %s)', async (encrypt_files, text) => {
    const { ui } = await open({
      saved: { encrypt_files },
      mode: 'cloud',
      zipPassword: true,
      path: '/library',
    });
    await ui.click(await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
    expect(await screen.findByText(/stored in WebDAV/)).toHaveTextContent(text);
  });
});
