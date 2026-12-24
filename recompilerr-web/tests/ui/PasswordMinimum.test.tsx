import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { User } from '../../src/data/model/User';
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

// The last one has 7 characters, but 14 UTF-16 units
const TOO_SHORT = ['a'.repeat(7), 'ñ'.repeat(7), '😀'.repeat(7)];
const LONG_ENOUGH = ['a'.repeat(8), 'ñ'.repeat(8), '😀'.repeat(8)];

function render(authRepository: FakeAuthRepository, path: string) {
  const container = {
    authRepository,
    gameRepository: new FakeGameRepository(),
    settingsRepository: new FakeSettingsRepository(),
    userRepository: new FakeUserRepository([ADMIN_USER]),
  };
  renderWithProviders({ container, initialEntries: [path] });
}

async function expectMinimum(input: HTMLElement) {
  const user = userEvent.setup();
  for (const [values, valid] of [
    [TOO_SHORT, false],
    [LONG_ENOUGH, true],
  ] as const) {
    for (const value of values) {
      await user.clear(input);
      await user.click(input);
      await user.paste(value);
      expect((input as HTMLInputElement).checkValidity(), value).toBe(valid);
    }
  }
}

describe('Password minimum', () => {
  it('requires 8 characters in the initial setup', async () => {
    render(new FakeAuthRepository({ needsSetup: true }), '/');
    await expectMinimum(await screen.findByTestId(RecompilerrTestTags.AUTH_SETUP_PASSWORD_INPUT));
    await expectMinimum(screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_CONFIRM_PASSWORD_INPUT));
  });

  it('requires 8 characters for new users', async () => {
    render(new FakeAuthRepository({ initialUser: ADMIN_USER }), '/settings/users');
    await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_SCREEN);
    await userEvent.click(await screen.findByRole('button', { name: /new user/i }));
    await expectMinimum(await screen.findByTestId(RecompilerrTestTags.MODAL_NEW_USER_PASSWORD));
  });

  it('requires 8 characters for the new password but accepts a shorter current one', async () => {
    const user = userEvent.setup();
    const authRepository = new FakeAuthRepository({ initialUser: ADMIN_USER });
    render(authRepository, '/settings/account');

    const next = await screen.findByLabelText('New password');
    await expectMinimum(next);
    const form = next.closest('form') as HTMLFormElement;
    await user.type(within(form).getByLabelText('Current password'), 'abc');
    await user.click(within(form).getByRole('button', { name: 'Update password' }));

    await waitFor(() => expect(authRepository.lastPasswordChange?.current_password).toBe('abc'));
  });

  it.each(['a'.repeat(6), '😀'])('logs in with the existing short password %s', async (password) => {
    const user = userEvent.setup();
    render(
      new FakeAuthRepository({
        needsSetup: false,
        credentials: { admin: { password, user: ADMIN_USER } },
      }),
      '/login',
    );

    await user.type(await screen.findByTestId(RecompilerrTestTags.AUTH_LOGIN_USERNAME_INPUT), 'admin');
    const input = screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_PASSWORD_INPUT);
    await user.click(input);
    await user.paste(password);
    expect(input).not.toHaveAttribute('minlength');
    await user.click(screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_BTN_SUBMIT));

    expect(await screen.findByTestId(RecompilerrTestTags.MAIN_LIBRARY_SCREEN)).toBeInTheDocument();
  });
});
