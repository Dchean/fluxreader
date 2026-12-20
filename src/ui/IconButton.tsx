import { Button, type ButtonProps } from './Button';
import styles from './controls.module.css';

type AccessibleName =
  | { 'aria-label': string; title?: string }
  | { title: string; 'aria-label'?: string };

export type IconButtonProps = Omit<ButtonProps, 'aria-label' | 'title'> & AccessibleName;

export function IconButton({ className, title, 'aria-label': ariaLabel, variant = 'ghost', ...props }: IconButtonProps) {
  return <Button {...props} title={title} aria-label={ariaLabel ?? title} variant={variant}
    className={[styles.iconButton, className].filter(Boolean).join(' ')} />;
}
