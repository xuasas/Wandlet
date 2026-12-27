use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreatePen, CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, PS_SOLID, RoundRect, SelectObject, SetTextColor,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW, PostMessageW, SW_SHOW,
    SWP_NOZORDER, SetWindowPos, ShowWindow,
};
use windows::core::PCWSTR;

use crate::i18n::{self, Lang};
use crate::state::scale_px;
use crate::usage;
use crate::win_util;

use super::{
    SettingsState, UsageRange, UsageView, WM_APP_SETTINGS_CLEAR_USAGE, draw_text_line, make_btn,
    redraw_all, write_text,
};

pub(super) const ID_USAGE_VIEW_LOGS: usize = 270;
pub(super) const ID_USAGE_VIEW_MODELS: usize = 271;
pub(super) const ID_USAGE_VIEW_PROVIDERS: usize = 272;
pub(super) const ID_BTN_USAGE_CLEAR: usize = 273;
pub(super) const ID_USAGE_RANGE_24H: usize = 274;
pub(super) const ID_USAGE_RANGE_7D: usize = 275;
pub(super) const ID_USAGE_RANGE_30D: usize = 276;
pub(super) const ID_BTN_USAGE_EXPORT: usize = 277;

pub(super) fn build_controls(
    hwnd: HWND,
    s: &mut SettingsState,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) {
    let lang = s.lang;
    s.btn_usage_logs = make_btn(hwnd, hinstance, ID_USAGE_VIEW_LOGS, i18n::tr(lang, "请求日志", "Logs"));
    s.btn_usage_models = make_btn(hwnd, hinstance, ID_USAGE_VIEW_MODELS, i18n::tr(lang, "按模型", "Models"));
    s.btn_usage_providers = make_btn(hwnd, hinstance, ID_USAGE_VIEW_PROVIDERS, i18n::tr(lang, "按供应商", "Providers"));
    s.btn_usage_24h = make_btn(hwnd, hinstance, ID_USAGE_RANGE_24H, i18n::tr(lang, "24h", "24h"));
    s.btn_usage_7d = make_btn(hwnd, hinstance, ID_USAGE_RANGE_7D, i18n::tr(lang, "7天", "7d"));
    s.btn_usage_30d = make_btn(hwnd, hinstance, ID_USAGE_RANGE_30D, i18n::tr(lang, "30天", "30d"));
    s.btn_usage_export = make_btn(hwnd, hinstance, ID_BTN_USAGE_EXPORT, i18n::tr(lang, "导出 CSV", "CSV"));
    s.btn_usage_clear = make_btn(hwnd, hinstance, ID_BTN_USAGE_CLEAR, i18n::tr(lang, "清空", "Clear"));
}

