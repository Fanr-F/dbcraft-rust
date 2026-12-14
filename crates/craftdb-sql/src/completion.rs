use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::dialect::Dialect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CompletionKind {
    Keyword,
    Function,
    Type,
    Table,
    Column,
    Schema,
    Snippet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub insert: String,
    pub detail: String,
    pub kind: CompletionKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub tables: Vec<TableInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableInfo {
    pub schema: Option<String>,
    pub name: String,
    pub columns: Vec<ColumnInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
}

pub struct CompletionEngine {
    dialect: Dialect,
    catalog: Catalog,
}

impl CompletionEngine {
    pub fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            catalog: Catalog::default(),
        }
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = catalog;
    }

    /// Completions for the word before `cursor_byte`.
    ///
    /// This is deliberately conservative: it knows keywords, functions, types
    /// and the loaded catalog, plus a handful of snippets. Context analysis is
    /// limited to "after FROM/JOIN we suggest tables, otherwise columns and
    /// keywords"; the full engine will grow from this.
    pub fn complete(&self, sql: &str, cursor_byte: usize) -> Vec<Completion> {
        let cursor = floor_char_boundary(sql, cursor_byte.min(sql.len()));
        let before = &sql[..cursor];
        let (prefix, qualifier) = word_before(before);
        let prefix_lower = prefix.to_lowercase();

        let mut items = Vec::new();

        if let Some(qualifier) = qualifier {
            if let Some(table) = self.table_by_qualifier(&qualifier, sql) {
                for column in &table.columns {
                    items.push(Completion {
                        label: column.name.clone(),
                        insert: quote_identifier(&column.name, self.dialect),
                        detail: column.data_type.clone(),
                        kind: CompletionKind::Column,
                    });
                }
            }
        } else {
            let context = context_before(before, self.dialect);
            let wants_tables =
                matches!(context, Some("FROM" | "JOIN" | "INTO" | "UPDATE" | "TABLE"));

            if wants_tables {
                self.push_tables(&mut items);
            } else {
                self.push_keywords(&mut items);
                self.push_functions(&mut items);
                self.push_types(&mut items);
                self.push_tables(&mut items);
                let referenced = self.referenced_tables(sql);
                self.push_columns(&mut items, &referenced);
                self.push_snippets(&mut items);
            }
        }

        let mut seen = BTreeMap::new();
        for item in items {
            let key = item.label.to_lowercase();
            if prefix_lower.is_empty() || key.starts_with(&prefix_lower) {
                seen.entry(key).or_insert(item);
            }
        }

        let mut items: Vec<Completion> = seen.into_values().collect();
        items.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
        });
        items.truncate(200);
        items
    }

    fn push_tables(&self, out: &mut Vec<Completion>) {
        for table in &self.catalog.tables {
            let label = match &table.schema {
                Some(schema) if !schema.is_empty() => format!("{schema}.{}", table.name),
                _ => table.name.clone(),
            };
            out.push(Completion {
                label,
                insert: quote_identifier(&table.name, self.dialect),
                detail: "table".into(),
                kind: CompletionKind::Table,
            });
        }
    }

    fn push_columns(&self, out: &mut Vec<Completion>, referenced: &[&TableInfo]) {
        let mut seen = std::collections::BTreeSet::new();
        if referenced.is_empty() {
            for table in &self.catalog.tables {
                self.push_table_columns(out, &mut seen, table);
            }
        } else {
            for table in referenced {
                self.push_table_columns(out, &mut seen, table);
            }
        }
    }

    fn push_table_columns(
        &self,
        out: &mut Vec<Completion>,
        seen: &mut std::collections::BTreeSet<String>,
        table: &TableInfo,
    ) {
        for column in &table.columns {
            if seen.insert(column.name.to_lowercase()) {
                out.push(Completion {
                    label: column.name.clone(),
                    insert: quote_identifier(&column.name, self.dialect),
                    detail: format!("{} · {}", table.name, column.data_type),
                    kind: CompletionKind::Column,
                });
            }
        }
    }

    /// Tables mentioned after FROM / JOIN / UPDATE / INTO in the current
    /// statement. Used to keep unqualified column suggestions relevant.
    fn referenced_tables(&self, sql: &str) -> Vec<&TableInfo> {
        let names = referenced_table_names(sql, self.dialect);
        let mut tables = Vec::new();
        for name in names {
            for table in &self.catalog.tables {
                if table.name.eq_ignore_ascii_case(&name) && !tables.contains(&table) {
                    tables.push(table);
                }
            }
        }
        tables
    }

    fn push_keywords(&self, out: &mut Vec<Completion>) {
        for keyword in keywords(self.dialect) {
            out.push(Completion {
                label: (*keyword).to_string(),
                insert: (*keyword).to_string(),
                detail: "keyword".into(),
                kind: CompletionKind::Keyword,
            });
        }
    }

    fn push_functions(&self, out: &mut Vec<Completion>) {
        for function in functions(self.dialect) {
            out.push(Completion {
                label: (*function).to_string(),
                insert: format!("{function}("),
                detail: "function".into(),
                kind: CompletionKind::Function,
            });
        }
    }

    fn push_types(&self, out: &mut Vec<Completion>) {
        for ty in types(self.dialect) {
            out.push(Completion {
                label: (*ty).to_string(),
                insert: (*ty).to_string(),
                detail: "type".into(),
                kind: CompletionKind::Type,
            });
        }
    }

    fn push_snippets(&self, out: &mut Vec<Completion>) {
        for (short, body) in snippets(self.dialect) {
            out.push(Completion {
                label: format!("{short} (snippet)"),
                insert: (*body).to_string(),
                detail: "snippet".into(),
                kind: CompletionKind::Snippet,
            });
        }
    }

    fn table_by_qualifier(&self, qualifier: &str, before: &str) -> Option<&TableInfo> {
        let lower = qualifier.to_lowercase();
        if let Some(table) = self
            .catalog
            .tables
            .iter()
            .find(|table| table.name.eq_ignore_ascii_case(&lower))
        {
            return Some(table);
        }
        let alias = alias_table(before, &lower, self.dialect)?;
        self.catalog
            .tables
            .iter()
            .find(|table| table.name.eq_ignore_ascii_case(&alias))
    }
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ScanToken {
    Word(String),
    Dot,
    OpenParen,
}

