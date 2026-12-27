use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::runtime::Runtime;
use tokio::task::AbortHandle;
use tracing::{error, info, warn};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EVENT_SYSTEM_FOREGROUND,
    GWLP_USERDATA, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
    GetWindowThreadProcessId, IDYES, IsDialogMessageW, KillTimer, MB_ICONINFORMATION,
    MB_ICONWARNING, MB_OK, MB_YESNO, MSG, MessageBoxW, PostMessageW, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, SetTimer, SetWindowLongPtrW, TranslateMessage,
    WM_DESTROY, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCCREATE, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::apps;
use crate::clipboard;
use crate::config::{self, ApiConfig, AppConfig, LanguageMode};
use crate::context::{self, ContextSnapshot, ProjectProfileCache, SessionMemory};
use crate::error::{Result, WandletError};
use crate::history::{self, HistoryStore};
use crate::i18n::{self, Lang};
use crate::llm::{ChatTurn, LlmClient, StreamEvent};
use crate::observer::{
    ObserverHooks, WM_APP_FOREGROUND_OR_FOCUS, WM_APP_KEY_ACTIVITY, WM_APP_LOCATION_CHANGED,
};
use crate::redact::{self, RedactionMap};
use crate::state::{
    DebounceTracker, KeyActivityKind, PixelRect, compute_popup_rect, compute_wand_rect,
};
use crate::text_bridge::{
    BridgeReply, FocusInspectionResult, ReadScope, TargetInfo, TextBridge, TextChannel,
};
use crate::ui::popup::{
    OptimizerPopup, WM_APP_POPUP_CLEAR_MEMORY, WM_APP_POPUP_CLOSED, WM_APP_POPUP_COPIED,
    WM_APP_POPUP_OPEN_SETTINGS, WM_APP_POPUP_PICK_PROJECT, WM_APP_POPUP_REFINE,
    WM_APP_POPUP_REGENERATE, WM_APP_POPUP_REPLACE, WM_APP_POPUP_SELECT_PROFILE,
    WM_APP_POPUP_SELECT_TEMPLATE, WM_APP_POPUP_STOP, WM_APP_POPUP_TOGGLE_CLIP_REF,
    WM_APP_POPUP_TOGGLE_CONTEXT, WM_APP_POPUP_TOGGLE_REDACT,
};
use crate::ui::settings::{
    SettingsTab, SettingsWindow, WM_APP_SETTINGS_CHECK_UPDATE, WM_APP_SETTINGS_CLEAR_USAGE,
    WM_APP_SETTINGS_CLOSED, WM_APP_SETTINGS_FETCH_MODELS, WM_APP_SETTINGS_HISTORY_UPDATED,
    WM_APP_SETTINGS_OPEN_FILE, WM_APP_SETTINGS_OPEN_GITHUB, WM_APP_SETTINGS_SAVED,
    WM_APP_SETTINGS_TEST_CONN,
};
use crate::ui::tray::{
    TRAY_CMD_CHECK_UPDATE, TRAY_CMD_EXIT, TRAY_CMD_HISTORY, TRAY_CMD_OPEN_CONFIG,
    TRAY_CMD_OPEN_GITHUB, TRAY_CMD_OPTIMIZE_NOW, TRAY_CMD_PROFILE_BASE, TRAY_CMD_SETTINGS,
    TRAY_CMD_TEMPLATE_BASE, TRAY_CMD_TOGGLE_ENABLED, TRAY_CMD_TOGGLE_LANG, TRAY_CMD_UNDO_REPLACE,
    TrayIcon, WM_APP_TRAY_CALLBACK,
};
use crate::ui::wand::{WM_APP_WAND_CLICKED, WM_APP_WAND_DISMISSED, WandWindow};
use crate::updater::{self, UpdateInfo};
use crate::usage::{self, TokenUsage, UsageRecord, UsageStore};
use crate::win_util;

const WM_APP_BRIDGE_REPLY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 60;
const WM_APP_LLM_EVENT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 61;
const WM_APP_CONN_TEST_DONE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 62;
const WM_APP_MODELS_FETCHED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 63;
const WM_APP_CONTEXT_READY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 64;
const WM_APP_UPDATE_CHECK_DONE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 65;

const HOTKEY_ID: i32 = 1;
const TIMER_DEBOUNCE_ID: usize = 1;
const TIMER_LOC_SETTLE_ID: usize = 2;
const TIMER_TRAY_RETRY_ID: usize = 3;

static ACTIVE_SETTINGS_HWND: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);

/// Returns the system-wide registered window message ID used by secondary `--settings` invocations.
pub fn open_settings_broadcast_msg() -> u32 {
    unsafe { RegisterWindowMessageW(w!("Wandlet_OpenSettings")) }
}

/// Returns the system-wide registered window message ID used by installer/uninstaller for clean shutdown.
pub fn quit_broadcast_msg() -> u32 {
    unsafe { RegisterWindowMessageW(w!("Wandlet_Quit")) }
}

type ModelsFetchSlot = Arc<Mutex<Option<std::result::Result<Vec<String>, String>>>>;
type ConnTestSlot = Arc<Mutex<Option<std::result::Result<String, String>>>>;
type ContextReadySlot = Arc<Mutex<Option<(u64, ContextSnapshot, bool)>>>;
type UpdateCheckSlot = Arc<Mutex<Option<std::result::Result<UpdateInfo, String>>>>;

struct LlmStreamPacket {
    stream_id: u64,
    event: StreamEvent,
}

struct LastReplacement {
    target: TargetInfo,
    scope: ReadScope,
    original_text: String,
}

struct AppController {
    hwnd: HWND,
    config_path: PathBuf,
    usage_path: PathBuf,
    history_path: PathBuf,
    cfg: AppConfig,
    usage_store: UsageStore,
    history_store: HistoryStore,
    rt: Runtime,
    llm: LlmClient,
    bridge: TextBridge,
    observer: ObserverHooks,
    tray: TrayIcon,
    tray_retry_left: u8,
    wand: WandWindow,
    popup: Option<OptimizerPopup>,
    settings: Option<SettingsWindow>,
    tracker: DebounceTracker,
    debounce_timer_running: bool,
    loc_timer_running: bool,
    inspect_req_id: u64,
    context_req_id: u64,
    last_trigger_wand_rect: Option<PixelRect>,
    eligible_target: Option<TargetInfo>,
    active_target: Option<TargetInfo>,
    active_scope: ReadScope,
    active_original_text: String,
    active_channel: TextChannel,
    active_profile_id: String,
    active_profile_api: ApiConfig,
    active_template_id: String,
    active_redaction: Option<RedactionMap>,
    refinement_turns: Vec<ChatTurn>,
    last_replacement: Option<LastReplacement>,
    stream_id: u64,
    stream_abort: Option<AbortHandle>,
    active_stream_started: Option<Instant>,
    active_stream_usage: Option<TokenUsage>,
    active_stream_model: String,
    active_stream_provider: String,
    active_stream_host: String,
    active_stream_api: ApiConfig,
    llm_queue: Arc<Mutex<VecDeque<LlmStreamPacket>>>,
    conn_test_result: ConnTestSlot,
    models_fetch_result: ModelsFetchSlot,
    context_ready_slot: ContextReadySlot,
    update_check_slot: UpdateCheckSlot,
    hotkey_registered: bool,
    profile_cache: ProjectProfileCache,
    session_memory: SessionMemory,
    window_project_overrides: HashMap<String, PathBuf>,
    app_project_overrides: HashMap<String, PathBuf>,
    popup_context_enabled: bool,
    popup_include_clipboard: bool,
    popup_redact_enabled: bool,
    popup_clipboard_snippet: Option<String>,
    active_context: Option<ContextSnapshot>,
    wand_shown_at: Option<Instant>,
    open_settings_msg: u32,
    quit_msg: u32,
}

