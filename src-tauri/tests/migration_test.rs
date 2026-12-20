//! Current format initialization, refusal and recoverability replace historical upgrade fixtures.
mod common;
use app_lib::storage;
use common::v3_harness as db;
use rusqlite::Connection;

#[test]
fn old_database_is_rejected_without_changing_its_bytes_or_data() {
    let path = common::unique_db_path("old_format_refusal");
    let _guard = common::TempDbGuard::new(path.clone());
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE legacy(value TEXT); INSERT INTO legacy VALUES('keep me'); PRAGMA user_version=34;").unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let err = db::open(&path).unwrap_err();
    assert_eq!(err.code, "unsupportedDatabase");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let conn =
        Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        conn.query_row("SELECT value FROM legacy", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "keep me"
    );
}

#[test]
fn new_format_reopen_preserves_current_entities_and_pending_intent() {
    let path = common::unique_db_path("current_format_reopen");
    let _guard = common::TempDbGuard::new(path.clone());
    let conn = db::open(&path).unwrap();
    let folder = db::create_folder(&conn, "Current", "article").unwrap();
    let feed = db::insert_feed(
        &conn,
        "https://example.invalid/rss",
        None,
        "source",
        None,
        folder,
        "inherit",
        false,
        false,
    )
    .unwrap();
    let (aid, _) = db::upsert_article_with_feed(
        &conn,
        feed,
        &db::NewArticle {
            guid: "guid".into(),
            url: Some("https://example.invalid/post".into()),
            title: "article".into(),
            author: None,
            summary: None,
            content_html: None,
            body_text: String::new(),
            image_url: None,
            enclosure_url: None,
            enclosure_mime: None,
            duration_sec: None,
            published_at: None,
            source: "direct".into(),
        },
        false,
    )
    .unwrap();
    db::set_read_with_enqueue(&conn, aid, true).unwrap();
    let before = db::take_sync_queue(&conn).unwrap().remove(0).id;
    drop(conn);
    let conn = db::open(&path).unwrap();
    assert!(db::get_article(&conn, aid).unwrap().unwrap().is_read);
    assert_eq!(db::take_sync_queue(&conn).unwrap()[0].id, before);
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        storage::SCHEMA_VERSION
    );
    assert_eq!(
        conn.pragma_query_value(None, "application_id", |r| r.get::<_, i64>(0))
            .unwrap(),
        storage::APPLICATION_ID
    );
}

#[test]
fn manual_current_backup_can_be_opened_with_saved_body_and_archived_source() {
    let path = common::unique_db_path("current_backup_restore");
    let _guard = common::TempDbGuard::new(path.clone());
    let conn = db::open(&path).unwrap();
    let folder = db::create_folder(&conn, "Archive", "article").unwrap();
    let feed = db::insert_feed(
        &conn,
        "https://example.invalid/rss",
        None,
        "source",
        None,
        folder,
        "inherit",
        false,
        false,
    )
    .unwrap();
    let (aid, _) = db::upsert_article_with_feed(
        &conn,
        feed,
        &db::NewArticle {
            guid: "guid".into(),
            url: Some("https://example.invalid/saved".into()),
            title: "saved".into(),
            author: None,
            summary: None,
            content_html: Some("<p>saved body</p>".into()),
            body_text: "saved body".into(),
            image_url: None,
            enclosure_url: None,
            enclosure_mime: None,
            duration_sec: None,
            published_at: None,
            source: "direct".into(),
        },
        false,
    )
    .unwrap();
    db::set_starred(&conn, aid, true).unwrap();
    app_lib::commands::record_feed_deletion(&conn, feed).unwrap();
    let info = db::create_manual_backup(&conn).unwrap();
    let snapshot = std::path::PathBuf::from(info.path);
    let _backup_guard = common::TempDbGuard::new(snapshot.clone());
    let restored = db::open(&snapshot).unwrap();
    let saved = db::get_article(&restored, aid).unwrap().unwrap();
    assert!(saved.is_starred && saved.retained);
    assert_eq!(saved.content_html.as_deref(), Some("<p>saved body</p>"));
    assert!(db::list_feeds(&restored).unwrap().is_empty());
    assert_eq!(db::list_article_sources(&restored).unwrap().len(), 1);
}

