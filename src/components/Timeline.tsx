import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { scrollAwayRange, isUserScrollEvent, PROGRAMMATIC_SCROLL_SUPPRESS_MS } from './scrollAwayRead';
import { elementScroll, useVirtualizer, type ReactVirtualizer, type VirtualItem } from '@tanstack/react-virtual';
import { useShallow } from 'zustand/react/shallow';
import {
  useAppStore,
  type AppState,
  LAYOUT_NAMES,
  VIEW_NAMES,
  selectVisibleEntries,
  resolveFeedLayout,
} from '../store';
import { Icons } from './icons';
import type { ArticleEntry } from '../types';
import { useEnteringClass } from './useEnteringClass';
import { sentinelMode } from './timelineSentinel';
import { refillDecision } from './timelineRefill';
import { anchorRestoreIndex, clearTopAnchor, ANCHOR_RECORD_THROTTLE_MS, commitTopAnchor, peekReturnAnchor, peekTopAnchor, recordTopAnchor, readerFocusReturnIndex, rearmTopAnchor, stashTopAnchorForReturn } from '../lib/readingPosition';
import { GALLERY_COLUMN_GAP, GALLERY_OVERSCAN, estimateGalleryCardHeight, galleryItemPlacement, galleryTabbableIndex, galleryVisibleIndexes, galleryWindowIndexes, resolveGalleryLaneCount } from './GalleryLayout';
import { anyOverlayOpen } from './shortcutYield';
import { hasOpenOverlay } from '../ui';
import { SOCIAL_COLLAPSED_ROW_HEIGHT } from './timeline/cardHelpers';
import { ArticleCard } from './timeline/ArticleCard';
import { SocialCard } from './timeline/SocialCard';
import { GalleryCard } from './timeline/GalleryCard';
import { PodcastCard } from './timeline/PodcastCard';
import { NotifCard } from './timeline/NotifCard';
import { TimelineEmptyGuide } from './timeline/TimelineEmptyGuide';
import styles from './Timeline.module.css';
import ctrl from './controls.module.css';

type FocusedCard = { id: string; index: number; filterKey: string };

/* 阅读上下文唯一标识（布局|视图|订阅|筛选|排序）。滚动归零、删除焦点恢复与
   focusCardAt 任务都以它判定「是不是同一个列表」；组件内的 filterKey 与焦点
   任务 isCurrent 的实时校验共用同一派生口径。 */
type ReadingContextState = Pick<AppState, 'activeContentLayout' | 'activeViewFilter' | 'activeFeedFilter' | 'timelineFilter' | 'timelineSort'>;
const filterKeyOf = (s: ReadingContextState) => `${s.activeContentLayout}|${s.activeViewFilter}|${s.activeFeedFilter}|${s.timelineFilter}|${s.timelineSort}`;

/** 从卡内任意焦点节点回找卡片身份（不含阅读上下文，由捕获方补 filterKey）；
   画廊的 data-card-index 在 img/占位子节点上。 */
function focusedCardDescriptor(target: Element | null): Omit<FocusedCard, 'filterKey'> | null {
  const card = target?.closest('[data-article-card]') as HTMLElement | null;
  if (!card?.dataset.id) return null;
  const indexNode = card.matches('[data-card-index]')
    ? card
    : card.querySelector<HTMLElement>('[data-card-index]');
  const index = Number(indexNode?.dataset.cardIndex);
  if (!Number.isInteger(index)) return null;
  return { id: card.dataset.id, index };
}

/* 行虚拟项容器。transform 不进 React 快照（写入者约定见 syncRowGeometryNow），
   但 dataset（data-virtual-start/size）随 commit 落地；若坐标直写只依赖虚拟器
   onChange 与父级 layout effect 兜底，慢调度下会出现「快照已新、transform 仍旧
   值」的跨帧窗口（CI run 5c9f8b5 动作帧：目标已变高、已挂载邻居仍在折叠起点）。
   这里在行项自身 layout effect 中按当次渲染的 vi.start 提交内直写，使任何携带
   新 dataset 的 commit 在同一提交、paint 前把 transform 一并写齐；挂载当帧同样
   由本 effect 与 measureRowElement 落位。Notify/父级 layout effect 仍负责
   commit 间隙（RO 驱动的 resizeItem）与全窗口兜底。
   Note: 见 .agents/decisions.md */
function TimelineRowItem({ vi, item, measureRef, children }: {
  vi: VirtualItem;
  item: ArticleEntry;
  measureRef: (node: HTMLDivElement | null) => void;
  children: ReactNode;
}) {
  const elementRef = useRef<HTMLDivElement | null>(null);
  useLayoutEffect(() => {
    const element = elementRef.current;
    if (element) element.style.transform = `translateY(${vi.start}px)`;
  }, [vi.start]);
  const setNode = useCallback((node: HTMLDivElement | null) => {
    elementRef.current = node;
    measureRef(node);
  }, [measureRef]);
  return (
    <div
      data-index={vi.index}
      data-card-id={item.id}
      data-virtual-item="timeline"
      data-virtual-start={vi.start}
      data-virtual-size={vi.size}
      ref={setNode}
      className={styles['timeline-virtual-item']}
      style={{ position: 'absolute', top: 0, left: 0, width: '100%' }}
    >
      {children}
    </div>
  );
}

/* ============================================================
   Timeline —— 顶栏（标题/筛选/排序/全部已读）+ 五布局渲染器

   交互设计：
   - 列表容器在布局/视图/筛选切换时做一次 160ms 的淡入过渡，
     避免内容瞬间替换造成的视觉跳动（"闪一下"）。
   - 列表切换后滚动位置归零（新列表从顶部阅读）。
     TASK-115 例外：切布局/视图/范围后**切回**且缓存命中时，按 per-filterKey
     锚存档恢复到离开时的位置（返回位置统一规则，见 readingPosition.ts
     头注规则表）；其余切换仍归零。

   展示口径：源名称/分类由 feedId 经解析表派生（不冗余存储）；
   时间为相对时间（由 publishedAt 派生，在组件重渲染时重新计算）。
   ============================================================ */

