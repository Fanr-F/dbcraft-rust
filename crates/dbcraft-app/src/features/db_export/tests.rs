use super::*;
use dbcraft_core::{DbError, QueryColumn, QueryResult, SqliteSession};
use std::time::Duration;

fn result(columns: &[&str], rows: Vec<Vec<DbValue>>) -> QueryResult {
    QueryResult {
        columns: columns
            .iter()
            .map(|name| QueryColumn {
                name: (*name).to_string(),
                declared_type: None,
            })
            .collect(),
        rows,
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    }
}

struct FakeMysql;

impl Session for FakeMysql {
    fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
        let result = if sql.starts_with("SELECT SCHEMA_NAME") {
            result(
                &["SCHEMA_NAME"],
                vec![
                    vec![DbValue::Text("dbcraft_test".into())],
                    vec![DbValue::Text("other".into())],
                ],
            )
        } else if sql.starts_with("SELECT User, Host FROM mysql.user") {
            result(
                &["User", "Host"],
                vec![
                    vec![DbValue::Text("app".into()), DbValue::Text("%".into())],
                    vec![
                        DbValue::Text("root".into()),
                        DbValue::Text("localhost".into()),
                    ],
                ],
            )
        } else if sql.starts_with("SHOW CREATE USER") {
            let account = sql.trim_start_matches("SHOW CREATE USER ").trim();
            result(
                &["CREATE USER for app"],
                vec![vec![DbValue::Text(format!(
                    "CREATE USER {account} IDENTIFIED BY 'secret'"
                ))]],
            )
        } else if sql.starts_with("SHOW GRANTS FOR") {
            let account = sql.trim_start_matches("SHOW GRANTS FOR ").trim();
            result(
                &["Grants for app"],
                vec![
                    vec![DbValue::Text(format!(
                        "GRANT USAGE ON *.* TO {account}"
                    ))],
                    vec![DbValue::Text(format!(
                        "GRANT SELECT ON `dbcraft_test`.* TO {account}"
                    ))],
                ],
            )
        } else if sql.starts_with("SHOW CREATE DATABASE") {
            result(
                &["Database", "Create Database"],
                vec![vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text(
                        "CREATE DATABASE `dbcraft_test` /*!40100 DEFAULT CHARACTER SET utf8mb4 */"
                            .into(),
                    ),
                ]],
            )
        } else if sql.starts_with("SHOW CREATE TABLE") {
            result(
                &["Table", "Create Table"],
                vec![vec![
                    DbValue::Text("users".into()),
                    DbValue::Text(
                        "CREATE TABLE `users` (`id` int NOT NULL AUTO_INCREMENT, \
                         `name` varchar(50), PRIMARY KEY (`id`)) ENGINE=InnoDB"
                            .into(),
                    ),
                ]],
            )
        } else if sql.starts_with("SHOW CREATE VIEW") {
            result(
                &["View", "Create View"],
                vec![vec![
                    DbValue::Text("active_users".into()),
                    DbValue::Text(
                        "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER \
                         VIEW `active_users` AS select 1 AS `one`"
                            .into(),
                    ),
                ]],
            )
        } else if sql.starts_with("SHOW CREATE TRIGGER") {
            result(
                &["Trigger", "sql_mode", "SQL Original Statement"],
                vec![vec![
                    DbValue::Text("trg_users".into()),
                    DbValue::Text(String::new()),
                    DbValue::Text(
                        "CREATE DEFINER=`root`@`%` TRIGGER `trg_users` AFTER INSERT ON \
                         `users` FOR EACH ROW BEGIN INSERT INTO audit(id) VALUES (NEW.id); END"
                            .into(),
                    ),
                ]],
            )
        } else if sql.starts_with("SHOW CREATE FUNCTION") {
            result(
                &["Function", "sql_mode", "Create Function"],
                vec![vec![
                    DbValue::Text("fn_users".into()),
                    DbValue::Text(String::new()),
                    DbValue::Text(
                        "CREATE DEFINER=`root`@`%` FUNCTION `fn_users`() RETURNS int \
                         DETERMINISTIC RETURN 1"
                            .into(),
                    ),
                ]],
            )
        } else if sql.starts_with("SHOW CREATE PROCEDURE") {
            result(
                &["Procedure", "sql_mode", "Create Procedure"],
                vec![vec![
                    DbValue::Text("proc_users".into()),
                    DbValue::Text(String::new()),
                    DbValue::Text(
                        "CREATE DEFINER=`root`@`%` PROCEDURE `proc_users`() \
                         BEGIN SELECT 1; END"
                            .into(),
                    ),
                ]],
            )
        } else if sql.starts_with("SHOW CREATE EVENT") {
            result(
                &["Event", "sql_mode", "time_zone", "Create Event"],
                vec![vec![
                    DbValue::Text("ev_daily".into()),
                    DbValue::Text(String::new()),
                    DbValue::Text("SYSTEM".into()),
                    DbValue::Text(
                        "CREATE DEFINER=`root`@`%` EVENT `ev_daily` \
                         ON SCHEDULE EVERY 1 DAY DO BEGIN SELECT 1; END"
                            .into(),
                    ),
                ]],
            )
        } else if sql.starts_with("SELECT `id`, `name` FROM") {
            result(
                &["id", "name"],
                vec![
                    vec![DbValue::Integer(1), DbValue::Text("a'b".into())],
                    vec![DbValue::Integer(2), DbValue::Null],
                ],
            )
        } else {
            QueryResult::empty()
        };
        Ok(result)
    }

    fn query_params(
        &self,
        sql: &str,
        _params: &[DbValue],
        _max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        let result = if sql.starts_with("SELECT TABLE_NAME, TABLE_TYPE") {
            result(
                &["TABLE_NAME", "TABLE_TYPE"],
                vec![
                    vec![
                        DbValue::Text("active_users".into()),
                        DbValue::Text("VIEW".into()),
                    ],
                    vec![
                        DbValue::Text("users".into()),
                        DbValue::Text("BASE TABLE".into()),
                    ],
                ],
            )
        } else if sql.starts_with("SELECT COLUMN_NAME") {
            result(
                &["COLUMN_NAME"],
                vec![
                    vec![DbValue::Text("id".into())],
                    vec![DbValue::Text("name".into())],
                ],
            )
        } else if sql.starts_with("SELECT TRIGGER_NAME") {
            result(
                &["TRIGGER_NAME"],
                vec![vec![DbValue::Text("trg_users".into())]],
            )
        } else if sql.starts_with("SELECT EVENT_NAME") {
            result(
                &["EVENT_NAME"],
                vec![vec![DbValue::Text("ev_daily".into())]],
            )
        } else if sql.starts_with("SELECT ROUTINE_NAME, ROUTINE_TYPE") {
            result(
                &["ROUTINE_NAME", "ROUTINE_TYPE"],
                vec![
                    vec![
                        DbValue::Text("fn_users".into()),
                        DbValue::Text("FUNCTION".into()),
                    ],
                    vec![
                        DbValue::Text("proc_users".into()),
                        DbValue::Text("PROCEDURE".into()),
                    ],
                ],
            )
        } else {
            QueryResult::empty()
        };
        Ok(result)
    }

    fn interrupt(&self) {}
}

