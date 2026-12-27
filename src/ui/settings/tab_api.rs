use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{DrawTextW, DT_LEFT, DT_NOPREFIX, DT_WORDBREAK, InvalidateRect, SelectObject, SetTextColor};
use windows::Win32::UI::Controls::EM_SETPASSWORDCHAR;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetWindowRect, MF_CHECKED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, PostMessageW, SW_SHOW, SWP_NOZORDER,
    SendMessageW, SetWindowPos, ShowWindow, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_TOPALIGN,
    TrackPopupMenuEx,
};
use windows::core::PCWSTR;

use crate::config::{self, ApiConfig, ApiProfile, ApiProtocol};
use crate::i18n::{self, Lang};
use crate::state::scale_px;
use crate::win_util;

use super::{
    SettingsState, WM_APP_SETTINGS_FETCH_MODELS, WM_APP_SETTINGS_TEST_CONN, draw_label, make_btn,
    make_edit, place_multi_edit, place_single_edit, read_text, redraw_all, write_text,
};

pub(super) const ID_BTN_PROF_PICK: usize = 207;
pub(super) const ID_BTN_PROF_ADD: usize = 208;
pub(super) const ID_BTN_PROF_DEL: usize = 209;
pub(super) const ID_EDIT_PROF_NAME: usize = 223;
pub(super) const ID_SEG_PROTO_OPENAI: usize = 224;
pub(super) const ID_SEG_PROTO_ANTHROPIC: usize = 225;
pub(super) const ID_SEG_PROTO_GEMINI: usize = 226;

pub(super) const ID_BTN_PRESET_OPENAI: usize = 210;
pub(super) const ID_BTN_PRESET_DEEPSEEK: usize = 211;
pub(super) const ID_BTN_PRESET_QWEN: usize = 212;
pub(super) const ID_BTN_PRESET_OLLAMA: usize = 213;
pub(super) const ID_BTN_PRESET_CLAUDE: usize = 227;
pub(super) const ID_BTN_PRESET_GEMINI: usize = 228;

pub(super) const ID_EDIT_BASE_URL: usize = 214;
pub(super) const ID_EDIT_API_KEY: usize = 215;
pub(super) const ID_BTN_TOGGLE_KEY: usize = 216;
pub(super) const ID_EDIT_MODEL: usize = 217;
pub(super) const ID_EDIT_TEMP: usize = 218;
pub(super) const ID_EDIT_TIMEOUT: usize = 219;
pub(super) const ID_BTN_TEST_CONN: usize = 220;
pub(super) const ID_BTN_FETCH_MODELS: usize = 221;
pub(super) const ID_BTN_PICK_MODEL: usize = 222;
pub(super) const ID_EDIT_PRICE_IN: usize = 229;
pub(super) const ID_EDIT_PRICE_OUT: usize = 280;
pub(super) const ID_EDIT_CURRENCY: usize = 281;
pub(super) const ID_EDIT_HEADERS: usize = 282;

