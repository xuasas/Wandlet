use std::collections::BTreeSet;
use std::error::Error as StdError;
use std::str::FromStr;
use std::time::{Duration, Instant};

use reqwest::header::{HeaderName, HeaderValue};
use serde::Serialize;
use serde_json::{Value, json};
use tracing::warn;

use crate::config::{ApiConfig, ApiProtocol};
use crate::error::{Result, WandletError};
use crate::i18n::{self, Lang};
use crate::usage::{self, TokenUsage};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatTurn {
    pub role: String,
    pub content: String,
}

impl ChatTurn {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_owned(),
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_owned(),
            content: content.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Thinking(usize),
    Delta(String),
    Usage(TokenUsage),
    Done,
    Error(String),
}

#[derive(Debug, Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Debug, Serialize)]
struct StreamOptions {
    include_usage: bool,
}

#[derive(Debug, Serialize)]
struct ChatCompletionsRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<StreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_completion_tokens: Option<u32>,
}

/// Builds the full OpenAI `/chat/completions` URL from a user-configured base URL.
pub fn build_chat_completions_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.openai.com/v1/chat/completions".to_owned();
    }
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}/chat/completions")
    }
}

/// Builds the OpenAI `/models` endpoint URL from a user-configured base URL.
pub fn build_models_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.openai.com/v1/models".to_owned();
    }
    if let Some(prefix) = trimmed.strip_suffix("/chat/completions") {
        format!("{prefix}/models")
    } else if trimmed.ends_with("/models") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}/models")
    }
}

/// Builds the Anthropic `/v1/messages` URL from a base URL.
pub fn build_anthropic_messages_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.anthropic.com/v1/messages".to_owned();
    }
    if trimmed.ends_with("/messages") {
        trimmed.to_owned()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/messages")
    } else {
        format!("{trimmed}/v1/messages")
    }
}

/// Builds the Anthropic `/v1/models` URL from a base URL.
pub fn build_anthropic_models_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.anthropic.com/v1/models".to_owned();
    }
    if let Some(prefix) = trimmed.strip_suffix("/messages") {
        format!("{prefix}/models")
    } else if trimmed.ends_with("/models") {
        trimmed.to_owned()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/models")
    } else {
        format!("{trimmed}/v1/models")
    }
}

/// Builds the Gemini `:streamGenerateContent?alt=sse` URL from a base URL and model name.
pub fn build_gemini_stream_url(base_url: &str, model: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let root = if trimmed.is_empty() {
        "https://generativelanguage.googleapis.com/v1beta"
    } else {
        trimmed
    };
    let clean_model = model.trim().trim_start_matches("models/");
    format!("{root}/models/{clean_model}:streamGenerateContent?alt=sse")
}

/// Builds the Gemini `:generateContent` URL for connectivity checks.
pub fn build_gemini_generate_url(base_url: &str, model: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let root = if trimmed.is_empty() {
        "https://generativelanguage.googleapis.com/v1beta"
    } else {
        trimmed
    };
    let clean_model = model.trim().trim_start_matches("models/");
    format!("{root}/models/{clean_model}:generateContent")
}

/// Builds the Gemini `/models` listing URL.
pub fn build_gemini_models_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let root = if trimmed.is_empty() {
        "https://generativelanguage.googleapis.com/v1beta"
    } else {
        trimmed
    };
    if root.ends_with("/models") {
        root.to_owned()
    } else {
        format!("{root}/models")
    }
}

/// Parses model IDs from OpenAI `{"data":[...]}`, Ollama/Gemini `{"models":[...]}`, or raw arrays.
pub fn parse_models_response(body: &str) -> Result<Vec<String>> {
    let json: Value = serde_json::from_str(body)
        .map_err(|e| WandletError::Llm(format!("invalid models JSON: {e}")))?;

    if let Some(err) = extract_error_message(&json) {
        return Err(WandletError::Llm(err));
    }

    let mut set = BTreeSet::new();
    let collect_arr = |arr: &[Value], out: &mut BTreeSet<String>| {
        for item in arr {
            if let Some(s) = item.as_str() {
                let id = s.trim().trim_start_matches("models/");
                if !id.is_empty() {
                    out.insert(id.to_owned());
                }
            } else if let Some(id) = item
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| item.get("name").and_then(Value::as_str))
                .or_else(|| item.get("model").and_then(Value::as_str))
            {
                let id = id.trim().trim_start_matches("models/");
                if !id.is_empty() {
                    out.insert(id.to_owned());
                }
            }
        }
    };

    if let Some(arr) = json.get("data").and_then(Value::as_array) {
        collect_arr(arr, &mut set);
    }
    if set.is_empty()
        && let Some(arr) = json.get("models").and_then(Value::as_array)
    {
        collect_arr(arr, &mut set);
    }
    if set.is_empty()
        && let Some(arr) = json.as_array()
    {
        collect_arr(arr, &mut set);
    }

    Ok(set.into_iter().collect())
}

/// Stateful byte-buffered OpenAI SSE parser so multi-byte UTF-8 characters split across
/// TCP chunks never decode into replacement characters.
#[derive(Debug, Default)]
pub struct SseLineParser {
    buf: Vec<u8>,
    finished: bool,
    saw_finish_reason: bool,
    emitted_delta: bool,
    thinking_chars: usize,
}

impl SseLineParser {
    pub fn has_completed_cleanly(&self) -> bool {
        self.saw_finish_reason && self.emitted_delta
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<StreamEvent> {
        if self.finished || bytes.is_empty() {
            return Vec::new();
        }
        self.buf.extend_from_slice(bytes);
        let mut events = Vec::new();

        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            if line_bytes.ends_with(b"\n") {
                line_bytes.pop();
            }
            if line_bytes.ends_with(b"\r") {
                line_bytes.pop();
            }
            self.process_line_bytes(&line_bytes, &mut events);
            if self.finished {
                break;
            }
        }
        events
    }

    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if !self.finished && !self.buf.is_empty() {
            let mut rem = std::mem::take(&mut self.buf);
            if rem.ends_with(b"\r") {
                rem.pop();
            }
            self.process_line_bytes(&rem, &mut events);
        }
        if !self.finished {
            self.finished = true;
            events.push(StreamEvent::Done);
        }
        events
    }

    fn process_line_bytes(&mut self, line_bytes: &[u8], out: &mut Vec<StreamEvent>) {
        if line_bytes.is_empty() {
            return;
        }
        let line = String::from_utf8_lossy(line_bytes);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(':') {
            return;
        }
        let Some(data) = trimmed.strip_prefix("data:") else {
            return;
        };
        let payload = data.trim();
        if payload.is_empty() {
            return;
        }
        if payload == "[DONE]" {
            self.finished = true;
            out.push(StreamEvent::Done);
            return;
        }

        if let Ok(json) = serde_json::from_str::<Value>(payload) {
            if let Some(err_msg) = extract_error_message(&json) {
                self.finished = true;
                out.push(StreamEvent::Error(err_msg));
                return;
            }
            if let Some(reason) = json
                .get("choices")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("finish_reason"))
                .and_then(Value::as_str)
                && !reason.is_empty()
            {
                self.saw_finish_reason = true;
            }
            if let Some(u) = extract_usage(&json) {
                out.push(StreamEvent::Usage(u));
            }
            if let Some(thinking) = extract_reasoning_text(&json)
                && !thinking.is_empty()
            {
                self.thinking_chars = self.thinking_chars.saturating_add(thinking.chars().count());
                out.push(StreamEvent::Thinking(self.thinking_chars));
            }
            if let Some(delta) = extract_delta_text(&json)
                && !delta.is_empty()
            {
                self.emitted_delta = true;
                out.push(StreamEvent::Delta(delta));
            }
        }
    }
}

