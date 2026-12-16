use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::dialect::Dialect;

use super::keywords::{dialect_keyword_words, SQL_KEYWORD_LIST};
use super::{
    CompletionCandidate, CompletionContext, CompletionGroups, CompletionKind, SnippetInfo,
    SnippetScope, TableReference, VirtualTable,
};

pub fn relation_kinds_for_clause(clause: &str) -> Vec<CompletionKind> {
    if clause == "exec" || clause == "execute" {
        vec![CompletionKind::Procedure]
    } else if clause == "use" {
        vec![CompletionKind::Database]
    } else if ["from", "join", "into", "update", "table", "view"].contains(&clause) {
        vec![CompletionKind::Table, CompletionKind::View]
    } else {
        Vec::new()
    }
}

const COLUMN_CLAUSES: &[&str] = &[
    "select",
    "where",
    "on",
    "set",
    "order by",
    "group by",
    "having",
    "returning",
    "values",
];
const TABLE_CLAUSES: &[&str] = &["from", "join", "into", "update", "table", "view"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompletionExpectation {
    pub columns: bool,
    pub tables: bool,
    pub procedures: bool,
    pub schemas: bool,
    pub databases: bool,
    pub join_on: bool,
    pub column_names: bool,
}

pub fn completion_expectation(context: &CompletionContext) -> CompletionExpectation {
    let clause = context.clause.as_str();
    let table_position = TABLE_CLAUSES.contains(&clause);
    CompletionExpectation {
        columns: context.insert_column_list || COLUMN_CLAUSES.contains(&clause),
        tables: table_position,
        procedures: clause == "exec" || clause == "execute",
        schemas: table_position,
        databases: table_position || clause == "use",
        join_on: clause == "on",
        column_names: context.insert_column_list,
    }
}

/// Default presentation priority (smaller comes first).
pub fn completion_kind_priority(kind: CompletionKind) -> i32 {
    match kind {
        CompletionKind::Snippet | CompletionKind::Column => 0,
        CompletionKind::Alias => 1,
        CompletionKind::Table => 2,
        CompletionKind::View => 3,
        CompletionKind::Procedure => 4,
        CompletionKind::Schema => 5,
        CompletionKind::Database => 6,
        CompletionKind::Function => 7,
        CompletionKind::Keyword | CompletionKind::Type => 8,
    }
}

fn kind_score(kind: CompletionKind) -> i64 {
    match kind {
        CompletionKind::Column => 120,
        CompletionKind::Alias => 110,
        CompletionKind::Snippet => 105,
        CompletionKind::Table => 100,
        CompletionKind::View => 95,
        CompletionKind::Procedure => 85,
        CompletionKind::Schema => 60,
        CompletionKind::Database => 50,
        CompletionKind::Function => 30,
        CompletionKind::Keyword | CompletionKind::Type => 10,
    }
}

pub fn completion_kind_label(kind: CompletionKind) -> &'static str {
    match kind {
        CompletionKind::Keyword => "关键字",
        CompletionKind::Function => "函数",
        CompletionKind::Type => "类型",
        CompletionKind::Table => "表",
        CompletionKind::View => "视图",
        CompletionKind::Procedure => "存储过程",
        CompletionKind::Column => "列",
        CompletionKind::Alias => "别名",
        CompletionKind::Schema => "Schema",
        CompletionKind::Database => "数据库",
        CompletionKind::Snippet => "片段",
    }
}

/// Base candidates from the cursor context (keywords/functions/objects/schemas).
pub fn completion_candidates_for_context(
    context: &CompletionContext,
    groups: &CompletionGroups,
) -> Vec<CompletionCandidate> {
    if context.insert_column_list {
        return Vec::new();
    }
    if !context.qualifier.is_empty() || context.wildcard {
        return Vec::new();
    }
    if context.clause == "dbcc" || context.clause == "dbcc-with" {
        let labels: &[&str] = if context.clause == "dbcc" {
            DBCC_COMMANDS
        } else {
            DBCC_OPTIONS
        };
        return labels
            .iter()
            .map(|label| {
                let mut item = CompletionCandidate::new(*label, CompletionKind::Keyword);
                item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
                item.boost = 20;
                item
            })
            .collect();
    }
    let kinds = relation_kinds_for_clause(&context.clause);
    if context.clause == "use" {
        return groups
            .databases
            .iter()
            .map(|label| {
                let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Database);
                item.priority = Some(completion_kind_priority(CompletionKind::Database));
                item
            })
            .collect();
    }
    if !kinds.is_empty() {
        let mut candidates: Vec<CompletionCandidate> = groups
            .objects
            .iter()
            .filter(|object| kinds.contains(&object.kind))
            .map(|object| {
                let mut item = CompletionCandidate::new(object.name.clone(), object.kind);
                item.priority = Some(completion_kind_priority(object.kind));
                item.schema = object.schema.clone();
                item
            })
            .collect();
        if kinds.contains(&CompletionKind::Table) {
            for label in &groups.schemas {
                let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Schema);
                item.priority = Some(completion_kind_priority(CompletionKind::Schema));
                candidates.push(item);
            }
            for label in &groups.databases {
                let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Database);
                item.priority = Some(completion_kind_priority(CompletionKind::Database));
                candidates.push(item);
            }
        }
        return candidates;
    }
    let mut items = Vec::new();
    for label in &groups.keywords {
        let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Keyword);
        item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
        items.push(item);
    }
    for label in &groups.functions {
        let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Function);
        item.priority = Some(completion_kind_priority(CompletionKind::Function));
        items.push(item);
    }
    items
}

pub fn snippet_scope_for_dialect(dialect: Option<Dialect>) -> Option<SnippetScope> {
    match dialect {
        Some(Dialect::MsSql) => Some(SnippetScope::MsSql),
        Some(Dialect::MySql) | Some(Dialect::MariaDb) => Some(SnippetScope::MySql),
        Some(Dialect::Sqlite) => Some(SnippetScope::Sqlite),
        None => None,
    }
}

pub fn snippet_detail(name: &str, sql: &str) -> String {
    let name = name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    let first_line = sql
        .split(['\r', '\n'])
        .next()
        .unwrap_or("")
        .replace("$CURSOR$", "")
        .replace("{{cursor}}", "")
        .replace("{{selection}}", "")
        .replace("$SELECTEDTEXT$", "")
        .replace("$SELECTIONSTART$", "")
        .replace("$SELECTIONEND$", "");
    first_line.trim().chars().take(60).collect()
}

/// Snippet candidates: only when there is a typed prefix, not in strings/comments,
/// not qualified and not wildcard.
pub fn completion_snippet_candidates(
    snippets: &[SnippetInfo],
    context: &CompletionContext,
    dialect: Option<Dialect>,
) -> Vec<CompletionCandidate> {
    let needle = context.needle.trim();
    if needle.is_empty() || context.in_literal || !context.qualifier.is_empty() || context.wildcard
    {
        return Vec::new();
    }
    if context
        .prefix
        .chars()
        .any(|character| matches!(character, '[' | ']' | '`' | '"'))
    {
        return Vec::new();
    }
    let scope = snippet_scope_for_dialect(dialect);
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    let needle_lower = needle.to_lowercase();
    let needle_chars = needle.chars().count();
    for snippet in snippets {
        if !snippet.enabled {
            continue;
        }
        if snippet.scope != SnippetScope::All && Some(snippet.scope) != scope {
            continue;
        }
        let prefix = snippet.prefix.trim();
        if prefix.is_empty() || snippet.body.trim().is_empty() {
            continue;
        }
        if needle_chars < 2 && prefix.to_lowercase() != needle_lower {
            continue;
        }
        let key = prefix.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let detail = snippet_detail(&snippet.name, &snippet.body);
        let mut item = CompletionCandidate::new(prefix.to_string(), CompletionKind::Snippet);
        item.detail = Some(if detail.is_empty() {
            "片段".into()
        } else {
            detail
        });
        item.insert_text = Some(snippet.body.clone());
        item.priority = Some(completion_kind_priority(CompletionKind::Snippet));
        item.boost = snippet.boost;
        item.snippet_id = snippet.id.clone();
        result.push(item);
    }
    result
}

pub fn find_snippet_for_prefix<'a>(
    snippets: &'a [SnippetInfo],
    prefix: &str,
    dialect: Option<Dialect>,
) -> Option<&'a SnippetInfo> {
    let needle = prefix.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    let scope = snippet_scope_for_dialect(dialect);
    snippets.iter().find(|snippet| {
        snippet.enabled
            && (snippet.scope == SnippetScope::All || Some(snippet.scope) == scope)
            && snippet.prefix.trim().to_lowercase() == needle
    })
}

