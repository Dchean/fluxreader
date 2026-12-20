# 前端结构台账

前端组件、样式类与令牌的唯一台账。改前端结构（增删组件、类名体系调整、令牌增删）时同批更新本页。前端分层方案与架构归属见 [架构](architecture.md) 的前端节；测试分层见 [开发与门禁](development.md)。

## 规模与分层

- 源码：既有业务页面继续使用 `src/styles/base.css` 的全局类；`src/styles/tokens.css` 聚合 `src/styles/tokens/` 下的六类令牌，入口为 `src/index.css`。`src/ui/` 原子控件使用局部 `*.module.css`，既有 `src/components/` 尚未迁入。
- 令牌层：`base.css`、`typography.css`、`spacing.css`、`layers.css`、`motion.css` 与 `themes.css` 分别定义语义兼容映射、排版、格栅/尺寸、层级、动效与主题色。主题矩阵覆盖 `blue`/`zinc`/`purple`/`emerald`/`terracotta` × `light`/`dark`；`node tools/check-theme-contrast.mjs` 为每套主题的 64 组文字和交互边界配对计算 WCAG 2.1 对比度，`npm run check:contrast` 是便捷入口。新主题必须补齐浅色与深色并通过该门禁。
- 控件层：`src/ui/` 提供 `Button`、`IconButton`、`Input`、`Textarea`、`Select`、`Switch`、`SegmentedControl`、`Slider`、`Badge`、`StatusPill`、`Card`、`EmptyState`、`ErrorBanner`、`Modal`、`ConfirmDialog`、`ContextMenu`、`SettingSection`、`SettingRow`、`Tooltip` 与 `icons/`。样式经原生 CSS Modules 消费设计令牌；既有兼容控件仍在 `src/components/primitives.tsx`，逐步切换由后续切片完成。
- 复合块：无统一层。复合结构分散在页面组件内：`Timeline` 的五种卡片（`ArticleCard`、`SocialCard`、`GalleryCard`、`PodcastCard`、`NotifCard`）与独立行项 `TimelineRowItem`，其中社交/通知卡复用局部译文状态行 `CardTranslationStatus`，各自持有显隐状态、正文/译文渲染和事件；`Overlays` 的七个弹窗（`SearchModal`、`Lightbox`、`NewCategoryModal`、`AddFeedModal`、`EditFeedModal`、`RenameCategoryModal`、`CloseAskDialog`），其中 Add/Edit Feed 的摘要与翻译模式字段复用局部无状态呈现块、各自表单持有状态与提交；`SyncTab` 的分区、`PlayerBar` 的全屏覆盖层。
- 阅读操作：`src/store/selectors.ts` 的 `selectReaderFulltextAction` 是 Reader 工具栏和文章右键菜单共享的全文入口判据；入口资格、恢复/提取忙态与展示标签由该 selector 统一计算。

## 类名账目

- 已定义 CSS 类 354 个（2026-11-19 基线 `30cfd65` 按同一口径复扫；2026-11-15 基线 `77c1964` 为 366 个，S3a 删除 12 个零引用类后为 354；扫描口径见文末）。
- 零引用类：无（原 12 个零引用类已于 2026-11-15 批 F-1 删除，见 docs/audits.md；此后新增死类按清理批次流程处理并同步本台账）。
- 动态拼接契约：同步指示器变体类由 `src/components/Sidebar.tsx` 以 `sync-status-row--{tone}` / `sync-dot--{tone}` 模板拼接；tone 取值以 `src/lib/syncPill.ts` 的 `SyncIndicatorTone` 为准（`local`/`pending`/`syncing`/`success`/`error` 五值）。四值各有变体类定义；`local` 值复用基类灰样式、无 `--local` 变体。改动 tone 集合必须同步：`syncPill.ts`、`Sidebar.tsx`、`base.css`、`tools/component-tests/sync-indicator.test.mjs`。
- 无样式 className 锚点：`error-center-dialog`、`hydrate-failure-text`、`load-more-btn` 是组件/契约测试的选择器或字符串锚（`tools/component-tests/`、`tools/frontend-tests/ui-contracts.mjs`）；`player-full-progress` 是 PlayerBar 的无样式包装层。这些类名不是样式载体，重命名前先查 `tools/` 引用。

## 组件清单

