//! Wandlet one-click installer / uninstaller (pure Rust + native Win32, per-user, no admin needed).
//!
//! * `Wandlet-Setup.exe`            – Modern Fluent GUI installer (auto zh/en + dark/light)
//! * `Wandlet-Setup.exe /S [--dir <path>] [--no-autostart] [--desktop] [--no-launch]` – silent install
//! * `Uninstall.exe` / `--uninstall [/S]` – uninstaller (copied next to the app on install)
#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;
use std::thread;
use std::time::Duration;

#[path = "../../src/ui/wand_icon_sdf.rs"]
mod wand_icon_sdf;

use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CLIP_DEFAULT_PRECIS, CreateBitmap,
    CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen,
    CreateSolidBrush, DIB_RGB_COLORS, DEFAULT_CHARSET, DEFAULT_QUALITY, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, EndPaint, FF_SWISS, FW_NORMAL, FW_SEMIBOLD, FillRect, GetMonitorInfoW, HBRUSH,
    HFONT, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, RoundRect, SRCCOPY, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW,
    RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, EM_SETMARGINS, ODS_SELECTED, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::Shell::{
    DefSubclassProc, FOLDERID_Desktop, FOLDERID_Programs, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
    FileOpenDialog, IFileOpenDialog, IShellLinkW, KF_FLAG_DEFAULT, RemoveWindowSubclass,
    SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHGetKnownFolderPath, SIGDN_FILESYSPATH,
    ShellExecuteW, ShellLink, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, BS_OWNERDRAW, CreateIconIndirect, CreateWindowExW, DI_NORMAL,
    DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, DrawIconEx, ES_AUTOHSCROLL,
    FindWindowW, GWLP_USERDATA, GetClientRect, GetCursorPos, GetMessageW, GetPropW,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, HICON, HMENU, HWND_BROADCAST,
    ICON_BIG, ICON_SMALL, ICONINFO, IDC_ARROW, IDC_HAND, IDYES, LoadCursorW, MB_ICONERROR,
    MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MSG, MessageBoxW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, RemovePropW, SW_SHOW, SW_SHOWNORMAL,
    SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetCursor, SetForegroundWindow, SetPropW,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM,
    WM_ERASEBKGND, WM_KEYDOWN, WM_MOUSEMOVE, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR,
    WM_SETFONT, WM_SETICON, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
    WS_EX_CONTROLPARENT, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{BOOL, Interface, PCWSTR, w};

static PAYLOAD: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../target/release/wandlet.exe"
));

const APP_NAME: &str = "Wandlet";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const APP_EXE: &str = "wandlet.exe";
const UNINSTALL_EXE: &str = "Uninstall.exe";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Wandlet";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const GITHUB_URL: &str = "https://github.com/xuasas/Wandlet";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const ID_DIR: usize = 101;
const ID_BROWSE: usize = 102;
const ID_SW_DESKTOP: usize = 103;
const ID_SW_AUTOSTART: usize = 104;
const ID_SW_LAUNCH: usize = 105;
const ID_LANG_TOGGLE: usize = 106;
const ID_INSTALL: usize = 1;
const ID_CANCEL: usize = 2;

#[derive(Clone, Copy)]
struct Lang {
    zh: bool,
}

impl Lang {
    fn detect() -> Self {
        // SAFETY: Takes no pointers; returns Win32 `LANGID`.
        let id = unsafe { GetUserDefaultUILanguage() };
        Self { zh: (id & 0x03FF) == 0x04 }
    }

    const fn t<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        if self.zh { zh } else { en }
    }
}

#[derive(Clone)]
struct Options {
    dir: PathBuf,
    desktop_shortcut: bool,
    autostart: bool,
    launch: bool,
}

#[derive(Clone, Copy)]
struct Palette {
    is_dark: bool,
    bg: COLORREF,
    surface: COLORREF,
    surface_alt: COLORREF,
    input_bg: COLORREF,
    border: COLORREF,
    text: COLORREF,
    text_muted: COLORREF,
    accent: COLORREF,
    accent_hover: COLORREF,
    accent_soft: COLORREF,
    accent_text: COLORREF,
    btn_bg: COLORREF,
    btn_hover: COLORREF,
    switch_off: COLORREF,
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

impl Palette {
    fn system() -> Self {
        let mut val = 1u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: Stack DWORD read from HKCU personalization key.
        let ok = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut val as *mut u32).cast()),
                Some(&mut size),
            )
            .is_ok()
        };
        if ok && val == 0 {
            Self {
                is_dark: true,
                bg: rgb(22, 23, 28),
                surface: rgb(32, 34, 42),
                surface_alt: rgb(40, 42, 52),
                input_bg: rgb(26, 28, 34),
                border: rgb(56, 59, 73),
                text: rgb(243, 244, 248),
                text_muted: rgb(172, 178, 194),
                accent: rgb(99, 102, 241),
                accent_hover: rgb(120, 123, 250),
                accent_soft: rgb(47, 49, 86),
                accent_text: rgb(255, 255, 255),
                btn_bg: rgb(44, 46, 57),
                btn_hover: rgb(58, 61, 76),
                switch_off: rgb(68, 72, 88),
            }
        } else {
            Self {
                is_dark: false,
                bg: rgb(245, 246, 250),
                surface: rgb(255, 255, 255),
                surface_alt: rgb(241, 243, 248),
                input_bg: rgb(255, 255, 255),
                border: rgb(214, 218, 228),
                text: rgb(24, 26, 32),
                text_muted: rgb(86, 94, 112),
                accent: rgb(79, 70, 229),
                accent_hover: rgb(99, 91, 245),
                accent_soft: rgb(236, 238, 255),
                accent_text: rgb(255, 255, 255),
                btn_bg: rgb(239, 241, 246),
                btn_hover: rgb(227, 230, 239),
                switch_off: rgb(191, 197, 210),
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn sc_px(v: i32, dpi: u32) -> i32 {
    ((i64::from(v) * i64::from(dpi.max(96))) + 48) as i32 / 96
}

fn default_install_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public\AppData\Local"));
    base.join("Programs").join(APP_NAME)
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    // SAFETY: `SHGetKnownFolderPath` allocates CoTaskMem string freed below.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

fn message_box(
    owner: Option<HWND>,
    text: &str,
    title: &str,
    flags: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE,
) -> i32 {
    let t = wide(text);
    let c = wide(title);
    // SAFETY: Valid NUL-terminated UTF-16 strings.
    unsafe { MessageBoxW(owner, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), flags).0 }
}

fn kill_running_app() {
    // Request graceful shutdown first so Wandlet removes its tray icon cleanly.
    let quit_msg = unsafe { RegisterWindowMessageW(w!("Wandlet_Quit")) };
    if quit_msg != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND_BROADCAST), quit_msg, WPARAM(0), LPARAM(0));
        }
        for _ in 0..12 {
            let still_alive = unsafe { FindWindowW(w!("Wandlet_ControllerWindow"), None) }.is_ok();
            if !still_alive {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", APP_EXE])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    thread::sleep(Duration::from_millis(400));
}

fn reg_set_sz(subkey: &str, name: &str, value: &str) {
    let sk = wide(subkey);
    let nm = wide(name);
    let val = wide(value);
    // SAFETY: Buffers outlive call and byte length includes trailing NUL.
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sk.as_ptr()),
            PCWSTR(nm.as_ptr()),
            REG_SZ.0,
            Some(val.as_ptr().cast()),
            (val.len() * 2) as u32,
        );
    }
}

