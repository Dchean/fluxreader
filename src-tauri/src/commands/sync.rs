//! commands 的 sync 领域子模块（TASK-044 从 commands.rs 按既有章节拆分，纯搬运）。

use crate::error::{AppError, AppResult};
use crate::state::AppState;
pub use crate::storage::repo::outbox::SubscriptionOutboxStats;
pub use crate::storage::repo::sync_state::ExpiredRetryResult;
use crate::storage::{
    now_ms,
    repo::{articles, feeds, folders, outbox, settings, sync_state, tombstones},
    url_norm::normalize_url,
    writer::{write_transaction, writer_guard},
};
// OPT-009 阶段 B：账号身份判定与账号指纹（订阅 outbox）必须共用同一规范化实现。
use crate::sync::normalized_server_root;
use tauri::State;

/* ============================================================
后端同步
============================================================ */

/// 测试连接（轻量）：按协议分派（Google Reader ClientLogin / Fever api_key），
/// 不落库、不做任何同步。用于填表时快速验证连通性。
#[tauri::command]
pub async fn sync_test(
    state: State<'_, AppState>,
    protocol: String,
    endpoint: String,
    username: String,
    password: String,
) -> AppResult<String> {
    let (msg, _, _) =
        crate::sync::test_connection(&protocol, &endpoint, &username, &password, &state.http)
            .await?;
    Ok(msg)
}

/// 保存凭据：先轻量测试（失败不保存），通过后立即落库返回。
/// 首连的重活（拉订阅、同步状态）由前端随后台阶段执行，不阻塞这里。
/// 密码留空且已连接 → 复用已存密码（仅改 Endpoint 的场景）。
/// 换账号检测（OPT-006）：身份 = 协议 + 规范化服务器根 + 用户名。身份变化时
/// 清理旧账号数据（订阅/绑定/队列/旧墓碑）并重置游标与 Fever 历史；同账号仅
/// 更新密码时保留全部本地数据与历史进度，但仍推进代际使旧请求失效。
///
/// OPT-014 R1 失败关闭：
/// - 旧凭据**读取/解密失败**（如密文损坏）→ 整体 Err，不写任何新账号数据
///   （修前 `read_credentials` 吞错成 None，被当「首次连接」跳过换号清理）；
/// - 清理与配置写入在同一事务提交（见 [`commit_account_settings`]），
///   任何一步失败（含密码 DPAPI 加密）整体回滚——旧配置/订阅/队列原样。
/// - 并发保护（OPT-006）：提交前复核「开始验证时捕获的代际」，两次保存并发时
///   迟到的验证不得覆盖较新的保存。
/// - R1：`activate_pending_version`（可选）是配置导入建议的**专用激活信号**；
///   旧调用方不传（None）= 普通保存，不消费任何建议。激活的版本/身份在 HTTP 前
///   与提交事务内两次校验（CAS），不匹配整体拒绝、活动配置保持原样。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSaveResult {
    pub message: String,
    pub first_connect: bool,
    pub unbound_local_feeds: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingConnectionDto {
    pub version: u64,
    pub sync_protocol: Option<String>,
    pub greader_endpoint: Option<String>,
    pub greader_username: Option<String>,
}

impl From<crate::connection_suggestion::PendingSuggestion> for PendingConnectionDto {
    fn from(value: crate::connection_suggestion::PendingSuggestion) -> Self {
        Self {
            version: value.version,
            sync_protocol: value.connection.sync_protocol,
            greader_endpoint: value.connection.greader_endpoint,
            greader_username: value.connection.greader_username,
        }
    }
}

#[tauri::command]
pub async fn sync_save(
    state: State<'_, AppState>,
    protocol: String,
    endpoint: String,
    username: String,
    password: String,
    activate_pending_version: Option<u64>,
) -> AppResult<SyncSaveResult> {
    sync_save_impl(
        &state.db,
        &state.http,
        protocol,
        endpoint,
        username,
        password,
        activate_pending_version,
    )
    .await
}

/// sync_save 的真实实现（命令与集成测试共用同一路径；测试入口见
/// [`sync_save_for_test`]，不是 IPC、webview 不可达）。
async fn sync_save_impl(
    db: &std::sync::Arc<tokio::sync::Mutex<rusqlite::Connection>>,
    http: &reqwest::Client,
    protocol: String,
    endpoint: String,
    username: String,
    password: String,
    activate_pending_version: Option<u64>,
) -> AppResult<SyncSaveResult> {
    // 协议归一：未知值回退 greader（前端下拉只有两个合法项）
    let protocol = if protocol == "fever" {
        "fever"
    } else {
        "greader"
    }
    .to_string();

    // 旧凭据 + 代际读取（同一次持锁；保留 Result）：Err 原样上抛——
    // 不得当未配置/首次连接（R1 P2）。
    let (old, expected_generation) = crate::state::database_work(db.clone(), |conn| {
        Ok((
            crate::sync::read_credentials(conn),
            sync_state::sync_generation(conn).map_err(AppError::from),
        ))
    })
    .await?;
    let expected_generation = expected_generation?;
    // 密码复用 / 身份变化判定 / 首连判定（纯逻辑，模块单测覆盖）
    let mut plan = resolve_save_plan(
        old,
        &protocol,
        &endpoint,
        &username,
        &password,
        expected_generation,
    )?;
    plan.activate_pending = activate_pending_version;

    // R2 ①：显式激活必须凭 **fresh credential**——即使身份与当前完全一致，
    // 也不得复用已保存密码（激活是用户对「导入建议」的明确确认动作）。
    // 放在 HTTP 之前：不满足即拒绝，不发任何请求。
    if plan.activate_pending.is_some() && !plan.password_supplied {
        return Err(AppError::new(
            "validate",
            "激活待确认连接建议必须重新输入密码（不能用已保存的旧密码）",
        ));
    }

    // R1 P2：激活的 HTTP 前校验——携带的版本必须仍指向**当前**建议，且建议内容
    // 与本次保存目标身份一致；不匹配在发任何请求之前拒绝（不信任 UI）。
    if let Some(expected_version) = activate_pending_version {
        let pending = crate::state::database_work(db.clone(), |conn| {
            crate::connection_suggestion::read_pending_suggestion(conn)
        })
        .await?;
        match pending {
            Some(s)
                if s.version == expected_version
                    && suggestion_matches_plan(&s.connection, &plan) => {}
            Some(_) => {
                return Err(AppError::new(
                    "staleActivation",
                    "待确认连接建议已变更（版本或内容不匹配），本次激活已取消，当前连接未改变",
                ));
            }
            None => {
                return Err(AppError::new(
                    "staleActivation",
                    "没有可激活的待确认连接建议（可能已被处理），当前连接未改变",
                ));
            }
        }
    }

    // 测试新凭据（失败不保存不动现状）；用户名随凭据落库（设置页动态显示）
    let (msg, _account, resolved_base) = crate::sync::test_connection(
        &plan.protocol,
        &plan.endpoint,
        &plan.username,
        &plan.password,
        http,
    )
    .await?;

    let old_was_empty = plan.old_was_empty;
    let unbound_local = crate::state::database_work(db.clone(), move |conn| {
        commit_account_settings(
            conn,
            &plan,
            &resolved_base,
            crate::credentials::encrypt_secret,
        )
    })
    .await?;
    // 首连判定：保存前无凭据，且清理后仍有未绑定的本地直连源
    let first_connect = old_was_empty && unbound_local > 0;
    Ok(SyncSaveResult {
        message: msg,
        first_connect,
        unbound_local_feeds: if first_connect {
            usize::try_from(unbound_local).unwrap_or(0)
        } else {
            0
        },
    })
}

/// doc(hidden) 集成测试入口：与 `sync_save` 完全同一实现（本地 mock 服务替代
/// 真实网关）。不是 IPC，webview 不可达。
#[doc(hidden)]
pub async fn sync_save_for_test(
    db: &std::sync::Arc<tokio::sync::Mutex<rusqlite::Connection>>,
    http: &reqwest::Client,
    protocol: &str,
    endpoint: &str,
    username: &str,
    password: &str,
    activate_pending_version: Option<u64>,
) -> AppResult<SyncSaveResult> {
    sync_save_impl(
        db,
        http,
        protocol.to_string(),
        endpoint.to_string(),
        username.to_string(),
        password.to_string(),
        activate_pending_version,
    )
    .await
}

/// sync_save 的凭据规划结果（纯数据，无副作用；协议已归一）。
#[derive(Debug)]
struct SavePlan {
    protocol: String,
    endpoint: String,
    username: String,
    password: String,
    /// 身份变化（协议/规范化服务器根/用户名任一不同）= 换账号：清理旧账号数据
    /// 并重置游标/历史（旧 remote_id 命名空间不再适用）。
    identity_changed: bool,
    /// 同账号仅密码变化：保留本地数据与历史进度，但仍推进代际使旧请求失效。
    password_changed: bool,
    /// 保存前没有任何可用凭据 = 首次连接
    old_was_empty: bool,
    /// 开始验证（读旧凭据）时捕获的代际：提交前复核，防止迟到保存覆盖较新保存。
    expected_generation: i64,
    /// 配置导入建议的专用激活：携带激活时读到的建议版本；提交时与当前建议做
    /// CAS，命中才消费；None = 普通保存（绝不触碰建议）。由 `sync_save_impl`
    /// 在 HTTP 前填入并做预校验。
    activate_pending: Option<u64>,
    /// R2 ①：本次提交是否**显式提供了新密码**（空密码复用旧密码为 false）。
    /// 显式激活（activate_pending 有值）必须为 true——即使身份相同也不得复用
    /// 已保存密码，激活必须凭 fresh credential。
    password_supplied: bool,
}

/// 待确认建议与本次保存目标是否指向同一身份（逐字段比对：建议只提供部分字段时，
/// 只校验已提供的字段）。激活提交与 HTTP 前预校验共用这一判定。
fn suggestion_matches_plan(
    suggestion: &crate::connection_suggestion::ConnectionConfig,
    plan: &SavePlan,
) -> bool {
    let protocol_matches = match suggestion.sync_protocol.as_deref() {
        Some(p) if !p.trim().is_empty() => p.trim() == plan.protocol,
        _ => true,
    };
    let endpoint_matches = match suggestion.greader_endpoint.as_deref() {
        Some(e) if !e.trim().is_empty() => {
            normalized_server_root(e) == normalized_server_root(&plan.endpoint)
        }
        _ => true,
    };
    let username_matches = match suggestion.greader_username.as_deref() {
        Some(u) if !u.trim().is_empty() => u.trim() == plan.username,
        _ => true,
    };
    protocol_matches && endpoint_matches && username_matches
}

/// 旧凭据 → 本次提交计划（OPT-014 R1 纯函数收口；OPT-006 增身份/密码分离）。
///
/// `old` 是 [`crate::sync::read_credentials`] 的原样结果：
/// - `Err` 必须原样上抛——**绝不**当「首次连接」继续写新账号（修前后的
///   吞错路径正是这样跳过换号清理的）；
/// - `Ok(None)` + 空密码 → validate Err（无从复用密码）；
/// - `Ok(Some)` + 空密码 → 复用旧密码；用户名留空回落旧值，显式输入以本次
///   为准（P3[3] 语义保持）。
fn resolve_save_plan(
    old: AppResult<Option<(String, String, String, String)>>,
    protocol: &str,
    endpoint: &str,
    username: &str,
    password: &str,
    expected_generation: i64,
) -> AppResult<SavePlan> {
    let old = old?;
    crate::sync::validate_sync_endpoint_url(endpoint)?;
    let typed_pw = password.trim();
    let (endpoint, username, password) = match (&old, typed_pw.is_empty()) {
        (Some((_old_p, _old_ep, old_user, old_pw)), true) => {
            let typed_user = username.trim();
            (
                endpoint.trim().to_string(),
                if typed_user.is_empty() {
                    old_user.clone()
                } else {
                    typed_user.to_string()
                },
                old_pw.clone(),
            )
        }
        (None, true) => {
            return Err(AppError::new("validate", "请填写密码"));
        }
        _ => (
            endpoint.trim().to_string(),
            username.trim().to_string(),
            typed_pw.to_string(),
        ),
    };
    let (identity_changed, password_changed, old_was_empty) = match &old {
        Some((old_p, old_ep, old_user, old_pw)) => {
            // 身份定义（OPT-006）：协议 + 规范化服务器根 + 用户名。
            // 密码**不属于身份**——同账号换密码保留数据与历史。
            let identity = old_p != protocol
                || normalized_server_root(old_ep) != normalized_server_root(&endpoint)
                || old_user != &username;
            // 二者互斥：身份已变时 "同账号改密码" 不存在（整包按换号处理）。
            (identity, !identity && old_pw != &password, false)
        }
        None => (false, false, true),
    };
    // R1 P1（后端强制，非 UI 文案）：空密码只允许**同一身份**复用旧密码。
    // 新身份（地址/用户名/协议变化）时旧密码绝不随请求发给新服务——在 HTTP
    // 之前就拒绝，从根上封死「新地址 + 旧密码」的 F05 拼接路径。
    if typed_pw.is_empty() && identity_changed {
        return Err(AppError::new(
            "validate",
            "更换同步服务地址/用户名/协议时必须重新输入密码（不能复用旧账号密码）",
        ));
    }
    Ok(SavePlan {
        protocol: protocol.to_string(),
        endpoint,
        username,
        password,
        identity_changed,
        password_changed,
        old_was_empty,
        expected_generation,
        activate_pending: None,
        password_supplied: !typed_pw.is_empty(),
    })
}

