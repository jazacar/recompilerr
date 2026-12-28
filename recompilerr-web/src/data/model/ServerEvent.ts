import type { BuildMetrics } from './BuildMetrics';
import type { Game } from './Game';
import type { ServerStatus } from './ServerStatus';

export type ServerEvent =
  | { type: 'game_updated'; payload: Game }
  | { type: 'game_deleted'; payload: { id: string } }
  | { type: 'server_status'; payload: ServerStatus }
  | { type: 'build_metrics'; payload: BuildMetrics }
  /** From the web and not from the server: it is connected again, and events may have been lost. */
  | { type: 'reconnected' };
