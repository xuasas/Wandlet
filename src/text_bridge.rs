use std::collections::VecDeque;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationValuePattern, UIA_CustomControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_PaneControlTypeId, UIA_TextPatternId,
    UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
    MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId,
    PostMessageW, SetForegroundWindow,
};
use windows::core::{BSTR, Interface};

use crate::apps;
use crate::clipboard;
use crate::config::FilterConfig;
use crate::i18n::{self, Lang};
use crate::state::{PixelRect, is_likely_short_or_search_box, scale_px, to_logical_px};
use crate::win_util;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextChannel {
    Uia,
    Clipboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReadScope {
    #[default]
    FullInput,
    Selection,
}

#[derive(Debug, Clone)]
pub struct TargetInfo {
    pub target_id: u64,
    pub hwnd: isize,
    pub process_name: String,
    pub window_title: String,
    pub input_rect: PixelRect,
    pub work_area: PixelRect,
    pub dpi: u32,
    pub is_chromium_or_electron: bool,
}

#[derive(Debug, Clone)]
pub enum FocusInspectionResult {
    Eligible { req_id: u64, target: TargetInfo },
    ImeComposing { req_id: u64 },
    NotEligible { req_id: u64 },
}

#[derive(Debug)]
pub enum BridgeReply {
    FocusInspected(FocusInspectionResult),
    TextRead {
        target: TargetInfo,
        scope: ReadScope,
        result: std::result::Result<(String, TextChannel), String>,
    },
    TextWritten {
        result: std::result::Result<TextChannel, String>,
    },
}

#[derive(Debug)]
enum BridgeCommand {
    InspectFocus {
        req_id: u64,
        expected_hwnd: isize,
        filter: FilterConfig,
        min_chars: usize,
    },
    ReadFromFocused {
        preferred_target: Option<TargetInfo>,
        filter: FilterConfig,
        selection_first: bool,
        lang: Lang,
    },
    WriteToTarget {
        target: TargetInfo,
        text: String,
        scope: ReadScope,
        lang: Lang,
    },
}

/// Asynchronous handle to the dedicated COM MTA UIA/clipboard worker thread.
pub struct TextBridge {
    cmd_tx: SyncSender<BridgeCommand>,
    reply_queue: Arc<Mutex<VecDeque<BridgeReply>>>,
}

impl TextBridge {
    pub fn spawn(notify_hwnd: HWND, notify_msg: u32) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::sync_channel::<BridgeCommand>(32);
        let reply_queue = Arc::new(Mutex::new(VecDeque::new()));
        let queue_clone = Arc::clone(&reply_queue);
        let notify_raw = notify_hwnd.0 as isize;

        thread::Builder::new()
            .name("wandlet-text-bridge".to_owned())
            .spawn(move || {
                run_bridge_worker(cmd_rx, queue_clone, notify_raw, notify_msg);
            })
            .expect("spawn text bridge worker thread");

        Self {
            cmd_tx,
            reply_queue,
        }
    }

    pub fn inspect_focus(
        &self,
        req_id: u64,
        expected_hwnd: isize,
        filter: FilterConfig,
        min_chars: usize,
    ) {
        let _ = self.cmd_tx.try_send(BridgeCommand::InspectFocus {
            req_id,
            expected_hwnd,
            filter,
            min_chars,
        });
    }

    pub fn read_text(
        &self,
        preferred_target: Option<TargetInfo>,
        filter: FilterConfig,
        selection_first: bool,
        lang: Lang,
    ) {
        let _ = self.cmd_tx.try_send(BridgeCommand::ReadFromFocused {
            preferred_target,
            filter,
            selection_first,
            lang,
        });
    }

    pub fn write_text(&self, target: TargetInfo, text: String, scope: ReadScope, lang: Lang) {
        let _ = self.cmd_tx.try_send(BridgeCommand::WriteToTarget {
            target,
            text,
            scope,
            lang,
        });
    }

    pub fn drain_replies(&self) -> Vec<BridgeReply> {
        let Ok(mut guard) = self.reply_queue.lock() else {
            return Vec::new();
        };
        guard.drain(..).collect()
    }
}

