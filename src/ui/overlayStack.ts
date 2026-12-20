export const OVERLAY_LAYER = {
  PLAYER_FULL: 60,
  LIGHTBOX: 65,
  MODAL: 70,
  MODAL_CHILD: 75,
  DROPDOWN: 100,
  CONFIRM: 110,
  CONTEXT_MENU: 120,
  CLOSE_ASK: 125,
  RESTORE_LOCK: 140,
} as const;

type Overlay = {
  close: () => void;
  layerPriority: number;
  escapeClosable: boolean;
};

const overlays: Overlay[] = [];

function handleKeyDown(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.isComposing || event.keyCode === 229) return;
  let top: Overlay | undefined;
  for (const overlay of overlays) {
    if (!top || overlay.layerPriority >= top.layerPriority) top = overlay;
  }
  if (!top) return;
  event.preventDefault();
  event.stopPropagation();
  if (top.escapeClosable) {
    top.close();
  }
}

export function registerOverlay(
  close: () => void,
  layerPriority: number,
  options?: { escapeClosable?: boolean },
) {
  const overlay: Overlay = {
    close,
    layerPriority,
    escapeClosable: options?.escapeClosable ?? true,
  };
  overlays.push(overlay);
  if (overlays.length === 1) window.addEventListener('keydown', handleKeyDown, true);
  return () => {
    const index = overlays.lastIndexOf(overlay);
    if (index < 0) return;
    overlays.splice(index, 1);
    if (overlays.length === 0) window.removeEventListener('keydown', handleKeyDown, true);
  };
}

export function hasOpenOverlay(): boolean {
  return overlays.length > 0;
}
