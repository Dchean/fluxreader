//! 同步内容回归测试（针对「跟随服务端」模式下的文章数量与状态对齐 bug）：
//! ① origin='remote' 源的新条目必须通过 Miniflux 拉取（此前只拉 fetch_failed
//!    源，服务端源既不直连抓取、又从不补内容 → 文章数永久少于服务端）。
//! ② upsert_miniflux_entry 的状态覆盖必须尊重本地待推变更（防乒乓）。
//! ③ article_id_by_url 用规范化 URL 匹配，同文不同饰不重复入库。
//! 运行：cargo test --test sync_content_e2e -- --nocapture（无 `#[ignore]` 用例，
//! 原 `--include-ignored` 无实际作用，已按实际删除）

mod common;
mod mock_greader;

use app_lib::sync;
use common::v3_harness as db;
use mock_greader::{MockEnclosure, MockGReader};
use std::sync::Arc;
use tokio::sync::Mutex;

async fn setup(
    name: &str,
) -> (
    Arc<Mutex<rusqlite::Connection>>,
    reqwest::Client,
    Arc<MockGReader>,
) {
    let server = MockGReader::start().await.expect("start mock server");
    let tmp = common::unique_db_path(&format!("sync_content_{name}"));
    let _ = std::fs::remove_file(&tmp);
    let conn = db::open(&tmp).expect("open db");
    db::set_setting(&conn, "greader_endpoint", &server.url()).unwrap();
    db::set_setting(&conn, "greader_username", "test").unwrap();
    db::set_setting(&conn, "greader_password", "test-token").unwrap();
    let http = app_lib::ingestion::build_client(10);
    (Arc::new(Mutex::new(conn)), http, server)
}

