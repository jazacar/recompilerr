import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { NetworkError } from '../../src/data/remote/NetworkError';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const ADMIN_USER: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Carlos Méndez',
  initials: 'CM',
  role: 'ADMIN',
  active: true,
};

const ZIP_A = new File(['a'], 'Wrong_Game [0100000000010000].zip');
const ZIP_B = new File(['b'], 'Right Game.ZIP');
const NSP = new File(['c'], 'Game [0100000000010000].nsp');

async function openUploadDialog(lang: LanguageCode = 'en') {
  // applyAccept is off because browsers let the user bypass the picker's file filter.
  const user = userEvent.setup({ applyAccept: false });
  const gameRepository = new FakeGameRepository();
  const container = {
    authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
    gameRepository,
    settingsRepository: new FakeSettingsRepository({
      cloudConnected: true,
      storageBackend: 'cloud',
    }),
    userRepository: new FakeUserRepository([ADMIN_USER]),
  };
  renderWithProviders({ container, initialEntries: ['/library'], lang });
  await user.click(await screen.findByTestId(RecompilerrTestTags.MAIN_LIBRARY_BTN_ADD_GAME));
  const dialog = within(await screen.findByTestId(RecompilerrTestTags.MODAL_UPLOAD_DIALOG));
  return {
    user,
    gameRepository,
    dialog,
    fileInput: dialog.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_FILE_INPUT),
    nameInput: dialog.getByRole('textbox'),
    startButton: dialog.getByRole('button', {
      name: lang === 'es' ? 'Iniciar subida' : 'Start upload',
    }),
  };
}

