import { Navigate, Route, Routes, useNavigate } from 'react-router-dom';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { RecompilerrTestTags } from '../../../util/RecompilerrTestTags';
import { useSession } from '../../app/useSession';
import { LoginScreen } from '../../auth/login/LoginScreen';
import { AuthRoute } from '../../auth/route/AuthRoute';
import { SetupScreen } from '../../auth/setup/SetupScreen';
import { BrandLogo } from '../../components/BrandLogo';
import { ProgressBar } from '../../components/ProgressBar';
import { GameDetailScreen } from '../gameDetail/GameDetailScreen';
import { LibraryScreen } from '../library/LibraryScreen';
import { SettingsScreen } from '../settings/SettingsScreen';
import { AppShell } from '../shell/AppShell';
import { CloudSettingsRedirect } from './CloudSettingsRedirect';
import { MainRoute } from './MainRoute';

const TAG = 'AppRouter';

export function AppRouter() {
  AppLogger.trace(TAG, 'AppRouter - resolving routes');
  const { state } = useSession();
  const { t } = useI18n();
  const navigate = useNavigate();

  if (state.isLoading) {
    return (
      <main className="app-boot-screen" aria-busy="true">
        <div
          className="od-stack"
          style={{ '--od-gap': '14px', alignItems: 'center' } as React.CSSProperties}
        >
          <BrandLogo height={38} />
          <div
            className="loading-region"
            style={{ width: '160px' }}
            data-testid={RecompilerrTestTags.APP_BOOT_PROGRESS}
          >
            <ProgressBar value={0} indeterminate ariaLabel={t('common_loading')} />
          </div>
        </div>
      </main>
    );
  }

  if (state.needsSetup) {
    return (
      <Routes>
        <Route
          path={AuthRoute.Setup}
          element={<SetupScreen onSetupComplete={() => navigate(MainRoute.Library, { replace: true })} />}
        />
        <Route path="*" element={<Navigate to={AuthRoute.Setup} replace />} />
      </Routes>
    );
  }

  if (!state.currentUser) {
    return (
      <Routes>
        <Route
          path={AuthRoute.Login}
          element={<LoginScreen onLoginSuccess={() => navigate(MainRoute.Library, { replace: true })} />}
        />
        <Route path="*" element={<Navigate to={AuthRoute.Login} replace />} />
      </Routes>
    );
  }

  return (
    <Routes>
      <Route element={<AppShell />}>
        <Route path={MainRoute.Library} element={<LibraryScreen />} />
        <Route path={MainRoute.GameDetail} element={<GameDetailScreen />} />
        <Route path={MainRoute.Settings} element={<SettingsScreen />} />
        <Route path={MainRoute.LegacyCloudSettings} element={<CloudSettingsRedirect />} />
        <Route path={MainRoute.SettingsTab} element={<SettingsScreen />} />
      </Route>
      <Route path="*" element={<Navigate to={MainRoute.Library} replace />} />
    </Routes>
  );
}
