//! Synchronization intent state transitions are explicit repository transactions.
//! Queue states follow .agents/decisions.md.

use crate::contract::SyncQueuePayload;
use crate::storage::{
    now_ms,
    writer::{with_write_savepoint, write_transaction, writer_guard},
    ContractError, ErrorCode, Result,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

static DEQUEUE_CLAIMS: LazyLock<Mutex<HashMap<(String, i64), Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const DEQUEUE_CLAIM_TTL: Duration = Duration::from_secs(60);

fn claim_scope(conn: &Connection) -> String {
    conn.path()
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("<private:{:x}>", unsafe { conn.handle() as usize }))
}

fn release_claim(conn: &Connection, id: i64) {
    let key = (claim_scope(conn), id);
    DEQUEUE_CLAIMS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&key);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueItem {
    pub id: i64,
    pub article_id: i64,
    pub account_generation: i64,
    pub field: String,
    pub desired_state: bool,
    pub status: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub last_error_class: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}
fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<QueueItem> {
    Ok(QueueItem {
        id: row.get(0)?,
        article_id: row.get(1)?,
        account_generation: row.get(2)?,
        field: row.get(3)?,
        desired_state: row.get(4)?,
        status: row.get(5)?,
        attempts: row.get(6)?,
        last_error: row.get(7)?,
        last_error_class: row.get(8)?,
        created_at_ms: row.get(9)?,
        updated_at_ms: row.get(10)?,
    })
}
const COLUMNS:&str="id,article_id,account_generation,field,desired_state,status,attempts,last_error,last_error_class,created_at_ms,updated_at_ms";

pub fn enqueue(
    conn: &Connection,
    article_id: i64,
    field: &str,
    desired: bool,
    generation: i64,
    sync_in_scope: bool,
) -> Result<()> {
    with_write_savepoint(conn, "enqueue_article_intent", || {
        enqueue_in(conn, article_id, field, desired, generation, sync_in_scope)
    })
}

pub(crate) fn enqueue_in(
    conn: &Connection,
    article_id: i64,
    field: &str,
    desired: bool,
    generation: i64,
    sync_in_scope: bool,
) -> Result<()> {
    let (verified,bound):(bool,bool)=conn.query_row("SELECT a.remote_id IS NOT NULL AND a.remote_origin_feed_id IS NOT NULL AND f.active=1 AND f.remote_id IS NOT NULL AND f.remote_id=a.remote_origin_feed_id,f.remote_id IS NOT NULL FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1",[article_id],|row|Ok((row.get(0)?,row.get(1)?))).optional()?.ok_or_else(||ContractError::new(ErrorCode::NotFound,"文章不存在"))?;
    let status = if verified {
        "pending"
    } else if sync_in_scope || bound {
        "awaiting_binding"
    } else {
        return Ok(());
    };
    let now = now_ms();
    conn.execute("INSERT INTO sync_queue(article_id,account_generation,field,desired_state,status,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6,?6) ON CONFLICT(article_id,field) DO UPDATE SET account_generation=excluded.account_generation,desired_state=excluded.desired_state,status=excluded.status,attempts=0,last_error=NULL,last_error_class=NULL,created_at_ms=CASE WHEN sync_queue.status='expired' THEN excluded.created_at_ms ELSE sync_queue.created_at_ms END,updated_at_ms=max(sync_queue.updated_at_ms+1,excluded.updated_at_ms)",params![article_id,generation,field,desired,status,now])?;
    let queue_id: i64 = conn.query_row(
        "SELECT id FROM sync_queue WHERE article_id=?1 AND field=?2",
        params![article_id, field],
        |row| row.get(0),
    )?;
    release_claim(conn, queue_id);
    Ok(())
}

