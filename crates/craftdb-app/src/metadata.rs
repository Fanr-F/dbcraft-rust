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
    use super::*;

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
