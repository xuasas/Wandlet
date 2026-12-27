use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreatePen, CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, PS_SOLID, RoundRect, SelectObject, SetTextColor,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EN_CHANGE, IDYES, MB_ICONWARNING, MB_YESNO, MessageBoxW, PostMessageW, SW_SHOW, SWP_NOZORDER,
    SetWindowPos, ShowWindow,
};
use windows::core::PCWSTR;

use crate::clipboard;
use crate::context::truncate_chars;
use crate::i18n;
use crate::state::scale_px;
use crate::win_util;

use super::{
    SettingsState, WM_APP_SETTINGS_HISTORY_UPDATED, draw_text_line, make_btn, make_edit,
    place_single_edit, read_text, redraw_all, write_text,
};

pub(super) const ID_SW_HIST_ENABLED: usize = 294;
pub(super) const ID_EDIT_HIST_SEARCH: usize = 295;
pub(super) const ID_BTN_HIST_COPY_OPT: usize = 296;
pub(super) const ID_BTN_HIST_COPY_ORIG: usize = 297;
pub(super) const ID_BTN_HIST_PIN: usize = 298;
pub(super) const ID_BTN_HIST_DEL: usize = 299;
pub(super) const ID_BTN_HIST_CLEAR: usize = 300;

pub(super) fn build_controls(
    hwnd: HWND,
    s: &mut SettingsState,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) {
    let lang = s.lang;
    s.sw_history_enabled = make_btn(hwnd, hinstance, ID_SW_HIST_ENABLED, i18n::tr(lang, "持久化保存最近优化历史（history.json）", "Persist optimization history locally (history.json)"));
    s.edit_history_search = make_edit(hwnd, hinstance, s, ID_EDIT_HIST_SEARCH, "", false);
    s.btn_history_copy_opt = make_btn(hwnd, hinstance, ID_BTN_HIST_COPY_OPT, i18n::tr(lang, "复制优化稿", "Copy Result"));
    s.btn_history_copy_orig = make_btn(hwnd, hinstance, ID_BTN_HIST_COPY_ORIG, i18n::tr(lang, "复制原文", "Copy Orig"));
    s.btn_history_pin = make_btn(hwnd, hinstance, ID_BTN_HIST_PIN, i18n::tr(lang, "置顶/取消", "Pin/Unpin"));
    s.btn_history_del = make_btn(hwnd, hinstance, ID_BTN_HIST_DEL, i18n::tr(lang, "删除", "Delete"));
    s.btn_history_clear = make_btn(hwnd, hinstance, ID_BTN_HIST_CLEAR, i18n::tr(lang, "清空", "Clear"));
}

pub(super) fn switch_state(s: &SettingsState, id: usize) -> Option<bool> {
    (id == ID_SW_HIST_ENABLED).then_some(s.working_cfg.history.enabled)
}

