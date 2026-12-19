//! Rust-specific virtual-table helpers (temporary tables, table variables
//! and SELECT ... INTO targets), integrated into the reference completion engine.

use super::{Catalog, ColumnInfo, TableInfo, VirtualTable};
use crate::dialect::Dialect;

/// Infer the output columns of a `SELECT ... INTO #t` / `CREATE ... AS SELECT`
/// body using the shared tolerant scanner.
pub(crate) fn infer_select_columns(
    body: &str,
    dialect: Dialect,
    catalog: &Catalog,
    known: &[TableInfo],
) -> Vec<ColumnInfo> {
    let extractor = TempExtractor { dialect, catalog };
    extractor.infer_columns(body, known)
}

pub(crate) fn extra_virtual_tables(
    sql: &str,
    dialect: Dialect,
    catalog: &Catalog,
) -> Vec<VirtualTable> {
    let lower = sql.to_lowercase();
    if !(sql.contains('#')
        || sql.contains('@')
        || lower.contains("temp")
        || lower.contains("declare")
        || lower.contains(" into "))
    {
        return Vec::new();
    }
    let known: Vec<TableInfo> = catalog
        .tables
        .iter()
        .chain(catalog.views.iter())
        .cloned()
        .collect();
    let extractor = TempExtractor { dialect, catalog };
    extractor
        .temporary_tables(sql, &known)
        .into_iter()
        .map(|table| {
            let columns = table.columns.iter().map(|column| column.name.clone()).collect();
            let column_types = table
                .columns
                .iter()
                .map(|column| (column.name.clone(), column.data_type.clone()))
                .collect();
            let detail = Some(if table.name.starts_with('@') {
                "表变量".to_string()
            } else {
                "临时表".to_string()
            });
            VirtualTable {
                name: table.name,
                columns,
                column_types,
                detail,
            }
        })
        .collect()
}

struct CteDef {
    name: String,
    columns: Vec<String>,
    body: String,
}

struct TempExtractor<'a> {
    dialect: Dialect,
    catalog: &'a Catalog,
}

