import { createContext } from 'react';
import type { ToastContextValue } from './ToastContextValue';

export const toastReactContext = createContext<ToastContextValue>({
  toasts: [],
  showToast: () => undefined,
  dismissToast: () => undefined,
});
