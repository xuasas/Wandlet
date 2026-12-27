use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, POINT, RECT,
};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromRect,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog,
    IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetCursorPos, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, SW_SHOWNORMAL,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

use crate::state::PixelRect;

/// Converts a Rust `&str` to a null-terminated UTF-16 buffer for Win32 calls.
pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Converts a UTF-16 slice (stopping at the first NUL if present) into a Rust `String`.
pub fn from_wide_slice(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    OsString::from_wide(&slice[..end])
        .to_string_lossy()
        .into_owned()
}

/// Enables PerMonitorV2 DPI awareness programmatically as defense-in-depth alongside the manifest.
pub fn enable_per_monitor_dpi_v2() -> bool {
    // SAFETY: Standard Win32 process initialization call before any window creation.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() }
}

/// RAII guard preventing multiple Wandlet background instances simultaneously.
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    pub fn try_acquire() -> Option<Self> {
        let name = w!("Local\\Wandlet_SingleInstance_Mutex");
        // SAFETY: Valid static wide string; returns a mutex handle owned by this process.
        let handle = unsafe { CreateMutexW(None, false, name).ok()? };
        // SAFETY: Checking Win32 last error immediately after CreateMutexW.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: Close duplicate handle before returning None.
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }
        Some(Self { handle })
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: Valid handle acquired in `try_acquire`.
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// Returns the executable file name (e.g. `"chrome.exe"`) for `pid`.
pub fn process_name_from_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: Requesting minimal query permission for target process image path.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buf = [0u16; 520];
    let mut size = buf.len() as u32;
    // SAFETY: Buffer pointer and size are valid for `QueryFullProcessImageNameW`.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok()
    };
    // SAFETY: Always close the opened process handle.
    unsafe {
        let _ = CloseHandle(handle);
    }
    if !ok || size == 0 {
        return None;
    }
    let full = from_wide_slice(&buf[..size as usize]);
    Path::new(&full)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
}

/// Returns the executable file name for the window owning `hwnd`.
pub fn process_name_from_hwnd(hwnd: HWND) -> Option<String> {
    if hwnd.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: Standard Win32 call querying thread and process ID for a window handle.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    process_name_from_pid(pid)
}

/// Returns `(work_area, effective_dpi)` for the monitor nearest `rect`.
pub fn monitor_work_area_and_dpi(rect: PixelRect) -> (PixelRect, u32) {
    let win_rect = RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
    // SAFETY: `MonitorFromRect` safely handles any virtual screen rectangle.
    let hmon = unsafe { MonitorFromRect(&win_rect, MONITOR_DEFAULTTONEAREST) };

    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work_area = if unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
        PixelRect::new(
            mi.rcWork.left,
            mi.rcWork.top,
            mi.rcWork.right,
            mi.rcWork.bottom,
        )
    } else {
        PixelRect::new(0, 0, 1920, 1040)
    };

    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    // SAFETY: Querying effective monitor DPI into stack locals.
    let dpi = if unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() }
    {
        dpi_x.max(96)
    } else {
        96
    };

    (work_area, dpi)
}

/// Returns `(work_area, effective_dpi)` for the monitor currently containing the mouse cursor.
pub fn monitor_work_area_and_dpi_at_cursor() -> (PixelRect, u32) {
    let mut pt = POINT::default();
    let hmon = if unsafe { GetCursorPos(&mut pt).is_ok() } {
        unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) }
    } else {
        unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTONEAREST) }
    };

    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work_area = if unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
        PixelRect::new(
            mi.rcWork.left,
            mi.rcWork.top,
            mi.rcWork.right,
            mi.rcWork.bottom,
        )
    } else {
        PixelRect::new(0, 0, 1920, 1040)
    };

    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    let dpi = if unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() }
    {
        dpi_x.max(96)
    } else {
        96
    };

    (work_area, dpi)
}

const RUN_REG_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_REG_VALUE: PCWSTR = w!("Wandlet");

/// Checks whether Wandlet is registered to start automatically with Windows.
pub fn is_autostart_enabled() -> bool {
    let mut buf = [0u16; 260];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_REG_KEY,
            RUN_REG_VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .is_ok()
    }
}