pub(super) fn layout(s: &mut SettingsState, x: i32, w: i32, top: i32, bottom: i32) {
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);
    let sw_h = sc(32);
    unsafe {
        let _ = SetWindowPos(s.sw_history_enabled, None, x, top, w, sw_h, SWP_NOZORDER);
        let _ = ShowWindow(s.sw_history_enabled, SW_SHOW);
    }

    let y_bar = top + sw_h + sc(10);
    let gap = sc(6);
    let ch = sc(30);
    let b_opt = sc(86);
    let b_orig = sc(74);
    let b_pin = sc(76);
    let b_del = sc(54);
    let b_clr = sc(54);
    let search_w = (w - b_opt - b_orig - b_pin - b_del - b_clr - gap * 5).max(120);
    place_single_edit(s.edit_history_search, x, y_bar, search_w, ch, d, &mut s.paint_cards);

    let mut cx = x + search_w + gap;
    for (btn, bw) in [
        (s.btn_history_copy_opt, b_opt),
        (s.btn_history_copy_orig, b_orig),
        (s.btn_history_pin, b_pin),
        (s.btn_history_del, b_del),
        (s.btn_history_clear, b_clr),
    ] {
        unsafe {
            let _ = SetWindowPos(btn, None, cx, y_bar, bw, ch, SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
        cx += bw + gap;
    }

    s.history_list_rect = RECT {
        left: x,
        top: y_bar + ch + sc(10),
        right: x + w,
        bottom: bottom.max(y_bar + ch + sc(120)),
    };
    s.history_row_h = sc(54);
}

pub(super) fn paint(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    s: &SettingsState,
    _x: i32,
    _w: i32,
    _top: i32,
    _bottom: i32,
) {
    let sc = |v: i32| scale_px(v, s.dpi);
    let lr = s.history_list_rect;
    let query = read_text(s.edit_history_search);
    let items = s.history_store.filtered(&query);
    let row_h = s.history_row_h.max(sc(40));
    let visible = ((lr.bottom - lr.top - sc(8)) / row_h).max(1) as usize;
    let max_scroll = items.len().saturating_sub(visible);
    let scroll = s.history_scroll.min(max_scroll);

    unsafe {
        let surf_br = CreateSolidBrush(s.palette.surface);
        let sel_br = CreateSolidBrush(s.palette.accent_soft);
        let border_pen = CreatePen(PS_SOLID, 1, s.palette.border);
        let ob = SelectObject(hdc, surf_br.into());
        let op = SelectObject(hdc, border_pen.into());
        let _ = RoundRect(hdc, lr.left, lr.top, lr.right, lr.bottom, sc(10), sc(10));

        if items.is_empty() {
            let _ = SelectObject(hdc, s.font_small.into());
            SetTextColor(hdc, s.palette.text_muted);
            draw_text_line(
                hdc,
                i18n::tr(s.lang, "暂无历史记录", "No history entries yet"),
                lr.left,
                lr.top,
                lr.right,
                lr.bottom,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            let pad_x = lr.left + sc(10);
            let inner_w = (lr.right - lr.left - sc(20)).max(120);
            for (slot, entry) in items.iter().skip(scroll).take(visible).enumerate() {
                let ry = lr.top + sc(4) + (slot as i32) * row_h;
                let selected = s.history_selected_id == Some(entry.id);
                if selected {
                    let _ = SelectObject(hdc, sel_br.into());
                    let _ = RoundRect(hdc, lr.left + sc(4), ry, lr.right - sc(4), ry + row_h - sc(3), sc(7), sc(7));
                    let _ = SelectObject(hdc, surf_br.into());
                } else if slot > 0 {
                    let _ = windows::Win32::Graphics::Gdi::MoveToEx(hdc, pad_x, ry, None);
                    let _ = windows::Win32::Graphics::Gdi::LineTo(hdc, lr.right - sc(10), ry);
                }

                let pin_mark = if entry.pinned { "★ " } else { "" };
                let meta = format!("{pin_mark}{} {} · {} · {}", entry.date, entry.time_hms, entry.host_app, entry.model);
                let _ = SelectObject(hdc, s.font_small.into());
                SetTextColor(hdc, if entry.pinned { s.palette.warning } else { s.palette.text_muted });
                draw_text_line(hdc, &meta, pad_x, ry + sc(4), pad_x + inner_w, ry + sc(22), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

                let preview = format!(
                    "{} → {}",
                    truncate_chars(&entry.original.replace('\n', " "), 34),
                    truncate_chars(&entry.optimized.replace('\n', " "), 52)
                );
                let _ = SelectObject(hdc, s.font_body.into());
                SetTextColor(hdc, s.palette.text);
                draw_text_line(hdc, &preview, pad_x, ry + sc(22), pad_x + inner_w, ry + row_h - sc(5), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            }

            if items.len() > visible {
                let indicator = format!("{}-{}/{}", scroll + 1, (scroll + visible).min(items.len()), items.len());
                let _ = SelectObject(hdc, s.font_small.into());
                SetTextColor(hdc, s.palette.text_muted);
                draw_text_line(hdc, &indicator, lr.right - sc(90), lr.top + sc(4), lr.right - sc(10), lr.top + sc(20), DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
            }
        }

        let _ = SelectObject(hdc, ob);
        let _ = SelectObject(hdc, op);
        let _ = DeleteObject(sel_br.into());
        let _ = DeleteObject(surf_br.into());
        let _ = DeleteObject(border_pen.into());
    }
}

pub(super) fn apply_language(s: &SettingsState) {
    let lang = s.lang;
    write_text(s.sw_history_enabled, i18n::tr(lang, "持久化保存最近优化历史（history.json）", "Persist optimization history locally (history.json)"));
    write_text(s.btn_history_copy_opt, i18n::tr(lang, "复制优化稿", "Copy Result"));
    write_text(s.btn_history_copy_orig, i18n::tr(lang, "复制原文", "Copy Orig"));
    write_text(s.btn_history_pin, i18n::tr(lang, "置顶/取消", "Pin/Unpin"));
    write_text(s.btn_history_del, i18n::tr(lang, "删除", "Delete"));
    write_text(s.btn_history_clear, i18n::tr(lang, "清空", "Clear"));
}

pub(super) fn on_wheel(hwnd: HWND, s: &mut SettingsState, delta: i32) {
    let query = read_text(s.edit_history_search);
    let len = s.history_store.filtered(&query).len();
    let visible = ((s.history_list_rect.bottom - s.history_list_rect.top) / s.history_row_h.max(40)).max(1) as usize;
    let max_scroll = len.saturating_sub(visible);
    if delta < 0 {
        s.history_scroll = (s.history_scroll + 2).min(max_scroll);
    } else if delta > 0 {
        s.history_scroll = s.history_scroll.saturating_sub(2);
    }
    redraw_all(hwnd);
}

pub(super) fn on_click(hwnd: HWND, s: &mut SettingsState, x: i32, y: i32) {
    let lr = s.history_list_rect;
    if x < lr.left || x > lr.right || y < lr.top || y > lr.bottom {
        return;
    }
    let query = read_text(s.edit_history_search);
    let items = s.history_store.filtered(&query);
    let row_h = s.history_row_h.max(40);
    let rel_y = (y - lr.top - scale_px(4, s.dpi)).max(0);
    let idx = s.history_scroll + (rel_y / row_h) as usize;
    if let Some(entry) = items.get(idx) {
        s.history_selected_id = Some(entry.id);
        redraw_all(hwnd);
    }
}

fn push_history_update(s: &SettingsState) {
    let boxed = Box::into_raw(Box::new(s.history_store.clone()));
    unsafe {
        let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_HISTORY_UPDATED, WPARAM(boxed as usize), LPARAM(0));
    }
}

pub(super) fn handle_command(hwnd: HWND, s: &mut SettingsState, id: usize, wparam: WPARAM) -> bool {
    match id {
        ID_EDIT_HIST_SEARCH => {
            let notif = (wparam.0 >> 16) as u32;
            if notif == EN_CHANGE {
                s.history_scroll = 0;
                redraw_all(hwnd);
            }
        }
        ID_SW_HIST_ENABLED => {
            s.working_cfg.history.enabled = !s.working_cfg.history.enabled;
            redraw_all(s.sw_history_enabled);
        }
        ID_BTN_HIST_COPY_OPT => {
            if let Some(sel) = s.history_selected_id
                && let Some(e) = s.history_store.entries.iter().find(|e| e.id == sel)
            {
                let _ = clipboard::write_unicode_text(&e.optimized);
            }
        }
        ID_BTN_HIST_COPY_ORIG => {
            if let Some(sel) = s.history_selected_id
                && let Some(e) = s.history_store.entries.iter().find(|e| e.id == sel)
            {
                let _ = clipboard::write_unicode_text(&e.original);
            }
        }
        ID_BTN_HIST_PIN => {
            if let Some(sel) = s.history_selected_id {
                s.history_store.toggle_pin(sel);
                push_history_update(s);
                redraw_all(hwnd);
            }
        }
        ID_BTN_HIST_DEL => {
            if let Some(sel) = s.history_selected_id
                && s.history_store.delete(sel)
            {
                s.history_selected_id = None;
                push_history_update(s);
                redraw_all(hwnd);
            }
        }
        ID_BTN_HIST_CLEAR => {
            let mw = win_util::to_wide_null(i18n::tr(s.lang, "确定要清空所有历史记录吗？", "Clear all history records?"));
            let cw = win_util::to_wide_null(i18n::tr(s.lang, "清空历史", "Clear History"));
            if unsafe { MessageBoxW(Some(hwnd), PCWSTR(mw.as_ptr()), PCWSTR(cw.as_ptr()), MB_YESNO | MB_ICONWARNING) } == IDYES {
                s.history_store.clear();
                s.history_selected_id = None;
                s.history_scroll = 0;
                push_history_update(s);
                redraw_all(hwnd);
            }
        }
        _ => return false,
    }
    true
}