pub(super) fn build_controls(
    hwnd: HWND,
    s: &mut SettingsState,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) {
    let lang = s.lang;
    s.btn_prof_pick = make_btn(hwnd, hinstance, ID_BTN_PROF_PICK, "Default ▾");
    s.btn_prof_add = make_btn(hwnd, hinstance, ID_BTN_PROF_ADD, i18n::tr(lang, "+ 新建", "+ New"));
    s.btn_prof_del = make_btn(hwnd, hinstance, ID_BTN_PROF_DEL, i18n::tr(lang, "删除", "Delete"));
    s.edit_prof_name = make_edit(hwnd, hinstance, s, ID_EDIT_PROF_NAME, "", false);

    s.seg_proto_openai = make_btn(hwnd, hinstance, ID_SEG_PROTO_OPENAI, "OpenAI");
    s.seg_proto_anthropic = make_btn(hwnd, hinstance, ID_SEG_PROTO_ANTHROPIC, "Anthropic");
    s.seg_proto_gemini = make_btn(hwnd, hinstance, ID_SEG_PROTO_GEMINI, "Gemini");

    s.btn_preset_openai = make_btn(hwnd, hinstance, ID_BTN_PRESET_OPENAI, "OpenAI");
    s.btn_preset_deepseek = make_btn(hwnd, hinstance, ID_BTN_PRESET_DEEPSEEK, "DeepSeek");
    s.btn_preset_qwen = make_btn(hwnd, hinstance, ID_BTN_PRESET_QWEN, i18n::tr(lang, "通义千问", "Qwen"));
    s.btn_preset_claude = make_btn(hwnd, hinstance, ID_BTN_PRESET_CLAUDE, "Claude");
    s.btn_preset_gemini = make_btn(hwnd, hinstance, ID_BTN_PRESET_GEMINI, "Gemini");
    s.btn_preset_ollama = make_btn(hwnd, hinstance, ID_BTN_PRESET_OLLAMA, "Ollama");

    s.edit_base_url = make_edit(hwnd, hinstance, s, ID_EDIT_BASE_URL, "", false);
    s.edit_api_key = make_edit(hwnd, hinstance, s, ID_EDIT_API_KEY, "", false);
    unsafe {
        let _ = SendMessageW(s.edit_api_key, EM_SETPASSWORDCHAR, Some(WPARAM('●' as usize)), Some(LPARAM(0)));
    }
    s.btn_toggle_key = make_btn(hwnd, hinstance, ID_BTN_TOGGLE_KEY, i18n::tr(lang, "显示", "Show"));
    s.edit_model = make_edit(hwnd, hinstance, s, ID_EDIT_MODEL, "", false);
    s.btn_fetch_models = make_btn(hwnd, hinstance, ID_BTN_FETCH_MODELS, i18n::tr(lang, "获取模型", "Fetch"));
    s.btn_pick_model = make_btn(hwnd, hinstance, ID_BTN_PICK_MODEL, i18n::tr(lang, "选择 ▾", "Pick ▾"));
    s.edit_temp = make_edit(hwnd, hinstance, s, ID_EDIT_TEMP, "", false);
    s.edit_timeout = make_edit(hwnd, hinstance, s, ID_EDIT_TIMEOUT, "", false);
    s.edit_price_in = make_edit(hwnd, hinstance, s, ID_EDIT_PRICE_IN, "", false);
    s.edit_price_out = make_edit(hwnd, hinstance, s, ID_EDIT_PRICE_OUT, "", false);
    s.edit_currency = make_edit(hwnd, hinstance, s, ID_EDIT_CURRENCY, "", false);
    s.edit_headers = make_edit(hwnd, hinstance, s, ID_EDIT_HEADERS, "", true);
    s.btn_test_conn = make_btn(hwnd, hinstance, ID_BTN_TEST_CONN, i18n::tr(lang, "测试连接", "Test Conn"));

    load_profile_into_controls(s);
}

pub(super) fn load_profile_into_controls(s: &mut SettingsState) {
    if s.active_profile_idx >= s.working_cfg.profiles.len() {
        s.active_profile_idx = 0;
    }
    if let Some(p) = s.working_cfg.profiles.get(s.active_profile_idx) {
        let lbl = match s.lang {
            Lang::Zh => format!("配置档: {} ▾", p.name),
            Lang::En => format!("Profile: {} ▾", p.name),
        };
        write_text(s.btn_prof_pick, &lbl);
        write_text(s.edit_prof_name, &p.name);
        write_text(s.edit_base_url, &p.api.base_url);
        write_text(s.edit_api_key, &p.api.api_key);
        write_text(s.edit_model, &p.api.model);
        write_text(s.edit_temp, &format!("{:.1}", p.api.temperature));
        write_text(s.edit_timeout, &p.api.timeout_secs.to_string());
        write_text(s.edit_price_in, &format!("{:.2}", p.api.input_price_per_1m));
        write_text(s.edit_price_out, &format!("{:.2}", p.api.output_price_per_1m));
        write_text(s.edit_currency, &p.api.currency);
        write_text(s.edit_headers, &p.api.format_custom_headers());
    }
}

