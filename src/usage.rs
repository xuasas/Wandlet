use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::crypto;
use crate::error::{Result, WandletError};

const MAX_STORED_RECORDS: usize = 500;
const MAX_STORED_DAYS: usize = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    #[serde(default)]
    pub estimated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub timestamp_unix: u64,
    pub date: String,
    pub time_hms: String,
    pub hour: u8,
    pub provider: String,
    pub model: String,
    pub host_app: String,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    #[serde(default)]
    pub estimated: bool,
    #[serde(default)]
    pub latency_ms: u64,
    #[serde(default)]
    pub estimated_cost: f64,
    #[serde(default)]
    pub currency: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AggregateBucket {
    pub requests: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub estimated_requests: u64,
    pub estimated_cost: f64,
}

impl AggregateBucket {
    pub fn add(&mut self, prompt: u64, completion: u64, total: u64, estimated: bool, cost: f64) {
        self.requests = self.requests.saturating_add(1);
        self.prompt_tokens = self.prompt_tokens.saturating_add(prompt);
        self.completion_tokens = self.completion_tokens.saturating_add(completion);
        self.total_tokens = self.total_tokens.saturating_add(total);
        if estimated {
            self.estimated_requests = self.estimated_requests.saturating_add(1);
        }
        if cost.is_finite() && cost > 0.0 {
            self.estimated_cost += cost;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageStore {
    pub version: u32,
    pub total: AggregateBucket,
    pub by_provider: BTreeMap<String, AggregateBucket>,
    pub by_model: BTreeMap<String, AggregateBucket>,
    pub by_date: BTreeMap<String, AggregateBucket>,
    pub recent_records: Vec<UsageRecord>,
}

impl Default for UsageStore {
    fn default() -> Self {
        Self {
            version: 1,
            total: AggregateBucket::default(),
            by_provider: BTreeMap::new(),
            by_model: BTreeMap::new(),
            by_date: BTreeMap::new(),
            recent_records: Vec::new(),
        }
    }
}

impl UsageStore {
    pub fn load(path: &Path) -> Self {
        if !path.is_file() {
            return Self::default();
        }
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| WandletError::Config(format!("failed to serialize usage stats: {e}")))?;
        crypto::atomic_write_file(path, json.as_bytes()).map_err(|e| {
            WandletError::Config(format!("failed to write '{}': {e}", path.display()))
        })?;
        Ok(())
    }

    pub fn record(&mut self, rec: UsageRecord) {
        let provider_key = if rec.provider.trim().is_empty() {
            "未知供应商".to_owned()
        } else {
            rec.provider.trim().to_owned()
        };
        let model_key = if rec.model.trim().is_empty() {
            "未知模型".to_owned()
        } else {
            rec.model.trim().to_owned()
        };
        let date_key = rec.date.clone();

        self.total.add(
            rec.prompt_tokens,
            rec.completion_tokens,
            rec.total_tokens,
            rec.estimated,
            rec.estimated_cost,
        );
        self.by_provider.entry(provider_key).or_default().add(
            rec.prompt_tokens,
            rec.completion_tokens,
            rec.total_tokens,
            rec.estimated,
            rec.estimated_cost,
        );
        self.by_model.entry(model_key).or_default().add(
            rec.prompt_tokens,
            rec.completion_tokens,
            rec.total_tokens,
            rec.estimated,
            rec.estimated_cost,
        );
        self.by_date.entry(date_key).or_default().add(
            rec.prompt_tokens,
            rec.completion_tokens,
            rec.total_tokens,
            rec.estimated,
            rec.estimated_cost,
        );

        while self.by_date.len() > MAX_STORED_DAYS {
            if let Some(oldest) = self.by_date.keys().next().cloned() {
                self.by_date.remove(&oldest);
            } else {
                break;
            }
        }

        self.recent_records.push(rec);
        if self.recent_records.len() > MAX_STORED_RECORDS {
            let excess = self.recent_records.len() - MAX_STORED_RECORDS;
            self.recent_records.drain(..excess);
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Returns today's aggregate bucket and hourly token sums (`0..24`).
    pub fn today_stats(&self, today: &str) -> (AggregateBucket, [u64; 24]) {
        let mut bucket = self.by_date.get(today).copied().unwrap_or_default();
        let mut hourly = [0u64; 24];
        let mut fallback_bucket = AggregateBucket::default();
        let mut saw_record = false;
        for rec in &self.recent_records {
            if rec.date == today {
                saw_record = true;
                let idx = (rec.hour as usize).min(23);
                hourly[idx] = hourly[idx].saturating_add(rec.total_tokens);
                fallback_bucket.add(
                    rec.prompt_tokens,
                    rec.completion_tokens,
                    rec.total_tokens,
                    rec.estimated,
                    rec.estimated_cost,
                );
            }
        }
        if bucket.requests == 0 && saw_record {
            bucket = fallback_bucket;
        }
        (bucket, hourly)
    }

    /// Returns chronological `(MM-DD, total_tokens)` series ending at `today_ymd` (`YYYY-MM-DD`).
    pub fn daily_series(&self, days: usize, today_ymd: &str) -> Vec<(String, u64)> {
        let count = days.clamp(1, MAX_STORED_DAYS);
        let Some(today_days) = ymd_to_days(today_ymd) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(count);
        for offset in (0..count).rev() {
            let d = today_days - (offset as i64);
            let (y, m, day) = days_to_ymd(d);
            let full = format!("{y:04}-{m:02}-{day:02}");
            let label = format!("{m:02}-{day:02}");
            let tokens = self
                .by_date
                .get(&full)
                .map(|b| b.total_tokens)
                .unwrap_or(0);
            out.push((label, tokens));
        }
        out
    }

    /// Exports recent request records as UTF-8 BOM CSV via atomic write.
    pub fn export_csv(&self, path: &Path) -> Result<()> {
        let mut csv = String::from("\u{FEFF}Date,Time,Provider,Model,App,PromptTokens,CompletionTokens,TotalTokens,Estimated,LatencyMs,EstimatedCost,Currency\r\n");
        for r in &self.recent_records {
            csv.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{},{:.6},{}\r\n",
                csv_escape(&r.date),
                csv_escape(&r.time_hms),
                csv_escape(&r.provider),
                csv_escape(&r.model),
                csv_escape(&r.host_app),
                r.prompt_tokens,
                r.completion_tokens,
                r.total_tokens,
                r.estimated,
                r.latency_ms,
                r.estimated_cost,
                csv_escape(&r.currency),
            ));
        }
        crypto::atomic_write_file(path, csv.as_bytes()).map_err(|e| {
            WandletError::Config(format!("failed to export CSV '{}': {e}", path.display()))
        })?;
        Ok(())
    }
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

// Howard Hinnant's civil calendar conversion (zero external deps).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn days_to_ymd(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

fn ymd_to_days(ymd: &str) -> Option<i64> {
    let mut parts = ymd.trim().split('-');
    let y = parts.next()?.parse::<i64>().ok()?;
    let m = parts.next()?.parse::<i64>().ok()?;
    let d = parts.next()?.parse::<i64>().ok()?;
    Some(days_from_civil(y, m, d))
}

/// Estimates request cost from per-1M-token pricing.
pub fn estimate_cost(
    prompt_tokens: u64,
    completion_tokens: u64,
    input_price_per_1m: f64,
    output_price_per_1m: f64,
) -> f64 {
    let in_cost = (prompt_tokens as f64) * input_price_per_1m.max(0.0) / 1_000_000.0;
    let out_cost = (completion_tokens as f64) * output_price_per_1m.max(0.0) / 1_000_000.0;
    let total = in_cost + out_cost;
    if total.is_finite() { total } else { 0.0 }
}

/// Returns `(unix_secs, "YYYY-MM-DD", "HH:MM:SS", hour)` in local Windows time.
pub fn local_now() -> (u64, String, String, u8) {
    let unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // SAFETY: `GetLocalTime` returns the current local system time by value.
    let st = unsafe { GetLocalTime() };
    let date = format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay);
    let time_hms = format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond);
    let hour = (st.wHour as u8).min(23);
    (unix_secs, date, time_hms, hour)
}

/// Derives a safe display label for the provider from `base_url` (without credentials/paths).
pub fn provider_label_from_url(base_url: &str) -> String {
    let trimmed = base_url.trim();
    if trimmed.is_empty() {
        return "OpenAI".to_owned();
    }
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let host_port = without_scheme.split('/').next().unwrap_or("").trim();
    let host_no_auth = host_port
        .rsplit_once('@')
        .map(|(_, right)| right)
        .unwrap_or(host_port);
    let lower = host_no_auth.to_ascii_lowercase();

    if lower.contains("api.openai.com") {
        "OpenAI".to_owned()
    } else if lower.contains("api.anthropic.com") {
        "Anthropic".to_owned()
    } else if lower.contains("generativelanguage.googleapis.com") {
        "Gemini".to_owned()
    } else if lower.contains("openrouter.ai") {
        "OpenRouter".to_owned()
    } else if lower.contains("api.deepseek.com") {
        "DeepSeek".to_owned()
    } else if lower.contains("dashscope.aliyuncs.com") {
        "通义千问".to_owned()
    } else if lower.starts_with("127.0.0.1")
        || lower.starts_with("localhost")
        || lower.starts_with("[::1]")
    {
        "Ollama / 本地".to_owned()
    } else if host_no_auth.is_empty() {
        "自定义接口".to_owned()
    } else {
        host_no_auth
            .split(':')
            .next()
            .unwrap_or(host_no_auth)
            .to_owned()
    }
}

/// Lightweight mixed CJK/Latin/symbol token estimator for providers omitting stream `usage`.
pub fn estimate_tokens(text: &str) -> u64 {
    if text.trim().is_empty() {
        return 0;
    }
    let mut score = 0.0_f64;
    for ch in text.chars() {
        if ch.is_whitespace() {
            score += 0.12;
        } else if is_cjk_or_fullwidth(ch) {
            score += 0.75;
        } else if ch.is_ascii() {
            score += 0.28;
        } else {
            score += 0.80;
        }
    }
    score.ceil().max(1.0) as u64
}

fn is_cjk_or_fullwidth(ch: char) -> bool {
    let u = ch as u32;
    (0x4E00..=0x9FFF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || (0x3000..=0x303F).contains(&u)
        || (0xFF00..=0xFFEF).contains(&u)
}

pub fn format_token_count(n: u64) -> String {
    if n < 1_000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{:.1}K", (n as f64) / 1_000.0)
    } else {
        format!("{:.2}M", (n as f64) / 1_000_000.0)
    }
}

pub fn usage_file_path_for_config(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join("usage_stats.json"),
        _ => PathBuf::from("usage_stats.json"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_estimator_handles_empty_cjk_latin_and_emoji() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("   \n\t "), 0);
        assert!(estimate_tokens("你好，世界！") >= 4);
        assert!(estimate_tokens("Refactor the Win32 settings dialog.") >= 6);
        assert!(estimate_tokens("🚀✨?") >= 2);
    }

