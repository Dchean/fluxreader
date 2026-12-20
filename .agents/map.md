> **写入契约**：本图唯一登记真实存在的模块职责、依赖方向、统一收口点、设计令牌/组件字典及 `docs/` 外部参考入口；结构变化时同批更新。

# 模块地图

## 进程与依赖方向

FluxReader 基于 Tauri 2、React 19、TypeScript、Zustand 与 SQLite 构建。前端经 `src/lib/api.ts` 调用 Rust IPC 命令，Rust 独占 SQLite、HTTP 抓取/同步、DPAPI 凭据与系统媒体控制。

```text
src/ → src/lib/api.ts → src-tauri/src/commands/ → services/、sync/、storage/、ingestion/ → contract/
```

当前已完成后端 2.0 存储与核心服务原子切流（R2a）、IPC / 语义事件 / 前端宿主边界切流（R2b）、前端状态内核提纯与契约单点消费（R3）、全站令牌/浮层栈/CSS Modules 切流与上帝组件拆解（R4）以及 50k 无 `ANALYZE` 压测索引裁剪、死注释清零与全量 `check:design` 严格门禁收口（R5）：`src-tauri/src/contract/`、`src-tauri/src/storage/`（唯一数据库 `fluxreader-v3.db`，21 个显式索引，已裁剪冗余 `idx_alias_lookup`、合并 `counts_snapshot_with_layout` 单趟聚合、切至行值 Keyset 比较并清理 v2 残留 `init_rows` 全表扫描）、`src-tauri/src/sync/providers/`、`src-tauri/src/sync/reconciler.rs`、`src-tauri/src/services/portable.rs`、`src-tauri/src/commands/` 与 `src-tauri/src/lib.rs`（精确 65 条 `snake_case` IPC 命令、`camelCase` DTO、8 类语义事件 + `ai:stream` 通道）已收口至 v3 净室架构并物理删除 [历史] `src-tauri/src/db/`、[历史] `src-tauri/src/services/portable_v3.rs` 与 `rusqlite_migration`；前端 `src/lib/api.ts` 与 `src/lib/external.ts` 为全仓唯一 `@tauri-apps/*` 与 `__TAURI_INTERNALS__` 宿主边界，状态内核已拆净 [历史] `src/store/internals.ts` 并提纯共享 `LRUMap`/`writeQueue`/`configWriteBarrier` 与 `app_bootstrap` 元数据单点消费；全站 15 类浮层已切流至 `src/ui/` + `src/ui/overlayStack.ts` + 16 档 `src/styles/tokens/layers.css`，业务视图已拆分并切至 8 份领域 CSS Modules + `src/styles/global.css`，物理删除 [历史] `src/styles/base.css`、[历史] `src/components/primitives.tsx` 与 [历史] `src/ui/Select.tsx`；全仓 86 份文件的失效旧文档注释已清零，本地 `npm run check:quick` 与 `.github/workflows/ci.yml` 已统一为单条严格阻断门禁 `npm run check:design`（`tokens`/`zindex`/`notes`/`ipc` 全量 0 违例）。

## 统一收口点

| 领域 | 唯一入口 |
| --- | --- |
| 共享契约（常量/设置/错误/事件/DTO） | `src-tauri/src/contract/`（R2a/R2b 已全面切流，前端经 `app_bootstrap` 消费） |
| 前端 IPC 与宿主桥接 | `src/lib/api.ts`（唯一 IPC/事件/窗口/自启桥接，与 `src-tauri/src/lib.rs` 65 条命令 1:1 对齐，消费 8 类语义事件 `library:updated`、`sync:activity`、`sync:queue`、`sync:outbox`、`sync:error`、`retention:health`、`player:media`、`app:close-ask` 与 `ai:stream`） |
| 外链与目录打开 | `src/lib/external.ts`（唯一 `@tauri-apps/plugin-opener` 收口：`openExternalWithFeedback` 仅 HTTP/HTTPS + `revealItemInDir`） |
| 数据库写入与 FIFO 锁 | `src-tauri/src/storage/writer.rs`（唯一写入与事务收口） |
| 同步冲突政策、端点脱敏与双向对齐 | `src-tauri/src/sync/conflict_policy.rs`、`src-tauri/src/sync/credentials.rs`（`validate_sync_endpoint_url`/`sanitize_suggestion_endpoint`）、`src-tauri/src/sync/providers/`、`src-tauri/src/sync/reconciler.rs` |
| HTML 渲染净化（写读双端） | `src-tauri/src/sanitize.rs` 的 `sanitize()` |
| 设计令牌、全局基础样式与浮层栈 | `src/styles/tokens.css`、`src/styles/global.css`、`src/ui/overlayStack.ts`、`src/ui/` |
| 文档与设计/对比度门禁 | `tools/docs-check.mjs`、`tools/design-contract-check.mjs`、`tools/check-theme-contrast.mjs` |

