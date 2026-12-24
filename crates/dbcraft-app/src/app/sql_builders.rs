//! SQL generation, snippet expansion and SQL Server Agent helpers.

use super::*;

pub(super) fn format_sql(sql: &str, keyword_case: SqlKeywordCase) -> String {
    let uppercase = match keyword_case {
        SqlKeywordCase::Upper => Some(true),
        SqlKeywordCase::Lower => Some(false),
        SqlKeywordCase::Preserve => None,
    };
    let options = sqlformat::FormatOptions {
        indent: sqlformat::Indent::Spaces(4),
        uppercase,
        dialect: sqlformat::Dialect::Generic,
        ..Default::default()
    };
    sqlformat::format(sql, &sqlformat::QueryParams::None, &options)
}

pub(super) fn sqlite_rowid_column(target: &str, table: &TableRef, columns: &[ColumnMeta]) -> Option<String> {
    let session = SqliteSession::open(target).ok()?;
    let qualified = quote_qualified_table(
        ConnectionKind::Sqlite,
        table.database.as_deref(),
        None,
        &table.name,
    );
    for candidate in ["rowid", "_rowid_", "oid"] {
        if columns
            .iter()
            .any(|column| column.name.eq_ignore_ascii_case(candidate))
        {
            continue;
        }
        if session
            .execute(&format!("SELECT {candidate} FROM {qualified} LIMIT 0"), 1)
            .is_ok()
        {
            return Some(candidate.to_string());
        }
    }
    None
}

#[cfg(test)]
pub(super) fn table_sql(
    kind: ConnectionKind,
    table: &TableRef,
    page: usize,
    page_size: usize,
    raw_filter: &str,
    filters: &[ColumnFilter],
    sort: &[SortSpec],
) -> (String, Vec<DbValue>) {
    table_sql_with_rowid(
        kind,
        table,
        page,
        page_size,
        raw_filter,
        filters,
        sort,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn table_sql_with_rowid(
    kind: ConnectionKind,
    table: &TableRef,
    page: usize,
    page_size: usize,
    raw_filter: &str,
    filters: &[ColumnFilter],
    sort: &[SortSpec],
    rowid: Option<&str>,
) -> (String, Vec<DbValue>) {
    let mut conditions = Vec::new();
    let mut params = Vec::new();

    if !raw_filter.trim().is_empty() {
        conditions.push(format!("({})", raw_filter.trim()));
    }
    for filter in filters {
        let column = quote_identifier_for(kind, &filter.column);
        if filter.op.needs_value() {
            if filter.value.trim().is_empty() && is_numeric_type(&filter.data_type) {
                continue;
            }
            let value = if filter.op == FilterOp::Contains {
                DbValue::Text(like_pattern(&filter.value))
            } else {
                parse_filter_value(&filter.value, &filter.data_type)
            };
            params.push(value);
        }
        conditions.push(filter.op.sql(&column));
    }

    let mut sql = match rowid {
        Some(column) => format!(
            "SELECT *, {column}\nFROM {}\n",
            quote_table_ref(kind, table)
        ),
        None => format!("SELECT *\nFROM {}\n", quote_table_ref(kind, table)),
    };
    if !conditions.is_empty() {
        sql.push_str("WHERE ");
        sql.push_str(&conditions.join(" AND "));
        sql.push('\n');
    }
    if !sort.is_empty() {
        sql.push_str("ORDER BY ");
        for (index, spec) in sort.iter().enumerate() {
            if index > 0 {
                sql.push_str(", ");
            }
            sql.push_str(&quote_identifier_for(kind, &spec.column));
            if spec.descending {
                sql.push_str(" DESC");
            }
        }
        sql.push('\n');
    }
    match kind {
        ConnectionKind::Mssql => {
            if sort.is_empty() {
                sql.push_str("ORDER BY (SELECT NULL)\n");
            }
            sql.push_str(&format!(
                "OFFSET {} ROWS\nFETCH NEXT {} ROWS ONLY;\n",
                page * page_size,
                page_size
            ));
        }
        _ => sql.push_str(&format!(
            "LIMIT {} OFFSET {};\n",
            page_size,
            page * page_size
        )),
    }
    (sql, params)
}

pub(super) fn parse_index_columns(input: &str) -> Vec<String> {
    input
        .split(',')
        .map(|column| {
            column
                .trim()
                .trim_matches(|character| matches!(character, '"' | '`' | '[' | ']'))
                .trim()
                .to_string()
        })
        .filter(|column| !column.is_empty())
        .collect()
}

#[cfg(test)]
pub(super) fn create_index_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    columns: &[String],
    unique: bool,
) -> Result<String, String> {
    create_index_sql_with_options(
        kind, database, schema, table, name, columns, unique, &[], None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_index_sql_with_options(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    columns: &[String],
    unique: bool,
    included: &[String],
    filter: Option<&str>,
) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("索引名不能为空".into());
    }
    if columns.is_empty() {
        return Err("至少需要一列".into());
    }
    let mut sql = format!(
        "CREATE {}INDEX {} ON {} ({})",
        if unique { "UNIQUE " } else { "" },
        quote_identifier_for(kind, name.trim()),
        quote_qualified_table(kind, database, schema, table),
        columns
            .iter()
            .map(|column| quote_identifier_for(kind, column))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if kind == ConnectionKind::Mssql {
        if !included.is_empty() {
            sql.push_str(" INCLUDE (");
            sql.push_str(
                &included
                    .iter()
                    .map(|column| quote_identifier_for(kind, column))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            sql.push(')');
        }
        if let Some(filter) = filter.map(str::trim).filter(|filter| !filter.is_empty()) {
            sql.push_str(" WHERE ");
            sql.push_str(filter);
        }
    }
    sql.push(';');
    Ok(sql)
}

pub(super) fn drop_index_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
) -> String {
    let index = quote_identifier_for(kind, name);
    match kind {
        ConnectionKind::Sqlite => format!("DROP INDEX IF EXISTS {index};"),
        ConnectionKind::Mysql => {
            format!(
                "DROP INDEX {index} ON {};",
                quote_qualified_table(kind, database, schema, table)
            )
        }
        ConnectionKind::Mssql => format!(
            "DROP INDEX IF EXISTS {index} ON {};",
            quote_qualified_table(kind, database, schema, table)
        ),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn add_column_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    data_type: &str,
    not_null: bool,
    default_value: &str,
) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("列名不能为空".into());
    }
    if data_type.trim().is_empty() {
        return Err("列类型不能为空".into());
    }
    let action = if kind == ConnectionKind::Mssql {
        "ADD"
    } else {
        "ADD COLUMN"
    };
    let mut sql = format!(
        "ALTER TABLE {} {action} {} {}",
        quote_qualified_table(kind, database, schema, table),
        quote_identifier_for(kind, name.trim()),
        data_type.trim()
    );
    if not_null {
        sql.push_str(" NOT NULL");
    }
    if !default_value.trim().is_empty() {
        sql.push_str(" DEFAULT ");
        sql.push_str(default_value.trim());
    }
    sql.push(';');
    Ok(sql)
}

/// Returns the snippet short name before the cursor, the selection to replace
/// and the text currently selected.
pub(super) fn snippet_word(editor: &EditorState) -> Option<(Selection, String, String)> {
    let selection = editor.selection();
    let text = editor.text();
    let line = text.split('\n').nth(selection.head.line)?;
    let chars: Vec<char> = line.chars().collect();
    let col = selection.head.col.min(chars.len());
    let mut start = col;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    if start == col {
        return None;
    }
    if start > 0 && chars[start - 1] == '.' {
        return None;
    }
    let word: String = chars[start..col].iter().collect();
    let selected = if selection.is_empty() {
        String::new()
    } else {
        editor.selected_text()
    };
    let replace = if selection.is_empty() {
        Selection::new(Pos::new(selection.head.line, start), selection.head)
    } else {
        selection
    };
    Some((replace, selected, word))
}

pub(super) fn snippet_dialect_matches_kind(dialect: SnippetDialect, kind: ConnectionKind) -> bool {
    match dialect {
        SnippetDialect::All => true,
        SnippetDialect::MsSql => kind == ConnectionKind::Mssql,
        SnippetDialect::MySql => kind == ConnectionKind::Mysql,
        SnippetDialect::Sqlite => kind == ConnectionKind::Sqlite,
    }
}

pub(super) fn snippet_dialect_matches(snippet_dialect: SnippetDialect, dialect: Dialect) -> bool {
    match snippet_dialect {
        SnippetDialect::All => true,
        SnippetDialect::MsSql => matches!(dialect, Dialect::MsSql),
        SnippetDialect::MySql => matches!(dialect, Dialect::MySql | Dialect::MariaDb),
        SnippetDialect::Sqlite => matches!(dialect, Dialect::Sqlite),
    }
}

pub(super) fn find_snippet_entry<'a>(
    custom: &'a [CustomSnippet],
    dialect: Dialect,
    name: &str,
) -> Option<(&'a str, Option<&'a str>)> {
    let mut matched_scope = false;
    for snippet in custom {
        if snippet.prefix.eq_ignore_ascii_case(name)
            && snippet_dialect_matches(snippet.dialect, dialect)
        {
            matched_scope = true;
            if snippet.enabled {
                return Some((snippet.sql.as_str(), Some(snippet.id.as_str())));
            }
        }
    }
    if matched_scope {
        return None;
    }
    dbcraft_sql::builtin_snippet(dialect, name).map(|body| (body, None))
}

#[cfg(test)]
pub(super) fn find_snippet<'a>(
    custom: &'a [CustomSnippet],
    dialect: Dialect,
    name: &str,
) -> Option<&'a str> {
    find_snippet_entry(custom, dialect, name).map(|(body, _)| body)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SnippetStop {
    pub(super) start: usize,
    pub(super) end: usize,
}

pub(super) struct ExpandedSnippet {
    pub(super) text: String,
    pub(super) stops: Vec<SnippetStop>,
    pub(super) selection: Option<(usize, usize)>,
}