pub(super) fn collect_api_from_edits(s: &SettingsState) -> ApiConfig {
    let existing = s
        .working_cfg
        .profiles
        .get(s.active_profile_idx)
        .map(|p| p.api.clone())
        .unwrap_or_default();
    let currency = read_text(s.edit_currency).trim().to_owned();
    ApiConfig {
        protocol: existing.protocol,
        base_url: read_text(s.edit_base_url).trim().to_owned(),
        api_key: read_text(s.edit_api_key).trim().to_owned(),
        model: read_text(s.edit_model).trim().to_owned(),
        temperature: read_text(s.edit_temp)
            .trim()
            .parse::<f32>()
            .unwrap_or(existing.temperature)
            .clamp(0.0, 2.0),
        timeout_secs: read_text(s.edit_timeout)
            .trim()
            .parse::<u64>()
            .unwrap_or(existing.timeout_secs)
            .clamp(5, 300),
        custom_headers: ApiConfig::parse_custom_headers(&read_text(s.edit_headers)),
        input_price_per_1m: read_text(s.edit_price_in)
            .trim()
            .parse::<f64>()
            .unwrap_or(existing.input_price_per_1m)
            .max(0.0),
        output_price_per_1m: read_text(s.edit_price_out)
            .trim()
            .parse::<f64>()
            .unwrap_or(existing.output_price_per_1m)
            .max(0.0),
        currency: if currency.is_empty() { "$".to_owned() } else { currency },
    }
}

pub(super) fn save_current_profile_edits(s: &mut SettingsState) {
    let api = collect_api_from_edits(s);
    let name = read_text(s.edit_prof_name).trim().to_owned();
    if let Some(p) = s.working_cfg.profiles.get_mut(s.active_profile_idx) {
        if !name.is_empty() {
            p.name = name;
        }
        p.api = api.clone();
        if p.id == s.working_cfg.active_profile {
            s.working_cfg.api = api;
        }
    }
}