fn scan_tokens(sql: &str, dialect: Dialect) -> Vec<ScanToken> {
    let chars: Vec<char> = sql.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let current = chars[i];
        if current.is_whitespace() {
            i += 1;
            continue;
        }
        if current == '-' && chars.get(i + 1) == Some(&'-') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if current == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if current == '#' && dialect.is_mysql_family() {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if current == '\'' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && dialect.is_mysql_family() {
                    i += 2;
                    continue;
                }
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if current == '"' || current == '`' || (current == '[' && dialect.is_mssql()) {
            let close = if current == '[' { ']' } else { current };
            i += 1;
            let mut word = String::new();
            while i < chars.len() {
                if chars[i] == close {
                    if chars.get(i + 1) == Some(&close) {
                        word.push(close);
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                word.push(chars[i]);
                i += 1;
            }
            tokens.push(ScanToken::Word(word));
            continue;
        }
        if current.is_alphanumeric() || current == '_' || current == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            tokens.push(ScanToken::Word(chars[start..i].iter().collect()));
            continue;
        }
        match current {
            '.' => tokens.push(ScanToken::Dot),
            '(' => tokens.push(ScanToken::OpenParen),
            _ => {}
        }
        i += 1;
    }
    tokens
}

fn referenced_table_names(sql: &str, dialect: Dialect) -> Vec<String> {
    let tokens = scan_tokens(sql, dialect);
    let mut names = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let ScanToken::Word(word) = token else {
            continue;
        };
        if !matches!(
            word.to_ascii_uppercase().as_str(),
            "FROM" | "JOIN" | "UPDATE" | "INTO"
        ) {
            continue;
        }
        let mut next = index + 1;
        if let Some(ScanToken::Word(word)) = tokens.get(next)
            && word.eq_ignore_ascii_case("ONLY")
        {
            next += 1;
        }
        let Some(ScanToken::Word(mut name)) = tokens.get(next).cloned() else {
            continue;
        };
        while matches!(tokens.get(next + 1), Some(ScanToken::Dot)) {
            let Some(ScanToken::Word(part)) = tokens.get(next + 2) else {
                break;
            };
            name = part.clone();
            next += 2;
        }
        names.push(name);
    }
    names
}