/// Registers or removes Wandlet in `HKCU\...\Run`.
pub fn set_autostart_enabled(enabled: bool) -> std::result::Result<(), String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let val = to_wide_null(&format!("\"{}\"", exe.display()));
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_REG_KEY,
                RUN_REG_VALUE,
                REG_SZ.0,
                Some(val.as_ptr().cast()),
                (val.len() * 2) as u32,
            )
        };
        if status.is_ok() {
            Ok(())
        } else {
            Err(format!("RegSetKeyValueW failed: {status:?}"))
        }
    } else {
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_REG_KEY, RUN_REG_VALUE) };
        // Ignore NOT_FOUND (2) when already absent.
        if status.is_ok() || status.0 == 2 {
            Ok(())
        } else {
            Err(format!("RegDeleteKeyValueW failed: {status:?}"))
        }
    }
}

/// Opens a native Windows file open dialog filtered by `(filter_name, filter_pattern)`.
pub fn pick_open_file_dialog(
    owner: HWND,
    title: &str,
    filter_name: &str,
    filter_pattern: &str,
) -> Option<PathBuf> {
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let need_uninit = com_hr.is_ok();

    let result = (|| -> Option<PathBuf> {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()? };
        let opts = unsafe { dialog.GetOptions().ok()? };
        unsafe {
            let _ = dialog.SetOptions(opts | FOS_FORCEFILESYSTEM);
        }
        let fn_w = to_wide_null(filter_name);
        let fp_w = to_wide_null(filter_pattern);
        let spec = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(fn_w.as_ptr()),
            pszSpec: PCWSTR(fp_w.as_ptr()),
        }];
        let title_w = to_wide_null(title);
        unsafe {
            let _ = dialog.SetFileTypes(&spec);
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            if dialog.Show(Some(owner)).is_err() {
                return None;
            }
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            if pwstr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *pwstr.0.add(len) != 0 {
                len += 1;
            }
            let path_str = from_wide_slice(std::slice::from_raw_parts(pwstr.0, len));
            CoTaskMemFree(Some(pwstr.0.cast()));
            (!path_str.is_empty()).then(|| PathBuf::from(path_str))
        }
    })();

    if need_uninit {
        unsafe {
            CoUninitialize();
        }
    }
    result
}

/// Opens a native Windows file save dialog filtered by `(filter_name, filter_pattern)`.
pub fn pick_save_file_dialog(
    owner: HWND,
    title: &str,
    default_name: &str,
    filter_name: &str,
    filter_pattern: &str,
) -> Option<PathBuf> {
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let need_uninit = com_hr.is_ok();

    let result = (|| -> Option<PathBuf> {
        let dialog: IFileSaveDialog =
            unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()? };
        let opts = unsafe { dialog.GetOptions().ok()? };
        unsafe {
            let _ = dialog.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT);
        }
        let fn_w = to_wide_null(filter_name);
        let fp_w = to_wide_null(filter_pattern);
        let spec = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(fn_w.as_ptr()),
            pszSpec: PCWSTR(fp_w.as_ptr()),
        }];
        let title_w = to_wide_null(title);
        let name_w = to_wide_null(default_name);
        unsafe {
            let _ = dialog.SetFileTypes(&spec);
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            let _ = dialog.SetFileName(PCWSTR(name_w.as_ptr()));
            if dialog.Show(Some(owner)).is_err() {
                return None;
            }
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            if pwstr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *pwstr.0.add(len) != 0 {
                len += 1;
            }
            let path_str = from_wide_slice(std::slice::from_raw_parts(pwstr.0, len));
            CoTaskMemFree(Some(pwstr.0.cast()));
            (!path_str.is_empty()).then(|| PathBuf::from(path_str))
        }
    })();

    if need_uninit {
        unsafe {
            CoUninitialize();
        }
    }
    result
}

/// Checks Windows personalization registry key to determine if Dark Mode is active for apps.
pub fn is_windows_dark_theme() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: Reading DWORD registry value into stack buffer.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if err.is_ok() { value == 0 } else { true }
}

/// Returns `(working_set_mb, private_usage_mb)` for the current process.
pub fn current_process_memory_mb() -> (f64, f64) {
    let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: `PROCESS_MEMORY_COUNTERS_EX` starts with the exact same layout as `PROCESS_MEMORY_COUNTERS`.
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
        .is_ok()
    };
    if ok {
        let mib = 1024.0 * 1024.0;
        (
            pmc.WorkingSetSize as f64 / mib,
            pmc.PrivateUsage as f64 / mib,
        )
    } else {
        (0.0, 0.0)
    }
}