pub fn promote_awaiting_to_pending_for_article(
    conn: &Connection,
    article_id: i64,
    remote_id: i64,
    generation: i64,
) -> Result<usize> {
    with_write_savepoint(conn, "promote_article_intents", || {
        let binding:Option<(Option<i64>,Option<i64>)>=conn.query_row("SELECT a.remote_id,f.remote_id FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1 AND f.active=1",[article_id],|row|Ok((row.get(0)?,row.get(1)?))).optional()?;
        let Some((existing, Some(origin_feed_id))) = binding else {
            return Err(ContractError::new(
                ErrorCode::Validate,
                "文章缺少有效的远端来源绑定",
            ));
        };
        if existing.is_some_and(|existing| existing != remote_id) {
            return Err(ContractError::new(
                ErrorCode::Validate,
                "文章已绑定另一远端身份",
            ));
        }
        conn.execute(
            "UPDATE articles SET remote_id=?1 WHERE id=?2 AND remote_id IS NULL",
            params![remote_id, article_id],
        )?;
        conn.execute(
            "UPDATE articles SET remote_origin_feed_id=?1 WHERE id=?2",
            params![origin_feed_id, article_id],
        )?;
        Ok(conn.execute("UPDATE sync_queue SET status='pending',updated_at_ms=?1 WHERE article_id=?2 AND account_generation=?3 AND status='awaiting_binding'",params![now_ms(),article_id,generation])?)
    })
}

pub fn demote_pending_to_awaiting(
    conn: &Connection,
    article_id: i64,
    generation: i64,
) -> Result<usize> {
    let tx = write_transaction(conn)?;
    let changed=tx.execute("UPDATE sync_queue SET status='awaiting_binding',updated_at_ms=?1 WHERE article_id=?2 AND account_generation=?3 AND status IN('pending','retry_wait','failed')",params![now_ms(),article_id,generation])?;
    tx.commit()?;
    Ok(changed)
}

pub fn dequeue(conn: &Connection, generation: i64, limit: usize) -> Result<Vec<QueueItem>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let tx = write_transaction(conn)?;
    tx.execute("UPDATE sync_queue SET status='awaiting_binding',updated_at_ms=?1 WHERE account_generation=?2 AND status IN('pending','retry_wait') AND NOT EXISTS(SELECT 1 FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=sync_queue.article_id AND a.remote_id IS NOT NULL AND a.remote_origin_feed_id=f.remote_id AND f.active=1)",params![now_ms(),generation])?;
    let candidates=tx.prepare(&format!("SELECT {COLUMNS} FROM sync_queue WHERE account_generation=?1 AND status IN('pending','retry_wait') AND updated_at_ms<=?2 ORDER BY updated_at_ms,id"))?.query_map(params![generation,now_ms()],from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    let scope = claim_scope(conn);
    let now = Instant::now();
    let mut claims = DEQUEUE_CLAIMS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    claims.retain(|_, expires| *expires > now);
    let mut items = Vec::new();
    for item in candidates {
        let key = (scope.clone(), item.id);
        if claims.contains_key(&key) {
            continue;
        }
        claims.insert(key, now + DEQUEUE_CLAIM_TTL);
        items.push(item);
        if items.len() >= limit {
            break;
        }
    }
    drop(claims);
    let ids = items.iter().map(|item| item.id).collect::<Vec<_>>();
    if let Err(error) = tx.commit() {
        for id in ids {
            release_claim(conn, id);
        }
        return Err(error);
    }
    Ok(items)
}

