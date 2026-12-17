//! AST-based statement analysis, ported from the reference app's
//! `utils/sql-analysis.ts`.
//!
//! The reference app uses `node-sql-parser` to extract table references,
//! aliases and CTE output columns for complete statements, falling back to the
//! built-in scanner while the user is still typing incomplete SQL. This module
//! provides the same analyzer backed by the Rust `sqlparser` crate.
//!
//! Results are cached per dialect + statement (80 entries) so repeated
//! completion requests while typing do not re-parse the same statement.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::ControlFlow;
use std::sync::{LazyLock, Mutex};

use sqlparser::ast::{
    Cte, Expr, ObjectName, Query, SelectItem, SetExpr, Statement, TableAlias, TableFactor, Visit,
    Visitor,
};
use sqlparser::dialect::{MsSqlDialect, MySqlDialect, SQLiteDialect};
use sqlparser::parser::Parser;

use crate::dialect::Dialect;

use super::{TableReference, VirtualTable, is_keyword};

const CACHE_LIMIT: usize = 80;
const MAX_STATEMENT_LEN: usize = 50_000;

/// Result of AST analysis for one statement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatementAnalysis {
    /// Table references (including aliases) found anywhere in the statement.
    pub tables: Vec<TableReference>,
    /// CTE names with declared or SELECT-list-derived output columns.
    pub ctes: Vec<VirtualTable>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParserDialect {
    MySql,
    Sqlite,
    MsSql,
}

impl ParserDialect {
    fn from_dialect(dialect: Dialect) -> Self {
        match dialect {
            Dialect::MySql | Dialect::MariaDb => Self::MySql,
            Dialect::Sqlite => Self::Sqlite,
            Dialect::MsSql => Self::MsSql,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::MySql => "mysql",
            Self::Sqlite => "sqlite",
            Self::MsSql => "transactsql",
        }
    }

    fn parse(self, statement: &str) -> Result<Vec<Statement>, sqlparser::parser::ParserError> {
        match self {
            Self::MySql => Parser::parse_sql(&MySqlDialect {}, statement),
            Self::Sqlite => Parser::parse_sql(&SQLiteDialect {}, statement),
            Self::MsSql => Parser::parse_sql(&MsSqlDialect {}, statement),
        }
    }
}

static ANALYSIS_CACHE: LazyLock<Mutex<VecDeque<(String, Option<StatementAnalysis>)>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

fn cache_get(key: &str) -> Option<Option<StatementAnalysis>> {
    let cache = ANALYSIS_CACHE.lock().ok()?;
    cache
        .iter()
        .find(|(cached_key, _)| cached_key == key)
        .map(|(_, value)| value.clone())
}

fn cache_put(key: String, value: Option<StatementAnalysis>) -> Option<StatementAnalysis> {
    if let Ok(mut cache) = ANALYSIS_CACHE.lock() {
        cache.push_back((key, value.clone()));
        while cache.len() > CACHE_LIMIT {
            cache.pop_front();
        }
    }
    value
}

/// Clear the AST analysis cache (mainly for tests).
pub fn clear_analysis_cache() {
    if let Ok(mut cache) = ANALYSIS_CACHE.lock() {
        cache.clear();
    }
}

/// Parse `statement` and extract tables/aliases and CTE columns.
///
/// Returns `None` when the dialect is unsupported, the statement is empty or
/// larger than 50k bytes, SQL parsing fails (common while typing), or there is
/// no statement. Callers must fall back to the built-in scanner on `None`.
pub fn analyze_statement(statement: &str, dialect: Option<Dialect>) -> Option<StatementAnalysis> {
    let parser_dialect = ParserDialect::from_dialect(dialect?);
    if statement.trim().is_empty() || statement.len() > MAX_STATEMENT_LEN {
        return None;
    }
    let key = format!("{}\0{}", parser_dialect.key(), statement);
    if let Some(cached) = cache_get(&key) {
        return cached;
    }
    if matches!(parser_dialect, ParserDialect::MsSql) {
        let analysis = crate::tsql::analyze_statement(statement);
        let converted = StatementAnalysis {
            tables: analysis
                .tables
                .into_iter()
                .map(|table| TableReference {
                    raw: table.raw,
                    parts: table.parts,
                    table: table.table,
                    schema: table.schema,
                    database: table.database,
                    alias: table.alias,
                })
                .collect(),
            ctes: analysis
                .ctes
                .into_iter()
                .map(|cte| VirtualTable {
                    name: cte.name,
                    columns: cte.columns,
                    ..VirtualTable::default()
                })
                .collect(),
        };
        return cache_put(key, Some(converted));
    }
    let statements = match parser_dialect.parse(statement) {
        Ok(statements) => statements,
        Err(_) => return cache_put(key, None),
    };
    let Some(statement_ast) = statements.first() else {
        return cache_put(key, None);
    };
    let mut visitor = AnalyzerVisitor {
        dialect: parser_dialect,
        out: StatementAnalysis::default(),
        seen_tables: HashSet::new(),
        seen_ctes: HashSet::new(),
        pending_aliases: HashMap::new(),
    };
    let _ = statement_ast.visit(&mut visitor);
    cache_put(key, Some(visitor.out))
}

