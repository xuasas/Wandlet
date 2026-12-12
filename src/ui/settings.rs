use std::path::PathBuf;
use std::ptr;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, HBRUSH, HFONT, HPEN,
    InvalidateRect, PAINTSTRUCT, PS_SOLID, RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW,
    RedrawWindow, RoundRect, SRCCOPY, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_SETPASSWORDCHAR, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
    InitCommonControlsEx, ODS_SELECTED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BS_OWNERDRAW, CreatePopupMenu, CreateWindowExW, DI_NORMAL, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DrawIconEx, ES_AUTOHSCROLL, ES_MULTILINE,
    ES_WANTRETURN, GWLP_USERDATA, GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, HICON, HMENU, ICON_BIG, ICON_SMALL, IDC_ARROW, IDYES,
    LoadCursorW, MB_ICONWARNING, MB_OK, MB_YESNO, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, MessageBoxW, PostMessageW, RegisterClassExW, SW_HIDE, SW_SHOW,
    SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenuEx,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_DPICHANGED, WM_DRAWITEM, WM_ERASEBKGND, WM_KEYDOWN,
    WM_NCCREATE, WM_PAINT, WM_SETFONT, WM_SETICON, WM_SIZE, WNDCLASSEXW, WS_CAPTION, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_CONTROLPARENT, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, w};

use crate::config::{
    self, ApiConfig, AppConfig, FilterMode, LanguageMode, PromptTemplate, ThemeMode, WandPosition,
};
use crate::error::{Result, WandletError};
use crate::i18n::{self, Lang};
use crate::state::{PixelRect, scale_px};
use crate::ui::{
    ThemePalette, apply_dwm_styling, create_ui_font, create_wand_hicon, install_hover_subclass,
    is_control_hovered, set_edit_horizontal_margins,
};
use crate::usage::{self, UsageStore};
use crate::win_util;

pub const WM_APP_SETTINGS_SAVED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 40;
pub const WM_APP_SETTINGS_CLOSED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 41;
pub const WM_APP_SETTINGS_TEST_CONN: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 42;
pub const WM_APP_SETTINGS_OPEN_FILE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 43;
pub const WM_APP_SETTINGS_FETCH_MODELS: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 44;
pub const WM_APP_SETTINGS_CLEAR_USAGE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 46;
pub const WM_APP_SETTINGS_OPEN_GITHUB: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 47;

const ID_TAB_API: usize = 200;
const ID_TAB_TRIGGER: usize = 201;
const ID_TAB_CONTEXT: usize = 202;
const ID_TAB_FILTER: usize = 203;
const ID_TAB_TEMPLATES: usize = 204;
const ID_TAB_USAGE: usize = 205;

const ID_BTN_PRESET_OPENAI: usize = 210;
const ID_BTN_PRESET_DEEPSEEK: usize = 211;
const ID_BTN_PRESET_QWEN: usize = 212;
const ID_BTN_PRESET_OLLAMA: usize = 213;
const ID_EDIT_BASE_URL: usize = 214;
const ID_EDIT_API_KEY: usize = 215;
const ID_BTN_TOGGLE_KEY: usize = 216;
const ID_EDIT_MODEL: usize = 217;
const ID_EDIT_TEMP: usize = 218;
const ID_EDIT_TIMEOUT: usize = 219;
const ID_BTN_TEST_CONN: usize = 220;
const ID_BTN_FETCH_MODELS: usize = 221;
const ID_BTN_PICK_MODEL: usize = 222;

const ID_SW_ENABLED: usize = 230;
const ID_SW_DELIMITER: usize = 231;
const ID_EDIT_DEBOUNCE: usize = 232;
const ID_EDIT_MIN_CHARS: usize = 233;
const ID_EDIT_HOTKEY: usize = 234;
const ID_SEG_WAND_BR: usize = 235;
const ID_SEG_WAND_TR: usize = 236;
const ID_SEG_THEME_SYS: usize = 237;
const ID_SEG_THEME_DARK: usize = 238;
const ID_SEG_THEME_LIGHT: usize = 239;

const ID_SEG_FILTER_WHITE: usize = 240;
const ID_SEG_FILTER_BLACK: usize = 241;
const ID_SEG_FILTER_ALL: usize = 242;
const ID_EDIT_FILTER_LIST: usize = 243;

const ID_SW_CTX_ENABLED: usize = 244;
const ID_SW_CTX_GIT: usize = 245;
const ID_SW_CTX_MEM: usize = 246;
const ID_EDIT_CTX_TURNS: usize = 247;
const ID_EDIT_CTX_PINNED: usize = 248;
const ID_BTN_CTX_BROWSE_PINNED: usize = 249;
const ID_EDIT_CTX_ROOTS: usize = 255;
const ID_BTN_CTX_ADD_ROOT: usize = 256;

const ID_BTN_TMPL_PICK: usize = 250;
const ID_BTN_TMPL_ADD: usize = 251;
const ID_BTN_TMPL_DEL: usize = 252;
const ID_EDIT_TMPL_NAME: usize = 253;
const ID_EDIT_TMPL_SYS: usize = 254;

const ID_BTN_OPEN_CONFIG: usize = 260;
const ID_BTN_CANCEL: usize = 261;
const ID_BTN_SAVE: usize = 262;
const ID_BTN_GITHUB_STAR: usize = 263;
const ID_BTN_LANG_QUICK: usize = 264;
const ID_SEG_LANG_AUTO: usize = 265;
const ID_SEG_LANG_ZH: usize = 266;
const ID_SEG_LANG_EN: usize = 267;

const ID_USAGE_VIEW_LOGS: usize = 270;
const ID_USAGE_VIEW_MODELS: usize = 271;
const ID_USAGE_VIEW_PROVIDERS: usize = 272;
const ID_BTN_USAGE_CLEAR: usize = 273;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Api = 0,
    Trigger = 1,
    Context = 2,
    Filter = 3,
    Templates = 4,
    Usage = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UsageView {
    Logs = 0,
    Models = 1,
    Providers = 2,
}

#[derive(Debug, Clone, Copy)]
struct CardBox {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

struct SettingsState {
    controller_hwnd: HWND,
    config_path: PathBuf,
    working_cfg: AppConfig,
    lang: Lang,
    usage_store: UsageStore,
    active_tab: SettingsTab,
    usage_view: UsageView,
    active_tmpl_idx: usize,
    last_filter_mode: FilterMode,
    show_api_key: bool,
    fetching_models: bool,
    fetched_models: Vec<String>,
    test_status: String,
    test_is_error: Option<bool>,
    dpi: u32,
    palette: ThemePalette,
    icon: HICON,
    font_metric: HFONT,
    font_title: HFONT,
    font_heading: HFONT,
    font_body: HFONT,
    font_bold: HFONT,
    font_small: HFONT,
    brush_bg: HBRUSH,
    brush_sidebar: HBRUSH,
    brush_surface: HBRUSH,
    brush_input: HBRUSH,

    // Sidebar & Header & Footer
    btn_tabs: [HWND; 6],
    btn_github_star: HWND,
    btn_open_config: HWND,
    btn_lang_quick: HWND,
    btn_cancel: HWND,
    btn_save: HWND,

    // Tab 0: API
    btn_preset_openai: HWND,
    btn_preset_deepseek: HWND,
    btn_preset_qwen: HWND,
    btn_preset_ollama: HWND,
    edit_base_url: HWND,
    edit_api_key: HWND,
    btn_toggle_key: HWND,
    edit_model: HWND,
    btn_fetch_models: HWND,
    btn_pick_model: HWND,
    edit_temp: HWND,
    edit_timeout: HWND,
    btn_test_conn: HWND,

    // Tab 1: Trigger & Appearance
    sw_enabled: HWND,
    sw_delimiter: HWND,
    edit_debounce: HWND,
    edit_min_chars: HWND,
    edit_hotkey: HWND,
    seg_wand_br: HWND,
    seg_wand_tr: HWND,
    seg_theme_sys: HWND,
    seg_theme_dark: HWND,
    seg_theme_light: HWND,
    seg_lang_auto: HWND,
    seg_lang_zh: HWND,
    seg_lang_en: HWND,

    // Tab 2: Context
    sw_ctx_enabled: HWND,
    sw_ctx_git: HWND,
    sw_ctx_mem: HWND,
    edit_ctx_turns: HWND,
    edit_ctx_pinned: HWND,
    btn_ctx_browse_pinned: HWND,
    edit_ctx_roots: HWND,
    btn_ctx_add_root: HWND,

    // Tab 3: Filter
    seg_filter_white: HWND,
    seg_filter_black: HWND,
    seg_filter_all: HWND,
    edit_filter_list: HWND,

    // Tab 4: Templates
    btn_tmpl_pick: HWND,
    btn_tmpl_add: HWND,
    btn_tmpl_del: HWND,
    edit_tmpl_name: HWND,
    edit_tmpl_sys: HWND,

    // Tab 5: Usage
    btn_usage_logs: HWND,
    btn_usage_models: HWND,
    btn_usage_providers: HWND,
    btn_usage_clear: HWND,

    // Cached card rects for double-buffered WM_PAINT
    paint_cards: Vec<CardBox>,
    status_rect: RECT,
}

impl SettingsState {
    fn rebuild_resources(&mut self, dpi: u32, theme: ThemeMode) {
        self.dpi = dpi.max(96);
        self.palette = ThemePalette::resolve(theme);

        unsafe {
            for f in [
                self.font_metric,
                self.font_title,
                self.font_heading,
                self.font_body,
                self.font_bold,
                self.font_small,
            ] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f.into());
                }
            }
            for b in [
                self.brush_bg,
                self.brush_sidebar,
                self.brush_surface,
                self.brush_input,
            ] {
                if !b.is_invalid() {
                    let _ = DeleteObject(b.into());
                }
            }
        }

        self.font_metric = create_ui_font(self.dpi, 21, true);
        self.font_title = create_ui_font(self.dpi, 17, true);
        self.font_heading = create_ui_font(self.dpi, 15, true);
        self.font_body = create_ui_font(self.dpi, 13, false);
        self.font_bold = create_ui_font(self.dpi, 13, true);
        self.font_small = create_ui_font(self.dpi, 11, false);
        self.brush_bg = unsafe { CreateSolidBrush(self.palette.bg) };
        self.brush_sidebar = unsafe { CreateSolidBrush(self.palette.sidebar_bg) };
        self.brush_surface = unsafe { CreateSolidBrush(self.palette.surface) };
        self.brush_input = unsafe { CreateSolidBrush(self.palette.input_bg) };
    }

    fn all_edit_hwnds(&self) -> [HWND; 14] {
        [
            self.edit_base_url,
            self.edit_api_key,
            self.edit_model,
            self.edit_temp,
            self.edit_timeout,
            self.edit_debounce,
            self.edit_min_chars,
            self.edit_hotkey,
            self.edit_ctx_turns,
            self.edit_ctx_pinned,
            self.edit_ctx_roots,
            self.edit_filter_list,
            self.edit_tmpl_name,
            self.edit_tmpl_sys,
        ]
    }
}

impl Drop for SettingsState {
    fn drop(&mut self) {
        unsafe {
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
            for f in [
                self.font_metric,
                self.font_title,
                self.font_heading,
                self.font_body,
                self.font_bold,
                self.font_small,
            ] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f.into());
                }
            }
            for b in [
                self.brush_bg,
                self.brush_sidebar,
                self.brush_surface,
                self.brush_input,
            ] {
                if !b.is_invalid() {
                    let _ = DeleteObject(b.into());
                }
            }
        }
    }
}

/// On-demand modern Fluent Settings window created from tray/popup and destroyed when closed.
pub struct SettingsWindow {
    hwnd: HWND,
    state_ptr: *mut SettingsState,
}

impl SettingsWindow {
    pub fn create(
        controller_hwnd: HWND,
        config_path: PathBuf,
        cfg: AppConfig,
        usage_store: UsageStore,
    ) -> Result<Self> {
        static CC_INIT: std::sync::Once = std::sync::Once::new();
        CC_INIT.call_once(|| {
            let icc = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_STANDARD_CLASSES,
            };
            unsafe {
                let _ = InitCommonControlsEx(&icc);
            }
        });