fn reg_set_dword(subkey: &str, name: &str, value: u32) {
    let sk = wide(subkey);
    let nm = wide(name);
    // SAFETY: Pointer to stack u32 with 4-byte length.
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sk.as_ptr()),
            PCWSTR(nm.as_ptr()),
            REG_DWORD.0,
            Some((&value as *const u32).cast()),
            4,
        );
    }
}

fn reg_delete_value(subkey: &str, name: &str) {
    let sk = wide(subkey);
    let nm = wide(name);
    // SAFETY: Valid NUL-terminated strings.
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(sk.as_ptr()), PCWSTR(nm.as_ptr()));
    }
}

fn reg_delete_tree(subkey: &str) {
    let sk = wide(subkey);
    // SAFETY: Valid NUL-terminated string.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(sk.as_ptr()));
    }
}

fn create_shortcut(lnk: &Path, target: &Path, work_dir: &Path, desc: &str) -> Result<(), String> {
    if let Some(parent) = lnk.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let target_w = wide(&target.to_string_lossy());
    let work_w = wide(&work_dir.to_string_lossy());
    let desc_w = wide(desc);
    let lnk_w = wide(&lnk.to_string_lossy());
    // SAFETY: Standard STA COM calls; wide buffers outlive the calls.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("CoCreateInstance(ShellLink): {e}"))?;
        link.SetPath(PCWSTR(target_w.as_ptr())).map_err(|e| e.to_string())?;
        link.SetWorkingDirectory(PCWSTR(work_w.as_ptr())).map_err(|e| e.to_string())?;
        link.SetDescription(PCWSTR(desc_w.as_ptr())).map_err(|e| e.to_string())?;
        link.SetIconLocation(PCWSTR(target_w.as_ptr()), 0).map_err(|e| e.to_string())?;
        let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
        file.Save(PCWSTR(lnk_w.as_ptr()), true).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn start_menu_lnk() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs).map(|p| p.join(format!("{APP_NAME}.lnk")))
}

fn desktop_lnk() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop).map(|p| p.join(format!("{APP_NAME}.lnk")))
}

fn write_with_retry(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..12 {
        match fs::write(path, bytes) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = e.to_string();
                thread::sleep(Duration::from_millis(300));
            }
        }
    }
    Err(format!("{}: {last}", path.display()))
}

fn install(opts: &Options, lang: Lang) -> Result<(), String> {
    fs::create_dir_all(&opts.dir).map_err(|e| format!("{}: {e}", opts.dir.display()))?;
    kill_running_app();

    let app_path = opts.dir.join(APP_EXE);
    write_with_retry(&app_path, PAYLOAD)?;

    let uninstall_path = opts.dir.join(UNINSTALL_EXE);
    if let Ok(me) = std::env::current_exe()
        && me != uninstall_path
    {
        let _ = fs::copy(&me, &uninstall_path);
    }

    let desc = lang.t("Wandlet 提示词优化器", "Wandlet Prompt Optimizer");
    if let Some(lnk) = start_menu_lnk() {
        create_shortcut(&lnk, &app_path, &opts.dir, desc)?;
    }
    if opts.desktop_shortcut {
        if let Some(lnk) = desktop_lnk() {
            create_shortcut(&lnk, &app_path, &opts.dir, desc)?;
        }
    } else if let Some(lnk) = desktop_lnk() {
        let _ = fs::remove_file(lnk);
    }

    if opts.autostart {
        reg_set_sz(RUN_KEY, APP_NAME, &format!("\"{}\"", app_path.display()));
    } else {
        reg_delete_value(RUN_KEY, APP_NAME);
    }

    let uninstall_cmd = format!("\"{}\" --uninstall", uninstall_path.display());
    reg_set_sz(UNINSTALL_KEY, "DisplayName", &format!("{APP_NAME} {}", lang.t("提示词优化器", "Prompt Optimizer")));
    reg_set_sz(UNINSTALL_KEY, "DisplayVersion", APP_VERSION);
    reg_set_sz(UNINSTALL_KEY, "Publisher", APP_NAME);
    reg_set_sz(UNINSTALL_KEY, "InstallLocation", &opts.dir.to_string_lossy());
    reg_set_sz(UNINSTALL_KEY, "DisplayIcon", &app_path.to_string_lossy());
    reg_set_sz(UNINSTALL_KEY, "UninstallString", &uninstall_cmd);
    reg_set_sz(UNINSTALL_KEY, "QuietUninstallString", &format!("{uninstall_cmd} /S"));
    reg_set_sz(UNINSTALL_KEY, "URLInfoAbout", GITHUB_URL);
    reg_set_dword(UNINSTALL_KEY, "NoModify", 1);
    reg_set_dword(UNINSTALL_KEY, "NoRepair", 1);
    reg_set_dword(UNINSTALL_KEY, "EstimatedSize", (PAYLOAD.len() as u32 * 2) / 1024);

    // Notify Explorer to refresh shortcut/file icon caches immediately.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }

    if opts.launch {
        let _ = Command::new(&app_path).current_dir(&opts.dir).spawn();
    }
    Ok(())
}