/// Expands snippet markers and returns the expanded text, Tab stops (field
/// ranges / cursor offsets) and the `$SELECTIONSTART$..$SELECTIONEND$` range.
///
/// Supports the legacy `{{cursor}}` / `{{selection}}` markers and the
/// reference app's Redgate/CodeMirror style markers: `$CURSOR$`,
/// `$SELECTEDTEXT$`, `$SELECTIONSTART$`/`$SELECTIONEND$`, named literals
/// (`$table_name$`) and `${1:default}` fields.
pub(super) fn expand_snippet_full(body: &str, selected: &str) -> ExpandedSnippet {
    let mut cleaned = String::new();
    let mut stops = Vec::new();
    let mut selection_markers = Vec::new();
    let mut rest = body;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("{{selection}}") {
            cleaned.push_str(selected);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("{{cursor}}") {
            let at = cleaned.chars().count();
            stops.push(SnippetStop { start: at, end: at });
            rest = after;
        } else if let Some(after) = rest.strip_prefix("$SELECTEDTEXT$") {
            cleaned.push_str(selected);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("$CURSOR$") {
            let at = cleaned.chars().count();
            stops.push(SnippetStop { start: at, end: at });
            rest = after;
        } else if let Some(after) = rest
            .strip_prefix("$SELECTIONSTART$")
            .or_else(|| rest.strip_prefix("$SELECTIONEND$"))
        {
            selection_markers.push(cleaned.chars().count());
            rest = after;
        } else if let Some(after) = rest.strip_prefix("${") {
            if let Some(close) = after.find('}') {
                let inside = &after[..close];
                let default = inside
                    .split_once(':')
                    .map(|(_, value)| value)
                    .unwrap_or(inside);
                let start = cleaned.chars().count();
                cleaned.push_str(default);
                let end = cleaned.chars().count();
                stops.push(SnippetStop { start, end });
                rest = &after[close + 1..];
            } else {
                cleaned.push('$');
                rest = &rest[1..];
            }
        } else if rest.starts_with('$') {
            let bytes = rest.as_bytes();
            let mut index = 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            if index > 1 && bytes.get(index) == Some(&b'$') {
                let name = &rest[1..index];
                let start = cleaned.chars().count();
                cleaned.push_str(name);
                let end = cleaned.chars().count();
                stops.push(SnippetStop { start, end });
                rest = &rest[index + 1..];
            } else {
                cleaned.push('$');
                rest = &rest[1..];
            }
        } else {
            let character = rest.chars().next().unwrap();
            cleaned.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    let selection = if selection_markers.len() >= 2 {
        let first = selection_markers[0];
        let second = selection_markers[1];
        (first != second).then_some((first.min(second), first.max(second)))
    } else {
        None
    };
    ExpandedSnippet {
        text: cleaned,
        stops,
        selection,
    }
}

#[cfg(test)]
pub(super) fn expand_snippet(body: &str, selected: &str) -> (String, Vec<usize>) {
    let expanded = expand_snippet_full(body, selected);
    let starts = expanded.stops.iter().map(|stop| stop.start).collect();
    (expanded.text, starts)
}

pub(super) fn pos_to_char_index(text: &str, position: Pos) -> usize {
    let mut index = 0;
    for (line_number, line) in text.split('\n').enumerate() {
        if line_number == position.line {
            return index + position.col.min(line.chars().count());
        }
        index += line.chars().count() + 1;
    }
    index
}

pub(super) fn char_index_to_pos(text: &str, target: usize) -> Pos {
    let mut line = 0;
    let mut column = 0;
    for (index, character) in text.chars().enumerate() {
        if index >= target {
            return Pos::new(line, column);
        }
        if character == '\n' {
            line += 1;
            column = 0;
        } else {
            column += 1;
        }
    }
    Pos::new(line, column)
}

pub(super) fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

pub(super) struct SqliteRebuildPlan {
    pub(super) statements: Vec<String>,
    pub(super) copy_columns: Vec<String>,
    pub(super) temp_table: String,
}

/// Splits a SQLite `CREATE TABLE` into the body inside the outer parentheses
/// and any table options after it (`WITHOUT ROWID`, `STRICT`).
pub(super) fn sqlite_create_table_parts(sql: &str) -> Option<(String, String)> {
    let trimmed = sql.trim();
    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("CREATE VIRTUAL TABLE") {
        return None;
    }
    let open = find_unquoted_open_paren(trimmed)?;
    if upper[..open].contains(" AS SELECT") || upper[..open].contains(" AS WITH") {
        return None;
    }
    let mut depth = 0usize;
    let mut quote = None;
    let mut close = None;
    for (offset, character) in trimmed[open..].char_indices() {
        if let Some(expected) = quote {
            if character == expected {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' | '`' => quote = Some(character),
            '[' => quote = Some(']'),
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let body = trimmed[open + 1..close].trim().to_string();
    let suffix = trimmed[close + 1..]
        .trim()
        .trim_end_matches(';')
        .trim()
        .to_string();
    Some((body, suffix))
}

pub(super) fn find_unquoted_open_paren(sql: &str) -> Option<usize> {
    let mut quote = None;
    for (index, character) in sql.char_indices() {
        if let Some(expected) = quote {
            if character == expected {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' | '`' => quote = Some(character),
            '[' => quote = Some(']'),
            '(' => return Some(index),
            _ => {}
        }
    }
    None
}

/// Splits the column / constraint list on commas that are not inside a
/// parenthesis, a string literal or a quoted identifier.
pub(super) fn sqlite_definition_segments(body: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote = None;
    for character in body.chars() {
        if let Some(expected) = quote {
            current.push(character);
            if character == expected {
                quote = None;
            }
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
                segments.push(std::mem::take(&mut current).trim().to_string());
            }
            _ => current.push(character),
        }
    }
    if !current.trim().is_empty() {
        segments.push(current.trim().to_string());
    }
    segments
}

/// Returns the column name of one definition segment, or `None` for table
/// constraints, generated columns and anything else that cannot be copied by
/// a plain `INSERT ... SELECT`.
pub(super) fn sqlite_column_name(segment: &str) -> Option<String> {
    let trimmed = segment.trim_start();
    let upper = trimmed.to_ascii_uppercase();
    if ["CONSTRAINT ", "PRIMARY ", "UNIQUE ", "CHECK ", "FOREIGN "]
        .iter()
        .any(|keyword| upper.starts_with(keyword))
    {
        return None;
    }
    if upper.contains("GENERATED") || upper.contains(" AS ") {
        return None;
    }
    let first = trimmed.chars().next()?;
    if matches!(first, '"' | '\'' | '`' | '[') {
        let close = if first == '[' { ']' } else { first };
        let rest = &trimmed[first.len_utf8()..];
        let end = rest.find(close)?;
        Some(rest[..end].to_string())
    } else {
        trimmed
            .split_whitespace()
            .next()
            .map(|name| name.trim_end_matches('(').to_string())
    }
}

pub(super) fn sqlite_copy_columns(body: &str) -> Vec<String> {
    sqlite_definition_segments(body)
        .iter()
        .filter_map(|segment| sqlite_column_name(segment))
        .collect()
}

pub(super) fn sqlite_rebuild_preview(table: &str, body: &str, suffix: &str) -> Result<String, String> {
    let columns = sqlite_copy_columns(body);
    if body.trim().is_empty() {
        return Err("列定义不能为空".into());
    }
    if columns.is_empty() {
        return Err("新表没有可识别的列".into());
    }
    let temp = format!("__dbcraft_rebuild_{table}");
    let mut create = format!("CREATE TABLE {} ({})", quote_identifier(&temp), body.trim());
    if !suffix.is_empty() {
        create.push(' ');
        create.push_str(suffix.trim());
    }
    let list = columns
        .iter()
        .map(|column| quote_identifier(column))
        .collect::<Vec<_>>()
        .join(", ");
    Ok([
        create,
        format!(
            "INSERT INTO {} ({list}) SELECT {list} FROM {};",
            quote_identifier(&temp),
            quote_identifier(table)
        ),
        format!("DROP TABLE {};", quote_identifier(table)),
        format!(
            "ALTER TABLE {} RENAME TO {};",
            quote_identifier(&temp),
            quote_identifier(table)
        ),
        "-- 索引与触发器按原定义重建".to_string(),
    ]
    .join("\n"))
}

/// Builds the statements for SQLite's recommended table-rebuild sequence:
/// create a new table, copy the shared columns, drop the old table, rename the
/// new one, then recreate its indexes and triggers.
pub(super) fn sqlite_rebuild_plan(
    session: &dyn Session,
    table: &str,
    body: &str,
    suffix: &str,
) -> Result<SqliteRebuildPlan, String> {
    let new_columns = sqlite_copy_columns(body);
    if new_columns.is_empty() {
        return Err("新表没有可识别的列".into());
    }
    let source = session
        .query_params(
            "SELECT name FROM pragma_table_info(?1)",
            &[DbValue::Text(table.to_string())],
            10_000,
        )
        .map_err(|error| error.to_string())?;
    let source: Vec<String> = source
        .rows
        .iter()
        .filter_map(|row| match row.first() {
            Some(DbValue::Text(name)) => Some(name.clone()),
            _ => None,
        })
        .collect();
    if source.is_empty() {
        return Err("无法读取原表列信息".into());
    }
    let copy_columns: Vec<String> = new_columns
        .into_iter()
        .filter(|column| {
            source
                .iter()
                .any(|source| source.eq_ignore_ascii_case(column))
        })
        .collect();
    if copy_columns.is_empty() {
        return Err("新旧表没有同名可复制的列，重建会丢失数据".into());
    }

    let mut temp_table = format!("__dbcraft_rebuild_{table}");
    let mut attempt = 0;
    while !session
        .query_params(
            "SELECT 1 FROM sqlite_schema WHERE name = ?1",
            &[DbValue::Text(temp_table.clone())],
            1,
        )
        .map_err(|error| error.to_string())?
        .rows
        .is_empty()
    {
        attempt += 1;
        temp_table = format!("__dbcraft_rebuild_{table}_{attempt}");
    }

    let mut create = format!(
        "CREATE TABLE {} ({}) ",
        quote_identifier(&temp_table),
        body.trim()
    );
    create = create.trim_end().to_string();
    if !suffix.is_empty() {
        create.push(' ');
        create.push_str(suffix.trim());
    }
    let mut statements = vec![create];
    let list = copy_columns
        .iter()
        .map(|column| quote_identifier(column))
        .collect::<Vec<_>>()
        .join(", ");
    statements.push(format!(
        "INSERT INTO {} ({list}) SELECT {list} FROM {}",
        quote_identifier(&temp_table),
        quote_identifier(table)
    ));
    statements.push(format!("DROP TABLE {}", quote_identifier(table)));
    statements.push(format!(
        "ALTER TABLE {} RENAME TO {}",
        quote_identifier(&temp_table),
        quote_identifier(table)
    ));

    let dependents = session
        .query_params(
            "SELECT sql FROM sqlite_schema \
             WHERE type IN ('index','trigger') AND tbl_name = ?1 AND sql IS NOT NULL \
             ORDER BY type, name",
            &[DbValue::Text(table.to_string())],
            10_000,
        )
        .map_err(|error| error.to_string())?;
    for row in dependents.rows {
        if let Some(DbValue::Text(sql)) = row.first() {
            let sql = sql.trim().trim_end_matches(';').trim();
            if !sql.is_empty() {
                statements.push(sql.to_string());
            }
        }
    }

    Ok(SqliteRebuildPlan {
        statements,
        copy_columns,
        temp_table,
    })
}

pub(super) fn rename_table_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    new_name: &str,
) -> Result<String, String> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err("新表名不能为空".into());
    }
    if new_name.eq_ignore_ascii_case(table) {
        return Err("新表名与原名称相同".into());
    }
    Ok(match kind {
        ConnectionKind::Sqlite => format!(
            "ALTER TABLE {} RENAME TO {};",
            quote_qualified_table(kind, database, schema, table),
            quote_identifier_for(kind, new_name)
        ),
        ConnectionKind::Mysql => format!(
            "RENAME TABLE {} TO {};",
            quote_qualified_table(kind, database, schema, table),
            quote_qualified_table(kind, database, schema, new_name)
        ),
        ConnectionKind::Mssql => {
            let object = quote_qualified_table(kind, None, schema, table);
            format!(
                "EXEC sp_rename N{}, N{}, N'OBJECT';",
                sql_string_literal(&object),
                sql_string_literal(new_name)
            )
        }
    })
}