/// Initializes `IUIAutomation2` on the current COM thread with timeout guards.
pub fn init_uia2_with_timeouts() -> std::result::Result<(IUIAutomation, IUIAutomation2), String> {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() {
        return Err(format!("CoInitializeEx failed: {hr:?}"));
    }

    let uia2: IUIAutomation2 =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("CoCreateInstance(CUIAutomation8) failed: {e}"))?;

    unsafe {
        let _ = uia2.SetConnectionTimeout(200);
        let _ = uia2.SetTransactionTimeout(250);
    }

    let uia: IUIAutomation = uia2
        .cast()
        .map_err(|e| format!("cast IUIAutomation2 -> IUIAutomation failed: {e}"))?;
    Ok((uia, uia2))
}

fn push_reply(
    queue: &Mutex<VecDeque<BridgeReply>>,
    notify_raw: isize,
    notify_msg: u32,
    reply: BridgeReply,
) {
    if let Ok(mut guard) = queue.lock() {
        guard.push_back(reply);
    }
    let hwnd = HWND(notify_raw as *mut _);
    unsafe {
        let _ = PostMessageW(Some(hwnd), notify_msg, WPARAM(0), LPARAM(0));
    }
}

struct CachedTarget {
    target_id: u64,
    element: IUIAutomationElement,
}

fn run_bridge_worker(
    cmd_rx: mpsc::Receiver<BridgeCommand>,
    reply_queue: Arc<Mutex<VecDeque<BridgeReply>>>,
    notify_raw: isize,
    notify_msg: u32,
) {
    let uia_opt = match init_uia2_with_timeouts() {
        Ok((uia, _uia2)) => Some(uia),
        Err(e) => {
            warn!("UIA2 initialization failed, clipboard fallback only: {e}");
            None
        }
    };

    let mut next_target_id = 1u64;
    let mut cached: Option<CachedTarget> = None;

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            BridgeCommand::InspectFocus {
                req_id,
                expected_hwnd,
                filter,
                min_chars,
            } => {
                if win_util::is_ime_candidate_window_visible() {
                    push_reply(
                        &reply_queue,
                        notify_raw,
                        notify_msg,
                        BridgeReply::FocusInspected(FocusInspectionResult::ImeComposing { req_id }),
                    );
                    continue;
                }

                let res = inspect_focused_element(
                    uia_opt.as_ref(),
                    expected_hwnd,
                    &filter,
                    min_chars,
                    &mut next_target_id,
                    &mut cached,
                );
                push_reply(
                    &reply_queue,
                    notify_raw,
                    notify_msg,
                    BridgeReply::FocusInspected(match res {
                        Some(target) => FocusInspectionResult::Eligible { req_id, target },
                        None => FocusInspectionResult::NotEligible { req_id },
                    }),
                );
            }
            BridgeCommand::ReadFromFocused {
                preferred_target,
                filter,
                selection_first,
                lang,
            } => {
                let outcome = read_from_target_or_focused(
                    uia_opt.as_ref(),
                    preferred_target,
                    &filter,
                    selection_first,
                    lang,
                    &mut next_target_id,
                    &mut cached,
                );
                match outcome {
                    Ok((target, text, channel, scope)) => {
                        push_reply(
                            &reply_queue,
                            notify_raw,
                            notify_msg,
                            BridgeReply::TextRead {
                                target,
                                scope,
                                result: Ok((text, channel)),
                            },
                        );
                    }
                    Err(boxed_err) => {
                        let (fallback_target, err) = *boxed_err;
                        push_reply(
                            &reply_queue,
                            notify_raw,
                            notify_msg,
                            BridgeReply::TextRead {
                                target: fallback_target,
                                scope: ReadScope::FullInput,
                                result: Err(err),
                            },
                        );
                    }
                }
            }
            BridgeCommand::WriteToTarget {
                target,
                text,
                scope,
                lang,
            } => {
                let res = write_back_to_target(&target, &text, scope, lang, cached.as_ref());
                push_reply(
                    &reply_queue,
                    notify_raw,
                    notify_msg,
                    BridgeReply::TextWritten { result: res },
                );
            }
        }
    }

    drop(cached);
    drop(uia_opt);
    unsafe {
        CoUninitialize();
    }
}

