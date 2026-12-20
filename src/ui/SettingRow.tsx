import { useId, type HTMLAttributes, type ReactNode } from 'react';
import { SettingRowLabelContext } from './settingRowContext';
import styles from './primitives.module.css';

export interface SettingRowProps extends Omit<HTMLAttributes<HTMLDivElement>, 'title'> {
  title: string;
  description?: ReactNode;
  htmlFor?: string;
  control?: ReactNode;
}

export function SettingRow({ title, description, htmlFor, control, className, children, ...props }: SettingRowProps) {
  const titleId = useId();
  return (
    <div
      {...props}
      role="group"
      aria-labelledby={titleId}
      data-setting-row="true"
      className={[styles.settingRow, className].filter(Boolean).join(' ')}
    >
      <div className={styles.settingCopy}>
        {htmlFor ? (
          <label id={titleId} className={styles.settingTitle} htmlFor={htmlFor}>{title}</label>
        ) : (
          <span id={titleId} className={styles.settingTitle}>{title}</span>
        )}
        {description && <span className={styles.settingDescription}>{description}</span>}
      </div>
      <div className={styles.settingControl}>
        <SettingRowLabelContext.Provider value={title}>
          {control ?? children}
        </SettingRowLabelContext.Provider>
      </div>
    </div>
  );
}