pub const DBCC_COMMANDS: &[&str] = &[
    "CHECKALLOC",
    "CHECKCATALOG",
    "CHECKCONSTRAINTS",
    "CHECKDB",
    "CHECKFILEGROUP",
    "CHECKIDENT",
    "CHECKPRIMARYFILE",
    "CHECKSTORAGE",
    "CHECKTABLE",
    "CLEANTABLE",
    "CLONEDATABASE",
    "DBINFO",
    "DBREINDEX",
    "DBREPAIR",
    "DROPCLEANBUFFERS",
    "FLUSHAUTHCACHE",
    "FLUSHPROCINDB",
    "FREEPROCCACHE",
    "FREESESSIONCACHE",
    "FREESYSTEMCACHE",
    "FREETABLECACHE",
    "HELP",
    "IND",
    "INDEXDEFRAG",
    "INPUTBUFFER",
    "LOGINFO",
    "OPENTRAN",
    "OUTPUTBUFFER",
    "PAGE",
    "PINTABLE",
    "PROCCACHE",
    "REINDEX",
    "SHOWCONTIG",
    "SHOWSTATISTICS",
    "SHOW_STATISTICS",
    "SHRINKDATABASE",
    "SHRINKFILE",
    "SQLPERF",
    "TRACEOFF",
    "TRACEON",
    "TRACESTATUS",
    "UNPINTABLE",
    "UPDATEUSAGE",
    "USEROPTIONS",
    "WRITETRACEFILE",
];

pub const DBCC_OPTIONS: &[&str] = &[
    "ALL_ERRORMSGS",
    "DATA_PURITY",
    "ESTIMATEONLY",
    "EXTENDED_LOGICAL_CHECKS",
    "HISTOGRAM",
    "MAXDOP",
    "NO_INFOMSGS",
    "NOINDEX",
    "PHYSICAL_ONLY",
    "STAT_IO",
    "STAT_TIME",
    "TABLERESULT",
    "TABLERESULTS",
];

const COMMON_KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "GROUP", "ORDER", "BY", "HAVING", "JOIN", "LEFT", "RIGHT",
    "INNER", "OUTER", "FULL", "CROSS", "ON", "AS", "AND", "OR", "NOT", "NULL", "IS", "IN",
    "LIKE", "BETWEEN", "EXISTS", "CASE", "WHEN", "THEN", "ELSE", "END", "DISTINCT", "TOP",
    "LIMIT", "OFFSET", "UNION", "ALL", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
    "CREATE", "TABLE", "VIEW", "INDEX", "ALTER", "DROP", "ADD", "COLUMN", "PRIMARY", "KEY",
    "FOREIGN", "REFERENCES", "UNIQUE", "DEFAULT", "CHECK", "CONSTRAINT", "EXEC", "EXECUTE",
    "DECLARE", "BEGIN", "COMMIT", "ROLLBACK", "USE", "WITH", "RETURNING", "OVER", "PARTITION",
];

const RESERVED_KEYWORDS: &[&str] = &[
    "select",
    "from",
    "where",
    "join",
    "left",
    "right",
    "inner",
    "outer",
    "full",
    "cross",
    "on",
    "using",
    "group",
    "by",
    "order",
    "having",
    "limit",
    "offset",
    "union",
    "all",
    "insert",
    "into",
    "values",
    "update",
    "set",
    "delete",
    "create",
    "alter",
    "drop",
    "table",
    "view",
    "index",
    "as",
    "and",
    "or",
    "not",
    "null",
    "is",
    "in",
    "exists",
    "between",
    "like",
    "case",
    "when",
    "then",
    "else",
    "end",
    "with",
    "returning",
];

pub fn is_keyword(value: &str) -> bool {
    let lower = value.to_lowercase();
    RESERVED_KEYWORDS.contains(&lower.as_str())
}

pub fn unquote_identifier(value: &str) -> String {
    value
        .trim_start_matches(|character| matches!(character, '`' | '"' | '['))
        .trim_end_matches(|character| matches!(character, '`' | '"' | ']'))
        .to_string()
}

/// Strip an already-typed `schema.` prefix from an object name.
pub fn strip_schema_prefix(name: &str, schema: &str) -> String {
    let prefix = format!("{schema}.");
    if name.to_lowercase().starts_with(&prefix.to_lowercase()) {
        name[prefix.len()..].to_string()
    } else {
        name.to_string()
    }
}

/// Complete object name for MSSQL: always include schema, without duplicating it.
pub fn qualified_object_name(name: &str, schema: Option<&str>) -> String {
    let Some(schema) = schema.map(str::trim).filter(|schema| !schema.is_empty()) else {
        return name.to_string();
    };
    let prefix = format!("{schema}.");
    if name.to_lowercase().starts_with(&prefix.to_lowercase()) {
        name.to_string()
    } else {
        format!("{schema}.{name}")
    }
}

fn split_identifier(token: &str) -> Vec<String> {
    token
        .split('.')
        .map(|part| unquote_identifier(part.trim()))
        .filter(|part| !part.is_empty())
        .collect()
}

pub fn split_qualifier(value: &str) -> Vec<String> {
    split_identifier(value)
}

pub const SQL_FUNCTIONS_SQLITE: &[&str] = &[
    "COUNT", "SUM", "AVG", "MIN", "MAX", "COALESCE", "IFNULL", "NULLIF", "LENGTH", "SUBSTR",
    "UPPER", "LOWER", "TRIM", "DATE", "TIME", "DATETIME", "STRFTIME", "JULIANDAY", "ROUND",
    "ABS", "RANDOM", "TYPEOF", "JSON_EXTRACT",
];
pub const SQL_FUNCTIONS_MYSQL: &[&str] = &[
    "COUNT",
    "SUM",
    "AVG",
    "MIN",
    "MAX",
    "COALESCE",
    "IFNULL",
    "NULLIF",
    "CONCAT",
    "GROUP_CONCAT",
    "NOW",
    "CURDATE",
    "CURTIME",
    "DATE_FORMAT",
    "STR_TO_DATE",
    "DATEDIFF",
    "DATE_ADD",
    "DATE_SUB",
    "JSON_EXTRACT",
    "JSON_UNQUOTE",
    "ROUND",
    "ABS",
    "LENGTH",
    "SUBSTRING",
    "UPPER",
    "LOWER",
];
pub const SQL_FUNCTIONS_MARIADB: &[&str] = &[
    "COUNT",
    "SUM",
    "AVG",
    "MIN",
    "MAX",
    "COALESCE",
    "IFNULL",
    "NULLIF",
    "CONCAT",
    "GROUP_CONCAT",
    "NOW",
    "CURDATE",
    "DATE_FORMAT",
    "STR_TO_DATE",
    "JSON_EXTRACT",
    "JSON_UNQUOTE",
    "ROUND",
    "ABS",
];
pub const SQL_FUNCTIONS_MSSQL: &[&str] = &[
    "COUNT",
    "SUM",
    "AVG",
    "MIN",
    "MAX",
    "COALESCE",
    "ISNULL",
    "NULLIF",
    "LEN",
    "CONCAT",
    "GETDATE",
    "SYSDATETIME",
    "DATEADD",
    "DATEDIFF",
    "FORMAT",
    "CONVERT",
    "CAST",
    "STRING_AGG",
    "JSON_VALUE",
    "JSON_QUERY",
    "ROUND",
    "ABS",
    "UPPER",
    "LOWER",
];

pub fn function_completions(dialect: Dialect) -> &'static [&'static str] {
    match dialect {
        Dialect::Sqlite => SQL_FUNCTIONS_SQLITE,
        Dialect::MySql => SQL_FUNCTIONS_MYSQL,
        Dialect::MariaDb => SQL_FUNCTIONS_MARIADB,
        Dialect::MsSql => SQL_FUNCTIONS_MSSQL,
    }
}

pub fn parse_server_version(version: Option<&str>) -> Option<(u32, u32)> {
    static VERSION_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d+)\.(\d+)").expect("version regex"));
    let captures = VERSION_RE.captures(version?)?;
    let major = captures.get(1)?.as_str().parse().ok()?;
    let minor = captures.get(2)?.as_str().parse().ok()?;
    Some((major, minor))
}

