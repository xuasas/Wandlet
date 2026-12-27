use std::fs;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetWindowRect, IDYES, MB_ICONINFORMATION,
    MB_ICONWARNING, MB_OK, MB_YESNO, MF_CHECKED, MF_STRING, MF_UNCHECKED, MessageBoxW, SW_SHOW,
    SWP_NOZORDER, SetWindowPos, ShowWindow, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_TOPALIGN,
    TrackPopupMenuEx,
};
use windows::core::PCWSTR;

use crate::config::{self, PromptTemplate};
use crate::crypto;
use crate::i18n::{self, Lang};
use crate::state::scale_px;
use crate::win_util;

use super::{SettingsState, draw_label, make_btn, make_edit, place_multi_edit, place_single_edit, read_text, write_text};

pub(super) const ID_BTN_TMPL_PICK: usize = 250;
pub(super) const ID_BTN_TMPL_ADD: usize = 251;
pub(super) const ID_BTN_TMPL_DEL: usize = 252;
pub(super) const ID_EDIT_TMPL_NAME: usize = 253;
pub(super) const ID_EDIT_TMPL_SYS: usize = 254;
pub(super) const ID_BTN_TMPL_IMPORT: usize = 291;
pub(super) const ID_BTN_TMPL_EXPORT: usize = 292;
pub(super) const ID_BTN_TMPL_RESET: usize = 293;

pub(super) fn build_controls(
    hwnd: HWND,
    s: &mut SettingsState,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) {
    let lang = s.lang;
    s.btn_tmpl_pick = make_btn(hwnd, hinstance, ID_BTN_TMPL_PICK, i18n::tr(lang, "选择模板 ▾", "Template ▾"));
    s.btn_tmpl_add = make_btn(hwnd, hinstance, ID_BTN_TMPL_ADD, i18n::tr(lang, "+ 新建", "+ New"));
    s.btn_tmpl_del = make_btn(hwnd, hinstance, ID_BTN_TMPL_DEL, i18n::tr(lang, "删除", "Delete"));
    s.btn_tmpl_import = make_btn(hwnd, hinstance, ID_BTN_TMPL_IMPORT, i18n::tr(lang, "导入", "Import"));
    s.btn_tmpl_export = make_btn(hwnd, hinstance, ID_BTN_TMPL_EXPORT, i18n::tr(lang, "导出", "Export"));
    s.btn_tmpl_reset = make_btn(hwnd, hinstance, ID_BTN_TMPL_RESET, i18n::tr(lang, "重置默认", "Reset"));
    s.edit_tmpl_name = make_edit(hwnd, hinstance, s, ID_EDIT_TMPL_NAME, "", false);
    s.edit_tmpl_sys = make_edit(hwnd, hinstance, s, ID_EDIT_TMPL_SYS, "", true);
    refresh_template_controls(s);
}

pub(super) fn refresh_template_controls(s: &mut SettingsState) {
    if s.active_tmpl_idx >= s.working_cfg.templates.len() {
        s.active_tmpl_idx = 0;
    }
    if let Some(t) = s.working_cfg.templates.get(s.active_tmpl_idx) {
        let disp_name = i18n::display_template_name(s.lang, &t.id, &t.name);
        let label = match s.lang {
            Lang::Zh => format!("当前模板: {disp_name} ▾"),
            Lang::En => format!("Template: {disp_name} ▾"),
        };
        write_text(s.btn_tmpl_pick, &label);
        unsafe { let _ = InvalidateRect(Some(s.btn_tmpl_pick), None, false); }
        write_text(s.edit_tmpl_name, &t.name);
        write_text(s.edit_tmpl_sys, &t.system_prompt);
    }
}

pub(super) fn save_current_template_edits(s: &mut SettingsState) {
    if let Some(t) = s.working_cfg.templates.get_mut(s.active_tmpl_idx) {
        let name = read_text(s.edit_tmpl_name).trim().to_owned();
        if !name.is_empty() {
            t.name = name;
        }
        t.system_prompt = read_text(s.edit_tmpl_sys);
    }
}

