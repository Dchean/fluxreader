//! Content identity uses SHA-256 followed by byte-level equality verification.
//! Text length semantics follow .agents/decisions.md.

use crate::storage::{
    now_ms,
    writer::{try_write_transaction, with_write_savepoint, writer_guard},
    Result,
};
use crate::storage::{ContractError, ErrorCode};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Content {
    pub id: i64,
    pub identity: String,
    pub extraction_source: String,
    pub fulltext_extracted: bool,
    pub content_html: Option<String>,
    pub body_text: String,
    pub text_len: i64,
    pub images_json: String,
    pub image_count: i64,
    pub revision: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}
#[derive(Debug, Clone)]
pub struct ContentInput<'a> {
    pub extraction_source: &'a str,
    pub content_html: Option<&'a str>,
    pub body_text: &'a str,
    pub images: &'a [String],
    pub fulltext_extracted: bool,
    pub base_url: Option<&'a str>,
}

struct ExistingContent {
    id: i64,
    revision: i64,
    content_html: Option<String>,
    body_text: String,
    extraction_source: String,
    images_json: String,
    fulltext_extracted: bool,
}

pub(crate) fn identity(source: &str, html: Option<&str>, body: &str, images_json: &str) -> String {
    let html = html.unwrap_or("");
    let mut digest = Sha256::new();
    digest.update((source.len() as u64).to_be_bytes());
    digest.update(source.as_bytes());
    digest.update((html.len() as u64).to_be_bytes());
    digest.update(html.as_bytes());
    digest.update((body.len() as u64).to_be_bytes());
    digest.update(body.as_bytes());
    digest.update((images_json.len() as u64).to_be_bytes());
    digest.update(images_json.as_bytes());
    format!(
        "h|{:x}|{}|{}|{}",
        digest.finalize(),
        html.len(),
        body.len(),
        images_json.len()
    )
}

