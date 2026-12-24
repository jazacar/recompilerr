import type { ToastTone } from './ToastTone';

export interface ToastItem {
  id: string;
  message: string;
  tone: ToastTone;
}
