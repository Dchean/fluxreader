//! Bidirectional L1-L4 article alignment engine between direct RSS fetches and remote sync entries.

use crate::contract::{
    DisplayOrigin, PublishedAtSource, BODY_HYSTERESIS_MIN_DELTA_CHARS_COUNT,
    BODY_HYSTERESIS_RATIO_DIVISOR, RECONCILE_FALLBACK_TIME_WINDOW_MS,
    RECONCILE_FEED_TIME_WINDOW_MS, RECONCILE_L4_MIN_TITLE_CHARS_COUNT,
};
use crate::sanitize;
use crate::storage::{
    repo::{
        aliases,
        articles::{self, title_norm, NewArticle},
        contents::{self, ContentInput},
        sync_state,
    },
    url_norm::normalize_url,
    writer::with_write_savepoint,
    ContractError, ErrorCode, Result,
};
use crate::sync::providers::{CanonicalRemoteEntry, DirectEntry, RemoteState};
use rusqlite::{params, types::Value as SqlValue, Connection, OptionalExtension};
use std::collections::{BTreeSet, HashSet};

const SYNTHETIC_GUID_PREFIX: &str = "tag:google.com,";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchLevel {
    L1RemoteId,
    L2SourceGuid,
    L3UrlNorm,
    L4TitleWindow,
    Inserted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileOutcome {
    pub article_id: i64,
    pub matched_level: MatchLevel,
    pub created: bool,
    pub content_replaced: bool,
    pub metadata_or_rss_updated: bool,
    pub promoted_intents: usize,
    pub states_updated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IncomingOrigin {
    Direct,
    Remote,
}

impl IncomingOrigin {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Remote => "remote",
        }
    }

    const fn display_origin(self) -> DisplayOrigin {
        match self {
            Self::Direct => DisplayOrigin::Direct,
            Self::Remote => DisplayOrigin::Remote,
        }
    }
}

struct NormalizedIncoming<'a> {
    origin: IncomingOrigin,
    remote_id: Option<i64>,
    remote_origin_feed_id: Option<i64>,
    source_guid: Option<&'a str>,
    url: Option<&'a str>,
    url_norms: Vec<String>,
    hosts: HashSet<String>,
    title: String,
    title_norm: String,
    author: Option<&'a str>,
    summary: Option<&'a str>,
    content_html: Option<&'a str>,
    body_text: String,
    image_url: Option<String>,
    image_source: &'a str,
    images: Vec<String>,
    enclosure_url: Option<&'a str>,
    enclosure_url_norm: Option<String>,
    enclosure_mime: Option<&'a str>,
    duration_sec: Option<i64>,
    published_at_ms: i64,
    published_at_source: PublishedAtSource,
    fetched_at_ms: i64,
    read_state: RemoteState,
    starred_state: RemoteState,
}

struct CandidateRow {
    id: i64,
    source_guid: Option<String>,
    remote_id: Option<i64>,
    remote_origin_feed_id: Option<i64>,
    url: Option<String>,
    url_norm: Option<String>,
    title: String,
    title_norm: String,
    author: Option<String>,
    summary: Option<String>,
    image_url: Option<String>,
    image_source: String,
    enclosure_url: Option<String>,
    enclosure_url_norm: Option<String>,
    enclosure_mime: Option<String>,
    duration_sec: Option<i64>,
    published_at_ms: i64,
    published_at_source: String,
    is_read: bool,
    is_starred: bool,
    read_version: i64,
    star_version: i64,
    content_id: Option<i64>,
    rss_content_id: Option<i64>,
    display_origin: String,
    first_source: String,
}

enum LevelDecision {
    Matched(i64, MatchLevel),
    Ambiguous,
    None,
}

