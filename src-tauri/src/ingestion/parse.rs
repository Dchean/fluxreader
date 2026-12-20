//! feed-rs 解析层：响应字节 → ParsedFeed（feed 元数据 + DirectEntry 条目）。

use crate::contract::PublishedAtSource;
use crate::error::AppResult;
use crate::sync::providers::DirectEntry;
use chrono::Utc;

/// feed-rs 无稳定 id 时（feed-rs 默认会 hash link+title 合成 id，token 化链接
/// 每次抓取都变导致重复入库）的哨兵值。控制字符不可能出现在真实 guid 中。
const NO_STABLE_ID: &str = "\u{1}fluxreader:no-stable-id\u{1}";

/* ============================================================
解析（feed-rs → DirectEntry）
============================================================ */

pub type ParsedArticle = DirectEntry;

/// 单次抓取解析出的 feed 元数据 + 条目
pub struct ParsedFeed {
    pub title: Option<String>,
    pub site_url: Option<String>,
    pub icon: Option<String>,
    pub articles: Vec<ParsedArticle>,
}

impl ParsedFeed {
    pub fn push_article(&mut self, article: DirectEntry) {
        self.articles.push(article);
    }
}

pub fn parse_feed(bytes: &[u8], base_url: &str) -> AppResult<ParsedFeed> {
    let raw = feed_rs::parser::Builder::new()
        .id_generator(|_links, _title, _uri| NO_STABLE_ID.to_string())
        .build()
        .parse(bytes)?;

    let site_url = raw
        .links
        .iter()
        .find(|l| l.rel.as_deref() == Some("alternate"))
        .or_else(|| raw.links.first())
        .map(|l| l.href.clone())
        .or_else(|| Some(base_url.to_string()));

    let base = site_url.as_deref().unwrap_or(base_url);
    let articles = raw.entries.iter().map(|e| map_entry(e, base)).collect();

    Ok(ParsedFeed {
        title: raw.title.map(|t| t.content),
        site_url,
        icon: raw.icon.or(raw.logo).map(|i| i.uri),
        articles,
    })
}

/// 相对链接解析为绝对 URL（Atom 相对 href 会破坏去重键与"打开原文"）
pub(super) fn resolve_url(href: &str, base: &str) -> String {
    match url::Url::parse(href) {
        Ok(_) => href.to_string(),
        Err(_) => url::Url::parse(base)
            .ok()
            .and_then(|b| b.join(href).ok())
            .map(|u| u.to_string())
            .unwrap_or_else(|| href.to_string()),
    }
}

