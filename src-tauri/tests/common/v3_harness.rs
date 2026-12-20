//! Test-only v3 harness for integration tests in `src-tauri/tests/`.
//! Never compiled into `app_lib`; delegates directly to real v3 `storage/`,
//! `commands/`, `sync/reconciler`, and `contract/` APIs.
#![allow(dead_code, clippy::too_many_arguments, clippy::type_complexity)]

#[allow(unused_imports)]
pub use app_lib::commands::{
    list_article_source_rows, list_feed_rows, list_folder_rows, project_article_rows,
    ArticleListItem, ArticleRow, ArticleUpdates, FeedCounts, FeedRow, FolderRow, ScopeCounts,
    ScopeCountsDetail, ScopedCounts, SubscriptionOutboxStats,
};

#[derive(Debug, Clone, Default)]
pub struct SyncQueueStats {
    pub account_generation: i64,
    pub waiting: usize,
    pub failed: usize,
    pub local_only: usize,
    pub bindable_retry: usize,
    pub bound_pending: usize,
    pub retry_wait: usize,
    pub expired_unconfirmed: usize,
    pub last_error: Option<String>,
}
use app_lib::contract::{AiMode, ContentLayout, EntityOrigin, FeedLayoutChoice, PublishedAtSource};
use app_lib::error::{AppError, AppResult};
use app_lib::storage::backup::BackupInfo;
use app_lib::storage::repo::{
    ai_cache, articles, contents, feeds, folders, outbox, settings, sync_state, tombstones,
};
use app_lib::storage::url_norm;
use app_lib::storage::writer::{write_transaction, writer_guard};
use app_lib::sync::providers::{DirectEntry, RemoteState};
use app_lib::sync::reconciler::{reconcile_direct_entry, reconcile_remote_entry};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[allow(unused_imports)]
pub use app_lib::storage::repo::outbox::{
    OutboxItem, ACTION_EDIT, ACTION_SUBSCRIBE, ACTION_UNSUBSCRIBE,
};
#[allow(unused_imports)]
pub use app_lib::storage::repo::sync_state::{SyncMatchMaps, VerifiedRemoteBinding};

pub const STATUS_RETRY_WAIT: &str = "retry_wait";
pub const STATUS_BINDABLE_RETRY: &str = "awaiting_binding";
pub const SYNC_QUEUE_STATUS_LOCAL_ONLY: &str = "local_only";

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn ms_to_rfc3339(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or(DateTime::UNIX_EPOCH)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.timestamp_millis())
        .ok()
        .or_else(|| {
            NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|ndt| ndt.and_utc().timestamp_millis())
        })
        .or_else(|| {
            NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S")
                .ok()
                .map(|ndt| ndt.and_utc().timestamp_millis())
        })
}

fn parse_content_layout(raw: &str) -> AppResult<ContentLayout> {
    match raw {
        "article" => Ok(ContentLayout::Article),
        "social" => Ok(ContentLayout::Social),
        "image" => Ok(ContentLayout::Image),
        "podcast" => Ok(ContentLayout::Podcast),
        "notification" => Ok(ContentLayout::Notification),
        other => Err(AppError::new("validate", format!("无效分类布局: {other}"))),
    }
}

fn parse_feed_layout(raw: &str) -> AppResult<FeedLayoutChoice> {
    match raw {
        "inherit" => Ok(FeedLayoutChoice::Inherit),
        "article" => Ok(FeedLayoutChoice::Article),
        "social" => Ok(FeedLayoutChoice::Social),
        "image" => Ok(FeedLayoutChoice::Image),
        "podcast" => Ok(FeedLayoutChoice::Podcast),
        "notification" => Ok(FeedLayoutChoice::Notification),
        other => Err(AppError::new("validate", format!("无效源布局: {other}"))),
    }
}

fn local_today_range() -> (i64, i64) {
    let now = Local::now();
    let date = now.date_naive();
    let start_naive = date.and_hms_opt(0, 0, 0).unwrap();
    let start = Local
        .from_local_datetime(&start_naive)
        .earliest()
        .map(|d| d.timestamp_millis())
        .unwrap_or(0);
    let next_date = date.succ_opt().unwrap_or(date);
    let end_naive = next_date.and_hms_opt(0, 0, 0).unwrap();
    let end = Local
        .from_local_datetime(&end_naive)
        .earliest()
        .map(|d| d.timestamp_millis())
        .unwrap_or(i64::MAX);
    (start, end)
}

pub fn open(path: &Path) -> AppResult<Connection> {
    if path == Path::new(":memory:") {
        Ok(app_lib::storage::open_in_memory()?)
    } else {
        Ok(app_lib::storage::open(path)?)
    }
}

pub fn database_path(conn: &Connection) -> Option<PathBuf> {
    conn.path().filter(|p| !p.is_empty()).map(PathBuf::from)
}

pub fn normalize_url(url: &str) -> String {
    url_norm::normalize_url(url)
}

pub fn remote_identity_guid(remote_id: i64) -> String {
    format!("remote:{remote_id}")
}

/* ============================================================
Settings & Cursors
============================================================ */

