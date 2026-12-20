# 开发与门禁

本页记录本地如何运行、每项检查由谁承担、证据如何保留，以及隔离环境里已经踩过的坑。分支流向与提交格式见 [AGENTS.md](../AGENTS.md)，发布步骤见 [release.md](release.md)。

## 本地环境

- Windows x64；Node 版本由 `.node-version` 固定（当前 24），CI 用 `actions/setup-node@v4` 的 `node-version-file` 读取同一文件。不要用与 `.node-version` 不同的 Node 大版本直接判定门禁结果。
- TypeScript `6.0.3` 由 lockfile 固定，`tsconfig.json`、`tsconfig.app.json`、`tsconfig.node.json` 与 `tsconfig.test.json` 显式设 `strict: true`；该选项固定现行严格默认值，不额外打开其它检查选项。
- 安装依赖与脚本：`npm ci`（或 `npm install`）后使用 `package.json` 中的 `check:quick`、`docs:check`、`lint`、`build`、`test:frontend`、`test:components`、`test:ui-layout`、`check:contrast` 与 `check:design:baseline`。`test:ui-layout` 需要已装好的依赖：`node_modules` 为空时报「缺少 Vite 入口」，先跑 `npm ci`。
- Edge/Chrome headless 由 `npm run test:ui-layout` 自动查找（`tools/ui-layout-regression.mjs` 的 `findBrowser` 内置常见安装位置，可用 `EDGE_PATH` 或 `CHROME_PATH` 覆盖）；找不到时报「未找到 Edge/Chrome」。
- Rust 隔离环境在工作区 `tmp/rust-env/`（rustc/cargo `1.98.1` + clang-cl/lld-link），仓库内**没有**版本化激活脚本；用时手动前置 `PATH`、`CARGO_NET_OFFLINE=true`、`RC`。它只服务当前工作区，不外推到其他机器。
- 隔离环境里跑 Cargo 时通常前置 `C:\Users\<user>\.cargo\bin` 到 `PATH`，并设 `CARGO_NET_OFFLINE=true`；不要在没有授权时联网更新依赖。
- 本机临时证据放忽略的 `tmp/`，内容随任务变化，**不在文档里枚举目录清单**（枚举会过期）；需要长期保留的结论摘要登记到 [审计记录](audits.md)。
- 需要验证原生宿主的界面行为时，用 debug 构建 + 三个环境变量把运行环境整体隔离到工作区：`FLUXREADER_DATA_ROOT=<repo>\tmp\app-data`（应用数据目录，含 SQLite 与 backups）、`WEBVIEW2_USER_DATA_FOLDER=<repo>\tmp\wv2-profile`（WebView2 profile）、`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>`（供 CDP 附着）。三者缺一会分别表现为：写用户真实资料库、WebView2 建 profile 失败、无法自动化。`FLUXREADER_DATA_ROOT` 只在 debug 构建生效，发布构建忽略它；它同时让 debug 构建**不挂** `tauri_plugin_log`（日志只走 stdout）。`FLUXREADER_TEST_ROOT` 是 Rust 测试临时根（`db/migrations.rs`/`db/writer_tests.rs`/`sync/entries.rs` 优先读，缺省回退系统临时目录）。
- 构建与开发服务器（`vite.config.ts`）：`build.target` 固定 `chrome120`（Tauri 窗口用系统字体渲染，不做浏览器兼容降级）；`server` 固定 `port: 5173` + `strictPort` + `host: 'localhost'`（`devUrl` 写死 5173，`host: true` 会变成全网卡监听，`strictPort` 防止端口被占后静默漂移）；`watch.ignored` 忽略 `**/src-tauri/target/**` 与 `**/tmp/**`——两处都含运行期被独占持有的文件（cargo 产物 `.exe`、SQLite `-wal`、Edge profile 的 Cookies），不忽略会让 watcher 以 `EBUSY` 崩掉。
- 测试与发布脚本的环境变量族（除上面的 `EDGE_PATH`/`CHROME_PATH`）：`UI_LAYOUT_TRACE`（`none`/`viewport`）、`UI_LAYOUT_MUTATION`、`UI_LAYOUT_CHECK_GROUP`（`all`/`gallery`）、`UI_LAYOUT_VIEWPORTS`、`UI_LAYOUT_FAULT`（`none`/`bootstrap-error`）、`UI_LAYOUT_FAULT_DELAY_MS`、`UI_LAYOUT_EVIDENCE_DIR`、`COMPONENT_WATCHDOG_MS`。**只供测试与发布脚本使用，产品运行期不读这些变量**。

## 门禁与 CI job 对应

