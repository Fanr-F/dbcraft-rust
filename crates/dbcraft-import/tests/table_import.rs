mod common;

use common::{RecordingSession, col, count, quote_sqlite, sqlite, sqlite_with, table};
use dbcraft_core::{DbValue, Session, SqliteSession};
use dbcraft_export::to_xlsx;
use dbcraft_import::{
    DatabaseKind, ImportOptions, ImportReporter, ImportTable, LogicalType, OnTableExists,
    TableData, create_table_sql, create_table_sql_for_data, import_table_data,
    inferred_sql_type, map_column_type, parse_csv, parse_json, parse_xlsx, qualified_table,
    quote_identifier,
};

fn options(on_exists: OnTableExists) -> ImportOptions {
    ImportOptions { on_exists }
}

fn existing_from_sqlite(session: &SqliteSession, name: &str) -> ImportTable {
    common::sqlite_import_table(session, name)
}

#[test]
fn map_01_maps_sqlite_types_to_mysql_and_mssql() {
    let cases = [
        ("INTEGER", "BIGINT", "BIGINT"),
        ("VARCHAR(20)", "VARCHAR(20)", "NVARCHAR(20)"),
        ("TEXT", "LONGTEXT", "NVARCHAR(MAX)"),
        ("REAL", "DOUBLE", "FLOAT"),
        ("BLOB", "LONGBLOB", "VARBINARY(MAX)"),
        ("DATETIME", "DATETIME", "DATETIME2"),
        ("NUMERIC", "DECIMAL(38,10)", "DECIMAL(38,10)"),
    ];
    for (source, mysql, mssql) in cases {
        assert_eq!(
            map_column_type(DatabaseKind::Sqlite, source, DatabaseKind::Mysql),
            mysql,
            "sqlite {source} -> mysql"
        );
        assert_eq!(
            map_column_type(DatabaseKind::Sqlite, source, DatabaseKind::Mssql),
            mssql,
            "sqlite {source} -> mssql"
        );
    }
}

#[test]
fn map_02_maps_mysql_types_to_sqlite_and_mssql() {
    let cases = [
        ("int", "INTEGER", "BIGINT"),
        ("varchar(50)", "TEXT", "NVARCHAR(50)"),
        ("decimal(10,2)", "NUMERIC", "DECIMAL(10,2)"),
        ("datetime", "TEXT", "DATETIME2"),
        ("tinyint(1)", "INTEGER", "BIT"),
        ("tinyint", "INTEGER", "BIGINT"),
        ("json", "TEXT", "NVARCHAR(MAX)"),
        ("text", "TEXT", "NVARCHAR(MAX)"),
        ("longblob", "BLOB", "VARBINARY(MAX)"),
    ];
    for (source, sqlite_type, mssql) in cases {
        assert_eq!(
            map_column_type(DatabaseKind::Mysql, source, DatabaseKind::Sqlite),
            sqlite_type,
            "mysql {source} -> sqlite"
        );
        assert_eq!(
            map_column_type(DatabaseKind::Mysql, source, DatabaseKind::Mssql),
            mssql,
            "mysql {source} -> mssql"
        );
    }
}

#[test]
fn map_03_maps_mssql_types_to_sqlite_and_mysql() {
    let cases = [
        ("bigint", "INTEGER", "BIGINT"),
        ("nvarchar(100)", "TEXT", "VARCHAR(100)"),
        ("nvarchar(max)", "TEXT", "LONGTEXT"),
        ("datetime2", "TEXT", "DATETIME"),
        ("bit", "INTEGER", "TINYINT(1)"),
        ("uniqueidentifier", "TEXT", "CHAR(36)"),
        ("varbinary(max)", "BLOB", "LONGBLOB"),
        ("decimal(18,4)", "NUMERIC", "DECIMAL(18,4)"),
    ];
    for (source, sqlite_type, mysql) in cases {
        assert_eq!(
            map_column_type(DatabaseKind::Mssql, source, DatabaseKind::Sqlite),
            sqlite_type,
            "mssql {source} -> sqlite"
        );
        assert_eq!(
            map_column_type(DatabaseKind::Mssql, source, DatabaseKind::Mysql),
            mysql,
            "mssql {source} -> mysql"
        );
    }
}