pub fn get_setting(conn: &Connection, key: &str) -> AppResult<Option<String>> {
    Ok(settings::get(conn, key)?)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> AppResult<()> {
    if key == "app_settings" {
        let mut parsed: serde_json::Value = serde_json::from_str(value)?;
        if let Some(obj) = parsed.as_object_mut() {
            obj.remove("smartDedup");
            if let Some(mode) = obj.get("syncMode").and_then(|v| v.as_str()) {
                let mapped = match mode {
                    "hybrid" => "follow_remote",
                    "direct" => "local_direct",
                    other => other,
                };
                obj.insert(
                    "syncMode".to_owned(),
                    serde_json::Value::String(mapped.to_owned()),
                );
            }
        }
        settings::set(conn, key, &parsed.to_string())?;
        return Ok(());
    }
    settings::set(conn, key, value)?;
    Ok(())
}

pub fn sync_generation(conn: &Connection) -> AppResult<i64> {
    Ok(sync_state::sync_generation(conn)?)
}

pub fn bump_sync_generation(conn: &Connection) -> AppResult<i64> {
    Ok(sync_state::bump_sync_generation(conn)?)
}

pub fn last_sync_ts(conn: &Connection) -> AppResult<i64> {
    Ok(sync_state::last_sync_ts(conn)?.unwrap_or(0))
}

pub fn set_last_sync_ts(conn: &Connection, ts: i64) -> AppResult<()> {
    Ok(sync_state::set_last_sync_ts(conn, ts)?)
}

pub fn last_sync_entry_id(conn: &Connection) -> AppResult<i64> {
    Ok(sync_state::last_sync_entry_id(conn)?.unwrap_or(0))
}

pub fn set_last_sync_entry_id(conn: &Connection, id: i64) -> AppResult<()> {
    Ok(sync_state::set_last_sync_entry_id(conn, id)?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeverHistoryState {
    Unknown,
    Pending(i64),
    Complete,
}

pub fn fever_history_state(conn: &Connection) -> AppResult<FeverHistoryState> {
    let s = sync_state::fever_history_state(conn)?;
    if s.complete {
        Ok(FeverHistoryState::Complete)
    } else if let Some(max_id) = s.next_max_id {
        Ok(FeverHistoryState::Pending(max_id))
    } else {
        Ok(FeverHistoryState::Unknown)
    }
}

pub fn set_fever_history_pending(conn: &Connection, max_id: i64) -> AppResult<()> {
    Ok(sync_state::set_fever_history_state(
        conn,
        &sync_state::FeverHistoryState {
            complete: false,
            next_max_id: Some(max_id),
        },
    )?)
}

pub fn set_fever_history_complete(conn: &Connection) -> AppResult<()> {
    Ok(sync_state::set_fever_history_state(
        conn,
        &sync_state::FeverHistoryState {
            complete: true,
            next_max_id: None,
        },
    )?)
}

pub fn reset_fever_history_state(conn: &Connection) -> AppResult<()> {
    Ok(sync_state::reset_fever_history_state(conn)?)
}

pub fn mark_zero_binding_discovery_attempt(
    conn: &Connection,
    account_key: &str,
    now: i64,
) -> AppResult<()> {
    let now_ms_val = if now < 10_000_000_000 {
        now.saturating_mul(1000)
    } else {
        now
    };
    Ok(sync_state::mark_zero_binding_discovery_attempt(
        conn,
        account_key,
        now_ms_val,
    )?)
}

pub fn clear_zero_binding_discovery_attempts(conn: &Connection) -> AppResult<usize> {
    Ok(sync_state::clear_zero_binding_discovery_attempts(conn)?)
}

pub fn mark_binding_incomplete(conn: &Connection, account_key: &str) -> AppResult<()> {
    Ok(sync_state::mark_binding_incomplete(conn, account_key)?)
}

pub fn binding_incomplete(conn: &Connection, account_key: &str) -> AppResult<bool> {
    Ok(sync_state::is_binding_incomplete(conn, account_key)?)
}

/* ============================================================
Folders & Feeds
============================================================ */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedAiMode {
    Inherit,
    On,
    Off,
}

impl FeedAiMode {
    pub fn parse(raw: &str) -> AppResult<Self> {
        match raw {
            "inherit" => Ok(Self::Inherit),
            "on" => Ok(Self::On),
            "off" => Ok(Self::Off),
            other => Err(AppError::new("validate", format!("无效 AI 模式: {other}"))),
        }
    }
}

impl From<FeedAiMode> for AiMode {
    fn from(m: FeedAiMode) -> Self {
        match m {
            FeedAiMode::Inherit => AiMode::Inherit,
            FeedAiMode::On => AiMode::On,
            FeedAiMode::Off => AiMode::Off,
        }
    }
}

pub fn create_folder(conn: &Connection, name: &str, layout: &str) -> AppResult<i64> {
    Ok(folders::create(conn, name, parse_content_layout(layout)?)?)
}

pub fn list_folders(conn: &Connection) -> AppResult<Vec<FolderRow>> {
    list_folder_rows(conn)
}

pub fn rename_folder(conn: &Connection, id: i64, name: &str) -> AppResult<()> {
    Ok(folders::rename(conn, id, name)?)
}

pub fn delete_folder(conn: &Connection, id: i64) -> AppResult<()> {
    Ok(folders::delete_folder(conn, id, "")?)
}

pub fn update_folder_layout(conn: &Connection, id: i64, layout: &str) -> AppResult<()> {
    Ok(folders::set_layout(
        conn,
        id,
        parse_content_layout(layout)?,
    )?)
}

pub fn set_folder_ai_modes(
    conn: &Connection,
    id: i64,
    summary: Option<FeedAiMode>,
    translate: Option<FeedAiMode>,
) -> AppResult<()> {
    let existing = folders::get(conn, id)?.ok_or_else(|| AppError::not_found("分类不存在"))?;
    let parse_existing = |s: &str| match s {
        "on" => AiMode::On,
        "off" => AiMode::Off,
        _ => AiMode::Inherit,
    };
    let s = summary
        .map(Into::into)
        .unwrap_or_else(|| parse_existing(&existing.summary_mode));
    let t = translate
        .map(Into::into)
        .unwrap_or_else(|| parse_existing(&existing.translate_mode));
    Ok(folders::set_ai_modes(conn, id, s, t)?)
}

pub fn set_folder_remote_id(conn: &Connection, id: i64, remote_id: i64) -> AppResult<()> {
    let _writer = writer_guard(conn)?;
    conn.execute(
        "UPDATE folders SET remote_id=?1,updated_at_ms=?2 WHERE id=?3",
        params![remote_id, now_ms(), id],
    )?;
    Ok(())
}

pub fn find_folder_by_name(conn: &Connection, name: &str) -> AppResult<Option<i64>> {
    Ok(folders::find_by_name(conn, name)?.map(|f| f.id))
}

pub fn folder_name(conn: &Connection, id: i64) -> AppResult<Option<String>> {
    Ok(folders::get(conn, id)?.map(|f| f.name))
}

pub fn ensure_uncategorized_folder(conn: &Connection) -> AppResult<i64> {
    Ok(folders::ensure_uncategorized(conn, EntityOrigin::Local)?)
}

pub fn insert_feed(
    conn: &Connection,
    feed_url: &str,
    site_url: Option<&str>,
    title: &str,
    favicon_url: Option<&str>,
    folder_id: i64,
    layout: &str,
    auto_summary: bool,
    auto_translate: bool,
) -> AppResult<i64> {
    insert_feed_origin(
        conn,
        feed_url,
        site_url,
        title,
        favicon_url,
        folder_id,
        layout,
        auto_summary,
        auto_translate,
        "local",
    )
}

pub fn insert_feed_origin(
    conn: &Connection,
    feed_url: &str,
    site_url: Option<&str>,
    title: &str,
    favicon_url: Option<&str>,
    folder_id: i64,
    layout: &str,
    auto_summary: bool,
    auto_translate: bool,
    origin: &str,
) -> AppResult<i64> {
    let origin = if origin == "remote" {
        EntityOrigin::Remote
    } else {
        EntityOrigin::Local
    };
    let existing_inactive: Option<i64> = conn
        .query_row(
            "SELECT id FROM feeds WHERE feed_url=?1 AND active=0",
            [feed_url],
            |r| r.get(0),
        )
        .ok();
    let id = if let Some(existing_id) = existing_inactive {
        let account_key = app_lib::sync::current_account(conn)?
            .map(|c| c.key)
            .unwrap_or_default();
        feeds::reactivate(conn, existing_id, Some(folder_id), &account_key)?;
        {
            let _writer = writer_guard(conn)?;
            conn.execute(
                "UPDATE feeds SET site_url=?1,title=?2,fetched_title=?2,title_custom=NULL,favicon_url=?3,origin=?4,updated_at_ms=?5 WHERE id=?6",
                params![site_url, title.trim(), favicon_url, if matches!(origin, EntityOrigin::Remote) { "remote" } else { "local" }, now_ms(), existing_id],
            )?;
        }
        existing_id
    } else {
        feeds::create(
            conn,
            feeds::NewFeed {
                folder_id: Some(folder_id),
                feed_url,
                site_url,
                title,
                favicon_url,
                origin,
            },
        )?
    };
    feeds::patch_feed(
        conn,
        id,
        &feeds::FeedPatch {
            layout: Some(parse_feed_layout(layout)?),
            summary_mode: Some(if auto_summary {
                AiMode::On
            } else {
                AiMode::Inherit
            }),
            translate_mode: Some(if auto_translate {
                AiMode::On
            } else {
                AiMode::Inherit
            }),
            ..Default::default()
        },
    )?;
    Ok(id)
}

pub fn list_feeds(conn: &Connection) -> AppResult<Vec<FeedRow>> {
    list_feed_rows(conn)
}

pub fn list_article_sources(conn: &Connection) -> AppResult<Vec<FeedRow>> {
    list_article_source_rows(conn)
}

pub fn delete_feed(conn: &Connection, id: i64) -> AppResult<()> {
    let account_key = app_lib::sync::current_account(conn)?
        .map(|c| c.key)
        .unwrap_or_default();
    Ok(feeds::retire_or_delete_feed(conn, id, &account_key)?)
}

pub fn update_feed(
    conn: &Connection,
    id: i64,
    title: Option<&str>,
    folder_id: Option<i64>,
    layout: Option<&str>,
    auto_summary: Option<bool>,
    auto_translate: Option<bool>,
) -> AppResult<()> {
    let layout_choice = layout.map(parse_feed_layout).transpose()?;
    feeds::patch_feed(
        conn,
        id,
        &feeds::FeedPatch {
            folder_id: folder_id.map(Some),
            title_custom: title.and_then(|t| {
                let t = t.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(Some(t))
                }
            }),
            layout: layout_choice,
            summary_mode: auto_summary.map(|v| if v { AiMode::On } else { AiMode::Off }),
            translate_mode: auto_translate.map(|v| if v { AiMode::On } else { AiMode::Off }),
            ..Default::default()
        },
    )?;
    Ok(())
}

pub fn update_feed_layout(conn: &Connection, id: i64, layout: &str) -> AppResult<()> {
    Ok(feeds::set_layout(conn, id, parse_feed_layout(layout)?)?)
}

pub fn update_feed_full(
    conn: &Connection,
    id: i64,
    title: Option<&str>,
    folder_id: Option<i64>,
    layout: Option<&str>,
    summary: Option<FeedAiMode>,
    translate: Option<FeedAiMode>,
) -> AppResult<()> {
    let layout_choice = layout.map(parse_feed_layout).transpose()?;
    feeds::patch_feed(
        conn,
        id,
        &feeds::FeedPatch {
            folder_id: folder_id.map(Some),
            title_custom: title.map(|t| {
                let t = t.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t)
                }
            }),
            layout: layout_choice,
            summary_mode: summary.map(Into::into),
            translate_mode: translate.map(Into::into),
            ..Default::default()
        },
    )?;
    Ok(())
}

