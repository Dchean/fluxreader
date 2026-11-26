# 当前缺口与已知限制

本页只保留仍成立的开放缺口、接受的边界与未验收范围。已关闭项与被取代的旧取舍从本页删除，历史理由见对应决定记录；当前版本为 v0.19.0（`main` 已发布），以下差距不能由历史 CI 或单域证据合并抵消。

<a id="sync-correctness"></a>
## 同步正确性与源内身份

- **真实宿主事件连续性未验**：零新增真实变化已有回执与生产消费路径，但“真实宿主事件 → ReadingSession 消费 → 窗口保位”的完整链只在受控环境验证；DB marker 不能替代窗口保位。
- **当前组合的真实协议部署**：固定 FreshRSS 1.30.4 / Miniflux 2.3.5 各 7 项与 binding/dual/slow 共 12 场景只对应 5dc3 基线；localSync 组合改变共同事务/schema，不能借用旧基线结论。真实 WebDAV 多端持续收敛（两设备互改、断网重连、旧快照不复活删除）仍未验收。
- **远端物理删除关闭**：已知覆盖与替换对象精确 ACK 不能证明未知/离线读取者已无保护义务，因此不按年龄回收同步正文；远端对象增长、配额与列举成本仍未解决。
- **WebDAV 响应与 actor 上限**：目录对象数、PROPFIND XML 响应的字节上限与其他解析结构预算、actor 目录发现与已知 actor 身份数量，其数值与口径见契约单点「同步对象与响应预算」。命中限制时提示区分目录数量、字节读取、解析预算和身份格式；本机资料保留，可继续本机使用。重试或重连不改变远端容量；可行时另存便携备份不保证能绕过远端限制。
- **源内身份与早到绑定**：不同源独立、同源同内容分组、弱空观察不转移旧读藏已有实现与限定证据；真实慢内容与 native 链、当前组合的重新验证仍未完成。
- **目录名称、退订收藏与配置删除**：名称约束不改变跨设备稳定身份；删除/配置应用必须沿同一保留规则，不能按名称全表合并。真实界面列出/阅读/计数与新设备恢复组合仍待验。

<a id="reader-and-state"></a>
## 阅读正文与本地状态

- **真实 WebView2 连续阅读未验**：ReadingSession、五分区会话成员、日期失效与位置模块有纯逻辑/真实挂载/Edge headless 证据，但新组合及真实 WebView2 宿主事件、连续阅读链未验。
- **退订收藏的界面闭环**：后端保留收藏与稳定身份已有证据；真实界面阅读、计数、新设备恢复与配置删除组合仍待闭合，保留收藏不能只是当前库单次查询可见。
- **正文保留控件**：默认永久或 1–3650 天、原子设置保存、草稿校验与失败回滚已有专项；真实 Edge 的 Tab/Shift+Tab、方向键/Enter、错误长值与 980 窄窗，以及完整组合/native 仍待验。
- **正文保护范围**：只覆盖可恢复的文字/HTML 与媒体引用，不保证第三方图片/音频链接永久有效；缓存淘汰与持久数据删除是两个生命周期，不能互相替代。

<a id="ai-and-content"></a>
## AI 与正文结构

- **自动触发链的真实性**：布局/组/源三层策略与 700ms 中心停顿撤销有受控前端证据；真实中心停顿的自动触发、原生宿主与收费服务未验证，不能把一般布局通过当作 AI 专项通过。
- **付费模型与任意 HTML/provider 兼容**仍需与测试边界分开报告；流式未消毒文本只在本机内存过渡，安全回读后解除草稿。
- **AI 产物与本机配置**：AI 服务配置、密钥、产物与片段不进入同步/便携；普通设置中的 AI 行为开关会同步。此边界不因自动触发策略变化而扩大。

<a id="import-and-backup"></a>
## WebDAV、换机与新数据基线

