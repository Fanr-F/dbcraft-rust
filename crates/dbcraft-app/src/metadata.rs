use std::collections::HashMap;

use dbcraft_core::{DbValue, Session, SqliteSession};
use dbcraft_sql::{
    Catalog, ColumnInfo, CompletionObjectKind, SystemObjectInfo, TableInfo,
};

const MYSQL_SYSTEM_SCHEMAS: &str = "'information_schema','mysql','performance_schema','sys'";

fn schema_filter(column: &str, include_system: bool) -> String {
    if include_system {
        "1 = 1".to_string()
    } else {
        format!("{column} NOT IN ({MYSQL_SYSTEM_SCHEMAS})")
    }
}

fn mysql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

fn format_mysql_account(user: &str, host: &str) -> String {
    format!(
        "'{}'@'{}'",
        user.replace('\'', "''"),
        host.replace('\'', "''")
    )
}

fn scalar_text(session: &dyn Session, sql: &str) -> Option<String> {
    session.execute(sql, 1).ok().and_then(|result| {
        result.rows.first().and_then(|row| match row.first() {
            Some(DbValue::Text(value)) if !value.is_empty() => Some(value.clone()),
            _ => None,
        })
    })
}

/// Loads system objects (catalog views, DMVs/DMFs, system stored procedures)
/// for completion from the current database's `sys.all_objects`.
fn load_mssql_system_objects(session: &dyn Session) -> Vec<SystemObjectInfo> {
    let Ok(result) = session.execute(
        "SELECT s.name AS schema_name, o.name AS object_name, o.type AS object_type \
         FROM sys.all_objects o \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         WHERE o.type IN ('U', 'V', 'P', 'PC', 'X', 'IF', 'TF', 'FT') \
           AND (o.is_ms_shipped = 1 OR s.name IN ('sys', 'INFORMATION_SCHEMA')) \
         ORDER BY s.name, o.name",
        1_000_000,
    ) else {
        return Vec::new();
    };
    let mut objects = Vec::new();
    for row in result.rows {
        let (
            Some(DbValue::Text(schema)),
            Some(DbValue::Text(name)),
            Some(DbValue::Text(type_code)),
        ) = (row.first(), row.get(1), row.get(2))
        else {
            continue;
        };
        let type_code = type_code.trim();
        let kind = match type_code {
            "U" => CompletionObjectKind::Table,
            "V" => CompletionObjectKind::View,
            "IF" | "TF" | "FT" => CompletionObjectKind::TableFunction,
            "P" | "PC" | "X" => CompletionObjectKind::Procedure,
            _ => continue,
        };
        objects.push(SystemObjectInfo {
            database: None,
            schema: Some(schema.clone()),
            name: name.clone(),
            kind,
            extended: type_code == "X",
            columns: Vec::new(),
        });
    }
    objects
}

fn load_mssql_system_columns(
    session: &dyn Session,
) -> std::collections::HashMap<(String, String), Vec<ColumnInfo>> {
    let mut map: std::collections::HashMap<(String, String), Vec<ColumnInfo>> =
        std::collections::HashMap::new();
    let Ok(result) = session.execute(
        "SELECT s.name, o.name, c.name, t.name \
         FROM sys.all_objects o \
         JOIN sys.schemas s ON s.schema_id = o.schema_id \
         JOIN sys.columns c ON c.object_id = o.object_id \
         JOIN sys.types t ON c.user_type_id = t.user_type_id \
         WHERE o.type IN ('V', 'IF', 'TF', 'FT') \
           AND (o.is_ms_shipped = 1 OR s.name IN ('sys', 'INFORMATION_SCHEMA')) \
         ORDER BY s.name, o.name, c.column_id",
        1_000_000,
    ) else {
        return map;
    };
    for row in result.rows {
        let (
            Some(DbValue::Text(schema)),
            Some(DbValue::Text(table)),
            Some(DbValue::Text(column)),
            Some(DbValue::Text(data_type)),
        ) = (row.first(), row.get(1), row.get(2), row.get(3))
        else {
            continue;
        };
        map.entry((schema.to_lowercase(), table.to_lowercase()))
            .or_default()
            .push(ColumnInfo {
                name: column.clone(),
                data_type: data_type.clone(),
                primary_key: false,
            });
    }
    map
}

fn load_mysql_system_objects(session: &dyn Session) -> Vec<SystemObjectInfo> {
    let mut objects = Vec::new();
    let mut columns: std::collections::HashMap<(String, String), Vec<ColumnInfo>> =
        std::collections::HashMap::new();
    if let Ok(result) = session.execute(
        "SELECT TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, COLUMN_TYPE \
         FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
         ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION",
        1_000_000,
    ) {
        for row in result.rows {
            let (
                Some(DbValue::Text(schema)),
                Some(DbValue::Text(table)),
                Some(DbValue::Text(column)),
                Some(DbValue::Text(data_type)),
            ) = (row.first(), row.get(1), row.get(2), row.get(3))
            else {
                continue;
            };
            columns
                .entry((schema.to_lowercase(), table.to_lowercase()))
                .or_default()
                .push(ColumnInfo {
                    name: column.clone(),
                    data_type: data_type.clone(),
                    primary_key: false,
                });
        }
    }
    if let Ok(result) = session.execute(
        "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE \
         FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
         ORDER BY TABLE_SCHEMA, TABLE_NAME",
        1_000_000,
    ) {
        for row in result.rows {
            let (Some(DbValue::Text(schema)), Some(DbValue::Text(name))) =
                (row.first(), row.get(1))
            else {
                continue;
            };
            let kind = if row.get(2).is_some_and(|value| {
                matches!(value, DbValue::Text(text) if text.to_uppercase().contains("VIEW"))
            }) {
                CompletionObjectKind::View
            } else {
                CompletionObjectKind::Table
            };
            objects.push(SystemObjectInfo {
                database: Some(schema.clone()),
                schema: Some(schema.clone()),
                name: name.clone(),
                kind,
                extended: false,
                columns: columns
                    .get(&(schema.to_lowercase(), name.to_lowercase()))
                    .cloned()
                    .unwrap_or_default(),
            });
        }
    }
    objects
}

fn append_error(target: &mut Option<String>, error: String) {
    match target {
        Some(existing) => {
            existing.push('；');
            existing.push_str(&error);
        }
        None => *target = Some(error),
    }
}

/// Per-database state shown in the object tree. Mirrors the reference
/// app's `DatabaseInfo` accessibility/state/mirroring model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatabaseInfo {
    pub name: String,
    pub accessible: bool,
    /// Normalized catalog state (`ONLINE`, `RESTORING`, ...); empty for
    /// dialects without catalog state (SQLite / MySQL).
    pub state: String,
    pub read_only: bool,
    /// Mirroring role: `principal`, `mirror` or empty when not mirrored.
    pub mirror_role: String,
    /// Mirroring state: `suspended`, `disconnected`, `synchronizing`,
    /// `pending_failover`, `synchronized`, `unknown` or empty.
    pub mirror_state: String,
    pub mirror_safety_level: String,
    pub mirror_partner: String,
    pub mirror_witness: String,
    /// `unknown`, `connected`, `disconnected` or empty.
    pub mirror_witness_state: String,
    /// Availability-group details (best-effort extra beyond classic mirroring).
    pub availability_group: String,
    pub sync_state: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabaseStatusSeverity {
    Normal,
    Warning,
    Error,
    Muted,
}

impl DatabaseInfo {
    pub fn accessible(name: &str) -> Self {
        Self {
            name: name.to_string(),
            accessible: true,
            state: String::new(),
            read_only: false,
            mirror_role: String::new(),
            mirror_state: String::new(),
            mirror_safety_level: String::new(),
            mirror_partner: String::new(),
            mirror_witness: String::new(),
            mirror_witness_state: String::new(),
            availability_group: String::new(),
            sync_state: String::new(),
        }
    }

    pub fn is_online(&self) -> bool {
        self.state.is_empty() || self.state.eq_ignore_ascii_case("ONLINE")
    }

    pub fn state_label(&self) -> &'static str {
        database_state_label(&self.state)
    }

    pub fn has_mirroring(&self) -> bool {
        !self.mirror_role.is_empty() && !self.mirror_state.is_empty()
    }

    pub fn mirror_role_label(&self) -> &'static str {
        match self.mirror_role.as_str() {
            "principal" => "主体",
            "mirror" => "镜像",
            _ => "",
        }
    }

    pub fn mirror_state_label(&self) -> &'static str {
        match self.mirror_state.as_str() {
            "suspended" => "已挂起",
            "disconnected" => "已断开",
            "synchronizing" => "正在同步",
            "pending_failover" => "等待故障转移",
            "synchronized" => "已同步",
            "unknown" => "未知",
            _ => "",
        }
    }

    pub fn mirror_safety_label(&self) -> &'static str {
        match self.mirror_safety_level.as_str() {
            "off" => "高性能（异步）",
            "full" => "高安全（同步）",
            "unknown" => "未知",
            _ => "",
        }
    }

    pub fn witness_state_label(&self) -> &'static str {
        match self.mirror_witness_state.as_str() {
            "unknown" => "未知",
            "connected" => "已连接",
            "disconnected" => "已断开",
            _ => "",
        }
    }

    /// Reference `databaseStatusText`: parenthesised status after the name.
    /// Normal online databases show nothing; mirrored databases show
    /// role + (non-online state) + mirror state.
    pub fn status_text(&self) -> String {
        if self.state.is_empty() && !self.has_mirroring() {
            return String::new();
        }
        if self.has_mirroring() {
            let mut parts = Vec::new();
            let role = self.mirror_role_label();
            if !role.is_empty() {
                parts.push(role.to_string());
            }
            if !self.state.is_empty() && !self.is_online() {
                let state = self.state_label();
                if !state.is_empty() {
                    parts.push(state.to_string());
                }
            }
            let mirror = self.mirror_state_label();
            parts.push(if mirror.is_empty() {
                "未知".to_string()
            } else {
                mirror.to_string()
            });
            return parts.join("，");
        }
        if self.is_online() {
            return String::new();
        }
        let label = self.state_label();
        if label.is_empty() {
            self.state.trim().to_string()
        } else {
            label.to_string()
        }
    }

    pub fn status_severity(&self) -> DatabaseStatusSeverity {
        if self.has_mirroring() {
            return match self.mirror_state.as_str() {
                "synchronized" => DatabaseStatusSeverity::Normal,
                "synchronizing" | "pending_failover" => DatabaseStatusSeverity::Warning,
                "suspended" | "disconnected" => DatabaseStatusSeverity::Error,
                _ => DatabaseStatusSeverity::Muted,
            };
        }
        match self.state.as_str() {
            "ONLINE" => DatabaseStatusSeverity::Normal,
            "RESTORING" | "RECOVERING" | "RECOVERY_PENDING" | "COPYING"
            | "OFFLINE_SECONDARY" => DatabaseStatusSeverity::Warning,
            "SUSPECT" | "EMERGENCY" | "OFFLINE" => DatabaseStatusSeverity::Error,
            _ => DatabaseStatusSeverity::Muted,
        }
    }
}

fn database_state_label(state: &str) -> &'static str {
    match state {
        "ONLINE" => "在线",
        "RESTORING" => "恢复中",
        "RECOVERING" => "正在恢复",
        "RECOVERY_PENDING" => "恢复挂起",
        "SUSPECT" => "可疑",
        "EMERGENCY" => "紧急",
        "OFFLINE" => "离线",
        "COPYING" => "正在复制",
        "OFFLINE_SECONDARY" => "辅助副本离线",
        _ => "",
    }
}

