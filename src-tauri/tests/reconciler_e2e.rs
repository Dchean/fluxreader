use app_lib::contract::{
    DisplayOrigin, EntityOrigin, ErrorCode, FetchPolicy, PublishedAtSource, SyncMode,
};
use app_lib::storage::open;
use app_lib::storage::repo::{aliases, articles, contents, feeds, sync_state};
use app_lib::sync::providers::{
    effective_fetch_policy, parse_fever_items_json, parse_greader_items_json,
    parse_remote_items_json, CanonicalRemoteEntry, DirectEntry, EffectiveFetchPolicy, ProviderKind,
    RemoteState,
};
use app_lib::sync::reconciler::{reconcile_direct_entry, reconcile_remote_entry, MatchLevel};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const BASE_TIME_MS: i64 = 1_700_000_000_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

static COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDb {
    path: PathBuf,
    conn: Option<rusqlite::Connection>,
}

impl TempDb {
    fn new(name: &str) -> Self {
        let root = std::env::var_os("FLUXREADER_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("fluxreader-reconciler-e2e");
        std::fs::create_dir_all(&root).expect("create test root");
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!("{name}-{}-{seq}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let conn = open(&path).expect("open v3 db");
        Self {
            path,
            conn: Some(conn),
        }
    }

    fn conn(&self) -> &rusqlite::Connection {
        self.conn.as_ref().expect("temp db connection open")
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = self.conn.take();
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(format!("{}-wal", self.path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", self.path.display()));
    }
}

fn create_bound_feed(
    conn: &rusqlite::Connection,
    url: &str,
    remote_feed_id: i64,
) -> (i64, i64, i64) {
    let feed_id = feeds::create(
        conn,
        feeds::NewFeed {
            folder_id: None,
            feed_url: url,
            site_url: Some("https://example.com"),
            title: "Example Feed",
            favicon_url: None,
            origin: EntityOrigin::Remote,
        },
    )
    .expect("create feed");
    let feed = feeds::get(conn, feed_id).unwrap().unwrap();
    assert!(
        feeds::bind_remote(conn, feed_id, Some(remote_feed_id), feed.lifecycle_version).unwrap()
    );
    let bound = feeds::get(conn, feed_id).unwrap().unwrap();
    (feed_id, bound.fetch_generation, bound.lifecycle_version)
}

fn direct_entry(title: &str, url: Option<&str>, guid: Option<&str>, body: &str) -> DirectEntry {
    DirectEntry {
        source_guid: guid.map(str::to_owned),
        url: url.map(str::to_owned),
        alternate_urls: Vec::new(),
        title: title.to_owned(),
        author: Some("Alice".to_owned()),
        summary: None,
        content_html: (!body.is_empty()).then(|| format!("<p>{body}</p>")),
        body_text: body.to_owned(),
        image_url: None,
        image_source: "rss".to_owned(),
        images: Vec::new(),
        enclosure_url: None,
        enclosure_mime: None,
        duration_sec: None,
        published_at_ms: BASE_TIME_MS,
        published_at_source: PublishedAtSource::Feed,
        fetched_at_ms: BASE_TIME_MS + 1_000,
    }
}

fn remote_entry(
    remote_id: i64,
    origin_feed_id: i64,
    title: &str,
    url: Option<&str>,
    guid: Option<&str>,
    body: &str,
) -> CanonicalRemoteEntry {
    CanonicalRemoteEntry {
        remote_id,
        origin_feed_id: Some(origin_feed_id),
        source_guid: guid.map(str::to_owned),
        url: url.map(str::to_owned),
        canonical_urls: url.map(|u| vec![u.to_owned()]).unwrap_or_default(),
        alternate_urls: Vec::new(),
        title: title.to_owned(),
        author: Some("Alice".to_owned()),
        summary: None,
        content_html: (!body.is_empty()).then(|| format!("<p>{body}</p>")),
        body_text: body.to_owned(),
        image_url: None,
        images: Vec::new(),
        enclosure_url: None,
        enclosure_mime: None,
        duration_sec: None,
        published_at_ms: BASE_TIME_MS,
        published_at_source: PublishedAtSource::Feed,
        fetched_at_ms: BASE_TIME_MS + 2_000,
        read_state: RemoteState::False,
        starred_state: RemoteState::False,
    }
}

fn article_count(conn: &rusqlite::Connection, feed_id: i64) -> i64 {
    conn.query_row(
        "SELECT count(*) FROM articles WHERE feed_id=?1",
        [feed_id],
        |row| row.get(0),
    )
    .unwrap()
}

/// Scenario 1: Local-first direct fetch, then GReader remote sync with rewritten HTML & canonical/alternate URLs.
#[test]
fn local_first_then_remote_claims_row_with_html_rewrite_and_canonical_links() {
    let temp = TempDb::new("local-first");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://example.com/rss.xml", 42);

    let direct = direct_entry(
        "Rust Async Deep Dive",
        Some("https://www.example.com/posts/rust-async/?utm_source=rss"),
        Some("urn:uuid:rust-async-1"),
        "Original direct article content with clear prose.",
    );
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &direct)
        .unwrap()
        .unwrap();
    assert_eq!(r1.matched_level, MatchLevel::Inserted);
    assert!(r1.created);

    let raw_gr = r#"{
        "items": [{
            "id": "tag:google.com,2005:reader/item/0000000000000064",
            "originId": "urn:uuid:rust-async-1",
            "title": "Rust Async Deep Dive",
            "published": 1700000000,
            "canonical": [{"href": "https://example.com/posts/rust-async"}],
            "alternate": [{"href": "https://m.example.com/posts/rust-async?fbclid=xyz"}],
            "origin": {"streamId": "feed/42"},
            "categories": ["user/1/state/com.google/reading-list", "user/1/state/com.google/read"],
            "summary": {"content": "<div><p>Original direct article content with clear prose.</p></div>"}
        }]
    }"#;
    let parsed = parse_greader_items_json(raw_gr, BASE_TIME_MS + 5_000).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].remote_id, 0x64);
    assert_eq!(parsed[0].origin_feed_id, Some(42));
    assert_eq!(
        parsed[0].source_guid.as_deref(),
        Some("urn:uuid:rust-async-1")
    );

    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &parsed[0])
        .unwrap()
        .unwrap();
    assert_eq!(r2.article_id, r1.article_id);
    assert_eq!(r2.matched_level, MatchLevel::L2SourceGuid);
    assert!(!r2.created);
    assert!(
        !r2.content_replaced,
        "HTML wrapper rewrite must not cause churn"
    );
    assert!(r2.states_updated);
    assert_eq!(article_count(temp.conn(), feed_id), 1);

    let merged = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert_eq!(merged.remote_id, Some(100));
    assert_eq!(merged.remote_origin_feed_id, Some(42));
    assert!(merged.is_read);
    assert_eq!(merged.display_origin, "direct");
}

