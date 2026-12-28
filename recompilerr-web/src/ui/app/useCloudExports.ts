import { useContext } from 'react';
import type { CloudExportsContextValue } from './CloudExportsContextValue';
import { cloudExportsReactContext } from './cloudExportsReactContext';

export function useCloudExports(): CloudExportsContextValue {
  return useContext(cloudExportsReactContext);
}