pub fn set_status(
    conn: &Connection,
    id: i64,
    status: &str,
    error: Option<&str>,
    error_class: Option<&str>,
    retry_at_ms: Option<i64>,
) -> Result<()> {
    if !matches!(
        status,
        "pending" | "retry_wait" | "failed" | "expired" | "awaiting_binding"
    ) {
        return Err(ContractError::new(ErrorCode::Validate, "同步队列状态无效"));
    }
    let _writer = writer_guard(conn)?;
    let now = now_ms();
    let changed = if status == "retry_wait" {
        conn.execute("UPDATE sync_queue SET status=?1,attempts=attempts+1,last_error=?2,last_error_class=?3,updated_at_ms=?4 WHERE id=?5",params![status,error,error_class,retry_at_ms.unwrap_or(now),id])?
    } else {
        conn.execute("UPDATE sync_queue SET status=?1,attempts=attempts+CASE WHEN ?1='failed' THEN 1 ELSE 0 END,last_error=?2,last_error_class=?3,updated_at_ms=?4 WHERE id=?5",params![status,error,error_class,now,id])?
    };
    crate::storage::required_change(changed, "同步队列项")?;
    release_claim(conn, id);
    Ok(())
}

fn recycle_retired_unstarred_article(conn: &Connection, article_id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM articles WHERE id=?1 AND is_starred=0 AND EXISTS(SELECT 1 FROM feeds f WHERE f.id=articles.feed_id AND f.active=0) AND NOT EXISTS(SELECT 1 FROM sync_queue q WHERE q.article_id=articles.id AND q.status<>'expired')",
        [article_id],
    )?;
    Ok(())
}

pub fn delete(conn: &Connection, id: i64) -> Result<usize> {
    let changed = with_write_savepoint(conn, "delete_sync_intent", || {
        let article_id: Option<i64> = conn
            .query_row("SELECT article_id FROM sync_queue WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        let changed = conn.execute("DELETE FROM sync_queue WHERE id=?1", [id])?;
        if changed > 0 {
            if let Some(aid) = article_id {
                recycle_retired_unstarred_article(conn, aid)?;
            }
        }
        Ok(changed)
    })?;
    release_claim(conn, id);
    Ok(changed)
}
pub fn acknowledge(conn: &Connection, item: &QueueItem) -> Result<bool> {
    let acknowledged = with_write_savepoint(conn, "acknowledge_sync_intent", || {
        let acknowledged = conn.execute(
            "DELETE FROM sync_queue WHERE id=?1 AND account_generation=?2 AND desired_state=?3 AND updated_at_ms=?4",
            params![item.id, item.account_generation, item.desired_state, item.updated_at_ms],
        )? == 1;
        if acknowledged {
            recycle_retired_unstarred_article(conn, item.article_id)?;
        }
        Ok(acknowledged)
    })?;
    release_claim(conn, item.id);
    Ok(acknowledged)
}
pub fn expire_awaiting(conn: &Connection, before_ms: i64, generation: i64) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute("UPDATE sync_queue SET status='expired',updated_at_ms=?1 WHERE account_generation=?2 AND status='awaiting_binding' AND created_at_ms<?3",params![now_ms(),generation,before_ms])?)
}
pub fn stats(conn: &Connection, generation: u64) -> Result<SyncQueuePayload> {
    let mut counts = [0u64; 5];
    let mut rows = conn.prepare(
        "SELECT status,count(*) FROM sync_queue WHERE account_generation=?1 GROUP BY status",
    )?;
    let result = rows.query_map([generation as i64], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
    })?;
    for row in result {
        let (status, count) = row?;
        match status.as_str() {
            "awaiting_binding" => counts[0] = count,
            "pending" => counts[1] = count,
            "retry_wait" => counts[2] = count,
            "failed" => counts[3] = count,
            "expired" => counts[4] = count,
            _ => {}
        }
    }
    let error=conn.query_row("SELECT last_error FROM sync_queue WHERE account_generation=?1 AND last_error IS NOT NULL ORDER BY updated_at_ms DESC,id DESC LIMIT 1",[generation as i64],|row|row.get(0)).optional()?;
    Ok(SyncQueuePayload {
        account_generation: generation,
        awaiting_binding: counts[0],
        pending: counts[1],
        retry_wait: counts[2],
        failed: counts[3],
        expired: counts[4],
        last_error: error,
    })
}

