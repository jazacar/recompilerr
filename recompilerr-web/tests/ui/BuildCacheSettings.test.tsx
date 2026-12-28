import { act, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { BuildCacheMode } from '../../src/data/model/BuildCacheMode';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { StorageBackendMode } from '../../src/data/model/StorageBackendMode';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { RecompilerrTestTags as T } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { SlowSettingsRepository } from '../fakes/SlowSettingsRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const GIB = 1024 ** 3;
const ADMIN: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin',
  initials: 'AD',
  role: 'ADMIN',
  active: true,
};

async function openStorage({
  mode = 'automatic',
  bytes = 12.5 * GIB,
  lang = 'en',
  storageBackend = 'local',
}: {
  mode?: BuildCacheMode;
  bytes?: number | null;
  lang?: LanguageCode;
  storageBackend?: StorageBackendMode;
} = {}) {
  const settings = new SlowSettingsRepository({
    storageBackend,
    cloudConnected: storageBackend === 'cloud',
  });
  settings.settings.build_cache_mode = mode;
  settings.serverStatus.storage.build_cache_bytes = bytes;
  const gameRepository = new FakeGameRepository();
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
      gameRepository,
      settingsRepository: settings,
      userRepository: new FakeUserRepository([ADMIN]),
    },
    initialEntries: ['/settings/storage'],
    lang,
  });
  await screen.findByTestId(T.MAIN_SETTINGS_BUILD_CACHE_CARD);
  const option = (id: BuildCacheMode) =>
    screen.getByTestId(`${T.MAIN_SETTINGS_BUILD_CACHE_MODE_PREFIX}${id}`);
  // Settings has other confirmations too
  const dialogElement = () =>
    within(screen.getByTestId(T.MAIN_SETTINGS_BUILD_CACHE_CARD)).getByTestId(T.MODAL_CONFIRM_DIALOG);
  const dialog = () => within(dialogElement());
  const isDialogOpen = () => dialogElement().hasAttribute('open');
  return { settings, gameRepository, option, dialog, isDialogOpen, ui: userEvent.setup() };
}

describe('Settings → Storage → Build caches', () => {
  it.each(['local', 'cloud'] as const)('shows the mode and the space used (%s)', async (backend) => {
    const { option } = await openStorage({ storageBackend: backend });
    expect(option('automatic')).toBeChecked();
    expect(option('minimal')).not.toBeChecked();
    expect(screen.getByTestId(T.MAIN_SETTINGS_BUILD_CACHE_SIZE)).toHaveTextContent('12.50 GB');
  });

  it('says that the size is being calculated until the server sends it', async () => {
    const { settings, gameRepository } = await openStorage({ bytes: null });
    const size = screen.getByTestId(T.MAIN_SETTINGS_BUILD_CACHE_SIZE);
    expect(size).toHaveTextContent('Calculating…');

    const { serverStatus } = settings;
    const storage = { ...serverStatus.storage, build_cache_bytes: 0 };
    act(() => gameRepository.emitEvent({ type: 'server_status', payload: { ...serverStatus, storage } }));
    expect(size).toHaveTextContent('0 B');
  });

  it.each([
    ['en', 12.5 * GIB, 'Up to 12.50 GB of build caches will be deleted now.', 'takes longer'],
    ['es', 12.5 * GIB, 'Se borrarán ahora hasta 12.50 GB de cachés', 'tardará más'],
    ['en', 0, 'There are no build caches to delete now.', 'takes longer'],
    ['en', null, 'Their size is still being calculated.', 'takes longer'],
  ] as const)('confirms the minimal mode in %s with %s bytes', async (lang, bytes, now, next) => {
    const { settings, option, dialog, isDialogOpen, ui } = await openStorage({ lang, bytes });
    await ui.click(option('minimal'));
    expect(isDialogOpen()).toBe(true);
    expect(dialog().getByText(new RegExp(now))).toHaveTextContent(next);
    expect(settings.updates).toHaveLength(0);

    await ui.click(dialog().getByTestId(T.MODAL_CONFIRM_ACCEPT));
    expect(settings.updates[0].request).toEqual({ build_cache_mode: 'minimal' });
    expect(isDialogOpen()).toBe(true);
    await act(async () => settings.updates[0].answer.resolve());
    await waitFor(() => expect(option('minimal')).toBeChecked());
    expect(isDialogOpen()).toBe(false);
  });

  it('changes nothing if the minimal mode is not confirmed', async () => {
    const { settings, option, dialog, isDialogOpen, ui } = await openStorage();
    await ui.click(option('minimal'));
    await ui.click(dialog().getByTestId(T.MODAL_CONFIRM_CANCEL));
    expect(isDialogOpen()).toBe(false);
    expect(settings.updates).toHaveLength(0);
    expect(option('automatic')).toBeChecked();
  });

  it('keeps the dialog open to try again if the server does not save it', async () => {
    const { settings, option, dialog, isDialogOpen, ui } = await openStorage();
    await ui.click(option('minimal'));
    await ui.click(dialog().getByTestId(T.MODAL_CONFIRM_ACCEPT));
    await act(async () => settings.updates[0].answer.reject(new ApiError(503, 'raw', 'database_busy')));
    expect(await screen.findByText(/the server is busy/i)).toBeInTheDocument();
    expect(isDialogOpen()).toBe(true);
    expect(option('automatic')).toBeChecked();
    expect(dialog().getByTestId(T.MODAL_CONFIRM_ACCEPT)).toBeEnabled();
  });

  it('goes back to automatic without a confirmation', async () => {
    const { settings, option, isDialogOpen, ui } = await openStorage({ mode: 'minimal' });
    await ui.click(option('automatic'));
    expect(isDialogOpen()).toBe(false);
    expect(settings.updates[0].request).toEqual({ build_cache_mode: 'automatic' });
    await act(async () => settings.updates[0].answer.resolve());
    await waitFor(() => expect(option('automatic')).toBeChecked());
  });

  it('works with the keyboard', async () => {
    const { settings, option, dialog, isDialogOpen, ui } = await openStorage();
    act(() => option('automatic').focus());
    await ui.keyboard('{ArrowDown}');
    expect(option('minimal')).toHaveFocus();
    expect(isDialogOpen()).toBe(false);
    await ui.keyboard('{Enter}');
    expect(isDialogOpen()).toBe(true);
    act(() => dialog().getByTestId(T.MODAL_CONFIRM_ACCEPT).focus());
    await ui.keyboard('{Enter}');
    expect(settings.updates).toHaveLength(1);
  });

  it('is hidden if the server is older', async () => {
    const settings = new SlowSettingsRepository();
    delete settings.settings.build_cache_mode;
    renderWithProviders({
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
        gameRepository: new FakeGameRepository(),
        settingsRepository: settings,
        userRepository: new FakeUserRepository([ADMIN]),
      },
      initialEntries: ['/settings/storage'],
    });
    await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_LOCAL_PANEL);
    expect(screen.queryByTestId(T.MAIN_SETTINGS_BUILD_CACHE_CARD)).not.toBeInTheDocument();
  });
});