impl TempExtractor<'_> {
    fn temporary_tables(&self, sql: &str, known: &[TableInfo]) -> Vec<TableInfo> {
        let chars: Vec<char> = sql.chars().collect();
        let mut tables = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if let Some(next) = skip_quoted_or_comment(&chars, i, self.dialect) {
                i = next;
                continue;
            }
            if !is_word_start(chars[i]) {
                i += 1;
                continue;
            }
            let end = word_end(&chars, i);
            let word: String = chars[i..end].iter().collect();
            if word.eq_ignore_ascii_case("CREATE") {
                if let Some((table, next)) = self.parse_create_temp(&chars, end, known) {
                    if !table.columns.is_empty() {
                        tables.push(table);
                    }
                    i = next;
                    continue;
                }
            } else if word.eq_ignore_ascii_case("DECLARE") {
                if let Some((table, next)) = self.parse_declare_table(&chars, end) {
                    if !table.columns.is_empty() {
                        tables.push(table);
                    }
                    i = next;
                    continue;
                }
            } else if word.eq_ignore_ascii_case("SELECT")
                && let Some((table, next)) = self.parse_select_into(&chars, i, known)
            {
                if !table.columns.is_empty() {
                    tables.push(table);
                }
                i = next;
                continue;
            }
            i = end;
        }
        tables
    }

    fn parse_create_temp(
        &self,
        chars: &[char],
        start: usize,
        _known: &[TableInfo],
    ) -> Option<(TableInfo, usize)> {
        let mut i = skip_space(chars, start, self.dialect);
        let mut explicit_temp = false;
        if let Some((word, end)) = read_word(chars, i, self.dialect)
            && (word.eq_ignore_ascii_case("TEMP") || word.eq_ignore_ascii_case("TEMPORARY"))
        {
            explicit_temp = true;
            i = skip_space(chars, end, self.dialect);
        }
        let (word, end) = read_word(chars, i, self.dialect)?;
        if !word.eq_ignore_ascii_case("TABLE") {
            return None;
        }
        i = skip_space(chars, end, self.dialect);
        if let Some((word, end)) = read_word(chars, i, self.dialect)
            && word.eq_ignore_ascii_case("IF")
        {
            let mut cursor = skip_space(chars, end, self.dialect);
            if let Some((word, end)) = read_word(chars, cursor, self.dialect)
                && word.eq_ignore_ascii_case("NOT")
            {
                cursor = skip_space(chars, end, self.dialect);
                if let Some((word, end)) = read_word(chars, cursor, self.dialect)
                    && word.eq_ignore_ascii_case("EXISTS")
                {
                    i = skip_space(chars, end, self.dialect);
                } else {
                    return None;
                }
            } else {
                return None;
            }
        }
        let (name, end) = read_word(chars, i, self.dialect)?;
        let is_temp_name = name.starts_with('#');
        if !explicit_temp && !is_temp_name {
            return None;
        }
        if !is_temp_name && self.dialect == Dialect::MsSql {
            return None;
        }
        let open = skip_space(chars, end, self.dialect);
        if chars.get(open) != Some(&'(') {
            return None;
        }
        let close = matching_paren(chars, open, self.dialect)?;
        let list: String = chars[open + 1..close].iter().collect();
        Some((
            TableInfo {
                database: None,
                schema: None,
                name,
                columns: temp_columns(&list, self.dialect),
                            foreign_keys: Vec::new(),
                indexes: Vec::new(),
                triggers: Vec::new(),
                constraints: Vec::new(),
                partitions: Vec::new(),
            },
            close + 1,
        ))
    }

    fn parse_declare_table(&self, chars: &[char], start: usize) -> Option<(TableInfo, usize)> {
        let mut i = skip_space(chars, start, self.dialect);
        let (name, end) = read_word(chars, i, self.dialect)?;
        if !name.starts_with('@') {
            return None;
        }
        i = skip_space(chars, end, self.dialect);
        if let Some((word, end)) = read_word(chars, i, self.dialect)
            && word.eq_ignore_ascii_case("AS")
        {
            i = skip_space(chars, end, self.dialect);
        }
        let (word, end) = read_word(chars, i, self.dialect)?;
        if !word.eq_ignore_ascii_case("TABLE") {
            return None;
        }
        let open = skip_space(chars, end, self.dialect);
        if chars.get(open) != Some(&'(') {
            return None;
        }
        let close = matching_paren(chars, open, self.dialect)?;
        let list: String = chars[open + 1..close].iter().collect();
        Some((
            TableInfo {
                database: None,
                schema: None,
                name,
                columns: temp_columns(&list, self.dialect),
                            foreign_keys: Vec::new(),
                indexes: Vec::new(),
                triggers: Vec::new(),
                constraints: Vec::new(),
                partitions: Vec::new(),
            },
            close + 1,
        ))
    }

    fn parse_select_into(
        &self,
        chars: &[char],
        select_start: usize,
        known: &[TableInfo],
    ) -> Option<(TableInfo, usize)> {
        let mut depth = 0usize;
        let mut i = select_start + 6;
        while i < chars.len() {
            if let Some(next) = skip_quoted_or_comment(chars, i, self.dialect) {
                i = next;
                continue;
            }
            match chars[i] {
                '(' => {
                    depth += 1;
                    i += 1;
                    continue;
                }
                ')' => {
                    if depth == 0 {
                        return None;
                    }
                    depth -= 1;
                    i += 1;
                    continue;
                }
                ';' if depth == 0 => return None,
                _ => {}
            }
            if !is_word_start(chars[i]) {
                i += 1;
                continue;
            }
            let end = word_end(chars, i);
            let word: String = chars[i..end].iter().collect();
            if depth == 0 && word.eq_ignore_ascii_case("FROM") {
                return None;
            }
            if depth == 0 && word.eq_ignore_ascii_case("INTO") {
                let (name, name_end) = read_word(chars, end, self.dialect)?;
                if !name.starts_with('#') {
                    return None;
                }
                let statement_end = find_statement_end(chars, name_end, self.dialect);
                let body: String = chars[select_start..i]
                    .iter()
                    .chain(chars[name_end..statement_end].iter())
                    .collect();
                let columns = self.infer_columns(&body, known);
                return Some((
                    TableInfo {
                        database: None,
                        schema: None,
                        name,
                        columns,
                                    foreign_keys: Vec::new(),
                indexes: Vec::new(),
                triggers: Vec::new(),
                constraints: Vec::new(),
                partitions: Vec::new(),
            },
                    statement_end,
                ));
            }
            i = end;
        }
        None
    }

    /// Infers the output columns of a subquery or CTE body.
    fn infer_columns(&self, body: &str, known: &[TableInfo]) -> Vec<ColumnInfo> {
        let mut known = known.to_vec();
        for cte in cte_definitions(body, self.dialect) {
            let columns = if cte.columns.is_empty() {
                self.infer_columns(&cte.body, &known)
            } else {
                cte.columns
                    .iter()
                    .map(|name| ColumnInfo {
                        name: name.clone(),
                        data_type: "CTE".into(),
                                    primary_key: false,
            })
                    .collect()
            };
            known.push(TableInfo {
                database: None,
                schema: None,
                name: cte.name,
                columns,
                foreign_keys: Vec::new(),
                indexes: Vec::new(),
                triggers: Vec::new(),
                constraints: Vec::new(),
                partitions: Vec::new(),
            });
        }
        let chars: Vec<char> = body.chars().collect();
        let Some(select_start) = find_top_level_word_chars(&chars, "SELECT", self.dialect, 0)
        else {
            return Vec::new();
        };
        let from_start =
            find_top_level_word_chars(&chars, "FROM", self.dialect, select_start + 6)
                .unwrap_or(chars.len());
        let select_list: String = chars[select_start + 6..from_start].iter().collect();
        // Only expand `*` from the outer SELECT's FROM clause: tables inside
        // CTE definitions / earlier subqueries must not leak columns.
        let from_body: String = chars[from_start.min(chars.len())..].iter().collect();
        let mut columns = Vec::new();
        for item in split_top_level(&select_list, self.dialect) {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            if item == "*" {
                for table in referenced_from(&from_body, self.dialect, &known) {
                    columns.extend(table.columns.iter().cloned());
                }
                continue;
            }
            if let Some(prefix) = item.strip_suffix(".*") {
                let prefix = prefix.trim();
                let resolved = self
                    .catalog
                    .tables
                    .iter()
                    .chain(self.catalog.views.iter())
                    .chain(known.iter())
                    .find(|table| table.name.eq_ignore_ascii_case(prefix))
                    .or_else(|| {
                        alias_table(body, prefix, self.dialect)
                            .and_then(|name| {
                                known
                                    .iter()
                                    .find(|table| table.name.eq_ignore_ascii_case(&name))
                            })
                    });
                if let Some(table) = resolved {
                    columns.extend(table.columns.iter().cloned());
                }
                continue;
            }
            let (name, data_type) = select_item_name(item, self.dialect, &known);
            if let Some(name) = name {
                columns.push(ColumnInfo { name, data_type,
                primary_key: false,
            });
            }
        }
        columns
    }
}

