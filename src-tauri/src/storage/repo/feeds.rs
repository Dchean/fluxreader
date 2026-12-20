//! Feed lifecycle writes own fetch generations and persisted retirement semantics.
//! Lifecycle policy follows .agents/decisions.md.

use crate::{
    contract::{AiMode, EntityOrigin, FeedLayoutChoice, FetchPolicy},
    storage::{
        enum_text, now_ms, required_change,
        writer::{with_write_savepoint, write_transaction, writer_guard},
        Result,
    },
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Feed {
    pub id: i64,
    pub folder_id: Option<i64>,
    pub feed_url: String,
    pub feed_url_norm: String,
    pub site_url: Option<String>,
    pub title: String,
    pub fetched_title: String,
    pub title_custom: Option<String>,
    pub favicon_url: Option<String>,
    pub origin: String,
    pub active: bool,
    pub remote_id: Option<i64>,
    pub lifecycle_version: i64,
    pub fetch_generation: i64,
    pub layout: String,
    pub fetch_policy: String,
    pub summary_mode: String,
    pub translate_mode: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub last_fetched_at_ms: Option<i64>,
    pub fail_count: i64,
    pub next_retry_at_ms: Option<i64>,
    pub fetch_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchSnapshot {
    pub id: i64,
    pub feed_url: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub fetch_generation: i64,
}

#[derive(Debug, Clone)]
pub struct FeedFullUpdate<'a> {
    pub folder_id: Option<i64>,
    pub title_custom: Option<&'a str>,
    pub site_url: Option<&'a str>,
    pub favicon_url: Option<&'a str>,
    pub layout: Option<FeedLayoutChoice>,
    pub fetch_policy: Option<FetchPolicy>,
    pub summary_mode: Option<AiMode>,
    pub translate_mode: Option<AiMode>,
}

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Feed> {
    Ok(Feed {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        feed_url: row.get(2)?,
        feed_url_norm: row.get(3)?,
        site_url: row.get(4)?,
        title: row.get(5)?,
        fetched_title: row.get(6)?,
        title_custom: row.get(7)?,
        favicon_url: row.get(8)?,
        origin: row.get(9)?,
        active: row.get(10)?,
        remote_id: row.get(11)?,
        lifecycle_version: row.get(12)?,
        fetch_generation: row.get(13)?,
        layout: row.get(14)?,
        fetch_policy: row.get(15)?,
        summary_mode: row.get(16)?,
        translate_mode: row.get(17)?,
        etag: row.get(18)?,
        last_modified: row.get(19)?,
        last_fetched_at_ms: row.get(20)?,
        fail_count: row.get(21)?,
        next_retry_at_ms: row.get(22)?,
        fetch_error: row.get(23)?,
    })
}
const COLUMNS: &str = "id,folder_id,feed_url,feed_url_norm,site_url,title,fetched_title,title_custom,favicon_url,origin,active,remote_id,lifecycle_version,fetch_generation,layout,fetch_policy,summary_mode,translate_mode,etag,last_modified,last_fetched_at_ms,fail_count,next_retry_at_ms,fetch_error";

#[derive(Debug, Clone)]
pub struct NewFeed<'a> {
    pub folder_id: Option<i64>,
    pub feed_url: &'a str,
    pub site_url: Option<&'a str>,
    pub title: &'a str,
    pub favicon_url: Option<&'a str>,
    pub origin: EntityOrigin,
}

#[derive(Debug, Clone)]
pub struct FeedUpdate<'a> {
    pub folder_id: Option<i64>,
    pub title_custom: Option<&'a str>,
    pub site_url: Option<&'a str>,
    pub favicon_url: Option<&'a str>,
}

pub fn update(conn: &Connection, id: i64, input: &FeedUpdate<'_>) -> Result<()> {
    let _writer = writer_guard(conn)?;
    let custom = input
        .title_custom
        .map(str::trim)
        .filter(|title| !title.is_empty());
    required_change(conn.execute("UPDATE feeds SET folder_id=?1,title_custom=?2,title=coalesce(?2,fetched_title),site_url=?3,favicon_url=?4,updated_at_ms=?5 WHERE id=?6",params![input.folder_id,custom,input.site_url,input.favicon_url,now_ms(),id])?,"订阅源")
}

pub fn bind_remote(
    conn: &Connection,
    id: i64,
    remote_id: Option<i64>,
    expected_lifecycle: i64,
) -> Result<bool> {
    with_write_savepoint(conn, "bind_feed_remote", || {
        let changed=conn.execute("UPDATE feeds SET remote_id=?1,fetch_generation=fetch_generation+1,fetch_policy=CASE WHEN ?1 IS NULL AND fetch_policy='remote' THEN 'inherit' ELSE fetch_policy END,updated_at_ms=?2 WHERE id=?3 AND lifecycle_version=?4",params![remote_id,now_ms(),id,expected_lifecycle])?;
        if changed > 0 {
            conn.execute("UPDATE sync_queue SET status='awaiting_binding',updated_at_ms=?1 WHERE article_id IN(SELECT id FROM articles WHERE feed_id=?2) AND status IN('pending','retry_wait','failed')",params![now_ms(),id])?;
        }
        Ok(changed > 0)
    })
}

