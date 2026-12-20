import { useEffect, useRef, type KeyboardEvent as ReactKeyboardEvent } from 'react';
import { entryNeedsHydration, useAppStore } from '../../store';

/* 折叠态外高是不变量，不是估算值：正文区固定 150px，整卡固定 310px。 */
export const SOCIAL_COLLAPSED_BODY_HEIGHT = 150;
export const SOCIAL_COLLAPSED_CARD_HEIGHT = 310;
export const SOCIAL_COLLAPSED_ROW_HEIGHT = SOCIAL_COLLAPSED_CARD_HEIGHT + 12;

/** 「仅本地」徽标判据：仅在已连接远端同步服务、该源已绑定远端、且当前条目尚未被远端收录时为真。 */
export function isEntryLocalOnly(
  syncConnected: boolean,
  feedRemoteId: number | null | undefined,
  entryRemoteId: number | null | undefined,
): boolean {
  return syncConnected && feedRemoteId != null && entryRemoteId == null;
}

/** 播放器激活时，卡片上的 Space 让给 App 的全局播放切换；卡内真实交互控件
 *  仍由 App 的 isInteractiveSpaceTarget 让路清单排除。 */
export function activePlayerOwnsSpace(e: ReactKeyboardEvent): boolean {
  return e.key === ' ' && useAppStore.getState().player.isActive;
}

/** 虚拟滚动下，卡片挂载或水合条件重新成立时触发幂等正文水合。 */
export function useLazyHydrate(id: string): React.RefObject<HTMLDivElement | null> {
  const ref = useRef<HTMLDivElement | null>(null);
  const needsHydration = useAppStore((s) => entryNeedsHydration(s, id));
  useEffect(() => {
    if (!needsHydration) return;
    useAppStore.getState().ensureArticleContent(id);
  }, [id, needsHydration]);
  return ref;
}
