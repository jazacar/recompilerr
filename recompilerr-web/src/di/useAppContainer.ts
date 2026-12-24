import { useContext } from 'react';
import type { AppContainerType } from './AppContainerType';
import { AppContainerContext } from './AppContainerContext';

export function useAppContainer(): AppContainerType {
  return useContext(AppContainerContext);
}