    #[test]
    fn provider_label_extracts_known_and_safe_domains() {
        assert_eq!(provider_label_from_url("https://api.openai.com/v1"), "OpenAI");
        assert_eq!(provider_label_from_url("https://api.anthropic.com/v1"), "Anthropic");
        assert_eq!(
            provider_label_from_url("https://generativelanguage.googleapis.com/v1beta"),
            "Gemini"
        );
        assert_eq!(provider_label_from_url("https://openrouter.ai/api/v1"), "OpenRouter");
        assert_eq!(provider_label_from_url("https://api.deepseek.com/v1"), "DeepSeek");
        assert_eq!(
            provider_label_from_url("https://dashscope.aliyuncs.com/compatible-mode/v1"),
            "通义千问"
        );
        assert_eq!(provider_label_from_url("http://127.0.0.1:11434/v1"), "Ollama / 本地");
        assert_eq!(
            provider_label_from_url("https://user:secret@relay.example.com:8443/v1?x=1"),
            "relay.example.com"
        );
    }

    #[test]
    fn format_token_count_formats_units() {
        assert_eq!(format_token_count(42), "42");
        assert_eq!(format_token_count(1520), "1.5K");
        assert_eq!(format_token_count(2_450_000), "2.45M");
    }

    #[test]
    fn usage_store_persists_daily_series_cost_and_csv() {
        let dir = std::env::temp_dir().join(format!("wandlet_usage_test_{}", std::process::id()));
        let path = dir.join("usage_stats.json");
        let csv_path = dir.join("usage.csv");
        let mut store = UsageStore::default();
        store.record(UsageRecord {
            timestamp_unix: 1_700_000_000,
            date: "2026-12-12".to_owned(),
            time_hms: "14:20:00".to_owned(),
            hour: 14,
            provider: "通义千问".to_owned(),
            model: "qwen4-max".to_owned(),
            host_app: "Antigravity".to_owned(),
            prompt_tokens: 120,
            completion_tokens: 280,
            total_tokens: 400,
            estimated: false,
            latency_ms: 950,
            estimated_cost: estimate_cost(120, 280, 1.0, 2.0),
            currency: "$".to_owned(),
        });
        store.record(UsageRecord {
            timestamp_unix: 1_700_000_060,
            date: "2026-12-11".to_owned(),
            time_hms: "15:01:00".to_owned(),
            hour: 15,
            provider: "OpenAI".to_owned(),
            model: "gpt-4o-mini".to_owned(),
            host_app: "Code, IDE".to_owned(),
            prompt_tokens: 50,
            completion_tokens: 100,
            total_tokens: 150,
            estimated: true,
            latency_ms: 420,
            estimated_cost: 0.0,
            currency: "$".to_owned(),
        });

        store.save(&path).expect("save usage store");
        let loaded = UsageStore::load(&path);
        assert_eq!(loaded.total.requests, 2);
        assert_eq!(loaded.total.total_tokens, 550);
        assert_eq!(loaded.total.estimated_requests, 1);
        assert!(loaded.total.estimated_cost > 0.0);

        let series = loaded.daily_series(7, "2026-12-12");
        assert_eq!(series.len(), 7);
        assert_eq!(series[6], ("12-12".to_owned(), 400));
        assert_eq!(series[5], ("12-11".to_owned(), 150));

        loaded.export_csv(&csv_path).expect("export csv");
        let csv_text = fs::read_to_string(&csv_path).expect("read csv");
        assert!(csv_text.contains("\"Code, IDE\""));
        assert!(csv_text.contains("qwen4-max"));

        let (today_bucket, hourly) = loaded.today_stats("2026-12-12");
        assert_eq!(today_bucket.total_tokens, 400);
        assert_eq!(hourly[14], 400);

        let mut cleared = loaded;
        cleared.clear();
        assert_eq!(cleared.total.requests, 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
