import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { ConsoleDetection } from '../../src/data/model/ConsoleDetection';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { RecompilerrTestTags as T } from '../../src/util/RecompilerrTestTags';
import { Deferred } from '../fakes/Deferred';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';
import { sampleZip } from '../fakes/sampleZip';

const ADMIN: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin',
  initials: 'A',
  role: 'ADMIN',
  active: true,
};
const SWITCH2: Partial<ConsoleDetection> = { console_id: 'switch2', confidence: 'strong' };
const UNKNOWN: Partial<ConsoleDetection> = {};
const zipFile = (names = ['game.nsp'], name = 'dump.zip') => new File([sampleZip(names)], name);

async function openDialog(detection: Partial<ConsoleDetection>, detectError?: Error) {
  const user = userEvent.setup();
  const games = new FakeGameRepository();
  games.detection = detection;
  games.detectError = detectError ?? null;
  const container = {
    authRepository: new FakeAuthRepository({ initialUser: ADMIN }),
    gameRepository: games,
    settingsRepository: new FakeSettingsRepository({ cloudConnected: true, storageBackend: 'cloud' }),
    userRepository: new FakeUserRepository([ADMIN]),
  };
  renderWithProviders({ container, initialEntries: ['/library'], lang: 'en' });
  await user.click(await screen.findByTestId(T.MAIN_LIBRARY_BTN_ADD_GAME));
  const dialog = within(await screen.findByTestId(T.MODAL_UPLOAD_DIALOG));
  const select = dialog.getByTestId(T.MODAL_UPLOAD_CONSOLE_SELECT);
  await within(select).findByText(/Nintendo 64/);
  return {
    user,
    games,
    dialog,
    select,
    hint: dialog.getByTestId(T.MODAL_UPLOAD_CONSOLE_HINT),
    start: dialog.getByRole('button', { name: 'Start upload' }),
    pick: (file: File) => user.upload(dialog.getByTestId(T.MODAL_UPLOAD_FILE_INPUT), file),
    pickCloud: async () => {
      await user.click(dialog.getByTestId(T.MODAL_UPLOAD_SOURCE_CLOUD));
      await user.click(
        await dialog.findByTestId(`${T.MODAL_UPLOAD_CLOUD_FILE_PREFIX}drive-file-1`),
      );
    },
  };
}

