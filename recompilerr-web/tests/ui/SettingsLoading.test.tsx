import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { AppSettings } from '../../src/data/model/AppSettings';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { HttpError } from '../../src/data/remote/HttpError';
import { NetworkError } from '../../src/data/remote/NetworkError';
import { RecompilerrTestTags as T } from '../../src/util/RecompilerrTestTags';
import { Deferred } from '../fakes/Deferred';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { SlowSettingsRepository } from '../fakes/SlowSettingsRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const user = (id: string, role: User['role']): User => ({
  id,
  username: id,
  display_name: `Name ${id}`,
  initials: 'XX',
  role,
  active: true,
});
const ADMIN = user('admin', 'ADMIN');

function open(path: string, cloud = false, lang?: LanguageCode) {
  const settings = new SlowSettingsRepository({
    cloudConnected: cloud,
    storageBackend: cloud ? 'cloud' : 'local',
  });
  const users = new FakeUserRepository([ADMIN, user('ana', 'USER'), user('luis', 'USER')]);
  const view = renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
      gameRepository: new FakeGameRepository(),
      settingsRepository: settings,
      userRepository: users,
    },
    initialEntries: [path],
    lang,
  });
  return { settings, users, view, ui: userEvent.setup() };
}

const MODELS = { models: ['opencode/new-model'], current_model: 'x', source: 'cli' };

