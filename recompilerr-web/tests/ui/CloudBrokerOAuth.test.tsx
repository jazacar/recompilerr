import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { User } from '../../src/data/model/User';
import { GooglePickerHelper } from '../../src/util/GooglePickerHelper';
import { RecompilerrTestTags as T } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const BROKER_ORIGIN = 'https://oauth.recompilerr.dev';
const ADMIN_USER: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin',
  initials: 'AD',
  role: 'ADMIN',
  active: true,
};

afterEach(() => {
  GooglePickerHelper.setOpenerForTests(null);
  vi.restoreAllMocks();
});

function openApp(
  route: string,
  options: {
    brokerAvailable?: boolean;
    connected?: boolean;
    oauthMode?: 'broker' | 'custom';
    storageBackend?: 'local' | 'cloud';
  } = {},
) {
  const authRepository = new FakeAuthRepository({ initialUser: ADMIN_USER });
  const gameRepository = new FakeGameRepository({ games: [] });
  const settingsRepository = new FakeSettingsRepository({
    cloudConnected: options.connected ?? false,
    cloudOAuthMode: options.oauthMode ?? (options.brokerAvailable ? 'broker' : 'custom'),
    oauthBrokerAvailable: options.brokerAvailable ?? true,
    oauthBrokerOrigin: BROKER_ORIGIN,
    storageBackend: options.storageBackend ?? 'local',
  });
  const ui = userEvent.setup();
  renderWithProviders({
    initialEntries: [route],
    container: {
      authRepository,
      gameRepository,
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    },
  });
  return { settingsRepository, gameRepository, ui };
}

