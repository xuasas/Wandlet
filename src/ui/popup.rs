use std::ptr;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreatePen, CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FillRect, HBRUSH, HFONT, HPEN, InvalidateRect, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject,
    SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, EM_REPLACESEL, EM_SETREADONLY, EM_SETSEL};
use windows::Win32::UI::Controls::RichEdit::{
    CFE_STRIKEOUT, CFM_BACKCOLOR, CFM_COLOR, CFM_FACE, CFM_SIZE, CFM_STRIKEOUT, CHARFORMAT2W,
    CHARFORMATW, EM_EXLIMITTEXT, EM_SETBKGNDCOLOR, EM_SETCHARFORMAT, MSFTEDIT_CLASS,
    SCF_ALL, SCF_DEFAULT, SCF_SELECTION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BS_OWNERDRAW, CreatePopupMenu, CreateWindowExW, DI_NORMAL, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DrawIconEx, ES_AUTOHSCROLL, ES_AUTOVSCROLL,
    ES_MULTILINE, ES_READONLY, ES_WANTRETURN, GWLP_USERDATA, GetClientRect, GetCursorPos,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, HICON, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, LoadCursorW, MF_CHECKED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, PostMessageW, RegisterClassExW, SW_HIDE, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_TOPALIGN, TrackPopupMenuEx, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC,
    WM_DPICHANGED, WM_DRAWITEM, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_NCCALCSIZE,
    WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_SIZE, WNDCLASSEXW, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME, WS_VISIBLE,
    WS_VSCROLL,
};
use windows::core::{PCWSTR, w};

use crate::clipboard;
use crate::config::{ApiProfile, PromptTemplate, ThemeMode};
use crate::diff::{self, DiffOp};
use crate::error::{Result, WandletError};
use crate::i18n::{self, Lang};
use crate::state::{PixelRect, scale_px, to_logical_px};
use crate::text_bridge::ReadScope;
use crate::ui::{
    ThemePalette, apply_dwm_styling, create_ui_font, create_wand_hicon, set_edit_horizontal_margins,
};
use crate::usage::{self, TokenUsage};
use crate::win_util;

pub const WM_APP_POPUP_REPLACE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 30;
pub const WM_APP_POPUP_REGENERATE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 31;
pub const WM_APP_POPUP_STOP: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 32;
pub const WM_APP_POPUP_SELECT_TEMPLATE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 33;
pub const WM_APP_POPUP_OPEN_SETTINGS: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 34;
pub const WM_APP_POPUP_CLOSED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 35;
pub const WM_APP_POPUP_TOGGLE_CONTEXT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 36;
pub const WM_APP_POPUP_TOGGLE_CLIP_REF: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 37;
pub const WM_APP_POPUP_PICK_PROJECT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 38;
pub const WM_APP_POPUP_CLEAR_MEMORY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 39;
pub const WM_APP_POPUP_COPIED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 45;
pub const WM_APP_POPUP_SELECT_PROFILE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 48;
pub const WM_APP_POPUP_TOGGLE_REDACT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 49;
pub const WM_APP_POPUP_REFINE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 51;

const ID_BTN_PROFILE: usize = 100;
const ID_BTN_TEMPLATE: usize = 101;
const ID_BTN_CLOSE: usize = 102;
const ID_EDIT_ORIG: usize = 103;
const ID_EDIT_MAIN: usize = 104;
const ID_BTN_TOGGLE_ORIG: usize = 105;
const ID_BTN_REGEN: usize = 106;
const ID_BTN_COPY: usize = 107;
const ID_BTN_REPLACE: usize = 108;
const ID_BTN_SETTINGS: usize = 109;
const ID_BTN_CONTEXT_PILL: usize = 110;
const ID_BTN_CLIP_REF: usize = 111;
const ID_BTN_TOGGLE_DIFF: usize = 112;
const ID_CHIP_SHORTER: usize = 113;
const ID_CHIP_DETAIL: usize = 114;
const ID_CHIP_ENGLISH: usize = 115;
const ID_CHIP_STRUCT: usize = 116;
const ID_EDIT_REFINE: usize = 117;
const ID_BTN_REFINE: usize = 118;

const SUBCLASS_EDIT_ID: usize = 1;
const SUBCLASS_REFINE_ID: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviewMode {
    None,
    Original,
    Diff,
    Context,
}

struct PopupState {
    controller_hwnd: HWND,
    lang: Lang,
    palette: ThemePalette,
    dpi: u32,
    icon: HICON,
    font_title: HFONT,
    font_body: HFONT,
    font_small: HFONT,
    brush_bg: HBRUSH,
    brush_surface: HBRUSH,
    brush_surface_alt: HBRUSH,
    brush_input: HBRUSH,
    hwnd_btn_profile: HWND,
    hwnd_btn_template: HWND,
    hwnd_btn_close: HWND,
    hwnd_btn_context: HWND,
    hwnd_btn_clip_ref: HWND,
    hwnd_edit_orig: HWND,
    hwnd_edit_main: HWND,
    hwnd_chip_shorter: HWND,
    hwnd_chip_detail: HWND,
    hwnd_chip_english: HWND,
    hwnd_chip_struct: HWND,
    hwnd_edit_refine: HWND,
    hwnd_btn_refine: HWND,
    hwnd_btn_toggle_orig: HWND,
    hwnd_btn_toggle_diff: HWND,
    hwnd_btn_regen: HWND,
    hwnd_btn_copy: HWND,
    hwnd_btn_replace: HWND,
    hwnd_btn_settings: HWND,
    preview_mode: PreviewMode,
    scope: ReadScope,
    original_text: String,
    context_text: String,
    context_enabled: bool,
    clip_attached: bool,
    redact_enabled: bool,
    history_count: usize,
    streaming: bool,
    show_settings_cta: bool,
    status_text: String,
    is_error: bool,
    is_thinking: bool,
    last_status_paint: Instant,
    status_rect: RECT,
    refine_card_rect: RECT,
    templates: Vec<PromptTemplate>,
    active_template_id: String,
    profiles: Vec<ApiProfile>,
    active_profile_id: String,
    main_text: String,
    using_richedit: bool,
}

impl PopupState {
    fn rebuild_gdi_resources(&mut self, dpi: u32, palette: ThemePalette) {
        self.dpi = dpi.max(96);
        self.palette = palette;
        unsafe {
            for f in [self.font_title, self.font_body, self.font_small] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f.into());
                }
            }
            for b in [
                self.brush_bg,
                self.brush_surface,
                self.brush_surface_alt,
                self.brush_input,
            ] {
                if !b.is_invalid() {
                    let _ = DeleteObject(b.into());
                }
            }
        }

        self.font_title = create_ui_font(self.dpi, 14, true);
        self.font_body = create_ui_font(self.dpi, 14, false);
        self.font_small = create_ui_font(self.dpi, 11, false);
        self.brush_bg = unsafe { CreateSolidBrush(palette.bg) };
        self.brush_surface = unsafe { CreateSolidBrush(palette.surface) };
        self.brush_surface_alt = unsafe { CreateSolidBrush(palette.surface_alt) };
        self.brush_input = unsafe { CreateSolidBrush(palette.input_bg) };
    }
}

impl Drop for PopupState {
    fn drop(&mut self) {
        unsafe {
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
            for f in [self.font_title, self.font_body, self.font_small] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f.into());
                }
            }
            for b in [
                self.brush_bg,
                self.brush_surface,
                self.brush_surface_alt,
                self.brush_input,
            ] {
                if !b.is_invalid() {
                    let _ = DeleteObject(b.into());
                }
            }
        }
    }
}

/// On-demand floating optimizer preview & editor window; destroys its HWND cleanly on close.
pub struct OptimizerPopup {
    hwnd: HWND,
    state_ptr: *mut PopupState,
}

