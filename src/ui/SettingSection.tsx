import type { HTMLAttributes, ReactNode } from 'react';
import styles from './primitives.module.css';

export interface SettingSectionProps extends HTMLAttributes<HTMLElement> {
  title: string;
  description?: ReactNode;
  children: ReactNode;
}

export function SettingSection({ title, description, className, children, ...props }: SettingSectionProps) {
  return (
    <section {...props} className={[styles.settingSection, className].filter(Boolean).join(' ')} aria-label={props['aria-label'] ?? title}>
      <header className={styles.settingHeader}>
        <h2>{title}</h2>
        {description && <p>{description}</p>}
      </header>
      <div className={styles.settingSectionBody}>{children}</div>
    </section>
  );
}
