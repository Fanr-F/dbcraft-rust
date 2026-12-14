use std::io::Write;

use craftdb_core::{DbValue, Session};
use craftdb_export::{InsertDialect, to_insert_sql, to_insert_sql_parts};

use crate::metadata::{
    ForeignKeyMeta, IndexMeta, Metadata, TableMeta, mssql_create_table_ddl, mssql_qualified,
    quote_identifier, quote_mssql,
};

/// Which sections of a database a dump should include.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportMode {
    Schema,
    Data,
    SchemaAndData,
}

impl ExportMode {
    pub fn includes_schema(self) -> bool {
        matches!(self, Self::Schema | Self::SchemaAndData)
    }

    pub fn includes_data(self) -> bool {
        matches!(self, Self::Data | Self::SchemaAndData)
    }
}

/// Writes a restorable SQL dump of a SQLite database.
///
/// Tables are created first, then their rows, then indexes, triggers and
/// views. Deferring triggers avoids re-firing them while the data is restored.
pub fn write_sqlite_database(
    session: &dyn Session,
    out: &mut dyn Write,
    mode: ExportMode,
) -> Result<(), String> {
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

    if mode.includes_schema() {
        for (_, sql) in &tables {
            write_statement(out, sql)?;
        }
    }
    if mode.includes_data() {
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
    }
    if mode.includes_schema() {
        for sql in indexes.iter().chain(triggers.iter()).chain(views.iter()) {
            write_statement(out, sql)?;
        }
    }

    writeln!(out, "COMMIT;").map_err(io_error)?;
    writeln!(out, "PRAGMA foreign_keys=ON;").map_err(io_error)?;
    Ok(())
}

/// Writes a restorable SQL dump of the MySQL databases selected by
/// `database`. Passing `None` dumps every non-system database.
///
/// Table definitions come from `SHOW CREATE TABLE`, so indexes, generated
/// columns and foreign keys keep their original form. Generated columns are
/// left out of the data statements because MySQL refuses to insert into them.
/// Routines, triggers and events follow the data, and compound bodies are
/// wrapped in `DELIMITER ;;` so their internal semicolons survive.
pub fn write_mysql_database(
    session: &dyn Session,
    database: Option<&str>,
    out: &mut dyn Write,
    mode: ExportMode,
) -> Result<(), String> {
    let databases = mysql_databases(session)?;
    let databases: Vec<String> = match database.filter(|name| !name.is_empty()) {
        Some(name) => databases
            .into_iter()
            .filter(|item| item.eq_ignore_ascii_case(name))
            .collect(),
        None => databases,
    };
    if databases.is_empty()
        && let Some(name) = database.filter(|name| !name.is_empty())
    {
        return Err(format!("没有找到数据库 {name}"));
    }
    writeln!(out, "-- CraftDB MySQL database export").map_err(io_error)?;
    writeln!(out, "SET NAMES utf8mb4;").map_err(io_error)?;
    writeln!(out, "SET FOREIGN_KEY_CHECKS=0;").map_err(io_error)?;
    writeln!(out).map_err(io_error)?;

    let mut tables: Vec<(String, String)> = Vec::new();
    let mut views: Vec<(String, String)> = Vec::new();
    let mut routines: Vec<(String, String)> = Vec::new();
    let mut triggers: Vec<(String, String)> = Vec::new();
    let mut events: Vec<(String, String)> = Vec::new();
    for database in &databases {
        let quoted = mysql_quote(database);
        if mode.includes_schema() {
            let create = session.execute(&format!("SHOW CREATE DATABASE {quoted}"), 10);
            let ddl = create
                .ok()
                .and_then(|result| first_text(&result, 1))
                .unwrap_or_else(|| format!("CREATE DATABASE IF NOT EXISTS {quoted};"));
            write_statement(out, &ddl)?;
        }
        writeln!(out, "USE {quoted};").map_err(io_error)?;
        writeln!(out).map_err(io_error)?;

        let objects = session
            .query_params(
                "SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME",
                &[DbValue::Text(database.clone())],
                1_000_000,
            )
            .map_err(|error| error.to_string())?;
        for row in objects.rows {
            let Some(DbValue::Text(name)) = row.first() else {
                continue;
            };
            let table_type = row.get(1).map(DbValue::display).unwrap_or_default();
            if table_type.eq_ignore_ascii_case("VIEW") {
                if mode.includes_schema() {
                    views.push((database.clone(), name.clone()));
                }
            } else {
                tables.push((database.clone(), name.clone()));
            }
        }
        if mode.includes_schema() {
            for ddl in mysql_routines(session, database)? {
                routines.push((database.clone(), ddl));
            }
            for ddl in mysql_triggers(session, database)? {
                triggers.push((database.clone(), ddl));
            }
            for ddl in mysql_events(session, database)? {
                events.push((database.clone(), ddl));
            }
        }
    }

    if mode.includes_schema() {
        for (database, table) in &tables {
            writeln!(out, "USE {};", mysql_quote(database)).map_err(io_error)?;
            let ddl = mysql_show_create(session, "TABLE", database, table)?;
            write_statement(out, &ddl)?;
        }
        writeln!(out).map_err(io_error)?;
    }

    for (database, table) in tables.iter().filter(|_| mode.includes_data()) {
        let columns = mysql_data_columns(session, database, table)?;
        if columns.is_empty() {
            continue;
        }
        let select = format!(
            "SELECT {} FROM {}.{}",
            columns
                .iter()
                .map(|column| mysql_quote(column))
                .collect::<Vec<_>>()
                .join(", "),
            mysql_quote(database),
            mysql_quote(table)
        );
        let result = session
            .execute(&select, usize::MAX)
            .map_err(|error| error.to_string())?;
        if result.rows.is_empty() {
            continue;
        }
        let names = result
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect::<Vec<_>>();
        let inserts = to_insert_sql_parts(
            &[database.as_str(), table.as_str()],
            &names,
            &result.rows,
            InsertDialect::Mysql,
        );
        out.write_all(inserts.as_bytes()).map_err(io_error)?;
    }

    if mode.includes_schema() {
        for (database, ddl) in &routines {
            writeln!(out, "USE {};", mysql_quote(database)).map_err(io_error)?;
            write_mysql_delimited(out, ddl)?;
        }

        for (database, view) in &views {
            writeln!(out, "USE {};", mysql_quote(database)).map_err(io_error)?;
            let ddl = mysql_show_create(session, "VIEW", database, view)?;
            write_statement(out, &strip_definer(&ddl))?;
        }

        for (database, ddl) in &triggers {
            writeln!(out, "USE {};", mysql_quote(database)).map_err(io_error)?;
            write_mysql_delimited(out, ddl)?;
        }

        for (database, ddl) in &events {
            writeln!(out, "USE {};", mysql_quote(database)).map_err(io_error)?;
            write_mysql_delimited(out, ddl)?;
        }
    }

    writeln!(out).map_err(io_error)?;
    writeln!(out, "SET FOREIGN_KEY_CHECKS=1;").map_err(io_error)?;
    Ok(())
}

