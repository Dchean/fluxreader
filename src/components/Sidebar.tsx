import { useEffect, useState } from 'react';
import { useShallow } from 'zustand/react/shallow';
import {
  useAppStore,
  CONTENT_LAYOUTS,
  LAYOUT_NAMES,
  VIEW_NAMES,
  selectViewCounts,
  selectTreeCounts,
  resolveFeedLayout,
} from '../store';
import { Icons } from './icons';
import { SYNC_SUCCESS_LABEL_MS, syncPillView } from '../lib/syncPill';
import type { ContentLayoutType, ViewFilterType } from '../types';
import styles from './Sidebar.module.css';
import ctrl from './controls.module.css';

/* ============================================================
   Sidebar —— 视图过滤 / 内容布局 / 订阅树 / 同步状态 / 设置入口
   对应原型 §4.1 与规范 §4.1

   计数口径（统一）：
   - 视图角标 = 当前布局 × 订阅范围 下的 all/today/unread/starred 数
   - 树角标（全部行/分类行/订阅源行）= 该行在「当前布局 × 当前视图」
     筛选下的条目数 —— 与列表内容同源，点进去看到的就是这个数
   ============================================================ */

const VIEW_ITEMS: { id: ViewFilterType; label: string; icon: () => React.ReactElement }[] = [
  { id: 'all', label: VIEW_NAMES.all, icon: Icons.layers },
  { id: 'today', label: VIEW_NAMES.today, icon: Icons.clock },
  { id: 'unread', label: VIEW_NAMES.unread, icon: Icons.unreadDot },
  { id: 'starred', label: VIEW_NAMES.starred, icon: Icons.star },
];

const LAYOUT_ITEMS: { id: ContentLayoutType; label: string; icon: () => React.ReactElement }[] = CONTENT_LAYOUTS.map(
  (id) => ({ id, label: LAYOUT_NAMES[id], icon: Icons[id] }),
);

/** 订阅源 favicon：加载失败回退到与「无 favicon」相同的 dot 占位（TASK-100 U6）。
 *  此前 onError 直接 display:none，行首留空槽——同一概念（favicon 不可用）两种视觉。 */
function FeedFavicon({ src }: { src: string }) {
  const [failed, setFailed] = useState(false);
  if (!src || failed) {
    return <span className={ctrl['feed-favicon-fallback']}><Icons.dot /></span>;
  }
  return (
    <img
      src={src}
      className={ctrl['feed-favicon']}
      alt=""
      loading="lazy"
      referrerPolicy="no-referrer"
      onError={() => setFailed(true)}
    />
  );
}

