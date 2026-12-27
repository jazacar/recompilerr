import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import { NetworkError } from '../../src/data/remote/NetworkError';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { Deferred } from '../fakes/Deferred';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const ADMIN_USER: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin',
  initials: 'A',
  role: 'ADMIN',
  active: true,
};

const TEXTS = {
  en: { start: 'Start upload', cancel: 'Cancel', canceled: 'Upload canceled' },
  es: { start: 'Iniciar subida', cancel: 'Cancelar', canceled: 'Subida cancelada' },
};

const databaseBusy = () => new ApiError(503, 'raw', 'database_busy');

/** An upload with all its data sent, whose completion failed. */
async function openFailedUpload(lang: LanguageCode = 'en') {
  const user = userEvent.setup();
  const gameRepository = new FakeGameRepository();
  gameRepository.completeError = databaseBusy();
  const container = {
    authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
    gameRepository,
    settingsRepository: new FakeSettingsRepository(),
    userRepository: new FakeUserRepository([ADMIN_USER]),
  };
  renderWithProviders({ container, initialEntries: ['/library'], lang });
  await user.click(await screen.findByTestId(RecompilerrTestTags.MAIN_LIBRARY_BTN_ADD_GAME));
  const texts = TEXTS[lang];
  const dialog = () => within(screen.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_DIALOG));
  await user.upload(
    dialog().getByTestId(RecompilerrTestTags.MODAL_UPLOAD_FILE_INPUT),
    new File(['a'], 'Game.zip'),
  );
  await user.click(dialog().getByRole('button', { name: texts.start }));
  await dialog().findByRole('alert');
  const cancelButton = () => dialog().getByRole('button', { name: texts.cancel });
  return { user, gameRepository, dialog, texts, cancelButton };
}

describe('Cancel of an upload', () => {
  it.each([
    ['en', databaseBusy(), /could not be canceled\. the server is busy/i],
    ['es', databaseBusy(), /no se ha podido cancelar la subida\. el servidor está ocupado/i],
    ['en', new NetworkError(new TypeError('Failed to fetch')), /could not be canceled/i],
  ] as const)('keeps the upload in %s if the server fails (%s)', async (lang, error, message) => {
    const { user, gameRepository, dialog, texts, cancelButton } = await openFailedUpload(lang);
    gameRepository.cancelError = error;

    await user.click(cancelButton());
    await waitFor(() => expect(dialog().getByRole('alert')).toHaveTextContent(message));
    expect(screen.queryByText(texts.canceled)).not.toBeInTheDocument();

    // It can be tried again
    gameRepository.cancelError = null;
    await user.click(cancelButton());
    expect(await screen.findByText(texts.canceled)).toBeInTheDocument();
    expect(gameRepository.canceledUploads).toHaveLength(2);
    expect(new Set(gameRepository.canceledUploads).size).toBe(1);
  });

  it('can resume the upload after a failed cancellation', async () => {
    const { user, gameRepository, dialog, cancelButton } = await openFailedUpload();
    gameRepository.cancelError = databaseBusy();
    await user.click(cancelButton());
    await waitFor(() => expect(dialog().getByRole('alert')).toHaveTextContent(/canceled/i));

    gameRepository.completeError = null;
    await user.click(dialog().getByRole('button', { name: 'Resume' }));
    expect(await screen.findByText('Upload completed: Game.zip')).toBeInTheDocument();
    expect(gameRepository.games).toHaveLength(1);
  });

  it('says that the upload was completed instead of canceled', async () => {
    const { user, gameRepository, texts, cancelButton } = await openFailedUpload();
    gameRepository.cancelError = new ApiError(409, 'raw', 'upload_already_completed');

    await user.click(cancelButton());
    expect(
      await screen.findByText('This upload has already been completed.'),
    ).toBeInTheDocument();
    expect(screen.queryByText(texts.canceled)).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Resume' })).not.toBeInTheDocument();
  });

  it('counts an upload that the server no longer has as canceled', async () => {
    const { user, gameRepository, texts, cancelButton } = await openFailedUpload();
    gameRepository.cancelError = new ApiError(404, 'raw', 'upload_not_found');

    await user.click(cancelButton());
    expect(await screen.findByText(texts.canceled)).toBeInTheDocument();
  });

  it('waits for the server before it says that the upload was canceled', async () => {
    const { user, gameRepository, dialog, texts, cancelButton } = await openFailedUpload();
    const answer = new Deferred<void>();
    gameRepository.cancelGate = answer.promise;

    await user.click(cancelButton());
    expect(cancelButton()).toBeDisabled();
    expect(dialog().getByRole('button', { name: 'Resume' })).toBeDisabled();
    expect(screen.queryByText(texts.canceled)).not.toBeInTheDocument();

    answer.resolve();
    expect(await screen.findByText(texts.canceled)).toBeInTheDocument();
    expect(gameRepository.canceledUploads).toHaveLength(1);
  });
});