        let hinstance = unsafe { GetModuleHandleW(None) }.map_err(|e| WandletError::Win32 {
            context: "GetModuleHandleW",
            source: e,
        })?;
        let class_name = w!("Wandlet_FluentSettingsWindow");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassExW(&wc);
        }

        let work = win_util::monitor_work_area_and_dpi(PixelRect::new(0, 0, 100, 100));
        let dpi = work.1;
        let w = scale_px(840, dpi).min(work.0.width() - scale_px(32, dpi));
        let h = scale_px(600, dpi).min(work.0.height() - scale_px(32, dpi));
        let x = work.0.left + (work.0.width() - w) / 2;
        let y = work.0.top + (work.0.height() - h) / 2;

        let active_tmpl_idx = cfg
            .templates
            .iter()
            .position(|t| t.id == cfg.ui.active_template)
            .unwrap_or(0);
        let last_filter_mode = cfg.filter.mode;
        let theme = cfg.ui.theme;
        let lang = i18n::resolve_lang(cfg.ui.language);

        let mut state = Box::new(SettingsState {
            controller_hwnd,
            config_path,
            working_cfg: cfg,
            lang,
            usage_store,
            active_tab: SettingsTab::Api,
            usage_view: UsageView::Logs,
            active_tmpl_idx,
            last_filter_mode,
            show_api_key: false,
            fetching_models: false,
            fetched_models: Vec::new(),
            test_status: i18n::tr(
                lang,
                "可留空 Key 并在环境变量设置 WANDLET_API_KEY / OPENAI_API_KEY",
                "Leave Key blank to use WANDLET_API_KEY / OPENAI_API_KEY env var",
            )
            .to_owned(),
            test_is_error: None,
            dpi,
            palette: ThemePalette::resolve(theme),
            icon: create_wand_hicon(32).unwrap_or_default(),
            font_metric: HFONT::default(),
            font_title: HFONT::default(),
            font_heading: HFONT::default(),
            font_body: HFONT::default(),
            font_bold: HFONT::default(),
            font_small: HFONT::default(),
            brush_bg: HBRUSH::default(),
            brush_sidebar: HBRUSH::default(),
            brush_surface: HBRUSH::default(),
            brush_input: HBRUSH::default(),
            btn_tabs: [HWND::default(); 6],
            btn_github_star: HWND::default(),
            btn_open_config: HWND::default(),
            btn_lang_quick: HWND::default(),
            btn_cancel: HWND::default(),
            btn_save: HWND::default(),
            btn_preset_openai: HWND::default(),
            btn_preset_deepseek: HWND::default(),
            btn_preset_qwen: HWND::default(),
            btn_preset_ollama: HWND::default(),
            edit_base_url: HWND::default(),
            edit_api_key: HWND::default(),
            btn_toggle_key: HWND::default(),
            edit_model: HWND::default(),
            btn_fetch_models: HWND::default(),
            btn_pick_model: HWND::default(),
            edit_temp: HWND::default(),
            edit_timeout: HWND::default(),
            btn_test_conn: HWND::default(),
            sw_enabled: HWND::default(),
            sw_delimiter: HWND::default(),
            edit_debounce: HWND::default(),
            edit_min_chars: HWND::default(),
            edit_hotkey: HWND::default(),
            seg_wand_br: HWND::default(),
            seg_wand_tr: HWND::default(),
            seg_theme_sys: HWND::default(),
            seg_theme_dark: HWND::default(),
            seg_theme_light: HWND::default(),
            seg_lang_auto: HWND::default(),
            seg_lang_zh: HWND::default(),
            seg_lang_en: HWND::default(),
            sw_ctx_enabled: HWND::default(),
            sw_ctx_git: HWND::default(),
            sw_ctx_mem: HWND::default(),
            edit_ctx_turns: HWND::default(),
            edit_ctx_pinned: HWND::default(),
            btn_ctx_browse_pinned: HWND::default(),
            edit_ctx_roots: HWND::default(),
            btn_ctx_add_root: HWND::default(),
            seg_filter_white: HWND::default(),
            seg_filter_black: HWND::default(),
            seg_filter_all: HWND::default(),
            edit_filter_list: HWND::default(),
            btn_tmpl_pick: HWND::default(),
            btn_tmpl_add: HWND::default(),
            btn_tmpl_del: HWND::default(),
            edit_tmpl_name: HWND::default(),
            edit_tmpl_sys: HWND::default(),
            btn_usage_logs: HWND::default(),
            btn_usage_models: HWND::default(),
            btn_usage_providers: HWND::default(),
            btn_usage_clear: HWND::default(),
            paint_cards: Vec::new(),
            status_rect: RECT::default(),
        });
        state.rebuild_resources(dpi, theme);
        let dark = state.palette.is_dark;
        let icon = state.icon;
        let state_ptr = Box::into_raw(state);

        let title_w = win_util::to_wide_null(i18n::tr(lang, "Wandlet 设置", "Wandlet Settings"));
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_CONTROLPARENT,
                class_name,
                PCWSTR(title_w.as_ptr()),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(hinstance.into()),
                Some(state_ptr.cast()),
            )
        }
        .map_err(|e| {
            unsafe {
                drop(Box::from_raw(state_ptr));
            }
            WandletError::Win32 {
                context: "CreateWindowExW(SettingsWindow)",
                source: e,
            }
        })?;

        apply_dwm_styling(hwnd, dark, true);
        if !icon.is_invalid() {
            unsafe {
                let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(icon.0 as isize)));
                let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }

        build_controls(hwnd, unsafe { &mut *state_ptr }, hinstance.into());
        layout_settings_controls(hwnd, unsafe { &mut *state_ptr });

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }

        Ok(Self { hwnd, state_ptr })
    }

    pub fn focus(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn set_test_status(&self, text: &str) {
        let state = unsafe { &mut *self.state_ptr };
        state.test_status = text.to_owned();
        state.test_is_error = Some(text.starts_with("测试失败"));
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), Some(&state.status_rect), false);
        }
    }

    pub fn set_models_result(&self, res: std::result::Result<Vec<String>, String>) {
        let state = unsafe { &mut *self.state_ptr };
        state.fetching_models = false;
        unsafe {
            let _ = EnableWindow(state.btn_fetch_models, true);
        }
        match res {
            Ok(models) => {
                let count = models.len();
                state.fetched_models = models;
                let pick_txt = match state.lang {
                    Lang::Zh => format!("选择 ({count}) ▾"),
                    Lang::En => format!("Pick ({count}) ▾"),
                };
                let pick_w = win_util::to_wide_null(&pick_txt);
                unsafe {
                    let _ = SetWindowTextW(state.btn_pick_model, PCWSTR(pick_w.as_ptr()));
                    let _ = InvalidateRect(Some(state.btn_pick_model), None, false);
                }
                state.test_status = match state.lang {
                    Lang::Zh => format!("已获取 {count} 个可用模型：点击「选择」快速选用，也可在输入框输入关键词过滤或直接手动填写。"),
                    Lang::En => format!("Fetched {count} models: click Pick to select, or type a filter / custom model ID."),
                };
                state.test_is_error = Some(false);
                unsafe {
                    let _ = InvalidateRect(Some(self.hwnd), Some(&state.status_rect), false);
                }
                if state.active_tab == SettingsTab::Api && !state.fetched_models.is_empty() {
                    show_model_picker(self.hwnd, state);
                }
            }
            Err(err) => {
                state.test_status = match state.lang {
                    Lang::Zh => format!("获取模型列表失败：{err}（仍可直接手动输入模型名称）"),
                    Lang::En => format!("Failed to fetch models: {err} (manual input still works)"),
                };
                state.test_is_error = Some(true);
                unsafe {
                    let _ = InvalidateRect(Some(self.hwnd), Some(&state.status_rect), false);
                }
            }
        }
    }

    pub fn update_usage(&self, store: UsageStore) {
        let state = unsafe { &mut *self.state_ptr };
        state.usage_store = store;
        redraw_all(self.hwnd);
    }

    pub fn update_language(&self, mode: LanguageMode) {
        let state = unsafe { &mut *self.state_ptr };
        state.working_cfg.ui.language = mode;
        state.lang = i18n::resolve_lang(mode);
        apply_live_language(self.hwnd, state);
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        if !self.hwnd.is_invalid() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        if !self.state_ptr.is_null() {
            unsafe {
                drop(Box::from_raw(self.state_ptr));
            }
            self.state_ptr = ptr::null_mut();
        }
    }
}

fn build_controls(
    hwnd: HWND,
    s: &mut SettingsState,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) {
    let make_btn = |id: usize, text: &str| -> HWND {
        let wt = win_util::to_wide_null(text);
        let btn = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                PCWSTR(wt.as_ptr()),
                windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_OWNERDRAW as u32,
                ),
                0,
                0,
                10,
                10,
                Some(hwnd),
                Some(HMENU(id as *mut _)),
                Some(hinstance),
                None,
            )
            .unwrap_or_default()
        };
        install_hover_subclass(btn);
        btn
    };

    let make_edit = |id: usize, text: &str, multiline: bool| -> HWND {
        let win = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let wt = win_util::to_wide_null(&win);
        let extra = if multiline {
            WS_VSCROLL.0 | (ES_MULTILINE | ES_WANTRETURN) as u32
        } else {
            ES_AUTOHSCROLL as u32
        };
        let ed = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                PCWSTR(wt.as_ptr()),
                windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | extra,
                ),
                0,
                0,
                10,
                10,
                Some(hwnd),
                Some(HMENU(id as *mut _)),
                Some(hinstance),
                None,
            )
            .unwrap_or_default()
        };
        unsafe {
            let _ = SendMessageW(ed, WM_SETFONT, Some(WPARAM(s.font_body.0 as usize)), Some(LPARAM(1)));
        }
        set_edit_horizontal_margins(ed, scale_px(6, s.dpi) as u16);
        ed
    };

    // Sidebar tabs & Footer
    let lang = s.lang;
    s.btn_tabs = [
        make_btn(ID_TAB_API, i18n::tr(lang, "模型与接口", "Model & API")),
        make_btn(ID_TAB_TRIGGER, i18n::tr(lang, "触发与外观", "Trigger & UI")),
        make_btn(ID_TAB_CONTEXT, i18n::tr(lang, "上下文感知", "Context")),
        make_btn(ID_TAB_FILTER, i18n::tr(lang, "应用过滤", "App Filter")),
        make_btn(ID_TAB_TEMPLATES, i18n::tr(lang, "提示词模板", "Templates")),
        make_btn(ID_TAB_USAGE, i18n::tr(lang, "用量统计", "Usage")),
    ];
    s.btn_github_star = make_btn(ID_BTN_GITHUB_STAR, "GitHub");
    s.btn_open_config = make_btn(ID_BTN_OPEN_CONFIG, i18n::tr(lang, "打开 config.toml", "Open config.toml"));
    s.btn_lang_quick = make_btn(ID_BTN_LANG_QUICK, i18n::tr(lang, "切换 EN", "Switch 中文"));
    s.btn_cancel = make_btn(ID_BTN_CANCEL, i18n::tr(lang, "取消", "Cancel"));
    s.btn_save = make_btn(ID_BTN_SAVE, i18n::tr(lang, "保存并应用", "Save & Apply"));

    // Tab 0: API
    s.btn_preset_openai = make_btn(ID_BTN_PRESET_OPENAI, "OpenAI");
    s.btn_preset_deepseek = make_btn(ID_BTN_PRESET_DEEPSEEK, "DeepSeek");
    s.btn_preset_qwen = make_btn(ID_BTN_PRESET_QWEN, i18n::tr(lang, "通义千问", "Qwen"));
    s.btn_preset_ollama = make_btn(ID_BTN_PRESET_OLLAMA, "Ollama");
    s.edit_base_url = make_edit(ID_EDIT_BASE_URL, &s.working_cfg.api.base_url, false);
    s.edit_api_key = make_edit(ID_EDIT_API_KEY, &s.working_cfg.api.api_key, false);
    unsafe {
        let _ = SendMessageW(s.edit_api_key, EM_SETPASSWORDCHAR, Some(WPARAM('●' as usize)), Some(LPARAM(0)));
    }
    s.btn_toggle_key = make_btn(ID_BTN_TOGGLE_KEY, i18n::tr(lang, "显示", "Show"));
    s.edit_model = make_edit(ID_EDIT_MODEL, &s.working_cfg.api.model, false);
    s.btn_fetch_models = make_btn(ID_BTN_FETCH_MODELS, i18n::tr(lang, "获取模型列表", "Fetch Models"));
    s.btn_pick_model = make_btn(ID_BTN_PICK_MODEL, i18n::tr(lang, "选择 ▾", "Pick ▾"));
    s.edit_temp = make_edit(ID_EDIT_TEMP, &format!("{:.1}", s.working_cfg.api.temperature), false);
    s.edit_timeout = make_edit(ID_EDIT_TIMEOUT, &s.working_cfg.api.timeout_secs.to_string(), false);
    s.btn_test_conn = make_btn(ID_BTN_TEST_CONN, i18n::tr(lang, "测试连接", "Test Conn"));

    // Tab 1: Trigger & Appearance
    s.sw_enabled = make_btn(ID_SW_ENABLED, i18n::tr(lang, "启用后台自动感知", "Enable background auto-sense"));
    s.sw_delimiter = make_btn(
        ID_SW_DELIMITER,
        i18n::tr(lang, "仅在标点 / 空格 / 回车后触发", "Trigger only after punctuation / space / enter"),
    );
    s.edit_debounce = make_edit(ID_EDIT_DEBOUNCE, &s.working_cfg.trigger.debounce_ms.to_string(), false);
    s.edit_min_chars = make_edit(ID_EDIT_MIN_CHARS, &s.working_cfg.trigger.min_chars.to_string(), false);
    s.edit_hotkey = make_edit(ID_EDIT_HOTKEY, &s.working_cfg.trigger.hotkey, false);
    s.seg_wand_br = make_btn(ID_SEG_WAND_BR, i18n::tr(lang, "右下角", "Bottom-Right"));
    s.seg_wand_tr = make_btn(ID_SEG_WAND_TR, i18n::tr(lang, "右上角", "Top-Right"));
    s.seg_theme_sys = make_btn(ID_SEG_THEME_SYS, i18n::tr(lang, "跟随系统", "System"));
    s.seg_theme_dark = make_btn(ID_SEG_THEME_DARK, i18n::tr(lang, "深色模式", "Dark"));
    s.seg_theme_light = make_btn(ID_SEG_THEME_LIGHT, i18n::tr(lang, "浅色模式", "Light"));
    s.seg_lang_auto = make_btn(ID_SEG_LANG_AUTO, i18n::tr(lang, "跟随系统", "Auto"));
    s.seg_lang_zh = make_btn(ID_SEG_LANG_ZH, "简体中文");
    s.seg_lang_en = make_btn(ID_SEG_LANG_EN, "English");

    // Tab 2: Context
    s.sw_ctx_enabled = make_btn(
        ID_SW_CTX_ENABLED,
        i18n::tr(
            lang,
            "启用上下文感知（窗口 / 项目 / 会话记忆）",
            "Enable context awareness (app / project / session)",
        ),
    );
    s.sw_ctx_git = make_btn(
        ID_SW_CTX_GIT,
        i18n::tr(
            lang,
            "读取近期焦点文件（Git 状态 / 最近修改源码）",
            "Inspect recent focus files (Git status / recent edits)",
        ),
    );
    s.sw_ctx_mem = make_btn(
        ID_SW_CTX_MEM,
        i18n::tr(
            lang,
            "启用本地会话记忆（仅存内存，重启清空）",
            "Enable in-memory session turns (cleared on exit)",
        ),
    );
    s.edit_ctx_turns = make_edit(
        ID_EDIT_CTX_TURNS,
        &s.working_cfg.context.max_history_turns.to_string(),
        false,
    );
    s.edit_ctx_pinned = make_edit(ID_EDIT_CTX_PINNED, &s.working_cfg.context.pinned_project_dir, false);
    s.btn_ctx_browse_pinned = make_btn(ID_BTN_CTX_BROWSE_PINNED, i18n::tr(lang, "浏览...", "Browse..."));
    s.edit_ctx_roots = make_edit(
        ID_EDIT_CTX_ROOTS,
        &s.working_cfg.context.workspace_roots.join("\n"),
        true,
    );
    s.btn_ctx_add_root = make_btn(ID_BTN_CTX_ADD_ROOT, i18n::tr(lang, "+ 添加目录", "+ Add Folder"));

    // Tab 3: Filter
    s.seg_filter_white = make_btn(ID_SEG_FILTER_WHITE, i18n::tr(lang, "白名单模式", "Whitelist"));
    s.seg_filter_black = make_btn(ID_SEG_FILTER_BLACK, i18n::tr(lang, "黑名单模式", "Blacklist"));
    s.seg_filter_all = make_btn(ID_SEG_FILTER_ALL, i18n::tr(lang, "所有应用", "All Apps"));
    s.edit_filter_list = make_edit(ID_EDIT_FILTER_LIST, "", true);
    sync_filter_list_to_edit(s);

    // Tab 4: Templates
    s.btn_tmpl_pick = make_btn(ID_BTN_TMPL_PICK, i18n::tr(lang, "选择模板 ▾", "Template ▾"));
    s.btn_tmpl_add = make_btn(ID_BTN_TMPL_ADD, i18n::tr(lang, "+ 新建", "+ New"));
    s.btn_tmpl_del = make_btn(ID_BTN_TMPL_DEL, i18n::tr(lang, "删除", "Delete"));
    s.edit_tmpl_name = make_edit(ID_EDIT_TMPL_NAME, "", false);
    s.edit_tmpl_sys = make_edit(ID_EDIT_TMPL_SYS, "", true);
    refresh_template_controls(s);

    // Tab 5: Usage
    s.btn_usage_logs = make_btn(ID_USAGE_VIEW_LOGS, i18n::tr(lang, "请求日志", "Logs"));
    s.btn_usage_models = make_btn(ID_USAGE_VIEW_MODELS, i18n::tr(lang, "按模型", "Models"));
    s.btn_usage_providers = make_btn(ID_USAGE_VIEW_PROVIDERS, i18n::tr(lang, "按供应商", "Providers"));
    s.btn_usage_clear = make_btn(ID_BTN_USAGE_CLEAR, i18n::tr(lang, "清空统计", "Clear"));
}

