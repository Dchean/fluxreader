import type { ButtonHTMLAttributes } from 'react';
import { IconLoader } from './icons';
import styles from './controls.module.css';

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: 'primary' | 'secondary' | 'ghost' | 'danger';
  size?: 'sm' | 'md';
  loading?: boolean;
}

export function Button({ variant = 'secondary', size = 'md', loading = false, disabled, className, children, type = 'button', ...props }: ButtonProps) {
  return (
    <button {...props} type={type} className={[styles.button, className].filter(Boolean).join(' ')}
      data-variant={variant} data-size={size} disabled={disabled || loading} aria-busy={loading || undefined}>
      {loading && <IconLoader className={styles.spinner} size={16} />}
      {children}
    </button>
  );
}