/// 账号提交事务内核（OPT-014 R1；OPT-006 代际与身份边界）：换号清理 +
/// 凭据/游标落库 + 代际推进在**同一短事务**内全有全无——任一步失败
/// （含密码 DPAPI 加密）整体回滚，旧账号配置/订阅/队列原样。
/// 返回清理后仍未绑定的本地直连源数（首连弹窗判定输入）。
///
/// OPT-006 语义：
/// - 提交前复核 `plan.expected_generation`（保存开始验证时捕获）——两个保存
///   并发时迟到者整体失败，不覆盖较新保存；
/// - `identity_changed`（协议/规范化根/用户名变化）→ 清远端数据、清旧账号
///   退订墓碑（不污染新账号）、清旧账号订阅写回队项（outbox 生命周期终点）、
///   重置两端游标 + Fever 历史回 Unknown、清端点缓存；
/// - 仅密码变化（同账号）→ 保留全部数据与历史进度，只推进代际使旧请求失效；
/// - 待确认建议只在**专用激活提交**（`plan.activate_pending`）里消费：与当前
///   建议做版本/身份 CAS，命中才清除；普通保存（None）绝不触碰建议；CAS 不匹配
///   整体拒绝（旧 active 配置保持原样）。
///
/// `encrypt` 注入仅本模块单测使用（生产恒为 `credentials::encrypt_secret`）；
/// 不是 IPC 命令参数，webview 无法触达。
// Note: 提交前复核代际/身份-密码分离/激活建议 CAS
fn commit_account_settings(
    conn: &mut rusqlite::Connection,
    plan: &SavePlan,
    resolved_base: &str,
    encrypt: fn(&str) -> AppResult<String>,
) -> AppResult<i64> {
    let tx = write_transaction(conn)?;
    // 并发保存防覆盖：提交前复核开始验证时捕获的代际。
    let current_generation = sync_state::sync_generation(&tx)?;
    if current_generation != plan.expected_generation {
        return Err(AppError::new(
            "staleAccountSave",
            "账号配置已在其他窗口变更，本次保存未写入（请刷新后重试）",
        ));
    }
    if plan.identity_changed {
        let old_key = disconnected_account_key(&tx)?;
        let (feeds, _) = feeds::purge_remote_data_in(&tx)?;
        log::info!("sync: 账号切换，清理旧账号数据：{feeds} 个订阅");
        // 订阅 outbox 生命周期终点：身份切换即清旧账号队项（同一事务、
        // bump 代际之前）。旧「换号暂停、回原账号恢复」语义就此放弃——
        // 已消失账号的 pending 行不再永久滞留。
        let new_key = crate::sync::account_key(&plan.protocol, &plan.endpoint, &plan.username);
        let removed = outbox::abandon_stale(&tx, &new_key)?;
        if removed > 0 {
            log::info!("sync: 账号切换，清理旧账号订阅写回队项 {removed} 行");
        }
        // 旧账号的删除墓碑不压制新账号订阅导入（F05；断开不调用，保防复活）。
        if let Some(ref ok) = old_key {
            tombstones::clear_for_kind(&tx, ok, "feed")?;
        }
        tombstones::clear_for_kind(&tx, "", "feed")?;
        crate::endpoint_resolve::clear_cached_base(&tx)?;
        // 新账号的远端 id/游标命名空间不同：两端游标与 Fever 历史全部归零/Unknown。
        sync_state::set_last_sync_ts(&tx, 0)?;
        sync_state::set_last_sync_entry_id(&tx, 0)?;
        sync_state::reset_fever_history_state(&tx)?;
        sync_state::clear_zero_binding_discovery_attempts(&tx)?;
        sync_state::clear_binding_incomplete_attempts(&tx)?;
    } else if plan.old_was_empty {
        // 无凭据的保存 = 首连或「断开后重连」。断开时刻刻意保留的墓碑属于
        // 断开前的身份：本次连接身份不同则一并清理（对齐 identity_changed
        // 路径，旧账号删除意图不得压制新账号同 URL 订阅——F05）；重连同一
        // 身份则保留（TASK-055 防复活）。身份判定复用 account_key 单点指纹。
        if let Some(last_key) = settings::get(&tx, LAST_DISCONNECTED_ACCOUNT_KEY)? {
            let new_key = crate::sync::account_key(&plan.protocol, &plan.endpoint, &plan.username);
            if last_key != new_key {
                log::info!("sync: 断开前账号与新身份不同，清理遗留订阅删除墓碑");
                tombstones::clear_for_kind(&tx, &last_key, "feed")?;
                // 订阅 outbox 生命周期终点：换身份重连同样清旧账号队项
                // （同一事务、bump 代际之前）；同身份重连走不到这里，行保留。
                let removed = outbox::abandon_stale(&tx, &new_key)?;
                if removed > 0 {
                    log::info!("sync: 断开前账号与新身份不同，清理旧账号订阅写回队项 {removed} 行");
                }
            }
        }
        // 游标/历史未知状态归零，从全量开始。
        sync_state::set_last_sync_ts(&tx, 0)?;
        sync_state::set_last_sync_entry_id(&tx, 0)?;
        sync_state::reset_fever_history_state(&tx)?;
        sync_state::clear_zero_binding_discovery_attempts(&tx)?;
        sync_state::clear_binding_incomplete_attempts(&tx)?;
    } else if plan.password_changed {
        // 同账号仅密码变化：数据/游标/Fever 历史进度**保留**（不清内容、不重置
        // 历史）；代际推进在下方统一做——旧请求仍失效（OPT-006 明确边界）。
        log::info!("sync: 同账号凭据更新，保留本地数据与历史进度（代际推进使旧请求失效）");
    }
    let unbound_local = feeds::count_unbound_local(&tx)? as i64;
    settings::set_with_encryptor(&tx, "sync_protocol", &plan.protocol, encrypt)?;
    settings::set_with_encryptor(&tx, "greader_endpoint", &plan.endpoint, encrypt)?;
    settings::set_with_encryptor(&tx, "greader_username", &plan.username, encrypt)?;
    settings::set_with_encryptor(&tx, "greader_password", &plan.password, encrypt)?;
    // 端点解析结果落库（TASK-059）：设置页刚刚已验证过，同步侧直接复用，
    // 不必每轮再探测一遍。`greader_endpoint` 存的仍是用户原始输入。
    if let Err(e) =
        crate::endpoint_resolve::remember_base(&tx, &plan.protocol, &plan.endpoint, resolved_base)
    {
        log::warn!("sync: 端点解析结果落库失败（不影响本次连接）: {e}");
    }
    // OPT-006 R1：待确认建议的消费只发生在专用激活提交里（携带激活时的版本号）：
    // 与当前建议做版本 + 身份的 CAS，命中才清除；不匹配**整体拒绝**（活动配置
    // 保持原样、新建议保持）——迟到激活不得覆盖/消费在 HTTP 期间新导入的建议。
    if let Some(expected_version) = plan.activate_pending {
        let current = crate::connection_suggestion::read_pending_suggestion(&tx)?;
        let matched = matches!(
            &current,
            Some(s) if s.version == expected_version
                && suggestion_matches_plan(&s.connection, plan)
        );
        if !matched {
            return Err(AppError::new(
                "staleActivation",
                "待确认连接建议已在保存过程中变更（版本或内容不匹配），本次激活未写入，当前连接未改变",
            ));
        }
        crate::connection_suggestion::clear_pending_connection(&tx)?;
    }
    // 普通保存（activate_pending=None）绝不触碰建议——无关保存不得清理它。
    // 推进代际：所有既有会话（含仅密码更新场景的在途请求）自此失效。
    sync_state::bump_sync_generation(&tx)?;
    tx.commit()?;
    Ok(unbound_local)
}

/// 断开时刻的账号身份见证键（settings 明文；值 = [`crate::sync::account_key`]
/// 指纹）。commit_disconnect 写入，供下次「无凭据保存」判定新身份是否不同。
const LAST_DISCONNECTED_ACCOUNT_KEY: &str = "sync_last_disconnected_account_key";

/// 断开时刻的账号身份指纹。断开是损坏密文的恢复路径，绝不触碰
/// `greader_password`（不做 DPAPI 解密）——只按协议 + 端点 + 用户名拼
/// [`crate::sync::account_key`]。未配置 → None。
fn disconnected_account_key(conn: &rusqlite::Connection) -> AppResult<Option<String>> {
    let endpoint = settings::get(conn, "greader_endpoint")?.unwrap_or_default();
    let username = settings::get(conn, "greader_username")?.unwrap_or_default();
    if endpoint.trim().is_empty() || username.trim().is_empty() {
        return Ok(None);
    }
    let protocol = settings::get(conn, "sync_protocol")?
        .filter(|p| p == "fever" || p == "greader")
        .unwrap_or_else(|| "greader".to_string());
    Ok(Some(crate::sync::account_key(
        &protocol, &endpoint, &username,
    )))
}

/// 断开提交事务内核（OPT-014 R1；OPT-006 代际）：服务端数据清理 + 凭据/游标
/// 清空 + Fever 历史回 Unknown + 端点缓存清除 + 代际推进在同一短事务内全有全无。
/// `encrypt` 注入仅本模块单测使用。
fn commit_disconnect(
    conn: &mut rusqlite::Connection,
    expected_generation: i64,
    encrypt: fn(&str) -> AppResult<String>,
) -> AppResult<(usize, usize)> {
    let tx = write_transaction(conn)?;
    // 与保存同规则：提交前复核代际，避免与并发保存交错出半套状态。
    let current_generation = sync_state::sync_generation(&tx)?;
    if current_generation != expected_generation {
        return Err(AppError::new(
            "staleAccountSave",
            "账号配置已在其他窗口变更，断开未执行（请刷新后重试）",
        ));
    }
    // 断开时刻记录账号身份指纹（凭据仍在场）：墓碑仍刻意保留（TASK-055），
    // 该见证只供下次「无凭据保存」判定是否换了身份。
    if let Some(key) = disconnected_account_key(&tx)? {
        settings::set(&tx, LAST_DISCONNECTED_ACCOUNT_KEY, &key)?;
    }
    let r = feeds::purge_remote_data_in(&tx)?;
    settings::set_with_encryptor(&tx, "greader_endpoint", "", encrypt)?;
    settings::set_with_encryptor(&tx, "greader_password", "", encrypt)?;
    settings::set_with_encryptor(&tx, "greader_username", "", encrypt)?;
    // OPT-006：Fever 历史进度同步回 Unknown（不能只重置 GR 时间戳而让下一个
    // 账号继承旧 Complete/页游标）；端点缓存一并清除。墓碑保留：重连同一
    // 账号时仍要防「已删订阅复活」（TASK-055）。
    sync_state::set_last_sync_ts(&tx, 0)?;
    sync_state::set_last_sync_entry_id(&tx, 0)?;
    sync_state::reset_fever_history_state(&tx)?;
    sync_state::clear_zero_binding_discovery_attempts(&tx)?;
    sync_state::clear_binding_incomplete_attempts(&tx)?;
    crate::endpoint_resolve::clear_cached_base(&tx)?;
    sync_state::bump_sync_generation(&tx)?;
    tx.commit()?;
    Ok(r)
}

/* ============================================================
OPT-006 集成测试入口（非 IPC；屏障测试组合真实的账号切换事务）
============================================================ */

/// doc(hidden) 集成测试入口：走与 `sync_save` 完全相同的规划 + 提交内核
/// （不含 HTTP 验证——测试用本地 mock 服务替代）。返回新代际。
#[doc(hidden)]
pub fn save_account_for_test(
    conn: &mut rusqlite::Connection,
    protocol: &str,
    endpoint: &str,
    username: &str,
    password: &str,
    resolved_base: &str,
) -> AppResult<i64> {
    let protocol = if protocol == "fever" {
        "fever"
    } else {
        "greader"
    }
    .to_string();
    let old = crate::sync::read_credentials(conn)?;
    let generation = sync_state::sync_generation(conn)?;
    let plan = resolve_save_plan(Ok(old), &protocol, endpoint, username, password, generation)?;
    commit_account_settings(
        conn,
        &plan,
        resolved_base,
        crate::credentials::encrypt_secret,
    )?;
    Ok(sync_state::sync_generation(conn)?)
}

/// doc(hidden) 集成测试入口：断开走生产同一事务内核。返回 (清理订阅数, 清文章数)。
#[doc(hidden)]
pub fn disconnect_for_test(conn: &mut rusqlite::Connection) -> AppResult<(usize, usize)> {
    let generation = sync_state::sync_generation(conn)?;
    commit_disconnect(conn, generation, crate::credentials::encrypt_secret)
}

// Note: 部分失败必须由结构体携带，不能压成 Ok 字符串；Fever 在入队前分流
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncLocalFeedsResult {
    pub ok: bool,
    pub protocol: Option<String>,
    pub write_back: bool,
    pub queued: usize,
    pub pushed: usize,
    pub failed: usize,
    pub errors: Vec<String>,
    pub message: String,
}

