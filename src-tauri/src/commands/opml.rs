//! commands 的 opml 领域子模块。

use crate::contract::{ContentLayout, EntityOrigin};
use crate::error::AppResult;
use crate::state::AppState;
use crate::storage::{
    repo::{feeds, folders, outbox, tombstones},
    url_norm::normalize_url,
    writer::write_transaction,
};
use rusqlite::Connection;
use tauri::State;

/* ============================================================
OPML 导入导出
============================================================ */

/// 导入 OPML：按目录建 folder → 插入/复活 feed（已存在活跃 URL 跳过）→ 入订阅 outbox。
#[derive(Debug, serde::Serialize)]
pub struct OpmlImportReport {
    pub imported: usize,
    pub skipped: usize,
}

fn explicit_feed_title<'a>(title: &'a str, feed_url: &str) -> Option<&'a str> {
    let trimmed = title.trim();
    if trimmed.is_empty() || trimmed == feed_url.trim() {
        None
    } else {
        Some(trimmed)
    }
}

#[tauri::command]
pub async fn opml_import(
    state: State<'_, AppState>,
    content: String,
) -> AppResult<OpmlImportReport> {
    let report = crate::state::database_work(state.db.clone(), move |conn| {
        opml_import_for_test(conn, &content)
    })
    .await?;
    crate::sync::notify_subscription_outbox_changed(&state.db).await;
    Ok(report)
}

#[doc(hidden)]
pub fn opml_import_for_test(conn: &Connection, content: &str) -> AppResult<OpmlImportReport> {
    let feeds = crate::opml::parse(content)?;
    import_feeds(conn, &feeds)
}

fn import_feeds(
    conn: &Connection,
    items: &[crate::opml::ImportedFeed],
) -> AppResult<OpmlImportReport> {
    for feed in items {
        crate::opml::validate_feed_url(&feed.feed_url)?;
    }
    let mut report = OpmlImportReport {
        imported: 0,
        skipped: 0,
    };

    let mut folder_ids: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    let tx = write_transaction(conn)?;
    let account = crate::sync::current_account(&tx)?;
    let account_key = account.as_ref().map(|c| c.key.as_str()).unwrap_or("");

    for f in items {
        let url_norm = normalize_url(&f.feed_url);
        let existing = feeds::find_by_url_norm(&tx, &url_norm)?;
        if existing.as_ref().is_some_and(|e| e.active) {
            report.skipped += 1;
            continue;
        }
        let name = f.folder.as_deref().unwrap_or("导入");
        let folder_id = match folder_ids.get(name) {
            Some(id) => *id,
            None => {
                let id = match folders::find_by_name(&tx, name)? {
                    Some(existing) => existing.id,
                    None => folders::create_with_origin(
                        &tx,
                        name,
                        ContentLayout::Article,
                        EntityOrigin::Local,
                        None,
                    )?,
                };
                folder_ids.insert(name.to_string(), id);
                id
            }
        };

        let explicit_title = explicit_feed_title(&f.title, &f.feed_url);
        let display_title = if f.title.trim().is_empty() {
            f.feed_url.as_str()
        } else {
            f.title.trim()
        };

        if let Some(retired) = existing {
            feeds::reactivate_preserving_ai_modes(
                &tx,
                retired.id,
                Some(folder_id),
                display_title,
                explicit_title,
                None,
                None,
                None,
                EntityOrigin::Local,
                account_key,
            )?;
        } else {
            let feed_id = feeds::create(
                &tx,
                feeds::NewFeed {
                    folder_id: Some(folder_id),
                    feed_url: &f.feed_url,
                    site_url: None,
                    title: display_title,
                    favicon_url: None,
                    origin: EntityOrigin::Local,
                },
            )?;
            if let Some(custom) = explicit_title {
                feeds::patch_feed(
                    &tx,
                    feed_id,
                    &feeds::FeedPatch {
                        title_custom: Some(Some(custom)),
                        ..Default::default()
                    },
                )?;
            }
        }

        tombstones::remove(&tx, account_key, "feed", &url_norm)?;
        if let Some(ctx) = &account {
            let folder_label = folders::get(&tx, folder_id)?.map(|folder| folder.name);
            outbox::enqueue_subscribe(
                &tx,
                ctx.generation,
                &ctx.key,
                &f.feed_url,
                explicit_title,
                folder_label.as_deref(),
            )?;
        }
        report.imported += 1;
    }
    tx.commit()?;
    Ok(report)
}

