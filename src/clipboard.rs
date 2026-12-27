use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::ptr;
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardFormatNameW,
    GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_OEMTEXT, CF_TEXT, CF_UNICODETEXT};

use crate::error::{Result, WandletError};

const MAX_SNAPSHOT_TOTAL_BYTES: usize = 16 * 1024 * 1024;

/// Snapshot of safe HGLOBAL-backed Windows clipboard formats.
#[derive(Debug, Clone, Default)]
pub struct ClipboardSnapshot {
    entries: Vec<(u32, Vec<u8>)>,
}

struct ClipboardLock;

impl ClipboardLock {
    fn acquire() -> Result<Self> {
        for attempt in 0..8 {
            // SAFETY: Passing `None` associates the lock with the current thread cleanly.
            if unsafe { OpenClipboard(None).is_ok() } {
                return Ok(Self);
            }
            if attempt < 7 {
                thread::sleep(Duration::from_millis(10));
            }
        }
        Err(WandletError::Clipboard(
            "无法打开系统剪贴板（可能被其他程序占用）".to_owned(),
        ))
    }
}

impl Drop for ClipboardLock {
    fn drop(&mut self) {
        // SAFETY: Only constructed after a successful `OpenClipboard`.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn is_safe_hglobal_format(fmt: u32) -> bool {
    if matches!(
        fmt,
        x if x == u32::from(CF_UNICODETEXT.0)
            || x == u32::from(CF_TEXT.0)
            || x == u32::from(CF_OEMTEXT.0)
            || x == u32::from(CF_DIB.0)
            || x == u32::from(CF_DIBV5.0)
            || x == u32::from(CF_HDROP.0)
    ) {
        return true;
    }

    // Registered formats (>= 0xC000) such as HTML Format, Rich Text Format, PNG, etc.
    if fmt >= 0xC000 {
        let mut name_buf = [0u16; 128];
        // SAFETY: Buffer is valid UTF-16 storage for `GetClipboardFormatNameW`.
        let len = unsafe { GetClipboardFormatNameW(fmt, &mut name_buf) };
        if len > 0 {
            let name = OsString::from_wide(&name_buf[..len as usize])
                .to_string_lossy()
                .to_ascii_lowercase();
            // Skip delayed-render / owner-specific OLE object descriptors that can be pointer-backed.
            return !name.contains("ole private") && !name.contains("object descriptor");
        }
    }
    false
}

/// Captures a best-effort snapshot of the current clipboard contents within a 16 MB budget.
pub fn capture_snapshot() -> Result<ClipboardSnapshot> {
    let _lock = ClipboardLock::acquire()?;
    let mut entries = Vec::new();
    let mut total_bytes = 0usize;
    let mut fmt = 0u32;

    loop {
        // SAFETY: `OpenClipboard` is held for the duration of this loop.
        fmt = unsafe { EnumClipboardFormats(fmt) };
        if fmt == 0 {
            break;
        }
        if !is_safe_hglobal_format(fmt) {
            continue;
        }

        // SAFETY: Clipboard lock is held; handle belongs to the clipboard and must not be freed.
        let Ok(handle) = (unsafe { GetClipboardData(fmt) }) else {
            continue;
        };
        if handle.is_invalid() {
            continue;
        }

        let hglobal = HGLOBAL(handle.0);
        // SAFETY: Querying size of HGLOBAL returned by `GetClipboardData`.
        let byte_len = unsafe { GlobalSize(hglobal) };
        if byte_len == 0 || total_bytes.saturating_add(byte_len) > MAX_SNAPSHOT_TOTAL_BYTES {
            continue;
        }

        // SAFETY: Locking clipboard HGLOBAL temporarily to copy its raw bytes.
        let ptr = unsafe { GlobalLock(hglobal) };
        if ptr.is_null() {
            continue;
        }
        // SAFETY: `ptr` is valid for `byte_len` bytes while locked.
        let data = unsafe { std::slice::from_raw_parts(ptr as *const u8, byte_len).to_vec() };
        // SAFETY: Balancing `GlobalLock`.
        unsafe {
            let _ = GlobalUnlock(hglobal);
        }

        total_bytes += data.len();
        entries.push((fmt, data));
    }

    Ok(ClipboardSnapshot { entries })
}

/// Clears the clipboard and returns the updated clipboard sequence number.
pub fn clear_clipboard() -> Result<u32> {
    {
        let _lock = ClipboardLock::acquire()?;
        // SAFETY: Clipboard lock is held.
        unsafe { EmptyClipboard() }.map_err(|e| WandletError::Win32 {
            context: "EmptyClipboard",
            source: e,
        })?;
    }
    // Query sequence number AFTER `CloseClipboard()` so Windows format synthesis is settled.
    // SAFETY: Thread-safe atomic query in user32.
    Ok(unsafe { GetClipboardSequenceNumber() })
}

/// Writes UTF-8 text as `CF_UNICODETEXT` (with `\r\n` normalization) and returns the new sequence number.
pub fn write_unicode_text(text: &str) -> Result<u32> {
    let normalized = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let wide: Vec<u16> = normalized
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let byte_len = wide.len() * size_of::<u16>();

    {
        let _lock = ClipboardLock::acquire()?;
        // SAFETY: Clipboard lock is held.
        unsafe { EmptyClipboard() }.map_err(|e| WandletError::Win32 {
            context: "EmptyClipboard",
            source: e,
        })?;

        set_hglobal_data(
            u32::from(CF_UNICODETEXT.0),
            // SAFETY: `wide` slice reinterpreted as bytes for `GlobalAlloc` copy.
            unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), byte_len) },
        )?;
    }

    // Query sequence number AFTER `CloseClipboard()` so Windows format synthesis is included.
    // SAFETY: Thread-safe atomic query in user32.
    Ok(unsafe { GetClipboardSequenceNumber() })
}

