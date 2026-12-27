use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub use crate::apps::HostKind;
use crate::apps;
use crate::config::ContextConfig;
use crate::i18n::{self, Lang};
use crate::text_bridge::TargetInfo;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_MANIFEST_BYTES: usize = 8192;
const SESSION_TTL: Duration = Duration::from_secs(45 * 60);
const PROFILE_CACHE_TTL: Duration = Duration::from_secs(20);
const PROFILE_CACHE_CAP: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleHints {
    pub file_hint: Option<String>,
    pub project_hint: Option<String>,
    pub path_hint: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ProjectProfile {
    pub name: String,
    pub root: PathBuf,
    pub stack_summary: String,
    pub structure_summary: String,
    pub readme_hint: Option<String>,
    pub agent_rules_hint: Option<String>,
    pub git_branch: Option<String>,
    pub recent_files: Vec<String>,
    pub recent_commits: Vec<String>,
}

type ProfileCacheMap = HashMap<(PathBuf, bool), (Instant, ProjectProfile)>;

/// Thread-safe TTL cache for project profiles so background context probes avoid repeated disk/git I/O.
#[derive(Debug, Clone, Default)]
pub struct ProjectProfileCache {
    inner: Arc<Mutex<ProfileCacheMap>>,
}

impl ProjectProfileCache {
    pub fn get_or_inspect(&self, dir: &Path, include_git_focus: bool) -> ProjectProfile {
        let key = (dir.to_path_buf(), include_git_focus);
        if let Ok(guard) = self.inner.lock()
            && let Some((cached_at, profile)) = guard.get(&key)
            && cached_at.elapsed() < PROFILE_CACHE_TTL
        {
            return profile.clone();
        }
        let fresh = inspect_project_profile(dir, include_git_focus);
        if let Ok(mut guard) = self.inner.lock() {
            if guard.len() >= PROFILE_CACHE_CAP {
                guard.retain(|_, (t, _)| t.elapsed() < PROFILE_CACHE_TTL);
                if guard.len() >= PROFILE_CACHE_CAP
                    && let Some(oldest_key) = guard
                        .iter()
                        .min_by_key(|(_, (t, _))| *t)
                        .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(key, (Instant::now(), fresh.clone()));
        }
        fresh
    }
}

#[derive(Debug, Clone)]
pub struct SessionTurn {
    pub original: String,
    pub applied_summary: String,
    pub timestamp: Instant,
}

#[derive(Debug, Default)]
pub struct SessionMemory {
    buckets: HashMap<String, VecDeque<SessionTurn>>,
}

impl SessionMemory {
    pub fn record(&mut self, key: &str, original: &str, applied: &str, max_turns: usize) {
        let trimmed_orig = original.trim();
        let trimmed_applied = applied.trim();
        if key.is_empty() || trimmed_orig.is_empty() || trimmed_applied.is_empty() {
            return;
        }
        let now = Instant::now();
        let q = self.buckets.entry(key.to_owned()).or_default();
        prune_expired(q, now);
        q.push_back(SessionTurn {
            original: truncate_chars(trimmed_orig, 160),
            applied_summary: truncate_chars(trimmed_applied, 260),
            timestamp: now,
        });
        let cap = max_turns.clamp(1, 8);
        while q.len() > cap {
            q.pop_front();
        }
    }

    pub fn recent_turns(&mut self, key: &str, max_turns: usize) -> Vec<SessionTurn> {
        let now = Instant::now();
        let Some(q) = self.buckets.get_mut(key) else {
            return Vec::new();
        };
        prune_expired(q, now);
        let cap = max_turns.clamp(1, 8);
        let skip = q.len().saturating_sub(cap);
        q.iter().skip(skip).cloned().collect()
    }

    pub fn turn_count(&mut self, key: &str) -> usize {
        let now = Instant::now();
        let Some(q) = self.buckets.get_mut(key) else {
            return 0;
        };
        prune_expired(q, now);
        q.len()
    }

    pub fn clear(&mut self, key: &str) {
        self.buckets.remove(key);
    }
}

fn prune_expired(q: &mut VecDeque<SessionTurn>, now: Instant) {
    while let Some(front) = q.front() {
        if now.duration_since(front.timestamp) > SESSION_TTL {
            q.pop_front();
        } else {
            break;
        }
    }
}

#[derive(Debug, Clone)]
pub struct ContextSnapshot {
    pub host_kind: HostKind,
    pub process_name: String,
    pub window_title: String,
    pub title_hints: TitleHints,
    pub project: Option<ProjectProfile>,
    pub recent_turns: Vec<SessionTurn>,
    pub clipboard_ref: Option<String>,
    pub session_key: String,
}

impl ContextSnapshot {
    /// Lightweight Layer-1 snapshot safe to construct instantaneously on the UI thread.
    pub fn layer1_only(
        target: &TargetInfo,
        recent_turns: Vec<SessionTurn>,
        clipboard_ref: Option<String>,
    ) -> Self {
        let host_kind = classify_host(&target.process_name, &target.window_title);
        let title_hints = parse_window_title_hints(&target.process_name, &target.window_title);
        let session_key = compute_session_key(target, None, &title_hints);
        Self {
            host_kind,
            process_name: target.process_name.clone(),
            window_title: target.window_title.clone(),
            title_hints,
            project: None,
            recent_turns,
            clipboard_ref,
            session_key,
        }
    }

    pub fn capsule_label(&self, enabled: bool) -> String {
        self.capsule_label_localized(enabled, Lang::Zh)
    }

    pub fn capsule_label_localized(&self, enabled: bool, lang: Lang) -> String {
        if !enabled {
            return i18n::tr(lang, "上下文: 已关闭 ▾", "Context: Off ▾").to_owned();
        }
        let app = self
            .process_name
            .strip_suffix(".exe")
            .or_else(|| self.process_name.strip_suffix(".EXE"))
            .unwrap_or(&self.process_name);

        let mut parts = vec![app.to_owned()];
        if let Some(proj) = &self.project {
            parts.push(proj.name.clone());
        } else if let Some(hint) = &self.title_hints.project_hint {
            parts.push(hint.clone());
        }
        if !self.recent_turns.is_empty() {
            let n = self.recent_turns.len();
            parts.push(match lang {
                Lang::Zh => format!("近{n}轮"),
                Lang::En => format!("{n}t"),
            });
        }
        let prefix = i18n::tr(lang, "上下文", "Context");
        format!("{prefix}: {} ▾", parts.join(" · "))
    }

    pub fn render_context_block(&self, max_chars: usize) -> String {
        self.render_context_block_localized(max_chars, Lang::Zh)
    }

    pub fn render_context_block_localized(&self, max_chars: usize, lang: Lang) -> String {
        let mut lines = Vec::new();
        let mut host_line = match lang {
            Lang::Zh => format!("- 当前应用: {} ({})", self.process_name, self.host_kind.label_localized(lang)),
            Lang::En => format!("- Active app: {} ({})", self.process_name, self.host_kind.label_localized(lang)),
        };
        if !self.window_title.trim().is_empty() {
            let lbl = i18n::tr(lang, "窗口标题", "Window title");
            host_line.push_str(&format!(" | {lbl}: {}", truncate_chars(self.window_title.trim(), 90)));
        }
        lines.push(host_line);

        if let Some(file) = &self.title_hints.file_hint {
            lines.push(format!("- {}: {file}", i18n::tr(lang, "当前焦点文件线索", "Focused file hint")));
        }

        if self.project.is_none() {
            let cues = extract_title_tech_cues(&self.window_title);
            if !cues.is_empty() {
                lines.push(format!(
                    "- {}: {}",
                    i18n::tr(lang, "窗口标题技术线索", "Title tech cues"),
                    cues.join(", ")
                ));
            }
        }

        if let Some(proj) = &self.project {
            lines.push(format!(
                "- {}: {} ({})",
                i18n::tr(lang, "绑定项目", "Bound project"),
                proj.name,
                proj.root.display()
            ));
            if !proj.stack_summary.is_empty() {
                lines.push(format!("- {}: {}", i18n::tr(lang, "项目技术栈", "Tech stack"), proj.stack_summary));
            }
            if !proj.structure_summary.is_empty() {
                lines.push(format!("- {}: {}", i18n::tr(lang, "目录结构", "Structure"), proj.structure_summary));
            }
            if let Some(readme) = &proj.readme_hint {
                lines.push(format!("- {}: {readme}", i18n::tr(lang, "项目简介", "README summary")));
            }
            if let Some(rules) = &proj.agent_rules_hint {
                lines.push(format!("- {}: {rules}", i18n::tr(lang, "仓库规范线索", "Agent/repo rules")));
            }
            if let Some(branch) = &proj.git_branch {
                lines.push(format!("- {}: {branch}", i18n::tr(lang, "Git 分支", "Git branch")));
            }
            if !proj.recent_files.is_empty() {
                lines.push(format!(
                    "- {}: {}",
                    i18n::tr(lang, "近期焦点文件", "Recent focus files"),
                    proj.recent_files.join(", ")
                ));
            }
            if !proj.recent_commits.is_empty() {
                lines.push(format!(
                    "- {}: {}",
                    i18n::tr(lang, "最近提交", "Recent commits"),
                    proj.recent_commits.join(" | ")
                ));
            }
        }

        if self.recent_turns.is_empty() {
            lines.push(
                i18n::tr(
                    lang,
                    "- 会话历史: 当前为新会话或首次优化（无前序历史，请勿臆造未提及的技术栈或需求细节）",
                    "- Session history: New session (no prior turns; do not invent unmentioned stacks or requirements)",
                )
                .to_owned(),
            );
        } else {
            lines.push(match lang {
                Lang::Zh => format!("- 最近 {} 轮优化记录:", self.recent_turns.len()),
                Lang::En => format!("- Last {} optimization turns:", self.recent_turns.len()),
            });
            for (idx, turn) in self.recent_turns.iter().enumerate() {
                lines.push(match lang {
                    Lang::Zh => format!(
                        "  {}. 原输入「{}」 -> 已优化意图「{}」",
                        idx + 1,
                        truncate_chars(&turn.original.replace('\n', " "), 60),
                        truncate_chars(&turn.applied_summary.replace('\n', " "), 120)
                    ),
                    Lang::En => format!(
                        "  {}. Input \"{}\" -> Optimized \"{}\"",
                        idx + 1,
                        truncate_chars(&turn.original.replace('\n', " "), 60),
                        truncate_chars(&turn.applied_summary.replace('\n', " "), 120)
                    ),
                });
            }
        }

        if let Some(clip) = &self.clipboard_ref
            && !clip.trim().is_empty()
        {
            lines.push(format!(
                "- {}:\n```text\n{}\n```",
                i18n::tr(lang, "附带剪贴板参考片段", "Attached clipboard snippet"),
                truncate_chars(clip.trim(), 600)
            ));
        }

        truncate_chars(&lines.join("\n"), max_chars.max(400))
    }
}

/// Builds a complete 3-layer context snapshot (synchronous, suitable for tests/offline callers).
pub fn build_context_snapshot(
    target: &TargetInfo,
    cfg: &ContextConfig,
    override_dir: Option<&Path>,
    session_memory: &mut SessionMemory,
    clipboard_ref: Option<String>,
) -> ContextSnapshot {
    let host_kind = classify_host(&target.process_name, &target.window_title);
    let title_hints = parse_window_title_hints(&target.process_name, &target.window_title);
    let project_dir = resolve_project_dir(override_dir, cfg, &title_hints);
    let project = project_dir
        .as_deref()
        .map(|dir| inspect_project_profile(dir, cfg.include_git_focus));

    let session_key =
        compute_session_key(target, project.as_ref().map(|p| p.root.as_path()), &title_hints);
    let recent_turns = if cfg.include_session_memory {
        session_memory.recent_turns(&session_key, cfg.max_history_turns)
    } else {
        Vec::new()
    };

    ContextSnapshot {
        host_kind,
        process_name: target.process_name.clone(),
        window_title: target.window_title.clone(),
        title_hints,
        project,
        recent_turns,
        clipboard_ref,
        session_key,
    }
}

/// Thread-safe background builder using `ProjectProfileCache` and pre-fetched session turns.
pub fn build_context_snapshot_cached(
    target: &TargetInfo,
    cfg: &ContextConfig,
    override_dir: Option<&Path>,
    cache: &ProjectProfileCache,
    recent_turns: Vec<SessionTurn>,
    clipboard_ref: Option<String>,
) -> ContextSnapshot {
    let host_kind = classify_host(&target.process_name, &target.window_title);
    let title_hints = parse_window_title_hints(&target.process_name, &target.window_title);
    let project_dir = resolve_project_dir(override_dir, cfg, &title_hints);
    let project = project_dir
        .as_deref()
        .map(|dir| cache.get_or_inspect(dir, cfg.include_git_focus));

    let session_key =
        compute_session_key(target, project.as_ref().map(|p| p.root.as_path()), &title_hints);

    ContextSnapshot {
        host_kind,
        process_name: target.process_name.clone(),
        window_title: target.window_title.clone(),
        title_hints,
        project,
        recent_turns,
        clipboard_ref,
        session_key,
    }
}

pub fn compute_session_key(
    target: &TargetInfo,
    project_root: Option<&Path>,
    hints: &TitleHints,
) -> String {
    if let Some(root) = project_root {
        return format!(
            "{}|{}",
            target.process_name.to_ascii_lowercase(),
            root.to_string_lossy().to_ascii_lowercase()
        );
    }
    if let Some(proj) = &hints.project_hint {
        return format!(
            "{}|{}",
            target.process_name.to_ascii_lowercase(),
            proj.to_ascii_lowercase()
        );
    }
    format!("{}|hwnd:{}", target.process_name.to_ascii_lowercase(), target.hwnd)
}

/// Backward-compatible Chinese framing wrapper.
pub fn compose_prompts(
    template_system: &str,
    original_prompt: &str,
    snapshot: Option<&ContextSnapshot>,
    max_context_chars: usize,
) -> (String, String) {
    compose_prompts_localized(
        template_system,
        original_prompt,
        snapshot,
        max_context_chars,
        Lang::Zh,
        false,
    )
}

/// Composes `(system_prompt, user_prompt)` with bilingual framing and optional redaction guard.
pub fn compose_prompts_localized(
    template_system: &str,
    original_prompt: &str,
    snapshot: Option<&ContextSnapshot>,
    max_context_chars: usize,
    lang: Lang,
    has_redactions: bool,
) -> (String, String) {
    let mut sys = template_system.trim().to_owned();
    let Some(ctx) = snapshot else {
        if has_redactions {
            sys.push_str(i18n::tr(
                lang,
                "\n\n【脱敏占位符规则】输入中包含 {{SECRET_N}} 占位符，请原样保留，不要修改、删除或猜测其真实内容。",
                "\n\n[Redaction Rule] Preserve all {{SECRET_N}} placeholders verbatim; do not alter, drop, or guess their values.",
            ));
        }
        return (sys, original_prompt.to_owned());
    };

    match lang {
        Lang::Zh => {
            sys.push_str("\n\n【上下文对齐与克制输出规则】\n");
            if ctx.host_kind == HostKind::AiCodingAgent {
                sys.push_str(
                    "1. 目标接收方是具备代码库读取能力的 AI 编程 Agent，请将提示词改写为紧凑、高信噪比、可直接执行的工程指令（通常 80~320 字为宜，除非用户原话本身包含长清单）。\n\
                     2. 严格贴合上下文中已知的真实项目技术栈与焦点文件；若已知是桌面/后端/Rust/C++ 等项目，严禁套用 React/Tailwind/Web 移动端断点等无关假设。\n\
                     3. 未在上下文和用户输入中提及的架构或细节，保持开放交由编程 Agent 自行读码确认，不要自行臆造需求或堆砌八股文检查表。\n\
                     4. 准确理解用户的口语对比与痛点描述（如“不止某语言才触发”代表目标应支持任意非空白输入，不要反推成现状仅支持该语言），并优先给出轻量、零重型第三方依赖的实现约束。",
                );
            } else {
                sys.push_str(
                    "1. 请结合下方提供的应用环境与对话上下文改写提示词，使其自然衔接前文。\n\
                     2. 严格尊重已知事实，不要编造未在上下文或原输入中出现的技术栈、角色或约束；篇幅应与原意图复杂度匹配。",
                );
            }
            if has_redactions {
                sys.push_str("\n5. 输入中包含 {{SECRET_N}} 脱敏占位符，请在输出中原样保留，不要改动或删除。");
            }
        }
        Lang::En => {
            sys.push_str("\n\n[Context Grounding & Restraint Rules]\n");
            if ctx.host_kind == HostKind::AiCodingAgent {
                sys.push_str(
                    "1. The recipient is an AI coding agent with repo access. Rewrite into a compact, high-signal, actionable engineering prompt (typically 60-220 words unless the input contains a long checklist).\n\
                     2. Stay strictly grounded in the known tech stack and focus files. Never inject unrelated frameworks (e.g., React/Tailwind for a desktop/backend Rust project).\n\
                     3. Leave unspecified architecture details open for the agent to verify in code; avoid inventing requirements or bloated boilerplate checklists.\n\
                     4. Respect stated constraints and prefer lightweight, minimal-dependency solutions.",
                );
            } else {
                sys.push_str(
                    "1. Use the provided application and session context so the rewritten prompt flows naturally.\n\
                     2. Stay strictly faithful to known facts; match output length to the complexity of the original intent.",
                );
            }
            if has_redactions {
                sys.push_str("\n5. Preserve every {{SECRET_N}} placeholder verbatim; do not modify or remove it.");
            }
        }
    }

    let ctx_block = ctx.render_context_block_localized(max_context_chars, lang);
    let user = match lang {
        Lang::Zh => format!(
            "[当前上下文（仅供参考对齐，不要原样复述给用户）]\n{ctx_block}\n\n[用户本轮原始提示词]\n{original_prompt}"
        ),
        Lang::En => format!(
            "[Current Context (for alignment only; do not repeat verbatim)]\n{ctx_block}\n\n[Original User Prompt]\n{original_prompt}"
        ),
    };
    (sys, user)
}

/// Delegates host classification to the unified `apps` catalog.
pub fn classify_host(process_name: &str, window_title: &str) -> HostKind {
    apps::classify_host(process_name, window_title)
}

/// Extracts file, project name, and filesystem path hints from common IDE/terminal window titles.
pub fn parse_window_title_hints(process_name: &str, window_title: &str) -> TitleHints {
    let mut hints = TitleHints::default();
    let cleaned = window_title
        .trim()
        .trim_start_matches("● ")
        .trim_start_matches("* ")
        .trim();
    if cleaned.is_empty() {
        return hints;
    }

    if let Some(p) = extract_windows_path(cleaned) {
        if let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) {
            hints.project_hint = Some(name);
        }
        hints.path_hint = Some(p);
    }

    let raw_parts: Vec<&str> = cleaned
        .split(" - ")
        .flat_map(|s| s.split(" — "))
        .flat_map(|s| s.split(" | "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    let mut parts: Vec<&str> = Vec::new();
    for part in raw_parts {
        if is_app_brand_suffix(process_name, part) {
            continue;
        }
        parts.push(part);
    }

    if parts.len() >= 2 {
        let first = parts[0];
        let second = parts[1];
        if looks_like_filename(first) {
            hints.file_hint = Some(first.to_owned());
            if hints.project_hint.is_none() && !looks_like_filename(second) {
                hints.project_hint = Some(second.to_owned());
            }
        } else if hints.project_hint.is_none() {
            hints.project_hint = Some(first.to_owned());
        }
    } else if parts.len() == 1 && hints.project_hint.is_none() {
        let only = parts[0];
        if looks_like_filename(only) {
            hints.file_hint = Some(only.to_owned());
        } else if only.len() <= 48 && !only.contains(' ') {
            hints.project_hint = Some(only.to_owned());
        }
    }

    hints
}

fn is_app_brand_suffix(process_name: &str, segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    let proc_stem = process_name
        .strip_suffix(".exe")
        .or_else(|| process_name.strip_suffix(".EXE"))
        .unwrap_or(process_name)
        .to_ascii_lowercase();

    lower == proc_stem
        || matches!(
            lower.as_str(),
            "visual studio code"
                | "antigravity"
                | "cursor"
                | "windsurf"
                | "claude"
                | "codex"
                | "opencode"
                | "google chrome"
                | "microsoft edge"
                | "mozilla firefox"
        )
}

fn looks_like_filename(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.contains('\\') || trimmed.contains('/') {
        return false;
    }
    if let Some((_, ext)) = trimmed.rsplit_once('.') {
        let ext_l = ext.to_ascii_lowercase();
        return matches!(
            ext_l.as_str(),
            "rs" | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "py"
                | "go"
                | "cpp"
                | "c"
                | "h"
                | "hpp"
                | "cs"
                | "java"
                | "kt"
                | "toml"
                | "json"
                | "yaml"
                | "yml"
                | "md"
                | "html"
                | "css"
                | "vue"
                | "svelte"
                | "sql"
        );
    }
    false
}

fn extract_windows_path(title: &str) -> Option<PathBuf> {
    let bytes = title.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
        {
            let candidate = title[i..].split(['"', '\'', '|']).next().unwrap_or("").trim();
            let path = PathBuf::from(candidate);
            if path.is_dir() {
                return Some(path);
            }
            if path.is_file()
                && let Some(parent) = path.parent()
            {
                return Some(parent.to_path_buf());
            }
        }
    }
    None
}

/// Resolves the project root directory from explicit override -> title path -> workspace_roots -> pinned dir.
pub fn resolve_project_dir(
    override_dir: Option<&Path>,
    cfg: &ContextConfig,
    hints: &TitleHints,
) -> Option<PathBuf> {
    if let Some(dir) = override_dir
        && dir.is_dir()
    {
        return Some(dir.to_path_buf());
    }

    if let Some(path) = &hints.path_hint
        && path.is_dir()
    {
        return Some(path.clone());
    }

    if let Some(proj_name) = &hints.project_hint {
        for root_str in &cfg.workspace_roots {
            let root = Path::new(root_str.trim());
            if !root.is_dir() {
                continue;
            }
            if root
                .file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(proj_name))
            {
                return Some(root.to_path_buf());
            }
            if let Some(found) = find_named_subdir(root, proj_name, 2) {
                return Some(found);
            }
        }
    }

    let pinned = cfg.pinned_project_dir.trim();
    if !pinned.is_empty() {
        let p = PathBuf::from(pinned);
        if p.is_dir() {
            return Some(p);
        }
    }

    find_most_recent_project_in_roots(&cfg.workspace_roots)
}

fn find_most_recent_project_in_roots(roots: &[String]) -> Option<PathBuf> {
    let cutoff = SystemTime::now().checked_sub(Duration::from_secs(2 * 3600))?;
    let mut best: Option<(SystemTime, PathBuf)> = None;

    for root_str in roots {
        let root = Path::new(root_str.trim());
        if !root.is_dir() {
            continue;
        }
        let Ok(rd) = fs::read_dir(root) else {
            continue;
        };
        for entry in rd.flatten().take(32) {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if is_ignored_dir(&name) || name.starts_with('.') {
                continue;
            }
            let has_manifest = [
                "Cargo.toml",
                "package.json",
                "pyproject.toml",
                "go.mod",
                "pom.xml",
                "build.gradle",
                "build.gradle.kts",
                "pubspec.yaml",
            ]
            .iter()
            .any(|m| dir.join(m).is_file());
            if !has_manifest {
                continue;
            }
            if let Some(latest) = newest_project_mtime(&dir, 2)
                && latest >= cutoff
                && best.as_ref().is_none_or(|(t, _)| latest > *t)
            {
                best = Some((latest, dir));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn newest_project_mtime(dir: &Path, depth: usize) -> Option<SystemTime> {
    if depth == 0 {
        return None;
    }
    let mut newest: Option<SystemTime> = None;
    let rd = fs::read_dir(dir).ok()?;
    for entry in rd.flatten().take(40) {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ignored_dir(&name) || name.starts_with('.') {
            continue;
        }
        let cand = if p.is_dir() {
            newest_project_mtime(&p, depth - 1)
        } else {
            entry.metadata().ok().and_then(|m| m.modified().ok())
        };
        if let Some(t) = cand
            && newest.is_none_or(|cur| t > cur)
        {
            newest = Some(t);
        }
    }
    newest
}

/// Extracts lightweight language/platform keywords from window titles when no project is bound.
pub fn extract_title_tech_cues(window_title: &str) -> Vec<&'static str> {
    let lower = window_title.to_ascii_lowercase();
    let padded = format!(" {lower} ");
    let mut cues = Vec::new();
    let candidates: [(&[&str], &'static str); 10] = [
        (&[" rust ", "rust ", " rust", "cargo"], "Rust"),
        (&[" win32 ", "windows ", " windows"], "Windows"),
        (&[" python ", "django", "fastapi", "pytorch"], "Python"),
        (&[" typescript ", " react ", " next.js ", " vue "], "TypeScript/Web"),
        (&[" golang ", " go "], "Go"),
        (&[" c++ ", " cpp ", " cmake "], "C++"),
        (&[" electron "], "Electron"),
        (&[" tauri "], "Tauri"),
        (&[" docker ", " kubernetes "], "Container"),
        (&[" sql ", " postgres ", " sqlite "], "Database"),
    ];
    for (needles, label) in candidates {
        if needles.iter().any(|n| padded.contains(n)) {
            cues.push(label);
        }
    }
    cues
}

fn find_named_subdir(root: &Path, target_name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = fs::read_dir(root).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if is_ignored_dir(&name) {
            continue;
        }
        if name.eq_ignore_ascii_case(target_name) {
            return Some(path);
        }
        subdirs.push(path);
    }
    if depth > 1 {
        for sub in subdirs.into_iter().take(24) {
            if let Some(found) = find_named_subdir(&sub, target_name, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

fn is_ignored_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        ".git" | "target" | "node_modules" | "dist" | "build" | ".venv" | "venv" | "__pycache__" | "out" | ".next"
    )
}

/// Inspects a local project directory using structured manifest parsing, agent rules, and Git focus.
pub fn inspect_project_profile(dir: &Path, include_git_focus: bool) -> ProjectProfile {
    let dir_name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.to_string_lossy().into_owned());

    let mut stacks = Vec::new();
    let mut detected_name = None;

    // Rust: Cargo.toml (exact TOML parsing)
    let cargo_path = dir.join("Cargo.toml");
    if cargo_path.is_file()
        && let Some(raw) = read_bounded_utf8(&cargo_path, MAX_MANIFEST_BYTES)
    {
        if let Ok(doc) = toml::from_str::<toml::Value>(&raw) {
            let mut lang = "Rust".to_owned();
            if let Some(pkg) = doc.get("package").and_then(toml::Value::as_table) {
                if let Some(ed) = pkg.get("edition").and_then(toml::Value::as_str) {
                    lang.push_str(&format!(" (edition {ed})"));
                }
                if let Some(name) = pkg.get("name").and_then(toml::Value::as_str) {
                    detected_name = Some(name.to_owned());
                }
            }
            let has_dep = |dep_name: &str| -> bool {
                doc.get("dependencies")
                    .and_then(toml::Value::as_table)
                    .is_some_and(|t| t.contains_key(dep_name))
                    || doc
                        .get("workspace")
                        .and_then(|w| w.get("dependencies"))
                        .and_then(toml::Value::as_table)
                        .is_some_and(|t| t.contains_key(dep_name))
            };
            let mut crates = Vec::new();
            for (needle, label) in [
                ("windows", "原生 Win32 (windows-rs)"),
                ("eframe", "eframe/egui"),
                ("tauri", "Tauri"),
                ("slint", "Slint"),
                ("tokio", "tokio"),
                ("reqwest", "reqwest"),
                ("axum", "axum"),
                ("actix-web", "actix-web"),
                ("serde", "serde"),
            ] {
                if has_dep(needle) {
                    crates.push(label);
                }
            }
            if doc.get("workspace").is_some() {
                crates.push("Workspace");
            }
            if crates.is_empty() {
                stacks.push(lang);
            } else {
                stacks.push(format!("{lang} [{}]", crates.join(", ")));
            }
        } else {
            stacks.push("Rust".to_owned());
        }
    }

    // Node / TypeScript: package.json (exact JSON parsing)
    let pkg_path = dir.join("package.json");
    if pkg_path.is_file()
        && let Some(raw) = read_bounded_utf8(&pkg_path, MAX_MANIFEST_BYTES)
    {
        if let Ok(doc) = serde_json::from_str::<serde_json::Value>(&raw) {
            let has_pkg = |name: &str| -> bool {
                doc.get("dependencies").and_then(|d| d.get(name)).is_some()
                    || doc.get("devDependencies").and_then(|d| d.get(name)).is_some()
            };
            let mut tags = Vec::new();
            if has_pkg("typescript") || dir.join("tsconfig.json").is_file() {
                tags.push("TypeScript");
            } else {
                tags.push("JavaScript");
            }
            for (needle, label) in [
                ("next", "Next.js"),
                ("react", "React"),
                ("vue", "Vue"),
                ("svelte", "Svelte"),
                ("electron", "Electron"),
                ("tailwindcss", "Tailwind CSS"),
                ("vite", "Vite"),
            ] {
                if has_pkg(needle) {
                    tags.push(label);
                }
            }
            if dir.join("pnpm-workspace.yaml").is_file() {
                tags.push("Monorepo (pnpm)");
            }
            stacks.push(tags.join(" + "));
        } else {
            stacks.push("JavaScript/Node".to_owned());
        }
    }

    // Python
    if dir.join("pyproject.toml").is_file() || dir.join("requirements.txt").is_file() {
        let mut tags = vec!["Python"];
        if let Some(raw) = read_bounded_utf8(&dir.join("pyproject.toml"), MAX_MANIFEST_BYTES)
            .or_else(|| read_bounded_utf8(&dir.join("requirements.txt"), MAX_MANIFEST_BYTES))
        {
            let lower = raw.to_ascii_lowercase();
            for (needle, label) in [
                ("fastapi", "FastAPI"),
                ("django", "Django"),
                ("flask", "Flask"),
                ("pytorch", "PyTorch"),
                ("torch", "PyTorch"),
                ("pydantic", "Pydantic"),
            ] {
                if lower.contains(needle) {
                    tags.push(label);
                }
            }
        }
        stacks.push(tags.join(" + "));
    }

    // Go
    if dir.join("go.mod").is_file() {
        stacks.push("Go".to_owned());
    }

    // C/C++
    if dir.join("CMakeLists.txt").is_file() {
        stacks.push("C/C++ (CMake)".to_owned());
    }

    // Java / Kotlin
    if dir.join("pom.xml").is_file() {
        stacks.push("Java (Maven)".to_owned());
    } else if dir.join("build.gradle").is_file() || dir.join("build.gradle.kts").is_file() {
        stacks.push("Java/Kotlin (Gradle)".to_owned());
    }

    // Flutter / Dart
    if dir.join("pubspec.yaml").is_file() {
        stacks.push("Flutter/Dart".to_owned());
    }

    // PHP
    if dir.join("composer.json").is_file() {
        stacks.push("PHP (Composer)".to_owned());
    }

    // C# / .NET
    if let Ok(rd) = fs::read_dir(dir) {
        let has_dotnet = rd.flatten().any(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.ends_with(".csproj") || name.ends_with(".sln")
        });
        if has_dotnet {
            stacks.push("C# / .NET".to_owned());
        }
    }

    let structure_summary = summarize_structure(dir);
    let readme_hint = extract_readme_hint(dir);
    let agent_rules_hint = extract_agent_rules_hint(dir);

    let (git_branch, mut recent_files, recent_commits) = if include_git_focus {
        inspect_git_focus(dir)
    } else {
        (None, Vec::new(), Vec::new())
    };

    if include_git_focus && recent_files.is_empty() {
        recent_files = scan_recent_modified_files(dir, 6);
    }

    ProjectProfile {
        name: detected_name.unwrap_or(dir_name),
        root: dir.to_path_buf(),
        stack_summary: stacks.join("; "),
        structure_summary,
        readme_hint,
        agent_rules_hint,
        git_branch,
        recent_files,
        recent_commits,
    }
}

fn read_bounded_utf8(path: &Path, max_bytes: usize) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; max_bytes];
    let n = file.read(&mut buf).ok()?;
    buf.truncate(n);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn summarize_structure(dir: &Path) -> String {
    let mut top = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_ignored_dir(&name) || name.starts_with('.') {
                continue;
            }
            if entry.path().is_dir() {
                top.push(format!("{name}/"));
            } else {
                top.push(name);
            }
        }
    }
    top.sort();
    top.truncate(10);

    let mut summary = top.join(", ");
    let src_dir = dir.join("src");
    if src_dir.is_dir()
        && let Ok(rd) = fs::read_dir(&src_dir)
    {
        let mut src_items = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_dir() {
                src_items.push(format!("{name}/"));
            } else {
                src_items.push(name);
            }
        }
        src_items.sort();
        src_items.truncate(12);
        if !src_items.is_empty() {
            summary.push_str(&format!(" | src/: {}", src_items.join(", ")));
        }
    }
    summary
}

