//! Alias uniqueness distinguishes permanent GUIDs from reusable URL candidates.
//! Identity rules follow .agents/decisions.md.

use crate::storage::{
    now_ms,
    writer::{with_write_savepoint, writer_guard},
    ContractError, ErrorCode, Result,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Alias {
    pub feed_id: i64,
    pub article_id: i64,
    pub kind: String,
    pub value: String,
    pub created_at_ms: i64,
}

pub fn insert_many(conn: &Connection, aliases: &[(i64, i64, String, String)]) -> Result<usize> {
    with_write_savepoint(conn, "insert_aliases", || {
        let mut statement=conn.prepare_cached("INSERT OR IGNORE INTO article_aliases(feed_id,article_id,kind,value,created_at_ms) VALUES(?1,?2,?3,?4,?5)")?;
        let mut changed = 0;
        for (feed_id, article_id, kind, value) in aliases {
            if !matches!(kind.as_str(), "guid" | "url_norm") || value.is_empty() {
                return Err(ContractError::new(
                    ErrorCode::Validate,
                    "文章别名类型或值无效",
                ));
            }
            let matches: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM articles WHERE id=?1 AND feed_id=?2)",
                params![article_id, feed_id],
                |row| row.get(0),
            )?;
            if !matches {
                return Err(ContractError::new(
                    ErrorCode::Validate,
                    "文章别名所属源与文章不一致",
                ));
            }
            changed += statement.execute(params![feed_id, article_id, kind, value, now_ms()])?;
        }
        Ok(changed)
    })
}

pub fn candidates(conn: &Connection, feed_id: i64, kind: &str, value: &str) -> Result<Vec<i64>> {
    Ok(conn.prepare("SELECT DISTINCT article_id FROM article_aliases WHERE feed_id=?1 AND kind=?2 AND value=?3 ORDER BY article_id")?.query_map(params![feed_id,kind,value],|row|row.get(0))?.collect::<rusqlite::Result<_>>()?)
}

pub fn for_article(conn: &Connection, article_id: i64) -> Result<Vec<Alias>> {
    Ok(conn.prepare("SELECT feed_id,article_id,kind,value,created_at_ms FROM article_aliases WHERE article_id=?1 ORDER BY kind,value")?.query_map([article_id],|row|Ok(Alias{feed_id:row.get(0)?,article_id:row.get(1)?,kind:row.get(2)?,value:row.get(3)?,created_at_ms:row.get(4)?}))?.collect::<rusqlite::Result<_>>()?)
}

pub fn remove(
    conn: &Connection,
    feed_id: i64,
    article_id: i64,
    kind: &str,
    value: &str,
) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM article_aliases WHERE feed_id=?1 AND article_id=?2 AND kind=?3 AND value=?4",
        params![feed_id, article_id, kind, value],
    )?)
}