/// Reads `CF_UNICODETEXT` from the clipboard and normalizes `\r\n` to `\n`.
pub fn read_unicode_text() -> Result<Option<String>> {
    let _lock = ClipboardLock::acquire()?;
    let Ok(handle) = (unsafe { GetClipboardData(u32::from(CF_UNICODETEXT.0)) }) else {
        return Ok(None);
    };
    if handle.is_invalid() {
        return Ok(None);
    }

    let hglobal = HGLOBAL(handle.0);
    // SAFETY: Querying size of clipboard HGLOBAL.
    let byte_len = unsafe { GlobalSize(hglobal) };
    if byte_len < 2 {
        return Ok(None);
    }

    // SAFETY: Locking clipboard HGLOBAL temporarily to read UTF-16 text.
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        return Ok(None);
    }
    let word_len = byte_len / size_of::<u16>();
    // SAFETY: `ptr` is valid for `word_len` u16 elements while locked.
    let slice = unsafe { std::slice::from_raw_parts(ptr as *const u16, word_len) };
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    let text = OsString::from_wide(&slice[..end])
        .to_string_lossy()
        .replace("\r\n", "\n");
    // SAFETY: Balancing `GlobalLock`.
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }

    Ok(Some(text))
}

/// Restores `snapshot` only if no newer external copy changed `GetClipboardSequenceNumber()`
/// away from `expected_seq`. Returns `Ok(true)` if restored, `Ok(false)` if skipped.
pub fn restore_snapshot_if_unchanged(snapshot: &ClipboardSnapshot, expected_seq: u32) -> Result<bool> {
    // SAFETY: Pure query.
    let current_seq = unsafe { GetClipboardSequenceNumber() };
    if current_seq != expected_seq {
        return Ok(false);
    }

    let _lock = ClipboardLock::acquire()?;
    // Re-check inside the clipboard lock to close the race window.
    let current_seq = unsafe { GetClipboardSequenceNumber() };
    if current_seq != expected_seq {
        return Ok(false);
    }

    // SAFETY: Clipboard lock is held.
    unsafe { EmptyClipboard() }.map_err(|e| WandletError::Win32 {
        context: "EmptyClipboard",
        source: e,
    })?;

    for (fmt, bytes) in &snapshot.entries {
        let _ = set_hglobal_data(*fmt, bytes);
    }

    Ok(true)
}

fn set_hglobal_data(fmt: u32, bytes: &[u8]) -> Result<()> {
    // SAFETY: Allocating `GMEM_MOVEABLE` block owned by Windows once passed to `SetClipboardData`.
    let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) }.map_err(|e| {
        WandletError::Win32 {
            context: "GlobalAlloc",
            source: e,
        }
    })?;

    // SAFETY: Locking freshly allocated `hmem`.
    let dst = unsafe { GlobalLock(hmem) };
    if dst.is_null() {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return Err(WandletError::Clipboard("GlobalLock 返回空指针".to_owned()));
    }
    if !bytes.is_empty() {
        // SAFETY: `dst` has capacity `bytes.len()` and `bytes` is a valid non-overlapping slice.
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast::<u8>(), bytes.len());
        }
    }
    // SAFETY: Must unlock before handing `hmem` to `SetClipboardData`.
    unsafe {
        let _ = GlobalUnlock(hmem);
    }

    // SAFETY: Clipboard lock is held; ownership transfers to the OS upon success.
    // On failure, we still own `hmem` and must free it.
    if let Err(e) = unsafe { SetClipboardData(fmt, Some(HANDLE(hmem.0))) } {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return Err(WandletError::Win32 {
            context: "SetClipboardData",
            source: e,
        });
    }
    Ok(())
}

/// Returns current clipboard sequence number without opening the clipboard.
pub fn sequence_number() -> u32 {
    // SAFETY: Thread-safe atomic query in user32.
    unsafe { GetClipboardSequenceNumber() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_snapshot_write_read_and_restore_roundtrip() {
        // Save whatever the user currently has on the clipboard before running the test.
        let initial = capture_snapshot().expect("capture initial clipboard");
        let sentinel = "Wandlet_Initial_Sentinel_测试_123";
        let _ = write_unicode_text(sentinel).expect("write sentinel");
        let saved = capture_snapshot().expect("capture sentinel snapshot");

        let temp_seq = write_unicode_text("Temporary_Payload_覆盖内容\n第二行")
            .expect("write temporary payload");
        let read_back = read_unicode_text().expect("read temporary");
        assert_eq!(read_back.as_deref(), Some("Temporary_Payload_覆盖内容\n第二行"));

        // Mismatched sequence number must NOT overwrite.
        let skipped =
            restore_snapshot_if_unchanged(&saved, temp_seq.wrapping_add(1)).expect("skip restore");
        assert!(!skipped);

        // Matching sequence number restores cleanly.
        let restored = restore_snapshot_if_unchanged(&saved, temp_seq).expect("restore");
        assert!(restored);
        assert_eq!(
            read_unicode_text().expect("read restored").as_deref(),
            Some(sentinel)
        );

        // Restore the developer's pre-test clipboard contents so the test leaves no side effect.
        let seq_after = sequence_number();
        let _ = restore_snapshot_if_unchanged(&initial, seq_after);
    }
}