impl OptimizerPopup {
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        controller_hwnd: HWND,
        rect: PixelRect,
        dpi: u32,
        theme_mode: ThemeMode,
        lang: Lang,
        templates: Vec<PromptTemplate>,
        active_template_id: String,
        profiles: Vec<ApiProfile>,
        active_profile_id: String,
        scope: ReadScope,
        original_text: &str,
    ) -> Result<Self> {
        static RICHEDIT_INIT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let has_richedit = *RICHEDIT_INIT
            .get_or_init(|| unsafe { LoadLibraryW(w!("Msftedit.dll")).is_ok() });

        let hinstance = unsafe { GetModuleHandleW(None) }.map_err(|e| WandletError::Win32 {
            context: "GetModuleHandleW",
            source: e,
        })?;
        let class_name = w!("Wandlet_OptimizerPopup");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(popup_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassExW(&wc);
        }

        let palette = ThemePalette::resolve(theme_mode);
        let icon = create_wand_hicon(24).unwrap_or_default();

        let mut state = Box::new(PopupState {
            controller_hwnd,
            lang,
            palette,
            dpi: dpi.max(96),
            icon,
            font_title: HFONT::default(),
            font_body: HFONT::default(),
            font_small: HFONT::default(),
            brush_bg: HBRUSH::default(),
            brush_surface: HBRUSH::default(),
            brush_surface_alt: HBRUSH::default(),
            brush_input: HBRUSH::default(),
            hwnd_btn_profile: HWND::default(),
            hwnd_btn_template: HWND::default(),
            hwnd_btn_close: HWND::default(),
            hwnd_btn_context: HWND::default(),
            hwnd_btn_clip_ref: HWND::default(),
            hwnd_edit_orig: HWND::default(),
            hwnd_edit_main: HWND::default(),
            hwnd_chip_shorter: HWND::default(),
            hwnd_chip_detail: HWND::default(),
            hwnd_chip_english: HWND::default(),
            hwnd_chip_struct: HWND::default(),
            hwnd_edit_refine: HWND::default(),
            hwnd_btn_refine: HWND::default(),
            hwnd_btn_toggle_orig: HWND::default(),
            hwnd_btn_toggle_diff: HWND::default(),
            hwnd_btn_regen: HWND::default(),
            hwnd_btn_copy: HWND::default(),
            hwnd_btn_replace: HWND::default(),
            hwnd_btn_settings: HWND::default(),
            preview_mode: PreviewMode::None,
            scope,
            original_text: original_text.to_owned(),
            context_text: String::new(),
            context_enabled: true,
            clip_attached: false,
            redact_enabled: false,
            history_count: 0,
            streaming: true,
            show_settings_cta: false,
            status_text: i18n::tr(lang, "正在连接大模型优化提示词...", "Connecting to model...").to_owned(),
            is_error: false,
            is_thinking: false,
            last_status_paint: Instant::now() - Duration::from_secs(1),
            status_rect: RECT::default(),
            refine_card_rect: RECT::default(),
            templates,
            active_template_id,
            profiles,
            active_profile_id,
            main_text: String::new(),
            using_richedit: has_richedit,
        });
        state.rebuild_gdi_resources(dpi, palette);
        let state_ptr = Box::into_raw(state);

        let win_title = win_util::to_wide_null(match (lang, scope) {
            (Lang::Zh, ReadScope::Selection) => "Wandlet 提示词优化 · 选区",
            (Lang::Zh, ReadScope::FullInput) => "Wandlet 提示词优化",
            (Lang::En, ReadScope::Selection) => "Wandlet Optimizer · Selection",
            (Lang::En, ReadScope::FullInput) => "Wandlet Prompt Optimizer",
        });
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class_name,
                PCWSTR(win_title.as_ptr()),
                WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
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
                context: "CreateWindowExW(OptimizerPopup)",
                source: e,
            }
        })?;

        apply_dwm_styling(hwnd, palette.is_dark, true);
        create_child_controls(hwnd, unsafe { &mut *state_ptr }, hinstance.into(), original_text);
        layout_children(hwnd, unsafe { &mut *state_ptr });

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some((*state_ptr).hwnd_edit_main));
        }

        Ok(Self { hwnd, state_ptr })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn logical_size(&self) -> (i32, i32) {
        let state = unsafe { &*self.state_ptr };
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut wr).is_ok() } {
            (
                to_logical_px(wr.right - wr.left, state.dpi),
                to_logical_px(wr.bottom - wr.top, state.dpi),
            )
        } else {
            (560, 430)
        }
    }

    pub fn begin_streaming(&mut self, template_id: &str) {
        let state = unsafe { &mut *self.state_ptr };
        state.active_template_id = template_id.to_owned();
        state.streaming = true;
        state.is_thinking = false;
        state.show_settings_cta = false;
        state.is_error = false;
        state.main_text.clear();
        state.status_text = i18n::tr(state.lang, "正在流式优化提示词...", "Optimizing prompt...").to_owned();

        let empty = win_util::to_wide_null("");
        unsafe {
            let _ = SetWindowTextW(state.hwnd_edit_main, PCWSTR(empty.as_ptr()));
        }
        style_editors(state);
        update_template_button_label(state);
        update_regen_button_label(state);
        layout_children(self.hwnd, state);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn set_thinking(&mut self, chars: usize) {
        let state = unsafe { &mut *self.state_ptr };
        state.is_thinking = true;
        state.status_text = match state.lang {
            Lang::Zh => format!("模型思考中… ({chars} 字)"),
            Lang::En => format!("Model thinking… ({chars} chars)"),
        };
        if state.last_status_paint.elapsed() >= Duration::from_millis(80) {
            state.last_status_paint = Instant::now();
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), Some(&state.status_rect), false);
            }
        }
    }

    pub fn append_delta(&mut self, delta: &str) {
        let state = unsafe { &mut *self.state_ptr };
        state.is_thinking = false;
        state.main_text.push_str(delta);
        if !delta.is_empty() {
            let win_delta = delta.replace("\r\n", "\n").replace('\n', "\r\n");
            let wide_delta = win_util::to_wide_null(&win_delta);
            unsafe {
                let len = GetWindowTextLengthW(state.hwnd_edit_main) as usize;
                let _ = SendMessageW(
                    state.hwnd_edit_main,
                    EM_SETSEL,
                    Some(WPARAM(len)),
                    Some(LPARAM(len as isize)),
                );
                let _ = SendMessageW(
                    state.hwnd_edit_main,
                    EM_REPLACESEL,
                    Some(WPARAM(0)),
                    Some(LPARAM(wide_delta.as_ptr() as isize)),
                );
            }
        }
        let chars = state.main_text.chars().count();
        state.status_text = match state.lang {
            Lang::Zh => format!("正在生成... {chars} 字"),
            Lang::En => format!("Generating... {chars} chars"),
        };
        // Throttled partial status-bar invalidation avoids full-window redraws per SSE token.
        if state.last_status_paint.elapsed() >= Duration::from_millis(60) {
            state.last_status_paint = Instant::now();
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), Some(&state.status_rect), false);
            }
        }
    }

    pub fn replace_editor_text(&mut self, text: &str) {
        let state = unsafe { &mut *self.state_ptr };
        state.main_text = text.to_owned();
        let win_txt = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let wide = win_util::to_wide_null(&win_txt);
        unsafe {
            let _ = SetWindowTextW(state.hwnd_edit_main, PCWSTR(wide.as_ptr()));
        }
        style_editors(state);
        if state.preview_mode == PreviewMode::Diff {
            sync_preview_editor(state);
        }
    }

    pub fn finish_streaming(&mut self, channel_label: &str, token_usage: Option<TokenUsage>, restored_secrets: usize) {
        let state = unsafe { &mut *self.state_ptr };
        state.streaming = false;
        state.is_thinking = false;
        state.is_error = false;
        let chars = read_editor_text(state.hwnd_edit_main).chars().count();
        let redact_note = if restored_secrets > 0 {
            match state.lang {
                Lang::Zh => format!(" · 已还原{restored_secrets}处脱敏"),
                Lang::En => format!(" · {restored_secrets} secrets restored"),
            }
        } else {
            String::new()
        };
        state.status_text = if let Some(u) = token_usage {
            let fmt = usage::format_token_count(u.total_tokens);
            match (state.lang, u.estimated) {
                (Lang::Zh, true) => format!("优化完成 · {chars} 字 · ~{fmt} tokens (估算){redact_note}"),
                (Lang::Zh, false) => format!("优化完成 · {chars} 字 · {fmt} tokens{redact_note}"),
                (Lang::En, true) => format!("Done · {chars} chars · ~{fmt} tokens (est.){redact_note}"),
                (Lang::En, false) => format!("Done · {chars} chars · {fmt} tokens{redact_note}"),
            }
        } else {
            match state.lang {
                Lang::Zh => format!("优化完成 · {chars} 字 · {channel_label}{redact_note}"),
                Lang::En => format!("Done · {chars} chars · {channel_label}{redact_note}"),
            }
        };
        update_regen_button_label(state);
        if state.preview_mode == PreviewMode::Diff {
            sync_preview_editor(state);
        }
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), Some(&state.status_rect), false);
        }
    }

    pub fn show_error(&mut self, msg: &str, missing_credentials: bool) {
        let state = unsafe { &mut *self.state_ptr };
        state.streaming = false;
        state.is_thinking = false;
        state.is_error = true;
        state.show_settings_cta = missing_credentials;
        state.status_text = msg.to_owned();
        update_regen_button_label(state);
        layout_children(self.hwnd, state);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn current_text(&self) -> String {
        let state = unsafe { &*self.state_ptr };
        read_editor_text(state.hwnd_edit_main)
    }

    pub fn set_templates(&mut self, templates: Vec<PromptTemplate>, active_id: &str) {
        let state = unsafe { &mut *self.state_ptr };
        state.templates = templates;
        state.active_template_id = active_id.to_owned();
        update_template_button_label(state);
    }

    pub fn set_profiles(&mut self, profiles: Vec<ApiProfile>, active_id: &str) {
        let state = unsafe { &mut *self.state_ptr };
        state.profiles = profiles;
        state.active_profile_id = active_id.to_owned();
        update_profile_button_label(state);
    }

    pub fn set_lang(&mut self, lang: Lang) {
        let state = unsafe { &mut *self.state_ptr };
        state.lang = lang;
        let title_w = win_util::to_wide_null(match (lang, state.scope) {
            (Lang::Zh, ReadScope::Selection) => "Wandlet 提示词优化 · 选区",
            (Lang::Zh, ReadScope::FullInput) => "Wandlet 提示词优化",
            (Lang::En, ReadScope::Selection) => "Wandlet Optimizer · Selection",
            (Lang::En, ReadScope::FullInput) => "Wandlet Prompt Optimizer",
        });
        unsafe {
            let _ = SetWindowTextW(self.hwnd, PCWSTR(title_w.as_ptr()));
            let _ = SetWindowTextW(state.hwnd_btn_toggle_orig, PCWSTR(win_util::to_wide_null(i18n::tr(lang, "原文", "Orig")).as_ptr()));
            let _ = SetWindowTextW(state.hwnd_btn_toggle_diff, PCWSTR(win_util::to_wide_null(i18n::tr(lang, "对比", "Diff")).as_ptr()));
            let _ = SetWindowTextW(state.hwnd_btn_copy, PCWSTR(win_util::to_wide_null(i18n::tr(lang, "复制", "Copy")).as_ptr()));
            let _ = SetWindowTextW(
                state.hwnd_btn_replace,
                PCWSTR(win_util::to_wide_null(match (lang, state.scope) {
                    (Lang::Zh, ReadScope::Selection) => "替换选区 (Ctrl+↵)",
                    (Lang::Zh, ReadScope::FullInput) => "替换 (Ctrl+Enter)",
                    (Lang::En, ReadScope::Selection) => "Replace Sel (Ctrl+↵)",
                    (Lang::En, ReadScope::FullInput) => "Replace (Ctrl+Enter)",
                }).as_ptr()),
            );
            let _ = SetWindowTextW(state.hwnd_btn_settings, PCWSTR(win_util::to_wide_null(i18n::tr(lang, "打开设置", "Settings")).as_ptr()));
            let _ = SetWindowTextW(state.hwnd_chip_shorter, PCWSTR(win_util::to_wide_null(i18n::tr(lang, "更精简", "Shorter")).as_ptr()));
            let _ = SetWindowTextW(state.hwnd_chip_detail, PCWSTR(win_util::to_wide_null(i18n::tr(lang, "更详细", "Detailed")).as_ptr()));
            let _ = SetWindowTextW(state.hwnd_chip_english, PCWSTR(win_util::to_wide_null(i18n::tr(lang, "转英文", "English")).as_ptr()));
            let _ = SetWindowTextW(state.hwnd_chip_struct, PCWSTR(win_util::to_wide_null(i18n::tr(lang, "结构化", "Structure")).as_ptr()));
            let _ = SetWindowTextW(state.hwnd_btn_refine, PCWSTR(win_util::to_wide_null(i18n::tr(lang, "微调", "Refine")).as_ptr()));
            let clip_lbl = match (lang, state.clip_attached) {
                (Lang::Zh, true) => "✓ 剪贴板",
                (Lang::Zh, false) => "+ 剪贴板",
                (Lang::En, true) => "✓ Clip",
                (Lang::En, false) => "+ Clip",
            };
            let _ = SetWindowTextW(state.hwnd_btn_clip_ref, PCWSTR(win_util::to_wide_null(clip_lbl).as_ptr()));
        }
        update_profile_button_label(state);
        update_template_button_label(state);
        update_regen_button_label(state);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn update_context_ui(
        &mut self,
        enabled: bool,
        clip_attached: bool,
        redact_enabled: bool,
        label: &str,
        full_context_text: &str,
        history_count: usize,
    ) {
        let state = unsafe { &mut *self.state_ptr };
        state.context_enabled = enabled;
        state.clip_attached = clip_attached;
        state.redact_enabled = redact_enabled;
        state.context_text = full_context_text.to_owned();
        state.history_count = history_count;

        let ctx_w = win_util::to_wide_null(label);
        let clip_label = match (state.lang, clip_attached) {
            (Lang::Zh, true) => "✓ 剪贴板",
            (Lang::Zh, false) => "+ 剪贴板",
            (Lang::En, true) => "✓ Clip",
            (Lang::En, false) => "+ Clip",
        };
        let clip_w = win_util::to_wide_null(clip_label);
        unsafe {
            let _ = SetWindowTextW(state.hwnd_btn_context, PCWSTR(ctx_w.as_ptr()));
            let _ = SetWindowTextW(state.hwnd_btn_clip_ref, PCWSTR(clip_w.as_ptr()));
            let _ = InvalidateRect(Some(state.hwnd_btn_context), None, false);
            let _ = InvalidateRect(Some(state.hwnd_btn_clip_ref), None, false);
        }
        if state.preview_mode == PreviewMode::Context {
            sync_preview_editor(state);
        }
    }

    pub fn set_topmost(&self, topmost: bool) {
        let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

impl Drop for OptimizerPopup {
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

fn create_child_controls(
    hwnd: HWND,
    state: &mut PopupState,
    hinstance: HINSTANCE,
    original_text: &str,
) {
    let edit_cls = if state.using_richedit {
        MSFTEDIT_CLASS
    } else {
        w!("EDIT")
    };

    let make_btn = |id: usize, text: &str| -> HWND {
        let wtext = win_util::to_wide_null(text);
        let btn = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                PCWSTR(wtext.as_ptr()),
                WS_CHILD
                    | WS_VISIBLE
                    | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
                0,
                10,
                10,
                Some(hwnd),
                Some(windows::Win32::UI::WindowsAndMessaging::HMENU(id as *mut _)),
                Some(hinstance),
                None,
            )
            .unwrap_or_default()
        };
        crate::ui::install_hover_subclass(btn);
        btn
    };

    let lang = state.lang;
    state.hwnd_btn_profile = make_btn(ID_BTN_PROFILE, "Default ▾");
    state.hwnd_btn_template = make_btn(ID_BTN_TEMPLATE, i18n::tr(lang, "模板 ▾", "Mode ▾"));
    state.hwnd_btn_close = make_btn(ID_BTN_CLOSE, "×");
    state.hwnd_btn_context = make_btn(
        ID_BTN_CONTEXT_PILL,
        i18n::tr(lang, "上下文: 识别中 ▾", "Context: Detecting ▾"),
    );
    state.hwnd_btn_clip_ref = make_btn(ID_BTN_CLIP_REF, i18n::tr(lang, "+ 剪贴板", "+ Clip"));

    state.hwnd_chip_shorter = make_btn(ID_CHIP_SHORTER, i18n::tr(lang, "更精简", "Shorter"));
    state.hwnd_chip_detail = make_btn(ID_CHIP_DETAIL, i18n::tr(lang, "更详细", "Detailed"));
    state.hwnd_chip_english = make_btn(ID_CHIP_ENGLISH, i18n::tr(lang, "转英文", "English"));
    state.hwnd_chip_struct = make_btn(ID_CHIP_STRUCT, i18n::tr(lang, "结构化", "Structure"));
    state.hwnd_btn_refine = make_btn(ID_BTN_REFINE, i18n::tr(lang, "微调", "Refine"));

    state.hwnd_btn_toggle_orig = make_btn(ID_BTN_TOGGLE_ORIG, i18n::tr(lang, "原文", "Orig"));
    state.hwnd_btn_toggle_diff = make_btn(ID_BTN_TOGGLE_DIFF, i18n::tr(lang, "对比", "Diff"));
    state.hwnd_btn_regen = make_btn(ID_BTN_REGEN, i18n::tr(lang, "停止", "Stop"));
    state.hwnd_btn_copy = make_btn(ID_BTN_COPY, i18n::tr(lang, "复制", "Copy"));
    state.hwnd_btn_replace = make_btn(
        ID_BTN_REPLACE,
        match (lang, state.scope) {
            (Lang::Zh, ReadScope::Selection) => "替换选区 (Ctrl+↵)",
            (Lang::Zh, ReadScope::FullInput) => "替换 (Ctrl+Enter)",
            (Lang::En, ReadScope::Selection) => "Replace Sel (Ctrl+↵)",
            (Lang::En, ReadScope::FullInput) => "Replace (Ctrl+Enter)",
        },
    );
    state.hwnd_btn_settings = make_btn(ID_BTN_SETTINGS, i18n::tr(lang, "打开设置", "Settings"));

    let orig_win = original_text.replace("\r\n", "\n").replace('\n', "\r\n");
    let orig_w = win_util::to_wide_null(&orig_win);
    state.hwnd_edit_orig = unsafe {
        CreateWindowExW(
            Default::default(),
            edit_cls,
            PCWSTR(orig_w.as_ptr()),
            WS_CHILD
                | WS_VSCROLL
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    (ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
                ),
            0,
            0,
            10,
            10,
            Some(hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(ID_EDIT_ORIG as *mut _)),
            Some(hinstance),
            None,
        )
        .unwrap_or_default()
    };

    state.hwnd_edit_main = unsafe {
        CreateWindowExW(
            Default::default(),
            edit_cls,
            w!(""),
            WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
                ),
            0,
            0,
            10,
            10,
            Some(hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(ID_EDIT_MAIN as *mut _)),
            Some(hinstance),
            None,
        )
        .unwrap_or_default()
    };

    state.hwnd_edit_refine = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            w!(""),
            WS_CHILD
                | WS_VISIBLE
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            0,
            10,
            10,
            Some(hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(ID_EDIT_REFINE as *mut _)),
            Some(hinstance),
            None,
        )
        .unwrap_or_default()
    };

    unsafe {
        let _ = SendMessageW(
            state.hwnd_edit_refine,
            windows::Win32::UI::WindowsAndMessaging::WM_SETFONT,
            Some(WPARAM(state.font_small.0 as usize)),
            Some(LPARAM(1)),
        );
        let _ = SetWindowSubclass(
            state.hwnd_edit_main,
            Some(editor_subclass_proc),
            SUBCLASS_EDIT_ID,
            hwnd.0 as usize,
        );
        let _ = SetWindowSubclass(
            state.hwnd_edit_refine,
            Some(refine_edit_subclass_proc),
            SUBCLASS_REFINE_ID,
            hwnd.0 as usize,
        );
    }
    set_edit_horizontal_margins(state.hwnd_edit_refine, scale_px(5, state.dpi) as u16);

    style_editors(state);
    update_profile_button_label(state);
    update_template_button_label(state);
    update_regen_button_label(state);
}

