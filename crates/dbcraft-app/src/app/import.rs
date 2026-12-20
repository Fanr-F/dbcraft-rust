//! Database import dialog, background job and metadata adapters.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use dbcraft_core::{MssqlSession, MysqlSession, Session, SqliteSession};
use dbcraft_import::{
    ColumnSpec, DatabaseKind, ImportOptions, ImportOutcome, ImportReporter, ImportTable,
    OnTableExists, import_database_tables, import_sql_script, import_table_data, parse_csv,
    parse_json, parse_xlsx,
};

use super::*;
use crate::metadata::{Metadata, TableMeta};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImportSourceKind {
    SqlScript,
    Csv,
    Json,
    Xlsx,
    Database,
}

impl ImportSourceKind {
    fn is_file(self) -> bool {
        !matches!(self, Self::Database)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImportTargetMode {
    CreateNew,
    AppendExisting,
}

pub(super) struct ImportDraft {
    pub(super) target_connection_id: u64,
    pub(super) target_database: Option<String>,
    pub(super) target_schema: String,
    pub(super) source_kind: ImportSourceKind,
    pub(super) file_paths: Vec<PathBuf>,
    pub(super) source_connection_id: Option<u64>,
    pub(super) source_database: Option<String>,
    pub(super) source_tables: Vec<String>,
    pub(super) mode: ImportTargetMode,
    pub(super) on_exists: OnTableExists,
    pub(super) table_name: String,
    pub(super) empty_as_null: bool,
    pub(super) error: Option<String>,
}

pub(super) struct ImportJob {
    pub(super) receiver: Receiver<Result<ImportOutcome, String>>,
    pub(super) reporter: Arc<ImportReporter>,
    pub(super) target_connection_id: u64,
    pub(super) target_database: Option<String>,
}

struct ImportRequest {
    target_connection_id: u64,
    target_profile: ConnectionProfile,
    target_config: Option<ServerConfig>,
    target_database: Option<String>,
    target_schema: Option<String>,
    source_kind: ImportSourceKind,
    file_paths: Vec<PathBuf>,
    table_name: String,
    empty_as_null: bool,
    mode: ImportTargetMode,
    on_exists: OnTableExists,
    source_profile: Option<ConnectionProfile>,
    source_config: Option<ServerConfig>,
    source_database: Option<String>,
    source_kind_db: Option<DatabaseKind>,
    source_tables: Vec<ImportTable>,
    existing_targets: Option<Vec<ImportTable>>,
}

fn import_kind(kind: ConnectionKind) -> DatabaseKind {
    match kind {
        ConnectionKind::Sqlite => DatabaseKind::Sqlite,
        ConnectionKind::Mysql => DatabaseKind::Mysql,
        ConnectionKind::Mssql => DatabaseKind::Mssql,
    }
}

pub(super) fn import_table_from_meta(table: &TableMeta) -> ImportTable {
    let columns = table
        .columns
        .iter()
        .map(|column| ColumnSpec {
            name: column.name.clone(),
            data_type: column.data_type.clone(),
            nullable: !column.not_null && !column.primary_key,
            primary_key: column.primary_key,
            auto_increment: column.auto_increment,
            computed: column.computed.is_some(),
            has_default: column.default_value.is_some(),
        })
        .collect();
    let primary_key = table
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.clone())
        .collect();
    ImportTable {
        database: table.database.clone(),
        schema: table.schema.clone(),
        name: table.name.clone(),
        columns,
        primary_key,
    }
}

fn find_meta_table<'a>(
    metadata: &'a Metadata,
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    name: &str,
) -> Option<&'a TableMeta> {
    metadata.tables.iter().find(|table| {
        if !table.name.eq_ignore_ascii_case(name) {
            return false;
        }
        let database_matches = match kind {
            ConnectionKind::Sqlite => true,
            _ => match database {
                Some(database) => table
                    .database
                    .as_deref()
                    .is_some_and(|item| item.eq_ignore_ascii_case(database)),
                None => true,
            },
        };
        let schema_matches = match (kind, schema) {
            (ConnectionKind::Mssql, Some(schema)) if !schema.is_empty() => table
                .schema
                .as_deref()
                .map_or(schema.eq_ignore_ascii_case("dbo"), |item| {
                    item.eq_ignore_ascii_case(schema)
                }),
            _ => true,
        };
        database_matches && schema_matches
    })
}

fn default_file_table_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    crate::db_export::safe_file_stem(stem)
}

fn open_import_session(
    profile: &ConnectionProfile,
    config: Option<&ServerConfig>,
    database: Option<&str>,
) -> Result<Box<dyn Session>, String> {
    match profile.kind {
        ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
            .map(|session| Box::new(session) as Box<dyn Session>)
            .map_err(|error| format!("无法打开 {}：{error}", profile.target)),
        ConnectionKind::Mysql => {
            let Some(ServerConfig::Mysql(config)) = config else {
                return Err("该 MySQL 连接缺少密码，请重新编辑连接".into());
            };
            let mut config = config.clone();
            if let Some(database) = database.filter(|value| !value.is_empty()) {
                config.database = Some(database.to_string());
            }
            MysqlSession::connect(config)
                .map(|session| Box::new(session) as Box<dyn Session>)
                .map_err(|error| format!("无法连接 {}：{error}", profile.name))
        }
        ConnectionKind::Mssql => {
            let Some(ServerConfig::Mssql(config)) = config else {
                return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into());
            };
            let mut config = config.clone();
            if let Some(database) = database.filter(|value| !value.is_empty()) {
                config.database = Some(database.to_string());
            }
            MssqlSession::connect(config)
                .map(|session| Box::new(session) as Box<dyn Session>)
                .map_err(|error| format!("无法连接 {}：{error}", profile.name))
        }
    }
}

