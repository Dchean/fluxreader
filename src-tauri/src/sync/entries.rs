//! sync 的 entries 子模块（TASK-045 从 sync.rs 按既有章节拆分）。

use super::*;
use crate::contract::PublishedAtSource;
use crate::error::{AppError, AppResult};
use crate::greader::{self, ItemContent};
use crate::storage::{
    now_ms,
    repo::{
        articles,
        contents::{self, ContentInput},
        feeds, sync_state,
    },
};
use crate::sync::providers::{CanonicalRemoteEntry, RemoteState as ProviderRemoteState};
use crate::sync::reconciler::reconcile_remote_entry;
use rusqlite::{Connection, OptionalExtension};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Shared admission for Content and State. A source import/tombstone failure is
/// not a trustworthy partial source map. Recheck this at state commit as well.
pub(super) async fn pull_admitted(
    database: &Arc<Mutex<Connection>>,
    session: &SyncSession,
    report: &mut SyncReport,
) -> AppResult<bool> {
    let generation = session.generation;
    let mut owned_report = std::mem::take(report);
    let (returned_report, result) = crate::state::database_work(database.clone(), move |conn| {
        let result = pull_admitted_generation(conn, generation, &mut owned_report);
        Ok((owned_report, result))
    })
    .await?;
    *report = returned_report;
    result
}

pub(super) fn pull_admitted_generation(
    conn: &Connection,
    generation: i64,
    report: &mut SyncReport,
) -> AppResult<bool> {
    SyncSession::ensure_generation(conn, generation)?;
    let Some(account) = super::current_account(conn)? else {
        return Err(crate::error::AppError::new(
            "notConnected",
            "缺少同步账号身份",
        ));
    };
    if sync_state::is_binding_incomplete(conn, &account.key)? {
        report.binding_incomplete = true;
        report.pull_admission_blocked = true;
        report.errors.push(
            "持久绑定不完整标记存在：先完成 feeds 阶段绑定，本轮不请求条目或权威集合/不推进游标"
                .into(),
        );
        return Ok(false);
    }
    let unbound = feeds::unbound_remote_feeds(conn)?;
    if !unbound.is_empty() {
        report.binding_incomplete = true;
        report.pull_admission_blocked = true;
        report.errors.push(format!(
            "存在 {} 个 origin='remote' 源仍缺 remote_id，本轮不请求条目或权威集合（游标保留）",
            unbound.len(),
        ));
        return Ok(false);
    }
    Ok(feeds::has_remote_feed_binding(conn)?)
}

/// Move this round's unique merge state onto the DB worker without copying the
/// complete identity map for every page. Business failures restore partial
/// progress before the caller decides whether to rebuild or stop. Outer errors
/// (worker panic/cancellation or stale generation) MUST terminate the round:
/// the temporary Default map is never a valid replacement snapshot.
type PullWorkResult<T> = AppResult<AppResult<T>>;

/// Row-level pull failures remain soft unless the original session became
/// stale while waiting. A late stale must retain partial maps/report ownership
/// but still terminate the round; it cannot become a generic "replay later"
/// report error.
pub(super) fn record_pull_apply_failure(
    error: AppError,
    report: &mut SyncReport,
    message: impl FnOnce(&AppError) -> String,
) -> AppResult<()> {
    if error.code == "staleSession" {
        Err(error)
    } else {
        report.errors.push(message(&error));
        Ok(())
    }
}

pub(super) async fn pull_database_work<T: Send + 'static>(
    database: &std::sync::Arc<tokio::sync::Mutex<Connection>>,
    generation: i64,
    maps: &mut sync_state::SyncMatchMaps,
    report: &mut SyncReport,
    work: impl FnOnce(&mut Connection, &mut sync_state::SyncMatchMaps, &mut SyncReport) -> AppResult<T>
        + Send
        + 'static,
) -> PullWorkResult<T> {
    let mut owned_maps = std::mem::take(maps);
    let mut owned_report = std::mem::take(report);
    let (returned_maps, returned_report, result) =
        crate::state::database_work(database.clone(), move |conn| {
            let result = SyncSession::ensure_generation(conn, generation)
                .map(|()| work(conn, &mut owned_maps, &mut owned_report));
            Ok((owned_maps, owned_report, result))
        })
        .await?;
    *maps = returned_maps;
    *report = returned_report;
    // Admission can wait behind a session switch after the entry check. Return
    // the owned progress first, then promote that late stale to a round failure.
    match result? {
        Err(error) if error.code == "staleSession" => Err(error),
        business_result => Ok(business_result),
    }
}

