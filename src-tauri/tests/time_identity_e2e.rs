//! 发布时间来源与持久条目身份回归（2026-11-03 审计 #P1-6，v3 契约对齐）。
//!
//! 覆盖：
//! - 无源日期新条目：published_at_source=inferred_fetch，first_seen_at 兜底；
//! - 连续刷新：published_at / first_seen_at / source_guid 不变；
//! - 后续 feed 给出日期：可单调升级为 feed，之后不回退；
//! - 未来源日期：published_at_source=feed_clamped，后续真实日期可升级；
//! - 真实 source_guid 优先于 URL、L3 URL 优先于 L4 title+date 及跨 feed 隔离；
//! - 远程无日期首见兜底与后续升级。
//!
//! 注：v2 专有的 `legacy_unknown` 与合成 `payload:<sha256>` 指纹测试已按
//! `.agents/specs/current-spec.md` 退役（v3 取消 `legacy_unknown` 并以
//! `reconciler_e2e` 的 L1–L4 对齐体系替代）。

use app_lib::ingestion;
use chrono::Timelike;
use common::v3_harness as db;
use rusqlite::Connection;

mod common;

struct TestDb {
    _guard: common::TempDbGuard,
    conn: Connection,
}

fn test_db(name: &str) -> TestDb {
    let path = common::unique_db_path(name);
    let _ = std::fs::remove_file(&path);
    let guard = common::TempDbGuard::new(path.clone());
    let conn = db::open(&path).expect("open temp db");
    TestDb {
        _guard: guard,
        conn,
    }
}

fn seed_feed(conn: &Connection, url: &str) -> i64 {
    let folder = db::create_folder(conn, "F", "article").unwrap();
    db::insert_feed(conn, url, None, "F", None, folder, "inherit", false, false).unwrap()
}

fn rss(items: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
<title>Identity Feed</title>
<link>https://feed.example/</link>
<description>fixture</description>
{items}
</channel></rss>"#
    )
}

fn upsert_feed(conn: &Connection, feed_id: i64, xml: &str) -> usize {
    let parsed = ingestion::parse_feed(xml.as_bytes(), "https://feed.example/rss")
        .expect("parse fixture feed");
    let mut inserted = 0;
    for article in &parsed.articles {
        let (_, is_new) = db::upsert_article_with_feed(conn, feed_id, article, false).unwrap();
        inserted += usize::from(is_new);
    }
    inserted
}

#[derive(Debug, PartialEq, Eq)]
struct ArticleState {
    id: i64,
    guid: String,
    published_at: String,
    first_seen_at: Option<String>,
    published_at_source: String,
}

