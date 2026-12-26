import type { CloudOAuthMode } from './CloudOAuthMode';
import type { CloudProviderId } from './CloudProviderId';

export interface CloudOAuthExchangeRequest {
  provider_id?: CloudProviderId;
  mode?: CloudOAuthMode;
  code?: string;
  handoff_token?: string;
  state?: string;
  redirect_uri?: string;
}
