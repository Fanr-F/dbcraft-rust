use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::value::DbValue;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryColumn {
    pub name: String,
    pub declared_type: Option<String>,
}

#[derive(Clone, Debug)]
pub struct QueryResult {
    pub columns: Vec<QueryColumn>,
    pub rows: Vec<Vec<DbValue>>,
    pub affected_rows: Option<u64>,
    pub elapsed: Duration,
    /// True when the session stopped before reading every returned row.
    pub truncated: bool,
}

impl QueryResult {
    pub fn empty() -> Self {
        Self {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows: None,
            elapsed: Duration::ZERO,
            truncated: false,
        }
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbObject {
    pub schema: Option<String>,
    pub name: String,
    pub kind: DbObjectKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DbObjectKind {
    Table,
    View,
    Procedure,
    Function,
    Trigger,
    Index,
}

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("{0}")]
    Other(String),
}

/// A logical database connection.
///
/// Implementations must be safe to call from a background thread while the
/// interface keeps drawing. `interrupt` is best-effort and may be called from
/// another thread without waiting for the running statement.
pub trait Session: Send + Sync {
    fn execute(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError>;

    /// Executes a statement with positional parameters.
    ///
    /// Drivers that cannot bind parameters may return an error; table editing
    /// uses this so values never have to be interpolated into SQL.
    fn execute_params(&self, sql: &str, params: &[DbValue]) -> Result<QueryResult, DbError> {
        let _ = (sql, params);
        Err(DbError::Other(
            "this session does not support parameterized execution".into(),
        ))
    }

    fn interrupt(&self);
}