/// Writes a restorable SQL dump of the MSSQL database described by
/// `metadata`. Tables are created first, then their rows, then indexes,
/// foreign keys and finally views, so dependencies exist before they are used.
pub fn write_mssql_database(
    session: &dyn Session,
    metadata: &Metadata,
    database: Option<&str>,
    out: &mut dyn Write,
    mode: ExportMode,
) -> Result<(), String> {
    if let Some(error) = &metadata.error {
        return Err(format!("MSSQL 元数据不完整：{error}"));
    }
    let database = database
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| metadata.current_database.clone())
        .ok_or_else(|| "无法确定 MSSQL 数据库".to_string())?;
    session
        .execute(&format!("USE {}", quote_mssql(&database)), 1)
        .map_err(|error| format!("切换到数据库 {database} 失败：{error}"))?;

    writeln!(out, "-- CraftDB MSSQL database export").map_err(io_error)?;
    writeln!(out, "USE {};", quote_mssql(&database)).map_err(io_error)?;
    writeln!(out, "GO").map_err(io_error)?;
    writeln!(out, "SET NOCOUNT ON;").map_err(io_error)?;
    writeln!(out, "GO").map_err(io_error)?;
    writeln!(out).map_err(io_error)?;

    let mut tables: Vec<TableMeta> = metadata
        .tables
        .iter()
        .filter(|table| table.database.as_deref() == Some(database.as_str()))
        .cloned()
        .collect();
    tables.sort_by(|left, right| {
        (left.schema.as_deref(), &left.name).cmp(&(right.schema.as_deref(), &right.name))
    });

    if mode.includes_schema() {
        for table in &tables {
            write_mssql_statement(out, &mssql_create_table_ddl(table))?;
        }
    }

    if mode.includes_data() {
        for table in &tables {
            write_mssql_table_data(session, table, out)?;
        }
    }

    if mode.includes_schema() {
        let mut wrote_objects = false;
        for table in &tables {
            for index in table.indexes.iter().filter(|index| !index.primary) {
                write_mssql_statement(out, &mssql_index_ddl(table, index))?;
                wrote_objects = true;
            }
        }
        for table in &tables {
            for foreign_key in &table.foreign_keys {
                write_mssql_statement(out, &mssql_foreign_key_ddl(table, foreign_key))?;
                wrote_objects = true;
            }
        }
        if wrote_objects {
            writeln!(out).map_err(io_error)?;
        }

        write_mssql_definitions(session, "'FN','IF','TF'", out)?;

        for view in metadata
            .views
            .iter()
            .filter(|view| view.database.as_deref() == Some(database.as_str()))
        {
            let object = mssql_qualified(view.schema.as_deref(), &view.name);
            let result = session
                .query_params(
                    "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                    &[DbValue::Text(object)],
                    1,
                )
                .map_err(|error| error.to_string())?;
            let Some(ddl) = first_text(&result, 0).filter(|ddl| !ddl.trim().is_empty()) else {
                continue;
            };
            write_mssql_statement(out, &ddl)?;
        }

        write_mssql_definitions(session, "'P'", out)?;
        write_mssql_definitions(session, "'TR'", out)?;
    }
    Ok(())
}