pub(super) fn layout(s: &mut SettingsState, x: i32, w: i32, top: i32, bottom: i32) {
    let d = s.dpi;
    let sc = |v: i32| scale_px(v, d);
    let gap = sc(6);
    let view_w = sc(78);
    let mut cx = x;
    for btn in [s.btn_usage_logs, s.btn_usage_models, s.btn_usage_providers] {
        unsafe {
            let _ = SetWindowPos(btn, None, cx, top, view_w, sc(28), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
        cx += view_w + gap;
    }

    cx += sc(10);
    let rng_w = sc(44);
    for btn in [s.btn_usage_24h, s.btn_usage_7d, s.btn_usage_30d] {
        unsafe {
            let _ = SetWindowPos(btn, None, cx, top, rng_w, sc(28), SWP_NOZORDER);
            let _ = ShowWindow(btn, SW_SHOW);
        }
        cx += rng_w + sc(4);
    }

    let clr_w = sc(58);
    let exp_w = sc(74);
    unsafe {
        let _ = SetWindowPos(s.btn_usage_clear, None, x + w - clr_w, top, clr_w, sc(28), SWP_NOZORDER);
        let _ = SetWindowPos(s.btn_usage_export, None, x + w - clr_w - gap - exp_w, top, exp_w, sc(28), SWP_NOZORDER);
        let _ = ShowWindow(s.btn_usage_clear, SW_SHOW);
        let _ = ShowWindow(s.btn_usage_export, SW_SHOW);
    }

    let tbl_top = top + sc(38) + sc(72) + sc(10) + sc(118) + sc(10);
    s.usage_table_rect = RECT {
        left: x,
        top: tbl_top,
        right: x + w,
        bottom: bottom.max(tbl_top + sc(110)),
    };
}

pub(super) fn on_wheel(hwnd: HWND, s: &mut SettingsState, delta: i32) {
    let row_count = match s.usage_view {
        UsageView::Logs => s.usage_store.recent_records.len(),
        UsageView::Models => s.usage_store.by_model.len(),
        UsageView::Providers => s.usage_store.by_provider.len(),
    };
    let row_h = scale_px(24, s.dpi).max(18);
    let hdr_h = scale_px(28, s.dpi);
    let visible = ((s.usage_table_rect.bottom - s.usage_table_rect.top - hdr_h - scale_px(6, s.dpi)) / row_h).max(1) as usize;
    let max_scroll = row_count.saturating_sub(visible);
    if delta < 0 {
        s.usage_scroll = (s.usage_scroll + 3).min(max_scroll);
    } else if delta > 0 {
        s.usage_scroll = s.usage_scroll.saturating_sub(3);
    }
    redraw_all(hwnd);
}

pub(super) fn apply_language(s: &SettingsState) {
    let lang = s.lang;
    write_text(s.btn_usage_logs, i18n::tr(lang, "请求日志", "Logs"));
    write_text(s.btn_usage_models, i18n::tr(lang, "按模型", "Models"));
    write_text(s.btn_usage_providers, i18n::tr(lang, "按供应商", "Providers"));
    write_text(s.btn_usage_7d, i18n::tr(lang, "7天", "7d"));
    write_text(s.btn_usage_30d, i18n::tr(lang, "30天", "30d"));
    write_text(s.btn_usage_export, i18n::tr(lang, "导出 CSV", "CSV"));
    write_text(s.btn_usage_clear, i18n::tr(lang, "清空", "Clear"));
}

pub(super) fn handle_command(hwnd: HWND, s: &mut SettingsState, id: usize) -> bool {
    match id {
        ID_USAGE_VIEW_LOGS | ID_USAGE_VIEW_MODELS | ID_USAGE_VIEW_PROVIDERS => {
            s.usage_view = match id {
                ID_USAGE_VIEW_MODELS => UsageView::Models,
                ID_USAGE_VIEW_PROVIDERS => UsageView::Providers,
                _ => UsageView::Logs,
            };
            s.usage_scroll = 0;
            redraw_all(hwnd);
        }
        ID_USAGE_RANGE_24H | ID_USAGE_RANGE_7D | ID_USAGE_RANGE_30D => {
            s.usage_range = match id {
                ID_USAGE_RANGE_7D => UsageRange::Days7,
                ID_USAGE_RANGE_30D => UsageRange::Days30,
                _ => UsageRange::Today24h,
            };
            redraw_all(hwnd);
        }
        ID_BTN_USAGE_EXPORT => {
            if let Some(path) = win_util::pick_save_file_dialog(
                hwnd,
                i18n::tr(s.lang, "导出用量统计 CSV", "Export Usage CSV"),
                "wandlet-usage.csv",
                "CSV (*.csv)",
                "*.csv",
            ) {
                let res = s.usage_store.export_csv(&path);
                let (msg, icon) = if res.is_ok() {
                    (i18n::tr(s.lang, "CSV 已导出。", "CSV exported."), MB_ICONINFORMATION)
                } else {
                    (i18n::tr(s.lang, "导出失败。", "Export failed."), MB_ICONWARNING)
                };
                let mw = win_util::to_wide_null(msg);
                let cw = win_util::to_wide_null("Wandlet");
                unsafe { MessageBoxW(Some(hwnd), PCWSTR(mw.as_ptr()), PCWSTR(cw.as_ptr()), MB_OK | icon); }
            }
        }
        ID_BTN_USAGE_CLEAR => {
            let prompt_w = win_util::to_wide_null(i18n::tr(
                s.lang,
                "确定要清空所有已记录的 Token 消耗统计吗？此操作不可撤销。",
                "Clear all recorded token usage statistics? This cannot be undone.",
            ));
            let cap_w = win_util::to_wide_null(i18n::tr(s.lang, "清空用量统计", "Clear Usage Stats"));
            if unsafe { MessageBoxW(Some(hwnd), PCWSTR(prompt_w.as_ptr()), PCWSTR(cap_w.as_ptr()), MB_YESNO | MB_ICONWARNING) } == IDYES {
                s.usage_store.clear();
                s.usage_scroll = 0;
                unsafe {
                    let _ = PostMessageW(Some(s.controller_hwnd), WM_APP_SETTINGS_CLEAR_USAGE, WPARAM(0), LPARAM(0));
                }
                redraw_all(hwnd);
            }
        }
        _ => return false,
    }
    true
}

pub(super) fn paint(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    s: &SettingsState,
    x: i32,
    w: i32,
    body_top: i32,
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
        let kpi_y = body_top + sc(38);
        let kpi_h = sc(72);
        let gap = sc(12);
        let col_w = (w - gap * 2) / 3;

        let cost_part = if total.estimated_cost > 0.0 {
            format!(" · ~{}{:.4}", s.working_cfg.api.currency, total.estimated_cost)
        } else {
            String::new()
        };
        let total_sub = format!(
            "{} {} · {} {}{}",
            i18n::tr(s.lang, "输入", "In"),
            usage::format_token_count(total.prompt_tokens),
            i18n::tr(s.lang, "输出", "Out"),
            usage::format_token_count(total.completion_tokens),
            cost_part
        );
        let today_sub = format!(
            "{} {} · {} {}",
            i18n::tr(s.lang, "输入", "In"),
            usage::format_token_count(today_bucket.prompt_tokens),
            i18n::tr(s.lang, "输出", "Out"),
            usage::format_token_count(today_bucket.completion_tokens)
        );
        let req_sub = match s.lang {
            Lang::Zh => format!("今日 {} 次", today_bucket.requests),
            Lang::En => format!("Today: {}", today_bucket.requests),
        };

        let cards = [
            (i18n::tr(s.lang, "总请求数", "Total Requests"), total.requests.to_string(), req_sub),
            (i18n::tr(s.lang, "累计消耗 Tokens", "Total Tokens"), usage::format_token_count(total.total_tokens), total_sub),
            (i18n::tr(s.lang, "今日消耗 Tokens", "Today's Tokens"), usage::format_token_count(today_bucket.total_tokens), today_sub),
        ];

        for (i, (label, value, sub)) in cards.iter().enumerate() {
            let cx = x + (i as i32) * (col_w + gap);
            let _ = RoundRect(hdc, cx, kpi_y, cx + col_w, kpi_y + kpi_h, radius, radius);
            let pad_in = sc(12);
            let _ = SelectObject(hdc, s.font_small.into());
            SetTextColor(hdc, s.palette.text_muted);
            draw_text_line(hdc, label, cx + pad_in, kpi_y + sc(6), cx + col_w - pad_in, kpi_y + sc(22), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            let _ = SelectObject(hdc, s.font_metric.into());
            SetTextColor(hdc, s.palette.text);
            draw_text_line(hdc, value, cx + pad_in, kpi_y + sc(22), cx + col_w - pad_in, kpi_y + sc(50), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            let _ = SelectObject(hdc, s.font_small.into());
            SetTextColor(hdc, s.palette.text_muted);
            draw_text_line(hdc, sub, cx + pad_in, kpi_y + sc(50), cx + col_w - pad_in, kpi_y + kpi_h - sc(4), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        }

        // 2. Bar chart card (24h / 7d / 30d)
        let chart_y = kpi_y + kpi_h + sc(10);
        let chart_h = sc(118);
        let _ = RoundRect(hdc, x, chart_y, x + w, chart_y + chart_h, radius, radius);

        let bars: Vec<(String, u64)> = match s.usage_range {
            UsageRange::Today24h => (0..24).map(|hr| (format!("{hr:02}"), hourly[hr])).collect(),
            UsageRange::Days7 => s.usage_store.daily_series(7, &today_date),
            UsageRange::Days30 => s.usage_store.daily_series(30, &today_date),
        };
        let chart_title = match s.usage_range {
            UsageRange::Today24h => i18n::tr(s.lang, "Tokens · 今日按小时分布", "Tokens · Today by Hour"),
            UsageRange::Days7 => i18n::tr(s.lang, "Tokens · 近 7 天趋势", "Tokens · Last 7 Days"),
            UsageRange::Days30 => i18n::tr(s.lang, "Tokens · 近 30 天趋势", "Tokens · Last 30 Days"),
        };
        let _ = SelectObject(hdc, s.font_bold.into());
        SetTextColor(hdc, s.palette.text);
        draw_text_line(hdc, chart_title, x + sc(14), chart_y + sc(8), x + w / 2, chart_y + sc(26), DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        let peak_raw = bars.iter().map(|(_, v)| *v).max().unwrap_or(0);
        let max_val = peak_raw.max(10);
        let peak_txt = if peak_raw > 0 {
            format!("Peak {}", usage::format_token_count(peak_raw))
        } else {
            i18n::tr(s.lang, "暂无记录", "No data").to_owned()
        };
        let _ = SelectObject(hdc, s.font_small.into());
        SetTextColor(hdc, s.palette.text_muted);
        draw_text_line(hdc, &peak_txt, x + w / 2, chart_y + sc(8), x + w - sc(14), chart_y + sc(26), DT_RIGHT | DT_VCENTER | DT_SINGLELINE);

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
            let lbl = match step { 0 => usage::format_token_count(max_val), 1 => usage::format_token_count(max_val / 2), _ => "0".to_owned() };
            draw_text_line(hdc, &lbl, x + sc(8), gy - sc(8), plot_l - sc(6), gy + sc(8), DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        }
        let _ = SelectObject(hdc, border_pen.into());
        let _ = DeleteObject(grid_pen.into());

        let bar_br = CreateSolidBrush(s.palette.chart_bar);
        let bar_pen = CreatePen(PS_SOLID, 1, s.palette.chart_bar);
        let _ = SelectObject(hdc, bar_br.into());
        let _ = SelectObject(hdc, bar_pen.into());
        let count = bars.len().max(1);
        let slot_w = ((plot_r - plot_l).max(24)) as f64 / (count as f64);
        let bar_w = (slot_w * 0.62).max(3.0);
        let label_step = match s.usage_range { UsageRange::Today24h => 4, UsageRange::Days7 => 1, UsageRange::Days30 => 5 };
        for (i, (lbl, val)) in bars.iter().enumerate() {
            if *val > 0 {
                let ratio = (*val as f64) / (max_val as f64);
                let bh = ((ratio * (plot_h as f64)).round() as i32).max(sc(3));
                let bx1 = plot_l + (((i as f64) + 0.5) * slot_w - bar_w * 0.5) as i32;
                let bx2 = (bx1 + bar_w as i32).max(bx1 + 2);
                let by1 = (plot_b - bh).max(plot_t);
                let _ = RoundRect(hdc, bx1, by1, bx2, plot_b, sc(3), sc(3));
            }
            if i % label_step == 0 || i + 1 == count {
                let cx = plot_l + (((i as f64) + 0.5) * slot_w) as i32;
                SetTextColor(hdc, s.palette.text_muted);
                draw_text_line(hdc, lbl, cx - sc(20), plot_b + sc(2), cx + sc(20), chart_y + chart_h - sc(2), DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
        }
        let _ = SelectObject(hdc, surf_br.into());
        let _ = SelectObject(hdc, border_pen.into());
        let _ = DeleteObject(bar_br.into());
        let _ = DeleteObject(bar_pen.into());

        // 3. Scrollable detail table card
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
                    (0.14, 0.28, i18n::tr(s.lang, "应用", "App"), DT_LEFT),
                    (0.28, 0.54, i18n::tr(s.lang, "模型", "Model"), DT_LEFT),
                    (0.54, 0.67, i18n::tr(s.lang, "输入", "In"), DT_RIGHT),
                    (0.67, 0.80, i18n::tr(s.lang, "输出", "Out"), DT_RIGHT),
                    (0.80, 0.91, i18n::tr(s.lang, "总计", "Total"), DT_RIGHT),
                    (0.91, 1.00, i18n::tr(s.lang, "耗时", "Lat"), DT_RIGHT),
                ];
                let _ = SelectObject(hdc, s.font_small.into());
                SetTextColor(hdc, s.palette.text_muted);
                for (c0, c1, title, align) in cols {
                    let cl = pad_x + ((inner_w as f64) * c0) as i32;
                    let cr = pad_x + ((inner_w as f64) * c1) as i32 - sc(4);
                    draw_text_line(hdc, title, cl, tbl_y, cr, tbl_y + hdr_h, align | DT_VCENTER | DT_SINGLELINE);
                }

                let total_rows = s.usage_store.recent_records.len();
                let scroll = s.usage_scroll.min(total_rows.saturating_sub(max_rows));
                if total_rows == 0 {
                    draw_text_line(hdc, i18n::tr(s.lang, "暂无优化请求记录", "No usage records yet"), pad_x, tbl_y + hdr_h, pad_x + inner_w, tbl_y + tbl_h, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                } else {
                    for (idx, rec) in s.usage_store.recent_records.iter().rev().skip(scroll).take(max_rows).enumerate() {
                        let ry = tbl_y + hdr_h + sc(3) + (idx as i32) * row_h;
                        let tot = if rec.estimated { format!("~{}", usage::format_token_count(rec.total_tokens)) } else { usage::format_token_count(rec.total_tokens) };
                        let lat = format!("{:.1}s", (rec.latency_ms as f64) / 1000.0);
                        for (c_idx, (c0, c1, val, align)) in [
                            (0.00, 0.14, rec.time_hms.as_str(), DT_LEFT),
                            (0.14, 0.28, rec.host_app.as_str(), DT_LEFT),
                            (0.28, 0.54, rec.model.as_str(), DT_LEFT),
                            (0.54, 0.67, usage::format_token_count(rec.prompt_tokens).as_str(), DT_RIGHT),
                            (0.67, 0.80, usage::format_token_count(rec.completion_tokens).as_str(), DT_RIGHT),
                            (0.80, 0.91, tot.as_str(), DT_RIGHT),
                            (0.91, 1.00, lat.as_str(), DT_RIGHT),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let cl = pad_x + ((inner_w as f64) * c0) as i32;
                            let cr = pad_x + ((inner_w as f64) * c1) as i32 - sc(4);
                            SetTextColor(hdc, if c_idx == 5 && rec.estimated { s.palette.warning } else { s.palette.text });
                            draw_text_line(hdc, val, cl, ry, cr, ry + row_h, align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                        }
                    }
                    if total_rows > max_rows {
                        let ind = format!("{}-{}/{}", scroll + 1, (scroll + max_rows).min(total_rows), total_rows);
                        SetTextColor(hdc, s.palette.text_muted);
                        draw_text_line(hdc, &ind, x + w - sc(90), tbl_y, x + w - sc(10), tbl_y + hdr_h, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                    }
                }
            }
            UsageView::Models | UsageView::Providers => {
                let is_models = s.usage_view == UsageView::Models;
                let cols = [
                    (0.00, 0.36, if is_models { i18n::tr(s.lang, "模型", "Model") } else { i18n::tr(s.lang, "供应商", "Provider") }, DT_LEFT),
                    (0.36, 0.48, i18n::tr(s.lang, "请求数", "Reqs"), DT_RIGHT),
                    (0.48, 0.64, i18n::tr(s.lang, "输入", "In"), DT_RIGHT),
                    (0.64, 0.80, i18n::tr(s.lang, "输出", "Out"), DT_RIGHT),
                    (0.80, 1.00, i18n::tr(s.lang, "总计", "Total"), DT_RIGHT),
                ];
                let _ = SelectObject(hdc, s.font_small.into());
                SetTextColor(hdc, s.palette.text_muted);
                for (c0, c1, title, align) in cols {
                    let cl = pad_x + ((inner_w as f64) * c0) as i32;
                    let cr = pad_x + ((inner_w as f64) * c1) as i32 - sc(4);
                    draw_text_line(hdc, title, cl, tbl_y, cr, tbl_y + hdr_h, align | DT_VCENTER | DT_SINGLELINE);
                }

                let map = if is_models { &s.usage_store.by_model } else { &s.usage_store.by_provider };
                let mut rows: Vec<(&String, &usage::AggregateBucket)> = map.iter().collect();
                rows.sort_by_key(|(_, b)| std::cmp::Reverse(b.total_tokens));
                let scroll = s.usage_scroll.min(rows.len().saturating_sub(max_rows));
                if rows.is_empty() {
                    draw_text_line(hdc, i18n::tr(s.lang, "暂无统计数据", "No data yet"), pad_x, tbl_y + hdr_h, pad_x + inner_w, tbl_y + tbl_h, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                } else {
                    for (idx, (name, b)) in rows.iter().skip(scroll).take(max_rows).enumerate() {
                        let ry = tbl_y + hdr_h + sc(3) + (idx as i32) * row_h;
                        let disp = if is_models { name.as_str() } else { i18n::localized_provider_label(s.lang, name) };
                        for (c0, c1, val, align) in [
                            (0.00, 0.36, disp, DT_LEFT),
                            (0.36, 0.48, b.requests.to_string().as_str(), DT_RIGHT),
                            (0.48, 0.64, usage::format_token_count(b.prompt_tokens).as_str(), DT_RIGHT),
                            (0.64, 0.80, usage::format_token_count(b.completion_tokens).as_str(), DT_RIGHT),
                            (0.80, 1.00, usage::format_token_count(b.total_tokens).as_str(), DT_RIGHT),
                        ] {
                            let cl = pad_x + ((inner_w as f64) * c0) as i32;
                            let cr = pad_x + ((inner_w as f64) * c1) as i32 - sc(4);
                            SetTextColor(hdc, s.palette.text);
                            draw_text_line(hdc, val, cl, ry, cr, ry + row_h, align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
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
