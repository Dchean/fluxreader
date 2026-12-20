//! Portable v5 round-trip, sensitive-data exclusion and no-write rejection paths.
mod common;

use app_lib::services::portable;
use common::v3_harness as db;
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use std::path::PathBuf;

struct TestFiles {
    root: PathBuf,
}

impl TestFiles {
    fn new() -> Self {
        let db_path = common::unique_db_path("portable_v5");
        let root = db_path.with_extension("files");
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn db(&self) -> PathBuf {
        self.root.join("library.db")
    }
    fn backup(&self) -> PathBuf {
        self.root.join("library.flxb")
    }
}

impl Drop for TestFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn settings(connection: &Connection, values: serde_json::Value) {
    db::set_setting(connection, "app_settings", &values.to_string()).unwrap();
}

fn add_source(connection: &Connection, folder: i64, url: &str, title: &str) -> i64 {
    db::insert_feed(
        connection,
        url,
        Some("https://example.test/"),
        title,
        None,
        folder,
        "inherit",
        false,
        false,
    )
    .unwrap()
}

fn add_article(connection: &Connection, feed: i64, guid: &str, title: &str, starred: bool) -> i64 {
    let article = db::NewArticle {
        guid: guid.into(),
        url: Some(format!("https://example.test/{guid}")),
        title: title.into(),
        author: Some("Portable author".into()),
        summary: Some("RSS summary".into()),
        content_html: Some("<p>Portable body</p>".into()),
        body_text: "Portable body".into(),
        image_url: Some("https://example.test/cover.png".into()),
        enclosure_url: Some("https://example.test/audio.mp3".into()),
        enclosure_mime: Some("audio/mpeg".into()),
        duration_sec: Some(91),
        published_at: Some("2026-12-01T12:00:00Z".into()),
        source: "direct".into(),
    };
    let (id, _) = db::upsert_article_with_feed(connection, feed, &article, false).unwrap();
    db::set_read(connection, id, true).unwrap();
    db::set_starred(connection, id, starred).unwrap();
    id
}

fn raw_setting(connection: &Connection, key: &str) -> Option<String> {
    connection
        .query_row("SELECT value FROM settings WHERE key=?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .unwrap()
}

fn make_library(connection: &Connection) -> (i64, i64, i64, i64) {
    let folder = db::create_folder(connection, "Portable category", "image").unwrap();
    db::set_folder_ai_modes(
        connection,
        folder,
        Some(db::FeedAiMode::On),
        Some(db::FeedAiMode::Off),
    )
    .unwrap();
    let active = add_source(
        connection,
        folder,
        "https://example.test/active.xml",
        "Active source",
    );
    db::set_feed_ai_modes(
        connection,
        active,
        Some(db::FeedAiMode::Off),
        Some(db::FeedAiMode::On),
    )
    .unwrap();
    let active_article = add_article(connection, active, "active-guid", "Active article", false);
    let retained = add_source(
        connection,
        folder,
        "https://example.test/retained.xml",
        "Retained source",
    );
    let favorite = add_article(
        connection,
        retained,
        "favorite-guid",
        "Retained favorite",
        true,
    );
    let dropped = add_article(
        connection,
        retained,
        "dropped-guid",
        "Retained unstarred",
        false,
    );
    db::delete_feed(connection, retained).unwrap();
    assert!(
        db::get_article(connection, favorite)
            .unwrap()
            .unwrap()
            .is_starred
    );
    assert!(db::get_article(connection, dropped).unwrap().is_none());
    db::set_article_ai_fields(
        connection,
        favorite,
        Some("SECRET_AI_SUMMARY"),
        Some("SECRET_AI_TRANSLATION"),
    )
    .unwrap();
    connection.execute(
        "INSERT INTO ai_segments(article_id,product,signature,segment_index,content,created_at_ms) VALUES(?1,'translation','signature',0,'SECRET_AI_SEGMENT',1)",
        [favorite],
    ).unwrap();
    (folder, active, active_article, favorite)
}

#[test]
fn v5_roundtrip_restores_library_settings_and_safe_connection_suggestion() {
    let files = TestFiles::new();
    let connection = db::open(&files.db()).unwrap();
    let (folder, active, active_article, favorite) = make_library(&connection);
    settings(
        &connection,
        json!({
            "fontSize": 21,
            "startupView": "starred",
        "syncMode": "direct",
            "readBodyRetentionDays": 30,
            "autoStart": false,
            "closePromptShown": false
        }),
    );
    db::set_setting(&connection, "sync_protocol", "greader").unwrap();
    db::set_setting(
        &connection,
        "greader_endpoint",
        "https://reader.example/api/",
    )
    .unwrap();
    db::set_setting(&connection, "greader_username", "portable-user").unwrap();
    db::set_setting(&connection, "greader_password", "SECRET_GREADER_PASSWORD").unwrap();
    db::set_setting(&connection, "miniflux_token", "SECRET_MINIFLUX_TOKEN").unwrap();
    db::set_setting(
        &connection,
        "ai_config",
        r#"{"apiKey":"SECRET_AI_KEY","model":"private-model"}"#,
    )
    .unwrap();
    connection
        .execute(
            "UPDATE articles SET remote_id=9021,remote_origin_feed_id=44 WHERE id=?1",
            [active_article],
        )
        .unwrap();
    connection
        .execute("UPDATE feeds SET remote_id=44 WHERE id=?1", [active])
        .unwrap();
    db::enqueue_sync(&connection, Some(active_article), None, "read", None).unwrap();
    db::enqueue_subscribe(
        &connection,
        1,
        "old-account",
        "https://old.example/rss",
        None,
        None,
    )
    .unwrap();

    let info = portable::export_v3(&connection, &files.backup()).unwrap();
    let bytes = std::fs::read(files.backup()).unwrap();
    assert!(bytes.starts_with(b"FLUXREADER-BK5\0\0"));
    for secret in [
        "SECRET_GREADER_PASSWORD",
        "SECRET_MINIFLUX_TOKEN",
        "SECRET_AI_KEY",
        "SECRET_AI_SUMMARY",
        "SECRET_AI_TRANSLATION",
        "SECRET_AI_SEGMENT",
    ] {
        assert!(
            !String::from_utf8_lossy(&bytes).contains(secret),
            "portable bytes must exclude {secret}"
        );
    }
    let preview = portable::preview_v3(&files.backup()).unwrap();
    assert_eq!(preview.digest, info.digest);
    assert_eq!(preview.format, 5);
    assert_eq!(preview.sources, 2);
    assert_eq!(preview.articles, 2);
    assert_eq!(preview.starred, 1);
    assert_eq!(preview.protected_bodies, 2);
    assert_eq!(preview.missing_bodies, 0);

    settings(
        &connection,
        json!({"fontSize": 16, "syncMode": "follow_remote", "autoStart": true, "closePromptShown": true}),
    );
    db::set_setting(&connection, "sync_protocol", "fever").unwrap();
    db::set_setting(&connection, "greader_endpoint", "https://old.example/").unwrap();
    db::set_setting(&connection, "greader_username", "old-user").unwrap();
    db::set_setting(&connection, "greader_password", "TARGET_PASSWORD").unwrap();
    db::set_setting(&connection, "miniflux_token", "TARGET_TOKEN").unwrap();
    db::set_setting(&connection, "ai_config", r#"{"apiKey":"TARGET_AI_KEY"}"#).unwrap();
    db::set_last_sync_ts(&connection, 991).unwrap();
    db::set_last_sync_entry_id(&connection, 77).unwrap();
    db::set_fever_history_pending(&connection, 10).unwrap();
    db::set_setting(&connection, "endpoint_resolved", "https://old.example/").unwrap();
    db::set_setting(&connection, "sync_generation", "8").unwrap();
    let result = portable::restore_v3(&connection, &files.backup(), &preview.digest).unwrap();
    assert_eq!(result.digest, preview.digest);
    assert_eq!(result.articles, 2);
    assert_eq!(db::sync_generation(&connection).unwrap(), 9);

    let restored = db::get_article(&connection, favorite).unwrap().unwrap();
    assert!(restored.is_starred && restored.retained);
    assert!(restored
        .content_html
        .as_deref()
        .is_some_and(|html| html.contains("Portable body")));
    assert_eq!(restored.ai_summary, None);
    assert_eq!(restored.translated_content, None);
    assert_eq!(
        connection
            .query_row(
                "SELECT remote_id,remote_origin_feed_id FROM articles WHERE id=?1",
                [active_article],
                |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?)),
            )
            .unwrap(),
        (None, None)
    );
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM ai_segments", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM sync_queue", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM subscription_outbox", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM tombstones", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(raw_setting(&connection, "greader_password"), None);
    assert_eq!(raw_setting(&connection, "miniflux_token"), None);
    assert_eq!(raw_setting(&connection, "ai_config"), None);
    assert_eq!(raw_setting(&connection, "sync_protocol"), None);
    assert_eq!(db::last_sync_ts(&connection).unwrap(), 0);
    assert_eq!(db::last_sync_entry_id(&connection).unwrap(), 0);
    assert_eq!(
        db::fever_history_state(&connection).unwrap(),
        db::FeverHistoryState::Unknown
    );
    assert_eq!(raw_setting(&connection, "endpoint_resolved"), None);
    let settings: serde_json::Value = serde_json::from_str(
        &db::get_setting(&connection, "app_settings")
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(settings["fontSize"], 21);
    assert_eq!(settings["syncMode"], "local_direct");
    assert_eq!(settings["autoStart"], true);
    assert_eq!(settings["closePromptShown"], true);
    let pending = app_lib::connection_suggestion::read_pending_suggestion(&connection)
        .unwrap()
        .unwrap();
    assert_eq!(pending.connection.sync_protocol.as_deref(), Some("greader"));
    assert_eq!(
        pending.connection.greader_endpoint.as_deref(),
        Some("https://reader.example/api/")
    );
    assert_eq!(
        pending.connection.greader_username.as_deref(),
        Some("portable-user")
    );
    assert!(raw_setting(&connection, "pending_connection_config")
        .unwrap()
        .contains("portable-user"));
    assert!(!raw_setting(&connection, "pending_connection_config")
        .unwrap()
        .contains("password"));
    assert_eq!(db::list_folders(&connection).unwrap()[0].id, folder);
}

#[test]
fn v5_restore_rejects_changed_digest_and_corruption_without_mutating_library() {
    let files = TestFiles::new();
    let connection = db::open(&files.db()).unwrap();
    let (folder, _, _, _) = make_library(&connection);
    let info = portable::export_v3(&connection, &files.backup()).unwrap();
    let original_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM articles", [], |row| row.get(0))
        .unwrap();
    let error = portable::restore_v3(&connection, &files.backup(), &"0".repeat(64)).unwrap_err();
    assert_eq!(error.code.as_str(), "stalePreview");
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM articles", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        original_count
    );
    let mut bytes = std::fs::read(files.backup()).unwrap();
    let position = bytes
        .windows(12)
        .position(|window| window == b"Portable cat")
        .unwrap();
    bytes[position] = b'X';
    std::fs::write(files.backup(), bytes).unwrap();
    let error = portable::preview_v3(&files.backup()).unwrap_err();
    assert_eq!(error.code.as_str(), "portableFormat");
    assert!(portable::restore_v3(&connection, &files.backup(), &info.digest).is_err());
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM articles", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        original_count
    );
    assert_eq!(db::list_folders(&connection).unwrap()[0].id, folder);
}