/// Scenario 2: Remote-first sync (Fever without GUID), then direct fetch backfills GUID & keeps remote binding/states.
#[test]
fn remote_first_then_direct_backfills_guid_and_preserves_remote_state() {
    let temp = TempDb::new("remote-first");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://example.com/rss.xml", 77);

    let mut rem = remote_entry(
        501,
        77,
        "Distributed Consensus Notes",
        Some("https://example.com/consensus"),
        None,
        "Remote summary text.",
    );
    rem.read_state = RemoteState::True;
    rem.starred_state = RemoteState::True;

    let r1 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(r1.matched_level, MatchLevel::Inserted);

    let dir = direct_entry(
        "Distributed Consensus Notes",
        Some("https://www.example.com/consensus/?utm_campaign=weekly"),
        Some("guid-consensus-501"),
        "Remote summary text.",
    );
    let r2 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();
    assert_eq!(r2.article_id, r1.article_id);
    assert_eq!(r2.matched_level, MatchLevel::L3UrlNorm);
    assert!(!r2.created);
    assert!(!r2.states_updated);
    assert_eq!(article_count(temp.conn(), feed_id), 1);

    let merged = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert_eq!(merged.source_guid.as_deref(), Some("guid-consensus-501"));
    assert_eq!(merged.remote_id, Some(501));
    assert_eq!(merged.remote_origin_feed_id, Some(77));
    assert!(merged.is_read, "direct must never reset remote read state");
    assert!(
        merged.is_starred,
        "direct must never reset remote star state"
    );
    let article_aliases = aliases::for_article(temp.conn(), r1.article_id).unwrap();
    assert!(article_aliases
        .iter()
        .any(|a| a.kind == "guid" && a.value == "guid-consensus-501"));
}

/// Scenario 3: `/daily` fixed URL beyond 7-day window stays separate.
#[test]
fn daily_fixed_url_beyond_7d_window_stays_separate() {
    let temp = TempDb::new("daily-url");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://news.example.com/rss", 10);

    let mut day1 = direct_entry(
        "Morning Briefing Issue 1",
        Some("https://news.example.com/daily"),
        None,
        "Day 1 briefing text.",
    );
    day1.published_at_ms = BASE_TIME_MS;
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &day1)
        .unwrap()
        .unwrap();

    let mut day9 = remote_entry(
        901,
        10,
        "Morning Briefing Issue 9",
        Some("https://news.example.com/daily"),
        None,
        "Day 9 briefing text.",
    );
    day9.published_at_ms = BASE_TIME_MS + 8 * DAY_MS;
    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &day9)
        .unwrap()
        .unwrap();
    assert_eq!(r2.matched_level, MatchLevel::Inserted);
    assert_ne!(r2.article_id, r1.article_id);
    assert_eq!(article_count(temp.conn(), feed_id), 2);
}

/// Scenario 4: Media proxy diff (Miniflux rewrites image URLs) does not trigger content replacement churn.
#[test]
fn media_proxy_diff_preserves_direct_body_and_images_without_churn() {
    let temp = TempDb::new("media-proxy");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://photo.example.com/feed", 20);

    let body_text = "A".repeat(200);
    let mut dir = direct_entry(
        "Mountain Photography Journal",
        Some("https://photo.example.com/mountains"),
        Some("guid-photo-1"),
        &body_text,
    );
    dir.content_html = Some(format!(
        "<p>{body_text}</p><img src=\"https://cdn.example.com/pic1.jpg\">"
    ));
    dir.images = vec!["https://cdn.example.com/pic1.jpg".to_owned()];
    dir.image_url = Some("https://cdn.example.com/pic1.jpg".to_owned());

    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();
    let before = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();

    let mut rem = remote_entry(
        2001,
        20,
        "Mountain Photography Journal",
        Some("https://photo.example.com/mountains"),
        Some("guid-photo-1"),
        &format!("{body_text} extra"),
    );
    rem.content_html = Some(format!(
        "<p>{body_text} extra</p><img src=\"https://miniflux.local/proxy/abc123\">"
    ));
    rem.images = vec!["https://miniflux.local/proxy/abc123".to_owned()];
    rem.image_url = Some("https://miniflux.local/proxy/abc123".to_owned());

    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(r2.article_id, r1.article_id);
    assert!(!r2.content_replaced);

    let after = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert_eq!(after.content_id, before.content_id);
    assert_eq!(after.display_origin, "direct");
    assert_eq!(
        after.image_url.as_deref(),
        Some("https://cdn.example.com/pic1.jpg")
    );
    assert_eq!(after.media_revision, before.media_revision);
}

/// Scenario 5: Empty body upgrades across origins cleanly.
#[test]
fn empty_body_upgrades_across_origins() {
    let temp = TempDb::new("empty-body");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://blog.example.com/rss", 30);

    let empty_dir = direct_entry(
        "Announcement Without Body",
        Some("https://blog.example.com/announce"),
        Some("guid-empty-1"),
        "",
    );
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &empty_dir)
        .unwrap()
        .unwrap();
    let before = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert!(before.content_id.is_none());

    let rem = remote_entry(
        3001,
        30,
        "Announcement Without Body",
        Some("https://blog.example.com/announce"),
        Some("guid-empty-1"),
        "Server fetched full article body text.",
    );
    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(r2.article_id, r1.article_id);
    assert!(r2.content_replaced);

    let after = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert!(after.content_id.is_some());
    assert_eq!(after.display_origin, "remote");
}