fn normalize_mssql_state(description: &str) -> String {
    let normalized = description
        .trim()
        .replace(' ', "_")
        .to_ascii_uppercase();
    match normalized.as_str() {
        "ONLINE" | "RESTORING" | "RECOVERING" | "RECOVERY_PENDING" | "SUSPECT"
        | "EMERGENCY" | "OFFLINE" | "COPYING" | "OFFLINE_SECONDARY" => normalized,
        "" => String::new(),
        // Reference maps unknown state descriptions to offline so they can
        // never be selected/USEd accidentally.
        _ => "OFFLINE".to_string(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Metadata {
    /// MySQL databases, or MSSQL accessible databases.
    pub databases: Vec<String>,
    /// Structured per-database catalog info (including inaccessible databases
    /// so the tree can show them disabled with their state).
    pub database_infos: Vec<DatabaseInfo>,
    pub current_database: Option<String>,
    /// MSSQL current schema, used for unqualified DDL.
    pub current_schema: Option<String>,
    /// MSSQL database status labels (mirroring / availability group / read-only).
    pub database_status: HashMap<String, String>,
    pub tables: Vec<TableMeta>,
    pub views: Vec<TableMeta>,
    pub routines: Vec<RoutineMeta>,
    /// MySQL scheduled events from `information_schema.EVENTS`.
    pub events: Vec<EventMeta>,
    /// Existing MySQL accounts (`'user'@'host'`).
    pub users: Vec<String>,
    /// Existing MySQL roles.
    pub roles: Vec<String>,
    /// Existing MySQL tablespaces.
    pub tablespaces: Vec<String>,
    /// Existing MySQL foreign servers.
    pub servers: Vec<String>,
    /// Existing MySQL NDB logfile groups.
    pub logfile_groups: Vec<String>,
    /// MSSQL system catalog views, DMVs/DMFs and system procedures used by
    /// completion even when the object tree hides system objects.
    pub system_objects: Vec<SystemObjectInfo>,
    pub error: Option<String>,
    pub server_version: Option<String>,
    pub lower_case_table_names: Option<u8>,
}

#[derive(Clone, Debug)]
pub struct TableMeta {
    /// MySQL database, or MSSQL database.
    pub database: Option<String>,
    /// MSSQL schema; `None` for SQLite and MySQL.
    pub schema: Option<String>,
    pub name: String,
    pub comment: Option<String>,
    pub columns: Vec<ColumnMeta>,
    pub indexes: Vec<IndexMeta>,
    pub foreign_keys: Vec<ForeignKeyMeta>,
    pub check_constraints: Vec<CheckMeta>,
    pub triggers: Vec<TriggerMeta>,
    /// MySQL partition names for `PARTITION (...)` completion.
    pub partitions: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct IndexMeta {
    pub name: String,
    pub unique: bool,
    pub primary: bool,
    /// Primary-key and constraint-backed indexes cannot be dropped directly.
    pub droppable: bool,
    pub columns: Vec<String>,
    /// MSSQL `INCLUDE (...)` columns.
    pub included: Vec<String>,
    /// MSSQL filtered-index predicate (`WHERE ...`).
    pub filter: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ForeignKeyMeta {
    pub name: String,
    pub columns: Vec<String>,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
    pub on_delete: String,
    pub on_update: String,
}

#[derive(Clone, Debug)]
pub struct CheckMeta {
    pub name: String,
    /// Constraint expression as reported by the catalog.
    pub expression: String,
}

#[derive(Clone, Debug)]
pub struct TriggerMeta {
    pub name: String,
    /// `BEFORE`, `AFTER` or `INSTEAD OF`; empty when the catalog omits it.
    pub timing: String,
    /// Firing events, several joined with `/` when a trigger listens to more
    /// than one (`INSERT/UPDATE`).
    pub events: String,
    /// Whether the trigger is currently disabled (SQL Server `sys.triggers`).
    pub disabled: bool,
}

#[derive(Clone, Debug)]
pub struct EventMeta {
    pub database: Option<String>,
    pub name: String,
}

/// Table child objects loaded on demand when a table row is expanded in the
/// object tree (reference `TableExtras`: constraints / triggers / indexes).
#[derive(Clone, Debug, Default)]
pub struct TableExtras {
    pub indexes: Vec<IndexMeta>,
    pub foreign_keys: Vec<ForeignKeyMeta>,
    pub check_constraints: Vec<CheckMeta>,
    pub triggers: Vec<TriggerMeta>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutineKind {
    Procedure,
    Function,
}

impl RoutineKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Procedure => "存储过程",
            Self::Function => "函数",
        }
    }

    pub fn sql_keyword(self) -> &'static str {
        match self {
            Self::Procedure => "PROCEDURE",
            Self::Function => "FUNCTION",
        }
    }
}

#[derive(Clone, Debug)]
pub struct RoutineMeta {
    /// MySQL database, or MSSQL database.
    pub database: Option<String>,
    /// MSSQL schema; `None` for MySQL.
    pub schema: Option<String>,
    pub name: String,
    pub kind: RoutineKind,
    /// Table-valued function (`IF`/`TF`/`FT` in MSSQL).
    pub table_valued: bool,
}

#[derive(Clone, Debug)]
pub struct ColumnMeta {
    pub name: String,
    pub data_type: String,
    pub primary_key: bool,
    pub not_null: bool,
    pub auto_increment: bool,
    pub default_value: Option<String>,
    /// Column comment (`COLUMN_COMMENT` on MySQL, `MS_Description` on MSSQL).
    pub comment: Option<String>,
    /// MSSQL computed column expression, when the column is computed.
    pub computed: Option<String>,
    pub persisted: bool,
    /// MSSQL column collation (`COLLATION_NAME`), when applicable.
    pub collation: Option<String>,
}

impl Metadata {
    pub fn load(path: &str) -> Self {
        Self::load_with_system(path, false)
    }

    /// Loads a SQLite database, optionally including `sqlite_*` internal
    /// tables (system objects toggle in the object tree).
    pub fn load_with_system(path: &str, include_system: bool) -> Self {
        match SqliteSession::open(path) {
            Ok(session) => Self::from_session(&session, include_system),
            Err(error) => Self {
                error: Some(error.to_string()),
                ..Self::default()
            },
        }
    }

    pub(crate) fn from_session(session: &SqliteSession, include_system: bool) -> Self {
        Self::from_session_impl(session, include_system, true)
    }

    /// SQLite tree loader that defers table indexes / foreign keys / triggers
    /// until the table row is expanded.
    pub(crate) fn from_session_lazy(session: &SqliteSession, include_system: bool) -> Self {
        Self::from_session_impl(session, include_system, false)
    }

    fn from_session_impl(
        session: &SqliteSession,
        include_system: bool,
        include_extras: bool,
    ) -> Self {
        let system_filter = if include_system {
            ""
        } else {
            " AND name NOT LIKE 'sqlite_%'"
        };
        let objects = match session.execute(
            &format!(
                "SELECT type, name FROM sqlite_schema \
                 WHERE type IN ('table', 'view'){system_filter} \
                 ORDER BY type, name"
            ),
            10_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                return Self {
                    error: Some(error.to_string()),
                    ..Self::default()
                };
            }
        };

        let mut metadata = Self {
            server_version: scalar_text(session, "SELECT sqlite_version()"),
            ..Self::default()
        };
        for row in objects.rows {
            let Some(DbValue::Text(kind)) = row.first() else {
                continue;
            };
            let Some(DbValue::Text(name)) = row.get(1) else {
                continue;
            };
            let table = TableMeta {
                database: None,
                schema: None,
                name: name.clone(),
                comment: None,
                columns: load_columns(session, name),
                indexes: if include_extras && kind != "view" {
                    load_sqlite_indexes(session, name)
                } else {
                    Vec::new()
                },
                foreign_keys: if include_extras && kind != "view" {
                    load_sqlite_foreign_keys(session, name)
                } else {
                    Vec::new()
                },
                check_constraints: Vec::new(),
                triggers: Vec::new(),
                partitions: Vec::new(),
            };
            if kind == "view" {
                metadata.views.push(table);
            } else {
                metadata.tables.push(table);
            }
        }

        if include_extras {
        match session.execute(
            &format!(
                "SELECT tbl_name, name, sql FROM sqlite_schema \
                 WHERE type = 'trigger'{system_filter} \
                 ORDER BY tbl_name, name"
            ),
            100_000,
        ) {
            Ok(result) => {
                let mut triggers: HashMap<String, Vec<TriggerMeta>> = HashMap::new();
                for row in result.rows {
                    let (Some(DbValue::Text(table)), Some(DbValue::Text(name))) =
                        (row.first(), row.get(1))
                    else {
                        continue;
                    };
                    let sql = row.get(2).map(DbValue::display).unwrap_or_default();
                    let (timing, events) = sqlite_trigger_header(&sql);
                    triggers
                        .entry(table.clone())
                        .or_default()
                        .push(TriggerMeta {
                            name: name.clone(),
                            timing,
                            events,
                            disabled: false,
                        });
                }
                for table in &mut metadata.tables {
                    if let Some(list) = triggers.remove(&table.name) {
                        table.triggers = list;
                    }
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 SQLite 触发器失败：{error}"));
            }
        }
        }
        metadata
    }

    /// Loads SQLite indexes, foreign keys and triggers for one table on demand.
    pub(crate) fn load_sqlite_table_extras(
        session: &SqliteSession,
        table: &str,
        is_view: bool,
    ) -> Result<TableExtras, String> {
        let mut extras = TableExtras::default();
        if !is_view {
            extras.indexes = load_sqlite_indexes(session, table);
            extras.foreign_keys = load_sqlite_foreign_keys(session, table);
        }
        let literal = table.replace('\'', "''");
        let result = session
            .execute(
                &format!(
                    "SELECT name, sql FROM sqlite_schema \
                     WHERE type = 'trigger' AND tbl_name = '{literal}' \
                     ORDER BY name"
                ),
                10_000,
            )
            .map_err(|error| error.to_string())?;
        for row in result.rows {
            let (Some(DbValue::Text(name)), Some(DbValue::Text(sql))) =
                (row.first(), row.get(1))
            else {
                continue;
            };
            let sql = sql.clone();
            let (timing, events) = sqlite_trigger_header(&sql);
            extras.triggers.push(TriggerMeta {
                name: name.clone(),
                timing,
                events,
                disabled: false,
            });
        }
        Ok(extras)
    }

    /// Loads MySQL database names only (object tree opens database objects on
    /// demand so expanding a connection does not read every schema).
    pub fn load_mysql_databases(session: &dyn Session, _include_system: bool) -> Self {
        let databases = match session.execute(
            &format!(
                "SELECT SCHEMA_NAME \
                 FROM information_schema.SCHEMATA \
                 ORDER BY SCHEMA_NAME"
            ),
            100_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                return Self {
                    error: Some(format!("读取 MySQL 数据库失败：{error}")),
                    ..Self::default()
                };
            }
        };
        let mut metadata = Self {
            server_version: scalar_text(session, "SELECT VERSION()"),
            lower_case_table_names: scalar_text(session, "SELECT @@lower_case_table_names")
                .and_then(|value| value.trim().parse::<u8>().ok()),
            current_database: session
                .execute("SELECT DATABASE()", 1)
                .ok()
                .and_then(|result| {
                    result.rows.first().and_then(|row| match row.first() {
                        Some(DbValue::Text(database)) if !database.is_empty() => {
                            Some(database.clone())
                        }
                        _ => None,
                    })
                }),
            ..Self::default()
        };
        for row in databases.rows {
            if let Some(DbValue::Text(database)) = row.first() {
                metadata.databases.push(database.clone());
                metadata
                    .database_infos
                    .push(DatabaseInfo::accessible(database));
            }
        }
        metadata
    }

    /// Loads objects for one MySQL database on demand (used when a database
    /// tree row is expanded or the user switches databases). Indexes, foreign
    /// keys, CHECKs and triggers are loaded eagerly so index hints, FK joins and
    /// DDL/trigger completion work without expanding every table first.
    pub fn load_mysql_database(
        session: &dyn Session,
        database: &str,
        include_system: bool,
    ) -> Self {
        Self::load_mysql_impl(session, include_system, Some(database), true)
    }

    /// Loads MySQL databases, their tables, views and columns. System
    /// databases are included only when `include_system` is true.
    pub fn load_mysql(session: &dyn Session, include_system: bool) -> Self {
        Self::load_mysql_impl(session, include_system, None, true)
    }

    fn load_mysql_impl(
        session: &dyn Session,
        include_system: bool,
        database_filter: Option<&str>,
        include_extras: bool,
    ) -> Self {
        let schema_filter = |column: &str, include_system: bool| match database_filter {
            // Explicit database requests mirror reference `schema()` which
            // reads every table in that schema, including system schemas.
            Some(database) => format!("{column} = {}", mysql_literal(database)),
            None => schema_filter(column, include_system),
        };
        let databases = match session.execute(
            &format!(
                "SELECT SCHEMA_NAME \
                 FROM information_schema.SCHEMATA \
                 WHERE {} \
                 ORDER BY SCHEMA_NAME",
                schema_filter("SCHEMA_NAME", include_system)
            ),
            100_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                return Self {
                    error: Some(format!("读取 MySQL 数据库失败：{error}")),
                    ..Self::default()
                };
            }
        };

        let mut metadata = Self {
            server_version: scalar_text(session, "SELECT VERSION()"),
            lower_case_table_names: scalar_text(session, "SELECT @@lower_case_table_names")
                .and_then(|value| value.trim().parse::<u8>().ok()),
            ..Self::default()
        };
        for row in databases.rows {
            if let Some(DbValue::Text(database)) = row.first() {
                metadata.databases.push(database.clone());
                metadata
                    .database_infos
                    .push(DatabaseInfo::accessible(database));
            }
        }
        metadata.current_database =
            session
                .execute("SELECT DATABASE()", 1)
                .ok()
                .and_then(|result| {
                    result.rows.first().and_then(|row| match row.first() {
                        Some(DbValue::Text(database)) if !database.is_empty() => {
                            Some(database.clone())
                        }
                        _ => None,
                    })
                });

        let objects = match session.execute(
            &format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE, TABLE_COMMENT \
                 FROM information_schema.TABLES \
                 WHERE {} \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME",
                schema_filter("TABLE_SCHEMA", include_system)
            ),
            1_000_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                metadata.error = Some(format!("读取 MySQL 对象失败：{error}"));
                return metadata;
            }
        };

        for row in objects.rows {
            let (Some(DbValue::Text(database)), Some(DbValue::Text(name))) =
                (row.first(), row.get(1))
            else {
                continue;
            };
            let table_type = match row.get(2) {
                Some(DbValue::Text(value)) => value.as_str(),
                _ => "BASE TABLE",
            };
            let table = TableMeta {
                database: Some(database.clone()),
                schema: None,
                name: name.clone(),
                comment: row.get(3).map(DbValue::display).filter(|comment| !comment.is_empty()),
                columns: Vec::new(),
                indexes: Vec::new(),
                foreign_keys: Vec::new(),
                check_constraints: Vec::new(),
                triggers: Vec::new(),
                partitions: Vec::new(),
            };
            if table_type.eq_ignore_ascii_case("VIEW")
                || table_type.eq_ignore_ascii_case("SYSTEM VIEW")
            {
                metadata.views.push(table);
            } else {
                metadata.tables.push(table);
            }
        }

        let columns = match session.execute(
            &format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, \
                        COLUMN_KEY, COLUMN_DEFAULT, EXTRA, COLUMN_COMMENT \
                 FROM information_schema.COLUMNS \
                 WHERE {} \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION",
                schema_filter("TABLE_SCHEMA", include_system)
            ),
            1_000_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                metadata.error = Some(format!("读取 MySQL 列失败：{error}"));
                return metadata;
            }
        };

        let mut columns_by_table: HashMap<(String, String), Vec<ColumnMeta>> = HashMap::new();
        for row in columns.rows {
            let (
                Some(DbValue::Text(database)),
                Some(DbValue::Text(table)),
                Some(DbValue::Text(name)),
            ) = (row.first(), row.get(1), row.get(2))
            else {
                continue;
            };
            let data_type = match row.get(3) {
                Some(DbValue::Text(value)) => value.clone(),
                _ => String::new(),
            };
            let not_null = matches!(row.get(4), Some(DbValue::Text(value)) if value.eq_ignore_ascii_case("NO"));
            let primary_key = matches!(row.get(5), Some(DbValue::Text(value)) if value.eq_ignore_ascii_case("PRI"));
            let default_value = match row.get(6) {
                Some(DbValue::Text(value)) => Some(value.clone()),
                _ => None,
            };
            let auto_increment = matches!(
                row.get(7),
                Some(DbValue::Text(value)) if value.eq_ignore_ascii_case("auto_increment")
            );
            let comment = match row.get(8) {
                Some(DbValue::Text(value)) if !value.trim().is_empty() => Some(value.clone()),
                _ => None,
            };
            columns_by_table
                .entry((database.clone(), table.clone()))
                .or_default()
                .push(ColumnMeta {
                    name: name.clone(),
                    data_type,
                    primary_key,
                    not_null,
                    auto_increment,
                    default_value,
                    computed: None,
                    comment,
                    persisted: false,
                    collation: None,
                });
        }

        for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
            let key = (
                table.database.clone().unwrap_or_default(),
                table.name.clone(),
            );
            if let Some(columns) = columns_by_table.remove(&key) {
                table.columns = columns;
            }
        }

        if include_extras {
        match session.execute(
            &format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, INDEX_NAME, NON_UNIQUE, COLUMN_NAME \
                 FROM information_schema.STATISTICS \
                 WHERE {} \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX",
                schema_filter("TABLE_SCHEMA", include_system)
            ),
            1_000_000,
        ) {
            Ok(result) => {
                let mut indexes: HashMap<(String, String), Vec<IndexMeta>> = HashMap::new();
                for row in result.rows {
                    let (
                        Some(DbValue::Text(database)),
                        Some(DbValue::Text(table)),
                        Some(DbValue::Text(index)),
                        Some(column),
                    ) = (row.first(), row.get(1), row.get(2), row.get(4))
                    else {
                        continue;
                    };
                    let column = column.display();
                    let unique = match row.get(3) {
                        Some(DbValue::Integer(value)) => *value == 0,
                        Some(DbValue::Text(value)) => value == "0",
                        _ => false,
                    };
                    let primary = index.eq_ignore_ascii_case("PRIMARY");
                    let list = indexes
                        .entry((database.clone(), table.clone()))
                        .or_default();
                    if let Some(last) = list
                        .last_mut()
                        .filter(|item| item.name.as_str() == index.as_str())
                    {
                        last.columns.push(column);
                    } else {
                        list.push(IndexMeta {
                            name: index.clone(),
                            unique,
                            primary,
                            droppable: !primary,
                            columns: vec![column],
                            included: Vec::new(),
                            filter: None,
                        });
                    }
                }
                for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
                    let key = (
                        table.database.clone().unwrap_or_default(),
                        table.name.clone(),
                    );
                    if let Some(mut list) = indexes.remove(&key) {
                        list.sort_by(|left, right| left.name.cmp(&right.name));
                        table.indexes = list;
                    }
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MySQL 索引失败：{error}"));
            }
        }

        match session.execute(
            &format!(
                "SELECT k.TABLE_SCHEMA, k.TABLE_NAME, k.CONSTRAINT_NAME, k.COLUMN_NAME, \
                        k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME, \
                        r.DELETE_RULE, r.UPDATE_RULE \
                 FROM information_schema.KEY_COLUMN_USAGE k \
                 JOIN information_schema.REFERENTIAL_CONSTRAINTS r \
                   ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA \
                  AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME \
                  AND r.TABLE_NAME = k.TABLE_NAME \
                 WHERE {} \
                   AND k.REFERENCED_TABLE_NAME IS NOT NULL \
                 ORDER BY k.TABLE_SCHEMA, k.TABLE_NAME, k.CONSTRAINT_NAME, k.ORDINAL_POSITION",
                schema_filter("k.TABLE_SCHEMA", include_system)
            ),
            1_000_000,
        ) {
            Ok(result) => {
                let mut foreign_keys: HashMap<(String, String), Vec<ForeignKeyMeta>> =
                    HashMap::new();
                for row in result.rows {
                    let (
                        Some(DbValue::Text(database)),
                        Some(DbValue::Text(table)),
                        Some(DbValue::Text(constraint)),
                        Some(column),
                        Some(referenced_table),
                        Some(referenced_column),
                    ) = (
                        row.first(),
                        row.get(1),
                        row.get(2),
                        row.get(3),
                        row.get(4),
                        row.get(5),
                    )
                    else {
                        continue;
                    };
                    let on_delete = row.get(6).map(DbValue::display).unwrap_or_default();
                    let on_update = row.get(7).map(DbValue::display).unwrap_or_default();
                    let list = foreign_keys
                        .entry((database.clone(), table.clone()))
                        .or_default();
                    if let Some(last) = list
                        .last_mut()
                        .filter(|item| item.name.as_str() == constraint.as_str())
                    {
                        last.columns.push(column.display());
                        last.referenced_columns.push(referenced_column.display());
                    } else {
                        list.push(ForeignKeyMeta {
                            name: constraint.clone(),
                            columns: vec![column.display()],
                            referenced_table: referenced_table.display(),
                            referenced_columns: vec![referenced_column.display()],
                            on_delete,
                            on_update,
                        });
                    }
                }
                for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
                    let key = (
                        table.database.clone().unwrap_or_default(),
                        table.name.clone(),
                    );
                    if let Some(mut list) = foreign_keys.remove(&key) {
                        list.sort_by(|left, right| left.name.cmp(&right.name));
                        table.foreign_keys = list;
                    }
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MySQL 外键失败：{error}"));
            }
        }

        match session.execute(
            &format!(
                "SELECT tc.TABLE_SCHEMA, tc.TABLE_NAME, tc.CONSTRAINT_NAME, cc.CHECK_CLAUSE \
                 FROM information_schema.TABLE_CONSTRAINTS tc \
                 JOIN information_schema.CHECK_CONSTRAINTS cc \
                   ON cc.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA \
                  AND cc.CONSTRAINT_NAME = tc.CONSTRAINT_NAME \
                 WHERE tc.CONSTRAINT_TYPE = 'CHECK' AND {} \
                 ORDER BY tc.TABLE_SCHEMA, tc.TABLE_NAME, tc.CONSTRAINT_NAME",
                schema_filter("tc.TABLE_SCHEMA", include_system)
            ),
            1_000_000,
        ) {
            Ok(result) => {
                let mut checks: HashMap<(String, String), Vec<CheckMeta>> = HashMap::new();
                for row in result.rows {
                    let (
                        Some(DbValue::Text(database)),
                        Some(DbValue::Text(table)),
                        Some(DbValue::Text(name)),
                    ) = (row.first(), row.get(1), row.get(2))
                    else {
                        continue;
                    };
                    checks
                        .entry((database.clone(), table.clone()))
                        .or_default()
                        .push(CheckMeta {
                            name: name.clone(),
                            expression: row.get(3).map(DbValue::display).unwrap_or_default(),
                        });
                }
                for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
                    let key = (
                        table.database.clone().unwrap_or_default(),
                        table.name.clone(),
                    );
                    if let Some(list) = checks.remove(&key) {
                        table.check_constraints = list;
                    }
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MySQL CHECK 约束失败：{error}"));
            }
        }

        match session.execute(
            &format!(
                "SELECT TRIGGER_SCHEMA, EVENT_OBJECT_TABLE, TRIGGER_NAME, ACTION_TIMING, \
                        EVENT_MANIPULATION \
                 FROM information_schema.TRIGGERS \
                 WHERE {} \
                 ORDER BY TRIGGER_SCHEMA, EVENT_OBJECT_TABLE, TRIGGER_NAME, EVENT_MANIPULATION",
                schema_filter("TRIGGER_SCHEMA", include_system)
            ),
            1_000_000,
        ) {
            Ok(result) => {
                let mut triggers: HashMap<(String, String), Vec<TriggerMeta>> = HashMap::new();
                for row in result.rows {
                    let (
                        Some(DbValue::Text(database)),
                        Some(DbValue::Text(table)),
                        Some(DbValue::Text(name)),
                    ) = (row.first(), row.get(1), row.get(2))
                    else {
                        continue;
                    };
                    let timing = row.get(3).map(DbValue::display).unwrap_or_default();
                    let event = row.get(4).map(DbValue::display).unwrap_or_default();
                    let list = triggers
                        .entry((database.clone(), table.clone()))
                        .or_default();
                    if let Some(last) = list.last_mut().filter(|item| item.name == *name) {
                        if !event.is_empty()
                            && !last.events.split('/').any(|item| item == event.as_str())
                        {
                            if !last.events.is_empty() {
                                last.events.push('/');
                            }
                            last.events.push_str(&event);
                        }
                        if last.timing.is_empty() {
                            last.timing = timing;
                        }
                    } else {
                        list.push(TriggerMeta {
                            name: name.clone(),
                            timing,
                            events: event,
                            disabled: false,
                        });
                    }
                }
                for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
                    let key = (
                        table.database.clone().unwrap_or_default(),
                        table.name.clone(),
                    );
                    if let Some(list) = triggers.remove(&key) {
                        table.triggers = list;
                    }
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MySQL 触发器失败：{error}"));
            }
        }

        // Partitions are optional metadata; permission or version failures
        // degrade to an empty list without failing the whole catalog load.
        if let Ok(result) = session.execute(
            &format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, PARTITION_NAME \
                 FROM information_schema.PARTITIONS \
                 WHERE {} AND PARTITION_NAME IS NOT NULL \
                 ORDER BY TABLE_SCHEMA, TABLE_NAME, PARTITION_ORDINAL_POSITION",
                schema_filter("TABLE_SCHEMA", include_system)
            ),
            1_000_000,
        ) {
            let mut partitions: HashMap<(String, String), Vec<String>> = HashMap::new();
            for row in result.rows {
                let (
                    Some(DbValue::Text(database)),
                    Some(DbValue::Text(table)),
                    Some(DbValue::Text(name)),
                ) = (row.first(), row.get(1), row.get(2))
                else {
                    continue;
                };
                if name.is_empty() {
                    continue;
                }
                partitions
                    .entry((database.clone(), table.clone()))
                    .or_default()
                    .push(name.clone());
            }
            for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
                let key = (
                    table.database.clone().unwrap_or_default(),
                    table.name.clone(),
                );
                if let Some(list) = partitions.remove(&key) {
                    table.partitions = list;
                }
            }
        }
        }

        match session.execute(
            &format!(
                "SELECT ROUTINE_SCHEMA, ROUTINE_NAME, ROUTINE_TYPE \
                 FROM information_schema.ROUTINES \
                 WHERE {} \
                 ORDER BY ROUTINE_SCHEMA, ROUTINE_TYPE, ROUTINE_NAME",
                schema_filter("ROUTINE_SCHEMA", include_system)
            ),
            1_000_000,
        ) {
            Ok(result) => {
                for row in result.rows {
                    let (
                        Some(DbValue::Text(database)),
                        Some(DbValue::Text(name)),
                        Some(DbValue::Text(routine_type)),
                    ) = (row.first(), row.get(1), row.get(2))
                    else {
                        continue;
                    };
                    let kind = if routine_type.eq_ignore_ascii_case("PROCEDURE") {
                        RoutineKind::Procedure
                    } else if routine_type.eq_ignore_ascii_case("FUNCTION") {
                        RoutineKind::Function
                    } else {
                        continue;
                    };
                    metadata.routines.push(RoutineMeta {
                        database: Some(database.clone()),
                        schema: None,
                        name: name.clone(),
                        kind,
                        table_valued: false,
                    });
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MySQL 例程失败：{error}"));
            }
        }

        if let Ok(result) = session.execute(
            &format!(
                "SELECT EVENT_SCHEMA, EVENT_NAME \
                 FROM information_schema.EVENTS \
                 WHERE {} \
                 ORDER BY EVENT_SCHEMA, EVENT_NAME",
                schema_filter("EVENT_SCHEMA", include_system)
            ),
            100_000,
        ) {
            for row in result.rows {
                let (Some(DbValue::Text(database)), Some(DbValue::Text(name))) =
                    (row.first(), row.get(1))
                else {
                    continue;
                };
                if name.is_empty() {
                    continue;
                }
                metadata.events.push(EventMeta {
                    database: Some(database.clone()),
                    name: name.clone(),
                });
            }
        }

        // Account / server objects live in mysql.* or NDB tables that may be
        // unreadable for the current user; ignore failed queries.
        if let Ok(result) = session.execute(
            "SELECT User, Host FROM mysql.user ORDER BY User, Host",
            100_000,
        ) {
            for row in result.rows {
                let (Some(DbValue::Text(user)), Some(DbValue::Text(host))) =
                    (row.first(), row.get(1))
                else {
                    continue;
                };
                let label = format_mysql_account(user, host);
                if !metadata
                    .users
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&label))
                {
                    metadata.users.push(label);
                }
            }
        }
        if let Ok(result) = session.execute(
            "SELECT DISTINCT FROM_USER, FROM_HOST \
             FROM mysql.role_edges \
             ORDER BY FROM_USER, FROM_HOST",
            100_000,
        ) {
            for row in result.rows {
                let (Some(DbValue::Text(user)), Some(DbValue::Text(host))) =
                    (row.first(), row.get(1))
                else {
                    continue;
                };
                let label = format_mysql_account(user, host);
                if !metadata
                    .roles
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&label))
                {
                    metadata.roles.push(label);
                }
            }
        }
        if let Ok(result) = session.execute(
            "SELECT NAME FROM information_schema.INNODB_TABLESPACES \
             WHERE NAME NOT LIKE '%/%' ORDER BY NAME",
            100_000,
        ) {
            for row in result.rows {
                let Some(DbValue::Text(name)) = row.first() else {
                    continue;
                };
                if name.is_empty()
                    || name.contains('/')
                    || name.to_ascii_lowercase().starts_with("innodb_")
                {
                    continue;
                }
                if !metadata
                    .tablespaces
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(name))
                {
                    metadata.tablespaces.push(name.clone());
                }
            }
        }
        if let Ok(result) = session.execute(
            "SELECT Server_name FROM mysql.servers ORDER BY Server_name",
            100_000,
        ) {
            for row in result.rows {
                let Some(DbValue::Text(name)) = row.first() else {
                    continue;
                };
                if name.is_empty() {
                    continue;
                }
                if !metadata
                    .servers
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(name))
                {
                    metadata.servers.push(name.clone());
                }
            }
        }
        if let Ok(result) = session.execute(
            "SELECT DISTINCT LOGFILE_GROUP_NAME \
             FROM information_schema.FILES \
             WHERE LOGFILE_GROUP_NAME IS NOT NULL \
             ORDER BY LOGFILE_GROUP_NAME",
            100_000,
        ) {
            for row in result.rows {
                let Some(DbValue::Text(name)) = row.first() else {
                    continue;
                };
                if name.is_empty() {
                    continue;
                }
                if !metadata
                    .logfile_groups
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(name))
                {
                    metadata.logfile_groups.push(name.clone());
                }
            }
        }

        if !include_system {
            metadata.system_objects.extend(load_mysql_system_objects(session));
        }
        metadata
    }

    /// Loads the current MSSQL database's tables, views, columns and primary keys.
    /// Loads MSSQL database names and state only (object tree loads objects
    /// for the current database immediately and others on expansion).
    pub fn load_mssql_databases(session: &dyn Session, _include_system: bool) -> Self {
        let mut metadata = Self {
            current_database: scalar_text(session, "SELECT DB_NAME()"),
            current_schema: scalar_text(session, "SELECT SCHEMA_NAME()"),
            server_version: scalar_text(session, "SELECT @@VERSION"),
            database_infos: load_mssql_database_infos(session, "1 = 1"),
            database_status: load_mssql_database_status(session, "1 = 1"),
            ..Self::default()
        };
        metadata.databases = metadata
            .database_infos
            .iter()
            .filter(|info| info.accessible)
            .map(|info| info.name.clone())
            .collect();
        metadata
    }

    /// Loads objects for one MSSQL database on demand. The session is
    /// switched with `USE` so the catalog queries stay unqualified.
    pub fn load_mssql_database(
        session: &dyn Session,
        database: &str,
        include_system: bool,
    ) -> Self {
        let original_database = scalar_text(session, "SELECT DB_NAME()");
        let mut metadata = Self {
            current_database: Some(database.to_string()),
            ..Self::default()
        };
        if let Err(error) = session.execute(&format!("USE {}", quote_mssql(database)), 1) {
            metadata.error = Some(format!("切换到数据库 {database} 失败：{error}"));
            return metadata;
        }
        let mut current = Self::load_mssql_current_lazy(session, include_system);
        let mut system_objects = load_mssql_system_objects(session);
        if original_database.as_deref() == Some(database) {
            let columns = load_mssql_system_columns(session);
            for object in &mut system_objects {
                if let Some(schema) = object.schema.as_deref()
                    && let Some(list) = columns.get(&(
                        schema.to_lowercase(),
                        object.name.to_lowercase(),
                    ))
                {
                    object.columns = list.clone();
                }
            }
        }
        for object in &mut system_objects {
            object.database = Some(database.to_string());
        }
        metadata.system_objects = system_objects;
        if original_database.as_deref() == Some(database) {
            metadata.current_schema = current.current_database.clone();
        }
        for table in current.tables.iter_mut().chain(current.views.iter_mut()) {
            table.schema = table.database.take();
            table.database = Some(database.to_string());
        }
        for routine in &mut current.routines {
            routine.schema = routine.database.take();
            routine.database = Some(database.to_string());
        }
        metadata.tables = current.tables;
        metadata.views = current.views;
        metadata.routines = current.routines;
        if let Some(error) = current.error {
            metadata.error = Some(error);
        }
        metadata
    }

    /// Merges objects loaded for a single database into an existing metadata
    /// snapshot, replacing only that database's cached objects.
    pub fn merge_database_objects(&mut self, database: &str, addition: Metadata) {
        let matches = |value: Option<&str>| {
            value.is_some_and(|value| value.eq_ignore_ascii_case(database))
        };
        self.tables
            .retain(|table| !matches(table.database.as_deref()));
        self.views.retain(|view| !matches(view.database.as_deref()));
        self.routines
            .retain(|routine| !matches(routine.database.as_deref()));
        self.system_objects
            .retain(|object| !matches(object.database.as_deref()));
        self.tables.extend(addition.tables);
        self.views.extend(addition.views);
        self.routines.extend(addition.routines);
        self.events
            .retain(|event| !matches(event.database.as_deref()));
        self.events.extend(addition.events);
        if !addition.users.is_empty() {
            self.users = addition.users;
        }
        if !addition.roles.is_empty() {
            self.roles = addition.roles;
        }
        if !addition.tablespaces.is_empty() {
            self.tablespaces = addition.tablespaces;
        }
        if !addition.servers.is_empty() {
            self.servers = addition.servers;
        }
        if !addition.logfile_groups.is_empty() {
            self.logfile_groups = addition.logfile_groups;
        }
        self.system_objects.extend(addition.system_objects);
        if let Some(error) = addition.error {
            append_error(&mut self.error, error);
        }
    }

    /// Loads all accessible MSSQL databases. The dedicated metadata session is
    /// switched with `USE` before each database so the catalog queries stay
    /// unqualified.
    pub fn load_mssql(session: &dyn Session, include_system: bool) -> Self {
        let mut metadata = Self {
            current_database: scalar_text(session, "SELECT DB_NAME()"),
            current_schema: scalar_text(session, "SELECT SCHEMA_NAME()"),
            server_version: scalar_text(session, "SELECT @@VERSION"),
            ..Self::default()
        };
        let filter = if include_system {
            "1 = 1"
        } else {
            "database_id > 4"
        };
        let databases = match session.execute(
            &format!(
                "SELECT name FROM sys.databases \
                 WHERE state = 0 AND HAS_DBACCESS(name) = 1 AND {filter} \
                 ORDER BY database_id"
            ),
            10_000,
        ) {
            Ok(result) => result
                .rows
                .into_iter()
                .filter_map(|row| match row.first() {
                    Some(DbValue::Text(name)) => Some(name.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            Err(error) => {
                metadata.error = Some(format!("读取 MSSQL 数据库列表失败：{error}"));
                return metadata;
            }
        };

        for database in &databases {
            let use_sql = format!("USE {}", quote_mssql(database));
            if let Err(error) = session.execute(&use_sql, 1) {
                append_error(
                    &mut metadata.error,
                    format!("切换到数据库 {database} 失败：{error}"),
                );
                continue;
            }
            let mut current = Self::load_mssql_current(session, include_system);
            let mut system_objects = load_mssql_system_objects(session);
            if metadata.current_database.as_deref() == Some(database.as_str()) {
                let columns = load_mssql_system_columns(session);
                for object in &mut system_objects {
                    if let Some(schema) = object.schema.as_deref() {
                        if let Some(list) = columns.get(&(
                            schema.to_lowercase(),
                            object.name.to_lowercase(),
                        )) {
                            object.columns = list.clone();
                        }
                    }
                }
            }
            for object in &mut system_objects {
                object.database = Some(database.clone());
            }
            metadata.system_objects.append(&mut system_objects);
            if metadata.current_database.as_deref() == Some(database.as_str()) {
                metadata.current_schema = current.current_database.clone();
            }
            for table in current.tables.iter_mut().chain(current.views.iter_mut()) {
                table.schema = table.database.take();
                table.database = Some(database.clone());
            }
            for routine in &mut current.routines {
                routine.schema = routine.database.take();
                routine.database = Some(database.clone());
            }
            metadata.tables.append(&mut current.tables);
            metadata.views.append(&mut current.views);
            metadata.routines.append(&mut current.routines);
            if let Some(error) = current.error {
                append_error(&mut metadata.error, error);
            }
        }

        metadata.database_infos = load_mssql_database_infos(session, filter);
        metadata.databases = databases;
        metadata.database_status = load_mssql_database_status(session, filter);
        // Master system procedures are visible from every database; load them
        // for EXEC completion even when the object tree hides system objects.
        if !metadata.databases.iter().any(|database| database.eq_ignore_ascii_case("master"))
            && session.execute("USE [master]", 1).is_ok()
        {
            let mut master_objects = load_mssql_system_objects(session);
            for object in &mut master_objects {
                object.database = Some("master".into());
            }
            metadata.system_objects.extend(master_objects);
        }
        if let Some(database) = metadata.current_database.clone() {
            let _ = session.execute(&format!("USE {}", quote_mssql(&database)), 1);
        }
        metadata
    }

    fn load_mssql_current(session: &dyn Session, include_system: bool) -> Self {
        Self::load_mssql_current_ext(session, include_system, true)
    }

    fn load_mssql_current_lazy(session: &dyn Session, include_system: bool) -> Self {
        Self::load_mssql_current_ext(session, include_system, false)
    }

    fn load_mssql_current_ext(
        session: &dyn Session,
        include_system: bool,
        include_extras: bool,
    ) -> Self {
        let mut metadata = Self {
            current_database: session
                .execute("SELECT SCHEMA_NAME()", 1)
                .ok()
                .and_then(|result| {
                    result.rows.first().and_then(|row| match row.first() {
                        Some(DbValue::Text(schema)) if !schema.is_empty() => Some(schema.clone()),
                        _ => None,
                    })
                }),
            ..Self::default()
        };
        let schema_filter = if include_system {
            ""
        } else {
            "AND TABLE_SCHEMA <> 'sys' AND OBJECTPROPERTY(OBJECT_ID(QUOTENAME(TABLE_SCHEMA) + '.' + QUOTENAME(TABLE_NAME)), 'IsMSShipped') = 0 "
        };
        let objects = match session.execute(
            &format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE \
                 FROM INFORMATION_SCHEMA.TABLES \
                 WHERE TABLE_TYPE IN ('BASE TABLE', 'VIEW') \
                 {schema_filter}ORDER BY TABLE_SCHEMA, TABLE_NAME"
            ),
            1_000_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                metadata.error = Some(format!("读取 MSSQL 对象失败：{error}"));
                return metadata;
            }
        };

        for row in objects.rows {
            let (Some(DbValue::Text(schema)), Some(DbValue::Text(name))) =
                (row.first(), row.get(1))
            else {
                continue;
            };
            if !metadata.databases.iter().any(|item| item == schema) {
                metadata.databases.push(schema.clone());
            }
            let table_type = match row.get(2) {
                Some(DbValue::Text(value)) => value.as_str(),
                _ => "BASE TABLE",
            };
            let table = TableMeta {
                database: Some(schema.clone()),
                schema: None,
                name: name.clone(),
                comment: None,
                columns: Vec::new(),
                indexes: Vec::new(),
                foreign_keys: Vec::new(),
                check_constraints: Vec::new(),
                triggers: Vec::new(),
                partitions: Vec::new(),
            };
            if table_type.eq_ignore_ascii_case("VIEW") {
                metadata.views.push(table);
            } else {
                metadata.tables.push(table);
            }
        }

        let mut primary_keys: std::collections::HashSet<(String, String, String)> =
            std::collections::HashSet::new();
        match session.execute(
            "SELECT k.TABLE_SCHEMA, k.TABLE_NAME, k.COLUMN_NAME \
             FROM INFORMATION_SCHEMA.TABLE_CONSTRAINTS c \
             JOIN INFORMATION_SCHEMA.KEY_COLUMN_USAGE k \
               ON k.CONSTRAINT_SCHEMA = c.CONSTRAINT_SCHEMA \
              AND k.CONSTRAINT_NAME = c.CONSTRAINT_NAME \
              AND k.TABLE_SCHEMA = c.TABLE_SCHEMA \
              AND k.TABLE_NAME = c.TABLE_NAME \
             WHERE c.CONSTRAINT_TYPE = 'PRIMARY KEY'",
            100_000,
        ) {
            Ok(result) => {
                for row in result.rows {
                    let (
                        Some(DbValue::Text(schema)),
                        Some(DbValue::Text(table)),
                        Some(DbValue::Text(column)),
                    ) = (row.first(), row.get(1), row.get(2))
                    else {
                        continue;
                    };
                    primary_keys.insert((schema.clone(), table.clone(), column.clone()));
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MSSQL 主键失败：{error}"));
            }
        }

        let columns = match session.execute(
            "SELECT c.TABLE_SCHEMA, c.TABLE_NAME, c.COLUMN_NAME, c.DATA_TYPE, \
                    c.CHARACTER_MAXIMUM_LENGTH, c.NUMERIC_PRECISION, c.NUMERIC_SCALE, \
                    c.IS_NULLABLE, c.COLUMN_DEFAULT, \
                    COLUMNPROPERTY(OBJECT_ID(QUOTENAME(c.TABLE_SCHEMA) + '.' + QUOTENAME(c.TABLE_NAME)), \
                                   c.COLUMN_NAME, 'IsIdentity') AS is_identity, \
                    cc.definition, cc.is_persisted, c.COLLATION_NAME \
             FROM INFORMATION_SCHEMA.COLUMNS c \
             LEFT JOIN sys.computed_columns cc \
               ON cc.object_id = OBJECT_ID(QUOTENAME(c.TABLE_SCHEMA) + '.' + QUOTENAME(c.TABLE_NAME)) \
              AND cc.name = c.COLUMN_NAME \
             ORDER BY c.TABLE_SCHEMA, c.TABLE_NAME, c.ORDINAL_POSITION",
            1_000_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                metadata.error = Some(format!("读取 MSSQL 列失败：{error}"));
                return metadata;
            }
        };

        let mut columns_by_table: HashMap<(String, String), Vec<ColumnMeta>> = HashMap::new();
        for row in columns.rows {
            let (
                Some(DbValue::Text(schema)),
                Some(DbValue::Text(table)),
                Some(DbValue::Text(name)),
                Some(DbValue::Text(data_type)),
            ) = (row.first(), row.get(1), row.get(2), row.get(3))
            else {
                continue;
            };
            let data_type = mssql_column_type(data_type, row.get(4), row.get(5), row.get(6));
            let not_null = matches!(row.get(7), Some(DbValue::Text(value)) if value.eq_ignore_ascii_case("NO"));
            let primary_key = primary_keys.contains(&(schema.clone(), table.clone(), name.clone()));
            let default_value = match row.get(8) {
                Some(DbValue::Text(value)) => Some(value.clone()),
                _ => None,
            };
            let auto_increment = matches!(
                row.get(9),
                Some(DbValue::Integer(value)) if *value != 0
            );
            let computed = match row.get(10) {
                Some(DbValue::Text(value)) if !value.is_empty() => Some(value.clone()),
                _ => None,
            };
            let persisted = matches!(
                row.get(11),
                Some(DbValue::Integer(value)) if *value != 0
            );
            let collation = row
                .get(12)
                .map(DbValue::display)
                .filter(|value| !value.trim().is_empty());
            columns_by_table
                .entry((schema.clone(), table.clone()))
                .or_default()
                .push(ColumnMeta {
                    name: name.clone(),
                    data_type,
                    primary_key,
                    not_null,
                    auto_increment,
                    default_value,
                    computed,
                    comment: None,
                    persisted,
                    collation,
                });
        }

        for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
            let key = (
                table.database.clone().unwrap_or_default(),
                table.name.clone(),
            );
            if let Some(columns) = columns_by_table.remove(&key) {
                table.columns = columns;
            }
        }

        // Index names are needed by completion (`WITH (INDEX = ...)`,
        // `FORCESEEK`) even before a table is expanded in the object tree.
        match session.execute(
            "SELECT s.name, t.name, i.name, i.is_unique, c.name, i.is_primary_key, \
                    i.is_unique_constraint, ic.is_included_column, i.filter_definition \
             FROM sys.tables t \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.indexes i ON i.object_id = t.object_id \
             JOIN sys.index_columns ic \
               ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             JOIN sys.columns c \
               ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             WHERE i.name IS NOT NULL \
             ORDER BY s.name, t.name, i.name, ic.is_included_column, ic.key_ordinal, \
                      ic.index_column_id",
            1_000_000,
        ) {
            Ok(result) => {
                let mut indexes: HashMap<(String, String), Vec<IndexMeta>> = HashMap::new();
                for row in result.rows {
                    let (
                        Some(DbValue::Text(schema)),
                        Some(DbValue::Text(table)),
                        Some(DbValue::Text(index)),
                        Some(column),
                    ) = (row.first(), row.get(1), row.get(2), row.get(4))
                    else {
                        continue;
                    };
                    let unique = matches!(row.get(3), Some(DbValue::Integer(value)) if *value != 0);
                    let primary =
                        matches!(row.get(5), Some(DbValue::Integer(value)) if *value != 0);
                    let unique_constraint =
                        matches!(row.get(6), Some(DbValue::Integer(value)) if *value != 0);
                    let included =
                        matches!(row.get(7), Some(DbValue::Integer(value)) if *value != 0);
                    let filter = row
                        .get(8)
                        .map(DbValue::display)
                        .filter(|value| !value.trim().is_empty());
                    let column = column.display();
                    let list = indexes.entry((schema.clone(), table.clone())).or_default();
                    if let Some(last) = list
                        .last_mut()
                        .filter(|item| item.name.as_str() == index.as_str())
                    {
                        if included {
                            last.included.push(column);
                        } else {
                            last.columns.push(column);
                        }
                        if last.filter.is_none() {
                            last.filter = filter;
                        }
                    } else {
                        let columns = if included {
                            Vec::new()
                        } else {
                            vec![column.clone()]
                        };
                        let included_columns = if included { vec![column] } else { Vec::new() };
                        list.push(IndexMeta {
                            name: index.clone(),
                            unique,
                            primary,
                            droppable: !primary && !unique_constraint,
                            columns,
                            included: included_columns,
                            filter,
                        });
                    }
                }
                for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
                    let key = (
                        table.database.clone().unwrap_or_default(),
                        table.name.clone(),
                    );
                    if let Some(mut list) = indexes.remove(&key) {
                        list.sort_by(|left, right| left.name.cmp(&right.name));
                        table.indexes = list;
                    }
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MSSQL 索引失败：{error}"));
            }
        }

        if include_extras {
        match session.execute(
            "SELECT ps.name, pt.name, fk.name, pc.name, rs.name, rt.name, rc.name, \
                    fk.delete_referential_action_desc, fk.update_referential_action_desc \
             FROM sys.foreign_keys fk \
             JOIN sys.tables pt ON pt.object_id = fk.parent_object_id \
             JOIN sys.schemas ps ON ps.schema_id = pt.schema_id \
             JOIN sys.foreign_key_columns fkc ON fkc.constraint_object_id = fk.object_id \
             JOIN sys.columns pc \
               ON pc.object_id = fkc.parent_object_id AND pc.column_id = fkc.parent_column_id \
             JOIN sys.tables rt ON rt.object_id = fk.referenced_object_id \
             JOIN sys.schemas rs ON rs.schema_id = rt.schema_id \
             JOIN sys.columns rc \
               ON rc.object_id = fkc.referenced_object_id AND rc.column_id = fkc.referenced_column_id \
             ORDER BY ps.name, pt.name, fk.name, fkc.constraint_column_id",
            1_000_000,
        ) {
            Ok(result) => {
                let mut foreign_keys: HashMap<(String, String), Vec<ForeignKeyMeta>> =
                    HashMap::new();
                for row in result.rows {
                    let (
                        Some(DbValue::Text(schema)),
                        Some(DbValue::Text(table)),
                        Some(DbValue::Text(constraint)),
                        Some(column),
                        Some(referenced_schema),
                        Some(referenced_table),
                        Some(referenced_column),
                    ) = (
                        row.first(),
                        row.get(1),
                        row.get(2),
                        row.get(3),
                        row.get(4),
                        row.get(5),
                        row.get(6),
                    )
                    else {
                        continue;
                    };
                    let on_delete = row.get(7).map(DbValue::display).unwrap_or_default();
                    let on_update = row.get(8).map(DbValue::display).unwrap_or_default();
                    let referenced_table = format!(
                        "{}.{}",
                        referenced_schema.display(),
                        referenced_table.display()
                    );
                    let list = foreign_keys
                        .entry((schema.clone(), table.clone()))
                        .or_default();
                    if let Some(last) = list
                        .last_mut()
                        .filter(|item| item.name.as_str() == constraint.as_str())
                    {
                        last.columns.push(column.display());
                        last.referenced_columns.push(referenced_column.display());
                    } else {
                        list.push(ForeignKeyMeta {
                            name: constraint.clone(),
                            columns: vec![column.display()],
                            referenced_table,
                            referenced_columns: vec![referenced_column.display()],
                            on_delete,
                            on_update,
                        });
                    }
                }
                for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
                    let key = (
                        table.database.clone().unwrap_or_default(),
                        table.name.clone(),
                    );
                    if let Some(mut list) = foreign_keys.remove(&key) {
                        list.sort_by(|left, right| left.name.cmp(&right.name));
                        table.foreign_keys = list;
                    }
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MSSQL 外键失败：{error}"));
            }
        }

        match session.execute(
            "SELECT s.name, t.name, ck.name, ck.definition \
             FROM sys.check_constraints ck \
             JOIN sys.tables t ON t.object_id = ck.parent_object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             ORDER BY s.name, t.name, ck.name",
            1_000_000,
        ) {
            Ok(result) => {
                let mut checks: HashMap<(String, String), Vec<CheckMeta>> = HashMap::new();
                for row in result.rows {
                    let (
                        Some(DbValue::Text(schema)),
                        Some(DbValue::Text(table)),
                        Some(DbValue::Text(name)),
                    ) = (row.first(), row.get(1), row.get(2))
                    else {
                        continue;
                    };
                    checks
                        .entry((schema.clone(), table.clone()))
                        .or_default()
                        .push(CheckMeta {
                            name: name.clone(),
                            expression: row.get(3).map(DbValue::display).unwrap_or_default(),
                        });
                }
                for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
                    let key = (
                        table.database.clone().unwrap_or_default(),
                        table.name.clone(),
                    );
                    if let Some(list) = checks.remove(&key) {
                        table.check_constraints = list;
                    }
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MSSQL CHECK 约束失败：{error}"));
            }
        }
        }

        if let Ok(result) = session.execute(
            "SELECT s.name, t.name, CAST(ep.value AS NVARCHAR(MAX)) \
             FROM sys.tables t \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.extended_properties ep \
               ON ep.major_id = t.object_id AND ep.minor_id = 0 \
             WHERE ep.name = N'MS_Description'",
            100_000,
        ) {
            for row in result.rows {
                let (Some(DbValue::Text(schema)), Some(DbValue::Text(name))) =
                    (row.first(), row.get(1))
                else {
                    continue;
                };
                let Some(comment) = row.get(2).map(DbValue::display) else {
                    continue;
                };
                if let Some(table) = metadata.tables.iter_mut().find(|table| {
                    table.name == *name && table.database.as_deref() == Some(schema.as_str())
                }) {
                    table.comment = Some(comment);
                }
            }
        }

        if let Ok(result) = session.execute(
            "SELECT s.name, t.name, c.name, CAST(ep.value AS NVARCHAR(MAX)) \
             FROM sys.columns c \
             JOIN sys.tables t ON t.object_id = c.object_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             JOIN sys.extended_properties ep \
               ON ep.major_id = c.object_id AND ep.minor_id = c.column_id \
             WHERE ep.name = N'MS_Description'",
            100_000,
        ) {
            for row in result.rows {
                let (
                    Some(DbValue::Text(schema)),
                    Some(DbValue::Text(table_name)),
                    Some(DbValue::Text(column_name)),
                    comment,
                ) = (row.first(), row.get(1), row.get(2), row.get(3))
                else {
                    continue;
                };
                let Some(comment) = comment.map(DbValue::display) else {
                    continue;
                };
                if let Some(column) = metadata
                    .tables
                    .iter_mut()
                    .find(|table| {
                        table.name == *table_name
                            && table.database.as_deref() == Some(schema.as_str())
                    })
                    .and_then(|table| {
                        table
                            .columns
                            .iter_mut()
                            .find(|column| column.name == *column_name)
                    })
                {
                    column.comment = Some(comment);
                }
            }
        }

        match session.execute(
            "SELECT s.name, t.name, tr.name, tr.is_instead_of_trigger, te.type_desc, tr.is_disabled \
             FROM sys.triggers tr \
             JOIN sys.tables t ON t.object_id = tr.parent_id \
             JOIN sys.schemas s ON s.schema_id = t.schema_id \
             LEFT JOIN sys.trigger_events te ON te.object_id = tr.object_id \
             ORDER BY s.name, t.name, tr.name, te.type_desc",
            1_000_000,
        ) {
            Ok(result) => {
                let mut triggers: HashMap<(String, String), Vec<TriggerMeta>> = HashMap::new();
                for row in result.rows {
                    let (
                        Some(DbValue::Text(schema)),
                        Some(DbValue::Text(table)),
                        Some(DbValue::Text(name)),
                    ) = (row.first(), row.get(1), row.get(2))
                    else {
                        continue;
                    };
                    let instead_of = matches!(
                        row.get(3),
                        Some(DbValue::Integer(value)) if *value != 0
                    );
                    let timing = if instead_of { "INSTEAD OF" } else { "AFTER" };
                    let event = row
                        .get(4)
                        .map(DbValue::display)
                        .filter(|event| !event.is_empty())
                        .unwrap_or_default();
                    let disabled = matches!(
                        row.get(5),
                        Some(DbValue::Integer(value)) if *value != 0
                    );
                    let list = triggers
                        .entry((schema.clone(), table.clone()))
                        .or_default();
                    if let Some(last) = list.last_mut().filter(|item| item.name == *name) {
                        if !event.is_empty() {
                            if !last.events.is_empty() {
                                last.events.push('/');
                            }
                            last.events.push_str(&event);
                        }
                    } else {
                        list.push(TriggerMeta {
                            name: name.clone(),
                            timing: timing.to_string(),
                            events: event,
                            disabled,
                        });
                    }
                }
                for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
                    let key = (
                        table.database.clone().unwrap_or_default(),
                        table.name.clone(),
                    );
                    if let Some(list) = triggers.remove(&key) {
                        table.triggers = list;
                    }
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MSSQL 触发器失败：{error}"));
            }
        }

        // `sys.objects` omits shipped system routines; use `sys.all_objects`
        // when the user explicitly asked to show system objects.
        let routine_source = if include_system {
            "sys.all_objects"
        } else {
            "sys.objects"
        };
        let routine_filter = if include_system {
            ""
        } else {
            "AND o.is_ms_shipped = 0 AND s.name <> 'sys' "
        };
        match session.execute(
            &format!(
                "SELECT s.name, o.name, o.type \
                 FROM {routine_source} o \
                 JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 WHERE o.type IN ('P', 'PC', 'FN', 'IF', 'TF', 'FS', 'FT') \
                 {routine_filter}ORDER BY s.name, o.type, o.name"
            ),
            1_000_000,
        ) {
            Ok(result) => {
                for row in result.rows {
                    let (Some(DbValue::Text(schema)), Some(DbValue::Text(name))) =
                        (row.first(), row.get(1))
                    else {
                        continue;
                    };
                    let type_code = row.get(2).map(DbValue::display).unwrap_or_default();
                    let (kind, table_valued) = match type_code.trim() {
                        "P" | "PC" => (RoutineKind::Procedure, false),
                        "IF" | "TF" | "FT" => (RoutineKind::Function, true),
                        "FN" | "FS" => (RoutineKind::Function, false),
                        _ => continue,
                    };
                    metadata.routines.push(RoutineMeta {
                        database: Some(schema.clone()),
                        schema: None,
                        name: name.clone(),
                        kind,
                        table_valued,
                    });
                }
            }
            Err(error) => {
                metadata.error = Some(format!("读取 MSSQL 例程失败：{error}"));
            }
        }

        if !include_system {
            metadata.tables.retain(|table| table.database.as_deref() != Some("sys"));
            metadata.views.retain(|view| view.database.as_deref() != Some("sys"));
            metadata
                .routines
                .retain(|routine| routine.database.as_deref() != Some("sys"));
        }
        metadata
    }

    pub fn find_table(
        &self,
        database: Option<&str>,
        schema: Option<&str>,
        name: &str,
    ) -> Option<&TableMeta> {
        self.tables.iter().chain(self.views.iter()).find(|table| {
            table.name.eq_ignore_ascii_case(name)
                && table.database.as_deref() == database
                && table.schema.as_deref() == schema
        })
    }

    /// Attaches table child objects loaded on demand to the cached table.
    pub fn apply_table_extras(
        &mut self,
        database: Option<&str>,
        schema: Option<&str>,
        name: &str,
        extras: TableExtras,
    ) -> bool {
        let Some(table) = self.tables.iter_mut().chain(self.views.iter_mut()).find(|table| {
            table.name.eq_ignore_ascii_case(name)
                && table.database.as_deref() == database
                && table.schema.as_deref() == schema
        }) else {
            return false;
        };
        table.indexes = extras.indexes;
        table.foreign_keys = extras.foreign_keys;
        table.check_constraints = extras.check_constraints;
        table.triggers = extras.triggers;
        true
    }

    #[allow(dead_code)]
    pub fn find_routine(
        &self,
        database: Option<&str>,
        schema: Option<&str>,
        name: &str,
    ) -> Option<&RoutineMeta> {
        self.routines.iter().find(|routine| {
            routine.name.eq_ignore_ascii_case(name)
                && routine.database.as_deref() == database
                && routine.schema.as_deref() == schema
        })
    }

    pub fn catalog(&self) -> Catalog {
        let to_table = |table: &TableMeta| TableInfo {
            database: table.database.clone(),
            schema: table.schema.clone().or_else(|| table.database.clone()),
            name: table.name.clone(),
            columns: table
                .columns
                .iter()
                .map(|column| ColumnInfo {
                    name: column.name.clone(),
                    data_type: column.data_type.clone(),
                    primary_key: column.primary_key,
                })
                .collect(),
            foreign_keys: table
                .foreign_keys
                .iter()
                .map(|foreign_key| dbcraft_sql::ForeignKeyInfo {
                    columns: foreign_key.columns.clone(),
                    referenced_table: foreign_key.referenced_table.clone(),
                    referenced_columns: foreign_key.referenced_columns.clone(),
                })
                .collect(),
            indexes: table
                .indexes
                .iter()
                .map(|index| dbcraft_sql::IndexInfo {
                    name: index.name.clone(),
                    columns: index.columns.clone(),
                    included: index.included.clone(),
                    unique: index.unique,
                    primary: index.primary,
                })
                .collect(),
            triggers: table
                .triggers
                .iter()
                .map(|trigger| dbcraft_sql::TriggerInfo {
                    name: trigger.name.clone(),
                    disabled: trigger.disabled,
                })
                .collect(),
            constraints: table
                .indexes
                .iter()
                .filter(|index| !index.droppable && !index.name.is_empty())
                .map(|index| index.name.clone())
                .chain(
                    table
                        .foreign_keys
                        .iter()
                        .map(|foreign_key| foreign_key.name.clone()),
                )
                .chain(
                    table
                        .check_constraints
                        .iter()
                        .map(|check| check.name.clone()),
                )
                .filter(|name| !name.is_empty())
                .collect(),
            partitions: table.partitions.clone(),
        };
        Catalog {
            tables: self.tables.iter().map(to_table).collect(),
            views: self.views.iter().map(to_table).collect(),
            routines: self
                .routines
                .iter()
                .map(|routine| dbcraft_sql::RoutineInfo {
                    database: routine.database.clone(),
                    schema: routine
                        .schema
                        .clone()
                        .or_else(|| routine.database.clone().filter(|_| self.current_schema.is_none())),
                    name: routine.name.clone(),
                    kind: match routine.kind {
                        RoutineKind::Procedure => dbcraft_sql::RoutineKind::Procedure,
                        RoutineKind::Function => dbcraft_sql::RoutineKind::Function,
                    },
                    table_valued: routine.table_valued,
                })
                .collect(),
            events: self
                .events
                .iter()
                .map(|event| dbcraft_sql::EventInfo {
                    database: event.database.clone(),
                    name: event.name.clone(),
                })
                .collect(),
            users: self.users.clone(),
            roles: self.roles.clone(),
            tablespaces: self.tablespaces.clone(),
            servers: self.servers.clone(),
            logfile_groups: self.logfile_groups.clone(),
            databases: self.databases.clone(),
            active_database: self.current_database.clone(),
            active_schema: self.current_schema.clone(),
            snippets: Vec::new(),
            system_objects: self.system_objects.clone(),
            server_version: self.server_version.clone(),
            lower_case_table_names: self.lower_case_table_names,
        }
    }
}