#[cfg(test)]
mod blocking_pull_tests {
    use super::*;
    use crate::storage::writer::{write_transaction, writer_guard};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct FileDatabase(PathBuf);

    impl FileDatabase {
        fn new() -> Self {
            let root = std::env::var_os("FLUXREADER_TEST_ROOT")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            let dir = root.join(format!(
                "fluxreader-pull-worker-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn open(&self) -> Connection {
            let conn = Connection::open(self.0.join("main.db")).unwrap();
            conn.busy_timeout(Duration::ZERO).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.pragma_update(None, "foreign_keys", true).unwrap();
            conn
        }
    }

    impl Drop for FileDatabase {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).expect("all test connections must be closed");
        }
    }

    fn database() -> Arc<Mutex<Connection>> {
        Arc::new(Mutex::new(crate::storage::open_in_memory().unwrap()))
    }

    #[tokio::test]
    async fn business_failure_returns_original_map_and_partial_report_before_handling_error() {
        let db = database();
        let mut maps = sync_state::SyncMatchMaps::default();
        maps.id_to_mf_id.insert(17, Some(71));
        let mut report = SyncReport {
            pulled_entries: 4,
            ..Default::default()
        };
        let result = pull_database_work(&db, 0, &mut maps, &mut report, |conn, maps, report| {
            maps.id_to_mf_id.insert(18, Some(81));
            report.pulled_entries += 1;
            conn.execute("INSERT INTO unavailable_table VALUES(1)", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(result.unwrap_err().code, "db");
        assert_eq!(maps.id_to_mf_id.get(&17), Some(&Some(71)));
        assert_eq!(maps.id_to_mf_id.get(&18), Some(&Some(81)));
        assert_eq!(report.pulled_entries, 5);
    }

    #[tokio::test]
    async fn stale_generation_does_not_run_work_and_keeps_captured_map() {
        let db = database();
        let mut maps = sync_state::SyncMatchMaps::default();
        maps.source_versions.insert(7, 3);
        let mut report = SyncReport::default();
        let result =
            pull_database_work(&db, 1, &mut maps, &mut report, |_, _, _| -> AppResult<()> {
                panic!("stale callback must not run");
            })
            .await;
        assert_eq!(result.unwrap_err().code, "staleSession");
        assert_eq!(maps.source_versions.get(&7), Some(&3));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stale_after_writer_wait_returns_partial_map_and_terminates_round() {
        let files = FileDatabase::new();
        let main = crate::storage::open(&files.0.join("main.db")).unwrap();
        let concurrent = files.open();
        let generation = sync_state::sync_generation(&main).unwrap();
        let database = Arc::new(Mutex::new(main));

        let (held_tx, held_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            let tx = write_transaction(&concurrent).unwrap();
            assert_eq!(
                sync_state::bump_sync_generation(&tx).unwrap(),
                generation + 1
            );
            held_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            tx.commit().unwrap();
        });
        held_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let (entered_tx, entered_rx) = mpsc::channel();
        let waiting = tokio::spawn({
            let database = database.clone();
            async move {
                let mut maps = sync_state::SyncMatchMaps::default();
                let mut report = SyncReport::default();
                let result = pull_database_work(
                    &database,
                    generation,
                    &mut maps,
                    &mut report,
                    move |conn, maps, report| -> AppResult<()> {
                        maps.source_versions.insert(7, 1);
                        report.pulled_entries = 3;
                        entered_tx.send(()).unwrap();
                        let _writer = writer_guard(conn)?;
                        SyncSession::ensure_generation(conn, generation)?;
                        panic!("stale callback must not reach business work");
                    },
                )
                .await;
                (result, maps, report)
            }
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(2)))
                .await
                .unwrap()
                .unwrap()
        })
        .await
        .unwrap();
        release_tx.send(()).unwrap();
        writer.join().unwrap();

        let (result, maps, report) = tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.unwrap_err().code, "staleSession");
        assert_eq!(maps.source_versions.get(&7), Some(&1));
        assert_eq!(report.pulled_entries, 3);
    }

