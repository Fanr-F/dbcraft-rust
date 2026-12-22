use dbcraft_sql::{
    Catalog, ColumnInfo, CompletionEngine, Dialect, IndexInfo, RoutineInfo, RoutineKind,
    TableInfo, TriggerInfo, extract_completion_context, keyword_completions,
    should_open_completion_on_input,
};

fn catalog() -> Catalog {
    Catalog {
        tables: vec![
            TableInfo {
                database: Some("app".into()),
                schema: Some("dbo".into()),
                name: "users".into(),
                columns: vec![
                    ColumnInfo::new("id", "INT"),
                    ColumnInfo::new("name", "NVARCHAR(100)"),
                    ColumnInfo::new("email", "NVARCHAR(200)"),
                ],
                indexes: vec![
                    IndexInfo::new("PK_users", vec!["id".into()]),
                    IndexInfo::new("IX_users_email", vec!["email".into()]),
                ],
                triggers: vec![TriggerInfo {
                    name: "trg_users_audit".into(),
                    disabled: false,
                }],
                constraints: vec!["PK_users".into(), "FK_users_orders".into()],
                ..TableInfo::default()
            },
            TableInfo {
                database: Some("app".into()),
                schema: Some("dbo".into()),
                name: "aaa_rename".into(),
                columns: vec![
                    ColumnInfo::new("id", "INT"),
                    ColumnInfo::new("name", "NVARCHAR(50)"),
                    ColumnInfo::new("addtime", "DATETIME"),
                ],
                indexes: vec![
                    IndexInfo::new("PK_aaa_rename", vec!["id".into()]),
                    IndexInfo::new("IX_aaa_rename_addtime", vec!["addtime".into()]),
                ],
                ..TableInfo::default()
            },
            TableInfo {
                database: Some("app".into()),
                schema: Some("dbo".into()),
                name: "orders".into(),
                columns: vec![
                    ColumnInfo::new("id", "INT"),
                    ColumnInfo::new("user_id", "INT"),
                    ColumnInfo::new("amount", "DECIMAL(10,2)"),
                ],
                ..TableInfo::default()
            },
        ],
        views: vec![TableInfo {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "v_users".into(),
            ..TableInfo::default()
        }],
        routines: vec![RoutineInfo {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "sp_test".into(),
            kind: RoutineKind::Procedure,
            table_valued: false,
        }],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        active_schema: Some("dbo".into()),
        ..Catalog::default()
    }
}

fn engine() -> CompletionEngine {
    let mut engine = CompletionEngine::new(Dialect::MsSql);
    engine.set_catalog(catalog());
    engine
}

fn labels(sql: &str) -> Vec<String> {
    engine()
        .complete(sql, sql.len())
        .into_iter()
        .map(|item| item.label)
        .collect()
}

fn clause(sql: &str) -> String {
    extract_completion_context(sql, sql.len(), Some(Dialect::MsSql)).clause
}

fn assert_has(sql: &str, expected: &[&str]) {
    let items = labels(sql);
    for label in expected {
        assert!(
            items.iter().any(|item| item == label),
            "{sql:?} missing {label}: {items:?}"
        );
    }
}

fn assert_absent(sql: &str, absent: &[&str]) {
    let items = labels(sql);
    for label in absent {
        assert!(
            !items.iter().any(|item| item == label),
            "{sql:?} should not include {label}: {items:?}"
        );
    }
}

fn assert_has_suffix(sql: &str, suffix: &str) {
    let items = labels(sql);
    assert!(
        items.iter().any(|item| item.ends_with(suffix)),
        "{sql:?} missing *{suffix}: {items:?}"
    );
}

fn assert_exact(sql: &str, expected: &[&str]) {
    let items = labels(sql);
    assert_eq!(items, expected, "{sql:?}");
}

fn assert_empty(sql: &str) {
    let items = labels(sql);
    assert!(items.is_empty(), "{sql:?} should be empty: {items:?}");
}

#[test]
fn mssql_object_keywords_follow_doc() {
    assert_has(
        "CREATE ",
        &[
            "TABLE",
            "VIEW",
            "INDEX",
            "PROCEDURE",
            "PROC",
            "FUNCTION",
            "TRIGGER",
            "DATABASE",
            "SCHEMA",
            "USER",
            "ROLE",
            "LOGIN",
            "SEQUENCE",
            "SYNONYM",
            "TYPE",
            "STATISTICS",
            "PARTITION",
            "AGGREGATE",
            "RULE",
            "DEFAULT",
            "ASSEMBLY",
            "CREDENTIAL",
            "ENDPOINT",
            "UNIQUE",
            "CLUSTERED",
            "NONCLUSTERED",
            "COLUMNSTORE",
            "SPATIAL",
            "XML",
            "OR",
        ],
    );
    assert_has("CREATE UNIQUE ", &["CLUSTERED", "NONCLUSTERED", "INDEX"]);
    assert_has("CREATE CLUSTERED ", &["COLUMNSTORE", "INDEX"]);
    assert_has("CREATE NONCLUSTERED ", &["COLUMNSTORE", "HASH", "INDEX"]);
    assert_has("CREATE CLUSTERED COLUMNSTORE ", &["INDEX"]);
    assert_has("CREATE SPATIAL ", &["INDEX"]);
    assert_has("CREATE PRIMARY ", &["XML"]);
    assert_has("CREATE OR ", &["ALTER"]);
    for keyword in [
        "TIES",
        "PERSISTED",
        "SPARSE",
        "MASKED",
        "ENCRYPTED",
        "HIDDEN",
        "PERIOD",
        "FILESTREAM",
        "GENERATED",
        "START",
        "COLUMNSTORE",
        "SPATIAL",
        "READONLY",
        "RETURNS",
        "LOCAL",
        "GLOBAL",
        "MARK",
        "UNCOMMITTED",
        "REPEATABLE",
        "GO",
    ] {
        assert!(
            keyword_completions(Some(Dialect::MsSql), Some("16.0")).contains(&keyword.to_string()),
            "missing keyword {keyword}"
        );
    }
}