fn layout_settings_controls(hwnd: HWND, s: &mut SettingsState) {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc).is_err() } {
        return;
    }
    let w = (rc.right - rc.left).max(400);
    let h = (rc.bottom - rc.top).max(360);
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);

    let sidebar_w = sc(196);
    let footer_h = sc(56);
    let pad = sc(24);
    let content_x = sidebar_w + pad;
    let content_w = (w - content_x - pad).max(200);

    // Sidebar controls
    let mut tab_y = sc(78);
    for btn in s.btn_tabs {
        unsafe {
            let _ = SetWindowPos(btn, None, sc(12), tab_y, sidebar_w - sc(24), sc(36), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
        tab_y += sc(42);
    }
    unsafe {
        let _ = SetWindowPos(
            s.btn_github_star,
            None,
            sc(14),
            h - sc(134),
            sidebar_w - sc(28),
            sc(52),
            SWP_NOZORDER,
        );
        let _ = ShowWindow(s.btn_github_star, SW_SHOW);
        let _ = SetWindowPos(
            s.btn_open_config,
            None,
            sc(14),
            h - sc(46),
            sidebar_w - sc(28),
            sc(30),
            SWP_NOZORDER,
        );
        let _ = ShowWindow(s.btn_open_config, SW_SHOW);
    }

    // Header quick language toggle & Footer buttons
    let lang_w = sc(86);
    let btn_y = h - (footer_h + sc(32)) / 2;
    let save_w = sc(112);
    let cancel_w = sc(76);
    unsafe {
        let _ = SetWindowPos(
            s.btn_lang_quick,
            None,
            w - pad - lang_w,
            sc(22),
            lang_w,
            sc(28),
            SWP_NOZORDER,
        );
        let _ = ShowWindow(s.btn_lang_quick, SW_SHOW);
        let _ = SetWindowPos(s.btn_save, None, w - pad - save_w, btn_y, save_w, sc(32), SWP_NOZORDER);
        let _ = SetWindowPos(
            s.btn_cancel,
            None,
            w - pad - save_w - sc(10) - cancel_w,
            btn_y,
            cancel_w,
            sc(32),
            SWP_NOZORDER,
        );
    }

    // Hide all tab-specific controls first
    let all_tab_ctrls = [
        s.btn_preset_openai,
        s.btn_preset_deepseek,
        s.btn_preset_qwen,
        s.btn_preset_ollama,
        s.edit_base_url,
        s.edit_api_key,
        s.btn_toggle_key,
        s.edit_model,
        s.btn_fetch_models,
        s.btn_pick_model,
        s.edit_temp,
        s.edit_timeout,
        s.btn_test_conn,
        s.sw_enabled,
        s.sw_delimiter,
        s.edit_debounce,
        s.edit_min_chars,
        s.edit_hotkey,
        s.seg_wand_br,
        s.seg_wand_tr,
        s.seg_theme_sys,
        s.seg_theme_dark,
        s.seg_theme_light,
        s.seg_lang_auto,
        s.seg_lang_zh,
        s.seg_lang_en,
        s.sw_ctx_enabled,
        s.sw_ctx_git,
        s.sw_ctx_mem,
        s.edit_ctx_turns,
        s.edit_ctx_pinned,
        s.btn_ctx_browse_pinned,
        s.edit_ctx_roots,
        s.btn_ctx_add_root,
        s.seg_filter_white,
        s.seg_filter_black,
        s.seg_filter_all,
        s.edit_filter_list,
        s.btn_tmpl_pick,
        s.btn_tmpl_add,
        s.btn_tmpl_del,
        s.edit_tmpl_name,
        s.edit_tmpl_sys,
        s.btn_usage_logs,
        s.btn_usage_models,
        s.btn_usage_providers,
        s.btn_usage_clear,
    ];
    for c in all_tab_ctrls {
        unsafe {
            let _ = ShowWindow(c, SW_HIDE);
        }
    }

    s.paint_cards.clear();
    s.status_rect = RECT::default();

    let place_single_edit = |ed: HWND, x: i32, y: i32, ew: i32, card_h: i32, cards: &mut Vec<CardBox>| {
        cards.push(CardBox {
            left: x,
            top: y,
            right: x + ew,
            bottom: y + card_h,
        });
        let inner_h = sc(20);
        let inner_y = y + (card_h - inner_h) / 2;
        unsafe {
            let _ = SetWindowPos(ed, None, x + sc(4), inner_y, (ew - sc(8)).max(30), inner_h, SWP_NOZORDER);
            let _ = ShowWindow(ed, SW_SHOW);
        }
    };

    let place_multi_edit = |ed: HWND, x: i32, y: i32, ew: i32, eh: i32, cards: &mut Vec<CardBox>| {
        cards.push(CardBox {
            left: x,
            top: y,
            right: x + ew,
            bottom: y + eh,
        });
        unsafe {
            let _ = SetWindowPos(
                ed,
                None,
                x + sc(6),
                y + sc(6),
                (ew - sc(12)).max(40),
                (eh - sc(12)).max(40),
                SWP_NOZORDER,
            );
            let _ = ShowWindow(ed, SW_SHOW);
        }
    };

    let card_h = sc(34);
    let body_top = sc(82);

    match s.active_tab {
        SettingsTab::Api => {
            // Presets row
            let pw = sc(82);
            let pgap = sc(8);
            let py = body_top;
            for (i, btn) in [
                s.btn_preset_openai,
                s.btn_preset_deepseek,
                s.btn_preset_qwen,
                s.btn_preset_ollama,
            ]
            .into_iter()
            .enumerate()
            {
                let px = content_x + sc(86) + (i as i32) * (pw + pgap);
                unsafe {
                    let _ = SetWindowPos(btn, None, px, py, pw, sc(30), SWP_NOZORDER);
                    let _ = ShowWindow(btn, SW_SHOW);
                }
            }

            // Base URL
            let y1 = py + sc(62);
            place_single_edit(s.edit_base_url, content_x, y1, content_w, card_h, &mut s.paint_cards);

            // API Key + Show/Hide
            let y2 = y1 + sc(64);
            let toggle_w = sc(60);
            let key_w = (content_w - toggle_w - sc(8)).max(120);
            place_single_edit(s.edit_api_key, content_x, y2, key_w, card_h, &mut s.paint_cards);
            unsafe {
                let _ = SetWindowPos(
                    s.btn_toggle_key,
                    None,
                    content_x + key_w + sc(8),
                    y2 + sc(1),
                    toggle_w,
                    card_h - sc(2),
                    SWP_NOZORDER,
                );
                let _ = ShowWindow(s.btn_toggle_key, SW_SHOW);
            }

            // Model + Fetch Models + Pick Model
            let y3 = y2 + sc(64);
            let gap = sc(8);
            let fetch_w = sc(106);
            let pick_w = sc(86);
            let model_w = (content_w - fetch_w - pick_w - gap * 2).max(140);
            place_single_edit(s.edit_model, content_x, y3, model_w, card_h, &mut s.paint_cards);
            unsafe {
                let _ = SetWindowPos(
                    s.btn_fetch_models,
                    None,
                    content_x + model_w + gap,
                    y3 + sc(1),
                    fetch_w,
                    card_h - sc(2),
                    SWP_NOZORDER,
                );
                let _ = ShowWindow(s.btn_fetch_models, SW_SHOW);
                let _ = SetWindowPos(
                    s.btn_pick_model,
                    None,
                    content_x + model_w + gap + fetch_w + gap,
                    y3 + sc(1),
                    pick_w,
                    card_h - sc(2),
                    SWP_NOZORDER,
                );
                let _ = ShowWindow(s.btn_pick_model, SW_SHOW);
            }

            // Temperature + Timeout + Test connection
            let y4 = y3 + sc(64);
            let gap2 = sc(12);
            let temp_w = sc(108);
            let timeout_w = sc(116);
            let test_w = sc(110);
            place_single_edit(s.edit_temp, content_x, y4, temp_w, card_h, &mut s.paint_cards);
            place_single_edit(
                s.edit_timeout,
                content_x + temp_w + gap2,
                y4,
                timeout_w,
                card_h,
                &mut s.paint_cards,
            );
            unsafe {
                let _ = SetWindowPos(
                    s.btn_test_conn,
                    None,
                    content_x + temp_w + gap2 + timeout_w + gap2,
                    y4 + sc(1),
                    test_w,
                    card_h - sc(2),
                    SWP_NOZORDER,
                );
                let _ = ShowWindow(s.btn_test_conn, SW_SHOW);
            }

            s.status_rect = RECT {
                left: content_x,
                top: y4 + card_h + sc(14),
                right: content_x + content_w,
                bottom: h - footer_h - sc(12),
            };
        }
        SettingsTab::Trigger => {
            let sw_h = sc(38);
            unsafe {
                let _ = SetWindowPos(s.sw_enabled, None, content_x, body_top, content_w, sw_h, SWP_NOZORDER);
                let _ = ShowWindow(s.sw_enabled, SW_SHOW);
                let _ = SetWindowPos(
                    s.sw_delimiter,
                    None,
                    content_x,
                    body_top + sw_h + sc(8),
                    content_w,
                    sw_h,
                    SWP_NOZORDER,
                );
                let _ = ShowWindow(s.sw_delimiter, SW_SHOW);
            }

            let y_inputs = body_top + sw_h * 2 + sc(44);
            let gap = sc(12);
            let col_w = (content_w - gap * 2) / 3;
            place_single_edit(s.edit_debounce, content_x, y_inputs, col_w, card_h, &mut s.paint_cards);
            place_single_edit(
                s.edit_min_chars,
                content_x + col_w + gap,
                y_inputs,
                col_w,
                card_h,
                &mut s.paint_cards,
            );
            place_single_edit(
                s.edit_hotkey,
                content_x + (col_w + gap) * 2,
                y_inputs,
                col_w,
                card_h,
                &mut s.paint_cards,
            );

            // Wand Position segmented control
            let y_pos = y_inputs + sc(66);
            let seg2_w = sc(106);
            for (i, btn) in [s.seg_wand_br, s.seg_wand_tr].into_iter().enumerate() {
                unsafe {
                    let _ = SetWindowPos(
                        btn,
                        None,
                        content_x + (i as i32) * (seg2_w + sc(8)),
                        y_pos,
                        seg2_w,
                        sc(32),
                        SWP_NOZORDER,
                    );
                    let _ = ShowWindow(btn, SW_SHOW);
                }
            }

            // Theme segmented control
            let y_theme = y_pos + sc(66);
            let seg3_w = sc(106);
            for (i, btn) in [s.seg_theme_sys, s.seg_theme_dark, s.seg_theme_light]
                .into_iter()
                .enumerate()
            {
                unsafe {
                    let _ = SetWindowPos(
                        btn,
                        None,
                        content_x + (i as i32) * (seg3_w + sc(8)),
                        y_theme,
                        seg3_w,
                        sc(32),
                        SWP_NOZORDER,
                    );
                    let _ = ShowWindow(btn, SW_SHOW);
                }
            }

            // Interface Language segmented control
            let y_lang = y_theme + sc(66);
            for (i, btn) in [s.seg_lang_auto, s.seg_lang_zh, s.seg_lang_en]
                .into_iter()
                .enumerate()
            {
                unsafe {
                    let _ = SetWindowPos(
                        btn,
                        None,
                        content_x + (i as i32) * (seg3_w + sc(8)),
                        y_lang,
                        seg3_w,
                        sc(32),
                        SWP_NOZORDER,
                    );
                    let _ = ShowWindow(btn, SW_SHOW);
                }
            }
        }
        SettingsTab::Context => {
            let sw_h = sc(34);
            unsafe {
                let _ = SetWindowPos(s.sw_ctx_enabled, None, content_x, body_top, content_w, sw_h, SWP_NOZORDER);
                let _ = ShowWindow(s.sw_ctx_enabled, SW_SHOW);
                let _ = SetWindowPos(s.sw_ctx_git, None, content_x, body_top + sw_h + sc(6), content_w, sw_h, SWP_NOZORDER);
                let _ = ShowWindow(s.sw_ctx_git, SW_SHOW);
                let _ = SetWindowPos(s.sw_ctx_mem, None, content_x, body_top + (sw_h + sc(6)) * 2, content_w, sw_h, SWP_NOZORDER);
                let _ = ShowWindow(s.sw_ctx_mem, SW_SHOW);
            }

            let y_row = body_top + (sw_h + sc(6)) * 3 + sc(26);
            let gap = sc(10);
            let turns_w = sc(92);
            let browse_w = sc(74);
            let pinned_w = (content_w - turns_w - browse_w - gap * 2).max(150);
            place_single_edit(s.edit_ctx_turns, content_x, y_row, turns_w, card_h, &mut s.paint_cards);
            place_single_edit(
                s.edit_ctx_pinned,
                content_x + turns_w + gap,
                y_row,
                pinned_w,
                card_h,
                &mut s.paint_cards,
            );
            unsafe {
                let _ = SetWindowPos(
                    s.btn_ctx_browse_pinned,
                    None,
                    content_x + turns_w + gap + pinned_w + gap,
                    y_row + sc(1),
                    browse_w,
                    card_h - sc(2),
                    SWP_NOZORDER,
                );
                let _ = ShowWindow(s.btn_ctx_browse_pinned, SW_SHOW);
            }

            let y_roots = y_row + sc(66);
            let roots_h = (h - footer_h - sc(18) - y_roots).max(96);
            let add_w = sc(92);
            unsafe {
                let _ = SetWindowPos(
                    s.btn_ctx_add_root,
                    None,
                    content_x + content_w - add_w,
                    y_roots - sc(30),
                    add_w,
                    sc(24),
                    SWP_NOZORDER,
                );
                let _ = ShowWindow(s.btn_ctx_add_root, SW_SHOW);
            }
            place_multi_edit(s.edit_ctx_roots, content_x, y_roots, content_w, roots_h, &mut s.paint_cards);
        }
        SettingsTab::Filter => {
            let seg_w = ((content_w - sc(16)) / 3).min(sc(150));
            for (i, btn) in [s.seg_filter_white, s.seg_filter_black, s.seg_filter_all]
                .into_iter()
                .enumerate()
            {
                unsafe {
                    let _ = SetWindowPos(
                        btn,
                        None,
                        content_x + (i as i32) * (seg_w + sc(8)),
                        body_top,
                        seg_w,
                        sc(32),
                        SWP_NOZORDER,
                    );
                    let _ = ShowWindow(btn, SW_SHOW);
                }
            }

            let y_list = body_top + sc(64);
            let list_h = (h - footer_h - sc(18) - y_list).max(120);
            place_multi_edit(s.edit_filter_list, content_x, y_list, content_w, list_h, &mut s.paint_cards);
        }
        SettingsTab::Templates => {
            let add_w = sc(76);
            let del_w = sc(68);
            let pick_w = (content_w - add_w - del_w - sc(16)).max(150);
            unsafe {
                let _ = SetWindowPos(s.btn_tmpl_pick, None, content_x, body_top, pick_w, sc(32), SWP_NOZORDER);
                let _ = SetWindowPos(
                    s.btn_tmpl_add,
                    None,
                    content_x + pick_w + sc(8),
                    body_top,
                    add_w,
                    sc(32),
                    SWP_NOZORDER,
                );
                let _ = SetWindowPos(
                    s.btn_tmpl_del,
                    None,
                    content_x + pick_w + add_w + sc(16),
                    body_top,
                    del_w,
                    sc(32),
                    SWP_NOZORDER,
                );
                let _ = ShowWindow(s.btn_tmpl_pick, SW_SHOW);
                let _ = ShowWindow(s.btn_tmpl_add, SW_SHOW);
                let _ = ShowWindow(s.btn_tmpl_del, SW_SHOW);
            }

            let y_name = body_top + sc(62);
            place_single_edit(s.edit_tmpl_name, content_x, y_name, content_w, card_h, &mut s.paint_cards);

            let y_sys = y_name + sc(62);
            let sys_h = (h - footer_h - sc(18) - y_sys).max(120);
            place_multi_edit(s.edit_tmpl_sys, content_x, y_sys, content_w, sys_h, &mut s.paint_cards);
        }
        SettingsTab::Usage => {
            let view_w = sc(88);
            let clear_w = sc(88);
            let gap = sc(8);
            for (i, btn) in [s.btn_usage_logs, s.btn_usage_models, s.btn_usage_providers]
                .into_iter()
                .enumerate()
            {
                unsafe {
                    let _ = SetWindowPos(
                        btn,
                        None,
                        content_x + (i as i32) * (view_w + gap),
                        body_top,
                        view_w,
                        sc(30),
                        SWP_NOZORDER,
                    );
                    let _ = ShowWindow(btn, SW_SHOW);
                }
            }
            unsafe {
                let _ = SetWindowPos(
                    s.btn_usage_clear,
                    None,
                    content_x + content_w - clear_w,
                    body_top,
                    clear_w,
                    sc(30),
                    SWP_NOZORDER,
                );
                let _ = ShowWindow(s.btn_usage_clear, SW_SHOW);
            }
        }
    }
}

fn read_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 2];
    let read = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if read <= 0 {
        return String::new();
    }
    win_util::from_wide_slice(&buf[..read as usize]).replace("\r\n", "\n")
}

