use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, InterruptHandle};

use crate::session::{DbError, QueryColumn, QueryResult, Session};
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

    fn interrupt(&self) {
        self.interrupt.interrupt();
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
