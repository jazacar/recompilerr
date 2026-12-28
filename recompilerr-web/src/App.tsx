import { BrowserRouter } from 'react-router-dom';
import { AppContainerContext } from './di/AppContainerContext';
import { appContainer } from './di/appContainer';
import { I18nProvider } from './i18n/I18nContext';
import { CloudImportsProvider } from './ui/app/CloudImportsProvider';
import { SessionProvider } from './ui/app/SessionProvider';
import { UploadProvider } from './ui/app/UploadProvider';
import { ToastProvider } from './ui/components/ToastProvider';
import { ToastRegion } from './ui/components/ToastRegion';
import { AppRouter } from './ui/main/route/AppRouter';
import { RecompilerrTheme } from './ui/theme/RecompilerrTheme';

export function App() {
  return (
    <AppContainerContext.Provider value={appContainer}>
      <RecompilerrTheme>
        <I18nProvider>
          <ToastProvider>
            <SessionProvider>
              <UploadProvider>
                <CloudImportsProvider>
                  <BrowserRouter>
                    <AppRouter />
                    <ToastRegion />
                  </BrowserRouter>
                </CloudImportsProvider>
              </UploadProvider>
            </SessionProvider>
          </ToastProvider>
        </I18nProvider>
      </RecompilerrTheme>
    </AppContainerContext.Provider>
  );
}
