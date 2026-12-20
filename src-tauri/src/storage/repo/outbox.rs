//! Typed subscription outbox state machine (per-account URL merging, chain origin preservation,
//! two-stage remote_created commit, generation CAS, and local_only terminal states).

use crate::storage::{
    now_ms,
    url_norm::normalize_url,
    writer::{with_write_savepoint, writer_guard},
    Result,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

pub const ACTION_SUBSCRIBE: &str = "subscribe";
pub const ACTION_EDIT: &str = "edit";
pub const ACTION_UNSUBSCRIBE: &str = "unsubscribe";
pub const STAGE_PENDING: &str = "pending";
pub const STAGE_REMOTE_CREATED: &str = "remote_created";
pub const STATUS_PENDING: &str = "pending";
pub const STATUS_LOCAL_ONLY: &str = "local_only";

const MAX_ERROR_CHARS: usize = 500;

pub(crate) fn truncate_last_error(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= MAX_ERROR_CHARS {
        collapsed
    } else {
        let prefix: String = collapsed.chars().take(MAX_ERROR_CHARS).collect();
        format!("{prefix}…")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OutboxItem {
    pub id: i64,
    pub account_generation: i64,
    pub account_key: String,
    pub action: String,
    pub feed_url: String,
    pub feed_url_norm: String,
    pub remote_id: Option<i64>,
    pub resolved_remote_id: Option<i64>,
    pub desired_title: Option<String>,
    pub desired_folder: Option<String>,
    pub prev_folder: Option<String>,
    pub stage: String,
    pub status: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionOutboxStats {
    pub pending: usize,
    pub failed: usize,
    pub local_only: usize,
    pub last_error: Option<String>,
}

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxItem> {
    Ok(OutboxItem {
        id: row.get(0)?,
        account_generation: row.get(1)?,
        account_key: row.get(2)?,
        action: row.get(3)?,
        feed_url: row.get(4)?,
        feed_url_norm: row.get(5)?,
        remote_id: row.get(6)?,
        resolved_remote_id: row.get(7)?,
        desired_title: row.get(8)?,
        desired_folder: row.get(9)?,
        prev_folder: row.get(10)?,
        stage: row.get(11)?,
        status: row.get(12)?,
        attempts: row.get(13)?,
        last_error: row.get(14)?,
        created_at_ms: row.get(15)?,
        updated_at_ms: row.get(16)?,
    })
}

const COLUMNS: &str = "id,account_generation,account_key,action,feed_url,feed_url_norm,remote_id,resolved_remote_id,desired_title,desired_folder,prev_folder,stage,status,attempts,last_error,created_at_ms,updated_at_ms";

pub struct NewIntent<'a> {
    pub account_generation: i64,
    pub account_key: &'a str,
    pub action: &'a str,
    pub feed_url: &'a str,
    pub remote_id: Option<i64>,
    pub title: Option<&'a str>,
    pub folder: Option<&'a str>,
    pub prev_folder: Option<&'a str>,
}

type OutboxMergeBaseline = (Option<String>, Option<String>, Option<String>, String);

pub fn enqueue(conn: &Connection, input: &NewIntent<'_>) -> Result<i64> {
    if input.feed_url.trim().is_empty() {
        return Err(crate::storage::ContractError::new(
            crate::contract::ErrorCode::Validate,
            "订阅源地址不能为空",
        ));
    }
    let normalized = normalize_url(input.feed_url);
    with_write_savepoint(conn, "subscription_outbox_enqueue", || {
        let previous = conn
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM subscription_outbox WHERE account_key=?1 AND feed_url_norm=?2 ORDER BY id DESC LIMIT 1"
                ),
                params![input.account_key, normalized],
                from_row,
            )
            .optional()?;
        let remote_id = input.remote_id.or_else(|| {
            previous
                .as_ref()
                .and_then(|item| item.remote_id.or(item.resolved_remote_id))
        });
        if input.action == ACTION_UNSUBSCRIBE
            && remote_id.is_none()
            && previous
                .as_ref()
                .is_some_and(|item| item.action == ACTION_SUBSCRIBE)
        {
            conn.execute(
                "DELETE FROM subscription_outbox WHERE account_key=?1 AND feed_url_norm=?2",
                params![input.account_key, normalized],
            )?;
            return Ok(0);
        }
        let action = if input.action == ACTION_EDIT
            && previous
                .as_ref()
                .is_some_and(|item| item.action == ACTION_SUBSCRIBE)
        {
            ACTION_SUBSCRIBE
        } else {
            input.action
        };
        let title = input.title.or_else(|| {
            previous
                .as_ref()
                .and_then(|item| item.desired_title.as_deref())
        });
        let folder = input.folder.or_else(|| {
            previous
                .as_ref()
                .and_then(|item| item.desired_folder.as_deref())
        });
        let prev_folder = previous
            .as_ref()
            .and_then(|item| item.prev_folder.as_deref())
            .or(input.prev_folder);
        let stage = if action == ACTION_SUBSCRIBE && remote_id.is_some() {
            STAGE_REMOTE_CREATED
        } else {
            STAGE_PENDING
        };
        conn.execute(
            "DELETE FROM subscription_outbox WHERE account_key=?1 AND feed_url_norm=?2",
            params![input.account_key, normalized],
        )?;
        conn.execute(
            "INSERT INTO subscription_outbox(account_generation,account_key,action,feed_url,feed_url_norm,remote_id,desired_title,desired_folder,prev_folder,stage,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11)",
            params![
                input.account_generation,
                input.account_key,
                action,
                input.feed_url,
                normalized,
                remote_id,
                title,
                folder,
                prev_folder,
                stage,
                now_ms()
            ],
        )?;
        Ok(conn.last_insert_rowid())
    })
}

pub fn enqueue_subscribe(
    conn: &Connection,
    account_generation: i64,
    account_key: &str,
    feed_url: &str,
    desired_title: Option<&str>,
    desired_folder: Option<&str>,
) -> Result<i64> {
    if feed_url.trim().is_empty() {
        return Err(crate::storage::ContractError::new(
            crate::contract::ErrorCode::Validate,
            "订阅源地址不能为空",
        ));
    }
    let normalized = normalize_url(feed_url);
    with_write_savepoint(conn, "outbox_enqueue_subscribe", || {
        let inherited_prev: Option<String> = conn
            .query_row(
                "SELECT prev_folder FROM subscription_outbox WHERE feed_url_norm=?1 AND account_key=?2 AND status='pending' AND prev_folder IS NOT NULL ORDER BY id DESC LIMIT 1",
                params![normalized, account_key],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        conn.execute(
            "DELETE FROM subscription_outbox WHERE feed_url_norm=?1 AND account_key=?2",
            params![normalized, account_key],
        )?;
        let now = now_ms();
        conn.execute(
            "INSERT INTO subscription_outbox(account_generation,account_key,action,feed_url,feed_url_norm,desired_title,desired_folder,prev_folder,created_at_ms,updated_at_ms) VALUES(?1,?2,'subscribe',?3,?4,?5,?6,?7,?8,?8)",
            params![
                account_generation,
                account_key,
                feed_url,
                normalized,
                desired_title,
                desired_folder,
                inherited_prev,
                now
            ],
        )?;
        Ok(conn.last_insert_rowid())
    })
}

pub fn enqueue_unsubscribe(
    conn: &Connection,
    account_generation: i64,
    account_key: &str,
    feed_url: &str,
    remote_id: Option<i64>,
    prev_folder: Option<&str>,
) -> Result<bool> {
    if feed_url.trim().is_empty() {
        return Err(crate::storage::ContractError::new(
            crate::contract::ErrorCode::Validate,
            "订阅源地址不能为空",
        ));
    }
    let normalized = normalize_url(feed_url);
    with_write_savepoint(conn, "outbox_enqueue_unsubscribe", || {
        let inherited: Option<i64> = conn
            .query_row(
                "SELECT remote_id FROM subscription_outbox WHERE feed_url_norm=?1 AND account_key=?2 AND remote_id IS NOT NULL ORDER BY id DESC LIMIT 1",
                params![normalized, account_key],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let inherited_prev: Option<String> = conn
            .query_row(
                "SELECT prev_folder FROM subscription_outbox WHERE feed_url_norm=?1 AND account_key=?2 AND status='pending' AND prev_folder IS NOT NULL ORDER BY id DESC LIMIT 1",
                params![normalized, account_key],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let may_exist_remote: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM subscription_outbox WHERE feed_url_norm=?1 AND account_key=?2 AND status='pending')",
            params![normalized, account_key],
            |r| r.get(0),
        )?;
        conn.execute(
            "DELETE FROM subscription_outbox WHERE feed_url_norm=?1 AND account_key=?2",
            params![normalized, account_key],
        )?;
        let rid = remote_id.or(inherited);
        if rid.is_none() && !may_exist_remote {
            return Ok(false);
        }
        let base = inherited_prev.or_else(|| prev_folder.map(str::to_owned));
        let now = now_ms();
        conn.execute(
            "INSERT INTO subscription_outbox(account_generation,account_key,action,feed_url,feed_url_norm,remote_id,prev_folder,created_at_ms,updated_at_ms) VALUES(?1,?2,'unsubscribe',?3,?4,?5,?6,?7,?7)",
            params![
                account_generation,
                account_key,
                feed_url,
                normalized,
                rid,
                base,
                now
            ],
        )?;
        Ok(true)
    })
}

#[allow(clippy::too_many_arguments)]
pub fn enqueue_edit(
    conn: &Connection,
    account_generation: i64,
    account_key: &str,
    feed_url: &str,
    remote_id: i64,
    desired_title: Option<&str>,
    desired_folder: Option<&str>,
    prev_folder: Option<&str>,
) -> Result<()> {
    if feed_url.trim().is_empty() {
        return Err(crate::storage::ContractError::new(
            crate::contract::ErrorCode::Validate,
            "订阅源地址不能为空",
        ));
    }
    let normalized = normalize_url(feed_url);
    with_write_savepoint(conn, "outbox_enqueue_edit", || {
        let previous: Option<OutboxMergeBaseline> = conn
            .query_row(
                "SELECT desired_title,desired_folder,prev_folder,action FROM subscription_outbox WHERE feed_url_norm=?1 AND account_key=?2 AND status='pending' ORDER BY id DESC LIMIT 1",
                params![normalized, account_key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let (prev_title, prev_desired_folder, prev_prev_folder, prev_action) =
            previous.unwrap_or((None, None, None, String::new()));
        let title = desired_title.map(str::to_owned).or(prev_title);
        let folder = desired_folder
            .map(str::to_owned)
            .or_else(|| prev_desired_folder.clone());
        let chain_origin_is_remote_state = prev_desired_folder.is_some()
            && (prev_action == ACTION_EDIT
                || (prev_action == ACTION_SUBSCRIBE && prev_prev_folder.is_some()));
        let old_label = if chain_origin_is_remote_state {
            prev_prev_folder
        } else {
            prev_folder.map(str::to_owned).or(prev_prev_folder)
        };
        conn.execute(
            "DELETE FROM subscription_outbox WHERE feed_url_norm=?1 AND account_key=?2",
            params![normalized, account_key],
        )?;
        let now = now_ms();
        conn.execute(
            "INSERT INTO subscription_outbox(account_generation,account_key,action,feed_url,feed_url_norm,remote_id,desired_title,desired_folder,prev_folder,created_at_ms,updated_at_ms) VALUES(?1,?2,'edit',?3,?4,?5,?6,?7,?8,?9,?9)",
            params![
                account_generation,
                account_key,
                feed_url,
                normalized,
                remote_id,
                title,
                folder,
                old_label,
                now
            ],
        )?;
        Ok(())
    })
}

pub fn update_pending_subscribe_desired(
    conn: &Connection,
    account_key: &str,
    feed_url: &str,
    title: Option<&str>,
    folder: Option<&str>,
    prev_folder: Option<&str>,
) -> Result<bool> {
    let normalized = normalize_url(feed_url);
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE subscription_outbox SET desired_title=coalesce(?1,desired_title),desired_folder=coalesce(?2,desired_folder),prev_folder=CASE WHEN ?2 IS NULL THEN prev_folder ELSE coalesce(prev_folder,?3) END,updated_at_ms=?4 WHERE feed_url_norm=?5 AND account_key=?6 AND action='subscribe' AND status='pending'",
        params![title, folder, prev_folder, now_ms(), normalized, account_key],
    )?;
    Ok(changed > 0)
}

pub fn adopt_remote_id_for_pending(
    conn: &Connection,
    account_key: &str,
    account_generation: i64,
    feed_url: &str,
    remote_id: i64,
) -> Result<bool> {
    let normalized = normalize_url(feed_url);
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE subscription_outbox SET remote_id=?1,stage=CASE WHEN action='subscribe' THEN 'remote_created' ELSE stage END,updated_at_ms=?2 WHERE feed_url_norm=?3 AND account_key=?4 AND account_generation=?5 AND status='pending' AND remote_id IS NULL AND action IN('subscribe','unsubscribe') AND id=(SELECT max(id) FROM subscription_outbox WHERE feed_url_norm=?3 AND account_key=?4 AND account_generation=?5 AND status='pending' AND remote_id IS NULL AND action IN('subscribe','unsubscribe'))",
        params![remote_id, now_ms(), normalized, account_key, account_generation],
    )?;
    Ok(changed > 0)
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<OutboxItem>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM subscription_outbox WHERE id=?1"),
            [id],
            from_row,
        )
        .optional()?)
}

