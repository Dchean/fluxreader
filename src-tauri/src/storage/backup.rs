//! Database snapshot backups via `VACUUM INTO` -> `.partial` -> `quick_check` + `shape_probe` -> atomic rename.
//! Automatic snapshots keep the latest `BACKUP_RETENTION` (10) per kind; manual backups are never pruned.

use crate::storage::{
    connection::{shape_probe, APPLICATION_ID},
    ContractError, ErrorCode, Result,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const BACKUP_RETENTION: usize = crate::contract::DB_SNAPSHOT_KEEP_COUNT;
pub const STARTUP_BACKUP_WARNING_KEY: &str = "backup_startup_warning";

static BACKUP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub schema_version: i64,
    pub from_version: i64,
    pub to_version: i64,
    pub created_at: String,
    pub kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupKind {
    Migration,
    Mirror,
    Manual,
}

impl BackupKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Migration => "migration",
            Self::Mirror => "mirror",
            Self::Manual => "manual",
        }
    }
}

pub fn database_path(conn: &Connection) -> Result<PathBuf> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT file FROM pragma_database_list WHERE name = 'main'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let path = raw
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ContractError::new(
                ErrorCode::Db,
                "当前数据库没有可备份的磁盘文件（内存库不支持备份）",
            )
        })?;
    Ok(PathBuf::from(path))
}

pub fn backup_dir_for_db(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("backups")
}

pub fn user_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

pub fn create_manual_backup(conn: &Connection) -> Result<BackupInfo> {
    let db_path = database_path(conn)?;
    let version = user_version(conn)?;
    create_backup(conn, &db_path, BackupKind::Manual, version, version, false)
}

pub fn create_mirror_backup(conn: &Connection) -> Result<BackupInfo> {
    let db_path = database_path(conn)?;
    let version = user_version(conn)?;
    create_backup(conn, &db_path, BackupKind::Mirror, version, version, true)
}

#[cfg(test)]
fn create_migration_backup(
    conn: &Connection,
    db_path: &Path,
    from_version: i64,
    to_version: i64,
) -> Result<BackupInfo> {
    create_backup(
        conn,
        db_path,
        BackupKind::Migration,
        from_version,
        to_version,
        true,
    )
}

fn create_backup(
    conn: &Connection,
    db_path: &Path,
    kind: BackupKind,
    from_version: i64,
    to_version: i64,
    prune: bool,
) -> Result<BackupInfo> {
    let backup_dir = backup_dir_for_db(db_path);
    fs::create_dir_all(&backup_dir).map_err(|e| backup_io_error(db_path, e))?;

    let created_at = chrono::Utc::now();
    let stamp = created_at.format("%Y%m%dT%H%M%S%.3fZ");
    let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let file_name = format!(
        "{kind}-v{from_version}-to-v{to_version}-{stamp}-p{pid}-{seq:06}.db",
        kind = kind.as_str(),
        pid = std::process::id(),
    );
    let target = backup_dir.join(&file_name);
    let partial = backup_dir.join(format!(".{file_name}.partial"));
    if target.exists() || partial.exists() {
        return Err(ContractError::new(
            ErrorCode::Db,
            "备份文件名冲突，未覆盖任何既有备份",
        ));
    }

    let partial_text = partial.to_string_lossy().to_string();
    if let Err(e) = conn.execute("VACUUM INTO ?1", params![partial_text]) {
        remove_if_exists(&partial);
        return Err(backup_error(db_path, "创建数据库快照失败", e.to_string()));
    }

    let verified = verify_backup(&partial, from_version).map_err(|e| {
        remove_if_exists(&partial);
        backup_error(db_path, "数据库快照完整性校验失败", e)
    })?;

    if let Err(e) = fs::rename(&partial, &target) {
        remove_if_exists(&partial);
        return Err(backup_io_error(db_path, e));
    }

    let size_bytes = verified.size_bytes;
    if prune && kind != BackupKind::Manual {
        if let Err(e) = prune_backups(&backup_dir, kind, BACKUP_RETENTION, &target) {
            log::warn!(
                "backup: 旧备份清理失败（本次快照已保留）: {}",
                sanitize_log_text(&backup_dir, &e.to_string())
            );
        }
    }

    Ok(BackupInfo {
        path: target.to_string_lossy().to_string(),
        file_name,
        size_bytes,
        schema_version: from_version,
        from_version,
        to_version,
        created_at: created_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        kind: kind.as_str().to_string(),
    })
}

struct VerifiedBackup {
    size_bytes: u64,
}

