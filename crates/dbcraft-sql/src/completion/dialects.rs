use crate::dialect::Dialect;

use super::core::split_qualifier;
use super::{CompletionObjectKind, TableReference, 
    CompletionObject, MetadataTarget, SystemScope,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialectFamily {
    MsSql,
    MySql,
    Sqlite,
}

#[derive(Clone, Debug)]
pub struct DialectEnvironment {
    /// Current session database; unqualified MSSQL/MySQL objects live here.
    pub database: String,
    /// Objects loaded in the object tree / active schema.
    pub active_schema: Vec<CompletionObject>,
}

/// Per-dialect policy: only name interpretation and system object rules differ;
/// candidate generation and ranking stay in `core`.
#[derive(Clone, Copy, Debug)]
pub struct DialectProfile {
    pub id: Dialect,
}

const MSSQL_SYSTEM_SCHEMAS: &[&str] = &["sys", "information_schema"];
const MYSQL_SYSTEM_DATABASES: &[&str] = &[
    "information_schema",
    "mysql",
    "performance_schema",
    "sys",
];

fn object_name(object: &CompletionObject) -> String {
    match object.kind {
        CompletionObjectKind::Table => object.name.clone(),
        CompletionObjectKind::View => object.name.clone(),
        CompletionObjectKind::TableFunction => object.name.clone(),
        CompletionObjectKind::Procedure => object.name.clone(),
        CompletionObjectKind::Function => object.name.clone(),
    }
}

fn table_is_system(profile: DialectProfile, database: &str, schema: Option<&str>, table: &str) -> bool {
    match profile.family() {
        DialectFamily::Sqlite => table.to_lowercase().starts_with("sqlite_"),
        DialectFamily::MsSql => {
            profile.is_system_database(database)
                || schema
                    .map(|value| MSSQL_SYSTEM_SCHEMAS.contains(&value.to_lowercase().as_str()))
                    .unwrap_or(false)
        }
        DialectFamily::MySql => profile.is_system_database(database),
    }
}

impl DialectProfile {
    pub fn new(dialect: Dialect) -> Self {
        Self { id: dialect }
    }

    pub fn family(self) -> DialectFamily {
        match self.id {
            Dialect::MsSql => DialectFamily::MsSql,
            Dialect::MySql | Dialect::MariaDb => DialectFamily::MySql,
            Dialect::Sqlite => DialectFamily::Sqlite,
        }
    }

    pub fn is_system_database(self, database: &str) -> bool {
        match self.family() {
            DialectFamily::MsSql => database.eq_ignore_ascii_case("master"),
            DialectFamily::MySql => {
                MYSQL_SYSTEM_DATABASES.contains(&database.to_lowercase().as_str())
            }
            DialectFamily::Sqlite => false,
        }
    }

    pub fn is_system_schema_object(self, object: &CompletionObject) -> bool {
        let schema = object.schema.as_deref().unwrap_or("").to_lowercase();
        let name = object_name(object).to_lowercase();
        match self.family() {
            DialectFamily::MsSql => {
                MSSQL_SYSTEM_SCHEMAS.contains(&schema.as_str())
                    || name.starts_with("sys.")
                    || name.starts_with("information_schema.")
            }
            DialectFamily::MySql => MYSQL_SYSTEM_DATABASES.contains(&schema.as_str()),
            DialectFamily::Sqlite => name.starts_with("sqlite_"),
        }
    }

    pub fn extra_schemas(self) -> Vec<&'static str> {
        match self.family() {
            DialectFamily::MsSql => vec!["sys", "INFORMATION_SCHEMA"],
            _ => Vec::new(),
        }
    }

    pub fn exec_fallback_database(self) -> Option<&'static str> {
        match self.family() {
            DialectFamily::MsSql => Some("master"),
            _ => None,
        }
    }

    pub fn table_identity(self, qualified: &str, env: &DialectEnvironment) -> MetadataTarget {
        let parts = split_qualifier(qualified);
        let table = parts
            .last()
            .cloned()
            .unwrap_or_else(|| qualified.to_string());
        match self.family() {
            DialectFamily::MsSql => {
                let (database, schema) = if parts.len() >= 3 {
                    (parts[0].clone(), Some(parts[1].clone()))
                } else if parts.len() == 2 {
                    (env.database.clone(), Some(parts[0].clone()))
                } else {
                    let known = env.active_schema.iter().find(|object| {
                        let name = object_name(object).to_lowercase();
                        let table = table.to_lowercase();
                        name == table || name.ends_with(&format!(".{table}"))
                    });
                    (env.database.clone(), known.and_then(|object| object.schema.clone()))
                };
                let scope = if table_is_system(
                    self,
                    &database,
                    schema.as_deref(),
                    &table,
                ) {
                    SystemScope::System
                } else {
                    SystemScope::User
                };
                MetadataTarget {
                    scope,
                    database,
                    schema,
                    table,
                }
            }
            DialectFamily::MySql => {
                let database = if parts.len() >= 2 {
                    parts[0].clone()
                } else {
                    env.database.clone()
                };
                let scope = if table_is_system(self, &database, None, &table) {
                    SystemScope::System
                } else {
                    SystemScope::User
                };
                MetadataTarget {
                    scope,
                    database,
                    schema: None,
                    table,
                }
            }
            DialectFamily::Sqlite => {
                let database = if parts.len() >= 2 {
                    parts[0].clone()
                } else {
                    env.database.clone()
                };
                let scope = if table.to_lowercase().starts_with("sqlite_") {
                    SystemScope::System
                } else {
                    SystemScope::User
                };
                MetadataTarget {
                    scope,
                    database,
                    schema: None,
                    table,
                }
            }
        }
    }

    pub fn resolve_table(
        self,
        reference: &TableReference,
        env: &DialectEnvironment,
    ) -> Option<String> {
        let parts = &reference.parts;
        match self.family() {
            DialectFamily::MsSql => {
                if parts.len() >= 3 {
                    return Some(format!("{}.{}.{}", parts[0], parts[1], parts[2]));
                }
                if parts.len() == 2 {
                    return Some(format!("{}.{}", parts[0], parts[1]));
                }
                let table = reference.table.to_lowercase();
                let found = env.active_schema.iter().find(|object| {
                    let name = object_name(object).to_lowercase();
                    name == table || name.ends_with(&format!(".{table}"))
                });
                Some(
                    found
                        .map(|object| object_name(object))
                        .unwrap_or_else(|| reference.table.clone()),
                )
            }
            DialectFamily::MySql => {
                if parts.len() == 2 {
                    Some(format!("{}.{}", parts[0], parts[1]))
                } else {
                    Some(reference.table.clone())
                }
            }
            DialectFamily::Sqlite => {
                if parts.len() == 2 {
                    Some(format!("{}.{}", parts[0], parts[1]))
                } else {
                    Some(reference.table.clone())
                }
            }
        }
    }

    pub fn foreign_key_table_name(
        self,
        reference: &TableReference,
        env: &DialectEnvironment,
    ) -> Option<String> {
        match self.family() {
            DialectFamily::MsSql => self.resolve_table(reference, env),
            DialectFamily::MySql => {
                if let Some(database) = reference.database.as_deref()
                    && !env.database.is_empty()
                    && !database.eq_ignore_ascii_case(&env.database)
                {
                    return None;
                }
                Some(reference.table.clone())
            }
            DialectFamily::Sqlite => Some(reference.table.clone()),
        }
    }

    pub fn normalize_table_name(self, name: &str, lower_case_table_names: Option<u8>) -> String {
        if self.family() == DialectFamily::MySql && lower_case_table_names == Some(1) {
            name.to_lowercase()
        } else {
            name.to_string()
        }
    }
}
