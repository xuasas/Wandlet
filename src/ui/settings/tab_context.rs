use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{SW_SHOW, SWP_NOZORDER, SetWindowPos, ShowWindow};

use crate::i18n;
use crate::state::scale_px;
use crate::win_util;

use super::{
    SettingsState, draw_label, make_btn, make_edit, place_multi_edit, place_single_edit, read_text,
    redraw_all, write_text,
};

pub(super) const ID_SW_CTX_ENABLED: usize = 244;
pub(super) const ID_SW_CTX_GIT: usize = 245;
pub(super) const ID_SW_CTX_MEM: usize = 246;
pub(super) const ID_SW_AUTO_ROUTE: usize = 287;
pub(super) const ID_SW_REDACT: usize = 288;
pub(super) const ID_SW_DPAPI: usize = 289;
pub(super) const ID_EDIT_CTX_TURNS: usize = 247;
pub(super) const ID_EDIT_CTX_PINNED: usize = 248;
pub(super) const ID_BTN_CTX_BROWSE_PINNED: usize = 249;
pub(super) const ID_EDIT_CTX_ROOTS: usize = 255;
pub(super) const ID_BTN_CTX_ADD_ROOT: usize = 256;

pub(super) fn build_controls(
    hwnd: HWND,
    s: &mut SettingsState,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) {
    let lang = s.lang;
    s.sw_ctx_enabled = make_btn(hwnd, hinstance, ID_SW_CTX_ENABLED, i18n::tr(lang, "启用上下文感知（窗口 / 项目 / 会话记忆）", "Enable context awareness (app / project / session)"));
    s.sw_ctx_git = make_btn(hwnd, hinstance, ID_SW_CTX_GIT, i18n::tr(lang, "读取近期焦点文件（Git 状态 / 最近修改源码）", "Inspect recent focus files (Git status / recent edits)"));
    s.sw_ctx_mem = make_btn(hwnd, hinstance, ID_SW_CTX_MEM, i18n::tr(lang, "启用本地会话记忆（仅存内存，重启清空）", "Enable in-memory session turns (cleared on exit)"));
    s.sw_auto_route = make_btn(hwnd, hinstance, ID_SW_AUTO_ROUTE, i18n::tr(lang, "按应用类型自动切换模板（IDE→编程 / IM→精简）", "Auto-route template by app type (IDE→Coding / IM→Concise)"));
    s.sw_redact = make_btn(hwnd, hinstance, ID_SW_REDACT, i18n::tr(lang, "默认在发送前本地脱敏敏感信息（API Key / JWT 等）", "Redact secrets locally before sending to cloud APIs"));
    s.sw_dpapi = make_btn(hwnd, hinstance, ID_SW_DPAPI, i18n::tr(lang, "使用 Windows DPAPI 加密保存 API Key（非便携模式）", "Encrypt stored API keys with Windows DPAPI"));

    s.edit_ctx_turns = make_edit(hwnd, hinstance, s, ID_EDIT_CTX_TURNS, &s.working_cfg.context.max_history_turns.to_string(), false);
    s.edit_ctx_pinned = make_edit(hwnd, hinstance, s, ID_EDIT_CTX_PINNED, &s.working_cfg.context.pinned_project_dir, false);
    s.btn_ctx_browse_pinned = make_btn(hwnd, hinstance, ID_BTN_CTX_BROWSE_PINNED, i18n::tr(lang, "浏览...", "Browse..."));
    s.edit_ctx_roots = make_edit(hwnd, hinstance, s, ID_EDIT_CTX_ROOTS, &s.working_cfg.context.workspace_roots.join("\n"), true);
    s.btn_ctx_add_root = make_btn(hwnd, hinstance, ID_BTN_CTX_ADD_ROOT, i18n::tr(lang, "+ 添加目录", "+ Add Folder"));
}

pub(super) fn switch_state(s: &SettingsState, id: usize) -> Option<bool> {
    match id {
        ID_SW_CTX_ENABLED => Some(s.working_cfg.context.enabled),
        ID_SW_CTX_GIT => Some(s.working_cfg.context.include_git_focus),
        ID_SW_CTX_MEM => Some(s.working_cfg.context.include_session_memory),
        ID_SW_AUTO_ROUTE => Some(s.working_cfg.routing.auto_route_template),
        ID_SW_REDACT => Some(s.working_cfg.privacy.redact_secrets),
        ID_SW_DPAPI => Some(s.working_cfg.privacy.encrypt_api_keys),
        _ => None,
    }
}

