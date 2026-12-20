import { useId, type ReactNode } from 'react';
import styles from './primitives.module.css';

export interface EmptyStateProps {
  title: string;
  description?: string;
  action?: ReactNode;
  icon?: ReactNode;
  className?: string;
  'data-testid'?: string;
}

export function EmptyState({ title, description, action, icon, className, ...props }: EmptyStateProps) {
  const titleId = useId();
  return (
    <section {...props} className={[styles.emptyState, className].filter(Boolean).join(' ')} aria-labelledby={titleId}>
      {icon && <span className={styles.emptyIcon} aria-hidden="true">{icon}</span>}
      <h2 id={titleId}>{title}</h2>
      {description && <p>{description}</p>}
      {action && <div className={styles.emptyAction}>{action}</div>}
    </section>
  );
}
