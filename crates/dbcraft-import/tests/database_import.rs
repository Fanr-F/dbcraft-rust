mod common;

use common::{
    FakeSourceSession, RecordingSession, SpySource, col, count, qr, simple_kind_table, sqlite,
    sqlite_import_table, sqlite_with, table,
};
use dbcraft_core::{DbValue, Session};
use dbcraft_import::{
    ColumnSpec, DatabaseKind, ImportOptions, ImportReporter, OnTableExists,
    import_database_tables,
};

fn options(on_exists: OnTableExists) -> ImportOptions {
    ImportOptions { on_exists }
}

fn default_options() -> ImportOptions {
    options(OnTableExists::Fail)
}

fn article_columns() -> Vec<ColumnSpec> {
    let mut id = col("id", "int", false, true);
    id.auto_increment = true;
    vec![
        id,
        col("title", "varchar(50)", true, false),
        col("created_at", "datetime", true, false),
        col("flag", "tinyint(1)", false, false),
        col("payload", "longblob", true, false),
        col("meta", "json", true, false),
    ]
}

#[test]
fn db_01_copies_sqlite_tables_into_sqlite() {
    let source = sqlite_with(
        "CREATE TABLE users (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           name TEXT NOT NULL,
           score REAL,
           data BLOB,
           note TEXT
         );
         INSERT INTO users (id, name, score, data, note) VALUES
           (1, 'Alice', 1.5, X'00FF', NULL),
           (2, '中文', NULL, NULL, '');
         CREATE TABLE logs (id INTEGER PRIMARY KEY, msg TEXT);
         INSERT INTO logs (id, msg) VALUES (1, 'started');",
    );
    let tables = vec![
        sqlite_import_table(&source, "users"),
        sqlite_import_table(&source, "logs"),
    ];
    let target = sqlite();
    let reporter = ImportReporter::new();
    let outcome = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        &tables,
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        None,
        &default_options(),
        &reporter,
    )
    .unwrap();

    assert_eq!(outcome.rows, 3);
    assert_eq!(outcome.tables.len(), 2);
    assert_eq!(outcome.tables[0].name, "users");
    assert_eq!(outcome.tables[0].rows, 2);
    assert_eq!(outcome.tables[1].name, "logs");
    assert_eq!(outcome.tables[1].rows, 1);
    let progress = reporter.progress();
    assert_eq!(progress.total, 2);
    assert_eq!(progress.done, 2);
    assert_eq!(progress.rows, 3);

    let rows = target
        .execute(
            "SELECT id, name, score, data, note FROM users ORDER BY id",
            10,
        )
        .unwrap();
    assert_eq!(
        rows.rows[0],
        vec![
            DbValue::Integer(1),
            DbValue::Text("Alice".into()),
            DbValue::Real(1.5),
            DbValue::Blob(vec![0x00, 0xff]),
            DbValue::Null,
        ]
    );
    assert_eq!(
        rows.rows[1],
        vec![
            DbValue::Integer(2),
            DbValue::Text("中文".into()),
            DbValue::Null,
            DbValue::Null,
            DbValue::Text(String::new()),
        ]
    );

    let info = target.execute("PRAGMA table_info(users)", 10).unwrap();
    assert_eq!(info.rows.len(), 5);
    let name_row = info.rows.iter().find(|row| common::text(&row[1]) == "name").unwrap();
    assert_eq!(name_row[3], DbValue::Integer(1), "name must be NOT NULL");
    let create_sql = target
        .execute(
            "SELECT sql FROM sqlite_schema WHERE type='table' AND name='users'",
            10,
        )
        .unwrap();
    assert!(
        common::text(&create_sql.rows[0][0])
            .to_ascii_uppercase()
            .contains("AUTOINCREMENT"),
        "source AUTOINCREMENT should be preserved"
    );

    // DB-12: new rows continue the identity sequence after the copied rows.
    target
        .execute("INSERT INTO users (name) VALUES ('third')", 10)
        .unwrap();
    let newest = target
        .execute("SELECT id FROM users WHERE name = 'third'", 10)
        .unwrap();
    assert_eq!(newest.rows[0][0], DbValue::Integer(3));
}

