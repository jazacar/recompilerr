import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { User } from '../../src/data/model/User';
import { AppContainerContext } from '../../src/di/AppContainerContext';
import { RequestActivity } from '../../src/data/remote/RequestActivity';
import { I18nProvider } from '../../src/i18n/I18nContext';
import { useI18n } from '../../src/i18n/useI18n';
import { LanguageSelector } from '../../src/ui/components/LanguageSelector';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeApiTokenRepository } from '../fakes/FakeApiTokenRepository';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeI18nRepository } from '../fakes/FakeI18nRepository';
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

function createContainer(i18nRepository: FakeI18nRepository, initialUser: User | null = ADMIN_USER) {
  return {
    authRepository: new FakeAuthRepository({ initialUser }),
    apiTokenRepository: new FakeApiTokenRepository(),
    gameRepository: new FakeGameRepository(),
    i18nRepository,
    settingsRepository: new FakeSettingsRepository(),
    userRepository: new FakeUserRepository(initialUser ? [initialUser] : []),
    requestActivity: new RequestActivity(),
  };
}

function LanguageProbe() {
  const { lang, availableLanguages, t } = useI18n();
  return (
    <div>
      <span data-testid="probe-lang">{lang}</span>
      <span data-testid="probe-langs">{availableLanguages.map((l) => l.code).join(',')}</span>
      <span data-testid="probe-title">{t('main_settings_title')}</span>
      <LanguageSelector />
    </div>
  );
}