fn word_before(before: &str) -> (String, Option<String>) {
    let chars: Vec<char> = before.chars().collect();
    let end = chars.len();

    // `table.` at the cursor: the prefix is still empty, but the table is known.
    if end > 0 && chars[end - 1] == '.' {
        let dot = end - 1;
        let mut start = dot;
        while start > 0 && is_word_char(chars[start - 1]) {
            start -= 1;
        }
        let qualifier = if start < dot {
            Some(chars[start..dot].iter().collect())
        } else {
            None
        };
        return (String::new(), qualifier);
    }

    // Only the contiguous word touching the cursor counts. Space before the
    // cursor means "no prefix yet", which is what completion after SELECT
    // expects.
    if end == 0 || !is_word_char(chars[end - 1]) {
        return (String::new(), None);
    }

    let mut start = end;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let prefix: String = chars[start..end].iter().collect();

    let qualifier = if start > 0 && chars[start - 1] == '.' {
        let dot = start - 1;
        let mut qualifier_start = dot;
        while qualifier_start > 0 && is_word_char(chars[qualifier_start - 1]) {
            qualifier_start -= 1;
        }
        if qualifier_start < dot {
            Some(chars[qualifier_start..dot].iter().collect())
        } else {
            None
        }
    } else {
        None
    };

    (prefix, qualifier)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn context_before(before: &str, dialect: Dialect) -> Option<&'static str> {
    let masked = crate::mask::mask_sql(before, dialect);
    let upper = masked.to_ascii_uppercase();
    let word = upper
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .rfind(|word| !word.is_empty())?;
    Some(match word {
        "FROM" => "FROM",
        "JOIN" => "JOIN",
        "INTO" => "INTO",
        "UPDATE" => "UPDATE",
        "TABLE" => "TABLE",
        _ => "OTHER",
    })
}

