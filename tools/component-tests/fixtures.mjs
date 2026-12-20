// OPT-016B：真实挂载测试的后端夹具（外部 IPC 边界的可控假后端）。
//
// 纪律：只 mock invoke 的**数据形状与时机**（延迟/缺行/失败），不 mock 应用逻辑。
// 所有命令都走真实路径 src/lib/api.ts → test-loader 的 @tauri-apps/api/core mock
// → globalThis.__INVOKE__；调用被记录，供「真的发了这次 IPC」类断言取证。

import { useAppStore } from './harness.mjs';

const { articleRowToEntry, folderRowsToCategories } = await import('../../dist-test/lib/api.js');
const { buildFeedIndex, buildSourceIndex } = await import('../../dist-test/store/queryScope.js');

/* ------------------------------------------------------------------
   规范夹具：与 tools/frontend-regression.mjs 同形的后端行（snake_case）。
   五个订阅源分别绑定五种生效布局（feed 级覆盖 → 分类兜底），使五布局切换
   各自有真实数据源——列表快照按布局维度下发（与生产后端同一口径）。
   ------------------------------------------------------------------ */
export const FOLDERS = [
  { id: 1, name: '技术', layout: 'article', position: 0, summaryMode: 'off', translateMode: 'off', collapsed: false },
];
export const FEEDS = [
  { id: 10, folderId: 1, feedUrl: 'https://a.example/rss', siteUrl: null, title: '源A', faviconUrl: null, layout: 'inherit', origin: 'local', fetchPolicy: 'inherit', remoteId: null, active: true, subscriptionState: 'active', effectiveLayout: 'article', summaryMode: 'off', translateMode: 'off', fetchFailed: false, fetchError: null, lastFetchedAt: null },
  { id: 11, folderId: 1, feedUrl: 'https://b.example/rss', siteUrl: null, title: '源B', faviconUrl: null, layout: 'social', origin: 'local', fetchPolicy: 'inherit', remoteId: null, active: true, subscriptionState: 'active', effectiveLayout: 'social', summaryMode: 'off', translateMode: 'off', fetchFailed: false, fetchError: null, lastFetchedAt: null },
  { id: 12, folderId: 1, feedUrl: 'https://c.example/rss', siteUrl: null, title: '源C', faviconUrl: null, layout: 'image', origin: 'local', fetchPolicy: 'inherit', remoteId: null, active: true, subscriptionState: 'active', effectiveLayout: 'image', summaryMode: 'off', translateMode: 'off', fetchFailed: false, fetchError: null, lastFetchedAt: null },
  { id: 13, folderId: 1, feedUrl: 'https://d.example/rss', siteUrl: null, title: '源D', faviconUrl: null, layout: 'podcast', origin: 'local', fetchPolicy: 'inherit', remoteId: null, active: true, subscriptionState: 'active', effectiveLayout: 'podcast', summaryMode: 'off', translateMode: 'off', fetchFailed: false, fetchError: null, lastFetchedAt: null },
  { id: 14, folderId: 1, feedUrl: 'https://e.example/rss', siteUrl: null, title: '源E', faviconUrl: null, layout: 'notification', origin: 'local', fetchPolicy: 'inherit', remoteId: null, active: true, subscriptionState: 'active', effectiveLayout: 'notification', summaryMode: 'off', translateMode: 'off', fetchFailed: false, fetchError: null, lastFetchedAt: null },
];
export const COUNTS = [
  { feedId: 10, total: 2, unread: 2, starred: 0, today: 0 },
  { feedId: 11, total: 2, unread: 2, starred: 0, today: 0 },
  { feedId: 12, total: 1, unread: 1, starred: 0, today: 0 },
  { feedId: 13, total: 1, unread: 1, starred: 0, today: 0 },
  { feedId: 14, total: 1, unread: 1, starred: 0, today: 0 },
];

/** feed → 生效布局（feed 显式布局优先，'inherit' 落分类 'article'）。 */
export function layoutOfFeed(feedId) {
  const feed = FEEDS.find((f) => f.id === Number(feedId));
  if (!feed || feed.layout === 'inherit') return 'article';
  return feed.layout;
}

export function mkRow(overrides = {}) {
  const img = overrides.imageUrl ?? null;
  return {
    id: 0, feedId: 10, title: '标题', author: '作者', snippet: '摘要片段',
    imageUrl: null, enclosureUrl: null, enclosureMime: null, durationSec: null,
    galleryFirstImageUrl: img, imageCount: img ? 1 : 0,
    mediaRevision: 1, retained: false, bodyMissing: false, images: [],
    aiSummary: null, firstSource: 'direct', displayOrigin: 'direct', remoteId: null,
    publishedAt: '2026-10-01T10:00:00Z', firstSeenAt: '2026-10-01T10:00:00Z', publishedAtSource: 'feed',
    isRead: false, isStarred: false, url: 'https://example.com/a',
    contentHtml: null, translatedContent: null, fulltextExtracted: false,
    contentId: null, contentRevision: 0, aiSummarySig: null, translatedSig: null,
    ...overrides,
  };
}