#[test]
fn db_02_skips_computed_source_columns() {
    let inner = sqlite_with(
        "CREATE TABLE calc (a INTEGER, b INTEGER GENERATED ALWAYS AS (a * 2) STORED);
         INSERT INTO calc (a) VALUES (5);",
    );
    let source = SpySource::new(inner);
    let table = table(
        "calc",
        vec![
            col("a", "INTEGER", true, false),
            {
                let mut computed = col("b", "INTEGER", true, false);
                computed.computed = true;
                computed
            },
        ],
        &[],
    );
    let target = sqlite();
    let outcome = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&table),
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 1);
    let executed = source.executed();
    let select = executed
        .iter()
        .find(|sql| sql.starts_with("SELECT"))
        .expect("source select should be recorded");
    assert!(select.contains("\"a\""), "{select}");
    assert!(!select.contains("\"b\""), "computed column must not be selected: {select}");

    let info = target.execute("PRAGMA table_info(calc)", 10).unwrap();
    assert_eq!(info.rows.len(), 1);
    assert_eq!(common::text(&info.rows[0][1]), "a");
    let rows = target.execute("SELECT a FROM calc", 10).unwrap();
    assert_eq!(rows.rows[0][0], DbValue::Integer(5));
}

#[test]
fn db_03_maps_mysql_source_schema_and_rows_into_sqlite() {
    let source = FakeSourceSession::new(vec![
        vec![
            DbValue::Integer(1),
            DbValue::Text("héllo".into()),
            DbValue::Text("2026-01-02 03:04:05".into()),
            DbValue::Integer(1),
            DbValue::Blob(vec![1, 2]),
            DbValue::Text("{\"a\":1}".into()),
        ],
        vec![
            DbValue::Integer(2),
            DbValue::Null,
            DbValue::Null,
            DbValue::Integer(0),
            DbValue::Null,
            DbValue::Null,
        ],
    ]);
    let mut source_table = table("articles", article_columns(), &["id"]);
    source_table.database = Some("srcdb".into());
    let target = sqlite();
    let outcome = import_database_tables(
        &source,
        DatabaseKind::Mysql,
        std::slice::from_ref(&source_table),
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 2);

    let select = &source.executed()[0];
    assert_eq!(
        select,
        "SELECT `id`, `title`, `created_at`, `flag`, `payload`, `meta` FROM `srcdb`.`articles`"
    );

    let info = target.execute("PRAGMA table_info(articles)", 10).unwrap();
    let types: Vec<(String, String)> = info
        .rows
        .iter()
        .map(|row| (common::text(&row[1]), common::text(&row[2])))
        .collect();
    assert_eq!(
        types,
        vec![
            ("id".into(), "INTEGER".into()),
            ("title".into(), "TEXT".into()),
            ("created_at".into(), "TEXT".into()),
            ("flag".into(), "INTEGER".into()),
            ("payload".into(), "BLOB".into()),
            ("meta".into(), "TEXT".into()),
        ]
    );
    let flag = info
        .rows
        .iter()
        .find(|row| common::text(&row[1]) == "flag")
        .unwrap();
    assert_eq!(flag[3], DbValue::Integer(1), "NOT NULL preserved");

    let rows = target
        .execute(
            "SELECT id, title, created_at, flag, payload, meta FROM articles ORDER BY id",
            10,
        )
        .unwrap();
    assert_eq!(
        rows.rows[0],
        vec![
            DbValue::Integer(1),
            DbValue::Text("héllo".into()),
            DbValue::Text("2026-01-02 03:04:05".into()),
            DbValue::Integer(1),
            DbValue::Blob(vec![1, 2]),
            DbValue::Text("{\"a\":1}".into()),
        ]
    );
    assert_eq!(rows.rows[1][4], DbValue::Null);
}