fn uninstall(dir: &Path, remove_user_data: bool) {
    kill_running_app();
    reg_delete_value(RUN_KEY, APP_NAME);
    reg_delete_tree(UNINSTALL_KEY);
    if let Some(lnk) = start_menu_lnk() {
        let _ = fs::remove_file(lnk);
    }
    if let Some(lnk) = desktop_lnk() {
        let _ = fs::remove_file(lnk);
    }
    let _ = fs::remove_file(dir.join(APP_EXE));
    if remove_user_data {
        if let Some(d) = std::env::var_os("APPDATA") {
            let _ = fs::remove_dir_all(PathBuf::from(d).join(APP_NAME));
        }
        if let Some(d) = std::env::var_os("LOCALAPPDATA") {
            let _ = fs::remove_dir_all(PathBuf::from(d).join(APP_NAME));
        }
    }
    let me = dir.join(UNINSTALL_EXE);
    let cmdline = format!(
        "/C ping 127.0.0.1 -n 3 >nul & del /f /q \"{}\" & rmdir \"{}\"",
        me.display(),
        dir.display()
    );
    let _ = Command::new("cmd")
        .raw_arg(cmdline)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

fn run_uninstall(silent: bool, lang: Lang) {
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    else {
        return;
    };
    if !silent
        && message_box(
            None,
            lang.t("确定要卸载 Wandlet 吗？", "Uninstall Wandlet?"),
            lang.t("卸载 Wandlet", "Uninstall Wandlet"),
            MB_YESNO | MB_ICONQUESTION,
        ) != IDYES.0
    {
        return;
    }
    let remove_data = !silent
        && message_box(
            None,
            lang.t(
                "是否同时删除设置、API 配置和用量统计数据？\n（选择“否”可保留，方便以后重新安装）",
                "Also delete settings, API config and usage statistics?\n(Choose \"No\" to keep them for a future reinstall.)",
            ),
            lang.t("卸载 Wandlet", "Uninstall Wandlet"),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES.0;
    uninstall(&dir, remove_data);
    if !silent {
        message_box(
            None,
            lang.t("Wandlet 已卸载。", "Wandlet has been uninstalled."),
            lang.t("卸载完成", "Uninstall complete"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

fn existing_install_dir() -> Option<PathBuf> {
    let sk = wide(UNINSTALL_KEY);
    let nm = wide("InstallLocation");
    let mut buf = [0u16; 520];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: Buffer matches byte length; `RegGetValueW` NUL-terminates `REG_SZ`.
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sk.as_ptr()),
            PCWSTR(nm.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .is_ok()
    };
    if ok && bytes >= 2 {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let p = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
        if p.join(APP_EXE).exists() {
            return Some(p);
        }
    }
    let start = start_menu_lnk()?;
    if !start.exists() {
        return None;
    }
    let default = default_install_dir();
    default.join(APP_EXE).exists().then_some(default)
}

// ───────────────────── Shared Wandlet Brand Icon ─────────────────────────

fn create_wand_hicon(size: u32) -> HICON {
    let s = size.max(16) as usize;
    let mut bgra = wand_icon_sdf::render_wand_bitmap_bgra_with_scale_boost(size, 1.0, 1.0);
    for px in bgra.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = f32::from(a) / 255.0;
            px[0] = (f32::from(px[0]) / af).min(255.0) as u8;
            px[1] = (f32::from(px[1]) / af).min(255.0) as u8;
            px[2] = (f32::from(px[2]) / af).min(255.0) as u8;
        }
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: s as i32,
            biHeight: -(s as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits_ptr: *mut c_void = ptr::null_mut();
    // SAFETY: Standard Win32 DIB section + CreateIconIndirect sequence; temporary bitmaps freed.
    unsafe {
        let Ok(hbm_color) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) else {
            return HICON::default();
        };
        if !bits_ptr.is_null() {
            ptr::copy_nonoverlapping(bgra.as_ptr(), bits_ptr.cast::<u8>(), bgra.len());
        }
        let hbm_mask = CreateBitmap(s as i32, s as i32, 1, 1, None);
        let ii = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(hbm_mask.into());
        let _ = DeleteObject(hbm_color.into());
        icon
    }
}

// ────────────────────────── Modern Fluent GUI ────────────────────────────

struct SetupUi {
    lang: Lang,
    pal: Palette,
    dpi: u32,
    icon: HICON,
    font_title: HFONT,
    font_bold: HFONT,
    font_body: HFONT,
    font_small: HFONT,
    brush_input: HBRUSH,
    opt_desktop: bool,
    opt_autostart: bool,
    opt_launch: bool,
    installing: bool,
    edit_dir: HWND,
    btn_browse: HWND,
    btn_lang: HWND,
    sw_desktop: HWND,
    sw_autostart: HWND,
    sw_launch: HWND,
    btn_cancel: HWND,
    btn_install: HWND,
    input_card: RECT,
    options_card: RECT,
}

impl Drop for SetupUi {
    fn drop(&mut self) {
        // SAFETY: All GDI/icon handles belong to this struct and are freed once.
        unsafe {
            for f in [self.font_title, self.font_bold, self.font_body, self.font_small] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f.into());
                }
            }
            if !self.brush_input.is_invalid() {
                let _ = DeleteObject(self.brush_input.into());
            }
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

fn make_font(dpi: u32, pt: i32, bold: bool) -> HFONT {
    let height = -sc_px(pt, dpi).max(11);
    let weight = if bold { FW_SEMIBOLD.0 } else { FW_NORMAL.0 };
    let face = wide("Microsoft YaHei UI");
    // SAFETY: Null-terminated font name.
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            DEFAULT_QUALITY,
            FF_SWISS.0 as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

const HOVER_PROP: PCWSTR = w!("WandletSetupHover");
const HOVER_SUBCLASS_ID: usize = 91;

fn install_hover(hwnd: HWND) {
    // SAFETY: Valid button HWND.
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(hover_proc), HOVER_SUBCLASS_ID, 0);
    }
}

fn is_hovered(hwnd: HWND) -> bool {
    // SAFETY: Reading window property set by `hover_proc`.
    unsafe { !GetPropW(hwnd, HOVER_PROP).is_invalid() }
}

unsafe extern "system" fn hover_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            if !is_hovered(hwnd) {
                unsafe {
                    let _ = SetPropW(hwnd, HOVER_PROP, Some(HANDLE(ptr::dangling_mut())));
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
        }
        WM_MOUSELEAVE => unsafe {
            let _ = RemovePropW(hwnd, HOVER_PROP);
            let _ = InvalidateRect(Some(hwnd), None, false);
        },
        WM_SETCURSOR => {
            unsafe {
                if let Ok(cur) = LoadCursorW(None, IDC_HAND) {
                    SetCursor(Some(cur));
                }
            }
            return LRESULT(1);
        }
        WM_NCDESTROY => unsafe {
            let _ = RemovePropW(hwnd, HOVER_PROP);
            let _ = RemoveWindowSubclass(hwnd, Some(hover_proc), uid);
        },
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn draw_text_line(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &str,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let mut rc = RECT { left, top, right, bottom };
    let mut wtxt = wide(text);
    // SAFETY: Valid HDC and wide buffer.
    unsafe {
        DrawTextW(hdc, &mut wtxt, &mut rc, flags | DT_NOPREFIX);
    }
}

fn fill_round_rect(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    rc: RECT,
    fill: COLORREF,
    border: COLORREF,
    radius: i32,
) {
    // SAFETY: Standard GDI brush/pen lifecycle.
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let ob = SelectObject(hdc, br.into());
        let op = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
        let _ = SelectObject(hdc, ob);
        let _ = SelectObject(hdc, op);
        let _ = DeleteObject(br.into());
        let _ = DeleteObject(pen.into());
    }
}

struct BtnStyle {
    bg: COLORREF,
    border: COLORREF,
    fg: COLORREF,
    outer_bg: COLORREF,
    font: HFONT,
    radius: i32,
    left_pad: Option<i32>,
}

fn paint_btn(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    rc: &RECT,
    hwnd_item: HWND,
    st: &BtnStyle,
) {
    // SAFETY: Standard GDI paint sequence.
    unsafe {
        let outer = CreateSolidBrush(st.outer_bg);
        FillRect(hdc, rc, outer);
        let _ = DeleteObject(outer.into());
        fill_round_rect(hdc, *rc, st.bg, st.border, st.radius);

        let len = GetWindowTextLengthW(hwnd_item);
        if len > 0 {
            let mut buf = vec![0u16; len as usize + 2];
            let n = GetWindowTextW(hwnd_item, &mut buf);
            if n > 0 {
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, st.fg);
                let old_f = SelectObject(hdc, st.font.into());
                let mut trc = *rc;
                let fmt = if let Some(pad) = st.left_pad {
                    trc.left += pad;
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX
                } else {
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX
                };
                DrawTextW(hdc, &mut buf[..n as usize], &mut trc, fmt);
                let _ = SelectObject(hdc, old_f);
            }
        }
    }
}

fn paint_draw_item(dis: &DRAWITEMSTRUCT, ui: &SetupUi) {
    let id = dis.CtlID as usize;
    let rc = dis.rcItem;
    let hdc = dis.hDC;
    let hovered = is_hovered(dis.hwndItem);
    let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
    let sc = |v: i32| sc_px(v, ui.dpi);

    if matches!(id, ID_SW_DESKTOP | ID_SW_AUTOSTART | ID_SW_LAUNCH) {
        let on = match id {
            ID_SW_DESKTOP => ui.opt_desktop,
            ID_SW_AUTOSTART => ui.opt_autostart,
            _ => ui.opt_launch,
        };
        let row_bg = if hovered || pressed { ui.pal.surface_alt } else { ui.pal.surface };
        paint_btn(
            hdc,
            &rc,
            dis.hwndItem,
            &BtnStyle {
                bg: row_bg,
                border: row_bg,
                fg: ui.pal.text,
                outer_bg: ui.pal.surface,
                font: ui.font_body,
                radius: sc(8),
                left_pad: Some(sc(14)),
            },
        );
        let tw = sc(38);
        let th = sc(20);
        let tx = rc.right - sc(14) - tw;
        let ty = rc.top + (rc.bottom - rc.top - th) / 2;
        let track_col = if on { ui.pal.accent } else { ui.pal.switch_off };
        fill_round_rect(hdc, RECT { left: tx, top: ty, right: tx + tw, bottom: ty + th }, track_col, track_col, th);
        let ks = sc(14);
        let kx = if on { tx + tw - ks - sc(3) } else { tx + sc(3) };
        let ky = ty + (th - ks) / 2;
        fill_round_rect(
            hdc,
            RECT { left: kx, top: ky, right: kx + ks, bottom: ky + ks },
            ui.pal.accent_text,
            ui.pal.accent_text,
            ks,
        );
        return;
    }

    let (bg, border, fg, font, outer) = match id {
        ID_INSTALL => (
            if pressed { ui.pal.accent } else if hovered { ui.pal.accent_hover } else { ui.pal.accent },
            ui.pal.accent,
            ui.pal.accent_text,
            ui.font_bold,
            ui.pal.bg,
        ),
        ID_BROWSE => (
            if hovered || pressed { ui.pal.btn_hover } else { ui.pal.btn_bg },
            ui.pal.border,
            ui.pal.text,
            ui.font_body,
            ui.pal.surface,
        ),
        ID_LANG_TOGGLE => (
            if hovered || pressed { ui.pal.btn_hover } else { ui.pal.surface },
            ui.pal.border,
            ui.pal.text_muted,
            ui.font_small,
            ui.pal.bg,
        ),
        _ => (
            if hovered || pressed { ui.pal.btn_hover } else { ui.pal.btn_bg },
            ui.pal.border,
            ui.pal.text,
            ui.font_body,
            ui.pal.bg,
        ),
    };
    paint_btn(
        hdc,
        &rc,
        dis.hwndItem,
        &BtnStyle {
            bg,
            border,
            fg,
            outer_bg: outer,
            font,
            radius: sc(8),
            left_pad: None,
        },
    );
}

fn paint_window(hwnd: HWND, hdc: windows::Win32::Graphics::Gdi::HDC, ui: &SetupUi) {
    let mut cr = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut cr);
    }
    let w = (cr.right - cr.left).max(1);
    let h = (cr.bottom - cr.top).max(1);
    let sc = |v: i32| sc_px(v, ui.dpi);

    // SAFETY: Offscreen back-buffer for flicker-free rendering.
    unsafe {
        let mem_dc = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem_dc, bmp.into());

        let bg_br = CreateSolidBrush(ui.pal.bg);
        FillRect(mem_dc, &cr, bg_br);
        let _ = DeleteObject(bg_br.into());

        // Hero header
        let pad = sc(24);
        let icon_sz = sc(40);
        if !ui.icon.is_invalid() {
            let _ = DrawIconEx(mem_dc, pad, sc(20), ui.icon, icon_sz, icon_sz, 0, None, DI_NORMAL);
        }
        SetBkMode(mem_dc, TRANSPARENT);
        let tx = pad + icon_sz + sc(12);
        let old_f = SelectObject(mem_dc, ui.font_title.into());
        SetTextColor(mem_dc, ui.pal.text);
        draw_text_line(mem_dc, APP_NAME, tx, sc(16), tx + sc(110), sc(42), DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        // Version pill
        let ver_rc = RECT { left: tx + sc(86), top: sc(20), right: tx + sc(142), bottom: sc(39) };
        fill_round_rect(mem_dc, ver_rc, ui.pal.accent_soft, ui.pal.accent_soft, sc(9));
        let _ = SelectObject(mem_dc, ui.font_small.into());
        SetTextColor(mem_dc, ui.pal.accent);
        draw_text_line(
            mem_dc,
            &format!("v{APP_VERSION}"),
            ver_rc.left,
            ver_rc.top,
            ver_rc.right,
            ver_rc.bottom,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let _ = SelectObject(mem_dc, ui.font_small.into());
        SetTextColor(mem_dc, ui.pal.text_muted);
        draw_text_line(
            mem_dc,
            ui.lang.t(
                "极简 Windows 提示词优化器 · 在任意输入框停顿即优化",
                "Ultra-light prompt optimizer · works in any input box",
            ),
            tx,
            sc(43),
            w - sc(110),
            sc(62),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        // Card 1: Install Location
        fill_round_rect(mem_dc, ui.input_card, ui.pal.surface, ui.pal.border, sc(10));
        let _ = SelectObject(mem_dc, ui.font_bold.into());
        SetTextColor(mem_dc, ui.pal.text);
        draw_text_line(
            mem_dc,
            ui.lang.t("安装位置", "Install Location"),
            ui.input_card.left + sc(14),
            ui.input_card.top + sc(10),
            ui.input_card.right - sc(14),
            ui.input_card.top + sc(30),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        // Rounded border around borderless edit control
        let mut ed_rc = RECT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(ui.edit_dir, &mut ed_rc);
        let mut pt_tl = windows::Win32::Foundation::POINT { x: ed_rc.left, y: ed_rc.top };
        let mut pt_br = windows::Win32::Foundation::POINT { x: ed_rc.right, y: ed_rc.bottom };
        let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt_tl);
        let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt_br);
        fill_round_rect(
            mem_dc,
            RECT { left: pt_tl.x - sc(2), top: pt_tl.y - sc(4), right: pt_br.x + sc(2), bottom: pt_br.y + sc(4) },
            ui.pal.input_bg,
            ui.pal.border,
            sc(8),
        );

        // Card 2: Options
        fill_round_rect(mem_dc, ui.options_card, ui.pal.surface, ui.pal.border, sc(10));
        let _ = SelectObject(mem_dc, ui.font_bold.into());
        SetTextColor(mem_dc, ui.pal.text);
        draw_text_line(
            mem_dc,
            ui.lang.t("安装选项", "Options"),
            ui.options_card.left + sc(14),
            ui.options_card.top + sc(10),
            ui.options_card.right - sc(14),
            ui.options_card.top + sc(30),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        // Footer divider + privacy hint
        let sep_y = h - sc(58);
        let sep_pen = CreatePen(PS_SOLID, 1, ui.pal.border);
        let old_p = SelectObject(mem_dc, sep_pen.into());
        let _ = windows::Win32::Graphics::Gdi::MoveToEx(mem_dc, 0, sep_y, None);
        let _ = windows::Win32::Graphics::Gdi::LineTo(mem_dc, w, sep_y);
        let _ = SelectObject(mem_dc, old_p);
        let _ = DeleteObject(sep_pen.into());

        let _ = SelectObject(mem_dc, ui.font_small.into());
        SetTextColor(mem_dc, ui.pal.text_muted);
        draw_text_line(
            mem_dc,
            ui.lang.t("仅当前用户安装 · 无需管理员权限", "Per-user install · No admin needed"),
            pad,
            sep_y + sc(10),
            w - sc(230),
            h - sc(10),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let _ = SelectObject(mem_dc, old_f);
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
        let _ = SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
    }
}

fn get_text(h: HWND) -> String {
    // SAFETY: Buffer sized from GetWindowTextLengthW.
    unsafe {
        let len = GetWindowTextLengthW(h);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(h, &mut buf);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

fn browse_folder(owner: HWND, title: &str) -> Option<PathBuf> {
    let t = wide(title);
    // SAFETY: Standard STA COM `IFileOpenDialog` folder picker (no 260-char MAX_PATH limit).
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        let _ = dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let _ = dialog.SetTitle(PCWSTR(t.as_ptr()));
        if dialog.Show(Some(owner)).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        if pwstr.is_null() {
            return None;
        }
        let s = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const c_void));
        s.filter(|p| !p.is_empty()).map(PathBuf::from)
    }
}

fn monitor_work_area_and_dpi_at_cursor() -> (RECT, u32) {
    let mut pt = POINT::default();
    let hmon = unsafe {
        if GetCursorPos(&mut pt).is_ok() {
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTONEAREST)
        }
    };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let wa = if unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
        mi.rcWork
    } else {
        RECT { left: 0, top: 0, right: 1920, bottom: 1040 }
    };
    let mut dx = 96u32;
    let mut dy = 96u32;
    let dpi = if unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() } {
        dx.max(96)
    } else {
        unsafe { GetDpiForSystem().max(96) }
    };
    (wa, dpi)
}

