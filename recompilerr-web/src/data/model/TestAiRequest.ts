import type { AiProviderId } from './AiProviderId';
import type { AiTransportMode } from './AiTransportMode';

export interface TestAiRequest {
  provider?: AiProviderId;
  transport?: AiTransportMode;
  api_key?: string;
  model?: string;
  persist?: boolean;
}