pub fn set_feed_ai_modes(
    conn: &Connection,
    id: i64,
    summary: Option<FeedAiMode>,
    translate: Option<FeedAiMode>,
) -> AppResult<()> {
    feeds::patch_feed(
        conn,
        id,
        &feeds::FeedPatch {
            summary_mode: summary.map(Into::into),
            translate_mode: translate.map(Into::into),
            ..Default::default()
        },
    )?;
    Ok(())
}

pub fn set_feed_ai_flags(
    conn: &Connection,
    id: i64,
    auto_summary: bool,
    auto_translate: bool,
) -> AppResult<()> {
    feeds::set_ai_modes(
        conn,
        id,
        if auto_summary {
            AiMode::On
        } else {
            AiMode::Off
        },
        if auto_translate {
            AiMode::On
        } else {
            AiMode::Off
        },
    )?;
    Ok(())
}

pub fn set_feed_remote_id(conn: &Connection, id: i64, remote_id: i64) -> AppResult<()> {
    let feed = feeds::get(conn, id)?.ok_or_else(|| AppError::not_found("订阅源不存在"))?;
    let _ = feeds::bind_remote(conn, id, Some(remote_id), feed.lifecycle_version)?;
    Ok(())
}

pub fn feed_url_by_id(conn: &Connection, id: i64) -> AppResult<Option<String>> {
    Ok(feeds::get(conn, id)?.map(|f| f.feed_url))
}

pub fn feeds_all_ids(conn: &Connection, include_remote: bool) -> AppResult<Vec<i64>> {
    Ok(feeds::list_active(conn)?
        .into_iter()
        .filter(|f| include_remote || f.origin != "remote")
        .map(|f| f.id)
        .collect())
}

pub fn feeds_due_for_refresh(
    conn: &Connection,
    interval_minutes: i64,
    include_remote: bool,
) -> AppResult<Vec<i64>> {
    let interval_ms = interval_minutes.max(0).saturating_mul(60_000);
    Ok(
        feeds::due_for_refresh(conn, now_ms(), interval_ms, usize::MAX)?
            .into_iter()
            .filter(|f| include_remote || f.origin != "remote")
            .map(|f| f.id)
            .collect(),
    )
}

pub fn begin_feed_refresh(conn: &Connection, id: i64) -> AppResult<Option<feeds::FetchSnapshot>> {
    Ok(feeds::begin_fetch_snapshot(conn, id)?)
}

