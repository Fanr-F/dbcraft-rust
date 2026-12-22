//! Dialect-aware SQL completion core, ported from the reference Electron
//! app's `packages/sql-completion` package.
//!
//! Modules mirror the reference layout:
//! - `core`: context scanning, candidate helpers, ranking, snippets, signatures;
//! - `dialects`: per-dialect object identity and system-object policies;
//! - `engine`: candidate assembly over the catalog metadata;
//! - `keywords`: generated keyword word lists;
//! - `analysis`: AST-based table/alias/CTE extraction via `sqlparser`.

mod analysis;
mod core;
mod dialects;
mod engine;
mod extras;
mod keywords;
mod mssql;
mod mysql;
mod symbols;
mod system_objects;

pub use analysis::{analyze_statement, clear_analysis_cache, StatementAnalysis};
pub use core::*;
pub use dialects::*;
pub use engine::*;
pub use keywords::{SQL_KEYWORD_LIST, dialect_keyword_words};
pub use symbols::{
    clear_script_symbols_cache, extract_script_symbols, ScriptSymbols, SymbolScope, VariableInfo,
};

use std::sync::Arc;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub enum CompletionKind {
    #[default]
    Keyword,
    Function,
    Type,
    Table,
    View,
    Procedure,
    Column,
    Variable,
    Alias,
    Index,
    Schema,
    Database,
    Snippet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub insert: String,
    pub detail: String,
    pub kind: CompletionKind,
    /// Byte range in the original SQL replaced when the item is accepted.
    pub replace_start: usize,
    pub replace_end: usize,
    /// Optional caret offset (bytes) inside `insert`.
    pub cursor_offset: Option<usize>,
    /// Character indices in `label` matched by the typed needle.
    pub matches: Vec<usize>,
    /// Snippet id when the item is a snippet.
    pub snippet_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoutineKind {
    Procedure,
    Function,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutineInfo {
    /// MySQL / MSSQL database.
    pub database: Option<String>,
    /// MSSQL schema; `None` for MySQL.
    pub schema: Option<String>,
    pub name: String,
    pub kind: RoutineKind,
    /// True for table-valued functions (`IF`/`TF`/`FT` in MSSQL), which may
    /// appear in FROM/JOIN; scalar functions and procedures may not.
    pub table_valued: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventInfo {
    /// MySQL database that owns the event.
    pub database: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Catalog {
    pub tables: Vec<TableInfo>,
    pub views: Vec<TableInfo>,
    pub routines: Vec<RoutineInfo>,
    /// MySQL scheduled events loaded from `information_schema.EVENTS`.
    pub events: Vec<EventInfo>,
    /// Existing MySQL accounts (`'user'@'host'`) for account-management clauses.
    pub users: Vec<String>,
    /// Existing MySQL roles for role-management clauses.
    pub roles: Vec<String>,
    /// Existing MySQL tablespaces.
    pub tablespaces: Vec<String>,
    /// Existing MySQL foreign servers.
    pub servers: Vec<String>,
    /// Existing MySQL NDB logfile groups.
    pub logfile_groups: Vec<String>,
    /// Databases known for the connection (MSSQL / MySQL; SQLite may list
    /// `main` and attached databases).
    pub databases: Vec<String>,
    pub active_database: Option<String>,
    pub active_schema: Option<String>,
    /// User-defined snippets.
    pub snippets: Vec<SnippetInfo>,
    /// System objects loaded from the server (catalog views, DMVs, DMFs and
    /// system stored procedures) even when the object tree hides them.
    pub system_objects: Vec<SystemObjectInfo>,
    /// Server version string when known (used for version-aware keywords).
    pub server_version: Option<String>,
    /// MySQL `lower_case_table_names` value when known.
    pub lower_case_table_names: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemObjectInfo {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: String,
    pub kind: CompletionObjectKind,
    pub extended: bool,
    pub columns: Vec<ColumnInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SnippetScope {
    #[default]
    All,
    MsSql,
    MySql,
    Sqlite,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetInfo {
    /// Short prefix typed in the editor; shown as the completion label.
    pub prefix: String,
    /// Human readable description; when empty the completion detail falls
    /// back to the first line of `body`.
    pub name: String,
    pub body: String,
    pub scope: SnippetScope,
    pub enabled: bool,
    pub boost: i32,
    pub id: Option<String>,
}

impl SnippetInfo {
    pub fn new(prefix: impl Into<String>, name: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            name: name.into(),
            body: body.into(),
            scope: SnippetScope::All,
            enabled: true,
            boost: 0,
            id: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignKeyInfo {
    pub columns: Vec<String>,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
}

impl Default for ForeignKeyInfo {
    fn default() -> Self {
        Self {
            columns: Vec::new(),
            referenced_table: String::new(),
            referenced_columns: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TableInfo {
    /// MySQL / MSSQL database, when the catalog spans databases.
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: String,
    pub columns: Vec<ColumnInfo>,
    pub foreign_keys: Vec<ForeignKeyInfo>,
    /// Indexes defined on the table. Used by SQL Server table hints such as
    /// `WITH (INDEX = ix_name)` and `FORCESEEK (ix_name (...))`.
    pub indexes: Vec<IndexInfo>,
    /// Triggers defined on the table (MSSQL `ENABLE/DISABLE TRIGGER` etc.).
    pub triggers: Vec<TriggerInfo>,
    /// Constraint names (primary/unique/FK/CHECK) for `DROP CONSTRAINT` etc.
    pub constraints: Vec<String>,
    /// Partition names for MySQL `PARTITION (...)` clauses.
    pub partitions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TriggerInfo {
    pub name: String,
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct IndexInfo {
    pub name: String,
    pub columns: Vec<String>,
    pub included: Vec<String>,
    pub unique: bool,
    pub primary: bool,
}

impl IndexInfo {
    pub fn new(name: impl Into<String>, columns: Vec<String>) -> Self {
        Self {
            name: name.into(),
            columns,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub primary_key: bool,
}

impl ColumnInfo {
    pub fn new(name: impl Into<String>, data_type: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            data_type: data_type.into(),
            primary_key: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableReference {
    pub raw: String,
    pub parts: Vec<String>,
    pub table: String,
    pub schema: Option<String>,
    pub database: Option<String>,
    pub alias: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VirtualTable {
    pub name: String,
    pub columns: Vec<String>,
    /// Optional column types for host-derived virtual tables (temp tables).
    pub column_types: Vec<(String, String)>,
    /// Optional detail label (e.g. 临时表 / 表变量).
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompletionContext {
    /// Complete identifier fragment touching the cursor, e.g. `u.na`.
    pub prefix: String,
    /// Byte offset where the fragment starts.
    pub start: usize,
    /// Part after the last dot to match/replace.
    pub needle: String,
    /// Part before the last dot.
    pub qualifier: String,
    pub replace_start: usize,
    pub replace_end: usize,
    /// Statement under the cursor (without trailing semicolon).
    pub statement: String,
    pub statement_start: usize,
    pub tables: Vec<TableReference>,
    pub clause: String,
    /// Unified position expectation derived from `clause` (and qualifier /
    /// insert-column-list state). Candidate sources use this instead of
    /// scattering clause string checks across the engine.
    pub slot: CompletionSlot,
    pub wildcard: bool,
    pub in_literal: bool,
    pub depth: usize,
    pub insert_column_list: bool,
    pub insert_table: Option<TableReference>,
    /// MSSQL DML trigger target table while the cursor is inside the trigger
    /// body (kept across `;`-separated statements in the same batch).
    pub trigger_target: Option<String>,
}

impl CompletionContext {
    /// Whether completion is allowed while the cursor is inside a string
    /// literal (currently MySQL `SHOW VARIABLES LIKE '<pattern>'`).
    pub fn allows_literal_completion(&self) -> bool {
        self.clause == "mysql-show-variables-like"
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionCandidate {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    pub insert_text: Option<String>,
    pub priority: Option<i32>,
    pub boost: i32,
    pub table: Option<String>,
    pub schema: Option<String>,
    pub primary_key: bool,
    pub snippet_id: Option<String>,
    /// Character indices matched by the typed needle (for highlighting).
    pub matches: Vec<usize>,
    /// App-specific usage frequency used as a late tie-breaker.
    pub usage: u64,
}

impl Default for CompletionCandidate {
    fn default() -> Self {
        Self {
            label: String::new(),
            kind: CompletionKind::Keyword,
            detail: None,
            insert_text: None,
            priority: None,
            boost: 0,
            table: None,
            schema: None,
            primary_key: false,
            snippet_id: None,
            matches: Vec::new(),
            usage: 0,
        }
    }
}

impl CompletionCandidate {
    pub fn new(label: impl Into<String>, kind: CompletionKind) -> Self {
        Self {
            label: label.into(),
            kind,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupObject {
    pub name: String,
    pub kind: CompletionKind,
    pub schema: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompletionGroups {
    pub keywords: Arc<[String]>,
    pub functions: Arc<[String]>,
    pub objects: Vec<GroupObject>,
    pub databases: Vec<String>,
    pub schemas: Vec<String>,
}

/// Completion metadata object (mirrors the reference `CompletionObject`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionObject {
    pub name: String,
    pub kind: CompletionObjectKind,
    pub schema: Option<String>,
    pub extended: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionObjectKind {
    Table,
    View,
    /// Table-valued function (MSSQL DMF / inline or multi-statement TVF);
    /// valid as a relation in FROM/JOIN.
    TableFunction,
    /// Scalar function; valid in expressions, not as a relation.
    Function,
    Procedure,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionColumn {
    pub name: String,
    pub data_type: Option<String>,
    pub primary_key: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionForeignKey {
    pub table: String,
    pub columns: Vec<String>,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetadataTarget {
    pub scope: SystemScope,
    pub database: String,
    pub schema: Option<String>,
    pub table: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemScope {
    User,
    System,
}

pub trait CompletionMetadataProvider {
    fn load_user_objects(&self, database: &str) -> Vec<CompletionObject>;
    fn load_system_objects(&self, database: &str) -> Vec<CompletionObject>;
    fn load_columns(
        &self,
        target: &MetadataTarget,
        qualified_name: &str,
    ) -> Vec<CompletionColumn>;
    fn load_foreign_keys(
        &self,
        target: &MetadataTarget,
        qualified_name: &str,
    ) -> Vec<CompletionForeignKey>;
    fn load_indexes(
        &self,
        _target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<IndexInfo> {
        Vec::new()
    }
    fn load_all_indexes(&self) -> Vec<IndexInfo> {
        Vec::new()
    }
    fn load_triggers(
        &self,
        _target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<TriggerInfo> {
        Vec::new()
    }
    fn load_all_triggers(&self) -> Vec<TriggerInfo> {
        Vec::new()
    }
    fn load_constraints(
        &self,
        _target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<String> {
        Vec::new()
    }
    fn load_partitions(
        &self,
        _target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<String> {
        Vec::new()
    }
    fn load_events(&self, _database: &str) -> Vec<String> {
        Vec::new()
    }
    fn load_users(&self) -> Vec<String> {
        Vec::new()
    }
    fn load_roles(&self) -> Vec<String> {
        Vec::new()
    }
    fn load_tablespaces(&self) -> Vec<String> {
        Vec::new()
    }
    fn load_servers(&self) -> Vec<String> {
        Vec::new()
    }
    fn load_logfile_groups(&self) -> Vec<String> {
        Vec::new()
    }
}
