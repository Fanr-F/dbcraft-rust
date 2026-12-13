use std::collections::HashMap;

use craftdb_core::{DbValue, Session, SqliteSession};
use craftdb_sql::{Catalog, ColumnInfo, TableInfo};

#[derive(Clone, Debug, Default)]
pub struct Metadata {
    pub tables: Vec<TableMeta>,
    pub views: Vec<TableMeta>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TableMeta {
    pub name: String,
    pub columns: Vec<ColumnMeta>,
}

#[derive(Clone, Debug)]
pub struct ColumnMeta {
    pub name: String,
    pub data_type: String,
    pub primary_key: bool,
    pub not_null: bool,
    pub auto_increment: bool,
    pub default_value: Option<String>,
}

impl Metadata {
    pub fn load(path: &str) -> Self {
        match SqliteSession::open(path) {
            Ok(session) => Self::from_session(&session),
            Err(error) => Self {
                error: Some(error.to_string()),
                ..Self::default()
            },
        }
    }

    fn from_session(session: &SqliteSession) -> Self {
        let objects = match session.execute(
            "SELECT type, name FROM sqlite_schema \
             WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' \
             ORDER BY type, name",
            10_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                return Self {
                    error: Some(error.to_string()),
                    ..Self::default()
                };
            }
        };

        let mut metadata = Self::default();
        for row in objects.rows {
            let Some(DbValue::Text(kind)) = row.first() else {
                continue;
            };
            let Some(DbValue::Text(name)) = row.get(1) else {
                continue;
            };
            let table = TableMeta {
                name: name.clone(),
                columns: load_columns(session, name),
            };
            if kind == "view" {
                metadata.views.push(table);
            } else {
                metadata.tables.push(table);
            }
        }
        metadata
    }

    /// Loads tables, views and columns from the MySQL connection's current
    /// default database. Multi-database grouping is still pending.
    pub fn load_mysql(session: &dyn Session) -> Self {
        let database = match session.execute("SELECT DATABASE()", 1) {
            Ok(result) => match result.rows.first().and_then(|row| row.first()) {
                Some(DbValue::Text(database)) if !database.is_empty() => database.clone(),
                _ => {
                    return Self {
                        error: Some("MySQL 连接没有默认数据库；请在连接设置中填写数据库".into()),
                        ..Self::default()
                    };
                }
            },
            Err(error) => {
                return Self {
                    error: Some(error.to_string()),
                    ..Self::default()
                };
            }
        };

        let objects = match session.execute(
            "SELECT TABLE_NAME, TABLE_TYPE \
             FROM information_schema.TABLES \
             WHERE TABLE_SCHEMA = DATABASE() \
             ORDER BY TABLE_NAME",
            100_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                return Self {
                    error: Some(format!("读取 {database} 对象失败：{error}")),
                    ..Self::default()
                };
            }
        };

        let mut metadata = Self::default();
        for row in objects.rows {
            let Some(DbValue::Text(name)) = row.first() else {
                continue;
            };
            let table_type = match row.get(1) {
                Some(DbValue::Text(value)) => value.as_str(),
                _ => "BASE TABLE",
            };
            let table = TableMeta {
                name: name.clone(),
                columns: Vec::new(),
            };
            if table_type.eq_ignore_ascii_case("VIEW")
                || table_type.eq_ignore_ascii_case("SYSTEM VIEW")
            {
                metadata.views.push(table);
            } else {
                metadata.tables.push(table);
            }
        }

        let columns = match session.execute(
            "SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT, \
                    EXTRA \
             FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = DATABASE() \
             ORDER BY TABLE_NAME, ORDINAL_POSITION",
            1_000_000,
        ) {
            Ok(result) => result,
            Err(error) => {
                metadata.error = Some(format!("读取 {database} 列失败：{error}"));
                return metadata;
            }
        };

        let mut columns_by_table: HashMap<String, Vec<ColumnMeta>> = HashMap::new();
        for row in columns.rows {
            let Some(DbValue::Text(table)) = row.first() else {
                continue;
            };
            let Some(DbValue::Text(name)) = row.get(1) else {
                continue;
            };
            let data_type = match row.get(2) {
                Some(DbValue::Text(value)) => value.clone(),
                _ => String::new(),
            };
            let not_null = matches!(row.get(3), Some(DbValue::Text(value)) if value.eq_ignore_ascii_case("NO"));
            let primary_key = matches!(row.get(4), Some(DbValue::Text(value)) if value.eq_ignore_ascii_case("PRI"));
            let default_value = match row.get(5) {
                Some(DbValue::Text(value)) => Some(value.clone()),
                _ => None,
            };
            let auto_increment = matches!(
                row.get(6),
                Some(DbValue::Text(value)) if value.eq_ignore_ascii_case("auto_increment")
            );
            columns_by_table
                .entry(table.clone())
                .or_default()
                .push(ColumnMeta {
                    name: name.clone(),
                    data_type,
                    primary_key,
                    not_null,
                    auto_increment,
                    default_value,
                });
        }