pub fn set_feed_fetch_state(
    conn: &Connection,
    id: i64,
    failed: bool,
    error: Option<&str>,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> AppResult<()> {
    let err_msg = if failed {
        Some(error.unwrap_or("fetch failed"))
    } else {
        None
    };
    Ok(feeds::set_fetch_state(
        conn,
        id,
        now_ms(),
        etag,
        last_modified,
        err_msg,
    )?)
}

pub fn set_feed_fetch_state_if_generation(
    conn: &Connection,
    id: i64,
    generation: i64,
    failed: bool,
    error: Option<&str>,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> AppResult<bool> {
    let err_msg = if failed {
        Some(error.unwrap_or("fetch failed"))
    } else {
        None
    };
    Ok(feeds::finish_fetch(
        conn,
        id,
        generation,
        now_ms(),
        etag,
        last_modified,
        err_msg,
    )?)
}

pub fn list_unbound_local_feeds(conn: &Connection) -> AppResult<Vec<(i64, String, Option<i64>)>> {
    Ok(feeds::list_unbound_local(conn)?
        .into_iter()
        .map(|f| (f.id, f.feed_url, f.folder_id))
        .collect())
}

pub fn count_unbound_local_feeds(conn: &Connection) -> AppResult<i64> {
    Ok(feeds::count_unbound_local(conn)? as i64)
}

pub fn export_feeds_with_folders(
    conn: &Connection,
) -> AppResult<Vec<(String, String, Option<String>)>> {
    Ok(feeds::export_with_folders(conn)?)
}

pub fn purge_remote_data(conn: &mut Connection) -> AppResult<(usize, usize)> {
    let tx = write_transaction(conn)?;
    let r = feeds::purge_remote_data_in(&tx)?;
    tx.commit()?;
    Ok(r)
}

/* ============================================================
Articles Ingestion & Queries
============================================================ */

#[derive(Debug, Clone)]
pub struct NewArticle {
    pub guid: String,
    pub url: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub content_html: Option<String>,
    pub body_text: String,
    pub image_url: Option<String>,
    pub enclosure_url: Option<String>,
    pub enclosure_mime: Option<String>,
    pub duration_sec: Option<i64>,
    pub published_at: Option<String>,
    pub source: String,
}

pub trait IntoDirectEntry {
    fn to_direct_entry(&self) -> DirectEntry;
}

impl IntoDirectEntry for DirectEntry {
    fn to_direct_entry(&self) -> DirectEntry {
        self.clone()
    }
}

impl IntoDirectEntry for NewArticle {
    fn to_direct_entry(&self) -> DirectEntry {
        let now = now_ms();
        let (published_at_ms, published_at_source) =
            match self.published_at.as_deref().and_then(parse_rfc3339_ms) {
                Some(ts) => {
                    if ts > now + 86_400_000 {
                        (now, PublishedAtSource::FeedClamped)
                    } else {
                        (ts, PublishedAtSource::Feed)
                    }
                }
                None => (now, PublishedAtSource::InferredFetch),
            };
        let sanitized_html = self
            .content_html
            .as_deref()
            .map(|h| app_lib::sanitize::sanitize(h, self.url.as_deref()));
        let mut images = Vec::new();
        if let Some(ref html) = sanitized_html {
            let doc = scraper::Html::parse_fragment(html);
            let sel = scraper::Selector::parse("img[src]").unwrap();
            for el in doc.select(&sel) {
                if let Some(src) = el.value().attr("src") {
                    if !src.is_empty() && !images.iter().any(|u| u == src) {
                        images.push(src.to_owned());
                    }
                }
            }
        }
        let image_url = self.image_url.clone().or_else(|| images.first().cloned());
        DirectEntry {
            source_guid: if self.guid.trim().is_empty() {
                None
            } else {
                Some(self.guid.clone())
            },
            url: self.url.clone(),
            alternate_urls: Vec::new(),
            title: self.title.clone(),
            author: self.author.clone(),
            summary: self.summary.clone(),
            content_html: sanitized_html,
            body_text: self.body_text.clone(),
            image_url,
            image_source: "rss".to_owned(),
            images,
            enclosure_url: self.enclosure_url.clone(),
            enclosure_mime: self.enclosure_mime.clone(),
            duration_sec: self.duration_sec,
            published_at_ms,
            published_at_source,
            fetched_at_ms: now,
        }
    }
}

impl From<NewArticle> for DirectEntry {
    fn from(article: NewArticle) -> Self {
        article.to_direct_entry()
    }
}

pub fn upsert_article_with_feed<T: IntoDirectEntry>(
    conn: &Connection,
    feed_id: i64,
    article: &T,
    _dedup: bool,
) -> AppResult<(i64, bool)> {
    let entry = article.to_direct_entry();
    let feed = feeds::get(conn, feed_id)?.ok_or_else(|| AppError::not_found("订阅源不存在"))?;
    let outcome = reconcile_direct_entry(conn, feed_id, feed.fetch_generation, &entry)?
        .ok_or_else(|| AppError::not_found("订阅源已退订或代次过期"))?;
    Ok((outcome.article_id, outcome.created))
}

pub fn upsert_article_with_feed_source<T: IntoDirectEntry>(
    conn: &Connection,
    feed_id: i64,
    article: &T,
    _dedup: bool,
    published_at_source: &str,
) -> AppResult<(i64, bool)> {
    let mut entry = article.to_direct_entry();
    entry.published_at_source = match published_at_source {
        "feed_clamped" => PublishedAtSource::FeedClamped,
        "inferred_fetch" => PublishedAtSource::InferredFetch,
        _ => PublishedAtSource::Feed,
    };
    let feed = feeds::get(conn, feed_id)?.ok_or_else(|| AppError::not_found("订阅源不存在"))?;
    let outcome = reconcile_direct_entry(conn, feed_id, feed.fetch_generation, &entry)?
        .ok_or_else(|| AppError::not_found("订阅源已退订或代次过期"))?;
    Ok((outcome.article_id, outcome.created))
}

pub fn upsert_article_with_feed_tracked<T: IntoDirectEntry>(
    conn: &Connection,
    feed_id: i64,
    article: &T,
    _dedup: bool,
) -> AppResult<(i64, bool, bool)> {
    let entry = article.to_direct_entry();
    let feed = feeds::get(conn, feed_id)?.ok_or_else(|| AppError::not_found("订阅源不存在"))?;
    let outcome = reconcile_direct_entry(conn, feed_id, feed.fetch_generation, &entry)?
        .ok_or_else(|| AppError::not_found("订阅源已退订或代次过期"))?;
    let changed = outcome.created || outcome.content_replaced || outcome.states_updated;
    Ok((outcome.article_id, outcome.created, changed))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpsertRemoteOutcome {
    pub id: i64,
    pub inserted: bool,
}

pub fn upsert_remote_article(
    conn: &Connection,
    feed_id: i64,
    article: &NewArticle,
    remote_id: Option<i64>,
) -> AppResult<UpsertRemoteOutcome> {
    let direct = article.to_direct_entry();
    let feed = feeds::get(conn, feed_id)?.ok_or_else(|| AppError::not_found("订阅源不存在"))?;
    if let Some(rid) = remote_id {
        let remote = app_lib::sync::providers::CanonicalRemoteEntry {
            remote_id: rid,
            origin_feed_id: feed.remote_id,
            source_guid: direct.source_guid,
            url: direct.url,
            canonical_urls: Vec::new(),
            alternate_urls: Vec::new(),
            title: direct.title,
            author: direct.author,
            summary: direct.summary,
            content_html: direct.content_html,
            body_text: direct.body_text,
            image_url: direct.image_url,
            images: direct.images,
            enclosure_url: direct.enclosure_url,
            enclosure_mime: direct.enclosure_mime,
            duration_sec: direct.duration_sec,
            published_at_ms: direct.published_at_ms,
            published_at_source: direct.published_at_source,
            fetched_at_ms: direct.fetched_at_ms,
            read_state: RemoteState::Missing,
            starred_state: RemoteState::Missing,
        };
        let generation = sync_state::sync_generation(conn)?;
        let outcome =
            reconcile_remote_entry(conn, feed_id, feed.lifecycle_version, generation, &remote)?
                .ok_or_else(|| AppError::not_found("远端订阅源已退订或代次过期"))?;
        Ok(UpsertRemoteOutcome {
            id: outcome.article_id,
            inserted: outcome.created,
        })
    } else {
        let outcome = reconcile_direct_entry(conn, feed_id, feed.fetch_generation, &direct)?
            .ok_or_else(|| AppError::not_found("订阅源已退订或代次过期"))?;
        Ok(UpsertRemoteOutcome {
            id: outcome.article_id,
            inserted: outcome.created,
        })
    }
}

pub fn refresh_bound_remote_article(
    conn: &Connection,
    article_id: i64,
    article: &NewArticle,
) -> AppResult<bool> {
    use app_lib::storage::{ContractError, ErrorCode};
    Ok(app_lib::storage::writer::with_write_savepoint(
        conn,
        "harness_refresh_bound_remote",
        || {
            let before: (
                i64,
                Option<i64>,
                Option<i64>,
                Option<i64>,
                Option<i64>,
                String,
                i64,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<i64>,
                String,
            ) = conn
                .query_row(
                    "SELECT a.feed_id,a.remote_id,a.remote_origin_feed_id,a.content_id,a.rss_content_id,a.title,a.media_revision,a.image_url,a.enclosure_url,a.enclosure_mime,a.duration_sec,a.display_origin FROM articles a WHERE a.id=?1",
                    [article_id],
                    |r| {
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
                            r.get(10)?,
                            r.get(11)?,
                        ))
                    },
                )
                .optional()?
                .ok_or_else(|| ContractError::new(ErrorCode::NotFound, "文章不存在"))?;
            let feed_id = before.0;
            let feed = feeds::get(conn, feed_id)?
                .ok_or_else(|| ContractError::new(ErrorCode::NotFound, "订阅源不存在"))?;
            let origin_feed_id = match feed.remote_id {
                Some(rid) => rid,
                None => {
                    let synthetic_fid = 100_000 + feed_id;
                    conn.execute(
                        "UPDATE feeds SET remote_id=?1 WHERE id=?2",
                        params![synthetic_fid, feed_id],
                    )?;
                    synthetic_fid
                }
            };
            let remote_id = match before.1 {
                Some(rid) => rid,
                None => {
                    let synthetic_rid = 1_000_000 + article_id;
                    conn.execute(
                        "UPDATE articles SET remote_id=?1,remote_origin_feed_id=?2 WHERE id=?3",
                        params![synthetic_rid, origin_feed_id, article_id],
                    )?;
                    synthetic_rid
                }
            };
            if before.2 != Some(origin_feed_id) {
                conn.execute(
                    "UPDATE articles SET remote_origin_feed_id=?1 WHERE id=?2",
                    params![origin_feed_id, article_id],
                )?;
            }
            if before.11 == "direct" {
                conn.execute(
                    "UPDATE articles SET display_origin='remote' WHERE id=?1",
                    [article_id],
                )?;
            }
            let direct = article.to_direct_entry();
            let remote = app_lib::sync::providers::CanonicalRemoteEntry {
                remote_id,
                origin_feed_id: Some(origin_feed_id),
                source_guid: direct.source_guid,
                url: direct.url,
                canonical_urls: Vec::new(),
                alternate_urls: Vec::new(),
                title: direct.title,
                author: direct.author,
                summary: direct.summary,
                content_html: direct.content_html,
                body_text: direct.body_text,
                image_url: direct.image_url,
                images: direct.images,
                enclosure_url: direct.enclosure_url,
                enclosure_mime: direct.enclosure_mime,
                duration_sec: direct.duration_sec,
                published_at_ms: direct.published_at_ms,
                published_at_source: direct.published_at_source,
                fetched_at_ms: direct.fetched_at_ms,
                read_state: RemoteState::Missing,
                starred_state: RemoteState::Missing,
            };
            let feed = feeds::get(conn, feed_id)?
                .ok_or_else(|| ContractError::new(ErrorCode::NotFound, "订阅源不存在"))?;
            let generation = sync_state::sync_generation(conn)?;
            reconcile_remote_entry(conn, feed_id, feed.lifecycle_version, generation, &remote)?
                .ok_or_else(|| {
                    ContractError::new(ErrorCode::NotFound, "远端订阅源已退订或代次过期")
                })?;
            let after: (
                Option<i64>,
                Option<i64>,
                String,
                i64,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<i64>,
            ) = conn.query_row(
                "SELECT content_id,rss_content_id,title,media_revision,image_url,enclosure_url,enclosure_mime,duration_sec FROM articles WHERE id=?1",
                [article_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                    ))
                },
            )?;
            Ok(after
                != (
                    before.3, before.4, before.5, before.6, before.7, before.8, before.9, before.10,
                ))
        },
    )?)
}