pub(super) fn layout(s: &mut SettingsState, x: i32, w: i32, top: i32, bottom: i32) {
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);
    let ch = sc(30);
    let gap = sc(6);

    // Row 0: Profile switcher + Add + Delete + Name edit
    let del_w = sc(58);
    let add_w = sc(64);
    let pick_w = sc(168);
    let pname_w = (w - pick_w - add_w - del_w - gap * 3).max(90);
    unsafe {
        let _ = SetWindowPos(s.btn_prof_pick, None, x, top, pick_w, ch, SWP_NOZORDER);
        let _ = SetWindowPos(s.btn_prof_add, None, x + pick_w + gap, top, add_w, ch, SWP_NOZORDER);
        let _ = SetWindowPos(s.btn_prof_del, None, x + pick_w + add_w + gap * 2, top, del_w, ch, SWP_NOZORDER);
        let _ = ShowWindow(s.btn_prof_pick, SW_SHOW);
        let _ = ShowWindow(s.btn_prof_add, SW_SHOW);
        let _ = ShowWindow(s.btn_prof_del, SW_SHOW);
    }
    place_single_edit(s.edit_prof_name, x + pick_w + add_w + del_w + gap * 3, top, pname_w, ch, d, &mut s.paint_cards);

    // Row 1: Protocol toggle + Presets
    let y_proto = top + sc(40);
    let proto_w = sc(74);
    for (i, btn) in [s.seg_proto_openai, s.seg_proto_anthropic, s.seg_proto_gemini].into_iter().enumerate() {
        unsafe {
            let _ = SetWindowPos(btn, None, x + (i as i32) * (proto_w + sc(4)), y_proto, proto_w, sc(26), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
    }
    let p_start = x + (proto_w + sc(4)) * 3 + sc(10);
    let pw = ((x + w - p_start - sc(5 * 4)) / 6).max(46);
    for (i, btn) in [
        s.btn_preset_openai,
        s.btn_preset_deepseek,
        s.btn_preset_qwen,
        s.btn_preset_claude,
        s.btn_preset_gemini,
        s.btn_preset_ollama,
    ]
    .into_iter()
    .enumerate()
    {
        unsafe {
            let _ = SetWindowPos(btn, None, p_start + (i as i32) * (pw + sc(4)), y_proto, pw, sc(26), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
    }

    // Row 2: Base URL
    let y1 = y_proto + sc(52);
    place_single_edit(s.edit_base_url, x, y1, w, ch, d, &mut s.paint_cards);

    // Row 3: API Key + Show
    let y2 = y1 + sc(54);
    let toggle_w = sc(58);
    let key_w = (w - toggle_w - gap).max(120);
    place_single_edit(s.edit_api_key, x, y2, key_w, ch, d, &mut s.paint_cards);
    unsafe {
        let _ = SetWindowPos(s.btn_toggle_key, None, x + key_w + gap, y2, toggle_w, ch, SWP_NOZORDER);
        let _ = ShowWindow(s.btn_toggle_key, SW_SHOW);
    }

    // Row 4: Model + Fetch + Pick
    let y3 = y2 + sc(54);
    let fetch_w = sc(74);
    let pick_m_w = sc(84);
    let model_w = (w - fetch_w - pick_m_w - gap * 2).max(140);
    place_single_edit(s.edit_model, x, y3, model_w, ch, d, &mut s.paint_cards);
    unsafe {
        let _ = SetWindowPos(s.btn_fetch_models, None, x + model_w + gap, y3, fetch_w, ch, SWP_NOZORDER);
        let _ = SetWindowPos(s.btn_pick_model, None, x + model_w + gap * 2 + fetch_w, y3, pick_m_w, ch, SWP_NOZORDER);
        let _ = ShowWindow(s.btn_fetch_models, SW_SHOW);
        let _ = ShowWindow(s.btn_pick_model, SW_SHOW);
    }

    // Row 5: Temp, Timeout, Price In, Price Out, Currency, Test Conn
    let y4 = y3 + sc(54);
    let temp_w = sc(66);
    let tout_w = sc(74);
    let pin_w = sc(78);
    let pout_w = sc(78);
    let cur_w = sc(48);
    let test_w = (w - temp_w - tout_w - pin_w - pout_w - cur_w - gap * 5).max(86);
    let mut cx = x;
    place_single_edit(s.edit_temp, cx, y4, temp_w, ch, d, &mut s.paint_cards);
    cx += temp_w + gap;
    place_single_edit(s.edit_timeout, cx, y4, tout_w, ch, d, &mut s.paint_cards);
    cx += tout_w + gap;
    place_single_edit(s.edit_price_in, cx, y4, pin_w, ch, d, &mut s.paint_cards);
    cx += pin_w + gap;
    place_single_edit(s.edit_price_out, cx, y4, pout_w, ch, d, &mut s.paint_cards);
    cx += pout_w + gap;
    place_single_edit(s.edit_currency, cx, y4, cur_w, ch, d, &mut s.paint_cards);
    cx += cur_w + gap;
    unsafe {
        let _ = SetWindowPos(s.btn_test_conn, None, cx, y4, test_w, ch, SWP_NOZORDER);
        let _ = ShowWindow(s.btn_test_conn, SW_SHOW);
    }

    // Row 6: Custom Headers
    let y5 = y4 + sc(54);
    let hdr_h = sc(68);
    place_multi_edit(s.edit_headers, x, y5, w, hdr_h, d, &mut s.paint_cards);

    s.status_rect = RECT {
        left: x,
        top: y5 + hdr_h + sc(8),
        right: x + w,
        bottom: bottom.max(y5 + hdr_h + sc(32)),
    };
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
    let y_proto = top + sc(40);
    let y1 = y_proto + sc(52);
    let y2 = y1 + sc(54);
    let y3 = y2 + sc(54);
    let y4 = y3 + sc(54);
    let y5 = y4 + sc(54);
    let gap = sc(6);

    draw_label(hdc, "Base URL", x, y1 - sc(21), w, d);
    draw_label(hdc, "API Key", x, y2 - sc(21), w, d);
    draw_label(
        hdc,
        i18n::tr(s.lang, "模型名称（支持手动输入或关键词筛选）", "Model ID (manual entry or keyword filter)"),
        x,
        y3 - sc(21),
        w,
        d,
    );

    let temp_w = sc(66);
    let tout_w = sc(74);
    let pin_w = sc(78);
    let pout_w = sc(78);
    let cur_w = sc(48);
    let mut cx = x;
    draw_label(hdc, "Temp", cx, y4 - sc(21), temp_w, d);
    cx += temp_w + gap;
    draw_label(hdc, i18n::tr(s.lang, "超时(s)", "Timeout"), cx, y4 - sc(21), tout_w, d);
    cx += tout_w + gap;
    draw_label(hdc, i18n::tr(s.lang, "输入$/1M", "In $/1M"), cx, y4 - sc(21), pin_w, d);
    cx += pin_w + gap;
    draw_label(hdc, i18n::tr(s.lang, "输出$/1M", "Out $/1M"), cx, y4 - sc(21), pout_w, d);
    cx += pout_w + gap;
    draw_label(hdc, i18n::tr(s.lang, "货币", "Unit"), cx, y4 - sc(21), cur_w, d);

    draw_label(
        hdc,
        i18n::tr(s.lang, "自定义请求头（每行 Key: Value，如 Azure api-key）", "Custom Headers (one Key: Value per line, e.g. api-key)"),
        x,
        y5 - sc(21),
        w,
        d,
    );

    unsafe {
        let _ = SelectObject(hdc, s.font_small.into());
        let st_color = match s.test_is_error {
            Some(true) => s.palette.error,
            Some(false) => s.palette.success,
            None => s.palette.text_muted,
        };
        SetTextColor(hdc, st_color);
        let mut st_rc = s.status_rect;
        let mut st_w = win_util::to_wide_null(&s.test_status);
        DrawTextW(hdc, &mut st_w, &mut st_rc, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
    }
}

pub(super) fn apply_language(s: &SettingsState) {
    let lang = s.lang;
    write_text(s.btn_prof_add, i18n::tr(lang, "+ 新建", "+ New"));
    write_text(s.btn_prof_del, i18n::tr(lang, "删除", "Delete"));
    if let Some(p) = s.working_cfg.profiles.get(s.active_profile_idx) {
        write_text(
            s.btn_prof_pick,
            &match lang {
                Lang::Zh => format!("配置档: {} ▾", p.name),
                Lang::En => format!("Profile: {} ▾", p.name),
            },
        );
    }
    write_text(s.btn_preset_qwen, i18n::tr(lang, "通义千问", "Qwen"));
    write_text(s.btn_toggle_key, if s.show_api_key { i18n::tr(lang, "隐藏", "Hide") } else { i18n::tr(lang, "显示", "Show") });
    write_text(s.btn_fetch_models, i18n::tr(lang, "获取模型", "Fetch"));
    if s.fetched_models.is_empty() {
        write_text(s.btn_pick_model, i18n::tr(lang, "选择 ▾", "Pick ▾"));
    } else {
        let n = s.fetched_models.len();
        write_text(s.btn_pick_model, &match lang { Lang::Zh => format!("选择 ({n}) ▾"), Lang::En => format!("Pick ({n}) ▾") });
    }
    write_text(s.btn_test_conn, i18n::tr(lang, "测试连接", "Test Conn"));
}

fn set_protocol(hwnd: HWND, s: &mut SettingsState, proto: ApiProtocol) {
    save_current_profile_edits(s);
    if let Some(p) = s.working_cfg.profiles.get_mut(s.active_profile_idx) {
        p.api.protocol = proto;
        if p.id == s.working_cfg.active_profile {
            s.working_cfg.api.protocol = proto;
        }
    }
    redraw_all(hwnd);
}

fn apply_preset(hwnd: HWND, s: &mut SettingsState, proto: ApiProtocol, url: &str, model: &str) {
    save_current_profile_edits(s);
    if let Some(p) = s.working_cfg.profiles.get_mut(s.active_profile_idx) {
        p.api.protocol = proto;
        p.api.base_url = url.to_owned();
        p.api.model = model.to_owned();
    }
    write_text(s.edit_base_url, url);
    write_text(s.edit_model, model);
    s.fetched_models.clear();
    write_text(s.btn_pick_model, i18n::tr(s.lang, "选择 ▾", "Pick ▾"));
    redraw_all(hwnd);
}

pub(super) fn handle_command(hwnd: HWND, s: &mut SettingsState, id: usize) -> bool {
    match id {
        ID_BTN_PROF_PICK => show_profile_picker(hwnd, s),
        ID_BTN_PROF_ADD => {
            save_current_profile_edits(s);
            let new_id = config::next_profile_id(&s.working_cfg.profiles);
            let n = s.working_cfg.profiles.len() + 1;
            let new_prof = ApiProfile {
                id: new_id,
                name: match s.lang { Lang::Zh => format!("配置档 {n}"), Lang::En => format!("Profile {n}") },
                api: ApiConfig::default(),
            };
            s.working_cfg.profiles.push(new_prof);
            s.active_profile_idx = s.working_cfg.profiles.len() - 1;
            load_profile_into_controls(s);
            redraw_all(hwnd);
        }
        ID_BTN_PROF_DEL => {
            if s.working_cfg.profiles.len() > 1 {
                s.working_cfg.profiles.remove(s.active_profile_idx);
                if s.active_profile_idx >= s.working_cfg.profiles.len() {
                    s.active_profile_idx = s.working_cfg.profiles.len() - 1;
                }
                let next_id = s.working_cfg.profiles[s.active_profile_idx].id.clone();
                s.working_cfg.set_active_profile(&next_id);
                load_profile_into_controls(s);
                redraw_all(hwnd);
            }
        }
        ID_SEG_PROTO_OPENAI => set_protocol(hwnd, s, ApiProtocol::OpenAi),
        ID_SEG_PROTO_ANTHROPIC => set_protocol(hwnd, s, ApiProtocol::Anthropic),
        ID_SEG_PROTO_GEMINI => set_protocol(hwnd, s, ApiProtocol::Gemini),
        ID_BTN_PRESET_OPENAI => apply_preset(hwnd, s, ApiProtocol::OpenAi, "https://api.openai.com/v1", "gpt-4o-mini"),
        ID_BTN_PRESET_DEEPSEEK => apply_preset(hwnd, s, ApiProtocol::OpenAi, "https://api.deepseek.com/v1", "deepseek-chat"),
        ID_BTN_PRESET_QWEN => apply_preset(hwnd, s, ApiProtocol::OpenAi, "https://dashscope.aliyuncs.com/compatible-mode/v1", "qwen-plus"),
        ID_BTN_PRESET_CLAUDE => apply_preset(hwnd, s, ApiProtocol::Anthropic, "https://api.anthropic.com/v1", "claude-sonnet-4-20250514"),
        ID_BTN_PRESET_GEMINI => apply_preset(hwnd, s, ApiProtocol::Gemini, "https://generativelanguage.googleapis.com/v1beta", "gemini-2.5-flash"),
        ID_BTN_PRESET_OLLAMA => apply_preset(hwnd, s, ApiProtocol::OpenAi, "http://127.0.0.1:11434/v1", "qwen2.5:7b"),
        ID_BTN_FETCH_MODELS => {
            if !s.fetching_models {
                save_current_profile_edits(s);
                s.fetching_models = true;
                unsafe {
                    let _ = EnableWindow(s.btn_fetch_models, false);
                }
                let api = collect_api_from_edits(s);
                let boxed = Box::into_raw(Box::new(api));
                s.test_status = i18n::tr(s.lang, "正在拉取模型列表...", "Fetching model list...").to_owned();
                s.test_is_error = None;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), Some(&s.status_rect), false);
                    let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_FETCH_MODELS, WPARAM(boxed as usize), LPARAM(0));
                }
            }
        }
        ID_BTN_PICK_MODEL => show_model_picker(hwnd, s),
        ID_BTN_TOGGLE_KEY => {
            s.show_api_key = !s.show_api_key;
            let ch = if s.show_api_key { 0usize } else { '●' as usize };
            let label = if s.show_api_key { i18n::tr(s.lang, "隐藏", "Hide") } else { i18n::tr(s.lang, "显示", "Show") };
            unsafe {
                let _ = SendMessageW(s.edit_api_key, EM_SETPASSWORDCHAR, Some(WPARAM(ch)), Some(LPARAM(0)));
                let _ = InvalidateRect(Some(s.edit_api_key), None, true);
            }
            write_text(s.btn_toggle_key, label);
            unsafe {
                let _ = InvalidateRect(Some(s.btn_toggle_key), None, false);
            }
        }
        ID_BTN_TEST_CONN => {
            save_current_profile_edits(s);
            let api = collect_api_from_edits(s);
            let boxed = Box::into_raw(Box::new(api));
            s.test_status = i18n::tr(s.lang, "正在连接模型接口测试...", "Testing connection...").to_owned();
            s.test_is_error = None;
            unsafe {
                let _ = InvalidateRect(Some(hwnd), Some(&s.status_rect), false);
                let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_TEST_CONN, WPARAM(boxed as usize), LPARAM(0));
            }
        }
        _ => return false,
    }
    true
}

