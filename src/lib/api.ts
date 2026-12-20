import type {
  ArticleEntry,
  CategoryGroup,
  DisplayOrigin,
  EntityOrigin,
  FeedAiMode,
  FeedItem,
  FetchPolicy,
  PublishedAtSource,
} from '../types';
import { normalizeFeedAiMode } from '../types';
import { createKeyedWriteQueue } from './writeQueue';

/* ============================================================
   Tauri 宿主通信唯一收口（IPC / Event / Window / Autostart）
   浏览器开发环境回退 mock；除 src/lib/external.ts 外，全仓禁止再直接导入 @tauri-apps/*。
   ============================================================ */

/** 检测是否在 Tauri 窗口内（有无 IPC） */
export const isTauri = (): boolean =>
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
let invokeFn: Invoke | null = null;

/** Rust AppError 序列化后注入的字段（Tauri invoke 拒绝时抛 {code,message}）。
    统一提取成可读文案——此前各处 `String(e)` 会显示出 [object Object]。 */
export function extractError(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === 'object' && e !== null) {
    const rec = e as Record<string, unknown>;
    if (typeof rec.message === 'string') return rec.message;
    if (typeof rec.code === 'string') return `[${rec.code}]`;
  }
  return String(e);
}

/** 从 IPC 错误对象提取稳定错误码（extractError 只给消息；分支处置如
 * 「stalePreview 要求重新预览」需要码）。非对象/无码返回 null。 */
export function extractErrorCode(e: unknown): string | null {
  if (typeof e === 'object' && e !== null) {
    const rec = e as Record<string, unknown>;
    if (typeof rec.code === 'string') return rec.code;
  }
  return null;
}

const MAX_IMAGE_IPC_BYTES = 25 * 1024 * 1024;

/** Validate the actual IPC representation before allocating the Blob backing buffer. */
export function imageBytes(value: unknown): Uint8Array<ArrayBuffer> {
  const invalid = () => new Error('Invalid image IPC byte response');
  if (value instanceof ArrayBuffer) {
    if (value.byteLength > MAX_IMAGE_IPC_BYTES) throw { code: 'responseTooLarge', message: '图片超过大小限制' };
    return new Uint8Array(value);
  }
  if (value instanceof Uint8Array) {
    if (value.byteLength > MAX_IMAGE_IPC_BYTES) throw { code: 'responseTooLarge', message: '图片超过大小限制' };
    return new Uint8Array(value);
  }
  if (!Array.isArray(value)) throw invalid();
  if (value.length > MAX_IMAGE_IPC_BYTES) throw { code: 'responseTooLarge', message: '图片超过大小限制' };
  for (const byte of value) if (!Number.isInteger(byte) || byte < 0 || byte > 255) throw invalid();
  return new Uint8Array(value);
}

async function getInvoke(): Promise<Invoke | null> {
  if (!isTauri()) return null;
  if (invokeFn) return invokeFn;
  const { invoke } = await import('@tauri-apps/api/core');
  invokeFn = invoke as Invoke;
  return invokeFn;
}

/** 唯一宿主事件订阅桥：浏览器环境返回空注销函数。 */
export async function listenEvent<T>(
  eventName: string,
  handler: (payload: T) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import('@tauri-apps/api/event');
  return listen<T>(eventName, (event) => handler(event.payload));
}

/** 主窗口最小化 / 最大化切换 / 关闭（统一走 api.ts 收口）。 */
export async function minimizeWindow(): Promise<void> {
  if (!isTauri()) return;
  const { getCurrentWindow } = await import('@tauri-apps/api/window');
  await getCurrentWindow().minimize();
}

export async function toggleMaximizeWindow(): Promise<void> {
  if (!isTauri()) return;
  const { getCurrentWindow } = await import('@tauri-apps/api/window');
  await getCurrentWindow().toggleMaximize();
}

export async function closeWindow(): Promise<void> {
  if (!isTauri()) return;
  const { getCurrentWindow } = await import('@tauri-apps/api/window');
  await getCurrentWindow().close();
}

/** Windows 开机自启桥（浏览器环境安全空操作）。 */
export async function autostartIsEnabled(): Promise<boolean> {
  if (!isTauri()) return false;
  const { isEnabled } = await import('@tauri-apps/plugin-autostart');
  return isEnabled();
}

export async function autostartSetEnabled(enabled: boolean): Promise<void> {
  if (!isTauri()) return;
  const { enable, disable } = await import('@tauri-apps/plugin-autostart');
  await (enabled ? enable() : disable());
}