/// Writes functions, procedures or triggers whose body is stored in
/// `sys.sql_modules`. `OBJECT_DEFINITION` includes the complete CREATE
/// statement, so each one is emitted as its own batch.
fn write_mssql_definitions(
    session: &dyn Session,
    types: &str,
    out: &mut dyn Write,
) -> Result<(), String> {
    let result = session
        .execute(
            &format!(
                "SELECT OBJECT_DEFINITION(o.object_id) AS definition \
                 FROM sys.objects o \
                 WHERE o.is_ms_shipped = 0 AND o.type IN ({types}) \
                   AND OBJECT_DEFINITION(o.object_id) IS NOT NULL \
                 ORDER BY o.schema_id, o.name"
            ),
            100_000,
        )
        .map_err(|error| error.to_string())?;
    for row in result.rows {
        let Some(definition) = row.first().map(DbValue::display) else {
            continue;
        };
        if definition.trim().is_empty() {
            continue;
        }
        write_mssql_statement(out, &definition)?;
    }
    Ok(())
}

fn mysql_databases(session: &dyn Session) -> Result<Vec<String>, String> {
    let result = session
        .execute(
            "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA \
             WHERE SCHEMA_NAME NOT IN ('information_schema','mysql','performance_schema','sys') \
             ORDER BY SCHEMA_NAME",
            100_000,
        )
        .map_err(|error| error.to_string())?;
    let mut databases = Vec::new();
    for row in result.rows {
        if let Some(DbValue::Text(name)) = row.first() {
            databases.push(name.clone());
        }
    }
    Ok(databases)
}

fn mysql_show_create(
    session: &dyn Session,
    kind: &str,
    database: &str,
    object: &str,
) -> Result<String, String> {
    mysql_show_create_at(session, kind, database, object, 1)
}

/// `SHOW CREATE` puts the statement in different columns per object kind:
/// table/view use column 1, while trigger, procedure and function use column 2.
fn mysql_show_create_at(
    session: &dyn Session,
    kind: &str,
    database: &str,
    object: &str,
    ddl_index: usize,
) -> Result<String, String> {
    let qualified = format!("{}.{}", mysql_quote(database), mysql_quote(object));
    let result = session
        .execute(&format!("SHOW CREATE {kind} {qualified}"), 10)
        .map_err(|error| error.to_string())?;
    first_text(&result, ddl_index)
        .ok_or_else(|| format!("SHOW CREATE {kind} {qualified} 没有返回 DDL"))
}

fn mysql_routines(session: &dyn Session, database: &str) -> Result<Vec<String>, String> {
    let result = session
        .query_params(
            "SELECT ROUTINE_NAME, ROUTINE_TYPE FROM information_schema.ROUTINES \
             WHERE ROUTINE_SCHEMA = ? ORDER BY ROUTINE_TYPE, ROUTINE_NAME",
            &[DbValue::Text(database.to_string())],
            100_000,
        )
        .map_err(|error| error.to_string())?;
    let mut routines = Vec::new();
    for row in result.rows {
        let (Some(DbValue::Text(name)), Some(kind)) = (row.first(), row.get(1)) else {
            continue;
        };
        let kind = kind.display().to_ascii_uppercase();
        if kind != "FUNCTION" && kind != "PROCEDURE" {
            continue;
        }
        let ddl = mysql_show_create_at(session, &kind, database, name, 2)?;
        routines.push(strip_definer(&ddl));
    }
    Ok(routines)
}

fn mysql_triggers(session: &dyn Session, database: &str) -> Result<Vec<String>, String> {
    let result = session
        .query_params(
            "SELECT TRIGGER_NAME FROM information_schema.TRIGGERS \
             WHERE TRIGGER_SCHEMA = ? ORDER BY TRIGGER_NAME",
            &[DbValue::Text(database.to_string())],
            100_000,
        )
        .map_err(|error| error.to_string())?;
    let mut triggers = Vec::new();
    for row in result.rows {
        let Some(DbValue::Text(name)) = row.first() else {
            continue;
        };
        let ddl = mysql_show_create_at(session, "TRIGGER", database, name, 2)?;
        triggers.push(strip_definer(&ddl));
    }
    Ok(triggers)
}

fn mysql_events(session: &dyn Session, database: &str) -> Result<Vec<String>, String> {
    let result = session
        .query_params(
            "SELECT EVENT_NAME FROM information_schema.EVENTS \
             WHERE EVENT_SCHEMA = ? ORDER BY EVENT_NAME",
            &[DbValue::Text(database.to_string())],
            100_000,
        )
        .map_err(|error| error.to_string())?;
    let mut events = Vec::new();
    for row in result.rows {
        let Some(DbValue::Text(name)) = row.first() else {
            continue;
        };
        // SHOW CREATE EVENT returns Event, sql_mode, time_zone, Create Event.
        let ddl = mysql_show_create_at(session, "EVENT", database, name, 3)?;
        events.push(strip_definer(&ddl));
    }
    Ok(events)
}