fn style_editors(state: &PopupState) {
    for (ed, bg, fg, is_small) in [
        (state.hwnd_edit_main, state.palette.surface, state.palette.text, false),
        (
            state.hwnd_edit_orig,
            state.palette.surface_alt,
            state.palette.text_muted,
            true,
        ),
    ] {
        if ed.is_invalid() {
            continue;
        }
        if state.using_richedit {
            let pt_twips = if is_small { 10 * 20 } else { 11 * 20 };
            let mut cf = CHARFORMAT2W {
                Base: CHARFORMATW {
                    cbSize: size_of::<CHARFORMAT2W>() as u32,
                    dwMask: CFM_COLOR | CFM_FACE | CFM_SIZE,
                    yHeight: pt_twips,
                    crTextColor: fg,
                    ..Default::default()
                },
                ..Default::default()
            };
            let face_units: Vec<u16> = "Microsoft YaHei UI".encode_utf16().collect();
            let copy_len = face_units.len().min(cf.Base.szFaceName.len() - 1);
            cf.Base.szFaceName[..copy_len].copy_from_slice(&face_units[..copy_len]);

            unsafe {
                let _ = SendMessageW(ed, EM_EXLIMITTEXT, Some(WPARAM(0)), Some(LPARAM(262_144)));
                let _ = SendMessageW(ed, EM_SETBKGNDCOLOR, Some(WPARAM(0)), Some(LPARAM(bg.0 as isize)));
                let _ = SendMessageW(
                    ed,
                    EM_SETCHARFORMAT,
                    Some(WPARAM(SCF_DEFAULT as usize)),
                    Some(LPARAM((&cf as *const CHARFORMAT2W) as isize)),
                );
                let _ = SendMessageW(
                    ed,
                    EM_SETCHARFORMAT,
                    Some(WPARAM(SCF_ALL as usize)),
                    Some(LPARAM((&cf as *const CHARFORMAT2W) as isize)),
                );
            }
            set_edit_horizontal_margins(ed, scale_px(6, state.dpi) as u16);
        } else {
            let font = if is_small { state.font_small } else { state.font_body };
            unsafe {
                let _ = SendMessageW(
                    ed,
                    windows::Win32::UI::WindowsAndMessaging::WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            set_edit_horizontal_margins(ed, scale_px(6, state.dpi) as u16);
        }
    }
}

fn update_profile_button_label(state: &PopupState) {
    let name = state
        .profiles
        .iter()
        .find(|p| p.id == state.active_profile_id)
        .map(|p| p.name.as_str())
        .unwrap_or("Default");
    let wide = win_util::to_wide_null(&format!("{name} ▾"));
    unsafe {
        let _ = SetWindowTextW(state.hwnd_btn_profile, PCWSTR(wide.as_ptr()));
        let _ = InvalidateRect(Some(state.hwnd_btn_profile), None, false);
    }
}

fn update_template_button_label(state: &PopupState) {
    let tmpl = state
        .templates
        .iter()
        .find(|t| t.id == state.active_template_id);
    let name = tmpl
        .map(|t| i18n::display_template_name(state.lang, &t.id, &t.name))
        .unwrap_or(i18n::tr(state.lang, "默认", "Default"));
    let wide = win_util::to_wide_null(&format!("{name} ▾"));
    unsafe {
        let _ = SetWindowTextW(state.hwnd_btn_template, PCWSTR(wide.as_ptr()));
        let _ = InvalidateRect(Some(state.hwnd_btn_template), None, false);
    }
}

fn update_regen_button_label(state: &PopupState) {
    let label = if state.streaming {
        i18n::tr(state.lang, "停止", "Stop")
    } else {
        i18n::tr(state.lang, "重试", "Retry")
    };
    let wide = win_util::to_wide_null(label);
    unsafe {
        let _ = SetWindowTextW(state.hwnd_btn_regen, PCWSTR(wide.as_ptr()));
        let _ = InvalidateRect(Some(state.hwnd_btn_regen), None, false);
    }
}

fn layout_children(hwnd: HWND, state: &mut PopupState) {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc).is_err() } {
        return;
    }
    let w = (rc.right - rc.left).max(240);
    let h = (rc.bottom - rc.top).max(220);
    let d = state.dpi;
    let sc = |v: i32| scale_px(v, d);

    let pad = sc(14);
    let header_h = sc(40);
    let ctx_bar_h = sc(26);
    let refine_h = sc(28);
    let footer_h = sc(42);
    let status_h = sc(20);
    let gap = sc(6);

    let close_w = sc(26);
    let close_h = sc(24);
    let tmpl_w = sc(126);
    let prof_w = sc(104);
    let chip_btn_h = sc(24);
    let clip_w = sc(78);
    let content_w = (w - pad * 2).max(160);
    let ctx_w = (content_w - clip_w - gap).max(120);
    let ctx_y = header_h + sc(2);

    unsafe {
        let _ = SetWindowPos(
            state.hwnd_btn_close,
            None,
            w - pad - close_w,
            (header_h - close_h) / 2,
            close_w,
            close_h,
            SWP_NOZORDER,
        );
        let _ = SetWindowPos(
            state.hwnd_btn_template,
            None,
            w - pad - close_w - gap - tmpl_w,
            (header_h - chip_btn_h) / 2,
            tmpl_w,
            chip_btn_h,
            SWP_NOZORDER,
        );
        if state.profiles.len() > 1 {
            let _ = ShowWindow(state.hwnd_btn_profile, SW_SHOW);
            let _ = SetWindowPos(
                state.hwnd_btn_profile,
                None,
                w - pad - close_w - gap * 2 - tmpl_w - prof_w,
                (header_h - chip_btn_h) / 2,
                prof_w,
                chip_btn_h,
                SWP_NOZORDER,
            );
        } else {
            let _ = ShowWindow(state.hwnd_btn_profile, SW_HIDE);
        }
        let _ = SetWindowPos(
            state.hwnd_btn_context,
            None,
            pad,
            ctx_y,
            ctx_w,
            ctx_bar_h,
            SWP_NOZORDER,
        );
        let _ = SetWindowPos(
            state.hwnd_btn_clip_ref,
            None,
            pad + ctx_w + gap,
            ctx_y,
            clip_w,
            ctx_bar_h,
            SWP_NOZORDER,
        );
    }

    let mut content_top = ctx_y + ctx_bar_h + sc(6);
    let refine_y = h - footer_h - status_h - pad - refine_h + sc(4);
    let content_bottom = refine_y - sc(6);

    if state.preview_mode != PreviewMode::None {
        let orig_h = sc(92).min(((content_bottom - content_top) / 3).max(56));
        unsafe {
            let _ = ShowWindow(state.hwnd_edit_orig, SW_SHOW);
            let _ = SetWindowPos(
                state.hwnd_edit_orig,
                None,
                pad + sc(4),
                content_top + sc(4),
                (content_w - sc(8)).max(80),
                orig_h - sc(8),
                SWP_NOZORDER,
            );
        }
        content_top += orig_h + gap;
    } else {
        unsafe {
            let _ = ShowWindow(state.hwnd_edit_orig, SW_HIDE);
        }
    }

    let main_h = (content_bottom - content_top).max(60);
    unsafe {
        let _ = SetWindowPos(
            state.hwnd_edit_main,
            None,
            pad + sc(6),
            content_top + sc(6),
            (content_w - sc(12)).max(80),
            (main_h - sc(12)).max(40),
            SWP_NOZORDER,
        );
    }

    // Inline refinement bar: 4 quick chips + edit input + Refine button
    let mut rx_left = pad;
    let chip_w = sc(54);
    for chip in [
        state.hwnd_chip_shorter,
        state.hwnd_chip_detail,
        state.hwnd_chip_english,
        state.hwnd_chip_struct,
    ] {
        unsafe {
            let _ = SetWindowPos(chip, None, rx_left, refine_y, chip_w, refine_h - sc(2), SWP_NOZORDER);
        }
        rx_left += chip_w + sc(4);
    }
    let refine_btn_w = sc(52);
    let refine_edit_w = (w - pad - refine_btn_w - sc(4) - rx_left).max(70);
    state.refine_card_rect = RECT {
        left: rx_left,
        top: refine_y,
        right: rx_left + refine_edit_w,
        bottom: refine_y + refine_h - sc(2),
    };
    unsafe {
        let _ = SetWindowPos(
            state.hwnd_edit_refine,
            None,
            rx_left + sc(3),
            refine_y + sc(4),
            (refine_edit_w - sc(6)).max(40),
            refine_h - sc(10),
            SWP_NOZORDER,
        );
        let _ = SetWindowPos(
            state.hwnd_btn_refine,
            None,
            rx_left + refine_edit_w + sc(4),
            refine_y,
            refine_btn_w,
            refine_h - sc(2),
            SWP_NOZORDER,
        );
    }

    state.status_rect = RECT {
        left: pad,
        top: refine_y + refine_h + sc(2),
        right: w - pad,
        bottom: refine_y + refine_h + status_h + sc(2),
    };

    // Footer buttons
    let btn_y = h - pad - sc(30);
    let btn_h = sc(28);
    let w_replace = sc(142);
    let w_copy = sc(58);
    let w_regen = sc(64);
    let w_diff = sc(52);
    let w_orig = sc(52);
    let w_settings = sc(76);

    let mut rx = w - pad;
    rx -= w_replace;
    unsafe {
        let _ = SetWindowPos(state.hwnd_btn_replace, None, rx, btn_y, w_replace, btn_h, SWP_NOZORDER);
    }
    rx -= gap + w_copy;
    unsafe {
        let _ = SetWindowPos(state.hwnd_btn_copy, None, rx, btn_y, w_copy, btn_h, SWP_NOZORDER);
    }
    rx -= gap + w_regen;
    unsafe {
        let _ = SetWindowPos(state.hwnd_btn_regen, None, rx, btn_y, w_regen, btn_h, SWP_NOZORDER);
    }
    rx -= gap + w_diff;
    unsafe {
        let _ = SetWindowPos(state.hwnd_btn_toggle_diff, None, rx, btn_y, w_diff, btn_h, SWP_NOZORDER);
    }
    rx -= gap + w_orig;
    unsafe {
        let _ = SetWindowPos(state.hwnd_btn_toggle_orig, None, rx, btn_y, w_orig, btn_h, SWP_NOZORDER);
    }

    unsafe {
        if state.show_settings_cta {
            let _ = ShowWindow(state.hwnd_btn_settings, SW_SHOW);
            let _ = SetWindowPos(state.hwnd_btn_settings, None, pad, btn_y, w_settings, btn_h, SWP_NOZORDER);
        } else {
            let _ = ShowWindow(state.hwnd_btn_settings, SW_HIDE);
        }
    }
}