pub(super) fn truncate_table_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
) -> String {
    match kind {
        ConnectionKind::Sqlite => format!(
            "DELETE FROM {};",
            quote_qualified_table(kind, database, schema, table)
        ),
        ConnectionKind::Mysql | ConnectionKind::Mssql => format!(
            "TRUNCATE TABLE {};",
            quote_qualified_table(kind, database, schema, table)
        ),
    }
}

pub(super) fn rename_column_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    column: &str,
    new_name: &str,
) -> Result<String, String> {
    if new_name.trim().is_empty() {
        return Err("新列名不能为空".into());
    }
    Ok(match kind {
        ConnectionKind::Sqlite | ConnectionKind::Mysql => format!(
            "ALTER TABLE {} RENAME COLUMN {} TO {};",
            quote_qualified_table(kind, database, schema, table),
            quote_identifier_for(kind, column),
            quote_identifier_for(kind, new_name.trim())
        ),
        ConnectionKind::Mssql => {
            let object = format!(
                "{}.{}",
                quote_qualified_table(kind, None, schema, table),
                quote_identifier_for(kind, column)
            );
            format!(
                "EXEC sp_rename N{}, N{}, N'COLUMN';",
                sql_string_literal(&object),
                sql_string_literal(new_name.trim())
            )
        }
    })
}

pub(super) fn modify_column_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    column: &ColumnMeta,
    new_type: &str,
) -> Result<String, String> {
    if new_type.trim().is_empty() {
        return Err("列类型不能为空".into());
    }
    let qualified = quote_qualified_table(kind, database, schema, table);
    let name = quote_identifier_for(kind, &column.name);
    match kind {
        ConnectionKind::Sqlite => {
            Err("SQLite 不支持修改列类型，请使用「编辑表结构」中的「重建表…」".into())
        }
        ConnectionKind::Mysql => {
            let mut sql = format!(
                "ALTER TABLE {qualified} MODIFY COLUMN {name} {}",
                new_type.trim()
            );
            sql.push_str(if column.not_null {
                " NOT NULL"
            } else {
                " NULL"
            });
            if let Some(default) = &column.default_value {
                sql.push_str(&format!(" DEFAULT {default}"));
            }
            if column.auto_increment {
                sql.push_str(" AUTO_INCREMENT");
            }
            sql.push(';');
            Ok(sql)
        }
        ConnectionKind::Mssql => {
            let mut sql = format!(
                "ALTER TABLE {qualified} ALTER COLUMN {name} {}",
                new_type.trim()
            );
            sql.push_str(if column.not_null {
                " NOT NULL"
            } else {
                " NULL"
            });
            sql.push(';');
            Ok(sql)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn column_attr_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    column: &ColumnMeta,
    new_default: &str,
    new_comment: &str,
    position: &str,
) -> Result<Vec<String>, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 不支持直接修改列属性，请使用「编辑表结构」中的「重建表…」".into());
    }
    let old_default = column.default_value.as_deref().unwrap_or("").trim();
    let new_default = new_default.trim();
    let old_comment = column.comment.as_deref().unwrap_or("").trim();
    let new_comment = new_comment.trim();
    let default_changed = old_default != new_default;
    let comment_changed = old_comment != new_comment;
    let move_changed = kind == ConnectionKind::Mysql && !position.trim().is_empty();
    if !default_changed && !comment_changed && !move_changed {
        return Err("没有需要修改的列属性".into());
    }
    let qualified = quote_qualified_table(kind, database, schema, table);
    let column_name = quote_identifier_for(kind, &column.name);
    match kind {
        ConnectionKind::Mysql => {
            let mut sql = format!(
                "ALTER TABLE {qualified} MODIFY COLUMN {column_name} {}",
                column.data_type
            );
            sql.push_str(if column.not_null {
                " NOT NULL"
            } else {
                " NULL"
            });
            if !new_default.is_empty() {
                sql.push_str(&format!(" DEFAULT {new_default}"));
            }
            if column.auto_increment {
                sql.push_str(" AUTO_INCREMENT");
            }
            if !new_comment.is_empty() || column.comment.is_some() {
                sql.push_str(&format!(" COMMENT {}", sql_string_literal(new_comment)));
            }
            if move_changed {
                let position = position.trim();
                if position == "__first__" {
                    sql.push_str(" FIRST");
                } else {
                    sql.push_str(&format!(
                        " AFTER {}",
                        quote_identifier_for(kind, position)
                    ));
                }
            }
            sql.push(';');
            Ok(vec![sql])
        }
        ConnectionKind::Mssql => {
            let schema_name = schema.filter(|value| !value.is_empty()).unwrap_or("dbo");
            let object = format!(
                "{}.{}",
                quote_identifier_for(kind, schema_name),
                quote_identifier_for(kind, table)
            );
            let object_literal = sql_string_literal(&object);
            let column_literal = sql_string_literal(&column.name);
            let mut statements = Vec::new();
            if default_changed {
                let drop_prefix = sql_string_literal(&format!(
                    "ALTER TABLE {qualified} DROP CONSTRAINT "
                ));
                statements.push(format!(
                    "DECLARE @dbcraft_default sysname, @dbcraft_sql nvarchar(max); \
                     SELECT @dbcraft_default = dc.name FROM sys.default_constraints dc \
                     JOIN sys.columns c \
                       ON c.object_id = dc.parent_object_id AND c.column_id = dc.parent_column_id \
                     WHERE dc.parent_object_id = OBJECT_ID(N{object_literal}) \
                       AND c.name = N{column_literal}; \
                     IF @dbcraft_default IS NOT NULL BEGIN \
                       SET @dbcraft_sql = {drop_prefix} + QUOTENAME(@dbcraft_default); \
                       EXEC(@dbcraft_sql); \
                     END;"
                ));
                if !new_default.is_empty() {
                    statements.push(format!(
                        "ALTER TABLE {qualified} ADD DEFAULT {new_default} FOR {column_name};"
                    ));
                }
            }
            if comment_changed {
                let check = format!(
                    "SELECT 1 FROM sys.extended_properties \
                     WHERE major_id = OBJECT_ID(N{object_literal}) \
                       AND minor_id = COLUMNPROPERTY(OBJECT_ID(N{object_literal}), \
                                                     N{column_literal}, 'ColumnId') \
                       AND name = N'MS_Description'"
                );
                let level0 = format!(
                    "@level0type=N'SCHEMA', @level0name=N{}",
                    sql_string_literal(schema_name)
                );
                let level1 = format!(
                    "@level1type=N'TABLE', @level1name=N{}",
                    sql_string_literal(table)
                );
                let level2 = format!(
                    "@level2type=N'COLUMN', @level2name=N{column_literal}"
                );
                if new_comment.is_empty() {
                    statements.push(format!(
                        "IF EXISTS ({check}) EXEC sp_dropextendedproperty \
                         @name=N'MS_Description', {level0}, {level1}, {level2};"
                    ));
                } else {
                    let value = format!(
                        "@name=N'MS_Description', @value=N{}, {level0}, {level1}, {level2}",
                        sql_string_literal(new_comment)
                    );
                    statements.push(format!(
                        "IF EXISTS ({check}) EXEC sp_updateextendedproperty {value}; \
                         ELSE EXEC sp_addextendedproperty {value};"
                    ));
                }
            }
            Ok(statements)
        }
        ConnectionKind::Sqlite => unreachable!(),
    }
}

pub(super) struct ForeignKeySpec<'a> {
    pub(super) name: &'a str,
    pub(super) columns: &'a [String],
    pub(super) referenced_table: &'a str,
    pub(super) referenced_columns: &'a [String],
    pub(super) on_delete: &'a str,
    pub(super) on_update: &'a str,
}

pub(super) fn add_foreign_key_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    spec: &ForeignKeySpec<'_>,
) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 需要重建表才能添加外键，请使用「编辑表结构」中的「重建表…」".into());
    }
    if spec.name.trim().is_empty() {
        return Err("外键名不能为空".into());
    }
    if spec.columns.is_empty() || spec.referenced_columns.is_empty() {
        return Err("本地列和引用列都不能为空".into());
    }
    if spec.referenced_table.trim().is_empty() {
        return Err("引用表不能为空".into());
    }
    let referenced = quote_reference(kind, database, schema, spec.referenced_table.trim())?;
    let mut sql = format!(
        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {referenced} ({})",
        quote_qualified_table(kind, database, schema, table),
        quote_identifier_for(kind, spec.name.trim()),
        spec.columns
            .iter()
            .map(|column| quote_identifier_for(kind, column))
            .collect::<Vec<_>>()
            .join(", "),
        spec.referenced_columns
            .iter()
            .map(|column| quote_identifier_for(kind, column))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for (clause, action) in [("DELETE", spec.on_delete), ("UPDATE", spec.on_update)] {
        let action = action.trim().to_ascii_uppercase();
        if action.is_empty() || action == "NO ACTION" {
            continue;
        }
        sql.push_str(&format!(" ON {clause} {action}"));
    }
    sql.push(';');
    Ok(sql)
}

