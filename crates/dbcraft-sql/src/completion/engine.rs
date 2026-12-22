use std::collections::{BTreeMap, HashSet};

use crate::dialect::Dialect;

use super::core::*;
use super::dialects::{DialectEnvironment, DialectFamily, DialectProfile};
use super::{
    Catalog, Completion, CompletionCandidate, CompletionColumn, CompletionContext,
    CompletionForeignKey, CompletionGroups, CompletionKind, CompletionMetadataProvider,
    CompletionObject, CompletionObjectKind, GroupObject, IndexInfo, MetadataTarget, RoutineKind,
    SnippetInfo, SystemScope, TableInfo, TableReference, TriggerInfo, VariableInfo, VirtualTable,
};

/// Options passed per completion request.
#[derive(Clone, Debug, Default)]
pub struct CompletionConfig {
    /// FROM/JOIN selected tables automatically get `AS alias`.
    pub table_alias: bool,
    /// Database selected by a preceding script `USE` statement, overriding the
    /// catalog's active database for this request.
    pub database_override: Option<String>,
}

/// Environment for one completion request (mirrors the reference
/// `CompletionEnvironment`).
#[derive(Clone, Debug, Default)]
pub struct CompletionEnvironment {
    pub database: String,
    pub databases: Vec<String>,
    pub active_schema: Vec<CompletionObject>,
    pub lower_case_table_names: Option<u8>,
    pub completion_table_alias: bool,
    /// Extra virtual tables (temporary tables / table variables) computed by
    /// the host from the script.
    pub extra_virtual_tables: Vec<VirtualTable>,
    /// Scalar script-local variables / parameters / cursors visible at the
    /// cursor.
    pub variables: Vec<VariableInfo>,
}

struct CatalogProvider<'a> {
    engine: &'a CompletionEngine,
    dialect: Dialect,
    profile: DialectProfile,
}

fn object_from_table(table: &TableInfo, kind: CompletionObjectKind, profile: DialectProfile) -> CompletionObject {
    let schema = table.schema.clone().or_else(|| {
        if profile.family() == DialectFamily::MySql {
            table.database.clone()
        } else {
            None
        }
    });
    CompletionObject {
        name: table.name.clone(),
        kind,
        schema,
        extended: false,
    }
}

fn table_matches_database(
    table_database: Option<&str>,
    requested: &str,
    active_database: Option<&str>,
    dialect: Dialect,
) -> bool {
    match table_database {
        Some(database) => database.eq_ignore_ascii_case(requested),
        None => {
            active_database.is_none()
                || active_database.is_some_and(|active| active.eq_ignore_ascii_case(requested))
                || (dialect == Dialect::Sqlite && requested.eq_ignore_ascii_case("main"))
        }
    }
}

impl CatalogProvider<'_> {
    fn catalog_objects_for_database(&self, database: &str) -> Vec<CompletionObject> {
        let catalog = &self.engine.catalog;
        let active = catalog.active_database.as_deref();
        let mut objects = Vec::new();
        for table in &catalog.tables {
            if table_matches_database(table.database.as_deref(), database, active, self.dialect) {
                objects.push(object_from_table(
                    table,
                    CompletionObjectKind::Table,
                    self.profile,
                ));
            }
        }
        for view in &catalog.views {
            if table_matches_database(view.database.as_deref(), database, active, self.dialect) {
                objects.push(object_from_table(
                    view,
                    CompletionObjectKind::View,
                    self.profile,
                ));
            }
        }
        for routine in &catalog.routines {
            if table_matches_database(
                routine.database.as_deref(),
                database,
                active,
                self.dialect,
            ) {
                let schema = routine.schema.clone().or_else(|| {
                    if self.profile.family() == DialectFamily::MySql {
                        routine.database.clone()
                    } else {
                        None
                    }
                });
                objects.push(CompletionObject {
                    name: routine.name.clone(),
                    kind: match routine.kind {
                        RoutineKind::Procedure => CompletionObjectKind::Procedure,
                        RoutineKind::Function if routine.table_valued => {
                            CompletionObjectKind::TableFunction
                        }
                        RoutineKind::Function => CompletionObjectKind::Function,
                    },
                    schema,
                    extended: false,
                });
            }
        }
        for system_object in &catalog.system_objects {
            if table_matches_database(
                system_object.database.as_deref(),
                database,
                active,
                self.dialect,
            ) {
                objects.push(CompletionObject {
                    name: system_object.name.clone(),
                    kind: system_object.kind,
                    schema: system_object.schema.clone(),
                    extended: system_object.extended,
                });
            }
        }
        if self.dialect.is_mssql() {
            for object in super::system_objects::mssql_static_system_objects() {
                objects.push(CompletionObject {
                    name: object.name.to_string(),
                    kind: object.kind,
                    schema: Some(object.schema.to_string()),
                    extended: object.extended,
                });
            }
        } else if self.profile.family() == DialectFamily::MySql
            && self.profile.is_system_database(database)
        {
            for object in super::system_objects::mysql_static_system_objects() {
                // Static MySQL system objects are partitioned by schema
                // (`information_schema` views vs. `sys` views). Only inject
                // the ones that actually belong to the requested database;
                // otherwise `mysql.` / `performance_schema.` would wrongly
                // offer `information_schema.EVENTS` and other system views.
                if !object.schema.eq_ignore_ascii_case(database) {
                    continue;
                }
                objects.push(CompletionObject {
                    name: object.name.to_string(),
                    kind: object.kind,
                    schema: Some(object.schema.to_string()),
                    extended: false,
                });
            }
        }
        objects
    }

    fn find_catalog_table(&self, target: &MetadataTarget) -> Option<&TableInfo> {
        let catalog = &self.engine.catalog;
        let all = || catalog.tables.iter().chain(catalog.views.iter());
        let by_name: Vec<&TableInfo> = all()
            .filter(|table| table.name.eq_ignore_ascii_case(&target.table))
            .collect();
        if by_name.is_empty() {
            return None;
        }
        if let Some(found) = by_name.iter().find(|table| {
            let database_ok = table
                .database
                .as_deref()
                .map(|database| database.eq_ignore_ascii_case(&target.database))
                .unwrap_or(true);
            let schema_ok = match target.schema.as_deref() {
                Some(schema) => table
                    .schema
                    .as_deref()
                    .map(|value| value.eq_ignore_ascii_case(schema))
                    .unwrap_or(false),
                None => true,
            };
            database_ok && schema_ok
        }) {
            return Some(found);
        }
        by_name.into_iter().next()
    }
}

