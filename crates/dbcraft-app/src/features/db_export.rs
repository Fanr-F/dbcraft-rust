use std::collections::HashSet;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use dbcraft_core::{DbError, DbValue, Session};
use dbcraft_export::{
    InsertDialect, to_csv, to_insert_sql, to_insert_sql_parts, to_json, to_xlsx,
};
use dbcraft_storage::ConnectionKind;

use dbcraft_schema::{
    ForeignKeyMeta, IndexMeta, Metadata, TableMeta, mssql_create_table_ddl, mssql_qualified,
    quote_identifier, quote_mssql,
};

/// Rows buffered before an INSERT batch is written to disk.
pub const EXPORT_BATCH_ROWS: usize = 500;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportSection {
    Table,
    View,
    Routine,
    Trigger,
}

/// Optional object filter. `None` means "every object in this section".
#[derive(Clone, Debug, Default)]
pub struct ExportSelection {
    tables: Option<HashSet<String>>,
    views: Option<HashSet<String>>,
    routines: Option<HashSet<String>>,
    triggers: Option<HashSet<String>>,
}

impl ExportSelection {
    fn slot(&self, section: ExportSection) -> &Option<HashSet<String>> {
        match section {
            ExportSection::Table => &self.tables,
            ExportSection::View => &self.views,
            ExportSection::Routine => &self.routines,
            ExportSection::Trigger => &self.triggers,
        }
    }

    fn slot_mut(&mut self, section: ExportSection) -> &mut Option<HashSet<String>> {
        match section {
            ExportSection::Table => &mut self.tables,
            ExportSection::View => &mut self.views,
            ExportSection::Routine => &mut self.routines,
            ExportSection::Trigger => &mut self.triggers,
        }
    }

    pub fn includes(&self, section: ExportSection, name: &str) -> bool {
        self.slot(section)
            .as_ref()
            .is_none_or(|set| set.iter().any(|item| item.eq_ignore_ascii_case(name)))
    }

    pub fn is_all(&self, section: ExportSection) -> bool {
        self.slot(section).is_none()
    }

    pub fn selected_count(&self, section: ExportSection, universe: &[String]) -> usize {
        if self.is_all(section) {
            universe.len()
        } else {
            universe
                .iter()
                .filter(|name| self.includes(section, name))
                .count()
        }
    }

    /// Ticks or unticks one object. Selects from `universe` on the first
    /// change so partially selected sections start from the full list.
    pub fn set(&mut self, section: ExportSection, name: &str, selected: bool, universe: &[String]) {
        let slot = self.slot_mut(section);
        if selected {
            if let Some(set) = slot {
                if let Some(existing) = set
                    .iter()
                    .find(|item| item.eq_ignore_ascii_case(name))
                    .cloned()
                {
                    if existing != name {
                        set.remove(&existing);
                        set.insert(name.to_string());
                    }
                } else {
                    set.insert(name.to_string());
                }
            }
        } else {
            let set = slot.get_or_insert_with(|| universe.iter().cloned().collect());
            set.retain(|item| !item.eq_ignore_ascii_case(name));
        }
        if slot
            .as_ref()
            .is_some_and(|set| universe.iter().all(|item| set.contains(item)))
        {
            *slot = None;
        }
    }

    pub fn select_all(&mut self, section: ExportSection) {
        *self.slot_mut(section) = None;
    }

    pub fn select_none(&mut self, section: ExportSection) {
        *self.slot_mut(section) = Some(HashSet::new());
    }
}

/// Snapshot of a running export shown in the status bar.
#[derive(Clone, Debug, Default)]
pub struct ExportProgress {
    pub current: String,
    pub done: usize,
    pub total: usize,
    pub rows: u64,
}

/// Thread-safe cancellation and progress for a database export.
#[derive(Debug, Default)]
pub struct ExportReporter {
    cancelled: AtomicBool,
    progress: Mutex<ExportProgress>,
}

