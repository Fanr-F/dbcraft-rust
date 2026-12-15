use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// One open query tab written to disk so unsaved work survives a crash or a
/// restart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryDraft {
    pub connection_id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub file_path: Option<String>,
    pub sql: String,
    /// True when a file-backed tab has unsaved edits, so the restored tab can
    /// show the modified marker again.
    #[serde(default)]
    pub dirty: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftStore {
    #[serde(default)]
    pub drafts: Vec<QueryDraft>,
}

impl DraftStore {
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

    pub fn is_empty(&self) -> bool {
        self.drafts.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_query_drafts() {
        let dir = std::env::temp_dir().join(format!(
            "craftdb-drafts-test-{}",
            std::process::id()
        ));
        let path = dir.join("drafts.json");
        let store = DraftStore {
            drafts: vec![QueryDraft {
                connection_id: 7,
                title: "查询 2".into(),
                file_path: Some("C:/tmp/a.sql".into()),
                sql: "SELECT 1;".into(),
                dirty: true,
            }],
        };
        store.save(&path).unwrap();
        let loaded = DraftStore::load(&path).unwrap();
        assert_eq!(loaded, store);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn loads_older_drafts_without_optional_fields() {
        let json = br#"{"drafts":[{"connection_id":1,"sql":"SELECT 1"}]}"#;
        let store: DraftStore = serde_json::from_slice(json).unwrap();
        assert_eq!(store.drafts.len(), 1);
        assert_eq!(store.drafts[0].title, "");
        assert!(!store.drafts[0].dirty);
        assert_eq!(store.drafts[0].file_path, None);
    }
}
