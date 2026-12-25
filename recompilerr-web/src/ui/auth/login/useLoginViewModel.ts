import { useCallback, useState } from 'react';
import { ApiError } from '../../../data/remote/ApiError';
import { useAppContainer } from '../../../di/useAppContainer';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { FormatHelper } from '../../../util/FormatHelper';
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
  const { lang, t } = useI18n();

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
      const msg =
        err instanceof ApiError && err.status === 401
          ? t('auth_login_error_invalid')
          : err instanceof ApiError && err.status === 429
            ? err.retryAfterSeconds
              ? t('auth_login_error_throttled', {
                  wait: FormatHelper.formatWait(err.retryAfterSeconds, lang),
                })
              : t('auth_login_error_throttled_no_wait')
            : err instanceof ApiError && err.message
              ? err.message
              : t('auth_login_error_invalid');
      setState((prev) => ({ ...prev, isSubmitting: false, errorMessage: msg }));
    }
  }, [authRepository, completeAuth, lang, onSuccess, showToast, state, t]);

  return {
    state,
    setUsername,
    setPassword,
    setRemember,
    toggleShowPassword,
    submitLogin: () => run('login', 'submit', submitLogin),
  };
}