/// Stateful byte-buffered Anthropic Messages API SSE parser.
#[derive(Debug, Default)]
pub struct AnthropicSseParser {
    buf: Vec<u8>,
    finished: bool,
    input_tokens: u64,
    output_tokens: u64,
    thinking_chars: usize,
    emitted_delta: bool,
    saw_stop: bool,
}

impl AnthropicSseParser {
    pub fn has_completed_cleanly(&self) -> bool {
        self.saw_stop && self.emitted_delta
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<StreamEvent> {
        if self.finished || bytes.is_empty() {
            return Vec::new();
        }
        self.buf.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            if line_bytes.ends_with(b"\n") {
                line_bytes.pop();
            }
            if line_bytes.ends_with(b"\r") {
                line_bytes.pop();
            }
            self.process_line(&line_bytes, &mut events);
            if self.finished {
                break;
            }
        }
        events
    }

    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if !self.finished && !self.buf.is_empty() {
            let mut rem = std::mem::take(&mut self.buf);
            if rem.ends_with(b"\r") {
                rem.pop();
            }
            self.process_line(&rem, &mut events);
        }
        if self.input_tokens > 0 || self.output_tokens > 0 {
            events.push(StreamEvent::Usage(TokenUsage {
                prompt_tokens: self.input_tokens,
                completion_tokens: self.output_tokens,
                total_tokens: self.input_tokens.saturating_add(self.output_tokens),
                estimated: false,
            }));
        }
        if !self.finished {
            self.finished = true;
            events.push(StreamEvent::Done);
        }
        events
    }

    fn process_line(&mut self, line_bytes: &[u8], out: &mut Vec<StreamEvent>) {
        if line_bytes.is_empty() {
            return;
        }
        let line = String::from_utf8_lossy(line_bytes);
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            return;
        };
        let payload = data.trim();
        if payload.is_empty() {
            return;
        }
        let Ok(json) = serde_json::from_str::<Value>(payload) else {
            return;
        };
        if let Some(err) = extract_error_message(&json) {
            self.finished = true;
            out.push(StreamEvent::Error(err));
            return;
        }
        match json.get("type").and_then(Value::as_str).unwrap_or("") {
            "message_start" => {
                if let Some(in_t) = json
                    .get("message")
                    .and_then(|m| m.get("usage"))
                    .and_then(|u| u.get("input_tokens"))
                    .and_then(Value::as_u64)
                {
                    self.input_tokens = in_t;
                }
            }
            "content_block_delta" => {
                if let Some(d) = json.get("delta") {
                    match d.get("type").and_then(Value::as_str).unwrap_or("") {
                        "text_delta" => {
                            if let Some(text) = d.get("text").and_then(Value::as_str)
                                && !text.is_empty()
                            {
                                self.emitted_delta = true;
                                out.push(StreamEvent::Delta(text.to_owned()));
                            }
                        }
                        "thinking_delta" => {
                            if let Some(t) = d.get("thinking").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                self.thinking_chars = self.thinking_chars.saturating_add(t.chars().count());
                                out.push(StreamEvent::Thinking(self.thinking_chars));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "message_delta" => {
                if let Some(out_t) = json
                    .get("usage")
                    .and_then(|u| u.get("output_tokens"))
                    .and_then(Value::as_u64)
                {
                    self.output_tokens = out_t;
                }
                if json
                    .get("delta")
                    .and_then(|d| d.get("stop_reason"))
                    .and_then(Value::as_str)
                    .is_some()
                {
                    self.saw_stop = true;
                }
            }
            "message_stop" => {
                self.saw_stop = true;
                if self.input_tokens > 0 || self.output_tokens > 0 {
                    out.push(StreamEvent::Usage(TokenUsage {
                        prompt_tokens: self.input_tokens,
                        completion_tokens: self.output_tokens,
                        total_tokens: self.input_tokens.saturating_add(self.output_tokens),
                        estimated: false,
                    }));
                }
                self.finished = true;
                out.push(StreamEvent::Done);
            }
            _ => {}
        }
    }
}

/// Stateful byte-buffered Gemini `:streamGenerateContent?alt=sse` parser.
#[derive(Debug, Default)]
pub struct GeminiSseParser {
    buf: Vec<u8>,
    finished: bool,
    thinking_chars: usize,
    emitted_delta: bool,
    saw_finish: bool,
}

impl GeminiSseParser {
    pub fn has_completed_cleanly(&self) -> bool {
        self.saw_finish && self.emitted_delta
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<StreamEvent> {
        if self.finished || bytes.is_empty() {
            return Vec::new();
        }
        self.buf.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            if line_bytes.ends_with(b"\n") {
                line_bytes.pop();
            }
            if line_bytes.ends_with(b"\r") {
                line_bytes.pop();
            }
            self.process_line(&line_bytes, &mut events);
            if self.finished {
                break;
            }
        }
        events
    }

    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if !self.finished && !self.buf.is_empty() {
            let mut rem = std::mem::take(&mut self.buf);
            if rem.ends_with(b"\r") {
                rem.pop();
            }
            self.process_line(&rem, &mut events);
        }
        if !self.finished {
            self.finished = true;
            events.push(StreamEvent::Done);
        }
        events
    }

    fn process_line(&mut self, line_bytes: &[u8], out: &mut Vec<StreamEvent>) {
        if line_bytes.is_empty() {
            return;
        }
        let line = String::from_utf8_lossy(line_bytes);
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            return;
        };
        let payload = data.trim();
        if payload.is_empty() {
            return;
        }
        let Ok(json) = serde_json::from_str::<Value>(payload) else {
            return;
        };
        if let Some(err) = extract_error_message(&json) {
            self.finished = true;
            out.push(StreamEvent::Error(err));
            return;
        }
        if let Some(cand) = json.get("candidates").and_then(|c| c.get(0)) {
            if cand.get("finishReason").and_then(Value::as_str).is_some() {
                self.saw_finish = true;
            }
            if let Some(parts) = cand
                .get("content")
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
            {
                for part in parts {
                    let is_thought = part.get("thought").and_then(Value::as_bool).unwrap_or(false);
                    if let Some(text) = part.get("text").and_then(Value::as_str)
                        && !text.is_empty()
                    {
                        if is_thought {
                            self.thinking_chars =
                                self.thinking_chars.saturating_add(text.chars().count());
                            out.push(StreamEvent::Thinking(self.thinking_chars));
                        } else {
                            self.emitted_delta = true;
                            out.push(StreamEvent::Delta(text.to_owned()));
                        }
                    }
                }
            }
        }
        if let Some(meta) = json.get("usageMetadata") {
            let prompt_tokens = meta.get("promptTokenCount").and_then(Value::as_u64).unwrap_or(0);
            let completion_tokens = meta
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let total_tokens = meta
                .get("totalTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or_else(|| prompt_tokens.saturating_add(completion_tokens));
            if total_tokens > 0 {
                out.push(StreamEvent::Usage(TokenUsage {
                    prompt_tokens,
                    completion_tokens,
                    total_tokens,
                    estimated: false,
                }));
            }
        }
    }
}

fn extract_delta_text(json: &Value) -> Option<String> {
    let choice = json.get("choices")?.get(0)?;
    if let Some(content) = choice
        .get("delta")
        .and_then(|d| d.get("content"))
        .and_then(Value::as_str)
    {
        return Some(content.to_owned());
    }
    if let Some(content) = choice
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
    {
        return Some(content.to_owned());
    }
    None
}

fn extract_reasoning_text(json: &Value) -> Option<String> {
    let delta = json.get("choices")?.get(0)?.get("delta")?;
    delta
        .get("reasoning_content")
        .or_else(|| delta.get("reasoning"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn extract_usage(json: &Value) -> Option<TokenUsage> {
    let u = json.get("usage")?;
    let prompt_tokens = u
        .get("prompt_tokens")
        .and_then(Value::as_u64)
        .or_else(|| u.get("input_tokens").and_then(Value::as_u64))
        .unwrap_or(0);
    let completion_tokens = u
        .get("completion_tokens")
        .and_then(Value::as_u64)
        .or_else(|| u.get("output_tokens").and_then(Value::as_u64))
        .unwrap_or(0);
    let total_tokens = u
        .get("total_tokens")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| prompt_tokens.saturating_add(completion_tokens));
    if prompt_tokens == 0 && completion_tokens == 0 && total_tokens == 0 {
        return None;
    }
    Some(TokenUsage {
        prompt_tokens,
        completion_tokens,
        total_tokens,
        estimated: false,
    })
}

fn redact_secrets(text: &str, api_key: Option<&str>) -> String {
    let Some(key) = api_key.map(str::trim).filter(|k| k.len() >= 6) else {
        return text.to_owned();
    };
    text.replace(key, "[REDACTED]")
}

fn redact_all_secrets(text: &str, cfg: &ApiConfig, api_key: Option<&str>) -> String {
    let mut out = redact_secrets(text, api_key);
    for (k, v) in &cfg.custom_headers {
        let kl = k.to_ascii_lowercase();
        if (kl.contains("key") || kl.contains("auth") || kl.contains("token") || kl.contains("secret"))
            && v.trim().len() >= 6
        {
            out = out.replace(v.trim(), "[REDACTED]");
        }
    }
    out
}

fn apply_custom_headers(mut req: reqwest::RequestBuilder, cfg: &ApiConfig) -> reqwest::RequestBuilder {
    for (k, v) in &cfg.custom_headers {
        if let (Ok(name), Ok(val)) = (HeaderName::from_str(k.trim()), HeaderValue::from_str(v.trim())) {
            req = req.header(name, val);
        }
    }
    req
}

fn should_retry_without_stream_options(status: reqwest::StatusCode, err_body: &str) -> bool {
    if status.as_u16() != 400 && status.as_u16() != 422 {
        return false;
    }
    let lower = err_body.to_ascii_lowercase();
    lower.contains("stream_options")
        || lower.contains("include_usage")
        || lower.contains("extra_forbidden")
        || lower.contains("unknown field")
        || lower.contains("unrecognized request argument")
}

fn should_retry_without_temperature(status: reqwest::StatusCode, err_body: &str) -> bool {
    if status.as_u16() != 400 && status.as_u16() != 422 {
        return false;
    }
    let lower = err_body.to_ascii_lowercase();
    lower.contains("temperature")
        && (lower.contains("unsupported")
            || lower.contains("not supported")
            || lower.contains("only the default"))
}

fn should_retry_with_max_completion_tokens(status: reqwest::StatusCode, err_body: &str) -> bool {
    if status.as_u16() != 400 && status.as_u16() != 422 {
        return false;
    }
    let lower = err_body.to_ascii_lowercase();
    lower.contains("max_completion_tokens") || (lower.contains("max_tokens") && lower.contains("unsupported"))
}

fn retry_delay_for_transient_status(resp: &reqwest::Response) -> Option<Duration> {
    let code = resp.status().as_u16();
    if !matches!(code, 429 | 502 | 503 | 504) {
        return None;
    }
    if let Some(secs) = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        Some(Duration::from_secs(secs.min(3)))
    } else {
        Some(Duration::from_millis(800))
    }
}

fn extract_error_message(json: &Value) -> Option<String> {
    let err = json.get("error")?;
    if let Some(msg) = err.get("message").and_then(Value::as_str) {
        return Some(msg.to_owned());
    }
    if let Some(s) = err.as_str() {
        return Some(s.to_owned());
    }
    Some(err.to_string())
}

fn format_http_error(status: reqwest::StatusCode, body: &str) -> String {
    if let Ok(json) = serde_json::from_str::<Value>(body)
        && let Some(msg) = extract_error_message(&json)
    {
        return format!("HTTP {}: {msg}", status.as_u16());
    }
    let snippet: String = body.trim().chars().take(240).collect();
    if snippet.is_empty() {
        format!("HTTP {}", status.as_u16())
    } else {
        format!("HTTP {}: {snippet}", status.as_u16())
    }
}

fn format_error_chain(err: &dyn StdError) -> String {
    let mut msg = err.to_string();
    let mut cur = err.source();
    while let Some(src) = cur {
        let s = src.to_string();
        if !s.is_empty() && !msg.contains(&s) {
            msg.push_str(": ");
            msg.push_str(&s);
        }
        cur = src.source();
    }
    msg
}

/// Shared async multi-protocol LLM client (OpenAI / Anthropic / Gemini).
#[derive(Clone)]
pub struct LlmClient {
    http: reqwest::Client,
}

impl LlmClient {
    pub fn new() -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .tcp_keepalive(Some(Duration::from_secs(15)))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| WandletError::Llm(format!("failed to initialize HTTP client: {e}")))?;
        Ok(Self { http })
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    /// Streams a single-turn optimization (convenience wrapper over `stream_messages`).
    pub async fn stream_optimize<F>(
        &self,
        cfg: &ApiConfig,
        system_prompt: &str,
        user_prompt: &str,
        on_event: F,
    ) where
        F: FnMut(StreamEvent) + Send,
    {
        let turns = [ChatTurn::user(user_prompt)];
        self.stream_messages(cfg, system_prompt, &turns, Lang::Zh, on_event)
            .await;
    }

    /// Streams multi-turn prompt optimization/refinement over OpenAI, Anthropic, or Gemini.
    pub async fn stream_messages<F>(
        &self,
        cfg: &ApiConfig,
        system_prompt: &str,
        turns: &[ChatTurn],
        lang: Lang,
        on_event: F,
    ) where
        F: FnMut(StreamEvent) + Send,
    {
        let header_timeout = Duration::from_secs(cfg.timeout_secs.clamp(10, 300));
        let chunk_idle_timeout = Duration::from_secs(cfg.timeout_secs.clamp(15, 300));
        self.stream_messages_with_timeouts(
            cfg,
            system_prompt,
            turns,
            lang,
            header_timeout,
            chunk_idle_timeout,
            on_event,
        )
        .await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream_messages_with_timeouts<F>(
        &self,
        cfg: &ApiConfig,
        system_prompt: &str,
        turns: &[ChatTurn],
        lang: Lang,
        header_timeout: Duration,
        chunk_idle_timeout: Duration,
        mut on_event: F,
    ) where
        F: FnMut(StreamEvent) + Send,
    {
        if !cfg.has_usable_credentials() {
            on_event(StreamEvent::Error(
                i18n::tr(
                    lang,
                    "未配置 API Key。请在设置中填写 API Key 或设置 WANDLET_API_KEY / OPENAI_API_KEY 环境变量。",
                    "API Key is missing. Set it in Settings or via WANDLET_API_KEY / OPENAI_API_KEY env vars.",
                )
                .to_owned(),
            ));
            return;
        }

        match cfg.protocol {
            ApiProtocol::OpenAi => {
                self.stream_openai(
                    cfg,
                    system_prompt,
                    turns,
                    lang,
                    header_timeout,
                    chunk_idle_timeout,
                    &mut on_event,
                )
                .await;
            }
            ApiProtocol::Anthropic => {
                self.stream_anthropic(
                    cfg,
                    system_prompt,
                    turns,
                    lang,
                    header_timeout,
                    chunk_idle_timeout,
                    &mut on_event,
                )
                .await;
            }
            ApiProtocol::Gemini => {
                self.stream_gemini(
                    cfg,
                    system_prompt,
                    turns,
                    lang,
                    header_timeout,
                    chunk_idle_timeout,
                    &mut on_event,
                )
                .await;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream_openai<F>(
        &self,
        cfg: &ApiConfig,
        system_prompt: &str,
        turns: &[ChatTurn],
        lang: Lang,
        header_timeout: Duration,
        chunk_idle_timeout: Duration,
        on_event: &mut F,
    ) where
        F: FnMut(StreamEvent) + Send,
    {
        let api_key = cfg.effective_api_key();
        let url = build_chat_completions_url(&cfg.base_url);

        let mut use_stream_options = true;
        let mut use_temperature = true;
        let mut did_transient_retry = false;

        let mut resp = loop {
            let mut messages = Vec::with_capacity(turns.len() + 1);
            messages.push(ChatMessage {
                role: "system",
                content: system_prompt,
            });
            for t in turns {
                messages.push(ChatMessage {
                    role: t.role.as_str(),
                    content: t.content.as_str(),
                });
            }

            let body = ChatCompletionsRequest {
                model: cfg.model.trim(),
                messages,
                temperature: use_temperature.then_some(cfg.temperature),
                stream: true,
                stream_options: use_stream_options.then_some(StreamOptions {
                    include_usage: true,
                }),
                max_tokens: None,
                max_completion_tokens: None,
            };

            let mut req = self
                .http
                .post(&url)
                .header("Accept", "text/event-stream")
                .header("Accept-Encoding", "identity")
                .json(&body);
            if let Some(key) = api_key.as_deref() {
                req = req.bearer_auth(key);
            }
            req = apply_custom_headers(req, cfg);

            let candidate = match tokio::time::timeout(header_timeout, req.send()).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    let detail = redact_all_secrets(&format_error_chain(&e), cfg, api_key.as_deref());
                    warn!("LLM request failed: {detail}");
                    let prefix = i18n::tr(lang, "网络请求失败", "Network request failed");
                    on_event(StreamEvent::Error(format!("{prefix}: {detail}")));
                    return;
                }
                Err(_) => {
                    let secs = header_timeout.as_secs();
                    on_event(StreamEvent::Error(match lang {
                        Lang::Zh => format!("连接或等待模型首包超时（{secs} 秒），请检查网络或调大超时时间"),
                        Lang::En => format!("Timed out waiting for first byte ({secs}s). Check network or timeout."),
                    }));
                    return;
                }
            };

            let status = candidate.status();
            if status.is_success() {
                break candidate;
            }
            if !did_transient_retry
                && let Some(delay) = retry_delay_for_transient_status(&candidate)
            {
                did_transient_retry = true;
                tokio::time::sleep(delay).await;
                continue;
            }
            let err_body = candidate.text().await.unwrap_or_default();
            if use_stream_options && should_retry_without_stream_options(status, &err_body) {
                use_stream_options = false;
                continue;
            }
            if use_temperature && should_retry_without_temperature(status, &err_body) {
                use_temperature = false;
                continue;
            }
            let msg = redact_all_secrets(&format_http_error(status, &err_body), cfg, api_key.as_deref());
            on_event(StreamEvent::Error(msg));
            return;
        };

        let mut saw_real_usage = false;
        let mut output_text = String::new();
        let prompt_text_len: u64 = turns
            .iter()
            .fold(usage::estimate_tokens(system_prompt), |acc, t| {
                acc.saturating_add(usage::estimate_tokens(&t.content))
            })
            .saturating_add(8);

        let mut emit_event = |ev: StreamEvent| match ev {
            StreamEvent::Delta(d) => {
                output_text.push_str(&d);
                on_event(StreamEvent::Delta(d));
            }
            StreamEvent::Thinking(n) => on_event(StreamEvent::Thinking(n)),
            StreamEvent::Usage(u) => {
                saw_real_usage = true;
                on_event(StreamEvent::Usage(u));
            }
            StreamEvent::Done => {
                if !saw_real_usage && !output_text.trim().is_empty() {
                    let completion_tokens = usage::estimate_tokens(&output_text);
                    on_event(StreamEvent::Usage(TokenUsage {
                        prompt_tokens: prompt_text_len,
                        completion_tokens,
                        total_tokens: prompt_text_len.saturating_add(completion_tokens),
                        estimated: true,
                    }));
                }
                on_event(StreamEvent::Done);
            }
            StreamEvent::Error(e) => {
                on_event(StreamEvent::Error(redact_all_secrets(&e, cfg, api_key.as_deref())));
            }
        };

        let is_sse = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));

        if !is_sse {
            match tokio::time::timeout(chunk_idle_timeout, resp.bytes()).await {
                Ok(Ok(bytes)) => {
                    let text = String::from_utf8_lossy(&bytes);
                    if let Ok(json) = serde_json::from_str::<Value>(&text) {
                        if let Some(err) = extract_error_message(&json) {
                            emit_event(StreamEvent::Error(err));
                            return;
                        }
                        if let Some(u) = extract_usage(&json) {
                            emit_event(StreamEvent::Usage(u));
                        }
                        if let Some(content) = extract_delta_text(&json) {
                            if !content.is_empty() {
                                emit_event(StreamEvent::Delta(content));
                            }
                            emit_event(StreamEvent::Done);
                            return;
                        }
                    }
                    let mut parser = SseLineParser::default();
                    for ev in parser.push_bytes(&bytes) {
                        emit_event(ev);
                    }
                    for ev in parser.finish() {
                        emit_event(ev);
                    }
                }
                Ok(Err(e)) => emit_event(StreamEvent::Error(format!(
                    "{}: {}",
                    i18n::tr(lang, "读取响应失败", "Failed to read response"),
                    format_error_chain(&e)
                ))),
                Err(_) => emit_event(StreamEvent::Error(match lang {
                    Lang::Zh => format!("等待响应体超时（{} 秒）", chunk_idle_timeout.as_secs()),
                    Lang::En => format!("Response body timed out ({}s)", chunk_idle_timeout.as_secs()),
                })),
            }
            return;
        }

        let mut parser = SseLineParser::default();
        loop {
            match tokio::time::timeout(chunk_idle_timeout, resp.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    let mut done = false;
                    for ev in parser.push_bytes(&chunk) {
                        if matches!(ev, StreamEvent::Done | StreamEvent::Error(_)) {
                            done = true;
                        }
                        emit_event(ev);
                    }
                    if done {
                        return;
                    }
                }
                Ok(Ok(None)) => {
                    for ev in parser.finish() {
                        emit_event(ev);
                    }
                    return;
                }
                Ok(Err(e)) => {
                    if parser.has_completed_cleanly() {
                        warn!(
                            "SSE socket closed after finish_reason; completing cleanly: {}",
                            redact_all_secrets(&e.to_string(), cfg, api_key.as_deref())
                        );
                        for ev in parser.finish() {
                            emit_event(ev);
                        }
                    } else {
                        let detail = redact_all_secrets(&format_error_chain(&e), cfg, api_key.as_deref());
                        warn!("SSE stream interrupted: {detail}");
                        emit_event(StreamEvent::Error(format!(
                            "{}: {detail}",
                            i18n::tr(lang, "流式读取中断", "Stream interrupted")
                        )));
                    }
                    return;
                }
                Err(_) => {
                    emit_event(StreamEvent::Error(match lang {
                        Lang::Zh => format!("流式接收超时（超过 {} 秒未收到新数据）", chunk_idle_timeout.as_secs()),
                        Lang::En => format!("Stream idle timeout ({}s with no data)", chunk_idle_timeout.as_secs()),
                    }));
                    return;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream_anthropic<F>(
        &self,
        cfg: &ApiConfig,
        system_prompt: &str,
        turns: &[ChatTurn],
        lang: Lang,
        header_timeout: Duration,
        chunk_idle_timeout: Duration,
        on_event: &mut F,
    ) where
        F: FnMut(StreamEvent) + Send,
    {
        let api_key = cfg.effective_api_key();
        let url = build_anthropic_messages_url(&cfg.base_url);
        let msgs: Vec<Value> = turns
            .iter()
            .map(|t| json!({ "role": t.role, "content": t.content }))
            .collect();
        let body = json!({
            "model": cfg.model.trim(),
            "max_tokens": 4096,
            "system": system_prompt,
            "messages": msgs,
            "temperature": cfg.temperature,
            "stream": true,
        });

        let mut req = self
            .http
            .post(&url)
            .header("Accept", "text/event-stream")
            .header("Accept-Encoding", "identity")
            .header("anthropic-version", "2023-06-01")
            .json(&body);
        if let Some(key) = api_key.as_deref() {
            req = req.header("x-api-key", key);
        }
        req = apply_custom_headers(req, cfg);

        let mut resp = match tokio::time::timeout(header_timeout, req.send()).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let detail = redact_all_secrets(&format_error_chain(&e), cfg, api_key.as_deref());
                on_event(StreamEvent::Error(format!(
                    "{}: {detail}",
                    i18n::tr(lang, "网络请求失败", "Network request failed")
                )));
                return;
            }
            Err(_) => {
                on_event(StreamEvent::Error(match lang {
                    Lang::Zh => format!("连接超时（{} 秒）", header_timeout.as_secs()),
                    Lang::En => format!("Connection timed out ({}s)", header_timeout.as_secs()),
                }));
                return;
            }
        };

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            on_event(StreamEvent::Error(redact_all_secrets(
                &format_http_error(status, &err_body),
                cfg,
                api_key.as_deref(),
            )));
            return;
        }

        let mut parser = AnthropicSseParser::default();
        loop {
            match tokio::time::timeout(chunk_idle_timeout, resp.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    let mut done = false;
                    for ev in parser.push_bytes(&chunk) {
                        if matches!(ev, StreamEvent::Done | StreamEvent::Error(_)) {
                            done = true;
                        }
                        on_event(ev);
                    }
                    if done {
                        return;
                    }
                }
                Ok(Ok(None)) => {
                    for ev in parser.finish() {
                        on_event(ev);
                    }
                    return;
                }
                Ok(Err(e)) => {
                    if parser.has_completed_cleanly() {
                        for ev in parser.finish() {
                            on_event(ev);
                        }
                    } else {
                        let detail = redact_all_secrets(&format_error_chain(&e), cfg, api_key.as_deref());
                        on_event(StreamEvent::Error(format!(
                            "{}: {detail}",
                            i18n::tr(lang, "流式读取中断", "Stream interrupted")
                        )));
                    }
                    return;
                }
                Err(_) => {
                    on_event(StreamEvent::Error(match lang {
                        Lang::Zh => format!("流式接收超时（超过 {} 秒未收到新数据）", chunk_idle_timeout.as_secs()),
                        Lang::En => format!("Stream idle timeout ({}s with no data)", chunk_idle_timeout.as_secs()),
                    }));
                    return;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream_gemini<F>(
        &self,
        cfg: &ApiConfig,
        system_prompt: &str,
        turns: &[ChatTurn],
        lang: Lang,
        header_timeout: Duration,
        chunk_idle_timeout: Duration,
        on_event: &mut F,
    ) where
        F: FnMut(StreamEvent) + Send,
    {
        let api_key = cfg.effective_api_key();
        let url = build_gemini_stream_url(&cfg.base_url, &cfg.model);
        let contents: Vec<Value> = turns
            .iter()
            .map(|t| {
                let role = if t.role == "assistant" { "model" } else { "user" };
                json!({ "role": role, "parts": [{ "text": t.content }] })
            })
            .collect();
        let body = json!({
            "systemInstruction": { "parts": [{ "text": system_prompt }] },
            "contents": contents,
            "generationConfig": { "temperature": cfg.temperature },
        });

        let mut req = self
            .http
            .post(&url)
            .header("Accept", "text/event-stream")
            .header("Accept-Encoding", "identity")
            .json(&body);
        if let Some(key) = api_key.as_deref() {
            req = req.header("x-goog-api-key", key);
        }
        req = apply_custom_headers(req, cfg);

        let mut resp = match tokio::time::timeout(header_timeout, req.send()).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let detail = redact_all_secrets(&format_error_chain(&e), cfg, api_key.as_deref());
                on_event(StreamEvent::Error(format!(
                    "{}: {detail}",
                    i18n::tr(lang, "网络请求失败", "Network request failed")
                )));
                return;
            }
            Err(_) => {
                on_event(StreamEvent::Error(match lang {
                    Lang::Zh => format!("连接超时（{} 秒）", header_timeout.as_secs()),
                    Lang::En => format!("Connection timed out ({}s)", header_timeout.as_secs()),
                }));
                return;
            }
        };

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            on_event(StreamEvent::Error(redact_all_secrets(
                &format_http_error(status, &err_body),
                cfg,
                api_key.as_deref(),
            )));
            return;
        }

        let mut parser = GeminiSseParser::default();
        loop {
            match tokio::time::timeout(chunk_idle_timeout, resp.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    let mut done = false;
                    for ev in parser.push_bytes(&chunk) {
                        if matches!(ev, StreamEvent::Done | StreamEvent::Error(_)) {
                            done = true;
                        }
                        on_event(ev);
                    }
                    if done {
                        return;
                    }
                }
                Ok(Ok(None)) => {
                    for ev in parser.finish() {
                        on_event(ev);
                    }
                    return;
                }
                Ok(Err(e)) => {
                    if parser.has_completed_cleanly() {
                        for ev in parser.finish() {
                            on_event(ev);
                        }
                    } else {
                        let detail = redact_all_secrets(&format_error_chain(&e), cfg, api_key.as_deref());
                        on_event(StreamEvent::Error(format!(
                            "{}: {detail}",
                            i18n::tr(lang, "流式读取中断", "Stream interrupted")
                        )));
                    }
                    return;
                }
                Err(_) => {
                    on_event(StreamEvent::Error(match lang {
                        Lang::Zh => format!("流式接收超时（超过 {} 秒未收到新数据）", chunk_idle_timeout.as_secs()),
                        Lang::En => format!("Stream idle timeout ({}s with no data)", chunk_idle_timeout.as_secs()),
                    }));
                    return;
                }
            }
        }
    }

    pub async fn fetch_models(&self, cfg: &ApiConfig) -> Result<Vec<String>> {
        self.fetch_models_localized(cfg, Lang::Zh).await
    }

    /// Fetches available model IDs according to `cfg.protocol`.
    pub async fn fetch_models_localized(&self, cfg: &ApiConfig, lang: Lang) -> Result<Vec<String>> {
        if !cfg.has_usable_credentials() {
            return Err(WandletError::Llm(
                i18n::tr(
                    lang,
                    "未配置 API Key（本地 Ollama/127.0.0.1 可留空），仍可手动输入模型名称",
                    "API Key is missing (optional for local Ollama). You can still enter a model ID manually.",
                )
                .to_owned(),
            ));
        }

        let api_key = cfg.effective_api_key();
        let url = match cfg.protocol {
            ApiProtocol::OpenAi => build_models_url(&cfg.base_url),
            ApiProtocol::Anthropic => build_anthropic_models_url(&cfg.base_url),
            ApiProtocol::Gemini => build_gemini_models_url(&cfg.base_url),
        };
        let mut req = self
            .http
            .get(&url)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(cfg.timeout_secs.clamp(5, 20)));

        if let Some(key) = api_key.as_deref() {
            match cfg.protocol {
                ApiProtocol::OpenAi => req = req.bearer_auth(key),
                ApiProtocol::Anthropic => {
                    req = req
                        .header("x-api-key", key)
                        .header("anthropic-version", "2023-06-01");
                }
                ApiProtocol::Gemini => req = req.header("x-goog-api-key", key),
            }
        } else if cfg.protocol == ApiProtocol::Anthropic {
            req = req.header("anthropic-version", "2023-06-01");
        }
        req = apply_custom_headers(req, cfg);

        let resp = req.send().await.map_err(|e| {
            let detail = redact_all_secrets(&format_error_chain(&e), cfg, api_key.as_deref());
            WandletError::Llm(format!(
                "{}: {detail}",
                i18n::tr(lang, "拉取模型列表失败", "Failed to fetch models")
            ))
        })?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            let msg = redact_all_secrets(&format_http_error(status, &body), cfg, api_key.as_deref());
            return Err(WandletError::Llm(msg));
        }

        let models = parse_models_response(&body)?;
        if models.is_empty() {
            return Err(WandletError::Llm(
                i18n::tr(
                    lang,
                    "接口返回了空的模型列表，请手动输入模型名称",
                    "Endpoint returned an empty model list. Enter a model ID manually.",
                )
                .to_owned(),
            ));
        }
        Ok(models)
    }

    pub async fn test_connection(&self, cfg: &ApiConfig) -> Result<String> {
        self.test_connection_localized(cfg, Lang::Zh).await
    }

    /// Runs a lightweight connectivity and authentication check across OpenAI/Anthropic/Gemini,
    /// automatically adapting `max_tokens`/`temperature` for reasoning models.
    pub async fn test_connection_localized(&self, cfg: &ApiConfig, lang: Lang) -> Result<String> {
        if !cfg.has_usable_credentials() {
            return Err(WandletError::Llm(
                i18n::tr(
                    lang,
                    "未配置 API Key（本地 Ollama/127.0.0.1 可留空）",
                    "API Key is missing (optional for local Ollama).",
                )
                .to_owned(),
            ));
        }

        let api_key = cfg.effective_api_key();
        let start = Instant::now();

        match cfg.protocol {
            ApiProtocol::OpenAi => {
                let url = build_chat_completions_url(&cfg.base_url);
                let mut use_completion_tokens = false;
                let mut use_temperature = true;

                let (status, err_body) = loop {
                    let body = ChatCompletionsRequest {
                        model: cfg.model.trim(),
                        messages: vec![
                            ChatMessage {
                                role: "system",
                                content: "Reply with OK.",
                            },
                            ChatMessage {
                                role: "user",
                                content: "ping",
                            },
                        ],
                        temperature: use_temperature.then_some(0.0),
                        stream: false,
                        stream_options: None,
                        max_tokens: (!use_completion_tokens).then_some(8),
                        max_completion_tokens: use_completion_tokens.then_some(16),
                    };
                    let mut req = self
                        .http
                        .post(&url)
                        .timeout(Duration::from_secs(cfg.timeout_secs.clamp(5, 20)))
                        .json(&body);
                    if let Some(key) = api_key.as_deref() {
                        req = req.bearer_auth(key);
                    }
                    req = apply_custom_headers(req, cfg);

                    let resp = req.send().await.map_err(|e| {
                        WandletError::Llm(format!(
                            "{}: {}",
                            i18n::tr(lang, "连接失败", "Connection failed"),
                            redact_all_secrets(&format_error_chain(&e), cfg, api_key.as_deref())
                        ))
                    })?;
                    let status = resp.status();
                    if status.is_success() {
                        break (status, String::new());
                    }
                    let err_body = resp.text().await.unwrap_or_default();
                    if !use_completion_tokens
                        && should_retry_with_max_completion_tokens(status, &err_body)
                    {
                        use_completion_tokens = true;
                        continue;
                    }
                    if use_temperature && should_retry_without_temperature(status, &err_body) {
                        use_temperature = false;
                        continue;
                    }
                    break (status, err_body);
                };

                if !status.is_success() {
                    return Err(WandletError::Llm(redact_all_secrets(
                        &format_http_error(status, &err_body),
                        cfg,
                        api_key.as_deref(),
                    )));
                }
            }
            ApiProtocol::Anthropic => {
                let url = build_anthropic_messages_url(&cfg.base_url);
                let body = json!({
                    "model": cfg.model.trim(),
                    "max_tokens": 16,
                    "messages": [{ "role": "user", "content": "ping" }],
                });
                let mut req = self
                    .http
                    .post(&url)
                    .header("anthropic-version", "2023-06-01")
                    .timeout(Duration::from_secs(cfg.timeout_secs.clamp(5, 20)))
                    .json(&body);
                if let Some(key) = api_key.as_deref() {
                    req = req.header("x-api-key", key);
                }
                req = apply_custom_headers(req, cfg);
                let resp = req.send().await.map_err(|e| {
                    WandletError::Llm(redact_all_secrets(
                        &format_error_chain(&e),
                        cfg,
                        api_key.as_deref(),
                    ))
                })?;
                if !resp.status().is_success() {
                    let status = resp.status();
                    let err_body = resp.text().await.unwrap_or_default();
                    return Err(WandletError::Llm(redact_all_secrets(
                        &format_http_error(status, &err_body),
                        cfg,
                        api_key.as_deref(),
                    )));
                }
            }
            ApiProtocol::Gemini => {
                let url = build_gemini_generate_url(&cfg.base_url, &cfg.model);
                let body = json!({
                    "contents": [{ "role": "user", "parts": [{ "text": "ping" }] }],
                    "generationConfig": { "maxOutputTokens": 16 },
                });
                let mut req = self
                    .http
                    .post(&url)
                    .timeout(Duration::from_secs(cfg.timeout_secs.clamp(5, 20)))
                    .json(&body);
                if let Some(key) = api_key.as_deref() {
                    req = req.header("x-goog-api-key", key);
                }
                req = apply_custom_headers(req, cfg);
                let resp = req.send().await.map_err(|e| {
                    WandletError::Llm(redact_all_secrets(
                        &format_error_chain(&e),
                        cfg,
                        api_key.as_deref(),
                    ))
                })?;
                if !resp.status().is_success() {
                    let status = resp.status();
                    let err_body = resp.text().await.unwrap_or_default();
                    return Err(WandletError::Llm(redact_all_secrets(
                        &format_http_error(status, &err_body),
                        cfg,
                        api_key.as_deref(),
                    )));
                }
            }
        }

        let elapsed_ms = start.elapsed().as_millis();
        Ok(match lang {
            Lang::Zh => format!("连接成功（{elapsed_ms} ms，模型 {}）", cfg.model.trim()),
            Lang::En => format!("Connected ({elapsed_ms} ms, model {})", cfg.model.trim()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn url_builder_handles_variants() {
        assert_eq!(
            build_chat_completions_url("https://api.openai.com/v1"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            build_chat_completions_url("https://api.deepseek.com/v1/"),
            "https://api.deepseek.com/v1/chat/completions"
        );
        assert_eq!(
            build_anthropic_messages_url("https://api.anthropic.com"),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            build_gemini_stream_url("https://generativelanguage.googleapis.com/v1beta", "models/gemini-2.5-flash"),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
    }

    #[test]
    fn sse_parser_handles_split_utf8_and_reasoning_content() {
        let mut parser = SseLineParser::default();
        let think = b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"think...\"}}]}\n\n";
        let tev = parser.push_bytes(think);
        assert_eq!(tev, vec![StreamEvent::Thinking(8)]);

        let line = b"data: {\"choices\":[{\"delta\":{\"content\":\"\xE4\xBD\xA0\xE5\xA5\xBD\xEF\xBC\x8C\xE4\xB8\x96\xE7\x95\x8C\"}}]}\n\n";
        let split_at = 42;
        assert!(parser.push_bytes(&line[..split_at]).is_empty());
        assert_eq!(
            parser.push_bytes(&line[split_at..]),
            vec![StreamEvent::Delta("你好，世界".to_owned())]
        );
        assert_eq!(parser.push_bytes(b"data: [DONE]\n\n"), vec![StreamEvent::Done]);
    }

    #[test]
    fn anthropic_and_gemini_sse_parsers_work() {
        let mut ap = AnthropicSseParser::default();
        let _ = ap.push_bytes(b"data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":10}}}\n\n");
        assert_eq!(
            ap.push_bytes(b"data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hmm\"}}\n\n"),
            vec![StreamEvent::Thinking(3)]
        );
        assert_eq!(
            ap.push_bytes(b"data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\n"),
            vec![StreamEvent::Delta("Hi".to_owned())]
        );
        let _ = ap.push_bytes(b"data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\n");
        let end = ap.push_bytes(b"data: {\"type\":\"message_stop\"}\n\n");
        assert!(end.contains(&StreamEvent::Done));
        assert!(end.iter().any(|e| matches!(e, StreamEvent::Usage(u) if u.total_tokens == 15)));

        let mut gp = GeminiSseParser::default();
        let evs = gp.push_bytes(
            b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"plan\",\"thought\":true},{\"text\":\"Done!\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":7,\"candidatesTokenCount\":3,\"totalTokenCount\":10}}\n\n",
        );
        assert!(evs.contains(&StreamEvent::Thinking(4)));
        assert!(evs.contains(&StreamEvent::Delta("Done!".to_owned())));
        assert!(evs.iter().any(|e| matches!(e, StreamEvent::Usage(u) if u.total_tokens == 10)));
    }

    #[tokio::test]
    async fn mock_sse_server_streams_and_supports_cancellation() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf).await;
            let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
            sock.write_all(headers.as_bytes()).await.unwrap();
            sock.write_all("data: {\"choices\":[{\"delta\":{\"content\":\"优化\"}}]}\n\n".as_bytes())
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            sock.write_all("data: {\"choices\":[{\"delta\":{\"content\":\"完成\"}}]}\n\n".as_bytes())
                .await
                .unwrap();
            sock.write_all(b"data: [DONE]\n\n").await.unwrap();
        });

        let client = LlmClient::new().expect("client");
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "test-key".to_owned(),
            model: "gpt-4o-mini".to_owned(),
            temperature: 0.3,
            timeout_secs: 10,
            ..Default::default()
        };

        let mut received = String::new();
        let mut saw_done = false;
        client
            .stream_optimize(&cfg, "sys", "hello", |ev| match ev {
                StreamEvent::Delta(d) => received.push_str(&d),
                StreamEvent::Done => saw_done = true,
                StreamEvent::Error(e) => panic!("unexpected error: {e}"),
                _ => {}
            })
            .await;

        assert_eq!(received, "优化完成");
        assert!(saw_done);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn stream_survives_total_duration_longer_than_idle_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf).await;
            let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            sock.write_all(headers.as_bytes()).await.unwrap();
            for i in 1..=5 {
                tokio::time::sleep(Duration::from_millis(60)).await;
                let msg = format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"段{i}\"}}}}]}}\n\n");
                sock.write_all(msg.as_bytes()).await.unwrap();
            }
            sock.write_all(b"data: [DONE]\n\n").await.unwrap();
        });

        let client = LlmClient::new().expect("client");
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "test-key".to_owned(),
            model: "qwen4-max".to_owned(),
            temperature: 0.4,
            timeout_secs: 60,
            ..Default::default()
        };

        let mut received = String::new();
        let mut saw_done = false;
        client
            .stream_messages_with_timeouts(
                &cfg,
                "sys",
                &[ChatTurn::user("hello")],
                Lang::Zh,
                Duration::from_millis(200),
                Duration::from_millis(150),
                |ev| match ev {
                    StreamEvent::Delta(d) => received.push_str(&d),
                    StreamEvent::Done => saw_done = true,
                    StreamEvent::Error(e) => panic!("unexpected error: {e}"),
                    _ => {}
                },
            )
            .await;

        assert_eq!(received, "段1段2段3段4段5");
        assert!(saw_done);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn stream_gracefully_completes_on_eof_after_finish_reason() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf).await;
            let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
            sock.write_all(headers.as_bytes()).await.unwrap();
            let p1 = "data: {\"choices\":[{\"delta\":{\"content\":\"已完成\"}}]}\n\n";
            sock.write_all(format!("{:x}\r\n{p1}\r\n", p1.len()).as_bytes()).await.unwrap();
            let p2 = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
            sock.write_all(format!("{:x}\r\n{p2}\r\n", p2.len()).as_bytes()).await.unwrap();
        });

        let client = LlmClient::new().expect("client");
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "test-key".to_owned(),
            model: "qwen4-max".to_owned(),
            temperature: 0.4,
            timeout_secs: 60,
            ..Default::default()
        };

        let mut received = String::new();
        let mut saw_done = false;
        client
            .stream_messages_with_timeouts(
                &cfg,
                "sys",
                &[ChatTurn::user("hello")],
                Lang::Zh,
                Duration::from_secs(2),
                Duration::from_secs(2),
                |ev| match ev {
                    StreamEvent::Delta(d) => received.push_str(&d),
                    StreamEvent::Done => saw_done = true,
                    StreamEvent::Error(e) => panic!("unexpected error: {e}"),
                    _ => {}
                },
            )
            .await;

        assert_eq!(received, "已完成");
        assert!(saw_done);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn stream_reports_clear_idle_timeout_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf).await;
            let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
            sock.write_all(headers.as_bytes()).await.unwrap();
            sock.write_all("data: {\"choices\":[{\"delta\":{\"content\":\"开头\"}}]}\n\n".as_bytes())
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(300)).await;
        });

        let client = LlmClient::new().expect("client");
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "test-key".to_owned(),
            model: "qwen4-max".to_owned(),
            temperature: 0.4,
            timeout_secs: 60,
            ..Default::default()
        };

        let mut err_msg = String::new();
        client
            .stream_messages_with_timeouts(
                &cfg,
                "sys",
                &[ChatTurn::user("hello")],
                Lang::Zh,
                Duration::from_secs(2),
                Duration::from_millis(120),
                |ev| {
                    if let StreamEvent::Error(e) = ev {
                        err_msg = e;
                    }
                },
            )
            .await;

        assert!(err_msg.contains("流式接收超时"), "got: {err_msg}");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn test_connection_retries_reasoning_model_params() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            // 1. Reject max_tokens
            {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = r#"{"error":{"message":"Unsupported parameter: 'max_tokens'. Use 'max_completion_tokens'."}}"#;
                let resp = format!("HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            // 2. Reject temperature
            {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap();
                assert!(String::from_utf8_lossy(&buf[..n]).contains("max_completion_tokens"));
                let body = r#"{"error":{"message":"Unsupported value: 'temperature' does not support 0.0"}}"#;
                let resp = format!("HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            // 3. Succeed without temperature and with max_completion_tokens
            {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(req.contains("max_completion_tokens"));
                assert!(!req.contains("\"temperature\""));
                let body = r#"{"choices":[{"message":{"content":"OK"}}]}"#;
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let client = LlmClient::new().unwrap();
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "sk-reason".to_owned(),
            model: "o3-mini".to_owned(),
            ..Default::default()
        };
        let msg = client.test_connection_localized(&cfg, Lang::En).await.expect("should succeed after retries");
        assert!(msg.contains("Connected"));
        server.await.unwrap();
    }

    #[test]
    fn models_url_and_parser_cover_openai_gemini_and_ollama() {
        assert_eq!(build_models_url("https://api.openai.com/v1"), "https://api.openai.com/v1/models");
        assert_eq!(
            build_models_url("https://api.deepseek.com/v1/chat/completions"),
            "https://api.deepseek.com/v1/models"
        );
        let openai_json = r#"{"data":[{"id":"gpt-4o"},{"id":"gpt-4o-mini"},{"id":"gpt-4o"}]}"#;
        assert_eq!(parse_models_response(openai_json).unwrap(), vec!["gpt-4o", "gpt-4o-mini"]);
        let gemini_json = r#"{"models":[{"name":"models/gemini-2.5-flash"},{"name":"models/gemini-2.5-pro"}]}"#;
        assert_eq!(parse_models_response(gemini_json).unwrap(), vec!["gemini-2.5-flash", "gemini-2.5-pro"]);
        let ollama_json = r#"{"models":[{"name":"qwen2.5:14b"},{"name":"llama3:8b"}]}"#;
        assert_eq!(parse_models_response(ollama_json).unwrap(), vec!["llama3:8b", "qwen2.5:14b"]);
    }

    #[test]
    fn redact_secrets_hides_api_key() {
        let msg = redact_secrets("failed with key sk-secret-1234567890", Some("sk-secret-1234567890"));
        assert!(!msg.contains("sk-secret-1234567890"));
        assert!(msg.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn mock_models_endpoint_fetches_sorted_models() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let n = sock.read(&mut req_buf).await.unwrap();
            assert!(String::from_utf8_lossy(&req_buf[..n]).starts_with("GET /v1/models "));
            let body = r#"{"data":[{"id":"z-model"},{"id":"a-model"}]}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let client = LlmClient::new().expect("client");
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "sk-test-models".to_owned(),
            model: "a-model".to_owned(),
            ..Default::default()
        };
        assert_eq!(client.fetch_models(&cfg).await.unwrap(), vec!["a-model", "z-model"]);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn sse_usage_reports_real_and_falls_back_on_stream_options_400() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 4096];
                let _ = sock.read(&mut req_buf).await;
                let err_body = r#"{"error":{"message":"Unknown field: stream_options"}}"#;
                let resp = format!("HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err_body}", err_body.len());
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 4096];
                let n = sock.read(&mut req_buf).await.unwrap();
                assert!(!String::from_utf8_lossy(&req_buf[..n]).contains("stream_options"));
                let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                sock.write_all(headers.as_bytes()).await.unwrap();
                sock.write_all("data: {\"choices\":[{\"delta\":{\"content\":\"你好世界\"}}]}\n\n".as_bytes())
                    .await
                    .unwrap();
                sock.write_all(b"data: [DONE]\n\n").await.unwrap();
            }
        });

        let client = LlmClient::new().expect("client");
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "sk-test-usage".to_owned(),
            model: "qwen".to_owned(),
            ..Default::default()
        };

        let mut got_usage = None;
        let mut saw_done = false;
        client
            .stream_optimize(&cfg, "sys", "hello", |ev| match ev {
                StreamEvent::Usage(u) => got_usage = Some(u),
                StreamEvent::Done => saw_done = true,
                StreamEvent::Error(e) => panic!("unexpected error: {e}"),
                _ => {}
            })
            .await;

        assert!(saw_done);
        let u = got_usage.expect("estimated usage");
        assert!(u.estimated);
        assert!(u.total_tokens > 0);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn sse_usage_reads_provider_real_usage() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf).await;
            let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            sock.write_all(headers.as_bytes()).await.unwrap();
            sock.write_all("data: {\"choices\":[{\"delta\":{\"content\":\"OK\"}}]}\n\n".as_bytes())
                .await
                .unwrap();
            sock.write_all("data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":34,\"total_tokens\":46}}\n\n".as_bytes())
                .await
                .unwrap();
            sock.write_all(b"data: [DONE]\n\n").await.unwrap();
        });

        let client = LlmClient::new().expect("client");
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "sk-real-usage".to_owned(),
            model: "qwen4-max".to_owned(),
            ..Default::default()
        };

        let mut got_usage = None;
        client
            .stream_optimize(&cfg, "sys", "hello", |ev| {
                if let StreamEvent::Usage(u) = ev {
                    got_usage = Some(u);
                }
            })
            .await;

        let u = got_usage.expect("real usage");
        assert!(!u.estimated);
        assert_eq!(u.total_tokens, 46);
        server.await.unwrap();
    }
}