impl CompletionMetadataProvider for CatalogProvider<'_> {
    fn load_user_objects(&self, database: &str) -> Vec<CompletionObject> {
        self.catalog_objects_for_database(database)
            .into_iter()
            .filter(|object| {
                !self.profile.is_system_schema_object(object)
                    && !self.profile.is_system_database(database)
            })
            .collect()
    }

    fn load_system_objects(&self, database: &str) -> Vec<CompletionObject> {
        self.catalog_objects_for_database(database)
            .into_iter()
            .filter(|object| {
                self.profile.is_system_schema_object(object)
                    || self.profile.is_system_database(database)
            })
            .collect()
    }

    fn load_columns(
        &self,
        target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<CompletionColumn> {
        let dynamic_system: Vec<CompletionColumn> = self
            .engine
            .catalog
            .system_objects
            .iter()
            .find(|object| {
                object.name.eq_ignore_ascii_case(&target.table)
                    && target
                        .schema
                        .as_deref()
                        .map(|schema| {
                            object
                                .schema
                                .as_deref()
                                .is_some_and(|value| value.eq_ignore_ascii_case(schema))
                        })
                        .unwrap_or(true)
                    && !object.columns.is_empty()
            })
            .map(|object| {
                object
                    .columns
                    .iter()
                    .map(|column| CompletionColumn {
                        name: column.name.clone(),
                        data_type: (!column.data_type.is_empty()).then(|| column.data_type.clone()),
                        primary_key: column.primary_key,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !dynamic_system.is_empty() {
            return dynamic_system;
        }
        if self.profile.family() == DialectFamily::MySql
            && (target.database.is_empty()
                || target.database.eq_ignore_ascii_case("information_schema"))
            && let Some(columns) = super::system_objects::mysql_static_columns(&target.table)
        {
            return columns
                .iter()
                .map(|name| CompletionColumn {
                    name: (*name).to_string(),
                    data_type: None,
                    primary_key: false,
                })
                .collect();
        }
        if self.dialect.is_mssql()
            && let Some(schema) = target.schema.as_deref()
            && let Some(columns) =
                super::system_objects::mssql_static_columns(schema, &target.table)
        {
            return columns
                .iter()
                .map(|name| CompletionColumn {
                    name: (*name).to_string(),
                    data_type: None,
                    primary_key: false,
                })
                .collect();
        }
        let Some(table) = self.find_catalog_table(target) else {
            return Vec::new();
        };
        table
            .columns
            .iter()
            .map(|column| CompletionColumn {
                name: column.name.clone(),
                data_type: (!column.data_type.is_empty()).then(|| column.data_type.clone()),
                primary_key: column.primary_key,
            })
            .collect()
    }

    fn load_foreign_keys(
        &self,
        target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<CompletionForeignKey> {
        let Some(table) = self.find_catalog_table(target) else {
            return Vec::new();
        };
        table
            .foreign_keys
            .iter()
            .map(|foreign_key| CompletionForeignKey {
                table: target.table.clone(),
                columns: foreign_key.columns.clone(),
                referenced_table: foreign_key.referenced_table.clone(),
                referenced_columns: foreign_key.referenced_columns.clone(),
            })
            .collect()
    }

    fn load_indexes(
        &self,
        target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<IndexInfo> {
        self.find_catalog_table(target)
            .map(|table| table.indexes.clone())
            .unwrap_or_default()
    }

    fn load_all_indexes(&self) -> Vec<IndexInfo> {
        let mut indexes = Vec::new();
        for table in self.engine.catalog.tables.iter().chain(self.engine.catalog.views.iter()) {
            indexes.extend(table.indexes.iter().cloned());
        }
        indexes
    }

    fn load_triggers(
        &self,
        target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<TriggerInfo> {
        self.find_catalog_table(target)
            .map(|table| table.triggers.clone())
            .unwrap_or_default()
    }

    fn load_all_triggers(&self) -> Vec<TriggerInfo> {
        let mut triggers = Vec::new();
        for table in self.engine.catalog.tables.iter().chain(self.engine.catalog.views.iter()) {
            triggers.extend(table.triggers.iter().cloned());
        }
        triggers
    }

    fn load_constraints(
        &self,
        target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<String> {
        self.find_catalog_table(target)
            .map(|table| table.constraints.clone())
            .unwrap_or_default()
    }

    fn load_partitions(
        &self,
        target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<String> {
        self.find_catalog_table(target)
            .map(|table| table.partitions.clone())
            .unwrap_or_default()
    }

    fn load_events(&self, database: &str) -> Vec<String> {
        self.engine
            .catalog
            .events
            .iter()
            .filter(|event| {
                database.is_empty()
                    || event
                        .database
                        .as_deref()
                        .is_none_or(|value| value.eq_ignore_ascii_case(database))
            })
            .map(|event| event.name.clone())
            .collect()
    }

    fn load_users(&self) -> Vec<String> {
        self.engine.catalog.users.clone()
    }

    fn load_roles(&self) -> Vec<String> {
        self.engine.catalog.roles.clone()
    }

    fn load_tablespaces(&self) -> Vec<String> {
        self.engine.catalog.tablespaces.clone()
    }

    fn load_servers(&self) -> Vec<String> {
        self.engine.catalog.servers.clone()
    }

    fn load_logfile_groups(&self) -> Vec<String> {
        self.engine.catalog.logfile_groups.clone()
    }
}

fn object_relation_kind(kind: CompletionObjectKind) -> CompletionKind {
    match kind {
        CompletionObjectKind::Table => CompletionKind::Table,
        CompletionObjectKind::View | CompletionObjectKind::TableFunction => CompletionKind::View,
        CompletionObjectKind::Function => CompletionKind::Function,
        CompletionObjectKind::Procedure => CompletionKind::Procedure,
    }
}

fn object_detail(object: &CompletionObject) -> String {
    match object.kind {
        CompletionObjectKind::Table => "表".to_string(),
        CompletionObjectKind::View => "视图".to_string(),
        CompletionObjectKind::TableFunction => "表值函数".to_string(),
        CompletionObjectKind::Function => "函数".to_string(),
        CompletionObjectKind::Procedure if object.extended => "扩展存储过程".to_string(),
        CompletionObjectKind::Procedure => "存储过程".to_string(),
    }
}

fn merge_objects(lists: Vec<Vec<CompletionObject>>) -> Vec<CompletionObject> {
    let mut seen = HashSet::new();
    let mut objects = Vec::new();
    for list in lists {
        for object in list {
            let key = format!(
                "{}:{}:{:?}",
                object
                    .schema
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase(),
                object.name.to_lowercase(),
                object.kind
            );
            if seen.insert(key) {
                objects.push(object);
            }
        }
    }
    objects
}

fn quote_object_name(dialect: Dialect, profile: DialectProfile, label: &str) -> String {
    quote_completion_identifier(
        Some(dialect),
        &profile.normalize_table_name(label, None),
    )
}

fn quote_column_name(dialect: Dialect, label: &str) -> String {
    quote_completion_identifier(Some(dialect), label)
}

fn variable_detail(info: &VariableInfo) -> String {
    match (info.data_type.is_empty(), info.detail.as_deref()) {
        (false, Some(kind)) => format!("{} ({})", info.data_type, kind),
        (false, None) => format!("{} (变量)", info.data_type),
        (true, Some(kind)) => kind.to_string(),
        (true, None) => "变量".to_string(),
    }
}

fn variable_candidate(info: &VariableInfo) -> CompletionCandidate {
    let mut item = CompletionCandidate::new(info.name.clone(), CompletionKind::Variable);
    item.detail = Some(variable_detail(info));
    item.insert_text = Some(info.name.clone());
    item.priority = Some(completion_kind_priority(CompletionKind::Variable));
    // Stored-program locals/parameters shadow table columns (MySQL rule);
    // keep them ahead of catalog columns in expression positions.
    if info.scope == super::SymbolScope::Block {
        item.boost = 100;
    } else if info.is_parameter {
        item.boost = 10;
    }
    item
}

fn variable_candidates(variables: &[VariableInfo]) -> Vec<CompletionCandidate> {
    variables.iter().map(variable_candidate).collect()
}

fn mssql_system_variable_candidates() -> Vec<CompletionCandidate> {
    super::mssql::mssql_candidates("mssql-system-variable")
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(index, mut item)| {
            let label = format!("@@{}", item.label.trim_start_matches('@'));
            item.label = label.clone();
            item.insert_text = Some(label);
            item.kind = CompletionKind::Variable;
            item.detail = Some("系统变量".to_string());
            item.priority = Some(completion_kind_priority(CompletionKind::Variable));
            // Keep built-in system variables below script-local declarations.
            item.boost = -60 - index as i32;
            item
        })
        .collect()
}

fn mysql_system_variable_candidates() -> Vec<CompletionCandidate> {
    super::mysql::mysql_candidates("mysql-system-variable", None)
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(index, mut item)| {
            let label = format!("@@{}", item.label.trim_start_matches('@'));
            item.label = label.clone();
            item.insert_text = Some(label);
            item.kind = CompletionKind::Variable;
            item.detail = Some("系统变量".to_string());
            item.priority = Some(completion_kind_priority(CompletionKind::Variable));
            // Keep built-in system variables below script-local declarations.
            item.boost = -60 - index as i32;
            item
        })
        .collect()
}

fn table_variable_candidate(table: &VirtualTable) -> CompletionCandidate {
    let mut item = CompletionCandidate::new(table.name.clone(), CompletionKind::Table);
    item.insert_text = Some(table.name.clone());
    item.detail = table.detail.clone().or_else(|| Some("表变量".to_string()));
    item.priority = Some(completion_kind_priority(CompletionKind::Table));
    // Script-scoped table variables outrank catalog objects with the same name.
    item.boost = 60;
    item
}

fn temp_table_candidate(
    table: &VirtualTable,
    dialect: Dialect,
    profile: DialectProfile,
) -> CompletionCandidate {
    let mut item = CompletionCandidate::new(table.name.clone(), CompletionKind::Table);
    item.insert_text = Some(quote_object_name(dialect, profile, &table.name));
    item.detail = table.detail.clone().or_else(|| Some("临时表".to_string()));
    item.priority = Some(completion_kind_priority(CompletionKind::Table));
    // Script-scoped temp tables outrank catalog objects with the same name.
    item.boost = 60;
    item
}

fn filter_symbol_prefix_candidates(
    candidates: Vec<CompletionCandidate>,
    context: &CompletionContext,
    dialect: Dialect,
) -> Vec<CompletionCandidate> {
    let needle = context.needle.trim();
    if context.in_literal
        || !context.qualifier.is_empty()
        || needle.is_empty()
        || matches!(
            context.clause.as_str(),
            "mssql-system-variable" | "mysql-system-variable"
        )
    {
        return candidates;
    }
    if needle.starts_with('@') && !needle.starts_with("@@") {
        return candidates
            .into_iter()
            .filter(|candidate| {
                candidate.kind == CompletionKind::Variable
                    || (candidate.kind == CompletionKind::Table
                        && candidate.label.starts_with('@')
                        && candidate.detail.as_deref() == Some("表变量"))
            })
            .collect();
    }
    if dialect == Dialect::MsSql && needle.starts_with('#') {
        return candidates
            .into_iter()
            .filter(|candidate| {
                candidate.kind == CompletionKind::Table
                    && candidate.label.starts_with('#')
                    && candidate.detail.as_deref() == Some("临时表")
            })
            .collect();
    }
    candidates
}

fn column_candidates(
    columns: &[CompletionColumn],
    priority: i32,
    table: Option<&str>,
    dialect: Dialect,
) -> Vec<CompletionCandidate> {
    columns
        .iter()
        .map(|column| {
            let mut item = CompletionCandidate::new(column.name.clone(), CompletionKind::Column);
            item.detail = column
                .data_type
                .clone()
                .filter(|value| !value.is_empty());
            item.insert_text = Some(quote_column_name(dialect, &column.name));
            item.priority = Some(priority);
            item.table = table.map(str::to_string);
            item.primary_key = column.primary_key;
            item
        })
        .collect()
}

fn object_candidates(
    objects: &[CompletionObject],
    qualify_schema: bool,
    dialect: Dialect,
    profile: DialectProfile,
    lower_case_table_names: Option<u8>,
) -> Vec<CompletionCandidate> {
    objects
        .iter()
        .map(|object| {
            let system = profile.is_system_schema_object(object);
            let kind = object_relation_kind(object.kind);
            let label = if qualify_schema && profile.family() == DialectFamily::MsSql {
                qualified_object_name(&object.name, object.schema.as_deref())
            } else {
                object.name.clone()
            };
            let normalized = profile.normalize_table_name(&label, lower_case_table_names);
            let mut item = CompletionCandidate::new(label, kind);
            item.insert_text = Some(quote_completion_identifier(Some(dialect), &normalized));
            item.detail = Some(object_detail(object));
            item.priority = Some(
                completion_kind_priority(kind) + if system { 10 } else { 0 },
            );
            item.boost = if system { -20 } else { 0 };
            item.schema = object.schema.clone();
            item
        })
        .collect()
}

fn schema_candidates(schemas: &[String], dialect: Dialect) -> Vec<CompletionCandidate> {
    schemas
        .iter()
        .map(|label| {
            let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Schema);
            item.insert_text = Some(quote_object_name(dialect, DialectProfile::new(dialect), label));
            item
        })
        .collect()
}

fn database_candidates(databases: &[String], dialect: Dialect) -> Vec<CompletionCandidate> {
    databases
        .iter()
        .map(|label| {
            let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Database);
            item.insert_text = Some(quote_object_name(dialect, DialectProfile::new(dialect), label));
            item
        })
        .collect()
}

fn push_mysql_drop_if(
    items: &mut Vec<CompletionCandidate>,
    clause: &str,
    statement: &str,
) {
    let is_drop = matches!(
        clause,
        "mysql-drop-trigger-name"
            | "mysql-drop-procedure-name"
            | "mysql-drop-function-name"
            | "mysql-drop-event-name"
            | "mysql-drop-user-name"
            | "mysql-drop-role-name"
            | "mysql-drop-server-name"
    );
    if is_drop && !statement.to_ascii_uppercase().contains("IF EXISTS") {
        let mut item = CompletionCandidate::new("IF", CompletionKind::Keyword);
        item.detail = Some("IF EXISTS".to_string());
        item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
        item.boost = 25;
        items.push(item);
    }
}

fn mysql_name_candidates(names: &[String], detail: &str) -> Vec<CompletionCandidate> {
    names
        .iter()
        .filter(|name| !name.trim().is_empty())
        .map(|name| {
            let mut item = CompletionCandidate::new(name.clone(), CompletionKind::Table);
            item.detail = Some(detail.to_string());
            item.priority = Some(completion_kind_priority(CompletionKind::Table));
            item
        })
        .collect()
}

fn mysql_show_where_candidates(statement: &str, database: &str) -> Vec<CompletionCandidate> {
    let upper = statement.trim_start().to_ascii_uppercase();
    let tables_column = if database.is_empty() {
        "Tables_in_db".to_string()
    } else {
        format!("Tables_in_{database}")
    };
    let labels: Vec<String> = if upper.starts_with("SHOW") && upper.contains("TABLE STATUS") {
        [
            "Name",
            "Engine",
            "Version",
            "Row_format",
            "Rows",
            "Avg_row_length",
            "Data_length",
            "Max_data_length",
            "Index_length",
            "Data_free",
            "Auto_increment",
            "Create_time",
            "Update_time",
            "Check_time",
            "Collation",
            "Checksum",
            "Create_options",
            "Comment",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    } else if upper.starts_with("SHOW DATABASES") || upper.starts_with("SHOW SCHEMAS") {
        vec!["Database".to_string()]
    } else if upper.starts_with("SHOW")
        && upper.contains(" TABLES")
        && !upper.contains("OPEN TABLES")
    {
        vec![tables_column, "Table_type".to_string()]
    } else if upper.starts_with("SHOW")
        && (upper.contains("COLUMNS") || upper.contains("FIELDS"))
    {
        ["Field", "Type", "Null", "Key", "Default", "Extra"]
            .into_iter()
            .map(str::to_string)
            .collect()
    } else if upper.starts_with("SHOW")
        && (upper.contains("INDEX") || upper.contains("INDEXES") || upper.contains(" KEYS"))
    {
        [
            "Table",
            "Non_unique",
            "Key_name",
            "Seq_in_index",
            "Column_name",
            "Collation",
            "Cardinality",
            "Sub_part",
            "Packed",
            "Null",
            "Index_type",
            "Comment",
            "Index_comment",
            "Visible",
            "Expression",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    } else if upper.starts_with("SHOW")
        && (upper.contains(" VARIABLES") || upper.contains(" STATUS"))
        && !upper.contains("PROCEDURE")
        && !upper.contains("FUNCTION")
    {
        ["Variable_name", "Value"]
            .into_iter()
            .map(str::to_string)
            .collect()
    } else if upper.starts_with("SHOW") && upper.contains("TRIGGERS") {
        [
            "Trigger",
            "Event",
            "Table",
            "Statement",
            "Timing",
            "Created",
            "sql_mode",
            "Definer",
            "character_set_client",
            "collation_connection",
            "Database Collation",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    } else if upper.starts_with("SHOW") && upper.contains("EVENTS") {
        [
            "Db",
            "Name",
            "Definer",
            "Time zone",
            "Type",
            "Execute at",
            "Interval value",
            "Interval field",
            "Starts",
            "Ends",
            "Status",
            "Originator",
            "character_set_client",
            "collation_connection",
            "Database Collation",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    } else if upper.starts_with("SHOW")
        && (upper.contains("PROCEDURE") || upper.contains("FUNCTION"))
        && upper.contains("STATUS")
    {
        [
            "Db",
            "Name",
            "Type",
            "Definer",
            "Modified",
            "Created",
            "Security_type",
            "Comment",
            "character_set_client",
            "collation_connection",
            "Database Collation",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    } else if upper.starts_with("SHOW") && upper.contains("OPEN TABLES") {
        ["Database", "Table", "In_use", "Name_locked"]
            .into_iter()
            .map(str::to_string)
            .collect()
    } else if upper.starts_with("SHOW")
        && (upper.contains("COLLATION") || upper.contains("COLLATIONS"))
    {
        [
            "Collation",
            "Charset",
            "Id",
            "Default",
            "Compiled",
            "Sortlen",
            "Pad_attribute",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    } else if upper.starts_with("SHOW")
        && (upper.contains("CHARACTER SET") || upper.contains("CHARSET"))
    {
        ["Charset", "Description", "Default collation", "Maxlen"]
            .into_iter()
            .map(str::to_string)
            .collect()
    } else if upper.starts_with("SHOW") && upper.contains("PLUGINS") {
        ["Name", "Status", "Type", "Library", "License"]
            .into_iter()
            .map(str::to_string)
            .collect()
    } else if upper.starts_with("SHOW") && upper.contains("ENGINES") {
        [
            "Engine",
            "Support",
            "Comment",
            "Transactions",
            "XA",
            "Savepoints",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    } else {
        Vec::new()
    };
    labels
        .into_iter()
        .map(|label| {
            let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Column);
            if label.contains(' ') {
                item.insert_text = Some(format!("`{}`", label.replace('`', "``")));
            }
            item.detail = Some("SHOW WHERE 列".to_string());
            item.priority = Some(completion_kind_priority(CompletionKind::Column));
            item
        })
        .collect()
}

fn virtual_columns_for(
    virtual_tables: &[VirtualTable],
    table_name: &str,
) -> Option<Vec<String>> {
    let last = table_name
        .split('.')
        .last()
        .unwrap_or("")
        .to_lowercase();
    virtual_tables.iter().find_map(|table| {
        let name = table.name.to_lowercase();
        (name == last || name == table_name.to_lowercase()).then(|| table.columns.clone())
    })
}

fn dialect_env(env: &CompletionEnvironment) -> DialectEnvironment {
    DialectEnvironment {
        database: env.database.clone(),
        active_schema: env.active_schema.clone(),
    }
}

fn load_columns_for<P: CompletionMetadataProvider + ?Sized>(
    provider: &P,
    dialect: Dialect,
    profile: DialectProfile,
    env: &CompletionEnvironment,
    virtual_tables: &[VirtualTable],
    table_name: &str,
) -> Vec<CompletionCandidate> {
    let owner = table_name
        .split('.')
        .last()
        .unwrap_or(table_name)
        .trim_matches(|character| matches!(character, '"' | '`' | '[' | ']'))
        .to_lowercase();
    if let Some(columns) = virtual_columns_for(virtual_tables, table_name) {
        let typed: Vec<(String, String)> = virtual_tables
            .iter()
            .find(|table| {
                table.name.eq_ignore_ascii_case(&owner)
                    || table.name.eq_ignore_ascii_case(table_name)
            })
            .map(|table| table.column_types.clone())
            .unwrap_or_default();
        let virtual_columns: Vec<CompletionColumn> = columns
            .into_iter()
            .map(|name| {
                let data_type = typed
                    .iter()
                    .find(|(column, _)| column.eq_ignore_ascii_case(&name))
                    .map(|(_, data_type)| data_type.clone())
                    .filter(|data_type| !data_type.is_empty());
                CompletionColumn {
                    name,
                    data_type,
                    primary_key: false,
                }
            })
            .collect();
        return column_candidates(&virtual_columns, 0, Some(&owner), dialect);
    }
    let identity = profile.table_identity(table_name, &dialect_env(env));
    let columns = provider.load_columns(&identity, table_name);
    column_candidates(&columns, 0, Some(&owner), dialect)
}

fn load_foreign_key_candidates<P: CompletionMetadataProvider + ?Sized>(
    provider: &P,
    profile: DialectProfile,
    env: &CompletionEnvironment,
    table_name: &str,
) -> Vec<CompletionForeignKey> {
    let identity = profile.table_identity(table_name, &dialect_env(env));
    if identity.scope == SystemScope::System {
        return Vec::new();
    }
    provider.load_foreign_keys(&identity, table_name)
}

fn load_foreign_key_references<P: CompletionMetadataProvider + ?Sized>(
    provider: &P,
    profile: DialectProfile,
    env: &CompletionEnvironment,
    context: &CompletionContext,
) -> Vec<(TableReference, ForeignKeyJoinReference)> {
    let env_dialect = dialect_env(env);
    let mut result = Vec::new();
    for reference in &context.tables {
        let Some(name) = profile.foreign_key_table_name(reference, &env_dialect) else {
            continue;
        };
        let foreign_keys = load_foreign_key_candidates(
            provider,
            profile,
            env,
            &name,
        );
        for foreign_key in foreign_keys {
            result.push((
                reference.clone(),
                ForeignKeyJoinReference {
                    table: reference.table.clone(),
                    columns: foreign_key.columns.clone(),
                    referenced_table: foreign_key.referenced_table.clone(),
                    referenced_columns: foreign_key.referenced_columns.clone(),
                },
            ));
        }
    }
    result
}

fn objects_in_schema(objects: &[CompletionObject], schema: &str) -> Vec<CompletionObject> {
    objects
        .iter()
        .filter(|object| {
            object
                .schema
                .as_deref()
                .is_some_and(|value| value.eq_ignore_ascii_case(schema))
        })
        .cloned()
        .collect()
}

fn unqualified_objects(objects: &[CompletionObject], schema: &str) -> Vec<CompletionObject> {
    objects
        .iter()
        .map(|object| {
            let mut object = object.clone();
            object.name = strip_schema_prefix(&object.name, schema);
            object
        })
        .collect()
}

fn contains_as_keyword(text: &str) -> bool {
    text.split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .any(|word| word.eq_ignore_ascii_case("AS"))
}

fn is_column_clause(clause: &str) -> bool {
    matches!(
        clause,
        "select"
            | "where"
            | "on"
            | "set"
            | "order by"
            | "group by"
            | "having"
            | "returning"
            | "values"
            | "mssql-create-index-columns"
            | "mssql-create-index-include-columns"
    ) || super::mysql::is_mysql_column_clause(clause)
}

fn pick_for_clause(
    candidates: Vec<CompletionCandidate>,
    clause: &str,
    context_kinds: &[CompletionKind],
    allow_schemas: bool,
) -> Vec<CompletionCandidate> {
    if clause == "use" {
        return candidates
            .into_iter()
            .filter(|candidate| candidate.kind == CompletionKind::Database)
            .collect();
    }
    if matches!(
        clause,
        "mssql-trigger-target" | "mssql-merge-target" | "mssql-grant-object" | "mssql-grant-on"
    ) {
        return candidates
            .into_iter()
            .filter(|candidate| {
                matches!(
                    candidate.kind,
                    CompletionKind::Keyword
                        | CompletionKind::Table
                        | CompletionKind::View
                        | CompletionKind::Procedure
                        | CompletionKind::Function
                        | CompletionKind::Schema
                        | CompletionKind::Database
                )
            })
            .collect();
    }
    if !context_kinds.is_empty() {
        return candidates
            .into_iter()
            .filter(|candidate| {
                context_kinds.contains(&candidate.kind)
                    || (allow_schemas
                        && matches!(
                            candidate.kind,
                            CompletionKind::Schema | CompletionKind::Database
                        ))
            })
            .collect();
    }
    if is_column_clause(clause) {
        // Qualified expression positions may reference columns/aliases,
        // script variables, or a schema-qualified function/table, but never
        // stored procedures.
        return candidates
            .into_iter()
            .filter(|candidate| {
                matches!(
                    candidate.kind,
                    CompletionKind::Column
                        | CompletionKind::Variable
                        | CompletionKind::Alias
                        | CompletionKind::Function
                        | CompletionKind::Table
                        | CompletionKind::View
                )
            })
            .collect();
    }
    // Unknown clauses: keep the legacy behavior except that procedures are
    // produced only for EXEC.
    candidates
        .into_iter()
        .filter(|candidate| candidate.kind != CompletionKind::Procedure)
        .collect()
}

/// Port of the reference `CompletionService.complete` over a synchronous metadata
/// provider.
pub fn complete_with_provider<P: CompletionMetadataProvider + ?Sized>(
    provider: &P,
    dialect: Dialect,
    context: &CompletionContext,
    env: &CompletionEnvironment,
) -> Vec<CompletionCandidate> {
    let profile = DialectProfile::new(dialect);
    let database = env.database.clone();
    let databases = env.databases.clone();
    let lower_case = env.lower_case_table_names;
    let context_kinds = relation_kinds_for_clause(&context.clause);
    let allow_schemas = context_kinds.contains(&CompletionKind::Table);
    let pick = |candidates: Vec<CompletionCandidate>| {
        pick_for_clause(candidates, &context.clause, &context_kinds, allow_schemas)
    };
    let mut virtual_tables = extract_virtual_tables(&context.statement, Some(dialect));
    // Statement-scoped virtual tables (CTEs / derived tables / JSON_TABLE)
    // come first; script-scoped temp tables and table variables are appended
    // only when the name is not already bound, so a same-named CTE wins in its
    // statement while the temp table stays visible in later statements.
    if !env.extra_virtual_tables.is_empty() {
        let mut names: HashSet<String> = virtual_tables
            .iter()
            .map(|table| table.name.to_lowercase())
            .collect();
        for table in &env.extra_virtual_tables {
            if names.insert(table.name.to_lowercase()) {
                virtual_tables.push(table.clone());
            }
        }
    }

    let prefix_needle = context.needle.trim();
    if context.qualifier.is_empty()
        && !context.wildcard
        && !matches!(
            context.clause.as_str(),
            "mssql-system-variable" | "mysql-system-variable"
        )
    {
        if prefix_needle.starts_with('@') && !prefix_needle.starts_with("@@") {
            let mut items: Vec<CompletionCandidate> = env
                .variables
                .iter()
                .filter(|info| info.name.starts_with('@'))
                .map(variable_candidate)
                .collect();
            for table in &virtual_tables {
                if table.name.starts_with('@') {
                    items.push(table_variable_candidate(table));
                }
            }
            match dialect {
                Dialect::MsSql => items.extend(mssql_system_variable_candidates()),
                Dialect::MySql | Dialect::MariaDb => {
                    items.extend(mysql_system_variable_candidates());
                }
                Dialect::Sqlite => {}
            }
            return items;
        }
        if dialect == Dialect::MsSql && prefix_needle.starts_with('#') {
            return virtual_tables
                .iter()
                .filter(|table| table.name.starts_with('#'))
                .map(|table| temp_table_candidate(table, dialect, profile))
                .collect();
        }
    }

    let load_user_objects = |target_database: &str| -> Vec<CompletionObject> {
        provider
            .load_user_objects(target_database)
            .into_iter()
            .filter(|object| {
                !profile.is_system_schema_object(object)
                    && !profile.is_system_database(target_database)
            })
            .collect()
    };
    let load_system_objects = |target_database: &str| -> Vec<CompletionObject> {
        provider
            .load_system_objects(target_database)
            .into_iter()
            .filter(|object| {
                profile.is_system_schema_object(object)
                    || profile.is_system_database(target_database)
            })
            .collect()
    };
    let load_all_objects = |target_database: &str| -> Vec<CompletionObject> {
        merge_objects(vec![
            load_user_objects(target_database),
            load_system_objects(target_database),
        ])
    };
    let load_columns = |table_name: &str| -> Vec<CompletionCandidate> {
        load_columns_for(
            provider,
            dialect,
            profile,
            env,
            &virtual_tables,
            table_name,
        )
    };
    let load_foreign_keys_refs = || -> Vec<(TableReference, ForeignKeyJoinReference)> {
        load_foreign_key_references(provider, profile, env, context)
    };
    let resolve_table = |reference: &TableReference| -> Option<String> {
        if dialect == Dialect::MsSql
            && matches!(
                reference.table.to_ascii_lowercase().as_str(),
                "inserted" | "deleted"
            )
            && let Some(target) = context.trigger_target.as_deref()
        {
            return Some(target.to_string());
        }
        profile.resolve_table(reference, &dialect_env(env))
    };

    if context.wildcard {
        let mut seen_tables = HashSet::new();
        let mut table_names = Vec::new();
        for reference in &context.tables {
            if let Some(name) = resolve_table(reference)
                && !name.is_empty()
                && seen_tables.insert(name.to_lowercase())
            {
                table_names.push(name);
            }
        }
        if table_names.is_empty() {
            return Vec::new();
        }
        let mut seen_columns = HashSet::new();
        let mut columns = Vec::new();
        for name in &table_names {
            for column in load_columns(name) {
                let key = column.label.to_lowercase();
                if seen_columns.insert(key) {
                    columns.push(column);
                }
            }
        }
        if columns.is_empty() {
            return Vec::new();
        }
        let insert_all = columns
            .iter()
            .map(|column| {
                column
                    .insert_text
                    .clone()
                    .unwrap_or_else(|| column.label.clone())
            })
            .collect::<Vec<_>>()
            .join(", ");
        let preview = columns
            .iter()
            .map(|column| column.label.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let detail = if preview.chars().count() > 90 {
            format!("{}…", preview.chars().take(90).collect::<String>())
        } else {
            preview
        };
        let mut expand = CompletionCandidate::new(
            format!("展开为 {} 列", columns.len()),
            CompletionKind::Column,
        );
        expand.detail = Some(detail);
        expand.insert_text = Some(insert_all);
        expand.priority = Some(-1);
        expand.boost = 100;
        let mut result = vec![expand];
        result.extend(columns);
        return result;
    }

    if context.insert_column_list
        && let Some(insert_table) = &context.insert_table
    {
        return match resolve_table(insert_table) {
            Some(table_name) => load_columns(&table_name),
            None => Vec::new(),
        };
    }

    if matches!(
        context.clause.as_str(),
        "mssql-table-hint-index"
            | "mssql-table-hint-index-space"
            | "mssql-table-hint-forceseek"
    ) {
        let space_form = context.clause == "mssql-table-hint-index-space";
        let mut items = Vec::new();
        if space_form {
            let mut eq = CompletionCandidate::new("=", CompletionKind::Keyword);
            eq.detail = Some("INDEX = 索引名".to_string());
            eq.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(eq);
            let mut paren = CompletionCandidate::new("(", CompletionKind::Keyword);
            paren.insert_text = Some("(".to_string());
            paren.detail = Some("INDEX (索引名 [, ...n])".to_string());
            paren.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(paren);
        }
        if let Some(reference) = context.tables.last()
            && let Some(name) = resolve_table(reference)
        {
            let identity = profile.table_identity(&name, &dialect_env(env));
            for index in provider.load_indexes(&identity, &name) {
                let label = index.name.clone();
                if label.is_empty() {
                    continue;
                }
                let kind = if index.primary {
                    "主键索引"
                } else if index.unique {
                    "唯一索引"
                } else {
                    "索引"
                };
                let mut detail = kind.to_string();
                if !index.columns.is_empty() {
                    detail.push_str(&format!(" ({})", index.columns.join(", ")));
                }
                if !index.included.is_empty() {
                    detail.push_str(&format!(" · INCLUDE ({})", index.included.join(", ")));
                }
                let mut item = CompletionCandidate::new(&label, CompletionKind::Index);
                if space_form {
                    item.insert_text = Some(format!("= {label}"));
                }
                item.detail = Some(detail);
                item.priority = Some(completion_kind_priority(CompletionKind::Index));
                item.table = Some(reference.table.to_lowercase());
                items.push(item);
            }
        }
        if context.clause == "mssql-table-hint-index" {
            let mut scan = CompletionCandidate::new("0", CompletionKind::Keyword);
            scan.detail = Some("强制表扫描（旧写法 INDEX = 0）".to_string());
            scan.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(scan);
        } else if space_form {
            let mut scan = CompletionCandidate::new("0", CompletionKind::Keyword);
            scan.insert_text = Some("= 0".to_string());
            scan.detail = Some("强制表扫描（旧写法 INDEX = 0）".to_string());
            scan.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(scan);
        }
        return items;
    }
    if context.clause == "mssql-table-hint-forceseek-columns" {
        let mut items = Vec::new();
        if let Some(reference) = context.tables.last()
            && let Some(name) = resolve_table(reference)
        {
            items.extend(load_columns(&name));
        }
        return items;
    }

    // --- MySQL / MariaDB special clauses -------------------------------
    if context.clause == "mysql-drop-database-name" {
        return database_candidates(&databases, dialect);
    }
    if matches!(
        context.clause.as_str(),
        "mysql-partition-list"
            | "mysql-partition-name"
            | "mysql-partition-action-all"
            | "mysql-partition-name-list"
    ) {
        let target = super::mysql::mysql_partition_target_table(&context.statement)
            .or_else(|| context.tables.last().and_then(resolve_table));
        let Some(raw) = target else {
            return Vec::new();
        };
        let name = raw.replace(' ', "");
        let identity = profile.table_identity(&name, &dialect_env(env));
        let partitions = provider.load_partitions(&identity, &name);
        return mysql_name_candidates(&partitions, "分区");
    }
    if matches!(
        context.clause.as_str(),
        "mysql-drop-event-name" | "mysql-show-create-event" | "mysql-alter-event-name"
    ) {
        let mut items = mysql_name_candidates(&provider.load_events(&database), "事件");
        push_mysql_drop_if(&mut items, &context.clause, &context.statement);
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mysql-existing-user-name"
            | "mysql-drop-user-name"
            | "mysql-show-create-user"
            | "mysql-show-grants-user"
            | "mysql-grant-as"
    ) {
        let mut items = mysql_name_candidates(&provider.load_users(), "用户");
        push_mysql_drop_if(&mut items, &context.clause, &context.statement);
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mysql-existing-role-name"
            | "mysql-drop-role-name"
            | "mysql-set-role"
            | "mysql-set-role-role-name"
            | "mysql-set-role-after-except"
            | "mysql-set-default-role"
            | "mysql-grant-privileges"
    ) {
        let mut items = mysql_name_candidates(&provider.load_roles(), "角色");
        push_mysql_drop_if(&mut items, &context.clause, &context.statement);
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mysql-alter-tablespace-name"
            | "mysql-drop-tablespace-name"
            | "mysql-tablespace-option-name"
    ) {
        return mysql_name_candidates(&provider.load_tablespaces(), "表空间");
    }
    if matches!(
        context.clause.as_str(),
        "mysql-alter-server-name" | "mysql-drop-server-name"
    ) {
        let mut items = mysql_name_candidates(&provider.load_servers(), "服务器");
        push_mysql_drop_if(&mut items, &context.clause, &context.statement);
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mysql-alter-logrp-name" | "mysql-drop-logrp-name"
    ) {
        return mysql_name_candidates(&provider.load_logfile_groups(), "日志文件组");
    }
    if context.clause == "mysql-show-where" {
        return mysql_show_where_candidates(&context.statement, &database);
    }
    if context.clause == "mysql-union-tables" {
        let objects: Vec<CompletionObject> = load_user_objects(&database)
            .into_iter()
            .filter(|object| {
                matches!(
                    object.kind,
                    CompletionObjectKind::Table | CompletionObjectKind::View
                )
            })
            .collect();
        return object_candidates(&objects, false, dialect, profile, lower_case);
    }
    if context.clause == "mysql-index-hint-index" {
        let mut items = Vec::new();
        if let Some(reference) = context.tables.last()
            && let Some(name) = resolve_table(reference)
        {
            let identity = profile.table_identity(&name, &dialect_env(env));
            for index in provider.load_indexes(&identity, &name) {
                if index.name.is_empty() {
                    continue;
                }
                let kind = if index.primary {
                    "主键索引"
                } else if index.unique {
                    "唯一索引"
                } else {
                    "索引"
                };
                let mut detail = kind.to_string();
                if !index.columns.is_empty() {
                    detail.push_str(&format!(" ({})", index.columns.join(", ")));
                }
                let mut item = CompletionCandidate::new(index.name, CompletionKind::Index);
                item.detail = Some(detail);
                item.priority = Some(completion_kind_priority(CompletionKind::Index));
                item.table = Some(reference.table.to_lowercase());
                items.push(item);
            }
        }
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mysql-create-index-columns" | "mysql-index-columns" | "mysql-index-column-tail"
    ) {
        let mut items = Vec::new();
        let upper = context.statement.trim_start().to_ascii_uppercase();
        if upper.starts_with("CREATE TABLE") || upper.starts_with("CREATE TEMPORARY TABLE") {
            for column in super::mysql::mysql_create_table_columns(&context.statement) {
                let mut item = CompletionCandidate::new(column, CompletionKind::Column);
                item.priority = Some(completion_kind_priority(CompletionKind::Column));
                items.push(item);
            }
            return items;
        }
        let target = if upper.starts_with("ALTER TABLE") {
            super::mysql::mysql_alter_target_table(&context.statement)
        } else {
            super::mysql::mysql_index_target_table(&context.statement)
                .or_else(|| super::mysql::mysql_alter_target_table(&context.statement))
        };
        if let Some(target) = target {
            let name = target.replace(' ', "");
            items = load_columns(&name);
        } else if let Some(reference) = context.tables.last()
            && let Some(name) = resolve_table(reference)
        {
            items = load_columns(&name);
        }
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mysql-referenced-columns" | "mysql-load-columns" | "mysql-load-set-columns"
    ) {
        let target = if context.clause == "mysql-referenced-columns" {
            super::mysql::mysql_referenced_table(&context.statement)
        } else {
            super::mysql::mysql_load_target_table(&context.statement)
        };
        return target
            .map(|raw| load_columns(&raw.replace(' ', "")))
            .unwrap_or_default();
    }
    if context.clause == "mysql-for-of-table" {
        let mut items = Vec::new();
        for reference in &context.tables {
            if matches!(
                reference.table.to_ascii_uppercase().as_str(),
                "FOR" | "UPDATE" | "SHARE" | "OF" | "LOCK" | "NOWAIT" | "SKIP"
            ) {
                continue;
            }
            let label = reference
                .alias
                .clone()
                .unwrap_or_else(|| reference.table.clone());
            let mut item = CompletionCandidate::new(label, CompletionKind::Table);
            item.priority = Some(completion_kind_priority(CompletionKind::Table));
            item.detail = Some("锁定表".to_string());
            items.push(item);
        }
        return items;
    }
    if context.clause == "mysql-table-order-columns" {
        return super::mysql::mysql_table_statement_target(&context.statement)
            .map(|raw| load_columns(&raw.replace(' ', "")))
            .unwrap_or_default();
    }
    if context.clause == "mysql-handler-index-name" {
        let mut items = Vec::new();
        if let Some(raw) = super::mysql::mysql_handler_target_table(&context.statement) {
            let name = raw.replace(' ', "");
            let identity = profile.table_identity(&name, &dialect_env(env));
            for index in provider.load_indexes(&identity, &name) {
                if index.name.is_empty() {
                    continue;
                }
                let mut item = CompletionCandidate::new(index.name, CompletionKind::Index);
                item.detail = Some(if index.primary {
                    "主键索引".to_string()
                } else if index.unique {
                    "唯一索引".to_string()
                } else {
                    "索引".to_string()
                });
                item.priority = Some(completion_kind_priority(CompletionKind::Index));
                items.push(item);
            }
        }
        return items;
    }
    if context.clause == "mysql-handler-where" {
        return super::mysql::mysql_handler_target_table(&context.statement)
            .map(|raw| load_columns(&raw.replace(' ', "")))
            .unwrap_or_default();
    }
    if context.clause == "mysql-describe-column" {
        return super::mysql::mysql_describe_target_table(&context.statement)
            .map(|raw| load_columns(&raw.replace(' ', "")))
            .unwrap_or_default();
    }
    if matches!(
        context.clause.as_str(),
        "mysql-table-def-columns"
            | "mysql-computed-expression"
            | "mysql-alter-table-column-name"
            | "mysql-alter-column-name"
            | "mysql-change-old-column"
            | "mysql-modify-column-name"
            | "mysql-partition-columns"
            | "mysql-partition-expression"
            | "mysql-alter-order-columns"
    ) {
        let mut items = Vec::new();
        let upper = context.statement.trim_start().to_ascii_uppercase();
        if upper.starts_with("ALTER TABLE")
            && let Some(raw) = super::mysql::mysql_alter_target_table(&context.statement)
        {
            items = load_columns(&raw.replace(' ', ""));
        }
        if items.is_empty() {
            for column in super::mysql::mysql_create_table_columns(&context.statement) {
                let mut item = CompletionCandidate::new(column, CompletionKind::Column);
                item.priority = Some(completion_kind_priority(CompletionKind::Column));
                items.push(item);
            }
        }
        return items;
    }
    if context.clause == "mysql-drop-index-name" {
        let mut items = Vec::new();
        for index in provider.load_all_indexes() {
            if index.name.is_empty() {
                continue;
            }
            let mut detail = if index.primary {
                "主键索引".to_string()
            } else if index.unique {
                "唯一索引".to_string()
            } else {
                "索引".to_string()
            };
            if !index.columns.is_empty() {
                detail.push_str(&format!(" ({})", index.columns.join(", ")));
            }
            let mut item = CompletionCandidate::new(index.name, CompletionKind::Index);
            item.detail = Some(detail);
            item.priority = Some(completion_kind_priority(CompletionKind::Index));
            items.push(item);
        }
        return items;
    }
    if context.clause == "mysql-alter-table-index-name" {
        let mut items = Vec::new();
        if let Some(raw) = super::mysql::mysql_alter_target_table(&context.statement) {
            let name = raw.replace(' ', "");
            let identity = profile.table_identity(&name, &dialect_env(env));
            for index in provider.load_indexes(&identity, &name) {
                if index.name.is_empty() {
                    continue;
                }
                let mut detail = if index.primary {
                    "主键索引".to_string()
                } else if index.unique {
                    "唯一索引".to_string()
                } else {
                    "索引".to_string()
                };
                if !index.columns.is_empty() {
                    detail.push_str(&format!(" ({})", index.columns.join(", ")));
                }
                let mut item = CompletionCandidate::new(index.name, CompletionKind::Index);
                item.detail = Some(detail);
                item.priority = Some(completion_kind_priority(CompletionKind::Index));
                items.push(item);
            }
        }
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mysql-drop-constraint-name" | "mysql-drop-check-name" | "mysql-drop-foreign-key-name"
    ) {
        let mut items = Vec::new();
        if let Some(raw) = super::mysql::mysql_alter_target_table(&context.statement) {
            let name = raw.replace(' ', "");
            let identity = profile.table_identity(&name, &dialect_env(env));
            for constraint in provider.load_constraints(&identity, &name) {
                if constraint.is_empty() {
                    continue;
                }
                let mut item = CompletionCandidate::new(constraint, CompletionKind::Table);
                item.detail = Some("约束".to_string());
                item.priority = Some(completion_kind_priority(CompletionKind::Table));
                items.push(item);
            }
        }
        return items;
    }
    if context.clause == "mysql-drop-trigger-name" || context.clause == "mysql-show-trigger-name" {
        let mut items = Vec::new();
        push_mysql_drop_if(&mut items, &context.clause, &context.statement);
        for trigger in provider.load_all_triggers() {
            if trigger.name.is_empty() {
                continue;
            }
            let mut item = CompletionCandidate::new(trigger.name, CompletionKind::Table);
            item.detail = Some("触发器".to_string());
            item.priority = Some(completion_kind_priority(CompletionKind::Table));
            items.push(item);
        }
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mysql-drop-procedure-name" | "mysql-drop-function-name"
    ) {
        let mut items = Vec::new();
        push_mysql_drop_if(&mut items, &context.clause, &context.statement);
        let want_procedure = context.clause == "mysql-drop-procedure-name";
        for object in load_all_objects(&database) {
            let matches_kind = if want_procedure {
                object.kind == CompletionObjectKind::Procedure
            } else {
                object.kind == CompletionObjectKind::Function
            };
            if !matches_kind {
                continue;
            }
            let kind = object_relation_kind(object.kind);
            let mut item = CompletionCandidate::new(object.name.clone(), kind);
            item.priority = Some(completion_kind_priority(kind));
            item.schema = object.schema.clone();
            items.push(item);
        }
        return items;
    }
    if context.clause == "mysql-trigger-other" {
        let mut items = Vec::new();
        if let Some(raw) = super::mysql::mysql_trigger_target_table(&context.statement) {
            let name = raw.replace(' ', "");
            let identity = profile.table_identity(&name, &dialect_env(env));
            for trigger in provider.load_triggers(&identity, &name) {
                if trigger.name.is_empty() {
                    continue;
                }
                let mut item = CompletionCandidate::new(trigger.name, CompletionKind::Table);
                item.detail = Some("触发器".to_string());
                item.priority = Some(completion_kind_priority(CompletionKind::Table));
                items.push(item);
            }
        }
        return items;
    }

    if context.clause == "mssql-output"
        && matches!(
            context.qualifier.trim_matches(|c| matches!(c, '[' | ']' | '"')).to_ascii_uppercase().as_str(),
            "INSERTED" | "DELETED"
        )
    {
        let mut items = Vec::new();
        if let Some(reference) = context.tables.first()
            && let Some(name) = resolve_table(reference)
        {
            items = load_columns(&name);
        }
        if !items.is_empty() {
            return items;
        }
    }
    if dialect == Dialect::MsSql && context.clause == "mssql-column-name" {
        let target = context.trigger_target.clone().or_else(|| {
            super::mssql::trigger_target_table(&context.statement).map(|raw| raw.replace(' ', ""))
        });
        if let Some(raw) = target {
            return load_columns(&raw);
        }
    }
    if context.clause == "mssql-update-statistics-index" {
        let mut items = Vec::new();
        if let Some(raw) = super::mssql::update_statistics_target_table(&context.statement) {
            let name = raw.replace(' ', "");
            let identity = profile.table_identity(&name, &dialect_env(env));
            for index in provider.load_indexes(&identity, &name) {
                if index.name.is_empty() {
                    continue;
                }
                let mut item = CompletionCandidate::new(index.name, CompletionKind::Index);
                item.detail = Some("统计信息索引名".to_string());
                item.priority = Some(completion_kind_priority(CompletionKind::Index));
                items.push(item);
            }
        }
        let mut all = CompletionCandidate::new("ALL", CompletionKind::Keyword);
        all.detail = Some("更新表的所有统计信息".to_string());
        all.priority = Some(completion_kind_priority(CompletionKind::Keyword));
        items.push(all);
        return items;
    }
    if context.clause == "mssql-xml-index-base-name" {
        let mut items = Vec::new();
        if let Some(raw) = super::mssql::index_target_table(&context.statement) {
            let name = raw.replace(' ', "");
            let identity = profile.table_identity(&name, &dialect_env(env));
            for index in provider.load_indexes(&identity, &name) {
                if index.name.is_empty() {
                    continue;
                }
                let mut item = CompletionCandidate::new(index.name, CompletionKind::Index);
                item.detail = Some("被引用的 XML 索引基表索引".to_string());
                item.priority = Some(completion_kind_priority(CompletionKind::Index));
                items.push(item);
            }
        }
        return items;
    }
    if context.clause == "mssql-insert-columns" {
        return super::mssql::insert_target_table(&context.statement)
            .map(|raw| load_columns(&raw.replace(' ', "")))
            .unwrap_or_default();
    }
    if context.clause == "mssql-bulk-columns" {
        return super::mssql::bulk_target_table(&context.statement)
            .map(|raw| load_columns(&raw.replace(' ', "")))
            .unwrap_or_default();
    }
    if matches!(
        context.clause.as_str(),
        "mssql-column-name"
            | "mssql-drop-column-name"
            | "mssql-constraint-columns"
            | "mssql-computed-expression"
            | "mssql-merge-insert-columns"
    ) {
        let mut items = Vec::new();
        let reference = if context.clause == "mssql-merge-insert-columns" {
            context.tables.first()
        } else {
            context.tables.last()
        };
        if let Some(reference) = reference
            && let Some(name) = resolve_table(reference)
        {
            items = load_columns(&name);
        }
        if items.is_empty()
            && let Some(raw) = super::mssql::bulk_target_table(&context.statement)
        {
            items = load_columns(&raw.replace(' ', ""));
        }
        if items.is_empty() {
            for column in super::mssql::table_definition_columns(&context.statement) {
                let mut item = CompletionCandidate::new(column, CompletionKind::Column);
                item.priority = Some(completion_kind_priority(CompletionKind::Column));
                items.push(item);
            }
        }
        if context.clause == "mssql-drop-column-name"
            && !context
                .statement
                .to_ascii_uppercase()
                .contains("IF EXISTS")
        {
            let mut exists = CompletionCandidate::new("IF", CompletionKind::Keyword);
            exists.detail = Some("DROP COLUMN IF EXISTS column_name".to_string());
            exists.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            exists.boost = -50;
            items.push(exists);
        }
        return items;
    }
    if context.clause == "mssql-referenced-columns" {
        let Some(raw) = super::mssql::referenced_table(&context.statement) else {
            return Vec::new();
        };
        let target = raw.replace(' ', "");
        return load_columns(&target);
    }

    if matches!(
        context.clause.as_str(),
        "mssql-alter-index-name" | "mssql-drop-index-name" | "mssql-drop-statistics-name"
    ) {
        let mut items = Vec::new();
        if context.clause == "mssql-drop-index-name" {
            let mut if_item = CompletionCandidate::new("IF", CompletionKind::Keyword);
            if_item.detail = Some("DROP INDEX IF EXISTS index_name ON table".to_string());
            if_item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(if_item);
        }
        if context.clause == "mssql-alter-index-name" {
            let mut all = CompletionCandidate::new("ALL", CompletionKind::Keyword);
            all.detail = Some("对表/视图的所有索引执行操作".to_string());
            all.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(all);
        }
        if context.clause != "mssql-drop-statistics-name" {
            for index in provider.load_all_indexes() {
                if index.name.is_empty() {
                    continue;
                }
                let mut detail = if index.primary {
                    "主键索引".to_string()
                } else if index.unique {
                    "唯一索引".to_string()
                } else {
                    "索引".to_string()
                };
                if !index.columns.is_empty() {
                    detail.push_str(&format!(" ({})", index.columns.join(", ")));
                }
                let mut item = CompletionCandidate::new(index.name, CompletionKind::Index);
                item.detail = Some(detail);
                item.priority = Some(completion_kind_priority(CompletionKind::Index));
                items.push(item);
            }
        }
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mssql-drop-constraint-name" | "mssql-check-constraint-target"
    ) {
        let mut items = Vec::new();
        if context.clause == "mssql-drop-constraint-name"
            && !context
                .statement
                .to_ascii_uppercase()
                .contains("IF EXISTS")
        {
            let mut if_item = CompletionCandidate::new("IF", CompletionKind::Keyword);
            if_item.detail = Some("DROP CONSTRAINT IF EXISTS constraint_name".to_string());
            if_item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(if_item);
        }
        if context.clause == "mssql-check-constraint-target" {
            let mut all = CompletionCandidate::new("ALL", CompletionKind::Keyword);
            all.detail = Some("所有约束：CHECK CONSTRAINT ALL".to_string());
            all.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(all);
        }
        if let Some(reference) = context.tables.last()
            && let Some(name) = resolve_table(reference)
        {
            let identity = profile.table_identity(&name, &dialect_env(env));
            for constraint in provider.load_constraints(&identity, &name) {
                if constraint.is_empty() {
                    continue;
                }
                let mut item = CompletionCandidate::new(constraint, CompletionKind::Table);
                item.detail = Some("约束".to_string());
                item.priority = Some(completion_kind_priority(CompletionKind::Table));
                items.push(item);
            }
        }
        return items;
    }
    if matches!(
        context.clause.as_str(),
        "mssql-trigger-enable-name" | "mssql-trigger-drop-name"
    ) {
        let mut items = Vec::new();
        if context.clause == "mssql-trigger-enable-name" {
            let mut all = CompletionCandidate::new("ALL", CompletionKind::Keyword);
            all.detail = Some("对表上的所有触发器执行操作".to_string());
            all.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(all);
        } else {
            let mut if_item = CompletionCandidate::new("IF", CompletionKind::Keyword);
            if_item.detail = Some("DROP TRIGGER IF EXISTS trigger_name".to_string());
            if_item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            items.push(if_item);
        }
        let mut triggers = Vec::new();
        if let Some(reference) = context.tables.last()
            && let Some(name) = resolve_table(reference)
        {
            let identity = profile.table_identity(&name, &dialect_env(env));
            triggers = provider.load_triggers(&identity, &name);
        }
        if triggers.is_empty() {
            triggers = provider.load_all_triggers();
        }
        for trigger in triggers {
            if trigger.name.is_empty() {
                continue;
            }
            let mut item = CompletionCandidate::new(trigger.name, CompletionKind::Table);
            item.detail = Some(if trigger.disabled {
                "触发器（已禁用）".to_string()
            } else {
                "触发器".to_string()
            });
            item.priority = Some(completion_kind_priority(CompletionKind::Table));
            items.push(item);
        }
        return items;
    }
    if !context.qualifier.is_empty() {
        let parts = split_qualifier(&context.qualifier);
        let last = parts
            .last()
            .map(|part| part.to_lowercase())
            .unwrap_or_default();
        if dialect == Dialect::MsSql
            && parts.len() == 1
            && matches!(last.as_str(), "inserted" | "deleted")
            && let Some(target) = context.trigger_target.as_deref()
        {
            return load_columns(target);
        }
        if profile.family() == DialectFamily::MySql && matches!(last.as_str(), "new" | "old") {
            if let Some(raw) = super::mysql::mysql_trigger_target_table(&context.statement) {
                return load_columns(&raw.replace(' ', ""));
            }
        }
        let qualifier = context.qualifier.to_lowercase();
        let reference = context.tables.iter().find(|table| {
            table
                .alias
                .as_deref()
                .is_some_and(|alias| alias.eq_ignore_ascii_case(&last))
                || table.table.eq_ignore_ascii_case(&last)
                || table.raw.eq_ignore_ascii_case(&qualifier)
                || table.parts.join(".").eq_ignore_ascii_case(&qualifier)
        });

        if parts.len() == 1 {
            let columns_for_reference = || -> Option<Vec<CompletionCandidate>> {
                reference?;
                reference
                    .and_then(resolve_table)
                    .map(|table_name| load_columns(&table_name))
            };
            let alias_reference = context.tables.iter().find(|table| {
                table
                    .alias
                    .as_deref()
                    .is_some_and(|alias| alias.eq_ignore_ascii_case(&last))
            });
            if let Some(alias_reference) = alias_reference {
                return alias_reference
                    .clone()
                    .pipe(|reference| resolve_table(&reference))
                    .map(|table_name| load_columns(&table_name))
                    .unwrap_or_default();
            }
            match profile.family() {
                DialectFamily::Sqlite => {
                    let database_match = databases
                        .iter()
                        .find(|item| item.eq_ignore_ascii_case(&last))
                        .cloned();
                    if database_match.is_some()
                        || last == "main"
                        || last == "temp"
                    {
                        return pick(object_candidates(
                            &load_user_objects(&last),
                            false,
                            dialect,
                            profile,
                            lower_case,
                        ));
                    }
                    return columns_for_reference().unwrap_or_else(|| load_columns(&last));
                }
                DialectFamily::MsSql => {
                    let mut objects = env.active_schema.clone();
                    let mut has_schema = objects.iter().any(|object| {
                        object
                            .schema
                            .as_deref()
                            .is_some_and(|schema| schema.eq_ignore_ascii_case(&last))
                    });
                    if !has_schema {
                        objects = load_all_objects(&database);
                        has_schema = objects.iter().any(|object| {
                            object
                                .schema
                                .as_deref()
                                .is_some_and(|schema| schema.eq_ignore_ascii_case(&last))
                        });
                    }
                    if has_schema {
                        let filtered = objects_in_schema(&objects, &last);
                        let stripped = unqualified_objects(&filtered, &last);
                        return pick(object_candidates(
                            &stripped,
                            false,
                            dialect,
                            profile,
                            lower_case,
                        ));
                    }
                    if let Some(database_match) = databases
                        .iter()
                        .find(|item| item.eq_ignore_ascii_case(&last))
                        .cloned()
                    {
                        let objects = load_all_objects(&database_match);
                        let mut names: Vec<String> = Vec::new();
                        for object in &objects {
                            if let Some(schema) = object.schema.as_deref()
                                && !schema.is_empty()
                                && !names
                                    .iter()
                                    .any(|existing| existing.eq_ignore_ascii_case(schema))
                            {
                                names.push(schema.to_string());
                            }
                        }
                        return pick(schema_candidates(&names, dialect));
                    }
                    return columns_for_reference().unwrap_or_else(|| load_columns(&last));
                }
                DialectFamily::MySql => {
                    if let Some(database_match) = databases
                        .iter()
                        .find(|item| item.eq_ignore_ascii_case(&last))
                        .cloned()
                    {
                        let objects = load_all_objects(&database_match);
                        let upper_statement = context.statement.to_ascii_uppercase();
                        let objects: Vec<CompletionObject> =
                            if upper_statement.contains(" ON FUNCTION ") {
                                objects
                                    .into_iter()
                                    .filter(|object| {
                                        object.kind == CompletionObjectKind::Function
                                    })
                                    .collect()
                            } else if upper_statement.contains(" ON PROCEDURE ") {
                                objects
                                    .into_iter()
                                    .filter(|object| {
                                        object.kind == CompletionObjectKind::Procedure
                                    })
                                    .collect()
                            } else {
                                objects
                            };
                        return pick(object_candidates(
                            &objects,
                            false,
                            dialect,
                            profile,
                            lower_case,
                        ));
                    }
                    // INSERT ... AS row_alias / trigger-like alias qualifier.
                    if reference.is_none() {
                        let upper_statement = context.statement.to_ascii_uppercase();
                        let marker = format!(" AS {}", last.to_ascii_uppercase());
                        if (upper_statement.trim_start().starts_with("INSERT")
                            || upper_statement.trim_start().starts_with("REPLACE"))
                            && upper_statement.contains(&marker)
                        {
                            if let Some(first) = context.tables.first()
                                && let Some(table_name) = resolve_table(first)
                            {
                                return load_columns(&table_name);
                            }
                        }
                    }
                    return columns_for_reference().unwrap_or_else(|| load_columns(&last));
                }
            }
        }

        if parts.len() == 2 {
            match profile.family() {
                DialectFamily::MsSql => {
                    if let Some(database_match) = databases
                        .iter()
                        .find(|item| item.eq_ignore_ascii_case(&parts[0]))
                        .cloned()
                    {
                        let objects = load_all_objects(&database_match);
                        let filtered = objects_in_schema(&objects, &parts[1]);
                        let stripped = unqualified_objects(&filtered, &parts[1]);
                        return pick(object_candidates(
                            &stripped,
                            false,
                            dialect,
                            profile,
                            lower_case,
                        ));
                    }
                    return load_columns(&format!("{}.{}", parts[0], parts[1]));
                }
                DialectFamily::MySql | DialectFamily::Sqlite => {
                    return load_columns(&format!("{}.{}", parts[0], parts[1]));
                }
            }
        }
        if parts.len() >= 3 {
            return load_columns(&parts.join("."));
        }
        return Vec::new();
    }

    let mut items: Vec<CompletionCandidate> = Vec::new();
    if [
        "select",
        "where",
        "on",
        "set",
        "order by",
        "group by",
        "having",
        "mssql-create-index-columns",
        "mssql-create-index-include-columns",
    ]
    .contains(&context.clause.as_str())
        || super::mysql::is_mysql_column_clause(&context.clause)
    {
        let mut seen_tables = HashSet::new();
        let mut tables: Vec<String> = Vec::new();
        for reference in &context.tables {
            let resolved = resolve_table(reference);
            if let Some(name) = resolved
                && !name.is_empty()
                && seen_tables.insert(name.to_lowercase())
            {
                tables.push(name);
            }
        }
        if tables.is_empty()
            && (matches!(
                context.clause.as_str(),
                "mysql-expression-columns" | "mysql-grant-columns"
            ) || (dialect == Dialect::MsSql && context.clause == "select"))
        {
            for (index, object) in env
                .active_schema
                .iter()
                .filter(|object| {
                    matches!(object.kind, CompletionObjectKind::Table | CompletionObjectKind::View)
                })
                .enumerate()
            {
                let mut columns = load_columns(&object.name);
                for column in &mut columns {
                    column.priority = Some(index as i32);
                }
                items.extend(columns);
            }
        }
        for (index, table_name) in tables.iter().enumerate() {
            let mut columns = load_columns(table_name);
            for column in &mut columns {
                column.priority = Some(index as i32);
            }
            items.extend(columns);
        }
        for table in &context.tables {
            if let Some(alias) = &table.alias {
                let mut item = CompletionCandidate::new(alias.clone(), CompletionKind::Alias);
                item.insert_text = Some(quote_column_name(dialect, alias));
                item.priority = Some(completion_kind_priority(CompletionKind::Alias));
                item.table = Some(table.table.to_lowercase());
                items.push(item);
            }
        }
        if context.clause == "on" && !context.tables.is_empty() {
            let loaded = load_foreign_keys_refs();
            let references: Vec<ForeignKeyJoinReference> = loaded
                .iter()
                .map(|(_, foreign_key)| foreign_key.clone())
                .collect();
            let referenced_tables: Vec<String> = context
                .tables
                .iter()
                .map(|table| table.table.clone())
                .collect();
            let equalities = foreign_key_equalities(&references, &referenced_tables);
            for foreign_key in equalities {
                let source_reference = loaded
                    .iter()
                    .find(|(_, candidate)| *candidate == foreign_key)
                    .map(|(reference, _)| reference.clone());
                let target_name = foreign_key
                    .referenced_table
                    .split('.')
                    .last()
                    .unwrap_or("")
                    .to_string();
                let target_reference = context
                    .tables
                    .iter()
                    .find(|table| table.table.eq_ignore_ascii_case(&target_name))
                    .cloned();
                let source_display = source_reference
                    .as_ref()
                    .and_then(|reference| reference.alias.clone())
                    .unwrap_or_else(|| foreign_key.table.clone());
                let target_display = target_reference
                    .as_ref()
                    .and_then(|reference| reference.alias.clone())
                    .unwrap_or_else(|| foreign_key.referenced_table.clone());
                let source_ref = match source_reference
                    .as_ref()
                    .and_then(|reference| reference.alias.clone())
                {
                    Some(alias) => quote_column_name(dialect, &alias),
                    None => {
                        let parts = source_reference
                            .as_ref()
                            .map(|reference| reference.parts.clone())
                            .filter(|parts| !parts.is_empty())
                            .unwrap_or_else(|| vec![foreign_key.table.clone()]);
                        parts
                            .iter()
                            .map(|part| quote_object_name(dialect, profile, part))
                            .collect::<Vec<_>>()
                            .join(".")
                    }
                };
                let target_ref = match target_reference
                    .as_ref()
                    .and_then(|reference| reference.alias.clone())
                {
                    Some(alias) => quote_column_name(dialect, &alias),
                    None => {
                        let parts: Vec<String> = target_reference
                            .as_ref()
                            .map(|reference| reference.parts.clone())
                            .filter(|parts| !parts.is_empty())
                            .unwrap_or_else(|| {
                                foreign_key
                                    .referenced_table
                                    .split('.')
                                    .map(str::to_string)
                                    .collect()
                            });
                        parts
                            .iter()
                            .map(|part| quote_object_name(dialect, profile, part))
                            .collect::<Vec<_>>()
                            .join(".")
                    }
                };
                let label = build_join_condition(
                    &source_display,
                    &target_display,
                    &foreign_key.columns,
                    &foreign_key.referenced_columns,
                );
                let insert = build_join_condition(
                    &source_ref,
                    &target_ref,
                    &foreign_key
                        .columns
                        .iter()
                        .map(|column| quote_column_name(dialect, column))
                        .collect::<Vec<_>>(),
                    &foreign_key
                        .referenced_columns
                        .iter()
                        .map(|column| quote_column_name(dialect, column))
                        .collect::<Vec<_>>(),
                );
                let mut item = CompletionCandidate::new(label, CompletionKind::Column);
                item.insert_text = Some(insert);
                item.detail = Some(format!(
                    "FOREIGN KEY {}({}) → {}({})",
                    foreign_key.table,
                    foreign_key.columns.join(", "),
                    foreign_key.referenced_table,
                    foreign_key.referenced_columns.join(", ")
                ));
                item.priority = Some(completion_kind_priority(CompletionKind::Column));
                item.boost = 80;
                items.push(item);
            }
        }
    } else if [
        "from",
        "join",
        "into",
        "update",
        "table",
        "view",
        "exec",
        "execute",
        "call",
        "create-index-on",
        "create-trigger-on",
        "mssql-table-name",
        "mssql-trigger-target",
        "mssql-merge-target",
        "mssql-merge-source",
        "mssql-grant-object",
        "mssql-grant-on",
    ]
    .contains(&context.clause.as_str())
        || super::mysql::is_mysql_table_clause(&context.clause)
    {
        let is_exec = matches!(context.clause.as_str(), "exec" | "execute" | "call");
        let loaded = if is_exec {
            load_all_objects(&database)
        } else {
            load_user_objects(&database)
        };
        let user_schema: Vec<CompletionObject> = env
            .active_schema
            .iter()
            .filter(|object| !profile.is_system_schema_object(object))
            .cloned()
            .collect();
        let mut objects = merge_objects(vec![user_schema, loaded]);
        if is_exec
            && let Some(fallback_database) = profile.exec_fallback_database()
        {
            let master_objects = load_system_objects(fallback_database);
            let procedures: Vec<CompletionObject> = master_objects
                .into_iter()
                .filter(|object| object.kind == CompletionObjectKind::Procedure)
                .collect();
            objects = merge_objects(vec![objects, procedures]);
        }
        items.extend(pick(object_candidates(
            &objects,
            true,
            dialect,
            profile,
            lower_case,
        )));
        if dialect == Dialect::MsSql
            && context.trigger_target.is_some()
            && matches!(context.clause.as_str(), "from" | "join")
        {
            items.extend(super::mssql::trigger_pseudo_table_candidates());
        }
        if context.clause == "join" && !context.tables.is_empty() {
            let loaded_references = load_foreign_keys_refs();
            if !loaded_references.is_empty() {
                let references: Vec<ForeignKeyJoinReference> = loaded_references
                    .iter()
                    .map(|(_, foreign_key)| foreign_key.clone())
                    .collect();
                let referenced_tables: Vec<String> = context
                    .tables
                    .iter()
                    .map(|table| table.table.clone())
                    .collect();
                let targets = foreign_key_join_targets(&references, &referenced_tables);
                let mut used_aliases: Vec<String> = context
                    .tables
                    .iter()
                    .flat_map(|table| {
                        [table.alias.clone(), Some(table.table.clone())]
                            .into_iter()
                            .flatten()
                    })
                    .collect();
                for foreign_key in targets {
                    let target = foreign_key.referenced_table.clone();
                    let parts: Vec<&str> = target.split('.').collect();
                    let schema = (parts.len() >= 2).then(|| parts[parts.len() - 2].to_string());
                    let detail = format!(
                        "FOREIGN KEY {}({}) → {}({})",
                        foreign_key.table,
                        foreign_key.columns.join(", "),
                        target,
                        foreign_key.referenced_columns.join(", ")
                    );
                    let source_reference = loaded_references
                        .iter()
                        .find(|(_, candidate)| *candidate == foreign_key)
                        .map(|(reference, _)| reference.clone());
                    let source_display = source_reference
                        .as_ref()
                        .and_then(|reference| reference.alias.clone())
                        .unwrap_or_else(|| foreign_key.table.clone());
                    let source_ref = match source_reference
                        .as_ref()
                        .and_then(|reference| reference.alias.clone())
                    {
                        Some(alias) => quote_column_name(dialect, &alias),
                        None => {
                            let parts = source_reference
                                .as_ref()
                                .map(|reference| reference.parts.clone())
                                .filter(|parts| !parts.is_empty())
                                .unwrap_or_else(|| vec![foreign_key.table.clone()]);
                            parts
                                .iter()
                                .map(|part| quote_object_name(dialect, profile, part))
                                .collect::<Vec<_>>()
                                .join(".")
                        }
                    };
                    let target_alias = suggest_join_alias(&target, &used_aliases);
                    used_aliases.push(target_alias.clone());
                    let display_condition = build_join_condition(
                        &source_display,
                        &target_alias,
                        &foreign_key.columns,
                        &foreign_key.referenced_columns,
                    );
                    let insert_condition = build_join_condition(
                        &source_ref,
                        &target_alias,
                        &foreign_key
                            .columns
                            .iter()
                            .map(|column| quote_column_name(dialect, column))
                            .collect::<Vec<_>>(),
                        &foreign_key
                            .referenced_columns
                            .iter()
                            .map(|column| quote_column_name(dialect, column))
                            .collect::<Vec<_>>(),
                    );
                    let quoted_target = parts
                        .iter()
                        .map(|part| quote_object_name(dialect, profile, part))
                        .collect::<Vec<_>>()
                        .join(".");
                    let mut join_item = CompletionCandidate::new(
                        format!("{target} {target_alias} ON {display_condition}"),
                        CompletionKind::Table,
                    );
                    join_item.insert_text =
                        Some(format!("{quoted_target} {target_alias} ON {insert_condition}"));
                    join_item.detail = Some(format!("{detail} · JOIN ON"));
                    join_item.priority = Some(completion_kind_priority(CompletionKind::Table));
                    join_item.boost = 60;
                    join_item.schema = schema.clone();
                    items.push(join_item);
                    let mut target_item =
                        CompletionCandidate::new(target.clone(), CompletionKind::Table);
                    target_item.insert_text = Some(quoted_target);
                    target_item.detail = Some(detail);
                    target_item.priority =
                        Some(completion_kind_priority(CompletionKind::Table));
                    target_item.boost = 40;
                    target_item.schema = schema;
                    items.push(target_item);
                }
            }
        }
        if env.completion_table_alias
            && (context.clause == "from" || context.clause == "join")
        {
            let mut used_aliases: Vec<String> = context
                .tables
                .iter()
                .flat_map(|table| {
                    [table.alias.clone(), Some(table.table.clone())]
                        .into_iter()
                        .flatten()
                })
                .collect();
            for item in &mut items {
                if !matches!(item.kind, CompletionKind::Table | CompletionKind::View) {
                    continue;
                }
                let Some(insert) = item.insert_text.clone() else {
                    continue;
                };
                if insert.contains(" ON ") || contains_as_keyword(&insert) {
                    continue;
                }
                let alias = suggest_join_alias(&item.label, &used_aliases);
                used_aliases.push(alias.clone());
                item.insert_text = Some(format!("{insert} AS {alias}"));
            }
        }
        if allow_schemas {
            for table in &virtual_tables {
                let mut item =
                    CompletionCandidate::new(table.name.clone(), CompletionKind::Table);
                item.insert_text = Some(if table.name.starts_with('@') {
                    table.name.clone()
                } else {
                    quote_object_name(dialect, profile, &table.name)
                });
                item.detail = table.detail.clone();
                item.priority = Some(completion_kind_priority(CompletionKind::Table));
                // Script-scoped temp tables / table variables outrank catalog
                // objects when the label collides.
                item.boost = 60;
                items.push(item);
            }
            let mut schema_names: Vec<String> = Vec::new();
            for object in &objects {
                if let Some(schema) = object.schema.as_deref()
                    && !schema.is_empty()
                    && !schema_names
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(schema))
                {
                    schema_names.push(schema.to_string());
                }
            }
            for schema in profile.extra_schemas() {
                if !schema_names
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(schema))
                {
                    schema_names.push(schema.to_string());
                }
            }
            items.extend(schema_candidates(&schema_names, dialect));
            items.extend(database_candidates(&databases, dialect));
        }
    }
    if context.slot == CompletionSlot::Expression {
        items.extend(variable_candidates(&env.variables));
    }
    pick(items)
}

trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl<T: Sized> Pipe for T {}

fn usage_of(usage: &BTreeMap<String, u64>, label: &str) -> u64 {
    let lower = label.to_lowercase();
    let legacy = format!("{lower} (snippet)");
    usage
        .get(&lower)
        .or_else(|| usage.get(&legacy))
        .copied()
        .unwrap_or(0)
}

pub struct CompletionEngine {
    dialect: Dialect,
    catalog: Catalog,
    usage: BTreeMap<String, u64>,
    pinned: HashSet<String>,
}

impl CompletionEngine {
    pub fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            catalog: Catalog::default(),
            usage: BTreeMap::new(),
            pinned: HashSet::new(),
        }
    }

    pub fn set_usage(&mut self, usage: BTreeMap<String, u64>) {
        self.usage = usage;
    }

    pub fn set_pinned(&mut self, pinned: Vec<String>) {
        self.pinned = pinned
            .into_iter()
            .map(|label| label.trim().to_lowercase())
            .filter(|label| !label.is_empty())
            .collect();
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn catalog_mut(&mut self) -> &mut Catalog {
        &mut self.catalog
    }

    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = catalog;
    }

    fn profile(&self) -> DialectProfile {
        DialectProfile::new(self.dialect)
    }

    fn environment_for(
        &self,
        sql: &str,
        cursor: usize,
        config: &CompletionConfig,
    ) -> CompletionEnvironment {
        let before = sql
            .get(..floor_char_boundary(sql, cursor.min(sql.len())))
            .unwrap_or("");
        let symbols = super::extract_script_symbols(before, self.dialect, &self.catalog);
        let profile = self.profile();
        let database = config
            .database_override
            .clone()
            .map(|database| database.trim().to_string())
            .filter(|database| !database.is_empty())
            .or_else(|| self.catalog.active_database.clone())
            .unwrap_or_else(|| {
                if self.dialect == Dialect::Sqlite {
                    "main".to_string()
                } else {
                    String::new()
                }
            });
        let mut databases = self.catalog.databases.clone();
        if self.dialect == Dialect::Sqlite {
            for name in ["main", "temp"] {
                if !databases
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(name))
                {
                    databases.push(name.to_string());
                }
            }
            for alias in extract_attached_databases(before) {
                if !databases
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&alias))
                {
                    databases.push(alias);
                }
            }
        } else if !database.is_empty()
            && !databases
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&database))
        {
            databases.push(database.clone());
        }
        if self.dialect.is_mysql_family() {
            for name in ["information_schema", "mysql", "performance_schema", "sys"] {
                if !databases
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(name))
                {
                    databases.push(name.to_string());
                }
            }
        }
        let provider = CatalogProvider {
            engine: self,
            dialect: self.dialect,
            profile,
        };
        let mut active_schema = provider.load_user_objects(&database);
        if active_schema.is_empty() && !database.is_empty() {
            active_schema = provider.load_user_objects("");
        }
        CompletionEnvironment {
            database,
            databases,
            active_schema,
            lower_case_table_names: self.catalog.lower_case_table_names,
            completion_table_alias: config.table_alias,
            extra_virtual_tables: symbols.temp_tables,
            variables: symbols.variables,
        }
    }

    fn base_groups(&self, env: &CompletionEnvironment) -> CompletionGroups {
        let profile = self.profile();
        let user_schema: Vec<&CompletionObject> = env
            .active_schema
            .iter()
            .filter(|object| !profile.is_system_schema_object(object))
            .collect();
        let mut schema_names: Vec<String> = Vec::new();
        for object in &user_schema {
            if let Some(schema) = object.schema.as_deref()
                && !schema.is_empty()
                && !schema_names
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(schema))
            {
                schema_names.push(schema.to_string());
            }
        }
        if self.dialect == Dialect::MsSql {
            for schema in ["sys", "INFORMATION_SCHEMA"] {
                if !schema_names
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(schema))
                {
                    schema_names.push(schema.to_string());
                }
            }
        }
        let keywords = keyword_completions_arc(
            Some(self.dialect),
            self.catalog.server_version.as_deref(),
        );
        let functions = function_completions_arc(self.dialect);
        let objects = user_schema
            .iter()
            .map(|object| {
                let kind = match object.kind {
                    CompletionObjectKind::Table => CompletionKind::Table,
                    CompletionObjectKind::View | CompletionObjectKind::TableFunction => {
                        CompletionKind::View
                    }
                    CompletionObjectKind::Function => CompletionKind::Function,
                    CompletionObjectKind::Procedure => CompletionKind::Procedure,
                };
                let name = if self.dialect == Dialect::MsSql {
                    qualified_object_name(&object.name, object.schema.as_deref())
                } else {
                    object.name.clone()
                };
                GroupObject {
                    name,
                    kind,
                    schema: object.schema.clone(),
                }
            })
            .collect();
        CompletionGroups {
            keywords,
            functions,
            objects,
            databases: env.databases.clone(),
            schemas: schema_names,
        }
    }

    fn all_snippets(&self) -> Vec<SnippetInfo> {
        let mut snippets = self.catalog.snippets.clone();
        for (short, body) in snippets_for_dialect(self.dialect) {
            snippets.push(SnippetInfo::new(*short, "", *body));
        }
        snippets
    }

    /// Completions for the word before `cursor_byte`.
    pub fn complete(&self, sql: &str, cursor_byte: usize) -> Vec<Completion> {
        self.complete_with_config(sql, cursor_byte, CompletionConfig::default())
    }

    pub fn complete_with_config(
        &self,
        sql: &str,
        cursor_byte: usize,
        config: CompletionConfig,
    ) -> Vec<Completion> {
        let cursor = floor_char_boundary(sql, cursor_byte.min(sql.len()));
        let context = extract_completion_context(sql, cursor, Some(self.dialect));
        self.complete_with_context(sql, cursor, &context, config)
    }

    /// Completions using an already extracted [`CompletionContext`].
    ///
    /// Callers such as the editor provider can extract the context once for
    /// trigger checks and reuse it here instead of parsing the SQL twice.
    pub fn complete_with_context(
        &self,
        sql: &str,
        cursor_byte: usize,
        context: &CompletionContext,
        config: CompletionConfig,
    ) -> Vec<Completion> {
        let cursor = floor_char_boundary(sql, cursor_byte.min(sql.len()));
        if context.in_literal && !context.allows_literal_completion() {
            return Vec::new();
        }
        let env = self.environment_for(sql, cursor, &config);
        let provider = CatalogProvider {
            engine: self,
            dialect: self.dialect,
            profile: self.profile(),
        };
        let extra = complete_with_provider(&provider, self.dialect, &context, &env);
        let groups = self.base_groups(&env);
        let base = completion_candidates_for_context_with_dialect(
            &context,
            &groups,
            Some(self.dialect),
        );
        let snippets = self.all_snippets();
        let snippet_candidates = completion_snippet_candidates(&snippets, &context, Some(self.dialect));

        let mut merged = Vec::new();
        merged.extend(extra);
        merged.extend(snippet_candidates);
        merged.extend(base);
        let merged = exclude_referenced_tables(merged, &context);
        let mut merged =
            filter_symbol_prefix_candidates(merged, &context, self.dialect);
        for item in &mut merged {
            if self.pinned.contains(&item.label.to_lowercase()) {
                item.boost = item.boost.saturating_add(1_000_000);
            }
            item.usage = usage_of(&self.usage, &item.label);
        }
        let limit = completion_result_limit(&context);
        let ranked = rank_completions(merged, &context.needle, Some(&context), limit);
        ranked
            .into_iter()
            .map(|item| {
                let kind = item.kind;
                let matched_label = match_completion_case(&item.label, &context.needle);
                let mut insert = item
                    .insert_text
                    .clone()
                    .unwrap_or_else(|| matched_label.clone());
                let mut cursor_offset = None;
                let mut replace_end = context.replace_end;
                if kind == CompletionKind::Function && item.insert_text.is_none() {
                    if !insert.ends_with('(') && !insert.ends_with(')') {
                        if sql
                            .get(context.replace_end..)
                            .is_some_and(|rest| rest.starts_with('('))
                        {
                            // Consume the existing '(' into the replacement so the
                            // caret lands after a pair of parentheses.
                            insert.push_str("()");
                            cursor_offset = Some(insert.len() - 1);
                            replace_end += 1;
                        } else {
                            insert.push_str("()");
                            cursor_offset = Some(insert.len() - 1);
                        }
                    }
                }
                let detail = item
                    .detail
                    .unwrap_or_else(|| completion_kind_label(kind).to_string());
                Completion {
                    label: item.label,
                    insert,
                    detail,
                    kind,
                    replace_start: context.replace_start,
                    replace_end,
                    cursor_offset,
                    matches: item.matches,
                    snippet_id: item.snippet_id,
                }
            })
            .collect()
    }
}

