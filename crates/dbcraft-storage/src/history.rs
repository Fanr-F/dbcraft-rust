use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS query_history (
    id INTEGER PRIMARY KEY,
    position INTEGER NOT NULL,
    sql TEXT NOT NULL,
    executed_at_ms INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    success INTEGER NOT NULL,
    connection_id INTEGER,
    connection_name TEXT NOT NULL DEFAULT '',
    dialect TEXT NOT NULL DEFAULT '',
    database_name TEXT,
    source TEXT NOT NULL DEFAULT '',
    executions INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS idx_query_history_position ON query_history(position);
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
PRAGMA user_version = 1;
";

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

    /// Loads the history from a SQLite database file.
    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        if !path.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "history database does not exist",
            ));
        }
        let connection = open_connection(path, false)?;
        let mut statement = connection
            .prepare(
                "SELECT id, sql, executed_at_ms, duration_ms, success, connection_id,
                        connection_name, dialect, database_name, source, executions
                 FROM query_history
                 ORDER BY position ASC, id ASC",
            )
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok(HistoryEntry {
                    id: row.get::<_, i64>(0)? as u64,
                    sql: row.get(1)?,
                    executed_at_ms: row.get::<_, i64>(2)? as u64,
                    duration_ms: row.get::<_, i64>(3)? as u64,
                    success: row.get::<_, i64>(4)? != 0,
                    connection_id: row.get::<_, Option<i64>>(5)?.map(|id| id as u64),
                    connection_name: row.get(6)?,
                    dialect: row.get(7)?,
                    database_name: row.get(8)?,
                    source: row.get(9)?,
                    executions: row.get::<_, i64>(10)?.max(1) as u64,
                })
            })
            .map_err(db_error)?;
        let entries = rows.collect::<Result<Vec<_>, _>>().map_err(db_error)?;
        let max_id = entries.iter().map(|entry| entry.id).max().unwrap_or(0);
        let next_id = connection
            .query_row("SELECT value FROM meta WHERE key = 'next_id'", [], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .map_err(db_error)?
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(max_id)
            .max(max_id);
        Ok(Self { entries, next_id })
    }

    /// Loads the SQLite history database, importing a legacy `history.json`
    /// next to it on first run.
    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        match Self::load(path) {
            Ok(store) => store,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let legacy_path = path.with_extension("json");
                let Some(store) = Self::load_legacy_json(&legacy_path) else {
                    return Self::default();
                };
                if store.save(path).is_ok() {
                    let _ = fs::remove_file(&legacy_path);
                }
                store
            }
            Err(_) => Self::default(),
        }
    }

    fn load_legacy_json(path: &Path) -> Option<Self> {
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Writes the whole history snapshot to a SQLite database file.
    pub fn save(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let mut connection = open_connection(path.as_ref(), true)?;
        let transaction = connection.transaction().map_err(db_error)?;
        transaction
            .execute("DELETE FROM query_history", [])
            .map_err(db_error)?;
        {
            let mut insert = transaction
                .prepare(
                    "INSERT INTO query_history (
                         id, position, sql, executed_at_ms, duration_ms, success,
                         connection_id, connection_name, dialect, database_name, source, executions
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )
                .map_err(db_error)?;
            for (position, entry) in self.entries.iter().enumerate() {
                insert
                    .execute(params![
                        entry.id as i64,
                        position as i64,
                        &entry.sql,
                        entry.executed_at_ms as i64,
                        entry.duration_ms as i64,
                        i64::from(entry.success),
                        entry.connection_id.map(|id| id as i64),
                        &entry.connection_name,
                        &entry.dialect,
                        &entry.database_name,
                        &entry.source,
                        entry.executions as i64,
                    ])
                    .map_err(db_error)?;
            }
        }
        transaction
            .execute(
                "INSERT INTO meta (key, value) VALUES ('next_id', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![self.next_id.to_string()],
            )
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)
    }
}

fn open_connection(path: &Path, create_parent: bool) -> io::Result<Connection> {
    if create_parent && let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let connection = Connection::open(path).map_err(db_error)?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(db_error)?;
    connection.execute_batch(SCHEMA).map_err(db_error)?;
    Ok(connection)
}

fn db_error(error: rusqlite::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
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

    fn temp_history_path(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir()
            .join(format!(
                "dbcraft-history-test-{name}-{}-{nanos}",
                std::process::id()
            ))
            .join("history.db")
    }

    #[test]
    fn saves_and_loads_sqlite_history_database() {
        let path = temp_history_path("roundtrip");
        let mut store = HistoryStore::default();
        let meta = HistoryMeta {
            connection_id: Some(7),
            connection_name: "本地".into(),
            dialect: "SQLite".into(),
            database_name: Some("demo.db".into()),
            source: "编辑器".into(),
        };
        store.add_record("SELECT 1", 12, true, meta.clone());
        store.add_record_with_dedupe("SELECT 2", 0, false, HistoryMeta::default(), false);
        store.add_record_with_dedupe("SELECT 1", 8, true, meta, true);
        store.save(&path).unwrap();

        let bytes = fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"SQLite format 3\0"));

        let mut loaded = HistoryStore::load(&path).unwrap();
        assert_eq!(loaded.entries(), store.entries());
        assert_eq!(loaded.next_id, 2);
        assert_eq!(loaded.add("SELECT 3", 1, true), 3);

        let dir = path.parent().unwrap().to_path_buf();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn save_replaces_removed_entries() {
        let path = temp_history_path("replace");
        let mut store = HistoryStore::default();
        store.add("SELECT 1", 1, true);
        let second = store.add("SELECT 2", 1, true);
        store.save(&path).unwrap();
        assert!(store.remove(second));
        store.save(&path).unwrap();
        let loaded = HistoryStore::load(&path).unwrap();
        assert_eq!(loaded.entries(), store.entries());
        let dir = path.parent().unwrap().to_path_buf();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn migrates_legacy_history_json_to_sqlite() {
        let path = temp_history_path("migrate");
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();
        let legacy = dir.join("history.json");
        fs::write(
            &legacy,
            r#"{
  "entries": [
    {
      "id": 3,
      "sql": "SELECT 1",
      "executed_at_ms": 1700000000000,
      "duration_ms": 5,
      "success": true,
      "connection_id": 7,
      "connection_name": "本地",
      "dialect": "SQLite",
      "database_name": "demo.db",
      "source": "编辑器",
      "executions": 2
    },
    {
      "id": 4,
      "sql": "SELECT 2",
      "executed_at_ms": 1700000001000,
      "duration_ms": 0,
      "success": false
    }
  ],
  "next_id": 9
}"#,
        )
        .unwrap();

        let store = HistoryStore::load_or_default(&path);
        assert_eq!(store.len(), 2);
        assert_eq!(store.entries()[0].executions, 2);
        assert_eq!(store.entries()[1].connection_name, "");
        assert_eq!(store.entries()[1].executions, 1);
        assert_eq!(store.next_id, 9);
        assert!(path.is_file());
        assert!(!legacy.exists());

        let reloaded = HistoryStore::load(&path).unwrap();
        assert_eq!(reloaded.entries(), store.entries());
        assert_eq!(reloaded.next_id, 9);
        let _ = fs::remove_dir_all(dir);
    }
}
