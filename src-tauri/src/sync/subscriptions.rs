//! sync 的 subscriptions 子模块（TASK-045 从 sync.rs 按既有章节拆分）。

use super::*;
use crate::contract::{ContentLayout, EntityOrigin};
use crate::error::AppResult;
use crate::greader;
use crate::storage::{
    repo::{feeds, folders, outbox, sync_state, tombstones},
    url_norm::normalize_url,
    writer::{write_transaction, writer_guard},
};
use rusqlite::{Connection, OptionalExtension};
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Each blocking scope returns the same uniquely-owned report, including soft
/// failures and partial commits. A worker failure ends this subscription phase.
async fn subscription_database_work<T: Send + 'static>(
    database: &Arc<Mutex<Connection>>,
    report: &mut SyncReport,
    work: impl FnOnce(&mut Connection, &mut SyncReport) -> T + Send + 'static,
) -> AppResult<T> {
    let mut owned_report = std::mem::take(report);
    let (returned_report, result) = crate::state::database_work(database.clone(), move |conn| {
        let result = work(conn, &mut owned_report);
        Ok((owned_report, result))
    })
    .await?;
    *report = returned_report;
    Ok(result)
}

/// Guard one original subscription mutation, then validate its captured HTTP
/// generation. Import loops release this permit between individual sources.
fn subscription_writer(
    conn: &Connection,
    generation: i64,
    report: &mut SyncReport,
) -> Option<impl Drop> {
    match writer_guard(conn)
        .map_err(crate::error::AppError::from)
        .and_then(|guard| {
            SyncSession::ensure_generation(conn, generation)?;
            Ok(guard)
        }) {
        Ok(guard) => Some(guard),
        Err(error) => {
            report
                .errors
                .push(format!("订阅写入准入失败，本阶段停止: {error}"));
            None
        }
    }
}

/* ============================================================
OPT-009 B3：subscription-outbox-changed 事件总线
（订阅写回状态变化 → 前端持久回执，不依赖用户手动刷新设置页）
============================================================ */

/// 事件目标注册点（与 push.rs 的 QUEUE_EVENT_TARGET 同模式）：lib.rs setup 时
/// 注册一次；集成测试不注册 → 所有发射点 no-op（既有测试零影响）。
/// 为什么独立于 sync-queue-changed：payload 语义与消费面不同——订阅写回是
/// (pending/failed/local_only) 的账号限定计数，侧栏 pill 的「等待同步 N 条」
/// 是 article 状态队列口径；混流会让两套统计互相污染。payload 单点见
/// `db::subscription_outbox_changed_payload`。
static SUBSCRIPTION_EVENT_TARGET: std::sync::OnceLock<tauri::AppHandle> =
    std::sync::OnceLock::new();

/// 进程内上一次实际发射的订阅写回 payload（跨发射点同值去重，W2 复审 P3-2）：
/// 离线重试期「record 落账 + try_push 兜底」每 tick 会产生 2–4 个同值事件——
/// payload 未变不重发。消费方语义是「状态变化通知」，同值不刷新正确；账号切换
/// 的可见性由挂载/保存/断开后的主动刷新承担（B3 既有口径），不依赖事件。
static LAST_OUTBOX_PAYLOAD: std::sync::OnceLock<
    std::sync::Mutex<Option<crate::contract::SyncOutboxPayload>>,
> = std::sync::OnceLock::new();

/// setup 时注册事件目标（lib.rs；幂等：重复注册以首次为准）。
pub fn init_subscription_event_target(app: tauri::AppHandle) {
    let _ = SUBSCRIPTION_EVENT_TARGET.set(app);
}

/// 订阅写回状态变化通知：发轻量 Tauri 事件 `subscription-outbox-changed`
/// （payload = 当前账号 `{pending, failed, local_only, last_error}`）。
///
/// 锁纪律：调用方必须在 **DB 锁外** 调用——本函数内部自己短持锁。
/// 静默规则（与 notify_queue_changed 同源）：未配置同步（无凭据）→ 不发事件；
/// 事件目标未注册（集成测试）→ no-op；账号/统计读取失败 → 发可重试
/// `sync-error` 并跳过统计通知（不编造零值冒充「无待办」）；与上次实际
/// 发射的 payload 同值 → 跳过
/// （W2 复审 P3-2 的跨发射点去重，见 [`LAST_OUTBOX_PAYLOAD`]）。
pub async fn notify_subscription_outbox_changed(db: &Arc<Mutex<Connection>>) {
    let Some(app) = SUBSCRIPTION_EVENT_TARGET.get() else {
        return;
    };
    let snapshot = crate::state::database_work(db.clone(), |conn| {
        Ok(super::current_account(conn).map(|account| {
            account.map(|ctx| outbox::stats(conn, &ctx.key).map_err(crate::error::AppError::from))
        }))
    })
    .await;
    let payload = {
        match snapshot.and_then(|result| result) {
            // 当前账号限定：异账号暂停行不进入展示口径
            Ok(Some(result)) => match result {
                Ok(stats) => Some(crate::contract::SyncOutboxPayload {
                    pending: stats.pending as u64,
                    failed: stats.failed as u64,
                    local_only: stats.local_only as u64,
                    last_error: stats.last_error,
                }),
                Err(error) => {
                    emit_sync_error(&format!("订阅写回状态读取失败，请重试：{error}"));
                    None
                }
            },
            // 未配置：静默（不误报、不刷状态）
            Ok(None) => None,
            Err(e) => {
                log::warn!("sync: 订阅写回状态通知读取账号失败，跳过本轮通知: {e}");
                emit_sync_error(&format!("订阅写回账号读取失败，请重试：{e}"));
                None
            }
        }
    };
    let Some(p) = payload else {
        // None（未配置/读取失败）：清空缓存——重新配置后即使统计与上次相同
        // 也必须再发（摘要卡需要重新出现），不得用旧缓存吞掉连续性断点。
        if let Some(last) = LAST_OUTBOX_PAYLOAD.get() {
            *last.lock().unwrap() = None;
        }
        return;
    };
    let last = LAST_OUTBOX_PAYLOAD.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = last.lock().unwrap();
    if guard.as_ref() == Some(&p) {
        return;
    }
    use tauri::Emitter;
    if app.emit(crate::contract::SYNC_OUTBOX_EVENT, &p).is_ok() {
        *guard = Some(p);
    } else {
        crate::diagnostics::record(0, "subscriptions", "event_failed", None);
    }
}

/// 推送订阅编辑（改名 / 移动目录）到远端（best-effort，A-2）。
/// 这是旧直接调用接口，失败返回 false；生产编辑经持久 outbox 执行并上报活动终态。
///
/// OPT-006：`expected_generation` 是命令在**同一持锁内**读远端 id 时捕获的代际
/// （record_feed_edit 返回）。构建会话期间账号被切换（代际不等）→ 不向新账号
/// 发送旧账号的 remote_id，直接返回 false。
///
/// OPT-009 阶段 B：本函数是**直接调用入口**（集成测试与旧调用方形态），不带
/// 旧 label 移除参数；生产命令的编辑推送已改经订阅 outbox 执行器
/// （[`try_push_subscription_outbox`]），移动的 `r=` 旧 label 由队列行携带。
pub async fn edit_remote_subscription(
    db: &Arc<Mutex<Connection>>,
    http: &reqwest::Client,
    remote_id: i64,
    title: Option<&str>,
    dest_label: Option<&str>,
    expected_generation: i64,
) -> bool {
    // TASK-124：build_client Result 化——两类失败（未配置/认证·网络失败）对
    // 订阅编辑推送的既有行为一致（best-effort，失败仅记 false），此处不记录不发事件。
    let lease = match acquire_session(db, http).await {
        Ok(l) => l,
        Err(_) => return false,
    };
    let session = lease.session;
    if session.generation != expected_generation {
        log::warn!("sync: 订阅编辑的账号代际已变更，取消向新账号发送旧 remote_id");
        return false;
    }
    match session
        .client
        .edit_subscription(remote_id, title, dest_label, None)
        .await
    {
        Ok(()) => true,
        Err(e) => {
            log::warn!("sync: 订阅编辑推送失败（本地已生效，待下轮收敛）: {e}");
            false
        }
    }
}