fn version_at_least(version: Option<&str>, major: u32, minor: u32) -> bool {
    match parse_server_version(version) {
        None => true,
        Some((actual_major, actual_minor)) => {
            actual_major > major || (actual_major == major && actual_minor >= minor)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SqlFeature {
    Cte,
    Window,
    Returning,
    Strict,
}

pub fn supports_sql_feature(
    dialect: Option<Dialect>,
    version: Option<&str>,
    feature: SqlFeature,
) -> bool {
    let Some(dialect) = dialect else {
        return true;
    };
    match feature {
        SqlFeature::Cte => match dialect {
            Dialect::MySql => version_at_least(version, 8, 0),
            Dialect::MariaDb => version_at_least(version, 10, 2),
            Dialect::Sqlite => version_at_least(version, 3, 8),
            Dialect::MsSql => true,
        },
        SqlFeature::Window => match dialect {
            Dialect::MySql => version_at_least(version, 8, 0),
            Dialect::MariaDb => version_at_least(version, 10, 2),
            Dialect::Sqlite => version_at_least(version, 3, 25),
            Dialect::MsSql => true,
        },
        SqlFeature::Returning => match dialect {
            Dialect::Sqlite => version_at_least(version, 3, 35),
            Dialect::MariaDb => version_at_least(version, 10, 5),
            _ => false,
        },
        SqlFeature::Strict => dialect == Dialect::Sqlite && version_at_least(version, 3, 37),
    }
}

const DIALECT_KEYWORDS_SQLITE: &[&str] = &[
    "ATTACH", "DETACH", "PRAGMA", "VACUUM", "REINDEX", "STRICT", "EXPLAIN",
];
const DIALECT_KEYWORDS_MYSQL: &[&str] = &["SHOW", "DESCRIBE", "EXPLAIN", "REPLACE", "IGNORE"];
const DIALECT_KEYWORDS_MSSQL: &[&str] = &[
    "TOP", "EXEC", "EXECUTE", "DECLARE", "PRINT", "MERGE", "PIVOT", "UNPIVOT", "TRY", "CATCH",
    "FETCH", "NEXT", "OUTPUT",
];

/// Keywords: base list + dialect words, filtered by server version.
pub fn keyword_completions(dialect: Option<Dialect>, version: Option<&str>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for keyword in SQL_KEYWORD_LIST {
        if seen.insert((*keyword).to_string()) {
            candidates.push((*keyword).to_string());
        }
    }
    if let Some(dialect) = dialect {
        for keyword in dialect_keyword_words(dialect) {
            let upper = keyword.to_uppercase();
            if seen.insert(upper.clone()) {
                candidates.push(upper);
            }
        }
        let extra: &[&str] = match dialect {
            Dialect::Sqlite => DIALECT_KEYWORDS_SQLITE,
            Dialect::MySql | Dialect::MariaDb => DIALECT_KEYWORDS_MYSQL,
            Dialect::MsSql => DIALECT_KEYWORDS_MSSQL,
        };
        for keyword in extra {
            if seen.insert((*keyword).to_string()) {
                candidates.push((*keyword).to_string());
            }
        }
    }
    candidates.retain(|keyword| {
        if keyword == "WITH" {
            supports_sql_feature(dialect, version, SqlFeature::Cte)
        } else if keyword == "OVER" || keyword == "PARTITION" {
            supports_sql_feature(dialect, version, SqlFeature::Window)
        } else if keyword == "RETURNING" {
            supports_sql_feature(dialect, version, SqlFeature::Returning)
        } else if keyword == "STRICT" {
            supports_sql_feature(dialect, version, SqlFeature::Strict)
        } else if keyword == "LIMIT" && dialect == Some(Dialect::MsSql) {
            false
        } else {
            true
        }
    });
    candidates
}

static SIMPLE_IDENTIFIER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_$]*$").expect("simple identifier regex"));

/// Quote an identifier unconditionally using the dialect's quote style.
pub fn quote_identifier(dialect: Dialect, name: &str) -> String {
    match dialect {
        Dialect::MySql | Dialect::MariaDb => format!("`{}`", name.replace('`', "``")),
        Dialect::MsSql => name
            .split('.')
            .map(|part| format!("[{}]", part.replace(']', "]]")))
            .collect::<Vec<_>>()
            .join("."),
        Dialect::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// Quote a completion identifier only when needed (not a simple non-keyword).
pub fn quote_completion_identifier(dialect: Option<Dialect>, name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return name.to_string();
    }
    if SIMPLE_IDENTIFIER_RE.is_match(trimmed) && !is_keyword(trimmed) {
        return trimmed.to_string();
    }
    quote_identifier(dialect.unwrap_or(Dialect::Sqlite), trimmed)
}

pub fn normalize_completion_name_case(name: &str, lower_case_table_names: Option<u8>) -> String {
    if lower_case_table_names == Some(1) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

pub(crate) fn char_at(text: &str, index: usize) -> Option<char> {
    text.get(index..)?.chars().next()
}

pub(crate) fn prev_char(text: &str, index: usize) -> Option<(usize, char)> {
    let end = index.min(text.len());
    let character = text.get(..end)?.chars().next_back()?;
    Some((end - character.len_utf8(), character))
}

fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = open;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn top_level_from(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => depth = (depth - 1).max(0),
            _ => {
                if depth == 0
                    && text
                        .get(index..index + 4)
                        .is_some_and(|word| word.eq_ignore_ascii_case("from"))
                {
                    let boundary = text
                        .get(index + 4..)
                        .and_then(|rest| rest.chars().next())
                        .map(|character| !(character.is_ascii_alphanumeric() || character == '_'))
                        .unwrap_or(true);
                    if boundary {
                        return Some(index);
                    }
                }
            }
        }
        index += 1;
    }
    None
}

static AS_ALIAS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.*?)\s+as\s+([A-Za-z_][A-Za-z0-9_$]*)$").expect("alias regex")
});
static BARE_COLUMN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Za-z_][A-Za-z0-9_$]*\.)*([A-Za-z_][A-Za-z0-9_$]*)$")
        .expect("bare column regex")
});
static TRAILING_WORD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(.*[^\s])\s+([A-Za-z_][A-Za-z0-9_$]*)$").expect("trailing word regex")
});

fn select_list_columns(select_sql: &str) -> Vec<String> {
    let text = select_sql.trim();
    if !text
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("select"))
    {
        return Vec::new();
    }
    let boundary = text
        .get(6..)
        .and_then(|rest| rest.chars().next())
        .map(|character| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(true);
    if !boundary {
        return Vec::new();
    }
    let trimmed = text[6..].trim_start();
    let stripped = ["distinct", "all"].iter().find_map(|word| {
        trimmed
            .get(..word.len())
            .filter(|prefix| prefix.eq_ignore_ascii_case(word))
            .and_then(|_| trimmed.get(word.len()..))
            .filter(|rest| {
                rest.chars()
                    .next()
                    .map(char::is_whitespace)
                    .unwrap_or(false)
            })
            .map(str::trim_start)
    });
    let body = stripped.unwrap_or(trimmed);
    let list = match top_level_from(body) {
        Some(index) => &body[..index],
        None => body,
    };
    let mut items = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for character in list.chars() {
        match character {
            '(' => {
                depth += 1;
                current.push(character);
            }
            ')' => {
                depth = (depth - 1).max(0);
                current.push(character);
            }
            ',' if depth == 0 => items.push(std::mem::take(&mut current)),
            _ => current.push(character),
        }
    }
    if !current.trim().is_empty() {
        items.push(current);
    }
    let mut columns = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        let expression = item.trim();
        if expression.is_empty() || expression == "*" || expression.ends_with(".*") {
            continue;
        }
        let name = if let Some(captures) = AS_ALIAS_RE.captures(expression) {
            captures.get(2).map(|value| value.as_str().to_string())
        } else if let Some(captures) = BARE_COLUMN_RE.captures(expression) {
            captures.get(1).map(|value| value.as_str().to_string())
        } else if let Some(captures) = TRAILING_WORD_RE.captures(expression) {
            let left = captures.get(1).map(|value| value.as_str()).unwrap_or("");
            if left
                .trim_end()
                .chars()
                .last()
                .is_some_and(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '|' | '&' | '<' | '>' | '='))
            {
                None
            } else {
                captures.get(2).map(|value| value.as_str().to_string())
            }
        } else {
            None
        };
        if let Some(name) = name
            && !is_keyword(&name)
            && seen.insert(name.to_lowercase())
        {
            columns.push(name);
        }
    }
    columns
}

static CTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([A-Za-z_][A-Za-z0-9_$]*)\s*(?:\(([^()]*)\))?\s+as\s*\(")
        .expect("cte regex")
});
static DERIVED_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\(\s*select\b").expect("derived regex"));
static DERIVED_ALIAS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:as\s+)?([A-Za-z_][A-Za-z0-9_$]*)").expect("derived alias regex")
});
static FROM_JOIN_COMMA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:from|join|,)\s*$").expect("derived before regex"));