fn inspect_focused_element(
    uia_opt: Option<&IUIAutomation>,
    expected_hwnd: isize,
    filter: &FilterConfig,
    min_chars: usize,
    next_target_id: &mut u64,
    cached: &mut Option<CachedTarget>,
) -> Option<TargetInfo> {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() || (expected_hwnd != 0 && fg.0 as isize != expected_hwnd) {
        return None;
    }

    let proc_name = win_util::process_name_from_hwnd(fg)?;
    if !filter.matches_process(&proc_name) {
        debug!("Inspect rejected by filter: proc={proc_name}");
        return None;
    }
    // Never auto-show the floating wand in raw terminal windows where Ctrl+A/C could send SIGINT.
    if apps::is_terminal_app(&proc_name) {
        return None;
    }

    let is_chromium_proc = apps::is_chromium_family(&proc_name, "");
    let window_title = win_util::window_title_from_hwnd(fg);

    if let Some(uia) = uia_opt
        && let Ok(elem) = unsafe { uia.GetFocusedElement() }
    {
        let elem_pid = unsafe { elem.CurrentProcessId().unwrap_or(0) } as u32;
        if elem_pid == std::process::id() {
            return None;
        }
        if unsafe { elem.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) } {
            debug!("Inspect rejected password field: proc={proc_name}");
            return None;
        }

        let ctrl_type = unsafe { elem.CurrentControlType().ok()? };
        let has_value = unsafe {
            elem.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()
        };
        let has_text = unsafe {
            elem.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                .ok()
        };
        let focusable = unsafe {
            elem.CurrentIsKeyboardFocusable()
                .map(|b| b.as_bool())
                .unwrap_or(false)
        };

        let cls_name = unsafe {
            elem.CurrentClassName()
                .map(|b| String::try_from(&b).unwrap_or_default())
                .unwrap_or_default()
        };
        let is_chromium_or_electron = apps::is_chromium_family(&proc_name, &cls_name);

        let is_editable_type = ctrl_type == UIA_EditControlTypeId
            || ctrl_type == UIA_DocumentControlTypeId
            || ((ctrl_type == UIA_GroupControlTypeId || ctrl_type == UIA_CustomControlTypeId)
                && (focusable || has_value.is_some() || has_text.is_some()))
            || (is_chromium_or_electron && ctrl_type == UIA_PaneControlTypeId && focusable);

        if !is_editable_type && has_value.is_none() && has_text.is_none() {
            debug!("Inspect rejected non-editable type={:?} proc={proc_name}", ctrl_type);
            return None;
        }

        if let Some(vp) = &has_value
            && unsafe { vp.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(false) }
        {
            debug!("Inspect rejected readonly field: proc={proc_name}");
            return None;
        }

        let raw_rect = unsafe { elem.CurrentBoundingRectangle().ok()? };
        let mut input_rect =
            PixelRect::new(raw_rect.left, raw_rect.top, raw_rect.right, raw_rect.bottom);
        if !input_rect.is_valid() {
            if is_chromium_or_electron {
                input_rect = refine_electron_anchor(fg);
            } else {
                return None;
            }
        }

        let (work_area, dpi) = win_util::monitor_work_area_and_dpi(input_rect);
        let name = unsafe {
            elem.CurrentName()
                .map(|b| String::try_from(&b).unwrap_or_default())
                .unwrap_or_default()
        };
        let auto_id = unsafe {
            elem.CurrentAutomationId()
                .map(|b| String::try_from(&b).unwrap_or_default())
                .unwrap_or_default()
        };

        if is_likely_short_or_search_box(input_rect, dpi, &name, &auto_id, &cls_name) {
            debug!("Inspect rejected short/search box: proc={proc_name} name={name}");
            return None;
        }

        if let Some(text) = try_read_uia_element(&elem) {
            let trimmed = text.trim();
            let char_count = trimmed.chars().count();
            if trimmed.is_empty() || char_count < min_chars {
                debug!("Inspect rejected below min_chars ({char_count} < {min_chars}): proc={proc_name}");
                return None;
            }
        }

        if is_chromium_or_electron && to_logical_px(input_rect.height(), dpi) > 420 {
            input_rect = refine_electron_anchor(fg);
        }

        let id = *next_target_id;
        *next_target_id = next_target_id.wrapping_add(1).max(1);
        *cached = Some(CachedTarget {
            target_id: id,
            element: elem,
        });

        info!(
            "Inspect eligible: proc={proc_name} rect=({}, {}, {}, {}) dpi={dpi}",
            input_rect.left, input_rect.top, input_rect.right, input_rect.bottom
        );

        return Some(TargetInfo {
            target_id: id,
            hwnd: fg.0 as isize,
            process_name: proc_name,
            window_title,
            input_rect,
            work_area,
            dpi,
            is_chromium_or_electron,
        });
    }

    if is_chromium_proc {
        let input_rect = refine_electron_anchor(fg);
        if input_rect.is_valid() {
            let (work_area, dpi) = win_util::monitor_work_area_and_dpi(input_rect);
            let id = *next_target_id;
            *next_target_id = next_target_id.wrapping_add(1).max(1);
            *cached = None;
            info!("Inspect eligible via Electron anchor fallback: proc={proc_name}");
            return Some(TargetInfo {
                target_id: id,
                hwnd: fg.0 as isize,
                process_name: proc_name,
                window_title,
                input_rect,
                work_area,
                dpi,
                is_chromium_or_electron: true,
            });
        }
    }

    debug!("Inspect UIA GetFocusedElement unavailable: proc={proc_name}");
    None
}

