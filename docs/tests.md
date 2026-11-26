# 测试入口与契约锁定映射

本页回答一个问题：**哪条测试锁着哪条契约**。契约名与 [契约单点表](contracts.md) 首列一致；契约表里没有对应行的，写「无独立契约（回归护栏）」并说明它实际锁的东西，不硬套契约名。

## 1. 读法与边界

- 本页是**入口清单**，不是「当前全部通过」的结论。测试名与文件只说明覆盖入口存在，运行结果以当时的命令输出为准（证据口径见 [维护与文档纪律](maintenance.md)）。
- 「锁定」= 改掉对应行为这条测试会红。契约行「锁定方式」列点名的测试，必须能在 `src-tauri/tests/` 或 `tools/` 里找到同名入口；两处冲突时以代码为准并同批修正。
- 契约表某行写「**无自动检查（显式）**」时，本页不会在它名下挂测试——挂上去就等于把无门禁写成有门禁。
- 测试分层的正文在 [开发与门禁](development.md) 的「测试分层」与「测试运行器的装载与别名契约」两节；本页只做映射，不重复装载链、别名表与环境变量族。
- 已知缺口与未验证范围（真实服务端、容量用例、原生 Windows 项）见 [当前缺口](roadmap.md) 的「未完成验证与条件风险」。

## 2. Rust 端到端（`src-tauri/tests/*_e2e.rs`）

下表覆盖 `src-tauri/tests/` 下全部 `*_e2e.rs`，逐文件一行。「自动执行」列指 CI rust job 的 `cargo test --no-fail-fast`（见 [开发与门禁](development.md) 的对应表）。

`#[ignore]` 分布：`*_e2e.rs` 共 **9 处 / 4 个文件** —— `local_sync_e2e.rs` 2 处、`fever_live_e2e.rs` 3 处、`fever_sync_live_e2e.rs` 1 处、`greader_live_e2e.rs` 3 处。其余文件**没有任何 `#[ignore]` 属性**，随 CI 自动执行。

