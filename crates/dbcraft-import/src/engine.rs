use dbcraft_core::{DbError, DbValue, Session};

use crate::{
    ColumnSpec, DatabaseKind, ImportOptions, ImportOutcome, ImportReporter, ImportTable,
    ImportedTable, OnTableExists, TableData, create_table_sql, create_table_sql_for_data,
    qualified_table, quote_identifier,
};

struct AppendPlan {
    source_indices: Vec<usize>,
    target_columns: Vec<String>,
    target_auto_increment: bool,
    warnings: Vec<String>,
}

fn plan_append(source_columns: &[String], target: &ImportTable) -> Result<AppendPlan, String> {
    let mut used = vec![false; target.columns.len()];
    let mut source_indices = Vec::new();
    let mut target_columns = Vec::new();
    let mut warnings = Vec::new();
    let mut target_auto_increment = false;

    for (source_index, source_name) in source_columns.iter().enumerate() {
        let Some(target_index) = target
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(source_name))
        else {
            warnings.push(format!("目标表缺少列 {source_name}，已忽略"));
            continue;
        };
        if used[target_index] {
            warnings.push(format!("目标表列 {} 已被映射，忽略重复列 {source_name}", target.columns[target_index].name));
            continue;
        }
        let target_column = &target.columns[target_index];
        if target_column.computed {
            warnings.push(format!("目标表列 {} 为计算列，已跳过", target_column.name));
            used[target_index] = true;
            continue;
        }
        used[target_index] = true;
        source_indices.push(source_index);
        target_columns.push(target_column.name.clone());
        if target_column.auto_increment {
            target_auto_increment = true;
        }
    }

    if target_columns.is_empty() {
        return Err("没有可导入的列：目标表中找不到同名且可写的列".into());
    }

    for (index, column) in target.columns.iter().enumerate() {
        if used[index] {
            continue;
        }
        if column.computed || column.auto_increment || column.nullable || column.has_default {
            continue;
        }
        return Err(format!(
            "目标表列 {} 不能为空且没有默认值，无法省略",
            column.name
        ));
    }

    Ok(AppendPlan {
        source_indices,
        target_columns,
        target_auto_increment,
        warnings,
    })
}

fn build_insert_sql(kind: DatabaseKind, qualified: &str, columns: &[String]) -> String {
    let columns_sql = columns
        .iter()
        .map(|column| quote_identifier(kind, column))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = vec!["?"; columns.len()].join(", ");
    format!("INSERT INTO {qualified} ({columns_sql}) VALUES ({placeholders})")
}

fn begin_transaction(session: &dyn Session, kind: DatabaseKind) -> Result<(), String> {
    let sql = match kind {
        DatabaseKind::Sqlite => "BEGIN IMMEDIATE",
        DatabaseKind::Mysql => "START TRANSACTION",
        DatabaseKind::Mssql => "BEGIN TRANSACTION",
    };
    session
        .execute(sql, 1)
        .map_err(|error| format!("开始事务失败：{error}"))?;
    Ok(())
}

fn commit_transaction(session: &dyn Session, kind: DatabaseKind) -> Result<(), String> {
    let sql = match kind {
        DatabaseKind::Sqlite | DatabaseKind::Mysql => "COMMIT",
        DatabaseKind::Mssql => "COMMIT TRANSACTION",
    };
    session
        .execute(sql, 1)
        .map_err(|error| format!("提交事务失败：{error}"))?;
    Ok(())
}

fn rollback_transaction(session: &dyn Session, kind: DatabaseKind) {
    let sql = match kind {
        DatabaseKind::Sqlite | DatabaseKind::Mysql => "ROLLBACK",
        DatabaseKind::Mssql => "ROLLBACK TRANSACTION",
    };
    let _ = session.execute(sql, 1);
}

fn table_exists(
    session: &dyn Session,
    kind: DatabaseKind,
    database: Option<&str>,
    schema: Option<&str>,
    name: &str,
) -> Result<bool, String> {
    let result = match kind {
        DatabaseKind::Sqlite => session.query_params(
            "SELECT 1 FROM sqlite_schema WHERE type IN ('table', 'view') \
             AND name = ? COLLATE NOCASE LIMIT 1",
            &[DbValue::Text(name.to_string())],
            1,
        ),
        DatabaseKind::Mysql => match database.filter(|value| !value.is_empty()) {
            Some(database) => session.query_params(
                "SELECT 1 FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? LIMIT 1",
                &[
                    DbValue::Text(database.to_string()),
                    DbValue::Text(name.to_string()),
                ],
                1,
            ),
            None => session.query_params(
                "SELECT 1 FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? LIMIT 1",
                &[DbValue::Text(name.to_string())],
                1,
            ),
        },
        DatabaseKind::Mssql => {
            let schema = schema.filter(|value| !value.is_empty()).unwrap_or("dbo");
            session.query_params(
                "SELECT 1 FROM INFORMATION_SCHEMA.TABLES \
                 WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
                &[
                    DbValue::Text(schema.to_string()),
                    DbValue::Text(name.to_string()),
                ],
                1,
            )
        }
    }
    .map_err(|error| format!("检查目标表 {name} 是否存在失败：{error}"))?;
    Ok(!result.rows.is_empty())
}

