//! Tombstones are scoped by the active account key.
//! Removal semantics follow .agents/decisions.md.

use crate::storage::{
    now_ms,
    writer::{with_write_savepoint, writer_guard},
    Result,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Tombstone {
    pub entity_kind: String,
    pub entity_key: String,
    pub remote_id: Option<i64>,
    pub deleted_at_ms: i64,
}

pub fn put(
    conn: &Connection,
    account_key: &str,
    kind: &str,
    key: &str,
    remote_id: Option<i64>,
) -> Result<()> {
    let _writer = writer_guard(conn)?;
    conn.execute("INSERT INTO tombstones(account_key,entity_kind,entity_key,remote_id,deleted_at_ms) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(account_key,entity_kind,entity_key) DO UPDATE SET remote_id=excluded.remote_id,deleted_at_ms=excluded.deleted_at_ms", params![account_key,kind,key,remote_id,now_ms()])?;
    Ok(())
}

pub fn contains(conn: &Connection, account_key: &str, kind: &str, key: &str) -> Result<bool> {
    Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM tombstones WHERE account_key=?1 AND entity_kind=?2 AND entity_key=?3)",params![account_key,kind,key],|row|row.get(0))?)
}

pub fn contains_feed(
    conn: &Connection,
    account_key: &str,
    url_norm: &str,
    remote_id: Option<i64>,
) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tombstones WHERE account_key=?1 AND entity_kind='feed' AND (entity_key=?2 OR (?3 IS NOT NULL AND remote_id=?3)))",
        params![account_key, url_norm, remote_id],
        |row| row.get(0),
    )?)
}

pub fn prune_absent_feeds(
    conn: &Connection,
    account_key: &str,
    present_keys: &std::collections::HashSet<String>,
    present_remote_ids: &std::collections::HashSet<i64>,
) -> Result<usize> {
    with_write_savepoint(conn, "tombstones_prune_absent_feeds", || {
        let existing: Vec<(String, Option<i64>)> = {
            let mut stmt = conn.prepare(
                "SELECT entity_key,remote_id FROM tombstones WHERE account_key=?1 AND entity_kind='feed'",
            )?;
            let rows = stmt
                .query_map([account_key], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let mut removed = 0usize;
        for (key, remote_id) in existing {
            let present = present_keys.contains(&key)
                || remote_id.is_some_and(|rid| present_remote_ids.contains(&rid));
            if !present {
                removed += conn.execute(
                    "DELETE FROM tombstones WHERE account_key=?1 AND entity_kind='feed' AND entity_key=?2",
                    params![account_key, key],
                )?;
            }
        }
        Ok(removed)
    })
}

pub fn list(conn: &Connection, account_key: &str) -> Result<Vec<Tombstone>> {
    Ok(conn.prepare("SELECT entity_kind,entity_key,remote_id,deleted_at_ms FROM tombstones WHERE account_key=?1 ORDER BY deleted_at_ms,id")?.query_map([account_key],|row| Ok(Tombstone {entity_kind:row.get(0)?,entity_key:row.get(1)?,remote_id:row.get(2)?,deleted_at_ms:row.get(3)?}))?.collect::<rusqlite::Result<_>>()?)
}

pub fn remove(conn: &Connection, account_key: &str, kind: &str, key: &str) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM tombstones WHERE account_key=?1 AND entity_kind=?2 AND entity_key=?3",
        params![account_key, kind, key],
    )?)
}

pub fn prune(conn: &Connection, account_key: &str, before_ms: i64) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM tombstones WHERE account_key=?1 AND deleted_at_ms<?2",
        params![account_key, before_ms],
    )?)
}

pub fn prune_absent(
    conn: &Connection,
    account_key: &str,
    kind: &str,
    present_keys: &std::collections::HashSet<String>,
) -> Result<usize> {
    with_write_savepoint(conn, "tombstones_prune_absent", || {
        let existing: Vec<String> = {
            let mut stmt = conn.prepare(
                "SELECT entity_key FROM tombstones WHERE account_key=?1 AND entity_kind=?2",
            )?;
            let rows = stmt
                .query_map(params![account_key, kind], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let mut removed = 0usize;
        for key in existing {
            if !present_keys.contains(&key) {
                removed += conn.execute(
                    "DELETE FROM tombstones WHERE account_key=?1 AND entity_kind=?2 AND entity_key=?3",
                    params![account_key, kind, key],
                )?;
            }
        }
        Ok(removed)
    })
}

pub fn clear_for_kind(conn: &Connection, account_key: &str, kind: &str) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM tombstones WHERE account_key=?1 AND entity_kind=?2",
        params![account_key, kind],
    )?)
}
