> **写入契约**：本页原地覆写当前阶段、开工快照指针、切片进度与停点，严格控制在 60 行以内；详细规格见 [活跃规格](specs/current-spec.md)。

# 当前状态

## 当前阶段与活跃规格

**FluxReader 2.0 全部切片（R0–R5b）已完成并通过独立双轴终审（0 阻断）**，已按用户授权清理本机残留数据（`.dev-data/`、`.dev-logs/` 及 `tmp/` 旧调试残留，保留 `tmp/rust-env/`），并落地 **Beta（`dev`: `vX.Y.Z-beta.N`）/ Stable（`main`: `vX.Y.Z`）双通道发布分流**，准备在 `dev` 升级至 `0.19.1` 并通过 GitHub Actions 发布 `v0.19.1-beta.1` 预发布测试包（`main` 保持 `0.19.0` 不动）。活跃规格见 [活跃规格](specs/current-spec.md)，已拍板红线与双通道发布契约见 [拍板清单](decisions.md)。

## 当前切片开工快照

- **基线与分支状态**：`dev` 分支（R0–R5b 已按 5 笔提交推送至 `origin/dev` @ `4b97f16` 并标注检查点 `delivery/2026-12-20-v2-reshape`；本轮落地双通道发布脚本与文档并推进 `dev` 至 `0.19.1` / `v0.19.1-beta.1` Beta 包，待本机安装测试稳定后再合入 `main`）。
- **本地恢复点**：[忽略项] `.agents/tmp/r0-baseline/dirty-files.txt`（156 条状态记录：90 项已跟踪补丁 + 66 项未跟踪路径）、[忽略项] `.agents/tmp/r0-baseline/pre-r0-tracked.patch`、[忽略项] `.agents/tmp/r0-baseline/untracked-bak/`。
- **R5b 收尾闭环范围**：
  - **P0 启动与完整开发隔离**：`src-tauri/src/lib.rs` 提前 `tauri-plugin-log` 至 `.setup()` 前并全部分支显式 `.targets(...)`（`FLUXREADER_DATA_ROOT` 仅 `Stdout`），debug 态经 `context.config_mut()` 延后建窗并显式 `.data_directory(wv2_dir)` 隔离 WebView2 profile 与 `.window-state.json` 至 `.dev-data/`，加 `win.hwnd()?` 快速失败守卫；隔离 Windows 桌面真机实测通过（证据 [忽略项] `.agents/tmp/r5b-tauri-startup-probe.json`）。
  - **P1 同步端点 URL 凭据防护**：`src-tauri/src/sync/credentials.rs` 新增 `validate_sync_endpoint_url`/`sanitize_suggestion_endpoint`，接入 `commands/sync.rs`、`sync/phases.rs`、`services/portable.rs`（导出脱敏+导入拒收）与 `connection_suggestion.rs`。
  - **P1 `expired` 同步意图保护**：`src-tauri/src/storage/repo/sync_state.rs` 与 `src-tauri/src/sync/reconciler.rs` 将 `'expired'` 纳入远端覆盖守卫与待推读/藏集合（不进 `pending_ids`），重切重置 30 天窗，`retry_expired_detailed` 读取现行 `articles` 标志并以新操作 `id` 重建且分类 `bound_pending`/`bindable_retry`/`local_only`，删死函数 `retry_expired`。
  - **P2 关闭询问层叠与 P3 文档清理**：`--z-close-ask`/`OVERLAY_LAYER.CLOSE_ASK` 升至 `125`，`ContextMenu.tsx` 消费 `contextMenuOpen`，`app:close-ask` 收起右键菜单；清理 `README.md`、`.github/workflows/ci.yml`、`ai.rs`、`scheduler.rs`、`lib.rs` 陈旧口径。

## 切片进度与依赖

| 切片 | 状态 | 依赖 |
| --- | --- | --- |
| R0（恢复点 + 单轨文档 + 开发隔离 + 净室底座补齐） | 已完成并通过独立双轴终审 | 无 |
| R1（协议解析 + L1–L4 双向对齐引擎） | 已完成并通过独立双轴终审 | R0 |
| R2a（后端存储/服务切流 `fluxreader-v3.db` + 删 `db/`） | 已完成并通过独立双轴终审 | R1 |
| R2b（IPC 瘦身 + 语义事件 + 前端通信切流） | 已完成并通过独立双轴终审 | R2a |
| R3（前端状态内核提纯 + 契约单点消费） | 已完成并通过独立双轴终审 | R2b |
| R4（全站令牌/浮层栈/CSS Modules 切流 + 组件拆解 + 浏览器实测） | 已完成并通过独立双轴终审 | R3 |
| R5（50k 压测索引裁剪 + 死注释清零 + 全量严格门禁 + 双轴总审） | 已完成并通过独立双轴终审 | R4 |
| R5b（真机启动与完整隔离 + 端点去凭据 + `expired` 意图保护 + 关闭询问层叠） | 已完成并通过独立双轴终审 | R5 |

## 验证证据与停点

- **前端、文档与发布门禁（运行）**：`npm run check:quick`（`docs:check`、`docs-check.test.mjs` 46/46、`typecheck`、`check:contrast` 10/10、全量严格 `check:design` 0 违例、`lint` 229 文件 0 警告 0 错误）全绿；`npm run build` 0 错误；`node --test tools/release/release.test.mjs` 25/25（含双通道 Beta/Stable 回归）；`npm run test:frontend` 1525/1525（21 域全绿）；`npm run test:components` 386/386（`business` 384 + `selfcheck` 2）；`npm run test:ui-layout`（Windows Edge headless CDP）`ok: true`。
- **Rust 全量门禁（运行，离线隔离工具链）**：`cargo fmt --all -- --check` 0 差异、`cargo clippy --all-targets -- -D warnings` 0 警告、`cargo check --all-targets` 0 错误、`cargo test --no-fail-fast` 63 目标（60 个非空）1015/1015 通过、0 失败、7 既有 live 忽略（含 `--lib` 395/395）。
- **隔离桌面真机实测与剩余边界**：[忽略项] `.agents/tmp/r5b-tauri-startup-probe.json` 验证冷启动可见 `Tauri Window`（`1416×909`）+ `tray_icon_app`、单实例二度拉起移交正常、`%APPDATA%` 与 `%LOCALAPPDATA%` 零写入、0 报错告警且进程零残留；B12 剩余人工真机项收敛为托盘菜单交互、开机自启注册表、系统通知（含 `scheduler.rs` `!is_visible()`）与生产安装包 `%APPDATA%` 启动。
- **停点**：双通道发布分流已通过 Spec + Standards 独立双轴终审（0 阻断），正在推进 `dev` 升级 `0.19.1` 与 GitHub Actions `v0.19.1-beta.1` Pre-release 云端打包；`main` 分支保持 `0.19.0` 待 Beta 实测稳定后合入发布正式版。
