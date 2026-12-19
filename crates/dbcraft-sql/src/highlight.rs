//! Dialect-aware, tolerant SQL tokenization for syntax highlighting.
//!
//! The editor and read-only previews share this module. It never parses a
//! full SQL statement: it scans text into non-overlapping byte ranges and
//! classifies words with the completion keyword/function tables plus a
//! per-dialect data-type table. Every input byte is covered by a token
//! (whitespace and unknown characters are `Plain`), so concatenating all
//! tokens restores the input exactly.

mod tables;

use std::ops::Range;

use crate::dialect::Dialect;
use tables::dialect_tables;

/// Semantic class of a highlighted span. Mapping this to a theme colour is
/// left to the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HighlightKind {
    Plain,
    Identifier,
    Keyword,
    Type,
    Function,
    String,
    Number,
    Constant,
    Comment,
    Operator,
}

impl HighlightKind {
    /// Whether this kind renders as ordinary, uncoloured text.
    pub fn is_plain(self) -> bool {
        matches!(self, Self::Plain | Self::Identifier)
    }
}

/// A token's byte range in the source text and its semantic kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightToken {
    pub bytes: Range<usize>,
    pub kind: HighlightKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenQuote {
    Single { backslash: bool },
    DoubleString { backslash: bool },
    DoubleIdentifier,
    BacktickIdentifier,
    BracketIdentifier,
}

/// Lexical state carried from one line to the next (unclosed block comments
/// and quoted strings / identifiers).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HighlightState {
    block_comment_depth: u32,
    open_quote: Option<OpenQuote>,
}

#[derive(Clone, Copy)]
struct DialectRules {
    hash_comments: bool,
    backslash_escapes: bool,
    double_quoted_strings: bool,
    bracket_identifiers: bool,
    backtick_identifiers: bool,
    nested_block_comments: bool,
}

impl DialectRules {
    fn for_dialect(dialect: Dialect) -> Self {
        match dialect {
            Dialect::Sqlite => Self {
                hash_comments: false,
                backslash_escapes: false,
                double_quoted_strings: false,
                bracket_identifiers: true,
                backtick_identifiers: true,
                nested_block_comments: false,
            },
            Dialect::MySql | Dialect::MariaDb => Self {
                hash_comments: true,
                backslash_escapes: true,
                double_quoted_strings: true,
                bracket_identifiers: false,
                backtick_identifiers: true,
                nested_block_comments: false,
            },
            Dialect::MsSql => Self {
                hash_comments: false,
                backslash_escapes: false,
                double_quoted_strings: false,
                bracket_identifiers: true,
                backtick_identifiers: false,
                nested_block_comments: true,
            },
        }
    }
}

/// Highlights a whole SQL text. Line breaks stay in the token stream as
/// `Plain` unless they are inside a string or block comment.
pub fn highlight_sql(text: &str, dialect: Dialect) -> Vec<HighlightToken> {
    let mut tokens = Vec::new();
    if text.is_empty() {
        return tokens;
    }
    let mut state = HighlightState::default();
    let mut base = 0;
    for chunk in text.split_inclusive('\n') {
        let (line_tokens, next) = highlight_line(chunk, state, dialect);
        state = next;
        for token in line_tokens {
            let bytes = (token.bytes.start + base)..(token.bytes.end + base);
            if let Some(last) = tokens.last_mut()
                && last.kind == token.kind
                && last.bytes.end == bytes.start
            {
                last.bytes.end = bytes.end;
            } else {
                tokens.push(HighlightToken {
                    bytes,
                    kind: token.kind,
                });
            }
        }
        base += chunk.len();
    }
    tokens
}

/// Highlights one line starting from `state`, returning tokens relative to
/// `line` and the state at the next line.
pub fn highlight_line(
    line: &str,
    state: HighlightState,
    dialect: Dialect,
) -> (Vec<HighlightToken>, HighlightState) {
    let mut lexer = Lexer {
        text: line,
        tables: dialect_tables(dialect),
        rules: DialectRules::for_dialect(dialect),
        state,
        pos: 0,
        tokens: Vec::new(),
    };
    lexer.run();
    (lexer.tokens, lexer.state)
}