/// Returns the body of a built-in snippet by short name.
pub fn builtin_snippet(dialect: Dialect, name: &str) -> Option<&'static str> {
    snippets_for_dialect(dialect)
        .iter()
        .find(|(short, _)| short.eq_ignore_ascii_case(name))
        .map(|(_, body)| *body)
}

fn snippets_for_dialect(dialect: Dialect) -> &'static [(&'static str, &'static str)] {
    match dialect {
        Dialect::MsSql => &[
            ("sel", "SELECT TOP (100) *\nFROM {{cursor}}{{cursor}}"),
            ("selc", "SELECT COUNT(*)\nFROM {{cursor}}\nWHERE {{cursor}};"),
            ("ins", "INSERT INTO {{cursor}} ()\nVALUES ({{cursor}});"),
            ("insel", "INSERT INTO  ()\nSELECT \nFROM ;"),
            ("upd", "UPDATE {{cursor}} SET \nWHERE {{cursor}};"),
            ("del", "DELETE FROM {{cursor}}\nWHERE {{cursor}};"),
            ("join", "SELECT *\nFROM a\nJOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            ("leftjoin", "SELECT *\nFROM a\nLEFT JOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
            ("case", "CASE\n    WHEN  THEN \n    ELSE \nEND"),
            ("idx", "CREATE INDEX {{cursor}} ON {{cursor}} ();"),
            ("view", "CREATE VIEW {{cursor}} AS\nSELECT *\nFROM {{cursor}};"),
            (
                "upsert",
                "MERGE INTO  AS target\nUSING  AS source ON target.id = source.id\nWHEN MATCHED THEN UPDATE SET \nWHEN NOT MATCHED THEN INSERT () VALUES ();",
            ),
            ("tran", "BEGIN TRANSACTION;\n\nCOMMIT TRANSACTION;"),
        ],
        Dialect::MySql | Dialect::MariaDb => &[
            ("sel", "SELECT *\nFROM {{cursor}}\nLIMIT 100;"),
            ("selc", "SELECT COUNT(*)\nFROM {{cursor}}\nWHERE {{cursor}};"),
            ("ins", "INSERT INTO {{cursor}} ()\nVALUES ({{cursor}});"),
            ("insel", "INSERT INTO  ()\nSELECT \nFROM ;"),
            ("upd", "UPDATE {{cursor}} SET \nWHERE {{cursor}};"),
            ("del", "DELETE FROM {{cursor}}\nWHERE {{cursor}};"),
            ("join", "SELECT *\nFROM a\nJOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            ("leftjoin", "SELECT *\nFROM a\nLEFT JOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
            ("case", "CASE\n    WHEN  THEN \n    ELSE \nEND"),
            ("idx", "CREATE INDEX {{cursor}} ON {{cursor}} ();"),
            ("view", "CREATE VIEW {{cursor}} AS\nSELECT *\nFROM {{cursor}};"),
            (
                "upsert",
                "INSERT INTO  ()\nVALUES ()\nON DUPLICATE KEY UPDATE ;",
            ),
            ("tran", "START TRANSACTION;\n\nCOMMIT;"),
        ],
        Dialect::Sqlite => &[
            ("sel", "SELECT *\nFROM {{cursor}}\nLIMIT 100;"),
            ("selc", "SELECT COUNT(*)\nFROM {{cursor}}\nWHERE {{cursor}};"),
            ("ins", "INSERT INTO {{cursor}} ()\nVALUES ({{cursor}});"),
            ("insel", "INSERT INTO  ()\nSELECT \nFROM ;"),
            ("upd", "UPDATE {{cursor}} SET \nWHERE {{cursor}};"),
            ("del", "DELETE FROM {{cursor}}\nWHERE {{cursor}};"),
            ("join", "SELECT *\nFROM a\nJOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            ("leftjoin", "SELECT *\nFROM a\nLEFT JOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
            ("case", "CASE\n    WHEN  THEN \n    ELSE \nEND"),
            ("idx", "CREATE INDEX {{cursor}} ON {{cursor}} ();"),
            ("view", "CREATE VIEW {{cursor}} AS\nSELECT *\nFROM {{cursor}};"),
            (
                "upsert",
                "INSERT INTO  ()\nVALUES ()\nON CONFLICT (id) DO UPDATE SET ;",
            ),
            ("tran", "BEGIN;\n\nCOMMIT;"),
        ],
    }
}
