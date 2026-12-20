//! 调度器无头集成测试：到期判定 → 并发抓取 → 退避 → 设置实时生效。
//! 自托管本地 HTTP feed 服务（OPT-016A：common::LocalFeedServer，绑定
//! 127.0.0.1:0、内容由端口注入）+ 临时数据库，不依赖外网和 UI，不占用固定
//! 端口 8765，也不借用用户现有服务。CI 默认运行（无 #[ignore]）。
//!
//! 由于调度器核心循环绑定了 AppHandle（事件 emit），可测部分拆为两层：
//! 1. `db::feeds_due_for_refresh` 到期/退避判定（纯 SQL，直接断言）
//! 2. `refresh_feed_staged` 三段式管线（锁外 HTTP + 状态写回）
//!    ——并发重叠已有专门测试（staged_refresh_e2e），此处只测调度语义
//!
//! 运行：cargo test --test scheduler_e2e -- --nocapture

use app_lib::ingestion;
use common::v3_harness as db;
use std::sync::Arc;
use tokio::sync::Mutex;

mod common;

/// 搭测试环境：临时 DB + 两个源（一个指向自托管 feed 服务，一个指向死地址）
async fn setup(tmp: &std::path::Path) -> (Arc<Mutex<rusqlite::Connection>>, reqwest::Client) {
    let conn = db::open(tmp).expect("open db");
    let client = ingestion::build_client(30);
    (Arc::new(Mutex::new(conn)), client)
}

/// 刷新到期源：直接走三段式管线（生产同款，Semaphore 并发由调度器持有）
async fn refresh_due(
    db: &Arc<Mutex<rusqlite::Connection>>,
    client: &reqwest::Client,
    interval_min: i64,
) -> (usize, usize) {
    let due: Vec<i64> = {
        let conn = db.lock().await;
        db::feeds_due_for_refresh(&conn, interval_min, true).unwrap()
    };
    if due.is_empty() {
        return (0, 0);
    }
    let mut n = 0;
    let mut f = 0;
    for id in due {
        match ingestion::refresh_feed_staged(db, client, id, false).await {
            Ok(outcome) => n += outcome.new_articles(),
            Err(_) => f += 1,
        }
    }
    (n, f)
}