fn mssql_nliteral(value: &str) -> String {
    format!("N'{}'", value.replace('\'', "''"))
}

/// Loads MySQL indexes, foreign keys, CHECK constraints and triggers for one
/// table when it is expanded in the object tree.
pub(crate) fn load_mysql_table_extras(
    session: &dyn Session,
    database: &str,
    table: &str,
) -> Result<TableExtras, String> {
    let db = mysql_literal(database);
    let tb = mysql_literal(table);
    let mut extras = TableExtras::default();

    let result = session
        .execute(
            &format!(
                "SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME \
                 FROM information_schema.STATISTICS \
                 WHERE TABLE_SCHEMA = {db} AND TABLE_NAME = {tb} \
                 ORDER BY INDEX_NAME, SEQ_IN_INDEX"
            ),
            100_000,
        )
        .map_err(|error| format!("读取 MySQL 索引失败：{error}"))?;
    for row in result.rows {
        let (Some(DbValue::Text(index)), Some(column)) = (row.first(), row.get(2)) else {
            continue;
        };
        let unique = match row.get(1) {
            Some(DbValue::Integer(value)) => *value == 0,
            Some(DbValue::Text(value)) => value == "0",
            _ => false,
        };
        let primary = index.eq_ignore_ascii_case("PRIMARY");
        let column = column.display();
        if let Some(last) = extras
            .indexes
            .last_mut()
            .filter(|item| item.name == *index)
        {
            last.columns.push(column);
        } else {
            extras.indexes.push(IndexMeta {
                name: index.clone(),
                unique,
                primary,
                droppable: !primary,
                columns: vec![column],
                included: Vec::new(),
                filter: None,
            });
        }
    }
    extras.indexes.sort_by(|left, right| left.name.cmp(&right.name));

    let result = session
        .execute(
            &format!(
                "SELECT k.CONSTRAINT_NAME, k.COLUMN_NAME, k.REFERENCED_TABLE_NAME, \
                        k.REFERENCED_COLUMN_NAME, r.DELETE_RULE, r.UPDATE_RULE \
                 FROM information_schema.KEY_COLUMN_USAGE k \
                 JOIN information_schema.REFERENTIAL_CONSTRAINTS r \
                   ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA \
                  AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME \
                  AND r.TABLE_NAME = k.TABLE_NAME \
                 WHERE k.TABLE_SCHEMA = {db} AND k.TABLE_NAME = {tb} \
                   AND k.REFERENCED_TABLE_NAME IS NOT NULL \
                 ORDER BY k.CONSTRAINT_NAME, k.ORDINAL_POSITION"
            ),
            100_000,
        )
        .map_err(|error| format!("读取 MySQL 外键失败：{error}"))?;
    for row in result.rows {
        let (
            Some(DbValue::Text(constraint)),
            Some(column),
            Some(referenced_table),
            Some(referenced_column),
        ) = (row.first(), row.get(1), row.get(2), row.get(3))
        else {
            continue;
        };
        let on_delete = row.get(4).map(DbValue::display).unwrap_or_default();
        let on_update = row.get(5).map(DbValue::display).unwrap_or_default();
        if let Some(last) = extras
            .foreign_keys
            .last_mut()
            .filter(|item| item.name == *constraint)
        {
            last.columns.push(column.display());
            last.referenced_columns.push(referenced_column.display());
        } else {
            extras.foreign_keys.push(ForeignKeyMeta {
                name: constraint.clone(),
                columns: vec![column.display()],
                referenced_table: referenced_table.display(),
                referenced_columns: vec![referenced_column.display()],
                on_delete,
                on_update,
            });
        }
    }
    extras
        .foreign_keys
        .sort_by(|left, right| left.name.cmp(&right.name));

    let result = session
        .execute(
            &format!(
                "SELECT tc.CONSTRAINT_NAME, cc.CHECK_CLAUSE \
                 FROM information_schema.TABLE_CONSTRAINTS tc \
                 JOIN information_schema.CHECK_CONSTRAINTS cc \
                   ON cc.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA \
                  AND cc.CONSTRAINT_NAME = tc.CONSTRAINT_NAME \
                 WHERE tc.CONSTRAINT_TYPE = 'CHECK' \
                   AND tc.TABLE_SCHEMA = {db} AND tc.TABLE_NAME = {tb} \
                 ORDER BY tc.CONSTRAINT_NAME"
            ),
            100_000,
        )
        .map_err(|error| format!("读取 MySQL CHECK 约束失败：{error}"))?;
    for row in result.rows {
        let Some(DbValue::Text(name)) = row.first() else {
            continue;
        };
        extras.check_constraints.push(CheckMeta {
            name: name.clone(),
            expression: row.get(1).map(DbValue::display).unwrap_or_default(),
        });
    }

    let result = session
        .execute(
            &format!(
                "SELECT TRIGGER_NAME, ACTION_TIMING, EVENT_MANIPULATION \
                 FROM information_schema.TRIGGERS \
                 WHERE TRIGGER_SCHEMA = {db} AND EVENT_OBJECT_TABLE = {tb} \
                 ORDER BY TRIGGER_NAME, EVENT_MANIPULATION"
            ),
            100_000,
        )
        .map_err(|error| format!("读取 MySQL 触发器失败：{error}"))?;
    for row in result.rows {
        let Some(DbValue::Text(name)) = row.first() else {
            continue;
        };
        let timing = row.get(1).map(DbValue::display).unwrap_or_default();
        let event = row.get(2).map(DbValue::display).unwrap_or_default();
        if let Some(last) = extras.triggers.last_mut().filter(|item| item.name == *name) {
            if !event.is_empty() && !last.events.split('/').any(|item| item == event.as_str())
            {
                if !last.events.is_empty() {
                    last.events.push('/');
                }
                last.events.push_str(&event);
            }
            if last.timing.is_empty() {
                last.timing = timing;
            }
        } else {
            extras.triggers.push(TriggerMeta {
                name: name.clone(),
                timing,
                events: event,
                disabled: false,
            });
        }
    }
    Ok(extras)
}

