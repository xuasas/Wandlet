mod tab_api;
mod tab_context;
mod tab_filter;
mod tab_history;
mod tab_templates;
mod tab_trigger;
mod tab_usage;

use std::path::PathBuf;
use std::ptr;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FillRect, HBRUSH, HFONT, HPEN, InvalidateRect, PAINTSTRUCT,
    PS_SOLID, RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow, RoundRect, SRCCOPY,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, ODS_SELECTED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_OWNERDRAW, CreateWindowExW, DI_NORMAL, DefWindowProcW, DestroyIcon, DestroyWindow,
    DrawIconEx, ES_AUTOHSCROLL, ES_MULTILINE, ES_WANTRETURN, GWLP_USERDATA, GetClientRect,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, HICON, HMENU, ICON_BIG, ICON_SMALL,
    IDC_ARROW, LoadCursorW, MB_ICONWARNING, MB_OK, MessageBoxW, PostMessageW, RegisterClassExW,
    SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLOREDIT, WM_DPICHANGED, WM_DRAWITEM, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MOUSEWHEEL, WM_NCCREATE, WM_PAINT, WM_SETFONT, WM_SETICON, WM_SIZE, WNDCLASSEXW,
    WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_EX_CONTROLPARENT, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, w};

use crate::config::{self, ApiProtocol, AppConfig, FilterMode, LanguageMode, ThemeMode, WandPosition};
use crate::error::{Result, WandletError};
use crate::history::HistoryStore;
use crate::i18n::{self, Lang};
use crate::state::scale_px;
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
pub const WM_APP_SETTINGS_CHECK_UPDATE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 52;
pub const WM_APP_SETTINGS_HISTORY_UPDATED: u32 =
    windows::Win32::UI::WindowsAndMessaging::WM_APP + 53;

// Sidebar tab IDs
pub(super) const ID_TAB_API: usize = 200;
pub(super) const ID_TAB_TRIGGER: usize = 201;
pub(super) const ID_TAB_CONTEXT: usize = 202;
pub(super) const ID_TAB_FILTER: usize = 203;
pub(super) const ID_TAB_TEMPLATES: usize = 204;
pub(super) const ID_TAB_HISTORY: usize = 205;
pub(super) const ID_TAB_USAGE: usize = 206;