struct WriterConfig {
    qualified: String,
    insert_sql: String,
    source_indices: Vec<usize>,
    table_name: String,
    identity: bool,
    cleanup_drop: bool,
}

struct TargetWriter<'a> {
    session: &'a dyn Session,
    kind: DatabaseKind,
    qualified: String,
    insert_sql: String,
    source_indices: Vec<usize>,
    table_name: String,
    identity: bool,
    identity_on: bool,
    started: bool,
    finished: bool,
    row_number: u64,
    inserted: u64,
    cleanup_drop: bool,
    reporter: &'a ImportReporter,
}

impl<'a> TargetWriter<'a> {
    fn new(
        session: &'a dyn Session,
        kind: DatabaseKind,
        config: WriterConfig,
        reporter: &'a ImportReporter,
    ) -> Self {
        Self {
            session,
            kind,
            qualified: config.qualified,
            insert_sql: config.insert_sql,
            source_indices: config.source_indices,
            table_name: config.table_name,
            identity: config.identity,
            identity_on: false,
            started: false,
            finished: false,
            row_number: 0,
            inserted: 0,
            cleanup_drop: config.cleanup_drop,
            reporter,
        }
    }

    fn set_identity(&self, on: bool) -> Result<(), String> {
        let sql = format!(
            "SET IDENTITY_INSERT {} {}",
            self.qualified,
            if on { "ON" } else { "OFF" }
        );
        self.session
            .execute(&sql, 1)
            .map_err(|error| format!("{sql} 失败：{error}"))?;
        Ok(())
    }

    fn begin(&mut self) -> Result<(), String> {
        if self.identity {
            self.set_identity(true)?;
            self.identity_on = true;
        }
        if let Err(error) = begin_transaction(self.session, self.kind) {
            if self.identity_on {
                let _ = self.set_identity(false);
                self.identity_on = false;
            }
            return Err(error);
        }
        self.started = true;
        Ok(())
    }

    fn write_row(&mut self, source_row: &[DbValue]) -> Result<(), String> {
        self.reporter.check()?;
        self.row_number += 1;
        let values: Vec<DbValue> = self
            .source_indices
            .iter()
            .map(|index| source_row.get(*index).cloned().unwrap_or(DbValue::Null))
            .collect();
        self.session
            .execute_params(&self.insert_sql, &values)
            .map_err(|error| {
                format!(
                    "表 {} 第 {} 行写入失败：{error}",
                    self.table_name, self.row_number
                )
            })?;
        self.inserted += 1;
        self.reporter.add_rows(1);
        Ok(())
    }

    fn finish_success(&mut self) -> Result<(), String> {
        let commit = commit_transaction(self.session, self.kind);
        let identity_result = if self.identity_on {
            self.set_identity(false)
        } else {
            Ok(())
        };
        self.identity_on = false;
        self.finished = true;
        if let Err(error) = commit {
            self.started = false;
            rollback_transaction(self.session, self.kind);
            self.cleanup();
            return Err(error);
        }
        self.started = false;
        identity_result
    }

    fn abort(&mut self) {
        if self.started {
            rollback_transaction(self.session, self.kind);
            self.started = false;
        }
        if self.identity_on {
            let _ = self.set_identity(false);
            self.identity_on = false;
        }
        self.cleanup();
        self.finished = true;
    }

    fn cleanup(&self) {
        if self.cleanup_drop {
            let sql = format!("DROP TABLE IF EXISTS {}", self.qualified);
            let _ = self.session.execute(&sql, 1);
        }
    }
}

impl Drop for TargetWriter<'_> {
    fn drop(&mut self) {
        if !self.finished && (self.started || self.identity_on) {
            self.abort();
        }
    }
}

