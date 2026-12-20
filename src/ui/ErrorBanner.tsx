import type { HTMLAttributes, ReactNode } from 'react';
import styles from './primitives.module.css';

export interface ErrorBannerProps extends Omit<HTMLAttributes<HTMLDivElement>, 'title'> {
  title: ReactNode;
  description?: ReactNode;
  action?: ReactNode;
}

export function ErrorBanner({ title, description, action, className, children, ...props }: ErrorBannerProps) {
  return (
    <div {...props} className={[styles.errorBanner, className].filter(Boolean).join(' ')} role="alert">
      <strong>{title}</strong>
      {description && <p>{description}</p>}
      {children}
      {action && <div>{action}</div>}
    </div>
  );
}
