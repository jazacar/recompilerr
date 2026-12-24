import { useContext } from 'react';
import type { UploadContextValue } from './UploadContextValue';
import { uploadReactContext } from './uploadReactContext';

export function useUpload(): UploadContextValue {
  return useContext(uploadReactContext);
}
