//! New-format initialization and read-only compatibility checks.
//! Database format policy follows .agents/decisions.md.

use super::{writer::writer_guard, ContractError, ErrorCode, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

pub const APPLICATION_ID: i64 = 1_179_796_019;
pub const SCHEMA_VERSION: i64 = 1;
pub const DB_FILE_NAME: &str = crate::contract::meta::DB_FILE_NAME_V3;
const SCHEMA: &str = include_str!("schema.sql");

fn unsupported() -> ContractError {
    ContractError::new(
        ErrorCode::UnsupportedDatabase,
        "数据库格式或结构不受支持，原文件已保留",
    )
}

pub fn shape_probe(conn: &Connection) -> Result<()> {
    let integrity: String = conn.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    if integrity != "ok" {
        return Err(unsupported());
    }
    for line in SCHEMA.lines().filter(|line| line.starts_with("CREATE ")) {
        let words: Vec<_> = line.split_whitespace().collect();
        let (kind, name) = match words.as_slice() {
            ["CREATE", "TABLE", name, ..] => ("table", *name),
            ["CREATE", "VIRTUAL", "TABLE", name, ..] => ("table", *name),
            ["CREATE", "INDEX", name, ..] | ["CREATE", "UNIQUE", "INDEX", name, ..] => {
                ("index", *name)
            }
            ["CREATE", "TRIGGER", name, ..] => ("trigger", *name),
            _ => continue,
        };
        let name = name.trim_end_matches('(');
        let present: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type=?1 AND name=?2)",
            [kind, name],
            |row| row.get(0),
        )?;
        if !present {
            return Err(unsupported());
        }
    }
    let expected = Connection::open_in_memory()?;
    {
        let transaction = super::writer::write_transaction(&expected)?;
        transaction.execute_batch(SCHEMA)?;
        transaction.commit()?;
    }
    for table in [
        "folders",
        "feeds",
        "contents",
        "articles",
        "article_aliases",
        "ai_artifacts",
        "ai_segments",
        "sync_queue",
        "subscription_outbox",
        "tombstones",
        "sync_cursors",
        "settings",
    ] {
        let columns = |connection: &Connection| -> rusqlite::Result<Vec<(String, String, bool)>> {
            connection
                .prepare(&format!("PRAGMA table_info({table})"))?
                .query_map([], |row| Ok((row.get(1)?, row.get(2)?, row.get(3)?)))?
                .collect()
        };
        if columns(conn)? != columns(&expected)? {
            return Err(unsupported());
        }
    }
    let definitions = |connection: &Connection| -> rusqlite::Result<Vec<(String, String)>> {
        connection.prepare("SELECT name,sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND name NOT IN ('articles_fts_data','articles_fts_idx','articles_fts_docsize','articles_fts_config') ORDER BY name")?.query_map([], |row| Ok((row.get(0)?,row.get(1)?)))?.collect()
    };
    if definitions(conn)? != definitions(&expected)? {
        return Err(unsupported());
    }
    Ok(())
}

fn configure(conn: &Connection, initialize: bool) -> Result<()> {
    let _writer = writer_guard(conn)?;
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    if initialize {
        let has_objects: bool =
            conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |row| {
                row.get(0)
            })?;
        if has_objects {
            shape_probe(conn)?;
        } else {
            let transaction = super::writer::write_transaction(conn)?;
            transaction.execute_batch(SCHEMA)?;
            transaction.commit()?;
        }
    }
    Ok(())
}

pub fn open(path: &Path) -> Result<Connection> {
    let mut initialize = true;
    if path.exists() {
        let check = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| unsupported())?;
        let application_id: i64 = check
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .map_err(|_| unsupported())?;
        let version: i64 = check
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|_| unsupported())?;
        let has_objects: bool = check
            .query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |row| {
                row.get(0)
            })
            .map_err(|_| unsupported())?;
        initialize = !has_objects && application_id == 0 && version == 0;
        if !initialize
            && (application_id != APPLICATION_ID
                || version != SCHEMA_VERSION
                || shape_probe(&check).is_err())
        {
            return Err(unsupported());
        }
    }
    let conn = Connection::open(path)?;
    configure(&conn, initialize)?;
    Ok(conn)
}

pub fn open_in_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    configure(&conn, true)?;
    Ok(conn)
}