struct AnalyzerVisitor {
    dialect: ParserDialect,
    out: StatementAnalysis,
    seen_tables: HashSet<String>,
    seen_ctes: HashSet<String>,
    /// Alias captured by `pre_visit_table_factor`, consumed by the immediately
    /// following `pre_visit_relation` for the same table factor.
    pending_aliases: HashMap<String, String>,
}

impl AnalyzerVisitor {
    fn push_table(&mut self, parts: Vec<String>, alias: Option<String>) {
        let alias = alias.filter(|alias| !is_keyword(alias));
        let Some(table) = parts.last().cloned() else {
            return;
        };
        if table.is_empty() {
            return;
        }
        let (schema, database) = match self.dialect {
            ParserDialect::MsSql => {
                // Two parts are schema.table; three parts are
                // database.schema.table.
                if parts.len() >= 3 {
                    (Some(parts[parts.len() - 2].clone()), Some(parts[0].clone()))
                } else if parts.len() == 2 {
                    (Some(parts[0].clone()), None)
                } else {
                    (None, None)
                }
            }
            ParserDialect::MySql | ParserDialect::Sqlite => {
                // MySQL/SQLite's first part is the database (SQLite:
                // main/temp/ATTACH name).
                if parts.len() >= 2 {
                    (None, Some(parts[0].clone()))
                } else {
                    (None, None)
                }
            }
        };
        let raw = parts.join(".");
        let key = format!(
            "{}::{}",
            raw.to_lowercase(),
            alias
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
        );
        if !self.seen_tables.insert(key) {
            return;
        }
        self.out.tables.push(TableReference {
            raw,
            parts,
            table,
            schema,
            database,
            alias,
        });
    }

    fn collect_ctes(&mut self, query: &Query) {
        let Some(with) = &query.with else {
            return;
        };
        for cte in &with.cte_tables {
            let name = cte.alias.name.value.clone();
            if name.is_empty() {
                continue;
            }
            let key = name.to_lowercase();
            if !self.seen_ctes.insert(key) {
                continue;
            }
            let columns = cte_columns(cte);
            self.out.ctes.push(VirtualTable {
                name,
                columns,
                ..VirtualTable::default()
            });
        }
    }
}

impl Visitor for AnalyzerVisitor {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<Self::Break> {
        self.collect_ctes(query);
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, table_factor: &TableFactor) -> ControlFlow<Self::Break> {
        if let TableFactor::Table { name, alias, .. } = table_factor
            && let Some(alias) = alias
                .as_ref()
                .map(table_alias_name)
                .filter(|alias| !is_keyword(alias))
        {
            let parts = object_name_parts(name);
            if !parts.is_empty() {
                self.pending_aliases
                    .insert(parts.join(".").to_lowercase(), alias);
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_relation(&mut self, relation: &ObjectName) -> ControlFlow<Self::Break> {
        let parts = object_name_parts(relation);
        if parts.is_empty() {
            return ControlFlow::Continue(());
        }
        let key = parts.join(".").to_lowercase();
        let alias = self.pending_aliases.remove(&key);
        self.push_table(parts, alias);
        ControlFlow::Continue(())
    }
}

fn object_name_parts(name: &ObjectName) -> Vec<String> {
    name.0
        .iter()
        .filter_map(|part| part.as_ident())
        .map(|ident| ident.value.clone())
        .collect()
}

fn table_alias_name(alias: &TableAlias) -> String {
    alias.name.value.clone()
}

fn cte_columns(cte: &Cte) -> Vec<String> {
    let declared: Vec<String> = cte
        .alias
        .columns
        .iter()
        .map(|column| column.name.value.clone())
        .filter(|name| !name.is_empty())
        .collect();
    if !declared.is_empty() {
        return declared;
    }
    query_output_columns(&cte.query)
}

fn query_output_columns(query: &Query) -> Vec<String> {
    set_expr_output_columns(&query.body)
}

fn set_expr_output_columns(expr: &SetExpr) -> Vec<String> {
    match expr {
        SetExpr::Select(select) => {
            let mut columns = Vec::new();
            for item in &select.projection {
                match item {
                    SelectItem::ExprWithAlias { alias, .. } => {
                        if !alias.value.is_empty() {
                            columns.push(alias.value.clone());
                        }
                    }
                    SelectItem::UnnamedExpr(expr) => {
                        if let Some(name) = expr_output_name(expr)
                            && name != "*"
                        {
                            columns.push(name);
                        }
                    }
                    _ => {}
                }
            }
            columns
        }
        SetExpr::Query(query) => query_output_columns(query),
        SetExpr::SetOperation { left, .. } => set_expr_output_columns(left),
        _ => Vec::new(),
    }
}

fn expr_output_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Identifier(ident) => Some(ident.value.clone()),
        Expr::CompoundIdentifier(parts) => parts.last().map(|ident| ident.value.clone()),
        Expr::Nested(inner) => expr_output_name(inner),
        _ => None,
    }
}
