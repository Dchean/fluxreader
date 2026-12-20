# 便携备份与本机恢复

订阅、读藏与正文保存在当前 Windows 用户的本机 SQLite。换机使用设置 → 关于 → **便携备份与换机**。设备间同步由设置 → 同步中配置的 Google Reader 或 Fever 服务承担；OPML 用于订阅列表交换。

## 当前数据空间

应用启动与全部后端命令已原子切流至 `storage::open`，运行主库为 `fluxreader-v3.db`（`application_id = 1179796019`、`user_version = 1`），并在 WAL/写入前只读拒绝旧格式和结构损坏库。旧 `fluxreader.db` / `fluxreader-v2.db` 与同名 `-wal` / `-shm` 原样保留，不自动升级或覆盖。

## 便携备份（.flxb v5）

唯一便携备份实现位于 `src-tauri/src/services/portable.rs`，对应 2.0 `storage/` 12 表结构。它包含分类、订阅（含 `fetch_policy`）、文章（含 `source_guid`、`display_origin` 与 `published_at_ms` / `first_seen_at_ms` / `fetched_at_ms` Unix 毫秒）、去重正文、`article_aliases` 与便携设置；退订收藏继续保留。每份被引用的 `contents` 只导出一次。

备份明确排除所有凭据、`ai_config`、AI 摘要与译文、AI 分段、远端 ID、同步游标、读藏队列、订阅 outbox 和墓碑。`autoStart` 与 `closePromptShown` 两个 device 设置在恢复时保留本机原值。若导出源库配置了完整的非敏感 RSS 连接信息，文件只携带协议、地址和用户名，恢复后写成待确认连接建议，用户仍须重新输入凭据。

容器以 16 字节 `FLUXREADER-BK5\0\0` 开头，后接 `u32 LE` 长度前缀 JSON 块、块级 SHA-256，末尾以长度 0 的 Footer 帧携带整包摘要十六进制值。单块上限为 128 MiB，总记录数上限为 1,000,000。格式常量位于 `contract/meta.rs` 与 `contract/limits.rs`，实现收口于 `src-tauri/src/services/portable.rs`，拒绝旧 `.flxb` v4 与其他格式，不自动迁移。

**恢复写边界。** 预览只读验证魔数、帧、块摘要、行数与整包摘要。恢复再次核对文件实际摘要必须匹配预览令牌，否则以 `stalePreview` 拒绝并保留原库。恢复由 `storage::writer::write_transaction` 在同一事务清空并重建 v3 业务数据，清除凭据、远端 ID、AI 产物、队列、游标与墓碑，保留 `autoStart` / `closePromptShown`，并验证外键。校验或写入失败时事务回滚；`storage_v3_e2e` 注入清表后的文章插入错误，逐项确认原分类、订阅、文章、设置和凭据保持原值。

文件没有口令加密，属于用户私有资料。备份保存文章中已有的封面、附件引用和正文图片元数据，不包含图片或音频二进制文件。

## 本机故障快照（高级）

设置 → 关于 → **本机故障恢复（高级）** 中的“创建数据库备份”生成完整 SQLite 快照，包含正文、同步队列、AI 缓存和 DPAPI 密文凭据，只用于当前 Windows 用户的本机故障恢复，不作为换机入口。

快照使用 SQLite 一致性备份机制读取已提交数据，位置为 `%APPDATA%\com.fluxreader.app\backups\`。手动快照不自动清理。应用外恢复时先完全退出 FluxReader 与托盘，保留当前现场，再放回快照及其匹配的数据库路径后启动验证。跨 Windows 用户或机器不能复用 DPAPI 凭据。

真实原生文件选择器、跨机器恢复与断电恢复仍需各自环境验证，验收追踪见 [.agents/specs/current-spec.md](../.agents/specs/current-spec.md)。
