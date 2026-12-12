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
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EVENT_SYSTEM_FOREGROUND,
    GWLP_USERDATA, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowThreadProcessId,
    KillTimer, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetTimer, SetWindowLongPtrW, TranslateMessage, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_NCCREATE, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

use crate::clipboard;
use crate::config::{self, ApiConfig, AppConfig, LanguageMode};
use crate::context::{self, ContextSnapshot, SessionMemory};
use crate::error::{Result, WandletError};
use crate::i18n::{self, Lang};
use crate::llm::{LlmClient, StreamEvent};
use crate::observer::{
    ObserverHooks, WM_APP_FOREGROUND_OR_FOCUS, WM_APP_KEY_ACTIVITY, WM_APP_LOCATION_CHANGED,
};
use crate::state::{DebounceTracker, KeyActivityKind, compute_popup_rect, compute_wand_rect};
use crate::text_bridge::{BridgeReply, FocusInspectionResult, TargetInfo, TextBridge, TextChannel};
use crate::ui::popup::{
    OptimizerPopup, WM_APP_POPUP_CLEAR_MEMORY, WM_APP_POPUP_CLOSED, WM_APP_POPUP_COPIED,
    WM_APP_POPUP_OPEN_SETTINGS, WM_APP_POPUP_PICK_PROJECT, WM_APP_POPUP_REGENERATE,
    WM_APP_POPUP_REPLACE, WM_APP_POPUP_SELECT_TEMPLATE, WM_APP_POPUP_STOP,
    WM_APP_POPUP_TOGGLE_CLIP_REF, WM_APP_POPUP_TOGGLE_CONTEXT,
};
use crate::ui::settings::{
    SettingsWindow, WM_APP_SETTINGS_CLEAR_USAGE, WM_APP_SETTINGS_CLOSED,
    WM_APP_SETTINGS_FETCH_MODELS, WM_APP_SETTINGS_OPEN_FILE, WM_APP_SETTINGS_OPEN_GITHUB,
    WM_APP_SETTINGS_SAVED, WM_APP_SETTINGS_TEST_CONN,
};
use crate::ui::tray::{
    TRAY_CMD_EXIT, TRAY_CMD_OPEN_CONFIG, TRAY_CMD_OPEN_GITHUB, TRAY_CMD_OPTIMIZE_NOW,
    TRAY_CMD_SETTINGS, TRAY_CMD_TEMPLATE_BASE, TRAY_CMD_TOGGLE_ENABLED, TRAY_CMD_TOGGLE_LANG,
    TrayIcon, WM_APP_TRAY_CALLBACK,
};
use crate::ui::wand::{WM_APP_WAND_CLICKED, WM_APP_WAND_DISMISSED, WandWindow};
use crate::usage::{self, TokenUsage, UsageRecord, UsageStore};
use crate::win_util;

const WM_APP_BRIDGE_REPLY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 60;
const WM_APP_LLM_EVENT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 61;
const WM_APP_CONN_TEST_DONE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 62;
const WM_APP_MODELS_FETCHED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 63;

const HOTKEY_ID: i32 = 1;
const TIMER_DEBOUNCE_ID: usize = 1;

/// Returns the system-wide registered window message ID used by secondary `--settings` invocations.
pub fn open_settings_broadcast_msg() -> u32 {
    unsafe { RegisterWindowMessageW(w!("Wandlet_OpenSettings")) }
}

type ModelsFetchSlot = Arc<Mutex<Option<std::result::Result<Vec<String>, String>>>>;

struct LlmStreamPacket {
    stream_id: u64,
    event: StreamEvent,
}