pub fn pending(conn: &Connection, generation: i64, limit: usize) -> Result<Vec<OutboxItem>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM subscription_outbox WHERE account_generation=?1 AND status='pending' ORDER BY created_at_ms,id LIMIT ?2"
    ))?;
    let rows = stmt
        .query_map(
            params![generation, i64::try_from(limit).unwrap_or(i64::MAX)],
            from_row,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn pending_all(conn: &Connection) -> Result<Vec<OutboxItem>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM subscription_outbox WHERE status='pending' ORDER BY id"
    ))?;
    let rows = stmt
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn rebind_generation(
    conn: &Connection,
    account_key: &str,
    account_generation: i64,
) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "UPDATE subscription_outbox SET account_generation=?1,updated_at_ms=?2 WHERE account_key=?3 AND account_generation<>?1 AND status='pending'",
        params![account_generation, now_ms(), account_key],
    )?)
}

pub fn rebind_generation_for_ids(
    conn: &Connection,
    account_key: &str,
    account_generation: i64,
    ids: &[i64],
) -> Result<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    with_write_savepoint(conn, "outbox_rebind_generation_for_ids", || {
        let now = now_ms();
        let mut changed = 0usize;
        for id in ids {
            changed += conn.execute(
                "UPDATE subscription_outbox SET account_generation=?1,updated_at_ms=?2 WHERE id=?3 AND account_key=?4 AND status='pending' AND account_generation<>?1",
                params![account_generation, now, id, account_key],
            )?;
        }
        Ok(changed)
    })
}

