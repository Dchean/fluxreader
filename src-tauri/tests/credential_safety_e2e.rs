//! 凭据失败关闭集成测试（OPT-014 / F22）：真实 DPAPI 加密 + 损坏密文/明文负例。
//!
//! 行为契约：
//! - 加密成功时落库为 `dpapi:` 密文（持久化值不含测试明文），读取往返还原；
//! - 损坏密文（非法 base64 / 非 DPAPI 密文）读取返回可见错误；
//! - 2.0 拍板 A1：Windows 端无 `dpapi:` 前缀的敏感明文行一律失败关闭（不再兼容旧明文或迁移）。
//!
//! 运行：cargo test --test credential_safety_e2e
//! 说明：失败注入（加密器模拟失败）已收进 `credentials.rs` / `storage/repo/settings.rs` /
//! `commands/sync.rs` 的模块单测——库外不存在任何可注入加密后端的 pub 入口（非 IPC 后门也无 Rust 公共面）。
//! DPAPI 真实路径只在 Windows 存在，CI rust job 固定在 windows-latest。

mod common;
use common::v3_harness as db;

/// 打开一个迁移到最新的空临时库（进程内唯一名，随测试隔离）。
fn fresh_conn(name: &str) -> rusqlite::Connection {
    let tmp = common::unique_db_path(name);
    let _ = std::fs::remove_file(&tmp);
    db::open(&tmp).expect("open temp db")
}

/// 读 settings 原始存库值（绕过解密层，断言「DB 里到底存了什么」）。
fn raw_value(conn: &rusqlite::Connection, key: &str) -> Option<String> {
    use rusqlite::OptionalExtension;
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get(0)
    })
    .optional()
    .expect("query settings")
}

/// 2.0 拍板 A1：无 `dpapi:` 前缀的敏感明文行一律失败关闭（不再兼容旧明文）。
#[test]
fn plaintext_sensitive_setting_fails_closed() {
    let conn = fresh_conn("cred_plaintext_fail_closed");
    conn.execute(
        "INSERT INTO settings (key, value, updated_at_ms) VALUES ('greader_password', 'legacy-plain-password', 1)",
        [],
    )
    .unwrap();
    let err = db::get_setting(&conn, "greader_password")
        .expect_err("2.0 必须拒绝无 dpapi: 前缀的明文敏感键");
    assert_eq!(err.code, "credentialDecrypt");
    assert!(!err.message.contains("legacy-plain-password"));
}

/// 损坏密文：非法 base64 → 可见 Err（不把 `dpapi:` 原串当密码返回）。
#[test]
fn invalid_base64_ciphertext_read_is_error() {
    let conn = fresh_conn("cred_corrupt_b64");
    conn.execute(
        "INSERT INTO settings (key, value, updated_at_ms) VALUES ('greader_password', 'dpapi:@@not-base64@@', 1)",
        [],
    )
    .unwrap();
    let err = db::get_setting(&conn, "greader_password")
        .expect_err("损坏密文读取必须返回可见错误，不能把 dpapi: 原串当密码");
    assert_eq!(err.code, "credentialDecrypt");
    assert!(
        !err.message.contains("@@not-base64@@"),
        "错误不得回显密文原文：{err}"
    );
}

/// 合法 base64 但不是 DPAPI 密文：读取必须拒绝（Windows CryptUnprotectData / 非 Windows 无能力）。
#[test]
fn non_dpapi_ciphertext_read_is_error() {
    let conn = fresh_conn("cred_corrupt_cipher");
    conn.execute(
        "INSERT INTO settings (key, value, updated_at_ms) VALUES ('greader_password', 'dpapi:bm90LWEtZHBhcGktY2lwaGVy', 1)",
        [],
    )
    .unwrap();
    let err = db::get_setting(&conn, "greader_password").expect_err("非 DPAPI 密文必须拒绝");
    assert_eq!(err.code, "credentialDecrypt");
}

