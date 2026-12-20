//! Google Reader protocol JSON normalization into `CanonicalRemoteEntry`.

use super::types::{CanonicalRemoteEntry, RemoteState};
use crate::contract::{ContractError, ErrorCode, PublishedAtSource};
use crate::sanitize;
use serde::Deserialize;

const GREADER_ITEM_TAG_PREFIX: &str = "tag:google.com,2005:reader/item/";
const SYNTHETIC_GUID_PREFIX: &str = "tag:google.com,";
const READ_TAG_SUFFIX: &str = "state/com.google/read";
const STARRED_TAG_SUFFIX: &str = "state/com.google/starred";

#[derive(Debug, Deserialize)]
struct RawItemsResponse {
    items: Option<Vec<RawGReaderItem>>,
}

#[derive(Debug, Deserialize)]
struct RawGReaderItem {
    id: String,
    #[serde(default)]
    categories: Option<Vec<String>>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    published: Option<i64>,
    #[serde(default)]
    updated: Option<i64>,
    #[serde(default)]
    canonical: Option<Vec<RawLink>>,
    #[serde(default)]
    alternate: Option<Vec<RawLink>>,
    #[serde(default, rename = "originId")]
    origin_id: Option<String>,
    #[serde(default)]
    summary: Option<RawContentBlock>,
    #[serde(default)]
    content: Option<RawContentBlock>,
    #[serde(default)]
    origin: Option<RawOrigin>,
    #[serde(default)]
    enclosure: Option<Vec<RawEnclosure>>,
}

#[derive(Debug, Deserialize)]
struct RawLink {
    #[serde(default)]
    href: String,
}

#[derive(Debug, Deserialize)]
struct RawContentBlock {
    #[serde(default)]
    content: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOrigin {
    #[serde(default)]
    stream_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawEnclosure {
    #[serde(default, alias = "href")]
    url: String,
    #[serde(default, rename = "type")]
    mime: Option<String>,
}

pub fn parse_greader_item_id(raw: &str) -> Result<i64, ContractError> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix(GREADER_ITEM_TAG_PREFIX) {
        if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let id = i64::from_str_radix(hex, 16).map_err(|_| {
                ContractError::new(
                    ErrorCode::Protocol,
                    format!("GReader 长格式条目 ID 溢出或无效：{raw:?}"),
                )
            })?;
            if id >= 0 {
                return Ok(id);
            }
        }
        return Err(ContractError::new(
            ErrorCode::Protocol,
            format!("GReader 长格式条目 ID 非法：{raw:?}"),
        ));
    }
    if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return trimmed.parse::<i64>().map_err(|_| {
            ContractError::new(
                ErrorCode::Protocol,
                format!("GReader 十进制条目 ID 溢出：{raw:?}"),
            )
        });
    }
    Err(ContractError::new(
        ErrorCode::Protocol,
        format!("GReader 条目 ID 形态无法识别：{raw:?}"),
    ))
}

fn parse_origin_feed_id(origin: Option<&RawOrigin>) -> Result<Option<i64>, ContractError> {
    let Some(stream_id) = origin
        .and_then(|value| value.stream_id.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let Some(rest) = stream_id.strip_prefix("feed/") else {
        return Ok(None);
    };
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ContractError::new(
            ErrorCode::Protocol,
            format!("GReader origin.streamId 非法：{stream_id:?}"),
        ));
    }
    let id = rest.parse::<i64>().map_err(|_| {
        ContractError::new(
            ErrorCode::Protocol,
            format!("GReader origin.streamId 溢出：{stream_id:?}"),
        )
    })?;
    Ok(Some(id))
}

fn has_state_tag(categories: &[String], expected_path: &str) -> bool {
    categories.iter().any(|category| {
        category
            .strip_prefix("user/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(_, path)| path == expected_path)
    })
}

fn extract_source_guid(origin_id: Option<String>) -> Option<String> {
    origin_id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty() && !value.starts_with(SYNTHETIC_GUID_PREFIX))
}

fn clean_links(links: Vec<RawLink>) -> Vec<String> {
    links
        .into_iter()
        .map(|link| link.href.trim().to_owned())
        .filter(|href| !href.is_empty())
        .collect()
}