struct Lexer<'a> {
    text: &'a str,
    tables: &'static tables::DialectTables,
    rules: DialectRules,
    state: HighlightState,
    pos: usize,
    tokens: Vec<HighlightToken>,
}

impl Lexer<'_> {
    fn run(&mut self) {
        while self.pos < self.text.len() {
            if self.state.block_comment_depth > 0 {
                let start = self.pos;
                let (end, remaining) = scan_block_comment(
                    self.text,
                    start,
                    self.state.block_comment_depth,
                    self.rules.nested_block_comments,
                );
                self.push(start..end, HighlightKind::Comment);
                self.pos = end;
                self.state.block_comment_depth = remaining;
                continue;
            }
            if let Some(quote) = self.state.open_quote {
                let start = self.pos;
                let (end, closed) = scan_quoted(self.text, start, quote);
                self.push(start..end, HighlightKind::String);
                self.pos = end;
                if closed {
                    self.state.open_quote = None;
                } else {
                    self.state.open_quote = Some(quote);
                }
                continue;
            }

            let rest = &self.text[self.pos..];
            let ch = rest.chars().next().expect("non-empty rest");

            if ch.is_whitespace() {
                let start = self.pos;
                let mut end = start;
                while let Some(next) = self.text[end..].chars().next() {
                    if next.is_whitespace() {
                        end += next.len_utf8();
                    } else {
                        break;
                    }
                }
                self.push(start..end, HighlightKind::Plain);
                self.pos = end;
                continue;
            }

            if rest.starts_with("--") {
                let end = line_comment_end(self.text, self.pos + 2);
                self.push(self.pos..end, HighlightKind::Comment);
                self.pos = end;
                continue;
            }

            if self.rules.hash_comments && ch == '#' {
                let end = line_comment_end(self.text, self.pos + 1);
                self.push(self.pos..end, HighlightKind::Comment);
                self.pos = end;
                continue;
            }

            if rest.starts_with("/*") {
                let start = self.pos;
                let (end, remaining) =
                    scan_block_comment(self.text, start + 2, 1, self.rules.nested_block_comments);
                self.push(start..end, HighlightKind::Comment);
                self.pos = end;
                self.state.block_comment_depth = remaining;
                continue;
            }

            if let Some(quote) = quote_for(ch, self.rules) {
                let start = self.pos;
                let (end, closed) = scan_quoted(self.text, start + ch.len_utf8(), quote);
                self.push(start..end, HighlightKind::String);
                self.pos = end;
                if !closed {
                    self.state.open_quote = Some(quote);
                }
                continue;
            }

            if ch.is_ascii_digit() || (ch == '.' && next_is_ascii_digit(rest, ch)) {
                let start = self.pos;
                let end = scan_number(self.text, start);
                self.push(start..end, HighlightKind::Number);
                self.pos = end;
                continue;
            }

            if ch == '@' {
                let start = self.pos;
                let mut end = start + 1;
                if self.text[end..].starts_with('@') {
                    end += 1;
                }
                end = scan_ident_continue(self.text, end);
                self.push(start..end, HighlightKind::Identifier);
                self.pos = end;
                continue;
            }

            if ch == '#' {
                let mut end = self.pos + 1;
                if self.text[end..].starts_with('#') {
                    end += 1;
                }
                let ident = scan_ident_continue(self.text, end);
                if ident > end {
                    let start = self.pos;
                    self.push(start..ident, HighlightKind::Identifier);
                    self.pos = ident;
                    continue;
                }
            }

            if ch == '$' {
                let ident = scan_ident_continue(self.text, self.pos + 1);
                if ident > self.pos + 1 {
                    let start = self.pos;
                    self.push(start..ident, HighlightKind::Identifier);
                    self.pos = ident;
                    continue;
                }
            }

            if is_ident_start(ch) {
                let start = self.pos;
                let end = scan_ident_continue(self.text, start + ch.len_utf8());
                let word = &self.text[start..end];
                let is_call = next_non_whitespace(self.text, end) == Some('(');
                let kind = classify_word(word, is_call, self.tables);
                self.push(start..end, kind);
                self.pos = end;
                continue;
            }

            if is_operator_char(ch) {
                let start = self.pos;
                let mut end = start + ch.len_utf8();
                while let Some(next) = self.text[end..].chars().next() {
                    if is_operator_char(next) {
                        end += next.len_utf8();
                    } else {
                        break;
                    }
                }
                self.push(start..end, HighlightKind::Operator);
                self.pos = end;
                continue;
            }

            if is_punctuation(ch) {
                let start = self.pos;
                let end = start + ch.len_utf8();
                self.push(start..end, HighlightKind::Operator);
                self.pos = end;
                continue;
            }

            let start = self.pos;
            let end = start + ch.len_utf8();
            self.push(start..end, HighlightKind::Plain);
            self.pos = end;
        }
    }

    fn push(&mut self, bytes: Range<usize>, kind: HighlightKind) {
        if bytes.start < bytes.end {
            self.tokens.push(HighlightToken { bytes, kind });
        }
    }
}