/// Checks whether a visible, uncloaked Chinese/CJK IME candidate or composition popup is on screen.
pub fn is_ime_candidate_window_visible() -> bool {
    let mut found = false;
    // SAFETY: `EnumWindows` invokes `enum_ime_windows_proc` synchronously on this thread.
    unsafe {
        let _ = EnumWindows(
            Some(enum_ime_windows_proc),
            LPARAM((&mut found as *mut bool) as isize),
        );
    }
    found
}

unsafe extern "system" fn enum_ime_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: Standard Win32 visibility check.
    if !unsafe { IsWindowVisible(hwnd).as_bool() } {
        return BOOL(1);
    }

    // Windows 11 keeps TextInputHost alive while cloaked; skip cloaked windows.
    let mut cloaked = 0u32;
    // SAFETY: Querying DWMWA_CLOAKED into a local u32.
    if unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
    } && cloaked != 0
    {
        return BOOL(1);
    }

    let mut cls_buf = [0u16; 128];
    // SAFETY: Querying window class name into stack array.
    let len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
    if len <= 0 {
        return BOOL(1);
    }
    let class_name = from_wide_slice(&cls_buf[..len as usize]);

    let is_ime_candidate = if matches!(
        class_name.as_str(),
        "Microsoft.IME.UIManager.CandidateWindow.Host"
            | "ImeCandidateWindow"
            | "CandidateWindow"
            | "Sogou_Candidate"
            | "QQPinyin_Candidate"
            | "WeaselCandidate"
            | "BaiduIME_Candidate"
            | "WetypesCandidate"
    ) || class_name.contains("CandidateWindow")
        || class_name.contains("IME_Candidate")
    {
        true
    } else if class_name == "Windows.UI.Core.CoreWindow" {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect).is_ok() } {
            let w = rect.right - rect.left;
            let h = rect.bottom - rect.top;
            let is_popup_sized = w > 40 && h > 20 && w < 900 && h < 450;
            is_popup_sized
                && process_name_from_hwnd(hwnd)
                    .is_some_and(|p| p.eq_ignore_ascii_case("TextInputHost.exe"))
        } else {
            false
        }
    } else {
        false
    };

    if is_ime_candidate {
        // SAFETY: `lparam` points to `found: bool` in `is_ime_candidate_window_visible`.
        unsafe {
            *(lparam.0 as *mut bool) = true;
        }
        return BOOL(0);
    }

    BOOL(1)
}

/// Opens a file (such as `config.toml`) with the user's default Windows shell handler.
pub fn open_file_in_shell(path: &Path) {
    open_url_in_shell(&path.to_string_lossy());
}

/// Opens a URL or shell target with the user's default Windows browser/handler.
pub fn open_url_in_shell(target: &str) {
    let wide = to_wide_null(target);
    // SAFETY: Null-terminated UTF-16 URL/path passed to `ShellExecuteW`.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Returns the visible title text of `hwnd`, or an empty string if unavailable.
pub fn window_title_from_hwnd(hwnd: HWND) -> String {
    if hwnd.is_invalid() {
        return String::new();
    }
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 2];
    let read = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if read <= 0 {
        return String::new();
    }
    from_wide_slice(&buf[..read as usize])
}

/// Opens the native Windows Explorer folder picker dialog and returns the selected directory.
pub fn pick_folder_dialog(owner: HWND, title: &str) -> Option<PathBuf> {
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let need_uninit = com_hr.is_ok();

    let result = (|| -> Option<PathBuf> {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()? };
        let opts = unsafe { dialog.GetOptions().ok()? };
        unsafe {
            let _ = dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        }
        let wide_title = to_wide_null(title);
        unsafe {
            let _ = dialog.SetTitle(PCWSTR(wide_title.as_ptr()));
            if dialog.Show(Some(owner)).is_err() {
                return None;
            }
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            if pwstr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *pwstr.0.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(pwstr.0, len);
            let path_str = from_wide_slice(slice);
            CoTaskMemFree(Some(pwstr.0.cast()));
            if path_str.is_empty() {
                None
            } else {
                Some(PathBuf::from(path_str))
            }
        }
    })();

    if need_uninit {
        unsafe {
            CoUninitialize();
        }
    }

    result
}
