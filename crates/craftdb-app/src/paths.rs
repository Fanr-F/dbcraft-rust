use std::path::PathBuf;

/// Portable data directory: next to the executable, or `CRAFTDB_DATA_DIR`.
pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CRAFTDB_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("data")
}

pub fn settings_path(dir: &std::path::Path) -> PathBuf {
    dir.join("settings.json")
}

pub fn history_path(dir: &std::path::Path) -> PathBuf {
    dir.join("history.json")
}

pub fn connections_path(dir: &std::path::Path) -> PathBuf {
    dir.join("connections.json")
}
