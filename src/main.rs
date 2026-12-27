#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::OpenOptions;
use std::path::PathBuf;

use tracing::info;
use tracing_subscriber::EnvFilter;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::CoUninitialize;
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, HWND_BROADCAST, MB_ICONINFORMATION, MB_OK, MessageBoxW, PostMessageW,
};

use wandlet::{app, config, i18n, text_bridge, ui, win_util};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

fn rotate_log_if_needed(path: &PathBuf) {
    if let Ok(meta) = std::fs::metadata(path)
        && meta.len() > MAX_LOG_BYTES
    {
        let backup = path.with_extension("log.1");
        let _ = std::fs::remove_file(&backup);
        let _ = std::fs::rename(path, &backup);
    }
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let log_path = std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|d| PathBuf::from(d).join("Wandlet").join("wandlet.log"));

    if let Some(path) = log_path {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        rotate_log_if_needed(&path);
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_ansi(false)
                .with_writer(file)
                .try_init();
            return;
        }
    }

    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

fn run_diagnose(explicit_config: Option<PathBuf>) -> i32 {
    // Attach parent console when invoked from cmd/PowerShell under windows_subsystem="windows".
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }

    let dpi_ok = win_util::enable_per_monitor_dpi_v2();
    let cfg_path = config::resolve_config_path(explicit_config.as_deref());
    let cfg_res = config::load_or_create(&cfg_path);

    let uia_res = text_bridge::init_uia2_with_timeouts();
    let uia_ok = uia_res.is_ok();
    if let Ok((uia, uia2)) = uia_res {
        drop(uia);
        drop(uia2);
        unsafe {
            CoUninitialize();
        }
    }

    let icon_ok = match ui::create_wand_hicon(32) {
        Ok(icon) => {
            unsafe {
                let _ = DestroyIcon(icon);
            }
            true
        }
        Err(_) => false,
    };

    let (ws_mb, priv_mb) = win_util::current_process_memory_mb();
    let dark = win_util::is_windows_dark_theme();

    println!("Wandlet Diagnostics");
    println!("  PerMonitorV2 DPI : {}", if dpi_ok { "enabled" } else { "already_set_by_manifest" });
    println!("  Windows Dark Mode: {dark}");
    println!("  Config Path      : {}", cfg_path.display());
    match &cfg_res {
        Ok(c) => {
            println!("  Config Status    : ok (model={}, hotkey={}, templates={})", c.api.model, c.trigger.hotkey, c.templates.len());
        }
        Err(e) => {
            println!("  Config Status    : ERROR ({e})");
        }
    }
    println!("  UIA2 (50ms guard): {}", if uia_ok { "ok" } else { "unavailable" });
    println!("  Wand Icon Render : {}", if icon_ok { "ok" } else { "failed" });
    println!("  Memory Footprint : WorkingSet={ws_mb:.2} MB, Private={priv_mb:.2} MB");

    if cfg_res.is_ok() && uia_ok && icon_ok { 0 } else { 1 }
}

fn main() {
    win_util::enable_per_monitor_dpi_v2();

    let mut diagnose = false;
    let mut open_settings_on_start = false;
    let mut explicit_config: Option<PathBuf> = None;

    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let s = arg.to_string_lossy();
        if s == "--diagnose" {
            diagnose = true;
        } else if s == "--settings" {
            open_settings_on_start = true;
        } else if s == "--config"
            && let Some(val) = args.next()
        {
            explicit_config = Some(PathBuf::from(val));
        }
    }

    if diagnose {
        std::process::exit(run_diagnose(explicit_config));
    }

    init_logging();

    let Some(_instance_guard) = win_util::SingleInstanceGuard::try_acquire() else {
        let msg = app::open_settings_broadcast_msg();
        if msg != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND_BROADCAST), msg, WPARAM(0), LPARAM(0));
            }
        }
        return;
    };

    let cfg_path = config::resolve_config_path(explicit_config.as_deref());
    let cfg = match config::load_or_create(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            let lang = i18n::detect_system_lang();
            let body = match lang {
                i18n::Lang::Zh => format!("加载配置失败：{e}\n将使用默认配置启动。"),
                i18n::Lang::En => format!("Failed to load config: {e}\nStarting with defaults."),
            };
            let msg = win_util::to_wide_null(&body);
            let title = win_util::to_wide_null(i18n::tr(lang, "Wandlet 配置提示", "Wandlet Config Notice"));
            unsafe {
                MessageBoxW(
                    None,
                    windows::core::PCWSTR(msg.as_ptr()),
                    windows::core::PCWSTR(title.as_ptr()),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
            config::AppConfig::default()
        }
    };

    info!("Using config file: {}", cfg_path.display());

    if let Err(e) = app::run(cfg_path, cfg, open_settings_on_start) {
        tracing::error!("Fatal error: {e}");
    }
}
