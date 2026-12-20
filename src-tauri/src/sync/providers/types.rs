//! Clean protocol-normalized sync types and effective fetch-policy resolution.

use crate::contract::{EntityOrigin, FetchPolicy, PublishedAtSource, SyncMode, SyncProtocol};
use crate::storage::url_norm::normalize_url;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    GReader,
    Fever,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderCapabilities {
    pub supports_subscription_write: bool,
    pub supports_enclosure: bool,
    pub supports_origin_guid: bool,
    pub supports_canonical_links: bool,
}

impl ProviderKind {
    pub const fn as_protocol(self) -> SyncProtocol {
        match self {
            Self::GReader => SyncProtocol::Greader,
            Self::Fever => SyncProtocol::Fever,
        }
    }

    pub const fn capabilities(self) -> ProviderCapabilities {
        match self {
            Self::GReader => ProviderCapabilities {
                supports_subscription_write: true,
                supports_enclosure: true,
                supports_origin_guid: true,
                supports_canonical_links: true,
            },
            Self::Fever => ProviderCapabilities {
                supports_subscription_write: false,
                supports_enclosure: false,
                supports_origin_guid: false,
                supports_canonical_links: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RemoteState {
    #[default]
    Missing,
    False,
    True,
}

impl RemoteState {
    pub const fn from_bool(value: bool) -> Self {
        if value {
            Self::True
        } else {
            Self::False
        }
    }

    pub const fn as_bool(self) -> Option<bool> {
        match self {
            Self::Missing => None,
            Self::False => Some(false),
            Self::True => Some(true),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFolder {
    pub remote_id: Option<i64>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSubscription {
    pub remote_id: i64,
    pub feed_url: String,
    pub site_url: Option<String>,
    pub title: String,
    pub favicon_url: Option<String>,
    pub folder_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalRemoteEntry {
    pub remote_id: i64,
    pub origin_feed_id: Option<i64>,
    pub source_guid: Option<String>,
    pub url: Option<String>,
    pub canonical_urls: Vec<String>,
    pub alternate_urls: Vec<String>,
    pub title: String,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub content_html: Option<String>,
    pub body_text: String,
    pub image_url: Option<String>,
    pub images: Vec<String>,
    pub enclosure_url: Option<String>,
    pub enclosure_mime: Option<String>,
    pub duration_sec: Option<i64>,
    pub published_at_ms: i64,
    pub published_at_source: PublishedAtSource,
    pub fetched_at_ms: i64,
    pub read_state: RemoteState,
    pub starred_state: RemoteState,
}

impl CanonicalRemoteEntry {
    pub fn all_url_norms(&self) -> Vec<String> {
        collect_unique_url_norms(
            self.url
                .iter()
                .map(String::as_str)
                .chain(self.canonical_urls.iter().map(String::as_str))
                .chain(self.alternate_urls.iter().map(String::as_str)),
        )
    }

    pub fn raw_urls(&self) -> Vec<&str> {
        collect_unique_raw_urls(
            self.url
                .iter()
                .map(String::as_str)
                .chain(self.canonical_urls.iter().map(String::as_str))
                .chain(self.alternate_urls.iter().map(String::as_str)),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectEntry {
    pub source_guid: Option<String>,
    pub url: Option<String>,
    pub alternate_urls: Vec<String>,
    pub title: String,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub content_html: Option<String>,
    pub body_text: String,
    pub image_url: Option<String>,
    pub image_source: String,
    pub images: Vec<String>,
    pub enclosure_url: Option<String>,
    pub enclosure_mime: Option<String>,
    pub duration_sec: Option<i64>,
    pub published_at_ms: i64,
    pub published_at_source: PublishedAtSource,
    pub fetched_at_ms: i64,
}

impl DirectEntry {
    pub fn all_url_norms(&self) -> Vec<String> {
        collect_unique_url_norms(
            self.url
                .iter()
                .map(String::as_str)
                .chain(self.alternate_urls.iter().map(String::as_str)),
        )
    }

    pub fn raw_urls(&self) -> Vec<&str> {
        collect_unique_raw_urls(
            self.url
                .iter()
                .map(String::as_str)
                .chain(self.alternate_urls.iter().map(String::as_str)),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveFetchPolicy {
    Direct,
    RemoteOnly,
}

/// Resolves whether a feed should be fetched directly by this client or relies
/// solely on the connected sync server.
///
/// Priority matrix:
/// 1. Disconnected or unbound (`feed_remote_id.is_none()`) => `Direct`
/// 2. Explicit per-feed `Direct` => `Direct`
/// 3. Explicit per-feed `Remote` (with `feed_remote_id.is_some()`) => `RemoteOnly`
/// 4. `Inherit` => `LocalDirect` -> `Direct`, `FollowRemote` -> `RemoteOnly`
pub fn effective_fetch_policy(
    connected: bool,
    global_sync_mode: SyncMode,
    feed_origin: EntityOrigin,
    feed_remote_id: Option<i64>,
    feed_fetch_policy: FetchPolicy,
) -> EffectiveFetchPolicy {
    let _ = feed_origin;
    if !connected || feed_remote_id.is_none() {
        return EffectiveFetchPolicy::Direct;
    }
    match feed_fetch_policy {
        FetchPolicy::Direct => EffectiveFetchPolicy::Direct,
        FetchPolicy::Remote => EffectiveFetchPolicy::RemoteOnly,
        FetchPolicy::Inherit => match global_sync_mode {
            SyncMode::LocalDirect => EffectiveFetchPolicy::Direct,
            SyncMode::FollowRemote => EffectiveFetchPolicy::RemoteOnly,
        },
    }
}

fn collect_unique_url_norms<'a>(urls: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in urls {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = normalize_url(trimmed);
        if !norm.is_empty() && seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    out
}

fn collect_unique_raw_urls<'a>(urls: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in urls {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed) {
            out.push(trimmed);
        }
    }
    out
}