// 本机读/藏写入在进入 IPC 前按调用顺序登记；DB Mutex 本身不保证 IPC FIFO。
// read 共用一条前沿以包含 bulk 与同文读闭包；收藏独立，不互相阻塞。
const localFlagWriteQueue = createKeyedWriteQueue();
function runLocalFlagWrite<T>(field: 'read' | 'starred', write: () => Promise<T>): Promise<T> {
  return localFlagWriteQueue.enqueue([field], write);
}

/** 只读等待：测试 harness 在复位/卸载前等待调用时已登记的读/藏写；不能改写或清空队列。 */
export async function awaitLocalFlagWriteFrontier(): Promise<void> {
  await localFlagWriteQueue.awaitFrontier();
}

/** 由实际 store 装配注入：成功保存/应用配置、批量清理后使显示验签过时。
    API 层不导入 store，保存失败不会发失效信号。 */
let aiCacheInvalidated: (() => void) | null = null;
export function bindAiCacheInvalidationHandler(handler: () => void): void {
  aiCacheInvalidated = handler;
}

/* ============================================================
   2.0 语义事件与启动元数据 DTO（与 src-tauri/src/contract 逐字段 camelCase 对齐）
   ============================================================ */

export type SettingScope = 'portable' | 'device';

export type SettingValueRule =
  | { type: 'boolean' }
  | { type: 'number'; min: number; max: number; integer: boolean }
  | { type: 'string'; nonEmpty: boolean }
  | { type: 'enum'; values: string[] };

export interface SettingDescriptor {
  key: string;
  defaultValue: unknown;
  rule: SettingValueRule;
  scope: SettingScope;
}

export interface BootstrapSettingsSchemaDto {
  settings: SettingDescriptor[];
}

export interface DefaultPromptsDto {
  summaryPrompt: string;
  translatePrompt: string;
}

export interface RetentionHealthPayload {
  healthy: boolean;
  consecutiveFailures: number;
  lastFailure: string | null;
}

export interface AppBootstrapDto {
  appVersion: string;
  settings: Record<string, unknown>;
  settingsSchema: BootstrapSettingsSchemaDto;
  defaultPrompts: DefaultPromptsDto;
  startupNotices: string[];
  retentionHealth: RetentionHealthPayload;
}

export type LibraryUpdatedPayload =
  | { kind: 'feedRefresh'; newArticles: number; failedFeeds: number }
  | { kind: 'remoteSync'; pulledEntries: number; mergedStates: number }
  | { kind: 'mutation' }
  | { kind: 'portableRestore' };

export interface SyncActivityPayload {
  id: number;
  sequence: number;
  source: string;
  phase: string;
  stage: string | null;
  outcome: string | null;
  message: string | null;
}

export interface SyncQueuePayload {
  accountGeneration: number;
  awaitingBinding: number;
  pending: number;
  retryWait: number;
  failed: number;
  expired: number;
  lastError: string | null;
}

export interface SyncOutboxPayload {
  pending: number;
  failed: number;
  localOnly: number;
  lastError: string | null;
}

export interface SyncErrorPayload {
  source: string | null;
  stage: string | null;
  message: string;
}

export type PlayerMediaAction = 'play' | 'pause' | 'toggle' | 'stop';

export interface PlayerMediaPayload {
  action: PlayerMediaAction;
}

export interface AppCloseAskPayload {
  requestId: string;
}

export type SyncQueueStats = SyncQueuePayload;
export type SubscriptionOutboxStats = SyncOutboxPayload;

/* ============================================================
   后端行类型（Rust 侧 #[serde(rename_all = "camelCase")] 镜像）
   ============================================================ */

export interface FolderRow {
  id: number;
  name: string;
  layout: string;
  collapsed: boolean;
  position: number;
  summaryMode: FeedAiMode;
  translateMode: FeedAiMode;
}

export interface FeedRow {
  id: number;
  folderId: number;
  feedUrl: string;
  siteUrl: string | null;
  title: string;
  faviconUrl: string | null;
  layout: string;
  origin: EntityOrigin;
  fetchPolicy: FetchPolicy;
  remoteId: number | null;
  active: boolean;
  summaryMode: FeedAiMode;
  translateMode: FeedAiMode;
  fetchFailed: boolean;
  fetchError: string | null;
  lastFetchedAt: string | null;
  subscriptionState: 'active' | 'retained';
  effectiveLayout: FeedItem['layout'];
}

