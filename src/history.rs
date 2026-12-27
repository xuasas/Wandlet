//! Persistent prompt optimization history with search, pinning, and atomic JSON storage.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::crypto;
use crate::error::{Result, WandletError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    pub timestamp_unix: u64,
    pub date: String,
    pub time_hms: String,
    pub host_app: String,
    pub template_id: String,
    pub model: String,
    pub original: String,
    pub optimized: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryStore {
    pub version: u32,
    pub next_id: u64,
    pub entries: Vec<HistoryEntry>,
}

impl Default for HistoryStore {
    fn default() -> Self {
        Self {
            version: 1,
            next_id: 1,
            entries: Vec::new(),
        }
    }
}

impl HistoryStore {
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
            .map_err(|e| WandletError::Config(format!("failed to serialize history: {e}")))?;
        crypto::atomic_write_file(path, json.as_bytes()).map_err(|e| {
            WandletError::Config(format!("failed to write '{}': {e}", path.display()))
        })?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        timestamp_unix: u64,
        date: String,
        time_hms: String,
        host_app: String,
        template_id: String,
        model: String,
        original: String,
        optimized: String,
        max_entries: usize,
    ) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        self.entries.push(HistoryEntry {
            id,
            timestamp_unix,
            date,
            time_hms,
            host_app,
            template_id,
            model,
            original,
            optimized,
            pinned: false,
        });
        let cap = max_entries.clamp(10, 500);
        // Prune oldest unpinned entries first so pinned favorites stay intact.
        while self.entries.len() > cap {
            if let Some(idx) = self.entries.iter().position(|e| !e.pinned) {
                self.entries.remove(idx);
            } else {
                self.entries.remove(0);
            }
        }
        id
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        let entry = self.entries.iter_mut().find(|e| e.id == id)?;
        entry.pinned = !entry.pinned;
        Some(entry.pinned)
    }

    pub fn delete(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Returns matching entries ordered with pinned items first, then newest first.
    pub fn filtered(&self, query: &str) -> Vec<&HistoryEntry> {
        let needle = query.trim().to_ascii_lowercase();
        let mut out: Vec<&HistoryEntry> = self
            .entries
            .iter()
            .filter(|e| {
                needle.is_empty()
                    || e.original.to_ascii_lowercase().contains(&needle)
                    || e.optimized.to_ascii_lowercase().contains(&needle)
                    || e.host_app.to_ascii_lowercase().contains(&needle)
                    || e.model.to_ascii_lowercase().contains(&needle)
            })
            .collect();
        out.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.id.cmp(&a.id))
        });
        out
    }
}

pub fn history_file_path_for_config(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join("history.json"),
        _ => PathBuf::from("history.json"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_record_pin_filter_and_prune_work() {
        let dir = std::env::temp_dir().join(format!("wandlet_history_test_{}", std::process::id()));
        let path = dir.join("history.json");
        let mut store = HistoryStore::default();
        let id1 = store.record(
            1,
            "2026-12-27".to_owned(),
            "10:00:00".to_owned(),
            "Code".to_owned(),
            "coding".to_owned(),
            "gpt-4o-mini".to_owned(),
            "orig one".to_owned(),
            "opt rust".to_owned(),
            10,
        );
        store.toggle_pin(id1);
        for i in 2..=12 {
            store.record(
                i,
                "2026-12-27".to_owned(),
                "10:01:00".to_owned(),
                "OpenCode".to_owned(),
                "structured".to_owned(),
                "deepseek-chat".to_owned(),
                format!("orig {i}"),
                format!("opt {i}"),
                10,
            );
        }
        assert_eq!(store.entries.len(), 10);
        // Pinned entry #1 survived pruning.
        assert!(store.entries.iter().any(|e| e.id == id1 && e.pinned));

        let found = store.filtered("rust");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, id1);

        let all = store.filtered("");
        assert_eq!(all[0].id, id1);
        assert_eq!(all[1].id, 12);

        store.save(&path).expect("save history");
        let loaded = HistoryStore::load(&path);
        assert_eq!(loaded.entries.len(), 10);
        let _ = fs::remove_dir_all(&dir);
    }
}