fn refine_electron_anchor(fg: HWND) -> PixelRect {
    let tid = unsafe { GetWindowThreadProcessId(fg, None) };
    if tid != 0 {
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(tid, &mut gui).is_ok() }
            && !gui.hwndCaret.is_invalid()
            && gui.rcCaret.right > gui.rcCaret.left
            && gui.rcCaret.bottom > gui.rcCaret.top
        {
            let mut pt_tl = POINT {
                x: gui.rcCaret.left,
                y: gui.rcCaret.top,
            };
            let mut pt_br = POINT {
                x: gui.rcCaret.right,
                y: gui.rcCaret.bottom,
            };
            if unsafe { ClientToScreen(gui.hwndCaret, &mut pt_tl).as_bool() }
                && unsafe { ClientToScreen(gui.hwndCaret, &mut pt_br).as_bool() }
            {
                let caret_rect = PixelRect::new(pt_tl.x, pt_tl.y, pt_br.x, pt_br.y);
                let (wa, dpi) = win_util::monitor_work_area_and_dpi(caret_rect);
                if caret_rect.is_valid()
                    && caret_rect.left >= wa.left
                    && caret_rect.right <= wa.right
                {
                    return PixelRect::new(
                        caret_rect.left,
                        caret_rect.top,
                        caret_rect.right + scale_px(180, dpi),
                        caret_rect.bottom + scale_px(24, dpi),
                    );
                }
            }
        }
    }

    let mut wr = RECT::default();
    if unsafe { GetWindowRect(fg, &mut wr).is_ok() } {
        let w = wr.right - wr.left;
        let h = wr.bottom - wr.top;
        if w > 240 && h > 200 {
            let approx = PixelRect::new(wr.left, wr.top, wr.right, wr.bottom);
            let (_, dpi) = win_util::monitor_work_area_and_dpi(approx);
            return PixelRect::new(
                wr.left + w / 4,
                wr.bottom - scale_px(120, dpi),
                wr.right - scale_px(24, dpi),
                wr.bottom - scale_px(36, dpi),
            );
        }
    }

    PixelRect::new(400, 300, 900, 380)
}

