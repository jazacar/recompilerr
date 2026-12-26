import type { BuildMetrics } from '../../../data/model/BuildMetrics';
import type { Game } from '../../../data/model/Game';

export interface GameDetailState {
  isLoading: boolean;
  game: Game | null;
  buildMetrics: BuildMetrics | null;
  errorMessage: string | null;
  logsExpanded: boolean;
  logsErrorsOnly: boolean;
  editModalOpen: boolean;
  isSavingEdit: boolean;
  isFetchingOnlineCover: boolean;
  deleteConfirmOpen: boolean;
  isDeleting: boolean;
  cancelBuildConfirmOpen: boolean;
  isCancellingBuild: boolean;
  needsUserAiSetup: boolean;
}
