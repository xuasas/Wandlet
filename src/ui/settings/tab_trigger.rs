use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, SelectObject, SetTextColor};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SetFocus, VK_CONTROL, VK_F1, VK_F12, VK_MENU, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SW_SHOW, SWP_NOZORDER, SetWindowPos, ShowWindow, WM_CHAR, WM_KEYDOWN,
    WM_NCDESTROY, WM_SYSKEYDOWN,
};

use crate::config::{LanguageMode, ThemeMode, WandPosition};
use crate::i18n;
use crate::state::scale_px;

use super::{
    SettingsState, WM_APP_SETTINGS_CHECK_UPDATE, apply_live_language, apply_live_theme, draw_label,
    draw_text_line, make_btn, make_edit, place_single_edit, redraw_all, write_text,
};

pub(super) const ID_SW_ENABLED: usize = 230;
pub(super) const ID_SW_DELIMITER: usize = 231;
pub(super) const ID_SW_SELECTION_FIRST: usize = 283;
pub(super) const ID_SW_AUTOSTART: usize = 284;
pub(super) const ID_EDIT_DEBOUNCE: usize = 232;
pub(super) const ID_EDIT_MIN_CHARS: usize = 233;
pub(super) const ID_EDIT_HOTKEY: usize = 234;
pub(super) const ID_BTN_RECORD_HOTKEY: usize = 285;
pub(super) const ID_SEG_WAND_BR: usize = 235;
pub(super) const ID_SEG_WAND_TR: usize = 236;
pub(super) const ID_SEG_THEME_SYS: usize = 237;
pub(super) const ID_SEG_THEME_DARK: usize = 238;
pub(super) const ID_SEG_THEME_LIGHT: usize = 239;
pub(super) const ID_SEG_LANG_AUTO: usize = 265;
pub(super) const ID_SEG_LANG_ZH: usize = 266;
pub(super) const ID_SEG_LANG_EN: usize = 267;
pub(super) const ID_BTN_CHECK_UPDATE: usize = 286;

const SUBCLASS_HOTKEY_ID: usize = 92;

pub(super) fn build_controls(
    hwnd: HWND,
    s: &mut SettingsState,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) {
    let lang = s.lang;
    s.sw_enabled = make_btn(hwnd, hinstance, ID_SW_ENABLED, i18n::tr(lang, "启用后台自动感知", "Enable background auto-sense"));
    s.sw_delimiter = make_btn(hwnd, hinstance, ID_SW_DELIMITER, i18n::tr(lang, "仅在标点 / 空格 / 回车后触发", "Trigger only after punctuation / space / enter"));
    s.sw_selection_first = make_btn(hwnd, hinstance, ID_SW_SELECTION_FIRST, i18n::tr(lang, "选区优先（有选中文本时仅替换选区）", "Selection-first (replace selected text only)"));
    s.sw_autostart = make_btn(hwnd, hinstance, ID_SW_AUTOSTART, i18n::tr(lang, "开机自动启动 Wandlet", "Launch Wandlet on Windows startup"));

    s.edit_debounce = make_edit(hwnd, hinstance, s, ID_EDIT_DEBOUNCE, &s.working_cfg.trigger.debounce_ms.to_string(), false);
    s.edit_min_chars = make_edit(hwnd, hinstance, s, ID_EDIT_MIN_CHARS, &s.working_cfg.trigger.min_chars.to_string(), false);
    s.edit_hotkey = make_edit(hwnd, hinstance, s, ID_EDIT_HOTKEY, &s.working_cfg.trigger.hotkey, false);
    s.btn_record_hotkey = make_btn(hwnd, hinstance, ID_BTN_RECORD_HOTKEY, i18n::tr(lang, "录制", "Record"));

    unsafe {
        let _ = SetWindowSubclass(s.edit_hotkey, Some(hotkey_subclass_proc), SUBCLASS_HOTKEY_ID, hwnd.0 as usize);
    }

    s.seg_wand_br = make_btn(hwnd, hinstance, ID_SEG_WAND_BR, i18n::tr(lang, "右下角", "Bottom-Right"));
    s.seg_wand_tr = make_btn(hwnd, hinstance, ID_SEG_WAND_TR, i18n::tr(lang, "右上角", "Top-Right"));
    s.seg_theme_sys = make_btn(hwnd, hinstance, ID_SEG_THEME_SYS, i18n::tr(lang, "跟随系统", "System"));
    s.seg_theme_dark = make_btn(hwnd, hinstance, ID_SEG_THEME_DARK, i18n::tr(lang, "深色模式", "Dark"));
    s.seg_theme_light = make_btn(hwnd, hinstance, ID_SEG_THEME_LIGHT, i18n::tr(lang, "浅色模式", "Light"));
    s.seg_lang_auto = make_btn(hwnd, hinstance, ID_SEG_LANG_AUTO, i18n::tr(lang, "跟随系统", "Auto"));
    s.seg_lang_zh = make_btn(hwnd, hinstance, ID_SEG_LANG_ZH, "简体中文");
    s.seg_lang_en = make_btn(hwnd, hinstance, ID_SEG_LANG_EN, "English");
    s.btn_check_update = make_btn(hwnd, hinstance, ID_BTN_CHECK_UPDATE, i18n::tr(lang, "检查更新", "Check Updates"));
}

