import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { User } from '../../src/data/model/User';
import { I18nProvider } from '../../src/i18n/I18nContext';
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

describe('Theme & Language switching', () => {
  it('switches between auto, light, and dark theme modes and updates meta color-scheme and localStorage', async () => {
    const meta = document.createElement('meta');
    meta.name = 'color-scheme';
    meta.content = 'dark';
    document.head.appendChild(meta);

    const user = userEvent.setup();
    const container = {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    };

    renderWithProviders({ container, initialEntries: ['/settings/account'], lang: 'es' });

    expect(
      await screen.findByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_THEME_PREFIX}light`),
    ).toBeInTheDocument();

    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_THEME_PREFIX}light`));
    expect(meta.content).toBe('light');
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(window.localStorage.getItem('recompilerr.color-scheme')).toBe('light');

    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_THEME_PREFIX}auto`));
    expect(meta.content).toBe('light dark');
    expect(window.localStorage.getItem('recompilerr.color-scheme')).toBe('light dark');

    // Switch language to English and verify immediate UI update
    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_LANG_PREFIX}en`));
    await waitFor(() => {
      expect(document.documentElement.lang).toBe('en');
      expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('Settings');
    });

    meta.remove();
  });

  it('defaults to English and restores a saved Spanish preference', () => {
    window.localStorage.removeItem('recompilerr.lang');
    const { unmount } = render(<I18nProvider>content</I18nProvider>);
    expect(document.documentElement.lang).toBe('en');
    unmount();

    window.localStorage.setItem('recompilerr.lang', 'es');
    render(<I18nProvider>content</I18nProvider>);
    expect(document.documentElement.lang).toBe('es');
    window.localStorage.removeItem('recompilerr.lang');
  });
});