/// 退订远端订阅（best-effort；仅 GReader 协议有端点——Fever 无退订端点）。
///
/// 返回值仅表示**请求被后端接受**（2xx 且响应体 `OK`；`greader::post_form_text`
/// 严格校验正文，见 `post_form_text_inner`），**不等于「远端已删除该订阅」**：
/// GReader 的 `subscription/edit` 在 token 失效、权限不足等情况下仍可能返回
/// 2xx（配合错误体或静默无操作），服务端是否真正应用没有可核验的一致性界。
/// 另：目标 id 不存在时 FreshRSS 返回 400，客户端按「已不存在 = 已满足」容忍
/// （B2-R2 复审 P2-C，见 `GReaderClient::unsubscribe`）——那同样不是「远端列表
/// 已无该 URL」的证据。
///
/// **因此这里不清除删除墓碑**。墓碑只由 `pull_feeds` 在「远端订阅列表实际已不含该 URL」
/// 时清除（见本文件下方 tombstone 收敛段）——那是唯一有证据支撑的清除条件。
/// 曾经在此处按 `ok` 清墓碑，会导致 2xx 但远端未生效时清掉唯一防线，
/// 下次 pull 见远端仍列出该订阅便把它**复活**（用户现象：「删掉的订阅自己回来了」）。
///
/// OPT-006：同 `edit_remote_subscription`——`expected_generation` 不匹配时不向
/// 新账号发送旧账号的 remote_id。
///
/// OPT-009 阶段 B2：生产删除路径已改经类型化订阅 outbox——`record_feed_deletion`
/// 在同一事务里写墓碑 + 本地删除 + 退订意图，由执行器按账号 key/代际推送并重试
/// （见 [`push_subscription_outbox`]）；本函数不再被命令层调用，保留为直接调用
/// 入口与「2xx 不清墓碑」既有回归的锚点（成功仅为请求被接受，**不代表远端已
/// 删除**——墓碑只由 pull 的「远端列表确认已不含」收敛清除，TASK-055）。
pub async fn unsubscribe_remote(
    db: &Arc<Mutex<Connection>>,
    http: &reqwest::Client,
    remote_id: i64,
    feed_url: &str,
    expected_generation: i64,
) -> bool {
    // 保留签名语义：调用方语义不变；墓碑不再由此处清除
    let _ = feed_url;
    // TASK-124：build_client Result 化——两类失败（未配置/认证·网络失败）对
    // 退订推送的既有行为一致（best-effort，失败仅记 false），此处不记录不发事件。
    let lease = match acquire_session(db, http).await {
        Ok(l) => l,
        Err(_) => return false,
    };
    let session = lease.session;
    if session.generation != expected_generation {
        log::warn!("sync: 退订的账号代际已变更，取消向新账号发送旧 remote_id");
        return false;
    }
    match session.client {
        Backend::GReader(ref c) => c.unsubscribe(remote_id).await.is_ok(),
        Backend::Fever(_) => false,
    }
}

/// Legacy sync_queue `add_feed` path is retired in v3; subscription writes flow exclusively
/// through `subscription_outbox` (`push_subscription_outbox`).
pub(super) async fn push_feeds(
    _db: &Arc<Mutex<Connection>>,
    _session: &SyncSession,
    _report: &mut SyncReport,
    _queue_scope: Option<&std::collections::HashSet<i64>>,
) {
}

/// 单条订阅 outbox 的执行结果。
enum OutboxOutcome {
    /// 完整确认（可精确出队）：edit/unsubscribe 按 id 出队。
    Confirmed,
    /// subscribe 的完整确认：携带**实际发送**的目标快照（标题/分类/旧 label）。
    /// 出队必须逐字段比对当前行（`confirm_subscribe_if_desired_unchanged`）——
    /// 挂载 HTTP 在途期间原地更新（同 id/代际）会让旧成功落空，队项保留待下轮
    /// 发送最新目标。
    ConfirmedSubscribe(Option<String>, Option<String>, Option<String>),
    /// 本轮失败：保留队项、累计 attempts/last_error，下轮重试。
    Retry(String),
    /// 客户端错误与显示消息一起传递，延迟汇聚不能丢认证分类。
    ClientRetry(String, bool),
    /// 结构性跳过（响应在途期间行被替换/删除/动作改变、本地订阅已删除并结转
    /// 退订）——不发请求、不确认、不记失败：旧响应不得触碰新意图。
    Skipped,
}

impl OutboxOutcome {
    fn client_retry(err: &crate::error::AppError, message: String) -> Self {
        Self::ClientRetry(message, err.is_auth_failure())
    }
}

/// subscribe 的已发送目标快照：`(id, 标题, 分类, 旧 label)`——确认逐字段比对用。
type SentSubscribeTarget = (i64, Option<String>, Option<String>, Option<String>);

/// 按规范化 URL 在远端订阅列表中解析既有 feed 的数字 id（B1 F2 收敛）。
///
/// 真实服务端对重复 URL 的 quick_add 一律拒绝（FreshRSS 200+numResults=0、
/// Miniflux 500 feed_already_exists），「已订阅与否」的唯一可靠证据是订阅列表。
/// 列表读取失败向上传播——调用方在「无法确认缺席」时**不得**盲发 quick_add。
async fn resolve_existing_feed_id(session: &SyncSession, feed_url: &str) -> AppResult<Option<i64>> {
    let norm = normalize_url(feed_url);
    let subs = session.client.subscriptions().await?;
    Ok(subs
        .iter()
        .filter(|s| normalize_url(&s.url) == norm)
        .find_map(|s| greader::parse_feed_numeric_id(&s.id)))
}

