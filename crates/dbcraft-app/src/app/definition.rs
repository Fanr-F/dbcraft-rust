//! Definition lookup query parsing and metadata resolution.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DefinitionHint {
    Routine,
    Function,
    Relation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DefinitionObjectKind {
    Table,
    View,
    Procedure,
    Function,
}

pub(super) struct DefinitionQuery {
    pub(super) database: Option<String>,
    pub(super) schema: Option<String>,
    pub(super) name: String,
}

pub(super) fn definition_lex_state_blocks(chars: &[char], cursor: usize) -> bool {
    let mut index = 0;
    while index < cursor && index < chars.len() {
        let character = chars[index];
        if character == '\'' {
            let start = index;
            index += 1;
            let mut closed = false;
            while index < chars.len() {
                if chars[index] == '\'' {
                    if index + 1 < chars.len() && chars[index + 1] == '\'' {
                        index += 2;
                        continue;
                    }
                    closed = true;
                    break;
                }
                index += 1;
            }
            let close = if closed { index } else { chars.len() };
            if cursor > start && cursor <= close {
                return true;
            }
            index = if closed {
                index + 1
            } else {
                chars.len()
            };
            continue;
        }
        if character == '-' && chars.get(index + 1) == Some(&'-') {
            index += 2;
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            if cursor <= index {
                return true;
            }
            continue;
        }
        if character == '/' && chars.get(index + 1) == Some(&'*') {
            let mut depth = 1usize;
            index += 2;
            while index < chars.len() && depth > 0 {
                if chars[index] == '/' && chars.get(index + 1) == Some(&'*') {
                    depth += 1;
                    index += 2;
                } else if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            if cursor < index {
                return true;
            }
            continue;
        }
        index += 1;
    }
    false
}

pub(super) fn definition_bare_char(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '$' | '#' | '@')
}

pub(super) fn definition_piece_start(character: char) -> bool {
    definition_bare_char(character) || matches!(character, '[' | '"' | '`')
}

pub(super) fn parse_definition_piece(
    chars: &[char],
    start: usize,
    end: usize,
) -> Option<(String, usize)> {
    let first = *chars.get(start)?;
    if matches!(first, '[' | '"' | '`') {
        let close = if first == '[' { ']' } else { first };
        let mut index = start + 1;
        let mut piece = String::new();
        while index < end {
            if chars[index] == close {
                if index + 1 < end && chars[index + 1] == close {
                    piece.push(close);
                    index += 2;
                    continue;
                }
                return Some((piece, index + 1));
            }
            piece.push(chars[index]);
            index += 1;
        }
        None
    } else if definition_bare_char(first) {
        let mut index = start;
        let mut piece = String::new();
        while index < end && definition_bare_char(chars[index]) {
            piece.push(chars[index]);
            index += 1;
        }
        Some((piece, index))
    } else {
        None
    }
}

pub(super) fn parse_definition_chain(
    chars: &[char],
    start: usize,
    end: usize,
) -> Option<(usize, usize, Vec<String>)> {
    if start >= end || !definition_piece_start(chars[start]) {
        return None;
    }
    let mut pieces = Vec::new();
    let mut position = start;
    let mut last_end = start;
    loop {
        if position < end && definition_piece_start(chars[position]) {
            let (piece, next) = parse_definition_piece(chars, position, end)?;
            pieces.push(piece);
            last_end = next;
            position = next;
        } else if !pieces.is_empty() {
            // `db..name`: an empty segment between two dots.
            pieces.push(String::new());
            last_end = position;
        } else {
            break;
        }
        let mut look = position;
        while look < end && chars[look].is_whitespace() {
            look += 1;
        }
        if look < end && chars[look] == '.' {
            position = look + 1;
            while position < end && chars[position].is_whitespace() {
                position += 1;
            }
            continue;
        }
        break;
    }
    Some((start, last_end, pieces))
}

