import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { TargetOsConfig } from '../../src/data/model/TargetOsConfig';
import type { User } from '../../src/data/model/User';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const ALL_OS: TargetOsConfig = { windows: true, linux: true, steamdeck: true, macos: false };

const WINDOWS_GAME: Game = {
  id: 'sample',
  console_id: 'switch',
  title: 'Sample Game',
  title_id: '0100000000000000',
  status: 'ready',
  progress: 100,
  phase_index: 5,
  updated_at: '2026-12-19',
  has_build: true,
  os_ready: { windows: true, linux: false, steamdeck: false, macos: false },
  builds: [],
  logs: [],
};

const osTag = (os: string) => `${RecompilerrTestTags.MAIN_GAME_DETAIL_OS_PREFIX}${os}`;
const COMPILE_TARGET = RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_COMPILE_TARGET;
const COMPILE_MISSING = RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_COMPILE_MISSING;
const DOWNLOAD = RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_DOWNLOAD;

async function renderDetail({
  role = 'ADMIN',
  enabledOs = ALL_OS,
  game = {},
  lang = 'en',
}: {
  role?: User['role'];
  enabledOs?: TargetOsConfig;
  game?: Partial<Game>;
  lang?: 'en' | 'es';
} = {}) {
  const user: User = {
    id: 'u-1',
    username: 'sam',
    display_name: 'Sam',
    initials: 'S',
    role,
    active: true,
  };
  const gameRepository = new FakeGameRepository({ games: [{ ...WINDOWS_GAME, ...game }] });
  const settingsRepository = new FakeSettingsRepository();
  settingsRepository.serverStatus.target_os = enabledOs;
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: user }),
      gameRepository,
      settingsRepository,
      userRepository: new FakeUserRepository([user]),
    },
    initialEntries: ['/games/sample'],
    lang,
  });
  await screen.findByTestId(DOWNLOAD);
  return gameRepository;
}

describe('GameDetailScreen: compiling platforms that a game does not have', () => {
  it.each([
    { os: 'linux', lang: 'en', label: 'Compile for Linux' },
    { os: 'steamdeck', lang: 'en', label: 'Compile for Steam Deck' },
    { os: 'steamdeck', lang: 'es', label: 'Compilar para Steam Deck' },
  ] as const)('lets an ADMIN use "$label"', async ({ os, lang, label }) => {
    const user = userEvent.setup();
    const gameRepository = await renderDetail({ lang });
    expect(screen.queryByTestId(COMPILE_TARGET)).not.toBeInTheDocument();

    await user.click(screen.getByTestId(osTag(os)));
    expect(screen.queryByTestId(DOWNLOAD)).not.toBeInTheDocument();
    expect(screen.getByTestId(COMPILE_TARGET)).toHaveTextContent(label);
    await user.click(screen.getByTestId(COMPILE_TARGET));

    await waitFor(() => {
      expect(gameRepository.recompileCalls).toEqual([
        { id: 'sample', targets: [os], force: true },
      ]);
    });
    // The game is being built now, so it cannot be asked for twice
    await waitFor(() => expect(screen.getByTestId(COMPILE_TARGET)).toBeDisabled());
    // The existing build is still there
    await user.click(screen.getByTestId(osTag('windows')));
    expect(screen.getByTestId(DOWNLOAD)).toBeEnabled();
  });

  it('offers to compile every missing platform only if there are several', async () => {
    const user = userEvent.setup();
    const gameRepository = await renderDetail();
    await user.click(screen.getByTestId(COMPILE_MISSING));
    await waitFor(() => {
      expect(gameRepository.recompileCalls).toEqual([
        { id: 'sample', only_missing: true, force: true },
      ]);
    });
  });

  it('only offers the enabled platforms', async () => {
    await renderDetail({ enabledOs: { ...ALL_OS, steamdeck: false } });
    expect(screen.getByTestId(osTag('linux'))).toBeEnabled();
    expect(screen.getByTestId(osTag('steamdeck'))).toBeDisabled();
    expect(screen.queryByTestId(COMPILE_MISSING)).not.toBeInTheDocument();
  });

  it('keeps platforms without a build disabled for a USER', async () => {
    await renderDetail({ role: 'USER' });
    expect(screen.getByTestId(osTag('windows'))).toBeEnabled();
    expect(screen.getByTestId(osTag('linux'))).toBeDisabled();
    expect(screen.getByTestId(osTag('steamdeck'))).toBeDisabled();
    expect(screen.queryByTestId(COMPILE_MISSING)).not.toBeInTheDocument();
  });

  it('forces a full build with "Recompile now"', async () => {
    const user = userEvent.setup();
    const gameRepository = await renderDetail();
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_RECOMPILE));
    await waitFor(() => {
      expect(gameRepository.recompileCalls).toEqual([{ id: 'sample', force: true }]);
    });
  });

  it('tells an ADMIN which platform failed in a game that is still ready', async () => {
    await renderDetail({ game: { error_diagnosis: 'Could not build for Linux x86_64.' } });
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_PARTIAL_FAILURE),
    ).toHaveTextContent('Linux x86_64');
  });
});