describe('Settings while OpenCode is slow', () => {
  it('opens every tab without waiting for it, with placeholders only in its card', async () => {
    const { settings, ui } = open('/settings/perf');
    expect(await screen.findByTestId(T.MAIN_SETTINGS_CPU_SLIDER)).toBeInTheDocument();
    await ui.click(screen.getByTestId(`${T.MAIN_SETTINGS_TAB_PREFIX}ai`));

    const models = screen.getByTestId(T.MAIN_SETTINGS_AI_MODEL_SKELETON);
    const usage = screen.getByTestId(T.MAIN_SETTINGS_AI_USAGE_SKELETON);
    expect(within(models).getByRole('status')).toHaveTextContent('Loading available models');
    expect(within(usage).getByRole('status')).toHaveTextContent('Loading OpenCode usage');

    await act(async () => settings.models[0].resolve(MODELS));
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_MODEL_SELECT)).toHaveTextContent('new-model');
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_USAGE_SKELETON)).toBeInTheDocument();
    await act(async () => settings.usages[0].resolve(await settings.usage(61)));
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_QUOTA_5H)).toHaveTextContent('61%');
  });

  it('says in its card that a call failed, and the rest keeps working', async () => {
    const { settings, ui } = open('/settings/ai');
    await screen.findByTestId(T.MAIN_SETTINGS_AI_MODEL_SKELETON);
    await act(async () => {
      settings.models[0].reject(new Error('no cli'));
      settings.usages[0].reject(new Error('no quota'));
    });
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_MODEL_ERROR)).toBeInTheDocument();
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_USAGE_ERROR)).toBeInTheDocument();
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_MODEL_SELECT)).toHaveValue('opencode/big-pickle');
    expect(screen.queryByText('no quota')).not.toBeInTheDocument();

    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_AI_USAGE_REFRESH_BTN));
    expect(screen.queryByTestId(T.MAIN_SETTINGS_AI_USAGE_ERROR)).not.toBeInTheDocument();
    await act(async () => settings.usages[1].resolve(await settings.usage(52)));
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_QUOTA_5H)).toHaveTextContent('52%');
  });

  it.each([
    ['en', /could not connect to the server/i],
    ['es', /no se ha podido conectar con el servidor/i],
  ] as const)('says why a refresh of a card failed in %s', async (lang, message) => {
    const { settings, ui } = open('/settings/ai', false, lang);
    await waitFor(() => expect(settings.usages).toHaveLength(1));
    await act(async () => settings.usages[0].resolve(await settings.usage(52)));
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_AI_USAGE_REFRESH_BTN));
    await act(async () => settings.usages[1].reject(new NetworkError('offline')));
    expect(await screen.findByText(message)).toBeInTheDocument();
  });

  it('ignores the answers for the previous token, and keeps the text being typed', async () => {
    const { settings, ui } = open('/settings/ai');
    const input = await screen.findByTestId(T.MAIN_SETTINGS_AI_TOKEN_INPUT);
    const save = screen.getByTestId(T.MAIN_SETTINGS_AI_TOKEN_SAVE);
    await ui.type(input, 'synthetic-1');
    act(() => {
      save.click();
      save.click();
    });
    await waitFor(() => expect(settings.updates).toHaveLength(1));
    expect(save).toBeDisabled();
    expect(save).toHaveAttribute('aria-busy', 'true');
    expect(save).toHaveAccessibleName('Save token');
    await ui.type(input, '-more');

    await act(async () => settings.updates[0].answer.resolve());
    // Free again as soon as it is saved, although OpenCode has not answered
    await waitFor(() => expect(save).toBeEnabled());
    expect(settings.updates).toHaveLength(1);
    expect(input).toHaveValue('synthetic-1-more');
    expect(settings.usages).toHaveLength(2);

    await act(async () => settings.usages[1].resolve(await settings.usage(80)));
    await act(async () => settings.models[1].resolve(MODELS));
    await act(async () => {
      settings.usages[0].resolve(await settings.usage(10));
      settings.models[0].resolve({ ...MODELS, models: ['opencode/old-model'] });
    });
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_QUOTA_5H)).toHaveTextContent('80%');
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_MODEL_SELECT)).not.toHaveTextContent('old-model');
  });

  it('keeps the token in the field when it could not be saved', async () => {
    const { settings, ui } = open('/settings/ai');
    const input = await screen.findByTestId(T.MAIN_SETTINGS_AI_TOKEN_INPUT);
    await ui.type(input, 'synthetic-1');
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_AI_TOKEN_SAVE));
    await waitFor(() => expect(settings.updates).toHaveLength(1));
    await act(async () => settings.updates[0].answer.reject(new ApiError(400, 'Not saved')));
    expect(await screen.findByText('Not saved')).toBeInTheDocument();
    expect(input).toHaveValue('synthetic-1');
    expect(screen.getByTestId(T.MAIN_SETTINGS_AI_TOKEN_SAVE)).toBeEnabled();
    expect(settings.usages).toHaveLength(1);
  });

  it('says nothing about a token saved after leaving Settings, if OpenCode then fails', async () => {
    const { settings, ui } = open('/settings/ai');
    await ui.type(await screen.findByTestId(T.MAIN_SETTINGS_AI_TOKEN_INPUT), 'synthetic-1');
    await ui.click(screen.getByTestId(T.MAIN_SETTINGS_AI_TOKEN_SAVE));
    await waitFor(() => expect(settings.updates).toHaveLength(1));
    await ui.click(screen.getByTestId(T.MAIN_SHELL_NAV_LIBRARY));
    await screen.findByTestId(T.MAIN_LIBRARY_SCREEN);
    await act(async () => settings.updates[0].answer.resolve());
    await waitFor(() => expect(settings.usages).toHaveLength(2));
    await act(async () => settings.usages[1].reject(new Error('late usage')));
    expect(screen.queryByText(/late/)).not.toBeInTheDocument();
  });

  it('says nothing about an answer that arrives after leaving Settings', async () => {
    const { settings, ui } = open('/settings/ai');
    await screen.findByTestId(T.MAIN_SETTINGS_AI_USAGE_SKELETON);
    await ui.click(screen.getByTestId(T.MAIN_SHELL_NAV_LIBRARY));
    await screen.findByTestId(T.MAIN_LIBRARY_SCREEN);
    await act(async () => {
      settings.usages[0].reject(new Error('late usage'));
      settings.models[0].reject(new Error('late models'));
    });
    expect(screen.queryByText(/late/)).not.toBeInTheDocument();
  });
});