describe('LanguageSelector & remote i18n bundles', () => {
  it('only renders languages returned by the repository (es excluded)', async () => {
    const user = userEvent.setup();
    const i18nRepo = new FakeI18nRepository(
      [
        { code: 'en', name: 'English' },
        { code: 'fr', name: 'Français' },
      ],
      {
        fr: {
          main_settings_title: 'Paramètres',
          main_settings_lang_label: 'Langue',
        },
      },
    );

    renderWithProviders({
      container: createContainer(i18nRepo),
      ui: <LanguageProbe />,
    });

    await waitFor(() => {
      expect(screen.getByTestId('probe-langs')).toHaveTextContent('en,fr');
    });

    await user.click(screen.getByTestId(RecompilerrTestTags.LANGUAGE_SELECTOR_TRIGGER));

    expect(
      screen.getByTestId(`${RecompilerrTestTags.LANGUAGE_SELECTOR_OPTION_PREFIX}en`),
    ).toHaveTextContent('English');
    expect(
      screen.getByTestId(`${RecompilerrTestTags.LANGUAGE_SELECTOR_OPTION_PREFIX}fr`),
    ).toHaveTextContent('Français');
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.LANGUAGE_SELECTOR_OPTION_PREFIX}es`),
    ).not.toBeInTheDocument();
  });

  it('fetches the selected bundle, applies translations immediately, updates document.lang and persists', async () => {
    const user = userEvent.setup();
    const i18nRepo = new FakeI18nRepository(
      [
        { code: 'en', name: 'English' },
        { code: 'fr', name: 'Français' },
      ],
      {
        fr: {
          main_settings_title: 'Paramètres',
          main_settings_lang_label: 'Langue',
        },
      },
    );

    renderWithProviders({
      container: createContainer(i18nRepo),
      ui: <LanguageProbe />,
    });

    await waitFor(() => {
      expect(screen.getByTestId('probe-langs')).toHaveTextContent('en,fr');
    });

    await user.click(screen.getByTestId(RecompilerrTestTags.LANGUAGE_SELECTOR_TRIGGER));
    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.LANGUAGE_SELECTOR_OPTION_PREFIX}fr`),
    );

    await waitFor(() => {
      expect(screen.getByTestId('probe-title')).toHaveTextContent('Paramètres');
      expect(document.documentElement.lang).toBe('fr');
      expect(window.localStorage.getItem('recompilerr.lang')).toBe('fr');
      expect(i18nRepo.requestedBundles).toContain('fr');
    });
  });

  it('falls back to en when the saved localStorage language is not in backend availableLanguages', async () => {
    window.localStorage.setItem('recompilerr.lang', 'de');
    const i18nRepo = new FakeI18nRepository(
      [
        { code: 'en', name: 'English' },
        { code: 'fr', name: 'Français' },
      ],
      {
        fr: { main_settings_title: 'Paramètres' },
      },
    );

    render(
      <AppContainerContext.Provider value={createContainer(i18nRepo)}>
        <I18nProvider>
          <LanguageProbe />
        </I18nProvider>
      </AppContainerContext.Provider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('probe-lang')).toHaveTextContent('en');
      expect(document.documentElement.lang).toBe('en');
      expect(window.localStorage.getItem('recompilerr.lang')).toBe('en');
    });
  });

  it('renders only backend-reported languages inside AccountSettingsTab', async () => {
    const i18nRepo = new FakeI18nRepository(
      [
        { code: 'en', name: 'English' },
        { code: 'fr', name: 'Français' },
      ],
      {
        fr: { main_settings_title: 'Paramètres' },
      },
    );

    renderWithProviders({
      container: createContainer(i18nRepo),
      initialEntries: ['/settings/account'],
    });

    expect(
      await screen.findByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_LANG_PREFIX}fr`),
    ).toHaveTextContent('Français');
    expect(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_LANG_PREFIX}en`),
    ).toHaveTextContent('English');
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_LANG_PREFIX}es`),
    ).not.toBeInTheDocument();
  });

  it('displays the language selector trigger on LoginScreen', async () => {
    const i18nRepo = new FakeI18nRepository([
      { code: 'en', name: 'English' },
      { code: 'es', name: 'Español' },
    ]);

    renderWithProviders({
      container: createContainer(i18nRepo, null),
      initialEntries: ['/login'],
    });

    expect(
      await screen.findByTestId(RecompilerrTestTags.AUTH_LOGIN_SCREEN),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.LANGUAGE_SELECTOR_TRIGGER),
    ).toBeInTheDocument();
  });

  it('normalizes an unbundled saved language to en when listLanguages fails offline', async () => {
    window.localStorage.setItem('recompilerr.lang', 'fr');
    const i18nRepo = new FakeI18nRepository();
    i18nRepo.shouldFailList = true;
    i18nRepo.shouldFailBundle = true;

    render(
      <AppContainerContext.Provider value={createContainer(i18nRepo)}>
        <I18nProvider>
          <LanguageProbe />
        </I18nProvider>
      </AppContainerContext.Provider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('probe-lang')).toHaveTextContent('en');
      expect(screen.getByTestId('probe-langs')).toHaveTextContent('en,es');
      expect(document.documentElement.lang).toBe('en');
      expect(window.localStorage.getItem('recompilerr.lang')).toBe('en');
    });
  });

  it('keeps bundled Spanish translations working when getLanguageBundle fails offline', async () => {
    const user = userEvent.setup();
    const i18nRepo = new FakeI18nRepository();
    i18nRepo.shouldFailBundle = true;

    renderWithProviders({
      container: createContainer(i18nRepo),
      ui: <LanguageProbe />,
    });

    await waitFor(() => {
      expect(screen.getByTestId('probe-langs')).toHaveTextContent('en,es');
    });

    await user.click(screen.getByTestId(RecompilerrTestTags.LANGUAGE_SELECTOR_TRIGGER));
    await user.click(
      screen.getByTestId(`${RecompilerrTestTags.LANGUAGE_SELECTOR_OPTION_PREFIX}es`),
    );

    await waitFor(() => {
      expect(screen.getByTestId('probe-lang')).toHaveTextContent('es');
      expect(screen.getByTestId('probe-title')).toHaveTextContent('Ajustes');
      expect(document.documentElement.lang).toBe('es');
    });
  });

  it('displays the language selector trigger on SetupScreen and authenticated shell', async () => {
    const i18nRepo = new FakeI18nRepository();
    const unsetupAuth = new FakeAuthRepository({ needsSetup: true, initialUser: null });
    const setupContainer = {
      ...createContainer(i18nRepo, null),
      authRepository: unsetupAuth,
    };

    const { unmount } = renderWithProviders({
      container: setupContainer,
      initialEntries: ['/setup'],
    });
    expect(
      await screen.findByTestId(RecompilerrTestTags.AUTH_SETUP_SCREEN),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.LANGUAGE_SELECTOR_TRIGGER),
    ).toBeInTheDocument();
    unmount();

    renderWithProviders({
      container: createContainer(i18nRepo, ADMIN_USER),
      initialEntries: ['/'],
    });
    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SHELL_SIDEBAR),
    ).toBeInTheDocument();
    // Rendered in both AppSidebar (desktop) and MobileTopbar (mobile).
    expect(
      screen.getAllByTestId(RecompilerrTestTags.LANGUAGE_SELECTOR_TRIGGER).length,
    ).toBeGreaterThanOrEqual(2);
  });
});
