import {
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';
import { OVERLAY_LAYER, registerOverlay } from './overlayStack';
import { useSettingRowLabel } from './settingRowContext';
import styles from './controls.module.css';

export interface DropdownOption {
  value: string;
  label: string;
  icon?: ReactNode;
  disabled?: boolean;
}

export interface DropdownProps {
  options: readonly DropdownOption[];
  value: string;
  onChange: (value: string) => void;
  width?: number | string;
  ariaLabel?: string;
  disabled?: boolean;
  className?: string;
  'data-testid'?: string;
}

function findNextEnabledIndex(
  options: readonly DropdownOption[],
  startIndex: number,
  direction: 1 | -1,
): number {
  const len = options.length;
  if (len === 0) return -1;
  for (let step = 1; step <= len; step++) {
    const idx = (startIndex + direction * step + len) % len;
    if (!options[idx]?.disabled) return idx;
  }
  return -1;
}

function findEdgeEnabledIndex(options: readonly DropdownOption[], fromEnd: boolean): number {
  if (fromEnd) {
    for (let i = options.length - 1; i >= 0; i--) {
      if (!options[i]?.disabled) return i;
    }
    return -1;
  }
  for (let i = 0; i < options.length; i++) {
    if (!options[i]?.disabled) return i;
  }
  return -1;
}

export function Dropdown({
  options,
  value,
  onChange,
  width = 160,
  ariaLabel,
  disabled = false,
  className,
  'data-testid': dataTestId,
}: DropdownProps) {
  const [open, setOpen] = useState(false);
  const [menuStyle, setMenuStyle] = useState<CSSProperties>({});
  const triggerRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const menuId = useId();
  const settingLabel = useSettingRowLabel();
  const [activeIndex, setActiveIndex] = useState(-1);

  useEffect(() => {
    if (!open) return;
    const el = menuRef.current;
    if (!el) return;
    const raf = requestAnimationFrame(() => {
      el.dataset.open = 'true';
    });
    return () => cancelAnimationFrame(raf);
  }, [open]);

  const updatePosition = useCallback(() => {
    const el = triggerRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const estHeight = Math.min(240, options.length * 32 + 10);
    const spaceBelow = window.innerHeight - rect.bottom;
    const spaceAbove = rect.top;
    const openUp = spaceBelow < estHeight && (spaceAbove >= estHeight || spaceAbove > spaceBelow);
    const left = Math.max(8, Math.min(rect.left, window.innerWidth - rect.width - 8));
    if (menuRef.current) {
      if (openUp) menuRef.current.dataset.dropUp = 'true';
      else delete menuRef.current.dataset.dropUp;
    }
    setMenuStyle(
      openUp
        ? {
            position: 'fixed',
            left,
            width: rect.width,
            minWidth: rect.width,
            bottom: Math.max(8, window.innerHeight - rect.top + 4),
            top: 'auto',
          }
        : {
            position: 'fixed',
            left,
            width: rect.width,
            minWidth: rect.width,
            top: rect.bottom + 4,
            bottom: 'auto',
          },
    );
  }, [options.length]);

  useEffect(() => {
    if (!open) return;
    updatePosition();
    const unregister = registerOverlay(() => setOpen(false), OVERLAY_LAYER.DROPDOWN);
    const onDocClick = (event: MouseEvent) => {
      const target = event.target as Node;
      if (triggerRef.current?.contains(target) || menuRef.current?.contains(target)) return;
      setOpen(false);
    };
    const onFocus = (event: FocusEvent) => {
      const target = event.target as Node;
      if (!triggerRef.current?.contains(target) && !menuRef.current?.contains(target)) {
        setOpen(false);
      }
    };
    const onReflow = () => updatePosition();
    window.addEventListener('click', onDocClick, true);
    document.addEventListener('focusin', onFocus);
    window.addEventListener('scroll', onReflow, true);
    window.addEventListener('resize', onReflow);
    return () => {
      unregister();
      window.removeEventListener('click', onDocClick, true);
      document.removeEventListener('focusin', onFocus);
      window.removeEventListener('scroll', onReflow, true);
      window.removeEventListener('resize', onReflow);
    };
  }, [open, updatePosition]);

  const current = options.find((opt) => opt.value === value) ?? options[0];
  const rawSelectedIndex = options.findIndex((opt) => opt.value === current?.value);
  const initialActiveIndex =
    rawSelectedIndex >= 0 && !options[rawSelectedIndex]?.disabled
      ? rawSelectedIndex
      : findEdgeEnabledIndex(options, false);

  const activeOptionId =
    open && activeIndex >= 0 && activeIndex < options.length && !options[activeIndex]?.disabled
      ? `${menuId}-option-${activeIndex}`
      : undefined;

  useEffect(() => {
    if (!activeOptionId) return;
    document.getElementById(activeOptionId)?.scrollIntoView({ block: 'nearest' });
  }, [activeOptionId]);

  const resolvedLabel = ariaLabel ?? settingLabel ?? current?.label;

  const onTriggerKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    if (event.key === 'Tab') {
      setOpen(false);
      return;
    }
    if (open && (event.key === 'Home' || event.key === 'End')) {
      event.preventDefault();
      const target = findEdgeEnabledIndex(options, event.key === 'End');
      if (target >= 0) setActiveIndex(target);
      return;
    }
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp' || event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      if (options.length === 0) return;
      if (!open) {
        if (initialActiveIndex < 0) return;
        setActiveIndex(initialActiveIndex);
        setOpen(true);
        return;
      }
      if (event.key === 'ArrowDown') {
        const next = findNextEnabledIndex(options, activeIndex < 0 ? -1 : activeIndex, 1);
        if (next >= 0) setActiveIndex(next);
      } else if (event.key === 'ArrowUp') {
        const prev = findNextEnabledIndex(options, activeIndex < 0 ? 0 : activeIndex, -1);
        if (prev >= 0) setActiveIndex(prev);
      } else {
        const opt = options[activeIndex];
        if (opt && !opt.disabled) {
          onChange(opt.value);
          setOpen(false);
        }
      }
    }
  };

  return (
    <div
      className={[styles.dropdown, className].filter(Boolean).join(' ')}
      data-open={open ? 'true' : undefined}
      data-disabled={disabled ? 'true' : undefined}
      data-testid={dataTestId}
      ref={triggerRef}
      style={{ width }}
    >
      <div
        className={styles.dropdownTrigger}
        role="combobox"
        tabIndex={disabled ? -1 : 0}
        aria-disabled={disabled ? 'true' : undefined}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        aria-activedescendant={activeOptionId}
        aria-label={resolvedLabel}
        onKeyDown={onTriggerKeyDown}
        onClick={() => {
          if (disabled) return;
          setOpen((prev) => {
            if (!prev) setActiveIndex(initialActiveIndex);
            return !prev;
          });
        }}
      >
        <span className={styles.dropdownLabel} data-dropdown-label="true">
          {current?.label}
        </span>
        <svg className={styles.dropdownChevron} viewBox="0 0 24 24" aria-hidden="true">
          <polyline points="6 9 12 15 18 9" />
        </svg>
      </div>
      {open &&
        createPortal(
          <div
            id={menuId}
            className={styles.dropdownMenu}
            data-dropdown-menu="true"
            data-overlay-open="true"
            style={menuStyle}
            ref={menuRef}
            role="listbox"
            aria-label={resolvedLabel}
          >
            {options.map((opt, index) => {
              const selected = opt.value === value;
              const kbActive = index === activeIndex && !opt.disabled;
              return (
                <div
                  key={opt.value}
                  id={`${menuId}-option-${index}`}
                  className={styles.dropdownOption}
                  role="option"
                  aria-selected={selected}
                  aria-disabled={opt.disabled ? 'true' : undefined}
                  data-active={selected ? 'true' : undefined}
                  data-kb-active={kbActive ? 'true' : undefined}
                  onMouseEnter={() => {
                    if (!opt.disabled) setActiveIndex(index);
                  }}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => {
                    if (opt.disabled) return;
                    onChange(opt.value);
                    setOpen(false);
                  }}
                >
                  <div className={styles.dropdownOptionLabel}>
                    {opt.icon}
                    <span>{opt.label}</span>
                  </div>
                  <svg className={styles.dropdownOptionCheck} viewBox="0 0 24 24" aria-hidden="true">
                    <polyline points="20 6 9 17 4 12" />
                  </svg>
                </div>
              );
            })}
          </div>,
          document.body,
        )}
    </div>
  );
}
