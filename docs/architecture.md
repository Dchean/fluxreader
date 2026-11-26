# 当前架构

本页描述当前代码的事实边界，不记录历史演进。决定理由见 `.agents/archive/legacy-workflow/notes/`，未关闭项见 [roadmap](roadmap.md)。

## 进程与依赖方向

FluxReader 是 Tauri 2 Windows 桌面应用：React/TypeScript 前端经 IPC 调用 Rust 命令层，Rust 侧独占 SQLite、HTTP 与系统媒体控制。

```text
React store/components (src/)
  → invoke → src-tauri/src/commands/（薄命令层）
    → db/（schema、迁移、领域查询与事务）
    → sync/（RSS 服务双向同步：Content/State/Push 三通道）
    → local_sync/（纯本地 WebDAV 持续同步 + 便携导出/恢复）
    → ingestion/（直连抓取、解析、分段落库）
    → scheduler.rs（定时刷新、封面补全、保留维护；窗口聚焦触发的同步与新文章通知也在此）
    → ai.rs、ai_segments.rs、sanitize.rs、media.rs、image_requests.rs（均为单文件模块）
```

- `lib.rs` 负责模块声明、托盘/窗口生命周期与命令注册；业务主体在领域模块。例外：关闭询问命令 `resolve_close`（读写 closeToTray/closePromptShown）与进程退出排空编排（停双 runtime、各 3 秒 drain、记诊断）直接写在 `lib.rs`。
- 命令层短小：取状态锁 → 调用 `db::` 类型化函数或运行协调器 → 返回可序列化行。
- HTTP 与文件处理不持数据库锁；数据库写入走统一的写预留入口（见下）。
- `webdav_transport.rs` 是不依赖应用数据库与同步策略的独立传输层；`local_sync` 在其上实现协议与状态机。
- 前端不直接访问 SQLite 或网络凭据；同步、备份、AI 等服务配置只经后端命令。
- AI 的服务配置、订阅三态及流式终态分别由[契约单点](contracts.md)指向唯一实现与维护说明；普通 AI 行为开关与本机服务凭据有不同的同步范围。
- 关闭与退出：`CloseRequested` 恒 `prevent_close`——首次（`closePromptShown` 未置位）发 `close-ask` 并等前端 `close-ask-ack`，10 s 无 ack 兜底按托盘隐藏；`lib.rs::resolve_close(action, remember)` 在同一事务写 `closeToTray` + `closePromptShown`，非首次按 `closeToTray` 隐藏或退出。`ExitRequested` 先 `prevent_exit`，停 RSS 与本地同步双 runtime、各 3 s drain、记一条 `shutdown` 诊断后 `app.exit`。单点是[契约单点](contracts.md)的「关闭协议与退出排空」行。

## IPC、事件与托盘

- 命令与事件是两条独立通道：命令表见[契约单点](contracts.md)的「IPC 命令表」行（`invoke_handler` 注册），事件面见同表的「IPC 事件面（名称/载荷/发射条件）」行。逐事件载荷与发射条件只写在契约行，本节只写归口与纪律。
- 事件一律**锁外发射**：`sync-queue-changed` 与 `subscription-outbox-changed` 由调用方在事务提交后触发，函数内部只短持锁读统计；载荷形态是纯函数（`db/sync_queue.rs::queue_changed_payload`、`db/outbox.rs::subscription_outbox_changed_payload`），便于单测锁定 wire 形态。
- `sync-activity` 的 `sequence` 在 `EVENT_ORDER` 互斥量下全局单调分配，前端按 `id` + `sequence` 去重排序；没有真实数据变化不发 `feeds-updated`（本地同步侧以 `data_revision` 是否变化为判据）。
- 托盘菜单项固定 id `show`/`refresh`/`quit`（`lib.rs` 用 `MenuItem::with_id` 注册）；`refresh` 的文案随 `syncMode` 就地更新，由 `scheduler.rs::refresh_all_menu_label` 生成、`set_tray_refresh_mode` 落地（注册走 `scheduler::register_tray_refresh_item`）。
- 前端消费统一走 `src/components/useTauriEvent.ts`（挂载/卸载竞态安全），事件名与载荷类型在 `src/App.tsx` 与 `src/store/types.ts`；改事件名必须同改这两处。