fn write_mysql_delimited(out: &mut dyn Write, sql: &str) -> Result<(), String> {
    let sql = sql.trim().trim_end_matches(';').trim_end();
    if sql.is_empty() {
        return Ok(());
    }
    writeln!(out, "DELIMITER ;;").map_err(io_error)?;
    writeln!(out, "{sql};;").map_err(io_error)?;
    writeln!(out, "DELIMITER ;").map_err(io_error)
}

fn mysql_data_columns(
    session: &dyn Session,
    database: &str,
    table: &str,
) -> Result<Vec<String>, String> {
    let result = session
        .query_params(
            "SELECT COLUMN_NAME FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
               AND (GENERATION_EXPRESSION IS NULL OR GENERATION_EXPRESSION = '') \
             ORDER BY ORDINAL_POSITION",
            &[
                DbValue::Text(database.to_string()),
                DbValue::Text(table.to_string()),
            ],
            100_000,
        )
        .map_err(|error| error.to_string())?;
    Ok(result
        .rows
        .into_iter()
        .filter_map(|row| match row.into_iter().next() {
            Some(DbValue::Text(name)) => Some(name),
            _ => None,
        })
        .collect())
}

fn write_mssql_table_data(
    session: &dyn Session,
    table: &TableMeta,
    out: &mut dyn Write,
) -> Result<(), String> {
    let result = session
        .query_params(
            "SELECT c.COLUMN_NAME FROM INFORMATION_SCHEMA.COLUMNS c \
             WHERE c.TABLE_SCHEMA = ? AND c.TABLE_NAME = ? \
               AND c.DATA_TYPE NOT IN ('timestamp','rowversion') \
               AND COLUMNPROPERTY(OBJECT_ID(QUOTENAME(c.TABLE_SCHEMA) + '.' + \
                                             QUOTENAME(c.TABLE_NAME)), \
                                  c.COLUMN_NAME, 'IsComputed') = 0 \
             ORDER BY c.ORDINAL_POSITION",
            &[
                DbValue::Text(table.schema.clone().unwrap_or_default()),
                DbValue::Text(table.name.clone()),
            ],
            100_000,
        )
        .map_err(|error| error.to_string())?;
    let columns = result
        .rows
        .into_iter()
        .filter_map(|row| match row.into_iter().next() {
            Some(DbValue::Text(name)) => Some(name),
            _ => None,
        })
        .collect::<Vec<_>>();
    if columns.is_empty() {
        return Ok(());
    }

    let qualified = mssql_qualified(table.schema.as_deref(), &table.name);
    let select = format!(
        "SELECT {} FROM {qualified}",
        columns
            .iter()
            .map(|column| quote_mssql(column))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let data = session
        .execute(&select, usize::MAX)
        .map_err(|error| error.to_string())?;
    if data.rows.is_empty() {
        return Ok(());
    }

    let identity = table.columns.iter().any(|column| column.auto_increment);
    if identity {
        writeln!(out, "SET IDENTITY_INSERT {qualified} ON;").map_err(io_error)?;
    }
    let names = data
        .columns
        .iter()
        .map(|column| column.name.clone())
        .collect::<Vec<_>>();
    let parts = match table.schema.as_deref() {
        Some(schema) => vec![schema, table.name.as_str()],
        None => vec![table.name.as_str()],
    };
    let inserts = to_insert_sql_parts(&parts, &names, &data.rows, InsertDialect::Mssql);
    out.write_all(inserts.as_bytes()).map_err(io_error)?;
    if identity {
        writeln!(out, "SET IDENTITY_INSERT {qualified} OFF;").map_err(io_error)?;
    }
    writeln!(out, "GO").map_err(io_error)?;
    Ok(())
}

fn mssql_index_ddl(table: &TableMeta, index: &IndexMeta) -> String {
    format!(
        "CREATE {}INDEX {} ON {} ({});",
        if index.unique { "UNIQUE " } else { "" },
        quote_mssql(&index.name),
        mssql_qualified(table.schema.as_deref(), &table.name),
        index
            .columns
            .iter()
            .map(|column| quote_mssql(column))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn mssql_foreign_key_ddl(table: &TableMeta, foreign_key: &ForeignKeyMeta) -> String {
    let referenced = match foreign_key.referenced_table.split_once('.') {
        Some((schema, name)) => mssql_qualified(Some(schema), name),
        None => mssql_qualified(None, &foreign_key.referenced_table),
    };
    let mut sql = format!(
        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
        mssql_qualified(table.schema.as_deref(), &table.name),
        quote_mssql(&foreign_key.name),
        foreign_key
            .columns
            .iter()
            .map(|column| quote_mssql(column))
            .collect::<Vec<_>>()
            .join(", "),
        referenced,
        foreign_key
            .referenced_columns
            .iter()
            .map(|column| quote_mssql(column))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if let Some(action) = mssql_referential_action(&foreign_key.on_delete) {
        sql.push_str(&format!(" ON DELETE {action}"));
    }
    if let Some(action) = mssql_referential_action(&foreign_key.on_update) {
        sql.push_str(&format!(" ON UPDATE {action}"));
    }
    sql.push(';');
    sql
}

fn mssql_referential_action(action: &str) -> Option<String> {
    let action = action.trim().replace('_', " ");
    if action.is_empty() || action.eq_ignore_ascii_case("NO ACTION") {
        None
    } else {
        Some(action.to_ascii_uppercase())
    }
}

fn write_mssql_statement(out: &mut dyn Write, sql: &str) -> Result<(), String> {
    let sql = sql.trim();
    if sql.is_empty() {
        return Ok(());
    }
    if sql.ends_with(';') {
        writeln!(out, "{sql}").map_err(io_error)?;
    } else {
        writeln!(out, "{sql};").map_err(io_error)?;
    }
    writeln!(out, "GO").map_err(io_error)
}

fn mysql_quote(identifier: &str) -> String {
    format!("`{}`", identifier.replace('`', "``"))
}

/// Removes `DEFINER=`user`@`host`` from a `SHOW CREATE VIEW` statement so the
/// dump can be restored by a different account.
fn strip_definer(sql: &str) -> String {
    let Some(start) = sql.find("DEFINER=") else {
        return sql.to_string();
    };
    let rest = &sql[start + "DEFINER=".len()..];
    let mut in_backtick = false;
    let mut end = rest.len();
    for (index, character) in rest.char_indices() {
        match character {
            '`' => in_backtick = !in_backtick,
            ' ' | '\t' | '\n' | '\r' if !in_backtick => {
                end = index;
                break;
            }
            _ => {}
        }
    }
    let mut out = String::with_capacity(sql.len());
    out.push_str(&sql[..start]);
    out.push_str(rest[end..].trim_start());
    out
}

fn first_text(result: &craftdb_core::QueryResult, index: usize) -> Option<String> {
    result
        .rows
        .first()
        .and_then(|row| row.get(index))
        .map(DbValue::display)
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

/// Turns a connection or database name into a usable file stem.
pub fn safe_file_stem(value: &str) -> String {
    let cleaned = value
        .chars()
        .map(|character| {
            if matches!(
                character,
                '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            ) {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "database".into()
    } else {
        cleaned.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craftdb_core::{DbError, QueryColumn, QueryResult, SqliteSession};
    use std::time::Duration;

    fn result(columns: &[&str], rows: Vec<Vec<DbValue>>) -> QueryResult {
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

    struct FakeMysql;

    impl Session for FakeMysql {
        fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
            let result = if sql.starts_with("SELECT SCHEMA_NAME") {
                result(
                    &["SCHEMA_NAME"],
                    vec![
                        vec![DbValue::Text("craftdb_test".into())],
                        vec![DbValue::Text("other".into())],
                    ],
                )
            } else if sql.starts_with("SHOW CREATE DATABASE") {
                result(
                    &["Database", "Create Database"],
                    vec![vec![
                        DbValue::Text("craftdb_test".into()),
                        DbValue::Text(
                            "CREATE DATABASE `craftdb_test` /*!40100 DEFAULT CHARACTER SET utf8mb4 */"
                                .into(),
                        ),
                    ]],
                )
            } else if sql.starts_with("SHOW CREATE TABLE") {
                result(
                    &["Table", "Create Table"],
                    vec![vec![
                        DbValue::Text("users".into()),
                        DbValue::Text(
                            "CREATE TABLE `users` (`id` int NOT NULL AUTO_INCREMENT, \
                             `name` varchar(50), PRIMARY KEY (`id`)) ENGINE=InnoDB"
                                .into(),
                        ),
                    ]],
                )
            } else if sql.starts_with("SHOW CREATE VIEW") {
                result(
                    &["View", "Create View"],
                    vec![vec![
                        DbValue::Text("active_users".into()),
                        DbValue::Text(
                            "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER \
                             VIEW `active_users` AS select 1 AS `one`"
                                .into(),
                        ),
                    ]],
                )
            } else if sql.starts_with("SHOW CREATE TRIGGER") {
                result(
                    &["Trigger", "sql_mode", "SQL Original Statement"],
                    vec![vec![
                        DbValue::Text("trg_users".into()),
                        DbValue::Text(String::new()),
                        DbValue::Text(
                            "CREATE DEFINER=`root`@`%` TRIGGER `trg_users` AFTER INSERT ON \
                             `users` FOR EACH ROW BEGIN INSERT INTO audit(id) VALUES (NEW.id); END"
                                .into(),
                        ),
                    ]],
                )
            } else if sql.starts_with("SHOW CREATE FUNCTION") {
                result(
                    &["Function", "sql_mode", "Create Function"],
                    vec![vec![
                        DbValue::Text("fn_users".into()),
                        DbValue::Text(String::new()),
                        DbValue::Text(
                            "CREATE DEFINER=`root`@`%` FUNCTION `fn_users`() RETURNS int \
                             DETERMINISTIC RETURN 1"
                                .into(),
                        ),
                    ]],
                )
            } else if sql.starts_with("SHOW CREATE PROCEDURE") {
                result(
                    &["Procedure", "sql_mode", "Create Procedure"],
                    vec![vec![
                        DbValue::Text("proc_users".into()),
                        DbValue::Text(String::new()),
                        DbValue::Text(
                            "CREATE DEFINER=`root`@`%` PROCEDURE `proc_users`() \
                             BEGIN SELECT 1; END"
                                .into(),
                        ),
                    ]],
                )
            } else if sql.starts_with("SHOW CREATE EVENT") {
                result(
                    &["Event", "sql_mode", "time_zone", "Create Event"],
                    vec![vec![
                        DbValue::Text("ev_daily".into()),
                        DbValue::Text(String::new()),
                        DbValue::Text("SYSTEM".into()),
                        DbValue::Text(
                            "CREATE DEFINER=`root`@`%` EVENT `ev_daily` \
                             ON SCHEDULE EVERY 1 DAY DO BEGIN SELECT 1; END"
                                .into(),
                        ),
                    ]],
                )
            } else if sql.starts_with("SELECT `id`, `name` FROM") {
                result(
                    &["id", "name"],
                    vec![
                        vec![DbValue::Integer(1), DbValue::Text("a'b".into())],
                        vec![DbValue::Integer(2), DbValue::Null],
                    ],
                )
            } else {
                QueryResult::empty()
            };
            Ok(result)
        }

        fn query_params(
            &self,
            sql: &str,
            _params: &[DbValue],
            _max_rows: usize,
        ) -> Result<QueryResult, DbError> {
            let result = if sql.starts_with("SELECT TABLE_NAME, TABLE_TYPE") {
                result(
                    &["TABLE_NAME", "TABLE_TYPE"],
                    vec![
                        vec![
                            DbValue::Text("active_users".into()),
                            DbValue::Text("VIEW".into()),
                        ],
                        vec![
                            DbValue::Text("users".into()),
                            DbValue::Text("BASE TABLE".into()),
                        ],
                    ],
                )
            } else if sql.starts_with("SELECT COLUMN_NAME") {
                result(
                    &["COLUMN_NAME"],
                    vec![
                        vec![DbValue::Text("id".into())],
                        vec![DbValue::Text("name".into())],
                    ],
                )
            } else if sql.starts_with("SELECT TRIGGER_NAME") {
                result(
                    &["TRIGGER_NAME"],
                    vec![vec![DbValue::Text("trg_users".into())]],
                )
            } else if sql.starts_with("SELECT EVENT_NAME") {
                result(
                    &["EVENT_NAME"],
                    vec![vec![DbValue::Text("ev_daily".into())]],
                )
            } else if sql.starts_with("SELECT ROUTINE_NAME, ROUTINE_TYPE") {
                result(
                    &["ROUTINE_NAME", "ROUTINE_TYPE"],
                    vec![
                        vec![
                            DbValue::Text("fn_users".into()),
                            DbValue::Text("FUNCTION".into()),
                        ],
                        vec![
                            DbValue::Text("proc_users".into()),
                            DbValue::Text("PROCEDURE".into()),
                        ],
                    ],
                )
            } else {
                QueryResult::empty()
            };
            Ok(result)
        }

        fn interrupt(&self) {}
    }

    struct FakeMssql;

    impl Session for FakeMssql {
        fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
            let result = if sql.starts_with("SELECT [id], [name] FROM") {
                result(
                    &["id", "name"],
                    vec![
                        vec![DbValue::Integer(1), DbValue::Text("a".into())],
                        vec![DbValue::Integer(2), DbValue::Text("b".into())],
                    ],
                )
            } else if sql.contains("o.type IN ('FN','IF','TF')") {
                result(
                    &["definition"],
                    vec![vec![DbValue::Text(
                        "CREATE FUNCTION [dbo].[fn_users]() RETURNS int AS BEGIN RETURN 1 END"
                            .into(),
                    )]],
                )
            } else if sql.contains("o.type IN ('P')") {
                result(
                    &["definition"],
                    vec![vec![DbValue::Text(
                        "CREATE PROCEDURE [dbo].[proc_users] AS SELECT 1".into(),
                    )]],
                )
            } else if sql.contains("o.type IN ('TR')") {
                result(
                    &["definition"],
                    vec![vec![DbValue::Text(
                        "CREATE TRIGGER [dbo].[trg_users] ON [dbo].[users] AFTER INSERT AS SELECT 1"
                            .into(),
                    )]],
                )
            } else {
                QueryResult::empty()
            };
            Ok(result)
        }

        fn query_params(
            &self,
            sql: &str,
            _params: &[DbValue],
            _max_rows: usize,
        ) -> Result<QueryResult, DbError> {
            let result = if sql.starts_with("SELECT c.COLUMN_NAME") {
                result(
                    &["COLUMN_NAME"],
                    vec![
                        vec![DbValue::Text("id".into())],
                        vec![DbValue::Text("name".into())],
                    ],
                )
            } else if sql.starts_with("SELECT OBJECT_DEFINITION") {
                result(
                    &["ddl"],
                    vec![vec![DbValue::Text(
                        "CREATE VIEW [dbo].[active_users] AS SELECT 1 AS one".into(),
                    )]],
                )
            } else {
                QueryResult::empty()
            };
            Ok(result)
        }

        fn interrupt(&self) {}
    }

    fn mssql_metadata() -> Metadata {
        let users = TableMeta {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
            comment: None,
            columns: vec![
                crate::metadata::ColumnMeta {
                    name: "id".into(),
                    data_type: "int".into(),
                    primary_key: true,
                    not_null: true,
                    auto_increment: true,
                    default_value: None,
                    computed: None,
                    persisted: false,
                },
                crate::metadata::ColumnMeta {
                    name: "name".into(),
                    data_type: "nvarchar(50)".into(),
                    primary_key: false,
                    not_null: false,
                    auto_increment: false,
                    default_value: None,
                    computed: None,
                    persisted: false,
                },
            ],
            indexes: vec![
                crate::metadata::IndexMeta {
                    name: "PK_users".into(),
                    unique: true,
                    primary: true,
                    droppable: false,
                    columns: vec!["id".into()],
                },
                crate::metadata::IndexMeta {
                    name: "idx_name".into(),
                    unique: false,
                    primary: false,
                    droppable: true,
                    columns: vec!["name".into()],
                },
            ],
            foreign_keys: vec![ForeignKeyMeta {
                name: "fk_role".into(),
                columns: vec!["name".into()],
                referenced_table: "dbo.roles".into(),
                referenced_columns: vec!["name".into()],
                on_delete: "CASCADE".into(),
                on_update: "NO_ACTION".into(),
            }],
            check_constraints: vec![crate::metadata::CheckMeta {
                name: "CK_users_name".into(),
                expression: "([name]<>'')".into(),
            }],
            triggers: Vec::new(),
        };
        Metadata {
            databases: vec!["fanr".into()],
            current_database: Some("fanr".into()),
            current_schema: Some("dbo".into()),
            tables: vec![users],
            views: vec![TableMeta {
                database: Some("fanr".into()),
                schema: Some("dbo".into()),
                name: "active_users".into(),
                comment: None,
                columns: Vec::new(),
                indexes: Vec::new(),
                foreign_keys: Vec::new(),
                check_constraints: Vec::new(),
            triggers: Vec::new(),
            }],
            routines: Vec::new(),
            error: None,
        }
    }

    #[test]
    fn strips_view_definer() {
        let sql = "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER VIEW `v` AS select 1";
        let stripped = strip_definer(sql);
        assert!(!stripped.contains("DEFINER="));
        assert!(stripped.contains("SQL SECURITY DEFINER VIEW `v`"));
    }

    #[test]
    fn dumps_mysql_databases_tables_data_and_views() {
        let mut bytes = Vec::new();
        write_mysql_database(
            &FakeMysql,
            Some("craftdb_test"),
            &mut bytes,
            ExportMode::SchemaAndData,
        )
        .unwrap();
        let sql = String::from_utf8(bytes).unwrap();

        assert!(sql.contains("CREATE DATABASE `craftdb_test`"));
        assert!(sql.contains("USE `craftdb_test`;"));
        assert!(sql.contains("CREATE TABLE `users`"));
        assert!(
            sql.contains("INSERT INTO `craftdb_test`.`users` (`id`, `name`) VALUES (1, 'a''b');"),
            "{sql}"
        );
        assert!(sql.contains("INSERT INTO `craftdb_test`.`users` (`id`, `name`) VALUES (2, NULL);"));
        assert!(sql.contains("CREATE ALGORITHM=UNDEFINED SQL SECURITY DEFINER VIEW `active_users`"));
        assert!(!sql.contains("DEFINER=`root`"));
        assert!(sql.contains("SET FOREIGN_KEY_CHECKS=1;"));
        assert!(!sql.contains("`other`"));
        assert!(sql.contains("DELIMITER ;;"));
        assert!(sql.contains("CREATE TRIGGER `trg_users`"));
        assert!(sql.contains("CREATE FUNCTION `fn_users`"));
        assert!(sql.contains("CREATE PROCEDURE `proc_users`"));
        assert!(sql.contains("CREATE EVENT `ev_daily`"));
        assert!(!sql.contains("DEFINER="));
    }

    #[test]
    fn export_modes_include_only_requested_sections() {
        let mut schema = Vec::new();
        write_mysql_database(&FakeMysql, Some("craftdb_test"), &mut schema, ExportMode::Schema)
            .unwrap();
        let schema = String::from_utf8(schema).unwrap();
        assert!(schema.contains("CREATE TABLE `users`"));
        assert!(!schema.contains("INSERT INTO `craftdb_test`.`users`"));

        let mut data = Vec::new();
        write_mysql_database(&FakeMysql, Some("craftdb_test"), &mut data, ExportMode::Data)
            .unwrap();
        let data = String::from_utf8(data).unwrap();
        assert!(data.contains("INSERT INTO `craftdb_test`.`users`"));
        assert!(!data.contains("CREATE TABLE `users`"));
        assert!(!data.contains("CREATE DATABASE"));
        assert!(!data.contains("CREATE TRIGGER"));

        let mut schema = Vec::new();
        write_mssql_database(
            &FakeMssql,
            &mssql_metadata(),
            Some("fanr"),
            &mut schema,
            ExportMode::Schema,
        )
        .unwrap();
        let schema = String::from_utf8(schema).unwrap();
        assert!(schema.contains("CREATE TABLE [dbo].[users]"));
        assert!(!schema.contains("INSERT INTO [dbo].[users]"));

        let mut data = Vec::new();
        write_mssql_database(&FakeMssql, &mssql_metadata(), Some("fanr"), &mut data, ExportMode::Data).unwrap();
        let data = String::from_utf8(data).unwrap();
        assert!(data.contains("INSERT INTO [dbo].[users]"));
        assert!(!data.contains("CREATE TABLE [dbo].[users]"));
        assert!(!data.contains("CREATE INDEX"));
        assert!(!data.contains("CREATE VIEW"));
    }

    #[test]
    fn dumps_mssql_schema_data_indexes_keys_and_views() {
        let mut bytes = Vec::new();
        write_mssql_database(
            &FakeMssql,
            &mssql_metadata(),
            Some("fanr"),
            &mut bytes,
            ExportMode::SchemaAndData,
        )
        .unwrap();
        let sql = String::from_utf8(bytes).unwrap();

        assert!(sql.contains("CREATE TABLE [dbo].[users]"));
        assert!(sql.contains("[id] int IDENTITY(1,1) NOT NULL"));
        assert!(sql.contains("CONSTRAINT [CK_users_name] CHECK ([name]<>'')"));
        assert!(sql.contains("SET IDENTITY_INSERT [dbo].[users] ON;"));
        assert!(sql.contains("INSERT INTO [dbo].[users] ([id], [name]) VALUES (1, 'a');"));
        assert!(sql.contains("SET IDENTITY_INSERT [dbo].[users] OFF;"));
        assert!(sql.contains("CREATE INDEX [idx_name] ON [dbo].[users] ([name]);"));
        assert!(!sql.contains("CREATE INDEX [PK_users]"));
        assert!(
            sql.contains(
                "ALTER TABLE [dbo].[users] ADD CONSTRAINT [fk_role] FOREIGN KEY ([name]) \
                 REFERENCES [dbo].[roles] ([name]) ON DELETE CASCADE;"
            ),
            "{sql}"
        );
        assert!(sql.contains("CREATE VIEW [dbo].[active_users]"));
        assert!(sql.contains("CREATE FUNCTION [dbo].[fn_users]"));
        assert!(sql.contains("CREATE PROCEDURE [dbo].[proc_users]"));
        assert!(sql.contains("CREATE TRIGGER [dbo].[trg_users]"));
        assert!(sql.contains("GO"));
    }

    #[test]
    fn refuses_incomplete_mssql_metadata() {
        let metadata = Metadata {
            error: Some("读取 MSSQL 列失败：denied".into()),
            ..Metadata::default()
        };
        let mut bytes = Vec::new();
        let error = write_mssql_database(
            &FakeMssql,
            &metadata,
            None,
            &mut bytes,
            ExportMode::SchemaAndData,
        )
        .unwrap_err();
        assert!(error.contains("读取 MSSQL 列失败"));
        assert!(bytes.is_empty());
    }

    #[test]
    fn safe_file_stem_replaces_reserved_characters() {
        assert_eq!(safe_file_stem("a/b:c"), "a_b_c");
        assert_eq!(safe_file_stem("   "), "database");
    }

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
        write_sqlite_database(&source, &mut bytes, ExportMode::SchemaAndData).unwrap();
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

        let mut schema = Vec::new();
        write_sqlite_database(&source, &mut schema, ExportMode::Schema).unwrap();
        let schema = String::from_utf8(schema).unwrap();
        assert!(schema.contains("CREATE TABLE users"));
        assert!(schema.contains("CREATE VIEW active_users"));
        assert!(!schema.contains("INSERT INTO \"users\""));

        let mut data = Vec::new();
        write_sqlite_database(&source, &mut data, ExportMode::Data).unwrap();
        let data = String::from_utf8(data).unwrap();
        assert!(data.contains("INSERT INTO \"users\""));
        assert!(!data.contains("CREATE TABLE users"));
        assert!(!data.contains("CREATE VIEW"));
    }
}
