import type { ToastItem } from './ToastItem';
import type { ToastTone } from './ToastTone';

export interface ToastContextValue {
  toasts: ToastItem[];
  showToast: (message: string, tone?: ToastTone) => void;
  dismissToast: (id: string) => void;
}