/// 订阅 outbox 生产执行器（OPT-009 阶段 B）。
///
/// ## 账号屏障与代际
/// - 计划只取 **account_key 等于当前会话账号** 的行；异 key 在本层跳过。
///   身份切换由账号提交事务清理旧队项，旧操作不会在切回原账号时恢复；
/// - 同 key、旧代际的行在计划前**明确重绑**到当前代际（同账号改密码后旧意图
///   仍有效，继续可发）；异 key 一律不 touch。
///
/// ## 执行状态机（精确确认，不立即 done/prune）
/// - subscribe(pending)：quick_add → 成功先 `advance remote_created` 记下 remote_id
///   （**重启后不重复 quick_add**）→ 绑定本地 feed（写失败保留队项重试）→
///   **同一临界区重读当前行**，按重读后的最新标题/分类补发一次 edit_subscription
///   → 全部成功才按 (id, generation) + 「目标未变」精确出队；
/// - subscribe(remote_created)：只做绑定与目标挂载，绝不重发 quick_add；
/// - 计划快照不是发送依据（B1-R2）：quick_add 网络窗口内 record_feed_edit 会经
///   `update_pending_subscribe_desired` 原地更新同一行（同 id）；行被替换/删除/
///   动作改变 → 安全跳过；发送后目标再变 → 确认落空、保留队项发送最新目标；
/// - edit：`t`=新标题、`a`=目标 label、`r`=**旧 label**（真实移动语义，只发 a
///   是追加分类）；
/// - unsubscribe：无端点协议（Fever）由能力声明拦下；GReader 走 ac=unsubscribe。
///
/// ## 孤儿防护
/// - 响应在途期间行被合并替换 → 旧响应不确认新行；quick_add 已建的 remote_id
///   补给替代 pending 行（退订/重新添加），不留远端孤儿；
/// - 本地订阅已删除而队项仍在 → 远端 id 结转同账号退订意图；
/// - Fever 等不支持写订阅的协议：全部计划项置 `local_only` 终态（保留展示、
///   不重试、不冒充远端完成）。
pub(super) async fn push_subscription_outbox(
    db: &Arc<Mutex<Connection>>,
    session: &SyncSession,
    report: &mut SyncReport,
    outbox_scope: Option<&std::collections::HashSet<i64>>,
) {
    // 与 state 推送/命令层一次性推送串行化（同一时刻一个 outbox 推送在飞）。
    let _guard = PUSH_LOCK.lock().await;

    // ① 锁内：代际复核 → 取当前账号 key → 同账号旧代际重绑 → 计划
    let generation = session.generation;
    let plan_scope = outbox_scope.cloned();
    let planned = subscription_database_work(db, report, move |conn, report| {
        let _writer = subscription_writer(conn, generation, report)?;
        let outbox_scope = plan_scope.as_ref();
        if let Err(e) = SyncSession::ensure_generation(conn, generation) {
            log::warn!("sync: 订阅 outbox 推送前账号代际已变更，跳过本轮: {e}");
            return None;
        }
        let key = match super::current_account(conn) {
            Ok(Some(ctx)) => ctx.key,
            Ok(None) => return None, // 会话存在即凭据完整；防御：无凭据不推
            Err(e) => {
                report
                    .errors
                    .push(format!("读取同步账号身份失败，跳过订阅写回: {e}"));
                return None;
            }
        };
        let rebind_result = match outbox_scope {
            Some(scope) => {
                let ids: Vec<i64> = scope.iter().copied().collect();
                outbox::rebind_generation_for_ids(conn, &key, generation, &ids)
            }
            None => outbox::rebind_generation(conn, &key, generation),
        };
        if let Err(e) = rebind_result {
            report.errors.push(format!("订阅队项代际重绑失败: {e}"));
        }
        let plan = match outbox::pending_all(conn) {
            Ok(items) => {
                let total = items.len();
                let mine: Vec<outbox::OutboxItem> = items
                    .into_iter()
                    .filter(|i| i.account_key == key && i.account_generation == generation)
                    .filter(|i| {
                        outbox_scope.map_or(true, |scope| {
                            scope.contains(&i.id) && i.action == outbox::ACTION_SUBSCRIBE
                        })
                    })
                    .collect();
                if outbox_scope.is_none() && mine.len() < total {
                    log::info!(
                        "sync: 订阅 outbox 跳过 {} 项账号或代际不匹配队项（身份切换会清理旧操作，切回原账号不恢复）",
                        total - mine.len()
                    );
                }
                (key, mine)
            }
            Err(e) => {
                report.errors.push(format!("读取订阅写回队列失败: {e}"));
                (key, Vec::new())
            }
        };
        Some(plan)
    }).await;
    let (key, plan) = match planned {
        Ok(Some(plan)) => plan,
        Ok(None) => return,
        Err(error) => {
            report
                .errors
                .push(format!("订阅计划数据库工作失败: {error}"));
            return;
        }
    };
    if plan.is_empty() {
        return;
    }

    // ② Fever 能力门：无写订阅端点 → local_only 终态（保留展示、不重试、
    //    不返回 Ok 冒充远端完成）。B3 起能力矩阵（subscription_capabilities）
    //    与 UI 呈现（设置页能力卡/摘要行、FeedsTab 确认弹窗）已按此边界接线。
    // Note: 能力矩阵与持久回执的 IPC/呈现落点
    if !session.client.supports_subscription_write() {
        let pairs: Vec<(i64, i64)> = plan.iter().map(|i| (i.id, session.generation)).collect();
        let marked = crate::state::database_work(db.clone(), move |conn| {
            let _writer = writer_guard(conn)?;
            if SyncSession::ensure_generation(conn, generation).is_err() {
                log::warn!("sync: local-only 标记前账号代际已变更，跳过");
                return Err(SyncSession::stale_error());
            }
            Ok(outbox::mark_local_only(conn, &pairs)?)
        })
        .await;
        match marked {
            Ok(n) => {
                log::info!("sync: Fever 协议不支持订阅写回，{n} 项标记 local_only");
                report.errors.push(format!(
                    "Fever 协议不支持订阅写回：{n} 项仅本地生效（local_only，不再重试，也不冒充远端完成）"
                ));
                // B3：local_only 标记也是状态变化——推送前端回执（锁已在标记临界区外）
                if n > 0 {
                    notify_subscription_outbox_changed(db).await;
                }
            }
            Err(e) => report
                .errors
                .push(format!("Fever local-only 标记落库失败: {e}")),
        }
        return;
    }

    // ③ 锁外逐项执行（每项发送前复核代际；失败保留队项）
    let mut done_plain: Vec<i64> = Vec::new();
    let mut done_subscribe: Vec<SentSubscribeTarget> = Vec::new();
    // 本轮**发送成功**的移动 (id, feed_url, 已接受目标 label)：确认落空时按它
    // 重定同账号后继意图的移除基准（见 §④ 与 db::rebase_successor_edit_prev）。
    let mut sent_moves: Vec<(i64, String, String)> = Vec::new();
    let mut failed: Vec<(i64, i64, String)> = Vec::new();
    for item in &plan {
        if !session_is_current(db, session).await {
            log::warn!("sync: 订阅写回期间账号代际已变更，停止后续推送");
            break;
        }
        let outcome = match item.action.as_str() {
            outbox::ACTION_SUBSCRIBE => exec_subscribe_item(db, session, &key, item, report).await,
            outbox::ACTION_EDIT => exec_edit_item(session, item).await,
            outbox::ACTION_UNSUBSCRIBE => exec_unsubscribe_item(db, session, item).await,
            other => OutboxOutcome::Retry(format!(
                "订阅写回包含未知动作「{other}」，保留队项（不猜测语义）"
            )),
        };
        match outcome {
            OutboxOutcome::Confirmed => {
                if item.action == outbox::ACTION_EDIT {
                    if let Some(target) = item.desired_folder.clone() {
                        sent_moves.push((item.id, item.feed_url.clone(), target));
                    }
                }
                done_plain.push(item.id)
            }
            OutboxOutcome::ConfirmedSubscribe(title, folder, prev) => {
                // A-P2-3②：挂载成功的 `a=目标` 与 edit 移动同属「远端已接受该
                // label」的账号作用域发送事实——确认落空（行被替换）时同样由
                // ④b 把替代行的移除基准重定为已接受目标，否则替代行按链起点
                // 发 r=，远端残留已接受的中间 label。
                if let Some(target) = folder.clone() {
                    sent_moves.push((item.id, item.feed_url.clone(), target));
                }
                done_subscribe.push((item.id, title, folder, prev))
            }
            OutboxOutcome::Retry(summary) => {
                report.errors.push(summary.clone());
                failed.push((item.id, session.generation, summary));
            }
            OutboxOutcome::ClientRetry(summary, is_auth) => {
                report.push_classified_error(summary.clone(), is_auth);
                failed.push((item.id, session.generation, summary));
            }
            OutboxOutcome::Skipped => {}
        }
    }

    // ④ 锁内：失败标记 + 精确确认（代际复核后落库）+ 后继意图移除基准重定
    if done_plain.is_empty()
        && done_subscribe.is_empty()
        && failed.is_empty()
        && sent_moves.is_empty()
    {
        return;
    }
    let changed = !done_plain.is_empty() || !done_subscribe.is_empty() || !failed.is_empty();
    let recorded = subscription_database_work(db, report, move |conn, report| {
    let _writer = match writer_guard(conn) {
        Ok(guard) => guard,
        Err(error) => { report.errors.push(format!("订阅回执写入准入失败: {error}")); return; }
    };
    if SyncSession::ensure_generation(conn, generation).is_err() {
        log::warn!(
            "sync: 订阅 outbox 确认时账号代际已变更，丢弃确认与失败标记（队项保留待下轮）；\
             同账号后继意图的移除基准仍按已接受目标重定"
        );
    } else {
        if !failed.is_empty() {
            if let Err(e) = outbox::mark_failed(conn, &failed) {
                log::warn!("sync: 订阅失败标记落库失败: {e}");
            }
        }
        for (id, title, folder, prev) in &done_subscribe {
            match outbox::confirm_subscribe_if_desired_unchanged(
                conn,
                *id,
                generation,
                title.as_deref(),
                folder.as_deref(),
                prev.as_deref(),
            ) {
                Ok(true) => {}
                Ok(false) => log::warn!(
                    "sync: 订阅队项 {id} 发送后目标已被更新，保留队项待下轮发送最新目标（旧成功不得确认新意图）"
                ),
                Err(e) => report.errors.push(format!("订阅队项 {id} 确认出队失败（远端已接受，队项保留待重试）: {e}")),
            }
        }
        if !done_plain.is_empty() {
            for id in &done_plain {
                match outbox::prune(conn, &[*id], generation) {
                    Ok(1) => {}
                    Ok(_) => log::warn!(
                        "sync: 订阅队项 {id} 精确确认落空（已被合并替换或删除），旧成功不确认新意图"
                    ),
                    Err(e) => report.errors.push(format!(
                        "订阅队项 {id} 确认出队失败（远端已接受，队项保留待重试）: {e}"
                    )),
                }
            }
        }
    }
    for (id, feed_url, target) in &sent_moves {
        match outbox::pending_by_id(conn, *id) {
            Ok(true) => {}
            Ok(false) => match outbox::rebase_successor_edit_prev(conn, &key, feed_url, target) {
                Ok(0) => {}
                Ok(n) => log::warn!(
                    "sync: 订阅队项 {id} 发送成功但已被在途意图替换：{n} 个替代行移除基准重定为「{target}」（旧成功不确认新目标）"
                ),
                Err(e) => log::warn!("sync: 重定替代行移除基准失败: {e}"),
            },
            Err(e) => log::warn!("sync: 查询订阅队项 {id} 是否仍待推失败，跳过重定: {e}"),
        }
    }
    }).await;
    if let Err(error) = recorded {
        report
            .errors
            .push(format!("订阅回执数据库工作失败: {error}"));
        return;
    }
    if changed {
        notify_subscription_outbox_changed(db).await;
    }
}

