import { useEffect, useState } from 'react';
import { useAppStore, selectVisibleEntries } from './store';
import { Sidebar } from './components/Sidebar';
import { Timeline } from './components/Timeline';
import { Reader } from './components/Reader';
import { PlayerBar } from './components/PlayerBar';
import { SettingsModal } from './components/SettingsModal';
import { SearchModal, Lightbox, NewCategoryModal, AddFeedModal, EditFeedModal, RenameCategoryModal, CloseAskDialog } from './components/Overlays';
import { ErrorCenterDialog } from './components/ErrorCenter';
import { ContextMenuHost } from './components/ContextMenu';
import { ErrorBoundary } from './components/ErrorBoundary';
import { useTauriEvent } from './components/useTauriEvent';
import { Modal, hasOpenOverlay } from './ui';
import { anyOverlayOpen, isInteractiveSpaceTarget, shouldYieldToOverlay } from './components/shortcutYield';
import { jkLayoutAllowed, jkNextIndex } from './lib/jkNavigation';
import {
  api,
  closeWindow,
  minimizeWindow,
  toggleMaximizeWindow,
  type AppCloseAskPayload,
  type LibraryUpdatedPayload,
  type PlayerMediaPayload,
  type RetentionHealthPayload,
  type SyncActivityPayload,
  type SyncErrorPayload,
  type SyncOutboxPayload,
  type SyncQueuePayload,
} from './lib/api';
import type { BackendSyncActivityEvent } from './store/types';
import { getSettingNumericRange } from './store/settingsValidation';
import { localDayBounds } from './store/readingSession';
import styles from './App.module.css';
import ctrl from './components/controls.module.css';
import overlayStyles from './components/Overlays.module.css';
/* ============================================================
   Application Shell

   窗口控制与宿主事件均由 src/lib/api.ts 统一收口；
   浏览器开发模式下降级为无操作，避免报错。
   ============================================================ */

