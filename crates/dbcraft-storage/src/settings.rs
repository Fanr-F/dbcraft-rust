use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// A user-defined SQL snippet expanded by typing its short name and pressing
/// Tab (or accepting it from completion).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomSnippet {
    pub name: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub theme: ThemeMode,
    pub max_result_rows: usize,
    pub history_limit: usize,
    #[serde(default)]
    pub recent_sql_files: Vec<String>,
    #[serde(default)]
    pub show_system_objects: bool,
    #[serde(default)]
    pub custom_snippets: Vec<CustomSnippet>,
    /// Cancels a running query after this many seconds. `0` disables it.
    #[serde(default)]
    pub query_timeout_secs: u64,
    /// Tree node open/closed overrides (`-key` collapsed, `+key` expanded).
    #[serde(default)]
    pub collapsed_tree_nodes: Vec<String>,
    /// Remembered width of the object-tree side panel, in logical pixels.
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: u32,
    /// Completion labels pinned to the top by the user.
    #[serde(default)]
    pub pinned_completions: Vec<String>,
    /// URL of the JSON update manifest. Empty disables update checks.
    #[serde(default)]
    pub update_manifest_url: String,
    /// Check the update manifest automatically on startup.
    #[serde(default)]
    pub auto_check_updates: bool,
}

fn default_sidebar_width() -> u32 {
    270
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            max_result_rows: 10_000,
            history_limit: 500,
            recent_sql_files: Vec::new(),
            show_system_objects: false,
            custom_snippets: Vec::new(),
            query_timeout_secs: 0,
            collapsed_tree_nodes: Vec::new(),
            sidebar_width: default_sidebar_width(),
            pinned_completions: Vec::new(),
            update_manifest_url: String::new(),
            auto_check_updates: false,
        }
    }
}

impl AppSettings {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_settings_written_before_recent_files_existed() {
        let json = br#"{"theme":"Dark","max_result_rows":100,"history_limit":10}"#;
        let settings: AppSettings = serde_json::from_slice(json).unwrap();
        assert!(settings.recent_sql_files.is_empty());
        assert!(!settings.show_system_objects);
        assert!(settings.custom_snippets.is_empty());
        assert_eq!(settings.query_timeout_secs, 0);
        assert!(settings.collapsed_tree_nodes.is_empty());
        assert_eq!(settings.sidebar_width, 270);
        assert!(settings.pinned_completions.is_empty());
        assert!(settings.update_manifest_url.is_empty());
        assert!(!settings.auto_check_updates);
    }

    #[test]
    fn stores_custom_snippets() {
        let json = br#"{"theme":"Dark","max_result_rows":100,"history_limit":10,
            "custom_snippets":[{"name":"sel1","body":"SELECT {{cursor}};"}]}"#;
        let settings: AppSettings = serde_json::from_slice(json).unwrap();
        assert_eq!(settings.custom_snippets.len(), 1);
        assert_eq!(settings.custom_snippets[0].name, "sel1");
    }
}