/// Extract CTE and derived-table output columns for column completion.
pub fn extract_virtual_tables(statement: &str, _dialect: Option<Dialect>) -> Vec<VirtualTable> {
    if statement.len() > 50_000 {
        return Vec::new();
    }
    let lower = statement.to_lowercase();
    if !lower.contains("with") && !DERIVED_RE.is_match(statement) {
        return Vec::new();
    }
    let masked = scan_sql(statement, statement.len()).masked;
    let mut tables = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |name: String, columns: Vec<String>, tables: &mut Vec<VirtualTable>| {
        if name.is_empty() || columns.is_empty() {
            return;
        }
        let key = name.to_lowercase();
        if seen.insert(key) {
            tables.push(VirtualTable {
                name,
                columns,
                ..VirtualTable::default()
            });
        }
    };
    let mut position = 0usize;
    while position < masked.len() {
        let Some(captures) = CTE_RE.captures(&masked[position..]) else {
            break;
        };
        let Some(whole) = captures.get(0) else {
            break;
        };
        let open = position + whole.end() - 1;
        let Some(close) = matching_paren(&masked, open) else {
            position += whole.end();
            continue;
        };
        let name = captures
            .get(1)
            .map(|value| value.as_str().to_string())
            .unwrap_or_default();
        let explicit: Vec<String> = captures
            .get(2)
            .map(|value| {
                value
                    .as_str()
                    .split(',')
                    .map(|part| part.trim().to_string())
                    .filter(|part| !part.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let columns = if explicit.is_empty() {
            select_list_columns(&masked[open + 1..close])
        } else {
            explicit
        };
        push(name, columns, &mut tables);
        position = close + 1;
    }
    for matched in DERIVED_RE.find_iter(&masked) {
        let open = matched.start();
        let Some(close) = matching_paren(&masked, open) else {
            continue;
        };
        let tail = &masked[close + 1..];
        let Some(captures) = DERIVED_ALIAS_RE.captures(tail) else {
            continue;
        };
        let alias = captures
            .get(1)
            .map(|value| value.as_str().to_string())
            .unwrap_or_default();
        if is_keyword(&alias) || !FROM_JOIN_COMMA_RE.is_match(&masked[..open]) {
            continue;
        }
        push(
            alias,
            select_list_columns(&masked[open + 1..close]),
            &mut tables,
        );
    }
    tables
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureHelp {
    pub name: String,
    pub parameters: Vec<String>,
    pub active_parameter: usize,
}

fn signature_definition(dialect: Dialect, name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    match dialect {
        Dialect::Sqlite => match lower.as_str() {
            "count" => Some("COUNT(expression)"),
            "sum" => Some("SUM(expression)"),
            "avg" => Some("AVG(expression)"),
            "min" => Some("MIN(expression)"),
            "max" => Some("MAX(expression)"),
            "coalesce" => Some("COALESCE(value, ...)"),
            "ifnull" => Some("IFNULL(value, fallback)"),
            "nullif" => Some("NULLIF(value1, value2)"),
            "length" => Some("LENGTH(text)"),
            "substr" => Some("SUBSTR(text, start, length)"),
            "upper" => Some("UPPER(text)"),
            "lower" => Some("LOWER(text)"),
            "trim" => Some("TRIM(text)"),
            "date" => Some("DATE(time-value, modifier, ...)"),
            "time" => Some("TIME(time-value, modifier, ...)"),
            "datetime" => Some("DATETIME(time-value, modifier, ...)"),
            "strftime" => Some("STRFTIME(format, time-value, modifier, ...)"),
            "julianday" => Some("JULIANDAY(time-value, modifier, ...)"),
            "round" => Some("ROUND(value, digits)"),
            "abs" => Some("ABS(value)"),
            "random" => Some("RANDOM()"),
            "typeof" => Some("TYPEOF(value)"),
            "json_extract" => Some("JSON_EXTRACT(json, path)"),
            _ => None,
        },
        Dialect::MySql | Dialect::MariaDb => match lower.as_str() {
            "count" => Some("COUNT(expression)"),
            "sum" => Some("SUM(expression)"),
            "avg" => Some("AVG(expression)"),
            "min" => Some("MIN(expression)"),
            "max" => Some("MAX(expression)"),
            "coalesce" => Some("COALESCE(value, ...)"),
            "ifnull" => Some("IFNULL(value, fallback)"),
            "nullif" => Some("NULLIF(value1, value2)"),
            "concat" => Some("CONCAT(str1, str2, ...)"),
            "group_concat" => Some("GROUP_CONCAT(expression ORDER BY ... SEPARATOR ...)"),
            "now" => Some("NOW()"),
            "curdate" => Some("CURDATE()"),
            "curtime" => Some("CURTIME()"),
            "date_format" => Some("DATE_FORMAT(date, format)"),
            "str_to_date" => Some("STR_TO_DATE(str, format)"),
            "datediff" => Some("DATEDIFF(date1, date2)"),
            "date_add" => Some("DATE_ADD(date, INTERVAL value unit)"),
            "date_sub" => Some("DATE_SUB(date, INTERVAL value unit)"),
            "json_extract" => Some("JSON_EXTRACT(json, path)"),
            "json_unquote" => Some("JSON_UNQUOTE(value)"),
            "round" => Some("ROUND(value, digits)"),
            "abs" => Some("ABS(value)"),
            "length" => Some("LENGTH(str)"),
            "substring" => Some("SUBSTRING(str, pos, len)"),
            "upper" => Some("UPPER(str)"),
            "lower" => Some("LOWER(str)"),
            _ => None,
        },
        Dialect::MsSql => match lower.as_str() {
            "count" => Some("COUNT(expression)"),
            "sum" => Some("SUM(expression)"),
            "avg" => Some("AVG(expression)"),
            "min" => Some("MIN(expression)"),
            "max" => Some("MAX(expression)"),
            "coalesce" => Some("COALESCE(value, ...)"),
            "isnull" => Some("ISNULL(check_expression, replacement)"),
            "nullif" => Some("NULLIF(value1, value2)"),
            "len" => Some("LEN(string)"),
            "concat" => Some("CONCAT(str1, str2, ...)"),
            "getdate" => Some("GETDATE()"),
            "sysdatetime" => Some("SYSDATETIME()"),
            "dateadd" => Some("DATEADD(datepart, number, date)"),
            "datediff" => Some("DATEDIFF(datepart, startdate, enddate)"),
            "format" => Some("FORMAT(value, format, culture)"),
            "convert" => Some("CONVERT(data_type, expression, style)"),
            "cast" => Some("CAST(expression AS data_type)"),
            "string_agg" => Some("STRING_AGG(expression, separator)"),
            "json_value" => Some("JSON_VALUE(expression, path)"),
            "json_query" => Some("JSON_QUERY(expression, path)"),
            "round" => Some("ROUND(numeric, length)"),
            "abs" => Some("ABS(numeric)"),
            "upper" => Some("UPPER(text)"),
            "lower" => Some("LOWER(text)"),
            _ => None,
        },
    }
}

static SIG_NAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([A-Za-z_][A-Za-z0-9_$]*(?:\.[A-Za-z_][A-Za-z0-9_$]*)*)\s*$")
        .expect("signature name regex")
});

pub fn extract_signature_help(
    text: &str,
    cursor_byte: usize,
    dialect: Dialect,
) -> Option<SignatureHelp> {
    let cursor = floor_char_boundary(text, cursor_byte.min(text.len()));
    let statement_start = text[..cursor].rfind(';').map(|index| index + 1).unwrap_or(0);
    let statement = &text[statement_start..cursor];

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Normal,
        Single,
        Double,
        Backtick,
        Bracket,
        Line,
        Block,
    }
    let mut stack: Vec<usize> = Vec::new();
    let mut state = State::Normal;
    let mut index = 0usize;
    while index < statement.len() {
        let Some(character) = char_at(statement, index) else {
            break;
        };
        let next = char_at(statement, index + character.len_utf8());
        match state {
            State::Single => {
                if character == '\'' && next == Some('\'') {
                    index += 2;
                } else if character == '\'' {
                    state = State::Normal;
                    index += 1;
                } else {
                    index += character.len_utf8();
                }
                continue;
            }
            State::Double => {
                if character == '"' && next == Some('"') {
                    index += 2;
                } else if character == '"' {
                    state = State::Normal;
                    index += 1;
                } else {
                    index += character.len_utf8();
                }
                continue;
            }
            State::Backtick => {
                if character == '`' {
                    state = State::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            State::Bracket => {
                if character == ']' {
                    state = State::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            State::Line => {
                if character == '\n' {
                    state = State::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            State::Block => {
                if character == '*' && next == Some('/') {
                    state = State::Normal;
                    index += 2;
                } else {
                    index += character.len_utf8();
                }
                continue;
            }
            State::Normal => {}
        }
        match character {
            '\'' => {
                state = State::Single;
                index += 1;
            }
            '"' => {
                state = State::Double;
                index += 1;
            }
            '`' => {
                state = State::Backtick;
                index += 1;
            }
            '[' => {
                state = State::Bracket;
                index += 1;
            }
            '-' if next == Some('-') => {
                state = State::Line;
                index += 2;
            }
            '/' if next == Some('*') => {
                state = State::Block;
                index += 2;
            }
            '(' => {
                stack.push(index);
                index += 1;
            }
            ')' => {
                stack.pop();
                index += 1;
            }
            _ => index += character.len_utf8(),
        }
    }

    let open_index = *stack.last()?;
    let before = &statement[..open_index];
    let captures = SIG_NAME_RE.captures(before)?;
    let full_name = captures.get(1)?.as_str();
    let name = full_name.rsplit('.').next().unwrap_or(full_name);
    let definition = signature_definition(dialect, name)?;
    let open_paren = definition.find('(')?;
    let close_paren = definition.rfind(')')?;
    if close_paren < open_paren {
        return None;
    }
    let signature_name = &definition[..open_paren];
    let parameters: Vec<String> = definition[open_paren + 1..close_paren]
        .split(',')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect();

    let mut active_parameter = 0usize;
    let mut depth = 0i32;
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ArgState {
        Normal,
        Single,
        Double,
    }
    let mut argument_state = ArgState::Normal;
    let mut index = open_index + 1;
    while index < statement.len() {
        let Some(character) = char_at(statement, index) else {
            break;
        };
        let next = char_at(statement, index + character.len_utf8());
        match argument_state {
            ArgState::Single => {
                if character == '\'' && next == Some('\'') {
                    index += 2;
                    continue;
                }
                if character == '\'' {
                    argument_state = ArgState::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            ArgState::Double => {
                if character == '"' && next == Some('"') {
                    index += 2;
                    continue;
                }
                if character == '"' {
                    argument_state = ArgState::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            ArgState::Normal => {}
        }
        match character {
            '\'' => argument_state = ArgState::Single,
            '"' => argument_state = ArgState::Double,
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            ',' if depth == 0 => active_parameter += 1,
            _ => {}
        }
        index += character.len_utf8();
    }
    if !parameters.is_empty() {
        active_parameter = active_parameter.min(parameters.len() - 1);
    }
    Some(SignatureHelp {
        name: signature_name.to_string(),
        parameters,
        active_parameter,
    })
}

pub(crate) fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScanMode {
    Normal,
    Single,
    Double,
    Backtick,
    Bracket,
    Line,
    Block,
}

pub(crate) struct SqlScanResult {
    pub masked: String,
    pub mode: ScanMode,
    pub depth: usize,
    pub statement_start: usize,
    pub statement_end: usize,
}

fn blank_char(masked: &mut [u8], start: usize, character: char) {
    if character == '\n' {
        return;
    }
    let end = (start + character.len_utf8()).min(masked.len());
    for byte in &mut masked[start..end] {
        *byte = b' ';
    }
}

pub(crate) fn scan_sql(text: &str, cursor: usize) -> SqlScanResult {
    let length = text.len();
    let mut masked = text.as_bytes().to_vec();
    let mut mode = ScanMode::Normal;
    let mut depth = 0usize;
    let mut cursor_mode = ScanMode::Normal;
    let mut cursor_depth = 0usize;
    let mut statement_start = 0usize;
    let mut statement_end = length;
    let mut end_found = false;

    let mut index = 0usize;
    while index < length {
        if index == cursor {
            cursor_mode = mode;
            cursor_depth = depth;
        }
        let Some(character) = char_at(text, index) else {
            break;
        };
        let next_index = index + character.len_utf8();
        let next = char_at(text, next_index);
        match mode {
            ScanMode::Single => {
                blank_char(&mut masked, index, character);
                if character == '\\' && let Some(next_char) = next {
                    blank_char(&mut masked, next_index, next_char);
                    index = next_index + next_char.len_utf8();
                } else if character == '\'' && next == Some('\'') {
                    blank_char(&mut masked, next_index, '\'');
                    index = next_index + 1;
                } else if character == '\'' {
                    mode = ScanMode::Normal;
                    index = next_index;
                } else {
                    index = next_index;
                }
                continue;
            }
            ScanMode::Double => {
                if character == '"' && next == Some('"') {
                    index = next_index + 1;
                } else if character == '"' {
                    mode = ScanMode::Normal;
                    index = next_index;
                } else {
                    index = next_index;
                }
                continue;
            }
            ScanMode::Backtick => {
                if character == '`' {
                    mode = ScanMode::Normal;
                }
                index = next_index;
                continue;
            }
            ScanMode::Bracket => {
                if character == ']' && next == Some(']') {
                    index = next_index + 1;
                } else if character == ']' {
                    mode = ScanMode::Normal;
                    index = next_index;
                } else {
                    index = next_index;
                }
                continue;
            }
            ScanMode::Line => {
                blank_char(&mut masked, index, character);
                if character == '\n' {
                    mode = ScanMode::Normal;
                }
                index = next_index;
                continue;
            }
            ScanMode::Block => {
                blank_char(&mut masked, index, character);
                if character == '*' && next == Some('/') {
                    blank_char(&mut masked, next_index, '/');
                    mode = ScanMode::Normal;
                    index = next_index + 1;
                } else {
                    index = next_index;
                }
                continue;
            }
            ScanMode::Normal => {}
        }
        match character {
            '\'' => {
                mode = ScanMode::Single;
                blank_char(&mut masked, index, character);
                index = next_index;
            }
            '"' => {
                mode = ScanMode::Double;
                blank_char(&mut masked, index, character);
                index = next_index;
            }
            '`' => {
                mode = ScanMode::Backtick;
                blank_char(&mut masked, index, character);
                index = next_index;
            }
            '[' => {
                mode = ScanMode::Bracket;
                blank_char(&mut masked, index, character);
                index = next_index;
            }
            '-' if next == Some('-') => {
                mode = ScanMode::Line;
                blank_char(&mut masked, index, character);
                blank_char(&mut masked, next_index, '-');
                index = next_index + 1;
            }
            '/' if next == Some('*') => {
                mode = ScanMode::Block;
                blank_char(&mut masked, index, character);
                blank_char(&mut masked, next_index, '*');
                index = next_index + 1;
            }
            '(' => {
                depth += 1;
                index = next_index;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                index = next_index;
            }
            ';' => {
                if index < cursor {
                    statement_start = index + 1;
                } else if !end_found {
                    statement_end = index;
                    end_found = true;
                }
                index = next_index;
            }
            _ => index = next_index,
        }
    }
    if cursor >= length {
        cursor_mode = mode;
        cursor_depth = depth;
    }
    SqlScanResult {
        masked: String::from_utf8(masked).unwrap_or_default(),
        mode: cursor_mode,
        depth: cursor_depth,
        statement_start,
        statement_end,
    }
}

static RELATION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(FROM|JOIN|UPDATE|INTO)\b").expect("relation regex"));
static RELATION_STOP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:WHERE|ON|JOIN|INNER|LEFT|RIGHT|FULL|CROSS|GROUP|ORDER|HAVING|LIMIT|OFFSET|UNION|EXCEPT|INTERSECT|SET|VALUES|RETURNING|WINDOW|FOR|OPTION|OUTPUT)\b")
        .expect("relation stop regex")
});
static TABLE_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)^([`"\[]?[A-Za-z0-9_$#@]+[`"\]]?(?:\s*\.\s*[`"\[]?[A-Za-z0-9_$#@]+[`"\]]?){0,2})(?:\s+(?:AS\s+)?([A-Za-z_][A-Za-z0-9_$]*))?"#)
        .expect("table token regex")
});

pub(crate) fn parse_tables(statement: &str) -> Vec<TableReference> {
    let mut tables = Vec::new();
    for relation in RELATION_RE.find_iter(statement) {
        let rest = &statement[relation.end()..];
        let segment = match RELATION_STOP_RE.find(rest) {
            Some(found) => &rest[..found.start()],
            None => rest,
        };
        let mut items = Vec::new();
        let mut depth = 0i32;
        let mut current = String::new();
        for character in segment.chars() {
            match character {
                '(' => {
                    depth += 1;
                    current.push(character);
                }
                ')' => {
                    depth = (depth - 1).max(0);
                    current.push(character);
                }
                ',' if depth == 0 => items.push(std::mem::take(&mut current)),
                _ => current.push(character),
            }
        }
        if !current.trim().is_empty() {
            items.push(current);
        }
        for item in items {
            let trimmed = item.trim();
            if trimmed.is_empty() || trimmed.starts_with('(') {
                continue;
            }
            let Some(captures) = TABLE_TOKEN_RE.captures(trimmed) else {
                continue;
            };
            let raw = captures
                .get(1)
                .map(|value| value.as_str().to_string())
                .unwrap_or_default();
            let parts = split_identifier(&raw);
            let Some(table) = parts.last().cloned() else {
                continue;
            };
            let alias_candidate = captures
                .get(2)
                .map(|value| value.as_str().to_string())
                .unwrap_or_default();
            let alias = (!alias_candidate.is_empty() && !is_keyword(&alias_candidate))
                .then_some(alias_candidate);
            let schema = (parts.len() >= 3).then(|| parts[parts.len() - 2].clone());
            let database = (parts.len() >= 3).then(|| parts[0].clone());
            tables.push(TableReference {
                raw: raw.split_whitespace().collect(),
                parts,
                table,
                schema,
                database,
                alias,
            });
        }
    }
    tables
}

static CLAUSE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(SELECT|FROM|JOIN|WHERE|ON|SET|GROUP\s+BY|ORDER\s+BY|HAVING|LIMIT|OFFSET|FETCH|VALUES|UPDATE|INSERT|INTO|RETURNING|EXEC|EXECUTE|USE)\b")
        .expect("clause regex")
});

pub(crate) fn clause_at(statement: &str) -> String {
    let Some(matched) = CLAUSE_RE.find_iter(statement).last() else {
        return String::new();
    };
    matched
        .as_str()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn wildcard_star_index(text: &str, cursor: usize, depth: usize) -> Option<usize> {
    if depth != 0 {
        return None;
    }
    let mut star: Option<usize> = None;
    if char_at(text, cursor) == Some('*') {
        star = Some(cursor);
    } else if let Some((prev_index, character)) = prev_non_space(text, cursor)
        && character == '*'
    {
        star = Some(prev_index);
    }
    let star = star?;
    let Some((before_index, before)) = prev_non_space(text, star) else {
        return Some(star);
    };
    if before == ',' || before == '(' {
        return Some(star);
    }
    let mut word_start = before_index;
    while let Some((prev_index, character)) = prev_char(text, word_start) {
        if character.is_ascii_alphabetic() || character == '_' {
            word_start = prev_index;
        } else {
            break;
        }
    }
    let word_end = before_index + before.len_utf8();
    let word = text[word_start..word_end].to_lowercase();
    if ["select", "distinct", "all", "top"].contains(&word.as_str()) {
        Some(star)
    } else {
        None
    }
}

fn prev_non_space(text: &str, index: usize) -> Option<(usize, char)> {
    let mut position = index;
    while let Some((prev_index, character)) = prev_char(text, position) {
        if !character.is_whitespace() {
            return Some((prev_index, character));
        }
        position = prev_index;
    }
    None
}

static INSERT_COLUMN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:^|[;\n])\s*insert\s+(?:ignore\s+|or\s+(?:replace|ignore)\s+)?into\s+([`"\[\]A-Za-z0-9_$#.]+)\s*$"#)
        .expect("insert column regex")
});

fn insert_column_table(masked_before: &str, original_before: &str) -> Option<TableReference> {
    let bytes = masked_before.as_bytes();
    let mut depth = 0i32;
    let mut open = None;
    for index in (0..bytes.len()).rev() {
        match bytes[index] {
            b')' => depth += 1,
            b'(' => {
                if depth == 0 {
                    open = Some(index);
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    let open = open?;
    let before = original_before.get(..open)?;
    let captures = INSERT_COLUMN_RE.captures(before)?;
    let raw: String = captures
        .get(1)?
        .as_str()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let parts = split_identifier(&raw);
    let table = parts.last()?.clone();
    let schema = (parts.len() >= 3).then(|| parts[parts.len() - 2].clone());
    let database = (parts.len() >= 3).then(|| parts[0].clone());
    Some(TableReference {
        raw,
        parts,
        table,
        schema,
        database,
        alias: None,
    })
}

fn is_completion_prefix_char(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(character, '_' | '$' | '#' | '@' | '.' | '[' | ']' | '`')
        || character as u32 >= 0x80
}

static DBCC_COMMAND_CONTEXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bDBCC\s*$").expect("dbcc context regex"));
static DBCC_PARTIAL_CONTEXT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bDBCC\s+[A-Za-z_][A-Za-z0-9_$]*$").expect("dbcc partial regex")
});
static DBCC_WITH_CONTEXT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bDBCC\s+[A-Za-z_][A-Za-z0-9_$]*\s+WITH\s*$").expect("dbcc with regex")
});
static DBCC_WITH_PARTIAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bDBCC\s+[A-Za-z_][A-Za-z0-9_$]*\s+WITH\s+[A-Za-z_][A-Za-z0-9_$]*$")
        .expect("dbcc with partial regex")
});

pub fn extract_completion_context(
    text: &str,
    cursor_byte: usize,
    dialect: Option<Dialect>,
) -> CompletionContext {
    let _ = dialect;
    let safe_cursor = floor_char_boundary(text, cursor_byte.min(text.len()));
    let mut start = safe_cursor;
    while let Some((prev_index, character)) = prev_char(text, start) {
        if !is_completion_prefix_char(character) {
            break;
        }
        start = prev_index;
    }
    let mut prefix = text[start..safe_cursor].to_string();
    let dot = prefix.rfind('.');
    let mut qualifier = dot
        .map(|index| prefix[..index].to_string())
        .unwrap_or_default();
    let mut needle = dot
        .map(|index| prefix[index + 1..].to_string())
        .unwrap_or_else(|| prefix.clone());
    let mut replace_start = start + dot.map(|index| index + 1).unwrap_or(0);

    let scan = scan_sql(text, safe_cursor);
    let statement = text
        .get(scan.statement_start..scan.statement_end)
        .unwrap_or("")
        .to_string();
    let masked_statement = scan
        .masked
        .get(scan.statement_start..scan.statement_end)
        .unwrap_or("")
        .to_string();
    let masked_before = scan
        .masked
        .get(scan.statement_start..safe_cursor)
        .unwrap_or("")
        .to_string();
    let in_literal = matches!(
        scan.mode,
        ScanMode::Single | ScanMode::Double | ScanMode::Line | ScanMode::Block
    );
    let star = wildcard_star_index(text, safe_cursor, scan.depth);
    let mut replace_end = safe_cursor;
    if let Some(star_index) = star
        && !in_literal
    {
        prefix.clear();
        qualifier.clear();
        needle.clear();
        replace_start = star_index;
        replace_end = star_index + 1;
    } else if scan.mode == ScanMode::Bracket || scan.mode == ScanMode::Backtick {
        let (quote, close_quote) = if scan.mode == ScanMode::Bracket {
            ('[', ']')
        } else {
            ('`', '`')
        };
        if text
            .get(replace_start..)
            .is_some_and(|rest| rest.starts_with(quote))
        {
            if needle.starts_with(quote) {
                needle = needle[quote.len_utf8()..].to_string();
            }
            replace_end = if char_at(text, safe_cursor) == Some(close_quote) {
                safe_cursor + close_quote.len_utf8()
            } else {
                safe_cursor
            };
        }
    }

    let insert_table = if in_literal {
        None
    } else {
        insert_column_table(
            &masked_before,
            text.get(scan.statement_start..safe_cursor).unwrap_or(""),
        )
    };
    let tables = parse_tables(&masked_statement);
    let dbcc_context = DBCC_COMMAND_CONTEXT_RE.is_match(&masked_before)
        || DBCC_PARTIAL_CONTEXT_RE.is_match(&masked_before);
    let dbcc_with_context = DBCC_WITH_CONTEXT_RE.is_match(&masked_before)
        || DBCC_WITH_PARTIAL_RE.is_match(&masked_before);
    let clause = if dbcc_context {
        "dbcc".to_string()
    } else if dbcc_with_context {
        "dbcc-with".to_string()
    } else {
        clause_at(&masked_before)
    };
    CompletionContext {
        prefix,
        start,
        needle,
        qualifier,
        replace_start,
        replace_end,
        statement,
        statement_start: scan.statement_start,
        tables,
        clause,
        wildcard: star.is_some(),
        in_literal,
        depth: scan.depth,
        insert_column_list: insert_table.is_some(),
        insert_table,
    }
}

pub fn filter_completions(items: &[String], prefix: &str, limit: usize) -> Vec<String> {
    let needle = prefix.trim().to_lowercase();
    let mut seen = HashSet::new();
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    for item in items {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if !seen.insert(key.clone()) {
            continue;
        }
        if needle.is_empty() || key.starts_with(&needle) {
            starts.push(trimmed.to_string());
        } else if key.contains(&needle) {
            contains.push(trimmed.to_string());
        }
    }
    let compare = |left: &String, right: &String| {
        left.to_lowercase()
            .cmp(&right.to_lowercase())
            .then_with(|| left.cmp(right))
    };
    starts.sort_by(compare);
    contains.sort_by(compare);
    starts.extend(contains);
    starts.truncate(limit.max(1));
    starts
}

pub fn completion_result_limit(context: &CompletionContext) -> usize {
    if context.qualifier.is_empty() {
        200
    } else {
        2000
    }
}

fn match_segment_indices(
    value: &[char],
    query: &str,
    allow_segment_anywhere: bool,
) -> Option<Vec<usize>> {
    let query_segments: Vec<Vec<char>> = query
        .split('_')
        .filter(|segment| !segment.is_empty())
        .map(|segment| segment.chars().collect())
        .collect();
    if query_segments.is_empty() {
        return None;
    }
    if query_segments.len() == 1 && !allow_segment_anywhere {
        return None;
    }
    let mut value_segments: Vec<(usize, &[char])> = Vec::new();
    let mut start = 0usize;
    for (index, character) in value.iter().enumerate() {
        if *character == '_' {
            value_segments.push((start, &value[start..index]));
            start = index + 1;
        }
    }
    value_segments.push((start, &value[start..]));
    let mut indices = Vec::new();
    let mut cursor = 0usize;
    for (query_index, segment) in query_segments.iter().enumerate() {
        let mut found = None;
        for (position, (_, text)) in value_segments.iter().enumerate().skip(cursor) {
            if text.starts_with(segment) {
                found = Some(position);
                break;
            }
        }
        let found = found?;
        if query_index == 0
            && query_segments.len() > 1
            && !allow_segment_anywhere
            && found != 0
        {
            return None;
        }
        let (segment_start, _) = value_segments[found];
        for offset in 0..segment.len() {
            indices.push(segment_start + offset);
        }
        cursor = found + 1;
    }
    Some(indices)
}

fn match_segment_prefix(value: &[char], query: &str, allow_segment_anywhere: bool) -> bool {
    match_segment_indices(value, query, allow_segment_anywhere).is_some()
}

fn match_subsequence(value: &[char], query: &str) -> Option<Vec<usize>> {
    let mut indices = Vec::new();
    let mut position = 0usize;
    for character in query.chars() {
        let mut found = None;
        for index in position..value.len() {
            if value[index] != character {
                continue;
            }
            let boundary = index == 0 || !value[index - 1].is_ascii_alphanumeric();
            if boundary {
                found = Some(index);
                break;
            }
        }
        if found.is_none() {
            found = (position..value.len()).find(|&index| value[index] == character);
        }
        let found = found?;
        indices.push(found);
        position = found + 1;
    }
    Some(indices)
}

fn candidate_matches(
    label: &str,
    query: &str,
    allow_segment_anywhere: bool,
) -> Option<Vec<usize>> {
    if query.is_empty() {
        return Some(Vec::new());
    }
    let lower: Vec<char> = label.to_lowercase().chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    if lower == query_chars {
        return Some((0..query_chars.len().min(lower.len())).collect());
    }
    if lower.starts_with(&query_chars) {
        return Some((0..query_chars.len()).collect());
    }
    if let Some(found) = match_segment_indices(&lower, query, allow_segment_anywhere) {
        return Some(found);
    }
    match_subsequence(&lower, query)
}

fn match_tier_for(label: &str, matches: &[usize], query: &str) -> u8 {
    if query.is_empty() {
        return 4;
    }
    let lower: Vec<char> = label.to_lowercase().chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    if lower == query_chars {
        return 0;
    }
    if lower.starts_with(&query_chars) {
        return 1;
    }
    let word_starts = matches.iter().all(|&index| {
        index == 0
            || !lower
                .get(index - 1)
                .is_some_and(|character| character.is_ascii_alphanumeric())
    });
    if word_starts { 2 } else { 3 }
}

fn match_score(tier: u8) -> i64 {
    match tier {
        0 => 2000,
        1 => 1600,
        2 => 600,
        3 => 200,
        _ => 0,
    }
}

struct RankContextInfo {
    expectation: CompletionExpectation,
    mentioned_tables: HashSet<String>,
    qualifier: String,
    qualifier_table: Option<String>,
    qualifier_schema: Option<String>,
}

fn describe_rank_context(context: Option<&CompletionContext>) -> Option<RankContextInfo> {
    let context = context?;
    let mentioned_tables: HashSet<String> = context
        .tables
        .iter()
        .map(|table| table.table.to_lowercase())
        .filter(|table| !table.is_empty())
        .collect();
    let qualifier = context.qualifier.trim().to_lowercase();
    let mut qualifier_table = None;
    let mut qualifier_schema = None;
    if !qualifier.is_empty() {
        for table in &context.tables {
            let table_name = table.table.to_lowercase();
            if table.alias.as_deref().map(str::to_lowercase).as_deref() == Some(qualifier.as_str())
                || table_name == qualifier
                || table.parts.join(".").to_lowercase() == qualifier
            {
                qualifier_table = Some(table_name.clone());
            }
            if table.schema.as_deref().map(str::to_lowercase).as_deref()
                == Some(qualifier.as_str())
                || table.database.as_deref().map(str::to_lowercase).as_deref()
                    == Some(qualifier.as_str())
            {
                qualifier_schema = Some(qualifier.clone());
            }
        }
    }
    Some(RankContextInfo {
        expectation: completion_expectation(context),
        mentioned_tables,
        qualifier,
        qualifier_table,
        qualifier_schema,
    })
}

fn context_score(candidate: &CompletionCandidate, info: Option<&RankContextInfo>) -> i64 {
    let Some(info) = info else {
        return 0;
    };
    let mut score = 0i64;
    let expectation = &info.expectation;
    match candidate.kind {
        CompletionKind::Column => {
            score += if expectation.columns { 40 } else { -20 };
            if expectation.join_on && candidate.primary_key {
                score += 40;
            }
        }
        CompletionKind::Alias => {
            score += if expectation.columns { 40 } else { -10 };
        }
        CompletionKind::Table | CompletionKind::View => {
            score += if expectation.tables { 40 } else { -30 };
        }
        CompletionKind::Procedure => {
            score += if expectation.procedures { 40 } else { -30 };
        }
        CompletionKind::Function => {
            score += if expectation.columns { 20 } else { -10 };
        }
        CompletionKind::Schema => {
            score += if expectation.schemas { 20 } else { -10 };
        }
        CompletionKind::Database => {
            score += if expectation.databases { 20 } else { -10 };
        }
        _ => {}
    }
    if let Some(table) = candidate.table.as_deref() {
        let table = table.to_lowercase();
        if info.mentioned_tables.contains(&table) {
            score += 60;
        }
        if info.qualifier_table.as_deref() == Some(table.as_str()) {
            score += 120;
        }
        if !info.qualifier.is_empty() && table == info.qualifier {
            score += 80;
        }
    }
    if let Some(schema) = candidate.schema.as_deref()
        && !info.qualifier.is_empty()
    {
        let schema = schema.to_lowercase();
        if schema == info.qualifier {
            score += 80;
        } else if info.qualifier_schema.as_deref() == Some(schema.as_str()) {
            score += 60;
        }
    }
    score
}

fn is_common_keyword(candidate: &CompletionCandidate) -> bool {
    candidate.kind == CompletionKind::Keyword
        && COMMON_KEYWORDS.contains(&candidate.label.to_uppercase().as_str())
}

fn compare_labels(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| left.cmp(right))
}