fn map_entry(e: &feed_rs::model::Entry, base: &str) -> ParsedArticle {
    let primary_link = e
        .links
        .iter()
        .find(|l| l.rel.as_deref() == Some("alternate"))
        .or_else(|| e.links.first());
    let url = primary_link.map(|l| resolve_url(&l.href, base));
    let mut alternate_urls = Vec::new();
    for link in &e.links {
        let resolved = resolve_url(&link.href, base);
        if url.as_deref() != Some(resolved.as_str()) && !alternate_urls.contains(&resolved) {
            alternate_urls.push(resolved);
        }
    }

    let title = e
        .title
        .as_ref()
        .map(|t| t.content.trim().to_string())
        .filter(|t| !t.is_empty());

    let title_text = title.unwrap_or_else(|| "(untitled)".into());
    let raw_html = e
        .content
        .as_ref()
        .and_then(|c| c.body.clone())
        .or_else(|| e.summary.as_ref().map(|s| s.content.clone()))
        .unwrap_or_default();

    let content_html = if raw_html.is_empty() {
        None
    } else {
        Some(crate::sanitize::sanitize(&raw_html, Some(base)))
    };
    let body_text = crate::sanitize::html_to_text(&raw_html);
    let images = content_html
        .as_deref()
        .map(crate::sanitize::ordered_images)
        .unwrap_or_default();

    let now = Utc::now();
    let fetched_at_ms = now.timestamp_millis();
    let source_date = e.published.or(e.updated);
    let (published_at_ms, published_at_source) = match source_date {
        Some(d) if d > now + chrono::Duration::hours(24) => {
            (fetched_at_ms, PublishedAtSource::FeedClamped)
        }
        Some(d) => (d.timestamp_millis(), PublishedAtSource::Feed),
        None => (fetched_at_ms, PublishedAtSource::InferredFetch),
    };

    let source_guid = {
        let trimmed = e.id.trim();
        if !trimmed.is_empty() && trimmed != NO_STABLE_ID {
            Some(trimmed.to_string())
        } else {
            None
        }
    };

    let summary = e
        .summary
        .as_ref()
        .map(|s| crate::sanitize::html_to_text(&s.content))
        .filter(|s| !s.is_empty());

    // 图片：媒体缩略图 → 媒体内容 → 正文第一图
    let image_url = e
        .media
        .iter()
        .find_map(|m| {
            m.thumbnails
                .iter()
                .find(|thumbnail| {
                    crate::sanitize::cover_image_candidate(
                        &thumbnail.image.uri,
                        thumbnail.image.width,
                        thumbnail.image.height,
                        "",
                    )
                })
                .map(|t| t.image.uri.clone())
                .or_else(|| {
                    m.content.iter().find_map(|c| {
                        let is_img = c
                            .content_type
                            .as_ref()
                            .map(|t| t.ty().as_str() == "image")
                            .unwrap_or(false);
                        if is_img
                            && c.url.as_ref().is_some_and(|url| {
                                crate::sanitize::cover_image_candidate(
                                    url.as_str(),
                                    c.width,
                                    c.height,
                                    "",
                                )
                            })
                        {
                            c.url.as_ref().map(|u| u.to_string())
                        } else {
                            None
                        }
                    })
                })
        })
        .or_else(|| {
            crate::sanitize::first_image(&raw_html).and_then(|raw| {
                let resolved = url::Url::parse(&raw)
                    .or_else(|_| url::Url::parse(base).and_then(|base| base.join(&raw)))
                    .ok()?;
                matches!(resolved.scheme(), "http" | "https").then(|| resolved.to_string())
            })
        });

    // 播客 enclosure：音频/视频媒体（type 缺失时按扩展名推断）
    let enclosure = e.media.iter().flat_map(|m| m.content.iter()).find_map(|c| {
        let u = c.url.as_ref()?.to_string();
        let declared = c
            .content_type
            .as_ref()
            .map(|t| t.to_string().to_ascii_lowercase());
        let mime = declared.or_else(|| mime_from_url(&u).map(String::from));
        let is_av = mime
            .as_deref()
            .map(|m| m.starts_with("audio") || m.starts_with("video"))
            .unwrap_or(false);
        if is_av {
            Some((u, mime, c.size.map(|s| s as i64)))
        } else {
            None
        }
    });

    // 时长（秒）：itunes:duration / media:content duration。注意 enclosure 的
    // size 是文件字节数，不是时长——播客卡片把它显示成 25:00 就是这个混淆。
    let duration_sec = e
        .media
        .iter()
        .find_map(|m| m.duration)
        .map(|d| d.as_secs().min(i64::MAX as u64) as i64)
        .filter(|d| *d > 0);

    DirectEntry {
        source_guid,
        url,
        alternate_urls,
        title: title_text,
        author: e.authors.first().map(|p| p.name.clone()),
        summary,
        content_html,
        body_text,
        image_url,
        image_source: "rss".into(),
        images,
        enclosure_url: enclosure.as_ref().map(|(u, _, _)| u.clone()),
        enclosure_mime: enclosure.as_ref().and_then(|(_, m, _)| m.clone()),
        duration_sec,
        published_at_ms,
        published_at_source,
        fetched_at_ms,
    }
}