struct FakeMssql;

impl Session for FakeMssql {
    fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
        let result = if sql.starts_with("SELECT [id], [name] FROM") {
            result(
                &["id", "name"],
                vec![
                    vec![DbValue::Integer(1), DbValue::Text("a".into())],
                    vec![DbValue::Integer(2), DbValue::Text("b".into())],
                ],
            )
        } else if sql.contains("o.type IN ('FN','IF','TF')") {
            result(
                &["name", "definition"],
                vec![vec![
                    DbValue::Text("fn_users".into()),
                    DbValue::Text(
                        "CREATE FUNCTION [dbo].[fn_users]() RETURNS int AS BEGIN RETURN 1 END"
                            .into(),
                    ),
                ]],
            )
        } else if sql.contains("o.type IN ('P')") {
            result(
                &["name", "definition"],
                vec![vec![
                    DbValue::Text("proc_users".into()),
                    DbValue::Text("CREATE PROCEDURE [dbo].[proc_users] AS SELECT 1".into()),
                ]],
            )
        } else if sql.contains("o.type IN ('TR')") {
            result(
                &["name", "definition"],
                vec![vec![
                    DbValue::Text("trg_users".into()),
                    DbValue::Text(
                        "CREATE TRIGGER [dbo].[trg_users] ON [dbo].[users] AFTER INSERT AS SELECT 1"
                            .into(),
                    ),
                ]],
            )
        } else if sql.contains("FROM sys.synonyms") {
            result(
                &["name", "schema_name", "base_object_name"],
                vec![vec![
                    DbValue::Text("users_alias".into()),
                    DbValue::Text("dbo".into()),
                    DbValue::Text("[other].[dbo].[users]".into()),
                ]],
            )
        } else {
            QueryResult::empty()
        };
        Ok(result)
    }

    fn query_params(
        &self,
        sql: &str,
        _params: &[DbValue],
        _max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        let result = if sql.starts_with("SELECT c.COLUMN_NAME") {
            result(
                &["COLUMN_NAME"],
                vec![
                    vec![DbValue::Text("id".into())],
                    vec![DbValue::Text("name".into())],
                ],
            )
        } else if sql.starts_with("SELECT OBJECT_DEFINITION") {
            result(
                &["ddl"],
                vec![vec![DbValue::Text(
                    "CREATE VIEW [dbo].[active_users] AS SELECT 1 AS one".into(),
                )]],
            )
        } else {
            QueryResult::empty()
        };
        Ok(result)
    }

    fn interrupt(&self) {}
}

