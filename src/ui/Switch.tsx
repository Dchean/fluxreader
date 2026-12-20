import { useState, type ButtonHTMLAttributes, type Ref } from 'react';
import { useSettingRowLabel } from './settingRowContext';
import styles from './controls.module.css';

export interface SwitchProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'onChange' | 'role'> {
  checked?: boolean;
  defaultChecked?: boolean;
  onCheckedChange?: (checked: boolean) => void;
  size?: 'sm' | 'md';
  ref?: Ref<HTMLButtonElement>;
}

export function Switch({
  checked,
  defaultChecked = false,
  onCheckedChange,
  size = 'md',
  className,
  onClick,
  ref,
  'aria-label': ariaLabel,
  'aria-labelledby': ariaLabelledBy,
  ...props
}: SwitchProps) {
  const [internalChecked, setInternalChecked] = useState(defaultChecked);
  const settingLabel = useSettingRowLabel();
  const active = checked ?? internalChecked;
  const resolvedAriaLabel = ariaLabel ?? (ariaLabelledBy ? undefined : settingLabel ?? undefined);

  return (
    <button
      {...props}
      ref={ref}
      type="button"
      role="switch"
      aria-checked={active}
      aria-label={resolvedAriaLabel}
      aria-labelledby={ariaLabelledBy}
      data-size={size}
      className={[styles.switchControl, className].filter(Boolean).join(' ')}
      onClick={(event) => {
        onClick?.(event);
        if (event.defaultPrevented) return;
        if (checked === undefined) setInternalChecked(!active);
        onCheckedChange?.(!active);
      }}
    >
      <span className={styles.switchThumb} aria-hidden="true" />
    </button>
  );
}
