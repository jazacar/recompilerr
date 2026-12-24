import { useI18n } from '../../../../i18n/useI18n';
import { AppIcon } from '../../../components/AppIcon';

export function MobileBottomNav({
  isAdmin,
  activeSection,
  onNavigateLibrary,
  onNavigateSettings,
  onNavigateUsers,
}: {
  isAdmin: boolean;
  activeSection: 'library' | 'settings' | 'users';
  onNavigateLibrary: () => void;
  onNavigateSettings: () => void;
  onNavigateUsers: () => void;
}) {
  const { t } = useI18n();

  return (
    <nav
      className="mobile-bottom-nav"
      data-cols={isAdmin ? 3 : 2}
      aria-label={t('main_shell_mobile_nav_aria')}
    >
      <button
        type="button"
        className="mobile-nav-btn"
        aria-current={activeSection === 'library' ? 'page' : undefined}
        onClick={onNavigateLibrary}
      >
        <AppIcon name="library" size="20px" />
        <span>{t('main_shell_nav_library')}</span>
      </button>
      <button
        type="button"
        className="mobile-nav-btn"
        aria-current={activeSection === 'settings' ? 'page' : undefined}
        onClick={onNavigateSettings}
      >
        <AppIcon name="settings" size="20px" />
        <span>{t('main_shell_nav_settings')}</span>
      </button>
      {isAdmin ? (
        <button
          type="button"
          className="mobile-nav-btn"
          aria-current={activeSection === 'users' ? 'page' : undefined}
          onClick={onNavigateUsers}
        >
          <AppIcon name="users" size="20px" />
          <span>{t('main_shell_nav_users')}</span>
        </button>
      ) : null}
    </nav>
  );
}
