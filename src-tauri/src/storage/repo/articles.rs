//! Physical article queries and transactional read/star intent writes.
//! Query scope and ordering follow .agents/decisions.md.

use crate::{
    contract::{DisplayOrigin, PublishedAtSource, SyncQueuePayload},
    storage::{
        now_ms,
        writer::{with_write_savepoint, write_transaction, writer_guard},
        ContractError, ErrorCode, Result,
    },
};
use rusqlite::{params, types::Value as SqlValue, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Article {
    pub id: i64,
    pub feed_id: i64,
    pub source_guid: Option<String>,
    pub remote_id: Option<i64>,
    pub remote_origin_feed_id: Option<i64>,
    pub first_source: String,
    pub url: Option<String>,
    pub url_norm: Option<String>,
    pub title: String,
    pub title_norm: String,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub image_url: Option<String>,
    pub image_source: String,
    pub enclosure_url: Option<String>,
    pub enclosure_url_norm: Option<String>,
    pub enclosure_mime: Option<String>,
    pub duration_sec: Option<i64>,
    pub published_at_ms: i64,
    pub published_at_source: String,
    pub first_seen_at_ms: i64,
    pub fetched_at_ms: i64,
    pub is_read: bool,
    pub is_starred: bool,
    pub read_version: i64,
    pub star_version: i64,
    pub content_id: Option<i64>,
    pub rss_content_id: Option<i64>,
    pub display_origin: String,
    pub images_json: String,
    pub image_count: i64,
    pub media_revision: i64,
    pub ai_epoch: i64,
    pub body_retention_since_ms: Option<i64>,
    pub local_only: bool,
    pub pending_push: bool,
}

#[derive(Debug, Clone)]
pub struct NewArticle<'a> {
    pub feed_id: i64,
    pub source_guid: Option<&'a str>,
    pub remote_id: Option<i64>,
    pub remote_origin_feed_id: Option<i64>,
    pub first_source: &'a str,
    pub url: Option<&'a str>,
    pub title: &'a str,
    pub author: Option<&'a str>,
    pub summary: Option<&'a str>,
    pub image_url: Option<&'a str>,
    pub image_source: &'a str,
    pub enclosure_url: Option<&'a str>,
    pub enclosure_mime: Option<&'a str>,
    pub duration_sec: Option<i64>,
    pub published_at_ms: i64,
    pub published_at_source: PublishedAtSource,
    pub fetched_at_ms: i64,
    pub is_read: bool,
    pub is_starred: bool,
    pub content_id: Option<i64>,
    pub rss_content_id: Option<i64>,
    pub display_origin: DisplayOrigin,
    pub images: &'a [String],
}

#[derive(Debug, Clone)]
pub struct ArticleUpdate<'a> {
    pub title: &'a str,
    pub url: Option<&'a str>,
    pub author: Option<&'a str>,
    pub summary: Option<&'a str>,
    pub image_url: Option<&'a str>,
    pub image_source: &'a str,
    pub enclosure_url: Option<&'a str>,
    pub enclosure_mime: Option<&'a str>,
    pub duration_sec: Option<i64>,
    pub images: &'a [String],
}

