//! Manual on-demand GitHub Releases version checker.

use std::cmp::Ordering;
use std::time::Duration;

use serde_json::Value;

use crate::error::{Result, WandletError};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST_RELEASE_API: &str = "https://api.github.com/repos/xuasas/Wandlet/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub notes_summary: String,
}

fn parse_semver_triplet(v: &str) -> (u64, u64, u64) {
    let clean = v.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    (major, minor, patch)
}

/// Compares two semantic version strings (ignoring leading `v` and pre-release suffixes).
pub fn compare_semver(a: &str, b: &str) -> Ordering {
    parse_semver_triplet(a).cmp(&parse_semver_triplet(b))
}

/// Checks GitHub Releases API once using the shared HTTP client.
pub async fn check_latest_release(http: &reqwest::Client) -> Result<UpdateInfo> {
    let resp = http
        .get(LATEST_RELEASE_API)
        .header("User-Agent", format!("Wandlet/{CURRENT_VERSION}"))
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| WandletError::Llm(format!("request failed: {e}")))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(WandletError::Llm(format!("HTTP {}", status.as_u16())));
    }

    let json: Value = serde_json::from_str(&body)
        .map_err(|e| WandletError::Llm(format!("invalid JSON: {e}")))?;
    let tag = json
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if tag.is_empty() {
        return Err(WandletError::Llm("missing tag_name in release payload".to_owned()));
    }
    let release_url = json
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|u| !u.trim().is_empty())
        .unwrap_or(crate::config::GITHUB_REPO_URL)
        .to_owned();
    let notes_summary = json
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(4)
        .collect::<Vec<_>>()
        .join("\n");

    let has_update = compare_semver(tag, CURRENT_VERSION) == Ordering::Greater;
    Ok(UpdateInfo {
        current_version: CURRENT_VERSION.to_owned(),
        latest_version: tag.to_owned(),
        has_update,
        release_url,
        notes_summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_semver_handles_prefix_and_prerelease() {
        assert_eq!(compare_semver("v0.2.0", "0.1.0"), Ordering::Greater);
        assert_eq!(compare_semver("v0.1.0", "0.1.0"), Ordering::Equal);
        assert_eq!(compare_semver("0.1.2", "v0.1.10"), Ordering::Less);
        assert_eq!(compare_semver("v1.0.0-beta.1", "0.9.9"), Ordering::Greater);
    }
}