type ReadOutcome = std::result::Result<(TargetInfo, String, TextChannel, ReadScope), Box<(TargetInfo, String)>>;

fn read_from_target_or_focused(
    uia_opt: Option<&IUIAutomation>,
    preferred_target: Option<TargetInfo>,
    _filter: &FilterConfig,
    selection_first: bool,
    lang: Lang,
    next_target_id: &mut u64,
    cached: &mut Option<CachedTarget>,
) -> ReadOutcome {
    // 1. Wand click: always read the full input box of the cached target.
    if let Some(target) = preferred_target {
        if let Some(c) = cached.as_ref()
            && c.target_id == target.target_id
            && let Some(text) = try_read_uia_element(&c.element)
            && !text.trim().is_empty()
        {
            return Ok((target, text, TextChannel::Uia, ReadScope::FullInput));
        }
        return match read_via_clipboard(target.hwnd, false, lang) {
            Ok(text) => Ok((target, text, TextChannel::Clipboard, ReadScope::FullInput)),
            Err(e) => Err(Box::new((target, e))),
        };
    }

    // 2. Global hotkey (Alt+E): inspect current foreground window directly.
    let fg = unsafe { GetForegroundWindow() };
    let fg_raw = fg.0 as isize;
    let proc_name = win_util::process_name_from_hwnd(fg).unwrap_or_else(|| "unknown.exe".to_owned());
    let window_title = win_util::window_title_from_hwnd(fg);
    let is_term = apps::is_terminal_app(&proc_name);

    let mut target = TargetInfo {
        target_id: {
            let id = *next_target_id;
            *next_target_id = next_target_id.wrapping_add(1).max(1);
            id
        },
        hwnd: fg_raw,
        process_name: proc_name.clone(),
        window_title,
        input_rect: fallback_window_anchor(fg),
        work_area: PixelRect::new(0, 0, 1920, 1040),
        dpi: 96,
        is_chromium_or_electron: apps::is_chromium_family(&proc_name, ""),
    };
    let (wa, dpi) = win_util::monitor_work_area_and_dpi(target.input_rect);
    target.work_area = wa;
    target.dpi = dpi;

    let mut uia_full_text: Option<String> = None;
    if let Some(uia) = uia_opt
        && let Ok(elem) = unsafe { uia.GetFocusedElement() }
    {
        if unsafe { elem.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) } {
            return Err(Box::new((
                target,
                i18n::tr(
                    lang,
                    "出于安全保护，密码输入框不支持读取优化。",
                    "Password fields are blocked for security.",
                )
                .to_owned(),
            )));
        }
        if let Ok(r) = unsafe { elem.CurrentBoundingRectangle() } {
            let pr = PixelRect::new(r.left, r.top, r.right, r.bottom);
            if pr.is_valid() {
                target.input_rect = pr;
                let (wa, dpi) = win_util::monitor_work_area_and_dpi(pr);
                target.work_area = wa;
                target.dpi = dpi;
            }
        }
        let cls_name = unsafe {
            elem.CurrentClassName()
                .map(|b| String::try_from(&b).unwrap_or_default())
                .unwrap_or_default()
        };
        target.is_chromium_or_electron = apps::is_chromium_family(&proc_name, &cls_name);

        if selection_first
            && let Some(sel_text) = try_read_uia_selection(&elem)
            && !sel_text.trim().is_empty()
        {
            let tid = target.target_id;
            *cached = Some(CachedTarget {
                target_id: tid,
                element: elem,
            });
            return Ok((target, sel_text, TextChannel::Uia, ReadScope::Selection));
        }

        uia_full_text = try_read_uia_element(&elem);
        let tid = target.target_id;
        *cached = Some(CachedTarget {
            target_id: tid,
            element: elem,
        });
    }

    // Selection-first clipboard probe before selecting the whole box.
    if selection_first
        && let Ok(sel_text) = try_read_selection_via_clipboard(target.hwnd, is_term)
        && !sel_text.trim().is_empty()
    {
        return Ok((target, sel_text, TextChannel::Clipboard, ReadScope::Selection));
    }

    if let Some(text) = uia_full_text
        && !text.trim().is_empty()
    {
        return Ok((target, text, TextChannel::Uia, ReadScope::FullInput));
    }

    // Never send raw Ctrl+A / Ctrl+C to terminal windows (prevents SIGINT / line jumps).
    if is_term {
        return Err(Box::new((
            target,
            i18n::tr(
                lang,
                "终端窗口为避免中断进程，请先选中文本后再按快捷键。",
                "In terminals, select text first before pressing the hotkey (avoids SIGINT).",
            )
            .to_owned(),
        )));
    }

    match read_via_clipboard(target.hwnd, false, lang) {
        Ok(text) => Ok((target, text, TextChannel::Clipboard, ReadScope::FullInput)),
        Err(e) => Err(Box::new((target, e))),
    }
}

