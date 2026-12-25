import type { IconName } from '../ui/components/IconName';

export const ConsoleVisualMap: Record<
  string,
  { icon: IconName; accent: string; accentText: string; soft: string; labelKey: string }
> = {
  switch: {
    icon: 'switch',
    accent: 'var(--console-switch)',
    accentText: 'var(--console-switch-text)',
    soft: 'var(--console-switch-soft)',
    labelKey: 'common_console_switch',
  },
  switch2: {
    icon: 'switch2',
    accent: 'var(--console-switch2)',
    accentText: 'var(--console-switch2-text)',
    soft: 'var(--console-switch2-soft)',
    labelKey: 'common_console_switch2',
  },
  n64: {
    icon: 'n64',
    accent: 'var(--console-n64)',
    accentText: 'var(--console-n64)',
    soft: 'var(--console-n64-soft)',
    labelKey: 'common_console_n64',
  },
  xbox360: {
    icon: 'xbox360',
    accent: 'var(--console-xbox360)',
    accentText: 'var(--console-xbox360)',
    soft: 'var(--console-xbox360-soft)',
    labelKey: 'common_console_xbox360',
  },
};
