# 执行规则（FluxReader）

Tauri 2 + React 19 + TypeScript + Zustand + SQLite 的本地优先 Windows RSS 阅读器。每次接手先按 `AGENTS.md` → `.agents/state.md` → `.agents/specs/current-spec.md` 顺序核对事实与工作区状态。

## 常用验证命令

- 前端开发与构建：`npm run dev` / `npm run build`（tsc + vite）/ `npm run typecheck`（`tsconfig.app.json` + `tsconfig.node.json`）/ `npm run lint`（oxlint）
- 前端回归：`npm run test:frontend`、`npm run test:components`、`npm run test:ui-layout`（Windows Edge headless，要求 `%TEMP%`/`%TMP%` 位于仓库外）
- 快速门禁组合：`npm run check:quick`（`docs:check` + `docs-check.test.mjs` + `typecheck` + `check:contrast` + `check:design` + `lint`）
- 文档与设计契约：`npm run docs:check`、`node --test tools/docs-check.test.mjs`、`npm run check:contrast`、`npm run check:design`（全量严格：tokens + zindex + notes + ipc，0 违例阻断）
- Rust 门禁（`src-tauri/` 下执行）：`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo check --all-targets`、`cargo test --no-fail-fast`（本机隔离工具链位于忽略目录 `tmp/rust-env/`，未装系统 VS Build Tools 时本地运行 `npm run tauri dev` 也须先点源 `tmp/rust-env/activate-rust-env.ps1`，执行 Cargo 时前置可写 `TEMP`/`TMP` 与 `CARGO_NET_OFFLINE=true`；CI 由 `windows-latest` 承担）
- 发布脚本回归：`node --test tools/release/release.test.mjs`

## 日志与数据隔离

- **开发态默认隔离**：debug 构建在未设置 `FLUXREADER_DATA_ROOT` 时，自动将数据根目录、窗口状态 `.window-state.json` 与 WebView2 profile（`.dev-data/webview2`，若未显式设置 `WEBVIEW2_USER_DATA_FOLDER`）收口至仓库根 `.dev-data/`，日志由 `tauri-plugin-log`（在 `.setup()` 之前挂载）输出到 stdout 与仓库根 `.dev-logs/`（`vite.config.ts` 已忽略 `.dev-data/`、`.dev-logs/`、`.agents/` 防 Windows `-wal`/Cookies 锁触发 `EBUSY`）。
- **测试显式隔离**：并发或自动化验证通过 `FLUXREADER_DATA_ROOT` 显式指向隔离路径（最高优先级，WebView2 profile 默认跟随其下 `webview2/`，`tauri-plugin-log` 仅挂 `Stdout` 不触碰 `app_log_dir`）；Rust 单元测试临时目录优先读 `FLUXREADER_TEST_ROOT`。严禁开发或测试写入用户真实 `%APPDATA%\com.fluxreader.app\` 或 `%LOCALAPPDATA%\com.fluxreader.app\`。
- **生产库与换代基线**：生产构建使用 `%APPDATA%\com.fluxreader.app\`；主库已原子切流至 `fluxreader-v3.db`（原旧库不读取、不覆盖）；数据兼容与清零基线唯一维护于 `.agents/decisions.md`。同步诊断环形日志写在数据目录 `diagnostics\`（256 KiB × 3）。

## 全局红线

1. 不得为变绿删除测试、增加 `#[ignore]` 或放宽断言；需求变更导致的测试替换须有依据并同步登记。
2. 可渲染 HTML 只走 `src-tauri/src/sanitize.rs` 的 `sanitize()`，**写入口与读边界共用**；不把属性串拼成标签。
3. DPAPI 加解密失败一律返回 `Err`，绝不回退明文；读取错误不等于未配置。
4. AI 接入只用 OpenAI 兼容协议；Base URL、Key、模型由用户配置，不预填默认模型、不假定官方端点、不探测端点、不静默覆盖已有配置。
5. 多语句写事务只走 `write_transaction`（`BEGIN IMMEDIATE`），单语句写走 `writer_guard`；共享 FIFO 准入，锁序固定业务锁 → writer，不跨 `await` 持锁。
6. 同步冲突方向只在 `src-tauri/src/sync/conflict_policy.rs` 定义；缺字段或拉取失败绝不折成空集合。
7. 外链只经 `src/lib/external.ts` 的 `openExternalWithFeedback`，仅放行 HTTP/HTTPS；主页面只放行应用 origin，开发态 `tauri::is_dev()` 为真时可额外放行回环 dev origin。
8. 不为未验证的极端假设增加兼容层、开关或空壳抽象。
9. 一次性探针、恢复补丁与临时证据只放 [忽略项] `.agents/tmp/` 或忽略目录 `tmp/`，不进主线。
10. 涉及真实存档、破坏兼容、推送、合并、打标签或发布均须用户明确单独授权；提交信息使用 `<type>(<scope>): <中文主题>`，改动先在 `dev` 验证后再合入 `main`。

## 单轨动作路由表

| 你要做的事 | 先读 |
| --- | --- |
| 接手当前工作与核对开工快照 | `.agents/state.md` |
| 推进或审查 2.0 重塑切片（R0–R5） | `.agents/specs/current-spec.md` |
| 核对永久产品红线、架构契约与数据兼容基线 | `.agents/decisions.md` |
| 定位模块职责、唯一收口入口、设计令牌与测试运行器 | `.agents/map.md` |
| 查阅已复现工程教训 | `.agents/LESSONS.md` |
| 查 Google Reader / Fever 外部协议兼容矩阵 | `docs/sync-compat-matrix.md` |
| 查 `.flxb` v5 便携格式与本机快照外部规范 | `docs/backup.md` |
| 执行或检查发布流程与 tag 附注契约 | `docs/release.md` |

## 证据与文档纪律

- 证据包含基线 SHA、命令、输入、结果与性质（运行 / 静态 / 未验证）。
- 活跃文档（`AGENTS.md`、`.agents/` 活跃文件与 `docs/` 保留的 3 篇）严禁写行号引用、严禁写本机绝对路径、严禁反向链接进 `.agents/archive/`；未落地或已删除源码路径必须紧邻标注 `[目标]` 或 `[历史]`。
- 代码事实明确时同批原地覆写活文档，禁按时间追加流水账；代码与已拍板红线矛盾时交用户裁决。
