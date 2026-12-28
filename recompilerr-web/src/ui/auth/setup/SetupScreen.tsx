import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { RecompilerrTestTags } from '../../../util/RecompilerrTestTags';
import { AppIcon } from '../../components/AppIcon';
import { BrandLogo } from '../../components/BrandLogo';
import { LanguageSelector } from '../../components/LanguageSelector';
import { SetupStepAdminForm } from './components/SetupStepAdminForm';
import { SetupStepIndicator } from './components/SetupStepIndicator';
import { SetupStepOpenCodeForm } from './components/SetupStepOpenCodeForm';
import { useSetupViewModel } from './useSetupViewModel';

const TAG = 'SetupScreen';

export function SetupScreen({ onSetupComplete }: { onSetupComplete: () => void }) {
  AppLogger.trace(TAG, 'SetupScreen - rendering initial setup wizard');
  const { t } = useI18n();
  const vm = useSetupViewModel(onSetupComplete);

  return (
    <main
      className="auth-screen auth-screen--centered"
      data-testid={RecompilerrTestTags.AUTH_SETUP_SCREEN}
    >
      <div className="auth-lang-switcher">
        <LanguageSelector />
      </div>
      <section className="auth-card setup-card">
        <div
          className="od-stack"
          style={{ '--od-gap': '12px', alignItems: 'center', textAlign: 'center' } as React.CSSProperties}
        >
          <BrandLogo height={38} />
          <h1 className="t-h1">{t('auth_setup_title')}</h1>
          <p className="t-caption" style={{ maxWidth: '44ch' }}>
            {t('auth_setup_subtitle')}
          </p>
        </div>

        <SetupStepIndicator step={vm.state.step} />

        {vm.state.errorMessage ? (
          <div
            className="info-banner info-banner--error"
            role="alert"
            style={{ padding: '10px 12px', fontSize: '0.8125rem' }}
            data-testid={RecompilerrTestTags.AUTH_SETUP_ERROR_BANNER}
          >
            <span className="od-row">
              <AppIcon name="alertCircle" size="16px" />
              <span>{vm.state.errorMessage}</span>
            </span>
          </div>
        ) : null}

        {vm.state.step === 1 ? (
          <SetupStepAdminForm
            username={vm.state.username}
            displayName={vm.state.displayName}
            password={vm.state.password}
            confirmPassword={vm.state.confirmPassword}
            passwordMismatch={vm.state.passwordMismatch}
            onUsernameChange={vm.setUsername}
            onDisplayNameChange={vm.setDisplayName}
            onPasswordChange={vm.setPassword}
            onConfirmPasswordChange={vm.setConfirmPassword}
            onNext={vm.proceedToStep2}
          />
        ) : (
          <SetupStepOpenCodeForm
            opencodeToken={vm.state.opencodeToken}
            isSubmitting={vm.state.isSubmitting}
            onTokenChange={vm.setOpenCodeToken}
            onBack={vm.backToStep1}
            onSkip={() => void vm.submitSetup(false)}
            onFinish={() => void vm.submitSetup(true)}
          />
        )}
      </section>
    </main>
  );
}
