import type { CloudProviderId } from './CloudProviderId';

export interface CloudProviderInfo {
  id: CloudProviderId;
  name: string;
  short_name: string;
  enabled: boolean;
  future: boolean;
  connected: boolean;
  account_email?: string | null;
  supports_primary_storage: boolean;
  supports_direct_transfer: boolean;
}
