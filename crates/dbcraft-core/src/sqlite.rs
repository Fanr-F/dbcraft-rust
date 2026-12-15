use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, InterruptHandle};

use crate::session::{DbError, ParamStatement, QueryColumn, QueryResult, Session};
use crate::value::DbValue;

pub struct SqliteSession {
    connection: Mutex<Connection>,
    interrupt: InterruptHandle,
}

impl SqliteSession {
    pub fn open_in_memory() -> Result<Self, DbError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, DbError> {
        Self::from_connection(Connection::open(path)?)
    }

    fn from_connection(connection: Connection) -> Result<Self, DbError> {
        connection.pragma_update(None, "foreign_keys", "ON")?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        let interrupt = connection.get_interrupt_handle();
        Ok(Self {
            connection: Mutex::new(connection),
            interrupt,
        })
    }

    pub fn with_connection<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| DbError::Other("SQLite connection lock poisoned".into()))?;
        f(&connection)
    }
}

impl Session for SqliteSession {
    fn execute(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let start = Instant::now();
        let connection = self
            .connection
            .lock()
            .map_err(|_| DbError::Other("SQLite connection lock poisoned".into()))?;
        let mut statement = connection.prepare(sql)?;
        let column_count = statement.column_count();
        let columns: Vec<QueryColumn> = statement
            .columns()
            .map(|column| QueryColumn {
                name: column.name().to_string(),
                declared_type: column.decl_type().map(ToString::to_string),
            })
            .collect();

        if column_count == 0 {
            let affected = statement.execute([])? as u64;
            return Ok(QueryResult {
                columns,
                rows: Vec::new(),
                affected_rows: Some(affected),
                elapsed: start.elapsed(),
                truncated: false,
            });
        }

        let mut rows = statement.query([])?;
        let mut values = Vec::new();
        let mut truncated = false;
        while let Some(row) = rows.next()? {
            if values.len() >= max_rows {
                truncated = true;
                break;
            }
            let mut record = Vec::with_capacity(column_count);
            for index in 0..column_count {
                record.push(to_db_value(row.get_ref(index)?));
            }
            values.push(record);
        }

        Ok(QueryResult {
            columns,
            rows: values,
            affected_rows: None,
            elapsed: start.elapsed(),
            truncated,
        })
    }

    fn for_each_row(
        &self,
        sql: &str,
        max_rows: usize,
        visit: &mut dyn FnMut(&[DbValue]) -> Result<(), DbError>,
    ) -> Result<usize, DbError> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| DbError::Other("SQLite connection lock poisoned".into()))?;
        let mut statement = connection.prepare(sql)?;
        let column_count = statement.column_count();
        let mut rows = statement.query([])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            if count >= max_rows {
                break;
            }
            let mut record = Vec::with_capacity(column_count);
            for index in 0..column_count {
                record.push(to_db_value(row.get_ref(index)?));
            }
            visit(&record)?;
            count += 1;
        }
        Ok(count)
    }

    fn execute_params(&self, sql: &str, params: &[DbValue]) -> Result<QueryResult, DbError> {
        let start = Instant::now();
        let connection = self
            .connection
            .lock()
            .map_err(|_| DbError::Other("SQLite connection lock poisoned".into()))?;
        let mut statement = connection.prepare(sql)?;
        let values: Vec<rusqlite::types::Value> = params.iter().map(to_sql_value).collect();
        let affected = statement.execute(rusqlite::params_from_iter(values))?;
        Ok(QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows: Some(affected as u64),
            elapsed: start.elapsed(),
            truncated: false,
        })
    }

    fn query_params(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        let start = Instant::now();
        let connection = self
            .connection
            .lock()
            .map_err(|_| DbError::Other("SQLite connection lock poisoned".into()))?;
        let mut statement = connection.prepare(sql)?;
        let column_count = statement.column_count();
        let columns: Vec<QueryColumn> = statement
            .columns()
            .map(|column| QueryColumn {
                name: column.name().to_string(),
                declared_type: column.decl_type().map(ToString::to_string),
            })
            .collect();
        let values: Vec<rusqlite::types::Value> = params.iter().map(to_sql_value).collect();

        if column_count == 0 {
            let affected = statement.execute(rusqlite::params_from_iter(values))? as u64;
            return Ok(QueryResult {
                columns,
                rows: Vec::new(),
                affected_rows: Some(affected),
                elapsed: start.elapsed(),
                truncated: false,
            });
        }

        let mut rows = statement.query(rusqlite::params_from_iter(values))?;
        let mut result_rows = Vec::new();
        let mut truncated = false;
        while let Some(row) = rows.next()? {
            if result_rows.len() >= max_rows {
                truncated = true;
                break;
            }
            let mut record = Vec::with_capacity(column_count);
            for index in 0..column_count {
                record.push(to_db_value(row.get_ref(index)?));
            }
            result_rows.push(record);
        }

        Ok(QueryResult {
            columns,
            rows: result_rows,
            affected_rows: None,
            elapsed: start.elapsed(),
            truncated,
        })
    }

    fn execute_params_batch(&self, statements: &[ParamStatement]) -> Result<u64, DbError> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| DbError::Other("SQLite connection lock poisoned".into()))?;
        let transaction = connection.transaction()?;
        let mut affected_total = 0;

        for statement in statements {
            let values: Vec<rusqlite::types::Value> =
                statement.params.iter().map(to_sql_value).collect();
            let affected =
                transaction.execute(&statement.sql, rusqlite::params_from_iter(values))? as u64;
            if let Some(expected) = statement.expect_affected
                && affected != expected
            {
                // Dropping the transaction rolls back every earlier statement.
                return Err(DbError::Conflict(format!(
                    "expected {expected} affected row(s), got {affected}"
                )));
            }
            affected_total += affected;
        }

        transaction.commit()?;
        Ok(affected_total)
    }

    fn interrupt(&self) {
        self.interrupt.interrupt();
    }
}