- **规模验证标准为 10k distinct 4KiB 全流程**（4KiB 正文、全部相位、全部断言、2 秒门槛不变、仍 ignored）；**50k distinct-body 为本版开放边界，未验证**，历史证据 `r9-i1-50k-03/04` 保留。50k state-only 主测通过，但整库 apply 的 retention 排水在 60 分钟硬上限内未完成。规模基线与实测见 [性能基线](performance.md) 的当前本地同步基线段。
- **已知规模瓶颈**：整库 state 应用到新库会为每条被应用的 read/star 字段生成 `retention/` 工作键，只影响一次性整库应用，不影响导出、前台延迟或正确性。修复需 schema 索引/迁移与旧库兼容验证，本轮不做；工作键规模与排空耗时见 [性能基线](performance.md) 的当前本地同步基线段。
- **换机恢复的原生链**：便携 v4 预览/确认/事务恢复有实现与专项证据；真实原生文件选择器、跨机器、断电恢复与安装版 WebView2 未验，不能由应用内测试推定。
- **新库/新格式**：独立 `fluxreader-v2.db` 空间保留旧库、误放旧格式只读拒绝、旧云快照失败不当空库；真实宿主提示与新设备恢复仍待验。

<a id="interface-and-media"></a>
## 界面与媒体

- **原生宿主**：五布局/社交流式正文/画廊/J-K/Tab-Space/模态焦点在真实 headless Edge 有门禁；真实 WebView2 的打印/滚动 p95、解码、原生窗口与系统读屏未验。
- **图片代理**：代理/队列/lease/字节预算与失败占位有受控 IPC 证据；真实 Tauri raw/fallback、生产 CSP、解码释放、可见锚与预算压力未验，不能把普通 HTTP 图片布局外推为 native 性能或 OOM 结论。
- **motion**：reduced-motion 的 transition 0s 修复与两种媒体偏好门禁已落地；历史 159px/295px 漂移与 CI 失败保留，不改写为“从未发生”。
- **设置浮层快捷键让路**：Ctrl+S/Alt+J 穿透修复有独审证据；真实宿主控件消费顺序仍需持续回归。
- **列表宽度已收敛为 280–420 单一口径**（原「校验接受 280–560、UI 夹到 420」的分裂已修）：`LIST_WIDTH_RANGE` 成为写入校验、拖拽夹取与 CSS clamp 的共同来源，同步/便携带入的越界旧值在读边界归一。实测依据：三栏为 `260 + list + 1fr`，980 视口下 list=420 时阅读列 300（约 16 个 CJK 字/行），list=560 时仅 160（约 7 字/行，不可读）；1280 视口下 420 对应阅读列 600（约 34 字/行，落在 30–40 的舒适区）。参考主流三栏客户端的列表列多在 300–420（邮件/阅读/协作类），560 属两栏正文宽度而非列表列。
- **Edge headless 门禁与 TEMP**：`npm run test:ui-layout` 在 `%TEMP%`/`%TMP%` 指向仓库外的环境、基线 `30cfd65` 上运行验证通过（exit 0、`ok:true`、`attempt=1`、`retried=false`；4 视口 2 尺寸 × 2 动效 + 6 键盘视口全跑，画廊/社交域断言与 `consoleErrors`/`exceptions`/`unexpectedNetworkFailures` 均空；`firstMount` 48.8 s / 120 s 预算）。上一轮的「红」已由独立只读证伪逐链复核为环境红：`%TEMP%` 指进仓库时 Edge profile 落在 Vite watch 树内，FSWatcher 撞到被锁的 `Default\Network\Cookies(-journal)` 触发 `EBUSY`，Vite exit 1。**工具侧防假红已加固，并有用例级证据**（基线 `5f50cea`，日志在 `tmp/r1-gate-2026-11-19/`）：系统临时目录落在仓库内时启动前拒绝并给可执行提示（`02-after-temp-inside.log`，约 0.6 s、exit 1，且不先删除上一次的证据）；`startVite` 监听子进程 `exit`/`error`，启动期退出即快速失败并带输出尾部（`08-vite-startup-exit-fastfail.log`，约 2 s、exit 1），其中 `error`（spawn 失败）分支为静态推导，未做注入实测；`evidence.vite` 用 `exitKind` 区分「自行退出」与「被 runner 终止」并记录 `exitedAfterMs`/`killedAfterMs`；证据清理只删本 runner 产物，未知目录与文件保留并点名。故障注入（`05-fault-injection.log`）与 CI 变体 `UI_LAYOUT_TRACE=viewport`（`06-ci-trace-variant.log`）已在本机复跑，均 exit 0。剩余风险已收窄（2026-11-24 补齐：`vite.config.ts` 的 watcher 现忽略 `tmp/`，就绪后 Vite 崩溃不再受该目录锁文件影响；原 `07` 观察证据保留为历史）。仍在的风险：启动即崩仍按原语义重试一次；CI 已在 `bd92a73` 的 `windows-latest` 跑通（ui-layout / rust / frontend 三 job 全绿，run 44525587721），但只有一次绿跑、不足以证明不 flaky（首挂载已用掉 40.7% 预算）；TEMP 守卫只覆盖启动前成因，比较的是解析后的系统临时目录（Windows 上 `os.tmpdir()` 只读 `TEMP` 再 `TMP`，实测不读 `TMPDIR`；大小写已折叠、junction/短名已用 realpath 展开，有 `09-guard-probes.log` 证据；目录不存在等异常形态未验证）。证据 `tmp/ui-layout-2026-11-19b/`（`30cfd65` 绿跑与对照）与本轮 `tmp/r1-gate-2026-11-19/`。性质：本机运行验证；本节不代表门禁不会假红。