/// Reference `rankCompletions`: scoring, strict-prefix filtering, dedupe and limit.
pub fn rank_completions(
    candidates: Vec<CompletionCandidate>,
    needle: &str,
    context: Option<&CompletionContext>,
    limit: usize,
) -> Vec<CompletionCandidate> {
    let query = needle.trim().to_lowercase();
    let allow_segment_anywhere = context
        .map(|context| !context.qualifier.is_empty())
        .unwrap_or(false);
    let rank_context = describe_rank_context(context);

    struct Scored {
        item: CompletionCandidate,
        score: i64,
        tier: u8,
        segment: bool,
    }

    let mut ranked = Vec::new();
    for mut candidate in candidates {
        let label = candidate.label.trim().to_string();
        if label.is_empty() {
            continue;
        }
        let Some(matches) = candidate_matches(&label, &query, allow_segment_anywhere) else {
            continue;
        };
        candidate.label = label;
        candidate.matches = matches;
        ranked.push(candidate);
    }

    let scored: Vec<Scored> = ranked
        .into_iter()
        .map(|item| {
            let lower: Vec<char> = item.label.to_lowercase().chars().collect();
            let tier = match_tier_for(&item.label, &item.matches, &query);
            let segment = tier > 1 && match_segment_prefix(&lower, &query, allow_segment_anywhere);
            let score = match_score(tier)
                + if segment { 900 } else { 0 }
                + kind_score(item.kind)
                + i64::from(item.boost)
                + context_score(&item, rank_context.as_ref());
            Scored {
                item,
                score,
                tier,
                segment,
            }
        })
        .collect();

    let mut visible = scored;
    if !query.is_empty() {
        let has_prefix = visible.iter().any(|entry| entry.tier <= 1);
        if has_prefix {
            visible.retain(|entry| entry.tier <= 1 || entry.segment);
        } else {
            let has_word_start = visible.iter().any(|entry| entry.tier == 2);
            if has_word_start {
                visible.retain(|entry| {
                    !(entry.tier == 3
                        && matches!(
                            entry.item.kind,
                            CompletionKind::Keyword
                                | CompletionKind::Function
                                | CompletionKind::Type
                        ))
                });
            }
        }
    }
    visible.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| {
                let left_priority = left
                    .item
                    .priority
                    .unwrap_or_else(|| completion_kind_priority(left.item.kind));
                let right_priority = right
                    .item
                    .priority
                    .unwrap_or_else(|| completion_kind_priority(right.item.kind));
                left_priority.cmp(&right_priority)
            })
            .then_with(|| {
                let left_common = is_common_keyword(&left.item);
                let right_common = is_common_keyword(&right.item);
                right_common.cmp(&left_common)
            })
            .then_with(|| right.item.usage.cmp(&left.item.usage))
            .then_with(|| compare_labels(&left.item.label, &right.item.label))
    });

    let mut seen = HashSet::new();
    let mut result = Vec::new();
    let cap = limit.max(1);
    for entry in visible {
        let key = entry.item.label.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        result.push(entry.item);
        if result.len() >= cap {
            break;
        }
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignKeyJoinReference {
    pub table: String,
    pub columns: Vec<String>,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
}

pub fn foreign_key_join_targets(
    references: &[ForeignKeyJoinReference],
    referenced_tables: &[String],
) -> Vec<ForeignKeyJoinReference> {
    let referenced: HashSet<String> = referenced_tables
        .iter()
        .filter_map(|name| name.split('.').last().map(str::to_lowercase))
        .filter(|name| !name.is_empty())
        .collect();
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for reference in references {
        let target = reference
            .referenced_table
            .split('.')
            .last()
            .unwrap_or("")
            .to_lowercase();
        if target.is_empty() || referenced.contains(&target) || !seen.insert(target) {
            continue;
        }
        result.push(reference.clone());
    }
    result
}

pub fn foreign_key_equalities(
    references: &[ForeignKeyJoinReference],
    referenced_tables: &[String],
) -> Vec<ForeignKeyJoinReference> {
    let last_of = |name: &str| name.split('.').last().unwrap_or("").to_lowercase();
    let referenced: HashSet<String> = referenced_tables
        .iter()
        .map(|name| last_of(name))
        .filter(|name| !name.is_empty())
        .collect();
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for reference in references {
        let source = last_of(&reference.table);
        let target = last_of(&reference.referenced_table);
        if source.is_empty()
            || target.is_empty()
            || source == target
            || !referenced.contains(&target)
        {
            continue;
        }
        let key = format!(
            "{}:{}:{}:{}",
            source,
            target,
            reference.columns.join(","),
            reference.referenced_columns.join(",")
        );
        if !seen.insert(key) {
            continue;
        }
        result.push(reference.clone());
    }
    result
}

pub fn suggest_join_alias(table_name: &str, used_aliases: &[String]) -> String {
    let bare = table_name
        .split('.')
        .last()
        .unwrap_or(table_name)
        .trim_matches(|character| matches!(character, '"' | '`' | '[' | ']'))
        .to_lowercase();
    let base = bare
        .chars()
        .find(|character| character.is_ascii_lowercase())
        .unwrap_or('t');
    let used: HashSet<String> = used_aliases.iter().map(|alias| alias.to_lowercase()).collect();
    for index in 1..1000 {
        let alias = format!("{base}{index}");
        if !used.contains(&alias) {
            return alias;
        }
    }
    format!("{base}1000")
}

pub fn build_join_condition(
    source_ref: &str,
    target_ref: &str,
    columns: &[String],
    referenced_columns: &[String],
) -> String {
    columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let referenced = referenced_columns
                .get(index)
                .filter(|value| !value.is_empty())
                .unwrap_or(column);
            format!("{source_ref}.{column} = {target_ref}.{referenced}")
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

pub fn exclude_referenced_tables(
    candidates: Vec<CompletionCandidate>,
    context: &CompletionContext,
) -> Vec<CompletionCandidate> {
    if !["from", "into", "update", "table", "view"].contains(&context.clause.as_str()) {
        return candidates;
    }
    let typing = context.prefix.trim().to_lowercase();
    let referenced: HashSet<String> = context
        .tables
        .iter()
        .filter(|table| {
            if typing.is_empty() {
                return true;
            }
            let raw = table.raw.to_lowercase();
            let qualified = table.parts.join(".").to_lowercase();
            !(raw.starts_with(&typing) || qualified.starts_with(&typing))
        })
        .map(|table| table.table.to_lowercase())
        .filter(|table| !table.is_empty())
        .collect();
    if referenced.is_empty() {
        return candidates;
    }
    candidates
        .into_iter()
        .filter(|candidate| {
            if !matches!(candidate.kind, CompletionKind::Table | CompletionKind::View) {
                return true;
            }
            let last = candidate
                .label
                .split('.')
                .last()
                .unwrap_or("")
                .to_lowercase();
            !referenced.contains(&last)
        })
        .collect()
}

pub fn match_completion_case(completion: &str, typed: &str) -> String {
    let typed_letters: String = typed
        .chars()
        .filter(|character| character.is_ascii_alphabetic())
        .collect();
    if typed_letters.is_empty() {
        return completion.to_string();
    }
    let completion_letters: String = completion
        .chars()
        .filter(|character| character.is_ascii_alphabetic())
        .collect();
    if completion_letters.is_empty() {
        return completion.to_string();
    }
    let all_lower = completion_letters == completion_letters.to_lowercase();
    let all_upper = completion_letters == completion_letters.to_uppercase();
    if !all_lower && !all_upper {
        return completion.to_string();
    }
    if typed_letters == typed_letters.to_uppercase() {
        completion.to_uppercase()
    } else if typed_letters == typed_letters.to_lowercase() {
        completion.to_lowercase()
    } else {
        completion.to_string()
    }
}

static ATTACHED_DATABASE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bATTACH\s+(?:DATABASE\s+)?(?:'[^']*'|"[^"]*")\s+AS\s+([`"\[]?[A-Za-z0-9_$]+[`"\]]?)"#)
        .expect("attach regex")
});