fn execute_import(
    request: &ImportRequest,
    reporter: &ImportReporter,
) -> Result<ImportOutcome, String> {
    let target = open_import_session(
        &request.target_profile,
        request.target_config.as_ref(),
        request.target_database.as_deref(),
    )?;
    let target_kind = import_kind(request.target_profile.kind);
    let options = ImportOptions {
        on_exists: request.on_exists,
    };
    let target_database = request.target_database.as_deref();
    match request.source_kind {
        ImportSourceKind::SqlScript => {
            let mut outcome = ImportOutcome::default();
            for path in &request.file_paths {
                let script = std::fs::read_to_string(path)
                    .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
                let part = import_sql_script(
                    target.as_ref(),
                    target_kind,
                    target_database,
                    &script,
                    reporter,
                )
                .map_err(|error| format!("{}：{error}", path.display()))?;
                outcome.merge(part);
            }
            Ok(outcome)
        }
        ImportSourceKind::Csv | ImportSourceKind::Json | ImportSourceKind::Xlsx => {
            let mut outcome = ImportOutcome::default();
            let multiple = request.file_paths.len() > 1;
            for path in &request.file_paths {
                let bytes = std::fs::read(path)
                    .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
                let data = match request.source_kind {
                    ImportSourceKind::Csv => parse_csv(&bytes, request.empty_as_null),
                    ImportSourceKind::Json => parse_json(&bytes),
                    ImportSourceKind::Xlsx => parse_xlsx(&bytes),
                    _ => unreachable!(),
                }
                .map_err(|error| format!("{}：{error}", path.display()))?;
                let table_name = if multiple || request.table_name.trim().is_empty() {
                    default_file_table_name(path)
                } else {
                    request.table_name.trim().to_string()
                };
                let existing = if request.mode == ImportTargetMode::AppendExisting {
                    let table = request
                        .existing_targets
                        .as_ref()
                        .and_then(|targets| {
                            targets
                                .iter()
                                .find(|table| table.name.eq_ignore_ascii_case(&table_name))
                        })
                        .ok_or_else(|| format!("目标表不存在：{table_name}"))?;
                    Some(table)
                } else {
                    None
                };
                let imported = import_table_data(
                    target.as_ref(),
                    target_kind,
                    target_database,
                    request.target_schema.as_deref(),
                    &table_name,
                    &data,
                    existing,
                    &options,
                    reporter,
                )
                .map_err(|error| format!("{}：{error}", path.display()))?;
                outcome.rows += imported.rows;
                outcome.tables.push(imported);
            }
            Ok(outcome)
        }
        ImportSourceKind::Database => {
            let source_profile = request
                .source_profile
                .as_ref()
                .ok_or_else(|| "请选择源连接".to_string())?;
            let source_kind = request
                .source_kind_db
                .ok_or_else(|| "无法确定源数据库类型".to_string())?;
            let source = open_import_session(
                source_profile,
                request.source_config.as_ref(),
                request.source_database.as_deref(),
            )?;
            import_database_tables(
                source.as_ref(),
                source_kind,
                &request.source_tables,
                target.as_ref(),
                target_kind,
                target_database,
                request.target_schema.as_deref(),
                request.existing_targets.as_deref(),
                &options,
                reporter,
            )
        }
    }
}

impl DbCraftApp {
    pub(super) fn open_import_dialog(
        &mut self,
        connection_id: u64,
        database: Option<String>,
    ) {
        if self.import_job.is_some() {
            self.status = "已有导入任务在进行".into();
            return;
        }
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let metadata = self.metadata.get(&connection_id);
        let target_database = if profile.kind == ConnectionKind::Sqlite {
            None
        } else {
            database
                .or_else(|| profile.database.clone())
                .or_else(|| metadata.and_then(|metadata| metadata.current_database.clone()))
                .filter(|value| !value.trim().is_empty())
        };
        let target_schema = if profile.kind == ConnectionKind::Mssql {
            metadata
                .and_then(|metadata| metadata.current_schema.clone())
                .unwrap_or_else(|| "dbo".into())
        } else {
            String::new()
        };
        self.import_dialog = Some(ImportDraft {
            target_connection_id: connection_id,
            target_database,
            target_schema,
            source_kind: ImportSourceKind::SqlScript,
            file_paths: Vec::new(),
            source_connection_id: None,
            source_database: None,
            source_tables: Vec::new(),
            mode: ImportTargetMode::CreateNew,
            on_exists: OnTableExists::Fail,
            table_name: String::new(),
            empty_as_null: true,
            error: None,
        });
    }

    fn import_database_options(&self, connection_id: u64) -> Vec<String> {
        let Some(profile) = self.connections.get(connection_id) else {
            return Vec::new();
        };
        if profile.kind == ConnectionKind::Sqlite {
            return Vec::new();
        }
        let metadata = self.metadata.get(&connection_id);
        let mut options: Vec<String> = metadata
            .map(|metadata| {
                if metadata.database_infos.is_empty() {
                    metadata.databases.clone()
                } else {
                    metadata
                        .database_infos
                        .iter()
                        .filter(|info| info.accessible)
                        .map(|info| info.name.clone())
                        .collect()
                }
            })
            .unwrap_or_default();
        if options.is_empty()
            && let Some(database) = &profile.database
            && !database.trim().is_empty()
        {
            options.push(database.clone());
        }
        options.sort_by_key(|name| name.to_ascii_lowercase());
        options.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        options
    }

    fn import_default_source_database(
        &self,
        connection_id: u64,
        kind: ConnectionKind,
    ) -> Option<String> {
        if kind == ConnectionKind::Sqlite {
            return None;
        }
        self.import_database_options(connection_id)
            .into_iter()
            .next()
    }

    fn import_source_table_names(
        &self,
        connection_id: u64,
        database: Option<&str>,
    ) -> Vec<String> {
        let Some(profile) = self.connections.get(connection_id) else {
            return Vec::new();
        };
        let Some(metadata) = self.metadata.get(&connection_id) else {
            return Vec::new();
        };
        let mut names: Vec<String> = metadata
            .tables
            .iter()
            .filter(|table| match profile.kind {
                ConnectionKind::Sqlite => true,
                _ => match database {
                    Some(database) => table
                        .database
                        .as_deref()
                        .is_some_and(|item| item.eq_ignore_ascii_case(database)),
                    None => false,
                },
            })
            .map(|table| table.name.clone())
            .collect();
        names.sort_by_key(|name| name.to_ascii_lowercase());
        names.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        names
    }

    fn import_target_table_names(
        &self,
        connection_id: u64,
        kind: ConnectionKind,
        database: Option<&str>,
        schema: Option<&str>,
    ) -> Vec<String> {
        let Some(metadata) = self.metadata.get(&connection_id) else {
            return Vec::new();
        };
        let mut names: Vec<String> = metadata
            .tables
            .iter()
            .filter(|table| {
                find_meta_table(metadata, kind, database, schema, &table.name)
                    .is_some_and(|found| found.name.eq_ignore_ascii_case(&table.name))
            })
            .map(|table| table.name.clone())
            .collect();
        names.sort_by_key(|name| name.to_ascii_lowercase());
        names.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        names
    }