export interface ArticleListItemRow {
  id: number;
  feedId: number;
  title: string;
  author: string | null;
  snippet: string;
  imageUrl: string | null;
  galleryFirstImageUrl: string | null;
  imageCount: number;
  mediaRevision: number;
  retained: boolean;
  bodyMissing: boolean;
  enclosureUrl: string | null;
  enclosureMime: string | null;
  durationSec: number | null;
  aiSummary: string | null;
  firstSource: 'direct' | 'remote';
  displayOrigin: DisplayOrigin;
  remoteId: number | null;
  publishedAt: string | null;
  isRead: boolean;
  isStarred: boolean;
  url?: string | null;
  /** withContent 时填充 */
  contentHtml?: string | null;
  translatedContent?: string | null;
  fulltextExtracted?: boolean;
  contentId?: number | null;
  contentRevision?: number;
  aiSummarySig?: string | null;
  translatedSig?: string | null;
  firstSeenAt?: string | null;
  publishedAtSource?: PublishedAtSource;
}

export interface ArticleDetailRow extends ArticleListItemRow {
  images: string[];
  url: string | null;
  contentHtml: string | null;
  translatedContent: string | null;
  fulltextExtracted: boolean;
}

export interface ArticleUpdatesRow {
  items: ArticleListItemRow[];
  missingIds: number[];
}

export interface RefreshSummary {
  newArticles: number;
  failedFeeds: number;
}

export interface PortableBackupInfo {
  path: string;
  sizeBytes: number;
  digest: string;
  sources: number;
  articles: number;
  starred: number;
  missingBodies: number;
}

export interface PortableBackupPreview {
  digest: string;
  format: 5;
  createdAt: string;
  folders: number;
  sources: number;
  articles: number;
  starred: number;
  protectedBodies: number;
  missingBodies: number;
  replacesCurrentLibrary: true;
  disconnectsServices: true;
}

/** 完整数据库快照（手动备份、自动快照共用）。 */
export interface DatabaseBackupInfo {
  path: string;
  fileName: string;
  sizeBytes: number;
  schemaVersion: number;
  fromVersion: number;
  toVersion: number;
  createdAt: string;
  kind: 'manual' | 'migration' | 'mirror' | string;
}

/** 待确认连接建议：仅非敏感字段 + 激活 CAS 版本号。 */
export interface PendingConnection {
  version: number;
  syncProtocol?: string | null;
  greaderEndpoint?: string | null;
  greaderUsername?: string | null;
}

export interface ExtractFulltextResult {
  html: string;
  degraded: boolean;
  reason: string | null;
  contentId?: number | null;
  contentRevision?: number;
}

export interface TranslationSegmentPlan {
  total: number;
  completed: number;
  discarded: number;
}

export interface AiCacheCheckResult {
  summaryVerified: boolean;
  translationVerified: boolean;
  translationSegments: TranslationSegmentPlan;
}

export interface SyncReport {
  pushedStates: number;
  pushedFeeds: number;
  pulledFeeds: number;
  pulledEntries: number;
  mergedStates: number;
  removedFeeds?: number;
  errors: string[];
}

export interface SyncRunResult {
  activityId: number;
  feeds: SyncReport | null;
  states: SyncReport | null;
  error: { stage: 'feeds' | 'states'; code: string; message: string } | null;
}

export interface ExpiredRetryResult {
  requeued: number;
  boundPending: number;
  bindableRetry: number;
  localOnly: number;
  remainingExpired: number;
}

export interface SyncStatusInfo {
  connected: boolean;
  endpoint: string | null;
  account: string | null;
  lastSync: number;
  protocol?: string | null;
}

export interface SyncLocalFeedsResult {
  ok: boolean;
  protocol: 'greader' | 'fever' | null;
  writeBack: boolean;
  queued: number;
  pushed: number;
  failed: number;
  errors: string[];
  message: string;
}

export type SubscriptionWriteSupport = 'Supported' | 'LocalOnly' | 'Unsupported';

export interface SubscriptionActionCapability {
  support: SubscriptionWriteSupport;
  detail: string;
}

export interface SubscriptionCapabilityLimit {
  code: string;
  detail: string;
}

export interface SubscriptionCapabilities {
  connected: boolean;
  protocol: 'greader' | 'fever' | null;
  overview: string;
  subscribe: SubscriptionActionCapability;
  editTitle: SubscriptionActionCapability;
  moveFolder: SubscriptionActionCapability;
  unsubscribe: SubscriptionActionCapability;
  renameFolder: SubscriptionActionCapability;
  deleteFolder: SubscriptionActionCapability;
  emptyFolderRemote: SubscriptionActionCapability;
  limitations: SubscriptionCapabilityLimit[];
}