fn show_profile_picker(hwnd: HWND, s: &mut SettingsState) {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else { return };
    for (idx, p) in s.working_cfg.profiles.iter().enumerate() {
        let flags = if idx == s.active_profile_idx { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let lbl = win_util::to_wide_null(&format!("{} [{} · {}]", p.name, p.api.protocol.label(), p.api.model));
        unsafe {
            let _ = AppendMenuW(menu, flags, idx + 1, PCWSTR(lbl.as_ptr()));
        }
    }
    let mut pt = POINT::default();
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(s.btn_prof_pick, &mut rc).is_ok() } {
        pt.x = rc.left;
        pt.y = rc.bottom + 4;
    } else {
        unsafe { let _ = GetCursorPos(&mut pt); }
    }
    let cmd = unsafe { TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_TOPALIGN.0, pt.x, pt.y, hwnd, None) };
    unsafe { let _ = DestroyMenu(menu); }
    if cmd.0 > 0 {
        let idx = (cmd.0 - 1) as usize;
        if idx < s.working_cfg.profiles.len() {
            save_current_profile_edits(s);
            s.active_profile_idx = idx;
            let pid = s.working_cfg.profiles[idx].id.clone();
            s.working_cfg.set_active_profile(&pid);
            load_profile_into_controls(s);
            redraw_all(hwnd);
        }
    }
}