export function Timeline() {
  const activeContentLayout = useAppStore((s) => s.activeContentLayout);
  const activeViewFilter = useAppStore((s) => s.activeViewFilter);
  const activeFeedFilter = useAppStore((s) => s.activeFeedFilter);
  const timelineFilter = useAppStore((s) => s.timelineFilter);
  const timelineSort = useAppStore((s) => s.timelineSort);
  const categories = useAppStore((s) => s.categories);
  const selectArticle = useAppStore((s) => s.selectArticle);
  const toggleTimelineFilter = useAppStore((s) => s.toggleTimelineFilter);
  const toggleTimelineSort = useAppStore((s) => s.toggleTimelineSort);
  const markCurrentViewAllRead = useAppStore((s) => s.markCurrentViewAllRead);
  const loadMoreArticles = useAppStore((s) => s.loadMoreArticles);
  const articlesLoading = useAppStore((s) => s.articlesLoading);
  const backendReloadsInFlight = useAppStore((s) => s.backendReloadsInFlight);
  const articlesExhausted = useAppStore((s) => s.articlesExhausted);
  const activeArticleId = useAppStore((s) => s.activeArticleId);

  /* 返回新数组的派生 selector 必须包 useShallow */
  const items = useAppStore(useShallow(selectVisibleEntries));

  /* ---------- 列表卡片的 roving tabindex（REQ-008 焦点可达性） ----------
     成组卡片不能各自可 Tab：否则 Tab 会逐个走过几十张可见卡片。
     组内只保留一个可 Tab 进入（tabIndex=0），组内用方向键移动——
     与既有 J/K 键盘流同一语义，不新增第二套导航。
     focusIndex 跟随 activeArticleId（搜索/命令面板/J-K 选中后焦点同步）。 */
  const [focusIndex, setFocusIndex] = useState(0);
  const [liveMessage, setLiveMessage] = useState('');
  const focusedCardRef = useRef<FocusedCard | null>(null);
  const previousItemsRef = useRef(items);
  const lastSyncedSelectionRef = useRef<string | null>(null);
  /* TASK-115②：最后选中的文章 id（关闭信号消费侧的归还目标）。activeArticleId
     跟随 effect 顺带记账——关闭阅读器的时刻它必然持有阅读器正在显示的文章
     （关闭后置 null 的分支不更新，ref 保留关闭前的值）。选型理由见
     readingPosition.ts 头注 X2 节（store 不反向依赖 components 层）。 */
  const lastActiveArticleIdRef = useRef<string | null>(null);
  const focusTaskRef = useRef<{ frame?: number; timer?: ReturnType<typeof setTimeout> }>({});
  const cancelCardFocus = () => {
    const task = focusTaskRef.current;
    if (task.frame !== undefined) cancelAnimationFrame(task.frame);
    if (task.timer !== undefined) clearTimeout(task.timer);
    focusTaskRef.current = {};
  };
  useEffect(() => {
    const onFocus = (event: FocusEvent) => {
      if ((event.target as HTMLElement)?.closest('[role="menu"], [role="dialog"], [data-overlay-open="true"]')) cancelCardFocus();
    };
    // contextmenu 的捕获阶段先撤销旧任务，不依赖 React effect 的提交次序。
    document.addEventListener('contextmenu', cancelCardFocus, true);
    document.addEventListener('focusin', onFocus);
    return () => {
      cancelCardFocus();
      document.removeEventListener('contextmenu', cancelCardFocus, true);
      document.removeEventListener('focusin', onFocus);
    };
  }, []);

  /* 阅读上下文唯一标识：滚动归零（filterKey effect）、删除焦点恢复与
     focusCardAt 过期任务判定都以它为「同一个列表」的依据，派生口径与
     模块级 filterKeyOf 一致。 */
  const filterKey = filterKeyOf({ activeContentLayout, activeViewFilter, activeFeedFilter, timelineFilter, timelineSort });

  /* 方向键在卡片间移动：目标可能未被虚拟化渲染，先 scrollToIndex 再于下一帧聚焦 */
  /* TASK-115②：定位-聚焦动作收口为 focusCardAt（绝对下标），焦点归还与方向键
     移动共用同一套「setFocusIndex → 程序性滚动抑制 → scrollToIndex(align:auto)
     → 下一帧聚焦」——align:auto 语义正好满足契约「原卡可见不滚、不可见才
     scrollToIndex 定位」，两种入口不再各写一份。 */
  const focusCardAt = (index: number) => {
    cancelCardFocus();
    if (index < 0 || index >= items.length) return;
    const targetId = items[index].id;
    /* 任务里的 rAF/定时器链可能比一次上下文切换活得久：过期任务的原生 focus
       会把已作废的列表滚向旧上下文的位置。isCurrent 按实时 store 校验发起时
       的阅读上下文，切换即视为过期（与恢复 effect 的 filterKey 门控同一依据）。 */
    const taskFilterKey = filterKey;
    const task = focusTaskRef.current;
    const isCurrent = () => {
      const state = useAppStore.getState();
      return focusTaskRef.current === task && filterKeyOf(state) === taskFilterKey
        && !hasOpenOverlay()
        && !anyOverlayOpen({ ...state, playerActive: state.player.isActive })
        && !document.activeElement?.closest('[role="menu"], [role="dialog"]');
    };
    if (!isCurrent()) return;
    setFocusIndex(index);
    suppressNextScrollEvents();
    /* 画廊走 lanes 虚拟化实例（与行虚拟化同容器同 align:auto 语义：原卡可见
       不滚、不可见才 scrollToIndex 定位），其余布局走行虚拟化实例。 */
    const focusVirtualizer = activeContentLayout === 'image' ? galleryVirtualizer : rowVirtualizer;
    focusVirtualizer.scrollToIndex(index, { align: 'auto' });
    let attempts = 0;
    const focusWhenMounted = () => {
      if (!isCurrent()) return;
      const root = scrollRef.current;
      const el = root?.querySelector<HTMLElement>(`[data-card-index="${index}"]`);
      const cardId = el?.closest<HTMLElement>('[data-ctx="article"]')?.dataset.id;
      if (el && cardId === targetId) {
        /* 虚拟定位可能尚在测量后一帧才完全落定；焦点默认滚动作为第二道可见性保证。 */
        el.focus();
        let visibilityChecks = 0;
        const keepVisible = () => {
          if (!isCurrent() || !el.isConnected || !root) return;
          const rootRect = root.getBoundingClientRect();
          const cardRect = el.getBoundingClientRect();
          if (cardRect.top < rootRect.top || cardRect.bottom > rootRect.bottom) {
            el.scrollIntoView({ block: 'nearest', inline: 'nearest' });
          }
          if (visibilityChecks++ < 4) task.timer = setTimeout(keepVisible, 30);
        };
        keepVisible();
        return;
      }
      if (attempts++ < 3) task.frame = requestAnimationFrame(focusWhenMounted);
    };
    task.frame = requestAnimationFrame(focusWhenMounted);
  };
  const moveCardFocus = (from: number, delta: number) => {
    const next = from + delta;
    if (next < 0 || next >= items.length) return;
    focusCardAt(next);
  };

  /* 列表长度变化（筛选/切换订阅/重新加载）后 focusIndex 可能越界——
     越界会导致没有任何卡片 tabIndex=0，键盘就再也进不了列表。
     这里夹取到一个必然存在的下标，保证列表中**始终有一张卡可 Tab 进入**。 */
  const tabbableIndex = items.length === 0 ? -1 : Math.min(focusIndex, items.length - 1);

  /* J/K、搜索与命令面板选中文章后，DOM 焦点必须落到目标卡；卡片可能尚在
     虚拟化窗口外，focusCardAt 会先 scrollToIndex 再等挂载。只对「选中 id 首次
     变化」生效，后台刷新 items 不抢用户当前焦点。 */
  useEffect(() => {
    if (!activeArticleId) {
      lastSyncedSelectionRef.current = null;
      return;
    }
    lastActiveArticleIdRef.current = activeArticleId;
    if (lastSyncedSelectionRef.current === activeArticleId) return;
    const idx = items.findIndex((a) => a.id === activeArticleId);
    if (idx < 0) return;
    lastSyncedSelectionRef.current = activeArticleId;
    focusCardAt(idx);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeArticleId, items]);

  /* 当前持焦卡被收藏/筛选移除时，React 卸载节点会把焦点甩到 BODY。这里以
     「移除前的卡片身份 + 下标」恢复：优先同下标的后一张，末尾则夹到新的末项；
     用户焦点在筛选控件/侧栏时不抢焦点。恢复仅在产生焦点的同一阅读上下文内
     生效：filterKey 变化的 items 替换是另一套条目，旧下标恢复会与上下文归零
     竞争把列表滚向陈旧深滚位置。
     Note: 根因与运行时证据见 .agents/decisions.md */
  useEffect(() => {
    const previousItems = previousItemsRef.current;
    const focusedCard = focusedCardRef.current;
    if (!focusedCard || focusedCard.filterKey !== filterKey) {
      previousItemsRef.current = items;
      return;
    }
    const currentById = new Map(items.map((item) => [item.id, item]));
    const previousById = new Map(previousItems.map((item) => [item.id, item]));

    const active = document.activeElement as HTMLElement | null;
    const focusLost = !active
      || active === document.body
      || active === document.documentElement
      || !active.isConnected;
    const currentItem = currentById.get(focusedCard.id);
    const previousItem = previousById.get(focusedCard.id);

    if (!currentItem && previousItem && focusLost) {
      const fallbackIndex = Math.min(focusedCard.index, items.length - 1);
      const fallback = fallbackIndex >= 0 ? items[fallbackIndex] : null;
      const liveItem = useAppStore.getState().entries.find((entry) => entry.id === focusedCard.id);
      const action = previousItem.isStarred && liveItem && !liveItem.isStarred
        ? '已取消收藏'
        : '已从当前列表移除';
      setLiveMessage(`${action}「${previousItem.title}」${fallback ? `，焦点移至「${fallback.title}」` : '，列表已为空'}`);
      if (fallback) {
        focusedCardRef.current = { id: fallback.id, index: fallbackIndex, filterKey };
        focusCardAt(fallbackIndex);
      } else {
        focusedCardRef.current = null;
        scrollRef.current?.focus({ preventScroll: true });
      }
    } else if (currentItem && previousItem && currentItem.isStarred !== previousItem.isStarred) {
      setLiveMessage(`${currentItem.isStarred ? '已收藏' : '已取消收藏'}「${currentItem.title}」`);
    }
    previousItemsRef.current = items;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [items]);

  /* 筛选上下文变化 → 滚动归零。不再用 key 重挂载整个列表 DOM（此前每次
     布局/视图/排序切换都强制卸载重建全部卡片 + 重建全部 IntersectionObserver/
     ResizeObserver，是「切换卡顿 + 加载正文闪动」的主因）；改为复用 DOM，
     React 只 diff 列表项，内容切换即时可见。 */
  useEffect(() => {
    /* 程序性归零：先开抑制窗口再滚，随后到达的 scroll 事件不算用户滚动 */
    suppressNextScrollEvents();
    document.getElementById('timelineContentScroll')?.scrollTo({ top: 0 });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [filterKey]);

  /* ---------- 滚动出列表视口 → 标已读（markReadOnScrollOut） ---------- */
  const scrollRef = useRef<HTMLDivElement>(null);

  /* ---------- 画廊列模型参数（OPT-017C 有界渲染） ----------
     列数：与旧 CSS 多列断点逐字一致（≤800 → 2，≤1200 → 3，否则 4；单点在
     GalleryLayout.resolveGalleryLaneCount）。窗口跨断点时重建列模型
     （lanes 变化 = 列归属与宽度整体重排，虚拟化内部按 lanes 变更清零重算）。 */
  const [galleryLanes, setGalleryLanes] = useState(() => resolveGalleryLaneCount());
  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const narrow = window.matchMedia('(max-width: 800px)');
    const mid = window.matchMedia('(max-width: 1200px)');
    const update = () => setGalleryLanes(resolveGalleryLaneCount());
    narrow.addEventListener?.('change', update);
    mid.addEventListener?.('change', update);
    return () => {
      narrow.removeEventListener?.('change', update);
      mid.removeEventListener?.('change', update);
    };
  }, []);
  /* 容器宽度 → 未挂载卡片的估算高度（只影响窗口定位与滚动总高；挂载后的真实
     高度由 measureElement 修正）。ResizeObserver 观察滚动容器：首帧与宽度
     变化时重估；无 RO（旧环境）时只取首帧宽度。 */
  const [galleryWidth, setGalleryWidth] = useState(0);
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const update = () => setGalleryWidth(el.offsetWidth);
    update();
    if (typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  /* 布局/视图/筛选/排序切换时列表淡入一次（REQ-005）。此前 .list-entering 在
     CSS 里声明了却从未被应用，是死代码。 */
  useEnteringClass(
    scrollRef,
    `${activeContentLayout}|${activeViewFilter}|${activeFeedFilter}|${timelineFilter}|${timelineSort}`,
    styles['list-entering'],
  );

  /* 虚拟滚动：只渲染视口 + overscan 缓冲内的条目（约 30 条），滚动时复用 DOM，
     彻底消除「一次性渲染 500 张含正文卡片」的卡顿（成熟 RSS 客户端的共识做法）。
     画廊（image）走第二个实例（lanes 列模型，见下）；两实例共用同一滚动容器，
     同一时刻只有当前布局的那个处于 enabled。 */
  const rowPendingScrollRef = useRef<{ offset: number; adjustments: number; behavior?: ScrollBehavior } | null>(null);
  const rowVirtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    /* 折叠态是统一固定外高，所有社交行共用同一估算；不再读取摘要/封面特征。
       展开后的真实高度仍由 SocialCard 的 layout effect 显式回写。Note: 见
       .agents/decisions.md */
    estimateSize: () => activeContentLayout === 'social' ? SOCIAL_COLLAPSED_ROW_HEIGHT : 160,
    overscan: 8,
    getItemKey: (index) => items[index]?.id ?? index,
    enabled: activeContentLayout !== 'image',
    /* 与画廊实例（下方）同口径：卡片测量回调不走 flushSync 强制同步提交。
       Note: 依据与取舍见同文件画廊实例注释与 .agents/decisions.md。 */
    useFlushSync: false,
    scrollToFn: (offset, options, instance) => {
      if (options.adjustments) {
        rowPendingScrollRef.current = { offset, adjustments: options.adjustments, behavior: options.behavior };
      } else elementScroll(offset, options, instance);
    },
    onChange: (instance) => {
      /* 测量驱动的重排（含 measureElement 的 ResizeObserver 路径）只更新虚拟化
         内部测量；transform 与容器高必须在同一次 notify 里直写 DOM，否则慢调度
         下会 paint 出「卡片已变高、邻居仍在旧位置」的一帧。滚动消费仍按契约
         排在坐标发布之后。
         Note: 行坐标单一写入者与采样对齐 */
      syncRowGeometryNow();
      consumeDeferredScroll(rowPendingScrollRef, instance);
    },
  });
  /* 社交卡展开/收起或显示译文时，外层高度会变化；等 RO 异步回写会让相邻虚拟项
     多保留一帧旧起点。子卡在 layout effect 中同步报告外框高度，这里更新虚拟化
     测量并触发一次 paint 前重渲染。 */
  const syncRowGeometryNow = useCallback(() => {
    const root = activeContentLayout === 'image' ? null : scrollRef.current;
    const wrap = root?.querySelector<HTMLElement>('[data-virtual-wrap="timeline"]');
    if (!root || !wrap) return;
    wrap.style.height = `${rowVirtualizer.getTotalSize()}px`;
    for (const virtualItem of rowVirtualizer.getVirtualItems()) {
      const element = root.querySelector<HTMLElement>(
        `[data-virtual-item="timeline"][data-index="${virtualItem.index}"]`,
      );
      if (element) element.style.transform = `translateY(${virtualItem.start}px)`;
    }
  }, [activeContentLayout, rowVirtualizer]);
  const [, setRowLayoutEpoch] = useState(0);
  const syncSocialItemHeight = useCallback((index: number, height: number) => {
    rowVirtualizer.resizeItem(index, height);
    /* 子卡的 layout effect 同步执行到这里时，直接写 transform；不能等父级下一
       次 render——内容 DOM 已经提交，晚一帧就是可见的卡片重叠。 */
    syncRowGeometryNow();
    setRowLayoutEpoch((epoch) => epoch + 1);
  }, [rowVirtualizer, syncRowGeometryNow]);
  /* 后代 layout effect 全部跑完后的兜底回写；滚动/布局切换后的普通 render
     也走这里，保持 React 快照与直接写 DOM 的同值。 */
  useLayoutEffect(() => {
    syncRowGeometryNow();
  });
  /* 行虚拟项挂载/复用时在 ref 回调（commit layout 阶段附着、paint 前）落位。
     虚拟器重新启用或窗口扩张的首个 commit 渲染时可能还没有 scrollRect，JSX
     先渲染出空窗口，卡片要等下一次 rerender 才插入；与画廊
     measureGalleryElement 同模式：measureElement 同步测量后按当次渲染的测量
     写坐标，插入即带定位，不依赖 querySelector/根查找与 effect 时序。
     key 守卫只拒绝不匹配条目的坐标写入（测量/缓存注册仍照常进行）；正常
     enabled、key 匹配的挂载定位由此保证，更新路径由 geom 直写与行项
     layout effect 收敛。
     Note: 见 .agents/decisions.md */
  const measureRowElement = useCallback((element: HTMLDivElement | null) => {
    rowVirtualizer.measureElement(element);
    if (!element) return;
    const measurement = rowVirtualizer.measurementsCache[Number(element.dataset.index)];
    if (measurement && String(measurement.key) === element.dataset.cardId) {
      element.style.transform = `translateY(${measurement.start}px)`;
    }
  }, [rowVirtualizer]);
  /* 画廊有界渲染：lanes 列模型 + 垂直虚拟化。可见范围 = 每列视口覆盖条数 +
     两端 overscan，挂载数与条目总数无关（窗口上界推导、列宽公式与「为什么
     不用 CSS 多列」见 GalleryLayout.ts 头注与 .agents/decisions.md 画廊节）。
     gap=14 与旧 column-gap / 卡片 margin-bottom 同值：列宽与纵向间距观感不变。 */
  const galleryMeasureAnchorRef = useRef<{ id: string; index: number; lane: number; scrollTop: number } | null>(null);
  const galleryPendingScrollRef = useRef<{ offset: number; adjustments: number; behavior?: ScrollBehavior } | null>(null);
  const galleryWindowRef = useRef('');
  const [, setGalleryWindowEpoch] = useState(0);
  const galleryIndexes = (instance: ReactVirtualizer<HTMLDivElement, Element>, offset = instance.scrollOffset ?? 0) => galleryWindowIndexes(
    instance.measurementsCache,
    offset,
    instance.scrollRect?.height ?? 0,
    galleryLanes,
  );
  const galleryWindowKey = (instance: ReactVirtualizer<HTMLDivElement, Element>, offset = instance.scrollOffset ?? 0) => {
    const indexes = galleryIndexes(instance, offset);
    const visible = galleryVisibleIndexes(indexes.map((index) => instance.measurementsCache[index]), offset, instance.scrollRect?.height ?? 0);
    return `${indexes.join(',')}:${galleryTabbableIndex(visible, tabbableIndex)}`;
  };
  /* 补偿基于产生时刻的 offset；该值与元素真实 scrollTop 脱节（重启用首帧的陈旧
     窗口测量、或 scrollToIndex 与测量同 commit 的暂态）时补偿不可信，丢弃而非
     滚向陈旧位置。正常解码补偿两者一致，逐帧消费不受影响。1.5px 与 virtual-core
     的 approxEqual 同容差。 */
  const consumeDeferredScroll = (
    pendingRef: { current: { offset: number; adjustments: number; behavior?: ScrollBehavior } | null },
    instance: { scrollElement?: { scrollTo?: (options: { top: number; behavior?: ScrollBehavior }) => void } | null },
    readLayoutBeforePublish?: () => void,
  ) => {
    const pending = pendingRef.current;
    if (!pending) return;
    pendingRef.current = null;
    const element = scrollRef.current;
    if (element && Math.abs(pending.offset - element.scrollTop) > 1.5) return;
    /* CI run 42462857980 画廊波：业务几何直写与补偿发布同栈完成，但可观察采样
       里原生 scrollTop 先于坐标/总高变化（+295/+159 各一坏帧）。发布前对真实
       网格读一次布局，让本同步点先收敛布局再发布滚动；不等待帧、不改补偿量与
       锚语义。只挂在画廊补偿消费上——普通滚动、无补偿 onChange 与 row 路径不
       增加同步布局读取。可测试候选，有效性由目标 CI 证明。Note: 见
       .agents/decisions.md */
    readLayoutBeforePublish?.();
    instance.scrollElement?.scrollTo?.({ top: pending.offset + pending.adjustments, behavior: pending.behavior });
  };
  /* virtual-core 的 getScrollOffset 在 .d.ts 标记 private，但运行时是实例方法
     （3.17.8 `this.getScrollOffset = ...`），enabled=false 时调用它会把内部
     offset 置空。这里只取该副作用，返回值弃用。 */
  const forceResetStaleScrollOffset = (instance: object) => {
    (instance as { getScrollOffset?: () => number }).getScrollOffset?.();
  };
  const syncGalleryGeometry = (instance: ReactVirtualizer<HTMLDivElement, Element>) => {
    const height = instance.getTotalSize(); // 同时重建刚 resize 的测量表。
    const container = scrollRef.current?.querySelector<HTMLElement>('[data-virtual-wrap="gallery"]');
    if (container) container.style.height = `${height}px`;
    for (const element of instance.elementsCache.values()) {
      const measurement = instance.measurementsCache[Number(element.getAttribute('data-index'))];
      if (measurement && String(measurement.key) === (element as HTMLElement).dataset.cardId) {
        (element as HTMLElement).style.transform = `translateY(${measurement.start}px)`;
      }
    }
    // core 先更新逻辑 offset，业务先发布全部已挂节点坐标/容器，再发布 DOM scrollTop。
    // 禁止先滚、等下一 React commit 才补坐标；不改正常用户滚动或 scrollToIndex。
    consumeDeferredScroll(galleryPendingScrollRef, instance, () => {
      const grid = scrollRef.current?.querySelector<HTMLElement>('[data-virtual-wrap="gallery"]');
      if (grid) void grid.offsetHeight;
    });
  };
  const galleryVirtualizer: ReactVirtualizer<HTMLDivElement, Element> = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => estimateGalleryCardHeight(galleryWidth, galleryLanes),
    overscan: GALLERY_OVERSCAN,
    gap: GALLERY_COLUMN_GAP,
    lanes: galleryLanes,
    getItemKey: (index) => items[index]?.id ?? index,
    enabled: activeContentLayout === 'image',
    rangeExtractor: (): number[] => galleryIndexes(galleryVirtualizer),
    scrollToFn: (offset, options, instance) => {
      if (options.adjustments) {
        galleryPendingScrollRef.current = { offset, adjustments: options.adjustments, behavior: options.behavior };
      } else elementScroll(offset, options, instance);
    },
    /* 测量后的主轴位置与总高由虚拟化直接写 DOM，React 只拥有列宽/左缘，
       避免 scrollTop 已补偿、旧 render 快照又写回上一帧 transform。已离开新
       窗口但尚未卸载的节点也同步位置，避免卸载前保留一帧旧坐标。
       Note: 取舍与异步图片实证见 .agents/decisions.md */
    useFlushSync: false,
    directDomUpdates: true,
    onChange: (instance) => {
      syncGalleryGeometry(instance as ReactVirtualizer<HTMLDivElement, Element>);
      const next = galleryWindowKey(instance as ReactVirtualizer<HTMLDivElement, Element>);
      // adapter 只比较全局 range 两端；同端点下逐列集合也可能变化，必须请求提交新集合。
      if (galleryWindowRef.current !== next) {
        galleryWindowRef.current = next;
        setGalleryWindowEpoch((epoch) => epoch + 1);
      }
    },
  });
  galleryVirtualizer.shouldAdjustScrollPositionOnItemSizeChange = (item, delta) => {
    const root = scrollRef.current;
    if (!root || root.scrollTop <= 0 || activeContentLayout !== 'image') return false;
    let anchor = galleryMeasureAnchorRef.current;
    if (!anchor || Math.abs(anchor.scrollTop - root.scrollTop) > 1 || items[anchor.index]?.id !== anchor.id) {
      const rootTop = root.getBoundingClientRect().top;
      const candidates = [...root.querySelectorAll<HTMLElement>('[data-virtual-item="gallery"]')]
        .map((element) => ({ element, top: element.getBoundingClientRect().top - rootTop }))
        .filter(({ top }) => top >= 0 && top < root.clientHeight)
        .sort((left, right) => left.top - right.top || Number(left.element.dataset.index) - Number(right.element.dataset.index));
      const element = candidates[0]?.element;
      if (!element?.dataset.cardId) return false;
      anchor = {
        id: element.dataset.cardId,
        index: Number(element.dataset.index),
        lane: Number(element.dataset.galleryLane),
        scrollTop: root.scrollTop,
      };
      galleryMeasureAnchorRef.current = anchor;
    }
    // Note: 多列测量只补偿同一可见锚的同列前驱，不能累加其他列的高度差
    const adjust = item.lane === anchor.lane && item.index < anchor.index;
    if (adjust) anchor.scrollTop += delta;
    return adjust;
  };
  useLayoutEffect(() => {
    galleryMeasureAnchorRef.current = null;
    galleryPendingScrollRef.current = null;
    rowPendingScrollRef.current = null;
  }, [filterKey, galleryLanes, galleryWidth]);
  const measureGalleryElement = useCallback((element: HTMLDivElement | null) => {
    galleryVirtualizer.measureElement(element);
    if (!element) return;
    const measurement = galleryVirtualizer.measurementsCache[Number(element.dataset.index)];
    if (measurement) element.style.transform = `translateY(${measurement.start}px)`;
  }, [galleryVirtualizer]);
  const activeLayoutRef = useRef(activeContentLayout);
  useLayoutEffect(() => {
    /* 两个虚拟化实例共用同一滚动容器。主消费点在各自 onChange（与测量同栈，
       解码驱动的补偿不等 React render）；本 effect 是兜底消费 + 切换对齐：
       晚于上方清除 effect，切换 commit 里 ref 阶段按陈旧 offset 产生的补偿
       在消费守卫处被丢弃，不再把容器滚向上一布局的深滚位置。 */
    if (activeContentLayout === 'image') {
      syncGalleryGeometry(galleryVirtualizer);
      /* virtual-core 重启用时会用内部 offset 回写元素 scrollTop（_willUpdate 末尾
         的 _scrollToOffset(getScrollOffset())，无 adjustments、绕过补偿守卫）；
         内部 offset 仅在 enabled=false 的 getScrollOffset 调用里被置空。停用方
         主动调用一次，让对方重启用时从 0 开始，不再跳回上次深滚位置。 */
      forceResetStaleScrollOffset(rowVirtualizer);
    } else {
      consumeDeferredScroll(rowPendingScrollRef, rowVirtualizer);
      forceResetStaleScrollOffset(galleryVirtualizer);
    }
    /* TanStack 重新启用时不回读元素真实 scrollTop（observeElementOffset 没有初始回调），
       内部 offset 可能停留在上次画廊滚动位置；首个真实 scroll 事件之前窗口按陈旧
       offset 计算，会短暂挂载深部卡片并把懒加载判定引向屏外。布局变化时派发
       scroll 让两个实例立即对齐元素真实位置；合成事件不带输入闩，不会被误判
       为用户滚动。
       Note: 见 .agents/decisions.md */
    if (activeLayoutRef.current === activeContentLayout) return;
    activeLayoutRef.current = activeContentLayout;
    scrollRef.current?.dispatchEvent(new Event('scroll'));
  });

  /* markReadOnScrollOut：滚动时，可视区起始 index 递增 → 之间的条目「滚出上方」，
     批量标已读。用 ref 记录上次可视区起始 index，在 onChange 里比较。 */
  const lastStartIndexRef = useRef(0);
  /* P3[F5]（AUDIT-20260919-v2）：切换 布局/视图/订阅范围/筛选/排序 会换掉整个 items
     序列并触发上面的 `scrollTo({top: 0})`。但「归零」是异步生效的：在该 effect
     跑到本 effect 之前，本 effect 仍可能读到**切换前的** range.startIndex
     （如切换到 image 布局时虚拟化被禁用，range 会保留旧值）。
     此时 `start > lastStartIndexRef.current` 成立，循环就会把**新序列里**
     index 0..start 的新条目（用户从未见过的）整段标成已读。
     影响面与「旧 startIndex 大小 / 新序列长度」正相关：列表越长越容易命中，
     窗口在滚动归零生效后即关闭——因此表现为「小概率误标已读」，正是 F5 难以复现的原因。
     处置：两个前提都必须成立才认为条目是「滚出上方」——
     (1) 本次 startIndex 变化确由**用户滚动**引起（而非筛选切换引发的程序性归零）；
     (2) 本次 startIndex 相对基准**递增**。
     修后（自检 fix-2）：「用户滚动」不再由「onScroll 触发了」推断——scrollToIndex
     （J/K 定位 / K 顶部回绕 / 搜索锚定）经 element.scrollTo 同样触发容器 scroll 事件，
     修前会被误判成用户滚动而整段标读。现在 scroll 事件必须同时满足
     「近期有真实输入（wheel/touchmove/pointerdown/翻页键）」且「不在程序性滚动
     抑制窗口内」才算用户滚动，判定收口在 scrollAwayRead.isUserScrollEvent。 */
  const scrollDrivenRef = useRef(false);
  /* 真实输入闩：wheel/touchmove/pointerdown/翻页键置真；程序性滚动发起时清掉。 */
  const userGestureRef = useRef(false);
  /* 程序性滚动抑制窗口的结束时刻（performance.now() 毫秒）：scrollToIndex /
     筛选归零发起前推入，窗口内的 scroll 事件一律不算用户滚动。 */
  const programmaticScrollUntilRef = useRef(0);
  /* 程序性滚动包装：suppressNextScrollEvents() 必须在每次 scrollToIndex /
     scrollTo({top:0}) 之前调用——否则随后到达的 scroll 事件可能带着此前残留的
     输入闩被误判为用户滚动。 */
  const suppressNextScrollEvents = () => {
    programmaticScrollUntilRef.current = performance.now() + PROGRAMMATIC_SCROLL_SUPPRESS_MS;
    userGestureRef.current = false;
  };
  /* TASK-123①（审计 P2-5③）：恢复消费点的卡片内像素偏移补加——
     scrollToIndex(align:'start') 把锚卡片顶对齐视口顶，再按锚记录的 offsetPx
     微调 scrollTop = 精确还原视口（长卡片中部的停留位置不再只能恢复卡片顶；
     动态测量下卡片起点可能微移，属既有估算行高误差量级，如实接受——见
     readingPosition.ts 头注①）。px≤0 不产生额外滚动；补偏发生在程序性滚动
     抑制窗口内，不会被误判为用户滚动。 */
  const applyAnchorOffsetPx = (px: number) => {
    if (px <= 0) return;
    const el = scrollRef.current;
    if (el) el.scrollTop += px;
  };
  /* TASK-123①：顶条卡片内像素偏移的统一测量（scrollTop − 顶条卡片虚拟起点）。
     记录（recordTopAnchor）与尾沿补记（commitTopAnchor）共用同一口径，保证
     锚载荷在两条写入路径下语义一致。按行虚拟化实例取值——画廊不参与顶条锚
     （回落口径，见下方三处 image 提前回落），不调用本函数。 */
  const measureAnchorOffsetPx = (topIndex: number): number => {
    const el = scrollRef.current;
    const vi = rowVirtualizer.getVirtualItems().find((v) => v.index === topIndex);
    if (!el || !vi) return 0;
    return Math.max(0, Math.round(el.scrollTop - vi.start));
  };
  /* TASK-123②（审计 P2-5③）：节流尾沿补记——滚动静默 ANCHOR_RECORD_THROTTLE_MS
     后把「最终停留位置」（含卡片内偏移）经 commitTopAnchor 无条件落锚。审计原话：
     「250ms 节流没有尾沿补记，停滚后立即切换还可能记到较早的位置」——节流记录
     （recordTopAnchor）收敛高频事件不变，尾沿补记把最后一次节流采样与真实停滚
     落点之间的相位差抹平：连续滚动的每个事件都重置定时器，滚动停歇后定时器
     独触发一次，落锚必然是停滚时刻的重测值。回调重读实时状态（store getState +
     虚拟化稳定实例）：节流窗口内列表可能已被刷新替换，落锚必须反映停滚时刻的
     真实视口；filterKey 已变化的场景（上下文切换路径已 stash+clear）不得复活
     被丢弃的锚。 */
  const anchorCommitTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => {
    if (anchorCommitTimerRef.current != null) clearTimeout(anchorCommitTimerRef.current);
  }, []);
  const scheduleAnchorCommit = (scheduledFilterKey: string) => {
    if (anchorCommitTimerRef.current != null) clearTimeout(anchorCommitTimerRef.current);
    anchorCommitTimerRef.current = setTimeout(() => {
      anchorCommitTimerRef.current = null;
      const live = useAppStore.getState();
      const liveFilterKey = `${live.activeContentLayout}|${live.activeViewFilter}|${live.activeFeedFilter}|${live.timelineFilter}|${live.timelineSort}`;
      if (liveFilterKey !== scheduledFilterKey) return; // 上下文已切换：锚已存档/清空，尾沿不复活
      if (live.activeContentLayout === 'image') return; // 画廊不参与顶条锚（回落口径，与记录路径一致）
      const topIndex = rowVirtualizer.range?.startIndex ?? 0;
      const top = selectVisibleEntries(live)[topIndex];
      if (!top) return;
      commitTopAnchor(top.id, liveFilterKey, performance.now(), measureAnchorOffsetPx(topIndex));
    }, ANCHOR_RECORD_THROTTLE_MS);
  };
  /* 筛选上下文变化 → 重置基准并关闭本帧的滚出判定。
     与下面的归零 effect 同依赖，按声明顺序先执行 ⇒ 基准与本帧判定都已就绪，
     不依赖「归零 effect 先跑完」这一时序假设。
     TASK-111②：同时丢弃顶条锚——锚属于「上一个阅读上下文」（filterKey 逐字
     一致才允许回位），用户主动切布局/视图/范围/筛选/排序后旧锚绝不参与新
     上下文的后台刷新回位（双重保险：消费侧还有 filterKey 比对）。
     TASK-115①：丢弃前先按锚自身 filterKey 存档（stashTopAnchorForReturn），
     供切回该上下文时恢复——弃锚语义不变（活锚不进新上下文），只是多了归档。 */
  useLayoutEffect(() => {
    lastStartIndexRef.current = 0;
    scrollDrivenRef.current = false;
    /* TASK-115①：离开上下文先把活锚按其 filterKey 存档（切换返回恢复的数据源），
       再沿用既有弃锚语义——先存后清，顺序不可换。任何 filterKey 变化都是
       「离开」（含切排序/筛选）：存档按锚自身 filterKey 记账，回到该上下文
       才可能命中；切排序的新语境查不到档，裁定「不恢复」自然成立（规则表见
       readingPosition.ts 头注）。 */
    stashTopAnchorForReturn();
    clearTopAnchor();
  }, [filterKey]);
  /* 真实输入监听（挂载一次）：四类输入都能启动「用户滚动」的事实——
     wheel（滚轮/触控板）、touchmove（触屏拖动）、pointerdown（滚动条拖动、
     触摸按下）、翻页键（焦点在内部控件上时浏览器滚动最近的可滚祖先）。 */
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const latch = () => { userGestureRef.current = true; };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'PageUp' || e.key === 'PageDown' || e.key === 'Home' || e.key === 'End') latch();
    };
    el.addEventListener('wheel', latch, { passive: true });
    el.addEventListener('touchmove', latch, { passive: true });
    el.addEventListener('pointerdown', latch);
    el.addEventListener('keydown', onKey);
    return () => {
      el.removeEventListener('wheel', latch);
      el.removeEventListener('touchmove', latch);
      el.removeEventListener('pointerdown', latch);
      el.removeEventListener('keydown', onKey);
    };
  }, []);
  useEffect(() => {
    if (!useAppStore.getState().settings.markReadOnScrollOut) return;
    if (timelineFilter !== 'unread') return;
    const start = rowVirtualizer.range?.startIndex ?? 0;
    const scrollDriven = scrollDrivenRef.current;
    scrollDrivenRef.current = false; // 本次判定消费完毕，等待下一次真实滚动
    const { range, nextLastStartIndex } = scrollAwayRange({
      scrollDriven,
      startIndex: start,
      lastStartIndex: lastStartIndexRef.current,
      itemCount: items.length,
    });
    lastStartIndexRef.current = nextLastStartIndex;
    if (!range) return;
    const exitedIds: string[] = [];
    for (let i = range.from; i < range.to; i++) {
      const it = items[i];
      if (it && !it.isRead) exitedIds.push(it.id);
    }
    if (exitedIds.length > 0) {
      useAppStore.getState().markEntriesReadBulk(exitedIds);
    }
  }, [rowVirtualizer.range?.startIndex, items, timelineFilter]);

  /* 选中后的入窗统一由上方 focusCardAt 完成，按当前布局选择虚拟器并先检查
     浮层所有权。旧独立 effect 无条件调用 rowVirtualizer，会在画廊打开灯箱时
     再次滚动并绕过浮层让路；不得重建第二条 activeArticleId → scroll 链。 */

  /* TASK-111②：后台刷新保位——消费顶条锚。reloadFromBackend 以
     keepReadingPosition 落地（feeds-updated / 手动同步 / 单源刷新路径）时
     store bump positionRestoreNonce，本 effect 消费锚：锚 id 仍在新快照中 →
     程序性滚动回其新索引（新文章插入头部场景，抵消整体替换 + 头部插入造成的
     视觉跳动）；无锚 / filterKey 已变 / 锚 id 不在快照 → 回落现状（不强制顶部）。
     分流语义：
     - 锚与 filterKey 一起记账（readingPosition），消费时逐字比对——用户主动
       切范围/布局/视图/排序后锚已被 clearTopAnchor 丢弃且比对也不通过，
       导航路径的 reload 亦不 bump nonce（三重隔离）；
     - 复用 activeArticleId 定位 effect 的既有程序性滚动抑制机制
       （suppressNextScrollEvents → scrollToIndex，防回位被误判成用户滚动
       而整段标读）；align:'start'——锚即「可见首条」，对齐回视口顶 = 原位还原；
     - activeArticleId 的定位 effect 保持既有不变语义（选中文章仍由它负责），
       本 effect 只管滚动位置，两者互补不冲突；
     - 画廊不参与本机制（回落口径，本卡行为保持）：顶条锚的记账/消费两侧都
       跳过 image 布局——列模型虚拟化不改变画廊的锚参与语义，留待后续任务
       单独评估。 */
  const positionRestoreNonce = useAppStore((s) => s.positionRestoreNonce);
  useEffect(() => {
    if (positionRestoreNonce === 0) return; // 初值非信号
    if (activeContentLayout === 'image') return; // 画廊不参与顶条锚回位（回落口径）
    const idx = anchorRestoreIndex(peekTopAnchor(), filterKey, items);
    if (idx == null) return; // 无锚 / 上下文已切换 / 锚丢失 → 回落
    suppressNextScrollEvents();
    rowVirtualizer.scrollToIndex(idx, { align: 'start' });
    /* TASK-123①：卡片内像素偏移补加（对齐卡片顶后按锚 offsetPx 微调，
       精确还原刷新前的视口——含长卡片中部停留位置）。 */
    applyAnchorOffsetPx(peekTopAnchor()?.offsetPx ?? 0);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [positionRestoreNonce]);

  /* TASK-115①：切换返回恢复——消费 switchRestoreNonce（一次性定位）。
     nav 三路径缓存命中恢复 entries 时 bump（与本 effect 消费的 items 同一次
     原子写入，effect 闭包里 items/filterKey 已是恢复后的新语境）。存档锚在
     恢复列表 → scrollToIndex(align:'start') 对齐视口顶 = 回到离开时位置；
     无存档（首次进入）/ 锚丢失 → 归零回落（上方 filterKey 归零 effect 已把
     列表置顶，本 effect 不动作即是「顶部」）。
     与 TASK-111 刷新保位（上一 effect）不叠加：本 effect 只由 switchRestoreNonce
     触发、只消费**存档**锚（peekReturnAnchor），不读写 positionRestoreNonce、
     不消费活锚；刷新保位只由 positionRestoreNonce 触发、只消费活锚——触发源、
     锚来源、消费路径三者全部分离（双向隔离由回归网 t115 断言钉住）。
     声明顺序：必须在本文件更早的 filterKey 归零 effect 之后（同批 passive
     effect 按声明序执行——先归零后恢复，恢复定位是最终落点）。
     恢复成功后 rearmTopAnchor 把活锚重锚到落点（理由见 readingPosition.ts：
     防节流窗口把活锚滞留在恢复前位置，用户随即再离开时存档过期锚）。 */
  const switchRestoreNonce = useAppStore((s) => s.switchRestoreNonce);
  useEffect(() => {
    if (switchRestoreNonce === 0) return; // 初值非信号
    if (activeContentLayout === 'image') return; // 画廊不参与存档锚恢复（回落口径）
    const idx = anchorRestoreIndex(peekReturnAnchor(filterKey), filterKey, items);
    if (idx == null) return; // 无存档 / 锚丢失 → 归零回落（不猜）
    suppressNextScrollEvents();
    rowVirtualizer.scrollToIndex(idx, { align: 'start' });
    /* 【TASK-123 改动理由】rearm 补第 4 参（卡片内偏移随重锚落档——恢复落点含
       intra-item 偏移，活锚即停滚时的真实位置；t115-0 锁定的有序链保护意图
       不变：查档 → 决策 → 程序性滚动抑制 → scrollToIndex → 重锚）。 */
    rearmTopAnchor(items[idx].id, filterKey, performance.now(), peekReturnAnchor(filterKey)?.offsetPx ?? 0);
    /* TASK-123①：卡片内像素偏移补加（对齐卡片顶后按存档锚 offsetPx 微调）。 */
    applyAnchorOffsetPx(peekReturnAnchor(filterKey)?.offsetPx ?? 0);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [switchRestoreNonce]);

  /* TASK-115②：阅读器关闭焦点归还——消费 readerCloseNonce。关闭阅读器后把
     焦点归还原选中卡（复用 focusCardAt：原卡可见不滚、不可见 scrollToIndex
     定位后聚焦；滚动不动是既有语义——filterKey 未变不触发归零）。
     - 归还目标 = lastActiveArticleIdRef（activeArticleId 跟随 effect 记账，
       关闭时刻持有阅读器正在显示的文章 id）；
     - 原卡不在当前 items（阅读器开着时列表已切换）→ 归零回落不聚焦——
       焦点归还无对象，绝不猜（readerFocusReturnIndex 返回 null）；
     - 画廊不归还（回落口径，本卡行为保持）：列模型虚拟化后就地即可实现，
       但焦点归还语义扩展到画廊超出本卡边界，留待后续任务评估；
       与 TASK-111 回位、切换返回恢复同一回落口径。 */
  const readerCloseNonce = useAppStore((s) => s.readerCloseNonce);
  useEffect(() => {
    if (readerCloseNonce === 0) return; // 初值非信号
    if (activeContentLayout === 'image') return; // 画廊不参与焦点归还（回落口径）
    const idx = readerFocusReturnIndex(lastActiveArticleIdRef.current, items);
    if (idx == null) return; // 列表已切换 / 无档案 → 归零回落
    focusCardAt(idx);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [readerCloseNonce]);

  /* 滚动到底部附近 → 按需加载下一批文章（分页，避免一次性全量拉取）。 */
  const handleScroll = () => {
    if (activeContentLayout === 'image') {
      // global range 两端可能被不同高度的列钉住；用户滚动仍须重评逐列可见并集。
      const next = galleryWindowKey(galleryVirtualizer, scrollRef.current?.scrollTop ?? 0);
      if (galleryWindowRef.current !== next) {
        galleryWindowRef.current = next;
        setGalleryWindowEpoch((epoch) => epoch + 1);
      }
    }
    /* P3[F5]/fix-2：判定收口在 scrollAwayRead.isUserScrollEvent——只有「近期有
       真实输入且不在程序性滚动抑制窗口内」的 scroll 事件才算用户滚动。
       保留既有结论（||）：一次拖拽会产生多个 scroll 事件，标读 effect 只消费
       一次，后续事件不得把已置位的用户滚动结论冲掉。 */
    scrollDrivenRef.current = scrollDrivenRef.current || isUserScrollEvent({
      gestureSeen: userGestureRef.current,
      programmaticUntil: programmaticScrollUntilRef.current,
      now: performance.now(),
    });
    /* TASK-111②：顶条锚记录（节流收口在 readingPosition.recordTopAnchor）——
       以当前可见首条目 id + filterKey 记账，供后台刷新落地后回位。程序性滚动
       （J/K / 回位）也照记：那是用户此刻的阅读位置。画廊不记录（列模型虚拟化
       与顶条锚的语义扩展不在本卡范围；回位消费侧同样回落，两侧口径一致）。
       TASK-123①：锚载荷带卡片内像素偏移（measureAnchorOffsetPx 单点口径）；
       并调度尾沿补记（scheduleAnchorCommit——停滚定稿最终位置，抹平节流相位差）。 */
    if (activeContentLayout !== 'image') {
      const topIndex = rowVirtualizer.range?.startIndex ?? 0;
      const topItem = items[topIndex];
      if (topItem) recordTopAnchor(topItem.id, filterKey, performance.now(), measureAnchorOffsetPx(topIndex));
      scheduleAnchorCommit(filterKey);
    }
    const el = scrollRef.current;
    if (!el) return;
    // 距底部 600px 内视为"到底"，提前预加载，滚动体验更顺滑
    if (el.scrollHeight - el.scrollTop - el.clientHeight < 600) {
      void loadMoreArticles();
    }
  };

  /* TASK-052 空列表补拉 + TASK-094 不足一屏续拉：判定收口在 timelineRefill.refillDecision
     （纯函数，回归网直接断言）。列表为空、或非空但未撑满视口（scrollHeight<=clientHeight，
     onScroll 永不触发）且未到底时，主动续拉直到撑满或到底。连续自动调用有上限
     （AUTO_REFILL_MAX_CALLS）：后端持续返回整页新数据而可见集合不增长时停止，
     交给哨兵的「加载更多」按钮；可见进展（items 增长）或筛选口径变化即重置计数。
     loadMoreArticles 自带入口守卫（在途/已到底直接返回），挂载期重复调用是安全的。 */
  const autoRefillRef = useRef(0);
  const prevItemCountRef = useRef(0);
  const lastFilterKeyRef = useRef('');
  useEffect(() => {
    if (lastFilterKeyRef.current !== filterKey) {
      lastFilterKeyRef.current = filterKey;
      autoRefillRef.current = 0;
      prevItemCountRef.current = items.length;
    }
    if (items.length > prevItemCountRef.current) autoRefillRef.current = 0; // 有可见进展 → 重新计数
    prevItemCountRef.current = items.length;
    const el = scrollRef.current;
    /* filledViewport 与下方哨兵的「可滚动」同一测量：scrollHeight 比 clientHeight
       多出 1px 以上才算撑满（== 视为不可滚动）。 */
    const filledViewport = !!el && el.scrollHeight - el.clientHeight > 1;
    if (
      refillDecision({
        itemCount: items.length,
        exhausted: articlesExhausted,
        loading: articlesLoading,
        filledViewport,
        autoCalls: autoRefillRef.current,
      }) === 'refill'
    ) {
      autoRefillRef.current += 1;
      void loadMoreArticles();
    }
  }, [filterKey, items.length, articlesExhausted, articlesLoading, loadMoreArticles]);

  /* 哨兵「滚动加载更多」只在容器确实可滚动时出现（REQ-107：不可滚动的容器上
     用户执行不了「滚动」）。不可滚动且未到底时改渲染可点击的「加载更多」按钮。
     测量在 layout effect（paint 前）做：稀疏布局首帧不会闪现「滚动加载更多」。
     items/筛选口径变化、窗口尺寸变化都会改变可滚性，故一并监听。 */
  const [listScrollable, setListScrollable] = useState(true);
  useLayoutEffect(() => {
    const update = () => {
      const el = scrollRef.current;
      if (el) setListScrollable(el.scrollHeight - el.clientHeight > 1);
    };
    update();
    window.addEventListener('resize', update);
    return () => window.removeEventListener('resize', update);
  }, [items, filterKey, activeContentLayout]);

  /* 哨兵形态：判定收口在 timelineSentinel.sentinelMode（纯函数，回归网直接断言） */
  const sentinel = sentinelMode(items.length, articlesExhausted, articlesLoading);

  /* 画廊窗口（lanes 虚拟化实例的可见条目）与 roving tabindex 兜底：
     挂载集 = 可见范围 + overscan；焦点卡在窗口内 → 原样保留，不在（用户用
     鼠标滚到别处后按 Tab）→ 兜底窗口首卡，保证任何滚动位置下都恰有一张卡
     可 Tab 进入列表（判定单点在 GalleryLayout.galleryTabbableIndex）。 */
  const galleryVirtualItems = galleryVirtualizer.getVirtualItems();
  const galleryTabbable = activeContentLayout === 'image'
    ? galleryTabbableIndex(galleryVisibleIndexes(galleryVirtualItems, galleryVirtualizer.scrollOffset ?? 0, galleryVirtualizer.scrollRect?.height ?? 0), tabbableIndex)
    : tabbableIndex;

  /* 标题：布局名 [· 视图筛选] [(分类/源名称)] */
  let base = LAYOUT_NAMES[activeContentLayout] ?? '内容';
  if (activeViewFilter !== 'all') base += ` · ${VIEW_NAMES[activeViewFilter]}`;
  if (activeFeedFilter.startsWith('cat-')) {
    const cat = categories.find((c) => c.id === activeFeedFilter);
    if (cat) base += ` (${cat.name})`;
  } else if (activeFeedFilter !== 'all') {
    for (const c of categories) {
      const f = c.feeds.find((x) => x.id === activeFeedFilter);
      if (f) { base += ` (${f.name})`; break; }
    }
  }
  const totalFeedCount = categories.reduce((count, cat) => count + cat.feeds.length, 0);
  const selectedCategory = activeFeedFilter.startsWith('cat-')
    ? categories.find((cat) => cat.id === activeFeedFilter)
    : null;
  const selectedFeedBinding = activeFeedFilter !== 'all' && !activeFeedFilter.startsWith('cat-')
    ? categories
      .flatMap((cat) => cat.feeds.map((feed) => ({ cat, feed })))
      .find(({ feed }) => feed.id === activeFeedFilter)
    : null;
  const layoutHasFeeds = categories.some((cat) =>
    cat.feeds.some((feed) => resolveFeedLayout(feed, cat.layout) === activeContentLayout));
  const emptyCopy = (() => {
    if (totalFeedCount === 0) return '还没有订阅源，先添加一个';
    if (selectedCategory) {
      if (selectedCategory.feeds.length === 0) return '此分类还没有订阅源';
      if (!selectedCategory.feeds.some((feed) =>
        resolveFeedLayout(feed, selectedCategory.layout) === activeContentLayout)) {
        return '此分类没有绑定到当前布局的订阅源';
      }
    }
    if (activeFeedFilter !== 'all' && !selectedCategory) {
      if (!selectedFeedBinding) return '该订阅源已不存在';
      if (resolveFeedLayout(selectedFeedBinding.feed, selectedFeedBinding.cat.layout) !== activeContentLayout) {
        return '该订阅源未绑定到当前布局';
      }
    }
    if (!layoutHasFeeds) return '当前布局还没有绑定订阅源';
    if (activeViewFilter === 'starred') return '暂无收藏内容';
    if (activeViewFilter === 'today') return '今天暂无新内容';
    if (timelineFilter === 'unread') return '没有未读文章';
    return '没有匹配的文章';
  })();

  return (
    <section className={styles['timeline-col']} data-timeline-col="true">
      <div className={styles['timeline-control-bar']} data-timeline-control-bar="true">
        <div className={styles['control-bar-main-row']}>
          <h3 className={styles['view-title-text']}>{base}</h3>
          <div className={styles['filter-sort-group']}>
            {activeViewFilter === 'all' && (
              <button className={ctrl['toggle-action-btn']} onClick={toggleTimelineFilter} title={timelineFilter === 'all' ? '显示全部' : '仅显示未读'}>
                <Icons.unreadDot />
                <span>{timelineFilter === 'all' ? '全部' : '未读'}</span>
              </button>
            )}
            <button className={ctrl['toggle-action-btn']} onClick={toggleTimelineSort} title={timelineSort === 'newest' ? '按最新排序' : '按最早排序'}>
              <Icons.sort />
              <span>{timelineSort === 'newest' ? '最新' : '最早'}</span>
            </button>
            <button className={ctrl['toggle-action-btn']} onClick={markCurrentViewAllRead} title="将当前列表全部标为已读">
              <Icons.check />
              <span>全部已读</span>
            </button>
          </div>
        </div>
      </div>

      <div
        className={styles['timeline-scroll-body']}
        data-testid="timeline-scroll"
        style={activeContentLayout === 'image' ? { overflowAnchor: 'none' } : undefined}
        id="timelineContentScroll"
        ref={scrollRef}
        onScroll={handleScroll}
        tabIndex={-1}
        onFocusCapture={(e) => {
          const focusedCard = focusedCardDescriptor(e.target as Element);
          if (!focusedCard) return;
          focusedCardRef.current = { ...focusedCard, filterKey };
          setFocusIndex(focusedCard.index);
        }}
      >
        {items.length === 0 && (
          articlesLoading || backendReloadsInFlight > 0 ? (
            <div className={styles['timeline-empty-state']} role="status" aria-label="加载中">
              <span className={ctrl['load-more-spinner']} aria-hidden="true" />
              <span>加载中…</span>
            </div>
          ) : totalFeedCount === 0 ? (
            <TimelineEmptyGuide />
          ) : (
            <div className={styles['timeline-empty-state']}>
              {emptyCopy}
            </div>
          )
        )}

        {/* 画廊（瀑布流多列）：lanes 列模型 + 垂直虚拟化 */}
        {activeContentLayout === 'image' && (
          <div
            className={styles['gallery-masonry-grid']}
            data-virtual-wrap="gallery"
            ref={galleryVirtualizer.containerRef}
            style={{ position: 'relative', width: '100%' }}
          >
            {galleryVirtualItems.map((vi) => {
              const img = items[vi.index];
              if (!img) return null;
              const placement = galleryItemPlacement(vi.lane, galleryLanes);
              return (
                <div
                  key={vi.key}
                  data-index={vi.index}
                  data-card-id={img.id}
                  data-gallery-lane={vi.lane}
                  data-virtual-item="gallery"
                  ref={measureGalleryElement}
                  className={styles['gallery-virtual-item']}
                  style={{ position: 'absolute', top: 0, left: placement.left, width: placement.width }}
                >
                  <GalleryCard item={img} cardIndex={vi.index} tabbable={vi.index === galleryTabbable} lanes={galleryLanes} onMoveFocus={moveCardFocus} />
                </div>
              );
            })}
          </div>
        )}

        {/* 其余 4 种单列布局：虚拟滚动，只渲染视口 + overscan 内的条目 */}
        {activeContentLayout !== 'image' && items.length > 0 && (
          <div
            className={`${styles['timeline-virtual-wrap']} ${activeContentLayout !== 'article' ? styles['virtual-narrow'] : ''}`}
            data-virtual-wrap="timeline"
            style={{ height: rowVirtualizer.getTotalSize(), position: 'relative', width: '100%' }}
          >
            {rowVirtualizer.getVirtualItems().map((vi) => {
              const item = items[vi.index];
              if (!item) return null;
              return (
                <TimelineRowItem
                  key={vi.key}
                  vi={vi}
                  item={item}
                  measureRef={measureRowElement}
                >
                  {activeContentLayout === 'article' && <ArticleCard art={item} onSelect={selectArticle} cardIndex={vi.index} tabbable={vi.index === tabbableIndex} onMoveFocus={moveCardFocus} />}
                  {/* TASK-114 X2：Social/Notif 卡补 onSelect（Enter/Space=选中，与 ArticleCard 同语义） */}
                  {activeContentLayout === 'social' && <SocialCard item={item} cardIndex={vi.index} tabbable={vi.index === tabbableIndex} onSelect={selectArticle} onMoveFocus={moveCardFocus} onLayoutHeight={syncSocialItemHeight} />}
                  {activeContentLayout === 'podcast' && <PodcastCard item={item} cardIndex={vi.index} tabbable={vi.index === tabbableIndex} onMoveFocus={moveCardFocus} />}
                  {activeContentLayout === 'notification' && <NotifCard item={item} cardIndex={vi.index} tabbable={vi.index === tabbableIndex} onSelect={selectArticle} onMoveFocus={moveCardFocus} />}
                </TimelineRowItem>
              );
            })}
          </div>
        )}

        {/* 分页加载指示 / 滚动哨兵 */}
        {sentinel !== 'hidden' && !(items.length === 0 && (articlesLoading || backendReloadsInFlight > 0)) && (
          <div className={styles['timeline-load-more']} data-load-more="true">
            {sentinel === 'loading' ? (
              <span className={ctrl['load-more-spinner']} aria-label="加载中" />
            ) : sentinel === 'end' ? (
              <span className={styles['load-more-end']}>没有更多了</span>
            ) : !listScrollable ? (
              <button
                type="button"
                className={`${ctrl['toggle-action-btn']} ${styles['load-more-btn']}`}
                onClick={() => void loadMoreArticles()}
              >
                加载更多
              </button>
            ) : (
              <span className={styles['load-more-idle']}>滚动加载更多</span>
            )}
          </div>
        )}
      </div>
      <div className="sr-only" role="status" aria-live="polite" aria-atomic="true" data-live-region="timeline">
        {liveMessage}
      </div>
    </section>
  );
}