fn extract_readme_hint(dir: &Path) -> Option<String> {
    for candidate in ["README.md", "readme.md", "README.txt"] {
        let p = dir.join(candidate);
        if p.is_file()
            && let Some(raw) = read_bounded_utf8(&p, 1024)
        {
            let lines: Vec<String> = raw
                .lines()
                .map(|l| l.trim().trim_start_matches('#').trim().to_owned())
                .filter(|l| !l.is_empty() && !l.starts_with('!') && !l.starts_with('['))
                .take(2)
                .collect();
            if !lines.is_empty() {
                return Some(truncate_chars(&lines.join(" — "), 140));
            }
        }
    }
    None
}

fn extract_agent_rules_hint(dir: &Path) -> Option<String> {
    for candidate in [
        "AGENTS.md",
        "CLAUDE.md",
        ".cursorrules",
        ".github/copilot-instructions.md",
    ] {
        let p = dir.join(candidate);
        if p.is_file()
            && let Some(raw) = read_bounded_utf8(&p, 1536)
        {
            let lines: Vec<String> = raw
                .lines()
                .map(|l| l.trim().trim_start_matches('#').trim_start_matches(['-', '*']).trim().to_owned())
                .filter(|l| !l.is_empty())
                .take(3)
                .collect();
            if !lines.is_empty() {
                return Some(truncate_chars(&format!("[{candidate}] {}", lines.join(" | ")), 180));
            }
        }
    }
    None
}

