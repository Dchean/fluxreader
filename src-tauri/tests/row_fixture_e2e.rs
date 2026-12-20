//! TASK-068 N-硬3：行类型契约防漂移。
//! lib/api.ts 手写了 Rust Serialize 结构的 TS 镜像——Rust 侧改字段名/可空性，
//! TS 侧只会在运行时发现。本测试把规范的 FeedRow / ArticleListItem 序列化结果
//! 与检入的 fixture 逐字段比对：Rust 侧漂移在此处失败；TS 侧漂移由
//! frontend-regression 读同一 fixture 的映射断言捕获。

use app_lib::commands;

#[test]
fn row_serialization_matches_fixture() {
    let fixture_raw = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/row_fixture.json"
    ))
    .expect("fixture 文件必须存在");
    let expected: serde_json::Value = serde_json::from_str(&fixture_raw).unwrap();

    let feed = commands::FeedRow {
        id: 7,
        folder_id: 1,
        feed_url: "https://f.example/rss".into(),
        site_url: Some("https://f.example".into()),
        title: "Fixture Feed".into(),
        favicon_url: Some("https://f.example/favicon.ico".into()),
        layout: "article".into(),
        origin: "remote".into(),
        fetch_policy: "inherit".into(),
        remote_id: Some(107),
        active: true,
        // OPT-011：两个 mode 取不同值——fixture 比对能抓住「接错数据源/漏映射」
        summary_mode: "inherit".into(),
        translate_mode: "off".into(),
        fetch_failed: false,
        fetch_error: None,
        last_fetched_at: None,
        subscription_state: "active".into(),
        effective_layout: "article".into(),
    };
    let article = commands::ArticleListItem {
        id: 42,
        feed_id: 7,
        title: "Fixture Article".into(),
        author: Some("Fixture Author".into()),
        snippet: "snippet text".into(),
        image_url: Some("https://e.example/img.png".into()),
        enclosure_url: Some("https://e.example/audio.mp3".into()),
        enclosure_mime: Some("audio/mpeg".into()),
        duration_sec: Some(1234),
        ai_summary: Some("fixture summary".into()),
        first_source: "remote".into(),
        display_origin: "remote".into(),
        remote_id: Some(4200),
        published_at: Some("2026-09-19T01:00:00+08:00".into()),
        is_read: false,
        is_starred: true,
        url: Some("https://e.example/a".into()),
        content_html: Some("<p>body</p>".into()),
        translated_content: Some("<p>translated</p>".into()),
        fulltext_extracted: false,
        // OPT-008B 第二阶段：正文身份/修订（前端失效依据）
        content_id: Some(9),
        content_revision: 3,
        // OPT-013 B1：AI 产物缓存签名（wire 契约的一部分——前端「未标记版本」
        // 判定与命中语义依赖；fixture 用不同值抓「接错字段」）
        ai_summary_sig: Some("sig-summary-fixture".into()),
        translated_sig: Some("sig-translated-fixture".into()),
        // v33：发布时间来源与永久首次见到时间（前端后续标注「推断时间」用）
        first_seen_at: Some("2026-09-18T00:00:00+08:00".into()),
        published_at_source: "feed_clamped".into(),
        image_count: 1,
        media_revision: 3,
        gallery_first_image_url: Some("https://e.example/img.png".into()),
        retained: false,
        body_missing: false,
    };

    let feed_json = serde_json::to_value(&feed).expect("FeedRow 序列化");
    let article_json = serde_json::to_value(&article).expect("ArticleListItem 序列化");

    assert_eq!(
        feed_json, expected["feed_row"],
        "FeedRow 序列化漂移：Rust 侧字段变更必须同步 fixture 与 lib/api.ts 镜像"
    );
    assert_eq!(
        article_json, expected["article_list_item"],
        "ArticleListItem 序列化漂移：Rust 侧字段变更必须同步 fixture 与 lib/api.ts 镜像"
    );
}