fn mssql_metadata() -> Metadata {
    let users = TableMeta {
        database: Some("fanr".into()),
        schema: Some("dbo".into()),
        name: "users".into(),
        comment: None,
        columns: vec![
            dbcraft_schema::ColumnMeta {
                name: "id".into(),
                data_type: "int".into(),
                primary_key: true,
                not_null: true,
                auto_increment: true,
                default_value: None,
                computed: None,
                comment: None,
                collation: None,
                persisted: false,
            },
            dbcraft_schema::ColumnMeta {
                name: "name".into(),
                data_type: "nvarchar(50)".into(),
                primary_key: false,
                not_null: false,
                auto_increment: false,
                default_value: None,
                computed: None,
                comment: None,
                collation: None,
                persisted: false,
            },
        ],
        indexes: vec![
            dbcraft_schema::IndexMeta {
                name: "PK_users".into(),
                unique: true,
                primary: true,
                droppable: false,
                columns: vec!["id".into()],
                included: Vec::new(),
                filter: None,
            },
            dbcraft_schema::IndexMeta {
                name: "idx_name".into(),
                unique: false,
                primary: false,
                droppable: true,
                columns: vec!["name".into()],
                included: vec!["id".into()],
                filter: Some("([name] IS NOT NULL)".into()),
            },
        ],
        foreign_keys: vec![ForeignKeyMeta {
            name: "fk_role".into(),
            columns: vec!["name".into()],
            referenced_table: "dbo.roles".into(),
            referenced_columns: vec!["name".into()],
            on_delete: "CASCADE".into(),
            on_update: "NO_ACTION".into(),
        }],
        check_constraints: vec![dbcraft_schema::CheckMeta {
            name: "CK_users_name".into(),
            expression: "([name]<>'')".into(),
        }],
        triggers: Vec::new(),
        partitions: Vec::new(),
    };
    Metadata {
        databases: vec!["fanr".into()],
        current_database: Some("fanr".into()),
        current_schema: Some("dbo".into()),
        database_status: std::collections::HashMap::new(),
        tables: vec![users],
        views: vec![TableMeta {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "active_users".into(),
            comment: None,
            columns: Vec::new(),
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            check_constraints: Vec::new(),
        triggers: Vec::new(),
        partitions: Vec::new(),
        }],
        routines: Vec::new(),
        error: None,
        ..Metadata::default()
    }
}

#[test]
fn strips_view_definer() {
    let sql = "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER VIEW `v` AS select 1";
    let stripped = strip_definer(sql);
    assert!(!stripped.contains("DEFINER="));
    assert!(stripped.contains("SQL SECURITY DEFINER VIEW `v`"));
}