<a id="verification-boundaries"></a>
## 未完成验证与条件风险

- **原生 Windows**：历史隔离实机 17 项中 15 通过、1 部分（通知横幅/点击）、1 未执行（物理拔插/真实注销登录自启）。MSI/NSIS 安装器、动态 DPI/物理拔屏、用户冷启跳位仍未完成；SMTC AUMID 当时为未打包 `app.exe`，不等于安装版结果。
- **本地门禁环境**：非提权会话里由 Rust 构建的进程可能无法创建真实文件符号链接（`CreateSymbolicLinkW` errno 1314），retention 测试用目录 junction 作等价 reparse-point 夹具；真实 symlink 路径的唯一测试 `writer_windows_symlink_alias_resolves_actual_file_identity` 带 `#[ignore]`，CI 的 `cargo test --no-fail-fast` 不运行 ignored 用例——本地与 CI 均未覆盖，只在具体任务约定读写边界后单独执行。
- **性能与资源**：10k 容量与 50k 状态 exact 自然 exit 0；50k distinct-body 未验证。长会话、真实规模滚动 p95、图片 native 预算与完整前台 SLO 未验收；真实持久存储 I/O 损坏/WAL 故障注入仍无安全手段。
- **待观察崩溃**：旧浏览器 NotifCard 曾见 React #185，后续反例阴性；ErrorBoundary 已捕获 `error + componentStack`，复发时保留现场与复现输入，不按旧观察声称当前必崩。
- **WebDAV 旧协议实机用例随清退退役**：`webdav_transport_e2e.rs` 的 ignored WsgiDAV 用例随 probe/LOCK/MOVE 生产路径一并删除，未按新协议补等价实机断言。该用例原本断言的是 LOCK 过期分支、MOVE 收敛与远端对象 GC，因此「真实 WsgiDAV 下的锁过期、MOVE 收敛与远端回收」整体未验；替代覆盖是 `local_sync/session_tests.rs`（会话检查归类，受控夹具）与 `tests/webdav_library_e2e.rs`（丢响应重试、异字节冲突、XML 预算，本地 mock），`tests/local_sync_e2e.rs` 仍是保留的 WsgiDAV 实机入口。需要在真实服务端结论时按任务约定单独运行。
- **审计与发布**：本版已发布不等于所有主题均通过独立审计；验证时点见各篇正文；理由链若只存在于 archive，按「文档待办」的 ROI 条待裁决。

<a id="accepted-tradeoffs"></a>
## 继续保留的边界

