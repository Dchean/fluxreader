import { useEffect, useId, useRef, type HTMLAttributes, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useFocusTrap } from '../components/useFocusTrap';
import { OVERLAY_LAYER, registerOverlay } from './overlayStack';
import styles from './primitives.module.css';

export type ModalLayer = 'modal' | 'modalChild' | 'closeAsk' | 'confirm' | 'restoreLock';

const LAYER_PRIORITY: Record<ModalLayer, number> = {
  modal: OVERLAY_LAYER.MODAL,
  modalChild: OVERLAY_LAYER.MODAL_CHILD,
  closeAsk: OVERLAY_LAYER.CLOSE_ASK,
  confirm: OVERLAY_LAYER.CONFIRM,
  restoreLock: OVERLAY_LAYER.RESTORE_LOCK,
};

export interface ModalProps extends Omit<HTMLAttributes<HTMLDivElement>, 'title'> {
  open: boolean;
  onClose: () => void;
  title?: ReactNode;
  ariaLabel?: string;
  headless?: boolean;
  layer?: ModalLayer;
  closeOnBackdrop?: boolean;
  closeOnEscape?: boolean;
  closeLabel?: string;
  width?: number | string;
  contentClassName?: string;
  backdropClassName?: string;
  keepMounted?: boolean;
  'data-testid'?: string;
}

export function Modal({
  open,
  onClose,
  title,
  ariaLabel,
  headless = false,
  layer = 'modal',
  children,
  closeOnBackdrop = true,
  closeOnEscape = true,
  closeLabel = 'Close dialog',
  width,
  className,
  contentClassName,
  backdropClassName,
  keepMounted = false,
  style,
  onKeyDown,
  ...props
}: ModalProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  const mouseDownInsideRef = useRef(false);
  const titleId = useId();
  const onCloseRef = useRef(onClose);
  const trap = useFocusTrap(open, panelRef);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    mouseDownInsideRef.current = false;
  }, [open]);

  useEffect(() => {
    if (!open) return undefined;
    return registerOverlay(() => onCloseRef.current(), LAYER_PRIORITY[layer], {
      escapeClosable: closeOnEscape,
    });
  }, [open, layer, closeOnEscape]);

  if (!open && !keepMounted) return null;

  const hasVisibleTitle = !headless && title !== undefined && title !== null;
  const resolvedAriaLabel = ariaLabel ?? (headless && typeof title === 'string' ? title : undefined);
  const resolvedAriaLabelledBy = !resolvedAriaLabel && hasVisibleTitle ? titleId : undefined;
  const panelStyle = width !== undefined ? { ...style, width } : style;
  const panelClasses = [headless ? styles.modalHeadless : styles.modal, className, contentClassName]
    .filter(Boolean)
    .join(' ');

  return createPortal(
    <div
      className={[styles.modalBackdrop, backdropClassName].filter(Boolean).join(' ')}
      data-layer={layer}
      data-open={open ? 'true' : 'false'}
      data-overlay-open={open ? 'true' : undefined}
      data-testid={props['data-testid'] ? `${props['data-testid']}-backdrop` : undefined}
      inert={!open || undefined}
      onMouseDown={(event) => {
        mouseDownInsideRef.current = event.target !== event.currentTarget;
      }}
      onClick={(event) => {
        const startedInside = mouseDownInsideRef.current;
        mouseDownInsideRef.current = false;
        if (closeOnBackdrop && !startedInside && event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        {...props}
        ref={panelRef}
        className={panelClasses}
        style={panelStyle}
        role="dialog"
        aria-modal="true"
        aria-label={resolvedAriaLabel}
        aria-labelledby={resolvedAriaLabelledBy}
        tabIndex={-1}
        onClickCapture={() => {
          mouseDownInsideRef.current = false;
        }}
        onKeyDown={(event) => {
          trap.onTrapKeyDown(event);
          onKeyDown?.(event);
        }}
      >
        {headless ? (
          children
        ) : (
          <>
            <header className={styles.modalHeader}>
              <h2 id={titleId}>{title}</h2>
              <button
                type="button"
                className={styles.modalClose}
                aria-label={closeLabel}
                onClick={onClose}
              >
                ×
              </button>
            </header>
            <div className={styles.modalBody}>{children}</div>
          </>
        )}
      </div>
    </div>,
    document.body,
  );
}