fn cte_definitions(sql: &str, dialect: Dialect) -> Vec<CteDef> {
    let chars: Vec<char> = sql.chars().collect();
    let Some(with_position) = find_top_level_word_chars(&chars, "WITH", dialect, 0) else {
        return Vec::new();
    };
    let mut i = skip_space(&chars, with_position + 4, dialect);
    if let Some((word, end)) = read_word(&chars, i, dialect)
        && word.eq_ignore_ascii_case("RECURSIVE")
    {
        i = skip_space(&chars, end, dialect);
    }
    let mut defs = Vec::new();
    while let Some((name, end)) = read_word(&chars, i, dialect) {
        i = skip_space(&chars, end, dialect);
        let mut columns = Vec::new();
        if chars.get(i) == Some(&'(') {
            let Some(close) = matching_paren(&chars, i, dialect) else {
                break;
            };
            let list: String = chars[i + 1..close].iter().collect();
            columns = split_top_level(&list, dialect)
                .iter()
                .map(|column| unquote_identifier(column.trim()))
                .filter(|column| !column.is_empty())
                .collect();
            i = skip_space(&chars, close + 1, dialect);
        }
        let Some((word, end)) = read_word(&chars, i, dialect) else {
            break;
        };
        if !word.eq_ignore_ascii_case("AS") {
            break;
        }
        i = skip_space(&chars, end, dialect);
        if let Some((word, end)) = read_word(&chars, i, dialect) {
            if word.eq_ignore_ascii_case("NOT") {
                if let Some((word, end)) = read_word(&chars, end, dialect)
                    && word.eq_ignore_ascii_case("MATERIALIZED")
                {
                    i = skip_space(&chars, end, dialect);
                }
            } else if word.eq_ignore_ascii_case("MATERIALIZED") {
                i = skip_space(&chars, end, dialect);
            }
        }
        if chars.get(i) != Some(&'(') {
            break;
        }
        let Some(close) = matching_paren(&chars, i, dialect) else {
            break;
        };
        defs.push(CteDef {
            name,
            columns,
            body: chars[i + 1..close].iter().collect(),
        });
        i = skip_space(&chars, close + 1, dialect);
        if chars.get(i) == Some(&',') {
            i = skip_space(&chars, i + 1, dialect);
        } else {
            break;
        }
    }
    defs
}

