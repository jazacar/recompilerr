import { Outlet, useLocation, useNavigate } from 'react-router-dom';
import { AppLogger } from '../../../util/AppLogger';
import { useSession } from '../../app/useSession';
import { useUpload } from '../../app/useUpload';
import { AuthRoute } from '../../auth/route/AuthRoute';
import { MainRoute } from '../route/MainRoute';
import { AppSidebar } from './components/AppSidebar';
import { CloudImportsWidget } from './components/CloudImportsWidget';
import { MobileBottomNav } from './components/MobileBottomNav';
import { MobileTopbar } from './components/MobileTopbar';
import { TopLoadingBar } from './components/TopLoadingBar';
import { UploadFloatingWidget } from './components/UploadFloatingWidget';
import { UploadRomModal } from './components/UploadRomModal';

const TAG = 'AppShell';

export function AppShell() {
  AppLogger.trace(TAG, 'AppShell - rendering authenticated shell');
  const { state, isAdmin, logout } = useSession();
  const { openModal } = useUpload();
  const location = useLocation();
  const navigate = useNavigate();

  const user = state.currentUser;
  if (!user) return null;

  const isUsersTab = location.pathname === '/settings/users';
  const isSettings = location.pathname.startsWith('/settings') && !isUsersTab;
  const activeSection: 'library' | 'settings' | 'users' = isUsersTab
    ? 'users'
    : isSettings
      ? 'settings'
      : 'library';

  const handleLogout = () => {
    logout();
    navigate(AuthRoute.Login, { replace: true });
  };

  return (
    <>
      <TopLoadingBar />
      <MobileTopbar
        user={user}
        isAdmin={isAdmin}
        onNavigateLibrary={() => navigate(MainRoute.Library)}
        onNavigateAccount={() => navigate(MainRoute.settingsTabPath('account'))}
        onOpenUpload={openModal}
      />

      <div className="app-shell">
        <AppSidebar
          user={user}
          isAdmin={isAdmin}
          serverStatus={state.serverStatus}
          activeSection={activeSection}
          onNavigateLibrary={() => navigate(MainRoute.Library)}
          onNavigateSettings={() => navigate(MainRoute.settingsTabPath('account'))}
          onNavigateUsers={() => navigate(MainRoute.settingsTabPath('users'))}
          onLogout={handleLogout}
        />

        <main className="app-main">
          <Outlet />
        </main>
      </div>

      <MobileBottomNav
        isAdmin={isAdmin}
        activeSection={activeSection}
        onNavigateLibrary={() => navigate(MainRoute.Library)}
        onNavigateSettings={() => navigate(MainRoute.settingsTabPath('account'))}
        onNavigateUsers={() => navigate(MainRoute.settingsTabPath('users'))}
      />

      {isAdmin ? (
        <>
          <UploadRomModal />
          <div className="floating-widgets">
            <CloudImportsWidget />
            <UploadFloatingWidget />
          </div>
        </>
      ) : null}
    </>
  );
}
