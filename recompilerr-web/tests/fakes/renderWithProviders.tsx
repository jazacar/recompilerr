import type { ReactNode } from 'react';
import { render } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import { RequestActivity } from '../../src/data/remote/RequestActivity';
import { AppContainerContext } from '../../src/di/AppContainerContext';
import type { AppContainerType } from '../../src/di/AppContainerType';
import { I18nProvider } from '../../src/i18n/I18nContext';
import { CloudExportsProvider } from '../../src/ui/app/CloudExportsProvider';
import { CloudImportsProvider } from '../../src/ui/app/CloudImportsProvider';
import { SessionProvider } from '../../src/ui/app/SessionProvider';
import { UploadProvider } from '../../src/ui/app/UploadProvider';
import { ToastProvider } from '../../src/ui/components/ToastProvider';
import { ToastRegion } from '../../src/ui/components/ToastRegion';
import { AppRouter } from '../../src/ui/main/route/AppRouter';
import { RecompilerrTheme } from '../../src/ui/theme/RecompilerrTheme';
import { FakeApiTokenRepository } from './FakeApiTokenRepository';
import { FakeI18nRepository } from './FakeI18nRepository';

export function renderWithProviders({
  container,
  initialEntries = ['/'],
  lang = 'en',
  ui,
}: {
  /** Without an activity, the global loading bar never shows. */
  container: Omit<AppContainerType, 'requestActivity' | 'apiTokenRepository' | 'i18nRepository'> &
    Partial<AppContainerType>;
  initialEntries?: string[];
  lang?: LanguageCode;
  ui?: ReactNode;
}) {
  const fullContainer: AppContainerType = {
    requestActivity: new RequestActivity(),
    apiTokenRepository: new FakeApiTokenRepository(),
    i18nRepository: new FakeI18nRepository(),
    ...container,
  };
  return render(
    <AppContainerContext.Provider value={fullContainer}>
      <RecompilerrTheme>
        <I18nProvider initialLang={lang}>
          <ToastProvider>
            <SessionProvider>
              <UploadProvider>
                <CloudImportsProvider>
                  <CloudExportsProvider>
                    <MemoryRouter initialEntries={initialEntries}>
                      {ui ?? <AppRouter />}
                      <ToastRegion />
                    </MemoryRouter>
                  </CloudExportsProvider>
                </CloudImportsProvider>
              </UploadProvider>
            </SessionProvider>
          </ToastProvider>
        </I18nProvider>
      </RecompilerrTheme>
    </AppContainerContext.Provider>,
  );
}
