import { useCallback, useState } from 'react';
import { useAppContainer } from '../../../di/useAppContainer';
import { useErrorMessage } from '../../../i18n/useErrorMessage';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { usePendingActions } from '../../app/usePendingActions';
import { useSession } from '../../app/useSession';
import { useToast } from '../../components/useToast';
import type { SetupState } from './SetupState';

const TAG = 'useSetupViewModel';

export function useSetupViewModel(onSuccess: () => void) {
  const { authRepository } = useAppContainer();
  const { completeAuth } = useSession();
  const { showToast } = useToast();
  const { run } = usePendingActions();
  const { t } = useI18n();
  const errorMessage = useErrorMessage();

  const [state, setState] = useState<SetupState>({
    step: 1,
    username: '',
    displayName: '',
    password: '',
    confirmPassword: '',
    opencodeToken: '',
    passwordMismatch: false,
    isSubmitting: false,
    errorMessage: null,
  });

  const setUsername = useCallback((username: string) => {
    setState((prev) => ({ ...prev, username, errorMessage: null }));
  }, []);

  const setDisplayName = useCallback((displayName: string) => {
    setState((prev) => ({ ...prev, displayName }));
  }, []);

  const setPassword = useCallback((password: string) => {
    setState((prev) => ({
      ...prev,
      password,
      passwordMismatch: false,
      errorMessage: null,
    }));
  }, []);

  const setConfirmPassword = useCallback((confirmPassword: string) => {
    setState((prev) => ({
      ...prev,
      confirmPassword,
      passwordMismatch: false,
      errorMessage: null,
    }));
  }, []);

  const setOpenCodeToken = useCallback((opencodeToken: string) => {
    setState((prev) => ({ ...prev, opencodeToken, errorMessage: null }));
  }, []);

  const proceedToStep2 = useCallback(() => {
    if (state.password !== state.confirmPassword) {
      AppLogger.debug(TAG, 'proceedToStep2 - passwords do not match');
      setState((prev) => ({ ...prev, passwordMismatch: true }));
      return false;
    }
    AppLogger.debug(TAG, 'proceedToStep2 - advancing to OpenCode step');
    setState((prev) => ({ ...prev, step: 2, passwordMismatch: false, errorMessage: null }));
    return true;
  }, [state.password, state.confirmPassword]);

  const backToStep1 = useCallback(() => {
    AppLogger.debug(TAG, 'backToStep1 - returning to admin account step');
    setState((prev) => ({ ...prev, step: 1, errorMessage: null }));
  }, []);

  const submitSetup = useCallback(
    async (includeToken: boolean) => {
      AppLogger.debug(TAG, `submitSetup - submitting username=${state.username}`);
      setState((prev) => ({ ...prev, isSubmitting: true, errorMessage: null }));
      try {
        const session = await authRepository.setup({
          username: state.username.trim(),
          display_name: state.displayName.trim() || undefined,
          password: state.password,
          opencode_token: includeToken ? state.opencodeToken.trim() || undefined : undefined,
        });
        await completeAuth(session.user);
        showToast(t('auth_setup_toast_success'), 'success');
        onSuccess();
      } catch (err) {
        AppLogger.error(TAG, 'submitSetup - failed', err);
        const msg = errorMessage(err, 'auth_setup_error_failed');
        setState((prev) => ({ ...prev, isSubmitting: false, errorMessage: msg }));
      }
    },
    [authRepository, completeAuth, errorMessage, onSuccess, showToast, state, t],
  );

  return {
    state,
    setUsername,
    setDisplayName,
    setPassword,
    setConfirmPassword,
    setOpenCodeToken,
    proceedToStep2,
    backToStep1,
    submitSetup: (includeToken: boolean) =>
      run('setup', 'submit', () => submitSetup(includeToken)),
  };
}