fn write_text(hwnd: HWND, text: &str) {
    let win = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let wide = win_util::to_wide_null(&win);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

fn sync_filter_list_to_edit(s: &SettingsState) {
    let list = match s.last_filter_mode {
        FilterMode::Whitelist => &s.working_cfg.filter.whitelist,
        FilterMode::Blacklist => &s.working_cfg.filter.blacklist,
        FilterMode::All => &Vec::new(),
    };
    write_text(s.edit_filter_list, &list.join("\n"));
    let enabled = s.last_filter_mode != FilterMode::All;
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(s.edit_filter_list, enabled);
    }
}

fn save_edit_to_filter_list(s: &mut SettingsState) {
    if s.last_filter_mode == FilterMode::All {
        return;
    }
    let items: Vec<String> = read_text(s.edit_filter_list)
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    match s.last_filter_mode {
        FilterMode::Whitelist => s.working_cfg.filter.whitelist = items,
        FilterMode::Blacklist => s.working_cfg.filter.blacklist = items,
        FilterMode::All => {}
    }
}

fn refresh_template_controls(s: &mut SettingsState) {
    if s.active_tmpl_idx >= s.working_cfg.templates.len() {
        s.active_tmpl_idx = 0;
    }
    if let Some(t) = s.working_cfg.templates.get(s.active_tmpl_idx) {
        let disp_name = i18n::display_template_name(s.lang, &t.id, &t.name);
        let label = match s.lang {
            Lang::Zh => format!("当前模板: {disp_name}  ▾"),
            Lang::En => format!("Template: {disp_name}  ▾"),
        };
        let pick_label = win_util::to_wide_null(&label);
        unsafe {
            let _ = SetWindowTextW(s.btn_tmpl_pick, PCWSTR(pick_label.as_ptr()));
            let _ = InvalidateRect(Some(s.btn_tmpl_pick), None, false);
        }
        write_text(s.edit_tmpl_name, &t.name);
        write_text(s.edit_tmpl_sys, &t.system_prompt);
    }
}

fn save_current_template_edits(s: &mut SettingsState) {
    if let Some(t) = s.working_cfg.templates.get_mut(s.active_tmpl_idx) {
        let name = read_text(s.edit_tmpl_name).trim().to_owned();
        if !name.is_empty() {
            t.name = name;
        }
        t.system_prompt = read_text(s.edit_tmpl_sys);
    }
}

fn collect_api_config(s: &SettingsState) -> ApiConfig {
    ApiConfig {
        base_url: read_text(s.edit_base_url).trim().to_owned(),
        api_key: read_text(s.edit_api_key).trim().to_owned(),
        model: read_text(s.edit_model).trim().to_owned(),
        temperature: read_text(s.edit_temp)
            .trim()
            .parse::<f32>()
            .unwrap_or(s.working_cfg.api.temperature)
            .clamp(0.0, 2.0),
        timeout_secs: read_text(s.edit_timeout)
            .trim()
            .parse::<u64>()
            .unwrap_or(s.working_cfg.api.timeout_secs)
            .clamp(5, 300),
    }
}

fn collect_and_save_all(s: &mut SettingsState) -> std::result::Result<(), String> {
    save_edit_to_filter_list(s);
    save_current_template_edits(s);

    let hotkey = read_text(s.edit_hotkey).trim().to_owned();
    if let Err(e) = config::parse_hotkey(&hotkey) {
        return Err(match s.lang {
            Lang::Zh => format!("全局热键无效：{e}"),
            Lang::En => format!("Invalid global hotkey: {e}"),
        });
    }

    s.working_cfg.api = collect_api_config(s);
    s.working_cfg.trigger.debounce_ms = read_text(s.edit_debounce)
        .trim()
        .parse::<u64>()
        .unwrap_or(s.working_cfg.trigger.debounce_ms);
    s.working_cfg.trigger.min_chars = read_text(s.edit_min_chars)
        .trim()
        .parse::<usize>()
        .unwrap_or(s.working_cfg.trigger.min_chars);
    s.working_cfg.trigger.hotkey = hotkey;

    s.working_cfg.context.max_history_turns = read_text(s.edit_ctx_turns)
        .trim()
        .parse::<usize>()
        .unwrap_or(s.working_cfg.context.max_history_turns);
    s.working_cfg.context.pinned_project_dir = read_text(s.edit_ctx_pinned).trim().to_owned();
    s.working_cfg.context.workspace_roots = read_text(s.edit_ctx_roots)
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();

    if let Some(t) = s.working_cfg.templates.get(s.active_tmpl_idx) {
        s.working_cfg.ui.active_template = t.id.clone();
    }

    s.working_cfg.normalize();
    config::save(&s.config_path, &s.working_cfg).map_err(|e| e.to_string())?;
    Ok(())
}

fn show_model_picker(hwnd: HWND, s: &mut SettingsState) {
    if s.fetched_models.is_empty() {
        s.test_status = i18n::tr(
            s.lang,
            "尚未拉取模型列表，请先点击「获取模型列表」。",
            "No fetched models yet. Click \"Fetch Models\" first.",
        )
        .to_owned();
        s.test_is_error = None;
        unsafe {
            let _ = InvalidateRect(Some(hwnd), Some(&s.status_rect), false);
        }
        return;
    }

    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };

    let current_input = read_text(s.edit_model).trim().to_owned();
    let filter_needle = if !current_input.is_empty()
        && !s
            .fetched_models
            .iter()
            .any(|m| m.eq_ignore_ascii_case(&current_input))
    {
        Some(current_input.to_ascii_lowercase())
    } else {
        None
    };

    let mut id_map: Vec<String> = Vec::new();
    let mut owned_submenus: Vec<windows::Win32::UI::WindowsAndMessaging::HMENU> = Vec::new();

    let append_model_item = |target_menu: windows::Win32::UI::WindowsAndMessaging::HMENU,
                             model: &str,
                             id_map: &mut Vec<String>| {
        id_map.push(model.to_owned());
        let cmd_id = id_map.len();
        let flags = if model.eq_ignore_ascii_case(&current_input) {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let label = win_util::to_wide_null(model);
        unsafe {
            let _ = AppendMenuW(target_menu, flags, cmd_id, PCWSTR(label.as_ptr()));
        }
    };

    let primary_list: Vec<&String> = if let Some(ref needle) = filter_needle {
        s.fetched_models
            .iter()
            .filter(|m| m.to_ascii_lowercase().contains(needle))
            .collect()
    } else {
        s.fetched_models.iter().collect()
    };

    if let Some(ref needle) = filter_needle {
        let header_txt = if primary_list.is_empty() {
            match s.lang {
                Lang::Zh => format!("无匹配 “{needle}” 的模型（下方可看全部）"),
                Lang::En => format!("No match for \"{needle}\" (see All below)"),
            }
        } else {
            match s.lang {
                Lang::Zh => format!("匹配 “{needle}” ({} 个)", primary_list.len()),
                Lang::En => format!("Matches for \"{needle}\" ({})", primary_list.len()),
            }
        };
        let hdr_w = win_util::to_wide_null(&header_txt);
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(hdr_w.as_ptr()));
        }
    }

    if primary_list.len() <= 24 {
        for m in &primary_list {
            append_model_item(menu, m, &mut id_map);
        }
    } else {
        for chunk in primary_list.chunks(24) {
            if let Ok(sub) = unsafe { CreatePopupMenu() } {
                let first = chunk.first().map(|s| s.as_str()).unwrap_or("");
                let last = chunk.last().map(|s| s.as_str()).unwrap_or("");
                let title = format!("{first} ... {last} ({})", chunk.len());
                for m in chunk {
                    append_model_item(sub, m, &mut id_map);
                }
                let title_w = win_util::to_wide_null(&title);
                unsafe {
                    let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(title_w.as_ptr()));
                }
                owned_submenus.push(sub);
            }
        }
    }

    if filter_needle.is_some()
        && let Ok(all_sub) = unsafe { CreatePopupMenu() }
    {
        unsafe {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        if s.fetched_models.len() <= 24 {
            for m in &s.fetched_models {
                append_model_item(all_sub, m, &mut id_map);
            }
        } else {
            for chunk in s.fetched_models.chunks(24) {
                if let Ok(sub) = unsafe { CreatePopupMenu() } {
                    let first = chunk.first().map(|s| s.as_str()).unwrap_or("");
                    let last = chunk.last().map(|s| s.as_str()).unwrap_or("");
                    let title = format!("{first} ... {last} ({})", chunk.len());
                    for m in chunk {
                        append_model_item(sub, m, &mut id_map);
                    }
                    let title_w = win_util::to_wide_null(&title);
                    unsafe {
                        let _ = AppendMenuW(all_sub, MF_POPUP, sub.0 as usize, PCWSTR(title_w.as_ptr()));
                    }
                    owned_submenus.push(sub);
                }
            }
        }
        let all_lbl = match s.lang {
            Lang::Zh => format!("显示全部模型 ({})", s.fetched_models.len()),
            Lang::En => format!("Show All Models ({})", s.fetched_models.len()),
        };
        let all_w = win_util::to_wide_null(&all_lbl);
        unsafe {
            let _ = AppendMenuW(menu, MF_POPUP, all_sub.0 as usize, PCWSTR(all_w.as_ptr()));
        }
        owned_submenus.push(all_sub);
    }

    let mut pt = POINT::default();
    let mut btn_rect = RECT::default();
    if unsafe { GetWindowRect(s.btn_pick_model, &mut btn_rect).is_ok() } {
        pt.x = btn_rect.left;
        pt.y = btn_rect.bottom + 4;
    } else {
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
    }

    let cmd = unsafe {
        TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_TOPALIGN.0,
            pt.x,
            pt.y,
            hwnd,
            None,
        )
    };
    for sub in owned_submenus {
        unsafe {
            let _ = DestroyMenu(sub);
        }
    }
    unsafe {
        let _ = DestroyMenu(menu);
    }

    if cmd.0 > 0 {
        let idx = (cmd.0 - 1) as usize;
        if let Some(chosen) = id_map.get(idx) {
            write_text(s.edit_model, chosen);
            s.test_status = match s.lang {
                Lang::Zh => format!("已选择模型：{chosen}"),
                Lang::En => format!("Selected model: {chosen}"),
            };
            s.test_is_error = Some(false);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), Some(&s.status_rect), false);
            }
        }
    }
}

fn show_template_picker(hwnd: HWND, s: &mut SettingsState) {
    if s.working_cfg.templates.is_empty() {
        return;
    }
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };

    for (idx, tmpl) in s.working_cfg.templates.iter().enumerate() {
        let flags = if idx == s.active_tmpl_idx {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let disp = i18n::display_template_name(s.lang, &tmpl.id, &tmpl.name);
        let label = win_util::to_wide_null(disp);
        unsafe {
            let _ = AppendMenuW(menu, flags, idx + 1, PCWSTR(label.as_ptr()));
        }
    }

    let mut pt = POINT::default();
    let mut btn_rect = RECT::default();
    if unsafe { GetWindowRect(s.btn_tmpl_pick, &mut btn_rect).is_ok() } {
        pt.x = btn_rect.left;
        pt.y = btn_rect.bottom + 4;
    } else {
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
    }

    let cmd = unsafe {
        TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_TOPALIGN.0,
            pt.x,
            pt.y,
            hwnd,
            None,
        )
    };
    unsafe {
        let _ = DestroyMenu(menu);
    }

    if cmd.0 > 0 {
        let idx = (cmd.0 - 1) as usize;
        if idx < s.working_cfg.templates.len() {
            save_current_template_edits(s);
            s.active_tmpl_idx = idx;
            refresh_template_controls(s);
        }
    }
}