/// subscribe 项：quick_add（仅 pending 阶段）→ 推进 remote_created → 绑定本地
/// feed → 补挂目标标题/分类 → 完整确认。
async fn exec_subscribe_item(
    db: &Arc<Mutex<Connection>>,
    session: &SyncSession,
    key: &str,
    item: &outbox::OutboxItem,
    report: &mut SyncReport,
) -> OutboxOutcome {
    // 阶段一：远端 id（pending 阶段先按列表证据解析「是否已订阅」，确认不存在
    // 才 quick_add；remote_created 直接用已记录的 id）
    let rid = match item.remote_id {
        Some(v) => v,
        None => {
            // B1（F2 跨重启收敛）：pending 行的重发不再盲目——崩溃窗口内的
            // quick_add 可能已被服务端执行，而真实服务端对重复 URL 一律拒绝
            // （FreshRSS 200+numResults=0、Miniflux 500 feed_already_exists）。
            // 先以订阅列表按 URL 解析既有 feed；列表读失败 = 无法确认缺席，
            // 同样不发 quick_add（fail-closed），保留队项下轮重试。
            match resolve_existing_feed_id(session, &item.feed_url).await {
                Ok(Some(v)) => v,
                Ok(None) => match session.client.quick_add(&item.feed_url).await {
                    Ok(r) => {
                        report.pushed_feeds += 1;
                        match r
                            .stream_id
                            .as_deref()
                            .and_then(greader::parse_feed_numeric_id)
                        {
                            Some(v) => v,
                            // 真实服务端对已存在 URL 不返回 stream id（FreshRSS
                            // numResults=0）；Miniflux 已存在走 Err。二者都转列表
                            // 证据解析——创建可能已在错误返回前落地。
                            None => match resolve_existing_feed_id(session, &item.feed_url).await {
                                Ok(Some(v)) => v,
                                _ => {
                                    return OutboxOutcome::Retry(format!(
                                        "推送订阅 {} 失败: quick_add 未返回 stream id 且列表未见同 URL 订阅（下轮重试）",
                                        item.feed_url
                                    ))
                                }
                            },
                        }
                    }
                    Err(e) => match resolve_existing_feed_id(session, &item.feed_url).await {
                        Ok(Some(v)) => v,
                        _ => {
                            return OutboxOutcome::client_retry(
                                &e,
                                format!("推送订阅 {} 失败: {e}", item.feed_url),
                            );
                        }
                    },
                },
                Err(e) => {
                    return OutboxOutcome::client_retry(
                        &e,
                        format!(
                            "解析订阅 {} 是否已存在失败（保留队项，下轮重试）: {e}",
                            item.feed_url
                        ),
                    );
                }
            }
        }
    };

    // 阶段二：锁内推进阶段 + 绑定本地 feed + 重读最新目标（回写边界，代际复核）
    //
    // B1-R2（复审 P2）：计划快照里的 desired_* 可能在 quick_add 网络窗口内过时
    // ——record_feed_edit 对 remote_id=None 的 subscribe 行经
    // `update_pending_subscribe_desired` **原地**更新同一行（同 id）。因此绑定的
    // 同一 DB 临界区内重读当前行，挂载/确认以重读结果为准；行被替换/删除/动作
    // 改变则安全跳过（不得继续旧目标，也不得确认）。
    let generation = session.generation;
    let binding_item = item.clone();
    let binding_key = key.to_owned();
    let bound = crate::state::database_work(db.clone(), move |conn| {
        let _writer = writer_guard(conn)?;
        Ok((|| {
            let item = &binding_item;
            let key = binding_key.as_str();
            if SyncSession::ensure_generation(conn, generation).is_err() {
                log::warn!("sync: quick_add 响应返回时账号代际已变更，丢弃订阅推进");
                return Err(OutboxOutcome::Skipped);
            }
            if item.stage == outbox::STAGE_PENDING {
                match outbox::advance_subscribe_stage(conn, item.id, generation, rid) {
                    Ok(true) => {}
                    Ok(false) => {
                        match outbox::adopt_remote_id_for_pending(
                            conn,
                            key,
                            generation,
                            &item.feed_url,
                            rid,
                        ) {
                            Ok(true) => log::info!(
                                "sync: 订阅 {} 行已被替换，远端已建 id {rid} 已结转替代行",
                                item.feed_url
                            ),
                            Ok(false) => log::warn!(
                            "sync: 订阅 {} 行已被替换且无替代行可结转远端 id {rid}（无本地残留）",
                            item.feed_url
                        ),
                            Err(e) => log::warn!("sync: 接管远端已建订阅 id 失败: {e}"),
                        }
                        return Err(OutboxOutcome::Skipped);
                    }
                    Err(e) => {
                        return Err(OutboxOutcome::Retry(format!(
                            "订阅 {} 阶段推进失败: {e}",
                            item.feed_url
                        )))
                    }
                }
            }
            match feeds::find_by_url_norm(conn, &item.feed_url) {
                Ok(Some(local_feed)) if local_feed.active => {
                    if local_feed.remote_id != Some(rid) {
                        if let Err(e) = feeds::bind_remote(
                            conn,
                            local_feed.id,
                            Some(rid),
                            local_feed.lifecycle_version,
                        ) {
                            return Err(OutboxOutcome::Retry(format!(
                                "绑定本地订阅 {} 失败（队项保留，重启重试不重复 quick_add）: {e}",
                                item.feed_url
                            )));
                        }
                    }
                }
                Ok(_) => {
                    let carried = (|| -> AppResult<bool> {
                        let tx = write_transaction(conn)?;
                        let queued = outbox::enqueue_unsubscribe(
                            &tx,
                            generation,
                            key,
                            &item.feed_url,
                            Some(rid),
                            None,
                        )?;
                        tx.commit()?;
                        Ok(queued)
                    })();
                    match carried {
                        Ok(queued) => log::warn!(
                        "sync: 订阅 {} 本地已删除，远端已建 id {rid} 结转退订（queued={queued}）",
                        item.feed_url
                    ),
                        Err(e) => log::warn!("sync: 结转退订意图失败（远端 id {rid}）: {e}"),
                    }
                    return Err(OutboxOutcome::Skipped);
                }
                Err(e) => {
                    return Err(OutboxOutcome::Retry(format!(
                        "查询本地订阅 {} 失败: {e}",
                        item.feed_url
                    )))
                }
            }
            // 与绑定同一临界区重读：此后发送的目标即「发送时最新」（标题/分类/旧
            // label 三字段都参与确认——B2-3 起挂载也带 r= 移除旧 label）。
            match conn
                .query_row(
                    "SELECT desired_title, desired_folder, prev_folder FROM subscription_outbox
                  WHERE id = ?1 AND account_generation = ?2 AND action = 'subscribe'
                    AND status = 'pending'",
                    rusqlite::params![item.id, generation],
                    |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, Option<String>>(2)?,
                        ))
                    },
                )
                .optional()
            {
                Ok(Some(fresh)) => Ok(fresh),
                Ok(None) => {
                    log::warn!(
                    "sync: 订阅 {} 行已被替换/删除/动作改变，本轮不发送、不确认（由新意图接管）",
                    item.feed_url
                );
                    Err(OutboxOutcome::Skipped)
                }
                Err(e) => Err(OutboxOutcome::Retry(format!(
                    "重读订阅行 {} 失败: {e}",
                    item.feed_url
                ))),
            }
        })())
    })
    .await;
    let (fresh_title, fresh_folder, fresh_prev) = match bound {
        Ok(Ok(fresh)) => fresh,
        Ok(Err(outcome)) => return outcome,
        Err(error) => return OutboxOutcome::Retry(format!("订阅绑定数据库工作失败: {error}")),
    };

    // 阶段三：目标标题/分类补挂（绑定完成后的最后一步；失败则保留队项，
    // 下轮只重试挂载——阶段已是 remote_created，不会重复 quick_add）。
    // `prev`（旧 label）只在有目标分类时发送：分类改名/移动在 remote_created
    // 窗口留下的旧 label 由它移除（greader 客户端对 a==r 自行抑制）。
    if fresh_title.is_some() || fresh_folder.is_some() {
        match session
            .client
            .edit_subscription(
                rid,
                fresh_title.as_deref(),
                fresh_folder.as_deref(),
                fresh_prev.as_deref(),
            )
            .await
        {
            Ok(()) => OutboxOutcome::ConfirmedSubscribe(fresh_title, fresh_folder, fresh_prev),
            Err(e) => OutboxOutcome::client_retry(
                &e,
                format!("订阅 {} 挂载目标（标题/分类）失败: {e}", item.feed_url),
            ),
        }
    } else {
        OutboxOutcome::ConfirmedSubscribe(fresh_title, fresh_folder, fresh_prev)
    }
}

/// edit 项：改名 `t` + 移动 `a`/`r`（旧 label 移除）。
async fn exec_edit_item(session: &SyncSession, item: &outbox::OutboxItem) -> OutboxOutcome {
    let Some(rid) = item.remote_id else {
        return OutboxOutcome::Retry(format!(
            "编辑订阅 {} 缺远端绑定，保留队项待绑定回填",
            item.feed_url
        ));
    };
    match session
        .client
        .edit_subscription(
            rid,
            item.desired_title.as_deref(),
            item.desired_folder.as_deref(),
            item.prev_folder.as_deref(),
        )
        .await
    {
        Ok(()) => OutboxOutcome::Confirmed,
        Err(e) => {
            OutboxOutcome::client_retry(&e, format!("订阅编辑 {} 推送失败: {e}", item.feed_url))
        }
    }
}

