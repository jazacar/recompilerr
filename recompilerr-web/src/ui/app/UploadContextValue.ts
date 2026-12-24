import type { ActiveUploadState } from '../../data/model/ActiveUploadState';
import type { Game } from '../../data/model/Game';

export interface UploadContextValue {
  modalOpen: boolean;
  activeUpload: ActiveUploadState | null;
  openModal: () => void;
  closeModal: () => void;
  minimizeUpload: () => void;
  expandUpload: () => void;
  startUpload: (params: {
    file: File;
    consoleId: string;
    gameName: string;
    autoRecompile: boolean;
  }) => Promise<void>;
  pauseUpload: () => void;
  resumeUpload: () => void;
  cancelUpload: () => Promise<void>;
  notifyGameImported: (game: Game) => void;
  subscribeUploadCompleted: (listener: (game: Game) => void) => () => void;
}
