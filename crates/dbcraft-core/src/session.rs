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
    #[error("row conflict: {0}")]
    Conflict(String),
    #[error("{0}")]
    Other(String),
}

/// One parameterized statement inside an atomic batch.
///
/// `expect_affected` lets callers turn an optimistic-lock miss into a rollback
/// instead of silently committing a partial edit.
#[derive(Clone, Debug)]
pub struct ParamStatement {
    pub sql: String,
    pub params: Vec<DbValue>,
    pub expect_affected: Option<u64>,
}

impl ParamStatement {
    pub fn new(sql: impl Into<String>, params: Vec<DbValue>) -> Self {
        Self {
            sql: sql.into(),
            params,
            expect_affected: None,
        }
    }

    pub fn expect_one(sql: impl Into<String>, params: Vec<DbValue>) -> Self {
        Self {
            sql: sql.into(),
            params,
            expect_affected: Some(1),
        }
    }
}

/// A logical database connection.
///
/// Implementations must be safe to call from a background thread while the
/// interface keeps drawing. `interrupt` is best-effort and may be called from
/// another thread without waiting for the running statement.
pub trait Session: Send + Sync {
    fn execute(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError>;

    /// Executes one submitted statement and returns every result set it
    /// produced.
    ///
    /// SQL Server batches may contain several statements without semicolons,
    /// so one statement can return multiple result sets. Drivers without
    /// multi-result support keep single-result [`Session::execute`] behavior.
    fn execute_result_sets(
        &self,
        sql: &str,
        max_rows: usize,
    ) -> Result<Vec<QueryResult>, DbError> {
        Ok(vec![self.execute(sql, max_rows)?])
    }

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

    /// Executes a parameterized query and returns its rows.
    ///
    /// The default implementation delegates to [`Session::execute_params`],
    /// which drivers may implement for DML only.
    fn query_params(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        let _ = max_rows;
        self.execute_params(sql, params)
    }

    /// Streams result rows to `visit` without collecting the whole result.
    ///
    /// The default implementation materializes the result and walks it, which
    /// is enough for small drivers. Native drivers override it so database
    /// export never holds a whole table in memory.
    fn for_each_row(
        &self,
        sql: &str,
        max_rows: usize,
        visit: &mut dyn FnMut(&[DbValue]) -> Result<(), DbError>,
    ) -> Result<usize, DbError> {
        let result = self.execute(sql, max_rows)?;
        for row in &result.rows {
            visit(row)?;
        }
        Ok(result.rows.len())
    }

    /// Executes a statement and returns the engine's actual execution plan.
    ///
    /// This really runs the statement, so callers must confirm with the user
    /// first. Engines without an actual-plan facility return an error.
    fn actual_plan(&self, sql: &str) -> Result<String, DbError> {
        let _ = sql;
        Err(DbError::Other(
            "this session does not support actual execution plans".into(),
        ))
    }

    /// Returns every Showplan XML document produced for `sql` by the engine's
    /// estimated-plan facility. Engines that do not expose plan documents
    /// return an error. A stored procedure call may yield several documents,
    /// one per inner statement.
    fn estimated_plans(&self, sql: &str) -> Result<Vec<String>, DbError> {
        let _ = sql;
        Err(DbError::Other(
            "this session does not support estimated plan documents".into(),
        ))
    }

    /// Returns every actual-plan document produced for `sql`. The default
    /// wraps single-document `actual_plan` implementations.
    fn actual_plans(&self, sql: &str) -> Result<Vec<String>, DbError> {
        Ok(vec![self.actual_plan(sql)?])
    }

    /// Executes several parameterized statements as one unit.
    ///
    /// The default implementation is sequential and not atomic; drivers that
    /// support transactions should override it so a failure rolls back every
    /// statement in the batch.
    fn execute_params_batch(&self, statements: &[ParamStatement]) -> Result<u64, DbError> {
        let mut affected_total = 0;
        for statement in statements {
            let result = self.execute_params(&statement.sql, &statement.params)?;
            let affected = result.affected_rows.unwrap_or(0);
            if let Some(expected) = statement.expect_affected
                && affected != expected
            {
                return Err(DbError::Conflict(format!(
                    "expected {expected} affected row(s), got {affected}"
                )));
            }
            affected_total += affected;
        }
        Ok(affected_total)
    }

    fn interrupt(&self);
}
