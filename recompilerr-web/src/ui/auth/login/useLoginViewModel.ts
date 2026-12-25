import { useCallback, useState } from 'react';
import { useAppContainer } from '../../../di/useAppContainer';
import { useErrorMessage } from '../../../i18n/useErrorMessage';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { usePendingActions } from '../../app/usePendingActions';
import { useSession } from '../../app/useSession';
import { useToast } from '../../components/useToast';
import type { LoginState } from './LoginState';

const TAG = 'useLoginViewModel';

export function useLoginViewModel(onSuccess: () => void) {
  const { authRepository } = useAppContainer();
  const { completeAuth } = useSession();
  const { showToast } = useToast();
  const { run } = usePendingActions();
  const { t } = useI18n();
  const errorMessage = useErrorMessage();

  const [state, setState] = useState<LoginState>({
    username: '',
    password: '',
    remember: true,
    showPassword: false,
    isSubmitting: false,
    errorMessage: null,
  });

  const setUsername = useCallback((username: string) => {
    setState((prev) => ({ ...prev, username, errorMessage: null }));
  }, []);

  const setPassword = useCallback((password: string) => {
    setState((prev) => ({ ...prev, password, errorMessage: null }));
  }, []);

  const setRemember = useCallback((remember: boolean) => {
    setState((prev) => ({ ...prev, remember }));
  }, []);

  const toggleShowPassword = useCallback(() => {
    setState((prev) => ({ ...prev, showPassword: !prev.showPassword }));
  }, []);

  const submitLogin = useCallback(async () => {
    AppLogger.debug(TAG, `submitLogin - signing in username=${state.username.trim()}`);
    setState((prev) => ({ ...prev, isSubmitting: true, errorMessage: null }));
    try {
      const session = await authRepository.login({
        username: state.username.trim(),
        password: state.password,
        remember: state.remember,
      });
      await completeAuth(session.user);
      showToast(t('auth_login_toast_welcome', { name: session.user.display_name }), 'success');
      onSuccess();
    } catch (err) {
      AppLogger.warn(TAG, `submitLogin - authentication failed: ${String(err)}`);
      const msg = errorMessage(err);
      setState((prev) => ({ ...prev, isSubmitting: false, errorMessage: msg }));
    }
  }, [authRepository, completeAuth, errorMessage, onSuccess, showToast, state, t]);

  return {
    state,
    setUsername,
    setPassword,
    setRemember,
    toggleShowPassword,
    submitLogin: () => run('login', 'submit', submitLogin),
  };
}
