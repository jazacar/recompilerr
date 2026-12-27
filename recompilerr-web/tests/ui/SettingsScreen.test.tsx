import { act, fireEvent, screen, waitFor } from '@testing-library/react';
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
  display_name: 'Carlos Méndez',
  initials: 'CM',
  role: 'ADMIN',
  active: true,
};

const STANDARD_USER: User = {
  id: 'u-elena',
  username: 'elena',
  display_name: 'Elena Ruiz',
  initials: 'ER',
  role: 'USER',
  active: true,
};

describe('SettingsScreen (RBAC, Performance & Users)', () => {
  it('shows only Account and AI tabs for standard USER even when navigating to /settings/users', async () => {
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER, STANDARD_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/users'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_SCREEN),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}account`),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}ai`),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}api`),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}storage`),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}perf`),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}consoles`),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}users`),
    ).not.toBeInTheDocument();
  });

  it('shows all 6 tabs for ADMIN and updates CPU and quiet rules', async () => {
    const user = userEvent.setup();
    const settingsRepository = new FakeSettingsRepository();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/perf'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_SCREEN),
    ).toBeInTheDocument();

    // All 6 tabs visible
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}account`),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}ai`),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}storage`),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}perf`),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}consoles`),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}users`),
    ).toBeInTheDocument();

    // CPU slider
    const slider = await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_CPU_SLIDER);
    fireEvent.change(slider, { target: { value: '6' } });
    await waitFor(() => {
      expect(settingsRepository.settings.cpu_assigned).toBe(6);
    });

    // Add quiet rule
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_QUIET_ADD_BTN));
    await waitFor(() => {
      expect(settingsRepository.settings.quiet_rules.length).toBe(2);
    });
  });

  it('creates users from the Users tab', async () => {
    const user = userEvent.setup();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER, STANDARD_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/perf'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_SCREEN),
    ).toBeInTheDocument();

    // Switch to Users tab and create a new user
    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}users`),
    );
    await user.click(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_USERS_NEW_BTN),
    );
    await user.type(screen.getByTestId(RecompilerrTestTags.MODAL_NEW_USER_USERNAME), 'marcos');
    await user.type(
      screen.getByTestId(RecompilerrTestTags.MODAL_NEW_USER_DISPLAY_NAME),
      'Marcos Vega',
    );
    await user.click(screen.getByTestId(RecompilerrTestTags.MODAL_NEW_USER_SUBMIT));

    await waitFor(() => {
      expect(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_USERS_LIST)).toHaveTextContent(
        'Marcos Vega',
      );
    });
  });

  it('changes the OpenCode model with the selector', async () => {
    const user = userEvent.setup();
    const settingsRepository = new FakeSettingsRepository();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/ai'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_SCREEN),
    ).toBeInTheDocument();

    const modelSelect = await screen.findByTestId(
      RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_SELECT,
    );
    await user.selectOptions(modelSelect, 'opencode-go/deepseek-v4.1-flash');
    await waitFor(() => {
      expect(settingsRepository.settings.opencode_model).toBe('opencode-go/deepseek-v4.1-flash');
    });
  });

  it('saves a custom OpenCode model name', async () => {
    const user = userEvent.setup();
    const settingsRepository = new FakeSettingsRepository();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/ai'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_SCREEN),
    ).toBeInTheDocument();

    const modelSelect = await screen.findByTestId(
      RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_SELECT,
    );
    await user.selectOptions(modelSelect, '__custom__');
    const customInput = await screen.findByTestId(
      RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_CUSTOM_INPUT,
    );
    await user.clear(customInput);
    await user.type(customInput, 'anthropic/claude-sonnet-4-5');
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_CUSTOM_SAVE));
    await waitFor(() => {
      expect(settingsRepository.settings.opencode_model).toBe('anthropic/claude-sonnet-4-5');
    });
  });

  it('shows the OpenCode usage quotas and local stats in the AI tab', async () => {
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/ai'] });

    // Verify OpenCode Usage & Quotas card renders 5h, weekly, monthly remaining meters + local stats
    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_QUOTA_5H),
    ).toHaveTextContent('70%');
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_USAGE_CARD)).toBeInTheDocument();
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_QUOTA_WEEKLY)).toHaveTextContent(
      '55%',
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_QUOTA_MONTHLY)).toHaveTextContent(
      '80%',
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_LOCAL_STATS)).toBeInTheDocument();
  });

  it('enables target OS in the Consoles tab and reports the enabled ones', async () => {
    const user = userEvent.setup();
    const settingsRepository = new FakeSettingsRepository();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/perf'] });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_SCREEN),
    ).toBeInTheDocument();

    // Switch to Consoles & Target OS tab and enable Linux + Steam Deck
    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}consoles`),
    );
    const linuxSwitch = await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_OS_LINUX);
    const steamDeckSwitch = screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_OS_STEAMDECK);
    const noticeTag = RecompilerrTestTags.MAIN_SETTINGS_OS_ENABLED_NOTICE;
    expect(screen.queryByTestId(noticeTag)).not.toBeInTheDocument();
    await user.click(linuxSwitch);
    await waitFor(() => {
      expect(settingsRepository.settings.target_os.linux).toBe(true);
    });
    expect(await screen.findByTestId(noticeTag)).toHaveTextContent('Linux');
    await user.click(steamDeckSwitch);
    await waitFor(() => {
      expect(settingsRepository.settings.target_os.steamdeck).toBe(true);
    });
    await waitFor(() => {
      expect(screen.getByTestId(noticeTag)).toHaveTextContent('Linux, Steam Deck');
    });
    await user.click(linuxSwitch);
    await waitFor(() => {
      expect(screen.getByTestId(noticeTag)).not.toHaveTextContent('Linux');
    });
    // It only informs: nothing is built until an admin asks for it
    expect(container.gameRepository.recompileCalls).toEqual([]);
  });

  it('offers exactly the check frequencies the server accepts and saves each one', async () => {
    const user = userEvent.setup();
    const settingsRepository = new FakeSettingsRepository();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/perf'] });

    const select = await screen.findByTestId<HTMLSelectElement>(
      RecompilerrTestTags.MAIN_SETTINGS_CHECK_FREQUENCY,
    );
    const values = Array.from(select.options, (option) => option.value);
    expect(values).toEqual(['daily', '3days', 'weekly', 'biweekly', 'manual']);

    for (const value of values) {
      await user.selectOptions(select, value);
      await waitFor(() => {
        expect(settingsRepository.settings.check_frequency).toBe(value);
        expect(select).toHaveValue(value);
      });
    }
  });

  it('clamps displayed CPU cores, slider, and active preset when settings exceed cpu_total', async () => {
    const settingsRepository = new FakeSettingsRepository();
    settingsRepository.settings.cpu_assigned = 8;
    settingsRepository.serverStatus.cpu_total = 4;
    settingsRepository.serverStatus.cpu_assigned = 4;

    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/perf'] });

    const slider = await screen.findByTestId<HTMLInputElement>(
      RecompilerrTestTags.MAIN_SETTINGS_CPU_SLIDER,
    );
    expect(slider).toHaveAttribute('max', '4');
    expect(slider).toHaveValue('4');
    expect(screen.getByText('Allocating 4 of 4 detected cores')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '4 cores' })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByRole('button', { name: '2 cores' })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    expect(screen.queryByRole('button', { name: '6 cores' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: '8 cores' })).not.toBeInTheDocument();
  });

  it('updates CPU limit, slider, presets, and status pill live on server_status SSE core changes', async () => {
    const settingsRepository = new FakeSettingsRepository();
    settingsRepository.settings.cpu_assigned = 8;
    settingsRepository.serverStatus.cpu_total = 8;
    settingsRepository.serverStatus.cpu_assigned = 8;
    const gameRepository = new FakeGameRepository();

    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository,
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/perf'] });

    const slider = await screen.findByTestId<HTMLInputElement>(
      RecompilerrTestTags.MAIN_SETTINGS_CPU_SLIDER,
    );
    expect(slider).toHaveAttribute('max', '8');
    expect(slider).toHaveValue('8');
    expect(screen.getByText('Allocating 8 of 8 detected cores')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '8 cores' })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SHELL_SERVER_PILL)).toHaveTextContent(
      '8/8 cores',
    );

    // Host vCPUs drop from 8 -> 4 while Settings is open.
    act(() => {
      gameRepository.emitEvent({
        type: 'server_status',
        payload: {
          ...settingsRepository.serverStatus,
          cpu_total: 4,
          cpu_assigned: 4,
        },
      });
    });

    await waitFor(() => {
      expect(slider).toHaveAttribute('max', '4');
      expect(slider).toHaveValue('4');
    });
    expect(screen.getByText('Allocating 4 of 4 detected cores')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '4 cores' })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.queryByRole('button', { name: '8 cores' })).not.toBeInTheDocument();
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SHELL_SERVER_PILL)).toHaveTextContent(
      '4/4 cores',
    );

    // Host vCPUs later grow back from 4 -> 8: assigned stays clamped at 4.
    act(() => {
      gameRepository.emitEvent({
        type: 'server_status',
        payload: {
          ...settingsRepository.serverStatus,
          cpu_total: 8,
          cpu_assigned: 4,
        },
      });
    });

    await waitFor(() => {
      expect(slider).toHaveAttribute('max', '8');
      expect(slider).toHaveValue('4');
    });
    expect(screen.getByText('Allocating 4 of 8 detected cores')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '4 cores' })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByRole('button', { name: '8 cores' })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_SHELL_SERVER_PILL)).toHaveTextContent(
      '4/8 cores',
    );
  });

  it('offers the fallback models and selects a listed one or none', async () => {
    const user = userEvent.setup();
    const settingsRepository = new FakeSettingsRepository();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/ai'], lang: 'en' });

    const fallbackSelect = await screen.findByTestId<HTMLSelectElement>(
      RecompilerrTestTags.MAIN_SETTINGS_AI_FALLBACK_SELECT,
    );
    expect(fallbackSelect).toHaveValue('auto');
    expect(screen.getByLabelText('Fallback model')).toBe(fallbackSelect);
    expect(fallbackSelect).toHaveAccessibleDescription(/different quota/i);
    expect(
      Array.from(fallbackSelect.options, (opt) => [opt.value, opt.textContent]),
    ).toEqual(
      expect.arrayContaining([
        ['auto', 'Automatic'],
        ['none', 'None (disabled)'],
        ['opencode-go/deepseek-v4-pro', 'opencode-go/deepseek-v4-pro'],
        ['__custom__', 'Custom model...'],
      ]),
    );

    // Select a specific model from the loaded list
    await user.selectOptions(fallbackSelect, 'opencode-go/deepseek-v4-pro');
    await waitFor(() => {
      expect(settingsRepository.settings.opencode_fallback_model).toBe(
        'opencode-go/deepseek-v4-pro',
      );
      expect(fallbackSelect).toHaveValue('opencode-go/deepseek-v4-pro');
    });

    // Disable fallback ("none")
    await user.selectOptions(fallbackSelect, 'none');
    await waitFor(() => {
      expect(settingsRepository.settings.opencode_fallback_model).toBe('none');
      expect(fallbackSelect).toHaveValue('none');
    });
  });

  it('saves a custom fallback model and returns to automatic', async () => {
    const user = userEvent.setup();
    const settingsRepository = new FakeSettingsRepository();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/ai'], lang: 'en' });

    const fallbackSelect = await screen.findByTestId<HTMLSelectElement>(
      RecompilerrTestTags.MAIN_SETTINGS_AI_FALLBACK_SELECT,
    );
    // Enter a custom fallback model
    await user.selectOptions(fallbackSelect, '__custom__');
    const customInput = await screen.findByTestId(
      RecompilerrTestTags.MAIN_SETTINGS_AI_FALLBACK_CUSTOM_INPUT,
    );
    await user.type(customInput, 'anthropic/claude-haiku-4-5');
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_FALLBACK_CUSTOM_SAVE));
    await waitFor(() => {
      expect(settingsRepository.settings.opencode_fallback_model).toBe(
        'anthropic/claude-haiku-4-5',
      );
      expect(fallbackSelect).toHaveValue('anthropic/claude-haiku-4-5');
    });

    // Return to Automatic
    await user.selectOptions(fallbackSelect, 'auto');
    await waitFor(() => {
      expect(settingsRepository.settings.opencode_fallback_model).toBe('auto');
      expect(fallbackSelect).toHaveValue('auto');
    });
  });

  it('renders Spanish labels and quota explanation for the fallback model selector', async () => {
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/ai'], lang: 'es' });

    const fallbackSelect = await screen.findByTestId<HTMLSelectElement>(
      RecompilerrTestTags.MAIN_SETTINGS_AI_FALLBACK_SELECT,
    );
    expect(screen.getByLabelText('Modelo de respaldo')).toBe(fallbackSelect);
    expect(fallbackSelect).toHaveAccessibleDescription(/cuota distinta/i);
    expect(
      Array.from(fallbackSelect.options, (opt) => [opt.value, opt.textContent]),
    ).toEqual(
      expect.arrayContaining([
        ['auto', 'Automático'],
        ['none', 'Ninguno (desactivado)'],
      ]),
    );
  });
});
