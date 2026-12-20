//! OPT-001（审计 F01）：可靠 outbox 操作身份端到端回归。
//!
//! 场景（与任务卡验收伪码同构）：
//!   ① 取旧队列快照 → 本地新操作入队（read→unread / star→unstar）→ 旧推送
//!      计划按旧 id 确认（prune_sync）→ 新用户意图必须仍在队列；
//!   ② 队列清空后再入队、关闭重开数据库后，操作 id 不复用。
//!
//! 修前（v17 sync_queue 为普通 INTEGER PRIMARY KEY）两个场景都会翻车：替换
//! 入队复用被删行空出的最大 ROWID，旧计划的按 id 确认会误删新的用户意图。
//! v18 起 sync_queue 为 AUTOINCREMENT（sqlite_sequence 由 SQLite 自动维护，
//! 见 src/db/migrations.rs），本文件用生产 db API 锁定该契约。
//!
//! 运行：cargo test --test outbox_identity_e2e

mod common;
mod mock_greader;

use app_lib::storage::repo::sync_state;
use app_lib::sync;
use common::v3_harness as db;
use mock_greader::MockGReader;
use std::sync::Arc;
use tokio::sync::Mutex;

/// 生产 open 路径建库 + 一篇本地文章（FK 已开，队项可绑定 article）。
fn setup(name: &str) -> (rusqlite::Connection, std::path::PathBuf, i64) {
    let tmp = common::unique_db_path(&format!("outbox_{name}"));
    let _ = std::fs::remove_file(&tmp);
    let conn = db::open(&tmp).expect("open db");
    let folder = db::create_folder(&conn, "F", "article").unwrap();
    let feed = db::insert_feed(
        &conn,
        "https://f.example/rss",
        None,
        "F",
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
            guid: "g1".into(),
            url: Some("https://f.example/post/1".into()),
            title: "t".into(),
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
    (conn, tmp, aid)
}

/// 取当前队列里唯一的待推项（v3 CAS 确认对象）。
fn sole_queue_item(conn: &rusqlite::Connection) -> sync_state::QueueItem {
    let mut items = sync_state::list_active_for_generation(conn, 0).unwrap();
    assert_eq!(items.len(), 1, "本步必须恰好一条待推项");
    items.remove(0)
}

/// ① read→unread：旧快照在网络往返后确认，v3 CAS（id + generation + desired_state + updated_at_ms）
/// 必须拒绝陈旧确认，不得误删新的 unread 意图。
#[test]
fn read_to_unread_replacement_survives_stale_confirmation() {
    let (conn, tmp, aid) = setup("read_unread");

    // 旧队列快照：本地标读入队
    db::set_read_with_enqueue(&conn, aid, true).unwrap();
    let old = sole_queue_item(&conn);
    assert_eq!(old.field, "read");
    assert!(old.desired_state);

    // 网络期间用户又标为未读：v3 原子覆盖 desired_state 并单调递增 updated_at_ms
    db::set_read_with_enqueue(&conn, aid, false).unwrap();
    let fresh = sole_queue_item(&conn);
    assert_eq!(fresh.field, "read");
    assert!(!fresh.desired_state);
    assert!(fresh.updated_at_ms > old.updated_at_ms);

    // 旧计划返回后按旧快照 CAS 确认：必须返回 false，新意图存活
    assert!(!sync_state::acknowledge(&conn, &old).unwrap());
    let after = sole_queue_item(&conn);
    assert_eq!(after.updated_at_ms, fresh.updated_at_ms);
    assert!(!after.desired_state);

    // 本地状态与队列语义一致（未读）
    let is_read: i64 = conn
        .query_row("SELECT is_read FROM articles WHERE id = ?1", [aid], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(is_read, 0, "本地已读状态必须为未读");
    drop(conn);
    std::fs::remove_file(&tmp).expect("清理临时库失败");
}

/// ① star→unstar：同一断言链的收藏半边。
#[test]
fn star_to_unstar_replacement_survives_stale_confirmation() {
    let (conn, tmp, aid) = setup("star_unstar");

    db::set_starred_with_enqueue(&conn, aid, true).unwrap();
    let old = sole_queue_item(&conn);
    assert_eq!(old.field, "star");
    assert!(old.desired_state);

    db::set_starred_with_enqueue(&conn, aid, false).unwrap();
    let fresh = sole_queue_item(&conn);
    assert_eq!(fresh.field, "star");
    assert!(!fresh.desired_state);
    assert!(fresh.updated_at_ms > old.updated_at_ms);

    assert!(!sync_state::acknowledge(&conn, &old).unwrap());
    let after = sole_queue_item(&conn);
    assert_eq!(after.updated_at_ms, fresh.updated_at_ms);
    assert!(!after.desired_state);

    let is_starred: i64 = conn
        .query_row(
            "SELECT is_starred FROM articles WHERE id = ?1",
            [aid],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(is_starred, 0, "本地收藏状态必须为未收藏");
    drop(conn);
    std::fs::remove_file(&tmp).expect("清理临时库失败");
}

/// ② 空队列清空后再入队 / 关闭重开数据库后，id 与 CAS 时间戳均严格单调。
#[test]
fn ids_not_reused_after_queue_drained_or_db_reopened() {
    let (conn, tmp, aid) = setup("drain_reopen");

    db::set_starred_with_enqueue(&conn, aid, true).unwrap();
    let first = sole_queue_item(&conn);
    db::set_starred_with_enqueue(&conn, aid, false).unwrap();
    let second = sole_queue_item(&conn);
    assert!(second.updated_at_ms > first.updated_at_ms);

    assert!(sync_state::acknowledge(&conn, &second).unwrap());
    assert!(db::take_sync_queue(&conn).unwrap().is_empty(), "队列已清空");

    db::set_read_with_enqueue(&conn, aid, true).unwrap();
    let third = sole_queue_item(&conn);
    assert!(third.id > second.id);

    drop(conn);
    let conn = db::open(&tmp).expect("reopen db");
    db::set_read_with_enqueue(&conn, aid, false).unwrap();
    let fourth = sole_queue_item(&conn);
    assert!(fourth.updated_at_ms > third.updated_at_ms);
    assert!(!sync_state::acknowledge(&conn, &third).unwrap());
    drop(conn);
    std::fs::remove_file(&tmp).expect("清理临时库失败");
}

/// ③ OPT-018 A-2：未发送的文章级 `sync_queue` 行在关闭并重开 DB 后仍存在，
/// 且仍能被真实推送计划消费。
///
/// 判别力：断言只读重开后的连接（不依赖进程内缓存/上一连接的内存状态）；
/// 若入队未落盘、重开即丢行，或 `plan_push` 只消费进程内快照，本用例必红。
/// 推送走生产 `push_states_now`（锁内 `plan_push` → mock edit-tag → 成功出队），
/// 远端状态与队列清空双向验证。
#[tokio::test]
async fn unsent_sync_queue_row_survives_reopen_and_is_consumed_by_push() {
    let server = MockGReader::start().await.expect("start mock server");
    let tmp = common::unique_db_path("outbox_restart_push");
    let _guard = common::TempDbGuard::new(tmp.clone());
    let _ = std::fs::remove_file(&tmp);

    let remote_id;
    let aid;
    {
        let conn = db::open(&tmp).expect("open db");
        db::set_setting(&conn, "greader_endpoint", &server.url()).unwrap();
        db::set_setting(&conn, "greader_username", "test").unwrap();
        db::set_setting(&conn, "greader_password", "test-token").unwrap();
        let folder = db::create_folder(&conn, "F", "article").unwrap();
        let feed = db::insert_feed(
            &conn,
            "https://f.example/rss",
            None,
            "F",
            None,
            folder,
            "inherit",
            false,
            false,
        )
        .unwrap();
        db::set_feed_remote_id(&conn, feed, 10).unwrap();
        aid = db::upsert_article_with_feed(
            &conn,
            feed,
            &db::NewArticle {
                guid: "g-restart".into(),
                url: Some("https://f.example/post/restart".into()),
                title: "t".into(),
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
        .unwrap()
        .0;
        remote_id = server.add_entry_ret(
            10,
            "https://f.example/post/restart",
            "Remote restart",
            false,
            false,
        );
        assert!(
            db::set_article_remote_id(&conn, aid, remote_id).unwrap(),
            "前置：本地条目已绑定远端 id"
        );
        // Prior Content supplied feed/10; the reopen test must preserve both
        // durable identity proof and an unsent action, without a new pull.
        assert!(db::confirm_article_remote_origin(&conn, aid, remote_id, 10).unwrap());

        // 本地标读：入队但**不发送**，随后立即关闭连接。
        db::set_read_with_enqueue(&conn, aid, true).unwrap();
        let queued = db::take_sync_queue(&conn).unwrap();
        assert_eq!(queued.len(), 1, "前置：关闭前恰有一条未发送队项");
        assert_eq!(queued[0].article_id, Some(aid));
        assert_eq!(queued[0].action, "read");
    } // conn 在此 drop：SQLite 连接关闭（模拟应用退出）

    // 重开同一路径：队项必须来自磁盘，而不是上一连接的内存状态。
    let reopened = db::open(&tmp).expect("reopen db");
    let persisted = db::take_sync_queue(&reopened).unwrap();
    assert_eq!(
        persisted.len(),
        1,
        "未发送的 sync_queue 行必须在重开后仍存在"
    );
    assert_eq!(persisted[0].article_id, Some(aid));
    assert_eq!(persisted[0].action, "read");
    assert_eq!(
        db::sync_queue_stats(&reopened).unwrap().waiting,
        1,
        "重开后统计口径同样看到未发送项"
    );
    assert!(
        mock_greader::status_updates_map(&server).is_empty(),
        "前置：重开前远端从未收到该状态"
    );

    // 真实推送：plan_push 从重开后的连接读队列，成功后才 prune。
    let dbm = Arc::new(Mutex::new(reopened));
    let http = app_lib::ingestion::build_client(10);
    sync::push_states_now(&dbm, &http).await;

    {
        let conn = dbm.lock().await;
        assert!(
            db::take_sync_queue(&conn).unwrap().is_empty(),
            "推送计划必须消费重开后读到的队项（成功后精确出队）"
        );
    }
    assert_eq!(
        mock_greader::status_updates_map(&server)
            .get(&remote_id)
            .map(String::as_str),
        Some("read"),
        "重开后的队项必须真正到达远端"
    );
}