- `src/App.tsx`：`App`、`ToastPill`
- `src/components/Timeline.tsx`：`Timeline`；卡片 `ArticleCard`、`SocialCard`、`GalleryCard`、`PodcastCard`、`NotifCard`；局部共享译文状态行 `CardTranslationStatus`；行项 `TimelineRowItem`；滚动效应消费 `scrollAwayRange`/`isUserScrollEvent`，阈值契约见「口径边界」
- `src/components/Overlays.tsx`：`SearchModal`、`Lightbox`、`NewCategoryModal`、`AddFeedModal`、`EditFeedModal`、`RenameCategoryModal`、`CloseAskDialog` 及各 `*ModalBody`（`CloseAskDialog` 的「遮罩/Esc 只取消、只有显式按钮提交关闭」与 `Lightbox` 的浮层自身 Esc 判序见[契约单点](contracts.md)的「浮层与键盘判序（Escape/IME/关闭询问）」行）
- `src/components/PlayerBar.tsx`：`PlayerBar`、`PlayerFullOverlay`
- `src/components/primitives.tsx`：见"控件层"
- `src/ui/`：原子控件、`icons/` 与共享 `controls.module.css` / `primitives.module.css`
- `src/components/Reader.tsx` / `src/components/ReaderProse.tsx`：`Reader`、`ReaderProse`
- `src/components/Sidebar.tsx`：`Sidebar`、`FeedFavicon`
- `src/components/ContextMenu.tsx`：`ContextMenuHost`
- `src/components/ErrorCenter.tsx`、`ErrorBoundary.tsx`、`HydrateFailure.tsx`、`CoverImage.tsx`、`icons.tsx`：`ErrorCenterDialog`、`ErrorBoundary`、`HydrateFailure`、`CoverImage`、`Icons`
- `src/components/SettingsModal.tsx` 与 `src/components/settings/`：**12 个** Tab/Section（8 Tab：`General`/`Appearance`/`Reading`/`Feeds`/`Ai`/`Sync`/`Shortcuts`/`About`；4 Section：`CacheCleanup`/`DatabaseBackup`/`PortableBackup`/`LocalSync`）；`AutoStartSwitch`/`SettingsSidebarFooter` 不是 Tab/Section；该目录 `.tsx` 共 15 个；共享常量在 `shared.ts`（实际导出 `TAB_META`/`PALETTES`/`FONT_OPTIONS`/`LAYOUT_NO_AI`/`DEFAULT_PROMPTS`/`CACHE_PERIODS`/`AiConfigState`/`PendingDelete`）；`settings/layoutOptions.tsx` 的 `LAYOUT_OPTIONS` 是**五布局选项单点**，由 `src/store/selectors.ts` 的 `CONTENT_LAYOUTS`/`LAYOUT_NAMES` + `icons.tsx` 的 `LayoutIcon` 派生，设置页与 `Overlays` 浮层共用同一份，共 **5 处**消费：`src/components/settings/FeedsTab.tsx` 的源行先置 `'inherit'`、再 spread `LAYOUT_OPTIONS`，`src/components/Overlays.tsx` 的两处（`AddFeedModal`、`EditFeedModal`）在 spread 出来的选项上追加「继承」项；**不带**继承项的另有两处——`Overlays.tsx` 的 `NewCategoryModal`（新建分类的默认布局）与 `FeedsTab.tsx` 的分类行默认布局，都直接 `options={LAYOUT_OPTIONS}`（行为差异：分类默认布局没有「继承」可选，只有源/新增源/编辑源三处有）；`LAYOUT_OPTIONS` 只在此处定义，不许在页面里各拼一份
- Hooks：`useAutomaticAi`、`useEnteringClass`、`useFocusTrap`、`useImageResource`、`useProseImages`、`useTauriEvent`
- 状态层：`src/store/` 10 个 slice 与顶层 `internals.ts`/`types.ts`/`selectors.ts`/`bodyCache.ts`/`aiPolicy.ts`/`aiConfigWrites.ts`/`readingSession.ts`/`scopeId.ts`/`settingsValidation.ts`/`syncErrors.ts`，数据流见 [架构](architecture.md)。**前端实体模型单点在 `src/types.ts`**（不是 `src/store/types.ts`）：`ArticleEntry`、`ContentLayoutType`（`article`/`social`/`image`/`podcast`/`notification` 五值）、`PublishedAtSource`（四值，**是 `db/schema.sql` 的 `published_at_source` CHECK 的 TS 镜像**）；同文件也是设置项运行时取值白名单单点：`STARTUP_VIEW_OPTIONS`/`STARTUP_VIEWS`、`THEME_MODES`、`PALETTE_THEMES`、`DEFAULT_OPEN_MODES`、`SYNC_MODES`（UI 选项与 store 校验共用一份，防「设置页提供、白名单不认」的历史漂移）。改布局类型或发布时间来源必须同改 `db/schema.sql` 的 CHECK 与 `src/store/selectors.ts` 的 `CONTENT_LAYOUTS`/`LAYOUT_NAMES`。
- 口径边界：下列纯函数模块不列入本台账（没有组件或样式载体，按纯函数模块对待）：`src/components/GalleryLayout.ts`（画廊几何与挂载上界）、`src/components/shortcutYield.ts`（浮层快捷键让路）、`src/components/settings/compareVersions.ts`（版本比较）、`src/components/scrollAwayRead.ts`（滚出列表上方标已读）。
- `compareVersions.ts` 三段：`compareVersions` 按点分数字逐段比、缺段按 0；`isComparableVersion` 只认 `/^\d+(\.\d+)*$/`，空串与 `v` 前缀不可比；`shouldOfferUpdate` 要求两端都可比较才比较，否则 **false —— 未知 ≠ 有更新**。本地版本未就绪（`getVersion` 在途/失败）时调用方要给「无法确定本地版本」，**不许**说「已是最新」——这是 P2-7 的误判来源。
- 「滚出列表上方 ⇒ 标已读」的判定收口在 `scrollAwayRead.ts`，两条**同时成立**才算：① 本次 `startIndex` 变化确由**用户滚动**引起；② `startIndex` 相对基准**递增**。`scrollAwayRange` 三个出口：非用户滚动 → `range: null` 只对齐基准；`start <= last` → `range: null`；否则 `[last, start)`；`startIndex` 夹取到 `[0, itemCount]`。`isUserScrollEvent`：抑制窗口内一律 false，窗口外还要求 `gestureSeen`（wheel/touchmove/pointerdown/翻页键）为真；程序性滚动与筛选归零先把窗口推到 `now + PROGRAMMATIC_SCROLL_SUPPRESS_MS`（**150 ms**）。修前 `onScroll` 无条件置位会把用户从未见过的条目整段标已读并同步远端，**不许**改回无条件置位。

## 扫描口径

重新生成台账：业务全局类扫描 `src/**/*.{ts,tsx}` 静态 className 字符串与模板片段，对照 `src/styles/**/*.css`；CSS Modules 类名按模块局部作用域核对，并对模板片段检查动态拼接。全局类旧基线为 2026-11-19 的 354 类/81 个源码文件（基线 `30cfd65`），CSS Modules 的局部类不计入该旧基线。
