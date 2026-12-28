import { useContext } from 'react';
import type { CloudImportsContextValue } from './CloudImportsContextValue';
import { cloudImportsReactContext } from './cloudImportsReactContext';

export function useCloudImports(): CloudImportsContextValue {
  return useContext(cloudImportsReactContext);
}