/// Loads MSSQL indexes, foreign keys, CHECK constraints and triggers for one
/// table when it is expanded in the object tree.
pub(crate) fn load_mssql_table_extras(
    session: &dyn Session,
    database: &str,
    schema: Option<&str>,
    table: &str,
) -> Result<TableExtras, String> {
    session
        .execute(&format!("USE {}", quote_mssql(database)), 1)
        .map_err(|error| format!("切换到数据库 {database} 失败：{error}"))?;
    let schema = schema.unwrap_or("dbo");
    let schema_lit = mssql_nliteral(schema);
    let table_lit = mssql_nliteral(table);
    let mut extras = TableExtras::default();

    let result = session
        .execute(
            &format!(
                "SELECT s.name, t.name, i.name, i.is_unique, c.name, i.is_primary_key, \
                        i.is_unique_constraint, ic.is_included_column, i.filter_definition \
                 FROM sys.tables t \
                 JOIN sys.schemas s ON s.schema_id = t.schema_id \
                 JOIN sys.indexes i ON i.object_id = t.object_id \
                 JOIN sys.index_columns ic \
                   ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
                 JOIN sys.columns c \
                   ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
                 WHERE s.name = {schema_lit} AND t.name = {table_lit} \
                   AND i.name IS NOT NULL \
                 ORDER BY i.name, ic.is_included_column, ic.key_ordinal, ic.index_column_id"
            ),
            100_000,
        )
        .map_err(|error| format!("读取 MSSQL 索引失败：{error}"))?;
    for row in result.rows {
        let (Some(DbValue::Text(_)), Some(DbValue::Text(_)), Some(DbValue::Text(index)), Some(column)) =
            (row.first(), row.get(1), row.get(2), row.get(4))
        else {
            continue;
        };
        let unique = matches!(row.get(3), Some(DbValue::Integer(value)) if *value != 0);
        let primary = matches!(row.get(5), Some(DbValue::Integer(value)) if *value != 0);
        let unique_constraint =
            matches!(row.get(6), Some(DbValue::Integer(value)) if *value != 0);
        let included = matches!(row.get(7), Some(DbValue::Integer(value)) if *value != 0);
        let filter = row
            .get(8)
            .map(DbValue::display)
            .filter(|value| !value.trim().is_empty());
        let column = column.display();
        if let Some(last) = extras.indexes.last_mut().filter(|item| item.name == *index) {
            if included {
                last.included.push(column);
            } else {
                last.columns.push(column);
            }
            if last.filter.is_none() {
                last.filter = filter;
            }
        } else {
            extras.indexes.push(IndexMeta {
                name: index.clone(),
                unique,
                primary,
                droppable: !primary && !unique_constraint,
                columns: if included { Vec::new() } else { vec![column.clone()] },
                included: if included { vec![column] } else { Vec::new() },
                filter,
            });
        }
    }
    extras.indexes.sort_by(|left, right| left.name.cmp(&right.name));

    let result = session
        .execute(
            &format!(
                "SELECT fk.name, pc.name, rs.name, rt.name, rc.name, \
                        fk.delete_referential_action_desc, fk.update_referential_action_desc \
                 FROM sys.foreign_keys fk \
                 JOIN sys.tables pt ON pt.object_id = fk.parent_object_id \
                 JOIN sys.schemas ps ON ps.schema_id = pt.schema_id \
                 JOIN sys.foreign_key_columns fkc ON fkc.constraint_object_id = fk.object_id \
                 JOIN sys.columns pc \
                   ON pc.object_id = fkc.parent_object_id AND pc.column_id = fkc.parent_column_id \
                 JOIN sys.tables rt ON rt.object_id = fk.referenced_object_id \
                 JOIN sys.schemas rs ON rs.schema_id = rt.schema_id \
                 JOIN sys.columns rc \
                   ON rc.object_id = fkc.referenced_object_id AND rc.column_id = fkc.referenced_column_id \
                 WHERE ps.name = {schema_lit} AND pt.name = {table_lit} \
                 ORDER BY fk.name, fkc.constraint_column_id"
            ),
            100_000,
        )
        .map_err(|error| format!("读取 MSSQL 外键失败：{error}"))?;
    for row in result.rows {
        let (
            Some(DbValue::Text(constraint)),
            Some(column),
            Some(referenced_schema),
            Some(referenced_table),
            Some(referenced_column),
        ) = (row.first(), row.get(1), row.get(2), row.get(3), row.get(4))
        else {
            continue;
        };
        let on_delete = row.get(5).map(DbValue::display).unwrap_or_default();
        let on_update = row.get(6).map(DbValue::display).unwrap_or_default();
        let referenced_table = format!(
            "{}.{}",
            referenced_schema.display(),
            referenced_table.display()
        );
        if let Some(last) = extras
            .foreign_keys
            .last_mut()
            .filter(|item| item.name == *constraint)
        {
            last.columns.push(column.display());
            last.referenced_columns.push(referenced_column.display());
        } else {
            extras.foreign_keys.push(ForeignKeyMeta {
                name: constraint.clone(),
                columns: vec![column.display()],
                referenced_table,
                referenced_columns: vec![referenced_column.display()],
                on_delete,
                on_update,
            });
        }
    }
    extras
        .foreign_keys
        .sort_by(|left, right| left.name.cmp(&right.name));

    let result = session
        .execute(
            &format!(
                "SELECT ck.name, ck.definition \
                 FROM sys.check_constraints ck \
                 JOIN sys.tables t ON t.object_id = ck.parent_object_id \
                 JOIN sys.schemas s ON s.schema_id = t.schema_id \
                 WHERE s.name = {schema_lit} AND t.name = {table_lit} \
                 ORDER BY ck.name"
            ),
            100_000,
        )
        .map_err(|error| format!("读取 MSSQL CHECK 约束失败：{error}"))?;
    for row in result.rows {
        let Some(DbValue::Text(name)) = row.first() else {
            continue;
        };
        extras.check_constraints.push(CheckMeta {
            name: name.clone(),
            expression: row.get(1).map(DbValue::display).unwrap_or_default(),
        });
    }

    let result = session
        .execute(
            &format!(
                "SELECT tr.name, tr.is_instead_of_trigger, te.type_desc, tr.is_disabled \
                 FROM sys.triggers tr \
                 JOIN sys.tables t ON t.object_id = tr.parent_id \
                 JOIN sys.schemas s ON s.schema_id = t.schema_id \
                 LEFT JOIN sys.trigger_events te ON te.object_id = tr.object_id \
                 WHERE s.name = {schema_lit} AND t.name = {table_lit} \
                 ORDER BY tr.name, te.type_desc"
            ),
            100_000,
        )
        .map_err(|error| format!("读取 MSSQL 触发器失败：{error}"))?;
    for row in result.rows {
        let Some(DbValue::Text(name)) = row.first() else {
            continue;
        };
        let instead_of = matches!(row.get(1), Some(DbValue::Integer(value)) if *value != 0);
        let timing = if instead_of { "INSTEAD OF" } else { "AFTER" };
        let event = row
            .get(2)
            .map(DbValue::display)
            .filter(|event| !event.is_empty())
            .unwrap_or_default();
        let disabled = matches!(row.get(3), Some(DbValue::Integer(value)) if *value != 0);
        if let Some(last) = extras.triggers.last_mut().filter(|item| item.name == *name) {
            if !event.is_empty() {
                if !last.events.is_empty() {
                    last.events.push('/');
                }
                last.events.push_str(&event);
            }
        } else {
            extras.triggers.push(TriggerMeta {
                name: name.clone(),
                timing: timing.to_string(),
                events: event,
                disabled,
            });
        }
    }
    Ok(extras)
}