/// Scenario 6: Fever missing enclosure & GReader missing duration preserve direct podcast media fields.
#[test]
fn fever_missing_enclosure_and_greader_missing_duration_preserve_direct_media() {
    let temp = TempDb::new("fever-enclosure");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://pod.example.com/rss", 40);

    let mut dir = direct_entry(
        "Episode 42: SQLite Internals",
        Some("https://pod.example.com/ep42"),
        Some("ep-42-guid"),
        "Episode 42 show notes.",
    );
    dir.enclosure_url = Some("https://cdn.pod.example.com/ep42.mp3".to_owned());
    dir.enclosure_mime = Some("audio/mpeg".to_owned());
    dir.duration_sec = Some(3600);

    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();

    // Fever has no enclosure, no GUID, no duration
    let raw_fever = r#"{
        "api_version": 3,
        "auth": 1,
        "items": [{
            "id": "40042",
            "feed_id": "40",
            "title": "Episode 42: SQLite Internals",
            "url": "https://pod.example.com/ep42",
            "html": "<p>Episode 42 show notes.</p>",
            "is_read": 0,
            "is_saved": 1,
            "created_on_time": 1700000000
        }]
    }"#;
    let fever_entries = parse_fever_items_json(raw_fever, BASE_TIME_MS + 3_000).unwrap();
    assert!(fever_entries[0].enclosure_url.is_none());
    assert!(fever_entries[0].duration_sec.is_none());

    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &fever_entries[0])
        .unwrap()
        .unwrap();
    assert_eq!(r2.article_id, r1.article_id);
    assert_eq!(r2.matched_level, MatchLevel::L3UrlNorm);

    let merged = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert_eq!(
        merged.enclosure_url.as_deref(),
        Some("https://cdn.pod.example.com/ep42.mp3")
    );
    assert_eq!(merged.enclosure_mime.as_deref(), Some("audio/mpeg"));
    assert_eq!(merged.duration_sec, Some(3600));
    assert!(merged.is_starred);

    // GReader carries enclosure but has no duration field -> must also preserve direct duration_sec
    let raw_gr = r#"{
        "items": [{
            "id": "tag:google.com,2005:reader/item/0000000000009c6a",
            "originId": "ep-42-guid",
            "title": "Episode 42: SQLite Internals",
            "published": 1700000000,
            "canonical": [{"href": "https://pod.example.com/ep42"}],
            "origin": {"streamId": "feed/40"},
            "categories": ["user/1/state/com.google/starred"],
            "enclosure": [{"url": "https://cdn.pod.example.com/ep42.mp3", "type": "audio/mpeg"}],
            "summary": {"content": "<p>Episode 42 show notes.</p>"}
        }]
    }"#;
    let gr_entries = parse_greader_items_json(raw_gr, BASE_TIME_MS + 4_000).unwrap();
    assert!(gr_entries[0].duration_sec.is_none());
    let r3 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &gr_entries[0])
        .unwrap()
        .unwrap();
    assert_eq!(r3.article_id, r1.article_id);
    assert_eq!(r3.matched_level, MatchLevel::L1RemoteId);
    let after_gr = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert_eq!(after_gr.duration_sec, Some(3600));
    assert_eq!(
        after_gr.enclosure_url.as_deref(),
        Some("https://cdn.pod.example.com/ep42.mp3")
    );
}

/// Scenario 7: Unilateral `inferred_fetch` enforces 48h window AND title equality at L3.
#[test]
fn unilateral_inferred_fetch_enforces_48h_window_and_title_equality() {
    let temp = TempDb::new("inferred-48h");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://feed.example.com/rss", 50);

    let mut dir = direct_entry(
        "Weekly Release Digest",
        Some("https://feed.example.com/digest"),
        None,
        "Digest body.",
    );
    dir.published_at_source = PublishedAtSource::InferredFetch;
    dir.published_at_ms = BASE_TIME_MS;
    dir.fetched_at_ms = BASE_TIME_MS;
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();

    // 72h later (> 48h even though < 7d) with same URL and same title -> must NOT merge
    let mut too_far = remote_entry(
        5001,
        50,
        "Weekly Release Digest",
        Some("https://feed.example.com/digest"),
        None,
        "Digest body.",
    );
    too_far.published_at_source = PublishedAtSource::Feed;
    too_far.published_at_ms = BASE_TIME_MS + 72 * HOUR_MS;
    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &too_far)
        .unwrap()
        .unwrap();
    assert_eq!(r2.matched_level, MatchLevel::Inserted);
    assert_ne!(r2.article_id, r1.article_id);

    // Within 24h but different title -> must NOT merge under unilateral inferred_fetch
    let mut diff_title = remote_entry(
        5002,
        50,
        "Completely Different Edition",
        Some("https://feed.example.com/digest"),
        None,
        "Other body.",
    );
    diff_title.published_at_source = PublishedAtSource::Feed;
    diff_title.published_at_ms = BASE_TIME_MS + 24 * HOUR_MS;
    let r3 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &diff_title)
        .unwrap()
        .unwrap();
    assert_eq!(r3.matched_level, MatchLevel::Inserted);

    // Within 24h AND equal title -> merges at L3!
    let mut matching = remote_entry(
        5003,
        50,
        "Weekly Release Digest",
        Some("https://feed.example.com/digest"),
        None,
        "Digest body.",
    );
    matching.published_at_source = PublishedAtSource::Feed;
    matching.published_at_ms = BASE_TIME_MS + 24 * HOUR_MS;
    let r4 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &matching)
        .unwrap()
        .unwrap();
    assert_eq!(r4.article_id, r1.article_id);
    assert_eq!(r4.matched_level, MatchLevel::L3UrlNorm);
}

/// Scenario 8: 2-char Chinese title "日报" (6 UTF-8 bytes, 2 Unicode chars) is rejected at L4.
#[test]
fn short_cjk_title_under_4_unicode_chars_rejected_at_l4() {
    let temp = TempDb::new("short-cjk");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://cn.example.com/rss", 60);

    let dir = direct_entry(
        "日报",
        Some("https://cn.example.com/day-1"),
        None,
        "今日要闻第一篇。",
    );
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();

    // Even across different hosts and within 1 hour, 2-char title must NOT merge at L4
    let rem = remote_entry(
        6001,
        60,
        "日报",
        Some("https://t.co/short-daily"),
        None,
        "另一篇日报内容。",
    );
    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(r2.matched_level, MatchLevel::Inserted);
    assert_ne!(r2.article_id, r1.article_id);
    assert_eq!(article_count(temp.conn(), feed_id), 2);
}