    #[test]
    fn record_pull_apply_failure_keeps_non_stale_row_errors_soft() {
        let mut report = SyncReport::default();
        record_pull_apply_failure(
            AppError::new("db", "injected row failure"),
            &mut report,
            |error| format!("row: {error}"),
        )
        .unwrap();
        assert_eq!(report.errors, vec!["row: [db] injected row failure"]);
    }

    #[tokio::test]
    async fn worker_panic_is_outer_error_and_cannot_be_a_soft_page_failure() {
        let db = database();
        let mut maps = sync_state::SyncMatchMaps::default();
        let mut report = SyncReport::default();
        let result = pull_database_work::<()>(&db, 0, &mut maps, &mut report, |conn, _, _| {
            let tx = write_transaction(conn)?;
            tx.execute(
                "INSERT INTO settings(key,value,updated_at_ms) VALUES('panic_page','must rollback',1)",
                [],
            )?;
            panic!("injected blocking worker panic");
        })
        .await;
        // Call sites use .await? before their soft-page-error match. A panic
        // therefore leaves the pull immediately, never consuming Default maps.
        assert_eq!(result.unwrap_err().code, "internal");
        assert_eq!(
            crate::storage::repo::settings::get(&*db.lock().await, "panic_page").unwrap(),
            None
        );
    }
}