impl ExportReporter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Returns an error once the user has cancelled the export.
    pub fn check(&self) -> Result<(), String> {
        if self.is_cancelled() {
            Err("导出已取消".into())
        } else {
            Ok(())
        }
    }

    pub fn progress(&self) -> ExportProgress {
        self.progress
            .lock()
            .map(|progress| progress.clone())
            .unwrap_or_default()
    }

    pub fn set_total(&self, total: usize) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.total = total;
        }
    }

    /// Marks one object as started / finished and sets the status text.
    pub fn object(&self, name: impl Into<String>) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.done += 1;
            progress.current = name.into();
            progress.rows = 0;
        }
    }

    pub fn add_rows(&self, rows: u64) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.rows += rows;
        }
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
    selection: &ExportSelection,
    reporter: &ExportReporter,
) -> Result<(), String> {
    let objects = session
        .execute(
            "SELECT type, name, tbl_name, sql FROM sqlite_schema \
             WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY name",
            100_000,
        )
        .map_err(|error| error.to_string())?;

    let mut tables = Vec::new();
    let mut indexes = Vec::new();
    let mut triggers = Vec::new();
    let mut views = Vec::new();
    for row in objects.rows {
        let (
            Some(DbValue::Text(kind)),
            Some(DbValue::Text(name)),
            Some(DbValue::Text(table)),
            Some(DbValue::Text(sql)),
        ) = (row.first(), row.get(1), row.get(2), row.get(3))
        else {
            continue;
        };
        match kind.as_str() {
            "table" if selection.includes(ExportSection::Table, name) => {
                tables.push((name.clone(), sql.clone()));
            }
            "index" if selection.includes(ExportSection::Table, table) => {
                indexes.push(sql.clone());
            }
            "trigger"
                if selection.includes(ExportSection::Table, table)
                    && selection.includes(ExportSection::Trigger, name) =>
            {
                triggers.push((name.clone(), sql.clone()));
            }
            "view" if selection.includes(ExportSection::View, name) => {
                views.push((name.clone(), sql.clone()));
            }
            _ => {}
        }
    }

    writeln!(out, "-- DBCraft database export").map_err(io_error)?;
    writeln!(out, "PRAGMA foreign_keys=OFF;").map_err(io_error)?;
    writeln!(out, "BEGIN TRANSACTION;").map_err(io_error)?;

    let mut total = 0;
    if mode.includes_schema() {
        total += tables.len() + views.len() + triggers.len();
    } else {
        total += tables.len();
    }
    reporter.set_total(total);

    if mode.includes_schema() {
        for (name, sql) in &tables {
            reporter.check()?;
            reporter.object(name.clone());
            write_statement(out, sql)?;
        }
    }
    if mode.includes_data() {
        for (name, _) in &tables {
            if !mode.includes_schema() {
                reporter.check()?;
                reporter.object(name.clone());
            }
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
            let mut batch: Vec<Vec<DbValue>> = Vec::with_capacity(EXPORT_BATCH_ROWS);
            let mut wrote = false;
            session.for_each_row(&select, usize::MAX, &mut |row| {
                batch.push(row.to_vec());
                if batch.len() >= EXPORT_BATCH_ROWS {
                    let inserts = to_insert_sql(name, &columns, &batch);
                    out.write_all(inserts.as_bytes())
                        .map_err(|error| DbError::Other(io_error(error)))?;
                    reporter.add_rows(batch.len() as u64);
                    batch.clear();
                    wrote = true;
                    reporter.check().map_err(DbError::Other)?;
                }
                Ok(())
            })
            .map_err(|error| error.to_string())?;
            if !batch.is_empty() {
                let inserts = to_insert_sql(name, &columns, &batch);
                out.write_all(inserts.as_bytes()).map_err(io_error)?;
                reporter.add_rows(batch.len() as u64);
                wrote = true;
            }
            if wrote {
                reporter.check()?;
            }
        }
    }
    if mode.includes_schema() {
        for sql in &indexes {
            write_statement(out, sql)?;
        }
        for (name, sql) in &triggers {
            reporter.check()?;
            reporter.object(name.clone());
            write_statement(out, sql)?;
        }
        for (name, sql) in &views {
            reporter.check()?;
            reporter.object(name.clone());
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataExportFormat {
    Csv,
    Json,
    Xlsx,
}

impl DataExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
            Self::Xlsx => "xlsx",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::Xlsx => "Excel",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DataExportTable {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: String,
}

/// Exports one or more tables / views as CSV, JSON or XLSX files.
///
/// With a single table `destination` is the output file; with several tables
/// it is a directory and each table is written to `<name>.<ext>`.
pub fn write_table_data_files(
    session: &dyn Session,
    kind: ConnectionKind,
    tables: &[DataExportTable],
    format: DataExportFormat,
    destination: &std::path::Path,
    reporter: &ExportReporter,
) -> Result<(), String> {
    if tables.is_empty() {
        return Err("请选择至少一个表或视图".into());
    }
    let multiple = tables.len() > 1;
    if multiple {
        std::fs::create_dir_all(destination).map_err(io_error)?;
    }
    reporter.set_total(tables.len());
    for table in tables {
        reporter.check()?;
        reporter.object(table.name.clone());
        let qualified = data_export_ref(kind, table);
        let sql = format!("SELECT * FROM {qualified}");
        let result = session
            .execute(&sql, usize::MAX)
            .map_err(|error| error.to_string())?;
        reporter.check()?;
        reporter.add_rows(result.rows.len() as u64);
        let columns: Vec<String> = result
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect();
        let bytes = match format {
            DataExportFormat::Csv => {
                let mut csv = to_csv(&columns, &result.rows);
                csv.insert(0, '\u{feff}');
                csv.into_bytes()
            }
            DataExportFormat::Json => to_json(&columns, &result.rows).into_bytes(),
            DataExportFormat::Xlsx => to_xlsx(&columns, &result.rows)?,
        };
        let path = if multiple {
            destination.join(format!(
                "{}.{}",
                safe_file_stem(&table.name),
                format.extension()
            ))
        } else {
            destination.to_path_buf()
        };
        std::fs::write(&path, bytes).map_err(io_error)?;
    }
    Ok(())
}

fn data_export_ref(kind: ConnectionKind, table: &DataExportTable) -> String {
    match kind {
        ConnectionKind::Sqlite => quote_identifier(&table.name),
        ConnectionKind::Mysql => match table.database.as_deref().filter(|db| !db.is_empty()) {
            Some(database) => format!("{}.{}", mysql_quote(database), mysql_quote(&table.name)),
            None => mysql_quote(&table.name),
        },
        ConnectionKind::Mssql => {
            let mut parts = Vec::new();
            if let Some(database) = table.database.as_deref().filter(|db| !db.is_empty()) {
                parts.push(quote_mssql(database));
            }
            if let Some(schema) = table.schema.as_deref().filter(|schema| !schema.is_empty()) {
                parts.push(quote_mssql(schema));
            }
            parts.push(quote_mssql(&table.name));
            parts.join(".")
        }
    }
}

/// Writes `CREATE USER` / `GRANT` statements for the accounts visible in
/// `mysql.user`, skipping MySQL's internal system accounts.
#[allow(dead_code)]
pub fn write_mysql_users(session: &dyn Session, out: &mut dyn Write) -> Result<(), String> {
    let result = session
        .execute(
            "SELECT User, Host FROM mysql.user \
             WHERE User NOT IN ('mysql.sys', 'mysql.session', 'mysql.infoschema', \
                                'debian-sys-maint') \
             ORDER BY User, Host",
            100_000,
        )
        .map_err(|error| error.to_string())?;
    writeln!(out, "-- MySQL users and privileges").map_err(io_error)?;
    writeln!(out).map_err(io_error)?;
    for row in result.rows {
        let Some(user) = row.first().map(DbValue::display) else {
            continue;
        };
        let Some(host) = row.get(1).map(DbValue::display) else {
            continue;
        };
        if user.is_empty() || host.is_empty() {
            continue;
        }
        let account = format!(
            "'{}'@'{}'",
            user.replace('\\', "\\\\").replace('\'', "''"),
            host.replace('\\', "\\\\").replace('\'', "''")
        );
        let create = session
            .execute(&format!("SHOW CREATE USER {account}"), 10)
            .map_err(|error| error.to_string())?;
        for statement in create
            .rows
            .iter()
            .filter_map(|row| row.first().map(DbValue::display))
        {
            let statement = statement.trim().trim_end_matches(';');
            if !statement.is_empty() {
                writeln!(out, "{statement};").map_err(io_error)?;
            }
        }
        let grants = session
            .execute(&format!("SHOW GRANTS FOR {account}"), 1000)
            .map_err(|error| error.to_string())?;
        for grant in grants
            .rows
            .iter()
            .filter_map(|row| row.first().map(DbValue::display))
        {
            let grant = grant.trim().trim_end_matches(';');
            if !grant.is_empty() {
                writeln!(out, "{grant};").map_err(io_error)?;
            }
        }
        writeln!(out).map_err(io_error)?;
    }
    writeln!(out, "FLUSH PRIVILEGES;").map_err(io_error)?;
    Ok(())
}

pub fn write_mysql_database(
    session: &dyn Session,
    database: Option<&str>,
    out: &mut dyn Write,
    mode: ExportMode,
    selection: &ExportSelection,
    reporter: &ExportReporter,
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
    writeln!(out, "-- DBCraft MySQL database export").map_err(io_error)?;
    writeln!(out, "SET NAMES utf8mb4;").map_err(io_error)?;
    writeln!(out, "SET FOREIGN_KEY_CHECKS=0;").map_err(io_error)?;
    writeln!(out).map_err(io_error)?;

    let mut tables: Vec<(String, String)> = Vec::new();
    let mut views: Vec<(String, String)> = Vec::new();
    let mut routines: Vec<(String, String, String)> = Vec::new();
    let mut triggers: Vec<(String, String, String)> = Vec::new();
    let mut events: Vec<(String, String, String)> = Vec::new();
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
                if mode.includes_schema() && selection.includes(ExportSection::View, name) {
                    views.push((database.clone(), name.clone()));
                }
            } else if selection.includes(ExportSection::Table, name) {
                tables.push((database.clone(), name.clone()));
            }
        }
        if mode.includes_schema() {
            for (name, ddl) in mysql_routines(session, database)? {
                if selection.includes(ExportSection::Routine, &name) {
                    routines.push((database.clone(), name, ddl));
                }
            }
            for (name, ddl) in mysql_triggers(session, database)? {
                if selection.includes(ExportSection::Trigger, &name) {
                    triggers.push((database.clone(), name, ddl));
                }
            }
            for (name, ddl) in mysql_events(session, database)? {
                events.push((database.clone(), name, ddl));
            }
        }
    }

    let mut total = tables.len();
    if mode.includes_schema() {
        total += views.len() + routines.len() + triggers.len() + events.len();
    }
    reporter.set_total(total);

    if mode.includes_schema() {
        for (database, table) in &tables {
            reporter.check()?;
            reporter.object(format!("{database}.{table}"));
            writeln!(out, "USE {};", mysql_quote(database)).map_err(io_error)?;
            let ddl = mysql_show_create(session, "TABLE", database, table)?;
            write_statement(out, &ddl)?;
        }
        writeln!(out).map_err(io_error)?;
    }

    for (database, table) in tables.iter().filter(|_| mode.includes_data()) {
        if !mode.includes_schema() {
            reporter.check()?;
            reporter.object(format!("{database}.{table}"));
        }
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
        let mut batch: Vec<Vec<DbValue>> = Vec::with_capacity(EXPORT_BATCH_ROWS);
        session.for_each_row(&select, usize::MAX, &mut |row| {
            batch.push(row.to_vec());
            if batch.len() >= EXPORT_BATCH_ROWS {
                let inserts = to_insert_sql_parts(
                    &[database.as_str(), table.as_str()],
                    &columns,
                    &batch,
                    InsertDialect::Mysql,
                );
                out.write_all(inserts.as_bytes())
                    .map_err(|error| DbError::Other(io_error(error)))?;
                reporter.add_rows(batch.len() as u64);
                batch.clear();
                reporter.check().map_err(DbError::Other)?;
            }
            Ok(())
        })
        .map_err(|error| error.to_string())?;
        if !batch.is_empty() {
            let inserts = to_insert_sql_parts(
                &[database.as_str(), table.as_str()],
                &columns,
                &batch,
                InsertDialect::Mysql,
            );
            out.write_all(inserts.as_bytes()).map_err(io_error)?;
            reporter.add_rows(batch.len() as u64);
        }
    }

    if mode.includes_schema() {
        for (database, name, ddl) in &routines {
            reporter.check()?;
            reporter.object(format!("{database}.{name}"));
            writeln!(out, "USE {};", mysql_quote(database)).map_err(io_error)?;
            write_mysql_delimited(out, ddl)?;
        }

        for (database, view) in &views {
            reporter.check()?;
            reporter.object(format!("{database}.{view}"));
            writeln!(out, "USE {};", mysql_quote(database)).map_err(io_error)?;
            let ddl = mysql_show_create(session, "VIEW", database, view)?;
            write_statement(out, &strip_definer(&ddl))?;
        }

        for (database, name, ddl) in &triggers {
            reporter.check()?;
            reporter.object(format!("{database}.{name}"));
            writeln!(out, "USE {};", mysql_quote(database)).map_err(io_error)?;
            write_mysql_delimited(out, ddl)?;
        }

        for (database, name, ddl) in &events {
            reporter.check()?;
            reporter.object(format!("{database}.{name}"));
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
    selection: &ExportSelection,
    reporter: &ExportReporter,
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

    writeln!(out, "-- DBCraft MSSQL database export").map_err(io_error)?;
    writeln!(out, "USE {};", quote_mssql(&database)).map_err(io_error)?;
    writeln!(out, "GO").map_err(io_error)?;
    writeln!(out, "SET NOCOUNT ON;").map_err(io_error)?;
    writeln!(out, "GO").map_err(io_error)?;
    writeln!(out).map_err(io_error)?;

    let mut tables: Vec<TableMeta> = metadata
        .tables
        .iter()
        .filter(|table| table.database.as_deref() == Some(database.as_str()))
        .filter(|table| selection.includes(ExportSection::Table, &table.name))
        .cloned()
        .collect();
    tables.sort_by(|left, right| {
        (left.schema.as_deref(), &left.name).cmp(&(right.schema.as_deref(), &right.name))
    });
    let views: Vec<TableMeta> = metadata
        .views
        .iter()
        .filter(|view| view.database.as_deref() == Some(database.as_str()))
        .filter(|view| selection.includes(ExportSection::View, &view.name))
        .cloned()
        .collect();

    let mut total = tables.len();
    if mode.includes_schema() {
        total += views.len() + 3;
    }
    reporter.set_total(total);

    if mode.includes_schema() {
        for table in &tables {
            reporter.check()?;
            reporter.object(format!("{}.{}", table.schema.as_deref().unwrap_or("dbo"), table.name));
            write_mssql_statement(out, &mssql_create_table_ddl(table))?;
            for statement in dbcraft_schema::mssql_extended_property_ddl(table) {
                write_mssql_statement(out, &statement)?;
            }
        }
    }

    if mode.includes_data() {
        for table in &tables {
            if !mode.includes_schema() {
                reporter.check()?;
                reporter.object(format!(
                    "{}.{}",
                    table.schema.as_deref().unwrap_or("dbo"),
                    table.name
                ));
            }
            write_mssql_table_data(session, table, out, reporter)?;
        }
    }

    if mode.includes_schema() {
        let mut wrote_objects = false;
        for table in &tables {
            reporter.check()?;
            for index in table.indexes.iter().filter(|index| !index.primary) {
                write_mssql_statement(out, &mssql_index_ddl(table, index))?;
                wrote_objects = true;
            }
        }
        for table in &tables {
            reporter.check()?;
            for foreign_key in &table.foreign_keys {
                write_mssql_statement(out, &mssql_foreign_key_ddl(table, foreign_key))?;
                wrote_objects = true;
            }
        }
        if wrote_objects {
            writeln!(out).map_err(io_error)?;
        }

        reporter.check()?;
        reporter.object("例程");
        write_mssql_definitions(
            session,
            "'FN','IF','TF'",
            out,
            selection,
            ExportSection::Routine,
        )?;

        for view in &views {
            reporter.check()?;
            reporter.object(format!("{}.{}", view.schema.as_deref().unwrap_or("dbo"), view.name));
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

        reporter.check()?;
        reporter.object("存储过程");
        write_mssql_definitions(session, "'P'", out, selection, ExportSection::Routine)?;
        reporter.check()?;
        reporter.object("触发器");
        write_mssql_definitions(session, "'TR'", out, selection, ExportSection::Trigger)?;
        reporter.check()?;
        reporter.object("同义词");
        if let Ok(result) = session.execute(
            "SELECT s.name, sc.name, s.base_object_name \
             FROM sys.synonyms s \
             JOIN sys.schemas sc ON sc.schema_id = s.schema_id \
             ORDER BY sc.name, s.name",
            10_000,
        ) {
            for row in result.rows {
                let Some(name) = row.first().map(DbValue::display) else {
                    continue;
                };
                let Some(schema) = row.get(1).map(DbValue::display) else {
                    continue;
                };
                let Some(base) = row.get(2).map(DbValue::display) else {
                    continue;
                };
                if name.trim().is_empty() || base.trim().is_empty() {
                    continue;
                }
                let sql = format!(
                    "CREATE SYNONYM {} FOR {};",
                    mssql_qualified(Some(&schema), &name),
                    base.trim()
                );
                write_mssql_statement(out, &sql)?;
            }
        }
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
    selection: &ExportSelection,
    section: ExportSection,
) -> Result<(), String> {
    let result = session
        .execute(
            &format!(
                "SELECT o.name, OBJECT_DEFINITION(o.object_id) AS definition \
                 FROM sys.objects o \
                 WHERE o.is_ms_shipped = 0 AND o.type IN ({types}) \
                   AND OBJECT_DEFINITION(o.object_id) IS NOT NULL \
                 ORDER BY o.schema_id, o.name"
            ),
            100_000,
        )
        .map_err(|error| error.to_string())?;
    for row in result.rows {
        let Some(name) = row.first().map(DbValue::display) else {
            continue;
        };
        if !selection.includes(section, &name) {
            continue;
        }
        let Some(definition) = row.get(1).map(DbValue::display) else {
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

fn mysql_routines(
    session: &dyn Session,
    database: &str,
) -> Result<Vec<(String, String)>, String> {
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
        routines.push((name.clone(), strip_definer(&ddl)));
    }
    Ok(routines)
}

fn mysql_triggers(
    session: &dyn Session,
    database: &str,
) -> Result<Vec<(String, String)>, String> {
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
        triggers.push((name.clone(), strip_definer(&ddl)));
    }
    Ok(triggers)
}

fn mysql_events(
    session: &dyn Session,
    database: &str,
) -> Result<Vec<(String, String)>, String> {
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
        events.push((name.clone(), strip_definer(&ddl)));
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
    reporter: &ExportReporter,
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
    let identity = table.columns.iter().any(|column| column.auto_increment);
    if identity {
        writeln!(out, "SET IDENTITY_INSERT {qualified} ON;").map_err(io_error)?;
    }
    let parts = match table.schema.as_deref() {
        Some(schema) => vec![schema, table.name.as_str()],
        None => vec![table.name.as_str()],
    };
    let mut batch: Vec<Vec<DbValue>> = Vec::with_capacity(EXPORT_BATCH_ROWS);
    let mut wrote = false;
    session.for_each_row(&select, usize::MAX, &mut |row| {
        batch.push(row.to_vec());
        if batch.len() >= EXPORT_BATCH_ROWS {
            let inserts =
                to_insert_sql_parts(&parts, &columns, &batch, InsertDialect::Mssql);
            out.write_all(inserts.as_bytes())
                .map_err(|error| DbError::Other(io_error(error)))?;
            reporter.add_rows(batch.len() as u64);
            batch.clear();
            wrote = true;
            reporter.check().map_err(DbError::Other)?;
        }
        Ok(())
    })
    .map_err(|error| error.to_string())?;
    if !batch.is_empty() {
        let inserts = to_insert_sql_parts(&parts, &columns, &batch, InsertDialect::Mssql);
        out.write_all(inserts.as_bytes()).map_err(io_error)?;
        reporter.add_rows(batch.len() as u64);
        wrote = true;
    }
    if identity {
        writeln!(out, "SET IDENTITY_INSERT {qualified} OFF;").map_err(io_error)?;
    }
    if wrote {
        writeln!(out, "GO").map_err(io_error)?;
    }
    Ok(())
}

pub(crate) fn mssql_index_ddl(table: &TableMeta, index: &IndexMeta) -> String {
    let mut sql = format!(
        "CREATE {}INDEX {} ON {} ({})",
        if index.unique { "UNIQUE " } else { "" },
        quote_mssql(&index.name),
        mssql_qualified(table.schema.as_deref(), &table.name),
        index
            .columns
            .iter()
            .map(|column| quote_mssql(column))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if !index.included.is_empty() {
        sql.push_str(" INCLUDE (");
        sql.push_str(
            &index
                .included
                .iter()
                .map(|column| quote_mssql(column))
                .collect::<Vec<_>>()
                .join(", "),
        );
        sql.push(')');
    }
    if let Some(filter) = &index.filter
        && !filter.trim().is_empty()
    {
        sql.push_str(" WHERE ");
        sql.push_str(filter.trim());
    }
    sql.push(';');
    sql
}

pub(crate) fn mssql_foreign_key_ddl(table: &TableMeta, foreign_key: &ForeignKeyMeta) -> String {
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

fn first_text(result: &dbcraft_core::QueryResult, index: usize) -> Option<String> {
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
mod tests;