pub fn cursor(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM sync_cursors WHERE key=?1",
            [key],
            |row| row.get(0),
        )
        .optional()?)
}
pub fn set_cursor(conn: &Connection, key: &str, value: &str) -> Result<()> {
    let _writer = writer_guard(conn)?;
    conn.execute("INSERT INTO sync_cursors(key,value,updated_at_ms) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at_ms=excluded.updated_at_ms",params![key,value,now_ms()])?;
    Ok(())
}
pub fn remove_cursor(conn: &Connection, key: &str) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute("DELETE FROM sync_cursors WHERE key=?1", [key])?)
}

pub fn sync_generation(conn: &Connection) -> Result<i64> {
    let raw = super::settings::get(conn, "sync_generation")?;
    match raw {
        None => Ok(0),
        Some(value) => {
            let parsed = value
                .trim()
                .parse::<i64>()
                .map_err(|_| ContractError::new(ErrorCode::Protocol, "sync_generation 记录损坏"))?;
            if parsed < 0 {
                return Err(ContractError::new(
                    ErrorCode::Protocol,
                    "sync_generation 不能为负数",
                ));
            }
            Ok(parsed)
        }
    }
}

pub fn bump_sync_generation(conn: &Connection) -> Result<i64> {
    with_write_savepoint(conn, "bump_sync_generation", || {
        let next = sync_generation(conn)?
            .checked_add(1)
            .ok_or_else(|| ContractError::new(ErrorCode::Protocol, "sync_generation 已达上限"))?;
        super::settings::set(conn, "sync_generation", &next.to_string())?;
        Ok(next)
    })
}

pub fn last_sync_ts(conn: &Connection) -> Result<Option<i64>> {
    cursor(conn, "last_sync_ts")?
        .map(|v| {
            v.trim()
                .parse::<i64>()
                .map_err(|_| ContractError::new(ErrorCode::Db, "last_sync_ts 游标损坏"))
        })
        .transpose()
}

pub fn set_last_sync_ts(conn: &Connection, ts: i64) -> Result<()> {
    set_cursor(conn, "last_sync_ts", &ts.to_string())
}

pub fn last_sync_entry_id(conn: &Connection) -> Result<Option<i64>> {
    cursor(conn, "last_sync_entry_id")?
        .map(|v| {
            v.trim()
                .parse::<i64>()
                .map_err(|_| ContractError::new(ErrorCode::Db, "last_sync_entry_id 游标损坏"))
        })
        .transpose()
}

pub fn set_last_sync_entry_id(conn: &Connection, id: i64) -> Result<()> {
    set_cursor(conn, "last_sync_entry_id", &id.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct FeverHistoryState {
    pub complete: bool,
    pub next_max_id: Option<i64>,
}

const FEVER_HISTORY_CURSOR_KEY: &str = "fever_history_state";
const BINDING_INCOMPLETE_PREFIX: &str = "binding_incomplete:";
const ZERO_BINDING_DISCOVERY_PREFIX: &str = "zero_binding_discovery:";

pub fn fever_history_state(conn: &Connection) -> Result<FeverHistoryState> {
    match cursor(conn, FEVER_HISTORY_CURSOR_KEY)? {
        None => Ok(FeverHistoryState::default()),
        Some(raw) => Ok(serde_json::from_str(&raw)?),
    }
}

pub fn set_fever_history_state(conn: &Connection, state: &FeverHistoryState) -> Result<()> {
    set_cursor(
        conn,
        FEVER_HISTORY_CURSOR_KEY,
        &serde_json::to_string(state)?,
    )
}

pub fn reset_fever_history_state(conn: &Connection) -> Result<()> {
    let _ = remove_cursor(conn, FEVER_HISTORY_CURSOR_KEY)?;
    Ok(())
}

pub fn mark_binding_incomplete(conn: &Connection, account_key: &str) -> Result<()> {
    set_cursor(
        conn,
        &format!("{BINDING_INCOMPLETE_PREFIX}{account_key}"),
        &now_ms().to_string(),
    )
}

pub fn clear_binding_incomplete(conn: &Connection, account_key: &str) -> Result<()> {
    let _ = remove_cursor(conn, &format!("{BINDING_INCOMPLETE_PREFIX}{account_key}"))?;
    Ok(())
}

pub fn is_binding_incomplete(conn: &Connection, account_key: &str) -> Result<bool> {
    Ok(cursor(conn, &format!("{BINDING_INCOMPLETE_PREFIX}{account_key}"))?.is_some())
}

pub fn clear_binding_incomplete_attempts(conn: &Connection) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM sync_cursors WHERE key LIKE ?1",
        [format!("{BINDING_INCOMPLETE_PREFIX}%")],
    )?)
}