export interface SyncSaveResult {
  message: string;
  firstConnect: boolean;
  unboundLocalFeeds: number;
}

export interface UpdateCheckResult {
  version: string;
  url: string;
}

/** 捕获阅读会话的成员条件；字段名与 Rust ArticleListArgs（camelCase）逐字一致。 */
export interface ArticleMemberQueryArgs {
  feedId?: number | null;
  folderId?: number | null;
  onlyUnread?: boolean;
  onlyStarred?: boolean;
  onlyToday?: boolean;
  sinceMs?: number;
  untilMs?: number;
  newestFirst?: boolean;
  layout?: string;
  limit?: number;
  offset?: number;
  withContent?: boolean;
  lastPublished?: string;
  lastId?: number;
}

export interface ReadWriteReceipt {
  id: number;
  feedId: number;
}

export interface FeedCountsRow {
  feedId: number;
  total: number;
  unread: number;
  starred: number;
  today: number;
}

export interface ScopeCountsRow {
  scopeId: number;
  total: number;
  unread: number;
  starred: number;
  today: number;
}

export interface ScopeCountsDetailRow {
  all: { total: number; unread: number; starred: number; today: number };
  folders: ScopeCountsRow[];
  feeds: ScopeCountsRow[];
}

export interface CountsSnapshotRow {
  feeds: FeedCountsRow[];
  scope: ScopeCountsDetailRow;
}

/* ============================================================
   API 门面：精确对应 Rust 65 条 IPC 命令 + 浏览器 mock 回退
   ============================================================ */