fn db_integer(value: Option<&DbValue>) -> Option<i64> {
    match value {
        Some(DbValue::Integer(value)) => Some(*value),
        Some(DbValue::Text(value)) => value.trim().parse().ok(),
        _ => None,
    }
}

fn db_bool(value: Option<&DbValue>) -> bool {
    match value {
        Some(DbValue::Integer(value)) => *value != 0,
        Some(DbValue::Text(value)) => {
            value == "1" || value.eq_ignore_ascii_case("true")
        }
        _ => false,
    }
}

fn db_text(value: Option<&DbValue>) -> String {
    match value {
        Some(DbValue::Text(value)) => value.trim().to_string(),
        _ => String::new(),
    }
}

/// Loads database list plus accessibility/state/mirroring information for the
/// object tree, matching reference `MssqlSession.databases()`:
/// - accessible online databases + all non-ONLINE databases + current database;
/// - mirroring details are best-effort so permission/version failures only
///   degrade mirroring info without losing the database list.
fn load_mssql_database_infos(
    session: &dyn Session,
    _filter: &str,
) -> Vec<DatabaseInfo> {
    let base = session
        .execute(
            "SELECT d.name, d.state_desc, \
                    CASE WHEN HAS_DBACCESS(d.name) = 1 THEN 1 ELSE 0 END, \
                    d.is_read_only, d.is_in_standby \
             FROM sys.databases d \
             WHERE d.name = DB_NAME() \
                OR HAS_DBACCESS(d.name) = 1 \
                OR d.state <> 0 \
             ORDER BY d.name",
            10_000,
        )
        .or_else(|_| {
            session.execute(
                "SELECT name, state_desc, \
                        CASE WHEN HAS_DBACCESS(name) = 1 THEN 1 ELSE 0 END, \
                        is_read_only, is_in_standby \
                 FROM sys.databases \
                 WHERE name = DB_NAME() \
                    OR HAS_DBACCESS(name) = 1 \
                    OR state <> 0 \
                 ORDER BY name",
                10_000,
            )
        });
    let Ok(result) = base else {
        return Vec::new();
    };
    let mut infos: Vec<DatabaseInfo> = Vec::new();
    for row in result.rows {
        let Some(name) = row.first().map(DbValue::display) else {
            continue;
        };
        let name = name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let state = normalize_mssql_state(&row.get(1).map(DbValue::display).unwrap_or_default());
        let has_access = db_bool(row.get(2));
        let read_only = db_bool(row.get(3)) || db_bool(row.get(4));
        let accessible = state == "ONLINE" && has_access;
        infos.push(DatabaseInfo {
            name,
            accessible,
            state,
            read_only,
            mirror_role: String::new(),
            mirror_state: String::new(),
            mirror_safety_level: String::new(),
            mirror_partner: String::new(),
            mirror_witness: String::new(),
            mirror_witness_state: String::new(),
            availability_group: String::new(),
            sync_state: String::new(),
        });
    }

    // Enhanced mirroring details; silently degrade when unavailable.
    if let Ok(result) = session.execute(
        "SELECT d.name, m.mirroring_role, m.mirroring_state, \
                m.mirroring_safety_level, m.mirroring_partner_name, \
                m.mirroring_witness_name, m.mirroring_witness_state \
         FROM sys.database_mirroring m \
         JOIN sys.databases d ON d.database_id = m.database_id",
        10_000,
    ) {
        for row in result.rows {
            let name = db_text(row.first());
            let Some(info) = infos
                .iter_mut()
                .find(|info| info.name.eq_ignore_ascii_case(&name))
            else {
                continue;
            };
            let role = match db_integer(row.get(1)) {
                Some(1) => "principal",
                Some(2) => "mirror",
                _ => "",
            };
            let mirror_state = match db_integer(row.get(2)) {
                Some(0) => "suspended",
                Some(1) => "disconnected",
                Some(2) => "synchronizing",
                Some(3) => "pending_failover",
                Some(4) => "synchronized",
                Some(5) => "unknown",
                _ => "",
            };
            // Reference only treats mirroring as present when both role and
            // state are known.
            if role.is_empty() || mirror_state.is_empty() {
                continue;
            }
            info.mirror_role = role.to_string();
            info.mirror_state = mirror_state.to_string();
            info.mirror_safety_level = match db_integer(row.get(3)) {
                Some(1) => "off",
                Some(2) => "full",
                _ => "unknown",
            }
            .to_string();
            info.mirror_partner = db_text(row.get(4));
            info.mirror_witness = db_text(row.get(5));
            info.mirror_witness_state = match db_integer(row.get(6)) {
                Some(0) => "unknown",
                Some(1) => "connected",
                Some(2) => "disconnected",
                _ => "",
            }
            .to_string();
        }
    }

    // Availability-group details are an extra tooltip hint; ignore failures.
    if let Ok(result) = session.execute(
        "SELECT d.name, ag.name, ars.synchronization_state_desc \
         FROM sys.databases d \
         JOIN sys.dm_hadr_database_replica_states ars \
           ON ars.database_id = d.database_id AND ars.is_local = 1 \
         JOIN sys.availability_replicas ar ON ar.replica_id = ars.replica_id \
         JOIN sys.availability_groups ag ON ag.group_id = ar.group_id",
        10_000,
    ) {
        for row in result.rows {
            let name = db_text(row.first());
            let Some(info) = infos
                .iter_mut()
                .find(|info| info.name.eq_ignore_ascii_case(&name))
            else {
                continue;
            };
            info.availability_group = db_text(row.get(1));
            info.sync_state = db_text(row.get(2));
        }
    }
    infos
}

