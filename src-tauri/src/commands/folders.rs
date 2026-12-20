//! commands 的 folders / feeds 领域子模块。

use super::{ms_to_rfc3339, subscription_write_back_supported, sync_configured};
use crate::contract::{AiMode, ContentLayout, EntityOrigin, FeedLayoutChoice, FetchPolicy};
use crate::error::{AppError, AppResult};
use crate::ingestion;
use crate::state::AppState;
use crate::storage::{
    now_ms,
    repo::{feeds, folders, outbox, settings, sync_state, tombstones},
    url_norm::normalize_url,
    writer::write_transaction,
};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashMap;
use tauri::State;

/* ============================================================
R2a 前端兼容 DTO（与 src/lib/api.ts、tests/fixtures/row_fixture.json 逐字段对齐）
============================================================ */

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderRow {
    pub id: i64,
    pub name: String,
    pub layout: String,
    pub collapsed: bool,
    pub position: i64,
    pub summary_mode: String,
    pub translate_mode: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedRow {
    pub id: i64,
    pub folder_id: i64,
    pub feed_url: String,
    pub site_url: Option<String>,
    pub title: String,
    pub favicon_url: Option<String>,
    pub layout: String,
    pub origin: String,
    pub fetch_policy: String,
    pub remote_id: Option<i64>,
    pub active: bool,
    pub summary_mode: String,
    pub translate_mode: String,
    pub fetch_failed: bool,
    pub fetch_error: Option<String>,
    pub last_fetched_at: Option<String>,
    pub subscription_state: String,
    pub effective_layout: String,
}

fn project_folder(f: folders::Folder) -> FolderRow {
    FolderRow {
        id: f.id,
        name: f.name,
        layout: f.layout,
        collapsed: f.collapsed,
        position: f.position,
        summary_mode: f.summary_mode,
        translate_mode: f.translate_mode,
    }
}

fn project_feeds(rows: Vec<feeds::Feed>, folder_rows: &[folders::Folder]) -> Vec<FeedRow> {
    let layout_by_folder: HashMap<i64, &str> = folder_rows
        .iter()
        .map(|f| (f.id, f.layout.as_str()))
        .collect();
    rows.into_iter()
        .map(|f| {
            let effective_layout = if f.layout != "inherit" {
                f.layout.clone()
            } else {
                f.folder_id
                    .and_then(|fid| layout_by_folder.get(&fid).copied())
                    .unwrap_or("article")
                    .to_owned()
            };
            FeedRow {
                id: f.id,
                folder_id: f.folder_id.unwrap_or(0),
                feed_url: f.feed_url,
                site_url: f.site_url,
                title: f.title,
                favicon_url: f.favicon_url,
                layout: f.layout,
                origin: f.origin,
                fetch_policy: f.fetch_policy,
                remote_id: f.remote_id,
                active: f.active,
                summary_mode: f.summary_mode,
                translate_mode: f.translate_mode,
                fetch_failed: f.fail_count > 0,
                fetch_error: f.fetch_error,
                last_fetched_at: f.last_fetched_at_ms.map(ms_to_rfc3339),
                subscription_state: if f.active {
                    "active".to_owned()
                } else {
                    "retained".to_owned()
                },
                effective_layout,
            }
        })
        .collect()
}

pub fn list_folder_rows(conn: &Connection) -> AppResult<Vec<FolderRow>> {
    Ok(folders::list(conn)?
        .into_iter()
        .map(project_folder)
        .collect())
}

pub fn list_feed_rows(conn: &Connection) -> AppResult<Vec<FeedRow>> {
    let folder_rows = folders::list(conn)?;
    let feed_rows = feeds::list_active(conn)?;
    Ok(project_feeds(feed_rows, &folder_rows))
}

pub fn list_article_source_rows(conn: &Connection) -> AppResult<Vec<FeedRow>> {
    let folder_rows = folders::list(conn)?;
    let feed_rows = feeds::list_sources(conn)?;
    Ok(project_feeds(feed_rows, &folder_rows))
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
        other => Err(AppError::new(
            "validate",
            format!("无效订阅源布局: {other}"),
        )),
    }
}

fn parse_ai_mode(raw: &str) -> AppResult<AiMode> {
    match raw {
        "inherit" => Ok(AiMode::Inherit),
        "on" => Ok(AiMode::On),
        "off" => Ok(AiMode::Off),
        other => Err(AppError::new("validate", format!("无效 AI 模式: {other}"))),
    }
}

fn parse_fetch_policy(raw: &str) -> AppResult<FetchPolicy> {
    match raw {
        "inherit" => Ok(FetchPolicy::Inherit),
        "remote" => Ok(FetchPolicy::Remote),
        "direct" => Ok(FetchPolicy::Direct),
        other => Err(AppError::new("validate", format!("无效抓取策略: {other}"))),
    }
}

fn explicit_feed_title<'a>(title: &'a str, feed_url: &str) -> Option<&'a str> {
    let trimmed = title.trim();
    if trimmed.is_empty() || trimmed == feed_url.trim() {
        None
    } else {
        Some(trimmed)
    }
}

/* ============================================================
Folders / Feeds
============================================================ */

