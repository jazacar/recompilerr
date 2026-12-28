import type { CloudProviderId } from './CloudProviderId';

export interface CloudProviderInfo {
  id: CloudProviderId;
  name: string;
  short_name: string;
  enabled: boolean;
  future: boolean;
  /** It is the active provider and it is connected. */
  connected: boolean;
  /** The server keeps a connection with it, also while another one is active. Older servers do not send it. */
  has_connection?: boolean;
  account_email?: string | null;
  supports_primary_storage: boolean;
  supports_direct_transfer: boolean;
}