pub fn abandon_stale(conn: &Connection, current_key: &str) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM subscription_outbox WHERE account_key<>?1",
        params![current_key],
    )?)
}

pub fn advance(conn: &Connection, id: i64, stage: &str, remote_id: Option<i64>) -> Result<()> {
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE subscription_outbox SET stage=?1,resolved_remote_id=coalesce(?2,resolved_remote_id),updated_at_ms=?3 WHERE id=?4 AND status='pending'",
        params![stage, remote_id, now_ms(), id],
    )?;
    crate::storage::required_change(changed, "订阅操作")
}

pub fn advance_subscribe_stage(
    conn: &Connection,
    id: i64,
    account_generation: i64,
    remote_id: i64,
) -> Result<bool> {
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE subscription_outbox SET stage='remote_created',remote_id=?1,updated_at_ms=?2 WHERE id=?3 AND account_generation=?4 AND action='subscribe' AND stage='pending' AND status='pending'",
        params![remote_id, now_ms(), id, account_generation],
    )?;
    Ok(changed > 0)
}

pub fn advance_unsubscribe_resolution(
    conn: &Connection,
    id: i64,
    account_generation: i64,
    resolved_remote_id: i64,
) -> Result<bool> {
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE subscription_outbox SET resolved_remote_id=?1,updated_at_ms=?2 WHERE id=?3 AND account_generation=?4 AND action='unsubscribe' AND status='pending' AND remote_id IS NULL",
        params![resolved_remote_id, now_ms(), id, account_generation],
    )?;
    Ok(changed > 0)
}