impl SyncLocalFeedsResult {
    fn from_report(protocol: &str, queued: usize, report: &crate::sync::SyncReport) -> Self {
        let failed = report.errors.len();
        let ok = failed == 0;
        let message = if ok {
            format!(
                "已同步 {queued} 个本地订阅到同步账户（推送 {}）",
                report.pushed_feeds
            )
        } else {
            format!("已同步 {queued} 个本地订阅，其中 {failed} 项未同步")
        };
        Self {
            ok,
            protocol: Some(protocol.to_string()),
            write_back: true,
            queued,
            pushed: report.pushed_feeds,
            failed,
            errors: report.errors.clone(),
            message,
        }
    }

    fn unsupported(protocol: &str) -> Self {
        let message = format!("{protocol} 仅支持本地订阅，不写回服务端");
        Self {
            ok: false,
            protocol: Some(protocol.to_string()),
            write_back: false,
            queued: 0,
            pushed: 0,
            failed: 0,
            errors: vec![message.clone()],
            message,
        }
    }

    fn no_pending(protocol: &str) -> Self {
        Self {
            ok: true,
            protocol: Some(protocol.to_string()),
            write_back: true,
            queued: 0,
            pushed: 0,
            failed: 0,
            errors: Vec::new(),
            message: "没有需要同步的本地订阅（全部已绑定或已推送）".into(),
        }
    }
}

/// 把本地直连订阅（origin='local' 且未绑定 remote_id）推送到服务端：
/// 入队 add_feed（带分类映射 payload）→ 立即跑 feeds 阶段（推送+碰撞绑定）。
/// 幂等：已绑定的源不入队；服务端已存在同 URL（409）回查绑定，不构成错误。
/// 返回结构化结果；部分失败以 `ok=false + failed/errors` 如实返回。Fever 没有
/// 订阅写回端点，直接返回 `writeBack=false`，不入队、不发网络请求。
#[tauri::command]
pub async fn sync_local_feeds(
    state: State<'_, AppState>,
    feed_id: Option<i64>,
    feed_url: Option<String>,
) -> AppResult<SyncLocalFeedsResult> {
    if feed_url.as_deref().is_some_and(|url| url.trim().is_empty()) {
        return Err(AppError::new(
            "validate",
            "同步目标 feedUrl 不能为空（空 selector 不得回退为全量同步）",
        ));
    }
    // 锁内：找未绑定的本地源并入队（分类 id 随 payload，push 时映射远端分类）；
    // 查重：队列里已有同 URL 的 add_feed 项则跳过（弹窗确认 + 手动按钮连点
    // 不会堆积重复队列——失败项保留是重试语义，重复入队才是堆积）
    // OPT-006：入队时同一次持锁捕获代际——随后推送（feeds_phase_at）要求代际
    // 未变，防止「入队后账号被切换」把本地订阅自动推给新账号（首连推送必须
    // 经用户确认，不能绕过 SyncTab 的 firstConnect 流程）。
    let (queued, generation, protocol, scope) =
        crate::state::database_work(state.db.clone(), move |conn| {
            let _writer = writer_guard(conn)?;
            // OPT-014 R1：凭据读取失败 → Err（不得当未连接静默返回）。
            // OPT-009 阶段 B：账号身份 + 代际一次快照；入队携带账号指纹，推送端按
            // key/代际屏障执行（换号不会把本地订阅推给新账号）。
            let Some(ctx) = crate::sync::current_account(conn)? else {
                return Err(AppError::new("notConnected", "未连接同步服务"));
            };
            let protocol = settings::get(conn, "sync_protocol")?
                .filter(|p| p == "fever" || p == "greader")
                .unwrap_or_else(|| "greader".into());
            if !super::subscription_write_back_supported(&protocol) {
                return Ok((0, ctx.generation, protocol, None));
            }
            let targeted = feed_id.is_some() || feed_url.is_some();
            let requested_url = feed_url
                .as_deref()
                .map(str::trim)
                .filter(|url| !url.is_empty());
            let target_url_norm = match feed_id {
                Some(target) => match feeds::get(conn, target)?.map(|f| f.feed_url) {
                    Some(url) => Some(normalize_url(&url)),
                    None => requested_url.map(normalize_url),
                },
                None => requested_url.map(normalize_url),
            };
            let target_url_norms: Option<std::collections::HashSet<String>> =
                targeted.then(|| target_url_norm.into_iter().collect());
            let matches_target = |url: &str| {
                target_url_norms
                    .as_ref()
                    .map_or(true, |targets| targets.contains(&normalize_url(url)))
            };
            let rows: Vec<_> = feeds::list_unbound_local(conn)?
                .into_iter()
                .filter(|feed| match feed_id {
                    Some(target) => feed.id == target,
                    None => matches_target(&feed.feed_url),
                })
                .collect();
            let legacy_add_queue_ids: std::collections::HashSet<i64> =
                std::collections::HashSet::new();
            let mut pending_urls: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            // OPT-009：订阅 outbox 中**同账号且同为 subscribe** 的 pending URL 同样
            // 算「已在队列」（连点不堆积）。其它 edit/move/unsubscribe 意图不参与
            // 定向新增的跳过判断，也不得被本次定向推送执行。
            for item in outbox::pending_all(conn)? {
                if item.account_key == ctx.key
                    && item.action == outbox::ACTION_SUBSCRIBE
                    && matches_target(&item.feed_url)
                {
                    pending_urls.insert(item.feed_url);
                }
            }
            let mut n = 0usize;
            for feed in rows {
                if pending_urls.contains(&feed.feed_url) {
                    continue; // 已在队列（上次失败待重试）
                }
                let folder_label = match feed.folder_id {
                    Some(fid) => folders::get(conn, fid)?.map(|f| f.name),
                    None => None,
                };
                outbox::enqueue_subscribe(
                    conn,
                    ctx.generation,
                    &ctx.key,
                    &feed.feed_url,
                    // 首连推送的未绑定本地源：标题沿用本地既有值（含源抓取发现的
                    // 标题），不在此处新造目标——B2-5 的标题目标由导入/新增路径给出。
                    None,
                    folder_label.as_deref(),
                )?;
                pending_urls.insert(feed.feed_url);
                n += 1;
            }
            let subscription_outbox_ids: std::collections::HashSet<i64> =
                outbox::pending_all(conn)?
                    .into_iter()
                    .filter(|item| {
                        item.account_key == ctx.key
                            && item.action == outbox::ACTION_SUBSCRIBE
                            && matches_target(&item.feed_url)
                    })
                    .map(|item| item.id)
                    .collect();
            let scope = targeted.then(|| crate::sync::FeedsPushScope {
                legacy_add_queue_ids,
                subscription_outbox_ids,
            });
            Ok((n, ctx.generation, protocol, scope))
        })
        .await?;
    if !super::subscription_write_back_supported(&protocol) {
        return Ok(SyncLocalFeedsResult::unsupported(&protocol));
    }
    // OPT-009 B3：入队是订阅写回的状态变化——锁外先广播一次回执（覆盖「会话
    // 构建失败/离线」时 UI 看不到入队结果的情形）；后续执行器路径会再广播
    // 确认后的真值。未配置同步时 notify 内部静默。
    if queued > 0 {
        crate::sync::notify_subscription_outbox_changed(&state.db).await;
    }
    if queued == 0 {
        // 没有新入队，但可能仍有待推队列项（上次失败的）——检查后再决定。
        let has_pending = {
            if let Some(scope) = &scope {
                !scope.legacy_add_queue_ids.is_empty() || !scope.subscription_outbox_ids.is_empty()
            } else {
                crate::state::database_work(state.db.clone(), |conn| {
                    let outbox = match crate::sync::current_account(conn) {
                        Ok(Some(ctx)) => match outbox::pending_all(conn) {
                            Ok(items) => items.iter().any(|i| i.account_key == ctx.key),
                            Err(e) => {
                                log::warn!("sync: 读订阅写回队列失败，按「可能有待推项」继续: {e}");
                                true
                            }
                        },
                        // 身份读取失败/未配置：按保守「可能有待推」，由 feeds_phase 报错
                        _ => true,
                    };
                    Ok(outbox)
                })
                .await?
            }
        };
        if !has_pending {
            return Ok(SyncLocalFeedsResult::no_pending(&protocol));
        }
    }
    // feeds 阶段：push（新入队的 + 队列残留的）+ pull（碰撞绑定 + 远端新订阅）
    // OPT-006：要求代际仍是入队时捕获的值——入队后账号被切换则整体作废，
    // 不把本地订阅推给新账号（见上方捕获点注释）。
    let report = match &scope {
        Some(scope) => {
            crate::sync::feeds_phase_at_scoped(&state.db, &state.http, generation, Some(scope))
                .await?
        }
        None => crate::sync::feeds_phase_at(&state.db, &state.http, generation).await?,
    };
    Ok(SyncLocalFeedsResult::from_report(
        &protocol, queued, &report,
    ))
}

/// 断开连接：清凭据 + 清理服务端来源数据（订阅/条目/绑定/队列）。
/// 用户直连订阅（origin='local'）保留——断开只清服务端数据的产品语义。
/// OPT-014 R1：清理与清空在同一事务（见 [`commit_disconnect`]），失败整体回滚；
/// 本命令不读取旧密码，故损坏密文导致的 sync_save 失败可用「断开 → 重连」恢复。
/// OPT-006：同事务重置 Fever 历史为 Unknown、清端点缓存并推进代际——断开即刻
/// 使所有在途同步会话失效（旧响应不得复活旧内容，也不得写入后续游标）。
#[tauri::command]
pub async fn sync_disconnect(state: State<'_, AppState>) -> AppResult<String> {
    let (feeds, articles) = crate::state::database_work(state.db.clone(), |conn| {
        let generation = sync_state::sync_generation(conn)?;
        commit_disconnect(conn, generation, crate::credentials::encrypt_secret)
    })
    .await?;
    Ok(format!(
        "已断开并清理：移除 {feeds} 个服务端订阅（{articles} 处绑定），本地直连订阅保留"
    ))
}

/* ============================================================
配置导入的待确认连接建议（OPT-006 / F05）
============================================================ */

/// 读取配置导入留下的待确认连接建议（非敏感：版本号 + 协议/地址/用户名，无密码）。
/// 前端据此展示「需要重新输入凭据后保存才会激活」的入口；激活时必须把这里的
/// `version` 原样回传给 `sync_save`（后端独立做 CAS，不信任 UI）。
#[tauri::command]
pub async fn sync_pending_connection(
    state: State<'_, AppState>,
) -> AppResult<Option<PendingConnectionDto>> {
    crate::state::database_work(state.db.clone(), move |conn| {
        Ok(crate::connection_suggestion::read_pending_suggestion(conn)?
            .map(PendingConnectionDto::from))
    })
    .await
}

/// 放弃待确认连接建议（不触碰活动凭据/绑定）。激活入口仍走 sync_save。
#[tauri::command]
pub async fn sync_dismiss_pending_connection(state: State<'_, AppState>) -> AppResult<()> {
    crate::state::database_work(state.db.clone(), |conn| {
        crate::connection_suggestion::clear_pending_connection(conn)
    })
    .await
}

/// 缓存清理回执文案（OPT-008C：把文案与计数口径固化为可单测的纯函数）。
/// `scope='ai'` 必须使用 `ai_cleared`（被清 AI 的条目数），不能用 `deleted`
/// （scope=ai 恒为 0）；两分支的对象名称/保留说明与既有 UI 文案逐字一致。
fn cache_cleanup_receipt(days: i64, scope: &str, deleted: usize, ai_cleared: usize) -> String {
    if scope == "articles" {
        format!("已清理 {days} 天前的已读文章 {deleted} 篇（未读/收藏/待同步保留）")
    } else {
        format!("已清理 {days} 天前文章的 AI 摘要与翻译缓存 {ai_cleared} 篇")
    }
}

/// 缓存清理：删除指定天数前的已读、未收藏且无待同步意图的文章，或仅清 AI
/// 缓存。未读文章永不删除（远端仍为 unread，全量同步会把它们重新拉回）。
/// scope='articles' | 'ai'。返回 (删文章数, 清 AI 字段数)。
#[tauri::command]
pub async fn cache_cleanup(
    state: State<'_, AppState>,
    days: i64,
    scope: String,
) -> AppResult<String> {
    if !(1..=3650).contains(&days) {
        return Err(AppError::new("validate", "天数需在 1–3650 之间"));
    }
    if scope != "articles" && scope != "ai" {
        return Err(AppError::new("validate", "scope 必须是 articles 或 ai"));
    }
    let cleanup_scope = scope.clone();
    let (deleted, ai_cleared) = crate::state::database_work(state.db.clone(), move |conn| {
        if cleanup_scope == "articles" {
            let deleted = articles::cache_cleanup(
                conn,
                articles::CacheCleanupMode::OlderThanDays(days as u32),
                now_ms(),
            )?;
            Ok((deleted, 0))
        } else {
            let ai_cleared = articles::cache_cleanup(
                conn,
                articles::CacheCleanupMode::AiOlderThanDays(days as u32),
                now_ms(),
            )?;
            Ok((0, ai_cleared))
        }
    })
    .await?;
    Ok(cache_cleanup_receipt(days, &scope, deleted, ai_cleared))
}