#[tauri::command]
pub async fn opml_export(state: State<'_, AppState>) -> AppResult<String> {
    let rows = crate::state::database_work(state.db.clone(), |conn| {
        Ok(feeds::export_with_folders(conn)?)
    })
    .await?;
    crate::opml::build(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::AiMode;
    use crate::storage::repo::settings;

    fn conn() -> Connection {
        crate::storage::open_in_memory().unwrap()
    }

    fn feed(url: &str, title: &str, folder: Option<&str>) -> crate::opml::ImportedFeed {
        crate::opml::ImportedFeed {
            feed_url: url.into(),
            title: title.into(),
            folder: folder.map(|s| s.into()),
        }
    }

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn parse_mode(raw: &str) -> AiMode {
        match raw {
            "on" => AiMode::On,
            "off" => AiMode::Off,
            _ => AiMode::Inherit,
        }
    }

    #[test]
    fn invalid_url_in_later_outline_rejects_before_any_import_write() {
        let conn = conn();
        let xml = r#"<opml version="2.0"><head/><body><outline text="valid" xmlUrl="https://example.com/rss"/><outline text="bad" xmlUrl="javascript:alert(1)"/></body></opml>"#;
        assert_eq!(
            opml_import_for_test(&conn, xml).unwrap_err().code,
            "validate"
        );
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM feeds"), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM folders"), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM subscription_outbox"), 0);
    }

    #[test]
    fn root_level_feeds_share_one_import_folder() {
        let conn = conn();
        let report = import_feeds(
            &conn,
            &[
                feed("https://a.example/rss", "A", None),
                feed("https://b.example/rss", "B", None),
            ],
        )
        .unwrap();
        assert_eq!(report.imported, 2);
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM folders WHERE name = '导入'"),
            1
        );
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM feeds"), 2);
    }

    #[test]
    fn same_named_folders_are_created_once() {
        let conn = conn();
        let report = import_feeds(
            &conn,
            &[
                feed("https://a.example/rss", "A", Some("技术")),
                feed("https://b.example/rss", "B", Some("技术")),
            ],
        )
        .unwrap();
        assert_eq!(report.imported, 2);
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM folders WHERE name = '技术'"),
            1
        );
    }

    #[test]
    fn import_reuses_existing_folder_preserving_its_settings() {
        let conn = conn();
        let existing = folders::create(&conn, "技术", ContentLayout::Podcast).unwrap();
        folders::set_collapsed(&conn, existing, false).unwrap();

        let report =
            import_feeds(&conn, &[feed("https://a.example/rss", "A", Some("技术"))]).unwrap();
        assert_eq!(report.imported, 1);
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM folders WHERE name = '技术'"),
            1
        );
        let (layout, collapsed): (String, i64) = conn
            .query_row(
                "SELECT layout, collapsed FROM folders WHERE id = ?1",
                [existing],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(layout, "podcast");
        assert_eq!(collapsed, 0);
        let bound: i64 = conn
            .query_row(
                "SELECT folder_id FROM feeds WHERE feed_url = 'https://a.example/rss'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(bound, existing);
    }

    #[test]
    fn second_import_reuses_folder_created_by_first() {
        let conn = conn();
        import_feeds(&conn, &[feed("https://a.example/rss", "A", Some("技术"))]).unwrap();
        import_feeds(&conn, &[feed("https://b.example/rss", "B", Some("技术"))]).unwrap();
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM folders WHERE name = '技术'"),
            1
        );
        assert_eq!(
            count(&conn, "SELECT COUNT(DISTINCT folder_id) FROM feeds"),
            1
        );
    }

    #[test]
    fn duplicate_urls_are_skipped() {
        let conn = conn();
        let report = import_feeds(
            &conn,
            &[
                feed("https://a.example/rss", "A", None),
                feed("https://a.example/rss", "A copy", None),
            ],
        )
        .unwrap();
        assert_eq!(report.imported, 1);
        assert_eq!(report.skipped, 1);
    }

    #[test]
    fn imported_sources_start_with_inherited_ai_modes() {
        let conn = conn();
        let report =
            import_feeds(&conn, &[feed("https://inherit.example/rss", "A", None)]).unwrap();
        assert_eq!(report.imported, 1);
        let modes: (String, String) = conn
            .query_row(
                "SELECT summary_mode, translate_mode FROM feeds WHERE feed_url = 'https://inherit.example/rss'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(modes, ("inherit".into(), "inherit".into()));
    }

    #[test]
    fn reimporting_retained_source_preserves_all_ai_mode_pairs() {
        let mut failures = Vec::new();
        for summary in ["inherit", "on", "off"] {
            for translate in ["inherit", "on", "off"] {
                let conn = conn();
                let folder = folders::create(&conn, "已存分类", ContentLayout::Article).unwrap();
                let id = feeds::create(
                    &conn,
                    feeds::NewFeed {
                        folder_id: Some(folder),
                        feed_url: "https://retained.example/rss",
                        site_url: None,
                        title: "原标题",
                        favicon_url: None,
                        origin: EntityOrigin::Local,
                    },
                )
                .unwrap();
                feeds::set_ai_modes(&conn, id, parse_mode(summary), parse_mode(translate)).unwrap();
                // Insert a starred article so retire_or_delete retains the feed as inactive.
                let now = crate::storage::now_ms();
                conn.execute(
                    "INSERT INTO articles(feed_id,source_guid,title,title_norm,is_starred,published_at_ms,published_at_source,fetched_at_ms,first_seen_at_ms)
                     VALUES(?1,'star-1','S','s',1,?2,'feed',?2,?2)",
                    rusqlite::params![id, now],
                )
                .unwrap();
                feeds::retire_or_delete_feed(&conn, id, "").unwrap();

                let report = import_feeds(
                    &conn,
                    &[feed(
                        "https://retained.example/rss",
                        "导入标题",
                        Some("已存分类"),
                    )],
                )
                .unwrap();
                assert_eq!(report.imported, 1);
                let actual: (String, String, bool) = conn
                    .query_row(
                        "SELECT summary_mode, translate_mode, active FROM feeds WHERE id = ?1",
                        [id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .unwrap();
                let expected = (summary.to_string(), translate.to_string(), true);
                if actual != expected {
                    failures.push(format!("{summary}/{translate}: {actual:?} != {expected:?}"));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "OPML 复活 mode 组合失败: {}",
            failures.join("; ")
        );
    }

    #[test]
    fn reimporting_a_url_clears_its_tombstone() {
        let conn = conn();
        let norm = normalize_url("https://a.example/rss");
        tombstones::put(&conn, "", "feed", &norm, None).unwrap();
        assert!(tombstones::contains(&conn, "", "feed", &norm).unwrap());
        let report = import_feeds(&conn, &[feed("https://a.example/rss", "A", None)]).unwrap();
        assert_eq!(report.imported, 1);
        assert!(!tombstones::contains(&conn, "", "feed", &norm).unwrap());
    }

    #[test]
    fn import_feeds_midway_failure_rolls_back_everything() {
        let conn = conn();
        settings::set(&conn, "greader_endpoint", "https://example.com").unwrap();
        settings::set(&conn, "greader_username", "u").unwrap();
        settings::set(&conn, "greader_password", "pw").unwrap();
        let ctx = crate::sync::current_account(&conn).unwrap().unwrap();
        conn.execute_batch(
            "CREATE TRIGGER test_fail_second_enqueue BEFORE INSERT ON subscription_outbox
             WHEN NEW.feed_url = 'https://boom.example/rss' BEGIN
                 SELECT RAISE(ABORT, 'simulated midway failure');
             END;",
        )
        .unwrap();
        let norm = normalize_url("https://a.example/rss");
        tombstones::put(&conn, &ctx.key, "feed", &norm, None).unwrap();

        let err = import_feeds(
            &conn,
            &[
                feed("https://a.example/rss", "A", None),
                feed("https://boom.example/rss", "B", None),
            ],
        )
        .unwrap_err();
        assert!(err.message.contains("simulated midway failure"));
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM feeds"), 0);
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM folders WHERE name = '导入'"),
            0
        );
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM subscription_outbox"), 0);
        assert!(tombstones::contains(&conn, &ctx.key, "feed", &norm).unwrap());
    }

    #[test]
    fn import_feeds_enqueues_typed_subscribe_not_legacy_add_feed() {
        let conn = conn();
        settings::set(&conn, "greader_endpoint", "https://opml.example").unwrap();
        settings::set(&conn, "greader_username", "u").unwrap();
        settings::set(&conn, "greader_password", "pw").unwrap();
        let ctx = crate::sync::current_account(&conn).unwrap().unwrap();

        let report =
            import_feeds(&conn, &[feed("https://a.example/rss", "A", Some("技术"))]).unwrap();
        assert_eq!(report.imported, 1);
        let items = outbox::pending_all(&conn).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].action, "subscribe");
        assert_eq!(items[0].account_key, ctx.key);
        assert_eq!(items[0].account_generation, ctx.generation);
        assert_eq!(items[0].desired_folder.as_deref(), Some("技术"));
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sync_queue"), 0);
    }

    #[test]
    fn empty_and_url_fallback_import_titles_do_not_become_custom() {
        let conn = conn();
        let empty_url = "https://empty.example/rss";
        let url_title = "https://url-title.example/rss";
        import_feeds(
            &conn,
            &[feed(empty_url, "", None), feed(url_title, url_title, None)],
        )
        .unwrap();

        for url in [empty_url, url_title] {
            let (id, custom): (i64, Option<String>) = conn
                .query_row(
                    "SELECT id, title_custom FROM feeds WHERE feed_url = ?1",
                    [url],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert!(
                custom.as_deref().unwrap_or("").is_empty(),
                "空标题/URL 兜底不得固化为自定义标题: {custom:?}"
            );
            feeds::set_title_and_icon(&conn, id, Some("源站真实标题"), None, None).unwrap();
            let (title, custom): (String, Option<String>) = conn
                .query_row(
                    "SELECT title, title_custom FROM feeds WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(title, "源站真实标题");
            assert!(custom.as_deref().unwrap_or("").is_empty());
        }
    }
}