pub fn zero_binding_discovery_due(
    conn: &Connection,
    account_key: &str,
    now_ms_value: i64,
    cooldown_ms: i64,
) -> Result<bool> {
    let Some(raw) = cursor(
        conn,
        &format!("{ZERO_BINDING_DISCOVERY_PREFIX}{account_key}"),
    )?
    else {
        return Ok(true);
    };
    let last_ms = raw
        .trim()
        .parse::<i64>()
        .map_err(|_| ContractError::new(ErrorCode::Db, "发现节流游标损坏"))?;
    Ok(now_ms_value.saturating_sub(last_ms) >= cooldown_ms)
}

pub fn mark_zero_binding_discovery_attempt(
    conn: &Connection,
    account_key: &str,
    now_ms_value: i64,
) -> Result<()> {
    set_cursor(
        conn,
        &format!("{ZERO_BINDING_DISCOVERY_PREFIX}{account_key}"),
        &now_ms_value.to_string(),
    )
}

pub fn clear_zero_binding_discovery_attempts(conn: &Connection) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM sync_cursors WHERE key LIKE ?1",
        [format!("{ZERO_BINDING_DISCOVERY_PREFIX}%")],
    )?)
}

pub fn article_field_versions(conn: &Connection, article_id: i64) -> Result<Option<(i64, i64)>> {
    Ok(conn
        .query_row(
            "SELECT read_version,star_version FROM articles WHERE id=?1",
            [article_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

pub fn article_has_pending_field(conn: &Connection, article_id: i64, field: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_queue WHERE article_id=?1 AND field=?2 AND status IN('awaiting_binding','pending','retry_wait','failed','expired'))",
        params![article_id, field],
        |row| row.get(0),
    )?)
}

pub fn sync_set_read_at_version(
    conn: &Connection,
    article_id: i64,
    desired: bool,
    expected_version: i64,
) -> Result<bool> {
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE articles SET is_read=?1 WHERE id=?2 AND read_version=?3 AND is_read<>?1 AND NOT EXISTS(SELECT 1 FROM sync_queue WHERE article_id=?2 AND field='read' AND status IN('awaiting_binding','pending','retry_wait','failed','expired'))",
        params![desired, article_id, expected_version],
    )?;
    Ok(changed == 1)
}

pub fn sync_set_starred_at_version(
    conn: &Connection,
    article_id: i64,
    desired: bool,
    expected_version: i64,
) -> Result<bool> {
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE articles SET is_starred=?1 WHERE id=?2 AND star_version=?3 AND is_starred<>?1 AND NOT EXISTS(SELECT 1 FROM sync_queue WHERE article_id=?2 AND field='star' AND status IN('awaiting_binding','pending','retry_wait','failed','expired'))",
        params![desired, article_id, expected_version],
    )?;
    Ok(changed == 1)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedRemoteBinding {
    pub article_id: i64,
    pub remote_id: i64,
    pub remote_origin_feed_id: i64,
    pub feed_id: i64,
    pub lifecycle_version: i64,
}