export const api = {
  /* ---- 应用启动与窗口关闭握手（3） ---- */
  async appBootstrap(): Promise<AppBootstrapDto | null> {
    const inv = await getInvoke();
    return inv ? (await inv('app_bootstrap') as AppBootstrapDto) : null;
  },
  async appAckClose(requestId: string): Promise<void> {
    const inv = await getInvoke();
    if (inv) await inv('app_ack_close', { requestId });
  },
  async resolveClose(action: 'tray' | 'exit', remember: boolean): Promise<void> {
    const inv = await getInvoke();
    if (inv) await inv('resolve_close', { action, remember });
  },

  /* ---- 分类管理（7） ---- */
  async listFolders(): Promise<FolderRow[] | null> {
    const inv = await getInvoke();
    return inv ? (await inv('list_folders') as FolderRow[]) : null;
  },
  async createFolder(name: string, layout: string): Promise<number | null> {
    const inv = await getInvoke();
    return inv ? (await inv('create_folder', { name, layout }) as number) : null;
  },
  async renameFolder(id: number, name: string): Promise<null> {
    const inv = await getInvoke();
    return inv ? (await inv('rename_folder', { id, name }) as null) : null;
  },
  async deleteFolder(id: number): Promise<null> {
    const inv = await getInvoke();
    return inv ? (await inv('delete_folder', { id }) as null) : null;
  },
  async updateFolderLayout(id: number, layout: string): Promise<null> {
    const inv = await getInvoke();
    return inv ? (await inv('update_folder_layout', { id, layout }) as null) : null;
  },
  async setFolderCollapsed(id: number, collapsed: boolean): Promise<null> {
    const inv = await getInvoke();
    return inv ? (await inv('set_folder_collapsed', { id, collapsed }) as null) : null;
  },
  async setFolderAiModes(id: number, summary?: FeedAiMode, translate?: FeedAiMode): Promise<null> {
    const inv = await getInvoke();
    if (!inv) return null;
    const args: Record<string, unknown> = { id };
    if (summary !== undefined) args.summary = summary;
    if (translate !== undefined) args.translate = translate;
    return (await inv('set_folder_ai_modes', args) as null);
  },

  /* ---- 订阅源管理（8） ---- */
  async listFeeds(): Promise<FeedRow[] | null> {
    const inv = await getInvoke();
    return inv ? (await inv('list_feeds') as FeedRow[]) : null;
  },
  async listArticleSources(): Promise<FeedRow[] | null> {
    const inv = await getInvoke();
    return inv ? (await inv('list_article_sources') as FeedRow[]) : null;
  },
  async addFeed(
    feedUrl: string,
    title: string | null,
    folderId: number | null,
    layout: string,
    syncToBackend: boolean,
    summaryMode?: FeedAiMode,
    translateMode?: FeedAiMode,
  ): Promise<FeedRow | null> {
    const inv = await getInvoke();
    return inv
      ? (await inv('add_feed', {
          feedUrl,
          title,
          folderId,
          layout,
          summaryMode: summaryMode ?? null,
          translateMode: translateMode ?? null,
          syncToBackend,
        }) as FeedRow)
      : null;
  },
  async deleteFeed(id: number): Promise<null> {
    const inv = await getInvoke();
    return inv ? (await inv('delete_feed', { id }) as null) : null;
  },
  async updateFeed(args: {
    id: number;
    title?: string;
    folderId?: number;
    layout?: string;
    fetchPolicy?: FetchPolicy;
    summaryMode?: FeedAiMode;
    translateMode?: FeedAiMode;
  }): Promise<null> {
    const inv = await getInvoke();
    return inv ? (await inv('update_feed', args) as null) : null;
  },
  async updateFeedLayout(id: number, layout: string): Promise<null> {
    const inv = await getInvoke();
    return inv ? (await inv('update_feed_layout', { id, layout }) as null) : null;
  },
  async setFeedAiModes(id: number, summaryMode?: FeedAiMode, translateMode?: FeedAiMode): Promise<null> {
    const inv = await getInvoke();
    return inv
      ? (await inv('set_feed_ai_modes', {
          id,
          summaryMode: summaryMode ?? null,
          translateMode: translateMode ?? null,
        }) as null)
      : null;
  },
  async refreshFeed(feedId: number): Promise<number | null> {
    const inv = await getInvoke();
    return inv ? (await inv('refresh_feed', { feedId }) as number) : null;
  },

  /* ---- 文章、计数与正文提取（12） ---- */
  async getArticle(id: number): Promise<ArticleDetailRow | null> {
    const inv = await getInvoke();
    return inv ? (await inv('get_article', { id }) as ArticleDetailRow) : null;
  },
  async getArticles(ids: number[]): Promise<ArticleDetailRow[] | null> {
    const inv = await getInvoke();
    return inv ? (await inv('get_articles', { ids }) as ArticleDetailRow[]) : null;
  },
  async getArticleUpdates(ids: number[]): Promise<ArticleUpdatesRow | null> {
    const inv = await getInvoke();
    return inv ? (await inv('get_article_updates', { ids }) as ArticleUpdatesRow) : null;
  },
  async listArticleMemberIds(args: ArticleMemberQueryArgs): Promise<number[] | null> {
    const inv = await getInvoke();
    return inv ? (await inv('list_article_member_ids', { args }) as number[]) : null;
  },
  async reportBrokenCover(articleId: number, url: string): Promise<boolean | null> {
    const inv = await getInvoke();
    return inv ? (await inv('report_broken_cover', { articleId, url }) as boolean) : null;
  },
  /** LIKE 子串匹配搜索文章 */
  async searchArticles(query: string, limit?: number): Promise<ArticleListItemRow[] | null> {
    const inv = await getInvoke();
    return inv ? (await inv('search_articles', { query, limit }) as ArticleListItemRow[]) : null;
  },
  async setRead(id: number, read: boolean): Promise<ReadWriteReceipt[] | null> {
    return runLocalFlagWrite('read', async () => {
      const inv = await getInvoke();
      return inv ? (await inv('set_read', { id, read }) as ReadWriteReceipt[]) : null;
    });
  },
  async setReadBulk(ids: number[], read: boolean): Promise<ReadWriteReceipt[] | null> {
    return runLocalFlagWrite('read', async () => {
      const inv = await getInvoke();
      return inv ? (await inv('set_read_bulk', { ids, read }) as ReadWriteReceipt[]) : null;
    });
  },
  async setStarred(id: number, starred: boolean): Promise<null> {
    return runLocalFlagWrite('starred', async () => {
      const inv = await getInvoke();
      return inv ? (await inv('set_starred', { id, starred }) as null) : null;
    });
  },
  async countsSnapshot(layout?: string): Promise<CountsSnapshotRow | null> {
    const inv = await getInvoke();
    return inv
      ? (await inv('counts_snapshot', { layout: layout ?? null }) as CountsSnapshotRow)
      : null;
  },
  async refreshAllFeeds(): Promise<RefreshSummary | null> {
    const inv = await getInvoke();
    return inv ? (await inv('refresh_all_feeds') as RefreshSummary) : null;
  },
  async extractFulltext(articleId: number): Promise<ExtractFulltextResult | null> {
    const inv = await getInvoke();
    return inv ? (await inv('extract_fulltext', { articleId }) as ExtractFulltextResult) : null;
  },

  /* ---- 设置、维护、备份、图片与更新（8） ---- */
  async getAppSettings(): Promise<Record<string, unknown> | null> {
    const inv = await getInvoke();
    return inv ? (await inv('get_app_settings') as Record<string, unknown>) : null;
  },
  async patchAppSettings(patch: Record<string, unknown>): Promise<Record<string, unknown>> {
    const inv = await getInvoke();
    if (!inv) throw new Error('仅 Windows 客户端可用');
    return await inv('patch_app_settings', { patch }) as Record<string, unknown>;
  },
  async retentionRetry(): Promise<number | null> {
    const inv = await getInvoke();
    return inv ? (await inv('retention_retry') as number) : null;
  },
  async createDatabaseBackup(): Promise<DatabaseBackupInfo> {
    const inv = await getInvoke();
    if (!inv) throw new Error('仅 Tauri 客户端可用');
    return (await inv('create_database_backup')) as DatabaseBackupInfo;
  },
  async checkForUpdates(): Promise<UpdateCheckResult | null> {
    const inv = await getInvoke();
    return inv ? (await inv('check_for_updates') as UpdateCheckResult) : null;
  },
  async fetchImage(
    url: string,
    pageUrl: string | undefined,
    requestId: string,
    registered: () => void,
    canStart: () => boolean,
  ): Promise<Uint8Array<ArrayBuffer> | null> {
    const inv = await getInvoke();
    if (!inv || !canStart()) return null;
    const { Channel } = await import('@tauri-apps/api/core');
    if (!canStart()) return null;
    const started = new Channel<{ registered: boolean }>();
    started.onmessage = (event) => { if (event.registered === true) registered(); };
    return imageBytes(await inv('fetch_image', { url, pageUrl, requestId, started }));
  },
  async cancelImage(requestId: string): Promise<void> {
    const inv = await getInvoke();
    if (inv) await inv('cancel_image', { requestId });
  },
  async cacheCleanup(days: number, scope: 'articles' | 'ai'): Promise<string | null> {
    const inv = await getInvoke();
    if (!inv) return null;
    const result = await inv('cache_cleanup', { days, scope }) as string;
    if (scope === 'ai') aiCacheInvalidated?.();
    return result;
  },

  /* ---- 远端同步（12） ---- */
  async syncTest(protocol: string, endpoint: string, username: string, password: string): Promise<string | null> {
    const inv = await getInvoke();
    return inv ? (await inv('sync_test', { protocol, endpoint, username, password }) as string) : null;
  },
  async syncSave(
    protocol: string,
    endpoint: string,
    username: string,
    password: string,
    activatePendingVersion?: number,
  ): Promise<SyncSaveResult | null> {
    const inv = await getInvoke();
    if (!inv) return null;
    const args: Record<string, unknown> = { protocol, endpoint, username, password };
    if (activatePendingVersion !== undefined) {
      args.activatePendingVersion = activatePendingVersion;
    }
    return await inv('sync_save', args) as SyncSaveResult;
  },
  async syncRun(): Promise<SyncRunResult | null> {
    const inv = await getInvoke();
    return inv ? (await inv('sync_run') as SyncRunResult) : null;
  },
  async syncRetryExpired(expectedAccountGeneration: number): Promise<ExpiredRetryResult | null> {
    const inv = await getInvoke();
    return inv ? (await inv('sync_retry_expired', { expectedAccountGeneration }) as ExpiredRetryResult) : null;
  },
  async syncDisconnect(): Promise<string | null> {
    const inv = await getInvoke();
    return inv ? (await inv('sync_disconnect') as string) : null;
  },
  async syncLocalFeeds(filter: { feedId?: number; feedUrl?: string } = {}): Promise<SyncLocalFeedsResult | null> {
    const inv = await getInvoke();
    if (!inv) return null;
    const args: Record<string, unknown> = {};
    if (filter.feedId != null) args.feedId = filter.feedId;
    if (Object.prototype.hasOwnProperty.call(filter, 'feedUrl')) {
      const url = filter.feedUrl?.trim();
      if (!url) {
        throw new Error('同步目标 feedUrl 不能为空（空 selector 不得回退为全量同步）');
      }
      args.feedUrl = url;
    }
    return await inv('sync_local_feeds', args) as SyncLocalFeedsResult;
  },
  async syncStatus(): Promise<SyncStatusInfo | null> {
    const inv = await getInvoke();
    return inv ? (await inv('sync_status') as SyncStatusInfo) : null;
  },
  async syncQueueStats(): Promise<SyncQueueStats | null> {
    const inv = await getInvoke();
    return inv ? (await inv('sync_queue_stats') as SyncQueueStats) : null;
  },
  async subscriptionCapabilities(): Promise<SubscriptionCapabilities | null> {
    const inv = await getInvoke();
    return inv ? (await inv('subscription_capabilities') as SubscriptionCapabilities) : null;
  },
  async subscriptionOutboxStats(): Promise<SubscriptionOutboxStats | null> {
    const inv = await getInvoke();
    return inv ? (await inv('subscription_outbox_stats') as SubscriptionOutboxStats) : null;
  },
  async syncPendingConnection(): Promise<PendingConnection | null> {
    const inv = await getInvoke();
    return inv ? (await inv('sync_pending_connection') as PendingConnection | null) : null;
  },
  async syncDismissPendingConnection(): Promise<void> {
    const inv = await getInvoke();
    if (inv) await inv('sync_dismiss_pending_connection');
  },

  /* ---- AI 引擎（7） ---- */
  async saveAiConfig(value: string): Promise<null> {
    const inv = await getInvoke();
    if (!inv) return null;
    const result = await inv('save_ai_config', { value }) as null;
    aiCacheInvalidated?.();
    return result;
  },
  async getAiConfig(): Promise<string | null> {
    const inv = await getInvoke();
    return inv ? (await inv('get_ai_config') as string | null) : null;
  },
  async aiListModels(baseUrl: string, apiKey: string): Promise<string[] | null> {
    const inv = await getInvoke();
    if (!inv) return null;
    const raw = (await inv('ai_list_models', { baseUrl, apiKey })) as unknown;
    if (Array.isArray(raw)) return raw as string[];
    throw new Error(String(raw));
  },
  async aiSummarize(
    articleId: number,
    onDelta: (text: string) => void,
    onDone: () => void,
    canStart?: () => boolean,
  ): Promise<string | null> {
    const inv = await getInvoke();
    if (!inv) return null;
    const { Channel } = await import('@tauri-apps/api/core');
    const channel = new Channel<Record<string, unknown>>();
    channel.onmessage = (msg) => {
      const m = msg as { type?: string; data?: unknown };
      if (m.type === 'delta') onDelta(String(m.data ?? ''));
      else if (m.type === 'done') onDone();
    };
    if (canStart && !canStart()) return null;
    return (await inv('ai_summarize', { articleId, onChannel: channel })) as string;
  },
  async aiTranslate(
    articleId: number,
    onDelta: (text: string) => void,
    onDone: () => void,
    canStart?: () => boolean,
  ): Promise<string | null> {
    const inv = await getInvoke();
    if (!inv) return null;
    const { Channel } = await import('@tauri-apps/api/core');
    const channel = new Channel<Record<string, unknown>>();
    channel.onmessage = (msg) => {
      const m = msg as { type?: string; data?: unknown };
      if (m.type === 'delta') onDelta(String(m.data ?? ''));
      else if (m.type === 'done') onDone();
    };
    if (canStart && !canStart()) return null;
    return (await inv('ai_translate', { articleId, onChannel: channel })) as string;
  },
  async aiCacheCheck(articleId: number): Promise<AiCacheCheckResult | null> {
    const inv = await getInvoke();
    return inv ? (await inv('ai_cache_check', { articleId }) as AiCacheCheckResult) : null;
  },
  async aiClearCache(articleId: number, product: 'summary' | 'translation'): Promise<null> {
    const inv = await getInvoke();
    return inv ? (await inv('ai_clear_cache', { articleId, product }) as null) : null;
  },

  /* ---- OPML、SMTC 与便携备份（8） ---- */
  async opmlImport(content: string): Promise<{ imported: number; skipped: number } | null> {
    const inv = await getInvoke();
    if (!inv) return null;
    return (await inv('opml_import', { content })) as { imported: number; skipped: number };
  },
  async opmlExport(): Promise<string | null> {
    const inv = await getInvoke();
    return inv ? (await inv('opml_export') as string) : null;
  },
  async mediaUpdateFull(
    title: string,
    show: string,
    durationSec: number,
    positionSec: number,
    playing: boolean,
  ): Promise<void> {
    const inv = await getInvoke();
    if (inv) await inv('media_update_full', { title, show, durationSec, positionSec, playing });
  },
  async mediaStop(): Promise<void> {
    const inv = await getInvoke();
    if (inv) await inv('media_stop');
  },
  async choosePortableBackupFile(save: boolean): Promise<string | null> {
    const inv = await getInvoke();
    if (!inv) throw new Error('仅 Windows 客户端可用');
    return await inv('choose_portable_backup_file', { save }) as string | null;
  },
  async exportPortableBackup(path: string): Promise<PortableBackupInfo> {
    const inv = await getInvoke();
    if (!inv) throw new Error('仅 Windows 客户端可用');
    return await inv('export_portable_backup', { path }) as PortableBackupInfo;
  },
  async previewPortableBackup(path: string): Promise<PortableBackupPreview> {
    const inv = await getInvoke();
    if (!inv) throw new Error('仅 Windows 客户端可用');
    return await inv('preview_portable_backup', { path }) as PortableBackupPreview;
  },
  async restorePortableBackup(path: string, expectedDigest: string): Promise<PortableBackupInfo> {
    const inv = await getInvoke();
    if (!inv) throw new Error('仅 Windows 客户端可用');
    const result = await inv('restore_portable_backup', { path, expectedDigest }) as PortableBackupInfo;
    aiCacheInvalidated?.();
    return result;
  },
};