/// Only cold bindings that a state read or pending local action actually needs
/// are sent to Content. The State lane never waits for their body/origin proof.
pub(super) fn collect_unverified_state_ids(
    conn: &Connection,
    maps: &sync_state::SyncMatchMaps,
    authority: &AuthoritySnapshot,
    report: &mut SyncReport,
) -> AppResult<()> {
    let unread: Option<std::collections::HashSet<_>> = authority
        .unread
        .as_ref()
        .map(|ids| ids.iter().copied().collect());
    let starred: Option<std::collections::HashSet<_>> = authority
        .starred
        .as_ref()
        .map(|ids| ids.iter().copied().collect());
    for (remote_id, aid) in &maps.mf_id_to_article {
        if maps.verified_remote_ids.contains(remote_id)
            || !maps.article_source_is_current(conn, *aid)?
        {
            continue;
        }
        let (read, star): (bool, bool) = conn.query_row(
            "SELECT is_read,is_starred FROM articles WHERE id=?1",
            [aid],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if maps.pending_ids.contains(aid)
            || unread
                .as_ref()
                .is_some_and(|ids| read == ids.contains(remote_id))
            || starred
                .as_ref()
                .is_some_and(|ids| star != ids.contains(remote_id))
        {
            report.unverified_state_ids.insert(*remote_id);
        }
    }
    Ok(())
}

/// 从 ItemContent 提取远端 feed 数字 id（origin.stream_id = feed/42）。
fn item_feed_id(e: &ItemContent) -> Option<i64> {
    e.origin
        .as_ref()
        .and_then(|o| greader::parse_feed_numeric_id(&o.stream_id))
}

fn feed_ids_compatible(local: Option<i64>, observed: Option<i64>) -> bool {
    match (local, observed) {
        (Some(local), Some(observed)) => local == observed,
        _ => true,
    }
}

/// A known exact entry with compatible/unknown local feed already has a merge
/// destination. Do not classify it as a new source merely because feed_mf_to_id
/// lacks its origin: that redundant discovery can invalidate its fresh proof.
/// This only decides discovery; the commit path still rechecks the live source
/// token and current feed compatibility before accepting content or provenance.
pub(super) fn entry_unbound_feed(e: &ItemContent, maps: &sync_state::SyncMatchMaps) -> Option<i64> {
    let remote_feed = item_feed_id(e)?;
    if maps.feed_mf_to_id.contains_key(&remote_feed)
        || maps.excluded_feed_ids.contains(&remote_feed)
    {
        return None;
    }
    let exact_local_feed = item_numeric_id(e)
        .and_then(|id| maps.mf_id_to_article.get(&id))
        .and_then(|aid| maps.id_to_feed_mf.get(aid));
    if exact_local_feed.is_some_and(|local| feed_ids_compatible(*local, Some(remote_feed))) {
        return None;
    }
    Some(remote_feed)
}

/// 从 ItemContent 提取条目十进制 id。解析规则在 `greader::parse_item_id`
/// 单点（协议形状：长格式 tag 尾部十六进制；无前缀纯数字按十进制——
/// Fever 长 id 与 greader 十进制 id 都不得按十六进制猜，OPT-005/F03）。
pub(super) fn item_numeric_id(e: &ItemContent) -> Option<i64> {
    greader::parse_item_id(&e.id)
}

fn map_remote_state(state: greader::RemoteState) -> ProviderRemoteState {
    match state {
        greader::RemoteState::Missing => ProviderRemoteState::Missing,
        greader::RemoteState::False => ProviderRemoteState::False,
        greader::RemoteState::True => ProviderRemoteState::True,
    }
}

fn item_content_html(e: &ItemContent) -> &str {
    let content = e.content.as_ref().map(|c| c.content.as_str()).unwrap_or("");
    let summary = e.summary.as_ref().map(|s| s.content.as_str()).unwrap_or("");
    match (content.trim().is_empty(), summary.trim().is_empty()) {
        (false, false) => {
            if content.len() >= summary.len() {
                content
            } else {
                summary
            }
        }
        (false, true) => content,
        (true, false) => summary,
        (true, true) => "",
    }
}

fn to_canonical_remote_entry(
    e: &ItemContent,
    remote_id: i64,
    origin_feed_id: Option<i64>,
    preserve_flags: bool,
) -> CanonicalRemoteEntry {
    let fetched_at_ms = now_ms();
    let (published_at_ms, published_at_source) = if e.published > 0 {
        let ms = e.published.saturating_mul(1000);
        if ms > fetched_at_ms.saturating_add(24 * 60 * 60 * 1000) {
            (fetched_at_ms, PublishedAtSource::FeedClamped)
        } else {
            (ms, PublishedAtSource::Feed)
        }
    } else {
        (fetched_at_ms, PublishedAtSource::InferredFetch)
    };
    let canonical_urls: Vec<String> = e
        .canonical
        .iter()
        .map(|l| l.href.trim().to_string())
        .filter(|u| !u.is_empty())
        .collect();
    let alternate_urls: Vec<String> = e
        .alternate
        .iter()
        .map(|l| l.href.trim().to_string())
        .filter(|u| !u.is_empty())
        .collect();
    let url = canonical_urls
        .first()
        .cloned()
        .or_else(|| alternate_urls.first().cloned());
    let raw_html = item_content_html(e);
    let content_html = if raw_html.trim().is_empty() {
        None
    } else {
        Some(crate::sanitize::sanitize(raw_html, url.as_deref()))
    };
    let body_text = content_html
        .as_deref()
        .map(crate::sanitize::html_to_text)
        .unwrap_or_default();
    let images = content_html
        .as_deref()
        .map(crate::sanitize::ordered_images)
        .unwrap_or_default();
    let image_url = content_html
        .as_deref()
        .and_then(crate::sanitize::first_image);
    let (enclosure_url, enclosure_mime) = match e.enclosure.first() {
        Some(enc) if !enc.url.trim().is_empty() => (Some(enc.url.clone()), enc.r#type.clone()),
        _ => (None, None),
    };
    let (read_state, starred_state) = if preserve_flags {
        (
            map_remote_state(e.read_state()),
            map_remote_state(e.starred_state()),
        )
    } else {
        (ProviderRemoteState::Missing, ProviderRemoteState::Missing)
    };
    CanonicalRemoteEntry {
        remote_id,
        origin_feed_id,
        source_guid: e
            .origin_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        url,
        canonical_urls,
        alternate_urls,
        title: if e.title.trim().is_empty() {
            "(untitled)".into()
        } else {
            e.title.clone()
        },
        author: e.author.clone(),
        summary: None,
        content_html,
        body_text,
        image_url,
        images,
        enclosure_url,
        enclosure_mime,
        duration_sec: None,
        published_at_ms,
        published_at_source,
        fetched_at_ms,
        read_state,
        starred_state,
    }
}

/// 精确远端 ID 优先；新身份只在已绑定且有效的源内入库，并经 L1–L4 对齐引擎合流。
/// 未知源不猜归属；调用方记录绑定不完整并保留游标。DB 失败透传。
pub(super) fn merge_pulled_entry(
    conn: &Connection,
    e: &ItemContent,
    maps: &mut sync_state::SyncMatchMaps,
    report: &mut SyncReport,
) -> AppResult<()> {
    let eid = item_numeric_id(e);
    let feed_remote = item_feed_id(e);
    if feed_remote.is_some_and(|id| maps.excluded_feed_ids.contains(&id)) {
        return Ok(());
    }
    let generation = sync_state::sync_generation(conn)?;
    // ① 精确协议 entry ID 优先（已绑定行：不许慢正文回写 flags）。
    if let Some(eid) = eid {
        if let Some(&aid) = maps.mf_id_to_article.get(&eid) {
            if !maps.article_source_is_current(conn, aid)? {
                report.binding_incomplete = true;
                return Ok(());
            }
            let row_meta: Option<(i64, Option<i64>, i64)> = conn
                .query_row(
                    "SELECT a.feed_id,f.remote_id,f.lifecycle_version FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1",
                    [aid],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            let Some((feed_id, row_feed_mf, lifecycle_version)) = row_meta else {
                report.binding_incomplete = true;
                return Ok(());
            };
            if feed_ids_compatible(row_feed_mf, feed_remote) {
                merge_own_entry(
                    conn,
                    aid,
                    feed_id,
                    row_feed_mf,
                    lifecycle_version,
                    generation,
                    eid,
                    e,
                    maps,
                    report,
                )?;
                return Ok(());
            }
            log::warn!(
                "sync: entry {eid} 的绑定行 feed 元数据冲突（行 feed={row_feed_mf:?} entry feed={feed_remote:?}），跳过本轮合并"
            );
            return Ok(());
        }
    }

    let Some(feed_remote) = feed_remote else {
        return Err(crate::error::AppError::new(
            "protocol",
            format!(
                "新条目 {} 缺少有效 origin feed，无法确认归属（保留游标待重试）",
                e.id
            ),
        ));
    };

    if maps.excluded_feed_ids.contains(&feed_remote) {
        return Ok(());
    }
    if let Some(&local_feed) = maps.feed_mf_to_id.get(&feed_remote) {
        if maps.feed_source_is_current(conn, local_feed)? {
            upsert_remote_entry(conn, local_feed, generation, e, maps, report)?;
        } else {
            report.binding_incomplete = true;
        }
        return Ok(());
    }
    report.binding_incomplete = true;
    Ok(())
}

/// 已绑定身份只接收正文修订；flags由独立状态通道唯一写入（G2）。
#[allow(clippy::too_many_arguments)]
fn merge_own_entry(
    conn: &Connection,
    aid: i64,
    feed_id: i64,
    row_feed_mf: Option<i64>,
    lifecycle_version: i64,
    generation: i64,
    eid: i64,
    e: &ItemContent,
    maps: &mut sync_state::SyncMatchMaps,
    report: &mut SyncReport,
) -> AppResult<()> {
    report.pulled_entries += 1;
    let feed_remote = item_feed_id(e);
    if feed_remote.is_some() && row_feed_mf == feed_remote {
        let canonical = to_canonical_remote_entry(e, eid, feed_remote, false);
        if let Some(outcome) =
            reconcile_remote_entry(conn, feed_id, lifecycle_version, generation, &canonical)?
        {
            if outcome.content_replaced || outcome.metadata_or_rss_updated {
                report.entries_data_changed = true;
            }
        }
    } else {
        // 稀疏响应（origin=None）或 feed.remote_id 尚为空的精确已知行：只更新正文且不伪造 origin。
        let canonical = to_canonical_remote_entry(e, eid, feed_remote, false);
        if canonical.content_html.is_some() || !canonical.body_text.trim().is_empty() {
            let changed = crate::storage::writer::with_write_savepoint(
                conn,
                "merge_sparse_own_entry",
                || -> crate::storage::Result<bool> {
                    type SparseArticleRow = (Option<i64>, Option<i64>, String, Option<String>);
                    let existing: Option<SparseArticleRow> = conn
                        .query_row(
                            "SELECT content_id,rss_content_id,display_origin,url FROM articles WHERE id=?1",
                            [aid],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                        )
                        .optional()?;
                    let Some((old_cid, old_rss_cid, display_origin, existing_url)) = existing
                    else {
                        return Ok(false);
                    };
                    let (new_cid, _, _) = contents::store(
                        conn,
                        &ContentInput {
                            extraction_source: "rss",
                            content_html: canonical.content_html.as_deref(),
                            body_text: &canonical.body_text,
                            images: &canonical.images,
                            fulltext_extracted: false,
                            base_url: canonical.url.as_deref().or(existing_url.as_deref()),
                        },
                    )?;
                    if display_origin == "readability" {
                        if old_rss_cid != Some(new_cid) {
                            conn.execute(
                                "UPDATE articles SET rss_content_id=?1 WHERE id=?2",
                                rusqlite::params![new_cid, aid],
                            )?;
                            return Ok(true);
                        }
                    } else if old_cid != Some(new_cid) {
                        let (images_json, image_count): (String, i64) = conn.query_row(
                            "SELECT images_json,image_count FROM contents WHERE id=?1",
                            [new_cid],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )?;
                        conn.execute(
                            "UPDATE articles SET content_id=?1,rss_content_id=?1,images_json=?2,image_count=?3,media_revision=media_revision+1,ai_epoch=ai_epoch+1 WHERE id=?4",
                            rusqlite::params![new_cid, images_json, image_count, aid],
                        )?;
                        return Ok(true);
                    }
                    Ok(false)
                },
            )?;
            if changed {
                report.entries_data_changed = true;
            }
        }
    }
    confirm_content_origin(conn, aid, e, maps)?;
    Ok(())
}

fn confirm_content_origin(
    conn: &Connection,
    aid: i64,
    entry: &ItemContent,
    maps: &mut sync_state::SyncMatchMaps,
) -> AppResult<()> {
    if let (Some(remote_id), Some(remote_feed_id)) = (item_numeric_id(entry), item_feed_id(entry)) {
        sync_state::confirm_article_remote_origin(conn, aid, remote_id, remote_feed_id)?;
        if maps.state_binding_is_current(conn, aid, remote_id)? {
            maps.verified_remote_ids.insert(remote_id);
        }
    }
    Ok(())
}

/// 协议分派：Google Reader 用 `ot` 时间游标，Fever 用 `since_id` 条目游标。
pub(super) async fn pull_entries(
    db: &Arc<Mutex<Connection>>,
    session: &SyncSession,
    report: &mut SyncReport,
    full: bool,
    versions: Option<&sync_state::SyncMatchMaps>,
) -> AppResult<()> {
    report.binding_incomplete = false;
    report.pull_admission_blocked = false;
    report.content_cursor_candidate = None;
    match &session.client {
        Backend::GReader(g) => pull_entries_greader(db, session, g, report, full, versions).await,
        Backend::Fever(f) => pull_entries_fever(db, session, f, report, full, versions).await,
    }
}

/// 远端条目经 L1–L4 对齐引擎入库/合流，遵守 G2 已绑定保护与抢先意图升格。
fn upsert_remote_entry(
    conn: &Connection,
    feed_id: i64,
    generation: i64,
    e: &ItemContent,
    maps: &mut sync_state::SyncMatchMaps,
    report: &mut SyncReport,
) -> AppResult<()> {
    let Some(eid) = item_numeric_id(e) else {
        return Err(AppError::new(
            "protocol",
            format!("远端条目 {} 缺少有效数字 ID", e.id),
        ));
    };
    let feed_remote = item_feed_id(e);
    let Some(&lifecycle_version) = maps.source_versions.get(&feed_id) else {
        report.binding_incomplete = true;
        return Ok(());
    };
    // 并发保护：若数据库侧在 pull 开始后已经为该 remote_id 完成首绑，不再让正文通道覆盖状态。
    let already_bound = articles::by_remote_id(conn, eid)?.is_some();
    let canonical = to_canonical_remote_entry(e, eid, feed_remote, !already_bound);
    let Some(outcome) =
        reconcile_remote_entry(conn, feed_id, lifecycle_version, generation, &canonical)?
    else {
        report.binding_incomplete = true;
        return Ok(());
    };
    let aid = outcome.article_id;
    maps.id_to_versions.entry(aid).or_insert((0, 0));
    maps.id_to_mf_id.insert(aid, Some(eid));
    maps.mf_id_to_article.insert(eid, aid);
    if outcome.created
        || outcome.content_replaced
        || outcome.metadata_or_rss_updated
        || outcome.states_updated
        || !already_bound
    {
        report.entries_data_changed = true;
    }
    confirm_content_origin(conn, aid, e, maps)?;
    report.pulled_entries += 1;
    Ok(())
}

#[cfg(test)]
mod tri_state_tests {
    use super::*;

    fn conn_with_bound_article() -> Connection {
        let conn = crate::storage::open_in_memory().unwrap();
        let now = now_ms();
        conn.execute_batch(&format!(
            "INSERT INTO feeds (id, feed_url, feed_url_norm, title, fetched_title, remote_id, created_at_ms, updated_at_ms)
             VALUES (1, 'https://tri.example/rss', 'https://tri.example/rss', 'tri', 'tri', 10, {now}, {now});
             INSERT INTO articles
                 (id, feed_id, source_guid, title, title_norm, url, url_norm, is_read, is_starred, remote_id, published_at_ms, published_at_source, fetched_at_ms, first_seen_at_ms)
             VALUES (1, 1, 'tri-1', 'Tri', 'tri', 'https://tri.example/1', 'https://tri.example/1', 1, 1, 9001, {now}, 'feed', {now}, {now});"
        ))
        .unwrap();
        conn
    }

    #[test]
    fn discovery_uses_the_exact_identity_trust_matrix_without_reviving_retired_sources() {
        for (label, local_feed, entry_id, active, discovered, proven) in [
            ("exact unknown", None, 9001, true, None, true),
            ("exact compatible", Some(10), 9001, true, None, true),
            ("exact conflicting", Some(20), 9001, true, Some(10), false),
            ("new known source", Some(10), 9002, true, None, true),
            ("new unknown source", None, 9002, true, Some(10), false),
            ("retired exact", Some(10), 9001, false, None, false),
        ] {
            let conn = conn_with_bound_article();
            conn.execute(
                "UPDATE feeds SET remote_id=?1,active=?2 WHERE id=1",
                rusqlite::params![local_feed, active],
            )
            .unwrap();
            let mut maps = sync_state::build_sync_match_maps(&conn).unwrap();
            let entry: ItemContent = serde_json::from_value(serde_json::json!({
                "id": entry_id.to_string(), "title": "observed content",
                "origin": {"streamId":"feed/10"},
                "summary": {"content":"<p>observed content</p>"},
            }))
            .unwrap();
            assert_eq!(entry_unbound_feed(&entry, &maps), discovered, "{label}");
            let mut report = SyncReport::default();
            merge_pulled_entry(&conn, &entry, &mut maps, &mut report).unwrap();
            let proof = articles::by_remote_id(&conn, entry_id)
                .unwrap()
                .and_then(|article| {
                    sync_state::verified_remote_binding(&conn, article.id).unwrap()
                });
            assert_eq!(proof.is_some(), proven, "{label}");
            if label == "exact conflicting" || !active {
                assert_eq!(
                    conn.query_row("SELECT title FROM articles WHERE id=1", [], |r| r
                        .get::<_, String>(0))
                        .unwrap(),
                    "Tri",
                    "{label}"
                );
            }
        }
    }

    /// 判别力：删除 categories 后 `has_tag` 仍会返回 false；合并若继续使用它，
    /// 本用例的本地 read/star 会被回滚。三态路径必须把缺失当未知并跳过状态写。
    #[test]
    fn missing_categories_only_updates_content() {
        let conn = conn_with_bound_article();
        let remote: ItemContent = serde_json::from_str(
            r#"{
                "id":"tag:google.com,2005:reader/item/2329",
                "title":"remote",
                "summary":{"content":"<p>filled from remote</p>"}
            }"#,
        )
        .unwrap();
        assert_eq!(remote.read_state(), greader::RemoteState::Missing);
        assert_eq!(remote.starred_state(), greader::RemoteState::Missing);

        let mut maps = sync_state::build_sync_match_maps(&conn).unwrap();
        let mut report = SyncReport::default();
        merge_pulled_entry(&conn, &remote, &mut maps, &mut report).unwrap();

        let (read, starred, body): (i64, i64, String) = conn
            .query_row(
                "SELECT a.is_read, a.is_starred, COALESCE(c.body_text, '')
                   FROM articles a
                   LEFT JOIN contents c ON c.id = a.content_id
                  WHERE a.id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((read, starred), (1, 1), "缺 categories 不得改写本地读/藏");
        assert!(
            body.contains("filled from remote"),
            "缺状态字段时内容仍应允许回填"
        );
    }

    /// Parsing still distinguishes false from Missing; neither value lets a
    /// slow content response take ownership of an already-bound entry's flags.
    #[test]
    fn explicit_empty_categories_are_false() {
        let conn = conn_with_bound_article();
        let remote: ItemContent = serde_json::from_str(
            r#"{
                "id":"tag:google.com,2005:reader/item/2329",
                "title":"remote",
                "categories":[]
            }"#,
        )
        .unwrap();
        assert_eq!(remote.read_state(), greader::RemoteState::False);
        assert_eq!(remote.starred_state(), greader::RemoteState::False);

        let mut maps = sync_state::build_sync_match_maps(&conn).unwrap();
        let mut report = SyncReport::default();
        merge_pulled_entry(&conn, &remote, &mut maps, &mut report).unwrap();

        let (read, starred): (i64, i64) = conn
            .query_row(
                "SELECT is_read, is_starred FROM articles WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (read, starred),
            (1, 1),
            "显式false仍不得让正文通道覆盖已绑定状态"
        );
    }

    #[test]
    fn first_bind_initializes_remote_flags_but_keeps_field_pending() {
        for pending in [false, true] {
            let conn = conn_with_bound_article();
            conn.execute("UPDATE articles SET remote_id=NULL WHERE id=1", [])
                .unwrap();
            if pending {
                articles::set_read(&conn, 1, true, 0, true).unwrap();
            }
            let remote: ItemContent = serde_json::from_str(
                r#"{
                "id":"9001","originId":"tri-1","title":"remote","categories":[],
                "alternate":[{"href":"https://tri.example/1"}],
                "origin":{"streamId":"feed/10"}
            }"#,
            )
            .unwrap();
            let mut maps = sync_state::build_sync_match_maps(&conn).unwrap();
            let mut report = SyncReport::default();
            merge_pulled_entry(&conn, &remote, &mut maps, &mut report).unwrap();
            let flags: (bool, bool) = conn
                .query_row(
                    "SELECT is_read,is_starred FROM articles WHERE id=1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(
                flags,
                (pending, false),
                "first binding preserves only the pending field"
            );
            assert_eq!(
                articles::by_remote_id(&conn, 9001).unwrap().map(|a| a.id),
                Some(1)
            );
        }
    }

    /// Fever 侧的同构保护：categories 存在（含 reading-list）但 is_read/is_saved
    /// 缺失时，解析器把两个 override 置为 Missing；合并同样不得改写本地状态。
    #[test]
    fn missing_fever_state_overrides_preserve_local_state() {
        let conn = conn_with_bound_article();
        let mut remote: ItemContent = serde_json::from_str(
            r#"{
                "id":"tag:google.com,2005:reader/item/2329",
                "title":"remote",
                "categories":["user/-/state/com.google/reading-list"]
            }"#,
        )
        .unwrap();
        remote.read_state_override = Some(greader::RemoteState::Missing);
        remote.starred_state_override = Some(greader::RemoteState::Missing);
        assert_eq!(remote.read_state(), greader::RemoteState::Missing);
        assert_eq!(remote.starred_state(), greader::RemoteState::Missing);

        let mut maps = sync_state::build_sync_match_maps(&conn).unwrap();
        let mut report = SyncReport::default();
        merge_pulled_entry(&conn, &remote, &mut maps, &mut report).unwrap();

        let (read, starred): (i64, i64) = conn
            .query_row(
                "SELECT is_read, is_starred FROM articles WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (read, starred),
            (1, 1),
            "Fever 缺 is_read/is_saved 不得当 false 回写"
        );
    }
}
