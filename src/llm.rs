use std::collections::BTreeSet;
use std::error::Error as StdError;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tracing::warn;

use crate::config::ApiConfig;
use crate::error::{Result, WandletError};
use crate::usage::{self, TokenUsage};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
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
    messages: [ChatMessage<'a>; 2],
    temperature: f32,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<StreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
}

/// Builds the full `/chat/completions` URL from a user-configured base URL.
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

/// Builds the `/models` endpoint URL from a user-configured base URL.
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

/// Parses model IDs from OpenAI-compatible `{"data":[{"id":...}]}`, Ollama `{"models":[{"name":...}]}`,
/// or raw JSON string/object arrays.
pub fn parse_models_response(body: &str) -> Result<Vec<String>> {
    let json: Value = serde_json::from_str(body)
        .map_err(|e| WandletError::Llm(format!("解析模型列表 JSON 失败: {e}")))?;

    if let Some(err) = extract_error_message(&json) {
        return Err(WandletError::Llm(err));
    }

    let mut set = BTreeSet::new();
    let collect_arr = |arr: &[Value], out: &mut BTreeSet<String>| {
        for item in arr {
            if let Some(s) = item.as_str() {
                let id = s.trim();
                if !id.is_empty() {
                    out.insert(id.to_owned());
                }
            } else if let Some(id) = item
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| item.get("name").and_then(Value::as_str))
                .or_else(|| item.get("model").and_then(Value::as_str))
            {
                let id = id.trim();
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

/// Stateful byte-buffered SSE parser so multi-byte UTF-8 characters split across
/// TCP chunks never decode into replacement characters.
#[derive(Debug, Default)]
pub struct SseLineParser {
    buf: Vec<u8>,
    finished: bool,
    saw_finish_reason: bool,
    emitted_delta: bool,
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

    /// Flushes any remaining buffered line when the HTTP body reaches EOF.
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

        match serde_json::from_str::<Value>(payload) {
            Ok(json) => {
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
                if let Some(delta) = extract_delta_text(&json)
                    && !delta.is_empty()
                {
                    self.emitted_delta = true;
                    out.push(StreamEvent::Delta(delta));
                }
            }
            Err(_) => {
                // Ignore non-JSON SSE metadata payloads.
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

/// Shared async OpenAI-compatible LLM client.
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

    /// Streams optimized prompt chunks from an OpenAI-compatible `/chat/completions` endpoint.
    pub async fn stream_optimize<F>(
        &self,
        cfg: &ApiConfig,
        system_prompt: &str,
        user_prompt: &str,
        on_event: F,
    ) where
        F: FnMut(StreamEvent) + Send,
    {
        let header_timeout = Duration::from_secs(cfg.timeout_secs.clamp(10, 300));
        let chunk_idle_timeout = Duration::from_secs(cfg.timeout_secs.clamp(15, 300));
        self.stream_optimize_with_timeouts(
            cfg,
            system_prompt,
            user_prompt,
            header_timeout,
            chunk_idle_timeout,
            on_event,
        )
        .await;
    }

    async fn stream_optimize_with_timeouts<F>(
        &self,
        cfg: &ApiConfig,
        system_prompt: &str,
        user_prompt: &str,
        header_timeout: Duration,
        chunk_idle_timeout: Duration,
        mut on_event: F,
    ) where
        F: FnMut(StreamEvent) + Send,
    {
        if !cfg.has_usable_credentials() {
            on_event(StreamEvent::Error(
                "未配置 API Key。请在设置中填写 API Key 或设置 WANDLET_API_KEY / OPENAI_API_KEY 环境变量。".to_owned(),
            ));
            return;
        }

        let api_key = cfg.effective_api_key();
        let url = build_chat_completions_url(&cfg.base_url);

        let mut use_stream_options = true;
        let mut resp = loop {
            let body = ChatCompletionsRequest {
                model: cfg.model.trim(),
                messages: [
                    ChatMessage {
                        role: "system",
                        content: system_prompt,
                    },
                    ChatMessage {
                        role: "user",
                        content: user_prompt,
                    },
                ],
                temperature: cfg.temperature,
                stream: true,
                stream_options: if use_stream_options {
                    Some(StreamOptions { include_usage: true })
                } else {
                    None
                },
                max_tokens: None,
            };

            // Do NOT set `.timeout()` on RequestBuilder here: reqwest treats it as a total
            // wall-clock deadline for the entire response body, which aborts long streams.
            let mut req = self
                .http
                .post(&url)
                .header("Accept", "text/event-stream")
                .header("Accept-Encoding", "identity")
                .json(&body);

            if let Some(key) = api_key.as_deref() {
                req = req.bearer_auth(key);
            }

            let candidate = match tokio::time::timeout(header_timeout, req.send()).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    let detail = redact_secrets(&format_error_chain(&e), api_key.as_deref());
                    warn!("LLM request failed: {detail}");
                    on_event(StreamEvent::Error(format!("网络请求失败: {detail}")));
                    return;
                }
                Err(_) => {
                    on_event(StreamEvent::Error(format!(
                        "连接或等待模型首包超时（{} 秒），请检查网络或调大超时时间",
                        header_timeout.as_secs()
                    )));
                    return;
                }
            };

            let status = candidate.status();
            if status.is_success() {
                break candidate;
            }
            let err_body = candidate.text().await.unwrap_or_default();
            if use_stream_options && should_retry_without_stream_options(status, &err_body) {
                use_stream_options = false;
                continue;
            }
            let msg = redact_secrets(&format_http_error(status, &err_body), api_key.as_deref());
            on_event(StreamEvent::Error(msg));
            return;
        };

        let mut saw_real_usage = false;
        let mut output_text = String::new();
        let mut emit_event = |ev: StreamEvent| match ev {
            StreamEvent::Delta(d) => {
                output_text.push_str(&d);
                on_event(StreamEvent::Delta(d));
            }
            StreamEvent::Usage(u) => {
                saw_real_usage = true;
                on_event(StreamEvent::Usage(u));
            }
            StreamEvent::Done => {
                if !saw_real_usage && !output_text.trim().is_empty() {
                    let prompt_tokens = usage::estimate_tokens(system_prompt)
                        .saturating_add(usage::estimate_tokens(user_prompt))
                        .saturating_add(8);
                    let completion_tokens = usage::estimate_tokens(&output_text);
                    on_event(StreamEvent::Usage(TokenUsage {
                        prompt_tokens,
                        completion_tokens,
                        total_tokens: prompt_tokens.saturating_add(completion_tokens),
                        estimated: true,
                    }));
                }
                on_event(StreamEvent::Done);
            }
            StreamEvent::Error(e) => {
                on_event(StreamEvent::Error(redact_secrets(&e, api_key.as_deref())));
            }
        };

        let is_sse = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));

        if !is_sse {
            // Graceful fallback for non-streaming JSON responses.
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
                    // Some proxies omit `text/event-stream` header even when returning SSE.
                    let mut parser = SseLineParser::default();
                    for ev in parser.push_bytes(&bytes) {
                        emit_event(ev);
                    }
                    for ev in parser.finish() {
                        emit_event(ev);
                    }
                }
                Ok(Err(e)) => {
                    emit_event(StreamEvent::Error(format!(
                        "读取响应失败: {}",
                        format_error_chain(&e)
                    )));
                }
                Err(_) => {
                    emit_event(StreamEvent::Error(format!(
                        "等待响应体超时（{} 秒）",
                        chunk_idle_timeout.as_secs()
                    )));
                }
            }
            return;
        }

        let mut parser = SseLineParser::default();
        loop {
            match tokio::time::timeout(chunk_idle_timeout, resp.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    let events = parser.push_bytes(&chunk);
                    let mut done = false;
                    for ev in events {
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
                    // Some gateways/proxies drop chunked connections right after `finish_reason`
                    // without sending `[DONE]` or the final zero-length chunk.
                    if parser.has_completed_cleanly() {
                        warn!(
                            "SSE socket closed after finish_reason; completing cleanly: {}",
                            redact_secrets(&e.to_string(), api_key.as_deref())
                        );
                        for ev in parser.finish() {
                            emit_event(ev);
                        }
                    } else {
                        let detail = redact_secrets(&format_error_chain(&e), api_key.as_deref());
                        warn!("SSE stream interrupted: {detail}");
                        emit_event(StreamEvent::Error(format!("流式读取中断: {detail}")));
                    }
                    return;
                }
                Err(_) => {
                    emit_event(StreamEvent::Error(format!(
                        "流式接收超时（超过 {} 秒未收到新数据）",
                        chunk_idle_timeout.as_secs()
                    )));
                    return;
                }
            }
        }
    }

    /// Fetches available model IDs from the OpenAI-compatible `/models` endpoint.
    pub async fn fetch_models(&self, cfg: &ApiConfig) -> Result<Vec<String>> {
        if !cfg.has_usable_credentials() {
            return Err(WandletError::Llm(
                "未配置 API Key（本地 Ollama/127.0.0.1 可留空），仍可手动输入模型名称".to_owned(),
            ));
        }

        let api_key = cfg.effective_api_key();
        let url = build_models_url(&cfg.base_url);
        let mut req = self
            .http
            .get(&url)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(cfg.timeout_secs.clamp(5, 20)));

        if let Some(key) = api_key.as_deref() {
            req = req.bearer_auth(key);
        }

        let resp = req.send().await.map_err(|e| {
            let detail = redact_secrets(&format_error_chain(&e), api_key.as_deref());
            WandletError::Llm(format!("拉取模型列表失败: {detail}"))
        })?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            let msg = redact_secrets(&format_http_error(status, &body), api_key.as_deref());
            return Err(WandletError::Llm(msg));
        }

        let models = parse_models_response(&body)?;
        if models.is_empty() {
            return Err(WandletError::Llm(
                "接口返回了空的模型列表，请手动输入模型名称".to_owned(),
            ));
        }
        Ok(models)
    }

    /// Runs a lightweight connectivity and authentication check against the configured endpoint.
    pub async fn test_connection(&self, cfg: &ApiConfig) -> Result<String> {
        if !cfg.has_usable_credentials() {
            return Err(WandletError::Llm(
                "未配置 API Key（本地 Ollama/127.0.0.1 可留空）".to_owned(),
            ));
        }

        let api_key = cfg.effective_api_key();
        let start = Instant::now();
        let url = build_chat_completions_url(&cfg.base_url);
        let body = ChatCompletionsRequest {
            model: cfg.model.trim(),
            messages: [
                ChatMessage {
                    role: "system",
                    content: "Reply with OK.",
                },
                ChatMessage {
                    role: "user",
                    content: "ping",
                },
            ],
            temperature: 0.0,
            stream: false,
            stream_options: None,
            max_tokens: Some(8),
        };

        let mut req = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(cfg.timeout_secs.clamp(5, 20)))
            .json(&body);

        if let Some(key) = api_key.as_deref() {
            req = req.bearer_auth(key);
        }

        let resp = req.send().await.map_err(|e| {
            WandletError::Llm(format!(
                "连接失败: {}",
                redact_secrets(&format_error_chain(&e), api_key.as_deref())
            ))
        })?;

        let status = resp.status();
        let elapsed_ms = start.elapsed().as_millis();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(WandletError::Llm(redact_secrets(
                &format_http_error(status, &err_body),
                api_key.as_deref(),
            )));
        }

        Ok(format!(
            "连接成功（{} ms，模型 {}）",
            elapsed_ms,
            cfg.model.trim()
        ))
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
            build_chat_completions_url("http://127.0.0.1:11434/v1/chat/completions"),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
    }

    #[test]
    fn sse_parser_handles_split_utf8_chinese_across_chunks() {
        let mut parser = SseLineParser::default();
        let line = b"data: {\"choices\":[{\"delta\":{\"content\":\"\xE4\xBD\xA0\xE5\xA5\xBD\xEF\xBC\x8C\xE4\xB8\x96\xE7\x95\x8C\"}}]}\n\n";
        // Split right in the middle of a 3-byte UTF-8 Chinese character!
        let split_at = 42;
        let ev1 = parser.push_bytes(&line[..split_at]);
        assert!(ev1.is_empty());
        let ev2 = parser.push_bytes(&line[split_at..]);
        assert_eq!(ev2, vec![StreamEvent::Delta("你好，世界".to_owned())]);

        let done = parser.push_bytes(b"data: [DONE]\n\n");
        assert_eq!(done, vec![StreamEvent::Done]);
    }

    #[tokio::test]
    async fn mock_sse_server_streams_and_supports_cancellation() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf).await;

            let headers = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Cache-Control: no-cache\r\n",
                "Connection: close\r\n\r\n"
            );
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
        };

        let mut received = String::new();
        let mut saw_done = false;
        client
            .stream_optimize(&cfg, "sys", "hello", |ev| match ev {
                StreamEvent::Delta(d) => received.push_str(&d),
                StreamEvent::Usage(_) => {}
                StreamEvent::Done => saw_done = true,
                StreamEvent::Error(e) => panic!("unexpected error: {e}"),
            })
            .await;

        assert_eq!(received, "优化完成");
        assert!(saw_done);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn stream_survives_total_duration_longer_than_idle_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf).await;

            let headers = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Connection: close\r\n\r\n"
            );
            sock.write_all(headers.as_bytes()).await.unwrap();
            for i in 1..=5 {
                tokio::time::sleep(Duration::from_millis(60)).await;
                let msg = format!(
                    "data: {{\"choices\":[{{\"delta\":{{\"content\":\"段{i}\"}}}}]}}\n\n"
                );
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
        };

        let mut received = String::new();
        let mut saw_done = false;
        // Total duration ~300ms > 150ms idle timeout, but each gap is 60ms < 150ms.
        client
            .stream_optimize_with_timeouts(
                &cfg,
                "sys",
                "hello",
                Duration::from_millis(200),
                Duration::from_millis(150),
                |ev| match ev {
                    StreamEvent::Delta(d) => received.push_str(&d),
                    StreamEvent::Usage(_) => {}
                    StreamEvent::Done => saw_done = true,
                    StreamEvent::Error(e) => panic!("unexpected error: {e}"),
                },
            )
            .await;

        assert_eq!(received, "段1段2段3段4段5");
        assert!(saw_done);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn stream_gracefully_completes_on_eof_after_finish_reason() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf).await;

            // Chunked transfer encoding where proxy closes without terminating `0\r\n\r\n`
            // right after emitting `finish_reason: "stop"`.
            let headers = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Transfer-Encoding: chunked\r\n\r\n"
            );
            sock.write_all(headers.as_bytes()).await.unwrap();
            let payload1 = "data: {\"choices\":[{\"delta\":{\"content\":\"已完成\"}}]}\n\n";
            let chunk1 = format!("{:x}\r\n{payload1}\r\n", payload1.len());
            sock.write_all(chunk1.as_bytes()).await.unwrap();

            let payload2 = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
            let chunk2 = format!("{:x}\r\n{payload2}\r\n", payload2.len());
            sock.write_all(chunk2.as_bytes()).await.unwrap();
            // Drop socket abruptly without sending `0\r\n\r\n` or `data: [DONE]`.
        });

        let client = LlmClient::new().expect("client");
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "test-key".to_owned(),
            model: "qwen4-max".to_owned(),
            temperature: 0.4,
            timeout_secs: 60,
        };

        let mut received = String::new();
        let mut saw_done = false;
        client
            .stream_optimize_with_timeouts(
                &cfg,
                "sys",
                "hello",
                Duration::from_secs(2),
                Duration::from_secs(2),
                |ev| match ev {
                    StreamEvent::Delta(d) => received.push_str(&d),
                    StreamEvent::Usage(_) => {}
                    StreamEvent::Done => saw_done = true,
                    StreamEvent::Error(e) => panic!("unexpected error: {e}"),
                },
            )
            .await;

        assert_eq!(received, "已完成");
        assert!(saw_done);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn stream_reports_clear_idle_timeout_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf).await;

            let headers = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n\r\n"
            );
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
        };

        let mut err_msg = String::new();
        client
            .stream_optimize_with_timeouts(
                &cfg,
                "sys",
                "hello",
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

    #[test]
    fn models_url_and_parser_cover_openai_and_ollama() {
        assert_eq!(
            build_models_url("https://api.openai.com/v1"),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            build_models_url("https://api.deepseek.com/v1/chat/completions"),
            "https://api.deepseek.com/v1/models"
        );
        assert_eq!(
            build_models_url("https://example.com/v1/models/"),
            "https://example.com/v1/models"
        );

        let openai_json = r#"{"data":[{"id":"gpt-4o"},{"id":"gpt-4o-mini"},{"id":"gpt-4o"}]}"#;
        assert_eq!(
            parse_models_response(openai_json).unwrap(),
            vec!["gpt-4o".to_owned(), "gpt-4o-mini".to_owned()]
        );

        let ollama_json = r#"{"models":[{"name":"qwen2.5:14b"},{"name":"llama3:8b"}]}"#;
        assert_eq!(
            parse_models_response(ollama_json).unwrap(),
            vec!["llama3:8b".to_owned(), "qwen2.5:14b".to_owned()]
        );
    }

    #[test]
    fn redact_secrets_hides_api_key() {
        let msg = redact_secrets("failed with key sk-secret-1234567890", Some("sk-secret-1234567890"));
        assert!(!msg.contains("sk-secret-1234567890"));
        assert!(msg.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn mock_models_endpoint_fetches_sorted_models() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 2048];
            let n = sock.read(&mut req_buf).await.unwrap();
            let req_str = String::from_utf8_lossy(&req_buf[..n]);
            assert!(req_str.starts_with("GET /v1/models "));
            let body = r#"{"data":[{"id":"z-model"},{"id":"a-model"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let client = LlmClient::new().expect("client");
        let cfg = ApiConfig {
            base_url: format!("http://{addr}/v1"),
            api_key: "sk-test-models".to_owned(),
            model: "a-model".to_owned(),
            temperature: 0.3,
            timeout_secs: 10,
        };
        let models = client.fetch_models(&cfg).await.expect("fetch models");
        assert_eq!(models, vec!["a-model".to_owned(), "z-model".to_owned()]);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn sse_usage_reports_real_and_falls_back_on_stream_options_400() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            // Request 1: reject `stream_options` with 400
            {
                let (mut sock, _) = listener.accept().await.expect("accept 1");
                let mut req_buf = [0u8; 4096];
                let _ = sock.read(&mut req_buf).await;
                let err_body = r#"{"error":{"message":"Unknown field: stream_options"}}"#;
                let resp = format!(
                    "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    err_body.len(),
                    err_body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            // Request 2: succeeds without `stream_options`, emits no usage (should estimate)
            {
                let (mut sock, _) = listener.accept().await.expect("accept 2");
                let mut req_buf = [0u8; 4096];
                let n = sock.read(&mut req_buf).await.unwrap();
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                assert!(!req_str.contains("stream_options"));
                let headers = concat!(
                    "HTTP/1.1 200 OK\r\n",
                    "Content-Type: text/event-stream\r\n",
                    "Connection: close\r\n\r\n"
                );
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
            temperature: 0.3,
            timeout_secs: 10,
        };

        let mut got_usage = None;
        let mut saw_done = false;
        client
            .stream_optimize(&cfg, "sys", "hello", |ev| match ev {
                StreamEvent::Usage(u) => got_usage = Some(u),
                StreamEvent::Done => saw_done = true,
                StreamEvent::Error(e) => panic!("unexpected error: {e}"),
                StreamEvent::Delta(_) => {}
            })
            .await;

        assert!(saw_done);
        let u = got_usage.expect("estimated usage emitted");
        assert!(u.estimated);
        assert!(u.total_tokens > 0);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn sse_usage_reads_provider_real_usage() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf).await;
            let headers = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Connection: close\r\n\r\n"
            );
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
            temperature: 0.3,
            timeout_secs: 10,
        };

        let mut got_usage = None;
        client
            .stream_optimize(&cfg, "sys", "hello", |ev| {
                if let StreamEvent::Usage(u) = ev {
                    got_usage = Some(u);
                }
            })
            .await;

        let u = got_usage.expect("real usage emitted");
        assert!(!u.estimated);
        assert_eq!(u.prompt_tokens, 12);
        assert_eq!(u.completion_tokens, 34);
        assert_eq!(u.total_tokens, 46);
        server.await.unwrap();
    }
}
