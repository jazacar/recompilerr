import { act, screen, waitFor } from '@testing-library/react';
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

describe('ServerStatusPill', () => {
  it.each([
    { lang: 'en', one: 'Compiling (1/2)', two: 'Compiling (2/2)' },
    { lang: 'es', one: 'Compilando (1/2)', two: 'Compilando (2/2)' },
  ] as const)('counts the jobs that are running in $lang', async ({ lang, one, two }) => {
    const gameRepository = new FakeGameRepository();
    const settingsRepository = new FakeSettingsRepository();
    Object.assign(settingsRepository.serverStatus, {
      mode: 'compiling',
      concurrency: 2,
      active_jobs: 1,
    });
    renderWithProviders({
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository,
        settingsRepository,
        userRepository: new FakeUserRepository([ADMIN_USER]),
      },
      initialEntries: ['/library'],
      lang,
    });

    const pill = await screen.findByTestId(RecompilerrTestTags.MAIN_SHELL_SERVER_PILL);
    await waitFor(() => expect(pill).toHaveTextContent(one));

    act(() => {
      gameRepository.emitEvent({
        type: 'server_status',
        payload: { ...settingsRepository.serverStatus, active_jobs: 2 },
      });
    });
    await waitFor(() => expect(pill).toHaveTextContent(two));
  });
});