        for table in metadata.tables.iter_mut().chain(metadata.views.iter_mut()) {
            if let Some(columns) = columns_by_table.remove(&table.name) {
                table.columns = columns;
            }
        }
        metadata
    }

    pub fn catalog(&self) -> Catalog {
        let mut tables = Vec::with_capacity(self.tables.len() + self.views.len());
        for table in self.tables.iter().chain(self.views.iter()) {
            tables.push(TableInfo {
                schema: None,
                name: table.name.clone(),
                columns: table
                    .columns
                    .iter()
                    .map(|column| ColumnInfo {
                        name: column.name.clone(),
                        data_type: column.data_type.clone(),
                    })
                    .collect(),
            });
        }
        Catalog { tables }
    }
}

fn load_columns(session: &SqliteSession, table: &str) -> Vec<ColumnMeta> {
    let sql = format!("PRAGMA table_info({})", quote_identifier(table));
    let Ok(result) = session.execute(&sql, 10_000) else {
        return Vec::new();
    };
    result
        .rows
        .into_iter()
        .filter_map(|row| {
            let name = match row.get(1)? {
                DbValue::Text(value) => value.clone(),
                _ => return None,
            };
            let data_type = match row.get(2)? {
                DbValue::Text(value) => value.clone(),
                _ => String::new(),
            };
            let primary_key = matches!(row.get(5), Some(DbValue::Integer(value)) if *value != 0);
            let not_null = matches!(row.get(3), Some(DbValue::Integer(value)) if *value != 0);
            let default_value = match row.get(4) {
                Some(DbValue::Text(value)) => Some(value.clone()),
                _ => None,
            };
            Some(ColumnMeta {
                name,
                data_type,
                primary_key,
                not_null,
                auto_increment: false,
                default_value,
            })
        })
        .collect()
}

pub fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use craftdb_core::{DbError, QueryResult};

    use super::*;

    struct FakeMysql {
        database: Option<&'static str>,
    }

    impl Session for FakeMysql {
        fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
            let rows = if sql.starts_with("SELECT DATABASE()") {
                vec![vec![match self.database {
                    Some(database) => DbValue::Text(database.into()),
                    None => DbValue::Null,
                }]]
            } else if sql.starts_with("SELECT TABLE_NAME, TABLE_TYPE") {
                vec![
                    vec![
                        DbValue::Text("active_users".into()),
                        DbValue::Text("VIEW".into()),
                    ],
                    vec![
                        DbValue::Text("users".into()),
                        DbValue::Text("BASE TABLE".into()),
                    ],
                ]
            } else if sql.starts_with("SELECT TABLE_NAME, COLUMN_NAME") {
                vec![
                    vec![
                        DbValue::Text("active_users".into()),
                        DbValue::Text("id".into()),
                        DbValue::Text("bigint".into()),
                        DbValue::Text("YES".into()),
                        DbValue::Text(String::new()),
                        DbValue::Text("0".into()),
                        DbValue::Text(String::new()),
                    ],
                    vec![
                        DbValue::Text("users".into()),
                        DbValue::Text("id".into()),
                        DbValue::Text("bigint unsigned".into()),
                        DbValue::Text("NO".into()),
                        DbValue::Text("PRI".into()),
                        DbValue::Null,
                        DbValue::Text("auto_increment".into()),
                    ],
                    vec![
                        DbValue::Text("users".into()),
                        DbValue::Text("name".into()),
                        DbValue::Text("varchar(100)".into()),
                        DbValue::Text("NO".into()),
                        DbValue::Text(String::new()),
                        DbValue::Null,
                        DbValue::Text(String::new()),
                    ],
                ]
            } else {
                Vec::new()
            };
            Ok(QueryResult {
                columns: Vec::new(),
                rows,
                affected_rows: None,
                elapsed: Duration::ZERO,
                truncated: false,
            })
        }

        fn interrupt(&self) {}
    }

    #[test]
    fn loads_mysql_tables_views_and_columns() {
        let metadata = Metadata::load_mysql(&FakeMysql {
            database: Some("craftdb_test"),
        });
        assert_eq!(metadata.tables.len(), 1);
        assert_eq!(metadata.views.len(), 1);
        assert_eq!(metadata.tables[0].name, "users");
        assert_eq!(metadata.tables[0].columns.len(), 2);
        assert!(metadata.tables[0].columns[0].primary_key);
        assert!(metadata.tables[0].columns[0].not_null);
        assert!(metadata.tables[0].columns[0].auto_increment);
        assert_eq!(metadata.tables[0].columns[0].data_type, "bigint unsigned");
        assert_eq!(metadata.views[0].name, "active_users");
        assert_eq!(metadata.views[0].columns.len(), 1);
        assert_eq!(
            metadata.views[0].columns[0].default_value.as_deref(),
            Some("0")
        );
        assert_eq!(metadata.catalog().tables.len(), 2);
    }

    #[test]
    fn explains_a_missing_mysql_default_database() {
        let metadata = Metadata::load_mysql(&FakeMysql { database: None });
        assert!(metadata.tables.is_empty());
        assert!(
            metadata
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("没有默认数据库")
        );
    }

    #[test]
    fn loads_tables_and_columns() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                     CREATE VIEW active_users AS SELECT * FROM users;",
                )?;
                Ok(())
            })
            .unwrap();
        let metadata = Metadata::from_session(&session);
        assert_eq!(metadata.tables.len(), 1);
        assert_eq!(metadata.tables[0].name, "users");
        assert_eq!(metadata.tables[0].columns.len(), 2);
        assert!(metadata.tables[0].columns[0].primary_key);
        assert_eq!(metadata.views.len(), 1);
        assert_eq!(metadata.catalog().tables.len(), 2);
    }
}