## 数据库与 schema 归属

- 单文件 SQLite（bundled），单写连接由 `state::AppState.db` 持有；连接建立、WAL/foreign_keys/busy_timeout 与格式拒绝集中在 `db/migrations.rs` 的 `open_with_report`；`db.rs` 是门面再导出与 writer 接线。
- `db/schema.sql` 是当前格式的权威结构；`db/migrations.rs` 只有一条 `M::up(include_str!("schema.sql"))` 与 `LATEST_SCHEMA_VERSION`/`APPLICATION_ID`，**没有逐版本升级步骤**；当前格式用独立 application_id/schema version 识别，旧库与旧格式文件只读拒绝，不自动迁移。
- 领域模块：`db/articles.rs`（列表、搜索、读藏、计数、缓存清理）、`db/feeds.rs`/`folders.rs`（订阅与分类）、`db/contents.rs`（正文与媒体引用）、`db/ai_segments.rs`（AI 分段缓存）、`db/identity.rs`/`url_norm.rs`（身份与规范化）、`db/settings.rs`（设置策略）、`db/sync_queue.rs`/`sync_map.rs`/`outbox.rs`（同步队项、映射与订阅写回）、`db/backup.rs`/`body_retention.rs`（快照与正文保留）、`db/writer.rs`（写预留）。
- 本地同步状态表（`local_sync_*`）的 CREATE 语句都在 `db/schema.sql`；`local_sync/database.rs` 注册 `flx_*` SQL 函数并补建局部索引。逻辑赢家、候选、journal、工作队列、正文 hold/receipt、对象缓存与接收状态都在这组表中。
- `db/settings.rs` 一次定义设置名、值域与同步/便携/本机可见范围。`app_settings` **每一次变更都是整包读-改-写**，没有任何单键 UPDATE；写入入口共**三处**：① 用户改设置——`patch_app_settings` → `commands/settings.rs::apply_app_settings_patch`（逐键 `db::validate_app_setting`；坏包/非对象包返回 `invalidSettings` 并保留原值）；② 便携/新设备恢复——`local_sync/backup.rs::restore`（先按 `SETTINGS` 移除本机键，再写入备份值、`syncMode` 缺省 `direct`，并 `seed_restored`）；③ 同步投影落库——`local_sync/database.rs::apply_projection`（每个 `p/*` 复跑 `local_sync/model.rs::validate_setting`，非法值拒该键、不静默夹）。通用 IPC 命令 `set_setting` 落到 `commands/settings.rs::apply_setting`，对 `app_settings` 返回 `protectedSetting`（"普通设置必须通过字段补丁保存"）；**底层 `db::set_setting` 本身不拒绝**——上述三处合法入口都调它。
- 本地同步的后台连接不是单写连接的替代：每条 lane 每轮经 `local_sync/runtime.rs::background_database` 新开独立连接（`foreign_keys=on`、`busy_timeout=5 s`），启动时先清掉上一进程遗留的 `state-build`/`body-build`/`snapshot`/`validation-reader` roots 与 pins。

### 列级语义

只写有独立语义的列；其余列的结构与 CHECK 以 `db/schema.sql` 为权威。