/// `(alias, body)` for every `FROM (SELECT ...) alias` / `JOIN (...) alias`.

fn find_statement_end(chars: &[char], start: usize, dialect: Dialect) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < chars.len() {
        if let Some(next) = skip_quoted_or_comment(chars, i, dialect) {
            i = next;
            continue;
        }
        match chars[i] {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    chars.len()
}

/// Parses the parenthesized column list of a temporary table, table variable
/// or `CREATE TABLE` definition. Constraints are skipped.
pub(crate) fn temp_columns(list: &str, dialect: Dialect) -> Vec<ColumnInfo> {
    let mut columns = Vec::new();
    for segment in split_top_level(list, dialect) {
        let trimmed = segment.trim();
        if trimmed.is_empty() {
            continue;
        }
        let chars: Vec<char> = trimmed.chars().collect();
        let start = skip_space(&chars, 0, dialect);
        let end = word_end(&chars, start);
        let first: String = chars[start..end].iter().collect();
        if [
            "CONSTRAINT",
            "PRIMARY",
            "UNIQUE",
            "CHECK",
            "FOREIGN",
            "INDEX",
            "KEY",
            "PERIOD",
        ]
        .iter()
        .any(|keyword| first.eq_ignore_ascii_case(keyword))
        {
            continue;
        }
        let Some((name, name_end)) = read_word(&chars, start, dialect) else {
            continue;
        };
        let rest: String = chars[name_end..].iter().collect();
        let data_type = temp_column_type(&rest, dialect);
        if !name.is_empty() {
            columns.push(ColumnInfo::new(name, data_type));
        }
    }
    columns
}

fn temp_column_type(rest: &str, dialect: Dialect) -> String {
    let chars: Vec<char> = rest.chars().collect();
    let i = skip_space(&chars, 0, dialect);
    let Some((data_type, end)) = read_word(&chars, i, dialect) else {
        return String::new();
    };
    let mut result = data_type;
    let mut after = skip_space(&chars, end, dialect);
    if chars.get(after) == Some(&'(')
        && let Some(close) = matching_paren(&chars, after, dialect)
    {
        result.push_str(&chars[after..=close].iter().collect::<String>());
        after = skip_space(&chars, close + 1, dialect);
    }
    if let Some((next_word, next_end)) = read_word(&chars, after, dialect)
        && (next_word.eq_ignore_ascii_case("PRECISION")
            || next_word.eq_ignore_ascii_case("VARYING"))
    {
        result.push(' ');
        result.push_str(&next_word);
        let after_paren = skip_space(&chars, next_end, dialect);
        if chars.get(after_paren) == Some(&'(')
            && let Some(close) = matching_paren(&chars, after_paren, dialect)
        {
            result.push_str(&chars[after_paren..=close].iter().collect::<String>());
        }
    }
    result
}

fn referenced_from<'a>(
    body: &str,
    dialect: Dialect,
    known: &'a [TableInfo],
) -> Vec<&'a TableInfo> {
    referenced_table_names(body, dialect)
        .into_iter()
        .filter_map(|name| {
            known
                .iter()
                .find(|table| table.name.eq_ignore_ascii_case(&name))
        })
        .collect()
}