fn alias_table(before: &str, alias: &str, dialect: Dialect) -> Option<String> {
    let masked = crate::mask::mask_sql(before, dialect);
    let tokens: Vec<&str> = masked
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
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

fn quote_identifier(name: &str, dialect: Dialect) -> String {
    let needs_quote = name.is_empty()
        || name.chars().next().is_some_and(|c| c.is_ascii_digit())
        || name
            .chars()
            .any(|c| !(c.is_alphanumeric() || c == '_' || c == '$'));
    if !needs_quote {
        return name.to_string();
    }
    match dialect {
        Dialect::MsSql => format!("[{}]", name.replace(']', "]]")),
        Dialect::MySql | Dialect::MariaDb => format!("`{}`", name.replace('`', "``")),
        Dialect::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

fn keywords(dialect: Dialect) -> Vec<&'static str> {
    const COMMON: &[&str] = &[
        "ADD",
        "ALL",
        "ALTER",
        "AND",
        "AS",
        "ASC",
        "BEGIN",
        "BETWEEN",
        "BY",
        "CASE",
        "CAST",
        "CHECK",
        "COLUMN",
        "COMMIT",
        "CONSTRAINT",
        "CREATE",
        "CROSS",
        "DEFAULT",
        "DELETE",
        "DESC",
        "DISTINCT",
        "DROP",
        "ELSE",
        "END",
        "EXISTS",
        "EXPLAIN",
        "FALSE",
        "FOREIGN",
        "FROM",
        "FULL",
        "GROUP",
        "HAVING",
        "IN",
        "INDEX",
        "INNER",
        "INSERT",
        "INTO",
        "IS",
        "JOIN",
        "KEY",
        "LEFT",
        "LIKE",
        "LIMIT",
        "NOT",
        "NULL",
        "OFFSET",
        "ON",
        "OR",
        "ORDER",
        "OUTER",
        "PRIMARY",
        "REFERENCES",
        "RIGHT",
        "ROLLBACK",
        "SELECT",
        "SET",
        "TABLE",
        "THEN",
        "TRANSACTION",
        "TRUE",
        "UNION",
        "UNIQUE",
        "UPDATE",
        "VALUES",
        "VIEW",
        "WHEN",
        "WHERE",
        "WITH",
    ];
    const MYSQL: &[&str] = &[
        "AUTO_INCREMENT",
        "CHANGE",
        "DELIMITER",
        "ENGINE",
        "FORCE",
        "IGNORE",
        "LOCK",
        "MODIFY",
        "RENAME",
        "REPLACE",
        "SHOW",
        "TRUNCATE",
        "USE",
    ];
    const MARIADB: &[&str] = &[
        "AUTO_INCREMENT",
        "DELIMITER",
        "ENGINE",
        "REPLACE",
        "SHOW",
        "TRUNCATE",
        "USE",
    ];
    const MSSQL: &[&str] = &[
        "APPLY",
        "CATCH",
        "CLUSTERED",
        "DBCC",
        "GO",
        "IDENTITY",
        "IF",
        "MERGE",
        "NOLOCK",
        "OUTPUT",
        "PIVOT",
        "PROC",
        "RAISERROR",
        "TOP",
        "TRAN",
        "TRY",
        "UNPIVOT",
        "USE",
        "WAITFOR",
    ];
    const SQLITE: &[&str] = &[
        "AUTOINCREMENT",
        "ATTACH",
        "DETACH",
        "GLOB",
        "PRAGMA",
        "REINDEX",
        "REPLACE",
        "VACUUM",
        "WITHOUT",
    ];

    let specific = match dialect {
        Dialect::Sqlite => SQLITE,
        Dialect::MySql => MYSQL,
        Dialect::MariaDb => MARIADB,
        Dialect::MsSql => MSSQL,
    };
    let mut list: Vec<&'static str> = specific.iter().chain(COMMON.iter()).copied().collect();
    list.sort_unstable();
    list.dedup();
    list
}

fn functions(dialect: Dialect) -> Vec<&'static str> {
    let mut list = vec![
        "ABS",
        "AVG",
        "CAST",
        "COALESCE",
        "CONCAT",
        "COUNT",
        "CURRENT_DATE",
        "CURRENT_TIME",
        "CURRENT_TIMESTAMP",
        "DATE",
        "IFNULL",
        "LENGTH",
        "LOWER",
        "MAX",
        "MIN",
        "NULLIF",
        "REPLACE",
        "ROUND",
        "SUBSTR",
        "SUBSTRING",
        "SUM",
        "TRIM",
        "UPPER",
    ];
    match dialect {
        Dialect::MsSql => list.extend([
            "CHARINDEX",
            "CONVERT",
            "DATEADD",
            "DATEDIFF",
            "DATENAME",
            "DATEPART",
            "FORMAT",
            "GETDATE",
            "GETUTCDATE",
            "IIF",
            "ISNULL",
            "LEN",
            "NEWID",
            "ROW_NUMBER",
            "STRING_AGG",
            "TRY_CONVERT",
        ]),
        Dialect::MySql | Dialect::MariaDb => list.extend([
            "DATE_FORMAT",
            "DATEDIFF",
            "GROUP_CONCAT",
            "JSON_EXTRACT",
            "JSON_OBJECT",
            "NOW",
            "REGEXP_REPLACE",
            "STR_TO_DATE",
            "TIMESTAMPDIFF",
        ]),
        Dialect::Sqlite => list.extend([
            "CHANGES",
            "DATETIME",
            "GROUP_CONCAT",
            "JSON",
            "JSON_ARRAY",
            "JSON_EXTRACT",
            "JULIANDAY",
            "PRINTF",
            "STRFTIME",
            "TOTAL_CHANGES",
            "TYPEOF",
        ]),
    }
    list.sort_unstable();
    list.dedup();
    list
}

fn types(dialect: Dialect) -> Vec<&'static str> {
    let mut list = vec![
        "BIGINT",
        "BLOB",
        "BOOLEAN",
        "CHAR",
        "DATE",
        "DATETIME",
        "DECIMAL",
        "DOUBLE",
        "FLOAT",
        "INT",
        "INTEGER",
        "NUMERIC",
        "REAL",
        "SMALLINT",
        "TEXT",
        "TIME",
        "TIMESTAMP",
        "TINYINT",
        "VARCHAR",
        "XML",
    ];
    match dialect {
        Dialect::MsSql => list.extend([
            "BINARY",
            "BIT",
            "DATETIME2",
            "DATETIMEOFFSET",
            "IMAGE",
            "MONEY",
            "NCHAR",
            "NTEXT",
            "NVARCHAR",
            "ROWVERSION",
            "SMALLDATETIME",
            "SMALLMONEY",
            "UNIQUEIDENTIFIER",
            "VARBINARY",
        ]),
        Dialect::MySql | Dialect::MariaDb => list.extend([
            "DATETIME",
            "ENUM",
            "JSON",
            "LONGBLOB",
            "LONGTEXT",
            "MEDIUMINT",
            "MEDIUMTEXT",
            "SET",
            "TINYTEXT",
            "YEAR",
        ]),
        Dialect::Sqlite => list.extend(["ANY", "INT2", "INT8", "VARYING CHARACTER"]),
    }
    list.sort_unstable();
    list.dedup();
    list
}

