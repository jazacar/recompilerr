import type { ConsoleDetection } from '../../../data/model/ConsoleDetection';

/** What the server says about the console of the picked file. */
export interface ConsoleCheck {
  checking: boolean;
  /** Null without a file, or if the server cannot detect consoles. */
  detection: ConsoleDetection | null;
}