// Footer / global IDs
pub(super) const ID_BTN_OPEN_CONFIG: usize = 260;
pub(super) const ID_BTN_CANCEL: usize = 261;
pub(super) const ID_BTN_SAVE: usize = 262;
pub(super) const ID_BTN_GITHUB_STAR: usize = 263;
pub(super) const ID_BTN_LANG_QUICK: usize = 264;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Api = 0,
    Trigger = 1,
    Context = 2,
    Filter = 3,
    Templates = 4,
    History = 5,
    Usage = 6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UsageView {
    Logs = 0,
    Models = 1,
    Providers = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UsageRange {
    Today24h = 0,
    Days7 = 1,
    Days30 = 2,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CardBox {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub(super) struct SettingsState {
    pub controller_hwnd: HWND,
    pub config_path: PathBuf,
    pub working_cfg: AppConfig,
    pub lang: Lang,
    pub usage_store: UsageStore,
    pub history_store: HistoryStore,
    pub active_tab: SettingsTab,
    pub usage_view: UsageView,
    pub usage_range: UsageRange,
    pub usage_scroll: usize,
    pub history_scroll: usize,
    pub history_selected_id: Option<u64>,
    pub history_list_rect: RECT,
    pub history_row_h: i32,
    pub usage_table_rect: RECT,
    pub active_tmpl_idx: usize,
    pub active_profile_idx: usize,
    pub last_filter_mode: FilterMode,
    pub show_api_key: bool,
    pub fetching_models: bool,
    pub fetched_models: Vec<String>,
    pub recording_hotkey: bool,
    pub autostart_enabled: bool,
    pub test_status: String,
    pub test_is_error: Option<bool>,
    pub update_status: String,
    pub update_is_error: Option<bool>,
    pub dpi: u32,
    pub palette: ThemePalette,
    pub icon: HICON,
    pub font_metric: HFONT,
    pub font_title: HFONT,
    pub font_heading: HFONT,
    pub font_body: HFONT,
    pub font_bold: HFONT,
    pub font_small: HFONT,
    pub brush_bg: HBRUSH,
    pub brush_sidebar: HBRUSH,
    pub brush_surface: HBRUSH,
    pub brush_input: HBRUSH,

    // Sidebar / Header / Footer
    pub btn_tabs: [HWND; 7],
    pub btn_github_star: HWND,
    pub btn_open_config: HWND,
    pub btn_lang_quick: HWND,
    pub btn_cancel: HWND,
    pub btn_save: HWND,

    // Tab 0: API
    pub btn_prof_pick: HWND,
    pub btn_prof_add: HWND,
    pub btn_prof_del: HWND,
    pub edit_prof_name: HWND,
    pub seg_proto_openai: HWND,
    pub seg_proto_anthropic: HWND,
    pub seg_proto_gemini: HWND,
    pub btn_preset_openai: HWND,
    pub btn_preset_deepseek: HWND,
    pub btn_preset_qwen: HWND,
    pub btn_preset_claude: HWND,
    pub btn_preset_gemini: HWND,
    pub btn_preset_ollama: HWND,
    pub edit_base_url: HWND,
    pub edit_api_key: HWND,
    pub btn_toggle_key: HWND,
    pub edit_model: HWND,
    pub btn_fetch_models: HWND,
    pub btn_pick_model: HWND,
    pub edit_temp: HWND,
    pub edit_timeout: HWND,
    pub edit_price_in: HWND,
    pub edit_price_out: HWND,
    pub edit_currency: HWND,
    pub edit_headers: HWND,
    pub btn_test_conn: HWND,

    // Tab 1: Trigger & Appearance
    pub sw_enabled: HWND,
    pub sw_delimiter: HWND,
    pub sw_selection_first: HWND,
    pub sw_autostart: HWND,
    pub edit_debounce: HWND,
    pub edit_min_chars: HWND,
    pub edit_hotkey: HWND,
    pub btn_record_hotkey: HWND,
    pub seg_wand_br: HWND,
    pub seg_wand_tr: HWND,
    pub seg_theme_sys: HWND,
    pub seg_theme_dark: HWND,
    pub seg_theme_light: HWND,
    pub seg_lang_auto: HWND,
    pub seg_lang_zh: HWND,
    pub seg_lang_en: HWND,
    pub btn_check_update: HWND,

    // Tab 2: Context & Privacy
    pub sw_ctx_enabled: HWND,
    pub sw_ctx_git: HWND,
    pub sw_ctx_mem: HWND,
    pub sw_auto_route: HWND,
    pub sw_redact: HWND,
    pub sw_dpapi: HWND,
    pub edit_ctx_turns: HWND,
    pub edit_ctx_pinned: HWND,
    pub btn_ctx_browse_pinned: HWND,
    pub edit_ctx_roots: HWND,
    pub btn_ctx_add_root: HWND,

    // Tab 3: Filter
    pub seg_filter_white: HWND,
    pub seg_filter_black: HWND,
    pub seg_filter_all: HWND,
    pub btn_filter_running: HWND,
    pub edit_filter_list: HWND,

    // Tab 4: Templates
    pub btn_tmpl_pick: HWND,
    pub btn_tmpl_add: HWND,
    pub btn_tmpl_del: HWND,
    pub btn_tmpl_import: HWND,
    pub btn_tmpl_export: HWND,
    pub btn_tmpl_reset: HWND,
    pub edit_tmpl_name: HWND,
    pub edit_tmpl_sys: HWND,

    // Tab 5: History
    pub sw_history_enabled: HWND,
    pub edit_history_search: HWND,
    pub btn_history_copy_opt: HWND,
    pub btn_history_copy_orig: HWND,
    pub btn_history_pin: HWND,
    pub btn_history_del: HWND,
    pub btn_history_clear: HWND,

    // Tab 6: Usage
    pub btn_usage_logs: HWND,
    pub btn_usage_models: HWND,
    pub btn_usage_providers: HWND,
    pub btn_usage_24h: HWND,
    pub btn_usage_7d: HWND,
    pub btn_usage_30d: HWND,
    pub btn_usage_export: HWND,
    pub btn_usage_clear: HWND,

    pub paint_cards: Vec<CardBox>,
    pub status_rect: RECT,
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

        self.font_metric = create_ui_font(self.dpi, 20, true);
        self.font_title = create_ui_font(self.dpi, 16, true);
        self.font_heading = create_ui_font(self.dpi, 14, true);
        self.font_body = create_ui_font(self.dpi, 12, false);
        self.font_bold = create_ui_font(self.dpi, 12, true);
        self.font_small = create_ui_font(self.dpi, 11, false);
        self.brush_bg = unsafe { CreateSolidBrush(self.palette.bg) };
        self.brush_sidebar = unsafe { CreateSolidBrush(self.palette.sidebar_bg) };
        self.brush_surface = unsafe { CreateSolidBrush(self.palette.surface) };
        self.brush_input = unsafe { CreateSolidBrush(self.palette.input_bg) };
    }

    fn all_edit_hwnds(&self) -> Vec<HWND> {
        vec![
            self.edit_prof_name,
            self.edit_base_url,
            self.edit_api_key,
            self.edit_model,
            self.edit_temp,
            self.edit_timeout,
            self.edit_price_in,
            self.edit_price_out,
            self.edit_currency,
            self.edit_headers,
            self.edit_debounce,
            self.edit_min_chars,
            self.edit_hotkey,
            self.edit_ctx_turns,
            self.edit_ctx_pinned,
            self.edit_ctx_roots,
            self.edit_filter_list,
            self.edit_tmpl_name,
            self.edit_tmpl_sys,
            self.edit_history_search,
        ]
    }

    fn all_tab_controls(&self) -> Vec<HWND> {
        vec![
            self.btn_prof_pick,
            self.btn_prof_add,
            self.btn_prof_del,
            self.edit_prof_name,
            self.seg_proto_openai,
            self.seg_proto_anthropic,
            self.seg_proto_gemini,
            self.btn_preset_openai,
            self.btn_preset_deepseek,
            self.btn_preset_qwen,
            self.btn_preset_claude,
            self.btn_preset_gemini,
            self.btn_preset_ollama,
            self.edit_base_url,
            self.edit_api_key,
            self.btn_toggle_key,
            self.edit_model,
            self.btn_fetch_models,
            self.btn_pick_model,
            self.edit_temp,
            self.edit_timeout,
            self.edit_price_in,
            self.edit_price_out,
            self.edit_currency,
            self.edit_headers,
            self.btn_test_conn,
            self.sw_enabled,
            self.sw_delimiter,
            self.sw_selection_first,
            self.sw_autostart,
            self.edit_debounce,
            self.edit_min_chars,
            self.edit_hotkey,
            self.btn_record_hotkey,
            self.seg_wand_br,
            self.seg_wand_tr,
            self.seg_theme_sys,
            self.seg_theme_dark,
            self.seg_theme_light,
            self.seg_lang_auto,
            self.seg_lang_zh,
            self.seg_lang_en,
            self.btn_check_update,
            self.sw_ctx_enabled,
            self.sw_ctx_git,
            self.sw_ctx_mem,
            self.sw_auto_route,
            self.sw_redact,
            self.sw_dpapi,
            self.edit_ctx_turns,
            self.edit_ctx_pinned,
            self.btn_ctx_browse_pinned,
            self.edit_ctx_roots,
            self.btn_ctx_add_root,
            self.seg_filter_white,
            self.seg_filter_black,
            self.seg_filter_all,
            self.btn_filter_running,
            self.edit_filter_list,
            self.btn_tmpl_pick,
            self.btn_tmpl_add,
            self.btn_tmpl_del,
            self.btn_tmpl_import,
            self.btn_tmpl_export,
            self.btn_tmpl_reset,
            self.edit_tmpl_name,
            self.edit_tmpl_sys,
            self.sw_history_enabled,
            self.edit_history_search,
            self.btn_history_copy_opt,
            self.btn_history_copy_orig,
            self.btn_history_pin,
            self.btn_history_del,
            self.btn_history_clear,
            self.btn_usage_logs,
            self.btn_usage_models,
            self.btn_usage_providers,
            self.btn_usage_24h,
            self.btn_usage_7d,
            self.btn_usage_30d,
            self.btn_usage_export,
            self.btn_usage_clear,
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

/// On-demand modular Fluent Settings window created from tray/popup and destroyed when closed.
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
        history_store: HistoryStore,
        initial_tab: SettingsTab,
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

        // Center on the monitor containing the user's cursor.
        let (work, dpi) = win_util::monitor_work_area_and_dpi_at_cursor();
        let w = scale_px(880, dpi).min(work.width() - scale_px(32, dpi));
        let h = scale_px(640, dpi).min(work.height() - scale_px(32, dpi));
        let x = work.left + (work.width() - w) / 2;
        let y = work.top + (work.height() - h) / 2;

        let active_tmpl_idx = cfg
            .templates
            .iter()
            .position(|t| t.id == cfg.ui.active_template)
            .unwrap_or(0);
        let active_profile_idx = cfg
            .profiles
            .iter()
            .position(|p| p.id == cfg.active_profile)
            .unwrap_or(0);
        let last_filter_mode = cfg.filter.mode;
        let theme = cfg.ui.theme;
        let lang = i18n::resolve_lang(cfg.ui.language);
        let autostart_enabled = win_util::is_autostart_enabled();

        let mut state = Box::new(SettingsState {
            controller_hwnd,
            config_path,
            working_cfg: cfg,
            lang,
            usage_store,
            history_store,
            active_tab: initial_tab,
            usage_view: UsageView::Logs,
            usage_range: UsageRange::Today24h,
            usage_scroll: 0,
            history_scroll: 0,
            history_selected_id: None,
            history_list_rect: RECT::default(),
            history_row_h: 52,
            usage_table_rect: RECT::default(),
            active_tmpl_idx,
            active_profile_idx,
            last_filter_mode,
            show_api_key: false,
            fetching_models: false,
            fetched_models: Vec::new(),
            recording_hotkey: false,
            autostart_enabled,
            test_status: i18n::tr(
                lang,
                "可留空 Key 并在环境变量设置 WANDLET_API_KEY / OPENAI_API_KEY",
                "Leave Key blank to use WANDLET_API_KEY / OPENAI_API_KEY env var",
            )
            .to_owned(),
            test_is_error: None,
            update_status: format!("v{}", crate::updater::CURRENT_VERSION),
            update_is_error: None,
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
            btn_tabs: [HWND::default(); 7],
            btn_github_star: HWND::default(),
            btn_open_config: HWND::default(),
            btn_lang_quick: HWND::default(),
            btn_cancel: HWND::default(),
            btn_save: HWND::default(),
            btn_prof_pick: HWND::default(),
            btn_prof_add: HWND::default(),
            btn_prof_del: HWND::default(),
            edit_prof_name: HWND::default(),
            seg_proto_openai: HWND::default(),
            seg_proto_anthropic: HWND::default(),
            seg_proto_gemini: HWND::default(),
            btn_preset_openai: HWND::default(),
            btn_preset_deepseek: HWND::default(),
            btn_preset_qwen: HWND::default(),
            btn_preset_claude: HWND::default(),
            btn_preset_gemini: HWND::default(),
            btn_preset_ollama: HWND::default(),
            edit_base_url: HWND::default(),
            edit_api_key: HWND::default(),
            btn_toggle_key: HWND::default(),
            edit_model: HWND::default(),
            btn_fetch_models: HWND::default(),
            btn_pick_model: HWND::default(),
            edit_temp: HWND::default(),
            edit_timeout: HWND::default(),
            edit_price_in: HWND::default(),
            edit_price_out: HWND::default(),
            edit_currency: HWND::default(),
            edit_headers: HWND::default(),
            btn_test_conn: HWND::default(),
            sw_enabled: HWND::default(),
            sw_delimiter: HWND::default(),
            sw_selection_first: HWND::default(),
            sw_autostart: HWND::default(),
            edit_debounce: HWND::default(),
            edit_min_chars: HWND::default(),
            edit_hotkey: HWND::default(),
            btn_record_hotkey: HWND::default(),
            seg_wand_br: HWND::default(),
            seg_wand_tr: HWND::default(),
            seg_theme_sys: HWND::default(),
            seg_theme_dark: HWND::default(),
            seg_theme_light: HWND::default(),
            seg_lang_auto: HWND::default(),
            seg_lang_zh: HWND::default(),
            seg_lang_en: HWND::default(),
            btn_check_update: HWND::default(),
            sw_ctx_enabled: HWND::default(),
            sw_ctx_git: HWND::default(),
            sw_ctx_mem: HWND::default(),
            sw_auto_route: HWND::default(),
            sw_redact: HWND::default(),
            sw_dpapi: HWND::default(),
            edit_ctx_turns: HWND::default(),
            edit_ctx_pinned: HWND::default(),
            btn_ctx_browse_pinned: HWND::default(),
            edit_ctx_roots: HWND::default(),
            btn_ctx_add_root: HWND::default(),
            seg_filter_white: HWND::default(),
            seg_filter_black: HWND::default(),
            seg_filter_all: HWND::default(),
            btn_filter_running: HWND::default(),
            edit_filter_list: HWND::default(),
            btn_tmpl_pick: HWND::default(),
            btn_tmpl_add: HWND::default(),
            btn_tmpl_del: HWND::default(),
            btn_tmpl_import: HWND::default(),
            btn_tmpl_export: HWND::default(),
            btn_tmpl_reset: HWND::default(),
            edit_tmpl_name: HWND::default(),
            edit_tmpl_sys: HWND::default(),
            sw_history_enabled: HWND::default(),
            edit_history_search: HWND::default(),
            btn_history_copy_opt: HWND::default(),
            btn_history_copy_orig: HWND::default(),
            btn_history_pin: HWND::default(),
            btn_history_del: HWND::default(),
            btn_history_clear: HWND::default(),
            btn_usage_logs: HWND::default(),
            btn_usage_models: HWND::default(),
            btn_usage_providers: HWND::default(),
            btn_usage_24h: HWND::default(),
            btn_usage_7d: HWND::default(),
            btn_usage_30d: HWND::default(),
            btn_usage_export: HWND::default(),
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

        build_all_controls(hwnd, unsafe { &mut *state_ptr }, hinstance.into());
        layout_settings_controls(hwnd, unsafe { &mut *state_ptr });

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }

        Ok(Self { hwnd, state_ptr })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn focus(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn switch_tab(&self, tab: SettingsTab) {
        let state = unsafe { &mut *self.state_ptr };
        state.active_tab = tab;
        layout_settings_controls(self.hwnd, state);
        redraw_all(self.hwnd);
    }

    pub fn set_test_status(&self, res: std::result::Result<String, String>) {
        let state = unsafe { &mut *self.state_ptr };
        match res {
            Ok(msg) => {
                state.test_status = msg;
                state.test_is_error = Some(false);
            }
            Err(err) => {
                state.test_status = match state.lang {
                    Lang::Zh => format!("测试失败：{err}"),
                    Lang::En => format!("Test failed: {err}"),
                };
                state.test_is_error = Some(true);
            }
        }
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
                write_text(state.btn_pick_model, &pick_txt);
                unsafe {
                    let _ = InvalidateRect(Some(state.btn_pick_model), None, false);
                }
                state.test_status = match state.lang {
                    Lang::Zh => format!("已获取 {count} 个可用模型：点击「选择」快速选用，也可输入关键词筛选。"),
                    Lang::En => format!("Fetched {count} models: click Pick or type a filter keyword."),
                };
                state.test_is_error = Some(false);
                unsafe {
                    let _ = InvalidateRect(Some(self.hwnd), Some(&state.status_rect), false);
                }
                if state.active_tab == SettingsTab::Api && !state.fetched_models.is_empty() {
                    tab_api::show_model_picker(self.hwnd, state);
                }
            }
            Err(err) => {
                state.test_status = match state.lang {
                    Lang::Zh => format!("获取模型列表失败：{err}（仍可手动输入）"),
                    Lang::En => format!("Failed to fetch models: {err} (manual input works)"),
                };
                state.test_is_error = Some(true);
                unsafe {
                    let _ = InvalidateRect(Some(self.hwnd), Some(&state.status_rect), false);
                }
            }
        }
    }

    pub fn set_update_status(&self, res: std::result::Result<String, String>) {
        let state = unsafe { &mut *self.state_ptr };
        match res {
            Ok(msg) => {
                state.update_status = msg;
                state.update_is_error = Some(false);
            }
            Err(err) => {
                state.update_status = err;
                state.update_is_error = Some(true);
            }
        }
        redraw_all(self.hwnd);
    }

    pub fn update_usage(&self, store: UsageStore) {
        let state = unsafe { &mut *self.state_ptr };
        state.usage_store = store;
        if state.active_tab == SettingsTab::Usage {
            redraw_all(self.hwnd);
        }
    }

    pub fn update_history(&self, store: HistoryStore) {
        let state = unsafe { &mut *self.state_ptr };
        state.history_store = store;
        if state.active_tab == SettingsTab::History {
            redraw_all(self.hwnd);
        }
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

pub(super) fn make_btn(
    hwnd: HWND,
    hinstance: windows::Win32::Foundation::HINSTANCE,
    id: usize,
    text: &str,
) -> HWND {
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
}

pub(super) fn make_edit(
    hwnd: HWND,
    hinstance: windows::Win32::Foundation::HINSTANCE,
    s: &SettingsState,
    id: usize,
    text: &str,
    multiline: bool,
) -> HWND {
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
}

pub(super) fn read_text(hwnd: HWND) -> String {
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

pub(super) fn write_text(hwnd: HWND, text: &str) {
    let win = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let wide = win_util::to_wide_null(&win);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

pub(super) fn place_single_edit(
    ed: HWND,
    x: i32,
    y: i32,
    ew: i32,
    card_h: i32,
    d: u32,
    cards: &mut Vec<CardBox>,
) {
    let sc = |v: i32| scale_px(v, d);
    cards.push(CardBox {
        left: x,
        top: y,
        right: x + ew,
        bottom: y + card_h,
    });
    let inner_h = sc(19);
    let inner_y = y + (card_h - inner_h) / 2;
    unsafe {
        let _ = SetWindowPos(ed, None, x + sc(4), inner_y, (ew - sc(8)).max(24), inner_h, SWP_NOZORDER);
        let _ = ShowWindow(ed, SW_SHOW);
    }
}

pub(super) fn place_multi_edit(
    ed: HWND,
    x: i32,
    y: i32,
    ew: i32,
    eh: i32,
    d: u32,
    cards: &mut Vec<CardBox>,
) {
    let sc = |v: i32| scale_px(v, d);
    cards.push(CardBox {
        left: x,
        top: y,
        right: x + ew,
        bottom: y + eh,
    });
    unsafe {
        let _ = SetWindowPos(ed, None, x + sc(6), y + sc(6), (ew - sc(12)).max(40), (eh - sc(12)).max(40), SWP_NOZORDER);
        let _ = ShowWindow(ed, SW_SHOW);
    }
}

pub(super) fn redraw_all(hwnd: HWND) {
    unsafe {
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW);
    }
}

pub(super) fn draw_label(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &str,
    x: i32,
    y: i32,
    max_w: i32,
    dpi: u32,
) {
    let h = scale_px(20, dpi);
    draw_text_line(
        hdc,
        text,
        x,
        y,
        x + max_w.max(40),
        y + h,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

pub(super) fn draw_text_line(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &str,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let mut rc = RECT { left, top, right, bottom };
    let mut wide = win_util::to_wide_null(text);
    unsafe {
        DrawTextW(hdc, &mut wide, &mut rc, flags | DT_NOPREFIX);
    }
}

fn build_all_controls(
    hwnd: HWND,
    s: &mut SettingsState,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) {
    let lang = s.lang;
    s.btn_tabs = [
        make_btn(hwnd, hinstance, ID_TAB_API, i18n::tr(lang, "模型与接口", "Model & API")),
        make_btn(hwnd, hinstance, ID_TAB_TRIGGER, i18n::tr(lang, "触发与外观", "Trigger & UI")),
        make_btn(hwnd, hinstance, ID_TAB_CONTEXT, i18n::tr(lang, "上下文与隐私", "Context & Privacy")),
        make_btn(hwnd, hinstance, ID_TAB_FILTER, i18n::tr(lang, "应用过滤", "App Filter")),
        make_btn(hwnd, hinstance, ID_TAB_TEMPLATES, i18n::tr(lang, "提示词模板", "Templates")),
        make_btn(hwnd, hinstance, ID_TAB_HISTORY, i18n::tr(lang, "历史记录", "History")),
        make_btn(hwnd, hinstance, ID_TAB_USAGE, i18n::tr(lang, "用量统计", "Usage")),
    ];
    s.btn_github_star = make_btn(hwnd, hinstance, ID_BTN_GITHUB_STAR, "GitHub");
    s.btn_open_config = make_btn(hwnd, hinstance, ID_BTN_OPEN_CONFIG, i18n::tr(lang, "打开 config.toml", "Open config.toml"));
    s.btn_lang_quick = make_btn(hwnd, hinstance, ID_BTN_LANG_QUICK, i18n::tr(lang, "切换 EN", "Switch 中文"));
    s.btn_cancel = make_btn(hwnd, hinstance, ID_BTN_CANCEL, i18n::tr(lang, "取消", "Cancel"));
    s.btn_save = make_btn(hwnd, hinstance, ID_BTN_SAVE, i18n::tr(lang, "保存并应用", "Save & Apply"));

    tab_api::build_controls(hwnd, s, hinstance);
    tab_trigger::build_controls(hwnd, s, hinstance);
    tab_context::build_controls(hwnd, s, hinstance);
    tab_filter::build_controls(hwnd, s, hinstance);
    tab_templates::build_controls(hwnd, s, hinstance);
    tab_history::build_controls(hwnd, s, hinstance);
    tab_usage::build_controls(hwnd, s, hinstance);
}

fn layout_settings_controls(hwnd: HWND, s: &mut SettingsState) {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc).is_err() } {
        return;
    }
    let w = (rc.right - rc.left).max(480);
    let h = (rc.bottom - rc.top).max(420);
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);

    let sidebar_w = sc(196);
    let footer_h = sc(54);
    let pad = sc(24);
    let content_x = sidebar_w + pad;
    let content_w = (w - content_x - pad).max(240);

    let mut tab_y = sc(74);
    for btn in s.btn_tabs {
        unsafe {
            let _ = SetWindowPos(btn, None, sc(12), tab_y, sidebar_w - sc(24), sc(34), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
        tab_y += sc(38);
    }
    unsafe {
        let _ = SetWindowPos(s.btn_github_star, None, sc(14), h - sc(132), sidebar_w - sc(28), sc(50), SWP_NOZORDER);
        let _ = ShowWindow(s.btn_github_star, SW_SHOW);
        let _ = SetWindowPos(s.btn_open_config, None, sc(14), h - sc(46), sidebar_w - sc(28), sc(30), SWP_NOZORDER);
        let _ = ShowWindow(s.btn_open_config, SW_SHOW);
    }

    let lang_w = sc(86);
    let btn_y = h - (footer_h + sc(32)) / 2;
    let save_w = sc(112);
    let cancel_w = sc(76);
    unsafe {
        let _ = SetWindowPos(s.btn_lang_quick, None, w - pad - lang_w, sc(20), lang_w, sc(28), SWP_NOZORDER);
        let _ = ShowWindow(s.btn_lang_quick, SW_SHOW);
        let _ = SetWindowPos(s.btn_save, None, w - pad - save_w, btn_y, save_w, sc(32), SWP_NOZORDER);
        let _ = SetWindowPos(s.btn_cancel, None, w - pad - save_w - sc(10) - cancel_w, btn_y, cancel_w, sc(32), SWP_NOZORDER);
    }

    for c in s.all_tab_controls() {
        unsafe {
            let _ = ShowWindow(c, SW_HIDE);
        }
    }
    s.paint_cards.clear();
    s.status_rect = RECT::default();

    let body_top = sc(76);
    let bottom = h - footer_h - sc(12);
    match s.active_tab {
        SettingsTab::Api => tab_api::layout(s, content_x, content_w, body_top, bottom),
        SettingsTab::Trigger => tab_trigger::layout(s, content_x, content_w, body_top, bottom),
        SettingsTab::Context => tab_context::layout(s, content_x, content_w, body_top, bottom),
        SettingsTab::Filter => tab_filter::layout(s, content_x, content_w, body_top, bottom),
        SettingsTab::Templates => tab_templates::layout(s, content_x, content_w, body_top, bottom),
        SettingsTab::History => tab_history::layout(s, content_x, content_w, body_top, bottom),
        SettingsTab::Usage => tab_usage::layout(s, content_x, content_w, body_top, bottom),
    }
}

fn collect_and_save_all(s: &mut SettingsState) -> std::result::Result<(), String> {
    tab_api::save_current_profile_edits(s);
    tab_filter::save_edit_to_filter_list(s);
    tab_templates::save_current_template_edits(s);

    let hotkey = read_text(s.edit_hotkey).trim().to_owned();
    if let Err(e) = config::parse_hotkey(&hotkey) {
        return Err(match s.lang {
            Lang::Zh => format!("全局热键无效：{e}"),
            Lang::En => format!("Invalid global hotkey: {e}"),
        });
    }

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
    if let Some(p) = s.working_cfg.profiles.get(s.active_profile_idx).cloned() {
        s.working_cfg.set_active_profile(&p.id);
    }

    let _ = win_util::set_autostart_enabled(s.autostart_enabled);

    s.working_cfg.normalize();
    config::save(&s.config_path, &s.working_cfg).map_err(|e| e.to_string())?;
    Ok(())
}

fn apply_live_language(hwnd: HWND, s: &mut SettingsState) {
    let lang = s.lang;
    write_text(hwnd, i18n::tr(lang, "Wandlet 设置", "Wandlet Settings"));
    let tab_labels = [
        i18n::tr(lang, "模型与接口", "Model & API"),
        i18n::tr(lang, "触发与外观", "Trigger & UI"),
        i18n::tr(lang, "上下文与隐私", "Context & Privacy"),
        i18n::tr(lang, "应用过滤", "App Filter"),
        i18n::tr(lang, "提示词模板", "Templates"),
        i18n::tr(lang, "历史记录", "History"),
        i18n::tr(lang, "用量统计", "Usage"),
    ];
    for (btn, lbl) in s.btn_tabs.iter().zip(tab_labels) {
        write_text(*btn, lbl);
    }
    write_text(s.btn_open_config, i18n::tr(lang, "打开 config.toml", "Open config.toml"));
    write_text(s.btn_lang_quick, i18n::tr(lang, "切换 EN", "Switch 中文"));
    write_text(s.btn_cancel, i18n::tr(lang, "取消", "Cancel"));
    write_text(s.btn_save, i18n::tr(lang, "保存并应用", "Save & Apply"));

    tab_api::apply_language(s);
    tab_trigger::apply_language(s);
    tab_context::apply_language(s);
    tab_filter::apply_language(s);
    tab_templates::apply_language(s);
    tab_history::apply_language(s);
    tab_usage::apply_language(s);

    redraw_all(hwnd);
}

pub(super) fn apply_live_theme(hwnd: HWND, s: &mut SettingsState, theme: ThemeMode) {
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
            if wparam.0 as u16 == VK_ESCAPE.0 && !s.recording_hotkey {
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
                    SWP_NOACTIVATE | SWP_NOZORDER,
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
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as i32;
            match s.active_tab {
                SettingsTab::History => tab_history::on_wheel(hwnd, s, delta),
                SettingsTab::Usage => tab_usage::on_wheel(hwnd, s, delta),
                _ => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if s.active_tab == SettingsTab::History {
                tab_history::on_click(hwnd, s, x, y);
            }
            LRESULT(0)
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
            // IsDialogMessageW maps Esc -> IDCANCEL (2)
            if id == 2 && !s.recording_hotkey {
                unsafe {
                    let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_CLOSED, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            match id {
                ID_TAB_API..=ID_TAB_USAGE => {
                    s.recording_hotkey = false;
                    s.active_tab = match id {
                        ID_TAB_TRIGGER => SettingsTab::Trigger,
                        ID_TAB_CONTEXT => SettingsTab::Context,
                        ID_TAB_FILTER => SettingsTab::Filter,
                        ID_TAB_TEMPLATES => SettingsTab::Templates,
                        ID_TAB_HISTORY => SettingsTab::History,
                        ID_TAB_USAGE => SettingsTab::Usage,
                        _ => SettingsTab::Api,
                    };
                    layout_settings_controls(hwnd, s);
                    redraw_all(hwnd);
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
                _ => {
                    let _ = tab_api::handle_command(hwnd, s, id)
                        || tab_trigger::handle_command(hwnd, s, id)
                        || tab_context::handle_command(hwnd, s, id)
                        || tab_filter::handle_command(hwnd, s, id)
                        || tab_templates::handle_command(hwnd, s, id)
                        || tab_history::handle_command(hwnd, s, id, wparam)
                        || tab_usage::handle_command(hwnd, s, id);
                }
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
    let footer_h = sc(54);
    let pad = sc(24);
    let content_x = sidebar_w + pad;
    let content_w = (w - content_x - pad).max(240);
    let body_top = sc(76);
    let bottom = h - footer_h - sc(12);

    unsafe {
        let mem_dc = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem_dc, bmp.into());

        FillRect(mem_dc, &rc, s.brush_bg);
        let sb_rc = RECT { left: 0, top: 0, right: sidebar_w, bottom: h };
        FillRect(mem_dc, &sb_rc, s.brush_sidebar);

        let div_pen = CreatePen(PS_SOLID, 1, s.palette.border);
        let old_pen = SelectObject(mem_dc, div_pen.into());
        let _ = windows::Win32::Graphics::Gdi::MoveToEx(mem_dc, sidebar_w, 0, None);
        let _ = windows::Win32::Graphics::Gdi::LineTo(mem_dc, sidebar_w, h);
        let _ = windows::Win32::Graphics::Gdi::MoveToEx(mem_dc, sidebar_w, h - footer_h, None);
        let _ = windows::Win32::Graphics::Gdi::LineTo(mem_dc, w, h - footer_h);

        SetBkMode(mem_dc, TRANSPARENT);
        let icon_sz = sc(26);
        if !s.icon.is_invalid() {
            let _ = DrawIconEx(mem_dc, sc(18), sc(20), s.icon, icon_sz, icon_sz, 0, None, DI_NORMAL);
        }
        let old_font = SelectObject(mem_dc, s.font_heading.into());
        SetTextColor(mem_dc, s.palette.text);
        draw_text_line(mem_dc, "Wandlet", sc(52), sc(16), sidebar_w - sc(12), sc(36), DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let _ = SelectObject(mem_dc, s.font_small.into());
        SetTextColor(mem_dc, s.palette.text_muted);
        draw_text_line(mem_dc, i18n::tr(s.lang, "提示词优化器", "Prompt Optimizer"), sc(52), sc(34), sidebar_w - sc(12), sc(52), DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        let (ws_mb, priv_mb) = win_util::current_process_memory_mb();
        let mem_txt = match s.lang {
            Lang::Zh => format!("内存: {ws_mb:.1} MB · 私有 {priv_mb:.1} MB"),
            Lang::En => format!("RAM: {ws_mb:.1} MB · Priv {priv_mb:.1} MB"),
        };
        draw_text_line(mem_dc, &mem_txt, sc(14), h - sc(74), sidebar_w - sc(14), h - sc(52), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        let (title, subtitle) = match s.active_tab {
            SettingsTab::Api => (
                i18n::tr(s.lang, "模型与接口", "Model & API"),
                i18n::tr(s.lang, "多配置档管理，原生支持 OpenAI / Anthropic / Gemini 与自定义请求头", "Manage multi-profiles for OpenAI, Anthropic, Gemini & custom headers"),
            ),
            SettingsTab::Trigger => (
                i18n::tr(s.lang, "触发与外观", "Trigger & Appearance"),
                i18n::tr(s.lang, "防抖灵敏度、选区优先、热键录制、开机自启、主题与更新检查", "Debounce, selection-first, hotkey recorder, autostart, theme & updates"),
            ),
            SettingsTab::Context => (
                i18n::tr(s.lang, "上下文与隐私", "Context & Privacy"),
                i18n::tr(s.lang, "工程上下文感知、按应用自动路由、敏感信息脱敏与 DPAPI 加密", "Repo context, auto-routing, local secret redaction & DPAPI encryption"),
            ),
            SettingsTab::Filter => (
                i18n::tr(s.lang, "应用过滤规则", "Application Filter"),
                i18n::tr(s.lang, "控制后台魔法棒生效的应用范围，支持直接从运行窗口添加", "Control which apps trigger the wand, or pick from running windows"),
            ),
            SettingsTab::Templates => (
                i18n::tr(s.lang, "提示词模板", "Prompt Templates"),
                i18n::tr(s.lang, "管理系统指令，支持新建、导入/导出 JSON 与恢复默认", "Manage system prompts with unique IDs, JSON import/export & reset"),
            ),
            SettingsTab::History => (
                i18n::tr(s.lang, "历史记录", "Optimization History"),
                i18n::tr(s.lang, "检索、置顶、复制与管理本地优化历史（滚轮翻页）", "Search, pin, copy, and manage local optimization history (mouse wheel)"),
            ),
            SettingsTab::Usage => (
                i18n::tr(s.lang, "用量统计", "Usage Analytics"),
                i18n::tr(s.lang, "支持 24h / 7d / 30d 趋势图、费用估算、表格滚动与导出 CSV", "24h / 7d / 30d trends, cost estimates, scrollable logs & CSV export"),
            ),
        };
        let header_r = w - pad - sc(98);
        let _ = SelectObject(mem_dc, s.font_title.into());
        SetTextColor(mem_dc, s.palette.text);
        draw_text_line(mem_dc, title, content_x, sc(18), header_r, sc(44), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        let _ = SelectObject(mem_dc, s.font_small.into());
        SetTextColor(mem_dc, s.palette.text_muted);
        draw_text_line(mem_dc, subtitle, content_x, sc(44), header_r, sc(64), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        let radius = sc(8);
        let _ = SelectObject(mem_dc, s.brush_input.into());
        for card in &s.paint_cards {
            let _ = RoundRect(mem_dc, card.left, card.top, card.right, card.bottom, radius, radius);
        }

        let _ = SelectObject(mem_dc, s.font_bold.into());
        SetTextColor(mem_dc, s.palette.text);
        match s.active_tab {
            SettingsTab::Api => tab_api::paint(mem_dc, s, content_x, content_w, body_top),
            SettingsTab::Trigger => tab_trigger::paint(mem_dc, s, content_x, content_w, body_top),
            SettingsTab::Context => tab_context::paint(mem_dc, s, content_x, content_w, body_top),
            SettingsTab::Filter => tab_filter::paint(mem_dc, s, content_x, content_w, body_top),
            SettingsTab::Templates => tab_templates::paint(mem_dc, s, content_x, content_w, body_top),
            SettingsTab::History => tab_history::paint(mem_dc, s, content_x, content_w, body_top, bottom),
            SettingsTab::Usage => tab_usage::paint(mem_dc, s, content_x, content_w, body_top, bottom),
        }

        let _ = SelectObject(mem_dc, s.font_small.into());
        SetTextColor(mem_dc, s.palette.text_muted);
        draw_text_line(
            mem_dc,
            i18n::tr(s.lang, "点击“保存并应用”后立即热更新，无需重启", "Changes apply immediately when saved — no restart needed"),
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

fn paint_settings_control(dis: &DRAWITEMSTRUCT, s: &SettingsState) {
    let id = dis.CtlID as usize;
    let rc = dis.rcItem;
    let hdc = dis.hDC;
    let hovered = is_control_hovered(dis.hwndItem);
    let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);

    // 1. Sidebar navigation tabs
    if (ID_TAB_API..=ID_TAB_USAGE).contains(&id) {
        let active = (s.active_tab as usize) == (id - ID_TAB_API);
        let bg = if active {
            s.palette.accent_soft
        } else if hovered || pressed {
            s.palette.btn_hover
        } else {
            s.palette.sidebar_bg
        };
        let fg = if active { s.palette.text } else { s.palette.text_muted };
        paint_rounded_btn(
            hdc,
            &rc,
            bg,
            bg,
            fg,
            s.palette.sidebar_bg,
            if active { s.font_bold } else { s.font_body },
            sc(8),
            dis.hwndItem,
            true,
            sc(16),
        );
        if id == ID_TAB_USAGE {
            let (_, today_date, _, _) = usage::local_now();
            let (today_bucket, _) = s.usage_store.today_stats(&today_date);
            if today_bucket.total_tokens > 0 {
                let badge = usage::format_token_count(today_bucket.total_tokens);
                unsafe {
                    SetBkMode(hdc, TRANSPARENT);
                    SetTextColor(hdc, if active { s.palette.accent } else { s.palette.text_muted });
                    let old_f = SelectObject(hdc, s.font_small.into());
                    draw_text_line(hdc, &badge, rc.left + sc(78), rc.top, rc.right - sc(10), rc.bottom, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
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

    // 2. Toggle switches across tabs
    if let Some(on) = tab_trigger::switch_state(s, id)
        .or_else(|| tab_context::switch_state(s, id))
        .or_else(|| tab_history::switch_state(s, id))
    {
        let bg = if hovered { s.palette.surface_alt } else { s.palette.surface };
        paint_rounded_btn(hdc, &rc, bg, s.palette.border, s.palette.text, s.palette.bg, s.font_body, sc(8), dis.hwndItem, true, sc(14));
        let track_w = sc(38);
        let track_h = sc(20);
        let tx = rc.right - sc(14) - track_w;
        let ty = rc.top + (rc.bottom - rc.top - track_h) / 2;
        let track_col = if on { s.palette.accent } else { s.palette.switch_off };
        let knob_sz = sc(14);
        let kx = if on { tx + track_w - knob_sz - sc(3) } else { tx + sc(3) };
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
        tab_api::ID_SEG_PROTO_OPENAI => Some(s.working_cfg.profiles.get(s.active_profile_idx).is_some_and(|p| p.api.protocol == ApiProtocol::OpenAi)),
        tab_api::ID_SEG_PROTO_ANTHROPIC => Some(s.working_cfg.profiles.get(s.active_profile_idx).is_some_and(|p| p.api.protocol == ApiProtocol::Anthropic)),
        tab_api::ID_SEG_PROTO_GEMINI => Some(s.working_cfg.profiles.get(s.active_profile_idx).is_some_and(|p| p.api.protocol == ApiProtocol::Gemini)),
        tab_trigger::ID_SEG_WAND_BR => Some(s.working_cfg.trigger.wand_position == WandPosition::BottomRight),
        tab_trigger::ID_SEG_WAND_TR => Some(s.working_cfg.trigger.wand_position == WandPosition::TopRight),
        tab_trigger::ID_SEG_THEME_SYS => Some(s.working_cfg.ui.theme == ThemeMode::System),
        tab_trigger::ID_SEG_THEME_DARK => Some(s.working_cfg.ui.theme == ThemeMode::Dark),
        tab_trigger::ID_SEG_THEME_LIGHT => Some(s.working_cfg.ui.theme == ThemeMode::Light),
        tab_trigger::ID_SEG_LANG_AUTO => Some(s.working_cfg.ui.language == LanguageMode::Auto),
        tab_trigger::ID_SEG_LANG_ZH => Some(s.working_cfg.ui.language == LanguageMode::Zh),
        tab_trigger::ID_SEG_LANG_EN => Some(s.working_cfg.ui.language == LanguageMode::En),
        tab_trigger::ID_BTN_RECORD_HOTKEY => Some(s.recording_hotkey),
        tab_filter::ID_SEG_FILTER_WHITE => Some(s.last_filter_mode == FilterMode::Whitelist),
        tab_filter::ID_SEG_FILTER_BLACK => Some(s.last_filter_mode == FilterMode::Blacklist),
        tab_filter::ID_SEG_FILTER_ALL => Some(s.last_filter_mode == FilterMode::All),
        tab_usage::ID_USAGE_VIEW_LOGS => Some(s.usage_view == UsageView::Logs),
        tab_usage::ID_USAGE_VIEW_MODELS => Some(s.usage_view == UsageView::Models),
        tab_usage::ID_USAGE_VIEW_PROVIDERS => Some(s.usage_view == UsageView::Providers),
        tab_usage::ID_USAGE_RANGE_24H => Some(s.usage_range == UsageRange::Today24h),
        tab_usage::ID_USAGE_RANGE_7D => Some(s.usage_range == UsageRange::Days7),
        tab_usage::ID_USAGE_RANGE_30D => Some(s.usage_range == UsageRange::Days30),
        _ => None,
    };
    if let Some(active) = seg_active {
        let bg = if active { s.palette.accent_soft } else if hovered || pressed { s.palette.btn_hover } else { s.palette.btn_bg };
        let border = if active { s.palette.accent } else { s.palette.border };
        paint_rounded_btn(hdc, &rc, bg, border, s.palette.text, s.palette.bg, if active { s.font_bold } else { s.font_small }, sc(7), dis.hwndItem, false, 0);
        return;
    }

    // 4. GitHub Star promo card
    if id == ID_BTN_GITHUB_STAR {
        let bg = if hovered || pressed { s.palette.surface_alt } else { s.palette.surface };
        let border = if hovered || pressed { s.palette.accent } else { s.palette.border };
        let gold = if s.palette.is_dark { COLORREF(0x0024_BFFB) } else { COLORREF(0x000B_9EF5) };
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
            draw_text_line(hdc, i18n::tr(s.lang, "GitHub 开源", "GitHub Repo"), tx, rc.top + sc(6), tr, mid_y + sc(1), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            let _ = SelectObject(hdc, s.font_small.into());
            SetTextColor(hdc, s.palette.text_muted);
            draw_text_line(hdc, i18n::tr(s.lang, "喜欢就给个 Star →", "Star if you like it →"), tx, mid_y - sc(1), tr, rc.bottom - sc(6), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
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

    // 5. Primary / sidebar / default buttons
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
    paint_rounded_btn(hdc, &rc, bg, border, fg, outer_bg, if is_primary { s.font_bold } else { s.font_small }, sc(7), dis.hwndItem, false, 0);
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