pub fn finish(conn: &Connection, id: i64) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute("DELETE FROM subscription_outbox WHERE id=?1", [id])?)
}

pub fn prune(conn: &Connection, ids: &[i64], account_generation: i64) -> Result<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    let ids_json = serde_json::to_string(ids)?;
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM subscription_outbox WHERE account_generation=?1 AND status='pending' AND id IN (SELECT value FROM json_each(?2))",
        params![account_generation, ids_json],
    )?)
}

pub fn confirm_subscribe_if_desired_unchanged(
    conn: &Connection,
    id: i64,
    account_generation: i64,
    sent_title: Option<&str>,
    sent_folder: Option<&str>,
    sent_prev: Option<&str>,
) -> Result<bool> {
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "DELETE FROM subscription_outbox WHERE id=?1 AND account_generation=?2 AND action='subscribe' AND status='pending' AND desired_title IS ?3 AND desired_folder IS ?4 AND prev_folder IS ?5",
        params![id, account_generation, sent_title, sent_folder, sent_prev],
    )?;
    Ok(changed > 0)
}

pub fn rebase_successor_edit_prev(
    conn: &Connection,
    account_key: &str,
    feed_url: &str,
    remote_folder_after_send: &str,
) -> Result<usize> {
    let normalized = normalize_url(feed_url);
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "UPDATE subscription_outbox SET prev_folder=?1,updated_at_ms=?2 WHERE feed_url_norm=?3 AND account_key=?4 AND status='pending' AND ((action='edit' AND desired_folder IS NOT NULL AND prev_folder IS NOT ?1) OR (action='subscribe' AND desired_folder IS NOT NULL AND prev_folder IS NOT ?1) OR (action='unsubscribe' AND prev_folder IS NOT ?1))",
        params![remote_folder_after_send, now_ms(), normalized, account_key],
    )?)
}