fn classify_word(word: &str, is_call: bool, tables: &tables::DialectTables) -> HighlightKind {
    if !word.is_ascii() {
        return HighlightKind::Identifier;
    }
    with_ascii_upper(word, |upper| {
        if is_call && tables.functions.contains(upper) {
            HighlightKind::Function
        } else if tables.types.contains(upper) {
            HighlightKind::Type
        } else if is_constant(upper) {
            HighlightKind::Constant
        } else if tables.keywords.contains(upper) {
            HighlightKind::Keyword
        } else {
            HighlightKind::Identifier
        }
    })
}

fn with_ascii_upper<R>(word: &str, f: impl FnOnce(&str) -> R) -> R {
    if word.len() <= 64 {
        let mut buffer = [0u8; 64];
        for (index, byte) in word.bytes().enumerate() {
            buffer[index] = byte.to_ascii_uppercase();
        }
        let upper = std::str::from_utf8(&buffer[..word.len()]).expect("ASCII word");
        f(upper)
    } else {
        let upper = word.to_ascii_uppercase();
        f(&upper)
    }
}

fn is_constant(upper: &str) -> bool {
    matches!(upper, "NULL" | "TRUE" | "FALSE" | "UNKNOWN")
}

fn quote_for(ch: char, rules: DialectRules) -> Option<OpenQuote> {
    match ch {
        '\'' => Some(OpenQuote::Single {
            backslash: rules.backslash_escapes,
        }),
        '"' if rules.double_quoted_strings => Some(OpenQuote::DoubleString {
            backslash: rules.backslash_escapes,
        }),
        '"' => Some(OpenQuote::DoubleIdentifier),
        '`' if rules.backtick_identifiers => Some(OpenQuote::BacktickIdentifier),
        '[' if rules.bracket_identifiers => Some(OpenQuote::BracketIdentifier),
        _ => None,
    }
}

