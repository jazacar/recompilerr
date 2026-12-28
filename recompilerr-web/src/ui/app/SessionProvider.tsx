import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { ServerEvent } from '../../data/model/ServerEvent';
import type { User } from '../../data/model/User';
import { useAppContainer } from '../../di/useAppContainer';
import { AppLogger } from '../../util/AppLogger';
import { sessionReactContext } from './sessionReactContext';
import type { SessionState } from './SessionState';

const TAG = 'SessionProvider';

export function SessionProvider({ children }: { children: ReactNode }) {
  const { authRepository, gameRepository, settingsRepository } = useAppContainer();
  const [state, setState] = useState<SessionState>({
    isLoading: true,
    needsSetup: false,
    version: `v${__APP_VERSION__}`,
    currentUser: null,
    serverStatus: null,
    cloudStatus: null,
  });

  const eventListenersRef = useRef<Set<(event: ServerEvent) => void>>(new Set());

  const refreshServerStatus = useCallback(async () => {
    try {
      const [serverStatus, cloudStatus] = await Promise.all([
        settingsRepository.getServerStatus(),
        settingsRepository.getCloudStatus().catch(() => null),
      ]);
      setState((prev) => ({
        ...prev,
        serverStatus,
        cloudStatus: cloudStatus ?? prev.cloudStatus,
      }));
    } catch (err) {
      AppLogger.warn(TAG, `refreshServerStatus - failed: ${String(err)}`);
    }
  }, [settingsRepository]);

  const completeAuth = useCallback(
    async (user: User) => {
      AppLogger.debug(TAG, `completeAuth - signed in username=${user.username} role=${user.role}`);
      setState((prev) => ({
        ...prev,
        needsSetup: false,
        currentUser: user,
        isLoading: false,
      }));
      await refreshServerStatus();
    },
    [refreshServerStatus],
  );

  const logout = useCallback(() => {
    AppLogger.debug(TAG, 'logout - clearing authenticated user');
    authRepository.logout();
    setState((prev) => ({
      ...prev,
      currentUser: null,
      serverStatus: null,
      cloudStatus: null,
    }));
  }, [authRepository]);

  useEffect(() => {
    let active = true;
    const bootstrap = async () => {
      AppLogger.debug(TAG, 'bootstrap - checking server auth status');
      try {
        const status = await authRepository.getStatus();
        if (!active) return;

        if (status.needs_setup) {
          authRepository.logout();
          setState({
            isLoading: false,
            needsSetup: true,
            version: status.version || `v${__APP_VERSION__}`,
            currentUser: null,
            serverStatus: null,
            cloudStatus: null,
          });
          return;
        }

        const token = authRepository.getToken();
        if (!token) {
          setState({
            isLoading: false,
            needsSetup: false,
            version: status.version || `v${__APP_VERSION__}`,
            currentUser: null,
            serverStatus: null,
            cloudStatus: null,
          });
          return;
        }

        try {
          const user = await authRepository.getMe();
          if (!active) return;
          let serverStatus = null;
          let cloudStatus = null;
          try {
            [serverStatus, cloudStatus] = await Promise.all([
              settingsRepository.getServerStatus(),
              settingsRepository.getCloudStatus().catch(() => null),
            ]);
          } catch (err) {
            AppLogger.warn(TAG, `bootstrap - getServerStatus failed: ${String(err)}`);
          }
          if (!active) return;
          setState({
            isLoading: false,
            needsSetup: false,
            version: status.version || `v${__APP_VERSION__}`,
            currentUser: user,
            serverStatus,
            cloudStatus,
          });
        } catch (err) {
          AppLogger.warn(TAG, `bootstrap - stored token invalid: ${String(err)}`);
          authRepository.logout();
          if (!active) return;
          setState({
            isLoading: false,
            needsSetup: false,
            version: status.version || `v${__APP_VERSION__}`,
            currentUser: null,
            serverStatus: null,
            cloudStatus: null,
          });
        }
      } catch (err) {
        AppLogger.error(TAG, 'bootstrap - failed to reach /api/v1/auth/status', err);
        if (!active) return;
        setState((prev) => ({ ...prev, isLoading: false }));
      }
    };

    void bootstrap();
    return () => {
      active = false;
    };
  }, [authRepository, settingsRepository]);

  useEffect(() => {
    return authRepository.onUnauthorized(() => {
      setState((prev) => ({
        ...prev,
        currentUser: null,
        serverStatus: null,
      }));
    });
  }, [authRepository]);

  useEffect(() => {
    if (!state.currentUser) return undefined;
    AppLogger.debug(TAG, 'useEffect - subscribing to SSE server events');
    let knownStorage: string | null = null;
    const reloadCloudStatus = () => {
      settingsRepository
        .getCloudStatus({ background: true })
        .then((cloudStatus) => setState((prev) => ({ ...prev, cloudStatus })))
        .catch((err) => AppLogger.warn(TAG, `getCloudStatus - failed: ${String(err)}`));
    };
    return gameRepository.subscribeEvents((event) => {
      if (event.type === 'server_status') {
        const { storage_backend, active_cloud_provider, storage_id, cloud_connected } = event.payload;
        setState((prev) => ({ ...prev, serverStatus: event.payload }));
        const storage = `${storage_backend}:${active_cloud_provider}:${storage_id}:${cloud_connected}`;
        if (knownStorage !== null && knownStorage !== storage) {
          reloadCloudStatus();
        }
        knownStorage = storage;
      } else if (event.type === 'reconnected') {
        // The server status is the first event of every connection
        reloadCloudStatus();
      }
      eventListenersRef.current.forEach((listener) => listener(event));
    });
  }, [state.currentUser, gameRepository, settingsRepository]);

  const subscribeEvents = useCallback((listener: (event: ServerEvent) => void) => {
    eventListenersRef.current.add(listener);
    return () => {
      eventListenersRef.current.delete(listener);
    };
  }, []);

  const value = useMemo(
    () => ({
      state,
      isAdmin: state.currentUser?.role === 'ADMIN',
      completeAuth,
      logout,
      refreshServerStatus,
      subscribeEvents,
    }),
    [state, completeAuth, logout, refreshServerStatus, subscribeEvents],
  );

  return <sessionReactContext.Provider value={value}>{children}</sessionReactContext.Provider>;
}