#[derive(Debug, Clone)]
pub struct ArticleQuery {
    pub feed_id: Option<i64>,
    pub folder_id: Option<i64>,
    pub only_unread: bool,
    pub only_starred: bool,
    pub only_today: bool,
    pub newest_first: bool,
    pub limit: i64,
    pub offset: i64,
    pub with_content: bool,
    pub layout: Option<String>,
    pub last_published: Option<String>,
    pub last_id: Option<i64>,
}

fn to_flexible_query(q: &ArticleQuery) -> AppResult<articles::FlexibleQuery> {
    let scope = match (q.feed_id, q.folder_id) {
        (Some(fid), _) => articles::Scope::Feed(fid),
        (None, Some(foid)) => articles::Scope::Folder(foid),
        (None, None) => articles::Scope::All,
    };
    let layout = q.layout.as_deref().map(parse_content_layout).transpose()?;
    let today_range = if q.only_today {
        Some(local_today_range())
    } else {
        None
    };
    let cursor = match (q.last_published.as_deref(), q.last_id) {
        (Some(pub_str), Some(id)) => parse_rfc3339_ms(pub_str).map(|ms| articles::PageCursor {
            published_at_ms: ms,
            id,
        }),
        _ => None,
    };
    Ok(articles::FlexibleQuery {
        scope,
        only_unread: q.only_unread,
        only_today: q.only_today,
        today_range,
        only_starred: q.only_starred,
        with_content: q.with_content,
        layout,
        order: if q.newest_first {
            articles::Order::Newest
        } else {
            articles::Order::Oldest
        },
        limit: q.limit.max(0) as usize,
        offset: q.offset.max(0) as usize,
        cursor,
    })
}