pub fn extract_attached_databases(text: &str) -> Vec<String> {
    let mut aliases: Vec<String> = Vec::new();
    for captures in ATTACHED_DATABASE_RE.captures_iter(text) {
        let Some(raw) = captures.get(1) else {
            continue;
        };
        let alias = unquote_identifier(raw.as_str());
        if !alias.is_empty()
            && !aliases
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&alias))
        {
            aliases.push(alias);
        }
    }
    aliases
}

static AUTO_ON_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bON\s+$").expect("auto on regex"));
static AUTO_JOIN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bJOIN\b").expect("auto join regex"));
static AUTO_DBCC_WITH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)\bDBCC\b[\s\S]*\bWITH\s+$").expect("auto dbcc with regex")
});
static AUTO_KEYWORD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^A-Za-z0-9_])(SELECT|DISTINCT|FROM|JOIN|INTO|UPDATE|TABLE|VIEW|EXEC|EXECUTE|USE|SET|WHERE|HAVING|ORDER\s+BY|GROUP\s+BY|DBCC)\s+$")
        .expect("auto keyword regex")
});

/// Auto-open completion after `JOIN ... ON`, `DBCC ... WITH`, or a clause
/// keyword followed by whitespace. `before` is the text before the cursor.
pub fn should_auto_trigger_completion(before: &str) -> bool {
    if AUTO_ON_RE.is_match(before) && AUTO_JOIN_RE.is_match(before) {
        return true;
    }
    if AUTO_DBCC_WITH_RE.is_match(before) {
        return true;
    }
    AUTO_KEYWORD_RE.is_match(before)
}