#[test]
fn db_04_generates_mysql_ddl_transaction_and_parameterized_inserts() {
    let source = sqlite_with(
        "CREATE TABLE items (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           name TEXT NOT NULL,
           price REAL,
           payload BLOB
         );
         INSERT INTO items (id, name, price, payload) VALUES
           (1, 'a', 1.5, X'0102'),
           (2, 'b', NULL, NULL);",
    );
    let schema = sqlite_import_table(&source, "items");
    let target = RecordingSession::new(false);
    let outcome = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&schema),
        &target,
        DatabaseKind::Mysql,
        Some("dest"),
        None,
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 2);
    assert_eq!(outcome.tables[0].rows, 2);

    let executed = target.executed();
    let create = executed
        .iter()
        .find(|sql| sql.starts_with("CREATE TABLE"))
        .expect("CREATE TABLE should execute");
    assert!(create.contains("CREATE TABLE `dest`.`items`"), "{create}");
    assert!(create.contains("`id` BIGINT NOT NULL AUTO_INCREMENT"), "{create}");
    assert!(create.contains("`name` LONGTEXT NOT NULL"), "{create}");
    assert!(create.contains("`price` DOUBLE"), "{create}");
    assert!(create.contains("`payload` LONGBLOB"), "{create}");
    assert!(create.contains("PRIMARY KEY (`id`)"), "{create}");
    assert!(executed.iter().any(|sql| sql == "START TRANSACTION"), "{executed:?}");
    assert!(executed.iter().any(|sql| sql == "COMMIT"), "{executed:?}");

    let calls = target.param_calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0].0,
        "INSERT INTO `dest`.`items` (`id`, `name`, `price`, `payload`) VALUES (?, ?, ?, ?)"
    );
    assert_eq!(
        calls[0].1,
        vec![
            DbValue::Integer(1),
            DbValue::Text("a".into()),
            DbValue::Real(1.5),
            DbValue::Blob(vec![1, 2]),
        ]
    );
    assert_eq!(
        calls[1].1,
        vec![
            DbValue::Integer(2),
            DbValue::Text("b".into()),
            DbValue::Null,
            DbValue::Null,
        ]
    );
}

#[test]
fn db_05_generates_mssql_identity_ddl_and_toggles_identity_insert() {
    let source = sqlite_with(
        "CREATE TABLE items (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT);
         INSERT INTO items (id, name) VALUES (1, 'a'), (2, 'b');",
    );
    let schema = sqlite_import_table(&source, "items");
    let target = RecordingSession::new(false);
    let outcome = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&schema),
        &target,
        DatabaseKind::Mssql,
        Some("destdb"),
        Some("dbo"),
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 2);
    let executed = target.executed();
    let create = executed
        .iter()
        .find(|sql| sql.starts_with("CREATE TABLE"))
        .expect("CREATE TABLE should execute");
    assert!(create.contains("CREATE TABLE [destdb].[dbo].[items]"), "{create}");
    assert!(create.contains("[id] BIGINT IDENTITY(1,1) NOT NULL"), "{create}");
    assert!(create.contains("[name] NVARCHAR(MAX)"), "{create}");
    assert!(create.contains("PRIMARY KEY ([id])"), "{create}");
    let on_index = executed
        .iter()
        .position(|sql| sql == "SET IDENTITY_INSERT [destdb].[dbo].[items] ON")
        .expect("IDENTITY_INSERT ON");
    let off_index = executed
        .iter()
        .position(|sql| sql == "SET IDENTITY_INSERT [destdb].[dbo].[items] OFF")
        .expect("IDENTITY_INSERT OFF");
    assert!(on_index < off_index);

    // Failure half-way must roll back, drop the new table, and still turn
    // IDENTITY_INSERT back off.
    let failing = RecordingSession::new(false).fail_on_insert(2);
    let error = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&schema),
        &failing,
        DatabaseKind::Mssql,
        Some("destdb"),
        Some("dbo"),
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("第 2 行"), "{error}");
    assert!(error.contains("items"), "{error}");
    let executed = failing.executed();
    assert!(executed.iter().any(|sql| sql == "ROLLBACK TRANSACTION"), "{executed:?}");
    assert!(
        executed.contains(&"SET IDENTITY_INSERT [destdb].[dbo].[items] ON".to_string()),
        "{executed:?}"
    );
    assert!(
        executed.contains(&"SET IDENTITY_INSERT [destdb].[dbo].[items] OFF".to_string()),
        "{executed:?}"
    );
    assert!(
        executed
            .iter()
            .any(|sql| sql.starts_with("DROP TABLE IF EXISTS [destdb].[dbo].[items]")),
        "{executed:?}"
    );
}