#[tokio::test]
async fn scheduler_due_backoff_and_interval_pipeline() {
    // 自托管 feed 服务：绑定 127.0.0.1:0，端口注入固定内容
    let server = common::LocalFeedServer::start_with_feed(common::local_feed_xml)
        .await
        .expect("start local feed server");
    let feed_url = server.url("/local_feed.xml");

    // 临时库守卫先于 Connection 声明：正常返回与 panic 展开都删除库文件（含 WAL 旁路）
    let tmp = common::unique_db_path("scheduler_test");
    let _cleanup = common::TempDbGuard::new(tmp.clone());
    let (db, client) = setup(&tmp).await;

    // ---------- 场景：1 个好源 + 1 个坏源 ----------
    {
        let conn = db.lock().await;
        db::create_folder(&conn, "技术", "article").unwrap();
    }
    let good_id = {
        let conn = db.lock().await;
        db::insert_feed(
            &conn,
            &feed_url,
            None,
            "Local Test Feed",
            None,
            1,
            "inherit",
            true,
            false,
        )
        .unwrap()
    };
    let bad_id = {
        let conn = db.lock().await;
        db::insert_feed(
            &conn,
            // 死地址：本机回环上无监听，连接立即被拒（不触外网，也不借用任何服务）
            "http://127.0.0.1:1/dead.xml",
            None,
            "Dead Feed",
            None,
            1,
            "inherit",
            true,
            false,
        )
        .unwrap()
    };

    // ---------- 1. 首轮：两个源都到期，好源抓到 2 条，坏源失败 ----------
    let (new_articles, failed_feeds) = refresh_due(&db, &client, 30).await;
    println!("first pass: new={new_articles} failed={failed_feeds}");
    assert_eq!(new_articles, 2, "good feed should ingest 2 articles");
    assert_eq!(failed_feeds, 1, "dead feed should count as failed");

    {
        let conn = db.lock().await;
        // 好源：成功清零
        let (fc, nra): (i64, Option<i64>) = conn
            .query_row(
                "SELECT fail_count, next_retry_at_ms FROM feeds WHERE id = ?1",
                [good_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(fc, 0, "good feed must reset failure state");
        assert!(nra.is_none());
        // 坏源：fail_count=1，5 分钟后重试
        let (fc, nra): (i64, Option<i64>) = conn
            .query_row(
                "SELECT fail_count, next_retry_at_ms FROM feeds WHERE id = ?1",
                [bad_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(fc, 1, "dead feed records first failure");
        assert!(nra.is_some(), "dead feed gets a retry window");
        // 到期判定：坏源在退避窗口内 → 不再 due（interval=0 下好源必然 due，跳过它）
        let due: Vec<i64> = db::feeds_due_for_refresh(&conn, 0, true).unwrap();
        assert!(!due.contains(&bad_id), "backoff must exclude failed feed");
    }

    // ---------- 2. 第二轮：全部被排除（好源刚抓过、坏源退避中）----------
    let (n, f) = refresh_due(&db, &client, 30).await;
    assert_eq!((n, f), (0, 0), "second immediate pass must be a no-op");

    // ---------- 3. 坏源退避过期后 → 回到 due 集合 ----------
    {
        let conn = db.lock().await;
        conn.execute(
            "UPDATE feeds SET next_retry_at_ms = (CAST(strftime('%s', 'now') AS INTEGER) - 60) * 1000 WHERE id = ?1",
            [bad_id],
        )
        .unwrap();
    }
    let due: Vec<i64> = {
        let conn = db.lock().await;
        db::feeds_due_for_refresh(&conn, 0, true).unwrap()
    };
    assert!(
        due.contains(&bad_id),
        "expired backoff returns feed to due set"
    );

    // ---------- 4. 好源间隔未到 → 不 due；间隔设 0 → due ----------
    {
        let conn = db.lock().await;
        let due = db::feeds_due_for_refresh(&conn, 30, true).unwrap();
        assert!(!due.contains(&good_id), "within interval → not due");
        let due = db::feeds_due_for_refresh(&conn, 0, true).unwrap();
        assert!(due.contains(&good_id), "interval=0 → always due");
    }

    // ---------- 5. autoRefresh=false 语义（调度循环里读设置决定，这里验证读取函数可用）----------
    {
        let conn = db.lock().await;
        db::set_setting(
            &conn,
            "app_settings",
            r#"{"autoRefresh":false,"refreshInterval":45}"#,
        )
        .unwrap();
    }
    let raw = {
        let conn = db.lock().await;
        db::get_setting(&conn, "app_settings").unwrap().unwrap()
    };
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(v["autoRefresh"], false, "settings round-trip for scheduler");

    server.stop().await;
    println!("ALL SCHEDULER ASSERTIONS PASSED");
}

/* ============================================================
同步模式（syncMode）过滤语义：hybrid 跳过 Miniflux 源，direct 全含，
手动/托盘全量也遵守同一模式：hybrid 只返回本地源，direct 才返回全部来源。
============================================================ */

fn seed_mode_feeds(conn: &rusqlite::Connection) -> (i64, i64) {
    let folder = db::create_folder(conn, "模式", "article").unwrap();
    let direct = db::insert_feed_origin(
        conn,
        "http://127.0.0.1:1/direct.xml",
        None,
        "Direct",
        None,
        folder,
        "inherit",
        true,
        false,
        "local",
    )
    .unwrap();
    let mf = db::insert_feed_origin(
        conn,
        "http://127.0.0.1:1/remote.xml",
        None,
        "Remote",
        None,
        folder,
        "inherit",
        true,
        false,
        "remote",
    )
    .unwrap();
    (direct, mf)
}

#[test]
fn sync_mode_hybrid_skips_miniflux_feeds_in_due_query() {
    let tmp = common::unique_db_path(&format!("mode_{}", line!()));
    let _cleanup = common::TempDbGuard::new(tmp.clone());
    let conn = db::open(&tmp).unwrap();
    let (direct, mf) = seed_mode_feeds(&conn);

    // hybrid（include_miniflux=false）：Miniflux 源被跳过
    let due = db::feeds_due_for_refresh(&conn, 0, false).unwrap();
    assert!(
        due.contains(&direct),
        "direct feed still refreshed in hybrid mode"
    );
    assert!(
        !due.contains(&mf),
        "miniflux feed must be skipped in hybrid mode"
    );

    // direct（include_miniflux=true）：全部包含（旧行为）
    let due_all = db::feeds_due_for_refresh(&conn, 0, true).unwrap();
    assert!(
        due_all.contains(&direct) && due_all.contains(&mf),
        "direct mode refreshes all feeds"
    );

    // 未设置 syncMode 时 scheduler 默认 direct（read_sync_mode_conn 是私有函数，
    // 通过行为验证：due 查询 include=true 的调用在 scheduler 内部由该默认驱动）
}

#[test]
fn sync_mode_manual_refresh_scope_matches_hybrid_copy() {
    let tmp = common::unique_db_path(&format!("mode_{}_", line!()));
    let _cleanup = common::TempDbGuard::new(tmp.clone());
    let conn = db::open(&tmp).unwrap();
    let (direct, mf) = seed_mode_feeds(&conn);

    // hybrid 的手动/托盘入口与「刷新本地订阅源」文案一致：只含 local。
    let local_only = db::feeds_all_ids(&conn, false).unwrap();
    assert!(
        local_only.contains(&direct) && !local_only.contains(&mf),
        "hybrid manual refresh must include local feeds only"
    );
    // direct 模式仍抓全部来源。
    let all = db::feeds_all_ids(&conn, true).unwrap();
    assert!(
        all.contains(&direct) && all.contains(&mf),
        "direct manual refresh includes all feeds"
    );
}

#[tokio::test]
async fn sync_mode_default_is_follow_remote_when_unset_and_switches_to_local_direct() {
    use app_lib::contract::{EntityOrigin, FetchPolicy, SyncMode};
    use app_lib::sync::providers::{effective_fetch_policy, EffectiveFetchPolicy};

    let tmp = common::unique_db_path(&format!("mode_{}", line!()));
    let _cleanup = common::TempDbGuard::new(tmp.clone());
    let conn = db::open(&tmp).unwrap();

    // 2.0 契约：未写 app_settings.syncMode 时调度器默认 FollowRemote（跟随服务端）。
    let default_mode = app_lib::scheduler::effective_sync_mode(&conn);
    assert_eq!(
        default_mode,
        SyncMode::FollowRemote,
        "unset syncMode must default to follow_remote"
    );
    assert_eq!(
        effective_fetch_policy(
            true,
            default_mode,
            EntityOrigin::Remote,
            Some(101),
            FetchPolicy::Inherit,
        ),
        EffectiveFetchPolicy::RemoteOnly,
        "bound remote inherit feed must skip direct HTTP fetch under default follow_remote"
    );
    assert_eq!(
        effective_fetch_policy(
            true,
            default_mode,
            EntityOrigin::Local,
            None,
            FetchPolicy::Inherit,
        ),
        EffectiveFetchPolicy::Direct,
        "unbound local inherit feed still fetches directly under default follow_remote"
    );

    // 真实调度器 refresh_all 行为：已连远端账号且未配置 syncMode 时，已绑定远端源（死地址）被跳过、零失败。
    let folder = db::create_folder(&conn, "模式验证", "article").unwrap();
    let remote_feed = db::insert_feed_origin(
        &conn,
        "http://127.0.0.1:1/remote-dead.xml",
        None,
        "Bound Remote Dead",
        None,
        folder,
        "inherit",
        true,
        false,
        "remote",
    )
    .unwrap();
    db::set_feed_remote_id(&conn, remote_feed, 101).unwrap();
    db::set_setting(&conn, "sync_protocol", "greader").unwrap();
    db::set_setting(&conn, "greader_endpoint", "http://127.0.0.1:1").unwrap();
    db::set_setting(&conn, "greader_username", "tester").unwrap();
    db::set_setting(&conn, "greader_password", "secret-pass").unwrap();

    let db_arc = Arc::new(Mutex::new(conn));
    let client = ingestion::build_client(5);
    let (new_articles, failed_feeds) = app_lib::scheduler::refresh_all(&db_arc, &client)
        .await
        .unwrap();
    assert_eq!(
        (new_articles, failed_feeds),
        (0, 0),
        "unset syncMode must skip bound remote inherit feed during scheduler refresh_all"
    );

    // 显式切换 local_direct / direct → LocalDirect；再切回 follow_remote / hybrid → FollowRemote。
    let conn = db_arc.lock().await;
    db::set_setting(&conn, "app_settings", r#"{"syncMode":"local_direct"}"#).unwrap();
    assert_eq!(
        app_lib::scheduler::effective_sync_mode(&conn),
        SyncMode::LocalDirect
    );
    db::set_setting(&conn, "app_settings", r#"{"syncMode":"direct"}"#).unwrap();
    assert_eq!(
        app_lib::scheduler::effective_sync_mode(&conn),
        SyncMode::LocalDirect
    );
    db::set_setting(&conn, "app_settings", r#"{"syncMode":"follow_remote"}"#).unwrap();
    assert_eq!(
        app_lib::scheduler::effective_sync_mode(&conn),
        SyncMode::FollowRemote
    );
    db::set_setting(&conn, "app_settings", r#"{"syncMode":"hybrid"}"#).unwrap();
    assert_eq!(
        app_lib::scheduler::effective_sync_mode(&conn),
        SyncMode::FollowRemote
    );
}