fn inspect_git_focus(dir: &Path) -> (Option<String>, Vec<String>, Vec<String>) {
    if !dir.join(".git").exists() {
        return (None, Vec::new(), Vec::new());
    }

    let mut branch = None;
    let mut files = Vec::new();
    if let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["status", "--short", "--branch"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some(b) = line.strip_prefix("## ") {
                let clean = b.split("...").next().unwrap_or(b).trim();
                if !clean.is_empty() {
                    branch = Some(clean.to_owned());
                }
            } else if line.len() > 3 && files.len() < 8 {
                files.push(line.trim().to_owned());
            }
        }
    }

    let mut commits = Vec::new();
    if let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["log", "-n", "3", "--oneline"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines().take(3) {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                commits.push(truncate_chars(trimmed, 70));
            }
        }
    }

    (branch, files, commits)
}

fn scan_recent_modified_files(dir: &Path, limit: usize) -> Vec<String> {
    let mut collected: Vec<(SystemTime, String)> = Vec::new();
    let cutoff = SystemTime::now().checked_sub(Duration::from_secs(48 * 3600));

    let src = dir.join("src");
    if src.is_dir() {
        collect_mtimes(&src, dir, 3, cutoff, &mut collected);
    } else {
        collect_mtimes(dir, dir, 2, cutoff, &mut collected);
    }

    collected.sort_by_key(|a| std::cmp::Reverse(a.0));
    collected.into_iter().take(limit).map(|(_, rel)| rel).collect()
}