fn fallback_window_anchor(hwnd: HWND) -> PixelRect {
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r).is_ok() } {
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        if w > 200 && h > 160 {
            return PixelRect::new(r.left + w / 4, r.top + h / 3, r.right - 40, r.top + h / 3 + 40);
        }
    }
    PixelRect::new(400, 300, 900, 360)
}

fn try_read_uia_selection(elem: &IUIAutomationElement) -> Option<String> {
    let tp =
        unsafe { elem.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok()? };
    let ranges = unsafe { tp.GetSelection().ok()? };
    let len = unsafe { ranges.Length().ok()? };
    if len <= 0 {
        return None;
    }
    let mut combined = String::new();
    for i in 0..len {
        if let Ok(range) = unsafe { ranges.GetElement(i) }
            && let Ok(val) = unsafe { range.GetText(-1) }
        {
            let s = String::try_from(&val)
                .unwrap_or_default()
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            combined.push_str(&s);
        }
    }
    if combined.trim().is_empty() {
        None
    } else {
        Some(combined)
    }
}

fn try_read_uia_element(elem: &IUIAutomationElement) -> Option<String> {
    if let Ok(vp) =
        unsafe { elem.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
        && let Ok(val) = unsafe { vp.CurrentValue() }
    {
        let s = String::try_from(&val)
            .unwrap_or_default()
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        if !s.is_empty() {
            return Some(s);
        }
    }

    if let Ok(tp) =
        unsafe { elem.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
        && let Ok(range) = unsafe { tp.DocumentRange() }
        && let Ok(val) = unsafe { range.GetText(-1) }
    {
        let s = String::try_from(&val)
            .unwrap_or_default()
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        if !s.is_empty() {
            return Some(s);
        }
    }

    None
}

fn try_read_selection_via_clipboard(
    target_hwnd: isize,
    is_terminal: bool,
) -> std::result::Result<String, String> {
    if target_hwnd == 0 {
        return Ok(String::new());
    }
    ensure_foreground(HWND(target_hwnd as *mut _));
    wait_for_modifiers_released();

    let snapshot = clipboard::capture_snapshot().map_err(|e| e.to_string())?;
    let cleared_seq = clipboard::clear_clipboard().map_err(|e| e.to_string())?;

    if is_terminal {
        send_ctrl_shift_combo(b'C');
    } else {
        send_ctrl_combo(b'C');
    }

    let deadline = Instant::now() + Duration::from_millis(180);
    let mut copied_seq = cleared_seq;
    while Instant::now() < deadline {
        let now_seq = clipboard::sequence_number();
        if now_seq != cleared_seq {
            copied_seq = now_seq;
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }

    let text = if copied_seq != cleared_seq {
        clipboard::read_unicode_text()
            .map_err(|e| e.to_string())?
            .unwrap_or_default()
    } else {
        String::new()
    };

    let seq_to_check = clipboard::sequence_number();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(60));
        let _ = clipboard::restore_snapshot_if_unchanged(&snapshot, seq_to_check);
    });

    Ok(text)
}