struct ArticleMediaState {
    title: String,
    summary: Option<String>,
    image_url: Option<String>,
    image_source: String,
    enclosure_url: Option<String>,
    enclosure_mime: Option<String>,
    duration_sec: Option<i64>,
    images_json: String,
    image_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArticleDetail {
    pub article: Article,
    pub content: Option<super::contents::Content>,
    pub aliases: Vec<(String, String)>,
    pub summary: Option<super::ai_cache::Artifact>,
    pub translation: Option<super::ai_cache::Artifact>,
}

pub(crate) fn title_norm(value: &str) -> String {
    let decoded = html_escape::decode_html_entities(value);
    let mut normalized = String::with_capacity(decoded.len());
    for character in decoded.chars() {
        let character = match character as u32 {
            0xFF01..=0xFF5E => char::from_u32(character as u32 - 0xFEE0).unwrap_or(character),
            0x3000 => ' ',
            _ => character,
        };
        normalized.push(character);
    }
    let collapsed = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.eq_ignore_ascii_case("(untitled)") {
        String::new()
    } else {
        collapsed.to_lowercase()
    }
}

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Article> {
    let url: Option<String> = row.get(6)?;
    let summary = row
        .get::<_, Option<String>>(11)?
        .map(|value| crate::sanitize::sanitize(&value, url.as_deref()));
    Ok(Article {
        id: row.get(0)?,
        feed_id: row.get(1)?,
        source_guid: row.get(2)?,
        remote_id: row.get(3)?,
        remote_origin_feed_id: row.get(4)?,
        first_source: row.get(5)?,
        url,
        url_norm: row.get(7)?,
        title: row.get(8)?,
        title_norm: row.get(9)?,
        author: row.get(10)?,
        summary,
        image_url: row.get(12)?,
        image_source: row.get(13)?,
        enclosure_url: row.get(14)?,
        enclosure_url_norm: row.get(15)?,
        enclosure_mime: row.get(16)?,
        duration_sec: row.get(17)?,
        published_at_ms: row.get(18)?,
        published_at_source: row.get(19)?,
        first_seen_at_ms: row.get(20)?,
        fetched_at_ms: row.get(21)?,
        is_read: row.get(22)?,
        is_starred: row.get(23)?,
        read_version: row.get(24)?,
        star_version: row.get(25)?,
        content_id: row.get(26)?,
        rss_content_id: row.get(27)?,
        display_origin: row.get(28)?,
        images_json: row.get(29)?,
        image_count: row.get(30)?,
        media_revision: row.get(31)?,
        ai_epoch: row.get(32)?,
        body_retention_since_ms: row.get(33)?,
        local_only: row.get(34)?,
        pending_push: row.get(35)?,
    })
}

const ARTICLE_COLUMNS: &str = "a.id,a.feed_id,a.source_guid,a.remote_id,a.remote_origin_feed_id,a.first_source,a.url,a.url_norm,a.title,a.title_norm,a.author,a.summary,a.image_url,a.image_source,a.enclosure_url,a.enclosure_url_norm,a.enclosure_mime,a.duration_sec,a.published_at_ms,a.published_at_source,a.first_seen_at_ms,a.fetched_at_ms,a.is_read,a.is_starred,a.read_version,a.star_version,a.content_id,a.rss_content_id,a.display_origin,a.images_json,a.image_count,a.media_revision,a.ai_epoch,a.body_retention_since_ms,(EXISTS(SELECT 1 FROM settings WHERE key='sync_protocol' AND value IN('greader','fever')) AND f.remote_id IS NOT NULL AND a.remote_id IS NULL),EXISTS(SELECT 1 FROM sync_queue q WHERE q.article_id=a.id AND q.status IN('awaiting_binding','pending','retry_wait'))";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    All,
    Folder(i64),
    Feed(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Unread,
    All,
    Today,
    Starred,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Newest,
    Oldest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageCursor {
    pub published_at_ms: i64,
    pub id: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct Query {
    pub scope: Scope,
    pub filter: Filter,
    pub order: Order,
    pub layout: Option<crate::contract::ContentLayout>,
    pub limit: usize,
    pub offset: usize,
    pub cursor: Option<PageCursor>,
    pub today_range: Option<(i64, i64)>,
}

fn selection(query: Query) -> (&'static str, String, Vec<SqlValue>) {
    let mut clauses = vec!["(f.active=1 OR a.is_starred=1)".to_owned()];
    let mut args = Vec::new();
    match query.scope {
        Scope::All => {}
        Scope::Folder(id) => {
            clauses.push("f.folder_id=?".to_owned());
            args.push(id.into());
        }
        Scope::Feed(id) => {
            clauses.push("a.feed_id=?".to_owned());
            args.push(id.into());
        }
    }
    match query.filter {
        Filter::All => {}
        Filter::Unread => clauses.push("a.is_read=0".to_owned()),
        Filter::Starred => clauses.push("a.is_starred=1".to_owned()),
        Filter::Today => {
            if let Some((since_ms, until_ms)) = query.today_range {
                clauses.push("a.published_at_ms>=? AND a.published_at_ms<?".to_owned());
                args.push(since_ms.into());
                args.push(until_ms.into());
            } else {
                clauses.push("a.published_at_ms>=?".to_owned());
                args.push(
                    now_ms()
                        .saturating_sub(crate::contract::FUTURE_PUBLISH_CLAMP_MS)
                        .into(),
                );
            }
        }
    }
    if let Some(layout) = query.layout {
        clauses.push(
            "(CASE WHEN f.layout='inherit' THEN coalesce(fo.layout,'article') ELSE f.layout END)=?"
                .to_owned(),
        );
        args.push(
            crate::storage::enum_text(layout)
                .expect("layout enum")
                .into(),
        );
    }
    if let Some(cursor) = query.cursor {
        match query.order {
            Order::Newest => {
                clauses.push("(a.published_at_ms,a.id)<(?,?)".to_owned());
            }
            Order::Oldest => {
                clauses.push("(a.published_at_ms,a.id)>(?,?)".to_owned());
            }
        }
        args.push(cursor.published_at_ms.into());
        args.push(cursor.id.into());
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    let order = match query.order {
        Order::Newest => "a.published_at_ms DESC,a.id DESC",
        Order::Oldest => "a.published_at_ms ASC,a.id ASC",
    };
    (order, where_sql, args)
}

pub fn insert(conn: &Connection, input: &NewArticle<'_>) -> Result<i64> {
    with_write_savepoint(conn, "insert_article", || {
        if !matches!(input.first_source, "direct" | "remote")
            || !matches!(input.image_source, "rss" | "page")
            || input.duration_sec.is_some_and(|duration| duration < 0)
        {
            return Err(ContractError::new(
                ErrorCode::Validate,
                "文章来源或媒体字段无效",
            ));
        }
        let binding: Option<(Option<i64>, bool)> = conn
            .query_row(
                "SELECT remote_id,active FROM feeds WHERE id=?1",
                [input.feed_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((feed_remote_id, feed_active)) = binding else {
            return Err(ContractError::new(ErrorCode::NotFound, "订阅源不存在"));
        };
        if (input.remote_origin_feed_id.is_some() && input.remote_id.is_none())
            || (input.remote_id.is_some()
                && (input.remote_origin_feed_id != feed_remote_id || !feed_active))
        {
            return Err(ContractError::new(
                ErrorCode::Validate,
                "远端文章来源与当前订阅绑定不匹配",
            ));
        }
        let first_seen_at_ms = now_ms();
        let (published_at_ms, published_at_source) = match input.published_at_source {
            PublishedAtSource::Feed
                if input.published_at_ms
                    > first_seen_at_ms.saturating_add(crate::contract::FUTURE_PUBLISH_CLAMP_MS) =>
            {
                (input.fetched_at_ms, PublishedAtSource::FeedClamped)
            }
            source => (input.published_at_ms, source),
        };
        let title = input.title.trim().to_owned();
        let normalized_title = title_norm(&title);
        let summary = input
            .summary
            .map(|value| crate::sanitize::sanitize(value, input.url));
        let url_norm = input.url.map(crate::storage::url_norm::normalize_url);
        let enclosure_url_norm = input
            .enclosure_url
            .map(crate::storage::url_norm::normalize_url);
        let images_json = serde_json::to_string(input.images)?;
        let source_guid = input.source_guid.filter(|guid| !guid.is_empty());
        conn.execute(
            "INSERT INTO articles(feed_id,source_guid,remote_id,remote_origin_feed_id,first_source,url,url_norm,title,title_norm,author,summary,image_url,image_source,enclosure_url,enclosure_url_norm,enclosure_mime,duration_sec,published_at_ms,published_at_source,first_seen_at_ms,fetched_at_ms,is_read,is_starred,content_id,rss_content_id,display_origin,images_json,image_count) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28)",
            params![input.feed_id,source_guid,input.remote_id,input.remote_origin_feed_id,input.first_source,input.url,url_norm,title,normalized_title,input.author,summary,input.image_url,input.image_source,input.enclosure_url,enclosure_url_norm,input.enclosure_mime,input.duration_sec,published_at_ms,crate::storage::enum_text(published_at_source)?,first_seen_at_ms,input.fetched_at_ms,input.is_read,input.is_starred,input.content_id,input.rss_content_id,crate::storage::enum_text(input.display_origin)?,images_json,input.images.len() as i64],
        )?;
        Ok(conn.last_insert_rowid())
    })
}

pub fn update(conn: &Connection, id: i64, input: &ArticleUpdate<'_>) -> Result<()> {
    if !matches!(input.image_source, "rss" | "page")
        || input.duration_sec.is_some_and(|duration| duration < 0)
    {
        return Err(ContractError::new(ErrorCode::Validate, "文章媒体字段无效"));
    }
    let tx = write_transaction(conn)?;
    let title = input.title.trim().to_owned();
    let normalized_title = title_norm(&title);
    let summary = input
        .summary
        .map(|summary| crate::sanitize::sanitize(summary, input.url));
    let url_norm = input.url.map(crate::storage::url_norm::normalize_url);
    let enclosure_norm = input
        .enclosure_url
        .map(crate::storage::url_norm::normalize_url);
    let images_json = serde_json::to_string(input.images)?;
    let previous: Option<ArticleMediaState> = tx
        .query_row(
            "SELECT title,summary,image_url,image_source,enclosure_url,enclosure_mime,duration_sec,images_json,image_count FROM articles WHERE id=?1",
            [id],
            |row| Ok(ArticleMediaState {
                title:row.get(0)?,summary:row.get(1)?,image_url:row.get(2)?,image_source:row.get(3)?,
                enclosure_url:row.get(4)?,enclosure_mime:row.get(5)?,duration_sec:row.get(6)?,
                images_json:row.get(7)?,image_count:row.get(8)?,
            }),
        )
        .optional()?;
    let Some(previous) = previous else {
        return Err(ContractError::new(ErrorCode::NotFound, "文章不存在"));
    };
    let text_changed = previous.title != title || previous.summary != summary;
    let media_changed = previous.image_url != input.image_url.map(str::to_owned)
        || previous.image_source != input.image_source
        || previous.enclosure_url != input.enclosure_url.map(str::to_owned)
        || previous.enclosure_mime != input.enclosure_mime.map(str::to_owned)
        || previous.duration_sec != input.duration_sec
        || previous.images_json != images_json
        || previous.image_count != input.images.len() as i64;
    tx.execute(
        "UPDATE articles SET url=?1,url_norm=?2,author=?3,image_url=?4,image_source=?5,enclosure_url=?6,enclosure_url_norm=?7,enclosure_mime=?8,duration_sec=?9,images_json=?10,image_count=?11,media_revision=media_revision+?12 WHERE id=?13",
        params![input.url,url_norm,input.author,input.image_url,input.image_source,input.enclosure_url,enclosure_norm,input.enclosure_mime,input.duration_sec,images_json,input.images.len() as i64,media_changed,id],
    )?;
    if text_changed {
        tx.execute(
            "UPDATE articles SET title=?1,title_norm=?2,summary=?3,ai_epoch=ai_epoch+1 WHERE id=?4",
            params![title, normalized_title, summary, id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Article>> {
    Ok(conn
        .query_row(
            &format!("SELECT {ARTICLE_COLUMNS} FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1"),
            [id],
            from_row,
        )
        .optional()?)
}

pub fn get_batch(conn: &Connection, ids: &[i64]) -> Result<Vec<Article>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = std::iter::repeat("?")
        .take(ids.len())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!("SELECT {ARTICLE_COLUMNS} FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id IN ({placeholders})");
    let mut statement = conn.prepare(&sql)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(ids), from_row)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

pub fn get_detail(conn: &Connection, id: i64) -> Result<Option<ArticleDetail>> {
    let Some(article) = get(conn, id)? else {
        return Ok(None);
    };
    Ok(Some(ArticleDetail {
        content: article
            .content_id
            .map(|content_id| {
                super::contents::get_with_base(conn, content_id, article.url.as_deref())
            })
            .transpose()?
            .flatten(),
        aliases: aliases(conn, id)?,
        summary: super::ai_cache::get(conn, id, "summary")?,
        translation: super::ai_cache::get(conn, id, "translation")?,
        article,
    }))
}

pub fn query(conn: &Connection, query: Query) -> Result<Vec<Article>> {
    validate_query(query)?;
    let (order, where_sql, mut args) = selection(query);
    let sql = if query.cursor.is_some() {
        args.push(i64::try_from(query.limit).unwrap_or(i64::MAX).into());
        format!("SELECT {ARTICLE_COLUMNS} FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql} ORDER BY {order} LIMIT ?")
    } else {
        args.extend([
            i64::try_from(query.limit).unwrap_or(i64::MAX).into(),
            i64::try_from(query.offset).unwrap_or(i64::MAX).into(),
        ]);
        format!("SELECT {ARTICLE_COLUMNS} FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql} ORDER BY {order} LIMIT ? OFFSET ?")
    };
    Ok(conn
        .prepare(&sql)?
        .query_map(rusqlite::params_from_iter(args), from_row)?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn query_member_ids(conn: &Connection, query: Query) -> Result<Vec<i64>> {
    validate_query(query)?;
    let (order, where_sql, mut args) = selection(query);
    let sql = if query.cursor.is_some() {
        args.push(i64::try_from(query.limit).unwrap_or(i64::MAX).into());
        format!("SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql} ORDER BY {order} LIMIT ?")
    } else {
        args.extend([
            i64::try_from(query.limit).unwrap_or(i64::MAX).into(),
            i64::try_from(query.offset).unwrap_or(i64::MAX).into(),
        ]);
        format!("SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql} ORDER BY {order} LIMIT ? OFFSET ?")
    };
    Ok(conn
        .prepare(&sql)?
        .query_map(rusqlite::params_from_iter(args), |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn search(conn: &Connection, scope: Scope, term: &str, limit: usize) -> Result<Vec<Article>> {
    let trimmed = term.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let scope_clause = match scope {
        Scope::All => String::new(),
        Scope::Folder(_) => " AND f.folder_id=?".to_owned(),
        Scope::Feed(_) => " AND a.feed_id=?".to_owned(),
    };
    let text_filter = "lower(a.title || ' ' || coalesce(a.summary,'') || ' ' || coalesce((SELECT body_text FROM contents WHERE id=a.content_id),''))";
    let use_fts = trimmed.chars().count() >= 3;
    let predicate = if use_fts {
        format!("a.id IN (SELECT rowid FROM articles_fts WHERE articles_fts MATCH ?) AND instr({text_filter},?)>0")
    } else {
        format!("instr({text_filter},?)>0")
    };
    let sql = format!("SELECT {ARTICLE_COLUMNS} FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id WHERE (f.active=1 OR a.is_starred=1) AND {predicate}{scope_clause} ORDER BY a.published_at_ms DESC,a.id DESC LIMIT ?");
    let mut args = Vec::<SqlValue>::new();
    if use_fts {
        let characters = trimmed.to_ascii_lowercase().chars().collect::<Vec<_>>();
        let terms = characters
            .windows(3)
            .take(64)
            .map(|characters| {
                let trigram = characters.iter().collect::<String>().replace('"', "\"\"");
                format!("\"{trigram}\"")
            })
            .collect::<Vec<_>>();
        args.push(terms.join(" AND ").into());
    }
    args.push(trimmed.to_ascii_lowercase().into());
    match scope {
        Scope::Folder(id) | Scope::Feed(id) => args.push(id.into()),
        Scope::All => {}
    }
    args.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
    match run_search(conn, &sql, args.clone()) {
        Ok(rows) => Ok(rows),
        Err(_) if use_fts => {
            let predicate = format!("instr({text_filter},?)>0");
            let fallback=format!("SELECT {ARTICLE_COLUMNS} FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id WHERE (f.active=1 OR a.is_starred=1) AND {predicate}{scope_clause} ORDER BY a.published_at_ms DESC,a.id DESC LIMIT ?");
            let mut fallback_args = Vec::<SqlValue>::new();
            fallback_args.push(trimmed.to_ascii_lowercase().into());
            match scope {
                Scope::Folder(id) | Scope::Feed(id) => fallback_args.push(id.into()),
                Scope::All => {}
            }
            fallback_args.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
            Ok(run_search(conn, &fallback, fallback_args)?)
        }
        Err(error) => Err(error.into()),
    }
}

fn run_search(conn: &Connection, sql: &str, args: Vec<SqlValue>) -> rusqlite::Result<Vec<Article>> {
    let mut statement = conn.prepare(sql)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(args), from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn set_read(
    conn: &Connection,
    id: i64,
    read: bool,
    generation: i64,
    in_sync_scope: bool,
) -> Result<()> {
    set_state(conn, id, "read", read, generation, in_sync_scope)
}

pub fn set_starred(
    conn: &Connection,
    id: i64,
    starred: bool,
    generation: i64,
    in_sync_scope: bool,
) -> Result<()> {
    set_state(conn, id, "star", starred, generation, in_sync_scope)
}

fn set_state(
    conn: &Connection,
    id: i64,
    field: &str,
    value: bool,
    generation: i64,
    in_sync_scope: bool,
) -> Result<()> {
    let tx = write_transaction(conn)?;
    let (column, version) = if field == "read" {
        ("is_read", "read_version")
    } else {
        ("is_starred", "star_version")
    };
    let changed = tx.execute(
        &format!("UPDATE articles SET {column}=?1,{version}={version}+1 WHERE id=?2"),
        params![value, id],
    )?;
    if changed == 0 {
        return Err(ContractError::new(ErrorCode::NotFound, "文章不存在"));
    }
    super::sync_state::enqueue_in(&tx, id, field, value, generation, in_sync_scope)?;
    tx.commit()?;
    Ok(())
}

pub fn mark_read_bulk(
    conn: &Connection,
    ids: &[i64],
    read: bool,
    generation: i64,
    in_sync_scope: bool,
) -> Result<usize> {
    let tx = write_transaction(conn)?;
    let mut changed = 0;
    for id in ids {
        let state = tx
            .query_row(
                "SELECT is_read,remote_id FROM articles WHERE id=?1",
                [id],
                |row| row.get::<_, bool>(0),
            )
            .optional()?;
        let Some(previous) = state else {
            continue;
        };
        if previous == read {
            continue;
        }
        changed += tx.execute(
            "UPDATE articles SET is_read=?1,read_version=read_version+1 WHERE id=?2",
            params![read, id],
        )?;
        super::sync_state::enqueue_in(&tx, *id, "read", read, generation, in_sync_scope)?;
    }
    tx.commit()?;
    Ok(changed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheCleanupMode {
    OlderThanDays(u32),
    AiOnly,
    AiOlderThanDays(u32),
}

pub fn mark_all_read(
    conn: &Connection,
    scope: Scope,
    layout: Option<crate::contract::ContentLayout>,
    today_range: Option<(i64, i64)>,
    generation: i64,
    in_sync_scope: bool,
) -> Result<usize> {
    let tx = write_transaction(conn)?;
    let mut clauses = vec![
        "a.is_read=0".to_owned(),
        "(f.active=1 OR a.is_starred=1)".to_owned(),
    ];
    let mut args = Vec::<SqlValue>::new();
    match scope {
        Scope::All => {}
        Scope::Folder(id) => {
            clauses.push("f.folder_id=?".to_owned());
            args.push(id.into());
        }
        Scope::Feed(id) => {
            clauses.push("a.feed_id=?".to_owned());
            args.push(id.into());
        }
    }
    if let Some(layout) = layout {
        clauses.push(
            "(CASE WHEN f.layout='inherit' THEN coalesce(fo.layout,'article') ELSE f.layout END)=?"
                .to_owned(),
        );
        args.push(crate::storage::enum_text(layout)?.into());
    }
    if let Some((since_ms, until_ms)) = today_range {
        clauses.push("a.published_at_ms>=? AND a.published_at_ms<?".to_owned());
        args.push(since_ms.into());
        args.push(until_ms.into());
    }
    let sql = format!(
        "SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id WHERE {}",
        clauses.join(" AND ")
    );
    let ids: Vec<i64> = {
        let mut statement = tx.prepare(&sql)?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(args), |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let mut changed = 0usize;
    for id in ids {
        changed += tx.execute(
            "UPDATE articles SET is_read=1,read_version=read_version+1 WHERE id=?1 AND is_read=0",
            [id],
        )?;
        super::sync_state::enqueue_in(&tx, id, "read", true, generation, in_sync_scope)?;
    }
    tx.commit()?;
    Ok(changed)
}

pub fn cache_cleanup(conn: &Connection, mode: CacheCleanupMode, current_ms: i64) -> Result<usize> {
    let tx = write_transaction(conn)?;
    let affected = match mode {
        CacheCleanupMode::OlderThanDays(days) => {
            if !(1..=3650).contains(&days) {
                return Err(ContractError::new(
                    ErrorCode::Validate,
                    "清理天数必须在 1 到 3650 之间",
                ));
            }
            let cutoff_ms = current_ms.saturating_sub(i64::from(days) * 86_400_000);
            let ids: Vec<i64> = {
                let mut statement = tx.prepare(
                    "SELECT id FROM articles WHERE is_read=1 AND is_starred=0 AND published_at_ms<?1 AND EXISTS(SELECT 1 FROM feeds f WHERE f.id=articles.feed_id AND f.active=1) AND NOT EXISTS(SELECT 1 FROM sync_queue q WHERE q.article_id=articles.id AND q.status<>'expired') AND (content_id IS NOT NULL OR rss_content_id IS NOT NULL OR summary IS NOT NULL OR EXISTS(SELECT 1 FROM ai_artifacts ai WHERE ai.article_id=articles.id) OR EXISTS(SELECT 1 FROM ai_segments seg WHERE seg.article_id=articles.id))",
                )?;
                let rows = statement
                    .query_map([cutoff_ms], |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            let mut released = 0usize;
            for id in ids {
                if super::contents::release_article_body_in(&tx, id)? {
                    released += 1;
                }
            }
            released
        }
        CacheCleanupMode::AiOnly => {
            let ids: Vec<i64> = {
                let mut statement = tx.prepare(
                    "SELECT DISTINCT article_id FROM ai_artifacts UNION SELECT DISTINCT article_id FROM ai_segments",
                )?;
                let rows = statement
                    .query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            tx.execute("DELETE FROM ai_artifacts", [])?;
            tx.execute("DELETE FROM ai_segments", [])?;
            for id in &ids {
                tx.execute("UPDATE articles SET ai_epoch=ai_epoch+1 WHERE id=?1", [id])?;
            }
            ids.len()
        }
        CacheCleanupMode::AiOlderThanDays(days) => {
            if !(1..=3650).contains(&days) {
                return Err(ContractError::new(
                    ErrorCode::Validate,
                    "清理天数必须在 1 到 3650 之间",
                ));
            }
            let cutoff_ms = current_ms.saturating_sub(i64::from(days) * 86_400_000);
            let ids: Vec<i64> = {
                let mut statement = tx.prepare(
                    "SELECT id FROM articles WHERE published_at_ms<?1 AND (EXISTS(SELECT 1 FROM ai_artifacts ai WHERE ai.article_id=articles.id) OR EXISTS(SELECT 1 FROM ai_segments seg WHERE seg.article_id=articles.id))",
                )?;
                let rows = statement
                    .query_map([cutoff_ms], |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            for id in &ids {
                tx.execute("DELETE FROM ai_artifacts WHERE article_id=?1", [id])?;
                tx.execute("DELETE FROM ai_segments WHERE article_id=?1", [id])?;
                tx.execute("UPDATE articles SET ai_epoch=ai_epoch+1 WHERE id=?1", [id])?;
            }
            ids.len()
        }
    };
    tx.commit()?;
    Ok(affected)
}

pub fn report_broken_cover(conn: &Connection, article_id: i64, broken_url: &str) -> Result<bool> {
    let trimmed = broken_url.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE articles SET image_url=NULL,media_revision=media_revision+1 WHERE id=?1 AND image_url=?2",
        params![article_id, trimmed],
    )?;
    Ok(changed > 0)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CountsSnapshot {
    pub sources: Vec<(i64, u64, u64, u64)>,
    pub scope_total: u64,
    pub scope_unread: u64,
    pub scope_starred: u64,
    pub scope_today: u64,
}

pub fn counts_snapshot(conn: &Connection, scope: Scope) -> Result<CountsSnapshot> {
    counts_snapshot_for(conn, scope, None, None)
}

pub fn counts_snapshot_for(
    conn: &Connection,
    scope: Scope,
    layout: Option<crate::contract::ContentLayout>,
    today_range: Option<(i64, i64)>,
) -> Result<CountsSnapshot> {
    let transaction = conn.unchecked_transaction()?;
    let mut sources = Vec::new();
    {
        let mut source_args = Vec::<SqlValue>::new();
        let layout_filter = if let Some(layout) = layout {
            source_args.push(crate::storage::enum_text(layout)?.into());
            " AND (CASE WHEN f.layout='inherit' THEN coalesce(fo.layout,'article') ELSE f.layout END)=?"
        } else {
            ""
        };
        let source_sql = format!(
            "SELECT f.id,count(a.id),sum(CASE WHEN a.is_read=0 THEN 1 ELSE 0 END),sum(CASE WHEN a.is_starred=1 THEN 1 ELSE 0 END) FROM feeds f LEFT JOIN folders fo ON fo.id=f.folder_id LEFT JOIN articles a ON a.feed_id=f.id AND (f.active=1 OR a.is_starred=1) WHERE (f.active=1 OR EXISTS(SELECT 1 FROM articles x WHERE x.feed_id=f.id AND x.is_starred=1)){layout_filter} GROUP BY f.id ORDER BY f.id"
        );
        let mut statement = transaction.prepare(&source_sql)?;
        for row in statement.query_map(rusqlite::params_from_iter(source_args), |row| {
            Ok((
                row.get(0)?,
                row.get::<_, u64>(1)?,
                row.get::<_, Option<u64>>(2)?.unwrap_or(0),
                row.get::<_, Option<u64>>(3)?.unwrap_or(0),
            ))
        })? {
            sources.push(row?);
        }
    }
    let mut scope_clauses = vec!["(f.active=1 OR a.is_starred=1)"];
    let mut scope_args = Vec::<SqlValue>::new();
    let (today_expr, today_args): (&str, Vec<SqlValue>) =
        if let Some((since_ms, until_ms)) = today_range {
            (
                "sum(CASE WHEN a.published_at_ms>=? AND a.published_at_ms<? THEN 1 ELSE 0 END)",
                vec![since_ms.into(), until_ms.into()],
            )
        } else {
            (
                "sum(CASE WHEN a.published_at_ms>=? THEN 1 ELSE 0 END)",
                vec![now_ms()
                    .saturating_sub(crate::contract::FUTURE_PUBLISH_CLAMP_MS)
                    .into()],
            )
        };
    scope_args.extend(today_args);
    match scope {
        Scope::All => {}
        Scope::Folder(id) => {
            scope_clauses.push("f.folder_id=?");
            scope_args.push(id.into());
        }
        Scope::Feed(id) => {
            scope_clauses.push("a.feed_id=?");
            scope_args.push(id.into());
        }
    }
    if let Some(layout) = layout {
        scope_clauses.push(
            "(CASE WHEN f.layout='inherit' THEN coalesce(fo.layout,'article') ELSE f.layout END)=?",
        );
        scope_args.push(crate::storage::enum_text(layout)?.into());
    }
    let where_sql = if scope_clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", scope_clauses.join(" AND "))
    };
    let sql = format!(
        "SELECT count(*),sum(CASE WHEN a.is_read=0 THEN 1 ELSE 0 END),sum(CASE WHEN a.is_starred=1 THEN 1 ELSE 0 END),{today_expr} FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql}"
    );
    let (total, unread, starred, today): (u64, Option<u64>, Option<u64>, Option<u64>) = transaction
        .query_row(&sql, rusqlite::params_from_iter(scope_args), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
    transaction.commit()?;
    Ok(CountsSnapshot {
        sources,
        scope_total: total,
        scope_unread: unread.unwrap_or(0),
        scope_starred: starred.unwrap_or(0),
        scope_today: today.unwrap_or(0),
    })
}

pub fn pending_payload(conn: &Connection, generation: u64) -> Result<SyncQueuePayload> {
    super::sync_state::stats(conn, generation)
}

pub fn aliases(conn: &Connection, article_id: i64) -> Result<Vec<(String, String)>> {
    Ok(conn
        .prepare("SELECT kind,value FROM article_aliases WHERE article_id=?1 ORDER BY kind,value")?
        .query_map([article_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn update_display_origin(conn: &Connection, id: i64, origin: DisplayOrigin) -> Result<()> {
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE articles SET display_origin=?1 WHERE id=?2",
        params![crate::storage::enum_text(origin)?, id],
    )?;
    crate::storage::required_change(changed, "文章")
}

pub fn validate_query(query: Query) -> Result<()> {
    if query.limit == 0 {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "文章查询 limit 必须大于零",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadWriteReceipt {
    pub id: i64,
    pub feed_id: i64,
}

pub fn set_read_with_receipts(
    conn: &Connection,
    id: i64,
    read: bool,
    generation: i64,
    in_sync_scope: bool,
) -> Result<Vec<ReadWriteReceipt>> {
    let tx = write_transaction(conn)?;
    let info: Option<(i64, bool)> = tx
        .query_row(
            "SELECT feed_id,is_read FROM articles WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((feed_id, current)) = info else {
        return Err(ContractError::new(ErrorCode::NotFound, "文章不存在"));
    };
    let mut receipts = Vec::new();
    if current != read {
        tx.execute(
            "UPDATE articles SET is_read=?1,read_version=read_version+1 WHERE id=?2",
            params![read, id],
        )?;
        super::sync_state::enqueue_in(&tx, id, "read", read, generation, in_sync_scope)?;
        receipts.push(ReadWriteReceipt { id, feed_id });
    }
    tx.commit()?;
    Ok(receipts)
}

pub fn mark_read_bulk_with_receipts(
    conn: &Connection,
    ids: &[i64],
    read: bool,
    generation: i64,
    in_sync_scope: bool,
) -> Result<Vec<ReadWriteReceipt>> {
    let tx = write_transaction(conn)?;
    let mut receipts = Vec::new();
    for id in ids {
        let info: Option<(i64, bool)> = tx
            .query_row(
                "SELECT feed_id,is_read FROM articles WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((feed_id, previous)) = info else {
            continue;
        };
        if previous == read {
            continue;
        }
        tx.execute(
            "UPDATE articles SET is_read=?1,read_version=read_version+1 WHERE id=?2",
            params![read, id],
        )?;
        super::sync_state::enqueue_in(&tx, *id, "read", read, generation, in_sync_scope)?;
        receipts.push(ReadWriteReceipt { id: *id, feed_id });
    }
    tx.commit()?;
    Ok(receipts)
}

pub fn mark_all_read_with_receipts(
    conn: &Connection,
    scope: Scope,
    layout: Option<crate::contract::ContentLayout>,
    today_range: Option<(i64, i64)>,
    only_starred: bool,
    generation: i64,
    in_sync_scope: bool,
) -> Result<Vec<ReadWriteReceipt>> {
    let tx = write_transaction(conn)?;
    let mut clauses = vec![
        "a.is_read=0".to_owned(),
        "(f.active=1 OR a.is_starred=1)".to_owned(),
    ];
    let mut args = Vec::<SqlValue>::new();
    match scope {
        Scope::All => {}
        Scope::Folder(id) => {
            clauses.push("f.folder_id=?".to_owned());
            args.push(id.into());
        }
        Scope::Feed(id) => {
            clauses.push("a.feed_id=?".to_owned());
            args.push(id.into());
        }
    }
    if only_starred {
        clauses.push("a.is_starred=1".to_owned());
    }
    if let Some(layout) = layout {
        clauses.push(
            "(CASE WHEN f.layout='inherit' THEN coalesce(fo.layout,'article') ELSE f.layout END)=?"
                .to_owned(),
        );
        args.push(crate::storage::enum_text(layout)?.into());
    }
    if let Some((since_ms, until_ms)) = today_range {
        clauses.push("a.published_at_ms>=? AND a.published_at_ms<?".to_owned());
        args.push(since_ms.into());
        args.push(until_ms.into());
    }
    let sql = format!(
        "SELECT a.id,a.feed_id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id WHERE {}",
        clauses.join(" AND ")
    );
    let pairs: Vec<(i64, i64)> = {
        let mut stmt = tx.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let mut receipts = Vec::with_capacity(pairs.len());
    for (id, feed_id) in pairs {
        let changed = tx.execute(
            "UPDATE articles SET is_read=1,read_version=read_version+1 WHERE id=?1 AND is_read=0",
            [id],
        )?;
        if changed > 0 {
            super::sync_state::enqueue_in(&tx, id, "read", true, generation, in_sync_scope)?;
            receipts.push(ReadWriteReceipt { id, feed_id });
        }
    }
    tx.commit()?;
    Ok(receipts)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentCommitToken {
    pub content_id: Option<i64>,
    pub content_revision: Option<i64>,
    pub url: Option<String>,
}

pub fn content_commit_token(
    conn: &Connection,
    article_id: i64,
) -> Result<Option<ContentCommitToken>> {
    Ok(conn
        .query_row(
            "SELECT a.content_id,c.revision,a.url FROM articles a LEFT JOIN contents c ON c.id=a.content_id WHERE a.id=?1",
            [article_id],
            |row| {
                Ok(ContentCommitToken {
                    content_id: row.get(0)?,
                    content_revision: row.get(1)?,
                    url: row.get(2)?,
                })
            },
        )
        .optional()?)
}

pub fn replace_readability_checked(
    conn: &Connection,
    article_id: i64,
    expected: &ContentCommitToken,
    input: &super::contents::ContentInput<'_>,
) -> Result<Option<(i64, i64)>> {
    with_write_savepoint(conn, "replace_readability_checked", || {
        let Some(current) = content_commit_token(conn, article_id)? else {
            return Ok(None);
        };
        if current != *expected {
            return Ok(None);
        }
        Ok(Some(super::contents::replace_readability(
            conn, article_id, input,
        )?))
    })
}

pub fn update_image_if_empty(
    conn: &Connection,
    article_id: i64,
    image_url: &str,
    image_source: &str,
) -> Result<bool> {
    if !matches!(image_source, "rss" | "page") || image_url.trim().is_empty() {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "封面地址或来源无效",
        ));
    }
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE articles SET image_url=?1,image_source=?2,media_revision=media_revision+1 WHERE id=?3 AND (image_url IS NULL OR trim(image_url)='')",
        params![image_url.trim(), image_source, article_id],
    )?;
    Ok(changed > 0)
}

pub fn list_without_cover(
    conn: &Connection,
    limit: usize,
    after_id: i64,
) -> Result<Vec<(i64, String)>> {
    let mut stmt = conn.prepare(
        "SELECT a.id,a.url FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE f.active=1 AND a.id>?1 AND (a.image_url IS NULL OR trim(a.image_url)='') AND a.url IS NOT NULL AND trim(a.url)<>'' ORDER BY a.id ASC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(
            params![after_id, i64::try_from(limit).unwrap_or(i64::MAX)],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn by_remote_id(conn: &Connection, remote_id: i64) -> Result<Option<Article>> {
    Ok(conn
        .query_row(
            &format!("SELECT {ARTICLE_COLUMNS} FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.remote_id=?1"),
            [remote_id],
            from_row,
        )
        .optional()?)
}

pub fn remote_ids_with_body(conn: &Connection, feed_id: i64) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT a.remote_id FROM articles a JOIN contents c ON c.id=a.content_id WHERE a.feed_id=?1 AND a.remote_id IS NOT NULL AND (coalesce(c.content_html,'')<>'' OR c.body_text<>'') ORDER BY a.remote_id",
    )?;
    let rows = stmt
        .query_map([feed_id], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[derive(Debug, Clone, Copy)]
pub struct FlexibleQuery {
    pub scope: Scope,
    pub only_unread: bool,
    pub only_today: bool,
    pub today_range: Option<(i64, i64)>,
    pub only_starred: bool,
    pub with_content: bool,
    pub layout: Option<crate::contract::ContentLayout>,
    pub order: Order,
    pub limit: usize,
    pub offset: usize,
    pub cursor: Option<PageCursor>,
}

fn flexible_selection(query: FlexibleQuery) -> (&'static str, String, Vec<SqlValue>) {
    let mut clauses = vec!["(f.active=1 OR a.is_starred=1)".to_owned()];
    let mut args = Vec::new();
    match query.scope {
        Scope::All => {}
        Scope::Folder(id) => {
            clauses.push("f.folder_id=?".to_owned());
            args.push(id.into());
        }
        Scope::Feed(id) => {
            clauses.push("a.feed_id=?".to_owned());
            args.push(id.into());
        }
    }
    if query.only_unread {
        clauses.push("a.is_read=0".to_owned());
    }
    if query.only_starred {
        clauses.push("a.is_starred=1".to_owned());
    }
    if query.only_today {
        if let Some((since_ms, until_ms)) = query.today_range {
            clauses.push("a.published_at_ms>=? AND a.published_at_ms<?".to_owned());
            args.push(since_ms.into());
            args.push(until_ms.into());
        } else {
            clauses.push("a.published_at_ms>=?".to_owned());
            args.push(
                now_ms()
                    .saturating_sub(crate::contract::FUTURE_PUBLISH_CLAMP_MS)
                    .into(),
            );
        }
    }
    let _ = query.with_content;
    if let Some(layout) = query.layout {
        clauses.push(
            "(CASE WHEN f.layout='inherit' THEN coalesce(fo.layout,'article') ELSE f.layout END)=?"
                .to_owned(),
        );
        args.push(
            crate::storage::enum_text(layout)
                .expect("layout enum")
                .into(),
        );
    }
    if let Some(cursor) = query.cursor {
        match query.order {
            Order::Newest => {
                clauses.push("(a.published_at_ms,a.id)<(?,?)".to_owned());
            }
            Order::Oldest => {
                clauses.push("(a.published_at_ms,a.id)>(?,?)".to_owned());
            }
        }
        args.push(cursor.published_at_ms.into());
        args.push(cursor.id.into());
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    let order = match query.order {
        Order::Newest => "a.published_at_ms DESC,a.id DESC",
        Order::Oldest => "a.published_at_ms ASC,a.id ASC",
    };
    (order, where_sql, args)
}

pub fn query_flexible(conn: &Connection, query: FlexibleQuery) -> Result<Vec<Article>> {
    if query.limit == 0 {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "文章查询 limit 必须大于零",
        ));
    }
    let (order, where_sql, mut args) = flexible_selection(query);
    let sql = if query.cursor.is_some() {
        args.push(i64::try_from(query.limit).unwrap_or(i64::MAX).into());
        format!("SELECT {ARTICLE_COLUMNS} FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql} ORDER BY {order} LIMIT ?")
    } else {
        args.extend([
            i64::try_from(query.limit).unwrap_or(i64::MAX).into(),
            i64::try_from(query.offset).unwrap_or(i64::MAX).into(),
        ]);
        format!("SELECT {ARTICLE_COLUMNS} FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql} ORDER BY {order} LIMIT ? OFFSET ?")
    };
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args), from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn query_member_ids_flexible(conn: &Connection, query: FlexibleQuery) -> Result<Vec<i64>> {
    if query.limit == 0 {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "文章查询 limit 必须大于零",
        ));
    }
    let (order, where_sql, mut args) = flexible_selection(query);
    let sql = if query.cursor.is_some() {
        args.push(i64::try_from(query.limit).unwrap_or(i64::MAX).into());
        format!("SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql} ORDER BY {order} LIMIT ?")
    } else {
        args.extend([
            i64::try_from(query.limit).unwrap_or(i64::MAX).into(),
            i64::try_from(query.offset).unwrap_or(i64::MAX).into(),
        ]);
        format!("SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql} ORDER BY {order} LIMIT ? OFFSET ?")
    };
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args), |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn article_index_flexible(
    conn: &Connection,
    mut query: FlexibleQuery,
    article_id: i64,
) -> Result<Option<usize>> {
    query.cursor = None;
    let (order, where_sql, args) = flexible_selection(query);
    let sql = format!("SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id{where_sql} ORDER BY {order}");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(args), |row| row.get::<_, i64>(0))?;
    for (index, row) in rows.enumerate() {
        if row? == article_id {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeCountBucket {
    pub total: u64,
    pub unread: u64,
    pub starred: u64,
    pub today: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedCountsDetail {
    pub feed_id: i64,
    pub total: u64,
    pub unread: u64,
    pub starred: u64,
    pub today: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailedCountsSnapshot {
    pub feeds: Vec<FeedCountsDetail>,
    pub all: ScopeCountBucket,
    pub folders: Vec<(i64, ScopeCountBucket)>,
}

pub fn counts_snapshot_detailed(
    conn: &Connection,
    today_range: Option<(i64, i64)>,
) -> Result<DetailedCountsSnapshot> {
    let transaction = conn.unchecked_transaction()?;
    let (today_expr, today_args): (&str, Vec<SqlValue>) =
        if let Some((since_ms, until_ms)) = today_range {
            (
                "sum(CASE WHEN a.published_at_ms>=? AND a.published_at_ms<? THEN 1 ELSE 0 END)",
                vec![since_ms.into(), until_ms.into()],
            )
        } else {
            (
                "sum(CASE WHEN a.published_at_ms>=? THEN 1 ELSE 0 END)",
                vec![now_ms()
                    .saturating_sub(crate::contract::FUTURE_PUBLISH_CLAMP_MS)
                    .into()],
            )
        };

    let feed_sql = format!(
        "SELECT f.id,count(a.id),coalesce(sum(CASE WHEN a.is_read=0 THEN 1 ELSE 0 END),0),coalesce(sum(CASE WHEN a.is_starred=1 THEN 1 ELSE 0 END),0),coalesce({today_expr},0) FROM feeds f LEFT JOIN articles a ON a.feed_id=f.id AND (f.active=1 OR a.is_starred=1) WHERE f.active=1 OR EXISTS(SELECT 1 FROM articles x WHERE x.feed_id=f.id AND x.is_starred=1) GROUP BY f.id ORDER BY f.id"
    );
    let feeds: Vec<FeedCountsDetail> = {
        let mut stmt = transaction.prepare(&feed_sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(today_args.clone()), |row| {
                Ok(FeedCountsDetail {
                    feed_id: row.get(0)?,
                    total: row.get(1)?,
                    unread: row.get(2)?,
                    starred: row.get(3)?,
                    today: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };

    let all_sql = format!(
        "SELECT count(a.id),coalesce(sum(CASE WHEN a.is_read=0 THEN 1 ELSE 0 END),0),coalesce(sum(CASE WHEN a.is_starred=1 THEN 1 ELSE 0 END),0),coalesce({today_expr},0) FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE (f.active=1 OR a.is_starred=1)"
    );
    let all = transaction.query_row(
        &all_sql,
        rusqlite::params_from_iter(today_args.clone()),
        |row| {
            Ok(ScopeCountBucket {
                total: row.get(0)?,
                unread: row.get(1)?,
                starred: row.get(2)?,
                today: row.get(3)?,
            })
        },
    )?;

    let folder_sql = format!(
        "SELECT f.folder_id,count(a.id),coalesce(sum(CASE WHEN a.is_read=0 THEN 1 ELSE 0 END),0),coalesce(sum(CASE WHEN a.is_starred=1 THEN 1 ELSE 0 END),0),coalesce({today_expr},0) FROM feeds f LEFT JOIN articles a ON a.feed_id=f.id AND (f.active=1 OR a.is_starred=1) WHERE f.folder_id IS NOT NULL AND f.active=1 GROUP BY f.folder_id ORDER BY f.folder_id"
    );
    let folders: Vec<(i64, ScopeCountBucket)> = {
        let mut stmt = transaction.prepare(&folder_sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(today_args), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    ScopeCountBucket {
                        total: row.get(1)?,
                        unread: row.get(2)?,
                        starred: row.get(3)?,
                        today: row.get(4)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };

    transaction.commit()?;
    Ok(DetailedCountsSnapshot {
        feeds,
        all,
        folders,
    })
}

pub fn remote_ids_with_body_in(conn: &Connection, remote_ids: &[i64]) -> Result<Vec<i64>> {
    if remote_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for chunk in remote_ids.chunks(500) {
        let placeholders = std::iter::repeat("?")
            .take(chunk.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT DISTINCT a.remote_id FROM articles a JOIN contents c ON c.id=a.content_id WHERE a.remote_id IN ({placeholders}) AND (coalesce(c.content_html,'')<>'' OR c.body_text<>'')"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(chunk), |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        found.extend(rows);
    }
    Ok(found)
}

pub fn update_image_if_empty_for_url(
    conn: &Connection,
    article_id: i64,
    expected_url: &str,
    image_url: &str,
    image_source: &str,
) -> Result<bool> {
    if !matches!(image_source, "rss" | "page") || image_url.trim().is_empty() {
        return Err(ContractError::new(
            ErrorCode::Validate,
            "封面地址或来源无效",
        ));
    }
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE articles SET image_url=?1,image_source=?2,media_revision=media_revision+1 WHERE id=?3 AND url=?4 AND (image_url IS NULL OR trim(image_url)='')",
        params![image_url.trim(), image_source, article_id, expected_url],
    )?;
    Ok(changed > 0)
}

#[derive(Debug, Clone, Default)]
pub struct ArticleProjectionExtras {
    pub body_text: String,
    pub content_html: Option<String>,
    pub content_revision: i64,
    pub fulltext_extracted: bool,
    pub body_missing: bool,
    pub retained: bool,
    pub ai_summary: Option<String>,
    pub ai_summary_sig: Option<String>,
    pub translated_content: Option<String>,
    pub translated_sig: Option<String>,
}

pub fn load_projection_extras(
    conn: &Connection,
    articles: &[Article],
    include_body: bool,
) -> Result<std::collections::HashMap<i64, ArticleProjectionExtras>> {
    use std::collections::{HashMap, HashSet};
    let mut result = HashMap::with_capacity(articles.len());
    if articles.is_empty() {
        return Ok(result);
    }
    let feed_ids: Vec<i64> = articles
        .iter()
        .map(|a| a.feed_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let mut feed_active: HashMap<i64, bool> = HashMap::with_capacity(feed_ids.len());
    for chunk in feed_ids.chunks(500) {
        let ph = std::iter::repeat("?")
            .take(chunk.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!("SELECT id,active FROM feeds WHERE id IN ({ph})");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(chunk), |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (fid, active) in rows {
            feed_active.insert(fid, active);
        }
    }

    let content_ids: Vec<i64> = articles
        .iter()
        .filter_map(|a| a.content_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let mut content_map: HashMap<i64, (Option<String>, String, i64, bool)> =
        HashMap::with_capacity(content_ids.len());
    for chunk in content_ids.chunks(500) {
        let ph = std::iter::repeat("?")
            .take(chunk.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT id,content_html,body_text,revision,fulltext_extracted FROM contents WHERE id IN ({ph})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(chunk), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, bool>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (cid, html, body, rev, ft) in rows {
            content_map.insert(cid, (html, body, rev, ft));
        }
    }

    let article_ids: Vec<i64> = articles.iter().map(|a| a.id).collect();
    let mut ai_map: HashMap<(i64, String), (String, String)> = HashMap::new();
    for chunk in article_ids.chunks(500) {
        let ph = std::iter::repeat("?")
            .take(chunk.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT article_id,product,content,signature FROM ai_artifacts WHERE article_id IN ({ph})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(chunk), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (aid, prod, content, sig) in rows {
            ai_map.insert((aid, prod), (content, sig));
        }
    }

    for art in articles {
        let retained = !feed_active.get(&art.feed_id).copied().unwrap_or(true);
        let (content_html, body_text, content_revision, fulltext_extracted, body_missing) =
            match art.content_id.and_then(|cid| content_map.get(&cid)) {
                Some((raw_html, body, rev, ft)) => {
                    let missing =
                        raw_html.as_deref().map_or(true, str::is_empty) && body.is_empty();
                    let html = if include_body {
                        raw_html
                            .as_deref()
                            .map(|h| crate::sanitize::sanitize(h, art.url.as_deref()))
                            .filter(|h| !h.is_empty())
                    } else {
                        None
                    };
                    (html, body.clone(), *rev, include_body && *ft, missing)
                }
                None => (None, String::new(), 0, false, true),
            };
        let (ai_summary, ai_summary_sig) = ai_map
            .get(&(art.id, "summary".to_owned()))
            .map(|(c, s)| (Some(c.clone()), Some(s.clone())))
            .unwrap_or((None, None));
        let (translated_content, translated_sig) = ai_map
            .get(&(art.id, "translation".to_owned()))
            .map(|(c, s)| {
                let html = if include_body {
                    Some(crate::sanitize::sanitize(c, art.url.as_deref()))
                } else {
                    None
                };
                (html, Some(s.clone()))
            })
            .unwrap_or((None, None));
        result.insert(
            art.id,
            ArticleProjectionExtras {
                body_text,
                content_html,
                content_revision,
                fulltext_extracted,
                body_missing,
                retained,
                ai_summary,
                ai_summary_sig,
                translated_content,
                translated_sig,
            },
        );
    }
    Ok(result)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutCountsSnapshot {
    pub feeds: Vec<FeedCountsDetail>,
    pub scope_all: ScopeCountBucket,
    pub scope_folders: Vec<(i64, ScopeCountBucket)>,
    pub scope_feeds: Vec<(i64, ScopeCountBucket)>,
}

pub fn counts_snapshot_with_layout(
    conn: &Connection,
    layout: Option<crate::contract::ContentLayout>,
    today_range: (i64, i64),
) -> Result<LayoutCountsSnapshot> {
    let transaction = conn.unchecked_transaction()?;
    let (since_ms, until_ms) = today_range;
    let layout_text = layout.map(crate::storage::enum_text).transpose()?;

    // 单遍按 feed 聚合，避免对 articles 连续做 4 遍全表扫描，Rust 侧按布局汇总 all/folder/feed。
    let sql = "SELECT f.id,f.folder_id,(CASE WHEN f.layout='inherit' THEN coalesce(fo.layout,'article') ELSE f.layout END),count(a.id),coalesce(sum(CASE WHEN a.is_read=0 THEN 1 ELSE 0 END),0),coalesce(sum(CASE WHEN a.is_starred=1 THEN 1 ELSE 0 END),0),coalesce(sum(CASE WHEN a.published_at_ms>=?1 AND a.published_at_ms<?2 THEN 1 ELSE 0 END),0) FROM feeds f LEFT JOIN folders fo ON fo.id=f.folder_id LEFT JOIN articles a ON a.feed_id=f.id AND (f.active=1 OR a.is_starred=1) WHERE f.active=1 OR EXISTS(SELECT 1 FROM articles x WHERE x.feed_id=f.id AND x.is_starred=1) GROUP BY f.id ORDER BY f.id";

    let mut feeds = Vec::new();
    let mut scope_all = ScopeCountBucket {
        total: 0,
        unread: 0,
        starred: 0,
        today: 0,
    };
    let mut folder_map = std::collections::BTreeMap::<i64, ScopeCountBucket>::new();
    let mut scope_feeds = Vec::new();

    {
        let mut stmt = transaction.prepare(sql)?;
        let rows = stmt.query_map(params![since_ms, until_ms], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, u64>(3)?,
                row.get::<_, u64>(4)?,
                row.get::<_, u64>(5)?,
                row.get::<_, u64>(6)?,
            ))
        })?;
        for row in rows {
            let (feed_id, folder_id, resolved_layout, total, unread, starred, today) = row?;
            feeds.push(FeedCountsDetail {
                feed_id,
                total,
                unread,
                starred,
                today,
            });
            let matches_layout = match layout_text.as_deref() {
                Some(expected) => resolved_layout == expected,
                None => true,
            };
            if matches_layout && total > 0 {
                scope_all.total += total;
                scope_all.unread += unread;
                scope_all.starred += starred;
                scope_all.today += today;
                if let Some(fid) = folder_id {
                    let entry = folder_map.entry(fid).or_insert(ScopeCountBucket {
                        total: 0,
                        unread: 0,
                        starred: 0,
                        today: 0,
                    });
                    entry.total += total;
                    entry.unread += unread;
                    entry.starred += starred;
                    entry.today += today;
                }
                scope_feeds.push((
                    feed_id,
                    ScopeCountBucket {
                        total,
                        unread,
                        starred,
                        today,
                    },
                ));
            }
        }
    }

    transaction.commit()?;
    Ok(LayoutCountsSnapshot {
        feeds,
        scope_all,
        scope_folders: folder_map.into_iter().collect(),
        scope_feeds,
    })
}

#[cfg(test)]
mod tests {
    use super::title_norm;

    #[test]
    fn title_normalization_decodes_entities_width_and_whitespace() {
        assert_eq!(title_norm("Ａ　&amp;  B"), "a & b");
        assert_eq!(title_norm("(untitled)"), "");
    }
}