- `published_at_source` 是四值状态机，值域以 `db/schema.sql` 的 CHECK 为权威：`feed`（源提供可用日期）、`feed_clamped`（源日期落在 now+24h 之后，`published_at` 被夹到抓取时刻；未来 2 小时内的日期不夹、仍记 `feed`）、`inferred_fetch`（源未提供日期，`published_at` 取 `first_seen_at` 兜底）、`legacy_unknown`（旧库无法判定）。**`first_seen_at` 是时间列，不是本状态的值**；本机刷新路径只在新行写入一次、之后任何刷新都不改写，**例外**是 `local_sync/database.rs::apply_projection` 的 `UPDATE articles`——它以 `first_seen_at = COALESCE(?7, first_seen_at)` 在应用对端投影时可从对端覆盖该值。写入口按三值写入：`db/articles.rs` 的新行插入按 `(源日期是否为空, published_at_clamped)` 判 `feed`/`feed_clamped`/`inferred_fetch`；`legacy_unknown` 也是**合法线值**，可经 `local_sync/database.rs::apply_projection` 的对端寄存器回填进入本机新行。刷新路径的 `published_at_source` CASE 是**任何源状态、只升不降**：真实**未钳制**的源日期出现时，`feed` 保持 `feed`，其余任何源状态（含 `feed_clamped`）一律升为 `feed`；出现的是钳制日期时 `inferred_fetch`/`legacy_unknown` 升为 `feed_clamped`；源日期缺失时状态不升级——`feed`/`feed_clamped` 命中各自的前置支、`inferred_fetch`/`legacy_unknown` 落 `ELSE` 保持原值；总之四种状态一律不降级。锁定 = `time_identity_e2e` 的 `missing_source_date_uses_first_seen_once_and_stays_stable`、`later_source_date_upgrades_once_and_never_rolls_back`、`future_source_date_is_clamped_marked_and_identity_stays_stable`（其 `assert_eq!(upgraded.published_at_source, "feed")` 直接锁定 `feed_clamped`→`feed`）、`legacy_unknown_upgrades_only_when_real_source_date_appears`。
- 正文相关列各管一段：`extraction_source` 区分正文来自 `rss` 与抽取；`image_source` 是 `rss`/`page` 两值；`images_json` 是文章当前图片集（有 `contents` 图集时镜像它，否则由 `image_url` 合成）；`media_revision` 只在媒体实际输出变化时递增；`ai_epoch` 随正文/AI 输入变化递增以作废旧产物；`body_retention_since` 只在「已读、未收藏且仍持有正文」时置值，是保留候选的计时起点。
- 时间编码**三套并存**且**不许跨列比较**：`datetime('now')`（作业行）、`%Y-%m-%dT%H:%M:%fZ`（同步时间戳与墓碑）、unix 秒（`body_retention_since` 等）。
- 遗留表分工：`deduped_urls` 只作惰性兼容载体，不参与现行去重判定；`sync_queue.status` 的六值以 `db/schema.sql` 的 CHECK 为唯一权威（`db/sync_queue.rs` 的 `STATUS_*` 是同一集合的常量镜像）。
- `local_sync_selected_fields` 是递归 CTE 视图，从 `selected_baseline` 沿父链向上取每个 key 的最新版本，深度以 `< 32` 截断；未被引用的基线由 `local_sync/storage.rs::cleanup_slice` 回收。
- CHECK 覆盖不均：`folders.origin` 有 CHECK，`feeds.origin` 与 `articles.source` 没有——这三列的同名值域不能按「都受约束」推断。
- 全文索引口径见[性能基线](performance.md)的查询与搜索预算段：FTS5 只索引 `content_id` 对应的 `body_text`（`rss_content_id` 的正文不入索引）；`content=''` + `contentless_delete=1` + `detail=none`；由 `trg_articles_trigram_ai`/`_ad`/`_au`（挂 `articles`）与 `trg_contents_trigram_au`（挂 `contents`，**不在** `trg_articles_` 前缀内）四支触发器维护，改 `contents.body_text` 时必须同步后者。

## 同步边界

RSS 服务同步（`sync/`）与纯本地 WebDAV 同步（`local_sync/`）互斥：存在活动 RSS 账号时不能启用 WebDAV，避免两套状态权威互相覆盖。两者都以“本机先提交、远端后确认”为原则。

