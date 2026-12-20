//! commands 的 articles 领域子模块。

use super::{ms_to_rfc3339, schedule_state_push};
use crate::contract::ContentLayout;
use crate::error::{AppError, AppResult};
use crate::ingestion;
use crate::state::AppState;
use crate::storage::repo::{articles, sync_state};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tauri::State;

pub use crate::storage::repo::articles::ReadWriteReceipt;

/* ============================================================
R2a 前端兼容 DTO（与 src/lib/api.ts、tests/fixtures/row_fixture.json 逐字段对齐）
============================================================ */

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleRow {
    pub images: Vec<String>,
    pub id: i64,
    pub feed_id: i64,
    pub url: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub snippet: String,
    pub content_html: Option<String>,
    pub image_url: Option<String>,
    pub enclosure_url: Option<String>,
    pub enclosure_mime: Option<String>,
    pub duration_sec: Option<i64>,
    pub ai_summary: Option<String>,
    pub translated_content: Option<String>,
    pub first_source: String,
    pub display_origin: String,
    pub remote_id: Option<i64>,
    pub published_at: Option<String>,
    pub is_read: bool,
    pub is_starred: bool,
    pub fulltext_extracted: bool,
    pub content_id: Option<i64>,
    pub content_revision: i64,
    pub ai_summary_sig: Option<String>,
    pub translated_sig: Option<String>,
    pub first_seen_at: Option<String>,
    pub published_at_source: String,
    pub retained: bool,
    pub body_missing: bool,
    pub image_count: i64,
    pub media_revision: i64,
    pub gallery_first_image_url: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleListItem {
    pub id: i64,
    pub feed_id: i64,
    pub title: String,
    pub author: Option<String>,
    pub snippet: String,
    pub image_url: Option<String>,
    pub enclosure_url: Option<String>,
    pub enclosure_mime: Option<String>,
    pub duration_sec: Option<i64>,
    pub ai_summary: Option<String>,
    pub first_source: String,
    pub display_origin: String,
    pub remote_id: Option<i64>,
    pub published_at: Option<String>,
    pub is_read: bool,
    pub is_starred: bool,
    pub url: Option<String>,
    pub content_html: Option<String>,
    pub translated_content: Option<String>,
    pub fulltext_extracted: bool,
    pub content_id: Option<i64>,
    pub content_revision: i64,
    pub ai_summary_sig: Option<String>,
    pub translated_sig: Option<String>,
    pub first_seen_at: Option<String>,
    pub published_at_source: String,
    pub retained: bool,
    pub body_missing: bool,
    pub image_count: i64,
    pub media_revision: i64,
    pub gallery_first_image_url: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleUpdates {
    pub items: Vec<ArticleListItem>,
    pub missing_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedCounts {
    pub feed_id: i64,
    pub total: i64,
    pub unread: i64,
    pub starred: i64,
    pub today: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeCounts {
    pub total: i64,
    pub unread: i64,
    pub starred: i64,
    pub today: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedCounts {
    pub scope_id: i64,
    pub total: i64,
    pub unread: i64,
    pub starred: i64,
    pub today: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeCountsDetail {
    pub all: ScopeCounts,
    pub folders: Vec<ScopedCounts>,
    pub feeds: Vec<ScopedCounts>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CountsSnapshot {
    pub feeds: Vec<FeedCounts>,
    pub scope: ScopeCountsDetail,
}

/* ============================================================
投影与查询辅助
============================================================ */

fn parse_images(images_json: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(images_json).unwrap_or_default()
}

fn local_today_range() -> (i64, i64) {
    let now = Local::now();
    let today_date = now.date_naive();
    let start = today_date
        .and_hms_opt(0, 0, 0)
        .and_then(|dt| Local.from_local_datetime(&dt).earliest())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(|| now.timestamp_millis().saturating_sub(86_400_000));
    let end = today_date
        .succ_opt()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .and_then(|dt| Local.from_local_datetime(&dt).earliest())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(|| start.saturating_add(86_400_000));
    (start, end)
}

fn parse_content_layout(raw: Option<&str>) -> AppResult<Option<ContentLayout>> {
    match raw {
        None => Ok(None),
        Some("article") => Ok(Some(ContentLayout::Article)),
        Some("social") => Ok(Some(ContentLayout::Social)),
        Some("image") => Ok(Some(ContentLayout::Image)),
        Some("podcast") => Ok(Some(ContentLayout::Podcast)),
        Some("notification") => Ok(Some(ContentLayout::Notification)),
        Some(other) => Err(AppError::new("validate", format!("无效内容布局: {other}"))),
    }
}

fn parse_cursor(
    last_published: Option<&str>,
    last_id: Option<i64>,
) -> AppResult<Option<articles::PageCursor>> {
    let (Some(raw_ts), Some(id)) = (last_published, last_id) else {
        return Ok(None);
    };
    let trimmed = raw_ts.trim();
    let published_at_ms = DateTime::parse_from_rfc3339(trimmed)
        .map(|dt| dt.timestamp_millis())
        .or_else(|_| {
            NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S")
                .map(|dt| dt.and_utc().timestamp_millis())
        })
        .or_else(|_| trimmed.parse::<i64>())
        .map_err(|_| AppError::new("validate", format!("无效分页游标时间: {trimmed}")))?;
    Ok(Some(articles::PageCursor {
        published_at_ms,
        id,
    }))
}

pub fn project_list_items(
    conn: &Connection,
    rows: Vec<articles::Article>,
    with_content: bool,
) -> AppResult<Vec<ArticleListItem>> {
    let mut extras = articles::load_projection_extras(conn, &rows, with_content)?;
    let mut out = Vec::with_capacity(rows.len());
    for a in rows {
        let extra = extras.remove(&a.id).unwrap_or_default();
        let gallery_first_image_url = parse_images(&a.images_json).into_iter().next();
        let snippet = match a.summary.as_deref().filter(|s| !s.is_empty()) {
            Some(s) => s.to_owned(),
            None => extra.body_text.chars().take(280).collect(),
        };
        out.push(ArticleListItem {
            id: a.id,
            feed_id: a.feed_id,
            title: a.title,
            author: a.author,
            snippet,
            image_url: a.image_url,
            enclosure_url: a.enclosure_url,
            enclosure_mime: a.enclosure_mime,
            duration_sec: a.duration_sec,
            ai_summary: extra.ai_summary,
            first_source: a.first_source,
            display_origin: a.display_origin,
            remote_id: a.remote_id,
            published_at: Some(ms_to_rfc3339(a.published_at_ms)),
            is_read: a.is_read,
            is_starred: a.is_starred,
            url: a.url,
            content_html: if with_content {
                extra.content_html
            } else {
                None
            },
            translated_content: if with_content {
                extra.translated_content
            } else {
                None
            },
            fulltext_extracted: with_content && extra.fulltext_extracted,
            content_id: a.content_id,
            content_revision: extra.content_revision,
            ai_summary_sig: extra.ai_summary_sig,
            translated_sig: extra.translated_sig,
            first_seen_at: Some(ms_to_rfc3339(a.first_seen_at_ms)),
            published_at_source: a.published_at_source,
            retained: extra.retained,
            body_missing: extra.body_missing,
            image_count: a.image_count,
            media_revision: a.media_revision,
            gallery_first_image_url,
        });
    }
    Ok(out)
}

pub fn project_article_rows(
    conn: &Connection,
    rows: Vec<articles::Article>,
) -> AppResult<Vec<ArticleRow>> {
    let mut extras = articles::load_projection_extras(conn, &rows, true)?;
    let mut out = Vec::with_capacity(rows.len());
    for a in rows {
        let extra = extras.remove(&a.id).unwrap_or_default();
        let images = parse_images(&a.images_json);
        let gallery_first_image_url = images.first().cloned();
        let snippet = a.summary.unwrap_or_default();
        out.push(ArticleRow {
            images,
            id: a.id,
            feed_id: a.feed_id,
            url: a.url,
            title: a.title,
            author: a.author,
            snippet,
            content_html: extra.content_html,
            image_url: a.image_url,
            enclosure_url: a.enclosure_url,
            enclosure_mime: a.enclosure_mime,
            duration_sec: a.duration_sec,
            ai_summary: extra.ai_summary,
            translated_content: extra.translated_content,
            first_source: a.first_source,
            display_origin: a.display_origin,
            remote_id: a.remote_id,
            published_at: Some(ms_to_rfc3339(a.published_at_ms)),
            is_read: a.is_read,
            is_starred: a.is_starred,
            fulltext_extracted: extra.fulltext_extracted,
            content_id: a.content_id,
            content_revision: extra.content_revision,
            ai_summary_sig: extra.ai_summary_sig,
            translated_sig: extra.translated_sig,
            first_seen_at: Some(ms_to_rfc3339(a.first_seen_at_ms)),
            published_at_source: a.published_at_source,
            retained: extra.retained,
            body_missing: extra.body_missing,
            image_count: a.image_count,
            media_revision: a.media_revision,
            gallery_first_image_url,
        });
    }
    Ok(out)
}

fn to_counts_snapshot(snap: articles::LayoutCountsSnapshot) -> CountsSnapshot {
    let feeds = snap
        .feeds
        .into_iter()
        .map(|f| FeedCounts {
            feed_id: f.feed_id,
            total: f.total as i64,
            unread: f.unread as i64,
            starred: f.starred as i64,
            today: f.today as i64,
        })
        .collect();
    let scope = ScopeCountsDetail {
        all: ScopeCounts {
            total: snap.scope_all.total as i64,
            unread: snap.scope_all.unread as i64,
            starred: snap.scope_all.starred as i64,
            today: snap.scope_all.today as i64,
        },
        folders: snap
            .scope_folders
            .into_iter()
            .map(|(id, b)| ScopedCounts {
                scope_id: id,
                total: b.total as i64,
                unread: b.unread as i64,
                starred: b.starred as i64,
                today: b.today as i64,
            })
            .collect(),
        feeds: snap
            .scope_feeds
            .into_iter()
            .map(|(id, b)| ScopedCounts {
                scope_id: id,
                total: b.total as i64,
                unread: b.unread as i64,
                starred: b.starred as i64,
                today: b.today as i64,
            })
            .collect(),
    };
    CountsSnapshot { feeds, scope }
}

/* ============================================================
Articles
============================================================ */

// Note: rename_all 只作用于命令形参名，不作用于形参内部对象；字段名与前端 payload 须逐字一致
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleListArgs {
    pub feed_id: Option<i64>,
    pub folder_id: Option<i64>,
    pub only_unread: Option<bool>,
    pub only_starred: Option<bool>,
    pub only_today: Option<bool>,
    pub since_ms: Option<i64>,
    pub until_ms: Option<i64>,
    pub newest_first: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub with_content: Option<bool>,
    pub layout: Option<String>,
    pub last_published: Option<String>,
    pub last_id: Option<i64>,
}

fn date_window(args: &ArticleListArgs) -> AppResult<Option<(i64, i64)>> {
    match (args.since_ms, args.until_ms) {
        (Some(start), Some(end)) if start < end => Ok(Some((start, end))),
        (None, None) => Ok(None),
        _ => Err(AppError::new(
            "validate",
            "日期范围必须同时提供起止且起点早于终点",
        )),
    }
}

fn build_flexible_query(args: &ArticleListArgs) -> AppResult<articles::FlexibleQuery> {
    let window = date_window(args)?;
    let only_today = args.only_today.unwrap_or(false) || window.is_some();
    let today_range = if let Some(w) = window {
        Some(w)
    } else if only_today {
        Some(local_today_range())
    } else {
        None
    };
    let scope = match (args.feed_id, args.folder_id) {
        (Some(fid), _) => articles::Scope::Feed(fid),
        (None, Some(foid)) => articles::Scope::Folder(foid),
        (None, None) => articles::Scope::All,
    };
    let layout = parse_content_layout(args.layout.as_deref())?;
    let cursor = parse_cursor(args.last_published.as_deref(), args.last_id)?;
    let limit = usize::try_from(args.limit.unwrap_or(500).max(0)).unwrap_or(500);
    let offset = usize::try_from(args.offset.unwrap_or(0).max(0)).unwrap_or(0);
    let order = if args.newest_first.unwrap_or(true) {
        articles::Order::Newest
    } else {
        articles::Order::Oldest
    };
    Ok(articles::FlexibleQuery {
        scope,
        only_unread: args.only_unread.unwrap_or(false),
        only_today,
        today_range,
        only_starred: args.only_starred.unwrap_or(false),
        with_content: false,
        layout,
        order,
        limit,
        offset,
        cursor,
    })
}

#[tauri::command]
pub async fn get_article(state: State<'_, AppState>, id: i64) -> AppResult<Option<ArticleRow>> {
    crate::state::database_work(state.db.clone(), move |conn| {
        let Some(row) = articles::get(conn, id)? else {
            return Ok(None);
        };
        Ok(project_article_rows(conn, vec![row])?.into_iter().next())
    })
    .await
}

#[tauri::command]
pub async fn get_articles(state: State<'_, AppState>, ids: Vec<i64>) -> AppResult<Vec<ArticleRow>> {
    crate::state::database_work(state.db.clone(), move |conn| {
        let mut all = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            all.extend(articles::get_batch(conn, chunk)?);
        }
        project_article_rows(conn, all)
    })
    .await
}

#[tauri::command]
pub async fn get_article_updates(
    state: State<'_, AppState>,
    ids: Vec<i64>,
) -> AppResult<ArticleUpdates> {
    crate::state::database_work(state.db.clone(), move |conn| {
        let mut rows = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            rows.extend(articles::get_batch(conn, chunk)?);
        }
        let found: HashSet<i64> = rows.iter().map(|a| a.id).collect();
        let missing_ids = ids
            .iter()
            .copied()
            .filter(|id| !found.contains(id))
            .collect();
        let items = project_list_items(conn, rows, false)?;
        Ok(ArticleUpdates { items, missing_ids })
    })
    .await
}

#[tauri::command]
pub async fn list_article_member_ids(
    state: State<'_, AppState>,
    args: ArticleListArgs,
) -> AppResult<Vec<i64>> {
    let query = build_flexible_query(&args)?;
    crate::state::database_work(state.db.clone(), move |conn| {
        Ok(articles::query_member_ids_flexible(conn, query)?)
    })
    .await
}

/// 图片位上报当前封面失效；仅在 URL 未被其它更新替换时清空，避免误删新封面。
#[tauri::command]
pub async fn report_broken_cover(
    state: State<'_, AppState>,
    article_id: i64,
    url: String,
) -> AppResult<bool> {
    report_broken_cover_inner(&state, article_id, &url).await
}

async fn report_broken_cover_inner(
    state: &AppState,
    article_id: i64,
    url: &str,
) -> AppResult<bool> {
    let url = url.to_owned();
    let cover = state.cover_backfill.clone();
    // 与 scheduler 同序 db→cache；两把锁在同一个 blocking scope 内结束。
    crate::state::database_work(state.db.clone(), move |conn| {
        let page_url = articles::get(conn, article_id)?.and_then(|a| a.url);
        let mut cover = cover.blocking_lock();
        let changed = articles::report_broken_cover(conn, article_id, &url)?;
        if changed {
            if let Some(page_url) = page_url {
                cover.report_broken(&page_url, &url);
            }
        }
        Ok(changed)
    })
    .await
}

#[cfg(test)]
mod broken_cover_runtime_tests {
    use super::*;
    use std::io::{Read, Write};

    #[tokio::test]
    async fn broken_report_and_scheduler_share_cache_and_stale_report_keeps_new_cover() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let page = format!("http://{}/article", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_write_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let n = stream.read(&mut buffer).unwrap();
                if n == 0 {
                    return;
                }
                request.extend_from_slice(&buffer[..n]);
            }
            let body = "<meta property=\"og:image\" content=\"https://example.com/broken.jpg\">";
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let connection = crate::storage::open_in_memory().unwrap();
        let now = crate::storage::now_ms();
        connection
            .execute_batch(&format!(
                "INSERT INTO folders(id,name,created_at_ms,updated_at_ms) VALUES(1,'F',{now},{now});
                 INSERT INTO feeds(id,folder_id,feed_url,feed_url_norm,title,fetched_title,created_at_ms,updated_at_ms)
                 VALUES(1,1,'https://example.com/rss','https://example.com/rss','F','F',{now},{now});"
            ))
            .unwrap();
        connection
            .execute(
                "INSERT INTO articles(id,feed_id,source_guid,title,title_norm,url,url_norm,first_source,is_starred,published_at_ms,published_at_source,fetched_at_ms,first_seen_at_ms)
                 VALUES(1,1,'g','T','t',?1,?1,'remote',1,?2,'feed',?2,?2)",
                rusqlite::params![&page, now],
            )
            .unwrap();
        let state = AppState::new(
            connection,
            reqwest::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .unwrap(),
            crate::media::MediaHandle::inactive(),
        );
        let shutdown = crate::scheduler::ShutdownToken::new();
        assert_eq!(
            crate::scheduler::cover_backfill_round(
                &state.db,
                &state.http,
                &state.cover_backfill,
                &shutdown
            )
            .await,
            1
        );
        server.join().unwrap();
        assert!(
            report_broken_cover_inner(&state, 1, "https://example.com/broken.jpg")
                .await
                .unwrap()
        );
        assert_eq!(
            crate::scheduler::cover_backfill_round(
                &state.db,
                &state.http,
                &state.cover_backfill,
                &shutdown
            )
            .await,
            0,
            "同一成功缓存已撤销，不能重填或立即重抓"
        );
        let connection = state.db.lock().await;
        let row: (Option<String>, String, i64) = connection
            .query_row(
                "SELECT image_url, first_source, is_starred FROM articles WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, (None, "remote".into(), 1));
        connection
            .execute(
                "UPDATE articles SET image_url='https://example.com/new.jpg' WHERE id=1",
                [],
            )
            .unwrap();
        drop(connection);
        assert!(
            !report_broken_cover_inner(&state, 1, "https://example.com/broken.jpg")
                .await
                .unwrap()
        );
        assert_eq!(
            state
                .db
                .lock()
                .await
                .query_row("SELECT image_url FROM articles WHERE id=1", [], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap(),
            "https://example.com/new.jpg"
        );
    }
}

/// 全文搜索（FTS5）：标题/正文/作者（不含 AI 产物）
#[tauri::command]
pub async fn search_articles(
    state: State<'_, AppState>,
    query: String,
    limit: Option<i64>,
) -> AppResult<Vec<ArticleListItem>> {
    let limit = usize::try_from(limit.unwrap_or(50).max(0)).unwrap_or(50);
    crate::state::database_work(state.db.clone(), move |conn| {
        let rows = articles::search(conn, articles::Scope::All, &query, limit)?;
        project_list_items(conn, rows, false)
    })
    .await
}

/// 记录已读状态并写入同步队列（单事务全有全无）。
pub fn record_read_state(
    conn: &Connection,
    id: i64,
    read: bool,
) -> AppResult<Vec<ReadWriteReceipt>> {
    let generation = sync_state::sync_generation(conn)?;
    Ok(articles::set_read_with_receipts(
        conn, id, read, generation, true,
    )?)
}

/// 收藏状态写入并入同步队列（单事务全有全无）。
pub fn record_star_state(conn: &Connection, id: i64, starred: bool) -> AppResult<()> {
    let generation = sync_state::sync_generation(conn)?;
    Ok(articles::set_starred(conn, id, starred, generation, true)?)
}

#[tauri::command]
pub async fn set_read(
    state: State<'_, AppState>,
    id: i64,
    read: bool,
) -> AppResult<Vec<ReadWriteReceipt>> {
    let receipts = crate::state::database_work(state.db.clone(), move |conn| {
        record_read_state(conn, id, read)
    })
    .await?;
    schedule_state_push(&state);
    crate::sync::notify_queue_changed(&state.db).await;
    Ok(receipts)
}

/// 批量标读真实逻辑（单事务全有全无）。
pub fn apply_read_bulk(
    conn: &Connection,
    ids: &[i64],
    read: bool,
) -> AppResult<Vec<ReadWriteReceipt>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let generation = sync_state::sync_generation(conn)?;
    Ok(articles::mark_read_bulk_with_receipts(
        conn, ids, read, generation, true,
    )?)
}

#[tauri::command]
pub async fn set_read_bulk(
    state: State<'_, AppState>,
    ids: Vec<i64>,
    read: bool,
) -> AppResult<Vec<ReadWriteReceipt>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let receipts = crate::state::database_work(state.db.clone(), move |conn| {
        apply_read_bulk(conn, &ids, read)
    })
    .await?;
    schedule_state_push(&state);
    crate::sync::notify_queue_changed(&state.db).await;
    Ok(receipts)
}

#[tauri::command]
pub async fn set_starred(state: State<'_, AppState>, id: i64, starred: bool) -> AppResult<()> {
    crate::state::database_work(state.db.clone(), move |conn| {
        record_star_state(conn, id, starred)
    })
    .await?;
    schedule_state_push(&state);
    crate::sync::notify_queue_changed(&state.db).await;
    Ok(())
}

#[tauri::command]
pub async fn counts_snapshot(
    state: State<'_, AppState>,
    layout: Option<String>,
) -> AppResult<CountsSnapshot> {
    let layout = parse_content_layout(layout.as_deref())?;
    crate::state::database_work(state.db.clone(), move |conn| {
        let snap = articles::counts_snapshot_with_layout(conn, layout, local_today_range())?;
        Ok(to_counts_snapshot(snap))
    })
    .await
}

/* ============================================================
刷新（直连抓取）
============================================================ */

#[tauri::command]
pub async fn refresh_feed(state: State<'_, AppState>, feed_id: i64) -> AppResult<usize> {
    let db = state.db.clone();
    let client = state.http.clone();
    ingestion::refresh_feed_staged(&db, &client, feed_id, false)
        .await
        .map(|outcome| outcome.new_articles())
}

#[tauri::command]
pub async fn refresh_all_feeds(state: State<'_, AppState>) -> AppResult<RefreshSummary> {
    let db = state.db.clone();
    let http = state.http.clone();
    let (n, f) = crate::scheduler::refresh_all(&db, &http).await?;
    Ok(RefreshSummary {
        new_articles: n,
        failed_feeds: f,
    })
}

#[derive(serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RefreshSummary {
    pub new_articles: usize,
    pub failed_feeds: usize,
}

#[cfg(test)]
mod bulk_read_tests {
    use super::*;
    use crate::contract::{ContentLayout, DisplayOrigin, EntityOrigin, PublishedAtSource};
    use crate::storage::repo::{feeds, folders};

    fn seeded(n: usize) -> (Connection, Vec<i64>) {
        let conn = crate::storage::open_in_memory().unwrap();
        let f = folders::create(&conn, "F", ContentLayout::Article).unwrap();
        let feed = feeds::create(
            &conn,
            feeds::NewFeed {
                folder_id: Some(f),
                feed_url: "http://a.example/feed",
                site_url: None,
                title: "feed",
                favicon_url: None,
                origin: EntityOrigin::Local,
            },
        )
        .unwrap();
        let now = crate::storage::now_ms();
        let mut ids = Vec::new();
        for i in 0..n {
            let guid = format!("g{i}");
            let url = format!("http://a.example/{i}");
            let title = format!("t{i}");
            let id = articles::insert(
                &conn,
                &articles::NewArticle {
                    feed_id: feed,
                    source_guid: Some(&guid),
                    remote_id: None,
                    remote_origin_feed_id: None,
                    first_source: "direct",
                    url: Some(&url),
                    title: &title,
                    author: None,
                    summary: None,
                    image_url: None,
                    image_source: "rss",
                    enclosure_url: None,
                    enclosure_mime: None,
                    duration_sec: None,
                    published_at_ms: now,
                    published_at_source: PublishedAtSource::InferredFetch,
                    fetched_at_ms: now,
                    content_id: None,
                    rss_content_id: None,
                    display_origin: DisplayOrigin::Direct,
                    images: &[],
                    is_read: false,
                    is_starred: false,
                },
            )
            .unwrap();
            ids.push(id);
        }
        (conn, ids)
    }

    fn count_read(c: &Connection) -> i64 {
        c.query_row("SELECT COUNT(*) FROM articles WHERE is_read = 1", [], |r| {
            r.get(0)
        })
        .unwrap()
    }

    fn count_starred(c: &Connection) -> i64 {
        c.query_row(
            "SELECT COUNT(*) FROM articles WHERE is_starred = 1",
            [],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn queued(c: &Connection) -> Vec<(String, bool, i64)> {
        let mut stmt = c
            .prepare("SELECT field, desired_state, article_id FROM sync_queue ORDER BY field, article_id")
            .unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .unwrap();
        rows.collect::<Result<Vec<_>, _>>().unwrap()
    }

    #[test]
    fn apply_read_bulk_is_equivalent_to_per_item_read_state() {
        let (conn_a, ids_a) = seeded(5);
        for id in &ids_a {
            record_read_state(&conn_a, *id, true).unwrap();
        }

        let (conn_b, ids_b) = seeded(5);
        apply_read_bulk(&conn_b, &ids_b, true).unwrap();

        assert_eq!(count_read(&conn_a), 5, "逐条路径：5 条应已读");
        assert_eq!(count_read(&conn_b), 5, "批量路径：5 条应已读");
        assert_eq!(count_read(&conn_a), count_read(&conn_b));

        let qa = queued(&conn_a);
        let qb = queued(&conn_b);
        assert_eq!(qa.len(), 5, "逐条路径：应入队 5 条 read");
        assert_eq!(qa, qb, "批量与逐条的 sync_queue 队项必须完全一致");
        assert!(qa.iter().all(|(f, desired, _)| f == "read" && *desired));
    }

    #[test]
    fn apply_read_bulk_enqueues_for_every_id() {
        let (conn, ids) = seeded(3);
        apply_read_bulk(&conn, &ids, true).unwrap();

        assert_eq!(count_read(&conn), 3);
        let q = queued(&conn);
        assert_eq!(q.len(), 3);
        let mut got: Vec<i64> = q.iter().map(|(_, _, id)| *id).collect();
        got.sort();
        let mut want = ids.clone();
        want.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn apply_read_bulk_empty_is_noop() {
        let (conn, _) = seeded(2);
        apply_read_bulk(&conn, &[], true).unwrap();
        assert_eq!(count_read(&conn), 0);
        assert_eq!(queued(&conn).len(), 0);
    }

    #[test]
    fn apply_read_bulk_false_queues_unread_actions() {
        let (conn, ids) = seeded(2);
        let id = ids[0];
        record_read_state(&conn, id, true).unwrap();
        apply_read_bulk(&conn, &[id], false).unwrap();

        let is_read: i64 = conn
            .query_row("SELECT is_read FROM articles WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(is_read, 0, "read=false 必须把文章标回未读");

        let rows = queued(&conn);
        assert_eq!(rows, vec![("read".to_string(), false, id)]);
    }

    fn inject_enqueue_failure_all(c: &Connection) {
        c.execute_batch(
            "CREATE TRIGGER inject_enqueue_fail BEFORE INSERT ON sync_queue
             BEGIN SELECT RAISE(ABORT, 'injected: enqueue step failed'); END",
        )
        .unwrap();
    }

    #[test]
    fn record_read_state_enqueue_failure_rolls_back_read_write() {
        let (conn, ids) = seeded(1);
        let id = ids[0];
        inject_enqueue_failure_all(&conn);

        let err = record_read_state(&conn, id, true).unwrap_err();
        assert!(err.to_string().contains("injected: enqueue step failed"));
        assert_eq!(count_read(&conn), 0);
        assert!(queued(&conn).is_empty());
    }

    #[test]
    fn record_star_state_enqueue_failure_rolls_back_star_write() {
        let (conn, ids) = seeded(1);
        let id = ids[0];
        inject_enqueue_failure_all(&conn);

        let err = record_star_state(&conn, id, true).unwrap_err();
        assert!(err.to_string().contains("injected: enqueue step failed"));
        assert_eq!(count_starred(&conn), 0);
        assert!(queued(&conn).is_empty());
    }

    #[test]
    fn apply_read_bulk_is_all_or_nothing_on_mid_batch_enqueue_failure() {
        let (conn, ids) = seeded(3);
        let bad = ids[2];
        conn.execute_batch(&format!(
            "CREATE TRIGGER inject_enqueue_fail_mid BEFORE INSERT ON sync_queue
             WHEN NEW.article_id = {bad}
             BEGIN SELECT RAISE(ABORT, 'injected: mid-batch enqueue failure'); END"
        ))
        .unwrap();

        let err = apply_read_bulk(&conn, &ids, true).unwrap_err();
        assert!(err
            .to_string()
            .contains("injected: mid-batch enqueue failure"));
        assert_eq!(count_read(&conn), 0);
        assert_eq!(queued(&conn).len(), 0);
    }

    #[test]
    fn record_star_state_success_writes_state_and_enqueues() {
        let (conn, ids) = seeded(2);
        record_star_state(&conn, ids[0], true).unwrap();
        assert_eq!(count_starred(&conn), 1);
        assert_eq!(queued(&conn), vec![("star".to_string(), true, ids[0])]);

        record_star_state(&conn, ids[0], false).unwrap();
        assert_eq!(count_starred(&conn), 0);
        assert_eq!(queued(&conn), vec![("star".to_string(), false, ids[0])]);
    }

    #[test]
    fn article_list_args_deserializes_camel_case() {
        let json_payload = serde_json::json!({
            "feedId": 10,
            "folderId": 2,
            "onlyUnread": true,
            "onlyStarred": false,
            "onlyToday": true,
            "newestFirst": false,
            "limit": 50,
            "offset": 100,
            "withContent": true,
            "layout": "image",
            "lastPublished": "2026-01-01T00:00:00+08:00",
            "lastId": 42,
        });

        let args: ArticleListArgs = serde_json::from_value(json_payload).unwrap();
        assert_eq!(args.feed_id, Some(10));
        assert_eq!(args.folder_id, Some(2));
        assert_eq!(args.only_unread, Some(true));
        assert_eq!(args.only_starred, Some(false));
        assert_eq!(args.only_today, Some(true));
        assert_eq!(args.newest_first, Some(false));
        assert_eq!(args.limit, Some(50));
        assert_eq!(args.offset, Some(100));
        assert_eq!(args.with_content, Some(true));
        assert_eq!(args.layout.as_deref(), Some("image"));
        assert_eq!(
            args.last_published.as_deref(),
            Some("2026-01-01T00:00:00+08:00")
        );
        assert_eq!(args.last_id, Some(42));
        let without: ArticleListArgs =
            serde_json::from_value(serde_json::json!({ "limit": 1 })).unwrap();
        assert_eq!(without.layout, None);
        assert_eq!(without.last_published, None);
        assert_eq!(without.last_id, None);
    }

    #[test]
    fn project_list_items_preserves_url_without_content_and_serializes_none_as_null() {
        let (conn, ids) = seeded(2);
        conn.execute(
            "UPDATE articles SET url = 'https://example.com/a1' WHERE id = ?1",
            [ids[0]],
        )
        .unwrap();
        conn.execute("UPDATE articles SET url = NULL WHERE id = ?1", [ids[1]])
            .unwrap();
        let rows = articles::get_batch(&conn, &ids).unwrap();
        let items = project_list_items(&conn, rows, false).unwrap();
        let by_id: std::collections::HashMap<i64, ArticleListItem> =
            items.into_iter().map(|i| (i.id, i)).collect();

        let with_url = &by_id[&ids[0]];
        assert_eq!(with_url.url.as_deref(), Some("https://example.com/a1"));
        assert!(with_url.content_html.is_none());

        let without_url = &by_id[&ids[1]];
        assert_eq!(without_url.url, None);
        let serialized = serde_json::to_value(without_url).unwrap();
        assert!(
            serialized.as_object().unwrap().contains_key("url"),
            "url=None 必须显式序列化为 null 供前端区分 urlKnown=true"
        );
        assert!(serialized["url"].is_null());
    }
}