export function Sidebar() {
  const categories = useAppStore((s) => s.categories);
  const activeContentLayout = useAppStore((s) => s.activeContentLayout);
  const activeViewFilter = useAppStore((s) => s.activeViewFilter);
  const activeFeedFilter = useAppStore((s) => s.activeFeedFilter);
  const syncStatus = useAppStore((s) => s.syncStatus);
  const syncFailure = useAppStore((s) => s.syncFailure);
  const backgroundSyncing = useAppStore((s) => s.backgroundSyncing);
  const syncConnected = useAppStore((s) => s.syncConnected);
  const syncAccount = useAppStore((s) => s.syncAccount);
  const syncProtocol = useAppStore((s) => s.syncProtocol);
  const syncLastSync = useAppStore((s) => s.syncLastSync);
  const syncSucceededAt = useAppStore((s) => s.syncSucceededAt);
  /* TASK-116 四态展示：队列统计（等待/部分失败），启动装载与同步完成后的 reload 刷新 */
  const syncWaiting = useAppStore((s) => s.syncWaiting);
  const syncFailed = useAppStore((s) => s.syncFailed);
  const syncBindableRetry = useAppStore((s) => s.syncBindableRetry);
  const syncExpiredUnconfirmed = useAppStore((s) => s.syncExpiredUnconfirmed);
  const syncQueueLastError = useAppStore((s) => s.syncQueueLastError);
  const subOutboxStats = useAppStore((s) => s.subOutboxStats);

  const selectLayout = useAppStore((s) => s.selectLayout);
  const selectView = useAppStore((s) => s.selectView);
  const selectFeed = useAppStore((s) => s.selectFeed);
  const openSearch = useAppStore((s) => s.openSearch);
  const openSettings = useAppStore((s) => s.openSettings);
  const openSettingsTab = useAppStore((s) => s.openSettingsTab);
  const openNewCategoryModal = useAppStore((s) => s.openNewCategoryModal);
  const openAddFeedModal = useAppStore((s) => s.openAddFeedModal);
  const openEditFeedModal = useAppStore((s) => s.openEditFeedModal);
  const openRenameCatModal = useAppStore((s) => s.openRenameCatModal);
  const refreshOneFeed = useAppStore((s) => s.refreshOneFeed);
  const toggleFolderCollapse = useAppStore((s) => s.toggleFolderCollapse);
  const toggleAllFolders = useAppStore((s) => s.toggleAllFolders);
  const triggerManualSync = useAppStore((s) => s.triggerManualSync);
  /* OPT-017E：错误中心入口（重试入口持久可达——toast 上限/退场不得挤掉它） */
  const errors = useAppStore((s) => s.errors);
  const openErrorCenter = useAppStore((s) => s.openErrorCenter);

  /* 返回新引用的派生 selector 必须包 useShallow，否则 useSyncExternalStore 无限重渲染 */
  const badge = useAppStore(useShallow(selectViewCounts));
  const treeCounts = useAppStore(useShallow(selectTreeCounts));

  /* 同步中每秒刷新一次；成功文案到期由独立 timeout 触发重渲染。 */
  const [syncClock, setSyncClock] = useState(() => Date.now());
  useEffect(() => {
    if (syncStatus !== 'syncing' && !backgroundSyncing) return;
    const timer = setInterval(() => setSyncClock(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [syncStatus, backgroundSyncing]);
  useEffect(() => {
    if (syncSucceededAt == null) return;
    const now = Date.now();
    const remaining = SYNC_SUCCESS_LABEL_MS - (now - syncSucceededAt);
    if (remaining <= 0) {
      return;
    }
    const timer = setTimeout(() => setSyncClock(Date.now()), remaining + 20);
    return () => clearTimeout(timer);
  }, [syncSucceededAt]);

  /* 仅展示与当前布局匹配的分类组及其子源（分类布局匹配 or 任一子源覆盖匹配） */
  const filteredCategories = categories.filter(
    (c) => c.layout === activeContentLayout || c.feeds.some((f) => resolveFeedLayout(f, c.layout) === activeContentLayout),
  );

  /* 常驻文案只表达账户/同步态；数量与原因收进 tooltip 和 aria 详情。 */
  const syncView = syncPillView({
    syncStatus,
    backgroundSyncing,
    syncConnected,
    account: syncAccount,
    protocol: syncProtocol,
    lastSync: syncLastSync,
    waiting: syncWaiting,
    failed: syncFailed,
    bindableRetry: syncBindableRetry,
    expiredUnconfirmed: syncExpiredUnconfirmed,
    subscription: subOutboxStats,
    succeededAt: syncSucceededAt,
    lastError: syncFailure?.message ?? syncQueueLastError,
    now: syncSucceededAt != null && syncClock < syncSucceededAt
      ? syncSucceededAt
      : syncClock,
  });

  return (
    <aside className={styles['sidebar']} data-sidebar="true">
      <div className={styles['sidebar-fixed-top']}>
        <div className={styles['sidebar-brand']}>
          <img className={styles['brand-icon']} src="/logo.svg" alt="FluxReader" draggable={false} />
          <div>
            <div className={styles['brand-name']}>FluxReader</div>
            <div className={styles['brand-badge']}>Local-First</div>
          </div>
        </div>

        <button type="button" className={styles['sidebar-search-pill']} data-search-pill="true" onClick={openSearch}>
          <Icons.search />
          <span>全局搜索…</span>
          <span className={ctrl['kbd-tag']}>Ctrl+K</span>
        </button>

        {/* Section 1: 视图 */}
        <div className={styles['nav-section-title']}>视图</div>
        {VIEW_ITEMS.map((v) => (
          <button
            key={v.id}
            className={`${styles['nav-tab-item']} ${activeViewFilter === v.id ? styles['active-view'] : ''}`}
            onClick={() => selectView(v.id)}
            aria-pressed={activeViewFilter === v.id}
          >
            <span className={styles['nav-icon']}><v.icon /></span>
            <span>{v.label}</span>
            <span className={styles['count-badge']}>{badge[v.id]}</span>
          </button>
        ))}

        {/* Section 2: 内容布局 */}
        <div className={styles['nav-section-title']} style={{ marginTop: 6 }}>内容布局</div>
        {LAYOUT_ITEMS.map((l) => (
          <button
            key={l.id}
            className={`${styles['nav-tab-item']} ${activeContentLayout === l.id ? styles['active-layout'] : ''}`}
            onClick={() => selectLayout(l.id)}
            aria-pressed={activeContentLayout === l.id}
          >
            <span className={styles['nav-icon']}><l.icon /></span>
            <span>{l.label}</span>
          </button>
        ))}

        {/* Section 3: 订阅源工具栏 */}
        <div className={styles['nav-section-title']} style={{ marginTop: 6 }}>
          <span>订阅源</span>
          <div className={styles['feed-header-actions']}>
            <button className={styles['icon-sub-btn']} onClick={toggleAllFolders} title="展开/收起全部">
              <Icons.eye />
            </button>
            <button className={styles['icon-sub-btn']} onClick={openNewCategoryModal} title="新建分类">
              <Icons.newFolder />
            </button>
            <button
              className={styles['icon-sub-btn']}
              onClick={() => openAddFeedModal(categories[0]?.id ?? '')}
              title="添加订阅源"
            >
              <Icons.plus />
            </button>
          </div>
        </div>
      </div>

      {/* 中部滚动订阅树 */}
      <div className={styles['sidebar-scrollable-feeds']}>
        <button
          className={`${styles['feed-leaf-item']} ${styles['feed-all-row']} ${activeFeedFilter === 'all' ? styles['active-feed'] : ''}`}
          onClick={() => selectFeed('all')}
          aria-current={activeFeedFilter === 'all' ? 'true' : undefined}
        >
          <div className={styles['feed-leaf-name']}>
            <span className={ctrl['feed-favicon-fallback']}><Icons.grid /></span>
            <span className={styles['feed-leaf-title']} style={{ fontWeight: 600 }}>全部订阅源</span>
          </div>
          <span className={styles['feed-count-badge']}>{treeCounts.get('all') ?? 0}</span>
        </button>

        {filteredCategories.length === 0 && (
          <div style={{ fontSize: 11, color: 'var(--text-tertiary)', padding: '10px 8px' }}>
            该布局下暂无分类
          </div>
        )}

        {filteredCategories.map((cat) => {
          const matchingFeeds = cat.feeds.filter(
            (f) => resolveFeedLayout(f, cat.layout) === activeContentLayout,
          );
          return (
            <div className={styles['feed-group-tree']} key={cat.id}>
              <div className={`${styles['feed-folder-header']} ${activeFeedFilter === cat.id ? styles['active-feed'] : ''}`}>
                <button
                  type="button"
                  className={styles['feed-folder-title']}
                  onClick={() => selectFeed(cat.id)}
                  aria-current={activeFeedFilter === cat.id ? 'true' : undefined}
                >
                  <span className={styles['nav-icon']}><Icons.folder /></span>
                  <span>{cat.name}</span>
                </button>
                <div className={styles['feed-folder-right']}>
                  <span className={styles['feed-count-badge']} title="当前筛选下的条数">{treeCounts.get(cat.id) ?? 0}</span>
                  <button
                    className={styles['feed-row-act-btn']}
                    onClick={(e) => {
                      e.stopPropagation();
                      openRenameCatModal(cat.id);
                    }}
                    title="重命名分类"
                  >
                    <Icons.edit />
                  </button>
                  <button
                    className={`${styles['folder-chevron-btn']} ${cat.collapsed ? styles['collapsed'] : ''}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      toggleFolderCollapse(cat.id);
                    }}
                    title={cat.collapsed ? '展开' : '收起'}
                    aria-expanded={!cat.collapsed}
                  >
                    <Icons.chevronDown />
                  </button>
                </div>
              </div>
              {!cat.collapsed && (
                <div className={styles['feed-sub-list']}>
                  {matchingFeeds.map((f) => (
                    <div
                      key={f.id}
                      className={`${styles['feed-leaf-item']} ${activeFeedFilter === f.id ? styles['active-feed'] : ''}`}
                      title={f.name}
                      data-ctx="feed"
                      data-feed-row="true"
                      data-id={f.id}
                      data-cat={cat.id}
                      onClick={(e) => {
                        const target = e.target as Element;
                        if (target.closest('button, [role="menu"], [role="menuitem"]')) return;
                        selectFeed(f.id);
                      }}
                    >
                      <button
                        type="button"
                        className={styles['feed-leaf-select']}
                        data-feed-select="true"
                        onClick={() => selectFeed(f.id)}
                        aria-current={activeFeedFilter === f.id ? 'true' : undefined}
                      >
                        <span className={styles['feed-leaf-name']}>
                          <FeedFavicon src={f.favicon ?? ''} />
                          <span className={styles['feed-leaf-title']}>{f.name}</span>
                          {f.fetchFailed && (
                            <span
                              className={styles['feed-error-dot']}
                              title="最近一次抓取失败"
                            >
                              ⚠
                            </span>
                          )}
                        </span>
                        <span className={styles['feed-count-badge']} title="当前筛选下的条数">{treeCounts.get(f.id) ?? 0}</span>
                      </button>
                      <span className={styles['feed-leaf-actions']} data-feed-actions="true">
                        <button
                          type="button"
                          className={styles['feed-row-act-btn']}
                          onClick={(e) => {
                            e.stopPropagation();
                            refreshOneFeed(f.id);
                          }}
                          title="刷新此源"
                          aria-label={`刷新订阅源 ${f.name}`}
                          data-feed-action="refresh"
                        >
                          <Icons.refresh />
                        </button>
                        <button
                          type="button"
                          className={styles['feed-row-act-btn']}
                          onClick={(e) => {
                            e.stopPropagation();
                            openEditFeedModal(f.id);
                          }}
                          title="编辑订阅源"
                          aria-label={`编辑订阅源 ${f.name}`}
                          data-feed-action="edit"
                        >
                          <Icons.edit />
                        </button>
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          );
        })}
      </div>

      {/* 底部固定区 */}
      <div className={styles['sidebar-fixed-bottom']}>
        {/* OPT-017E：错误中心入口——仅在有待处理错误时渲染（条目清空即消失）；
            点击打开面板，逐条可重试/忽略。不占常驻空间、不与 toast 角标互挤。 */}
        {errors.length > 0 && (
          <button
            className={styles['sidebar-error-center']}
            onClick={openErrorCenter}
            title="查看失败记录与重试入口"
          >
            <Icons.notification />
            <span>错误中心</span>
            <span className={styles['error-center-badge']}>{errors.length}</span>
          </button>
        )}
        <div className={`${styles['sync-status-row']}${styles[`sync-status-row--${syncView.tone}`] ? ` ${styles[`sync-status-row--${syncView.tone}`]}` : ''}`}>
          <button
            type="button"
            className={styles['sync-indicator-button']}
            data-sync-indicator="true"
            onClick={() => {
              void triggerManualSync();
            }}
            disabled={syncView.busy}
            aria-label={syncView.syncAriaLabel}
            aria-busy={syncView.busy}
            title={syncView.title}
          >
            <span className={`${styles['sync-dot']} ${styles[`sync-dot--${syncView.tone}`]}`} aria-hidden="true" />
          </button>
          <button
            type="button"
            className={styles['sync-status-pill']}
            data-sync-pill="true"
            onClick={() => openSettingsTab('sync')}
            aria-label={syncView.settingsAriaLabel}
            title={syncView.title}
          >
            <span>{syncView.label}</span>
          </button>
          <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">
            {syncView.announcement}
          </span>
        </div>
        <button className={styles['nav-tab-item']} onClick={openSettings}>
          <span className={styles['nav-icon']}><Icons.settings /></span>
          <span>设置中心</span>
          <span className={ctrl['kbd-tag']}>Ctrl+,</span>
        </button>
      </div>
    </aside>
  );
}
