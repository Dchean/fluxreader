# 发布流程与说明文案

## 分支与双通道发布（Beta / Stable）

`dev` 承接调整与 **Beta 预发布**，测试稳定后常规合并进 `main` 进行 **Stable 正式发布**；两个分支项目内容同源。安装包为 Windows x64 `setup.exe` 与 `.msi`，发布在 [Releases](https://github.com/Dchean/fluxreader/releases)。

| 通道 | 归属分支 | Annotated Tag 格式 | 项目 5 个版本文件 | GitHub Release 属性 | 是否更新 `/releases/latest` |
| --- | --- | --- | --- | --- | --- |
| **Beta** | `dev` | `vX.Y.Z-beta.N`（`N ≥ 1`） | `X.Y.Z`（纯数字三段式） | `prerelease: true`（Pre-release） | 否（不影响正式用户更新检查） |
| **Stable** | `main` | `vX.Y.Z` | `X.Y.Z` | `prerelease: false`（Latest） | 是（开放全量应用内更新检查） |

发布顺序：

1. 在 `tmp/release-notes-<tag>.md` 起草附注，只写本版真实用户变化。
2. 若目标分支版本号尚未对齐 `X.Y.Z`，做独立版本 bump 提交（`chore(release): 升级版本号至 X.Y.Z`），推送并等待该 SHA 的 CI 全部通过（Beta 在 `dev`；Stable 先将已测稳的 `dev` 合入 `main`，若版本已为 `X.Y.Z` 可直接复用，否则在 `main` 提交版本 bump）。
3. 以目标分支 tip 提交创建 annotated tag：`git tag -a <tag> <目标提交> -F <附注文件>`，再推送 tag。
4. Release 工作流先核对 tag、通道分支归属（`Stable → main`、`Beta → dev`）与全部版本文件，再调用该提交的完整 `ci.yml`。全部通过后才构建 Windows x64 安装包，上传草稿并验证内容，最后按通道属性公开为正式版或 Pre-release。

`ci.yml` 对 main/dev push、面向 main 的 PR 及 `workflow_call` 触发。`v*` tag 只触发 `release.yml`，由它调用同一提交的 `ci.yml`（不另起重复 CI、不轮询历史成功记录），保留 frontend、Windows Edge 布局和 Windows Rust 三个 job 的全部门禁，任一失败或超时都阻止构建发布。发布前仍须满足 [AGENTS.md](../AGENTS.md) 的审计与验证要求；本文件不是执行发布的授权。

发布仅接受两种 annotated tag：Stable 通道 `vX.Y.Z`（提交必须可达于远端 `main`）与 Beta 通道 `vX.Y.Z-beta.N`（`N` 为不带前导零的正整数，提交必须可达于远端 `dev`）；其余后缀（如 `-rc.1`、`-beta.0`、`+build`）一律拒绝。附注必须非空且直接指向本次 workflow SHA。因 Windows WiX MSI 仅接受纯数字 `X.Y.Z` 版本号，两通道均校验 5 个版本文件 6 处值等于基础版本号 `X.Y.Z`（`package.json`、`package-lock.json` 的根与本包、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml` 和 `src-tauri/Cargo.lock` 的 `app` 包）；因此同号 Beta（`vX.Y.Z-beta.N`）与正式版（`vX.Y.Z`）客户端内部 `appVersion` 均为 `X.Y.Z`——Beta 用户升级至同号正式版请从 Releases 页手动覆盖安装，后续发布更高正式版（`> X.Y.Z`）时应用内「检查更新」自动恢复升级提示。CI 与构建都检出固定 SHA；构建前和公开前复核 tag、通道与版本，防止等待期间被改指。流程仍要求创建 tag 时指向对应分支 tip；可达性检查允许目标分支后来前进时恢复尚未公开的草稿。

tag 逐版推送，等本版完成后再推下一版；Release 用全局并发组且不取消运行中的发布，但 GitHub 默认只保留一个等待中的 run，不是无限发布队列。

`main` 版本 bump 后若 `dev` 短暂落后，下一次 `dev` 开发前将 `main` 合回 `dev` 对齐版本文件；反之在 `dev` 测试 `X.Y.Z` Beta 期间 `main` 保持上一正式版本属于双通道分流的正常隔离态。

发布脚本本体是 `tools/release/release-lib.mjs`，四个子命令与 `release.yml` 的 job/step 一一对应：`preflight` ↔ `preflight` job 的「Validate annotated tag, channel ancestry and all version files」（输出 `tag`/`version`/`channel`/`sha`/`body_b64`）；`validate-checkout` ↔ `release` job 的「Recheck fixed checkout and tag before building」（连同 `RELEASE_CHANNEL` 一并复核）；`validate-artifacts` ↔ `release` job 的「Validate installer names, versions and contents」；`publish` ↔ `release` job 的「Upload, verify and publish draft release」（按 `parseReleaseTag(tag)` 强绑定 `prerelease` 标志，禁外部误降级）。`validateProjectVersions` 校验 5 个文件 6 个值：`package.json`、`package-lock.json` 的根与本包各算一值、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock` 的 `app` 包。产物名必须匹配 `^FluxReader_{ver}_x64-setup\.exe$` 与 `^FluxReader_{ver}_x64(?:_[A-Za-z0-9.-]+)?\.msi$`（msi 允许语言后缀）。它们只跑在 tag ref 上，**不是 npm 门禁**；自身回归是 `node --test tools/release/release.test.mjs`。

## 说明来源与格式

新版本 Release 正文以 annotated tag 附注为唯一来源。工作流通过 GitHub API 读取 tag 对象 `message` 并原样传递；轻量 tag 或空附注会失败。附注作为数据编码传递，不插进 shell 命令。手动重试同样只能在 tag ref 上运行：`gh workflow run release.yml --ref <tag>`（如 `v0.19.1` 或 `v0.19.1-beta.1`）；在分支上手动运行会失败。

```text
FluxReader vX.Y.Z

一句话概览：这一版给用户带来了什么。

新功能：
- …

问题修复：
- …

改进：
- …

其他：
- …
```

按实际内容取舍小节，不写提交数、门禁数字、审查流程或 TASK/REQ 编号；内部证据留在对应验收记录。版本范围或提交数如用于内部核对，必须用 Git 实测，不能写进用户发布说明充当收益。提交信息格式见 [AGENTS.md](../AGENTS.md)。

## 草稿与失败恢复

固定版本的 tauri-action 只构建并提供安装包路径，不创建或更新 Release。脚本先验证本版各一个非空 x64 `setup.exe` 和 `.msi`；全部构建成功后才创建或恢复同 tag 草稿。恢复仅删除这两包的同名冲突资产和未完成上传的 `starter` 资产，保留其他文件；发现其他版本或架构的安装包则拒绝公开，交维护者检查。

每次恢复元数据、删除或上传资产、最终公开前，都按 Release ID 重新读取并确认 ID、tag 和草稿状态。读取失败、身份不符或已公开时立即停止后续写入；恢复元数据不发送 `draft: true`，避免把已公开版本撤回草稿。

上传后逐包核对名称、`uploaded` 状态、大小和 SHA-256。GitHub 未提供 digest 时，下载该资产计算 SHA-256；缺失 digest 不能视作校验成功。两包验证完成后才将草稿改为公开，随后再次读取 Release 和资产核对标题、正文、tag 与内容。

构建失败不会先删除已有资产，上传或校验失败不会由本流程公开草稿，修复原因后可在同 tag 上重试。发现已公开版本时拒绝重写，尤其不会覆盖历史版本的正文例外。若公开请求的响应失败，结果可能未知，先查看该 Release 的实际公开状态和资产，再决定下一步；已公开时不要重打 tag 或以重跑覆盖。

工作流运行期间，不得在 GitHub 页面或其他客户端同时修改或公开同 tag 的 Release。并发组只串行本工作流，无法锁住外部客户端；每次 HTTP 读取和随后的写入也不是原子操作，重新核对能拦住已观察到的状态变化，但不能消除检查与写入之间的全部竞态。

发布脚本的本地回归命令为 `node --test tools/release/release.test.mjs`，使用隔离文件与 API 替身；它验证失败关闭和恢复规则，不替代 GitHub runner、真实构建、上传及安装验证。

## 历史版本的例外

不重写历史提交哈希或重打历史 tag。这样会破坏既有 SHA 引用，并可能触发旧 Release 重构建、覆盖既有资产；旧提交也未必通过当前门禁。

2026-11-02 曾对 `v0.8.0`–`v0.18.7` 的 28 个 Release web 正文作面向用户的规范化，历史 tag 附注未动。因此这些版本允许 web 正文与旧附注不同；“来源单点”约束后续新发布，不能倒称旧文本一直相同（历史决定归口见 [.agents/decisions.md](../.agents/decisions.md)）。本次文档整理没有重新编辑这些外部 Release。

需要明确授权修正某个旧版 web 正文时使用 `gh release edit vX.Y.Z --notes-file <正文文件>`，不重打 tag。发布说明来源单点契约见 [.agents/decisions.md](../.agents/decisions.md)。