/* ============================================================
   2.0 camelCase 行类型 → 前端实体模型适配
   ============================================================ */

export function parseTs(iso: string | null): number {
  if (!iso) return 0;
  const m = /^(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}):(\d{2})/.exec(iso);
  if (m) {
    return Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]), Number(m[4]), Number(m[5]), Number(m[6]));
  }
  const t = Date.parse(iso);
  return Number.isNaN(t) ? 0 : t;
}

export function feedRowToItem(row: FeedRow): FeedItem {
  return {
    id: String(row.id),
    origin: row.origin,
    fetchPolicy: row.fetchPolicy,
    remoteId: row.remoteId,
    active: row.active,
    subscriptionState: row.subscriptionState,
    effectiveLayout: row.effectiveLayout === 'inherit' ? undefined : row.effectiveLayout,
    name: row.title,
    url: row.feedUrl,
    favicon: row.faviconUrl ?? '',
    layout: row.layout as FeedItem['layout'],
    summaryMode: normalizeFeedAiMode(row.summaryMode),
    translateMode: normalizeFeedAiMode(row.translateMode),
    fetchFailed: row.fetchFailed,
  };
}

export function folderRowsToCategories(folders: FolderRow[], feeds: FeedRow[]): CategoryGroup[] {
  return folders.map((f) => {
    const own = feeds.filter((x) => x.folderId === f.id);
    return {
      id: `cat-${f.id}`,
      name: f.name,
      position: f.position,
      collapsed: f.collapsed,
      settingsCollapsed: false,
      layout: f.layout as CategoryGroup['layout'],
      summaryMode: normalizeFeedAiMode(f.summaryMode),
      translateMode: normalizeFeedAiMode(f.translateMode),
      feeds: own.map(feedRowToItem),
    };
  });
}