pub fn reconcile_direct_entry(
    conn: &Connection,
    feed_id: i64,
    expected_fetch_generation: i64,
    entry: &DirectEntry,
) -> Result<Option<ReconcileOutcome>> {
    with_write_savepoint(conn, "reconcile_direct", || {
        let feed_state: Option<(bool, i64)> = conn
            .query_row(
                "SELECT active,fetch_generation FROM feeds WHERE id=?1",
                [feed_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((active, fetch_generation)) = feed_state else {
            return Ok(None);
        };
        if !active || fetch_generation != expected_fetch_generation {
            return Ok(None);
        }

        let incoming = normalize_direct_entry(entry);
        let outcome = reconcile_in_tx(conn, feed_id, 0, &incoming)?;
        Ok(Some(outcome))
    })
}

pub fn reconcile_remote_entry(
    conn: &Connection,
    feed_id: i64,
    expected_lifecycle_version: i64,
    account_generation: i64,
    entry: &CanonicalRemoteEntry,
) -> Result<Option<ReconcileOutcome>> {
    with_write_savepoint(conn, "reconcile_remote", || {
        let feed_state: Option<(bool, Option<i64>, i64)> = conn
            .query_row(
                "SELECT active,remote_id,lifecycle_version FROM feeds WHERE id=?1",
                [feed_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((active, feed_remote_id, lifecycle_version)) = feed_state else {
            return Ok(None);
        };
        if !active || lifecycle_version != expected_lifecycle_version {
            return Ok(None);
        }
        if entry.origin_feed_id.is_none() || feed_remote_id != entry.origin_feed_id {
            return Err(ContractError::new(
                ErrorCode::Validate,
                "远端条目来源与当前订阅源远端绑定不一致",
            ));
        }

        let incoming = normalize_remote_entry(entry);
        let outcome = reconcile_in_tx(conn, feed_id, account_generation, &incoming)?;
        Ok(Some(outcome))
    })
}

fn clean_guid(guid: Option<&str>) -> Option<&str> {
    guid.map(str::trim)
        .filter(|value| !value.is_empty() && !value.starts_with(SYNTHETIC_GUID_PREFIX))
}

fn extract_host_from_norm_url(norm_url: &str) -> Option<String> {
    url::Url::parse(norm_url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase))
        .filter(|host| !host.is_empty())
}

fn extract_hosts(url_norms: &[String]) -> HashSet<String> {
    url_norms
        .iter()
        .filter_map(|norm| extract_host_from_norm_url(norm))
        .collect()
}

fn prepare_body_and_images<'a>(
    content_html: Option<&'a str>,
    body_text: &str,
    explicit_images: &[String],
    explicit_image_url: Option<&str>,
    base_url: Option<&str>,
) -> (Option<&'a str>, String, Vec<String>, Option<String>) {
    let trimmed_html = content_html.map(str::trim).filter(|html| !html.is_empty());
    let sanitized_html = trimmed_html
        .map(|html| sanitize::sanitize(html, base_url))
        .filter(|html| !html.is_empty());
    let effective_body = if !body_text.trim().is_empty() {
        body_text.trim().to_owned()
    } else if let Some(html) = sanitized_html.as_deref() {
        sanitize::html_to_text(html)
    } else {
        String::new()
    };

    let mut images = Vec::new();
    for image in explicit_images {
        let trimmed = image.trim();
        if !trimmed.is_empty() && !images.iter().any(|existing| existing == trimmed) {
            images.push(trimmed.to_owned());
        }
    }
    if let Some(html) = sanitized_html.as_deref() {
        for image in sanitize::ordered_images(html) {
            if !images.contains(&image) {
                images.push(image);
            }
        }
    }

    let image_url = explicit_image_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| images.first().cloned());

    let effective_html = trimmed_html.filter(|_| sanitized_html.is_some());
    (effective_html, effective_body, images, image_url)
}

fn normalize_direct_entry(entry: &DirectEntry) -> NormalizedIncoming<'_> {
    let url = entry
        .url
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let url_norms = entry.all_url_norms();
    let hosts = extract_hosts(&url_norms);
    let title = entry.title.trim().to_owned();
    let normalized_title = title_norm(&title);
    let (content_html, body_text, images, image_url) = prepare_body_and_images(
        entry.content_html.as_deref(),
        &entry.body_text,
        &entry.images,
        entry.image_url.as_deref(),
        url,
    );
    let enclosure_url = entry
        .enclosure_url
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let enclosure_url_norm = enclosure_url.map(normalize_url);
    let image_source = if entry.image_source == "page" {
        "page"
    } else {
        "rss"
    };

    NormalizedIncoming {
        origin: IncomingOrigin::Direct,
        remote_id: None,
        remote_origin_feed_id: None,
        source_guid: clean_guid(entry.source_guid.as_deref()),
        url,
        url_norms,
        hosts,
        title,
        title_norm: normalized_title,
        author: entry
            .author
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        summary: entry
            .summary
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        content_html,
        body_text,
        image_url,
        image_source,
        images,
        enclosure_url,
        enclosure_url_norm,
        enclosure_mime: entry
            .enclosure_mime
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        duration_sec: entry.duration_sec,
        published_at_ms: entry.published_at_ms,
        published_at_source: entry.published_at_source,
        fetched_at_ms: entry.fetched_at_ms,
        read_state: RemoteState::Missing,
        starred_state: RemoteState::Missing,
    }
}