/// Scenario 9: L4 rejects same-host different-URL, but allows cross-host shortener/redirect.
#[test]
fn l4_rejects_same_host_diff_url_but_allows_cross_host_shortener() {
    let temp = TempDb::new("l4-host-guard");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://tech.example.com/rss", 70);

    let dir = direct_entry(
        "Quarterly Engineering Retrospective",
        Some("https://www.tech.example.com/posts/q1-retro"),
        None,
        "Q1 retro content.",
    );
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();

    // Same normalized host (`tech.example.com`) with different URL path -> MUST reject at L4
    let same_host = remote_entry(
        7001,
        70,
        "Quarterly Engineering Retrospective",
        Some("http://m.tech.example.com/posts/q2-retro"),
        None,
        "Q2 retro content.",
    );
    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &same_host)
        .unwrap()
        .unwrap();
    assert_eq!(r2.matched_level, MatchLevel::Inserted);
    assert_ne!(r2.article_id, r1.article_id);

    // Cross-host shortener (`bit.ly`) matching `r1` (only `r1` has `remote_id IS NULL`) -> MUST merge at L4
    let shortener = remote_entry(
        7002,
        70,
        "Quarterly Engineering Retrospective",
        Some("https://bit.ly/q1-retro-short"),
        None,
        "Q1 retro content.",
    );
    let r3 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &shortener)
        .unwrap()
        .unwrap();
    assert_eq!(r3.article_id, r1.article_id);
    assert_eq!(r3.matched_level, MatchLevel::L4TitleWindow);
    assert_eq!(article_count(temp.conn(), feed_id), 2);
}

/// Scenario 10: Dual non-empty unequal GUIDs reject both L3 and L4 merges.
#[test]
fn dual_unequal_guids_reject_l3_and_l4_merges() {
    let temp = TempDb::new("dual-guid");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://feed.example.com/rss", 80);

    let dir = direct_entry(
        "Live Election Updates",
        Some("https://feed.example.com/live-updates"),
        Some("guid-part-1"),
        "Part 1 update.",
    );
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();

    // Same URL AND same title AND same timestamp, but distinct non-empty GUID -> must NOT merge at L3
    let rem = remote_entry(
        8001,
        80,
        "Live Election Updates",
        Some("https://feed.example.com/live-updates"),
        Some("guid-part-2"),
        "Part 2 update.",
    );
    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(r2.matched_level, MatchLevel::Inserted);
    assert_ne!(r2.article_id, r1.article_id);

    // Cross-host shortener + identical long title + distinct non-empty GUID -> must NOT merge at L4 either
    let rem_l4_diff_guid = remote_entry(
        8002,
        80,
        "Live Election Updates",
        Some("https://t.co/live-part-3"),
        Some("guid-part-3"),
        "Part 3 update.",
    );
    let r3 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem_l4_diff_guid)
        .unwrap()
        .unwrap();
    assert_eq!(r3.matched_level, MatchLevel::Inserted);
    assert_eq!(article_count(temp.conn(), feed_id), 3);

    // L4 enclosure guard: distinct enclosures reject L4, while missing enclosure merges at L4
    let mut pod_dir = direct_entry(
        "Audio Briefing Episode Alpha",
        Some("https://audio.example.com/alpha"),
        None,
        "Audio notes.",
    );
    pod_dir.enclosure_url = Some("https://cdn.audio.example.com/alpha.mp3".to_owned());
    let pod_r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &pod_dir)
        .unwrap()
        .unwrap();

    let mut pod_diff_enc = remote_entry(
        8003,
        80,
        "Audio Briefing Episode Alpha",
        Some("https://short.example.org/alpha-2"),
        None,
        "Audio notes 2.",
    );
    pod_diff_enc.enclosure_url = Some("https://cdn.audio.example.com/beta.mp3".to_owned());
    let pod_r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &pod_diff_enc)
        .unwrap()
        .unwrap();
    assert_eq!(pod_r2.matched_level, MatchLevel::Inserted);

    let pod_no_enc = remote_entry(
        8004,
        80,
        "Audio Briefing Episode Alpha",
        Some("https://short.example.org/alpha-1"),
        None,
        "Audio notes.",
    );
    let pod_r3 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &pod_no_enc)
        .unwrap()
        .unwrap();
    assert_eq!(pod_r3.article_id, pod_r1.article_id);
    assert_eq!(pod_r3.matched_level, MatchLevel::L4TitleWindow);
}

/// Scenario 11: Multi-candidate ambiguity rejects merging (L3 >=2 does NOT fall through to L4; L4 >=2 inserts).
#[test]
fn multi_candidate_ambiguity_rejects_merge_without_falling_through() {
    let temp = TempDb::new("ambiguity");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://dup.example.com/rss", 90);

    // Insert 2 distinct unbound articles with the same URL (distinguished by distinct GUIDs)
    let d1 = direct_entry(
        "Ambiguous Shared Page One",
        Some("https://dup.example.com/shared"),
        Some("guid-ambig-1"),
        "Body one.",
    );
    let d2 = direct_entry(
        "Ambiguous Shared Page Two",
        Some("https://dup.example.com/shared"),
        Some("guid-ambig-2"),
        "Body two.",
    );
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &d1)
        .unwrap()
        .unwrap();
    let r2 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &d2)
        .unwrap()
        .unwrap();
    assert_ne!(r1.article_id, r2.article_id);

    // Remote entry without GUID matches BOTH at L3 -> L3 ambiguity MUST insert directly (no fallthrough to L4 even though title matches d1!)
    let rem = remote_entry(
        9001,
        90,
        "Ambiguous Shared Page One",
        Some("https://dup.example.com/shared"),
        None,
        "Body from remote.",
    );
    let r3 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(r3.matched_level, MatchLevel::Inserted);
    assert_eq!(article_count(temp.conn(), feed_id), 3);

    // Also verify L4 ambiguity: two unbound rows with same title & different shortener URLs
    let l4_a = direct_entry(
        "Duplicate Headline Across Feeds",
        Some("https://host-a.example.com/1"),
        Some("guid-l4-a"),
        "A",
    );
    let l4_b = direct_entry(
        "Duplicate Headline Across Feeds",
        Some("https://host-b.example.com/2"),
        Some("guid-l4-b"),
        "B",
    );
    reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &l4_a).unwrap();
    reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &l4_b).unwrap();

    let l4_rem = remote_entry(
        9002,
        90,
        "Duplicate Headline Across Feeds",
        Some("https://short.example.org/x"),
        None,
        "C",
    );
    let r4 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &l4_rem)
        .unwrap()
        .unwrap();
    assert_eq!(r4.matched_level, MatchLevel::Inserted);
    assert_eq!(article_count(temp.conn(), feed_id), 6);
}