fn load_mssql_database_status(
    session: &dyn Session,
    filter: &str,
) -> HashMap<String, String> {
    let query = format!(
        "SELECT d.name, d.state_desc, d.is_read_only, \
                COALESCE(m.mirroring_role_desc, ''), COALESCE(m.mirroring_state_desc, ''), \
                COALESCE(ag.name, ''), COALESCE(ars.synchronization_state_desc, '') \
         FROM sys.databases d \
         LEFT JOIN sys.database_mirroring m ON m.database_id = d.database_id \
         LEFT JOIN sys.dm_hadr_database_replica_states ars \
           ON ars.database_id = d.database_id AND ars.is_local = 1 \
         LEFT JOIN sys.availability_replicas ar ON ar.replica_id = ars.replica_id \
         LEFT JOIN sys.availability_groups ag ON ag.group_id = ar.group_id \
         WHERE d.state = 0 AND HAS_DBACCESS(d.name) = 1 AND {filter} \
         ORDER BY d.database_id"
    );
    let result = session.execute(&query, 10_000).or_else(|_| {
        session.execute(
            &format!(
                "SELECT name, state_desc, is_read_only, '', '', '', '' \
                 FROM sys.databases \
                 WHERE state = 0 AND HAS_DBACCESS(name) = 1 AND {filter} \
                 ORDER BY database_id"
            ),
            10_000,
        )
    });
    let Ok(result) = result else {
        return HashMap::new();
    };
    let mut status = HashMap::new();
    for row in result.rows {
        let Some(name) = row.first().map(DbValue::display) else {
            continue;
        };
        if name.trim().is_empty() {
            continue;
        }
        let state = row.get(1).map(DbValue::display).unwrap_or_default();
        let read_only = matches!(row.get(2), Some(DbValue::Integer(value)) if *value != 0)
            || row
                .get(2)
                .map(DbValue::display)
                .is_some_and(|value| value.eq_ignore_ascii_case("true"));
        let mirror_role = mssql_text_or_empty(row.get(3));
        let mirror_state = mssql_text_or_empty(row.get(4));
        let ag_name = mssql_text_or_empty(row.get(5));
        let sync_state = mssql_text_or_empty(row.get(6));
        let label = mssql_database_status_label(
            &state,
            read_only,
            &mirror_role,
            &mirror_state,
            &ag_name,
            &sync_state,
        );
        if !label.is_empty() {
            status.insert(name, label);
        }
    }
    status
}

fn mssql_text_or_empty(value: Option<&DbValue>) -> String {
    match value {
        Some(DbValue::Text(text)) => text.clone(),
        _ => String::new(),
    }
}

fn translate_mssql_status(value: &str) -> String {
    match value.trim().to_ascii_uppercase().as_str() {
        "PRINCIPAL" => "主体",
        "MIRROR" => "镜像",
        "SYNCHRONIZED" => "已同步",
        "SYNCHRONIZING" => "同步中",
        "SUSPENDED" => "已挂起",
        "PENDING_FAILOVER" => "等待故障转移",
        "DISCONNECTED" => "已断开",
        "RESTORING" => "正在还原",
        "NOT SYNCHRONIZING" => "未同步",
        "RECOVERY_PENDING" => "恢复挂起",
        "SUSPECT" => "可疑",
        "OFFLINE" => "离线",
        "ONLINE" => "在线",
        _ => "",
    }
    .to_string()
}

#[allow(clippy::too_many_arguments)]
fn mssql_database_status_label(
    state: &str,
    read_only: bool,
    mirror_role: &str,
    mirror_state: &str,
    ag_name: &str,
    sync_state: &str,
) -> String {
    let mut parts = Vec::new();
    let role = translate_mssql_status(mirror_role);
    let mirror = translate_mssql_status(mirror_state);
    if !role.is_empty() || !mirror.is_empty() {
        parts.push(
            [role, mirror]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("，"),
        );
    }
    if !ag_name.trim().is_empty() {
        let sync = translate_mssql_status(sync_state);
        let suffix = if sync.is_empty() {
            String::new()
        } else {
            format!("，{sync}")
        };
        parts.push(format!("可用性组 {}{suffix}", ag_name.trim()));
    }
    if read_only {
        parts.push("只读".into());
    }
    if !state.trim().is_empty() && !state.eq_ignore_ascii_case("ONLINE") {
        let translated = translate_mssql_status(state);
        parts.push(if translated.is_empty() {
            state.trim().to_string()
        } else {
            translated
        });
    }
    parts.join("；")
}

fn mssql_column_type(
    base: &str,
    character_length: Option<&DbValue>,
    precision: Option<&DbValue>,
    scale: Option<&DbValue>,
) -> String {
    let lower = base.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "char" | "varchar" | "nchar" | "nvarchar" | "binary" | "varbinary"
    ) && let Some(length) = numeric_value(character_length)
    {
        return if length < 0 {
            format!("{base}(max)")
        } else {
            format!("{base}({length})")
        };
    }
    if matches!(lower.as_str(), "decimal" | "numeric")
        && let (Some(precision), Some(scale)) = (numeric_value(precision), numeric_value(scale))
    {
        return format!("{base}({precision},{scale})");
    }
    base.to_string()
}

fn numeric_value(value: Option<&DbValue>) -> Option<i64> {
    match value {
        Some(DbValue::Integer(value)) => Some(*value),
        Some(DbValue::Text(value)) => value.parse().ok(),
        _ => None,
    }
}

/// Reads the `BEFORE`/`AFTER`/`INSTEAD OF` timing and firing event out of a
/// SQLite trigger definition. SQLite does not record either in a catalog
/// column, so the header is the only source.
fn sqlite_trigger_header(sql: &str) -> (String, String) {
    let header = sql
        .split_whitespace()
        .take_while(|word| !word.eq_ignore_ascii_case("ON"))
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    let words: Vec<&str> = header.split_whitespace().collect();
    let timing = if words.windows(2).any(|pair| pair == ["INSTEAD", "OF"]) {
        "INSTEAD OF"
    } else if words.contains(&"BEFORE") {
        "BEFORE"
    } else if words.contains(&"AFTER") {
        "AFTER"
    } else {
        ""
    };
    let events = ["DELETE", "INSERT", "UPDATE"]
        .into_iter()
        .filter(|event| words.contains(event))
        .collect::<Vec<_>>()
        .join("/");
    (timing.to_string(), events)
}

fn load_columns(session: &SqliteSession, table: &str) -> Vec<ColumnMeta> {
    let sql = format!("PRAGMA table_info({})", quote_identifier(table));
    let Ok(result) = session.execute(&sql, 10_000) else {
        return Vec::new();
    };
    result
        .rows
        .into_iter()
        .filter_map(|row| {
            let name = match row.get(1)? {
                DbValue::Text(value) => value.clone(),
                _ => return None,
            };
            let data_type = match row.get(2)? {
                DbValue::Text(value) => value.clone(),
                _ => String::new(),
            };
            let primary_key = matches!(row.get(5), Some(DbValue::Integer(value)) if *value != 0);
            let not_null = matches!(row.get(3), Some(DbValue::Integer(value)) if *value != 0);
            let default_value = match row.get(4) {
                Some(DbValue::Text(value)) => Some(value.clone()),
                _ => None,
            };
            Some(ColumnMeta {
                name,
                data_type,
                primary_key,
                not_null,
                auto_increment: false,
                default_value,
                computed: None,
                comment: None,
                collation: None,
                persisted: false,
            })
        })
        .collect()
}

fn load_sqlite_indexes(session: &SqliteSession, table: &str) -> Vec<IndexMeta> {
    let sql = format!("PRAGMA index_list({})", quote_identifier(table));
    let Ok(result) = session.execute(&sql, 10_000) else {
        return Vec::new();
    };
    let mut indexes = Vec::new();
    for row in result.rows {
        let Some(DbValue::Text(name)) = row.get(1) else {
            continue;
        };
        // Only indexes created explicitly with CREATE INDEX are droppable;
        // primary-key and UNIQUE-constraint indexes are owned by the schema.
        let origin = match row.get(3) {
            Some(DbValue::Text(value)) => value.as_str(),
            _ => "",
        };
        if origin != "c" {
            continue;
        }
        let unique = matches!(row.get(2), Some(DbValue::Integer(value)) if *value != 0);
        indexes.push(IndexMeta {
            name: name.clone(),
            unique,
            primary: false,
            droppable: true,
            columns: load_sqlite_index_columns(session, name),
            included: Vec::new(),
            filter: None,
        });
    }
    indexes.sort_by(|left, right| left.name.cmp(&right.name));
    indexes
}

