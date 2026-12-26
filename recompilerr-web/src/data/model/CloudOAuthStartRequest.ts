import type { CloudOAuthMode } from './CloudOAuthMode';
import type { CloudProviderId } from './CloudProviderId';

export interface CloudOAuthStartRequest {
  provider_id?: CloudProviderId;
  mode?: CloudOAuthMode;
  client_id?: string;
  client_secret?: string;
  redirect_uri?: string;
  return_url?: string;
  handoff_mode?: 'popup' | 'redirect' | 'manual';
}