| 检查 | 命令 | 运行位置 | 对应 CI job（`ci.yml`） |
| --- | --- | --- | --- |
| 快速门禁组合 | `npm run check:quick` | 本地 | 文档 / 文档回归 / 对比度 / IPC 基线 / lint 各独立步骤 |
| 前端静态检查 | `npm run lint`（oxlint） | 本地与 CI | Lint, build & frontend regressions |
| 构建 | `npm run build`（tsc + vite） | 本地与 CI | Lint, build & frontend regressions |
| 前端状态回归 | `npm run test:frontend` | 本地与 CI | Lint, build & frontend regressions |
| 组件真实挂载回归 | `npm run test:components` | 本地与 CI | Lint, build & frontend regressions |
| 主题 WCAG 2.1 对比度 | `npm run check:contrast` | 本地与 CI | Theme contrast check |
| 文档门禁夹具回归 | `node --test tools/docs-check.test.mjs` | 本地与 CI | Documentation checker regression |
| 发布脚本回归 | `node --test tools/release/release.test.mjs` | CI；本地在改 `tools/release/` 时按需跑 | Lint, build & frontend regressions |
| 发布脚本本体 | `node tools/release/release-lib.mjs preflight`／`validate-checkout`／`validate-artifacts`／`publish` | 仅 Release 工作流（tag ref）；**不是 npm 门禁** | `release.yml` 的 `preflight` 与 `build` 两 job；自身回归是 `node --test tools/release/release.test.mjs` |
| 布局/交互真实浏览器 | `npm run test:ui-layout` | 本地与 CI（windows-latest） | UI layout & social hydration (Edge CDP) |
| 文档、活卡与源码路径门禁 | `npm run docs:check` | 本地与 CI | Documentation governance |
| 设计与 IPC 契约（裸色/层级/路标/命令） | 严格 `npm run check:design`；迁移期报告 `npm run check:design:baseline` | 严格模式本地按需；基线模式本地与 CI | Design contract baseline；S08 清除基线后 CI 切严格模式 |
| Rust 格式 | `cargo fmt --all -- --check`（`src-tauri/`） | 本地与 CI | Check & test Rust (src-tauri) |
| Rust 全量 | `cargo clippy --all-targets -- -D warnings`、`cargo test --no-fail-fast`、`cargo check --all-targets` | CI（windows-latest）；本地可用隔离环境 | Check & test Rust (src-tauri) |

- `ci.yml` 对 `dev`/`main` push、面向 `main` 的 PR 及 `workflow_call` 触发；`release.yml` 在 tag 上调用同一提交的 `ci.yml`，不另起一套检查。前端 job 的文档治理、夹具回归、对比度和设计基线各自使用 `(success() || failure())` 条件，前一步失败后其余独立门禁仍会运行。
- 每个检查必须有承担者：本地不跑 Rust 全量时，由 CI 的 Rust job 承担；不能出现“本地不跑、CI 也不跑”。
- `#[ignore]` 的容量与真实服务端测试需在具体任务里单独约定读写边界后执行，不作为统一门禁；不得为变绿加 `#[ignore]` 或删测试。
- 本机结果只代表本机与当前源码；发布前的最终跨环境结论以固定 SHA 的 CI 为准。

- **CI 固定 Windows 跑 Rust**：这是纯 Windows 客户端，DPAPI 凭据加密与 SMTC 媒体控制等 Windows 专有功能只在 Windows 编译；在 Linux 上检查的是 `#[cfg(not(windows))]` 降级分支，真正的生产代码路径反而被跳过。
- **Rust 全量覆盖范围**：CI 执行一次 `cargo test --no-fail-fast`，覆盖全部未忽略的单元与集成测试（含自托管 mock 的集成测试及 ingestion/scheduler 自托管测试）；测试目标失败后仍执行其余目标，最终退出仍非零。

## 测试分层