pub fn reactivate(
    conn: &Connection,
    id: i64,
    folder_id: Option<i64>,
    account_key: &str,
) -> Result<()> {
    with_write_savepoint(conn, "reactivate_feed", || {
        let source = get(conn, id)?.ok_or_else(|| {
            crate::storage::ContractError::new(crate::storage::ErrorCode::NotFound, "订阅源不存在")
        })?;
        conn.execute("UPDATE feeds SET active=1,folder_id=?1,lifecycle_version=lifecycle_version+1,fetch_generation=fetch_generation+1,updated_at_ms=?2 WHERE id=?3",params![folder_id,now_ms(),id])?;
        super::tombstones::remove(conn, account_key, "feed", &source.feed_url_norm)?;
        Ok(())
    })
}

pub fn create(conn: &Connection, input: NewFeed<'_>) -> Result<i64> {
    let url_norm = crate::storage::url_norm::normalize_url(input.feed_url);
    let now = now_ms();
    let _writer = writer_guard(conn)?;
    conn.execute("INSERT INTO feeds(folder_id,feed_url,feed_url_norm,site_url,title,fetched_title,favicon_url,origin,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?5,?6,?7,?8,?8)",params![input.folder_id,input.feed_url,url_norm,input.site_url,input.title.trim(),input.favicon_url,enum_text(input.origin)?,now])?;
    Ok(conn.last_insert_rowid())
}
pub fn get(conn: &Connection, id: i64) -> Result<Option<Feed>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM feeds WHERE id=?1"),
            [id],
            from_row,
        )
        .optional()?)
}
pub fn list_active(conn: &Connection) -> Result<Vec<Feed>> {
    Ok(conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM feeds WHERE active=1 ORDER BY id"
        ))?
        .query_map([], from_row)?
        .collect::<rusqlite::Result<_>>()?)
}
pub fn list_sources(conn: &Connection) -> Result<Vec<Feed>> {
    Ok(conn.prepare(&format!("SELECT {COLUMNS} FROM feeds f WHERE f.active=1 OR EXISTS(SELECT 1 FROM articles a WHERE a.feed_id=f.id AND a.is_starred=1) ORDER BY f.active DESC,f.id"))?.query_map([],from_row)?.collect::<rusqlite::Result<_>>()?)
}
pub fn set_fetch_policy(conn: &Connection, id: i64, policy: FetchPolicy) -> Result<()> {
    let policy = enum_text(policy)?;
    with_write_savepoint(conn, "set_fetch_policy", || {
        if policy == "remote" {
            let binding: Option<Option<i64>> = conn
                .query_row("SELECT remote_id FROM feeds WHERE id=?1", [id], |row| {
                    row.get(0)
                })
                .optional()?;
            match binding {
                None => {
                    return Err(crate::storage::ContractError::new(
                        crate::storage::ErrorCode::NotFound,
                        "订阅源不存在",
                    ))
                }
                Some(None) => {
                    return Err(crate::storage::ContractError::new(
                        crate::storage::ErrorCode::Validate,
                        "未绑定远端的订阅源不能使用 remote 抓取方式",
                    ))
                }
                Some(Some(_)) => {}
            }
        }
        required_change(
            conn.execute(
                "UPDATE feeds SET fetch_policy=?1,updated_at_ms=?2 WHERE id=?3",
                params![policy, now_ms(), id],
            )?,
            "订阅源",
        )
    })
}
pub fn set_layout(conn: &Connection, id: i64, layout: FeedLayoutChoice) -> Result<()> {
    let _writer = writer_guard(conn)?;
    required_change(
        conn.execute(
            "UPDATE feeds SET layout=?1,updated_at_ms=?2 WHERE id=?3",
            params![enum_text(layout)?, now_ms(), id],
        )?,
        "订阅源",
    )
}
pub fn set_ai_modes(conn: &Connection, id: i64, summary: AiMode, translate: AiMode) -> Result<()> {
    let _writer = writer_guard(conn)?;
    required_change(
        conn.execute(
            "UPDATE feeds SET summary_mode=?1,translate_mode=?2,updated_at_ms=?3 WHERE id=?4",
            params![enum_text(summary)?, enum_text(translate)?, now_ms(), id],
        )?,
        "订阅源",
    )
}
pub fn effective_layout(
    conn: &Connection,
    id: i64,
) -> Result<Option<crate::contract::ContentLayout>> {
    let layout:Option<String>=conn.query_row("SELECT CASE WHEN f.layout='inherit' THEN coalesce(fo.layout,'article') ELSE f.layout END FROM feeds f LEFT JOIN folders fo ON fo.id=f.folder_id WHERE f.id=?1",[id],|row|row.get(0)).optional()?;
    layout
        .map(|value| {
            serde_json::from_value(serde_json::Value::String(value)).map_err(|_| {
                crate::storage::ContractError::new(
                    crate::storage::ErrorCode::Db,
                    "订阅源布局值无效",
                )
            })
        })
        .transpose()
}
pub fn set_active(conn: &Connection, id: i64, active: bool) -> Result<()> {
    let tx = write_transaction(conn)?;
    let changed=tx.execute("UPDATE feeds SET active=?1,lifecycle_version=lifecycle_version+1,fetch_generation=fetch_generation+1,updated_at_ms=?2 WHERE id=?3 AND active<>?1",params![active,now_ms(),id])?;
    if changed == 0 {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM feeds WHERE id=?1)",
            [id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(crate::storage::ContractError::new(
                crate::storage::ErrorCode::NotFound,
                "订阅源不存在",
            ));
        }
    }
    tx.commit()?;
    Ok(())
}
pub fn due_for_refresh(
    conn: &Connection,
    now: i64,
    interval_ms: i64,
    limit: usize,
) -> Result<Vec<Feed>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    Ok(conn.prepare(&format!("SELECT {COLUMNS} FROM feeds WHERE active=1 AND coalesce(next_retry_at_ms,0)<=?1 AND coalesce(last_fetched_at_ms,0)<=?1-?2 ORDER BY coalesce(last_fetched_at_ms,0),id LIMIT ?3"))?.query_map(params![now,interval_ms,limit],from_row)?.collect::<rusqlite::Result<_>>()?)
}
pub fn begin_fetch(conn: &Connection, id: i64) -> Result<Option<i64>> {
    let _writer = writer_guard(conn)?;
    let current: Option<i64> = conn
        .query_row(
            "SELECT fetch_generation FROM feeds WHERE id=?1 AND active=1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(current) = current else {
        return Ok(None);
    };
    if current == i64::MAX {
        return Err(crate::storage::ContractError::new(
            crate::storage::ErrorCode::Validate,
            "抓取代次已达上限",
        ));
    }
    let changed=conn.execute("UPDATE feeds SET fetch_generation=fetch_generation+1,updated_at_ms=?1 WHERE id=?2 AND active=1",params![now_ms(),id])?;
    if changed == 0 {
        return Ok(None);
    }
    Ok(Some(conn.query_row(
        "SELECT fetch_generation FROM feeds WHERE id=?1",
        [id],
        |row| row.get(0),
    )?))
}
pub fn finish_fetch(
    conn: &Connection,
    id: i64,
    generation: i64,
    fetched_at_ms: i64,
    etag: Option<&str>,
    last_modified: Option<&str>,
    error: Option<&str>,
) -> Result<bool> {
    let _writer = writer_guard(conn)?;
    let changed = if let Some(error) = error {
        let failures: Option<i64> = conn
            .query_row(
                "SELECT fail_count FROM feeds WHERE id=?1 AND fetch_generation=?2 AND active=1",
                params![id, generation],
                |row| row.get(0),
            )
            .optional()?;
        let Some(failures) = failures else {
            return Ok(false);
        };
        const RETRY_BACKOFF_MS: [i64; 4] = [300_000, 300_000, 1_800_000, 7_200_000];
        let retry_delay = RETRY_BACKOFF_MS[failures.clamp(0, 3) as usize];
        conn.execute("UPDATE feeds SET fail_count=fail_count+1,fetch_error=?1,next_retry_at_ms=?2,updated_at_ms=?3 WHERE id=?4 AND fetch_generation=?5 AND active=1",params![error,fetched_at_ms.saturating_add(retry_delay),fetched_at_ms,id,generation])?
    } else {
        conn.execute("UPDATE feeds SET fail_count=0,fetch_error=NULL,next_retry_at_ms=NULL,last_fetched_at_ms=?1,etag=?2,last_modified=?3,updated_at_ms=?1 WHERE id=?4 AND fetch_generation=?5 AND active=1",params![fetched_at_ms,etag,last_modified,id,generation])?
    };
    Ok(changed == 1)
}