| 文件 | 锁定的契约 | 自动执行 | 备注 |
| --- | --- | --- | --- |
| `account_lifecycle_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | 该行锁定方式点名的 `disconnect_purges_miniflux_data_but_keeps_local` 与两个 `cache_cleanup_*` 用例在本文件；同文件另有本地源推送与 quickadd 去重用例 |
| `ai_e2e.rs` | 「AI 流式终态与翻译返回值」＋「正文与 AI 产物身份」 | CI 自动 | mock OpenAI 兼容 SSE 服务端：流式摘要、落库缓存、缓存命中短路、翻译路径、错误传递 |
| `ai_stream_completion_e2e.rs` | 「AI 流式终态与翻译返回值」 | CI 自动 | 该行锁定方式直接点名本文件；自建一次性 TcpListener 逐段发真实 HTTP/SSE 字节，不访问外部服务 |
| `content_safety_e2e.rs` | 「渲染安全边界」 | CI 自动 | 直接调用生产 `sanitize`（不复制实现），同时锁写入口回填与读边界同一口径 |
| `contents_ownership_e2e.rs` | 「正文与 AI 产物身份」 | CI 自动 | 该行锁定方式点名的四个用例在本文件；其余用例覆盖共享正文的引用计数、FTS 同步与提交守卫 |
| `cover_backfill_e2e.rs` | 「图片/媒体预算」 | CI 自动 | 封面补全的候选窗口推进、负缓存上限、同 URL 分组、只填空与可终止；预算数值本身在契约行，本文件锁时序与生命周期 |
| `credential_safety_e2e.rs` | 「凭据存取与失败关闭」＋「IPC 命令表」 | CI 自动 | 契约行把 6 个用例名写全；`generic_ipc_rejects_sensitive_keys_dedicated_commands_keep_working` 兼锁 IPC 命令表的敏感键面 |
| `dedup_sync_e2e.rs` | 「条目身份与去重键」 | CI 自动 | 锁新语义：跨源同 URL 各自入库，`deduped_urls` 墓碑退化为有限兼容 |
| `dual_client_e2e.rs` | 「条目身份与去重键」 | CI 自动 | URL 规范化只是候选、不是实体身份；读意图与 pending 本地变更优先 |
| `endpoint_autodetect_e2e.rs` | 「端点自适应候选与失败语义」 | CI 自动 | 该行锁定方式点名的 `candidates_are_bounded_and_shaped_correctly` 与 `cache_hits_on_same_input_and_invalidates_on_change` 在本文件；覆盖「路径不存在」与「凭据错误」可区分 |
| `entry_identity_e2e.rs` | 「条目身份与去重键」 | CI 自动 | 该行锁定方式点名本文件；真实 GUID 与远端 ID 独立持久身份、跨源状态隔离 |
| `feed_edit_e2e.rs` | 无独立契约（回归护栏） | CI 自动 | 锁 db 层源编辑落库：全字段更新、空标题回退、分类改名 |
| `fever_compat_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | 该行锁定方式点名本文件；严格夹具按固定上游源码建模，`max_id`/`since` 游标、16 MiB 收体上限、ACK 读回都在此 |
| `fever_freshrss_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | `api_key` 只走 POST form body、query 不携带；`freshrss_new_layout_p_api_candidate_resolves_after_404` 兼锁端点自适应的 404-only 规则 |
| `fever_live_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | 部分 `#[ignore]`（3 个用例） | 3 个用例需真实 Miniflux 测试账号 + 网络，`cargo test -- --ignored` 手跑；本文件不跑在 CI |
| `fever_sync_live_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | 部分 `#[ignore]`（1 个用例） | 单个用例在临时空库上对真实后端做一次 full 同步；需真实 Miniflux 测试账号 + 网络 |
| `greader_body_cap_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | GR 读体 16 MiB 硬界的两形态（chunked 无 Content-Length、压缩膨胀）；裸 TCP mock，本机回环 |
| `greader_compat_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」＋「同步冲突方向」 | CI 自动 | 该行锁定方式点名本文件；两套严格夹具（Miniflux 形态与 FreshRSS 形态）分别建模认证差异 |
| `greader_live_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | 部分 `#[ignore]`（3 个用例） | 3 个用例需真实 Miniflux 测试账号 + 网络，本地 `cargo test -- --ignored` 手跑 |
| `http_budget_e2e.rs` | 「同步对象与响应预算」 | CI 自动 | 该行锁定方式点名的两个 `s4b_d7_*` 用例在本文件；单目录 0/256/257、XML 响应长度与 EOF 两形态；另含 AI 收体预算 |
| `ingestion_e2e.rs` | 无独立契约（回归护栏） | CI 自动 | 直连抓取全链路：fetch → parse → upsert → 查询；自托管本地 feed 服务，绑 127.0.0.1 上的临时端口 |
| `local_sync_e2e.rs` | 「本地同步协议与对象布局」＋「本地同步线格式与对象命名」 | 部分 `#[ignore]`（2 个用例） | 两个 ignored 用例需协调者授予的真实 WebDAV 时序窗口（保留的 WsgiDAV harness），本机与 CI 都不跑；非 ignored 用例随 CI 执行 |
| `navigation_e2e.rs` | 「宿主安全边界」 | CI 自动 | 该行锁定方式点名的两个用例在本文件；锁**运行时配置**判定，不是静态 CSP 文本 |
| `opt009_phaseb_e2e.rs` | 「订阅写回队列（outbox）」＋「订阅写回入队原子性」 | CI 自动 | loopback mock + 独立文件库，用真实 SQLite `RAISE(ABORT)` 注入绑定失败；断言对象是实际 HTTP 表单与持久队列状态 |
| `opt009_phaseb3_e2e.rs` | 「订阅写回队列（outbox）」 | CI 自动 | 走生产账号生命周期（保存/断开/重连），覆盖回执按当前账号限定；能力矩阵与回执没有独立契约行 |
| `outbox_identity_e2e.rs` | 无独立契约（回归护栏） | CI 自动 | 锁 `sync_queue` 操作 id 不复用（`AUTOINCREMENT`）与「旧计划确认不得误删新意图」；表形状本身归「数据库格式与结构」行 |
| `pull_cursor_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | 分块失败不推进 `last_sync_ts`；`item_ids` 分页上限 200/201 边界 |
| `pull_field_versions_e2e.rs` | 「同步冲突方向」 | CI 自动 | 字段版本屏障时序：响应在途期间执行生产写入，不靠 sleep 碰运气 |
| `pull_window_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | 增量游标在 id 列举开始前取；窗口过滤列是 `published_at`（严格大于） |
| `read_closure_e2e.rs` | 「条目身份与去重键」 | CI 自动 | 该行锁定方式点名本文件；源内等价组的四类原子状态写入与推送失败保留 |
| `refactor_acceptance_e2e.rs` | 「条目身份与去重键」 | CI 自动 | 该行锁定方式点名本文件；`source_local_group_queries_cover_twenty_and_fifty_thousand_mixed_rows` 是普通 `#[test]`，随 CI 全量执行 |
| `refresh_coordination_e2e.rs` | 无独立契约（回归护栏） | CI 自动 | 刷新编排：手动全刷 single-flight、同源在途去重、批内并发上限、generation CAS、用户标题保护；hybrid 源集合只由 `scheduler_e2e` 在「设置名与值域」行被点名 |
| `refresh_dedup_e2e.rs` | 「条目身份与去重键」 | CI 自动 | `smartDedup` 只改显示集合，不改入库身份；两源同 link 无论开关都各自入库 |
| `regression_e2e.rs` | 无独立契约（回归护栏） | CI 自动 | 锁源与分类布局、AI 开关跨重开持久化，以及新源 AI 开关默认关闭 |
| `remote_origin_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | 该行锁定方式点名的 `proof_is_invalidated_by_identity_and_source_changes_but_not_same_value_writes` 在本文件；裸远端 ID 不构成来源证据 |
| `row_fixture_e2e.rs` | 「行契约（Rust 序列化 ↔ TS 镜像）」 | CI 自动 | 该行锁定方式点名本文件；Rust 侧字段漂移在此处失败，TS 侧由 `ui-contracts` 域读同一 fixture 捕获 |
| `scheduler_e2e.rs` | 「设置名与值域」 | CI 自动 | 该行锁定方式点名的两个 `sync_mode_*` 用例在本文件；其余覆盖到期判定、退避与设置实时生效 |
| `session_cache_e2e.rs` | 「同步会话缓存与认证失败重试」 | CI 自动 | 该行锁定方式只点名 `sync/session.rs` 的模块单测，本文件是同一契约的端到端形态：命中零网络、认证失败只重试一次、代际失配即 miss |
| `source_lifecycle_revision_e2e.rs` | 「新订阅 AI 三态与恢复」＋「条目身份与去重键」 | CI 自动 | 该行锁定方式点名本文件（复活保留已存值）；另覆盖远端修订与弱身份重放 |
| `staged_refresh_e2e.rs` | 无独立契约（回归护栏） | CI 自动 | 三段式刷新：HTTP 在数据库锁外真正重叠、304 保留条件头、写入失败原子回滚 |
| `star_reconcile_truncation_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | starred 权威集合分页截断必须 fail-closed，不把截断集合当权威 |
| `state_lane_e2e.rs` | 无独立契约（回归护栏） | CI 自动 | state lane 与慢 content pull 互不阻塞、真实 ACK 后状态快照不回滚本地操作、代际切换拒绝旧账号快照；**不**锁「即时状态推送（防抖/合批/退避）」行的 800 ms 防抖与退避参数（该行锁定方式为无自动检查） |
| `sync_ack_verification_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | 该行锁定方式点名本文件：ACK 必须读回目标存在且目标态一致 |
| `sync_content_e2e.rs` | 「条目身份与去重键」＋「同步冲突方向」 | CI 自动 | 规范化 URL 匹配同一文章；`upsert` 状态覆盖尊重本地 pending 变更（防乒乓） |
| `sync_correctness_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | 审计反例转正：重认证与故障保留、身份与分页、状态往返、远端退订策略；只用合成凭据与本机回环 |
| `sync_diagnostics_e2e.rs` | 「同步诊断环形日志（词表/脱敏/文件名）」＋「IPC 错误码 ↔ 前端文案与重试分级」 | CI 自动 | 手动同步 401 的分类诊断与 IPC 错误形状；日志写系统临时目录下的独立目录并在用例内清理 |
| `sync_e2e.rs` | 「同步协议边界（认证/分页/响应上限/退避）」 | CI 自动 | mock 服务端 + 临时库；`remote_unsubscribe_*` 组锁远端退订的本地保留与队列保护，该语义的权威行是「订阅写回队列（outbox）」 |
| `sync_gap_repro_e2e.rs` | 「订阅写回队列（outbox）」 | CI 自动 | 文件头注约定「未修复场景保留 `#[ignore]`」——**实测本文件 0 个 `#[ignore]` 属性**，那两行是头注约定不是属性，全部场景已转正 |
| `sync_local_feeds_filter_e2e.rs` | 「订阅写回队列（outbox）」 | CI 自动 | 定向推送只推目标、全量路径仍执行全部预置意图；经 Tauri mock runtime 调生产 IPC 命令，断言不是复刻入队逻辑 |
| `sync_phases_e2e.rs` | 「同步冲突方向」 | CI 自动 | 两阶段独立可跑 + 远端已读经权威集合对账收敛；instant push 用例只锁「只推不拉/队列清空」，不锁「即时状态推送（防抖/合批/退避）」行的参数 |
| `sync_runtime_e2e.rs` | 无独立契约（回归护栏） | CI 自动 | 三 lane 可重叠、同 lane 串行、stop 取消、终止结果；**不**构成「IPC 事件面（名称/载荷/发射条件）」行的自动检查（该行显式声明发射时序与去重无自动检查） |
| `sync_session_e2e.rs` | 「待确认连接建议（`pending_connection_*`）」 | CI 自动 | 该行锁定方式只点名 `commands/sync.rs` 的模块单测；本文件用真实 HTTP 屏障做端到端形态：导入只落待确认建议、`pending_connection_serial` 防 ABA、代际切换失效在途响应 |
| `time_identity_e2e.rs` | 「条目身份与去重键」 | CI 自动 | 发布时间来源状态机（只取一次、只升不降、未来源日期夹取并标 `feed_clamped`）的正文出处是 [架构](architecture.md) 的列级语义段，不在契约表单列 |
| `unread_diff_e2e.rs` | 「同步冲突方向」 | CI 自动 | 未读差分单向落地；未读集合请求失败时整轮跳过（fail-closed），恢复后收敛 |
| `url_identity_e2e.rs` | 「条目身份与去重键」 | CI 自动 | 该行锁定方式点名本文件；墓碑失败关闭与 readd 清理两个命名空间。URL 非 UTF-8 边界归「URL 归一化的非 UTF-8 边界」行的 `url_norm` 单测 |
| `webdav_library_e2e.rs` | 「本地同步线格式与对象命名」＋「同步对象与响应预算」 | CI 自动 | 「本地同步线格式与对象命名」行锁定方式点名的 `lost_immutable_put_response_retries_exact_bytes_without_new_put` 在本文件；同文件另有 XML 256 KiB 的 length 与 EOF 两形态 |