/// unsubscribe 项：远端退订（2xx-strict）。
///
/// ## 入队时已知远端目标（`remote_id` 非空）
/// 直接 `ac=unsubscribe s=feed/<id>`（含响应在途 adopt 结转的 id）。2xx 才确认，
/// 失败保留队项重试。
///
/// ## 远端目标未知（`remote_id IS NULL`）的恢复规则（B2-R1 P2 / B2-R2 复审 P2）
/// 这类行只在删除时同账号同 URL 仍有 pending 队项（可能已发出的 quick_add）时
/// 写入——远端可能已经存在这次创建，但 id 在响应丢失/换代/重启后拿不到
/// （`adopt_remote_id_for_pending` 只覆盖「响应在本地、同 key 同代际」的窗口）。
/// 真实服务端对重复 URL 一律拒绝（FreshRSS 200+numResults=0、Miniflux 500），
/// 「幂等 quick_add-by-URL 解析」在恢复路径上不成立——B1 起解析与发现共用
/// **一次订阅列表读取**：
/// 1. **解析**：列表里同 URL 的第一个 id 即已验证目标；成功后**立即持久化**
///    （`advance_unsubscribe_resolution` → `resolved_remote_id`，按
///    account_key+generation 严格限定作用域），重启/换代/换号后的重试直接采用。
/// 2. **发现**：同一次列表读取收集同 URL 的其它 id。列表读失败 = 重复目标发现
///    未完成 → `Retry` 保留队项，**本轮零发送**；列表读成功但无同 URL id =
///    远端没有可退订目标 → 意图已满足，直接 `Confirmed`。
///
/// 发送对象 = 持久化解析目标 ∪ 列表同 URL id，全部真实 2xx（目标已不存在按
/// 400/404 = 已满足，见 `GReaderClient::unsubscribe`）才 `Confirmed`。
async fn exec_unsubscribe_item(
    db: &Arc<Mutex<Connection>>,
    session: &SyncSession,
    item: &outbox::OutboxItem,
) -> OutboxOutcome {
    let Some(known) = item.remote_id else {
        return exec_unsubscribe_recovery(db, session, item).await;
    };
    match session.client.unsubscribe(known).await {
        Ok(()) => OutboxOutcome::Confirmed,
        Err(e) => OutboxOutcome::client_retry(
            &e,
            format!("退订 {}（远端 id {known}）推送失败: {e}", item.feed_url),
        ),
    }
}

/// 未知远端目标的退订恢复（见 [`exec_unsubscribe_item`] 的恢复规则）。
///
/// B1（F2）：解析与发现共用**一次**订阅列表读取——真实服务端对重复 URL 一律
/// 拒绝，「幂等 quick_add-by-URL 解析」不再成立，列表是唯一可靠证据源：
/// - 列表读失败 = 重复目标发现未完成 → 保留队项重试，本轮零发送；
/// - 列表读成功且无同 URL id → 远端没有可退订目标 = 意图已满足，直接确认；
/// - 已持久化的解析目标仍参与退订（它在远端消失 = 400/404 = 已满足，由客户端
///   2xx-strict 容错吸收），不得因它缺席而永久 Retry。
async fn exec_unsubscribe_recovery(
    db: &Arc<Mutex<Connection>>,
    session: &SyncSession,
    item: &outbox::OutboxItem,
) -> OutboxOutcome {
    let subs = match session.client.subscriptions().await {
        Ok(v) => v,
        Err(e) => {
            return OutboxOutcome::client_retry(
                &e,
                format!(
                    "退订 {} 列远端订阅失败: 重复目标发现未完成，保留队项（下轮重试）: {e}",
                    item.feed_url
                ),
            );
        }
    };
    let norm = normalize_url(&item.feed_url);
    let mut targets: Vec<i64> = Vec::new();
    for s in subs.iter().filter(|s| normalize_url(&s.url) == norm) {
        if let Some(id) = greader::parse_feed_numeric_id(&s.id) {
            if !targets.contains(&id) {
                targets.push(id);
            }
        }
    }
    if item.resolved_remote_id.is_none() {
        if let Some(&first) = targets.first() {
            let generation = session.generation;
            let resolved_item = item.clone();
            let stored = crate::state::database_work(db.clone(), move |conn| {
                let _writer = writer_guard(conn)?;
                Ok((|| {
                    let item = &resolved_item;
                    if SyncSession::ensure_generation(conn, generation).is_err() {
                        log::warn!(
                            "sync: 退订 {} 解析响应返回时账号代际已变更，丢弃本轮（不写库不发送）",
                            item.feed_url
                        );
                        return Err(OutboxOutcome::Skipped);
                    }
                    match outbox::advance_unsubscribe_resolution(conn, item.id, generation, first) {
                        Ok(true) => Ok(true),
                        Ok(false) => {
                            match outbox::adopt_remote_id_for_pending(
                                conn,
                                &item.account_key,
                                generation,
                                &item.feed_url,
                                first,
                            ) {
                                Ok(true) => log::info!(
                                    "sync: 退订 {} 行已被替换，远端已解析 id {first} 已结转替代行",
                                    item.feed_url
                                ),
                                Ok(false) => log::warn!(
                                    "sync: 退订 {} 行已被替换且无替代行可结转远端 id {first}",
                                    item.feed_url
                                ),
                                Err(e) => log::warn!("sync: 退订解析目标结转替代行失败: {e}"),
                            }
                            Ok(false)
                        }
                        Err(e) => Err(OutboxOutcome::Retry(format!(
                            "退订 {} 解析目标落库失败（保留队项，不发送半套退订）: {e}",
                            item.feed_url
                        ))),
                    }
                })())
            })
            .await;
            let stored = match stored {
                Ok(Ok(stored)) => stored,
                Ok(Err(outcome)) => return outcome,
                Err(error) => {
                    return OutboxOutcome::Retry(format!("退订解析数据库工作失败: {error}"))
                }
            };
            if !stored {
                return OutboxOutcome::Skipped;
            }
        }
    }
    // 已持久化的解析目标也参与退订：它在远端消失 = 400/404 = 意图已满足
    //（由 `GReaderClient::unsubscribe` 的 2xx-strict 容错吸收），不得永久 Retry。
    if let Some(v) = item.resolved_remote_id {
        if !targets.contains(&v) {
            targets.push(v);
        }
    }
    if targets.is_empty() {
        // 成功读取的列表不含同 URL 订阅：远端没有可退订目标 = 意图已满足。
        return OutboxOutcome::Confirmed;
    }

    for rid in targets {
        match session.client.unsubscribe(rid).await {
            Ok(()) => {}
            Err(e) => {
                return OutboxOutcome::client_retry(
                    &e,
                    format!("退订 {}（远端 id {rid}）推送失败: {e}", item.feed_url),
                );
            }
        }
    }
    OutboxOutcome::Confirmed
}

/// 命令层一次性推送订阅 outbox（本地已入队；执行失败发布活动终态，
/// 队列保留，下一轮同步自动重试；会话构建失败由 [`record_outbox_session_block`]
/// 落账，A-P2-6）。命令返回不阻塞在网络上太久：与旧 `edit_remote_subscription`
/// 的调用成本同量级（都需构建一次会话/登录）。
///
/// B3：无论本轮是否发出请求，结束都广播一次订阅写回状态（`subscription-
/// outbox-changed`）——「入队刚发生而会话构建失败（离线/认证失败）」时，事件
/// 是 UI 看到「等待 N 项」的即时通道；执行器内的确认/失败路径已各自通知，
/// 重复载荷由 notify 单点同值去重（W2 复审 P3-2）：入队可见性由第一次发射
/// 保障，同值不重发。未配置同步时 notify 内部静默。
pub async fn try_push_subscription_outbox(db: &Arc<Mutex<Connection>>, http: &reqwest::Client) {
    let _ = push_subscription_changes(db, http).await;
}

pub async fn push_subscription_changes(
    db: &Arc<Mutex<Connection>>,
    http: &reqwest::Client,
) -> AppResult<SyncReport> {
    let runtime = runtime::for_db(db);
    let db = db.clone();
    let http = http.clone();
    runtime
        .run("subscriptions", async move {
            let result = push_subscription_changes_inner(&db, &http).await;
            notify_subscription_outbox_changed(&db).await;
            result
        })
        .await
}

async fn push_subscription_changes_inner(
    db: &Arc<Mutex<Connection>>,
    http: &reqwest::Client,
) -> AppResult<SyncReport> {
    runtime::check_generation(db).await?;
    let lease = match acquire_session(db, http).await {
        Ok(lease) => lease,
        // A-P2-6：构建失败不再静默吞掉——对齐推送侧 TASK-124 的 record_push_block：
        // 认证/端点/网络失败为当前账号 pending 行落账（attempts/last_error + 事件），
        // UI 摘要卡才能解释「为什么一直等待」。未配置（无归属身份）与代际失配
        // （旧会话作废，OPT-006）不落账。
        Err(ClientBuildFailure::Failed {
            err,
            endpoint,
            username,
        }) => {
            record_outbox_session_block(db, &err, &endpoint, &username).await;
            return Err(err);
        }
        Err(ClientBuildFailure::NotConfigured) => {
            return Err(crate::error::AppError::new(
                "notConnected",
                "未配置同步服务",
            ))
        }
        Err(ClientBuildFailure::Stale) => return Err(SyncSession::stale_error()),
        Err(ClientBuildFailure::CorruptGeneration(e)) => {
            log::warn!("sync: 订阅写回即时推送因同步代际损坏中止: {e}");
            return Err(e);
        }
    };
    runtime::accept_generation(lease.session.generation)?;
    let mut report = SyncReport::default();
    push_subscription_outbox(db, &lease.session, &mut report, None).await;
    // W3-1：401/认证类失败回落（命中缓存会话才触发；只重试一次）。
    if lease.from_cache && report_has_auth_failure(&report) {
        if let Some(fresh) = reauth_after_auth_failure(db, http, &lease).await {
            runtime::accept_generation(fresh.generation)?;
            let mut retry_report = SyncReport::default();
            push_subscription_outbox(db, &fresh, &mut retry_report, None).await;
            retry_report.preserve_changes_from(&report);
            report = retry_report;
        }
    }
    Ok(report)
}

