//! Base64 codec, Win32 DPAPI secret protection, and atomic file persistence.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use tracing::warn;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::w;

pub const DPAPI_PREFIX: &str = "dpapi:";
const ENTROPY: &[u8] = b"Wandlet.ApiKey.v1";

const B64_TABLE: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Pure-Rust RFC 4648 standard Base64 encoder.
pub fn base64_encode(input: &[u8]) -> String {
    if input.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;

        out.push(B64_TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(B64_TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Pure-Rust RFC 4648 standard Base64 decoder (ignores ASCII whitespace).
pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    if bytes.len() % 4 != 0 {
        return None;
    }

    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks_exact(4) {
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        if pad2 && !pad3 {
            return None;
        }
        let v2 = if pad2 { 0 } else { b64_val(chunk[2])? };
        let v3 = if pad3 { 0 } else { b64_val(chunk[3])? };
        let n = (u32::from(v0) << 18)
            | (u32::from(v1) << 12)
            | (u32::from(v2) << 6)
            | u32::from(v3);

        out.push(((n >> 16) & 0xFF) as u8);
        if !pad2 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if !pad3 {
            out.push((n & 0xFF) as u8);
        }
    }
    Some(out)
}

const fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Encrypts a secret string for the current Windows user using DPAPI, returning `"dpapi:<base64>"`.
pub fn protect_secret(plain: &str) -> Option<String> {
    if plain.trim().is_empty() {
        return Some(String::new());
    }
    if plain.starts_with(DPAPI_PREFIX) {
        return Some(plain.to_owned());
    }

    let in_bytes = plain.as_bytes();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: in_bytes.len() as u32,
        pbData: in_bytes.as_ptr() as *mut u8,
    };
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: Valid input and entropy blobs; output buffer freed via `LocalFree` immediately below.
    let res = unsafe {
        CryptProtectData(
            &in_blob,
            w!("Wandlet API Key"),
            Some(&entropy_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };

    if res.is_err() || out_blob.pbData.is_null() {
        warn!("DPAPI CryptProtectData failed: {res:?}");
        return None;
    }

    let encoded = unsafe {
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let enc = base64_encode(slice);
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        enc
    };

    Some(format!("{DPAPI_PREFIX}{encoded}"))
}

/// Decrypts a `"dpapi:<base64>"` secret for the current Windows user; returns plaintext inputs as-is.
pub fn unprotect_secret(stored: &str) -> String {
    let Some(b64) = stored.strip_prefix(DPAPI_PREFIX) else {
        return stored.to_owned();
    };
    let Some(cipher) = base64_decode(b64) else {
        warn!("DPAPI base64 decoding failed; ignoring stored secret");
        return String::new();
    };
    if cipher.is_empty() {
        return String::new();
    }

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: Valid cipher and entropy blobs; output buffer freed via `LocalFree` below.
    let res = unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            Some(&entropy_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };

    if res.is_err() || out_blob.pbData.is_null() {
        warn!("DPAPI CryptUnprotectData failed: {res:?}");
        return String::new();
    }

    unsafe {
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let s = String::from_utf8_lossy(slice).into_owned();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        s
    }
}

/// Writes `content` to `path` atomically using a sibling temp file and rename.
pub fn atomic_write_file(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "data".to_owned());
    let tmp_path = path.with_file_name(format!("{file_name}.{}.tmp", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(content)?;
        let _ = f.sync_all();
        drop(f);
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip_and_invalid_input() {
        for raw in [
            b"".as_slice(),
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            "你好，Wandlet!".as_bytes(),
        ] {
            let enc = base64_encode(raw);
            let dec = base64_decode(&enc).expect("valid base64");
            assert_eq!(dec, raw);
        }
        assert!(base64_decode("abc").is_none());
        assert!(base64_decode("a=b=").is_none());
    }

    #[test]
    fn dpapi_protects_and_unprotects_and_keeps_plaintext_compat() {
        assert_eq!(unprotect_secret("sk-plain-123"), "sk-plain-123");
        assert_eq!(protect_secret("").as_deref(), Some(""));

        let secret = "sk-wandlet-dpapi-test-token-你好";
        let encrypted = protect_secret(secret).expect("dpapi protect");
        assert!(encrypted.starts_with(DPAPI_PREFIX));
        assert!(!encrypted.contains(secret));
        assert_eq!(protect_secret(&encrypted).as_deref(), Some(encrypted.as_str()));
        assert_eq!(unprotect_secret(&encrypted), secret);
    }

    #[test]
    fn atomic_write_replaces_existing_file_cleanly() {
        let dir = std::env::temp_dir().join(format!("wandlet_atomic_test_{}", std::process::id()));
        let path = dir.join("sample.txt");
        atomic_write_file(&path, b"first").expect("first atomic write");
        assert_eq!(fs::read(&path).unwrap(), b"first");
        atomic_write_file(&path, b"second-content").expect("second atomic write");
        assert_eq!(fs::read(&path).unwrap(), b"second-content");
        let _ = fs::remove_dir_all(&dir);
    }
}