**说明**：带「部分 `#[ignore]`」的四个文件里，ignored 之外的用例仍随 CI 执行；其中 `local_sync_e2e.rs` 的 ignored 用例需要外部 WsgiDAV harness 与协调者授予的时序窗口，其余三个 live 文件需要真实服务端凭据与网络——这四项**不**由 CI 承担。

## 3. Rust 支撑文件与模块单测

`src-tauri/tests/` 除 56 个 `*_e2e.rs` 外还有共享件，其中 4 个 `.rs` 支撑文件与 3 个数据件：

| 文件 | 角色 | 锁定的东西 |
| --- | --- | --- |
| `common/mod.rs` | 集成测试共享 helper | 无契约：`unique_db_path`（进程内计数器 + 时钟，规避 Windows 时钟粒度导致的临时库名碰撞）与 `LocalFeedServer`（自托管本地 feed） |
| `unique_db_path_test.rs` | 独立测试目标（非 `_e2e` 命名） | 无契约：`common::unique_db_path` 的唯一性不变量（Barrier 强制同刻采样） |
| `mock_greader.rs` | 共享 mock 服务端 | 无契约（测试基建）：Google Reader／Miniflux 形状；其 `ot` 窗口语义固定为 `published > ot`，对齐真实 Miniflux 的 `AfterPublishedDate` |
| `migration_test.rs` | 独立测试目标（非 `_e2e` 命名） | 「数据库格式与结构」的**拒绝策略**：旧库被拒绝且不改字节与数据 |
| `test-manifest.xml` | 数据件 | 无契约：Common-Controls 清单，由 `src-tauri/build.rs` 链入测试 exe |
| `fixtures/row_fixture.json` | 数据件 | 「行契约（Rust 序列化 ↔ TS 镜像）」的检入 fixture，Rust 侧与 `ui-contracts` 域共读 |
| `fixtures/local_feed.xml` | 数据件 | 无契约：本地 feed 抓取用例的固定载荷 |