#[test]
fn map_04_falls_back_for_unknown_empty_and_out_of_range_types() {
    for source in ["GEOMETRY", ""] {
        assert_eq!(
            map_column_type(DatabaseKind::Sqlite, source, DatabaseKind::Mysql),
            "LONGTEXT"
        );
        assert_eq!(
            map_column_type(DatabaseKind::Sqlite, source, DatabaseKind::Mssql),
            "NVARCHAR(MAX)"
        );
        assert_eq!(
            map_column_type(DatabaseKind::Sqlite, source, DatabaseKind::Sqlite),
            "TEXT"
        );
    }
    assert_eq!(
        map_column_type(DatabaseKind::Mysql, "varchar(20000)", DatabaseKind::Mysql),
        "LONGTEXT"
    );
    assert_eq!(
        map_column_type(DatabaseKind::Mysql, "varchar(5000)", DatabaseKind::Mssql),
        "NVARCHAR(MAX)"
    );
    assert_eq!(
        map_column_type(DatabaseKind::Mysql, "varchar(5000)", DatabaseKind::Mysql),
        "VARCHAR(5000)"
    );
    assert_eq!(
        map_column_type(DatabaseKind::Mssql, "decimal(40,2)", DatabaseKind::Mssql),
        "DECIMAL(38,10)"
    );
    assert_eq!(
        map_column_type(DatabaseKind::Mysql, "decimal(40,2)", DatabaseKind::Mysql),
        "DECIMAL(40,2)"
    );
}

#[test]
fn ddl_01_builds_inferred_table_sql_for_each_dialect() {
    let columns = vec![
        "select".to_string(),
        "first name".to_string(),
        "flag".to_string(),
        "score".to_string(),
    ];
    let types = vec![
        LogicalType::Integer,
        LogicalType::Text,
        LogicalType::Boolean,
        LogicalType::Real,
    ];
    let sqlite = create_table_sql_for_data(
        DatabaseKind::Sqlite,
        None,
        None,
        "my\"table",
        &columns,
        &types,
    );
    assert!(sqlite.contains("CREATE TABLE \"my\"\"table\""), "{sqlite}");
    assert!(sqlite.contains("\"select\" INTEGER"), "{sqlite}");
    assert!(sqlite.contains("\"first name\" TEXT"), "{sqlite}");
    assert!(sqlite.contains("\"flag\" INTEGER"), "{sqlite}");
    assert!(sqlite.contains("\"score\" REAL"), "{sqlite}");

    let mysql = create_table_sql_for_data(
        DatabaseKind::Mysql,
        Some("app"),
        None,
        "my`table",
        &columns,
        &types,
    );
    assert!(mysql.contains("CREATE TABLE `app`.`my``table`"), "{mysql}");
    assert!(mysql.contains("`select` BIGINT"), "{mysql}");
    assert!(mysql.contains("`first name` LONGTEXT"), "{mysql}");
    assert!(mysql.contains("`flag` TINYINT(1)"), "{mysql}");
    assert!(mysql.contains("`score` DOUBLE"), "{mysql}");

    let mssql = create_table_sql_for_data(
        DatabaseKind::Mssql,
        Some("db"),
        Some("dbo"),
        "my]table",
        &columns,
        &types,
    );
    assert!(
        mssql.contains("CREATE TABLE [db].[dbo].[my]]table]"),
        "{mssql}"
    );
    assert!(mssql.contains("[select] BIGINT"), "{mssql}");
    assert!(mssql.contains("[first name] NVARCHAR(MAX)"), "{mssql}");
    assert!(mssql.contains("[flag] BIT"), "{mssql}");
    assert!(mssql.contains("[score] FLOAT"), "{mssql}");

    assert_eq!(inferred_sql_type(DatabaseKind::Sqlite, LogicalType::Boolean), "INTEGER");
    assert_eq!(inferred_sql_type(DatabaseKind::Mysql, LogicalType::Boolean), "TINYINT(1)");
    assert_eq!(inferred_sql_type(DatabaseKind::Mssql, LogicalType::Boolean), "BIT");
}

