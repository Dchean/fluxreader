import type { HTMLAttributes, ReactNode } from 'react';
import styles from './primitives.module.css';

export type BadgeVariant = 'local' | 'info' | 'warning' | 'danger' | 'success' | 'neutral';

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {
  variant?: BadgeVariant;
  children: ReactNode;
}

export function Badge({ variant = 'neutral', className, children, ...props }: BadgeProps) {
  return <span {...props} data-variant={variant} className={[styles.badge, className].filter(Boolean).join(' ')}>{children}</span>;
}
