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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HistoryStore {
    entries: Vec<HistoryEntry>,
    next_id: u64,
}

impl HistoryStore {
    pub fn add(&mut self, sql: impl Into<String>, duration_ms: u64, success: bool) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.entries.push(HistoryEntry {
            id,
            sql: sql.into(),
            executed_at_ms: now_ms(),
            duration_ms,
            success,
        });
        id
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
    }
}
