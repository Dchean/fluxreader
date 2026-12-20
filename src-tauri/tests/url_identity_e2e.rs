//! 当前格式 URL 候选规范化、持久 GUID 身份与墓碑失败关闭回归。

mod common;
mod mock_greader;

use app_lib::storage::repo::tombstones;
use app_lib::sync;
use common::v3_harness as db;
use mock_greader::MockGReader;
use std::sync::Arc;
use tokio::sync::Mutex;

#[test]
fn candidate_url_normalization_preserves_true_guids_and_business_parameters() {
    let tmp = common::unique_db_path("url_identity_dedup");
    let _ = std::fs::remove_file(&tmp);
    let conn = db::open(&tmp).expect("open db");
    let folder = db::create_folder(&conn, "F", "article").unwrap();
    let feed = db::insert_feed(
        &conn,
        "https://x.example/f",
        None,
        "F",
        None,
        folder,
        "inherit",
        false,
        false,
    )
    .unwrap();

    let article = |url: &str, guid: &str| db::NewArticle {
        guid: guid.into(),
        url: Some(url.into()),
        title: "t".into(),
        author: None,
        summary: None,
        content_html: None,
        body_text: "b".into(),
        image_url: None,
        enclosure_url: None,
        enclosure_mime: None,
        duration_sec: None,
        published_at: None,
        source: "direct".into(),
    };

    // 营销参数只影响候选 URL 键；不同真实 GUID 都必须持久化。
    let (_, new1) =
        db::upsert_article_with_feed(&conn, feed, &article("https://n.example/story", "g1"), true)
            .unwrap();
    assert!(new1);
    let (_, new2) = db::upsert_article_with_feed(
        &conn,
        feed,
        &article("https://n.example/story?utm_source=x&fbclid=y", "g2"),
        true,
    )
    .unwrap();
    assert!(new2, "不同真实 GUID 不得因规范化 URL 相同而丢失");

    // 业务参数（论坛主题号）→ 不同文章，必须各自入库
    let (_, new3) = db::upsert_article_with_feed(
        &conn,
        feed,
        &article("https://forum.example/viewtopic.php?t=123", "g3"),
        true,
    )
    .unwrap();
    assert!(new3);
    let (_, new4) = db::upsert_article_with_feed(
        &conn,
        feed,
        &article("https://forum.example/viewtopic.php?t=456", "g4"),
        true,
    )
    .unwrap();
    assert!(new4, "不同主题号不得被去重吞并");

    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM articles", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 4, "四个真实 GUID 全部持久化");
    let keys: Vec<String> = conn
        .prepare("SELECT url_norm FROM articles ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(keys[0], keys[1], "已知营销参数仍规范化为同一个候选键");
    assert_ne!(keys[2], keys[3], "业务参数不能丢失");
    drop(conn);
    std::fs::remove_file(&tmp).expect("清理临时库失败");
}

/* ============================================================
v3 墓碑按 query 归一化精确隔离 + 读取失败关闭 + 事务回滚
============================================================ */

/// 业务 query 参数不同的订阅源墓碑互不误伤；远端全集不含该键时才回收。
#[test]
fn tombstone_preserves_query_parameters_and_prunes_absent() {
    let tmp = common::unique_db_path("url_identity_v3_tombstone_scope");
    let _ = std::fs::remove_file(&tmp);
    let conn = db::open(&tmp).expect("open db");
    let key = db::normalize_url("http://127.0.0.1:1/feed.xml?t=123");
    tombstones::put(&conn, "", "feed", &key, None).unwrap();

    assert!(
        db::feed_url_tombstoned(&conn, "http://127.0.0.1:1/feed.xml?t=123&utm_source=x").unwrap()
    );
    assert!(!db::feed_url_tombstoned(&conn, "http://127.0.0.1:1/feed.xml?t=456").unwrap());
    assert!(!db::feed_url_tombstoned(&conn, "http://127.0.0.1:1/other.xml?t=123").unwrap());

    db::prune_feed_tombstones(&conn, &["http://127.0.0.1:1/something-else.xml".into()]).unwrap();
    assert!(
        db::feed_tombstones(&conn).unwrap().is_empty(),
        "远端规范全集不含该键时才回收墓碑"
    );
    drop(conn);
    std::fs::remove_file(&tmp).expect("清理临时库失败");
}

/// 墓碑表读取故障意味着墓碑状态未知：feeds_phase 必须失败关闭且 0 导入。
#[tokio::test]
async fn corrupted_tombstone_state_stops_import_and_preserves_value() {
    let server = MockGReader::start().await.expect("start mock server");
    let tmp = common::unique_db_path("url_identity_corrupt_v3");
    let _ = std::fs::remove_file(&tmp);
    let sub_url = format!("{}/local_feed.xml?t=123", server.url());
    *server.subscriptions.lock().unwrap() = vec![mock_greader::MockSubscription {
        id: "feed/10".into(),
        title: "Ghost Feed".into(),
        url: sub_url,
        html_url: None,
        categories: vec![("Default".into(), "folder".into())],
    }];

    let conn = db::open(&tmp).expect("open db");
    db::set_setting(&conn, "greader_endpoint", &server.url()).unwrap();
    db::set_setting(&conn, "greader_username", "test").unwrap();
    db::set_setting(&conn, "greader_password", "test-token").unwrap();
    conn.execute("DROP TABLE tombstones", []).unwrap();
    let dbm = Arc::new(Mutex::new(conn));
    let http = app_lib::ingestion::build_client(10);

    let outcome = sync::feeds_phase(&dbm, &http).await;
    if let Ok(report) = outcome {
        assert!(!report.errors.is_empty(), "墓碑未知必须记入 report 错误");
    }
    let conn = dbm.lock().await;
    let imported: i64 = conn
        .query_row("SELECT COUNT(*) FROM feeds", [], |r| r.get(0))
        .unwrap();
    assert_eq!(imported, 0, "墓碑未知时不得导入任何订阅（不复活）");
    drop(conn);
    drop(dbm);
    let _ = std::fs::remove_file(&tmp);
}

/// 显式 re-add 解除墓碑并入调用方事务，回滚时原样保留，提交后只删对应键。
#[test]
fn readd_clears_tombstone_and_rolls_back_retryable() {
    let tmp = common::unique_db_path("url_identity_readd_rollback");
    let _ = std::fs::remove_file(&tmp);
    let conn = db::open(&tmp).expect("open db");
    let sub_url = "http://127.0.0.1:1/local_feed.xml?t=123".to_string();
    let new_key = db::normalize_url(&sub_url);
    let keep_key = db::normalize_url("http://keep.example/current");
    tombstones::put(&conn, "", "feed", &new_key, None).unwrap();
    tombstones::put(&conn, "", "feed", &keep_key, None).unwrap();

    {
        let tx = conn.unchecked_transaction().unwrap();
        db::remove_feed_tombstone(&tx, &sub_url).unwrap();
        assert!(!db::feed_url_tombstoned(&tx, &sub_url).unwrap());
        tx.rollback().unwrap();
    }
    assert!(
        db::feed_url_tombstoned(&conn, &sub_url).unwrap(),
        "回滚后墓碑必须原样"
    );

    db::remove_feed_tombstone(&conn, &sub_url).unwrap();
    let current = db::feed_tombstones(&conn).unwrap();
    assert!(!current.iter().any(|k| k == &new_key));
    assert!(current.iter().any(|k| k == &keep_key), "无关墓碑保留");
    drop(conn);
    std::fs::remove_file(&tmp).expect("清理临时库失败");
}
