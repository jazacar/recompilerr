import type { AiProviderId } from './AiProviderId';
import type { AiTransportMode } from './AiTransportMode';

export interface UpdateUserAiRequest {
  provider?: AiProviderId;
  transport?: AiTransportMode;
  model?: string;
  api_key?: string;
}