export function articleRowToEntry(row: ArticleListItemRow): ArticleEntry {
  return {
    id: String(row.id),
    feedId: String(row.feedId),
    title: row.title,
    publishedAt: parseTs(row.publishedAt),
    firstSeenAt: row.firstSeenAt ? parseTs(row.firstSeenAt) : undefined,
    publishedAtSource: row.publishedAtSource ?? 'feed',
    isRead: row.isRead,
    isStarred: row.isStarred,
    retained: row.retained,
    bodyMissing: row.bodyMissing,
    imageCount: row.imageCount,
    mediaRevision: row.mediaRevision,
    tags: [],
    displayOrigin: row.displayOrigin,
    remoteId: row.remoteId,
    snippet: row.snippet,
    author: row.author ?? '',
    cover: row.imageUrl ?? undefined,
    imageUrl: row.galleryFirstImageUrl ?? undefined,
    enclosureUrl: row.enclosureUrl ?? undefined,
    durationSec: row.durationSec ?? undefined,
    url: row.url ?? undefined,
    urlKnown: row.url !== undefined,
    aiSummary: row.aiSummary ?? '',
    translatedContent: row.translatedContent ?? '',
    fulltextExtracted: row.fulltextExtracted ?? false,
    contentId: row.contentId ?? null,
    contentRevision: row.contentRevision ?? 0,
    aiSummarySig: row.aiSummarySig ?? null,
    translatedSig: row.translatedSig ?? null,
  };
}