#[tauri::command]
pub async fn list_folders(state: State<'_, AppState>) -> AppResult<Vec<FolderRow>> {
    crate::state::database_work(state.db.clone(), |conn| list_folder_rows(conn)).await
}

fn create_folder_checked(conn: &Connection, name: &str, layout: &str) -> AppResult<i64> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::new("validate", "分类名称不能为空"));
    }
    let layout = parse_content_layout(layout)?;
    let tx = write_transaction(conn)?;
    if folders::find_by_name(&tx, name)?.is_some() {
        return Err(AppError::new(
            "duplicateFolderName",
            format!("分类「{name}」已存在"),
        ));
    }
    let id = folders::create_with_origin(&tx, name, layout, EntityOrigin::Local, None)?;
    if let Some(ctx) = crate::sync::current_account(&tx)? {
        tombstones::remove(&tx, &ctx.key, "folder", name)?;
    }
    tx.commit()?;
    Ok(id)
}

#[tauri::command]
pub async fn create_folder(
    state: State<'_, AppState>,
    name: String,
    layout: String,
) -> AppResult<i64> {
    crate::state::database_work(state.db.clone(), move |conn| {
        create_folder_checked(conn, &name, &layout)
    })
    .await
}

pub fn record_folder_rename(conn: &Connection, id: i64, new_name: &str) -> AppResult<()> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err(AppError::new("validate", "分类名称不能为空"));
    }
    let tx = write_transaction(conn)?;
    let old = folders::get(&tx, id)?;
    let account = crate::sync::current_account(&tx)?;
    let account_key = account.as_ref().map(|c| c.key.clone()).unwrap_or_default();
    if let Some(old_folder) = old.as_ref().filter(|o| o.name != new_name) {
        tombstones::put(
            &tx,
            &account_key,
            "folder",
            &old_folder.name,
            old_folder.remote_id,
        )?;
        tombstones::remove(&tx, &account_key, "folder", new_name)?;
        if let Some(ctx) = &account {
            for member in folders::members(&tx, id)? {
                match member.remote_id {
                    Some(rid) => {
                        outbox::enqueue_edit(
                            &tx,
                            ctx.generation,
                            &ctx.key,
                            &member.feed_url,
                            rid,
                            None,
                            Some(new_name),
                            Some(&old_folder.name),
                        )?;
                    }
                    None => {
                        outbox::update_pending_subscribe_desired(
                            &tx,
                            &ctx.key,
                            &member.feed_url,
                            None,
                            Some(new_name),
                            Some(&old_folder.name),
                        )?;
                    }
                }
            }
        }
    }
    folders::rename(&tx, id, new_name)?;
    tx.commit()?;
    Ok(())
}

pub fn record_folder_delete(conn: &Connection, id: i64) -> AppResult<()> {
    let tx = write_transaction(conn)?;
    let account = crate::sync::current_account(&tx)?;
    let account_key = account.as_ref().map(|c| c.key.clone()).unwrap_or_default();
    if let Some(folder) = folders::get(&tx, id)? {
        if let Some(ctx) = &account {
            for member in folders::members(&tx, id)? {
                outbox::enqueue_unsubscribe(
                    &tx,
                    ctx.generation,
                    &ctx.key,
                    &member.feed_url,
                    member.remote_id,
                    Some(&folder.name),
                )?;
            }
        }
        folders::delete_folder(&tx, id, &account_key)?;
    }
    tx.commit()?;
    Ok(())
}

#[tauri::command]
pub async fn rename_folder(state: State<'_, AppState>, id: i64, name: String) -> AppResult<()> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::new("validate", "分类名称不能为空"));
    }
    crate::state::database_work(state.db.clone(), move |conn| {
        record_folder_rename(conn, id, &name)
    })
    .await?;
    crate::sync::notify_subscription_outbox_changed(&state.db).await;
    Ok(())
}

#[tauri::command]
pub async fn delete_folder(state: State<'_, AppState>, id: i64) -> AppResult<()> {
    crate::state::database_work(state.db.clone(), move |conn| record_folder_delete(conn, id))
        .await?;
    crate::sync::notify_subscription_outbox_changed(&state.db).await;
    Ok(())
}

#[tauri::command]
pub async fn update_folder_layout(
    state: State<'_, AppState>,
    id: i64,
    layout: String,
) -> AppResult<()> {
    let layout = parse_content_layout(&layout)?;
    crate::state::database_work(state.db.clone(), move |conn| {
        Ok(folders::set_layout(conn, id, layout)?)
    })
    .await
}

#[tauri::command]
pub async fn set_folder_collapsed(
    state: State<'_, AppState>,
    id: i64,
    collapsed: bool,
) -> AppResult<()> {
    crate::state::database_work(state.db.clone(), move |conn| {
        Ok(folders::set_collapsed(conn, id, collapsed)?)
    })
    .await
}

#[tauri::command]
pub async fn list_feeds(state: State<'_, AppState>) -> AppResult<Vec<FeedRow>> {
    crate::state::database_work(state.db.clone(), |conn| list_feed_rows(conn)).await
}