impl AppController {
    fn lang(&self) -> Lang {
        i18n::resolve_lang(self.cfg.ui.language)
    }

    fn arm_debounce_timer(&mut self, delay_ms: u32) {
        self.stop_debounce_timer();
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_DEBOUNCE_ID, delay_ms.max(50), None);
        }
        self.debounce_timer_running = true;
    }

    fn stop_debounce_timer(&mut self) {
        if self.debounce_timer_running {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_DEBOUNCE_ID);
            }
            self.debounce_timer_running = false;
        }
    }

    fn arm_loc_settle_timer(&mut self) {
        if self.loc_timer_running {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_LOC_SETTLE_ID);
            }
        }
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_LOC_SETTLE_ID, 100, None);
        }
        self.loc_timer_running = true;
    }

    fn stop_loc_settle_timer(&mut self) {
        if self.loc_timer_running {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_LOC_SETTLE_ID);
            }
            self.loc_timer_running = false;
        }
    }

    fn hide_wand(&mut self) {
        self.wand.hide();
        self.tracker.wand_visible = false;
        self.observer.set_tracked_window(0, false);
        self.stop_loc_settle_timer();
    }

    fn register_configured_hotkey(&mut self) -> std::result::Result<(), String> {
        if self.hotkey_registered {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID);
            }
            self.hotkey_registered = false;
        }
        match config::parse_hotkey(&self.cfg.trigger.hotkey) {
            Ok(spec) => {
                let ok = unsafe {
                    RegisterHotKey(Some(self.hwnd), HOTKEY_ID, spec.modifiers, spec.vk).is_ok()
                };
                if ok {
                    self.hotkey_registered = true;
                    info!("Registered global hotkey: {}", self.cfg.trigger.hotkey);
                    Ok(())
                } else {
                    let msg = match self.lang() {
                        Lang::Zh => format!(
                            "全局热键「{}」注册失败（可能已被其他软件占用），请在设置中更换。",
                            self.cfg.trigger.hotkey
                        ),
                        Lang::En => format!(
                            "Failed to register hotkey '{}' (may conflict with another app).",
                            self.cfg.trigger.hotkey
                        ),
                    };
                    warn!("{msg}");
                    Err(msg)
                }
            }
            Err(e) => {
                let msg = format!("Invalid hotkey '{}': {e}", self.cfg.trigger.hotkey);
                warn!("{msg}");
                Err(msg)
            }
        }
    }

    fn cancel_active_stream(&mut self) {
        if let Some(handle) = self.stream_abort.take() {
            handle.abort();
        }
        self.stream_id = self.stream_id.wrapping_add(1);
    }

    fn persist_popup_size(&mut self) {
        if let Some(popup) = &self.popup {
            let (lw, lh) = popup.logical_size();
            let cw = lw.clamp(420, 1200);
            let ch = lh.clamp(320, 960);
            if (cw - self.cfg.ui.popup_width).abs() > 4
                || (ch - self.cfg.ui.popup_height).abs() > 4
            {
                self.cfg.ui.popup_width = cw;
                self.cfg.ui.popup_height = ch;
                let _ = config::save(&self.config_path, &self.cfg);
            }
        }
    }

    fn close_popup(&mut self) {
        self.persist_popup_size();
        self.cancel_active_stream();
        self.context_req_id = self.context_req_id.wrapping_add(1);
        self.popup = None;
        self.active_target = None;
        self.active_original_text.clear();
        self.active_redaction = None;
        self.refinement_turns.clear();
        self.popup_include_clipboard = false;
        self.popup_clipboard_snippet = None;
        self.active_context = None;
    }

    fn override_key_for_target(target: &TargetInfo) -> String {
        format!(
            "{}|hwnd:{}",
            target.process_name.to_ascii_lowercase(),
            target.hwnd
        )
    }

    fn sync_settings_hwnd(&self) {
        let raw = self.settings.as_ref().map(|s| s.hwnd().0 as isize).unwrap_or(0);
        ACTIVE_SETTINGS_HWND.store(raw, std::sync::atomic::Ordering::Release);
    }

    fn open_or_focus_settings(&mut self, tab: SettingsTab) {
        if let Some(settings) = &self.settings {
            settings.switch_tab(tab);
            settings.focus();
            return;
        }
        match SettingsWindow::create(
            self.hwnd,
            self.config_path.clone(),
            self.cfg.clone(),
            self.usage_store.clone(),
            self.history_store.clone(),
            tab,
        ) {
            Ok(win) => {
                self.settings = Some(win);
                self.sync_settings_hwnd();
            }
            Err(e) => error!("Failed to create settings window: {e}"),
        }
    }

    fn schedule_context_build(&mut self, start_stream_when_ready: bool) {
        let Some(target) = self.active_target.clone() else {
            return;
        };
        self.context_req_id = self.context_req_id.wrapping_add(1);
        let req_id = self.context_req_id;

        let ov_key = Self::override_key_for_target(&target);
        let app_key = target.process_name.to_ascii_lowercase();
        let override_dir = self
            .window_project_overrides
            .get(&ov_key)
            .or_else(|| self.app_project_overrides.get(&app_key))
            .cloned();
        let clip = if self.popup_include_clipboard {
            self.popup_clipboard_snippet.clone()
        } else {
            None
        };
        let hints = context::parse_window_title_hints(&target.process_name, &target.window_title);
        let approx_key = context::compute_session_key(&target, override_dir.as_deref(), &hints);
        let recent_turns = if self.cfg.context.include_session_memory {
            self.session_memory
                .recent_turns(&approx_key, self.cfg.context.max_history_turns)
        } else {
            Vec::new()
        };

        // Immediately display lightweight Layer 1 snapshot on the UI thread (zero blocking I/O).
        let layer1 = context::ContextSnapshot::layer1_only(&target, recent_turns.clone(), clip.clone());
        let lang = self.lang();
        if let Some(popup) = &mut self.popup {
            popup.update_context_ui(
                self.popup_context_enabled,
                self.popup_include_clipboard,
                self.popup_redact_enabled,
                &layer1.capsule_label_localized(self.popup_context_enabled, lang),
                &layer1.render_context_block_localized(self.cfg.context.max_context_chars, lang),
                layer1.recent_turns.len(),
            );
        }
        self.active_context = Some(layer1);

        let ctx_cfg = self.cfg.context.clone();
        let cache = self.profile_cache.clone();
        let slot = Arc::clone(&self.context_ready_slot);
        let hwnd_raw = self.hwnd.0 as isize;

        // Run filesystem/git probe off the UI thread so `WH_KEYBOARD_LL` never stalls.
        self.rt.spawn(async move {
            let snap_res = tokio::time::timeout(
                Duration::from_millis(600),
                tokio::task::spawn_blocking(move || {
                    context::build_context_snapshot_cached(
                        &target,
                        &ctx_cfg,
                        override_dir.as_deref(),
                        &cache,
                        recent_turns,
                        clip,
                    )
                }),
            )
            .await;

            if let Ok(Ok(snap)) = snap_res {
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some((req_id, snap, start_stream_when_ready));
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_APP_CONTEXT_READY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            } else if start_stream_when_ready {
                // Still trigger streaming even if slow disk/git timed out.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_APP_CONTEXT_READY,
                        WPARAM(req_id as usize),
                        LPARAM(1),
                    );
                }
            }
        });
    }

    fn apply_context_to_popup(&mut self, snap: ContextSnapshot) {
        let lang = self.lang();
        let label = snap.capsule_label_localized(self.popup_context_enabled, lang);
        let full_text = if self.popup_context_enabled {
            snap.render_context_block_localized(self.cfg.context.max_context_chars, lang)
        } else {
            i18n::tr(
                lang,
                "上下文感知已临时关闭（本轮仅发送原始提示词）",
                "Context awareness is disabled (only raw prompt sent)",
            )
            .to_owned()
        };
        let hist_count = snap.recent_turns.len();
        self.active_context = Some(snap);
        if let Some(popup) = &mut self.popup {
            popup.update_context_ui(
                self.popup_context_enabled,
                self.popup_include_clipboard,
                self.popup_redact_enabled,
                &label,
                &full_text,
                hist_count,
            );
        }
    }

    fn trigger_optimize_from_wand(&mut self) {
        let preferred = self.eligible_target.clone();
        self.last_trigger_wand_rect = if self.wand.is_visible() && self.wand.last_rect().is_valid() {
            Some(self.wand.last_rect())
        } else {
            None
        };
        self.hide_wand();
        self.tracker.dismiss_current_burst();
        self.stop_debounce_timer();
        let lang = self.lang();
        self.bridge.read_text(preferred, self.cfg.filter.clone(), false, lang);
    }

    fn trigger_optimize_from_hotkey(&mut self) {
        if self.popup.is_some() {
            return;
        }
        let fg = unsafe { GetForegroundWindow() };
        if !fg.is_invalid() {
            let mut fg_pid = 0u32;
            unsafe {
                let _ = GetWindowThreadProcessId(fg, Some(&mut fg_pid));
            }
            if fg_pid == std::process::id() {
                return;
            }
        }
        self.last_trigger_wand_rect = None;
        self.hide_wand();
        self.tracker.dismiss_current_burst();
        self.stop_debounce_timer();
        let lang = self.lang();
        let selection_first = self.cfg.trigger.selection_first;
        self.bridge
            .read_text(None, self.cfg.filter.clone(), selection_first, lang);
    }

    fn active_template_prompt(&self) -> (String, String) {
        if let Some(t) = self
            .cfg
            .templates
            .iter()
            .find(|t| t.id == self.active_template_id)
        {
            (t.id.clone(), t.system_prompt.clone())
        } else {
            let t = self.cfg.active_template();
            (t.id, t.system_prompt)
        }
    }

    fn start_llm_stream(&mut self, refine_instruction: Option<String>) {
        self.cancel_active_stream();
        let current_stream_id = self.stream_id;
        let (tmpl_id, tmpl_sys) = self.active_template_prompt();
        let api_cfg = self.active_profile_api.clone();
        let lang = self.lang();

        self.active_stream_started = Some(Instant::now());
        self.active_stream_usage = None;
        self.active_stream_model = api_cfg.model.trim().to_owned();
        self.active_stream_provider = usage::provider_label_from_url(&api_cfg.base_url);
        self.active_stream_api = api_cfg.clone();
        self.active_stream_host = self
            .active_target
            .as_ref()
            .map(|t| {
                t.process_name
                    .strip_suffix(".exe")
                    .or_else(|| t.process_name.strip_suffix(".EXE"))
                    .unwrap_or(&t.process_name)
                    .to_owned()
            })
            .unwrap_or_else(|| i18n::tr(lang, "未知", "Unknown").to_owned());

        let (orig_to_send, redaction_map) = if self.popup_redact_enabled {
            let (masked, map) = redact::redact_sensitive(&self.active_original_text);
            (masked, (!map.is_empty()).then_some(map))
        } else {
            (self.active_original_text.clone(), None)
        };
        self.active_redaction = redaction_map;
        let has_redactions = self.active_redaction.is_some();

        let mut ctx_clone = if self.popup_context_enabled {
            self.active_context.clone()
        } else {
            None
        };
        if self.popup_redact_enabled
            && let Some(ref mut c) = ctx_clone
            && let Some(ref clip) = c.clipboard_ref
        {
            let (masked_clip, _clip_map) = redact::redact_sensitive(clip);
            c.clipboard_ref = Some(masked_clip);
        }

        let (system_prompt, user_prompt) = context::compose_prompts_localized(
            &tmpl_sys,
            &orig_to_send,
            ctx_clone.as_ref(),
            self.cfg.context.max_context_chars,
            lang,
            has_redactions,
        );

        let turns = if let Some(instruction) = refine_instruction {
            let current_draft = self
                .popup
                .as_ref()
                .map(OptimizerPopup::current_text)
                .unwrap_or_default();
            if current_draft.trim().is_empty() {
                vec![ChatTurn::user(user_prompt)]
            } else {
                let mut conv = vec![
                    ChatTurn::user(user_prompt),
                    ChatTurn::assistant(current_draft),
                    ChatTurn::user(instruction),
                ];
                self.refinement_turns = conv.clone();
                // Keep conversation compact.
                if conv.len() > 7 {
                    let excess = conv.len() - 7;
                    conv.drain(1..=excess);
                }
                conv
            }
        } else {
            self.refinement_turns.clear();
            vec![ChatTurn::user(user_prompt)]
        };

        let llm = self.llm.clone();
        let queue = Arc::clone(&self.llm_queue);
        let hwnd_raw = self.hwnd.0 as isize;

        if let Some(popup) = &mut self.popup {
            popup.begin_streaming(&tmpl_id);
        }

        let join = self.rt.spawn(async move {
            llm.stream_messages(&api_cfg, &system_prompt, &turns, lang, |ev| {
                if let Ok(mut guard) = queue.lock() {
                    guard.push_back(LlmStreamPacket {
                        stream_id: current_stream_id,
                        event: ev,
                    });
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_APP_LLM_EVENT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            })
            .await;
        });

        self.stream_abort = Some(join.abort_handle());
    }

    fn record_history(&mut self, optimized: &str) {
        if !self.cfg.history.enabled || optimized.trim().is_empty() {
            return;
        }
        let (ts, date, time_hms, _) = usage::local_now();
        let host = self
            .active_target
            .as_ref()
            .map(|t| {
                t.process_name
                    .strip_suffix(".exe")
                    .or_else(|| t.process_name.strip_suffix(".EXE"))
                    .unwrap_or(&t.process_name)
                    .to_owned()
            })
            .unwrap_or_default();
        self.history_store.record(
            ts,
            date,
            time_hms,
            host,
            self.active_template_id.clone(),
            self.active_profile_api.model.clone(),
            self.active_original_text.clone(),
            optimized.to_owned(),
            self.cfg.history.max_entries,
        );
        if let Err(e) = self.history_store.save(&self.history_path) {
            warn!("Failed to persist history: {e}");
        }
        if let Some(settings) = &self.settings {
            settings.update_history(self.history_store.clone());
        }
    }

    fn trigger_update_check(&mut self) {
        let http = self.llm.http_client().clone();
        let slot = Arc::clone(&self.update_check_slot);
        let hwnd_raw = self.hwnd.0 as isize;
        self.rt.spawn(async move {
            let res = updater::check_latest_release(&http)
                .await
                .map_err(|e| e.to_string());
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(res);
            }
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    WM_APP_UPDATE_CHECK_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    fn handle_bridge_replies(&mut self) {
        for reply in self.bridge.drain_replies() {
            match reply {
                BridgeReply::FocusInspected(res) => match res {
                    FocusInspectionResult::Eligible { req_id, target } => {
                        if req_id != self.inspect_req_id
                            || self.popup.is_some()
                            || self.tracker.dismissed_for_burst
                            || !self.cfg.trigger.enabled
                        {
                            continue;
                        }
                        let wand_rect = compute_wand_rect(
                            target.input_rect,
                            target.work_area,
                            target.dpi,
                            self.cfg.trigger.wand_position,
                        );
                        info!(
                            "Showing magic wand at ({}, {}) {}x{} for {}",
                            wand_rect.left,
                            wand_rect.top,
                            wand_rect.width(),
                            wand_rect.height(),
                            target.process_name
                        );
                        self.observer.set_tracked_window(target.hwnd, true);
                        self.eligible_target = Some(target);
                        self.tracker.wand_visible = true;
                        self.wand_shown_at = Some(Instant::now());
                        self.wand.show_at(wand_rect);
                        self.stop_debounce_timer();
                    }
                    FocusInspectionResult::ImeComposing { req_id } => {
                        if req_id == self.inspect_req_id {
                            self.tracker.last_key_at = Some(Instant::now());
                            self.arm_debounce_timer(350);
                        }
                    }
                    FocusInspectionResult::NotEligible { req_id } => {
                        if req_id == self.inspect_req_id {
                            self.eligible_target = None;
                            self.hide_wand();
                            self.stop_debounce_timer();
                        }
                    }
                },
                BridgeReply::TextRead {
                    target,
                    scope,
                    result,
                } => {
                    self.close_popup();
                    let anchor = self
                        .last_trigger_wand_rect
                        .take()
                        .unwrap_or(target.input_rect);
                    let popup_rect = compute_popup_rect(
                        anchor,
                        target.work_area,
                        target.dpi,
                        self.cfg.ui.popup_width,
                        self.cfg.ui.popup_height,
                    );
                    let lang = self.lang();

                    match result {
                        Ok((text, channel)) => {
                            let host_kind = apps::classify_host(&target.process_name, &target.window_title);
                            let (tmpl_id, prof_api, prof_id, _prof_name) =
                                self.cfg.resolve_route_for_host(&target.process_name, host_kind);

                            self.active_target = Some(target.clone());
                            self.active_scope = scope;
                            self.active_original_text = text.clone();
                            self.active_channel = channel;
                            self.active_template_id = tmpl_id.clone();
                            self.active_profile_id = prof_id.clone();
                            self.active_profile_api = prof_api;
                            self.popup_context_enabled = self.cfg.context.enabled;
                            self.popup_redact_enabled = self.cfg.privacy.redact_secrets;
                            self.popup_include_clipboard = false;
                            self.popup_clipboard_snippet = None;

                            match OptimizerPopup::create(
                                self.hwnd,
                                popup_rect,
                                target.dpi,
                                self.cfg.ui.theme,
                                lang,
                                self.cfg.templates.clone(),
                                tmpl_id,
                                self.cfg.profiles.clone(),
                                prof_id,
                                scope,
                                &text,
                            ) {
                                Ok(p) => {
                                    self.popup = Some(p);
                                    self.schedule_context_build(true);
                                }
                                Err(e) => error!("Failed to create optimizer popup: {e}"),
                            }
                        }
                        Err(err_msg) => {
                            self.active_target = Some(target.clone());
                            self.active_scope = ReadScope::FullInput;
                            self.active_original_text.clear();
                            self.active_template_id = self.cfg.ui.active_template.clone();
                            self.active_profile_id = self.cfg.active_profile.clone();
                            self.active_profile_api = self.cfg.api.clone();
                            if let Ok(mut p) = OptimizerPopup::create(
                                self.hwnd,
                                popup_rect,
                                target.dpi,
                                self.cfg.ui.theme,
                                lang,
                                self.cfg.templates.clone(),
                                self.cfg.ui.active_template.clone(),
                                self.cfg.profiles.clone(),
                                self.cfg.active_profile.clone(),
                                ReadScope::FullInput,
                                "",
                            ) {
                                p.show_error(&err_msg, false);
                                self.popup = Some(p);
                            }
                        }
                    }
                }
                BridgeReply::TextWritten { result } => match result {
                    Ok(channel) => info!("Replaced text via {channel:?}"),
                    Err(e) => warn!("Failed to write optimized text back: {e}"),
                },
            }
        }
    }

    fn handle_llm_events(&mut self) {
        let packets: Vec<LlmStreamPacket> = {
            let Ok(mut guard) = self.llm_queue.lock() else {
                return;
            };
            guard.drain(..).collect()
        };

        for pkt in packets {
            if pkt.stream_id != self.stream_id {
                continue;
            }
            if self.popup.is_none() && !matches!(pkt.event, StreamEvent::Usage(_)) {
                continue;
            }
            match pkt.event {
                StreamEvent::Thinking(chars) => {
                    if let Some(popup) = &mut self.popup {
                        popup.set_thinking(chars);
                    }
                }
                StreamEvent::Delta(delta) => {
                    if let Some(popup) = &mut self.popup {
                        popup.append_delta(&delta);
                    }
                }
                StreamEvent::Usage(u) => {
                    self.active_stream_usage = Some(u);
                }
                StreamEvent::Done => {
                    self.stream_abort = None;
                    // Restore redacted secret placeholders locally before user inspects/replaces.
                    let mut restored_count = 0usize;
                    if let (Some(map), Some(popup)) = (&self.active_redaction, &mut self.popup) {
                        let raw = popup.current_text();
                        let restored = map.restore(&raw);
                        if restored != raw {
                            restored_count = map.len();
                            popup.replace_editor_text(&restored);
                        }
                    }

                    let usage_opt = self.active_stream_usage.take();
                    if let Some(u) = usage_opt {
                        let latency_ms = self
                            .active_stream_started
                            .take()
                            .map(|t| t.elapsed().as_millis() as u64)
                            .unwrap_or(0);
                        let est_cost = usage::estimate_cost(
                            u.prompt_tokens,
                            u.completion_tokens,
                            self.active_stream_api.input_price_per_1m,
                            self.active_stream_api.output_price_per_1m,
                        );
                        let (ts, date, time_hms, hour) = usage::local_now();
                        self.usage_store.record(UsageRecord {
                            timestamp_unix: ts,
                            date,
                            time_hms,
                            hour,
                            provider: self.active_stream_provider.clone(),
                            model: self.active_stream_model.clone(),
                            host_app: self.active_stream_host.clone(),
                            prompt_tokens: u.prompt_tokens,
                            completion_tokens: u.completion_tokens,
                            total_tokens: u.total_tokens,
                            estimated: u.estimated,
                            latency_ms,
                            estimated_cost: est_cost,
                            currency: self.active_stream_api.currency.clone(),
                        });
                        if let Err(e) = self.usage_store.save(&self.usage_path) {
                            warn!("Failed to persist usage stats: {e}");
                        }
                        if let Some(settings) = &self.settings {
                            settings.update_usage(self.usage_store.clone());
                        }
                    }
                    let lang = self.lang();
                    let ch = match self.active_channel {
                        TextChannel::Uia => i18n::tr(lang, "UIA 通道", "UIA"),
                        TextChannel::Clipboard => i18n::tr(lang, "剪贴板兼容通道", "Clipboard"),
                    };
                    if let Some(popup) = &mut self.popup {
                        popup.finish_streaming(ch, usage_opt, restored_count);
                    }
                }
                StreamEvent::Error(err) => {
                    self.stream_abort = None;
                    self.active_stream_started = None;
                    self.active_stream_usage = None;
                    let missing_creds = !self.active_profile_api.has_usable_credentials();
                    if let Some(popup) = &mut self.popup {
                        popup.show_error(&err, missing_creds);
                    }
                }
            }
        }
    }

    fn handle_tray_command(&mut self, cmd: usize) {
        match cmd {
            TRAY_CMD_OPTIMIZE_NOW => self.trigger_optimize_from_hotkey(),
            TRAY_CMD_UNDO_REPLACE => {
                if let Some(prev) = self.last_replacement.take() {
                    let lang = self.lang();
                    self.bridge
                        .write_text(prev.target, prev.original_text, prev.scope, lang);
                }
            }
            TRAY_CMD_TOGGLE_ENABLED => {
                self.cfg.trigger.enabled = !self.cfg.trigger.enabled;
                if !self.cfg.trigger.enabled {
                    self.hide_wand();
                    self.stop_debounce_timer();
                }
                self.tray.update_tooltip(self.cfg.trigger.enabled, self.lang());
                let _ = config::save(&self.config_path, &self.cfg);
            }
            TRAY_CMD_TOGGLE_LANG => {
                let cur = self.lang();
                self.cfg.ui.language = if cur == Lang::Zh {
                    LanguageMode::En
                } else {
                    LanguageMode::Zh
                };
                let next = self.lang();
                self.tray.update_tooltip(self.cfg.trigger.enabled, next);
                let _ = config::save(&self.config_path, &self.cfg);
                if let Some(popup) = &mut self.popup {
                    popup.set_lang(next);
                    if let Some(ctx) = self.active_context.clone() {
                        self.apply_context_to_popup(ctx);
                    }
                }
                if let Some(settings) = &self.settings {
                    settings.update_language(self.cfg.ui.language);
                }
            }
            TRAY_CMD_HISTORY => self.open_or_focus_settings(SettingsTab::History),
            TRAY_CMD_SETTINGS => self.open_or_focus_settings(SettingsTab::Api),
            TRAY_CMD_CHECK_UPDATE => self.trigger_update_check(),
            TRAY_CMD_OPEN_CONFIG => win_util::open_file_in_shell(&self.config_path),
            TRAY_CMD_OPEN_GITHUB => win_util::open_url_in_shell(config::GITHUB_REPO_URL),
            TRAY_CMD_EXIT => {
                self.close_popup();
                self.settings = None;
                self.sync_settings_hwnd();
                self.hide_wand();
                unsafe {
                    PostQuitMessage(0);
                }
            }
            id if id >= TRAY_CMD_PROFILE_BASE => {
                let idx = id - TRAY_CMD_PROFILE_BASE;
                if let Some(p) = self.cfg.profiles.get(idx).cloned() {
                    self.cfg.set_active_profile(&p.id);
                    let _ = config::save(&self.config_path, &self.cfg);
                    self.active_profile_id = p.id.clone();
                    self.active_profile_api = p.api;
                    if let Some(popup) = &mut self.popup {
                        popup.set_profiles(self.cfg.profiles.clone(), &self.active_profile_id);
                    }
                }
            }
            id if (TRAY_CMD_TEMPLATE_BASE..TRAY_CMD_PROFILE_BASE).contains(&id) => {
                let idx = id - TRAY_CMD_TEMPLATE_BASE;
                if let Some(t) = self.cfg.templates.get(idx) {
                    self.cfg.ui.active_template = t.id.clone();
                    self.active_template_id = t.id.clone();
                    let _ = config::save(&self.config_path, &self.cfg);
                    if let Some(popup) = &mut self.popup {
                        popup.set_templates(self.cfg.templates.clone(), &self.cfg.ui.active_template);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Drop for AppController {
    fn drop(&mut self) {
        self.cancel_active_stream();
        self.stop_debounce_timer();
        self.stop_loc_settle_timer();
        ACTIVE_SETTINGS_HWND.store(0, std::sync::atomic::Ordering::Release);
        if self.hotkey_registered {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID);
            }
            self.hotkey_registered = false;
        }
    }
}

/// Runs the Wandlet background agent and native Win32 message loop until exit.
pub fn run(config_path: PathBuf, cfg: AppConfig, open_settings_on_start: bool) -> Result<()> {
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let need_com_uninit = com_hr.is_ok();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("wandlet-tokio")
        .enable_all()
        .build()
        .map_err(|e| WandletError::Config(format!("failed to start tokio runtime: {e}")))?;

    let llm = LlmClient::new()?;

    let hinstance = unsafe { GetModuleHandleW(None) }.map_err(|e| WandletError::Win32 {
        context: "GetModuleHandleW",
        source: e,
    })?;
    let class_name = w!("Wandlet_ControllerWindow");
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(controller_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassExW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name,
            w!("WandletController"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .map_err(|e| WandletError::Win32 {
        context: "CreateWindowExW(Controller)",
        source: e,
    })?;

    let bridge = TextBridge::spawn(hwnd, WM_APP_BRIDGE_REPLY);
    let observer = ObserverHooks::install(hwnd)?;
    let tray = TrayIcon::create(hwnd, cfg.trigger.enabled, i18n::resolve_lang(cfg.ui.language))?;
    let wand = WandWindow::create(hwnd)?;

    let usage_path = usage::usage_file_path_for_config(&config_path);
    let usage_store = UsageStore::load(&usage_path);
    let history_path = history::history_file_path_for_config(&config_path);
    let history_store = HistoryStore::load(&history_path);

    let init_prof_id = cfg.active_profile.clone();
    let init_prof_api = cfg.api.clone();
    let init_tmpl_id = cfg.ui.active_template.clone();

    let mut ctrl = Box::new(AppController {
        hwnd,
        config_path,
        usage_path,
        history_path,
        cfg,
        usage_store,
        history_store,
        rt,
        llm,
        bridge,
        observer,
        tray,
        tray_retry_left: 0,
        wand,
        popup: None,
        settings: None,
        tracker: DebounceTracker::default(),
        debounce_timer_running: false,
        loc_timer_running: false,
        inspect_req_id: 0,
        context_req_id: 0,
        last_trigger_wand_rect: None,
        eligible_target: None,
        active_target: None,
        active_scope: ReadScope::FullInput,
        active_original_text: String::new(),
        active_channel: TextChannel::Clipboard,
        active_profile_id: init_prof_id,
        active_profile_api: init_prof_api,
        active_template_id: init_tmpl_id,
        active_redaction: None,
        refinement_turns: Vec::new(),
        last_replacement: None,
        stream_id: 0,
        stream_abort: None,
        active_stream_started: None,
        active_stream_usage: None,
        active_stream_model: String::new(),
        active_stream_provider: String::new(),
        active_stream_host: String::new(),
        active_stream_api: ApiConfig::default(),
        llm_queue: Arc::new(Mutex::new(VecDeque::new())),
        conn_test_result: Arc::new(Mutex::new(None)),
        models_fetch_result: Arc::new(Mutex::new(None)),
        context_ready_slot: Arc::new(Mutex::new(None)),
        update_check_slot: Arc::new(Mutex::new(None)),
        hotkey_registered: false,
        profile_cache: ProjectProfileCache::default(),
        session_memory: SessionMemory::default(),
        window_project_overrides: HashMap::new(),
        app_project_overrides: HashMap::new(),
        popup_context_enabled: true,
        popup_include_clipboard: false,
        popup_redact_enabled: false,
        popup_clipboard_snippet: None,
        active_context: None,
        wand_shown_at: None,
        open_settings_msg: open_settings_broadcast_msg(),
        quit_msg: quit_broadcast_msg(),
    });
    let _ = ctrl.register_configured_hotkey();

    let ctrl_ptr = Box::into_raw(ctrl);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctrl_ptr as isize);
    }
    if open_settings_on_start {
        unsafe {
            (*ctrl_ptr).open_or_focus_settings(SettingsTab::Api);
        }
    }

    info!("Wandlet background service started");

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            // Enable Tab / Shift+Tab / Esc dialog navigation only when Settings is active.
            let settings_raw = ACTIVE_SETTINGS_HWND.load(std::sync::atomic::Ordering::Acquire);
            if settings_raw != 0 {
                let s_hwnd = HWND(settings_raw as *mut _);
                if GetActiveWindow() == s_hwnd && IsDialogMessageW(s_hwnd, &msg).as_bool() {
                    continue;
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(ctrl_ptr));
        let _ = DestroyWindow(hwnd);
        if need_com_uninit {
            CoUninitialize();
        }
    }

    Ok(())
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppController;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let ctrl = unsafe { &mut *ptr };

    if msg == ctrl.tray.taskbar_created_msg() && msg != 0 {
        if !ctrl.tray.try_add_once(ctrl.cfg.trigger.enabled, ctrl.lang()) {
            ctrl.tray_retry_left = 5;
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_TRAY_RETRY_ID, 200, None);
            }
        }
        return LRESULT(0);
    }
    if msg == ctrl.open_settings_msg && msg != 0 {
        ctrl.open_or_focus_settings(SettingsTab::Api);
        return LRESULT(0);
    }
    if msg == ctrl.quit_msg && msg != 0 {
        ctrl.close_popup();
        ctrl.settings = None;
        ctrl.sync_settings_hwnd();
        ctrl.hide_wand();
        unsafe {
            PostQuitMessage(0);
        }
        return LRESULT(0);
    }

    match msg {
        WM_APP_FOREGROUND_OR_FOCUS => {
            let event = wparam.0 as u32;
            let target_raw = lparam.0;
            let popup_hwnd_raw = ctrl.popup.as_ref().map(|p| p.hwnd().0 as isize).unwrap_or(0);
            let wand_hwnd_raw = ctrl.wand.hwnd().0 as isize;
            if target_raw != hwnd.0 as isize
                && target_raw != popup_hwnd_raw
                && target_raw != wand_hwnd_raw
            {
                let fg = unsafe { GetForegroundWindow() }.0 as isize;
                if fg != popup_hwnd_raw && fg != wand_hwnd_raw {
                    let same_fg = fg != 0 && fg == ctrl.tracker.active_hwnd;
                    let recent_wand_in_same_win = same_fg
                        && event != EVENT_SYSTEM_FOREGROUND
                        && ctrl
                            .wand_shown_at
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(600));
                    if !recent_wand_in_same_win {
                        ctrl.hide_wand();
                        ctrl.eligible_target = None;
                        if fg != ctrl.tracker.active_hwnd {
                            ctrl.tracker.reset_for_window(fg);
                            ctrl.stop_debounce_timer();
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_LOCATION_CHANGED => {
            if ctrl.wand.is_visible()
                && ctrl.cfg.trigger.enabled
                && let Some(target) = ctrl.eligible_target.as_ref()
                && lparam.0 == 0
                && wparam.0 as isize == target.hwnd
            {
                // Debounce rapid drag/scroll events so UIA is queried only after movement settles.
                ctrl.arm_loc_settle_timer();
            }
            LRESULT(0)
        }
        WM_APP_KEY_ACTIVITY => {
            if ctrl.cfg.trigger.enabled
                && ctrl.popup.is_none()
                && let Some(kind) = KeyActivityKind::from_usize(wparam.0)
            {
                let fg_raw = lparam.0;
                ctrl.inspect_req_id = ctrl.inspect_req_id.wrapping_add(1);
                ctrl.tracker.record_key(fg_raw, kind, Instant::now());
                if kind == KeyActivityKind::NavigationOrCancel {
                    ctrl.hide_wand();
                    ctrl.stop_debounce_timer();
                } else {
                    ctrl.hide_wand();
                    let eligible_for_timer = ctrl.tracker.last_key_at.is_some()
                        && !ctrl.tracker.dismissed_for_burst
                        && ctrl.tracker.burst_chars >= 1
                        && (!ctrl.cfg.trigger.only_after_delimiter || ctrl.tracker.saw_delimiter);
                    if eligible_for_timer {
                        let delay_ms = (ctrl.cfg.trigger.debounce_ms.clamp(200, 10_000) as u32)
                            .saturating_add(20);
                        ctrl.arm_debounce_timer(delay_ms);
                    } else {
                        ctrl.stop_debounce_timer();
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_DEBOUNCE_ID {
                ctrl.stop_debounce_timer();
                let now = Instant::now();
                if ctrl.popup.is_none() && ctrl.tracker.should_trigger(now, &ctrl.cfg.trigger) {
                    ctrl.inspect_req_id = ctrl.inspect_req_id.wrapping_add(1);
                    ctrl.bridge.inspect_focus(
                        ctrl.inspect_req_id,
                        ctrl.tracker.active_hwnd,
                        ctrl.cfg.filter.clone(),
                        ctrl.cfg.trigger.min_chars,
                    );
                } else if ctrl.popup.is_none()
                    && ctrl.cfg.trigger.enabled
                    && !ctrl.tracker.dismissed_for_burst
                    && !ctrl.tracker.ime_active
                    && ctrl.tracker.burst_chars >= 1
                    && (!ctrl.cfg.trigger.only_after_delimiter || ctrl.tracker.saw_delimiter)
                    && let Some(last) = ctrl.tracker.last_key_at
                {
                    let target = Duration::from_millis(ctrl.cfg.trigger.debounce_ms);
                    let elapsed = now.duration_since(last);
                    if elapsed < target {
                        let remain_ms = ((target - elapsed).as_millis().clamp(20, 10_000) as u32)
                            .saturating_add(16);
                        ctrl.arm_debounce_timer(remain_ms);
                    }
                }
            } else if wparam.0 == TIMER_LOC_SETTLE_ID {
                ctrl.stop_loc_settle_timer();
                if ctrl.wand.is_visible()
                    && ctrl.cfg.trigger.enabled
                    && let Some(target) = ctrl.eligible_target.as_ref()
                {
                    ctrl.inspect_req_id = ctrl.inspect_req_id.wrapping_add(1);
                    ctrl.bridge.inspect_focus(
                        ctrl.inspect_req_id,
                        target.hwnd,
                        ctrl.cfg.filter.clone(),
                        ctrl.cfg.trigger.min_chars,
                    );
                }
            } else if wparam.0 == TIMER_TRAY_RETRY_ID {
                if ctrl.tray.try_add_once(ctrl.cfg.trigger.enabled, ctrl.lang())
                    || ctrl.tray_retry_left <= 1
                {
                    ctrl.tray_retry_left = 0;
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_TRAY_RETRY_ID);
                    }
                } else {
                    ctrl.tray_retry_left -= 1;
                }
            }
            LRESULT(0)
        }
        WM_APP_CONTEXT_READY => {
            if lparam.0 == 1 {
                let req_id = wparam.0 as u64;
                if req_id == ctrl.context_req_id && ctrl.popup.is_some() {
                    ctrl.start_llm_stream(None);
                }
            } else {
                let payload = ctrl.context_ready_slot.lock().ok().and_then(|mut g| g.take());
                if let Some((req_id, snap, should_stream)) = payload
                    && req_id == ctrl.context_req_id
                    && ctrl.popup.is_some()
                {
                    ctrl.apply_context_to_popup(snap);
                    if should_stream && !ctrl.active_original_text.trim().is_empty() {
                        ctrl.start_llm_stream(None);
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_BRIDGE_REPLY => {
            ctrl.handle_bridge_replies();
            LRESULT(0)
        }
        WM_APP_LLM_EVENT => {
            ctrl.handle_llm_events();
            LRESULT(0)
        }
        WM_APP_WAND_CLICKED => {
            ctrl.trigger_optimize_from_wand();
            LRESULT(0)
        }
        WM_APP_WAND_DISMISSED => {
            ctrl.hide_wand();
            ctrl.tracker.dismiss_current_burst();
            ctrl.stop_debounce_timer();
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_ID {
                ctrl.trigger_optimize_from_hotkey();
            }
            LRESULT(0)
        }
        WM_APP_POPUP_REPLACE => {
            ctrl.persist_popup_size();
            if let Some(popup) = ctrl.popup.take() {
                let text = popup.current_text();
                let target = ctrl.active_target.take();
                let scope = ctrl.active_scope;
                let orig = std::mem::take(&mut ctrl.active_original_text);
                let session_key = ctrl.active_context.take().map(|c| c.session_key);
                ctrl.cancel_active_stream();
                ctrl.active_redaction = None;
                ctrl.refinement_turns.clear();
                ctrl.popup_include_clipboard = false;
                ctrl.popup_clipboard_snippet = None;
                drop(popup);
                if let Some(t) = target
                    && !text.trim().is_empty()
                {
                    if ctrl.cfg.context.include_session_memory
                        && let Some(key) = session_key
                    {
                        ctrl.session_memory.record(
                            &key,
                            &orig,
                            &text,
                            ctrl.cfg.context.max_history_turns,
                        );
                    }
                    ctrl.active_original_text = orig.clone();
                    ctrl.active_target = Some(t.clone());
                    ctrl.record_history(&text);
                    ctrl.active_target = None;
                    ctrl.active_original_text.clear();

                    ctrl.last_replacement = Some(LastReplacement {
                        target: t.clone(),
                        scope,
                        original_text: orig,
                    });
                    let lang = ctrl.lang();
                    ctrl.bridge.write_text(t, text, scope, lang);
                }
            }
            LRESULT(0)
        }
        WM_APP_POPUP_COPIED => {
            if let (Some(popup), Some(ctx)) = (&ctrl.popup, &ctrl.active_context) {
                let text = popup.current_text();
                if ctrl.cfg.context.include_session_memory {
                    ctrl.session_memory.record(
                        &ctx.session_key,
                        &ctrl.active_original_text,
                        &text,
                        ctrl.cfg.context.max_history_turns,
                    );
                }
                ctrl.record_history(&text);
            }
            LRESULT(0)
        }
        WM_APP_POPUP_TOGGLE_CONTEXT => {
            ctrl.popup_context_enabled = !ctrl.popup_context_enabled;
            ctrl.schedule_context_build(true);
            LRESULT(0)
        }
        WM_APP_POPUP_TOGGLE_REDACT => {
            ctrl.popup_redact_enabled = !ctrl.popup_redact_enabled;
            if let Some(ctx) = ctrl.active_context.clone() {
                ctrl.apply_context_to_popup(ctx);
            }
            if ctrl.popup.is_some() && !ctrl.active_original_text.trim().is_empty() {
                ctrl.start_llm_stream(None);
            }
            LRESULT(0)
        }
        WM_APP_POPUP_TOGGLE_CLIP_REF => {
            if ctrl.popup_include_clipboard {
                ctrl.popup_include_clipboard = false;
                ctrl.popup_clipboard_snippet = None;
            } else if let Ok(Some(clip_txt)) = clipboard::read_unicode_text() {
                let trimmed = clip_txt.trim();
                if !trimmed.is_empty() && trimmed != ctrl.active_original_text.trim() {
                    ctrl.popup_include_clipboard = true;
                    ctrl.popup_clipboard_snippet = Some(trimmed.to_owned());
                }
            }
            ctrl.schedule_context_build(true);
            LRESULT(0)
        }
        WM_APP_POPUP_PICK_PROJECT => {
            let lang = ctrl.lang();
            if let Some(popup) = &ctrl.popup {
                popup.set_topmost(false);
                let picked = win_util::pick_folder_dialog(
                    popup.hwnd(),
                    i18n::tr(lang, "选择并绑定当前项目根目录", "Bind Project Root Folder"),
                );
                popup.set_topmost(true);
                if let (Some(dir), Some(target)) = (picked, &ctrl.active_target) {
                    let key = AppController::override_key_for_target(target);
                    ctrl.app_project_overrides
                        .insert(target.process_name.to_ascii_lowercase(), dir.clone());
                    ctrl.window_project_overrides.insert(key, dir);
                    ctrl.schedule_context_build(true);
                }
            }
            LRESULT(0)
        }
        WM_APP_POPUP_CLEAR_MEMORY => {
            if let Some(ctx) = &ctrl.active_context {
                ctrl.session_memory.clear(&ctx.session_key);
                ctrl.schedule_context_build(false);
            }
            LRESULT(0)
        }
        WM_APP_POPUP_REGENERATE => {
            if ctrl.popup.is_some() && !ctrl.active_original_text.trim().is_empty() {
                ctrl.start_llm_stream(None);
            }
            LRESULT(0)
        }
        WM_APP_POPUP_REFINE => {
            let instruction = unsafe { *Box::from_raw(wparam.0 as *mut String) };
            if ctrl.popup.is_some() && !instruction.trim().is_empty() {
                ctrl.start_llm_stream(Some(instruction));
            }
            LRESULT(0)
        }
        WM_APP_POPUP_STOP => {
            ctrl.cancel_active_stream();
            ctrl.active_stream_started = None;
            ctrl.active_stream_usage = None;
            let stop_msg = i18n::tr(ctrl.lang(), "已停止生成", "Stopped");
            if let Some(popup) = &mut ctrl.popup {
                popup.finish_streaming(stop_msg, None, 0);
            }
            LRESULT(0)
        }
        WM_APP_POPUP_SELECT_TEMPLATE => {
            let idx = wparam.0;
            if let Some(t) = ctrl.cfg.templates.get(idx) {
                ctrl.active_template_id = t.id.clone();
                ctrl.cfg.ui.active_template = t.id.clone();
                let _ = config::save(&ctrl.config_path, &ctrl.cfg);
                if ctrl.popup.is_some() && !ctrl.active_original_text.trim().is_empty() {
                    ctrl.start_llm_stream(None);
                }
            }
            LRESULT(0)
        }
        WM_APP_POPUP_SELECT_PROFILE => {
            let idx = wparam.0;
            if let Some(p) = ctrl.cfg.profiles.get(idx).cloned() {
                ctrl.active_profile_id = p.id.clone();
                ctrl.active_profile_api = p.api;
                if let Some(popup) = &mut ctrl.popup {
                    popup.set_profiles(ctrl.cfg.profiles.clone(), &ctrl.active_profile_id);
                }
                if !ctrl.active_original_text.trim().is_empty() {
                    ctrl.start_llm_stream(None);
                }
            }
            LRESULT(0)
        }
        WM_APP_POPUP_OPEN_SETTINGS => {
            ctrl.close_popup();
            ctrl.open_or_focus_settings(SettingsTab::Api);
            LRESULT(0)
        }
        WM_APP_POPUP_CLOSED => {
            ctrl.close_popup();
            LRESULT(0)
        }
        WM_APP_TRAY_CALLBACK => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            if mouse_msg == WM_RBUTTONUP {
                let has_undo = ctrl.last_replacement.is_some();
                if let Some(cmd) = ctrl.tray.show_context_menu(&ctrl.cfg, has_undo) {
                    ctrl.handle_tray_command(cmd);
                }
            } else if mouse_msg == WM_LBUTTONUP || mouse_msg == WM_LBUTTONDBLCLK {
                ctrl.open_or_focus_settings(SettingsTab::Api);
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_TEST_CONN => {
            let api_box = unsafe { Box::from_raw(wparam.0 as *mut ApiConfig) };
            let llm = ctrl.llm.clone();
            let lang = ctrl.lang();
            let res_slot = Arc::clone(&ctrl.conn_test_result);
            let hwnd_raw = hwnd.0 as isize;
            ctrl.rt.spawn(async move {
                let res = llm
                    .test_connection_localized(&api_box, lang)
                    .await
                    .map_err(|e| e.to_string());
                if let Ok(mut guard) = res_slot.lock() {
                    *guard = Some(res);
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_APP_CONN_TEST_DONE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
            LRESULT(0)
        }
        WM_APP_CONN_TEST_DONE => {
            let res_opt = ctrl.conn_test_result.lock().ok().and_then(|mut g| g.take());
            if let (Some(res), Some(settings)) = (res_opt, &ctrl.settings) {
                settings.set_test_status(res);
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_FETCH_MODELS => {
            let api_box = unsafe { Box::from_raw(wparam.0 as *mut ApiConfig) };
            let llm = ctrl.llm.clone();
            let lang = ctrl.lang();
            let res_slot = Arc::clone(&ctrl.models_fetch_result);
            let hwnd_raw = hwnd.0 as isize;
            ctrl.rt.spawn(async move {
                let res = llm
                    .fetch_models_localized(&api_box, lang)
                    .await
                    .map_err(|e| e.to_string());
                if let Ok(mut guard) = res_slot.lock() {
                    *guard = Some(res);
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_APP_MODELS_FETCHED,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
            LRESULT(0)
        }
        WM_APP_MODELS_FETCHED => {
            let res_opt = ctrl.models_fetch_result.lock().ok().and_then(|mut g| g.take());
            if let (Some(res), Some(settings)) = (res_opt, &ctrl.settings) {
                settings.set_models_result(res);
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_CHECK_UPDATE => {
            ctrl.trigger_update_check();
            LRESULT(0)
        }
        WM_APP_UPDATE_CHECK_DONE => {
            let res_opt = ctrl.update_check_slot.lock().ok().and_then(|mut g| g.take());
            let lang = ctrl.lang();
            if let Some(res) = res_opt {
                match res {
                    Ok(info) if info.has_update => {
                        let summary = match lang {
                            Lang::Zh => format!(
                                "发现新版本 {}（当前 {}）\n\n{}\n\n是否打开 GitHub 下载页面？",
                                info.latest_version, info.current_version, info.notes_summary
                            ),
                            Lang::En => format!(
                                "Update available: {} (current {})\n\n{}\n\nOpen GitHub Releases page?",
                                info.latest_version, info.current_version, info.notes_summary
                            ),
                        };
                        if let Some(s) = &ctrl.settings {
                            s.set_update_status(Ok(match lang {
                                Lang::Zh => format!("发现新版本 {}", info.latest_version),
                                Lang::En => format!("New version: {}", info.latest_version),
                            }));
                        }
                        let msg_w = win_util::to_wide_null(&summary);
                        let cap_w = win_util::to_wide_null(i18n::tr(lang, "检查更新", "Update Available"));
                        let ans = unsafe {
                            MessageBoxW(None, PCWSTR(msg_w.as_ptr()), PCWSTR(cap_w.as_ptr()), MB_YESNO | MB_ICONINFORMATION)
                        };
                        if ans == IDYES {
                            win_util::open_url_in_shell(&info.release_url);
                        }
                    }
                    Ok(info) => {
                        let msg = match lang {
                            Lang::Zh => format!("当前已是最新版本（{}）", info.current_version),
                            Lang::En => format!("You're up to date ({})", info.current_version),
                        };
                        if let Some(s) = &ctrl.settings {
                            s.set_update_status(Ok(msg.clone()));
                        } else {
                            let mw = win_util::to_wide_null(&msg);
                            let cw = win_util::to_wide_null(i18n::tr(lang, "检查更新", "Check Updates"));
                            unsafe {
                                MessageBoxW(None, PCWSTR(mw.as_ptr()), PCWSTR(cw.as_ptr()), MB_OK | MB_ICONINFORMATION);
                            }
                        }
                    }
                    Err(e) => {
                        let msg = match lang {
                            Lang::Zh => format!("检查更新失败：{e}"),
                            Lang::En => format!("Update check failed: {e}"),
                        };
                        if let Some(s) = &ctrl.settings {
                            s.set_update_status(Err(msg));
                        } else {
                            let mw = win_util::to_wide_null(&msg);
                            let cw = win_util::to_wide_null(i18n::tr(lang, "检查更新", "Check Updates"));
                            unsafe {
                                MessageBoxW(None, PCWSTR(mw.as_ptr()), PCWSTR(cw.as_ptr()), MB_OK | MB_ICONWARNING);
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_HISTORY_UPDATED => {
            let new_hist = unsafe { *Box::from_raw(wparam.0 as *mut HistoryStore) };
            ctrl.history_store = new_hist;
            if let Err(e) = ctrl.history_store.save(&ctrl.history_path) {
                warn!("Failed to save history update: {e}");
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_CLEAR_USAGE => {
            ctrl.usage_store.clear();
            if let Err(e) = ctrl.usage_store.save(&ctrl.usage_path) {
                warn!("Failed to persist cleared usage stats: {e}");
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_OPEN_FILE => {
            win_util::open_file_in_shell(&ctrl.config_path);
            LRESULT(0)
        }
        WM_APP_SETTINGS_OPEN_GITHUB => {
            win_util::open_url_in_shell(config::GITHUB_REPO_URL);
            LRESULT(0)
        }
        WM_APP_SETTINGS_SAVED => {
            let new_cfg = unsafe { *Box::from_raw(wparam.0 as *mut AppConfig) };
            ctrl.cfg = new_cfg;
            ctrl.active_profile_id = ctrl.cfg.active_profile.clone();
            ctrl.active_profile_api = ctrl.cfg.api.clone();
            let hotkey_res = ctrl.register_configured_hotkey();
            let lang = ctrl.lang();
            ctrl.tray.update_tooltip(ctrl.cfg.trigger.enabled, lang);
            if !ctrl.cfg.trigger.enabled {
                ctrl.hide_wand();
                ctrl.stop_debounce_timer();
            }
            if let Some(popup) = &mut ctrl.popup {
                popup.set_templates(ctrl.cfg.templates.clone(), &ctrl.cfg.ui.active_template);
                popup.set_profiles(ctrl.cfg.profiles.clone(), &ctrl.cfg.active_profile);
                popup.set_lang(lang);
            }
            ctrl.settings = None;
            ctrl.sync_settings_hwnd();
            if let Err(err_msg) = hotkey_res {
                let mw = win_util::to_wide_null(&err_msg);
                let cw = win_util::to_wide_null(i18n::tr(lang, "热键冲突提示", "Hotkey Conflict"));
                unsafe {
                    MessageBoxW(None, PCWSTR(mw.as_ptr()), PCWSTR(cw.as_ptr()), MB_OK | MB_ICONWARNING);
                }
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_CLOSED => {
            ctrl.settings = None;
            ctrl.sync_settings_hwnd();
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