/// 订阅 outbox 的会话构建失败落账（A-P2-6；对齐 push.rs record_push_block 的
/// TASK-124 模式）：有凭据但认证/端点/网络失败时，当前账号的全部 pending 队项
/// 累计一次失败尝试并记录摘要，确有标记行时广播 `subscription-outbox-changed`
/// ——「等待 N 项」必须能解释原因，而不是永远停在等待。
/// 摘要携带失败会话的端点/用户名（W2 复审 P3-4）：换号竞态下落账按当前账号
/// key，标注失败会话身份便于人工辨认归属偏差；快照身份未知（解密失败）不伪造。
/// 未配置（无账号身份可归属）与读取失败跳过；落账只做 DB 标记，事件在锁外发。
pub(super) async fn record_outbox_session_block(
    db: &Arc<Mutex<Connection>>,
    err: &crate::error::AppError,
    session_endpoint: &str,
    session_username: &str,
) {
    let summary = outbox_block_summary(err, session_endpoint, session_username);
    log::warn!("sync: 订阅写回被阻塞（会话构建失败）: {summary}");
    let marked = crate::state::database_work(db.clone(), move |conn| {
        let _writer = writer_guard(conn)?;
        match super::current_account(conn) {
            Ok(Some(ctx)) => Ok(outbox::mark_session_blocked(conn, &ctx.key, &summary)?),
            Ok(None) => Ok(0),
            Err(e) => {
                log::warn!("sync: 订阅 outbox 落账读取账号身份失败: {e}");
                Err(e)
            }
        }
    })
    .await;
    match marked {
        Ok(n) if n > 0 => notify_subscription_outbox_changed(db).await,
        Ok(_) => {}
        Err(e) => {
            log::warn!("sync: 订阅 outbox 阻塞标记落库失败: {e}");
            emit_sync_error(&format!("订阅写回阻塞标记落库失败：{e}"));
        }
    }
}

/// 会话构建失败的落账摘要单点（W2 复审 P3-1/P3-4）。
/// 判定复用 push.rs `is_auth_block` 单点——**code=auth 之外还必须认
/// ClientLogin 文案**：GReader 凭据错误经 ClientLogin 报出，错误 code 实为
/// network（判据依据与锁定测试见 `is_auth_block` 文档），只判 code 会把
/// GReader 认证失败标成「网络/端点失败」。
/// `session_*` 是失败会话的凭据快照（见 `ClientBuildFailure::Failed`）；
/// 两者皆空（解密失败、身份未知）时不伪造标注。
fn outbox_block_summary(
    err: &crate::error::AppError,
    session_endpoint: &str,
    session_username: &str,
) -> String {
    let msg = err.message.trim();
    let core = if super::push::is_auth_block(err) {
        format!("订阅写回认证失败：{msg}")
    } else {
        format!("订阅写回被阻塞（网络/端点失败）：{msg}")
    };
    if session_endpoint.is_empty() && session_username.is_empty() {
        core
    } else {
        format!("{core}（失败会话端点 {session_endpoint}，用户 {session_username}）")
    }
}

/// 拉远端分类+订阅，URL 碰撞合并（三段式：锁外拉取 → 锁内合并）
async fn mark_subscription_import_incomplete(
    db: &Arc<Mutex<Connection>>,
    session: &SyncSession,
    account_key: &str,
    report: &mut SyncReport,
) -> AppResult<()> {
    let generation = session.generation;
    let account_key = account_key.to_owned();
    let marked = crate::state::database_work(db.clone(), move |conn| {
        let _writer = writer_guard(conn)?;
        SyncSession::ensure_generation(conn, generation)?;
        Ok(sync_state::mark_binding_incomplete(conn, &account_key)
            .map_err(crate::error::AppError::from))
    })
    .await?;
    if let Err(error) = marked {
        record_pull_apply_failure(error, report, |error| {
            format!("写入订阅绑定不完整 marker 失败: {error}")
        })?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn insert_remote_feed_bound(
    conn: &mut Connection,
    account_key: &str,
    url: &str,
    site_url: Option<&str>,
    title: &str,
    folder_id: i64,
    remote_id: i64,
) -> AppResult<Option<(i64, i64)>> {
    let tx = write_transaction(conn)?;
    let norm = normalize_url(url);
    let existed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM feeds WHERE feed_url_norm=?1)",
        [&norm],
        |row| row.get(0),
    )?;
    let result = feeds::upsert_remote_subscription(
        &tx,
        account_key,
        remote_id,
        url,
        title,
        site_url,
        folder_id,
    )?;
    tx.commit()?;
    Ok(result
        .and_then(|res| (!existed && res.created).then_some((res.feed_id, res.lifecycle_version))))
}

#[cfg(test)]
mod discovery_receipt_tests {
    use super::*;

    #[test]
    fn only_successful_first_creation_produces_a_source_receipt() {
        let mut conn = crate::storage::open_in_memory().unwrap();
        let folder = folders::create(&conn, "receipt", ContentLayout::Article).unwrap();
        let (id, version) = insert_remote_feed_bound(
            &mut conn,
            "acc",
            "https://receipt.invalid/new",
            None,
            "new",
            folder,
            10,
        )
        .unwrap()
        .unwrap();
        assert_eq!(version, 1, "first remote binding advances source identity");
        feeds::retire_remote_unsubscribed(&conn, id).unwrap();
        assert!(insert_remote_feed_bound(
            &mut conn,
            "acc",
            "https://receipt.invalid/new",
            None,
            "revived",
            folder,
            10
        )
        .unwrap()
        .is_none());
        conn.execute_batch(
            "CREATE TRIGGER receipt_binding_failure BEFORE INSERT ON feeds
            WHEN NEW.remote_id=11 BEGIN SELECT RAISE(ABORT,'receipt binding failed'); END;",
        )
        .unwrap();
        assert!(insert_remote_feed_bound(
            &mut conn,
            "acc",
            "https://receipt.invalid/failed",
            None,
            "failed",
            folder,
            11
        )
        .is_err());
        let created: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM feeds WHERE feed_url='https://receipt.invalid/failed')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            !created,
            "a failed binding transaction cannot expose a new-source receipt or row"
        );
    }

    #[tokio::test]
    async fn pull_worker_stale_restores_report_before_terminating() {
        let conn = crate::storage::open_in_memory().unwrap();
        let database = Arc::new(Mutex::new(conn));
        let mut report = SyncReport {
            pulled_feeds: 7,
            ..Default::default()
        };
        let result =
            subscription_database_work(&database, &mut report, |_, report| -> AppResult<()> {
                report.pulled_feeds += 1;
                Err(SyncSession::stale_error())
            })
            .await;
        assert_eq!(result.unwrap().unwrap_err().code, "staleSession");
        assert_eq!(report.pulled_feeds, 8);
        assert!(report.errors.is_empty());
    }
}

fn prune_historical_unbound_remote_orphans(
    conn: &Connection,
    remote_urls: &[String],
    report: &mut SyncReport,
) -> bool {
    let remote: HashSet<String> = remote_urls.iter().map(|url| normalize_url(url)).collect();
    let candidates = match feeds::unbound_remote_feeds(conn) {
        Ok(v) => v,
        Err(e) => {
            report.errors.push(format!(
                "历史未绑定远端源清理：读取候选失败（fail-closed）: {e}"
            ));
            return false;
        }
    };
    for feed in candidates {
        if remote.contains(&feed.feed_url_norm) {
            continue;
        }
        if let Err(e) = feeds::retire_remote_unsubscribed(conn, feed.id) {
            report
                .errors
                .push(format!("历史未绑定远端源 {} 清理失败: {e}", feed.feed_url));
            return false;
        }
    }
    true
}