fn select_item_name(
    item: &str,
    dialect: Dialect,
    known: &[TableInfo],
) -> (Option<String>, String) {
    let item = item.trim();
    if item.is_empty() {
        return (None, String::new());
    }
    if dialect == Dialect::MsSql
        && let Some((expression, alias)) = split_tsql_assignment_alias(item)
    {
        let data_type = source_column_type(&expression, known)
            .unwrap_or_else(|| "expression".into());
        return (Some(alias), data_type);
    }
    if let Some((expression, alias)) = split_alias(item, dialect) {
        let alias = unquote_identifier(&alias);
        if !alias.is_empty() {
            let data_type = source_column_type(&expression, known).unwrap_or_else(|| "expression".into());
            return (Some(alias), data_type);
        }
    }
    let simple = unquote_identifier(item);
    if let Some(column) = known
        .iter()
        .flat_map(|table| table.columns.iter())
        .find(|column| column.name.eq_ignore_ascii_case(&simple))
    {
        return (Some(column.name.clone()), column.data_type.clone());
    }
    let last = simple.rsplit('.').next().unwrap_or(&simple).to_string();
    if !last.is_empty() && last.chars().all(is_word_char) {
        let data_type = source_column_type(item, known)
            .unwrap_or_else(|| "expression".into());
        (Some(last), data_type)
    } else {
        (None, String::new())
    }
}

/// T-SQL assignment-style alias in a SELECT list: `alias = expression`.
fn split_tsql_assignment_alias(item: &str) -> Option<(String, String)> {
    let chars: Vec<char> = item.chars().collect();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut index = 0usize;
    let mut equals_at = None;
    while index < chars.len() {
        let current = chars[index];
        if let Some(expected) = quote {
            if current == expected {
                if chars.get(index + 1) == Some(&expected) {
                    index += 2;
                    continue;
                }
                quote = None;
            }
            index += 1;
            continue;
        }
        match current {
            '\'' | '"' | '`' => quote = Some(current),
            '[' => quote = Some(']'),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '=' if depth == 0 => {
                equals_at = Some(index);
                break;
            }
            _ => {}
        }
        index += 1;
    }
    let at = equals_at?;
    let left: String = chars[..at].iter().collect();
    let right: String = chars[at + 1..].iter().collect();
    let alias = unquote_identifier(left.trim());
    if alias.is_empty()
        || left.trim().chars().any(char::is_whitespace)
        || !alias.chars().all(is_word_char)
        || is_reserved_alias(&alias)
        || right.trim().is_empty()
    {
        return None;
    }
    Some((right.trim().to_string(), alias))
}

fn source_column_type(expression: &str, known: &[TableInfo]) -> Option<String> {
    let expression = expression.trim();
    if expression.is_empty() || expression.ends_with('*') {
        return None;
    }
    let name = unquote_identifier(expression);
    let last = name.rsplit('.').next().unwrap_or(&name);
    known
        .iter()
        .flat_map(|table| table.columns.iter())
        .find(|column| column.name.eq_ignore_ascii_case(last))
        .map(|column| column.data_type.clone())
        .filter(|data_type| !data_type.is_empty())
}

