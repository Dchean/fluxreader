//! 手动数据库备份的 IPC 入口。

use crate::error::AppResult;
use crate::state::AppState;
use crate::storage::backup::{self, BackupInfo};
use tauri::State;

#[tauri::command]
pub async fn create_database_backup(state: State<'_, AppState>) -> AppResult<BackupInfo> {
    crate::state::database_work(state.db.clone(), |conn| {
        Ok(backup::create_manual_backup(conn)?)
    })
    .await
}