fn sanitized(input: &ContentInput<'_>) -> Result<(String, Option<String>, String, String, i64)> {
    let html = input
        .content_html
        .map(|html| crate::sanitize::sanitize(html, input.base_url))
        .filter(|html| !html.is_empty());
    let body = input.body_text.to_owned();
    let mut images = input.images.to_vec();
    if let Some(html) = &html {
        for image in crate::sanitize::ordered_images(html) {
            if !images.contains(&image) {
                images.push(image);
            }
        }
    }
    let images_json = serde_json::to_string(&images)?;
    let text_len = i64::try_from(body.trim().chars().count()).unwrap_or(i64::MAX);
    let key = identity(
        input.extraction_source,
        html.as_deref(),
        &body,
        &images_json,
    );
    Ok((key, html, body, images_json, text_len))
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Content>> {
    get_with_base(conn, id, None)
}

pub fn get_with_base(
    conn: &Connection,
    id: i64,
    base_url: Option<&str>,
) -> Result<Option<Content>> {
    Ok(conn
        .query_row(
            "SELECT id,identity,extraction_source,fulltext_extracted,content_html,body_text,text_len,images_json,image_count,revision,created_at_ms,updated_at_ms FROM contents WHERE id=?1",
            [id],
            |row| {
                let raw_html: Option<String> = row.get(4)?;
                let content_html = raw_html
                    .map(|html| crate::sanitize::sanitize(&html, base_url))
                    .filter(|html| !html.is_empty());
                Ok(Content {
                    id: row.get(0)?,
                    identity: row.get(1)?,
                    extraction_source: row.get(2)?,
                    fulltext_extracted: row.get(3)?,
                    content_html,
                    body_text: row.get(5)?,
                    text_len: row.get(6)?,
                    images_json: row.get(7)?,
                    image_count: row.get(8)?,
                    revision: row.get(9)?,
                    created_at_ms: row.get(10)?,
                    updated_at_ms: row.get(11)?,
                })
            },
        )
        .optional()?)
}

pub fn store(conn: &Connection, input: &ContentInput<'_>) -> Result<(i64, i64, bool)> {
    if !matches!(input.extraction_source, "rss" | "readability") {
        return Err(ContractError::new(ErrorCode::Validate, "正文来源无效"));
    }
    with_write_savepoint(conn, "store_content", || {
        let (identity, html, body, images_json, text_len) = sanitized(input)?;
        let existing:Option<ExistingContent>=conn.query_row("SELECT id,revision,content_html,body_text,extraction_source,images_json,fulltext_extracted FROM contents WHERE identity=?1",[&identity],|row|Ok(ExistingContent{id:row.get(0)?,revision:row.get(1)?,content_html:row.get(2)?,body_text:row.get(3)?,extraction_source:row.get(4)?,images_json:row.get(5)?,fulltext_extracted:row.get(6)?})).optional()?;
        if let Some(existing) = existing {
            if existing.content_html == html
                && existing.body_text.as_bytes() == body.as_bytes()
                && existing.extraction_source == input.extraction_source
                && existing.images_json == images_json
            {
                if input.fulltext_extracted && !existing.fulltext_extracted {
                    conn.execute("UPDATE contents SET fulltext_extracted=1,revision=revision+1,updated_at_ms=?1 WHERE id=?2",params![now_ms(),existing.id])?;
                    conn.execute("UPDATE articles SET ai_epoch=ai_epoch+1 WHERE content_id=?1 OR rss_content_id=?1",[existing.id])?;
                    return Ok((existing.id, existing.revision + 1, false));
                }
                return Ok((existing.id, existing.revision, false));
            }
            return Err(ContractError::new(
                ErrorCode::Internal,
                "SHA-256 正文身份复核不一致",
            ));
        }
        let now = now_ms();
        let image_count: i64 = serde_json::from_str::<Vec<String>>(&images_json)?.len() as i64;
        conn.execute("INSERT INTO contents(identity,extraction_source,fulltext_extracted,content_html,body_text,text_len,images_json,image_count,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?9)",params![identity,input.extraction_source,input.fulltext_extracted,html,body,text_len,images_json,image_count,now])?;
        Ok((conn.last_insert_rowid(), 1, true))
    })
}

pub fn attach_rss(conn: &Connection, article_id: i64, input: &ContentInput<'_>) -> Result<i64> {
    if input.extraction_source != "rss" || input.fulltext_extracted {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "RSS 正文来源标记无效",
        ));
    }
    with_write_savepoint(conn, "attach_rss_content", || {
        let (content_id, _, _) = store(conn, input)?;
        let (content_images, image_count): (String, i64) = conn.query_row(
            "SELECT images_json,image_count FROM contents WHERE id=?1",
            [content_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let previous:Option<(Option<i64>,String,i64,String)>=conn.query_row("SELECT content_id,images_json,image_count,display_origin FROM articles WHERE id=?1",[article_id],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))).optional()?;
        let Some((content_before, images_before, count_before, origin)) = previous else {
            return Err(ContractError::new(ErrorCode::NotFound, "文章不存在"));
        };
        let readability = origin == "readability";
        let display_changed = !readability
            && (content_before != Some(content_id)
                || images_before != content_images
                || count_before != image_count);
        let changed=conn.execute("UPDATE articles SET rss_content_id=?1,content_id=CASE WHEN display_origin='readability' THEN content_id ELSE ?1 END,display_origin=CASE WHEN display_origin='readability' THEN display_origin ELSE 'direct' END,images_json=CASE WHEN display_origin='readability' THEN images_json ELSE ?2 END,image_count=CASE WHEN display_origin='readability' THEN image_count ELSE ?3 END,media_revision=media_revision+?4,ai_epoch=ai_epoch+?5 WHERE id=?6",params![content_id,content_images,image_count,display_changed,display_changed,article_id])?;
        crate::storage::required_change(changed, "文章")?;
        Ok(content_id)
    })
}

