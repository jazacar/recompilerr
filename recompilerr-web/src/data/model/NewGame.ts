import type { Game } from './Game';

export interface NewGame extends Game {
  /** Why its console can be wrong, in English. */
  console_warning?: string | null;
}
