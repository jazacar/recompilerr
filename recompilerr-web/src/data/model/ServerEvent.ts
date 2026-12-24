import type { Game } from './Game';
import type { ServerStatus } from './ServerStatus';

export type ServerEvent =
  | { type: 'game_updated'; payload: Game }
  | { type: 'game_deleted'; payload: { id: string } }
  | { type: 'server_status'; payload: ServerStatus };