describe('Settings load', () => {
  it('shows the skeleton, and a way to try again if it fails', async () => {
    const { settings, ui } = open('/settings/account');
    await screen.findByTestId(T.MAIN_SETTINGS_SCREEN);
    await waitFor(() => expect(settings.usages).toHaveLength(1));
    const answers: Deferred<AppSettings>[] = [];
    settings.getSettings = () => {
      const answer = new Deferred<AppSettings>();
      answers.push(answer);
      return answer.promise;
    };
    const saved = settings.settings;

    // A new visit, now with a server that does not answer
    await ui.click(screen.getByTestId(T.MAIN_SHELL_NAV_LIBRARY));
    await ui.click(screen.getByTestId(T.MAIN_SHELL_NAV_USERS));
    const skeleton = await screen.findByTestId(T.MAIN_SETTINGS_SKELETON);
    expect(within(skeleton).getByRole('status')).toHaveTextContent('Loading settings');
    await act(async () => answers[0].reject(new HttpError(502)));
    const error = await screen.findByTestId(T.MAIN_SETTINGS_LOAD_ERROR);
    expect(error).toHaveTextContent('The server is not responding');
    await ui.click(within(error).getByRole('button', { name: 'Retry' }));
    await act(async () => answers[1].resolve(saved));
    expect(await screen.findByTestId(T.MAIN_SETTINGS_USERS_LIST)).toBeInTheDocument();
  });
});

describe('Pending changes in Settings', () => {
  it('shows a changed value at once, and goes back if it is not saved', async () => {
    const { settings } = open('/settings/storage');
    const select = await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_RETENTION);
    fireEvent.change(select, { target: { value: 'last3' } });
    expect(select).toHaveValue('last3');
    await waitFor(() => expect(settings.updates).toHaveLength(1));
    await act(async () => settings.updates[0].answer.reject(new ApiError(400, 'Not saved')));
    await waitFor(() => expect(select).toHaveValue('last2'));
    expect(await screen.findByText('Not saved')).toBeInTheDocument();
  });

  it('saves the first and the last value of a slider, one at a time', async () => {
    const { settings } = open('/settings/perf');
    const slider = await screen.findByTestId(T.MAIN_SETTINGS_CPU_SLIDER);
    for (const value of ['5', '6', '7']) fireEvent.change(slider, { target: { value } });
    // Another setting does not wait for the slider to be free
    fireEvent.change(screen.getByTestId(T.MAIN_SETTINGS_CHECK_FREQUENCY), {
      target: { value: 'daily' },
    });
    expect(slider).toHaveValue('7');
    const answer = async (index: number) => {
      await waitFor(() => expect(settings.updates).toHaveLength(index + 1));
      await act(async () => settings.updates[index].answer.resolve());
    };
    await answer(0);
    expect(slider).toHaveValue('7');
    await answer(1);
    await answer(2);
    await waitFor(() => expect(settings.settings.cpu_assigned).toBe(7));
    expect(settings.updates.map((update) => update.request)).toEqual([
      { cpu_assigned: 5 },
      { check_frequency: 'daily' },
      { cpu_assigned: 7 },
    ]);
    expect(slider).toHaveValue('7');
    expect(screen.getByTestId(T.MAIN_SETTINGS_CHECK_FREQUENCY)).toHaveValue('daily');
  });

  it('blocks only the user that is being changed', async () => {
    const { users } = open('/settings/users');
    const answer = new Deferred<User>();
    const calls: string[] = [];
    users.updateUser = (id) => {
      calls.push(id);
      return answer.promise;
    };
    const role = await screen.findByTestId(`${T.MAIN_SETTINGS_USER_ROLE_PREFIX}ana`);
    const active = screen.getByTestId(`${T.MAIN_SETTINGS_USER_ACTIVE_PREFIX}ana`);
    act(() => {
      role.click();
      role.click();
      active.click();
    });
    expect(calls).toEqual(['ana']);
    expect(role).toHaveAttribute('aria-busy', 'true');
    expect(active).toBeDisabled();
    expect(active).not.toHaveAttribute('aria-busy');
    expect(screen.getByTestId(`${T.MAIN_SETTINGS_USER_ROLE_PREFIX}luis`)).toBeEnabled();
    await act(async () => answer.resolve(user('ana', 'ADMIN')));
    expect(role).toBeEnabled();
    expect(role).toHaveTextContent('Set User');
  });

  it('disconnects the cloud once and keeps a folder that is being edited', async () => {
    const { settings, ui } = open('/settings/storage', true);
    const save = await screen.findByTestId(T.MAIN_SETTINGS_CLOUD_FOLDERS_SAVE);
    const roms = screen.getByTestId(`${T.MAIN_SETTINGS_CLOUD_FOLDER_PREFIX}roms`);
    const builds = screen.getByTestId(`${T.MAIN_SETTINGS_CLOUD_FOLDER_PREFIX}builds`);
    await ui.clear(roms);
    await ui.type(roms, 'New/roms');
    await ui.click(save);
    expect(save).toHaveAttribute('aria-busy', 'true');
    await ui.type(builds, '-typing');
    await act(async () => settings.updates[0].answer.resolve());
    await waitFor(() => expect(save).toBeEnabled());
    expect(roms).toHaveValue('New/roms');
    expect(builds).toHaveValue('Recompilerr/builds-typing');

    const disconnect = screen.getByTestId(T.MAIN_SETTINGS_CLOUD_DISCONNECT_BTN);
    act(() => {
      disconnect.click();
      disconnect.click();
    });
    await waitFor(() => expect(settings.disconnects).toHaveLength(1));
    expect(disconnect).toHaveAttribute('aria-busy', 'true');
    await act(async () => settings.disconnects[0].resolve());
    await waitFor(() => expect(disconnect).not.toBeInTheDocument());
    expect(settings.disconnects).toHaveLength(1);
  });
});

