use std::path::PathBuf;

/// Portable data directory: next to the executable, or `CRAFTDB_DATA_DIR`.
///
/// Falls back to `%LOCALAPPDATA%\\CraftDB` when the executable's directory is
/// not writable (for example when the exe was copied into `Program Files`).
pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CRAFTDB_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let portable = base.join("data");
    if std::fs::create_dir_all(&portable).is_ok() {
        return portable;
    }

    let fallback = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("CraftDB");
    let _ = std::fs::create_dir_all(&fallback);
    fallback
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

pub fn drafts_path(dir: &std::path::Path) -> PathBuf {
    dir.join("drafts.json")
}