fn read_via_clipboard(
    target_hwnd: isize,
    selection_only: bool,
    lang: Lang,
) -> std::result::Result<String, String> {
    if target_hwnd == 0 {
        return Err(i18n::tr(lang, "未找到目标窗口", "Target window not found").to_owned());
    }
    ensure_foreground(HWND(target_hwnd as *mut _));
    wait_for_modifiers_released();

    let snapshot = clipboard::capture_snapshot().map_err(|e| e.to_string())?;
    let cleared_seq = clipboard::clear_clipboard().map_err(|e| e.to_string())?;

    if !selection_only {
        send_ctrl_combo(b'A');
        thread::sleep(Duration::from_millis(45));
    }
    send_ctrl_combo(b'C');

    let deadline = Instant::now() + Duration::from_millis(360);
    let mut copied_seq = cleared_seq;
    while Instant::now() < deadline {
        let now_seq = clipboard::sequence_number();
        if now_seq != cleared_seq {
            copied_seq = now_seq;
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }

    let text = if copied_seq != cleared_seq {
        clipboard::read_unicode_text()
            .map_err(|e| e.to_string())?
            .unwrap_or_default()
    } else {
        String::new()
    };

    let seq_to_check = clipboard::sequence_number();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(60));
        if let Err(e) = clipboard::restore_snapshot_if_unchanged(&snapshot, seq_to_check) {
            debug!("clipboard restore after read skipped/failed: {e}");
        }
    });

    if text.trim().is_empty() {
        return Err(
            i18n::tr(
                lang,
                "未能从当前输入框读取到文本（请确认光标位于可编辑区域且内容不为空）",
                "Could not read text from the active input box (ensure cursor is in a non-empty editable field).",
            )
            .to_owned(),
        );
    }

    Ok(text)
}

fn write_back_to_target(
    target: &TargetInfo,
    text: &str,
    scope: ReadScope,
    _lang: Lang,
    cached: Option<&CachedTarget>,
) -> std::result::Result<TextChannel, String> {
    let hwnd = HWND(target.hwnd as *mut _);
    ensure_foreground(hwnd);
    wait_for_modifiers_released();

    let is_term = apps::is_terminal_app(&target.process_name);

    // Full-input Channel A: Direct UIA ValuePattern for native non-Chromium controls.
    if scope == ReadScope::FullInput
        && !target.is_chromium_or_electron
        && !is_term
        && let Some(c) = cached
        && c.target_id == target.target_id
        && let Ok(vp) = unsafe {
            c.element
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        }
        && !unsafe { vp.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(true) }
    {
        let bstr = BSTR::from(text);
        if unsafe { vp.SetValue(&bstr).is_ok() }
            && let Ok(actual) = unsafe { vp.CurrentValue() }
        {
            let norm_actual = String::try_from(&actual)
                .unwrap_or_default()
                .replace("\r\n", "\n");
            let norm_expected = text.replace("\r\n", "\n");
            if norm_actual == norm_expected {
                return Ok(TextChannel::Uia);
            }
        }
    }

    // Channel B: Clipboard snapshot + (optional Ctrl+A) + Ctrl+V (or Ctrl+Shift+V for terminals).
    let snapshot = clipboard::capture_snapshot().map_err(|e| e.to_string())?;
    let written_seq = clipboard::write_unicode_text(text).map_err(|e| e.to_string())?;

    ensure_foreground(hwnd);
    if scope == ReadScope::FullInput && !is_term {
        send_ctrl_combo(b'A');
        thread::sleep(Duration::from_millis(45));
    }
    if is_term {
        send_ctrl_shift_combo(b'V');
    } else {
        send_ctrl_combo(b'V');
    }

    // Wait 400ms before restoring so busy Electron/Chromium tabs finish pasting.
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(400));
        if let Err(e) = clipboard::restore_snapshot_if_unchanged(&snapshot, written_seq) {
            debug!("clipboard restore after write skipped/failed: {e}");
        }
    });

    Ok(TextChannel::Clipboard)
}

