import type { ReactNode } from 'react';
import { render } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import { AppContainerContext } from '../../src/di/AppContainerContext';
import type { AppContainerType } from '../../src/di/AppContainerType';
import { I18nProvider } from '../../src/i18n/I18nContext';
import { SessionProvider } from '../../src/ui/app/SessionProvider';
import { UploadProvider } from '../../src/ui/app/UploadProvider';
import { ToastProvider } from '../../src/ui/components/ToastProvider';
import { ToastRegion } from '../../src/ui/components/ToastRegion';
import { AppRouter } from '../../src/ui/main/route/AppRouter';
import { RecompilerrTheme } from '../../src/ui/theme/RecompilerrTheme';

export function renderWithProviders({
  container,
  initialEntries = ['/'],
  lang = 'en',
  ui,
}: {
  container: AppContainerType;
  initialEntries?: string[];
  lang?: LanguageCode;
  ui?: ReactNode;
}) {
  return render(
    <AppContainerContext.Provider value={container}>
      <RecompilerrTheme>
        <I18nProvider initialLang={lang}>
          <ToastProvider>
            <SessionProvider>
              <UploadProvider>
                <MemoryRouter initialEntries={initialEntries}>
                  {ui ?? <AppRouter />}
                  <ToastRegion />
                </MemoryRouter>
              </UploadProvider>
            </SessionProvider>
          </ToastProvider>
        </I18nProvider>
      </RecompilerrTheme>
    </AppContainerContext.Provider>,
  );
}