pub fn verified_remote_binding(
    conn: &Connection,
    article_id: i64,
) -> Result<Option<VerifiedRemoteBinding>> {
    Ok(conn
        .query_row(
            "SELECT a.remote_id,a.remote_origin_feed_id,f.id,f.lifecycle_version FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1 AND a.remote_id IS NOT NULL AND a.remote_origin_feed_id IS NOT NULL AND f.active=1 AND (f.remote_id IS NULL OR f.remote_id=a.remote_origin_feed_id)",
            [article_id],
            |row| {
                Ok(VerifiedRemoteBinding {
                    article_id,
                    remote_id: row.get(0)?,
                    remote_origin_feed_id: row.get(1)?,
                    feed_id: row.get(2)?,
                    lifecycle_version: row.get(3)?,
                })
            },
        )
        .optional()?)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArticleQueueIdentity {
    pub feed_id: i64,
    pub remote_id: Option<i64>,
    pub remote_origin_feed_id: Option<i64>,
    pub feed_remote_id: Option<i64>,
    pub feed_active: bool,
}

pub fn article_queue_identity(
    conn: &Connection,
    article_id: i64,
) -> Result<Option<ArticleQueueIdentity>> {
    Ok(conn
        .query_row(
            "SELECT a.feed_id,a.remote_id,a.remote_origin_feed_id,f.remote_id,f.active FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1",
            [article_id],
            |row| {
                Ok(ArticleQueueIdentity {
                    feed_id: row.get(0)?,
                    remote_id: row.get(1)?,
                    remote_origin_feed_id: row.get(2)?,
                    feed_remote_id: row.get(3)?,
                    feed_active: row.get(4)?,
                })
            },
        )
        .optional()?)
}

pub fn mark_push_blocked(
    conn: &Connection,
    generation: i64,
    error: &str,
    error_class: Option<&str>,
) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    let truncated = super::outbox::truncate_last_error(error);
    Ok(conn.execute(
        "UPDATE sync_queue SET attempts=attempts+1,last_error=?1,last_error_class=?2,updated_at_ms=?3 WHERE account_generation=?4 AND status IN('pending','retry_wait')",
        params![truncated, error_class, now_ms(), generation],
    )?)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpiredRetryResult {
    pub requeued: usize,
    pub bound_pending: usize,
    pub bindable_retry: usize,
    pub local_only: usize,
    pub remaining_expired: usize,
}

pub fn retry_expired_detailed(
    conn: &Connection,
    now_ms_value: i64,
    generation: i64,
) -> Result<ExpiredRetryResult> {
    type ExpiredRow = (
        i64,
        i64,
        String,
        Option<i64>,
        Option<bool>,
        Option<bool>,
        Option<i64>,
        Option<i64>,
        Option<bool>,
        Option<i64>,
    );
    let (result, released_ids) = with_write_savepoint(conn, "retry_expired_detailed", || {
        let rows: Vec<ExpiredRow> = {
            let mut stmt = conn.prepare(
                "SELECT q.id,q.article_id,q.field,a.id,a.is_read,a.is_starred,a.remote_id,a.remote_origin_feed_id,f.active,f.remote_id \
                 FROM sync_queue q \
                 LEFT JOIN articles a ON a.id=q.article_id \
                 LEFT JOIN feeds f ON f.id=a.feed_id \
                 WHERE q.status='expired' AND q.account_generation=?1 \
                 ORDER BY q.id",
            )?;
            let mapped = stmt.query_map([generation], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let mut bound_pending = 0usize;
        let mut bindable_retry = 0usize;
        let mut local_only = 0usize;
        let mut remaining_expired = 0usize;
        let mut released_ids = Vec::new();

        for (
            old_id,
            article_id,
            field,
            existing_article,
            is_read,
            is_starred,
            article_remote_id,
            article_origin_feed_id,
            feed_active,
            feed_remote_id,
        ) in rows
        {
            let (Some(_), Some(is_read), Some(is_starred), Some(true)) =
                (existing_article, is_read, is_starred, feed_active)
            else {
                remaining_expired += 1;
                continue;
            };
            let desired_state = match field.as_str() {
                "read" => is_read,
                "star" => is_starred,
                _ => {
                    remaining_expired += 1;
                    continue;
                }
            };
            let new_status = if feed_remote_id.is_some()
                && article_remote_id.is_some()
                && article_origin_feed_id == feed_remote_id
            {
                bound_pending += 1;
                "pending"
            } else if feed_remote_id.is_some() {
                bindable_retry += 1;
                "awaiting_binding"
            } else {
                local_only += 1;
                "awaiting_binding"
            };
            conn.execute("DELETE FROM sync_queue WHERE id=?1", [old_id])?;
            released_ids.push(old_id);
            conn.execute(
                "INSERT INTO sync_queue(article_id,account_generation,field,desired_state,status,attempts,last_error,last_error_class,created_at_ms,updated_at_ms) \
                 VALUES(?1,?2,?3,?4,?5,0,NULL,NULL,?6,?6)",
                params![
                    article_id,
                    generation,
                    field,
                    desired_state,
                    new_status,
                    now_ms_value
                ],
            )?;
        }

        Ok((
            ExpiredRetryResult {
                requeued: bound_pending + bindable_retry + local_only,
                bound_pending,
                bindable_retry,
                local_only,
                remaining_expired,
            },
            released_ids,
        ))
    })?;
    for id in released_ids {
        release_claim(conn, id);
    }
    Ok(result)
}

#[derive(Debug, Default, Clone)]
pub struct SyncMatchMaps {
    pub source_versions: HashMap<i64, i64>,
    pub excluded_feed_ids: std::collections::HashSet<i64>,
    pub id_to_mf_id: HashMap<i64, Option<i64>>,
    pub id_to_feed_mf: HashMap<i64, Option<i64>>,
    pub pending_ids: std::collections::HashSet<i64>,
    pub pending_read_ids: std::collections::HashSet<i64>,
    pub pending_star_ids: std::collections::HashSet<i64>,
    pub id_to_versions: HashMap<i64, (i64, i64)>,
    pub feed_mf_to_id: HashMap<i64, i64>,
    pub mf_id_to_article: HashMap<i64, i64>,
    pub verified_remote_ids: std::collections::HashSet<i64>,
}

impl SyncMatchMaps {
    pub fn keep_field_versions_from(&mut self, previous: &SyncMatchMaps) {
        self.source_versions.clone_from(&previous.source_versions);
        for (aid, version) in self.id_to_versions.iter_mut() {
            *version = previous.id_to_versions.get(aid).copied().unwrap_or((0, 0));
        }
    }

    pub fn feed_source_is_current(&self, conn: &Connection, feed_id: i64) -> Result<bool> {
        let Some(version) = self.source_versions.get(&feed_id) else {
            return Ok(false);
        };
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM feeds WHERE id=?1 AND active=1 AND lifecycle_version=?2)",
            params![feed_id, version],
            |r| r.get(0),
        )?)
    }

    pub fn article_source_is_current(&self, conn: &Connection, article_id: i64) -> Result<bool> {
        let feed_id: Option<i64> = conn
            .query_row(
                "SELECT feed_id FROM articles WHERE id=?1",
                [article_id],
                |r| r.get(0),
            )
            .optional()?;
        match feed_id {
            Some(feed_id) => self.feed_source_is_current(conn, feed_id),
            None => Ok(false),
        }
    }

    pub fn state_binding_is_current(
        &self,
        conn: &Connection,
        article_id: i64,
        remote_id: i64,
    ) -> Result<bool> {
        Ok(
            verified_remote_binding(conn, article_id)?.is_some_and(|binding| {
                binding.remote_id == remote_id
                    && self.source_versions.get(&binding.feed_id)
                        == Some(&binding.lifecycle_version)
            }),
        )
    }
}

