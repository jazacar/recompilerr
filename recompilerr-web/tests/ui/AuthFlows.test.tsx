import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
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
  display_name: 'Carlos Méndez',
  initials: 'CM',
  role: 'ADMIN',
  active: true,
};

describe('AuthFlows (Setup & Login)', () => {
  it('completes initial setup wizard with validation and navigates to library', async () => {
    const user = userEvent.setup();
    const authRepository = new FakeAuthRepository({ needsSetup: true });
    const container = {
      authRepository,
      gameRepository: new FakeGameRepository(),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository(),
    };

    renderWithProviders({ container, initialEntries: ['/'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.AUTH_SETUP_SCREEN),
    ).toBeInTheDocument();

    await user.type(screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_USERNAME_INPUT), 'admin');
    await user.type(
      screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_DISPLAY_NAME_INPUT),
      'Server Admin',
    );
    await user.type(
      screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_PASSWORD_INPUT),
      'StrongPass123!',
    );
    await user.type(
      screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_CONFIRM_PASSWORD_INPUT),
      'Mismatch123!',
    );
    await user.click(screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_BTN_NEXT));

    expect(
      screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_CONFIRM_PASSWORD_INPUT),
    ).toHaveAttribute('aria-invalid', 'true');

    await user.clear(screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_CONFIRM_PASSWORD_INPUT));
    await user.type(
      screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_CONFIRM_PASSWORD_INPUT),
      'StrongPass123!',
    );
    await user.click(screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_BTN_NEXT));

    expect(
      await screen.findByTestId(RecompilerrTestTags.AUTH_SETUP_OPENCODE_INPUT),
    ).toBeInTheDocument();

    await user.type(
      screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_OPENCODE_INPUT),
      'oc_live_token123',
    );
    await user.click(screen.getByTestId(RecompilerrTestTags.AUTH_SETUP_BTN_FINISH));

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_LIBRARY_SCREEN),
    ).toBeInTheDocument();
  });

  it('validates login fields, displays error on invalid credentials, and navigates on valid login', async () => {
    const user = userEvent.setup();
    const authRepository = new FakeAuthRepository({
      needsSetup: false,
      credentials: {
        admin: { password: 'SecretPassword1', user: ADMIN_USER },
      },
    });
    const container = {
      authRepository,
      gameRepository: new FakeGameRepository(),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/login'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.AUTH_LOGIN_SCREEN),
    ).toBeInTheDocument();

    // Ensure prototype-only quick-login and setup buttons are NOT rendered
    expect(screen.queryByText(/Setup Wizard/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/Registered accounts/i)).not.toBeInTheDocument();

    // Submit empty form -> flags username invalid
    await user.click(screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_BTN_SUBMIT));
    expect(
      screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_USERNAME_INPUT),
    ).toHaveAttribute('aria-invalid', 'true');

    // Submit bad credentials -> inline error banner
    await user.type(screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_USERNAME_INPUT), 'admin');
    await user.type(
      screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_PASSWORD_INPUT),
      'wrongpass',
    );
    await user.click(screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_BTN_SUBMIT));

    expect(
      await screen.findByTestId(RecompilerrTestTags.AUTH_LOGIN_ERROR_BANNER),
    ).toBeInTheDocument();

    // Submit valid credentials -> navigates to library
    await user.clear(screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_PASSWORD_INPUT));
    await user.type(
      screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_PASSWORD_INPUT),
      'SecretPassword1',
    );
    await user.click(screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_BTN_SUBMIT));

    await waitFor(() => {
      expect(screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_SCREEN)).toBeInTheDocument();
    });
  });

  it.each([
    ['en', 5, 'Too many failed attempts. Try again in 5 seconds.'],
    ['en', 61, 'Too many failed attempts. Try again in 2 minutes.'],
    ['en', undefined, 'Too many failed attempts. Try again later.'],
    ['es', 1, 'Demasiados intentos fallidos. Vuelve a intentarlo en 1 segundo.'],
    ['es', 900, 'Demasiados intentos fallidos. Vuelve a intentarlo en 15 minutos.'],
    ['es', undefined, 'Demasiados intentos fallidos. Vuelve a intentarlo más tarde.'],
  ] as const)('shows the wait after too many attempts in %s (%s s)', async (lang, wait, message) => {
    const user = userEvent.setup();
    const authRepository = new FakeAuthRepository({ needsSetup: false });
    authRepository.loginError = new ApiError(429, 'raw', 'too_many_login_attempts', wait);
    const container = {
      authRepository,
      gameRepository: new FakeGameRepository(),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository(),
    };

    renderWithProviders({ container, initialEntries: ['/login'], lang });

    await user.type(
      await screen.findByTestId(RecompilerrTestTags.AUTH_LOGIN_USERNAME_INPUT),
      'admin',
    );
    await user.type(screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_PASSWORD_INPUT), 'any');
    await user.click(screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_BTN_SUBMIT));

    expect(await screen.findByTestId(RecompilerrTestTags.AUTH_LOGIN_ERROR_BANNER)).toHaveTextContent(
      message,
    );
    expect(screen.getByTestId(RecompilerrTestTags.AUTH_LOGIN_BTN_SUBMIT)).toBeEnabled();
  });

  it.each(['en', 'es'] as const)('describes portable builds without assuming Windows in %s', async (lang) => {
    const container = {
      authRepository: new FakeAuthRepository({ needsSetup: false }),
      gameRepository: new FakeGameRepository(),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository(),
    };

    renderWithProviders({ container, initialEntries: ['/login'], lang });

    expect(await screen.findByTestId(RecompilerrTestTags.AUTH_LOGIN_SCREEN)).not.toHaveTextContent(
      '.exe',
    );
  });
});