pub(super) fn show_model_picker(hwnd: HWND, s: &mut SettingsState) {
    if s.fetched_models.is_empty() {
        s.test_status = i18n::tr(s.lang, "尚未拉取模型列表，请先点击「获取模型」。", "Click Fetch first.").to_owned();
        s.test_is_error = None;
        unsafe {
            let _ = InvalidateRect(Some(hwnd), Some(&s.status_rect), false);
        }
        return;
    }
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else { return };
    let current_input = read_text(s.edit_model).trim().to_owned();
    let filter_needle = if !current_input.is_empty()
        && !s.fetched_models.iter().any(|m| m.eq_ignore_ascii_case(&current_input))
    {
        Some(current_input.to_ascii_lowercase())
    } else {
        None
    };

    let mut id_map: Vec<String> = Vec::new();
    let mut submenus = Vec::new();
    let append_item = |target: windows::Win32::UI::WindowsAndMessaging::HMENU, model: &str, id_map: &mut Vec<String>| {
        id_map.push(model.to_owned());
        let cid = id_map.len();
        let flags = if model.eq_ignore_ascii_case(&current_input) { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let w = win_util::to_wide_null(model);
        unsafe { let _ = AppendMenuW(target, flags, cid, PCWSTR(w.as_ptr())); }
    };

    let primary: Vec<&String> = if let Some(ref needle) = filter_needle {
        s.fetched_models.iter().filter(|m| m.to_ascii_lowercase().contains(needle)).collect()
    } else {
        s.fetched_models.iter().collect()
    };

    if let Some(ref needle) = filter_needle {
        let hdr = win_util::to_wide_null(&match s.lang {
            Lang::Zh => format!("匹配 “{needle}” ({} 个)", primary.len()),
            Lang::En => format!("Matches for \"{needle}\" ({})", primary.len()),
        });
        unsafe { let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(hdr.as_ptr())); }
    }

    if primary.len() <= 24 {
        for m in &primary {
            append_item(menu, m, &mut id_map);
        }
    } else {
        for chunk in primary.chunks(24) {
            if let Ok(sub) = unsafe { CreatePopupMenu() } {
                let title = format!("{} ... {} ({})", chunk[0], chunk[chunk.len() - 1], chunk.len());
                for m in chunk {
                    append_item(sub, m, &mut id_map);
                }
                let tw = win_util::to_wide_null(&title);
                unsafe { let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(tw.as_ptr())); }
                submenus.push(sub);
            }
        }
    }

    if filter_needle.is_some()
        && let Ok(all_sub) = unsafe { CreatePopupMenu() }
    {
        unsafe { let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()); }
        for chunk in s.fetched_models.chunks(24) {
            if s.fetched_models.len() <= 24 {
                for m in chunk {
                    append_item(all_sub, m, &mut id_map);
                }
            } else if let Ok(sub) = unsafe { CreatePopupMenu() } {
                let title = format!("{} ... {} ({})", chunk[0], chunk[chunk.len() - 1], chunk.len());
                for m in chunk {
                    append_item(sub, m, &mut id_map);
                }
                let tw = win_util::to_wide_null(&title);
                unsafe { let _ = AppendMenuW(all_sub, MF_POPUP, sub.0 as usize, PCWSTR(tw.as_ptr())); }
                submenus.push(sub);
            }
        }
        let aw = win_util::to_wide_null(i18n::tr(s.lang, "显示全部模型", "Show All Models"));
        unsafe { let _ = AppendMenuW(menu, MF_POPUP, all_sub.0 as usize, PCWSTR(aw.as_ptr())); }
        submenus.push(all_sub);
    }

    let mut pt = POINT::default();
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(s.btn_pick_model, &mut rc).is_ok() } {
        pt.x = rc.left;
        pt.y = rc.bottom + 4;
    } else {
        unsafe { let _ = GetCursorPos(&mut pt); }
    }
    let cmd = unsafe { TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_LEFTALIGN.0 | TPM_TOPALIGN.0, pt.x, pt.y, hwnd, None) };
    for sub in submenus {
        unsafe { let _ = DestroyMenu(sub); }
    }
    unsafe { let _ = DestroyMenu(menu); }

    if cmd.0 > 0
        && let Some(chosen) = id_map.get((cmd.0 - 1) as usize)
    {
        write_text(s.edit_model, chosen);
        s.test_status = match s.lang {
            Lang::Zh => format!("已选择模型：{chosen}"),
            Lang::En => format!("Selected model: {chosen}"),
        };
        s.test_is_error = Some(false);
        unsafe { let _ = InvalidateRect(Some(hwnd), Some(&s.status_rect), false); }
    }
}