## 前端 src/

- **应用壳层与视图**：`src/App.tsx` + `src/App.module.css` 装配三栏/两栏壳层与全局监听；`src/components/` 承载全部领域视图与对应 CSS Modules（公共控件样式 `src/components/controls.module.css`、`Sidebar.tsx` + `Sidebar.module.css`、`Timeline.tsx` + `Timeline.module.css` + `src/components/timeline/`〔5 独立布局卡、`cardHelpers.ts`、`cardShared.tsx`、`TimelineEmptyGuide.tsx`〕、`Reader.tsx` + `ReaderProse.tsx` + `Reader.module.css`、`PlayerBar.tsx` + `PlayerBar.module.css`、`Overlays.tsx` + `Overlays.module.css` + `src/components/overlays/`〔`SearchModal.tsx`、`Lightbox.tsx`、`FeedModals.tsx`、`DialogModals.tsx`〕、`SettingsModal.tsx` + `Settings.module.css` + `src/components/settings/`〔6 分区设置页，含 `SyncStatusCards.tsx`、`SyncConnectionForm.tsx`〕、`ErrorCenter.tsx`、`ContextMenu.tsx`；[历史] `src/components/primitives.tsx` 已物理删除）。
- **状态与内核**：`src/store.ts` 组合 Zustand 切片（`src/store/slices/`）；`src/store/storeRef.ts`、`src/store/queryScope.ts`、`src/store/viewCache.ts`、`src/store/optimisticArticleState.ts`、`src/store/configWriteBarrier.ts`、`src/store/readingSession.ts`、`src/store/bodyCache.ts`、`src/store/aiPolicy.ts`、`src/store/aiConfigWrites.ts`、`src/store/settingsValidation.ts` 管理句柄、范围/索引、视图 LRU、乐观读藏与计数对账、无状态写屏障、缓存、策略与 `app_bootstrap` 元数据单点消费；`src/lib/` 集中 IPC、外链、图片代理（`imageProxy.ts`）、阅读位置（`readingPosition.ts`）、同步状态灯（`syncPill.ts`）、文案策略（`copyPolicy.ts`）、OPML 导入收口（`opmlImport.ts`）、共享串行写队列（`writeQueue.ts`）与共享 `LRUMap`（`lru.ts`）。
- **设计令牌字典（6 维）**：`src/styles/tokens.css` 聚合 `src/styles/tokens/{base,typography,spacing,layers,motion,themes}.css`（覆盖 5 色系 × 浅/深 10 套 WCAG AA 主题、排版阶梯、4px 间距/圆角、16 档单调层级 `--z-sticky` 至 `--z-restore-lock`、动效与全局 reduced-motion），配精简全局基础样式 `src/styles/global.css`（[历史] `src/styles/base.css` 已物理删除）。
- **公共原子组件字典**：`src/ui/` 提供 CSS Modules 原子控件（`Button`、`IconButton`、`Input`、`Textarea`、`Dropdown`、`Switch`、`SegmentedControl`、`Slider`、`Badge`、`StatusPill`、`Card`、`EmptyState`、`ErrorBanner`、`Modal`、`ConfirmDialog`、`ContextMenu`、`SettingSection`、`SettingRow` + `settingRowContext.ts`、`Tooltip`、`icons/`）及显式层级 Escape 栈 `src/ui/overlayStack.ts`（[历史] `src/ui/Select.tsx` 已由 `Dropdown` 统一收口并删除，全站 15 类浮层与业务视图已全量接入）。

## 后端 src-tauri/src/

