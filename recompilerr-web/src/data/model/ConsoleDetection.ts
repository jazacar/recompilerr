import type { DetectionConfidence } from './DetectionConfidence';
import type { DetectionSignal } from './DetectionSignal';

export interface ConsoleDetection {
  /** It can be a console that is not enabled yet. Null if the user has to choose. */
  console_id: string | null;
  confidence: DetectionConfidence;
  signals: DetectionSignal[];
  alternatives: string[];
  /** Extension of a game of a console that the server does not know. */
  unsupported_format: string | null;
  /** False only if every file is certainly something else, such as a document. */
  has_game: boolean;
}
