import type { Game } from '../data/model/Game';

/** The game is not a failure: its build is ready, but the server could not upload it yet. */
export function isWaitingForUpload(game: Game): boolean {
  return game.status === 'failed' && Boolean(game.pending_uploads?.length);
}
