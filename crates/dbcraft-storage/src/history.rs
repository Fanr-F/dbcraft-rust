use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    pub sql: String,
    pub executed_at_ms: u64,
    pub duration_ms: u64,
    pub success: bool,
    #[serde(default)]
    pub connection_id: Option<u64>,
    #[serde(default)]
    pub connection_name: String,
    #[serde(default)]
    pub dialect: String,
    #[serde(default)]
    pub database_name: Option<String>,
    #[serde(default)]
    pub source: String,
    /// How many executions this entry represents (merged within 60s when
    /// history deduplication is enabled).
    #[serde(default = "default_executions")]
    pub executions: u64,
}

fn default_executions() -> u64 {
    1
}

/// Context recorded alongside a history entry.
#[derive(Clone, Debug, Default)]
pub struct HistoryMeta {
    pub connection_id: Option<u64>,
    pub connection_name: String,
    pub dialect: String,
    pub database_name: Option<String>,
    pub source: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HistoryStore {
    entries: Vec<HistoryEntry>,
    next_id: u64,
}

impl HistoryStore {
    pub fn add(&mut self, sql: impl Into<String>, duration_ms: u64, success: bool) -> u64 {
        self.add_record(sql, duration_ms, success, HistoryMeta::default())
    }

    pub fn add_record(
        &mut self,
        sql: impl Into<String>,
        duration_ms: u64,
        success: bool,
        meta: HistoryMeta,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.entries.push(HistoryEntry {
            id,
            sql: sql.into(),
            executed_at_ms: now_ms(),
            duration_ms,
            success,
            connection_id: meta.connection_id,
            connection_name: meta.connection_name,
            dialect: meta.dialect,
            database_name: meta.database_name,
            source: meta.source,
            executions: 1,
        });
        id
    }

    /// Adds a history entry, optionally merging an identical SQL on the same
    /// connection executed within the last 60 seconds (reference
    /// `historyDedupe` behavior).
    pub fn add_record_with_dedupe(
        &mut self,
        sql: impl Into<String>,
        duration_ms: u64,
        success: bool,
        meta: HistoryMeta,
        dedupe: bool,
    ) -> u64 {
        let sql = sql.into();
        if dedupe {
            let now = now_ms();
            if let Some(position) = self.entries.iter().rposition(|entry| {
                entry.sql == sql
                    && entry.connection_id == meta.connection_id
                    && now.saturating_sub(entry.executed_at_ms) <= 60_000
            }) {
                let id = self.entries[position].id;
                let mut entry = self.entries.remove(position);
                entry.executed_at_ms = now;
                entry.duration_ms = duration_ms;
                entry.success = success;
                entry.executions = entry.executions.max(1) + 1;
                if meta.connection_name != entry.connection_name {
                    entry.connection_name = meta.connection_name;
                }
                if meta.database_name.is_some() {
                    entry.database_name = meta.database_name;
                }
                if !meta.source.is_empty() {
                    entry.source = meta.source;
                }
                self.entries.push(entry);
                return id;
            }
        }
        self.add_record(sql, duration_ms, success, meta)
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        self.entries.len() != before
    }

    pub fn clear_connection(&mut self, connection_id: Option<u64>) {
        if let Some(connection_id) = connection_id {
            self.entries
                .retain(|entry| entry.connection_id != Some(connection_id));
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Newest first, case-insensitive substring match.
    pub fn search(&self, needle: &str) -> Vec<&HistoryEntry> {
        let needle = needle.to_lowercase();
        self.entries
            .iter()
            .rev()
            .filter(|entry| entry.sql.to_lowercase().contains(&needle))
            .collect()
    }

    pub fn trim_to(&mut self, limit: usize) {
        if limit == 0 {
            return;
        }
        if self.entries.len() > limit {
            let excess = self.entries.len() - limit;
            self.entries.drain(0..excess);
        }
    }

    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        Self::load(path).unwrap_or_default()
    }

    pub fn save(&self, path: impl AsRef<Path>) -> io::Result<()> {
        if let Some(parent) = path.as_ref().parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        fs::write(path, bytes)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_newest_first() {
        let mut store = HistoryStore::default();
        store.add("SELECT 1", 1, true);
        store.add("select 2", 2, false);
        let found = store.search("SELECT");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].sql, "select 2");
    }

    #[test]
    fn trims_old_entries() {
        let mut store = HistoryStore::default();
        for index in 0..5 {
            store.add(format!("SELECT {index}"), 1, true);
        }
        store.trim_to(2);
        assert_eq!(store.len(), 2);
        assert!(store.entries()[0].sql.contains('3'));
        store.trim_to(0);
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn dedupes_recent_identical_sql_on_same_connection() {
        let mut store = HistoryStore::default();
        let meta = HistoryMeta {
            connection_id: Some(1),
            ..HistoryMeta::default()
        };
        store.add_record_with_dedupe("SELECT 1", 1, true, meta.clone(), true);
        store.add_record_with_dedupe("SELECT 1", 2, true, meta.clone(), true);
        assert_eq!(store.len(), 1);
        assert_eq!(store.entries()[0].executions, 2);
        assert_eq!(store.entries()[0].duration_ms, 2);
        store.add_record_with_dedupe("SELECT 1", 3, true, meta, false);
        assert_eq!(store.len(), 2);
    }
}
