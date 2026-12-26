import type { AiConfig } from './AiConfig';
import type { AiConfigMode } from './AiConfigMode';

export interface UserAiSettingsResponse {
  mode: AiConfigMode;
  can_edit: boolean;
  configured: boolean;
  ai: AiConfig | null;
}