#[test]
fn ddl_02_builds_cross_dialect_table_with_keys_and_auto_increment() {
    let mut id = col("id", "int", false, true);
    id.auto_increment = true;
    let source = table(
        "users",
        vec![
            id,
            col("name", "varchar(50)", false, false),
            col("note", "text", true, false),
            col("parent_id", "int", true, false),
        ],
        &["id"],
    );

    let sqlite = create_table_sql(
        DatabaseKind::Mysql,
        DatabaseKind::Sqlite,
        None,
        None,
        &source,
    )
    .unwrap();
    assert!(
        sqlite.contains("\"id\" INTEGER PRIMARY KEY AUTOINCREMENT"),
        "{sqlite}"
    );
    assert!(sqlite.contains("\"name\" TEXT NOT NULL"), "{sqlite}");
    assert!(sqlite.contains("\"note\" TEXT"), "{sqlite}");
    assert!(!sqlite.contains("PRIMARY KEY (\""), "{sqlite}");

    let mysql = create_table_sql(
        DatabaseKind::Mysql,
        DatabaseKind::Mysql,
        Some("app"),
        None,
        &source,
    )
    .unwrap();
    assert!(mysql.contains("CREATE TABLE `app`.`users`"), "{mysql}");
    assert!(mysql.contains("`id` BIGINT NOT NULL AUTO_INCREMENT"), "{mysql}");
    assert!(mysql.contains("`name` VARCHAR(50) NOT NULL"), "{mysql}");
    assert!(mysql.contains("PRIMARY KEY (`id`)"), "{mysql}");

    let mssql = create_table_sql(
        DatabaseKind::Mysql,
        DatabaseKind::Mssql,
        Some("db"),
        Some("dbo"),
        &source,
    )
    .unwrap();
    assert!(mssql.contains("CREATE TABLE [db].[dbo].[users]"), "{mssql}");
    assert!(mssql.contains("[id] BIGINT IDENTITY(1,1) NOT NULL"), "{mssql}");
    assert!(mssql.contains("[name] NVARCHAR(50) NOT NULL"), "{mssql}");
    assert!(mssql.contains("PRIMARY KEY ([id])"), "{mssql}");

    let composite = table(
        "pairs",
        vec![
            col("a", "int", false, true),
            col("b", "int", false, true),
        ],
        &["a", "b"],
    );
    let sqlite = create_table_sql(
        DatabaseKind::Mysql,
        DatabaseKind::Sqlite,
        None,
        None,
        &composite,
    )
    .unwrap();
    assert!(sqlite.contains("PRIMARY KEY (\"a\", \"b\")"), "{sqlite}");
}

#[test]
fn ddl_03_escapes_special_identifier_characters() {
    assert_eq!(quote_identifier(DatabaseKind::Sqlite, "a\"b"), "\"a\"\"b\"");
    assert_eq!(quote_identifier(DatabaseKind::Mysql, "a`b"), "`a``b`");
    assert_eq!(quote_identifier(DatabaseKind::Mssql, "a]b"), "[a]]b]");
    assert_eq!(
        qualified_table(DatabaseKind::Mysql, Some("db"), None, "t"),
        "`db`.`t`"
    );
    assert_eq!(
        qualified_table(DatabaseKind::Mssql, Some("db"), Some("dbo"), "t"),
        "[db].[dbo].[t]"
    );
    assert_eq!(
        qualified_table(DatabaseKind::Sqlite, Some("ignored"), Some("ignored"), "t"),
        "\"t\""
    );
}

#[test]
fn ddl_04_rejects_invalid_auto_increment_definitions() {
    let mut a = col("a", "int", false, true);
    a.auto_increment = true;
    let mut b = col("b", "int", false, false);
    b.auto_increment = true;
    let two = table(
        "bad",
        vec![a.clone(), b],
        &["a"],
    );
    let error = create_table_sql(
        DatabaseKind::Mysql,
        DatabaseKind::Sqlite,
        None,
        None,
        &two,
    )
    .unwrap_err();
    assert!(error.contains("自增"), "{error}");

    let composite = table(
        "bad",
        vec![a, col("b", "int", false, true)],
        &["a", "b"],
    );
    let error = create_table_sql(
        DatabaseKind::Mysql,
        DatabaseKind::Sqlite,
        None,
        None,
        &composite,
    )
    .unwrap_err();
    assert!(error.contains("自增"), "{error}");
}