fn ensure_foreground(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    unsafe {
        let current = GetForegroundWindow();
        if current != hwnd {
            let fg_tid = GetWindowThreadProcessId(current, None);
            let target_tid = GetWindowThreadProcessId(hwnd, None);
            let cur_tid = windows::Win32::System::Threading::GetCurrentThreadId();
            if fg_tid != 0 && fg_tid != cur_tid {
                let _ = windows::Win32::System::Threading::AttachThreadInput(cur_tid, fg_tid, true);
            }
            if target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid {
                let _ =
                    windows::Win32::System::Threading::AttachThreadInput(cur_tid, target_tid, true);
            }
            let _ = SetForegroundWindow(hwnd);
            if fg_tid != 0 && fg_tid != cur_tid {
                let _ =
                    windows::Win32::System::Threading::AttachThreadInput(cur_tid, fg_tid, false);
            }
            if target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid {
                let _ = windows::Win32::System::Threading::AttachThreadInput(
                    cur_tid, target_tid, false,
                );
            }
        }
    }

    let deadline = Instant::now() + Duration::from_millis(160);
    while Instant::now() < deadline {
        if unsafe { GetForegroundWindow() } == hwnd {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(20));
}

fn wait_for_modifiers_released() {
    let deadline = Instant::now() + Duration::from_millis(260);
    while Instant::now() < deadline {
        let ctrl_down = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) < 0 };
        let alt_down = unsafe { GetAsyncKeyState(i32::from(VK_MENU.0)) < 0 };
        let shift_down = unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) < 0 };
        let enter_down = unsafe { GetAsyncKeyState(i32::from(VK_RETURN.0)) < 0 };
        if !ctrl_down && !alt_down && !shift_down && !enter_down {
            break;
        }
        thread::sleep(Duration::from_millis(12));
    }
}

fn send_ctrl_combo(vk: u8) {
    let ctrl_down = [key_input(VK_CONTROL, false)];
    let key_pair = [
        key_input(VIRTUAL_KEY(u16::from(vk)), false),
        key_input(VIRTUAL_KEY(u16::from(vk)), true),
    ];
    let ctrl_up = [key_input(VK_CONTROL, true)];
    unsafe {
        let _ = SendInput(&ctrl_down, size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(8));
    unsafe {
        let _ = SendInput(&key_pair, size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(8));
    unsafe {
        let _ = SendInput(&ctrl_up, size_of::<INPUT>() as i32);
    }
}

fn send_ctrl_shift_combo(vk: u8) {
    let mods_down = [key_input(VK_CONTROL, false), key_input(VK_SHIFT, false)];
    let key_pair = [
        key_input(VIRTUAL_KEY(u16::from(vk)), false),
        key_input(VIRTUAL_KEY(u16::from(vk)), true),
    ];
    let mods_up = [key_input(VK_SHIFT, true), key_input(VK_CONTROL, true)];
    unsafe {
        let _ = SendInput(&mods_down, size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(8));
    unsafe {
        let _ = SendInput(&key_pair, size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(8));
    unsafe {
        let _ = SendInput(&mods_up, size_of::<INPUT>() as i32);
    }
}

fn key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) } as u16;
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                time: 0,
                dwExtraInfo: crate::observer::WANDLET_SYNTHETIC_KEY_TAG,
            },
        },
    }
}