fn read_editor_text(edit: HWND) -> String {
    if edit.is_invalid() {
        return String::new();
    }
    let len = unsafe { GetWindowTextLengthW(edit) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 2];
    let read = unsafe { GetWindowTextW(edit, &mut buf) };
    if read <= 0 {
        return String::new();
    }
    win_util::from_wide_slice(&buf[..read as usize]).replace("\r\n", "\n")
}

fn post_refine_instruction(state: &PopupState, instruction: String) {
    let trimmed = instruction.trim();
    if trimmed.is_empty() {
        return;
    }
    let boxed = Box::into_raw(Box::new(trimmed.to_owned()));
    unsafe {
        let _ = PostMessageW(
            Some(state.controller_hwnd),
            WM_APP_POPUP_REFINE,
            WPARAM(boxed as usize),
            LPARAM(0),
        );
    }
}

unsafe extern "system" fn editor_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    ref_data: usize,
) -> LRESULT {
    let parent = HWND(ref_data as *mut _);
    if msg == WM_KEYDOWN {
        let vk = wparam.0 as u16;
        if vk == VK_ESCAPE.0 {
            unsafe {
                let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(ID_BTN_CLOSE), LPARAM(0));
            }
            return LRESULT(0);
        }
        if vk == VK_RETURN.0 && unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) < 0 } {
            unsafe {
                let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(ID_BTN_REPLACE), LPARAM(0));
            }
            return LRESULT(0);
        }
    } else if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(editor_subclass_proc), SUBCLASS_EDIT_ID);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn refine_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    ref_data: usize,
) -> LRESULT {
    let parent = HWND(ref_data as *mut _);
    if msg == WM_KEYDOWN {
        let vk = wparam.0 as u16;
        if vk == VK_ESCAPE.0 {
            unsafe {
                let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(ID_BTN_CLOSE), LPARAM(0));
            }
            return LRESULT(0);
        }
        if vk == VK_RETURN.0 {
            unsafe {
                let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(ID_BTN_REFINE), LPARAM(0));
            }
            return LRESULT(0);
        }
    } else if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(refine_edit_subclass_proc), SUBCLASS_REFINE_ID);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn popup_wnd_proc(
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

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PopupState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };

    match msg {
        WM_CLOSE => {
            unsafe {
                let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_CLOSED, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                unsafe {
                    let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_CLOSED, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_GETMINMAXINFO => {
            let mmi = lparam.0 as *mut windows::Win32::UI::WindowsAndMessaging::MINMAXINFO;
            if !mmi.is_null() {
                unsafe {
                    (*mmi).ptMinTrackSize.x = scale_px(420, state.dpi);
                    (*mmi).ptMinTrackSize.y = scale_px(320, state.dpi);
                }
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut wr = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut wr).is_ok() } {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let b = scale_px(6, state.dpi);
                let left = x < wr.left + b;
                let right = x >= wr.right - b;
                let top = y < wr.top + b;
                let bottom = y >= wr.bottom - b;

                if top && left { return LRESULT(HTTOPLEFT as isize); }
                if top && right { return LRESULT(HTTOPRIGHT as isize); }
                if bottom && left { return LRESULT(HTBOTTOMLEFT as isize); }
                if bottom && right { return LRESULT(HTBOTTOMRIGHT as isize); }
                if left { return LRESULT(HTLEFT as isize); }
                if right { return LRESULT(HTRIGHT as isize); }
                if top { return LRESULT(HTTOP as isize); }
                if bottom { return LRESULT(HTBOTTOM as isize); }
                if y < wr.top + scale_px(40, state.dpi) {
                    return LRESULT(HTCAPTION as isize);
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            layout_children(hwnd, state);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            let palette = state.palette;
            state.rebuild_gdi_resources(new_dpi, palette);
            style_editors(state);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOACTIVATE,
                );
            }
            layout_children(hwnd, state);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let target_hwnd = HWND(lparam.0 as *mut _);
            let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
            unsafe {
                if target_hwnd == state.hwnd_edit_orig {
                    SetTextColor(hdc, state.palette.text_muted);
                    SetBkColor(hdc, state.palette.surface_alt);
                    LRESULT(state.brush_surface_alt.0 as isize)
                } else if target_hwnd == state.hwnd_edit_refine {
                    SetTextColor(hdc, state.palette.text);
                    SetBkColor(hdc, state.palette.input_bg);
                    LRESULT(state.brush_input.0 as isize)
                } else {
                    SetTextColor(hdc, state.palette.text);
                    SetBkColor(hdc, state.palette.surface);
                    LRESULT(state.brush_surface.0 as isize)
                }
            }
        }
        WM_DRAWITEM => {
            let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            paint_owner_draw_button(dis, state);
            LRESULT(1)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            paint_popup_chrome(hwnd, hdc, state);
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            match id {
                ID_BTN_CLOSE => unsafe {
                    let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_CLOSED, WPARAM(0), LPARAM(0));
                },
                ID_BTN_TOGGLE_ORIG => {
                    state.preview_mode = if state.preview_mode == PreviewMode::Original {
                        PreviewMode::None
                    } else {
                        PreviewMode::Original
                    };
                    sync_preview_editor(state);
                    layout_children(hwnd, state);
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                ID_BTN_TOGGLE_DIFF => {
                    state.preview_mode = if state.preview_mode == PreviewMode::Diff {
                        PreviewMode::None
                    } else {
                        PreviewMode::Diff
                    };
                    sync_preview_editor(state);
                    layout_children(hwnd, state);
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                ID_CHIP_SHORTER => {
                    let inst = i18n::tr(state.lang, "再精简一些，去掉冗余描述，保留核心约束。", "Make it shorter and tighter while keeping key constraints.");
                    post_refine_instruction(state, inst.to_owned());
                }
                ID_CHIP_DETAIL => {
                    let inst = i18n::tr(state.lang, "补充更具体的执行约束、边界条件和验收标准。", "Add more concrete constraints, edge cases, and verification criteria.");
                    post_refine_instruction(state, inst.to_owned());
                }
                ID_CHIP_ENGLISH => {
                    post_refine_instruction(state, "Rewrite this prompt in clear, natural, professional English while preserving every requirement.".to_owned());
                }
                ID_CHIP_STRUCT => {
                    let inst = i18n::tr(state.lang, "整理为清晰的结构化格式（目标 / 约束 / 输出）。", "Reorganize cleanly into Goal / Constraints / Output structure.");
                    post_refine_instruction(state, inst.to_owned());
                }
                ID_BTN_REFINE => {
                    let custom = read_editor_text(state.hwnd_edit_refine);
                    if !custom.trim().is_empty() {
                        post_refine_instruction(state, custom);
                        let empty = win_util::to_wide_null("");
                        unsafe {
                            let _ = SetWindowTextW(state.hwnd_edit_refine, PCWSTR(empty.as_ptr()));
                        }
                    }
                }
                ID_BTN_CONTEXT_PILL => show_context_menu(hwnd, state),
                ID_BTN_CLIP_REF => unsafe {
                    let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_TOGGLE_CLIP_REF, WPARAM(0), LPARAM(0));
                },
                ID_BTN_REGEN => {
                    let msg = if state.streaming {
                        WM_APP_POPUP_STOP
                    } else {
                        WM_APP_POPUP_REGENERATE
                    };
                    unsafe {
                        let _ = PostMessageW(Some(state.controller_hwnd), msg, WPARAM(0), LPARAM(0));
                    }
                }
                ID_BTN_COPY => {
                    let txt = read_editor_text(state.hwnd_edit_main);
                    if !txt.is_empty() && clipboard::write_unicode_text(&txt).is_ok() {
                        state.status_text = i18n::tr(state.lang, "已复制到剪贴板", "Copied to clipboard").to_owned();
                        state.is_error = false;
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), Some(&state.status_rect), false);
                            let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_COPIED, WPARAM(0), LPARAM(0));
                        }
                    }
                }
                ID_BTN_REPLACE => unsafe {
                    let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_REPLACE, WPARAM(0), LPARAM(0));
                },
                ID_BTN_SETTINGS => unsafe {
                    let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
                },
                ID_BTN_TEMPLATE => show_template_picker(hwnd, state),
                ID_BTN_PROFILE => show_profile_picker(hwnd, state),
                _ => {}
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn show_profile_picker(hwnd: HWND, state: &PopupState) {
    if state.profiles.is_empty() {
        return;
    }
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    for (idx, p) in state.profiles.iter().enumerate() {
        let flags = if p.id == state.active_profile_id {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let label = win_util::to_wide_null(&format!("{} ({})", p.name, p.api.model));
        unsafe {
            let _ = AppendMenuW(menu, flags, idx + 1, PCWSTR(label.as_ptr()));
        }
    }
    let mut pt = POINT::default();
    let mut btn_rect = RECT::default();
    if unsafe { GetWindowRect(state.hwnd_btn_profile, &mut btn_rect).is_ok() } {
        pt.x = btn_rect.left;
        pt.y = btn_rect.bottom + 4;
    } else {
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
    }
    let cmd = unsafe {
        TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_TOPALIGN.0, pt.x, pt.y, hwnd, None)
    };
    unsafe {
        let _ = DestroyMenu(menu);
    }
    if cmd.0 > 0 {
        let chosen_idx = (cmd.0 - 1) as usize;
        if chosen_idx < state.profiles.len() {
            unsafe {
                let _ = PostMessageW(
                    Some(state.controller_hwnd),
                    WM_APP_POPUP_SELECT_PROFILE,
                    WPARAM(chosen_idx),
                    LPARAM(0),
                );
            }
        }
    }
}