fn collect_mtimes(
    cur: &Path,
    root: &Path,
    depth: usize,
    cutoff: Option<SystemTime>,
    out: &mut Vec<(SystemTime, String)>,
) {
    if depth == 0 || out.len() >= 120 {
        return;
    }
    let Ok(rd) = fs::read_dir(cur) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if !is_ignored_dir(&name) && !name.starts_with('.') {
                collect_mtimes(&p, root, depth - 1, cutoff, out);
            }
        } else if let Ok(meta) = entry.metadata()
            && let Ok(mtime) = meta.modified()
        {
            if let Some(min_t) = cutoff
                && mtime < min_t
            {
                continue;
            }
            if let Ok(rel) = p.strip_prefix(root) {
                out.push((mtime, rel.to_string_lossy().replace('\\', "/")));
            }
        }
    }
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_window_title_extracts_file_project_and_path() {
        let hints =
            parse_window_title_hints("Code.exe", "● settings.rs - Wandlet - Visual Studio Code");
        assert_eq!(hints.file_hint.as_deref(), Some("settings.rs"));
        assert_eq!(hints.project_hint.as_deref(), Some("Wandlet"));

        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let path_hints = parse_window_title_hints("WindowsTerminal.exe", manifest_dir);
        assert_eq!(path_hints.project_hint.as_deref(), Some("Wandlet"));
        assert_eq!(path_hints.path_hint.as_deref(), Some(Path::new(manifest_dir)));
    }

    #[test]
    fn inspect_project_profile_detects_rust_wandlet_and_recent_files() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let cache = ProjectProfileCache::default();
        let profile = cache.get_or_inspect(root, true);
        assert_eq!(profile.name, "wandlet");
        assert!(profile.stack_summary.contains("Rust"));
        assert!(profile.stack_summary.contains("windows-rs"));
        assert!(profile.structure_summary.contains("src/"));
        assert!(!profile.recent_files.is_empty());
    }

    #[test]
    fn session_memory_records_bounds_and_clears() {
        let mut mem = SessionMemory::default();
        let key = "antigravity.exe|wandlet";
        for i in 1..=5 {
            mem.record(key, &format!("orig {i}"), &format!("opt {i}"), 3);
        }
        let turns = mem.recent_turns(key, 3);
        assert_eq!(turns.len(), 3);
        assert_eq!(turns[0].original, "orig 3");
        assert_eq!(turns[2].original, "orig 5");

        mem.clear(key);
        assert_eq!(mem.turn_count(key), 0);
    }

    #[test]
    fn compose_prompts_supports_zh_en_and_redaction_rule() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let profile = inspect_project_profile(root, true);
        let snap = ContextSnapshot {
            host_kind: HostKind::AiCodingAgent,
            process_name: "Antigravity.exe".to_owned(),
            window_title: "settings.rs - Wandlet - Antigravity".to_owned(),
            title_hints: TitleHints {
                file_hint: Some("settings.rs".to_owned()),
                project_hint: Some("Wandlet".to_owned()),
                path_hint: None,
            },
            project: Some(profile),
            recent_turns: Vec::new(),
            clipboard_ref: None,
            session_key: "antigravity.exe|wandlet".to_owned(),
        };

        let (sys_zh, user_zh) = compose_prompts("Base system", "设置界面太丑了", Some(&snap), 1600);
        assert!(sys_zh.contains("上下文对齐与克制输出规则"));
        assert!(user_zh.contains("Rust"));

        let (sys_en, user_en) = compose_prompts_localized(
            "Base system",
            "Refactor settings UI",
            Some(&snap),
            1600,
            Lang::En,
            true,
        );
        assert!(sys_en.contains("Context Grounding & Restraint Rules"));
        assert!(sys_en.contains("{{SECRET_N}}"));
        assert!(user_en.contains("Original User Prompt"));
    }

    #[test]
    fn extract_title_tech_cues_detects_rust_and_windows() {
        let cues = extract_title_tech_cues("Building Windows Software In Rust");
        assert!(cues.contains(&"Rust"));
        assert!(cues.contains(&"Windows"));
    }
}