`src-tauri/src/` 的 `#[cfg(test)]` 模块（按模块名，下列不表示穷尽）：`db/writer_tests`、`db/body_retention_tests`、`db/dedup_tests`、`db/commands_extraction_tests`、`db/sync_extraction_tests`、`local_sync/database_tests`、`local_sync/fast_network_tests`、`local_sync/alias_model_tests`、`local_sync/group_dependency_tests`、`local_sync/perf_boundary_tests`、`local_sync/review_segment1_tests`、`local_sync/segment2_tests`、`local_sync/session_tests`、`sync/state_lane_tests`。契约表「锁定方式」列点名到模块级的正是这一层（如 `writer_tests`、`database_tests`、`fast_network_tests`、`body_retention_tests`）。

这一层另有 **4 处** `#[ignore]`，**不属于**上面那 56 个 e2e 文件集，所以上表的「9 处 / 4 个文件」不含它们：

- `db/writer_tests.rs` 的 `writer_windows_symlink_alias_resolves_actual_file_identity`——需 Windows 符号链接权限，在保留的身份探针里跑。
- `local_sync/database_tests.rs` 的 `portable_fifty_thousand_four_kib_bodies_capacity`——显式 50k 正文容量测量。
- `local_sync/database_tests.rs` 的 `body_archive_ten_thousand_distinct_four_kib_capacity_and_foreground_latency`——显式 10k distinct-body 磁盘/延迟测量（50k 容量仍未验）。
- `local_sync/segment2_tests.rs` 的 `segment2_profile_129_phases_and_product_sqlite_plans`——需协调者授予的小盘写入/`EXPLAIN` profiling 窗口。