pub(super) fn quote_reference(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    reference: &str,
) -> Result<String, String> {
    let parts: Vec<&str> = reference
        .split('.')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    match parts.as_slice() {
        [table] => Ok(quote_qualified_table(kind, database, schema, table)),
        [reference_schema, table] if kind == ConnectionKind::Mssql => Ok(
            quote_qualified_table(kind, database, Some(reference_schema), table),
        ),
        [reference_schema, table] => Ok(format!(
            "{}.{}",
            quote_identifier_for(kind, reference_schema),
            quote_identifier_for(kind, table)
        )),
        _ => Err("引用表应写成 table 或 schema.table".into()),
    }
}

pub(super) fn trigger_timings(kind: ConnectionKind) -> &'static [&'static str] {
    match kind {
        ConnectionKind::Sqlite => &["BEFORE", "AFTER", "INSTEAD OF"],
        ConnectionKind::Mysql => &["BEFORE", "AFTER"],
        ConnectionKind::Mssql => &["AFTER", "INSTEAD OF"],
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_trigger_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    timing: &str,
    event: &str,
    body: &str,
) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("触发器名不能为空".into());
    }
    let timing = timing.trim().to_ascii_uppercase();
    if !trigger_timings(kind).contains(&timing.as_str()) {
        return Err(format!("{} 不支持 {timing} 触发器", kind.label()));
    }
    let event = event.trim().to_ascii_uppercase();
    if !matches!(event.as_str(), "INSERT" | "UPDATE" | "DELETE") {
        return Err(format!("不支持的事件：{event}"));
    }
    let body = body.trim();
    if body.is_empty() {
        return Err("触发器体不能为空".into());
    }
    let target = if kind == ConnectionKind::Mssql {
        quote_qualified_table(kind, None, schema, table)
    } else {
        quote_qualified_table(kind, database, schema, table)
    };
    match kind {
        ConnectionKind::Sqlite => {
            let body = if body.ends_with(';') {
                body.to_string()
            } else {
                format!("{body};")
            };
            Ok(format!(
                "CREATE TRIGGER {} {timing} {event} ON {target}\nBEGIN\n{body}\nEND;",
                quote_identifier_for(kind, name.trim())
            ))
        }
        ConnectionKind::Mysql => Ok(format!(
            "CREATE TRIGGER {} {timing} {event} ON {target} FOR EACH ROW\n{body}",
            quote_qualified_table(kind, database, None, name.trim())
        )),
        ConnectionKind::Mssql => Ok(format!(
            "CREATE TRIGGER {} ON {target} {timing} {event} AS\nBEGIN\n{body}\nEND;",
            quote_qualified_table(kind, None, schema, name.trim())
        )),
    }
}

/// Full MSSQL table script for「查看 SQL」: CREATE TABLE plus non-primary
/// indexes (including included columns / filters), foreign keys and trigger
/// definitions fetched with `OBJECT_DEFINITION`.
pub(super) fn mssql_table_view_ddl(table: &TableMeta, trigger_ddls: &[String]) -> String {
    let mut sql = mssql_create_table_ddl(table);
    for index in table.indexes.iter().filter(|index| !index.primary) {
        sql.push_str("\n\n");
        sql.push_str(&crate::features::db_export::mssql_index_ddl(table, index));
    }
    for foreign_key in &table.foreign_keys {
        sql.push_str("\n\n");
        sql.push_str(&crate::features::db_export::mssql_foreign_key_ddl(table, foreign_key));
    }
    for statement in dbcraft_schema::mssql_extended_property_ddl(table) {
        sql.push_str("\n\n");
        sql.push_str(&statement);
    }
    for ddl in trigger_ddls {
        let ddl = ddl.trim();
        if ddl.is_empty() {
            continue;
        }
        sql.push_str("\n\n");
        sql.push_str(ddl);
        if !ddl.ends_with(';') {
            sql.push(';');
        }
    }
    sql
}

pub(super) fn routine_call_sql(kind: ConnectionKind, routine: &RoutineRef) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 不支持存储过程或函数".into());
    }
    let qualified = quote_qualified_table(
        kind,
        routine.database.as_deref(),
        routine.schema.as_deref(),
        &routine.name,
    );
    Ok(match (kind, routine.kind) {
        (ConnectionKind::Mysql, RoutineKind::Procedure) => {
            format!("CALL {qualified}(/* 参数 */);")
        }
        (ConnectionKind::Mssql, RoutineKind::Procedure) => {
            format!("EXEC {qualified} /* 参数 */;")
        }
        (_, RoutineKind::Function) => {
            format!("SELECT {qualified}(/* 参数 */) AS result;")
        }
        (ConnectionKind::Sqlite, RoutineKind::Procedure) => unreachable!(),
    })
}

/// Builds the SQL preview for renaming a routine. MSSQL uses `sp_rename`;
/// MySQL has no rename statement, so the original `SHOW CREATE` definition is
/// re-targeted to the new name and executed before dropping the old routine.
pub(super) fn rename_routine_sql(
    kind: ConnectionKind,
    routine: &RoutineRef,
    new_name: &str,
    mysql_definition: Option<&str>,
) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 不支持存储过程或函数".into());
    }
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err("新名称不能为空".into());
    }
    if new_name.eq_ignore_ascii_case(&routine.name) {
        return Err("新名称与原名称相同".into());
    }
    match kind {
        ConnectionKind::Mysql => {
            let definition = mysql_definition
                .ok_or_else(|| "缺少例程定义，无法生成重命名 SQL".to_string())?;
            let renamed = rename_mysql_routine_definition(definition, routine.kind, new_name)?;
            let drop = drop_routine_sql(kind, routine)?;
            Ok(format!("{renamed};\n{drop}"))
        }
        ConnectionKind::Mssql => {
            let object =
                quote_qualified_table(kind, None, routine.schema.as_deref(), &routine.name);
            Ok(format!(
                "EXEC sp_rename N{}, N{}, N'OBJECT';",
                sql_string_literal(&object),
                sql_string_literal(new_name)
            ))
        }
        ConnectionKind::Sqlite => unreachable!(),
    }
}

/// Rewrites the routine identifier in a MySQL `SHOW CREATE` definition.
pub(super) fn rename_mysql_routine_definition(
    definition: &str,
    kind: RoutineKind,
    new_name: &str,
) -> Result<String, String> {
    let source = definition.trim_end().trim_end_matches(';').trim_end();
    let keyword = kind.sql_keyword();
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut keyword_end = None;
    while index < bytes.len() {
        match bytes[index] {
            b'`' | b'\'' | b'"' => {
                let quote = bytes[index];
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == quote {
                        if index + 1 < bytes.len() && bytes[index + 1] == quote {
                            index += 2;
                            continue;
                        }
                        index += 1;
                        break;
                    }
                    index += 1;
                }
            }
            _ => {
                let rest = &bytes[index..];
                let keyword_bytes = keyword.as_bytes();
                if rest.len() >= keyword_bytes.len()
                    && rest[..keyword_bytes.len()].eq_ignore_ascii_case(keyword_bytes)
                    && (index == 0 || !is_mysql_word_byte(bytes[index - 1]))
                    && (index + keyword_bytes.len() == bytes.len()
                        || !is_mysql_word_byte(bytes[index + keyword_bytes.len()]))
                {
                    keyword_end = Some(index + keyword_bytes.len());
                    break;
                }
                index += 1;
            }
        }
    }
    let mut pos = keyword_end
        .ok_or_else(|| format!("定义中找不到 {} 关键字", kind.label()))?;
    let mut token = parse_mysql_identifier(source, pos)
        .ok_or_else(|| "定义中找不到例程名称".to_string())?;
    pos = token.1;
    loop {
        let next = skip_ascii_whitespace(bytes, pos);
        if next < bytes.len() && bytes[next] == b'.' {
            let after_dot = skip_ascii_whitespace(bytes, next + 1);
            let Some(next_token) = parse_mysql_identifier(source, after_dot) else {
                break;
            };
            token = next_token;
            pos = token.1;
        } else {
            break;
        }
    }
    let escaped = new_name.replace('`', "``");
    Ok(format!(
        "{}`{}`{}",
        &source[..token.0],
        escaped,
        &source[token.1..]
    ))
}

pub(super) fn is_mysql_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

pub(super) fn skip_ascii_whitespace(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

/// Returns the byte range of one (possibly backtick-quoted) identifier.
pub(super) fn parse_mysql_identifier(source: &str, start: usize) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let start = skip_ascii_whitespace(bytes, start);
    if start >= bytes.len() {
        return None;
    }
    if bytes[start] == b'`' {
        let mut pos = start + 1;
        while pos < bytes.len() {
            if bytes[pos] == b'`' {
                if pos + 1 < bytes.len() && bytes[pos + 1] == b'`' {
                    pos += 2;
                    continue;
                }
                return Some((start, pos + 1));
            }
            pos += 1;
        }
        None
    } else {
        let mut pos = start;
        while pos < bytes.len() && is_mysql_word_byte(bytes[pos]) {
            pos += 1;
        }
        (pos > start).then_some((start, pos))
    }
}

pub(super) fn drop_routine_sql(kind: ConnectionKind, routine: &RoutineRef) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 不支持存储过程或函数".into());
    }
    let qualified = quote_qualified_table(
        kind,
        routine.database.as_deref(),
        routine.schema.as_deref(),
        &routine.name,
    );
    Ok(format!(
        "DROP {} IF EXISTS {qualified};",
        routine.kind.sql_keyword()
    ))
}

pub(super) fn create_view_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    name: &str,
    query: &str,
) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("视图名不能为空".into());
    }
    let query = query.trim().trim_end_matches(';').trim();
    if query.is_empty() {
        return Err("视图定义不能为空".into());
    }
    Ok(format!(
        "CREATE VIEW {} AS\n{query};",
        quote_qualified_table(
            kind,
            if kind == ConnectionKind::Mssql {
                None
            } else {
                database
            },
            if kind == ConnectionKind::Mssql {
                schema
            } else {
                None
            },
            name.trim()
        )
    ))
}

pub(super) fn update_view_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    name: &str,
    query: &str,
) -> Result<String, String> {
    let query = query.trim().trim_end_matches(';').trim();
    if query.is_empty() {
        return Err("视图定义不能为空".into());
    }
    let qualified = quote_qualified_table(kind, database, schema, name);
    Ok(match kind {
        ConnectionKind::Sqlite => format!(
            "DROP VIEW IF EXISTS {qualified};\nCREATE VIEW {qualified} AS\n{query};"
        ),
        ConnectionKind::Mysql => {
            format!("CREATE OR REPLACE VIEW {qualified} AS\n{query};")
        }
        ConnectionKind::Mssql => {
            let target = quote_qualified_table(kind, None, schema, name);
            format!("CREATE OR ALTER VIEW {target} AS\n{query};")
        }
    })
}