pub(super) fn definition_hint_at(
    chars: &[char],
    line_start: usize,
    chain_start: usize,
    chain_end: usize,
) -> Option<DefinitionHint> {
    let mut before_end = chain_start;
    while before_end > line_start
        && (chars[before_end - 1].is_whitespace() || chars[before_end - 1] == '(')
    {
        before_end -= 1;
    }
    let mut before_start = before_end;
    while before_start > line_start && definition_bare_char(chars[before_start - 1]) {
        before_start -= 1;
    }
    let keyword: String = chars[before_start..before_end]
        .iter()
        .collect::<String>()
        .to_ascii_uppercase();
    if matches!(
        keyword.as_str(),
        "EXEC" | "EXECUTE" | "CALL" | "PROCEDURE" | "PROC" | "FUNCTION"
    ) {
        return Some(DefinitionHint::Routine);
    }
    let mut after = chain_end;
    while after < chars.len() && chars[after].is_whitespace() {
        after += 1;
    }
    if chars.get(after) == Some(&'(') {
        return Some(DefinitionHint::Function);
    }
    if matches!(
        keyword.as_str(),
        "FROM" | "JOIN" | "UPDATE" | "INTO" | "TABLE" | "VIEW" | "TRUNCATE" | "REFERENCES"
    ) {
        return Some(DefinitionHint::Relation);
    }
    None
}

/// Extracts the possibly qualified identifier under the caret, plus a hint
/// from the surrounding SQL (`EXEC dbo.sp_x` → routine, `FROM dbo.t` →
/// relation, `dbo.fn(` → function). Mirrors `extractDefinitionTarget` in the
/// reference renderer.
pub(super) fn definition_target_at(
    text: &str,
    position: Pos,
) -> Option<(Vec<String>, Option<DefinitionHint>)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let cursor = pos_to_char_index(text, position).min(chars.len());
    if definition_lex_state_blocks(&chars, cursor) {
        return None;
    }
    let mut line_start = cursor;
    while line_start > 0 && chars[line_start - 1] != '\n' {
        line_start -= 1;
    }
    let mut line_end = cursor;
    while line_end < chars.len() && chars[line_end] != '\n' {
        line_end += 1;
    }

    let mut scan = line_start;
    while scan < line_end {
        if definition_piece_start(chars[scan])
            && let Some((start, end, pieces)) = parse_definition_chain(&chars, scan, line_end)
        {
            if cursor >= start && cursor <= end {
                if pieces.is_empty()
                    || pieces.len() > 4
                    || pieces.first().is_some_and(|piece| piece.is_empty())
                    || pieces.last().is_some_and(|piece| piece.is_empty())
                    || pieces
                        .iter()
                        .any(|piece| piece.starts_with('@') || piece.starts_with('#'))
                {
                    return None;
                }
                let hint = definition_hint_at(&chars, line_start, start, end);
                return Some((pieces, hint));
            }
            scan = end.max(scan + 1);
            continue;
        }
        scan += 1;
    }
    None
}

pub(super) fn resolve_definition_query(
    metadata: &Metadata,
    kind: ConnectionKind,
    parts: &[String],
) -> Option<DefinitionQuery> {
    let (database, schema, name) = match kind {
        ConnectionKind::Mssql => match parts {
            [name] => (metadata.current_database.clone(), None, name.clone()),
            [schema, name] => (
                metadata.current_database.clone(),
                Some(schema.clone()),
                name.clone(),
            ),
            [database, schema, name] => (
                Some(database.clone()),
                Some(if schema.is_empty() {
                    "dbo".to_string()
                } else {
                    schema.clone()
                }),
                name.clone(),
            ),
            _ => return None,
        },
        ConnectionKind::Mysql => match parts {
            [name] => (metadata.current_database.clone(), None, name.clone()),
            [database, name] => (Some(database.clone()), None, name.clone()),
            _ => return None,
        },
        ConnectionKind::Sqlite => {
            let name = parts.last()?.clone();
            (None, None, name)
        }
    };
    if name.is_empty()
        || database.as_deref() == Some("")
        || schema.as_deref() == Some("")
    {
        return None;
    }
    Some(DefinitionQuery {
        database,
        schema,
        name,
    })
}

pub(super) fn definition_text_matches(actual: Option<&str>, expected: Option<&str>) -> bool {
    match expected {
        Some(expected) => actual.is_some_and(|actual| actual.eq_ignore_ascii_case(expected)),
        None => true,
    }
}

