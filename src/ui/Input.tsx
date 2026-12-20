import type { InputHTMLAttributes, Ref } from 'react';
import styles from './controls.module.css';

export interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
  invalid?: boolean;
  ref?: Ref<HTMLInputElement>;
}

export function Input({ invalid, className, type = 'text', ref, ...props }: InputProps) {
  return <input {...props} ref={ref} type={type} aria-invalid={invalid || props['aria-invalid']}
    className={[styles.input, className].filter(Boolean).join(' ')} />;
}
