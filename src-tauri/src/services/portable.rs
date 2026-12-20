//! Streaming `.flxb` v5 export and restore for the 2.0 storage format.
//! Credentials and AI artifacts are excluded by .agents/decisions.md.

use crate::{
    connection_suggestion::ConnectionConfig,
    contract::{
        SettingScope, PORTABLE_BLOCK_LIMIT_BYTES, PORTABLE_BLOCK_TARGET_BYTES, PORTABLE_FORMAT_V5,
        PORTABLE_MAGIC_V5, PORTABLE_ROW_LIMIT_COUNT,
    },
    storage::{repo, writer::write_transaction, Result},
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{File, OpenOptions},
    io::{BufReader, BufWriter, Read, Seek, Write},
    path::Path,
};

const DIGEST_LEN: usize = 64;
const BLOCK_ROWS: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    format: u32,
    created_at_ms: i64,
    settings: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    connection: Option<ConnectionSuggestion>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectionSuggestion {
    sync_protocol: String,
    greader_endpoint: String,
    greader_username: String,
}
impl From<ConnectionConfig> for ConnectionSuggestion {
    fn from(value: ConnectionConfig) -> Self {
        Self {
            sync_protocol: value.sync_protocol.unwrap_or_default(),
            greader_endpoint: value.greader_endpoint.unwrap_or_default(),
            greader_username: value.greader_username.unwrap_or_default(),
        }
    }
}
impl ConnectionSuggestion {
    fn into_config(self) -> ConnectionConfig {
        ConnectionConfig {
            sync_protocol: Some(self.sync_protocol),
            greader_endpoint: Some(self.greader_endpoint),
            greader_username: Some(self.greader_username),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Folder {
    id: i64,
    name: String,
    position: i64,
    layout: String,
    origin: String,
    summary_mode: String,
    translate_mode: String,
    collapsed: bool,
    created_at_ms: i64,
    updated_at_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Feed {
    id: i64,
    folder_id: Option<i64>,
    feed_url: String,
    feed_url_norm: String,
    site_url: Option<String>,
    title: String,
    fetched_title: String,
    title_custom: Option<String>,
    favicon_url: Option<String>,
    origin: String,
    active: bool,
    layout: String,
    fetch_policy: String,
    summary_mode: String,
    translate_mode: String,
    last_fetched_at_ms: Option<i64>,
    fail_count: i64,
    next_retry_at_ms: Option<i64>,
    fetch_error: Option<String>,
    created_at_ms: i64,
    updated_at_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    id: i64,
    identity: String,
    extraction_source: String,
    fulltext_extracted: bool,
    content_html: Option<String>,
    body_text: String,
    text_len: i64,
    images_json: String,
    image_count: i64,
    revision: i64,
    created_at_ms: i64,
    updated_at_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Article {
    id: i64,
    feed_id: i64,
    source_guid: Option<String>,
    first_source: String,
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
    first_seen_at_ms: i64,
    fetched_at_ms: i64,
    is_read: bool,
    is_starred: bool,
    read_version: i64,
    star_version: i64,
    content_id: Option<i64>,
    rss_content_id: Option<i64>,
    display_origin: String,
    images_json: String,
    image_count: i64,
    media_revision: i64,
    ai_epoch: i64,
    body_retention_since_ms: Option<i64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Alias {
    feed_id: i64,
    article_id: i64,
    kind: String,
    value: String,
    created_at_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "data",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Record {
    Header(Header),
    Folder(Folder),
    Feed(Feed),
    Content(Content),
    Article(Article),
    Alias(Alias),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortableV3Preview {
    pub digest: String,
    pub format: u32,
    pub created_at_ms: i64,
    pub folders: usize,
    pub sources: usize,
    pub articles: usize,
    pub aliases: usize,
    pub starred: usize,
    pub protected_bodies: usize,
    pub missing_bodies: usize,
    pub replaces_current_library: bool,
    pub disconnects_services: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortableV3Info {
    pub digest: String,
    pub size_bytes: u64,
    pub folders: usize,
    pub sources: usize,
    pub articles: usize,
    pub aliases: usize,
    pub starred: usize,
    pub missing_bodies: usize,
}

fn invalid(message: impl Into<String>) -> crate::storage::ContractError {
    crate::storage::ContractError::new(crate::storage::ErrorCode::PortableFormat, message)
}
fn io(error: std::io::Error) -> crate::storage::ContractError {
    crate::storage::ContractError::new(crate::storage::ErrorCode::PortableFormat, error.to_string())
}

struct Target {
    path: std::path::PathBuf,
    complete: bool,
}
impl Drop for Target {
    fn drop(&mut self) {
        if !self.complete {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}
struct Writer {
    file: BufWriter<File>,
    target: Target,
    digest: Sha256,
    records: Vec<Record>,
    rows: u64,
    size: u64,
    estimate: usize,
}
impl Writer {
    fn new(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(io)?;
        let mut writer = Self {
            file: BufWriter::new(file),
            target: Target {
                path: path.to_owned(),
                complete: false,
            },
            digest: Sha256::new(),
            records: Vec::new(),
            rows: 0,
            size: PORTABLE_MAGIC_V5.len() as u64,
            estimate: 0,
        };
        writer.file.write_all(PORTABLE_MAGIC_V5).map_err(io)?;
        writer.digest.update(PORTABLE_MAGIC_V5);
        Ok(writer)
    }
    fn push(&mut self, record: Record) -> Result<()> {
        self.rows = self
            .rows
            .checked_add(1)
            .filter(|rows| *rows <= PORTABLE_ROW_LIMIT_COUNT)
            .ok_or_else(|| invalid("便携备份记录数量超过上限"))?;
        let bytes = serde_json::to_vec(&record)?;
        if bytes.len() > PORTABLE_BLOCK_LIMIT_BYTES {
            return Err(invalid("便携备份记录超过格式上限"));
        }
        if !self.records.is_empty()
            && self.estimate.saturating_add(bytes.len()) > PORTABLE_BLOCK_TARGET_BYTES
        {
            self.flush()?;
        }
        self.estimate = self.estimate.saturating_add(bytes.len());
        self.records.push(record);
        if self.records.len() >= BLOCK_ROWS {
            self.flush()?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.records.is_empty() {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&self.records)?;
        if bytes.len() > PORTABLE_BLOCK_LIMIT_BYTES {
            return Err(invalid("便携备份块超过格式上限"));
        }
        let length = u32::try_from(bytes.len()).map_err(|_| invalid("便携备份块长度无效"))?;
        let length_bytes = length.to_le_bytes();
        let block_hash = Sha256::digest(&bytes);
        self.file.write_all(&length_bytes).map_err(io)?;
        self.file.write_all(&bytes).map_err(io)?;
        self.file.write_all(&block_hash).map_err(io)?;
        self.digest.update(length_bytes);
        self.digest.update(&bytes);
        self.digest.update(block_hash);
        self.size += 4 + bytes.len() as u64 + 32;
        self.records.clear();
        self.estimate = 0;
        Ok(())
    }
    fn finish(mut self) -> Result<(String, u64)> {
        self.flush()?;
        let digest = format!("{:x}", self.digest.clone().finalize());
        self.file.write_all(&0u32.to_le_bytes()).map_err(io)?;
        self.file.write_all(digest.as_bytes()).map_err(io)?;
        self.file.flush().map_err(io)?;
        self.file.get_ref().sync_all().map_err(io)?;
        self.size += 4 + DIGEST_LEN as u64;
        self.target.complete = true;
        Ok((digest, self.size))
    }
}

fn export_settings(
    conn: &Connection,
) -> Result<(BTreeMap<String, Value>, Option<ConnectionSuggestion>)> {
    let mut portable = BTreeMap::new();
    let defaults = crate::contract::default_settings_json();
    let raw = repo::settings::app_settings(conn)?;
    for descriptor in crate::contract::setting_descriptors() {
        if descriptor.scope == SettingScope::Portable {
            let value = raw
                .get(&descriptor.key)
                .or_else(|| defaults.get(&descriptor.key))
                .cloned()
                .unwrap_or(Value::Null);
            portable.insert(descriptor.key.clone(), value);
        }
    }
    let suggestion = match (
        repo::settings::get(conn, "sync_protocol")?,
        repo::settings::get(conn, "greader_endpoint")?,
        repo::settings::get(conn, "greader_username")?,
    ) {
        (Some(sync_protocol), Some(greader_endpoint), Some(greader_username))
            if !sync_protocol.is_empty()
                && !greader_endpoint.is_empty()
                && !greader_username.is_empty() =>
        {
            crate::sync::sanitize_suggestion_endpoint(&greader_endpoint).map(|clean_endpoint| {
                ConnectionSuggestion {
                    sync_protocol,
                    greader_endpoint: clean_endpoint,
                    greader_username,
                }
            })
        }
        _ => None,
    };
    Ok((portable, suggestion))
}

pub fn export_v3(conn: &Connection, path: &Path) -> Result<PortableV3Info> {
    let snapshot = conn.unchecked_transaction()?;
    let (mut settings, connection) = export_settings(&snapshot)?;
    for (key, value) in &settings {
        crate::contract::validate_setting_v2(key, value)?;
    }
    let mut writer = Writer::new(path)?;
    writer.push(Record::Header(Header {
        format: PORTABLE_FORMAT_V5,
        created_at_ms: chrono::Utc::now().timestamp_millis(),
        settings: std::mem::take(&mut settings),
        connection,
    }))?;
    let mut folder_ids = HashSet::new();
    {
        let mut statement=snapshot.prepare("SELECT id,name,position,layout,'local',summary_mode,translate_mode,collapsed,created_at_ms,updated_at_ms FROM folders ORDER BY position,id")?;
        let rows = statement.query_map([], |row| {
            Ok(Folder {
                id: row.get(0)?,
                name: row.get(1)?,
                position: row.get(2)?,
                layout: row.get(3)?,
                origin: row.get(4)?,
                summary_mode: row.get(5)?,
                translate_mode: row.get(6)?,
                collapsed: row.get(7)?,
                created_at_ms: row.get(8)?,
                updated_at_ms: row.get(9)?,
            })
        })?;
        for row in rows {
            let value = row?;
            folder_ids.insert(value.id);
            writer.push(Record::Folder(value))?;
        }
    }
    let mut feed_ids = HashSet::new();
    let mut feed_count = 0;
    {
        let mut statement=snapshot.prepare("SELECT f.id,f.folder_id,f.feed_url,f.feed_url_norm,f.site_url,f.title,f.fetched_title,f.title_custom,f.favicon_url,'local',f.active,f.layout,CASE WHEN f.fetch_policy='remote' THEN 'inherit' ELSE f.fetch_policy END,f.summary_mode,f.translate_mode,f.last_fetched_at_ms,f.fail_count,f.next_retry_at_ms,f.fetch_error,f.created_at_ms,f.updated_at_ms FROM feeds f WHERE f.active=1 OR EXISTS(SELECT 1 FROM articles a WHERE a.feed_id=f.id AND a.is_starred=1) ORDER BY f.id")?;
        let rows = statement.query_map([], |row| {
            Ok(Feed {
                id: row.get(0)?,
                folder_id: row.get(1)?,
                feed_url: row.get(2)?,
                feed_url_norm: row.get(3)?,
                site_url: row.get(4)?,
                title: row.get(5)?,
                fetched_title: row.get(6)?,
                title_custom: row.get(7)?,
                favicon_url: row.get(8)?,
                origin: row.get(9)?,
                active: row.get(10)?,
                layout: row.get(11)?,
                fetch_policy: row.get(12)?,
                summary_mode: row.get(13)?,
                translate_mode: row.get(14)?,
                last_fetched_at_ms: row.get(15)?,
                fail_count: row.get(16)?,
                next_retry_at_ms: row.get(17)?,
                fetch_error: row.get(18)?,
                created_at_ms: row.get(19)?,
                updated_at_ms: row.get(20)?,
            })
        })?;
        for row in rows {
            let value = row?;
            feed_ids.insert(value.id);
            feed_count += 1;
            writer.push(Record::Feed(value))?;
        }
    }
    let mut content_ids = HashSet::new();
    let mut non_empty_content_ids = HashSet::new();
    {
        let mut statement=snapshot.prepare("SELECT DISTINCT c.id,c.identity,c.extraction_source,c.fulltext_extracted,c.content_html,c.body_text,c.text_len,c.images_json,c.image_count,c.revision,c.created_at_ms,c.updated_at_ms FROM contents c JOIN articles a ON a.content_id=c.id OR a.rss_content_id=c.id JOIN feeds f ON f.id=a.feed_id WHERE f.active=1 OR a.is_starred=1 ORDER BY c.id")?;
        let rows = statement.query_map([], |row| {
            Ok(Content {
                id: row.get(0)?,
                identity: row.get(1)?,
                extraction_source: row.get(2)?,
                fulltext_extracted: row.get(3)?,
                content_html: row.get(4)?,
                body_text: row.get(5)?,
                text_len: row.get(6)?,
                images_json: row.get(7)?,
                image_count: row.get(8)?,
                revision: row.get(9)?,
                created_at_ms: row.get(10)?,
                updated_at_ms: row.get(11)?,
            })
        })?;
        for row in rows {
            let value = row?;
            content_ids.insert(value.id);
            if value.content_html.as_deref().is_some_and(|s| !s.is_empty())
                || !value.body_text.is_empty()
            {
                non_empty_content_ids.insert(value.id);
            }
            writer.push(Record::Content(value))?;
        }
    }
    let mut article_ids = HashSet::new();
    let mut article_count = 0;
    let mut starred_count = 0;
    let mut missing_bodies = 0;
    {
        let mut statement=snapshot.prepare("SELECT a.id,a.feed_id,a.source_guid,a.first_source,a.url,a.url_norm,a.title,a.title_norm,a.author,a.summary,a.image_url,a.image_source,a.enclosure_url,a.enclosure_url_norm,a.enclosure_mime,a.duration_sec,a.published_at_ms,a.published_at_source,a.first_seen_at_ms,a.fetched_at_ms,a.is_read,a.is_starred,a.read_version,a.star_version,a.content_id,a.rss_content_id,a.display_origin,a.images_json,a.image_count,a.media_revision,a.ai_epoch,a.body_retention_since_ms FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE f.active=1 OR a.is_starred=1 ORDER BY a.id")?;
        let rows = statement.query_map([], |row| {
            Ok(Article {
                id: row.get(0)?,
                feed_id: row.get(1)?,
                source_guid: row.get(2)?,
                first_source: row.get(3)?,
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
                first_seen_at_ms: row.get(18)?,
                fetched_at_ms: row.get(19)?,
                is_read: row.get(20)?,
                is_starred: row.get(21)?,
                read_version: row.get(22)?,
                star_version: row.get(23)?,
                content_id: row.get(24)?,
                rss_content_id: row.get(25)?,
                display_origin: row.get(26)?,
                images_json: row.get(27)?,
                image_count: row.get(28)?,
                media_revision: row.get(29)?,
                ai_epoch: row.get(30)?,
                body_retention_since_ms: row.get(31)?,
            })
        })?;
        for row in rows {
            let value = row?;
            article_ids.insert(value.id);
            article_count += 1;
            if value.is_starred {
                starred_count += 1;
            }
            if ![value.content_id, value.rss_content_id]
                .into_iter()
                .flatten()
                .any(|id| non_empty_content_ids.contains(&id))
            {
                missing_bodies += 1;
            }
            writer.push(Record::Article(value))?;
        }
    }
    let mut alias_count = 0;
    {
        let mut statement=snapshot.prepare("SELECT aa.feed_id,aa.article_id,aa.kind,aa.value,aa.created_at_ms FROM article_aliases aa JOIN articles a ON a.id=aa.article_id JOIN feeds f ON f.id=a.feed_id WHERE f.active=1 OR a.is_starred=1 ORDER BY aa.id")?;
        let rows = statement.query_map([], |row| {
            Ok(Alias {
                feed_id: row.get(0)?,
                article_id: row.get(1)?,
                kind: row.get(2)?,
                value: row.get(3)?,
                created_at_ms: row.get(4)?,
            })
        })?;
        for row in rows {
            alias_count += 1;
            writer.push(Record::Alias(row?))?;
        }
    }
    snapshot.commit()?;
    let (digest, size_bytes) = writer.finish()?;
    Ok(PortableV3Info {
        digest,
        size_bytes,
        folders: folder_ids.len(),
        sources: feed_count,
        articles: article_count,
        aliases: alias_count,
        starred: starred_count,
        missing_bodies,
    })
}

fn read_exact(reader: &mut impl Read, bytes: &mut [u8]) -> Result<()> {
    reader.read_exact(bytes).map_err(io)
}
fn visit_file(file: &mut File, mut visit: impl FnMut(&Record) -> Result<()>) -> Result<String> {
    file.rewind().map_err(io)?;
    let mut reader = BufReader::new(file);
    let mut magic = [0u8; 16];
    read_exact(&mut reader, &mut magic)?;
    if &magic != PORTABLE_MAGIC_V5 {
        return Err(invalid("仅接受 .flxb v5 便携备份"));
    }
    let mut digest = Sha256::new();
    digest.update(magic);
    loop {
        let mut len = [0; 4];
        read_exact(&mut reader, &mut len)?;
        let length = u32::from_le_bytes(len) as usize;
        if length == 0 {
            let mut footer = [0; DIGEST_LEN];
            read_exact(&mut reader, &mut footer)?;
            let actual = format!("{:x}", digest.clone().finalize());
            if footer.as_slice() != actual.as_bytes() {
                return Err(invalid("便携备份整包摘要校验失败"));
            }
            let mut trailing = [0];
            if reader.read(&mut trailing).map_err(io)? != 0 {
                return Err(invalid("便携备份结尾存在额外数据"));
            }
            return Ok(actual);
        }
        if length > PORTABLE_BLOCK_LIMIT_BYTES {
            return Err(invalid("便携备份块超过格式上限"));
        }
        let mut bytes = vec![0; length];
        read_exact(&mut reader, &mut bytes)?;
        let mut block_hash = [0; 32];
        read_exact(&mut reader, &mut block_hash)?;
        if Sha256::digest(&bytes).as_slice() != block_hash {
            return Err(invalid("便携备份块摘要校验失败"));
        }
        digest.update(len);
        digest.update(&bytes);
        digest.update(block_hash);
        let records: Vec<Record> =
            serde_json::from_slice(&bytes).map_err(|_| invalid("便携备份记录格式无效"))?;
        if records.is_empty() {
            return Err(invalid("便携备份数据块为空"));
        }
        for record in &records {
            visit(record)?
        }
    }
}

#[derive(Default)]
struct Check {
    header: Option<Header>,
    phase: u8,
    folders: HashSet<i64>,
    feeds: HashSet<i64>,
    contents: HashSet<i64>,
    non_empty_bodies: HashSet<i64>,
    content_identity: HashSet<String>,
    articles: HashMap<i64, i64>,
    aliases: HashSet<(i64, String, String)>,
    alias_rows: HashSet<(i64, i64, String, String)>,
    rows: u64,
    alias_count: usize,
    starred: usize,
    protected_bodies: usize,
    missing_bodies: usize,
}
impl Check {
    fn accept(&mut self, record: &Record) -> Result<()> {
        self.rows = self
            .rows
            .checked_add(1)
            .filter(|count| *count <= PORTABLE_ROW_LIMIT_COUNT)
            .ok_or_else(|| invalid("便携备份记录数量超过上限"))?;
        match record {
            Record::Header(header) => {
                if self.header.is_some()
                    || self.phase != 0
                    || header.format != PORTABLE_FORMAT_V5
                    || header.created_at_ms <= 0
                {
                    return Err(invalid("便携备份头部或版本无效"));
                }
                let required = crate::contract::setting_descriptors()
                    .iter()
                    .filter(|item| item.scope == SettingScope::Portable)
                    .map(|item| item.key.as_str())
                    .collect::<HashSet<_>>();
                if header.settings.len() != required.len()
                    || header
                        .settings
                        .keys()
                        .any(|key| !required.contains(key.as_str()))
                {
                    return Err(invalid("便携设置字段集合不完整"));
                }
                for (key, value) in &header.settings {
                    crate::contract::validate_setting_v2(key, value)
                        .map_err(|_| invalid(format!("便携设置无效：{key}")))?;
                    if crate::contract::setting_descriptors()
                        .iter()
                        .find(|item| item.key == *key)
                        .map_or(true, |item| item.scope != SettingScope::Portable)
                    {
                        return Err(invalid("备份包含非便携设置"));
                    }
                }
                if header.connection.as_ref().is_some_and(|item| {
                    !matches!(item.sync_protocol.as_str(), "greader" | "fever")
                        || item.greader_endpoint.trim().is_empty()
                        || item.greader_username.trim().is_empty()
                        || item.greader_endpoint.len() > 16_384
                        || item.greader_username.len() > 16_384
                        || crate::sync::validate_sync_endpoint_url(&item.greader_endpoint).is_err()
                }) {
                    return Err(invalid("连接建议无效"));
                }
                self.header = Some(header.clone());
                self.phase = 1
            }
            Record::Folder(folder) => {
                if self.header.is_none()
                    || self.phase > 1
                    || folder.id <= 0
                    || folder.name.trim().is_empty()
                    || !valid_layout(&folder.layout, false)
                    || !matches!(folder.origin.as_str(), "local" | "remote")
                    || !valid_mode(&folder.summary_mode)
                    || !valid_mode(&folder.translate_mode)
                    || !self.folders.insert(folder.id)
                {
                    return Err(invalid("分类记录无效或重复"));
                }
                self.phase = 1
            }
            Record::Feed(feed) => {
                if self.header.is_none()
                    || self.phase > 2
                    || feed.id <= 0
                    || feed.feed_url.trim().is_empty()
                    || feed.feed_url_norm != crate::storage::url_norm::normalize_url(&feed.feed_url)
                    || !matches!(feed.origin.as_str(), "local" | "remote")
                    || !valid_layout(&feed.layout, true)
                    || !valid_mode(&feed.summary_mode)
                    || !valid_mode(&feed.translate_mode)
                    || !matches!(feed.fetch_policy.as_str(), "inherit" | "remote" | "direct")
                    || feed.folder_id.is_some_and(|id| !self.folders.contains(&id))
                    || !self.feeds.insert(feed.id)
                {
                    return Err(invalid("订阅源记录无效、重复或引用缺失分类"));
                }
                self.phase = 2
            }
            Record::Content(content) => {
                if self.header.is_none()
                    || self.phase > 3
                    || content.id <= 0
                    || content.text_len < 0
                    || content.text_len != content.body_text.trim().chars().count() as i64
                    || content.revision <= 0
                    || !matches!(content.extraction_source.as_str(), "rss" | "readability")
                    || content.identity
                        != crate::storage::repo::contents::identity(
                            &content.extraction_source,
                            content.content_html.as_deref(),
                            &content.body_text,
                            &content.images_json,
                        )
                    || !self.contents.insert(content.id)
                    || !self.content_identity.insert(content.identity.clone())
                {
                    return Err(invalid("正文记录无效或重复"));
                }
                if let Some(html) = &content.content_html {
                    if crate::sanitize::sanitize(html, None) != *html {
                        return Err(invalid("正文 HTML 安全检查失败"));
                    }
                }
                let _: Vec<String> = serde_json::from_str(&content.images_json)
                    .map_err(|_| invalid("正文图片清单无效"))?;
                if content
                    .content_html
                    .as_deref()
                    .is_some_and(|s| !s.is_empty())
                    || !content.body_text.is_empty()
                {
                    self.non_empty_bodies.insert(content.id);
                }
                self.phase = 3
            }
            Record::Article(article) => {
                if self.header.is_none()
                    || self.phase > 4
                    || article.id <= 0
                    || !self.feeds.contains(&article.feed_id)
                    || article.source_guid.as_deref() == Some("")
                    || article.title_norm
                        != crate::storage::repo::articles::title_norm(&article.title)
                    || article
                        .url
                        .as_deref()
                        .map(crate::storage::url_norm::normalize_url)
                        != article.url_norm
                    || article
                        .enclosure_url
                        .as_deref()
                        .map(crate::storage::url_norm::normalize_url)
                        != article.enclosure_url_norm
                    || article.duration_sec.is_some_and(|value| value < 0)
                    || !valid_enum(article)
                    || [article.content_id, article.rss_content_id]
                        .into_iter()
                        .flatten()
                        .any(|id| !self.contents.contains(&id))
                    || self.articles.insert(article.id, article.feed_id).is_some()
                {
                    return Err(invalid("文章记录无效、重复或引用缺失"));
                }
                let _: Vec<String> = serde_json::from_str(&article.images_json)
                    .map_err(|_| invalid("文章图片清单无效"))?;
                if article.is_starred {
                    self.starred += 1
                }
                if [article.content_id, article.rss_content_id]
                    .into_iter()
                    .flatten()
                    .any(|id| self.non_empty_bodies.contains(&id))
                {
                    self.protected_bodies += 1
                } else {
                    self.missing_bodies += 1
                }
                self.phase = 4
            }
            Record::Alias(alias) => {
                if self.header.is_none()
                    || self.phase > 5
                    || !self.feeds.contains(&alias.feed_id)
                    || self.articles.get(&alias.article_id) != Some(&alias.feed_id)
                    || !matches!(alias.kind.as_str(), "guid" | "url_norm")
                    || alias.value.is_empty()
                {
                    return Err(invalid("文章别名记录无效或引用缺失"));
                }
                if !self.alias_rows.insert((
                    alias.feed_id,
                    alias.article_id,
                    alias.kind.clone(),
                    alias.value.clone(),
                )) {
                    return Err(invalid("文章别名记录重复"));
                }
                if alias.kind == "guid"
                    && !self.aliases.insert((
                        alias.feed_id,
                        alias.kind.clone(),
                        alias.value.clone(),
                    ))
                {
                    return Err(invalid("同源 guid 别名重复"));
                }
                self.alias_count += 1;
                self.phase = 5
            }
        }
        Ok(())
    }
}
fn valid_mode(value: &str) -> bool {
    matches!(value, "inherit" | "on" | "off")
}
fn valid_layout(value: &str, inherit: bool) -> bool {
    matches!(
        value,
        "article" | "social" | "image" | "podcast" | "notification"
    ) || (inherit && value == "inherit")
}
fn valid_enum(article: &Article) -> bool {
    matches!(article.first_source.as_str(), "direct" | "remote")
        && matches!(article.image_source.as_str(), "rss" | "page")
        && matches!(
            article.published_at_source.as_str(),
            "feed" | "feed_clamped" | "inferred_fetch"
        )
        && matches!(
            article.display_origin.as_str(),
            "direct" | "remote" | "readability"
        )
}
fn open_locked(path: &Path) -> Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ = 1: allow concurrent readers while preventing writers from mutating the file mid-restore.
        opts.share_mode(1);
    }
    opts.open(path).map_err(io)
}

fn validate(conn: &mut File) -> Result<PortableV3Preview> {
    let mut check = Check::default();
    let digest = visit_file(conn, |record| check.accept(record))?;
    let header = check.header.ok_or_else(|| invalid("便携备份缺少头部"))?;
    let articles = check.articles.len();
    Ok(PortableV3Preview {
        digest,
        format: PORTABLE_FORMAT_V5,
        created_at_ms: header.created_at_ms,
        folders: check.folders.len(),
        sources: check.feeds.len(),
        articles,
        aliases: check.alias_count,
        starred: check.starred,
        protected_bodies: check.protected_bodies,
        missing_bodies: check.missing_bodies,
        replaces_current_library: true,
        disconnects_services: true,
    })
}
pub fn preview_v3(path: &Path) -> Result<PortableV3Preview> {
    validate(&mut open_locked(path)?)
}

fn insert_record(tx: &rusqlite::Transaction<'_>, record: &Record) -> Result<()> {
    match record {
        Record::Header(_) => {}
        Record::Folder(row) => {
            tx.execute("INSERT INTO folders(id,name,position,layout,origin,summary_mode,translate_mode,collapsed,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",params![row.id,row.name,row.position,row.layout,row.origin,row.summary_mode,row.translate_mode,row.collapsed,row.created_at_ms,row.updated_at_ms])?;
        }
        Record::Feed(row) => {
            let fetch_policy = if row.fetch_policy == "remote" {
                "inherit"
            } else {
                row.fetch_policy.as_str()
            };
            tx.execute("INSERT INTO feeds(id,folder_id,feed_url,feed_url_norm,site_url,title,fetched_title,title_custom,favicon_url,origin,active,layout,fetch_policy,summary_mode,translate_mode,last_fetched_at_ms,fail_count,next_retry_at_ms,fetch_error,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,'local',?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",params![row.id,row.folder_id,row.feed_url,row.feed_url_norm,row.site_url,row.title,row.fetched_title,row.title_custom,row.favicon_url,row.active,row.layout,fetch_policy,row.summary_mode,row.translate_mode,row.last_fetched_at_ms,row.fail_count,row.next_retry_at_ms,row.fetch_error,row.created_at_ms,row.updated_at_ms])?;
        }
        Record::Content(row) => {
            tx.execute("INSERT INTO contents(id,identity,extraction_source,fulltext_extracted,content_html,body_text,text_len,images_json,image_count,revision,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",params![row.id,row.identity,row.extraction_source,row.fulltext_extracted,row.content_html,row.body_text,row.text_len,row.images_json,row.image_count,row.revision,row.created_at_ms,row.updated_at_ms])?;
        }
        Record::Article(row) => {
            let summary = row
                .summary
                .as_deref()
                .map(|value| crate::sanitize::sanitize(value, row.url.as_deref()));
            tx.execute("INSERT INTO articles(id,feed_id,source_guid,first_source,url,url_norm,title,title_norm,author,summary,image_url,image_source,enclosure_url,enclosure_url_norm,enclosure_mime,duration_sec,published_at_ms,published_at_source,first_seen_at_ms,fetched_at_ms,is_read,is_starred,read_version,star_version,content_id,rss_content_id,display_origin,images_json,image_count,media_revision,ai_epoch,body_retention_since_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32)",params![row.id,row.feed_id,row.source_guid,row.first_source,row.url,row.url_norm,row.title,row.title_norm,row.author,summary,row.image_url,row.image_source,row.enclosure_url,row.enclosure_url_norm,row.enclosure_mime,row.duration_sec,row.published_at_ms,row.published_at_source,row.first_seen_at_ms,row.fetched_at_ms,row.is_read,row.is_starred,row.read_version,row.star_version,row.content_id,row.rss_content_id,row.display_origin,row.images_json,row.image_count,row.media_revision,row.ai_epoch,row.body_retention_since_ms])?;
        }
        Record::Alias(row) => {
            tx.execute("INSERT INTO article_aliases(feed_id,article_id,kind,value,created_at_ms) VALUES(?1,?2,?3,?4,?5)",params![row.feed_id,row.article_id,row.kind,row.value,row.created_at_ms])?;
        }
    }
    Ok(())
}

fn clear_library(tx: &rusqlite::Transaction<'_>) -> Result<Value> {
    let raw: Option<String> = tx
        .query_row(
            "SELECT value FROM settings WHERE key='app_settings'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let current = raw
        .map(|value| serde_json::from_str::<Value>(&value))
        .transpose()?
        .unwrap_or_else(|| serde_json::json!({}));
    if current.as_object().is_none() {
        return Err(invalid("本机设置不是 JSON 对象，无法保留设备设置"));
    }
    let mut device = serde_json::Map::new();
    for descriptor in crate::contract::setting_descriptors()
        .iter()
        .filter(|item| item.scope == SettingScope::Device)
    {
        if let Some(value) = current.get(&descriptor.key) {
            crate::contract::validate_setting_v2(&descriptor.key, value)
                .map_err(|_| invalid(format!("本机设备设置无效：{}", descriptor.key)))?;
            device.insert(descriptor.key.clone(), value.clone());
        }
    }
    let serial: Option<String> = tx
        .query_row(
            "SELECT value FROM settings WHERE key='pending_connection_serial'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(serial) = &serial {
        serial
            .parse::<u64>()
            .map_err(|_| invalid("待确认连接建议序号损坏"))?;
    }
    for table in [
        "article_aliases",
        "sync_queue",
        "subscription_outbox",
        "ai_segments",
        "ai_artifacts",
        "articles",
        "contents",
        "feeds",
        "folders",
        "tombstones",
        "sync_cursors",
    ] {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }
    tx.execute("DELETE FROM settings", [])?;
    if let Some(serial) = serial {
        tx.execute("INSERT INTO settings(key,value,updated_at_ms) VALUES('pending_connection_serial',?1,?2)",params![serial,chrono::Utc::now().timestamp_millis()])?;
    }
    Ok(Value::Object(device))
}

pub fn restore_v3(
    conn: &Connection,
    path: &Path,
    expected_digest: &str,
) -> Result<PortableV3Preview> {
    let mut file = open_locked(path)?;
    let preview = validate(&mut file)?;
    if preview.digest != expected_digest {
        return Err(crate::storage::ContractError::new(
            crate::storage::ErrorCode::StalePreview,
            "备份文件已变更，请重新预览",
        ));
    }
    let tx = write_transaction(conn)?;
    let current_sync_generation: Option<String> = tx
        .query_row(
            "SELECT value FROM settings WHERE key='sync_generation'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let current_sync_generation = current_sync_generation
        .as_deref()
        .map(str::parse::<i64>)
        .transpose()
        .map_err(|_| invalid("同步代次记录无效"))?
        .unwrap_or(0);
    if current_sync_generation < 0 {
        return Err(invalid("同步代次不能为负数"));
    }
    let next_sync_generation = current_sync_generation
        .checked_add(1)
        .ok_or_else(|| invalid("同步代次已达上限"))?;
    let current_max_fetch_generation: i64 = tx.query_row(
        "SELECT coalesce(max(fetch_generation),0) FROM feeds",
        [],
        |row| row.get(0),
    )?;
    let next_fetch_generation = current_max_fetch_generation
        .max(0)
        .checked_add(1)
        .ok_or_else(|| invalid("抓取代次已达上限"))?;
    let device_settings = clear_library(&tx)?;
    let mut header = None;
    let restored_digest = visit_file(&mut file, |record| {
        if let Record::Header(value) = record {
            header = Some(value.clone())
        }
        insert_record(&tx, record)
    })?;
    if restored_digest != expected_digest {
        return Err(crate::storage::ContractError::new(
            crate::storage::ErrorCode::StalePreview,
            "备份文件已变更，请重新预览",
        ));
    }
    tx.execute(
        "UPDATE feeds SET fetch_generation=?1",
        [next_fetch_generation],
    )?;
    let header = header.ok_or_else(|| invalid("便携备份缺少头部"))?;
    let mut settings = header.settings;
    settings.extend(
        device_settings
            .as_object()
            .expect("device settings object")
            .clone(),
    );
    tx.execute(
        "INSERT INTO settings(key,value,updated_at_ms) VALUES('app_settings',?1,?2)",
        params![
            Value::Object(settings.into_iter().collect()).to_string(),
            chrono::Utc::now().timestamp_millis()
        ],
    )?;
    tx.execute(
        "INSERT INTO settings(key,value,updated_at_ms) VALUES('sync_generation',?1,?2)",
        params![
            next_sync_generation.to_string(),
            chrono::Utc::now().timestamp_millis()
        ],
    )?;
    if let Some(connection) = header.connection {
        let key = "pending_connection_config";
        let previous = tx
            .query_row(
                "SELECT value FROM settings WHERE key='pending_connection_serial'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let version = previous
            .as_deref()
            .map(str::parse::<u64>)
            .transpose()
            .map_err(|_| invalid("待确认连接建议序号损坏"))?
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| invalid("待确认连接建议序号溢出"))?;
        let suggestion = crate::connection_suggestion::PendingSuggestion {
            version,
            connection: connection.into_config(),
        };
        tx.execute(
            "INSERT INTO settings(key,value,updated_at_ms) VALUES(?1,?2,?3)",
            params![
                key,
                serde_json::to_string(&suggestion)?,
                chrono::Utc::now().timestamp_millis()
            ],
        )?;
        tx.execute("INSERT INTO settings(key,value,updated_at_ms) VALUES('pending_connection_serial',?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at_ms=excluded.updated_at_ms",params![version.to_string(),chrono::Utc::now().timestamp_millis()])?;
    }
    let fk: Option<(String, i64, String, i64)> = tx
        .query_row("PRAGMA foreign_key_check", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .optional()?;
    if fk.is_some() {
        return Err(invalid("恢复后的外键检查失败"));
    }
    tx.commit()?;
    Ok(preview)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableBackupPreview {
    pub digest: String,
    pub format: u32,
    pub created_at: String,
    pub folders: usize,
    pub sources: usize,
    pub articles: usize,
    pub starred: usize,
    pub protected_bodies: usize,
    pub missing_bodies: usize,
    pub replaces_current_library: bool,
    pub disconnects_services: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableBackupInfo {
    pub path: String,
    pub size_bytes: u64,
    pub digest: String,
    pub sources: usize,
    pub articles: usize,
    pub starred: usize,
    pub missing_bodies: usize,
}

impl From<PortableV3Preview> for PortableBackupPreview {
    fn from(p: PortableV3Preview) -> Self {
        Self {
            digest: p.digest,
            format: p.format,
            created_at: crate::commands::ms_to_rfc3339(p.created_at_ms),
            folders: p.folders,
            sources: p.sources,
            articles: p.articles,
            starred: p.starred,
            protected_bodies: p.protected_bodies,
            missing_bodies: p.missing_bodies,
            replaces_current_library: p.replaces_current_library,
            disconnects_services: p.disconnects_services,
        }
    }
}

#[tauri::command]
pub async fn export_portable_backup(
    state: tauri::State<'_, crate::state::AppState>,
    path: String,
) -> crate::error::AppResult<PortableBackupInfo> {
    let operation = state.portable_lock.clone().lock_owned().await;
    let database = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let _operation = operation;
        let info = export_v3(&database.blocking_lock(), Path::new(&path))?;
        Ok(PortableBackupInfo {
            path,
            size_bytes: info.size_bytes,
            digest: info.digest,
            sources: info.sources,
            articles: info.articles,
            starred: info.starred,
            missing_bodies: info.missing_bodies,
        })
    })
    .await
    .map_err(|_| crate::error::AppError::internal("便携备份工作线程未完成"))?
}

#[tauri::command]
pub async fn preview_portable_backup(
    state: tauri::State<'_, crate::state::AppState>,
    path: String,
) -> crate::error::AppResult<PortableBackupPreview> {
    let operation = state.portable_lock.clone().lock_owned().await;
    tokio::task::spawn_blocking(move || {
        let _operation = operation;
        let preview = preview_v3(Path::new(&path))?;
        Ok(PortableBackupPreview::from(preview))
    })
    .await
    .map_err(|_| crate::error::AppError::internal("便携备份预览工作线程未完成"))?
}

#[tauri::command]
pub async fn restore_portable_backup(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::state::AppState>,
    path: String,
    expected_digest: String,
) -> crate::error::AppResult<PortableBackupInfo> {
    use tauri::Emitter;
    let operation = state.portable_lock.clone().lock_owned().await;
    let database = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _operation = operation;
        let conn = database.blocking_lock();
        let file_path = Path::new(&path);
        let preview = restore_v3(&conn, file_path, &expected_digest)?;
        let size_bytes = std::fs::metadata(file_path).map(|m| m.len()).unwrap_or(0);
        let mode = repo::settings::app_settings_str(&conn, "syncMode", "follow_remote")
            .unwrap_or_else(|_| "follow_remote".to_string());
        crate::scheduler::set_tray_refresh_mode(&mode);
        Ok::<_, crate::error::AppError>(PortableBackupInfo {
            path,
            size_bytes,
            digest: preview.digest,
            sources: preview.sources,
            articles: preview.articles,
            starred: preview.starred,
            missing_bodies: preview.missing_bodies,
        })
    })
    .await
    .map_err(|_| crate::error::AppError::internal("便携备份恢复工作线程未完成"))??;
    let _ = app.emit(
        crate::contract::LIBRARY_UPDATED_EVENT,
        crate::contract::LibraryUpdatedPayload::PortableRestore,
    );
    let _ = app.emit(
        crate::contract::RETENTION_HEALTH_EVENT,
        crate::contract::RetentionHealthPayload {
            healthy: true,
            consecutive_failures: 0,
            last_failure: None,
        },
    );
    Ok(result)
}

#[tauri::command]
pub async fn choose_portable_backup_file(
    app: tauri::AppHandle,
    save: bool,
) -> crate::error::AppResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let dialog = app
        .dialog()
        .file()
        .add_filter("FluxReader 便携备份", &["flxb"]);
    if save {
        dialog
            .set_file_name(format!(
                "FluxReader-{}.flxb",
                chrono::Local::now().format("%Y%m%d-%H%M%S")
            ))
            .save_file(move |file| {
                let _ = sender.send(file);
            });
    } else {
        dialog.pick_file(move |file| {
            let _ = sender.send(file);
        });
    }
    receiver
        .await
        .map_err(|_| crate::error::AppError::new("backupDialog", "文件选择器未返回结果"))?
        .map(|file| {
            file.into_path()
                .map(|path| path.to_string_lossy().into_owned())
                .map_err(|_| {
                    crate::error::AppError::new("backupDialog", "请选择此电脑中的普通文件")
                })
        })
        .transpose()
}