    fn build_import_request(&self, draft: &ImportDraft) -> Result<ImportRequest, String> {
        let target_profile = self
            .connections
            .get(draft.target_connection_id)
            .cloned()
            .ok_or_else(|| "目标连接不存在".to_string())?;
        if target_profile.read_only {
            return Err("当前为只读连接：只允许查询与查看，已阻止导入。".into());
        }
        let target_kind = target_profile.kind;
        let target_database = match target_kind {
            ConnectionKind::Sqlite => None,
            _ => Some(
                draft
                    .target_database
                    .clone()
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| "请选择目标数据库".to_string())?,
            ),
        };
        let target_schema = if target_kind == ConnectionKind::Mssql {
            let schema = draft.target_schema.trim();
            Some(if schema.is_empty() {
                "dbo".to_string()
            } else {
                schema.to_string()
            })
        } else {
            None
        };
        let target_config = match target_kind {
            ConnectionKind::Sqlite => None,
            ConnectionKind::Mysql => match self.server_configs.get(&draft.target_connection_id) {
                Some(config @ ServerConfig::Mysql(_)) => Some(config.clone()),
                _ => return Err("该 MySQL 连接缺少密码，请重新编辑连接".into()),
            },
            ConnectionKind::Mssql => match self.server_configs.get(&draft.target_connection_id) {
                Some(config @ ServerConfig::Mssql(_)) => Some(config.clone()),
                _ => return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into()),
            },
        };

        let mut source_profile = None;
        let mut source_config = None;
        let mut source_database = None;
        let mut source_kind_db = None;
        let mut source_tables = Vec::new();
        let mut existing_targets = None;
        let mut table_name = String::new();

        match draft.source_kind {
            ImportSourceKind::SqlScript => {
                if draft.file_paths.is_empty() {
                    return Err("请选择至少一个 SQL 脚本文件".into());
                }
                for path in &draft.file_paths {
                    if !path.is_file() {
                        return Err(format!("文件不存在：{}", path.display()));
                    }
                }
            }
            ImportSourceKind::Csv | ImportSourceKind::Json | ImportSourceKind::Xlsx => {
                if draft.file_paths.is_empty() {
                    return Err("请选择至少一个数据文件".into());
                }
                for path in &draft.file_paths {
                    if !path.is_file() {
                        return Err(format!("文件不存在：{}", path.display()));
                    }
                }
                if draft.mode == ImportTargetMode::AppendExisting {
                    if draft.file_paths.len() > 1 {
                        return Err("追加到已有表仅支持单个文件".into());
                    }
                    let path = &draft.file_paths[0];
                    let resolved = if draft.table_name.trim().is_empty() {
                        default_file_table_name(path)
                    } else {
                        draft.table_name.trim().to_string()
                    };
                    if resolved.is_empty() {
                        return Err("目标表名不能为空".into());
                    }
                    let metadata = self
                        .metadata
                        .get(&draft.target_connection_id)
                        .ok_or_else(|| "目标表元数据未加载，请先刷新目标连接的对象树".to_string())?;
                    let found = find_meta_table(
                        metadata,
                        target_kind,
                        target_database.as_deref(),
                        target_schema.as_deref(),
                        &resolved,
                    )
                    .ok_or_else(|| format!("目标表不存在：{resolved}"))?;
                    existing_targets = Some(vec![import_table_from_meta(found)]);
                    table_name = resolved;
                } else if draft.file_paths.len() == 1 {
                    table_name = if draft.table_name.trim().is_empty() {
                        default_file_table_name(&draft.file_paths[0])
                    } else {
                        draft.table_name.trim().to_string()
                    };
                }
            }
            ImportSourceKind::Database => {
                let source_id = draft
                    .source_connection_id
                    .ok_or_else(|| "请选择源连接".to_string())?;
                let profile = self
                    .connections
                    .get(source_id)
                    .cloned()
                    .ok_or_else(|| "源连接不存在".to_string())?;
                if draft.source_tables.is_empty() {
                    return Err("请选择至少一个源表".into());
                }
                let database = if profile.kind == ConnectionKind::Sqlite {
                    None
                } else {
                    Some(
                        draft
                            .source_database
                            .clone()
                            .filter(|value| !value.trim().is_empty())
                            .ok_or_else(|| "请选择源数据库".to_string())?,
                    )
                };
                if source_id == draft.target_connection_id {
                    if profile.kind == ConnectionKind::Sqlite {
                        return Err("源连接与目标连接不能是同一个 SQLite 连接".into());
                    }
                    if database.as_deref().is_some_and(|source| {
                        target_database
                            .as_deref()
                            .is_some_and(|target| source.eq_ignore_ascii_case(target))
                    }) {
                        return Err("源数据库与目标数据库不能相同".into());
                    }
                }
                let config = match profile.kind {
                    ConnectionKind::Sqlite => None,
                    ConnectionKind::Mysql => match self.server_configs.get(&source_id) {
                        Some(config @ ServerConfig::Mysql(_)) => Some(config.clone()),
                        _ => return Err("源 MySQL 连接缺少密码，请重新编辑连接".into()),
                    },
                    ConnectionKind::Mssql => match self.server_configs.get(&source_id) {
                        Some(config @ ServerConfig::Mssql(_)) => Some(config.clone()),
                        _ => return Err("源 MSSQL 连接缺少密码，请重新编辑连接".into()),
                    },
                };
                let source_metadata = self
                    .metadata
                    .get(&source_id)
                    .ok_or_else(|| "源连接元数据未加载，请先展开源连接的对象树".to_string())?;
                for name in &draft.source_tables {
                    let found = find_meta_table(
                        source_metadata,
                        profile.kind,
                        database.as_deref(),
                        None,
                        name,
                    )
                    .ok_or_else(|| format!("源表不存在或未加载：{name}"))?;
                    source_tables.push(import_table_from_meta(found));
                }
                if draft.mode == ImportTargetMode::AppendExisting {
                    let target_metadata = self
                        .metadata
                        .get(&draft.target_connection_id)
                        .ok_or_else(|| {
                            "目标表元数据未加载，请先刷新目标连接的对象树".to_string()
                        })?;
                    let mut targets = Vec::with_capacity(source_tables.len());
                    for source_table in &source_tables {
                        let found = find_meta_table(
                            target_metadata,
                            target_kind,
                            target_database.as_deref(),
                            target_schema.as_deref(),
                            &source_table.name,
                        )
                        .ok_or_else(|| format!("目标表不存在：{}", source_table.name))?;
                        targets.push(import_table_from_meta(found));
                    }
                    existing_targets = Some(targets);
                }
                source_kind_db = Some(import_kind(profile.kind));
                source_database = database;
                source_config = config;
                source_profile = Some(profile);
            }
        }

        Ok(ImportRequest {
            target_connection_id: draft.target_connection_id,
            target_profile,
            target_config,
            target_database,
            target_schema,
            source_kind: draft.source_kind,
            file_paths: draft.file_paths.clone(),
            table_name,
            empty_as_null: draft.empty_as_null,
            mode: draft.mode,
            on_exists: draft.on_exists,
            source_profile,
            source_config,
            source_database,
            source_kind_db,
            source_tables,
            existing_targets,
        })
    }

    fn start_import(&mut self, mut draft: ImportDraft) {
        if self.import_job.is_some() {
            draft.error = Some("已有导入任务在进行".into());
            self.import_dialog = Some(draft);
            return;
        }
        let request = match self.build_import_request(&draft) {
            Ok(request) => request,
            Err(error) => {
                draft.error = Some(error);
                self.import_dialog = Some(draft);
                return;
            }
        };
        let reporter = Arc::new(ImportReporter::new());
        let worker_reporter = reporter.clone();
        let (sender, receiver) = mpsc::channel();
        let ctx = self.ctx.clone();
        let target_connection_id = request.target_connection_id;
        let target_database = request.target_database.clone();
        thread::spawn(move || {
            let outcome = execute_import(&request, &worker_reporter);
            let _ = sender.send(outcome);
            ctx.request_repaint();
        });
        self.import_job = Some(ImportJob {
            receiver,
            reporter,
            target_connection_id,
            target_database,
        });
        self.import_dialog = None;
        self.status = "正在导入…".into();
    }

    pub(super) fn poll_import(&mut self) {
        let Some(job) = self.import_job.as_ref() else {
            return;
        };
        let outcome = job.receiver.try_recv();
        let target_connection_id = job.target_connection_id;
        let target_database = job.target_database.clone();
        match outcome {
            Ok(Ok(outcome)) => {
                self.import_job = None;
                self.refresh_metadata(target_connection_id);
                let skipped = outcome
                    .tables
                    .iter()
                    .filter(|table| table.skipped)
                    .count();
                let mut message = if outcome.tables.is_empty() {
                    format!("导入完成：{} 条语句，{} 行", outcome.statements, outcome.rows)
                } else {
                    format!("导入完成：{} 个表，{} 行", outcome.tables.len(), outcome.rows)
                };
                if skipped > 0 {
                    message.push_str(&format!("（跳过 {skipped} 个表）"));
                }
                if let Some(database) = target_database {
                    message.push_str(&format!(" · {database}"));
                }
                self.status = message;
            }
            Ok(Err(error)) => {
                self.import_job = None;
                self.status = if error.contains("已取消") {
                    "已取消导入".into()
                } else {
                    format!("导入失败：{error}")
                };
            }
            Err(mpsc::TryRecvError::Empty) => {
                let progress = job.reporter.progress();
                if progress.total > 0 || !progress.current.is_empty() || progress.rows > 0 {
                    self.status = format!(
                        "正在导入 {}（{}/{} 个对象）· {} 行",
                        if progress.current.is_empty() {
                            "准备导入"
                        } else {
                            progress.current.as_str()
                        },
                        progress.done.min(progress.total),
                        progress.total,
                        progress.rows
                    );
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.import_job = None;
                self.status = "导入线程已退出".into();
            }
        }
    }

    pub(super) fn show_import_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.import_dialog.take() else {
            return;
        };
        let tokens = Tokens::of(ctx);
        let target_profile = self.connections.get(draft.target_connection_id).cloned();
        let target_kind = target_profile
            .as_ref()
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let connection_name = target_profile
            .as_ref()
            .map(|profile| profile.name.clone())
            .unwrap_or_default();
        let subtitle = match (&draft.target_database, target_kind) {
            (Some(database), kind) if kind != ConnectionKind::Sqlite => {
                format!("{connection_name} · {database}")
            }
            _ => connection_name.clone(),
        };
        let mut target_databases = self.import_database_options(draft.target_connection_id);
        if let Some(selected) = draft.target_database.clone()
            && !target_databases
                .iter()
                .any(|database| database.eq_ignore_ascii_case(&selected))
        {
            target_databases.push(selected);
        }
        let source_connections: Vec<(u64, String, ConnectionKind, Option<String>)> = self
            .connections
            .list()
            .iter()
            .map(|profile| {
                (
                    profile.id,
                    profile.name.clone(),
                    profile.kind,
                    self.import_default_source_database(profile.id, profile.kind),
                )
            })
            .collect();
        let source_databases: Vec<String> = draft
            .source_connection_id
            .map(|id| self.import_database_options(id))
            .unwrap_or_default();
        let source_table_names = draft
            .source_connection_id
            .map(|id| self.import_source_table_names(id, draft.source_database.as_deref()))
            .unwrap_or_default();
        let target_table_names = self.import_target_table_names(
            draft.target_connection_id,
            target_kind,
            draft.target_database.as_deref(),
            if draft.target_schema.trim().is_empty() {
                Some("dbo")
            } else {
                Some(draft.target_schema.trim())
            },
        );

        let mut close = false;
        let mut start = false;
        let mut pick_files = false;
        let previous_source_connection = draft.source_connection_id;
        let previous_source_database = draft.source_database.clone();

        let response = egui::Modal::new(egui::Id::unique("database-import-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(820.0);
                modal_header(ui, "导入数据", &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    modal_field_label(ui, "目标", &tokens);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}",
                                connection_name,
                                target_kind.label()
                            ))
                            .strong(),
                        );
                        if target_kind == ConnectionKind::Sqlite
                            && let Some(profile) = &target_profile
                        {
                            ui.label(
                                egui::RichText::new(&profile.target)
                                    .weak()
                                    .size(11.0),
                            );
                        }
                    });
                    if target_kind != ConnectionKind::Sqlite {
                        ui.horizontal(|ui| {
                            ui.label("目标数据库");
                            egui::ComboBox::from_id_salt("import-target-database")
                                .selected_text(
                                    draft
                                        .target_database
                                        .clone()
                                        .unwrap_or_else(|| "选择数据库".into()),
                                )
                                .show_ui(ui, |ui| {
                                    for database in &target_databases {
                                        ui.selectable_value(
                                            &mut draft.target_database,
                                            Some(database.clone()),
                                            database,
                                        );
                                    }
                                });
                            if target_kind == ConnectionKind::Mssql {
                                ui.label("Schema");
                                ui.add(
                                    egui::TextEdit::singleline(&mut draft.target_schema)
                                        .desired_width(140.0)
                                        .hint_text("dbo"),
                                );
                            }
                        });
                    }
                    ui.add_space(10.0);

                    modal_field_label(ui, "导入格式", &tokens);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for (kind, label, hint) in [
                            (ImportSourceKind::SqlScript, "SQL 脚本", "导出格式"),
                            (ImportSourceKind::Csv, "CSV", "表格"),
                            (ImportSourceKind::Json, "JSON", "对象数组"),
                            (ImportSourceKind::Xlsx, "Excel", "XLSX"),
                            (ImportSourceKind::Database, "其他数据库", "跨库复制"),
                        ] {
                            let active = draft.source_kind == kind;
                            let text = format!("{label} · {hint}");
                            if pane_button(
                                ui,
                                &text,
                                if active {
                                    PaneButtonKind::Primary
                                } else {
                                    PaneButtonKind::Default
                                },
                                true,
                                &tokens,
                            )
                            .clicked()
                            {
                                draft.source_kind = kind;
                                draft.error = None;
                            }
                        }
                    });
                    ui.add_space(10.0);

                    modal_field_label(ui, "来源", &tokens);
                    match draft.source_kind {
                        ImportSourceKind::SqlScript
                        | ImportSourceKind::Csv
                        | ImportSourceKind::Json
                        | ImportSourceKind::Xlsx => {
                            ui.horizontal(|ui| {
                                if pane_button(
                                    ui,
                                    "选择文件…",
                                    PaneButtonKind::Default,
                                    true,
                                    &tokens,
                                )
                                .clicked()
                                {
                                    pick_files = true;
                                }
                                if !draft.file_paths.is_empty()
                                    && pane_button(
                                        ui,
                                        "清空",
                                        PaneButtonKind::Default,
                                        true,
                                        &tokens,
                                    )
                                    .clicked()
                                {
                                    draft.file_paths.clear();
                                }
                            });
                            if draft.file_paths.is_empty() {
                                modal_note(
                                    ui,
                                    "尚未选择文件；SQL 脚本方言需与目标连接一致，脚本中的 USE / CREATE DATABASE 会被忽略。",
                                    &tokens,
                                );
                            } else {
                                egui::Frame::new()
                                    .fill(tokens.surface.canvas)
                                    .stroke(egui::Stroke::new(1.0, tokens.border.default))
                                    .corner_radius(8)
                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        egui::ScrollArea::vertical()
                                            .id_salt("import-files-scroll")
                                            .max_height(110.0)
                                            .auto_shrink([false, true])
                                            .show(ui, |ui| {
                                                for path in &draft.file_paths {
                                                    ui.label(
                                                        egui::RichText::new(
                                                            path.display().to_string(),
                                                        )
                                                        .size(11.0),
                                                    );
                                                }
                                            });
                                    });
                            }
                            if draft.source_kind == ImportSourceKind::Csv {
                                ui.checkbox(
                                    &mut draft.empty_as_null,
                                    "空单元格视为 NULL（显式引号空串仍为空字符串）",
                                );
                            }
                        }
                        ImportSourceKind::Database => {
                            ui.horizontal(|ui| {
                                ui.label("源连接");
                                let selected = draft
                                    .source_connection_id
                                    .and_then(|id| {
                                        source_connections
                                            .iter()
                                            .find(|(source_id, ..)| *source_id == id)
                                            .map(|(_, name, ..)| name.clone())
                                    })
                                    .unwrap_or_else(|| "选择源连接".into());
                                egui::ComboBox::from_id_salt("import-source-connection")
                                    .selected_text(selected)
                                    .show_ui(ui, |ui| {
                                        for (id, name, _, _) in &source_connections {
                                            ui.selectable_value(
                                                &mut draft.source_connection_id,
                                                Some(*id),
                                                name,
                                            );
                                        }
                                    });
                                if draft.source_connection_id != previous_source_connection {
                                    draft.source_database = draft
                                        .source_connection_id
                                        .and_then(|id| {
                                            source_connections
                                                .iter()
                                                .find(|(source_id, ..)| *source_id == id)
                                                .and_then(|(_, _, _, default_db)| {
                                                    default_db.clone()
                                                })
                                        });
                                    draft.source_tables.clear();
                                }
                                let source_kind = draft
                                    .source_connection_id
                                    .and_then(|id| {
                                        source_connections
                                            .iter()
                                            .find(|(source_id, ..)| *source_id == id)
                                            .map(|(_, _, kind, _)| *kind)
                                    })
                                    .unwrap_or(ConnectionKind::Sqlite);
                                if source_kind != ConnectionKind::Sqlite {
                                    ui.label("源数据库");
                                    egui::ComboBox::from_id_salt("import-source-database")
                                        .selected_text(
                                            draft
                                                .source_database
                                                .clone()
                                                .unwrap_or_else(|| "选择数据库".into()),
                                        )
                                        .show_ui(ui, |ui| {
                                            for database in &source_databases {
                                                ui.selectable_value(
                                                    &mut draft.source_database,
                                                    Some(database.clone()),
                                                    database,
                                                );
                                            }
                                        });
                                    if draft.source_database != previous_source_database {
                                        draft.source_tables.clear();
                                    }
                                }
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "源表（已选 {} 个）",
                                        draft.source_tables.len()
                                    ))
                                    .size(11.0)
                                    .color(tokens.text.muted),
                                );
                                if !source_table_names.is_empty()
                                    && ui.small_button("全选").clicked()
                                {
                                    draft.source_tables = source_table_names.clone();
                                }
                                if !source_table_names.is_empty()
                                    && ui.small_button("清空").clicked()
                                {
                                    draft.source_tables.clear();
                                }
                            });
                            if draft.source_connection_id.is_none() {
                                modal_note(ui, "请选择源连接。", &tokens);
                            } else if source_table_names.is_empty() {
                                modal_note(
                                    ui,
                                    "未读取到表；请先在对象树展开该数据库或刷新源连接。",
                                    &tokens,
                                );
                            } else {
                                egui::Frame::new()
                                    .fill(tokens.surface.canvas)
                                    .stroke(egui::Stroke::new(1.0, tokens.border.default))
                                    .corner_radius(8)
                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        egui::ScrollArea::vertical()
                                            .id_salt("import-source-tables-scroll")
                                            .max_height(150.0)
                                            .auto_shrink([false, true])
                                            .show(ui, |ui| {
                                                for name in &source_table_names {
                                                    let mut checked = draft
                                                        .source_tables
                                                        .iter()
                                                        .any(|item| item == name);
                                                    if ui
                                                        .checkbox(&mut checked, name)
                                                        .changed()
                                                    {
                                                        if checked {
                                                            draft
                                                                .source_tables
                                                                .push(name.clone());
                                                        } else {
                                                            draft.source_tables.retain(
                                                                |item| item != name,
                                                            );
                                                        }
                                                    }
                                                }
                                            });
                                    });
                            }
                        }
                    }
                    ui.add_space(10.0);

                    if draft.source_kind != ImportSourceKind::SqlScript {
                        modal_field_label(ui, "导入方式", &tokens);
                        ui.horizontal(|ui| {
                            ui.radio_value(
                                &mut draft.mode,
                                ImportTargetMode::CreateNew,
                                "新建表",
                            );
                            ui.radio_value(
                                &mut draft.mode,
                                ImportTargetMode::AppendExisting,
                                "追加到已有表（按列名映射）",
                            );
                        });
                        if draft.mode == ImportTargetMode::CreateNew {
                            ui.horizontal(|ui| {
                                ui.label("同名表处理");
                                ui.radio_value(
                                    &mut draft.on_exists,
                                    OnTableExists::Fail,
                                    "报错",
                                );
                                ui.radio_value(
                                    &mut draft.on_exists,
                                    OnTableExists::Skip,
                                    "跳过",
                                );
                                ui.radio_value(
                                    &mut draft.on_exists,
                                    OnTableExists::Replace,
                                    "覆盖重建",
                                );
                            });
                        }
                        if draft.source_kind.is_file() {
                            if draft.mode == ImportTargetMode::AppendExisting {
                                ui.horizontal(|ui| {
                                    ui.label("目标表（已有表）");
                                    if target_table_names.is_empty() {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut draft.table_name)
                                                .desired_width(220.0)
                                                .hint_text("目标表名"),
                                        );
                                    } else {
                                        egui::ComboBox::from_id_salt("import-existing-table")
                                            .selected_text(if draft.table_name.is_empty() {
                                                "选择目标表".into()
                                            } else {
                                                draft.table_name.clone()
                                            })
                                            .show_ui(ui, |ui| {
                                                for name in &target_table_names {
                                                    ui.selectable_value(
                                                        &mut draft.table_name,
                                                        name.clone(),
                                                        name,
                                                    );
                                                }
                                            });
                                    }
                                });
                            } else if draft.file_paths.len() <= 1 {
                                ui.horizontal(|ui| {
                                    ui.label("目标表名");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut draft.table_name)
                                            .desired_width(220.0)
                                            .hint_text("留空使用文件名"),
                                    );
                                });
                            } else {
                                modal_note(
                                    ui,
                                    "已选择多个文件：将按各自文件名（不含扩展名）分别新建表。",
                                    &tokens,
                                );
                            }
                        }
                        if draft.mode == ImportTargetMode::AppendExisting {
                            modal_note(
                                ui,
                                "追加时按列名（不区分大小写）映射；多余的源列忽略，缺少的非空无默认列会报错。",
                                &tokens,
                            );
                        } else if draft.on_exists == OnTableExists::Replace {
                            modal_note(
                                ui,
                                "覆盖重建会先删除同名表再建表写入，原表数据不可恢复。",
                                &tokens,
                            );
                        }
                    } else {
                        modal_note(
                            ui,
                            "SQL 脚本按导出格式逐条执行；脚本内表已存在时会报错，跨库迁移请选择「其他数据库」。",
                            &tokens,
                        );
                    }

                    if let Some(error) = &draft.error {
                        ui.add_space(8.0);
                        modal_error(ui, error, &tokens);
                    }
                    ui.add_space(6.0);
                    modal_note(
                        ui,
                        "导入在后台线程执行，可在状态栏查看进度或取消；失败时事务回滚。",
                        &tokens,
                    );
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "开始导入",
                        PaneButtonKind::Primary,
                        true,
                        &tokens,
                    )
                    .clicked()
                    {
                        start = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }

        if pick_files {
            let mut dialog = rfd::FileDialog::new().set_title("选择导入文件");
            dialog = match draft.source_kind {
                ImportSourceKind::SqlScript => dialog.add_filter("SQL 文件", &["sql"]),
                ImportSourceKind::Csv => dialog.add_filter("CSV", &["csv"]),
                ImportSourceKind::Json => dialog.add_filter("JSON", &["json"]),
                ImportSourceKind::Xlsx => dialog.add_filter("Excel", &["xlsx"]),
                ImportSourceKind::Database => dialog,
            };
            if let Some(paths) = dialog.pick_files() {
                draft.file_paths = paths;
                draft.error = None;
                if draft.file_paths.len() == 1 && draft.table_name.trim().is_empty() {
                    draft.table_name = default_file_table_name(&draft.file_paths[0]);
                }
            }
            self.import_dialog = Some(draft);
            return;
        }
        if start {
            self.start_import(draft);
        } else if !close {
            self.import_dialog = Some(draft);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::{ColumnMeta, Metadata, TableMeta};
    use std::sync::mpsc;
    use std::time::Duration;

    fn test_app() -> (DbCraftApp, egui::Context, PathBuf) {
        static NEXT_DIR: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let unique = NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let data_dir = std::env::temp_dir().join(format!(
            "dbcraft-import-test-{}-{nanos}-{unique}",
            std::process::id()
        ));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = DbCraftApp::new_in(&cc, data_dir.clone());
        (app, ctx, data_dir)
    }

    fn modal_frame(
        ctx: &egui::Context,
        app: &mut DbCraftApp,
        time: &mut f64,
    ) -> egui::FullOutput {
        *time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 760.0),
            )),
            time: Some(*time),
            events: Vec::new(),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| app.show_import_window(ui.ctx()));
        output.textures_delta.clear();
        output
    }

    fn output_texts(output: &egui::FullOutput) -> Vec<String> {
        fn visit(shape: &egui::Shape, texts: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => texts.push(text.galley.text().to_string()),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        visit(shape, texts);
                    }
                }
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            visit(&clipped.shape, &mut texts);
        }
        texts
    }

    fn request_error(app: &DbCraftApp, draft: &ImportDraft) -> String {
        match app.build_import_request(draft) {
            Ok(_) => panic!("expected import validation error"),
            Err(error) => error,
        }
    }

    fn cleanup(app: DbCraftApp, ctx: egui::Context, data_dir: PathBuf) {
        drop(app);
        drop(ctx);
        let _ = std::fs::remove_dir_all(data_dir);
    }

    #[test]
    fn ui_02_opens_import_dialog_with_target_context() {
        let (mut app, ctx, data_dir) = test_app();
        let mysql_id = app
            .connections
            .add("mysql-target", ConnectionKind::Mysql, "127.0.0.1:3306");
        app.open_import_dialog(mysql_id, Some("sales".into()));
        let draft = app.import_dialog.as_ref().expect("dialog draft");
        assert_eq!(draft.target_connection_id, mysql_id);
        assert_eq!(draft.target_database.as_deref(), Some("sales"));
        assert_eq!(draft.source_kind, ImportSourceKind::SqlScript);
        assert_eq!(draft.mode, ImportTargetMode::CreateNew);
        assert_eq!(draft.on_exists, OnTableExists::Fail);
        assert!(draft.empty_as_null);
        assert!(draft.table_name.is_empty());

        let sqlite_path = data_dir.join("target.db");
        let sqlite_id = app.connections.add(
            "sqlite-target",
            ConnectionKind::Sqlite,
            sqlite_path.to_string_lossy().to_string(),
        );
        app.handle_tree_action(
            &ctx,
            TreeAction::ImportDatabase(sqlite_id, Some("ignored".into())),
        );
        let draft = app.import_dialog.as_ref().expect("dialog draft");
        assert_eq!(draft.target_connection_id, sqlite_id);
        assert!(draft.target_database.is_none());

        cleanup(app, ctx, data_dir);
    }

    #[test]
    fn ui_03_renders_import_dialog_controls() {
        let (mut app, ctx, data_dir) = test_app();
        let target = data_dir.join("target.db");
        let id = app.connections.add(
            "target-db",
            ConnectionKind::Sqlite,
            target.to_string_lossy().to_string(),
        );
        app.open_import_dialog(id, None);
        let mut time = 0.0;
        let mut texts = Vec::new();
        for _ in 0..2 {
            texts = output_texts(&modal_frame(&ctx, &mut app, &mut time));
        }
        for expected in [
            "导入数据",
            "SQL 脚本 · 导出格式",
            "CSV · 表格",
            "JSON · 对象数组",
            "Excel · XLSX",
            "其他数据库 · 跨库复制",
            "开始导入",
            "取消",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing dialog text {expected}: {texts:?}"
            );
        }
        assert!(app.import_dialog.is_some());
        cleanup(app, ctx, data_dir);
    }

    #[test]
    fn ui_04_validates_import_draft_before_starting() {
        let (mut app, ctx, data_dir) = test_app();
        let target = data_dir.join("target.db");
        SqliteSession::open(&target).unwrap();
        let target_id = app.connections.add(
            "target-db",
            ConnectionKind::Sqlite,
            target.to_string_lossy().to_string(),
        );
        app.open_import_dialog(target_id, None);
        let mut draft = app.import_dialog.take().unwrap();

        draft.source_kind = ImportSourceKind::Csv;
        draft.file_paths.clear();
        let error = request_error(&app, &draft);
        assert!(error.contains("请选择至少一个数据文件"), "{error}");

        draft.source_kind = ImportSourceKind::SqlScript;
        let error = request_error(&app, &draft);
        assert!(error.contains("请选择至少一个 SQL 脚本文件"), "{error}");

        draft.file_paths = vec![data_dir.join("missing.sql")];
        let error = request_error(&app, &draft);
        assert!(error.contains("文件不存在"), "{error}");

        draft.source_kind = ImportSourceKind::Database;
        draft.file_paths.clear();
        let error = request_error(&app, &draft);
        assert!(error.contains("请选择源连接"), "{error}");

        draft.source_connection_id = Some(target_id);
        draft.source_tables = vec!["demo".into()];
        let error = request_error(&app, &draft);
        assert!(error.contains("同一个 SQLite"), "{error}");

        // Same MySQL connection + same database is rejected.
        let mysql_id = app
            .connections
            .add("mysql-db", ConnectionKind::Mysql, "127.0.0.1:3306");
        app.server_configs.insert(
            mysql_id,
            ServerConfig::Mysql(MysqlConfig {
                host: "127.0.0.1".into(),
                port: 3306,
                user: "root".into(),
                password: String::new(),
                database: Some("sales".into()),
                tls: false,
            }),
        );
        app.open_import_dialog(mysql_id, Some("sales".into()));
        let mut mysql_draft = app.import_dialog.take().unwrap();
        mysql_draft.source_kind = ImportSourceKind::Database;
        mysql_draft.source_connection_id = Some(mysql_id);
        mysql_draft.source_database = Some("sales".into());
        mysql_draft.source_tables = vec!["orders".into()];
        let error = request_error(&app, &mysql_draft);
        assert!(error.contains("源数据库与目标数据库不能相同"), "{error}");

        // Read-only target is blocked.
        let read_only_id = app.connections.add(
            "ro-db",
            ConnectionKind::Sqlite,
            data_dir.join("ro.db").to_string_lossy().to_string(),
        );
        if let Some(profile) = app.connections.get_mut(read_only_id) {
            profile.read_only = true;
        }
        app.open_import_dialog(read_only_id, None);
        let ro_draft = app.import_dialog.take().unwrap();
        let error = request_error(&app, &ro_draft);
        assert!(error.contains("只读"), "{error}");

        // Invalid draft keeps the dialog open with an inline error.
        draft.source_kind = ImportSourceKind::Csv;
        draft.file_paths.clear();
        draft.error = None;
        app.start_import(draft);
        assert!(app.import_job.is_none());
        let draft = app.import_dialog.as_ref().expect("dialog stays open");
        assert!(
            draft
                .error
                .as_deref()
                .is_some_and(|error| error.contains("请选择至少一个数据文件")),
            "{:?}",
            draft.error
        );

        cleanup(app, ctx, data_dir);
    }

    #[test]
    fn ui_05_imports_csv_through_background_job_and_refreshes_metadata() {
        let (mut app, ctx, data_dir) = test_app();
        let target = data_dir.join("target.db");
        SqliteSession::open(&target).unwrap();
        let csv = data_dir.join("people.csv");
        std::fs::write(&csv, "id,name\n1,Alice\n2,中文\n").unwrap();
        let target_id = app.connections.add(
            "target-db",
            ConnectionKind::Sqlite,
            target.to_string_lossy().to_string(),
        );
        app.open_import_dialog(target_id, None);
        let mut draft = app.import_dialog.take().unwrap();
        draft.source_kind = ImportSourceKind::Csv;
        draft.file_paths = vec![csv];
        draft.table_name = "imported".into();
        app.start_import(draft);
        assert!(app.import_job.is_some(), "background import should start");

        for _ in 0..500 {
            app.poll_import();
            if app.import_job.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.import_job.is_none(), "import job should finish");
        assert!(app.status.contains("导入完成"), "{}", app.status);
        assert!(
            app.metadata.get(&target_id).is_some_and(|metadata| {
                metadata.tables.iter().any(|table| table.name == "imported")
            }),
            "metadata should be refreshed after import"
        );

        let session = SqliteSession::open(&target).unwrap();
        let rows = session
            .execute("SELECT id, name FROM imported ORDER BY id", 10)
            .unwrap();
        assert_eq!(rows.rows.len(), 2);
        assert_eq!(rows.rows[0][1], dbcraft_core::DbValue::Text("Alice".into()));
        assert_eq!(rows.rows[1][1], dbcraft_core::DbValue::Text("中文".into()));
        drop(session);
        cleanup(app, ctx, data_dir);
    }

    #[test]
    fn ui_06_poll_import_reports_progress_cancel_and_disconnect() {
        let (mut app, ctx, data_dir) = test_app();
        let target_id = app
            .connections
            .add("target-db", ConnectionKind::Sqlite, "unused.db");
        let (sender, receiver) = mpsc::channel();
        let reporter = Arc::new(ImportReporter::new());
        reporter.add_total(2);
        reporter.object("users");
        reporter.add_rows(5);
        app.import_job = Some(ImportJob {
            receiver,
            reporter,
            target_connection_id: target_id,
            target_database: None,
        });
        app.poll_import();
        assert_eq!(
            app.status,
            "正在导入 users（1/2 个对象）· 5 行"
        );

        sender.send(Err("导入已取消".into())).unwrap();
        app.poll_import();
        assert!(app.import_job.is_none());
        assert_eq!(app.status, "已取消导入");

        let (sender, receiver) = mpsc::channel::<Result<ImportOutcome, String>>();
        app.import_job = Some(ImportJob {
            receiver,
            reporter: Arc::new(ImportReporter::new()),
            target_connection_id: target_id,
            target_database: None,
        });
        drop(sender);
        app.poll_import();
        assert!(app.import_job.is_none());
        assert_eq!(app.status, "导入线程已退出");

        cleanup(app, ctx, data_dir);
    }

    #[test]
    fn ui_07_converts_table_metadata_for_import() {
        let table = TableMeta {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
            comment: None,
            columns: vec![
                ColumnMeta {
                    name: "id".into(),
                    data_type: "int".into(),
                    primary_key: true,
                    not_null: true,
                    auto_increment: true,
                    default_value: None,
                    computed: None,
                    comment: None,
                    collation: None,
                    persisted: false,
                },
                ColumnMeta {
                    name: "name".into(),
                    data_type: "nvarchar(50)".into(),
                    primary_key: false,
                    not_null: false,
                    auto_increment: false,
                    default_value: None,
                    computed: None,
                    comment: None,
                    collation: None,
                    persisted: false,
                },
                ColumnMeta {
                    name: "total".into(),
                    data_type: "int".into(),
                    primary_key: false,
                    not_null: false,
                    auto_increment: false,
                    default_value: None,
                    computed: Some("price * qty".into()),
                    comment: None,
                    collation: None,
                    persisted: false,
                },
                ColumnMeta {
                    name: "created_at".into(),
                    data_type: "datetime2".into(),
                    primary_key: false,
                    not_null: false,
                    auto_increment: false,
                    default_value: Some("sysdatetime()".into()),
                    computed: None,
                    comment: None,
                    collation: None,
                    persisted: false,
                },
            ],
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            check_constraints: Vec::new(),
            triggers: Vec::new(),
            partitions: Vec::new(),
        };
        let import = import_table_from_meta(&table);
        assert_eq!(import.database.as_deref(), Some("app"));
        assert_eq!(import.schema.as_deref(), Some("dbo"));
        assert_eq!(import.name, "users");
        assert_eq!(import.primary_key, vec!["id"]);
        assert_eq!(import.columns.len(), 4);
        assert!(!import.columns[0].nullable);
        assert_eq!(import.columns[0].data_type, "int");
        assert!(import.columns[0].auto_increment);
        assert!(import.columns[1].nullable);
        assert!(import.columns[2].computed);
        assert!(import.columns[3].has_default);

        let metadata = Metadata {
            tables: vec![table],
            ..Metadata::default()
        };
        assert!(find_meta_table(&metadata, ConnectionKind::Mssql, Some("app"), Some("dbo"), "users").is_some());
        assert!(find_meta_table(&metadata, ConnectionKind::Mssql, Some("app"), Some("sales"), "users").is_none());
        assert!(find_meta_table(&metadata, ConnectionKind::Mssql, Some("other"), Some("dbo"), "users").is_none());
    }
}
