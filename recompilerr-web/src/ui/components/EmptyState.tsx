import type { ReactNode } from 'react';
import { AppIcon } from './AppIcon';
import type { IconName } from './IconName';

export function EmptyState({
  icon,
  title,
  description,
  action,
  testId,
}: {
  icon: IconName;
  title: string;
  description: string;
  action?: ReactNode;
  testId?: string;
}) {
  return (
    <section className="empty-state" data-testid={testId}>
      <div className="empty-state__icon">
        <AppIcon name={icon} size="28px" />
      </div>
      <h2 className="t-h2">{title}</h2>
      <p className="empty-state__desc">{description}</p>
      {action}
    </section>
  );
}