- 单 FreshRSS/Miniflux、GR/Fever 与本机提前抓取是已确认范围；不新增多账号、其他 RSS 服务或跨源状态传播。
- GR/Fever 冲突接受服务端接收顺序；WebDAV 按同设备顺序、已观察因果与固定并发规则收敛，不承诺离线真实点击/上传先后。
- 凭据继续 Windows DPAPI 失败关闭，不经普通设置/同步 payload 泄露；HTML 净化、外链边界、事务与一致备份不移除。
- 未确认意图、写后验证、账号代际与字段版本继续保护；跨账号不迁移未确认意图，断开后迟到网络结果不写回新账号。
- “RSS 原文”仅在确实持有独立 RSS 字节时提供，不承诺同时持久保存 RSS 与提取全文两份。
- 源自定义标题仍无“恢复跟随源站标题”入口；已发出的退订无法撤回等历史上限不由新契约自动修复。
- 无代码签名，Windows 未知发布者提示仍适用；action SHA pin 没有自动保活机制。
- 历史提交哈希与 tag 不重写；旧版本说明的 2026-11-02 规范化例外继续有效，见 [release.md](release.md)。
- favicon 探测只打 http/https 公网目标：私网/保留段（含 loopback）在守卫处拒绝，自托管于 localhost/内网的源因此不显示图标，失败并入 `FAVICON_TRIED` 负缓存静默（`ingestion/favicon.rs` 的 `discover_favicon`/`target_allowed`/`ip_disallowed`）。解析判定与建连是两次独立解析，理论上可被 DNS 重绑穿透——完整封堵需按 IP 连接并处理 Host/SNI，对 favicon 探测不成比例，接受该残余。
- 跨源 favicon 由 WebView 直连渲染（探活 http(s)/2xx/非 HTML、no-referrer），不引入域名白名单：渲染引用外部资源与用户浏览器同级且已有探活门；白名单会静默吞掉合法 CDN 跨源图标、改变既有预期；无清单可维护，负向代价大于残余收益。若引入属产品决策，落点在 WebView 探活门并需用户例外途径。
- **`local_sync_gc` 队列没有按行消费方（代码边界，不是文档缺口，故登记在本节而非「文档待办」）**：`src-tauri/src` 共 **16 处 / 6 文件**——`local_sync/storage.rs` 8 处（4 处 `INSERT OR IGNORE INTO local_sync_gc` 属入队，另 4 处 `local_sync_gc_state`：1 行 `execute_batch` 内含 `CREATE TEMP TABLE` 与 `DELETE`、1 处 `INSERT … ON CONFLICT`、2 处 `SELECT`；`pub fn enqueue_gc(` 的定义行不含该串，函数体内两条 INSERT 已计入那 4 处）、`local_sync/runtime.rs` 2 处（均在 `#[cfg(test)]` 模块 `segment2_production_gc_round_uses_zero_network_budget` 内）、`local_sync/database_tests.rs` 2、`local_sync/segment2_tests.rs` 2、`local_sync/backup.rs` 1（`clear_for_restore` 清表清单的 `DELETE FROM local_sync_gc`）、`db/schema.sql` 1（`CREATE TABLE local_sync_gc`，不在 `local_sync/` 下）。生产侧只有**入队**与**整表清空**：GC 回合 `collect_garbage` → `maintain_local_gc` → `cleanup_slice`/`evict_cache` **刻意不抽干**该队列（源码注释「Keep the durable remote queue and all body obligations. This is loss prevention, not a space bound.」）。它究竟是「尚未实现的运维入口」还是「随恢复/回收清理的死队列」未定，本轮只登记不改代码。
- **全局红线 5 的措辞与实现的差异（待用户裁决）**：`AGENTS.md` 全局红线 5 写「写事务只走 `db::write_transaction`」；实现上**单语句写直接取 `db::writer_guard`**（全仓 135 处 / 31 文件，其中 **130 处生产调用**，与 `write_transaction` 共用同一 `acquire` FIFO 准入）。登记理由：这是口径差异，既不是文档笔误，也不写成「代码待修」——130 处生产调用共用同一准入，本轮不改代码，**红线原文一字未动**。两个选项，待用户择一：① 允许补例外 → 红线 5 改成「多语句业务事务只走 `write_transaction`；单语句写只取 `writer_guard`」；② 不允许 → 红线原文不动，差异留本条。文档侧两处副本（`docs/architecture.md`「并发与写预留纪律」第 1 条与 `.agents/decisions.md` C 组第 6 条）已按实现落点改写，并各标注「红线原文见 `AGENTS.md` 全局红线 5，此处只描述实现落点」。
- **全局红线 7 的措辞与实现的差异（待用户裁决）**：`AGENTS.md` 全局红线 7 写「主页面只放行应用 origin」；`src-tauri/src/navigation.rs::allows_navigation` 在 `tauri::is_dev()` 为真且 dev origin 是回环地址时**另放行**（纯 dev 构建，发布构建不含这块放行，非产品态）。登记理由同上：口径差异，不是文档笔误，本轮不改代码，**红线原文一字未动**。两个选项，待用户择一（与红线 5 合并成一问）：① 允许补例外 → 红线 7 补「（开发态另放行回环 dev origin）」；② 不允许 → 原文不动，差异留本条。文档侧两处副本（`.agents/decisions.md` B 组第 6 条与 `docs/architecture.md`「导航判据与开发态例外」小节）均已按实现落点写明并标注「红线原文见 `AGENTS.md` 全局红线 7」。