#[test]
fn db_06_applies_on_exists_policies_across_tables() {
    let source = sqlite_with(
        "CREATE TABLE a (id INTEGER, val TEXT);
         CREATE TABLE b (id INTEGER, val TEXT);
         INSERT INTO a VALUES (1, 'new');
         INSERT INTO b VALUES (2, 'b');",
    );
    let tables = vec![
        sqlite_import_table(&source, "a"),
        sqlite_import_table(&source, "b"),
    ];

    let target = sqlite_with(
        "CREATE TABLE a (id INTEGER, val TEXT);
         INSERT INTO a VALUES (99, 'keep');",
    );
    let error = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        &tables,
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        None,
        &options(OnTableExists::Fail),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("已存在"), "{error}");
    let rows = target.execute("SELECT id, val FROM a", 10).unwrap();
    assert_eq!(rows.rows, vec![vec![DbValue::Integer(99), DbValue::Text("keep".into())]]);
    let b_exists = target
        .execute("SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='b'", 10)
        .unwrap();
    assert_eq!(b_exists.rows[0][0], DbValue::Integer(0));

    let outcome = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        &tables,
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        None,
        &options(OnTableExists::Skip),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 1);
    assert!(outcome.tables[0].skipped);
    assert_eq!(outcome.tables[0].rows, 0);
    assert!(!outcome.tables[1].skipped);
    assert_eq!(outcome.tables[1].rows, 1);
    let rows = target.execute("SELECT id, val FROM a", 10).unwrap();
    assert_eq!(rows.rows, vec![vec![DbValue::Integer(99), DbValue::Text("keep".into())]]);
    assert_eq!(count(&target, "b"), 1);

    let outcome = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        &tables,
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        None,
        &options(OnTableExists::Replace),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 2);
    let rows = target.execute("SELECT id, val FROM a", 10).unwrap();
    assert_eq!(rows.rows, vec![vec![DbValue::Integer(1), DbValue::Text("new".into())]]);
    let rows = target.execute("SELECT id, val FROM b", 10).unwrap();
    assert_eq!(rows.rows, vec![vec![DbValue::Integer(2), DbValue::Text("b".into())]]);
}

#[test]
fn db_07_appends_to_existing_target_tables_with_mapping_rules() {
    let target = sqlite_with(
        "CREATE TABLE users (
           id INTEGER PRIMARY KEY,
           Name TEXT,
           extra TEXT DEFAULT 'x'
         );
         INSERT INTO users (id, Name, extra) VALUES (100, 'old', 'e');
         CREATE TABLE t (id INTEGER, required TEXT NOT NULL);",
    );
    let target_users = sqlite_import_table(&target, "users");
    let target_t = sqlite_import_table(&target, "t");

    let source = sqlite_with(
        "CREATE TABLE users (id INTEGER, name TEXT, unknown_col TEXT);
         INSERT INTO users (id, name, unknown_col) VALUES (1, 'new', 'ignored');
         CREATE TABLE t (id INTEGER);
         INSERT INTO t (id) VALUES (1);",
    );
    let source_users = sqlite_import_table(&source, "users");
    let source_t = sqlite_import_table(&source, "t");

    let outcome = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&source_users),
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        Some(std::slice::from_ref(&target_users)),
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 1);
    assert!(
        outcome.tables[0]
            .warnings
            .iter()
            .any(|warning| warning.contains("unknown_col")),
        "{:?}",
        outcome.tables[0].warnings
    );
    let rows = target
        .execute("SELECT id, Name, extra FROM users ORDER BY id", 10)
        .unwrap();
    assert_eq!(rows.rows.len(), 2);
    assert_eq!(
        rows.rows[0],
        vec![
            DbValue::Integer(1),
            DbValue::Text("new".into()),
            DbValue::Text("x".into()),
        ]
    );
    assert_eq!(
        rows.rows[1],
        vec![
            DbValue::Integer(100),
            DbValue::Text("old".into()),
            DbValue::Text("e".into()),
        ]
    );

    let error = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&source_t),
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        Some(std::slice::from_ref(&target_t)),
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("required"), "{error}");
    assert!(error.contains("不能为空"), "{error}");
    assert_eq!(count(&target, "t"), 0);

    let mut missing = simple_kind_table("missing_src");
    missing.database = None;
    let error = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        &[missing],
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        Some(std::slice::from_ref(&target_users)),
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("目标表不存在"), "{error}");
}

#[test]
fn db_08_reports_target_write_failure_and_rolls_back() {
    let source = sqlite_with(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO items (id, name) VALUES (1, 'a'), (2, 'b');",
    );
    let schema = sqlite_import_table(&source, "items");
    let target = RecordingSession::new(false).fail_on_insert(2);
    let error = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&schema),
        &target,
        DatabaseKind::Mysql,
        Some("app"),
        None,
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("items"), "{error}");
    assert!(error.contains("第 2 行"), "{error}");
    let executed = target.executed();
    assert!(executed.iter().any(|sql| sql == "ROLLBACK"), "{executed:?}");
    assert!(!executed.iter().any(|sql| sql == "COMMIT"), "{executed:?}");
    assert!(
        executed
            .iter()
            .any(|sql| sql.starts_with("DROP TABLE IF EXISTS `app`.`items`")),
        "{executed:?}"
    );
}

