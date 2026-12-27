use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_DOWN, VK_END,
    VK_ESCAPE, VK_F1, VK_F12, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE,
    VK_TAB, VK_UP,
};

use crate::apps::{self, HostKind};
use crate::crypto;
use crate::error::{Result, WandletError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WandPosition {
    #[default]
    BottomRight,
    TopRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FilterMode {
    #[default]
    Whitelist,
    Blacklist,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LanguageMode {
    #[default]
    Auto,
    Zh,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApiProtocol {
    #[default]
    #[serde(alias = "openai")]
    OpenAi,
    Anthropic,
    Gemini,
}

impl ApiProtocol {
    pub const fn label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Gemini => "Gemini",
        }
    }
}

fn default_currency() -> String {
    "$".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiConfig {
    pub protocol: ApiProtocol,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: f32,
    pub timeout_secs: u64,
    pub custom_headers: BTreeMap<String, String>,
    pub input_price_per_1m: f64,
    pub output_price_per_1m: f64,
    #[serde(default = "default_currency")]
    pub currency: String,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            protocol: ApiProtocol::OpenAi,
            base_url: "https://api.openai.com/v1".to_owned(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_owned(),
            temperature: 0.4,
            timeout_secs: 60,
            custom_headers: BTreeMap::new(),
            input_price_per_1m: 0.0,
            output_price_per_1m: 0.0,
            currency: default_currency(),
        }
    }
}

impl ApiConfig {
    /// Returns the configured API key, or falls back to provider-appropriate environment variables.
    pub fn effective_api_key(&self) -> Option<String> {
        let trimmed = self.api_key.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }

        if let Ok(v) = std::env::var("WANDLET_API_KEY") {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_owned());
            }
        }

        let lower_url = self.base_url.to_ascii_lowercase();
        if (self.protocol == ApiProtocol::Anthropic || lower_url.contains("anthropic"))
            && let Ok(v) = std::env::var("ANTHROPIC_API_KEY")
        {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_owned());
            }
        }

        if (self.protocol == ApiProtocol::Gemini || lower_url.contains("generativelanguage"))
            && let Ok(v) = std::env::var("GEMINI_API_KEY")
        {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_owned());
            }
        }

        if lower_url.contains("deepseek")
            && let Ok(v) = std::env::var("DEEPSEEK_API_KEY")
        {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_owned());
            }
        }

        if let Ok(v) = std::env::var("OPENAI_API_KEY") {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_owned());
            }
        }

        None
    }

    /// Returns true for local endpoints (e.g. Ollama / LM Studio) that often do not require an API key.
    pub fn is_local_endpoint(&self) -> bool {
        let lower = self.base_url.to_ascii_lowercase();
        lower.contains("://127.0.0.1")
            || lower.contains("://localhost")
            || lower.contains("://[::1]")
    }

    /// Checks whether an API request can be attempted without prompting for missing key.
    pub fn has_usable_credentials(&self) -> bool {
        self.effective_api_key().is_some()
            || self.is_local_endpoint()
            || self
                .custom_headers
                .keys()
                .any(|k| {
                    let kl = k.to_ascii_lowercase();
                    kl == "api-key" || kl == "x-api-key" || kl == "authorization" || kl == "x-goog-api-key"
                })
    }

    /// Formats `custom_headers` as `Key: Value` lines for the Settings UI editor.
    pub fn format_custom_headers(&self) -> String {
        self.custom_headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Parses `Key: Value` lines from the Settings UI editor into `custom_headers`.
    pub fn parse_custom_headers(raw: &str) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                if !key.is_empty() && !val.is_empty() {
                    map.insert(key.to_owned(), val.to_owned());
                }
            }
        }
        map
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiProfile {
    pub id: String,
    pub name: String,
    pub api: ApiConfig,
}

pub const DEFAULT_DEBOUNCE_MS: u64 = 1000;
pub const MIN_DEBOUNCE_MS: u64 = 200;
pub const MAX_DEBOUNCE_MS: u64 = 10_000;
pub const DEFAULT_MIN_CHARS: usize = 1;

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TriggerConfig {
    pub enabled: bool,
    pub debounce_ms: u64,
    pub min_chars: usize,
    pub hotkey: String,
    pub wand_position: WandPosition,
    pub only_after_delimiter: bool,
    #[serde(default = "default_true")]
    pub selection_first: bool,
}

