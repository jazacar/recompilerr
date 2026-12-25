import type { AiProviderId } from './AiProviderId';
import type { AiTransportMode } from './AiTransportMode';

export interface AiModelsResponse {
  provider: AiProviderId;
  transport: AiTransportMode;
  models: string[];
  current_model: string;
  source: string;
}