/// Returns `(expression, alias)` for `expr AS alias` or `expr alias`.
fn split_alias(item: &str, dialect: Dialect) -> Option<(String, String)> {
    let chars: Vec<char> = item.chars().collect();
    let mut depth = 0usize;
    let mut quote = None;
    let mut as_at = None;
    let mut i = 0;
    while i < chars.len() {
        let current = chars[i];
        if let Some(expected) = quote {
            if current == expected {
                quote = None;
            }
            i += 1;
            continue;
        }
        match current {
            '\'' | '"' | '`' => quote = Some(current),
            '[' => quote = Some(']'),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 && is_word_start(current) => {
                let end = word_end(&chars, i);
                let word: String = chars[i..end].iter().collect();
                if word.eq_ignore_ascii_case("AS") {
                    as_at = Some((i, end));
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    if let Some((start, end)) = as_at {
        let expression: String = chars[..start].iter().collect();
        let alias: String = chars[end..].iter().collect();
        return Some((expression.trim().to_string(), alias.trim().to_string()));
    }
    // Implicit alias: `COUNT(*) total`, but not `users.id`.
    let last_end = chars.len();
    let mut last_start = last_end;
    while last_start > 0 && is_word_char(chars[last_start - 1]) {
        last_start -= 1;
    }
    if last_start == last_end || last_start == 0 || !chars[last_start - 1].is_whitespace() {
        return None;
    }
    let alias: String = chars[last_start..last_end].iter().collect();
    if is_reserved_alias(&alias) {
        return None;
    }
    let expression: String = chars[..last_start].iter().collect();
    if expression.trim().is_empty() {
        return None;
    }
    let _ = dialect;
    Some((expression.trim().to_string(), alias))
}

fn unquote_identifier(value: &str) -> String {
    let value = value.trim();
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let close = match first {
        '"' | '`' => first,
        '[' => ']',
        _ => return value.to_string(),
    };
    if !value.ends_with(close) || value.len() < 2 {
        return value.to_string();
    }
    let inner = &value[first.len_utf8()..value.len() - close.len_utf8()];
    inner.replace(close, &close.to_string())
}

fn is_reserved_alias(word: &str) -> bool {
    matches!(
        word.to_ascii_uppercase().as_str(),
        "AS" | "FROM"
            | "WHERE"
            | "JOIN"
            | "INNER"
            | "LEFT"
            | "RIGHT"
            | "FULL"
            | "CROSS"
            | "OUTER"
            | "ON"
            | "GROUP"
            | "ORDER"
            | "HAVING"
            | "LIMIT"
            | "OFFSET"
            | "UNION"
            | "EXCEPT"
            | "INTERSECT"
            | "SELECT"
            | "VALUES"
            | "SET"
            | "USING"
            | "AND"
            | "OR"
            | "NOT"
            | "NULL"
    )
}

fn split_top_level(text: &str, dialect: Dialect) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut items = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote = None;
    let mut i = 0;
    while i < chars.len() {
        let character = chars[i];
        if let Some(expected) = quote {
            current.push(character);
            if character == expected {
                quote = None;
            }
            i += 1;
            continue;
        }
        match character {
            '\'' | '"' | '`' => {
                quote = Some(character);
                current.push(character);
            }
            '[' => {
                quote = Some(']');
                current.push(character);
            }
            '(' => {
                depth += 1;
                current.push(character);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            ',' if depth == 0 => {
                items.push(std::mem::take(&mut current));
            }
            _ => current.push(character),
        }
        let _ = dialect;
        i += 1;
    }
    if !current.trim().is_empty() {
        items.push(current);
    }
    items
}

fn find_top_level_word_chars(
    chars: &[char],
    word: &str,
    dialect: Dialect,
    start: usize,
) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = start;
    while i < chars.len() {
        if let Some(next) = skip_quoted_or_comment(chars, i, dialect) {
            i = next;
            continue;
        }
        match chars[i] {
            '(' => {
                depth += 1;
                i += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            character if depth == 0 && is_word_start(character) => {
                let end = word_end(chars, i);
                let candidate: String = chars[i..end].iter().collect();
                if candidate.eq_ignore_ascii_case(word) {
                    return Some(i);
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    None
}

/// If `i` starts a quoted identifier / string or a comment, returns the index
/// after it.
fn skip_quoted_or_comment(chars: &[char], i: usize, dialect: Dialect) -> Option<usize> {
    let current = *chars.get(i)?;
    if current == '-' && chars.get(i + 1) == Some(&'-') {
        let mut j = i + 2;
        while j < chars.len() && chars[j] != '\n' {
            j += 1;
        }
        return Some(j);
    }
    if current == '/' && chars.get(i + 1) == Some(&'*') {
        let mut j = i + 2;
        while j + 1 < chars.len() {
            if chars[j] == '*' && chars[j + 1] == '/' {
                return Some(j + 2);
            }
            j += 1;
        }
        return Some(chars.len());
    }
    if current == '#' && dialect.is_mysql_family() {
        let mut j = i + 1;
        while j < chars.len() && chars[j] != '\n' {
            j += 1;
        }
        return Some(j);
    }
    let close = match current {
        '\'' | '"' | '`' => current,
        '[' => ']',
        _ => return None,
    };
    let mut j = i + 1;
    while j < chars.len() {
        if chars[j] == close {
            if chars.get(j + 1) == Some(&close) {
                j += 2;
                continue;
            }
            return Some(j + 1);
        }
        j += 1;
    }
    Some(chars.len())
}

fn skip_space(chars: &[char], mut i: usize, dialect: Dialect) -> usize {
    loop {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if let Some(next) = skip_quoted_or_comment(chars, i, dialect) {
            // Only whitespace-like comments advance; a quoted literal is a
            // token and must be returned to the caller.
            let is_comment = chars
                .get(i)
                .is_some_and(|character| *character == '-' || *character == '/' || *character == '#');
            if is_comment {
                i = next;
                continue;
            }
        }
        return i;
    }
}

fn read_word(chars: &[char], i: usize, dialect: Dialect) -> Option<(String, usize)> {
    let i = skip_space(chars, i, dialect);
    let first = *chars.get(i)?;
    let close = match first {
        '"' | '`' => Some(first),
        '[' => Some(']'),
        _ => None,
    };
    if let Some(close) = close {
        let mut value = String::new();
        let mut j = i + 1;
        while j < chars.len() {
            if chars[j] == close {
                if chars.get(j + 1) == Some(&close) {
                    value.push(close);
                    j += 2;
                    continue;
                }
                return Some((value, j + 1));
            }
            value.push(chars[j]);
            j += 1;
        }
        return None;
    }
    if !is_word_start(first) {
        return None;
    }
    let end = word_end(chars, i);
    Some((chars[i..end].iter().collect(), end))
}

fn matching_paren(chars: &[char], open: usize, dialect: Dialect) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < chars.len() {
        if let Some(next) = skip_quoted_or_comment(chars, i, dialect) {
            i = next;
            continue;
        }
        match chars[i] {
            '(' => {
                depth += 1;
                i += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn is_word_start(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '$' | '#' | '@')
}

fn word_end(chars: &[char], start: usize) -> usize {
    let mut end = start;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    end
}

fn referenced_table_names(sql: &str, dialect: Dialect) -> Vec<String> {
    let masked = crate::mask::mask_sql(sql, dialect);
    super::parse_tables(&masked)
        .into_iter()
        .map(|table| table.table)
        .collect()
}

fn alias_table(before: &str, alias: &str, dialect: Dialect) -> Option<String> {
    let masked = crate::mask::mask_sql(before, dialect);
    let tokens: Vec<&str> = masked
        .split(|c: char| {
            !(c.is_alphanumeric() || matches!(c, '_' | '.' | '#' | '@'))
        })
        .filter(|token| !token.is_empty())
        .collect();
    for (index, token) in tokens.iter().enumerate() {
        if token.eq_ignore_ascii_case("FROM") || token.eq_ignore_ascii_case("JOIN") {
            let table = tokens.get(index + 1)?;
            let table = table.rsplit('.').next().unwrap_or(table);
            let candidate = tokens.get(index + 2).copied();
            let candidate = if candidate.is_some_and(|word| word.eq_ignore_ascii_case("AS")) {
                tokens.get(index + 3).copied()
            } else {
                candidate
            };
            if candidate.is_some_and(|word| word.eq_ignore_ascii_case(alias)) {
                return Some(table.to_string());
            }
        }
    }
    None
}


fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#' | '@')
}
