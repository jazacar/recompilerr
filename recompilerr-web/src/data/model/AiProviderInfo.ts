import type { AiProviderId } from './AiProviderId';
import type { AiTransportMode } from './AiTransportMode';

export interface AiProviderInfo {
  id: AiProviderId;
  name: string;
  supported_transports: AiTransportMode[];
  default_transport: AiTransportMode;
  default_model: string;
  cli_binary?: string | null;
  cli_detected: boolean;
  requires_api_key_in_api_mode: boolean;
  supports_usage_quota: boolean;
  has_subscription_tos_warning: boolean;
}
