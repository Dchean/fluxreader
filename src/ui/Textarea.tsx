import type { Ref, TextareaHTMLAttributes } from 'react';
import styles from './controls.module.css';

export interface TextareaProps extends TextareaHTMLAttributes<HTMLTextAreaElement> {
  invalid?: boolean;
  ref?: Ref<HTMLTextAreaElement>;
}

export function Textarea({ invalid, className, rows = 4, ref, ...props }: TextareaProps) {
  return <textarea {...props} ref={ref} rows={rows} aria-invalid={invalid || props['aria-invalid']}
    className={[styles.input, styles.textarea, className].filter(Boolean).join(' ')} />;
}