/// 同步配置状态（设置页显示用）。account = 连接时记录的服务端用户名。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatusInfo {
    pub connected: bool,
    pub endpoint: Option<String>,
    pub account: Option<String>,
    pub last_sync: i64,
    /// 同步协议："greader" | "fever"
    pub protocol: Option<String>,
}

#[tauri::command]
pub async fn sync_status(state: State<'_, AppState>) -> AppResult<SyncStatusInfo> {
    crate::state::database_work(state.db.clone(), move |conn| {
        let endpoint = settings::get(conn, "greader_endpoint")
            .ok()
            .flatten()
            .filter(|e| !e.trim().is_empty());
        let account = settings::get(conn, "greader_username")
            .ok()
            .flatten()
            .filter(|a| !a.trim().is_empty());
        Ok(SyncStatusInfo {
            connected: endpoint.is_some(),
            endpoint,
            account,
            last_sync: sync_state::last_sync_ts(conn).ok().flatten().unwrap_or(0),
            protocol: settings::get(conn, "sync_protocol")
                .ok()
                .flatten()
                .filter(|p| p == "fever" || p == "greader"),
        })
    })
    .await
}

fn sync_queue_stats_from_conn(
    conn: &rusqlite::Connection,
) -> AppResult<crate::contract::SyncQueuePayload> {
    let generation = sync_state::sync_generation(conn)?;
    Ok(sync_state::stats(conn, generation as u64)?)
}

/// 同步队列统计（2.0 五态模型，直接返回 `contract::SyncQueuePayload`）。
#[tauri::command]
pub async fn sync_queue_stats(
    state: State<'_, AppState>,
) -> AppResult<crate::contract::SyncQueuePayload> {
    crate::state::database_work(state.db.clone(), move |conn| {
        sync_queue_stats_from_conn(conn)
    })
    .await
}

#[tauri::command]
pub async fn sync_retry_expired(
    state: State<'_, AppState>,
    expected_account_generation: i64,
) -> AppResult<ExpiredRetryResult> {
    let result = crate::state::database_work(state.db.clone(), move |conn| {
        retry_expired_from_conn(conn, expected_account_generation)
    })
    .await?;
    crate::sync::notify_queue_changed(&state.db).await;
    Ok(result)
}

fn retry_expired_from_conn(
    conn: &mut rusqlite::Connection,
    expected_account_generation: i64,
) -> AppResult<ExpiredRetryResult> {
    let account = crate::sync::current_account(conn)?
        .ok_or_else(|| AppError::new("notConnected", "请先连接同步账户，再重试过期项"))?;
    if account.generation != expected_account_generation {
        return Err(AppError::new(
            "staleAccount",
            "同步账号已变更，本次未重试过期项；请刷新后重试",
        ));
    }
    Ok(sync_state::retry_expired_detailed(
        conn,
        now_ms(),
        expected_account_generation,
    )?)
}

/* ============================================================
OPT-009 B3：订阅写回能力矩阵与持久回执（只读 IPC，后端单一事实源）
============================================================ */

/// 单动作的远端写回支持度。**枚举的 serde 名称即前后端契约**
/// （src/lib/api.ts 的 SubscriptionWriteSupport 必须与其逐字一致：
/// "Supported" / "LocalOnly" / "Unsupported"）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum SubscriptionWriteSupport {
    /// 远端写回被支持：变更持久入队、失败重试、按不可复用操作 id 精确确认。
    Supported,
    /// 远端不写回也不宣称：动作仅本地生效（终态 local_only，不重试、不冒充成功）。
    LocalOnly,
    /// 远端没有可验证的表达方式（也没有可回退的远端语义）。
    Unsupported,
}

/// 单动作的能力声明：结构化枚举 + 面向用户的如实说明。detail 与 support
/// 同一来源计算，确认弹窗/能力卡直接采用——不允许 UI 另写一套说法。
#[derive(Debug, Clone, serde::Serialize)]
pub struct SubscriptionActionCapability {
    pub support: SubscriptionWriteSupport,
    pub detail: String,
}

/// B2 已登记的能力边界（结构化条目：code 为稳定标识，detail 为用户可读说明）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct SubscriptionCapabilityLimit {
    pub code: String,
    pub detail: String,
}

/// 订阅写回能力矩阵（`subscription_capabilities` 返回）。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionCapabilities {
    pub connected: bool,
    /// "greader" | "fever"；未连接为 null
    pub protocol: Option<String>,
    /// 能力边界的一句话概述（设置页提示条/能力卡直接采用）
    pub overview: String,
    pub subscribe: SubscriptionActionCapability,
    pub edit_title: SubscriptionActionCapability,
    pub move_folder: SubscriptionActionCapability,
    pub unsubscribe: SubscriptionActionCapability,
    pub rename_folder: SubscriptionActionCapability,
    pub delete_folder: SubscriptionActionCapability,
    pub empty_folder_remote: SubscriptionActionCapability,
    /// 已知限制（写回路径的能力边界；无写回能力时为空——概述已承载边界）
    pub limitations: Vec<SubscriptionCapabilityLimit>,
}

fn cap(support: SubscriptionWriteSupport, detail: &str) -> SubscriptionActionCapability {
    SubscriptionActionCapability {
        support,
        detail: detail.to_string(),
    }
}

fn limit(code: &str, detail: &str) -> SubscriptionCapabilityLimit {
    SubscriptionCapabilityLimit {
        code: code.to_string(),
        detail: detail.to_string(),
    }
}

/// 纯函数：协议（None = 未连接）→ 逐动作能力矩阵。
///
/// 判据与执行器能力门（`sync/credentials.rs::Backend::supports_subscription_write`）
/// 同源：GReader 有 subscription/edit 与 unsubscribe 端点；Fever 没有。
/// 空分类的远端表达在两协议下都不存在（无成员可逐源表达、无分类级端点），
/// 故为 Unsupported——本地照常生效、如实不宣称远端。
/// 协议串沿用 `sync_save` 的归一纪律（未知值按 greader 兜底，实际落库只会是
/// greader/fever 二者之一）。
// Note: 能力矩阵的枚举契约与限制清单
// Note: 概述保持主界面单句、限制用用户后果而非内部术语
fn subscription_capabilities_for(protocol: Option<&str>) -> SubscriptionCapabilities {
    use SubscriptionWriteSupport as W;
    match protocol {
        Some("fever") => SubscriptionCapabilities {
            connected: true,
            protocol: Some("fever".into()),
            overview: "Fever 仅同步阅读状态；订阅与分类改动只保存在本机。".into(),
            subscribe: cap(W::LocalOnly, "仅本地：新订阅只保存在本机，同步服务不会改变。"),
            edit_title: cap(W::LocalOnly, "仅本地：编辑只保存在本机，同步服务不会改变。"),
            move_folder: cap(W::LocalOnly, "仅本地：分类变化只保存在本机，同步服务不会改变。"),
            unsubscribe: cap(W::LocalOnly, "仅本地：删除只移除本机订阅，同步服务中的订阅保持不变。"),
            rename_folder: cap(W::LocalOnly, "仅本地：分类改名只在本机生效，同步服务不会改变。"),
            delete_folder: cap(W::LocalOnly, "仅本地：分类删除只在本机生效，同步服务中的订阅与分类保持不变。"),
            empty_folder_remote: cap(W::Unsupported, "仅本地：空分类只从本机删除或改名，同步服务没有对应变更。"),
            // 无写回路径：GReader 路径的限制条目在此不适用，边界由 overview 承载
            limitations: Vec::new(),
        },
        Some(_) => SubscriptionCapabilities {
            connected: true,
            protocol: Some("greader".into()),
            overview: "GReader 会写回新增、编辑、移动、退订与分类变更；分类按成员逐源处理。".into(),
            subscribe: cap(W::Supported, "会添加到同步账户；发送失败会自动重试，离线或重启后仍会继续。"),
            edit_title: cap(W::Supported, "标题变更会写入同步账户；发送失败会自动重试，离线或重启后仍会继续。"),
            move_folder: cap(W::Supported, "会加入目标分类并移出原分类；发送失败会自动重试。"),
            unsubscribe: cap(W::Supported, "删除会尝试从同步账户退订；离线或重启后仍会继续，直到账户确认。"),
            rename_folder: cap(W::Supported, "分类改名会按成员逐源处理：为每个订阅加入新分类并移出旧分类；空分类只在本机生效。"),
            delete_folder: cap(W::Supported, "删除分类会按成员逐源退订；同步服务中的分类在成员全部移除后消失。"),
            empty_folder_remote: cap(W::Unsupported, "空分类只在本机删除或改名；同步服务没有可对应的分类变更。"),
            limitations: vec![
                limit("folder_member_wire", "分类改名/删除会按成员逐源处理，不会一次改掉同步服务中的整个分类。"),
                limit("empty_folder_local_only", "空分类只在本机生效；同步服务没有可对应的分类变更。"),
                limit("folder_commands_defer_push", "分类改动不会立即推送，要等下一次同步（自动或手动）。"),
                limit("unsubscribe_400_tolerance", "退订时若同步服务已找不到该订阅，本机会按完成处理；极端情况下同步服务可能暂时残留，后续同步会再核对。"),
                limit("non_idempotent_quickadd", "删除后立刻重新添加，部分同步服务可能留下一条额外重复订阅。"),
                limit("remove_label_noop", "移动订阅时会尝试从原分类移除；原分类已不存在也不影响移动完成。"),
            ],
        },
        None => SubscriptionCapabilities {
            connected: false,
            protocol: None,
            overview: "未连接同步服务；本地操作照常保存。连接后可在「同步本地订阅」中确认推送。".into(),
            subscribe: cap(W::LocalOnly, "未连接同步：新订阅只保存在本机；连接后可在「同步本地订阅」中确认推送。"),
            edit_title: cap(W::LocalOnly, "未连接同步：编辑只保存在本机；连接后不会自动补推。"),
            move_folder: cap(W::LocalOnly, "未连接同步：分类变化只保存在本机；连接后不会自动补推。"),
            unsubscribe: cap(W::LocalOnly, "未连接同步：删除只移除本机订阅，不会产生账户退订；连接后不会自动补推。"),
            rename_folder: cap(W::LocalOnly, "未连接同步：分类改名只在本机生效，不会产生账户变更。"),
            delete_folder: cap(W::LocalOnly, "未连接同步：分类删除只在本机生效，不会产生账户退订。"),
            empty_folder_remote: cap(W::Unsupported, "未连接同步：空分类只从本机删除或改名。"),
            limitations: Vec::new(),
        },
    }
}

fn subscription_capabilities_from_conn(
    conn: &rusqlite::Connection,
) -> AppResult<SubscriptionCapabilities> {
    // 凭据读取失败 → Err（不得折叠成「未连接」——那会让 UI 误报「不会写回远端」）
    let creds = crate::sync::read_credentials(conn)?;
    Ok(subscription_capabilities_for(
        creds.as_ref().map(|c| c.0.as_str()),
    ))
}

fn subscription_outbox_stats_from_conn(
    conn: &rusqlite::Connection,
) -> AppResult<crate::contract::SyncOutboxPayload> {
    match crate::sync::current_account(conn)? {
        Some(ctx) => {
            let stats = outbox::stats(conn, &ctx.key)?;
            Ok(crate::contract::SyncOutboxPayload {
                pending: stats.pending as u64,
                failed: stats.failed as u64,
                local_only: stats.local_only as u64,
                last_error: stats.last_error,
            })
        }
        None => Ok(crate::contract::SyncOutboxPayload {
            pending: 0,
            failed: 0,
            local_only: 0,
            last_error: None,
        }),
    }
}

/// 订阅写回能力矩阵（只读）：设置页提示与确认弹窗远端语义句的单一事实源。
/// 未连接返回未连接态；凭据损坏等读取失败 → Err（失败关闭，不误报能力）。
#[tauri::command]
pub async fn subscription_capabilities(
    state: State<'_, AppState>,
) -> AppResult<SubscriptionCapabilities> {
    crate::state::database_work(state.db.clone(), move |conn| {
        subscription_capabilities_from_conn(conn)
    })
    .await
}

/// 订阅写回持久回执（只读，直接返回 `contract::SyncOutboxPayload`）。
#[tauri::command]
pub async fn subscription_outbox_stats(
    state: State<'_, AppState>,
) -> AppResult<crate::contract::SyncOutboxPayload> {
    crate::state::database_work(state.db.clone(), move |conn| {
        subscription_outbox_stats_from_conn(conn)
    })
    .await
}

/// doc(hidden) 集成测试入口：与 `subscription_capabilities` 命令同一实现
/// （不持 Tauri State）。不是 IPC，webview 不可达。
#[doc(hidden)]
pub fn subscription_capabilities_for_test(
    conn: &rusqlite::Connection,
) -> AppResult<SubscriptionCapabilities> {
    subscription_capabilities_from_conn(conn)
}

/// doc(hidden) 集成测试入口：与 `subscription_outbox_stats` 命令同一实现。
#[doc(hidden)]
pub fn subscription_outbox_stats_for_test(
    conn: &rusqlite::Connection,
) -> AppResult<crate::contract::SyncOutboxPayload> {
    subscription_outbox_stats_from_conn(conn)
}

/* ============================================================
R1 返工：账号提交事务与读取错误区分（OPT-014 F22 收口）
============================================================ */

#[cfg(test)]
mod account_commit_tests {
    use super::*;
    use crate::contract::{ContentLayout, DisplayOrigin, EntityOrigin, PublishedAtSource};

