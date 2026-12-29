use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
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
";

const SEARCH_SCHEMA: &str = "
CREATE VIRTUAL TABLE IF NOT EXISTS query_history_fts USING fts5(
    sql,
    content='query_history',
    content_rowid='id',
    tokenize='trigram'
);
CREATE TRIGGER IF NOT EXISTS query_history_ai AFTER INSERT ON query_history BEGIN
    INSERT INTO query_history_fts(rowid, sql) VALUES (new.id, new.sql);
END;
CREATE TRIGGER IF NOT EXISTS query_history_ad AFTER DELETE ON query_history BEGIN
    INSERT INTO query_history_fts(query_history_fts, rowid, sql)
    VALUES ('delete', old.id, old.sql);
END;
CREATE TRIGGER IF NOT EXISTS query_history_au AFTER UPDATE OF sql ON query_history
WHEN old.sql IS NOT new.sql BEGIN
    INSERT INTO query_history_fts(query_history_fts, rowid, sql)
    VALUES ('delete', old.id, old.sql);
    INSERT INTO query_history_fts(rowid, sql) VALUES (new.id, new.sql);
END;
";

const SCHEMA_VERSION: i64 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistorySort {
    #[default]
    TimeDesc,
    TimeAsc,
    DurationDesc,
    DurationAsc,
    Relevance,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    pub search: String,
    pub success: Option<bool>,
    pub dialect: Option<String>,
    pub source: Option<String>,
    pub connection_id: Option<u64>,
    pub database: String,
    pub min_executed_at_ms: Option<u64>,
    pub sort: HistorySort,
}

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
    #[serde(skip)]
    db_path: Option<PathBuf>,
    #[serde(skip)]
    revision: u64,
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
        self.revision = self.revision.wrapping_add(1);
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
                self.revision = self.revision.wrapping_add(1);
                return id;
            }
        }
        self.add_record(sql, duration_ms, success, meta)
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        let removed = self.entries.len() != before;
        if removed {
            self.revision = self.revision.wrapping_add(1);
        }
        removed
    }

    pub fn clear_connection(&mut self, connection_id: Option<u64>) {
        if let Some(connection_id) = connection_id {
            let before = self.entries.len();
            self.entries
                .retain(|entry| entry.connection_id != Some(connection_id));
            if self.entries.len() != before {
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }

    pub fn clear(&mut self) {
        if !self.entries.is_empty() {
            self.entries.clear();
            self.revision = self.revision.wrapping_add(1);
        }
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

    /// Incremented on every in-memory mutation so callers can cache query
    /// results.
    pub fn revision(&self) -> u64 {
        self.revision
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
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Queries the SQLite history database with filters and FTS5 search,
    /// falling back to in-memory filtering for detached stores.
    pub fn query(&self, filter: &HistoryFilter) -> Vec<HistoryEntry> {
        if let Some(path) = &self.db_path
            && path.is_file()
            && let Ok(entries) = self.query_sqlite(path, filter)
        {
            return entries;
        }
        self.query_in_memory(filter)
    }

    fn query_sqlite(&self, path: &Path, filter: &HistoryFilter) -> io::Result<Vec<HistoryEntry>> {
        let connection = open_read_connection(path)?;
        let search = filter.search.trim();
        let use_fts = search.chars().count() >= 3;
        let mut sql = String::from(
            "SELECT h.id, h.sql, h.executed_at_ms, h.duration_ms, h.success, h.connection_id,
                    h.connection_name, h.dialect, h.database_name, h.source, h.executions
             FROM query_history h",
        );
        if use_fts {
            sql.push_str(" JOIN query_history_fts ON query_history_fts.rowid = h.id");
        }
        let mut conditions = Vec::new();
        let mut parameters = Vec::<Value>::new();
        if !search.is_empty() {
            if use_fts {
                conditions.push("query_history_fts MATCH ?".to_string());
                parameters.push(Value::Text(fts_phrase(search)));
            } else {
                conditions.push("LOWER(h.sql) LIKE ? ESCAPE '\\'".to_string());
                parameters.push(Value::Text(format!(
                    "%{}%",
                    escape_like(&search.to_lowercase())
                )));
            }
        }
        if let Some(success) = filter.success {
            conditions.push("h.success = ?".to_string());
            parameters.push(Value::Integer(i64::from(success)));
        }
        if let Some(dialect) = filter
            .dialect
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            conditions.push("h.dialect = ? COLLATE NOCASE".to_string());
            parameters.push(Value::Text(dialect.to_string()));
        }
        if let Some(source) = filter
            .source
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            conditions.push("h.source = ? COLLATE NOCASE".to_string());
            parameters.push(Value::Text(source.to_string()));
        }
        if let Some(connection_id) = filter.connection_id {
            conditions.push("h.connection_id = ?".to_string());
            parameters.push(Value::Integer(connection_id as i64));
        }
        let database = filter.database.trim();
        if !database.is_empty() {
            conditions.push("LOWER(COALESCE(h.database_name, '')) LIKE ? ESCAPE '\\'".to_string());
            parameters.push(Value::Text(format!(
                "%{}%",
                escape_like(&database.to_lowercase())
            )));
        }
        if let Some(cutoff) = filter.min_executed_at_ms {
            conditions.push("h.executed_at_ms >= ?".to_string());
            parameters.push(Value::Integer(cutoff.min(i64::MAX as u64) as i64));
        }
        if !conditions.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conditions.join(" AND "));
        }
        sql.push_str(match filter.sort {
            HistorySort::Relevance if use_fts => {
                " ORDER BY bm25(query_history_fts) ASC, h.executed_at_ms DESC, h.id DESC"
            }
            HistorySort::Relevance | HistorySort::TimeDesc => {
                " ORDER BY h.executed_at_ms DESC, h.id DESC"
            }
            HistorySort::TimeAsc => " ORDER BY h.executed_at_ms ASC, h.id ASC",
            HistorySort::DurationDesc => " ORDER BY h.duration_ms DESC, h.executed_at_ms DESC",
            HistorySort::DurationAsc => " ORDER BY h.duration_ms ASC, h.executed_at_ms DESC",
        });
        let mut statement = connection.prepare(&sql).map_err(db_error)?;
        let rows = statement
            .query_map(params_from_iter(parameters.iter()), decode_history_row)
            .map_err(db_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db_error)
    }

    fn query_in_memory(&self, filter: &HistoryFilter) -> Vec<HistoryEntry> {
        let needle = filter.search.trim().to_lowercase();
        let database_needle = filter.database.trim().to_lowercase();
        let dialect = filter
            .dialect
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let source = filter
            .source
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let mut results: Vec<HistoryEntry> = self
            .entries
            .iter()
            .filter(|entry| {
                if !needle.is_empty() && !entry.sql.to_lowercase().contains(&needle) {
                    return false;
                }
                if let Some(status) = filter.success
                    && entry.success != status
                {
                    return false;
                }
                if let Some(dialect) = dialect
                    && !entry.dialect.eq_ignore_ascii_case(dialect)
                {
                    return false;
                }
                if let Some(source) = source
                    && !entry.source.eq_ignore_ascii_case(source)
                {
                    return false;
                }
                if let Some(connection_id) = filter.connection_id
                    && entry.connection_id != Some(connection_id)
                {
                    return false;
                }
                if !database_needle.is_empty()
                    && !entry
                        .database_name
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&database_needle)
                {
                    return false;
                }
                if let Some(cutoff) = filter.min_executed_at_ms
                    && entry.executed_at_ms < cutoff
                {
                    return false;
                }
                true
            })
            .cloned()
            .collect();
        match filter.sort {
            HistorySort::Relevance if !needle.is_empty() => {
                results.sort_by(|left, right| {
                    let left_count = left.sql.to_lowercase().matches(&needle).count();
                    let right_count = right.sql.to_lowercase().matches(&needle).count();
                    right_count
                        .cmp(&left_count)
                        .then_with(|| right.executed_at_ms.cmp(&left.executed_at_ms))
                        .then_with(|| right.id.cmp(&left.id))
                });
            }
            HistorySort::Relevance | HistorySort::TimeDesc => {
                results.sort_by(|left, right| {
                    right
                        .executed_at_ms
                        .cmp(&left.executed_at_ms)
                        .then_with(|| right.id.cmp(&left.id))
                });
            }
            HistorySort::TimeAsc => {
                results.sort_by(|left, right| {
                    left.executed_at_ms
                        .cmp(&right.executed_at_ms)
                        .then_with(|| left.id.cmp(&right.id))
                });
            }
            HistorySort::DurationDesc => {
                results.sort_by(|left, right| {
                    right
                        .duration_ms
                        .cmp(&left.duration_ms)
                        .then_with(|| right.executed_at_ms.cmp(&left.executed_at_ms))
                });
            }
            HistorySort::DurationAsc => {
                results.sort_by(|left, right| {
                    left.duration_ms
                        .cmp(&right.duration_ms)
                        .then_with(|| right.executed_at_ms.cmp(&left.executed_at_ms))
                });
            }
        }
        results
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
            .query_map([], decode_history_row)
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
        Ok(Self {
            entries,
            next_id,
            db_path: Some(path.to_path_buf()),
            revision: 1,
        })
    }

    /// Loads the SQLite history database, importing a legacy `history.json`
    /// next to it on first run.
    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        match Self::load(path) {
            Ok(store) => store,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let legacy_path = path.with_extension("json");
                let Some(mut store) = Self::load_legacy_json(&legacy_path) else {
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
        let mut store: Self = serde_json::from_slice(&bytes).ok()?;
        store.revision = 1;
        Some(store)
    }

    /// Syncs the in-memory history into the SQLite database; FTS5 triggers
    /// keep the search index up to date for new and removed entries.
    pub fn save(&mut self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        let mut connection = open_connection(path, true)?;
        let transaction = connection.transaction().map_err(db_error)?;

        let existing_ids: HashSet<i64> = {
            let mut statement = transaction
                .prepare("SELECT id FROM query_history")
                .map_err(db_error)?;
            let rows = statement
                .query_map([], |row| row.get::<_, i64>(0))
                .map_err(db_error)?;
            rows.collect::<Result<HashSet<_>, _>>().map_err(db_error)?
        };
        let current_ids: HashSet<i64> = self.entries.iter().map(|entry| entry.id as i64).collect();
        {
            let mut delete = transaction
                .prepare("DELETE FROM query_history WHERE id = ?1")
                .map_err(db_error)?;
            for id in existing_ids.difference(&current_ids) {
                delete.execute([*id]).map_err(db_error)?;
            }
        }
        {
            let mut upsert = transaction
                .prepare(
                    "INSERT INTO query_history (
                         id, position, sql, executed_at_ms, duration_ms, success,
                         connection_id, connection_name, dialect, database_name, source, executions
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                     ON CONFLICT(id) DO UPDATE SET
                         position = excluded.position,
                         executed_at_ms = excluded.executed_at_ms,
                         duration_ms = excluded.duration_ms,
                         success = excluded.success,
                         connection_id = excluded.connection_id,
                         connection_name = excluded.connection_name,
                         dialect = excluded.dialect,
                         database_name = excluded.database_name,
                         source = excluded.source,
                         executions = excluded.executions
                     WHERE query_history.position IS NOT excluded.position
                        OR query_history.executed_at_ms IS NOT excluded.executed_at_ms
                        OR query_history.duration_ms IS NOT excluded.duration_ms
                        OR query_history.success IS NOT excluded.success
                        OR query_history.connection_id IS NOT excluded.connection_id
                        OR query_history.connection_name IS NOT excluded.connection_name
                        OR query_history.dialect IS NOT excluded.dialect
                        OR query_history.database_name IS NOT excluded.database_name
                        OR query_history.source IS NOT excluded.source
                        OR query_history.executions IS NOT excluded.executions",
                )
                .map_err(db_error)?;
            for (position, entry) in self.entries.iter().enumerate() {
                upsert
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
        transaction.commit().map_err(db_error)?;
        self.db_path = Some(path.to_path_buf());
        Ok(())
    }
}

fn decode_history_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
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
}

fn fts_phrase(search: &str) -> String {
    format!("\"{}\"", search.replace('"', "\"\""))
}

fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

fn open_read_connection(path: &Path) -> io::Result<Connection> {
    let connection = Connection::open(path).map_err(db_error)?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(db_error)?;
    Ok(connection)
}

fn open_connection(path: &Path, create_parent: bool) -> io::Result<Connection> {
    if create_parent && let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let connection = open_read_connection(path)?;
    connection.execute_batch(SCHEMA).map_err(db_error)?;
    connection.execute_batch(SEARCH_SCHEMA).map_err(db_error)?;
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(db_error)?;
    if version < SCHEMA_VERSION {
        connection
            .execute_batch(
                "INSERT INTO query_history_fts(query_history_fts) VALUES('rebuild');
                 PRAGMA user_version = 2;",
            )
            .map_err(db_error)?;
    }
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
        assert_eq!(
            reloaded
                .query(&HistoryFilter {
                    search: "SELECT".into(),
                    ..HistoryFilter::default()
                })
                .len(),
            2
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn queries_history_with_fts_and_filters() {
        let path = temp_history_path("query");
        let mut store = HistoryStore::default();
        let meta = HistoryMeta {
            connection_id: Some(7),
            connection_name: "本地".into(),
            dialect: "SQLite".into(),
            database_name: Some("sales.db".into()),
            source: "编辑器".into(),
        };
        store.add_record(
            "SELECT * FROM orders WHERE total > 100",
            12,
            true,
            meta.clone(),
        );
        store.add_record(
            "UPDATE users SET name = 'orders' WHERE id = 1",
            40,
            false,
            meta,
        );
        store.add_record(
            "SELECT count(*) FROM customers",
            5,
            true,
            HistoryMeta::default(),
        );
        store.save(&path).unwrap();
        let mut store = HistoryStore::load(&path).unwrap();

        assert_eq!(store.query(&HistoryFilter::default()).len(), 3);

        let filter = HistoryFilter {
            search: "orders".into(),
            ..HistoryFilter::default()
        };
        assert_eq!(store.query(&filter).len(), 2);

        let filter = HistoryFilter {
            search: "ORDERS".into(),
            ..HistoryFilter::default()
        };
        assert_eq!(store.query(&filter).len(), 2);

        let filter = HistoryFilter {
            search: "select".into(),
            success: Some(true),
            ..HistoryFilter::default()
        };
        assert_eq!(store.query(&filter).len(), 2);

        let failed = store.query(&HistoryFilter {
            search: "orders".into(),
            success: Some(false),
            ..HistoryFilter::default()
        });
        assert_eq!(failed.len(), 1);
        assert!(failed[0].sql.starts_with("UPDATE"));

        assert!(
            store
                .query(&HistoryFilter {
                    search: "orders".into(),
                    dialect: Some("mysql".into()),
                    ..HistoryFilter::default()
                })
                .is_empty()
        );
        assert_eq!(
            store
                .query(&HistoryFilter {
                    search: "orders".into(),
                    connection_id: Some(7),
                    database: "sales".into(),
                    ..HistoryFilter::default()
                })
                .len(),
            2
        );

        let short = store.query(&HistoryFilter {
            search: "id".into(),
            ..HistoryFilter::default()
        });
        assert_eq!(short.len(), 1);
        assert!(short[0].sql.contains("WHERE id = 1"));

        let relevant = store.query(&HistoryFilter {
            search: "orders".into(),
            sort: HistorySort::Relevance,
            ..HistoryFilter::default()
        });
        assert_eq!(relevant.len(), 2);

        assert!(store.remove(failed[0].id));
        store.save(&path).unwrap();
        let reloaded = HistoryStore::load(&path).unwrap();
        assert_eq!(
            reloaded
                .query(&HistoryFilter {
                    search: "orders".into(),
                    ..HistoryFilter::default()
                })
                .len(),
            1
        );
        let dir = path.parent().unwrap().to_path_buf();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn upgrades_v1_database_and_builds_search_index() {
        let path = temp_history_path("upgrade");
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO query_history (
                     id, position, sql, executed_at_ms, duration_ms, success,
                     connection_name, dialect, source, executions
                 ) VALUES (
                     1, 0, 'SELECT * FROM legacy_orders', 1700000000000, 5, 1,
                     '', 'SQLite', '编辑器', 1
                 );
                 INSERT INTO meta (key, value) VALUES ('next_id', '1');
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        drop(connection);

        let store = HistoryStore::load(&path).unwrap();
        let found = store.query(&HistoryFilter {
            search: "legacy".into(),
            ..HistoryFilter::default()
        });
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].sql, "SELECT * FROM legacy_orders");

        let connection = Connection::open(&path).unwrap();
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 2);
        drop(connection);
        let _ = fs::remove_dir_all(dir);
    }
}