- **前端状态回归**（`tools/frontend-tests/`）：纯逻辑/状态模块，经 loader 与源码共用模块实例；覆盖 store 投影、查询与分页、同步状态、设置校验、阅读位置等。
- **组件回归**（`tools/component-regression.mjs` + `tools/component-tests/`）：真实 React 挂载、真实 DOM 事件与焦点；分 `business` 与 `selfcheck` 两个子进程，任一失败整体非 0。`selfcheck` 用黑盒探针验证 runner 的看门狗、清理与错误账本本身。
- **布局/交互回归**（`tools/ui-layout-regression.mjs`）：真实 Edge headless + CDP，覆盖五布局、社交流式正文、画廊两视口、J/K 与 Tab/Space、模态焦点、窄窗与 reduced-motion；失败证据由 CI artifact 上传。
- **Rust 单元与集成**：`src-tauri/src/` 内的 `#[cfg(test)]` 模块与 `src-tauri/tests/` 的端到端/受控 HTTP 测试；运行 `cargo test --no-fail-fast` 覆盖全部未忽略目标。
- **文档门禁回归**：`tools/docs-check.test.mjs` 使用临时仓库覆盖必需文件、Markdown 白名单、台账 Schema、行号、源码路径及逃逸、链接锚点和紧邻目标标记豁免。
- **单文件人工回归入口**：`tools/ai-lifecycle-regression.mjs`、`tools/ai-policy-regression.mjs`、`tools/gallery-media-regression.mjs` 未接入 npm scripts 与 CI，按需人工运行，不作为统一门禁。
- **人工桩与无登记的手跑用例**：`tools/mock_ai_server.py` 是本地 AI 桩（默认端口 8123，提供 `/v1/models` 与 `/v1/chat/completions` 的 SSE），不在任何 npm 门禁或 CI 内，没有真实 Key 时手跑；`tools/frontend-tests/reading-session.test.mjs` 是 `node:test` 文件但没有任何 runner 登记（`tools/component-tests/reading-session.test.mjs` 是同名的另一份、由 `tools/component-regression.mjs` 注册），只能手跑。
- **容量与真实服务端**：现存 live 服务端测试按任务单独运行。旧 WebDAV 的 10k/50k 容量测试已随功能退役，2.0 存储的新容量与时延基线计划在 S08 测量。现存 50k 文章分组查询是普通 `#[test]`，随 CI 全量执行，覆盖范围见 [tests.md](tests.md)。

### 测试运行器的装载与别名契约

- 装载链：`tools/test-loader.mjs` 把 `@tauri-apps/api/core` 与 `@tauri-apps/plugin-opener` 换成 mock，`CORE_MOCK` 里 `invoke` 直接调 `globalThis.__INVOKE__`、`isTauri()` 恒真、`Channel` 是桩，并给**无扩展名的相对 import 强加 `.js`**（它面向 `dist-test` 产物）。`tools/ui-loader.mjs` 将 `*.module.css` 加载成由属性名映射的代理对象、将普通 CSS 加载成空模块，并转译前端 TS/TSX。因此驱动脚本必须先设好 `__INVOKE__` 再 import store：没设时任何 IPC 调用当场 `TypeError`。
- 别名：`tools/ui-loader.mjs::STORE_ALIAS` 的 6 项（`store.ts`、`lib/api.ts`、`lib/imageProxy.ts`、`lib/coverImage.ts`、`lib/readingPosition.ts`、`components/settings/aiConfig.ts`）把源码路径指向 `dist-test` 的同名产物，且**必须先于链上其它 loader 解析**。漏一项不会报错——组件与断言各持一份实例、回归照样绿，所以新增「组件与 store 必须共享单例」的模块时要同步收进这张表。
- 编译面：`tsconfig.test.json` 的 `include` 列 12 条入口、`outDir` 为 `dist-test`、`rootDir` 为 `src`；`test:frontend` 与 `test:components` 都先跑 `tsc -p tsconfig.test.json`。
- 假后端与断言记账：`tools/frontend-tests/harness.mjs` 提供 `installSmokeBackend`／`installMainBackend`（阶段一冒烟域用前者，主域入口先 `await useMainBackend()`）与 `resetStore`／`overrideGlobal`；`ctx.S` 是全部跨用例可变状态的唯一拥有者，域模块只经 `ctx` 读写；断言一律记在 `ctx.check`（既有）／`ctx.checkNew`（新增）两个账本上。
- 登记表：`tools/frontend-regression.mjs` 的 `DOMAINS`（`d0`–`d20`）是前端域的手工登记表，**新域不登记即永不执行**；组件回归 `tools/component-regression.mjs` 的 `groups`（`business`／`selfcheck`）同样是手工 import 表登记，`selfcheck` 用黑盒探针验证 runner 自身。两处都是枚举表，不写成数量断言。
- 测试 ↔ 契约的对应表见 [测试入口与契约锁定映射](tests.md)。

## 证据纪律

- 证据必须带日期、构建方式、语料/输入、测量范围与限制；“测试通过”只说明当时命令的退出码，不外推为 product 可用或已发布。
- 失败运行保留日志与原始输出，不用后续成功覆盖；重跑要说明是环境原因还是代码变化，并保留两次结果。
- 同一 SHA 的 CI 结果才可绑定该提交；本地工作树有未提交改动时，CI 不代表未提交内容。
- 断言与阈值不得为通过而放宽；需要改变门禁标准时先有依据与确认，**并按上位规则过独立审计**，再同步本页与 [AGENTS.md](../AGENTS.md)。
- 可复现的最小集是五样：基线 SHA、命令、输入、结果、性质（运行验证 / 静态推导 / 未验证）。缺任一样只算线索，不算证据；细则见 [维护与文档纪律](maintenance.md)。
- 审计与证伪：新发现必须由另一个独立上下文再证伪一次；被推翻的结论要留档，结论摘要登记到 [审计记录](audits.md)。
- 临时探针放 `tmp/` 并在结束后删除；不能把一次性脚本或完整输出提交进主线。**审计证据不同**：原始输出要保留到该轮摘要复核完成，确认 [审计记录](audits.md) 已含复跑命令与最小结果快照后再清理。

