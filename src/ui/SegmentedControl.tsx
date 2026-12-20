import { useRef, type HTMLAttributes, type KeyboardEvent, type ReactNode } from 'react';
import styles from './controls.module.css';

export interface SegmentedOption<Value extends string> {
  value: Value;
  label: ReactNode;
  disabled?: boolean;
}

export interface SegmentedControlProps<Value extends string> extends Omit<HTMLAttributes<HTMLDivElement>, 'onChange'> {
  options: readonly SegmentedOption<Value>[];
  value: Value;
  onValueChange: (value: Value) => void;
  disabled?: boolean;
}

export function SegmentedControl<Value extends string>({ options, value, onValueChange, disabled = false, className, onKeyDown, ...props }: SegmentedControlProps<Value>) {
  const groupRef = useRef<HTMLDivElement>(null);
  const enabled = options.filter(option => !option.disabled);
  const tabValue = enabled.find(option => option.value === value)?.value ?? enabled[0]?.value;
  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    onKeyDown?.(event);
    if (event.defaultPrevented || disabled || event.altKey || event.ctrlKey || event.metaKey) return;
    const direction = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[event.key];
    if (direction === undefined && event.key !== 'Home' && event.key !== 'End') return;
    if (direction === undefined) {
      const buttons = Array.from(groupRef.current?.querySelectorAll<HTMLButtonElement>('button:not([disabled])') ?? []);
      if (!buttons.length) return;
      const next = event.key === 'Home' ? 0 : buttons.length - 1;
      event.preventDefault();
      buttons[next].focus({ preventScroll: true });
      onValueChange(enabled[next].value);
      return;
    }
    const buttons = Array.from(groupRef.current?.querySelectorAll<HTMLButtonElement>('button:not([disabled])') ?? []);
    if (!buttons.length) return;
    const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const next = (current + direction + buttons.length) % buttons.length;
    event.preventDefault();
    buttons[next].focus({ preventScroll: true });
    onValueChange(enabled[next].value);
  };
  return (
    <div {...props} ref={groupRef} role="radiogroup" aria-disabled={disabled || undefined}
      className={[styles.segmented, className].filter(Boolean).join(' ')} onKeyDown={handleKeyDown}>
      {options.map(option => <button key={option.value} type="button" role="radio"
        aria-checked={option.value === value} disabled={disabled || option.disabled}
        tabIndex={!disabled && option.value === tabValue ? 0 : -1}
        className={styles.segment} onClick={() => onValueChange(option.value)}>{option.label}</button>)}
    </div>
  );
}