fn relayout_controls(ui: &mut SetupUi) {
    let sc = |v: i32| sc_px(v, ui.dpi);
    let w = sc(572);
    let h = sc(390);
    let pad = sc(24);
    let card_w = w - pad * 2;
    ui.input_card = RECT { left: pad, top: sc(76), right: pad + card_w, bottom: sc(154) };
    ui.options_card = RECT { left: pad, top: sc(168), right: pad + card_w, bottom: sc(318) };
    let browse_w = sc(84);
    let ed_x = ui.input_card.left + sc(16);
    let ed_y = ui.input_card.top + sc(41);
    let ed_w = card_w - sc(32) - browse_w - sc(10);
    let sw_x = ui.options_card.left + sc(10);
    let sw_w = card_w - sc(20);
    let sw_h = sc(34);
    let foot_y = h - sc(44);
    unsafe {
        let _ = SetWindowPos(ui.btn_lang, None, w - pad - sc(78), sc(24), sc(78), sc(28), SWP_NOZORDER);
        let _ = SetWindowPos(ui.edit_dir, None, ed_x, ed_y, ed_w, sc(22), SWP_NOZORDER);
        let _ = SetWindowPos(ui.btn_browse, None, ed_x + ed_w + sc(10), ui.input_card.top + sc(36), browse_w, sc(30), SWP_NOZORDER);
        let _ = SetWindowPos(ui.sw_desktop, None, sw_x, ui.options_card.top + sc(34), sw_w, sw_h, SWP_NOZORDER);
        let _ = SetWindowPos(ui.sw_autostart, None, sw_x, ui.options_card.top + sc(70), sw_w, sw_h, SWP_NOZORDER);
        let _ = SetWindowPos(ui.sw_launch, None, sw_x, ui.options_card.top + sc(106), sw_w, sw_h, SWP_NOZORDER);
        let _ = SetWindowPos(ui.btn_install, None, w - pad - sc(108), foot_y, sc(108), sc(32), SWP_NOZORDER);
        let _ = SetWindowPos(ui.btn_cancel, None, w - pad - sc(108) - sc(10) - sc(82), foot_y, sc(82), sc(32), SWP_NOZORDER);
        let _ = SendMessageW(ui.edit_dir, WM_SETFONT, Some(WPARAM(ui.font_body.0 as usize)), Some(LPARAM(1)));
    }
}

