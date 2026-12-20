import { useEffect, useLayoutEffect, useRef, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { Button } from './Button';
import { OVERLAY_LAYER, registerOverlay } from './overlayStack';
import styles from './primitives.module.css';

export type ContextMenuItem =
  | {
      kind?: 'item';
      id: string;
      label: ReactNode;
      icon?: ReactNode;
      disabled?: boolean;
      destructive?: boolean;
      onSelect: () => void;
    }
  | {
      kind: 'separator';
      id: string;
    };

export interface ContextMenuProps {
  open: boolean;
  x: number;
  y: number;
  items: readonly ContextMenuItem[];
  onClose: () => void;
  sessionKey?: number;
  ariaLabel?: string;
  className?: string;
  'data-testid'?: string;
}

export function ContextMenu({
  open,
  x,
  y,
  items,
  onClose,
  sessionKey,
  ariaLabel = 'Actions',
  className,
  ...props
}: ContextMenuProps) {
  const menuRef = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);

  useLayoutEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  /* 仅更新坐标夹取，不抢焦点，避免异步 items 更新把用户键盘焦点扯回第一项 */
  useLayoutEffect(() => {
    if (!open || !menuRef.current) return;
    const menu = menuRef.current;
    const left = Math.max(0, Math.min(x, window.innerWidth - menu.offsetWidth));
    const top = Math.max(0, Math.min(y, window.innerHeight - menu.offsetHeight));
    menu.style.left = `${left}px`;
    menu.style.top = `${top}px`;
  }, [open, x, y, items]);

  /* 焦点初始化/归还与外部收起仅绑定 open 生命周期 */
  useEffect(() => {
    if (!open) return undefined;
    const menu = menuRef.current;
    if (!menu) return undefined;
    const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    menu.querySelector<HTMLButtonElement>('button[role="menuitem"]:not([disabled])')?.focus({
      preventScroll: true,
    });
    const unregister = registerOverlay(() => onCloseRef.current(), OVERLAY_LAYER.CONTEXT_MENU);
    const closeOnOutsideDown = (event: Event) => {
      if ('button' in event && (event as MouseEvent).button === 2) return;
      if (menu.contains(event.target as Node)) return;
      onCloseRef.current();
    };
    const closeOnViewportChange = () => {
      onCloseRef.current();
    };
    document.addEventListener('pointerdown', closeOnOutsideDown, true);
    document.addEventListener('mousedown', closeOnOutsideDown, true);
    window.addEventListener('scroll', closeOnViewportChange, true);
    window.addEventListener('resize', closeOnViewportChange);
    return () => {
      document.removeEventListener('pointerdown', closeOnOutsideDown, true);
      document.removeEventListener('mousedown', closeOnOutsideDown, true);
      window.removeEventListener('scroll', closeOnViewportChange, true);
      window.removeEventListener('resize', closeOnViewportChange);
      unregister();
      if (
        previousFocus &&
        previousFocus.isConnected &&
        !document.activeElement?.closest('[role="dialog"]')
      ) {
        previousFocus.focus({ preventScroll: true });
      }
    };
  }, [open, sessionKey]);

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (!event.ctrlKey && !event.metaKey && !event.altKey && /^[smjkSMJK]$/.test(event.key)) {
      event.stopPropagation();
      return;
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp' && event.key !== 'Home' && event.key !== 'End') {
      return;
    }
    const enabled = Array.from(
      menuRef.current?.querySelectorAll<HTMLButtonElement>('button[role="menuitem"]:not([disabled])') ?? [],
    );
    if (!enabled.length) return;
    event.preventDefault();
    if (event.key === 'Home') {
      enabled[0].focus({ preventScroll: true });
      return;
    }
    if (event.key === 'End') {
      enabled[enabled.length - 1].focus({ preventScroll: true });
      return;
    }
    const direction = event.key === 'ArrowDown' ? 1 : -1;
    const index = enabled.indexOf(document.activeElement as HTMLButtonElement);
    const next = (index + direction + enabled.length) % enabled.length;
    enabled[next].focus({ preventScroll: true });
  };

  if (!open) return null;

  return createPortal(
    <div
      {...props}
      ref={menuRef}
      role="menu"
      aria-label={ariaLabel}
      data-overlay-open="true"
      className={[styles.contextMenu, className].filter(Boolean).join(' ')}
      onKeyDown={handleKeyDown}
    >
      {items.map((item) => {
        if (item.kind === 'separator') {
          return <div key={item.id} role="separator" className={styles.menuSeparator} />;
        }
        return (
          <Button
            key={item.id}
            type="button"
            role="menuitem"
            variant="ghost"
            size="sm"
            disabled={item.disabled}
            aria-disabled={item.disabled ? 'true' : undefined}
            data-destructive={item.destructive ? 'true' : undefined}
            className={styles.menuItem}
            onKeyDown={(event) => {
              if (item.disabled) return;
              if (event.key === 'Enter' || event.key === ' ') {
                event.preventDefault();
                onClose();
                item.onSelect();
              }
            }}
            onClick={() => {
              if (item.disabled) return;
              onClose();
              item.onSelect();
            }}
          >
            {item.icon ? <span className={styles.menuItemIcon}>{item.icon}</span> : null}
            <span>{item.label}</span>
          </Button>
        );
      })}
    </div>,
    document.body,
  );
}