pub(super) async fn pull_feeds(
    db: &Arc<Mutex<Connection>>,
    session: &SyncSession,
    report: &mut SyncReport,
) -> AppResult<()> {
    let generation = session.generation;
    // OPT-006：发起拉取前先复核代际——账号已切换时不向新服务端发旧请求。
    if !session_is_current(db, session).await {
        return Err(SyncSession::stale_error());
    }
    let account_key = {
        match crate::state::database_work(db.clone(), move |conn| {
            SyncSession::ensure_generation(conn, generation)?;
            Ok(super::current_account(conn))
        })
        .await?
        {
            Ok(Some(ctx)) => ctx.key,
            Ok(None) => {
                report
                    .errors
                    .push("订阅拉取：当前无同步账号身份，本轮跳过（fail-closed）".into());
                return Ok(());
            }
            Err(e) => {
                record_pull_apply_failure(e, report, |e| {
                    format!("订阅拉取：读取同步账号身份失败，本轮跳过（fail-closed）: {e}")
                })?;
                return Ok(());
            }
        }
    };
    // Google Reader：subscription/list 同时含订阅 + 分类（categories 里的 label/folder）。
    // tag/list 提供独立分类（含空分类）。分类映射用 tag/list 的 label。
    let (remote_tags, remote_subs) =
        match tokio::join!(session.client.tags(), session.client.subscriptions()) {
            (Ok(t), Ok(s)) => (t, s),
            (Err(e), _) | (_, Err(e)) => {
                report.push_client_error(&e, format!("拉取订阅失败: {e}"));
                mark_subscription_import_incomplete(db, session, &account_key, report).await?;
                return Ok(());
            }
        };

    let mut import_incomplete = false;
    let mut subscriptions_exhausted = true;

    // 锁内：分类按 label 匹配本地 folder，不存在则创建。
    // Google Reader 分类没有数字 id，用 label 名做键（与 Miniflux 的 category id 不同）。
    // 本地 folder 的 remote_id 存「分类在远端无数字 id」，此处用 label 名作为稳定键——
    // 简单起见：按 label 名 upsert 本地 folder，不维护 remote_id（分类碰撞用名字）。
    let folder_key = account_key.clone();
    let imported =
        subscription_database_work(db, report, move |conn, report| -> AppResult<Option<bool>> {
        let account_key = folder_key;
        let writer = writer_guard(conn)?;
        SyncSession::ensure_generation(conn, generation)?;
        let remote_labels: Vec<String> = remote_tags
            .iter()
            .filter_map(|t| greader::category_name(&t.id, t.label.as_deref(), t.r#type.as_deref()))
            .collect();
        let active = match active_folder_tombstones(conn, &account_key, &remote_labels) {
            Ok(v) => v,
            Err(e) => {
                report.errors.push(format!(
                    "分类墓碑读取/回收失败，本轮跳过分类与订阅导入（fail-closed，保留原值待重试）: {e}"
                ));
                if let Err(mark_err) = sync_state::mark_binding_incomplete(conn, &account_key) {
                    report.errors.push(format!(
                        "分类墓碑失败后写入绑定不完整 marker 失败: {mark_err}"
                    ));
                }
                return Ok(None);
            }
        };
        drop(writer);
        for label in &remote_labels {
            let _writer = writer_guard(conn)?;
            SyncSession::ensure_generation(conn, generation)?;
            if active.iter().any(|t| t == label) {
                continue;
            }
            let existing = match folders::find_by_name(conn, label) {
                Ok(v) => v,
                Err(e) => {
                    import_incomplete = true;
                    report
                        .errors
                        .push(format!("读取远端分类「{label}」对应本地目录失败: {e}"));
                    continue;
                }
            };
            if existing.is_none() {
                if let Err(e) = folders::create_with_origin(
                    conn,
                    label,
                    ContentLayout::Article,
                    EntityOrigin::Remote,
                    None,
                ) {
                    import_incomplete = true;
                    report
                        .errors
                        .push(format!("建远端分类「{label}」失败: {e}"));
                }
            }
        }
        Ok(Some(import_incomplete))
    })
    .await??;
    match imported {
        Some(incomplete) => import_incomplete = incomplete,
        None => return Ok(()),
    }

    // 锁内：订阅按 URL 碰撞合并
    let sub_account_key = account_key.clone();
    let imported = subscription_database_work(
        db,
        report,
        move |conn, report| -> AppResult<Option<(bool, bool, Vec<greader::Subscription>)>> {
            let writer = writer_guard(conn)?;
            SyncSession::ensure_generation(conn, generation)?;
            let remote_urls: Vec<String> = remote_subs.iter().map(|rf| rf.url.clone()).collect();
            let tombstones_known = match (|| -> AppResult<()> {
                let mut present_norms: HashSet<String> =
                    remote_urls.iter().map(|u| normalize_url(u)).collect();
                let remote_ids: HashSet<i64> = remote_subs
                    .iter()
                    .filter_map(|rf| greader::parse_feed_numeric_id(&rf.id))
                    .collect();
                for (remote_id, url_norm) in feeds::inactive_remote_bindings(conn)? {
                    if remote_ids.contains(&remote_id) {
                        present_norms.insert(url_norm);
                    }
                }
                tombstones::prune_absent_feeds(
                    conn,
                    &sub_account_key,
                    &present_norms,
                    &remote_ids,
                )?;
                if !sub_account_key.is_empty() {
                    tombstones::prune_absent_feeds(conn, "", &present_norms, &remote_ids)?;
                }
                Ok(())
            })() {
                Ok(()) => true,
                Err(e) => {
                    report.errors.push(format!(
                        "订阅墓碑读取/清理失败，本轮停止订阅导入（保留原值待重试）: {e}"
                    ));
                    false
                }
            };
            if !tombstones_known {
                import_incomplete = true;
                subscriptions_exhausted = false;
            }
            drop(writer);
            for rf in &remote_subs {
                let _writer = writer_guard(conn)?;
                SyncSession::ensure_generation(conn, generation)?;
                if import_incomplete || !tombstones_known {
                    subscriptions_exhausted = false;
                    break;
                }
                let url_norm = normalize_url(&rf.url);
                let remote_feed_id_opt = greader::parse_feed_numeric_id(&rf.id);
                let is_tombstoned = match tombstones::contains_feed(
                    conn,
                    &sub_account_key,
                    &url_norm,
                    remote_feed_id_opt,
                )
                .and_then(|found| {
                    if found || sub_account_key.is_empty() {
                        Ok(found)
                    } else {
                        tombstones::contains_feed(conn, "", &url_norm, remote_feed_id_opt)
                    }
                }) {
                    Ok(v) => v,
                    Err(e) => {
                        import_incomplete = true;
                        subscriptions_exhausted = false;
                        report.errors.push(format!(
                            "订阅墓碑读取失败，本轮停止订阅导入（保留原值待重试）: {e}"
                        ));
                        break;
                    }
                };
                if is_tombstoned {
                    continue;
                }
                let Some(remote_feed_id) = remote_feed_id_opt else {
                    import_incomplete = true;
                    report.errors.push(format!(
                        "远端订阅 {} 缺少可绑定的数字 feed id（保留原值待重试）",
                        rf.url
                    ));
                    continue;
                };
                let remote_folder_label = rf.categories.iter().find_map(|c| {
                    greader::category_name(&c.id, c.label.as_deref(), c.r#type.as_deref())
                });
                let folder_id: i64 = match remote_folder_label.as_deref() {
                    Some(label) => match folders::find_by_name(conn, label) {
                        Ok(Some(folder)) => folder.id,
                        Ok(None) => match folders::ensure_uncategorized(conn, EntityOrigin::Remote)
                        {
                            Ok(fid) => fid,
                            Err(e) => {
                                import_incomplete = true;
                                report
                                    .errors
                                    .push(format!("订阅 {} 建目录失败: {e}", rf.url));
                                continue;
                            }
                        },
                        Err(e) => {
                            import_incomplete = true;
                            report
                                .errors
                                .push(format!("订阅 {} 本地目录读取失败: {e}", rf.url));
                            continue;
                        }
                    },
                    None => match folders::ensure_uncategorized(conn, EntityOrigin::Remote) {
                        Ok(fid) => fid,
                        Err(e) => {
                            import_incomplete = true;
                            report
                                .errors
                                .push(format!("订阅 {} 建目录失败: {e}", rf.url));
                            continue;
                        }
                    },
                };
                let existed: bool = conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM feeds WHERE remote_id=?1 OR feed_url_norm=?2)",
                        rusqlite::params![remote_feed_id, url_norm],
                        |r| r.get(0),
                    )
                    .unwrap_or(false);
                match feeds::upsert_remote_subscription(
                    conn,
                    &sub_account_key,
                    remote_feed_id,
                    &rf.url,
                    &rf.title,
                    rf.html_url.as_deref(),
                    folder_id,
                ) {
                    Ok(Some(res)) => {
                        if res.created {
                            report.pulled_feeds += 1;
                            if !existed {
                                report
                                    .discovered_sources
                                    .entry(res.feed_id)
                                    .or_insert(res.lifecycle_version);
                            }
                        } else {
                            report.feeds_data_changed |= res.changed;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        import_incomplete = true;
                        report.errors.push(format!(
                            "订阅 {} 身份匹配/绑定更新失败（保留原值待重试）: {e}",
                            rf.url
                        ));
                        continue;
                    }
                }
            }
            let _writer = writer_guard(conn)?;
            SyncSession::ensure_generation(conn, generation)?;
            if !prune_historical_unbound_remote_orphans(conn, &remote_urls, report) {
                import_incomplete = true;
            }
            Ok(Some((
                import_incomplete,
                subscriptions_exhausted,
                remote_subs,
            )))
        },
    )
    .await??;
    let remote_subs = match imported {
        Some((incomplete, exhausted, subscriptions)) => {
            import_incomplete = incomplete;
            subscriptions_exhausted = exhausted;
            subscriptions
        }
        None => return Ok(()),
    };

    if import_incomplete || !subscriptions_exhausted {
        mark_subscription_import_incomplete(db, session, &account_key, report).await?;
        return Ok(());
    }

    // ============================================================
    // P3-11（TASK-074，DEC-req104-p3-11-remote-unsub-20260920）：
    // 远端退订 → 本地同步删除。此前 pull_feeds 只做 upsert、没有删除分支，
    // 远端退掉的订阅在本地永久残留（文章与未读计数与远端长期不一致）。
    //
    // 边界（owner 裁决的逐条落地）：
    // ① 只删「服务端来源」的源：origin='remote' 且 remote_id IS NOT NULL。
    //    本地直连添加（origin='local'）与未绑定源一律保留——即使用户在服务端
    //    退掉了曾经 URL 碰撞绑定的本地源，也不动本地数据（这是最容易丢数据的
    //    方向，故从保守侧处理）。
    // ② 已绑定源只按明确的远端 ID 判断退订，URL 改变不代表订阅消失。
    // ③ **不写 feed_tombstone**：墓碑的语义是「用户本地删除、不许复活」。这里
    //    是跟随远端事实删除；若用户在服务端重新订阅，下一轮 pull 应当把源正常
    //    建回来。写墓碑反而会让它在服务端重新出现时被永久跳过。
    // ④ pending 保护：队列里还有未推送的该 URL 变更时不删——本地动作尚未回传，
    //    不能被远端旧快照抢先抹掉。保护集合按**当前账号**读取（异账号暂停意图
    //    不参与本账号快照），读取失败 fail-closed 跳过本轮删除
    //    （见 [`pending_protected_feed_ids`]，B1-R3 复审 P2-3 / P3-4）。
    // ============================================================
    let delete_key = account_key.clone();
    let deleted =
        subscription_database_work(db, report, move |conn, report| -> AppResult<Option<bool>> {
            let account_key = delete_key;
            let writer = writer_guard(conn)?;
            SyncSession::ensure_generation(conn, generation)?;
            let remote_id_set: HashSet<i64> = remote_subs
                .iter()
                .filter_map(|rf| greader::parse_feed_numeric_id(&rf.id))
                .collect();
            let candidates: Vec<(i64, String, i64)> = match feeds::list_active_remote_origin(conn) {
                Ok(list) => list
                    .into_iter()
                    .filter_map(|f| f.remote_id.map(|rid| (f.id, f.feed_url, rid)))
                    .collect(),
                Err(e) => {
                    import_incomplete = true;
                    report
                        .errors
                        .push(format!("远端退订对账：读取候选源失败，本轮跳过删除: {e}"));
                    Vec::new()
                }
            };
            let account_key = match super::current_account(conn) {
                Ok(Some(ctx)) => ctx.key,
                Ok(None) => {
                    report.errors.push(
                        "远端退订对账：当前无同步账号身份，本轮跳过删除（fail-closed）".into(),
                    );
                    if let Err(mark_err) = sync_state::mark_binding_incomplete(conn, &account_key) {
                        report
                            .errors
                            .push(format!("写入绑定不完整 marker 失败: {mark_err}"));
                    }
                    return Ok(None);
                }
                Err(e) => {
                    report.errors.push(format!(
                        "远端退订对账：读取同步账号身份失败，本轮跳过删除（fail-closed）: {e}"
                    ));
                    if let Err(mark_err) = sync_state::mark_binding_incomplete(conn, &account_key) {
                        report
                            .errors
                            .push(format!("写入绑定不完整 marker 失败: {mark_err}"));
                    }
                    return Ok(None);
                }
            };
            let pending_feed_ids = match pending_protected_feed_ids(conn, &account_key) {
                Ok(v) => v,
                Err(e) => {
                    report.errors.push(format!(
                    "远端退订对账：读取本地未推送保护集合失败，本轮跳过删除（fail-closed）: {e}"
                ));
                    if let Err(mark_err) = sync_state::mark_binding_incomplete(conn, &account_key) {
                        report
                            .errors
                            .push(format!("写入绑定不完整 marker 失败: {mark_err}"));
                    }
                    return Ok(None);
                }
            };
            drop(writer);
            for (feed_id, feed_url, remote_id) in candidates {
                let _writer = writer_guard(conn)?;
                SyncSession::ensure_generation(conn, generation)?;
                if remote_id_set.contains(&remote_id) {
                    continue;
                }
                let now_protected = match pending_protected_feed_ids(conn, &account_key) {
                    Ok(ids) => ids.contains(&feed_id),
                    Err(error) => {
                        import_incomplete = true;
                        report.errors.push(format!(
                        "远端已退订、读取本地源 {feed_url} 的未推送保护失败，本轮保留该源: {error}"
                    ));
                        continue;
                    }
                };
                if pending_feed_ids.contains(&feed_id) || now_protected {
                    continue;
                }
                match feeds::retire_remote_unsubscribed(conn, feed_id) {
                    Ok(()) => {
                        report.removed_feeds += 1;
                        log::info!(
                            "pull_feeds: removed locally-deleted remote subscription {feed_url}"
                        );
                    }
                    Err(e) => {
                        import_incomplete = true;
                        report
                            .errors
                            .push(format!("远端已退订、删除本地源 {feed_url} 失败: {e}"));
                    }
                }
            }
            Ok(Some(import_incomplete))
        })
        .await??;
    match deleted {
        Some(incomplete) => import_incomplete = incomplete,
        None => return Ok(()),
    }

    subscription_database_work(db, report, move |conn, report| -> AppResult<()> {
        let _writer = writer_guard(conn)?;
        SyncSession::ensure_generation(conn, generation)?;
        let should_mark = import_incomplete || !subscriptions_exhausted;
        let marker = if should_mark {
            sync_state::mark_binding_incomplete(conn, &account_key)
        } else {
            sync_state::clear_binding_incomplete(conn, &account_key)
        };
        if let Err(e) = marker {
            report.errors.push(format!(
                "写入账号绑定完整性标记失败（{}）: {e}",
                if should_mark {
                    "incomplete"
                } else {
                    "complete"
                }
            ));
        }
        Ok(())
    })
    .await??;
    Ok(())
}

fn active_folder_tombstones(
    conn: &Connection,
    account_key: &str,
    remote_labels: &[String],
) -> AppResult<Vec<String>> {
    let present: HashSet<String> = remote_labels.iter().cloned().collect();
    tombstones::prune_absent(conn, account_key, "folder", &present)?;
    let mut out: Vec<String> = tombstones::list(conn, account_key)?
        .into_iter()
        .filter(|t| t.entity_kind == "folder")
        .map(|t| t.entity_key)
        .collect();
    if !account_key.is_empty() {
        for t in tombstones::list(conn, "")? {
            if t.entity_kind == "folder" && !out.contains(&t.entity_key) {
                out.push(t.entity_key);
            }
        }
    }
    Ok(out)
}

fn pending_protected_feed_ids(conn: &Connection, account_key: &str) -> AppResult<HashSet<i64>> {
    let mut pending_feed_ids = sync_state::pending_article_feed_ids(conn)?;
    let pending_urls = outbox::pending_feed_url_norms(conn, account_key)?;
    if !pending_urls.is_empty() {
        for row in conn
            .prepare("SELECT id, feed_url_norm FROM feeds")?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        {
            let (id, norm) = row?;
            if pending_urls.contains(&norm) {
                pending_feed_ids.insert(id);
            }
        }
    }
    Ok(pending_feed_ids)
}

/* ============================================================
W2 复审 P3-1：会话构建失败摘要的判定单测
（行为验证由 CI 执行；本机不可链接）
============================================================ */
#[cfg(test)]
mod outbox_block_summary_tests {
    use super::outbox_block_summary;
    use crate::error::AppError;

    /// 与 push.rs `push_block_summary_distinguishes_auth_from_network` 同形：
    /// GReader 凭据错误经 ClientLogin 报出、错误 code 实为 network——只判
    /// code 会把它标成「网络/端点失败」（判别力：删掉 ClientLogin 判据必红）。
    #[test]
    fn outbox_block_summary_distinguishes_auth_from_network() {
        // Fever：code=auth
        let fever_auth = AppError::new("auth", "Fever 认证失败（api_key 不正确）");
        assert!(outbox_block_summary(&fever_auth, "", "").starts_with("订阅写回认证失败："));

        // GReader：路径存在但凭据被拒（实际文案，code 为 network）
        let greader_401 = AppError::network(
            "ClientLogin → 401 Unauthorized（已定位 API：https://example.com/api/greader.php）",
        );
        assert!(
            outbox_block_summary(&greader_401, "", "").starts_with("订阅写回认证失败："),
            "GReader 凭据错误经 ClientLogin 报出（code=network），必须归入认证失败"
        );

        // 网络/端点失败：不冒充认证失败
        let dns = AppError::network("error sending request for url (https://example.com/)");
        assert!(outbox_block_summary(&dns, "", "").starts_with("订阅写回被阻塞（网络/端点失败）："));

        // 快照会话标注（P3-4）：非空时携带、便于辨认换号竞态下的归属；
        // 空（解密失败、身份未知）不伪造
        let with_session = outbox_block_summary(&dns, "https://a.example/api/greader.php", "alice");
        assert!(with_session.contains("失败会话端点 https://a.example/api/greader.php"));
        assert!(with_session.contains("用户 alice"));
        assert!(!outbox_block_summary(&dns, "", "").contains("失败会话端点"));
    }
}