describe('One-click Google Drive OAuth broker & Google Picker', () => {
  it('completes one-click broker sign-in via trusted popup postMessage and ignores untrusted messages', async () => {
    const openSpy = vi.spyOn(window, 'open').mockReturnValue({} as Window);
    const { settingsRepository, ui } = openApp('/settings/storage', { brokerAvailable: true });

    await ui.click(await screen.findByTestId(`${T.MAIN_SETTINGS_STORAGE_MODE_PREFIX}cloud`));

    const startBtn = await screen.findByTestId(T.MAIN_SETTINGS_CLOUD_BROKER_START_BTN);
    expect(startBtn).toBeInTheDocument();
    const advancedDetails = screen.getByTestId(T.MAIN_SETTINGS_CLOUD_CUSTOM_TOGGLE);
    expect(advancedDetails).not.toHaveAttribute('open');

    await ui.click(startBtn);
    await waitFor(() => expect(openSpy).toHaveBeenCalledTimes(1));
    expect(settingsRepository.startOAuthCalls[0]).toMatchObject({
      mode: 'broker',
      handoff_mode: 'popup',
    });

    // Untrusted origin is ignored
    fireEvent(
      window,
      new MessageEvent('message', {
        origin: 'https://evil.example.com',
        data: {
          type: 'recompilerr:gdrive-oauth-handoff',
          handoff_token: 'rcb1.evil.tok',
          state: 'rc-fake-broker-state',
        },
      }),
    );
    expect(settingsRepository.exchangeCalls).toHaveLength(0);

    // Wrong state from trusted origin is ignored
    fireEvent(
      window,
      new MessageEvent('message', {
        origin: BROKER_ORIGIN,
        data: {
          type: 'recompilerr:gdrive-oauth-handoff',
          handoff_token: 'rcb1.wrong.state',
          state: 'rc-other-state',
        },
      }),
    );
    expect(settingsRepository.exchangeCalls).toHaveLength(0);

    // Trusted origin + matching state completes connection automatically
    fireEvent(
      window,
      new MessageEvent('message', {
        origin: BROKER_ORIGIN,
        data: {
          type: 'recompilerr:gdrive-oauth-handoff',
          handoff_token: 'rcb1.valid.handoff',
          state: 'rc-fake-broker-state',
        },
      }),
    );

    await waitFor(() =>
      expect(settingsRepository.exchangeCalls).toEqual([
        {
          mode: 'broker',
          handoff_token: 'rcb1.valid.handoff',
          state: 'rc-fake-broker-state',
        },
      ]),
    );
    expect(settingsRepository.settings.cloud.connected).toBe(true);
    expect(settingsRepository.settings.cloud.oauth_mode).toBe('broker');
  });

  it('supports manual LAN handoff code entry and fragment redirect auto-completion', async () => {
    vi.spyOn(window, 'open').mockReturnValue(null);
    const { settingsRepository, ui } = openApp('/settings/storage', { brokerAvailable: true });

    await ui.click(await screen.findByTestId(`${T.MAIN_SETTINGS_STORAGE_MODE_PREFIX}cloud`));
    await ui.click(await screen.findByTestId(T.MAIN_SETTINGS_CLOUD_BROKER_START_BTN));

    const handoffInput = await screen.findByTestId(T.MAIN_SETTINGS_CLOUD_BROKER_HANDOFF_INPUT);
    await ui.type(handoffInput, 'rcb1.lan.manual');
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_CLOUD_BROKER_EXCHANGE_BTN));

    await waitFor(() =>
      expect(settingsRepository.exchangeCalls).toEqual([
        {
          mode: 'broker',
          handoff_token: 'rcb1.lan.manual',
          state: 'rc-fake-broker-state',
        },
      ]),
    );
  });

  it('auto-completes broker handoff when returning with URL fragment parameters', async () => {
    const { settingsRepository } = openApp(
      '/settings/storage#gdrive_handoff=rcb1.frag.tok&gdrive_state=rc-frag-state',
      { brokerAvailable: true },
    );

    await waitFor(() =>
      expect(settingsRepository.exchangeCalls).toEqual([
        {
          mode: 'broker',
          handoff_token: 'rcb1.frag.tok',
          state: 'rc-frag-state',
        },
      ]),
    );
  });

  it('hides one-click broker UI when broker is disabled and falls back directly to BYOC', async () => {
    const { ui } = openApp('/settings/storage', { brokerAvailable: false });

    await ui.click(await screen.findByTestId(`${T.MAIN_SETTINGS_STORAGE_MODE_PREFIX}cloud`));
    expect(await screen.findByTestId(T.MAIN_SETTINGS_CLOUD_CLIENT_ID)).toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SETTINGS_CLOUD_BROKER_START_BTN)).not.toBeInTheDocument();
    expect(screen.queryByTestId(T.MAIN_SETTINGS_CLOUD_CUSTOM_TOGGLE)).not.toBeInTheDocument();
  });

  it('picks and imports a Google Drive ROM via Google Picker in broker drive.file mode', async () => {
    let capturedToken = '';
    GooglePickerHelper.setOpenerForTests(async (session) => {
      capturedToken = session.access_token;
      return {
        id: 'picker-file-99',
        name: 'Zelda TOTK.zip',
        mime_type: 'application/zip',
        is_folder: false,
        size_bytes: 2_500_000_000,
        modified_at: null,
      };
    });

    const { gameRepository, ui } = openApp('/library', {
      brokerAvailable: true,
      connected: true,
      oauthMode: 'broker',
      storageBackend: 'cloud',
    });
    const importSpy = vi.spyOn(gameRepository, 'importRomFromCloud');

    await ui.click(await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
    const dialog = within(await screen.findByTestId(T.MODAL_UPLOAD_DIALOG));
    await ui.click(dialog.getByTestId(T.MODAL_UPLOAD_SOURCE_CLOUD));

    const pickerBtn = await dialog.findByTestId(T.MODAL_UPLOAD_CLOUD_PICKER_BTN);
    await ui.click(pickerBtn);

    expect(await dialog.findByTestId(T.MODAL_UPLOAD_CLOUD_PICKER_SELECTED)).toHaveTextContent(
      'Zelda TOTK.zip',
    );
    expect(capturedToken).toBe('ya29.fake-picker-token');

    await ui.click(dialog.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN));
    await waitFor(() =>
      expect(importSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          file_id: 'picker-file-99',
          file_name: 'Zelda TOTK.zip',
          console_id: 'switch',
        }),
      ),
    );
  });
});
