import { AppLogger } from '../../../util/AppLogger';
import { RecompilerrTestTags } from '../../../util/RecompilerrTestTags';
import { useSession } from '../../app/useSession';
import { LanguageSelector } from '../../components/LanguageSelector';
import { LoginBrandPane } from './components/LoginBrandPane';
import { LoginFormCard } from './components/LoginFormCard';
import { useLoginViewModel } from './useLoginViewModel';

const TAG = 'LoginScreen';

export function LoginScreen({ onLoginSuccess }: { onLoginSuccess: () => void }) {
  AppLogger.trace(TAG, 'LoginScreen - rendering login screen');
  const { state: sessionState } = useSession();
  const vm = useLoginViewModel(onLoginSuccess);

  return (
    <main className="auth-screen" data-testid={RecompilerrTestTags.AUTH_LOGIN_SCREEN}>
      <div className="auth-lang-switcher">
        <LanguageSelector />
      </div>
      <LoginBrandPane version={sessionState.version} />
      <LoginFormCard
        version={sessionState.version}
        username={vm.state.username}
        password={vm.state.password}
        remember={vm.state.remember}
        showPassword={vm.state.showPassword}
        isSubmitting={vm.state.isSubmitting}
        errorMessage={vm.state.errorMessage}
        onUsernameChange={vm.setUsername}
        onPasswordChange={vm.setPassword}
        onRememberChange={vm.setRemember}
        onToggleShowPassword={vm.toggleShowPassword}
        onSubmit={() => void vm.submitLogin()}
      />
    </main>
  );
}
