import type { Game } from '../../../data/model/Game';

export interface GameDetailState {
  isLoading: boolean;
  game: Game | null;
  errorMessage: string | null;
  logsExpanded: boolean;
  logsErrorsOnly: boolean;
  editModalOpen: boolean;
  isSavingEdit: boolean;
  isFetchingOnlineCover: boolean;
  isRequestingBuild: boolean;
  isExportingCloud: boolean;
  exportingArtifactId: string | null;
  deleteConfirmOpen: boolean;
  isDeleting: boolean;
  cancelBuildConfirmOpen: boolean;
  isCancellingBuild: boolean;
}