fn scan_quoted(text: &str, mut index: usize, quote: OpenQuote) -> (usize, bool) {
    let len = text.len();
    while index < len {
        let ch = text[index..].chars().next().expect("char in range");
        match quote {
            OpenQuote::Single { backslash } => {
                if backslash && ch == '\\' {
                    index += ch.len_utf8();
                    if index < len {
                        let escaped = text[index..].chars().next().expect("escaped char");
                        index += escaped.len_utf8();
                    }
                    continue;
                }
                if ch == '\'' {
                    let after = index + 1;
                    if text[after..].starts_with('\'') {
                        index = after + 1;
                        continue;
                    }
                    return (after, true);
                }
                index += ch.len_utf8();
            }
            OpenQuote::DoubleString { backslash } => {
                if backslash && ch == '\\' {
                    index += ch.len_utf8();
                    if index < len {
                        let escaped = text[index..].chars().next().expect("escaped char");
                        index += escaped.len_utf8();
                    }
                    continue;
                }
                if ch == '"' {
                    let after = index + 1;
                    if text[after..].starts_with('"') {
                        index = after + 1;
                        continue;
                    }
                    return (after, true);
                }
                index += ch.len_utf8();
            }
            OpenQuote::DoubleIdentifier => {
                if ch == '"' {
                    let after = index + 1;
                    if text[after..].starts_with('"') {
                        index = after + 1;
                        continue;
                    }
                    return (after, true);
                }
                index += ch.len_utf8();
            }
            OpenQuote::BacktickIdentifier => {
                if ch == '`' {
                    let after = index + 1;
                    if text[after..].starts_with('`') {
                        index = after + 1;
                        continue;
                    }
                    return (after, true);
                }
                index += ch.len_utf8();
            }
            OpenQuote::BracketIdentifier => {
                if ch == ']' {
                    let after = index + 1;
                    if text[after..].starts_with(']') {
                        index = after + 1;
                        continue;
                    }
                    return (after, true);
                }
                index += ch.len_utf8();
            }
        }
    }
    (len, false)
}

fn scan_block_comment(text: &str, mut index: usize, mut depth: u32, nested: bool) -> (usize, u32) {
    let len = text.len();
    while index < len {
        if nested && text[index..].starts_with("/*") {
            depth += 1;
            index += 2;
            continue;
        }
        if text[index..].starts_with("*/") {
            depth = depth.saturating_sub(1);
            index += 2;
            if depth == 0 {
                return (index, 0);
            }
            continue;
        }
        let ch = text[index..].chars().next().expect("char in range");
        index += ch.len_utf8();
    }
    (len, depth)
}

fn line_comment_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() && bytes[index] != b'\n' && bytes[index] != b'\r' {
        index += 1;
    }
    index
}

fn scan_number(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut index = start;

    if bytes[index] == b'0' && index + 1 < len {
        let radix = match bytes[index + 1] {
            b'x' | b'X' => Some(16u8),
            b'b' | b'B' => Some(2),
            b'o' | b'O' => Some(8),
            _ => None,
        };
        if let Some(radix) = radix {
            index += 2;
            while index < len && is_digit_for_radix(bytes[index], radix) {
                index += 1;
            }
            return index;
        }
    }

    if bytes[index] == b'.' {
        index += 1;
        while index < len && bytes[index].is_ascii_digit() {
            index += 1;
        }
    } else {
        while index < len && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index < len
            && bytes[index] == b'.'
            && index + 1 < len
            && bytes[index + 1].is_ascii_digit()
        {
            index += 1;
            while index < len && bytes[index].is_ascii_digit() {
                index += 1;
            }
        }
    }

    if index < len && matches!(bytes[index], b'e' | b'E') {
        let mut exponent = index + 1;
        if exponent < len && matches!(bytes[exponent], b'+' | b'-') {
            exponent += 1;
        }
        let exponent_start = exponent;
        while exponent < len && bytes[exponent].is_ascii_digit() {
            exponent += 1;
        }
        if exponent > exponent_start {
            index = exponent;
        }
    }
    index
}

fn is_digit_for_radix(byte: u8, radix: u8) -> bool {
    match radix {
        16 => byte.is_ascii_hexdigit() || byte == b'_',
        8 => matches!(byte, b'0'..=b'7') || byte == b'_',
        2 => matches!(byte, b'0' | b'1') || byte == b'_',
        _ => byte.is_ascii_digit(),
    }
}

fn next_is_ascii_digit(rest: &str, ch: char) -> bool {
    rest[ch.len_utf8()..]
        .chars()
        .next()
        .is_some_and(|next| next.is_ascii_digit())
}