#[test]
fn ddl_05_excludes_computed_columns() {
    let mut computed = col("total", "int", true, false);
    computed.computed = true;
    let source = table(
        "orders",
        vec![col("id", "int", false, true), col("price", "int", true, false), computed],
        &["id"],
    );
    let sql = create_table_sql(
        DatabaseKind::Mysql,
        DatabaseKind::Sqlite,
        None,
        None,
        &source,
    )
    .unwrap();
    assert!(!sql.contains("total"), "{sql}");
    assert!(sql.contains("\"price\""), "{sql}");
}

#[test]
fn file_01_imports_csv_into_new_sqlite_table() {
    let csv = "select,first name,note\n1,hello,world\n2,\"a,b\",\n";
    let data = parse_csv(csv.as_bytes(), true).unwrap();
    let target = sqlite();
    let reporter = ImportReporter::new();
    let outcome = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "my table",
        &data,
        None,
        &options(OnTableExists::Fail),
        &reporter,
    )
    .unwrap();
    assert_eq!(outcome.name, "my table");
    assert_eq!(outcome.rows, 2);
    assert!(!outcome.skipped);
    assert!(outcome.warnings.is_empty());
    assert_eq!(reporter.progress().rows, 2);

    let rows = target
        .execute(
            "SELECT \"select\", \"first name\", note FROM \"my table\" ORDER BY \"select\"",
            10,
        )
        .unwrap();
    assert_eq!(rows.rows.len(), 2);
    assert_eq!(rows.rows[0], vec![
        DbValue::Integer(1),
        DbValue::Text("hello".into()),
        DbValue::Text("world".into()),
    ]);
    assert_eq!(rows.rows[1], vec![
        DbValue::Integer(2),
        DbValue::Text("a,b".into()),
        DbValue::Null,
    ]);
}

#[test]
fn file_02_imports_json_into_new_sqlite_table() {
    let data = parse_json(
        br#"[{"id": 1, "ok": true, "name": "a"}, {"id": 2, "ok": false, "name": "b"}]"#,
    )
    .unwrap();
    let target = sqlite();
    let outcome = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "items",
        &data,
        None,
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 2);
    let rows = target
        .execute("SELECT id, ok, name FROM items ORDER BY id", 10)
        .unwrap();
    assert_eq!(rows.rows[0][1], DbValue::Integer(1));
    assert_eq!(rows.rows[1][1], DbValue::Integer(0));
    assert_eq!(rows.rows[1][2], DbValue::Text("b".into()));
}

#[test]
fn file_03_imports_exported_xlsx_into_sqlite() {
    let columns = vec!["id".to_string(), "name".to_string(), "amount".to_string()];
    let rows = vec![
        vec![DbValue::Integer(1), DbValue::Text("中文".into()), DbValue::Real(1.5)],
        vec![DbValue::Integer(2), DbValue::Text("b".into()), DbValue::Null],
    ];
    let bytes = to_xlsx(&columns, &rows).unwrap();
    let data = parse_xlsx(&bytes).unwrap();
    let target = sqlite();
    let outcome = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "sheet_data",
        &data,
        None,
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 2);
    let restored = target
        .execute("SELECT id, name, amount FROM sheet_data ORDER BY id", 10)
        .unwrap();
    assert_eq!(restored.rows, rows);
}