/** 覆盖 5 布局所需的 8 行夹具（每布局 1–2 行）。 */
export function defaultRows() {
  return [
    mkRow({ id: 101, title: 'A1 文章卡一', snippet: 'A1 摘要' }),
    mkRow({ id: 102, title: 'A2 文章卡二', snippet: 'A2 摘要' }),
    mkRow({ id: 201, feedId: 11, title: 'B1 社交卡', snippet: 'B1 摘要', imageUrl: 'https://img.example/1.png' }),
    mkRow({ id: 202, feedId: 11, title: 'B2 社交卡', snippet: 'B2 摘要' }),
    mkRow({ id: 301, feedId: 12, title: 'C1 画廊卡', snippet: 'C1 摘要', imageUrl: 'https://img.example/3.png' }),
    mkRow({ id: 401, feedId: 13, title: 'D1 播客卡', snippet: 'D1 摘要', enclosureUrl: 'https://audio.example/4.mp3', enclosureMime: 'audio/mpeg', durationSec: 1234 }),
    mkRow({ id: 501, feedId: 14, title: 'E1 通知卡', snippet: 'E1 摘要' }),
    mkRow({ id: 103, title: 'A3 文章卡三', snippet: 'A3 摘要' }),
  ];
}

/** 某布局的行集合（后端布局过滤口径）。 */
export function rowsForLayout(rows, layout) {
  return rows.filter((r) => layoutOfFeed(r.feedId) === layout);
}

/* ------------------------------------------------------------------
   假后端：默认覆盖启动装载所需的全部命令；用例可经 plan 覆写命令行为。
   plan 的键 = 命令名；值 = 函数 (args, ctx) => 结果（可返回 Promise/deferred）。
   ------------------------------------------------------------------ */
export const invokeCalls = [];
let plan = {};
let persistedSettings = {};
let installed = null;

export function clearInvokeCalls() { invokeCalls.length = 0; }

/** 覆写命令行为；未覆写的命令回落默认实现。 */
export function setPlan(next) { plan = { ...plan, ...next }; }

export function resetPlan() { plan = {}; persistedSettings = {}; }

export function syncRunFixture(phase = () => Promise.resolve({ errors: [] })) {
  return async () => ({
    activityId: 1,
    feeds: await phase({ which: 'feeds', full: false }),
    states: await phase({ which: 'states', full: true }),
    error: null,
  });
}

