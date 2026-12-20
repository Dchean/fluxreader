//! Settings and credentials use the 2.0 contract.
//! Plaintext credentials fail closed under .agents/decisions.md.

use crate::{
    contract::{default_settings_json, validate_setting_v2},
    storage::{
        now_ms,
        writer::{with_write_savepoint, writer_guard},
        ContractError, ErrorCode, Result,
    },
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

pub fn is_sensitive(key: &str) -> bool {
    // credentials::SENSITIVE_KEYS is the single registry for sensitive settings.
    crate::credentials::is_sensitive_key(key)
}

pub fn get(conn: &Connection, key: &str) -> Result<Option<String>> {
    let stored: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key=?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    stored
        .map(|value| {
            if !is_sensitive(key) {
                return Ok(value);
            }
            if !value.starts_with("dpapi:") {
                return Err(ContractError::new(
                    ErrorCode::CredentialDecrypt,
                    "凭据缺少有效的 DPAPI 密文封装",
                ));
            }
            crate::credentials::decrypt_secret(&value)
                .map_err(|_| ContractError::new(ErrorCode::CredentialDecrypt, "凭据解密失败"))
        })
        .transpose()
}

pub fn set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    if is_sensitive(key) && value.is_empty() {
        return remove(conn, key);
    }
    set_with_encryptor(conn, key, value, crate::credentials::encrypt_secret)
}

pub fn set_with_encryptor<E: std::fmt::Display>(
    conn: &Connection,
    key: &str,
    value: &str,
    encrypt: fn(&str) -> std::result::Result<String, E>,
) -> Result<()> {
    let stored = if is_sensitive(key) {
        let cipher = encrypt(value).map_err(|_| {
            ContractError::new(ErrorCode::CredentialEncrypt, "凭据加密失败，未保存")
        })?;
        if value.is_empty() {
            return remove(conn, key);
        }
        if !cipher.starts_with("dpapi:") {
            return Err(ContractError::new(
                ErrorCode::CredentialEncrypt,
                "未取得有效的 DPAPI 密文，未保存",
            ));
        }
        cipher
    } else {
        value.to_owned()
    };
    if key == "app_settings" {
        let parsed: Value = serde_json::from_str(value)?;
        validate_settings(&parsed)?;
    }
    let _writer = writer_guard(conn)?;
    conn.execute("INSERT INTO settings(key,value,updated_at_ms) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at_ms=excluded.updated_at_ms", params![key,stored,now_ms()])?;
    Ok(())
}

pub fn remove(conn: &Connection, key: &str) -> Result<()> {
    let _writer = writer_guard(conn)?;
    conn.execute("DELETE FROM settings WHERE key=?1", [key])?;
    Ok(())
}

pub fn validate_settings(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| ContractError::new(ErrorCode::Validate, "普通设置必须是对象"))?;
    for (key, value) in object {
        validate_setting_v2(key, value)?;
    }
    Ok(())
}

pub fn app_settings(conn: &Connection) -> Result<Value> {
    let mut defaults = default_settings_json();
    if let Some(stored) = get(conn, "app_settings")? {
        let value: Value = serde_json::from_str(&stored)?;
        validate_settings(&value)?;
        defaults
            .as_object_mut()
            .expect("contract object")
            .extend(value.as_object().expect("validated object").clone());
    }
    Ok(defaults)
}

pub fn patch(conn: &Connection, patch: &Value) -> Result<Value> {
    validate_settings(patch)?;
    with_write_savepoint(conn, "settings_patch", || {
        let mut current = app_settings(conn)?;
        current
            .as_object_mut()
            .expect("contract object")
            .extend(patch.as_object().expect("validated object").clone());
        set(conn, "app_settings", &current.to_string())?;
        Ok(current)
    })
}

pub fn app_settings_bool(conn: &Connection, key: &str, default: bool) -> Result<bool> {
    Ok(app_settings(conn)?
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(default))
}

pub fn app_settings_str(conn: &Connection, key: &str, default: &str) -> Result<String> {
    Ok(app_settings(conn)?
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| default.to_owned()))
}