fn ms_to_rfc3339_utc(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or(chrono::DateTime::UNIX_EPOCH)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

fn recent_feed_date(hours_ago: i64) -> (String, String) {
    let dt = (chrono::Utc::now() - chrono::Duration::hours(hours_ago))
        .with_nanosecond(0)
        .unwrap();
    (
        dt.to_rfc2822(),
        dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
    )
}

fn article_state(conn: &Connection, id: i64) -> ArticleState {
    conn.query_row(
        "SELECT id, coalesce(source_guid,''), published_at_ms, first_seen_at_ms, published_at_source
           FROM articles WHERE id = ?1",
        [id],
        |r| {
            let pub_ms: i64 = r.get(2)?;
            let seen_ms: i64 = r.get(3)?;
            Ok(ArticleState {
                id: r.get(0)?,
                guid: r.get(1)?,
                published_at: ms_to_rfc3339_utc(pub_ms),
                first_seen_at: Some(ms_to_rfc3339_utc(seen_ms)),
                published_at_source: r.get(4)?,
            })
        },
    )
    .unwrap()
}

fn only_id(conn: &Connection) -> i64 {
    conn.query_row("SELECT id FROM articles", [], |r| r.get(0))
        .unwrap()
}

/// a/b：源无日期 → inferred_fetch，first_seen_at 兜底；连续刷新三者不变。
#[test]
fn missing_source_date_uses_first_seen_once_and_stays_stable() {
    let t = test_db("time_identity_missing_date");
    let feed = seed_feed(&t.conn, "https://feed.example/rss");
    let xml = rss(r#"<item>
             <title>No Date</title>
             <link>https://e.example/no-date</link>
             <description>same body</description>
           </item>"#);
    let parsed = ingestion::parse_feed(xml.as_bytes(), "https://feed.example/rss").expect("parse");
    assert_eq!(
        parsed.articles[0].published_at_source,
        app_lib::contract::PublishedAtSource::InferredFetch,
        "解析层必须保留「源未提供日期」的事实"
    );

    assert_eq!(upsert_feed(&t.conn, feed, &xml), 1);
    let before = article_state(&t.conn, only_id(&t.conn));
    assert_eq!(before.published_at_source, "inferred_fetch");
    assert_eq!(
        before.first_seen_at.as_deref(),
        Some(before.published_at.as_str()),
        "无源日期时发布时间兜底必须等于首次见到时间"
    );
    assert!(before.first_seen_at.is_some());

    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(upsert_feed(&t.conn, feed, &xml), 0);
    let after = article_state(&t.conn, before.id);
    assert_eq!(after, before, "连续刷新不得改发布时间/首次见到/身份");
}

/// c：后续 feed 给出日期 → 由 inferred_fetch 升级为 feed；再刷新不回退。
#[test]
fn later_source_date_upgrades_once_and_never_rolls_back() {
    let t = test_db("time_identity_upgrade");
    let feed = seed_feed(&t.conn, "https://feed.example/rss");
    let (pub_rfc2822, pub_rfc3339) = recent_feed_date(6);
    let undated = rss(r#"<item><title>Undated</title><description>same body</description></item>"#);
    let dated = rss(&format!(
        r#"<item>
             <title>Undated</title>
             <description>same body</description>
             <pubDate>{pub_rfc2822}</pubDate>
           </item>"#
    ));

    assert_eq!(upsert_feed(&t.conn, feed, &undated), 1);
    let before = article_state(&t.conn, only_id(&t.conn));
    assert_eq!(before.published_at_source, "inferred_fetch");

    assert_eq!(upsert_feed(&t.conn, feed, &dated), 0);
    let upgraded = article_state(&t.conn, before.id);
    assert_eq!(upgraded.guid, before.guid, "补日期不得改变已建立的持久身份");
    assert_eq!(
        upgraded.first_seen_at, before.first_seen_at,
        "first_seen_at 永不覆盖"
    );
    assert_eq!(upgraded.published_at_source, "feed");
    assert_eq!(upgraded.published_at, pub_rfc3339);

    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(upsert_feed(&t.conn, feed, &dated), 0);
    assert_eq!(
        article_state(&t.conn, before.id),
        upgraded,
        "后续 feed 刷新不得再次改动"
    );

    // 上游又撤回日期：已有 feed 日期不得被推断值/抓取时间覆盖。
    assert_eq!(upsert_feed(&t.conn, feed, &undated), 0);
    assert_eq!(
        article_state(&t.conn, before.id),
        upgraded,
        "feed 日期建立后，缺失日期刷新不得回退为 inferred_fetch"
    );
}

/// 未来日期：值被钳制为当前时间，来源必须明确标 feed_clamped；后续真实日期
/// 可升级为 feed，且身份不得使用钳制时间。
#[test]
fn future_source_date_is_clamped_marked_and_identity_stays_stable() {
    let t = test_db("time_identity_future");
    let feed = seed_feed(&t.conn, "https://feed.example/rss");
    let (pub_rfc2822, pub_rfc3339) = recent_feed_date(6);
    let future = rss(r#"<item>
             <title>Future</title>
             <description>future body</description>
             <pubDate>Wed, 24 Aug 2033 11:00:00 GMT</pubDate>
           </item>"#);
    assert_eq!(upsert_feed(&t.conn, feed, &future), 1);
    let before = article_state(&t.conn, only_id(&t.conn));
    assert_eq!(before.published_at_source, "feed_clamped");
    let published = chrono::DateTime::parse_from_rfc3339(&before.published_at).unwrap();
    let now = chrono::Utc::now();
    assert!(
        (now - published.with_timezone(&chrono::Utc))
            .num_seconds()
            .abs()
            < 10,
        "未来日期必须被钳制到抓取窗口: {}",
        before.published_at
    );

    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(upsert_feed(&t.conn, feed, &future), 0);
    let after = article_state(&t.conn, before.id);
    assert_eq!(after, before, "钳制后的当前时间不得进入身份/刷新覆盖");

    let corrected = rss(&format!(
        r#"<item>
             <title>Future</title>
             <description>future body</description>
             <pubDate>{pub_rfc2822}</pubDate>
           </item>"#
    ));
    assert_eq!(upsert_feed(&t.conn, feed, &corrected), 0);
    let upgraded = article_state(&t.conn, before.id);
    assert_eq!(upgraded.guid, before.guid);
    assert_eq!(upgraded.first_seen_at, before.first_seen_at);
    assert_eq!(upgraded.published_at_source, "feed");
    assert_eq!(upgraded.published_at, pub_rfc3339);

    // 再收到未来日期：已有真实 feed 日期不得降级为 feed_clamped/当前时间。
    assert_eq!(upsert_feed(&t.conn, feed, &future), 0);
    assert_eq!(article_state(&t.conn, before.id), upgraded);
}

/// d：真实 id 优先于 URL 改写；无 id 时同 feed URL 兜底；跨 feed 不共享身份。
#[test]
fn stable_id_then_url_order_and_cross_feed_isolation() {
    let t = test_db("time_identity_order");
    let feed1 = seed_feed(&t.conn, "https://feed1.example/rss");
    let feed2 = seed_feed(&t.conn, "https://feed2.example/rss");
    let (pub_rfc2822, pub_rfc3339) = recent_feed_date(6);

    let first = rss(r#"<item>
             <title>Stable</title>
             <guid isPermaLink="false">stable-guid</guid>
             <link>https://e.example/original</link>
             <description>body</description>
           </item>"#);
    assert_eq!(upsert_feed(&t.conn, feed1, &first), 1);
    let id = only_id(&t.conn);
    let guid: String = t
        .conn
        .query_row(
            "SELECT source_guid FROM articles WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(guid, "stable-guid");

    // 同 guid、不同 URL：guid 命中优先，仍复用同一行并刷新 URL。
    let moved = rss(r#"<item>
             <title>Stable</title>
             <guid isPermaLink="false">stable-guid</guid>
             <link>https://e.example/moved</link>
             <description>body</description>
           </item>"#);
    assert_eq!(upsert_feed(&t.conn, feed1, &moved), 0);
    let (stored_id, url): (i64, String) = t
        .conn
        .query_row(
            "SELECT id, url FROM articles WHERE source_guid = 'stable-guid'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored_id, id);
    assert_eq!(url, "https://e.example/moved");

    // 无 guid、同 URL：URL 兜底命中既有真实 id 行，不新增。
    let no_guid = rss(r#"<item>
             <title>Stable</title>
             <link>https://e.example/moved</link>
             <description>body</description>
           </item>"#);
    assert_eq!(upsert_feed(&t.conn, feed1, &no_guid), 0);
    assert_eq!(only_id(&t.conn), id, "URL 兜底必须复用同 feed 的行");
    let before_url_upgrade = article_state(&t.conn, id);
    assert_eq!(before_url_upgrade.published_at_source, "inferred_fetch");

    // URL 命中路径同样按 source 条件升级；不得回写 guid 或 first_seen_at。
    let dated_by_url = rss(&format!(
        r#"<item>
             <title>Stable</title>
             <link>https://e.example/moved</link>
             <description>body</description>
             <pubDate>{pub_rfc2822}</pubDate>
           </item>"#
    ));
    assert_eq!(upsert_feed(&t.conn, feed1, &dated_by_url), 0);
    let after_url_upgrade = article_state(&t.conn, id);
    assert_eq!(after_url_upgrade.guid, "stable-guid");
    assert_eq!(
        after_url_upgrade.first_seen_at,
        before_url_upgrade.first_seen_at
    );
    assert_eq!(after_url_upgrade.published_at_source, "feed");
    assert_eq!(after_url_upgrade.published_at, pub_rfc3339);

    // 另一个 feed 的同 URL：feed-scoped，独立成行。
    assert_eq!(upsert_feed(&t.conn, feed2, &no_guid), 1);
    let total: i64 = t
        .conn
        .query_row("SELECT COUNT(*) FROM articles", [], |r| r.get(0))
        .unwrap();
    assert_eq!(total, 2, "不得跨 feed 复用身份");
}

/// URL 身份必须先于 title+date 弱身份：两者在同 feed 同时存在时，URL 命中
/// 已有真实 id 行（L3 7 天窗），不能被同标题/同日期但无 URL 的弱行（L4 48h 窗）抢走。
#[test]
fn url_identity_precedes_title_date_weak_identity() {
    let t = test_db("time_identity_priority");
    let feed = seed_feed(&t.conn, "https://feed.example/rss");
    let (older_rfc2822, _) = recent_feed_date(72);
    let (recent_rfc2822, _) = recent_feed_date(6);
    let with_id = rss(&format!(
        r#"<item>
             <title>Same Title</title>
             <guid isPermaLink="false">real-url-row</guid>
             <link>https://e.example/shared</link>
             <description>shared body</description>
             <pubDate>{older_rfc2822}</pubDate>
           </item>"#
    ));
    assert_eq!(upsert_feed(&t.conn, feed, &with_id), 1);
    let real_id = only_id(&t.conn);

    // 同标题、6h 前（超过 with_id 的 48h L4 窗）、无 id/URL 的弱身份行。
    let weak = rss(&format!(
        r#"<item>
             <title>Same Title</title>
             <description>shared body</description>
             <pubDate>{recent_rfc2822}</pubDate>
           </item>"#
    ));
    assert_eq!(upsert_feed(&t.conn, feed, &weak), 1);
    let weak_id: i64 = t
        .conn
        .query_row(
            "SELECT id FROM articles WHERE coalesce(source_guid, '') != 'real-url-row'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(weak_id, real_id);

    // 现在无 id 但有 URL（日期精确命中 weak）：L3 URL（7 天窗内）必须先于 L4 title+date 命中 real-url-row。
    let url_only = rss(&format!(
        r#"<item>
             <title>Same Title</title>
             <link>https://e.example/shared</link>
             <description>shared body</description>
             <pubDate>{recent_rfc2822}</pubDate>
           </item>"#
    ));
    assert_eq!(upsert_feed(&t.conn, feed, &url_only), 0);
    let url_row: i64 = t
        .conn
        .query_row(
            "SELECT id FROM articles WHERE url = 'https://e.example/shared'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(url_row, real_id, "URL 身份必须优先于 title+date 弱身份");
    let weak_url: Option<String> = t
        .conn
        .query_row("SELECT url FROM articles WHERE id = ?1", [weak_id], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(weak_url.is_none(), "弱行不得被 URL 命中路径改写");
}

/// 远程协议没有日期：首次见到兜底，重复拉取稳定，后续真实日期升级为 feed。
#[test]
fn remote_protocol_missing_date_uses_first_seen_and_upgrades_later() {
    let t = test_db("time_identity_remote_missing");
    let feed = seed_feed(&t.conn, "https://remote.example/rss");
    db::set_feed_remote_id(&t.conn, feed, 900).unwrap();
    let make = |published_at: Option<&str>| db::NewArticle {
        guid: "remote-9001".into(),
        url: Some("https://remote.example/a".into()),
        title: "Remote".into(),
        author: None,
        summary: None,
        content_html: Some("<p>body</p>".into()),
        body_text: "body".into(),
        image_url: None,
        enclosure_url: None,
        enclosure_mime: None,
        duration_sec: None,
        published_at: published_at.map(str::to_string),
        source: "miniflux".into(),
    };
    let first = db::upsert_remote_article(&t.conn, feed, &make(None), Some(9001)).unwrap();
    assert!(first.inserted);
    let before = article_state(&t.conn, first.id);
    assert_eq!(before.published_at_source, "inferred_fetch");
    assert_eq!(
        before.first_seen_at.as_deref(),
        Some(before.published_at.as_str())
    );

    std::thread::sleep(std::time::Duration::from_millis(20));
    let again = db::upsert_remote_article(&t.conn, feed, &make(None), Some(9001)).unwrap();
    assert!(!again.inserted);
    assert_eq!(article_state(&t.conn, first.id), before);

    let dated = make(Some("2026-08-24T11:00:00+00:00"));
    db::upsert_remote_article(&t.conn, feed, &dated, Some(9001)).unwrap();
    let upgraded = article_state(&t.conn, first.id);
    assert_eq!(upgraded.published_at, "2026-08-24T11:00:00+00:00");
    assert_eq!(upgraded.published_at_source, "feed");
    assert_eq!(upgraded.first_seen_at, before.first_seen_at);
}