#[test]
fn db_09_handles_empty_selection_and_source_failures() {
    let source = FakeSourceSession::new(vec![]);
    let target = RecordingSession::new(false);
    let error = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        &[],
        &target,
        DatabaseKind::Mysql,
        Some("app"),
        None,
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("请选择至少一个表"), "{error}");
    assert!(target.executed().is_empty());
    assert!(target.param_calls().is_empty());

    let failing = FakeSourceSession::failing("source down");
    let broken = simple_kind_table("broken");
    let sqlite_target = sqlite();
    let error = import_database_tables(
        &failing,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&broken),
        &sqlite_target,
        DatabaseKind::Sqlite,
        None,
        None,
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("source down"), "{error}");
    let exists = sqlite_target
        .execute(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='broken'",
            10,
        )
        .unwrap();
    assert_eq!(exists.rows[0][0], DbValue::Integer(0));
}

#[test]
fn db_10_copies_empty_and_large_tables() {
    let empty_source = sqlite_with("CREATE TABLE empty_t (id INTEGER, name TEXT);");
    let empty_schema = sqlite_import_table(&empty_source, "empty_t");
    let target = sqlite();
    let outcome = import_database_tables(
        &empty_source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&empty_schema),
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(outcome.rows, 0);
    assert_eq!(count(&target, "empty_t"), 0);

    let values: Vec<String> = (1..=1200)
        .map(|index| format!("({index}, 'v{index}')"))
        .collect();
    let source = sqlite_with(&format!(
        "CREATE TABLE big (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO big (id, name) VALUES {};",
        values.join(",")
    ));
    let big_schema = sqlite_import_table(&source, "big");
    let target = sqlite();
    let reporter = ImportReporter::new();
    let outcome = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&big_schema),
        &target,
        DatabaseKind::Sqlite,
        None,
        None,
        None,
        &default_options(),
        &reporter,
    )
    .unwrap();
    assert_eq!(outcome.rows, 1200);
    assert_eq!(count(&target, "big"), 1200);
    assert_eq!(reporter.progress().rows, 1200);
}

#[test]
fn db_11_reports_cancellation_before_touching_target() {
    let source = sqlite_with(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO items (id, name) VALUES (1, 'a');",
    );
    let schema = sqlite_import_table(&source, "items");
    let target = RecordingSession::new(false);
    let reporter = ImportReporter::new();
    reporter.cancel();
    let error = import_database_tables(
        &source,
        DatabaseKind::Sqlite,
        std::slice::from_ref(&schema),
        &target,
        DatabaseKind::Mysql,
        Some("app"),
        None,
        None,
        &default_options(),
        &reporter,
    )
    .unwrap_err();
    assert!(error.contains("已取消"), "{error}");
    assert!(target.executed().is_empty());
    assert!(target.param_calls().is_empty());
}

#[test]
fn db_12_source_query_uses_qualified_names_and_values() {
    let source = FakeSourceSession::new(vec![vec![
        DbValue::Integer(7),
        DbValue::Text("x".into()),
        DbValue::Text("2026-01-01".into()),
        DbValue::Integer(1),
        DbValue::Blob(vec![9]),
        DbValue::Null,
    ]]);
    let mut schema = table("a`b", article_columns(), &["id"]);
    schema.database = Some("weird`db".into());
    let target = RecordingSession::new(false);
    import_database_tables(
        &source,
        DatabaseKind::Mysql,
        std::slice::from_ref(&schema),
        &target,
        DatabaseKind::Mysql,
        Some("dest`db"),
        None,
        None,
        &default_options(),
        &ImportReporter::new(),
    )
    .unwrap();
    let select = &source.executed()[0];
    assert!(select.contains("FROM `weird``db`.`a``b`"), "{select}");
    let create = target
        .executed()
        .into_iter()
        .find(|sql| sql.starts_with("CREATE TABLE"))
        .unwrap();
    assert!(create.contains("CREATE TABLE `dest``db`.`a``b`"), "{create}");
    let _ = qr(&[], vec![]);
}