pub fn build_sync_match_maps(conn: &Connection) -> Result<SyncMatchMaps> {
    let mut maps = SyncMatchMaps::default();
    {
        let mut stmt =
            conn.prepare("SELECT id,remote_id,lifecycle_version FROM feeds WHERE active=1")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (feed_id, remote_id, lifecycle) in rows {
            maps.source_versions.insert(feed_id, lifecycle);
            if let Some(rid) = remote_id {
                maps.feed_mf_to_id.insert(rid, feed_id);
            }
        }
    }
    {
        let mut stmt =
            conn.prepare("SELECT remote_id FROM feeds WHERE active=0 AND remote_id IS NOT NULL")?;
        maps.excluded_feed_ids = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<_>>()?;
    }
    {
        let mut stmt = conn.prepare(
            "SELECT a.id,a.remote_id,f.remote_id,a.read_version,a.star_version,a.remote_origin_feed_id FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE f.active=1",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (aid, rid, feed_rid, rv, sv, origin_fid) in rows {
            maps.id_to_mf_id.insert(aid, rid);
            maps.id_to_feed_mf.insert(aid, feed_rid);
            maps.id_to_versions.insert(aid, (rv, sv));
            if let Some(rid) = rid {
                maps.mf_id_to_article.insert(rid, aid);
                if origin_fid.is_some() && (feed_rid.is_none() || origin_fid == feed_rid) {
                    maps.verified_remote_ids.insert(rid);
                }
            }
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT article_id,field,status FROM sync_queue WHERE status IN('awaiting_binding','pending','retry_wait','failed','expired')",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (aid, field, status) in rows {
            if status != "expired" {
                maps.pending_ids.insert(aid);
            }
            match field.as_str() {
                "read" => {
                    maps.pending_read_ids.insert(aid);
                }
                "star" => {
                    maps.pending_star_ids.insert(aid);
                }
                _ => {}
            }
        }
    }
    Ok(maps)
}

pub fn retry_target_missing(conn: &Connection, generation: i64) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "UPDATE sync_queue SET status='retry_wait',updated_at_ms=?1 WHERE account_generation=?2 AND status='failed' AND last_error_class='target_missing'",
        params![now_ms(), generation],
    )?)
}

