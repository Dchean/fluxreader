import { useId, type HTMLAttributes, type ReactNode } from 'react';
import styles from './primitives.module.css';

export interface TooltipProps extends Omit<HTMLAttributes<HTMLSpanElement>, 'content'> {
  content: ReactNode;
  children: ReactNode;
}

export function Tooltip({ content, children, className, ...props }: TooltipProps) {
  const id = useId();
  return (
    <span {...props} className={[styles.tooltip, className].filter(Boolean).join(' ')}
      aria-describedby={id} tabIndex={props.tabIndex ?? 0}>
      {children}
      <span className={styles.tooltipContent} id={id} role="tooltip">{content}</span>
    </span>
  );
}
