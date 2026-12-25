import type { AiProviderId } from './AiProviderId';
import type { AiTransportMode } from './AiTransportMode';

export interface AiConfig {
  provider: AiProviderId;
  transport: AiTransportMode;
  model: string;
  connected: boolean;
  api_key_masked?: string | null;
  api_key_set: boolean;
  provider_keys_set?: Record<string, boolean>;
  provider_models?: Record<string, string>;
}