    fn conn() -> rusqlite::Connection {
        crate::storage::open_in_memory().unwrap()
    }

    fn count(conn: &rusqlite::Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn feed_tombstones_for(conn: &rusqlite::Connection, account_key: &str) -> Vec<String> {
        tombstones::list(conn, account_key)
            .unwrap()
            .into_iter()
            .filter(|t| t.entity_kind == "feed")
            .map(|t| t.entity_key)
            .collect()
    }

    fn folder_tombstones_for(conn: &rusqlite::Connection, account_key: &str) -> Vec<String> {
        tombstones::list(conn, account_key)
            .unwrap()
            .into_iter()
            .filter(|t| t.entity_kind == "folder")
            .map(|t| t.entity_key)
            .collect()
    }

    /// 测试用提交计划（字段与纯函数产物同构）。
    /// `identity_changed` 与 `password_changed` 互斥；expected_generation 默认按
    /// 当前库代际捕获（测试内可显式构造过期计划）。
    fn plan(
        identity_changed: bool,
        protocol: &str,
        endpoint: &str,
        user: &str,
        pw: &str,
    ) -> SavePlan {
        SavePlan {
            protocol: protocol.to_string(),
            endpoint: endpoint.to_string(),
            username: user.to_string(),
            password: pw.to_string(),
            identity_changed,
            password_changed: !identity_changed,
            old_was_empty: false,
            expected_generation: 0,
            activate_pending: None,
            password_supplied: true,
        }
    }

    /// 按当前库代际构造计划（正常提交路径）。
    fn plan_now(
        conn: &rusqlite::Connection,
        identity_changed: bool,
        protocol: &str,
        endpoint: &str,
        user: &str,
        pw: &str,
    ) -> SavePlan {
        SavePlan {
            expected_generation: sync_state::sync_generation(conn).unwrap(),
            ..plan(identity_changed, protocol, endpoint, user, pw)
        }
    }

    /// 旧账号配置（完整四键）
    fn seed_old_account(conn: &rusqlite::Connection) {
        settings::set(conn, "sync_protocol", "greader").unwrap();
        settings::set(conn, "greader_endpoint", "http://old.example").unwrap();
        settings::set(conn, "greader_username", "old-user").unwrap();
        settings::set(conn, "greader_password", "old-pw").unwrap();
    }

    #[test]
    fn expired_recovery_rejects_stale_account_and_credential_read_failure() {
        let mut connection = conn();
        assert_eq!(
            retry_expired_from_conn(&mut connection, 0)
                .unwrap_err()
                .code,
            "notConnected"
        );
        seed_old_account(&connection);
        let old_generation = sync_queue_stats_from_conn(&connection)
            .unwrap()
            .account_generation;
        settings::set(&connection, "greader_username", "new-user").unwrap();
        sync_state::bump_sync_generation(&connection).unwrap();
        assert_eq!(
            retry_expired_from_conn(&mut connection, old_generation as i64)
                .unwrap_err()
                .code,
            "staleAccount"
        );
        connection
            .execute(
                "UPDATE settings SET value = 'dpapi:@@corrupt@@' WHERE key = 'greader_password'",
                [],
            )
            .unwrap();
        let error = retry_expired_from_conn(&mut connection, 1).unwrap_err();
        assert_ne!(error.code, "notConnected", "凭据错误不得当未连接");
    }

    /// 旧账号的远端数据：订阅 + 文章 + 绑定 + 队列 + 墓碑
    fn seed_remote(conn: &rusqlite::Connection) {
        let folder = folders::create(conn, "远端分类", ContentLayout::Article).unwrap();
        conn.execute("UPDATE folders SET origin='remote' WHERE id=?1", [folder])
            .unwrap();
        let feed = feeds::create(
            conn,
            feeds::NewFeed {
                folder_id: Some(folder),
                feed_url: "http://old.example/feed.xml",
                site_url: None,
                title: "Remote",
                favicon_url: None,
                origin: EntityOrigin::Remote,
            },
        )
        .unwrap();
        let lv = feeds::get(conn, feed).unwrap().unwrap().lifecycle_version;
        feeds::bind_remote(conn, feed, Some(10), lv).unwrap();
        let now = now_ms();
        let aid = articles::insert(
            conn,
            &articles::NewArticle {
                feed_id: feed,
                source_guid: Some("r1"),
                remote_id: Some(100),
                remote_origin_feed_id: Some(10),
                first_source: "remote",
                url: Some("http://old.example/a1"),
                title: "A",
                author: None,
                summary: None,
                image_url: None,
                image_source: "rss",
                enclosure_url: None,
                enclosure_mime: None,
                duration_sec: None,
                published_at_ms: now,
                published_at_source: PublishedAtSource::Feed,
                fetched_at_ms: now,
                is_read: false,
                is_starred: false,
                content_id: None,
                rss_content_id: None,
                display_origin: DisplayOrigin::Remote,
                images: &[],
            },
        )
        .unwrap();
        sync_state::enqueue(conn, aid, "read", true, 0, true).unwrap();
        let old_key = crate::sync::account_key("greader", "http://old.example", "old-user");
        tombstones::put(
            conn,
            &old_key,
            "feed",
            &normalize_url("http://old.example/dup"),
            None,
        )
        .unwrap();
    }

    /// R1 P1 反例：换号提交中密码加密失败 → 整个账号提交回滚。
    /// 旧配置/远端订阅/绑定/队列/墓碑必须全部原样（修前：purge 与新 protocol/
    /// endpoint/username 已落库，遇 encrypt Err 留下「新地址 + 旧密码 + 空数据」）。
    #[test]
    fn commit_failure_rolls_back_purge_and_all_settings() {
        let mut conn = conn();
        seed_old_account(&conn);
        seed_remote(&conn);

        let commit_plan = plan_now(
            &conn,
            true,
            "fever",
            "http://new.example",
            "new-user",
            "new-pw",
        );
        let err =
            commit_account_settings(&mut conn, &commit_plan, "http://new.example/api", |_| {
                Err(AppError::new("credentialEncrypt", "注入的 DPAPI 失败"))
            })
            .expect_err("加密失败必须让整个账号提交失败");
        assert_eq!(err.code, "credentialEncrypt");

        // 旧配置四键原样（密码仍可正常读回旧值）
        assert_eq!(
            settings::get(&conn, "sync_protocol").unwrap().unwrap(),
            "greader"
        );
        assert_eq!(
            settings::get(&conn, "greader_endpoint").unwrap().unwrap(),
            "http://old.example"
        );
        assert_eq!(
            settings::get(&conn, "greader_username").unwrap().unwrap(),
            "old-user"
        );
        assert_eq!(
            settings::get(&conn, "greader_password").unwrap().unwrap(),
            "old-pw"
        );
        // 远端订阅/绑定/队列/墓碑原样
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM feeds WHERE origin = 'remote'"),
            1,
            "换号清理必须整体回滚"
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM articles WHERE remote_id IS NOT NULL"
            ),
            1,
            "绑定必须原样"
        );
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM sync_queue"),
            1,
            "待推队列必须原样"
        );
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM tombstones"),
            1,
            "墓碑必须原样"
        );
    }

    /// 对照：同一路径成功加密器 → 事务提交，换号清理与新配置同时生效。
    #[test]
    fn commit_success_purges_old_account_and_writes_new() {
        let mut conn = conn();
        seed_old_account(&conn);
        seed_remote(&conn);

        let commit_plan = plan_now(
            &conn,
            true,
            "fever",
            "http://new.example",
            "new-user",
            "new-pw",
        );
        let unbound = commit_account_settings(
            &mut conn,
            &commit_plan,
            "http://new.example",
            crate::credentials::encrypt_secret,
        )
        .unwrap();
        assert_eq!(unbound, 0, "无本地未绑定源");
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM feeds WHERE origin = 'remote'"),
            0
        );
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sync_queue"), 0);
        assert_eq!(
            settings::get(&conn, "greader_endpoint").unwrap().unwrap(),
            "http://new.example"
        );
        assert_eq!(
            settings::get(&conn, "greader_password").unwrap().unwrap(),
            "new-pw"
        );
        assert_eq!(
            sync_state::sync_generation(&conn).unwrap(),
            1,
            "每次成功提交必须推进代际"
        );
    }

    /// OPT-006：同账号仅改密码——数据保留、Fever 历史进度保留、代际推进。
    #[test]
    fn password_only_update_keeps_data_and_history_and_bumps_generation() {
        let mut conn = conn();
        seed_old_account(&conn);
        seed_remote(&conn);
        let old_key = crate::sync::account_key("greader", "http://old.example", "old-user");
        sync_state::set_fever_history_state(
            &conn,
            &sync_state::FeverHistoryState {
                complete: false,
                next_max_id: Some(76),
            },
        )
        .unwrap();
        sync_state::set_last_sync_ts(&conn, 1234).unwrap();
        tombstones::put(
            &conn,
            &old_key,
            "feed",
            &normalize_url("http://old.example/gone.xml"),
            None,
        )
        .unwrap();

        let commit_plan = plan_now(
            &conn,
            false,
            "greader",
            "http://old.example",
            "old-user",
            "new-pw",
        );
        commit_account_settings(
            &mut conn,
            &commit_plan,
            "http://old.example",
            crate::credentials::encrypt_secret,
        )
        .unwrap();

        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM feeds WHERE origin = 'remote'"),
            1,
            "同账号仅改密码不得清远端订阅"
        );
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM sync_queue"),
            1,
            "队列保留"
        );
        assert_eq!(
            sync_state::last_sync_ts(&conn).unwrap().unwrap_or(0),
            1234,
            "同账号历史进度（时间戳游标）保留"
        );
        assert_eq!(
            sync_state::fever_history_state(&conn).unwrap(),
            sync_state::FeverHistoryState {
                complete: false,
                next_max_id: Some(76),
            },
            "同账号 Fever 历史进度保留"
        );
        assert_eq!(
            settings::get(&conn, "greader_password").unwrap().unwrap(),
            "new-pw"
        );
        assert_eq!(
            sync_state::sync_generation(&conn).unwrap(),
            1,
            "密码更新仍推进代际使旧请求失效"
        );
        assert!(
            !feed_tombstones_for(&conn, &old_key).is_empty(),
            "同账号换密码不清删除墓碑"
        );
    }

    /// OPT-006：身份变化（协议切换）——清远端数据/绑定/队列、重置两端游标与
    /// Fever 历史、清旧账号删除墓碑、清端点缓存、推进代际。
    #[test]
    fn identity_change_resets_progress_and_clears_old_account_tombstones() {
        let mut conn = conn();
        seed_old_account(&conn);
        seed_remote(&conn);
        let old_key = crate::sync::account_key("greader", "http://old.example", "old-user");
        sync_state::set_fever_history_state(
            &conn,
            &sync_state::FeverHistoryState {
                complete: true,
                next_max_id: None,
            },
        )
        .unwrap();
        sync_state::set_last_sync_ts(&conn, 4321).unwrap();
        sync_state::set_last_sync_entry_id(&conn, 987).unwrap();
        sync_state::mark_zero_binding_discovery_attempt(&conn, "old-account", 1234).unwrap();
        sync_state::mark_binding_incomplete(&conn, "old-account").unwrap();
        tombstones::put(
            &conn,
            &old_key,
            "feed",
            &normalize_url("http://old.example/gone.xml"),
            None,
        )
        .unwrap();
        crate::endpoint_resolve::remember_base(
            &conn,
            "greader",
            "http://old.example",
            "http://old.example",
        )
        .unwrap();
        assert!(
            crate::endpoint_resolve::cached_base(&conn, "greader", "http://old.example").is_some()
        );

        let commit_plan = plan_now(
            &conn,
            true,
            "fever",
            "http://new.example",
            "new-user",
            "new-pw",
        );
        commit_account_settings(
            &mut conn,
            &commit_plan,
            "http://new.example",
            crate::credentials::encrypt_secret,
        )
        .unwrap();

        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM feeds WHERE origin = 'remote'"),
            0,
            "换号清远端订阅"
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM articles WHERE remote_id IS NOT NULL"
            ),
            0,
            "换号清绑定"
        );
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM sync_queue"),
            0,
            "换号清队列"
        );
        assert_eq!(
            sync_state::last_sync_ts(&conn).unwrap().unwrap_or(0),
            0,
            "时间戳游标重置"
        );
        assert_eq!(
            sync_state::last_sync_entry_id(&conn).unwrap().unwrap_or(0),
            0,
            "Fever 条目游标重置"
        );
        assert_eq!(
            sync_state::fever_history_state(&conn).unwrap(),
            sync_state::FeverHistoryState::default(),
            "Fever 历史状态回 Unknown（不继承旧 Complete/页游标）"
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM sync_cursors WHERE key LIKE 'zero_binding_discovery:%'"
            ),
            0,
            "换号必须清旧账号的订阅发现节流键"
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM sync_cursors WHERE key LIKE 'binding_incomplete:%'"
            ),
            0,
            "换号必须清旧账号的绑定不完整标记"
        );
        assert!(
            feed_tombstones_for(&conn, &old_key).is_empty(),
            "旧账号删除墓碑不得压制新账号订阅导入"
        );
        assert!(
            crate::endpoint_resolve::cached_base(&conn, "greader", "http://old.example").is_none(),
            "旧端点缓存清除"
        );
        assert_eq!(sync_state::sync_generation(&conn).unwrap(), 1);
    }

    /// OPT-006：两个保存并发——迟到的验证（旧代际计划）不得覆盖较新保存。
    #[test]
    fn concurrent_save_with_stale_generation_is_rejected_and_newer_state_kept() {
        let mut conn = conn();
        seed_old_account(&conn);
        seed_remote(&conn);

        // 保存 A 在验证前捕获代际 0（迟到者）
        let stale_plan = plan_now(
            &conn,
            true,
            "fever",
            "http://late.example",
            "late-user",
            "late-pw",
        );
        // 保存 B 先完成（代际 0 → 1）
        let winner_plan = plan_now(
            &conn,
            true,
            "greader",
            "http://winner.example",
            "win-user",
            "win-pw",
        );
        commit_account_settings(
            &mut conn,
            &winner_plan,
            "http://winner.example",
            crate::credentials::encrypt_secret,
        )
        .unwrap();
        // 保存 A 迟到提交：必须整体拒绝，不得覆盖 B
        let err = commit_account_settings(
            &mut conn,
            &stale_plan,
            "http://late.example",
            crate::credentials::encrypt_secret,
        )
        .expect_err("迟到保存必须被代际复核拒绝");
        assert_eq!(err.code, "staleAccountSave");

        assert_eq!(
            settings::get(&conn, "greader_endpoint").unwrap().unwrap(),
            "http://winner.example",
            "较新保存的地址必须保持"
        );
        assert_eq!(
            settings::get(&conn, "greader_username").unwrap().unwrap(),
            "win-user"
        );
        assert_eq!(
            settings::get(&conn, "greader_password").unwrap().unwrap(),
            "win-pw"
        );
        assert_eq!(
            sync_state::sync_generation(&conn).unwrap(),
            1,
            "代际只被较新保存推进一次"
        );
    }

    /// R1：断开的清理与凭据清空在**同一短事务**——任一步失败整体回滚（远端数据/
    /// 旧配置不被半清）。
    #[test]
    fn disconnect_failure_rolls_back_cleanup_and_settings() {
        let mut conn = conn();
        seed_old_account(&conn);
        seed_remote(&conn);

        let failure: fn(&str) -> AppResult<String> =
            |_| Err(AppError::new("credentialEncrypt", "注入的 DPAPI 失败"));
        let err =
            commit_disconnect(&mut conn, 0, failure).expect_err("清空密码加密失败必须整体失败");
        assert_eq!(err.code, "credentialEncrypt");

        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM feeds WHERE origin = 'remote'"),
            1,
            "清理必须随事务回滚"
        );
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sync_queue"), 1);
        assert_eq!(
            settings::get(&conn, "greader_endpoint").unwrap().unwrap(),
            "http://old.example"
        );
        assert_eq!(
            settings::get(&conn, "greader_password").unwrap().unwrap(),
            "old-pw"
        );
        assert_eq!(
            sync_state::sync_generation(&conn).unwrap(),
            0,
            "失败不得推进代际"
        );
    }

    /// 断开成功：远端数据清理 + 凭据清空提交（本地直连保留由既有 e2e 锁）。
    /// OPT-006：同一事务重置 Fever 历史、清端点缓存并推进代际。
    #[test]
    fn disconnect_success_clears_and_purges() {
        let mut conn = conn();
        seed_old_account(&conn);
        seed_remote(&conn);
        let old_key = crate::sync::account_key("greader", "http://old.example", "old-user");
        sync_state::set_fever_history_state(
            &conn,
            &sync_state::FeverHistoryState {
                complete: false,
                next_max_id: Some(55),
            },
        )
        .unwrap();
        sync_state::mark_zero_binding_discovery_attempt(&conn, "old-account", 1234).unwrap();
        sync_state::mark_binding_incomplete(&conn, "old-account").unwrap();
        tombstones::put(
            &conn,
            &old_key,
            "feed",
            &normalize_url("http://old.example/gone.xml"),
            None,
        )
        .unwrap();
        crate::endpoint_resolve::remember_base(
            &conn,
            "greader",
            "http://old.example",
            "http://old.example",
        )
        .unwrap();

        let (feeds, _) =
            commit_disconnect(&mut conn, 0, crate::credentials::encrypt_secret).unwrap();
        assert_eq!(feeds, 1);
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM feeds WHERE origin = 'remote'"),
            0
        );
        assert!(matches!(crate::sync::read_credentials(&conn), Ok(None)));
        assert_eq!(
            sync_state::fever_history_state(&conn).unwrap(),
            sync_state::FeverHistoryState::default(),
            "断开必须把 Fever 历史状态回 Unknown"
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM sync_cursors WHERE key LIKE 'zero_binding_discovery:%'"
            ),
            0,
            "断开必须清订阅发现节流键"
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM sync_cursors WHERE key LIKE 'binding_incomplete:%'"
            ),
            0,
            "断开必须清绑定不完整标记"
        );
        assert!(
            crate::endpoint_resolve::cached_base(&conn, "greader", "http://old.example").is_none(),
            "断开清端点缓存"
        );
        assert_eq!(
            sync_state::sync_generation(&conn).unwrap(),
            1,
            "断开推进代际"
        );
        assert!(
            !feed_tombstones_for(&conn, &old_key).is_empty(),
            "断开不清删除墓碑（重连同一账号仍须防复活）"
        );
    }

    /// R1 P2 恢复负例：损坏密文 → 读取 Err（不得当未配置）；
    /// 断开（不读旧密码）→ 清空 → 完整凭据重新提交 → 恢复可读。
    #[test]
    fn corrupt_cipher_recovers_via_disconnect_then_reconnect() {
        let mut conn = conn();
        seed_old_account(&conn);
        conn.execute(
            "UPDATE settings SET value = 'dpapi:@@corrupt@@' WHERE key = 'greader_password'",
            [],
        )
        .unwrap();
        assert!(
            crate::sync::read_credentials(&conn).is_err(),
            "损坏密文必须 Err，不得吞成未配置"
        );

        commit_disconnect(&mut conn, 0, crate::credentials::encrypt_secret).unwrap();
        assert!(matches!(crate::sync::read_credentials(&conn), Ok(None)));

        let commit_plan = plan_now(
            &conn,
            false,
            "greader",
            "http://new.example",
            "new-user",
            "new-pw",
        );
        commit_account_settings(
            &mut conn,
            &commit_plan,
            "http://new.example",
            crate::credentials::encrypt_secret,
        )
        .unwrap();
        let c = crate::sync::read_credentials(&conn).unwrap().unwrap();
        assert_eq!(c.3, "new-pw", "重配后凭据恢复可读");
    }

    /// R1 P2：保存计划的读取错误必须原样上抛——不得当「首次连接」继续写新账号。
    #[test]
    fn save_plan_rejects_read_error_instead_of_first_connect() {
        let err = resolve_save_plan(
            Err(AppError::new("credentialDecrypt", "凭据损坏")),
            "greader",
            "http://new.example",
            "new-user",
            "new-pw",
            0,
        )
        .unwrap_err();
        assert_eq!(err.code, "credentialDecrypt");
    }

    #[test]
    fn save_plan_blank_password_needs_existing_credentials() {
        let err = resolve_save_plan(Ok(None), "greader", "http://x", "u", "", 0).unwrap_err();
        assert_eq!(err.code, "validate");
        assert_eq!(err.message, "请填写密码");
    }

    #[test]
    fn save_plan_rejects_endpoint_with_embedded_userinfo() {
        for bad in [
            "https://alice:secret@reader.example/api",
            "https://alice@reader.example",
            "https://@reader.example",
            "foo:alice:secret@reader.example",
        ] {
            let err = resolve_save_plan(Ok(None), "greader", bad, "u", "pw", 0)
                .expect_err(&format!("内嵌 userinfo 的同步地址必须拒绝: {bad}"));
            assert_eq!(err.code, "validate", "{bad}");
        }
    }

    #[test]
    fn save_plan_first_connect_flags_and_trim() {
        let p = resolve_save_plan(Ok(None), "greader", " http://x ", " u ", " pw ", 7).unwrap();
        assert_eq!(p.endpoint, "http://x");
        assert_eq!(p.username, "u");
        assert_eq!(p.password, "pw");
        assert!(p.old_was_empty && !p.identity_changed && !p.password_changed);
        assert_eq!(p.expected_generation, 7, "代际随计划捕获");
    }

    /// R2 ①：规范化服务器根必须保留 **scheme/host/有效端口/basepath**——只消除
    /// 等价默认端口（http:80 / https:443）与尾斜杠；同 host 不同 port 是不同身份，
    /// 空密码必须拒绝（防旧密码发给另一台服务）。
    #[test]
    fn save_plan_identity_keeps_port_and_basepath() {
        let old = Some((
            "greader".to_string(),
            "http://h.example:8080".to_string(),
            "user-a".to_string(),
            "pw-a".to_string(),
        ));
        // 仅端口不同 + 空密码 → 拒绝（RED 判别：修前被当同身份复用旧密码）
        assert!(
            resolve_save_plan(
                Ok(old.clone()),
                "greader",
                "http://h.example:8081",
                "user-a",
                "",
                0
            )
            .is_err(),
            "同 host 不同 port 必须按换号处理"
        );
        // basepath 不同 → 拒绝
        assert!(
            resolve_save_plan(
                Ok(old.clone()),
                "greader",
                "http://h.example:8080/other",
                "user-a",
                "",
                0
            )
            .is_err(),
            "不同 basepath 必须按换号处理"
        );
        // 显式新密码时允许（正常换号），且 password_supplied 标记为真
        let p = resolve_save_plan(
            Ok(old),
            "greader",
            "http://h.example:8081",
            "user-a",
            "pw-new",
            0,
        )
        .unwrap();
        assert!(p.identity_changed && p.password_supplied);

        // 等价默认端口：显式 :80 与省略等价（http）；https:443 同理
        let old80 = Some((
            "greader".to_string(),
            "http://h.example:80".to_string(),
            "user-a".to_string(),
            "pw-a".to_string(),
        ));
        let ok =
            resolve_save_plan(Ok(old80), "greader", "http://H.example", "user-a", "", 0).unwrap();
        assert!(!ok.identity_changed, "显式默认端口与省略必须等价");
        assert!(!ok.password_supplied, "空密码标记为未提供");
        let old443 = Some((
            "greader".to_string(),
            "https://h.example:443/a".to_string(),
            "user-a".to_string(),
            "pw-a".to_string(),
        ));
        let ok2 = resolve_save_plan(
            Ok(old443),
            "greader",
            "https://h.example/a/",
            "user-a",
            "",
            0,
        )
        .unwrap();
        assert!(!ok2.identity_changed, "https 默认端口 + 尾斜杠必须等价");
    }

    /// R2 ①：显式激活即使身份相同也必须重新输入密码（plan 侧标记）。
    #[test]
    fn save_plan_marks_password_supplied_for_activation_gate() {
        let old = Some((
            "greader".to_string(),
            "http://a.example".to_string(),
            "user-a".to_string(),
            "pw-a".to_string(),
        ));
        let blank = resolve_save_plan(
            Ok(old.clone()),
            "greader",
            "http://a.example",
            "user-a",
            "",
            0,
        )
        .unwrap();
        assert!(!blank.password_supplied);
        let fresh =
            resolve_save_plan(Ok(old), "greader", "http://a.example", "user-a", "pw-x", 0).unwrap();
        assert!(fresh.password_supplied);
    }

    /// OPT-006 R1 P1：空密码只允许**同一身份**复用旧密码；新身份（协议/规范化
    /// 服务器根/用户名任一变化）必须先重新输入密码——后端在 HTTP 前拒绝，
    /// 绝不把旧账号密码发给新地址（防「新地址 + 旧密码」拼接）。
    #[test]
    fn save_plan_blank_password_rejects_new_identity() {
        let old = Some((
            "greader".to_string(),
            "http://a.example".to_string(),
            "user-a".to_string(),
            "pw-a".to_string(),
        ));
        // 地址变化
        let err = resolve_save_plan(
            Ok(old.clone()),
            "greader",
            "http://b.example",
            "user-a",
            "",
            0,
        )
        .unwrap_err();
        assert_eq!(err.code, "validate");
        assert!(
            err.message.contains("密码"),
            "错误应指明需重新输入密码：{err}"
        );
        // 用户名变化
        assert!(resolve_save_plan(
            Ok(old.clone()),
            "greader",
            "http://a.example",
            "user-b",
            "",
            0
        )
        .is_err());
        // 协议变化
        assert!(resolve_save_plan(
            Ok(old.clone()),
            "fever",
            "http://a.example",
            "user-a",
            "",
            0
        )
        .is_err());
        // 尾斜杠/主机大小写差异仍算同一身份（规范化服务器根）→ 允许复用
        let ok =
            resolve_save_plan(Ok(old), "greader", "http://A.example/", "user-a", "", 0).unwrap();
        assert_eq!(ok.password, "pw-a");
        assert!(!ok.identity_changed);
    }

    /// OPT-006 R1 P2：普通保存（同账号只改密码）不得清理待确认连接建议——
    /// 建议的消费只发生在携带 activation 版本的专用激活提交里。
    #[test]
    fn normal_save_preserves_pending_suggestion() {
        let mut conn = conn();
        seed_old_account(&conn);
        let suggestion = crate::connection_suggestion::ConnectionConfig {
            sync_protocol: Some("greader".into()),
            greader_endpoint: Some("http://b.example".into()),
            greader_username: Some("user-b".into()),
        };
        let _ = crate::connection_suggestion::store_pending_connection(&conn, &suggestion).unwrap();

        save_account_for_test(
            &mut conn,
            "greader",
            "http://old.example",
            "old-user",
            "new-pw",
            "http://old.example",
        )
        .unwrap();

        let raw = settings::get(&conn, "pending_connection_config")
            .unwrap()
            .unwrap_or_default();
        assert!(
            raw.contains("user-b"),
            "无关保存（同账号改密码）不得清掉待确认建议：{raw}"
        );
    }

    fn suggestion(
        protocol: &str,
        endpoint: &str,
        user: &str,
    ) -> crate::connection_suggestion::ConnectionConfig {
        crate::connection_suggestion::ConnectionConfig {
            sync_protocol: Some(protocol.into()),
            greader_endpoint: Some(endpoint.into()),
            greader_username: Some(user.into()),
        }
    }

    /// R1 P2：激活提交的 CAS——携带版本与当前建议不符（期间被新导入替换）/
    /// 身份不一致 / 无建议，一律**整体拒绝**：活动配置保持原样、当前建议保持
    /// （新 C 绝不被旧 B 的迟到激活消费）、代际不推进。
    #[test]
    fn activation_commit_rejects_stale_version_and_keeps_newer_suggestion() {
        let mut conn = conn();
        seed_old_account(&conn);
        let v_b = crate::connection_suggestion::store_pending_connection(
            &conn,
            &suggestion("greader", "http://b.example", "user-b"),
        )
        .unwrap();
        // 期间新导入 C 覆盖建议（版本 +1）
        let v_c = crate::connection_suggestion::store_pending_connection(
            &conn,
            &suggestion("greader", "http://c.example", "user-c"),
        )
        .unwrap();
        assert!(v_c > v_b, "每次导入必须换新版本");

        // ① 迟到 B 激活（旧版本）：整体拒绝，不得消费 C
        let mut late = plan_now(&conn, true, "greader", "http://b.example", "user-b", "pw-b");
        late.activate_pending = Some(v_b);
        let err = commit_account_settings(
            &mut conn,
            &late,
            "http://b.example",
            crate::credentials::encrypt_secret,
        )
        .expect_err("迟到激活必须整体拒绝");
        assert_eq!(err.code, "staleActivation");
        assert_eq!(
            settings::get(&conn, "greader_endpoint").unwrap().unwrap(),
            "http://old.example",
            "拒绝时活动配置必须保持原样"
        );
        let raw = settings::get(&conn, "pending_connection_config")
            .unwrap()
            .unwrap_or_default();
        assert!(raw.contains("c.example"), "新建议 C 不得被消费：{raw}");
        assert_eq!(
            sync_state::sync_generation(&conn).unwrap(),
            0,
            "拒绝不得推进代际"
        );

        // ② 身份不一致（保存目标 D，token 指向 C 的建议）同样拒绝
        let mut mismatch = plan_now(&conn, true, "greader", "http://d.example", "user-d", "pw-d");
        mismatch.activate_pending = Some(v_c);
        assert_eq!(
            commit_account_settings(
                &mut conn,
                &mismatch,
                "http://d.example",
                crate::credentials::encrypt_secret
            )
            .unwrap_err()
            .code,
            "staleActivation"
        );
        assert!(settings::get(&conn, "pending_connection_config")
            .unwrap()
            .unwrap_or_default()
            .contains("c.example"));

        // ③ 无建议时携带 token：拒绝
        crate::connection_suggestion::clear_pending_connection(&conn).unwrap();
        let mut none_token = plan_now(&conn, true, "greader", "http://c.example", "user-c", "pw-c");
        none_token.activate_pending = Some(v_c);
        assert_eq!(
            commit_account_settings(
                &mut conn,
                &none_token,
                "http://c.example",
                crate::credentials::encrypt_secret
            )
            .unwrap_err()
            .code,
            "staleActivation"
        );
    }

    /// R1 P2 正例：版本与身份都匹配时才消费，激活提交正常落地。
    #[test]
    fn activation_commit_consumes_when_version_and_identity_match() {
        let mut conn = conn();
        seed_old_account(&conn);
        let v = crate::connection_suggestion::store_pending_connection(
            &conn,
            &suggestion("greader", "http://b.example", "user-b"),
        )
        .unwrap();
        let mut plan = plan_now(&conn, true, "greader", "http://b.example", "user-b", "pw-b");
        plan.activate_pending = Some(v);
        commit_account_settings(
            &mut conn,
            &plan,
            "http://b.example",
            crate::credentials::encrypt_secret,
        )
        .unwrap();
        assert_eq!(
            settings::get(&conn, "greader_endpoint").unwrap().unwrap(),
            "http://b.example"
        );
        assert!(
            crate::connection_suggestion::read_pending_suggestion(&conn)
                .unwrap()
                .is_none(),
            "CAS 命中才消费建议"
        );
        assert_eq!(sync_state::sync_generation(&conn).unwrap(), 1);
    }

    /// 密码留空复用旧密码（同身份）；用户名留空回落旧值、显式输入以本次为准（P3[3] 语义保持）。
    /// OPT-006：仅尾斜杠/大小写差异不算换号；密码变化 ≠ 身份变化。
    /// R1：用户名变化属于换号——空密码路径已被拒绝（见
    /// `save_plan_blank_password_rejects_new_identity`），本用例以显式新密码验证优先级。
    #[test]
    fn save_plan_reuses_password_and_username_when_blank() {
        let old = Some((
            "greader".to_string(),
            "http://Old.example/".to_string(),
            "old-user".to_string(),
            "old-pw".to_string(),
        ));
        let p =
            resolve_save_plan(Ok(old.clone()), "greader", "http://old.example", "", "", 0).unwrap();
        assert_eq!(p.endpoint, "http://old.example");
        assert_eq!(p.username, "old-user");
        assert_eq!(p.password, "old-pw");
        assert!(
            !p.identity_changed,
            "仅尾斜杠/主机大小写差异不算换号（规范化服务器根）"
        );
        assert!(!p.password_changed);

        let p2 = resolve_save_plan(
            Ok(old),
            "greader",
            "http://old.example",
            "new-user",
            "new-pw",
            0,
        )
        .unwrap();
        assert_eq!(p2.username, "new-user", "显式用户名不被旧值覆盖");
        assert!(p2.identity_changed, "用户名变化 = 换号");
    }

    /// OPT-006：同账号改密码 → password_changed=true 且 identity_changed=false。
    #[test]
    fn save_plan_password_change_is_not_identity_change() {
        let old = Some((
            "greader".to_string(),
            "http://old.example".to_string(),
            "old-user".to_string(),
            "old-pw".to_string(),
        ));
        let p = resolve_save_plan(
            Ok(old),
            "greader",
            "http://old.example",
            "old-user",
            "new-pw",
            3,
        )
        .unwrap();
        assert!(p.password_changed, "密码变化必须标记（推进代际）");
        assert!(!p.identity_changed, "密码不属于身份——不得清数据");
        assert_eq!(p.expected_generation, 3);
    }

    #[test]
    fn save_plan_full_new_account_marks_changed() {
        let old = Some((
            "greader".to_string(),
            "http://old.example".to_string(),
            "old-user".to_string(),
            "old-pw".to_string(),
        ));
        let p = resolve_save_plan(
            Ok(old),
            "fever",
            "http://new.example",
            "new-user",
            "new-pw",
            0,
        )
        .unwrap();
        assert!(p.identity_changed && !p.old_was_empty && !p.password_changed);
    }

    /// 断开→重连的墓碑身份见证：重连同身份保留墓碑（TASK-055）；断开后连接
    /// 不同身份 → 清理 feed 墓碑（对齐 identity_changed 路径）。带 key 的分类
    /// 墓碑按 v24 隔离保留——异账号本就不互相压制，也不互删。
    /// 判别力：删掉断开侧的见证写入或 old_was_empty 分支的比对，末段断言即红。
    #[test]
    fn disconnect_reconnect_clears_feed_tombstones_only_for_new_identity() {
        let mut conn = conn();
        save_account_for_test(
            &mut conn,
            "greader",
            "http://a.example",
            "user-a",
            "pw-a",
            "http://a.example",
        )
        .unwrap();
        let key_a = crate::sync::account_key("greader", "http://a.example", "user-a");
        tombstones::put(
            &conn,
            &key_a,
            "feed",
            &normalize_url("http://a.example/feed.xml"),
            None,
        )
        .unwrap();
        tombstones::put(&conn, &key_a, "folder", "A已删", None).unwrap();

        disconnect_for_test(&mut conn).unwrap();
        assert_eq!(
            settings::get(&conn, LAST_DISCONNECTED_ACCOUNT_KEY)
                .unwrap()
                .as_deref(),
            Some(key_a.as_str()),
            "断开必须记录断开前身份指纹"
        );

        // 重连同身份（端点等价形态经 normalized_server_root 归并）：墓碑保留。
        save_account_for_test(
            &mut conn,
            "greader",
            "http://a.example/",
            "user-a",
            "pw-a2",
            "http://a.example",
        )
        .unwrap();
        assert!(
            !feed_tombstones_for(&conn, &key_a).is_empty(),
            "重连同一身份不得清理墓碑（TASK-055 防复活）"
        );

        // 断开后连接不同身份：feed 墓碑清理；A 的分类墓碑按 key 隔离保留。
        disconnect_for_test(&mut conn).unwrap();
        save_account_for_test(
            &mut conn,
            "greader",
            "http://a.example",
            "user-b",
            "pw-b",
            "http://a.example",
        )
        .unwrap();
        assert!(
            feed_tombstones_for(&conn, &key_a).is_empty(),
            "断开→新身份必须清理遗留订阅墓碑（否则 A 的删除意图压制 B 的同 URL 订阅）"
        );
        let key_b = crate::sync::account_key("greader", "http://a.example", "user-b");
        assert!(
            folder_tombstones_for(&conn, &key_a)
                .iter()
                .any(|label| label == "A已删"),
            "分类墓碑按 key 隔离保留（对 A 的 pull 仍防复活）"
        );
        assert!(
            !folder_tombstones_for(&conn, &key_b)
                .iter()
                .any(|label| label == "A已删"),
            "A 的分类墓碑对 B 不生效（tombstones 按 key 过滤）"
        );
    }
}