pub fn pending_by_id(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM subscription_outbox WHERE id=?1 AND status='pending')",
        [id],
        |r| r.get(0),
    )?)
}

pub fn fail(conn: &Connection, id: i64, error: &str, retryable: bool) -> Result<()> {
    let _writer = writer_guard(conn)?;
    let status = if retryable {
        STATUS_PENDING
    } else {
        STATUS_LOCAL_ONLY
    };
    let changed = conn.execute(
        "UPDATE subscription_outbox SET status=?1,attempts=attempts+1,last_error=?2,updated_at_ms=?3 WHERE id=?4",
        params![status, truncate_last_error(error), now_ms(), id],
    )?;
    crate::storage::required_change(changed, "订阅操作")
}

pub fn mark_local_only(conn: &Connection, items: &[(i64, i64)]) -> Result<usize> {
    if items.is_empty() {
        return Ok(0);
    }
    with_write_savepoint(conn, "outbox_mark_local_only", || {
        let now = now_ms();
        let mut changed = 0usize;
        for (id, generation) in items {
            changed += conn.execute(
                "UPDATE subscription_outbox SET status='local_only',updated_at_ms=?1 WHERE id=?2 AND account_generation=?3 AND status='pending'",
                params![now, id, generation],
            )?;
        }
        Ok(changed)
    })
}