/// ① 服务端来源（origin='remote'）源：后台增量同步（full=false）必须拉取新条目。
#[tokio::test]
async fn miniflux_origin_feed_pulls_new_entries_in_light_sync() {
    let (db, http, server) = setup("origin_pull").await;

    // 先 feeds 阶段：把远端 feed 11（remote-only）拉到本地（origin='remote'）
    sync::feeds_phase(&db, &http).await.expect("feeds phase");
    {
        let conn = db.lock().await;
        let origin: String = conn
            .query_row(
                "SELECT origin FROM feeds WHERE feed_url = 'http://example.com/remote-only.xml'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(origin, "remote", "remote feed must be origin='remote'");
    }

    // 服务端 feed 11 加一条新条目（本地完全没有）
    server.add_entry_ret(
        11,
        "http://example.com/remote-only/post/new-1",
        "New from server",
        false,
        false,
    );

    // 后台轻量同步（full=false）——旧实现只拉 fetch_failed 源，会漏掉这条
    sync::states_phase(&db, &http, false)
        .await
        .expect("light sync");

    {
        let conn = db.lock().await;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM articles WHERE url = 'http://example.com/remote-only/post/new-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            count, 1,
            "light sync must pull new entries for origin='remote' feeds"
        );
        let source: String = conn
            .query_row(
                "SELECT first_source FROM articles WHERE url = 'http://example.com/remote-only/post/new-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(source, "remote");
    }
}

/// ② 本地待推变更保护：本地已读已入队未推送（推送失败、队列保留）时，
/// pull 读回的**陈旧远端未读**不得把本地翻回未读（防乒乓）。
///
/// **路径说明（补强时实测确认）**：本场景（同 feed、同 URL 绑定）走
/// `merge_remote_status` 的 pending 守卫——不是 `upsert_remote_entry` 里那份
/// （函数名沿用 TASK-054 的历史命名）。补强时用探针实测：旧版场景里 mock 的
/// edit-tag 会把远端翻成已读，pull 读回的状态与本地一致，**守卫删掉也照样通过**
/// ——这正是 TASK-054 P1「变异未捕获」的根因。本版让远端保持陈旧未读
/// （edit-tag 500 ⇒ 推送失败 ⇒ 队列保留 ⇒ pending 命中守卫），
/// 删除守卫的变异会使本测试失败（取证见任务证据）。
#[tokio::test]
async fn pending_local_read_wins_over_stale_remote_in_upsert() {
    let (db, http, server) = setup("pending_upsert").await;

    // 注入：edit-tag 返回 500 → 推送失败、队列保留 → pull 时本地变更仍处于 pending；
    // 同时远端条目保持未读（服务端没有应用我们的标记——陈旧视图）
    server.set_fail_edit_tag(true);

    // 服务端 feed 10 已有该条目（unread），拿到真实 entry id
    let mf_id = server.add_entry_ret(
        10,
        "http://127.0.0.1:8765/post/pending",
        "Pending",
        false,
        false,
    );

    // 本地直连 feed 绑定远端 feed 10，造一篇未读文章并绑定该 entry
    let aid = {
        let conn = db.lock().await;
        let folder = db::create_folder(&conn, "F", "article").unwrap();
        let feed = db::insert_feed(
            &conn,
            "http://127.0.0.1:8765/local_feed.xml",
            None,
            "Local",
            None,
            folder,
            "inherit",
            true,
            false,
        )
        .unwrap();
        db::set_feed_remote_id(&conn, feed, 10).unwrap();
        let a = db::NewArticle {
            guid: "g-pending".into(),
            url: Some("http://127.0.0.1:8765/post/pending".into()),
            title: "Pending".into(),
            author: None,
            summary: None,
            content_html: Some("<p>x</p>".into()),
            body_text: "x".into(),
            image_url: None,
            enclosure_url: None,
            enclosure_mime: None,
            duration_sec: None,
            published_at: Some(chrono::Utc::now().to_rfc3339()),
            source: "direct".into(),
        };
        let (aid, _) = db::upsert_article_with_feed(&conn, feed, &a, false).unwrap();
        db::set_article_remote_id(&conn, aid, mf_id).unwrap();
        // 本地标读并入队（待推）；edit-tag 失败 ⇒ pull 时仍是 pending
        db::set_read(&conn, aid, true).unwrap();
        db::enqueue_sync(&conn, Some(aid), None, "read", None).unwrap();
        aid
    };

    let report = sync::states_phase(&db, &http, true)
        .await
        .expect("states phase");
    assert!(
        !report.errors.is_empty(),
        "前置条件：edit-tag 注入的失败应体现在同步报告里"
    );

    let conn = db.lock().await;
    // 队列必须还在（推送确实失败了，本地变更仍待推）——pending 是本测试的前提
    let queued: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sync_queue WHERE field = 'read' AND desired_state = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(queued > 0, "推送失败后队列应保留（pending 前提）");
    let is_read: bool = conn
        .query_row("SELECT is_read FROM articles WHERE id = ?1", [aid], |r| {
            r.get::<_, i64>(0).map(|v| v != 0)
        })
        .unwrap();
    assert!(
        is_read,
        "pending 守卫必须生效：本地已读不得被陈旧的远端未读覆盖"
    );
}

/// ⑥ 封面污染回归：Miniflux entry 带音频 enclosure（播客），enclosure 是
/// mp3 不是图片——image_url 必须是正文第一图，绝不能是 enclosure URL。
#[tokio::test]
async fn miniflux_enclosure_is_not_used_as_cover() {
    let (db, http, server) = setup("enclosure_cover").await;
    sync::feeds_phase(&db, &http).await.expect("feeds phase");

    // 播客源 entry：正文含封面图 + 音频 enclosure（mp3）
    let content = r#"<p>shownotes</p><img src="https://img.example.com/cover.jpg" />"#;
    let enclosures = vec![MockEnclosure {
        url: "https://audio.example.com/ep1.mp3".into(),
        r#type: "audio/mpeg".into(),
        mime_type: "audio/mpeg".into(),
        duration: Some(1234),
    }];
    server.add_entry_full(
        11,
        "http://example.com/remote-only/post/podcast-1",
        "Podcast Episode",
        false,
        false,
        content,
        enclosures,
    );

    sync::states_phase(&db, &http, false)
        .await
        .expect("light sync");

    let conn = db.lock().await;
    let (image_url, enclosure_url): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT image_url, enclosure_url FROM articles WHERE url = 'http://example.com/remote-only/post/podcast-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    // enclosure 正确落库（播放依赖）
    assert_eq!(
        enclosure_url.as_deref(),
        Some("https://audio.example.com/ep1.mp3"),
        "enclosure 必须落库供播放"
    );
    // 封面必须是正文第一图，绝不能是音频 URL
    assert_eq!(
        image_url.as_deref(),
        Some("https://img.example.com/cover.jpg"),
        "封面必须是正文图，不是 enclosure URL"
    );
}

/// ⑦ 封面回填回归：origin='remote' 源的条目，首次入库时正文无图（无封面），
/// 之后 Miniflux 端正文带图，重同步时 existing 分支必须回填 image_url
/// （此前 existing 分支从不补封面 → 「部分文章不显示封面」根因）。
#[tokio::test]
async fn miniflux_existing_entry_backfills_cover() {
    let (db, http, server) = setup("cover_backfill").await;

    // 先把远端 feed 11（remote-only）拉到本地（origin='remote' + 绑定 remote_id）
    sync::feeds_phase(&db, &http).await.expect("feeds phase");

    // 服务端 feed 11（remote-only，origin='remote'）先加一条正文无图的条目
    let mf_id = server.add_entry_full(
        11,
        "http://example.com/remote-only/post/cover",
        "Cover",
        false,
        false,
        "<p>no image yet</p>",
        Vec::new(),
    );

    // 首次 light 同步：new 分支入库，正文无图 → image_url 为 NULL
    sync::states_phase(&db, &http, false)
        .await
        .expect("light sync");
    {
        let conn = db.lock().await;
        let image: Option<String> = conn
            .query_row(
                "SELECT image_url FROM articles WHERE url = 'http://example.com/remote-only/post/cover'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(image, None, "首次入库正文无图，封面应为空");
    }

    // Miniflux 端该条目正文补上图（模拟服务端重新抓取后 content 带图）。
    // changed_at 一起前移（真实 Miniflux 重新抓取会更新 crawl/change 时间；
    // 见 mock_greader 文件头契约）。ot 窗口过滤列是 published（严格大于），
    // 本条目的 published 停在首次抓取时刻（早于上一轮起点游标）——真实服务端
    // 语义下它本就**不会**经增量窗口重拉；把游标拨回 published 之前，使该条目
    // 合法地落回窗口（published > ot），以此驱动 existing 分支的合并路径。
    {
        let conn = db.lock().await;
        db::set_last_sync_ts(&conn, 0).unwrap();
    }
    {
        let mut es = server.entries.lock().unwrap();
        if let Some(e) = es.iter_mut().find(|e| e.id == mf_id) {
            e.content = r#"<p>body</p><img src="https://img.example.com/backfill.jpg" />"#.into();
            e.changed_at = chrono::Utc::now().timestamp();
        }
    }

    // 再次 light 同步：existing 分支（URL 匹配）必须回填封面
    sync::states_phase(&db, &http, false)
        .await
        .expect("light sync");

    let conn = db.lock().await;
    let image_url: Option<String> = conn
        .query_row(
            "SELECT image_url FROM articles WHERE url = 'http://example.com/remote-only/post/cover'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        image_url.as_deref(),
        Some("https://img.example.com/backfill.jpg"),
        "existing 分支必须回填 Miniflux 正文第一图作封面"
    );
}

/// ③ 规范化 URL 匹配：同文不同饰（https/http + 尾斜杠）不重复入库。
///
/// TASK-070：原断言调用被 SyncMatchMaps 取代的逐条查询 `db::article_id_by_url`
/// （零生产调用，已删除）。按 test_review 的 adapt 处置，改为经生产入口
/// `db::sync_match_maps` 的 `url_to_id` 断言同一行为——生产 pull 合并
/// （sync/entries.rs 的 merge_pulled_entry）正是用它做 URL 兜底匹配。
#[test]
fn normalized_url_match_maps_same_article() {
    let tmp = common::unique_db_path("sync_content_norm");
    let _ = std::fs::remove_file(&tmp);
    let conn = db::open(&tmp).unwrap();
    let folder = db::create_folder(&conn, "F", "article").unwrap();
    let feed = db::insert_feed(
        &conn,
        "http://x/f.xml",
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
    let a = db::NewArticle {
        guid: "g-norm".into(),
        url: Some("https://example.com/story/".into()),
        title: "T".into(),
        author: None,
        summary: None,
        content_html: Some("<p>c</p>".into()),
        body_text: "c".into(),
        image_url: None,
        enclosure_url: None,
        enclosure_mime: None,
        duration_sec: None,
        published_at: Some(chrono::Utc::now().to_rfc3339()),
        source: "direct".into(),
    };
    let (aid, _) = db::upsert_article_with_feed(&conn, feed, &a, false).unwrap();

    // 规范化URL仅缩小候选；远端无 source_guid（如 Fever）时按 URL 归一化首绑。
    let mut remote = a;
    remote.guid = String::new();
    remote.source = "miniflux".into();
    remote.url = Some("http://example.com/story".into());
    let bound = db::upsert_remote_article(&conn, feed, &remote, Some(100)).unwrap();
    assert_eq!(bound.id, aid);
    assert!(!bound.inserted, "内容确认后复用同源未绑定早到行");

    let _ = std::fs::remove_file(&tmp);
}

/// ④ 核心回归（真实 ot 语义）：origin='remote' 源的历史文章（published_at 早于
/// 增量游标）**不在** light 增量窗口内——真实 Miniflux 把 ot 映射为
/// `published_at > ot` 严格大于（过滤列是发布时间），published 早于游标的条目
/// 不经增量窗口进入拉取；手动全量（ot=0）能拉入合并。
/// 旧断言（「历史文章必须被 light 拉入」）锁的是 mock 的 changed_at 语义失真，
/// 方向与真实服务端相反（2026-10-31 审计证伪）。夹具用 **read** 条目隔离窗口
/// 语义（2026-11-01 改未读差分后的无通道集合）：starred 成员经 starred 权威
/// 集合的 contents 回补在 light 收敛（锁在 sync_phases_e2e 的回补用例），不能
/// 再用它们锁「不入库」；read / 未绑定未读条目在 light 轮没有任何拉取通道
/// （read 回补随 read 集合退场，未读集合仅服务差分、不回补），才是窗口语义
/// 的干净夹具。
#[tokio::test]
async fn miniflux_entry_published_before_cursor_stays_out_of_light_window() {
    let (db, http, server) = setup("history_pull").await;

    // 先 feeds 阶段：把远端 feed 11（remote-only）拉到本地（origin='remote'）
    sync::feeds_phase(&db, &http).await.expect("feeds phase");

    // 服务端 feed 11 加一条「历史文章」：published_at 拨到 3 天前（早于增量游标），
    // 状态为 read（后端已读——不在未读权威集合，light 无任何拉取通道）。
    let old_ts = (chrono::Utc::now() - chrono::Duration::days(3)).timestamp();
    server.add_entry_with_published(
        11,
        "http://example.com/remote-only/post/history-1",
        "Historical read article",
        true, // read：不在未读权威集合（xt=read 排除），light 无任何拉取通道
        false,
        old_ts,
    );

    // 把本地增量游标拨到「现在」（模拟：上次同步已推进到当前，之后服务端才补入
    // 了这条 published_at 更早的历史文章）。旧实现用 after=now 会漏掉它。
    {
        let conn = db.lock().await;
        db::set_last_sync_ts(&conn, chrono::Utc::now().timestamp()).unwrap();
    }

    // 后台轻量同步（full=false）：published 早于游标 → ot 窗口不含它 → 不入库。
    sync::states_phase(&db, &http, false)
        .await
        .expect("light sync");

    {
        let conn = db.lock().await;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM articles WHERE url = 'http://example.com/remote-only/post/history-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            count, 0,
            "published_at 早于游标的条目不在 light 增量窗口（真实 Miniflux published_at > ot）"
        );
    }

    // 手动全量（full=true，ot=0）：全窗口列举 → 历史文章拉入合并并对齐 read 状态。
    sync::states_phase(&db, &http, true)
        .await
        .expect("full pull");

    {
        let conn = db.lock().await;
        let (count, is_read, source): (i64, bool, String) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(MAX(is_read), 0), COALESCE(MAX(first_source), '')
                 FROM articles WHERE url = 'http://example.com/remote-only/post/history-1'",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get::<_, i64>(1).unwrap_or(0) != 0,
                        r.get::<_, String>(2).unwrap_or_default(),
                    ))
                },
            )
            .unwrap();
        assert_eq!(count, 1, "手动全量（ot=0）必须拉入历史文章");
        assert_eq!(source, "remote");
        assert!(
            is_read,
            "read 历史文章经全量拉入后按远端已读落地（合并状态）"
        );
    }
}