fn apply_language(hwnd: HWND, ui: &SetupUi) {
    let set = |h: HWND, s: &str| {
        let w = wide(s);
        // SAFETY: Valid HWND and NUL-terminated buffer.
        unsafe {
            let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
        }
    };
    set(hwnd, ui.lang.t("Wandlet 安装程序", "Wandlet Setup"));
    set(ui.btn_lang, if ui.lang.zh { "切换 EN" } else { "Switch 中文" });
    set(ui.btn_browse, ui.lang.t("浏览…", "Browse…"));
    set(ui.sw_desktop, ui.lang.t("创建桌面快捷方式", "Create a desktop shortcut"));
    set(ui.sw_autostart, ui.lang.t("开机自动启动（推荐）", "Start with Windows (recommended)"));
    set(ui.sw_launch, ui.lang.t("安装完成后立即运行", "Launch Wandlet after installation"));
    set(ui.btn_cancel, ui.lang.t("取消", "Cancel"));
    set(ui.btn_install, ui.lang.t("立即安装", "Install"));
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW;
        if !cs.is_null() {
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize) };
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let ui = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SetupUi).as_mut() };
    let Some(ui) = ui else {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            ui.dpi = new_dpi.max(96);
            unsafe {
                for f in [ui.font_title, ui.font_bold, ui.font_body, ui.font_small] {
                    if !f.is_invalid() {
                        let _ = DeleteObject(f.into());
                    }
                }
            }
            ui.font_title = make_font(ui.dpi, 18, true);
            ui.font_bold = make_font(ui.dpi, 13, true);
            ui.font_body = make_font(ui.dpi, 13, false);
            ui.font_small = make_font(ui.dpi, 11, false);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            relayout_controls(ui);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
            unsafe {
                SetTextColor(hdc, ui.pal.text);
                SetBkColor(hdc, ui.pal.input_bg);
            }
            LRESULT(ui.brush_input.0 as isize)
        }
        WM_DRAWITEM => {
            let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            paint_draw_item(dis, ui);
            LRESULT(1)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            paint_window(hwnd, hdc, ui);
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            if vk == VK_RETURN.0 {
                unsafe {
                    let _ = SendMessageW(hwnd, WM_COMMAND, Some(WPARAM(ID_INSTALL)), Some(LPARAM(0)));
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            match id {
                ID_LANG_TOGGLE => {
                    ui.lang.zh = !ui.lang.zh;
                    apply_language(hwnd, ui);
                }
                ID_SW_DESKTOP => {
                    ui.opt_desktop = !ui.opt_desktop;
                    unsafe {
                        let _ = InvalidateRect(Some(ui.sw_desktop), None, false);
                    }
                }
                ID_SW_AUTOSTART => {
                    ui.opt_autostart = !ui.opt_autostart;
                    unsafe {
                        let _ = InvalidateRect(Some(ui.sw_autostart), None, false);
                    }
                }
                ID_SW_LAUNCH => {
                    ui.opt_launch = !ui.opt_launch;
                    unsafe {
                        let _ = InvalidateRect(Some(ui.sw_launch), None, false);
                    }
                }
                ID_BROWSE => {
                    if let Some(p) = browse_folder(hwnd, ui.lang.t("选择安装位置", "Choose install location")) {
                        let leaf_ok = p
                            .file_name()
                            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(APP_NAME));
                        let p = if leaf_ok { p } else { p.join(APP_NAME) };
                        let w = wide(&p.to_string_lossy());
                        unsafe {
                            let _ = SetWindowTextW(ui.edit_dir, PCWSTR(w.as_ptr()));
                        }
                    }
                }
                ID_INSTALL => {
                    if ui.installing {
                        return LRESULT(0);
                    }
                    let dir_text = get_text(ui.edit_dir);
                    if dir_text.trim().is_empty() {
                        message_box(
                            Some(hwnd),
                            ui.lang.t("请选择安装位置。", "Please choose an install location."),
                            APP_NAME,
                            MB_OK | MB_ICONERROR,
                        );
                        return LRESULT(0);
                    }
                    ui.installing = true;
                    let opts = Options {
                        dir: PathBuf::from(dir_text.trim()),
                        desktop_shortcut: ui.opt_desktop,
                        autostart: ui.opt_autostart,
                        launch: ui.opt_launch,
                    };
                    match install(&opts, ui.lang) {
                        Ok(()) => {
                            message_box(
                                Some(hwnd),
                                ui.lang.t(
                                    "安装完成！Wandlet 会常驻后台，在输入框停顿后自动显示魔法棒。\n可在开始菜单或右下角系统托盘中打开设置。",
                                    "Installation complete! Wandlet runs in the background and shows a magic wand when you pause typing.\nOpen Settings from the Start menu or the tray icon.",
                                ),
                                ui.lang.t("安装完成", "Setup complete"),
                                MB_OK | MB_ICONINFORMATION,
                            );
                            unsafe {
                                let _ = DestroyWindow(hwnd);
                            }
                        }
                        Err(e) => {
                            ui.installing = false;
                            message_box(
                                Some(hwnd),
                                &format!("{}\n\n{e}", ui.lang.t("安装失败：", "Installation failed:")),
                                APP_NAME,
                                MB_OK | MB_ICONERROR,
                            );
                        }
                    }
                }
                ID_CANCEL => unsafe {
                    let _ = DestroyWindow(hwnd);
                },
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run_gui(lang: Lang, initial: Options) {
    // SAFETY: Standard Win32 window creation and message pump.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("Wandlet_FluentSetupWindow");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (wa, dpi) = monitor_work_area_and_dpi_at_cursor();
        let sc = |v: i32| sc_px(v, dpi);
        let pal = Palette::system();
        let icon = create_wand_hicon(48);

        let w = sc(572);
        let h = sc(390);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut wr = RECT { left: 0, top: 0, right: w, bottom: h };
        let _ = AdjustWindowRectEx(&mut wr, style, false, WS_EX_CONTROLPARENT);
        let (ww, wh) = (wr.right - wr.left, wr.bottom - wr.top);
        let pos_x = wa.left + ((wa.right - wa.left - ww) / 2).max(0);
        let pos_y = wa.top + ((wa.bottom - wa.top - wh) / 2).max(0);

        let pad = sc(24);
        let card_w = w - pad * 2;
        let input_card = RECT { left: pad, top: sc(76), right: pad + card_w, bottom: sc(154) };
        let options_card = RECT { left: pad, top: sc(168), right: pad + card_w, bottom: sc(318) };

        let ui_ptr = Box::into_raw(Box::new(SetupUi {
            lang,
            pal,
            dpi,
            icon,
            font_title: make_font(dpi, 18, true),
            font_bold: make_font(dpi, 13, true),
            font_body: make_font(dpi, 13, false),
            font_small: make_font(dpi, 11, false),
            brush_input: CreateSolidBrush(pal.input_bg),
            opt_desktop: initial.desktop_shortcut,
            opt_autostart: initial.autostart,
            opt_launch: initial.launch,
            installing: false,
            edit_dir: HWND::default(),
            btn_browse: HWND::default(),
            btn_lang: HWND::default(),
            sw_desktop: HWND::default(),
            sw_autostart: HWND::default(),
            sw_launch: HWND::default(),
            btn_cancel: HWND::default(),
            btn_install: HWND::default(),
            input_card,
            options_card,
        }));

        let title = wide(lang.t("Wandlet 安装程序", "Wandlet Setup"));
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class,
            PCWSTR(title.as_ptr()),
            style,
            pos_x,
            pos_y,
            ww,
            wh,
            None,
            None,
            Some(hinst.into()),
            Some(ui_ptr.cast()),
        )
        .expect("create setup window");

        let dark_val = i32::from(pal.is_dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_val as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        if !icon.is_invalid() {
            let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(icon.0 as isize)));
            let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(icon.0 as isize)));
        }

        let ui = &mut *ui_ptr;
        let make_btn = |id: usize, text: &str, x: i32, y: i32, bw: i32, bh: i32| -> HWND {
            let wt = wide(text);
            let b = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                PCWSTR(wt.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_OWNERDRAW as u32),
                x,
                y,
                bw,
                bh,
                Some(hwnd),
                Some(HMENU(id as *mut c_void)),
                Some(hinst.into()),
                None,
            )
            .unwrap_or_default();
            install_hover(b);
            b
        };

        ui.btn_lang = make_btn(ID_LANG_TOGGLE, if lang.zh { "切换 EN" } else { "Switch 中文" }, w - pad - sc(78), sc(24), sc(78), sc(28));

        let browse_w = sc(84);
        let ed_x = input_card.left + sc(16);
        let ed_y = input_card.top + sc(41);
        let ed_w = card_w - sc(32) - browse_w - sc(10);
        let ed_wt = wide(&initial.dir.to_string_lossy());
        ui.edit_dir = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR(ed_wt.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32),
            ed_x,
            ed_y,
            ed_w,
            sc(22),
            Some(hwnd),
            Some(HMENU(ID_DIR as *mut c_void)),
            Some(hinst.into()),
            None,
        )
        .unwrap_or_default();
        let _ = SendMessageW(ui.edit_dir, WM_SETFONT, Some(WPARAM(ui.font_body.0 as usize)), Some(LPARAM(1)));
        let _ = SendMessageW(ui.edit_dir, EM_SETMARGINS, Some(WPARAM(3)), Some(LPARAM(((sc(6) << 16) | sc(6)) as isize)));
        ui.btn_browse = make_btn(
            ID_BROWSE,
            lang.t("浏览…", "Browse…"),
            ed_x + ed_w + sc(10),
            input_card.top + sc(36),
            browse_w,
            sc(30),
        );

        let sw_x = options_card.left + sc(10);
        let sw_w = card_w - sc(20);
        let sw_h = sc(34);
        ui.sw_desktop = make_btn(ID_SW_DESKTOP, lang.t("创建桌面快捷方式", "Create a desktop shortcut"), sw_x, options_card.top + sc(34), sw_w, sw_h);
        ui.sw_autostart = make_btn(ID_SW_AUTOSTART, lang.t("开机自动启动（推荐）", "Start with Windows (recommended)"), sw_x, options_card.top + sc(70), sw_w, sw_h);
        ui.sw_launch = make_btn(ID_SW_LAUNCH, lang.t("安装完成后立即运行", "Launch Wandlet after installation"), sw_x, options_card.top + sc(106), sw_w, sw_h);

        let foot_y = h - sc(44);
        ui.btn_install = make_btn(ID_INSTALL, lang.t("立即安装", "Install"), w - pad - sc(108), foot_y, sc(108), sc(32));
        ui.btn_cancel = make_btn(ID_CANCEL, lang.t("取消", "Cancel"), w - pad - sc(108) - sc(10) - sc(82), foot_y, sc(82), sc(32));

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(ui_ptr));
    }
}