pub fn mark_failed(conn: &Connection, failed: &[(i64, i64, String)]) -> Result<()> {
    if failed.is_empty() {
        return Ok(());
    }
    with_write_savepoint(conn, "outbox_mark_failed", || {
        let now = now_ms();
        let mut stmt = conn.prepare(
            "UPDATE subscription_outbox SET attempts=attempts+1,last_error=?1,updated_at_ms=?2 WHERE id=?3 AND account_generation=?4 AND status='pending'",
        )?;
        for (id, generation, summary) in failed {
            stmt.execute(params![truncate_last_error(summary), now, id, generation])?;
        }
        Ok(())
    })
}

pub fn mark_session_blocked(conn: &Connection, account_key: &str, summary: &str) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "UPDATE subscription_outbox SET attempts=attempts+1,last_error=?1,updated_at_ms=?2 WHERE account_key=?3 AND status='pending'",
        params![truncate_last_error(summary), now_ms(), account_key],
    )?)
}

pub fn stats(conn: &Connection, account_key: &str) -> Result<SubscriptionOutboxStats> {
    let (pending, failed, local_only, last_error): (i64, i64, i64, Option<String>) =
        conn.query_row(
            "SELECT (SELECT count(*) FROM subscription_outbox WHERE status='pending' AND account_key=?1),(SELECT count(*) FROM subscription_outbox WHERE status='pending' AND attempts>0 AND account_key=?1),(SELECT count(*) FROM subscription_outbox WHERE status='local_only' AND account_key=?1),(SELECT last_error FROM subscription_outbox WHERE status='pending' AND attempts>0 AND last_error IS NOT NULL AND account_key=?1 ORDER BY id DESC LIMIT 1)",
            params![account_key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
    Ok(SubscriptionOutboxStats {
        pending: pending as usize,
        failed: failed as usize,
        local_only: local_only as usize,
        last_error,
    })
}

pub fn pending_for_url(conn: &Connection, account_key: &str, feed_url: &str) -> Result<bool> {
    let normalized = normalize_url(feed_url);
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM subscription_outbox WHERE feed_url_norm=?1 AND account_key=?2 AND status='pending')",
        params![normalized, account_key],
        |r| r.get(0),
    )?)
}

pub fn has_pending(conn: &Connection, account_key: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM subscription_outbox WHERE account_key=?1 AND status='pending')",
        params![account_key],
        |r| r.get(0),
    )?)
}

pub fn pending_feed_url_norms(
    conn: &Connection,
    account_key: &str,
) -> Result<std::collections::HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT feed_url_norm FROM subscription_outbox WHERE account_key=?1 AND status='pending'",
    )?;
    let rows = stmt
        .query_map([account_key], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    Ok(rows)
}