/// ⑤ 核心回归：本地已绑定文章「未读」，Miniflux 端已读且 changed_at 早于增量
/// 游标（手机很久前标读）——light 同步（full=false）必须通过未读 id 精确对账
/// 收敛为已读。此前只靠 changed_after 增量，会永久漏掉这条旧变更，导致
/// 「Miniflux 已读但本地未读」与未读数漂移。
#[tokio::test]
async fn light_sync_converges_stale_remote_read_via_unread_ids() {
    let (db, http, server) = setup("stale_read").await;

    // 本地直连 feed 绑定远端 feed 10，造一篇未读文章并绑定 entry
    let (aid, mf_id) = {
        let conn = db.lock().await;
        let folder = db::create_folder(&conn, "F", "article").unwrap();
        let feed = db::insert_feed(
            &conn,
            "http://127.0.0.1:8765/local_feed.xml",
            None,
            "Local",
            None,
            folder,
            "inherit",
            true,
            false,
        )
        .unwrap();
        db::set_feed_remote_id(&conn, feed, 10).unwrap();
        let mf_id = server.add_entry_ret(
            10,
            "http://127.0.0.1:8765/post/stale",
            "Stale read",
            false,
            false,
        );
        let a = db::NewArticle {
            guid: "g-stale".into(),
            url: Some("http://127.0.0.1:8765/post/stale".into()),
            title: "Stale read".into(),
            author: None,
            summary: None,
            content_html: Some("<p>x</p>".into()),
            body_text: "x".into(),
            image_url: None,
            enclosure_url: None,
            enclosure_mime: None,
            duration_sec: None,
            published_at: Some(chrono::Utc::now().to_rfc3339()),
            source: "direct".into(),
        };
        let (aid, _) = db::upsert_article_with_feed(&conn, feed, &a, false).unwrap();
        db::set_article_remote_id(&conn, aid, mf_id).unwrap();
        // 本地保持未读（is_read=0）
        (aid, mf_id)
    };

    // 手机端很久以前标读：entry 状态 read，changed_at 拨回 1 小时前（早于游标）
    {
        let mut es = server.entries.lock().unwrap();
        if let Some(e) = es.iter_mut().find(|e| e.id == mf_id) {
            e.read = true;
            e.changed_at = (chrono::Utc::now() - chrono::Duration::hours(1)).timestamp();
        }
    }

    // light 同步（full=false）：changed_after 增量拉不到这条旧变更，但未读 id
    // 对账必须收敛——本地应从「未读」变为「已读」。
    sync::states_phase(&db, &http, false)
        .await
        .expect("light sync");

    {
        let conn = db.lock().await;
        let is_read: bool = conn
            .query_row("SELECT is_read FROM articles WHERE id = ?1", [aid], |r| {
                r.get::<_, i64>(0).map(|v| v != 0)
            })
            .unwrap();
        assert!(
            is_read,
            "light sync must converge stale remote read (本地未读 → Miniflux 已读)"
        );
    }
}