struct AppController {
    hwnd: HWND,
    config_path: PathBuf,
    usage_path: PathBuf,
    cfg: AppConfig,
    usage_store: UsageStore,
    rt: Runtime,
    llm: LlmClient,
    bridge: TextBridge,
    observer: ObserverHooks,
    tray: TrayIcon,
    wand: WandWindow,
    popup: Option<OptimizerPopup>,
    settings: Option<SettingsWindow>,
    tracker: DebounceTracker,
    debounce_timer_running: bool,
    inspect_req_id: u64,
    eligible_target: Option<TargetInfo>,
    active_target: Option<TargetInfo>,
    active_original_text: String,
    active_channel: TextChannel,
    stream_id: u64,
    stream_abort: Option<AbortHandle>,
    active_stream_started: Option<Instant>,
    active_stream_usage: Option<TokenUsage>,
    active_stream_model: String,
    active_stream_provider: String,
    active_stream_host: String,
    llm_queue: Arc<Mutex<VecDeque<LlmStreamPacket>>>,
    conn_test_result: Arc<Mutex<Option<String>>>,
    models_fetch_result: ModelsFetchSlot,
    hotkey_registered: bool,
    session_memory: SessionMemory,
    window_project_overrides: HashMap<String, PathBuf>,
    app_project_overrides: HashMap<String, PathBuf>,
    popup_context_enabled: bool,
    popup_include_clipboard: bool,
    popup_clipboard_snippet: Option<String>,
    active_context: Option<ContextSnapshot>,
    wand_shown_at: Option<Instant>,
    open_settings_msg: u32,
}

impl AppController {
    fn arm_debounce_timer(&mut self, delay_ms: u32) {
        self.stop_debounce_timer();
        unsafe {
            let _ = SetTimer(
                Some(self.hwnd),
                TIMER_DEBOUNCE_ID,
                delay_ms.max(50),
                None,
            );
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

    fn hide_wand(&mut self) {
        self.wand.hide();
        self.tracker.wand_visible = false;
        self.observer.set_tracked_window(0, false);
    }

    fn register_configured_hotkey(&mut self) {
        if self.hotkey_registered {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID);
            }
            self.hotkey_registered = false;
        }
        match config::parse_hotkey(&self.cfg.trigger.hotkey) {
            Ok(spec) => {
                let ok = unsafe { RegisterHotKey(Some(self.hwnd), HOTKEY_ID, spec.modifiers, spec.vk).is_ok() };
                if ok {
                    self.hotkey_registered = true;
                    info!("Registered global hotkey: {}", self.cfg.trigger.hotkey);
                } else {
                    warn!("Failed to register global hotkey '{}'", self.cfg.trigger.hotkey);
                }
            }
            Err(e) => warn!("Invalid hotkey '{}': {e}", self.cfg.trigger.hotkey),
        }
    }

    fn cancel_active_stream(&mut self) {
        if let Some(handle) = self.stream_abort.take() {
            handle.abort();
        }
        self.stream_id = self.stream_id.wrapping_add(1);
    }

    fn close_popup(&mut self) {
        self.cancel_active_stream();
        self.popup = None;
        self.active_target = None;
        self.active_original_text.clear();
        self.popup_include_clipboard = false;
        self.popup_clipboard_snippet = None;
        self.active_context = None;
    }

    fn override_key_for_target(target: &TargetInfo) -> String {
        format!("{}|hwnd:{}", target.process_name.to_ascii_lowercase(), target.hwnd)
    }

