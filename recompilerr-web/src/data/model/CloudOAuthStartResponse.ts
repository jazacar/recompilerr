import type { CloudOAuthMode } from './CloudOAuthMode';

export interface CloudOAuthStartResponse {
  auth_url: string;
  redirect_uri: string;
  state: string;
  mode?: CloudOAuthMode;
  broker_origin?: string | null;
}
