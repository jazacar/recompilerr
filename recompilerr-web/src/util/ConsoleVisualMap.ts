import type { IconName } from '../ui/components/IconName';

export const ConsoleVisualMap: Record<
  string,
  { icon: IconName; accent: string; accentText: string }
> = {
  switch: {
    icon: 'switch',
    accent: 'var(--console-switch)',
    accentText: 'var(--console-switch-text)',
  },
  n64: {
    icon: 'n64',
    accent: 'var(--console-n64)',
    accentText: 'var(--console-n64)',
  },
  xbox360: {
    icon: 'xbox360',
    accent: 'var(--console-xbox360)',
    accentText: 'var(--console-xbox360)',
  },
};
