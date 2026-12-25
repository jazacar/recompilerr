import { fireEvent, screen, waitFor } from '@testing-library/react';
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
  display_name: 'Admin User',
  initials: 'AU',
  role: 'ADMIN',
  active: true,
};

describe('Multi-Provider AI Settings & ToS compliance warnings', () => {
  it('renders all 5 providers, shows ToS warning on CLI / subscription providers, and blocks sk-ant-oat* tokens', async () => {
    const settingsRepo = new FakeSettingsRepository();
    renderWithProviders({
      initialEntries: ['/settings/ai'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository: new FakeGameRepository(),
        settingsRepository: settingsRepo,
        userRepository: new FakeUserRepository(),
      },
    });

    // All 5 providers rendered
    for (const id of ['opencode', 'claude', 'openai', 'antigravity', 'openrouter']) {
      expect(
        await screen.findByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_PROVIDER_PREFIX}${id}`),
      ).toBeInTheDocument();
    }

    // Default OpenCode + CLI shows ToS warning banner
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_TOS_WARNING),
    ).toBeInTheDocument();

    // Switch to Claude -> defaults to API mode, still shows ToS warning banner
    fireEvent.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_PROVIDER_PREFIX}claude`),
    );
    await waitFor(() => {
      expect(
        screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_PROVIDER_PREFIX}claude`),
      ).toHaveAttribute('aria-checked', 'true');
    });
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_TOS_WARNING),
    ).toBeInTheDocument();

    // Pasting prohibited sk-ant-oat* token triggers immediate client-side block
    const keyInput = screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_INPUT);
    fireEvent.change(keyInput, { target: { value: 'sk-ant-oat01-extracted-token' } });
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_OAUTH_BLOCKED_ERROR),
    ).toBeInTheDocument();
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_SAVE)).toBeDisabled();
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_TEST_BTN)).toBeDisabled();

    // Replacing with an official sk-ant-api* key re-enables saving and testing
    fireEvent.change(keyInput, { target: { value: 'sk-ant-api03-official-console-key' } });
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_OAUTH_BLOCKED_ERROR),
    ).not.toBeInTheDocument();
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_SAVE)).toBeEnabled();
  });

  it('switches to OpenRouter Direct API, hides consumer ToS banner, and renders key spend & remaining budget', async () => {
    const settingsRepo = new FakeSettingsRepository();
    renderWithProviders({
      initialEntries: ['/settings/ai'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository: new FakeGameRepository(),
        settingsRepository: settingsRepo,
        userRepository: new FakeUserRepository(),
      },
    });

    fireEvent.click(
      await screen.findByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_PROVIDER_PREFIX}openrouter`),
    );

    await waitFor(() => {
      expect(
        screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_USAGE_CARD),
      ).toHaveTextContent('$21.85');
    });
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_TOS_WARNING),
    ).not.toBeInTheDocument();

    // Switching to CLI transport shows the ToS warning banner again
    fireEvent.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_TRANSPORT_PREFIX}cli`),
    );
    await waitFor(() => {
      expect(
        screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_TOS_WARNING),
      ).toBeInTheDocument();
    });
  });

  it('localizes the ToS warning banner in Spanish', async () => {
    renderWithProviders({
      lang: 'es',
      initialEntries: ['/settings/ai'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository: new FakeGameRepository(),
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository(),
      },
    });

    const banner = await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_TOS_WARNING);
    expect(banner).toHaveTextContent('Términos de Servicio');
    expect(banner).toHaveTextContent('sk-ant-oat*');
  });
});