/// Imports one parsed table (CSV / JSON / XLSX) into `target`.
///
/// When `existing` is `Some`, rows are appended into that existing table with
/// column-name mapping. Otherwise a new table is created and `options.on_exists`
/// controls what happens when the name is already taken.
#[allow(clippy::too_many_arguments)]
pub fn import_table_data(
    target: &dyn Session,
    target_kind: DatabaseKind,
    target_database: Option<&str>,
    target_schema: Option<&str>,
    table_name: &str,
    data: &TableData,
    existing: Option<&ImportTable>,
    options: &ImportOptions,
    reporter: &ImportReporter,
) -> Result<ImportedTable, String> {
    let table_name = table_name.trim();
    if table_name.is_empty() {
        return Err("表名不能为空".into());
    }
    if data.columns.is_empty() {
        return Err("没有可导入的列".into());
    }
    if data.rows.iter().any(|row| row.len() != data.columns.len()) {
        return Err("数据列数与表头不一致".into());
    }
    reporter.check()?;
    reporter.add_total(1);

    if let Some(existing) = existing {
        let plan = plan_append(&data.columns, existing)?;
        let target_name = existing.name.clone();
        reporter.object(target_name.clone());
        let qualified = qualified_table(target_kind, target_database, target_schema, &target_name);
        let insert_sql = build_insert_sql(target_kind, &qualified, &plan.target_columns);
        let identity = target_kind == DatabaseKind::Mssql && plan.target_auto_increment;
        let mut writer = TargetWriter::new(
            target,
            target_kind,
            WriterConfig {
                qualified,
                insert_sql,
                source_indices: plan.source_indices,
                table_name: target_name.clone(),
                identity,
                cleanup_drop: false,
            },
            reporter,
        );
        writer.begin()?;
        for row in &data.rows {
            if let Err(error) = writer.write_row(row) {
                writer.abort();
                return Err(error);
            }
        }
        writer.finish_success()?;
        return Ok(ImportedTable {
            name: target_name,
            rows: writer.inserted,
            skipped: false,
            warnings: plan.warnings,
        });
    }

    let qualified = qualified_table(target_kind, target_database, target_schema, table_name);
    let exists = table_exists(target, target_kind, target_database, target_schema, table_name)?;
    reporter.object(table_name.to_string());
    if exists {
        match options.on_exists {
            OnTableExists::Fail => {
                return Err(format!("目标表已存在：{table_name}"));
            }
            OnTableExists::Skip => {
                return Ok(ImportedTable {
                    name: table_name.to_string(),
                    rows: 0,
                    skipped: true,
                    warnings: Vec::new(),
                });
            }
            OnTableExists::Replace => {
                target
                    .execute(&format!("DROP TABLE IF EXISTS {qualified}"), 1)
                    .map_err(|error| format!("删除表 {table_name} 失败：{error}"))?;
            }
        }
    }

    let ddl = create_table_sql_for_data(
        target_kind,
        target_database,
        target_schema,
        table_name,
        &data.columns,
        &data.types,
    );
    target
        .execute(&ddl, 1)
        .map_err(|error| format!("创建表 {table_name} 失败：{error}"))?;

    let insert_sql = build_insert_sql(target_kind, &qualified, &data.columns);
    let mut writer = TargetWriter::new(
        target,
        target_kind,
        WriterConfig {
            qualified: qualified.clone(),
            insert_sql,
            source_indices: (0..data.columns.len()).collect(),
            table_name: table_name.to_string(),
            identity: false,
            cleanup_drop: true,
        },
        reporter,
    );
    if let Err(error) = writer.begin() {
        let _ = target.execute(&format!("DROP TABLE IF EXISTS {qualified}"), 1);
        return Err(error);
    }
    for row in &data.rows {
        if let Err(error) = writer.write_row(row) {
            writer.abort();
            return Err(error);
        }
    }
    writer.finish_success()?;
    Ok(ImportedTable {
        name: table_name.to_string(),
        rows: writer.inserted,
        skipped: false,
        warnings: Vec::new(),
    })
}

fn stream_source_rows(
    source: &dyn Session,
    select_sql: &str,
    writer: &mut TargetWriter<'_>,
    reporter: &ImportReporter,
) -> Result<(), String> {
    let mut captured: Option<String> = None;
    let visit_result = source.for_each_row(select_sql, usize::MAX, &mut |row| {
        if let Err(error) = reporter.check() {
            captured = Some(error);
            return Err(DbError::Other("import cancelled".into()));
        }
        if let Err(error) = writer.write_row(row) {
            captured = Some(error);
            return Err(DbError::Other("target write failed".into()));
        }
        Ok(())
    });
    match visit_result {
        Ok(_) => Ok(()),
        Err(source_error) => Err(captured.unwrap_or_else(|| format!("读取源表失败：{source_error}"))),
    }
}

