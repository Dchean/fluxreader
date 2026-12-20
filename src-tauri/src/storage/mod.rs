//! FluxReader 2.0 storage contracts and aggregate repositories.
//! Format boundaries follow .agents/decisions.md.

pub mod backup;
pub mod connection;
pub mod repo;
pub mod url_norm;
pub mod writer;

pub use crate::contract::{ContractError, ErrorCode};
pub use connection::{open, open_in_memory, APPLICATION_ID, DB_FILE_NAME, SCHEMA_VERSION};
pub type Result<T> = std::result::Result<T, ContractError>;

impl From<rusqlite::Error> for ContractError {
    fn from(error: rusqlite::Error) -> Self {
        Self::new(ErrorCode::Db, error.to_string())
    }
}

impl From<serde_json::Error> for ContractError {
    fn from(error: serde_json::Error) -> Self {
        Self::new(ErrorCode::Json, error.to_string())
    }
}

impl From<std::io::Error> for ContractError {
    fn from(error: std::io::Error) -> Self {
        Self::new(ErrorCode::Db, error.to_string())
    }
}

pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn enum_text(value: impl serde::Serialize) -> Result<String> {
    serde_json::to_value(value)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| ContractError::new(ErrorCode::Validate, "枚举值必须是字符串"))
}

pub(crate) fn required_change(changed: usize, kind: &str) -> Result<()> {
    if changed == 0 {
        Err(ContractError::new(
            ErrorCode::NotFound,
            format!("{kind}不存在"),
        ))
    } else {
        Ok(())
    }
}
