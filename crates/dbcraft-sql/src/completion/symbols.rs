//! Stateless script-symbol extraction over the text before the cursor.
//!
//! The scanner is intentionally tolerant: it works on incomplete SQL, never
//! depends on editor state and only uses the text `before` the cursor. It
//! extracts local variables / parameters / cursors and script-scoped tables
//! (temporary tables and table variables), respecting dialect scope rules.
//!
//! Tokens are shared between both dialects through the same `ScriptToken`
//! shape: T-SQL reuses `crate::tsql::lex_tsql`, MySQL uses a position-aware
//! tokenizer that mirrors `mysql_mask_text` / `mysql::tokenize` boundary rules
//! (strings, backtick identifiers, comments, `#` line comments).

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{LazyLock, Mutex};

use crate::dialect::Dialect;
use crate::tsql::{Token as TsqlToken, TokenKind as TsqlTokenKind};

use super::extras;
use super::{Catalog, ColumnInfo, TableInfo, VirtualTable};

const CACHE_LIMIT: usize = 80;

/// Scope of a script-local symbol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SymbolScope {
    /// Session-scoped (T-SQL `#temp`, MySQL `@user`, MySQL temporary tables).
    #[default]
    Session,
    /// Batch-scoped (T-SQL local variables / table variables, reset at `GO`).
    Batch,
    /// Block-scoped (procedure parameters, MySQL stored-program locals).
    Block,
}

/// A script-local variable, parameter or cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VariableInfo {
    /// Variable label, including `@` when the dialect uses it (e.g. `@x`).
    pub name: String,
    /// Data type text (e.g. `INT`, `VARCHAR(50)`); empty when unknown.
    pub data_type: String,
    pub scope: SymbolScope,
    pub is_parameter: bool,
    /// Optional semantic detail (e.g. `参数`, `游标`, `用户变量`).
    pub detail: Option<String>,
}

/// Symbols extracted from the script text before the cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScriptSymbols {
    pub variables: Vec<VariableInfo>,
    /// Temporary tables and table variables, in the existing virtual-table shape.
    pub temp_tables: Vec<VirtualTable>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokKind {
    Word,
    QuotedIdentifier,
    Variable,
    TempTable,
    Number,
    String,
    Open,
    Close,
    Comma,
    Dot,
    Semicolon,
    Equals,
    Star,
    Operator,
    Other,
}

#[derive(Clone, Debug)]
struct ScriptToken {
    kind: TokKind,
    text: String,
    start: usize,
    end: usize,
}

impl ScriptToken {
    fn is_word(&self, word: &str) -> bool {
        self.kind == TokKind::Word && self.text.eq_ignore_ascii_case(word)
    }

    fn is_plain_identifier(&self) -> bool {
        matches!(self.kind, TokKind::Word | TokKind::QuotedIdentifier)
    }

