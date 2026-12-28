import type { Game } from '../data/model/Game';
import { isWaitingForUpload } from './isWaitingForUpload';

/** The text for the status of a game, as its badge says it. */
export function statusLabelKey(game: Game) {
  return isWaitingForUpload(game)
    ? ('main_pending_upload_status' as const)
    : (`common_status_${game.status}` as const);
}
