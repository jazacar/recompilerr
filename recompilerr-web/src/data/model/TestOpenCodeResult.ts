import type { AiProviderId } from './AiProviderId';
import type { AiTransportMode } from './AiTransportMode';

export interface TestOpenCodeResult {
  ok: boolean;
  latency_ms: number;
  message: string;
  cli_detected: boolean;
  provider?: AiProviderId;
  transport?: AiTransportMode;
}
