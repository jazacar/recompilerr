import { useContext } from 'react';
import type { ToastContextValue } from './ToastContextValue';
import { toastReactContext } from './toastReactContext';

export function useToast(): ToastContextValue {
  return useContext(toastReactContext);
}