/// Drops the `CREATE ... VIEW ... AS` prefix so the user can edit the query
/// body. The first top-level `AS` is used, so aliases and string literals in
/// the body are left alone.
pub(super) fn view_select_body(definition: &str) -> Option<String> {
    let chars: Vec<char> = definition.chars().collect();
    let mut index = 0;
    let mut depth = 0usize;
    let mut quote = None;
    while index < chars.len() {
        let current = chars[index];
        if let Some(close) = quote {
            if current == close {
                if chars.get(index + 1) == Some(&close) {
                    index += 2;
                    continue;
                }
                quote = None;
            }
            index += 1;
            continue;
        }
        match current {
            '\'' | '"' | '`' => {
                quote = Some(current);
                index += 1;
            }
            '[' => {
                quote = Some(']');
                index += 1;
            }
            '(' => {
                depth += 1;
                index += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            'a' | 'A'
                if depth == 0
                    && chars
                        .get(index + 1)
                        .is_some_and(|next| matches!(next, 's' | 'S'))
                    && (index == 0 || !is_identifier_char(chars[index - 1]))
                    && chars
                        .get(index + 2)
                        .is_none_or(|next| !is_identifier_char(*next)) =>
            {
                let byte = definition
                    .char_indices()
                    .nth(index + 2)
                    .map(|(byte, _)| byte)
                    .unwrap_or(definition.len());
                let body = definition[byte..].trim().trim_end_matches(';').trim();
                return (!body.is_empty()).then(|| body.to_string());
            }
            _ => index += 1,
        }
    }
    None
}

pub(super) fn is_identifier_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

pub(super) fn add_check_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    expression: &str,
) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 需要重建表才能添加 CHECK 约束，请使用「编辑表结构」中的「重建表…」".into());
    }
    if name.trim().is_empty() {
        return Err("约束名不能为空".into());
    }
    if expression.trim().is_empty() {
        return Err("CHECK 表达式不能为空".into());
    }
    Ok(format!(
        "ALTER TABLE {} ADD CONSTRAINT {} CHECK ({});",
        quote_qualified_table(kind, database, schema, table),
        quote_identifier_for(kind, name.trim()),
        expression.trim()
    ))
}

pub(super) fn drop_check_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
) -> Result<String, String> {
    let table = quote_qualified_table(kind, database, schema, table);
    let name = quote_identifier_for(kind, name);
    match kind {
        ConnectionKind::Sqlite => {
            Err("SQLite 需要重建表才能删除 CHECK 约束，请使用「编辑表结构」中的「重建表…」".into())
        }
        ConnectionKind::Mysql => Ok(format!("ALTER TABLE {table} DROP CHECK {name};")),
        ConnectionKind::Mssql => Ok(format!("ALTER TABLE {table} DROP CONSTRAINT {name};")),
    }
}

pub(super) fn drop_trigger_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    trigger: &str,
) -> String {
    match kind {
        ConnectionKind::Sqlite => {
            format!("DROP TRIGGER {};", quote_identifier_for(kind, trigger))
        }
        ConnectionKind::Mysql => format!(
            "DROP TRIGGER {};",
            quote_qualified_table(kind, database, None, trigger)
        ),
        ConnectionKind::Mssql => format!(
            "DROP TRIGGER {};",
            quote_qualified_table(kind, None, schema, trigger)
        ),
    }
}

pub(super) fn drop_foreign_key_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
) -> Result<String, String> {
    let table = quote_qualified_table(kind, database, schema, table);
    let name = quote_identifier_for(kind, name);
    match kind {
        ConnectionKind::Sqlite => {
            Err("SQLite 需要重建表才能删除外键，请使用「编辑表结构」中的「重建表…」".into())
        }
        ConnectionKind::Mysql => Ok(format!("ALTER TABLE {table} DROP FOREIGN KEY {name};")),
        ConnectionKind::Mssql => Ok(format!("ALTER TABLE {table} DROP CONSTRAINT {name};")),
    }
}

pub(super) fn table_comment_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    comment: &str,
) -> Result<String, String> {
    match kind {
        ConnectionKind::Sqlite => Err("SQLite 不支持表注释".into()),
        ConnectionKind::Mysql => Ok(format!(
            "ALTER TABLE {} COMMENT = {};",
            quote_qualified_table(kind, database, schema, table),
            sql_string_literal(comment)
        )),
        ConnectionKind::Mssql => {
            let schema = schema.filter(|schema| !schema.is_empty()).unwrap_or("dbo");
            let object = format!(
                "{}.{}",
                quote_identifier_for(kind, schema),
                quote_identifier_for(kind, table)
            );
            let check = format!(
                "SELECT 1 FROM sys.extended_properties \
                 WHERE major_id = OBJECT_ID(N{}) AND minor_id = 0 AND name = N'MS_Description'",
                sql_string_literal(&object)
            );
            let level0 = format!(
                "@level0type=N'SCHEMA', @level0name=N{}",
                sql_string_literal(schema)
            );
            if comment.trim().is_empty() {
                Ok(format!(
                    "IF EXISTS ({check}) EXEC sp_dropextendedproperty \
                     @name=N'MS_Description', {level0}, \
                     @level1type=N'TABLE', @level1name=N{};",
                    sql_string_literal(table)
                ))
            } else {
                let value = format!(
                    "@name=N'MS_Description', @value=N{}, {level0}, \
                     @level1type=N'TABLE', @level1name=N{}",
                    sql_string_literal(comment),
                    sql_string_literal(table)
                );
                Ok(format!(
                    "IF EXISTS ({check}) EXEC sp_updateextendedproperty {value}; \
                     ELSE EXEC sp_addextendedproperty {value};"
                ))
            }
        }
    }
}

pub(super) fn sql_string_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

pub(super) fn drop_column_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    column: &str,
) -> String {
    format!(
        "ALTER TABLE {} DROP COLUMN {};",
        quote_qualified_table(kind, database, schema, table),
        quote_identifier_for(kind, column)
    )
}

pub(super) fn create_table_default_type(kind: ConnectionKind) -> &'static str {
    match kind {
        ConnectionKind::Sqlite => "TEXT",
        ConnectionKind::Mysql => "VARCHAR(255)",
        ConnectionKind::Mssql => "NVARCHAR(255)",
    }
}

pub(super) const SQLITE_DATA_TYPES: &[&str] = &[
    "INTEGER",
    "INT",
    "BIGINT",
    "SMALLINT",
    "TINYINT",
    "TEXT",
    "VARCHAR(255)",
    "CHAR(50)",
    "CLOB",
    "REAL",
    "DOUBLE",
    "FLOAT",
    "NUMERIC",
    "DECIMAL(10,2)",
    "BOOLEAN",
    "BLOB",
    "DATE",
    "DATETIME",
    "TIMESTAMP",
];

pub(super) const MYSQL_DATA_TYPES: &[&str] = &[
    "INT",
    "INT UNSIGNED",
    "BIGINT",
    "BIGINT UNSIGNED",
    "SMALLINT",
    "TINYINT",
    "MEDIUMINT",
    "DECIMAL(10,2)",
    "FLOAT",
    "DOUBLE",
    "VARCHAR(255)",
    "CHAR(50)",
    "TEXT",
    "MEDIUMTEXT",
    "LONGTEXT",
    "DATETIME",
    "TIMESTAMP",
    "DATE",
    "TIME",
    "YEAR",
    "BOOLEAN",
    "BIT(1)",
    "JSON",
    "BLOB",
    "VARBINARY(255)",
];

pub(super) const MSSQL_DATA_TYPES: &[&str] = &[
    "INT",
    "BIGINT",
    "SMALLINT",
    "TINYINT",
    "BIT",
    "DECIMAL(18,2)",
    "NUMERIC(18,2)",
    "FLOAT",
    "REAL",
    "MONEY",
    "NVARCHAR(255)",
    "NVARCHAR(MAX)",
    "NVARCHAR(50)",
    "VARCHAR(255)",
    "VARCHAR(MAX)",
    "CHAR(50)",
    "NCHAR(50)",
    "DATETIME2",
    "DATETIME",
    "DATE",
    "TIME",
    "UNIQUEIDENTIFIER",
    "VARBINARY(MAX)",
    "BINARY(16)",
    "XML",
    "SQL_VARIANT",
];

pub(super) fn data_type_candidates(kind: ConnectionKind) -> &'static [&'static str] {
    match kind {
        ConnectionKind::Sqlite => SQLITE_DATA_TYPES,
        ConnectionKind::Mysql => MYSQL_DATA_TYPES,
        ConnectionKind::Mssql => MSSQL_DATA_TYPES,
    }
}

pub(super) fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut haystack = haystack.chars();
    needle
        .chars()
        .all(|needle| haystack.any(|candidate| candidate == needle))
}

pub(super) fn data_type_suggestions(kind: ConnectionKind, query: &str) -> Vec<String> {
    let query = query.trim().to_ascii_uppercase();
    let base = query.split('(').next().unwrap_or("").trim();
    let mut ranked: Vec<(u8, usize, &str)> = data_type_candidates(kind)
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| {
            let upper = candidate.to_ascii_uppercase();
            if base.is_empty() {
                return Some((0, index, *candidate));
            }
            let rank = if upper == query {
                0
            } else if upper.starts_with(base) {
                1
            } else if upper.contains(base) {
                2
            } else if is_subsequence(base, &upper) {
                3
            } else {
                return None;
            };
            Some((rank, index, *candidate))
        })
        .collect();
    ranked.sort_by_key(|(rank, index, _)| (*rank, *index));
    ranked
        .into_iter()
        .map(|(_, _, candidate)| candidate.to_string())
        .collect()
}

pub(super) fn data_type_input(
    ui: &mut egui::Ui,
    id: egui::Id,
    value: &mut String,
    kind: ConnectionKind,
    width: f32,
    height: f32,
) -> egui::Response {
    let response = ui.add_sized(
        [width, height],
        egui::TextEdit::singleline(value)
            .id(id)
            .hint_text(create_table_default_type(kind)),
    );
    let popup_id = response.id.with("popup");
    let pointer_on_popup = ui.ctx().memory(|memory| memory.area_rect(popup_id)).is_some_and(|rect| {
        ui.ctx()
            .pointer_interact_pos()
            .is_some_and(|pos| rect.contains(pos))
            && ui
                .ctx()
                .input(|input| input.pointer.any_down() || input.pointer.any_released())
    });
    if response.has_focus() || pointer_on_popup {
        let suggestions = data_type_suggestions(kind, value);
        if !suggestions.is_empty() {
            let mut chosen: Option<String> = None;
            egui::Popup::from_response(&response)
                .open(true)
                .gap(2.0)
                .width(width.max(180.0))
                .layout(egui::Layout::top_down_justified(egui::Align::Min))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    egui::ScrollArea::vertical()
                        .id_salt((id, "data-type-suggestions"))
                        .max_height(200.0)
                        .show(ui, |ui| {
                            let current = value.trim();
                            for suggestion in suggestions {
                                let selected = suggestion.eq_ignore_ascii_case(current);
                                if ui
                                    .selectable_label(
                                        selected,
                                        egui::RichText::new(&suggestion).monospace(),
                                    )
                                    .clicked()
                                {
                                    chosen = Some(suggestion);
                                    ui.close();
                                }
                            }
                        });
                });
            if let Some(suggestion) = chosen {
                *value = suggestion;
                response.surrender_focus();
            }
        }
    }
    response
}