export default function App() {
  const activeContentLayout = useAppStore((s) => s.activeContentLayout);
  const themeMode = useAppStore((s) => s.settings.themeMode);
  const palette = useAppStore((s) => s.settings.palette);
  const listWidth = useAppStore((s) => s.settings.listWidth);
  const settingsSchema = useAppStore((s) => s.settingsSchema);
  /* TASK-067 N9：拖动期间的本地列宽（松手前不落库） */
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const effectiveListWidth = dragWidth ?? listWidth;
  const updateSettings = useAppStore((s) => s.updateSettings);
  const toasts = useAppStore((s) => s.toasts);
  const playerActive = useAppStore((s) => s.player.isActive);
  const playerExpanded = useAppStore((s) => s.playerExpanded);
  const dataLoading = useAppStore((s) => s.dataLoading);
  const bootstrapError = useAppStore((s) => s.bootstrapError);
  const libraryRestoreBusy = useAppStore((s) => s.libraryRestoreBusy);
  const libraryGeneration = useAppStore((s) => s.libraryGeneration);
  const portablePhase = useAppStore((s) => s.portableBackup.busy);

  useEffect(() => {
    // 在任何全局/浮层快捷键之前处理。Tab 仍交给恢复对话框的 focus trap。
    const blockDuringRestore = (event: KeyboardEvent) => {
      if (!useAppStore.getState().libraryRestoreBusy || event.key === 'Tab') return;
      event.preventDefault(); event.stopImmediatePropagation();
    };
    window.addEventListener('keydown', blockDuringRestore, true);
    return () => window.removeEventListener('keydown', blockDuringRestore, true);
  }, []);

  // 日界刷新只更新当前会话属性/计数；下一次显式导航才捕获新的“今天”成员。
  useEffect(() => {
    let day = localDayBounds().dayStartMs;
    let timer: ReturnType<typeof setTimeout>;
    const checkDay = () => {
      const next = localDayBounds();
      if (next.dayStartMs !== day) {
        day = next.dayStartMs;
        const state = useAppStore.getState();
        if (state.dataMode === 'tauri' && !state.dataLoading) {
          void state.reloadFromBackend({ keepReadingPosition: true }).catch(() => { /* 刷新自身报告失败 */ });
        }
      }
      clearTimeout(timer);
      timer = setTimeout(checkDay, Math.max(1, next.dayEndMs - Date.now()));
    };
    checkDay();
    window.addEventListener('focus', checkDay);
    document.addEventListener('visibilitychange', checkDay);
    return () => {
      clearTimeout(timer);
      window.removeEventListener('focus', checkDay);
      document.removeEventListener('visibilitychange', checkDay);
    };
  }, []);

  /* ---------- 数据源装载：Tauri 环境从 SQLite 拉全量；浏览器保持 mock ---------- */
  useEffect(() => {
    /* 设置恢复与来源/计数元数据并行；完整成员查询等待启动筛选接受，随后原子落地。 */    void useAppStore.getState().bootstrapFromBackend();
  }, []);

  /* ---------- 2.0 语义事件总线（8 类宿主事件统一收口） ---------- */
  useTauriEvent<LibraryUpdatedPayload>('library:updated', (e) => {
    if (!e || e.kind === 'portableRestore' || useAppStore.getState().libraryRestoreBusy) return;
    void useAppStore.getState().reloadFromBackend({ keepReadingPosition: true }).catch(() => { /* 失败已可见（reloadFromBackend 内 toast） */ });
    if (e.kind === 'feedRefresh') {
      if (e.newArticles > 0) {
        useAppStore.getState().showToast(`后台刷新：新文章 ${e.newArticles} 篇`);
      } else if (e.failedFeeds > 0) {
        useAppStore.getState().showToast(`后台刷新：${e.failedFeeds} 个源抓取失败`);
      }
    }
  });

  useTauriEvent<SyncActivityPayload>('sync:activity', (event) => {
    useAppStore.getState().applyBackendSyncActivity(event as BackendSyncActivityEvent);
  });

  useTauriEvent<SyncQueuePayload>('sync:queue', (e) => {
    useAppStore.getState().applySyncQueueChanged(e);
  });

  useTauriEvent<SyncErrorPayload>('sync:error', (e) => {
    const message = e?.message?.trim() || '状态同步失败';
    useAppStore.getState().showToast(message, {
      label: '重试',
      key: 'sync:instant-push',
      run: () => { void useAppStore.getState().triggerManualSync(); },
    });
  });

  useTauriEvent<SyncOutboxPayload>('sync:outbox', (e) => {
    useAppStore.getState().applySubscriptionOutboxChanged(e);
  });

  useTauriEvent<PlayerMediaPayload>('player:media', (e) => {
    if (useAppStore.getState().libraryRestoreBusy) return;
    const action = e?.action;
    if (action === 'play' || action === 'pause' || action === 'toggle' || action === 'stop') {
      useAppStore.getState().applyMediaAction(action);
    }
  });

  useTauriEvent<AppCloseAskPayload>('app:close-ask', (e) => {
    useAppStore.setState({ closeAskVisible: true, contextMenuOpen: false });
    if (e?.requestId) {
      void api.appAckClose(e.requestId).catch(() => {});
    }
  });

  useTauriEvent<RetentionHealthPayload>('retention:health', (e) => {
    useAppStore.getState().setRetentionHealth(e);
  });

  /* ---------- 主题引擎：data-theme × data-palette 应用到 <html> ---------- */
  useEffect(() => {
    const root = document.documentElement;
    root.setAttribute('data-palette', palette);
    if (themeMode === 'auto') {
      const mq = window.matchMedia('(prefers-color-scheme: dark)');
      root.setAttribute('data-theme', mq.matches ? 'dark' : 'light');
      const onChange = (e: MediaQueryListEvent) => root.setAttribute('data-theme', e.matches ? 'dark' : 'light');
      mq.addEventListener('change', onChange);
      return () => mq.removeEventListener('change', onChange);
    }
    root.setAttribute('data-theme', themeMode);
  }, [themeMode, palette]);

  /* ---------- 全局快捷键 ---------- */
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return;
      const s = useAppStore.getState();
      const target = e.target as HTMLElement;
      const inInput = target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable;

      if (e.ctrlKey && !e.altKey && !e.metaKey && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (s.searchOpen) s.closeSearch(); else s.openSearch();
        return;
      }
      if (e.ctrlKey && !e.altKey && !e.metaKey && e.key === ',') {
        e.preventDefault();
        if (s.settingsOpen) s.closeSettings(); else s.openSettings();
        return;
      }
      if (e.key === 'Escape') {
        /* IME 守卫：输入法合成期（isComposing / keyCode 229）取消选词，不得关闭浮层或阅读器。
           所有浮层的 Escape 关闭均由 src/ui/overlayStack.ts 在 window 捕获阶段按层级统一消费；
           此处仅作为无浮层打开时的阅读器取消选中兜底。 */
        if (e.isComposing || e.keyCode === 229) return;
        if (hasOpenOverlay()) return;
        if (s.activeArticleId) s.clearReaderSelection();
        return;
      }
      // 已声明的组合键在上方消费；其它修饰组合不能降级为背后的单键动作。
      if (inInput || e.ctrlKey || e.metaKey || e.altKey) return;

      /* P3[F2]（REQ-104）：任一浮层打开时，**单键快捷键**（S/M/J/K）一律让路。
         此前只有 Space 判断了 defaultPrevented，S/M/J/K 不看浮层状态——设置页、
         搜索框、各类弹窗打开时，焦点若不在输入框上，按 S/M 会作用到**浮层背后的
         当前文章**（改了它的收藏/已读却看不见），J/K 还会在背后切换文章。
         OPT-012：补上「关闭确认框」（closeAskVisible）——它此前漏出浮层清单，
         确认框打开时单键同样会作用到背后文章；Esc 仍走上方专门分支（不改语义）。
         Ctrl+K / Ctrl+, / Escape 属浮层自身操作，在此判断之前已处理，不受影响。
         判据已抽成纯函数 shouldYieldToOverlay（src/components/shortcutYield.ts），
         浮层集合由同模块的 anyOverlayOpen 按 OVERLAY_SOURCES 清单求值，
         两者均由回归网直接断言——此前内联在这里，属「改了行为却无法断言」的覆盖缺口
         （审查 TASK-081-F2 登记的遗留）。 */
      const overlayOpen =
        hasOpenOverlay() ||
        anyOverlayOpen({
          searchOpen: s.searchOpen,
          contextMenuOpen: s.contextMenuOpen,
          settingsOpen: s.settingsOpen,
          newCategoryModalOpen: s.newCategoryModalOpen,
          addFeedModalOpen: s.addFeedModalOpen,
          editFeedModalOpen: s.editFeedModalOpen,
          renameCatModalOpen: s.renameCatModalOpen,
          lightboxUrl: s.lightboxUrl,
          playerExpanded: s.playerExpanded,
          playerActive: s.player.isActive,
          closeAskVisible: s.closeAskVisible,
          errorCenterOpen: s.errorCenterOpen,
        });
      if (shouldYieldToOverlay(overlayOpen, e.key, e.ctrlKey || e.metaKey || e.altKey) === 'yield') {
        return;
      }

      /* Space：播放器激活时播放/暂停（快捷键表承诺）。
         原生交互控件（按钮/链接/表单/菜单项等）拥有自己的 Space 语义，必须
         整体让路；卡片虽常带 role=button，但不在此清单内，仍交给播放器全局
         切换。defaultPrevented 继续兜住更具体的自定义控件处理器。
         只在此分支判断，不动其它快捷键的既有语义。 */
      if (e.key === ' ' && s.player.isActive) {
        if (e.defaultPrevented || isInteractiveSpaceTarget(target)) return;
        e.preventDefault();
        s.togglePlayerPlay();
        return;
      }

      if ((e.key === 's' || e.key === 'S') && s.activeArticleId) {
        s.toggleCurrentStar();
        return;
      }
      if ((e.key === 'm' || e.key === 'M') && s.activeArticleId) {
        s.toggleCurrentReadStatus();
        return;
      }
      /* J/K 键盘流：五布局统一选中；文章分区同时打开正文。activeArticleId 变化后由
         Timeline 负责目标卡入窗 + DOM focus + aria-current；门控与推进判定
         仍收口在纯函数 jkLayoutAllowed/jkNextIndex，回归网直接断言真值表、
         五布局 store 模拟与真实组件焦点。 */
      if (e.key === 'j' || e.key === 'J' || e.key === 'k' || e.key === 'K') {
        if (!jkLayoutAllowed(s.activeContentLayout)) return;
        const items = selectVisibleEntries(s);
        const curIdx = items.findIndex((a) => a.id === s.activeArticleId);
        const nextIdx = jkNextIndex(items.length, curIdx, e.key === 'j' || e.key === 'J');
        if (nextIdx >= 0 && items[nextIdx]) s.selectArticle(items[nextIdx].id);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  const layoutMode = activeContentLayout === 'article' ? '3col' : '2col';
  const gridClass = activeContentLayout === 'article' ? styles['layout-3col'] : styles['layout-2col'];
  const toastPlayerOffset = playerActive ? (playerExpanded ? 'expanded' : 'mini') : 'none';

  /* 列表列宽拖动：拖动分隔条调整文章列表列宽（280–420px），松手持久化。
     视口过窄时 CSS 还会按 37vw 收缩，保证阅读列不被固定列宽挤没。
     TASK-067 N9：拖动期间只更新本地拖拽态——此前 onMove 每像素调一次
     updateSettings（整包序列化 + set_setting IPC + 全 App 重渲染），一次拖动
     几十上百次写库；松手才一次性持久化。 */
  const startDragListWidth = (e: React.MouseEvent) => {
    e.preventDefault();
    const [minListWidth, maxListWidth] = getSettingNumericRange(settingsSchema, 'listWidth');
    const startX = e.clientX;
    const startWidth = Math.min(maxListWidth, listWidth);
    const onMove = (ev: MouseEvent) => {
      setDragWidth(Math.min(maxListWidth, Math.max(minListWidth, startWidth + (ev.clientX - startX))));
    };
    const onUp = () => {
      window.removeEventListener('mousemove', onMove);
      window.removeEventListener('mouseup', onUp);
      setDragWidth((w) => {
        if (w != null) updateSettings({ listWidth: Math.round(w) });
        return null;
      });
    };
    window.addEventListener('mousemove', onMove);
    window.addEventListener('mouseup', onUp);
  };

  return (
    <>
      {/* 浮动窗口控制（Tauri 无边框窗口的原生控制） */}
      <div className={styles['immersive-win-controls']}>
        <button className={ctrl['win-btn']} title="最小化" onClick={minimizeWindow}>—</button>
        <button className={ctrl['win-btn']} title="最大化/还原" onClick={toggleMaximizeWindow}>□</button>
        <button className={`${ctrl['win-btn']} ${ctrl['close']}`} title="关闭" disabled={libraryRestoreBusy} onClick={closeWindow}>✕</button>
      </div>

      {/* 产品树错误边界：主内容 + 浮层 + toast 崩溃时出全屏兜底态；
          窗口控制留在边界外——无边框窗口在崩溃态下仍必须能最小化/关闭。
          Note: 归因与分层取舍见 .agents/decisions.md */}
      <ErrorBoundary>
        <div inert={libraryRestoreBusy} style={{ display: 'contents' }}>
        <div
          className={`${styles['app-root']} ${gridClass}`}
          id="appRoot"
          data-layout={layoutMode}
          style={{ '--list-width': `${effectiveListWidth}px` } as React.CSSProperties}
        >
          {/* 首屏加载骨架：dataLoading 期间不渲染真实 UI（避免空闪/测试数据闪现） */}
          {dataLoading ? (
            <div className={styles['app-loading-splash']} data-loading-splash="true" role="status" aria-label="加载中">
              <div className={styles['app-loading-logo']}><img src="/logo.svg" alt="" draggable={false} /></div>
              <div className={styles['app-loading-bar']} />
            </div>
          ) : bootstrapError ? (
            <div className={`${styles['app-loading-splash']} ${styles['bootstrap-error']}`} data-bootstrap-error="true">
              <div className={styles['app-loading-logo']}><img src="/logo.svg" alt="" draggable={false} /></div>
              <p className={styles['bootstrap-error-text']} data-bootstrap-error-text="true">启动失败：{bootstrapError}</p>
              <button
                className={styles['bootstrap-error-retry']}
                onClick={() => {
                  void useAppStore.getState().retryBootstrap();
                }}
              >
                重试
              </button>
            </div>
          ) : (
            <>
              <Sidebar />
              <Timeline />
              {activeContentLayout === 'article' && (
                <div className={styles['reader-resize-handle']} onMouseDown={startDragListWidth} title="拖动调整列表宽度" />
              )}
              {activeContentLayout === 'article' && <Reader />}
            </>
          )}
        </div>

        <PlayerBar />

        {/* 浮层 */}
        <SettingsModal key={`settings:${libraryGeneration}`} />
        <SearchModal key={`search:${libraryGeneration}`} />
        <Lightbox />
        <NewCategoryModal />
        <AddFeedModal />
        <EditFeedModal />
        <RenameCategoryModal />
        {/* OPT-017E：错误中心面板（侧栏入口打开；Esc/✕/遮罩可关） */}
        <ErrorCenterDialog />
        <CloseAskDialog />
        {/* 全局右键菜单（替换 WebView2 默认菜单） */}
        <ContextMenuHost />
        </div>
        <Modal
          open={libraryRestoreBusy}
          onClose={() => {}}
          headless
          closeOnBackdrop={false}
          closeOnEscape={false}
          layer="restoreLock"
          width={420}
          ariaLabel="正在恢复资料库"
          className={ctrl['modal-card']}
        >
          <div className={ctrl['mini-dialog']} role="status" aria-live="polite" aria-busy="true">
            <h3>{portablePhase === 'refresh' ? '恢复已完成，正在刷新界面…' : '正在恢复资料库…'}</h3>
            <p>请稍候，完成前暂时不能编辑资料库。</p>
          </div>
        </Modal>

        {/* Toast：进场 = 挂载后下一帧切 visible（触发 transition）；
            退场 = store 标 leaving 后摘掉 visible，过渡完成再卸载。
            带操作按钮（action）的失败 toast 可一键重试——经 store.retryError 派发，
            与错误中心面板同一语义（重试即消费对应条目，失败路径重报写回）。 */}
        <div className={overlayStyles['toast-layer']} data-player-offset={toastPlayerOffset} aria-live="polite">
          {toasts.map((t) => (
            <ToastPill key={t.id} id={t.id} text={t.text} leaving={!!t.leaving} action={t.action} />
          ))}
        </div>
      </ErrorBoundary>
    </>
  );
}

/** 单条 toast：挂载后 rAF 切 visible 让 CSS transition 接管进场 */
function ToastPill({
  id,
  text,
  leaving,
  action,
}: {
  id: number;
  text: string;
  leaving: boolean;
  action?: { label: string; run: () => void };
}) {
  const [shown, setShown] = useState(false);
  const retryError = useAppStore((s) => s.retryError);
  useEffect(() => {
    const raf = requestAnimationFrame(() => setShown(true));
    return () => cancelAnimationFrame(raf);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return (
    <div className={`${overlayStyles['toast-pill']} ${shown && !leaving ? overlayStyles['visible'] : ''} ${action ? overlayStyles['with-action'] : ''}`}>
      <span className={overlayStyles['toast-text']}>{text}</span>
      {action && <button className={overlayStyles['toast-action-btn']} onClick={() => retryError(id)}>{action.label}</button>}
    </div>
  );
}