pub(super) fn layout(s: &mut SettingsState, x: i32, w: i32, top: i32, bottom: i32) {
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);
    let gap = sc(6);
    let add_w = sc(64);
    let del_w = sc(56);
    let imp_w = sc(56);
    let exp_w = sc(56);
    let rst_w = sc(76);
    let pick_w = (w - add_w - del_w - imp_w - exp_w - rst_w - gap * 5).max(120);
    let mut cx = x;
    for (btn, bw) in [
        (s.btn_tmpl_pick, pick_w),
        (s.btn_tmpl_add, add_w),
        (s.btn_tmpl_del, del_w),
        (s.btn_tmpl_import, imp_w),
        (s.btn_tmpl_export, exp_w),
        (s.btn_tmpl_reset, rst_w),
    ] {
        unsafe {
            let _ = SetWindowPos(btn, None, cx, top, bw, sc(32), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
        cx += bw + gap;
    }

    let y_name = top + sc(60);
    place_single_edit(s.edit_tmpl_name, x, y_name, w, sc(32), d, &mut s.paint_cards);
    let y_sys = y_name + sc(60);
    let sys_h = (bottom - y_sys).max(120);
    place_multi_edit(s.edit_tmpl_sys, x, y_sys, w, sys_h, d, &mut s.paint_cards);
}

pub(super) fn paint(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    s: &SettingsState,
    x: i32,
    w: i32,
    top: i32,
) {
    let sc = |v: i32| scale_px(v, s.dpi);
    let y_name = top + sc(60);
    let y_sys = y_name + sc(60);
    draw_label(hdc, i18n::tr(s.lang, "模板名称", "Template Name"), x, y_name - sc(22), w, s.dpi);
    draw_label(hdc, i18n::tr(s.lang, "系统提示词 (System Prompt)", "System Prompt"), x, y_sys - sc(22), w, s.dpi);
}

pub(super) fn apply_language(s: &SettingsState) {
    let lang = s.lang;
    write_text(s.btn_tmpl_add, i18n::tr(lang, "+ 新建", "+ New"));
    write_text(s.btn_tmpl_del, i18n::tr(lang, "删除", "Delete"));
    write_text(s.btn_tmpl_import, i18n::tr(lang, "导入", "Import"));
    write_text(s.btn_tmpl_export, i18n::tr(lang, "导出", "Export"));
    write_text(s.btn_tmpl_reset, i18n::tr(lang, "重置默认", "Reset"));
    if let Some(t) = s.working_cfg.templates.get(s.active_tmpl_idx) {
        let disp = i18n::display_template_name(lang, &t.id, &t.name);
        write_text(s.btn_tmpl_pick, &match lang {
            Lang::Zh => format!("当前模板: {disp} ▾"),
            Lang::En => format!("Template: {disp} ▾"),
        });
    }
}

pub(super) fn handle_command(hwnd: HWND, s: &mut SettingsState, id: usize) -> bool {
    match id {
        ID_BTN_TMPL_PICK => show_template_picker(hwnd, s),
        ID_BTN_TMPL_ADD => {
            save_current_template_edits(s);
            let new_id = config::next_custom_template_id(&s.working_cfg.templates);
            let label = match s.lang {
                Lang::Zh => format!("自定义模板 {}", new_id.trim_start_matches("custom_")),
                Lang::En => format!("Custom {}", new_id.trim_start_matches("custom_")),
            };
            s.working_cfg.templates.push(PromptTemplate {
                id: new_id,
                name: label,
                system_prompt: i18n::tr(
                    s.lang,
                    "请优化用户的提示词，使其更加清晰、结构化。只输出优化后的提示词正文。",
                    "Rewrite the user's prompt so it is clear and well-structured. Output ONLY the improved prompt text.",
                )
                .to_owned(),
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
        ID_BTN_TMPL_EXPORT => {
            save_current_template_edits(s);
            if let Some(path) = win_util::pick_save_file_dialog(
                hwnd,
                i18n::tr(s.lang, "导出提示词模板", "Export Prompt Templates"),
                "wandlet-templates.json",
                "JSON (*.json)",
                "*.json",
            ) && let Ok(json) = config::export_templates_json(&s.working_cfg.templates)
            {
                let res = crypto::atomic_write_file(&path, json.as_bytes());
                let (msg, icon) = if res.is_ok() {
                    (i18n::tr(s.lang, "模板已导出。", "Templates exported."), MB_ICONINFORMATION)
                } else {
                    (i18n::tr(s.lang, "导出失败。", "Export failed."), MB_ICONWARNING)
                };
                let mw = win_util::to_wide_null(msg);
                let cw = win_util::to_wide_null("Wandlet");
                unsafe { MessageBoxW(Some(hwnd), PCWSTR(mw.as_ptr()), PCWSTR(cw.as_ptr()), MB_OK | icon); }
            }
        }
        ID_BTN_TMPL_IMPORT => {
            if let Some(path) = win_util::pick_open_file_dialog(
                hwnd,
                i18n::tr(s.lang, "导入提示词模板", "Import Prompt Templates"),
                "JSON (*.json)",
                "*.json",
            ) && let Ok(raw) = fs::read_to_string(&path)
            {
                match config::import_templates_json(&raw) {
                    Ok(mut imported) => {
                        for t in &mut imported {
                            if s.working_cfg.templates.iter().any(|existing| existing.id == t.id) {
                                t.id = config::next_custom_template_id(&s.working_cfg.templates);
                            }
                            s.working_cfg.templates.push(t.clone());
                        }
                        s.active_tmpl_idx = s.working_cfg.templates.len() - 1;
                        refresh_template_controls(s);
                    }
                    Err(e) => {
                        let mw = win_util::to_wide_null(&format!("{e}"));
                        let cw = win_util::to_wide_null(i18n::tr(s.lang, "导入失败", "Import Failed"));
                        unsafe { MessageBoxW(Some(hwnd), PCWSTR(mw.as_ptr()), PCWSTR(cw.as_ptr()), MB_OK | MB_ICONWARNING); }
                    }
                }
            }
        }
        ID_BTN_TMPL_RESET => {
            let mw = win_util::to_wide_null(i18n::tr(s.lang, "确定将所有模板重置为内置默认模板吗？", "Reset all templates to built-in defaults?"));
            let cw = win_util::to_wide_null(i18n::tr(s.lang, "重置模板", "Reset Templates"));
            if unsafe { MessageBoxW(Some(hwnd), PCWSTR(mw.as_ptr()), PCWSTR(cw.as_ptr()), MB_YESNO | MB_ICONWARNING) } == IDYES {
                s.working_cfg.templates = config::default_templates();
                s.active_tmpl_idx = 0;
                refresh_template_controls(s);
            }
        }
        _ => return false,
    }
    true
}

fn show_template_picker(hwnd: HWND, s: &mut SettingsState) {
    if s.working_cfg.templates.is_empty() {
        return;
    }
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else { return };
    for (idx, tmpl) in s.working_cfg.templates.iter().enumerate() {
        let flags = if idx == s.active_tmpl_idx { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let disp = i18n::display_template_name(s.lang, &tmpl.id, &tmpl.name);
        let lw = win_util::to_wide_null(disp);
        unsafe { let _ = AppendMenuW(menu, flags, idx + 1, PCWSTR(lw.as_ptr())); }
    }
    let mut pt = POINT::default();
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(s.btn_tmpl_pick, &mut rc).is_ok() } {
        pt.x = rc.left;
        pt.y = rc.bottom + 4;
    } else {
        unsafe { let _ = GetCursorPos(&mut pt); }
    }
    let cmd = unsafe { TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_TOPALIGN.0, pt.x, pt.y, hwnd, None) };
    unsafe { let _ = DestroyMenu(menu); }
    if cmd.0 > 0 {
        let idx = (cmd.0 - 1) as usize;
        if idx < s.working_cfg.templates.len() {
            save_current_template_edits(s);
            s.active_tmpl_idx = idx;
            refresh_template_controls(s);
        }
    }
}