pub fn retire_or_delete_feed(conn: &Connection, id: i64, account_key: &str) -> Result<()> {
    with_write_savepoint(conn, "retire_feed", || {
        let info:Option<(String,Option<i64>,Option<String>)>=conn.query_row("SELECT f.feed_url_norm,f.remote_id,fo.layout FROM feeds f LEFT JOIN folders fo ON fo.id=f.folder_id WHERE f.id=?1",[id],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).optional()?;
        let Some((feed_url_norm, remote_id, folder_layout)) = info else {
            return Err(crate::storage::ContractError::new(
                crate::storage::ErrorCode::NotFound,
                "订阅源不存在",
            ));
        };
        conn.execute("UPDATE feeds SET active=0,lifecycle_version=lifecycle_version+1,fetch_generation=fetch_generation+1,layout=CASE WHEN layout='inherit' THEN coalesce(?1,'article') ELSE layout END,updated_at_ms=?2 WHERE id=?3",params![folder_layout,now_ms(),id])?;
        conn.execute("INSERT INTO tombstones(account_key,entity_kind,entity_key,remote_id,deleted_at_ms) VALUES(?1,'feed',?2,?3,?4) ON CONFLICT(account_key,entity_kind,entity_key) DO UPDATE SET remote_id=excluded.remote_id,deleted_at_ms=excluded.deleted_at_ms",params![account_key,feed_url_norm,remote_id,now_ms()])?;
        conn.execute(
            "DELETE FROM articles WHERE feed_id=?1 AND is_starred=0",
            [id],
        )?;
        let starred: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM articles WHERE feed_id=?1 AND is_starred=1)",
            [id],
            |row| row.get(0),
        )?;
        let unresolved:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM subscription_outbox WHERE feed_url_norm=?1 AND status='pending')",[&feed_url_norm],|row|row.get(0))?;
        if starred || unresolved {
            conn.execute("UPDATE feeds SET folder_id=NULL WHERE id=?1", [id])?;
        }
        Ok(())
    })
}

