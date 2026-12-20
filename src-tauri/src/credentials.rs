//! 凭据加密存储（SEC-2）：Windows DPAPI 加密，读 DB 不再见明文。
//!
//! 覆盖四类敏感值（settings 键）：
//! - `miniflux_token`（历史遗留：旧 Miniflux API token，已停用但保留加密）
//! - `greader_password`（Google Reader 集成密码）
//! - `ai_config`（AI 服务配置，含 api key）
//!
//! 方案（OPT-014 / F22 **失败关闭**）：Windows 上用 DPAPI（`CryptProtectData`，
//! 绑定当前用户，无需自管密钥），密文以 `dpapi:` 前缀 base64 存 SQLite。
//! 加密或解密失败都返回 Err——绝不在失败时把明文落库（用户以为凭据受静态加密
//! 保护、实际明文落盘是更糟的失败策略），也绝不把 `dpapi:` 原串当「已解密值」
//! 交给调用方（那会把密文当密码发给服务端）。2.0 架构基线（`.agents/decisions.md`）
//! 规定 Windows 端对无 `dpapi:` 前缀的非空明文同样失败关闭，不提供旧明文回退。
//! 非 Windows 平台无 DPAPI：保持**显式开发降级口径**（明文 + 日志警示，
//! 生产目标平台为 Windows），不影响 Windows 生产失败关闭。
//!
//! Note: 失败关闭边界、为什么不悄悄降级——见
//! .agents/decisions.md

use crate::error::{AppError, AppResult};

/// 密文前缀标记：Windows 下所有非空敏感值必须以 `dpapi:` 开头，否则失败关闭。
const DPAPI_PREFIX: &str = "dpapi:";

/// 需要加密存储的 settings 键（SEC-2）。
pub const SENSITIVE_KEYS: &[&str] = &["miniflux_token", "greader_password", "ai_config"];

/// 判断某 settings 键是否需要加解密。
pub fn is_sensitive_key(key: &str) -> bool {
    SENSITIVE_KEYS.contains(&key)
}

/// 加密一段敏感值。
/// 输入始终是明文（包括恰好以 `dpapi:` 开头的密码）；存储 envelope 只由读取和
/// 历史迁移识别，setter 不依据用户输入前缀猜测其是否已经加密。
/// - 空串原样返回；
/// - Windows：DPAPI 加密失败 → Err（失败关闭，**不回退明文**）；
/// - 非 Windows：无 DPAPI，显式开发降级为明文（+ 日志警示）。
pub fn encrypt_secret(plain: &str) -> AppResult<String> {
    if plain.is_empty() {
        return Ok(plain.to_string());
    }
    #[cfg(windows)]
    {
        encrypt_secret_with(plain, dpapi_encrypt)
    }
    #[cfg(not(windows))]
    {
        log::warn!("非 Windows 平台无 DPAPI，凭据以明文存储（仅开发态，生产请用 Windows）");
        Ok(plain.to_string())
    }
}

/// DPAPI 加密核心（私有注入点）：成功返回 `dpapi:<base64>`。
/// `encrypt` 失败整体 Err——**绝不允许**回退明文（F22）；错误信息只含后端错误
/// 描述，不含明文。注入参数仅本模块单测使用——无 pub 入口，
/// webview/其他 Rust 模块均不可操控加密后端。
#[cfg(windows)]
fn encrypt_secret_with(
    plain: &str,
    encrypt: fn(&[u8]) -> Result<Vec<u8>, String>,
) -> AppResult<String> {
    if plain.is_empty() {
        return Ok(plain.to_string());
    }
    let cipher = encrypt(plain.as_bytes())
        .map_err(|e| AppError::new("credentialEncrypt", format!("凭据加密失败，未保存：{e}")))?;
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&cipher);
    Ok(format!("{DPAPI_PREFIX}{b64}"))
}

/// 解密一段存库值。
/// - 空串原样返回；
/// - `dpapi:` 前缀走 DPAPI 解密；base64 错误/DPAPI 失败 → Err（可见错误，
///   不把 `dpapi:` 原串当密码发送）；
/// - 无前缀的非空值：Windows 2.0 失败关闭（返回 Err，禁用明文回退）；
///   非 Windows 仅在开发降级口径下原样返回。
pub fn decrypt_secret(stored: &str) -> AppResult<String> {
    if stored.is_empty() {
        return Ok(String::new());
    }
    if let Some(b64) = stored.strip_prefix(DPAPI_PREFIX) {
        #[cfg(windows)]
        {
            use base64::Engine;
            let cipher = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| {
                    AppError::new(
                        "credentialCorrupt",
                        format!("凭据密文格式损坏（base64 解析失败）：{e}"),
                    )
                })?;
            let plain = dpapi_decrypt(&cipher).map_err(|e| {
                AppError::new(
                    "credentialDecrypt",
                    format!("凭据 DPAPI 解密失败（可能已损坏或跨用户拷贝）：{e}"),
                )
            })?;
            return Ok(String::from_utf8_lossy(&plain).into_owned());
        }
        #[cfg(not(windows))]
        {
            // 非 Windows 无 DPAPI：不能把密文原文当"已解密值"交给调用方
            let _ = b64;
            return Err(AppError::new(
                "credentialDecrypt",
                "非 Windows 平台无法解密 DPAPI 密文（仅开发态口径）",
            ));
        }
    }
    #[cfg(windows)]
    {
        Err(AppError::new(
            "credentialDecrypt",
            "检测到未加密的明文凭据，2.0 已禁用明文回退，请重新配置凭据",
        ))
    }
    #[cfg(not(windows))]
    {
        Ok(stored.to_string())
    }
}