<a id="doc-todo"></a>
## 文档待办

已知的文档缺口（缺失、失实、过期），或已发现但本轮不更新的差异。**下次触碰对应模块时必须处理**，没有过期作废。

| 文档 | 位置 | 差异 | 登记日期 | 下次触碰的模块 |
| --- | --- | --- | --- | --- |
| roadmap.md | 维护边界末句 | 「GC17」「旧 bool/dedup 清理」代号已指向不入库的 `tmp/refactor-2026-11-09/`（部分关闭）；**待固化 GC17/旧 bool-dedup 清理含义后再清该目录** | 2026-11-15 | 维护边界改动或 tmp 清档任务 |
| `docs/audits.md` | 覆盖矩阵 | 2026-11-19 文档批已把 docs 11 篇补到「逐篇（本轮文档批）」；剩余真实缺口：仓库根 `README.md` 停在 2026-11-15（其产品面向内容本轮只改为链接入口，未逐条复核） | 2026-11-19 | 下一轮审计登记时 |
| `docs/contracts.md` | 同步投影的设置写边界 | 非法值被拒绝后，对端若持续发送同一非法值，本地会持续拒绝（每次 warn + 诊断），两边保持不一致直到对端修正；`listWidth` 上限改 420 后，旧备份/旧对端里的 500 同样被拒。这是「不得静默夹到合法范围」的代价，不是待修缺陷 | 2026-11-23 | 设置同步改动或对端校验变化时 |
| `docs/contracts.md` | URL 归一化的非 UTF-8 边界 | 含非 UTF-8 百分号字节的链接不再享受 query 参数剥离：同一文章的不同 utm 变体会显示为不同条目（宁可重复，不可误合并） | 2026-11-23 | 去重键改动或老站点兼容问题时 |
| `src-tauri/src/db/backup.rs` | `automatic_backup_retention_preserves_symlinks` 的文档注释 | 注释称 CI（windows-latest）仍覆盖真实文件 symlink 路径；该测试本身**没有** `#[ignore]`（带 `#[ignore]` 的是 `db/writer_tests.rs::writer_windows_symlink_alias_resolves_actual_file_identity`），夹具在 Windows 走 `create_fixture_reparse_point`（`cmd /C mklink /J` 目录 junction，注释写「no environment here creates a real file symlink」），只有 unix 才 `std::os::unix::fs::symlink`；真实文件 symlink 路径仍无覆盖，目录 junction 只是等价 reparse-point 夹具（与 `docs/audits.md` 2026-11-21 X10 行一致） | 2026-11-19 | 备份保留测试或该注释被触碰时 |
| `docs/sync-compat-matrix.md` 与 `docs/roadmap.md` | matrix「真实服务端的限定实测」段 vs 本页「当前组合的真实协议部署」条目 | 真实部署基线标识不一致：matrix 记客户端基线 `dev@1bb698c`，本页记「只对应 5dc3 基线」；需统一标识或各自注明指代（哪个是实测产物、哪个是范围声明） | 2026-11-19 | 下次触碰真实部署证据或这两篇时 |
| 源码注释（`src`、`src-tauri/src`） | `// Note:` 引路注释指向 `.agents/notes/…` | **整体失效**：`.agents/notes/` 不存在，现址是 `.agents/archive/legacy-workflow/notes/`。实测 `// Note:` 直线引路 **104 行 / 59 文件**、全部提及 **188 行 / 85 文件**（`src` 82/44、`src-tauri/src` 106/41）；复算 `Select-String -Path (Get-ChildItem src,src-tauri\src -Recurse -File).FullName -Pattern '//\s*Note:.*\.agents/notes'`（行数取 `.Count`、文件数取 `Path` 去重、全集扫描不加 `-Include`；把 pattern 换成 `'\.agents/notes'` 得 188 行 / 85 文件）。影响：凡「只被注释记录」的契约，其理由链不可达。**处置方向留下一轮代码批**：优先把注释改指 `docs/` 的契约行（104 行属代码改动），或另拍板建 `.agents/` 转发件；本轮只登记，不改源码注释 | 2026-11-26 | 下一轮代码批（改源码注释）或 `.agents/` 结构变动时 |
| `docs/frontend.md` | 类名账目 / 扫描口径 | 「已定义 CSS 类 354 个、零引用类：无」**不可复现**：扫描脚本只在被忽略的 `tmp/s0-2026-11-15/scan-classes.mjs`，仓库无版本化实现，`npm run docs:check` 也不查数字真伪。本轮未重扫，只静态核到 `base.css` 内无 `[data-*]` 选择器、动态拼接只有 `sync-status-row--${tone}` 与 `sync-dot--${tone}` 两处。下次改类名体系时二选一：把脚本入库，或把该数字降级为「历史口径（不可复现）」 | 2026-11-26 | 改类名体系或重启类计数扫描时 |
| `docs/maintenance.md` | 第 9 节「不做」列 | 「`最终审计报告` §7 的『判定勿动』项」依据位于**不入库的一次性材料**（仓库内查不到判定原文）。下次触碰清理批次时把该判据固化成可自证的一句，或删掉该例外 | 2026-11-26 | 清理批次改第 9 节时 |
| `docs/tests.md` | 各表「锁定的契约」列 | 逐条覆盖尚未完成：`tools/component-tests/` 的断言目前只做到**组级**映射（本轮精读 `modal-focus`/`ime-escape`/`local-library`/`harness`）；`docs/audits.md` 历史行点名的测试名也尚未与 `src-tauri/tests/` 的 `*_e2e.rs` 逐一核对。本行刻意不写计数，逐条核对时再点文件名 | 2026-11-26 | 触碰组件测试或审计登记时 |
| `docs/audits.md` | 2026-11-19「阶段B Rust 未覆盖域静态审计」行 | 该行自称「未修的次要与契约漂移登记在 roadmap 文档待办」，此前本表没有对应行，本行补登记：该行原文是「契约漂移 5 处」，拆开是「3 条实况 + 基线缺行 2 条」——① 写事务（全局红线 5 措辞 vs 单语句 `writer_guard`）见本页「继续保留的边界」的待裁决条；② 设置值域已由本表「同步投影的设置写边界」行覆盖；③ 条目身份已由 `docs/contracts.md` 的「条目身份与去重键」行覆盖；另 2 条是基线缺行（`outbox` 与 `body_retention`），已由提交 `44e2a82` 补成现行行 = 已闭合，下轮不要重复登记 | 2026-11-26 | 下次登记审计行或复核该行结论时 |
| `AGENTS.md` / `docs/README.md` | 「三层渐进披露」/「决定记录」 | 归档篇目里是否还有**仍约束当前代码**的契约需要迁进 `docs/`——**ROI 待裁决**。不迁：改那几篇涉及的代码时仍要破例读归档篇目；迁：需要一次性判据加迁移工作量。裁决前 `docs/README.md` 已把归档定性为「历史归档、不是当前事实、日常不读」 | 2026-11-26 | 改归档篇目涉及的代码或决定迁移时 |

<a id="maintenance"></a>
## 维护边界

依赖升级不因清提示而顺带进行：Windows 目标 Cargo 依赖仍有少量 unmaintained 提示，当次未匹配适用非信息类漏洞告警；这些是当时证据，不是当前无漏洞保证。GC17、远端 body DELETE 与旧 bool/dedup 清理不在本版候选（“GC17” 等代号仅在本机审计材料 `tmp/refactor-2026-11-09/` 有出处，未随库留存；下次触碰维护边界时先固化含义再清理该目录）；需要时按新任务与独立验证重新授权。