pub fn disconnect_remote_data(conn: &Connection) -> Result<()> {
    with_write_savepoint(conn, "disconnect_remote_data", || {
        let now = now_ms();
        conn.execute(
            "UPDATE feeds SET layout=coalesce((SELECT layout FROM folders WHERE id=feeds.folder_id),'article') WHERE origin='local' AND layout='inherit' AND folder_id IN(SELECT id FROM folders WHERE origin='remote')",
            [],
        )?;
        let has_orphaned_local: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM feeds WHERE origin='local' AND active=1 AND folder_id IN(SELECT id FROM folders WHERE origin='remote'))",
            [],
            |r| r.get(0),
        )?;
        if has_orphaned_local {
            let local_uncategorized =
                super::folders::ensure_uncategorized(conn, EntityOrigin::Local)?;
            conn.execute(
                "UPDATE feeds SET folder_id=?1,updated_at_ms=?2 WHERE origin='local' AND active=1 AND folder_id IN(SELECT id FROM folders WHERE origin='remote')",
                params![local_uncategorized, now],
            )?;
        }
        conn.execute(
            "DELETE FROM articles WHERE feed_id IN(SELECT id FROM feeds WHERE origin='remote') AND is_starred=0",
            [],
        )?;
        conn.execute(
            "UPDATE feeds SET origin='local',remote_id=NULL,active=0,fetch_policy=CASE WHEN fetch_policy='remote' THEN 'inherit' ELSE fetch_policy END,fetch_generation=fetch_generation+1,lifecycle_version=lifecycle_version+1,updated_at_ms=?1 WHERE origin='remote'",
            [now],
        )?;
        conn.execute(
            "UPDATE feeds SET remote_id=NULL,fetch_policy=CASE WHEN fetch_policy='remote' THEN 'inherit' ELSE fetch_policy END,fetch_generation=fetch_generation+1,lifecycle_version=lifecycle_version+1,updated_at_ms=?1 WHERE origin='local' AND remote_id IS NOT NULL",
            [now],
        )?;
        conn.execute(
            "UPDATE articles SET remote_id=NULL,remote_origin_feed_id=NULL",
            [],
        )?;
        conn.execute("DELETE FROM folders WHERE origin='remote'", [])?;
        conn.execute("DELETE FROM sync_queue", [])?;
        conn.execute("DELETE FROM subscription_outbox", [])?;
        conn.execute("DELETE FROM sync_cursors", [])?;
        conn.execute("DELETE FROM tombstones", [])?;
        conn.execute(
            "DELETE FROM settings WHERE key IN('greader_password','greader_endpoint','greader_username','sync_protocol','endpoint_resolved')",
            [],
        )?;
        super::sync_state::bump_sync_generation(conn)?;
        Ok(())
    })
}

pub fn list_by_folder(conn: &Connection, folder_id: i64) -> Result<Vec<Feed>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM feeds WHERE folder_id=?1 AND active=1 ORDER BY id"
    ))?;
    let rows = stmt
        .query_map([folder_id], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn find_by_url_norm(conn: &Connection, feed_url: &str) -> Result<Option<Feed>> {
    let norm = crate::storage::url_norm::normalize_url(feed_url);
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM feeds WHERE feed_url_norm=?1 ORDER BY active DESC,id LIMIT 1"),
            [norm],
            from_row,
        )
        .optional()?)
}

pub fn exists_by_url(conn: &Connection, feed_url: &str) -> Result<bool> {
    let norm = crate::storage::url_norm::normalize_url(feed_url);
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM feeds WHERE feed_url=?1 OR feed_url_norm=?2)",
        params![feed_url, norm],
        |r| r.get(0),
    )?)
}

pub fn url_by_id(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT feed_url FROM feeds WHERE id=?1", [id], |r| r.get(0))
        .optional()?)
}