fn show_template_picker(hwnd: HWND, state: &PopupState) {
    if state.templates.is_empty() {
        return;
    }
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    for (idx, tmpl) in state.templates.iter().enumerate() {
        let flags = if tmpl.id == state.active_template_id {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let label = win_util::to_wide_null(i18n::display_template_name(state.lang, &tmpl.id, &tmpl.name));
        unsafe {
            let _ = AppendMenuW(menu, flags, idx + 1, PCWSTR(label.as_ptr()));
        }
    }
    let mut pt = POINT::default();
    let mut btn_rect = RECT::default();
    if unsafe { GetWindowRect(state.hwnd_btn_template, &mut btn_rect).is_ok() } {
        pt.x = btn_rect.left;
        pt.y = btn_rect.bottom + 4;
    } else {
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
    }
    let cmd = unsafe {
        TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_TOPALIGN.0, pt.x, pt.y, hwnd, None)
    };
    unsafe {
        let _ = DestroyMenu(menu);
    }
    if cmd.0 > 0 {
        let chosen_idx = (cmd.0 - 1) as usize;
        if chosen_idx < state.templates.len() {
            unsafe {
                let _ = PostMessageW(
                    Some(state.controller_hwnd),
                    WM_APP_POPUP_SELECT_TEMPLATE,
                    WPARAM(chosen_idx),
                    LPARAM(0),
                );
            }
        }
    }
}