pub fn list_active_for_generation(conn: &Connection, generation: i64) -> Result<Vec<QueueItem>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM sync_queue WHERE account_generation=?1 AND status IN('awaiting_binding','pending','retry_wait') ORDER BY updated_at_ms,id"
    ))?;
    let rows = stmt
        .query_map([generation], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn pending_article_feed_ids(conn: &Connection) -> Result<std::collections::HashSet<i64>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT a.feed_id FROM sync_queue q JOIN articles a ON a.id=q.article_id WHERE q.status IN('awaiting_binding','pending','retry_wait','failed')",
    )?;
    let rows = stmt
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    Ok(rows)
}

pub fn list_unread_remote_ids(conn: &Connection) -> Result<std::collections::HashSet<i64>> {
    let mut stmt =
        conn.prepare("SELECT remote_id FROM articles WHERE is_read=0 AND remote_id IS NOT NULL")?;
    let rows = stmt
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    Ok(rows)
}

pub fn confirm_article_remote_origin(
    conn: &Connection,
    article_id: i64,
    remote_id: i64,
    remote_origin_feed_id: i64,
) -> Result<bool> {
    with_write_savepoint(conn, "confirm_article_remote_origin", || {
        let matches: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1 AND a.remote_id=?2 AND f.active=1 AND (f.remote_id IS NULL OR f.remote_id=?3))",
            params![article_id, remote_id, remote_origin_feed_id],
            |r| r.get(0),
        )?;
        if !matches {
            return Ok(false);
        }
        let changed = conn.execute(
            "UPDATE articles SET remote_origin_feed_id=?1 WHERE id=?2 AND remote_id=?3 AND remote_origin_feed_id IS NOT ?1",
            params![remote_origin_feed_id, article_id, remote_id],
        )?;
        Ok(changed > 0)
    })
}