fn next_non_whitespace(text: &str, start: usize) -> Option<char> {
    text[start..].chars().find(|ch| !ch.is_whitespace())
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_' || (!ch.is_ascii() && !ch.is_whitespace())
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$') || (!ch.is_ascii() && !ch.is_whitespace())
}

fn scan_ident_continue(text: &str, mut index: usize) -> usize {
    while let Some(ch) = text[index..].chars().next() {
        if is_ident_continue(ch) {
            index += ch.len_utf8();
        } else {
            break;
        }
    }
    index
}

fn is_operator_char(ch: char) -> bool {
    matches!(
        ch,
        '+' | '-' | '*' | '/' | '%' | '=' | '<' | '>' | '!' | '&' | '|' | '^' | '~'
    )
}

fn is_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '.' | ':'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str, dialect: Dialect) -> Vec<(String, HighlightKind)> {
        highlight_sql(text, dialect)
            .into_iter()
            .map(|token| (text[token.bytes.clone()].to_string(), token.kind))
            .collect()
    }

    fn kinds_of(text: &str, dialect: Dialect, needle: &str) -> Vec<HighlightKind> {
        highlight_sql(text, dialect)
            .into_iter()
            .filter(|token| text[token.bytes.clone()].eq_ignore_ascii_case(needle))
            .map(|token| token.kind)
            .collect()
    }

    fn kind_of(text: &str, dialect: Dialect, needle: &str) -> HighlightKind {
        let kinds = kinds_of(text, dialect, needle);
        assert_eq!(
            kinds.len(),
            1,
            "expected one token for {needle:?} in {text:?}: {kinds:?}"
        );
        kinds[0]
    }

    fn assert_covers(text: &str, dialect: Dialect) {
        let mut at = 0;
        for token in highlight_sql(text, dialect) {
            assert_eq!(token.bytes.start, at, "gap or overlap in {text:?}");
            assert!(token.bytes.end > token.bytes.start);
            assert!(token.bytes.end <= text.len());
            assert!(text.is_char_boundary(token.bytes.start));
            assert!(text.is_char_boundary(token.bytes.end));
            at = token.bytes.end;
        }
        assert_eq!(at, text.len(), "tokens do not cover {text:?}");
    }

    #[test]
    fn classifies_mssql_keywords_types_functions_and_constants() {
        let sql = "SELECT GETDATE(), DATEADD(day, 1, d), CAST(x AS NVARCHAR(10)), COUNT(*) \
                   FROM t LEFT JOIN u ON t.id = u.id WHERE t.a IS NULL AND t.b = TRUE;";
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "SELECT"),
            HighlightKind::Keyword
        );
        assert_eq!(kind_of(sql, Dialect::MsSql, "FROM"), HighlightKind::Keyword);
        assert_eq!(
            kinds_of(sql, Dialect::MsSql, "LEFT"),
            vec![HighlightKind::Keyword]
        );
        assert_eq!(kind_of(sql, Dialect::MsSql, "JOIN"), HighlightKind::Keyword);
        assert_eq!(kind_of(sql, Dialect::MsSql, "ON"), HighlightKind::Keyword);
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "WHERE"),
            HighlightKind::Keyword
        );
        assert_eq!(kind_of(sql, Dialect::MsSql, "IS"), HighlightKind::Keyword);
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "GETDATE"),
            HighlightKind::Function
        );
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "DATEADD"),
            HighlightKind::Function
        );
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "CAST"),
            HighlightKind::Function
        );
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "COUNT"),
            HighlightKind::Function
        );
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "NVARCHAR"),
            HighlightKind::Type
        );
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "NULL"),
            HighlightKind::Constant
        );
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "TRUE"),
            HighlightKind::Constant
        );
        let quoted = "SELECT [dbo].[users] FROM t";
        assert_eq!(
            kind_of(quoted, Dialect::MsSql, "[dbo]"),
            HighlightKind::String
        );
        assert_eq!(
            kind_of(quoted, Dialect::MsSql, "[users]"),
            HighlightKind::String
        );
    }

    #[test]
    fn classifies_mysql_functions_hash_comments_and_quoted_identifiers() {
        let sql = "SELECT NOW(), DATE_FORMAT(d, '%Y') FROM `db`.`t` LEFT JOIN u ON u.id = t.id # tail\nWHERE x = 1;";
        assert_eq!(kind_of(sql, Dialect::MySql, "NOW"), HighlightKind::Function);
        assert_eq!(
            kind_of(sql, Dialect::MySql, "DATE_FORMAT"),
            HighlightKind::Function
        );
        assert_eq!(kind_of(sql, Dialect::MySql, "FROM"), HighlightKind::Keyword);
        assert_eq!(
            kinds_of(sql, Dialect::MySql, "LEFT"),
            vec![HighlightKind::Keyword]
        );
        assert_eq!(kind_of(sql, Dialect::MySql, "`db`"), HighlightKind::String);
        assert_eq!(kind_of(sql, Dialect::MySql, "`t`"), HighlightKind::String);
        assert_eq!(kind_of(sql, Dialect::MySql, "'%Y'"), HighlightKind::String);
        assert_eq!(
            kind_of(sql, Dialect::MySql, "# tail"),
            HighlightKind::Comment
        );
        let list = tokens(sql, Dialect::MySql);
        assert!(
            list.iter()
                .any(|(text, kind)| text == "\n" && *kind == HighlightKind::Plain)
        );
    }

    #[test]
    fn classifies_sqlite_functions_and_autoincrement() {
        let sql = "SELECT datetime('now'), typeof(a), strftime('%Y', d) FROM \"t\" \
                   WHERE a = 1; CREATE TABLE x (id INTEGER PRIMARY KEY AUTOINCREMENT);";
        assert_eq!(
            kind_of(sql, Dialect::Sqlite, "SELECT"),
            HighlightKind::Keyword
        );
        assert_eq!(
            kind_of(sql, Dialect::Sqlite, "datetime"),
            HighlightKind::Function
        );
        assert_eq!(
            kind_of(sql, Dialect::Sqlite, "typeof"),
            HighlightKind::Function
        );
        assert_eq!(
            kind_of(sql, Dialect::Sqlite, "strftime"),
            HighlightKind::Function
        );
        assert_eq!(
            kind_of(sql, Dialect::Sqlite, "'now'"),
            HighlightKind::String
        );
        assert_eq!(
            kind_of(sql, Dialect::Sqlite, "\"t\""),
            HighlightKind::String
        );
        assert_eq!(
            kind_of(sql, Dialect::Sqlite, "INTEGER"),
            HighlightKind::Type
        );
        assert_eq!(
            kind_of(sql, Dialect::Sqlite, "PRIMARY"),
            HighlightKind::Keyword
        );
        assert_eq!(
            kind_of(sql, Dialect::Sqlite, "AUTOINCREMENT"),
            HighlightKind::Keyword
        );
    }

    #[test]
    fn mariadb_uses_its_own_keyword_and_function_tables() {
        let sql = "SELECT ALWAYS, PERCENTILE_CONT(0.5), STDDEV(a) FROM t";
        assert_eq!(
            kind_of(sql, Dialect::MariaDb, "ALWAYS"),
            HighlightKind::Keyword
        );
        assert_eq!(
            kind_of(sql, Dialect::MySql, "ALWAYS"),
            HighlightKind::Identifier
        );
        assert_eq!(
            kind_of(sql, Dialect::MariaDb, "PERCENTILE_CONT"),
            HighlightKind::Function
        );
        assert_eq!(
            kind_of(sql, Dialect::MariaDb, "STDDEV"),
            HighlightKind::Function
        );
    }

    #[test]
    fn lexing_handles_escapes_comments_unicode_crlf_and_numbers() {
        assert_eq!(
            kind_of("SELECT 'O''Brien' FROM t", Dialect::MsSql, "'O''Brien'"),
            HighlightKind::String
        );
        assert_eq!(
            kind_of(r"SELECT 'it\'s' FROM t", Dialect::MySql, r"'it\'s'"),
            HighlightKind::String
        );

        let multiline = "/* multi\nline */ SELECT 1";
        let list = tokens(multiline, Dialect::MsSql);
        assert!(list.iter().any(|(text, kind)| {
            text == "/* multi\nline */" && *kind == HighlightKind::Comment
        }));
        assert_eq!(
            kind_of(multiline, Dialect::MsSql, "SELECT"),
            HighlightKind::Keyword
        );

        let unclosed_comment = "SELECT 1 /* open";
        assert_eq!(
            kind_of(unclosed_comment, Dialect::MsSql, "/* open"),
            HighlightKind::Comment
        );
        let unclosed_string = "SELECT 'abc";
        assert_eq!(
            kind_of(unclosed_string, Dialect::MsSql, "'abc"),
            HighlightKind::String
        );

        let unicode = "SELECT 用户名 FROM 表 WHERE 值 = 'x';";
        assert_eq!(
            kind_of(unicode, Dialect::Sqlite, "用户名"),
            HighlightKind::Identifier
        );
        assert_eq!(
            kind_of(unicode, Dialect::Sqlite, "表"),
            HighlightKind::Identifier
        );

        let crlf = "SELECT 1\r\nFROM t\r\n";
        assert_covers(crlf, Dialect::MsSql);
        assert_eq!(
            kind_of(crlf, Dialect::MsSql, "FROM"),
            HighlightKind::Keyword
        );

        let numbers = "SELECT 12.5, 1e10, 0x1F, .5 FROM t";
        for number in ["12.5", "1e10", "0x1F", ".5"] {
            assert_eq!(
                kind_of(numbers, Dialect::MsSql, number),
                HighlightKind::Number
            );
        }
    }

    #[test]
    fn tokenizes_operators_punctuation_and_special_variables() {
        let sql = "SELECT @p, @@version, #temp; WHERE a <= 1 AND b <> 2";
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "@p"),
            HighlightKind::Identifier
        );
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "@@version"),
            HighlightKind::Identifier
        );
        assert_eq!(
            kind_of(sql, Dialect::MsSql, "#temp"),
            HighlightKind::Identifier
        );
        assert_eq!(kind_of(sql, Dialect::MsSql, "<="), HighlightKind::Operator);
        assert_eq!(kind_of(sql, Dialect::MsSql, "<>"), HighlightKind::Operator);
        assert_eq!(kind_of(sql, Dialect::MsSql, ";"), HighlightKind::Operator);
    }

    #[test]
    fn precedence_avoids_false_functions_and_prefers_types_and_constants() {
        let calls = "SELECT LEFT(a, 1), LEFT JOIN u ON a = u.id FROM t";
        assert_eq!(
            kinds_of(calls, Dialect::MsSql, "LEFT"),
            vec![HighlightKind::Function, HighlightKind::Keyword]
        );

        let insert = "INSERT INTO t (a) VALUES (1)";
        assert_eq!(
            kind_of(insert, Dialect::MsSql, "INSERT"),
            HighlightKind::Keyword
        );
        assert_eq!(
            kind_of(insert, Dialect::MsSql, "INTO"),
            HighlightKind::Keyword
        );
        assert_eq!(
            kind_of(insert, Dialect::MsSql, "t"),
            HighlightKind::Identifier
        );
        assert_eq!(
            kind_of(insert, Dialect::MsSql, "VALUES"),
            HighlightKind::Keyword
        );

        let user_fn = "SELECT dbo.MyFunc(x) FROM t";
        assert_eq!(
            kind_of(user_fn, Dialect::MsSql, "dbo"),
            HighlightKind::Identifier
        );
        assert_eq!(
            kind_of(user_fn, Dialect::MsSql, "MyFunc"),
            HighlightKind::Identifier
        );

        let spaced_call = "SELECT GETDATE () FROM t";
        assert_eq!(
            kind_of(spaced_call, Dialect::MsSql, "GETDATE"),
            HighlightKind::Function
        );

        let function_needs_paren = "SELECT COUNT FROM t";
        assert_eq!(
            kind_of(function_needs_paren, Dialect::MsSql, "COUNT"),
            HighlightKind::Identifier
        );

        let type_beats_keyword = "SELECT CAST(x AS NVARCHAR(10)) FROM t";
        assert_eq!(
            kind_of(type_beats_keyword, Dialect::MsSql, "NVARCHAR"),
            HighlightKind::Type
        );
        assert_eq!(
            kind_of(type_beats_keyword, Dialect::MsSql, "CAST"),
            HighlightKind::Function
        );

        let constants = "SELECT NULL, TRUE, FALSE, UNKNOWN";
        for word in ["NULL", "TRUE", "FALSE", "UNKNOWN"] {
            assert_eq!(
                kind_of(constants, Dialect::MySql, word),
                HighlightKind::Constant
            );
        }
    }

    #[test]
    fn line_state_carries_block_comments_and_strings_across_lines() {
        let (first, state) =
            highlight_line("SELECT /* open", HighlightState::default(), Dialect::MsSql);
        assert!(first.iter().any(|token| {
            token.kind == HighlightKind::Comment
                && &"SELECT /* open"[token.bytes.clone()] == "/* open"
        }));

        let (second, state) = highlight_line("still */ FROM t", state, Dialect::MsSql);
        assert!(second.iter().any(|token| {
            token.kind == HighlightKind::Comment
                && &"still */ FROM t"[token.bytes.clone()] == "still */"
        }));
        assert!(second.iter().any(|token| {
            token.kind == HighlightKind::Keyword
                && &"still */ FROM t"[token.bytes.clone()] == "FROM"
        }));
        assert_eq!(state, HighlightState::default());

        let (first, state) =
            highlight_line("SELECT 'abc", HighlightState::default(), Dialect::Sqlite);
        assert!(first.iter().any(|token| {
            token.kind == HighlightKind::String && &"SELECT 'abc"[token.bytes.clone()] == "'abc"
        }));
        let (second, state) = highlight_line("def' FROM t", state, Dialect::Sqlite);
        assert!(second.iter().any(|token| {
            token.kind == HighlightKind::String && &"def' FROM t"[token.bytes.clone()] == "def'"
        }));
        assert!(second.iter().any(|token| {
            token.kind == HighlightKind::Keyword && &"def' FROM t"[token.bytes.clone()] == "FROM"
        }));
        assert_eq!(state, HighlightState::default());
    }

    #[test]
    fn mssql_supports_nested_block_comments() {
        let (tokens, state) = highlight_line(
            "/* outer /* inner */ still outer */ SELECT 1",
            HighlightState::default(),
            Dialect::MsSql,
        );
        assert_eq!(state, HighlightState::default());
        assert_eq!(
            tokens
                .iter()
                .find(|token| token.kind == HighlightKind::Keyword)
                .map(|token| &"/* outer /* inner */ still outer */ SELECT 1"[token.bytes.clone()]),
            Some("SELECT")
        );
    }

    #[test]
    fn tokens_cover_input_with_valid_utf8_ranges_for_every_dialect() {
        let samples = [
            "SELECT GETDATE(), COUNT(*) FROM [dbo].[users] WHERE id = 1 -- tail\r\n",
            "SELECT NOW(), `db`.`t`.a, 'x' FROM t WHERE a = 1 # c\n",
            "SELECT datetime('now'), typeof(a), \"t\".\"col\" FROM \"t\";\n",
            "SELECT 'unterminated\nSELECT /* block\n仍然注释 */ 1;",
            "",
            "   \n\t",
        ];
        for dialect in [
            Dialect::Sqlite,
            Dialect::MySql,
            Dialect::MariaDb,
            Dialect::MsSql,
        ] {
            for sample in samples {
                assert_covers(sample, dialect);
            }
        }
    }
}
