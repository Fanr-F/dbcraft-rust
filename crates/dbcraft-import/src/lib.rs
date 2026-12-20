//! Database import core: file parsers, SQL script import, cross-database table
//! import, type mapping and DDL generation.

pub mod csv;
pub mod engine;
pub mod json;
pub mod reporter;
pub mod script;
pub mod xlsx;

pub use csv::parse_csv;
pub use engine::{import_database_tables, import_table_data};
pub use json::parse_json;
pub use reporter::{ImportProgress, ImportReporter};
pub use script::{detect_sql_dialect, import_sql_script};
pub use xlsx::parse_xlsx;

use dbcraft_core::DbValue;
use dbcraft_sql::Dialect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DatabaseKind {
    Sqlite,
    Mysql,
    Mssql,
}

impl DatabaseKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
            Self::Mysql => "MySQL",
            Self::Mssql => "MSSQL",
        }
    }

    pub fn dialect(self) -> Dialect {
        match self {
            Self::Sqlite => Dialect::Sqlite,
            Self::Mysql => Dialect::MySql,
            Self::Mssql => Dialect::MsSql,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicalType {
    Integer,
    Real,
    Text,
    Boolean,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableData {
    pub columns: Vec<String>,
    pub types: Vec<LogicalType>,
    pub rows: Vec<Vec<DbValue>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnSpec {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub computed: bool,
    /// Only meaningful when describing an existing target table.
    pub has_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportTable {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: String,
    pub columns: Vec<ColumnSpec>,
    pub primary_key: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnTableExists {
    #[default]
    Fail,
    Skip,
    Replace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportOptions {
    pub on_exists: OnTableExists,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            on_exists: OnTableExists::Fail,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedTable {
    pub name: String,
    pub rows: u64,
    pub skipped: bool,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportOutcome {
    pub statements: usize,
    pub rows: u64,
    pub tables: Vec<ImportedTable>,
}

impl ImportOutcome {
    pub fn merge(&mut self, other: ImportOutcome) {
        self.statements += other.statements;
        self.rows += other.rows;
        self.tables.extend(other.tables);
    }
}

/// Target SQL type for a file-inferred logical type.
pub fn inferred_sql_type(kind: DatabaseKind, ty: LogicalType) -> &'static str {
    match (kind, ty) {
        (DatabaseKind::Sqlite, LogicalType::Integer) => "INTEGER",
        (DatabaseKind::Sqlite, LogicalType::Real) => "REAL",
        (DatabaseKind::Sqlite, LogicalType::Text) => "TEXT",
        (DatabaseKind::Sqlite, LogicalType::Boolean) => "INTEGER",
        (DatabaseKind::Mysql, LogicalType::Integer) => "BIGINT",
        (DatabaseKind::Mysql, LogicalType::Real) => "DOUBLE",
        (DatabaseKind::Mysql, LogicalType::Text) => "LONGTEXT",
        (DatabaseKind::Mysql, LogicalType::Boolean) => "TINYINT(1)",
        (DatabaseKind::Mssql, LogicalType::Integer) => "BIGINT",
        (DatabaseKind::Mssql, LogicalType::Real) => "FLOAT",
        (DatabaseKind::Mssql, LogicalType::Text) => "NVARCHAR(MAX)",
        (DatabaseKind::Mssql, LogicalType::Boolean) => "BIT",
    }
}

pub fn quote_identifier(kind: DatabaseKind, identifier: &str) -> String {
    match kind {
        DatabaseKind::Sqlite => format!("\"{}\"", identifier.replace('"', "\"\"")),
        DatabaseKind::Mysql => format!("`{}`", identifier.replace('`', "``")),
        DatabaseKind::Mssql => format!("[{}]", identifier.replace(']', "]]")),
    }
}

pub fn qualified_table(
    kind: DatabaseKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
) -> String {
    match kind {
        DatabaseKind::Sqlite => quote_identifier(kind, table),
        DatabaseKind::Mysql => match database.filter(|value| !value.is_empty()) {
            Some(database) => format!(
                "{}.{}",
                quote_identifier(kind, database),
                quote_identifier(kind, table)
            ),
            None => quote_identifier(kind, table),
        },
        DatabaseKind::Mssql => {
            let mut parts = Vec::new();
            if let Some(database) = database.filter(|value| !value.is_empty()) {
                parts.push(quote_identifier(kind, database));
            }
            if let Some(schema) = schema.filter(|value| !value.is_empty()) {
                parts.push(quote_identifier(kind, schema));
            }
            parts.push(quote_identifier(kind, table));
            parts.join(".")
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TypeFamily {
    Boolean,
    Integer,
    Decimal,
    Real,
    Text(Option<u32>),
    Json,
    Xml,
    Date,
    Time,
    DateTime,
    Uuid,
    Binary,
}

struct ParsedType {
    base: String,
    args: Vec<String>,
}

fn parse_type(raw: &str) -> ParsedType {
    let trimmed = raw.trim();
    let (base_part, args) = match trimmed.find('(') {
        Some(open) => {
            let base = &trimmed[..open];
            let rest = &trimmed[open + 1..];
            let args_part = rest.find(')').map_or(rest, |close| &rest[..close]);
            let args = args_part
                .split(',')
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect();
            (base, args)
        }
        None => (trimmed, Vec::new()),
    };
    let base = base_part
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    ParsedType { base, args }
}

fn classify_type(source: DatabaseKind, parsed: &ParsedType) -> TypeFamily {
    let base = parsed.base.as_str();
    let first_arg = parsed.args.first().map(String::as_str);
    let length = first_arg.and_then(|value| value.parse::<u32>().ok());
    match base {
        "BOOL" | "BOOLEAN" | "BIT" => TypeFamily::Boolean,
        "TINYINT" if source == DatabaseKind::Mysql && first_arg == Some("1") => {
            TypeFamily::Boolean
        }
        "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "INTEGER" | "BIGINT" | "INT2"
        | "INT4" | "INT8" | "SERIAL" | "BIGSERIAL" | "YEAR" => TypeFamily::Integer,
        "DECIMAL" | "NUMERIC" | "MONEY" | "SMALLMONEY" | "NUMBER" => TypeFamily::Decimal,
        "FLOAT" | "REAL" | "DOUBLE" | "DOUBLE PRECISION" | "FLOAT4" | "FLOAT8" => {
            TypeFamily::Real
        }
        "CHAR" | "CHARACTER" | "CHARACTER VARYING" | "NCHAR" | "VARCHAR" | "NVARCHAR" => {
            TypeFamily::Text(length.filter(|value| *value > 0))
        }
        "TEXT" | "TINYTEXT" | "MEDIUMTEXT" | "LONGTEXT" | "NTEXT" | "CLOB" | "NCLOB"
        | "ENUM" | "SET" => TypeFamily::Text(None),
        "JSON" | "JSONB" => TypeFamily::Json,
        "XML" => TypeFamily::Xml,
        "DATE" => TypeFamily::Date,
        "TIME" => TypeFamily::Time,
        "DATETIME" | "DATETIME2" | "SMALLDATETIME" | "TIMESTAMP" | "DATETIMEOFFSET" => {
            TypeFamily::DateTime
        }
        value if value.starts_with("TIMESTAMP") => TypeFamily::DateTime,
        "UUID" | "UNIQUEIDENTIFIER" | "GUID" => TypeFamily::Uuid,
        "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB" | "BINARY" | "VARBINARY" | "IMAGE"
        | "BYTEA" | "RAW" | "LONG RAW" => TypeFamily::Binary,
        _ => fallback_family(base),
    }
}

fn fallback_family(base: &str) -> TypeFamily {
    if base.is_empty() {
        return TypeFamily::Text(None);
    }
    if base.contains("INT") {
        TypeFamily::Integer
    } else if base.contains("CHAR") || base.contains("CLOB") || base.contains("TEXT") {
        TypeFamily::Text(None)
    } else if base.contains("BLOB") || base.contains("BIN") {
        TypeFamily::Binary
    } else if base.contains("REAL") || base.contains("FLOA") || base.contains("DOUB") {
        TypeFamily::Real
    } else if base.contains("DEC") || base.contains("NUM") {
        TypeFamily::Decimal
    } else if base.contains("DATE") || base.contains("TIME") {
        TypeFamily::DateTime
    } else {
        TypeFamily::Text(None)
    }
}

fn decimal_type(kind: DatabaseKind, args: &[String]) -> String {
    let precision = args.first().and_then(|value| value.parse::<u32>().ok());
    let scale = args
        .get(1)
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0);
    let valid = match (kind, precision) {
        (DatabaseKind::Mysql, Some(p)) => (1..=65).contains(&p) && scale <= 30 && scale <= p,
        (DatabaseKind::Mssql, Some(p)) => (1..=38).contains(&p) && scale <= p,
        _ => false,
    };
    match kind {
        DatabaseKind::Sqlite => "NUMERIC".to_string(),
        DatabaseKind::Mysql | DatabaseKind::Mssql => {
            if valid {
                format!("DECIMAL({},{scale})", precision.unwrap_or(38))
            } else {
                "DECIMAL(38,10)".to_string()
            }
        }
    }
}

fn format_family(kind: DatabaseKind, family: TypeFamily, args: &[String]) -> String {
    match family {
        TypeFamily::Boolean => match kind {
            DatabaseKind::Sqlite => "INTEGER".into(),
            DatabaseKind::Mysql => "TINYINT(1)".into(),
            DatabaseKind::Mssql => "BIT".into(),
        },
        TypeFamily::Integer => match kind {
            DatabaseKind::Sqlite => "INTEGER".into(),
            DatabaseKind::Mysql | DatabaseKind::Mssql => "BIGINT".into(),
        },
        TypeFamily::Decimal => decimal_type(kind, args),
        TypeFamily::Real => match kind {
            DatabaseKind::Sqlite => "REAL".into(),
            DatabaseKind::Mysql => "DOUBLE".into(),
            DatabaseKind::Mssql => "FLOAT".into(),
        },
        TypeFamily::Text(length) => match kind {
            DatabaseKind::Sqlite => "TEXT".into(),
            DatabaseKind::Mysql => match length {
                Some(length) if length <= 16_383 => format!("VARCHAR({length})"),
                _ => "LONGTEXT".into(),
            },
            DatabaseKind::Mssql => match length {
                Some(length) if length <= 4_000 => format!("NVARCHAR({length})"),
                _ => "NVARCHAR(MAX)".into(),
            },
        },
        TypeFamily::Json => match kind {
            DatabaseKind::Sqlite => "TEXT".into(),
            DatabaseKind::Mysql => "JSON".into(),
            DatabaseKind::Mssql => "NVARCHAR(MAX)".into(),
        },
        TypeFamily::Xml => match kind {
            DatabaseKind::Sqlite => "TEXT".into(),
            DatabaseKind::Mysql => "LONGTEXT".into(),
            DatabaseKind::Mssql => "XML".into(),
        },
        TypeFamily::Date => match kind {
            DatabaseKind::Sqlite => "TEXT".into(),
            DatabaseKind::Mysql => "DATE".into(),
            DatabaseKind::Mssql => "DATE".into(),
        },
        TypeFamily::Time => match kind {
            DatabaseKind::Sqlite => "TEXT".into(),
            DatabaseKind::Mysql => "TIME".into(),
            DatabaseKind::Mssql => "TIME".into(),
        },
        TypeFamily::DateTime => match kind {
            DatabaseKind::Sqlite => "TEXT".into(),
            DatabaseKind::Mysql => "DATETIME".into(),
            DatabaseKind::Mssql => "DATETIME2".into(),
        },
        TypeFamily::Uuid => match kind {
            DatabaseKind::Sqlite => "TEXT".into(),
            DatabaseKind::Mysql => "CHAR(36)".into(),
            DatabaseKind::Mssql => "UNIQUEIDENTIFIER".into(),
        },
        TypeFamily::Binary => match kind {
            DatabaseKind::Sqlite => "BLOB".into(),
            DatabaseKind::Mysql => "LONGBLOB".into(),
            DatabaseKind::Mssql => "VARBINARY(MAX)".into(),
        },
    }
}

/// Maps a source column type string to the target dialect's SQL type.
pub fn map_column_type(
    source: DatabaseKind,
    source_type: &str,
    target: DatabaseKind,
) -> String {
    let parsed = parse_type(source_type);
    let family = classify_type(source, &parsed);
    format_family(target, family, &parsed.args)
}

/// `CREATE TABLE` for a file import whose columns come from type inference.
pub fn create_table_sql_for_data(
    kind: DatabaseKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    columns: &[String],
    types: &[LogicalType],
) -> String {
    let mut definitions = Vec::with_capacity(columns.len());
    for (index, column) in columns.iter().enumerate() {
        let ty = types.get(index).copied().unwrap_or(LogicalType::Text);
        definitions.push(format!(
            "  {} {}",
            quote_identifier(kind, column),
            inferred_sql_type(kind, ty)
        ));
    }
    format!(
        "CREATE TABLE {} (\n{}\n)",
        qualified_table(kind, database, schema, table),
        definitions.join(",\n")
    )
}

/// `CREATE TABLE` for a cross-database table import.
pub fn create_table_sql(
    source_kind: DatabaseKind,
    target_kind: DatabaseKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &ImportTable,
) -> Result<String, String> {
    let storage: Vec<&ColumnSpec> = table
        .columns
        .iter()
        .filter(|column| !column.computed)
        .collect();
    if storage.is_empty() {
        return Err(format!("表 {} 没有可导入的列", table.name));
    }

    let mut primary_key: Vec<String> = if table.primary_key.is_empty() {
        storage
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| column.name.clone())
            .collect()
    } else {
        table.primary_key.clone()
    };
    if primary_key.is_empty() {
        primary_key = storage
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| column.name.clone())
            .collect();
    }
    // Resolve to the actual column casing and reject unknown key columns.
    let mut resolved_key = Vec::new();
    for key in &primary_key {
        let found = storage
            .iter()
            .find(|column| column.name.eq_ignore_ascii_case(key))
            .ok_or_else(|| format!("表 {} 的主键列 {key} 不存在", table.name))?;
        if !resolved_key
            .iter()
            .any(|name: &String| name.eq_ignore_ascii_case(&found.name))
        {
            resolved_key.push(found.name.clone());
        }
    }
    primary_key = resolved_key;

    let auto_columns: Vec<&ColumnSpec> = storage
        .iter()
        .copied()
        .filter(|column| column.auto_increment)
        .collect();
    if auto_columns.len() > 1 {
        return Err(format!("表 {} 不支持多个自增列", table.name));
    }
    let auto_column = auto_columns.first().copied();
    if let Some(auto_column) = auto_column {
        if primary_key.is_empty() {
            primary_key.push(auto_column.name.clone());
        }
        if primary_key.len() > 1 {
            return Err(format!("表 {} 的复合主键不支持自增", table.name));
        }
        if target_kind == DatabaseKind::Sqlite
            && (primary_key.len() != 1
                || !primary_key[0].eq_ignore_ascii_case(&auto_column.name))
        {
            return Err(format!(
                "表 {} 的自增列必须是 SQLite 的单一主键",
                table.name
            ));
        }
    }

    let mut definitions = Vec::with_capacity(storage.len() + 1);
    for column in &storage {
        let is_pk = primary_key
            .iter()
            .any(|key| key.eq_ignore_ascii_case(&column.name));
        let quoted = quote_identifier(target_kind, &column.name);
        let sql_type = map_column_type(source_kind, &column.data_type, target_kind);
        let mut definition;
        if column.auto_increment {
            match target_kind {
                DatabaseKind::Sqlite => {
                    definition = format!("  {quoted} INTEGER PRIMARY KEY AUTOINCREMENT");
                }
                DatabaseKind::Mysql => {
                    definition = format!("  {quoted} {sql_type} NOT NULL AUTO_INCREMENT");
                }
                DatabaseKind::Mssql => {
                    definition = format!("  {quoted} {sql_type} IDENTITY(1,1) NOT NULL");
                }
            }
        } else {
            definition = format!("  {quoted} {sql_type}");
            if !column.nullable || is_pk {
                definition.push_str(" NOT NULL");
            }
        }
        definitions.push(definition);
    }

    let inline_sqlite_auto = target_kind == DatabaseKind::Sqlite && auto_column.is_some();
    if !primary_key.is_empty() && !inline_sqlite_auto {
        let keys = primary_key
            .iter()
            .map(|key| quote_identifier(target_kind, key))
            .collect::<Vec<_>>()
            .join(", ");
        definitions.push(format!("  PRIMARY KEY ({keys})"));
    }

    Ok(format!(
        "CREATE TABLE {} (\n{}\n)",
        qualified_table(target_kind, database, schema, &table.name),
        definitions.join(",\n")
    ))
}
