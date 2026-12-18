//! Tolerant Transact-SQL (MSSQL) lexer and syntax-aware analysis.
//!
//! The crate still uses `sqlparser` for MySQL/SQLite, but T-SQL completion
//! needs to work on incomplete input and on T-SQL-specific syntax
//! (`WITH (NOLOCK)`, `OPTION (...)`, `MERGE ... USING`, `CREATE INDEX ... ON`,
//! bracket-quoted identifiers such as `[dbo].[t]`). `sqlparser` either refuses
//! incomplete statements or misreads T-SQL clauses, so MSSQL uses this
//! dedicated lexer + tolerant AST analyzer instead.
//!
//! The analyzer is intentionally error-tolerant: every token is visited even
//! when the statement is unfinished, and it extracts:
//! - table references with aliases and roles (FROM/JOIN/APPLY/UPDATE/INTO/
//!   MERGE USING/CREATE INDEX ON/ALTER & DROP targets);
//! - CTE names and output columns;
//! - derived-table aliases and output columns.

use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenKind {
    /// Unquoted identifier or keyword (`users`, `SELECT`, `@var`, `#tmp`).
    Word,
    /// `[name]`, `"name"` or `` `name` `` with the quotes removed/unescaped.
    QuotedIdentifier,
    /// `@variable` / `@@system_variable`.
    Variable,
    /// `#temp` / `##global_temp`.
    TempTable,
    /// Numeric literal.
    Number,
    /// String literal (`'abc'` or `N'abc'`).
    String,
    OpenParen,
    CloseParen,
    Comma,
    Dot,
    Semicolon,
    Equals,
    Star,
    Operator(char),
    Other(char),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    /// Decoded identifier text for quoted identifiers, original slice for
    /// words/keywords and literals.
    pub text: String,
    pub start: usize,
    pub end: usize,
}

impl Token {
    pub fn is_keyword(&self, keyword: &str) -> bool {
        self.kind == TokenKind::Word && self.text.eq_ignore_ascii_case(keyword)
    }

    pub fn keyword_upper(&self) -> Option<String> {
        (self.kind == TokenKind::Word).then(|| self.text.to_ascii_uppercase())
    }

    pub fn is_identifier(&self) -> bool {
        matches!(
            self.kind,
            TokenKind::Word
                | TokenKind::QuotedIdentifier
                | TokenKind::Variable
                | TokenKind::TempTable
        )
    }