fn sync_preview_editor(state: &PopupState) {
    match state.preview_mode {
        PreviewMode::None => {}
        PreviewMode::Original => {
            let win_txt = state.original_text.replace("\r\n", "\n").replace('\n', "\r\n");
            let wide = win_util::to_wide_null(&win_txt);
            unsafe {
                let _ = SetWindowTextW(state.hwnd_edit_orig, PCWSTR(wide.as_ptr()));
            }
            style_editors(state);
        }
        PreviewMode::Context => {
            let win_txt = state.context_text.replace("\r\n", "\n").replace('\n', "\r\n");
            let wide = win_util::to_wide_null(&win_txt);
            unsafe {
                let _ = SetWindowTextW(state.hwnd_edit_orig, PCWSTR(wide.as_ptr()));
            }
            style_editors(state);
        }
        PreviewMode::Diff => {
            let new_text = read_editor_text(state.hwnd_edit_main);
            render_diff_into_preview(state, &state.original_text, &new_text);
        }
    }
}

fn render_diff_into_preview(state: &PopupState, old: &str, new: &str) {
    let ed = state.hwnd_edit_orig;
    let ops = diff::compute_diff(old, new);
    if !state.using_richedit {
        let mut plain = String::new();
        for op in &ops {
            match op {
                DiffOp::Equal(s) => plain.push_str(s),
                DiffOp::Delete(s) => plain.push_str(&format!("[-{s}-]")),
                DiffOp::Insert(s) => plain.push_str(&format!("[+{s}+]")),
            }
        }
        let win_txt = plain.replace("\r\n", "\n").replace('\n', "\r\n");
        let wide = win_util::to_wide_null(&win_txt);
        unsafe {
            let _ = SetWindowTextW(ed, PCWSTR(wide.as_ptr()));
        }
        return;
    }

    let del_fg = if state.palette.is_dark { COLORREF(0x008A_8AFF) } else { COLORREF(0x001E_1EB8) };
    let del_bg = if state.palette.is_dark { COLORREF(0x0024_204A) } else { COLORREF(0x00E4_E4FF) };
    let ins_fg = if state.palette.is_dark { COLORREF(0x008E_E68A) } else { COLORREF(0x001B_6E1B) };
    let ins_bg = if state.palette.is_dark { COLORREF(0x0020_4224) } else { COLORREF(0x00E2_F7E2) };

    unsafe {
        let _ = SendMessageW(ed, EM_SETREADONLY, Some(WPARAM(0)), Some(LPARAM(0)));
        let empty = win_util::to_wide_null("");
        let _ = SetWindowTextW(ed, PCWSTR(empty.as_ptr()));

        let mut cursor_utf16: usize = 0;
        for op in &ops {
            let (raw, fg, bg, strike) = match op {
                DiffOp::Equal(s) => (s.as_str(), state.palette.text_muted, state.palette.surface_alt, false),
                DiffOp::Delete(s) => (s.as_str(), del_fg, del_bg, true),
                DiffOp::Insert(s) => (s.as_str(), ins_fg, ins_bg, false),
            };
            if raw.is_empty() {
                continue;
            }
            let win_seg = raw.replace("\r\n", "\n").replace('\n', "\r\n");
            let wide = win_util::to_wide_null(&win_seg);
            let seg_len = wide.len().saturating_sub(1);
            let _ = SendMessageW(ed, EM_SETSEL, Some(WPARAM(cursor_utf16)), Some(LPARAM(cursor_utf16 as isize)));
            let _ = SendMessageW(ed, EM_REPLACESEL, Some(WPARAM(0)), Some(LPARAM(wide.as_ptr() as isize)));
            let _ = SendMessageW(
                ed,
                EM_SETSEL,
                Some(WPARAM(cursor_utf16)),
                Some(LPARAM((cursor_utf16 + seg_len) as isize)),
            );

            let mut cf = CHARFORMAT2W {
                Base: CHARFORMATW {
                    cbSize: size_of::<CHARFORMAT2W>() as u32,
                    dwMask: CFM_COLOR | CFM_BACKCOLOR | CFM_STRIKEOUT | CFM_FACE | CFM_SIZE,
                    dwEffects: if strike { CFE_STRIKEOUT } else { Default::default() },
                    yHeight: 10 * 20,
                    crTextColor: fg,
                    ..Default::default()
                },
                crBackColor: bg,
                ..Default::default()
            };
            let face_units: Vec<u16> = "Microsoft YaHei UI".encode_utf16().collect();
            let copy_len = face_units.len().min(cf.Base.szFaceName.len() - 1);
            cf.Base.szFaceName[..copy_len].copy_from_slice(&face_units[..copy_len]);
            let _ = SendMessageW(
                ed,
                EM_SETCHARFORMAT,
                Some(WPARAM(SCF_SELECTION as usize)),
                Some(LPARAM((&cf as *const CHARFORMAT2W) as isize)),
            );
            cursor_utf16 += seg_len;
        }
        let _ = SendMessageW(ed, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0)));
        let _ = SendMessageW(ed, EM_SETREADONLY, Some(WPARAM(1)), Some(LPARAM(0)));
    }
}