- **契约层**：`src-tauri/src/contract/{mod,limits,meta,settings,errors,events,dto}.rs` 收口常量预算、UA 与版本元数据、29 项设置 Schema、`ErrorCode`/`ContractError`、语义事件载荷与 `camelCase` DTO。
- **存储层**：`src-tauri/src/storage/{mod,connection,backup,writer,url_norm}.rs`、`src-tauri/src/storage/schema.sql` 与 `src-tauri/src/storage/repo/{folders,feeds,articles,contents,aliases,sync_state,outbox,ai_cache,settings,tombstones}.rs` 提供唯一 v3 12 表 + FTS5 净室存储、`VACUUM INTO` 10 份本机快照、完整订阅 outbox 状态机、Keyset 游标分页、双端净化与有界正文清理（[历史] `src-tauri/src/db/` 已于 R2a-2B 物理删除）。
- **协议与同步层**：`src-tauri/src/sync/`、`src-tauri/src/sync/providers/{mod,types,greader,fever}.rs`（枚举分派 GR/Fever 协议归一化与 `effective_fetch_policy`）、`src-tauri/src/sync/reconciler.rs`（L1–L4 双向对齐引擎、跨源滞回与抢先意图升格）、`src-tauri/src/greader.rs`、`src-tauri/src/fever.rs`、`src-tauri/src/sync_http.rs`、`src-tauri/src/endpoint_resolve.rs` 负责 Google Reader / Fever 三通道同步。
- **抓取、AI、备份与宿主**：`src-tauri/src/ingestion/`（直连抓取/解析/Favicon）、`src-tauri/src/sanitize.rs`、`src-tauri/src/extraction.rs`、`src-tauri/src/image_requests.rs`、`src-tauri/src/ai.rs`、`src-tauri/src/ai_segments.rs`、`src-tauri/src/opml.rs`、`src-tauri/src/services/portable.rs`、`src-tauri/src/scheduler.rs`、`src-tauri/src/credentials.rs`、`src-tauri/src/connection_suggestion.rs`、`src-tauri/src/diagnostics.rs`、`src-tauri/src/media.rs`、`src-tauri/src/navigation.rs`、`src-tauri/src/window_startup.rs`、`src-tauri/src/state.rs`、`src-tauri/src/error.rs`、`src-tauri/src/commands/`、`src-tauri/src/lib.rs`。

## 工具与门禁

- **文档与设计门禁**：`tools/docs-check.mjs` + `tools/docs-check.test.mjs`（单轨结构、白名单、盘符路径、反向归档链接与源码存在性校验）；`tools/design-contract-check.mjs`（裸色值、裸 `z-index`、失效旧路标、IPC 双向 65 命令对齐 + `@tauri-apps/*` 与 `__TAURI_INTERNALS__` 零越界泄漏校验；全量严格 `npm run check:design`〔`tokens`/`zindex`/`notes`/`ipc` 0 违例〕已纳入 `check:quick` 与 CI 阻断，另提供子集命令 `check:design:ui` 与 `check:design:ipc`）；`tools/check-theme-contrast.mjs`（10 套主题 WCAG 2.1 对比度）。
- **测试运行器与单例别名契约**：`tools/frontend-regression.mjs`（经 `tools/test-loader.mjs` 装载 `dist-test/`）、`tools/component-regression.mjs`（经 `tools/ui-loader.mjs` 支持 `.module.css` Proxy 与 `STORE_ALIAS` 5 项单例映射，改状态模块路径时须同步 `tsconfig.test.json` 与 `tools/ui-loader.mjs`）、`tools/ui-layout-regression.mjs`（Edge headless CDP 布局与键盘回归）、`tools/release/release-lib.mjs` + `tools/release/release.test.mjs`。

## 外部协议与发布参考

`docs/` 仅保留以下 3 篇外部协议与发布静态参考（唯一登记于此）：

- [同步协议与服务端兼容矩阵](../docs/sync-compat-matrix.md) — Google Reader / Fever 外部协议能力差异与真实服务端实测边界
- [便携备份与本机恢复](../docs/backup.md) — `.flxb` v5 二进制帧规范、OPML 边界与 SQLite 本机快照说明
- [发布流程与说明文案](../docs/release.md) — `dev`（Beta `vX.Y.Z-beta.N`）/ `main`（Stable `vX.Y.Z`）双通道分流、GitHub Actions Release 与 annotated tag 附注协议
