import { createContext } from 'react';
import type { UploadContextValue } from './UploadContextValue';

export const uploadReactContext = createContext<UploadContextValue>({
  modalOpen: false,
  activeUpload: null,
  openModal: () => undefined,
  closeModal: () => undefined,
  minimizeUpload: () => undefined,
  expandUpload: () => undefined,
  startUpload: async () => undefined,
  pauseUpload: () => undefined,
  resumeUpload: () => undefined,
  cancelUpload: async () => undefined,
  notifyGameImported: () => undefined,
  subscribeUploadCompleted: () => () => undefined,
});