fn normalize_remote_entry(entry: &CanonicalRemoteEntry) -> NormalizedIncoming<'_> {
    let url = entry
        .url
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let url_norms = entry.all_url_norms();
    let hosts = extract_hosts(&url_norms);
    let title = entry.title.trim().to_owned();
    let normalized_title = title_norm(&title);
    let (content_html, body_text, images, image_url) = prepare_body_and_images(
        entry.content_html.as_deref(),
        &entry.body_text,
        &entry.images,
        entry.image_url.as_deref(),
        url,
    );
    let enclosure_url = entry
        .enclosure_url
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let enclosure_url_norm = enclosure_url.map(normalize_url);

    NormalizedIncoming {
        origin: IncomingOrigin::Remote,
        remote_id: Some(entry.remote_id),
        remote_origin_feed_id: entry.origin_feed_id,
        source_guid: clean_guid(entry.source_guid.as_deref()),
        url,
        url_norms,
        hosts,
        title,
        title_norm: normalized_title,
        author: entry
            .author
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        summary: entry
            .summary
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        content_html,
        body_text,
        image_url,
        image_source: "rss",
        images,
        enclosure_url,
        enclosure_url_norm,
        enclosure_mime: entry
            .enclosure_mime
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
        duration_sec: entry.duration_sec,
        published_at_ms: entry.published_at_ms,
        published_at_source: entry.published_at_source,
        fetched_at_ms: entry.fetched_at_ms,
        read_state: entry.read_state,
        starred_state: entry.starred_state,
    }
}

fn reconcile_in_tx(
    tx: &Connection,
    feed_id: i64,
    account_generation: i64,
    incoming: &NormalizedIncoming<'_>,
) -> Result<ReconcileOutcome> {
    if let Some((article_id, level)) = find_match(tx, feed_id, incoming)? {
        return merge_into_existing(tx, feed_id, article_id, level, account_generation, incoming);
    }
    insert_new_article(tx, feed_id, incoming)
}

