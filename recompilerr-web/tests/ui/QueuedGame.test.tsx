import { screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const note = (missing: string) => ({
  level: 'warn' as const,
  ts: '10:00:00',
  msg: `[Scheduler] Waiting for disk space: ${missing} are missing in the work folder. In use by: the build of Other Game (30.0 GB). The build starts when there is enough.`,
});

const WAITING_GAME: Game = {
  id: 'sample-game',
  console_id: 'switch',
  title: 'Sample Game',
  title_id: '0100000000010000',
  status: 'queued',
  progress: 0,
  progress_label: 'Waiting for disk space',
  queue_position: 1,
  phase_index: 2,
  updated_at: '2026-12-28T08:00:00Z',
  has_build: false,
  os_ready: { windows: false, linux: false, macos: false },
  logs: [note('9.9 GB'), note('3.2 GB'), { level: 'info', ts: '10:00:01', msg: 'Another line' }],
};

async function openGame(
  game: Partial<Game>,
  {
    role = 'ADMIN',
    quietActive = false,
    lang = 'en',
  }: { role?: User['role']; quietActive?: boolean; lang?: LanguageCode } = {},
) {
  const user: User = {
    id: 'u-1',
    username: 'tester',
    display_name: 'Tester',
    initials: 'TE',
    role,
    active: true,
  };
  const settingsRepository = new FakeSettingsRepository();
  settingsRepository.serverStatus.quiet_active = quietActive;
  settingsRepository.serverStatus.quiet_resume_time = quietActive ? '08:00' : null;
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: user }),
      gameRepository: new FakeGameRepository({ games: [{ ...WAITING_GAME, ...game }] }),
      settingsRepository,
      userRepository: new FakeUserRepository([user]),
    },
    initialEntries: [`/games/${WAITING_GAME.id}`],
    lang,
  });
  await screen.findByRole('heading', { name: /Pipeline/ });
}

const banner = () => screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_QUEUED_BANNER);

describe('Banner of a queued game', () => {
  it('tells an administrator what the build waits for', async () => {
    await openGame({});
    expect(banner()).toHaveTextContent(
      /^Waiting for disk space3\.2 GB are missing in the work folder\. In use by: the build of Other Game/,
    );
    expect(banner()).not.toHaveTextContent('quiet hours');
  });

  it.each([
    ['en', 'Waiting for disk space', 'The build starts on its own when there is enough space.'],
    ['es', 'Esperando espacio en disco', 'La compilación empezará sola'],
  ] as const)('gives a regular user no details, in %s', async (lang, title, text) => {
    // Not even if a server sends them
    await openGame({}, { role: 'USER', lang });
    expect(banner()).toHaveTextContent(title);
    expect(banner()).toHaveTextContent(text);
    expect(screen.queryByText(/Other Game/)).not.toBeInTheDocument();
  });

  it('explains it also if the log has no details', async () => {
    await openGame({ logs: [] });
    expect(banner()).toHaveTextContent('The build starts on its own when there is enough space.');
  });

  it.each([
    ['until the time of the label', 'Paused during quiet hours (until 07:30)', false, '07:30'],
    ['queued before they began', 'Queued (#1)', true, '08:00'],
  ])('keeps the banner of the quiet hours, %s', async (_, label, quietActive, time) => {
    await openGame({ progress_label: label }, { quietActive });
    expect(banner()).toHaveTextContent(`Paused during quiet hours — resumes automatically at ${time}`);
  });

  it('says that a build waits for space also during the quiet hours', async () => {
    await openGame({}, { quietActive: true });
    expect(banner()).toHaveTextContent('Waiting for disk space');
    expect(banner()).not.toHaveTextContent('quiet hours');
  });

  it('shows none while the game only waits for its turn', async () => {
    await openGame({ progress_label: 'Queued (#2)' });
    expect(banner()).not.toBeInTheDocument();
    expect(screen.queryByText(/quiet hours/i)).not.toBeInTheDocument();
  });
});