fn load_sqlite_index_columns(session: &SqliteSession, index: &str) -> Vec<String> {
    let sql = format!("PRAGMA index_info({})", quote_identifier(index));
    let Ok(result) = session.execute(&sql, 10_000) else {
        return Vec::new();
    };
    result
        .rows
        .into_iter()
        .filter_map(|row| match row.get(2) {
            Some(DbValue::Text(name)) => Some(name.clone()),
            _ => None,
        })
        .collect()
}

fn load_sqlite_foreign_keys(session: &SqliteSession, table: &str) -> Vec<ForeignKeyMeta> {
    let sql = format!("PRAGMA foreign_key_list({})", quote_identifier(table));
    let Ok(result) = session.execute(&sql, 10_000) else {
        return Vec::new();
    };
    let mut keys: Vec<(i64, ForeignKeyMeta)> = Vec::new();
    for row in result.rows {
        let Some(DbValue::Integer(id)) = row.first() else {
            continue;
        };
        let referenced_table = row.get(2).map(DbValue::display).unwrap_or_default();
        let column = row.get(3).map(DbValue::display).unwrap_or_default();
        let referenced_column = row.get(4).map(DbValue::display).unwrap_or_default();
        let on_update = row.get(5).map(DbValue::display).unwrap_or_default();
        let on_delete = row.get(6).map(DbValue::display).unwrap_or_default();
        if let Some((_, key)) = keys.iter_mut().find(|(key_id, _)| key_id == id) {
            key.columns.push(column);
            key.referenced_columns.push(referenced_column);
        } else {
            keys.push((
                *id,
                ForeignKeyMeta {
                    name: format!("fk_{table}_{id}"),
                    columns: vec![column],
                    referenced_table,
                    referenced_columns: vec![referenced_column],
                    on_delete,
                    on_update,
                },
            ));
        }
    }
    keys.into_iter().map(|(_, key)| key).collect()
}

pub fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

pub fn quote_mssql(identifier: &str) -> String {
    format!("[{}]", identifier.replace(']', "]]"))
}

/// A `CREATE TABLE` statement derived from MSSQL metadata. Computed columns
/// keep their expression; indexes and foreign keys are emitted separately by
/// the database exporter.
pub fn mssql_create_table_ddl(table: &TableMeta) -> String {
    let mut lines = Vec::new();
    for column in &table.columns {
        if let Some(expression) = &column.computed {
            let mut line = format!("    {} AS {}", quote_mssql(&column.name), expression);
            if column.persisted {
                line.push_str(" PERSISTED");
            }
            lines.push(line);
            continue;
        }
        let mut line = format!(
            "    {} {}",
            quote_mssql(&column.name),
            column.data_type
        );
        if let Some(collation) = column
            .collation
            .as_deref()
            .map(str::trim)
            .filter(|collation| !collation.is_empty())
        {
            line.push_str(&format!(" COLLATE {collation}"));
        }
        if column.auto_increment {
            line.push_str(" IDENTITY(1,1)");
        }
        line.push_str(if column.not_null {
            " NOT NULL"
        } else {
            " NULL"
        });
        if let Some(default) = &column.default_value {
            line.push_str(&format!(" DEFAULT {default}"));
        }
        lines.push(line);
    }
    let primary_key = table
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| quote_mssql(&column.name))
        .collect::<Vec<_>>();
    if !primary_key.is_empty() {
        lines.push(format!("    PRIMARY KEY ({})", primary_key.join(", ")));
    }
    for check in &table.check_constraints {
        let expression = check.expression.trim();
        let expression = if expression.starts_with('(') {
            expression.to_string()
        } else {
            format!("({expression})")
        };
        lines.push(format!(
            "    CONSTRAINT {} CHECK {expression}",
            quote_mssql(&check.name)
        ));
    }
    format!(
        "CREATE TABLE {} (\n{}\n);",
        mssql_qualified(table.schema.as_deref(), &table.name),
        lines.join(",\n")
    )
}

/// `sp_addextendedproperty` statements for table / column `MS_Description`
/// comments, so restored databases keep their comments.
pub fn mssql_extended_property_ddl(table: &TableMeta) -> Vec<String> {
    fn nstring(value: &str) -> String {
        format!("N'{}'", value.replace('\'', "''"))
    }
    let schema = table.schema.as_deref().filter(|value| !value.is_empty()).unwrap_or("dbo");
    let level0 = format!("@level0type=N'SCHEMA', @level0name={}", nstring(schema));
    let level1 = format!("@level1type=N'TABLE', @level1name={}", nstring(&table.name));
    let mut statements = Vec::new();
    if let Some(comment) = table
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|comment| !comment.is_empty())
    {
        statements.push(format!(
            "EXEC sys.sp_addextendedproperty @name=N'MS_Description', \
             @value={}, {level0}, {level1};",
            nstring(comment)
        ));
    }
    for column in &table.columns {
        let Some(comment) = column
            .comment
            .as_deref()
            .map(str::trim)
            .filter(|comment| !comment.is_empty())
        else {
            continue;
        };
        statements.push(format!(
            "EXEC sys.sp_addextendedproperty @name=N'MS_Description', \
             @value={}, {level0}, {level1}, \
             @level2type=N'COLUMN', @level2name={};",
            nstring(comment),
            nstring(&column.name)
        ));
    }
    statements
}

