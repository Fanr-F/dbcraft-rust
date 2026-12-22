use dbcraft_sql::{
    Catalog, ColumnInfo, CompletionEngine, Dialect, IndexInfo, RoutineInfo, RoutineKind, TableInfo,
    extract_completion_context, should_open_completion_on_input,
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

fn assert_clause(sql: &str, expected: &str) {
    assert_eq!(clause(sql), expected, "{sql:?} clause");
}

#[test]
fn tc01_states_query_from_join_and_paren_contexts() {
    for (sql, expected) in [
        ("SELECT * FROM users INNER JOIN orders ON ", "on"),
        ("SELECT * FROM users ", "mssql-from-after-source"),
        ("WITH cte AS (SELECT * FROM users) SELECT * FROM ", "from"),
        ("SELECT * FROM users OPTION (", "query-hint"),
        ("SELECT * FROM users WITH (NOLOCK, ", "table-hint"),
        (
            "SELECT * FROM users WITH (INDEX (",
            "mssql-table-hint-index",
        ),
        ("SELECT * FROM users FOR XML PATH ", "mssql-for-xml-options"),
        ("SELECT * INTO ", "mssql-table-name"),
    ] {
        assert_clause(sql, expected);
    }

    assert_has(
        "SELECT * FROM users INNER JOIN orders ON ",
        &["id", "user_id"],
    );
    assert_has("SELECT * FROM users OPTION (", &["RECOMPILE"]);
    assert_has(
        "SELECT * FROM users WITH (NOLOCK, ",
        &["NOLOCK", "HOLDLOCK", "UPDLOCK"],
    );
    assert_has(
        "SELECT * FROM users WITH (INDEX (",
        &["IX_users_email", "PK_users"],
    );
    assert_has(
        "SELECT * FROM users FOR XML PATH ",
        &["ROOT", "ELEMENTS", "BINARY BASE64"],
    );
    assert_has("SELECT * INTO ", &["dbo.users", "dbo.orders"]);
}

#[test]
fn tc02_states_table_definition_parentheses() {
    assert_clause("CREATE TABLE dbo.t (", "mssql-table-def-start");
    assert_clause(
        "CREATE TABLE dbo.t (user_id INT REFERENCES dbo.users (",
        "mssql-referenced-columns",
    );
    assert_clause(
        "CREATE TABLE dbo.t (user_id INT, FOREIGN KEY (user_id) REFERENCES dbo.users (",
        "mssql-referenced-columns",
    );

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
        ],
    );
    assert_has("CREATE TABLE dbo.t (id ", &["INT", "NVARCHAR", "DECIMAL"]);
    assert_has(
        "CREATE TABLE dbo.t (id INT ",
        &[
            "NOT",
            "NULL",
            "DEFAULT",
            "PRIMARY",
            "REFERENCES",
            "IDENTITY",
            "COLLATE",
        ],
    );
    assert_has(
        "CREATE TABLE dbo.t (user_id INT REFERENCES dbo.users (",
        &["id", "name", "email"],
    );
    assert_has(
        "CREATE TABLE dbo.t (user_id INT, FOREIGN KEY (user_id) REFERENCES dbo.users (",
        &["id", "name", "email"],
    );
}

