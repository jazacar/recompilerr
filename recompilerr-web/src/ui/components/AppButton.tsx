import type { ButtonHTMLAttributes, ReactNode } from 'react';
import type { AppButtonSize } from './AppButtonSize';
import type { AppButtonVariant } from './AppButtonVariant';
import { AppIcon } from './AppIcon';
import type { IconName } from './IconName';

export function AppButton({
  variant = 'primary',
  size = 'md',
  fullWidth = false,
  iconOnly = false,
  loading = false,
  icon,
  iconSize,
  children,
  className = '',
  type = 'button',
  disabled,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: AppButtonVariant;
  size?: AppButtonSize;
  fullWidth?: boolean;
  iconOnly?: boolean;
  loading?: boolean;
  icon?: IconName;
  iconSize?: string;
  children?: ReactNode;
}) {
  const classes = [
    'app-btn',
    `app-btn--${variant}`,
    size === 'sm' ? 'app-btn--sm' : '',
    size === 'lg' ? 'app-btn--lg' : '',
    fullWidth ? 'app-btn--full' : '',
    iconOnly ? 'app-btn--icon' : '',
    loading ? 'app-btn--loading' : '',
    // The spinner takes the place of the icon, or covers the text without changing the width
    loading && !icon ? 'app-btn--loading-over' : '',
    className,
  ]
    .filter(Boolean)
    .join(' ');

  const resolvedIconSize = iconSize ?? (size === 'sm' ? '14px' : size === 'lg' ? '18px' : '16px');

  return (
    <button
      type={type}
      className={classes}
      disabled={disabled || loading}
      aria-busy={loading || undefined}
      {...rest}
    >
      {loading ? (
        <AppIcon name="loader" size={resolvedIconSize} className="app-btn__spinner" />
      ) : icon ? (
        <AppIcon name={icon} size={resolvedIconSize} />
      ) : null}
      {children}
    </button>
  );
}