fn find_match(
    tx: &Connection,
    feed_id: i64,
    incoming: &NormalizedIncoming<'_>,
) -> Result<Option<(i64, MatchLevel)>> {
    // L1: exact remote_id (Remote only)
    if let Some(remote_id) = incoming.remote_id {
        let existing: Option<(i64, i64)> = tx
            .query_row(
                "SELECT id,feed_id FROM articles WHERE remote_id=?1",
                [remote_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((article_id, existing_feed_id)) = existing {
            if existing_feed_id != feed_id {
                return Err(ContractError::new(
                    ErrorCode::Validate,
                    "远端条目 ID 已绑定至另一订阅源",
                ));
            }
            return Ok(Some((article_id, MatchLevel::L1RemoteId)));
        }
    }

    // L2: source_guid only (articles.source_guid U article_aliases kind='guid')
    match match_l2_guid(tx, feed_id, incoming)? {
        LevelDecision::Matched(id, level) => return Ok(Some((id, level))),
        LevelDecision::Ambiguous => return Ok(None),
        LevelDecision::None => {}
    }

    // L3: url_norm candidates + guards (Remote unbound, dual-GUID reject, 7d/48h window)
    match match_l3_url(tx, feed_id, incoming)? {
        LevelDecision::Matched(id, level) => return Ok(Some((id, level))),
        LevelDecision::Ambiguous => return Ok(None),
        LevelDecision::None => {}
    }

    // L4: title_norm (>=4 Unicode chars) + 48h window + same-host diff-URL guard
    match match_l4_title(tx, feed_id, incoming)? {
        LevelDecision::Matched(id, level) => Ok(Some((id, level))),
        LevelDecision::Ambiguous | LevelDecision::None => Ok(None),
    }
}

fn match_l2_guid(
    tx: &Connection,
    feed_id: i64,
    incoming: &NormalizedIncoming<'_>,
) -> Result<LevelDecision> {
    let Some(guid) = incoming.source_guid else {
        return Ok(LevelDecision::None);
    };
    let mut ids = BTreeSet::new();
    {
        let mut stmt = tx.prepare(
            "SELECT id FROM articles WHERE feed_id=?1 AND source_guid=?2 UNION SELECT article_id FROM article_aliases WHERE feed_id=?1 AND kind='guid' AND value=?2",
        )?;
        let rows = stmt
            .query_map(params![feed_id, guid], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ids.extend(rows);
    }

    let mut eligible = Vec::new();
    for id in ids {
        let Some(row) = load_candidate(tx, id)? else {
            continue;
        };
        if incoming.origin == IncomingOrigin::Remote
            && row.remote_id.is_some()
            && row.remote_id != incoming.remote_id
        {
            continue;
        }
        eligible.push(id);
    }

    Ok(match eligible.len() {
        0 => LevelDecision::None,
        1 => LevelDecision::Matched(eligible[0], MatchLevel::L2SourceGuid),
        _ => LevelDecision::Ambiguous,
    })
}

fn match_l3_url(
    tx: &Connection,
    feed_id: i64,
    incoming: &NormalizedIncoming<'_>,
) -> Result<LevelDecision> {
    if incoming.url_norms.is_empty() {
        return Ok(LevelDecision::None);
    }
    let placeholders = std::iter::repeat("?")
        .take(incoming.url_norms.len())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT id FROM articles WHERE feed_id=? AND url_norm IN ({placeholders}) UNION SELECT article_id FROM article_aliases WHERE feed_id=? AND kind='url_norm' AND value IN ({placeholders})"
    );
    let mut args = Vec::<SqlValue>::with_capacity(2 + incoming.url_norms.len() * 2);
    args.push(feed_id.into());
    for norm in &incoming.url_norms {
        args.push(norm.clone().into());
    }
    args.push(feed_id.into());
    for norm in &incoming.url_norms {
        args.push(norm.clone().into());
    }

    let ids: Vec<i64> = {
        let mut stmt = tx.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args), |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };

    let mut eligible = Vec::new();
    for id in ids {
        let Some(row) = load_candidate(tx, id)? else {
            continue;
        };
        if incoming.origin == IncomingOrigin::Remote && row.remote_id.is_some() {
            continue;
        }
        if has_conflicting_guid(tx, &row, incoming.source_guid)? {
            continue;
        }
        let either_inferred = incoming.published_at_source == PublishedAtSource::InferredFetch
            || row.published_at_source == "inferred_fetch";
        let diff_ms = incoming.published_at_ms.abs_diff(row.published_at_ms);
        if either_inferred {
            if diff_ms > RECONCILE_FALLBACK_TIME_WINDOW_MS
                || incoming.title_norm.is_empty()
                || incoming.title_norm != row.title_norm
            {
                continue;
            }
        } else if diff_ms > RECONCILE_FEED_TIME_WINDOW_MS {
            continue;
        }
        eligible.push(id);
    }

    Ok(match eligible.len() {
        0 => LevelDecision::None,
        1 => LevelDecision::Matched(eligible[0], MatchLevel::L3UrlNorm),
        _ => LevelDecision::Ambiguous,
    })
}

fn match_l4_title(
    tx: &Connection,
    feed_id: i64,
    incoming: &NormalizedIncoming<'_>,
) -> Result<LevelDecision> {
    if incoming.title_norm.chars().count() < RECONCILE_L4_MIN_TITLE_CHARS_COUNT {
        return Ok(LevelDecision::None);
    }
    let window = i64::try_from(RECONCILE_FALLBACK_TIME_WINDOW_MS).unwrap_or(i64::MAX);
    let min_ms = incoming.published_at_ms.saturating_sub(window);
    let max_ms = incoming.published_at_ms.saturating_add(window);
    let ids: Vec<i64> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM articles WHERE feed_id=?1 AND title_norm=?2 AND published_at_ms>=?3 AND published_at_ms<=?4 ORDER BY id",
        )?;
        let rows = stmt
            .query_map(
                params![feed_id, &incoming.title_norm, min_ms, max_ms],
                |row| row.get::<_, i64>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };

    let mut eligible = Vec::new();
    for id in ids {
        let Some(row) = load_candidate(tx, id)? else {
            continue;
        };
        if incoming.origin == IncomingOrigin::Remote && row.remote_id.is_some() {
            continue;
        }
        if has_conflicting_guid(tx, &row, incoming.source_guid)? {
            continue;
        }
        if incoming.published_at_ms.abs_diff(row.published_at_ms)
            > RECONCILE_FALLBACK_TIME_WINDOW_MS
        {
            continue;
        }
        if let (Some(in_enc), Some(row_enc)) = (
            incoming.enclosure_url_norm.as_deref(),
            row.enclosure_url_norm.as_deref(),
        ) {
            if in_enc != row_enc {
                continue;
            }
        }
        if !l4_url_host_guard_passes(tx, &row, &incoming.hosts)? {
            continue;
        }
        eligible.push(id);
    }

    Ok(match eligible.len() {
        0 => LevelDecision::None,
        1 => LevelDecision::Matched(eligible[0], MatchLevel::L4TitleWindow),
        _ => LevelDecision::Ambiguous,
    })
}