fn project_list_items(
    conn: &Connection,
    rows: Vec<articles::Article>,
    with_content: bool,
) -> AppResult<Vec<ArticleListItem>> {
    let mut extras = articles::load_projection_extras(conn, &rows, with_content)?;
    let mut out = Vec::with_capacity(rows.len());
    for a in rows {
        let extra = extras.remove(&a.id).unwrap_or_default();
        let images: Vec<String> = serde_json::from_str(&a.images_json).unwrap_or_default();
        let gallery_first_image_url = images.first().cloned();
        out.push(ArticleListItem {
            id: a.id,
            feed_id: a.feed_id,
            title: a.title,
            author: a.author,
            snippet: a.summary.unwrap_or_default(),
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

pub fn list_articles(conn: &Connection, q: &ArticleQuery) -> AppResult<Vec<ArticleListItem>> {
    let fq = to_flexible_query(q)?;
    let rows = articles::query_flexible(conn, fq)?;
    project_list_items(conn, rows, q.with_content)
}

pub fn article_index_in_window(
    conn: &Connection,
    q: &ArticleQuery,
    article_id: i64,
    today_range: Option<(i64, i64)>,
) -> AppResult<Option<usize>> {
    let mut fq = to_flexible_query(q)?;
    if let Some(range) = today_range {
        fq.today_range = Some(range);
    }
    Ok(articles::article_index_flexible(conn, fq, article_id)?)
}

pub fn list_article_member_ids(
    conn: &Connection,
    q: &ArticleQuery,
    today_range: Option<(i64, i64)>,
) -> AppResult<Vec<i64>> {
    let mut fq = to_flexible_query(q)?;
    if let Some(range) = today_range {
        fq.today_range = Some(range);
    }
    Ok(articles::query_member_ids_flexible(conn, fq)?)
}

pub fn get_article(conn: &Connection, id: i64) -> AppResult<Option<ArticleRow>> {
    let Some(a) = articles::get(conn, id)? else {
        return Ok(None);
    };
    Ok(project_article_rows(conn, vec![a])?.into_iter().next())
}

pub fn get_articles(conn: &Connection, ids: &[i64]) -> AppResult<Vec<ArticleRow>> {
    let rows = articles::get_batch(conn, ids)?;
    project_article_rows(conn, rows)
}

pub fn get_article_updates(
    conn: &Connection,
    ids: &[i64],
    with_content: bool,
) -> AppResult<ArticleUpdates> {
    let rows = articles::get_batch(conn, ids)?;
    let found: HashSet<i64> = rows.iter().map(|a| a.id).collect();
    let missing_ids = ids
        .iter()
        .copied()
        .filter(|id| !found.contains(id))
        .collect();
    let items = project_list_items(conn, rows, with_content)?;
    Ok(ArticleUpdates { items, missing_ids })
}

pub fn search_articles(
    conn: &Connection,
    term: &str,
    limit: i64,
) -> AppResult<Vec<ArticleListItem>> {
    let rows = articles::search(conn, articles::Scope::All, term, limit.max(0) as usize)?;
    project_list_items(conn, rows, false)
}

pub fn scope_counts(conn: &Connection, layout: Option<&str>) -> AppResult<ScopeCountsDetail> {
    let layout = layout.map(parse_content_layout).transpose()?;
    let (start, end) = local_today_range();
    let snap = articles::counts_snapshot_with_layout(conn, layout, (start, end))?;
    Ok(ScopeCountsDetail {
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
    })
}

pub fn feed_counts(conn: &Connection) -> AppResult<Vec<FeedCounts>> {
    let (start, end) = local_today_range();
    let snap = articles::counts_snapshot_with_layout(conn, None, (start, end))?;
    Ok(snap
        .feeds
        .into_iter()
        .map(|f| FeedCounts {
            feed_id: f.feed_id,
            total: f.total as i64,
            unread: f.unread as i64,
            starred: f.starred as i64,
            today: f.today as i64,
        })
        .collect())
}

pub fn article_by_remote_id(conn: &Connection, remote_id: i64) -> AppResult<Option<i64>> {
    Ok(articles::by_remote_id(conn, remote_id)?.map(|a| a.id))
}

pub fn article_id_by_url(conn: &Connection, url: &str) -> AppResult<Option<i64>> {
    let norm = normalize_url(url);
    Ok(conn
        .query_row(
            "SELECT id FROM articles WHERE url_norm=?1 ORDER BY id LIMIT 1",
            [norm],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn list_unread_ids_scoped(
    conn: &Connection,
    feed_id: Option<i64>,
    folder_id: Option<i64>,
    only_today: bool,
    layout: Option<&str>,
) -> AppResult<Vec<i64>> {
    let scope = match (feed_id, folder_id) {
        (Some(fid), _) => articles::Scope::Feed(fid),
        (None, Some(foid)) => articles::Scope::Folder(foid),
        (None, None) => articles::Scope::All,
    };
    let fq = articles::FlexibleQuery {
        scope,
        only_unread: true,
        only_today,
        today_range: if only_today {
            Some(local_today_range())
        } else {
            None
        },
        only_starred: false,
        with_content: false,
        layout: layout.map(parse_content_layout).transpose()?,
        order: articles::Order::Newest,
        limit: usize::MAX,
        offset: 0,
        cursor: None,
    };
    Ok(articles::query_member_ids_flexible(conn, fq)?)
}

pub fn remote_ids_with_body(conn: &Connection, remote_ids: &[i64]) -> AppResult<Vec<i64>> {
    let mut found = Vec::new();
    for &rid in remote_ids {
        let has_body: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM articles a JOIN contents c ON c.id=a.content_id WHERE a.remote_id=?1 AND (coalesce(c.content_html,'')<>'' OR coalesce(c.body_text,'')<>''))",
            [rid],
            |r| r.get(0),
        )?;
        if has_body {
            found.push(rid);
        }
    }
    Ok(found)
}

/* ============================================================
Read/Star States & Sync Queue
============================================================ */

pub fn set_read(conn: &Connection, article_id: i64, is_read: bool) -> AppResult<()> {
    let _writer = writer_guard(conn)?;
    let now = now_ms();
    conn.execute(
        "UPDATE articles SET is_read=?1,read_version=read_version+1,body_retention_since_ms=CASE WHEN ?1=1 AND is_starred=0 THEN coalesce(body_retention_since_ms,?2) ELSE NULL END WHERE id=?3",
        params![is_read, now, article_id],
    )?;
    Ok(())
}

pub fn set_starred(conn: &Connection, article_id: i64, is_starred: bool) -> AppResult<()> {
    let _writer = writer_guard(conn)?;
    let now = now_ms();
    conn.execute(
        "UPDATE articles SET is_starred=?1,star_version=star_version+1,body_retention_since_ms=CASE WHEN is_read=1 AND ?1=0 THEN coalesce(body_retention_since_ms,?2) ELSE NULL END WHERE id=?3",
        params![is_starred, now, article_id],
    )?;
    Ok(())
}

pub fn set_read_with_enqueue(
    conn: &Connection,
    article_id: i64,
    is_read: bool,
) -> AppResult<Vec<i64>> {
    let before: Option<bool> = conn
        .query_row(
            "SELECT is_read FROM articles WHERE id=?1",
            [article_id],
            |r| r.get(0),
        )
        .optional()?;
    let generation = sync_state::sync_generation(conn)?;
    articles::set_read(conn, article_id, is_read, generation, true)?;
    Ok(if before == Some(!is_read) {
        vec![article_id]
    } else {
        Vec::new()
    })
}

pub fn set_starred_with_enqueue(
    conn: &Connection,
    article_id: i64,
    is_starred: bool,
) -> AppResult<()> {
    let generation = sync_state::sync_generation(conn)?;
    articles::set_starred(conn, article_id, is_starred, generation, true)?;
    Ok(())
}

pub fn set_read_bulk_with_enqueue(
    conn: &Connection,
    ids: &[i64],
    is_read: bool,
) -> AppResult<usize> {
    let generation = sync_state::sync_generation(conn)?;
    let receipts = articles::mark_read_bulk_with_receipts(conn, ids, is_read, generation, true)?;
    Ok(receipts.len())
}

pub fn mark_all_read(
    conn: &Connection,
    feed_id: Option<i64>,
    folder_id: Option<i64>,
    only_today: bool,
) -> AppResult<usize> {
    let generation = sync_state::sync_generation(conn)?;
    let scope = match (feed_id, folder_id) {
        (Some(fid), _) => articles::Scope::Feed(fid),
        (None, Some(foid)) => articles::Scope::Folder(foid),
        (None, None) => articles::Scope::All,
    };
    let today_range = if only_today {
        Some(local_today_range())
    } else {
        None
    };
    Ok(articles::mark_all_read(
        conn,
        scope,
        None,
        today_range,
        generation,
        false,
    )?)
}

pub fn mark_all_read_with_enqueue(
    conn: &Connection,
    feed_id: Option<i64>,
    folder_id: Option<i64>,
    only_today: bool,
    _before: Option<&str>,
    layout: Option<&str>,
) -> AppResult<usize> {
    let generation = sync_state::sync_generation(conn)?;
    let scope = match (feed_id, folder_id) {
        (Some(fid), _) => articles::Scope::Feed(fid),
        (None, Some(foid)) => articles::Scope::Folder(foid),
        (None, None) => articles::Scope::All,
    };
    let today_range = if only_today {
        Some(local_today_range())
    } else {
        None
    };
    let layout = layout.map(parse_content_layout).transpose()?;
    let receipts = articles::mark_all_read_with_receipts(
        conn,
        scope,
        layout,
        today_range,
        false,
        generation,
        true,
    )?;
    Ok(receipts.len())
}

pub fn set_article_remote_id(
    conn: &Connection,
    article_id: i64,
    remote_id: i64,
) -> AppResult<bool> {
    let _writer = writer_guard(conn)?;
    let changed = conn.execute(
        "UPDATE articles SET remote_id=?1 WHERE id=?2 AND remote_id IS NOT ?1",
        params![remote_id, article_id],
    )?;
    Ok(changed > 0)
}

pub fn confirm_article_remote_origin(
    conn: &Connection,
    article_id: i64,
    remote_id: i64,
    origin_feed_id: i64,
) -> AppResult<bool> {
    Ok(sync_state::confirm_article_remote_origin(
        conn,
        article_id,
        remote_id,
        origin_feed_id,
    )?)
}

pub fn verified_remote_binding(
    conn: &Connection,
    article_id: i64,
) -> AppResult<Option<VerifiedRemoteBinding>> {
    Ok(sync_state::verified_remote_binding(conn, article_id)?)
}

pub fn article_field_versions(conn: &Connection, article_id: i64) -> AppResult<Option<(i64, i64)>> {
    Ok(sync_state::article_field_versions(conn, article_id)?)
}

pub fn sync_match_maps(conn: &Connection) -> AppResult<SyncMatchMaps> {
    Ok(sync_state::build_sync_match_maps(conn)?)
}

#[derive(Debug, Clone)]
pub struct SyncQueueItem {
    pub id: i64,
    pub article_id: Option<i64>,
    pub feed_url: Option<String>,
    pub action: String,
    pub payload: Option<String>,
    pub status: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub account_generation: i64,
}

pub fn enqueue_sync(
    conn: &Connection,
    article_id: Option<i64>,
    _feed_url: Option<&str>,
    action: &str,
    _payload: Option<&str>,
) -> AppResult<()> {
    let Some(aid) = article_id else {
        return Err(AppError::new(
            "validate",
            "v3 sync_queue 仅承载文章状态意图",
        ));
    };
    let (field, desired) = match action {
        "read" => ("read", true),
        "unread" => ("read", false),
        "star" => ("star", true),
        "unstar" => ("star", false),
        other => return Err(AppError::new("validate", format!("未知同步动作: {other}"))),
    };
    let generation = sync_state::sync_generation(conn)?;
    sync_state::enqueue(conn, aid, field, desired, generation, true)?;
    Ok(())
}

pub fn take_sync_queue(conn: &Connection) -> AppResult<Vec<SyncQueueItem>> {
    let mut stmt = conn.prepare(
        "SELECT id,article_id,account_generation,field,desired_state,status,attempts,last_error FROM sync_queue ORDER BY id",
    )?;
    let rows = stmt
        .query_map([], |r| {
            let field: String = r.get(3)?;
            let desired: bool = r.get(4)?;
            let action = match (field.as_str(), desired) {
                ("read", true) => "read",
                ("read", false) => "unread",
                ("star", true) => "star",
                ("star", false) => "unstar",
                _ => "read",
            }
            .to_owned();
            Ok(SyncQueueItem {
                id: r.get(0)?,
                article_id: Some(r.get(1)?),
                feed_url: None,
                action,
                payload: None,
                status: r.get(5)?,
                attempts: r.get(6)?,
                last_error: r.get(7)?,
                account_generation: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn prune_sync(conn: &Connection, ids: &[i64]) -> AppResult<()> {
    for &id in ids {
        let _ = sync_state::delete(conn, id)?;
    }
    Ok(())
}

pub fn sync_queue_stats(conn: &Connection) -> AppResult<SyncQueueStats> {
    let generation = sync_state::sync_generation(conn)?;
    let payload = sync_state::stats(conn, generation as u64)?;
    Ok(SyncQueueStats {
        account_generation: generation,
        waiting: (payload.pending + payload.retry_wait) as usize,
        failed: payload.failed as usize,
        local_only: 0,
        bindable_retry: payload.awaiting_binding as usize,
        bound_pending: payload.pending as usize,
        retry_wait: payload.retry_wait as usize,
        expired_unconfirmed: payload.expired as usize,
        last_error: payload.last_error,
    })
}

pub fn article_group_has_pending(
    conn: &Connection,
    article_id: i64,
    field: &str,
) -> AppResult<bool> {
    Ok(sync_state::article_has_pending_field(
        conn, article_id, field,
    )?)
}

/* ============================================================
Subscription Outbox & Tombstones
============================================================ */

pub fn pending_outbox(conn: &Connection) -> AppResult<Vec<OutboxItem>> {
    Ok(outbox::pending_all(conn)?)
}

pub fn enqueue_subscribe(
    conn: &Connection,
    generation: i64,
    account_key: &str,
    feed_url: &str,
    title: Option<&str>,
    folder: Option<&str>,
) -> AppResult<i64> {
    Ok(outbox::enqueue_subscribe(
        conn,
        generation,
        account_key,
        feed_url,
        title,
        folder,
    )?)
}

pub fn enqueue_edit(
    conn: &Connection,
    generation: i64,
    account_key: &str,
    feed_url: &str,
    remote_id: i64,
    title: Option<&str>,
    folder: Option<&str>,
    prev_folder: Option<&str>,
) -> AppResult<()> {
    Ok(outbox::enqueue_edit(
        conn,
        generation,
        account_key,
        feed_url,
        remote_id,
        title,
        folder,
        prev_folder,
    )?)
}

pub fn enqueue_unsubscribe(
    conn: &Connection,
    generation: i64,
    account_key: &str,
    feed_url: &str,
    remote_id: Option<i64>,
    prev_folder: Option<&str>,
) -> AppResult<bool> {
    Ok(outbox::enqueue_unsubscribe(
        conn,
        generation,
        account_key,
        feed_url,
        remote_id,
        prev_folder,
    )?)
}

pub fn advance_subscribe_stage(
    conn: &Connection,
    id: i64,
    generation: i64,
    remote_id: i64,
) -> AppResult<bool> {
    Ok(outbox::advance_subscribe_stage(
        conn, id, generation, remote_id,
    )?)
}

pub fn update_pending_subscribe_desired(
    conn: &Connection,
    account_key: &str,
    feed_url: &str,
    title: Option<&str>,
    folder: Option<&str>,
    prev_folder: Option<&str>,
) -> AppResult<bool> {
    Ok(outbox::update_pending_subscribe_desired(
        conn,
        account_key,
        feed_url,
        title,
        folder,
        prev_folder,
    )?)
}

pub fn subscription_outbox_stats(
    conn: &Connection,
    account_key: &str,
) -> AppResult<SubscriptionOutboxStats> {
    Ok(outbox::stats(conn, account_key)?)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderTombstone {
    pub account_key: String,
    pub label: String,
}

pub fn feed_tombstones(conn: &Connection) -> AppResult<Vec<String>> {
    let mut stmt =
        conn.prepare("SELECT entity_key FROM tombstones WHERE entity_kind='feed' ORDER BY id")?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn feed_url_tombstoned(conn: &Connection, url: &str) -> AppResult<bool> {
    let norm = normalize_url(url);
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tombstones WHERE entity_kind='feed' AND entity_key=?1)",
        [norm],
        |r| r.get(0),
    )?)
}

pub fn remove_feed_tombstone(conn: &Connection, url: &str) -> AppResult<usize> {
    let norm = normalize_url(url);
    let _writer = writer_guard(conn)?;
    Ok(conn.execute(
        "DELETE FROM tombstones WHERE entity_kind='feed' AND entity_key=?1",
        [norm],
    )?)
}

pub fn prune_feed_tombstones(conn: &Connection, keep_urls: &[String]) -> AppResult<usize> {
    let account_key = app_lib::sync::current_account(conn)?
        .map(|c| c.key)
        .unwrap_or_default();
    let keep_norms: HashSet<String> = keep_urls.iter().map(|u| normalize_url(u)).collect();
    Ok(tombstones::prune_absent(
        conn,
        &account_key,
        "feed",
        &keep_norms,
    )?)
}

pub fn folder_tombstones(conn: &Connection) -> AppResult<Vec<FolderTombstone>> {
    let mut stmt = conn.prepare(
        "SELECT account_key,entity_key FROM tombstones WHERE entity_kind='folder' ORDER BY id",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(FolderTombstone {
                account_key: r.get(0)?,
                label: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn add_folder_tombstone(conn: &Connection, account_key: &str, label: &str) -> AppResult<()> {
    Ok(tombstones::put(conn, account_key, "folder", label, None)?)
}

/* ============================================================
Contents, AI Cache, Covers, Cleanup & Backup
============================================================ */

pub fn backfill_article_content(
    conn: &Connection,
    article_id: i64,
    content_html: &str,
    body_text: &str,
    image_url: Option<&str>,
    enclosure_url: Option<&str>,
    enclosure_mime: Option<&str>,
) -> AppResult<bool> {
    let tx = write_transaction(conn)?;
    let Some(article) = articles::get(&tx, article_id)? else {
        return Ok(false);
    };
    let existing_nonempty: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM articles a JOIN contents c ON c.id=a.content_id WHERE a.id=?1 AND coalesce(c.content_html,'')<>'')",
            [article_id],
            |r| r.get(0),
        )?;
    if existing_nonempty {
        let is_page_cover = content_html.trim().is_empty() && image_url.is_some();
        tx.execute(
            "UPDATE articles SET image_source=CASE WHEN image_url IS NULL AND ?1 IS NOT NULL AND ?5=1 THEN 'page' ELSE image_source END,image_url=coalesce(image_url,?1),enclosure_url=coalesce(enclosure_url,?2),enclosure_mime=coalesce(enclosure_mime,?3),media_revision=media_revision+1 WHERE id=?4",
            params![image_url, enclosure_url, enclosure_mime, article_id, i64::from(is_page_cover)],
        )?;
    } else {
        let (cid, _, _) = contents::store(
            &tx,
            &contents::ContentInput {
                extraction_source: "rss",
                content_html: Some(content_html),
                body_text,
                images: &[],
                fulltext_extracted: false,
                base_url: article.url.as_deref(),
            },
        )?;
        tx.execute(
            "UPDATE articles SET content_id=?1,rss_content_id=coalesce(rss_content_id,?1),image_url=coalesce(image_url,?2),enclosure_url=coalesce(enclosure_url,?3),enclosure_mime=coalesce(enclosure_mime,?4),media_revision=media_revision+1 WHERE id=?5",
            params![cid, image_url, enclosure_url, enclosure_mime, article_id],
        )?;
    }
    tx.commit()?;
    Ok(true)
}

pub fn article_content_commit_token(
    conn: &Connection,
    article_id: i64,
) -> AppResult<Option<articles::ContentCommitToken>> {
    Ok(articles::content_commit_token(conn, article_id)?)
}

pub fn replace_article_content_checked(
    conn: &Connection,
    article_id: i64,
    expected: &articles::ContentCommitToken,
    content_html: &str,
    body_text: &str,
) -> AppResult<bool> {
    let base_url = articles::get(conn, article_id)?.and_then(|a| a.url);
    Ok(articles::replace_readability_checked(
        conn,
        article_id,
        expected,
        &contents::ContentInput {
            extraction_source: "readability",
            content_html: Some(content_html),
            body_text,
            images: &[],
            fulltext_extracted: true,
            base_url: base_url.as_deref(),
        },
    )?
    .is_some())
}

pub fn update_article_fulltext(
    conn: &Connection,
    article_id: i64,
    content_html: &str,
    body_text: &str,
) -> AppResult<bool> {
    let Some(token) = articles::content_commit_token(conn, article_id)? else {
        return Ok(false);
    };
    replace_article_content_checked(conn, article_id, &token, content_html, body_text)
}

pub fn article_ai_commit_token(
    conn: &Connection,
    article_id: i64,
) -> AppResult<Option<ai_cache::AiCommitToken>> {
    Ok(ai_cache::article_ai_commit_token(conn, article_id)?)
}

pub enum AiProduct<'a> {
    Summary { text: &'a str, signature: &'a str },
    Translation { text: &'a str, signature: &'a str },
}

pub fn set_article_ai_fields(
    conn: &Connection,
    article_id: i64,
    ai_summary: Option<&str>,
    translated_content: Option<&str>,
) -> AppResult<()> {
    if let Some(s) = ai_summary {
        ai_cache::put(conn, article_id, "summary", s, "test-sig")?;
    }
    if let Some(t) = translated_content {
        ai_cache::put(conn, article_id, "translation", t, "test-sig")?;
    }
    Ok(())
}

pub fn set_article_ai_fields_checked(
    conn: &Connection,
    article_id: i64,
    expected: &ai_cache::AiCommitToken,
    product: AiProduct<'_>,
) -> AppResult<bool> {
    let (kind, text, sig) = match product {
        AiProduct::Summary { text, signature } => ("summary", text, signature),
        AiProduct::Translation { text, signature } => ("translation", text, signature),
    };
    Ok(ai_cache::put_checked_token(
        conn, article_id, kind, text, sig, expected,
    )?)
}

pub fn get_article_for_summary(
    conn: &Connection,
    article_id: i64,
) -> AppResult<Option<(String, String, Option<String>, Option<String>)>> {
    let Some(detail) = articles::get_detail(conn, article_id)? else {
        return Ok(None);
    };
    Ok(Some((
        detail.article.title,
        detail.content.map(|c| c.body_text).unwrap_or_default(),
        detail.summary.as_ref().map(|s| s.content.clone()),
        detail.summary.as_ref().map(|s| s.signature.clone()),
    )))
}

pub fn clear_article_cover_if_matches(
    conn: &Connection,
    article_id: i64,
    broken_url: &str,
) -> AppResult<bool> {
    Ok(articles::report_broken_cover(conn, article_id, broken_url)?)
}

pub fn update_article_image_if_empty(
    conn: &Connection,
    article_id: i64,
    image_url: &str,
    image_source: &str,
) -> AppResult<bool> {
    Ok(articles::update_image_if_empty(
        conn,
        article_id,
        image_url,
        image_source,
    )?)
}

pub fn articles_without_cover(conn: &Connection, limit: usize) -> AppResult<Vec<(i64, String)>> {
    Ok(articles::list_without_cover(conn, limit, 0)?)
}

pub fn cleanup_cache(conn: &mut Connection, days: i64, scope: &str) -> AppResult<(usize, usize)> {
    if scope == "articles" {
        let deleted = articles::cache_cleanup(
            conn,
            articles::CacheCleanupMode::OlderThanDays(days.max(0) as u32),
            now_ms(),
        )?;
        Ok((deleted, 0))
    } else {
        let cleared = articles::cache_cleanup(
            conn,
            articles::CacheCleanupMode::AiOlderThanDays(days.max(0) as u32),
            now_ms(),
        )?;
        Ok((0, cleared))
    }
}

pub fn create_manual_backup(conn: &Connection) -> AppResult<BackupInfo> {
    Ok(app_lib::storage::backup::create_manual_backup(conn)?)
}