pub(super) fn definition_rank(hint: Option<DefinitionHint>, kind: DefinitionObjectKind) -> u8 {
    match hint {
        Some(DefinitionHint::Routine) => match kind {
            DefinitionObjectKind::Procedure => 0,
            DefinitionObjectKind::Function => 1,
            DefinitionObjectKind::Table | DefinitionObjectKind::View => 2,
        },
        Some(DefinitionHint::Function) => match kind {
            DefinitionObjectKind::Function => 0,
            DefinitionObjectKind::Procedure => 1,
            DefinitionObjectKind::Table | DefinitionObjectKind::View => 2,
        },
        Some(DefinitionHint::Relation) => match kind {
            DefinitionObjectKind::Table => 0,
            DefinitionObjectKind::View => 1,
            DefinitionObjectKind::Function => 2,
            DefinitionObjectKind::Procedure => 3,
        },
        None => match kind {
            DefinitionObjectKind::Table => 0,
            DefinitionObjectKind::View => 1,
            DefinitionObjectKind::Procedure | DefinitionObjectKind::Function => 2,
        },
    }
}

pub(super) fn find_definition(
    metadata: &Metadata,
    kind: ConnectionKind,
    parts: &[String],
    hint: Option<DefinitionHint>,
) -> Option<DefinitionTarget> {
    let query = resolve_definition_query(metadata, kind, parts)?;
    let mut candidates: Vec<(u8, bool, DefinitionTarget)> = Vec::new();
    let mut add_table = |table: &TableMeta, object_kind: DefinitionObjectKind| {
        if !table.name.eq_ignore_ascii_case(&query.name)
            || !definition_text_matches(table.database.as_deref(), query.database.as_deref())
            || !definition_text_matches(table.schema.as_deref(), query.schema.as_deref())
        {
            return;
        }
        let is_dbo = kind == ConnectionKind::Mssql
            && table
                .schema
                .as_deref()
                .is_some_and(|schema| schema.eq_ignore_ascii_case("dbo"));
        candidates.push((
            definition_rank(hint, object_kind),
            is_dbo,
            DefinitionTarget::Table(TableRef {
                database: table.database.clone(),
                schema: table.schema.clone(),
                name: table.name.clone(),
            }),
        ));
    };
    for table in &metadata.tables {
        add_table(table, DefinitionObjectKind::Table);
    }
    for view in &metadata.views {
        add_table(view, DefinitionObjectKind::View);
    }
    for routine in &metadata.routines {
        if !routine.name.eq_ignore_ascii_case(&query.name)
            || !definition_text_matches(routine.database.as_deref(), query.database.as_deref())
            || !definition_text_matches(routine.schema.as_deref(), query.schema.as_deref())
        {
            continue;
        }
        let object_kind = match routine.kind {
            RoutineKind::Procedure => DefinitionObjectKind::Procedure,
            RoutineKind::Function => DefinitionObjectKind::Function,
        };
        let is_dbo = kind == ConnectionKind::Mssql
            && routine
                .schema
                .as_deref()
                .is_some_and(|schema| schema.eq_ignore_ascii_case("dbo"));
        candidates.push((
            definition_rank(hint, object_kind),
            is_dbo,
            DefinitionTarget::Routine(RoutineRef {
                database: routine.database.clone(),
                schema: routine.schema.clone(),
                name: routine.name.clone(),
                kind: routine.kind,
            }),
        ));
    }
    candidates.sort_by_key(|(rank, is_dbo, _)| (*rank, !*is_dbo));
    if let Some((_, _, target)) = candidates.into_iter().next() {
        return Some(target);
    }

    if hint == Some(DefinitionHint::Routine) {
        return None;
    }
    // A bare column name resolves to its table, as before.
    let mut tables: Vec<&TableMeta> = metadata
        .tables
        .iter()
        .filter(|table| {
            table
                .columns
                .iter()
                .any(|column| column.name.eq_ignore_ascii_case(&query.name))
        })
        .collect();
    tables.sort_by_key(|table| {
        (
            !definition_text_matches(table.database.as_deref(), query.database.as_deref()),
            !definition_text_matches(table.schema.as_deref(), query.schema.as_deref()),
        )
    });
    tables.first().map(|table| {
        DefinitionTarget::Table(TableRef {
            database: table.database.clone(),
            schema: table.schema.clone(),
            name: table.name.clone(),
        })
    })
}