fn verify_backup(
    path: &Path,
    expected_version: i64,
) -> std::result::Result<VerifiedBackup, String> {
    let check = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("无法打开快照：{e}"))?;
    let quick: String = check
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(|e| format!("quick_check 读取失败：{e}"))?;
    if quick != "ok" {
        return Err(format!("quick_check 未通过：{quick}"));
    }
    let actual: i64 = check
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| format!("user_version 读取失败：{e}"))?;
    if actual != expected_version {
        return Err(format!(
            "快照 schema 版本不匹配（期望 {expected_version}，实际 {actual}）"
        ));
    }
    let app_id: i64 = check
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .map_err(|e| format!("application_id 读取失败：{e}"))?;
    if app_id == APPLICATION_ID {
        shape_probe(&check).map_err(|e| format!("快照缺少当前格式字段：{e}"))?;
    }
    let has_schema: i64 = check
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("schema 读取失败：{e}"))?;
    if has_schema == 0 && expected_version > 0 {
        return Err("快照缺少任何表，拒绝交付空备份".to_string());
    }
    drop(check);
    let size_bytes = fs::metadata(path)
        .map_err(|e| format!("读取快照大小失败：{e}"))?
        .len();
    if size_bytes == 0 {
        return Err("快照文件为空".to_string());
    }
    Ok(VerifiedBackup { size_bytes })
}

struct GeneratedBackupName {
    kind: BackupKind,
    created_at: chrono::NaiveDateTime,
    process_id: u32,
    sequence: u64,
}

fn parse_generated_backup_name(file_name: &str) -> Option<GeneratedBackupName> {
    let (kind, rest) = file_name.strip_suffix(".db")?.split_once("-v")?;
    let kind = match kind {
        "migration" => BackupKind::Migration,
        "mirror" => BackupKind::Mirror,
        _ => return None,
    };
    let (from, rest) = rest.split_once("-to-v")?;
    let (to, rest) = rest.split_once('-')?;
    let from_version = from.parse::<u32>().ok()?;
    let to_version = to.parse::<u32>().ok()?;
    if from_version.to_string() != from
        || to_version.to_string() != to
        || from_version > i32::MAX as u32
        || to_version > i32::MAX as u32
        || (kind == BackupKind::Migration && from_version >= to_version)
        || (kind == BackupKind::Mirror && from_version != to_version)
    {
        return None;
    }

    let (stamp, rest) = rest.split_once("-p")?;
    let created_at = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%dT%H%M%S%.3fZ").ok()?;
    if stamp.len() != 20 || created_at.format("%Y%m%dT%H%M%S%.3fZ").to_string() != stamp {
        return None;
    }
    let (pid, seq) = rest.split_once('-')?;
    let process_id = pid.parse::<u32>().ok()?;
    let sequence = seq.parse::<u64>().ok()?;
    if process_id == 0
        || process_id.to_string() != pid
        || sequence == 0
        || format!("{sequence:06}") != seq
    {
        return None;
    }
    Some(GeneratedBackupName {
        kind,
        created_at,
        process_id,
        sequence,
    })
}