/* ============================================================
OPT-009 B3 单元测试：订阅写回能力矩阵与账号限定回执
============================================================ */
#[cfg(test)]
mod opt009_b3_tests {
    use super::*;

    fn conn() -> rusqlite::Connection {
        crate::storage::open_in_memory().unwrap()
    }

    fn seed_creds(c: &rusqlite::Connection, protocol: &str, user: &str) {
        settings::set(c, "sync_protocol", protocol).unwrap();
        settings::set(c, "greader_endpoint", "http://b3.example").unwrap();
        settings::set(c, "greader_username", user).unwrap();
        settings::set(c, "greader_password", "pw-b3").unwrap();
    }

    /// B3 契约：`SubscriptionWriteSupport` 的 serde 名称即前后端契约
    /// （src/lib/api.ts 的同名联合类型必须与其逐字一致）。
    #[test]
    fn capability_enum_serde_names_are_the_contract() {
        assert_eq!(
            serde_json::to_value(SubscriptionWriteSupport::Supported).unwrap(),
            serde_json::json!("Supported")
        );
        assert_eq!(
            serde_json::to_value(SubscriptionWriteSupport::LocalOnly).unwrap(),
            serde_json::json!("LocalOnly")
        );
        assert_eq!(
            serde_json::to_value(SubscriptionWriteSupport::Unsupported).unwrap(),
            serde_json::json!("Unsupported")
        );
    }