static COMMA_END_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r",\s*$").expect("comma regex"));
static OPEN_PAREN_END_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(\s*$").expect("paren regex"));

pub fn should_open_completion_on_input(
    text: &str,
    cursor_byte: usize,
    inserted: bool,
    context: Option<&CompletionContext>,
    dialect: Option<Dialect>,
) -> bool {
    let safe_cursor = floor_char_boundary(text, cursor_byte.min(text.len()));
    if text.len() > 1_000_000 {
        return false;
    }
    let typed = prev_char(text, safe_cursor).map(|(_, character)| character);
    let owned_context;
    let context = match context {
        Some(context) => context,
        None => {
            owned_context = extract_completion_context(text, safe_cursor, dialect);
            &owned_context
        }
    };
    if context.in_literal {
        return false;
    }
    if typed == Some('.') {
        return true;
    }
    let before_cursor = &text[..safe_cursor];
    if should_auto_trigger_completion(before_cursor) {
        return true;
    }
    if !inserted {
        return false;
    }
    let after_separator = COMMA_END_RE.is_match(before_cursor);
    if context.insert_column_list
        && (typed == Some('(')
            || typed == Some(',')
            || (typed.is_some_and(char::is_whitespace)
                && (after_separator || OPEN_PAREN_END_RE.is_match(before_cursor))))
    {
        return true;
    }
    if after_separator
        && [
            "select",
            "from",
            "join",
            "update",
            "into",
            "where",
            "on",
            "set",
            "order by",
            "group by",
            "having",
        ]
        .contains(&context.clause.as_str())
    {
        return true;
    }
    let Some(typed) = typed else {
        return false;
    };
    if !(typed.is_ascii_alphanumeric() || matches!(typed, '_' | '$') || typed as u32 >= 0x80) {
        return false;
    }
    !context.needle.is_empty()
}

pub fn should_auto_trigger_after_separator(before: &str, dialect: Dialect) -> bool {
    if !COMMA_END_RE.is_match(before) {
        return false;
    }
    let context = extract_completion_context(before, before.len(), Some(dialect));
    [
        "select",
        "from",
        "join",
        "update",
        "into",
        "where",
        "on",
        "set",
        "order by",
        "group by",
        "having",
    ]
    .contains(&context.clause.as_str())
}

pub fn apply_completion(
    text: &str,
    start: usize,
    end: usize,
    completion: &str,
    insert_text: Option<&str>,
) -> (String, usize) {
    let safe_start = floor_char_boundary(text, start.min(text.len()));
    let safe_end = floor_char_boundary(text, end.max(safe_start).min(text.len()));
    let typed = &text[safe_start..safe_end];
    let value = match insert_text {
        Some(insert_text) => insert_text.to_string(),
        None => match_completion_case(completion, typed),
    };
    let next = format!("{}{}{}", &text[..safe_start], value, &text[safe_end..]);
    let cursor = safe_start + value.len();
    (next, cursor)
}
