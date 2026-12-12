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
                self.push_columns(&mut items);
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

    fn push_columns(&self, out: &mut Vec<Completion>) {
        let mut seen = std::collections::BTreeSet::new();
        for table in &self.catalog.tables {
            for column in &table.columns {
                if seen.insert(column.name.to_lowercase()) {
                    out.push(Completion {
                        label: column.name.clone(),
                        insert: quote_identifier(&column.name, self.dialect),
                        detail: column.data_type.clone(),
                        kind: CompletionKind::Column,
                    });
                }
            }
        }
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
        .filter(|word| !word.is_empty())
        .next_back()?;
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
            ("ins", "INSERT INTO  ()\nVALUES ();"),
            ("upd", "UPDATE  SET \nWHERE ;"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
        ],
        _ => &[
            ("sel", "SELECT *\nFROM \nLIMIT 100;"),
            ("ins", "INSERT INTO  ()\nVALUES ();"),
            ("upd", "UPDATE  SET \nWHERE ;"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> CompletionEngine {
        let mut engine = CompletionEngine::new(Dialect::Sqlite);
        engine.set_catalog(Catalog {
            tables: vec![TableInfo {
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
            }],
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
    fn quotes_identifiers_when_needed() {
        assert_eq!(quote_identifier("odd name", Dialect::MsSql), "[odd name]");
        assert_eq!(quote_identifier("odd name", Dialect::MySql), "`odd name`");
    }
}