### RSS 服务同步

- 协议内核按服务分成两套实现：`greader.rs`/`sync/greader_pull.rs`（Google Reader 兼容）与 `fever.rs`/`sync/fever_pull.rs`（Fever）；协议差异与真实服务端证据见 [同步兼容矩阵](sync-compat-matrix.md)。
- 三个通道：Content（订阅/条目/正文）、State（读藏状态与权威集合）、Push（本地意图发送与 ACK 读回）。同一 runtime 内每类最多一个运行操作，并只允许 Content → State → Push 方向嵌套。
- 账号代际（generation）固定在整轮起点；每个真实 HTTP 前与 ACK 落库前复核。断开或换号后迟到结果不能写回新账号。
- 本地读藏写入在事务内递增字段版本并登记本地意图；远端落地只接受字段版本未变、无 pending、来源生命周期仍有效的值。冲突方向由 `sync/conflict_policy.rs` 单点定义。
- 可推送身份要求精确 `remote_id` + 真实 Content 响应的 `remote_origin_feed_id` + 当前有效来源；缺证明的项留在 `bindable_retry`，不伪装成网络失败。
- 队列状态集合见 `db/sync_queue.rs` 的 `STATUS_*`；它们是同一生命周期，老化只转为过期，不删队项或本地读藏。
- `syncMode` 未设时按 **`direct`** 处理（`scheduler.rs::read_sync_mode_conn` 的 `app_settings_str(conn, "syncMode", "direct")`）；`hybrid` 的到期抓取集合排除 `origin='remote'` 的源，`direct` 抓全部。默认值与值域见[契约单点](contracts.md)的「设置名与值域」行；锁定 = `scheduler_e2e::sync_mode_default_is_direct_when_unset` 与 `sync_mode_hybrid_skips_miniflux_feeds_in_due_query`。

### 纯本地 WebDAV 同步

- 逻辑层（`logical.rs`）用字段寄存器与固定 Lamport/actor/seq 戳合并；`local_sync_winners` 是已落地字段与已接受候选的唯一 join。工作队列与候选由捕获触发器与显式 patch 共同维护。
- 捕获的扇出表（A–F）是唯一事实来源：普通文章字段只入自身条目与同 GUID 同源 URL 的显示别名；源身份/生命周期、分类成员、设置各有明确目标，普通元数据编辑不展开整源。
- picker 使用固定桶序 + 主键 seek + `(job,key,revision)` CAS 批删；每个 slice 的目标数与时间有界。
- 正文与状态分通道：正文有分页目录、内容唯一分块、`local_sync_body_hold` 与 receipt 证明；状态 ACK 与正文 ACK 各自确认，正文不上传的不影响状态收敛。
- 便携导出以 WAL 读快照为截止点（不再等待队列清空）；恢复在预览校验后用单事务替换本机数据，并重新生成 actor/主键高水位、清空旧凭据与运行队列。
- 整库状态应用要求候选折叠期间逻辑修订稳定：生产接收走 `begin_receive → stage_page → preflight → accept`，持续前台写入会得到可重试的 `localSyncPending`，停写后收敛；生产便携恢复另有独占锁与 `capture=0`。
- 远端物理删除当前关闭；未知离线设备的保护义务未证明前，不按年龄回收同步正文。
- 本机业务提交的戳是「固定 Lamport/actor/seq」三元组，不是墙钟；跨设备只比较已观察的**前沿**（frontier），单机内 `seq` 单调。封批时 `local_sync/storage.rs` 的 `seal_state`／`seal_bodies` 按字节复用已落盘对象，同内容不重写。publication 只是**本设备**的不可变清单编号，不充当全局用户顺序。同戳不同值一律明确拒绝，不做静默取舍；接受侧的代际复核在 `sync/runtime.rs::accept_generation`。
- 显示别名选择与复活/删除代际的判据同样在 `local_sync/model.rs`：`Projection::select` 先比 Stamp、再比原 wire key 的 UTF-8 字节序（大者胜），同 key 同戳不同值直接硬错误；`active_source` 要求源重订的 `reactivate.value` 逐字段等于已观察的 `deleted.stamp` 且戳更大。分类必须有显式 `created` 或 `deleted`（`validate_group_entity`），普通字段不能创建或复活分类。