    /// B3：能力矩阵三态（GReader / Fever / 未连接）逐动作断言，且每个动作
    /// 带非空如实说明；已知限制清单覆盖 B2 登记的五项。
    /// 判别力：把「无操作 Ok」式实现（全 Supported）、或漏掉 Fever 的
    /// local-only 投影接入矩阵，本用例即红。
    #[test]
    fn capabilities_greader_fever_and_unconnected() {
        use SubscriptionWriteSupport as W;

        let g = subscription_capabilities_for(Some("greader"));
        assert!(g.connected);
        assert_eq!(g.protocol.as_deref(), Some("greader"));
        assert_eq!(
            (
                g.subscribe.support,
                g.edit_title.support,
                g.move_folder.support,
                g.unsubscribe.support,
                g.rename_folder.support,
                g.delete_folder.support,
                g.empty_folder_remote.support,
            ),
            (
                W::Supported,
                W::Supported,
                W::Supported,
                W::Supported,
                W::Supported,
                W::Supported,
                W::Unsupported
            ),
            "GReader：写端点动作全部 Supported；空分类远端表达两协议都不存在 → Unsupported"
        );
        assert_eq!(
            g.overview, "GReader 会写回新增、编辑、移动、退订与分类变更；分类按成员逐源处理。",
            "GReader 主句必须保持用户口径"
        );
        for c in [
            &g.subscribe,
            &g.edit_title,
            &g.move_folder,
            &g.unsubscribe,
            &g.rename_folder,
            &g.delete_folder,
            &g.empty_folder_remote,
        ] {
            assert!(!c.detail.is_empty(), "逐动作说明必须非空");
        }
        let codes: Vec<&str> = g.limitations.iter().map(|l| l.code.as_str()).collect();
        for required in [
            "folder_member_wire",
            "empty_folder_local_only",
            "folder_commands_defer_push",
            "unsubscribe_400_tolerance",
            "non_idempotent_quickadd",
        ] {
            assert!(
                codes.contains(&required),
                "限制清单必须包含 B2 登记项 {required}：{codes:?}"
            );
        }
        assert!(g.limitations.iter().all(|l| !l.detail.is_empty()));
        assert!(
            g.limitations.iter().all(|l| {
                !["墓碑", "label", "no-op", "400", "404", "quick_add"]
                    .iter()
                    .any(|term| l.detail.contains(term))
            }),
            "限制清单不得暴露内部实现词：{:?}",
            g.limitations.iter().map(|l| &l.detail).collect::<Vec<_>>()
        );
        // B3 文案本体（前端确认弹窗与摘要卡直接消费这些句子的关键语义；
        // 组件测试只验证接线，文案由这里锁定）
        assert!(
            g.unsubscribe.detail.contains("退订") && g.unsubscribe.detail.contains("离线"),
            "退订说明必须承载「账户退订 + 离线可重试」：{}",
            g.unsubscribe.detail
        );
        assert!(
            g.unsubscribe.detail.contains("重启"),
            "退订说明必须承载「重启后可重试」：{}",
            g.unsubscribe.detail
        );
        assert!(
            g.delete_folder.detail.contains("成员"),
            "分类删除说明必须承载「成员逐源退订」：{}",
            g.delete_folder.detail
        );
        assert!(
            g.empty_folder_remote.detail.contains("空分类"),
            "空分类说明必须点名空分类边界：{}",
            g.empty_folder_remote.detail
        );

        let f = subscription_capabilities_for(Some("fever"));
        assert!(f.connected);
        assert_eq!(f.protocol.as_deref(), Some("fever"));
        assert_eq!(
            (
                f.subscribe.support,
                f.edit_title.support,
                f.move_folder.support,
                f.unsubscribe.support,
                f.rename_folder.support,
                f.delete_folder.support,
                f.empty_folder_remote.support,
            ),
            (
                W::LocalOnly,
                W::LocalOnly,
                W::LocalOnly,
                W::LocalOnly,
                W::LocalOnly,
                W::LocalOnly,
                W::Unsupported
            ),
            "Fever：无写订阅端点 → 全部 LocalOnly（不冒充远端完成）；空分类 → Unsupported"
        );
        assert!(
            f.overview.contains("仅同步阅读状态") && f.overview.contains("只保存在本机"),
            "Fever 概述必须点明阅读状态与本地边界：{}",
            f.overview
        );

        let n = subscription_capabilities_for(None);
        assert!(!n.connected);
        assert!(n.protocol.is_none());
        assert_eq!(
            (
                n.subscribe.support,
                n.unsubscribe.support,
                n.rename_folder.support,
                n.empty_folder_remote.support,
            ),
            (W::LocalOnly, W::LocalOnly, W::LocalOnly, W::Unsupported),
            "未连接：本地动作照常但不产生远端写回 → LocalOnly；空分类远端表达 Unsupported"
        );
    }