#[test]
fn file_04_applies_on_exists_policies() {
    let target = sqlite_with(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO t VALUES (1, 'old');",
    );
    let data = parse_csv(b"id,name\n2,new\n", true).unwrap();

    let error = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "t",
        &data,
        None,
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("已存在"), "{error}");
    let rows = target.execute("SELECT id, name FROM t", 10).unwrap();
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.rows[0][1], DbValue::Text("old".into()));

    let skipped = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "t",
        &data,
        None,
        &options(OnTableExists::Skip),
        &ImportReporter::new(),
    )
    .unwrap();
    assert!(skipped.skipped);
    assert_eq!(skipped.rows, 0);
    let rows = target.execute("SELECT id, name FROM t", 10).unwrap();
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.rows[0][1], DbValue::Text("old".into()));

    let replaced = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "t",
        &data,
        None,
        &options(OnTableExists::Replace),
        &ImportReporter::new(),
    )
    .unwrap();
    assert!(!replaced.skipped);
    assert_eq!(replaced.rows, 1);
    let rows = target.execute("SELECT id, name FROM t", 10).unwrap();
    assert_eq!(rows.rows, vec![vec![DbValue::Integer(2), DbValue::Text("new".into())]]);
}

#[test]
fn file_05_appends_to_existing_table_with_column_mapping_and_defaults() {
    let target = sqlite_with(
        "CREATE TABLE t (
           id INTEGER PRIMARY KEY,
           Name TEXT,
           extra TEXT DEFAULT 'dflt',
           computed_col TEXT GENERATED ALWAYS AS (Name || '!') STORED,
           updated INTEGER DEFAULT 0
         );",
    );
    let existing = existing_from_sqlite(&target, "t");
    let data = parse_csv(b"ID,name,unknown\n5,Alice,x\n", true).unwrap();
    let outcome = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "t",
        &data,
        Some(&existing),
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 1);
    assert!(outcome.warnings.iter().any(|warning| warning.contains("unknown")), "{:?}", outcome.warnings);
    let rows = target
        .execute("SELECT id, Name, extra, computed_col, updated FROM t", 10)
        .unwrap();
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.rows[0][0], DbValue::Integer(5));
    assert_eq!(rows.rows[0][1], DbValue::Text("Alice".into()));
    assert_eq!(rows.rows[0][2], DbValue::Text("dflt".into()));
    assert_eq!(rows.rows[0][3], DbValue::Text("Alice!".into()));
    assert_eq!(rows.rows[0][4], DbValue::Integer(0));
}

#[test]
fn file_06_rejects_append_when_required_columns_are_missing() {
    let target = sqlite_with(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, required TEXT NOT NULL);
         CREATE TABLE plain (a INTEGER);",
    );
    let existing = existing_from_sqlite(&target, "t");
    let data = parse_csv(b"id\n1\n", true).unwrap();
    let error = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "t",
        &data,
        Some(&existing),
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("required"), "{error}");
    assert!(error.contains("不能为空"), "{error}");
    assert_eq!(count(&target, "t"), 0);

    let plain = existing_from_sqlite(&target, "plain");
    let no_match = parse_csv(b"other\n1\n", true).unwrap();
    let error = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "plain",
        &no_match,
        Some(&plain),
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("没有可导入的列"), "{error}");
    assert_eq!(count(&target, "plain"), 0);
}

#[test]
fn file_07_parameterized_values_survive_and_blobs_roundtrip() {
    let target = sqlite_with("CREATE TABLE keep (id INTEGER); INSERT INTO keep VALUES (1);");
    let csv = "id,note\n1,\"'); DROP TABLE keep; --\"\n2,\"a'b;c\"\n";
    let data = parse_csv(csv.as_bytes(), true).unwrap();
    import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "safe",
        &data,
        None,
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap();
    let rows = target
        .execute("SELECT note FROM safe ORDER BY id", 10)
        .unwrap();
    assert_eq!(rows.rows[0][0], DbValue::Text("'); DROP TABLE keep; --".into()));
    assert_eq!(rows.rows[1][0], DbValue::Text("a'b;c".into()));
    assert_eq!(count(&target, "keep"), 1);

    let blob_data = TableData {
        columns: vec!["payload".into()],
        types: vec![LogicalType::Text],
        rows: vec![vec![DbValue::Blob(vec![0, 0xff, 0x10])]],
    };
    import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "blobs",
        &blob_data,
        None,
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap();
    let rows = target.execute("SELECT payload FROM blobs", 10).unwrap();
    assert_eq!(rows.rows[0][0], DbValue::Blob(vec![0, 0xff, 0x10]));
}