/// Copies the selected source tables into `target`.
///
/// `existing_targets = Some(...)` switches to append mode: each source table
/// is matched to a same-named target table and columns are mapped by name.
/// Otherwise tables are created from the source schema and `options.on_exists`
/// controls same-name collisions.
#[allow(clippy::too_many_arguments)]
pub fn import_database_tables(
    source: &dyn Session,
    source_kind: DatabaseKind,
    tables: &[ImportTable],
    target: &dyn Session,
    target_kind: DatabaseKind,
    target_database: Option<&str>,
    target_schema: Option<&str>,
    existing_targets: Option<&[ImportTable]>,
    options: &ImportOptions,
    reporter: &ImportReporter,
) -> Result<ImportOutcome, String> {
    if tables.is_empty() {
        return Err("请选择至少一个表".into());
    }
    reporter.check()?;
    reporter.add_total(tables.len());
    let mut outcome = ImportOutcome::default();

    for source_table in tables {
        reporter.check()?;
        let storage: Vec<&ColumnSpec> = source_table
            .columns
            .iter()
            .filter(|column| !column.computed)
            .collect();
        if storage.is_empty() {
            return Err(format!("表 {} 没有可导入的列", source_table.name));
        }
        let source_columns: Vec<String> = storage
            .iter()
            .map(|column| column.name.clone())
            .collect();
        let select_sql = format!(
            "SELECT {} FROM {}",
            source_columns
                .iter()
                .map(|column| quote_identifier(source_kind, column))
                .collect::<Vec<_>>()
                .join(", "),
            qualified_table(
                source_kind,
                source_table.database.as_deref(),
                source_table.schema.as_deref(),
                &source_table.name
            )
        );
        reporter.object(source_table.name.clone());

        if let Some(existing_targets) = existing_targets {
            let Some(target_table) = existing_targets
                .iter()
                .find(|table| table.name.eq_ignore_ascii_case(&source_table.name))
            else {
                return Err(format!("目标表不存在：{}", source_table.name));
            };
            let plan = plan_append(&source_columns, target_table)?;
            let target_name = target_table.name.clone();
            let qualified =
                qualified_table(target_kind, target_database, target_schema, &target_name);
            let insert_sql = build_insert_sql(target_kind, &qualified, &plan.target_columns);
            let identity = target_kind == DatabaseKind::Mssql && plan.target_auto_increment;
            let mut writer = TargetWriter::new(
                target,
                target_kind,
                WriterConfig {
                    qualified,
                    insert_sql,
                    source_indices: plan.source_indices,
                    table_name: target_name.clone(),
                    identity,
                    cleanup_drop: false,
                },
                reporter,
            );
            writer.begin()?;
            if let Err(error) = stream_source_rows(source, &select_sql, &mut writer, reporter) {
                writer.abort();
                return Err(error);
            }
            writer.finish_success()?;
            let rows = writer.inserted;
            outcome.tables.push(ImportedTable {
                name: target_name,
                rows,
                skipped: false,
                warnings: plan.warnings,
            });
            outcome.rows += rows;
            continue;
        }

        let qualified = qualified_table(
            target_kind,
            target_database,
            target_schema,
            &source_table.name,
        );
        let exists = table_exists(
            target,
            target_kind,
            target_database,
            target_schema,
            &source_table.name,
        )?;
        if exists {
            match options.on_exists {
                OnTableExists::Fail => {
                    return Err(format!("目标表已存在：{}", source_table.name));
                }
                OnTableExists::Skip => {
                    outcome.tables.push(ImportedTable {
                        name: source_table.name.clone(),
                        rows: 0,
                        skipped: true,
                        warnings: Vec::new(),
                    });
                    continue;
                }
                OnTableExists::Replace => {
                    target
                        .execute(&format!("DROP TABLE IF EXISTS {qualified}"), 1)
                        .map_err(|error| {
                            format!("删除表 {} 失败：{error}", source_table.name)
                        })?;
                }
            }
        }

        let ddl = create_table_sql(
            source_kind,
            target_kind,
            target_database,
            target_schema,
            source_table,
        )?;
        target
            .execute(&ddl, 1)
            .map_err(|error| format!("创建表 {} 失败：{error}", source_table.name))?;

        let insert_sql = build_insert_sql(target_kind, &qualified, &source_columns);
        let identity =
            target_kind == DatabaseKind::Mssql && storage.iter().any(|column| column.auto_increment);
        let mut writer = TargetWriter::new(
            target,
            target_kind,
            WriterConfig {
                qualified: qualified.clone(),
                insert_sql,
                source_indices: (0..source_columns.len()).collect(),
                table_name: source_table.name.clone(),
                identity,
                cleanup_drop: true,
            },
            reporter,
        );
        if let Err(error) = writer.begin() {
            let _ = target.execute(&format!("DROP TABLE IF EXISTS {qualified}"), 1);
            return Err(error);
        }
        if let Err(error) = stream_source_rows(source, &select_sql, &mut writer, reporter) {
            writer.abort();
            return Err(error);
        }
        writer.finish_success()?;
        let rows = writer.inserted;
        outcome.tables.push(ImportedTable {
            name: source_table.name.clone(),
            rows,
            skipped: false,
            warnings: Vec::new(),
        });
        outcome.rows += rows;
    }

    Ok(outcome)
}