## 4. 前端三通道

三条通道都由 npm scripts 驱动，互不替代（命令与 CI job 的对应见 [开发与门禁](development.md)）：

- **A 前端状态回归**（`npm run test:frontend`）：先 `tsc -p tsconfig.test.json`，再经 `tools/test-loader.mjs` 跑 `tools/frontend-regression.mjs`，域模块在 `tools/frontend-tests/`。登记表是 `DOMAINS`（手工 import，`d0`–`d20`），**新域不登记即永不执行**：`d0` `smoke-baseline.mjs`、`d1` `bootstrap-and-query.mjs`、`d2` `timeline-and-playback.mjs`、`d3` `reader-and-ai.mjs`、`d4` `mutations-and-counts.mjs`、`d5` `settings-and-feeds.mjs`、`d6` `pagination-and-cache.mjs`、`d7` `scroll-position-restore.mjs`、`d8` `ui-contracts.mjs`、`d9` `subscription-sync.mjs`、`d10` `dedup-display.mjs`、`d11` `subscription-writeback.mjs`、`d12` `ai-cache-signature.mjs`、`d13` `gallery-window.mjs`、`d14` `error-center.mjs`、`d15` `scope-id.mjs`、`d16` `sync-indicator.mjs`、`d17` `backend-sync-runtime.mjs`、`d18` `audit-repairs.mjs`、`d19` `flag-projection.mjs`、`d20` `ai-status-lifetime.mjs`。
  - 契约表点名到本通道的三行：`d8` `ui-contracts`（「行契约（Rust 序列化 ↔ TS 镜像）」的键集合/逐键值/比较器自检）、`d5` `settings-and-feeds`（「设置名与值域」的前端 settings 域断言）、`d12` `ai-cache-signature`（「正文与 AI 产物身份」的签名域断言与「AI 产物显示五态与判定优先级」的 `stateOf` 逐态）。
  - `tools/frontend-tests/image-resources.mjs` 与 `manual-sync-status.mjs` 都 `export const id`，但**不在** `DOMAINS` 里：它们由 `d8` 的 `ui-contracts.mjs` 在内部 import 后调用其 `run`，所以会执行，只是不作为独立域被 `--domains` 选中。