#[test]
fn file_08_rolls_back_appends_and_cleans_up_failed_new_tables() {
    let target = sqlite_with(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO t VALUES (1, 'original');",
    );
    let existing = existing_from_sqlite(&target, "t");
    let data = parse_csv(b"id,name\n2,ok\n1,conflict\n", true).unwrap();
    let error = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "t",
        &data,
        Some(&existing),
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("第 2 行"), "{error}");
    assert!(error.contains("t"), "{error}");
    let rows = target.execute("SELECT id, name FROM t ORDER BY id", 10).unwrap();
    assert_eq!(
        rows.rows,
        vec![vec![DbValue::Integer(1), DbValue::Text("original".into())]]
    );

    // A fake target fails on the second insert while creating a new table:
    // the engine must roll back and drop the partially filled table.
    let failing = RecordingSession::new(false).fail_on_insert(2);
    let data = parse_csv(b"id,name\n1,a\n2,b\n", true).unwrap();
    let error = import_table_data(
        &failing,
        DatabaseKind::Mysql,
        Some("app"),
        None,
        "new_table",
        &data,
        None,
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("第 2 行"), "{error}");
    let executed = failing.executed();
    assert!(executed.iter().any(|sql| sql == "START TRANSACTION"), "{executed:?}");
    assert!(executed.iter().any(|sql| sql == "ROLLBACK"), "{executed:?}");
    assert!(
        executed.iter().any(|sql| sql.starts_with("DROP TABLE IF EXISTS `app`.`new_table`")),
        "{executed:?}"
    );
    assert!(!executed.iter().any(|sql| sql == "COMMIT"), "{executed:?}");
}

#[test]
fn file_09_reports_cancellation_and_creates_nothing() {
    let target = sqlite();
    let reporter = ImportReporter::new();
    reporter.cancel();
    let data = parse_csv(b"id\n1\n", true).unwrap();
    let error = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "cancelled",
        &data,
        None,
        &options(OnTableExists::Fail),
        &reporter,
    )
    .unwrap_err();
    assert!(error.contains("已取消"), "{error}");
    let exists = target
        .execute(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='cancelled'",
            10,
        )
        .unwrap();
    assert_eq!(exists.rows[0][0], DbValue::Integer(0));
}

#[test]
fn file_10_reports_progress_and_outcome() {
    let data = TableData {
        columns: vec!["id".into()],
        types: vec![LogicalType::Integer],
        rows: vec![
            vec![DbValue::Integer(1)],
            vec![DbValue::Integer(2)],
            vec![DbValue::Integer(3)],
        ],
    };
    let target = sqlite();
    let reporter = ImportReporter::new();
    let outcome = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "progress_table",
        &data,
        None,
        &options(OnTableExists::Fail),
        &reporter,
    )
    .unwrap();
    assert_eq!(outcome.rows, 3);
    let progress = reporter.progress();
    assert_eq!(progress.total, 1);
    assert_eq!(progress.done, 1);
    assert_eq!(progress.rows, 3);
    assert_eq!(progress.current, "progress_table");
}

#[test]
fn file_11_imports_many_rows() {
    let mut csv = String::from("id,val\n");
    for index in 1..=1200 {
        csv.push_str(&format!("{index},v{index}\n"));
    }
    let data = parse_csv(csv.as_bytes(), true).unwrap();
    let target = sqlite();
    let reporter = ImportReporter::new();
    let outcome = import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        "many",
        &data,
        None,
        &options(OnTableExists::Fail),
        &reporter,
    )
    .unwrap();
    assert_eq!(outcome.rows, 1200);
    assert_eq!(count(&target, "many"), 1200);
    assert_eq!(reporter.progress().rows, 1200);
}

#[test]
fn file_12_quotes_table_names_safely() {
    let target = sqlite();
    let data = parse_csv(b"id\n1\n", true).unwrap();
    let name = "weird\"name";
    import_table_data(
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        name,
        &data,
        None,
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap();
    let result = target
        .execute(&format!("SELECT id FROM {}", quote_sqlite(name)), 10)
        .unwrap();
    assert_eq!(result.rows[0][0], DbValue::Integer(1));
}
