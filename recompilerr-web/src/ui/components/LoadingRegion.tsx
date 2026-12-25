import type { CSSProperties, ReactNode } from 'react';

/** Announces that a region is loading and hides its skeleton from screen readers. */
export function LoadingRegion({
  label,
  className,
  style,
  testId,
  children,
}: {
  label: string;
  className?: string;
  style?: CSSProperties;
  testId?: string;
  children: ReactNode;
}) {
  return (
    <div aria-busy="true" data-testid={testId}>
      <span className="visually-hidden" role="status">
        {label}
      </span>
      <div
        className={`loading-region ${className ?? ''}`.trim()}
        style={style}
        aria-hidden="true"
      >
        {children}
      </div>
    </div>
  );
}