/// 真实 Windows DPAPI 静态落盘加密与往返解密：落库必须带 `dpapi:` 前缀且不含测试明文。
#[cfg(windows)]
#[test]
fn real_dpapi_roundtrip_keeps_secret_out_of_plaintext_at_rest() {
    let conn = fresh_conn("cred_dpapi_roundtrip");

    let secret_pw = "super-secret-greader-pass-987654";
    db::set_setting(&conn, "greader_password", secret_pw).unwrap();
    let stored_pw = raw_value(&conn, "greader_password").expect("greader_password should exist");
    assert!(
        stored_pw.starts_with("dpapi:"),
        "Windows 落库值必须带 dpapi: 前缀"
    );
    assert!(!stored_pw.contains(secret_pw), "落库密文不得包含明文密码");
    assert_eq!(
        db::get_setting(&conn, "greader_password")
            .unwrap()
            .as_deref(),
        Some(secret_pw)
    );

    let ai_json = r#"{"preset":"custom","baseUrl":"https://ai.example","apiKey":"sk-dpapi-real-roundtrip","model":"m"}"#;
    db::set_setting(&conn, "ai_config", ai_json).unwrap();
    let stored_ai = raw_value(&conn, "ai_config").expect("ai_config should exist");
    assert!(
        stored_ai.starts_with("dpapi:"),
        "ai_config Windows 落库值必须带 dpapi: 前缀"
    );
    assert!(
        !stored_ai.contains("sk-dpapi-real-roundtrip"),
        "ai_config 落库密文不得包含明文 apiKey"
    );
    assert_eq!(
        db::get_setting(&conn, "ai_config").unwrap().as_deref(),
        Some(ai_json)
    );
}

/* ============================================================
B4 / R2b：移除通用 get_setting/set_setting 后，应用设置补丁与引导不暴露/不改写敏感键
============================================================ */

/// 2.0 已物理移除通用 `get_setting`/`set_setting` IPC；验证：
/// ① `apply_app_settings_patch` 拒绝所有敏感凭据键且不改写存量行、不回显明文；
/// ② `load_app_bootstrap` 仅下发 2.0 普通设置与元数据，绝不泄露任何敏感键；
/// ③ 专用命令内核（`ai_config` / `greader_password`）加密读写往返正常。
#[test]
fn generic_ipc_rejects_sensitive_keys_dedicated_commands_keep_working() {
    let conn = fresh_conn("cred_ipc_sensitive_gate");

    conn.execute(
        "INSERT INTO settings (key, value, updated_at_ms) VALUES ('ai_config', '{\"apiKey\":\"sk-legacy-secret\"}', 1)",
        [],
    )
    .unwrap();

    // 引导与普通设置补丁均不得读取/泄露/改写敏感键
    let bootstrap = app_lib::commands::load_app_bootstrap(&conn).unwrap();
    let wire = serde_json::to_string(&bootstrap).unwrap();
    assert!(
        !wire.contains("sk-legacy-secret") && !wire.contains("ai_config"),
        "app_bootstrap 不得泄露敏感凭据：{wire}"
    );

    let err = app_lib::commands::apply_app_settings_patch(
        &conn,
        &serde_json::json!({"ai_config": "tampered"}),
    )
    .expect_err("patch_app_settings 必须拒绝敏感键");
    assert_eq!(err.code, "validate");
    assert!(
        !err.message.contains("sk-legacy-secret"),
        "错误不得回显存量敏感值: {err}"
    );
    assert_eq!(
        raw_value(&conn, "ai_config").unwrap(),
        "{\"apiKey\":\"sk-legacy-secret\"}",
        "写拒绝后存量值必须原样保留"
    );

    // 专用命令内核（save_ai_config / get_ai_config 的真实实现）保持可用
    let fresh =
        r#"{"preset":"custom","baseUrl":"https://api.example","apiKey":"sk-new","model":"m"}"#;
    db::set_setting(&conn, "ai_config", fresh).unwrap();
    assert_eq!(
        db::get_setting(&conn, "ai_config").unwrap().unwrap(),
        fresh,
        "专用命令内核读写往返必须保持"
    );

    for key in ["miniflux_token", "greader_password"] {
        let mut obj = serde_json::Map::new();
        obj.insert(key.to_string(), serde_json::Value::String("x".into()));
        assert_eq!(
            app_lib::commands::apply_app_settings_patch(&conn, &serde_json::Value::Object(obj))
                .unwrap_err()
                .code,
            "validate",
            "{key} 普通设置补丁必须拒绝"
        );
    }
}