fn redraw_all(hwnd: HWND) {
    unsafe {
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
}

fn apply_live_language(hwnd: HWND, s: &mut SettingsState) {
    let lang = s.lang;
    let title_w = win_util::to_wide_null(i18n::tr(lang, "Wandlet 设置", "Wandlet Settings"));
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(title_w.as_ptr()));
    }

    let tab_labels = [
        i18n::tr(lang, "模型与接口", "Model & API"),
        i18n::tr(lang, "触发与外观", "Trigger & UI"),
        i18n::tr(lang, "上下文感知", "Context"),
        i18n::tr(lang, "应用过滤", "App Filter"),
        i18n::tr(lang, "提示词模板", "Templates"),
        i18n::tr(lang, "用量统计", "Usage"),
    ];
    for (btn, lbl) in s.btn_tabs.iter().zip(tab_labels) {
        write_text(*btn, lbl);
    }

    write_text(s.btn_open_config, i18n::tr(lang, "打开 config.toml", "Open config.toml"));
    write_text(s.btn_lang_quick, i18n::tr(lang, "切换 EN", "Switch 中文"));
    write_text(s.btn_cancel, i18n::tr(lang, "取消", "Cancel"));
    write_text(s.btn_save, i18n::tr(lang, "保存并应用", "Save & Apply"));

    write_text(s.btn_preset_qwen, i18n::tr(lang, "通义千问", "Qwen"));
    write_text(
        s.btn_toggle_key,
        if s.show_api_key {
            i18n::tr(lang, "隐藏", "Hide")
        } else {
            i18n::tr(lang, "显示", "Show")
        },
    );
    write_text(s.btn_fetch_models, i18n::tr(lang, "获取模型列表", "Fetch Models"));
    if s.fetched_models.is_empty() {
        write_text(s.btn_pick_model, i18n::tr(lang, "选择 ▾", "Pick ▾"));
    } else {
        let n = s.fetched_models.len();
        write_text(
            s.btn_pick_model,
            &match lang {
                Lang::Zh => format!("选择 ({n}) ▾"),
                Lang::En => format!("Pick ({n}) ▾"),
            },
        );
    }
    write_text(s.btn_test_conn, i18n::tr(lang, "测试连接", "Test Conn"));

    write_text(s.sw_enabled, i18n::tr(lang, "启用后台自动感知", "Enable background auto-sense"));
    write_text(
        s.sw_delimiter,
        i18n::tr(lang, "仅在标点 / 空格 / 回车后触发", "Trigger only after punctuation / space / enter"),
    );
    write_text(s.seg_wand_br, i18n::tr(lang, "右下角", "Bottom-Right"));
    write_text(s.seg_wand_tr, i18n::tr(lang, "右上角", "Top-Right"));
    write_text(s.seg_theme_sys, i18n::tr(lang, "跟随系统", "System"));
    write_text(s.seg_theme_dark, i18n::tr(lang, "深色模式", "Dark"));
    write_text(s.seg_theme_light, i18n::tr(lang, "浅色模式", "Light"));
    write_text(s.seg_lang_auto, i18n::tr(lang, "跟随系统", "Auto"));

    write_text(
        s.sw_ctx_enabled,
        i18n::tr(
            lang,
            "启用上下文感知（窗口 / 项目 / 会话记忆）",
            "Enable context awareness (app / project / session)",
        ),
    );
    write_text(
        s.sw_ctx_git,
        i18n::tr(
            lang,
            "读取近期焦点文件（Git 状态 / 最近修改源码）",
            "Inspect recent focus files (Git status / recent edits)",
        ),
    );
    write_text(
        s.sw_ctx_mem,
        i18n::tr(
            lang,
            "启用本地会话记忆（仅存内存，重启清空）",
            "Enable in-memory session turns (cleared on exit)",
        ),
    );
    write_text(s.btn_ctx_browse_pinned, i18n::tr(lang, "浏览...", "Browse..."));
    write_text(s.btn_ctx_add_root, i18n::tr(lang, "+ 添加目录", "+ Add Folder"));

    write_text(s.seg_filter_white, i18n::tr(lang, "白名单模式", "Whitelist"));
    write_text(s.seg_filter_black, i18n::tr(lang, "黑名单模式", "Blacklist"));
    write_text(s.seg_filter_all, i18n::tr(lang, "所有应用", "All Apps"));

    write_text(s.btn_tmpl_add, i18n::tr(lang, "+ 新建", "+ New"));
    write_text(s.btn_tmpl_del, i18n::tr(lang, "删除", "Delete"));
    if let Some(t) = s.working_cfg.templates.get(s.active_tmpl_idx) {
        let disp_name = i18n::display_template_name(lang, &t.id, &t.name);
        let label = match lang {
            Lang::Zh => format!("当前模板: {disp_name}  ▾"),
            Lang::En => format!("Template: {disp_name}  ▾"),
        };
        write_text(s.btn_tmpl_pick, &label);
    }

    write_text(s.btn_usage_logs, i18n::tr(lang, "请求日志", "Logs"));
    write_text(s.btn_usage_models, i18n::tr(lang, "按模型", "Models"));
    write_text(s.btn_usage_providers, i18n::tr(lang, "按供应商", "Providers"));
    write_text(s.btn_usage_clear, i18n::tr(lang, "清空统计", "Clear"));

    if s.test_is_error.is_none() {
        s.test_status = i18n::tr(
            lang,
            "可留空 Key 并在环境变量设置 WANDLET_API_KEY / OPENAI_API_KEY",
            "Leave Key blank to use WANDLET_API_KEY / OPENAI_API_KEY env var",
        )
        .to_owned();
    }
    redraw_all(hwnd);
}

