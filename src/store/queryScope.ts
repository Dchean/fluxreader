import { feedRowToItem } from '../lib/api';
import type { FeedRow } from '../lib/api';
import type { CategoryGroup, ContentLayoutType, FeedItem, ViewFilterType } from '../types';
import { numericId } from './scopeId';
import type { AppState, ArticleSource, ArticlesCursorState } from './types';

/** 首批与滚动加载共用的成员属性回读批大小。 */
export const ARTICLES_PAGE_SIZE = 500;

export function emptyArticlesCursor(loaded = 0): ArticlesCursorState {
  return { loaded };
}

/** 视图缓存 key：布局 × 视图 × 订阅范围（scope）。 */
function viewCacheKey(layout: ContentLayoutType, view: ViewFilterType, scope = 'all'): string {
  return `${layout}|${view}|${scope || 'all'}`;
}

/** 订阅范围 → 后端范围维度（feedId / folderId）。 */
function scopeFilterArgs(scope: string): { feedId: number | null; folderId: number | null } {
  const isCat = scope.startsWith('cat-');
  return {
    feedId: scope === 'all' || isCat ? null : numericId(scope),
    folderId: isCat ? numericId(scope) : null,
  };
}

/** 成员查询的范围、排序和可选布局参数；缺省布局时省略该键。 */
export function scopeQueryArgs(
  scope: string,
  sort: 'newest' | 'oldest',
  layout?: ContentLayoutType,
): { feedId: number | null; folderId: number | null; newestFirst: boolean; layout?: ContentLayoutType } {
  return {
    ...scopeFilterArgs(scope),
    newestFirst: sort === 'newest',
    ...(layout ? { layout } : {}),
  };
}

/** 加载进度镜像的键（布局 × 范围）；无布局调用保留原字符串形态。 */
export function scopePageKey(scope: string, layout?: ContentLayoutType): string {
  return layout ? `${layout}|${scope || 'all'}` : scope || 'all';
}

/** 捕获成员时的视图筛选；「全部」不附带筛选键。 */
function viewFilterArgs(view: ViewFilterType): { onlyUnread?: boolean; onlyStarred?: boolean; onlyToday?: boolean } {
  return {
    ...(view === 'unread' ? { onlyUnread: true } : {}),
    ...(view === 'starred' ? { onlyStarred: true } : {}),
    ...(view === 'today' ? { onlyToday: true } : {}),
  };
}

/** 成员查询、范围派生与视图缓存键的统一入口。 */
export const QueryScope = {
  args: scopeQueryArgs,
  markScope: scopeFilterArgs,
  viewFilter: viewFilterArgs,
  pageKey: scopePageKey,
  viewKey: viewCacheKey,
} as const;

/** 由 categories 构建 feedId → { feed, cat } 解析表（每次 categories 变更后重建）。 */
export function buildFeedIndex(categories: CategoryGroup[]) {
  const map = new Map<string, { feed: FeedItem; cat: CategoryGroup }>();
  for (const cat of categories) {
    for (const f of cat.feeds) map.set(f.id, { feed: f, cat });
  }
  return map;
}

/** 导航只含活动源；文章来源另保留退订源自身身份及冻结分区。 */
export function buildSourceIndex(categories: CategoryGroup[], rows: readonly FeedRow[] = []): Map<string, ArticleSource> {
  const sources = new Map<string, ArticleSource>();
  for (const row of rows) {
    const feed = feedRowToItem(row);
    const category = categories.find((cat) => cat.id === `cat-${row.folderId}`);
    sources.set(feed.id, {
      feed,
      folderId: feed.subscriptionState === 'retained' ? null : category?.id ?? null,
      layout: feed.effectiveLayout ?? (feed.layout === 'inherit' ? category?.layout ?? 'article' : feed.layout),
    });
  }
  for (const cat of categories) {
    for (const feed of cat.feeds) {
      sources.set(feed.id, {
        feed,
        folderId: cat.id,
        layout: feed.layout === 'inherit' ? cat.layout : feed.layout,
      });
    }
  }
  return sources;
}

/** categories 变更后统一收口：重建解析表 + 级联清理已无归属的条目。 */
export function reconcileCategories(
  s: Pick<AppState, 'categories' | 'entries'> & Partial<Pick<AppState, 'sourceIndex' | 'readingSession'>>,
  nextCategories: CategoryGroup[],
): Pick<AppState, 'categories' | 'feedIndex' | 'sourceIndex' | 'entries'> {
  const index = buildFeedIndex(nextCategories);
  const sourceIndex = new Map(s.sourceIndex);
  for (const [id, source] of buildSourceIndex(nextCategories)) sourceIndex.set(id, source);
  const entries = s.readingSession
    ? s.entries
    : s.entries.filter((e) => index.has(e.feedId) || sourceIndex.get(e.feedId)?.feed.subscriptionState === 'retained');
  return { categories: nextCategories, feedIndex: index, sourceIndex, entries };
}