/** 默认行为：完美行——但 hydrate 场景由用例显式覆写 get_articles（延迟/缺行/失败）。 */
function defaultHandler(cmd, args) {
  switch (cmd) {
    case 'app_bootstrap': return Promise.resolve({
      appVersion: '0.20.0-test',
      settings: { ...persistedSettings },
      settingsSchema: { settings: [] },
      defaultPrompts: { summaryPrompt: '', translatePrompt: '' },
      startupNotices: [],
      retentionHealth: { healthy: true, consecutiveFailures: 0, lastFailure: null },
    });
    case 'app_ack_close': return Promise.resolve(null);
    case 'list_folders': return Promise.resolve(FOLDERS);
    case 'list_feeds': return Promise.resolve(FEEDS);
    case 'list_article_sources': return Promise.resolve(FEEDS);
    case 'list_article_member_ids': {
      const a = args.args;
      const matching = currentRows.filter((row) => (!a.layout || layoutOfFeed(row.feedId) === a.layout)
        && (!a.feedId || row.feedId === a.feedId)
        && (!a.folderId || FEEDS.find((feed) => feed.id === row.feedId)?.folderId === a.folderId)
        && (!a.onlyUnread || !row.isRead) && (!a.onlyStarred || row.isStarred)
        && (a.sinceMs == null || Date.parse(row.publishedAt) >= a.sinceMs)
        && (a.untilMs == null || Date.parse(row.publishedAt) < a.untilMs));
      matching.sort((aRow, bRow) => (a.newestFirst === false ? 1 : -1)
        * (Date.parse(aRow.publishedAt) - Date.parse(bRow.publishedAt) || aRow.id - bRow.id));
      return Promise.resolve(matching.map((row) => row.id));
    }
    case 'get_article_updates': {
      const ids = new Set(args.ids);
      const items = currentRows.filter((row) => ids.has(row.id)).sort((a, b) => a.id - b.id);
      const found = new Set(items.map((row) => row.id));
      return Promise.resolve({ items, missingIds: args.ids.filter((id) => !found.has(id)) });
    }
    case 'counts_snapshot': {
      return Promise.resolve({ feeds: COUNTS, scope: null });
    }
    case 'get_articles': {
      const ids = new Set((args?.ids ?? []).map(String));
      return Promise.resolve(currentRows.filter((r) => ids.has(String(r.id))));
    }
    case 'get_article': {
      const row = currentRows.find((r) => String(r.id) === String(args?.id));
      return Promise.resolve(row ?? null);
    }
    case 'set_read': case 'set_starred': case 'resolve_close': return Promise.resolve(null);
    case 'set_read_bulk': return Promise.resolve(null);
    case 'get_app_settings': return Promise.resolve({ ...persistedSettings });
    case 'patch_app_settings': persistedSettings = { ...persistedSettings, ...args.patch }; return Promise.resolve({ ...persistedSettings });
    case 'sync_status': return Promise.resolve({ connected: false, endpoint: null, account: null, lastSync: 0, protocol: null });
    case 'sync_queue_stats': return Promise.resolve({
      accountGeneration: 0,
      awaitingBinding: 0,
      pending: 0,
      retryWait: 0,
      failed: 0,
      expired: 0,
      lastError: null,
    });
    case 'sync_run': return syncRunFixture()();
    case 'subscription_outbox_stats': return Promise.resolve({ pending: 0, failed: 0, localOnly: 0, lastError: null });
    case 'subscription_capabilities': return Promise.resolve({
      connected: false,
      protocol: null,
      overview: '未连接同步服务；本地操作照常保存。连接后可在「同步本地订阅」中确认推送。',
      subscribe: { support: 'LocalOnly', detail: '未连接同步：新订阅只保存在本机。' },
      editTitle: { support: 'LocalOnly', detail: '未连接同步：编辑只保存在本机。' },
      moveFolder: { support: 'LocalOnly', detail: '未连接同步：分类变化只保存在本机。' },
      unsubscribe: { support: 'LocalOnly', detail: '未连接同步：删除只移除本机订阅。' },
      renameFolder: { support: 'LocalOnly', detail: '未连接同步：分类改名只在本机生效。' },
      deleteFolder: { support: 'LocalOnly', detail: '未连接同步：分类删除只在本机生效。' },
      emptyFolderRemote: { support: 'Unsupported', detail: '未连接同步：空分类只从本机删除或改名。' },
      limitations: [],
    });
    case 'ai_cache_check': return Promise.resolve({ summaryVerified: true, translationVerified: true, translationSegments: { total: 1, completed: 0, discarded: 0 } });
    default: return Promise.resolve(null);
  }
}

/* currentRows：当前后端行快照（用例可替换——例如 hydration 的「第二次重试才给行」）。 */
export let currentRows = defaultRows();
export function setCurrentRows(rows) { currentRows = rows; }

/** 安装假后端（幂等：重复调用先复位调用记录）。 */
export function installBackend() {
  clearInvokeCalls();
  if (installed) return installed;
  installed = (cmd, args) => {
    invokeCalls.push({ cmd, args });
    const custom = plan[cmd];
    if (custom) return custom(args, { calls: invokeCalls });
    return defaultHandler(cmd, args);
  };
  globalThis.__INVOKE__ = installed;
  return installed;
}

export function invokeCount(cmd) { return invokeCalls.filter((c) => c.cmd === cmd).length; }

/* ------------------------------------------------------------------
   store 播种：把后端行装进真实 store（同 dist-test 实例），走真实适配函数。
   ------------------------------------------------------------------ */
export function seedFromRows(rows, { layout = 'article', dataMode = 'tauri' } = {}) {
  setCurrentRows(rows);
  const categories = folderRowsToCategories(FOLDERS, FEEDS);
  useAppStore.setState({
    categories,
    feedIndex: buildFeedIndex(categories),
    sourceIndex: buildSourceIndex(categories),
    feedCounts: new Map(COUNTS.map((c) => [String(c.feedId), { total: c.total, unread: c.unread, starred: c.starred, today: c.today }])),
    /* 快照只装当前布局的条目（与后端下发口径一致；切布局由真实 selectLayout
       重拉替换）。 */
    entries: rowsForLayout(rows, layout).map(articleRowToEntry),
    activeContentLayout: layout,
    activeFeedFilter: 'all',
    activeViewFilter: 'all',
    dataMode,
    dataLoading: false,
  });
}

/** 手动 deferred（延迟/失败注入用；resolve/reject 由用例在 act 内驱动）。 */
export function deferred() {
  let resolve; let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}
