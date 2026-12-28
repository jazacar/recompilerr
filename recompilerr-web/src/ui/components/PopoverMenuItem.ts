import type { IconName } from './IconName';

export interface PopoverMenuItem {
  id: string;
  label: string;
  icon?: IconName;
  danger?: boolean;
  active?: boolean;
  disabled?: boolean;
  separatorBefore?: boolean;
  testId?: string;
  onSelect: () => void;
}
