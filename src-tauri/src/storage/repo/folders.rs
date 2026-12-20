//! Folder deletion is an explicit unsubscribe transaction.
//! Starred content retention follows .agents/decisions.md.

use crate::{
    contract::{AiMode, ContentLayout, EntityOrigin},
    storage::{
        enum_text, now_ms, required_change,
        writer::{with_write_savepoint, writer_guard},
        Result,
    },
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Folder {
    pub id: i64,
    pub name: String,
    pub position: i64,
    pub layout: String,
    pub origin: String,
    pub remote_id: Option<i64>,
    pub summary_mode: String,
    pub translate_mode: String,
    pub collapsed: bool,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: row.get(0)?,
        name: row.get(1)?,
        position: row.get(2)?,
        layout: row.get(3)?,
        origin: row.get(4)?,
        remote_id: row.get(5)?,
        summary_mode: row.get(6)?,
        translate_mode: row.get(7)?,
        collapsed: row.get(8)?,
        created_at_ms: row.get(9)?,
        updated_at_ms: row.get(10)?,
    })
}
const COLUMNS: &str = "id,name,position,layout,origin,remote_id,summary_mode,translate_mode,collapsed,created_at_ms,updated_at_ms";

pub fn list(conn: &Connection) -> Result<Vec<Folder>> {
    Ok(conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM folders ORDER BY position,id"
        ))?
        .query_map([], from_row)?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Folder>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM folders WHERE id=?1"),
            [id],
            from_row,
        )
        .optional()?)
}

pub fn find_by_name(conn: &Connection, name: &str) -> Result<Option<Folder>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM folders WHERE name=?1 ORDER BY id LIMIT 1"),
            [name.trim()],
            from_row,
        )
        .optional()?)
}

pub fn create_with_origin(
    conn: &Connection,
    name: &str,
    layout: ContentLayout,
    origin: EntityOrigin,
    remote_id: Option<i64>,
) -> Result<i64> {
    let _writer = writer_guard(conn)?;
    let now = now_ms();
    conn.execute(
        "INSERT INTO folders(name,layout,origin,remote_id,position,created_at_ms,updated_at_ms) VALUES(?1,?2,?3,?4,(SELECT coalesce(max(position),-1)+1 FROM folders),?5,?5)",
        params![name.trim(), enum_text(layout)?, enum_text(origin)?, remote_id, now],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn ensure_uncategorized(conn: &Connection, origin: EntityOrigin) -> Result<i64> {
    with_write_savepoint(conn, "ensure_uncategorized_folder", || {
        let origin_text = enum_text(origin)?;
        let existing: Option<i64> = conn
            .query_row(
                "SELECT id FROM folders WHERE name='未分类' AND origin=?1 ORDER BY id LIMIT 1",
                [&origin_text],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            return Ok(id);
        }
        create_with_origin(conn, "未分类", ContentLayout::Article, origin, None)
    })
}

pub fn members(conn: &Connection, folder_id: i64) -> Result<Vec<super::feeds::Feed>> {
    super::feeds::list_by_folder(conn, folder_id)
}

pub fn set_ai_modes_partial(
    conn: &Connection,
    id: i64,
    summary: Option<AiMode>,
    translate: Option<AiMode>,
) -> Result<()> {
    let _writer = writer_guard(conn)?;
    let summary_text = summary.map(enum_text).transpose()?;
    let translate_text = translate.map(enum_text).transpose()?;
    required_change(
        conn.execute(
            "UPDATE folders SET summary_mode=coalesce(?1,summary_mode),translate_mode=coalesce(?2,translate_mode),updated_at_ms=?3 WHERE id=?4",
            params![summary_text, translate_text, now_ms(), id],
        )?,
        "分类",
    )
}

pub fn create(conn: &Connection, name: &str, layout: ContentLayout) -> Result<i64> {
    let _writer = writer_guard(conn)?;
    let now = now_ms();
    conn.execute("INSERT INTO folders(name,layout,position,created_at_ms,updated_at_ms) VALUES(?1,?2,(SELECT coalesce(max(position),-1)+1 FROM folders),?3,?3)",params![name.trim(),enum_text(layout)?,now])?;
    Ok(conn.last_insert_rowid())
}

pub fn rename(conn: &Connection, id: i64, name: &str) -> Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(crate::storage::ContractError::new(
            crate::storage::ErrorCode::Validate,
            "分类名称不能为空",
        ));
    }
    let _writer = writer_guard(conn)?;
    let duplicate: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM folders WHERE name=?1 AND id<>?2)",
        params![trimmed, id],
        |r| r.get(0),
    )?;
    if duplicate {
        return Err(crate::storage::ContractError::new(
            crate::storage::ErrorCode::Validate,
            "分类名称已存在",
        ));
    }
    required_change(
        conn.execute(
            "UPDATE folders SET name=?1,updated_at_ms=?2 WHERE id=?3",
            params![trimmed, now_ms(), id],
        )?,
        "分类",
    )
}

pub fn set_layout(conn: &Connection, id: i64, layout: ContentLayout) -> Result<()> {
    let _writer = writer_guard(conn)?;
    required_change(
        conn.execute(
            "UPDATE folders SET layout=?1,updated_at_ms=?2 WHERE id=?3",
            params![enum_text(layout)?, now_ms(), id],
        )?,
        "分类",
    )
}

pub fn set_collapsed(conn: &Connection, id: i64, collapsed: bool) -> Result<()> {
    let _writer = writer_guard(conn)?;
    required_change(
        conn.execute(
            "UPDATE folders SET collapsed=?1,updated_at_ms=?2 WHERE id=?3",
            params![collapsed, now_ms(), id],
        )?,
        "分类",
    )
}

pub fn set_position(conn: &Connection, id: i64, position: i64) -> Result<()> {
    let _writer = writer_guard(conn)?;
    required_change(
        conn.execute(
            "UPDATE folders SET position=?1,updated_at_ms=?2 WHERE id=?3",
            params![position, now_ms(), id],
        )?,
        "分类",
    )
}

pub fn set_ai_modes(conn: &Connection, id: i64, summary: AiMode, translate: AiMode) -> Result<()> {
    let _writer = writer_guard(conn)?;
    required_change(
        conn.execute(
            "UPDATE folders SET summary_mode=?1,translate_mode=?2,updated_at_ms=?3 WHERE id=?4",
            params![enum_text(summary)?, enum_text(translate)?, now_ms(), id],
        )?,
        "分类",
    )
}

pub fn delete_folder(conn: &Connection, id: i64, account_key: &str) -> Result<()> {
    with_write_savepoint(conn, "delete_folder", || {
        let folder = get(conn, id)?.ok_or_else(|| {
            crate::storage::ContractError::new(crate::storage::ErrorCode::NotFound, "分类不存在")
        })?;
        let feed_ids = conn
            .prepare("SELECT id FROM feeds WHERE folder_id=?1 ORDER BY id")?
            .query_map([id], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for feed_id in feed_ids {
            super::feeds::retire_or_delete_feed(conn, feed_id, account_key)?;
        }
        super::tombstones::put(conn, account_key, "folder", &folder.name, folder.remote_id)?;
        conn.execute("DELETE FROM folders WHERE id=?1", [id])?;
        Ok(())
    })
}
