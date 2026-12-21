//! MySQL / MariaDB completion states and candidate lists derived from
//! `prd/MySQL_SYNTAX.md`.
//!
//! The detector tokenizes the raw text before the cursor (comments and string
//! literals are skipped by the tokenizer) and returns a clause id that
//! `core`/`engine` map to keywords, objects, columns or indexes. Every list
//! carries a short Chinese detail so the completion popup explains the option.

use super::core::completion_kind_priority;
use crate::dialect::Dialect;
use super::{CompletionCandidate, CompletionKind};

mod admin;
mod ddl;
mod dml;
mod states;

pub(crate) use states::{
    is_mysql_column_clause, is_mysql_table_clause, mysql_alter_target_table, mysql_clause,
    mysql_create_table_columns, mysql_describe_target_table, mysql_handler_target_table,
    mysql_index_target_table, mysql_load_target_table, mysql_opens_on_comma,
    mysql_opens_on_equals, mysql_opens_on_open_paren, mysql_opens_on_space,
    mysql_partition_target_table, mysql_referenced_table, mysql_table_statement_target,
    mysql_trigger_target_table,
};
pub(crate) use mysql_candidates as candidates;

/// True when `before` ends inside a MySQL line comment (`# ...` or `-- ...`
/// where `--` is followed by whitespace/control/end).
pub(crate) fn mysql_in_line_comment(before: &str) -> bool {
    let chars: Vec<char> = before.chars().collect();
    let mut i = 0usize;
    let mut in_line = false;
    while i < chars.len() {
        let c = chars[i];
        if in_line {
            if c == '\n' {
                in_line = false;
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' => {
                let quote = c;
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 2;
                        continue;
                    }
                    if chars[i] == quote {
                        if i + 1 < chars.len() && chars[i + 1] == quote {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            '`' => {
                i += 1;
                while i < chars.len() {
                    if chars[i] == '`' {
                        if i + 1 < chars.len() && chars[i + 1] == '`' {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            '-' if i + 1 < chars.len()
                && chars[i + 1] == '-'
                && chars
                    .get(i + 2)
                    .map(|next| next.is_whitespace() || next.is_control())
                    .unwrap_or(true) =>
            {
                in_line = true;
                i += 2;
            }
            '/' if i + 1 < chars.len() && chars[i + 1] == '*' => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
            }
            '#' => {
                in_line = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    in_line
}

/// Replace MySQL string literals and comments with spaces while preserving
/// byte offsets and backtick identifiers. Executable comments (`/*! ... */`)
/// keep their body because MySQL executes it. Used for the fallback clause
/// scanner and table-name extraction, where double-quoted MySQL strings must
/// be ignored.
pub(crate) fn mysql_mask_text(input: &str) -> String {
    let mut bytes = input.as_bytes().to_vec();
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let blank = |bytes: &mut Vec<u8>, start: usize, end: usize| {
        for slot in bytes.iter_mut().take(end).skip(start) {
            if *slot != b'\n' && *slot != b'\r' {
                *slot = b' ';
            }
        }
    };
    let mut i = 0usize;
    let mut in_exec_comment = false;
    while i < chars.len() {
        let (byte, c) = chars[i];
        if in_exec_comment && c == '*' && chars.get(i + 1).is_some_and(|(_, next)| *next == '/') {
            blank(&mut bytes, byte, chars[i + 1].0 + 1);
            in_exec_comment = false;
            i += 2;
            continue;
        }
        match c {
            '\'' | '"' => {
                let quote = c;
                let start = byte;
                let mut cursor = i + 1;
                while cursor < chars.len() {
                    let current = chars[cursor].1;
                    if current == '\\' && cursor + 1 < chars.len() {
                        cursor += 2;
                        continue;
                    }
                    if current == quote {
                        if cursor + 1 < chars.len() && chars[cursor + 1].1 == quote {
                            cursor += 2;
                            continue;
                        }
                        cursor += 1;
                        break;
                    }
                    cursor += 1;
                }
                let end = if cursor < chars.len() {
                    chars[cursor].0
                } else {
                    input.len()
                };
                blank(&mut bytes, start, end);
                i = cursor;
            }
            '`' => {
                i += 1;
                while i < chars.len() {
                    if chars[i].1 == '`' {
                        if i + 1 < chars.len() && chars[i + 1].1 == '`' {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            '#' => {
                let start = byte;
                while i < chars.len() && chars[i].1 != '\n' {
                    i += 1;
                }
                let end = if i < chars.len() { chars[i].0 } else { input.len() };
                blank(&mut bytes, start, end);
            }
            '-' if i + 1 < chars.len()
                && chars[i + 1].1 == '-'
                && chars
                    .get(i + 2)
                    .map(|(_, next)| next.is_whitespace() || next.is_control())
                    .unwrap_or(true) =>
            {
                let start = byte;
                i += 2;
                while i < chars.len() && chars[i].1 != '\n' {
                    i += 1;
                }
                let end = if i < chars.len() { chars[i].0 } else { input.len() };
                blank(&mut bytes, start, end);
            }
            '/' if i + 1 < chars.len() && chars[i + 1].1 == '*' => {
                if chars.get(i + 2).map(|(_, next)| *next) == Some('!') {
                    // `/*!80000 ... */` executable comment: blank only the
                    // marker and version digits, keep the SQL body.
                    let mut marker_end = i + 3;
                    while marker_end < chars.len() && chars[marker_end].1.is_ascii_digit() {
                        marker_end += 1;
                    }
                    let marker_end_byte = if marker_end < chars.len() {
                        chars[marker_end].0
                    } else {
                        input.len()
                    };
                    blank(&mut bytes, byte, marker_end_byte);
                    in_exec_comment = true;
                    i = marker_end;
                    continue;
                }
                let start = byte;
                i += 2;
                while i + 1 < chars.len() && !(chars[i].1 == '*' && chars[i + 1].1 == '/') {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
                let end = if i < chars.len() { chars[i].0 } else { input.len() };
                blank(&mut bytes, start, end);
            }
            _ => i += 1,
        }
    }
    String::from_utf8(bytes).unwrap_or_default()
}

/// True when `before` ends inside an unclosed executable comment `/*! ...`.
pub(crate) fn mysql_in_executable_comment(before: &str) -> bool {
    let chars: Vec<char> = before.chars().collect();
    let mut i = 0usize;
    let mut in_exec = false;
    while i < chars.len() {
        let c = chars[i];
        if in_exec && c == '*' && chars.get(i + 1) == Some(&'/') {
            in_exec = false;
            i += 2;
            continue;
        }
        match c {
            '\'' | '"' => {
                let quote = c;
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 2;
                        continue;
                    }
                    if chars[i] == quote {
                        if chars.get(i + 1) == Some(&quote) {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            '`' => {
                i += 1;
                while i < chars.len() {
                    if chars[i] == '`' {
                        if chars.get(i + 1) == Some(&'`') {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '-' if chars.get(i + 1) == Some(&'-')
                && chars
                    .get(i + 2)
                    .map(|next| next.is_whitespace() || next.is_control())
                    .unwrap_or(true) =>
            {
                i += 2;
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                if chars.get(i + 2) == Some(&'!') {
                    let mut marker_end = i + 3;
                    while marker_end < chars.len() && chars[marker_end].is_ascii_digit() {
                        marker_end += 1;
                    }
                    in_exec = true;
                    i = marker_end;
                    continue;
                }
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
            }
            _ => i += 1,
        }
    }
    in_exec
}

/// Detect completion inside an unclosed MySQL optimizer hint `/*+ ... */`.
pub(crate) fn mysql_optimizer_hint(before: &str) -> Option<&'static str> {
    let open = before.rfind("/*+")?;
    if before.rfind("*/").is_some_and(|close| close > open) {
        return None;
    }
    let content = &before[open + 3..];
    let last_open = content.rfind('(');
    let last_close = content.rfind(')');
    let inside_paren = last_open.is_some_and(|open| last_close.is_none_or(|close| close < open));
    if inside_paren {
        let open_pos = last_open.unwrap_or(0);
        let hint_name = content[..open_pos]
            .rsplit(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
            .find(|part| !part.is_empty())
            .unwrap_or("")
            .to_ascii_uppercase();
        let arg = &content[open_pos + 1..];
        if hint_name == "SET_VAR" {
            if arg.contains('=') {
                return Some("mysql-expression");
            }
            if arg.trim().is_empty() {
                return Some("mysql-set-variable");
            }
            if arg.ends_with(char::is_whitespace) {
                return Some("mysql-set-var-eq");
            }
            return Some("mysql-set-variable");
        }
        if matches!(hint_name.as_str(), "QB_NAME" | "RESOURCE_GROUP") {
            return Some(NO_SUGGEST);
        }
        if matches!(hint_name.as_str(), "SEMIJOIN" | "NO_SEMIJOIN") {
            return Some("mysql-optimizer-hint-semijoin");
        }
        if matches!(hint_name.as_str(), "SUBQUERY" | "NO_SUBQUERY") {
            return Some("mysql-optimizer-hint-subquery");
        }
        if matches!(
            hint_name.as_str(),
            "NO_MERGE"
                | "MERGE"
                | "SEMIJOIN"
                | "NO_SEMIJOIN"
                | "SUBQUERY"
                | "NO_SUBQUERY"
                | "BKA"
                | "NO_BKA"
                | "BNL"
                | "NO_BNL"
                | "HASH_JOIN"
                | "NO_HASH_JOIN"
                | "JOIN_ORDER"
                | "JOIN_PREFIX"
                | "JOIN_SUFFIX"
                | "INDEX_MERGE"
                | "NO_INDEX_MERGE"
                | "SKIP_SCAN"
                | "NO_SKIP_SCAN"
                | "INDEX"
                | "NO_INDEX"
                | "GROUP_INDEX"
                | "ORDER_INDEX"
                | "JOIN_INDEX"
                | "NO_ICP"
                | "NO_RANGE_OPTIMIZATION"
                | "NO_PREFETCH"
                | "NO_DERIVED_CONDITION_PUSHDOWN"
                | "DERIVED_CONDITION_PUSHDOWN"
        ) {
            return Some("mysql-optimizer-hint-table");
        }
        return Some("mysql-optimizer-hint-arg");
    }
    Some("mysql-optimizer-hint")
}

/// Detect a MySQL system-variable reference at the cursor
/// (`@@`, `@@session.`, `@@global.`, `@@sql_...`) and return the replacement
/// start plus the variable-name prefix to filter system variables.
pub(crate) fn mysql_system_variable_prefix(
    text: &str,
    start: usize,
    cursor: usize,
) -> Option<(usize, String)> {
    let prefix = text.get(start..cursor)?;
    if !prefix.starts_with("@@") {
        return None;
    }
    let after = &prefix[2..];
    let lower = after.to_ascii_lowercase();
    let value_offset = if lower.starts_with("session.") {
        2 + "session.".len()
    } else if lower.starts_with("global.") {
        2 + "global.".len()
    } else if lower.starts_with("local.") {
        2 + "local.".len()
    } else if after.contains('.') {
        return None;
    } else if matches!(lower.as_str(), "session" | "global" | "local") {
        return None;
    } else {
        2
    };
    let value_start = start + value_offset;
    if value_start > cursor || !text.is_char_boundary(value_start) {
        return None;
    }
    let needle = text.get(value_start..cursor)?.to_string();
    Some((value_start, needle))
}

pub(crate) const SHOW_VARIABLES_LIKE_CLAUSE: &str = "mysql-show-variables-like";

pub(crate) struct ShowVariablesLikeLiteral {
    pub needle: String,
    pub replace_start: usize,
    pub replace_end: usize,
}

struct MysqlLiteralSpan {
    quote_start: usize,
    content_start: usize,
    content_end: usize,
    closed_after: Option<usize>,
}

/// Detect a MySQL `SHOW [GLOBAL|SESSION] VARIABLES LIKE '<pattern>'` pattern
/// under the cursor, either while the quote is still open or immediately after
/// the closed literal. Returns the variable-name fragment to match and the byte
/// range that should be replaced so the surrounding quotes / `%` wildcards are
/// preserved.
pub(crate) fn mysql_show_variables_like(
    raw_before: &str,
    statement_start: usize,
) -> Option<ShowVariablesLikeLiteral> {
    let span = mysql_show_literal_span(raw_before)?;
    let tokens = tokenize(raw_before.get(..span.quote_start)?);
    let is_variables_show = match tokens.as_slice() {
        [Tok::Word(show), Tok::Word(scope), Tok::Word(variables), Tok::Word(like)] => {
            show == "SHOW"
                && matches!(scope.as_str(), "GLOBAL" | "SESSION")
                && variables == "VARIABLES"
                && like == "LIKE"
        }
        [Tok::Word(show), Tok::Word(variables), Tok::Word(like)] => {
            show == "SHOW" && variables == "VARIABLES" && like == "LIKE"
        }
        _ => false,
    };
    if !is_variables_show {
        return None;
    }
    let content = raw_before.get(span.content_start..span.content_end)?;
    let bytes = content.as_bytes();
    let mut fragment_end = bytes.len();
    while fragment_end > 0 && bytes[fragment_end - 1] == b'%' {
        fragment_end -= 1;
    }
    let before_fragment = content.get(..fragment_end)?;
    let fragment_start = before_fragment.rfind('%').map(|index| index + 1).unwrap_or(0);
    let needle = content.get(fragment_start..fragment_end)?.to_string();
    let content_start = statement_start + span.content_start;
    Some(ShowVariablesLikeLiteral {
        needle,
        replace_start: content_start + fragment_start,
        replace_end: content_start + fragment_end,
    })
}

fn mysql_show_literal_span(raw_before: &str) -> Option<MysqlLiteralSpan> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Normal,
        Single,
        Double,
        Backtick,
        Line,
        Block,
    }
    let chars: Vec<(usize, char)> = raw_before.char_indices().collect();
    let mut mode = Mode::Normal;
    let mut open_quote: Option<usize> = None;
    let mut last_closed: Option<MysqlLiteralSpan> = None;
    let mut index = 0usize;
    while index < chars.len() {
        let (byte, character) = chars[index];
        let next = chars.get(index + 1).copied();
        match mode {
            Mode::Normal => match character {
                '\'' | '"' => {
                    mode = if character == '\'' {
                        Mode::Single
                    } else {
                        Mode::Double
                    };
                    open_quote = Some(byte);
                    index += 1;
                }
                '`' => {
                    mode = Mode::Backtick;
                    index += 1;
                }
                '#' => {
                    mode = Mode::Line;
                    index += 1;
                }
                '-' if next.is_some_and(|(_, next)| next == '-')
                    && chars
                        .get(index + 2)
                        .map(|(_, next)| next.is_whitespace() || next.is_control())
                        .unwrap_or(true) =>
                {
                    mode = Mode::Line;
                    index += 2;
                }
                '/' if next.is_some_and(|(_, next)| next == '*') => {
                    mode = Mode::Block;
                    index += 2;
                }
                _ => index += 1,
            },
            Mode::Single | Mode::Double => {
                let quote = if mode == Mode::Single { '\'' } else { '"' };
                if character == '\\' && index + 1 < chars.len() {
                    index += 2;
                } else if character == quote {
                    if chars.get(index + 1).is_some_and(|(_, next)| *next == quote) {
                        index += 2;
                    } else {
                        let quote_start = open_quote.take()?;
                        last_closed = Some(MysqlLiteralSpan {
                            quote_start,
                            content_start: quote_start + 1,
                            content_end: byte,
                            closed_after: Some(byte + 1),
                        });
                        mode = Mode::Normal;
                        index += 1;
                    }
                } else {
                    index += 1;
                }
            }
            Mode::Backtick => {
                if character == '`' {
                    if chars.get(index + 1).is_some_and(|(_, next)| *next == '`') {
                        index += 2;
                    } else {
                        mode = Mode::Normal;
                        index += 1;
                    }
                } else {
                    index += 1;
                }
            }
            Mode::Line => {
                if character == '\n' {
                    mode = Mode::Normal;
                }
                index += 1;
            }
            Mode::Block => {
                if character == '*' && next.is_some_and(|(_, next)| next == '/') {
                    mode = Mode::Normal;
                    index += 2;
                } else {
                    index += 1;
                }
            }
        }
    }
    if matches!(mode, Mode::Single | Mode::Double) {
        let quote_start = open_quote?;
        return Some(MysqlLiteralSpan {
            quote_start,
            content_start: quote_start + 1,
            content_end: raw_before.len(),
            closed_after: None,
        });
    }
    let span = last_closed?;
    let after = raw_before.get(span.closed_after?..)?;
    after.trim().is_empty().then_some(span)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tok {
    Word(String),
    Open,
    Close,
    Comma,
    Eq,
    Dot,
    String,
    Other(char),
}

pub(crate) fn tokenize(text: &str) -> Vec<Tok> {
    let mut tokens = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut index = 0usize;
    let mut line_comment = false;
    let mut in_exec_comment = false;
    while index < chars.len() {
        let (_, character) = chars[index];
        if in_exec_comment && character == '*' && chars.get(index + 1).is_some_and(|(_, next)| *next == '/') {
            in_exec_comment = false;
            index += 2;
            continue;
        }
        if line_comment {
            if character == '\n' {
                line_comment = false;
            }
            index += 1;
            continue;
        }
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        // `#` starts a line comment in MySQL.
        if character == '#' {
            line_comment = true;
            index += 1;
            continue;
        }
        // `--` followed by whitespace/control (or end) starts a line comment.
        if character == '-'
            && chars.get(index + 1).is_some_and(|(_, next)| *next == '-')
            && chars
                .get(index + 2)
                .map(|(_, next)| next.is_whitespace() || next.is_control())
                .unwrap_or(true)
        {
            line_comment = true;
            index += 2;
            continue;
        }
        // Block comments (`/* ... */`, `/*! ... */`, `/*+ ... */`).
        if character == '/' && chars.get(index + 1).is_some_and(|(_, next)| *next == '*') {
            if chars.get(index + 2).is_some_and(|(_, next)| *next == '!') {
                let mut cursor = index + 3;
                while cursor < chars.len() && chars[cursor].1.is_ascii_digit() {
                    cursor += 1;
                }
                in_exec_comment = true;
                index = cursor;
                continue;
            }
            let mut cursor = index + 2;
            while cursor < chars.len() {
                if chars[cursor].1 == '*' && chars.get(cursor + 1).is_some_and(|(_, next)| *next == '/') {
                    cursor += 2;
                    break;
                }
                cursor += 1;
            }
            index = cursor;
            continue;
        }
        if character == '\'' || character == '"' {
            let quote = character;
            let mut cursor = index + 1;
            while cursor < chars.len() {
                let current = chars[cursor].1;
                if current == '\\' && cursor + 1 < chars.len() {
                    cursor += 2;
                    continue;
                }
                if current == quote {
                    if chars.get(cursor + 1).is_some_and(|(_, next)| *next == quote) {
                        cursor += 2;
                        continue;
                    }
                    cursor += 1;
                    break;
                }
                cursor += 1;
            }
            tokens.push(Tok::String);
            index = cursor;
            continue;
        }
        if character == '`' {
            // Backtick identifiers stay one Word token with the quotes kept so
            // a quoted `` `ON` `` never matches the ON keyword.
            let start_byte = chars[index].0;
            let mut cursor = index + 1;
            while cursor < chars.len() {
                if chars[cursor].1 == '`' {
                    if chars.get(cursor + 1).is_some_and(|(_, next)| *next == '`') {
                        cursor += 2;
                        continue;
                    }
                    cursor += 1;
                    break;
                }
                cursor += 1;
            }
            let end_byte = if cursor < chars.len() {
                chars[cursor].0
            } else {
                text.len()
            };
            tokens.push(Tok::Word(text[start_byte..end_byte].to_ascii_uppercase()));
            index = cursor;
            continue;
        }
        if character.is_alphanumeric() || matches!(character, '_' | '@' | '$') {
            let mut end = index + 1;
            while end < chars.len() {
                let next = chars[end].1;
                if next.is_alphanumeric() || matches!(next, '_' | '@' | '$') {
                    end += 1;
                } else {
                    break;
                }
            }
            let start_byte = chars[index].0;
            let end_byte = if end < chars.len() {
                chars[end].0
            } else {
                text.len()
            };
            tokens.push(Tok::Word(text[start_byte..end_byte].to_ascii_uppercase()));
            index = end;
            continue;
        }
        match character {
            '(' => tokens.push(Tok::Open),
            ')' => tokens.push(Tok::Close),
            ',' => tokens.push(Tok::Comma),
            '=' => tokens.push(Tok::Eq),
            '.' => tokens.push(Tok::Dot),
            _ => tokens.push(Tok::Other(character)),
        }
        index += 1;
    }
    tokens
}

pub(crate) fn is_word(token: &Tok, expected: &str) -> bool {
    matches!(token, Tok::Word(word) if word.eq_ignore_ascii_case(expected))
}

pub(crate) fn word(token: &Tok) -> Option<&str> {
    match token {
        Tok::Word(word) => Some(word.as_str()),
        _ => None,
    }
}

pub(crate) fn is_numeric_word(token: &Tok) -> bool {
    matches!(token, Tok::Word(word) if !word.is_empty() && word.chars().all(|c| c.is_ascii_digit()))
}

pub(crate) fn unmatched_opens(tokens: &[Tok]) -> Vec<usize> {
    let mut stack = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::Open => stack.push(index),
            Tok::Close => {
                stack.pop();
            }
            _ => {}
        }
    }
    stack
}

pub(crate) fn skip_closed_group(tokens: &[Tok], open: usize) -> Option<usize> {
    if !matches!(tokens.get(open), Some(Tok::Open)) {
        return None;
    }
    let mut depth = 0i32;
    for index in open..tokens.len() {
        match tokens[index] {
            Tok::Open => depth += 1,
            Tok::Close => {
                depth -= 1;
                if depth == 0 {
                    return Some(index + 1);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn skip_identifier(tokens: &[Tok], mut start: usize) -> Option<usize> {
    match tokens.get(start) {
        Some(Tok::Word(_)) => start += 1,
        _ => return None,
    }
    loop {
        match (tokens.get(start), tokens.get(start + 1)) {
            (Some(Tok::Dot), Some(Tok::Word(_))) => start += 2,
            (Some(Tok::Dot), None) => {
                start += 1;
                break;
            }
            _ => break,
        }
    }
    Some(start)
}

pub(crate) fn first_word(tokens: &[Tok]) -> Option<&str> {
    tokens.iter().find_map(word)
}

pub(crate) fn last_word(tokens: &[Tok]) -> Option<&str> {
    tokens.iter().rev().find_map(word)
}

pub(crate) fn last_token_is_word(tokens: &[Tok], expected: &str) -> bool {
    tokens.last().is_some_and(|token| is_word(token, expected))
}

pub(crate) fn top_level_word_positions(tokens: &[Tok]) -> Vec<(usize, &str)> {
    let mut depth = 0i32;
    let mut result = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            _ if depth == 0 => {
                if let Some(word) = word(token) {
                    result.push((index, word));
                }
            }
            _ => {}
        }
    }
    result
}

pub(crate) fn top_level_word_index(tokens: &[Tok], expected: &str) -> Option<usize> {
    top_level_word_positions(tokens)
        .into_iter()
        .rev()
        .find(|(_, word)| *word == expected)
        .map(|(index, _)| index)
}

pub(crate) fn split_top_items(tokens: &[Tok]) -> Vec<Vec<Tok>> {
    let mut items = vec![Vec::new()];
    let mut depth = 0i32;
    for token in tokens {
        match token {
            Tok::Open => {
                depth += 1;
                items
                    .last_mut()
                    .expect("at least one item")
                    .push(token.clone());
            }
            Tok::Close => {
                depth -= 1;
                items
                    .last_mut()
                    .expect("at least one item")
                    .push(token.clone());
            }
            Tok::Comma if depth == 0 => items.push(Vec::new()),
            other => items
                .last_mut()
                .expect("at least one item")
                .push(other.clone()),
        }
    }
    items
}

pub(crate) fn current_item(items: &[Vec<Tok>]) -> &[Tok] {
    items.last().map(Vec::as_slice).unwrap_or(&[])
}

pub(crate) fn top_words(items: &[Vec<Tok>]) -> Vec<&str> {
    let mut words = Vec::new();
    let mut depth = 0i32;
    for token in current_item(items) {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            _ if depth == 0 => {
                if let Some(word) = word(token) {
                    words.push(word);
                }
            }
            _ => {}
        }
    }
    words
}

// ---------------------------------------------------------------------------
// Expression-context completion (CAST / CONVERT / EXTRACT / INTERVAL / CASE)
// ---------------------------------------------------------------------------

fn is_interval_unit_word(word: &str) -> bool {
    const UNITS: &[&str] = &[
        "MICROSECOND", "SECOND", "MINUTE", "HOUR", "DAY", "WEEK", "MONTH", "QUARTER", "YEAR",
        "SECOND_MICROSECOND", "MINUTE_MICROSECOND", "MINUTE_SECOND", "HOUR_MICROSECOND",
        "HOUR_SECOND", "HOUR_MINUTE", "DAY_MICROSECOND", "DAY_SECOND", "DAY_MINUTE", "DAY_HOUR",
        "YEAR_MONTH",
    ];
    UNITS.contains(&word.to_ascii_uppercase().as_str())
}

fn expr_word_is_incomplete(word: &str) -> bool {
    matches!(
        word.to_ascii_uppercase().as_str(),
        "AND" | "OR" | "XOR" | "NOT" | "IS" | "LIKE" | "REGEXP" | "RLIKE" | "IN" | "BETWEEN"
            | "WHEN" | "THEN" | "ELSE" | "CASE" | "DIV" | "MOD" | "BINARY" | "INTERVAL"
            | "COLLATE" | "AS" | "ON" | "USING" | "BY" | "SET" | "DISTINCT" | "ALL"
            | "EXISTS" | "ANY" | "SOME" | "ESCAPE" | "SEPARATOR"
    )
}

fn trailing_interval_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    let interval_idx = words.iter().rposition(|(_, w)| *w == "INTERVAL")?;
    let interval_pos = words[interval_idx].0;
    let after = &tokens[interval_pos + 1..];
    if after.is_empty() {
        return None;
    }
    let last_word = after.iter().rev().find_map(word)?;
    if is_interval_unit_word(last_word) {
        return None;
    }
    let last = after.last()?;
    let complete_value = matches!(last, Tok::Word(_) | Tok::String | Tok::Close);
    if complete_value {
        Some("mysql-interval-unit")
    } else {
        None
    }
}

fn cast_paren_clause(inner: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(inner);
    let &(as_pos, _) = words.iter().rev().find(|(_, w)| *w == "AS")?;
    let after = &inner[as_pos + 1..];
    if after.is_empty() {
        return Some("mysql-cast-type");
    }
    let after_words = top_level_word_positions(after);
    let last_word = after_words.last().map(|(_, w)| *w).unwrap_or("");
    if last_word == "SET" && after_words.iter().any(|(_, w)| *w == "CHARACTER") {
        return Some("mysql-charset-name");
    }
    if last_word == "CHARACTER" {
        return Some("mysql-database-character");
    }
    if matches!(last_word, "CHAR" | "BINARY" | "NCHAR")
        && matches!(after.last(), Some(Tok::Word(_)))
    {
        return Some("mysql-cast-char");
    }
    Some(NO_SUGGEST)
}

fn convert_paren_clause(inner: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(inner);
    if let Some(&(using_pos, _)) = words.iter().find(|(_, w)| *w == "USING") {
        let after = &inner[using_pos + 1..];
        if after.is_empty() {
            return Some("mysql-charset-name");
        }
        return None;
    }
    let items = split_top_items(inner);
    if items.len() >= 2 {
        let current = current_item(&items);
        if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
            return Some("mysql-cast-type");
        }
    }
    None
}

fn extract_paren_clause(inner: &[Tok]) -> Option<&'static str> {
    if inner.is_empty() {
        return Some("mysql-extract-unit");
    }
    let words = top_level_word_positions(inner);
    if words.iter().any(|(_, w)| *w == "FROM") {
        return Some("mysql-expression");
    }
    let first_word = words.first().map(|(_, w)| *w)?;
    if is_interval_unit_word(first_word) {
        return Some("mysql-extract-from");
    }
    Some(NO_SUGGEST)
}

fn case_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    let mut active_cases: Vec<usize> = Vec::new();
    for (index, &(_, word)) in words.iter().enumerate() {
        match word {
            "CASE" => active_cases.push(index),
            "END" => {
                active_cases.pop();
            }
            _ => {}
        }
    }
    let &case_index = active_cases.last()?;
    let case_pos = words[case_index].0;
    let after = &tokens[case_pos + 1..];
    if after.is_empty() {
        return Some("mysql-case-when");
    }
    let after_words = top_level_word_positions(after);
    let last_when = after_words.iter().rposition(|(_, w)| *w == "WHEN");
    let last_then = after_words.iter().rposition(|(_, w)| *w == "THEN");
    let last_else = after_words.iter().rposition(|(_, w)| *w == "ELSE");
    let branch = match (last_then, last_else) {
        (Some(then), Some(els)) if then > els => Some((then, "then")),
        (Some(_), Some(els)) => Some((els, "else")),
        (Some(then), None) => Some((then, "then")),
        (None, Some(els)) => Some((els, "else")),
        (None, None) => None,
    };
    match branch {
        None => {
            if last_when.is_none() {
                let last = after.last()?;
                return match last {
                    Tok::Word(w) if expr_word_is_incomplete(w) => None,
                    Tok::Word(_) | Tok::String | Tok::Close => Some("mysql-case-when"),
                    _ => None,
                };
            }
            let last = after.last()?;
            match last {
                Tok::Word(w) if expr_word_is_incomplete(w) => None,
                Tok::Word(_) | Tok::String | Tok::Close => Some("mysql-case-then"),
                _ => None,
            }
        }
        Some((branch_index, _)) => {
            let branch_pos = after_words[branch_index].0;
            let body = &after[branch_pos + 1..];
            if body.is_empty() {
                return None;
            }
            let last = body.last()?;
            if let Tok::Word(w) = last
                && (expr_word_is_incomplete(w) || matches!(w.as_str(), "CASE" | "END"))
            {
                return None;
            }
            if matches!(
                last,
                Tok::Other('+' | '-' | '*' | '/' | '%' | '=' | '<' | '>' | '!' | '&' | '|' | '^' | ',')
            ) {
                return None;
            }
            Some("mysql-case-tail")
        }
    }
}

fn paren_expression_clause(tokens: &[Tok], stack: &[usize]) -> Option<&'static str> {
    let open = *stack.last()?;
    let before_open = &tokens[..open];
    let func = last_word(before_open).unwrap_or("");
    let inner = &tokens[open + 1..];
    if stack.len() >= 2 {
        let parent_open = stack[stack.len() - 2];
        let parent_func = last_word(&tokens[..parent_open]).unwrap_or("");
        if matches!(parent_func, "CAST" | "CONVERT") {
            let between = &tokens[parent_open + 1..open];
            let type_position = if parent_func == "CAST" {
                top_level_word_positions(between)
                    .iter()
                    .any(|(_, word)| *word == "AS")
            } else {
                between.iter().any(|token| matches!(token, Tok::Comma))
            };
            if type_position {
                return Some(NO_SUGGEST);
            }
        }
    }
    if matches!(func, "SETVAL" | "NEXTVAL" | "PREVVAL") {
        return Some(NO_SUGGEST);
    }
    if func == "VALUES" && before_open.iter().any(|token| is_word(token, "UPDATE")) {
        return Some("mysql-values-columns");
    }
    if !func.is_empty()
        && matches!(inner.last(), Some(Tok::Word(word)) if matches!(word.as_str(), "DISTINCT" | "ALL"))
    {
        return Some("mysql-expression-columns");
    }
    match func {
        "CAST" => return cast_paren_clause(inner),
        "CONVERT" => return convert_paren_clause(inner),
        "EXTRACT" => return extract_paren_clause(inner),
        "GROUP_CONCAT" => {
            if let Some(clause) = group_concat_paren_clause(inner) {
                return Some(clause);
            }
        }
        "ANALYSE" if before_open.iter().any(|token| is_word(token, "PROCEDURE")) => {
            return Some("mysql-expression");
        }
        _ => {}
    }
    trailing_interval_clause(inner)
}

fn group_concat_paren_clause(inner: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(inner);
    if let Some(&(sep_pos, _)) = words.iter().rfind(|(_, word)| *word == "SEPARATOR") {
        let after = &inner[sep_pos + 1..];
        if after.is_empty() {
            return Some("mysql-string-value");
        }
        if matches!(after.last(), Some(Tok::String)) {
            return Some(NO_SUGGEST);
        }
        return Some("mysql-string-value");
    }
    if let Some(&(order_pos, _)) = words.iter().find(|(_, word)| *word == "ORDER") {
        let after_order = &inner[order_pos + 1..];
        if let Some(&(by_pos, _)) = top_level_word_positions(after_order)
            .iter()
            .find(|(_, word)| *word == "BY")
        {
            let after_by = &after_order[by_pos + 1..];
            if after_by.is_empty() {
                return None;
            }
            let last = after_by.last()?;
            if matches!(last, Tok::Word(_) | Tok::Close | Tok::String) {
                let last_word = last_word(after_by).unwrap_or("");
                if !matches!(
                    last_word,
                    "ORDER" | "BY" | "ASC_INCOMPLETE" | "DISTINCT"
                ) {
                    return Some("mysql-group-concat-order-tail");
                }
            }
            return None;
        }
    }
    if inner.is_empty() {
        return Some("mysql-expression");
    }
    match inner.last() {
        Some(Tok::Comma) => Some("mysql-expression"),
        Some(Tok::Word(_) | Tok::Close | Tok::String) => {
            let last = last_word(inner).unwrap_or("");
            if matches!(last, "DISTINCT" | "ALL" | "ORDER" | "BY") {
                None
            } else {
                Some("mysql-group-concat-tail")
            }
        }
        _ => None,
    }
}

/// Additional MySQL expression contexts that need dedicated completion states.
/// Called when the dialect clause scanner falls back to generic expressions.
pub(crate) fn mysql_expression_clause(before: &str) -> Option<&'static str> {
    let tokens = tokenize(before);
    if tokens.is_empty() {
        return None;
    }
    let stack = unmatched_opens(&tokens);
    if !stack.is_empty() {
        return paren_expression_clause(&tokens, &stack);
    }
    if let Some(clause) = trailing_interval_clause(&tokens) {
        return Some(clause);
    }
    if tokens.last().is_some_and(|token| is_word(token, "COLLATE")) {
        return Some("mysql-collation-name");
    }
    if tokens.last().is_some_and(|token| is_word(token, "ESCAPE")) {
        return Some("mysql-string-value");
    }
    if let Some(clause) = quantified_open_clause(&tokens) {
        return Some(clause);
    }
    if let Some(clause) = keyword_paren_open_clause(&tokens) {
        return Some(clause);
    }
    case_clause(&tokens)
}

fn keyword_paren_open_clause(tokens: &[Tok]) -> Option<&'static str> {
    let Tok::Word(last_word) = tokens.last()? else {
        return None;
    };
    if !matches!(last_word.as_str(), "IN" | "EXISTS") {
        return None;
    }
    let first = first_word(tokens)?;
    let query_context = matches!(
        first,
        "SELECT" | "WITH" | "TABLE" | "VALUES" | "INSERT" | "REPLACE" | "UPDATE" | "DELETE"
            | "DO" | "CALL" | "EXPLAIN"
    ) || top_level_word_positions(tokens)
        .iter()
        .any(|(_, word)| matches!(*word, "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "REPLACE"));
    if !query_context {
        return None;
    }
    let prev = tokens
        .len()
        .checked_sub(2)
        .and_then(|index| tokens.get(index))
        .and_then(word);
    if last_word == "IN" {
        if prev == Some("LOCK") {
            return None;
        }
        return Some("mysql-quantified-open");
    }
    // `DROP ... IF EXISTS` / `CREATE ... IF NOT EXISTS` modifiers are handled
    // by the DDL clause parser, not as `EXISTS (subquery)`.
    if prev == Some("IF") {
        return None;
    }
    if prev == Some("NOT") {
        let prev2 = tokens
            .len()
            .checked_sub(3)
            .and_then(|index| tokens.get(index))
            .and_then(word);
        if prev2 == Some("IF") {
            return None;
        }
    }
    Some("mysql-quantified-open")
}

fn quantified_open_clause(tokens: &[Tok]) -> Option<&'static str> {
    let last = tokens.last()?;
    let word = match last {
        Tok::Word(word) if matches!(word.as_str(), "ANY" | "SOME" | "ALL") => word.as_str(),
        _ => return None,
    };
    let _ = word;
    let prev = tokens.get(tokens.len().checked_sub(2)?)?;
    let is_operator = matches!(prev, Tok::Eq | Tok::Other('<' | '>' | '!'))
        || matches!(prev, Tok::Word(word) if matches!(word.as_str(), "LIKE" | "REGEXP"));
    if is_operator {
        return Some("mysql-quantified-open");
    }
    None
}

fn data_type_entries() -> Vec<CompletionCandidate> {
    candidate_list(DATA_TYPES, CompletionKind::Type)
}

fn keyword_entries(list: &[&'static str]) -> Vec<CompletionCandidate> {
    list.iter()
        .enumerate()
        .map(|(index, label)| {
            let mut item = CompletionCandidate::new(*label, CompletionKind::Keyword);
            item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            item.boost = 500 - (index as i32) * 3;
            item
        })
        .collect()
}

fn candidate_list(
    list: &[(&'static str, &'static str)],
    kind: CompletionKind,
) -> Vec<CompletionCandidate> {
    list.iter()
        .enumerate()
        .map(|(index, (label, detail))| {
            let mut item = CompletionCandidate::new(*label, kind);
            item.priority = Some(completion_kind_priority(kind));
            item.detail = Some((*detail).to_string());
            item.boost = 500 - (index as i32) * 3;
            item
        })
        .collect()
}

fn option_list(list: &[(&'static str, &'static str)]) -> Vec<CompletionCandidate> {
    candidate_list(list, CompletionKind::Keyword)
}

fn variable_option_list(list: &[(&'static str, &'static str)]) -> Vec<CompletionCandidate> {
    candidate_list(list, CompletionKind::Variable)
        .into_iter()
        .zip(list.iter())
        .map(|(mut item, (label, _))| {
            item.insert_text = Some((*label).to_string());
            item
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Candidate tables (see prd/MySQL_SYNTAX.md for the syntax behind each item)
// ---------------------------------------------------------------------------

pub(crate) const NO_SUGGEST: &str = "mysql-no-suggest";

const DATA_TYPES: &[(&str, &str)] = &[
    ("INT", "4 字节整数"),
    ("INTEGER", "INT 同义词"),
    ("TINYINT", "1 字节整数"),
    ("SMALLINT", "2 字节整数"),
    ("MEDIUMINT", "3 字节整数"),
    ("BIGINT", "8 字节整数"),
    ("BOOL", "TINYINT(1) 别名"),
    ("BOOLEAN", "TINYINT(1) 别名"),
    ("SERIAL", "BIGINT UNSIGNED NOT NULL AUTO_INCREMENT UNIQUE 别名"),
    ("DECIMAL", "定点数 DECIMAL(M,D)"),
    ("DEC", "DECIMAL 同义词"),
    ("NUMERIC", "DECIMAL 同义词"),
    ("FIXED", "DECIMAL 同义词"),
    ("FLOAT", "浮点数"),
    ("DOUBLE", "双精度浮点数"),
    ("REAL", "默认 DOUBLE"),
    ("BIT", "位类型 BIT(M)"),
    ("DATE", "日期"),
    ("DATETIME", "日期时间 DATETIME[(fsp)]"),
    ("TIMESTAMP", "时间戳 TIMESTAMP[(fsp)]"),
    ("TIME", "时间 TIME[(fsp)]"),
    ("YEAR", "年份 YEAR[(4)]"),
    ("CHAR", "定长字符串"),
    ("VARCHAR", "变长字符串 VARCHAR(M)"),
    ("BINARY", "定长二进制"),
    ("VARBINARY", "变长二进制"),
    ("TINYBLOB", "最多 255 字节二进制"),
    ("BLOB", "二进制大对象"),
    ("MEDIUMBLOB", "中等二进制大对象"),
    ("LONGBLOB", "长二进制大对象"),
    ("TINYTEXT", "最多 255 字节文本"),
    ("TEXT", "文本"),
    ("MEDIUMTEXT", "中等文本"),
    ("LONGTEXT", "长文本"),
    ("ENUM", "枚举 ENUM('a','b',...)"),
    ("SET", "集合 SET('a','b',...)"),
    ("JSON", "JSON 数据"),
    ("GEOMETRY", "空间几何"),
    ("POINT", "点"),
    ("LINESTRING", "线"),
    ("POLYGON", "多边形"),
    ("MULTIPOINT", "多点"),
    ("MULTILINESTRING", "多线"),
    ("MULTIPOLYGON", "多边形集合"),
    ("GEOMETRYCOLLECTION", "几何集合"),
    ("VECTOR", "向量类型（MySQL 9.x）"),
];

const CAST_TYPES: &[(&str, &str)] = &[
    ("BINARY", "BINARY[(N)] 二进制字符串"),
    ("CHAR", "CHAR[(N)] [CHARACTER SET charset]"),
    ("DATE", "DATE 日期"),
    ("DATETIME", "DATETIME[(fsp)] 日期时间"),
    ("DECIMAL", "DECIMAL[(M[,D])] 定点数"),
    ("DOUBLE", "DOUBLE 双精度浮点"),
    ("FLOAT", "FLOAT 单精度浮点"),
    ("JSON", "JSON 类型（MySQL 8）"),
    ("NCHAR", "NCHAR[(N)] 国家字符集字符串"),
    ("REAL", "REAL 实数"),
    ("SIGNED", "SIGNED [INTEGER] 有符号整数"),
    ("TIME", "TIME[(fsp)] 时间"),
    ("UNSIGNED", "UNSIGNED [INTEGER] 无符号整数"),
    ("YEAR", "YEAR 年份"),
];

const TABLE_ENGINES: &[(&str, &str)] = &[
    ("InnoDB", "默认事务引擎"),
    ("MyISAM", "非事务引擎"),
    ("MEMORY", "内存引擎"),
    ("CSV", "CSV 存储引擎"),
    ("ARCHIVE", "归档引擎"),
    ("BLACKHOLE", "黑洞引擎"),
    ("FEDERATED", "联邦引擎"),
    ("MRG_MYISAM", "MyISAM 合并表"),
    ("NDB", "NDB Cluster 引擎"),
    ("PERFORMANCE_SCHEMA", "性能模式引擎"),
];

const CHARSETS: &[(&str, &str)] = &[
    ("utf8mb4", "完整 Unicode（推荐）"),
    ("utf8mb3", "3 字节 UTF-8"),
    ("utf8", "utf8mb3 别名"),
    ("latin1", "Latin-1"),
    ("ascii", "ASCII"),
    ("binary", "二进制"),
    ("gbk", "简体中文 GBK"),
    ("gb2312", "简体中文 GB2312"),
    ("gb18030", "简体中文 GB18030"),
    ("big5", "繁体中文 Big5"),
    ("ujis", "日文 EUC-JP"),
    ("sjis", "日文 Shift-JIS"),
    ("euckr", "韩文 EUC-KR"),
    ("cp1250", "Windows 中欧"),
    ("cp1251", "Windows 西里尔"),
    ("cp1256", "Windows 阿拉伯"),
    ("cp1257", "Windows 波罗的"),
    ("cp850", "DOS 西欧"),
    ("cp866", "DOS 西里尔"),
    ("cp932", "Windows 日文"),
    ("hebrew", "希伯来"),
    ("greek", "希腊"),
    ("koi8r", "KOI8-R"),
    ("koi8u", "KOI8-U"),
    ("macce", "Mac 中欧"),
    ("macroman", "Mac 罗马"),
    ("swe7", "7-bit 瑞典"),
    ("tis620", "泰文 TIS-620"),
    ("utf16", "UTF-16"),
    ("utf16le", "UTF-16LE"),
    ("utf32", "UTF-32"),
];

const COLLATIONS: &[(&str, &str)] = &[
    ("utf8mb4_0900_ai_ci", "MySQL 8 默认，不区分大小写/重音"),
    ("utf8mb4_0900_as_cs", "区分大小写/重音"),
    ("utf8mb4_general_ci", "通用不区分大小写"),
    ("utf8mb4_unicode_ci", "Unicode 排序规则"),
    ("utf8mb4_unicode_520_ci", "Unicode 5.2.0 排序规则"),
    ("utf8mb4_bin", "二进制比较"),
    ("utf8mb3_general_ci", "utf8mb3 通用规则"),
    ("utf8_general_ci", "utf8 通用规则"),
    ("utf8_bin", "utf8 二进制比较"),
    ("latin1_swedish_ci", "latin1 默认规则"),
    ("latin1_general_ci", "latin1 通用规则"),
    ("latin1_bin", "latin1 二进制比较"),
    ("ascii_general_ci", "ASCII 通用规则"),
    ("ascii_bin", "ASCII 二进制比较"),
    ("binary", "二进制排序规则"),
    ("gbk_chinese_ci", "GBK 中文排序规则"),
    ("gbk_bin", "GBK 二进制比较"),
    ("gb18030_chinese_ci", "GB18030 中文排序规则"),
];

const SYSTEM_VARIABLES: &[(&str, &str)] = &[
    ("autocommit", "自动提交（ON|OFF|0|1）"),
    ("sql_mode", "SQL 模式"),
    ("sql_safe_updates", "安全更新模式"),
    ("foreign_key_checks", "外键检查开关"),
    ("unique_checks", "唯一键检查开关"),
    ("sql_auto_is_null", "NULL 自增判断"),
    ("sql_notes", "显示注释信息"),
    ("sql_warnings", "单行警告信息"),
    ("sql_quote_show_create", "SHOW CREATE 是否引用标识符"),
    ("time_zone", "时区"),
    ("system_time_zone", "系统时区"),
    ("lc_time_names", "日期月份/星期语言"),
    ("transaction_isolation", "事务隔离级别"),
    ("transaction_read_only", "事务只读"),
    ("max_execution_time", "SELECT 最大执行时间（毫秒）"),
    ("wait_timeout", "非交互连接超时"),
    ("interactive_timeout", "交互连接超时"),
    ("lock_wait_timeout", "元数据锁等待超时"),
    ("innodb_lock_wait_timeout", "InnoDB 行锁等待超时"),
    ("optimizer_switch", "优化器开关"),
    ("optimizer_search_depth", "优化器搜索深度"),
    ("optimizer_prune_level", "优化器剪枝级别"),
    ("sort_buffer_size", "每个连接排序缓冲区大小（SET_VAR 示例）"),
    ("character_set_client", "客户端字符集"),
    ("character_set_connection", "连接字符集"),
    ("character_set_results", "结果字符集"),
    ("collation_connection", "连接排序规则"),
    ("group_concat_max_len", "GROUP_CONCAT 最大长度"),
    ("cte_max_recursion_depth", "CTE 最大递归深度"),
    ("max_sp_recursion_depth", "存储过程最大递归深度"),
    ("sql_log_bin", "二进制日志开关"),
    ("binlog_format", "二进制日志格式"),
    ("read_only", "只读模式"),
    ("super_read_only", "超级只读模式"),
    ("gtid_mode", "GTID 模式"),
    ("enforce_gtid_consistency", "强制 GTID 一致性"),
    ("profiling", "性能分析开关"),
    ("profiling_history_size", "性能分析历史条数"),
    ("slow_query_log", "慢查询日志开关"),
    ("long_query_time", "慢查询阈值"),
    ("general_log", "通用日志开关"),
    ("last_insert_id", "最近插入 ID"),
    ("insert_id", "插入 ID"),
    ("rand_seed1", "随机种子 1"),
    ("rand_seed2", "随机种子 2"),
    ("default_storage_engine", "默认存储引擎"),
    ("default_week_format", "默认周格式"),
    ("div_precision_increment", "除法精度增量"),
    ("explicit_defaults_for_timestamp", "TIMESTAMP 显式默认值"),
    ("lower_case_table_names", "表名大小写策略"),
    ("max_connections", "最大连接数"),
    ("version", "服务器版本"),
    ("version_comment", "服务器版本说明"),
    ("hostname", "服务器主机名"),
    ("port", "监听端口"),
    ("datadir", "数据目录"),
    ("basedir", "安装目录"),
    ("max_allowed_packet", "最大数据包大小"),
    ("innodb_buffer_pool_size", "InnoDB 缓冲池大小"),
    ("innodb_buffer_pool_instances", "InnoDB 缓冲池实例数"),
    ("innodb_buffer_pool_chunk_size", "InnoDB 缓冲池块大小"),
    ("innodb_log_buffer_size", "InnoDB 日志缓冲区大小"),
    ("innodb_change_buffer_max_size", "InnoDB 变更缓冲区最大比例"),
    ("join_buffer_size", "每个连接连接缓冲区大小"),
    ("read_buffer_size", "顺序读取缓冲区大小"),
    ("read_rnd_buffer_size", "随机读取缓冲区大小"),
    ("key_buffer_size", "MyISAM 键缓冲区大小"),
    ("net_buffer_length", "网络缓冲区初始长度"),
    ("bulk_insert_buffer_size", "批量插入缓冲区大小"),
    ("character_set_server", "服务器默认字符集"),
    ("collation_server", "服务器默认排序规则"),
    ("sql_require_primary_key", "要求表必须有主键"),
];

const SET_KEYWORDS: &[(&str, &str)] = &[
    ("SESSION", "当前会话作用域"),
    ("GLOBAL", "全局作用域"),
    ("PERSIST", "持久化到 mysqld-auto.cnf"),
    ("PERSIST_ONLY", "仅持久化不立即生效"),
    ("NAMES", "设置 character_set_client/connection/results"),
    ("CHARACTER", "CHARACTER SET charset_name"),
    ("TRANSACTION", "事务特性"),
    ("ROLE", "启用角色"),
    ("PASSWORD", "设置账户密码"),
    ("DEFAULT", "DEFAULT ROLE"),
    ("RESOURCE", "RESOURCE GROUP"),
];

const USER_AUTH_OPTIONS: &[(&str, &str)] = &[
    ("IDENTIFIED BY", "IDENTIFIED BY 'auth_string'"),
    ("IDENTIFIED WITH", "IDENTIFIED WITH auth_plugin [BY 'auth_string']"),
    ("IDENTIFIED BY RANDOM PASSWORD", "生成随机密码"),
    ("REQUIRE", "TLS/SSL 要求"),
];

const EXPLAIN_FORMATS: &[(&str, &str)] = &[
    ("TRADITIONAL", "传统表格输出"),
    ("JSON", "JSON 输出"),
    ("TREE", "树形输出"),
];

const EXPLAIN_STATEMENTS: &[(&str, &str)] = &[
    ("SELECT", "EXPLAIN SELECT ..."),
    ("INSERT", "EXPLAIN INSERT ..."),
    ("REPLACE", "EXPLAIN REPLACE ..."),
    ("UPDATE", "EXPLAIN UPDATE ..."),
    ("DELETE", "EXPLAIN DELETE ..."),
    ("TABLE", "EXPLAIN TABLE ..."),
    ("ANALYZE", "EXPLAIN ANALYZE ..."),
    ("FORMAT", "EXPLAIN FORMAT = ..."),
    ("FOR", "EXPLAIN FOR CONNECTION id"),
];

const SHOW_KEYWORDS: &[(&str, &str)] = &[
    ("DATABASES", "SHOW DATABASES"),
    ("SCHEMAS", "SHOW SCHEMAS（同 DATABASES）"),
    ("TABLES", "SHOW TABLES"),
    ("FULL", "完整信息"),
    ("COLUMNS", "SHOW COLUMNS FROM tbl"),
    ("FIELDS", "SHOW FIELDS FROM tbl"),
    ("INDEX", "SHOW INDEX FROM tbl"),
    ("INDEXES", "SHOW INDEXES FROM tbl"),
    ("KEYS", "SHOW KEYS FROM tbl"),
    ("CREATE", "SHOW CREATE ..."),
    ("VARIABLES", "SHOW VARIABLES"),
    ("STATUS", "SHOW STATUS"),
    ("PROCESSLIST", "SHOW PROCESSLIST"),
    ("GRANTS", "SHOW GRANTS FOR user"),
    ("TRIGGERS", "SHOW TRIGGERS"),
    ("PROCEDURE", "SHOW PROCEDURE STATUS"),
    ("FUNCTION", "SHOW FUNCTION STATUS"),
    ("PROCEDURES", "SHOW PROCEDURE STATUS"),
    ("FUNCTIONS", "SHOW FUNCTION STATUS"),
    ("EVENTS", "SHOW EVENTS"),
    ("ENGINES", "SHOW ENGINES"),
    ("COLLATION", "SHOW COLLATION"),
    ("COLLATIONS", "SHOW COLLATIONS"),
    ("CHARACTER", "SHOW CHARACTER SET"),
    ("CHARSET", "SHOW CHARSET"),
    ("WARNINGS", "SHOW WARNINGS"),
    ("ERRORS", "SHOW ERRORS"),
    ("PRIVILEGES", "SHOW PRIVILEGES"),
    ("OPEN", "SHOW OPEN TABLES"),
    ("PROFILES", "SHOW PROFILES"),
    ("PROFILE", "SHOW PROFILE"),
    ("BINARY", "SHOW BINARY LOGS"),
    ("BINLOG", "SHOW BINLOG EVENTS"),
    ("RELAYLOG", "SHOW RELAYLOG EVENTS"),
    ("REPLICA", "SHOW REPLICA STATUS"),
    ("BUDGET_SPILL", "SHOW BUDGET_SPILL"),
    ("REPLICAS", "SHOW REPLICAS"),
    ("PLUGINS", "SHOW PLUGINS"),
    ("ENGINE", "SHOW ENGINE INNODB STATUS"),
    ("TABLE", "SHOW TABLE STATUS"),
    ("GLOBAL", "全局变量/状态"),
    ("SESSION", "会话变量/状态"),
    ("EXTENDED", "扩展信息"),
];

const SHOW_CREATE_OBJECTS: &[(&str, &str)] = &[
    ("DATABASE", "SHOW CREATE DATABASE db"),
    ("SCHEMA", "SHOW CREATE SCHEMA db"),
    ("TABLE", "SHOW CREATE TABLE tbl"),
    ("VIEW", "SHOW CREATE VIEW view"),
    ("PROCEDURE", "SHOW CREATE PROCEDURE sp"),
    ("FUNCTION", "SHOW CREATE FUNCTION fn"),
    ("TRIGGER", "SHOW CREATE TRIGGER trg"),
    ("EVENT", "SHOW CREATE EVENT ev"),
    ("USER", "SHOW CREATE USER user"),
];

const ALTER_DATABASE_OPTIONS: &[(&str, &str)] = &[
    ("DEFAULT", "DEFAULT CHARACTER SET / COLLATE"),
    ("CHARACTER SET", "CHARACTER SET [=] charset_name"),
    ("CHARSET", "CHARSET [=] charset_name"),
    ("COLLATE", "COLLATE [=] collation_name"),
    ("ENCRYPTION", "ENCRYPTION [=] 'Y' | 'N'"),
    ("READ ONLY", "READ ONLY = DEFAULT | 0 | 1"),
];

const TABLE_OPTIONS: &[(&str, &str)] = &[
    ("ENGINE", "存储引擎：ENGINE [=] InnoDB"),
    ("AUTO_INCREMENT", "自增起始值：AUTO_INCREMENT [=] 1000"),
    ("DEFAULT", "DEFAULT CHARACTER SET / COLLATE"),
    ("CHARACTER SET", "表默认字符集：CHARACTER SET [=] utf8mb4"),
    ("CHARSET", "CHARACTER SET 同义词"),
    ("COLLATE", "表默认排序规则"),
    ("COMMENT", "表注释：COMMENT [=] '...'"),
    ("ROW_FORMAT", "行格式：DEFAULT|DYNAMIC|FIXED|COMPRESSED|REDUNDANT|COMPACT"),
    ("KEY_BLOCK_SIZE", "InnoDB 压缩页大小"),
    ("COMPRESSION", "页压缩：'ZLIB' | 'LZ4' | 'NONE'"),
    ("DATA DIRECTORY", "数据目录：DATA DIRECTORY [=] '/path/'"),
    ("INDEX DIRECTORY", "索引目录：INDEX DIRECTORY [=] '/path/'"),
    ("ENCRYPTION", "表空间加密：'Y' | 'N'"),
    ("STATS_AUTO_RECALC", "统计信息自动重算：DEFAULT|0|1"),
    ("STATS_PERSISTENT", "统计信息持久化：DEFAULT|0|1"),
    ("STATS_SAMPLE_PAGES", "统计信息采样页数"),
    ("AVG_ROW_LENGTH", "平均行长度"),
    ("MAX_ROWS", "最大行数"),
    ("MIN_ROWS", "最小行数"),
    ("PACK_KEYS", "键压缩：DEFAULT|0|1"),
    ("DELAY_KEY_WRITE", "延迟键写入：0|1"),
    ("CHECKSUM", "校验和：0|1"),
    ("INSERT_METHOD", "插入方法：NO|FIRST|LAST"),
    ("UNION", "UNION = (tbl1, tbl2)"),
    ("TABLESPACE", "表空间"),
    ("ENGINE_ATTRIBUTE", "引擎属性：ENGINE_ATTRIBUTE [=] '...'"),
    (
        "SECONDARY_ENGINE_ATTRIBUTE",
        "二级引擎属性：SECONDARY_ENGINE_ATTRIBUTE [=] '...'",
    ),
    ("PARTITION", "PARTITION BY ..."),
];

const ROW_FORMATS: &[(&str, &str)] = &[
    ("DEFAULT", "默认行格式"),
    ("DYNAMIC", "动态行格式"),
    ("FIXED", "固定行格式"),
    ("COMPRESSED", "压缩行格式"),
    ("REDUNDANT", "冗余行格式"),
    ("COMPACT", "紧凑行格式"),
];

const COLUMN_OPTIONS: &[(&str, &str)] = &[
    ("NOT", "NOT NULL"),
    ("NULL", "允许 NULL"),
    ("DEFAULT", "默认值"),
    ("VISIBLE", "可见列"),
    ("INVISIBLE", "不可见列"),
    ("AUTO_INCREMENT", "自增列"),
    ("UNIQUE", "UNIQUE [KEY]"),
    ("PRIMARY", "PRIMARY KEY"),
    ("KEY", "KEY"),
    ("COMMENT", "列注释：COMMENT '...'"),
    ("COLLATE", "列排序规则"),
    ("CHARACTER", "CHARACTER SET charset"),
    ("COLUMN_FORMAT", "COLUMN_FORMAT FIXED|DYNAMIC|DEFAULT"),
    ("ENGINE_ATTRIBUTE", "ENGINE_ATTRIBUTE [=] '...'"),
    ("STORAGE", "STORAGE DISK|MEMORY"),
    ("SRID", "空间参考系 SRID n"),
    ("CHECK", "CHECK (expr) [[NOT] ENFORCED]"),
    ("REFERENCES", "REFERENCES tbl (col)"),
    ("GENERATED", "GENERATED ALWAYS AS (expr)"),
    ("AS", "AS (expr) 生成列"),
    ("ON", "ON UPDATE CURRENT_TIMESTAMP"),
    ("CONSTRAINT", "内联 CONSTRAINT"),
];

const CONSTRAINT_STARTERS: &[(&str, &str)] = &[
    ("PRIMARY", "PRIMARY KEY [index_type] (key_part)"),
    ("UNIQUE", "UNIQUE [INDEX|KEY] [name] (key_part)"),
    ("FOREIGN", "FOREIGN KEY [name] (key_part) REFERENCES tbl"),
    ("CHECK", "CHECK (expr) [[NOT] ENFORCED]"),
    ("CONSTRAINT", "CONSTRAINT [symbol] ..."),
    ("INDEX", "INDEX [name] [index_type] (key_part)"),
    ("KEY", "KEY 同 INDEX"),
    ("FULLTEXT", "FULLTEXT INDEX"),
    ("SPATIAL", "SPATIAL INDEX"),
];

const CONSTRAINT_KINDS: &[(&str, &str)] = &[
    ("PRIMARY KEY", "主键约束"),
    ("UNIQUE", "唯一约束"),
    ("FOREIGN KEY", "外键约束"),
    ("CHECK", "检查约束"),
];

const REFERENCE_ACTIONS: &[(&str, &str)] = &[
    ("RESTRICT", "拒绝删除/更新"),
    ("CASCADE", "级联删除/更新"),
    ("SET NULL", "置 NULL"),
    ("NO ACTION", "不采取动作"),
    ("SET DEFAULT", "置默认值（InnoDB 不支持）"),
];

const MATCH_TYPES: &[(&str, &str)] = &[
    ("FULL", "全匹配"),
    ("PARTIAL", "部分匹配"),
    ("SIMPLE", "简单匹配"),
];

const INDEX_USING_TYPES: &[(&str, &str)] = &[
    ("BTREE", "B-tree 索引"),
    ("HASH", "HASH 索引"),
];

const INDEX_OPTIONS: &[(&str, &str)] = &[
    ("USING", "USING { BTREE | HASH }"),
    ("KEY_BLOCK_SIZE", "KEY_BLOCK_SIZE [=] value"),
    ("WITH", "WITH PARSER parser_name"),
    ("COMMENT", "COMMENT '...'"),
    ("VISIBLE", "可见索引"),
    ("INVISIBLE", "不可见索引"),
    ("ENGINE_ATTRIBUTE", "ENGINE_ATTRIBUTE [=] '...'"),
    ("SECONDARY_ENGINE_ATTRIBUTE", "SECONDARY_ENGINE_ATTRIBUTE [=] '...'"),
    ("ALGORITHM", "ALGORITHM [=] DEFAULT|INPLACE|COPY"),
    ("LOCK", "LOCK [=] DEFAULT|NONE|SHARED|EXCLUSIVE"),
];

const ALGORITHM_VALUES: &[(&str, &str)] = &[
    ("DEFAULT", "默认算法"),
    ("INPLACE", "原地操作"),
    ("COPY", "复制表"),
];

const LOCK_VALUES: &[(&str, &str)] = &[
    ("DEFAULT", "默认锁策略"),
    ("NONE", "不加锁（并发 DML 允许）"),
    ("SHARED", "共享锁（并发读）"),
    ("EXCLUSIVE", "排他锁"),
];

const ALTER_TABLE_ACTIONS: &[(&str, &str)] = &[
    ("ADD", "添加列/索引/约束/分区"),
    ("ALTER", "ALTER COLUMN/INDEX/CHECK"),
    ("CHANGE", "CHANGE [COLUMN] old new column_definition"),
    ("MODIFY", "MODIFY [COLUMN] col column_definition"),
    ("DROP", "删除列/索引/约束/分区"),
    ("RENAME", "RENAME COLUMN/INDEX/TO"),
    ("CONVERT", "CONVERT TO CHARACTER SET charset"),
    ("ENGINE", "ENGINE [=] engine_name"),
    ("AUTO_INCREMENT", "AUTO_INCREMENT [=] n"),
    ("DEFAULT", "DEFAULT CHARACTER SET / COLLATE"),
    ("CHARACTER SET", "CHARACTER SET [=] charset"),
    ("CHARSET", "CHARSET [=] charset"),
    ("COLLATE", "COLLATE [=] collation"),
    ("COMMENT", "COMMENT [=] '...'"),
    ("ROW_FORMAT", "ROW_FORMAT = row_format"),
    ("KEY_BLOCK_SIZE", "KEY_BLOCK_SIZE [=] value"),
    ("ENCRYPTION", "ENCRYPTION [=] 'Y'|'N'"),
    ("COMPRESSION", "COMPRESSION [=] 'ZLIB'|'LZ4'|'NONE'"),
    ("DATA DIRECTORY", "DATA DIRECTORY [=] '/path/'"),
    ("INDEX DIRECTORY", "INDEX DIRECTORY [=] '/path/'"),
    ("STATS_AUTO_RECALC", "STATS_AUTO_RECALC [=] DEFAULT|0|1"),
    ("STATS_PERSISTENT", "STATS_PERSISTENT [=] DEFAULT|0|1"),
    ("STATS_SAMPLE_PAGES", "STATS_SAMPLE_PAGES [=] n"),
    ("AVG_ROW_LENGTH", "AVG_ROW_LENGTH [=] n"),
    ("MAX_ROWS", "MAX_ROWS [=] n"),
    ("MIN_ROWS", "MIN_ROWS [=] n"),
    ("PACK_KEYS", "PACK_KEYS [=] DEFAULT|0|1"),
    ("DELAY_KEY_WRITE", "DELAY_KEY_WRITE [=] 0|1"),
    ("CHECKSUM", "CHECKSUM [=] 0|1"),
    ("INSERT_METHOD", "INSERT_METHOD [=] NO|FIRST|LAST"),
    ("UNION", "UNION [=] (tbl_name, ...)"),
    ("TABLESPACE", "TABLESPACE [=] tablespace_name"),
    ("ENGINE_ATTRIBUTE", "ENGINE_ATTRIBUTE [=] '...'"),
    ("SECONDARY_ENGINE_ATTRIBUTE", "SECONDARY_ENGINE_ATTRIBUTE [=] '...'"),
    ("ALGORITHM", "ALGORITHM [=] DEFAULT|INPLACE|COPY"),
    ("LOCK", "LOCK [=] DEFAULT|NONE|SHARED|EXCLUSIVE"),
    ("FORCE", "FORCE 重建表"),
    ("ORDER", "ORDER BY col [ASC|DESC]"),
    ("ENABLE", "ENABLE KEYS"),
    ("DISABLE", "DISABLE KEYS"),
    ("DISCARD", "DISCARD TABLESPACE"),
    ("IMPORT", "IMPORT TABLESPACE"),
    ("PARTITION", "分区操作"),
    ("REMOVE", "REMOVE PARTITIONING"),
    ("COALESCE", "COALESCE PARTITION n"),
    ("REORGANIZE", "REORGANIZE PARTITION ... INTO (...)"),
    ("EXCHANGE", "EXCHANGE PARTITION ... WITH TABLE ..."),
    ("ANALYZE", "ANALYZE PARTITION ..."),
    ("CHECK", "CHECK PARTITION ..."),
    ("OPTIMIZE", "OPTIMIZE PARTITION ..."),
    ("REBUILD", "REBUILD PARTITION ..."),
    ("REPAIR", "REPAIR PARTITION ..."),
    ("TRUNCATE", "TRUNCATE PARTITION ..."),
    ("SECONDARY_ENGINE", "SECONDARY_ENGINE [=] engine_name"),
    ("SECONDARY_LOAD", "SECONDARY_LOAD"),
    ("SECONDARY_UNLOAD", "SECONDARY_UNLOAD"),
];

const ALTER_TABLE_ADD_KINDS: &[(&str, &str)] = &[
    ("COLUMN", "ADD [COLUMN] col column_definition"),
    ("CONSTRAINT", "ADD CONSTRAINT [symbol] ..."),
    ("INDEX", "ADD INDEX [name] (key_part)"),
    ("KEY", "ADD KEY 同 INDEX"),
    ("UNIQUE", "ADD UNIQUE [INDEX|KEY] [name] (key_part)"),
    ("FULLTEXT", "ADD FULLTEXT [INDEX|KEY] [name] (key_part)"),
    ("SPATIAL", "ADD SPATIAL [INDEX|KEY] [name] (key_part)"),
    ("PRIMARY", "ADD PRIMARY KEY (key_part)"),
    ("FOREIGN", "ADD FOREIGN KEY [name] (key_part) REFERENCES ..."),
    ("CHECK", "ADD CHECK (expr)"),
    ("PARTITION", "ADD PARTITION (partition_definition)"),
];

const ALTER_TABLE_DROP_KINDS: &[(&str, &str)] = &[
    ("COLUMN", "DROP [COLUMN] col_name"),
    ("INDEX", "DROP INDEX index_name"),
    ("KEY", "DROP KEY 同 INDEX"),
    ("PRIMARY", "DROP PRIMARY KEY"),
    ("FOREIGN", "DROP FOREIGN KEY fk_symbol"),
    ("CONSTRAINT", "DROP CONSTRAINT constraint_symbol"),
    ("CHECK", "DROP CHECK constraint_symbol"),
    ("PARTITION", "DROP PARTITION partition_names"),
    ("DEFAULT", "DROP DEFAULT"),
];

const ALTER_TABLE_ALTER_KINDS: &[(&str, &str)] = &[
    ("COLUMN", "ALTER [COLUMN] col SET DEFAULT/DROP DEFAULT/SET VISIBLE|INVISIBLE"),
    ("INDEX", "ALTER INDEX index_name VISIBLE|INVISIBLE"),
    ("CHECK", "ALTER CHECK constraint ENFORCED|NOT ENFORCED"),
    ("CONSTRAINT", "ALTER CONSTRAINT constraint ENFORCED|NOT ENFORCED"),
];

const ALTER_TABLE_RENAME_KINDS: &[(&str, &str)] = &[
    ("COLUMN", "RENAME COLUMN old_col TO new_col"),
    ("INDEX", "RENAME INDEX old_index TO new_index"),
    ("KEY", "RENAME KEY 同 INDEX"),
    ("TO", "RENAME TO new_tbl_name"),
    ("AS", "RENAME AS new_tbl_name"),
];

const PARTITION_KINDS: &[(&str, &str)] = &[
    ("HASH", "HASH (expr)"),
    ("KEY", "KEY (column_list)"),
    ("RANGE", "RANGE (expr) / RANGE COLUMNS (column_list)"),
    ("LIST", "LIST (expr) / LIST COLUMNS (column_list)"),
    ("LINEAR", "LINEAR HASH / LINEAR KEY"),
    ("COLUMNS", "RANGE/LIST COLUMNS (column_list)"),
];

const PARTITION_TAIL: &[(&str, &str)] = &[
    ("PARTITIONS", "PARTITIONS num"),
    ("SUBPARTITION", "SUBPARTITION BY ..."),
    ("PARTITION", "PARTITION partition_name ..."),
    ("ALGORITHM", "ALGORITHM = DEFAULT|1|2"),
];

const PARTITION_ACTIONS: &[(&str, &str)] = &[
    ("ADD PARTITION", "ADD PARTITION (partition_definition)"),
    ("DROP PARTITION", "DROP PARTITION partition_names"),
    ("TRUNCATE PARTITION", "TRUNCATE PARTITION { partition_names | ALL }"),
    ("COALESCE PARTITION", "COALESCE PARTITION number"),
    ("REORGANIZE PARTITION", "REORGANIZE PARTITION names INTO (definitions)"),
    ("EXCHANGE PARTITION", "EXCHANGE PARTITION name WITH TABLE tbl"),
    ("ANALYZE PARTITION", "ANALYZE PARTITION ..."),
    ("CHECK PARTITION", "CHECK PARTITION ..."),
    ("OPTIMIZE PARTITION", "OPTIMIZE PARTITION ..."),
    ("REBUILD PARTITION", "REBUILD PARTITION ..."),
    ("REPAIR PARTITION", "REPAIR PARTITION ..."),
    ("REMOVE PARTITIONING", "REMOVE PARTITIONING"),
];

const GRANT_PRIVILEGES: &[(&str, &str)] = &[
    ("ALL PRIVILEGES", "所有权限"),
    ("ALL", "ALL PRIVILEGES 简写"),
    ("ALTER", "修改表结构"),
    ("ALTER ROUTINE", "修改存储过程/函数"),
    ("CREATE", "创建数据库/表/索引"),
    ("CREATE ROUTINE", "创建存储过程/函数"),
    ("CREATE TEMPORARY TABLES", "创建临时表"),
    ("CREATE VIEW", "创建视图"),
    ("DELETE", "删除数据"),
    ("DROP", "删除对象"),
    ("EVENT", "事件调度器"),
    ("EXECUTE", "执行存储过程/函数"),
    ("FILE", "文件读写"),
    ("GRANT OPTION", "授予权限的权限"),
    ("INDEX", "索引"),
    ("INSERT", "插入数据"),
    ("LOCK TABLES", "锁定表"),
    ("PROCESS", "查看进程"),
    ("REFERENCES", "外键引用"),
    ("RELOAD", "重新加载"),
    ("REPLICATION CLIENT", "复制客户端"),
    ("REPLICATION SLAVE", "复制从库"),
    ("SELECT", "查询数据"),
    ("SHOW DATABASES", "查看数据库列表"),
    ("SHOW VIEW", "查看视图定义"),
    ("SHUTDOWN", "关闭服务器"),
    ("SUPER", "超级权限"),
    ("TRIGGER", "触发器"),
    ("UPDATE", "更新数据"),
    ("USAGE", "无权限占位"),
];

const GRANT_OBJECT_TYPES: &[(&str, &str)] = &[
    ("TABLE", "ON TABLE db.tbl"),
    ("FUNCTION", "ON FUNCTION db.fn"),
    ("PROCEDURE", "ON PROCEDURE db.sp"),
];

const ALTER_USER_OPTIONS: &[(&str, &str)] = &[
    ("IDENTIFIED BY", "修改密码：IDENTIFIED BY 'auth_string'"),
    ("IDENTIFIED WITH", "修改认证插件"),
    ("PASSWORD EXPIRE", "密码过期"),
    ("PASSWORD EXPIRE INTERVAL", "密码间隔过期"),
    ("PASSWORD EXPIRE NEVER", "密码永不过期"),
    ("PASSWORD EXPIRE DEFAULT", "使用默认密码过期"),
    ("PASSWORD HISTORY", "密码历史"),
    ("PASSWORD REUSE INTERVAL", "密码重用间隔"),
    ("PASSWORD REQUIRE CURRENT", "修改密码需当前密码"),
    ("ACCOUNT LOCK", "锁定账户"),
    ("ACCOUNT UNLOCK", "解锁账户"),
    ("REQUIRE", "TLS/SSL 要求"),
];

const EVENT_SCHEDULE: &[(&str, &str)] = &[
    ("AT", "AT timestamp [+ INTERVAL ...]"),
    ("EVERY", "EVERY interval [STARTS ...] [ENDS ...]"),
];

const INTERVAL_UNITS: &[(&str, &str)] = &[
    ("MICROSECOND", "微秒"),
    ("SECOND", "秒"),
    ("MINUTE", "分钟"),
    ("HOUR", "小时"),
    ("DAY", "天"),
    ("WEEK", "周"),
    ("MONTH", "月"),
    ("QUARTER", "季度"),
    ("YEAR", "年"),
    ("SECOND_MICROSECOND", "秒.微秒"),
    ("MINUTE_MICROSECOND", "分.微秒"),
    ("MINUTE_SECOND", "分:秒"),
    ("HOUR_MICROSECOND", "时.微秒"),
    ("HOUR_SECOND", "时:分:秒"),
    ("HOUR_MINUTE", "时:分"),
    ("DAY_MICROSECOND", "天.微秒"),
    ("DAY_SECOND", "天 时:分:秒"),
    ("DAY_MINUTE", "天 时:分"),
    ("DAY_HOUR", "天 时"),
    ("YEAR_MONTH", "年-月"),
];

const FLUSH_OPTIONS: &[(&str, &str)] = &[
    ("PRIVILEGES", "重新加载权限表"),
    ("TABLES", "关闭所有打开的表"),
    ("LOGS", "刷新日志"),
    ("BINARY LOGS", "刷新二进制日志"),
    ("ENGINE LOGS", "刷新引擎日志"),
    ("ERROR LOGS", "刷新错误日志"),
    ("GENERAL LOGS", "刷新通用日志"),
    ("SLOW LOGS", "刷新慢查询日志"),
    ("RELAY LOGS", "刷新中继日志"),
    ("HOSTS", "清空主机缓存"),
    ("STATUS", "重置状态变量"),
    ("USER_RESOURCES", "重置用户资源"),
    ("OPTIMIZER_COSTS", "重新加载优化器成本常量"),
];

const MAINTENANCE_OPTIONS: &[(&str, &str)] = &[
    ("FOR UPGRADE", "检查旧版本不兼容"),
    ("QUICK", "快速检查"),
    ("FAST", "快速检查（仅检查未正常关闭的表）"),
    ("MEDIUM", "中等检查"),
    ("EXTENDED", "扩展检查"),
    ("CHANGED", "仅检查已变更的表"),
];

const CHECKSUM_OPTIONS: &[(&str, &str)] = &[
    ("QUICK", "快速校验"),
    ("EXTENDED", "扩展校验"),
];

const REPAIR_OPTIONS: &[(&str, &str)] = &[
    ("QUICK", "快速修复"),
    ("EXTENDED", "扩展修复"),
    ("USE_FRM", "使用 .frm 重建"),
];

const LOAD_TAIL_OPTIONS: &[(&str, &str)] = &[
    ("REPLACE", "冲突时替换"),
    ("IGNORE", "冲突时忽略"),
    ("INTO", "INTO TABLE tbl_name"),
    ("CHARACTER SET", "CHARACTER SET charset_name"),
    ("FIELDS", "FIELDS/COLUMNS 分隔符选项"),
    ("COLUMNS", "COLUMNS 同 FIELDS"),
    ("LINES", "LINES 行分隔符选项"),
    ("IGNORE", "IGNORE number LINES"),
    ("SET", "SET col_name = expr"),
    ("ROWS", "ROWS IDENTIFIED BY '<tagname>'"),
    ("PARTITION", "PARTITION (partition_names)"),
];

const FIELDS_OPTIONS: &[(&str, &str)] = &[
    ("TERMINATED BY", "字段分隔符"),
    ("OPTIONALLY ENCLOSED BY", "可选包围符"),
    ("ENCLOSED BY", "包围符"),
    ("ESCAPED BY", "转义符"),
];

const LINES_OPTIONS: &[(&str, &str)] = &[
    ("STARTING BY", "行起始前缀"),
    ("TERMINATED BY", "行分隔符"),
];

const OPTIMIZER_HINTS: &[(&str, &str)] = &[
    ("MAX_EXECUTION_TIME", "SELECT 最大执行时间（毫秒）"),
    ("NO_MERGE", "禁止合并派生表/视图"),
    ("MERGE", "允许合并"),
    ("SEMIJOIN", "半连接策略"),
    ("NO_SEMIJOIN", "禁止半连接"),
    ("SUBQUERY", "子查询策略"),
    ("NO_SUBQUERY", "禁止子查询物化"),
    ("BKA", "批量键访问"),
    ("NO_BKA", "禁用 BKA"),
    ("BNL", "块嵌套循环"),
    ("NO_BNL", "禁用 BNL"),
    ("HASH_JOIN", "哈希连接"),
    ("NO_HASH_JOIN", "禁用哈希连接"),
    ("JOIN_ORDER", "指定连接顺序"),
    ("JOIN_PREFIX", "指定连接前缀"),
    ("JOIN_SUFFIX", "指定连接后缀"),
    ("INDEX_MERGE", "索引合并"),
    ("NO_INDEX_MERGE", "禁用索引合并"),
    ("NO_ICP", "禁用索引条件下推"),
    ("NO_RANGE_OPTIMIZATION", "禁用范围优化"),
    ("SKIP_SCAN", "跳过扫描"),
    ("NO_SKIP_SCAN", "禁用跳过扫描"),
    ("RESOURCE_GROUP", "资源组"),
    ("SET_VAR", "设置会话变量：SET_VAR(var = value)"),
    ("QB_NAME", "查询块名"),
    ("GROUP_INDEX", "GROUP BY 索引提示"),
    ("ORDER_INDEX", "ORDER BY 索引提示"),
    ("JOIN_INDEX", "JOIN 索引提示"),
    ("INDEX", "指定索引"),
    ("NO_INDEX", "禁用索引"),
    ("NO_PREFETCH", "禁用预取"),
    ("NO_DERIVED_CONDITION_PUSHDOWN", "禁止派生条件下推"),
    ("DERIVED_CONDITION_PUSHDOWN", "派生条件下推"),
];

const PROGRAM_STARTS: &[(&str, &str)] = &[
    ("SELECT", "查询"),
    ("INSERT", "插入"),
    ("UPDATE", "更新"),
    ("DELETE", "删除"),
    ("REPLACE", "替换"),
    ("SET", "赋值/设置"),
    ("DECLARE", "声明变量/条件/游标/处理器"),
    ("IF", "IF ... THEN ... END IF"),
    ("CASE", "CASE ... END CASE"),
    ("LOOP", "LOOP ... END LOOP"),
    ("REPEAT", "REPEAT ... UNTIL ... END REPEAT"),
    ("WHILE", "WHILE ... DO ... END WHILE"),
    ("BEGIN", "BEGIN ... END"),
    ("RETURN", "返回表达式"),
    ("SIGNAL", "抛出条件"),
    ("RESIGNAL", "重新抛出条件"),
    ("GET", "GET DIAGNOSTICS"),
    ("OPEN", "打开游标"),
    ("FETCH", "读取游标"),
    ("CLOSE", "关闭游标"),
    ("LEAVE", "跳出循环/块"),
    ("ITERATE", "继续循环"),
    ("DO", "执行表达式"),
    ("CALL", "调用存储过程"),
    ("START", "START TRANSACTION"),
    ("COMMIT", "提交"),
    ("ROLLBACK", "回滚"),
];

const HANDLER_ACTIONS: &[(&str, &str)] = &[
    ("CONTINUE", "CONTINUE HANDLER FOR ..."),
    ("EXIT", "EXIT HANDLER FOR ..."),
    ("UNDO", "UNDO HANDLER FOR ..."),
];

const CONDITION_VALUES: &[(&str, &str)] = &[
    ("SQLSTATE", "SQLSTATE [VALUE] 'sqlstate'"),
    ("SQLWARNING", "SQLWARNING"),
    ("NOT FOUND", "NOT FOUND"),
    ("SQLEXCEPTION", "SQLEXCEPTION"),
];

const FETCH_MODES: &[(&str, &str)] = &[
    ("NEXT", "下一行"),
    ("PRIOR", "上一行"),
    ("FIRST", "第一行"),
    ("LAST", "最后一行"),
    ("ABSOLUTE", "绝对位置 ABSOLUTE n"),
    ("RELATIVE", "相对位置 RELATIVE n"),
    ("FROM", "FROM cursor_name"),
];

const SIGNAL_ITEMS: &[(&str, &str)] = &[
    ("MESSAGE_TEXT", "消息文本"),
    ("MYSQL_ERRNO", "错误码"),
    ("SCHEMA_NAME", "数据库名"),
    ("TABLE_NAME", "表名"),
    ("COLUMN_NAME", "列名"),
    ("CONSTRAINT_NAME", "约束名"),
    ("CURSOR_NAME", "游标名"),
];

const XA_ACTIONS: &[(&str, &str)] = &[
    ("START", "XA START xid [JOIN|RESUME]"),
    ("BEGIN", "XA BEGIN xid [JOIN|RESUME]"),
    ("END", "XA END xid [SUSPEND [FOR MIGRATE]]"),
    ("PREPARE", "XA PREPARE xid"),
    ("COMMIT", "XA COMMIT xid [ONE PHASE]"),
    ("ROLLBACK", "XA ROLLBACK xid"),
    ("RECOVER", "XA RECOVER [CONVERT XID]"),
];

const CREATE_OBJECT_KEYWORDS: &[(&str, &str)] = &[
    ("TABLE", "CREATE TABLE [IF NOT EXISTS] tbl"),
    ("TEMPORARY", "CREATE TEMPORARY TABLE tbl"),
    ("VIEW", "CREATE [OR REPLACE] VIEW view AS select"),
    ("INDEX", "CREATE [UNIQUE|FULLTEXT|SPATIAL] INDEX idx ON tbl"),
    ("UNIQUE", "CREATE UNIQUE INDEX ..."),
    ("FULLTEXT", "CREATE FULLTEXT INDEX ..."),
    ("SPATIAL", "CREATE SPATIAL INDEX ..."),
    ("OR", "CREATE OR REPLACE ..."),
    ("ALGORITHM", "CREATE ALGORITHM = MERGE VIEW ..."),
    ("DEFINER", "CREATE DEFINER = user ..."),
    ("SQL", "CREATE SQL SECURITY DEFINER VIEW ..."),
    ("DATABASE", "CREATE DATABASE [IF NOT EXISTS] db"),
    ("SCHEMA", "CREATE SCHEMA 同 DATABASE"),
    ("PROCEDURE", "CREATE PROCEDURE sp_name (params)"),
    ("FUNCTION", "CREATE FUNCTION fn_name (params) RETURNS type"),
    ("TRIGGER", "CREATE TRIGGER name BEFORE|AFTER INSERT|UPDATE|DELETE ON tbl"),
    ("EVENT", "CREATE EVENT name ON SCHEDULE ... DO ..."),
    ("USER", "CREATE USER [IF NOT EXISTS] user"),
    ("ROLE", "CREATE ROLE [IF NOT EXISTS] role"),
    ("TABLESPACE", "CREATE [UNDO] TABLESPACE name"),
    ("UNDO", "CREATE UNDO TABLESPACE name"),
    ("SERVER", "CREATE SERVER name FOREIGN DATA WRAPPER ..."),
    ("LOGFILE", "CREATE LOGFILE GROUP name"),
    ("REFERENCE", "CREATE SPATIAL REFERENCE SYSTEM srid ..."),
    ("SEQUENCE", "CREATE SEQUENCE（MariaDB）"),
];

const ALTER_OBJECT_KEYWORDS: &[(&str, &str)] = &[
    ("TABLE", "ALTER TABLE tbl ..."),
    ("VIEW", "ALTER VIEW view ..."),
    ("DATABASE", "ALTER DATABASE db ..."),
    ("SCHEMA", "ALTER SCHEMA 同 DATABASE"),
    ("PROCEDURE", "ALTER PROCEDURE sp ..."),
    ("FUNCTION", "ALTER FUNCTION fn ..."),
    ("TRIGGER", "ALTER TRIGGER（MariaDB）"),
    ("EVENT", "ALTER EVENT ev ..."),
    ("USER", "ALTER USER user ..."),
    ("ROLE", "ALTER ROLE（部分版本）"),
    ("TABLESPACE", "ALTER TABLESPACE ts ..."),
    ("SERVER", "ALTER SERVER ..."),
    ("DEFINER", "ALTER DEFINER = ... VIEW ..."),
    ("ALGORITHM", "ALTER ALGORITHM = ... VIEW ..."),
    ("SQL", "ALTER SQL SECURITY ... VIEW ..."),
    ("INSTANCE", "ALTER INSTANCE ..."),
    ("LOGFILE", "ALTER LOGFILE GROUP ..."),
    ("REFERENCE", "ALTER SPATIAL REFERENCE SYSTEM ..."),
];

const DROP_OBJECT_KEYWORDS: &[(&str, &str)] = &[
    ("TABLE", "DROP TABLE [IF EXISTS] tbl"),
    ("TEMPORARY", "DROP TEMPORARY TABLE [IF EXISTS] tbl"),
    ("VIEW", "DROP VIEW [IF EXISTS] view"),
    ("INDEX", "DROP INDEX index_name ON tbl"),
    ("DATABASE", "DROP DATABASE [IF EXISTS] db"),
    ("SCHEMA", "DROP SCHEMA 同 DATABASE"),
    ("PROCEDURE", "DROP PROCEDURE [IF EXISTS] sp"),
    ("FUNCTION", "DROP FUNCTION [IF EXISTS] fn"),
    ("TRIGGER", "DROP TRIGGER [IF EXISTS] trg"),
    ("EVENT", "DROP EVENT [IF EXISTS] ev"),
    ("USER", "DROP USER [IF EXISTS] user"),
    ("ROLE", "DROP ROLE [IF EXISTS] role"),
    ("TABLESPACE", "DROP TABLESPACE ts"),
    ("SERVER", "DROP SERVER name"),
    ("LOGFILE", "DROP LOGFILE GROUP name"),
    ("REFERENCE", "DROP SPATIAL REFERENCE SYSTEM srid"),
    ("SEQUENCE", "DROP SEQUENCE（MariaDB）"),
];

const JOIN_TAIL: &[(&str, &str)] = &[
    ("JOIN", "INNER/CROSS JOIN"),
    ("INNER JOIN", "内连接"),
    ("LEFT JOIN", "左连接"),
    ("LEFT OUTER JOIN", "左外连接"),
    ("RIGHT JOIN", "右连接"),
    ("RIGHT OUTER JOIN", "右外连接"),
    ("CROSS JOIN", "交叉连接"),
    ("NATURAL JOIN", "自然连接"),
    ("STRAIGHT_JOIN", "按 FROM 顺序强制连接"),
    ("WHERE", "WHERE 条件"),
    ("GROUP BY", "分组"),
    ("HAVING", "分组过滤"),
    ("WINDOW", "命名窗口"),
    ("ORDER BY", "排序"),
    ("LIMIT", "限制行数"),
    ("UNION", "集合合并"),
    ("INTERSECT", "交集"),
    ("EXCEPT", "差集"),
    ("FOR UPDATE", "锁定读"),
    ("LOCK IN SHARE MODE", "共享锁旧语法"),
    ("PROCEDURE", "PROCEDURE ANALYSE(...)"),
    ("INTO", "SELECT ... INTO"),
];

const TABLE_SOURCE_TAIL: &[(&str, &str)] = &[
    ("PARTITION", "PARTITION (partition_names)"),
    ("USE INDEX", "USE INDEX (index_list)"),
    ("IGNORE INDEX", "IGNORE INDEX (index_list)"),
    ("FORCE INDEX", "FORCE INDEX (index_list)"),
];

const ORDER_TAIL: &[(&str, &str)] = &[
    ("ASC", "升序"),
    ("DESC", "降序"),
    ("LIMIT", "限制行数"),
    ("FOR UPDATE", "锁定读 FOR UPDATE"),
    ("LOCK IN SHARE MODE", "锁定读旧语法"),
    ("INTO", "SELECT ... INTO"),
    ("UNION", "UNION"),
    ("INTERSECT", "INTERSECT"),
    ("EXCEPT", "EXCEPT"),
];

const GROUP_TAIL: &[(&str, &str)] = &[
    ("ASC", "升序"),
    ("DESC", "降序"),
    ("WITH ROLLUP", "汇总行"),
    ("HAVING", "分组过滤"),
    ("WINDOW", "命名窗口"),
    ("ORDER BY", "排序"),
    ("LIMIT", "限制行数"),
    ("FOR UPDATE", "锁定读 FOR UPDATE"),
    ("LOCK IN SHARE MODE", "锁定读旧语法"),
    ("INTO", "SELECT ... INTO"),
    ("UNION", "UNION"),
    ("INTERSECT", "INTERSECT"),
    ("EXCEPT", "EXCEPT"),
];

const HAVING_TAIL: &[(&str, &str)] = &[
    ("HAVING", "分组过滤"),
    ("WINDOW", "命名窗口"),
    ("ORDER BY", "排序"),
    ("LIMIT", "限制行数"),
    ("FOR UPDATE", "锁定读 FOR UPDATE"),
    ("LOCK IN SHARE MODE", "锁定读旧语法"),
    ("INTO", "SELECT ... INTO"),
    ("UNION", "UNION"),
    ("INTERSECT", "INTERSECT"),
    ("EXCEPT", "EXCEPT"),
];

const LIMIT_TAIL: &[(&str, &str)] = &[
    ("OFFSET", "LIMIT count OFFSET offset"),
    ("FOR UPDATE", "锁定读 FOR UPDATE"),
    ("LOCK IN SHARE MODE", "锁定读旧语法"),
    ("INTO", "SELECT ... INTO"),
    ("UNION", "UNION"),
    ("INTERSECT", "INTERSECT"),
    ("EXCEPT", "EXCEPT"),
];

const SELECT_START: &[(&str, &str)] = &[
    ("SELECT", "查询"),
    ("WITH", "CTE"),
    ("TABLE", "TABLE tbl_name"),
    ("VALUES", "VALUES ROW(...)"),
];

const INSERT_AFTER_TARGET: &[(&str, &str)] = &[
    ("(", "列名列表 (col_name, ...)"),
    ("PARTITION", "PARTITION (partition_names)"),
    ("VALUES", "VALUES (...)"),
    ("VALUE", "VALUE (...)"),
    ("SET", "SET col_name = expr"),
    ("SELECT", "INSERT ... SELECT"),
    ("TABLE", "INSERT ... TABLE tbl"),
    ("WITH", "WITH cte AS (...) INSERT ..."),
];

const UPDATE_AFTER_TARGET: &[(&str, &str)] = &[
    ("SET", "SET assignment_list"),
    ("PARTITION", "PARTITION (partition_names)"),
    ("USE INDEX", "USE INDEX (index_list)"),
    ("IGNORE INDEX", "IGNORE INDEX (index_list)"),
    ("FORCE INDEX", "FORCE INDEX (index_list)"),
    ("JOIN", "JOIN 多表更新"),
    ("INNER JOIN", "INNER JOIN"),
    ("LEFT JOIN", "LEFT JOIN"),
    ("RIGHT JOIN", "RIGHT JOIN"),
    ("CROSS JOIN", "CROSS JOIN"),
    ("NATURAL JOIN", "NATURAL JOIN"),
    ("STRAIGHT_JOIN", "STRAIGHT_JOIN"),
];

const DELETE_AFTER_TABLE: &[(&str, &str)] = &[
    ("WHERE", "WHERE 条件"),
    ("ORDER BY", "ORDER BY ..."),
    ("LIMIT", "LIMIT row_count"),
    ("USING", "DELETE FROM t1 USING ..."),
    ("PARTITION", "PARTITION (partition_names)"),
];

const VIEW_CHECK_OPTIONS: &[(&str, &str)] = &[
    ("CHECK", "CHECK OPTION"),
    ("CASCADED", "CASCADED CHECK OPTION"),
    ("LOCAL", "LOCAL CHECK OPTION"),
];

const TABLE_DEF_START: &[(&str, &str)] = CONSTRAINT_STARTERS;

const FUNCTION_CHARACTERISTICS: &[(&str, &str)] = &[
    ("RETURNS", "RETURNS type"),
    ("COMMENT", "COMMENT 'string'"),
    ("LANGUAGE", "LANGUAGE SQL"),
    ("DETERMINISTIC", "DETERMINISTIC"),
    ("NOT", "NOT DETERMINISTIC"),
    ("CONTAINS SQL", "CONTAINS SQL"),
    ("NO SQL", "NO SQL"),
    ("READS SQL DATA", "READS SQL DATA"),
    ("MODIFIES SQL DATA", "MODIFIES SQL DATA"),
    ("SQL", "SQL SECURITY DEFINER|INVOKER"),
    ("BEGIN", "复合语句 BEGIN ... END"),
    ("RETURN", "函数体 RETURN expr"),
    ("SELECT", "返回结果集（存储过程）"),
];

const PROCEDURE_CHARACTERISTICS: &[(&str, &str)] = &[
    ("COMMENT", "COMMENT 'string'"),
    ("LANGUAGE", "LANGUAGE SQL"),
    ("DETERMINISTIC", "DETERMINISTIC"),
    ("NOT", "NOT DETERMINISTIC"),
    ("CONTAINS SQL", "CONTAINS SQL"),
    ("NO SQL", "NO SQL"),
    ("READS SQL DATA", "READS SQL DATA"),
    ("MODIFIES SQL DATA", "MODIFIES SQL DATA"),
    ("SQL", "SQL SECURITY DEFINER|INVOKER"),
    ("BEGIN", "复合语句 BEGIN ... END"),
    ("SELECT", "过程体 SELECT ..."),
    ("INSERT", "过程体 INSERT ..."),
    ("UPDATE", "过程体 UPDATE ..."),
    ("DELETE", "过程体 DELETE ..."),
    ("SET", "过程体 SET ..."),
    ("DECLARE", "过程体 DECLARE ..."),
    ("IF", "过程体 IF ... THEN ... END IF"),
    ("CASE", "过程体 CASE ... END CASE"),
    ("CALL", "过程体 CALL ..."),
];

const ROUTINE_PARAM_TAIL: &[(&str, &str)] = &[
    ("DEFAULT", "DEFAULT value（MariaDB）"),
];

const COLLATION_OPTION_VALUES: &[(&str, &str)] = &[
    ("DEFAULT", "默认统计行为"),
    ("0", "关闭"),
    ("1", "开启"),
];

const ENCRYPTION_VALUES: &[(&str, &str)] = &[
    ("'Y'", "启用加密"),
    ("'N'", "关闭加密"),
];

const PACK_KEYS_VALUES: &[(&str, &str)] = &[
    ("DEFAULT", "默认"),
    ("0", "不压缩"),
    ("1", "压缩"),
];

const CHECKSUM_TABLE_VALUES: &[(&str, &str)] = &[("0", "关闭"), ("1", "开启")];

const INSERT_METHOD_VALUES: &[(&str, &str)] = &[
    ("NO", "不允许插入"),
    ("FIRST", "插入第一个表"),
    ("LAST", "插入最后一个表"),
];

const ALTER_USER_TAIL: &[(&str, &str)] = &[
    ("REQUIRE", "TLS/SSL 要求"),
    ("WITH", "资源限制选项"),
    ("PASSWORD", "PASSWORD EXPIRE ..."),
    ("ACCOUNT", "ACCOUNT LOCK | UNLOCK"),
];

const ROLE_TAIL: &[(&str, &str)] = &[
    ("DEFAULT", "SET DEFAULT ROLE ..."),
    ("NONE", "SET ROLE NONE"),
    ("ALL", "SET ROLE ALL"),
    ("EXCEPT", "SET ROLE ALL EXCEPT role"),
    ("TO", "TO user"),
];

const HANDLER_ACTIONS_TAIL: &[(&str, &str)] = &[
    ("OPEN", "HANDLER tbl OPEN [AS alias]"),
    ("READ", "HANDLER tbl READ index {FIRST|NEXT|...}"),
    ("CLOSE", "HANDLER tbl CLOSE"),
];

const HANDLER_READ_MODES: &[(&str, &str)] = &[
    ("FIRST", "第一条"),
    ("NEXT", "下一条"),
    ("PREV", "上一条"),
    ("LAST", "最后一条"),
    ("=", "= (value_list)"),
    ("<=", "<= (value_list)"),
    (">=", ">= (value_list)"),
    ("<", "< (value_list)"),
    (">", "> (value_list)"),
];

const SHOW_LIKE_WHERE: &[(&str, &str)] = &[
    ("LIKE", "LIKE 'pattern'"),
    ("WHERE", "WHERE expr"),
];

const RESET_OPTIONS: &[(&str, &str)] = &[
    ("QUERY", "RESET QUERY CACHE"),
    ("MASTER", "RESET MASTER（旧称）"),
    ("REPLICA", "RESET REPLICA"),
    ("PERSIST", "RESET PERSIST var"),
];

const PURGE_OPTIONS: &[(&str, &str)] = &[
    ("BINARY", "PURGE BINARY LOGS"),
    ("MASTER", "PURGE MASTER LOGS（旧称）"),
];

const KILL_OPTIONS: &[(&str, &str)] = &[
    ("CONNECTION", "终止连接"),
    ("QUERY", "终止查询"),
];

const START_OPTIONS: &[(&str, &str)] = &[
    ("TRANSACTION", "START TRANSACTION"),
    ("REPLICA", "START REPLICA"),
    ("SLAVE", "START SLAVE（旧称）"),
    ("GROUP_REPLICATION", "START GROUP_REPLICATION"),
];

const STOP_OPTIONS: &[(&str, &str)] = &[
    ("REPLICA", "STOP REPLICA"),
    ("SLAVE", "STOP SLAVE（旧称）"),
    ("GROUP_REPLICATION", "STOP GROUP_REPLICATION"),
];

const TRANSACTION_AFTER_COMMIT: &[(&str, &str)] = &[
    ("WORK", "WORK"),
    ("AND", "AND [NO] CHAIN"),
    ("NO", "NO CHAIN / NO RELEASE"),
    ("RELEASE", "RELEASE"),
];

const TRANSACTION_AFTER_CHAIN: &[(&str, &str)] = &[
    ("NO", "NO RELEASE"),
    ("RELEASE", "RELEASE"),
];

const SAVEPOINT_TAIL: &[(&str, &str)] = &[("WORK", "WORK"), ("TO", "ROLLBACK TO [SAVEPOINT]")];

const CONVERT_TARGET: &[(&str, &str)] = &[("TO", "CONVERT TO CHARACTER SET charset")];

const INDEX_AFTER_NAME: &[(&str, &str)] = &[
    ("USING", "USING { BTREE | HASH }"),
    ("ON", "ON tbl_name (key_part, ...)"),
];

const TABLE_AFTER_DEFINITION: &[(&str, &str)] = &[
    ("ENGINE", "ENGINE [=] engine_name"),
    ("AUTO_INCREMENT", "AUTO_INCREMENT [=] n"),
    ("DEFAULT", "DEFAULT CHARACTER SET / COLLATE"),
    ("CHARACTER SET", "CHARACTER SET [=] charset"),
    ("CHARSET", "CHARSET [=] charset"),
    ("COLLATE", "COLLATE [=] collation"),
    ("COMMENT", "COMMENT [=] '...'"),
    ("ROW_FORMAT", "ROW_FORMAT [=] row_format"),
    ("PARTITION", "PARTITION BY ..."),
    ("AS", "AS select_statement"),
    ("SELECT", "CREATE TABLE ... AS SELECT"),
];

// ---------------------------------------------------------------------------
// Candidate lookup
// ---------------------------------------------------------------------------

/// Fixed candidates for MySQL-specific clause ids. `None` means the clause is
/// handled by the generic object/column paths in `core`/`engine`.
pub(crate) fn mysql_candidates(clause: &str, dialect: Option<Dialect>) -> Option<Vec<CompletionCandidate>> {
    let is_mariadb = matches!(dialect, Some(Dialect::MariaDb));
    let items = match clause {
        NO_SUGGEST => Vec::new(),
        "mysql-data-type" => data_type_entries(),
        "mysql-select-modifier" => keyword_entries(&[
            "ALL",
            "DISTINCT",
            "DISTINCTROW",
            "HIGH_PRIORITY",
            "STRAIGHT_JOIN",
            "SQL_SMALL_RESULT",
            "SQL_BIG_RESULT",
            "SQL_BUFFER_RESULT",
            "SQL_NO_CACHE",
            "SQL_CALC_FOUND_ROWS",
        ]),
        "mysql-select-start" => option_list(SELECT_START),
        "mysql-select-into" => keyword_entries(&["OUTFILE", "DUMPFILE", "@"]),
        "mysql-outfile-tail" => keyword_entries(&["CHARACTER SET", "FIELDS", "LINES"]),
        "mysql-outfile-option-tail" => keyword_entries(&[
            "CHARACTER SET",
            "FIELDS",
            "COLUMNS",
            "LINES",
            "TERMINATED BY",
            "ENCLOSED BY",
            "ESCAPED BY",
        ]),
        "mysql-character-set" => keyword_entries(&["SET", "CHARSET"]),
        "mysql-charset-name" => option_list(CHARSETS),
        "mysql-collation-name" => option_list(COLLATIONS),
        "mysql-collation-option" => option_list(COLLATION_OPTION_VALUES),
        "mysql-fields-option" => option_list(FIELDS_OPTIONS),
        "mysql-lines-option" => option_list(LINES_OPTIONS),
        "mysql-lines-or-fields" => keyword_entries(&["FIELDS", "COLUMNS", "LINES"]),
        "mysql-by" => keyword_entries(&["BY"]),
        "mysql-optionally-enclosed" => keyword_entries(&["ENCLOSED"]),
        "mysql-enclosed-by" => keyword_entries(&["BY"]),
        "mysql-escaped-by" => keyword_entries(&["BY"]),
        "mysql-terminated-by" => keyword_entries(&["BY"]),
        "mysql-starting-by" => keyword_entries(&["BY"]),
        "mysql-identifier-list" => Vec::new(),
        "mysql-from-after-source" => {
            let mut items = option_list(TABLE_SOURCE_TAIL);
            items.extend(option_list(JOIN_TAIL));
            items
        }
        "mysql-after-join-source" => option_list(JOIN_TAIL),
        "mysql-group-by" => keyword_entries(&["BY"]),
        "mysql-procedure-name" => keyword_entries(&["ANALYSE"]),
        "mysql-procedure-open" => keyword_entries(&["("]),
        "mysql-procedure-tail" => keyword_entries(&[
            "INTO",
            "FOR UPDATE",
            "LOCK IN SHARE MODE",
            "UNION",
            "INTERSECT",
            "EXCEPT",
        ]),
        "mysql-join-on" => keyword_entries(&["ON", "USING"]),
        "mysql-join-using-paren" => keyword_entries(&["("]),
        "mysql-join-using-columns" => Vec::new(),
        "mysql-join-inner" => keyword_entries(&["JOIN"]),
        "mysql-join-cross" => keyword_entries(&["JOIN"]),
        "mysql-join-left" | "mysql-join-right" => keyword_entries(&["OUTER", "JOIN"]),
        "mysql-join-after-outer" => keyword_entries(&["JOIN"]),
        "mysql-join-natural" => keyword_entries(&["JOIN", "LEFT", "RIGHT"]),
        "mysql-join-natural-left-right" => keyword_entries(&["OUTER", "JOIN"]),
        "mysql-join-natural-after-outer" => keyword_entries(&["JOIN"]),
        "mysql-index-hint-start" => keyword_entries(&["USE", "IGNORE", "FORCE"]),
        "mysql-index-hint-kind" => keyword_entries(&["INDEX", "KEY"]),
        "mysql-index-hint-after-type" => keyword_entries(&["FOR", "("]),
        "mysql-index-hint-for" => keyword_entries(&["JOIN", "ORDER BY", "GROUP BY"]),
        "mysql-index-hint-for-order" => keyword_entries(&["BY"]),
        "mysql-index-hint-for-group" => keyword_entries(&["BY"]),
        "mysql-index-hint-index" => Vec::new(),
        "mysql-index-hint-tail" => keyword_entries(&["USE", "IGNORE", "FORCE"]),
        "mysql-group-tail" => option_list(GROUP_TAIL),
        "mysql-group-with" => keyword_entries(&["ROLLUP"]),
        "mysql-order-tail" => option_list(ORDER_TAIL),
        "mysql-having-tail" => option_list(HAVING_TAIL),
        "mysql-query-tail" => keyword_entries(&[
            "ORDER BY",
            "LIMIT",
            "FOR UPDATE",
            "LOCK IN SHARE MODE",
            "INTO",
            "UNION",
            "INTERSECT",
            "EXCEPT",
        ]),
        "mysql-limit-tail" => option_list(LIMIT_TAIL),
        "mysql-limit-offset" => keyword_entries(&["OFFSET"]),
        "mysql-for-lock" => keyword_entries(&["UPDATE", "SHARE"]),
        "mysql-for-lock-tail" => keyword_entries(&["OF", "NOWAIT", "SKIP LOCKED"]),
        "mysql-for-lock-after-of" => keyword_entries(&["NOWAIT", "SKIP LOCKED"]),
        "mysql-for-lock-skip" => keyword_entries(&["LOCKED"]),
        "mysql-for-of-table" => Vec::new(),
        "mysql-lock-in" => keyword_entries(&["IN"]),
        "mysql-lock-share" => keyword_entries(&["SHARE"]),
        "mysql-lock-share-mode" => keyword_entries(&["MODE"]),
        "mysql-window-name" => Vec::new(),
        "mysql-window-after-name" => keyword_entries(&["AS"]),
        "mysql-window-spec" => keyword_entries(&["PARTITION BY", "ORDER BY", "ROWS", "RANGE"]),
        "mysql-window-order-tail" => {
            keyword_entries(&["ASC", "DESC", "ROWS", "RANGE"])
        }
        "mysql-window-frame" => keyword_entries(&[
            "BETWEEN",
            "UNBOUNDED PRECEDING",
            "CURRENT ROW",
        ]),
        "mysql-window-frame-bound" => keyword_entries(&[
            "UNBOUNDED PRECEDING",
            "CURRENT ROW",
            "<n> PRECEDING",
            "<n> FOLLOWING",
        ]),
        "mysql-window-frame-tail" => keyword_entries(&[
            "UNBOUNDED FOLLOWING",
            "CURRENT ROW",
            "<n> PRECEDING",
            "<n> FOLLOWING",
        ]),
        "mysql-window-frame-and" => keyword_entries(&["AND"]),
        "mysql-window-frame-current" => keyword_entries(&["ROW"]),
        "mysql-window-frame-unbounded" => keyword_entries(&["PRECEDING", "FOLLOWING"]),
        "mysql-window-frame-offset" => keyword_entries(&["PRECEDING", "FOLLOWING"]),
        "mysql-window-frame-complete" => keyword_entries(&["EXCLUDE"]),
        "mysql-window-exclude" => keyword_entries(&[
            "CURRENT ROW",
            "GROUP",
            "TIES",
            "NO OTHERS",
        ]),
        "mysql-set-tail" => keyword_entries(&[
            "ALL",
            "DISTINCT",
            "SELECT",
            "TABLE",
            "VALUES",
            "ORDER BY",
            "LIMIT",
            "INTO",
            "UNION",
            "INTERSECT",
            "EXCEPT",
        ]),
        "mysql-set-op-tail" => keyword_entries(&["ALL", "DISTINCT", "SELECT", "TABLE", "VALUES"]),
        "mysql-set-op-after" => keyword_entries(&["SELECT", "TABLE", "VALUES", "("]),
        "mysql-with-start" => keyword_entries(&["RECURSIVE"]),
        "mysql-with-rollup" => keyword_entries(&["ROLLUP", "CHECK", "CASCADED", "LOCAL"]),
        "mysql-with-check" => keyword_entries(&["CHECK"]),
        "mysql-with-check-option" => keyword_entries(&["OPTION"]),
        "mysql-with-check-kind" => keyword_entries(&["CHECK"]),
        "mysql-with-tail" => keyword_entries(&["ROLLUP", "CHECK", "CASCADED", "LOCAL"]),
        "mysql-cte-name" => Vec::new(),
        "mysql-cte-as" => keyword_entries(&["AS"]),
        "mysql-cte-open" => keyword_entries(&["("]),
        "mysql-cte-columns" => Vec::new(),
        "mysql-cte-tail" => keyword_entries(&["SELECT", "UPDATE", "DELETE", "INSERT", "REPLACE", "TABLE", "VALUES"]),
        "mysql-case-when" => keyword_entries(&["WHEN"]),
        "mysql-case-then" => keyword_entries(&["THEN"]),
        "mysql-case-tail" => keyword_entries(&["ELSE", "END", "WHEN"]),
        "mysql-cast-type" => candidate_list(CAST_TYPES, CompletionKind::Type),
        "mysql-cast-char" => keyword_entries(&["CHARACTER SET"]),
        "mysql-extract-unit" => option_list(INTERVAL_UNITS),
        "mysql-extract-from" => keyword_entries(&["FROM"]),
        "mysql-interval-unit" => option_list(INTERVAL_UNITS),
        "mysql-set-var-eq" => keyword_entries(&["="]),
        "mysql-set-boolean-value" => keyword_entries(&["ON", "OFF", "0", "1", "DEFAULT"]),
        "mysql-set-isolation-value" => keyword_entries(&[
            "READ UNCOMMITTED",
            "READ COMMITTED",
            "REPEATABLE READ",
            "SERIALIZABLE",
            "DEFAULT",
        ]),
        "mysql-set-binlog-format-value" => keyword_entries(&["ROW", "STATEMENT", "MIXED"]),
        "mysql-set-gtid-mode-value" => keyword_entries(&[
            "OFF",
            "OFF_PERMISSIVE",
            "ON_PERMISSIVE",
            "ON",
        ]),
        "mysql-set-sql-mode-value" => keyword_entries(&[
            "STRICT_TRANS_TABLES",
            "STRICT_ALL_TABLES",
            "ONLY_FULL_GROUP_BY",
            "NO_ZERO_IN_DATE",
            "NO_ZERO_DATE",
            "ERROR_FOR_DIVISION_BY_ZERO",
            "NO_ENGINE_SUBSTITUTION",
            "ANSI_QUOTES",
            "NO_BACKSLASH_ESCAPES",
            "PIPES_AS_CONCAT",
            "ALLOW_INVALID_DATES",
            "NO_UNSIGNED_SUBTRACTION",
            "NO_AUTO_VALUE_ON_ZERO",
            "IGNORE_SPACE",
            "PAD_CHAR_TO_FULL_LENGTH",
            "TRADITIONAL",
            "ANSI",
            "DEFAULT",
        ]),
        "mysql-optimizer-hint-table" => Vec::new(),
        "mysql-optimizer-hint-semijoin" => keyword_entries(&[
            "DUPSWEEDOUT",
            "FIRSTMATCH",
            "LOOSESCAN",
            "MATERIALIZATION",
        ]),
        "mysql-optimizer-hint-subquery" => {
            keyword_entries(&["INTOEXISTS", "MATERIALIZATION"])
        }
        "mysql-group-concat-tail" => keyword_entries(&["ORDER BY", "SEPARATOR"]),
        "mysql-group-concat-order-tail" => keyword_entries(&["ASC", "DESC", "SEPARATOR"]),
        "mysql-quantified-open" => keyword_entries(&["("]),
        // INSERT / REPLACE
        "mysql-insert-target" => keyword_entries(&["LOW_PRIORITY", "DELAYED", "HIGH_PRIORITY", "IGNORE", "INTO"]),
        "mysql-insert-target-only" => Vec::new(),
        "mysql-insert-after-table" => option_list(INSERT_AFTER_TARGET),
        "mysql-insert-after-partition" => keyword_entries(&["(", "VALUES", "VALUE", "SET", "SELECT", "TABLE", "WITH"]),
        "mysql-insert-columns" => Vec::new(),
        "mysql-insert-after-columns" => keyword_entries(&["VALUES", "VALUE", "SET", "SELECT", "TABLE", "WITH"]),
        "mysql-insert-values-start" => keyword_entries(&["("]),
        "mysql-insert-values-tail" => {
            let mut items = keyword_entries(&["ON DUPLICATE KEY UPDATE", "AS"]);
            if is_mariadb {
                items.extend(keyword_entries(&["RETURNING"]));
            }
            items
        }
        "mysql-insert-row-alias-tail" => {
            let mut items = keyword_entries(&["(", "ON DUPLICATE KEY UPDATE"]);
            if is_mariadb {
                items.extend(keyword_entries(&["RETURNING"]));
            }
            items
        }
        "mysql-insert-row-alias-columns-tail" => {
            let mut items = keyword_entries(&["ON DUPLICATE KEY UPDATE"]);
            if is_mariadb {
                items.extend(keyword_entries(&["RETURNING"]));
            }
            items
        }
        "mysql-insert-set-tail" => {
            let mut items = keyword_entries(&["AS", "ON DUPLICATE KEY UPDATE"]);
            if is_mariadb {
                items.extend(keyword_entries(&["RETURNING"]));
            }
            items
        }
        "mysql-insert-values-paren" => keyword_entries(&["("]),
        "mysql-on-duplicate" => keyword_entries(&["DUPLICATE"]),
        "mysql-on-duplicate-key" => keyword_entries(&["KEY"]),
        "mysql-on-duplicate-update" => keyword_entries(&["UPDATE"]),
        "mysql-as-row-alias" => Vec::new(),
        "mysql-returning" => Vec::new(),
        "mysql-replace-tail" => {
            if is_mariadb {
                keyword_entries(&["RETURNING"])
            } else {
                Vec::new()
            }
        }
        "mysql-replace-set-tail" => {
            if is_mariadb {
                keyword_entries(&["RETURNING"])
            } else {
                Vec::new()
            }
        }
        "mysql-insert-select-tail" => {
            let mut items = option_list(TABLE_SOURCE_TAIL);
            items.extend(option_list(JOIN_TAIL));
            items.extend(keyword_entries(&["RETURNING"]));
            items
        }
        "mysql-delete-returning-tail" => {
            let mut items = keyword_entries(&[
                "AND", "OR", "XOR", "GROUP BY", "HAVING", "WINDOW", "ORDER BY", "LIMIT",
                "FOR UPDATE", "LOCK IN SHARE MODE", "INTO", "UNION", "INTERSECT", "EXCEPT",
            ]);
            items.extend(keyword_entries(&["RETURNING"]));
            items
        }
        // UPDATE / DELETE
        "mysql-update-target" => keyword_entries(&["LOW_PRIORITY", "IGNORE"]),
        "mysql-update-after-table" => option_list(UPDATE_AFTER_TARGET),
        "mysql-assignment-operator" => keyword_entries(&[
            "=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=",
        ]),
        "mysql-set-operator" => keyword_entries(&["=", ":="]),
        "mysql-update-set-tail" => keyword_entries(&["WHERE", "ORDER BY", "LIMIT"]),
        "mysql-expression" => return None,
        "mysql-expression-columns" | "mysql-values-columns" | "mysql-grant-columns" => Vec::new(),
        "mysql-update-set-columns" => super::function_completions(Dialect::MySql)
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let mut item = CompletionCandidate::new(*label, CompletionKind::Function);
                item.priority = Some(completion_kind_priority(CompletionKind::Function));
                item.boost = 100 - index as i32;
                item
            })
            .collect(),
        "mysql-delete-target" => keyword_entries(&["LOW_PRIORITY", "QUICK", "IGNORE", "FROM"]),
        "mysql-delete-from-target" => Vec::new(),
        "mysql-delete-after-table" => option_list(DELETE_AFTER_TABLE),
        "mysql-delete-before-from" => keyword_entries(&["FROM"]),
        "mysql-delete-using" => Vec::new(),
        "mysql-delete-after-multi" => option_list(DELETE_AFTER_TABLE),
        // LOAD DATA / LOAD XML
        "mysql-load-target" => keyword_entries(&["DATA", "XML"]),
        "mysql-load-data-options" => keyword_entries(&["LOW_PRIORITY", "CONCURRENT", "LOCAL", "INFILE"]),
        "mysql-load-after-file" => keyword_entries(&["REPLACE", "IGNORE", "INTO"]),
        "mysql-load-into-table" => keyword_entries(&["TABLE"]),
        "mysql-load-table" => Vec::new(),
        "mysql-load-after-table" => option_list(LOAD_TAIL_OPTIONS),
        "mysql-load-charset" => keyword_entries(&["CHARACTER SET"]),
        "mysql-load-set-option" => keyword_entries(&["SET"]),
        "mysql-load-charset-set" => keyword_entries(&["SET"]),
        "mysql-load-ignore-after-number" => keyword_entries(&["LINES"]),
        "mysql-load-rows" => keyword_entries(&["IDENTIFIED"]),
        "mysql-load-identified-by" => keyword_entries(&["BY"]),
        "mysql-load-fields-tail" => keyword_entries(&["TERMINATED BY", "OPTIONALLY ENCLOSED BY", "ENCLOSED BY", "ESCAPED BY", "LINES", "IGNORE", "SET"]),
        "mysql-load-lines-tail" => keyword_entries(&["STARTING BY", "TERMINATED BY", "IGNORE", "SET"]),
        "mysql-load-after-terminated" => keyword_entries(&["BY"]),
        "mysql-load-tail" => option_list(LOAD_TAIL_OPTIONS),
        "mysql-load-xml-rows-tail" => keyword_entries(&["(", "SET"]),
        "mysql-load-after-ignore-lines" => keyword_entries(&["SET", "FIELDS", "COLUMNS", "("]),
        // Transactions / SET
        "mysql-start-options" => option_list(START_OPTIONS),
        "mysql-start-transaction" => keyword_entries(&["WITH CONSISTENT SNAPSHOT", "READ WRITE", "READ ONLY"]),
        "mysql-begin" => keyword_entries(&["WORK"]),
        "mysql-transaction-after-commit" => option_list(TRANSACTION_AFTER_COMMIT),
        "mysql-transaction-after-work" => keyword_entries(&["AND", "NO", "RELEASE"]),
        "mysql-transaction-after-chain" => option_list(TRANSACTION_AFTER_CHAIN),
        "mysql-transaction-after-no" => keyword_entries(&["CHAIN", "RELEASE"]),
        "mysql-transaction-release" => keyword_entries(&["RELEASE"]),
        "mysql-savepoint-tail" => option_list(SAVEPOINT_TAIL),
        "mysql-release" => keyword_entries(&["SAVEPOINT"]),
        "mysql-set-options" => {
            let mut items = option_list(SET_KEYWORDS);
            for item in option_list(SYSTEM_VARIABLES) {
                items.push(item);
            }
            items
        }
        "mysql-set-scope-options" => {
            let mut items = keyword_entries(&["TRANSACTION"]);
            for item in option_list(SYSTEM_VARIABLES) {
                items.push(item);
            }
            items
        }
        "mysql-set-variable" => option_list(SYSTEM_VARIABLES),
        "mysql-set-names" => option_list(CHARSETS),
        "mysql-set-character" => keyword_entries(&["SET"]),
        "mysql-set-transaction" => keyword_entries(&["ISOLATION", "READ"]),
        "mysql-set-isolation" => keyword_entries(&["LEVEL"]),
        "mysql-set-isolation-level" => keyword_entries(&["READ", "REPEATABLE", "SERIALIZABLE"]),
        "mysql-set-isolation-read" => keyword_entries(&["COMMITTED", "UNCOMMITTED"]),
        "mysql-set-isolation-repeatable" => keyword_entries(&["READ"]),
        "mysql-set-isolation-serializable" => Vec::new(),
        "mysql-set-transaction-read" => keyword_entries(&["WRITE", "ONLY"]),
        "mysql-set-role" => keyword_entries(&["DEFAULT", "NONE", "ALL", "EXCEPT"]),
        "mysql-set-role-after-except" => Vec::new(),
        "mysql-set-role-after-all" => keyword_entries(&["EXCEPT"]),
        "mysql-set-default-role" => keyword_entries(&["NONE", "ALL"]),
        "mysql-set-default-role-to" => keyword_entries(&["TO"]),
        "mysql-set-password" => keyword_entries(&["FOR", "="]),
        "mysql-set-password-value" => keyword_entries(&["PASSWORD"]),
        "mysql-set-resource-group" => keyword_entries(&["FOR"]),
        "mysql-source" => Vec::new(),
        "mysql-replica" => Vec::new(),
        "mysql-binary" => keyword_entries(&["BINARY"]),
        // GRANT / REVOKE / users
        "mysql-grant-privileges" => option_list(GRANT_PRIVILEGES),
        "mysql-grant-after-privilege" => keyword_entries(&["ON", "TO", "FROM", "(", ","]),
        "mysql-grant-object-type" => option_list(GRANT_OBJECT_TYPES),
        "mysql-grant-on" => {
            let mut items = option_list(GRANT_OBJECT_TYPES);
            items.push(keyword_entries(&["*.*", "*"])[0].clone());
            items
        }
        "mysql-grant-to" => keyword_entries(&["TO"]),
        "mysql-revoke-from" => keyword_entries(&["FROM", "TO"]),
        "mysql-grant-table" => Vec::new(),
        "mysql-grant-tail" => keyword_entries(&["WITH GRANT OPTION", "WITH ADMIN OPTION", "AS"]),
        "mysql-grant-after-option" => keyword_entries(&["AS"]),
        "mysql-revoke-tail" => keyword_entries(&["CASCADE", "RESTRICT"]),
        "mysql-revoke-role-from" => keyword_entries(&["FROM"]),
        "mysql-grant-with" => keyword_entries(&["GRANT", "ADMIN"]),
        "mysql-grant-with-role" => keyword_entries(&["ROLE"]),
        "mysql-grant-with-option" => keyword_entries(&["OPTION"]),
        "mysql-grant-as" => Vec::new(),
        "mysql-create-user-target" => keyword_entries(&["IF"]),
        "mysql-user-name" => Vec::new(),
        "mysql-existing-user-name" => Vec::new(),
        "mysql-user-auth" => option_list(USER_AUTH_OPTIONS),
        "mysql-user-identified" => keyword_entries(&["BY", "WITH"]),
        "mysql-user-identified-by" => keyword_entries(&["RANDOM PASSWORD"]),
        "mysql-user-random" => keyword_entries(&["PASSWORD"]),
        "mysql-user-plugin" => keyword_entries(&[
            "caching_sha2_password",
            "mysql_native_password",
            "sha256_password",
            "mysql_clear_password",
            "auth_socket",
            "mysql_no_login",
        ]),
        "mysql-user-auth-tail" => keyword_entries(&["BY", "AS"]),
        "mysql-user-tail" => keyword_entries(&["IDENTIFIED BY", "IDENTIFIED WITH", "REQUIRE", "PASSWORD", "ACCOUNT", "WITH"]),
        "mysql-user-require" => keyword_entries(&[
            "NONE",
            "SSL",
            "X509",
            "CIPHER",
            "ISSUER",
            "SUBJECT",
        ]),
        "mysql-user-password" => keyword_entries(&[
            "EXPIRE",
            "HISTORY",
            "REUSE",
            "REQUIRE",
        ]),
        "mysql-user-password-expire" => keyword_entries(&["INTERVAL", "NEVER", "DEFAULT"]),
        "mysql-user-require-tail" => keyword_entries(&[
            "AND", "CIPHER", "ISSUER", "SUBJECT", "WITH", "PASSWORD", "ACCOUNT",
        ]),
        "mysql-user-require-and" => keyword_entries(&["CIPHER", "ISSUER", "SUBJECT"]),
        "mysql-user-password-history" => keyword_entries(&["DEFAULT", "MAX"]),
        "mysql-user-password-reuse" => keyword_entries(&["INTERVAL"]),
        "mysql-user-password-require" => keyword_entries(&["CURRENT", "DEFAULT"]),
        "mysql-user-account" => keyword_entries(&["LOCK", "UNLOCK"]),
        "mysql-alter-user-after-name" => option_list(ALTER_USER_OPTIONS),
        "mysql-alter-user-tail" => option_list(ALTER_USER_TAIL),
        "mysql-role-name" => Vec::new(),
        "mysql-existing-role-name" => Vec::new(),
        "mysql-role-tail" => option_list(ROLE_TAIL),
        // DDL generic
        "mysql-create-keywords" => option_list(CREATE_OBJECT_KEYWORDS),
        "mysql-alter-keywords" => option_list(ALTER_OBJECT_KEYWORDS),
        "mysql-drop-keywords" => option_list(DROP_OBJECT_KEYWORDS),
        "mysql-create-or" => keyword_entries(&["REPLACE"]),
        "mysql-create-or-replace" => {
            if is_mariadb {
                keyword_entries(&["TABLE", "VIEW", "PROCEDURE", "FUNCTION", "TRIGGER", "EVENT", "SEQUENCE"])
            } else {
                keyword_entries(&["VIEW"])
            }
        }
        "mysql-create-unique" | "mysql-create-fulltext" => keyword_entries(&["INDEX"]),
        "mysql-create-spatial" => keyword_entries(&["INDEX", "REFERENCE"]),
        "mysql-create-temporary" => keyword_entries(&["TABLE"]),
        "mysql-create-undo" => keyword_entries(&["TABLESPACE"]),
        "mysql-create-logfile" => keyword_entries(&["GROUP"]),
        "mysql-create-spatial-ref" => keyword_entries(&["REFERENCE"]),
        "mysql-create-spatial-ref-system" => keyword_entries(&["SYSTEM"]),
        "mysql-create-definer" => keyword_entries(&["CURRENT_USER"]),
        "mysql-create-sql-security" => keyword_entries(&["SECURITY"]),
        "mysql-create-security" => keyword_entries(&["DEFINER", "INVOKER"]),
        "mysql-create-algorithm" => option_list(ALGORITHM_VALUES),
        "mysql-view-header-after-algorithm" => {
            keyword_entries(&["DEFINER", "SQL SECURITY", "VIEW"])
        }
        "mysql-view-header-after-definer" => keyword_entries(&["SQL SECURITY", "VIEW"]),
        "mysql-view-header-after-security" => keyword_entries(&["VIEW"]),
        "mysql-create-table-tail" => keyword_entries(&["(", "LIKE", "AS"]),
        "mysql-create-table-like" => Vec::new(),
        "mysql-create-table-options" => option_list(TABLE_OPTIONS),
        "mysql-table-options" => option_list(TABLE_OPTIONS),
        "mysql-table-after-definition" => {
            let mut items = option_list(TABLE_OPTIONS);
            for item in option_list(TABLE_AFTER_DEFINITION) {
                if !items.iter().any(|existing| existing.label == item.label) {
                    items.push(item);
                }
            }
            items
        }
        "mysql-table-engine" => option_list(TABLE_ENGINES),
        "mysql-row-format" => option_list(ROW_FORMATS),
        "mysql-encryption-value" => option_list(ENCRYPTION_VALUES),
        "mysql-compression-value" => option_list(&[
            ("'ZLIB'", "ZLIB 压缩"),
            ("'LZ4'", "LZ4 压缩"),
            ("'NONE'", "不压缩"),
        ]),
        "mysql-delay-key-write" => option_list(&[("0", "关闭"), ("1", "开启")]),
        "mysql-pack-keys" => option_list(PACK_KEYS_VALUES),
        "mysql-checksum-value" => option_list(CHECKSUM_TABLE_VALUES),
        "mysql-insert-method" => option_list(INSERT_METHOD_VALUES),
        "mysql-enum-values" => Vec::new(),
        "mysql-table-option-eq" => keyword_entries(&["="]),
        "mysql-table-option-value-string" => Vec::new(),
        "mysql-table-option-directory" => keyword_entries(&["DIRECTORY"]),
        "mysql-union-tables" => Vec::new(),
        "mysql-tablespace-option-name" => Vec::new(),
        "mysql-table-option-number" => Vec::new(),
        "mysql-table-option-tail" => option_list(TABLE_OPTIONS),
        "mysql-default-table-option" => keyword_entries(&["CHARACTER SET", "CHARSET", "COLLATE"]),
        "mysql-table-def-start" => option_list(TABLE_DEF_START),
        "mysql-constraint-kind" => option_list(CONSTRAINT_KINDS),
        "mysql-constraint-symbol" => option_list(CONSTRAINT_KINDS),
        "mysql-column-options" => option_list(COLUMN_OPTIONS),
        "mysql-alter-column-options" => {
            let mut items = option_list(COLUMN_OPTIONS);
            items.extend(keyword_entries(&["FIRST", "AFTER"]));
            items
        }
        "mysql-not-null" => keyword_entries(&["NULL"]),
        "mysql-primary" | "mysql-unique" | "mysql-foreign" => keyword_entries(&["KEY"]),
        "mysql-key" => keyword_entries(&["KEY"]),
        "mysql-key-index-kind" => keyword_entries(&["INDEX", "KEY"]),
        "mysql-index-type-or-paren" => keyword_entries(&["USING", "("]),
        "mysql-index-type-or-name" => keyword_entries(&["USING", "("]),
        "mysql-using" => keyword_entries(&["USING"]),
        "mysql-index-using-type" => option_list(INDEX_USING_TYPES),
        "mysql-index-column-sort" => keyword_entries(&["ASC", "DESC"]),
        "mysql-index-column-tail" => keyword_entries(&["ASC", "DESC"]),
        "mysql-index-columns" => Vec::new(),
        "mysql-index-columns-paren" => keyword_entries(&["("]),
        "mysql-index-options" => option_list(INDEX_OPTIONS),
        "mysql-index-create-options" => option_list(INDEX_OPTIONS),
        "mysql-index-option-using" => option_list(INDEX_USING_TYPES),
        "mysql-index-option-key-block" => keyword_entries(&["="]),
        "mysql-index-option-with" => keyword_entries(&["PARSER"]),
        "mysql-index-parser-name" => keyword_entries(&["ngram", "mecab"]),
        "mysql-index-algorithm" => option_list(ALGORITHM_VALUES),
        "mysql-index-lock" => option_list(LOCK_VALUES),
        "mysql-index-algo-lock" => keyword_entries(&["ALGORITHM", "LOCK"]),
        "mysql-index-option-eq" => keyword_entries(&["="]),
        "mysql-index-option-value" => Vec::new(),
        "mysql-index-after-columns" => option_list(INDEX_OPTIONS),
        "mysql-create-index-name" => Vec::new(),
        "mysql-create-index-after-name" => option_list(INDEX_AFTER_NAME),
        "mysql-create-index-on" => Vec::new(),
        "mysql-create-index-columns" => Vec::new(),
        "mysql-create-index-columns-start" => keyword_entries(&["("]),
        "mysql-create-index-tail" => option_list(INDEX_OPTIONS),
        "mysql-drop-index-name" => Vec::new(),
        "mysql-drop-index-on" => keyword_entries(&["ON"]),
        "mysql-drop-index-tail" => keyword_entries(&["ALGORITHM", "LOCK"]),
        "mysql-fk-on" => keyword_entries(&["DELETE", "UPDATE"]),
        "mysql-fk-on-action" => option_list(REFERENCE_ACTIONS),
        "mysql-fk-match" => option_list(MATCH_TYPES),
        "mysql-fk-references-table" => Vec::new(),
        "mysql-fk-ref-paren" => keyword_entries(&["("]),
        "mysql-referenced-columns" => Vec::new(),
        "mysql-fk-tail" => keyword_entries(&["MATCH", "ON"]),
        "mysql-fk-next" => keyword_entries(&["ON"]),
        "mysql-fk-references-keyword" => keyword_entries(&["REFERENCES"]),
        "mysql-fk-set-action" => keyword_entries(&["NULL", "DEFAULT"]),
        "mysql-fk-no-action" => keyword_entries(&["ACTION"]),
        "mysql-column-after-unique" => option_list(COLUMN_OPTIONS),
        "mysql-column-first-after" => keyword_entries(&["FIRST", "AFTER"]),
        "mysql-after-column" => Vec::new(),
        "mysql-generated-always" => keyword_entries(&["ALWAYS"]),
        "mysql-generated-as" => keyword_entries(&["AS"]),
        "mysql-generated-kind" => keyword_entries(&["VIRTUAL", "STORED"]),
        "mysql-column-storage" => keyword_entries(&["DISK", "MEMORY"]),
        "mysql-column-format" => keyword_entries(&["FIXED", "DYNAMIC", "DEFAULT"]),
        "mysql-on-update" => keyword_entries(&["CURRENT_TIMESTAMP", "NOW"]),
        "mysql-check-tail" => keyword_entries(&["ENFORCED", "NOT ENFORCED"]),
        "mysql-not-enforced" => keyword_entries(&["ENFORCED"]),
        "mysql-computed-expression" => Vec::new(),
        "mysql-enum-open" => keyword_entries(&["("]),
        "mysql-comment-value" => Vec::new(),
        "mysql-srid-value" => Vec::new(),
        "mysql-string-value" => Vec::new(),
        "mysql-alter-table-name" => Vec::new(),
        "mysql-alter-table-action" => option_list(ALTER_TABLE_ACTIONS),
        "mysql-alter-table-add" => option_list(ALTER_TABLE_ADD_KINDS),
        "mysql-alter-table-drop" => option_list(ALTER_TABLE_DROP_KINDS),
        "mysql-alter-table-alter" => option_list(ALTER_TABLE_ALTER_KINDS),
        "mysql-alter-table-rename" => option_list(ALTER_TABLE_RENAME_KINDS),
        "mysql-alter-column-name" => Vec::new(),
        "mysql-change-old-column" => keyword_entries(&["COLUMN"]),
        "mysql-modify-column-name" => keyword_entries(&["COLUMN"]),
        "mysql-alter-after-alter" => option_list(ALTER_TABLE_ALTER_KINDS),
        "mysql-alter-column-set" => keyword_entries(&["DEFAULT", "VISIBLE", "INVISIBLE"]),
        "mysql-alter-column-action" => keyword_entries(&["SET", "DROP"]),
        "mysql-alter-column-drop" => keyword_entries(&["DEFAULT"]),
        "mysql-alter-index-name" => Vec::new(),
        "mysql-alter-index-visibility" => keyword_entries(&["VISIBLE", "INVISIBLE", "IGNORED"]),
        "mysql-alter-check-name" => Vec::new(),
        "mysql-alter-check-tail" => keyword_entries(&["ENFORCED", "NOT ENFORCED"]),
        "mysql-alter-table-index-name" => Vec::new(),
        "mysql-drop-constraint-name" => Vec::new(),
        "mysql-drop-primary-key" => keyword_entries(&["KEY"]),
        "mysql-drop-foreign-key" => keyword_entries(&["KEY"]),
        "mysql-drop-foreign-key-name" => Vec::new(),
        "mysql-rename-to" => keyword_entries(&["TO"]),
        "mysql-rename-as" => keyword_entries(&["AS"]),
        "mysql-rename-new-name" => Vec::new(),
        "mysql-convert-to" => option_list(CONVERT_TARGET),
        "mysql-convert-character" => keyword_entries(&["CHARACTER"]),
        "mysql-convert-set" => keyword_entries(&["SET"]),
        "mysql-convert-tail" => keyword_entries(&["COLLATE", "ADD"]),
        "mysql-alter-algorithm-lock-tail" => keyword_entries(&["ALGORITHM", "LOCK"]),
        "mysql-alter-order-columns" => Vec::new(),
        "mysql-alter-table-tail" => option_list(ALTER_TABLE_ACTIONS),
        "mysql-alter-engine" => option_list(TABLE_ENGINES),
        "mysql-order-direction" => keyword_entries(&["ASC", "DESC"]),
        "mysql-enable-disable" => keyword_entries(&["KEYS"]),
        "mysql-discard-import" => keyword_entries(&["TABLESPACE"]),
        "mysql-secondary-engine" => Vec::new(),
        "mysql-partition-by" => keyword_entries(&["BY"]),
        "mysql-partition-kind" => option_list(PARTITION_KINDS),
        "mysql-partition-linear" => keyword_entries(&["HASH", "KEY"]),
        "mysql-partition-open" => keyword_entries(&["("]),
        "mysql-partition-algorithm" => keyword_entries(&["DEFAULT", "1", "2"]),
        "mysql-partition-tail" => option_list(&PARTITION_TAIL[..3]),
        "mysql-partition-tail-hash" => option_list(&PARTITION_TAIL[..4]),
        "mysql-partition-columns" => Vec::new(),
        "mysql-partition-count" => Vec::new(),
        "mysql-partition-action" => option_list(PARTITION_ACTIONS),
        "mysql-partition-action-all" => keyword_entries(&["ALL"]),
        "mysql-partition-on" => keyword_entries(&["ON"]),
        "mysql-partition-into" => keyword_entries(&["INTO"]),
        "mysql-partition-with" => keyword_entries(&["WITH"]),
        "mysql-partition-exchange-table" => keyword_entries(&["TABLE"]),
        "mysql-partition-without" => keyword_entries(&["WITHOUT"]),
        "mysql-partition-validation" => keyword_entries(&["VALIDATION"]),
        "mysql-partition-reorganize-open" => keyword_entries(&["("]),
        "mysql-subpartition-by" => keyword_entries(&["BY"]),
        "mysql-subpartition-kind" => keyword_entries(&["HASH", "KEY", "LINEAR"]),
        "mysql-subpartitions" => keyword_entries(&["SUBPARTITIONS"]),
        "mysql-partition-name" => Vec::new(),
        "mysql-partition-coalesce" => keyword_entries(&["PARTITION"]),
        "mysql-partition-item-start" => keyword_entries(&["PARTITION"]),
        "mysql-spatial-ref-options" => keyword_entries(&["NAME", "DEFINITION"]),
        "mysql-sequence-name" => Vec::new(),
        "mysql-sequence-value" => Vec::new(),
        "mysql-sequence-options" => keyword_entries(&[
            "AS", "START", "INCREMENT", "MINVALUE", "MAXVALUE", "CYCLE", "CACHE",
            "RESTART",
        ]),
        "mysql-sequence-type" => keyword_entries(&["INT", "BIGINT", "SMALLINT", "TINYINT", "MEDIUMINT"]),
        "mysql-alter-sequence-options" => keyword_entries(&[
            "RESTART", "INCREMENT", "MINVALUE", "MAXVALUE", "CACHE", "CYCLE",
        ]),
        "mysql-show-create-sequence" => Vec::new(),
        "mysql-alter-index-not" => keyword_entries(&["IGNORED"]),
        "mysql-with-system" => keyword_entries(&["VERSIONING"]),
        "mysql-not-atomic" => keyword_entries(&["ATOMIC"]),
        "mysql-from" => keyword_entries(&["FROM"]),
        "mysql-show-columns-tail" => keyword_entries(&["FROM", "IN", "LIKE", "WHERE"]),
        "mysql-show-events-tail" => keyword_entries(&["IN", "FROM", "LIMIT"]),
        "mysql-stop-thread-options" => keyword_entries(&["IO_THREAD", "SQL_THREAD"]),
        "mysql-analyze-format-tail" => keyword_entries(&["SELECT", "TABLE", "WITH"]),
        "mysql-partition-options" => keyword_entries(&[
            "VALUES",
            "ENGINE",
            "STORAGE ENGINE",
            "COMMENT",
            "DATA DIRECTORY",
            "INDEX DIRECTORY",
            "MAX_ROWS",
            "MIN_ROWS",
            "TABLESPACE",
        ]),
        "mysql-partition-values-kind" => keyword_entries(&["LESS THAN", "IN"]),
        "mysql-partition-values-than" => keyword_entries(&["THAN"]),
        "mysql-partition-values-less-than" => keyword_entries(&["MAXVALUE", "("]),
        "mysql-partition-values-open" => keyword_entries(&["("]),
        "mysql-partition-engine-keyword" => keyword_entries(&["ENGINE"]),
        "mysql-partition-directory-keyword" => keyword_entries(&["DIRECTORY"]),
        "mysql-partition-into-keyword" => keyword_entries(&["INTO"]),
        "mysql-partition-list" => Vec::new(),
        "mysql-remove-partitioning" => keyword_entries(&["PARTITIONING"]),
        "mysql-partition-by-after-remove" => keyword_entries(&["BY"]),
        // Database
        "mysql-create-database-name" => Vec::new(),
        "mysql-database-create-options" => option_list(ALTER_DATABASE_OPTIONS),
        "mysql-database-alter-options" => option_list(ALTER_DATABASE_OPTIONS),
        "mysql-database-default" => keyword_entries(&["CHARACTER SET", "CHARSET", "COLLATE"]),
        "mysql-database-character" => keyword_entries(&["SET"]),
        "mysql-database-set" => keyword_entries(&["SET"]),
        "mysql-database-read" => keyword_entries(&["ONLY"]),
        "mysql-database-on-only" => keyword_entries(&["="]),
        "mysql-database-read-value" => keyword_entries(&["DEFAULT", "0", "1"]),
        "mysql-database-encryption" => option_list(ENCRYPTION_VALUES),
        "mysql-database-option-tail" => option_list(ALTER_DATABASE_OPTIONS),
        // View
        "mysql-view-name" => Vec::new(),
        "mysql-view-tail" => keyword_entries(&["AS", "("]),
        "mysql-view-columns" => Vec::new(),
        "mysql-view-after-columns" => keyword_entries(&["AS"]),
        "mysql-view-as" => keyword_entries(&["SELECT", "WITH", "TABLE", "VALUES"]),
        "mysql-view-check" => option_list(VIEW_CHECK_OPTIONS),
        "mysql-view-after-check" => keyword_entries(&["CHECK"]),
        "mysql-view-check-option" => keyword_entries(&["OPTION"]),
        "mysql-view-check-tail" => Vec::new(),
        "mysql-view-options" => option_list(&[
            ("ALGORITHM", "ALGORITHM = UNDEFINED|MERGE|TEMPTABLE"),
            ("DEFINER", "DEFINER = user"),
            ("SQL SECURITY", "SQL SECURITY DEFINER|INVOKER"),
            ("VIEW", "VIEW name AS select"),
        ]),
        "mysql-view-algorithm" => option_list(&[
            ("UNDEFINED", "未定义算法"),
            ("MERGE", "合并算法"),
            ("TEMPTABLE", "临时表算法"),
        ]),
        // Routines / triggers / events
        "mysql-routine-name" => Vec::new(),
        "mysql-routine-after-name" => keyword_entries(&["("]),
        "mysql-routine-param-direction" => keyword_entries(&["IN", "OUT", "INOUT"]),
        "mysql-routine-params" => keyword_entries(&["IN", "OUT", "INOUT"]),
        "mysql-routine-param-name" => Vec::new(),
        "mysql-routine-param-tail" => if is_mariadb {
            option_list(ROUTINE_PARAM_TAIL)
        } else {
            Vec::new()
        },
        "mysql-function-returns" => keyword_entries(&["RETURNS"]),
        "mysql-routine-characteristics" => option_list(FUNCTION_CHARACTERISTICS),
        "mysql-alter-routine-characteristics" => keyword_entries(&[
            "COMMENT",
            "LANGUAGE",
            "DETERMINISTIC",
            "NOT",
            "CONTAINS SQL",
            "NO SQL",
            "READS SQL DATA",
            "MODIFIES SQL DATA",
            "SQL SECURITY",
        ]),
        "mysql-routine-sql-security-keyword" => keyword_entries(&["SECURITY"]),
        "mysql-procedure-characteristics" => option_list(PROCEDURE_CHARACTERISTICS),
        "mysql-routine-language" => keyword_entries(&["SQL"]),
        "mysql-routine-security" => keyword_entries(&["DEFINER", "INVOKER"]),
        "mysql-routine-sql" => keyword_entries(&["SQL"]),
        "mysql-routine-sql-data" => keyword_entries(&["DATA"]),
        "mysql-routine-body" => option_list(PROGRAM_STARTS),
        "mysql-program-statement" => {
            let mut list = option_list(PROGRAM_STARTS);
            if is_mariadb {
                list.push(CompletionCandidate::new("FOR", CompletionKind::Keyword));
            }
            list
        }
        "mysql-statement-start" => keyword_entries(&[
            "SELECT", "WITH", "INSERT", "REPLACE", "UPDATE", "DELETE", "CREATE", "ALTER",
            "DROP", "SHOW", "DESCRIBE", "EXPLAIN", "SET", "BEGIN", "START", "COMMIT",
            "ROLLBACK", "CALL", "DO", "LOAD", "HANDLER", "GRANT", "REVOKE", "RENAME",
            "TRUNCATE", "ANALYZE", "CHECK", "OPTIMIZE", "REPAIR", "LOCK", "UNLOCK", "USE",
            "XA", "DECLARE", "IMPORT", "CLONE", "INSTALL", "UNINSTALL", "KILL", "FLUSH",
            "RESET", "PURGE", "STOP", "RESTART", "SHUTDOWN", "HELP", "DELIMITER",
        ]),
        "mysql-trigger-name" => Vec::new(),
        "mysql-trigger-timing" => keyword_entries(&["BEFORE", "AFTER"]),
        "mysql-trigger-event" => keyword_entries(&["INSERT", "UPDATE", "DELETE"]),
        "mysql-trigger-on" => keyword_entries(&["ON"]),
        "mysql-create-trigger-on" => Vec::new(),
        "mysql-trigger-for" => keyword_entries(&["FOR"]),
        "mysql-trigger-each" => keyword_entries(&["EACH"]),
        "mysql-trigger-row" => keyword_entries(&["ROW"]),
        "mysql-trigger-order" => {
            let mut items = keyword_entries(&["FOLLOWS", "PRECEDES"]);
            items.extend(option_list(PROGRAM_STARTS));
            items
        }
        "mysql-trigger-body" => option_list(PROGRAM_STARTS),
        "mysql-event-name" => Vec::new(),
        "mysql-alter-event-name" => Vec::new(),
        "mysql-event-on" => keyword_entries(&["ON"]),
        "mysql-event-schedule" => keyword_entries(&["SCHEDULE"]),
        "mysql-event-schedule-kind" => option_list(EVENT_SCHEDULE),
        "mysql-event-interval-unit" => option_list(INTERVAL_UNITS),
        "mysql-event-tail" => keyword_entries(&[
            "ON SCHEDULE",
            "ON COMPLETION",
            "ENABLE",
            "DISABLE",
            "COMMENT",
            "DO",
            "STARTS",
            "ENDS",
        ]),
        "mysql-event-on-completion" => keyword_entries(&["COMPLETION"]),
        "mysql-event-completion-tail" => keyword_entries(&["NOT", "PRESERVE"]),
        "mysql-event-plus-tail" => keyword_entries(&["INTERVAL"]),
        "mysql-event-do" => keyword_entries(&["DO"]),
        "mysql-event-enable-disable" => {
            keyword_entries(&["ON", "REPLICA", "COMMENT", "DO", "ON COMPLETION"])
        }
        "mysql-event-disable-on" => keyword_entries(&["REPLICA"]),
        "mysql-event-body" => option_list(PROGRAM_STARTS),
        "mysql-event-do-start" => option_list(PROGRAM_STARTS),
        "mysql-comment" => Vec::new(),
        // SHOW / DESCRIBE / EXPLAIN
        "mysql-show-keywords" => option_list(SHOW_KEYWORDS),
        "mysql-show-tables-tail" => keyword_entries(&["FROM", "IN", "LIKE", "WHERE"]),
        "mysql-show-from-database" => keyword_entries(&["FROM", "IN"]),
        "mysql-show-database" => Vec::new(),
        "mysql-show-columns-from" => keyword_entries(&["FROM", "IN"]),
        "mysql-show-columns-table" => Vec::new(),
        "mysql-show-table" => Vec::new(),
        "mysql-show-index-from" => keyword_entries(&["FROM", "IN"]),
        "mysql-show-like-where" => option_list(SHOW_LIKE_WHERE),
        "mysql-show-like" => Vec::new(),
        SHOW_VARIABLES_LIKE_CLAUSE => variable_option_list(SYSTEM_VARIABLES),
        "mysql-show-where" => Vec::new(),
        "mysql-show-warnings-tail" => keyword_entries(&["LIMIT"]),
        "mysql-show-create" => {
            let mut items = option_list(SHOW_CREATE_OBJECTS);
            if is_mariadb {
                items.push(CompletionCandidate::new("SEQUENCE", CompletionKind::Keyword));
            }
            items
        }
        "mysql-show-create-table" => Vec::new(),
        "mysql-show-create-view" => Vec::new(),
        "mysql-show-create-routine" => Vec::new(),
        "mysql-show-create-trigger" => Vec::new(),
        "mysql-show-create-event" => Vec::new(),
        "mysql-show-create-user" => Vec::new(),
        "mysql-show-scope" => keyword_entries(&["VARIABLES", "STATUS"]),
        "mysql-show-global-session" => keyword_entries(&["GLOBAL", "SESSION"]),
        "mysql-show-status-like" => option_list(SHOW_LIKE_WHERE),
        "mysql-show-grants-for" => keyword_entries(&["FOR"]),
        "mysql-show-grants-user" => Vec::new(),
        "mysql-show-grants-using" => keyword_entries(&["USING"]),
        "mysql-show-full" => option_list(SHOW_KEYWORDS),
        "mysql-show-tail" => Vec::new(),
        "mysql-show-open-tables" => keyword_entries(&["FROM", "IN", "LIKE", "WHERE"]),
        "mysql-show-table-status" => keyword_entries(&["FROM", "IN", "LIKE", "WHERE"]),
        "mysql-show-engine" => keyword_entries(&["INNODB", "MYISAM"]),
        "mysql-show-engine-status" => keyword_entries(&["STATUS"]),
        "mysql-show-binary" => keyword_entries(&["LOGS"]),
        "mysql-show-binlog" => keyword_entries(&["EVENTS"]),
        "mysql-show-relaylog" => keyword_entries(&["EVENTS"]),
        "mysql-show-profile" => Vec::new(),
        "mysql-show-profile-options" => keyword_entries(&[
            "ALL",
            "BLOCK IO",
            "CONTEXT SWITCHES",
            "CPU",
            "IPC",
            "MEMORY",
            "PAGE FAULTS",
            "SOURCE",
            "SWAPS",
            "FOR",
            "LIMIT",
        ]),
        "mysql-show-profile-query" => keyword_entries(&["QUERY"]),
        "mysql-show-charset-tail" => option_list(SHOW_LIKE_WHERE),
        "mysql-describe-target" => keyword_entries(&["SELECT", "INSERT", "UPDATE", "DELETE", "REPLACE", "TABLE", "FORMAT", "ANALYZE", "FOR CONNECTION"]),
        "mysql-describe-table" => Vec::new(),
        "mysql-describe-column" => Vec::new(),
        "mysql-explain-format" => option_list(EXPLAIN_FORMATS),
        "mysql-explain-format-eq" => keyword_entries(&["="]),
        "mysql-explain-body" => option_list(EXPLAIN_STATEMENTS),
        "mysql-explain-analyze" => keyword_entries(&["SELECT", "TABLE", "WITH", "INSERT", "UPDATE", "DELETE", "REPLACE"]),
        "mysql-explain-connection" => keyword_entries(&["CONNECTION"]),
        "mysql-explain-connection-tail" => keyword_entries(&["FORMAT"]),
        "mysql-describe-wildcard" => Vec::new(),
        // Maintenance / admin
        "mysql-maintenance-verb" => keyword_entries(&["NO_WRITE_TO_BINLOG", "LOCAL", "TABLE"]),
        "mysql-maintenance-table-keyword" => keyword_entries(&["TABLE"]),
        "mysql-maintenance-table" => Vec::new(),
        "mysql-maintenance-tail" => option_list(MAINTENANCE_OPTIONS),
        "mysql-checksum-tail" => option_list(CHECKSUM_OPTIONS),
        "mysql-repair-tail" => option_list(REPAIR_OPTIONS),
        "mysql-functional-tail" => option_list(CHECKSUM_OPTIONS),
        "mysql-flush-target" => option_list(FLUSH_OPTIONS),
        "mysql-flush-logs" => keyword_entries(&["LOGS"]),
        "mysql-flush-tables-tail" => keyword_entries(&["WITH"]),
        "mysql-flush-with-read" => keyword_entries(&["READ"]),
        "mysql-flush-read-lock" => keyword_entries(&["LOCK"]),
        "mysql-flush-data-tail" => Vec::new(),
        "mysql-kill-options" => option_list(KILL_OPTIONS),
        "mysql-kill-id" => Vec::new(),
        "mysql-reset-options" => option_list(RESET_OPTIONS),
        "mysql-reset-query" => keyword_entries(&["CACHE"]),
        "mysql-reset-persist" => option_list(SYSTEM_VARIABLES),
        "mysql-purge-options" => option_list(PURGE_OPTIONS),
        "mysql-purge-logs" => keyword_entries(&["LOGS"]),
        "mysql-purge-tail" => keyword_entries(&["TO", "BEFORE"]),
        "mysql-purge-value" => Vec::new(),
        "mysql-stop-options" => option_list(STOP_OPTIONS),
        "mysql-install-options" => keyword_entries(&["PLUGIN"]),
        "mysql-uninstall-options" => keyword_entries(&["PLUGIN"]),
        "mysql-plugin-name" => Vec::new(),
        "mysql-import-from" => keyword_entries(&["FROM"]),
        "mysql-xa-actions" => option_list(XA_ACTIONS),
        "mysql-xa-xid" => Vec::new(),
        "mysql-xa-join" => keyword_entries(&["JOIN", "RESUME"]),
        "mysql-xa-end-tail" => keyword_entries(&["SUSPEND"]),
        "mysql-xa-suspend-tail" => keyword_entries(&["FOR"]),
        "mysql-xa-migrate" => keyword_entries(&["MIGRATE"]),
        "mysql-xa-commit-tail" => keyword_entries(&["ONE"]),
        "mysql-xa-one-phase" => keyword_entries(&["PHASE"]),
        "mysql-xa-recover-tail" => keyword_entries(&["CONVERT"]),
        "mysql-xa-convert-xid" => keyword_entries(&["XID"]),
        "mysql-lock-tables" => keyword_entries(&["TABLES"]),
        "mysql-lock-table" => Vec::new(),
        "mysql-lock-kind" => keyword_entries(&["READ", "WRITE"]),
        "mysql-lock-read-local" => keyword_entries(&["LOCAL"]),
        "mysql-unlock-tables" => keyword_entries(&["TABLES"]),
        // Stored programs
        "mysql-declare-handler-actions" => option_list(HANDLER_ACTIONS),
        "mysql-declare-handler" => keyword_entries(&["HANDLER"]),
        "mysql-declare-handler-for" => keyword_entries(&["FOR"]),
        "mysql-declare-condition-for" => keyword_entries(&["FOR"]),
        "mysql-declare-condition-value" => option_list(CONDITION_VALUES),
        "mysql-declare-cursor" => keyword_entries(&["CURSOR"]),
        "mysql-declare-cursor-options" => keyword_entries(&["INSENSITIVE", "SCROLL", "CURSOR"]),
        "mysql-declare-cursor-after-insensitive" => keyword_entries(&["SCROLL", "CURSOR"]),
        "mysql-declare-cursor-after-scroll" => keyword_entries(&["INSENSITIVE", "CURSOR"]),
        "mysql-declare-cursor-for" => keyword_entries(&["FOR"]),
        "mysql-if-then" => keyword_entries(&["THEN"]),
        "mysql-elseif" => keyword_entries(&["ELSEIF", "ELSE", "END"]),
        "mysql-end-kind" => {
            let mut items = keyword_entries(&["IF", "CASE", "LOOP", "REPEAT", "WHILE"]);
            if is_mariadb {
                items.extend(keyword_entries(&["FOR"]));
            }
            items
        }
        "mysql-case-start" => keyword_entries(&["WHEN"]),
        "mysql-case-when-then" => keyword_entries(&["THEN"]),
        "mysql-while-do" => keyword_entries(&["DO"]),
        "mysql-repeat-until" => keyword_entries(&["UNTIL"]),
        "mysql-loop-body" => option_list(PROGRAM_STARTS),
        "mysql-leave-iterate" => Vec::new(),
        "mysql-return-expr" => Vec::new(),
        "mysql-signal-sqlstate" => keyword_entries(&["SQLSTATE"]),
        "mysql-signal-set" => keyword_entries(&["SET"]),
        "mysql-signal-information" => option_list(SIGNAL_ITEMS),
        "mysql-get-diagnostics" => keyword_entries(&["CURRENT", "STACKED"]),
        "mysql-get-current-diagnostics" => keyword_entries(&["DIAGNOSTICS"]),
        "mysql-fetch-modes" => option_list(FETCH_MODES),
        "mysql-fetch-from" => keyword_entries(&["FROM"]),
        "mysql-cursor-name" => Vec::new(),
        "mysql-open-cursor" => Vec::new(),
        "mysql-close-cursor" => Vec::new(),
        "mysql-handler-for" => keyword_entries(&["FOR"]),
        "mysql-handler-condition" => option_list(CONDITION_VALUES),
        "mysql-handler-tail" => option_list(PROGRAM_STARTS),
        "mysql-handler-after-number" => keyword_entries(&["LINES"]),
        // Misc
        "mysql-optimizer-hint" => {
            let mut list = option_list(OPTIMIZER_HINTS);
            for item in &mut list {
                item.insert_text = Some(format!("{}()", item.label));
            }
            list
        }
        "mysql-optimizer-hint-arg" => Vec::new(),
        "mysql-do-expr" => Vec::new(),
        "mysql-call-proc" => Vec::new(),
        "mysql-call-paren" => Vec::new(),
        "mysql-handler-start" => Vec::new(),
        "mysql-handler-action" => option_list(HANDLER_ACTIONS_TAIL),
        "mysql-handler-read-mode" => option_list(HANDLER_READ_MODES),
        "mysql-handler-index-name" => Vec::new(),
        "mysql-handler-values-open" => keyword_entries(&["("]),
        "mysql-handler-tail-keywords" => keyword_entries(&["WHERE", "LIMIT"]),
        "mysql-use-db" => Vec::new(),
        "mysql-truncate-table" => keyword_entries(&["TABLE"]),
        "mysql-truncate-tail" => Vec::new(),
        "mysql-show-table-name" => Vec::new(),
        "mysql-drop-table-name" => Vec::new(),
        "mysql-drop-view-name" => Vec::new(),
        "mysql-drop-database-name" => keyword_entries(&["IF"]),
        "mysql-drop-trigger-name" => Vec::new(),
        "mysql-drop-procedure-name" => Vec::new(),
        "mysql-drop-function-name" => Vec::new(),
        "mysql-show-trigger-name" => Vec::new(),
        "mysql-trigger-other" => Vec::new(),
        "mysql-drop-table-target" => keyword_entries(&["IF"]),
        "mysql-drop-event-name" => Vec::new(),
        "mysql-drop-user-name" => Vec::new(),
        "mysql-drop-role-name" => Vec::new(),
        "mysql-drop-server-name" => Vec::new(),
        "mysql-drop-tail" => keyword_entries(&["RESTRICT", "CASCADE", "IF"]),
        "mysql-drop-if" => keyword_entries(&["IF"]),
        "mysql-if-exists" => keyword_entries(&["EXISTS"]),
        "mysql-if-not" => keyword_entries(&["NOT"]),
        "mysql-not-exists" => keyword_entries(&["EXISTS"]),
        "mysql-rename-table" => keyword_entries(&["TABLE", "USER"]),
        "mysql-rename-table-to" => keyword_entries(&["TO"]),
        "mysql-rename-table-name" => Vec::new(),
        "mysql-tablespace-name" => Vec::new(),
        "mysql-alter-tablespace-name" => Vec::new(),
        "mysql-tablespace-tail" => keyword_entries(&["ADD DATAFILE", "ENGINE"]),
        "mysql-alter-tablespace-options" => keyword_entries(&[
            "ADD DATAFILE",
            "DROP DATAFILE",
            "RENAME TO",
            "ENGINE",
            "AUTOEXTEND_SIZE",
            "ENCRYPTION",
            "WAIT",
            "NO_WAIT",
        ]),
        "mysql-tablespace-add" => keyword_entries(&["DATAFILE"]),
        "mysql-tablespace-drop" => keyword_entries(&["DATAFILE"]),
        "mysql-tablespace-rename" => keyword_entries(&["TO"]),
        "mysql-alter-server-tail" => keyword_entries(&["OPTIONS", "ONLINE"]),
        "mysql-alter-server-name" => Vec::new(),
        "mysql-server-option-name" => keyword_entries(&[
            "HOST", "DATABASE", "USER", "PASSWORD", "SOCKET", "OWNER", "PORT",
        ]),
        "mysql-server-option-eq" => keyword_entries(&["="]),
        "mysql-alter-logrp-name" => Vec::new(),
        "mysql-drop-logrp-name" => Vec::new(),
        "mysql-alter-logrp-options" => keyword_entries(&[
            "ADD UNDOFILE",
            "ENGINE",
            "INITIAL_SIZE",
            "UNDO_BUFFER_SIZE",
            "REDO_BUFFER_SIZE",
            "NODEGROUP",
            "COMMENT",
            "WAIT",
            "NO_WAIT",
        ]),
        "mysql-logrp-add" => keyword_entries(&["UNDOFILE"]),
        "mysql-logrp-initial-size" => keyword_entries(&["INITIAL_SIZE"]),
        "mysql-datafile-value" => Vec::new(),
        "mysql-engine-option" => option_list(TABLE_ENGINES),
        "mysql-instance-options" => keyword_entries(&[
            "ROTATE",
            "RELOAD",
            "ENABLE",
            "DISABLE",
        ]),
        "mysql-instance-rotate" => keyword_entries(&["INNODB", "BINLOG"]),
        "mysql-instance-master" => keyword_entries(&["MASTER"]),
        "mysql-instance-key" => keyword_entries(&["KEY"]),
        "mysql-instance-reload" => keyword_entries(&["TLS"]),
        "mysql-instance-disable" => keyword_entries(&["INNODB"]),
        "mysql-instance-redolog" => keyword_entries(&["REDO_LOG"]),
        "mysql-change" => keyword_entries(&["REPLICATION", "MASTER"]),
        "mysql-replication-source" => keyword_entries(&["SOURCE"]),
        "mysql-replication-to" => keyword_entries(&["TO"]),
        "mysql-replication-options" => keyword_entries(&[
            "SOURCE_HOST",
            "SOURCE_PORT",
            "SOURCE_USER",
            "SOURCE_PASSWORD",
            "SOURCE_LOG_FILE",
            "SOURCE_LOG_POS",
            "SOURCE_AUTO_POSITION",
            "SOURCE_SSL",
            "GET_SOURCE_PUBLIC_KEY",
            "MASTER_HOST",
            "MASTER_PORT",
            "MASTER_USER",
            "MASTER_PASSWORD",
        ]),
        "mysql-start-replica" => keyword_entries(&[
            "IO_THREAD",
            "SQL_THREAD",
            "UNTIL",
            "USER",
            "PASSWORD",
        ]),
        "mysql-stop-replica" => Vec::new(),
        "mysql-delimiter" => Vec::new(),
        "mysql-help" => Vec::new(),
        "mysql-restart" => Vec::new(),
        "mysql-shutdown" => Vec::new(),
        "mysql-clone" => keyword_entries(&["LOCAL", "INSTANCE"]),
        "mysql-clone-target" => keyword_entries(&["FROM"]),
        "mysql-import" => keyword_entries(&["TABLE"]),
        "mysql-import-table" => keyword_entries(&["TABLE"]),
        "mysql-values-row" => keyword_entries(&["ROW"]),
        "mysql-row-paren" => keyword_entries(&["("]),
        "mysql-table-statement" => Vec::new(),
        "mysql-table-statement-tail" => keyword_entries(&["ORDER BY", "LIMIT"]),
        "mysql-json-table-columns" => Vec::new(),
        "mysql-json-table-column-name" => Vec::new(),
        "mysql-json-table-type" => data_type_entries(),
        "mysql-json-path" => Vec::new(),
        "mysql-lateral" => keyword_entries(&["LATERAL"]),
        "mysql-from-start" => keyword_entries(&["JSON_TABLE", "LATERAL"]),
        "mysql-partition-name-list" => Vec::new(),
        // generic keyword-only clauses reused by core
        "mysql-select-modifier-tail" => Vec::new(),
        "mysql-string-literal" => Vec::new(),
        "mysql-optional-attribute-tail" => Vec::new(),
        "mysql-where-tail" => keyword_entries(&[
            "AND", "OR", "XOR", "GROUP BY", "HAVING", "WINDOW", "ORDER BY", "LIMIT",
            "FOR UPDATE", "LOCK IN SHARE MODE", "INTO", "UNION", "INTERSECT", "EXCEPT",
        ]),
        "mysql-alter-new-column-name" => Vec::new(),
        "mysql-alter-table-column-name" | "mysql-assignment-columns"
        | "mysql-insert-assignment-columns"
        | "mysql-load-columns" | "mysql-load-set-columns" => Vec::new(),
        "mysql-charset-keyword" => keyword_entries(&["SET"]),
        "mysql-create-routine-name" => Vec::new(),
        "mysql-create-server-name" => Vec::new(),
        "mysql-create-trigger-name" => Vec::new(),
        "mysql-datafile-option" => keyword_entries(&["DATAFILE"]),
        "mysql-delete-target-only" | "mysql-replace-target-only" | "mysql-update-target-only" => Vec::new(),
        "mysql-diagnostics-items" => Vec::new(),
        "mysql-diagnostics-target" => Vec::new(),
        "mysql-diagnostics-eq" => keyword_entries(&["="]),
        "mysql-diagnostics-item" => keyword_entries(&[
            "NUMBER",
            "MORE",
            "ROW_COUNT",
            "COMMAND_FUNCTION",
            "COMMAND_FUNCTION_CODE",
            "DYNAMIC_FUNCTION",
            "DYNAMIC_FUNCTION_CODE",
            "CLASS_ORIGIN",
            "SUBCLASS_ORIGIN",
            "RETURNED_SQLSTATE",
            "MESSAGE_TEXT",
            "MYSQL_ERRNO",
            "CONSTRAINT_CATALOG",
            "CONSTRAINT_SCHEMA",
            "CONSTRAINT_NAME",
            "CATALOG_NAME",
            "SCHEMA_NAME",
            "TABLE_NAME",
            "COLUMN_NAME",
            "CURSOR_NAME",
        ]),
        "mysql-drop-check-name" => Vec::new(),
        "mysql-drop-object-keywords" => keyword_entries(&["TABLE"]),
        "mysql-drop-tablespace-name" => Vec::new(),
        "mysql-drop-tail-options" => keyword_entries(&["RESTRICT", "CASCADE"]),
        "mysql-event-preserve" => keyword_entries(&["PRESERVE"]),
        "mysql-event-time" => Vec::new(),
        "mysql-fk-key-paren" => keyword_entries(&["("]),
        "mysql-handler-as" => keyword_entries(&["AS"]),
        "mysql-handler-condition-tail" => option_list(PROGRAM_STARTS),
        "mysql-handler-values" => Vec::new(),
        "mysql-index-hint-open" => keyword_entries(&["("]),
        "mysql-index-order-by" => keyword_entries(&["BY"]),
        "mysql-insert-assignment-tail" => Vec::new(),
        "mysql-json-table-on" => keyword_entries(&["EMPTY", "ERROR"]),
        "mysql-json-table-tail" => keyword_entries(&[
            "PATH", "DEFAULT", "ON", "EXISTS", "NESTED", "ASCII", "UNICODE",
        ]),
        "mysql-limit-number" => Vec::new(),
        "mysql-load-ignore-count" => Vec::new(),
        "mysql-order-by" => keyword_entries(&["BY"]),
        "mysql-dml-order-tail" => keyword_entries(&["ASC", "DESC", "LIMIT"]),
        "mysql-dml-order-columns" => Vec::new(),
        "mysql-dml-limit-tail" => Vec::new(),
        "mysql-column-on" => keyword_entries(&["UPDATE"]),
        "mysql-table-order-columns" => return None,
        "mysql-partition-algorithm-or-open" => keyword_entries(&["ALGORITHM", "("]),
        "mysql-replace-target" => keyword_entries(&["LOW_PRIORITY", "DELAYED", "INTO"]),
        "mysql-resource-group-name" => Vec::new(),
        "mysql-rollback-to" => keyword_entries(&["SAVEPOINT"]),
        "mysql-routine-not-deterministic" => keyword_entries(&["DETERMINISTIC"]),
        "mysql-savepoint-name" => Vec::new(),
        "mysql-server-options" => keyword_entries(&["("]),
        "mysql-server-tail" => keyword_entries(&["FOREIGN"]),
        "mysql-server-data" => keyword_entries(&["DATA"]),
        "mysql-server-wrapper" => keyword_entries(&["WRAPPER"]),
        "mysql-server-wrapper-name" => Vec::new(),
        "mysql-server-options-keyword" => keyword_entries(&["OPTIONS"]),
        "mysql-set-assignment-operator-tail" => keyword_entries(&["=", ":="]),
        "mysql-set-assignment-tail" => Vec::new(),
        "mysql-set-names-tail" => keyword_entries(&["COLLATE"]),
        "mysql-set-role-role-name" => Vec::new(),
        "mysql-set-transaction-characteristic-done" => Vec::new(),
        "mysql-show-open-tables-word" => keyword_entries(&["TABLES"]),
        "mysql-show-replica-status" => keyword_entries(&["STATUS"]),
        "mysql-show-status-word" => keyword_entries(&["STATUS"]),
        "mysql-show-table-status-word" => keyword_entries(&["STATUS"]),
        "mysql-signal-operator" => keyword_entries(&["="]),
        "mysql-start-read" => keyword_entries(&["WRITE", "ONLY"]),
        "mysql-start-snapshot" => keyword_entries(&["SNAPSHOT"]),
        "mysql-start-with" => keyword_entries(&["CONSISTENT"]),
        "mysql-then" => keyword_entries(&["THEN"]),
        "mysql-signal-tail" => keyword_entries(&["SET"]),
        "mysql-declare-variable-tail" => keyword_entries(&["DEFAULT", "COLLATE"]),
        "mysql-declare-variable-kind" => {
            let mut items = data_type_entries();
            items.extend(keyword_entries(&["CURSOR", "CONDITION"]));
            items
        }
        "mysql-declare-not-found" => keyword_entries(&["FOUND"]),
        "mysql-system-variable" => option_list(SYSTEM_VARIABLES),
        "mysql-transaction-after-and" => keyword_entries(&["CHAIN", "NO"]),
        "mysql-update-join-on" => keyword_entries(&["ON", "USING"]),
        "mysql-window-spec-columns" => return None,
        _ => return None,
    };
    Some(items)
}
