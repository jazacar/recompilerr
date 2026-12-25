import { Navigate, useLocation } from 'react-router-dom';
import { MainRoute } from './MainRoute';

/** Sends the old address of the cloud settings to the storage tab. */
export function CloudSettingsRedirect() {
  const { pathname, search } = useLocation();
  // The provider returns here with ?code=..., which is only valid with the URI it was asked for
  const state = { oauthRedirectUri: `${window.location.origin}${pathname}` };
  return <Navigate to={{ pathname: MainRoute.settingsTabPath('storage'), search }} state={state} replace />;
}