#[test]
fn exports_table_data_as_csv_json_and_xlsx() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE notes (id INTEGER, title TEXT);\
                 INSERT INTO notes VALUES (1, 'a,b'), (2, '中文');\
                 CREATE TABLE tags (id INTEGER, label TEXT);\
                 INSERT INTO tags VALUES (1, 'x');",
            )?;
            Ok(())
        })
        .unwrap();
    let dir = std::env::temp_dir().join(format!(
        "dbcraft-data-export-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let notes = DataExportTable {
        database: None,
        schema: None,
        name: "notes".into(),
    };
    let tags = DataExportTable {
        database: None,
        schema: None,
        name: "tags".into(),
    };
    let reporter = ExportReporter::new();
    let csv_path = dir.join("notes.csv");
    write_table_data_files(
        &session,
        ConnectionKind::Sqlite,
        std::slice::from_ref(&notes),
        DataExportFormat::Csv,
        &csv_path,
        &reporter,
    )
    .unwrap();
    let csv = std::fs::read_to_string(&csv_path).unwrap();
    assert!(csv.contains("id,title"));
    assert!(csv.contains("\"a,b\""));
    assert!(csv.contains("中文"));
    assert_eq!(reporter.progress().rows, 2);

    let out_dir = dir.join("all");
    write_table_data_files(
        &session,
        ConnectionKind::Sqlite,
        &[notes.clone(), tags],
        DataExportFormat::Json,
        &out_dir,
        &reporter,
    )
    .unwrap();
    let notes_json = std::fs::read_to_string(out_dir.join("notes.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&notes_json).unwrap();
    assert_eq!(parsed[0]["title"], "a,b");
    assert!(out_dir.join("tags.json").exists());

    let xlsx_path = dir.join("notes.xlsx");
    write_table_data_files(
        &session,
        ConnectionKind::Sqlite,
        std::slice::from_ref(&notes),
        DataExportFormat::Xlsx,
        &xlsx_path,
        &reporter,
    )
    .unwrap();
    let bytes = std::fs::read(&xlsx_path).unwrap();
    assert!(bytes.starts_with(b"PK"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn exports_mysql_users_and_grants() {
    let mut bytes = Vec::new();
    write_mysql_users(&FakeMysql, &mut bytes).unwrap();
    let sql = String::from_utf8(bytes).unwrap();
    assert!(sql.contains("-- MySQL users and privileges"));
    assert!(sql.contains("CREATE USER 'app'@'%' IDENTIFIED BY 'secret';"));
    assert!(sql.contains("GRANT SELECT ON `dbcraft_test`.* TO 'app'@'%';"));
    assert!(sql.contains("CREATE USER 'root'@'localhost'"));
    assert!(sql.contains("FLUSH PRIVILEGES;"));
}

#[test]
fn dumps_mysql_databases_tables_data_and_views() {
    let mut bytes = Vec::new();
    write_mysql_database(
        &FakeMysql,
        Some("dbcraft_test"),
        &mut bytes,
        ExportMode::SchemaAndData,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let sql = String::from_utf8(bytes).unwrap();

    assert!(sql.contains("CREATE DATABASE `dbcraft_test`"));
    assert!(sql.contains("USE `dbcraft_test`;"));
    assert!(sql.contains("CREATE TABLE `users`"));
    assert!(
        sql.contains("INSERT INTO `dbcraft_test`.`users` (`id`, `name`) VALUES (1, 'a''b');"),
        "{sql}"
    );
    assert!(sql.contains("INSERT INTO `dbcraft_test`.`users` (`id`, `name`) VALUES (2, NULL);"));
    assert!(sql.contains("CREATE ALGORITHM=UNDEFINED SQL SECURITY DEFINER VIEW `active_users`"));
    assert!(!sql.contains("DEFINER=`root`"));
    assert!(sql.contains("SET FOREIGN_KEY_CHECKS=1;"));
    assert!(!sql.contains("`other`"));
    assert!(sql.contains("DELIMITER ;;"));
    assert!(sql.contains("CREATE TRIGGER `trg_users`"));
    assert!(sql.contains("CREATE FUNCTION `fn_users`"));
    assert!(sql.contains("CREATE PROCEDURE `proc_users`"));
    assert!(sql.contains("CREATE EVENT `ev_daily`"));
    assert!(!sql.contains("DEFINER="));
}

#[test]
fn export_modes_include_only_requested_sections() {
    let mut schema = Vec::new();
    write_mysql_database(
        &FakeMysql,
        Some("dbcraft_test"),
        &mut schema,
        ExportMode::Schema,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let schema = String::from_utf8(schema).unwrap();
    assert!(schema.contains("CREATE TABLE `users`"));
    assert!(!schema.contains("INSERT INTO `dbcraft_test`.`users`"));

    let mut data = Vec::new();
    write_mysql_database(
        &FakeMysql,
        Some("dbcraft_test"),
        &mut data,
        ExportMode::Data,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let data = String::from_utf8(data).unwrap();
    assert!(data.contains("INSERT INTO `dbcraft_test`.`users`"));
    assert!(!data.contains("CREATE TABLE `users`"));
    assert!(!data.contains("CREATE DATABASE"));
    assert!(!data.contains("CREATE TRIGGER"));

    let mut schema = Vec::new();
    write_mssql_database(
        &FakeMssql,
        &mssql_metadata(),
        Some("fanr"),
        &mut schema,
        ExportMode::Schema,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let schema = String::from_utf8(schema).unwrap();
    assert!(schema.contains("CREATE TABLE [dbo].[users]"));
    assert!(!schema.contains("INSERT INTO [dbo].[users]"));

    let mut data = Vec::new();
    write_mssql_database(
        &FakeMssql,
        &mssql_metadata(),
        Some("fanr"),
        &mut data,
        ExportMode::Data,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let data = String::from_utf8(data).unwrap();
    assert!(data.contains("INSERT INTO [dbo].[users]"));
    assert!(!data.contains("CREATE TABLE [dbo].[users]"));
    assert!(!data.contains("CREATE INDEX"));
    assert!(!data.contains("CREATE VIEW"));
}

#[test]
fn dumps_mssql_schema_data_indexes_keys_and_views() {
    let mut bytes = Vec::new();
    write_mssql_database(
        &FakeMssql,
        &mssql_metadata(),
        Some("fanr"),
        &mut bytes,
        ExportMode::SchemaAndData,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let sql = String::from_utf8(bytes).unwrap();

    assert!(sql.contains("CREATE TABLE [dbo].[users]"));
    assert!(sql.contains("[id] int IDENTITY(1,1) NOT NULL"));
    assert!(sql.contains("CONSTRAINT [CK_users_name] CHECK ([name]<>'')"));
    assert!(sql.contains("SET IDENTITY_INSERT [dbo].[users] ON;"));
    assert!(sql.contains("INSERT INTO [dbo].[users] ([id], [name]) VALUES (1, 'a');"));
    assert!(sql.contains("SET IDENTITY_INSERT [dbo].[users] OFF;"));
    assert!(sql.contains(
        "CREATE INDEX [idx_name] ON [dbo].[users] ([name]) INCLUDE ([id]) WHERE ([name] IS NOT NULL);"
    ));
    assert!(!sql.contains("CREATE INDEX [PK_users]"));
    assert!(sql.contains("CREATE SYNONYM [dbo].[users_alias] FOR [other].[dbo].[users];"));
    assert!(
        sql.contains(
            "ALTER TABLE [dbo].[users] ADD CONSTRAINT [fk_role] FOREIGN KEY ([name]) \
             REFERENCES [dbo].[roles] ([name]) ON DELETE CASCADE;"
        ),
        "{sql}"
    );
    assert!(sql.contains("CREATE VIEW [dbo].[active_users]"));
    assert!(sql.contains("CREATE FUNCTION [dbo].[fn_users]"));
    assert!(sql.contains("CREATE PROCEDURE [dbo].[proc_users]"));
    assert!(sql.contains("CREATE TRIGGER [dbo].[trg_users]"));
    assert!(sql.contains("GO"));
}

#[test]
fn refuses_incomplete_mssql_metadata() {
    let metadata = Metadata {
        error: Some("读取 MSSQL 列失败：denied".into()),
        ..Metadata::default()
    };
    let mut bytes = Vec::new();
    let error = write_mssql_database(
        &FakeMssql,
        &metadata,
        None,
        &mut bytes,
        ExportMode::SchemaAndData,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("读取 MSSQL 列失败"));
    assert!(bytes.is_empty());
}

#[test]
fn sqlite_export_filters_selected_objects() {
    let source = source_database();
    let mut selection = ExportSelection::default();
    selection.set(
        ExportSection::Table,
        "audit",
        false,
        &["audit".into(), "gen".into(), "users".into()],
    );
    selection.set(
        ExportSection::Table,
        "gen",
        false,
        &["audit".into(), "gen".into(), "users".into()],
    );
    selection.set(
        ExportSection::View,
        "active_users",
        false,
        &["active_users".into()],
    );
    selection.set(
        ExportSection::Trigger,
        "users_ai",
        false,
        &["users_ai".into()],
    );
    let mut bytes = Vec::new();
    write_sqlite_database(
        &source,
        &mut bytes,
        ExportMode::SchemaAndData,
        &selection,
        &ExportReporter::new(),
    )
    .unwrap();
    let sql = String::from_utf8(bytes).unwrap();
    assert!(sql.contains("CREATE TABLE users"));
    assert!(sql.contains("INSERT INTO \"users\""));
    assert!(!sql.contains("CREATE TABLE audit"));
    assert!(!sql.contains("CREATE TABLE gen"));
    assert!(!sql.contains("INSERT INTO \"audit\""));
    assert!(!sql.contains("CREATE VIEW active_users"));
    assert!(!sql.contains("CREATE TRIGGER users_ai"));
    assert!(sql.contains("CREATE INDEX idx_users_name"));
}

#[test]
fn export_stops_when_cancelled() {
    let source = source_database();
    let reporter = ExportReporter::new();
    reporter.cancel();
    let error = write_sqlite_database(
        &source,
        &mut Vec::new(),
        ExportMode::Schema,
        &ExportSelection::default(),
        &reporter,
    )
    .unwrap_err();
    assert!(error.contains("已取消"), "{error}");
}

#[test]
fn mysql_export_filters_selected_tables() {
    let mut selection = ExportSelection::default();
    selection.set(
        ExportSection::Table,
        "users",
        false,
        &["users".into()],
    );
    let mut bytes = Vec::new();
    write_mysql_database(
        &FakeMysql,
        Some("dbcraft_test"),
        &mut bytes,
        ExportMode::SchemaAndData,
        &selection,
        &ExportReporter::new(),
    )
    .unwrap();
    let sql = String::from_utf8(bytes).unwrap();
    assert!(!sql.contains("CREATE TABLE `users`"));
    assert!(!sql.contains("INSERT INTO `dbcraft_test`.`users`"));
    assert!(sql.contains("VIEW `active_users`"), "{sql}");
}

#[test]
fn exported_sqlite_dump_imports_into_a_new_database() {
    let source = source_database();
    let mut bytes = Vec::new();
    write_sqlite_database(
        &source,
        &mut bytes,
        ExportMode::SchemaAndData,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let script = String::from_utf8(bytes).unwrap();
    let target = SqliteSession::open_in_memory().unwrap();
    let outcome = dbcraft_import::import_sql_script(
        &target,
        dbcraft_import::DatabaseKind::Sqlite,
        None,
        &script,
        &dbcraft_import::ImportReporter::new(),
    )
    .unwrap();
    assert!(outcome.rows >= 4, "users/audit/gen inserts counted: {outcome:?}");

    let users = target
        .execute("SELECT id, name FROM users ORDER BY id", 100)
        .unwrap();
    assert_eq!(users.rows.len(), 2);
    assert_eq!(users.rows[1][1], DbValue::Text("b".into()));
    let audit = target.execute("SELECT COUNT(*) FROM audit", 10).unwrap();
    assert_eq!(audit.rows[0][0], DbValue::Integer(2));
    let generated = target.execute("SELECT a, b FROM gen", 10).unwrap();
    assert_eq!(generated.rows[0][1], DbValue::Integer(6));
    let view = target
        .execute("SELECT COUNT(*) FROM active_users", 10)
        .unwrap();
    assert_eq!(view.rows[0][0], DbValue::Integer(2));
    let index = target
        .execute(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'index' AND name = 'idx_users_name'",
            10,
        )
        .unwrap();
    assert_eq!(index.rows[0][0], DbValue::Integer(1));
    // The imported trigger still works for new rows.
    target
        .execute("INSERT INTO users (id, name) VALUES (3, 'c')", 10)
        .unwrap();
    let audit = target.execute("SELECT COUNT(*) FROM audit", 10).unwrap();
    assert_eq!(audit.rows[0][0], DbValue::Integer(3));
}

#[test]
fn safe_file_stem_replaces_reserved_characters() {
    assert_eq!(safe_file_stem("a/b:c"), "a_b_c");
    assert_eq!(safe_file_stem("   "), "database");
}

fn source_database() -> SqliteSession {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL);\
                 CREATE INDEX idx_users_name ON users(name);\
                 CREATE TABLE audit (id INTEGER PRIMARY KEY, user_id INTEGER);\
                 CREATE TRIGGER users_ai AFTER INSERT ON users \
                   BEGIN INSERT INTO audit(user_id) VALUES (new.id); END;\
                 CREATE VIEW active_users AS SELECT * FROM users;\
                 CREATE TABLE gen (a INTEGER, b INTEGER GENERATED ALWAYS AS (a * 2) STORED);\
                 INSERT INTO users (id, name) VALUES (1, 'a'), (2, 'b');\
                 INSERT INTO gen (a) VALUES (3);",
            )?;
            Ok(())
        })
        .unwrap();
    session
}

#[test]
fn dumps_schema_data_indexes_triggers_and_views() {
    let source = source_database();
    let mut bytes = Vec::new();
    write_sqlite_database(
        &source,
        &mut bytes,
        ExportMode::SchemaAndData,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let sql = String::from_utf8(bytes).unwrap();

    assert!(sql.contains("CREATE TABLE users"));
    assert!(sql.contains("INSERT INTO \"users\""));
    assert!(sql.contains("CREATE INDEX idx_users_name"));
    assert!(sql.contains("CREATE TRIGGER users_ai"));
    assert!(sql.contains("CREATE VIEW active_users"));
    assert!(sql.contains("INSERT INTO \"gen\" (\"a\") VALUES (3);"));

    let restored = SqliteSession::open_in_memory().unwrap();
    restored
        .with_connection(|connection| {
            connection.execute_batch(&sql)?;
            Ok(())
        })
        .unwrap();

    let users = restored
        .execute("SELECT name FROM users ORDER BY id", 100)
        .unwrap();
    assert_eq!(users.rows.len(), 2);
    assert_eq!(users.rows[1][0], DbValue::Text("b".into()));

    let audit = restored.execute("SELECT COUNT(*) FROM audit", 100).unwrap();
    assert_eq!(audit.rows[0][0], DbValue::Integer(2));

    let generated = restored.execute("SELECT a, b FROM gen", 100).unwrap();
    assert_eq!(generated.rows[0][1], DbValue::Integer(6));

    let view = restored
        .execute("SELECT COUNT(*) FROM active_users", 100)
        .unwrap();
    assert_eq!(view.rows[0][0], DbValue::Integer(2));

    let mut schema = Vec::new();
    write_sqlite_database(
        &source,
        &mut schema,
        ExportMode::Schema,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let schema = String::from_utf8(schema).unwrap();
    assert!(schema.contains("CREATE TABLE users"));
    assert!(schema.contains("CREATE VIEW active_users"));
    assert!(!schema.contains("INSERT INTO \"users\""));

    let mut data = Vec::new();
    write_sqlite_database(
        &source,
        &mut data,
        ExportMode::Data,
        &ExportSelection::default(),
        &ExportReporter::new(),
    )
    .unwrap();
    let data = String::from_utf8(data).unwrap();
    assert!(data.contains("INSERT INTO \"users\""));
    assert!(!data.contains("CREATE TABLE users"));
    assert!(!data.contains("CREATE VIEW"));
}