describe('Cloud file picker', () => {
  it('shows skeleton rows, and ignores the files of an older search', async () => {
    const { settings, ui } = open('/library', true);
    await ui.click(await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_SOURCE_CLOUD));
    expect(
      within(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_SKELETON)).getByRole('status'),
    ).toHaveTextContent('Loading cloud files');
    expect(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_SEARCH_BTN)).toHaveAttribute(
      'aria-busy',
      'true',
    );

    await ui.type(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_SEARCH_INPUT), 'new{Enter}');
    await waitFor(() => expect(settings.files).toHaveLength(2));
    const [folder, file] = settings.cloudFiles;
    await act(async () => settings.files[1].resolve([file]));
    await act(async () => settings.files[0].resolve([folder]));
    const row = (id: string) => screen.queryByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${id}`);
    expect(row(file.id)).toBeInTheDocument();
    expect(row(folder.id)).not.toBeInTheDocument();
    expect(screen.queryByTestId(T.MODAL_UPLOAD_CLOUD_SKELETON)).not.toBeInTheDocument();
    expect(screen.getByTestId(T.MODAL_UPLOAD_CLOUD_SEARCH_BTN)).toBeEnabled();
  });

  it.each([
    ['en', /cloud provider is not connected/i],
    ['es', /proveedor de nube no está conectado/i],
  ] as const)('says why the files cannot be listed in %s', async (lang, message) => {
    const { settings, ui } = open('/library', true, lang);
    await ui.click(await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
    await ui.click(screen.getByTestId(T.MODAL_UPLOAD_SOURCE_CLOUD));
    await act(async () =>
      settings.files[0].reject(new ApiError(400, 'raw', 'cloud_not_connected')),
    );
    expect(await screen.findByText(message)).toBeInTheDocument();
  });
});