pub(super) fn column_type_supports_autoincrement(kind: ConnectionKind, data_type: &str) -> bool {
    let upper = data_type.trim().to_ascii_uppercase();
    let base = upper
        .split(|ch: char| ch.is_whitespace() || ch == '(')
        .next()
        .unwrap_or("");
    match kind {
        ConnectionKind::Sqlite => base == "INTEGER",
        ConnectionKind::Mysql => matches!(
            base,
            "INT" | "INTEGER" | "BIGINT" | "SMALLINT" | "TINYINT" | "MEDIUMINT"
        ),
        ConnectionKind::Mssql => matches!(base, "INT" | "INTEGER" | "BIGINT" | "SMALLINT" | "TINYINT"),
    }
}

pub(super) fn next_create_column_name(columns: &[NewColumn]) -> String {
    let mut index = columns.len() + 1;
    loop {
        let name = format!("column_{index}");
        if !columns
            .iter()
            .any(|column| column.name.trim().eq_ignore_ascii_case(&name))
        {
            return name;
        }
        index += 1;
    }
}

pub(super) fn create_table_sql(draft: &CreateTableDraft) -> Result<String, String> {
    let table = draft.name.trim();
    if table.is_empty() {
        return Err("表名不能为空".into());
    }
    if draft.columns.is_empty() {
        return Err("至少需要一列".into());
    }

    let kind = draft.kind;
    let primary_keys = draft
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .count();
    let mut seen = Vec::new();
    let mut definitions = Vec::new();
    for column in &draft.columns {
        let name = column.name.trim();
        if name.is_empty() {
            return Err("列名不能为空".into());
        }
        let key = name.to_ascii_lowercase();
        if seen.contains(&key) {
            return Err(format!("列名重复：{name}"));
        }
        seen.push(key);

        let data_type = column.data_type.trim();
        if data_type.is_empty() {
            return Err(format!("列 {name} 缺少类型"));
        }
        if column.autoincrement && !column.primary_key {
            return Err("自增只能用于主键列".into());
        }
        if column.autoincrement && !column_type_supports_autoincrement(kind, data_type) {
            return Err("自增只能用于整数主键".into());
        }
        if column.autoincrement && primary_keys > 1 {
            return Err("复合主键不支持自增".into());
        }

        let mut definition = format!("    {} {data_type}", quote_identifier_for(kind, name));
        if column.autoincrement {
            match kind {
                ConnectionKind::Sqlite => definition.push_str(" PRIMARY KEY AUTOINCREMENT"),
                ConnectionKind::Mysql => definition.push_str(" AUTO_INCREMENT"),
                ConnectionKind::Mssql => definition.push_str(" IDENTITY(1,1)"),
            }
        } else if column.primary_key && primary_keys == 1 && kind == ConnectionKind::Sqlite {
            definition.push_str(" PRIMARY KEY");
        }
        if column.not_null {
            definition.push_str(" NOT NULL");
        }
        if !column.default_value.trim().is_empty() {
            definition.push_str(" DEFAULT ");
            definition.push_str(column.default_value.trim());
        }
        definitions.push(definition);
    }

    let needs_table_primary_key = match kind {
        ConnectionKind::Sqlite => primary_keys > 1,
        _ => primary_keys > 0,
    };
    if needs_table_primary_key {
        let keys = draft
            .columns
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| quote_identifier_for(kind, column.name.trim()))
            .collect::<Vec<_>>()
            .join(", ");
        definitions.push(format!("    PRIMARY KEY ({keys})"));
    }

    let database = draft
        .database
        .as_deref()
        .map(str::trim)
        .filter(|database| !database.is_empty());
    let schema = draft
        .schema
        .as_deref()
        .map(str::trim)
        .filter(|schema| !schema.is_empty());
    Ok(format!(
        "CREATE TABLE {} (\n{}\n);",
        quote_qualified_table(kind, database, schema, table),
        definitions.join(",\n")
    ))
}

pub(super) fn default_filter_op(data_type: &str) -> FilterOp {
    if is_numeric_type(data_type) {
        FilterOp::Equals
    } else {
        FilterOp::Contains
    }
}

pub(super) fn is_numeric_type(data_type: &str) -> bool {
    let data_type = data_type.to_ascii_uppercase();
    data_type.contains("INT")
        || data_type.contains("REAL")
        || data_type.contains("FLOA")
        || data_type.contains("DOUB")
        || data_type.contains("DEC")
        || data_type.contains("NUM")
}

pub(super) fn parse_filter_value(text: &str, data_type: &str) -> DbValue {
    let trimmed = text.trim();
    let data_type = data_type.to_ascii_uppercase();
    if data_type.contains("INT")
        && let Ok(value) = trimmed.parse::<i64>()
    {
        return DbValue::Integer(value);
    }
    if (data_type.contains("REAL") || data_type.contains("FLOA") || data_type.contains("DOUB"))
        && let Ok(value) = trimmed.parse::<f64>()
    {
        return DbValue::Real(value);
    }
    DbValue::Text(text.to_string())
}

pub(super) fn like_pattern(value: &str) -> String {
    let mut pattern = String::with_capacity(value.len() + 2);
    pattern.push('%');
    for character in value.chars() {
        if matches!(character, '!' | '%' | '_') {
            pattern.push('!');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

/// Word frequencies from query history, used to rank completion candidates.
/// The 20 most recent entries are weighted three times.
pub(super) fn completion_usage(history: &HistoryStore) -> BTreeMap<String, u64> {
    let mut usage = BTreeMap::new();
    let entries = history.entries();
    let total = entries.len();
    for (index, entry) in entries.iter().enumerate() {
        let weight = if index + 20 >= total { 3 } else { 1 };
        let masked = dbcraft_sql::mask_sql(&entry.sql, Dialect::Sqlite);
        for word in masked.split(|character: char| {
            !(character.is_alphanumeric() || matches!(character, '_' | '$'))
        }) {
            if word.chars().count() < 2 {
                continue;
            }
            *usage.entry(word.to_lowercase()).or_insert(0) += weight;
        }
    }
    usage
}

#[derive(Clone, Copy)]
pub(super) enum AgentAction {
    Start,
    Stop,
    Enable,
    Disable,
}

impl AgentAction {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Start => "启动作业",
            Self::Stop => "停止作业",
            Self::Enable => "启用作业",
            Self::Disable => "禁用作业",
        }
    }
}

pub(super) fn mssql_agent_jobs_sql() -> &'static str {
    "SELECT j.name, j.enabled, ISNULL(j.description, N''), \
            CASE WHEN (SELECT COUNT(*) FROM msdb.dbo.sysjobservers s \
                       WHERE s.job_id = j.job_id) > 1 THEN 1 ELSE 0 END, \
            CASE WHEN lr.last_run_date IS NOT NULL AND lr.last_run_date > 0 \
                 THEN ISNULL(CONVERT(varchar(19), msdb.dbo.agent_datetime( \
                     lr.last_run_date, ISNULL(lr.last_run_time, 0)), 120), '') \
                 ELSE '' END, \
            CASE WHEN a.start_execution_date IS NOT NULL \
                  AND a.stop_execution_date IS NULL THEN 1 ELSE 0 END \
     FROM msdb.dbo.sysjobs j \
     OUTER APPLY ( \
         SELECT TOP (1) s.last_run_date, s.last_run_time \
         FROM msdb.dbo.sysjobservers s \
         WHERE s.job_id = j.job_id \
         ORDER BY CASE WHEN s.server_id = 0 THEN 0 ELSE 1 END, \
                  s.last_run_date DESC, s.last_run_time DESC \
     ) lr \
     OUTER APPLY ( \
         SELECT TOP (1) ja.start_execution_date, ja.stop_execution_date \
         FROM msdb.dbo.sysjobactivity ja \
         WHERE ja.job_id = j.job_id \
           AND ja.session_id = (SELECT MAX(session_id) \
                                FROM msdb.dbo.sysjobactivity) \
         ORDER BY ja.start_execution_date DESC \
     ) a \
     ORDER BY j.name"
}

pub(super) fn mssql_agent_job_demo_sql() -> &'static str {
    r#"USE [msdb]
GO

/****** Object:  Job [DBCraft 示例作业] ******/
BEGIN TRANSACTION
DECLARE @ReturnCode INT
SELECT @ReturnCode = 0
/****** Object:  JobCategory [[Uncategorized (Local)]] ******/
IF NOT EXISTS (SELECT name FROM msdb.dbo.syscategories WHERE name=N'[Uncategorized (Local)]' AND category_class=1)
BEGIN
EXEC @ReturnCode = msdb.dbo.sp_add_category @class=N'JOB', @type=N'LOCAL', @name=N'[Uncategorized (Local)]'
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback

END