#[test]
fn mssql_table_hints_complete_with_details() {
    let engine = engine();
    let items = engine.complete("SELECT * FROM dbo.users WITH (", 32);
    for expected in [
        "NOLOCK",
        "READUNCOMMITTED",
        "READCOMMITTED",
        "READCOMMITTEDLOCK",
        "REPEATABLEREAD",
        "SERIALIZABLE",
        "SNAPSHOT",
        "HOLDLOCK",
        "UPDLOCK",
        "XLOCK",
        "ROWLOCK",
        "PAGLOCK",
        "TABLOCK",
        "TABLOCKX",
        "READPAST",
        "NOEXPAND",
        "INDEX",
        "FORCESEEK",
        "FORCESCAN",
        "KEEPIDENTITY",
        "KEEPDEFAULTS",
        "IGNORE_CONSTRAINTS",
        "IGNORE_TRIGGERS",
        "SPATIAL_WINDOW_MAX_CELLS",
    ] {
        assert!(
            items.iter().any(|item| item.label == expected),
            "table hint missing {expected}"
        );
        let item = items.iter().find(|item| item.label == expected).unwrap();
        assert_ne!(item.detail, "关键字", "detail for {expected}");
    }
    assert!(items.iter().all(|item| item.label != "NOWAIT"));
    assert_has(
        "SELECT * FROM dbo.users WITH (NOLOCK, ",
        &["NOLOCK", "HOLDLOCK", "UPDLOCK"],
    );
    assert_eq!(
        clause("SELECT * FROM dbo.users WITH (NOLOCK, "),
        "table-hint"
    );
    assert_eq!(
        clause("SELECT * FROM dbo.users WITH (INDEX ("),
        "mssql-table-hint-index"
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (INDEX (",
        &["IX_users_email", "PK_users", "0"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (FORCESEEK (",
        &["IX_users_email", "PK_users"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (INDEX = ",
        &["IX_users_email", "PK_users", "0"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (SPATIAL_WINDOW_MAX_CELLS = ",
        &["64", "256", "1024"],
    );
    assert_has("UPDATE dbo.users WITH (", &["ROWLOCK", "NOLOCK", "TABLOCK"]);
    assert_has(
        "DELETE FROM dbo.users WITH (",
        &["ROWLOCK", "NOLOCK", "TABLOCK"],
    );
    assert_has(
        "INSERT INTO dbo.users WITH (",
        &["ROWLOCK", "NOLOCK", "TABLOCK"],
    );
}

#[test]
fn mssql_table_hint_with_keyword_is_suggested_after_table_source() {
    let sql = "SELECT * FROM [dbo].[aaa_rename] with";
    assert_eq!(clause(sql), "mssql-from-after-source");
    assert_has(sql, &["WITH"]);
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert!(should_open_completion_on_input(
        sql,
        sql.len(),
        true,
        Some(&context),
        Some(Dialect::MsSql)
    ));

    let sql = "SELECT * FROM [dbo].[aaa_rename] with ";
    assert_eq!(clause(sql), "table-hint-paren");
    assert_exact(sql, &["("]);

    assert_has(
        "SELECT * FROM [dbo].[aaa_rename] with (",
        &["NOLOCK", "INDEX", "FORCESEEK"],
    );

    for sql in [
        "SELECT * FROM users ",
        "SELECT * FROM users JOIN orders ",
        "SELECT * FROM users CROSS JOIN orders ",
    ] {
        assert_has(sql, &["WITH"]);
    }
    let join_with = "SELECT * FROM users JOIN orders with";
    assert_eq!(clause(join_with), "mssql-join-on");
    assert_has(join_with, &["WITH"]);
}

#[test]
fn mssql_query_hints_complete_with_details() {
    let engine = engine();
    let sql = "SELECT * FROM dbo.users OPTION (";
    let items = engine.complete(sql, sql.len());
    for expected in [
        "RECOMPILE",
        "MAXDOP",
        "MAXRECURSION",
        "OPTIMIZE FOR",
        "OPTIMIZE FOR UNKNOWN",
        "USE PLAN",
        "USE HINT",
        "PARAMETERIZATION",
        "FORCE ORDER",
        "KEEP PLAN",
        "KEEPFIXED PLAN",
        "EXPAND VIEWS",
        "ROBUST PLAN",
        "FAST",
        "QUERYTRACEON",
        "LABEL",
        "DISABLE_OPTIMIZER_ROWGOAL",
        "ENABLE_QUERY_OPTIMIZER_HOTFIXES",
        "NO_PERFORMANCE_SPOOL",
        "DISABLE_BATCH_MODE_ADAPTIVE_JOINS",
        "IGNORE_NONCLUSTERED_COLUMNSTORE_INDEX",
        "LOOP JOIN",
        "MERGE JOIN",
        "HASH JOIN",
        "CONCAT UNION",
        "MERGE UNION",
        "HASH UNION",
        "ORDER GROUP",
        "HASH GROUP",
    ] {
        assert!(
            items.iter().any(|item| item.label == expected),
            "query hint missing {expected}"
        );
        let item = items.iter().find(|item| item.label == expected).unwrap();
        assert_ne!(item.detail, "关键字", "detail for {expected}");
    }
    assert_eq!(
        items.first().map(|item| item.label.as_str()),
        Some("RECOMPILE")
    );

    assert_has(
        "SELECT * FROM dbo.users OPTION (RECOMPILE, ",
        &["MAXDOP", "USE HINT", "RECOMPILE"],
    );
    assert_exact(
        "SELECT * FROM dbo.users OPTION (PARAMETERIZATION ",
        &["SIMPLE", "FORCED"],
    );
    assert_empty("SELECT * FROM dbo.users OPTION (MAXDOP ");
    assert_empty("SELECT * FROM dbo.users OPTION (MAXRECURSION ");
    assert_empty("SELECT * FROM dbo.users OPTION (FAST ");
    assert_empty("SELECT * FROM dbo.users OPTION (LABEL = ");
    assert_has(
        "SELECT * FROM dbo.users OPTION (MAXDOP 4, ",
        &["RECOMPILE", "MAXDOP"],
    );
    assert_has("SELECT * FROM dbo.users OPTION (OPTIMIZE ", &["FOR"]);
    assert_has(
        "SELECT * FROM dbo.users OPTION (OPTIMIZE FOR ",
        &["UNKNOWN"],
    );
    assert_empty("SELECT * FROM dbo.users OPTION (OPTIMIZE FOR (");
    assert_has(
        "SELECT * FROM dbo.users OPTION (OPTIMIZE FOR (@id ",
        &["UNKNOWN"],
    );
    assert_empty("SELECT * FROM dbo.users OPTION (USE PLAN ");
    assert_has("SELECT * FROM dbo.users OPTION (USE ", &["HINT", "PLAN"]);
    let use_hint = engine.complete("SELECT * FROM dbo.users OPTION (USE HINT (", 45);
    assert!(
        use_hint
            .iter()
            .any(|item| item.label == "FORCE_LEGACY_CARDINALITY_ESTIMATION")
    );
    let force = use_hint
        .iter()
        .find(|item| item.label == "FORCE_LEGACY_CARDINALITY_ESTIMATION")
        .unwrap();
    assert_eq!(force.insert, "'FORCE_LEGACY_CARDINALITY_ESTIMATION'");
    assert_has(
        "SELECT * FROM dbo.users OPTION (HASH ",
        &["GROUP", "JOIN", "UNION"],
    );
    assert_has("SELECT * FROM dbo.users OPTION (ORDER ", &["GROUP"]);
    assert_has("SELECT * FROM dbo.users OPTION (LOOP ", &["JOIN"]);
    assert_has("SELECT * FROM dbo.users OPTION (MERGE ", &["JOIN", "UNION"]);
    assert_has("SELECT * FROM dbo.users OPTION (CONCAT ", &["UNION"]);
}

#[test]
fn mssql_create_index_options_and_phases() {
    let engine = engine();
    let sql = "CREATE INDEX ix_users_name ON dbo.users (name) WITH (";
    let items = engine.complete(sql, sql.len());
    for expected in [
        "ONLINE",
        "DROP_EXISTING",
        "MAXDOP",
        "DATA_COMPRESSION",
        "FILLFACTOR",
        "PAD_INDEX",
        "SORT_IN_TEMPDB",
        "IGNORE_DUP_KEY",
        "STATISTICS_NORECOMPUTE",
        "STATISTICS_INCREMENTAL",
        "RESUMABLE",
        "MAX_DURATION",
        "ALLOW_ROW_LOCKS",
        "ALLOW_PAGE_LOCKS",
        "XML_COMPRESSION",
        "OPTIMIZE_FOR_SEQUENTIAL_KEY",
        "COMPRESSION_DELAY",
        "MEMORY_OPTIMIZED",
        "BUCKET_COUNT",
    ] {
        assert!(
            items.iter().any(|item| item.label == expected),
            "index option missing {expected}"
        );
        let item = items.iter().find(|item| item.label == expected).unwrap();
        assert_ne!(item.detail, "关键字", "detail for {expected}");
    }
    assert_exact(
        "CREATE INDEX ix ON dbo.users (name) WITH (ONLINE = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (name) WITH (ONLINE = ON, ",
        &["ONLINE", "DROP_EXISTING", "MAXDOP"],
    );
    assert_exact(
        "CREATE INDEX ix ON dbo.users (name) WITH (DATA_COMPRESSION = ",
        &["NONE", "ROW", "PAGE", "COLUMNSTORE", "COLUMNSTORE_ARCHIVE"],
    );
    assert_empty("CREATE INDEX ix ON dbo.users (name) WITH (MAXDOP = ");
    assert_empty("CREATE INDEX ix ON dbo.users (name) WITH (FILLFACTOR = ");
    assert_exact(
        "CREATE INDEX ix ON dbo.users (name) WITH (DATA_COMPRESSION = PAGE ON ",
        &["PARTITIONS"],
    );

    // Index column / INCLUDE / tail phases.
    let cols = labels("CREATE INDEX ix_users_name ON dbo.users (");
    assert!(cols.iter().any(|label| label == "name"), "{cols:?}");
    assert!(cols.iter().any(|label| label == "email"), "{cols:?}");
    assert_exact(
        "CREATE INDEX ix_users_name ON dbo.users (name ",
        &["ASC", "DESC"],
    );
    let include_cols = labels("CREATE INDEX ix_users_name ON dbo.users (name) INCLUDE (");
    assert!(
        include_cols.iter().any(|label| label == "email"),
        "{include_cols:?}"
    );
    assert_has(
        "CREATE INDEX ix_users_name ON dbo.users (name) ",
        &["INCLUDE", "WHERE", "WITH", "ON"],
    );
    assert_has(
        "CREATE INDEX ix_users_name ON dbo.users (name) INCLUDE (email) ",
        &["WHERE", "WITH", "ON"],
    );
    assert_has(
        "CREATE INDEX ix_users_name ON dbo.users (name) WITH (ONLINE = ON) ",
        &["ON"],
    );
    assert_has(
        "CREATE INDEX ix_users_name ON dbo.users (name) ",
        &["INCLUDE", "WHERE", "WITH", "ON"],
    );
    // Clustered columnstore and XML/spatial variants.
    assert_has(
        "CREATE CLUSTERED COLUMNSTORE INDEX cci ON dbo.orders ",
        &["ORDER", "WITH", "ON"],
    );
    assert_has(
        "CREATE SPATIAL INDEX six ON dbo.orders (amount) USING ",
        &[
            "GEOMETRY_GRID",
            "GEOGRAPHY_GRID",
            "GEOMETRY_AUTO_GRID",
            "GEOGRAPHY_AUTO_GRID",
        ],
    );
    assert_has(
        "CREATE XML INDEX xix ON dbo.orders (amount) USING ",
        &["XML"],
    );
    assert_has(
        "CREATE XML INDEX xix ON dbo.orders (amount) USING XML ",
        &["INDEX"],
    );
    assert_has(
        "CREATE XML INDEX xix ON dbo.orders (amount) USING XML INDEX xix2 ",
        &["FOR"],
    );
    assert_has(
        "CREATE XML INDEX xix ON dbo.orders (amount) USING XML INDEX xix2 FOR ",
        &["VALUE", "PATH", "PROPERTY"],
    );
}

#[test]
fn mssql_alter_and_drop_index_follow_doc() {
    assert_has(
        "ALTER INDEX ix ON dbo.users ",
        &[
            "REBUILD",
            "REORGANIZE",
            "DISABLE",
            "ENABLE",
            "SET",
            "RESUME",
            "PAUSE",
            "ABORT",
        ],
    );
    assert_has(
        "ALTER INDEX ALL ON dbo.users ",
        &["REBUILD", "REORGANIZE", "DISABLE"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REBUILD ",
        &["PARTITION", "WITH"],
    );
    assert_has("ALTER INDEX ix ON dbo.users REBUILD PARTITION = ", &["ALL"]);
    let rebuild_items = labels("ALTER INDEX ix ON dbo.users REBUILD WITH (");
    assert!(rebuild_items.iter().any(|label| label == "ONLINE"));
    assert!(
        rebuild_items
            .iter()
            .any(|label| label == "WAIT_AT_LOW_PRIORITY")
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users SET (",
        &["ALLOW_ROW_LOCKS", "ALLOW_PAGE_LOCKS", "IGNORE_DUP_KEY"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REORGANIZE WITH (",
        &["LOB_COMPACTION"],
    );
    assert_exact(
        "ALTER INDEX ix ON dbo.users REORGANIZE WITH (LOB_COMPACTION = ",
        &["ON", "OFF"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REBUILD WITH (WAIT_AT_LOW_PRIORITY (",
        &["MAX_DURATION", "ABORT_AFTER_WAIT"],
    );
    assert_exact(
        "ALTER INDEX ix ON dbo.users REBUILD WITH (WAIT_AT_LOW_PRIORITY (ABORT_AFTER_WAIT = ",
        &["NONE", "SELF", "BLOCKERS"],
    );
    assert_empty("ALTER INDEX ix ON dbo.users REBUILD WITH (WAIT_AT_LOW_PRIORITY (MAX_DURATION = ");
    assert_exact(
        "ALTER INDEX ix ON dbo.users REBUILD WITH (WAIT_AT_LOW_PRIORITY (MAX_DURATION = 5 ",
        &["MINUTES"],
    );

    assert_has("DROP INDEX ix ON dbo.users ", &["WITH"]);
    assert_has("DROP INDEX ix ON dbo.users WITH (", &["ONLINE"]);
    assert_exact("DROP INDEX ix ON dbo.users WITH (ONLINE = ", &["ON", "OFF"]);
    assert_has("DROP INDEX ", &["IF"]);
    assert_has("DROP INDEX IF ", &["EXISTS"]);
}

#[test]
fn mssql_create_table_columns_and_options() {
    assert_has(
        "CREATE TABLE dbo.t (",
        &[
            "CONSTRAINT",
            "PRIMARY",
            "UNIQUE",
            "FOREIGN",
            "CHECK",
            "DEFAULT",
            "INDEX",
            "PERIOD",
        ],
    );
    let types = labels("CREATE TABLE dbo.t (id ");
    for expected in [
        "INT",
        "BIGINT",
        "NVARCHAR",
        "DATETIME2",
        "UNIQUEIDENTIFIER",
        "XML",
        "DECIMAL",
    ] {
        assert!(
            types.iter().any(|label| label == expected),
            "missing type {expected}: {types:?}"
        );
    }
    assert_has(
        "CREATE TABLE dbo.t (id INT ",
        &[
            "NOT",
            "NULL",
            "DEFAULT",
            "PRIMARY",
            "UNIQUE",
            "CHECK",
            "REFERENCES",
            "IDENTITY",
            "COLLATE",
            "SPARSE",
            "FILESTREAM",
            "ROWGUIDCOL",
            "GENERATED",
            "MASKED",
            "ENCRYPTED",
            "CONSTRAINT",
        ],
    );
    assert_exact("CREATE TABLE dbo.t (id INT NOT ", &["NULL"]);
    assert_exact("CREATE TABLE dbo.t (id INT PRIMARY ", &["KEY"]);
    assert_exact("CREATE TABLE dbo.t (id INT GENERATED ", &["ALWAYS"]);
    assert_exact("CREATE TABLE dbo.t (id INT GENERATED ALWAYS ", &["AS"]);
    assert_exact("CREATE TABLE dbo.t (id INT GENERATED ALWAYS AS ", &["ROW"]);
    assert_has(
        "CREATE TABLE dbo.t (id INT GENERATED ALWAYS AS ROW ",
        &["START", "END"],
    );
    assert_has("CREATE TABLE dbo.t (id INT MASKED ", &["WITH"]);
    assert_has("CREATE TABLE dbo.t (PRIMARY ", &["KEY"]);
    assert_has(
        "CREATE TABLE dbo.t (PRIMARY KEY ",
        &["CLUSTERED", "NONCLUSTERED"],
    );
    assert_has(
        "CREATE TABLE dbo.t (CONSTRAINT pk ",
        &["PRIMARY", "FOREIGN", "UNIQUE", "CHECK", "DEFAULT"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) ",
        &["WITH", "ON", "TEXTIMAGE_ON", "FILESTREAM_ON"],
    );
    let table_options = labels("CREATE TABLE dbo.t (id INT) WITH (");
    for expected in [
        "DATA_COMPRESSION",
        "MEMORY_OPTIMIZED",
        "DURABILITY",
        "LOCK_ESCALATION",
        "SYSTEM_VERSIONING",
        "XML_COMPRESSION",
        "REMOTE_DATA_ARCHIVE",
    ] {
        assert!(
            table_options.iter().any(|label| label == expected),
            "table option missing {expected}: {table_options:?}"
        );
    }
    assert_exact(
        "CREATE TABLE dbo.t (id INT) WITH (DATA_COMPRESSION = ",
        &["NONE", "ROW", "PAGE"],
    );
    assert_exact(
        "CREATE TABLE dbo.t (id INT) WITH (DURABILITY = ",
        &["SCHEMA_AND_DATA", "SCHEMA_ONLY"],
    );
    assert_exact(
        "CREATE TABLE dbo.t (id INT) WITH (LOCK_ESCALATION = ",
        &["AUTO", "TABLE", "DISABLE"],
    );
    assert_exact(
        "CREATE TABLE dbo.t (id INT) WITH (MEMORY_OPTIMIZED = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (",
        &[
            "HISTORY_TABLE",
            "DATA_CONSISTENCY_CHECK",
            "HISTORY_RETENTION_PERIOD",
        ],
    );
    assert_exact(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (DATA_CONSISTENCY_CHECK = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (HISTORY_RETENTION_PERIOD = ",
        &["INFINITE", "DAY", "MONTH", "YEAR"],
    );
}

#[test]
fn mssql_alter_table_follows_doc() {
    assert_has(
        "ALTER TABLE dbo.users ",
        &[
            "ADD", "ALTER", "DROP", "WITH", "CHECK", "NOCHECK", "ENABLE", "DISABLE", "SET",
            "SWITCH", "REBUILD",
        ],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD ",
        &[
            "COLUMN",
            "CONSTRAINT",
            "PRIMARY",
            "FOREIGN",
            "UNIQUE",
            "CHECK",
            "DEFAULT",
            "PERIOD",
        ],
    );
    let types = labels("ALTER TABLE dbo.users ADD COLUMN age ");
    assert!(types.iter().any(|label| label == "INT"), "{types:?}");
    assert_has(
        "ALTER TABLE dbo.users ADD COLUMN age INT ",
        &["NOT", "NULL", "DEFAULT", "PRIMARY", "CHECK", "CONSTRAINT"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD CONSTRAINT pk ",
        &["PRIMARY", "FOREIGN", "UNIQUE", "CHECK", "DEFAULT"],
    );
    assert_has(
        "ALTER TABLE dbo.users DROP ",
        &["COLUMN", "CONSTRAINT", "PERIOD"],
    );
    assert_has("ALTER TABLE dbo.users DROP COLUMN ", &["IF"]);
    assert_has("ALTER TABLE dbo.users DROP COLUMN IF ", &["EXISTS"]);
    assert_has("ALTER TABLE dbo.users ALTER ", &["COLUMN"]);
    let types = labels("ALTER TABLE dbo.users ALTER COLUMN name ");
    assert!(types.iter().any(|label| label == "NVARCHAR"), "{types:?}");
    assert_has(
        "ALTER TABLE dbo.users ALTER COLUMN name NVARCHAR(100) ",
        &["NULL", "NOT", "COLLATE", "SPARSE", "MASKED"],
    );
    assert_has("ALTER TABLE dbo.users WITH ", &["CHECK", "NOCHECK"]);
    assert_has("ALTER TABLE dbo.users WITH CHECK ", &["ADD", "CHECK"]);
    assert_has("ALTER TABLE dbo.users CHECK ", &["CONSTRAINT"]);
    assert_has("ALTER TABLE dbo.users CHECK CONSTRAINT ", &["ALL"]);
    assert_has(
        "ALTER TABLE dbo.users ENABLE ",
        &["TRIGGER", "CHANGE_TRACKING", "CHANGE_DATA_CAPTURE"],
    );
    assert_has("ALTER TABLE dbo.users ENABLE TRIGGER ", &["ALL"]);
    assert_has("ALTER TABLE dbo.users SWITCH ", &["PARTITION"]);
    assert_has(
        "ALTER TABLE dbo.users SET (",
        &["LOCK_ESCALATION", "SYSTEM_VERSIONING", "DATA_COMPRESSION"],
    );
}

#[test]
fn mssql_views_procedures_functions_triggers() {
    assert_has("CREATE VIEW dbo.v ", &["AS", "WITH"]);
    assert_has(
        "CREATE VIEW dbo.v WITH ",
        &["ENCRYPTION", "SCHEMABINDING", "VIEW_METADATA"],
    );
    assert_has(
        "CREATE VIEW dbo.v WITH ENCRYPTION ",
        &["ENCRYPTION", "SCHEMABINDING", "VIEW_METADATA", "AS"],
    );
    assert_exact("CREATE VIEW dbo.v AS ", &["SELECT", "WITH"]);
    assert_exact("ALTER VIEW dbo.v AS ", &["SELECT", "WITH"]);

    assert_has("CREATE PROCEDURE dbo.p ", &["AS", "WITH"]);
    assert_has(
        "CREATE PROCEDURE dbo.p WITH ",
        &["RECOMPILE", "ENCRYPTION", "EXECUTE AS"],
    );
    assert_has("CREATE PROCEDURE dbo.p WITH EXECUTE ", &["AS"]);
    assert_has(
        "CREATE PROCEDURE dbo.p WITH EXECUTE AS ",
        &["CALLER", "SELF", "OWNER"],
    );
    assert_has(
        "CREATE PROCEDURE dbo.p AS ",
        &[
            "SELECT", "INSERT", "UPDATE", "DELETE", "SET", "DECLARE", "EXEC", "RETURN", "BEGIN",
        ],
    );
    let proc_types = labels("CREATE PROCEDURE dbo.p (@id ");
    assert!(
        proc_types.iter().any(|label| label == "INT"),
        "{proc_types:?}"
    );
    assert_has(
        "CREATE PROCEDURE dbo.p (@id INT ",
        &["OUTPUT", "OUT", "READONLY", "DEFAULT"],
    );
    assert_has("CREATE FUNCTION dbo.fn ", &["RETURNS"]);
    assert_has(
        "CREATE FUNCTION dbo.fn () RETURNS ",
        &["INT", "NVARCHAR", "TABLE", "UNIQUEIDENTIFIER"],
    );
    assert_has("CREATE FUNCTION dbo.fn () RETURNS INT ", &["WITH", "AS"]);
    assert_has("CREATE FUNCTION dbo.fn () RETURNS TABLE ", &["WITH", "AS"]);
    assert_exact(
        "CREATE FUNCTION dbo.fn () RETURNS TABLE AS ",
        &["RETURN"],
    );
    assert_has(
        "CREATE FUNCTION dbo.fn () RETURNS INT WITH ",
        &[
            "SCHEMABINDING",
            "ENCRYPTION",
            "RETURNS NULL ON NULL INPUT",
            "CALLED ON NULL INPUT",
            "EXECUTE AS",
        ],
    );

    // Trigger DML
    assert_has_suffix("CREATE TRIGGER tr ON ", "users");
    assert_has("CREATE TRIGGER tr ON ", &["DATABASE", "ALL"]);
    assert_has(
        "CREATE TRIGGER tr ON dbo.users ",
        &["FOR", "AFTER", "INSTEAD OF", "WITH", "NOT"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users AFTER ",
        &["INSERT", "UPDATE", "DELETE"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users AFTER INSERT ",
        &["AS", "NOT"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users AFTER INSERT AS ",
        &[
            "SELECT", "INSERT", "UPDATE", "DELETE", "SET", "DECLARE", "IF", "BEGIN",
        ],
    );
    assert_has("CREATE TRIGGER tr ON dbo.users INSTEAD ", &["OF"]);
    assert_has(
        "CREATE TRIGGER tr ON dbo.users WITH ",
        &["ENCRYPTION", "EXECUTE AS"],
    );
    assert_has("CREATE TRIGGER tr ON ALL ", &["SERVER"]);
    assert_has("CREATE TRIGGER tr ON DATABASE ", &["FOR", "AFTER"]);
    assert_has(
        "CREATE TRIGGER tr ON DATABASE AFTER ",
        &["LOGON", "CREATE_TABLE", "ALTER_TABLE", "DROP_TABLE"],
    );
}

#[test]
fn mssql_merge_follows_doc() {
    assert_has("MERGE ", &["INTO", "TOP"]);
    assert_has_suffix("MERGE ", "users");
    assert_has("MERGE INTO dbo.users ", &["USING", "WITH", "AS"]);
    assert_has_suffix("MERGE INTO dbo.users USING ", "orders");
    assert_has("MERGE INTO dbo.users USING dbo.orders ", &["ON", "AS"]);
    assert_has(
        "MERGE INTO dbo.users AS t USING dbo.orders AS s ON t.id = s.user_id WHEN ",
        &["MATCHED", "NOT"],
    );
    assert_has(
        "MERGE INTO dbo.users USING dbo.orders ON users.id = orders.user_id WHEN MATCHED ",
        &["AND", "THEN"],
    );
    assert_has(
        "MERGE INTO dbo.users USING dbo.orders ON users.id = orders.user_id WHEN NOT ",
        &["MATCHED"],
    );
    assert_has(
        "MERGE INTO dbo.users USING dbo.orders ON users.id = orders.user_id WHEN NOT MATCHED ",
        &["BY", "AND", "THEN"],
    );
    assert_has(
        "MERGE INTO dbo.users USING dbo.orders ON users.id = orders.user_id WHEN NOT MATCHED BY ",
        &["TARGET", "SOURCE"],
    );
    assert_has(
        "MERGE INTO dbo.users USING dbo.orders ON users.id = orders.user_id WHEN MATCHED THEN ",
        &["UPDATE", "DELETE"],
    );
    assert_has(
        "MERGE INTO dbo.users USING dbo.orders ON users.id = orders.user_id WHEN NOT MATCHED THEN ",
        &["INSERT"],
    );
    assert_has(
        "MERGE INTO dbo.users USING dbo.orders ON users.id = orders.user_id WHEN MATCHED THEN UPDATE ",
        &["SET"],
    );
    let merge_cols = labels(
        "MERGE INTO dbo.users USING dbo.orders ON users.id = orders.user_id WHEN MATCHED THEN UPDATE SET ",
    );
    assert!(
        merge_cols.iter().any(|label| label == "name"),
        "{merge_cols:?}"
    );
    assert_has(
        "MERGE INTO dbo.users USING dbo.orders ON users.id = orders.user_id WHEN NOT MATCHED THEN INSERT ",
        &["VALUES", "DEFAULT", "OUTPUT"],
    );
}

#[test]
fn mssql_set_transactions_and_grants() {
    assert_has(
        "SET ",
        &[
            "NOCOUNT",
            "XACT_ABORT",
            "ANSI_NULLS",
            "QUOTED_IDENTIFIER",
            "STATISTICS",
            "TRANSACTION",
            "IDENTITY_INSERT",
            "DATEFORMAT",
            "DATEFIRST",
            "LANGUAGE",
            "LOCK_TIMEOUT",
            "DEADLOCK_PRIORITY",
            "ROWCOUNT",
            "CONTEXT_INFO",
        ],
    );
    assert_exact("SET NOCOUNT ", &["ON", "OFF"]);
    assert_exact("SET XACT_ABORT ", &["ON", "OFF"]);
    assert_exact("SET QUOTED_IDENTIFIER ", &["ON", "OFF"]);
    assert_has("SET STATISTICS ", &["IO", "TIME", "XML", "PROFILE"]);
    assert_exact("SET STATISTICS IO ", &["ON", "OFF"]);
    assert_has(
        "SET DATEFORMAT ",
        &["mdy", "dmy", "ymd", "ydm", "myd", "dym"],
    );
    assert_has("SET DEADLOCK_PRIORITY ", &["LOW", "NORMAL", "HIGH"]);
    assert_has("SET LANGUAGE ", &["us_english", "British", "简体中文"]);
    assert_has_suffix("SET IDENTITY_INSERT ", "users");
    assert_exact("SET IDENTITY_INSERT dbo.users ", &["ON", "OFF"]);
    assert_has("SET TRANSACTION ", &["ISOLATION"]);
    assert_has("SET TRANSACTION ISOLATION ", &["LEVEL"]);
    assert_has(
        "SET TRANSACTION ISOLATION LEVEL ",
        &[
            "READ UNCOMMITTED",
            "READ COMMITTED",
            "REPEATABLE READ",
            "SNAPSHOT",
            "SERIALIZABLE",
        ],
    );
    assert_has(
        "SET TRANSACTION ISOLATION LEVEL READ ",
        &["COMMITTED", "UNCOMMITTED"],
    );
    assert_has("SET TRANSACTION ISOLATION LEVEL REPEATABLE ", &["READ"]);

    assert_has("BEGIN ", &["TRANSACTION", "TRAN", "DISTRIBUTED", "TRY"]);
    assert_has("COMMIT ", &["TRANSACTION", "TRAN", "WORK"]);
    assert_has("ROLLBACK ", &["TRANSACTION", "TRAN", "WORK"]);
    assert_has("SAVE ", &["TRANSACTION", "TRAN", "WORK"]);
    assert_has("BEGIN DISTRIBUTED ", &["TRANSACTION", "TRAN"]);

    assert_has(
        "GRANT ",
        &[
            "SELECT",
            "INSERT",
            "UPDATE",
            "DELETE",
            "EXECUTE",
            "CONTROL",
            "CREATE TABLE",
            "ALL",
        ],
    );
    assert_has("GRANT SELECT ", &["ON"]);
    assert_has(
        "GRANT SELECT ON ",
        &[
            "OBJECT", "SCHEMA", "DATABASE", "SERVER", "USER", "ROLE", "LOGIN",
        ],
    );
    assert_has("GRANT SELECT ON dbo.users ", &["TO", "FROM"]);
    assert_has("REVOKE ", &["SELECT", "INSERT", "UPDATE"]);
    assert_has("DENY ", &["SELECT", "INSERT", "UPDATE"]);
}

#[test]
fn mssql_dml_and_bulk_phases() {
    assert_has(
        "INSERT INTO dbo.users ",
        &[
            "VALUES", "SELECT", "DEFAULT", "OUTPUT", "WITH", "EXEC", "EXECUTE",
        ],
    );
    assert_has("INSERT INTO dbo.users DEFAULT ", &["VALUES"]);
    assert_has("UPDATE dbo.users ", &["SET", "WITH"]);
    assert_has("DELETE FROM dbo.users ", &["WHERE", "OUTPUT", "WITH"]);
    assert_has("SELECT * FROM dbo.users FOR ", &["XML", "JSON"]);
    assert_has(
        "SELECT * FROM dbo.users FOR XML ",
        &["RAW", "AUTO", "EXPLICIT", "PATH"],
    );
    assert_has("SELECT * FROM dbo.users FOR JSON ", &["AUTO", "PATH"]);
    assert_has(
        "SELECT * FROM dbo.users FOR XML RAW ",
        &["ROOT", "ELEMENTS", "BINARY BASE64", "TYPE", "XMLDATA"],
    );
    assert_has(
        "SELECT * FROM dbo.users FOR JSON PATH ",
        &["ROOT", "INCLUDE_NULL_VALUES", "WITHOUT_ARRAY_WRAPPER"],
    );

    assert_has_suffix("BULK INSERT ", "users");
    assert_has("BULK INSERT dbo.users ", &["FROM", "WITH"]);
    assert_empty("BULK INSERT dbo.users FROM ");
    let bulk_options = engine().complete("BULK INSERT dbo.users WITH (", 28);
    for expected in [
        "FIELDTERMINATOR",
        "ROWTERMINATOR",
        "FIRSTROW",
        "LASTROW",
        "MAXERRORS",
        "CODEPAGE",
        "FIELDQUOTE",
        "FORMAT",
        "DATAFILETYPE",
        "ERRORFILE",
        "BATCHSIZE",
        "ROWS_PER_BATCH",
        "ORDER",
        "CHECK_CONSTRAINTS",
        "FIRE_TRIGGERS",
        "KEEP_NULLS",
        "KEEPIDENTITY",
        "KEEPDEFAULTS",
        "TABLOCK",
    ] {
        assert!(
            bulk_options.iter().any(|item| item.label == expected),
            "bulk option missing {expected}"
        );
    }
    assert_has(
        "BULK INSERT dbo.users WITH (DATAFILETYPE = ",
        &["char", "native", "widechar", "widenative"],
    );
    assert_has(
        "BULK INSERT dbo.users WITH (CODEPAGE = ",
        &["RAW", "ACP", "OEM"],
    );

    assert_has("BACKUP ", &["DATABASE", "LOG"]);
    assert_has_suffix("BACKUP DATABASE ", "app");
    assert_has("BACKUP DATABASE app ", &["TO"]);
    assert_has("BACKUP DATABASE app TO ", &["DISK", "TAPE"]);
    assert_has(
        "BACKUP DATABASE app TO DISK = 'a.bak' WITH ",
        &[
            "INIT",
            "NOINIT",
            "FORMAT",
            "COPY_ONLY",
            "COMPRESSION",
            "CHECKSUM",
            "STATS",
        ],
    );
    assert_has("RESTORE ", &["DATABASE", "LOG"]);
    assert_has_suffix("RESTORE DATABASE ", "app");
    assert_has("RESTORE DATABASE app ", &["FROM"]);
    assert_has("RESTORE DATABASE app FROM ", &["DISK", "TAPE"]);
    assert_has(
        "RESTORE DATABASE app FROM DISK = 'a.bak' WITH ",
        &["NORECOVERY", "RECOVERY", "REPLACE", "MOVE", "FILE", "STATS"],
    );

    assert_has("TRUNCATE TABLE dbo.users ", &["WITH"]);
    assert_has("TRUNCATE ", &["TABLE"]);
    assert_has("TRUNCATE TABLE dbo.users WITH (", &["PARTITIONS"]);
}

#[test]
fn mssql_declare_and_other_ddl() {
    let types = labels("DECLARE @x ");
    assert!(types.iter().any(|label| label == "INT"), "{types:?}");
    assert_has(
        "DECLARE @cur CURSOR ",
        &[
            "LOCAL",
            "GLOBAL",
            "FORWARD_ONLY",
            "SCROLL",
            "STATIC",
            "KEYSET",
            "DYNAMIC",
            "FAST_FORWARD",
            "READ_ONLY",
            "FOR",
        ],
    );

    assert_has(
        "CREATE DATABASE app2 ",
        &["CONTAINMENT", "ON", "LOG", "COLLATE", "WITH"],
    );
    assert_has(
        "CREATE DATABASE app2 WITH ",
        &["DB_CHAINING", "TRUSTWORTHY", "CATALOG_COLLATION"],
    );
    assert_exact("CREATE DATABASE app2 CONTAINMENT = ", &["NONE", "PARTIAL"]);
    assert_has(
        "ALTER DATABASE app ",
        &["MODIFY", "COLLATE", "SET", "ADD", "REMOVE"],
    );
    assert_has(
        "ALTER DATABASE app SET ",
        &[
            "READ_ONLY",
            "READ_WRITE",
            "SINGLE_USER",
            "RESTRICTED_USER",
            "MULTI_USER",
            "RECOVERY",
            "PAGE_VERIFY",
        ],
    );
    assert_has(
        "ALTER DATABASE app SET RECOVERY ",
        &["FULL", "BULK_LOGGED", "SIMPLE"],
    );
    assert_has(
        "ALTER DATABASE app SET PAGE_VERIFY ",
        &["CHECKSUM", "TORN_PAGE_DETECTION", "NONE"],
    );

    assert_has(
        "CREATE SEQUENCE dbo.seq ",
        &[
            "AS",
            "START",
            "INCREMENT",
            "MINVALUE",
            "MAXVALUE",
            "CYCLE",
            "NO",
            "CACHE",
        ],
    );
    assert_has("CREATE SEQUENCE dbo.seq AS ", &["INT", "BIGINT"]);
    assert_has("CREATE SEQUENCE dbo.seq NO ", &["CYCLE", "CACHE"]);
    assert_has("CREATE SEQUENCE dbo.seq START ", &["WITH"]);
    assert_has("CREATE SEQUENCE dbo.seq INCREMENT ", &["BY"]);

    assert_has("CREATE SYNONYM dbo.s ", &["FOR"]);
    assert_has("CREATE TYPE dbo.udt ", &["FROM", "AS"]);
    assert_has("CREATE TYPE dbo.udt FROM ", &["INT", "NVARCHAR"]);
    assert_has("CREATE TYPE dbo.udt AS ", &["TABLE"]);
    assert_has("CREATE USER u1 ", &["FOR", "WITH"]);
    assert_has("CREATE USER u1 FOR ", &["LOGIN"]);
    assert_has("CREATE USER u1 WITH ", &["DEFAULT_SCHEMA"]);
    assert_has(
        "CREATE SCHEMA s1 ",
        &["AUTHORIZATION", "TABLE", "VIEW", "PROCEDURE", "GRANT"],
    );
    assert_has_suffix("CREATE STATISTICS st ON ", "users");
    let stats_cols = labels("CREATE STATISTICS st ON dbo.users (");
    assert!(
        stats_cols.iter().any(|label| label == "email"),
        "{stats_cols:?}"
    );
    assert_has(
        "CREATE STATISTICS st ON dbo.users (email) ",
        &["WHERE", "WITH"],
    );
    assert_has(
        "CREATE STATISTICS st ON dbo.users (email) WITH (",
        &[
            "FULLSCAN",
            "SAMPLE",
            "NORECOMPUTE",
            "INCREMENTAL",
            "RESAMPLE",
        ],
    );
}

#[test]
fn mssql_new_clauses_auto_open_on_input() {
    for sql in [
        "SELECT * FROM dbo.users WITH (",
        "SELECT * FROM dbo.users WITH (NOLOCK, ",
        "SELECT * FROM dbo.users OPTION (",
        "SELECT * FROM dbo.users OPTION (RECOMPILE, ",
        "CREATE INDEX ix ON dbo.users (",
        "CREATE INDEX ix ON dbo.users (name, ",
        "CREATE INDEX ix ON dbo.users (name) INCLUDE (",
        "CREATE INDEX ix ON dbo.users (name) WITH (",
        "CREATE INDEX ix ON dbo.users (name) WITH (ONLINE =",
        "CREATE INDEX ix ON dbo.users (name) WITH (ONLINE = ",
        "CREATE INDEX ix ON dbo.users (name) WITH (ONLINE = ON, ",
        "CREATE TABLE dbo.t (id INT) WITH (",
        "CREATE TABLE dbo.t (",
        "CREATE TABLE dbo.t (id ",
        "ALTER INDEX ix ON dbo.users REBUILD WITH (",
        "ALTER INDEX ix ON dbo.users REORGANIZE WITH (",
        "ALTER TABLE dbo.users SET (",
        "BULK INSERT dbo.users WITH (",
        "OPTION (USE HINT (",
    ] {
        let len = sql.len();
        let context = extract_completion_context(sql, len, Some(Dialect::MsSql));
        assert!(
            should_open_completion_on_input(sql, len, true, Some(&context), Some(Dialect::MsSql)),
            "auto open failed for {sql:?} (clause={})",
            context.clause
        );
    }
    // Non-trigger positions should not spam.
    for sql in [
        "CREATE INDEX ix ON dbo.users (name) WITH (ONLINE ",
        "SELECT 1",
        "SELECT * FROM dbo.users WHERE ",
    ] {
        let len = sql.len();
        let context = extract_completion_context(sql, len, Some(Dialect::MsSql));
        let _ =
            should_open_completion_on_input(sql, len, false, Some(&context), Some(Dialect::MsSql));
    }
}

#[test]
fn mssql_scripts_without_semicolons_and_go_batches_keep_context() {
    for sql in [
        "select 1\ncreate index ix on ",
        "use app\nGO\ncreate index ix on ",
        "SELECT 1;\ncreate index ix on ",
        "CREATE PROCEDURE dbo.p AS\nBEGIN\ncreate index ix on ",
    ] {
        let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
        assert_eq!(context.clause, "create-index-on", "{sql:?}");
        let items = labels(sql);
        assert!(
            items.iter().any(|label| label.ends_with("users")),
            "{sql:?}: {items:?}"
        );
        assert!(
            should_open_completion_on_input(
                sql,
                sql.len(),
                true,
                Some(&context),
                Some(Dialect::MsSql)
            ),
            "{sql:?}"
        );
    }

    // Multi-line single statements must not be split at continuation lines.
    let sql = "UPDATE dbo.users\nSET ";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert_eq!(context.clause, "set", "{sql:?}");
    assert!(context.tables.iter().any(|table| table.table == "users"));

    let sql = "USE app\nGO\nSELECT * FROM dbo.users WHERE ";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert_eq!(context.clause, "where", "{sql:?}");
    assert!(context.tables.iter().any(|table| table.table == "users"));
}

#[test]
fn mssql_table_fallback_survives_incomplete_sql_and_aliases() {
    let sql = "SELECT * FROM dbo.users WITH (NOLOCK) WHERE ";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert_eq!(context.clause, "where");
    assert!(
        context
            .tables
            .iter()
            .any(|table| table.table == "users" && table.alias.is_none()),
        "{:?}",
        context.tables
    );
    let cols = labels(sql);
    assert!(cols.iter().any(|label| label == "email"), "{cols:?}");

    let sql = "MERGE INTO dbo.users USING dbo.orders ON ";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert!(context.tables.iter().any(|table| table.table == "users"));
    assert!(
        context.tables.iter().any(|table| table.table == "orders"),
        "MERGE USING source missing: {:?}",
        context.tables
    );

    let sql = "SELECT * FROM dbo.users OPTION (RECOMPILE)";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert!(context.tables.iter().any(|table| table.table == "users"));
    assert!(
        context
            .tables
            .iter()
            .all(|table| table.alias.as_deref() != Some("OPTION")),
        "OPTION must not be treated as an alias: {:?}",
        context.tables
    );
}

#[test]
fn mssql_bracketed_identifiers_complete_index_columns() {
    for sql in [
        "create index ix on [dbo].[aaa_rename] (",
        "create index ix on dbo.[aaa_rename] (",
        "create index ix on [aaa_rename] (",
    ] {
        let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
        assert_eq!(context.clause, "mssql-create-index-columns", "{sql:?}");
        let items = labels(sql);
        assert!(
            items.iter().any(|label| label == "id"),
            "{sql:?}: {items:?}"
        );
        assert!(
            items.iter().any(|label| label == "name"),
            "{sql:?}: {items:?}"
        );
        assert!(
            items
                .iter()
                .all(|label| label != "ABS" && label != "INSERT"),
            "index columns must not mix keyword/function noise: {sql:?}: {items:?}"
        );
    }
    let partial = labels("create index ix on [dbo].[aaa_rename](id");
    assert!(partial.iter().any(|label| label == "id"), "{partial:?}");
    assert_has(
        "create index ix on [dbo].[aaa_rename](id ",
        &["ASC", "DESC"],
    );
    assert_has(
        "create index ix on [dbo].[aaa_rename](id) ",
        &["INCLUDE", "WHERE", "WITH", "ON"],
    );
    let include = labels("create index ix on [dbo].[aaa_rename](id) INCLUDE (");
    assert!(include.iter().any(|label| label == "name"), "{include:?}");
    assert!(include.iter().all(|label| label != "ABS"), "{include:?}");
    assert_has("alter table [dbo].[aaa_rename] ", &["ADD", "ALTER", "DROP"]);
    let context = extract_completion_context(
        "select * from [dbo].[aaa_rename] u where ",
        "select * from [dbo].[aaa_rename] u where ".len(),
        Some(Dialect::MsSql),
    );
    assert_eq!(context.tables[0].parts, vec!["dbo", "aaa_rename"]);
    assert_eq!(context.tables[0].schema.as_deref(), Some("dbo"));
    assert_eq!(context.tables[0].alias.as_deref(), Some("u"));
}

#[test]
fn mssql_where_columns_and_table_hint_index_complete() {
    // `WHERE` column completion works with bracketed table names, table hints
    // and typed prefixes.
    for sql in [
        "SELECT * FROM [dbo].[aaa_rename] WHERE ",
        "SELECT * FROM [dbo].[aaa_rename] WHERE addtime",
        "SELECT * FROM [dbo].[aaa_rename] WHERE add",
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK) WHERE addtime",
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index=IX_aaa_rename_addtime) WHERE addtime",
    ] {
        let ctx = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
        assert_eq!(ctx.clause, "where", "{sql:?}");
        assert!(
            should_open_completion_on_input(sql, sql.len(), true, Some(&ctx), Some(Dialect::MsSql)),
            "auto open failed for {sql:?}"
        );
        let items = labels(sql);
        assert!(
            items.iter().any(|label| label == "addtime"),
            "{sql:?}: {items:?}"
        );
    }
    // After a complete column + space the condition can continue.
    let sql = "SELECT * FROM [dbo].[aaa_rename] WHERE addtime ";
    let ctx = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert_eq!(ctx.clause, "where");
    assert!(should_open_completion_on_input(
        sql,
        sql.len(),
        true,
        Some(&ctx),
        Some(Dialect::MsSql)
    ));
    assert!(!labels(sql).is_empty());

    // Table hint INDEX / FORCESEEK suggest real index metadata.
    for sql in [
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index=",
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index= ",
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index(",
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index=IX_",
    ] {
        let ctx = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
        assert_eq!(ctx.clause, "mssql-table-hint-index", "{sql:?}");
        assert!(
            should_open_completion_on_input(sql, sql.len(), true, Some(&ctx), Some(Dialect::MsSql)),
            "auto open failed for {sql:?}"
        );
        let items = labels(sql);
        assert!(
            items.iter().any(|label| label == "IX_aaa_rename_addtime"),
            "{sql:?}: {items:?}"
        );
    }
    assert_exact("SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index=", &[
        "IX_aaa_rename_addtime",
        "PK_aaa_rename",
        "0",
    ]);

    // Typing a second hint after a comma keeps offering hint names.
    assert_has(
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index",
        &["INDEX"],
    );
    assert_has(
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK, ind",
        &["INDEX"],
    );
    assert_has(
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index ",
        &["=", "(", "IX_aaa_rename_addtime"],
    );
    // Space form inserts the `=` so accepting a suggestion stays valid T-SQL.
    let items = engine().complete(
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index ",
        "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index ".len(),
    );
    let index_item = items
        .iter()
        .find(|item| item.label == "IX_aaa_rename_addtime")
        .expect("index suggestion");
    assert_eq!(index_item.insert, "= IX_aaa_rename_addtime");
    // FORCESEEK nested column list completes table columns.
    assert_has(
        "SELECT * FROM [dbo].[aaa_rename] WITH (FORCESEEK (IX_aaa_rename_addtime (",
        &["addtime", "id", "name"],
    );
    // A completed hint can be followed by another hint after a comma.
    assert_has(
        "SELECT * FROM [dbo].[aaa_rename] WITH (NOLOCK, ",
        &["INDEX", "FORCESEEK", "HOLDLOCK"],
    );
}

fn assert_auto(sql: &str) {
    let ctx = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert!(
        should_open_completion_on_input(sql, sql.len(), true, Some(&ctx), Some(Dialect::MsSql)),
        "auto open failed for {sql:?} (clause={})",
        ctx.clause
    );
}

#[test]
fn mssql_query_clause_syntax_follows_prd() {
    // TOP list completion.
    for sql in [
        "SELECT TOP (",
        "SELECT TOP 10 ",
        "SELECT TOP (10) PERCENT ",
    ] {
        assert_auto(sql);
        assert_has(sql, &["ABS", "COUNT"]);
    }
    // ORDER BY / OFFSET / FETCH.
    assert_has(
        "SELECT * FROM users ORDER BY id ",
        &["ASC", "DESC", "OFFSET"],
    );
    assert_has(
        "SELECT * FROM users ORDER BY id ASC ",
        &["OFFSET"],
    );
    assert_has(
        "SELECT * FROM users ORDER BY id OFFSET 10 ",
        &["ROW", "ROWS"],
    );
    assert_has(
        "SELECT * FROM users ORDER BY id OFFSET 10 ROWS ",
        &["FETCH"],
    );
    assert_has(
        "SELECT * FROM users ORDER BY id OFFSET 10 ROWS FETCH ",
        &["FIRST", "NEXT"],
    );
    assert_has(
        "SELECT * FROM users ORDER BY id OFFSET 10 ROWS FETCH NEXT 5 ",
        &["ROW", "ROWS"],
    );
    assert_has(
        "SELECT * FROM users ORDER BY id OFFSET 10 ROWS FETCH NEXT 5 ROWS ",
        &["ONLY"],
    );
    assert_has(
        "SELECT * FROM users ORDER BY id OFFSET 10 ROWS FETCH NEXT 5 ROWS ONLY ",
        &["OPTION"],
    );
    // GROUP BY variants.
    for sql in [
        "SELECT * FROM users GROUP BY GROUPING SETS (",
        "SELECT * FROM users GROUP BY CUBE (",
        "SELECT * FROM users GROUP BY ROLLUP (",
    ] {
        assert_auto(sql);
        assert_has(sql, &["email", "id", "name"]);
    }
    assert_has(
        "SELECT * FROM users GROUP BY GROUPING ",
        &["SETS"],
    );
    assert_has(
        "SELECT * FROM users GROUP BY id WITH ",
        &["ROLLUP", "CUBE"],
    );
    // Set operators.
    assert_has(
        "SELECT * FROM users UNION ",
        &["ALL", "SELECT"],
    );
    assert_has(
        "SELECT * FROM users UNION ALL ",
        &["SELECT"],
    );
    for op in ["INTERSECT", "EXCEPT"] {
        assert_has(&format!("SELECT * FROM users {op} "), &["SELECT"]);
    }
    // FOR XML / FOR JSON / FOR SYSTEM_TIME.
    assert_has("SELECT * FROM users FOR XML RAW, ", &["ROOT", "ELEMENTS"]);
    assert_has(
        "SELECT * FROM users FOR JSON PATH, ",
        &["ROOT", "INCLUDE_NULL_VALUES", "WITHOUT_ARRAY_WRAPPER"],
    );
    assert_has(
        "SELECT * FROM users FOR SYSTEM_TIME ",
        &["AS OF", "FROM", "BETWEEN", "CONTAINED IN", "ALL"],
    );
    assert_has(
        "SELECT * FROM users FOR SYSTEM_TIME AS ",
        &["OF"],
    );
    assert_has(
        "SELECT * FROM users FOR SYSTEM_TIME CONTAINED ",
        &["IN"],
    );
    // PIVOT / UNPIVOT and derived VALUES columns.
    assert_auto("SELECT * FROM users PIVOT (");
    assert_has("SELECT * FROM users PIVOT (SUM(id) ", &["FOR"]);
    assert_has(
        "SELECT * FROM users PIVOT (SUM(id) FOR ",
        &["email", "id", "name"],
    );
    assert_has(
        "SELECT * FROM (VALUES (1,'a')) AS t(id,name) WHERE ",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM (SELECT id, name FROM users) AS d WHERE ",
        &["id", "name"],
    );
}

#[test]
fn mssql_join_keyword_and_on_completion() {
    assert_has(
        "SELECT * FROM users INNER ",
        &["JOIN", "LOOP", "HASH", "MERGE", "REMOTE"],
    );
    assert_auto("SELECT * FROM users INNER ");
    assert_has("SELECT * FROM users INNER J", &["JOIN"]);
    for sql in [
        "SELECT * FROM users INNER ",
        "SELECT * FROM users LEFT ",
        "SELECT * FROM users LEFT OUTER ",
        "SELECT * FROM users RIGHT ",
        "SELECT * FROM users FULL ",
        "SELECT * FROM users INNER LOOP ",
    ] {
        assert_has(sql, &["JOIN"]);
    }
    for sql in [
        "SELECT * FROM users LEFT ",
        "SELECT * FROM users RIGHT ",
        "SELECT * FROM users FULL ",
    ] {
        assert_has(sql, &["OUTER", "JOIN"]);
    }
    assert_has("SELECT * FROM users CROSS ", &["JOIN", "APPLY"]);
    assert_has("SELECT * FROM users OUTER ", &["APPLY"]);
    assert_has("SELECT * FROM users INNER LOOP ", &["JOIN"]);

    // After a joined table source, qualified joins request ON.
    for sql in [
        "SELECT * FROM users INNER JOIN orders ",
        "SELECT * FROM users LEFT OUTER JOIN orders o ",
        "SELECT * FROM users JOIN orders ",
        "SELECT * FROM users INNER JOIN orders WITH (NOLOCK) ",
        "SELECT * FROM users INNER JOIN orders o WITH (NOLOCK) ",
    ] {
        assert_eq!(clause(sql), "mssql-join-on", "{sql:?}");
        assert_auto(sql);
        assert_has(sql, &["ON"]);
    }
    assert_eq!(
        clause("SELECT * FROM users CROSS JOIN orders "),
        "mssql-after-join-source"
    );
    assert_has(
        "SELECT * FROM users CROSS JOIN orders ",
        &["INNER", "LEFT", "WHERE", "ORDER BY"],
    );
    assert_has("SELECT * FROM users INNER JOIN orders ON ", &["id", "user_id"]);
}

#[test]
fn mssql_dml_and_merge_syntax_follows_prd() {
    assert_auto("INSERT TOP (10) ");
    assert_has("INSERT TOP (10) ", &["INTO"]);
    assert_auto("INSERT INTO users (id) VALUES (");
    assert_has("INSERT INTO users (id) VALUES (", &["DEFAULT", "NULL"]);
    assert_auto("UPDATE TOP (10) ");
    assert_has("UPDATE TOP (10) ", &["dbo.users"]);
    for sql in [
        "UPDATE users SET ",
        "UPDATE users SET id = ",
        "UPDATE users SET id ",
        "UPDATE users SET id += ",
    ] {
        assert_auto(sql);
        assert_has(sql, &["email", "id", "name"]);
    }
    assert_auto("DELETE TOP (10) FROM ");
    assert_has("DELETE TOP (10) FROM ", &["dbo.users"]);

    let merge = "MERGE INTO users t USING orders s ON t.id = s.id ";
    assert_has(
        &format!("{merge}WHEN MATCHED THEN UPDATE SET "),
        &["email", "id", "name"],
    );
    let insert_columns = format!("{merge}WHEN NOT MATCHED THEN INSERT (");
    assert_eq!(clause(&insert_columns), "mssql-merge-insert-columns");
    assert_has(&insert_columns, &["email", "id", "name"]);
    assert_auto(&insert_columns);
    assert_auto(&format!("{merge}WHEN NOT MATCHED THEN INSERT (id) VALUES ("));
    assert_has(
        &format!("{merge}OUTPUT "),
        &["INSERTED.*", "DELETED.*", "$action"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED THEN INSERT DEFAULT ",
        &["VALUES"],
    );
    assert_has(
        "BULK INSERT dbo.users WITH (ORDER (",
        &["email", "id", "name"],
    );
}

#[test]
fn mssql_ddl_syntax_phases_follow_prd() {
    // Database filespec / collation / catalog collation.
    for sql in [
        "CREATE DATABASE db ON PRIMARY (",
        "CREATE DATABASE db LOG ON (",
        "ALTER DATABASE app MODIFY FILE (",
        "ALTER DATABASE app ADD LOG FILE (",
    ] {
        assert_has(sql, &["NAME", "FILENAME", "SIZE", "MAXSIZE", "FILEGROWTH"]);
    }
    assert_has(
        "CREATE DATABASE db COLLATE ",
        &["Chinese_PRC_CI_AS", "SQL_Latin1_General_CP1_CI_AS"],
    );
    assert_has(
        "ALTER DATABASE app COLLATE ",
        &["Chinese_PRC_CI_AS"],
    );
    assert_has(
        "CREATE DATABASE db WITH CATALOG_COLLATION = ",
        &["DATABASE_DEFAULT", "SQL_Latin1_General_CP1_CI_AS"],
    );

    // CREATE TABLE constraints and definitions.
    assert_has(
        "CREATE TABLE dbo.t (id INT, PRIMARY KEY (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, UNIQUE (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, CHECK (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, PERIOD FOR SYSTEM_TIME (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, INDEX ix (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, FOREIGN KEY (id) REFERENCES dbo.users (",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT REFERENCES dbo.users (",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, c AS ",
        &["id"],
    );
    assert_has(
        "CREATE TYPE dbo.t AS TABLE (id INT, PRIMARY KEY (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, UNIQUE (id) WITH (",
        &["ONLINE", "DATA_COMPRESSION", "MAXDOP"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) ON ",
        &["DEFAULT", "PRIMARY"],
    );

    // ALTER TABLE.
    assert_has(
        "ALTER TABLE dbo.users ALTER COLUMN ",
        &["email", "id", "name"],
    );
    assert_has(
        "ALTER TABLE dbo.users DROP COLUMN ",
        &["email", "id", "name"],
    );
    assert_has(
        "ALTER TABLE dbo.users DROP CONSTRAINT ",
        &["PK_users", "FK_users_orders"],
    );
    assert_has(
        "ALTER TABLE dbo.users DROP CONSTRAINT IF EXISTS ",
        &["PK_users", "FK_users_orders"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD CONSTRAINT fk FOREIGN KEY (id) REFERENCES dbo.users (",
        &["email", "id", "name"],
    );
    assert_has(
        "ALTER TABLE dbo.users SWITCH PARTITION 1 TO ",
        &["dbo.users"],
    );
    assert_has(
        "ALTER TABLE dbo.users ENABLE TRIGGER ",
        &["ALL", "trg_users_audit"],
    );
    assert_has(
        "ALTER TABLE dbo.users DISABLE TRIGGER ALL ON ",
        &["dbo.users"],
    );
    assert_has(
        "ALTER TABLE dbo.users ENABLE CHANGE_DATA_CAPTURE (",
        &["TRACK_COLUMNS_UPDATED"],
    );
    assert_has(
        "ALTER TABLE dbo.users REBUILD WITH (",
        &["ONLINE", "DATA_COMPRESSION", "MAXDOP"],
    );

    // CREATE INDEX / filtered index / storage / spatial / index names.
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WHERE ",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (email) ON ",
        &["DEFAULT", "PRIMARY"],
    );
    assert_has(
        "CREATE SPATIAL INDEX ix ON dbo.users (name) USING GEOMETRY_GRID WITH (",
        &["BOUNDING_BOX", "GRIDS", "CELLS_PER_OBJECT", "PADDING"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REBUILD WITH (ONLINE = ON, ",
        &["MAXDOP", "DATA_COMPRESSION", "DROP_EXISTING"],
    );
    assert_has(
        "ALTER INDEX ",
        &["ALL", "PK_users", "IX_users_email"],
    );
    assert_has(
        "DROP INDEX ",
        &["IF", "PK_users", "IX_users_email"],
    );

    // Views / routines / triggers.
    assert_has(
        "CREATE VIEW v AS SELECT * FROM users WITH CHECK ",
        &["OPTION"],
    );
    assert_has(
        "CREATE PROCEDURE dbo.p @id ",
        &["INT", "BIGINT", "NVARCHAR"],
    );
    assert_has(
        "CREATE PROCEDURE dbo.p @id INT ",
        &["OUTPUT", "READONLY", "VARYING", "DEFAULT", "WITH"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f (@id ",
        &["INT", "BIGINT", "NVARCHAR"],
    );
    assert_has(
        "CREATE TRIGGER dbo.tr ON DATABASE FOR ",
        &["LOGON", "CREATE_TABLE", "ALTER_TABLE"],
    );
    assert_has(
        "ENABLE TRIGGER ",
        &["ALL", "trg_users_audit"],
    );
    assert_has(
        "DISABLE TRIGGER dbo.trg_users_audit ON ",
        &["dbo.users"],
    );
    assert_has(
        "DROP TRIGGER ",
        &["IF", "trg_users_audit"],
    );
    assert_has(
        "DROP TRIGGER IF EXISTS ",
        &["trg_users_audit"],
    );

    // Other DDL objects.
    assert_has(
        "CREATE ROLE r1 ",
        &["AUTHORIZATION"],
    );
    assert_has(
        "CREATE LOGIN l1 ",
        &["WITH", "FROM"],
    );
    assert_has(
        "CREATE LOGIN l1 FROM ",
        &["WINDOWS"],
    );
    assert_has(
        "CREATE LOGIN l1 WITH PASSWORD = 'x', ",
        &["CHECK_POLICY", "DEFAULT_DATABASE", "DEFAULT_LANGUAGE"],
    );
    assert_has(
        "CREATE SEQUENCE dbo.s AS INT ",
        &["START", "INCREMENT", "MINVALUE", "MAXVALUE", "CYCLE", "CACHE"],
    );
    assert_has(
        "CREATE SYNONYM dbo.s FOR ",
        &["dbo.users"],
    );
    assert_has(
        "CREATE TYPE dbo.t FROM INT ",
        &["NULL", "NOT"],
    );
    assert_has(
        "CREATE PARTITION FUNCTION pf (",
        &["INT", "BIGINT", "DECIMAL"],
    );
    for (sql, expected) in [
        ("CREATE PARTITION FUNCTION pf (INT) AS ", &["RANGE"][..]),
        ("CREATE PARTITION FUNCTION pf (INT) AS RANGE ", &["LEFT", "RIGHT"]),
        ("CREATE PARTITION FUNCTION pf (INT) AS RANGE LEFT ", &["FOR"]),
        ("CREATE PARTITION FUNCTION pf (INT) AS RANGE LEFT FOR ", &["VALUES"]),
        ("CREATE PARTITION SCHEME ps AS PARTITION pf ", &["TO"]),
        ("CREATE PARTITION SCHEME ps AS PARTITION pf TO (", &["DEFAULT", "PRIMARY"]),
    ] {
        assert_has(sql, expected);
    }
    assert_has(
        "UPDATE STATISTICS dbo.users ",
        &["WITH", "ALL"],
    );
    assert_has(
        "UPDATE STATISTICS dbo.users (email) WITH ",
        &["FULLSCAN", "SAMPLE", "RESAMPLE"],
    );
    assert_has(
        "UPDATE STATISTICS dbo.users WITH (",
        &["FULLSCAN", "SAMPLE", "RESAMPLE"],
    );
    assert_has(
        "CREATE ASSEMBLY a ",
        &["FROM", "WITH"],
    );
    assert_has(
        "CREATE ASSEMBLY a WITH ",
        &["PERMISSION_SET"],
    );
}

#[test]
fn mssql_security_cursor_and_admin_syntax_follow_prd() {
    // GRANT / DENY / REVOKE securable classes and tails.
    assert_has(
        "GRANT SELECT ",
        &["ON", "TO"],
    );
    assert_has(
        "GRANT SELECT ON ",
        &["OBJECT", "SCHEMA", "DATABASE"],
    );
    assert_has(
        "GRANT SELECT ON OBJECT::",
        &["dbo.users", "dbo.orders", "dbo.sp_test"],
    );
    assert_has(
        "GRANT SELECT ON SCHEMA::",
        &["dbo"],
    );
    assert_has(
        "GRANT SELECT ON SCHEMA::dbo TO ",
        &["PUBLIC", "dbo"],
    );
    assert_has(
        "GRANT SELECT ON SCHEMA::dbo TO role1 ",
        &["WITH", "AS"],
    );
    assert_has(
        "GRANT SELECT ON SCHEMA::dbo TO role1 WITH ",
        &["GRANT OPTION"],
    );
    assert_has(
        "DENY SELECT ON OBJECT::dbo.users TO u1 ",
        &["CASCADE", "AS"],
    );
    assert_has(
        "GRANT SELECT TO ",
        &["PUBLIC", "dbo"],
    );

    // Transactions.
    assert_has("BEGIN ", &["TRANSACTION", "TRAN", "DISTRIBUTED", "TRY"]);
    assert_has("BEGIN TRANSACTION ", &["WITH"]);
    assert_has("BEGIN TRAN t WITH ", &["MARK"]);
    assert_has("COMMIT TRANSACTION WITH (", &["DELAYED_DURABILITY"]);
    assert_has(
        "COMMIT TRANSACTION WITH (DELAYED_DURABILITY = ",
        &["ON", "OFF"],
    );

    // SET options.
    assert_has("SET DATEFIRST ", &["1", "7"]);
    assert_has(
        "SET STATISTICS IO ",
        &["ON", "OFF"],
    );
    assert_has("SET IDENTITY_INSERT ", &["dbo.users"]);
    assert_has(
        "SET TRANSACTION ISOLATION LEVEL ",
        &["READ COMMITTED", "SNAPSHOT", "SERIALIZABLE"],
    );
    assert_has("SET @cur = CURSOR ", &["LOCAL", "FAST_FORWARD", "FOR"]);
    assert_has("SET @cur = CURSOR FOR ", &["SELECT"]);

    // DECLARE / cursors / control flow.
    assert_has("DECLARE @cur CURSOR ", &["LOCAL", "FAST_FORWARD", "FOR"]);
    assert_has("DECLARE @cur CURSOR FOR ", &["SELECT"]);
    assert_has("DECLARE @cur CURSOR LOCAL ", &["FAST_FORWARD", "FOR"]);
    assert_has("FETCH ", &["NEXT", "PRIOR", "FIRST", "LAST"]);
    assert_has("FETCH LAST ", &["FROM"]);
    assert_has("FETCH NEXT FROM @cur ", &["INTO"]);
    assert_has("ELSE ", &["SELECT", "INSERT", "SET"]);
    assert_has("BEGIN TRY ", &["SELECT", "INSERT", "SET"]);
    assert_has("BEGIN CATCH ", &["SELECT", "INSERT", "SET"]);
    assert_has("WAITFOR ", &["DELAY", "TIME"]);

    // EXEC.
    assert_has("EXEC ", &["dbo.sp_test"]);
    assert_empty("EXEC dbo.sp_test ");
    assert_has("EXEC dbo.sp_test WITH ", &["RECOMPILE", "RESULT SETS"]);
    assert_empty("EXEC sp_executesql ");

    // Backup / restore / admin.
    assert_has(
        "BACKUP DATABASE app TO DISK = 'x' ",
        &["WITH"],
    );
    assert_has(
        "BACKUP DATABASE app TO DISK = 'x', ",
        &["DISK", "TAPE"],
    );
    assert_has(
        "BACKUP DATABASE app TO DISK = 'x' WITH (",
        &["INIT", "NOINIT", "COPY_ONLY", "COMPRESSION"],
    );
    assert_has(
        "RESTORE DATABASE app FROM DISK = 'x' WITH (",
        &["NORECOVERY", "RECOVERY", "MOVE", "STOPAT"],
    );
    assert_has("SHUTDOWN ", &["WITH"]);
    assert_has("SHUTDOWN WITH ", &["NOWAIT"]);
    assert_has("RECONFIGURE ", &["WITH"]);
    assert_has("RECONFIGURE WITH ", &["OVERRIDE"]);
    assert_has("KILL 52 ", &["WITH"]);
    assert_has("KILL 52 WITH ", &["STATUSONLY"]);
    assert_has("DBCC ", &["CHECKDB", "CHECKTABLE", "CHECKALLOC"]);
    assert_has(
        "DBCC CHECKDB (app) WITH (",
        &["ALL_ERRORMSGS", "NO_INFOMSGS", "MAXDOP"],
    );
    assert_empty("DBCC CHECKDB (");
    assert_empty("CHECKPOINT ");
    assert_empty("RAISERROR (");
}

#[test]
fn mssql_go_and_trigger_pseudo_tables_complete() {
    // GO is a client batch separator and should be suggested as a keyword.
    assert_has("go", &["GO"]);
    assert_has("g", &["GO"]);
    assert_has("SELECT 1;\n", &["GO"]);
    assert_has("SELECT 1;\ngo", &["GO"]);
    assert_has("USE app\ng", &["GO"]);
    let go = engine()
        .complete("SELECT 1;\n", "SELECT 1;\n".len())
        .into_iter()
        .find(|item| item.label == "GO")
        .expect("GO candidate");
    assert!(go.detail.contains("批处理"), "{:?}", go.detail);

    // DML trigger bodies expose inserted/deleted pseudo tables in FROM/JOIN.
    for sql in [
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM ",
        "CREATE TRIGGER trg ON dbo.users AFTER UPDATE AS BEGIN SET NOCOUNT ON; SELECT * FROM ",
        "ALTER TRIGGER trg ON dbo.users AFTER DELETE AS SELECT * FROM ",
        "CREATE TRIGGER trg ON dbo.users WITH EXECUTE AS OWNER AFTER INSERT AS SELECT * FROM ",
        "CREATE OR ALTER TRIGGER [dbo].[trg] ON [dbo].[users] AFTER INSERT AS SELECT * FROM ",
    ] {
        assert_has(sql, &["inserted", "deleted"]);
    }
    assert_has(
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM ins",
        &["inserted"],
    );
    assert_has(
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM deleted JOIN ",
        &["inserted", "deleted"],
    );
    assert_has(
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM inserted, ",
        &["deleted"],
    );
    assert_has(
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT inserted.",
        &["id", "name", "email"],
    );

    // Columns through the pseudo tables and their aliases resolve to the
    // trigger target across semicolon-separated trigger statements.
    for sql in [
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM inserted WHERE ",
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS BEGIN SET NOCOUNT ON; SELECT * FROM inserted WHERE ",
        "CREATE TRIGGER trg ON dbo.users AFTER DELETE AS SELECT * FROM deleted WHERE deleted.",
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM inserted AS i WHERE i.",
        "CREATE TRIGGER trg ON dbo.users AFTER UPDATE AS SELECT * FROM inserted i WHERE i.",
    ] {
        assert_has(sql, &["id", "name", "email"]);
    }

    // Pseudo tables are only available inside DML trigger bodies.
    assert_absent(
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT 1;\nGO\nSELECT * FROM ",
        &["inserted", "deleted"],
    );
    assert_absent(
        "CREATE TRIGGER trg ON DATABASE FOR LOGON AS SELECT * FROM ",
        &["inserted", "deleted"],
    );
    assert_absent("SELECT * FROM ", &["inserted", "deleted"]);
}

#[test]
fn mssql_edge_positions_avoid_wrong_or_noisy_candidates() {
    // FROM table source completed: next is JOIN/WHERE/etc, not another table.
    assert_has(
        "SELECT * FROM users ",
        &["JOIN", "INNER", "LEFT", "WHERE", "GROUP BY", "ORDER BY"],
    );
    assert_has(
        "SELECT * FROM users u ",
        &["JOIN", "WHERE", "ORDER BY"],
    );
    assert_exact("SELECT * FROM users WITH ", &["("]);
    assert_empty("SELECT * FROM users TABLESAMPLE (");
    assert_empty("SELECT * FROM users FOR SYSTEM_TIME CONTAINED IN (");
    assert_empty("SELECT * FROM users PIVOT (SUM(id) FOR month IN (");

    // HAVING after GROUP BY is not swallowed by the GROUP BY tail.
    assert_eq!(clause("SELECT * FROM users GROUP BY id HAVING "), "having");
    assert_has(
        "SELECT * FROM users GROUP BY id HAVING ",
        &["email", "id", "name"],
    );
    // TOP WITH TIES.
    assert_has("SELECT TOP 10 WITH ", &["TIES"]);

    // OUTPUT pseudo-table columns.
    for sql in [
        "INSERT INTO users (id) OUTPUT INSERTED.",
        "INSERT INTO users (id) OUTPUT DELETED.",
        "UPDATE users OUTPUT INSERTED.",
        "DELETE FROM users OUTPUT DELETED.",
        "MERGE INTO users t USING orders s ON t.id = s.id OUTPUT INSERTED.",
    ] {
        assert_has(sql, &["email", "id", "name"]);
    }
    assert_has(
        "INSERT INTO users (id) OUTPUT INSERTED.id, ",
        &["INSERTED.*", "DELETED.*", "$action"],
    );
    assert_has("INSERT INTO users EXEC ", &["dbo.sp_test"]);
    assert_has("DELETE TOP (10) ", &["dbo.users"]);
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id WHEN MATCHED AND ",
        &["email", "id", "name"],
    );

    // Database filespec / table column / FK / ALTER TABLE phases.
    assert_has("CREATE DATABASE db ON PRIMARY ", &["("]);
    assert_has("CREATE DATABASE db LOG ON ", &["("]);
    assert_has("CREATE TABLE dbo.t (id INT PRIMARY KEY ", &["CLUSTERED", "NONCLUSTERED"]);
    assert_has("CREATE TABLE dbo.t (id INT UNIQUE ", &["CLUSTERED", "NONCLUSTERED"]);
    assert_has(
        "CREATE TABLE dbo.t (id INT COLLATE ",
        &["Chinese_PRC_CI_AS"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT MASKED WITH (",
        &["FUNCTION"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT ENCRYPTED WITH (",
        &["COLUMN_ENCRYPTION_KEY", "ENCRYPTION_TYPE", "ALGORITHM"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, PRIMARY KEY CLUSTERED (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, UNIQUE CLUSTERED (",
        &["id"],
    );
    for sql in [
        "CREATE TABLE dbo.t (id INT, FOREIGN KEY (id) REFERENCES dbo.users (id) ON DELETE ",
        "CREATE TABLE dbo.t (id INT, FOREIGN KEY (id) REFERENCES dbo.users (id) ON UPDATE ",
    ] {
        assert_has(sql, &["NO ACTION", "CASCADE", "SET NULL", "SET DEFAULT"]);
    }
    assert_has(
        "CREATE TABLE dbo.t (id INT, DEFAULT 1 FOR ",
        &["id"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD PRIMARY KEY CLUSTERED (",
        &["email", "id", "name"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD CONSTRAINT pk PRIMARY KEY CLUSTERED (",
        &["email", "id", "name"],
    );
    assert_has("ALTER TABLE dbo.users SWITCH PARTITION 1 ", &["TO"]);
    assert_has(
        "ALTER TABLE dbo.users SWITCH PARTITION 1 TO orders ",
        &["PARTITION", "WITH"],
    );
    assert_has("ALTER TABLE dbo.users REBUILD PARTITION = ALL ", &["WITH"]);
    assert_empty("ALTER TABLE dbo.users ENABLE CHANGE_TRACKING ");
    assert_has(
        "ALTER INDEX ix ON dbo.users ENABLE (",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE SPATIAL INDEX ix ON dbo.users (name) USING GEOMETRY_GRID WITH (GRIDS = ",
        &["LEVEL_1", "AUTO_GRID"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f (@id INT) RETURNS TABLE AS ",
        &["RETURN"],
    );
    assert_has(
        "DENY SELECT ON SCHEMA::dbo TO u1 CASCADE ",
        &["AS"],
    );
    assert_empty("BEGIN DISTRIBUTED TRAN t ");
    assert_has("DBCC CHECKDB (app) ", &["WITH"]);
    assert_has(
        "BULK INSERT dbo.users WITH (ORDER (id ",
        &["ASC", "DESC"],
    );
}

#[test]
fn tsql_parser_extracts_tables_ctes_and_derived_columns() {
    let tokens = dbcraft_sql::lex_tsql("SELECT [a b], [c]]d] FROM [dbo].[aa]");
    assert!(
        tokens.iter().any(
            |token| token.kind == dbcraft_sql::TsqlTokenKind::QuotedIdentifier
                && token.text == "a b"
        ),
        "{tokens:?}"
    );
    assert!(
        tokens.iter().any(
            |token| token.kind == dbcraft_sql::TsqlTokenKind::QuotedIdentifier
                && token.text == "c]d"
        ),
        "{tokens:?}"
    );

    let analysis = dbcraft_sql::analyze_tsql_statement(
        "SELECT * FROM [dbo].[aaa_rename] u WITH (NOLOCK) JOIN [dbo].[orders] AS o ON u.id = o.user_id",
    );
    assert_eq!(analysis.tables.len(), 2, "{analysis:?}");
    assert_eq!(analysis.tables[0].parts, vec!["dbo", "aaa_rename"]);
    assert_eq!(analysis.tables[0].alias.as_deref(), Some("u"));
    assert_eq!(analysis.tables[1].parts, vec!["dbo", "orders"]);
    assert_eq!(analysis.tables[1].alias.as_deref(), Some("o"));

    let analysis = dbcraft_sql::analyze_tsql_statement(
        "MERGE INTO [dbo].[users] AS t USING [dbo].[orders] s ON t.id = s.user_id WHEN MATCHED THEN UPDATE SET t.name = 'x'",
    );
    assert!(
        analysis
            .tables
            .iter()
            .any(|table| table.table == "users" && table.alias.as_deref() == Some("t")),
        "{analysis:?}"
    );
    assert!(
        analysis
            .tables
            .iter()
            .any(|table| table.table == "orders" && table.alias.as_deref() == Some("s")),
        "{analysis:?}"
    );

    let analysis = dbcraft_sql::analyze_tsql_statement(
        "CREATE INDEX ix ON [dbo].[aaa_rename] (id) WITH (ONLINE = ON)",
    );
    assert_eq!(analysis.tables.len(), 1, "{analysis:?}");
    assert_eq!(analysis.tables[0].parts, vec!["dbo", "aaa_rename"]);

    let analysis =
        dbcraft_sql::analyze_tsql_statement("SELECT * FROM [dbo].[users] OPTION (RECOMPILE)");
    assert!(
        analysis
            .tables
            .iter()
            .all(|table| table.alias.as_deref() != Some("OPTION")),
        "{analysis:?}"
    );

    let virtual_tables = dbcraft_sql::extract_virtual_tables(
        "WITH x(id, name) AS (SELECT id, name FROM [dbo].[aaa_rename]) SELECT * FROM x",
        Some(Dialect::MsSql),
    );
    assert_eq!(virtual_tables[0].name, "x");
    assert_eq!(virtual_tables[0].columns, vec!["id", "name"]);

    let virtual_tables = dbcraft_sql::extract_virtual_tables(
        "SELECT u.x FROM (SELECT id AS x, name FROM dbo.t) u",
        Some(Dialect::MsSql),
    );
    assert_eq!(virtual_tables[0].name, "u");
    assert_eq!(virtual_tables[0].columns, vec!["x", "name"]);
}