## 前端结构与数据流

- `src/store.ts` 用 Zustand 的 `create` 组装 store，只做组合；按领域的 slice 在 `src/store/slices/`，每个 slice 是 `StateCreator<AppState, [], [], XxxSlice>` 且键集两两不相交；十个 slice 的装配顺序由 `src/store.ts` 固定，**顺序不参与取值**（跨 slice 读取走 `internals.ts`/`selectors.ts`）。
- `ReadingSession`（`src/store/readingSession.ts`）拥有一次查询的完整有序 ID、已加载进度与定位输入；前端经 `list_article_member_ids` 捕获成员，再按 ID 用 `get_article_updates` 回读属性和加载后续页。当前会话不以时间游标续筛，后台同步不插入新成员或重排列表；搜索可注入会话外的 Reader 文章而不推进列表窗口。
- 查询与分页契约集中在 `.agents/archive/legacy-workflow/notes/implemented/architecture/2026-10-05-查询与分页契约.md`；返回位置锚与像素偏移在 `src/lib/readingPosition.ts`，该存档自持容量与命中语义（`RETURN_ANCHOR_ARCHIVE_MAX`）。
- 全仓通用淘汰循环是 `src/lib/lru.ts` 的 `evictOldestEntries`；正文缓存与返回锚各自保留容量、命中刷新和状态语义，视图条目缓存的 `LRUMap` 仍在 `src/store/internals.ts`（`viewEntriesCache`）。
- 乐观读藏在 `src/store/internals.ts` 按条目×字段维护版本、写前沿与失败投影；真实回执、读取序号与计数快照收敛，详见“乐观写入”Note。
- 布局（文章/社交/画廊/播客/通知）共享同一时间流虚拟化；键盘焦点、模态焦点陷阱、返回位置和社交折叠各有单点实现。
- 图片经后端代理与前端预算层（`image_requests`/`useImageResource`）取用；ready/active 字节预算与 lease 是资源规格，不是原生内存硬界。

## 并发与写预留纪律

- **多语句业务事务**经 `db::write_transaction`（`BEGIN IMMEDIATE`）：先预留唯一写者，再读取决定本次变更的输入。**单语句写直接取 `db::writer_guard`，与 `write_transaction` 共用同一 `acquire` FIFO 准入**；纯读、WAL 快照与 TEMP 准备不排队。**红线原文见 `AGENTS.md` 全局红线 5，此处只描述实现落点。**
- `db/writer.rs` 在 SQLite 预留之前提供同库进程内 FIFO 准入，用 Windows 文件 ID 识别同一数据库；不同文件互不阻塞。等待者每 25ms 检查取消信号，已有写者的事务完成后再归还准入。
- 锁顺序固定为业务锁/connection mutex → writer；底层不反向获取业务锁。异步宿主把会等待的同步 DB scope 放入 `state::database_work` 的阻塞 worker，锁不跨 `await` 持有。
- 写回滚失败、`ROLLBACK TO`/`RELEASE` 失败或事务仍 active 时，该文件进入 failed-closed 并拒绝后续写入，直到进程重启；不把恢复失败提交成成功。
- 维护路径使用 `try_database_work` 的非阻塞准入，遇忙即跳过，不推进 retention 游标。
- 前台响应与大库 SLO 不由锁类型或单次 slice 时长推断；性能边界见 [performance.md](performance.md) 与 [roadmap](roadmap.md)。