/// Scenario 12: Cross-origin hysteresis prevents ping-pong and switches only past threshold (delta or image upgrade).
#[test]
fn cross_origin_hysteresis_blocks_ping_pong_and_switches_at_threshold() {
    let temp = TempDb::new("hysteresis");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://hyst.example.com/rss", 100);

    let initial_body = "x".repeat(200);
    let dir = direct_entry(
        "Hysteresis Benchmark Article",
        Some("https://hyst.example.com/article"),
        Some("guid-hyst-1"),
        &initial_body,
    );
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();

    // Remote is slightly longer (+50 chars < max(80, 200/5)=80) -> MUST NOT replace
    let rem_small = remote_entry(
        10001,
        100,
        "Hysteresis Benchmark Article",
        Some("https://hyst.example.com/article"),
        Some("guid-hyst-1"),
        &"x".repeat(250),
    );
    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem_small)
        .unwrap()
        .unwrap();
    assert!(!r2.content_replaced);
    assert_eq!(
        articles::get(temp.conn(), r1.article_id)
            .unwrap()
            .unwrap()
            .display_origin,
        "direct"
    );

    // Remote is >= 200 + 80 = 280 chars -> MUST replace and switch display_origin to 'remote'
    let rem_big = remote_entry(
        10001,
        100,
        "Hysteresis Benchmark Article",
        Some("https://hyst.example.com/article"),
        Some("guid-hyst-1"),
        &"y".repeat(280),
    );
    let r3 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem_big)
        .unwrap()
        .unwrap();
    assert!(r3.content_replaced);
    assert_eq!(
        articles::get(temp.conn(), r1.article_id)
            .unwrap()
            .unwrap()
            .display_origin,
        "remote"
    );

    // Direct re-runs with original 200 chars -> MUST NOT ping-pong back!
    let r4 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();
    assert!(!r4.content_replaced);
    assert_eq!(
        articles::get(temp.conn(), r1.article_id)
            .unwrap()
            .unwrap()
            .display_origin,
        "remote"
    );

    // Direct upgrades with an image AND >= 90% text (260 >= 280 * 0.9 = 252) -> MUST replace!
    let mut dir_with_img = direct_entry(
        "Hysteresis Benchmark Article",
        Some("https://hyst.example.com/article"),
        Some("guid-hyst-1"),
        &"z".repeat(260),
    );
    dir_with_img.content_html = Some(format!(
        "<p>{}</p><img src=\"https://hyst.example.com/hero.jpg\">",
        "z".repeat(260)
    ));
    dir_with_img.images = vec!["https://hyst.example.com/hero.jpg".to_owned()];
    let r5 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir_with_img)
        .unwrap()
        .unwrap();
    assert!(r5.content_replaced);
    assert_eq!(
        articles::get(temp.conn(), r1.article_id)
            .unwrap()
            .unwrap()
            .display_origin,
        "direct"
    );
}

/// Scenario 13: Readability displayed body and `page` cover are never overwritten by direct or remote reconciler.
#[test]
fn readability_body_and_page_cover_are_never_overwritten_by_reconciler() {
    let temp = TempDb::new("readability-protect");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://read.example.com/rss", 110);

    let dir = direct_entry(
        "Longform Investigative Report",
        Some("https://read.example.com/report"),
        Some("guid-report-1"),
        "Short RSS excerpt.",
    );
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();

    // User triggers Readability extraction and sets a 'page' cover
    let (readability_cid, _) = contents::replace_readability(
        temp.conn(),
        r1.article_id,
        &contents::ContentInput {
            extraction_source: "readability",
            content_html: Some("<article><p>Full extracted readability text.</p></article>"),
            body_text: "Full extracted readability text.",
            images: &[],
            fulltext_extracted: true,
            base_url: Some("https://read.example.com/report"),
        },
    )
    .unwrap();
    temp.conn()
        .execute(
            "UPDATE articles SET image_url='https://read.example.com/og-cover.jpg',image_source='page' WHERE id=?1",
            [r1.article_id],
        )
        .unwrap();

    // Remote arrives with a huge RSS body and an RSS cover -> Readability & page cover MUST survive
    let mut rem = remote_entry(
        11001,
        110,
        "Longform Investigative Report",
        Some("https://read.example.com/report"),
        Some("guid-report-1"),
        &"R".repeat(2000),
    );
    rem.image_url = Some("https://miniflux.local/proxy/rss-thumb.jpg".to_owned());
    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(r2.article_id, r1.article_id);
    assert!(!r2.content_replaced);

    let after = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert_eq!(after.content_id, Some(readability_cid));
    assert_eq!(after.display_origin, "readability");
    assert_ne!(after.rss_content_id, Some(readability_cid));
    assert_eq!(
        after.image_url.as_deref(),
        Some("https://read.example.com/og-cover.jpg")
    );
    assert_eq!(after.image_source, "page");
}