describe('UploadRomModal', () => {
  it('leaves the title empty when files change so the server detects it', async () => {
    const { user, gameRepository, fileInput, nameInput, startButton } = await openUploadDialog();

    await user.upload(fileInput, ZIP_A);
    expect(nameInput).toHaveValue('');
    await user.upload(fileInput, ZIP_B);
    expect(nameInput).toHaveValue('');
    await user.click(startButton);

    await waitFor(() => expect(gameRepository.uploadRequests).toHaveLength(1));
    expect(gameRepository.uploadRequests[0].file_name).toBe('Right Game.ZIP');
    expect(gameRepository.uploadRequests[0].game_name).toBeUndefined();
  });

  it('keeps a typed title when the file changes', async () => {
    const { user, gameRepository, fileInput, nameInput, startButton } = await openUploadDialog();

    await user.upload(fileInput, ZIP_A);
    await user.type(nameInput, 'My Title');
    await user.upload(fileInput, ZIP_B);
    expect(nameInput).toHaveValue('My Title');
    await user.click(startButton);

    await waitFor(() => expect(gameRepository.uploadRequests).toHaveLength(1));
    expect(gameRepository.uploadRequests[0].game_name).toBe('My Title');
  });

  it.each([
    { lang: 'en', message: /only \.zip files can be uploaded/i },
    { lang: 'es', message: /solo se pueden subir archivos \.zip/i },
  ] as const)('rejects a chosen file that is not a .zip in $lang', async ({ lang, message }) => {
    const { user, gameRepository, dialog, fileInput, startButton } = await openUploadDialog(lang);

    expect(fileInput).toHaveAttribute('accept', '.zip');
    await user.upload(fileInput, ZIP_A);
    await user.upload(fileInput, NSP);

    expect(dialog.getByRole('alert')).toHaveTextContent(message);
    expect(startButton).toBeDisabled();
    expect(gameRepository.uploadRequests).toHaveLength(0);

    await user.upload(fileInput, ZIP_B);
    expect(dialog.queryByRole('alert')).not.toBeInTheDocument();
    expect(startButton).toBeEnabled();
  });

  it('rejects a dropped file that is not a .zip', async () => {
    const { gameRepository, dialog, fileInput, startButton } = await openUploadDialog();

    fireEvent.drop(fileInput.closest('label')!, { dataTransfer: { files: [NSP] } });

    expect(dialog.getByRole('alert')).toHaveTextContent('.nsp');
    expect(startButton).toBeDisabled();
    expect(gameRepository.uploadRequests).toHaveLength(0);
  });

  it('does not send a title for a cloud import unless one is typed', async () => {
    const { user, gameRepository, dialog, nameInput } = await openUploadDialog();

    await user.click(dialog.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_SOURCE_CLOUD));
    await user.click(
      await dialog.findByTestId(`${RecompilerrTestTags.MODAL_UPLOAD_CLOUD_FILE_PREFIX}drive-file-1`),
    );
    expect(nameInput).toHaveValue('');
    await user.click(dialog.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_CLOUD_IMPORT_BTN));

    await waitFor(() => expect(gameRepository.importedCloudRequests).toHaveLength(1));
    expect(gameRepository.importedCloudRequests[0].game_name).toBeUndefined();
  });

  it('applies the same title and file type rules to cloud files', async () => {
    const { user, gameRepository, dialog, nameInput } = await openUploadDialog();
    const cloudFile = (id: string) =>
      dialog.findByTestId(`${RecompilerrTestTags.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${id}`);

    await user.click(dialog.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_SOURCE_CLOUD));
    const importButton = dialog.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_CLOUD_IMPORT_BTN);
    await user.click(await cloudFile('drive-file-1'));
    await user.type(nameInput, 'My Title');
    await user.click(await cloudFile('drive-file-3'));
    expect(dialog.getByRole('alert')).toHaveTextContent(/only \.zip files can be uploaded/i);
    expect(importButton).toBeDisabled();

    await user.click(await cloudFile('drive-file-2'));
    expect(dialog.queryByRole('alert')).not.toBeInTheDocument();
    expect(nameInput).toHaveValue('My Title');
    await user.click(importButton);

    await waitFor(() => expect(gameRepository.importedCloudRequests).toHaveLength(1));
    expect(gameRepository.importedCloudRequests[0].game_name).toBe('My Title');
  });

  const RAW = 'English text of the server';
  const noSpace = (code: 'disk_space_insufficient' | 'disk_space_reserved') =>
    new ApiError(507, RAW, code, undefined, { missing_bytes: 2 * 1024 ** 3 });

  it.each(['disk_space_insufficient', 'disk_space_reserved'] as const)(
    'resumes an upload that did not fit in the disk of the server (%s)',
    async (code) => {
      const { user, gameRepository, dialog, fileInput, startButton } = await openUploadDialog();
      gameRepository.completeError = noSpace(code);
      await user.upload(fileInput, ZIP_B);
      await user.click(startButton);
      expect(await dialog.findByRole('alert')).toHaveTextContent('2.00 GB missing');

      gameRepository.completeError = null;
      await user.click(dialog.getByRole('button', { name: 'Resume' }));
      await waitFor(() => expect(gameRepository.games).toHaveLength(1));
      expect(gameRepository.uploadRequests).toHaveLength(1);
    },
  );

  it.each([
    ['en', new ApiError(400, RAW, 'cloud_zip_password_missing'), /the ZIP password \(AES-256\) is missing/i],
    ['es', new ApiError(400, RAW, 'cloud_zip_password_missing'), /falta la contraseña ZIP/i],
    ['es', new ApiError(400, RAW, 'code_of_a_newer_server'), RAW],
    ['es', new NetworkError(new TypeError('Failed to fetch')), /no se ha podido conectar/i],
    ['en', noSpace('disk_space_reserved'), /disk space of the server now \(2\.00 GB missing\)/i],
    ['es', noSpace('disk_space_insufficient'), /faltan 2\.00 GB\)\. libera espacio/i],
  ] as const)('explains in %s why an import failed (%s)', async (lang, error, message) => {
    const { user, gameRepository, dialog } = await openUploadDialog(lang);
    gameRepository.importError = error;

    await user.click(dialog.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_SOURCE_CLOUD));
    await user.click(
      await dialog.findByTestId(`${RecompilerrTestTags.MODAL_UPLOAD_CLOUD_FILE_PREFIX}drive-file-1`),
    );
    await user.click(dialog.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_CLOUD_IMPORT_BTN));

    expect(await dialog.findByRole('alert')).toHaveTextContent(message);
  });
});