    pub fn is_plain_identifier(&self) -> bool {
        matches!(self.kind, TokenKind::Word | TokenKind::QuotedIdentifier)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TsqlStatementKind {
    Select,
    Insert,
    Update,
    Delete,
    Merge,
    CreateIndex,
    CreateTable,
    AlterTable,
    Drop,
    Truncate,
    Create,
    Alter,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TsqlTableRole {
    From,
    Join,
    Apply,
    Into,
    Update,
    Delete,
    MergeTarget,
    MergeSource,
    IndexOn,
    Target,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TsqlTable {
    pub raw: String,
    pub parts: Vec<String>,
    pub table: String,
    pub schema: Option<String>,
    pub database: Option<String>,
    pub alias: Option<String>,
    pub role: TsqlTableRole,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TsqlCte {
    pub name: String,
    pub columns: Vec<String>,
}

/// A derived table: `(SELECT ...) AS alias`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TsqlDerivedTable {
    pub name: String,
    pub columns: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TsqlAnalysis {
    pub statement_kind: Option<TsqlStatementKind>,
    pub tables: Vec<TsqlTable>,
    pub ctes: Vec<TsqlCte>,
    pub derived_tables: Vec<TsqlDerivedTable>,
}

/// Tokenizes T-SQL, keeping bracket/double-quoted identifiers as single
/// identifier tokens and skipping whitespace, strings and (nested) comments.
pub fn lex_tsql(sql: &str) -> Vec<Token> {
    let chars: Vec<(usize, char)> = sql.char_indices().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    let text_len = sql.len();
    while index < chars.len() {
        let (byte, character) = chars[index];
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        // Line comment.
        if character == '-' && index + 1 < chars.len() && chars[index + 1].1 == '-' {
            index += 2;
            while index < chars.len() && chars[index].1 != '\n' {
                index += 1;
            }
            continue;
        }
        // Block comment (T-SQL allows nesting).
        if character == '/' && index + 1 < chars.len() && chars[index + 1].1 == '*' {
            index += 2;
            let mut depth = 1usize;
            while index + 1 < chars.len() && depth > 0 {
                if chars[index].1 == '/' && chars[index + 1].1 == '*' {
                    depth += 1;
                    index += 2;
                } else if chars[index].1 == '*' && chars[index + 1].1 == '/' {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            continue;
        }
        // String literal, including N'...'.
        let is_n_string = (character == 'N' || character == 'n')
            && index + 1 < chars.len()
            && chars[index + 1].1 == '\''
            && (index == 0 || !is_word_char(chars[index - 1].1));
        if character == '\'' || is_n_string {
            let start_char = index;
            if is_n_string {
                index += 1;
            }
            index += 1; // opening quote
            while index < chars.len() {
                if chars[index].1 == '\'' {
                    if index + 1 < chars.len() && chars[index + 1].1 == '\'' {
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
                text_len
            };
            tokens.push(Token {
                kind: TokenKind::String,
                text: sql[start..end].to_string(),
                start,
                end,
            });
            continue;
        }
        // Bracket-quoted identifier: [name] with ]] escape.
        if character == '[' {
            let start = byte;
            index += 1;
            let mut decoded = String::new();
            while index < chars.len() {
                if chars[index].1 == ']' {
                    if index + 1 < chars.len() && chars[index + 1].1 == ']' {
                        decoded.push(']');
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                decoded.push(chars[index].1);
                index += 1;
            }
            let end = if index < chars.len() {
                chars[index].0
            } else {
                text_len
            };
            tokens.push(Token {
                kind: TokenKind::QuotedIdentifier,
                text: decoded,
                start,
                end,
            });
            continue;
        }
        // Double-quoted identifier with "" escape.
        if character == '"' {
            let start = byte;
            index += 1;
            let mut decoded = String::new();
            while index < chars.len() {
                if chars[index].1 == '"' {
                    if index + 1 < chars.len() && chars[index + 1].1 == '"' {
                        decoded.push('"');
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                decoded.push(chars[index].1);
                index += 1;
            }
            let end = if index < chars.len() {
                chars[index].0
            } else {
                text_len
            };
            tokens.push(Token {
                kind: TokenKind::QuotedIdentifier,
                text: decoded,
                start,
                end,
            });
            continue;
        }
        // Backtick-quoted identifier.
        if character == '`' {
            let start = byte;
            index += 1;
            let mut decoded = String::new();
            while index < chars.len() {
                if chars[index].1 == '`' {
                    if index + 1 < chars.len() && chars[index + 1].1 == '`' {
                        decoded.push('`');
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                decoded.push(chars[index].1);
                index += 1;
            }
            let end = if index < chars.len() {
                chars[index].0
            } else {
                text_len
            };
            tokens.push(Token {
                kind: TokenKind::QuotedIdentifier,
                text: decoded,
                start,
                end,
            });
            continue;
        }
        // Numeric literal.
        if character.is_ascii_digit() {
            let start = byte;
            index += 1;
            if character == '0' && index < chars.len() && matches!(chars[index].1, 'x' | 'X') {
                index += 1;
                while index < chars.len() && chars[index].1.is_ascii_hexdigit() {
                    index += 1;
                }
            } else {
                while index < chars.len() && chars[index].1.is_ascii_digit() {
                    index += 1;
                }
                if index + 1 < chars.len()
                    && chars[index].1 == '.'
                    && chars[index + 1].1.is_ascii_digit()
                {
                    index += 1;
                    while index < chars.len() && chars[index].1.is_ascii_digit() {
                        index += 1;
                    }
                }
                if index < chars.len() && matches!(chars[index].1, 'e' | 'E') {
                    let mut look = index + 1;
                    if look < chars.len() && matches!(chars[look].1, '+' | '-') {
                        look += 1;
                    }
                    if look < chars.len() && chars[look].1.is_ascii_digit() {
                        index = look + 1;
                        while index < chars.len() && chars[index].1.is_ascii_digit() {
                            index += 1;
                        }
                    }
                }
            }
            let end = if index < chars.len() {
                chars[index].0
            } else {
                text_len
            };
            tokens.push(Token {
                kind: TokenKind::Number,
                text: sql[start..end].to_string(),
                start,
                end,
            });
            continue;
        }
        // Word / variable / temp table identifier.
        if is_word_char(character) {
            let start = byte;
            index += 1;
            while index < chars.len() && is_word_char(chars[index].1) {
                index += 1;
            }
            let end = if index < chars.len() {
                chars[index].0
            } else {
                text_len
            };
            let word = &sql[start..end];
            let kind = if word.starts_with('@') {
                TokenKind::Variable
            } else if word.starts_with('#') {
                TokenKind::TempTable
            } else {
                TokenKind::Word
            };
            tokens.push(Token {
                kind,
                text: word.to_string(),
                start,
                end,
            });
            continue;
        }
        let kind = match character {
            '(' => TokenKind::OpenParen,
            ')' => TokenKind::CloseParen,
            ',' => TokenKind::Comma,
            '.' => TokenKind::Dot,
            ';' => TokenKind::Semicolon,
            '=' => TokenKind::Equals,
            '*' => TokenKind::Star,
            '+' | '-' | '/' | '%' | '<' | '>' | '!' | '&' | '|' | '^' | '~' | ':' => {
                TokenKind::Operator(character)
            }
            other => TokenKind::Other(other),
        };
        let end = byte + character.len_utf8();
        tokens.push(Token {
            kind,
            text: character.to_string(),
            start: byte,
            end,
        });
        index += 1;
    }
    tokens
}

fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '@' | '#' | '$')
}

fn is_alias_stop_keyword(word: &str) -> bool {
    matches!(
        word,
        "SELECT"
            | "FROM"
            | "WHERE"
            | "GROUP"
            | "ORDER"
            | "HAVING"
            | "JOIN"
            | "INNER"
            | "LEFT"
            | "RIGHT"
            | "FULL"
            | "CROSS"
            | "OUTER"
            | "APPLY"
            | "ON"
            | "USING"
            | "INTO"
            | "VALUES"
            | "SET"
            | "OUTPUT"
            | "OPTION"
            | "WITH"
            | "FOR"
            | "UNION"
            | "EXCEPT"
            | "INTERSECT"
            | "WHEN"
            | "THEN"
            | "ELSE"
            | "END"
            | "AND"
            | "OR"
            | "NOT"
            | "AS"
            | "BY"
            | "PIVOT"
            | "UNPIVOT"
            | "TABLESAMPLE"
            | "INCLUDE"
            | "RETURN"
            | "BEGIN"
            | "IF"
            | "WHILE"
            | "DECLARE"
            | "EXEC"
            | "EXECUTE"
            | "DELETE"
            | "UPDATE"
            | "INSERT"
            | "MERGE"
            | "CREATE"
            | "ALTER"
            | "DROP"
            | "TRUNCATE"
            | "CASE"
    )
}

fn is_projection_stop_keyword(word: &str) -> bool {
    matches!(
        word,
        "FROM"
            | "UNION"
            | "EXCEPT"
            | "INTERSECT"
            | "ORDER"
            | "GROUP"
            | "HAVING"
            | "OPTION"
            | "FOR"
            | "INTO"
    )
}

/// Parses a T-SQL statement (complete or still being typed) and extracts
/// tables, CTEs and derived tables.
pub fn analyze_statement(sql: &str) -> TsqlAnalysis {
    let tokens = lex_tsql(sql);
    analyze_tokens(&tokens)
}

struct Analyzer<'a> {
    tokens: &'a [Token],
    tables: Vec<TsqlTable>,
    ctes: Vec<TsqlCte>,
    derived_tables: Vec<TsqlDerivedTable>,
    seen_tables: HashSet<(String, String)>,
    seen_ctes: HashSet<String>,
    seen_derived: HashSet<String>,
    statement_kind: Option<TsqlStatementKind>,
    body_start: usize,
    cte_body_start: Option<usize>,
}

impl<'a> Analyzer<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self {
            tokens,
            tables: Vec::new(),
            ctes: Vec::new(),
            derived_tables: Vec::new(),
            seen_tables: HashSet::new(),
            seen_ctes: HashSet::new(),
            seen_derived: HashSet::new(),
            statement_kind: None,
            body_start: 0,
            cte_body_start: None,
        }
    }

    fn token(&self, index: usize) -> Option<&'a Token> {
        self.tokens.get(index)
    }

    fn is_keyword(&self, index: usize, keyword: &str) -> bool {
        self.tokens
            .get(index)
            .is_some_and(|token| token.is_keyword(keyword))
    }

    fn push_table(&mut self, table: TsqlTable) {
        let key = (
            table.raw.to_lowercase(),
            table.alias.clone().unwrap_or_default().to_lowercase(),
        );
        if self.seen_tables.insert(key) {
            self.tables.push(table);
        }
    }

    fn push_cte(&mut self, cte: TsqlCte) {
        let key = cte.name.to_lowercase();
        if !key.is_empty() && self.seen_ctes.insert(key) {
            self.ctes.push(cte);
        }
    }

    fn push_derived(&mut self, derived: TsqlDerivedTable) {
        let key = derived.name.to_lowercase();
        if !key.is_empty() && !derived.columns.is_empty() && self.seen_derived.insert(key) {
            self.derived_tables.push(derived);
        }
    }

    fn merge_analysis(&mut self, analysis: TsqlAnalysis) {
        for table in analysis.tables {
            self.push_table(table);
        }
        for cte in analysis.ctes {
            self.push_cte(cte);
        }
        for derived in analysis.derived_tables {
            self.push_derived(derived);
        }
    }

    fn analyze(&mut self) {
        // Skip leading semicolons.
        let mut start = 0usize;
        while self.is_token_kind(start, TokenKind::Semicolon) {
            start += 1;
        }
        self.body_start = start;
        if self.is_keyword(start, "WITH") {
            self.parse_leading_ctes(start);
            self.body_start = self.cte_body_start.unwrap_or(start + 1);
        }
        let verb = self.token(self.body_start).and_then(Token::keyword_upper);
        self.statement_kind = verb.as_deref().map(statement_kind_from_word);
        if let Some(verb) = verb.as_deref() {
            self.collect_statement_targets(verb);
        }
        self.collect_relations();
        self.collect_derived_tables();
    }

    fn is_token_kind(&self, index: usize, kind: TokenKind) -> bool {
        self.tokens
            .get(index)
            .is_some_and(|token| token.kind == kind)
    }

    /// Additional byte offset after parsing leading CTE definitions.
    fn parse_leading_ctes(&mut self, with_index: usize) {
        let mut index = with_index + 1;
        loop {
            let Some(name_token) = self.token(index) else {
                return;
            };
            if !name_token.is_plain_identifier() {
                return;
            }
            let name = name_token.text.clone();
            index += 1;
            let mut declared = Vec::new();
            if self.is_token_kind(index, TokenKind::OpenParen) {
                let (inner_start, inner_end) = match self.group_bounds(index) {
                    Some(bounds) => bounds,
                    None => return,
                };
                declared = identifier_list(&self.tokens[inner_start..inner_end]);
                index = inner_end + 1;
            }
            if !self.is_keyword(index, "AS") {
                return;
            }
            index += 1;
            if !self.is_token_kind(index, TokenKind::OpenParen) {
                return;
            }
            let (inner_start, inner_end) = match self.group_bounds(index) {
                Some(bounds) => bounds,
                None => return,
            };
            let columns = if declared.is_empty() {
                select_projection_columns(&self.tokens[inner_start..inner_end])
            } else {
                declared
            };
            self.push_cte(TsqlCte { name, columns });
            index = inner_end + 1;
            if self.is_token_kind(index, TokenKind::Comma) {
                index += 1;
                continue;
            }
            self.cte_body_start = Some(index);
            return;
        }
    }

    fn group_bounds(&self, open_index: usize) -> Option<(usize, usize)> {
        if !self.is_token_kind(open_index, TokenKind::OpenParen) {
            return None;
        }
        let mut depth = 0i32;
        for (offset, token) in self.tokens[open_index..].iter().enumerate() {
            match token.kind {
                TokenKind::OpenParen => depth += 1,
                TokenKind::CloseParen => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((open_index + 1, open_index + offset));
                    }
                }
                _ => {}
            }
        }
        // Unclosed group: scan to the end of available tokens.
        Some((open_index + 1, self.tokens.len()))
    }

    fn collect_statement_targets(&mut self, verb: &str) {
        let start = self.body_start;
        match verb {
            "CREATE" | "ALTER" => {
                let Some((object, object_index)) = self.create_object(start) else {
                    return;
                };
                match object.as_str() {
                    "INDEX" | "STATISTICS" => {
                        if let Some(on_index) = self.find_keyword_after(object_index + 1, "ON") {
                            if let Some((table, _)) = self.parse_table_name(on_index + 1) {
                                self.push_table(table_for_role(table, TsqlTableRole::IndexOn));
                            }
                        }
                    }
                    "TABLE" if verb == "ALTER" => {
                        if let Some((table, _)) = self.parse_table_name(object_index + 1) {
                            self.push_table(table_for_role(table, TsqlTableRole::Target));
                        }
                    }
                    _ => {}
                }
            }
            "DROP" | "TRUNCATE" => {
                let mut index = start + 1;
                if self.is_keyword(index, "TABLE") {
                    index += 1;
                }
                if let Some((table, _)) = self.parse_table_name(index) {
                    self.push_table(table_for_role(table, TsqlTableRole::Target));
                }
            }
            "UPDATE" => {
                let mut index = start + 1;
                index = self.skip_top_clause(index);
                if let Some((table, _)) = self.parse_table_name(index) {
                    self.push_table(table_for_role(table, TsqlTableRole::Update));
                }
            }
            "DELETE" => {
                let mut index = start + 1;
                index = self.skip_top_clause(index);
                if self.is_keyword(index, "FROM") {
                    return;
                }
                if let Some((table, _)) = self.parse_table_name(index) {
                    self.push_table(table_for_role(table, TsqlTableRole::Delete));
                }
            }
            "MERGE" => {
                let mut index = start + 1;
                index = self.skip_top_clause(index);
                if self.is_keyword(index, "INTO") {
                    return;
                }
                if let Some((table, _)) = self.parse_table_name(index) {
                    self.push_table(table_for_role(table, TsqlTableRole::MergeTarget));
                }
            }
            "INSERT" => {
                if self.is_keyword(start + 1, "BULK") {
                    if let Some((table, _)) = self.parse_table_name(start + 2) {
                        self.push_table(table_for_role(table, TsqlTableRole::Into));
                    }
                }
            }
            _ => {}
        }
    }

    fn skip_top_clause(&self, mut index: usize) -> usize {
        if self.is_keyword(index, "TOP") {
            index += 1;
            if self.is_token_kind(index, TokenKind::OpenParen) {
                if let Some((_, close)) = self.group_bounds(index) {
                    index = close + 1;
                }
            } else {
                index += 1;
            }
            if self.is_keyword(index, "PERCENT") {
                index += 1;
            }
            if self.is_keyword(index, "WITH") && self.is_keyword(index + 1, "TIES") {
                index += 2;
            }
        }
        index
    }

    fn create_object(&self, create_index: usize) -> Option<(String, usize)> {
        let mut index = create_index + 1;
        while index < self.tokens.len() {
            let token = self.token(index)?;
            let word = token.keyword_upper()?;
            if matches!(
                word.as_str(),
                "OR" | "ALTER"
                    | "UNIQUE"
                    | "CLUSTERED"
                    | "NONCLUSTERED"
                    | "COLUMNSTORE"
                    | "PRIMARY"
                    | "XML"
                    | "SPATIAL"
                    | "HASH"
                    | "FULLTEXT"
                    | "EXTERNAL"
                    | "TEMPORARY"
            ) {
                index += 1;
                continue;
            }
            if is_create_object_word(&word) {
                return Some((word, index));
            }
            return None;
        }
        None
    }

    fn find_keyword_after(&self, start: usize, keyword: &str) -> Option<usize> {
        let mut depth = 0i32;
        for index in start..self.tokens.len() {
            match self.tokens[index].kind {
                TokenKind::OpenParen => depth += 1,
                TokenKind::CloseParen => depth -= 1,
                _ if depth == 0 && self.is_keyword(index, keyword) => return Some(index),
                _ => {}
            }
        }
        None
    }

    fn parse_table_name(&self, start: usize) -> Option<(TsqlTable, usize)> {
        let first = self.token(start)?;
        if !first.is_identifier() {
            return None;
        }
        let mut parts = vec![first.text.clone()];
        let mut index = start + 1;
        while self.is_token_kind(index, TokenKind::Dot) {
            index += 1;
            match self.token(index) {
                Some(token) if token.is_identifier() => {
                    parts.push(token.text.clone());
                    index += 1;
                }
                Some(token) if token.kind == TokenKind::Dot => {
                    parts.push(String::new());
                }
                _ => {
                    parts.push(String::new());
                    break;
                }
            }
        }
        let table = parts.last()?.clone();
        if table.is_empty() {
            return None;
        }
        let (database, schema) = match parts.len() {
            0 | 1 => (None, None),
            2 => (None, Some(parts[0].clone())),
            3 => (
                (!parts[0].is_empty()).then(|| parts[0].clone()),
                (!parts[1].is_empty()).then(|| parts[1].clone()),
            ),
            _ => (
                (!parts[0].is_empty()).then(|| parts[0].clone()),
                Some(parts[parts.len() - 2].clone()),
            ),
        };
        let raw = parts
            .iter()
            .filter(|part| !part.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(".");
        Some((
            TsqlTable {
                raw,
                parts,
                table,
                schema,
                database,
                alias: None,
                role: TsqlTableRole::Other,
            },
            index,
        ))
    }

    fn parse_alias(&self, mut index: usize) -> (Option<String>, usize) {
        let had_as = self.is_keyword(index, "AS");
        if had_as {
            index += 1;
        }
        if let Some(token) = self.token(index)
            && token.is_plain_identifier()
            && !(token.kind == TokenKind::Word && is_alias_stop_keyword(&token.text))
        {
            return (Some(token.text.clone()), index + 1);
        }
        if had_as {
            // `AS` without an alias yet: don't consume it.
            return (None, index - 1);
        }
        (None, index)
    }

    /// Consumes one table source (table name, table-valued function, derived
    /// table, or parenthesised join) and returns its table (if any) plus the
    /// index just past its alias/table hints.
    fn consume_table_source(
        &mut self,
        start: usize,
        role: TsqlTableRole,
    ) -> (Option<TsqlTable>, usize) {
        let Some(token) = self.token(start) else {
            return (None, start);
        };
        if token.kind == TokenKind::OpenParen {
            let Some((inner_start, inner_end)) = self.group_bounds(start) else {
                return (None, start);
            };
            let inner = &self.tokens[inner_start..min(inner_end, self.tokens.len())];
            if inner
                .first()
                .is_some_and(|token| token.is_keyword("SELECT") || token.is_keyword("WITH"))
            {
                let nested = analyze_tokens(inner);
                self.merge_analysis(nested);
                let columns = select_projection_columns(inner);
                let mut next = if inner_end < self.tokens.len() {
                    inner_end + 1
                } else {
                    inner_end
                };
                let (alias, after_alias) = self.parse_alias(next);
                next = after_alias;
                let mut declared = Vec::new();
                if self.is_token_kind(next, TokenKind::OpenParen)
                    && let Some((col_start, col_end)) = self.group_bounds(next)
                {
                    declared =
                        identifier_list(&self.tokens[col_start..min(col_end, self.tokens.len())]);
                    next = if col_end < self.tokens.len() {
                        col_end + 1
                    } else {
                        col_end
                    };
                }
                if let Some(alias) = alias {
                    self.push_derived(TsqlDerivedTable {
                        name: alias.clone(),
                        columns: if declared.is_empty() {
                            columns
                        } else {
                            declared
                        },
                    });
                    self.push_table(TsqlTable {
                        raw: alias.clone(),
                        parts: vec![alias.clone()],
                        table: alias,
                        schema: None,
                        database: None,
                        alias: None,
                        role: TsqlTableRole::Other,
                    });
                }
                return (None, next.max(start + 1));
            }
            // Parenthesised join or VALUES source: recurse for inner tables.
            let nested = analyze_tokens(inner);
            self.merge_analysis(nested);
            let close_end = if inner_end < self.tokens.len() {
                inner_end + 1
            } else {
                inner_end
            };
            let (alias, after_alias) = self.parse_alias(close_end);
            let mut next = after_alias;
            let mut declared = Vec::new();
            if self.is_token_kind(next, TokenKind::OpenParen)
                && let Some((col_start, col_end)) = self.group_bounds(next)
            {
                declared =
                    identifier_list(&self.tokens[col_start..min(col_end, self.tokens.len())]);
                next = if col_end < self.tokens.len() {
                    col_end + 1
                } else {
                    col_end
                };
            }
            if inner
                .first()
                .is_some_and(|token| token.is_keyword("VALUES"))
                && let Some(alias) = alias
                && !declared.is_empty()
            {
                self.push_derived(TsqlDerivedTable {
                    name: alias.clone(),
                    columns: declared,
                });
                self.push_table(TsqlTable {
                    raw: alias.clone(),
                    parts: vec![alias.clone()],
                    table: alias,
                    schema: None,
                    database: None,
                    alias: None,
                    role: TsqlTableRole::Other,
                });
            }
            return (None, next.max(start + 1));
        }
        if !token.is_identifier() {
            return (None, start);
        }
        let Some((mut table, mut index)) = self.parse_table_name(start) else {
            return (None, start);
        };
        table.role = role;
        // Table-valued function / column-list parenthesis.
        if self.is_token_kind(index, TokenKind::OpenParen) {
            if let Some((inner_start, inner_end)) = self.group_bounds(index) {
                let inner = &self.tokens[inner_start..min(inner_end, self.tokens.len())];
                let nested = analyze_tokens(inner);
                self.merge_analysis(nested);
                index = if inner_end < self.tokens.len() {
                    inner_end + 1
                } else {
                    inner_end
                };
            }
        }
        let (alias, after_alias) = self.parse_alias(index);
        index = after_alias;
        // Derived/function column alias list after the alias.
        if alias.is_some()
            && self.is_token_kind(index, TokenKind::OpenParen)
            && let Some((_, close)) = self.group_bounds(index)
        {
            index = if close < self.tokens.len() {
                close + 1
            } else {
                close
            };
        }
        if table.table.eq_ignore_ascii_case("OPENJSON") {
            if let Some(alias) = alias {
                self.push_derived(TsqlDerivedTable {
                    name: alias,
                    columns: vec!["key".into(), "value".into(), "type".into()],
                });
            }
            table.alias = None;
        } else {
            table.alias = alias;
        }
        // Table hints: WITH (NOLOCK, ...), TABLESAMPLE (...), FOR SYSTEM_TIME.
        loop {
            if self.is_token_kind(index, TokenKind::OpenParen) {
                if let Some((_, close)) = self.group_bounds(index) {
                    index = if close < self.tokens.len() {
                        close + 1
                    } else {
                        close
                    };
                    continue;
                }
            }
            if self.is_keyword(index, "WITH")
                && self.is_token_kind(index + 1, TokenKind::OpenParen)
                && let Some((_, close)) = self.group_bounds(index + 1)
            {
                index = if close < self.tokens.len() {
                    close + 1
                } else {
                    close
                };
                continue;
            }
            if self.is_keyword(index, "TABLESAMPLE")
                && self.is_token_kind(index + 1, TokenKind::OpenParen)
                && let Some((_, close)) = self.group_bounds(index + 1)
            {
                index = if close < self.tokens.len() {
                    close + 1
                } else {
                    close
                };
                continue;
            }
            if (self.is_keyword(index, "PIVOT") || self.is_keyword(index, "UNPIVOT"))
                && self.is_token_kind(index + 1, TokenKind::OpenParen)
            {
                let is_unpivot = self.is_keyword(index, "UNPIVOT");
                if let Some((inner_start, inner_end)) = self.group_bounds(index + 1) {
                    let inner =
                        &self.tokens[inner_start..min(inner_end, self.tokens.len())];
                    let columns = pivot_output_columns(inner, is_unpivot);
                    let after_group = if inner_end < self.tokens.len() {
                        inner_end + 1
                    } else {
                        inner_end
                    };
                    let (alias, next) = self.parse_alias(after_group);
                    if let Some(alias) = alias {
                        self.push_derived(TsqlDerivedTable {
                            name: alias,
                            columns,
                        });
                    }
                    index = next;
                    continue;
                }
            }
            if self.is_keyword(index, "FOR") && self.is_keyword(index + 1, "SYSTEM_TIME") {
                index += 2;
                let mut depth = 0i32;
                while index < self.tokens.len() {
                    match self.tokens[index].kind {
                        TokenKind::OpenParen => depth += 1,
                        TokenKind::CloseParen => {
                            if depth == 0 {
                                break;
                            }
                            depth -= 1;
                        }
                        TokenKind::Comma if depth == 0 => break,
                        _ => {}
                    }
                    if depth == 0
                        && self.tokens[index].keyword_upper().is_some_and(|word| {
                            matches!(
                                word.as_str(),
                                "WHERE"
                                    | "GROUP"
                                    | "ORDER"
                                    | "HAVING"
                                    | "JOIN"
                                    | "INNER"
                                    | "LEFT"
                                    | "RIGHT"
                                    | "FULL"
                                    | "CROSS"
                                    | "OUTER"
                                    | "APPLY"
                                    | "ON"
                                    | "UNION"
                                    | "EXCEPT"
                                    | "INTERSECT"
                                    | "OPTION"
                                    | "WHEN"
                                    | "SET"
                                    | "OUTPUT"
                                    | "USING"
                            )
                        })
                    {
                        break;
                    }
                    index += 1;
                }
                continue;
            }
            break;
        }
        (Some(table), index.max(start + 1))
    }

    fn parse_source_list(&mut self, mut index: usize, role: TsqlTableRole) -> usize {
        loop {
            let (table, next) = self.consume_table_source(index, role);
            if next <= index {
                break;
            }
            if let Some(table) = table {
                self.push_table(table);
            }
            index = next;
            if self.is_token_kind(index, TokenKind::Comma) {
                index += 1;
                continue;
            }
            break;
        }
        index
    }

    fn collect_relations(&mut self) {
        let allows_merge_using = matches!(self.statement_kind, Some(TsqlStatementKind::Merge))
            || self.tokens.iter().any(|token| token.is_keyword("MERGE"));
        let verb = self
            .statement_kind
            .map(statement_kind_verb)
            .unwrap_or_default();
        let mut index = 0usize;
        while index < self.tokens.len() {
            let token = &self.tokens[index];
            if token.is_keyword("FROM") && self.from_is_relation(index) {
                let next = self.parse_source_list(index + 1, TsqlTableRole::From);
                index = next.max(index + 1);
                continue;
            }
            if token.is_keyword("JOIN") {
                let (table, next) = self.consume_table_source(index + 1, TsqlTableRole::Join);
                if let Some(table) = table {
                    self.push_table(table);
                }
                index = next.max(index + 1);
                continue;
            }
            if token.is_keyword("APPLY") {
                let (table, next) = self.consume_table_source(index + 1, TsqlTableRole::Apply);
                if let Some(table) = table {
                    self.push_table(table);
                }
                index = next.max(index + 1);
                continue;
            }
            if token.is_keyword("USING") && allows_merge_using {
                let next = self.parse_source_list(index + 1, TsqlTableRole::MergeSource);
                index = next.max(index + 1);
                continue;
            }
            if token.is_keyword("INTO") && matches!(verb, "INSERT" | "MERGE" | "UPDATE" | "DELETE")
            {
                let role = if verb == "MERGE" {
                    TsqlTableRole::MergeTarget
                } else {
                    TsqlTableRole::Into
                };
                let (table, next) = self.consume_table_source(index + 1, role);
                if let Some(table) = table {
                    self.push_table(table);
                }
                index = next.max(index + 1);
                continue;
            }
            index += 1;
        }
    }

    fn from_is_relation(&self, from_index: usize) -> bool {
        let Some(next) = self.tokens.get(from_index + 1) else {
            return false;
        };
        if matches!(next.kind, TokenKind::String | TokenKind::Variable) {
            return false;
        }
        if next.keyword_upper().is_some_and(|word| {
            matches!(word.as_str(), "DISK" | "TAPE" | "WHERE" | "GROUP" | "ORDER")
        }) {
            return false;
        }
        // FETCH NEXT FROM cursor / RESTORE ... FROM DISK / BULK INSERT ... FROM 'file'
        let mut looked = 0usize;
        let mut cursor = from_index;
        while cursor > 0 && looked < 5 {
            cursor -= 1;
            if let Some(word) = self.tokens[cursor].keyword_upper() {
                if matches!(word.as_str(), "FETCH" | "RESTORE" | "BACKUP" | "BULK") {
                    return false;
                }
                looked += 1;
            }
        }
        true
    }

    fn collect_derived_tables(&mut self) {
        let mut index = 0usize;
        while index < self.tokens.len() {
            if self.tokens[index].kind == TokenKind::OpenParen
                && let Some(next) = self.tokens.get(index + 1)
                && (next.is_keyword("SELECT") || next.is_keyword("WITH"))
                && let Some((inner_start, inner_end)) = self.group_bounds(index)
            {
                let inner = &self.tokens[inner_start..min(inner_end, self.tokens.len())];
                let after = if inner_end < self.tokens.len() {
                    inner_end + 1
                } else {
                    inner_end
                };
                let (alias, after_alias) = self.parse_alias(after);
                if let Some(alias) = alias {
                    let mut columns = select_projection_columns(inner);
                    if self.is_token_kind(after_alias, TokenKind::OpenParen)
                        && let Some((col_start, col_end)) = self.group_bounds(after_alias)
                    {
                        let declared = identifier_list(
                            &self.tokens[col_start..min(col_end, self.tokens.len())],
                        );
                        if !declared.is_empty() {
                            columns = declared;
                        }
                    }
                    self.push_derived(TsqlDerivedTable {
                        name: alias,
                        columns,
                    });
                }
            }
            index += 1;
        }
    }
}

fn statement_kind_from_word(word: &str) -> TsqlStatementKind {
    match word {
        "SELECT" | "WITH" => TsqlStatementKind::Select,
        "INSERT" => TsqlStatementKind::Insert,
        "UPDATE" => TsqlStatementKind::Update,
        "DELETE" => TsqlStatementKind::Delete,
        "MERGE" => TsqlStatementKind::Merge,
        "CREATE" => TsqlStatementKind::Create,
        "ALTER" => TsqlStatementKind::Alter,
        "DROP" => TsqlStatementKind::Drop,
        "TRUNCATE" => TsqlStatementKind::Truncate,
        _ => TsqlStatementKind::Other,
    }
}

fn statement_kind_verb(kind: TsqlStatementKind) -> &'static str {
    match kind {
        TsqlStatementKind::Select => "SELECT",
        TsqlStatementKind::Insert => "INSERT",
        TsqlStatementKind::Update => "UPDATE",
        TsqlStatementKind::Delete => "DELETE",
        TsqlStatementKind::Merge => "MERGE",
        TsqlStatementKind::Create
        | TsqlStatementKind::CreateIndex
        | TsqlStatementKind::CreateTable => "CREATE",
        TsqlStatementKind::Alter | TsqlStatementKind::AlterTable => "ALTER",
        TsqlStatementKind::Drop => "DROP",
        TsqlStatementKind::Truncate => "TRUNCATE",
        TsqlStatementKind::Other => "",
    }
}

fn is_create_object_word(word: &str) -> bool {
    matches!(
        word,
        "TABLE"
            | "VIEW"
            | "INDEX"
            | "PROCEDURE"
            | "PROC"
            | "FUNCTION"
            | "TRIGGER"
            | "DATABASE"
            | "SCHEMA"
            | "USER"
            | "ROLE"
            | "LOGIN"
            | "SEQUENCE"
            | "SYNONYM"
            | "TYPE"
            | "STATISTICS"
            | "PARTITION"
            | "AGGREGATE"
            | "RULE"
            | "DEFAULT"
            | "ASSEMBLY"
            | "CREDENTIAL"
            | "ENDPOINT"
    )
}

fn table_for_role(mut table: TsqlTable, role: TsqlTableRole) -> TsqlTable {
    table.role = role;
    table
}

fn analyze_tokens(tokens: &[Token]) -> TsqlAnalysis {
    if tokens.is_empty() {
        return TsqlAnalysis::default();
    }
    let mut analyzer = Analyzer::new(tokens);
    // Additional field used while parsing leading CTE definitions.
    analyzer.analyze();
    TsqlAnalysis {
        statement_kind: analyzer.statement_kind,
        tables: analyzer.tables,
        ctes: analyzer.ctes,
        derived_tables: analyzer.derived_tables,
    }
}

fn pivot_output_columns(inner: &[Token], is_unpivot: bool) -> Vec<String> {
    if is_unpivot {
        let mut value_column = None;
        let mut pivot_column = None;
        let mut i = 0usize;
        while i < inner.len() {
            if inner[i].is_keyword("FOR") {
                if i > 0 && inner[i - 1].is_plain_identifier() {
                    value_column = Some(inner[i - 1].text.clone());
                }
                if i + 1 < inner.len() && inner[i + 1].is_plain_identifier() {
                    pivot_column = Some(inner[i + 1].text.clone());
                }
                break;
            }
            i += 1;
        }
        let mut columns = Vec::new();
        if let Some(column) = value_column {
            columns.push(column);
        }
        if let Some(column) = pivot_column {
            columns.push(column);
        }
        return columns;
    }
    // PIVOT (agg FOR col IN (v1, v2)): output columns are the IN values.
    let mut index = 0usize;
    while index < inner.len() {
        if inner[index].is_keyword("IN")
            && index + 1 < inner.len()
            && inner[index + 1].kind == TokenKind::OpenParen
        {
            let mut depth = 0i32;
            let mut start = None;
            let mut end = inner.len();
            for (offset, token) in inner[index + 1..].iter().enumerate() {
                match token.kind {
                    TokenKind::OpenParen => {
                        depth += 1;
                        if depth == 1 {
                            start = Some(index + 1 + offset + 1);
                        }
                    }
                    TokenKind::CloseParen => {
                        depth -= 1;
                        if depth == 0 {
                            end = index + 1 + offset;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(start) = start {
                return identifier_list(&inner[start..min(end, inner.len())]);
            }
            return Vec::new();
        }
        index += 1;
    }
    Vec::new()
}

fn identifier_list(tokens: &[Token]) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    for token in tokens {
        if token.is_plain_identifier() {
            let name = token.text.clone();
            if !name.is_empty() && seen.insert(name.to_lowercase()) {
                names.push(name);
            }
        }
    }
    names
}

/// Extracts output column names from a `SELECT` projection list (tolerant of
/// unfinished projections).
fn select_projection_columns(tokens: &[Token]) -> Vec<String> {
    let start = find_select_list_start(tokens);
    let Some(mut index) = start else {
        return Vec::new();
    };
    // Skip DISTINCT / ALL.
    if tokens
        .get(index)
        .is_some_and(|token| token.is_keyword("DISTINCT") || token.is_keyword("ALL"))
    {
        index += 1;
    }
    // Skip TOP (expr) | n [PERCENT] [WITH TIES].
    if tokens
        .get(index)
        .is_some_and(|token| token.is_keyword("TOP"))
    {
        index += 1;
        if tokens
            .get(index)
            .is_some_and(|token| token.kind == TokenKind::OpenParen)
        {
            index = skip_group(tokens, index);
        } else {
            index += 1;
        }
        if tokens
            .get(index)
            .is_some_and(|token| token.is_keyword("PERCENT"))
        {
            index += 1;
        }
        if tokens
            .get(index)
            .is_some_and(|token| token.is_keyword("WITH"))
            && tokens
                .get(index + 1)
                .is_some_and(|token| token.is_keyword("TIES"))
        {
            index += 2;
        }
    }
    let mut items: Vec<Vec<&Token>> = vec![Vec::new()];
    let mut depth = 0i32;
    let mut stop = false;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.kind {
            TokenKind::OpenParen => {
                depth += 1;
                items.last_mut().expect("item").push(token);
            }
            TokenKind::CloseParen => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                items.last_mut().expect("item").push(token);
            }
            TokenKind::Comma if depth == 0 => {
                items.push(Vec::new());
            }
            _ => {
                if depth == 0
                    && token
                        .keyword_upper()
                        .is_some_and(|word| is_projection_stop_keyword(&word))
                {
                    stop = true;
                }
                if !stop && depth == 0 {
                    items.last_mut().expect("item").push(token);
                }
            }
        }
        if stop {
            break;
        }
        index += 1;
    }
    let mut columns = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        if let Some(name) = projection_output_name(&item)
            && seen.insert(name.to_lowercase())
        {
            columns.push(name);
        }
    }
    columns
}

/// Finds the index of the first projection token after a SELECT keyword.
fn find_select_list_start(tokens: &[Token]) -> Option<usize> {
    let mut index = 0usize;
    let mut depth = 0i32;
    while index < tokens.len() {
        match tokens[index].kind {
            TokenKind::OpenParen => depth += 1,
            TokenKind::CloseParen => depth -= 1,
            _ => {}
        }
        if depth == 0 && tokens[index].is_keyword("SELECT") {
            return Some(index + 1);
        }
        // Skip a leading WITH ... AS (...) CTE definition so the main SELECT
        // projection is used.
        if depth == 0
            && tokens[index].is_keyword("WITH")
            && tokens
                .get(index + 1)
                .is_some_and(|token| token.is_plain_identifier())
        {
            let mut cursor = index + 2;
            while cursor < tokens.len() {
                if tokens[cursor].kind == TokenKind::OpenParen {
                    cursor = skip_group(tokens, cursor);
                    if tokens
                        .get(cursor)
                        .is_some_and(|token| token.kind == TokenKind::Comma)
                    {
                        cursor += 2; // comma then next cte name
                        continue;
                    }
                    index = cursor;
                    break;
                }
                cursor += 1;
            }
            if cursor >= tokens.len() {
                break;
            }
            continue;
        }
        index += 1;
    }
    None
}

fn skip_group(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0i32;
    for (offset, token) in tokens[open..].iter().enumerate() {
        match token.kind {
            TokenKind::OpenParen => depth += 1,
            TokenKind::CloseParen => {
                depth -= 1;
                if depth == 0 {
                    return open + offset + 1;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

fn projection_output_name(item: &[&Token]) -> Option<String> {
    if item.is_empty() {
        return None;
    }
    let first = item[0];
    let last = *item.last()?;
    // Skip `*` and `alias.*`.
    if item.iter().any(|token| token.kind == TokenKind::Star) {
        let only_star = item.len() == 1;
        let qualified_star = item.len() == 3
            && item[0].is_identifier()
            && item[1].kind == TokenKind::Dot
            && item[2].kind == TokenKind::Star;
        if only_star || qualified_star {
            return None;
        }
    }
    // T-SQL old-style alias: `column_alias = expression`.
    if item.len() >= 3
        && first.is_plain_identifier()
        && item[1].kind == TokenKind::Equals
        && !is_alias_stop_keyword(&first.text)
    {
        return Some(first.text.clone());
    }
    // `expression AS alias`.
    if let Some(as_index) = top_level_as_index(item)
        && let Some(alias) = item.get(as_index + 1)
        && alias.is_plain_identifier()
        && !(alias.kind == TokenKind::Word && is_alias_stop_keyword(&alias.text))
        && as_index + 2 == item.len()
    {
        return Some(alias.text.clone());
    }
    // Bare column / qualified column (`col`, `t.col`).
    if is_identifier_chain(item) {
        let name = last.text.clone();
        if !name.is_empty() && !(last.kind == TokenKind::Word && is_alias_stop_keyword(&name)) {
            return Some(name);
        }
    }
    // Implicit alias: `expression alias` (reject binary expressions like a + b).
    if item.len() >= 2
        && last.is_plain_identifier()
        && !(last.kind == TokenKind::Word && is_alias_stop_keyword(&last.text))
    {
        let previous = item[item.len() - 2];
        if previous.kind != TokenKind::Dot
            && !matches!(previous.kind, TokenKind::Operator(_) | TokenKind::Equals)
            && !previous.is_keyword("CASE")
            && !previous.is_keyword("WHEN")
            && !previous.is_keyword("THEN")
            && !previous.is_keyword("ELSE")
        {
            return Some(last.text.clone());
        }
    }
    None
}

fn top_level_as_index(item: &[&Token]) -> Option<usize> {
    let mut depth = 0i32;
    let mut found = None;
    for (index, token) in item.iter().enumerate() {
        match token.kind {
            TokenKind::OpenParen => depth += 1,
            TokenKind::CloseParen => depth -= 1,
            _ if depth == 0 && token.is_keyword("AS") => found = Some(index),
            _ => {}
        }
    }
    found
}

fn is_identifier_chain(item: &[&Token]) -> bool {
    if item.is_empty() || !item[0].is_plain_identifier() {
        return false;
    }
    let mut expect_identifier = false;
    for token in item.iter().skip(1) {
        match token.kind {
            TokenKind::Dot => {
                if expect_identifier {
                    return false;
                }
                expect_identifier = true;
            }
            _ if expect_identifier && token.is_plain_identifier() => {
                expect_identifier = false;
            }
            _ => return false,
        }
    }
    !expect_identifier
}

fn min(left: usize, right: usize) -> usize {
    if left < right { left } else { right }
}