/// Scenario 14: Pre-emptive local read/star creates `awaiting_binding`, remote claim promotes to `pending`
/// and does NOT overwrite local state; `RemoteState::Missing` also never resets local state.
#[test]
fn preemptive_local_read_star_promotes_awaiting_to_pending_without_remote_overwrite() {
    let temp = TempDb::new("preemptive-intent");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://fast.example.com/rss", 120);

    let dir = direct_entry(
        "Breaking Systems Release",
        Some("https://fast.example.com/release"),
        Some("guid-fast-1"),
        "Release notes content.",
    );
    let r1 = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &dir)
        .unwrap()
        .unwrap();

    // User reads and stars BEFORE remote sync has seen the article
    articles::set_read(temp.conn(), r1.article_id, true, 3, true).unwrap();
    articles::set_starred(temp.conn(), r1.article_id, true, 3, true).unwrap();
    let stats_before = sync_state::stats(temp.conn(), 3).unwrap();
    assert_eq!(stats_before.awaiting_binding, 2);
    assert_eq!(stats_before.pending, 0);

    // Remote arrives saying unread & unstarred -> claim promotes intents to pending and keeps local true/true!
    let mut rem = remote_entry(
        12001,
        120,
        "Breaking Systems Release",
        Some("https://fast.example.com/release"),
        Some("guid-fast-1"),
        "Release notes content.",
    );
    rem.read_state = RemoteState::False;
    rem.starred_state = RemoteState::False;

    let r2 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 3, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(r2.article_id, r1.article_id);
    assert_eq!(r2.promoted_intents, 2);
    assert!(!r2.states_updated);

    let stats_after = sync_state::stats(temp.conn(), 3).unwrap();
    assert_eq!(stats_after.awaiting_binding, 0);
    assert_eq!(stats_after.pending, 2);

    let after = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert!(after.is_read, "preemptive local read must not be clobbered");
    assert!(
        after.is_starred,
        "preemptive local star must not be clobbered"
    );

    // Even after intents are acknowledged/cleared, RemoteState::Missing must NOT reset states
    let dequeued = sync_state::dequeue(temp.conn(), 3, 10).unwrap();
    assert_eq!(dequeued.len(), 2);
    for item in &dequeued {
        assert!(sync_state::acknowledge(temp.conn(), item).unwrap());
    }
    rem.read_state = RemoteState::Missing;
    rem.starred_state = RemoteState::Missing;
    let r3 = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 3, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(r3.matched_level, MatchLevel::L1RemoteId);
    assert!(!r3.states_updated);
    let after_missing = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert!(after_missing.is_read);
    assert!(after_missing.is_starred);

    // M1 regression: feed rebind triggers `feeds_remote_origin_invalidate` (clearing remote_origin_feed_id)
    // and demotes sync_queue intents to `awaiting_binding`; L1 re-proof must restore remote_origin_feed_id
    // AND promote `awaiting_binding -> pending`!
    articles::set_read(temp.conn(), r1.article_id, false, 3, true).unwrap();
    let feed_now = feeds::get(temp.conn(), feed_id).unwrap().unwrap();
    assert!(
        feeds::bind_remote(temp.conn(), feed_id, Some(121), feed_now.lifecycle_version).unwrap()
    );
    let feed_rebound = feeds::get(temp.conn(), feed_id).unwrap().unwrap();
    let invalidated = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert_eq!(invalidated.remote_id, Some(12001));
    assert_eq!(invalidated.remote_origin_feed_id, None);
    let demoted_stats = sync_state::stats(temp.conn(), 3).unwrap();
    assert_eq!(demoted_stats.awaiting_binding, 1);
    assert_eq!(demoted_stats.pending, 0);

    rem.origin_feed_id = Some(121);
    rem.read_state = RemoteState::True;
    let r4 = reconcile_remote_entry(
        temp.conn(),
        feed_id,
        feed_rebound.lifecycle_version,
        3,
        &rem,
    )
    .unwrap()
    .unwrap();
    assert_eq!(r4.matched_level, MatchLevel::L1RemoteId);
    assert_eq!(r4.promoted_intents, 1);
    assert!(
        !r4.states_updated,
        "demoted local read=false intent must not be overwritten during re-proof"
    );
    let restored = articles::get(temp.conn(), r1.article_id).unwrap().unwrap();
    assert_eq!(restored.remote_origin_feed_id, Some(121));
    assert!(!restored.is_read);
    let promoted_stats = sync_state::stats(temp.conn(), 3).unwrap();
    assert_eq!(promoted_stats.awaiting_binding, 0);
    assert_eq!(promoted_stats.pending, 1);
    let ready = sync_state::dequeue(temp.conn(), 3, 10).unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].article_id, r1.article_id);
    assert!(!ready[0].desired_state);
}