#[test]
fn tc03_ddl_create_alter_drop_routines_and_indexes() {
    for (sql, expected) in [
        ("CREATE VIEW dbo.v AS ", "create-view-as"),
        ("CREATE PROCEDURE dbo.p (@id ", "mssql-data-type"),
        ("CREATE PROCEDURE dbo.p AS ", "mssql-statement-start"),
        (
            "CREATE FUNCTION dbo.fn () RETURNS ",
            "mssql-function-returns",
        ),
        (
            "CREATE TRIGGER trg ON dbo.users AFTER ",
            "mssql-trigger-events",
        ),
        (
            "CREATE INDEX ix_users_name ON dbo.users (",
            "mssql-create-index-columns",
        ),
        (
            "CREATE INDEX ix ON dbo.users (name) WITH (",
            "mssql-index-option",
        ),
        ("ALTER TABLE dbo.users ADD ", "mssql-alter-table-add"),
        ("ALTER TABLE dbo.users ADD COLUMN age ", "mssql-data-type"),
        ("ALTER TABLE dbo.users SET (", "mssql-table-set-option"),
        ("DROP INDEX ", "mssql-drop-index-name"),
        ("DROP TABLE ", "drop-table-name"),
        ("TRUNCATE TABLE ", "drop-table-name"),
        ("CREATE DATABASE db ON PRIMARY (", "mssql-filespec-option"),
        ("CREATE STATISTICS ", "mssql-statistics-name"),
    ] {
        assert_clause(sql, expected);
    }

    assert_has("CREATE VIEW dbo.v AS ", &["SELECT", "WITH"]);
    assert_has("CREATE PROCEDURE dbo.p (@id ", &["INT", "NVARCHAR"]);
    assert_has(
        "CREATE PROCEDURE dbo.p AS ",
        &["SELECT", "INSERT", "DECLARE", "EXEC"],
    );
    assert_has(
        "CREATE FUNCTION dbo.fn () RETURNS ",
        &["INT", "NVARCHAR", "TABLE"],
    );
    assert_has(
        "CREATE TRIGGER trg ON dbo.users AFTER ",
        &["INSERT", "UPDATE", "DELETE"],
    );
    assert_has(
        "CREATE INDEX ix_users_name ON dbo.users (",
        &["name", "email"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (name) WITH (",
        &["ONLINE", "DATA_COMPRESSION", "MAXDOP"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD ",
        &["COLUMN", "CONSTRAINT", "PRIMARY", "FOREIGN"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD COLUMN age ",
        &["INT", "NVARCHAR"],
    );
    assert_has(
        "ALTER TABLE dbo.users SET (",
        &["LOCK_ESCALATION", "SYSTEM_VERSIONING", "DATA_COMPRESSION"],
    );
    assert_has("DROP INDEX ", &["IF"]);
    assert_has("TRUNCATE TABLE dbo.users ", &["WITH"]);
    assert_has(
        "CREATE DATABASE db ON PRIMARY (",
        &["NAME", "FILENAME", "SIZE"],
    );
}

#[test]
fn tc04_dml_insert_update_delete_merge_and_bulk() {
    for (sql, expected) in [
        ("INSERT INTO dbo.users ", "mssql-insert-after-target"),
        ("INSERT INTO dbo.users (", "mssql-insert-columns"),
        ("INSERT INTO dbo.users (id) VALUES (", "values"),
        ("UPDATE dbo.users ", "mssql-update-after-target"),
        ("UPDATE dbo.users SET ", "set"),
        ("DELETE FROM dbo.users ", "mssql-delete-after-target"),
        ("DELETE FROM dbo.users WHERE ", "where"),
        (
            "MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED THEN INSERT (",
            "mssql-merge-insert-columns",
        ),
        (
            "MERGE INTO users t USING orders s ON t.id = s.id OUTPUT ",
            "mssql-output",
        ),
        ("BULK INSERT dbo.users ", "mssql-bulk-after-table"),
        ("BULK INSERT dbo.users WITH (", "mssql-bulk-option"),
        (
            "BULK INSERT dbo.users WITH (ORDER (",
            "mssql-constraint-columns",
        ),
    ] {
        assert_clause(sql, expected);
    }

    assert_has(
        "INSERT INTO dbo.users ",
        &["VALUES", "SELECT", "DEFAULT", "OUTPUT", "WITH"],
    );
    assert_has("INSERT INTO dbo.users (", &["id", "name", "email"]);
    assert_has("INSERT INTO dbo.users (id) VALUES (", &["DEFAULT", "NULL"]);
    assert_has("UPDATE dbo.users ", &["SET", "WITH"]);
    assert_has("UPDATE dbo.users SET ", &["email", "id", "name"]);
    assert_has("DELETE FROM dbo.users ", &["WHERE", "OUTPUT", "WITH"]);
    assert_has("DELETE FROM dbo.users WHERE ", &["id", "name", "email"]);

    let merge = "MERGE INTO users t USING orders s ON t.id = s.id ";
    assert_has(
        &format!("{merge}WHEN MATCHED THEN UPDATE SET "),
        &["email", "id", "name"],
    );
    assert_has(
        &format!("{merge}WHEN NOT MATCHED THEN INSERT ("),
        &["email", "id", "name"],
    );
    assert_has(
        &format!("{merge}OUTPUT "),
        &["INSERTED.*", "DELETED.*", "$action"],
    );
    assert_has(
        "INSERT INTO dbo.users (id) OUTPUT ",
        &["INSERTED.*", "DELETED.*", "$action"],
    );
    assert_has("BULK INSERT dbo.users ", &["FROM", "WITH"]);
    assert_has(
        "BULK INSERT dbo.users WITH (",
        &["FIELDTERMINATOR", "ROWTERMINATOR", "FIRSTROW", "ORDER"],
    );
    assert_has(
        "BULK INSERT dbo.users WITH (ORDER (",
        &["email", "id", "name"],
    );
}

#[test]
fn tc05_admin_set_transactions_grants_and_other_statements() {
    for (sql, expected) in [
        ("SET ", "mssql-set-option"),
        ("SET NOCOUNT ", "mssql-set-on-off-value"),
        ("SET TRANSACTION ISOLATION LEVEL ", "mssql-set-isolation"),
        ("BEGIN ", "mssql-begin-keywords"),
        ("BEGIN TRANSACTION ", "mssql-begin-transaction-tail"),
        ("COMMIT TRANSACTION WITH (", "mssql-commit-option"),
        ("GRANT ", "mssql-grant-privileges"),
        ("GRANT SELECT ON ", "mssql-grant-on"),
        ("GRANT SELECT ON OBJECT::", "mssql-grant-object"),
        ("GRANT SELECT ON SCHEMA::dbo TO ", "mssql-grant-principal"),
        ("REVOKE ", "mssql-grant-privileges"),
        ("BACKUP DATABASE app TO DISK = 'x' ", "mssql-backup-tail"),
        ("DBCC CHECKDB WITH ", "dbcc-with"),
        ("EXEC ", "exec"),
        ("DECLARE @x ", "mssql-declare-type"),
        ("DECLARE @cur CURSOR ", "mssql-declare-cursor-options"),
        ("FETCH ", "mssql-cursor-fetch-mode"),
        ("WAITFOR ", "mssql-waitfor-modes"),
        ("ELSE ", "mssql-statement-start"),
    ] {
        assert_clause(sql, expected);
    }

    assert_has("SET ", &["NOCOUNT", "XACT_ABORT", "ANSI_NULLS"]);
    assert_has("SET NOCOUNT ", &["ON", "OFF"]);
    assert_has(
        "SET TRANSACTION ISOLATION LEVEL ",
        &["READ COMMITTED", "SNAPSHOT", "SERIALIZABLE"],
    );
    assert_has("BEGIN ", &["TRANSACTION", "TRAN", "DISTRIBUTED", "TRY"]);
    assert_has("BEGIN TRANSACTION ", &["WITH"]);
    assert_has("COMMIT TRANSACTION WITH (", &["DELAYED_DURABILITY"]);
    assert_has(
        "GRANT ",
        &["SELECT", "INSERT", "UPDATE", "DELETE", "EXECUTE"],
    );
    assert_has(
        "GRANT SELECT ON OBJECT::",
        &["dbo.users", "dbo.orders", "dbo.sp_test"],
    );
    assert_has("GRANT SELECT ON SCHEMA::dbo TO ", &["PUBLIC", "dbo"]);
    assert_has("BACKUP DATABASE app TO DISK = 'x' ", &["WITH"]);
    assert_has("DBCC CHECKDB WITH ", &["NO_INFOMSGS"]);
    assert_has("EXEC ", &["dbo.sp_test"]);
    assert_has("DECLARE @x ", &["INT", "NVARCHAR"]);
    assert_has("DECLARE @cur CURSOR ", &["LOCAL", "FAST_FORWARD", "FOR"]);
    assert_has("FETCH ", &["NEXT", "PRIOR", "FIRST", "LAST"]);
    assert_has("WAITFOR ", &["DELAY", "TIME"]);
    assert_has("ELSE ", &["SELECT", "INSERT", "SET"]);
}

#[test]
fn tc06_cross_module_helpers_extractors_and_trigger_contexts() {
    // `BEGIN TRY` re-enters the top-level dispatcher from the admin module.
    assert_clause("BEGIN TRY SELECT * FROM ", "from");
    assert_clause("BEGIN TRY SELECT * FROM users WHERE ", "where");
    assert_has("BEGIN TRY SELECT * FROM ", &["dbo.users", "dbo.orders"]);
    assert_has(
        "BEGIN TRY SELECT * FROM users WHERE ",
        &["id", "name", "email"],
    );

    // Trigger target / pseudo table extractors.
    for sql in [
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM ",
        "ALTER TRIGGER trg ON dbo.users AFTER DELETE AS SELECT * FROM ",
    ] {
        assert_has(sql, &["inserted", "deleted"]);
    }
    assert_has(
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT inserted.",
        &["id", "name", "email"],
    );
    assert_has(
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM inserted WHERE ",
        &["id", "name", "email"],
    );

    // Parenthesized hint / index auto-open helpers.
    for sql in [
        "SELECT * FROM dbo.users WITH (INDEX (",
        "SELECT * FROM dbo.users WITH (NOLOCK, ",
        "CREATE INDEX ix ON dbo.users (",
        "INSERT INTO dbo.users (id) VALUES (",
    ] {
        let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
        assert!(
            should_open_completion_on_input(
                sql,
                sql.len(),
                true,
                Some(&context),
                Some(Dialect::MsSql)
            ),
            "auto open failed for {sql:?}"
        );
    }

    // Target table extractors used by index / statistics clauses.
    assert_clause(
        "UPDATE STATISTICS dbo.users ",
        "mssql-update-statistics-target",
    );
    assert_has("UPDATE STATISTICS dbo.users ", &["WITH", "ALL"]);
    assert_has(
        "UPDATE STATISTICS dbo.users (",
        &["IX_users_email", "PK_users"],
    );
    assert_has("DROP INDEX ix_users_email ON dbo.users WITH (", &["ONLINE"]);
    assert_has(
        "CREATE INDEX ix_users_name ON dbo.users (",
        &["name", "email"],
    );
}