    fn is_user_variable(&self) -> bool {
        self.kind == TokKind::Variable
            && self.text.starts_with('@')
            && !self.text.starts_with("@@")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CacheKey {
    dialect: u8,
    before_hash: u64,
    before_len: usize,
    catalog_hash: u64,
}

static SYMBOL_CACHE: LazyLock<Mutex<VecDeque<(CacheKey, ScriptSymbols)>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

/// Clear the script-symbol extraction cache (mainly for tests).
pub fn clear_script_symbols_cache() {
    if let Ok(mut cache) = SYMBOL_CACHE.lock() {
        cache.clear();
    }
}

fn dialect_tag(dialect: Dialect) -> u8 {
    match dialect {
        Dialect::MsSql => 1,
        Dialect::MySql => 2,
        Dialect::MariaDb => 3,
        Dialect::Sqlite => 4,
    }
}

fn hash_str(before: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    before.hash(&mut hasher);
    hasher.finish()
}

fn catalog_fingerprint(catalog: &Catalog) -> u64 {
    let mut hasher = DefaultHasher::new();
    for table in catalog.tables.iter().chain(catalog.views.iter()) {
        table.name.hash(&mut hasher);
        for column in &table.columns {
            column.name.hash(&mut hasher);
            column.data_type.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    if needle.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

fn needs_symbol_scan(before: &str, dialect: Dialect) -> bool {
    match dialect {
        Dialect::MsSql => {
            before.bytes().any(|b| b == b'@' || b == b'#')
                || contains_ascii_ci(before, "declare")
                || contains_ascii_ci(before, "create")
                || contains_ascii_ci(before, "into")
                || contains_ascii_ci(before, "drop")
                || contains_ascii_ci(before, "proc")
                || contains_ascii_ci(before, "function")
                || contains_ascii_ci(before, "trigger")
                || contains_ascii_ci(before, "cursor")
        }
        Dialect::MySql | Dialect::MariaDb => {
            before.contains('@')
                || contains_ascii_ci(before, "declare")
                || contains_ascii_ci(before, "create")
                || contains_ascii_ci(before, "set")
                || contains_ascii_ci(before, "into")
                || contains_ascii_ci(before, "drop")
                || contains_ascii_ci(before, "temp")
                || contains_ascii_ci(before, "procedure")
                || contains_ascii_ci(before, "function")
                || contains_ascii_ci(before, "trigger")
                || contains_ascii_ci(before, "event")
        }
        Dialect::Sqlite => {
            contains_ascii_ci(before, "create")
                || contains_ascii_ci(before, "temp")
                || contains_ascii_ci(before, "into")
                || contains_ascii_ci(before, "drop")
        }
    }
}

fn cache_get(key: &CacheKey) -> Option<ScriptSymbols> {
    let cache = SYMBOL_CACHE.lock().ok()?;
    cache
        .iter()
        .find(|(cached_key, _)| cached_key == key)
        .map(|(_, symbols)| symbols.clone())
}

fn cache_put(key: CacheKey, symbols: ScriptSymbols) {
    if let Ok(mut cache) = SYMBOL_CACHE.lock() {
        cache.push_back((key, symbols));
        while cache.len() > CACHE_LIMIT {
            cache.pop_front();
        }
    }
}

/// Extract script-local symbols from the text **before** the cursor.
///
/// Callers should pass `text[..cursor]`; passing the whole script would let
/// declarations after the cursor leak into completion.
pub fn extract_script_symbols(
    before: &str,
    dialect: Dialect,
    catalog: &Catalog,
) -> ScriptSymbols {
    if !needs_symbol_scan(before, dialect) {
        return ScriptSymbols::default();
    }
    let key = CacheKey {
        dialect: dialect_tag(dialect),
        before_hash: hash_str(before),
        before_len: before.len(),
        catalog_hash: catalog_fingerprint(catalog),
    };
    if let Some(cached) = cache_get(&key) {
        return cached;
    }
    let symbols = match dialect {
        Dialect::MsSql => scan_mssql(before, catalog),
        Dialect::MySql | Dialect::MariaDb => scan_mysql(before, catalog),
        Dialect::Sqlite => ScriptSymbols {
            variables: Vec::new(),
            temp_tables: extras::extra_virtual_tables(before, dialect, catalog),
        },
    };
    cache_put(key, symbols.clone());
    symbols
}

// ---------------------------------------------------------------------------
// Shared token layer
// ---------------------------------------------------------------------------

fn lex_script(before: &str, dialect: Dialect) -> Vec<ScriptToken> {
    match dialect {
        Dialect::MsSql => lex_mssql(before),
        Dialect::MySql | Dialect::MariaDb => lex_mysql(before),
        Dialect::Sqlite => Vec::new(),
    }
}

fn lex_mssql(before: &str) -> Vec<ScriptToken> {
    crate::tsql::lex_tsql(before)
        .into_iter()
        .map(|token: TsqlToken| ScriptToken {
            kind: match token.kind {
                TsqlTokenKind::Word => TokKind::Word,
                TsqlTokenKind::QuotedIdentifier => TokKind::QuotedIdentifier,
                TsqlTokenKind::Variable => TokKind::Variable,
                TsqlTokenKind::TempTable => TokKind::TempTable,
                TsqlTokenKind::Number => TokKind::Number,
                TsqlTokenKind::String => TokKind::String,
                TsqlTokenKind::OpenParen => TokKind::Open,
                TsqlTokenKind::CloseParen => TokKind::Close,
                TsqlTokenKind::Comma => TokKind::Comma,
                TsqlTokenKind::Dot => TokKind::Dot,
                TsqlTokenKind::Semicolon => TokKind::Semicolon,
                TsqlTokenKind::Equals => TokKind::Equals,
                TsqlTokenKind::Star => TokKind::Star,
                TsqlTokenKind::Operator(_) => TokKind::Operator,
                TsqlTokenKind::Other(_) => TokKind::Other,
            },
            text: token.text,
            start: token.start,
            end: token.end,
        })
        .collect()
}

fn lex_mysql(input: &str) -> Vec<ScriptToken> {
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    let len = input.len();
    while index < chars.len() {
        let (byte, character) = chars[index];
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        // `#` line comment.
        if character == '#' {
            while index < chars.len() && chars[index].1 != '\n' {
                index += 1;
            }
            continue;
        }
        // `--` line comment (requires whitespace/control/end after it).
        if character == '-'
            && chars.get(index + 1).is_some_and(|(_, next)| *next == '-')
            && chars
                .get(index + 2)
                .map(|(_, next)| next.is_whitespace() || next.is_control())
                .unwrap_or(true)
        {
            index += 2;
            while index < chars.len() && chars[index].1 != '\n' {
                index += 1;
            }
            continue;
        }
        // Block comments; executable comments and optimizer hints are treated
        // as comments for symbol extraction.
        if character == '/' && chars.get(index + 1).is_some_and(|(_, next)| *next == '*') {
            index += 2;
            while index + 1 < chars.len() {
                if chars[index].1 == '*' && chars[index + 1].1 == '/' {
                    index += 2;
                    break;
                }
                index += 1;
            }
            if index >= chars.len() {
                break;
            }
            continue;
        }
        // String literal (`'...'` or `"..."`, backslash and doubled quote escapes).
        if character == '\'' || character == '"' {
            let quote = character;
            let start_char = index;
            index += 1;
            while index < chars.len() {
                let current = chars[index].1;
                if current == '\\' && index + 1 < chars.len() {
                    index += 2;
                    continue;
                }
                if current == quote {
                    if chars.get(index + 1).is_some_and(|(_, next)| *next == quote) {
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                index += 1;
            }
            let start = chars[start_char].0;
            let end = if index < chars.len() {
                chars[index].0
            } else {
                len
            };
            tokens.push(ScriptToken {
                kind: TokKind::String,
                text: input[start..end].to_string(),
                start,
                end,
            });
            continue;
        }
        // Backtick-quoted identifier.
        if character == '`' {
            index += 1;
            let mut decoded = String::new();
            while index < chars.len() {
                let current = chars[index].1;
                if current == '`' {
                    if chars.get(index + 1).is_some_and(|(_, next)| *next == '`') {
                        decoded.push('`');
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                decoded.push(current);
                index += 1;
            }
            let end = if index < chars.len() {
                chars[index].0
            } else {
                len
            };
            tokens.push(ScriptToken {
                kind: TokKind::QuotedIdentifier,
                text: decoded,
                start: byte,
                end,
            });
            continue;
        }
        // Numeric literal.
        if character.is_ascii_digit() {
            let start = index;
            index += 1;
            while index < chars.len() && chars[index].1.is_ascii_digit() {
                index += 1;
            }
            let end = if index < chars.len() {
                chars[index].0
            } else {
                len
            };
            tokens.push(ScriptToken {
                kind: TokKind::Number,
                text: input[chars[start].0..end].to_string(),
                start: byte,
                end,
            });
            continue;
        }
        // Word / variable.
        if is_mysql_word_char(character) {
            index += 1;
            while index < chars.len() && is_mysql_word_char(chars[index].1) {
                index += 1;
            }
            let end = if index < chars.len() {
                chars[index].0
            } else {
                len
            };
            let text = input[byte..end].to_string();
            let kind = if text.starts_with('@') {
                TokKind::Variable
            } else {
                TokKind::Word
            };
            tokens.push(ScriptToken {
                kind,
                text,
                start: byte,
                end,
            });
            continue;
        }
        let kind = match character {
            '(' => TokKind::Open,
            ')' => TokKind::Close,
            ',' => TokKind::Comma,
            '.' => TokKind::Dot,
            ';' => TokKind::Semicolon,
            '=' => TokKind::Equals,
            '*' => TokKind::Star,
            ':' | '+' | '-' | '/' | '%' | '<' | '>' | '!' | '&' | '|' | '^' | '~' => {
                TokKind::Operator
            }
            _ => TokKind::Other,
        };
        let end = byte + character.len_utf8();
        tokens.push(ScriptToken {
            kind,
            text: character.to_string(),
            start: byte,
            end,
        });
        index += 1;
    }
    tokens
}

fn is_mysql_word_char(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '@' | '$')
}

fn matching_close(tokens: &[ScriptToken], open: usize) -> Option<usize> {
    if tokens.get(open)?.kind != TokKind::Open {
        return None;
    }
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
            TokKind::Open => depth += 1,
            TokKind::Close => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_qualified_identifier(
    tokens: &[ScriptToken],
    start: usize,
) -> Option<(Vec<String>, usize)> {
    let first = tokens.get(start)?;
    if !first.is_plain_identifier() {
        return None;
    }
    let mut parts = vec![first.text.clone()];
    let mut index = start + 1;
    while tokens
        .get(index)
        .is_some_and(|token| token.kind == TokKind::Dot)
    {
        let Some(next) = tokens.get(index + 1) else {
            break;
        };
        if !next.is_plain_identifier() {
            break;
        }
        parts.push(next.text.clone());
        index += 2;
    }
    Some((parts, index))
}

fn is_type_stop_word(word: &str) -> bool {
    matches!(
        word.to_ascii_uppercase().as_str(),
        "TABLE"
            | "CURSOR"
            | "AS"
            | "READONLY"
            | "DEFAULT"
            | "OUTPUT"
            | "OUT"
            | "IN"
            | "INOUT"
            | "NOT"
            | "NULL"
            | "CONDITION"
            | "HANDLER"
            | "VALUE"
            | "FOR"
    )
}

/// Parse a type reference starting at `start`, returning `(type_text, next)`.
fn parse_type_tokens(
    before: &str,
    tokens: &[ScriptToken],
    start: usize,
) -> (String, usize) {
    let Some(first) = tokens.get(start) else {
        return (String::new(), start);
    };
    if !matches!(first.kind, TokKind::Word | TokKind::QuotedIdentifier) {
        return (String::new(), start);
    }
    if first.kind == TokKind::Word && is_type_stop_word(&first.text) {
        return (String::new(), start);
    }
    let mut type_text = first.text.clone();
    let mut index = start + 1;
    while tokens
        .get(index)
        .is_some_and(|token| token.kind == TokKind::Dot)
    {
        let Some(next) = tokens.get(index + 1) else {
            break;
        };
        if !next.is_plain_identifier() {
            break;
        }
        type_text.push('.');
        type_text.push_str(&next.text);
        index += 2;
    }
    if tokens
        .get(index)
        .is_some_and(|token| token.kind == TokKind::Open)
        && let Some(close) = matching_close(tokens, index)
    {
        if let Some(span) = before.get(tokens[index].start..tokens[close].end) {
            type_text.push_str(span);
        }
        index = close + 1;
    }
    if let Some(token) = tokens.get(index)
        && token.kind == TokKind::Word
        && (token.text.eq_ignore_ascii_case("PRECISION")
            || token.text.eq_ignore_ascii_case("VARYING"))
    {
        type_text.push(' ');
        type_text.push_str(&token.text);
        index += 1;
        if tokens
            .get(index)
            .is_some_and(|token| token.kind == TokKind::Open)
            && let Some(close) = matching_close(tokens, index)
        {
            if let Some(span) = before.get(tokens[index].start..tokens[close].end) {
                type_text.push_str(span);
            }
            index = close + 1;
        }
    }
    (type_text, index)
}

fn is_statement_starter(token: &ScriptToken) -> bool {
    if token.kind != TokKind::Word {
        return false;
    }
    const STARTERS: &[&str] = &[
        "SELECT",
        "INSERT",
        "UPDATE",
        "DELETE",
        "REPLACE",
        "MERGE",
        "CREATE",
        "ALTER",
        "DROP",
        "TRUNCATE",
        "RENAME",
        "DECLARE",
        "SET",
        "EXEC",
        "EXECUTE",
        "CALL",
        "IF",
        "WHILE",
        "BEGIN",
        "COMMIT",
        "ROLLBACK",
        "SAVE",
        "PRINT",
        "RAISERROR",
        "THROW",
        "WAITFOR",
        "USE",
        "GRANT",
        "DENY",
        "REVOKE",
        "BACKUP",
        "RESTORE",
        "DBCC",
        "WITH",
        "RETURN",
        "OPEN",
        "CLOSE",
        "DEALLOCATE",
        "FETCH",
        "KILL",
        "CHECKPOINT",
        "RECONFIGURE",
        "SHUTDOWN",
        "ENABLE",
        "DISABLE",
        "BULK",
        "HANDLER",
        "LOAD",
        "DO",
        "START",
        "STOP",
        "ANALYZE",
        "OPTIMIZE",
        "CHECK",
        "CHECKSUM",
        "REPAIR",
        "FLUSH",
        "RESET",
        "PURGE",
        "XA",
        "INSTALL",
        "UNINSTALL",
        "IMPORT",
        "CHANGE",
        "CLONE",
        "RESTART",
        "HELP",
        "DELIMITER",
    ];
    STARTERS
        .iter()
        .any(|starter| token.text.eq_ignore_ascii_case(starter))
}

fn is_continuation_statement_start(tokens: &[ScriptToken], index: usize) -> bool {
    let Some(token) = tokens.get(index) else {
        return false;
    };
    let Some(previous) = index.checked_sub(1).and_then(|i| tokens.get(i)) else {
        return false;
    };
    if token.is_word("SELECT") {
        if previous.is_word("UNION")
            || previous.is_word("INTERSECT")
            || previous.is_word("EXCEPT")
            || previous.is_word("AS")
        {
            return true;
        }
        if previous.is_word("ALL")
            && index
                .checked_sub(2)
                .and_then(|i| tokens.get(i))
                .is_some_and(|t| t.is_word("UNION"))
        {
            return true;
        }
    }
    if token.is_word("WITH")
        && (previous.kind == TokKind::Close
            || matches!(
                previous.kind,
                TokKind::Word
                    | TokKind::QuotedIdentifier
                    | TokKind::TempTable
                    | TokKind::Variable
            ))
    {
        // Table hint: `FROM t WITH (NOLOCK)`.
        return true;
    }
    false
}

fn is_go_line(before: &str, token: &ScriptToken) -> bool {
    if !token.is_word("GO") {
        return false;
    }
    let line_start = before[..token.start]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let line_end = before[token.end..]
        .find('\n')
        .map(|index| token.end + index)
        .unwrap_or(before.len());
    let line = before[line_start..line_end].trim();
    let line = line.split("--").next().unwrap_or(line).trim();
    let mut parts = line.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    first.eq_ignore_ascii_case("GO")
        && parts.all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

fn statement_end_byte(
    before: &str,
    tokens: &[ScriptToken],
    from_idx: usize,
    dialect: Dialect,
) -> usize {
    let mut depth = 0usize;
    let mut index = from_idx;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.kind {
            TokKind::Open => depth += 1,
            TokKind::Close => depth = depth.saturating_sub(1),
            TokKind::Semicolon if depth == 0 => return token.start,
            _ if depth == 0
                && dialect == Dialect::MsSql
                && token.kind == TokKind::Word
                && token.is_word("GO")
                && is_go_line(before, token) =>
            {
                return token.start;
            }
            _ if depth == 0
                && index > from_idx
                && token.kind == TokKind::Word
                && is_statement_starter(token)
                && !is_continuation_statement_start(tokens, index) =>
            {
                return token.start;
            }
            _ => {}
        }
        index += 1;
    }
    before.len()
}

fn skip_declaration_tail(
    before: &str,
    tokens: &[ScriptToken],
    start: usize,
    dialect: Dialect,
) -> (usize, bool) {
    let mut index = start;
    let mut depth = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.kind {
            TokKind::Open => {
                depth += 1;
                index += 1;
            }
            TokKind::Close => {
                if depth > 0 {
                    depth -= 1;
                    index += 1;
                } else {
                    break;
                }
            }
            TokKind::Comma if depth == 0 => return (index + 1, true),
            TokKind::Semicolon if depth == 0 => return (index, false),
            TokKind::Word
                if depth == 0
                    && token.is_word("GO")
                    && dialect == Dialect::MsSql
                    && is_go_line(before, token) =>
            {
                return (index, false);
            }
            TokKind::Word
                if depth == 0
                    && is_statement_starter(token)
                    && !is_continuation_statement_start(tokens, index) =>
            {
                return (index, false);
            }
            _ => index += 1,
        }
    }
    (index, false)
}

fn virtual_from_columns(name: &str, columns: Vec<ColumnInfo>, detail: &str) -> VirtualTable {
    let column_names = columns.iter().map(|column| column.name.clone()).collect();
    let column_types = columns
        .iter()
        .map(|column| (column.name.clone(), column.data_type.clone()))
        .collect();
    VirtualTable {
        name: name.to_string(),
        columns: column_names,
        column_types,
        detail: Some(detail.to_string()),
    }
}

fn table_info_from_virtual(table: &VirtualTable) -> TableInfo {
    let columns = table
        .columns
        .iter()
        .map(|name| {
            let data_type = table
                .column_types
                .iter()
                .find(|(column, _)| column.eq_ignore_ascii_case(name))
                .map(|(_, data_type)| data_type.clone())
                .unwrap_or_default();
            ColumnInfo::new(name.clone(), data_type)
        })
        .collect();
    TableInfo {
        name: table.name.clone(),
        columns,
        ..TableInfo::default()
    }
}

fn known_tables_for(catalog: &Catalog, temp_tables: &[VirtualTable]) -> Vec<TableInfo> {
    let mut known: Vec<TableInfo> = catalog
        .tables
        .iter()
        .chain(catalog.views.iter())
        .cloned()
        .collect();
    for table in temp_tables {
        known.push(table_info_from_virtual(table));
    }
    known
}

fn upsert_temp_entry(
    tables: &mut Vec<TempEntry>,
    table: VirtualTable,
    session: bool,
    owner: Option<usize>,
) {
    if let Some(existing) = tables
        .iter_mut()
        .find(|entry| entry.table.name.eq_ignore_ascii_case(&table.name))
    {
        existing.table = table;
        existing.session = session;
        existing.owner = owner;
    } else {
        tables.push(TempEntry {
            table,
            session,
            owner,
        });
    }
}

fn upsert_virtual_table(tables: &mut Vec<VirtualTable>, table: VirtualTable) {
    if let Some(existing) = tables
        .iter_mut()
        .find(|entry| entry.name.eq_ignore_ascii_case(&table.name))
    {
        *existing = table;
    } else {
        tables.push(table);
    }
}

fn resolve_known_columns(
    catalog: &Catalog,
    temp_tables: &[VirtualTable],
    source: &str,
) -> Vec<ColumnInfo> {
    let last = source.rsplit('.').next().unwrap_or(source);
    if let Some(table) = catalog
        .tables
        .iter()
        .chain(catalog.views.iter())
        .find(|table| table.name.eq_ignore_ascii_case(last))
    {
        return table.columns.clone();
    }
    if let Some(table) = temp_tables
        .iter()
        .find(|table| table.name.eq_ignore_ascii_case(last))
    {
        return table_info_from_virtual(table).columns;
    }
    Vec::new()
}

// ---------------------------------------------------------------------------
// T-SQL scanner
// ---------------------------------------------------------------------------

struct SelectFrame {
    depth: usize,
    start: usize,
    saw_from: bool,
    saw_into: bool,
}

struct TempEntry {
    table: VirtualTable,
    session: bool,
    owner: Option<usize>,
}

struct MssqlVarDecl {
    info: VariableInfo,
    owner: Option<usize>,
    depth: usize,
    seq: usize,
}

struct MssqlProcFrame {
    id: usize,
    params: Vec<VariableInfo>,
    pending_begin: bool,
}

enum MssqlConstruct {
    Block { closes_proc: Option<usize> },
    Case,
}

fn scan_mssql(before: &str, catalog: &Catalog) -> ScriptSymbols {
    let tokens = lex_script(before, Dialect::MsSql);
    let mut var_decls: Vec<MssqlVarDecl> = Vec::new();
    let mut proc_stack: Vec<MssqlProcFrame> = Vec::new();
    let mut constructs: Vec<MssqlConstruct> = Vec::new();
    let mut temp_entries: Vec<TempEntry> = Vec::new();
    let mut select_frames: Vec<SelectFrame> = Vec::new();
    let mut paren_depth = 0usize;
    let mut cte_start: Option<usize> = None;
    let mut next_proc_id = 0usize;
    let mut seq = 0usize;
    let mut index = 0usize;

    while index < tokens.len() {
        let token = &tokens[index];
        if paren_depth == 0
            && token.kind == TokKind::Word
            && is_statement_starter(token)
            && !is_continuation_statement_start(&tokens, index)
        {
            select_frames.clear();
            if token.is_word("WITH") {
                cte_start = Some(token.start);
            } else if token.is_word("SELECT") && cte_start.is_some() {
                // The outer SELECT of a `WITH ... SELECT ... INTO #t`.
            } else {
                cte_start = None;
            }
        }
        if token.kind == TokKind::Semicolon && paren_depth == 0 {
            select_frames.clear();
            cte_start = None;
        }
        if paren_depth == 0
            && token.kind == TokKind::Word
            && token.is_word("GO")
            && is_go_line(before, token)
        {
            proc_stack.clear();
            constructs.clear();
            select_frames.clear();
            var_decls.clear();
            temp_entries.retain(|entry| entry.session);
            paren_depth = 0;
            cte_start = None;
            index += 1;
            continue;
        }
        match token.kind {
            TokKind::Open => paren_depth += 1,
            TokKind::Close => {
                paren_depth = paren_depth.saturating_sub(1);
                select_frames.retain(|frame| frame.depth <= paren_depth);
            }
            _ => {}
        }
        if token.kind != TokKind::Word {
            index += 1;
            continue;
        }
        if token.is_word("SELECT") {
            let start = if paren_depth == 0 {
                cte_start.take().unwrap_or(token.start)
            } else {
                token.start
            };
            select_frames.push(SelectFrame {
                depth: paren_depth,
                start,
                saw_from: false,
                saw_into: false,
            });
            index += 1;
            continue;
        }
        if token.is_word("FROM") {
            if let Some(frame) = select_frames
                .iter_mut()
                .rev()
                .find(|frame| frame.depth == paren_depth)
            {
                frame.saw_from = true;
            }
            index += 1;
            continue;
        }
        if token.is_word("INTO") {
            if paren_depth == 0
                && let Some(name_token) = tokens.get(index + 1)
                && name_token.kind == TokKind::TempTable
                && name_token.text.starts_with('#')
                && let Some(frame) = select_frames
                    .iter_mut()
                    .rev()
                    .find(|frame| frame.depth == paren_depth)
                && !frame.saw_from
                && !frame.saw_into
            {
                let select_start = frame.start;
                let statement_end =
                    statement_end_byte(before, &tokens, index, Dialect::MsSql);
                let body = format!(
                    "{}{}",
                    before.get(select_start..token.start).unwrap_or(""),
                    before
                        .get(name_token.end..statement_end)
                        .unwrap_or("")
                );
                let existing: Vec<VirtualTable> = temp_entries
                    .iter()
                    .map(|entry| entry.table.clone())
                    .collect();
                let known = known_tables_for(catalog, &existing);
                let columns = extras::infer_select_columns(
                    &body,
                    Dialect::MsSql,
                    catalog,
                    &known,
                );
                upsert_temp_entry(
                    &mut temp_entries,
                    virtual_from_columns(&name_token.text, columns, "临时表"),
                    true,
                    None,
                );
                frame.saw_into = true;
            }
            index += 1;
            continue;
        }
        if token.is_word("BEGIN") {
            let is_transaction = tokens.get(index + 1).is_some_and(|next| {
                next.is_word("TRAN")
                    || next.is_word("TRANSACTION")
                    || next.is_word("DISTRIBUTED")
                    || next.is_word("DIALOG")
            });
            if !is_transaction {
                let mut closes_proc = None;
                if let Some(proc) = proc_stack.last_mut()
                    && proc.pending_begin
                {
                    closes_proc = Some(proc.id);
                    proc.pending_begin = false;
                }
                constructs.push(MssqlConstruct::Block { closes_proc });
            }
            index += 1;
            continue;
        }
        if token.is_word("CASE") {
            constructs.push(MssqlConstruct::Case);
            index += 1;
            continue;
        }
        if token.is_word("END") {
            if let Some(construct) = constructs.pop() {
                if let MssqlConstruct::Block { closes_proc } = construct
                    && let Some(id) = closes_proc
                    && proc_stack.last().is_some_and(|proc| proc.id == id)
                {
                    proc_stack.pop();
                    temp_entries.retain(|entry| entry.owner != Some(id));
                }
            }
            let skip_try = tokens
                .get(index + 1)
                .is_some_and(|next| next.is_word("TRY") || next.is_word("CATCH"));
            index += if skip_try { 2 } else { 1 };
            continue;
        }
        if token.is_word("DECLARE") {
            let owner = proc_stack.last().map(|proc| proc.id);
            let depth = constructs.len();
            let (variables, tables, next_index) =
                parse_mssql_declare(before, &tokens, index, owner, catalog);
            for info in variables {
                seq += 1;
                var_decls.push(MssqlVarDecl {
                    info,
                    owner,
                    depth,
                    seq,
                });
            }
            for table in tables {
                let is_table_var = table.name.starts_with('@');
                upsert_temp_entry(
                    &mut temp_entries,
                    table,
                    !is_table_var,
                    if is_table_var { owner } else { None },
                );
            }
            index = next_index.max(index + 1);
            continue;
        }
        if (token.is_word("CREATE") || token.is_word("ALTER"))
            && let Some((params, as_index)) =
                parse_mssql_routine_header(before, &tokens, index)
        {
            next_proc_id += 1;
            let pending_begin = tokens
                .get(as_index + 1)
                .is_some_and(|next| next.is_word("BEGIN"));
            proc_stack.push(MssqlProcFrame {
                id: next_proc_id,
                params,
                pending_begin,
            });
            index = as_index + 1;
            continue;
        }
        if token.is_word("CREATE")
            && let Some((table, next_index)) =
                parse_mssql_create_temp(before, &tokens, index)
        {
            upsert_temp_entry(&mut temp_entries, table, true, None);
            index = next_index.max(index + 1);
            continue;
        }
        if token.is_word("DROP")
            && let Some(next_index) =
                parse_mssql_drop_temp(before, &tokens, index, &mut temp_entries)
        {
            index = next_index.max(index + 1);
            continue;
        }
        index += 1;
    }

    finalize_mssql_variables(&var_decls, &proc_stack, &temp_entries)
}

fn parse_mssql_declare(
    before: &str,
    tokens: &[ScriptToken],
    declare_index: usize,
    _owner: Option<usize>,
    catalog: &Catalog,
) -> (Vec<VariableInfo>, Vec<VirtualTable>, usize) {
    let mut variables = Vec::new();
    let mut tables = Vec::new();
    let mut index = declare_index + 1;
    while index < tokens.len() {
        let token = &tokens[index];
        let name = if token.kind == TokKind::Variable && !token.text.starts_with("@@") {
            index += 1;
            token.text.clone()
        } else if token.is_plain_identifier()
            && tokens
                .get(index + 1)
                .is_some_and(|next| next.is_word("CURSOR"))
        {
            index += 1;
            token.text.clone()
        } else {
            break;
        };
        if tokens.get(index).is_some_and(|next| next.is_word("AS")) {
            index += 1;
        }
        if tokens
            .get(index)
            .is_some_and(|next| next.is_word("TABLE"))
        {
            index += 1;
            let mut columns = Vec::new();
            if tokens
                .get(index)
                .is_some_and(|next| next.kind == TokKind::Open)
            {
                if let Some(close) = matching_close(tokens, index) {
                    let list = before
                        .get(tokens[index].end..tokens[close].start)
                        .unwrap_or("");
                    columns = extras::temp_columns(list, Dialect::MsSql);
                    index = close + 1;
                } else {
                    index += 1;
                }
            }
            tables.push(virtual_from_columns(&name, columns, "表变量"));
            if tokens
                .get(index)
                .is_some_and(|next| next.kind == TokKind::Comma)
            {
                index += 1;
                continue;
            }
            break;
        }
        if tokens
            .get(index)
            .is_some_and(|next| next.is_word("CURSOR"))
        {
            variables.push(VariableInfo {
                name,
                data_type: "CURSOR".to_string(),
                scope: SymbolScope::Batch,
                is_parameter: false,
                detail: Some("游标".to_string()),
            });
            index += 1;
            break;
        }
        let (data_type, next_index) = parse_type_tokens(before, tokens, index);
        let is_readonly = tokens
            .get(next_index)
            .is_some_and(|next| next.is_word("READONLY"));
        let type_columns = if is_readonly || data_type.contains('.') {
            resolve_known_columns(catalog, &[], &data_type)
        } else {
            Vec::new()
        };
        if is_readonly || (!type_columns.is_empty() && data_type.contains('.')) {
            tables.push(virtual_from_columns(&name, type_columns, "表变量"));
            let tail_start = if is_readonly {
                next_index + 1
            } else {
                next_index
            };
            let (after_tail, saw_comma) =
                skip_declaration_tail(before, tokens, tail_start, Dialect::MsSql);
            index = after_tail.max(index + 1);
            if saw_comma {
                continue;
            }
            break;
        }
        variables.push(VariableInfo {
            name,
            data_type,
            scope: SymbolScope::Batch,
            is_parameter: false,
            detail: None,
        });
        let (after_tail, saw_comma) =
            skip_declaration_tail(before, tokens, next_index, Dialect::MsSql);
        index = after_tail.max(index + 1);
        if saw_comma {
            continue;
        }
        break;
    }
    (variables, tables, index)
}

fn parse_mssql_routine_header(
    before: &str,
    tokens: &[ScriptToken],
    create_index: usize,
) -> Option<(Vec<VariableInfo>, usize)> {
    let mut index = create_index + 1;
    if tokens.get(index).is_some_and(|token| token.is_word("OR"))
        && tokens
            .get(index + 1)
            .is_some_and(|token| token.is_word("ALTER"))
    {
        index += 2;
    }
    let keyword = tokens.get(index)?;
    if keyword.kind != TokKind::Word {
        return None;
    }
    let kind = keyword.text.to_ascii_uppercase();
    if !matches!(kind.as_str(), "PROC" | "PROCEDURE" | "FUNCTION" | "TRIGGER") {
        return None;
    }
    index += 1;
    if let Some((_, after_name)) = parse_qualified_identifier(tokens, index) {
        index = after_name;
    } else if tokens.get(index).is_some() {
        index += 1;
    }
    let mut params = Vec::new();
    if matches!(kind.as_str(), "PROC" | "PROCEDURE" | "FUNCTION") {
        if tokens
            .get(index)
            .is_some_and(|token| token.kind == TokKind::Open)
        {
            let close = matching_close(tokens, index)?;
            params = parse_tsql_params(before, &tokens[..close], index + 1, close);
            index = close + 1;
        } else if matches!(kind.as_str(), "PROC" | "PROCEDURE") {
            let mut end = index;
            let mut depth = 0usize;
            while end < tokens.len() {
                let token = &tokens[end];
                match token.kind {
                    TokKind::Open => depth += 1,
                    TokKind::Close => depth = depth.saturating_sub(1),
                    TokKind::Semicolon if depth == 0 => break,
                    TokKind::Word
                        if depth == 0
                            && (token.is_word("AS")
                                || token.is_word("WITH")
                                || token.is_word("FOR")) =>
                    {
                        break;
                    }
                    _ => {}
                }
                end += 1;
            }
            params = parse_tsql_params(before, &tokens[..end], index, end);
            index = end;
        }
    }
    let mut depth = 0usize;
    let mut scan = index;
    while scan < tokens.len() {
        let token = &tokens[scan];
        match token.kind {
            TokKind::Open => depth += 1,
            TokKind::Close => depth = depth.saturating_sub(1),
            TokKind::Semicolon if depth == 0 => return None,
            TokKind::Word if depth == 0 && token.is_word("AS") => {
                let previous = scan.checked_sub(1).and_then(|i| tokens.get(i));
                if previous.is_some_and(|token| token.is_word("EXECUTE")) {
                    scan += 1;
                    continue;
                }
                return Some((params, scan));
            }
            _ => {}
        }
        scan += 1;
    }
    None
}

fn parse_tsql_params(
    before: &str,
    tokens: &[ScriptToken],
    start: usize,
    end: usize,
) -> Vec<VariableInfo> {
    let mut params = Vec::new();
    let mut segment_start = start;
    let mut parenthesis = 0usize;
    let mut index = start;
    let flush = |from: usize, to: usize, params: &mut Vec<VariableInfo>| {
        let mut cursor = from;
        while cursor < to && tokens.get(cursor).is_some_and(|t| t.kind == TokKind::Comma) {
            cursor += 1;
        }
        let Some(name_token) = tokens.get(cursor) else {
            return;
        };
        if name_token.kind != TokKind::Variable || name_token.text.starts_with("@@") {
            return;
        }
        let (data_type, _) = parse_type_tokens(before, &tokens[..to], cursor + 1);
        params.push(VariableInfo {
            name: name_token.text.clone(),
            data_type,
            scope: SymbolScope::Block,
            is_parameter: true,
            detail: Some("参数".to_string()),
        });
    };
    while index < end && index < tokens.len() {
        match tokens[index].kind {
            TokKind::Open => parenthesis += 1,
            TokKind::Close => parenthesis = parenthesis.saturating_sub(1),
            TokKind::Comma if parenthesis == 0 => {
                flush(segment_start, index, &mut params);
                segment_start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    flush(segment_start, end, &mut params);
    params
}

fn parse_mssql_create_temp(
    before: &str,
    tokens: &[ScriptToken],
    create_index: usize,
) -> Option<(VirtualTable, usize)> {
    let mut index = create_index + 1;
    if tokens.get(index).is_some_and(|token| token.is_word("OR"))
        && tokens
            .get(index + 1)
            .is_some_and(|token| token.is_word("ALTER"))
    {
        index += 2;
    }
    if !tokens.get(index).is_some_and(|token| token.is_word("TABLE")) {
        return None;
    }
    index += 1;
    if tokens.get(index).is_some_and(|token| token.is_word("IF"))
        && tokens
            .get(index + 1)
            .is_some_and(|token| token.is_word("NOT"))
        && tokens
            .get(index + 2)
            .is_some_and(|token| token.is_word("EXISTS"))
    {
        index += 3;
    }
    let name_token = tokens.get(index)?;
    if name_token.kind != TokKind::TempTable || !name_token.text.starts_with('#') {
        return None;
    }
    let name = name_token.text.clone();
    index += 1;
    let mut columns = Vec::new();
    let mut next_index = index;
    if tokens
        .get(index)
        .is_some_and(|token| token.kind == TokKind::Open)
        && let Some(close) = matching_close(tokens, index)
    {
        let list = before
            .get(tokens[index].end..tokens[close].start)
            .unwrap_or("");
        columns = extras::temp_columns(list, Dialect::MsSql);
        next_index = close + 1;
    }
    Some((virtual_from_columns(&name, columns, "临时表"), next_index))
}

fn parse_mssql_drop_temp(
    before: &str,
    tokens: &[ScriptToken],
    drop_index: usize,
    entries: &mut Vec<TempEntry>,
) -> Option<usize> {
    let mut index = drop_index + 1;
    if !tokens.get(index).is_some_and(|token| token.is_word("TABLE")) {
        return None;
    }
    index += 1;
    if tokens.get(index).is_some_and(|token| token.is_word("IF"))
        && tokens
            .get(index + 1)
            .is_some_and(|token| token.is_word("EXISTS"))
    {
        index += 2;
    }
    let mut matched = false;
    loop {
        let Some(token) = tokens.get(index) else {
            break;
        };
        if token.kind == TokKind::TempTable && token.text.starts_with('#') {
            entries.retain(|entry| !entry.table.name.eq_ignore_ascii_case(&token.text));
            matched = true;
            index += 1;
            if tokens
                .get(index)
                .is_some_and(|next| next.kind == TokKind::Comma)
            {
                index += 1;
                continue;
            }
            break;
        }
        // Qualified or normal table names are not temp tables; keep scanning
        // past them to avoid looping on the DROP token itself.
        if token.is_plain_identifier() {
            index += 1;
            if tokens
                .get(index)
                .is_some_and(|next| next.kind == TokKind::Dot)
            {
                index += 1;
                continue;
            }
            if tokens
                .get(index)
                .is_some_and(|next| next.kind == TokKind::Comma)
            {
                index += 1;
                continue;
            }
        }
        break;
    }
    let _ = (before, matched);
    Some(index)
}

fn finalize_mssql_variables(
    declarations: &[MssqlVarDecl],
    proc_stack: &[MssqlProcFrame],
    temp_entries: &[TempEntry],
) -> ScriptSymbols {
    let active_procs: HashSet<usize> = proc_stack.iter().map(|proc| proc.id).collect();
    let mut winners: HashMap<String, (u8, usize, usize, VariableInfo)> = HashMap::new();
    let mut consider = |info: VariableInfo, rank: u8, depth: usize, seq: usize| {
        let key = info.name.to_lowercase();
        let replace = match winners.get(&key) {
            Some((old_rank, old_depth, old_seq, _)) => {
                (rank, depth, seq) >= (*old_rank, *old_depth, *old_seq)
            }
            None => true,
        };
        if replace {
            winners.insert(key, (rank, depth, seq, info));
        }
    };
    for declaration in declarations {
        if let Some(owner) = declaration.owner
            && !active_procs.contains(&owner)
        {
            continue;
        }
        let rank = match declaration.info.scope {
            SymbolScope::Session => 0,
            SymbolScope::Batch => 1,
            SymbolScope::Block => 2,
        };
        consider(
            declaration.info.clone(),
            rank,
            declaration.depth,
            declaration.seq,
        );
    }
    for proc in proc_stack {
        for param in &proc.params {
            consider(param.clone(), 2, 0, 0);
        }
    }
    let mut variables: Vec<(usize, VariableInfo)> = winners
        .into_values()
        .map(|(_, _, seq, info)| (seq, info))
        .collect();
    variables.sort_by_key(|(seq, info)| (*seq, info.name.to_lowercase()));
    let temp_tables = temp_entries
        .iter()
        .map(|entry| entry.table.clone())
        .collect();
    ScriptSymbols {
        variables: variables.into_iter().map(|(_, info)| info).collect(),
        temp_tables,
    }
}

// ---------------------------------------------------------------------------
// MySQL / MariaDB scanner
// ---------------------------------------------------------------------------

struct MysqlFrame {
    depth: usize,
    variables: Vec<(VariableInfo, usize)>,
}

enum MysqlConstruct {
    Block,
    If,
    Case,
    While,
    Loop,
    Repeat,
}

fn upsert_session_variable(variables: &mut Vec<VariableInfo>, name: &str) {
    if variables
        .iter()
        .any(|existing| existing.name.eq_ignore_ascii_case(name))
    {
        return;
    }
    variables.push(VariableInfo {
        name: name.to_string(),
        data_type: String::new(),
        scope: SymbolScope::Session,
        is_parameter: false,
        detail: Some("用户变量".to_string()),
    });
}

fn scan_mysql(before: &str, catalog: &Catalog) -> ScriptSymbols {
    let tokens = lex_script(before, Dialect::MySql);
    let mut session_variables: Vec<VariableInfo> = Vec::new();
    let mut temp_tables: Vec<VirtualTable> = Vec::new();
    let mut frames: Vec<MysqlFrame> = Vec::new();
    let mut constructs: Vec<MysqlConstruct> = Vec::new();
    let mut pending_program: Option<Vec<VariableInfo>> = None;
    let mut select_frames: Vec<SelectFrame> = Vec::new();
    let mut paren_depth = 0usize;
    let mut seq = 0usize;
    let mut index = 0usize;

    while index < tokens.len() {
        let token = &tokens[index];
        if paren_depth == 0
            && token.kind == TokKind::Word
            && is_statement_starter(token)
            && !is_continuation_statement_start(&tokens, index)
        {
            select_frames.clear();
        }
        match token.kind {
            TokKind::Open => paren_depth += 1,
            TokKind::Close => {
                paren_depth = paren_depth.saturating_sub(1);
                select_frames.retain(|frame| frame.depth <= paren_depth);
            }
            TokKind::Semicolon if paren_depth == 0 => {
                select_frames.clear();
                if frames.is_empty() && pending_program.is_some() {
                    pending_program = None;
                }
            }
            _ => {}
        }
        if token.is_user_variable() && is_colon_equals_assignment(&tokens, index + 1) {
            upsert_session_variable(&mut session_variables, &token.text);
        }
        if token.kind != TokKind::Word {
            index += 1;
            continue;
        }
        if token.is_word("SELECT") {
            select_frames.push(SelectFrame {
                depth: paren_depth,
                start: token.start,
                saw_from: false,
                saw_into: false,
            });
            index += 1;
            continue;
        }
        if token.is_word("FROM") {
            if let Some(frame) = select_frames
                .iter_mut()
                .rev()
                .find(|frame| frame.depth == paren_depth)
            {
                frame.saw_from = true;
            }
            index += 1;
            continue;
        }
        if token.is_word("INTO") {
            if select_frames
                .iter()
                .rev()
                .any(|frame| frame.depth == paren_depth)
            {
                let mut cursor = index + 1;
                let mut names = Vec::new();
                loop {
                    match tokens.get(cursor) {
                        Some(next) if next.is_user_variable() => {
                            names.push(next.text.clone());
                            cursor += 1;
                        }
                        _ => break,
                    }
                    if tokens
                        .get(cursor)
                        .is_some_and(|next| next.kind == TokKind::Comma)
                    {
                        cursor += 1;
                        continue;
                    }
                    break;
                }
                for name in names {
                    upsert_session_variable(&mut session_variables, &name);
                }
            }
            index += 1;
            continue;
        }
        if token.is_word("CREATE") {
            if let Some(params) = parse_mysql_routine_header(before, &tokens, index) {
                pending_program = Some(params);
                index += 1;
                continue;
            }
            if let Some((table, next_index)) =
                parse_mysql_create_temp(before, &tokens, index, catalog, &temp_tables)
            {
                upsert_virtual_table(&mut temp_tables, table);
                index = next_index.max(index + 1);
                continue;
            }
            index += 1;
            continue;
        }
        if token.is_word("DROP") {
            if let Some(next_index) =
                parse_mysql_drop_temp(before, &tokens, index, &mut temp_tables)
            {
                index = next_index.max(index + 1);
                continue;
            }
            index += 1;
            continue;
        }
        if token.is_word("SET") {
            for name in parse_mysql_set_user_variables(before, &tokens, index) {
                upsert_session_variable(&mut session_variables, &name);
            }
            index += 1;
            continue;
        }
        if token.is_word("BEGIN") {
            let next = tokens.get(index + 1);
            let is_transaction =
                next.is_some_and(|token| token.is_word("WORK") || token.kind == TokKind::Semicolon);
            let push = pending_program.is_some()
                || (!frames.is_empty() && !is_transaction)
                || next.is_some_and(|token| token.is_word("NOT"));
            if push {
                let params = pending_program.take().unwrap_or_default();
                let depth = frames.len() + 1;
                let mut variables: Vec<(VariableInfo, usize)> = Vec::new();
                for param in params {
                    seq += 1;
                    variables.push((param, seq));
                }
                frames.push(MysqlFrame { depth, variables });
                constructs.push(MysqlConstruct::Block);
            }
            index += 1;
            continue;
        }
        if token.is_word("END") {
            let next_upper = tokens
                .get(index + 1)
                .filter(|next| next.kind == TokKind::Word)
                .map(|next| next.text.to_ascii_uppercase());
            match next_upper.as_deref() {
                Some("IF") => {
                    pop_mysql_construct(&mut constructs, |construct| {
                        matches!(construct, MysqlConstruct::If)
                    });
                    index += 2;
                }
                Some("WHILE") => {
                    pop_mysql_construct(&mut constructs, |construct| {
                        matches!(construct, MysqlConstruct::While)
                    });
                    index += 2;
                }
                Some("LOOP") => {
                    pop_mysql_construct(&mut constructs, |construct| {
                        matches!(construct, MysqlConstruct::Loop)
                    });
                    index += 2;
                }
                Some("REPEAT") => {
                    pop_mysql_construct(&mut constructs, |construct| {
                        matches!(construct, MysqlConstruct::Repeat)
                    });
                    index += 2;
                }
                Some("CASE") => {
                    pop_mysql_construct(&mut constructs, |construct| {
                        matches!(construct, MysqlConstruct::Case)
                    });
                    index += 2;
                }
                _ => {
                    if let Some(construct) = constructs.pop() {
                        if matches!(construct, MysqlConstruct::Block) {
                            frames.pop();
                        }
                    }
                    index += 1;
                }
            }
            continue;
        }
        if token.is_word("IF") && !frames.is_empty() {
            let next = tokens.get(index + 1);
            let is_function = next.is_some_and(|token| token.kind == TokKind::Open);
            let is_exists = next.is_some_and(|token| {
                token.is_word("EXISTS") || token.is_word("NOT")
            });
            if !is_function && !is_exists {
                constructs.push(MysqlConstruct::If);
            }
        } else if token.is_word("CASE") && !frames.is_empty() {
            constructs.push(MysqlConstruct::Case);
        } else if token.is_word("WHILE") && !frames.is_empty() {
            constructs.push(MysqlConstruct::While);
        } else if token.is_word("LOOP") && !frames.is_empty() {
            constructs.push(MysqlConstruct::Loop);
        } else if token.is_word("REPEAT") && !frames.is_empty() {
            constructs.push(MysqlConstruct::Repeat);
        } else if token.is_word("DECLARE") && !frames.is_empty() {
            let variables = parse_mysql_declare(before, &tokens, index);
            if let Some(frame) = frames.last_mut() {
                for info in variables {
                    seq += 1;
                    frame.variables.push((info, seq));
                }
            }
        }
        index += 1;
    }

    let mut variables: Vec<(usize, VariableInfo)> = Vec::new();
    let mut winners: HashMap<String, (usize, usize, VariableInfo)> = HashMap::new();
    for frame in &frames {
        for (info, seq) in &frame.variables {
            let key = info.name.to_lowercase();
            let replace = match winners.get(&key) {
                Some((old_depth, old_seq, _)) => (frame.depth, *seq) >= (*old_depth, *old_seq),
                None => true,
            };
            if replace {
                winners.insert(key, (frame.depth, *seq, info.clone()));
            }
        }
    }
    variables.extend(
        winners
            .into_values()
            .map(|(_, seq, info)| (seq, info)),
    );
    variables.sort_by_key(|(seq, info)| (*seq, info.name.to_lowercase()));
    let mut all = session_variables;
    all.extend(variables.into_iter().map(|(_, info)| info));

    ScriptSymbols {
        variables: all,
        temp_tables,
    }
}

fn pop_mysql_construct(
    constructs: &mut Vec<MysqlConstruct>,
    predicate: impl Fn(&MysqlConstruct) -> bool,
) {
    if let Some(position) = constructs.iter().rposition(|construct| predicate(construct)) {
        constructs.truncate(position);
    }
}

fn parse_mysql_routine_header(
    before: &str,
    tokens: &[ScriptToken],
    create_index: usize,
) -> Option<Vec<VariableInfo>> {
    let mut index = create_index + 1;
    let mut depth_guard = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.kind {
            TokKind::Open => depth_guard += 1,
            TokKind::Close => depth_guard = depth_guard.saturating_sub(1),
            TokKind::Semicolon if depth_guard == 0 => return None,
            TokKind::Word if depth_guard == 0 => {
                let upper = token.text.to_ascii_uppercase();
                if matches!(upper.as_str(), "PROCEDURE" | "FUNCTION") {
                    let mut cursor = index + 1;
                    if let Some((_, after_name)) = parse_qualified_identifier(tokens, cursor) {
                        cursor = after_name;
                    } else {
                        cursor += 1;
                    }
                    if tokens
                        .get(cursor)
                        .is_some_and(|next| next.kind == TokKind::Open)
                    {
                        let close = matching_close(tokens, cursor)?;
                        return Some(parse_mysql_params(
                            before,
                            &tokens[..close],
                            cursor + 1,
                            close,
                        ));
                    }
                    return Some(Vec::new());
                }
                if matches!(upper.as_str(), "TRIGGER" | "EVENT") {
                    return Some(Vec::new());
                }
                if matches!(
                    upper.as_str(),
                    "TABLE"
                        | "VIEW"
                        | "INDEX"
                        | "DATABASE"
                        | "SCHEMA"
                        | "USER"
                        | "ROLE"
                        | "TABLESPACE"
                        | "SERVER"
                        | "LOGFILE"
                        | "SEQUENCE"
                        | "SPATIAL"
                        | "SYNONYM"
                        | "RESOURCE"
                ) {
                    return None;
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn parse_mysql_params(
    before: &str,
    tokens: &[ScriptToken],
    start: usize,
    end: usize,
) -> Vec<VariableInfo> {
    let mut params = Vec::new();
    let mut segment_start = start;
    let mut parenthesis = 0usize;
    let mut index = start;
    let flush = |from: usize, to: usize, params: &mut Vec<VariableInfo>| {
        if from >= to {
            return;
        }
        let mut cursor = from;
        if let Some(token) = tokens.get(cursor)
            && token.kind == TokKind::Word
            && (token.is_word("IN") || token.is_word("OUT") || token.is_word("INOUT"))
        {
            cursor += 1;
        }
        let Some(name_token) = tokens.get(cursor) else {
            return;
        };
        if !name_token.is_plain_identifier() {
            return;
        }
        let name = name_token.text.clone();
        let (data_type, _) = parse_type_tokens(before, &tokens[..to], cursor + 1);
        params.push(VariableInfo {
            name,
            data_type,
            scope: SymbolScope::Block,
            is_parameter: true,
            detail: Some("参数".to_string()),
        });
    };
    while index < end && index < tokens.len() {
        match tokens[index].kind {
            TokKind::Open => parenthesis += 1,
            TokKind::Close => parenthesis = parenthesis.saturating_sub(1),
            TokKind::Comma if parenthesis == 0 => {
                flush(segment_start, index, &mut params);
                segment_start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    flush(segment_start, end, &mut params);
    params
}

fn parse_mysql_declare(
    before: &str,
    tokens: &[ScriptToken],
    declare_index: usize,
) -> Vec<VariableInfo> {
    let mut index = declare_index + 1;
    let mut names = Vec::new();
    loop {
        let Some(token) = tokens.get(index) else {
            return Vec::new();
        };
        if !token.is_plain_identifier() {
            return Vec::new();
        }
        let upper = token.text.to_ascii_uppercase();
        if names.is_empty()
            && matches!(upper.as_str(), "CONTINUE" | "EXIT" | "UNDO" | "HANDLER")
        {
            return Vec::new();
        }
        names.push(token.text.clone());
        index += 1;
        if tokens
            .get(index)
            .is_some_and(|next| next.kind == TokKind::Comma)
        {
            index += 1;
            continue;
        }
        break;
    }
    let Some(next) = tokens.get(index) else {
        return Vec::new();
    };
    if next.kind == TokKind::Word
        && (next.is_word("CONDITION")
            || next.is_word("CURSOR")
            || next.is_word("HANDLER"))
    {
        return Vec::new();
    }
    let (data_type, _) = parse_type_tokens(before, tokens, index);
    if data_type.is_empty() {
        return Vec::new();
    }
    names
        .into_iter()
        .map(|name| VariableInfo {
            name,
            data_type: data_type.clone(),
            scope: SymbolScope::Block,
            is_parameter: false,
            detail: None,
        })
        .collect()
}

fn parse_mysql_set_user_variables(
    before: &str,
    tokens: &[ScriptToken],
    set_index: usize,
) -> Vec<String> {
    let mut names = Vec::new();
    let mut index = set_index + 1;
    loop {
        let Some(token) = tokens.get(index) else {
            break;
        };
        if !token.is_user_variable() {
            break;
        }
        let Some(operator) = tokens.get(index + 1) else {
            break;
        };
        let is_equals = operator.kind == TokKind::Equals;
        let is_colon_equals = is_colon_equals_assignment(tokens, index + 1);
        if !is_equals && !is_colon_equals {
            break;
        }
        names.push(token.text.clone());
        index += if is_equals { 2 } else { 3 };
        let mut depth = 0usize;
        while index < tokens.len() {
            let current = &tokens[index];
            match current.kind {
                TokKind::Open => {
                    depth += 1;
                    index += 1;
                }
                TokKind::Close => {
                    if depth > 0 {
                        depth -= 1;
                        index += 1;
                    } else {
                        break;
                    }
                }
                TokKind::Comma if depth == 0 => {
                    index += 1;
                    break;
                }
                TokKind::Semicolon if depth == 0 => return names,
                TokKind::Word
                    if depth == 0
                        && is_statement_starter(current)
                        && !is_continuation_statement_start(tokens, index) =>
                {
                    return names;
                }
                _ => index += 1,
            }
        }
        if tokens
            .get(index)
            .is_some_and(|next| next.is_user_variable())
        {
            continue;
        }
        break;
    }
    let _ = before;
    names
}

fn parse_mysql_create_temp(
    before: &str,
    tokens: &[ScriptToken],
    create_index: usize,
    catalog: &Catalog,
    existing_temp: &[VirtualTable],
) -> Option<(VirtualTable, usize)> {
    let mut index = create_index + 1;
    if tokens.get(index).is_some_and(|token| token.is_word("OR"))
        && tokens
            .get(index + 1)
            .is_some_and(|token| token.is_word("REPLACE"))
    {
        index += 2;
    }
    let explicit_temp = tokens.get(index).is_some_and(|token| {
        token.is_word("TEMPORARY") || token.is_word("TEMP")
    });
    if explicit_temp {
        index += 1;
    }
    if !tokens.get(index).is_some_and(|token| token.is_word("TABLE")) {
        return None;
    }
    if !explicit_temp {
        return None;
    }
    index += 1;
    if tokens.get(index).is_some_and(|token| token.is_word("IF"))
        && tokens
            .get(index + 1)
            .is_some_and(|token| token.is_word("NOT"))
        && tokens
            .get(index + 2)
            .is_some_and(|token| token.is_word("EXISTS"))
    {
        index += 3;
    }
    let (parts, after_name) = parse_qualified_identifier(tokens, index)?;
    let name = parts.last()?.clone();
    index = after_name;
    let mut columns = Vec::new();
    let mut next_index = index;
    let token = tokens.get(index);
    if token.is_some_and(|token| token.kind == TokKind::Open) {
        if let Some(close) = matching_close(tokens, index) {
            let inner = before
                .get(tokens[index].end..tokens[close].start)
                .unwrap_or("");
            let trimmed = inner.trim_start();
            if trimmed.len() >= 4
                && trimmed[..4].eq_ignore_ascii_case("LIKE")
            {
                let source = trimmed[4..]
                    .trim()
                    .chars()
                    .take_while(|character| {
                        character.is_alphanumeric()
                            || matches!(character, '_' | '$' | '.' | '`')
                    })
                    .collect::<String>();
                columns = resolve_known_columns(catalog, existing_temp, &source);
            } else {
                columns = extras::temp_columns(inner, Dialect::MySql);
            }
            next_index = close + 1;
        }
    } else if token.is_some_and(|token| token.is_word("LIKE")) {
        if let Some((source_parts, after_source)) =
            parse_qualified_identifier(tokens, index + 1)
        {
            let source = source_parts.join(".");
            columns = resolve_known_columns(catalog, existing_temp, &source);
            next_index = after_source;
        } else {
            next_index = index + 1;
        }
    } else if token.is_some_and(|token| {
        token.is_word("AS") || token.is_word("SELECT") || token.is_word("WITH")
    }) {
        let body_start_index = if token.is_some_and(|token| token.is_word("AS")) {
            index + 1
        } else {
            index
        };
        let select_index = if tokens
            .get(body_start_index)
            .is_some_and(|next| next.is_word("WITH"))
        {
            find_main_select_after_with(tokens, body_start_index)
        } else if tokens
            .get(body_start_index)
            .is_some_and(|next| next.is_word("SELECT"))
        {
            Some(body_start_index)
        } else {
            None
        };
        if let Some(select_index) = select_index {
            let statement_end =
                statement_end_byte(before, &tokens, select_index, Dialect::MySql);
            let body_start = tokens[body_start_index].start;
            let body = before
                .get(body_start..statement_end)
                .unwrap_or("");
            let known = known_tables_for(catalog, existing_temp);
            columns = extras::infer_select_columns(
                body,
                Dialect::MySql,
                catalog,
                &known,
            );
            next_index = body_start_index;
        } else {
            next_index = index + 1;
        }
    }
    Some((virtual_from_columns(&name, columns, "临时表"), next_index))
}

fn is_colon_equals_assignment(tokens: &[ScriptToken], operator_index: usize) -> bool {
    let Some(operator) = tokens.get(operator_index) else {
        return false;
    };
    operator.kind == TokKind::Operator
        && operator.text == ":"
        && tokens.get(operator_index + 1).is_some_and(|next| {
            next.kind == TokKind::Equals && next.start == operator.end
        })
}

fn find_main_select_after_with(tokens: &[ScriptToken], with_index: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = with_index + 1;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.kind {
            TokKind::Open => depth += 1,
            TokKind::Close => depth = depth.saturating_sub(1),
            TokKind::Semicolon if depth == 0 => return None,
            TokKind::Word if depth == 0 && token.is_word("SELECT") => return Some(index),
            _ => {}
        }
        index += 1;
    }
    None
}

fn parse_mysql_drop_temp(
    before: &str,
    tokens: &[ScriptToken],
    drop_index: usize,
    temp_tables: &mut Vec<VirtualTable>,
) -> Option<usize> {
    let mut index = drop_index + 1;
    if !tokens.get(index).is_some_and(|token| {
        token.is_word("TEMPORARY") || token.is_word("TEMP")
    }) {
        return None;
    }
    index += 1;
    if !tokens.get(index).is_some_and(|token| token.is_word("TABLE")) {
        return None;
    }
    index += 1;
    if tokens.get(index).is_some_and(|token| token.is_word("IF"))
        && tokens
            .get(index + 1)
            .is_some_and(|token| token.is_word("EXISTS"))
    {
        index += 2;
    }
    loop {
        let Some((parts, after)) = parse_qualified_identifier(tokens, index) else {
            break;
        };
        if let Some(name) = parts.last() {
            temp_tables.retain(|table| !table.name.eq_ignore_ascii_case(name));
        }
        index = after;
        if tokens
            .get(index)
            .is_some_and(|next| next.kind == TokKind::Comma)
        {
            index += 1;
            continue;
        }
        break;
    }
    let _ = before;
    Some(index)
}