## 常见故障

- **代理软件改写本地回环**：`HTTP_PROXY`/`HTTPS_PROXY` 指向本机代理时，代理程序未运行会让所有 HTTPS 失败；把 localhost/127.0.0.1 也劫持到代理则让 Vite 与 Edge 连不上。确认直连可用后，用单次 `git -c http.proxy= -c https.proxy= ...` 或清空当前进程的代理变量；本地开发时关闭该代理，或把本地回环排除在代理之外。不要擅自改全局 git 配置。
- **文件符号链接权限**：非提权 Windows 会话中，Rust 构建的子进程可能无法创建真实文件符号链接（`CreateSymbolicLinkW` errno 1314）。备份保留测试可用目录 junction 做等价 reparse-point 夹具；真实 symlink 路径的唯一测试 `writer_windows_symlink_alias_resolves_actual_file_identity` 带 `#[ignore]`，CI 也不运行 ignored 用例——本地与 CI 都未覆盖，只在具体任务约定后运行。
- **node:test reporter 与 TAP 契约**：runner 自检探针断言 `# pass/# fail` 汇总行，探针子进程已在 `runner-selfcheck.test.mjs` 的 `runProbe` 中用 `NODE_OPTIONS=--test-reporter=tap` 固定输出格式，不随 Node 默认 reporter 变化漂移（历史背景：Node 24 起默认输出 `ℹ` 形式的 spec 报告）。新增探针沿用手写 spawn 的同一 env，不要依赖默认 reporter。
- **cargo 不在 PATH**：隔离环境激活后仍可能需要把 `C:\Users\<user>\.cargo\bin` 前置；命令报 `cargo not found` 时先查 PATH，不要重装工具链。
- **测试临时目录**：容量/Rust 测试需要可清理的 `TEMP` 与测试根；隔离环境构建产物统一进 `tmp/rust-env/target-xwin-msvc/`，不要把构建产物提交。
- **TEMP/TMP 指向仓库内 → 布局门禁红**：`npm run test:ui-layout` 用系统临时目录放 Edge profile；`TEMP`/`TMP` 指到仓库内时 profile 落在仓库里，Vite 的 FSWatcher 撞上 Edge 持有的 `Default\Network\Cookies(-journal)` 报 `EBUSY` 并退出，页面懒加载的入口模块（`/src/mockData.ts` 等动态 import）取不回来 → 出现 `.bootstrap-error`、splash 不消失（「首屏没有 `.app-root`」是更早基线 `759b220` 的形态，不是本条当前症状）。runner 现在在清理证据之前先判定系统临时目录：落在仓库内就直接拒绝并给出可执行提示（「TEMP/TMP 指向仓库内…请把 TEMP 与 TMP 都指向仓库外目录后重跑」，并在文案里说明本次解析用的是 `TEMP` 还是 `TMP`），既不静默回退到别的目录，也不再跑满两轮慢超时。修前红在基线 `fe8ca54` 取得（当时同一工作树另有他人 9 个纯注释未提交文件），日志 `tmp/r1-gate-2026-11-19/01-before-temp-inside.log`：exit 1、约 81 s、`splash 消失 期间检测到 .bootstrap-error`，metrics 的 `vite.output` 含 `EBUSY` 且 `vite.exited` 为空。修后快速失败在 `5f50cea` 取得，日志同目录 `02-after-temp-inside.log`：exit 1、约 0.6 s、输出上述提示，且上一次的 `metrics.json` 未被删除。把 `TEMP`/`TMP` 指回仓库外再跑。性质：本机运行验证，原始日志留 `tmp/`，不入库。
- **找不到 `rc.exe` 时测试 exe 在 `main` 前失败且输出很静默**：`src-tauri/build.rs::find_resource_compiler`／`resource_compiler_works` 依次试 `RC` 环境变量、`rc.exe`、`llvm-rc.exe` 与 `vswhere` 找到的 `Hostx64` `rc.exe`，把 `tests/test-manifest.xml` 链进测试目标；全都找不到时只打 `cargo:warning`，表现为测试二进制在 `main` 之前就退出、几乎没有输出。操作式（`TEMP`/`TMP` 与 `RC` 的设值）见 [防坑教训](../.agents/LESSONS.md) 第 8 条。