fn to_sql_value(value: &DbValue) -> rusqlite::types::Value {
    match value {
        DbValue::Null => rusqlite::types::Value::Null,
        DbValue::Integer(value) => rusqlite::types::Value::Integer(*value),
        DbValue::Real(value) => rusqlite::types::Value::Real(*value),
        DbValue::Text(value) => rusqlite::types::Value::Text(value.clone()),
        DbValue::Blob(value) => rusqlite::types::Value::Blob(value.clone()),
    }
}

fn to_db_value(value: ValueRef<'_>) -> DbValue {
    match value {
        ValueRef::Null => DbValue::Null,
        ValueRef::Integer(value) => DbValue::Integer(value),
        ValueRef::Real(value) => DbValue::Real(value),
        ValueRef::Text(bytes) => DbValue::Text(String::from_utf8_lossy(bytes).into_owned()),
        ValueRef::Blob(bytes) => DbValue::Blob(bytes.to_vec()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executes_queries_and_reports_columns() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute("CREATE TABLE t (id INTEGER, name TEXT)", 100)
            .unwrap();
        session
            .execute("INSERT INTO t VALUES (1, 'alpha'), (2, 'beta')", 100)
            .unwrap();
        let result = session
            .execute("SELECT id, name FROM t ORDER BY id", 100)
            .unwrap();
        assert_eq!(result.columns.len(), 2);
        assert_eq!(result.columns[0].name, "id");
        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.rows[0][0], DbValue::Integer(1));
        assert_eq!(result.rows[0][1], DbValue::Text("alpha".into()));
    }

    #[test]
    fn binds_parameters() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute("CREATE TABLE t (id INTEGER, name TEXT)", 100)
            .unwrap();
        session
            .execute_params(
                "INSERT INTO t VALUES (?, ?)",
                &[DbValue::Integer(7), DbValue::Text("seven".into())],
            )
            .unwrap();
        let result = session.execute("SELECT id, name FROM t", 100).unwrap();
        assert_eq!(result.rows[0][0], DbValue::Integer(7));
        assert_eq!(result.rows[0][1], DbValue::Text("seven".into()));
    }

    #[test]
    fn queries_with_parameters() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute("CREATE TABLE t (id INTEGER, name TEXT)", 100)
            .unwrap();
        session
            .execute("INSERT INTO t VALUES (1, 'a'), (2, 'b')", 100)
            .unwrap();

        let result = session
            .query_params(
                "SELECT id, name FROM t WHERE id > ? ORDER BY id",
                &[DbValue::Integer(1)],
                100,
            )
            .unwrap();
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.rows[0][0], DbValue::Integer(2));
        assert_eq!(result.rows[0][1], DbValue::Text("b".into()));
    }

    #[test]
    fn executes_parameter_batches_in_one_transaction() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT)", 100)
            .unwrap();
        session
            .execute("INSERT INTO t VALUES (1, 'a'), (2, 'b')", 100)
            .unwrap();

        let affected = session
            .execute_params_batch(&[
                ParamStatement::expect_one(
                    "UPDATE t SET name = ? WHERE id = ?",
                    vec![DbValue::Text("A".into()), DbValue::Integer(1)],
                ),
                ParamStatement::expect_one(
                    "UPDATE t SET name = ? WHERE id = ?",
                    vec![DbValue::Text("B".into()), DbValue::Integer(2)],
                ),
            ])
            .unwrap();
        assert_eq!(affected, 2);

        let result = session
            .execute("SELECT name FROM t ORDER BY id", 100)
            .unwrap();
        assert_eq!(result.rows[0][0], DbValue::Text("A".into()));
        assert_eq!(result.rows[1][0], DbValue::Text("B".into()));
    }

    #[test]
    fn rolls_back_a_batch_when_a_row_is_missing() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT)", 100)
            .unwrap();
        session
            .execute("INSERT INTO t VALUES (1, 'a')", 100)
            .unwrap();

        let error = session
            .execute_params_batch(&[
                ParamStatement::expect_one(
                    "UPDATE t SET name = ? WHERE id = ?",
                    vec![DbValue::Text("changed".into()), DbValue::Integer(1)],
                ),
                ParamStatement::expect_one(
                    "UPDATE t SET name = ? WHERE id = ?",
                    vec![DbValue::Text("missing".into()), DbValue::Integer(99)],
                ),
            ])
            .unwrap_err();
        assert!(matches!(error, DbError::Conflict(_)));

        let result = session.execute("SELECT name FROM t", 100).unwrap();
        assert_eq!(result.rows[0][0], DbValue::Text("a".into()));
    }

    #[test]
    fn rolls_back_a_batch_on_a_sql_error() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute("CREATE TABLE t (id INTEGER PRIMARY KEY)", 100)
            .unwrap();

        let error = session
            .execute_params_batch(&[
                ParamStatement::new("INSERT INTO t VALUES (?)", vec![DbValue::Integer(1)]),
                ParamStatement::new("INSERT INTO t VALUES (?)", vec![DbValue::Integer(1)]),
            ])
            .unwrap_err();
        assert!(matches!(error, DbError::Sqlite(_)));

        let result = session.execute("SELECT COUNT(*) FROM t", 100).unwrap();
        assert_eq!(result.rows[0][0], DbValue::Integer(0));
    }

    #[test]
    fn truncates_large_results() {
        let session = SqliteSession::open_in_memory().unwrap();
        let result = session
            .execute(
                "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 100) SELECT x FROM n",
                10,
            )
            .unwrap();
        assert!(result.truncated);
        assert_eq!(result.rows.len(), 10);
    }
}