/// Scenario 15: Provider parser contracts (GR/Fever), effective_fetch_policy matrix, local feed rejecting
/// `FetchPolicy::Remote`, CAS stale generation/lifecycle abort, and cross-feed validation.
#[test]
fn provider_parsers_fetch_policy_matrix_and_cas_guards() {
    // 1. Effective fetch policy matrix
    assert_eq!(
        effective_fetch_policy(
            false,
            SyncMode::FollowRemote,
            EntityOrigin::Remote,
            Some(1),
            FetchPolicy::Remote
        ),
        EffectiveFetchPolicy::Direct
    );
    assert_eq!(
        effective_fetch_policy(
            true,
            SyncMode::FollowRemote,
            EntityOrigin::Local,
            None,
            FetchPolicy::Inherit
        ),
        EffectiveFetchPolicy::Direct
    );
    assert_eq!(
        effective_fetch_policy(
            true,
            SyncMode::FollowRemote,
            EntityOrigin::Local,
            None,
            FetchPolicy::Remote
        ),
        EffectiveFetchPolicy::Direct
    );
    assert_eq!(
        effective_fetch_policy(
            true,
            SyncMode::FollowRemote,
            EntityOrigin::Remote,
            Some(9),
            FetchPolicy::Inherit
        ),
        EffectiveFetchPolicy::RemoteOnly
    );
    assert_eq!(
        effective_fetch_policy(
            true,
            SyncMode::LocalDirect,
            EntityOrigin::Remote,
            Some(9),
            FetchPolicy::Inherit
        ),
        EffectiveFetchPolicy::Direct
    );
    assert_eq!(
        effective_fetch_policy(
            true,
            SyncMode::LocalDirect,
            EntityOrigin::Remote,
            Some(9),
            FetchPolicy::Remote
        ),
        EffectiveFetchPolicy::RemoteOnly
    );
    assert_eq!(
        effective_fetch_policy(
            true,
            SyncMode::FollowRemote,
            EntityOrigin::Remote,
            Some(9),
            FetchPolicy::Direct
        ),
        EffectiveFetchPolicy::Direct
    );

    // 2. Local unbound feed forbidden from selecting FetchPolicy::Remote (repo + DB CHECK)
    let temp = TempDb::new("policy-and-cas");
    let local_feed = feeds::create(
        temp.conn(),
        feeds::NewFeed {
            folder_id: None,
            feed_url: "https://local-only.example.com/rss",
            site_url: None,
            title: "Local Only",
            favicon_url: None,
            origin: EntityOrigin::Local,
        },
    )
    .unwrap();
    let err = feeds::set_fetch_policy(temp.conn(), local_feed, FetchPolicy::Remote).unwrap_err();
    assert_eq!(err.code, ErrorCode::Validate);

    // 3. GReader parser contracts: missing items -> Protocol; missing categories -> Missing vs [] -> False;
    //    synthetic tag:google.com originId stripped; user label com.google/read not confused with state tag.
    assert_eq!(
        parse_greader_items_json(r#"{}"#, BASE_TIME_MS)
            .unwrap_err()
            .code,
        ErrorCode::Protocol
    );
    let gr = parse_remote_items_json(
        ProviderKind::GReader,
        r#"{"items":[
            {"id":"1791440000000000","originId":"tag:google.com,2005:reader/item/abc","title":"No Cats","categories":null,"canonical":null,"alternate":null,"enclosure":null},
            {"id":"tag:google.com,2005:reader/item/000000000000000f","categories":["user/2/label/com.google/read"],"title":"Label Trap"},
            {"id":"16","categories":[],"title":"Explicit Empty Cats"}
        ]}"#,
        BASE_TIME_MS,
    )
    .unwrap();
    assert_eq!(gr[0].remote_id, 1_791_440_000_000_000);
    assert!(gr[0].source_guid.is_none());
    assert_eq!(gr[0].read_state, RemoteState::Missing);
    assert_eq!(gr[0].starred_state, RemoteState::Missing);
    assert_eq!(gr[0].published_at_source, PublishedAtSource::InferredFetch);
    assert_eq!(gr[1].remote_id, 15);
    assert_eq!(gr[1].read_state, RemoteState::False);
    assert_eq!(gr[1].starred_state, RemoteState::False);
    assert_eq!(gr[2].remote_id, 16);
    assert_eq!(gr[2].read_state, RemoteState::False);
    assert_eq!(gr[2].starred_state, RemoteState::False);

    // 4. Fever parser contracts: auth != 1 -> Auth; missing items -> Protocol; hex/negative/overflow ID -> Protocol; bad bool -> Protocol
    assert_eq!(
        parse_fever_items_json(r#"{"auth":0,"items":[]}"#, BASE_TIME_MS)
            .unwrap_err()
            .code,
        ErrorCode::Auth
    );
    assert_eq!(
        parse_fever_items_json(r#"{"auth":1}"#, BASE_TIME_MS)
            .unwrap_err()
            .code,
        ErrorCode::Protocol
    );
    for bad_fever_json in [
        r#"{"auth":1,"items":[{"id":"0x10","title":"Hex"}]}"#,
        r#"{"auth":1,"items":[{"id":-1,"title":"NegInt"}]}"#,
        r#"{"auth":1,"items":[{"id":"-1","title":"NegStr"}]}"#,
        r#"{"auth":1,"items":[{"id":"9223372036854775808","title":"OverflowStr"}]}"#,
        r#"{"auth":1,"items":[{"id":1,"is_read":2,"title":"Bad Bool"}]}"#,
    ] {
        assert_eq!(
            parse_fever_items_json(bad_fever_json, BASE_TIME_MS)
                .unwrap_err()
                .code,
            ErrorCode::Protocol,
            "expected Protocol error for {bad_fever_json}"
        );
    }
    let fv = parse_remote_items_json(
        ProviderKind::Fever,
        r#"{"auth":1,"items":[{"id":"1791440000000001","feed_id":"99","title":"Fever OK"}]}"#,
        BASE_TIME_MS,
    )
    .unwrap();
    assert_eq!(fv[0].remote_id, 1_791_440_000_000_001);
    assert_eq!(fv[0].origin_feed_id, Some(99));
    assert_eq!(fv[0].read_state, RemoteState::Missing);
    assert_eq!(fv[0].starred_state, RemoteState::Missing);

    // 5. CAS guards & cross-feed validation
    let (feed_a, fetch_gen_a, lifecycle_a) =
        create_bound_feed(temp.conn(), "https://a.example.com/rss", 200);
    let (feed_b, _, lifecycle_b) = create_bound_feed(temp.conn(), "https://b.example.com/rss", 201);

    let d = direct_entry("CAS Test", Some("https://a.example.com/1"), None, "Body");
    assert!(
        reconcile_direct_entry(temp.conn(), feed_a, fetch_gen_a + 1, &d)
            .unwrap()
            .is_none()
    );

    let rem_wrong_origin = remote_entry(20001, 999, "Wrong Origin", None, None, "Body");
    assert_eq!(
        reconcile_remote_entry(temp.conn(), feed_a, lifecycle_a, 1, &rem_wrong_origin)
            .unwrap_err()
            .code,
        ErrorCode::Validate
    );

    let rem_ok = remote_entry(
        20002,
        200,
        "Valid Origin",
        Some("https://a.example.com/2"),
        None,
        "Body",
    );
    assert!(
        reconcile_remote_entry(temp.conn(), feed_a, lifecycle_a + 1, 1, &rem_ok)
            .unwrap()
            .is_none()
    );
    let inserted = reconcile_remote_entry(temp.conn(), feed_a, lifecycle_a, 1, &rem_ok)
        .unwrap()
        .unwrap();
    assert_eq!(inserted.matched_level, MatchLevel::Inserted);

    // Same remote_id arriving under another feed_b (with feed_b's origin_feed_id) -> cross-feed L1 conflict rejected!
    let rem_cross_feed = remote_entry(20002, 201, "Cross Feed Hijack", None, None, "Body");
    assert_eq!(
        reconcile_remote_entry(temp.conn(), feed_b, lifecycle_b, 1, &rem_cross_feed)
            .unwrap_err()
            .code,
        ErrorCode::Validate
    );
    assert_eq!(
        articles::get(temp.conn(), inserted.article_id)
            .unwrap()
            .unwrap()
            .display_origin,
        serde_json::to_string(&DisplayOrigin::Remote)
            .unwrap()
            .trim_matches('"')
    );

    // 6. Write-boundary sanitize(html, base_url) & script-only HTML emptiness guard through reconciler
    let mut xss_entry = direct_entry(
        "Sanitize Boundary Check",
        Some("https://a.example.com/posts/item-1"),
        Some("guid-xss-1"),
        "",
    );
    xss_entry.content_html =
        Some(r#"<script>alert(1)</script><p>Safe</p><img src="/img/pic.png">"#.to_owned());
    let xss_out = reconcile_direct_entry(temp.conn(), feed_a, fetch_gen_a, &xss_entry)
        .unwrap()
        .unwrap();
    let detail = articles::get_detail(temp.conn(), xss_out.article_id)
        .unwrap()
        .unwrap();
    let stored_html = detail.content.unwrap().content_html.unwrap();
    assert!(!stored_html.contains("<script"));
    assert!(stored_html.contains("https://a.example.com/img/pic.png"));

    // Script-only HTML must NOT create an empty content row or clobber existing content
    let mut script_only = direct_entry(
        "Script Only Entry",
        Some("https://a.example.com/posts/script-only"),
        Some("guid-script-only"),
        "",
    );
    script_only.content_html = Some("<script>alert(1)</script>".to_owned());
    let script_out = reconcile_direct_entry(temp.conn(), feed_a, fetch_gen_a, &script_only)
        .unwrap()
        .unwrap();
    assert!(articles::get(temp.conn(), script_out.article_id)
        .unwrap()
        .unwrap()
        .content_id
        .is_none());
}

/// Spec B-3 regression: summary backfill/update alone must NOT bump `ai_epoch`
/// or delete valid `ai_artifacts` / `ai_segments` (since `ai_cache_signature` excludes summary).
#[test]
fn summary_change_alone_preserves_ai_epoch_and_cached_artifacts() {
    let temp = TempDb::new("summary-ai-cache");
    let (feed_id, fetch_gen, lifecycle) =
        create_bound_feed(temp.conn(), "https://ai.example.com/rss", 60);

    let mut initial = direct_entry(
        "Stable Article Title",
        Some("https://ai.example.com/post-1"),
        Some("guid-ai-1"),
        "Body text stays unchanged across summary updates.",
    );
    initial.summary = None;
    let first = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &initial)
        .unwrap()
        .unwrap();
    let aid = first.article_id;
    let epoch_before = articles::get(temp.conn(), aid).unwrap().unwrap().ai_epoch;

    app_lib::storage::repo::ai_cache::put(temp.conn(), aid, "summary", "cached summary", "sig-1")
        .unwrap();
    app_lib::storage::repo::ai_cache::put_segment(
        temp.conn(),
        aid,
        "translation",
        "sig-1",
        0,
        "<p>cached translation</p>",
    )
    .unwrap();

    // 1. Cross-origin summary backfill (remote fills missing summary while title/content stay unchanged)
    let mut rem = remote_entry(
        6001,
        60,
        "Stable Article Title",
        Some("https://ai.example.com/post-1"),
        Some("guid-ai-1"),
        "Body text stays unchanged across summary updates.",
    );
    rem.summary = Some("<p>Backfilled summary from remote.</p>".to_owned());
    let second = reconcile_remote_entry(temp.conn(), feed_id, lifecycle, 1, &rem)
        .unwrap()
        .unwrap();
    assert_eq!(second.article_id, aid);
    assert!(!second.content_replaced);
    assert!(second.metadata_or_rss_updated);

    let after_backfill = articles::get(temp.conn(), aid).unwrap().unwrap();
    assert_eq!(after_backfill.ai_epoch, epoch_before);
    assert!(after_backfill
        .summary
        .as_deref()
        .is_some_and(|s| s.contains("Backfilled summary")));
    let artifact_count: i64 = temp
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM ai_artifacts WHERE article_id=?1",
            [aid],
            |r| r.get(0),
        )
        .unwrap();
    let segment_count: i64 = temp
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM ai_segments WHERE article_id=?1",
            [aid],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        artifact_count, 1,
        "summary backfill must preserve ai_artifacts"
    );
    assert_eq!(
        segment_count, 1,
        "summary backfill must preserve ai_segments"
    );

    // 2. Same-origin summary revision (title & body unchanged) must also preserve AI cache
    let mut updated_summary = initial.clone();
    updated_summary.summary = Some("<p>Updated RSS summary only.</p>".to_owned());
    let third = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &updated_summary)
        .unwrap()
        .unwrap();
    assert_eq!(third.article_id, aid);
    assert_eq!(
        articles::get(temp.conn(), aid).unwrap().unwrap().ai_epoch,
        epoch_before
    );
    let artifact_count_after: i64 = temp
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM ai_artifacts WHERE article_id=?1",
            [aid],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        artifact_count_after, 1,
        "summary-only revision must preserve ai_artifacts"
    );

    // 3. Same-origin title change MUST bump ai_epoch and clear ai_artifacts & ai_segments
    let mut title_changed = updated_summary;
    title_changed.title = "Revised Article Title".to_owned();
    let fourth = reconcile_direct_entry(temp.conn(), feed_id, fetch_gen, &title_changed)
        .unwrap()
        .unwrap();
    assert_eq!(fourth.article_id, aid);
    assert_eq!(
        articles::get(temp.conn(), aid).unwrap().unwrap().ai_epoch,
        epoch_before + 1
    );
    let remaining_ai: i64 = temp
        .conn()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM ai_artifacts WHERE article_id=?1)+(SELECT COUNT(*) FROM ai_segments WHERE article_id=?1)",
            [aid],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        remaining_ai, 0,
        "title change must invalidate ai_artifacts and ai_segments"
    );
}
