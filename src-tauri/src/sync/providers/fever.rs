//! Fever protocol JSON normalization into `CanonicalRemoteEntry`.

use super::types::{CanonicalRemoteEntry, RemoteState};
use crate::contract::{ContractError, ErrorCode, PublishedAtSource};
use crate::sanitize;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FeverId(i64);

impl FeverId {
    const fn get(self) -> i64 {
        self.0
    }
}

fn parse_decimal_id(raw: &str) -> Result<i64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Fever ID 字符串为空".to_owned());
    }
    if !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "Fever ID 不是纯十进制数字字符串：{raw:?}（禁止按十六进制解释）"
        ));
    }
    trimmed
        .parse::<i64>()
        .map_err(|_| format!("Fever ID 超出 i64 范围：{raw:?}"))
}

impl<'de> Deserialize<'de> for FeverId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct IdVisitor;

        impl<'de> Visitor<'de> for IdVisitor {
            type Value = FeverId;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("非负十进制整数或十进制数字字符串")
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<FeverId, E> {
                if value < 0 {
                    return Err(E::custom(format!("Fever ID 不得为负值：{value}")));
                }
                Ok(FeverId(value))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<FeverId, E> {
                i64::try_from(value)
                    .map(FeverId)
                    .map_err(|_| E::custom(format!("Fever ID 超出 i64 范围：{value}")))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<FeverId, E> {
                parse_decimal_id(value).map(FeverId).map_err(E::custom)
            }
        }

        deserializer.deserialize_any(IdVisitor)
    }
}

#[derive(Debug, Deserialize)]
struct RawFeverEnvelope {
    #[serde(default)]
    auth: i64,
    #[serde(default)]
    items: Option<Vec<RawFeverItem>>,
}

#[derive(Debug, Deserialize)]
struct RawFeverItem {
    id: FeverId,
    #[serde(default)]
    feed_id: Option<FeverId>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    html: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    is_read: Option<i64>,
    #[serde(default)]
    is_saved: Option<i64>,
    #[serde(default)]
    created_on_time: Option<i64>,
}

fn parse_binary_state(field: &str, value: Option<i64>) -> Result<RemoteState, ContractError> {
    match value {
        None => Ok(RemoteState::Missing),
        Some(0) => Ok(RemoteState::False),
        Some(1) => Ok(RemoteState::True),
        Some(other) => Err(ContractError::new(
            ErrorCode::Protocol,
            format!("Fever 条目 {field} 字段值非法：{other}（仅允许 0 或 1）"),
        )),
    }
}

pub fn parse_fever_items_json(
    raw: &str,
    fetched_at_ms: i64,
) -> Result<Vec<CanonicalRemoteEntry>, ContractError> {
    let envelope: RawFeverEnvelope = serde_json::from_str(raw).map_err(|error| {
        ContractError::new(
            ErrorCode::Protocol,
            format!("Fever items JSON 解析失败：{error}"),
        )
    })?;
    if envelope.auth != 1 {
        return Err(ContractError::new(
            ErrorCode::Auth,
            "Fever 认证失败（auth 不等于 1）",
        ));
    }
    let Some(items) = envelope.items else {
        return Err(ContractError::new(
            ErrorCode::Protocol,
            "Fever 响应缺少必需的 items 字段",
        ));
    };

    let mut entries = Vec::with_capacity(items.len());
    for item in items {
        let remote_id = item.id.get();
        let origin_feed_id = item.feed_id.map(FeverId::get).filter(|&id| id > 0);
        let read_state = parse_binary_state("is_read", item.is_read)?;
        let starred_state = parse_binary_state("is_saved", item.is_saved)?;
        let url = item
            .url
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let canonical_urls = url.iter().cloned().collect();
        let content_html = item
            .html
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());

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

        let (published_at_ms, published_at_source) = match item.created_on_time {
            Some(sec) if sec > 0 => (sec.saturating_mul(1000), PublishedAtSource::Feed),
            _ => (fetched_at_ms, PublishedAtSource::InferredFetch),
        };

        entries.push(CanonicalRemoteEntry {
            remote_id,
            origin_feed_id,
            source_guid: None,
            url,
            canonical_urls,
            alternate_urls: Vec::new(),
            title: item.title.unwrap_or_default().trim().to_owned(),
            author: item
                .author
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty()),
            summary: None,
            content_html,
            body_text,
            image_url,
            images,
            enclosure_url: None,
            enclosure_mime: None,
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