fn has_conflicting_guid(
    tx: &Connection,
    row: &CandidateRow,
    incoming_guid: Option<&str>,
) -> Result<bool> {
    let Some(in_guid) = incoming_guid else {
        return Ok(false);
    };
    let mut existing_guids = HashSet::new();
    if let Some(guid) = clean_guid(row.source_guid.as_deref()) {
        existing_guids.insert(guid.to_owned());
    }
    let mut stmt =
        tx.prepare("SELECT value FROM article_aliases WHERE article_id=?1 AND kind='guid'")?;
    let rows = stmt
        .query_map([row.id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for value in rows {
        if let Some(clean) = clean_guid(Some(&value)) {
            existing_guids.insert(clean.to_owned());
        }
    }
    Ok(!existing_guids.is_empty() && !existing_guids.contains(in_guid))
}

fn l4_url_host_guard_passes(
    tx: &Connection,
    row: &CandidateRow,
    incoming_hosts: &HashSet<String>,
) -> Result<bool> {
    if incoming_hosts.is_empty() {
        return Ok(true);
    }
    let mut row_hosts = HashSet::new();
    if let Some(norm) = row.url_norm.as_deref() {
        if let Some(host) = extract_host_from_norm_url(norm) {
            row_hosts.insert(host);
        }
    }
    let mut stmt =
        tx.prepare("SELECT value FROM article_aliases WHERE article_id=?1 AND kind='url_norm'")?;
    let rows = stmt
        .query_map([row.id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for norm in rows {
        if let Some(host) = extract_host_from_norm_url(&norm) {
            row_hosts.insert(host);
        }
    }
    if row_hosts.is_empty() {
        return Ok(true);
    }
    // Same host with different URLs must NOT merge via L4; cross-host shorteners/redirects may.
    Ok(incoming_hosts.is_disjoint(&row_hosts))
}

fn load_candidate(tx: &Connection, article_id: i64) -> Result<Option<CandidateRow>> {
    Ok(tx
        .query_row(
            "SELECT id,source_guid,remote_id,remote_origin_feed_id,url,url_norm,title,title_norm,author,summary,image_url,image_source,enclosure_url,enclosure_url_norm,enclosure_mime,duration_sec,published_at_ms,published_at_source,is_read,is_starred,read_version,star_version,content_id,rss_content_id,display_origin,first_source FROM articles WHERE id=?1",
            [article_id],
            |row| {
                Ok(CandidateRow {
                    id: row.get(0)?,
                    source_guid: row.get(1)?,
                    remote_id: row.get(2)?,
                    remote_origin_feed_id: row.get(3)?,
                    url: row.get(4)?,
                    url_norm: row.get(5)?,
                    title: row.get(6)?,
                    title_norm: row.get(7)?,
                    author: row.get(8)?,
                    summary: row.get(9)?,
                    image_url: row.get(10)?,
                    image_source: row.get(11)?,
                    enclosure_url: row.get(12)?,
                    enclosure_url_norm: row.get(13)?,
                    enclosure_mime: row.get(14)?,
                    duration_sec: row.get(15)?,
                    published_at_ms: row.get(16)?,
                    published_at_source: row.get(17)?,
                    is_read: row.get(18)?,
                    is_starred: row.get(19)?,
                    read_version: row.get(20)?,
                    star_version: row.get(21)?,
                    content_id: row.get(22)?,
                    rss_content_id: row.get(23)?,
                    display_origin: row.get(24)?,
                    first_source: row.get(25)?,
                })
            },
        )
        .optional()?)
}

fn should_replace_cross_origin_content(
    old_text_len: i64,
    old_image_count: i64,
    new_text_len: i64,
    new_image_count: i64,
) -> bool {
    if old_text_len == 0 && new_text_len > 0 {
        return true;
    }
    if old_image_count == 0
        && new_image_count > 0
        && new_text_len.saturating_mul(10) >= old_text_len.saturating_mul(9)
    {
        return true;
    }
    let min_delta = (BODY_HYSTERESIS_MIN_DELTA_CHARS_COUNT as i64)
        .max(old_text_len / (BODY_HYSTERESIS_RATIO_DIVISOR as i64));
    new_text_len >= old_text_len.saturating_add(min_delta)
}

fn content_metrics(tx: &Connection, content_id: Option<i64>) -> Result<(i64, i64)> {
    let Some(cid) = content_id else {
        return Ok((0, 0));
    };
    Ok(tx
        .query_row(
            "SELECT text_len,image_count FROM contents WHERE id=?1",
            [cid],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .unwrap_or((0, 0)))
}

fn has_active_sync_intent(tx: &Connection, article_id: i64, field: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_queue WHERE article_id=?1 AND field=?2 AND status IN('awaiting_binding','pending','retry_wait','failed','expired'))",
        params![article_id, field],
        |row| row.get(0),
    )?)
}

fn has_awaiting_sync_intent(
    tx: &Connection,
    article_id: i64,
    account_generation: i64,
) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_queue WHERE article_id=?1 AND account_generation=?2 AND status='awaiting_binding')",
        params![article_id, account_generation],
        |row| row.get(0),
    )?)
}

fn guid_available_in_feed(tx: &Connection, feed_id: i64, guid: &str) -> Result<bool> {
    let taken: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM articles WHERE feed_id=?1 AND source_guid=?2)",
        params![feed_id, guid],
        |row| row.get(0),
    )?;
    Ok(!taken)
}