- **B 组件真实挂载回归**（`npm run test:components`）：`tools/component-regression.mjs` 驱动 `node:test`，`tools/component-tests/` 同目录下每个 `*.test.mjs` 都在手工 import 表里显式登记，**新增文件不登记即永不执行**。分 `business` 与 `selfcheck` 两个子进程，任一失败整体非 0；`selfcheck`（`runner-selfcheck.test.mjs`）用黑盒探针验证 runner 自身的看门狗、清理与错误账本。共享件是 `harness.mjs`、`fixtures.mjs`（第二份行镜像：`mkRow`/`defaultRows`/`FEEDS`/`COUNTS`）、`reader-prose-checks.mjs`、`tauri-compat-loader.mjs`。契约表点名到本通道的如 `ai-config-race.test.mjs`（「AI 配置写前沿与应用屏障」）、`ime-escape.test.mjs`＋`modal-focus.test.mjs`（「浮层与键盘判序（Escape/IME/关闭询问）」）、`image-resources.test.mjs`（「图片/媒体预算」）。
- **C 布局/交互真实浏览器回归**（`npm run test:ui-layout`）：`tools/ui-layout-regression.mjs`，真实 Edge headless + CDP。核心是两张用例表的笛卡尔展开——`LAYOUT_CASES` = `VIEWPORTS` × `MOTION_MODES`，`KEYBOARD_CASES` = `KEYBOARD_VIEWPORTS` × `MOTION_MODES`；`MOTION_MODES` 显式覆盖 `no-preference` 与 `reduce`，避免本机 OS 动效设置决定实际门禁分支。`UI_LAYOUT_VIEWPORTS` 与 `UI_LAYOUT_CHECK_GROUP` 可裁剪子集，其余环境变量族见 [开发与门禁](development.md) 的本地环境节。

## 5. 组件回归表

`tools/component-tests/modal-focus.test.mjs`（真实挂载生产组件，非 jsdom 伪造焦点）锁五条：

