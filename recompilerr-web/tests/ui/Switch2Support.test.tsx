import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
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

const SWITCH_GAME: Game = {
  id: 'mk8dx',
  console_id: 'switch',
  title: 'Mario Kart 8 Deluxe',
  initials: 'MK',
  title_id: '0100152000022000',
  status: 'ready',
  progress: 100,
  phase_index: 5,
  updated_at: '2026-12-20',
  latest_build_size_bytes: 512_000_000,
  has_build: true,
  os_ready: { windows: true, linux: false, macos: false },
  improvements: [],
  builds: [],
  logs: [],
};

const SWITCH2_GAME: Game = {
  id: 'sample-sw2-game',
  console_id: 'switch2',
  title: 'Sample Kart World',
  initials: 'SK',
  title_id: '0400111122220000',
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

describe('Nintendo Switch 2 support', () => {
  it('filters library games by Nintendo Switch 2 tab and selects switch2 in upload modal', async () => {
    const user = userEvent.setup();
    const gameRepository = new FakeGameRepository({
      games: [SWITCH_GAME, SWITCH2_GAME],
    });

    renderWithProviders({
      initialEntries: ['/library'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository,
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository(),
      },
    });

    expect(
      await screen.findByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}mk8dx`),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}sample-sw2-game`),
    ).not.toBeInTheDocument();

    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_CONSOLE_TAB_PREFIX}switch2`));
    expect(
      await screen.findByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}sample-sw2-game`),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_LIBRARY_GAME_CARD_PREFIX}mk8dx`),
    ).not.toBeInTheDocument();

    // Upload ROM modal lists Switch 2 dynamically from /api/v1/consoles
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_LIBRARY_BTN_ADD_GAME));
    const select = (await screen.findByTestId(
      RecompilerrTestTags.MODAL_UPLOAD_CONSOLE_SELECT,
    )) as HTMLSelectElement;
    await waitFor(() => {
      expect(Array.from(select.options).some((opt) => opt.value === 'switch2' && !opt.disabled)).toBe(true);
    });
    await user.selectOptions(select, 'switch2');
    expect(select.value).toBe('switch2');
  });

  it('shows Nintendo Switch 2 console badge in Game Detail', async () => {
    renderWithProviders({
      initialEntries: ['/games/sample-sw2-game'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository: new FakeGameRepository({ games: [SWITCH2_GAME] }),
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository(),
      },
    });

    const detail = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_SCREEN);
    expect(within(detail).getByRole('heading', { name: 'Sample Kart World' })).toBeInTheDocument();
    expect(within(detail).getByText('Nintendo Switch 2')).toBeInTheDocument();
  });

  it('allows uploading Switch 2 keys in Settings -> Consoles', async () => {
    const gameRepository = new FakeGameRepository({ games: [SWITCH2_GAME] });

    renderWithProviders({
      initialEntries: ['/settings/consoles'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository,
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository(),
      },
    });

    const settings = await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_SCREEN);
    expect(
      await within(settings).findByText('switch2.keys / prod.keys not uploaded'),
    ).toBeInTheDocument();

    const sw2Heading = within(settings).getByText('Nintendo Switch 2');
    const sw2Card = sw2Heading.closest('.panel-card--compact') as HTMLElement | null;
    expect(sw2Card).not.toBeNull();
    const sw2Input = sw2Card!.querySelector<HTMLInputElement>('input[type="file"][accept*=".keys"]');
    expect(sw2Input).not.toBeNull();

    const sw2File = new File(['master_key_00 = 012345'], 'switch2.keys', { type: 'text/plain' });
    fireEvent.change(sw2Input!, { target: { files: [sw2File] } });

    await waitFor(() => {
      expect(within(sw2Card!).getByText('switch2.keys')).toBeInTheDocument();
    });
    expect(gameRepository.consoles.find((c) => c.id === 'switch2')?.aux_file_summary).toBe(
      'switch2.keys',
    );
    expect(gameRepository.consoles.find((c) => c.id === 'switch')?.aux_file_summary).toBe(
      'prod.keys (v19.0.1)',
    );
  });
});