fn record_aliases(
    tx: &Connection,
    feed_id: i64,
    article_id: i64,
    existing_url_norm: Option<&str>,
    incoming: &NormalizedIncoming<'_>,
) -> Result<()> {
    let mut pairs: Vec<(i64, i64, String, String)> = Vec::new();
    if let Some(norm) = existing_url_norm.filter(|v| !v.is_empty()) {
        pairs.push((feed_id, article_id, "url_norm".to_owned(), norm.to_owned()));
    }
    for norm in &incoming.url_norms {
        if !norm.is_empty() {
            pairs.push((feed_id, article_id, "url_norm".to_owned(), norm.clone()));
        }
    }
    if let Some(guid) = incoming.source_guid {
        pairs.push((feed_id, article_id, "guid".to_owned(), guid.to_owned()));
    }
    if !pairs.is_empty() {
        aliases::insert_many(tx, &pairs)?;
    }
    Ok(())
}

fn merge_into_existing(
    tx: &Connection,
    feed_id: i64,
    article_id: i64,
    level: MatchLevel,
    account_generation: i64,
    incoming: &NormalizedIncoming<'_>,
) -> Result<ReconcileOutcome> {
    let row = load_candidate(tx, article_id)?
        .ok_or_else(|| ContractError::new(ErrorCode::NotFound, "待合并文章不存在"))?;

    // 1. Record aliases idempotently
    record_aliases(tx, feed_id, article_id, row.url_norm.as_deref(), incoming)?;

    // 2. Identity claim / GUID backfill / remote state application
    let mut promoted_intents = 0usize;
    let mut states_updated = false;
    match incoming.origin {
        IncomingOrigin::Remote => {
            let remote_id = incoming.remote_id.expect("remote entry has remote_id");
            let claiming_local = row.remote_id.is_none();
            let needs_rebind_or_promotion = claiming_local
                || row.remote_origin_feed_id != incoming.remote_origin_feed_id
                || has_awaiting_sync_intent(tx, article_id, account_generation)?;
            if needs_rebind_or_promotion {
                promoted_intents = sync_state::promote_awaiting_to_pending_for_article(
                    tx,
                    article_id,
                    remote_id,
                    account_generation,
                )?;
            }

            if row.source_guid.is_none() {
                if let Some(guid) = incoming.source_guid {
                    if guid_available_in_feed(tx, feed_id, guid)? {
                        tx.execute(
                            "UPDATE articles SET source_guid=?1 WHERE id=?2 AND source_guid IS NULL",
                            params![guid, article_id],
                        )?;
                    }
                }
            }

            if let Some(remote_read) = incoming.read_state.as_bool() {
                let protected = has_active_sync_intent(tx, article_id, "read")?
                    || (claiming_local && row.read_version > 0);
                if !protected && remote_read != row.is_read {
                    tx.execute(
                        "UPDATE articles SET is_read=?1 WHERE id=?2",
                        params![remote_read, article_id],
                    )?;
                    states_updated = true;
                }
            }
            if let Some(remote_starred) = incoming.starred_state.as_bool() {
                let protected = has_active_sync_intent(tx, article_id, "star")?
                    || (claiming_local && row.star_version > 0);
                if !protected && remote_starred != row.is_starred {
                    tx.execute(
                        "UPDATE articles SET is_starred=?1 WHERE id=?2",
                        params![remote_starred, article_id],
                    )?;
                    states_updated = true;
                }
            }
        }
        IncomingOrigin::Direct => {
            if row.source_guid.is_none() {
                if let Some(guid) = incoming.source_guid {
                    if guid_available_in_feed(tx, feed_id, guid)? {
                        tx.execute(
                            "UPDATE articles SET source_guid=?1 WHERE id=?2 AND source_guid IS NULL",
                            params![guid, article_id],
                        )?;
                    }
                }
            }
        }
    }

    // 3. Content selection & hysteresis
    let mut content_replaced = false;
    let mut rss_updated = false;
    let mut media_bumped = false;
    let mut ai_bumped = false;
    let same_origin = row.display_origin == incoming.origin.as_str();
    let metadata_same_origin = same_origin
        || (row.display_origin == "readability" && row.first_source == incoming.origin.as_str());
    let has_incoming_content =
        incoming.content_html.is_some() || !incoming.body_text.trim().is_empty();

    if has_incoming_content {
        let new_text_len =
            i64::try_from(incoming.body_text.trim().chars().count()).unwrap_or(i64::MAX);
        let new_image_count = i64::try_from(incoming.images.len()).unwrap_or(i64::MAX);

        if row.display_origin == "readability" {
            // Readability displayed content is strictly protected; keep rss_content_id tracking
            // the latest RSS revision independently without touching display content or AI epoch.
            let (new_cid, _, _) = contents::store(
                tx,
                &ContentInput {
                    extraction_source: "rss",
                    content_html: incoming.content_html,
                    body_text: &incoming.body_text,
                    images: &incoming.images,
                    fulltext_extracted: false,
                    base_url: incoming.url.or(row.url.as_deref()),
                },
            )?;
            if row.rss_content_id != Some(new_cid) {
                tx.execute(
                    "UPDATE articles SET rss_content_id=?1 WHERE id=?2",
                    params![new_cid, article_id],
                )?;
                rss_updated = true;
            }
        } else {
            let (old_text_len, old_image_count) = content_metrics(tx, row.content_id)?;
            let allow_replace = same_origin
                || should_replace_cross_origin_content(
                    old_text_len,
                    old_image_count,
                    new_text_len,
                    new_image_count,
                );
            if allow_replace {
                let (new_cid, _, _) = contents::store(
                    tx,
                    &ContentInput {
                        extraction_source: "rss",
                        content_html: incoming.content_html,
                        body_text: &incoming.body_text,
                        images: &incoming.images,
                        fulltext_extracted: false,
                        base_url: incoming.url.or(row.url.as_deref()),
                    },
                )?;
                if row.content_id != Some(new_cid) {
                    let (images_json, image_count): (String, i64) = tx.query_row(
                        "SELECT images_json,image_count FROM contents WHERE id=?1",
                        [new_cid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    tx.execute(
                        "UPDATE articles SET content_id=?1,rss_content_id=?1,display_origin=?2,images_json=?3,image_count=?4,media_revision=media_revision+1,ai_epoch=ai_epoch+1 WHERE id=?5",
                        params![
                            new_cid,
                            incoming.origin.as_str(),
                            images_json,
                            image_count,
                            article_id
                        ],
                    )?;
                    content_replaced = true;
                    media_bumped = true;
                    ai_bumped = true;
                } else if row.rss_content_id != Some(new_cid) {
                    tx.execute(
                        "UPDATE articles SET rss_content_id=?1 WHERE id=?2",
                        params![new_cid, article_id],
                    )?;
                }
            }
        }
    }

    // 4. Metadata & media merge (protect 'page' cover, preserve existing enclosure on missing)
    let mut new_image_url = row.image_url.clone();
    let mut new_image_source = row.image_source.clone();
    if let Some(in_image) = incoming.image_url.as_deref() {
        if row.image_source == "page" {
            if incoming.image_source == "page" && row.image_url.as_deref() != Some(in_image) {
                new_image_url = Some(in_image.to_owned());
            }
        } else if incoming.image_source == "page" {
            new_image_url = Some(in_image.to_owned());
            new_image_source = "page".to_owned();
        } else if row.image_url.is_none() || same_origin || content_replaced {
            new_image_url = Some(in_image.to_owned());
        }
    } else if same_origin && content_replaced && row.image_source == "rss" {
        new_image_url = None;
    }

    let mut new_enclosure_url = row.enclosure_url.clone();
    let mut new_enclosure_norm = row.enclosure_url_norm.clone();
    let mut new_enclosure_mime = row.enclosure_mime.clone();
    let mut new_duration_sec = row.duration_sec;
    if let Some(in_enc) = incoming.enclosure_url {
        if row.enclosure_url.is_none() || metadata_same_origin {
            new_enclosure_url = Some(in_enc.to_owned());
            new_enclosure_norm = incoming.enclosure_url_norm.clone();
            if let Some(mime) = incoming.enclosure_mime {
                new_enclosure_mime = Some(mime.to_owned());
            }
        }
    } else if row.enclosure_mime.is_none() {
        if let Some(mime) = incoming.enclosure_mime {
            new_enclosure_mime = Some(mime.to_owned());
        }
    }
    if let Some(duration) = incoming.duration_sec {
        if duration >= 0 && (row.duration_sec.is_none() || metadata_same_origin) {
            new_duration_sec = Some(duration);
        }
    }

    let refresh_url = row.url.is_none()
        || (metadata_same_origin
            && matches!(level, MatchLevel::L1RemoteId | MatchLevel::L2SourceGuid)
            && incoming.url.is_some());
    let new_url = if refresh_url {
        incoming.url.map(str::to_owned)
    } else {
        row.url.clone()
    };
    let new_url_norm = if new_url != row.url || row.url_norm.is_none() {
        new_url.as_deref().map(normalize_url)
    } else {
        row.url_norm.clone()
    };
    let should_upgrade_published = row.published_at_source != "feed"
        && incoming.published_at_source == PublishedAtSource::Feed;
    let (new_published_at_ms, new_published_at_source) = if should_upgrade_published {
        (incoming.published_at_ms, "feed")
    } else {
        (row.published_at_ms, row.published_at_source.as_str())
    };
    let new_author = if row.author.is_none() || (metadata_same_origin && incoming.author.is_some())
    {
        incoming.author.map(str::to_owned).or(row.author.clone())
    } else {
        row.author.clone()
    };
    let incoming_sanitized_summary = incoming
        .summary
        .map(|s| sanitize::sanitize(s, new_url.as_deref()));
    let new_summary = if row.summary.is_none()
        || (metadata_same_origin && incoming_sanitized_summary.is_some())
    {
        incoming_sanitized_summary.or(row.summary.clone())
    } else {
        row.summary.clone()
    };
    let (new_title, new_title_norm) =
        if !incoming.title.is_empty() && (row.title.trim().is_empty() || metadata_same_origin) {
            (incoming.title.clone(), incoming.title_norm.clone())
        } else {
            (row.title.clone(), row.title_norm.clone())
        };

    let media_changed = new_image_url != row.image_url
        || new_image_source != row.image_source
        || new_enclosure_url != row.enclosure_url
        || new_enclosure_mime != row.enclosure_mime
        || new_duration_sec != row.duration_sec;
    let title_changed = new_title != row.title;
    let summary_changed = new_summary != row.summary;
    let meta_changed = media_changed
        || title_changed
        || summary_changed
        || should_upgrade_published
        || new_url != row.url
        || new_url_norm != row.url_norm
        || new_author != row.author;

    if meta_changed {
        let bump_media = i64::from(media_changed && !media_bumped);
        let bump_ai = i64::from(title_changed && !ai_bumped);
        tx.execute(
            "UPDATE articles SET url=?1,url_norm=?2,title=?3,title_norm=?4,author=?5,summary=?6,image_url=?7,image_source=?8,enclosure_url=?9,enclosure_url_norm=?10,enclosure_mime=?11,duration_sec=?12,published_at_ms=?13,published_at_source=?14,media_revision=media_revision+?15,ai_epoch=ai_epoch+?16 WHERE id=?17",
            params![
                new_url,
                new_url_norm,
                new_title,
                new_title_norm,
                new_author,
                new_summary,
                new_image_url,
                new_image_source,
                new_enclosure_url,
                new_enclosure_norm,
                new_enclosure_mime,
                new_duration_sec,
                new_published_at_ms,
                new_published_at_source,
                bump_media,
                bump_ai,
                article_id
            ],
        )?;
        if title_changed {
            tx.execute("DELETE FROM ai_artifacts WHERE article_id=?1", [article_id])?;
            tx.execute("DELETE FROM ai_segments WHERE article_id=?1", [article_id])?;
        }
    }

    Ok(ReconcileOutcome {
        article_id,
        matched_level: level,
        created: false,
        content_replaced,
        metadata_or_rss_updated: meta_changed || rss_updated,
        promoted_intents,
        states_updated,
    })
}

fn insert_new_article(
    tx: &Connection,
    feed_id: i64,
    incoming: &NormalizedIncoming<'_>,
) -> Result<ReconcileOutcome> {
    let has_content = incoming.content_html.is_some() || !incoming.body_text.trim().is_empty();
    let content_id = if has_content {
        let (cid, _, _) = contents::store(
            tx,
            &ContentInput {
                extraction_source: "rss",
                content_html: incoming.content_html,
                body_text: &incoming.body_text,
                images: &incoming.images,
                fulltext_extracted: false,
                base_url: incoming.url,
            },
        )?;
        Some(cid)
    } else {
        None
    };

    let source_guid = match incoming.source_guid {
        Some(guid) if guid_available_in_feed(tx, feed_id, guid)? => Some(guid),
        _ => None,
    };

    let article_id = articles::insert(
        tx,
        &NewArticle {
            feed_id,
            source_guid,
            remote_id: incoming.remote_id,
            remote_origin_feed_id: incoming.remote_origin_feed_id,
            first_source: incoming.origin.as_str(),
            url: incoming.url,
            title: &incoming.title,
            author: incoming.author,
            summary: incoming.summary,
            image_url: incoming.image_url.as_deref(),
            image_source: incoming.image_source,
            enclosure_url: incoming.enclosure_url,
            enclosure_mime: incoming.enclosure_mime,
            duration_sec: incoming.duration_sec,
            published_at_ms: incoming.published_at_ms,
            published_at_source: incoming.published_at_source,
            fetched_at_ms: incoming.fetched_at_ms,
            is_read: incoming.read_state == RemoteState::True,
            is_starred: incoming.starred_state == RemoteState::True,
            content_id,
            rss_content_id: content_id,
            display_origin: incoming.origin.display_origin(),
            images: &incoming.images,
        },
    )?;

    record_aliases(tx, feed_id, article_id, None, incoming)?;

    Ok(ReconcileOutcome {
        article_id,
        matched_level: MatchLevel::Inserted,
        created: true,
        content_replaced: content_id.is_some(),
        metadata_or_rss_updated: false,
        promoted_intents: 0,
        states_updated: false,
    })
}
