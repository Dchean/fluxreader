import type { InputHTMLAttributes, Ref } from 'react';
import styles from './controls.module.css';

export interface SliderProps extends Omit<InputHTMLAttributes<HTMLInputElement>, 'type' | 'value' | 'defaultValue'> {
  value?: number;
  defaultValue?: number;
  onValueChange?: (value: number) => void;
  ref?: Ref<HTMLInputElement>;
}

export function Slider({ className, onChange, onValueChange, ref, min = 0, max = 100, step = 1, ...props }: SliderProps) {
  return <input {...props} ref={ref} type="range" min={min} max={max} step={step}
    className={[styles.slider, className].filter(Boolean).join(' ')} onChange={event => {
      onChange?.(event);
      if (!event.defaultPrevented) onValueChange?.(event.currentTarget.valueAsNumber);
    }} />;
}