pub(super) fn layout(s: &mut SettingsState, x: i32, w: i32, top: i32, bottom: i32) {
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);
    let sw_h = sc(31);
    let sw_gap = sc(5);
    for (i, sw) in [
        s.sw_ctx_enabled,
        s.sw_ctx_git,
        s.sw_ctx_mem,
        s.sw_auto_route,
        s.sw_redact,
        s.sw_dpapi,
    ]
    .into_iter()
    .enumerate()
    {
        unsafe {
            let _ = SetWindowPos(sw, None, x, top + (i as i32) * (sw_h + sw_gap), w, sw_h, SWP_NOZORDER);
            let _ = ShowWindow(sw, SW_SHOW);
        }
    }

    let y_row = top + 6 * (sw_h + sw_gap) + sc(26);
    let ch = sc(32);
    let gap = sc(10);
    let turns_w = sc(92);
    let browse_w = sc(74);
    let pinned_w = (w - turns_w - browse_w - gap * 2).max(140);
    place_single_edit(s.edit_ctx_turns, x, y_row, turns_w, ch, d, &mut s.paint_cards);
    place_single_edit(s.edit_ctx_pinned, x + turns_w + gap, y_row, pinned_w, ch, d, &mut s.paint_cards);
    unsafe {
        let _ = SetWindowPos(s.btn_ctx_browse_pinned, None, x + turns_w + gap * 2 + pinned_w, y_row, browse_w, ch, SWP_NOZORDER);
        let _ = ShowWindow(s.btn_ctx_browse_pinned, SW_SHOW);
    }

    let y_roots = y_row + sc(62);
    let roots_h = (bottom - y_roots).max(86);
    let add_w = sc(92);
    unsafe {
        let _ = SetWindowPos(s.btn_ctx_add_root, None, x + w - add_w, y_roots - sc(28), add_w, sc(24), SWP_NOZORDER);
        let _ = ShowWindow(s.btn_ctx_add_root, SW_SHOW);
    }
    place_multi_edit(s.edit_ctx_roots, x, y_roots, w, roots_h, d, &mut s.paint_cards);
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
    let sw_h = sc(31);
    let sw_gap = sc(5);
    let y_row = top + 6 * (sw_h + sw_gap) + sc(26);
    let turns_w = sc(92);
    let gap = sc(10);
    draw_label(hdc, i18n::tr(s.lang, "记忆轮数", "Max Turns"), x, y_row - sc(22), turns_w + sc(16), d);
    draw_label(hdc, i18n::tr(s.lang, "默认绑定项目目录（标题无项目名时兜底）", "Default Project Folder (fallback)"), x + turns_w + gap, y_row - sc(22), w - turns_w - gap, d);
    let y_roots = y_row + sc(62);
    draw_label(hdc, i18n::tr(s.lang, "工作区扫描根目录（每行一个路径）", "Workspace Scan Roots (one per line)"), x, y_roots - sc(22), w - sc(100), d);
}

pub(super) fn apply_language(s: &SettingsState) {
    let lang = s.lang;
    write_text(s.sw_ctx_enabled, i18n::tr(lang, "启用上下文感知（窗口 / 项目 / 会话记忆）", "Enable context awareness (app / project / session)"));
    write_text(s.sw_ctx_git, i18n::tr(lang, "读取近期焦点文件（Git 状态 / 最近修改源码）", "Inspect recent focus files (Git status / recent edits)"));
    write_text(s.sw_ctx_mem, i18n::tr(lang, "启用本地会话记忆（仅存内存，重启清空）", "Enable in-memory session turns (cleared on exit)"));
    write_text(s.sw_auto_route, i18n::tr(lang, "按应用类型自动切换模板（IDE→编程 / IM→精简）", "Auto-route template by app type (IDE→Coding / IM→Concise)"));
    write_text(s.sw_redact, i18n::tr(lang, "默认在发送前本地脱敏敏感信息（API Key / JWT 等）", "Redact secrets locally before sending to cloud APIs"));
    write_text(s.sw_dpapi, i18n::tr(lang, "使用 Windows DPAPI 加密保存 API Key（非便携模式）", "Encrypt stored API keys with Windows DPAPI"));
    write_text(s.btn_ctx_browse_pinned, i18n::tr(lang, "浏览...", "Browse..."));
    write_text(s.btn_ctx_add_root, i18n::tr(lang, "+ 添加目录", "+ Add Folder"));
}

pub(super) fn handle_command(hwnd: HWND, s: &mut SettingsState, id: usize) -> bool {
    match id {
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
        ID_SW_AUTO_ROUTE => {
            s.working_cfg.routing.auto_route_template = !s.working_cfg.routing.auto_route_template;
            redraw_all(s.sw_auto_route);
        }
        ID_SW_REDACT => {
            s.working_cfg.privacy.redact_secrets = !s.working_cfg.privacy.redact_secrets;
            redraw_all(s.sw_redact);
        }
        ID_SW_DPAPI => {
            s.working_cfg.privacy.encrypt_api_keys = !s.working_cfg.privacy.encrypt_api_keys;
            redraw_all(s.sw_dpapi);
        }
        ID_BTN_CTX_BROWSE_PINNED => {
            if let Some(dir) = win_util::pick_folder_dialog(hwnd, i18n::tr(s.lang, "选择默认绑定的项目根目录", "Select Default Project Folder")) {
                write_text(s.edit_ctx_pinned, &dir.to_string_lossy());
            }
        }
        ID_BTN_CTX_ADD_ROOT => {
            if let Some(dir) = win_util::pick_folder_dialog(hwnd, i18n::tr(s.lang, "添加工作区扫描根目录", "Add Workspace Scan Root")) {
                let new_line = dir.to_string_lossy().into_owned();
                let mut lines: Vec<String> = read_text(s.edit_ctx_roots)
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
        _ => return false,
    }
    true
}