fn show_context_menu(hwnd: HWND, state: &mut PopupState) {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };

    const CMD_TOGGLE_CTX: usize = 1;
    const CMD_PICK_PROJ: usize = 2;
    const CMD_CLEAR_MEM: usize = 3;
    const CMD_VIEW_CTX: usize = 4;
    const CMD_TOGGLE_REDACT: usize = 5;

    let toggle_w = win_util::to_wide_null(i18n::tr(state.lang, "启用上下文感知", "Enable Context Awareness"));
    let redact_w = win_util::to_wide_null(i18n::tr(
        state.lang,
        "发送前本地敏感信息脱敏",
        "Redact Secrets Locally",
    ));
    let pick_w = win_util::to_wide_null(i18n::tr(
        state.lang,
        "绑定 / 切换项目目录...",
        "Bind / Switch Project Folder...",
    ));
    let clear_w = win_util::to_wide_null(&match state.lang {
        Lang::Zh => format!("清除本会话记忆 ({} 轮)", state.history_count),
        Lang::En => format!("Clear Session Memory ({})", state.history_count),
    });
    let view_w = win_util::to_wide_null(if state.preview_mode == PreviewMode::Context {
        i18n::tr(state.lang, "隐藏本次注入的上下文", "Hide Injected Context")
    } else {
        i18n::tr(state.lang, "查看本次注入的上下文", "Inspect Injected Context")
    });

    unsafe {
        let _ = AppendMenuW(
            menu,
            MF_STRING | if state.context_enabled { MF_CHECKED } else { MF_UNCHECKED },
            CMD_TOGGLE_CTX,
            PCWSTR(toggle_w.as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING | if state.redact_enabled { MF_CHECKED } else { MF_UNCHECKED },
            CMD_TOGGLE_REDACT,
            PCWSTR(redact_w.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_PICK_PROJ, PCWSTR(pick_w.as_ptr()));
        let _ = AppendMenuW(
            menu,
            MF_STRING | if state.history_count == 0 { MF_GRAYED } else { MF_UNCHECKED },
            CMD_CLEAR_MEM,
            PCWSTR(clear_w.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING | if state.preview_mode == PreviewMode::Context { MF_CHECKED } else { MF_UNCHECKED },
            CMD_VIEW_CTX,
            PCWSTR(view_w.as_ptr()),
        );
    }

    let mut pt = POINT::default();
    let mut btn_rect = RECT::default();
    if unsafe { GetWindowRect(state.hwnd_btn_context, &mut btn_rect).is_ok() } {
        pt.x = btn_rect.left;
        pt.y = btn_rect.bottom + 4;
    } else {
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
    }

    let cmd = unsafe {
        TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_TOPALIGN.0, pt.x, pt.y, hwnd, None)
    };
    unsafe {
        let _ = DestroyMenu(menu);
    }

    match cmd.0 as usize {
        CMD_TOGGLE_CTX => unsafe {
            let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_TOGGLE_CONTEXT, WPARAM(0), LPARAM(0));
        },
        CMD_TOGGLE_REDACT => unsafe {
            let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_TOGGLE_REDACT, WPARAM(0), LPARAM(0));
        },
        CMD_PICK_PROJ => unsafe {
            let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_PICK_PROJECT, WPARAM(0), LPARAM(0));
        },
        CMD_CLEAR_MEM => unsafe {
            let _ = PostMessageW(Some(state.controller_hwnd), WM_APP_POPUP_CLEAR_MEMORY, WPARAM(0), LPARAM(0));
        },
        CMD_VIEW_CTX => {
            state.preview_mode = if state.preview_mode == PreviewMode::Context {
                PreviewMode::None
            } else {
                PreviewMode::Context
            };
            sync_preview_editor(state);
            layout_children(hwnd, state);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        _ => {}
    }
}

