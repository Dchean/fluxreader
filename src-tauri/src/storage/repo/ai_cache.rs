//! AI artifacts remain separate from articles_fts.
//! Summary artifacts are plain text/Markdown; translation artifacts are sanitized HTML with base_url.

use crate::storage::{
    now_ms,
    writer::{with_write_savepoint, writer_guard},
    ContractError, ErrorCode, Result,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Artifact {
    pub article_id: i64,
    pub product: String,
    pub content: String,
    pub signature: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Segment {
    pub article_id: i64,
    pub product: String,
    pub signature: String,
    pub segment_index: i64,
    pub content: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiCommitToken {
    pub ai_epoch: i64,
    pub content_id: Option<i64>,
    pub content_revision: Option<i64>,
    pub title: String,
}

fn article_url(conn: &Connection, article_id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT url FROM articles WHERE id=?1",
            [article_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

fn normalize_content(
    conn: &Connection,
    article_id: i64,
    product: &str,
    content: &str,
) -> Result<String> {
    if product == "translation" {
        let base_url = article_url(conn, article_id)?;
        Ok(crate::sanitize::sanitize(content, base_url.as_deref()))
    } else {
        Ok(content.to_owned())
    }
}

pub fn article_ai_commit_token(
    conn: &Connection,
    article_id: i64,
) -> Result<Option<AiCommitToken>> {
    Ok(conn
        .query_row(
            "SELECT a.ai_epoch,a.content_id,c.revision,a.title FROM articles a LEFT JOIN contents c ON c.id=a.content_id WHERE a.id=?1",
            [article_id],
            |row| {
                Ok(AiCommitToken {
                    ai_epoch: row.get(0)?,
                    content_id: row.get(1)?,
                    content_revision: row.get(2)?,
                    title: row.get(3)?,
                })
            },
        )
        .optional()?)
}

pub fn get(conn: &Connection, article_id: i64, product: &str) -> Result<Option<Artifact>> {
    let raw: Option<Artifact> = conn
        .query_row(
            "SELECT article_id,product,content,signature,created_at_ms,updated_at_ms FROM ai_artifacts WHERE article_id=?1 AND product=?2",
            params![article_id, product],
            |row| {
                Ok(Artifact {
                    article_id: row.get(0)?,
                    product: row.get(1)?,
                    content: row.get(2)?,
                    signature: row.get(3)?,
                    created_at_ms: row.get(4)?,
                    updated_at_ms: row.get(5)?,
                })
            },
        )
        .optional()?;
    match raw {
        Some(mut artifact) => {
            artifact.content =
                normalize_content(conn, article_id, &artifact.product, &artifact.content)?;
            Ok(Some(artifact))
        }
        None => Ok(None),
    }
}

pub fn get_valid(
    conn: &Connection,
    article_id: i64,
    product: &str,
    signature: &str,
) -> Result<Option<Artifact>> {
    Ok(get(conn, article_id, product)?.filter(|artifact| artifact.signature == signature))
}

pub fn put(
    conn: &Connection,
    article_id: i64,
    product: &str,
    content: &str,
    signature: &str,
) -> Result<()> {
    if signature.is_empty() {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "AI 缓存签名不能为空",
        ));
    }
    let content = normalize_content(conn, article_id, product, content)?;
    let _writer = writer_guard(conn)?;
    let now = now_ms();
    conn.execute("INSERT INTO ai_artifacts(article_id,product,content,signature,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?5) ON CONFLICT(article_id,product) DO UPDATE SET content=excluded.content,signature=excluded.signature,updated_at_ms=excluded.updated_at_ms",params![article_id,product,content,signature,now])?;
    Ok(())
}

pub fn clear_product(conn: &Connection, article_id: i64, product: &str) -> Result<usize> {
    with_write_savepoint(conn, "clear_ai_product", || {
        let changed = conn.execute(
            "DELETE FROM ai_artifacts WHERE article_id=?1 AND product=?2",
            params![article_id, product],
        )?;
        conn.execute(
            "DELETE FROM ai_segments WHERE article_id=?1 AND product=?2",
            params![article_id, product],
        )?;
        conn.execute(
            "UPDATE articles SET ai_epoch=ai_epoch+1 WHERE id=?1",
            [article_id],
        )?;
        Ok(changed)
    })
}

pub fn clear_product_checked(conn: &Connection, article_id: i64, product: &str) -> Result<bool> {
    if !matches!(product, "summary" | "translation") {
        return Err(ContractError::new(ErrorCode::Validate, "AI 产物类型无效"));
    }
    with_write_savepoint(conn, "clear_ai_product_checked", || {
        conn.execute(
            "DELETE FROM ai_artifacts WHERE article_id=?1 AND product=?2",
            params![article_id, product],
        )?;
        conn.execute(
            "DELETE FROM ai_segments WHERE article_id=?1 AND product=?2",
            params![article_id, product],
        )?;
        let updated = conn.execute(
            "UPDATE articles SET ai_epoch=ai_epoch+1 WHERE id=?1",
            [article_id],
        )?;
        Ok(updated > 0)
    })
}

pub fn put_checked(
    conn: &Connection,
    article_id: i64,
    product: &str,
    content: &str,
    signature: &str,
    expected_epoch: i64,
) -> Result<bool> {
    with_write_savepoint(conn, "put_ai_checked", || {
        let epoch: Option<i64> = conn
            .query_row(
                "SELECT ai_epoch FROM articles WHERE id=?1",
                [article_id],
                |row| row.get(0),
            )
            .optional()?;
        if epoch != Some(expected_epoch) {
            return Ok(false);
        }
        put(conn, article_id, product, content, signature)?;
        Ok(true)
    })
}

pub fn put_checked_token(
    conn: &Connection,
    article_id: i64,
    product: &str,
    content: &str,
    signature: &str,
    expected: &AiCommitToken,
) -> Result<bool> {
    with_write_savepoint(conn, "put_ai_checked_token", || {
        let Some(current) = article_ai_commit_token(conn, article_id)? else {
            return Ok(false);
        };
        if current != *expected {
            return Ok(false);
        }
        put(conn, article_id, product, content, signature)?;
        Ok(true)
    })
}

pub fn put_segment(
    conn: &Connection,
    article_id: i64,
    product: &str,
    signature: &str,
    index: i64,
    content: &str,
) -> Result<()> {
    if signature.is_empty() {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "AI 分段签名不能为空",
        ));
    }
    let content = normalize_content(conn, article_id, product, content)?;
    let _writer = writer_guard(conn)?;
    conn.execute("INSERT INTO ai_segments(article_id,product,signature,segment_index,content,created_at_ms) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(article_id,product,signature,segment_index) DO UPDATE SET content=excluded.content",params![article_id,product,signature,index,content,now_ms()])?;
    Ok(())
}

pub fn put_segment_checked(
    conn: &Connection,
    article_id: i64,
    product: &str,
    signature: &str,
    index: i64,
    content: &str,
    expected_epoch: i64,
) -> Result<bool> {
    with_write_savepoint(conn, "put_ai_segment_checked", || {
        let epoch: Option<i64> = conn
            .query_row(
                "SELECT ai_epoch FROM articles WHERE id=?1",
                [article_id],
                |row| row.get(0),
            )
            .optional()?;
        if epoch != Some(expected_epoch) {
            return Ok(false);
        }
        put_segment(conn, article_id, product, signature, index, content)?;
        Ok(true)
    })
}

pub fn list_segments(
    conn: &Connection,
    article_id: i64,
    product: &str,
    signature: &str,
) -> Result<Vec<Segment>> {
    let base_url = if product == "translation" {
        article_url(conn, article_id)?
    } else {
        None
    };
    let mut statement = conn.prepare(
        "SELECT article_id,product,signature,segment_index,content,created_at_ms FROM ai_segments WHERE article_id=?1 AND product=?2 AND signature=?3 ORDER BY segment_index",
    )?;
    let rows = statement
        .query_map(params![article_id, product, signature], |row| {
            let raw: String = row.get(4)?;
            let content = if product == "translation" {
                crate::sanitize::sanitize(&raw, base_url.as_deref())
            } else {
                raw
            };
            Ok(Segment {
                article_id: row.get(0)?,
                product: row.get(1)?,
                signature: row.get(2)?,
                segment_index: row.get(3)?,
                content,
                created_at_ms: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn segment_stats(
    conn: &Connection,
    article_id: i64,
    product: &str,
    signature: &str,
) -> Result<(usize, usize)> {
    let (completed, discarded): (i64, i64) = conn.query_row(
        "SELECT coalesce(sum(CASE WHEN signature=?3 THEN 1 ELSE 0 END),0),coalesce(sum(CASE WHEN signature<>?3 THEN 1 ELSE 0 END),0) FROM ai_segments WHERE article_id=?1 AND product=?2",
        params![article_id, product, signature],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok((completed as usize, discarded as usize))
}

pub fn invalidate_for_article(conn: &Connection, article_id: i64) -> Result<()> {
    let _writer = writer_guard(conn)?;
    conn.execute(
        "UPDATE articles SET ai_epoch=ai_epoch+1 WHERE id=?1",
        [article_id],
    )?;
    Ok(())
}

pub fn delete_stale_segments(
    conn: &Connection,
    article_id: i64,
    product: &str,
    signature: &str,
) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM ai_segments WHERE article_id=?1 AND product=?2 AND signature<>?3",
        params![article_id, product, signature],
    )?)
}
