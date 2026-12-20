//! Storage v3 acceptance evidence for format refusal and 2.0 invariants.
mod common;

use app_lib::{
    contract::{ContentLayout, EntityOrigin, FetchPolicy},
    services::portable as portable_v3,
    storage::{self, repo},
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::OpenOptions,
    io::{Seek, SeekFrom, Write},
    path::PathBuf,
    sync::mpsc,
    time::Duration,
};

struct Files {
    root: PathBuf,
}

impl Files {
    fn new(name: &str) -> Self {
        let database = common::unique_db_path(name);
        let root = database.with_extension("storage-v3");
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn database(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}.db"))
    }

    fn backup(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}.flxb"))
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn folder(conn: &Connection, name: &str) -> i64 {
    repo::folders::create(conn, name, ContentLayout::Article).unwrap()
}

fn feed(conn: &Connection, folder_id: Option<i64>, url: &str, title: &str) -> i64 {
    repo::feeds::create(
        conn,
        repo::feeds::NewFeed {
            folder_id,
            feed_url: url,
            site_url: Some("https://example.test/"),
            title,
            favicon_url: None,
            origin: EntityOrigin::Local,
        },
    )
    .unwrap()
}

fn content(conn: &Connection, identity: &str, body: &str) -> i64 {
    let _ = identity;
    repo::contents::store(
        conn,
        &repo::contents::ContentInput {
            extraction_source: "rss",
            content_html: None,
            body_text: body,
            images: &[],
            fulltext_extracted: false,
            base_url: None,
        },
    )
    .unwrap()
    .0
}

#[allow(clippy::too_many_arguments)]
fn article(
    conn: &Connection,
    feed_id: i64,
    guid: Option<&str>,
    title: &str,
    body_id: Option<i64>,
    starred: bool,
    remote_id: Option<i64>,
    published_at_ms: i64,
) -> i64 {
    let normalized_title = html_escape::decode_html_entities(title)
        .chars()
        .map(|character| match character as u32 {
            0xFF01..=0xFF5E => char::from_u32(character as u32 - 0xFEE0).unwrap(),
            0x3000 => ' ',
            _ => character,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let url = format!("https://example.test/{title}");
    let url_norm = storage::url_norm::normalize_url(&url);
    conn.execute(
        "INSERT INTO articles(feed_id,source_guid,remote_id,first_source,url,url_norm,title,title_norm,summary,published_at_ms,published_at_source,first_seen_at_ms,fetched_at_ms,is_starred,content_id,rss_content_id,images_json,display_origin) VALUES(?1,?2,?3,'direct',?4,?5,?6,?7,'summary text',?8,'feed',?9,?9,?10,?11,?11,'[]','direct')",
        params![feed_id, guid, remote_id, url, url_norm, title, normalized_title, published_at_ms, published_at_ms, starred, body_id],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn setting(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM settings WHERE key=?1", [key], |row| {
        row.get(0)
    })
    .optional()
    .unwrap()
}

fn rewrite_backup_feed_policy(path: &std::path::Path, feed_url: &str, policy: &str) {
    let bytes = std::fs::read(path).unwrap();
    let magic = &bytes[..16];
    let mut cursor = 16;
    let mut digest = Sha256::new();
    digest.update(magic);
    let mut output = magic.to_vec();
    let mut rewritten = false;
    loop {
        let length_bytes: [u8; 4] = bytes[cursor..cursor + 4].try_into().unwrap();
        cursor += 4;
        let length = u32::from_le_bytes(length_bytes) as usize;
        if length == 0 {
            output.extend_from_slice(&length_bytes);
            break;
        }
        let mut records: Vec<Value> =
            serde_json::from_slice(&bytes[cursor..cursor + length]).unwrap();
        cursor += length + 32;
        for record in &mut records {
            if record["kind"] == "feed" && record["data"]["feed_url"] == feed_url {
                record["data"]["fetch_policy"] = json!(policy);
                rewritten = true;
            }
        }
        let record_bytes = serde_json::to_vec(&records).unwrap();
        let record_length = u32::try_from(record_bytes.len()).unwrap().to_le_bytes();
        let block_digest: [u8; 32] = Sha256::digest(&record_bytes).into();
        digest.update(record_length);
        digest.update(&record_bytes);
        digest.update(block_digest);
        output.extend_from_slice(&record_length);
        output.extend_from_slice(&record_bytes);
        output.extend_from_slice(&block_digest);
    }
    assert!(rewritten, "test package must contain the feed policy row");
    let final_digest = format!("{:x}", digest.finalize());
    output.extend_from_slice(final_digest.as_bytes());
    std::fs::write(path, output).unwrap();
}

fn business_table_counts(conn: &Connection) -> Vec<(&'static str, i64)> {
    [
        "folders",
        "feeds",
        "contents",
        "articles",
        "article_aliases",
        "ai_artifacts",
        "ai_segments",
        "sync_queue",
        "subscription_outbox",
        "tombstones",
        "sync_cursors",
        "settings",
        "articles_fts",
    ]
    .into_iter()
    .map(|table| {
        let count = conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        (table, count)
    })
    .collect()
}

#[test]
fn old_and_incomplete_databases_are_read_only_rejected() {
    let files = Files::new("storage_v3_refusal");
    for (name, application_id, version) in [("v1", 1_179_796_017, 1), ("v2", 1_179_796_018, 1)] {
        let path = files.database(name);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE legacy_data(value TEXT);")
            .unwrap();
        conn.pragma_update(None, "application_id", application_id)
            .unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
        drop(conn);
        let original = std::fs::read(&path).unwrap();
        let error = storage::open(&path).unwrap_err();
        assert_eq!(error.code.as_str(), "unsupportedDatabase");
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    let path = files.database("missing_index");
    let conn = storage::open(&path).unwrap();
    conn.execute_batch("DROP INDEX idx_alias_article;").unwrap();
    drop(conn);
    let original = std::fs::read(&path).unwrap();
    let error = storage::open(&path).unwrap_err();
    assert_eq!(error.code.as_str(), "unsupportedDatabase");
    assert_eq!(std::fs::read(&path).unwrap(), original);

    let path = files.database("missing_trigger");
    let conn = storage::open(&path).unwrap();
    conn.execute_batch("DROP TRIGGER articles_fts_delete;")
        .unwrap();
    drop(conn);
    let original = std::fs::read(&path).unwrap();
    let error = storage::open(&path).unwrap_err();
    assert_eq!(error.code.as_str(), "unsupportedDatabase");
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn complete_schema_with_corrupt_data_page_is_read_only_rejected() {
    let files = Files::new("storage_v3_corrupt_page");
    let path = files.database("corrupt");
    let conn = storage::open(&path).unwrap();
    conn.execute(
        "INSERT INTO settings(key,value,updated_at_ms) VALUES('large-row',?1,1)",
        ["x".repeat(12_000)],
    )
    .unwrap();
    let page_size: i64 = conn
        .pragma_query_value(None, "page_size", |row| row.get(0))
        .unwrap();
    let settings_root: i64 = conn
        .query_row(
            "SELECT rootpage FROM sqlite_schema WHERE type='table' AND name='settings'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(settings_root > 1);
    assert_eq!(
        conn.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    drop(conn);

    let page_start = (settings_root - 1) * page_size;
    let mut database = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    database.seek(SeekFrom::Start(page_start as u64)).unwrap();
    database.write_all(&[0]).unwrap();
    database.sync_all().unwrap();
    drop(database);
    let before = std::fs::read(&path).unwrap();
    let before_digest = Sha256::digest(&before);

    let error = storage::open(&path).unwrap_err();

    let after = std::fs::read(&path).unwrap();
    assert_eq!(error.code.as_str(), "unsupportedDatabase");
    assert_eq!(Sha256::digest(&after), before_digest);
    assert_eq!(after, before);
}

#[test]
fn separate_connections_share_fifo_writer_admission_without_deadlock() {
    let files = Files::new("storage_v3_writer_fifo");
    let path = files.database("shared");
    let first = storage::open(&path).unwrap();
    let second = storage::open(&path).unwrap();
    let first_transaction = storage::writer::write_transaction(&first).unwrap();
    first_transaction
        .execute(
            "INSERT INTO settings(key,value,updated_at_ms) VALUES('first','1',1)",
            [],
        )
        .unwrap();

    let (started_sender, started_receiver) = mpsc::channel();
    let (finished_sender, finished_receiver) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        started_sender.send(()).unwrap();
        let transaction = storage::writer::write_transaction(&second).unwrap();
        transaction
            .execute(
                "INSERT INTO settings(key,value,updated_at_ms) VALUES('second','2',2)",
                [],
            )
            .unwrap();
        transaction.commit().unwrap();
        finished_sender.send(()).unwrap();
    });
    started_receiver
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    assert!(finished_receiver
        .recv_timeout(Duration::from_millis(40))
        .is_err());
    first_transaction.commit().unwrap();
    finished_receiver
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    writer.join().unwrap();
    assert_eq!(
        first
            .query_row("SELECT count(*) FROM settings", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn alias_uniqueness_is_guid_only_and_url_norm_is_many_to_many() {
    let conn = storage::open_in_memory().unwrap();
    let source_folder = folder(&conn, "aliases");
    let source = feed(
        &conn,
        Some(source_folder),
        "https://example.test/feed",
        "Feed",
    );
    let first = article(
        &conn,
        source,
        Some("same-guid"),
        "First",
        None,
        false,
        None,
        10,
    );
    let second = article(
        &conn,
        source,
        Some("second-guid"),
        "Second",
        None,
        false,
        None,
        20,
    );
    conn.execute(
        "INSERT INTO article_aliases(feed_id,article_id,kind,value,created_at_ms) VALUES(?1,?2,'guid','same-guid',1)",
        params![source, first],
    )
    .unwrap();
    let duplicate_guid = conn.execute(
        "INSERT INTO article_aliases(feed_id,article_id,kind,value,created_at_ms) VALUES(?1,?2,'guid','same-guid',2)",
        params![source, second],
    );
    assert!(duplicate_guid.is_err());

    repo::aliases::insert_many(
        &conn,
        &[
            (
                source,
                first,
                "url_norm".into(),
                "https://example.test/daily".into(),
            ),
            (
                source,
                second,
                "url_norm".into(),
                "https://example.test/daily".into(),
            ),
        ],
    )
    .unwrap();
    assert_eq!(
        repo::aliases::candidates(&conn, source, "url_norm", "https://example.test/daily").unwrap(),
        vec![first, second]
    );
}

#[test]
fn delete_folder_retires_sources_and_preserves_favorites() {
    let conn = storage::open_in_memory().unwrap();
    let source_folder = folder(&conn, "Retired category");
    let source = feed(
        &conn,
        Some(source_folder),
        "https://example.test/retired",
        "Retired",
    );
    let body = content(&conn, "favorite-body", "Favorite readable body");
    let favorite = article(
        &conn,
        source,
        Some("favorite"),
        "Favorite",
        Some(body),
        true,
        None,
        100,
    );
    let ordinary = article(
        &conn,
        source,
        Some("ordinary"),
        "Ordinary",
        None,
        false,
        None,
        200,
    );

    repo::folders::delete_folder(&conn, source_folder, "account").unwrap();

    let retired = repo::feeds::get(&conn, source).unwrap().unwrap();
    assert!(!retired.active);
    assert_eq!(retired.folder_id, None);
    assert_eq!(retired.layout, "article");
    assert!(repo::tombstones::contains(&conn, "account", "feed", &retired.feed_url_norm).unwrap());
    assert!(!repo::folders::list(&conn)
        .unwrap()
        .iter()
        .any(|row| row.id == source_folder));
    assert!(repo::articles::get(&conn, ordinary).unwrap().is_none());
    let visible_sources = repo::feeds::list_sources(&conn).unwrap();
    assert!(visible_sources.iter().any(|row| row.id == source));
    let favorites = repo::articles::query(
        &conn,
        repo::articles::Query {
            scope: repo::articles::Scope::Feed(source),
            filter: repo::articles::Filter::Starred,
            order: repo::articles::Order::Newest,
            layout: None,
            limit: 10,
            offset: 0,
            cursor: None,
            today_range: None,
        },
    );
    assert_eq!(favorites.unwrap()[0].id, favorite);
}

#[test]
fn unbound_local_source_cannot_select_remote_fetch() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/local", "Local");
    let error = repo::feeds::set_fetch_policy(&conn, source, FetchPolicy::Remote).unwrap_err();
    assert_eq!(error.code.as_str(), "validate");
    assert_eq!(
        repo::feeds::get(&conn, source)
            .unwrap()
            .unwrap()
            .fetch_policy,
        "inherit"
    );
}

#[test]
fn readability_body_keeps_priority_over_later_rss_refresh() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/body", "Body");
    let original = content(&conn, "rss-first", "Short RSS body");
    let article_id = article(
        &conn,
        source,
        Some("body-guid"),
        "Body article",
        Some(original),
        false,
        None,
        100,
    );
    let extracted = repo::contents::ContentInput {
        extraction_source: "readability",
        content_html: Some("<p>Readable extracted article body</p>"),
        body_text: "Readable extracted article body",
        images: &[],
        fulltext_extracted: true,
        base_url: None,
    };
    repo::contents::replace_readability(&conn, article_id, &extracted).unwrap();
    let extraction_id: Option<i64> = conn
        .query_row(
            "SELECT content_id FROM articles WHERE id=?1",
            [article_id],
            |row| row.get(0),
        )
        .unwrap();
    let refreshed = repo::contents::ContentInput {
        extraction_source: "rss",
        content_html: Some("<p>RSS version with a different byte sequence</p>"),
        body_text: "RSS version with a different byte sequence",
        images: &[],
        fulltext_extracted: false,
        base_url: None,
    };
    let rss_id = repo::contents::attach_rss(&conn, article_id, &refreshed).unwrap();
    let state: (Option<i64>, Option<i64>, String) = conn
        .query_row(
            "SELECT content_id,rss_content_id,display_origin FROM articles WHERE id=?1",
            [article_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(state, (extraction_id, Some(rss_id), "readability".into()));
}

#[test]
fn new_database_sets_v3_format_and_connection_pragmas() {
    let conn = storage::open_in_memory().unwrap();
    assert_eq!(
        conn.pragma_query_value(None, "application_id", |row| row.get::<_, i64>(0))
            .unwrap(),
        1_179_796_019
    );
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        conn.pragma_query_value(None, "foreign_keys", |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn article_writes_normalize_titles_clamp_future_dates_and_revise_media() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/write", "Write");
    let images = Vec::new();
    let now = chrono::Utc::now().timestamp_millis();
    let article_id = repo::articles::insert(
        &conn,
        &repo::articles::NewArticle {
            feed_id: source,
            source_guid: Some(""),
            remote_id: None,
            remote_origin_feed_id: None,
            first_source: "direct",
            url: Some("https://example.test/post"),
            title: "Ａ　&amp; B",
            author: None,
            summary: None,
            image_url: None,
            image_source: "rss",
            enclosure_url: None,
            enclosure_mime: None,
            duration_sec: None,
            published_at_ms: now + 5 * 86_400_000,
            published_at_source: app_lib::contract::PublishedAtSource::Feed,
            fetched_at_ms: now,
            is_read: false,
            is_starred: false,
            content_id: None,
            rss_content_id: None,
            display_origin: app_lib::contract::DisplayOrigin::Direct,
            images: &images,
        },
    )
    .unwrap();
    let article_row = repo::articles::get(&conn, article_id).unwrap().unwrap();
    assert_eq!(article_row.source_guid, None);
    assert_eq!(article_row.title_norm, "a & b");
    assert_eq!(article_row.title, "Ａ　&amp; B");
    assert_eq!(article_row.published_at_ms, now);
    assert_eq!(article_row.published_at_source, "feed_clamped");

    let update = repo::articles::ArticleUpdate {
        title: "Updated title",
        url: Some("https://example.test/post"),
        author: None,
        summary: Some("<p>Updated summary</p>"),
        image_url: Some("https://example.test/image.png"),
        image_source: "page",
        enclosure_url: None,
        enclosure_mime: None,
        duration_sec: None,
        images: &images,
    };
    repo::articles::update(&conn, article_id, &update).unwrap();
    let updated = repo::articles::get(&conn, article_id).unwrap().unwrap();
    assert_eq!(updated.media_revision, 1);
    assert_eq!(updated.ai_epoch, 1);
    repo::articles::update(&conn, article_id, &update).unwrap();
    let repeated = repo::articles::get(&conn, article_id).unwrap().unwrap();
    assert_eq!(repeated.media_revision, 1);
    assert_eq!(repeated.ai_epoch, 1);
}

#[test]
fn plain_text_title_keeps_ampersand_without_html_escaping() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(
        &conn,
        None,
        "https://example.test/plain-title",
        "Plain title",
    );
    let article_id = repo::articles::insert(
        &conn,
        &repo::articles::NewArticle {
            feed_id: source,
            source_guid: None,
            remote_id: None,
            remote_origin_feed_id: None,
            first_source: "direct",
            url: None,
            title: "Rust & Go",
            author: None,
            summary: None,
            image_url: None,
            image_source: "rss",
            enclosure_url: None,
            enclosure_mime: None,
            duration_sec: None,
            published_at_ms: 1_700_000_000_000,
            published_at_source: app_lib::contract::PublishedAtSource::Feed,
            fetched_at_ms: 1_700_000_000_000,
            is_read: false,
            is_starred: false,
            content_id: None,
            rss_content_id: None,
            display_origin: app_lib::contract::DisplayOrigin::Direct,
            images: &[],
        },
    )
    .unwrap();
    let article = repo::articles::get(&conn, article_id).unwrap().unwrap();
    assert_eq!(article.title, "Rust & Go");
    assert_eq!(article.title_norm, "rust & go");
}

#[test]
fn multiply_encoded_title_round_trips_with_one_normalization_pass() {
    let files = Files::new("storage_v3_entity_title");
    let source = storage::open_in_memory().unwrap();
    let source_feed = feed(
        &source,
        None,
        "https://example.test/entity-title",
        "Entity title",
    );
    let images = Vec::new();
    let article_id = repo::articles::insert(
        &source,
        &repo::articles::NewArticle {
            feed_id: source_feed,
            source_guid: Some("entity-title"),
            remote_id: None,
            remote_origin_feed_id: None,
            first_source: "direct",
            url: Some("https://example.test/entity-title/article"),
            title: "&amp;lt;",
            author: None,
            summary: None,
            image_url: None,
            image_source: "rss",
            enclosure_url: None,
            enclosure_mime: None,
            duration_sec: None,
            published_at_ms: 1_700_000_000_000,
            published_at_source: app_lib::contract::PublishedAtSource::Feed,
            fetched_at_ms: 1_700_000_000_000,
            is_read: false,
            is_starred: false,
            content_id: None,
            rss_content_id: None,
            display_origin: app_lib::contract::DisplayOrigin::Direct,
            images: &images,
        },
    )
    .unwrap();
    let original: (String, String) = source
        .query_row(
            "SELECT title,title_norm FROM articles WHERE id=?1",
            [article_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(original, ("&amp;lt;".into(), "&lt;".into()));

    let backup = files.backup("entity-title");
    let export = portable_v3::export_v3(&source, &backup).unwrap();
    let preview = portable_v3::preview_v3(&backup).unwrap();
    assert_eq!(preview.digest, export.digest);
    let target = storage::open_in_memory().unwrap();
    portable_v3::restore_v3(&target, &backup, &preview.digest).unwrap();
    let restored: (String, String) = target
        .query_row("SELECT title,title_norm FROM articles", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(restored, original);
}

#[test]
fn sync_queue_dequeue_claims_until_acknowledgement() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/queue", "Queue");
    conn.execute(
        "UPDATE feeds SET origin='remote',remote_id=77 WHERE id=?1",
        [source],
    )
    .unwrap();
    let article_id = article(
        &conn,
        source,
        Some("queue-guid"),
        "Queue article",
        None,
        false,
        Some(1001),
        100,
    );
    conn.execute(
        "UPDATE articles SET remote_origin_feed_id=77 WHERE id=?1",
        [article_id],
    )
    .unwrap();
    repo::articles::set_read(&conn, article_id, true, 3, true).unwrap();

    let first = repo::sync_state::dequeue(&conn, 3, 8).unwrap();
    assert_eq!(first.len(), 1);
    assert!(repo::sync_state::dequeue(&conn, 3, 8).unwrap().is_empty());
    assert!(repo::sync_state::acknowledge(&conn, &first[0]).unwrap());
    assert!(repo::sync_state::dequeue(&conn, 3, 8).unwrap().is_empty());

    repo::articles::set_starred(&conn, article_id, true, 3, true).unwrap();
    let next = repo::sync_state::dequeue(&conn, 3, 8).unwrap();
    assert_eq!(next.len(), 1);
    repo::sync_state::set_status(
        &conn,
        next[0].id,
        "retry_wait",
        Some("temporary"),
        Some("network"),
        Some(0),
    )
    .unwrap();
    let retry = repo::sync_state::dequeue(&conn, 3, 8).unwrap();
    assert_eq!(retry.len(), 1);
    assert!(repo::sync_state::acknowledge(&conn, &retry[0]).unwrap());
}

#[test]
fn source_rebind_invalidates_remote_origin_and_advances_lifecycle() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/bound", "Bound");
    conn.execute(
        "UPDATE feeds SET origin='remote',remote_id=77 WHERE id=?1",
        [source],
    )
    .unwrap();
    let article_id = article(
        &conn,
        source,
        Some("bound-guid"),
        "Bound article",
        None,
        false,
        Some(1001),
        100,
    );
    conn.execute(
        "UPDATE articles SET remote_origin_feed_id=77 WHERE id=?1",
        [article_id],
    )
    .unwrap();
    let before: i64 = conn
        .query_row(
            "SELECT lifecycle_version FROM feeds WHERE id=?1",
            [source],
            |row| row.get(0),
        )
        .unwrap();

    conn.execute("UPDATE feeds SET remote_id=88 WHERE id=?1", [source])
        .unwrap();

    let (after,origin):(i64,Option<i64>)=conn.query_row("SELECT f.lifecycle_version,a.remote_origin_feed_id FROM feeds f JOIN articles a ON a.feed_id=f.id WHERE f.id=?1",[source],|row|Ok((row.get(0)?,row.get(1)?))).unwrap();
    assert_eq!(after, before + 1);
    assert_eq!(origin, None);
}

#[test]
fn retention_clears_unqueued_read_bodies_and_reports_three_failures() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/retention", "Retention");
    let body = content(&conn, "retention-body", "Retained body");
    let article_id = article(
        &conn,
        source,
        Some("retention"),
        "Retention article",
        Some(body),
        false,
        None,
        100,
    );
    conn.execute("UPDATE articles SET is_read=1 WHERE id=?1", [article_id])
        .unwrap();
    let since: Option<i64> = conn
        .query_row(
            "SELECT body_retention_since_ms FROM articles WHERE id=?1",
            [article_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(since.is_some());
    assert_eq!(repo::contents::run_retention(&conn, i64::MAX).unwrap(), 1);
    assert_eq!(
        conn.query_row(
            "SELECT content_id FROM articles WHERE id=?1",
            [article_id],
            |row| row.get::<_, Option<i64>>(0)
        )
        .unwrap(),
        None
    );
    assert_eq!(
        repo::contents::retention_health(&conn)
            .unwrap()
            .consecutive_failures,
        0
    );

    let body = content(&conn, "retention-failure-body", "Body kept after failure");
    conn.execute(
        "UPDATE articles SET content_id=?1,rss_content_id=?1,body_retention_since_ms=1 WHERE id=?2",
        params![body, article_id],
    )
    .unwrap();
    conn.execute_batch("CREATE TRIGGER injected_retention_error BEFORE UPDATE OF content_id ON articles BEGIN SELECT RAISE(ABORT,'injected retention error'); END;").unwrap();
    for _ in 0..3 {
        assert!(repo::contents::run_retention(&conn, i64::MAX).is_err());
    }
    let health = repo::contents::retention_health(&conn).unwrap();
    assert!(!health.healthy);
    assert_eq!(health.consecutive_failures, 3);
    assert!(health.last_failure.is_some());
}

#[test]
fn ai_artifacts_are_not_fts_documents() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/search", "Search");
    let body = content(&conn, "search-body", "distinctivebodyword");
    let id = article(
        &conn,
        source,
        None,
        "Distinctive title phrase",
        Some(body),
        false,
        None,
        100,
    );
    repo::ai_cache::put(&conn, id, "summary", "uniqueaiartifactword", "signature").unwrap();

    assert_eq!(
        repo::articles::search(&conn, repo::articles::Scope::All, "distinctive", 10)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        repo::articles::search(&conn, repo::articles::Scope::All, "distinctivebodyword", 10)
            .unwrap()
            .len(),
        1
    );
    assert!(repo::articles::search(
        &conn,
        repo::articles::Scope::All,
        "uniqueaiartifactword",
        10
    )
    .unwrap()
    .is_empty());
}

#[test]
fn plaintext_sensitive_setting_read_fails_closed() {
    let conn = storage::open_in_memory().unwrap();
    assert!(app_lib::credentials::SENSITIVE_KEYS.contains(&"miniflux_token"));

    #[cfg(windows)]
    {
        repo::settings::set(&conn, "miniflux_token", "token-secret").unwrap();
        let stored = setting(&conn, "miniflux_token").unwrap();
        assert!(stored.starts_with("dpapi:"));
        assert!(!stored.contains("token-secret"));
        assert_eq!(
            repo::settings::get(&conn, "miniflux_token")
                .unwrap()
                .as_deref(),
            Some("token-secret")
        );
    }

    #[cfg(not(windows))]
    {
        let error = repo::settings::set(&conn, "miniflux_token", "token-secret").unwrap_err();
        assert_eq!(error.code.as_str(), "credentialEncrypt");
        assert_eq!(setting(&conn, "miniflux_token"), None);
    }

    conn.execute(
        "INSERT INTO settings(key,value,updated_at_ms) VALUES('miniflux_token','plain-secret',1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [],
    )
    .unwrap();
    let error = repo::settings::get(&conn, "miniflux_token").unwrap_err();
    assert_eq!(error.code.as_str(), "credentialDecrypt");

    conn.execute(
        "UPDATE settings SET value='dpapi:@@invalid@@' WHERE key='miniflux_token'",
        [],
    )
    .unwrap();
    let error = repo::settings::get(&conn, "miniflux_token").unwrap_err();
    assert_eq!(error.code.as_str(), "credentialDecrypt");
}

#[test]
fn portable_v5_round_trip_keeps_schema_fields_and_excludes_private_caches() {
    let files = Files::new("storage_v3_portable");
    let source = storage::open_in_memory().unwrap();
    let source_folder = folder(&source, "Portable");
    let source_feed = feed(
        &source,
        Some(source_folder),
        "https://example.test/portable",
        "Portable feed",
    );
    repo::feeds::set_fetch_policy(&source, source_feed, FetchPolicy::Direct).unwrap();
    let remote_source = feed(
        &source,
        Some(source_folder),
        "https://example.test/remote-policy",
        "Remote policy source",
    );
    source
        .execute(
            "UPDATE feeds SET origin='remote',remote_id=9100 WHERE id=?1",
            [remote_source],
        )
        .unwrap();
    repo::feeds::set_fetch_policy(&source, remote_source, FetchPolicy::Remote).unwrap();
    let body = content(&source, "portable-sha256", "Portable body text");
    let article_id = article(
        &source,
        source_feed,
        Some("portable-guid"),
        "Portable article",
        Some(body),
        true,
        Some(9001),
        1_700_000_000_123,
    );
    source.execute(
        "UPDATE articles SET first_seen_at_ms=1_700_000_001_456,fetched_at_ms=1_700_000_002_789 WHERE id=?1",
        [article_id],
    ).unwrap();
    repo::aliases::insert_many(
        &source,
        &[(
            source_feed,
            article_id,
            "url_norm".into(),
            "https://example.test/daily".into(),
        )],
    )
    .unwrap();
    repo::ai_cache::put(&source, article_id, "summary", "excluded AI summary", "sig").unwrap();
    repo::settings::set(
        &source,
        "app_settings",
        &json!({"syncMode":"local_direct","autoStart":true,"closePromptShown":true}).to_string(),
    )
    .unwrap();
    repo::settings::set(&source, "sync_protocol", "greader").unwrap();
    repo::settings::set(
        &source,
        "greader_endpoint",
        "https://reader.example.test/reader/api/",
    )
    .unwrap();
    repo::settings::set(&source, "greader_username", "portable-user").unwrap();
    source.execute(
        "INSERT INTO settings(key,value,updated_at_ms) VALUES('greader_password','source-secret',1),('ai_config','source-ai-key',1)",
        [],
    ).unwrap();

    let backup = files.backup("roundtrip");
    let info = portable_v3::export_v3(&source, &backup).unwrap();
    rewrite_backup_feed_policy(&backup, "https://example.test/remote-policy", "remote");
    let preview = portable_v3::preview_v3(&backup).unwrap();
    assert_eq!(preview.sources, 2);
    assert_eq!(preview.articles, 1);
    assert_eq!(preview.aliases, 1);
    assert_ne!(preview.digest, info.digest);

    let target = storage::open_in_memory().unwrap();
    let old_folder = folder(&target, "Replace me");
    let old_feed = feed(
        &target,
        Some(old_folder),
        "https://example.test/old",
        "Old feed",
    );
    target
        .execute(
            "UPDATE feeds SET fetch_generation=41 WHERE id=?1",
            [old_feed],
        )
        .unwrap();
    target
        .execute(
            "INSERT INTO settings(key,value,updated_at_ms) VALUES('sync_generation','12',1)",
            [],
        )
        .unwrap();
    article(
        &target,
        old_feed,
        Some("old"),
        "Old article",
        None,
        false,
        None,
        10,
    );
    repo::settings::set(
        &target,
        "app_settings",
        &json!({"syncMode":"follow_remote","autoStart":false,"closePromptShown":false}).to_string(),
    )
    .unwrap();
    target.execute(
        "INSERT INTO settings(key,value,updated_at_ms) VALUES('greader_password','target-secret',1),('ai_config','target-ai-key',1)",
        [],
    ).unwrap();

    portable_v3::restore_v3(&target, &backup, &preview.digest).unwrap();

    let restored_policies: Vec<(String, String, i64)> = target
        .prepare("SELECT feed_url,fetch_policy,fetch_generation FROM feeds ORDER BY feed_url")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let restored_remote = restored_policies
        .iter()
        .find(|(url, _, _)| url.ends_with("/remote-policy"))
        .unwrap();
    let restored_local = restored_policies
        .iter()
        .find(|(url, _, _)| url.ends_with("/portable"))
        .unwrap();
    let times = target
        .query_row(
            "SELECT published_at_ms,first_seen_at_ms,fetched_at_ms FROM articles",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .unwrap();
    let restored_settings: Value =
        serde_json::from_str(&setting(&target, "app_settings").unwrap()).unwrap();
    assert_eq!(restored_remote.1, "inherit");
    assert_eq!(restored_local.1, "direct");
    assert_eq!(restored_remote.2, 42);
    assert_eq!(restored_local.2, 42);
    assert_eq!(setting(&target, "sync_generation").as_deref(), Some("13"));
    assert_eq!(
        times,
        (1_700_000_000_123, 1_700_000_001_456, 1_700_000_002_789)
    );
    assert_eq!(restored_settings["syncMode"], "local_direct");
    assert_eq!(restored_settings["autoStart"], false);
    assert_eq!(restored_settings["closePromptShown"], false);
    assert_eq!(setting(&target, "greader_password"), None);
    assert_eq!(setting(&target, "ai_config"), None);
    let suggestion: Value =
        serde_json::from_str(&setting(&target, "pending_connection_config").unwrap()).unwrap();
    assert_eq!(suggestion["greader_username"], "portable-user");
    assert_eq!(
        target
            .query_row(
                "SELECT count(*) FROM article_aliases WHERE kind='url_norm'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    assert_eq!(
        target
            .query_row("SELECT count(*) FROM ai_artifacts", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        target
            .query_row("SELECT remote_id FROM articles", [], |row| row
                .get::<_, Option<i64>>(0))
            .unwrap(),
        None
    );
    let restored_local_feed_id: i64 = target
        .query_row(
            "SELECT id FROM feeds WHERE feed_url='https://example.test/portable'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let error = repo::feeds::set_fetch_policy(&target, restored_local_feed_id, FetchPolicy::Remote)
        .unwrap_err();
    assert_eq!(error.code.as_str(), "validate");
    let restored_remote_feed_id: i64 = target
        .query_row(
            "SELECT id FROM feeds WHERE feed_url='https://example.test/remote-policy'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let error =
        repo::feeds::set_fetch_policy(&target, restored_remote_feed_id, FetchPolicy::Remote)
            .unwrap_err();
    assert_eq!(error.code.as_str(), "validate");
}

#[test]
fn portable_restore_rolls_back_all_data_after_mid_transaction_failure() {
    let files = Files::new("storage_v3_rollback");
    let source = storage::open_in_memory().unwrap();
    let source_folder = folder(&source, "Incoming category");
    let source_feed = feed(
        &source,
        Some(source_folder),
        "https://example.test/incoming",
        "Incoming feed",
    );
    article(
        &source,
        source_feed,
        Some("incoming"),
        "Trigger failure",
        None,
        true,
        None,
        20,
    );
    let backup = files.backup("rollback");
    let info = portable_v3::export_v3(&source, &backup).unwrap();

    let target = storage::open_in_memory().unwrap();
    let original_folder = folder(&target, "Original category");
    let original_feed = feed(
        &target,
        Some(original_folder),
        "https://example.test/original",
        "Original feed",
    );
    let original_body = content(
        &target,
        "rollback-original-body",
        "body preserved through rollback",
    );
    let original_article = article(
        &target,
        original_feed,
        Some("original"),
        "Preserved article",
        Some(original_body),
        true,
        None,
        30,
    );
    repo::aliases::insert_many(
        &target,
        &[(
            original_feed,
            original_article,
            "guid".into(),
            "rollback-alias".into(),
        )],
    )
    .unwrap();
    repo::ai_cache::put(
        &target,
        original_article,
        "summary",
        "rollback AI artifact",
        "rollback-signature",
    )
    .unwrap();
    repo::ai_cache::put_segment(
        &target,
        original_article,
        "translation",
        "translation-signature",
        0,
        "rollback segment",
    )
    .unwrap();
    repo::articles::set_read(&target, original_article, true, 3, true).unwrap();
    repo::outbox::enqueue(
        &target,
        &repo::outbox::NewIntent {
            account_generation: 3,
            account_key: "rollback-account",
            action: "subscribe",
            feed_url: "https://example.test/pending-subscription",
            remote_id: None,
            title: Some("Pending source"),
            folder: Some("Original category"),
            prev_folder: None,
        },
    )
    .unwrap();
    repo::sync_state::set_cursor(&target, "rollback-cursor", "cursor-value").unwrap();
    repo::tombstones::put(
        &target,
        "rollback-account",
        "feed",
        "https://example.test/deleted-source",
        Some(73),
    )
    .unwrap();
    target.execute(
        "INSERT INTO settings(key,value,updated_at_ms) VALUES('greader_password','untouched-secret',55),('app_settings','{\"syncMode\":\"local_direct\",\"autoStart\":true}',55)",
        [],
    ).unwrap();
    let original_counts = business_table_counts(&target);
    target.execute_batch(
        "CREATE TRIGGER test_restore_failure BEFORE INSERT ON articles WHEN NEW.title='Trigger failure' BEGIN SELECT RAISE(ABORT,'injected restore error'); END;",
    ).unwrap();

    let result = portable_v3::restore_v3(&target, &backup, &info.digest);
    assert!(result.is_err());
    assert_eq!(business_table_counts(&target), original_counts);
    assert_eq!(
        target
            .query_row("SELECT id FROM folders", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        original_folder
    );
    assert_eq!(
        target
            .query_row("SELECT id FROM feeds", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        original_feed
    );
    assert_eq!(
        target
            .query_row("SELECT id FROM articles", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        original_article
    );
    assert_eq!(
        setting(&target, "greader_password").as_deref(),
        Some("untouched-secret")
    );
    assert_eq!(
        setting(&target, "app_settings").as_deref(),
        Some("{\"syncMode\":\"local_direct\",\"autoStart\":true}")
    );
    assert_eq!(
        target
            .query_row(
                "SELECT count(*) FROM articles WHERE title='Trigger failure'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    assert_eq!(
        target
            .query_row(
                "SELECT body_text FROM contents WHERE id=?1",
                [original_body],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "body preserved through rollback"
    );
    assert_eq!(
        target
            .query_row(
                "SELECT value FROM article_aliases WHERE article_id=?1",
                [original_article],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "rollback-alias"
    );
    assert_eq!(
        target
            .query_row(
                "SELECT content FROM ai_artifacts WHERE article_id=?1",
                [original_article],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "rollback AI artifact"
    );
    assert_eq!(
        target
            .query_row(
                "SELECT content FROM ai_segments WHERE article_id=?1",
                [original_article],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "rollback segment"
    );
    assert_eq!(
        target
            .query_row(
                "SELECT status FROM sync_queue WHERE article_id=?1",
                [original_article],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "awaiting_binding"
    );
    assert_eq!(
        target
            .query_row(
                "SELECT value FROM sync_cursors WHERE key='rollback-cursor'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "cursor-value"
    );
    assert!(repo::tombstones::contains(
        &target,
        "rollback-account",
        "feed",
        "https://example.test/deleted-source"
    )
    .unwrap());
    assert_eq!(
        target.query_row("SELECT feed_url_norm FROM subscription_outbox WHERE account_key='rollback-account'",[],|row|row.get::<_,String>(0)).unwrap(),
        storage::url_norm::normalize_url("https://example.test/pending-subscription")
    );
}

#[test]
fn feeds_table_check_rejects_raw_sql_remote_policy_without_remote_id() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/local-check.xml", "Local");
    let err = conn.execute(
        "UPDATE feeds SET fetch_policy='remote' WHERE id=?1",
        [source],
    );
    assert!(
        err.is_err(),
        "table-level CHECK must reject remote fetch_policy when remote_id IS NULL"
    );
}

#[test]
fn sanitize_enforces_write_base_url_and_read_boundary_across_all_renderable_repos() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/xss.xml", "XSS");
    let (cid, _, _) = repo::contents::store(
        &conn,
        &repo::contents::ContentInput {
            extraction_source: "rss",
            content_html: Some(r#"<p><img src="/img/pic.png"><script>alert(1)</script></p>"#),
            body_text: "safe text",
            images: &[],
            fulltext_extracted: false,
            base_url: Some("https://blog.example.test/posts/1"),
        },
    )
    .unwrap();
    let stored = repo::contents::get(&conn, cid).unwrap().unwrap();
    let html = stored.content_html.unwrap();
    assert!(
        html.contains("https://blog.example.test/img/pic.png"),
        "{html}"
    );
    assert!(!html.contains("<script>"), "{html}");

    let art_id = article(
        &conn,
        source,
        Some("xss-guid"),
        "XSS Article",
        Some(cid),
        false,
        None,
        1_700_000_000_000,
    );
    conn.execute(
        "UPDATE contents SET content_html=?1 WHERE id=?2",
        params!["<p>db</p><script>evil()</script>", cid],
    )
    .unwrap();
    conn.execute(
        "UPDATE articles SET summary=?1 WHERE id=?2",
        params!["<p>sum</p><script>evil()</script>", art_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO ai_artifacts(article_id,product,content,signature,created_at_ms,updated_at_ms) VALUES(?1,'translation',?2,'sig',1,1)",
        params![art_id, "<p>ai</p><a href=\"/rel\">link</a><script>evil()</script>"],
    )
    .unwrap();
    repo::ai_cache::put(&conn, art_id, "summary", "- Vec<T> & a < b", "sum-sig").unwrap();
    conn.execute(
        "INSERT INTO ai_segments(article_id,product,signature,segment_index,content,created_at_ms) VALUES(?1,'translation','sig',0,?2,1)",
        params![art_id, "<p>seg</p><img src=\"/pic.png\"><script>evil()</script>"],
    )
    .unwrap();

    let detail = repo::articles::get_detail(&conn, art_id).unwrap().unwrap();
    assert!(!detail.article.summary.unwrap().contains("<script>"));
    assert!(!detail
        .content
        .unwrap()
        .content_html
        .unwrap()
        .contains("<script>"));
    let translation_html = detail.translation.unwrap().content;
    assert!(!translation_html.contains("<script>"));
    assert!(
        translation_html.contains("https://example.test/rel"),
        "translation read boundary must expand relative URLs with article base_url: {translation_html}"
    );
    assert_eq!(
        detail.summary.unwrap().content,
        "- Vec<T> & a < b",
        "plain-text summary must not be mangled by HTML sanitizer"
    );
    let segs = repo::ai_cache::list_segments(&conn, art_id, "translation", "sig").unwrap();
    assert!(!segs[0].content.contains("<script>"));
    assert!(
        segs[0].content.contains("https://example.test/pic.png"),
        "translation segment read boundary must expand relative URLs: {}",
        segs[0].content
    );
}

#[test]
fn keyset_cursor_pagination_does_not_skip_rows_when_prior_items_become_read() {
    let conn = storage::open_in_memory().unwrap();
    let source = feed(&conn, None, "https://example.test/keyset.xml", "Keyset");
    let mut ids = Vec::new();
    for i in 0..5 {
        ids.push(article(
            &conn,
            source,
            Some(&format!("ks-{i}")),
            &format!("Post {i}"),
            None,
            false,
            None,
            1_700_000_000_000 + i * 1000,
        ));
    }

    let page1 = repo::articles::query(
        &conn,
        repo::articles::Query {
            scope: repo::articles::Scope::Feed(source),
            filter: repo::articles::Filter::Unread,
            order: repo::articles::Order::Newest,
            layout: None,
            limit: 2,
            offset: 0,
            cursor: None,
            today_range: None,
        },
    )
    .unwrap();
    assert_eq!(page1.len(), 2);
    assert_eq!(page1[0].id, ids[4]);
    assert_eq!(page1[1].id, ids[3]);

    // Mark page 1 items read before requesting page 2 via keyset cursor
    repo::articles::mark_read_bulk(&conn, &[ids[4], ids[3]], true, 1, false).unwrap();

    let cursor = repo::articles::PageCursor {
        published_at_ms: page1[1].published_at_ms,
        id: page1[1].id,
    };
    let page2 = repo::articles::query(
        &conn,
        repo::articles::Query {
            scope: repo::articles::Scope::Feed(source),
            filter: repo::articles::Filter::Unread,
            order: repo::articles::Order::Newest,
            layout: None,
            limit: 2,
            offset: 0,
            cursor: Some(cursor),
            today_range: None,
        },
    )
    .unwrap();
    assert_eq!(page2.len(), 2);
    assert_eq!(page2[0].id, ids[2]);
    assert_eq!(page2[1].id, ids[1]);
}

#[test]
fn storage_v3_core_operations_backoff_non_ascii_search_and_portable_v3_preview_fields() {
    let files = Files::new("r0-core-ops");
    let conn = storage::open(&files.database("source")).unwrap();
    let cat_art = folder(&conn, "Tech");
    let cat_pod = repo::folders::create(&conn, "Audio", ContentLayout::Podcast).unwrap();
    let feed_art = feed(&conn, Some(cat_art), "https://example.test/art.xml", "Art");
    let feed_pod = feed(&conn, Some(cat_pod), "https://example.test/pod.xml", "Pod");

    // 1. Feed backoff step schedule: 5m / 5m / 30m / 120m
    let expected_delays = [300_000_i64, 300_000, 1_800_000, 7_200_000, 7_200_000];
    for (idx, delay) in expected_delays.iter().enumerate() {
        let gen = repo::feeds::begin_fetch(&conn, feed_art).unwrap().unwrap();
        let now = 1_700_000_000_000 + (idx as i64) * 1000;
        assert!(
            repo::feeds::finish_fetch(&conn, feed_art, gen, now, None, None, Some("timeout"))
                .unwrap()
        );
        let f = repo::feeds::get(&conn, feed_art).unwrap().unwrap();
        assert_eq!(f.next_retry_at_ms, Some(now + delay));
    }

    // 2. Non-ASCII search ("Über"), today_range, layout counts, mark_all_read
    let body_id = content(&conn, "uber", "Das ist Über alles content");
    let a1 = article(
        &conn,
        feed_art,
        Some("g1"),
        "Über Title",
        Some(body_id),
        false,
        None,
        1_700_010_000_000,
    );
    let a2 = article(
        &conn,
        feed_pod,
        Some("g2"),
        "Podcast Ep",
        None,
        true,
        None,
        1_700_020_000_000,
    );
    conn.execute(
        "UPDATE articles SET image_url='https://img.test/bad.png' WHERE id=?1",
        [a1],
    )
    .unwrap();
    let found = repo::articles::search(&conn, repo::articles::Scope::All, "Über", 10).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, a1);

    let counts = repo::articles::counts_snapshot_for(
        &conn,
        repo::articles::Scope::All,
        Some(ContentLayout::Article),
        Some((1_700_005_000_000, 1_700_015_000_000)),
    )
    .unwrap();
    assert_eq!(counts.scope_total, 1);
    assert_eq!(counts.scope_today, 1);

    // 3. report_broken_cover CAS
    assert!(!repo::articles::report_broken_cover(&conn, a1, "https://img.test/other.png").unwrap());
    assert!(repo::articles::report_broken_cover(&conn, a1, "https://img.test/bad.png").unwrap());
    assert!(repo::articles::get(&conn, a1)
        .unwrap()
        .unwrap()
        .image_url
        .is_none());

    // 4. mark_all_read scoped by layout
    let marked = repo::articles::mark_all_read(
        &conn,
        repo::articles::Scope::All,
        Some(ContentLayout::Article),
        None,
        1,
        false,
    )
    .unwrap();
    assert_eq!(marked, 1);
    assert!(repo::articles::get(&conn, a1).unwrap().unwrap().is_read);
    assert!(!repo::articles::get(&conn, a2).unwrap().unwrap().is_read);

    // 5. bounded release_retained_bodies_slice clears summary + AI cache
    conn.execute(
        "UPDATE articles SET summary='old sum', body_retention_since_ms=1000 WHERE id=?1",
        [a1],
    )
    .unwrap();
    repo::ai_cache::put(&conn, a1, "summary", "ai text", "sig1").unwrap();
    let released = repo::contents::release_retained_bodies_slice(&conn, 2000, 64, 8, 15).unwrap();
    assert_eq!(released, 1);
    let a1_after = repo::articles::get(&conn, a1).unwrap().unwrap();
    assert!(a1_after.content_id.is_none());
    assert!(a1_after.summary.is_none());
    assert!(repo::ai_cache::get(&conn, a1, "summary").unwrap().is_none());

    // 6. cache_cleanup both modes (Old read unstarred released; unread and queued-sync protected)
    let old_body = content(&conn, "old", "old body");
    let a3 = article(
        &conn,
        feed_art,
        Some("g3"),
        "Old Read Unstarred",
        Some(old_body),
        false,
        None,
        1_600_000_000_000,
    );
    repo::articles::set_read(&conn, a3, true, 1, false).unwrap();
    let old_unread_body = content(&conn, "old-unread", "old unread body");
    let a3_unread = article(
        &conn,
        feed_art,
        Some("g3-unread"),
        "Old Unread Protected",
        Some(old_unread_body),
        false,
        None,
        1_600_000_000_000,
    );
    let old_queued_body = content(&conn, "old-queued", "old queued body");
    let a3_queued = article(
        &conn,
        feed_art,
        Some("g3-queued"),
        "Old Read Queued Protected",
        Some(old_queued_body),
        false,
        None,
        1_600_000_000_000,
    );
    repo::articles::set_read(&conn, a3_queued, true, 1, true).unwrap();
    repo::ai_cache::put(&conn, a2, "summary", "star ai", "sig2").unwrap();
    assert_eq!(
        repo::articles::cache_cleanup(
            &conn,
            repo::articles::CacheCleanupMode::AiOnly,
            1_700_050_000_000
        )
        .unwrap(),
        1
    );
    assert!(repo::ai_cache::get(&conn, a2, "summary").unwrap().is_none());
    assert_eq!(
        repo::articles::cache_cleanup(
            &conn,
            repo::articles::CacheCleanupMode::OlderThanDays(30),
            1_700_050_000_000
        )
        .unwrap(),
        1
    );
    assert!(repo::articles::get(&conn, a3)
        .unwrap()
        .unwrap()
        .content_id
        .is_none());
    assert!(repo::articles::get(&conn, a3_unread)
        .unwrap()
        .unwrap()
        .content_id
        .is_some());
    assert!(repo::articles::get(&conn, a3_queued)
        .unwrap()
        .unwrap()
        .content_id
        .is_some());

    // 7. portable_v3 preview new fields & restore summary sanitization
    let a4_body = content(&conn, "p4", "portable body");
    let a4 = article(
        &conn,
        feed_art,
        Some("g4"),
        "PortableXSS",
        Some(a4_body),
        false,
        None,
        1_700_030_000_000,
    );
    conn.execute(
        "UPDATE articles SET summary='<p>ok</p><script>xss()</script>' WHERE id=?1",
        [a4],
    )
    .unwrap();
    let backup_path = files.backup("r0-preview");
    portable_v3::export_v3(&conn, &backup_path).unwrap();
    let preview = portable_v3::preview_v3(&backup_path).unwrap();
    assert!(preview.protected_bodies >= 1);
    assert!(preview.replaces_current_library);
    assert!(preview.disconnects_services);

    let restored_conn = storage::open(&files.database("restored")).unwrap();
    portable_v3::restore_v3(&restored_conn, &backup_path, &preview.digest).unwrap();
    let raw_sum: String = restored_conn
        .query_row("SELECT summary FROM articles WHERE id=?1", [a4], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(
        !raw_sum.contains("<script>"),
        "restored summary in DB must be sanitized: {raw_sum}"
    );
}

#[test]
fn r2a_micro_debts_media_revision_disconnect_local_bound_and_empty_body_preview() {
    let files = Files::new("r2a-micro-debts");
    let conn = storage::open(&files.database("main")).unwrap();

    // 1. release_article_body_in increments media_revision
    let local_folder = repo::folders::create(&conn, "Local", ContentLayout::Article).unwrap();
    let local_feed = feed(
        &conn,
        Some(local_folder),
        "https://example.test/rev.xml",
        "Rev",
    );
    let cid = content(&conn, "rev-body", "Body with media");
    let art = article(
        &conn,
        local_feed,
        Some("g-rev"),
        "Media Rev Check",
        Some(cid),
        false,
        None,
        1_700_000_000_000,
    );
    repo::articles::set_read(&conn, art, true, 1, false).unwrap();
    conn.execute(
        "UPDATE articles SET body_retention_since_ms=1000 WHERE id=?1",
        [art],
    )
    .unwrap();
    let rev_before = repo::articles::get(&conn, art)
        .unwrap()
        .unwrap()
        .media_revision;
    assert_eq!(
        repo::contents::release_retained_bodies_slice(&conn, 2000, 64, 8, 15).unwrap(),
        1
    );
    let rev_after = repo::articles::get(&conn, art)
        .unwrap()
        .unwrap()
        .media_revision;
    assert!(
        rev_after > rev_before,
        "releasing retained body must increment media_revision"
    );

    // 2. disconnect_remote_data cleans bound local feeds, relocates from remote folder, clears endpoint_resolved, bumps sync_generation
    let remote_folder = repo::folders::create_with_origin(
        &conn,
        "RemoteFolder",
        ContentLayout::Image,
        EntityOrigin::Remote,
        Some(500),
    )
    .unwrap();
    let bound_local = repo::feeds::create(
        &conn,
        repo::feeds::NewFeed {
            folder_id: Some(remote_folder),
            feed_url: "https://example.test/bound-local.xml",
            site_url: None,
            title: "Bound Local",
            favicon_url: None,
            origin: EntityOrigin::Local,
        },
    )
    .unwrap();
    let f_before = repo::feeds::get(&conn, bound_local).unwrap().unwrap();
    assert!(
        repo::feeds::bind_remote(&conn, bound_local, Some(88), f_before.lifecycle_version).unwrap()
    );
    repo::feeds::set_fetch_policy(&conn, bound_local, FetchPolicy::Remote).unwrap();
    repo::settings::set(&conn, "endpoint_resolved", "https://sync.example/reader").unwrap();
    let gen_before = repo::sync_state::sync_generation(&conn).unwrap();
    let f_bound = repo::feeds::get(&conn, bound_local).unwrap().unwrap();

    repo::feeds::disconnect_remote_data(&conn).unwrap();

    let f_after = repo::feeds::get(&conn, bound_local).unwrap().unwrap();
    assert!(
        f_after.active,
        "bound local feed must remain active after disconnect"
    );
    assert_eq!(f_after.remote_id, None);
    assert_eq!(f_after.fetch_policy, "inherit");
    assert_eq!(
        f_after.layout, "image",
        "inherited remote folder layout preserved"
    );
    assert!(f_after.folder_id.is_some());
    assert_ne!(f_after.folder_id, Some(remote_folder));
    assert!(f_after.fetch_generation > f_bound.fetch_generation);
    assert!(f_after.lifecycle_version > f_bound.lifecycle_version);
    assert!(repo::settings::get(&conn, "endpoint_resolved")
        .unwrap()
        .is_none());
    assert!(repo::sync_state::sync_generation(&conn).unwrap() > gen_before);

    // 3. portable_v3 preview counts empty contents row as missing_bodies, NOT protected_bodies
    let empty_cid = repo::contents::store(
        &conn,
        &repo::contents::ContentInput {
            extraction_source: "rss",
            content_html: None,
            body_text: "",
            images: &[],
            fulltext_extracted: false,
            base_url: None,
        },
    )
    .unwrap()
    .0;
    let nonempty_cid = content(&conn, "nonempty", "Real text");
    let _empty_art = article(
        &conn,
        bound_local,
        Some("g-empty-c"),
        "Empty Content Row",
        Some(empty_cid),
        false,
        None,
        1_700_000_001_000,
    );
    let _nonempty_art = article(
        &conn,
        bound_local,
        Some("g-nonempty-c"),
        "Nonempty Content Row",
        Some(nonempty_cid),
        false,
        None,
        1_700_000_002_000,
    );
    let backup = files.backup("empty-body-preview");
    portable_v3::export_v3(&conn, &backup).unwrap();
    let preview = portable_v3::preview_v3(&backup).unwrap();
    // 3 articles total: `art` (released body = None), `_empty_art` (empty contents row), `_nonempty_art` (real text)
    assert_eq!(preview.articles, 3);
    assert_eq!(preview.protected_bodies, 1);
    assert_eq!(preview.missing_bodies, 2);
}

#[test]
fn query_plans_without_analyze_and_single_pass_counts_preserve_contracts() {
    let files = Files::new("query-plans-no-analyze");
    let conn = storage::open(&files.database("query-plans-no-analyze")).unwrap();

    // 1. Redundant idx_alias_lookup must be absent; alias lookup must hit covering UNIQUE autoindex.
    let has_alias_lookup: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_alias_lookup'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        has_alias_lookup, 0,
        "redundant idx_alias_lookup must be pruned"
    );

    let explain = |sql: &str| -> String {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        stmt.query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(|r| r.unwrap())
            .collect::<Vec<_>>()
            .join(" | ")
    };

    // Strictly NO ANALYZE — matches production storage::connection::open.
    let alias_plan = explain(
        "SELECT DISTINCT article_id FROM article_aliases WHERE feed_id=1 AND kind='guid' AND value='g-1' ORDER BY article_id",
    );
    assert!(
        alias_plan.contains("COVERING INDEX sqlite_autoindex_article_aliases_1"),
        "alias lookup plan must use covering UNIQUE index: {alias_plan}"
    );
    assert!(!alias_plan.contains("SCAN article_aliases"), "{alias_plan}");

    let keyset_all = explain(
        "SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id WHERE (f.active=1 OR a.is_starred=1) AND (a.published_at_ms,a.id)<(1700000000000,10) ORDER BY a.published_at_ms DESC,a.id DESC LIMIT 50",
    );
    assert!(
        keyset_all.contains("idx_articles_published"),
        "{keyset_all}"
    );
    assert!(!keyset_all.contains("SCAN a"), "{keyset_all}");
    assert!(!keyset_all.contains("TEMP B-TREE"), "{keyset_all}");

    let keyset_feed = explain(
        "SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id WHERE (f.active=1 OR a.is_starred=1) AND a.feed_id=1 AND (a.published_at_ms,a.id)<(1700000000000,10) ORDER BY a.published_at_ms DESC,a.id DESC LIMIT 50",
    );
    assert!(
        keyset_feed.contains("idx_articles_feed_published"),
        "{keyset_feed}"
    );
    assert!(!keyset_feed.contains("SCAN a"), "{keyset_feed}");
    assert!(!keyset_feed.contains("TEMP B-TREE"), "{keyset_feed}");

    let keyset_unread = explain(
        "SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id WHERE (f.active=1 OR a.is_starred=1) AND a.is_read=0 AND (a.published_at_ms,a.id)<(1700000000000,10) ORDER BY a.published_at_ms DESC,a.id DESC LIMIT 50",
    );
    assert!(
        keyset_unread.contains("idx_articles_unread"),
        "{keyset_unread}"
    );
    assert!(!keyset_unread.contains("SCAN a"), "{keyset_unread}");
    assert!(!keyset_unread.contains("TEMP B-TREE"), "{keyset_unread}");

    let keyset_starred = explain(
        "SELECT a.id FROM articles a JOIN feeds f ON f.id=a.feed_id LEFT JOIN folders fo ON fo.id=f.folder_id WHERE (f.active=1 OR a.is_starred=1) AND a.is_starred=1 AND (a.published_at_ms,a.id)<(1700000000000,10) ORDER BY a.published_at_ms DESC,a.id DESC LIMIT 50",
    );
    assert!(
        keyset_starred.contains("idx_articles_starred"),
        "{keyset_starred}"
    );
    assert!(!keyset_starred.contains("SCAN a"), "{keyset_starred}");
    assert!(!keyset_starred.contains("TEMP B-TREE"), "{keyset_starred}");

    let retention_plan = explain(
        "SELECT id,body_retention_since_ms FROM articles WHERE body_retention_since_ms IS NOT NULL AND (content_id IS NOT NULL OR rss_content_id IS NOT NULL) AND (body_retention_since_ms,id)>(-1,0) AND body_retention_since_ms<=1700000000000 ORDER BY body_retention_since_ms,id LIMIT 64",
    );
    assert!(
        retention_plan.contains("idx_articles_retention"),
        "{retention_plan}"
    );
    assert!(
        !retention_plan.contains("SCAN articles"),
        "{retention_plan}"
    );

    let recycle_plan = explain("SELECT 1 FROM articles WHERE content_id=1 OR rss_content_id=1");
    assert!(
        recycle_plan.contains("idx_articles_content"),
        "{recycle_plan}"
    );
    assert!(
        recycle_plan.contains("idx_articles_rss_content"),
        "{recycle_plan}"
    );
    assert!(!recycle_plan.contains("SCAN articles"), "{recycle_plan}");

    // 2. Single-pass counts_snapshot_with_layout parity across active, empty, inactive+starred, and layout filters.
    let f_art = repo::folders::create(&conn, "Tech", ContentLayout::Article).unwrap();
    let f_soc = repo::folders::create(&conn, "Social", ContentLayout::Social).unwrap();
    let feed_active = feed(&conn, Some(f_art), "https://p.test/active.xml", "Active");
    let feed_empty = feed(&conn, Some(f_art), "https://p.test/empty.xml", "Empty");
    let feed_social = feed(&conn, Some(f_soc), "https://p.test/social.xml", "Social");
    let feed_inactive_star = feed(&conn, Some(f_art), "https://p.test/retired.xml", "Retired");

    let today_start = 1_750_000_000_000i64;
    let today_end = today_start + 86_400_000;
    let a1 = article(
        &conn,
        feed_active,
        Some("a1"),
        "A1",
        None,
        false,
        None,
        today_start + 1000,
    );
    let a2 = article(
        &conn,
        feed_active,
        Some("a2"),
        "A2",
        None,
        false,
        None,
        today_start - 1000,
    );
    let _s1 = article(
        &conn,
        feed_social,
        Some("s1"),
        "S1",
        None,
        false,
        None,
        today_start + 2000,
    );
    let r_star = article(
        &conn,
        feed_inactive_star,
        Some("r1"),
        "R1",
        None,
        false,
        None,
        today_start + 3000,
    );
    let _r_norm = article(
        &conn,
        feed_inactive_star,
        Some("r2"),
        "R2",
        None,
        false,
        None,
        today_start + 4000,
    );

    repo::articles::set_read(&conn, a2, true, 1, false).unwrap();
    repo::articles::set_starred(&conn, a1, true, 1, false).unwrap();
    repo::articles::set_starred(&conn, r_star, true, 1, false).unwrap();
    repo::feeds::set_active(&conn, feed_inactive_star, false).unwrap();

    let snap_art = repo::articles::counts_snapshot_with_layout(
        &conn,
        Some(ContentLayout::Article),
        (today_start, today_end),
    )
    .unwrap();
    // All active feeds + inactive feed with starred article appear in `feeds` (even feed_empty with 0 articles)
    assert_eq!(snap_art.feeds.len(), 4);
    assert_eq!(
        snap_art
            .feeds
            .iter()
            .find(|x| x.feed_id == feed_empty)
            .unwrap()
            .total,
        0
    );
    // Scoped buckets only include layout=Article rows with total > 0 (feed_active: 2 + feed_inactive_star: 1 starred)
    assert_eq!(snap_art.scope_all.total, 3);
    assert_eq!(snap_art.scope_all.unread, 2);
    assert_eq!(snap_art.scope_all.starred, 2);
    assert_eq!(snap_art.scope_all.today, 2);
    assert_eq!(snap_art.scope_folders.len(), 1);
    assert_eq!(snap_art.scope_folders[0].0, f_art);
    assert_eq!(snap_art.scope_folders[0].1.total, 3);
    assert_eq!(snap_art.scope_feeds.len(), 2);
    assert!(snap_art
        .scope_feeds
        .iter()
        .all(|(id, _)| *id != feed_empty && *id != feed_social));
}