    fn rebuild_active_context(&mut self) {
        let Some(target) = self.active_target.as_ref() else {
            self.active_context = None;
            return;
        };

        let ov_key = Self::override_key_for_target(target);
        let app_key = target.process_name.to_ascii_lowercase();
        let override_dir = self
            .window_project_overrides
            .get(&ov_key)
            .or_else(|| self.app_project_overrides.get(&app_key))
            .map(PathBuf::as_path);
        let clip = if self.popup_include_clipboard {
            self.popup_clipboard_snippet.clone()
        } else {
            None
        };

        let snap = context::build_context_snapshot(
            target,
            &self.cfg.context,
            override_dir,
            &mut self.session_memory,
            clip,
        );
        let lang = i18n::resolve_lang(self.cfg.ui.language);
        let label = snap.capsule_label_localized(self.popup_context_enabled, lang);
        let full_text = if self.popup_context_enabled {
            snap.render_context_block(self.cfg.context.max_context_chars)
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
                &label,
                &full_text,
                hist_count,
            );
        }
    }

    fn open_or_focus_settings(&mut self) {
        if let Some(settings) = &self.settings {
            settings.focus();
            return;
        }
        match SettingsWindow::create(
            self.hwnd,
            self.config_path.clone(),
            self.cfg.clone(),
            self.usage_store.clone(),
        ) {
            Ok(win) => self.settings = Some(win),
            Err(e) => error!("Failed to create settings window: {e}"),
        }
    }

    fn trigger_optimize_from_wand(&mut self) {
        let preferred = self.eligible_target.clone();
        self.hide_wand();
        self.tracker.dismiss_current_burst();
        self.stop_debounce_timer();
        self.bridge.read_text(preferred, self.cfg.filter.clone());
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
        self.hide_wand();
        self.tracker.dismiss_current_burst();
        self.stop_debounce_timer();
        self.bridge.read_text(None, self.cfg.filter.clone());
    }

    fn start_llm_stream(&mut self) {
        self.cancel_active_stream();
        let current_stream_id = self.stream_id;
        let tmpl = self.cfg.active_template();
        let api_cfg = self.cfg.api.clone();
        self.active_stream_started = Some(Instant::now());
        self.active_stream_usage = None;
        self.active_stream_model = api_cfg.model.trim().to_owned();
        self.active_stream_provider = usage::provider_label_from_url(&api_cfg.base_url);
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
            .unwrap_or_else(|| "未知".to_owned());
        let ctx_ref = if self.popup_context_enabled {
            self.active_context.as_ref()
        } else {
            None
        };
        let (system_prompt, user_prompt) = context::compose_prompts(
            &tmpl.system_prompt,
            &self.active_original_text,
            ctx_ref,
            self.cfg.context.max_context_chars,
        );
        let llm = self.llm.clone();
        let queue = Arc::clone(&self.llm_queue);
        let hwnd_raw = self.hwnd.0 as isize;

        if let Some(popup) = &mut self.popup {
            popup.begin_streaming(&tmpl.id);
        }

        let join = self.rt.spawn(async move {
            llm.stream_optimize(&api_cfg, &system_prompt, &user_prompt, |ev| {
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
                            // Re-arm a short one-shot check until IME candidate box closes.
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
                BridgeReply::TextRead { target, result } => {
                    self.close_popup();
                    let anchor = if self.wand.last_rect().is_valid() {
                        self.wand.last_rect()
                    } else {
                        target.input_rect
                    };
                    let popup_rect = compute_popup_rect(
                        anchor,
                        target.work_area,
                        target.dpi,
                        self.cfg.ui.popup_width,
                        self.cfg.ui.popup_height,
                    );

                    match result {
                        Ok((text, channel)) => {
                            self.active_target = Some(target.clone());
                            self.active_original_text = text.clone();
                            self.active_channel = channel;
                            self.popup_context_enabled = self.cfg.context.enabled;
                            self.popup_include_clipboard = false;
                            self.popup_clipboard_snippet = None;

                            match OptimizerPopup::create(
                                self.hwnd,
                                popup_rect,
                                target.dpi,
                                self.cfg.ui.theme,
                                i18n::resolve_lang(self.cfg.ui.language),
                                self.cfg.templates.clone(),
                                self.cfg.ui.active_template.clone(),
                                &text,
                            ) {
                                Ok(p) => {
                                    self.popup = Some(p);
                                    self.rebuild_active_context();
                                    self.start_llm_stream();
                                }
                                Err(e) => error!("Failed to create optimizer popup: {e}"),
                            }
                        }
                        Err(err_msg) => {
                            self.active_target = Some(target.clone());
                            self.active_original_text.clear();
                            if let Ok(mut p) = OptimizerPopup::create(
                                self.hwnd,
                                popup_rect,
                                target.dpi,
                                self.cfg.ui.theme,
                                i18n::resolve_lang(self.cfg.ui.language),
                                self.cfg.templates.clone(),
                                self.cfg.ui.active_template.clone(),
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
                    let usage_opt = self.active_stream_usage.take();
                    if let Some(u) = usage_opt {
                        let latency_ms = self
                            .active_stream_started
                            .take()
                            .map(|t| t.elapsed().as_millis() as u64)
                            .unwrap_or(0);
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
                        });
                        if let Err(e) = self.usage_store.save(&self.usage_path) {
                            warn!("Failed to persist usage stats: {e}");
                        }
                        if let Some(settings) = &self.settings {
                            settings.update_usage(self.usage_store.clone());
                        }
                    }
                    let lang = i18n::resolve_lang(self.cfg.ui.language);
                    let ch = match self.active_channel {
                        TextChannel::Uia => i18n::tr(lang, "UIA 通道", "UIA"),
                        TextChannel::Clipboard => i18n::tr(lang, "剪贴板兼容通道", "Clipboard"),
                    };
                    if let Some(popup) = &mut self.popup {
                        popup.finish_streaming(ch, usage_opt);
                    }
                }
                StreamEvent::Error(err) => {
                    self.stream_abort = None;
                    self.active_stream_started = None;
                    self.active_stream_usage = None;
                    let missing_creds = !self.cfg.api.has_usable_credentials();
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
            TRAY_CMD_TOGGLE_ENABLED => {
                self.cfg.trigger.enabled = !self.cfg.trigger.enabled;
                if !self.cfg.trigger.enabled {
                    self.hide_wand();
                    self.stop_debounce_timer();
                }
                self.tray.update_tooltip(
                    self.cfg.trigger.enabled,
                    i18n::resolve_lang(self.cfg.ui.language),
                );
                let _ = config::save(&self.config_path, &self.cfg);
            }
            TRAY_CMD_TOGGLE_LANG => {
                let cur = i18n::resolve_lang(self.cfg.ui.language);
                self.cfg.ui.language = if cur == Lang::Zh {
                    LanguageMode::En
                } else {
                    LanguageMode::Zh
                };
                let next = i18n::resolve_lang(self.cfg.ui.language);
                self.tray.update_tooltip(self.cfg.trigger.enabled, next);
                let _ = config::save(&self.config_path, &self.cfg);
                if let Some(popup) = &mut self.popup {
                    popup.set_lang(next);
                    self.rebuild_active_context();
                }
                if let Some(settings) = &self.settings {
                    settings.update_language(self.cfg.ui.language);
                }
            }
            TRAY_CMD_SETTINGS => self.open_or_focus_settings(),
            TRAY_CMD_OPEN_CONFIG => win_util::open_file_in_shell(&self.config_path),
            TRAY_CMD_OPEN_GITHUB => win_util::open_url_in_shell(config::GITHUB_REPO_URL),
            TRAY_CMD_EXIT => {
                self.close_popup();
                self.settings = None;
                self.hide_wand();
                unsafe {
                    PostQuitMessage(0);
                }
            }
            id if id >= TRAY_CMD_TEMPLATE_BASE => {
                let idx = id - TRAY_CMD_TEMPLATE_BASE;
                if let Some(t) = self.cfg.templates.get(idx) {
                    self.cfg.ui.active_template = t.id.clone();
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

    let mut ctrl = Box::new(AppController {
        hwnd,
        config_path,
        usage_path,
        cfg,
        usage_store,
        rt,
        llm,
        bridge,
        observer,
        tray,
        wand,
        popup: None,
        settings: None,
        tracker: DebounceTracker::default(),
        debounce_timer_running: false,
        inspect_req_id: 0,
        eligible_target: None,
        active_target: None,
        active_original_text: String::new(),
        active_channel: TextChannel::Clipboard,
        stream_id: 0,
        stream_abort: None,
        active_stream_started: None,
        active_stream_usage: None,
        active_stream_model: String::new(),
        active_stream_provider: String::new(),
        active_stream_host: String::new(),
        llm_queue: Arc::new(Mutex::new(VecDeque::new())),
        conn_test_result: Arc::new(Mutex::new(None)),
        models_fetch_result: Arc::new(Mutex::new(None)),
        hotkey_registered: false,
        session_memory: SessionMemory::default(),
        window_project_overrides: HashMap::new(),
        app_project_overrides: HashMap::new(),
        popup_context_enabled: true,
        popup_include_clipboard: false,
        popup_clipboard_snippet: None,
        active_context: None,
        wand_shown_at: None,
        open_settings_msg: open_settings_broadcast_msg(),
    });
    ctrl.register_configured_hotkey();

    let ctrl_ptr = Box::into_raw(ctrl);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctrl_ptr as isize);
    }
    if open_settings_on_start {
        unsafe {
            (*ctrl_ptr).open_or_focus_settings();
        }
    }

    info!("Wandlet background service started");

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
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
        ctrl.tray.recreate(
            ctrl.cfg.trigger.enabled,
            i18n::resolve_lang(ctrl.cfg.ui.language),
        );
        return LRESULT(0);
    }
    if msg == ctrl.open_settings_msg && msg != 0 {
        ctrl.open_or_focus_settings();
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
                let fg = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0 as isize;
                if fg != popup_hwnd_raw && fg != wand_hwnd_raw {
                    let same_fg = fg != 0 && fg == ctrl.tracker.active_hwnd;
                    // Ignore transient internal EVENT_OBJECT_FOCUS noise within 600ms of showing
                    // the wand inside the same Electron/Chromium window (e.g. IME close / React render).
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
                // Re-inspect smoothly to follow scrolled/moved editor windows.
                ctrl.inspect_req_id = ctrl.inspect_req_id.wrapping_add(1);
                ctrl.bridge.inspect_focus(
                    ctrl.inspect_req_id,
                    target.hwnd,
                    ctrl.cfg.filter.clone(),
                    ctrl.cfg.trigger.min_chars,
                );
            }
            LRESULT(0)
        }
        WM_APP_KEY_ACTIVITY => {
            if ctrl.cfg.trigger.enabled
                && ctrl.popup.is_none()
                && let Some(kind) = KeyActivityKind::from_usize(wparam.0)
            {
                let fg_raw = lparam.0;
                // Cancel any stale in-flight UIA inspection immediately when input changes.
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
                // Strict one-shot debounce: cancel timer immediately upon firing.
                ctrl.stop_debounce_timer();
                let now = Instant::now();
                if ctrl.popup.is_none()
                    && ctrl.tracker.should_trigger(now, &ctrl.cfg.trigger)
                {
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
                    // Win32 SetTimer ticks at ~15.6ms granularity and can fire slightly before
                    // QPC `Instant::now()` reaches `debounce_ms`; re-arm for the remaining delta.
                    let target = Duration::from_millis(ctrl.cfg.trigger.debounce_ms);
                    let elapsed = now.duration_since(last);
                    if elapsed < target {
                        let remain_ms = ((target - elapsed).as_millis().clamp(20, 10_000) as u32)
                            .saturating_add(16);
                        ctrl.arm_debounce_timer(remain_ms);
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
            if let Some(popup) = ctrl.popup.take() {
                let text = popup.current_text();
                let target = ctrl.active_target.take();
                let orig = std::mem::take(&mut ctrl.active_original_text);
                let session_key = ctrl.active_context.take().map(|c| c.session_key);
                ctrl.cancel_active_stream();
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
                    ctrl.bridge.write_text(t, text);
                }
            }
            LRESULT(0)
        }
        WM_APP_POPUP_COPIED => {
            if ctrl.cfg.context.include_session_memory
                && let (Some(popup), Some(ctx)) = (&ctrl.popup, &ctrl.active_context)
            {
                let text = popup.current_text();
                ctrl.session_memory.record(
                    &ctx.session_key,
                    &ctrl.active_original_text,
                    &text,
                    ctrl.cfg.context.max_history_turns,
                );
            }
            LRESULT(0)
        }
        WM_APP_POPUP_TOGGLE_CONTEXT => {
            ctrl.popup_context_enabled = !ctrl.popup_context_enabled;
            ctrl.rebuild_active_context();
            if ctrl.popup.is_some() && !ctrl.active_original_text.trim().is_empty() {
                ctrl.start_llm_stream();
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
            ctrl.rebuild_active_context();
            if ctrl.popup.is_some() && !ctrl.active_original_text.trim().is_empty() {
                ctrl.start_llm_stream();
            }
            LRESULT(0)
        }
        WM_APP_POPUP_PICK_PROJECT => {
            if let Some(popup) = &ctrl.popup {
                popup.set_topmost(false);
                let picked = win_util::pick_folder_dialog(popup.hwnd(), "选择并绑定当前项目根目录");
                popup.set_topmost(true);
                if let (Some(dir), Some(target)) = (picked, &ctrl.active_target) {
                    let key = AppController::override_key_for_target(target);
                    ctrl.app_project_overrides
                        .insert(target.process_name.to_ascii_lowercase(), dir.clone());
                    ctrl.window_project_overrides.insert(key, dir);
                    ctrl.rebuild_active_context();
                    if !ctrl.active_original_text.trim().is_empty() {
                        ctrl.start_llm_stream();
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_POPUP_CLEAR_MEMORY => {
            if let Some(ctx) = &ctrl.active_context {
                ctrl.session_memory.clear(&ctx.session_key);
                ctrl.rebuild_active_context();
            }
            LRESULT(0)
        }
        WM_APP_POPUP_REGENERATE => {
            if ctrl.popup.is_some() && !ctrl.active_original_text.trim().is_empty() {
                ctrl.start_llm_stream();
            }
            LRESULT(0)
        }
        WM_APP_POPUP_STOP => {
            ctrl.cancel_active_stream();
            ctrl.active_stream_started = None;
            ctrl.active_stream_usage = None;
            let stop_msg = i18n::tr(
                i18n::resolve_lang(ctrl.cfg.ui.language),
                "已停止生成",
                "Stopped",
            );
            if let Some(popup) = &mut ctrl.popup {
                popup.finish_streaming(stop_msg, None);
            }
            LRESULT(0)
        }
        WM_APP_POPUP_SELECT_TEMPLATE => {
            let idx = wparam.0;
            if let Some(t) = ctrl.cfg.templates.get(idx) {
                ctrl.cfg.ui.active_template = t.id.clone();
                let _ = config::save(&ctrl.config_path, &ctrl.cfg);
                if ctrl.popup.is_some() && !ctrl.active_original_text.trim().is_empty() {
                    ctrl.start_llm_stream();
                }
            }
            LRESULT(0)
        }
        WM_APP_POPUP_OPEN_SETTINGS => {
            ctrl.close_popup();
            ctrl.open_or_focus_settings();
            LRESULT(0)
        }
        WM_APP_POPUP_CLOSED => {
            ctrl.close_popup();
            LRESULT(0)
        }
        WM_APP_TRAY_CALLBACK => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            if mouse_msg == WM_RBUTTONUP {
                if let Some(cmd) = ctrl.tray.show_context_menu(&ctrl.cfg) {
                    ctrl.handle_tray_command(cmd);
                }
            } else if mouse_msg == WM_LBUTTONUP || mouse_msg == WM_LBUTTONDBLCLK {
                ctrl.open_or_focus_settings();
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_TEST_CONN => {
            let api_box = unsafe { Box::from_raw(wparam.0 as *mut ApiConfig) };
            let llm = ctrl.llm.clone();
            let res_slot = Arc::clone(&ctrl.conn_test_result);
            let hwnd_raw = hwnd.0 as isize;
            ctrl.rt.spawn(async move {
                let msg = match llm.test_connection(&api_box).await {
                    Ok(s) => s,
                    Err(e) => format!("测试失败：{e}"),
                };
                if let Ok(mut guard) = res_slot.lock() {
                    *guard = Some(msg);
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
            let msg_opt = ctrl
                .conn_test_result
                .lock()
                .ok()
                .and_then(|mut g| g.take());
            if let (Some(msg), Some(settings)) = (msg_opt, &ctrl.settings) {
                settings.set_test_status(&msg);
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_FETCH_MODELS => {
            let api_box = unsafe { Box::from_raw(wparam.0 as *mut ApiConfig) };
            let llm = ctrl.llm.clone();
            let res_slot = Arc::clone(&ctrl.models_fetch_result);
            let hwnd_raw = hwnd.0 as isize;
            ctrl.rt.spawn(async move {
                let res = llm.fetch_models(&api_box).await.map_err(|e| e.to_string());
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
            let res_opt = ctrl
                .models_fetch_result
                .lock()
                .ok()
                .and_then(|mut g| g.take());
            if let (Some(res), Some(settings)) = (res_opt, &ctrl.settings) {
                settings.set_models_result(res);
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
            ctrl.register_configured_hotkey();
            let lang = i18n::resolve_lang(ctrl.cfg.ui.language);
            ctrl.tray.update_tooltip(ctrl.cfg.trigger.enabled, lang);
            if !ctrl.cfg.trigger.enabled {
                ctrl.hide_wand();
                ctrl.stop_debounce_timer();
            }
            if let Some(popup) = &mut ctrl.popup {
                popup.set_templates(ctrl.cfg.templates.clone(), &ctrl.cfg.ui.active_template);
                popup.set_lang(lang);
            }
            ctrl.settings = None;
            LRESULT(0)
        }
        WM_APP_SETTINGS_CLOSED => {
            ctrl.settings = None;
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