pub fn remote_info(conn: &Connection, id: i64) -> Result<Option<(Option<i64>, String, i64)>> {
    Ok(conn
        .query_row(
            "SELECT remote_id,feed_url,lifecycle_version FROM feeds WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
}

pub fn folder_label(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT fo.name FROM feeds f JOIN folders fo ON fo.id=f.folder_id WHERE f.id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn set_custom_title(conn: &Connection, id: i64, custom_title: Option<&str>) -> Result<()> {
    let _writer = writer_guard(conn)?;
    let custom = custom_title.map(str::trim).filter(|s| !s.is_empty());
    required_change(
        conn.execute(
            "UPDATE feeds SET title_custom=?1,title=coalesce(?1,fetched_title),updated_at_ms=?2 WHERE id=?3",
            params![custom, now_ms(), id],
        )?,
        "订阅源",
    )
}

pub fn set_title_and_icon(
    conn: &Connection,
    id: i64,
    fetched_title: Option<&str>,
    favicon_url: Option<&str>,
    site_url: Option<&str>,
) -> Result<()> {
    let _writer = writer_guard(conn)?;
    let fetched = fetched_title.map(str::trim).filter(|s| !s.is_empty());
    required_change(
        conn.execute(
            "UPDATE feeds SET fetched_title=coalesce(?1,fetched_title),title=coalesce(title_custom,?1,fetched_title),favicon_url=coalesce(?2,favicon_url),site_url=coalesce(?3,site_url),updated_at_ms=?4 WHERE id=?5",
            params![fetched, favicon_url, site_url, now_ms(), id],
        )?,
        "订阅源",
    )
}

pub fn begin_fetch_snapshot(conn: &Connection, id: i64) -> Result<Option<FetchSnapshot>> {
    with_write_savepoint(conn, "begin_fetch_snapshot", || {
        let Some(generation) = begin_fetch(conn, id)? else {
            return Ok(None);
        };
        Ok(conn
            .query_row(
                "SELECT id,feed_url,etag,last_modified FROM feeds WHERE id=?1",
                [id],
                |r| {
                    Ok(FetchSnapshot {
                        id: r.get(0)?,
                        feed_url: r.get(1)?,
                        etag: r.get(2)?,
                        last_modified: r.get(3)?,
                        fetch_generation: generation,
                    })
                },
            )
            .optional()?)
    })
}

pub fn set_fetch_state(
    conn: &Connection,
    id: i64,
    fetched_at_ms: i64,
    etag: Option<&str>,
    last_modified: Option<&str>,
    error: Option<&str>,
) -> Result<()> {
    let _writer = writer_guard(conn)?;
    let changed = if let Some(error) = error {
        let failures: i64 = conn
            .query_row("SELECT fail_count FROM feeds WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or_else(|| {
                crate::storage::ContractError::new(
                    crate::storage::ErrorCode::NotFound,
                    "订阅源不存在",
                )
            })?;
        const RETRY_BACKOFF_MS: [i64; 4] = [300_000, 300_000, 1_800_000, 7_200_000];
        let delay = RETRY_BACKOFF_MS[failures.clamp(0, 3) as usize];
        conn.execute(
            "UPDATE feeds SET fail_count=fail_count+1,fetch_error=?1,next_retry_at_ms=?2,updated_at_ms=?3 WHERE id=?4",
            params![error, fetched_at_ms.saturating_add(delay), fetched_at_ms, id],
        )?
    } else {
        conn.execute(
            "UPDATE feeds SET fail_count=0,fetch_error=NULL,next_retry_at_ms=NULL,last_fetched_at_ms=?1,etag=?2,last_modified=?3,updated_at_ms=?1 WHERE id=?4",
            params![fetched_at_ms, etag, last_modified, id],
        )?
    };
    required_change(changed, "订阅源")
}

pub fn match_remote_feed(
    conn: &Connection,
    remote_id: i64,
    feed_url: &str,
) -> Result<Option<Feed>> {
    if let Some(by_remote) = conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM feeds WHERE remote_id=?1"),
            [remote_id],
            from_row,
        )
        .optional()?
    {
        return Ok(Some(by_remote));
    }
    if let Some(by_norm) = find_by_url_norm(conn, feed_url)? {
        if by_norm.remote_id.is_none() || by_norm.remote_id == Some(remote_id) {
            return Ok(Some(by_norm));
        }
    }
    Ok(None)
}

pub fn unbound_remote_feeds(conn: &Connection) -> Result<Vec<Feed>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM feeds WHERE active=1 AND origin='remote' AND remote_id IS NULL ORDER BY id"
    ))?;
    let rows = stmt
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn remote_feed_binding_count(conn: &Connection) -> Result<usize> {
    let count: i64 = conn.query_row(
        "SELECT count(*) FROM feeds WHERE active=1 AND remote_id IS NOT NULL",
        [],
        |r| r.get(0),
    )?;
    Ok(count as usize)
}

pub fn has_remote_feed_binding(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM feeds WHERE active=1 AND remote_id IS NOT NULL)",
        [],
        |r| r.get(0),
    )?)
}

pub fn count_unbound_local(conn: &Connection) -> Result<usize> {
    let count: i64 = conn.query_row(
        "SELECT count(*) FROM feeds WHERE active=1 AND origin='local' AND remote_id IS NULL",
        [],
        |r| r.get(0),
    )?;
    Ok(count as usize)
}