fn apply_live_theme(hwnd: HWND, s: &mut SettingsState, theme: ThemeMode) {
    s.working_cfg.ui.theme = theme;
    s.rebuild_resources(s.dpi, theme);
    apply_dwm_styling(hwnd, s.palette.is_dark, true);
    for ed in s.all_edit_hwnds() {
        unsafe {
            let _ = SendMessageW(ed, WM_SETFONT, Some(WPARAM(s.font_body.0 as usize)), Some(LPARAM(1)));
        }
    }
    redraw_all(hwnd);
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW;
        if !cs.is_null() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
            }
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SettingsState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let s = unsafe { &mut *ptr };

    match msg {
        WM_CLOSE => {
            unsafe {
                let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_CLOSED, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                unsafe {
                    let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_CLOSED, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            layout_settings_controls(hwnd, s);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            let theme = s.working_cfg.ui.theme;
            s.rebuild_resources(new_dpi, theme);
            for ed in s.all_edit_hwnds() {
                unsafe {
                    let _ = SendMessageW(ed, WM_SETFONT, Some(WPARAM(s.font_body.0 as usize)), Some(LPARAM(1)));
                }
                set_edit_horizontal_margins(ed, scale_px(6, new_dpi) as u16);
            }
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            layout_settings_controls(hwnd, s);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
            unsafe {
                SetTextColor(hdc, s.palette.text);
                SetBkColor(hdc, s.palette.input_bg);
            }
            LRESULT(s.brush_input.0 as isize)
        }
        WM_DRAWITEM => {
            let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            paint_settings_control(dis, s);
            LRESULT(1)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            paint_settings_chrome(hwnd, hdc, s);
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            match id {
                ID_TAB_API
                | ID_TAB_TRIGGER
                | ID_TAB_CONTEXT
                | ID_TAB_FILTER
                | ID_TAB_TEMPLATES
                | ID_TAB_USAGE => {
                    s.active_tab = match id {
                        ID_TAB_TRIGGER => SettingsTab::Trigger,
                        ID_TAB_CONTEXT => SettingsTab::Context,
                        ID_TAB_FILTER => SettingsTab::Filter,
                        ID_TAB_TEMPLATES => SettingsTab::Templates,
                        ID_TAB_USAGE => SettingsTab::Usage,
                        _ => SettingsTab::Api,
                    };
                    layout_settings_controls(hwnd, s);
                    redraw_all(hwnd);
                }
                ID_BTN_PRESET_OPENAI => {
                    write_text(s.edit_base_url, "https://api.openai.com/v1");
                    write_text(s.edit_model, "gpt-4o-mini");
                    s.fetched_models.clear();
                    write_text(s.btn_pick_model, i18n::tr(s.lang, "选择 ▾", "Pick ▾"));
                }
                ID_BTN_PRESET_DEEPSEEK => {
                    write_text(s.edit_base_url, "https://api.deepseek.com/v1");
                    write_text(s.edit_model, "deepseek-chat");
                    s.fetched_models.clear();
                    write_text(s.btn_pick_model, i18n::tr(s.lang, "选择 ▾", "Pick ▾"));
                }
                ID_BTN_PRESET_QWEN => {
                    write_text(s.edit_base_url, "https://dashscope.aliyuncs.com/compatible-mode/v1");
                    write_text(s.edit_model, "qwen-plus");
                    s.fetched_models.clear();
                    write_text(s.btn_pick_model, i18n::tr(s.lang, "选择 ▾", "Pick ▾"));
                }
                ID_BTN_PRESET_OLLAMA => {
                    write_text(s.edit_base_url, "http://127.0.0.1:11434/v1");
                    write_text(s.edit_model, "qwen2.5:7b");
                    s.fetched_models.clear();
                    write_text(s.btn_pick_model, i18n::tr(s.lang, "选择 ▾", "Pick ▾"));
                }
                ID_BTN_FETCH_MODELS => {
                    if !s.fetching_models {
                        s.fetching_models = true;
                        unsafe {
                            let _ = EnableWindow(s.btn_fetch_models, false);
                        }
                        let api = collect_api_config(s);
                        let boxed = Box::into_raw(Box::new(api));
                        s.test_status = i18n::tr(s.lang, "正在拉取模型列表...", "Fetching model list...").to_owned();
                        s.test_is_error = None;
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), Some(&s.status_rect), false);
                            let _ = PostMessageW(
                                Some(s.controller_hwnd),
                                WM_APP_SETTINGS_FETCH_MODELS,
                                WPARAM(boxed as usize),
                                LPARAM(0),
                            );
                        }
                    }
                }
                ID_BTN_PICK_MODEL => show_model_picker(hwnd, s),
                ID_BTN_TOGGLE_KEY => {
                    s.show_api_key = !s.show_api_key;
                    let ch = if s.show_api_key { 0usize } else { '●' as usize };
                    let label = win_util::to_wide_null(if s.show_api_key {
                        i18n::tr(s.lang, "隐藏", "Hide")
                    } else {
                        i18n::tr(s.lang, "显示", "Show")
                    });
                    unsafe {
                        let _ = SendMessageW(s.edit_api_key, EM_SETPASSWORDCHAR, Some(WPARAM(ch)), Some(LPARAM(0)));
                        let _ = SetWindowTextW(s.btn_toggle_key, PCWSTR(label.as_ptr()));
                        let _ = InvalidateRect(Some(s.edit_api_key), None, true);
                        let _ = InvalidateRect(Some(s.btn_toggle_key), None, false);
                    }
                }
                ID_BTN_TEST_CONN => {
                    let api = collect_api_config(s);
                    let boxed = Box::into_raw(Box::new(api));
                    s.test_status = i18n::tr(s.lang, "正在连接模型接口测试...", "Testing connection...").to_owned();
                    s.test_is_error = None;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), Some(&s.status_rect), false);
                        let _ = PostMessageW(
                            Some(s.controller_hwnd),
                            WM_APP_SETTINGS_TEST_CONN,
                            WPARAM(boxed as usize),
                            LPARAM(0),
                        );
                    }
                }
                ID_SW_ENABLED => {
                    s.working_cfg.trigger.enabled = !s.working_cfg.trigger.enabled;
                    redraw_all(s.sw_enabled);
                }
                ID_SW_DELIMITER => {
                    s.working_cfg.trigger.only_after_delimiter = !s.working_cfg.trigger.only_after_delimiter;
                    redraw_all(s.sw_delimiter);
                }
                ID_SW_CTX_ENABLED => {
                    s.working_cfg.context.enabled = !s.working_cfg.context.enabled;
                    redraw_all(s.sw_ctx_enabled);
                }
                ID_SW_CTX_GIT => {
                    s.working_cfg.context.include_git_focus = !s.working_cfg.context.include_git_focus;
                    redraw_all(s.sw_ctx_git);
                }
                ID_SW_CTX_MEM => {
                    s.working_cfg.context.include_session_memory = !s.working_cfg.context.include_session_memory;
                    redraw_all(s.sw_ctx_mem);
                }
                ID_BTN_CTX_BROWSE_PINNED => {
                    if let Some(dir) = win_util::pick_folder_dialog(
                        hwnd,
                        i18n::tr(s.lang, "选择默认绑定的项目根目录", "Select Default Project Folder"),
                    ) {
                        write_text(s.edit_ctx_pinned, &dir.to_string_lossy());
                    }
                }
                ID_BTN_CTX_ADD_ROOT => {
                    if let Some(dir) = win_util::pick_folder_dialog(
                        hwnd,
                        i18n::tr(s.lang, "添加工作区扫描根目录", "Add Workspace Scan Root"),
                    ) {
                        let new_line = dir.to_string_lossy().into_owned();
                        let cur = read_text(s.edit_ctx_roots);
                        let mut lines: Vec<String> = cur
                            .lines()
                            .map(|l| l.trim().to_owned())
                            .filter(|l| !l.is_empty())
                            .collect();
                        if !lines.iter().any(|l| l.eq_ignore_ascii_case(&new_line)) {
                            lines.push(new_line);
                            write_text(s.edit_ctx_roots, &lines.join("\n"));
                        }
                    }
                }
                ID_SEG_WAND_BR | ID_SEG_WAND_TR => {
                    s.working_cfg.trigger.wand_position = if id == ID_SEG_WAND_TR {
                        WandPosition::TopRight
                    } else {
                        WandPosition::BottomRight
                    };
                    redraw_all(hwnd);
                }
                ID_SEG_THEME_SYS | ID_SEG_THEME_DARK | ID_SEG_THEME_LIGHT => {
                    let theme = match id {
                        ID_SEG_THEME_DARK => ThemeMode::Dark,
                        ID_SEG_THEME_LIGHT => ThemeMode::Light,
                        _ => ThemeMode::System,
                    };
                    apply_live_theme(hwnd, s, theme);
                }
                ID_BTN_LANG_QUICK => {
                    let next_mode = if s.lang == Lang::Zh {
                        LanguageMode::En
                    } else {
                        LanguageMode::Zh
                    };
                    s.working_cfg.ui.language = next_mode;
                    s.lang = i18n::resolve_lang(next_mode);
                    apply_live_language(hwnd, s);
                }
                ID_SEG_LANG_AUTO | ID_SEG_LANG_ZH | ID_SEG_LANG_EN => {
                    let mode = match id {
                        ID_SEG_LANG_ZH => LanguageMode::Zh,
                        ID_SEG_LANG_EN => LanguageMode::En,
                        _ => LanguageMode::Auto,
                    };
                    s.working_cfg.ui.language = mode;
                    s.lang = i18n::resolve_lang(mode);
                    apply_live_language(hwnd, s);
                }
                ID_SEG_FILTER_WHITE | ID_SEG_FILTER_BLACK | ID_SEG_FILTER_ALL => {
                    save_edit_to_filter_list(s);
                    let mode = match id {
                        ID_SEG_FILTER_BLACK => FilterMode::Blacklist,
                        ID_SEG_FILTER_ALL => FilterMode::All,
                        _ => FilterMode::Whitelist,
                    };
                    s.working_cfg.filter.mode = mode;
                    s.last_filter_mode = mode;
                    sync_filter_list_to_edit(s);
                    redraw_all(hwnd);
                }
                ID_BTN_TMPL_PICK => show_template_picker(hwnd, s),
                ID_BTN_TMPL_ADD => {
                    save_current_template_edits(s);
                    let n = s.working_cfg.templates.len() + 1;
                    s.working_cfg.templates.push(PromptTemplate {
                        id: format!("custom_{n}"),
                        name: format!("自定义模板 {n}"),
                        system_prompt: "请优化用户的提示词，使其更加清晰、结构化。只输出优化后的提示词正文。".to_owned(),
                    });
                    s.active_tmpl_idx = s.working_cfg.templates.len() - 1;
                    refresh_template_controls(s);
                }
                ID_BTN_TMPL_DEL => {
                    if s.working_cfg.templates.len() > 1 {
                        s.working_cfg.templates.remove(s.active_tmpl_idx);
                        if s.active_tmpl_idx >= s.working_cfg.templates.len() {
                            s.active_tmpl_idx = s.working_cfg.templates.len() - 1;
                        }
                        refresh_template_controls(s);
                    }
                }
                ID_USAGE_VIEW_LOGS | ID_USAGE_VIEW_MODELS | ID_USAGE_VIEW_PROVIDERS => {
                    s.usage_view = match id {
                        ID_USAGE_VIEW_MODELS => UsageView::Models,
                        ID_USAGE_VIEW_PROVIDERS => UsageView::Providers,
                        _ => UsageView::Logs,
                    };
                    redraw_all(hwnd);
                }
                ID_BTN_USAGE_CLEAR => {
                    let prompt_w = win_util::to_wide_null(i18n::tr(
                        s.lang,
                        "确定要清空所有已记录的 Token 消耗统计吗？此操作不可撤销。",
                        "Clear all recorded token usage statistics? This cannot be undone.",
                    ));
                    let cap_w = win_util::to_wide_null(i18n::tr(s.lang, "清空用量统计", "Clear Usage Stats"));
                    let confirm = unsafe {
                        MessageBoxW(
                            Some(hwnd),
                            PCWSTR(prompt_w.as_ptr()),
                            PCWSTR(cap_w.as_ptr()),
                            MB_YESNO | MB_ICONWARNING,
                        )
                    };
                    if confirm == IDYES {
                        s.usage_store.clear();
                        unsafe {
                            let _ = PostMessageW(
                                Some(s.controller_hwnd),
                                WM_APP_SETTINGS_CLEAR_USAGE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        redraw_all(hwnd);
                    }
                }
                ID_BTN_GITHUB_STAR => unsafe {
                    let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_OPEN_GITHUB, WPARAM(0), LPARAM(0));
                },
                ID_BTN_OPEN_CONFIG => unsafe {
                    let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_OPEN_FILE, WPARAM(0), LPARAM(0));
                },
                ID_BTN_CANCEL => unsafe {
                    let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_CLOSED, WPARAM(0), LPARAM(0));
                },
                ID_BTN_SAVE => match collect_and_save_all(s) {
                    Ok(()) => {
                        let boxed = Box::into_raw(Box::new(s.working_cfg.clone()));
                        unsafe {
                            let _ = PostMessageW(
                                Some(s.controller_hwnd),
                                WM_APP_SETTINGS_SAVED,
                                WPARAM(boxed as usize),
                                LPARAM(0),
                            );
                        }
                    }
                    Err(err) => {
                        let msg_w = win_util::to_wide_null(&err);
                        let cap_w = win_util::to_wide_null(i18n::tr(s.lang, "配置校验失败", "Invalid Settings"));
                        unsafe {
                            MessageBoxW(Some(hwnd), PCWSTR(msg_w.as_ptr()), PCWSTR(cap_w.as_ptr()), MB_OK | MB_ICONWARNING);
                        }
                    }
                },
                _ => {}
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn paint_settings_chrome(
    hwnd: HWND,
    hdc: windows::Win32::Graphics::Gdi::HDC,
    s: &SettingsState,
) {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc).is_err() } {
        return;
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);

    let sidebar_w = sc(196);
    let footer_h = sc(56);
    let pad = sc(24);
    let content_x = sidebar_w + pad;
    let content_w = (w - content_x - pad).max(200);

    unsafe {
        let mem_dc = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem_dc, bmp.into());

        // Main & sidebar backgrounds
        FillRect(mem_dc, &rc, s.brush_bg);
        let sb_rc = RECT {
            left: 0,
            top: 0,
            right: sidebar_w,
            bottom: h,
        };
        FillRect(mem_dc, &sb_rc, s.brush_sidebar);

        // Vertical divider & footer divider
        let div_pen = CreatePen(PS_SOLID, 1, s.palette.border);
        let old_pen = SelectObject(mem_dc, div_pen.into());
        let _ = windows::Win32::Graphics::Gdi::MoveToEx(mem_dc, sidebar_w, 0, None);
        let _ = windows::Win32::Graphics::Gdi::LineTo(mem_dc, sidebar_w, h);
        let _ = windows::Win32::Graphics::Gdi::MoveToEx(mem_dc, sidebar_w, h - footer_h, None);
        let _ = windows::Win32::Graphics::Gdi::LineTo(mem_dc, w, h - footer_h);

        SetBkMode(mem_dc, TRANSPARENT);

        // Sidebar brand header
        let icon_sz = sc(26);
        if !s.icon.is_invalid() {
            let _ = DrawIconEx(mem_dc, sc(18), sc(22), s.icon, icon_sz, icon_sz, 0, None, DI_NORMAL);
        }
        let old_font = SelectObject(mem_dc, s.font_heading.into());
        SetTextColor(mem_dc, s.palette.text);
        draw_text_line(
            mem_dc,
            "Wandlet",
            sc(52),
            sc(18),
            sidebar_w - sc(12),
            sc(38),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        let _ = SelectObject(mem_dc, s.font_small.into());
        SetTextColor(mem_dc, s.palette.text_muted);
        draw_text_line(
            mem_dc,
            i18n::tr(s.lang, "提示词优化器", "Prompt Optimizer"),
            sc(52),
            sc(36),
            sidebar_w - sc(12),
            sc(54),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        // Sidebar live memory badge
        let (ws_mb, priv_mb) = win_util::current_process_memory_mb();
        let mem_txt = match s.lang {
            Lang::Zh => format!("内存: {ws_mb:.1} MB · 私有 {priv_mb:.1} MB"),
            Lang::En => format!("RAM: {ws_mb:.1} MB · Priv {priv_mb:.1} MB"),
        };
        draw_text_line(
            mem_dc,
            &mem_txt,
            sc(14),
            h - sc(74),
            sidebar_w - sc(14),
            h - sc(52),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        // Content header title & subtitle
        let (title, subtitle) = match s.active_tab {
            SettingsTab::Api => (
                i18n::tr(s.lang, "模型与接口", "Model & API"),
                i18n::tr(
                    s.lang,
                    "配置兼容 OpenAI 协议的大语言模型接口、流式空闲超时与默认参数",
                    "Configure OpenAI-compatible endpoints, streaming timeouts, and model selection",
                ),
            ),
            SettingsTab::Trigger => (
                i18n::tr(s.lang, "触发与外观", "Trigger & Appearance"),
                i18n::tr(
                    s.lang,
                    "控制后台自动感知灵敏度、全局快捷键、悬浮图标位置、主题与语言",
                    "Tune background debounce, global hotkey, wand placement, theme, and language",
                ),
            ),
            SettingsTab::Context => (
                i18n::tr(s.lang, "上下文感知", "Context Awareness"),
                i18n::tr(
                    s.lang,
                    "自动识别当前 IDE/AI 工具、本地项目技术栈与会话历史，让提示词优化贴合真实工程场景",
                    "Detect foreground IDE/agent, project stack, and session history for grounded prompts",
                ),
            ),
            SettingsTab::Filter => (
                i18n::tr(s.lang, "应用过滤规则", "Application Filter"),
                i18n::tr(
                    s.lang,
                    "精准控制 Wandlet 在哪些应用窗口中启用自动感知，保护隐私场景",
                    "Control which applications enable background wand detection",
                ),
            ),
            SettingsTab::Templates => (
                i18n::tr(s.lang, "提示词模板", "Prompt Templates"),
                i18n::tr(
                    s.lang,
                    "管理与定制用于改写提示词的系统指令，可在浮窗内一键切换",
                    "Manage system prompts used for optimization and switch inside the popup",
                ),
            ),
            SettingsTab::Usage => (
                i18n::tr(s.lang, "用量统计", "Usage Analytics"),
                i18n::tr(
                    s.lang,
                    "按模型、供应商与小时维度持久化统计优化请求消耗（接口未返回 usage 时自动估算）",
                    "Persistent token usage by model, provider, and hour (estimated if omitted)",
                ),
            ),
        };
        let header_r = w - pad - sc(98);
        let _ = SelectObject(mem_dc, s.font_title.into());
        SetTextColor(mem_dc, s.palette.text);
        draw_text_line(mem_dc, title, content_x, sc(20), header_r, sc(46), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        let _ = SelectObject(mem_dc, s.font_small.into());
        SetTextColor(mem_dc, s.palette.text_muted);
        draw_text_line(
            mem_dc,
            subtitle,
            content_x,
            sc(46),
            header_r,
            sc(66),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        // Rounded input card outlines
        let radius = sc(8);
        let _ = SelectObject(mem_dc, s.brush_input.into());
        for card in &s.paint_cards {
            let _ = RoundRect(mem_dc, card.left, card.top, card.right, card.bottom, radius, radius);
        }

        // Field labels & test status per active tab
        let _ = SelectObject(mem_dc, s.font_bold.into());
        SetTextColor(mem_dc, s.palette.text);
        let body_top = sc(82);
        match s.active_tab {
            SettingsTab::Api => {
                draw_text_line(
                    mem_dc,
                    i18n::tr(s.lang, "快速预设", "Presets"),
                    content_x,
                    body_top,
                    content_x + sc(80),
                    body_top + sc(30),
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                let y1 = body_top + sc(62);
                let y2 = y1 + sc(64);
                let y3 = y2 + sc(64);
                let y4 = y3 + sc(64);
                let gap2 = sc(12);
                let temp_w = sc(108);

                draw_label(mem_dc, "Base URL", content_x, y1 - sc(24), content_w, d);
                draw_label(mem_dc, "API Key", content_x, y2 - sc(24), content_w, d);
                draw_label(
                    mem_dc,
                    i18n::tr(
                        s.lang,
                        "模型名称（支持手动输入或关键词筛选）",
                        "Model ID (manual entry or keyword filter)",
                    ),
                    content_x,
                    y3 - sc(24),
                    content_w,
                    d,
                );
                draw_label(mem_dc, "Temperature", content_x, y4 - sc(24), temp_w, d);
                draw_label(
                    mem_dc,
                    i18n::tr(s.lang, "空闲超时(秒)", "Idle Timeout (s)"),
                    content_x + temp_w + gap2,
                    y4 - sc(24),
                    sc(140),
                    d,
                );

                // Wrapped connection test & model fetch status
                let _ = SelectObject(mem_dc, s.font_small.into());
                let st_color = match s.test_is_error {
                    Some(true) => s.palette.error,
                    Some(false) => s.palette.success,
                    None => s.palette.text_muted,
                };
                SetTextColor(mem_dc, st_color);
                let mut st_rc = s.status_rect;
                let mut st_w = win_util::to_wide_null(&s.test_status);
                DrawTextW(mem_dc, &mut st_w, &mut st_rc, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
            }
            SettingsTab::Trigger => {
                let sw_h = sc(38);
                let y_inputs = body_top + sw_h * 2 + sc(44);
                let gap = sc(12);
                let col_w = (content_w - gap * 2) / 3;
                draw_label(mem_dc, i18n::tr(s.lang, "停顿阈值 (ms)", "Debounce (ms)"), content_x, y_inputs - sc(24), col_w, d);
                draw_label(mem_dc, i18n::tr(s.lang, "最少字数", "Min Chars"), content_x + col_w + gap, y_inputs - sc(24), col_w, d);
                draw_label(mem_dc, i18n::tr(s.lang, "全局热键", "Global Hotkey"), content_x + (col_w + gap) * 2, y_inputs - sc(24), col_w, d);

                let y_pos = y_inputs + sc(66);
                let y_theme = y_pos + sc(66);
                let y_lang = y_theme + sc(66);
                draw_label(mem_dc, i18n::tr(s.lang, "魔法棒悬浮位置", "Wand Position"), content_x, y_pos - sc(24), content_w, d);
                draw_label(mem_dc, i18n::tr(s.lang, "界面主题（实时预览）", "Theme (Live Preview)"), content_x, y_theme - sc(24), content_w, d);
                draw_label(mem_dc, i18n::tr(s.lang, "界面语言（默认跟随系统）", "Interface Language (Auto = OS)"), content_x, y_lang - sc(24), content_w, d);
            }
            SettingsTab::Context => {
                let sw_h = sc(34);
                let y_row = body_top + (sw_h + sc(6)) * 3 + sc(26);
                let gap = sc(10);
                let turns_w = sc(92);
                draw_label(mem_dc, i18n::tr(s.lang, "记忆轮数上限", "Max Turns"), content_x, y_row - sc(24), turns_w + sc(16), d);
                draw_label(
                    mem_dc,
                    i18n::tr(
                        s.lang,
                        "默认绑定项目目录（窗口标题无项目名时兜底）",
                        "Default Project Folder (fallback if title has no project)",
                    ),
                    content_x + turns_w + gap,
                    y_row - sc(24),
                    content_w - turns_w - gap,
                    d,
                );

                let y_roots = y_row + sc(66);
                draw_label(
                    mem_dc,
                    i18n::tr(
                        s.lang,
                        "工作区扫描根目录（每行一个路径，自动按项目名匹配）",
                        "Workspace Scan Roots (one path per line)",
                    ),
                    content_x,
                    y_roots - sc(24),
                    content_w - sc(100),
                    d,
                );
            }
            SettingsTab::Filter => {
                let hint = match (s.lang, s.last_filter_mode) {
                    (Lang::Zh, FilterMode::Whitelist) => "白名单模式：仅在下方列出的进程中自动触发悬浮提示（每行一个 .exe）",
                    (Lang::Zh, FilterMode::Blacklist) => "黑名单模式：除下方列出的进程外，其余应用均可触发（每行一个 .exe）",
                    (Lang::Zh, FilterMode::All) => "所有应用模式：全局任意软件（除密码框和本程序外）均启用自动感知",
                    (Lang::En, FilterMode::Whitelist) => "Whitelist: auto-trigger only in processes listed below (one .exe per line)",
                    (Lang::En, FilterMode::Blacklist) => "Blacklist: auto-trigger in all apps except those listed below (one .exe per line)",
                    (Lang::En, FilterMode::All) => "All Apps: auto-trigger globally across non-password inputs",
                };
                let _ = SelectObject(mem_dc, s.font_small.into());
                SetTextColor(mem_dc, s.palette.text_muted);
                draw_text_line(
                    mem_dc,
                    hint,
                    content_x,
                    body_top + sc(40),
                    content_x + content_w,
                    body_top + sc(60),
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            SettingsTab::Templates => {
                let y_name = body_top + sc(62);
                let y_sys = y_name + sc(62);
                draw_label(mem_dc, i18n::tr(s.lang, "模板名称", "Template Name"), content_x, y_name - sc(24), content_w, d);
                draw_label(mem_dc, i18n::tr(s.lang, "系统提示词 (System Prompt)", "System Prompt"), content_x, y_sys - sc(24), content_w, d);
            }
            SettingsTab::Usage => {
                paint_usage_dashboard(mem_dc, s, content_x, body_top, content_w, h - footer_h - sc(12));
            }
        }

        // Footer hint
        let _ = SelectObject(mem_dc, s.font_small.into());
        SetTextColor(mem_dc, s.palette.text_muted);
        draw_text_line(
            mem_dc,
            i18n::tr(
                s.lang,
                "点击“保存并应用”后立即热更新，无需重启",
                "Changes apply immediately when saved — no restart needed",
            ),
            content_x,
            h - footer_h,
            w - sc(230),
            h,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
        let _ = SelectObject(mem_dc, old_font);
        let _ = SelectObject(mem_dc, old_pen);
        let _ = DeleteObject(div_pen.into());
        let _ = SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
    }
}

fn paint_usage_dashboard(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    s: &SettingsState,
    x: i32,
    body_top: i32,
    w: i32,
    bottom: i32,
) {
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);
    let radius = sc(10);
    let (_, today_date, _, _) = usage::local_now();
    let (today_bucket, hourly) = s.usage_store.today_stats(&today_date);
    let total = &s.usage_store.total;

    unsafe {
        let surf_br = CreateSolidBrush(s.palette.surface);
        let border_pen = CreatePen(PS_SOLID, 1, s.palette.border);
        let ob = SelectObject(hdc, surf_br.into());
        let op = SelectObject(hdc, border_pen.into());

        // 1. 3 KPI summary cards
        let kpi_y = body_top + sc(40);
        let kpi_h = sc(74);
        let gap = sc(12);
        let col_w = (w - gap * 2) / 3;

        let total_sub = match (s.lang, total.estimated_requests > 0) {
            (Lang::Zh, true) => format!(
                "输入 {} · 输出 {} (含估算)",
                usage::format_token_count(total.prompt_tokens),
                usage::format_token_count(total.completion_tokens)
            ),
            (Lang::Zh, false) => format!(
                "输入 {} · 输出 {}",
                usage::format_token_count(total.prompt_tokens),
                usage::format_token_count(total.completion_tokens)
            ),
            (Lang::En, true) => format!(
                "In {} · Out {} (incl. est.)",
                usage::format_token_count(total.prompt_tokens),
                usage::format_token_count(total.completion_tokens)
            ),
            (Lang::En, false) => format!(
                "In {} · Out {}",
                usage::format_token_count(total.prompt_tokens),
                usage::format_token_count(total.completion_tokens)
            ),
        };
        let today_sub = match s.lang {
            Lang::Zh => format!(
                "输入 {} · 输出 {}",
                usage::format_token_count(today_bucket.prompt_tokens),
                usage::format_token_count(today_bucket.completion_tokens)
            ),
            Lang::En => format!(
                "In {} · Out {}",
                usage::format_token_count(today_bucket.prompt_tokens),
                usage::format_token_count(today_bucket.completion_tokens)
            ),
        };
        let req_sub = match s.lang {
            Lang::Zh => format!("今日 {} 次", today_bucket.requests),
            Lang::En => format!("Today: {}", today_bucket.requests),
        };

        let cards = [
            (i18n::tr(s.lang, "总请求数", "Total Requests"), total.requests.to_string(), req_sub),
            (
                i18n::tr(s.lang, "累计消耗 Tokens", "Total Tokens"),
                usage::format_token_count(total.total_tokens),
                total_sub,
            ),
            (
                i18n::tr(s.lang, "今日消耗 Tokens", "Today's Tokens"),
                usage::format_token_count(today_bucket.total_tokens),
                today_sub,
            ),
        ];

        for (i, (label, value, sub)) in cards.iter().enumerate() {
            let cx = x + (i as i32) * (col_w + gap);
            let _ = SelectObject(hdc, surf_br.into());
            let _ = SelectObject(hdc, border_pen.into());
            let _ = RoundRect(hdc, cx, kpi_y, cx + col_w, kpi_y + kpi_h, radius, radius);

            let pad_in = sc(12);
            let _ = SelectObject(hdc, s.font_small.into());
            SetTextColor(hdc, s.palette.text_muted);
            draw_text_line(
                hdc,
                label,
                cx + pad_in,
                kpi_y + sc(8),
                cx + col_w - pad_in,
                kpi_y + sc(24),
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );

            let _ = SelectObject(hdc, s.font_metric.into());
            SetTextColor(hdc, s.palette.text);
            draw_text_line(
                hdc,
                value,
                cx + pad_in,
                kpi_y + sc(24),
                cx + col_w - pad_in,
                kpi_y + sc(52),
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );

            let _ = SelectObject(hdc, s.font_small.into());
            SetTextColor(hdc, s.palette.text_muted);
            draw_text_line(
                hdc,
                sub,
                cx + pad_in,
                kpi_y + sc(52),
                cx + col_w - pad_in,
                kpi_y + kpi_h - sc(4),
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        // 2. 24-hour distribution bar chart card
        let chart_y = kpi_y + kpi_h + sc(10);
        let chart_h = sc(118);
        let _ = RoundRect(hdc, x, chart_y, x + w, chart_y + chart_h, radius, radius);

        let _ = SelectObject(hdc, s.font_bold.into());
        SetTextColor(hdc, s.palette.text);
        draw_text_line(
            hdc,
            i18n::tr(s.lang, "Tokens · 今日按小时分布", "Tokens · Today by Hour"),
            x + sc(14),
            chart_y + sc(8),
            x + w / 2,
            chart_y + sc(26),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let max_hour_val = hourly.iter().copied().max().unwrap_or(0).max(10);
        let peak_txt = if hourly.iter().copied().max().unwrap_or(0) > 0 {
            match s.lang {
                Lang::Zh => format!("峰值 {} / 时", usage::format_token_count(max_hour_val)),
                Lang::En => format!("Peak {}/hr", usage::format_token_count(max_hour_val)),
            }
        } else {
            i18n::tr(s.lang, "今日暂无记录", "No requests today").to_owned()
        };
        let _ = SelectObject(hdc, s.font_small.into());
        SetTextColor(hdc, s.palette.text_muted);
        draw_text_line(
            hdc,
            &peak_txt,
            x + w / 2,
            chart_y + sc(8),
            x + w - sc(14),
            chart_y + sc(26),
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );

        let plot_l = x + sc(48);
        let plot_r = x + w - sc(14);
        let plot_t = chart_y + sc(32);
        let plot_b = chart_y + chart_h - sc(22);
        let plot_h = (plot_b - plot_t).max(20);

        let grid_pen = CreatePen(PS_SOLID, 1, s.palette.chart_grid);
        let _ = SelectObject(hdc, grid_pen.into());
        for step in 0..=2 {
            let gy = plot_t + (plot_h * step) / 2;
            let _ = windows::Win32::Graphics::Gdi::MoveToEx(hdc, plot_l, gy, None);
            let _ = windows::Win32::Graphics::Gdi::LineTo(hdc, plot_r, gy);
            let y_lbl = match step {
                0 => usage::format_token_count(max_hour_val),
                1 => usage::format_token_count(max_hour_val / 2),
                _ => "0".to_owned(),
            };
            draw_text_line(
                hdc,
                &y_lbl,
                x + sc(8),
                gy - sc(8),
                plot_l - sc(6),
                gy + sc(8),
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        let _ = SelectObject(hdc, border_pen.into());
        let _ = DeleteObject(grid_pen.into());

        let bar_br = CreateSolidBrush(s.palette.chart_bar);
        let bar_pen = CreatePen(PS_SOLID, 1, s.palette.chart_bar);
        let _ = SelectObject(hdc, bar_br.into());
        let _ = SelectObject(hdc, bar_pen.into());
        let slot_w = ((plot_r - plot_l).max(24)) as f64 / 24.0;
        let bar_w = (slot_w * 0.62).max(3.0);
        for (hr, &val) in hourly.iter().enumerate() {
            if val == 0 {
                continue;
            }
            let ratio = (val as f64) / (max_hour_val as f64);
            let bh = ((ratio * (plot_h as f64)).round() as i32).max(sc(3));
            let bx1 = plot_l + (((hr as f64) + 0.5) * slot_w - bar_w * 0.5) as i32;
            let bx2 = (bx1 + bar_w as i32).max(bx1 + 2);
            let by1 = (plot_b - bh).max(plot_t);
            let _ = RoundRect(hdc, bx1, by1, bx2, plot_b, sc(3), sc(3));
        }
        let _ = SelectObject(hdc, surf_br.into());
        let _ = SelectObject(hdc, border_pen.into());
        let _ = DeleteObject(bar_br.into());
        let _ = DeleteObject(bar_pen.into());

        SetTextColor(hdc, s.palette.text_muted);
        for hr in [0usize, 4, 8, 12, 16, 20, 23] {
            let cx = plot_l + (((hr as f64) + 0.5) * slot_w) as i32;
            draw_text_line(
                hdc,
                &format!("{hr:02}"),
                cx - sc(14),
                plot_b + sc(2),
                cx + sc(14),
                chart_y + chart_h - sc(2),
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        // 3. Bottom detail table card
        let tbl_y = chart_y + chart_h + sc(10);
        let tbl_h = (bottom - tbl_y).max(sc(110));
        let _ = RoundRect(hdc, x, tbl_y, x + w, tbl_y + tbl_h, radius, radius);

        let hdr_h = sc(28);
        let _ = windows::Win32::Graphics::Gdi::MoveToEx(hdc, x + sc(10), tbl_y + hdr_h, None);
        let _ = windows::Win32::Graphics::Gdi::LineTo(hdc, x + w - sc(10), tbl_y + hdr_h);

        let row_h = sc(24);
        let max_rows = ((tbl_h - hdr_h - sc(6)) / row_h).max(1) as usize;
        let pad_x = x + sc(12);
        let inner_w = (w - sc(24)).max(120);

        match s.usage_view {
            UsageView::Logs => {
                let cols = [
                    (0.00, 0.14, i18n::tr(s.lang, "时间", "Time"), DT_LEFT),
                    (0.14, 0.30, i18n::tr(s.lang, "应用", "App"), DT_LEFT),
                    (0.30, 0.56, i18n::tr(s.lang, "模型", "Model"), DT_LEFT),
                    (0.56, 0.69, i18n::tr(s.lang, "输入", "In"), DT_RIGHT),
                    (0.69, 0.82, i18n::tr(s.lang, "输出", "Out"), DT_RIGHT),
                    (0.82, 0.92, i18n::tr(s.lang, "总计", "Total"), DT_RIGHT),
                    (0.92, 1.00, i18n::tr(s.lang, "耗时", "Time"), DT_RIGHT),
                ];
                let _ = SelectObject(hdc, s.font_small.into());
                SetTextColor(hdc, s.palette.text_muted);
                for (c0, c1, title, align) in cols {
                    let cl = pad_x + ((inner_w as f64) * c0) as i32;
                    let cr = pad_x + ((inner_w as f64) * c1) as i32 - sc(4);
                    draw_text_line(hdc, title, cl, tbl_y, cr, tbl_y + hdr_h, align | DT_VCENTER | DT_SINGLELINE);
                }

                if s.usage_store.recent_records.is_empty() {
                    draw_text_line(
                        hdc,
                        i18n::tr(
                            s.lang,
                            "暂无优化请求记录，优化提示词后将自动统计真实或估算 Token 用量",
                            "No usage records yet — optimize a prompt to track real or estimated tokens",
                        ),
                        pad_x,
                        tbl_y + hdr_h,
                        pad_x + inner_w,
                        tbl_y + tbl_h,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                } else {
                    for (idx, rec) in s.usage_store.recent_records.iter().rev().take(max_rows).enumerate() {
                        let ry = tbl_y + hdr_h + sc(3) + (idx as i32) * row_h;
                        let total_str = if rec.estimated {
                            format!("~{}", usage::format_token_count(rec.total_tokens))
                        } else {
                            usage::format_token_count(rec.total_tokens)
                        };
                        let lat_str = format!("{:.1}s", (rec.latency_ms as f64) / 1000.0);
                        for (c_idx, (c0, c1, val, align)) in [
                            (0.00, 0.14, rec.time_hms.as_str(), DT_LEFT),
                            (0.14, 0.30, rec.host_app.as_str(), DT_LEFT),
                            (0.30, 0.56, rec.model.as_str(), DT_LEFT),
                            (0.56, 0.69, usage::format_token_count(rec.prompt_tokens).as_str(), DT_RIGHT),
                            (0.69, 0.82, usage::format_token_count(rec.completion_tokens).as_str(), DT_RIGHT),
                            (0.82, 0.92, total_str.as_str(), DT_RIGHT),
                            (0.92, 1.00, lat_str.as_str(), DT_RIGHT),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let cl = pad_x + ((inner_w as f64) * c0) as i32;
                            let cr = pad_x + ((inner_w as f64) * c1) as i32 - sc(4);
                            let _ = SelectObject(hdc, s.font_small.into());
                            if c_idx == 5 && rec.estimated {
                                SetTextColor(hdc, s.palette.warning);
                            } else {
                                SetTextColor(hdc, s.palette.text);
                            }
                            draw_text_line(
                                hdc,
                                val,
                                cl,
                                ry,
                                cr,
                                ry + row_h,
                                align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                            );
                        }
                    }
                }
            }
            UsageView::Models | UsageView::Providers => {
                let is_models = s.usage_view == UsageView::Models;
                let first_col = if is_models {
                    i18n::tr(s.lang, "模型", "Model")
                } else {
                    i18n::tr(s.lang, "供应商", "Provider")
                };
                let cols = [
                    (0.00, 0.38, first_col, DT_LEFT),
                    (0.38, 0.50, i18n::tr(s.lang, "请求数", "Reqs"), DT_RIGHT),
                    (0.50, 0.66, i18n::tr(s.lang, "输入", "In"), DT_RIGHT),
                    (0.66, 0.82, i18n::tr(s.lang, "输出", "Out"), DT_RIGHT),
                    (0.82, 1.00, i18n::tr(s.lang, "总计", "Total"), DT_RIGHT),
                ];
                let _ = SelectObject(hdc, s.font_small.into());
                SetTextColor(hdc, s.palette.text_muted);
                for (c0, c1, title, align) in cols {
                    let cl = pad_x + ((inner_w as f64) * c0) as i32;
                    let cr = pad_x + ((inner_w as f64) * c1) as i32 - sc(4);
                    draw_text_line(hdc, title, cl, tbl_y, cr, tbl_y + hdr_h, align | DT_VCENTER | DT_SINGLELINE);
                }

                let map = if is_models {
                    &s.usage_store.by_model
                } else {
                    &s.usage_store.by_provider
                };
                let mut rows: Vec<(&String, &crate::usage::AggregateBucket)> = map.iter().collect();
                rows.sort_by_key(|(_, b)| std::cmp::Reverse(b.total_tokens));

                if rows.is_empty() {
                    draw_text_line(
                        hdc,
                        i18n::tr(s.lang, "暂无统计数据", "No data yet"),
                        pad_x,
                        tbl_y + hdr_h,
                        pad_x + inner_w,
                        tbl_y + tbl_h,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                } else {
                    for (idx, (name, b)) in rows.into_iter().take(max_rows).enumerate() {
                        let ry = tbl_y + hdr_h + sc(3) + (idx as i32) * row_h;
                        let disp_name = if is_models {
                            name.as_str()
                        } else {
                            i18n::localized_provider_label(s.lang, name)
                        };
                        let req_s = b.requests.to_string();
                        let in_s = usage::format_token_count(b.prompt_tokens);
                        let out_s = usage::format_token_count(b.completion_tokens);
                        let tot_s = usage::format_token_count(b.total_tokens);
                        for (c0, c1, val, align) in [
                            (0.00, 0.38, disp_name, DT_LEFT),
                            (0.38, 0.50, req_s.as_str(), DT_RIGHT),
                            (0.50, 0.66, in_s.as_str(), DT_RIGHT),
                            (0.66, 0.82, out_s.as_str(), DT_RIGHT),
                            (0.82, 1.00, tot_s.as_str(), DT_RIGHT),
                        ] {
                            let cl = pad_x + ((inner_w as f64) * c0) as i32;
                            let cr = pad_x + ((inner_w as f64) * c1) as i32 - sc(4);
                            let _ = SelectObject(hdc, s.font_small.into());
                            SetTextColor(hdc, s.palette.text);
                            draw_text_line(
                                hdc,
                                val,
                                cl,
                                ry,
                                cr,
                                ry + row_h,
                                align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                            );
                        }
                    }
                }
            }
        }

        let _ = SelectObject(hdc, ob);
        let _ = SelectObject(hdc, op);
        let _ = DeleteObject(surf_br.into());
        let _ = DeleteObject(border_pen.into());
    }
}

fn draw_label(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &str,
    x: i32,
    y: i32,
    max_w: i32,
    dpi: u32,
) {
    let h = scale_px(22, dpi);
    draw_text_line(
        hdc,
        text,
        x,
        y,
        x + max_w.max(60),
        y + h,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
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
    let mut rc = RECT {
        left,
        top,
        right,
        bottom,
    };
    let mut wide = win_util::to_wide_null(text);
    unsafe {
        DrawTextW(hdc, &mut wide, &mut rc, flags | DT_NOPREFIX);
    }
}

fn paint_settings_control(dis: &DRAWITEMSTRUCT, s: &SettingsState) {
    let id = dis.CtlID as usize;
    let rc = dis.rcItem;
    let hdc = dis.hDC;
    let hovered = is_control_hovered(dis.hwndItem);
    let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);

    // 1. Sidebar navigation tabs
    if matches!(
        id,
        ID_TAB_API
            | ID_TAB_TRIGGER
            | ID_TAB_CONTEXT
            | ID_TAB_FILTER
            | ID_TAB_TEMPLATES
            | ID_TAB_USAGE
    ) {
        let active = (s.active_tab as usize) == (id - ID_TAB_API);
        let bg = if active {
            s.palette.accent_soft
        } else if hovered || pressed {
            s.palette.btn_hover
        } else {
            s.palette.sidebar_bg
        };
        let fg = if active { s.palette.text } else { s.palette.text_muted };
        paint_rounded_btn(hdc, &rc, bg, bg, fg, s.palette.sidebar_bg, if active { s.font_bold } else { s.font_body }, sc(8), dis.hwndItem, true, sc(16));
        if id == ID_TAB_USAGE {
            let (_, today_date, _, _) = usage::local_now();
            let (today_bucket, _) = s.usage_store.today_stats(&today_date);
            if today_bucket.total_tokens > 0 {
                let badge = match s.lang {
                    Lang::Zh => format!("今日 {}", usage::format_token_count(today_bucket.total_tokens)),
                    Lang::En => usage::format_token_count(today_bucket.total_tokens),
                };
                unsafe {
                    SetBkMode(hdc, TRANSPARENT);
                    SetTextColor(hdc, if active { s.palette.accent } else { s.palette.text_muted });
                    let old_f = SelectObject(hdc, s.font_small.into());
                    draw_text_line(
                        hdc,
                        &badge,
                        rc.left + sc(78),
                        rc.top,
                        rc.right - sc(10),
                        rc.bottom,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                    );
                    let _ = SelectObject(hdc, old_f);
                }
            }
        }
        if active {
            let pill_rc = RECT {
                left: rc.left + sc(4),
                top: rc.top + sc(8),
                right: rc.left + sc(7),
                bottom: rc.bottom - sc(8),
            };
            unsafe {
                let br = CreateSolidBrush(s.palette.accent);
                let pen = CreatePen(PS_SOLID, 1, s.palette.accent);
                let ob = SelectObject(hdc, br.into());
                let op = SelectObject(hdc, pen.into());
                let _ = RoundRect(hdc, pill_rc.left, pill_rc.top, pill_rc.right, pill_rc.bottom, sc(3), sc(3));
                let _ = SelectObject(hdc, ob);
                let _ = SelectObject(hdc, op);
                let _ = DeleteObject(br.into());
                let _ = DeleteObject(pen.into());
            }
        }
        return;
    }

    // 2. Toggle switches
    if matches!(
        id,
        ID_SW_ENABLED | ID_SW_DELIMITER | ID_SW_CTX_ENABLED | ID_SW_CTX_GIT | ID_SW_CTX_MEM
    ) {
        let on = match id {
            ID_SW_ENABLED => s.working_cfg.trigger.enabled,
            ID_SW_DELIMITER => s.working_cfg.trigger.only_after_delimiter,
            ID_SW_CTX_ENABLED => s.working_cfg.context.enabled,
            ID_SW_CTX_GIT => s.working_cfg.context.include_git_focus,
            ID_SW_CTX_MEM => s.working_cfg.context.include_session_memory,
            _ => false,
        };
        let bg = if hovered { s.palette.surface_alt } else { s.palette.surface };
        paint_rounded_btn(
            hdc,
            &rc,
            bg,
            s.palette.border,
            s.palette.text,
            s.palette.bg,
            s.font_body,
            sc(8),
            dis.hwndItem,
            true,
            sc(14),
        );

        let track_w = sc(38);
        let track_h = sc(20);
        let tx = rc.right - sc(14) - track_w;
        let ty = rc.top + (rc.bottom - rc.top - track_h) / 2;
        let track_col = if on { s.palette.accent } else { s.palette.switch_off };
        let knob_sz = sc(14);
        let kx = if on {
            tx + track_w - knob_sz - sc(3)
        } else {
            tx + sc(3)
        };
        let ky = ty + (track_h - knob_sz) / 2;

        unsafe {
            let tb = CreateSolidBrush(track_col);
            let tp = CreatePen(PS_SOLID, 1, track_col);
            let ob = SelectObject(hdc, tb.into());
            let op = SelectObject(hdc, tp.into());
            let _ = RoundRect(hdc, tx, ty, tx + track_w, ty + track_h, track_h, track_h);

            let kb = CreateSolidBrush(s.palette.accent_text);
            let kp = CreatePen(PS_SOLID, 1, s.palette.accent_text);
            let _ = SelectObject(hdc, kb.into());
            let _ = SelectObject(hdc, kp.into());
            let _ = RoundRect(hdc, kx, ky, kx + knob_sz, ky + knob_sz, knob_sz, knob_sz);

            let _ = SelectObject(hdc, ob);
            let _ = SelectObject(hdc, op);
            let _ = DeleteObject(tb.into());
            let _ = DeleteObject(tp.into());
            let _ = DeleteObject(kb.into());
            let _ = DeleteObject(kp.into());
        }
        return;
    }

    // 3. Segmented pill controls
    let seg_active = match id {
        ID_SEG_WAND_BR => Some(s.working_cfg.trigger.wand_position == WandPosition::BottomRight),
        ID_SEG_WAND_TR => Some(s.working_cfg.trigger.wand_position == WandPosition::TopRight),
        ID_SEG_THEME_SYS => Some(s.working_cfg.ui.theme == ThemeMode::System),
        ID_SEG_THEME_DARK => Some(s.working_cfg.ui.theme == ThemeMode::Dark),
        ID_SEG_THEME_LIGHT => Some(s.working_cfg.ui.theme == ThemeMode::Light),
        ID_SEG_LANG_AUTO => Some(s.working_cfg.ui.language == LanguageMode::Auto),
        ID_SEG_LANG_ZH => Some(s.working_cfg.ui.language == LanguageMode::Zh),
        ID_SEG_LANG_EN => Some(s.working_cfg.ui.language == LanguageMode::En),
        ID_SEG_FILTER_WHITE => Some(s.last_filter_mode == FilterMode::Whitelist),
        ID_SEG_FILTER_BLACK => Some(s.last_filter_mode == FilterMode::Blacklist),
        ID_SEG_FILTER_ALL => Some(s.last_filter_mode == FilterMode::All),
        ID_USAGE_VIEW_LOGS => Some(s.usage_view == UsageView::Logs),
        ID_USAGE_VIEW_MODELS => Some(s.usage_view == UsageView::Models),
        ID_USAGE_VIEW_PROVIDERS => Some(s.usage_view == UsageView::Providers),
        _ => None,
    };
    if let Some(active) = seg_active {
        let bg = if active {
            s.palette.accent_soft
        } else if hovered || pressed {
            s.palette.btn_hover
        } else {
            s.palette.btn_bg
        };
        let border = if active { s.palette.accent } else { s.palette.border };
        let fg = s.palette.text;
        paint_rounded_btn(
            hdc,
            &rc,
            bg,
            border,
            fg,
            s.palette.bg,
            if active { s.font_bold } else { s.font_body },
            sc(7),
            dis.hwndItem,
            false,
            0,
        );
        return;
    }

    // 4. Sidebar GitHub Star promo card
    if id == ID_BTN_GITHUB_STAR {
        let bg = if hovered || pressed {
            s.palette.surface_alt
        } else {
            s.palette.surface
        };
        let border = if hovered || pressed {
            s.palette.accent
        } else {
            s.palette.border
        };
        let gold = if s.palette.is_dark {
            COLORREF(0x0024_BFFB)
        } else {
            COLORREF(0x000B_9EF5)
        };
        unsafe {
            let outer = CreateSolidBrush(s.palette.sidebar_bg);
            FillRect(hdc, &rc, outer);
            let _ = DeleteObject(outer.into());

            let card_br = CreateSolidBrush(bg);
            let card_pen = CreatePen(PS_SOLID, 1, border);
            let ob = SelectObject(hdc, card_br.into());
            let op = SelectObject(hdc, card_pen.into());
            let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, sc(9), sc(9));

            let badge_sz = sc(24);
            let bx = rc.left + sc(8);
            let by = rc.top + (rc.bottom - rc.top - badge_sz) / 2;
            let badge_br = CreateSolidBrush(s.palette.badge_bg);
            let badge_pen = CreatePen(PS_SOLID, 1, s.palette.badge_bg);
            let _ = SelectObject(hdc, badge_br.into());
            let _ = SelectObject(hdc, badge_pen.into());
            let _ = RoundRect(hdc, bx, by, bx + badge_sz, by + badge_sz, sc(7), sc(7));

            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, gold);
            let old_f = SelectObject(hdc, s.font_heading.into());
            draw_text_line(hdc, "★", bx, by - sc(1), bx + badge_sz, by + badge_sz, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

            let tx = bx + badge_sz + sc(7);
            let tr = rc.right - sc(6);
            let mid_y = rc.top + (rc.bottom - rc.top) / 2;
            let _ = SelectObject(hdc, s.font_bold.into());
            SetTextColor(hdc, s.palette.text);
            draw_text_line(
                hdc,
                i18n::tr(s.lang, "GitHub 开源", "GitHub Repo"),
                tx,
                rc.top + sc(7),
                tr,
                mid_y + sc(1),
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );

            let _ = SelectObject(hdc, s.font_small.into());
            SetTextColor(hdc, s.palette.text_muted);
            draw_text_line(
                hdc,
                i18n::tr(s.lang, "喜欢就给个 Star →", "Star if you like it →"),
                tx,
                mid_y - sc(1),
                tr,
                rc.bottom - sc(6),
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );

            let _ = SelectObject(hdc, old_f);
            let _ = SelectObject(hdc, ob);
            let _ = SelectObject(hdc, op);
            let _ = DeleteObject(badge_br.into());
            let _ = DeleteObject(badge_pen.into());
            let _ = DeleteObject(card_br.into());
            let _ = DeleteObject(card_pen.into());
        }
        return;
    }

    // 5. Primary Save button vs Sidebar config button vs standard buttons
    let is_primary = id == ID_BTN_SAVE;
    let is_sidebar_btn = id == ID_BTN_OPEN_CONFIG;
    let outer_bg = if is_sidebar_btn { s.palette.sidebar_bg } else { s.palette.bg };
    let (bg, border, fg) = if is_primary {
        let b = if hovered || pressed { s.palette.accent_hover } else { s.palette.accent };
        (b, b, s.palette.accent_text)
    } else {
        let b = if hovered || pressed { s.palette.btn_hover } else { s.palette.btn_bg };
        (b, s.palette.border, s.palette.text)
    };

    paint_rounded_btn(
        hdc,
        &rc,
        bg,
        border,
        fg,
        outer_bg,
        if is_primary { s.font_bold } else { s.font_small },
        sc(7),
        dis.hwndItem,
        false,
        0,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_rounded_btn(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    rc: &RECT,
    bg: COLORREF,
    border: COLORREF,
    fg: COLORREF,
    outer_bg: COLORREF,
    font: HFONT,
    radius: i32,
    hwnd_item: HWND,
    left_align: bool,
    left_pad: i32,
) {
    unsafe {
        let outer = CreateSolidBrush(outer_bg);
        FillRect(hdc, rc, outer);
        let _ = DeleteObject(outer.into());

        let brush = CreateSolidBrush(bg);
        let pen: HPEN = CreatePen(PS_SOLID, 1, border);
        let old_b = SelectObject(hdc, brush.into());
        let old_p = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);

        let len = GetWindowTextLengthW(hwnd_item);
        if len > 0 {
            let mut buf = vec![0u16; (len as usize) + 2];
            let read = GetWindowTextW(hwnd_item, &mut buf);
            if read > 0 {
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, fg);
                let old_f = SelectObject(hdc, font.into());
                let mut text_rc = *rc;
                let fmt = if left_align {
                    text_rc.left += left_pad;
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX
                } else {
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX
                };
                DrawTextW(hdc, &mut buf[..read as usize], &mut text_rc, fmt);
                let _ = SelectObject(hdc, old_f);
            }
        }

        let _ = SelectObject(hdc, old_b);
        let _ = SelectObject(hdc, old_p);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}