fn snippets(dialect: Dialect) -> &'static [(&'static str, &'static str)] {
    match dialect {
        Dialect::MsSql => &[
            ("sel", "SELECT TOP (100) *\nFROM "),
            ("selc", "SELECT COUNT(*)\nFROM \nWHERE ;"),
            ("ins", "INSERT INTO  ()\nVALUES ();"),
            ("insel", "INSERT INTO  ()\nSELECT \nFROM ;"),
            ("upd", "UPDATE  SET \nWHERE ;"),
            ("del", "DELETE FROM \nWHERE ;"),
            ("join", "SELECT *\nFROM a\nJOIN b ON a.id = b.a_id\nWHERE ;"),
            ("leftjoin", "SELECT *\nFROM a\nLEFT JOIN b ON a.id = b.a_id\nWHERE ;"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
            ("case", "CASE\n    WHEN  THEN \n    ELSE \nEND"),
            ("idx", "CREATE INDEX  ON  ();"),
            ("view", "CREATE VIEW  AS\nSELECT *\nFROM ;"),
            (
                "upsert",
                "MERGE INTO  AS target\nUSING  AS source ON target.id = source.id\nWHEN MATCHED THEN UPDATE SET \nWHEN NOT MATCHED THEN INSERT () VALUES ();",
            ),
            ("tran", "BEGIN TRANSACTION;\n\nCOMMIT TRANSACTION;"),
        ],
        Dialect::MySql | Dialect::MariaDb => &[
            ("sel", "SELECT *\nFROM \nLIMIT 100;"),
            ("selc", "SELECT COUNT(*)\nFROM \nWHERE ;"),
            ("ins", "INSERT INTO  ()\nVALUES ();"),
            ("insel", "INSERT INTO  ()\nSELECT \nFROM ;"),
            ("upd", "UPDATE  SET \nWHERE ;"),
            ("del", "DELETE FROM \nWHERE ;"),
            ("join", "SELECT *\nFROM a\nJOIN b ON a.id = b.a_id\nWHERE ;"),
            ("leftjoin", "SELECT *\nFROM a\nLEFT JOIN b ON a.id = b.a_id\nWHERE ;"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
            ("case", "CASE\n    WHEN  THEN \n    ELSE \nEND"),
            ("idx", "CREATE INDEX  ON  ();"),
            ("view", "CREATE VIEW  AS\nSELECT *\nFROM ;"),
            (
                "upsert",
                "INSERT INTO  ()\nVALUES ()\nON DUPLICATE KEY UPDATE ;",
            ),
            ("tran", "START TRANSACTION;\n\nCOMMIT;"),
        ],
        Dialect::Sqlite => &[
            ("sel", "SELECT *\nFROM \nLIMIT 100;"),
            ("selc", "SELECT COUNT(*)\nFROM \nWHERE ;"),
            ("ins", "INSERT INTO  ()\nVALUES ();"),
            ("insel", "INSERT INTO  ()\nSELECT \nFROM ;"),
            ("upd", "UPDATE  SET \nWHERE ;"),
            ("del", "DELETE FROM \nWHERE ;"),
            ("join", "SELECT *\nFROM a\nJOIN b ON a.id = b.a_id\nWHERE ;"),
            ("leftjoin", "SELECT *\nFROM a\nLEFT JOIN b ON a.id = b.a_id\nWHERE ;"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
            ("case", "CASE\n    WHEN  THEN \n    ELSE \nEND"),
            ("idx", "CREATE INDEX  ON  ();"),
            ("view", "CREATE VIEW  AS\nSELECT *\nFROM ;"),
            (
                "upsert",
                "INSERT INTO  ()\nVALUES ()\nON CONFLICT (id) DO UPDATE SET ;",
            ),
            ("tran", "BEGIN;\n\nCOMMIT;"),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> CompletionEngine {
        let mut engine = CompletionEngine::new(Dialect::Sqlite);
        engine.set_catalog(Catalog {
            tables: vec![
                TableInfo {
                    schema: None,
                    name: "users".into(),
                    columns: vec![
                        ColumnInfo {
                            name: "id".into(),
                            data_type: "INTEGER".into(),
                        },
                        ColumnInfo {
                            name: "name".into(),
                            data_type: "TEXT".into(),
                        },
                    ],
                },
                TableInfo {
                    schema: None,
                    name: "orders".into(),
                    columns: vec![
                        ColumnInfo {
                            name: "id".into(),
                            data_type: "INTEGER".into(),
                        },
                        ColumnInfo {
                            name: "total".into(),
                            data_type: "DECIMAL".into(),
                        },
                    ],
                },
            ],
        });
        engine
    }

    #[test]
    fn completes_keywords_by_prefix() {
        let items = engine().complete("SEL", 3);
        assert!(items.iter().any(|item| item.label == "SELECT"));
    }

    #[test]
    fn completes_tables_after_from() {
        let items = engine().complete("SELECT * FROM us", 16);
        assert!(items.iter().any(|item| item.label == "users"));
    }

    #[test]
    fn completes_columns_after_qualifier() {
        let items = engine().complete("SELECT u. FROM users u", 9);
        assert!(items.iter().any(|item| item.label == "id"));
        assert!(items.iter().any(|item| item.label == "name"));
    }

    #[test]
    fn scopes_columns_to_referenced_tables() {
        let items = engine().complete("SELECT  FROM orders", 7);
        assert!(items.iter().any(|item| item.label == "total"));
        assert!(!items.iter().any(|item| item.label == "name"));
    }

    #[test]
    fn scopes_columns_through_qualified_and_quoted_names() {
        let mut engine = CompletionEngine::new(Dialect::MsSql);
        engine.set_catalog(Catalog {
            tables: vec![TableInfo {
                schema: Some("dbo".into()),
                name: "orders".into(),
                columns: vec![ColumnInfo {
                    name: "total".into(),
                    data_type: "DECIMAL".into(),
                }],
            }],
        });
        let items = engine.complete("SELECT  FROM [dbo].[orders]", 7);
        assert!(items.iter().any(|item| item.label == "total"));
        assert!(engine.complete("SELECT  FROM", 7).iter().any(|item| item.label == "total"));
    }

    #[test]
    fn snippets_cover_common_statements_per_dialect() {
        for dialect in [Dialect::Sqlite, Dialect::MySql, Dialect::MsSql] {
            let snippets = snippets(dialect);
            for short in ["sel", "ins", "upd", "del", "join", "cte", "view"] {
                assert!(
                    snippets.iter().any(|(name, _)| *name == short),
                    "{dialect:?} is missing snippet {short}"
                );
            }
        }
        assert!(
            snippets(Dialect::MsSql)
                .iter()
                .any(|(name, body)| *name == "sel" && body.contains("TOP"))
        );
        assert!(
            snippets(Dialect::MySql)
                .iter()
                .any(|(name, body)| *name == "upsert" && body.contains("ON DUPLICATE KEY"))
        );
        assert!(
            snippets(Dialect::Sqlite)
                .iter()
                .any(|(name, body)| *name == "upsert" && body.contains("ON CONFLICT"))
        );
    }

    #[test]
    fn quotes_identifiers_when_needed() {
        assert_eq!(quote_identifier("odd name", Dialect::MsSql), "[odd name]");
        assert_eq!(quote_identifier("odd name", Dialect::MySql), "`odd name`");
    }
}