pub fn replace_readability(
    conn: &Connection,
    article_id: i64,
    input: &ContentInput<'_>,
) -> Result<(i64, i64)> {
    if input.extraction_source != "readability" || !input.fulltext_extracted {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "提取正文必须使用 readability 来源",
        ));
    }
    with_write_savepoint(conn, "replace_readability", || {
        let (content_id, revision, _) = store(conn, input)?;
        let (images_json, image_count): (String, i64) = conn.query_row(
            "SELECT images_json,image_count FROM contents WHERE id=?1",
            [content_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let changed=conn.execute("UPDATE articles SET content_id=?1,display_origin='readability',images_json=?2,image_count=?3,media_revision=media_revision+CASE WHEN content_id IS NOT ?1 OR images_json<>?2 THEN 1 ELSE 0 END,ai_epoch=ai_epoch+CASE WHEN content_id IS NOT ?1 THEN 1 ELSE 0 END WHERE id=?4",params![content_id,images_json,image_count,article_id])?;
        crate::storage::required_change(changed, "文章")?;
        Ok((content_id, revision))
    })
}

pub fn clear_unreferenced(conn: &Connection) -> Result<usize> {
    let _writer = writer_guard(conn)?;
    Ok(conn.execute("DELETE FROM contents WHERE NOT EXISTS(SELECT 1 FROM articles WHERE content_id=contents.id OR rss_content_id=contents.id)",[])?)
}

fn is_busy_error(error: &ContractError) -> bool {
    error.code == ErrorCode::Db
        && (error.message.contains("database is locked")
            || error.message.contains("database table is locked"))
}

pub(crate) fn release_article_body_in(conn: &Connection, article_id: i64) -> Result<bool> {
    let existing_images_json: Option<String> = conn
        .query_row(
            "SELECT images_json FROM articles WHERE id=?1",
            [article_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(existing_images_json) = existing_images_json else {
        return Ok(false);
    };
    let kept: Vec<String> = serde_json::from_str::<Vec<String>>(&existing_images_json)
        .unwrap_or_default()
        .into_iter()
        .filter(|url| {
            let lower = url.to_ascii_lowercase();
            lower.starts_with("http://") || lower.starts_with("https://")
        })
        .collect();
    let kept_images_json = serde_json::to_string(&kept)?;
    let kept_image_count = i64::try_from(kept.len()).unwrap_or(i64::MAX);
    let changed = conn.execute(
        "UPDATE articles SET content_id=NULL,rss_content_id=NULL,summary=NULL,images_json=?2,image_count=?3,image_url=CASE WHEN image_url IS NOT NULL AND lower(image_url) NOT LIKE 'http://%' AND lower(image_url) NOT LIKE 'https://%' THEN NULL ELSE image_url END,enclosure_url=CASE WHEN enclosure_url IS NOT NULL AND lower(enclosure_url) NOT LIKE 'http://%' AND lower(enclosure_url) NOT LIKE 'https://%' THEN NULL ELSE enclosure_url END,enclosure_url_norm=CASE WHEN enclosure_url IS NOT NULL AND lower(enclosure_url) NOT LIKE 'http://%' AND lower(enclosure_url) NOT LIKE 'https://%' THEN NULL ELSE enclosure_url_norm END,enclosure_mime=CASE WHEN enclosure_url IS NOT NULL AND lower(enclosure_url) NOT LIKE 'http://%' AND lower(enclosure_url) NOT LIKE 'https://%' THEN NULL ELSE enclosure_mime END,media_revision=media_revision+1,ai_epoch=ai_epoch+1 WHERE id=?1",
        params![article_id, kept_images_json, kept_image_count],
    )?;
    if changed > 0 {
        conn.execute("DELETE FROM ai_artifacts WHERE article_id=?1", [article_id])?;
        conn.execute("DELETE FROM ai_segments WHERE article_id=?1", [article_id])?;
    }
    Ok(changed > 0)
}

#[derive(Clone, Debug)]
pub struct RetentionCursor {
    expired: (i64, i64),
}

impl Default for RetentionCursor {
    fn default() -> Self {
        Self { expired: (-1, 0) }
    }
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct RetentionReport {
    pub inspected: usize,
    pub released: usize,
}

pub fn record_retention_failure(conn: &Connection, message: &str) -> Result<u32> {
    with_write_savepoint(conn, "retention_health_failure", || {
        let count = retention_health(conn)?
            .consecutive_failures
            .saturating_add(1);
        super::settings::set(conn, "retention_consecutive_failures", &count.to_string())?;
        super::settings::set(conn, "retention_last_failure", message)?;
        if super::settings::get(conn, "retention_failure_since")?.is_none() {
            let now_secs = now_ms() / 1000;
            super::settings::set(conn, "retention_failure_since", &now_secs.to_string())?;
        }
        Ok(count)
    })
}

pub fn retention_failure_since(conn: &Connection) -> Result<Option<i64>> {
    super::settings::get(conn, "retention_failure_since")?
        .map(|raw| {
            raw.trim()
                .parse::<i64>()
                .map_err(|_| ContractError::new(ErrorCode::Db, "正文清理失败时间记录损坏"))
        })
        .transpose()
}

pub fn clear_retention_failure(conn: &Connection) -> Result<()> {
    with_write_savepoint(conn, "retention_health_success", || {
        super::settings::set(conn, "retention_consecutive_failures", "0")?;
        super::settings::remove(conn, "retention_last_failure")?;
        super::settings::remove(conn, "retention_failure_since")?;
        Ok(())
    })
}

pub fn retire_read_bodies_slice_with_cursor(
    conn: &Connection,
    now_ms_value: i64,
    retention_days: u32,
    cursor: &mut RetentionCursor,
) -> Result<RetentionReport> {
    if retention_days == 0 || now_ms_value < 0 {
        return Ok(RetentionReport::default());
    }
    let timeout: u64 = conn.pragma_query_value(None, "busy_timeout", |r| r.get(0))?;
    conn.busy_timeout(std::time::Duration::ZERO)?;
    let result = retire_slice_inner(conn, now_ms_value, retention_days, cursor);
    let restore = conn.busy_timeout(std::time::Duration::from_millis(timeout));
    match (result, restore) {
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error.into()),
        (Ok(report), Ok(())) => Ok(report),
    }
}

fn retire_slice_inner(
    conn: &Connection,
    now_ms_value: i64,
    retention_days: u32,
    cursor: &mut RetentionCursor,
) -> Result<RetentionReport> {
    let mut report = RetentionReport::default();
    let Some(cutoff_ms) = now_ms_value
        .checked_sub(i64::from(retention_days) * 86_400_000)
        .filter(|value| *value >= 0)
    else {
        return Ok(report);
    };
    let tx = match try_write_transaction(conn) {
        Ok(tx) => tx,
        Err(error) if is_busy_error(&error) => return Ok(report),
        Err(error) => return Err(error),
    };
    let started = Instant::now();
    let scan_limit = crate::contract::RETENTION_SLICE_SCAN_LIMIT_COUNT;
    let release_limit = crate::contract::RETENTION_SLICE_RELEASE_LIMIT_COUNT;
    let max_duration_ms = crate::contract::RETENTION_SLICE_BUDGET_MS;
    let batch_limit = scan_limit.max(1) as i64;
    let mut next = cursor.clone();

    // v3 触发器（articles_retention_insert / articles_retention_update）在写入口恒定维护
    // body_retention_since_ms，无需再执行 v2 遗留的 init_rows 全表回填扫描。
    let expired_rows: Vec<(i64, i64)> = {
        let mut stmt = tx.prepare(
            "SELECT id,body_retention_since_ms FROM articles WHERE body_retention_since_ms IS NOT NULL AND (content_id IS NOT NULL OR rss_content_id IS NOT NULL) AND (body_retention_since_ms,id)>(?1,?2) AND body_retention_since_ms<=?3 ORDER BY body_retention_since_ms,id LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(
                params![next.expired.0, next.expired.1, cutoff_ms, batch_limit],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };

    let mut exp_idx = 0usize;
    while exp_idx < expired_rows.len()
        && report.inspected < scan_limit
        && report.released < release_limit
        && (report.inspected == 0 || started.elapsed().as_millis() < u128::from(max_duration_ms))
    {
        let (id, since) = expired_rows[exp_idx];
        exp_idx += 1;
        next.expired = (since, id);
        report.inspected += 1;
        let eligible: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1 AND a.is_read=1 AND a.is_starred=0 AND f.active=1 AND a.body_retention_since_ms IS NOT NULL AND a.body_retention_since_ms<=?2 AND a.body_retention_since_ms<=?3 AND NOT EXISTS(SELECT 1 FROM sync_queue q WHERE q.article_id=a.id AND q.status<>'expired'))",
            params![id, cutoff_ms, now_ms_value],
            |r| r.get(0),
        )?;
        if eligible && release_article_body_in(&tx, id)? {
            report.released += 1;
        }
    }
    if exp_idx == expired_rows.len() && expired_rows.len() < batch_limit as usize {
        next.expired = (-1, 0);
    }
    tx.commit()?;
    *cursor = next;
    Ok(report)
}

pub fn release_retained_bodies_slice(
    conn: &Connection,
    cutoff_ms: i64,
    scan_limit: usize,
    release_limit: usize,
    max_duration_ms: u64,
) -> Result<usize> {
    if scan_limit == 0 || release_limit == 0 {
        return Ok(0);
    }
    let tx = match try_write_transaction(conn) {
        Ok(tx) => tx,
        Err(error) if is_busy_error(&error) => return Ok(0),
        Err(error) => return Err(error),
    };
    let started = Instant::now();
    let candidates: Vec<i64> = {
        let mut statement = tx.prepare(
            "SELECT id FROM articles WHERE is_read=1 AND is_starred=0 AND body_retention_since_ms IS NOT NULL AND body_retention_since_ms<=?1 AND NOT EXISTS(SELECT 1 FROM sync_queue q WHERE q.article_id=articles.id AND q.status<>'expired') ORDER BY body_retention_since_ms ASC,id ASC LIMIT ?2",
        )?;
        let rows = statement
            .query_map(
                params![cutoff_ms, i64::try_from(scan_limit).unwrap_or(i64::MAX)],
                |row| row.get(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let mut released = 0usize;
    for article_id in candidates {
        if released >= release_limit {
            break;
        }
        if released > 0 && started.elapsed().as_millis() >= u128::from(max_duration_ms) {
            break;
        }
        if release_article_body_in(&tx, article_id)? {
            released += 1;
        }
    }
    tx.commit()?;
    Ok(released)
}

pub fn release_retained_bodies(conn: &Connection, cutoff_ms: i64) -> Result<usize> {
    with_write_savepoint(conn, "release_retained_bodies", || {
        let candidates: Vec<i64> = {
            let mut statement = conn.prepare(
                "SELECT id FROM articles WHERE is_read=1 AND is_starred=0 AND body_retention_since_ms IS NOT NULL AND body_retention_since_ms<=?1 AND NOT EXISTS(SELECT 1 FROM sync_queue q WHERE q.article_id=articles.id AND q.status<>'expired') ORDER BY body_retention_since_ms ASC,id ASC",
            )?;
            let rows = statement
                .query_map([cutoff_ms], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let mut released = 0usize;
        for article_id in candidates {
            if release_article_body_in(conn, article_id)? {
                released += 1;
            }
        }
        Ok(released)
    })
}

pub fn retention_health(conn: &Connection) -> Result<crate::contract::RetentionHealthPayload> {
    let failures = super::settings::get(conn, "retention_consecutive_failures")?
        .map(|value| {
            value
                .parse::<u32>()
                .map_err(|_| ContractError::new(ErrorCode::Db, "正文清理健康记录损坏"))
        })
        .transpose()?
        .unwrap_or(0);
    Ok(crate::contract::RetentionHealthPayload {
        healthy: failures < crate::contract::RETENTION_VISIBLE_FAILURE_COUNT,
        consecutive_failures: failures,
        last_failure: super::settings::get(conn, "retention_last_failure")?,
    })
}

pub fn run_retention(conn: &Connection, cutoff_ms: i64) -> Result<usize> {
    match release_retained_bodies(conn, cutoff_ms) {
        Ok(changed) => {
            with_write_savepoint(conn, "retention_health_success", || {
                super::settings::set(conn, "retention_consecutive_failures", "0")?;
                super::settings::remove(conn, "retention_last_failure")?;
                Ok(())
            })?;
            Ok(changed)
        }
        Err(error) => {
            with_write_savepoint(conn, "retention_health_failure", || {
                let count = retention_health(conn)?
                    .consecutive_failures
                    .saturating_add(1);
                super::settings::set(conn, "retention_consecutive_failures", &count.to_string())?;
                super::settings::set(conn, "retention_last_failure", &error.to_string())?;
                Ok(())
            })?;
            Err(error)
        }
    }
}