fn open_url(url: &str) {
    let u = wide(url);
    // SAFETY: Valid NUL-terminated buffer.
    unsafe {
        let _ = ShellExecuteW(None, w!("open"), PCWSTR(u.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

fn main() {
    // SAFETY: Initialise COM on main thread for IShellLink / SHBrowseForFolderW.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let lang = Lang::detect();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a.eq_ignore_ascii_case(flag));
    let silent = has("/S") || has("--silent");

    let is_uninstaller = has("--uninstall")
        || has("/uninstall")
        || std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
            .is_some_and(|n| n.starts_with("uninstall"));
    if is_uninstaller {
        run_uninstall(silent, lang);
        return;
    }
    if has("--github") {
        open_url(GITHUB_URL);
        return;
    }

    let mut dir = existing_install_dir().unwrap_or_else(default_install_dir);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a.eq_ignore_ascii_case("--dir")
            && let Some(v) = it.next()
        {
            dir = PathBuf::from(v);
        } else if let Some(v) = a.strip_prefix("/D=") {
            dir = PathBuf::from(v);
        }
    }
    let opts = Options {
        dir,
        desktop_shortcut: has("--desktop"),
        autostart: !has("--no-autostart"),
        launch: !has("--no-launch"),
    };

    if silent {
        if let Err(e) = install(&opts, lang) {
            message_box(None, &e, APP_NAME, MB_OK | MB_ICONERROR);
            std::process::exit(1);
        }
        return;
    }
    run_gui(lang, opts);
}
