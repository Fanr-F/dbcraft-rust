use std::io::Write;

use craftdb_core::{DbValue, Session};
use craftdb_export::to_insert_sql;

use crate::metadata::quote_identifier;

/// Writes a restorable SQL dump of a SQLite database.
///
/// Tables are created first, then their rows, then indexes, triggers and
/// views. Deferring triggers avoids re-firing them while the data is restored.
pub fn write_sqlite_database(session: &dyn Session, out: &mut dyn Write) -> Result<(), String> {
    let objects = session
        .execute(
            "SELECT type, name, sql FROM sqlite_schema \
             WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY name",
            100_000,
        )
        .map_err(|error| error.to_string())?;

    let mut tables = Vec::new();
    let mut indexes = Vec::new();
    let mut triggers = Vec::new();
    let mut views = Vec::new();
    for row in objects.rows {
        let (Some(DbValue::Text(kind)), Some(DbValue::Text(name)), Some(DbValue::Text(sql))) =
            (row.first(), row.get(1), row.get(2))
        else {
            continue;
        };
        match kind.as_str() {
            "table" => tables.push((name.clone(), sql.clone())),
            "index" => indexes.push(sql.clone()),
            "trigger" => triggers.push(sql.clone()),
            "view" => views.push(sql.clone()),
            _ => {}
        }
    }

    writeln!(out, "-- CraftDB database export").map_err(io_error)?;
    writeln!(out, "PRAGMA foreign_keys=OFF;").map_err(io_error)?;
    writeln!(out, "BEGIN TRANSACTION;").map_err(io_error)?;

    for (_, sql) in &tables {
        write_statement(out, sql)?;
    }
    for (name, _) in &tables {
        let columns = visible_columns(session, name)?;
        if columns.is_empty() {
            continue;
        }
        let select = format!(
            "SELECT {} FROM {}",
            columns
                .iter()
                .map(|column| quote_identifier(column))
                .collect::<Vec<_>>()
                .join(", "),
            quote_identifier(name)
        );
        let result = session
            .execute(&select, usize::MAX)
            .map_err(|error| error.to_string())?;
        let column_names = result
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect::<Vec<_>>();
        let inserts = to_insert_sql(name, &column_names, &result.rows);
        out.write_all(inserts.as_bytes()).map_err(io_error)?;
    }
    for sql in indexes.iter().chain(triggers.iter()).chain(views.iter()) {
        write_statement(out, sql)?;
    }

    writeln!(out, "COMMIT;").map_err(io_error)?;
    writeln!(out, "PRAGMA foreign_keys=ON;").map_err(io_error)?;
    Ok(())
}

fn visible_columns(session: &dyn Session, table: &str) -> Result<Vec<String>, String> {
    let pragma = format!("PRAGMA table_xinfo({})", quote_identifier(table));
    let result = session
        .execute(&pragma, 10_000)
        .map_err(|error| error.to_string())?;
    let mut columns = Vec::new();
    for row in result.rows {
        let Some(DbValue::Text(name)) = row.get(1) else {
            continue;
        };
        let hidden = match row.get(6) {
            Some(DbValue::Integer(value)) => *value,
            _ => 0,
        };
        if hidden == 0 {
            columns.push(name.clone());
        }
    }
    Ok(columns)
}

fn write_statement(out: &mut dyn Write, sql: &str) -> Result<(), String> {
    let sql = sql.trim();
    if sql.is_empty() {
        return Ok(());
    }
    if sql.ends_with(';') {
        writeln!(out, "{sql}").map_err(io_error)
    } else {
        writeln!(out, "{sql};").map_err(io_error)
    }
}

fn io_error(error: std::io::Error) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use craftdb_core::SqliteSession;

    fn source_database() -> SqliteSession {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL);\
                     CREATE INDEX idx_users_name ON users(name);\
                     CREATE TABLE audit (id INTEGER PRIMARY KEY, user_id INTEGER);\
                     CREATE TRIGGER users_ai AFTER INSERT ON users \
                       BEGIN INSERT INTO audit(user_id) VALUES (new.id); END;\
                     CREATE VIEW active_users AS SELECT * FROM users;\
                     CREATE TABLE gen (a INTEGER, b INTEGER GENERATED ALWAYS AS (a * 2) STORED);\
                     INSERT INTO users (id, name) VALUES (1, 'a'), (2, 'b');\
                     INSERT INTO gen (a) VALUES (3);",
                )?;
                Ok(())
            })
            .unwrap();
        session
    }

    #[test]
    fn dumps_schema_data_indexes_triggers_and_views() {
        let source = source_database();
        let mut bytes = Vec::new();
        write_sqlite_database(&source, &mut bytes).unwrap();
        let sql = String::from_utf8(bytes).unwrap();

        assert!(sql.contains("CREATE TABLE users"));
        assert!(sql.contains("INSERT INTO \"users\""));
        assert!(sql.contains("CREATE INDEX idx_users_name"));
        assert!(sql.contains("CREATE TRIGGER users_ai"));
        assert!(sql.contains("CREATE VIEW active_users"));
        assert!(sql.contains("INSERT INTO \"gen\" (\"a\") VALUES (3);"));

        let restored = SqliteSession::open_in_memory().unwrap();
        restored
            .with_connection(|connection| {
                connection.execute_batch(&sql)?;
                Ok(())
            })
            .unwrap();

        let users = restored
            .execute("SELECT name FROM users ORDER BY id", 100)
            .unwrap();
        assert_eq!(users.rows.len(), 2);
        assert_eq!(users.rows[1][0], DbValue::Text("b".into()));

        let audit = restored.execute("SELECT COUNT(*) FROM audit", 100).unwrap();
        assert_eq!(audit.rows[0][0], DbValue::Integer(2));

        let generated = restored.execute("SELECT a, b FROM gen", 100).unwrap();
        assert_eq!(generated.rows[0][1], DbValue::Integer(6));

        let view = restored
            .execute("SELECT COUNT(*) FROM active_users", 100)
            .unwrap();
        assert_eq!(view.rows[0][0], DbValue::Integer(2));
    }
}