#[tauri::command]
pub async fn list_article_sources(state: State<'_, AppState>) -> AppResult<Vec<FeedRow>> {
    crate::state::database_work(state.db.clone(), |conn| list_article_source_rows(conn)).await
}

#[tauri::command]
pub async fn set_folder_ai_modes(
    state: State<'_, AppState>,
    id: i64,
    summary: Option<String>,
    translate: Option<String>,
) -> AppResult<()> {
    let summary = summary.as_deref().map(parse_ai_mode).transpose()?;
    let translate = translate.as_deref().map(parse_ai_mode).transpose()?;
    crate::state::database_work(state.db.clone(), move |conn| {
        Ok(folders::set_ai_modes_partial(conn, id, summary, translate)?)
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn add_feed(
    state: State<'_, AppState>,
    feed_url: String,
    title: Option<String>,
    folder_id: Option<i64>,
    layout: String,
    summary_mode: Option<String>,
    translate_mode: Option<String>,
    sync_to_backend: bool,
) -> AppResult<FeedRow> {
    let summary_mode = summary_mode
        .as_deref()
        .map(parse_ai_mode)
        .transpose()?
        .unwrap_or(AiMode::Inherit);
    let translate_mode = translate_mode
        .as_deref()
        .map(parse_ai_mode)
        .transpose()?
        .unwrap_or(AiMode::Inherit);
    let fetched = ingestion::conditional_get(&state.http, &feed_url, None, None).await?;
    let (bytes, etag, last_modified) = match fetched {
        ingestion::Fetched::NotModified => {
            return Err(AppError::new("parse", "unexpected 304 on first fetch"))
        }
        ingestion::Fetched::Body {
            bytes,
            etag,
            last_modified,
            ..
        } => (bytes, etag, last_modified),
    };
    let parsed = ingestion::parse_feed(&bytes, &feed_url)?;

    let row = crate::state::database_work(state.db.clone(), move |conn| {
        persist_new_feed(
            conn,
            &feed_url,
            &parsed,
            title.as_deref(),
            etag.as_deref(),
            last_modified.as_deref(),
            folder_id,
            &layout,
            summary_mode,
            translate_mode,
            sync_to_backend,
        )
    })
    .await?;
    if sync_to_backend {
        crate::sync::notify_subscription_outbox_changed(&state.db).await;
    }
    Ok(row)
}

#[allow(clippy::too_many_arguments)]
fn persist_new_feed(
    conn: &Connection,
    feed_url: &str,
    parsed: &ingestion::ParsedFeed,
    title: Option<&str>,
    etag: Option<&str>,
    last_modified: Option<&str>,
    folder_id: Option<i64>,
    layout: &str,
    summary_mode: AiMode,
    translate_mode: AiMode,
    sync_to_backend: bool,
) -> AppResult<FeedRow> {
    let layout_choice = parse_feed_layout(layout)?;
    let tx = write_transaction(conn)?;
    let url_norm = normalize_url(feed_url);
    let existing = feeds::find_by_url_norm(&tx, &url_norm)?;
    if existing.as_ref().is_some_and(|f| f.active) {
        return Err(AppError::new("duplicate", "该订阅地址已存在"));
    }
    let final_title = title
        .filter(|t| !t.trim().is_empty())
        .map(String::from)
        .or_else(|| parsed.title.clone())
        .unwrap_or_else(|| feed_url.to_string());
    let folder_id = match folder_id {
        Some(fid) => {
            if folders::get(&tx, fid)?.is_none() {
                return Err(AppError::new("folder_not_found", "目标分类不存在"));
            }
            fid
        }
        None => folders::ensure_uncategorized(&tx, EntityOrigin::Local)?,
    };

    let account = crate::sync::current_account(&tx)?;
    let account_key = account.as_ref().map(|c| c.key.as_str()).unwrap_or("");
    let user_title = title.map(str::trim).filter(|t| !t.is_empty());

    let feed_id = if let Some(retired) = existing {
        feeds::reactivate_preserving_ai_modes(
            &tx,
            retired.id,
            Some(folder_id),
            &final_title,
            user_title,
            parsed.site_url.as_deref(),
            parsed.icon.as_deref(),
            Some(layout_choice),
            EntityOrigin::Local,
            account_key,
        )?;
        retired.id
    } else {
        let id = feeds::create(
            &tx,
            feeds::NewFeed {
                folder_id: Some(folder_id),
                feed_url,
                site_url: parsed.site_url.as_deref(),
                title: &final_title,
                favicon_url: parsed.icon.as_deref(),
                origin: EntityOrigin::Local,
            },
        )?;
        feeds::patch_feed(
            &tx,
            id,
            &feeds::FeedPatch {
                title_custom: user_title.map(Some),
                layout: Some(layout_choice),
                summary_mode: Some(summary_mode),
                translate_mode: Some(translate_mode),
                ..Default::default()
            },
        )?;
        id
    };

    tombstones::remove(&tx, account_key, "feed", &url_norm)?;
    let fetch_generation = feeds::get(&tx, feed_id)?
        .map(|f| f.fetch_generation)
        .unwrap_or(0);
    let _ = feeds::finish_fetch(
        &tx,
        feed_id,
        fetch_generation,
        now_ms(),
        etag,
        last_modified,
        None,
    )?;
    for a in &parsed.articles {
        crate::sync::reconciler::reconcile_direct_entry(&tx, feed_id, fetch_generation, a)?;
    }

    if sync_to_backend && {
        let protocol = settings::get(&tx, "sync_protocol")?
            .filter(|p| p == "fever" || p == "greader")
            .unwrap_or_else(|| "greader".into());
        subscription_write_back_supported(&protocol)
    } {
        if let Some(ctx) = &account {
            let folder_label = folders::get(&tx, folder_id)?.map(|f| f.name);
            let desired_title = explicit_feed_title(&final_title, feed_url);
            outbox::enqueue_subscribe(
                &tx,
                ctx.generation,
                &ctx.key,
                feed_url,
                desired_title,
                folder_label.as_deref(),
            )?;
        }
    }
    tx.commit()?;
    let row = list_feed_rows(conn)?
        .into_iter()
        .find(|f| f.id == feed_id)
        .ok_or_else(|| AppError::internal("feed row vanished after insert"))?;
    Ok(row)
}

pub fn record_feed_deletion(conn: &Connection, id: i64) -> AppResult<Option<(i64, String, i64)>> {
    let tx = write_transaction(conn)?;
    let sync_ok = sync_configured(&tx)?;
    let generation = sync_state::sync_generation(&tx)?;
    let account = crate::sync::current_account(&tx)?;
    let account_key = account.as_ref().map(|c| c.key.clone()).unwrap_or_default();
    let feed = feeds::get(&tx, id)?.ok_or_else(|| AppError::not_found("订阅源不存在"))?;
    let folder_label = match feed.folder_id {
        Some(fid) => folders::get(&tx, fid)?.map(|f| f.name),
        None => None,
    };
    if let Some(ctx) = &account {
        outbox::enqueue_unsubscribe(
            &tx,
            ctx.generation,
            &ctx.key,
            &feed.feed_url,
            feed.remote_id,
            folder_label.as_deref(),
        )?;
    }
    feeds::retire_or_delete_feed(&tx, id, &account_key)?;
    tx.commit()?;
    Ok(if sync_ok {
        feed.remote_id.map(|rid| (rid, feed.feed_url, generation))
    } else {
        None
    })
}

#[tauri::command]
pub async fn delete_feed(state: State<'_, AppState>, id: i64) -> AppResult<()> {
    let unsubscribe =
        crate::state::database_work(state.db.clone(), move |conn| record_feed_deletion(conn, id))
            .await?;
    if unsubscribe.is_some() {
        crate::sync::try_push_subscription_outbox(&state.db, &state.http).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn update_feed_layout(
    state: State<'_, AppState>,
    id: i64,
    layout: String,
) -> AppResult<()> {
    let layout = parse_feed_layout(&layout)?;
    crate::state::database_work(state.db.clone(), move |conn| {
        Ok(feeds::set_layout(conn, id, layout)?)
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn update_feed(
    state: State<'_, AppState>,
    id: i64,
    title: Option<String>,
    folder_id: Option<i64>,
    layout: Option<String>,
    fetch_policy: Option<String>,
    summary_mode: Option<String>,
    translate_mode: Option<String>,
) -> AppResult<()> {
    let title = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let fetch_policy = fetch_policy
        .as_deref()
        .map(parse_fetch_policy)
        .transpose()?;
    let summary_mode = summary_mode.as_deref().map(parse_ai_mode).transpose()?;
    let translate_mode = translate_mode.as_deref().map(parse_ai_mode).transpose()?;

    let push = crate::state::database_work(state.db.clone(), move |conn| {
        record_feed_edit(
            conn,
            id,
            title.as_deref(),
            folder_id,
            layout.as_deref(),
            fetch_policy,
            summary_mode,
            translate_mode,
        )
    })
    .await?;
    if push.is_some() {
        crate::sync::try_push_subscription_outbox(&state.db, &state.http).await;
    }
    Ok(())
}

pub type FeedEditPush = (i64, Option<String>, Option<String>, i64);

#[allow(clippy::too_many_arguments)]
pub fn record_feed_edit(
    conn: &Connection,
    id: i64,
    title: Option<&str>,
    folder_id: Option<i64>,
    layout: Option<&str>,
    fetch_policy: Option<FetchPolicy>,
    summary_mode: Option<AiMode>,
    translate_mode: Option<AiMode>,
) -> AppResult<Option<FeedEditPush>> {
    let layout_choice = layout.map(parse_feed_layout).transpose()?;
    let tx = write_transaction(conn)?;
    let account = crate::sync::current_account(&tx)?;
    if let Some(fid) = folder_id {
        if folders::get(&tx, fid)?.is_none() {
            return Err(AppError::new("validate", "目标分类不存在"));
        }
    }
    let new_title = title.map(str::trim).filter(|t| !t.is_empty());
    let existing = feeds::get(&tx, id)?.ok_or_else(|| AppError::not_found("订阅源不存在"))?;
    let new_folder_label = match folder_id {
        Some(fid) => folders::get(&tx, fid)?.map(|f| f.name),
        None => None,
    };
    let prev_folder_label = if folder_id.is_some() {
        match existing.folder_id {
            Some(fid) => folders::get(&tx, fid)?.map(|f| f.name),
            None => None,
        }
    } else {
        None
    };
    let moved =
        folder_id.is_some() && new_folder_label.is_some() && new_folder_label != prev_folder_label;
    let desired_folder = if moved {
        new_folder_label.as_deref()
    } else {
        None
    };
    let old_label = if moved {
        prev_folder_label.as_deref()
    } else {
        None
    };
    let changed = new_title.is_some() || moved;

    feeds::patch_feed(
        &tx,
        id,
        &feeds::FeedPatch {
            folder_id: folder_id.map(Some),
            title_custom: new_title.map(Some),
            layout: layout_choice,
            fetch_policy,
            summary_mode,
            translate_mode,
            ..Default::default()
        },
    )?;

    if changed {
        if let Some(ctx) = &account {
            match existing.remote_id {
                Some(rid) => {
                    outbox::enqueue_edit(
                        &tx,
                        ctx.generation,
                        &ctx.key,
                        &existing.feed_url,
                        rid,
                        new_title,
                        desired_folder,
                        old_label,
                    )?;
                }
                None => {
                    outbox::update_pending_subscribe_desired(
                        &tx,
                        &ctx.key,
                        &existing.feed_url,
                        new_title,
                        desired_folder,
                        old_label,
                    )?;
                }
            }
        }
    }
    tx.commit()?;

    if !changed {
        return Ok(None);
    }
    match (account, existing.remote_id) {
        (Some(ctx), Some(rid)) => Ok(Some((
            rid,
            new_title.map(str::to_string),
            new_folder_label,
            ctx.generation,
        ))),
        _ => Ok(None),
    }
}

#[tauri::command]
pub async fn set_feed_ai_modes(
    state: State<'_, AppState>,
    id: i64,
    summary_mode: Option<String>,
    translate_mode: Option<String>,
) -> AppResult<()> {
    let summary_mode = summary_mode.as_deref().map(parse_ai_mode).transpose()?;
    let translate_mode = translate_mode.as_deref().map(parse_ai_mode).transpose()?;
    if summary_mode.is_none() && translate_mode.is_none() {
        return Err(AppError::new(
            "validate",
            "至少给出一个要更新的 AI 开关模式",
        ));
    }
    crate::state::database_work(state.db.clone(), move |conn| {
        Ok(feeds::patch_feed(
            conn,
            id,
            &feeds::FeedPatch {
                summary_mode,
                translate_mode,
                ..Default::default()
            },
        )?)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{DisplayOrigin, PublishedAtSource};
    use crate::storage::repo::articles;

    fn test_conn() -> Connection {
        crate::storage::open_in_memory().unwrap()
    }

    #[test]
    fn create_folder_rejects_duplicate_name() {
        let conn = test_conn();
        let first = create_folder_checked(&conn, "技术", "article").unwrap();
        let err = create_folder_checked(&conn, "技术", "podcast").unwrap_err();
        assert_eq!(err.code, "duplicateFolderName");
        assert_eq!(
            folders::find_by_name(&conn, "技术").unwrap().map(|f| f.id),
            Some(first)
        );
        let total: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM folders WHERE name = '技术'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(total, 1);
        let layout: String = conn
            .query_row("SELECT layout FROM folders WHERE id = ?1", [first], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(layout, "article");
    }

    #[test]
    fn create_folder_trims_name_and_rejects_whitespace_variant_duplicate() {
        let conn = test_conn();
        let first = create_folder_checked(&conn, "  技术  ", "article").unwrap();
        let stored: String = conn
            .query_row("SELECT name FROM folders WHERE id = ?1", [first], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stored, "技术");
        let err = create_folder_checked(&conn, "技术 ", "podcast").unwrap_err();
        assert_eq!(err.code, "duplicateFolderName");
        let blank = create_folder_checked(&conn, "   ", "article").unwrap_err();
        assert_eq!(blank.code, "validate");
        let total: i64 = conn
            .query_row("SELECT COUNT(*) FROM folders", [], |r| r.get(0))
            .unwrap();
        assert_eq!(total, 1);
    }

    fn minimal_parsed() -> ingestion::ParsedFeed {
        ingestion::parse_feed(
            br#"<?xml version="1.0"?><rss version="2.0"><channel><title>T</title>
<item><title>a</title><link>https://e.example/1</link><guid>g1</guid></item>
</channel></rss>"#,
            "https://f.example/rss",
        )
        .unwrap()
    }

    #[test]
    fn republishing_a_url_clears_its_tombstone() {
        let conn = test_conn();
        let norm = normalize_url("https://f.example/rss");
        tombstones::put(&conn, "", "feed", &norm, None).unwrap();
        assert!(tombstones::contains(&conn, "", "feed", &norm).unwrap());

        let parsed = minimal_parsed();
        let row = persist_new_feed(
            &conn,
            "https://f.example/rss",
            &parsed,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::On,
            AiMode::Off,
            false,
        )
        .unwrap();
        assert_eq!(row.feed_url, "https://f.example/rss");
        assert!(!tombstones::contains(&conn, "", "feed", &norm).unwrap());
    }

    #[test]
    fn add_feed_with_missing_folder_id_is_rejected() {
        let conn = test_conn();
        let parsed = minimal_parsed();
        let err = persist_new_feed(
            &conn,
            "https://f.example/rss",
            &parsed,
            None,
            None,
            None,
            Some(999),
            "inherit",
            AiMode::On,
            AiMode::Off,
            false,
        )
        .unwrap_err();
        assert_eq!(err.code, "folder_not_found");
        assert!(!err.message.contains("FOREIGN KEY"));
        let feeds_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM feeds", [], |r| r.get(0))
            .unwrap();
        assert_eq!(feeds_count, 0);
    }

    #[test]
    fn add_feed_folder_validation_keeps_valid_paths() {
        let conn = test_conn();
        let parsed = minimal_parsed();
        let row = persist_new_feed(
            &conn,
            "https://a.example/rss",
            &parsed,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::Off,
            AiMode::Off,
            false,
        )
        .unwrap();
        let folder = list_folder_rows(&conn)
            .unwrap()
            .into_iter()
            .find(|f| f.id == row.folder_id)
            .expect("兜底目录必须存在");
        assert_eq!(folder.name, "未分类");

        let fid = folders::create(&conn, "技术", ContentLayout::Article).unwrap();
        let row2 = persist_new_feed(
            &conn,
            "https://b.example/rss",
            &parsed,
            None,
            None,
            None,
            Some(fid),
            "inherit",
            AiMode::Off,
            AiMode::Off,
            false,
        )
        .unwrap();
        assert_eq!(row2.folder_id, fid);
    }

    #[test]
    fn duplicate_url_is_rejected() {
        let conn = test_conn();
        let parsed = minimal_parsed();
        persist_new_feed(
            &conn,
            "https://f.example/rss",
            &parsed,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::On,
            AiMode::Off,
            false,
        )
        .unwrap();
        let err = persist_new_feed(
            &conn,
            "https://f.example/rss",
            &parsed,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::On,
            AiMode::Off,
            false,
        )
        .unwrap_err();
        assert_eq!(err.code, "duplicate");
    }

    #[test]
    fn dressed_up_duplicate_url_is_rejected() {
        let conn = test_conn();
        let parsed = minimal_parsed();
        persist_new_feed(
            &conn,
            "https://f.example/rss",
            &parsed,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::On,
            AiMode::Off,
            false,
        )
        .unwrap();

        for variant in [
            "https://f.example/rss?utm_source=newsletter",
            "http://f.example/rss",
            "https://www.f.example/rss",
            "https://f.example/rss/",
        ] {
            let err = persist_new_feed(
                &conn,
                variant,
                &parsed,
                None,
                None,
                None,
                None,
                "inherit",
                AiMode::On,
                AiMode::Off,
                false,
            )
            .unwrap_err();
            assert_eq!(err.code, "duplicate", "变体 {variant} 必须被判重");
        }
    }

    #[test]
    fn persist_new_feed_midway_failure_rolls_back_everything() {
        let conn = test_conn();
        conn.execute_batch(
            "CREATE TRIGGER test_fail_second_article BEFORE INSERT ON articles
             WHEN NEW.source_guid = 'boom' BEGIN
                 SELECT RAISE(ABORT, 'simulated midway failure');
             END;",
        )
        .unwrap();
        let norm = normalize_url("https://f.example/rss");
        tombstones::put(&conn, "", "feed", &norm, None).unwrap();

        let mut parsed = minimal_parsed();
        parsed.push_article(crate::sync::providers::DirectEntry {
            source_guid: Some("boom".into()),
            url: Some("https://e.example/boom".into()),
            alternate_urls: Vec::new(),
            title: "boom".into(),
            author: None,
            summary: None,
            content_html: None,
            body_text: String::new(),
            image_url: None,
            image_source: "rss".into(),
            images: Vec::new(),
            enclosure_url: None,
            enclosure_mime: None,
            duration_sec: None,
            published_at_ms: 1_735_689_600_000,
            published_at_source: PublishedAtSource::Feed,
            fetched_at_ms: 1_735_689_600_000,
        });

        let err = persist_new_feed(
            &conn,
            "https://f.example/rss",
            &parsed,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::On,
            AiMode::Off,
            false,
        )
        .unwrap_err();
        assert!(err.message.contains("simulated midway failure"));

        let feeds_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM feeds", [], |r| r.get(0))
            .unwrap();
        assert_eq!(feeds_count, 0);
        let articles_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM articles", [], |r| r.get(0))
            .unwrap();
        assert_eq!(articles_count, 0);
        assert!(tombstones::contains(&conn, "", "feed", &norm).unwrap());
        let queued: i64 = conn
            .query_row("SELECT COUNT(*) FROM sync_queue", [], |r| r.get(0))
            .unwrap();
        assert_eq!(queued, 0);
    }

    fn corrupt_sync_credentials(conn: &Connection) {
        settings::set(conn, "greader_endpoint", "https://example.com").unwrap();
        settings::set(conn, "greader_username", "u").unwrap();
        settings::set(conn, "greader_password", "pw").unwrap();
        conn.execute(
            "UPDATE settings SET value = 'dpapi:@@corrupt@@' WHERE key = 'greader_password'",
            [],
        )
        .unwrap();
        assert!(crate::sync::read_credentials(conn).is_err());
    }

    fn seed_feed_with_article(conn: &Connection) -> (i64, i64) {
        let folder = folders::create(conn, "分类", ContentLayout::Article).unwrap();
        let feed = feeds::create(
            conn,
            feeds::NewFeed {
                folder_id: Some(folder),
                feed_url: "https://r2.example/feed.xml",
                site_url: None,
                title: "旧标题",
                favicon_url: None,
                origin: EntityOrigin::Local,
            },
        )
        .unwrap();
        let now = now_ms();
        let aid = articles::insert(
            conn,
            &articles::NewArticle {
                feed_id: feed,
                source_guid: Some("r2-a1"),
                remote_id: None,
                remote_origin_feed_id: None,
                first_source: "direct",
                url: Some("https://r2.example/a1"),
                title: "A",
                author: None,
                summary: None,
                image_url: None,
                image_source: "rss",
                enclosure_url: None,
                enclosure_mime: None,
                duration_sec: None,
                published_at_ms: now,
                published_at_source: PublishedAtSource::Feed,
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
        let f = feeds::get(conn, feed).unwrap().unwrap();
        assert!(feeds::bind_remote(conn, feed, Some(10), f.lifecycle_version).unwrap());
        (feed, aid)
    }

    #[test]
    fn record_feed_deletion_fails_before_local_side_effects_on_corrupt_credentials() {
        let conn = test_conn();
        let (feed, aid) = seed_feed_with_article(&conn);
        corrupt_sync_credentials(&conn);

        let err = record_feed_deletion(&conn, feed).expect_err("坏密文必须让删除整体失败");
        assert!(err.code == "credentialCorrupt" || err.code == "credentialDecrypt");

        let feed_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM feeds WHERE id = ?1", [feed], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(feed_left, 1);
        let art_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM articles WHERE id = ?1", [aid], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(art_left, 1);
        let ts_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM tombstones", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ts_count, 0);
    }

    #[test]
    fn record_feed_edit_fails_before_local_side_effects_on_corrupt_credentials() {
        let conn = test_conn();
        let (feed, _aid) = seed_feed_with_article(&conn);
        let other = folders::create(&conn, "另一个分类", ContentLayout::Social).unwrap();
        corrupt_sync_credentials(&conn);

        let err = record_feed_edit(
            &conn,
            feed,
            Some("新标题"),
            Some(other),
            Some("social"),
            None,
            Some(AiMode::On),
            Some(AiMode::On),
        )
        .expect_err("坏密文必须让编辑整体失败");
        assert!(err.code == "credentialCorrupt" || err.code == "credentialDecrypt");

        let row = list_feed_rows(&conn)
            .unwrap()
            .into_iter()
            .find(|f| f.id == feed)
            .expect("订阅应仍在");
        assert_eq!(row.title, "旧标题");
        assert_eq!(row.layout, "inherit");
        assert_eq!(
            (row.summary_mode.as_str(), row.translate_mode.as_str()),
            ("inherit", "inherit")
        );
        assert_ne!(row.folder_id, other);
    }

    #[test]
    fn record_feed_edit_rejects_remote_fetch_policy_on_unbound_local_feed() {
        let conn = test_conn();
        let folder = folders::create(&conn, "本地分类", ContentLayout::Article).unwrap();
        let feed = feeds::create(
            &conn,
            feeds::NewFeed {
                folder_id: Some(folder),
                feed_url: "https://unbound-local.example/feed.xml",
                site_url: None,
                title: "未绑定本地源",
                favicon_url: None,
                origin: EntityOrigin::Local,
            },
        )
        .unwrap();
        let err = record_feed_edit(
            &conn,
            feed,
            None,
            None,
            None,
            Some(FetchPolicy::Remote),
            None,
            None,
        )
        .expect_err("未绑定远端 ID 的本地源不得选择 remote 抓取策略");
        assert_eq!(err.code, "validate");

        record_feed_edit(
            &conn,
            feed,
            None,
            None,
            None,
            Some(FetchPolicy::Direct),
            None,
            None,
        )
        .unwrap();
        let row = list_feed_rows(&conn)
            .unwrap()
            .into_iter()
            .find(|f| f.id == feed)
            .unwrap();
        assert_eq!(row.fetch_policy, "direct");
        assert_eq!(row.origin, "local");
        assert_eq!(row.remote_id, None);

        let raw_feed = feeds::get(&conn, feed).unwrap().unwrap();
        assert!(feeds::bind_remote(&conn, feed, Some(42), raw_feed.lifecycle_version).unwrap());
        record_feed_edit(
            &conn,
            feed,
            None,
            None,
            None,
            Some(FetchPolicy::Remote),
            None,
            None,
        )
        .unwrap();
        let bound_row = list_feed_rows(&conn)
            .unwrap()
            .into_iter()
            .find(|f| f.id == feed)
            .unwrap();
        assert_eq!(bound_row.fetch_policy, "remote");
        assert_eq!(bound_row.remote_id, Some(42));
    }

    #[test]
    fn persist_new_feed_keeps_inherit_default_and_explicit_modes() {
        let conn = test_conn();
        let parsed = minimal_parsed();
        let row = persist_new_feed(
            &conn,
            "https://f.example/rss",
            &parsed,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::Inherit,
            AiMode::Inherit,
            false,
        )
        .unwrap();
        assert_eq!(
            (row.summary_mode.as_str(), row.translate_mode.as_str()),
            ("inherit", "inherit")
        );

        let explicit = persist_new_feed(
            &conn,
            "https://explicit.example/rss",
            &parsed,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::On,
            AiMode::Off,
            false,
        )
        .unwrap();
        let stored = list_feed_rows(&conn)
            .unwrap()
            .into_iter()
            .find(|row| row.id == explicit.id)
            .unwrap();
        assert_eq!(
            (stored.summary_mode.as_str(), stored.translate_mode.as_str()),
            ("on", "off")
        );
    }

    #[test]
    fn manual_readd_of_retained_source_preserves_all_ai_mode_pairs() {
        let mut failures = Vec::new();
        for summary in ["inherit", "on", "off"] {
            for translate in ["inherit", "on", "off"] {
                let conn = test_conn();
                let folder = folders::create(&conn, "手动重添", ContentLayout::Article).unwrap();
                let id = feeds::create(
                    &conn,
                    feeds::NewFeed {
                        folder_id: Some(folder),
                        feed_url: "https://manual-retained.example/rss",
                        site_url: None,
                        title: "原标题",
                        favicon_url: None,
                        origin: EntityOrigin::Local,
                    },
                )
                .unwrap();
                feeds::set_ai_modes(
                    &conn,
                    id,
                    parse_ai_mode(summary).unwrap(),
                    parse_ai_mode(translate).unwrap(),
                )
                .unwrap();
                let now = now_ms();
                conn.execute(
                    "INSERT INTO articles(feed_id,source_guid,title,title_norm,is_starred,published_at_ms,published_at_source,fetched_at_ms,first_seen_at_ms)
                     VALUES(?1,'star-keep','S','s',1,?2,'feed',?2,?2)",
                    rusqlite::params![id, now],
                )
                .unwrap();
                feeds::retire_or_delete_feed(&conn, id, "").unwrap();

                let restored = persist_new_feed(
                    &conn,
                    "https://manual-retained.example/rss",
                    &minimal_parsed(),
                    None,
                    None,
                    None,
                    Some(folder),
                    "inherit",
                    AiMode::Inherit,
                    AiMode::Inherit,
                    false,
                )
                .unwrap();

                assert_eq!(restored.id, id, "手动重添必须复活原源身份");
                let actual = (restored.summary_mode, restored.translate_mode);
                let expected = (summary.to_string(), translate.to_string());
                if actual != expected {
                    failures.push(format!("{summary}/{translate}: {actual:?} != {expected:?}"));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "手动重添 mode 组合失败: {}",
            failures.join("; ")
        );
    }

    #[test]
    fn persist_new_feed_fever_never_enqueues_subscription_outbox() {
        let conn = test_conn();
        settings::set(
            &conn,
            "greader_endpoint",
            "http://127.0.0.1:1/api/greader.php",
        )
        .unwrap();
        settings::set(&conn, "greader_username", "t").unwrap();
        settings::set(&conn, "greader_password", "pw").unwrap();
        settings::set(&conn, "sync_protocol", "fever").unwrap();

        let parsed = minimal_parsed();
        persist_new_feed(
            &conn,
            "https://f.example/fever.xml",
            &parsed,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::Inherit,
            AiMode::Inherit,
            true,
        )
        .unwrap();
        assert!(outbox::pending_all(&conn).unwrap().is_empty());

        settings::set(&conn, "sync_protocol", "greader").unwrap();
        let parsed_control = ingestion::parse_feed(
            br#"<?xml version="1.0"?><rss version="2.0"><channel><title>T2</title>
<item><title>b</title><link>https://e.example/2</link><guid>g2</guid></item>
</channel></rss>"#,
            "https://f.example/greader.xml",
        )
        .unwrap();
        persist_new_feed(
            &conn,
            "https://f.example/greader.xml",
            &parsed_control,
            None,
            None,
            None,
            None,
            "inherit",
            AiMode::Inherit,
            AiMode::Inherit,
            true,
        )
        .unwrap();
        assert_eq!(outbox::pending_all(&conn).unwrap().len(), 1);
    }

    #[test]
    fn record_feed_edit_writes_explicit_modes_without_touching_other_fields() {
        let conn = test_conn();
        let (feed, _aid) = seed_feed_with_article(&conn);
        let push = record_feed_edit(
            &conn,
            feed,
            None,
            None,
            None,
            None,
            Some(AiMode::Off),
            Some(AiMode::Inherit),
        )
        .unwrap();
        assert!(push.is_none());
        let row = list_feed_rows(&conn)
            .unwrap()
            .into_iter()
            .find(|f| f.id == feed)
            .unwrap();
        assert_eq!(
            (row.summary_mode.as_str(), row.translate_mode.as_str()),
            ("off", "inherit")
        );
        assert_eq!(row.title, "旧标题");
    }
}