impl Default for TriggerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            debounce_ms: DEFAULT_DEBOUNCE_MS,
            min_chars: DEFAULT_MIN_CHARS,
            hotkey: "Alt+E".to_owned(),
            wand_position: WandPosition::BottomRight,
            only_after_delimiter: false,
            selection_first: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterConfig {
    pub mode: FilterMode,
    pub whitelist: Vec<String>,
    pub blacklist: Vec<String>,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            mode: FilterMode::Whitelist,
            whitelist: default_whitelist(),
            blacklist: default_blacklist(),
        }
    }
}

impl FilterConfig {
    /// Checks case-insensitively whether the given process executable name is eligible.
    pub fn matches_process(&self, proc_name: &str) -> bool {
        let needle = proc_name.trim();
        if needle.is_empty() {
            return false;
        }
        if needle.eq_ignore_ascii_case("wandlet.exe") {
            return false;
        }
        match self.mode {
            FilterMode::Whitelist => self
                .whitelist
                .iter()
                .any(|entry| entry.trim().eq_ignore_ascii_case(needle)),
            FilterMode::Blacklist => !self
                .blacklist
                .iter()
                .any(|entry| entry.trim().eq_ignore_ascii_case(needle)),
            FilterMode::All => true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextConfig {
    pub enabled: bool,
    pub workspace_roots: Vec<String>,
    pub pinned_project_dir: String,
    pub include_git_focus: bool,
    pub include_session_memory: bool,
    pub max_history_turns: usize,
    pub max_context_chars: usize,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            workspace_roots: Vec::new(),
            pinned_project_dir: String::new(),
            include_git_focus: true,
            include_session_memory: true,
            max_history_turns: 4,
            max_context_chars: 1600,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyConfig {
    pub encrypt_api_keys: bool,
    pub redact_secrets: bool,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            encrypt_api_keys: true,
            redact_secrets: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryConfig {
    pub enabled: bool,
    pub max_entries: usize,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries: 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRouteRule {
    pub process_name: String,
    #[serde(default)]
    pub template_id: Option<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RoutingConfig {
    pub auto_route_template: bool,
    pub app_rules: Vec<AppRouteRule>,
}

impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            auto_route_template: true,
            app_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub theme: ThemeMode,
    pub language: LanguageMode,
    pub popup_width: i32,
    pub popup_height: i32,
    pub active_template: String,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            language: LanguageMode::Auto,
            popup_width: 560,
            popup_height: 430,
            active_template: "structured".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptTemplate {
    pub id: String,
    pub name: String,
    pub system_prompt: String,
}

pub const CURRENT_SCHEMA_VERSION: u32 = 6;

/// Public GitHub repository URL opened by the in-app Star CTA.
pub const GITHUB_REPO_URL: &str = "https://github.com/xuasas/Wandlet";

const fn legacy_schema_version() -> u32 {
    0
}

fn empty_profiles() -> Vec<ApiProfile> {
    Vec::new()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default = "legacy_schema_version")]
    pub schema_version: u32,
    pub active_profile: String,
    pub api: ApiConfig,
    #[serde(default = "empty_profiles")]
    pub profiles: Vec<ApiProfile>,
    pub trigger: TriggerConfig,
    pub filter: FilterConfig,
    pub context: ContextConfig,
    pub privacy: PrivacyConfig,
    pub history: HistoryConfig,
    pub routing: RoutingConfig,
    pub ui: UiConfig,
    pub templates: Vec<PromptTemplate>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let api = ApiConfig::default();
        let default_profile = ApiProfile {
            id: "default".to_owned(),
            name: "Default".to_owned(),
            api: api.clone(),
        };
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            active_profile: default_profile.id.clone(),
            api,
            profiles: vec![default_profile],
            trigger: TriggerConfig::default(),
            filter: FilterConfig::default(),
            context: ContextConfig::default(),
            privacy: PrivacyConfig::default(),
            history: HistoryConfig::default(),
            routing: RoutingConfig::default(),
            ui: UiConfig::default(),
            templates: default_templates(),
        }
    }
}

impl AppConfig {
    /// Returns the currently active template, falling back to the first template or a built-in default.
    pub fn active_template(&self) -> PromptTemplate {
        if let Some(found) = self
            .templates
            .iter()
            .find(|t| t.id == self.ui.active_template)
        {
            return found.clone();
        }
        if let Some(first) = self.templates.first() {
            return first.clone();
        }
        default_templates().into_iter().next().unwrap()
    }

    /// Returns the active API profile (always valid after `normalize()`).
    pub fn active_profile_ref(&self) -> &ApiProfile {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile)
            .unwrap_or(&self.profiles[0])
    }

    /// Finds an API profile by ID.
    pub fn profile_by_id(&self, id: &str) -> Option<&ApiProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Activates the profile with `id` and mirrors its config into `self.api`.
    pub fn set_active_profile(&mut self, id: &str) -> bool {
        if let Some(found) = self.profiles.iter().find(|p| p.id == id) {
            self.active_profile = found.id.clone();
            self.api = found.api.clone();
            true
        } else {
            false
        }
    }

    /// Copies `self.api` into the active profile entry so both stay in sync.
    pub fn sync_active_profile_from_api(&mut self) {
        if let Some(p) = self
            .profiles
            .iter_mut()
            .find(|p| p.id == self.active_profile)
        {
            p.api = self.api.clone();
        }
    }

    /// Resolves `(template_id, api_config, profile_name)` for the target app using explicit
    /// per-app rules first, then host-kind smart template routing when enabled.
    pub fn resolve_route_for_host(
        &self,
        process_name: &str,
        host_kind: HostKind,
    ) -> (String, ApiConfig, String, String) {
        let mut chosen_tmpl = self.ui.active_template.clone();
        let mut chosen_prof_id = self.active_profile.clone();

        if let Some(rule) = self
            .routing
            .app_rules
            .iter()
            .find(|r| r.process_name.trim().eq_ignore_ascii_case(process_name.trim()))
        {
            if let Some(tid) = &rule.template_id
                && self.templates.iter().any(|t| t.id == *tid)
            {
                chosen_tmpl = tid.clone();
            }
            if let Some(pid) = &rule.profile_id
                && self.profiles.iter().any(|p| p.id == *pid)
            {
                chosen_prof_id = pid.clone();
            }
        } else if self.routing.auto_route_template {
            let suggested = match host_kind {
                HostKind::AiCodingAgent => Some("coding"),
                HostKind::ChatApp => Some("concise"),
                HostKind::Browser | HostKind::General => None,
            };
            if let Some(tid) = suggested
                && self.templates.iter().any(|t| t.id == tid)
            {
                chosen_tmpl = tid.to_owned();
            }
        }

        let prof = self
            .profile_by_id(&chosen_prof_id)
            .unwrap_or_else(|| self.active_profile_ref());
        (chosen_tmpl, prof.api.clone(), prof.id.clone(), prof.name.clone())
    }

    /// Ensures sane bounds, non-empty template/profile lists, and `api` <-> `active_profile` sync.
    pub fn normalize(&mut self) {
        self.trigger.debounce_ms = self
            .trigger
            .debounce_ms
            .clamp(MIN_DEBOUNCE_MS, MAX_DEBOUNCE_MS);
        self.trigger.min_chars = self.trigger.min_chars.clamp(1, 500);
        self.api.temperature = self.api.temperature.clamp(0.0, 2.0);
        self.api.timeout_secs = self.api.timeout_secs.clamp(5, 300);
        self.api.input_price_per_1m = self.api.input_price_per_1m.max(0.0);
        self.api.output_price_per_1m = self.api.output_price_per_1m.max(0.0);
        if self.api.currency.trim().is_empty() {
            self.api.currency = default_currency();
        }
        self.ui.popup_width = self.ui.popup_width.clamp(420, 1200);
        self.ui.popup_height = self.ui.popup_height.clamp(320, 960);
        self.context.max_history_turns = self.context.max_history_turns.clamp(1, 8);
        self.context.max_context_chars = self.context.max_context_chars.clamp(400, 4000);
        self.history.max_entries = self.history.max_entries.clamp(10, 500);

        if self.profiles.is_empty() {
            self.profiles.push(ApiProfile {
                id: "default".to_owned(),
                name: "Default".to_owned(),
                api: self.api.clone(),
            });
        }
        for p in &mut self.profiles {
            p.api.temperature = p.api.temperature.clamp(0.0, 2.0);
            p.api.timeout_secs = p.api.timeout_secs.clamp(5, 300);
            p.api.input_price_per_1m = p.api.input_price_per_1m.max(0.0);
            p.api.output_price_per_1m = p.api.output_price_per_1m.max(0.0);
            if p.api.currency.trim().is_empty() {
                p.api.currency = default_currency();
            }
            if p.name.trim().is_empty() {
                p.name = p.id.clone();
            }
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile) {
            self.active_profile = self.profiles[0].id.clone();
        }
        if let Some(active) = self.profiles.iter().find(|p| p.id == self.active_profile) {
            self.api = active.api.clone();
        }

        if self.templates.is_empty() {
            self.templates = default_templates();
        }
        if !self
            .templates
            .iter()
            .any(|t| t.id == self.ui.active_template)
            && let Some(first) = self.templates.first()
        {
            self.ui.active_template = first.id.clone();
        }
    }
}

/// Generates a guaranteed-unique custom template ID (`custom_N`) that never collides after deletions.
pub fn next_custom_template_id(templates: &[PromptTemplate]) -> String {
    let max_n = templates
        .iter()
        .filter_map(|t| t.id.strip_prefix("custom_"))
        .filter_map(|n| n.parse::<usize>().ok())
        .max()
        .unwrap_or(0);
    format!("custom_{}", max_n + 1)
}

/// Generates a guaranteed-unique API profile ID (`profile_N`).
pub fn next_profile_id(profiles: &[ApiProfile]) -> String {
    let max_n = profiles
        .iter()
        .filter_map(|p| p.id.strip_prefix("profile_"))
        .filter_map(|n| n.parse::<usize>().ok())
        .max()
        .unwrap_or(0);
    format!("profile_{}", max_n + 1)
}

/// Serializes prompt templates to pretty JSON for export.
pub fn export_templates_json(templates: &[PromptTemplate]) -> Result<String> {
    serde_json::to_string_pretty(templates)
        .map_err(|e| WandletError::Config(format!("failed to export templates: {e}")))
}

/// Parses imported prompt templates from JSON (accepts a raw array or `{"templates":[...]}`).
pub fn import_templates_json(raw: &str) -> Result<Vec<PromptTemplate>> {
    let list: Vec<PromptTemplate> = if let Ok(arr) = serde_json::from_str::<Vec<PromptTemplate>>(raw) {
        arr
    } else {
        #[derive(Deserialize)]
        struct Wrapper {
            templates: Vec<PromptTemplate>,
        }
        let w: Wrapper = serde_json::from_str(raw)
            .map_err(|e| WandletError::Config(format!("invalid templates JSON: {e}")))?;
        w.templates
    };
    let cleaned: Vec<PromptTemplate> = list
        .into_iter()
        .filter(|t| !t.name.trim().is_empty() && !t.system_prompt.trim().is_empty())
        .collect();
    if cleaned.is_empty() {
        return Err(WandletError::Config("no valid templates found".to_owned()));
    }
    Ok(cleaned)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeySpec {
    pub modifiers: HOT_KEY_MODIFIERS,
    pub vk: u32,
}

/// Parses a human-readable hotkey string such as `"Alt+E"`, `"Ctrl+Alt+P"`, or `"Ctrl+Shift+Space"`.
pub fn parse_hotkey(spec: &str) -> Result<HotkeySpec> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(WandletError::Hotkey(
            spec.to_owned(),
            "hotkey string is empty".to_owned(),
        ));
    }

    let mut modifiers = MOD_NOREPEAT;
    let mut key_token: Option<&str> = None;

    for raw_part in trimmed.split('+') {
        let part = raw_part.trim();
        if part.is_empty() {
            return Err(WandletError::Hotkey(
                spec.to_owned(),
                "empty token in hotkey".to_owned(),
            ));
        }
        match part.to_ascii_lowercase().as_str() {
            "alt" => modifiers |= MOD_ALT,
            "ctrl" | "control" => modifiers |= MOD_CONTROL,
            "shift" => modifiers |= MOD_SHIFT,
            "win" | "super" | "meta" => modifiers |= MOD_WIN,
            _ => {
                if key_token.is_some() {
                    return Err(WandletError::Hotkey(
                        spec.to_owned(),
                        format!("multiple primary keys specified near '{part}'"),
                    ));
                }
                key_token = Some(part);
            }
        }
    }

    let Some(key) = key_token else {
        return Err(WandletError::Hotkey(
            spec.to_owned(),
            "missing primary key".to_owned(),
        ));
    };

    if (modifiers & (MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN)).0 == 0 {
        return Err(WandletError::Hotkey(
            spec.to_owned(),
            "at least one modifier (Alt/Ctrl/Shift/Win) is required".to_owned(),
        ));
    }

    let vk = parse_virtual_key(key).ok_or_else(|| {
        WandletError::Hotkey(spec.to_owned(), format!("unsupported key '{key}'"))
    })?;

    Ok(HotkeySpec { modifiers, vk })
}

fn parse_virtual_key(token: &str) -> Option<u32> {
    let upper = token.trim().to_ascii_uppercase();
    if upper.len() == 1 {
        let byte = upper.as_bytes()[0];
        if byte.is_ascii_alphanumeric() {
            return Some(u32::from(byte));
        }
    }
    if let Some(num_str) = upper.strip_prefix('F')
        && let Ok(n) = num_str.parse::<u32>()
        && (1..=12).contains(&n)
    {
        return Some(u32::from(VK_F1.0) + (n - 1));
    }
    let _ = VK_F12;

    match upper.as_str() {
        "SPACE" => Some(u32::from(VK_SPACE.0)),
        "ENTER" | "RETURN" => Some(u32::from(VK_RETURN.0)),
        "TAB" => Some(u32::from(VK_TAB.0)),
        "ESC" | "ESCAPE" => Some(u32::from(VK_ESCAPE.0)),
        "UP" => Some(u32::from(VK_UP.0)),
        "DOWN" => Some(u32::from(VK_DOWN.0)),
        "LEFT" => Some(u32::from(VK_LEFT.0)),
        "RIGHT" => Some(u32::from(VK_RIGHT.0)),
        "HOME" => Some(u32::from(VK_HOME.0)),
        "END" => Some(u32::from(VK_END.0)),
        "PGUP" | "PAGEUP" => Some(u32::from(VK_PRIOR.0)),
        "PGDN" | "PAGEDOWN" => Some(u32::from(VK_NEXT.0)),
        _ => None,
    }
}

/// Returns true when `path` resides alongside the running executable (portable mode).
pub fn is_portable_config(path: &Path) -> bool {
    if let Ok(exe) = std::env::current_exe()
        && let (Some(exe_dir), Some(cfg_dir)) = (exe.parent(), path.parent())
        && !cfg_dir.as_os_str().is_empty()
    {
        return exe_dir.eq(cfg_dir);
    }
    false
}

/// Resolves `config.toml` path: explicit CLI path -> portable `config.toml` next to exe -> `%APPDATA%\Wandlet\config.toml`.
pub fn resolve_config_path(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let portable = dir.join("config.toml");
        if portable.exists() {
            return portable;
        }
    }

    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return PathBuf::from(appdata).join("Wandlet").join("config.toml");
    }

    PathBuf::from("config.toml")
}

