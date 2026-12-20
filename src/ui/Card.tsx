import type { HTMLAttributes, ReactNode } from 'react';
import styles from './primitives.module.css';

export interface CardProps extends HTMLAttributes<HTMLElement> {
  as?: 'article' | 'div' | 'section';
  children?: ReactNode;
}

export function Card({ as = 'section', className, ...props }: CardProps) {
  const Component = as;
  return <Component {...props} className={[styles.card, className].filter(Boolean).join(' ')} />;
}