fn paint_popup_chrome(hwnd: HWND, hdc: windows::Win32::Graphics::Gdi::HDC, state: &PopupState) {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc).is_err() } {
        return;
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let d = state.dpi;
    let sc = |v: i32| scale_px(v, d);

    unsafe {
        let mem_dc = CreateCompatibleDC(Some(hdc));
        let bmp = windows::Win32::Graphics::Gdi::CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem_dc, bmp.into());

        FillRect(mem_dc, &rc, state.brush_bg);
        let border_pen = CreatePen(PS_SOLID, 1, state.palette.border);
        let old_pen = SelectObject(mem_dc, border_pen.into());
        let old_brush = SelectObject(
            mem_dc,
            windows::Win32::Graphics::Gdi::GetStockObject(windows::Win32::Graphics::Gdi::NULL_BRUSH),
        );
        let _ = windows::Win32::Graphics::Gdi::Rectangle(mem_dc, 0, 0, w, h);

        let pad = sc(14);
        let header_h = sc(40);
        let ctx_bar_h = sc(26);
        let refine_h = sc(28);
        let footer_h = sc(42);
        let status_h = sc(20);
        let gap = sc(6);
        let radius = sc(10);

        let icon_sz = sc(20);
        if !state.icon.is_invalid() {
            let _ = DrawIconEx(mem_dc, pad, (header_h - icon_sz) / 2, state.icon, icon_sz, icon_sz, 0, None, DI_NORMAL);
        }

        SetBkMode(mem_dc, TRANSPARENT);
        SetTextColor(mem_dc, state.palette.text);
        let old_font = SelectObject(mem_dc, state.font_title.into());
        let title_right = if state.profiles.len() > 1 {
            w - sc(275)
        } else {
            w - sc(175)
        };
        let mut title_rc = RECT {
            left: pad + icon_sz + sc(8),
            top: 0,
            right: title_right.max(pad + icon_sz + sc(60)),
            bottom: header_h,
        };
        let mut title_w = win_util::to_wide_null(match (state.lang, state.scope) {
            (Lang::Zh, ReadScope::Selection) => "Wandlet · 选区",
            (Lang::Zh, ReadScope::FullInput) => "Wandlet",
            (Lang::En, ReadScope::Selection) => "Wandlet · Selection",
            (Lang::En, ReadScope::FullInput) => "Wandlet",
        });
        DrawTextW(mem_dc, &mut title_w, &mut title_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

        let mut content_top = header_h + sc(2) + ctx_bar_h + sc(6);
        let refine_y = h - footer_h - status_h - pad - refine_h + sc(4);
        let content_bottom = refine_y - sc(6);
        let content_w = (w - pad * 2).max(160);

        if state.preview_mode != PreviewMode::None {
            let orig_h = sc(92).min(((content_bottom - content_top) / 3).max(56));
            let _ = SelectObject(mem_dc, state.brush_surface_alt.into());
            let _ = RoundRect(mem_dc, pad, content_top, pad + content_w, content_top + orig_h, radius, radius);
            content_top += orig_h + gap;
        }

        let main_h = (content_bottom - content_top).max(60);
        let _ = SelectObject(mem_dc, state.brush_surface.into());
        let _ = RoundRect(mem_dc, pad, content_top, pad + content_w, content_top + main_h, radius, radius);

        // Rounded background for inline refinement input box
        let _ = SelectObject(mem_dc, state.brush_input.into());
        let rr = state.refine_card_rect;
        let _ = RoundRect(mem_dc, rr.left, rr.top, rr.right, rr.bottom, sc(6), sc(6));

        // Status line
        let _ = SelectObject(mem_dc, state.font_small.into());
        let status_color = if state.is_error {
            state.palette.error
        } else if state.is_thinking {
            state.palette.warning
        } else if state.streaming {
            state.palette.accent_hover
        } else {
            state.palette.text_muted
        };
        SetTextColor(mem_dc, status_color);
        let mut status_rc = state.status_rect;
        let mut status_w = win_util::to_wide_null(&state.status_text);
        DrawTextW(mem_dc, &mut status_w, &mut status_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

        let _ = windows::Win32::Graphics::Gdi::BitBlt(
            hdc,
            0,
            0,
            w,
            h,
            Some(mem_dc),
            0,
            0,
            windows::Win32::Graphics::Gdi::SRCCOPY,
        );

        let _ = SelectObject(mem_dc, old_font);
        let _ = SelectObject(mem_dc, old_brush);
        let _ = SelectObject(mem_dc, old_pen);
        let _ = DeleteObject(border_pen.into());
        let _ = SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
    }
}

fn paint_owner_draw_button(dis: &DRAWITEMSTRUCT, state: &PopupState) {
    let id = dis.CtlID as usize;
    let rc = dis.rcItem;
    let hdc = dis.hDC;
    let is_hover = (dis.itemState.0 & windows::Win32::UI::Controls::ODS_HOTLIGHT.0) != 0
        || crate::ui::is_control_hovered(dis.hwndItem);
    let is_pressed = (dis.itemState.0 & windows::Win32::UI::Controls::ODS_SELECTED.0) != 0;

    let is_primary = id == ID_BTN_REPLACE;
    let is_close = id == ID_BTN_CLOSE;
    let is_active_chip = (id == ID_BTN_CLIP_REF && state.clip_attached)
        || (id == ID_BTN_CONTEXT_PILL && state.context_enabled)
        || (id == ID_BTN_TOGGLE_ORIG && state.preview_mode == PreviewMode::Original)
        || (id == ID_BTN_TOGGLE_DIFF && state.preview_mode == PreviewMode::Diff);

    let bg: COLORREF = if is_primary {
        if is_hover || is_pressed { state.palette.accent_hover } else { state.palette.accent }
    } else if is_close {
        if is_hover || is_pressed { state.palette.error } else { state.palette.bg }
    } else if is_active_chip {
        if is_hover || is_pressed { state.palette.btn_hover } else { state.palette.accent_soft }
    } else if is_hover || is_pressed {
        state.palette.btn_hover
    } else {
        state.palette.btn_bg
    };

    let fg: COLORREF = if is_primary || (is_close && (is_hover || is_pressed)) {
        state.palette.accent_text
    } else if is_close {
        state.palette.text_muted
    } else {
        state.palette.text
    };

    let border: COLORREF = if is_primary || (id == ID_BTN_CLIP_REF && state.clip_attached) {
        state.palette.accent
    } else if is_close {
        bg
    } else {
        state.palette.border
    };

    let radius = scale_px(6, state.dpi);

    unsafe {
        FillRect(hdc, &rc, state.brush_bg);
        let brush = CreateSolidBrush(bg);
        let pen: HPEN = CreatePen(PS_SOLID, 1, border);
        let old_b = SelectObject(hdc, brush.into());
        let old_p = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);

        let len = GetWindowTextLengthW(dis.hwndItem);
        if len > 0 {
            let mut buf = vec![0u16; (len as usize) + 2];
            let read = GetWindowTextW(dis.hwndItem, &mut buf);
            if read > 0 {
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, fg);
                let old_f = SelectObject(hdc, state.font_small.into());
                let mut text_rc = rc;
                DrawTextW(
                    hdc,
                    &mut buf[..read as usize],
                    &mut text_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                let _ = SelectObject(hdc, old_f);
            }
        }

        let _ = SelectObject(hdc, old_b);
        let _ = SelectObject(hdc, old_p);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}