/// 从 URL 扩展名推断媒体 MIME（enclosure 无 type 属性时兜底）
fn mime_from_url(url: &str) -> Option<&'static str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "mp3" => Some("audio/mpeg"),
        "m4a" | "aac" => Some("audio/aac"),
        "ogg" | "oga" | "opus" => Some("audio/ogg"),
        "wav" => Some("audio/wav"),
        "flac" => Some("audio/flac"),
        "mp4" | "m4v" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_selection_rejects_tiny_media_and_decorative_body_before_normal_photo() {
        let xml = r#"<rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/"><channel><title>F</title><link>https://example.com</link><description>F</description><item><guid>x</guid><title>T</title><link>https://example.com/post</link><media:thumbnail url="https://example.com/tiny.jpg" width="1" height="1"/><media:content url="https://example.com/tiny-content.jpg" type="image/jpeg" width="32" height="32"/><description><![CDATA[<img class="author-avatar" src="https://example.com/avatar.jpg" width="120" height="120"><img src="/photo.jpg">]]></description></item></channel></rss>"#;
        let feed = parse_feed(xml.as_bytes(), "https://example.com/feed").unwrap();
        assert_eq!(
            feed.articles[0].image_url.as_deref(),
            Some("https://example.com/photo.jpg")
        );
        let xml = xml.replace("width=\"1\" height=\"1\"", "width=\"640\" height=\"360\"");
        assert_eq!(
            parse_feed(xml.as_bytes(), "https://example.com/feed")
                .unwrap()
                .articles[0]
                .image_url
                .as_deref(),
            Some("https://example.com/tiny.jpg"),
            "正常媒体缩略图仍优先"
        );
    }

    fn feed(items: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
<title>F</title><link>https://feed.example/</link><description>d</description>
{items}
</channel></rss>"#
        )
    }

    #[test]
    fn missing_date_is_inferred_fetch_and_missing_guid_is_none() {
        let xml = feed(r#"<item><title>Same</title><description>same body</description></item>"#);
        let parsed = parse_feed(xml.as_bytes(), "https://feed.example/rss").unwrap();
        assert_eq!(
            parsed.articles[0].published_at_source,
            PublishedAtSource::InferredFetch
        );
        assert_eq!(parsed.articles[0].source_guid, None);
    }

    #[test]
    fn future_date_is_clamped_with_explicit_source_tag() {
        let xml = feed(
            r#"<item>
                 <title>Future</title>
                 <description>future body</description>
                 <pubDate>Wed, 24 Aug 2033 11:00:00 GMT</pubDate>
               </item>"#,
        );
        let parsed = parse_feed(xml.as_bytes(), "https://feed.example/rss").unwrap();
        assert_eq!(
            parsed.articles[0].published_at_source,
            PublishedAtSource::FeedClamped
        );
        assert_eq!(
            parsed.articles[0].published_at_ms,
            parsed.articles[0].fetched_at_ms
        );
        assert_eq!(parsed.articles[0].source_guid, None);
    }

    #[test]
    fn real_guid_is_preserved_and_url_only_item_leaves_source_guid_none() {
        let xml = feed(
            r#"<item>
                 <title>With id</title>
                 <guid isPermaLink="false">real-id</guid>
                 <link>https://e.example/a</link>
               </item>
               <item>
                 <title>URL only</title>
                 <link>https://e.example/a</link>
               </item>"#,
        );
        let parsed = parse_feed(xml.as_bytes(), "https://feed.example/rss").unwrap();
        assert_eq!(parsed.articles[0].source_guid.as_deref(), Some("real-id"));
        assert_eq!(parsed.articles[1].source_guid, None);
        assert_eq!(
            parsed.articles[1].url.as_deref(),
            Some("https://e.example/a")
        );
    }

    #[test]
    fn feed_dates_normalize_timezones_and_atom_updated_fallback_clamps() {
        let parse = |date: &str| {
            let xml = feed(&format!(
                "<item><title>empty</title><link>https://e.example/shared</link>{date}</item>"
            ));
            parse_feed(xml.as_bytes(), "https://feed.example/rss")
                .unwrap()
                .articles
                .remove(0)
        };
        let absent = parse("");
        assert_eq!(absent.published_at_source, PublishedAtSource::InferredFetch);
        let first = parse("<pubDate>Sat, 01 Jan 2000 00:00:00 GMT</pubDate>");
        let same_utc = parse("<pubDate>Sat, 01 Jan 2000 08:00:00 +0800</pubDate>");
        let second = parse("<pubDate>Sun, 02 Jan 2000 00:00:00 GMT</pubDate>");
        assert_eq!(first.published_at_source, PublishedAtSource::Feed);
        assert_eq!(first.published_at_ms, same_utc.published_at_ms);
        assert_ne!(first.published_at_ms, second.published_at_ms);
        assert!(
            first.content_html.as_deref().unwrap_or("").is_empty() && first.body_text.is_empty()
        );

        let atom_xml = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>F</title><id>feed</id><updated>2000-01-01T00:00:00Z</updated><entry><title>empty</title><link href="https://e.example/shared"/><updated>2033-08-24T11:00:00Z</updated></entry></feed>"#;
        let atom = parse_feed(atom_xml.as_bytes(), "https://feed.example/rss")
            .unwrap()
            .articles
            .remove(0);
        assert_eq!(atom.published_at_source, PublishedAtSource::FeedClamped);
    }
}
