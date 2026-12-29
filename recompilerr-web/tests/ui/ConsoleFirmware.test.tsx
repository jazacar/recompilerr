import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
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
  display_name: 'Admin User',
  initials: 'AU',
  role: 'ADMIN',
  active: true,
};

const FIRMWARE = new File(['sample'], 'sample.zip', { type: 'application/zip' });

async function openConsoles(gameRepository: FakeGameRepository, lang: LanguageCode = 'en') {
  renderWithProviders({
    lang,
    initialEntries: ['/settings/consoles'],
    container: {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository(),
    },
  });
  return screen.findByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_FIRMWARE_PREFIX}switch`);
}

const choose = (field: HTMLElement, file = FIRMWARE) =>
  fireEvent.change(field.querySelector('input[type="file"]')!, { target: { files: [file] } });

const sized = (bytes: number) =>
  Object.defineProperty(new File(['sample'], 'sample.zip'), 'size', { value: bytes });

describe('Firmware of a console', () => {
  it('shows the progress of the upload, and then what was saved', async () => {
    const games = new FakeGameRepository();
    const gate = new Deferred<void>();
    games.firmwareGate = gate.promise;
    const field = await openConsoles(games);
    expect(within(field).getByText('Not uploaded')).toBeInTheDocument();
    expect(within(field).queryByRole('button', { name: 'Delete firmware' })).toBeNull();

    choose(field);
    const bar = await within(field).findByRole('progressbar');
    act(() => games.firmwareProgress(40));
    expect(bar).toHaveAttribute('aria-valuenow', '40');
    act(() => games.firmwareProgress(100));
    expect(within(field).getByText('Checking the archive…')).toBeInTheDocument();

    gate.resolve();
    expect(await within(field).findByText(/2 system files · 6 B/)).toBeInTheDocument();
    expect(within(field).queryByRole('progressbar')).toBeNull();
    expect(games.consoles.find((c) => c.id === 'switch2')?.firmware_status).toBe('missing');
  });

  it('explains why an archive was refused and keeps the earlier one', async () => {
    const games = new FakeGameRepository();
    const field = await openConsoles(games);
    choose(field);
    await within(field).findByText(/2 system files/);

    games.firmwareError = new ApiError(400, 'text of the server', 'firmware_invalid', undefined, {
      console: 'Nintendo Switch',
    });
    choose(field);
    expect(await screen.findByText(/has no system files of Nintendo Switch/)).toBeInTheDocument();
    expect(within(field).getByText(/2 system files/)).toBeInTheDocument();
    expect(within(field).queryByRole('progressbar')).toBeNull();
  });

  it.each<[LanguageCode, RegExp]>([
    ['en', /cannot exceed 4 GiB/],
    ['es', /no puede (superar|pasar de) (los )?4 GiB/],
  ])('refuses an archive over the limit without sending it: %s', async (lang, reason) => {
    const games = new FakeGameRepository();
    const field = await openConsoles(games, lang);
    choose(field, sized(4 * 1024 ** 3 + 1));
    expect(await screen.findByText(reason)).toBeInTheDocument();
    expect(within(field).queryByRole('progressbar')).toBeNull();
    expect(games.consoles[0].firmware_status).toBe('missing');

    choose(field, sized(4 * 1024 ** 3));
    await waitFor(() => expect(games.consoles[0].firmware_status).toBe('configured'));
  });

  it('deletes it only after a confirmation', async () => {
    const games = new FakeGameRepository();
    const field = await openConsoles(games);
    choose(field);
    fireEvent.click(await within(field).findByRole('button', { name: 'Delete firmware' }));
    expect(games.consoles[0].firmware_status).toBe('configured');

    fireEvent.click(within(field).getByTestId(RecompilerrTestTags.MODAL_CONFIRM_ACCEPT));
    await waitFor(() => expect(within(field).getByText('Not uploaded')).toBeInTheDocument());
    expect(games.consoles[0].firmware_status).toBe('missing');
  });

  it.each<[LanguageCode, string, RegExp]>([
    ['en', 'The keys do not open this firmware', /needs master_key_16, and .* master_key_15/],
    ['es', 'Las claves no abren este firmware', /necesita master_key_16 y .* master_key_15/],
  ])('warns until the keys open the firmware: %s', async (lang, title, detail) => {
    const games = new FakeGameRepository();
    const field = await openConsoles(games, lang);
    games.firmwareKeys = {
      status: 'mismatch',
      needed_key: 'master_key_16',
      newest_key: 'master_key_15',
    };
    choose(field);
    const warning = await within(field).findByRole('alert');
    expect(warning).toHaveTextContent(title);
    expect(warning).toHaveTextContent(detail);
    // Only the console with the problem
    expect(screen.getAllByTestId(RecompilerrTestTags.MAIN_SETTINGS_FIRMWARE_KEYS_WARNING)).toEqual([
      warning,
    ]);

    games.firmwareKeys = { status: 'match', needed_key: null, newest_key: null };
    choose(field.parentElement!, new File(['sample'], 'prod.keys'));
    await waitFor(() => expect(within(field).queryByRole('alert')).toBeNull());
  });

  it('names only the missing key when the newest one does not explain it', async () => {
    const games = new FakeGameRepository();
    const field = await openConsoles(games);
    games.firmwareKeys = { status: 'mismatch', needed_key: 'master_key_03', newest_key: null };
    choose(field);
    const warning = await within(field).findByRole('alert');
    expect(warning).toHaveTextContent('needs master_key_03, which is not in your keys');
    expect(warning).not.toHaveTextContent('newest');
  });

  it.each([
    ['an unknown result', { status: 'unknown', needed_key: null, newest_key: null }],
    ['an older server', undefined],
  ])('says nothing with %s', async (_what, firmwareKeys) => {
    const games = new FakeGameRepository();
    const field = await openConsoles(games);
    games.firmwareKeys = firmwareKeys;
    choose(field);
    await within(field).findByText(/2 system files/);
    expect(within(field).queryByRole('alert')).toBeNull();
  });

  it('is in Spanish too', async () => {
    const field = await openConsoles(new FakeGameRepository(), 'es');
    expect(within(field).getByRole('button', { name: 'Subir firmware' })).toBeInTheDocument();
  });

  it('is not offered for a console without support or with an older server', async () => {
    const games = new FakeGameRepository();
    delete games.consoles[1].firmware_status;
    await openConsoles(games);
    for (const id of ['switch2', 'n64']) {
      const testId = `${RecompilerrTestTags.MAIN_SETTINGS_FIRMWARE_PREFIX}${id}`;
      expect(screen.queryByTestId(testId)).toBeNull();
    }
  });
});