DECLARE @jobId BINARY(16)
EXEC @ReturnCode =  msdb.dbo.sp_add_job @job_name=N'DBCraft 示例作业', 
		@enabled=1, 
		@notify_level_eventlog=2, 
		@notify_level_email=0, 
		@notify_level_netsend=0, 
		@notify_level_page=0, 
		@delete_level=0, 
		@description=N'由 DBCraft 生成的示例作业', 
		@category_name=N'[Uncategorized (Local)]', 
		@owner_login_name=N'sa', @job_id = @jobId OUTPUT
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback
/****** Object:  Step [步骤 1] ******/
EXEC @ReturnCode = msdb.dbo.sp_add_jobstep @job_id=@jobId, @step_name=N'步骤 1', 
		@step_id=1, 
		@cmdexec_success_code=0, 
		@on_success_action=1, 
		@on_success_step_id=0, 
		@on_fail_action=2, 
		@on_fail_step_id=0, 
		@retry_attempts=0, 
		@retry_interval=0, 
		@os_run_priority=0, @subsystem=N'TSQL', 
		@command=N'SELECT GETDATE() AS 当前时间;', 
		@database_name=N'master', 
		@flags=0
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback
EXEC @ReturnCode = msdb.dbo.sp_update_job @job_id = @jobId, @start_step_id = 1
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback
EXEC @ReturnCode = msdb.dbo.sp_add_jobschedule @job_id=@jobId, @name=N'DBCraft 示例每日计划', 
		@enabled=1, 
		@freq_type=4, 
		@freq_interval=1, 
		@freq_subday_type=1, 
		@freq_subday_interval=0, 
		@freq_relative_interval=0, 
		@freq_recurrence_factor=0, 
		@active_start_date=20261221, 
		@active_end_date=99991231, 
		@active_start_time=20000, 
		@active_end_time=235959
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback
EXEC @ReturnCode = msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'(local)'
IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback
COMMIT TRANSACTION
GOTO EndSave
QuitWithRollback:
    IF (@@TRANCOUNT > 0) ROLLBACK TRANSACTION
EndSave:
GO
"#
}

#[derive(Clone, Debug)]
pub(super) struct AgentJobCreateInfo {
    pub(super) name: String,
    pub(super) enabled: bool,
    pub(super) description: String,
    pub(super) owner_login_name: String,
    pub(super) category_name: String,
    pub(super) notify_level_eventlog: i64,
    pub(super) notify_level_email: i64,
    pub(super) notify_level_netsend: i64,
    pub(super) notify_level_page: i64,
    pub(super) delete_level: i64,
    pub(super) start_step_id: i64,
    pub(super) notify_email_operator: String,
    pub(super) notify_netsend_operator: String,
    pub(super) notify_page_operator: String,
}

#[derive(Clone, Debug)]
pub(super) struct AgentJobStepInfo {
    pub(super) step_id: i64,
    pub(super) step_name: String,
    pub(super) subsystem: String,
    pub(super) command: String,
    pub(super) additional_parameters: String,
    pub(super) cmdexec_success_code: i64,
    pub(super) on_success_action: i64,
    pub(super) on_success_step_id: i64,
    pub(super) on_fail_action: i64,
    pub(super) on_fail_step_id: i64,
    pub(super) database_name: String,
    pub(super) database_user_name: String,
    pub(super) retry_attempts: i64,
    pub(super) retry_interval: i64,
    pub(super) os_run_priority: i64,
    pub(super) output_file_name: String,
    pub(super) flags: i64,
    pub(super) proxy_name: String,
}

#[derive(Clone, Debug)]
pub(super) struct AgentJobScheduleInfo {
    pub(super) name: String,
    pub(super) enabled: bool,
    pub(super) freq_type: i64,
    pub(super) freq_interval: i64,
    pub(super) freq_subday_type: i64,
    pub(super) freq_subday_interval: i64,
    pub(super) freq_relative_interval: i64,
    pub(super) freq_recurrence_factor: i64,
    pub(super) active_start_date: i64,
    pub(super) active_end_date: i64,
    pub(super) active_start_time: i64,
    pub(super) active_end_time: i64,
}

pub(super) fn sql_n_string_literal(value: &str) -> String {
    format!("N{}", sql_string_literal(value))
}

pub(super) fn agent_row_text(row: &[DbValue], index: usize) -> String {
    match row.get(index) {
        Some(DbValue::Null) | None => String::new(),
        Some(value) => value.display(),
    }
}

