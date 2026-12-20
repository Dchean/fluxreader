import { LRUMap } from '../lib/lru';
import type { ArticleEntry } from '../types';
import { emptyArticlesCursor, QueryScope } from './queryScope';
import { appStore } from './storeRef';
import type { ArticlesCursorState } from './types';

/** 视图切换缓存容量上限（LRU，8 个「布局×视图×范围」组合键，先淘汰最旧）。 */
export const VIEW_ENTRIES_CACHE_MAX = 8;

/** 单键实体预算（1000 >= ARTICLES_PAGE_SIZE 500；尾部截断并保留记录游标）。 */
export const VIEW_ENTRIES_CACHE_ENTRY_BUDGET = 1000;

/** 视图缓存保留写入时的窗口起点与加载进度；返回窗口的深度不能用截断后的条目数重算。 */
export interface ViewEntriesSnapshot {
  entries: ArticleEntry[];
  cursor: ArticlesCursorState;
  exhausted: boolean;
  windowStart?: number;
}

let onViewCacheMutate: (() => void) | null = null;

/** 注册视图缓存变更通知（供乐观状态历史回收使用，保持无环依赖）。 */
export function registerViewCacheMutateHook(hook: () => void): void {
  onViewCacheMutate = hook;
}

export const viewEntriesCache: Map<string, ViewEntriesSnapshot> = new LRUMap<ViewEntriesSnapshot>(
  VIEW_ENTRIES_CACHE_MAX,
  { onMutate: () => onViewCacheMutate?.() },
);

/** 视图缓存共用同一条目预算；截断快照时仍保留加载进度，至少记录实际缓存条数。 */
export function setViewEntriesSnapshot(
  key: string,
  entries: ArticleEntry[],
  cursor: ArticlesCursorState,
  exhausted: boolean,
  windowStart = 0,
): void {
  const trimmed = entries.length > VIEW_ENTRIES_CACHE_ENTRY_BUDGET
    ? entries.slice(0, VIEW_ENTRIES_CACHE_ENTRY_BUDGET)
    : entries;
  viewEntriesCache.set(key, {
    entries: trimmed,
    cursor: { loaded: Math.max(cursor.loaded, trimmed.length) },
    exhausted,
    windowStart,
  });
}

/** 同步当前视图的缓存，保留加载进度与窗口起点，避免切回时恢复旧读藏或正文属性。 */
export function syncCurrentViewCache(entries: ArticleEntry[]): void {
  const s = appStore().getState();
  const cursor = s.articlesCursor[QueryScope.pageKey(s.activeFeedFilter, s.activeContentLayout)]
    ?? emptyArticlesCursor(s.articlesLimit);
  setViewEntriesSnapshot(
    QueryScope.viewKey(s.activeContentLayout, s.activeViewFilter, s.activeFeedFilter),
    entries,
    cursor,
    s.articlesExhausted,
    s.readingSession?.windowStart ?? 0,
  );
}