pub fn list_unbound_local(conn: &Connection) -> Result<Vec<Feed>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM feeds WHERE active=1 AND origin='local' AND remote_id IS NULL ORDER BY id"
    ))?;
    let rows = stmt
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn update_full(conn: &Connection, id: i64, input: &FeedFullUpdate<'_>) -> Result<()> {
    with_write_savepoint(conn, "update_feed_full", || {
        if let Some(policy) = input.fetch_policy {
            set_fetch_policy(conn, id, policy)?;
        }
        let custom = input
            .title_custom
            .map(str::trim)
            .filter(|title| !title.is_empty());
        let layout = input.layout.map(enum_text).transpose()?;
        let summary = input.summary_mode.map(enum_text).transpose()?;
        let translate = input.translate_mode.map(enum_text).transpose()?;
        required_change(
            conn.execute(
                "UPDATE feeds SET folder_id=?1,title_custom=?2,title=coalesce(?2,fetched_title),site_url=coalesce(?3,site_url),favicon_url=coalesce(?4,favicon_url),layout=coalesce(?5,layout),summary_mode=coalesce(?6,summary_mode),translate_mode=coalesce(?7,translate_mode),updated_at_ms=?8 WHERE id=?9",
                params![
                    input.folder_id,
                    custom,
                    input.site_url,
                    input.favicon_url,
                    layout,
                    summary,
                    translate,
                    now_ms(),
                    id
                ],
            )?,
            "订阅源",
        )
    })
}

#[derive(Debug, Default, Clone)]
pub struct FeedPatch<'a> {
    pub folder_id: Option<Option<i64>>,
    pub title_custom: Option<Option<&'a str>>,
    pub site_url: Option<Option<&'a str>>,
    pub favicon_url: Option<Option<&'a str>>,
    pub layout: Option<FeedLayoutChoice>,
    pub fetch_policy: Option<FetchPolicy>,
    pub summary_mode: Option<AiMode>,
    pub translate_mode: Option<AiMode>,
}

pub fn patch_feed(conn: &Connection, id: i64, patch: &FeedPatch<'_>) -> Result<()> {
    with_write_savepoint(conn, "patch_feed", || {
        let existing = get(conn, id)?.ok_or_else(|| {
            crate::storage::ContractError::new(crate::storage::ErrorCode::NotFound, "订阅源不存在")
        })?;
        if let Some(policy) = patch.fetch_policy {
            set_fetch_policy(conn, id, policy)?;
        }
        let folder_id = patch.folder_id.unwrap_or(existing.folder_id);
        let title_custom = match patch.title_custom {
            Some(custom) => custom
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            None => existing.title_custom.clone(),
        };
        let site_url = match patch.site_url {
            Some(v) => v.map(str::to_owned),
            None => existing.site_url.clone(),
        };
        let favicon_url = match patch.favicon_url {
            Some(v) => v.map(str::to_owned),
            None => existing.favicon_url.clone(),
        };
        let layout = match patch.layout {
            Some(v) => enum_text(v)?,
            None => existing.layout,
        };
        let summary_mode = match patch.summary_mode {
            Some(v) => enum_text(v)?,
            None => existing.summary_mode,
        };
        let translate_mode = match patch.translate_mode {
            Some(v) => enum_text(v)?,
            None => existing.translate_mode,
        };
        required_change(
            conn.execute(
                "UPDATE feeds SET folder_id=?1,title_custom=?2,title=coalesce(?2,fetched_title),site_url=?3,favicon_url=?4,layout=?5,summary_mode=?6,translate_mode=?7,updated_at_ms=?8 WHERE id=?9",
                params![
                    folder_id,
                    title_custom,
                    site_url,
                    favicon_url,
                    layout,
                    summary_mode,
                    translate_mode,
                    now_ms(),
                    id
                ],
            )?,
            "订阅源",
        )
    })
}

#[allow(clippy::too_many_arguments)]
pub fn reactivate_preserving_ai_modes(
    conn: &Connection,
    id: i64,
    folder_id: Option<i64>,
    title: &str,
    title_custom: Option<&str>,
    site_url: Option<&str>,
    favicon_url: Option<&str>,
    layout: Option<FeedLayoutChoice>,
    origin: EntityOrigin,
    account_key: &str,
) -> Result<()> {
    with_write_savepoint(conn, "reactivate_preserving_ai_modes", || {
        let source = get(conn, id)?.ok_or_else(|| {
            crate::storage::ContractError::new(crate::storage::ErrorCode::NotFound, "订阅源不存在")
        })?;
        let custom = title_custom.map(str::trim).filter(|s| !s.is_empty());
        let fetched = title.trim();
        let layout_text = layout.map(enum_text).transpose()?;
        conn.execute(
            "UPDATE feeds SET active=1,folder_id=?1,fetched_title=?2,title_custom=?3,title=coalesce(?3,?2),site_url=coalesce(?4,site_url),favicon_url=coalesce(?5,favicon_url),layout=coalesce(?6,layout),origin=?7,lifecycle_version=lifecycle_version+1,fetch_generation=fetch_generation+1,updated_at_ms=?8 WHERE id=?9",
            params![
                folder_id,
                fetched,
                custom,
                site_url,
                favicon_url,
                layout_text,
                enum_text(origin)?,
                now_ms(),
                id
            ],
        )?;
        super::tombstones::remove(conn, account_key, "feed", &source.feed_url_norm)?;
        Ok(())
    })
}