## 宿主安全边界（CSP/capabilities/导航/冷启动）

四件套共同构成宿主安全边界，缺一项即不成立：CSP 指令集、`capabilities/default.json` 的主窗口权限集、单窗口 `visible: false` 配合 `openExternalWithFeedback` 仅放行 http/https 外链、冷启动首显序列。

- **CSP 指令集**在 `src-tauri/tauri.conf.json` 的 `app.security.csp`：`default-src`/`connect-src` 只放应用自身与 `ipc:`（`http://ipc.localhost`），`img-src`/`media-src` 放 `http:`/`https:`/`data:`/`blob:`，`frame-src` 只放 `http:`/`https:`，`style-src` 允许内联，`object-src`/`base-uri`/`form-action` 为 `'none'`。`frame-src` 与 `sanitize.rs::IFRAME_HOSTS` 是两个层次：前者按 scheme 放行 iframe 地址，后者按域名放行，改一侧必须同改另一侧。
- **主窗口权限集**在 `src-tauri/capabilities/default.json`：只挂 `main` 一个窗口，`permissions` 共 **11 项**——`core:default`（首项）+ 5 项窗口控制 `core:window:allow-minimize`／`core:window:allow-toggle-maximize`／`core:window:allow-close`／`core:window:allow-start-dragging`／`core:window:allow-is-maximized` + `opener:default` + 3 项自启动 `autostart:allow-enable`／`autostart:allow-disable`／`autostart:allow-is-enabled` + `notification:default`。新增能力必须同改这里，否则前端调用会被宿主拒绝。
- **单窗口与外链**：`tauri.conf.json` 只有一个 `main` 窗口且 `visible: false`，首次显示由启动序列负责；外链一律经 `src/lib/external.ts::openExternalWithFeedback`，只接受 http/https，主页面导航只放行应用 origin。
- **冷启动首显**：`src-tauri/src/window_startup.rs::restore_and_show` 是唯一的「恢复几何 → 显示」协调点，最终显示阶段三步顺序固定——保存态为最大化时先原生 `ShowWindow(SW_SHOWMAXIMIZED)`，再 `show()` 同步可见缓存，最后 `maximize()` 对齐标志（见 `final_show`／`wants_native_maximized_first`）；恢复失败回退居中后**仍然显示**，显示失败向上报错但不 panic（应用仍可经托盘唤起）。模块单测只锁协调顺序与回退，真实首见序列属原生驱动验收，不由单测冒充。

### 导航判据与开发态例外

- `src-tauri/src/navigation.rs::allows_navigation` 的判定对象是**主 frame**：只接受与应用 origin（Windows 上是 `http://tauri.localhost`，`use_https_scheme` 窗口为 https 变体）同 scheme/host/port 且不带凭据的 URL。Windows 的 `NavigationStarting` **只约束主 frame**，iframe 不受它约束、由 CSP 的 `frame-src` 放行——两处是不同层的边界，不许互相替代。
- dev 下**额外放行回环 dev origin** 是实现事实：`tauri::is_dev()` 为真且 `config.build.dev_url` 指向回环地址时，`local_dev_origin` 只认 `http`/`https` + `localhost`/`127.0.0.1`/`[::1]` + 无凭据，再按 `same_origin` 与目标比对放行。该分支只存在于 dev，发布构建不含这块放行。
- **红线原文见 `AGENTS.md` 全局红线 7，此处只描述实现落点。**
- 锁定方式：`navigation_e2e` 的两个用例 `production_plugin_callback_uses_runtime_config`（应用 origin 放行、dev URL 按 `is_dev` 判定、外部目标一律拒绝）与 `production_plugin_callback_respects_https_window_origin`（`use_https_scheme` 切换 origin）跑的是**运行时插件回调**，不是静态 CSP 文本；CSP 文本与 `capabilities/default.json` 本身**无自动检查（显式）**。