#[test]
fn current_schema_constraints_and_foreign_keys_hold_after_reopen() {
    let path = common::unique_db_path("current_schema_constraints");
    let _guard = common::TempDbGuard::new(path.clone());
    let conn = db::open(&path).unwrap();
    assert_eq!(
        conn.pragma_query_value(None, "foreign_keys", |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    let folder = db::create_folder(&conn, "Current", "article").unwrap();
    let feed = db::insert_feed(
        &conn,
        "https://current.invalid/rss",
        None,
        "Current",
        None,
        folder,
        "inherit",
        false,
        false,
    )
    .unwrap();
    let defaults: (String, String) = conn
        .query_row(
            "SELECT summary_mode,translate_mode FROM folders WHERE id=?1",
            [folder],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(defaults, ("inherit".into(), "inherit".into()));
    for table in ["feeds", "folders"] {
        assert!(conn
            .execute(&format!("UPDATE {table} SET summary_mode='invalid'"), [])
            .is_err());
        assert!(conn
            .execute(&format!("UPDATE {table} SET translate_mode='invalid'"), [])
            .is_err());
    }
    assert!(conn.execute("INSERT INTO articles(feed_id,source_guid,title,title_norm,image_source,published_at_ms,published_at_source,first_seen_at_ms,fetched_at_ms) VALUES(?1,'bad-cover','bad','bad','unknown',1,'feed',1,1)", [feed]).is_err());
    assert!(conn
        .execute(
            "INSERT INTO articles(feed_id,source_guid,title,title_norm,published_at_ms,published_at_source,first_seen_at_ms,fetched_at_ms) VALUES(99999,'bad','bad','bad',1,'feed',1,1)",
            []
        )
        .is_err());
    assert!(conn.execute("INSERT INTO subscription_outbox(account_generation,account_key,action,feed_url,feed_url_norm,created_at_ms,updated_at_ms) VALUES(0,'x','invalid','x','x',1,1)",[]).is_err());
    assert!(conn
        .execute(
            "INSERT INTO sync_queue(article_id,account_generation,field,desired_state,status,created_at_ms,updated_at_ms) VALUES(1,0,'read',1,'invalid',1,1)",
            []
        )
        .is_err());
    assert!(conn
        .prepare("SELECT rowid FROM articles_fts WHERE articles_fts MATCH 'current'")
        .is_ok());
    drop(conn);
    let conn = db::open(&path).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r
            .get::<_, i64>(
            0
        ))
        .unwrap(),
        0
    );
}

#[test]
fn foreign_application_id_and_future_schema_are_read_only_rejected() {
    for (tag, version, app_id) in [
        ("foreign", 1, 17),
        ("legacy_v2", 1, 1_179_796_018),
        ("future", 2, storage::APPLICATION_ID),
    ] {
        let path = common::unique_db_path(tag);
        let _guard = common::TempDbGuard::new(path.clone());
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE retained(value TEXT);INSERT INTO retained VALUES('keep');",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
        conn.pragma_update(None, "application_id", app_id).unwrap();
        drop(conn);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(db::open(&path).unwrap_err().code, "unsupportedDatabase");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn pre_provenance_current_format_is_read_only_rejected() {
    let path = common::unique_db_path("pre_provenance_format");
    let _guard = common::TempDbGuard::new(path.clone());
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE articles(id INTEGER PRIMARY KEY,image_url TEXT);INSERT INTO articles VALUES(1,'keep.png');PRAGMA application_id=1179796019;PRAGMA user_version=1;").unwrap();
    drop(conn);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(db::open(&path).unwrap_err().code, "unsupportedDatabase");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn pre_remote_origin_format_is_read_only_rejected() {
    let path = common::unique_db_path("pre_remote_origin_format");
    let _guard = common::TempDbGuard::new(path.clone());
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE articles(id INTEGER PRIMARY KEY,image_source TEXT);INSERT INTO articles VALUES(1,'remote');PRAGMA application_id=1179796019;PRAGMA user_version=1;").unwrap();
    drop(conn);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(db::open(&path).unwrap_err().code, "unsupportedDatabase");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}