1. 打开后焦点移入面板内首个可聚焦元素；
2. `Tab` 在末元素回绕到首元素；
3. `Shift+Tab` 在首元素回绕到末元素；
4. 关闭后焦点还原到打开前的触发元素；
5. 面板语义 = `role="dialog"` + `aria-modal` + `aria-label`（标题）。

同文件另有两条同契约抽查：`ConfirmDialog`（portal 挂 body，role/语义 + 打开移入 + 边界回绕）与 `ModalOverlay` 空面板（`Tab` 留在容器，portal 控件把 `Tab` 交还控件自身）。灯箱的焦点接回**不在**本文件，落在灯箱相关组件用例（`gallery-virtual.test.mjs`、`restore-gallery.test.mjs`、`entry-actions.test.mjs` 等挂载 `Lightbox` 的文件）——不要把它算成 `modal-focus.test.mjs` 的断言。

`tools/component-tests/ime-escape.test.mjs` 锁「浮层与键盘判序（Escape/IME/关闭询问）」中的 IME 半：两种合成形态都携带 `key='Escape'` 且**不得**关闭浮层——A `isComposing=true`（Safari 等原样上送 `key` 的形态）、B `keyCode=229`（Chromium/WebView2 统一上报 229 的形态）；负控制是不带 IME 标记的 `Escape` 仍按判序关闭浮层、不动阅读器。

## 6. 手工入口与孤儿用例

这些入口**不在**任何 npm scripts 或 CI job 内，只能手跑；它们不是「自动覆盖」，本页把它们单列以免被误当成门禁：

- `tools/mock_ai_server.py`：本地 AI 桩，默认端口 8123，提供 `/v1/models` 与 `/v1/chat/completions`（SSE）。没有真实 Key 时手跑。
- `tools/frontend-tests/reading-session.test.mjs`：`node:test` 文件但**没有任何 runner 登记**，只能手跑。注意 `tools/component-tests/reading-session.test.mjs` 是同名的**另一份**、已由 `tools/component-regression.mjs` 登记——两者不是同一文件。
- `node --test tools/release/release.test.mjs`：发布脚本自身回归。它在 CI 的 Lint/build job 里执行，但**不是** npm scripts 门禁，本地在改 `tools/release/` 时按需跑。
- `tools/ai-lifecycle-regression.mjs`、`tools/ai-policy-regression.mjs`、`tools/gallery-media-regression.mjs`：单文件人工回归入口，未接入 npm scripts 与 CI。
- `src-tauri/tests/local_sync_e2e.rs` 的两个 ignored 用例：需要保留的 WsgiDAV harness 与协调者授予的时序窗口。

## 7. 维护规则

- **新增 / 删除 / 改名任何测试或测试组**，同批改三处：本表、[契约单点表](contracts.md) 对应行的「锁定方式」列、[开发与门禁](development.md) 的测试分层若涉及通道或装载链。
- 契约行的「锁定方式」必须给测试名或显式「无自动检查（显式）」，不许只写「见 `docs/tests.md`」——本表是入口索引，不替代契约行给出锁定声明。
- 新增前端域必须同时登记进 `DOMAINS`；新增组件用例必须同时登记进 `component-regression.mjs` 的 import 表，否则永不执行、本表也不该出现它。
- 本页**不写行号**（`npm run docs:check` 硬拦），也不引归档笔记。表内路径一律「目录 + 文件名」。
- 本页出现的两个计数只在改动测试时重算，不按轮次回填：`*_e2e.rs` 文件数与 `#[ignore]` 处数分别用 `(Get-ChildItem src-tauri\tests -Filter *_e2e.rs).Count` 与 `Select-String -Path src-tauri\tests\*_e2e.rs -Pattern '^\s*#\[ignore'` 复核（后者必须锚行首，否则会连文件头注一起命中）。
- 新增 `#[ignore]` 必须写原因，并在本页「自动执行」列标出；不得为变绿加 `#[ignore]`（红线见根 `AGENTS.md`）。