/// Loads configuration from `path`, decrypting any DPAPI-protected API keys and running migrations.
pub fn load_or_create(path: &Path) -> Result<AppConfig> {
    if path.exists() {
        let raw = fs::read_to_string(path).map_err(|e| {
            WandletError::Config(format!("failed to read '{}': {e}", path.display()))
        })?;
        let mut cfg: AppConfig = toml::from_str(&raw).map_err(|e| {
            WandletError::Config(format!("failed to parse '{}': {e}", path.display()))
        })?;
        cfg.api.api_key = crypto::unprotect_secret(&cfg.api.api_key);
        for p in &mut cfg.profiles {
            p.api.api_key = crypto::unprotect_secret(&p.api.api_key);
        }
        let migrated = migrate_config(&mut cfg);
        cfg.normalize();
        if migrated {
            let _ = save(path, &cfg);
        }
        Ok(cfg)
    } else {
        let mut cfg = AppConfig::default();
        cfg.normalize();
        save(path, &cfg)?;
        Ok(cfg)
    }
}

fn migrate_config(cfg: &mut AppConfig) -> bool {
    if cfg.schema_version >= CURRENT_SCHEMA_VERSION {
        return false;
    }
    if cfg.schema_version < 2 && cfg.filter.mode == FilterMode::Whitelist {
        for exe in ["Antigravity.exe", "Codex.exe", "Windsurf.exe"] {
            if !cfg
                .filter
                .whitelist
                .iter()
                .any(|item| item.trim().eq_ignore_ascii_case(exe))
            {
                cfg.filter.whitelist.push(exe.to_owned());
            }
        }
    }
    if cfg.schema_version < 3 {
        if cfg.trigger.debounce_ms == 1500 {
            cfg.trigger.debounce_ms = DEFAULT_DEBOUNCE_MS;
        }
        if cfg.trigger.min_chars == 10 {
            cfg.trigger.min_chars = DEFAULT_MIN_CHARS;
        }
    }
    if cfg.schema_version < 4 && cfg.filter.mode == FilterMode::Whitelist {
        let exe = "OpenCode.exe";
        if !cfg
            .filter
            .whitelist
            .iter()
            .any(|item| item.trim().eq_ignore_ascii_case(exe))
        {
            cfg.filter.whitelist.push(exe.to_owned());
        }
    }
    if cfg.schema_version < 5 && cfg.filter.mode == FilterMode::Whitelist {
        for exe in apps::ai_app_exes() {
            if !cfg
                .filter
                .whitelist
                .iter()
                .any(|item| item.trim().eq_ignore_ascii_case(exe))
            {
                cfg.filter.whitelist.push(exe.to_owned());
            }
        }
    }
    if cfg.schema_version < 6 && cfg.profiles.is_empty() {
        let default_prof = ApiProfile {
            id: "default".to_owned(),
            name: "Default".to_owned(),
            api: cfg.api.clone(),
        };
        cfg.active_profile = default_prof.id.clone();
        cfg.profiles.push(default_prof);
    }
    cfg.schema_version = CURRENT_SCHEMA_VERSION;
    true
}

