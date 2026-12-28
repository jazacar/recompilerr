import type { ServerStatus } from '../../../../data/model/ServerStatus';
import type { User } from '../../../../data/model/User';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';
import { BrandLogo } from '../../../components/BrandLogo';
import { LanguageSelector } from '../../../components/LanguageSelector';
import { PopoverMenu } from '../../../components/PopoverMenu';
import type { PopoverMenuItem } from '../../../components/PopoverMenuItem';
import { ServerStatusPill } from './ServerStatusPill';

export function AppSidebar({
  user,
  isAdmin,
  serverStatus,
  activeSection,
  onNavigateLibrary,
  onNavigateSettings,
  onNavigateUsers,
  onLogout,
}: {
  user: User;
  isAdmin: boolean;
  serverStatus: ServerStatus | null;
  activeSection: 'library' | 'settings' | 'users';
  onNavigateLibrary: () => void;
  onNavigateSettings: () => void;
  onNavigateUsers: () => void;
  onLogout: () => void;
}) {
  const { t } = useI18n();

  const accountMenuItems: PopoverMenuItem[] = [
    {
      id: 'account',
      label: t('main_settings_tab_account'),
      icon: 'user',
      onSelect: onNavigateSettings,
    },
    {
      id: 'sign-out',
      label: t('main_shell_sign_out'),
      icon: 'logout',
      danger: true,
      separatorBefore: true,
      onSelect: onLogout,
    },
  ];

  return (
    <aside
      className="app-sidebar"
      aria-label={t('main_shell_primary_nav_aria')}
      data-testid={RecompilerrTestTags.MAIN_SHELL_SIDEBAR}
    >
      <div className="sidebar-brand">
        <button
          type="button"
          className="app-btn app-btn--ghost"
          style={{ padding: 0, minHeight: 'auto' }}
          aria-label={t('common_app_name')}
          onClick={onNavigateLibrary}
        >
          <BrandLogo height={34} className="sidebar-brand__logo" />
        </button>
      </div>

      <nav className="sidebar-nav">
        <button
          type="button"
          className="sidebar-nav__item"
          aria-current={activeSection === 'library' ? 'page' : undefined}
          data-testid={RecompilerrTestTags.MAIN_SHELL_NAV_LIBRARY}
          onClick={onNavigateLibrary}
        >
          <AppIcon name="library" size="18px" />
          <span>{t('main_shell_nav_library')}</span>
        </button>
        <button
          type="button"
          className="sidebar-nav__item"
          aria-current={activeSection === 'settings' ? 'page' : undefined}
          data-testid={RecompilerrTestTags.MAIN_SHELL_NAV_SETTINGS}
          onClick={onNavigateSettings}
        >
          <AppIcon name="settings" size="18px" />
          <span>{t('main_shell_nav_settings')}</span>
        </button>
        {isAdmin ? (
          <button
            type="button"
            className="sidebar-nav__item"
            aria-current={activeSection === 'users' ? 'page' : undefined}
            data-testid={RecompilerrTestTags.MAIN_SHELL_NAV_USERS}
            onClick={onNavigateUsers}
          >
            <AppIcon name="users" size="18px" />
            <span>{t('main_shell_nav_users')}</span>
          </button>
        ) : null}
      </nav>

      <div className="sidebar-footer">
        <div className="sidebar-lang-row">
          <LanguageSelector />
        </div>
        <ServerStatusPill serverStatus={serverStatus} isAdmin={isAdmin} />

        <div style={{ position: 'relative' }}>
          <PopoverMenu
            items={accountMenuItems}
            triggerClassName="profile-btn"
            triggerAriaLabel={t('main_shell_account_menu_aria')}
            triggerTestId={RecompilerrTestTags.MAIN_SHELL_ACCOUNT_TRIGGER}
            triggerContent={
              <>
                <span className="avatar-circle">{user.initials}</span>
                <div className="od-field od-fill" style={{ '--od-gap': '1px' } as React.CSSProperties}>
                  <span className="t-title od-truncate" style={{ fontSize: '0.875rem' }}>
                    {user.display_name}
                  </span>
                  <span className="od-row" style={{ '--od-gap': '6px' } as React.CSSProperties}>
                    <span className={`role-tag ${isAdmin ? '' : 'role-tag--user'}`}>
                      {isAdmin ? t('common_role_admin') : t('common_role_user')}
                    </span>
                  </span>
                </div>
                <AppIcon name="chevronDown" size="15px" />
              </>
            }
          />
        </div>
      </div>
    </aside>
  );
}
