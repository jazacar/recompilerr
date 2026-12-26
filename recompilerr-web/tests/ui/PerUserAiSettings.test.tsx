import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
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
  display_name: 'Admin User',
  initials: 'AU',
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

const SAMPLE_GAME: Game = {
  id: 'zelda-per-user',
  console_id: 'switch',
  title: 'Breath of Sample',
  initials: 'BS',
  title_id: '01007EF00011E000',
  status: 'uncompiled',
  progress: 0,
  phase_index: 0,
  updated_at: '2026-12-25',
  latest_build_size_bytes: 0,
  has_build: false,
  os_ready: { windows: false, linux: false, macos: false },
  improvements: [],
  builds: [],
  logs: [],
};

describe('Per-user AI agent settings & admin policy (Issue #29)', () => {
  it('lets ADMIN switch between global and per_user AI configuration policy', async () => {
    const user = userEvent.setup();
    const settingsRepository = new FakeSettingsRepository({ aiConfigMode: 'global' });

    renderWithProviders({
      initialEntries: ['/settings/ai'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository: new FakeGameRepository(),
        settingsRepository,
        userRepository: new FakeUserRepository([ADMIN_USER, STANDARD_USER]),
      },
    });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_MODE_CARD),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_MODE_PREFIX}global`),
    ).toHaveAttribute('aria-checked', 'true');

    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_MODE_PREFIX}per_user`),
    );

    await waitFor(() => {
      expect(settingsRepository.settings.ai_config_mode).toBe('per_user');
    });
    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_USER_CARD),
    ).toBeInTheDocument();
  });

  it('shows read-only global notice to standard USER without exposing global keys or quota', async () => {
    const settingsRepository = new FakeSettingsRepository({ aiConfigMode: 'global' });

    renderWithProviders({
      initialEntries: ['/settings/ai'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
        gameRepository: new FakeGameRepository(),
        settingsRepository,
        userRepository: new FakeUserRepository([ADMIN_USER, STANDARD_USER]),
      },
    });

    const notice = await screen.findByTestId(
      RecompilerrTestTags.MAIN_SETTINGS_AI_USER_GLOBAL_NOTICE,
    );
    expect(notice).toBeInTheDocument();
    expect(screen.queryByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_USER_CARD)).not.toBeInTheDocument();
    expect(screen.queryByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_USAGE_CARD)).not.toBeInTheDocument();
    expect(document.body.textContent).not.toContain('oc_live_****90');
  });

  it('lets standard USER save, test, and clear their own AI configuration in per_user mode', async () => {
    const user = userEvent.setup();
    const settingsRepository = new FakeSettingsRepository({ aiConfigMode: 'per_user' });

    renderWithProviders({
      initialEntries: ['/settings/ai'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
        gameRepository: new FakeGameRepository(),
        settingsRepository,
        userRepository: new FakeUserRepository([ADMIN_USER, STANDARD_USER]),
      },
    });

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_USER_CARD),
    ).toBeInTheDocument();

    // Select Claude Direct API and save personal key
    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_PROVIDER_PREFIX}user_claude`),
    );
    const keyInput = screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_INPUT}_user`);
    await user.type(keyInput, 'sk-ant-api03-elena-personal-key');
    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_SAVE}_user`));

    await waitFor(() => {
      expect(settingsRepository.userAi?.provider).toBe('claude');
      expect(settingsRepository.userAi?.api_key_set).toBe(true);
    });

    // Test personal connection
    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_AI_TEST_BTN}_user`));
    expect(await screen.findByText(/Personal claude/i)).toBeInTheDocument();

    // Clear personal configuration
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_USER_CLEAR_BTN));
    await waitFor(() => {
      expect(settingsRepository.userAi).toBeNull();
    });
  });

  it('lets standard USER trigger search/recompile in per_user mode and links to Settings -> AI when unconfigured', async () => {
    const user = userEvent.setup();
    const gameRepository = new FakeGameRepository({ games: [SAMPLE_GAME] });
    gameRepository.searchGame = async () => {
      throw new ApiError(400, 'Personal AI not configured', 'user_ai_not_configured');
    };
    const settingsRepository = new FakeSettingsRepository({ aiConfigMode: 'per_user' });

    renderWithProviders({
      initialEntries: ['/games/zelda-per-user'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
        gameRepository,
        settingsRepository,
        userRepository: new FakeUserRepository([ADMIN_USER, STANDARD_USER]),
      },
    });

    // Search & Recompile visible for USER in per_user mode, but Edit & Delete stay hidden
    const searchBtn = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_SEARCH);
    expect(searchBtn).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_RECOMPILE),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_EDIT),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_DELETE),
    ).not.toBeInTheDocument();

    // Clicking search when unconfigured shows banner linking directly to Settings -> AI
    await user.click(searchBtn);
    const banner = await screen.findByTestId(
      RecompilerrTestTags.MAIN_GAME_DETAIL_USER_AI_REQUIRED_BANNER,
    );
    expect(banner).toBeInTheDocument();
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_USER_AI_SETTINGS_LINK));

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_AI_USER_CARD),
    ).toBeInTheDocument();
  });
});