pub fn export_with_folders(conn: &Connection) -> Result<Vec<(String, String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT f.title,f.feed_url,fo.name FROM feeds f LEFT JOIN folders fo ON fo.id=f.folder_id WHERE f.active=1 ORDER BY coalesce(fo.name,''),f.title,f.id",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn purge_remote_data_in(tx: &Connection) -> Result<(usize, usize)> {
    with_write_savepoint(tx, "purge_remote_data_in", || {
        let now = now_ms();
        tx.execute(
            "UPDATE feeds SET layout=coalesce((SELECT layout FROM folders WHERE id=feeds.folder_id),'article') WHERE origin='local' AND layout='inherit' AND folder_id IN(SELECT id FROM folders WHERE origin='remote')",
            [],
        )?;
        let has_orphaned_local: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM feeds WHERE origin='local' AND active=1 AND folder_id IN(SELECT id FROM folders WHERE origin='remote'))",
            [],
            |r| r.get(0),
        )?;
        if has_orphaned_local {
            let local_uncategorized =
                super::folders::ensure_uncategorized(tx, EntityOrigin::Local)?;
            tx.execute(
                "UPDATE feeds SET folder_id=?1,updated_at_ms=?2 WHERE origin='local' AND active=1 AND folder_id IN(SELECT id FROM folders WHERE origin='remote')",
                params![local_uncategorized, now],
            )?;
        }
        tx.execute(
            "DELETE FROM articles WHERE feed_id IN(SELECT id FROM feeds WHERE origin='remote') AND is_starred=0",
            [],
        )?;
        let removed_feeds = tx.execute(
            "UPDATE feeds SET origin='local',remote_id=NULL,active=0,fetch_policy=CASE WHEN fetch_policy='remote' THEN 'inherit' ELSE fetch_policy END,fetch_generation=fetch_generation+1,lifecycle_version=lifecycle_version+1,updated_at_ms=?1 WHERE origin='remote'",
            [now],
        )?;
        tx.execute(
            "UPDATE feeds SET remote_id=NULL,fetch_policy=CASE WHEN fetch_policy='remote' THEN 'inherit' ELSE fetch_policy END,fetch_generation=fetch_generation+1,lifecycle_version=lifecycle_version+1,updated_at_ms=?1 WHERE origin='local' AND remote_id IS NOT NULL",
            [now],
        )?;
        let unbound_articles = tx.execute(
            "UPDATE articles SET remote_id=NULL,remote_origin_feed_id=NULL WHERE remote_id IS NOT NULL OR remote_origin_feed_id IS NOT NULL",
            [],
        )?;
        tx.execute("DELETE FROM folders WHERE origin='remote'", [])?;
        tx.execute("DELETE FROM sync_queue", [])?;
        Ok((removed_feeds, unbound_articles))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSubscriptionUpsert {
    pub feed_id: i64,
    pub created: bool,
    pub changed: bool,
    pub lifecycle_version: i64,
}

pub fn upsert_remote_subscription(
    conn: &Connection,
    account_key: &str,
    remote_id: i64,
    feed_url: &str,
    title: &str,
    site_url: Option<&str>,
    folder_id: i64,
) -> Result<Option<RemoteSubscriptionUpsert>> {
    let norm = crate::storage::url_norm::normalize_url(feed_url);
    with_write_savepoint(conn, "upsert_remote_subscription", || {
        let now = now_ms();
        let trimmed_title = title.trim();
        let is_tombstoned =
            super::tombstones::contains_feed(conn, account_key, &norm, Some(remote_id))?
                || (!account_key.is_empty()
                    && super::tombstones::contains_feed(conn, "", &norm, Some(remote_id))?);
        let existing = match_remote_feed(conn, remote_id, feed_url)?;
        if let Some(feed) = existing {
            if !feed.active {
                if is_tombstoned {
                    return Ok(None);
                }
                let reactivated_fetched = if trimmed_title.is_empty() {
                    feed.fetched_title.as_str()
                } else {
                    trimmed_title
                };
                let reactivated_title = feed
                    .title_custom
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(reactivated_fetched);
                conn.execute(
                    "UPDATE feeds SET active=1,folder_id=?1,remote_id=?2,fetched_title=?3,title=?4,site_url=coalesce(?5,site_url),lifecycle_version=lifecycle_version+1,fetch_generation=fetch_generation+1,updated_at_ms=?6 WHERE id=?7",
                    params![
                        folder_id,
                        remote_id,
                        reactivated_fetched,
                        reactivated_title,
                        site_url,
                        now,
                        feed.id
                    ],
                )?;
                let lifecycle: i64 = conn.query_row(
                    "SELECT lifecycle_version FROM feeds WHERE id=?1",
                    [feed.id],
                    |r| r.get(0),
                )?;
                return Ok(Some(RemoteSubscriptionUpsert {
                    feed_id: feed.id,
                    created: true,
                    changed: true,
                    lifecycle_version: lifecycle,
                }));
            }
            let mut changed = false;
            if feed.remote_id != Some(remote_id) {
                let _ = bind_remote(conn, feed.id, Some(remote_id), feed.lifecycle_version)?;
                changed = true;
            }
            let new_folder = if feed.origin == "remote" {
                Some(folder_id)
            } else {
                feed.folder_id.or(Some(folder_id))
            };
            let new_site = site_url
                .map(str::to_owned)
                .or_else(|| feed.site_url.clone());
            let new_fetched = if !trimmed_title.is_empty() {
                trimmed_title.to_owned()
            } else {
                feed.fetched_title.clone()
            };
            let effective_custom = feed
                .title_custom
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let new_title = effective_custom.unwrap_or(&new_fetched);
            let new_url = if feed.remote_id == Some(remote_id) && !feed_url.trim().is_empty() {
                feed_url.trim()
            } else {
                feed.feed_url.as_str()
            };
            let new_url_norm = crate::storage::url_norm::normalize_url(new_url);
            if new_folder != feed.folder_id
                || new_site != feed.site_url
                || new_fetched != feed.fetched_title
                || new_title != feed.title
                || new_url != feed.feed_url
                || new_url_norm != feed.feed_url_norm
            {
                conn.execute(
                    "UPDATE feeds SET folder_id=?1,fetched_title=?2,title_custom=nullif(trim(coalesce(title_custom,'')),''),title=?3,site_url=?4,feed_url=?5,feed_url_norm=?6,updated_at_ms=?7 WHERE id=?8",
                    params![
                        new_folder,
                        new_fetched,
                        new_title,
                        new_site,
                        new_url,
                        new_url_norm,
                        now,
                        feed.id
                    ],
                )?;
                changed = true;
            }
            let lifecycle: i64 = conn.query_row(
                "SELECT lifecycle_version FROM feeds WHERE id=?1",
                [feed.id],
                |r| r.get(0),
            )?;
            return Ok(Some(RemoteSubscriptionUpsert {
                feed_id: feed.id,
                created: false,
                changed,
                lifecycle_version: lifecycle,
            }));
        }
        if is_tombstoned {
            return Ok(None);
        }
        conn.execute(
            "INSERT INTO feeds(folder_id,feed_url,feed_url_norm,site_url,title,fetched_title,origin,active,remote_id,lifecycle_version,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?5,'remote',1,?6,1,?7,?7)",
            params![folder_id, feed_url, norm, site_url, trimmed_title, remote_id, now],
        )?;
        Ok(Some(RemoteSubscriptionUpsert {
            feed_id: conn.last_insert_rowid(),
            created: true,
            changed: true,
            lifecycle_version: 1,
        }))
    })
}

pub fn retire_remote_unsubscribed(conn: &Connection, id: i64) -> Result<()> {
    with_write_savepoint(conn, "retire_remote_unsubscribed", || {
        let info: Option<Option<String>> = conn
            .query_row(
                "SELECT fo.layout FROM feeds f LEFT JOIN folders fo ON fo.id=f.folder_id WHERE f.id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(folder_layout) = info else {
            return Err(crate::storage::ContractError::new(
                crate::storage::ErrorCode::NotFound,
                "订阅源不存在",
            ));
        };
        conn.execute(
            "UPDATE feeds SET active=0,remote_id=NULL,fetch_policy=CASE WHEN fetch_policy='remote' THEN 'inherit' ELSE fetch_policy END,lifecycle_version=lifecycle_version+1,fetch_generation=fetch_generation+1,layout=CASE WHEN layout='inherit' THEN coalesce(?1,'article') ELSE layout END,updated_at_ms=?2 WHERE id=?3",
            params![folder_layout, now_ms(), id],
        )?;
        conn.execute(
            "DELETE FROM articles WHERE feed_id=?1 AND is_starred=0",
            [id],
        )?;
        let starred: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM articles WHERE feed_id=?1 AND is_starred=1)",
            [id],
            |row| row.get(0),
        )?;
        if starred {
            conn.execute("UPDATE feeds SET folder_id=NULL WHERE id=?1", [id])?;
        }
        Ok(())
    })
}

pub fn set_favicon_if_empty(
    conn: &Connection,
    id: i64,
    expected_feed_url: &str,
    favicon_url: &str,
) -> Result<bool> {
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE feeds SET favicon_url=?1,updated_at_ms=?2 WHERE id=?3 AND feed_url=?4 AND (favicon_url IS NULL OR trim(favicon_url)='')",
        params![favicon_url, now_ms(), id, expected_feed_url],
    )?;
    Ok(changed > 0)
}

pub fn inactive_remote_bindings(conn: &Connection) -> Result<Vec<(i64, String)>> {
    let mut stmt = conn.prepare(
        "SELECT remote_id,feed_url_norm FROM feeds WHERE active=0 AND remote_id IS NOT NULL ORDER BY id",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn list_active_remote_origin(conn: &Connection) -> Result<Vec<Feed>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM feeds WHERE active=1 AND origin='remote' ORDER BY id"
    ))?;
    let rows = stmt
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