pub fn mssql_qualified(schema: Option<&str>, name: &str) -> String {
    let name = quote_mssql(name);
    match schema.filter(|schema| !schema.is_empty()) {
        Some(schema) => format!("{}.{}", quote_mssql(schema), name),
        None => name,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use dbcraft_core::{DbError, QueryResult};

    use super::*;

    struct FakeMysql;

    impl Session for FakeMysql {
        fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
            let rows = if sql.starts_with("SELECT DATABASE()") {
                vec![vec![DbValue::Text("dbcraft_test".into())]]
            } else if sql.starts_with("SELECT SCHEMA_NAME") {
                vec![
                    vec![DbValue::Text("analytics".into())],
                    vec![DbValue::Text("dbcraft_test".into())],
                ]
            } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE") {
                vec![
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("active_users".into()),
                        DbValue::Text("VIEW".into()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("orders".into()),
                        DbValue::Text("BASE TABLE".into()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("BASE TABLE".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME") {
                vec![
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("active_users".into()),
                        DbValue::Text("id".into()),
                        DbValue::Text("bigint".into()),
                        DbValue::Text("YES".into()),
                        DbValue::Text(String::new()),
                        DbValue::Text("0".into()),
                        DbValue::Text(String::new()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("orders".into()),
                        DbValue::Text("id".into()),
                        DbValue::Text("bigint".into()),
                        DbValue::Text("NO".into()),
                        DbValue::Text("PRI".into()),
                        DbValue::Null,
                        DbValue::Text("auto_increment".into()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("orders".into()),
                        DbValue::Text("user_id".into()),
                        DbValue::Text("bigint".into()),
                        DbValue::Text("NO".into()),
                        DbValue::Text("MUL".into()),
                        DbValue::Null,
                        DbValue::Text(String::new()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("id".into()),
                        DbValue::Text("bigint unsigned".into()),
                        DbValue::Text("NO".into()),
                        DbValue::Text("PRI".into()),
                        DbValue::Null,
                        DbValue::Text("auto_increment".into()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("name".into()),
                        DbValue::Text("varchar(100)".into()),
                        DbValue::Text("NO".into()),
                        DbValue::Text(String::new()),
                        DbValue::Null,
                        DbValue::Text(String::new()),
                    ],
                ]
            } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, INDEX_NAME") {
                vec![
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("orders".into()),
                        DbValue::Text("idx_user".into()),
                        DbValue::Integer(1),
                        DbValue::Text("user_id".into()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("PRIMARY".into()),
                        DbValue::Integer(0),
                        DbValue::Text("id".into()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("idx_name".into()),
                        DbValue::Integer(1),
                        DbValue::Text("name".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT k.TABLE_SCHEMA") {
                vec![vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("orders".into()),
                    DbValue::Text("fk_user".into()),
                    DbValue::Text("user_id".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("id".into()),
                    DbValue::Text("CASCADE".into()),
                    DbValue::Text("RESTRICT".into()),
                ]]
            } else if sql.starts_with("SELECT tc.TABLE_SCHEMA") {
                vec![vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("chk_users_name".into()),
                    DbValue::Text("(`name` <> '')".into()),
                ]]
            } else if sql.starts_with("SELECT TRIGGER_SCHEMA") {
                vec![vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("orders".into()),
                    DbValue::Text("trg_orders_ai".into()),
                    DbValue::Text("AFTER".into()),
                    DbValue::Text("INSERT".into()),
                ]]
            } else if sql.starts_with("SELECT ROUTINE_SCHEMA") {
                vec![
                    vec![
                        DbValue::Text("analytics".into()),
                        DbValue::Text("sp_refresh".into()),
                        DbValue::Text("PROCEDURE".into()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("fn_double".into()),
                        DbValue::Text("FUNCTION".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, PARTITION_NAME") {
                vec![
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("orders".into()),
                        DbValue::Text("p_2024".into()),
                    ],
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("orders".into()),
                        DbValue::Text("p_2025".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT EVENT_SCHEMA") {
                vec![
                    vec![
                        DbValue::Text("dbcraft_test".into()),
                        DbValue::Text("ev_cleanup".into()),
                    ],
                    vec![
                        DbValue::Text("analytics".into()),
                        DbValue::Text("ev_rollup".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT User, Host") {
                vec![
                    vec![
                        DbValue::Text("alice".into()),
                        DbValue::Text("%".into()),
                    ],
                    vec![
                        DbValue::Text("root".into()),
                        DbValue::Text("localhost".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT DISTINCT FROM_USER") {
                vec![vec![
                    DbValue::Text("report_reader".into()),
                    DbValue::Text("%".into()),
                ]]
            } else if sql.starts_with("SELECT NAME FROM information_schema.INNODB_TABLESPACES") {
                vec![
                    vec![DbValue::Text("ts_orders".into())],
                    vec![DbValue::Text("dbcraft_test/orders".into())],
                    vec![DbValue::Text("innodb_system".into())],
                ]
            } else if sql.starts_with("SELECT Server_name") {
                vec![vec![DbValue::Text("srv_report".into())]]
            } else if sql.starts_with("SELECT DISTINCT LOGFILE_GROUP_NAME") {
                vec![vec![DbValue::Text("lg_data".into())]]
            } else {
                Vec::new()
            };
            Ok(QueryResult {
                columns: Vec::new(),
                rows,
                affected_rows: None,
                elapsed: Duration::ZERO,
                truncated: false,
            })
        }

        fn interrupt(&self) {}
    }

    #[test]
    fn builds_mysql_schema_filters() {
        assert_eq!(
            schema_filter("TABLE_SCHEMA", false),
            "TABLE_SCHEMA NOT IN ('information_schema','mysql','performance_schema','sys')"
        );
        assert_eq!(schema_filter("TABLE_SCHEMA", true), "1 = 1");
    }

    #[test]
    fn loads_mysql_databases_tables_views_and_columns() {
        let metadata = Metadata::load_mysql(&FakeMysql, false);
        assert_eq!(metadata.databases, vec!["analytics", "dbcraft_test"]);
        assert_eq!(metadata.current_database.as_deref(), Some("dbcraft_test"));
        assert_eq!(metadata.tables.len(), 2);
        assert_eq!(metadata.views.len(), 1);
        let users = metadata.find_table(Some("dbcraft_test"), None, "users").unwrap();
        assert_eq!(users.database.as_deref(), Some("dbcraft_test"));
        assert_eq!(users.columns.len(), 2);
        assert!(users.columns[0].primary_key);
        assert!(users.columns[0].not_null);
        assert!(users.columns[0].auto_increment);
        assert_eq!(users.columns[0].data_type, "bigint unsigned");
        assert_eq!(users.indexes.len(), 2);
        assert!(users.indexes[0].unique);
        assert!(users.indexes[0].primary);
        assert_eq!(users.indexes[0].columns, vec!["id"]);
        assert!(!users.indexes[1].unique);
        assert_eq!(metadata.views[0].name, "active_users");
        assert_eq!(metadata.views[0].columns.len(), 1);
        assert_eq!(
            metadata.views[0].columns[0].default_value.as_deref(),
            Some("0")
        );
        let orders = metadata.find_table(Some("dbcraft_test"), None, "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
        assert_eq!(orders.foreign_keys[0].name, "fk_user");
        assert_eq!(orders.foreign_keys[0].columns, vec!["user_id"]);
        assert_eq!(orders.foreign_keys[0].referenced_table, "users");
        assert_eq!(orders.foreign_keys[0].on_delete, "CASCADE");
        assert_eq!(users.check_constraints.len(), 1);
        assert_eq!(users.check_constraints[0].name, "chk_users_name");
        assert_eq!(users.check_constraints[0].expression, "(`name` <> '')");
        assert_eq!(orders.triggers.len(), 1);
        assert_eq!(orders.triggers[0].name, "trg_orders_ai");
        assert_eq!(orders.triggers[0].timing, "AFTER");
        assert_eq!(orders.triggers[0].events, "INSERT");
        assert_eq!(metadata.routines.len(), 2);
        assert_eq!(metadata.routines[0].name, "sp_refresh");
        assert_eq!(metadata.routines[0].kind, RoutineKind::Procedure);
        assert_eq!(metadata.routines[0].database.as_deref(), Some("analytics"));
        assert_eq!(metadata.routines[1].name, "fn_double");
        assert_eq!(metadata.routines[1].kind, RoutineKind::Function);
        assert!(metadata.find_routine(Some("dbcraft_test"), None, "fn_double").is_some());
        assert!(metadata.find_routine(Some("analytics"), None, "fn_double").is_none());
        assert!(metadata.find_table(Some("analytics"), None, "users").is_none());
        assert_eq!(orders.partitions, vec!["p_2024", "p_2025"]);
        assert!(users.partitions.is_empty());
        assert_eq!(metadata.events.len(), 2);
        assert_eq!(metadata.events[0].database.as_deref(), Some("dbcraft_test"));
        assert_eq!(metadata.events[0].name, "ev_cleanup");
        assert_eq!(metadata.users, vec!["'alice'@'%'", "'root'@'localhost'"]);
        assert_eq!(metadata.roles, vec!["'report_reader'@'%'"]);
        assert_eq!(metadata.tablespaces, vec!["ts_orders"]);
        assert_eq!(metadata.servers, vec!["srv_report"]);
        assert_eq!(metadata.logfile_groups, vec!["lg_data"]);
        let catalog = metadata.catalog();
        assert_eq!(
            catalog.tables[0].schema.as_deref(),
            Some("dbcraft_test")
        );
        let orders_info = catalog
            .tables
            .iter()
            .find(|table| table.name == "orders")
            .unwrap();
        assert_eq!(orders_info.partitions, vec!["p_2024", "p_2025"]);
        assert_eq!(catalog.events.len(), 2);
        assert_eq!(catalog.users, vec!["'alice'@'%'", "'root'@'localhost'"]);
        assert_eq!(catalog.roles, vec!["'report_reader'@'%'"]);
        assert_eq!(catalog.tablespaces, vec!["ts_orders"]);
        assert_eq!(catalog.servers, vec!["srv_report"]);
        assert_eq!(catalog.logfile_groups, vec!["lg_data"]);
    }

    #[test]
    fn lazy_mysql_database_loading_lists_then_merges_one_database() {
        let mut metadata = Metadata::load_mysql_databases(&FakeMysql, false);
        assert_eq!(metadata.databases, vec!["analytics", "dbcraft_test"]);
        assert_eq!(metadata.database_infos.len(), 2);
        assert!(metadata.database_infos.iter().all(|info| info.accessible));
        assert!(metadata.tables.is_empty());
        assert!(metadata.views.is_empty());
        let current = metadata.current_database.clone().unwrap();
        assert_eq!(current, "dbcraft_test");
        let objects = Metadata::load_mysql_database(&FakeMysql, &current, false);
        assert_eq!(objects.tables.len(), 2);
        assert_eq!(objects.views.len(), 1);
        metadata.merge_database_objects(&current, objects);
        assert_eq!(metadata.tables.len(), 2);
        assert_eq!(metadata.views.len(), 1);
        assert_eq!(metadata.current_database.as_deref(), Some("dbcraft_test"));
    }

    #[test]
    fn lazy_mssql_database_loading_reports_inaccessible_state() {
        let mut metadata = Metadata::load_mssql_databases(&FakeMssql, false);
        assert_eq!(metadata.databases, vec!["fanr", "sales"]);
        assert!(metadata.tables.is_empty());
        assert_eq!(metadata.database_infos.len(), 3);
        let restoring = metadata
            .database_infos
            .iter()
            .find(|info| info.name == "restoring_db")
            .expect("inaccessible database stays visible");
        assert!(!restoring.accessible);
        assert_eq!(restoring.state_label(), "恢复中");
        assert_eq!(restoring.status_text(), "恢复中");
        assert_eq!(restoring.status_severity(), DatabaseStatusSeverity::Warning);
        let fanr = metadata
            .database_infos
            .iter()
            .find(|info| info.name == "fanr")
            .unwrap();
        assert!(fanr.accessible);
        assert!(fanr.state_label() == "在线");
        assert_eq!(fanr.status_text(), "");
        assert!(!fanr.has_mirroring());
        let sales = metadata
            .database_infos
            .iter()
            .find(|info| info.name == "sales")
            .unwrap();
        assert!(sales.accessible);
        assert!(sales.has_mirroring());
        assert_eq!(sales.mirror_role_label(), "主体");
        assert_eq!(sales.mirror_state_label(), "已同步");
        assert_eq!(sales.status_text(), "主体，已同步");
        assert_eq!(sales.status_severity(), DatabaseStatusSeverity::Normal);
        assert_eq!(sales.mirror_safety_label(), "高安全（同步）");
        assert_eq!(sales.mirror_partner, "partner");
        assert_eq!(sales.mirror_witness, "witness");
        assert_eq!(sales.witness_state_label(), "已连接");
        assert_eq!(sales.status_text(), "主体，已同步");
        let objects = Metadata::load_mssql_database(&FakeMssql, "fanr", false);
        assert_eq!(objects.tables.len(), 1);
        metadata.merge_database_objects("fanr", objects);
        assert_eq!(metadata.tables.len(), 1);
        assert!(metadata.tables.iter().all(|table| {
            table.database.as_deref() == Some("fanr")
        }));
    }

    struct FakeMssql;

    impl Session for FakeMssql {
        fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
            let rows = if sql.starts_with("SELECT DB_NAME()") {
                vec![vec![DbValue::Text("fanr".into())]]
            } else if sql.starts_with("SELECT name FROM sys.databases") {
                vec![
                    vec![DbValue::Text("fanr".into())],
                    vec![DbValue::Text("sales".into())],
                ]
            } else if sql.starts_with("SELECT d.name, d.state_desc, CASE WHEN HAS_DBACCESS") {
                vec![
                    vec![
                        DbValue::Text("fanr".into()),
                        DbValue::Text("ONLINE".into()),
                        DbValue::Integer(1),
                        DbValue::Integer(0),
                        DbValue::Integer(0),
                    ],
                    vec![
                        DbValue::Text("restoring_db".into()),
                        DbValue::Text("RESTORING".into()),
                        DbValue::Integer(0),
                        DbValue::Integer(0),
                        DbValue::Integer(0),
                    ],
                    vec![
                        DbValue::Text("sales".into()),
                        DbValue::Text("ONLINE".into()),
                        DbValue::Integer(1),
                        DbValue::Integer(0),
                        DbValue::Integer(0),
                    ],
                ]
            } else if sql.starts_with("SELECT d.name, m.mirroring_role") {
                vec![vec![
                    DbValue::Text("sales".into()),
                    DbValue::Integer(1),
                    DbValue::Integer(4),
                    DbValue::Integer(2),
                    DbValue::Text("partner".into()),
                    DbValue::Text("witness".into()),
                    DbValue::Integer(1),
                ]]
            } else if sql.starts_with("SELECT d.name, ag.name") {
                Vec::new()
            } else if sql.starts_with("SELECT d.name, d.state_desc") {
                vec![
                    vec![
                        DbValue::Text("fanr".into()),
                        DbValue::Text("ONLINE".into()),
                        DbValue::Integer(0),
                        DbValue::Text("PRINCIPAL".into()),
                        DbValue::Text("SYNCHRONIZED".into()),
                        DbValue::Null,
                        DbValue::Null,
                    ],
                    vec![
                        DbValue::Text("sales".into()),
                        DbValue::Text("ONLINE".into()),
                        DbValue::Integer(0),
                        DbValue::Null,
                        DbValue::Null,
                        DbValue::Text("AG1".into()),
                        DbValue::Text("SYNCHRONIZING".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT SCHEMA_NAME()") {
                vec![vec![DbValue::Text("dbo".into())]]
            } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE") {
                vec![
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("active_users".into()),
                        DbValue::Text("VIEW".into()),
                    ],
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("BASE TABLE".into()),
                    ],
                    vec![
                        DbValue::Text("sys".into()),
                        DbValue::Text("dm_exec_requests".into()),
                        DbValue::Text("VIEW".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT k.TABLE_SCHEMA, k.TABLE_NAME, k.COLUMN_NAME") {
                vec![vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("id".into()),
                ]]
            } else if sql.starts_with("SELECT c.TABLE_SCHEMA") {
                vec![
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("active_users".into()),
                        DbValue::Text("id".into()),
                        DbValue::Text("bigint".into()),
                        DbValue::Null,
                        DbValue::Integer(19),
                        DbValue::Integer(0),
                        DbValue::Text("YES".into()),
                        DbValue::Null,
                        DbValue::Null,
                    ],
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("id".into()),
                        DbValue::Text("bigint".into()),
                        DbValue::Null,
                        DbValue::Integer(19),
                        DbValue::Integer(0),
                        DbValue::Text("NO".into()),
                        DbValue::Null,
                        DbValue::Integer(1),
                        DbValue::Null,
                        DbValue::Null,
                    ],
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("name".into()),
                        DbValue::Text("nvarchar".into()),
                        DbValue::Integer(100),
                        DbValue::Null,
                        DbValue::Null,
                        DbValue::Text("NO".into()),
                        DbValue::Text("('')".into()),
                        DbValue::Null,
                        DbValue::Null,
                        DbValue::Null,
                        DbValue::Text("Chinese_PRC_CI_AS".into()),
                    ],
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("name_upper".into()),
                        DbValue::Text("nvarchar".into()),
                        DbValue::Integer(100),
                        DbValue::Null,
                        DbValue::Null,
                        DbValue::Text("YES".into()),
                        DbValue::Null,
                        DbValue::Null,
                        DbValue::Text("(upper([name]))".into()),
                        DbValue::Integer(0),
                    ],
                ]
            } else if sql.starts_with("SELECT s.name, t.name, i.name") {
                vec![vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("PK_users".into()),
                    DbValue::Integer(1),
                    DbValue::Text("id".into()),
                    DbValue::Integer(1),
                    DbValue::Integer(0),
                ]]
            } else if sql.starts_with("SELECT s.name, t.name, ck.name") {
                vec![vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("CK_users_name".into()),
                    DbValue::Text("([name]<>'')".into()),
                ]]
            } else if sql.starts_with("SELECT s.name, t.name, tr.name") {
                vec![
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("trg_users_au".into()),
                        DbValue::Integer(0),
                        DbValue::Text("INSERT".into()),
                    ],
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("users".into()),
                        DbValue::Text("trg_users_au".into()),
                        DbValue::Integer(0),
                        DbValue::Text("UPDATE".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT s.name, o.name, o.type") {
                vec![
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("sp_refresh".into()),
                        DbValue::Text("P".into()),
                    ],
                    vec![
                        DbValue::Text("dbo".into()),
                        DbValue::Text("fn_double".into()),
                        DbValue::Text("FN".into()),
                    ],
                    vec![
                        DbValue::Text("sys".into()),
                        DbValue::Text("sp_sys_internal".into()),
                        DbValue::Text("P".into()),
                    ],
                ]
            } else {
                Vec::new()
            };
            Ok(QueryResult {
                columns: Vec::new(),
                rows,
                affected_rows: None,
                elapsed: Duration::ZERO,
                truncated: false,
            })
        }

        fn interrupt(&self) {}
    }

    #[test]
    fn loads_mssql_tables_columns_and_primary_keys() {
        let metadata = Metadata::load_mssql(&FakeMssql, false);
        assert_eq!(metadata.current_database.as_deref(), Some("fanr"));
        assert_eq!(metadata.current_schema.as_deref(), Some("dbo"));
        assert_eq!(metadata.databases, vec!["fanr", "sales"]);
        assert_eq!(
            metadata.database_status.get("fanr").map(String::as_str),
            Some("主体，已同步")
        );
        assert_eq!(
            metadata.database_status.get("sales").map(String::as_str),
            Some("可用性组 AG1，同步中")
        );
        assert_eq!(metadata.tables.len(), 2);
        assert_eq!(metadata.views.len(), 2);
        let users = metadata
            .find_table(Some("fanr"), Some("dbo"), "users")
            .unwrap();
        assert_eq!(users.database.as_deref(), Some("fanr"));
        assert_eq!(users.schema.as_deref(), Some("dbo"));
        assert!(
            metadata
                .find_table(Some("sales"), Some("dbo"), "users")
                .is_some()
        );
        assert_eq!(users.columns.len(), 3);
        assert!(users.columns[0].primary_key);
        assert!(users.columns[0].auto_increment);
        assert_eq!(
            users.columns[2].computed.as_deref(),
            Some("(upper([name]))")
        );
        assert_eq!(users.indexes.len(), 1);
        assert!(users.indexes[0].unique);
        assert!(users.indexes[0].primary);
        assert_eq!(users.indexes[0].columns, vec!["id"]);
        assert_eq!(users.columns[1].data_type, "nvarchar(100)");
        assert_eq!(
            users.columns[1].collation.as_deref(),
            Some("Chinese_PRC_CI_AS")
        );
        assert_eq!(users.columns[1].default_value.as_deref(), Some("('')"));
        assert_eq!(users.check_constraints.len(), 1);
        assert_eq!(users.check_constraints[0].name, "CK_users_name");
        assert_eq!(users.check_constraints[0].expression, "([name]<>'')");
        assert_eq!(users.triggers.len(), 1);
        assert_eq!(users.triggers[0].name, "trg_users_au");
        assert_eq!(users.triggers[0].timing, "AFTER");
        assert_eq!(users.triggers[0].events, "INSERT/UPDATE");
        assert_eq!(metadata.routines.len(), 4);
        assert_eq!(metadata.routines[0].name, "sp_refresh");
        assert_eq!(metadata.routines[0].kind, RoutineKind::Procedure);
        assert_eq!(metadata.routines[0].database.as_deref(), Some("fanr"));
        assert_eq!(metadata.routines[0].schema.as_deref(), Some("dbo"));
        assert_eq!(metadata.routines[1].name, "fn_double");
        assert_eq!(metadata.routines[1].kind, RoutineKind::Function);
        assert_eq!(metadata.routines[1].database.as_deref(), Some("fanr"));
        assert_eq!(metadata.routines[1].schema.as_deref(), Some("dbo"));
        assert_eq!(metadata.routines[2].database.as_deref(), Some("sales"));
        assert!(metadata.find_routine(Some("sales"), Some("dbo"), "fn_double").is_some());
        assert!(metadata.find_routine(Some("fanr"), Some("dbo"), "fn_double").is_some());
        assert_eq!(metadata.views[0].name, "active_users");
        let catalog = metadata.catalog();
        assert_eq!(catalog.tables.len(), 2);
        assert_eq!(catalog.views.len(), 2);
        assert_eq!(catalog.routines.len(), 4);
        assert!(
            metadata
                .views
                .iter()
                .all(|view| view.schema.as_deref() != Some("sys"))
        );
        assert!(
            metadata
                .routines
                .iter()
                .all(|routine| routine.schema.as_deref() != Some("sys"))
        );
    }

    #[test]
    fn mssql_ddl_keeps_collation_and_extended_property_comments() {
        let table = TableMeta {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
            comment: Some("用户 O'Brien".into()),
            columns: vec![
                ColumnMeta {
                    name: "id".into(),
                    data_type: "int".into(),
                    primary_key: true,
                    not_null: true,
                    auto_increment: true,
                    default_value: None,
                    comment: None,
                    computed: None,
                    persisted: false,
                    collation: None,
                },
                ColumnMeta {
                    name: "name".into(),
                    data_type: "nvarchar(100)".into(),
                    primary_key: false,
                    not_null: true,
                    auto_increment: false,
                    default_value: None,
                    comment: Some("名称".into()),
                    computed: None,
                    persisted: false,
                    collation: Some("Chinese_PRC_CI_AS".into()),
                },
            ],
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            check_constraints: Vec::new(),
            triggers: Vec::new(),
            partitions: Vec::new(),
        };
        let ddl = mssql_create_table_ddl(&table);
        assert!(ddl.contains("[name] nvarchar(100) COLLATE Chinese_PRC_CI_AS NOT NULL"));
        let statements = mssql_extended_property_ddl(&table);
        assert_eq!(statements.len(), 2);
        assert!(statements[0].contains("@value=N'用户 O''Brien'"));
        assert!(statements[0].contains("@level1name=N'users'"));
        assert!(statements[1].contains("@level2name=N'name'"));
        assert!(statements[1].contains("@value=N'名称'"));
    }

    #[test]
    fn mssql_system_schema_objects_follow_the_system_toggle() {
        let metadata = Metadata::load_mssql(&FakeMssql, true);
        assert!(
            metadata
                .views
                .iter()
                .any(|view| view.schema.as_deref() == Some("sys"))
        );
        assert!(
            metadata
                .routines
                .iter()
                .any(|routine| routine.schema.as_deref() == Some("sys"))
        );
        assert!(metadata.databases.iter().any(|database| database == "fanr"));
    }

    #[test]
    fn loads_tables_and_columns() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                     CREATE INDEX idx_users_name ON users(name);\
                     CREATE VIEW active_users AS SELECT * FROM users;\
                     CREATE TRIGGER trg_users_ai AFTER INSERT ON users \
                         BEGIN SELECT 1; END;",
                )?;
                Ok(())
            })
            .unwrap();
        let metadata = Metadata::from_session(&session, false);
        assert_eq!(metadata.tables.len(), 1);
        assert_eq!(metadata.tables[0].name, "users");
        assert_eq!(metadata.tables[0].columns.len(), 2);
        assert!(metadata.tables[0].columns[0].primary_key);
        assert_eq!(metadata.tables[0].indexes.len(), 1);
        assert_eq!(metadata.tables[0].indexes[0].name, "idx_users_name");
        assert!(metadata.tables[0].indexes[0].droppable);
        assert_eq!(metadata.tables[0].triggers.len(), 1);
        assert_eq!(metadata.tables[0].triggers[0].name, "trg_users_ai");
        assert_eq!(metadata.tables[0].triggers[0].timing, "AFTER");
        assert_eq!(metadata.tables[0].triggers[0].events, "INSERT");
        assert_eq!(metadata.views.len(), 1);
        assert_eq!(metadata.catalog().tables.len(), 1);
        assert_eq!(metadata.catalog().views.len(), 1);
    }

    #[test]
    fn loads_sqlite_foreign_keys() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY);\
                     CREATE TABLE orders (\
                         id INTEGER PRIMARY KEY,\
                         user_id INTEGER REFERENCES users(id) ON DELETE CASCADE\
                     );",
                )?;
                Ok(())
            })
            .unwrap();
        let metadata = Metadata::from_session(&session, false);
        let orders = metadata.find_table(None, None, "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
        assert_eq!(orders.foreign_keys[0].columns, vec!["user_id"]);
        assert_eq!(orders.foreign_keys[0].referenced_table, "users");
        assert_eq!(orders.foreign_keys[0].referenced_columns, vec!["id"]);
        assert_eq!(orders.foreign_keys[0].on_delete, "CASCADE");
    }

    #[test]
    fn lazy_sqlite_loader_defers_table_extras_until_requested() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                     CREATE INDEX idx_users_name ON users(name);\
                     CREATE TRIGGER trg_users_ai AFTER INSERT ON users \
                         BEGIN SELECT 1; END;",
                )?;
                Ok(())
            })
            .unwrap();
        let mut metadata = Metadata::from_session_lazy(&session, false);
        let users = metadata.find_table(None, None, "users").unwrap();
        assert_eq!(users.columns.len(), 2);
        assert!(users.indexes.is_empty());
        assert!(users.triggers.is_empty());
        let extras = Metadata::load_sqlite_table_extras(&session, "users", false).unwrap();
        assert_eq!(extras.indexes.len(), 1);
        assert_eq!(extras.indexes[0].name, "idx_users_name");
        assert_eq!(extras.triggers.len(), 1);
        assert_eq!(extras.triggers[0].name, "trg_users_ai");
        assert!(
            metadata.apply_table_extras(None, None, "users", extras)
        );
        let users = metadata.find_table(None, None, "users").unwrap();
        assert_eq!(users.indexes.len(), 1);
        assert_eq!(users.triggers.len(), 1);
    }
}