pub fn remove_account(conn: &Connection, account_key: &str) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM subscription_outbox WHERE account_key=?1",
        [account_key],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::open_in_memory;

    #[test]
    fn enqueue_edit_preserves_unsent_chain_origin_and_rebase_updates_after_send() {
        let conn = open_in_memory().unwrap();
        let url = "https://example.com/feed.xml";
        enqueue_edit(&conn, 1, "acc-a", url, 10, None, Some("B"), Some("A")).unwrap();
        enqueue_edit(
            &conn,
            1,
            "acc-a",
            url,
            10,
            Some("Title2"),
            Some("C"),
            Some("B"),
        )
        .unwrap();
        let items = pending_all(&conn).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].desired_title.as_deref(), Some("Title2"));
        assert_eq!(items[0].desired_folder.as_deref(), Some("C"));
        assert_eq!(
            items[0].prev_folder.as_deref(),
            Some("A"),
            "unsent chain preserves original remote label A"
        );

        let rebased = rebase_successor_edit_prev(&conn, "acc-a", url, "B").unwrap();
        assert_eq!(rebased, 1);
        let after = pending_all(&conn).unwrap();
        assert_eq!(after[0].prev_folder.as_deref(), Some("B"));
    }

    #[test]
    fn unsubscribe_inherits_pending_remote_id_and_resubscribe_inherits_prev_folder() {
        let conn = open_in_memory().unwrap();
        let url = "https://example.com/feed.xml";
        let sub_id = enqueue_subscribe(&conn, 1, "acc-a", url, Some("T1"), Some("Tech")).unwrap();
        assert!(advance_subscribe_stage(&conn, sub_id, 1, 99).unwrap());

        assert!(enqueue_unsubscribe(&conn, 1, "acc-a", url, None, Some("Tech")).unwrap());
        let unsub = pending_all(&conn).unwrap();
        assert_eq!(unsub.len(), 1);
        assert_eq!(unsub[0].action, ACTION_UNSUBSCRIBE);
        assert_eq!(unsub[0].remote_id, Some(99));
        assert_eq!(unsub[0].prev_folder.as_deref(), Some("Tech"));

        enqueue_subscribe(&conn, 1, "acc-a", url, Some("T2"), Some("News")).unwrap();
        let resub = pending_all(&conn).unwrap();
        assert_eq!(resub.len(), 1);
        assert_eq!(resub[0].prev_folder.as_deref(), Some("Tech"));
    }

    #[test]
    fn confirm_subscribe_checks_desired_fields_and_generation_cas() {
        let conn = open_in_memory().unwrap();
        let url = "https://example.com/rss";
        let id = enqueue_subscribe(&conn, 2, "acc-a", url, Some("Old"), Some("F1")).unwrap();
        assert!(update_pending_subscribe_desired(
            &conn,
            "acc-a",
            url,
            Some("New"),
            Some("F2"),
            Some("F1")
        )
        .unwrap());
        assert!(!confirm_subscribe_if_desired_unchanged(
            &conn,
            id,
            2,
            Some("Old"),
            Some("F1"),
            None
        )
        .unwrap());
        assert!(confirm_subscribe_if_desired_unchanged(
            &conn,
            id,
            2,
            Some("New"),
            Some("F2"),
            Some("F1")
        )
        .unwrap());
        assert!(!pending_by_id(&conn, id).unwrap());
    }

    #[test]
    fn account_isolation_rebind_abandon_and_stats() {
        let conn = open_in_memory().unwrap();
        let id_a = enqueue_subscribe(&conn, 1, "acc-a", "https://a.test/rss", None, None).unwrap();
        let id_b = enqueue_subscribe(&conn, 1, "acc-b", "https://b.test/rss", None, None).unwrap();
        assert!(has_pending(&conn, "acc-a").unwrap());
        assert!(pending_for_url(&conn, "acc-a", "https://a.test/rss").unwrap());
        assert!(!pending_for_url(&conn, "acc-b", "https://a.test/rss").unwrap());

        assert_eq!(rebind_generation(&conn, "acc-a", 3).unwrap(), 1);
        assert_eq!(get(&conn, id_a).unwrap().unwrap().account_generation, 3);
        assert_eq!(get(&conn, id_b).unwrap().unwrap().account_generation, 1);

        mark_failed(&conn, &[(id_a, 3, "timeout".to_owned())]).unwrap();
        let st = stats(&conn, "acc-a").unwrap();
        assert_eq!(st.pending, 1);
        assert_eq!(st.failed, 1);
        assert_eq!(st.last_error.as_deref(), Some("timeout"));

        assert_eq!(mark_local_only(&conn, &[(id_a, 3)]).unwrap(), 1);
        let st2 = stats(&conn, "acc-a").unwrap();
        assert_eq!(st2.pending, 0);
        assert_eq!(st2.local_only, 1);

        assert_eq!(abandon_stale(&conn, "acc-a").unwrap(), 1);
        assert!(get(&conn, id_b).unwrap().is_none());
    }
}