pub(super) fn switch_state(s: &SettingsState, id: usize) -> Option<bool> {
    match id {
        ID_SW_ENABLED => Some(s.working_cfg.trigger.enabled),
        ID_SW_DELIMITER => Some(s.working_cfg.trigger.only_after_delimiter),
        ID_SW_SELECTION_FIRST => Some(s.working_cfg.trigger.selection_first),
        ID_SW_AUTOSTART => Some(s.autostart_enabled),
        _ => None,
    }
}

pub(super) fn layout(s: &mut SettingsState, x: i32, w: i32, top: i32, _bottom: i32) {
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);
    let sw_h = sc(34);
    let gap_sw = sc(6);
    for (i, sw) in [s.sw_enabled, s.sw_delimiter, s.sw_selection_first, s.sw_autostart].into_iter().enumerate() {
        unsafe {
            let _ = SetWindowPos(sw, None, x, top + (i as i32) * (sw_h + gap_sw), w, sw_h, SWP_NOZORDER);
            let _ = ShowWindow(sw, SW_SHOW);
        }
    }

    let y_inputs = top + 4 * (sw_h + gap_sw) + sc(26);
    let gap = sc(10);
    let ch = sc(32);
    let deb_w = sc(120);
    let min_w = sc(100);
    let rec_w = sc(64);
    let hk_w = (w - deb_w - min_w - rec_w - gap * 3).max(120);
    place_single_edit(s.edit_debounce, x, y_inputs, deb_w, ch, d, &mut s.paint_cards);
    place_single_edit(s.edit_min_chars, x + deb_w + gap, y_inputs, min_w, ch, d, &mut s.paint_cards);
    place_single_edit(s.edit_hotkey, x + deb_w + min_w + gap * 2, y_inputs, hk_w, ch, d, &mut s.paint_cards);
    unsafe {
        let _ = SetWindowPos(s.btn_record_hotkey, None, x + deb_w + min_w + hk_w + gap * 3, y_inputs, rec_w, ch, SWP_NOZORDER);
        let _ = ShowWindow(s.btn_record_hotkey, SW_SHOW);
    }

    let y_pos = y_inputs + sc(60);
    let seg_w = sc(102);
    for (i, btn) in [s.seg_wand_br, s.seg_wand_tr].into_iter().enumerate() {
        unsafe {
            let _ = SetWindowPos(btn, None, x + (i as i32) * (seg_w + sc(8)), y_pos, seg_w, sc(30), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
    }

    let y_theme = y_pos + sc(60);
    for (i, btn) in [s.seg_theme_sys, s.seg_theme_dark, s.seg_theme_light].into_iter().enumerate() {
        unsafe {
            let _ = SetWindowPos(btn, None, x + (i as i32) * (seg_w + sc(8)), y_theme, seg_w, sc(30), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
    }

    let y_lang = y_theme + sc(60);
    for (i, btn) in [s.seg_lang_auto, s.seg_lang_zh, s.seg_lang_en].into_iter().enumerate() {
        unsafe {
            let _ = SetWindowPos(btn, None, x + (i as i32) * (seg_w + sc(8)), y_lang, seg_w, sc(30), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
    }

    unsafe {
        let _ = SetWindowPos(s.btn_check_update, None, x + w - sc(112), y_lang, sc(112), sc(30), SWP_NOZORDER);
        let _ = ShowWindow(s.btn_check_update, SW_SHOW);
    }
}

pub(super) fn paint(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    s: &SettingsState,
    x: i32,
    w: i32,
    top: i32,
) {
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);
    let sw_h = sc(34);
    let gap_sw = sc(6);
    let y_inputs = top + 4 * (sw_h + gap_sw) + sc(26);
    let gap = sc(10);
    let deb_w = sc(120);
    let min_w = sc(100);
    draw_label(hdc, i18n::tr(s.lang, "停顿阈值 (ms)", "Debounce (ms)"), x, y_inputs - sc(22), deb_w, d);
    draw_label(hdc, i18n::tr(s.lang, "最少字数", "Min Chars"), x + deb_w + gap, y_inputs - sc(22), min_w, d);
    draw_label(hdc, i18n::tr(s.lang, "全局热键（点击右侧录制）", "Global Hotkey (click Record)"), x + deb_w + min_w + gap * 2, y_inputs - sc(22), sc(240), d);

    let y_pos = y_inputs + sc(60);
    let y_theme = y_pos + sc(60);
    let y_lang = y_theme + sc(60);
    draw_label(hdc, i18n::tr(s.lang, "魔法棒悬浮位置", "Wand Position"), x, y_pos - sc(22), w, d);
    draw_label(hdc, i18n::tr(s.lang, "界面主题（实时预览）", "Theme (Live Preview)"), x, y_theme - sc(22), w, d);
    draw_label(hdc, i18n::tr(s.lang, "界面语言（默认跟随系统）", "Interface Language (Auto = OS)"), x, y_lang - sc(22), w, d);

    unsafe {
        let _ = SelectObject(hdc, s.font_small.into());
        let color = match s.update_is_error {
            Some(true) => s.palette.error,
            Some(false) => s.palette.success,
            None => s.palette.text_muted,
        };
        SetTextColor(hdc, color);
        draw_text_line(hdc, &s.update_status, x, y_lang + sc(34), x + w, y_lang + sc(56), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    }
}

pub(super) fn apply_language(s: &SettingsState) {
    let lang = s.lang;
    write_text(s.sw_enabled, i18n::tr(lang, "启用后台自动感知", "Enable background auto-sense"));
    write_text(s.sw_delimiter, i18n::tr(lang, "仅在标点 / 空格 / 回车后触发", "Trigger only after punctuation / space / enter"));
    write_text(s.sw_selection_first, i18n::tr(lang, "选区优先（有选中文本时仅替换选区）", "Selection-first (replace selected text only)"));
    write_text(s.sw_autostart, i18n::tr(lang, "开机自动启动 Wandlet", "Launch Wandlet on Windows startup"));
    write_text(s.btn_record_hotkey, if s.recording_hotkey { i18n::tr(lang, "按键…", "Press…") } else { i18n::tr(lang, "录制", "Record") });
    write_text(s.seg_wand_br, i18n::tr(lang, "右下角", "Bottom-Right"));
    write_text(s.seg_wand_tr, i18n::tr(lang, "右上角", "Top-Right"));
    write_text(s.seg_theme_sys, i18n::tr(lang, "跟随系统", "System"));
    write_text(s.seg_theme_dark, i18n::tr(lang, "深色模式", "Dark"));
    write_text(s.seg_theme_light, i18n::tr(lang, "浅色模式", "Light"));
    write_text(s.seg_lang_auto, i18n::tr(lang, "跟随系统", "Auto"));
    write_text(s.btn_check_update, i18n::tr(lang, "检查更新", "Check Updates"));
}

pub(super) fn handle_command(hwnd: HWND, s: &mut SettingsState, id: usize) -> bool {
    match id {
        ID_SW_ENABLED => {
            s.working_cfg.trigger.enabled = !s.working_cfg.trigger.enabled;
            redraw_all(s.sw_enabled);
        }
        ID_SW_DELIMITER => {
            s.working_cfg.trigger.only_after_delimiter = !s.working_cfg.trigger.only_after_delimiter;
            redraw_all(s.sw_delimiter);
        }
        ID_SW_SELECTION_FIRST => {
            s.working_cfg.trigger.selection_first = !s.working_cfg.trigger.selection_first;
            redraw_all(s.sw_selection_first);
        }
        ID_SW_AUTOSTART => {
            s.autostart_enabled = !s.autostart_enabled;
            redraw_all(s.sw_autostart);
        }
        ID_BTN_RECORD_HOTKEY => {
            s.recording_hotkey = !s.recording_hotkey;
            write_text(s.btn_record_hotkey, if s.recording_hotkey { i18n::tr(s.lang, "按键…", "Press…") } else { i18n::tr(s.lang, "录制", "Record") });
            if s.recording_hotkey {
                unsafe { let _ = SetFocus(Some(s.edit_hotkey)); }
            }
            redraw_all(s.btn_record_hotkey);
        }
        ID_SEG_WAND_BR | ID_SEG_WAND_TR => {
            s.working_cfg.trigger.wand_position = if id == ID_SEG_WAND_TR { WandPosition::TopRight } else { WandPosition::BottomRight };
            redraw_all(hwnd);
        }
        ID_SEG_THEME_SYS | ID_SEG_THEME_DARK | ID_SEG_THEME_LIGHT => {
            let theme = match id { ID_SEG_THEME_DARK => ThemeMode::Dark, ID_SEG_THEME_LIGHT => ThemeMode::Light, _ => ThemeMode::System };
            apply_live_theme(hwnd, s, theme);
        }
        ID_SEG_LANG_AUTO | ID_SEG_LANG_ZH | ID_SEG_LANG_EN => {
            let mode = match id { ID_SEG_LANG_ZH => LanguageMode::Zh, ID_SEG_LANG_EN => LanguageMode::En, _ => LanguageMode::Auto };
            s.working_cfg.ui.language = mode;
            s.lang = i18n::resolve_lang(mode);
            apply_live_language(hwnd, s);
        }
        ID_BTN_CHECK_UPDATE => {
            s.update_status = i18n::tr(s.lang, "正在检查更新...", "Checking for updates...").to_owned();
            s.update_is_error = None;
            unsafe {
                let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_CHECK_UPDATE, WPARAM(0), LPARAM(0));
            }
            redraw_all(hwnd);
        }
        _ => return false,
    }
    true
}

unsafe extern "system" fn hotkey_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    ref_data: usize,
) -> LRESULT {
    let parent = HWND(ref_data as *mut _);
    let ptr = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(parent, windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA) } as *mut SettingsState;
    if !ptr.is_null() {
        let s = unsafe { &mut *ptr };
        if s.recording_hotkey {
            if msg == WM_CHAR {
                return LRESULT(0);
            }
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                let vk = wparam.0 as u16;
                // Ignore standalone modifier presses.
                if matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
                    return LRESULT(0);
                }
                let ctrl = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) < 0 };
                let alt = unsafe { GetAsyncKeyState(i32::from(VK_MENU.0)) < 0 };
                let shift = unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) < 0 };
                if let Some(key_name) = vk_to_name(vk)
                    && (ctrl || alt || shift)
                {
                    let mut parts = Vec::new();
                    if ctrl { parts.push("Ctrl"); }
                    if alt { parts.push("Alt"); }
                    if shift { parts.push("Shift"); }
                    parts.push(key_name);
                    let spec = parts.join("+");
                    write_text(hwnd, &spec);
                    s.recording_hotkey = false;
                    write_text(s.btn_record_hotkey, i18n::tr(s.lang, "录制", "Record"));
                    redraw_all(s.btn_record_hotkey);
                }
                return LRESULT(0);
            }
        }
    }
    if msg == WM_NCDESTROY {
        unsafe { let _ = RemoveWindowSubclass(hwnd, Some(hotkey_subclass_proc), SUBCLASS_HOTKEY_ID); }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn vk_to_name(vk: u16) -> Option<&'static str> {
    if (b'A' as u16..=b'Z' as u16).contains(&vk) || (b'0' as u16..=b'9' as u16).contains(&vk) {
        static LETTERS: &[&str] = &[
            "0","1","2","3","4","5","6","7","8","9",
            "A","B","C","D","E","F","G","H","I","J","K","L","M","N","O","P","Q","R","S","T","U","V","W","X","Y","Z",
        ];
        let idx = if vk <= b'9' as u16 { (vk - b'0' as u16) as usize } else { 10 + (vk - b'A' as u16) as usize };
        return LETTERS.get(idx).copied();
    }
    if (VK_F1.0..=VK_F12.0).contains(&vk) {
        static FKEYS: &[&str] = &["F1","F2","F3","F4","F5","F6","F7","F8","F9","F10","F11","F12"];
        return FKEYS.get((vk - VK_F1.0) as usize).copied();
    }
    match vk {
        x if x == VK_SPACE.0 => Some("Space"),
        x if x == VK_TAB.0 => Some("Tab"),
        _ => None,
    }
}