#[cfg(windows)]
fn dpapi_encrypt(plain: &[u8]) -> Result<Vec<u8>, String> {
    use windows::core::w;
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // szdatadescr 描述串（应用名，绑定到密文元数据，非必须但便于识别）
    let desc = w!("FluxReader");
    unsafe {
        let res = CryptProtectData(
            &in_blob,
            desc,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if let Err(e) = res {
            return Err(format!("CryptProtectData 失败: {e}"));
        }
        let bytes = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec();
        // 释放 DPAPI 分配的内存（HLOCAL 句柄）
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out_blob.pbData as *mut core::ffi::c_void,
        )));
        Ok(bytes)
    }
}

#[cfg(windows)]
fn dpapi_decrypt(cipher: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let mut desc: windows::core::PWSTR = windows::core::PWSTR(std::ptr::null_mut());
    unsafe {
        let res = CryptUnprotectData(
            &in_blob,
            Some(&mut desc),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if let Err(e) = res {
            return Err(format!("CryptUnprotectData 失败: {e}"));
        }
        let bytes = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec();
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out_blob.pbData as *mut core::ffi::c_void,
        )));
        // 释放描述串（CryptUnprotectData 分配）
        if !desc.0.is_null() {
            let _ = windows::Win32::Foundation::LocalFree(Some(
                windows::Win32::Foundation::HLOCAL(desc.0 as *mut core::ffi::c_void),
            ));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let plain = "sensitive-token-123";
        let enc = encrypt_secret(plain).expect("加密应成功");
        // 平台语义：Windows 上 DPAPI 加密（enc 不再是明文、带 dpapi: 前缀）；
        // 非 Windows 回落明文（enc == plain）。两个分支都要验证往返解密正确。
        #[cfg(windows)]
        {
            assert_ne!(enc, plain, "Windows 上加密后不应是明文");
            assert!(enc.starts_with(DPAPI_PREFIX));
        }
        #[cfg(not(windows))]
        {
            assert_eq!(enc, plain, "非 Windows 无 DPAPI，回落明文");
        }
        let dec = decrypt_secret(&enc).expect("解密应成功");
        assert_eq!(dec, plain, "解密往返应还原明文");
    }

    #[test]
    fn empty_is_ok_and_plaintext_without_dpapi_prefix_fails_closed() {
        assert_eq!(encrypt_secret("").unwrap(), "");
        assert_eq!(decrypt_secret("").unwrap(), "");
        #[cfg(windows)]
        {
            let err = decrypt_secret("legacy-plain").unwrap_err();
            assert_eq!(err.code, "credentialDecrypt");
        }
        #[cfg(not(windows))]
        {
            assert_eq!(decrypt_secret("legacy-plain").unwrap(), "legacy-plain");
        }
    }

    #[test]
    fn plaintext_that_looks_like_an_envelope_roundtrips() {
        for plain in ["dpapi:", "dpapi:literal-password", "dpapi:@@bad@@"] {
            let stored = encrypt_secret(plain).unwrap();
            #[cfg(windows)]
            {
                assert_ne!(stored, plain);
                assert_eq!(decrypt_secret(&stored).unwrap(), plain);
            }
            #[cfg(not(windows))]
            assert_eq!(stored, plain);
        }
    }

    /// OPT-014 / F22：DPAPI 加密失败必须失败关闭——Err 且不回退明文，
    /// 错误信息不含明文；成功注入产出 `dpapi:` 前缀（加密格式契约）。
    #[cfg(windows)]
    #[test]
    fn encrypt_failure_is_error_not_plaintext_fallback() {
        let err = encrypt_secret_with("would-be-secret", |_| Err("注入的 DPAPI 失败".to_string()))
            .expect_err("DPAPI 失败必须 Err，而不是回退明文");
        assert_eq!(err.code, "credentialEncrypt");
        assert!(!err.message.contains("would-be-secret"), "错误不得含明文");

        // 对照：成功后端必须产出 `dpapi:<base64>` 形态（前端/存储层依赖的前缀契约）
        let ok = encrypt_secret_with("x", |bytes| Ok(bytes.to_vec())).unwrap();
        assert!(
            ok.starts_with(DPAPI_PREFIX),
            "成功加密必须带 dpapi: 前缀：{ok}"
        );
    }

    /// 损坏密文读取：base64 错误与 DPAPI 失败都是可见 Err，不透传原串。
    #[cfg(windows)]
    #[test]
    fn corrupted_ciphertext_is_error() {
        assert_eq!(
            decrypt_secret("dpapi:@@bad@@").unwrap_err().code,
            "credentialCorrupt"
        );
        assert_eq!(
            decrypt_secret("dpapi:bm90LWEtY2lwaGVy").unwrap_err().code,
            "credentialDecrypt"
        );
    }

    /// 非 Windows 开发降级口径：明文写入保持可用；dpapi: 密文无法解密 → Err
    /// （绝不能把密文原文当已解密值返回）。
    #[cfg(not(windows))]
    #[test]
    fn no_dpapi_platform_is_explicit_dev_fallback_and_cannot_decrypt() {
        assert_eq!(encrypt_secret("dev-plain").unwrap(), "dev-plain");
        let err = decrypt_secret("dpapi:eA==").unwrap_err();
        assert_eq!(err.code, "credentialDecrypt");
    }
}