    /// AddFeed 的 Fever 分支只能显示本地边界，不得继承未连接的“同步页确认”承诺。
    #[test]
    fn fever_capability_copy_never_promises_account_push() {
        let f = subscription_capabilities_for(Some("fever"));
        assert_eq!(
            f.overview,
            "Fever 仅同步阅读状态；订阅与分类改动只保存在本机。"
        );
        for detail in [
            &f.subscribe.detail,
            &f.edit_title.detail,
            &f.move_folder.detail,
            &f.unsubscribe.detail,
            &f.rename_folder.detail,
            &f.delete_folder.detail,
            &f.empty_folder_remote.detail,
        ] {
            assert!(
                detail.contains("本机") || detail.contains("本地"),
                "Fever 逐动作说明必须点明本地边界：{detail}"
            );
            assert!(
                !detail.contains("推送") && !detail.contains("同步页"),
                "Fever 不得出现后续推送/同步页承诺：{detail}"
            );
        }
    }

    /// 未连接时只能描述可选的未来动作；不能复用 GReader 的本次同步承诺。
    #[test]
    fn unconnected_copy_uses_optional_future_action() {
        let n = subscription_capabilities_for(None);
        assert!(n.overview.contains("连接后可在「同步本地订阅」中确认推送"));
        assert!(!n.overview.contains("自动同步"));
        assert!(!n.overview.contains("请在同步页"));
        assert!(!n.subscribe.detail.contains("自动同步"));
        assert!(!n.subscribe.detail.contains("请在同步页"));
    }

    /// GReader 的 AddFeed 只承诺“本次新增”，不得声称会推送已有本地订阅。
    #[test]
    fn greader_copy_scopes_push_to_current_subscription() {
        let g = subscription_capabilities_for(Some("greader"));
        assert_eq!(
            g.overview,
            "GReader 会写回新增、编辑、移动、退订与分类变更；分类按成员逐源处理。"
        );
        assert!(g.subscribe.detail.contains("会添加到同步账户"));
        assert!(!g.subscribe.detail.contains("已有本地订阅"));
        assert!(!g.subscribe.detail.contains("自动同步"));
    }

    /// Fever 的 AddFeed 文案不得夹带连接后的通用承诺或账户开关字样。
    #[test]
    fn fever_copy_has_no_connection_or_account_switch_claims() {
        let f = subscription_capabilities_for(Some("fever"));
        let all = [
            &f.overview,
            &f.subscribe.detail,
            &f.edit_title.detail,
            &f.move_folder.detail,
            &f.unsubscribe.detail,
            &f.rename_folder.detail,
            &f.delete_folder.detail,
            &f.empty_folder_remote.detail,
        ];
        for text in all {
            assert!(
                !text.contains("连接同步服务后"),
                "Fever 不得继承未连接提示：{text}"
            );
            assert!(
                !text.contains("同步到账户"),
                "Fever 不得出现账户开关承诺：{text}"
            );
            assert!(
                !text.contains("同步页"),
                "Fever 不得承诺后续同步页动作：{text}"
            );
        }
    }

    /// 未连接文案只描述“连接之后可确认”，不得声称会自动推送。
    #[test]
    fn unconnected_copy_never_claims_automatic_push() {
        let n = subscription_capabilities_for(None);
        assert!(n.overview.contains("连接后可在「同步本地订阅」中确认推送"));
        assert!(!n.overview.contains("自动推送"));
        for detail in [
            &n.subscribe.detail,
            &n.edit_title.detail,
            &n.move_folder.detail,
            &n.unsubscribe.detail,
            &n.rename_folder.detail,
            &n.delete_folder.detail,
        ] {
            assert!(
                !detail.contains("自动推送"),
                "未连接不得承诺自动推送：{detail}"
            );
        }
    }

    /// GReader 的开关承诺只覆盖本次新增，不得暗示会补推已有本地订阅。
    #[test]
    fn greader_copy_never_implies_existing_local_subscriptions() {
        let g = subscription_capabilities_for(Some("greader"));
        assert!(g.subscribe.detail.contains("会添加到同步账户"));
        assert!(!g.subscribe.detail.contains("已有"));
        assert!(!g.overview.contains("已有"));
    }

    /// B3：凭据读取失败（坏密文）必须 Err——不得折叠成「未连接」让 UI 误报
    /// 「不会写回远端」（OPT-014 R1 同款失败关闭纪律）。
    #[test]
    fn capabilities_and_stats_fail_closed_on_corrupt_credentials() {
        let c = conn();
        seed_creds(&c, "greader", "u");
        c.execute(
            "UPDATE settings SET value = 'dpapi:@@corrupt@@' WHERE key = 'greader_password'",
            [],
        )
        .unwrap();
        assert!(
            subscription_capabilities_from_conn(&c).is_err(),
            "能力矩阵：凭据损坏必须可见错误（不得当未连接）"
        );
        assert!(
            subscription_outbox_stats_from_conn(&c).is_err(),
            "回执统计：凭据损坏必须可见错误（不得静默返回 0）"
        );
    }

    /// B3：回执统计三态——未连接全零（无当前账号，计数无归属）；连接后按
    /// **当前账号**限定（换号后旧账号暂停项不可见；身份切换清账只发生在账号
    /// 提交内核，见 opt009_phaseb3_e2e——本用例 seed_creds 直写凭据，行保留，
    /// 只锁「统计按当前账号 key 过滤」的读取面）；表级读取
    /// 失败必须 Err。
    /// 判别力：全库口径实现下「换号后 pending 应为 0」的断言即红。
    #[test]
    fn outbox_stats_three_states_and_account_scoped() {
        // 未连接：无当前账号 → 全零（不是「静默撒谎」，计数本就无归属）
        let c = conn();
        let s = subscription_outbox_stats_from_conn(&c).unwrap();
        assert_eq!((s.pending, s.failed, s.local_only), (0, 0, 0));

        // 账号 A（greader · u）：入队一条退订意图 → 统计可见
        seed_creds(&c, "greader", "u");
        let ctx = crate::sync::current_account(&c).unwrap().unwrap();
        outbox::enqueue_subscribe(
            &c,
            ctx.generation,
            &ctx.key,
            "http://b3.example/rss",
            None,
            None,
        )
        .unwrap();
        assert_eq!(subscription_outbox_stats_from_conn(&c).unwrap().pending, 1);

        // 换号（用户名变化 = 不同账号）：A 的行暂停，不得混入 B 的计数
        seed_creds(&c, "greader", "u2");
        let s_b = subscription_outbox_stats_from_conn(&c).unwrap();
        assert_eq!(
            (s_b.pending, s_b.failed, s_b.local_only),
            (0, 0, 0),
            "异账号暂停的队项不得混入当前账号（全库口径实现会红）"
        );

        // 回原账号：同 key 重新在场即恢复可见（seed_creds 绕过提交内核，行未被
        // 清账；真实路径的身份切换清账在 opt009_phaseb3_e2e 锁定）
        seed_creds(&c, "greader", "u");
        assert_eq!(subscription_outbox_stats_from_conn(&c).unwrap().pending, 1);

        // 表级读取失败：必须 Err（不得静默返回 0 冒充「无待办」）
        c.execute("DROP TABLE subscription_outbox", []).unwrap();
        assert!(subscription_outbox_stats_from_conn(&c).is_err());
    }
}

/// OPT-008C：缓存清理回执文案/计数口径（AI 分支必须报 ai_cleared）。
#[cfg(test)]
mod cache_cleanup_receipt_tests {
    use super::cache_cleanup_receipt;

    #[test]
    fn ai_scope_reports_ai_cleared_count_not_deleted() {
        assert_eq!(
            cache_cleanup_receipt(30, "ai", 0, 3),
            "已清理 30 天前文章的 AI 摘要与翻译缓存 3 篇",
            "scope=ai 必须报被清 AI 的条目数（deleted 恒为 0，不得混用）"
        );
        assert_eq!(
            cache_cleanup_receipt(30, "ai", 9, 1),
            "已清理 30 天前文章的 AI 摘要与翻译缓存 1 篇",
            "回执文案与 ai_cleared 实际对象一致"
        );
    }

    #[test]
    fn articles_scope_reports_deleted_count_and_retention_wording() {
        assert_eq!(
            cache_cleanup_receipt(7, "articles", 2, 5),
            "已清理 7 天前的已读文章 2 篇（未读/收藏/待同步保留）",
            "scope=articles 报删除条目数并说明全部保留条件"
        );
    }
}

/// Fever 能力门不得伪装成写回成功，部分失败必须由结构化回执如实暴露。
#[cfg(test)]
mod local_sync_feeds_result_tests {
    use super::{super::subscription_write_back_supported, SyncLocalFeedsResult};

    #[test]
    fn partial_failure_is_not_full_success() {
        let report = crate::sync::SyncReport {
            pushed_feeds: 1,
            errors: vec!["订阅新增失败: HTTP 503".into()],
            ..Default::default()
        };

        let result = SyncLocalFeedsResult::from_report("greader", 2, &report);
        assert!(!result.ok, "部分失败不得返回全域成功");
        assert_eq!(result.failed, 1);
        assert_eq!(result.pushed, 1);
        assert_eq!(result.errors, report.errors);
        assert!(result.message.contains("1 项未同步"));

        let wire = serde_json::to_value(&result).unwrap();
        assert_eq!(wire["ok"], false);
        assert_eq!(wire["failed"], 1);
        assert_eq!(wire["writeBack"], true);
        assert_eq!(wire["errors"][0], "订阅新增失败: HTTP 503");
    }

    #[test]
    fn fever_is_local_only_and_never_claims_writeback() {
        assert!(!subscription_write_back_supported("fever"));
        assert!(subscription_write_back_supported("greader"));
        let result = SyncLocalFeedsResult::unsupported("fever");
        assert!(!result.ok);
        assert!(!result.write_back);
        assert_eq!(result.protocol.as_deref(), Some("fever"));
        assert_eq!(result.queued, 0);
        assert_eq!(result.pushed, 0);
        assert!(result.message.contains("不写回服务端"));
    }
}