describe('Console of a new game', () => {
  it('selects the console that the names in the file tell', async () => {
    const { user, games, select, hint, start, pick } = await openDialog(SWITCH2);
    expect(select).toHaveValue('switch');
    await pick(zipFile(['a.nsp', 'b.txt']));
    await waitFor(() => expect(select).toHaveValue('switch2'));
    expect(hint).toHaveTextContent('Detected from the file');
    expect(games.detectRequests).toEqual([
      { file_name: 'dump.zip', entry_names: ['a.nsp', 'b.txt'] },
    ]);
    await user.click(start);
    await waitFor(() => expect(games.uploadRequests).toHaveLength(1));
    expect(games.uploadRequests[0].console_id).toBe('switch2');
  });

  it('sends only the name of a file that cannot be read', async () => {
    const { games, select, pick } = await openDialog(SWITCH2);
    await pick(new File(['not a zip'], 'dump.zip'));
    await waitFor(() => expect(select).toHaveValue('switch2'));
    expect(games.detectRequests).toEqual([{ file_name: 'dump.zip', entry_names: undefined }]);
  });

  it('waits for the answer, and ignores the one of an earlier file', async () => {
    const { games, select, hint, start, pick } = await openDialog(SWITCH2);
    const gate = new Deferred<void>();
    games.detectGate = gate.promise;
    await pick(zipFile());
    await waitFor(() => expect(games.detectRequests).toHaveLength(1));
    expect(hint).toHaveTextContent('Looking for the console');
    expect(start).toBeDisabled();

    games.detectGate = null;
    games.detection = { console_id: 'switch', confidence: 'likely' };
    await pick(zipFile(['other.nsp']));
    await waitFor(() => expect(start).toBeEnabled());
    gate.resolve();
    await gate.promise;
    await waitFor(() => expect(hint).toHaveTextContent('Detected'));
    expect(select).toHaveValue('switch');
  });

  it('keeps what the user chose, and warns about a contradiction', async () => {
    const { user, games, dialog, select, start, pick } = await openDialog(SWITCH2);
    await user.selectOptions(select, 'switch');
    await pick(zipFile());
    const warning = await dialog.findByTestId(T.MODAL_UPLOAD_CONSOLE_WARNING);
    expect(warning).toHaveTextContent('looks like a Nintendo Switch 2 game');
    expect(select).toHaveValue('switch');
    await user.click(within(warning).getByRole('button', { name: 'Use Nintendo Switch 2' }));
    expect(select).toHaveValue('switch2');
    expect(dialog.queryByTestId(T.MODAL_UPLOAD_CONSOLE_WARNING)).not.toBeInTheDocument();

    await user.selectOptions(select, 'switch');
    await user.click(dialog.getByRole('button', { name: 'Keep my choice' }));
    expect(dialog.queryByTestId(T.MODAL_UPLOAD_CONSOLE_WARNING)).not.toBeInTheDocument();
    await user.click(start);
    await waitFor(() => expect(games.uploadRequests).toHaveLength(1));
    expect(games.uploadRequests[0].console_id).toBe('switch');
  });

  it('does not warn when the detection is only likely', async () => {
    const { user, dialog, select, start, pick } = await openDialog({
      console_id: 'switch',
      confidence: 'likely',
    });
    await user.selectOptions(select, 'switch2');
    await pick(zipFile());
    await waitFor(() => expect(start).toBeEnabled());
    expect(select).toHaveValue('switch2');
    expect(dialog.queryByTestId(T.MODAL_UPLOAD_CONSOLE_WARNING)).not.toBeInTheDocument();
  });

  it.each([
    ['unknown', UNKNOWN, null],
    ['not available yet', { console_id: 'n64', confidence: 'strong' }, /Nintendo 64 game.*not available yet/],
    ['not supported', { unsupported_format: '3ds' }, /\.3ds file/],
  ] as const)('asks for the console when it is %s', async (_case, detection, message) => {
    const { user, games, dialog, select, hint, start, pick } = await openDialog(detection);
    await pick(zipFile());
    await waitFor(() => expect(select).toHaveValue(''));
    if (message) {
      expect(dialog.getByTestId(T.MODAL_UPLOAD_CONSOLE_WARNING)).toHaveTextContent(message);
    } else {
      expect(hint).toHaveTextContent('Choose it to continue');
    }
    expect(start).toBeDisabled();
    await user.selectOptions(select, 'switch2');
    await user.click(start);
    await waitFor(() => expect(games.uploadRequests).toHaveLength(1));
    expect(games.uploadRequests[0].console_id).toBe('switch2');
  });

  it('refuses a file without a game before the upload', async () => {
    const { games, dialog, hint, start, pick } = await openDialog({ has_game: false });
    await pick(zipFile(['notes.txt']));
    expect(await dialog.findByRole('alert')).toHaveTextContent('has no game');
    expect(hint).toBeEmptyDOMElement();
    expect(start).toBeDisabled();
    // Some names were not sent, so there can be a game
    await pick(zipFile(['notes.txt', 'x'.repeat(1025)]));
    await waitFor(() => expect(games.detectRequests).toHaveLength(2));
    await waitFor(() => expect(dialog.queryByRole('alert')).not.toBeInTheDocument());
  });

  it.each([404, 405, 500])('works as before if the server answers %i', async (status) => {
    const { user, games, dialog, select, start, pick, pickCloud } = await openDialog(
      SWITCH2,
      new ApiError(status, 'No route'),
    );
    await pick(zipFile());
    await waitFor(() => expect(start).toBeEnabled());
    expect(select).toHaveValue('switch');
    await pickCloud();
    const importButton = dialog.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN);
    await waitFor(() => expect(importButton).toBeEnabled());
    await user.click(importButton);
    await waitFor(() => expect(games.importedCloudRequests).toHaveLength(1));
    expect(games.importedCloudRequests[0].console_id).toBe('switch');
  });

  it('lets the server look inside a file of the cloud, and asks if it finds nothing', async () => {
    const { user, games, dialog, select, pickCloud } = await openDialog(UNKNOWN);
    await pickCloud();
    await waitFor(() => expect(select).toHaveValue('auto'));
    const importButton = dialog.getByTestId(T.MODAL_UPLOAD_CLOUD_IMPORT_BTN);
    games.importError = new ApiError(409, 'English text', 'console_undetermined');
    await user.click(importButton);
    expect(await dialog.findByRole('alert')).toHaveTextContent('Choose it and try again');
    expect(select).toHaveValue('');
    expect(importButton).toBeDisabled();

    games.importError = null;
    await user.selectOptions(select, 'switch2');
    await user.click(importButton);
    await waitFor(() => expect(games.importedCloudRequests).toHaveLength(1));
    expect(games.importedCloudRequests[0].console_id).toBe('switch2');
  });

  it('says when a new game can have the wrong console', async () => {
    const { user, games, start, pick } = await openDialog(SWITCH2);
    games.consoleWarning = 'English text of the server';
    await pick(zipFile());
    await waitFor(() => expect(start).toBeEnabled());
    await user.click(start);
    expect(await screen.findByText(/looks like it is for another console/)).toBeInTheDocument();
  });
});
