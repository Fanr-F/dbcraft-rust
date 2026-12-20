#![allow(dead_code)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use dbcraft_core::{
    DbError, DbValue, QueryColumn, QueryResult, Session, SqliteSession,
};
use dbcraft_import::{ColumnSpec, DatabaseKind, ImportTable};

pub fn qr(columns: &[&str], rows: Vec<Vec<DbValue>>) -> QueryResult {
    QueryResult {
        columns: columns
            .iter()
            .map(|name| QueryColumn {
                name: (*name).to_string(),
                declared_type: None,
            })
            .collect(),
        rows,
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    }
}

pub fn sqlite() -> SqliteSession {
    SqliteSession::open_in_memory().unwrap()
}

pub fn sqlite_with(sql: &str) -> SqliteSession {
    let session = sqlite();
    session
        .with_connection(|connection| {
            connection.execute_batch(sql)?;
            Ok(())
        })
        .unwrap();
    session
}

pub fn text(value: &DbValue) -> String {
    match value {
        DbValue::Text(value) => value.clone(),
        other => other.display(),
    }
}

pub fn count(session: &SqliteSession, table: &str) -> i64 {
    let result = session
        .execute(
            &format!("SELECT COUNT(*) FROM {}", quote_sqlite(table)),
            10,
        )
        .unwrap();
    match result.rows[0][0] {
        DbValue::Integer(value) => value,
        _ => panic!("count is not integer"),
    }
}

pub fn quote_sqlite(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Builds an `ImportTable` description from a real SQLite table. Used only by
/// tests so the engine receives the same metadata shape the app builds.
pub fn sqlite_import_table(session: &SqliteSession, name: &str) -> ImportTable {
    let literal = name.replace('\'', "''");
    let create = session
        .execute(
            &format!(
                "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = '{literal}'"
            ),
            10,
        )
        .unwrap()
        .rows
        .first()
        .and_then(|row| row.first())
        .map(text)
        .unwrap_or_default();
    let info = session
        .execute(
            &format!("PRAGMA table_info({})", quote_sqlite(name)),
            10_000,
        )
        .unwrap();
    let pk_count = info
        .rows
        .iter()
        .filter(|row| matches!(row.get(5), Some(DbValue::Integer(value)) if *value != 0))
        .count();
    let mut primary_key: Vec<(i64, String)> = Vec::new();
    let mut columns = Vec::new();
    for row in &info.rows {
        let column_name = text(row.get(1).unwrap());
        let data_type = text(row.get(2).unwrap());
        let not_null = matches!(row.get(3), Some(DbValue::Integer(value)) if *value != 0);
        let pk_order = match row.get(5) {
            Some(DbValue::Integer(value)) => *value,
            _ => 0,
        };
        let primary_key_column = pk_order != 0;
        if primary_key_column {
            primary_key.push((pk_order, column_name.clone()));
        }
        let auto_increment = primary_key_column
            && pk_count == 1
            && create.to_ascii_uppercase().contains("AUTOINCREMENT");
        columns.push(ColumnSpec {
            name: column_name,
            data_type,
            nullable: !not_null && !primary_key_column,
            primary_key: primary_key_column,
            auto_increment,
            computed: false,
            has_default: row.get(4).is_some_and(|value| !value.is_null()),
        });
    }
    primary_key.sort_by_key(|(order, _)| *order);
    ImportTable {
        database: None,
        schema: None,
        name: name.to_string(),
        columns,
        primary_key: primary_key.into_iter().map(|(_, name)| name).collect(),
    }
}

/// Empty column spec for building test schemas.
pub fn col(
    name: &str,
    data_type: &str,
    nullable: bool,
    primary_key: bool,
) -> ColumnSpec {
    ColumnSpec {
        name: name.to_string(),
        data_type: data_type.to_string(),
        nullable,
        primary_key,
        auto_increment: false,
        computed: false,
        has_default: false,
    }
}

pub fn table(name: &str, columns: Vec<ColumnSpec>, primary_key: &[&str]) -> ImportTable {
    ImportTable {
        database: None,
        schema: None,
        name: name.to_string(),
        columns,
        primary_key: primary_key.iter().map(|name| (*name).to_string()).collect(),
    }
}

/// A recording target used to verify MySQL / MSSQL SQL generation without a
/// live server.
pub struct RecordingSession {
    pub executed: Mutex<Vec<String>>,
    pub param_calls: Mutex<Vec<(String, Vec<DbValue>)>>,
    pub query_calls: Mutex<Vec<(String, Vec<DbValue>)>>,
    pub table_exists: bool,
    pub affected_rows: Option<u64>,
    pub fail_on_insert: Option<usize>,
    insert_count: AtomicUsize,
}

impl RecordingSession {
    pub fn new(table_exists: bool) -> Self {
        Self {
            executed: Mutex::new(Vec::new()),
            param_calls: Mutex::new(Vec::new()),
            query_calls: Mutex::new(Vec::new()),
            table_exists,
            affected_rows: Some(1),
            fail_on_insert: None,
            insert_count: AtomicUsize::new(0),
        }
    }

    pub fn with_affected(affected_rows: Option<u64>) -> Self {
        Self {
            affected_rows,
            ..Self::new(false)
        }
    }

    pub fn fail_on_insert(mut self, index: usize) -> Self {
        self.fail_on_insert = Some(index);
        self
    }

    pub fn executed(&self) -> Vec<String> {
        self.executed.lock().unwrap().clone()
    }

    pub fn param_calls(&self) -> Vec<(String, Vec<DbValue>)> {
        self.param_calls.lock().unwrap().clone()
    }

    pub fn query_calls(&self) -> Vec<(String, Vec<DbValue>)> {
        self.query_calls.lock().unwrap().clone()
    }
}

fn is_dml(sql: &str) -> bool {
    let upper = sql.trim_start().to_ascii_uppercase();
    upper.starts_with("INSERT") || upper.starts_with("REPLACE") || upper.starts_with("UPDATE") || upper.starts_with("DELETE")
}

impl Session for RecordingSession {
    fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
        self.executed.lock().unwrap().push(sql.to_string());
        Ok(QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows: is_dml(sql).then(|| self.affected_rows.unwrap_or(1)),
            elapsed: Duration::ZERO,
            truncated: false,
        })
    }

    fn execute_params(&self, sql: &str, params: &[DbValue]) -> Result<QueryResult, DbError> {
        let index = self.insert_count.fetch_add(1, Ordering::SeqCst) + 1;
        self.param_calls
            .lock()
            .unwrap()
            .push((sql.to_string(), params.to_vec()));
        if self.fail_on_insert == Some(index) {
            return Err(DbError::Other("simulated insert failure".into()));
        }
        Ok(QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows: Some(1),
            elapsed: Duration::ZERO,
            truncated: false,
        })
    }

    fn query_params(
        &self,
        sql: &str,
        params: &[DbValue],
        _max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        self.query_calls
            .lock()
            .unwrap()
            .push((sql.to_string(), params.to_vec()));
        if self.table_exists {
            Ok(qr(&["exists"], vec![vec![DbValue::Integer(1)]]))
        } else {
            Ok(QueryResult::empty())
        }
    }

    fn interrupt(&self) {}
}

