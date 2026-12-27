//! Single source of truth for application metadata, host classification, and running window lookup.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
use windows::core::BOOL;

use crate::i18n::{self, Lang};
use crate::win_util;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    AiCodingAgent,
    Browser,
    ChatApp,
    General,
}

impl HostKind {
    pub const fn label(self) -> &'static str {
        self.label_localized(Lang::Zh)
    }

    pub const fn label_localized(self, lang: Lang) -> &'static str {
        match self {
            Self::AiCodingAgent => i18n::tr(lang, "AI 编程环境", "AI Coding Environment"),
            Self::Browser => i18n::tr(lang, "浏览器", "Browser"),
            Self::ChatApp => i18n::tr(lang, "即时通讯", "Messaging App"),
            Self::General => i18n::tr(lang, "桌面应用", "Desktop App"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AppMeta {
    pub exe: &'static str,
    pub host_kind: HostKind,
    pub is_chromium: bool,
    pub is_terminal: bool,
    pub default_whitelisted: bool,
    pub is_ai_app: bool,
}

const fn meta(
    exe: &'static str,
    host_kind: HostKind,
    is_chromium: bool,
    is_terminal: bool,
    default_whitelisted: bool,
    is_ai_app: bool,
) -> AppMeta {
    AppMeta {
        exe,
        host_kind,
        is_chromium,
        is_terminal,
        default_whitelisted,
        is_ai_app,
    }
}

pub const APP_CATALOG: &[AppMeta] = &[
    // Browsers
    meta("chrome.exe", HostKind::Browser, true, false, true, false),
    meta("msedge.exe", HostKind::Browser, true, false, true, false),
    meta("firefox.exe", HostKind::Browser, false, false, true, false),
    meta("brave.exe", HostKind::Browser, true, false, true, false),
    meta("arc.exe", HostKind::Browser, true, false, false, false),
    meta("opera.exe", HostKind::Browser, true, false, false, false),
    // Core AI IDEs & agents
    meta("Antigravity.exe", HostKind::AiCodingAgent, true, false, true, false),
    meta("Cursor.exe", HostKind::AiCodingAgent, true, false, true, false),
    meta("Code.exe", HostKind::AiCodingAgent, true, false, true, false),
    meta("Windsurf.exe", HostKind::AiCodingAgent, true, false, true, false),
    meta("Codex.exe", HostKind::AiCodingAgent, true, false, true, false),
    meta("OpenCode.exe", HostKind::AiCodingAgent, true, false, true, false),
    // Extended AI IDEs & VS Code family
    meta("Code - Insiders.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("VSCodium.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("Trae.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("Trae CN.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("Qoder.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("Qoder IDE.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("CodeBuddy.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("CodeBuddy CN.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("Kiro.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("Void.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("Positron.exe", HostKind::AiCodingAgent, true, false, true, true),
    meta("Zed.exe", HostKind::AiCodingAgent, false, false, true, true),
    // JetBrains & Visual Studio
    meta("idea64.exe", HostKind::AiCodingAgent, false, false, true, true),
    meta("pycharm64.exe", HostKind::AiCodingAgent, false, false, true, true),
    meta("webstorm64.exe", HostKind::AiCodingAgent, false, false, true, true),
    meta("clion64.exe", HostKind::AiCodingAgent, false, false, true, true),
    meta("goland64.exe", HostKind::AiCodingAgent, false, false, true, true),
    meta("rustrover64.exe", HostKind::AiCodingAgent, false, false, true, true),
    meta("rider64.exe", HostKind::AiCodingAgent, false, false, true, true),
    meta("phpstorm64.exe", HostKind::AiCodingAgent, false, false, true, true),
    meta("studio64.exe", HostKind::AiCodingAgent, false, false, true, true),
    meta("devenv.exe", HostKind::AiCodingAgent, false, false, true, true),
    // Chat / IM / Knowledge apps
    meta("WeChat.exe", HostKind::ChatApp, false, false, true, false),
    meta("Weixin.exe", HostKind::ChatApp, false, false, true, false),
    meta("QQ.exe", HostKind::ChatApp, false, false, true, false),
    meta("Feishu.exe", HostKind::ChatApp, true, false, true, false),
    meta("Lark.exe", HostKind::ChatApp, true, false, true, false),
    meta("DingTalk.exe", HostKind::ChatApp, true, false, true, false),
    meta("Slack.exe", HostKind::ChatApp, true, false, true, false),
    meta("Discord.exe", HostKind::ChatApp, true, false, true, false),
    meta("Notion.exe", HostKind::General, true, false, true, false),
    meta("Obsidian.exe", HostKind::General, true, false, true, false),
    // AI Desktop clients
    meta("ChatGPT.exe", HostKind::General, true, false, true, false),
    meta("Claude.exe", HostKind::AiCodingAgent, true, false, true, false),
    meta("Kimi.exe", HostKind::General, true, false, true, true),
    meta("Qianwen.exe", HostKind::General, true, false, true, true),
    meta("Qwen.exe", HostKind::General, true, false, true, true),
    meta("MiniMax.exe", HostKind::General, true, false, true, true),
    meta("Doubao.exe", HostKind::General, true, false, true, true),
    meta("Yuanbao.exe", HostKind::General, true, false, true, true),
    meta("DeepSeek.exe", HostKind::General, true, false, true, true),
    meta("Cherry Studio.exe", HostKind::General, true, false, true, true),
    meta("LobeChat.exe", HostKind::General, true, false, true, true),
    meta("Perplexity.exe", HostKind::General, true, false, true, true),
    // Editors & Terminals
    meta("notepad.exe", HostKind::General, false, false, true, false),
    meta("WindowsTerminal.exe", HostKind::AiCodingAgent, false, true, true, false),
    meta("wt.exe", HostKind::AiCodingAgent, false, true, false, false),
    meta("powershell.exe", HostKind::AiCodingAgent, false, true, false, false),
    meta("pwsh.exe", HostKind::AiCodingAgent, false, true, false, false),
    meta("cmd.exe", HostKind::General, false, true, false, false),
    meta("Alacritty.exe", HostKind::AiCodingAgent, false, true, false, false),
    meta("wezterm-gui.exe", HostKind::AiCodingAgent, false, true, false, false),
    meta("conhost.exe", HostKind::General, false, true, false, false),
];

/// Finds catalog metadata by executable name (case-insensitive).
pub fn find_app_meta(process_name: &str) -> Option<&'static AppMeta> {
    let needle = process_name.trim();
    APP_CATALOG
        .iter()
        .find(|m| m.exe.eq_ignore_ascii_case(needle))
}

/// Returns the deduplicated default whitelist derived from `APP_CATALOG`.
pub fn default_whitelist() -> Vec<String> {
    let mut out = Vec::new();
    for m in APP_CATALOG {
        if m.default_whitelisted
            && !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(m.exe))
        {
            out.push(m.exe.to_owned());
        }
    }
    out
}

/// Returns the v5 migration list of AI app executables.
pub fn ai_app_exes() -> Vec<&'static str> {
    APP_CATALOG
        .iter()
        .filter(|m| m.is_ai_app)
        .map(|m| m.exe)
        .collect()
}

/// Classifies the foreground host application into a behavioral category.
pub fn classify_host(process_name: &str, window_title: &str) -> HostKind {
    let t = window_title.to_ascii_lowercase();

    if let Some(m) = find_app_meta(process_name) {
        if m.host_kind == HostKind::Browser {
            if t.contains("claude")
                || t.contains("chatgpt")
                || t.contains("github")
                || t.contains("codex")
            {
                return HostKind::AiCodingAgent;
            }
            return HostKind::Browser;
        }
        return m.host_kind;
    }

    if t.contains("antigravity")
        || t.contains("visual studio code")
        || t.contains("claude code")
        || t.contains("codex")
        || t.contains("opencode")
        || t.contains("cursor")
    {
        return HostKind::AiCodingAgent;
    }

    HostKind::General
}

/// Returns true for Chromium / Electron / WebView2 processes or window classes.
pub fn is_chromium_family(process_name: &str, class_name: &str) -> bool {
    if class_name.to_ascii_lowercase().contains("chrome") {
        return true;
    }
    find_app_meta(process_name).is_some_and(|m| m.is_chromium)
}

/// Returns true for console/terminal apps where raw `Ctrl+A` / `Ctrl+C` can trigger SIGINT or line jumps.
pub fn is_terminal_app(process_name: &str) -> bool {
    find_app_meta(process_name).is_some_and(|m| m.is_terminal)
}

/// Enumerates visible top-level windows and returns sorted, deduplicated executable names (excluding Wandlet).
pub fn list_running_visible_apps() -> Vec<String> {
    let mut apps: Vec<String> = Vec::new();
    // SAFETY: `EnumWindows` invokes `enum_running_apps_proc` synchronously on this thread.
    unsafe {
        let _ = EnumWindows(
            Some(enum_running_apps_proc),
            LPARAM((&mut apps as *mut Vec<String>) as isize),
        );
    }
    apps.sort_by_key(|a| a.to_ascii_lowercase());
    apps.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    apps
}

unsafe extern "system" fn enum_running_apps_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !unsafe { IsWindowVisible(hwnd).as_bool() } {
        return BOOL(1);
    }
    if let Some(proc_name) = win_util::process_name_from_hwnd(hwnd)
        && !proc_name.trim().is_empty()
        && !proc_name.eq_ignore_ascii_case("wandlet.exe")
    {
        // SAFETY: `lparam` points to `apps: Vec<String>` owned by `list_running_visible_apps`.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<String>) };
        if !list.iter().any(|existing| existing.eq_ignore_ascii_case(&proc_name)) {
            list.push(proc_name);
        }
    }
    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_no_duplicate_entries_and_classifies_properly() {
        let wl = default_whitelist();
        assert!(!wl.is_empty());
        let mut lower: Vec<String> = wl.iter().map(|s| s.to_ascii_lowercase()).collect();
        lower.sort();
        let before = lower.len();
        lower.dedup();
        assert_eq!(before, lower.len());

        assert_eq!(classify_host("Antigravity.exe", ""), HostKind::AiCodingAgent);
        assert_eq!(classify_host("chrome.exe", "Google"), HostKind::Browser);
        assert_eq!(
            classify_host("chrome.exe", "GitHub - Wandlet"),
            HostKind::AiCodingAgent
        );
        assert_eq!(classify_host("WeChat.exe", ""), HostKind::ChatApp);
        assert!(is_chromium_family("OpenCode.exe", ""));
        assert!(is_chromium_family("unknown.exe", "Chrome_WidgetWin_1"));
        assert!(!is_chromium_family("notepad.exe", "Edit"));
        assert!(is_terminal_app("WindowsTerminal.exe"));
        assert!(is_terminal_app("pwsh.exe"));
        assert!(!is_terminal_app("Code.exe"));
    }
}