fn prune_backups(
    dir: &Path,
    kind: BackupKind,
    keep: usize,
    protected: &Path,
) -> std::io::Result<usize> {
    if kind == BackupKind::Manual {
        return Ok(0);
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(parsed) = file_name.to_str().and_then(parse_generated_backup_name) else {
            continue;
        };
        if parsed.kind == kind {
            files.push((parsed, entry.path()));
        }
    }
    files.sort_by(|(left, left_path), (right, right_path)| {
        (left.created_at, left.sequence, left.process_id)
            .cmp(&(right.created_at, right.sequence, right.process_id))
            .then_with(|| left_path.file_name().cmp(&right_path.file_name()))
    });
    let remove_count = files.len().saturating_sub(keep);
    let mut removed = 0usize;
    for (_, path) in files
        .iter()
        .filter(|(_, path)| path != protected)
        .take(remove_count)
    {
        if !fs::symlink_metadata(path)?.file_type().is_file() {
            continue;
        }
        match fs::remove_file(path) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(removed)
}

pub fn sanitize_log_text(app_dir: &Path, text: &str) -> String {
    let raw = app_dir.to_string_lossy();
    if raw.is_empty() {
        return text.to_string();
    }
    text.replace(raw.as_ref(), "<app-data>")
}

fn backup_error(db_path: &Path, context: &str, detail: String) -> ContractError {
    let app_dir = db_path.parent().unwrap_or_else(|| Path::new("."));
    ContractError::new(
        ErrorCode::Db,
        format!("{context}：{}", sanitize_log_text(app_dir, &detail)),
    )
}

fn backup_io_error(db_path: &Path, error: std::io::Error) -> ContractError {
    let app_dir = db_path.parent().unwrap_or_else(|| Path::new("."));
    ContractError::new(
        ErrorCode::Db,
        format!(
            "备份目录不可用：{}",
            sanitize_log_text(app_dir, &error.to_string())
        ),
    )
}

fn remove_if_exists(path: &Path) {
    let _ = fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{ContentLayout, DisplayOrigin, EntityOrigin, PublishedAtSource};
    use crate::storage::{open, repo};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_path(base: &str) -> PathBuf {
        let root = std::env::var_os("FLUXREADER_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = root.join(format!(
            "fluxreader_storage_backup_{base}_{}_{nanos}_{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.join("fluxreader-v3.db")
    }

    fn wal_conn(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        conn.execute_batch(
            "CREATE TABLE probe (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO probe (value) VALUES ('before-wal-checkpoint');",
        )
        .unwrap();
        conn
    }

    fn automatic_snapshot_paths(dir: &Path, kind: BackupKind) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| {
                entry.file_type().unwrap().is_file()
                    && entry
                        .file_name()
                        .to_str()
                        .and_then(parse_generated_backup_name)
                        .is_some_and(|parsed| parsed.kind == kind)
            })
            .map(|entry| entry.path())
            .collect()
    }

    #[test]
    fn vacuum_snapshot_includes_uncheckpointed_wal_data() {
        let path = temp_path("wal");
        let conn = wal_conn(&path);
        let wal = PathBuf::from(format!("{}-wal", path.display()));
        assert!(fs::metadata(&wal).unwrap().len() > 0);

        let info = create_manual_backup(&conn).expect("WAL snapshot must succeed");
        assert!(info.size_bytes > 0);
        assert_eq!(info.schema_version, 0);
        let backed = Connection::open(&info.path).unwrap();
        let value: String = backed
            .query_row("SELECT value FROM probe WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(value, "before-wal-checkpoint");
        drop(backed);
        drop(conn);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn automatic_snapshots_keep_latest_n_and_manual_is_never_pruned() {
        let path = temp_path("retention");
        let conn = wal_conn(&path);
        let manual = create_manual_backup(&conn).unwrap();
        for _ in 0..(BACKUP_RETENTION + 2) {
            create_migration_backup(&conn, &path, 0, 1).unwrap();
            create_mirror_backup(&conn).unwrap();
        }
        let dir = backup_dir_for_db(&path);
        for kind in [BackupKind::Migration, BackupKind::Mirror] {
            assert_eq!(automatic_snapshot_paths(&dir, kind).len(), BACKUP_RETENTION);
        }
        assert!(Path::new(&manual.path).exists());
        drop(conn);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn automatic_backup_retention_orders_mixed_schema_versions_chronologically() {
        let path = temp_path("mixed_schema_retention");
        let conn = wal_conn(&path);
        conn.pragma_update(None, "user_version", 9).unwrap();
        let manual = create_manual_backup(&conn).unwrap();
        let mut previous = Vec::new();
        for _ in 0..BACKUP_RETENTION {
            previous.push(create_migration_backup(&conn, &path, 9, 10).unwrap());
        }
        conn.pragma_update(None, "user_version", 10).unwrap();
        let current = create_migration_backup(&conn, &path, 10, 11).unwrap();

        assert!(Path::new(&current.path).is_file());
        assert!(!Path::new(&previous[0].path).exists());
        assert!(previous[1..].iter().all(|i| Path::new(&i.path).is_file()));
        assert!(Path::new(&manual.path).is_file());
        drop(conn);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn automatic_backup_retention_uses_numeric_nonce_with_equal_timestamps() {
        let path = temp_path("nonce_retention");
        let dir = backup_dir_for_db(&path);
        fs::create_dir_all(&dir).unwrap();
        let mut files = Vec::new();
        for offset in 0..(BACKUP_RETENTION + 2) {
            let sequence = 999_999 + offset;
            let (from, to) = if offset % 2 == 0 { (9, 10) } else { (10, 11) };
            let file = dir.join(format!(
                "migration-v{from}-to-v{to}-20261105T100000.000Z-p7-{sequence:06}.db"
            ));
            fs::write(&file, b"synthetic-retention-fixture").unwrap();
            files.push(file);
        }
        let current = files.last().unwrap();
        assert_eq!(
            prune_backups(&dir, BackupKind::Migration, BACKUP_RETENTION, current).unwrap(),
            2
        );
        assert!(files[..2].iter().all(|file| !file.exists()));
        assert!(files[2..].iter().all(|file| file.is_file()));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn automatic_backup_retention_protects_current_target_after_clock_rollback() {
        let path = temp_path("clock_rollback_retention");
        let dir = backup_dir_for_db(&path);
        fs::create_dir_all(&dir).unwrap();
        let current = dir.join("mirror-v34-to-v34-20261104T100000.000Z-p7-000099.db");
        fs::write(&current, b"synthetic-current-fixture").unwrap();
        let mut previous = Vec::new();
        for sequence in 1..=BACKUP_RETENTION {
            let file = dir.join(format!(
                "mirror-v34-to-v34-20261105T100000.000Z-p7-{sequence:06}.db"
            ));
            fs::write(&file, b"synthetic-retention-fixture").unwrap();
            previous.push(file);
        }
        assert_eq!(
            prune_backups(&dir, BackupKind::Mirror, BACKUP_RETENTION, &current).unwrap(),
            1
        );
        assert!(current.is_file());
        assert!(!previous[0].exists());
        assert!(previous[1..].iter().all(|file| file.is_file()));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn automatic_backup_retention_preserves_non_generated_files_and_directories() {
        let path = temp_path("foreign_files_retention");
        let conn = wal_conn(&path);
        let manual = create_manual_backup(&conn).unwrap();
        let dir = backup_dir_for_db(&path);
        let names = [
            "migration-v0-user-archive.db",
            "migration-v0-to-v1-20260230T100000.000Z-p7-000001.db",
            "migration-v0-to-v1-20261105T250000.000Z-p7-000001.db",
            "migration-v0-to-v1-20261105T100000.000-p7-000001.db",
            "migration-v0-to-v1-20261105T100000.000Z-p0-000001.db",
            "migration-v0-to-v1-20261105T100000.000Z-p7-000000.db",
            "migration-v00-to-v1-20261105T100000.000Z-p7-000001.db",
            "migration-v0-to-v1-20261105T100000.000Z-p07-000001.db",
            "migration-v0-to-v1-20261105T100000.000Z-p7-1.db",
            "migration-v2-to-v1-20261105T100000.000Z-p7-000001.db",
            "migration-v0-to-v2147483648-20261105T100000.000Z-p7-000001.db",
            ".migration-v0-to-v1-20261105T100000.000Z-p7-000001.db.partial",
            "migration-v0-to-v1-20261105T100000.000Z-p7-000001.db.partial",
            "migration-v0-to-v1-20261105T100000.000Z-p7-000001.db.other",
        ];
        for name in names {
            fs::write(dir.join(name), b"synthetic-user-file").unwrap();
        }
        let directory = dir.join("migration-v0-to-v1-20000101T000000.000Z-p7-000001.db");
        fs::create_dir(&directory).unwrap();
        let marker = directory.join("keep.txt");
        fs::write(&marker, b"synthetic-user-directory").unwrap();

        for _ in 0..(BACKUP_RETENTION + 2) {
            create_migration_backup(&conn, &path, 0, 1).unwrap();
        }
        for name in names {
            assert_eq!(fs::read(dir.join(name)).unwrap(), b"synthetic-user-file");
        }
        assert_eq!(fs::read(&marker).unwrap(), b"synthetic-user-directory");
        assert!(Path::new(&manual.path).is_file());
        drop(conn);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[cfg(windows)]
    fn create_fixture_reparse_point(target: &std::path::Path, link: &std::path::Path) {
        let status = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .status()
            .expect("run cmd /C mklink /J for the reparse-point fixture");
        assert!(status.success(), "fixture junction failed: {status}");
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn automatic_backup_retention_preserves_symlinks() {
        let path = temp_path("symlink_retention");
        let conn = wal_conn(&path);
        let dir = backup_dir_for_db(&path);
        fs::create_dir_all(&dir).unwrap();
        let user_dir = path.parent().unwrap().join("user-archive");
        fs::create_dir_all(&user_dir).unwrap();
        let user_file = user_dir.join("payload.db");
        fs::write(&user_file, b"synthetic-user-archive").unwrap();
        let symlink = dir.join("migration-v0-to-v1-20000101T000000.000Z-p7-000001.db");
        #[cfg(windows)]
        create_fixture_reparse_point(&user_dir, &symlink);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&user_dir, &symlink).unwrap();

        for _ in 0..(BACKUP_RETENTION + 2) {
            create_migration_backup(&conn, &path, 0, 1).unwrap();
        }
        assert!(fs::symlink_metadata(&symlink)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read(&user_file).unwrap(), b"synthetic-user-archive");
        drop(conn);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn manual_backup_stays_consistent_while_another_connection_writes() {
        let path = temp_path("concurrent");
        let backup_conn = wal_conn(&path);
        backup_conn
            .execute(
                "WITH RECURSIVE seq(n) AS (
                     SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 2000
                 )
                 INSERT INTO probe (value) SELECT printf('seed-%04d-', n) || zeroblob(1024) FROM seq",
                [],
            )
            .unwrap();
        let writer = Connection::open(&path).unwrap();
        writer.pragma_update(None, "busy_timeout", 5000).unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let writer_thread = std::thread::spawn(move || {
            for i in 0..600 {
                writer
                    .execute(
                        "INSERT INTO probe (value) VALUES (printf('write-%04d-', ?1) || zeroblob(1024))",
                        params![i],
                    )
                    .unwrap();
                if i == 50 {
                    started_tx.send(()).unwrap();
                }
            }
        });
        started_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("concurrent writer started");

        let info = create_manual_backup(&backup_conn).expect("backup under concurrent writes");
        writer_thread.join().unwrap();
        let final_count: i64 = backup_conn
            .query_row("SELECT COUNT(*) FROM probe", [], |r| r.get(0))
            .unwrap();
        let snap = Connection::open(&info.path).unwrap();
        let snapshot_count: i64 = snap
            .query_row("SELECT COUNT(*) FROM probe", [], |r| r.get(0))
            .unwrap();
        assert!((2001..=final_count).contains(&snapshot_count));
        drop(snap);
        drop(backup_conn);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn sanitize_log_text_removes_user_profile_prefix() {
        let app_dir = Path::new(r"C:\Users\alice\AppData\Roaming\com.fluxreader.app");
        let text = r"failed: C:\Users\alice\AppData\Roaming\com.fluxreader.app\backups\x.db";
        let safe = sanitize_log_text(app_dir, text);
        assert!(!safe.contains("alice"));
        assert!(safe.contains("<app-data>"));
    }

    #[test]
    fn manual_current_backup_can_be_opened_with_saved_body_and_archived_source() {
        let path = temp_path("v3_archived");
        let conn = open(&path).unwrap();
        let folder = repo::folders::create(&conn, "Reading", ContentLayout::Article).unwrap();
        let feed = repo::feeds::create(
            &conn,
            repo::feeds::NewFeed {
                folder_id: Some(folder),
                feed_url: "https://example.test/archive.xml",
                site_url: None,
                title: "Archived Source",
                favicon_url: None,
                origin: EntityOrigin::Local,
            },
        )
        .unwrap();
        let (cid, _, _) = repo::contents::store(
            &conn,
            &repo::contents::ContentInput {
                extraction_source: "rss",
                content_html: Some("<p>Saved body</p>"),
                body_text: "Saved body",
                images: &[],
                fulltext_extracted: false,
                base_url: Some("https://example.test/post-1"),
            },
        )
        .unwrap();
        let art = repo::articles::insert(
            &conn,
            &repo::articles::NewArticle {
                feed_id: feed,
                source_guid: Some("g-saved"),
                remote_id: None,
                remote_origin_feed_id: None,
                first_source: "direct",
                url: Some("https://example.test/post-1"),
                title: "Saved Favorite",
                author: None,
                summary: None,
                image_url: None,
                image_source: "rss",
                enclosure_url: None,
                enclosure_mime: None,
                duration_sec: None,
                published_at_ms: 1_700_000_000_000,
                published_at_source: PublishedAtSource::Feed,
                fetched_at_ms: 1_700_000_000_000,
                is_read: false,
                is_starred: true,
                content_id: Some(cid),
                rss_content_id: Some(cid),
                display_origin: DisplayOrigin::Direct,
                images: &[],
            },
        )
        .unwrap();
        repo::feeds::retire_or_delete_feed(&conn, feed, "acc-1").unwrap();

        let info = create_manual_backup(&conn).expect("v3 manual backup must verify shape_probe");
        let reopened = open(Path::new(&info.path)).expect("snapshot opens via v3 storage::open");
        let detail = repo::articles::get_detail(&reopened, art)
            .unwrap()
            .expect("starred article survives in snapshot");
        assert!(detail.article.is_starred);
        assert_eq!(detail.content.unwrap().body_text, "Saved body");
        let sources = repo::feeds::list_sources(&reopened).unwrap();
        assert_eq!(sources.len(), 1);
        assert!(!sources[0].active);
        drop(reopened);
        drop(conn);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