/// A source session that returns fixed rows when queried.
pub struct FakeSourceSession {
    pub rows: Vec<Vec<DbValue>>,
    pub error: Option<String>,
    pub executed: Mutex<Vec<String>>,
}

impl FakeSourceSession {
    pub fn new(rows: Vec<Vec<DbValue>>) -> Self {
        Self {
            rows,
            error: None,
            executed: Mutex::new(Vec::new()),
        }
    }

    pub fn failing(message: &str) -> Self {
        Self {
            rows: Vec::new(),
            error: Some(message.to_string()),
            executed: Mutex::new(Vec::new()),
        }
    }

    pub fn executed(&self) -> Vec<String> {
        self.executed.lock().unwrap().clone()
    }
}

impl Session for FakeSourceSession {
    fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
        self.executed.lock().unwrap().push(sql.to_string());
        if let Some(error) = &self.error {
            return Err(DbError::Other(error.clone()));
        }
        Ok(qr(&["c1", "c2", "c3", "c4"], self.rows.clone()))
    }

    fn interrupt(&self) {}
}

/// Spy wrapper around a real SQLite session that records executed SQL.
pub struct SpySource {
    pub inner: SqliteSession,
    pub executed: Mutex<Vec<String>>,
}

impl SpySource {
    pub fn new(inner: SqliteSession) -> Self {
        Self {
            inner,
            executed: Mutex::new(Vec::new()),
        }
    }

    pub fn executed(&self) -> Vec<String> {
        self.executed.lock().unwrap().clone()
    }
}

impl Session for SpySource {
    fn execute(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        self.executed.lock().unwrap().push(sql.to_string());
        self.inner.execute(sql, max_rows)
    }

    fn execute_params(&self, sql: &str, params: &[DbValue]) -> Result<QueryResult, DbError> {
        self.inner.execute_params(sql, params)
    }

    fn query_params(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        self.inner.query_params(sql, params, max_rows)
    }

    fn for_each_row(
        &self,
        sql: &str,
        max_rows: usize,
        visit: &mut dyn FnMut(&[DbValue]) -> Result<(), DbError>,
    ) -> Result<usize, DbError> {
        self.executed.lock().unwrap().push(sql.to_string());
        self.inner.for_each_row(sql, max_rows, visit)
    }

    fn interrupt(&self) {
        self.inner.interrupt();
    }
}

pub fn simple_kind_table(name: &str) -> ImportTable {
    table(
        name,
        vec![
            ColumnSpec {
                name: "id".into(),
                data_type: "int".into(),
                nullable: false,
                primary_key: true,
                auto_increment: true,
                computed: false,
                has_default: false,
            },
            ColumnSpec {
                name: "name".into(),
                data_type: "text".into(),
                nullable: true,
                primary_key: false,
                auto_increment: false,
                computed: false,
                has_default: false,
            },
        ],
        &["id"],
    )
}

pub fn kind_name() -> (DatabaseKind, DatabaseKind) {
    (DatabaseKind::Sqlite, DatabaseKind::Mysql)
}
