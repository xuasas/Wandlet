use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, SelectObject, SetTextColor};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetWindowRect, MF_CHECKED, MF_GRAYED,
    MF_STRING, MF_UNCHECKED, SW_SHOW, SWP_NOZORDER, SetWindowPos, ShowWindow, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenuEx,
};
use windows::core::PCWSTR;

use crate::apps;
use crate::config::FilterMode;
use crate::i18n::{self, Lang};
use crate::state::scale_px;
use crate::win_util;

use super::{SettingsState, draw_text_line, make_btn, make_edit, place_multi_edit, read_text, redraw_all, write_text};

pub(super) const ID_SEG_FILTER_WHITE: usize = 240;
pub(super) const ID_SEG_FILTER_BLACK: usize = 241;
pub(super) const ID_SEG_FILTER_ALL: usize = 242;
pub(super) const ID_EDIT_FILTER_LIST: usize = 243;
pub(super) const ID_BTN_FILTER_RUNNING: usize = 290;

pub(super) fn build_controls(
    hwnd: HWND,
    s: &mut SettingsState,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) {
    let lang = s.lang;
    s.seg_filter_white = make_btn(hwnd, hinstance, ID_SEG_FILTER_WHITE, i18n::tr(lang, "白名单模式", "Whitelist"));
    s.seg_filter_black = make_btn(hwnd, hinstance, ID_SEG_FILTER_BLACK, i18n::tr(lang, "黑名单模式", "Blacklist"));
    s.seg_filter_all = make_btn(hwnd, hinstance, ID_SEG_FILTER_ALL, i18n::tr(lang, "所有应用", "All Apps"));
    s.btn_filter_running = make_btn(hwnd, hinstance, ID_BTN_FILTER_RUNNING, i18n::tr(lang, "+ 运行中窗口 ▾", "+ Running App ▾"));
    s.edit_filter_list = make_edit(hwnd, hinstance, s, ID_EDIT_FILTER_LIST, "", true);
    sync_filter_list_to_edit(s);
}

pub(super) fn sync_filter_list_to_edit(s: &SettingsState) {
    let list = match s.last_filter_mode {
        FilterMode::Whitelist => &s.working_cfg.filter.whitelist,
        FilterMode::Blacklist => &s.working_cfg.filter.blacklist,
        FilterMode::All => &Vec::new(),
    };
    write_text(s.edit_filter_list, &list.join("\n"));
    let enabled = s.last_filter_mode != FilterMode::All;
    unsafe {
        let _ = EnableWindow(s.edit_filter_list, enabled);
        let _ = EnableWindow(s.btn_filter_running, enabled);
    }
}

pub(super) fn save_edit_to_filter_list(s: &mut SettingsState) {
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

pub(super) fn layout(s: &mut SettingsState, x: i32, w: i32, top: i32, bottom: i32) {
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);
    let pick_w = sc(142);
    let seg_w = ((w - pick_w - sc(32)) / 3).min(sc(132));
    for (i, btn) in [s.seg_filter_white, s.seg_filter_black, s.seg_filter_all].into_iter().enumerate() {
        unsafe {
            let _ = SetWindowPos(btn, None, x + (i as i32) * (seg_w + sc(8)), top, seg_w, sc(32), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
    }
    unsafe {
        let _ = SetWindowPos(s.btn_filter_running, None, x + w - pick_w, top, pick_w, sc(32), SWP_NOZORDER);
        let _ = ShowWindow(s.btn_filter_running, SW_SHOW);
    }
    let y_list = top + sc(64);
    let list_h = (bottom - y_list).max(120);
    place_multi_edit(s.edit_filter_list, x, y_list, w, list_h, d, &mut s.paint_cards);
}

pub(super) fn paint(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    s: &SettingsState,
    x: i32,
    w: i32,
    top: i32,
) {
    let sc = |v: i32| scale_px(v, s.dpi);
    let hint = match (s.lang, s.last_filter_mode) {
        (Lang::Zh, FilterMode::Whitelist) => "白名单模式：仅在下方列出的进程中自动触发悬浮提示（每行一个 .exe）",
        (Lang::Zh, FilterMode::Blacklist) => "黑名单模式：除下方列出的进程外，其余应用均可触发（每行一个 .exe）",
        (Lang::Zh, FilterMode::All) => "所有应用模式：全局任意软件（除密码框、终端和本程序外）均启用自动感知",
        (Lang::En, FilterMode::Whitelist) => "Whitelist: auto-trigger only in processes listed below (one .exe per line)",
        (Lang::En, FilterMode::Blacklist) => "Blacklist: auto-trigger in all apps except those listed below (one .exe per line)",
        (Lang::En, FilterMode::All) => "All Apps: auto-trigger globally across non-password inputs",
    };
    unsafe {
        let _ = SelectObject(hdc, s.font_small.into());
        SetTextColor(hdc, s.palette.text_muted);
        draw_text_line(hdc, hint, x, top + sc(38), x + w, top + sc(58), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    }
}

pub(super) fn apply_language(s: &SettingsState) {
    let lang = s.lang;
    write_text(s.seg_filter_white, i18n::tr(lang, "白名单模式", "Whitelist"));
    write_text(s.seg_filter_black, i18n::tr(lang, "黑名单模式", "Blacklist"));
    write_text(s.seg_filter_all, i18n::tr(lang, "所有应用", "All Apps"));
    write_text(s.btn_filter_running, i18n::tr(lang, "+ 运行中窗口 ▾", "+ Running App ▾"));
}

pub(super) fn handle_command(hwnd: HWND, s: &mut SettingsState, id: usize) -> bool {
    match id {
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
        ID_BTN_FILTER_RUNNING => show_running_apps_menu(hwnd, s),
        _ => return false,
    }
    true
}

fn show_running_apps_menu(hwnd: HWND, s: &mut SettingsState) {
    let running = apps::list_running_visible_apps();
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else { return };
    if running.is_empty() {
        let ew = win_util::to_wide_null(i18n::tr(s.lang, "未发现可见窗口", "No visible windows"));
        unsafe { let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(ew.as_ptr())); }
    } else {
        let current: Vec<String> = read_text(s.edit_filter_list)
            .lines()
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .collect();
        for (i, exe) in running.iter().enumerate() {
            let exists = current.iter().any(|c| c.eq_ignore_ascii_case(exe));
            let flags = if exists { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
            let lw = win_util::to_wide_null(exe);
            unsafe { let _ = AppendMenuW(menu, flags, i + 1, PCWSTR(lw.as_ptr())); }
        }
    }
    let mut pt = POINT::default();
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(s.btn_filter_running, &mut rc).is_ok() } {
        pt.x = rc.left;
        pt.y = rc.bottom + 4;
    } else {
        unsafe { let _ = GetCursorPos(&mut pt); }
    }
    let cmd = unsafe { TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_TOPALIGN.0, pt.x, pt.y, hwnd, None) };
    unsafe { let _ = DestroyMenu(menu); }

    if cmd.0 > 0
        && let Some(exe) = running.get((cmd.0 - 1) as usize)
    {
        let mut lines: Vec<String> = read_text(s.edit_filter_list)
            .lines()
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .collect();
        if let Some(pos) = lines.iter().position(|c| c.eq_ignore_ascii_case(exe)) {
            lines.remove(pos);
        } else {
            lines.push(exe.clone());
        }
        write_text(s.edit_filter_list, &lines.join("\n"));
    }
}