pub fn parse_greader_items_json(
    raw: &str,
    fetched_at_ms: i64,
) -> Result<Vec<CanonicalRemoteEntry>, ContractError> {
    let parsed: RawItemsResponse = serde_json::from_str(raw).map_err(|error| {
        ContractError::new(
            ErrorCode::Protocol,
            format!("GReader items JSON 解析失败：{error}"),
        )
    })?;
    let Some(items) = parsed.items else {
        return Err(ContractError::new(
            ErrorCode::Protocol,
            "GReader 响应缺少必需的 items 字段",
        ));
    };

    let mut entries = Vec::with_capacity(items.len());
    for item in items {
        let remote_id = parse_greader_item_id(&item.id)?;
        let origin_feed_id = parse_origin_feed_id(item.origin.as_ref())?;
        let canonical_urls = clean_links(item.canonical.unwrap_or_default());
        let alternate_urls = clean_links(item.alternate.unwrap_or_default());
        let url = canonical_urls
            .first()
            .or_else(|| alternate_urls.first())
            .cloned();
        let source_guid = extract_source_guid(item.origin_id);

        let (read_state, starred_state) = match item.categories.as_deref() {
            None => (RemoteState::Missing, RemoteState::Missing),
            Some(categories) => (
                RemoteState::from_bool(has_state_tag(categories, READ_TAG_SUFFIX)),
                RemoteState::from_bool(has_state_tag(categories, STARRED_TAG_SUFFIX)),
            ),
        };

        let raw_content = item
            .content
            .map(|block| block.content.trim().to_owned())
            .filter(|value| !value.is_empty());
        let raw_summary = item
            .summary
            .map(|block| block.content.trim().to_owned())
            .filter(|value| !value.is_empty());

        let (content_html, summary) = match (raw_content, raw_summary) {
            (Some(content), Some(summary)) => {
                if content.len() >= summary.len() {
                    let distinct_summary = (summary != content).then_some(summary);
                    (Some(content), distinct_summary)
                } else {
                    (Some(summary), Some(content))
                }
            }
            (Some(content), None) => (Some(content), None),
            (None, Some(summary)) => (Some(summary), None),
            (None, None) => (None, None),
        };

        let (body_text, images, image_url) = match content_html.as_deref() {
            Some(html) => {
                let sanitized = sanitize::sanitize(html, url.as_deref());
                let body_text = sanitize::html_to_text(&sanitized);
                let images = sanitize::ordered_images(&sanitized);
                let image_url = images.first().cloned();
                (body_text, images, image_url)
            }
            None => (String::new(), Vec::new(), None),
        };

        let (enclosure_url, enclosure_mime) = item
            .enclosure
            .unwrap_or_default()
            .into_iter()
            .find_map(|enclosure| {
                let trimmed = enclosure.url.trim().to_owned();
                if trimmed.is_empty() {
                    None
                } else {
                    let mime = enclosure
                        .mime
                        .map(|value| value.trim().to_owned())
                        .filter(|value| !value.is_empty());
                    Some((Some(trimmed), mime))
                }
            })
            .unwrap_or((None, None));

        let (published_at_ms, published_at_source) = match (item.published, item.updated) {
            (Some(sec), _) if sec > 0 => (sec.saturating_mul(1000), PublishedAtSource::Feed),
            (_, Some(sec)) if sec > 0 => (sec.saturating_mul(1000), PublishedAtSource::Feed),
            _ => (fetched_at_ms, PublishedAtSource::InferredFetch),
        };

        entries.push(CanonicalRemoteEntry {
            remote_id,
            origin_feed_id,
            source_guid,
            url,
            canonical_urls,
            alternate_urls,
            title: item.title.unwrap_or_default().trim().to_owned(),
            author: item
                .author
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty()),
            summary,
            content_html,
            body_text,
            image_url,
            images,
            enclosure_url,
            enclosure_mime,
            duration_sec: None,
            published_at_ms,
            published_at_source,
            fetched_at_ms,
            read_state,
            starred_state,
        });
    }

    Ok(entries)
}