/// Persists `cfg` atomically to `path`, encrypting API keys via DPAPI when not in portable mode.
pub fn save(path: &Path, cfg: &AppConfig) -> Result<()> {
    let mut to_save = cfg.clone();
    to_save.sync_active_profile_from_api();
    if !is_portable_config(path) && to_save.privacy.encrypt_api_keys {
        if let Some(enc) = crypto::protect_secret(&to_save.api.api_key) {
            to_save.api.api_key = enc;
        }
        for p in &mut to_save.profiles {
            if let Some(enc) = crypto::protect_secret(&p.api.api_key) {
                p.api.api_key = enc;
            }
        }
    }

    let serialized = toml::to_string_pretty(&to_save)
        .map_err(|e| WandletError::Config(format!("failed to serialize config: {e}")))?;

    crypto::atomic_write_file(path, serialized.as_bytes()).map_err(|e| {
        WandletError::Config(format!("failed to write '{}': {e}", path.display()))
    })?;
    Ok(())
}

pub fn default_whitelist() -> Vec<String> {
    apps::default_whitelist()
}

pub fn default_blacklist() -> Vec<String> {
    [
        "KeePass.exe",
        "1Password.exe",
        "Bitwarden.exe",
        "explorer.exe",
        "Taskmgr.exe",
        "mstsc.exe",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

pub fn default_templates() -> Vec<PromptTemplate> {
    vec![
        PromptTemplate {
            id: "structured".to_owned(),
            name: "结构化增强".to_owned(),
            system_prompt: "你是一个精准的提示词工程专家。请将用户的原始提示词改写为清晰、结构化、高信噪比的高质量提示词。\n要求：\n1. 明确任务目标、关键约束与期望输出，篇幅与原意复杂度匹配，避免无意义套话或过度膨胀；\n2. 严格基于用户输入与已知上下文，不擅自编造未提供的技术栈、平台或虚构前提；\n3. 使用与用户输入相同的语言（中文输入用中文输出，英文输入用英文输出）；\n4. 只输出优化后的提示词正文，不要包含“优化如下”“解释说明”或多余的 Markdown 包裹。".to_owned(),
        },
        PromptTemplate {
            id: "concise".to_owned(),
            name: "精简提炼".to_owned(),
            system_prompt: "你是一个提示词精炼专家。请去除用户提示词中的冗余表达与模糊措辞，保留核心目标、关键约束与输出要求，使其简明扼要、直击重点。\n使用与用户输入相同的语言，只输出优化后的提示词正文，不要添加解释。".to_owned(),
        },
        PromptTemplate {
            id: "roleplay".to_owned(),
            name: "专家角色".to_owned(),
            system_prompt: "你是一个提示词架构师。请为用户的提示词补充最匹配的领域专家角色设定、专业视角、思考框架与质量标准，使模型能给出更具深度和专业水准的回答。\n使用与用户输入相同的语言，只输出优化后的提示词正文，不要添加解释。".to_owned(),
        },
        PromptTemplate {
            id: "coding".to_owned(),
            name: "编程开发".to_owned(),
            system_prompt: "你是一个资深软件架构师与 AI 编程提示词专家。请将用户的开发需求改写为紧凑、可执行、高信噪比的工程指令（可直接发送给 Antigravity / Claude Code / Codex / VS Code）。\n要求：\n1. 紧扣已知的项目技术栈、近期修改文件与工程约束；若上下文中未指明具体实现细节，保持中立并交由编程 Agent 自行读码确认，严禁擅自臆造无关框架（如把桌面/后端项目写成 React/Tailwind）；\n2. 清晰说明痛点/目标、关键约束与验证方式，避免把一句话扩写成冗长的八股文清单；\n3. 使用与用户输入相同的语言，只输出优化后的提示词正文，不要添加解释。".to_owned(),
        },
        PromptTemplate {
            id: "english".to_owned(),
            name: "英文专业版".to_owned(),
            system_prompt: "You are an expert prompt engineer. Rewrite and enhance the user's prompt into clear, natural, high-precision English ready for an LLM. Specify the goal, constraints, and expected output format while preserving the original intent. Output ONLY the improved prompt text with no preamble or commentary.".to_owned(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_round_trip() {
        let cfg = AppConfig::default();
        let toml_text = toml::to_string_pretty(&cfg).expect("serialize default config");
        let parsed: AppConfig = toml::from_str(&toml_text).expect("deserialize default config");
        assert_eq!(parsed.api.model, "gpt-4o-mini");
        assert_eq!(parsed.trigger.debounce_ms, DEFAULT_DEBOUNCE_MS);
        assert_eq!(parsed.trigger.min_chars, DEFAULT_MIN_CHARS);
        assert!(parsed.trigger.selection_first);
        assert_eq!(parsed.templates.len(), 5);
        assert_eq!(parsed.profiles.len(), 1);
        assert!(parsed.filter.matches_process("CHROME.EXE"));
        assert!(!parsed.filter.matches_process("wandlet.exe"));
    }

    #[test]
    fn filter_modes_behave_consistently() {
        let mut filter = FilterConfig::default();
        assert!(filter.matches_process("Cursor.exe"));
        assert!(!filter.matches_process("KeePass.exe"));

        filter.mode = FilterMode::Blacklist;
        assert!(!filter.matches_process("keepass.exe"));
        assert!(filter.matches_process("SomeOtherEditor.exe"));

        filter.mode = FilterMode::All;
        assert!(filter.matches_process("Anything.exe"));
        assert!(!filter.matches_process("Wandlet.exe"));
    }

    #[test]
    fn parse_hotkey_valid_and_invalid() {
        let alt_e = parse_hotkey("Alt+E").expect("Alt+E valid");
        assert_eq!(alt_e.vk, u32::from(b'E'));
        assert!((alt_e.modifiers & MOD_ALT).0 != 0);

        let ctrl_shift_space = parse_hotkey("Ctrl + Shift + Space").expect("Ctrl+Shift+Space");
        assert_eq!(ctrl_shift_space.vk, u32::from(VK_SPACE.0));
        assert!((ctrl_shift_space.modifiers & MOD_CONTROL).0 != 0);
        assert!((ctrl_shift_space.modifiers & MOD_SHIFT).0 != 0);

        let f9 = parse_hotkey("Ctrl+F9").expect("Ctrl+F9");
        assert_eq!(f9.vk, u32::from(VK_F1.0) + 8);

        assert!(parse_hotkey("E").is_err());
        assert!(parse_hotkey("Alt+").is_err());
        assert!(parse_hotkey("").is_err());
    }

    #[test]
    fn v1_config_migrates_whitelist_and_profiles_and_encrypts_key() {
        let v1_toml = r#"
[api]
base_url = "https://dashscope.aliyuncs.com/compatible-mode/v1"
api_key = "sk-user-secret"
model = "qwen4-max"

[filter]
mode = "whitelist"
whitelist = ["chrome.exe", "Code.exe"]
"#;
        let dir = std::env::temp_dir();
        let path = dir.join(format!("wandlet_mig_test_{}.toml", std::process::id()));
        fs::write(&path, v1_toml).expect("write v1 config");

        let loaded = load_or_create(&path).expect("migrate v1 config");
        assert_eq!(loaded.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(loaded.api.api_key, "sk-user-secret");
        assert_eq!(loaded.api.model, "qwen4-max");
        assert_eq!(loaded.profiles.len(), 1);
        assert_eq!(loaded.profiles[0].api.model, "qwen4-max");
        assert!(loaded.filter.matches_process("Antigravity.exe"));
        assert!(loaded.filter.matches_process("Codex.exe"));
        assert!(loaded.filter.matches_process("chrome.exe"));

        // On-disk key should now be DPAPI-encrypted (non-portable temp path).
        let raw_disk = fs::read_to_string(&path).expect("read migrated disk file");
        assert!(raw_disk.contains(crypto::DPAPI_PREFIX));
        assert!(!raw_disk.contains("sk-user-secret"));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn v2_config_migrates_trigger_defaults_without_clobbering_custom() {
        let v2_toml = r#"
schema_version = 2

[trigger]
debounce_ms = 1500
min_chars = 10
"#;
        let dir = std::env::temp_dir();
        let path = dir.join(format!("wandlet_v2_mig_test_{}.toml", std::process::id()));
        fs::write(&path, v2_toml).expect("write v2 config");
        let loaded = load_or_create(&path).expect("migrate v2 config");
        assert_eq!(loaded.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(loaded.trigger.debounce_ms, 1000);
        assert_eq!(loaded.trigger.min_chars, 1);

        let custom_toml = r#"
schema_version = 2

[trigger]
debounce_ms = 2200
min_chars = 6
"#;
        fs::write(&path, custom_toml).expect("write custom v2 config");
        let loaded_custom = load_or_create(&path).expect("preserve custom v2 config");
        assert_eq!(loaded_custom.trigger.debounce_ms, 2200);
        assert_eq!(loaded_custom.trigger.min_chars, 6);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn v3_config_migrates_opencode_whitelist_without_clobbering_user_settings() {
        let v3_toml = r#"
schema_version = 3

[api]
model = "qwen4-max"

[filter]
mode = "whitelist"
whitelist = ["chrome.exe", "Antigravity.exe"]
"#;
        let dir = std::env::temp_dir();
        let path = dir.join(format!("wandlet_v3_mig_test_{}.toml", std::process::id()));
        fs::write(&path, v3_toml).expect("write v3 config");
        let loaded = load_or_create(&path).expect("migrate v3 config");
        assert_eq!(loaded.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(loaded.api.model, "qwen4-max");
        assert!(loaded.filter.matches_process("OpenCode.exe"));
        assert!(loaded.filter.matches_process("Antigravity.exe"));
        assert!(loaded.filter.matches_process("Trae.exe"));
        assert!(loaded.filter.matches_process("kimi.exe"));
        assert!(!loaded.filter.matches_process("notexisting.exe"));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn default_whitelist_has_ai_apps_without_duplicates() {
        let wl = default_whitelist();
        for exe in apps::ai_app_exes() {
            assert!(wl.iter().any(|w| w.eq_ignore_ascii_case(exe)), "missing {exe}");
        }
        let mut lower: Vec<String> = wl.iter().map(|s| s.to_ascii_lowercase()).collect();
        lower.sort();
        let before = lower.len();
        lower.dedup();
        assert_eq!(before, lower.len());
    }

    #[test]
    fn unique_template_id_and_routing_and_templates_json_work() {
        let mut tmpls = default_templates();
        tmpls.push(PromptTemplate {
            id: "custom_2".to_owned(),
            name: "Two".to_owned(),
            system_prompt: "sys".to_owned(),
        });
        assert_eq!(next_custom_template_id(&tmpls), "custom_3");

        let json = export_templates_json(&tmpls).expect("export");
        let imported = import_templates_json(&json).expect("import");
        assert_eq!(imported.len(), tmpls.len());

        let mut cfg = AppConfig::default();
        let (tid, _, _, _) = cfg.resolve_route_for_host("Code.exe", HostKind::AiCodingAgent);
        assert_eq!(tid, "coding");
        let (tid_im, _, _, _) = cfg.resolve_route_for_host("WeChat.exe", HostKind::ChatApp);
        assert_eq!(tid_im, "concise");

        cfg.routing.app_rules.push(AppRouteRule {
            process_name: "Code.exe".to_owned(),
            template_id: Some("english".to_owned()),
            profile_id: None,
        });
        let (tid_rule, _, _, _) = cfg.resolve_route_for_host("Code.exe", HostKind::AiCodingAgent);
        assert_eq!(tid_rule, "english");

        let headers = ApiConfig::parse_custom_headers("api-key: abc\n# comment\nX-Org: wand");
        assert_eq!(headers.get("api-key").map(String::as_str), Some("abc"));
        assert_eq!(headers.get("X-Org").map(String::as_str), Some("wand"));
    }
}