#[test]
fn v4_magic_is_explicitly_rejected_as_portable_format() {
    let files = TestFiles::new();
    let mut old = std::fs::File::create(files.backup()).unwrap();
    use std::io::Write;
    old.write_all(b"FLUXREADER-BK4\0\0").unwrap();
    drop(old);
    let error = portable::preview_v3(&files.backup()).unwrap_err();
    assert_eq!(error.code.as_str(), "portableFormat");
}

#[test]
fn v5_export_strips_endpoint_userinfo_and_rejects_tampered_userinfo_header() {
    use sha2::{Digest, Sha256};

    let files = TestFiles::new();
    let connection = db::open(&files.db()).unwrap();
    let _ = make_library(&connection);

    // 模拟历史脏库或绕过写入口直接落入 settings 的带 userinfo endpoint
    db::set_setting(&connection, "sync_protocol", "greader").unwrap();
    db::set_setting(
        &connection,
        "greader_endpoint",
        "https://alice:SUPER_SECRET_URL_PASS@reader.example/api/",
    )
    .unwrap();
    db::set_setting(&connection, "greader_username", "alice").unwrap();
    db::set_setting(&connection, "greader_password", "DPAPI_ONLY_PW").unwrap();

    let info = portable::export_v3(&connection, &files.backup()).unwrap();
    let bytes = std::fs::read(files.backup()).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        !text.contains("SUPER_SECRET_URL_PASS"),
        "导出 .flxb 不得泄露 URL userinfo 中的密码"
    );
    assert!(
        !text.contains("alice:SUPER_SECRET_URL_PASS@"),
        "导出 .flxb 不得残留 userinfo authority"
    );

    let restored_db = db::open(&files.root.join("restored.db")).unwrap();
    portable::restore_v3(&restored_db, &files.backup(), &info.digest).unwrap();
    let pending = app_lib::connection_suggestion::read_pending_suggestion(&restored_db)
        .unwrap()
        .expect("剥离 userinfo 后应保留干净的连接建议");
    assert_eq!(
        pending.connection.greader_endpoint.as_deref(),
        Some("https://reader.example/api/")
    );

    // 构造 SHA-256 校验完全合法、但 header.connection.greader_endpoint 内嵌 userinfo 的 .flxb
    let tampered_path = files.root.join("tampered-userinfo.flxb");
    let defaults = app_lib::contract::default_settings_json();
    let mut portable_settings = serde_json::Map::new();
    for descriptor in app_lib::contract::setting_descriptors() {
        if descriptor.scope == app_lib::contract::SettingScope::Portable {
            portable_settings.insert(
                descriptor.key.clone(),
                defaults
                    .get(&descriptor.key)
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            );
        }
    }
    let header_block = serde_json::to_vec(&json!([{
        "kind": "header",
        "data": {
            "format": 5,
            "created_at_ms": 1_700_000_000_000_i64,
            "settings": portable_settings,
            "connection": {
                "sync_protocol": "greader",
                "greader_endpoint": "https://alice:LEAKED_SECRET@reader.example/api/",
                "greader_username": "alice"
            }
        }
    }]))
    .unwrap();
    let magic = b"FLUXREADER-BK5\0\0";
    let len_bytes = (header_block.len() as u32).to_le_bytes();
    let block_hash = Sha256::digest(&header_block);
    let mut file_digest = Sha256::new();
    file_digest.update(magic);
    file_digest.update(len_bytes);
    file_digest.update(&header_block);
    file_digest.update(block_hash);
    let hex_digest = format!("{:x}", file_digest.finalize());
    let mut out = Vec::new();
    out.extend_from_slice(magic);
    out.extend_from_slice(&len_bytes);
    out.extend_from_slice(&header_block);
    out.extend_from_slice(&block_hash);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(hex_digest.as_bytes());
    std::fs::write(&tampered_path, &out).unwrap();

    let preview_err = portable::preview_v3(&tampered_path).unwrap_err();
    assert_eq!(preview_err.code.as_str(), "portableFormat");
    let restore_err = portable::restore_v3(&restored_db, &tampered_path, &hex_digest).unwrap_err();
    assert_eq!(restore_err.code.as_str(), "portableFormat");
}