pub(super) fn agent_row_int(row: &[DbValue], index: usize) -> i64 {
    match row.get(index) {
        Some(DbValue::Integer(value)) => *value,
        Some(DbValue::Real(value)) => *value as i64,
        Some(DbValue::Text(value)) => value.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

pub(super) fn mssql_agent_job_definition_sql(job: &str) -> String {
    format!(
        "SELECT j.name, j.enabled, ISNULL(j.description, N''), \
                ISNULL(SUSER_SNAME(j.owner_sid), N''), \
                ISNULL(c.name, N''), \
                j.notify_level_eventlog, j.notify_level_email, \
                j.notify_level_netsend, j.notify_level_page, \
                j.delete_level, j.start_step_id, \
                ISNULL(eo.name, N''), ISNULL(no.name, N''), ISNULL(po.name, N'') \
         FROM msdb.dbo.sysjobs j \
         LEFT JOIN msdb.dbo.syscategories c \
                ON c.category_id = j.category_id AND c.category_class = 1 \
         LEFT JOIN msdb.dbo.sysoperators eo ON eo.id = j.notify_email_operator_id \
         LEFT JOIN msdb.dbo.sysoperators no ON no.id = j.notify_netsend_operator_id \
         LEFT JOIN msdb.dbo.sysoperators po ON po.id = j.notify_page_operator_id \
         WHERE j.name = N{}",
        sql_string_literal(job)
    )
}

pub(super) fn mssql_agent_job_steps_sql(job: &str) -> String {
    format!(
        "SELECT s.step_id, s.step_name, s.subsystem, s.command, \
                ISNULL(s.additional_parameters, N''), \
                s.cmdexec_success_code, s.on_success_action, s.on_success_step_id, \
                s.on_fail_action, s.on_fail_step_id, \
                ISNULL(s.database_name, N''), ISNULL(s.database_user_name, N''), \
                s.retry_attempts, s.retry_interval, s.os_run_priority, \
                ISNULL(s.output_file_name, N''), s.flags, ISNULL(p.name, N'') \
         FROM msdb.dbo.sysjobsteps s \
         JOIN msdb.dbo.sysjobs j ON j.job_id = s.job_id \
         LEFT JOIN msdb.dbo.sysproxies p ON p.proxy_id = s.proxy_id \
         WHERE j.name = N{} \
         ORDER BY s.step_id",
        sql_string_literal(job)
    )
}

pub(super) fn mssql_agent_job_schedules_sql(job: &str) -> String {
    format!(
        "SELECT sc.name, sc.enabled, sc.freq_type, sc.freq_interval, \
                sc.freq_subday_type, sc.freq_subday_interval, \
                sc.freq_relative_interval, sc.freq_recurrence_factor, \
                sc.active_start_date, sc.active_end_date, \
                sc.active_start_time, sc.active_end_time \
         FROM msdb.dbo.sysschedules sc \
         JOIN msdb.dbo.sysjobschedules js ON js.schedule_id = sc.schedule_id \
         JOIN msdb.dbo.sysjobs j ON j.job_id = js.job_id \
         WHERE j.name = N{} \
         ORDER BY sc.name, sc.schedule_id",
        sql_string_literal(job)
    )
}

pub(super) fn mssql_agent_job_servers_sql(job: &str) -> String {
    format!(
        "SELECT CASE WHEN js.server_id = 0 THEN N'(LOCAL)' \
                     ELSE ISNULL(srv.name, N'(LOCAL)') END \
         FROM msdb.dbo.sysjobservers js \
         JOIN msdb.dbo.sysjobs j ON j.job_id = js.job_id \
         LEFT JOIN msdb.sys.servers srv ON srv.server_id = js.server_id \
         WHERE j.name = N{} \
         ORDER BY CASE WHEN js.server_id = 0 THEN 0 ELSE 1 END, srv.name",
        sql_string_literal(job)
    )
}

pub(super) fn parse_agent_job_create_info(result: &dbcraft_core::QueryResult) -> Option<AgentJobCreateInfo> {
    let row = result.rows.first()?;
    Some(AgentJobCreateInfo {
        name: agent_row_text(row, 0),
        enabled: agent_row_int(row, 1) != 0,
        description: agent_row_text(row, 2),
        owner_login_name: agent_row_text(row, 3),
        category_name: agent_row_text(row, 4),
        notify_level_eventlog: agent_row_int(row, 5),
        notify_level_email: agent_row_int(row, 6),
        notify_level_netsend: agent_row_int(row, 7),
        notify_level_page: agent_row_int(row, 8),
        delete_level: agent_row_int(row, 9),
        start_step_id: agent_row_int(row, 10),
        notify_email_operator: agent_row_text(row, 11),
        notify_netsend_operator: agent_row_text(row, 12),
        notify_page_operator: agent_row_text(row, 13),
    })
}

pub(super) fn parse_agent_job_steps(result: &dbcraft_core::QueryResult) -> Vec<AgentJobStepInfo> {
    result
        .rows
        .iter()
        .map(|row| AgentJobStepInfo {
            step_id: agent_row_int(row, 0),
            step_name: agent_row_text(row, 1),
            subsystem: agent_row_text(row, 2),
            command: agent_row_text(row, 3),
            additional_parameters: agent_row_text(row, 4),
            cmdexec_success_code: agent_row_int(row, 5),
            on_success_action: agent_row_int(row, 6),
            on_success_step_id: agent_row_int(row, 7),
            on_fail_action: agent_row_int(row, 8),
            on_fail_step_id: agent_row_int(row, 9),
            database_name: agent_row_text(row, 10),
            database_user_name: agent_row_text(row, 11),
            retry_attempts: agent_row_int(row, 12),
            retry_interval: agent_row_int(row, 13),
            os_run_priority: agent_row_int(row, 14),
            output_file_name: agent_row_text(row, 15),
            flags: agent_row_int(row, 16),
            proxy_name: agent_row_text(row, 17),
        })
        .collect()
}

pub(super) fn parse_agent_job_schedules(result: &dbcraft_core::QueryResult) -> Vec<AgentJobScheduleInfo> {
    result
        .rows
        .iter()
        .map(|row| AgentJobScheduleInfo {
            name: agent_row_text(row, 0),
            enabled: agent_row_int(row, 1) != 0,
            freq_type: agent_row_int(row, 2),
            freq_interval: agent_row_int(row, 3),
            freq_subday_type: agent_row_int(row, 4),
            freq_subday_interval: agent_row_int(row, 5),
            freq_relative_interval: agent_row_int(row, 6),
            freq_recurrence_factor: agent_row_int(row, 7),
            active_start_date: agent_row_int(row, 8),
            active_end_date: agent_row_int(row, 9),
            active_start_time: agent_row_int(row, 10),
            active_end_time: agent_row_int(row, 11),
        })
        .collect()
}

pub(super) fn parse_agent_job_servers(result: &dbcraft_core::QueryResult) -> Vec<String> {
    result
        .rows
        .iter()
        .filter_map(|row| {
            let value = agent_row_text(row, 0).trim().to_string();
            (!value.is_empty()).then_some(value)
        })
        .collect()
}

pub(super) fn format_agent_job_create_sql(
    info: &AgentJobCreateInfo,
    steps: &[AgentJobStepInfo],
    schedules: &[AgentJobScheduleInfo],
    servers: &[String],
) -> String {
    let mut sql = String::new();
    sql.push_str("USE [msdb]\nGO\n\n");
    sql.push_str(&format!("/****** Object:  Job [{}] ******/\n", info.name));
    sql.push_str("BEGIN TRANSACTION\nDECLARE @ReturnCode INT\nSELECT @ReturnCode = 0\n");
    let category = match info.category_name.trim() {
        "" => "[Uncategorized (Local)]",
        value => value,
    };
    let category_literal = sql_n_string_literal(category);
    sql.push_str(&format!(
        "/****** Object:  JobCategory [{}] ******/\n",
        category
    ));
    sql.push_str(&format!(
        "IF NOT EXISTS (SELECT name FROM msdb.dbo.syscategories WHERE name={} AND category_class=1)\n",
        category_literal
    ));
    sql.push_str("BEGIN\n");
    sql.push_str(&format!(
        "EXEC @ReturnCode = msdb.dbo.sp_add_category @class=N'JOB', @type=N'LOCAL', @name={}\n",
        category_literal
    ));
    sql.push_str("IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback\n\nEND\n\n");
    sql.push_str("DECLARE @jobId BINARY(16)\n");

    let mut job_params = vec![
        format!("@job_name={}", sql_n_string_literal(&info.name)),
        format!("@enabled={}", if info.enabled { 1 } else { 0 }),
        format!("@notify_level_eventlog={}", info.notify_level_eventlog),
        format!("@notify_level_email={}", info.notify_level_email),
        format!("@notify_level_netsend={}", info.notify_level_netsend),
        format!("@notify_level_page={}", info.notify_level_page),
        format!("@delete_level={}", info.delete_level),
        format!("@description={}", sql_n_string_literal(&info.description)),
        format!("@category_name={}", category_literal),
    ];
    if !info.owner_login_name.trim().is_empty() {
        job_params.push(format!(
            "@owner_login_name={}",
            sql_n_string_literal(info.owner_login_name.trim())
        ));
    }
    if !info.notify_email_operator.trim().is_empty() {
        job_params.push(format!(
            "@notify_email_operator_name={}",
            sql_n_string_literal(info.notify_email_operator.trim())
        ));
    }
    if !info.notify_netsend_operator.trim().is_empty() {
        job_params.push(format!(
            "@notify_netsend_operator_name={}",
            sql_n_string_literal(info.notify_netsend_operator.trim())
        ));
    }
    if !info.notify_page_operator.trim().is_empty() {
        job_params.push(format!(
            "@notify_page_operator_name={}",
            sql_n_string_literal(info.notify_page_operator.trim())
        ));
    }
    job_params.push("@job_id = @jobId OUTPUT".into());
    sql.push_str(&format!(
        "EXEC @ReturnCode =  msdb.dbo.sp_add_job {} \n",
        job_params.join(", \n\t\t")
    ));
    sql.push_str("IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback\n");

    for step in steps {
        let mut params = vec![
            "@job_id=@jobId".to_string(),
            format!("@step_name={}", sql_n_string_literal(&step.step_name)),
            format!("@step_id={}", step.step_id),
            format!("@cmdexec_success_code={}", step.cmdexec_success_code),
            format!("@on_success_action={}", step.on_success_action),
            format!("@on_success_step_id={}", step.on_success_step_id),
            format!("@on_fail_action={}", step.on_fail_action),
            format!("@on_fail_step_id={}", step.on_fail_step_id),
            format!("@retry_attempts={}", step.retry_attempts),
            format!("@retry_interval={}", step.retry_interval),
            format!("@os_run_priority={}", step.os_run_priority),
            format!("@subsystem={}", sql_n_string_literal(&step.subsystem)),
            format!("@command={}", sql_n_string_literal(&step.command)),
        ];
        if !step.database_name.trim().is_empty() {
            params.push(format!(
                "@database_name={}",
                sql_n_string_literal(step.database_name.trim())
            ));
        }
        if !step.database_user_name.trim().is_empty() {
            params.push(format!(
                "@database_user_name={}",
                sql_n_string_literal(step.database_user_name.trim())
            ));
        }
        if !step.additional_parameters.trim().is_empty() {
            params.push(format!(
                "@additional_parameters={}",
                sql_n_string_literal(step.additional_parameters.trim())
            ));
        }
        if !step.output_file_name.trim().is_empty() {
            params.push(format!(
                "@output_file_name={}",
                sql_n_string_literal(step.output_file_name.trim())
            ));
        }
        if !step.proxy_name.trim().is_empty() {
            params.push(format!(
                "@proxy_name={}",
                sql_n_string_literal(step.proxy_name.trim())
            ));
        }
        params.push(format!("@flags={}", step.flags));
        sql.push_str(&format!(
            "/****** Object:  Step [{}] ******/\n",
            step.step_name
        ));
        sql.push_str(&format!(
            "EXEC @ReturnCode = msdb.dbo.sp_add_jobstep {} \n",
            params.join(", \n\t\t")
        ));
        sql.push_str("IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback\n");
    }

    let start_step = if info.start_step_id > 0 {
        info.start_step_id
    } else {
        1
    };
    sql.push_str(&format!(
        "EXEC @ReturnCode = msdb.dbo.sp_update_job @job_id = @jobId, @start_step_id = {} \n",
        start_step
    ));
    sql.push_str("IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback\n");

    for schedule in schedules {
        let params = vec![
            "@job_id=@jobId".to_string(),
            format!("@name={}", sql_n_string_literal(&schedule.name)),
            format!("@enabled={}", if schedule.enabled { 1 } else { 0 }),
            format!("@freq_type={}", schedule.freq_type),
            format!("@freq_interval={}", schedule.freq_interval),
            format!("@freq_subday_type={}", schedule.freq_subday_type),
            format!("@freq_subday_interval={}", schedule.freq_subday_interval),
            format!(
                "@freq_relative_interval={}",
                schedule.freq_relative_interval
            ),
            format!(
                "@freq_recurrence_factor={}",
                schedule.freq_recurrence_factor
            ),
            format!("@active_start_date={}", schedule.active_start_date),
            format!("@active_end_date={}", schedule.active_end_date),
            format!("@active_start_time={}", schedule.active_start_time),
            format!("@active_end_time={}", schedule.active_end_time),
        ];
        sql.push_str(&format!(
            "/****** Object:  Schedule [{}] ******/\n",
            schedule.name
        ));
        sql.push_str(&format!(
            "EXEC @ReturnCode = msdb.dbo.sp_add_jobschedule {} \n",
            params.join(", \n\t\t")
        ));
        sql.push_str("IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback\n");
    }

    if servers.is_empty() {
        sql.push_str(
            "EXEC @ReturnCode = msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'(local)'\n",
        );
        sql.push_str("IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback\n");
    } else {
        for server in servers {
            let server = match server.trim() {
                "" => "(local)",
                value => value,
            };
            sql.push_str(&format!(
                "EXEC @ReturnCode = msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = {} \n",
                sql_n_string_literal(server)
            ));
            sql.push_str("IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback\n");
        }
    }

    sql.push_str("COMMIT TRANSACTION\nGOTO EndSave\nQuitWithRollback:\n    IF (@@TRANCOUNT > 0) ROLLBACK TRANSACTION\nEndSave:\nGO\n");
    sql
}

pub(super) fn mssql_agent_action_sql(action: AgentAction, job: &str) -> String {
    let job = sql_string_literal(job);
    match action {
        AgentAction::Start => format!("EXEC msdb.dbo.sp_start_job @job_name = N{job};"),
        AgentAction::Stop => format!("EXEC msdb.dbo.sp_stop_job @job_name = N{job};"),
        AgentAction::Enable => {
            format!("EXEC msdb.dbo.sp_update_job @job_name = N{job}, @enabled = 1;")
        }
        AgentAction::Disable => {
            format!("EXEC msdb.dbo.sp_update_job @job_name = N{job}, @enabled = 0;")
        }
    }
}

pub(super) fn parse_agent_jobs(result: &dbcraft_core::QueryResult) -> Vec<AgentJob> {
    result
        .rows
        .iter()
        .filter_map(|row| {
            let name = row.first()?.display();
            if name.trim().is_empty() {
                return None;
            }
            let enabled = match row.get(1) {
                Some(DbValue::Integer(value)) => *value != 0,
                Some(DbValue::Text(value)) => {
                    value == "1" || value.eq_ignore_ascii_case("true")
                }
                _ => false,
            };
            let description = row.get(2).map(DbValue::display).unwrap_or_default();
            let bool_at = |index: usize| match row.get(index) {
                Some(DbValue::Integer(value)) => *value != 0,
                Some(DbValue::Text(value)) => {
                    value == "1" || value.eq_ignore_ascii_case("true")
                }
                _ => false,
            };
            let last_run_at = row
                .get(4)
                .map(DbValue::display)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
            Some(AgentJob {
                name,
                enabled,
                description,
                multi_server: bool_at(3),
                last_run_at,
                running: bool_at(5),
            })
        })
        .collect()
}

pub(super) fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

pub(super) fn unique_connection_name(profiles: &[dbcraft_storage::ConnectionProfile], base: &str) -> String {
    if !profiles.iter().any(|profile| profile.name == base) {
        return base.to_string();
    }
    let mut index = 2;
    loop {
        let candidate = format!("{base} ({index})");
        if !profiles.iter().any(|profile| profile.name == candidate) {
            return candidate;
        }
        index += 1;
    }
}

pub(super) const DEMO_SQL: &str = "
CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    email TEXT,
    status TEXT,
    created_at TEXT
);
CREATE TABLE orders (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL,
    total REAL NOT NULL,
    created_at TEXT,
    FOREIGN KEY (user_id) REFERENCES users(id)
);
WITH RECURSIVE n(x) AS (
    SELECT 1
    UNION ALL
    SELECT x + 1 FROM n WHERE x < 200
)
INSERT INTO users (id, name, email, status, created_at)
SELECT
    x,
    '用户' || x,
    'user' || x || '@example.com',
    CASE WHEN x % 3 = 0 THEN 'active' ELSE 'paused' END,
    datetime('now', '-' || (x % 30) || ' days')
FROM n;
WITH RECURSIVE n(x) AS (
    SELECT 1
    UNION ALL
    SELECT x + 1 FROM n WHERE x < 500
)
INSERT INTO orders (id, user_id, total, created_at)
SELECT
    x,
    (x % 200) + 1,
    x * 7.5,
    datetime('now', '-' || (x % 60) || ' days')
FROM n;
";

