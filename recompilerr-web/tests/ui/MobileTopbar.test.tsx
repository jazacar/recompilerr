import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

async function openTopbar(role: User['role'], lang: LanguageCode) {
  const user: User = {
    id: 'u1',
    username: 'sample',
    display_name: 'Sample Person',
    initials: 'SP',
    role,
    active: true,
  };
  renderWithProviders({
    lang,
    container: {
      authRepository: new FakeAuthRepository({ initialUser: user }),
      gameRepository: new FakeGameRepository({ games: [] }),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([user]),
    },
  });
  return within(await screen.findByTestId(RecompilerrTestTags.MAIN_SHELL_MOBILE_TOPBAR));
}

// On a phone the CSS hides the texts, so the names cannot come from them
describe('Mobile top bar', () => {
  it.each<[LanguageCode, string, string]>([
    ['en', 'Add game', 'Interface language'],
    ['es', 'Añadir juego', 'Idioma de la interfaz'],
  ])('names every button without its text: %s', async (lang, addGame, language) => {
    const topbar = await openTopbar('ADMIN', lang);
    for (const name of [addGame, language, 'Sample Person']) {
      expect(topbar.getByRole('button', { name })).toHaveAttribute('aria-label', name);
    }
    await userEvent.click(topbar.getByRole('button', { name: addGame }));
    expect(screen.getByTestId(RecompilerrTestTags.MODAL_UPLOAD_DIALOG)).toHaveAttribute('open');
  });

  it('does not offer to add a game to a normal user', async () => {
    const topbar = await openTopbar('USER', 'en');
    expect(topbar.queryByRole('button', { name: 'Add game' })).toBeNull();
    expect(topbar.getByRole('button', { name: 'Interface language' })).toBeInTheDocument();
  });
});
