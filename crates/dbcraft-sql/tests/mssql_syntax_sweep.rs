use dbcraft_sql::{
    Catalog, ColumnInfo, CompletionEngine, Dialect, IndexInfo, RoutineInfo, RoutineKind, TableInfo,
    TriggerInfo, extract_completion_context,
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

fn audit_mode() -> bool {
    std::env::var_os("SQL_AUDIT_LOG").is_some()
}

fn audit_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn audit_record(kind: &str, dialect: &str, sql: &str, expected: &str, passed: bool, detail: &str) {
    let Ok(path) = std::env::var("SQL_AUDIT_LOG") else {
        return;
    };
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap();
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write;
        let test_name = std::thread::current()
            .name()
            .unwrap_or("")
            .to_string();
        let _ = writeln!(
            file,
            "{{\"test\":\"{}\",\"kind\":\"{}\",\"dialect\":\"{}\",\"sql\":\"{}\",\"expected\":\"{}\",\"passed\":{},\"detail\":\"{}\"}}",
            audit_escape(&test_name),
            audit_escape(kind),
            audit_escape(dialect),
            audit_escape(sql),
            audit_escape(expected),
            passed,
            audit_escape(detail)
        );
    }
}

fn assert_clause(sql: &str, expected: &str) {
    let actual = clause(sql);
    let passed = actual == expected;
    audit_record(
        "clause",
        "MsSql",
        sql,
        expected,
        passed,
        &format!("actual={actual}"),
    );
    if !passed && !audit_mode() {
        panic!("{sql:?}: clause {actual:?}, expected {expected:?}");
    }
}

fn assert_has(sql: &str, expected: &[&str]) {
    let items = labels(sql);
    let missing: Vec<&str> = expected
        .iter()
        .copied()
        .filter(|label| !items.iter().any(|item| item == label))
        .collect();
    let passed = missing.is_empty();
    let detail = if passed {
        format!("n={}", items.len())
    } else {
        format!(
            "missing={missing:?} actual={:?}",
            items.iter().take(15).collect::<Vec<_>>()
        )
    };
    audit_record(
        "has",
        "MsSql",
        sql,
        &expected.join(" | "),
        passed,
        &detail,
    );
    if !passed && !audit_mode() {
        let label = missing[0];
        panic!("{sql:?} missing {label}: {items:?}");
    }
}

fn assert_absent(sql: &str, absent: &[&str]) {
    let items = labels(sql);
    let present: Vec<&str> = absent
        .iter()
        .copied()
        .filter(|label| items.iter().any(|item| item == label))
        .collect();
    let passed = present.is_empty();
    let detail = if passed {
        format!("n={}", items.len())
    } else {
        format!(
            "present={present:?} actual={:?}",
            items.iter().take(15).collect::<Vec<_>>()
        )
    };
    audit_record(
        "absent",
        "MsSql",
        sql,
        &absent.join(" | "),
        passed,
        &detail,
    );
    if !passed && !audit_mode() {
        let label = present[0];
        panic!("{sql:?} should not include {label}: {items:?}");
    }
}

fn assert_empty(sql: &str) {
    let items = labels(sql);
    let passed = items.is_empty();
    let detail = format!(
        "n={} actual={:?}",
        items.len(),
        items.iter().take(15).collect::<Vec<_>>()
    );
    audit_record("empty", "MsSql", sql, "empty", passed, &detail);
    if !passed && !audit_mode() {
        panic!("{sql:?} should be empty: {items:?}");
    }
}

fn assert_not_empty(sql: &str) {
    let items = labels(sql);
    let passed = !items.is_empty();
    let detail = format!(
        "n={} actual={:?}",
        items.len(),
        items.iter().take(15).collect::<Vec<_>>()
    );
    audit_record("not_empty", "MsSql", sql, "not empty", passed, &detail);
    if !passed && !audit_mode() {
        panic!("{sql:?} should not be empty: {items:?}");
    }
}

#[test]
fn mssql_query_sweep_follows_syntax_doc() {
    assert_has(
        "SELECT 1; SELECT * FROM dbo.users WHERE ",
        &["id", "name", "email"],
    );
    assert_has(
        "USE app; SELECT * FROM users WHERE ",
        &["id", "name", "email"],
    );
    assert_has(
        "SELECT DISTINCT TOP (10) ",
        &["ABS", "AVG", "COUNT"],
    );
    assert_has(
        "SELECT * INTO #tmp FROM ",
        &["dbo.users", "dbo.orders"],
    );
    assert_has(
        "SELECT * FROM dbo.users ORDER BY id OFFSET 0 ROWS FETCH FIRST 10 ROWS ONLY ",
        &["OPTION"],
    );
    assert_empty("SELECT * FROM dbo.users ORDER BY id OFFSET ");
    assert_has(
        "SELECT * FROM dbo.users FOR XML AUTO, ",
        &["ROOT", "ELEMENTS", "XSINIL", "TYPE"],
    );
    assert_has(
        "SELECT * FROM dbo.users FOR XML PATH ('row') ",
        &["ROOT", "ELEMENTS", "XSINIL", "TYPE"],
    );
    assert_has(
        "SELECT * FROM dbo.users FOR JSON AUTO, ",
        &["ROOT", "INCLUDE_NULL_VALUES", "WITHOUT_ARRAY_WRAPPER"],
    );
    assert_has(
        "SELECT * FROM dbo.users GROUP BY GROUPING SETS (id, ",
        &["email", "name"],
    );
    assert_has(
        "SELECT * FROM dbo.users HAVING ",
        &["email", "id", "COUNT"],
    );
    assert_has(
        "SELECT * FROM dbo.users AS u JOIN dbo.orders AS o ON ",
        &["id", "email", "amount", "user_id"],
    );
    assert_has(
        "SELECT * FROM dbo.users CROSS APPLY ",
        &["dbo.orders", "dbo.v_users"],
    );
    assert_has(
        "SELECT * FROM dbo.users OUTER APPLY ",
        &["dbo.orders", "dbo.v_users"],
    );
    assert_has(
        "SELECT * FROM (VALUES (1, 'a')) AS t (id, name) WHERE t.",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM dbo.users u JOIN dbo.orders o WITH (NOLOCK) ON ",
        &["id", "email", "amount", "user_id"],
    );
    assert_has(
        "SELECT * FROM dbo.users FULL OUTER JOIN orders ON ",
        &["id", "email", "amount"],
    );
    assert_has(
        "SELECT * FROM dbo.users LEFT OUTER JOIN orders o ON u.id = o.user_id WHERE ",
        &["email", "id", "amount"],
    );
    assert_has(
        "SELECT * FROM dbo.users INNER JOIN ",
        &["dbo.orders", "dbo.users"],
    );
    assert_has(
        "SELECT * FROM dbo.users WHERE id = (SELECT ",
        &["email", "id"],
    );
    assert_has(
        "SELECT * FROM dbo.users WHERE id IN (SELECT ",
        &["email", "id"],
    );
    assert_has(
        "SELECT * FROM dbo.users WHERE id = 1 AND EXISTS (SELECT 1 FROM dbo.orders WHERE ",
        &["amount", "user_id"],
    );
    assert_has(
        "SELECT u.* FROM dbo.users u WHERE u.",
        &["email", "id", "name"],
    );
    assert_has(
        "SELECT * FROM (SELECT id FROM dbo.users) x WHERE x.",
        &["id"],
    );
    assert_has(
        "WITH cte AS (SELECT id, name FROM dbo.users) SELECT * FROM cte WHERE cte.",
        &["id", "name"],
    );
    assert_has(
        "WITH cte AS (SELECT id FROM dbo.users) SELECT * FROM cte c WHERE c.",
        &["id"],
    );
    assert_has("SELECT * FROM #tmp WHERE ", &["ABS"]);
    assert_absent("SELECT * FROM #tmp WHERE ", &["email"]);
    assert_has("SELECT * FROM @t WHERE ", &["ABS"]);
    assert_absent("SELECT * FROM @t WHERE ", &["email"]);
    assert_has(
        "SELECT * FROM dbo.users UNION SELECT * FROM dbo.orders WHERE ",
        &["amount", "user_id"],
    );
}

#[test]
fn mssql_dml_sweep_follows_syntax_doc() {
    assert_has(
        "INSERT INTO dbo.users (id, name) VALUES (1, 'a'), (",
        &["DEFAULT", "NULL"],
    );
    assert_has(
        "INSERT INTO dbo.users (id) SELECT id FROM ",
        &["dbo.orders", "dbo.v_users"],
    );
    assert_has(
        "UPDATE TOP (10) dbo.users SET ",
        &["email", "id", "name"],
    );
    assert_has(
        "UPDATE u SET u.name = 'x' FROM dbo.users u JOIN ",
        &["dbo.orders", "dbo.users"],
    );
    assert_has(
        "UPDATE dbo.users SET name += 'x' ",
        &["WHERE", "FROM"],
    );
    assert_has(
        "UPDATE dbo.users SET name = 'x' WHERE ",
        &["email", "id", "name"],
    );
    assert_has(
        "UPDATE dbo.users SET name = 'x' OUTPUT INSERTED.",
        &["email", "id", "name"],
    );
    assert_has(
        "DELETE TOP (10) FROM dbo.users WHERE ",
        &["email", "id", "name"],
    );
    assert_has(
        "DELETE u FROM dbo.users u JOIN dbo.orders o ON ",
        &["email", "id", "amount", "user_id"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED BY SOURCE THEN ",
        &["UPDATE", "DELETE"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED THEN INSERT (name) ",
        &["VALUES", "DEFAULT", "OUTPUT"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED BY SOURCE AND ",
        &["email", "id", "name"],
    );
    assert_empty("TRUNCATE TABLE dbo.users WITH (PARTITIONS (");
}

#[test]
fn mssql_ddl_sweep_follows_syntax_doc() {
    assert_has(
        "CREATE DATABASE db ON (",
        &["NAME", "FILENAME", "SIZE", "MAXSIZE", "FILEGROWTH"],
    );
    assert_has(
        "CREATE DATABASE db ON PRIMARY (NAME = 'x', ",
        &["FILENAME", "SIZE", "MAXSIZE", "FILEGROWTH"],
    );
    assert_has(
        "ALTER DATABASE app ADD FILE (",
        &["NAME", "FILENAME", "SIZE"],
    );
    assert_empty("ALTER DATABASE app MODIFY NAME = ");
    assert_has("DROP DATABASE IF EXISTS ", &["app"]);
    assert_has(
        "CREATE TABLE #tmp (",
        &["CONSTRAINT", "PRIMARY", "UNIQUE", "FOREIGN", "CHECK"],
    );
    assert_has(
        "DECLARE @t TABLE (",
        &["PRIMARY", "UNIQUE", "CHECK", "DEFAULT"],
    );
    assert_has(
        "DECLARE @t AS TABLE (",
        &["PRIMARY", "UNIQUE", "CHECK"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, c AS id + 1 PERSISTED ",
        &["NOT", "PRIMARY", "CHECK"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT CONSTRAINT pk PRIMARY KEY CLUSTERED (id) WITH (",
        &["ONLINE", "MAXDOP", "DATA_COMPRESSION", "FILLFACTOR"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) TEXTIMAGE_ON ",
        &["DEFAULT", "PRIMARY"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON, ",
        &["DATA_COMPRESSION", "LOCK_ESCALATION", "XML_COMPRESSION"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (XML_COMPRESSION = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (DATA_COMPRESSION = PAGE ON ",
        &["PARTITIONS"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, PERIOD FOR SYSTEM_TIME (id, ",
        &["id"],
    );

    // ALTER TABLE
    assert_has(
        "ALTER TABLE dbo.users WITH NOCHECK ADD ",
        &["COLUMN", "CONSTRAINT", "PRIMARY", "FOREIGN"],
    );
    assert_has(
        "ALTER TABLE dbo.users NOCHECK CONSTRAINT ",
        &["ALL", "PK_users", "FK_users_orders"],
    );
    assert_has("ALTER TABLE dbo.users DROP CONSTRAINT IF ", &["EXISTS"]);
    assert_has(
        "ALTER TABLE dbo.users SET (SYSTEM_VERSIONING = ON (",
        &["HISTORY_TABLE", "DATA_CONSISTENCY_CHECK", "HISTORY_RETENTION_PERIOD"],
    );
    assert_has(
        "ALTER TABLE dbo.users SET (SYSTEM_VERSIONING = ON (HISTORY_TABLE = ",
        &["dbo.users", "dbo.orders"],
    );
    assert_has(
        "ALTER TABLE dbo.users SET (DATA_COMPRESSION = ",
        &["NONE", "ROW", "PAGE"],
    );
    assert_has(
        "ALTER TABLE dbo.users ALTER COLUMN name NVARCHAR(100) COLLATE ",
        &["Chinese_PRC_CI_AS", "DATABASE_DEFAULT"],
    );

    // CREATE / ALTER / DROP INDEX
    assert_has(
        "CREATE UNIQUE CLUSTERED INDEX ix ON dbo.users (id) ",
        &["INCLUDE", "WHERE", "WITH", "ON"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id DESC, name ASC, ",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) INCLUDE (name, ",
        &["email", "id"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WHERE id > 0 AND ",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (FILLFACTOR = 80, ",
        &["ONLINE", "MAXDOP", "DATA_COMPRESSION"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (MAXDOP = 4) ON ",
        &["DEFAULT", "PRIMARY"],
    );
    assert_has(
        "CREATE NONCLUSTERED COLUMNSTORE INDEX ncci ON dbo.users (",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE CLUSTERED COLUMNSTORE INDEX cci ON dbo.users ORDER (",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE CLUSTERED COLUMNSTORE INDEX cci ON dbo.users ORDER (id ASC) ",
        &["WITH", "ON"],
    );
    assert_has(
        "ALTER INDEX ALL ON dbo.users REBUILD WITH (",
        &["ONLINE", "MAXDOP", "DATA_COMPRESSION"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REORGANIZE ",
        &["PARTITION", "WITH"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users SET (ALLOW_ROW_LOCKS = ",
        &["ON", "OFF"],
    );
    assert_has(
        "DROP INDEX IF EXISTS ix ON ",
        &["dbo.users", "dbo.orders"],
    );

    // Views
    assert_has(
        "CREATE OR ALTER VIEW dbo.v AS SELECT * FROM ",
        &["dbo.users", "dbo.orders"],
    );
    assert_has(
        "CREATE VIEW dbo.v WITH SCHEMABINDING, ",
        &["ENCRYPTION", "VIEW_METADATA"],
    );
    assert_has(
        "CREATE VIEW dbo.v AS SELECT * FROM dbo.users WHERE id = 1 WITH ",
        &["CHECK"],
    );
}

#[test]
fn mssql_routines_security_admin_sweep_follows_syntax_doc() {
    // Routines and triggers
    assert_has(
        "CREATE PROCEDURE dbo.p AS BEGIN SELECT * FROM dbo.users WHERE ",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE PROCEDURE dbo.p AS BEGIN UPDATE dbo.users SET ",
        &["email", "id", "name"],
    );
    assert_has(
        "ALTER PROCEDURE dbo.p AS ",
        &["SELECT", "UPDATE", "BEGIN"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f (@a INT = 0) RETURNS ",
        &["INT", "NVARCHAR", "TABLE"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f () RETURNS @t TABLE (",
        &["PRIMARY", "UNIQUE", "CHECK"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users AFTER INSERT, UPDATE ",
        &["AS", "NOT"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users AFTER INSERT NOT FOR ",
        &["REPLICATION"],
    );
    assert_has(
        "CREATE TRIGGER tr ON ALL SERVER FOR ",
        &["LOGON", "CREATE_TABLE", "ALTER_TABLE"],
    );
    assert_has(
        "CREATE LOGIN l WITH ",
        &["PASSWORD", "DEFAULT_DATABASE", "CHECK_POLICY"],
    );
    assert_has(
        "CREATE SYNONYM dbo.syn FOR dbo.",
        &["users", "orders", "v_users"],
    );
    assert_has(
        "CREATE TYPE dbo.udt AS TABLE (id INT, ",
        &["PRIMARY", "UNIQUE", "CHECK"],
    );
    assert_has(
        "CREATE PARTITION SCHEME ps AS PARTITION pf TO (PRIMARY, ",
        &["DEFAULT", "PRIMARY"],
    );

    // Security
    assert_has("GRANT SELECT, INSERT ", &["ON", "TO"]);
    assert_has("REVOKE GRANT OPTION FOR ", &["ON", "FROM"]);
    assert_has(
        "REVOKE SELECT ON OBJECT::dbo.users FROM ",
        &["PUBLIC", "dbo"],
    );
    assert_has("DENY SELECT ON DATABASE::app TO ", &["PUBLIC", "dbo"]);
    assert_has(
        "GRANT EXECUTE ON OBJECT::dbo.sp_test TO ",
        &["PUBLIC", "dbo"],
    );

    // SET / transactions
    for sql in [
        "SET ANSI_NULLS ",
        "SET ANSI_PADDING ",
        "SET ANSI_WARNINGS ",
        "SET ARITHABORT ",
        "SET CONCAT_NULL_YIELDS_NULL ",
        "SET NUMERIC_ROUNDABORT ",
        "SET FMTONLY ",
        "SET SHOWPLAN_ALL ",
        "SET IMPLICIT_TRANSACTIONS ",
        "SET STATISTICS XML ",
    ] {
        assert_has(sql, &["ON", "OFF"]);
    }
    assert_empty("SET LOCK_TIMEOUT ");
    assert_empty("SET ROWCOUNT ");
    assert_empty("SET CONTEXT_INFO ");
    assert_has("BEGIN TRAN t ", &["WITH"]);
    assert_empty("BEGIN TRAN t WITH MARK ");
    assert_empty("SET TRANSACTION ISOLATION LEVEL SNAPSHOT ");
    assert_has(
        "DECLARE cur CURSOR FOR SELECT * FROM dbo.users WHERE ",
        &["email", "id", "name"],
    );
    assert_has(
        "SET @cur = CURSOR FOR SELECT * FROM dbo.users WHERE ",
        &["email", "id", "name"],
    );
    assert_empty("OPEN ");
    assert_empty("CLOSE ");
    assert_empty("DEALLOCATE ");

    // Hints / admin / EXEC
    assert_has(
        "SELECT * FROM dbo.users WITH (INDEX(0), ",
        &["NOLOCK", "HOLDLOCK", "UPDLOCK"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (MAXRECURSION 0, ",
        &["RECOMPILE", "MAXDOP", "USE HINT"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (FAST 10, ",
        &["RECOMPILE", "MAXDOP"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (USE HINT ('x'), ",
        &["RECOMPILE", "FORCE ORDER"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (FORCE ORDER, ",
        &["RECOMPILE", "MAXDOP"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (PARAMETERIZATION SIMPLE, ",
        &["RECOMPILE", "MAXDOP"],
    );
    assert_has(
        "MERGE INTO dbo.users WITH (HOLDLOCK) USING ",
        &["dbo.orders", "dbo.users"],
    );
    assert_has("DBCC FREEPROCCACHE ", &["WITH"]);
    assert_empty("DBCC CHECKIDENT (");
    assert_has(
        "BACKUP LOG app TO DISK = 'x' WITH (",
        &["INIT", "COPY_ONLY", "COMPRESSION", "NORECOVERY"],
    );
    assert_has(
        "RESTORE LOG app FROM DISK = 'x' WITH (",
        &["NORECOVERY", "RECOVERY", "STOPAT"],
    );
    assert_empty("SHUTDOWN WITH NOWAIT ");
    assert_has("EXECUTE ", &["dbo.sp_test"]);
    assert_empty("EXEC dbo.sp_test @id ");
}

/// 已知缺口：按 MSSQL_SYNTAX.md 应当给出的补全。修复后移除 `#[ignore]`。
#[test]
fn mssql_known_syntax_gaps() {
    // G01/G02: FOR XML / FOR JSON 子句结束后不应回落到 FROM 表源。
    assert_absent(
        "SELECT * FROM dbo.users FOR XML PATH ('row'), ROOT ('root'), ELEMENTS XSINIL ",
        &["dbo.orders"],
    );
    assert_absent(
        "SELECT * FROM dbo.users FOR JSON PATH, WITHOUT_ARRAY_WRAPPER ",
        &["dbo.orders"],
    );

    // G03: GROUP BY ... WITH ROLLUP 之后应可继续 HAVING / ORDER BY。
    assert_has(
        "SELECT * FROM dbo.users GROUP BY id WITH ROLLUP ",
        &["HAVING", "ORDER BY"],
    );

    // G04: TOP ... WITH TIES 后应进入 SELECT 列表（列/表达式）。
    assert_has(
        "SELECT TOP (10) WITH TIES ",
        &["email", "id", "name"],
    );

    // G05: CASE WHEN 条件应补全列名。
    assert_has("SELECT CASE WHEN ", &["email", "id", "name"]);

    // G06: INSERT TOP (n) INTO tbl ( 应补全列名。
    assert_has(
        "INSERT TOP (10) INTO dbo.users (",
        &["id", "name", "email"],
    );

    // G07: INSERT ... OUTPUT ... 列表结束后应可接 VALUES / SELECT。
    assert_has(
        "INSERT INTO dbo.users (id) OUTPUT INSERTED.id, DELETED.id ",
        &["VALUES", "SELECT"],
    );

    // G08/G09: DML 目标表带表提示后应继续识别 SET / WHERE。
    assert_has(
        "UPDATE dbo.users WITH (UPDLOCK) SET ",
        &["email", "id", "name"],
    );
    assert_has(
        "DELETE FROM dbo.users WITH (ROWLOCK) WHERE ",
        &["email", "id", "name"],
    );

    // G10/G11: MERGE 分支 / OUTPUT 列表结束后继续解析。
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id WHEN MATCHED THEN DELETE ",
        &["WHEN", "OUTPUT"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id OUTPUT $action, ",
        &["INSERTED.*", "DELETED.*"],
    );

    // G12: ALTER TABLE ... ADD PERIOD FOR SYSTEM_TIME。
    assert_has(
        "ALTER TABLE dbo.users ADD PERIOD FOR ",
        &["SYSTEM_TIME"],
    );

    // G13: ALTER COLUMN ... MASKED WITH (FUNCTION = ...)。
    assert_has(
        "ALTER TABLE dbo.users ALTER COLUMN name NVARCHAR(100) MASKED WITH (",
        &["FUNCTION"],
    );

    // G14: 多个 DECLARE 变量后续变量应补全数据类型。
    assert_has(
        "DECLARE @a INT = 1, @b ",
        &["INT", "NVARCHAR"],
    );

    // G15: CREATE ASSEMBLY ... WITH (...) 不应套用表提示。
    assert_has(
        "CREATE ASSEMBLY a FROM 'x' WITH (",
        &["PERMISSION_SET"],
    );
    assert_absent(
        "CREATE ASSEMBLY a FROM 'x' WITH (",
        &["NOLOCK"],
    );

    // G16: 分区函数 VALUES 列表不应回到语句起始关键字。
    assert_absent(
        "CREATE PARTITION FUNCTION pf (INT) AS RANGE RIGHT FOR VALUES (1, ",
        &["SELECT", "INSERT", "UPDATE", "DELETE"],
    );

    // G17: BEGIN CATCH 内语句的 WHERE 应补全列名。
    assert_has(
        "BEGIN CATCH SELECT * FROM dbo.users WHERE ",
        &["email", "id", "name"],
    );
    assert_clause("BEGIN CATCH SELECT * FROM dbo.users WHERE ", "where");

    // G18: DDL 对象的 IF EXISTS。
    for sql in [
        "DROP PROCEDURE IF ",
        "DROP TYPE IF ",
        "DROP SYNONYM IF ",
        "DROP SEQUENCE IF ",
        "DROP SCHEMA IF ",
        "DROP USER IF ",
        "DROP ROLE IF ",
        "DROP LOGIN IF ",
    ] {
        assert_has(sql, &["EXISTS"]);
    }
}

#[test]
fn mssql_audit_supported_features_follow_syntax_doc() {
    // 4.1 INSERT / INSERT ... EXEC / OUTPUT ... VALUES
    assert_has("INSERT INTO dbo.users (", &["id", "name", "email"]);
    assert_has("INSERT INTO dbo.users (id, ", &["name", "email"]);
    assert_has(
        "INSERT INTO dbo.users (id) OUTPUT ",
        &["INSERTED.*", "DELETED.*", "$action"],
    );
    assert_has(
        "INSERT INTO dbo.users (id) EXEC ",
        &["dbo.sp_test"],
    );
    assert_has(
        "INSERT INTO dbo.users (id) OUTPUT INSERTED.id INTO @t (id) VALUES (",
        &["DEFAULT", "NULL"],
    );

    // 4.4 MERGE 各分支
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED BY TARGET THEN ",
        &["INSERT"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id WHEN NOT MATCHED THEN INSERT DEFAULT ",
        &["VALUES"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id OUTPUT ",
        &["INSERTED.*", "DELETED.*", "$action"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id OPTION (",
        &["RECOMPILE", "MAXDOP"],
    );

    // 5.2 / 5.3 列定义、时态表、约束与 CDC
    assert_has(
        "CREATE TABLE dbo.t (id INT IDENTITY ",
        &["(", "NOT FOR REPLICATION", "PRIMARY", "DEFAULT"],
    );
    assert_has("CREATE TABLE dbo.t (id INT IDENTITY(1,1) NOT ", &["NULL"]);
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (REMOTE_DATA_ARCHIVE = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (DATA_CONSISTENCY_CHECK = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (HISTORY_RETENTION_PERIOD = ",
        &["INFINITE", "DAY", "MONTH", "YEAR"],
    );
    assert_has(
        "ALTER TABLE dbo.users DROP PERIOD FOR ",
        &["SYSTEM_TIME"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD PERIOD FOR SYSTEM_TIME (",
        &["id", "name", "email"],
    );
    assert_has(
        "ALTER TABLE dbo.users CHECK CONSTRAINT ",
        &["ALL", "PK_users", "FK_users_orders"],
    );
    assert_has(
        "ALTER TABLE dbo.users SET (LOCK_ESCALATION = ",
        &["AUTO", "TABLE", "DISABLE"],
    );
    assert_has(
        "ALTER TABLE dbo.users ENABLE CHANGE_DATA_CAPTURE (",
        &["TRACK_COLUMNS_UPDATED"],
    );
    assert_has(
        "ALTER TABLE dbo.users REBUILD PARTITION = ALL WITH (",
        &["ONLINE", "MAXDOP", "DATA_COMPRESSION"],
    );

    // 5.4 索引选项值域与 XML 索引
    for sql in [
        "CREATE INDEX ix ON dbo.users (id) WITH (PAD_INDEX = ",
        "CREATE INDEX ix ON dbo.users (id) WITH (IGNORE_DUP_KEY = ",
        "CREATE INDEX ix ON dbo.users (id) WITH (SORT_IN_TEMPDB = ",
        "CREATE INDEX ix ON dbo.users (id) WITH (ALLOW_ROW_LOCKS = ",
    ] {
        assert_has(sql, &["ON", "OFF"]);
    }
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (DATA_COMPRESSION = ",
        &["NONE", "ROW", "PAGE", "COLUMNSTORE", "COLUMNSTORE_ARCHIVE"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REBUILD PARTITION = ",
        &["ALL"],
    );
    assert_has("ALTER INDEX ix ON dbo.users ENABLE ", &["("]);
    assert_has(
        "CREATE XML INDEX xix ON dbo.users (name) USING XML INDEX IX_users_email FOR ",
        &["VALUE", "PATH", "PROPERTY"],
    );

    // 5.6 / 5.7 例程、触发器等
    assert_has("CREATE PROCEDURE dbo.p FOR ", &["REPLICATION"]);
    assert_has(
        "CREATE PROCEDURE dbo.p @a INT, @b ",
        &["INT", "NVARCHAR"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f () RETURNS INT WITH ",
        &["SCHEMABINDING", "ENCRYPTION", "EXECUTE AS"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f () RETURNS TABLE AS RETURN (",
        &["SELECT", "WITH"],
    );
    assert_absent(
        "CREATE FUNCTION dbo.f () RETURNS TABLE AS RETURN (",
        &["dbo.orders"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users INSTEAD OF ",
        &["INSERT", "UPDATE", "DELETE"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users INSTEAD OF INSERT ",
        &["AS", "NOT"],
    );
    assert_has(
        "CREATE TRIGGER tr ON DATABASE WITH ",
        &["ENCRYPTION", "EXECUTE AS"],
    );
    assert_has(
        "ALTER TRIGGER tr ON dbo.users AFTER INSERT AS ",
        &["SELECT", "UPDATE", "BEGIN"],
    );

    // 5.8 其它 DDL
    assert_has(
        "CREATE USER u1 WITH DEFAULT_SCHEMA = ",
        &["dbo", "INFORMATION_SCHEMA", "sys"],
    );
    assert_has("CREATE ROLE r1 WITH ", &["AUTHORIZATION"]);
    assert_has(
        "CREATE SEQUENCE dbo.seq INCREMENT BY 1 ",
        &["AS", "START", "CYCLE", "CACHE"],
    );
    assert_has(
        "CREATE SEQUENCE dbo.seq MINVALUE 1 ",
        &["START", "INCREMENT", "MAXVALUE", "CYCLE"],
    );
    assert_has("CREATE TYPE dbo.udt FROM INT ", &["NULL", "NOT"]);
    assert_has(
        "CREATE STATISTICS st ON dbo.users (email) ",
        &["WHERE", "WITH"],
    );
    assert_has("UPDATE STATISTICS dbo.users ", &["WITH", "ALL"]);

    // 6.1 / 6.2 提示续接
    assert_has(
        "SELECT * FROM dbo.users OPTION (HASH GROUP, ",
        &["RECOMPILE", "MAXDOP", "USE HINT"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (MERGE UNION, ",
        &["RECOMPILE", "MAXDOP"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (ORDER GROUP, ",
        &["RECOMPILE", "MAXDOP"],
    );

    // 7 / 8 SET、变量与控制流
    assert_has("SET SHOWPLAN_TEXT ", &["ON", "OFF"]);
    assert_has("SET SHOWPLAN_XML ", &["ON", "OFF"]);
    assert_has("SET STATISTICS PROFILE ", &["ON", "OFF"]);
    assert_has("SET STATISTICS TIME ", &["ON", "OFF"]);
    assert_has("SET DATEFIRST ", &["1", "7"]);
    assert_has(
        "DECLARE @t TABLE (id INT PRIMARY KEY, ",
        &["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "INDEX"],
    );
    assert_has(
        "DECLARE @cur CURSOR LOCAL FAST_FORWARD FOR SELECT * FROM dbo.users WHERE ",
        &["id", "name", "email"],
    );
    assert_has("BEGIN TRY ", &["SELECT", "INSERT", "SET"]);
    assert_has("BEGIN CATCH ", &["SELECT", "INSERT", "SET"]);

    // 9 管理、备份恢复、权限
    assert_has(
        "BULK INSERT dbo.users FROM 'x' WITH (CHECK_CONSTRAINTS, ",
        &["FIELDTERMINATOR", "ORDER", "TABLOCK"],
    );
    assert_has(
        "BULK INSERT dbo.users FROM 'x' WITH (ORDER (id ASC, ",
        &["id", "name", "email"],
    );
    assert_has(
        "BACKUP DATABASE app TO DISK = 'x' WITH INIT, ",
        &["COMPRESSION", "CHECKSUM", "STATS"],
    );
    assert_has(
        "RESTORE DATABASE app FROM DISK = 'x' WITH FILE = 1, ",
        &["NORECOVERY", "RECOVERY", "MOVE", "STOPAT"],
    );
    assert_has("GRANT SELECT ON DATABASE::", &["app"]);
    assert_has(
        "GRANT SELECT ON OBJECT::",
        &["dbo.users", "dbo.orders", "dbo.sp_test"],
    );
    assert_has(
        "REVOKE SELECT ON SCHEMA::dbo FROM role1 CASCADE ",
        &["AS"],
    );
    assert_has(
        "DENY SELECT ON SCHEMA::dbo TO role1 ",
        &["CASCADE", "AS"],
    );
    assert_has(
        "GRANT CONTROL ON DATABASE::app TO u1 ",
        &["WITH", "AS"],
    );
    assert_has("DBCC USEROPTIONS ", &["WITH"]);
    assert_has("KILL 52 ", &["WITH"]);
    assert_has("SHUTDOWN ", &["WITH"]);
    assert_has("RECONFIGURE ", &["WITH"]);
    assert_has(
        "CREATE OR ALTER VIEW dbo.v ",
        &["AS", "WITH"],
    );
    assert_has(
        "CREATE OR ALTER PROCEDURE dbo.p ",
        &["AS", "WITH"],
    );
    assert_has(
        "CREATE OR ALTER TRIGGER tr ON dbo.users ",
        &["FOR", "AFTER", "INSTEAD OF", "WITH"],
    );
    assert_has(
        "CREATE OR ALTER FUNCTION dbo.f () RETURNS ",
        &["INT", "NVARCHAR", "TABLE"],
    );
}

/// 审计新增缺口：按 MSSQL_SYNTAX.md 应当给出的补全。修复后移除 `#[ignore]`。
#[test]
fn mssql_audit_known_gaps() {
    // 2022 WINDOW 子句。
    assert_has(
        "SELECT * FROM dbo.users WINDOW w AS (",
        &["PARTITION BY", "ORDER BY"],
    );
    assert_has(
        "SELECT * FROM dbo.users WINDOW w AS (PARTITION BY ",
        &["id", "email", "name"],
    );

    // UNPIVOT 列清单。
    assert_has(
        "SELECT * FROM dbo.users UNPIVOT (val FOR col IN (",
        &["id", "name", "email"],
    );

    // FOR SYSTEM_TIME 字面量后的表源尾部。
    assert_has(
        "SELECT * FROM dbo.users FOR SYSTEM_TIME AS OF '2020-01-01' ",
        &["WHERE", "JOIN", "ORDER BY"],
    );
    assert_has(
        "SELECT * FROM dbo.users FOR SYSTEM_TIME BETWEEN '2020-01-01' AND '2021-01-01' ",
        &["WHERE", "JOIN"],
    );

    // OPENJSON 默认列推导。
    assert_has(
        "SELECT * FROM OPENJSON(@json) AS j WHERE j.",
        &["key", "value", "type"],
    );

    // TABLESAMPLE / INTO 尾部不应回到表名列表。
    assert_has(
        "SELECT * FROM dbo.users TABLESAMPLE (10 PERCENT) ",
        &["WHERE", "JOIN"],
    );
    assert_has("SELECT * INTO #tmp ", &["FROM"]);

    // 表定义尾部。
    assert_has(
        "CREATE TABLE dbo.t (id INT NOT FOR ",
        &["REPLICATION"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, PRIMARY KEY (id) ",
        &["WITH", "ON"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, INDEX ix (id) ",
        &["WITH", "ON"],
    );
    assert_has("ALTER TABLE dbo.users ADD PERIOD FOR ", &["SYSTEM_TIME"]);
    assert_has(
        "ALTER TABLE dbo.users DROP COLUMN name WITH (ONLINE = ",
        &["ON", "OFF"],
    );
    assert_has(
        "ALTER TABLE dbo.users SWITCH PARTITION 1 TO dbo.orders PARTITION 1 ",
        &["WITH"],
    );

    // DML 带表提示 / BULK / MERGE 尾部。
    assert_has(
        "INSERT INTO dbo.users WITH (TABLOCK) ",
        &["(", "VALUES", "SELECT"],
    );
    assert_has(
        "INSERT INTO dbo.users WITH (TABLOCK) (",
        &["id", "name", "email"],
    );
    assert_has(
        "INSERT BULK dbo.users (",
        &["id", "name", "email"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id ",
        &["WHEN", "OUTPUT", "OPTION"],
    );
    assert_has(
        "MERGE INTO users t USING orders s ON t.id = s.id WHEN MATCHED THEN UPDATE SET name = 'x' ",
        &["WHEN", "OUTPUT", "OPTION"],
    );

    // EXEC 尾部与 RESULT SETS。
    assert_empty("EXEC (N'SELECT 1') ");
    assert_has("EXEC dbo.sp_test WITH RESULT SETS (", &["("]);

    // 权限、变量初始化与其它 DDL。
    assert_has(
        "GRANT SELECT ON SCHEMA::dbo TO role1 WITH GRANT OPTION ",
        &["AS"],
    );
    assert_has(
        "DECLARE @a INT = 1, @b INT = ",
        &["GETDATE", "ABS"],
    );
    assert_has("CREATE LOGIN l1 FROM WINDOWS WITH ", &["DEFAULT_DATABASE", "DEFAULT_LANGUAGE"]);

    // CREATE OR ALTER 仅允许 VIEW / PROCEDURE / FUNCTION / TRIGGER。
    assert_absent(
        "CREATE OR ALTER ",
        &["TABLE", "INDEX", "DATABASE", "USER", "ROLE", "LOGIN", "SEQUENCE"],
    );

    // PIVOT / UNPIVOT 尾部与别名列。
    assert_has(
        "SELECT * FROM dbo.users UNPIVOT (val FOR col IN (id, name)) ",
        &["WHERE", "JOIN", "ORDER BY"],
    );
    assert_absent(
        "SELECT * FROM dbo.users UNPIVOT (val FOR col IN (id, name)) ",
        &["dbo.orders"],
    );
    assert_has(
        "SELECT * FROM dbo.users UNPIVOT (val FOR col IN (id, name)) AS pvt WHERE pvt.",
        &["val", "col"],
    );
    assert_has(
        "SELECT * FROM dbo.users PIVOT (SUM(id) FOR name IN ([a])) AS pvt WHERE pvt.",
        &["a"],
    );

    // FOR XML / FOR JSON 选项顺序与尾随选项。
    for sql in [
        "SELECT * FROM dbo.users FOR XML AUTO, ROOT ('x') ",
        "SELECT * FROM dbo.users FOR XML RAW, ELEMENTS XSINIL, ",
        "SELECT * FROM dbo.users FOR JSON PATH, ROOT ('root') ",
        "SELECT * FROM dbo.users FOR JSON PATH, ROOT (",
        "SELECT * FROM dbo.users FOR JSON PATH, INCLUDE_NULL_VALUES ",
        "SELECT * FROM dbo.users FOR JSON PATH, WITHOUT_ARRAY_WRAPPER, INCLUDE_NULL_VALUES ",
    ] {
        assert_absent(sql, &["dbo.orders"]);
    }
    assert_has(
        "SELECT * FROM dbo.users FOR XML RAW, ELEMENTS XSINIL, ",
        &["ROOT", "BINARY BASE64", "TYPE"],
    );

    // FOR SYSTEM_TIME 其它形式。
    for sql in [
        "SELECT * FROM dbo.users FOR SYSTEM_TIME ALL ",
        "SELECT * FROM dbo.users FOR SYSTEM_TIME FROM '2020-01-01' TO '2021-01-01' ",
        "SELECT * FROM dbo.users FOR SYSTEM_TIME CONTAINED IN ('2020-01-01', '2021-01-01') ",
    ] {
        assert_has(sql, &["WHERE", "JOIN"]);
    }

    // SELECT ... INTO 目标之后。
    assert_absent("SELECT * FROM dbo.users INTO #tmp ", &["dbo.orders"]);

    // OPENJSON / OPENROWSET / OPENQUERY 表源。
    for sql in [
        "SELECT * FROM OPENJSON(@json) WITH (",
        "SELECT * FROM OPENROWSET(",
        "SELECT * FROM OPENQUERY(",
    ] {
        assert_absent(sql, &["dbo.users", "dbo.orders"]);
    }
    assert_has(
        "SELECT * FROM OPENJSON(@json) AS j WHERE j.",
        &["key", "value", "type"],
    );

    // GROUP BY WITH CUBE / TOP ... PERCENT WITH TIES。
    assert_has(
        "SELECT * FROM dbo.users GROUP BY id WITH CUBE ",
        &["HAVING", "ORDER BY"],
    );
    assert_has(
        "SELECT TOP (10) PERCENT WITH TIES ",
        &["email", "id", "name"],
    );

    // 内联约束 / ALTER TABLE 约束尾部。
    assert_has(
        "CREATE TABLE dbo.t (id INT, UNIQUE (id) ",
        &["WITH", "ON"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, PRIMARY KEY (id) WITH (ONLINE = ON) ",
        &["ON"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, FOREIGN KEY (id) REFERENCES dbo.users (id) ",
        &["ON"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD PRIMARY KEY CLUSTERED (id) ",
        &["WITH", "ON"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD CONSTRAINT pk PRIMARY KEY CLUSTERED (id) ",
        &["WITH", "ON"],
    );

    // 列定义尾部补全。
    assert_has(
        "CREATE TABLE dbo.t (id INT IDENTITY(1,1) NOT FOR ",
        &["REPLICATION"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT ENCRYPTED WITH (ENCRYPTION_TYPE = ",
        &["DETERMINISTIC", "RANDOMIZED"],
    );

    // DML 尾部。
    for sql in [
        "INSERT INTO dbo.users (id) OUTPUT INSERTED.id INTO @t ",
        "INSERT INTO dbo.users (id) OUTPUT INSERTED.id INTO @t (",
    ] {
        assert_absent(sql, &["dbo.orders", "dbo.users"]);
    }
    assert_has(
        "INSERT INTO dbo.users (id) VALUES (1), ",
        &["("],
    );

    // DDL 尾部：LOGIN / VIEW / ENDPOINT / SWITCH / ALTER INDEX。
    assert_has("CREATE LOGIN l1 FROM WINDOWS ", &["WITH"]);
    assert_has(
        "CREATE LOGIN l WITH PASSWORD = 'x' ",
        &["MUST_CHANGE", "CHECK_POLICY"],
    );
    assert_has("CREATE LOGIN l WITH CHECK_POLICY = ", &["ON", "OFF"]);
    assert_has("CREATE LOGIN l WITH CHECK_EXPIRATION = ", &["ON", "OFF"]);
    assert_has("CREATE LOGIN l WITH DEFAULT_DATABASE = ", &["app"]);
    assert_has(
        "CREATE VIEW dbo.v WITH SCHEMABINDING, ENCRYPTION, ",
        &["AS"],
    );
    assert_absent("CREATE ENDPOINT ", &["TABLE", "VIEW", "INDEX"]);
    assert_has(
        "ALTER TABLE dbo.users SWITCH PARTITION 1 TO dbo.orders PARTITION 1 ",
        &["WITH"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REORGANIZE PARTITION = ALL ",
        &["WITH"],
    );

    // 权限尾随 AS 与非 OBJECT/DATABASE/SCHEMA 安全对象。
    assert_has(
        "GRANT SELECT ON OBJECT::dbo.users TO PUBLIC WITH GRANT OPTION ",
        &["AS"],
    );
    for sql in [
        "GRANT SELECT ON USER::",
        "GRANT SELECT ON ROLE::",
        "GRANT SELECT ON SERVER::",
    ] {
        assert_not_empty(sql);
    }

    // DBCC / RAISERROR 选项列表。
    assert_has(
        "DBCC CHECKDB (app) WITH NO_INFOMSGS, ",
        &["ALL_ERRORMSGS", "DATA_PURITY", "MAXDOP"],
    );
    assert_has(
        "RAISERROR (N'x', 16, 1) WITH ",
        &["LOG", "NOWAIT", "SETERROR"],
    );

    // IF / WHILE 单语句体应进入语句起始上下文。
    assert_clause("IF 1 = 1 ", "mssql-statement-start");
    assert_clause("WHILE 1 = 1 ", "mssql-statement-start");
}

#[test]
fn mssql_extra_supported_syntax_follows_syntax_doc() {
    // PIVOT / UNPIVOT 起始列与别名源列。
    assert_has(
        "SELECT * FROM dbo.users UNPIVOT (",
        &["id", "name", "email"],
    );
    assert_has(
        "SELECT * FROM dbo.users PIVOT (SUM(amount) FOR ",
        &["id", "name", "email"],
    );

    // 计算列、存储位置、列修改、时态表与视图。
    assert_has(
        "CREATE TABLE dbo.t (id INT, c AS id + 1 ",
        &["PERSISTED", "PRIMARY", "NOT"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) FILESTREAM_ON ",
        &["DEFAULT", "PRIMARY"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (HISTORY_RETENTION_PERIOD = 1 ",
        &["DAY", "MONTH", "YEAR"],
    );
    assert_has(
        "DECLARE @t TABLE (id INT ",
        &["PRIMARY", "NOT", "NULL", "DEFAULT"],
    );
    assert_has(
        "DECLARE @t TABLE (id INT, name ",
        &["NVARCHAR", "INT"],
    );
    assert_has(
        "ALTER TABLE dbo.users WITH CHECK ADD ",
        &["COLUMN", "CONSTRAINT", "PRIMARY"],
    );
    assert_has(
        "ALTER TABLE dbo.users NOCHECK ADD ",
        &["COLUMN", "CONSTRAINT", "PRIMARY"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD COLUMN age INT NOT NULL ",
        &["DEFAULT", "PRIMARY", "CHECK", "CONSTRAINT"],
    );
    assert_has(
        "ALTER TABLE dbo.users ALTER COLUMN name INT ADD ",
        &["ROWGUIDCOL", "PERSISTED"],
    );
    assert_has(
        "ALTER TABLE dbo.users ALTER COLUMN name INT DROP ",
        &["ROWGUIDCOL", "PERSISTED"],
    );
    assert_has(
        "ALTER TABLE dbo.users SET (SYSTEM_VERSIONING = ON (HISTORY_TABLE = dbo.users, ",
        &["DATA_CONSISTENCY_CHECK", "HISTORY_RETENTION_PERIOD"],
    );
    assert_has(
        "ALTER TABLE dbo.users SET (SYSTEM_VERSIONING = ON (HISTORY_RETENTION_PERIOD = 1 ",
        &["DAY", "MONTH", "YEAR"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users SET (ALLOW_ROW_LOCKS = ON, ",
        &["ALLOW_PAGE_LOCKS", "MAXDOP", "DATA_COMPRESSION"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (ONLINE = ON, ",
        &["ONLINE", "MAXDOP"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) ON ",
        &["PRIMARY", "DEFAULT"],
    );
    assert_has(
        "CREATE SPATIAL INDEX sp ON dbo.users (name) USING GEOGRAPHY_GRID ",
        &["WITH", "ON"],
    );
    assert_has(
        "CREATE VIEW dbo.v (a, b) AS ",
        &["SELECT", "WITH"],
    );
    assert_has("ALTER VIEW dbo.v ", &["AS", "WITH"]);
    assert_has("DROP VIEW IF EXISTS ", &["dbo.v_users"]);
    assert_has("DROP TABLE IF EXISTS ", &["dbo.users", "dbo.orders"]);
    assert_has(
        "CREATE PROCEDURE dbo.p @id INT = 0 ",
        &["OUTPUT", "READONLY", "VARYING", "WITH"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users AFTER INSERT, ",
        &["UPDATE", "DELETE", "INSERT"],
    );

    // 输出伪表与 DELETE OUTPUT。
    assert_has(
        "DELETE FROM dbo.users WHERE id = 1 OUTPUT DELETED.id, ",
        &["INSERTED.*", "DELETED.*", "$action"],
    );

    // 索引选项值域（其余 ON/OFF 开关）。
    for opt in [
        "STATISTICS_NORECOMPUTE",
        "STATISTICS_INCREMENTAL",
        "DROP_EXISTING",
        "RESUMABLE",
        "OPTIMIZE_FOR_SEQUENTIAL_KEY",
        "XML_COMPRESSION",
        "MEMORY_OPTIMIZED",
        "ALLOW_PAGE_LOCKS",
    ] {
        let sql = format!("CREATE INDEX ix ON dbo.users (id) WITH ({opt} = ");
        assert_has(&sql, &["ON", "OFF"]);
    }

    // 数据类型补全（MSSQL_SYNTAX.md 1.3）。
    assert_has(
        "CREATE TABLE dbo.t (id ",
        &[
            "TINYINT",
            "SMALLINT",
            "BIGINT",
            "DECIMAL",
            "NUMERIC",
            "MONEY",
            "SMALLMONEY",
            "BIT",
            "FLOAT",
            "REAL",
            "DATE",
            "TIME",
            "DATETIME",
            "DATETIME2",
            "SMALLDATETIME",
            "DATETIMEOFFSET",
            "CHAR",
            "VARCHAR",
            "TEXT",
            "NCHAR",
            "NVARCHAR",
            "NTEXT",
            "BINARY",
            "VARBINARY",
            "IMAGE",
            "UNIQUEIDENTIFIER",
            "XML",
            "HIERARCHYID",
            "SQL_VARIANT",
            "ROWVERSION",
            "GEOGRAPHY",
            "GEOMETRY",
        ],
    );
}

#[test]
fn mssql_second_audit_supported_features() {
    // 1.x lexical / identifiers / literals.
    assert_has("SELECT * FROM [dbo].[users] WHERE ", &["id", "name", "email"]);
    assert_has("SELECT * FROM \"dbo\".\"users\" WHERE ", &["id", "name", "email"]);
    assert_has(
        "SELECT * FROM dbo.users WHERE name = N'x' AND ",
        &["id", "name", "email"],
    );
    assert_has(
        "SELECT * FROM dbo.users WHERE id = 0x1F AND ",
        &["id", "name", "email"],
    );
    assert_has(
        "SELECT * FROM dbo.users -- comment\nWHERE ",
        &["id", "name", "email"],
    );
    assert_has(
        "SELECT * FROM dbo.users /* nested /* c */ */ WHERE ",
        &["id", "name", "email"],
    );
    for sql in [
        "SELECT * FROM #tmp ",
        "SELECT * FROM ##global ",
        "SELECT * FROM @t ",
    ] {
        assert_has(sql, &["JOIN", "INNER", "WHERE", "GROUP BY", "ORDER BY"]);
    }

    // 3.1 SELECT modifiers / GROUP BY / ORDER BY / set ops.
    for sql in [
        "SELECT ALL ",
        "SELECT DISTINCT ",
        "SELECT TOP 10 ",
        "SELECT TOP (10) ",
        "SELECT TOP (10) PERCENT ",
    ] {
        assert_has(sql, &["ABS", "COUNT"]);
    }
    assert_has("SELECT * FROM dbo.users GROUP BY id, ", &["id", "name", "email"]);
    assert_has("SELECT * FROM dbo.users GROUP BY ROLLUP (", &["id", "name"]);
    assert_has("SELECT * FROM dbo.users GROUP BY CUBE (", &["id", "name"]);
    assert_has(
        "SELECT * FROM dbo.users ORDER BY id ",
        &["ASC", "DESC", "OFFSET"],
    );
    assert_has("SELECT * FROM dbo.users ORDER BY id DESC ", &["OFFSET"]);
    assert_has("SELECT * FROM dbo.users ORDER BY id OFFSET 0 ROWS ", &["FETCH"]);
    assert_has(
        "SELECT * FROM dbo.users ORDER BY id OFFSET 0 ROWS FETCH NEXT 10 ROWS ",
        &["ONLY"],
    );
    assert_has("SELECT * FROM dbo.users ORDER BY id ASC, ", &["email", "name"]);
    assert_has("SELECT * FROM dbo.users UNION ", &["ALL", "SELECT"]);
    for op in ["UNION ALL", "INTERSECT", "EXCEPT"] {
        assert_has(&format!("SELECT * FROM dbo.users {op} "), &["SELECT"]);
    }
    assert_has(
        "SELECT * FROM dbo.users UNION SELECT * FROM dbo.orders ORDER BY ",
        &["email", "id", "amount", "user_id"],
    );

    // 3.3 JOIN tails / table hints / OPENJSON / comma joins.
    assert_has(
        "SELECT * FROM dbo.users CROSS JOIN dbo.orders ",
        &["INNER", "LEFT", "WHERE", "ORDER BY"],
    );
    assert_has(
        "SELECT * FROM dbo.users LEFT JOIN dbo.orders ON ",
        &["id", "email", "amount", "user_id"],
    );
    assert_has(
        "SELECT * FROM dbo.users RIGHT JOIN dbo.orders ON ",
        &["id", "email", "amount", "user_id"],
    );
    assert_has(
        "SELECT * FROM dbo.users FULL JOIN dbo.orders ON ",
        &["id", "email", "amount", "user_id"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (",
        &["NOLOCK", "HOLDLOCK", "UPDLOCK", "INDEX", "FORCESEEK", "FORCESCAN"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (NOLOCK, ",
        &["HOLDLOCK", "UPDLOCK", "ROWLOCK"],
    );
    for sql in [
        "SELECT * FROM dbo.users WITH (INDEX = ",
        "SELECT * FROM dbo.users WITH (INDEX (",
    ] {
        assert_has(sql, &["PK_users", "IX_users_email", "0"]);
    }
    assert_has(
        "SELECT * FROM dbo.users WITH (FORCESEEK (",
        &["PK_users", "IX_users_email"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (FORCESEEK (IX_users_email (",
        &["id", "email"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (SPATIAL_WINDOW_MAX_CELLS = ",
        &["64", "256", "1024"],
    );
    assert_has("SELECT * FROM OPENJSON(@json) WITH (key ", &["INT", "NVARCHAR"]);
    assert_has(
        "SELECT * FROM OPENJSON(@json) AS j ",
        &["JOIN", "WHERE", "ORDER BY"],
    );
    assert_has(
        "SELECT * FROM dbo.users, dbo.orders WHERE ",
        &["id", "name", "amount", "user_id"],
    );

    // 3.5 FOR XML / FOR JSON / FOR SYSTEM_TIME.
    assert_has("SELECT * FROM dbo.users FOR XML ", &["RAW", "AUTO", "EXPLICIT", "PATH"]);
    assert_has(
        "SELECT * FROM dbo.users FOR XML RAW ('x') ",
        &["ROOT", "ELEMENTS", "XSINIL", "BINARY", "TYPE", "XMLDATA"],
    );
    assert_has("SELECT * FROM dbo.users FOR JSON ", &["AUTO", "PATH"]);
    assert_has(
        "SELECT * FROM dbo.users FOR JSON PATH ",
        &["ROOT", "INCLUDE_NULL_VALUES", "WITHOUT_ARRAY_WRAPPER"],
    );
    assert_has(
        "SELECT * FROM dbo.users FOR SYSTEM_TIME ",
        &["AS OF", "FROM", "BETWEEN", "CONTAINED IN", "ALL"],
    );

    // 6.2 query hints continuation (complete prefixes).
    assert_has("SELECT * FROM dbo.users OPTION (HASH ", &["GROUP", "JOIN", "UNION"]);
    assert_has("SELECT * FROM dbo.users OPTION (LOOP ", &["JOIN"]);
    assert_has("SELECT * FROM dbo.users OPTION (MERGE ", &["JOIN", "UNION"]);
    assert_has("SELECT * FROM dbo.users OPTION (CONCAT ", &["UNION"]);
    assert_has(
        "SELECT * FROM dbo.users OPTION (OPTIMIZE FOR (@id = ",
        &["UNKNOWN"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (OPTIMIZE FOR UNKNOWN, ",
        &["RECOMPILE", "MAXDOP"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (USE HINT (",
        &["FORCE_LEGACY_CARDINALITY_ESTIMATION", "DISABLE_PARAMETER_SNIFFING"],
    );
    assert_has(
        "SELECT * FROM dbo.users OPTION (DISABLE_OPTIMIZER_ROWGOAL, ",
        &["RECOMPILE", "MAXDOP"],
    );

    // 4.1-4.4 DML tails.
    assert_has(
        "INSERT INTO dbo.users ",
        &["VALUES", "SELECT", "DEFAULT", "OUTPUT", "WITH", "EXEC"],
    );
    assert_has("INSERT INTO dbo.users (id, ", &["name", "email"]);
    assert_has(
        "INSERT INTO dbo.users (id) OUTPUT INSERTED.id, ",
        &["INSERTED.*", "DELETED.*", "$action"],
    );
    assert_has("INSERT INTO dbo.users (id) VALUES (DEFAULT, ", &["DEFAULT", "NULL"]);
    assert_has("INSERT INTO dbo.users (id) VALUES (1), ", &["DEFAULT", "NULL"]);
    assert_has(
        "UPDATE dbo.users SET @v = ",
        &["email", "id", "name", "ABS", "GETDATE"],
    );
    assert_has(
        "UPDATE dbo.users SET name = 'x' OUTPUT ",
        &["INSERTED.*", "DELETED.*", "$action"],
    );
    assert_has(
        "UPDATE dbo.users SET name = 'x' OUTPUT INSERTED.",
        &["email", "id", "name"],
    );
    assert_has(
        "UPDATE dbo.users SET name = 'x' FROM dbo.users u JOIN dbo.orders o ON u.id = o.user_id WHERE ",
        &["email", "id", "name", "amount"],
    );
    assert_has("DELETE FROM dbo.users ", &["WHERE", "OUTPUT", "WITH"]);
    assert_has(
        "DELETE FROM dbo.users OUTPUT ",
        &["INSERTED.*", "DELETED.*", "$action"],
    );
    assert_has(
        "DELETE FROM dbo.users WHERE id = 1 OUTPUT DELETED.",
        &["email", "id", "name"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN ",
        &["MATCHED", "NOT"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN MATCHED ",
        &["AND", "THEN"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN MATCHED THEN ",
        &["UPDATE", "DELETE"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN MATCHED THEN UPDATE SET ",
        &["email", "id", "name"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN NOT MATCHED ",
        &["BY", "AND", "THEN"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN NOT MATCHED THEN INSERT (",
        &["email", "id", "name"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN NOT MATCHED THEN INSERT VALUES (",
        &["DEFAULT", "NULL"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN NOT MATCHED THEN INSERT DEFAULT ",
        &["VALUES"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN NOT MATCHED BY TARGET THEN ",
        &["INSERT"],
    );
    assert_has(
        "MERGE INTO dbo.users t USING dbo.orders s ON t.id = s.id WHEN NOT MATCHED BY SOURCE THEN ",
        &["UPDATE", "DELETE"],
    );
    assert_has(
        "MERGE INTO dbo.users WITH (HOLDLOCK) ",
        &["USING", "WITH", "AS"],
    );
    assert_has("TRUNCATE TABLE ", &["dbo.users", "dbo.orders"]);
    assert_has("TRUNCATE TABLE dbo.users ", &["WITH"]);

    // 5.1-5.3 DDL phases.
    assert_has(
        "CREATE DATABASE db ",
        &["CONTAINMENT", "ON", "LOG", "COLLATE", "WITH"],
    );
    assert_has("CREATE DATABASE db ON ", &["PRIMARY"]);
    assert_has("CREATE DATABASE db ON PRIMARY ", &["("]);
    assert_has("CREATE DATABASE db WITH ", &["DB_CHAINING", "TRUSTWORTHY", "CATALOG_COLLATION"]);
    assert_has("CREATE DATABASE db CONTAINMENT = ", &["NONE", "PARTIAL"]);
    assert_has(
        "CREATE DATABASE db WITH CATALOG_COLLATION = ",
        &["DATABASE_DEFAULT", "SQL_Latin1_General_CP1_CI_AS"],
    );
    assert_has(
        "ALTER DATABASE app ",
        &["MODIFY", "COLLATE", "SET", "ADD", "REMOVE"],
    );
    assert_has(
        "ALTER DATABASE app SET ",
        &["READ_ONLY", "READ_WRITE", "SINGLE_USER", "RECOVERY", "PAGE_VERIFY"],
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
        "CREATE TABLE dbo.t (id INT ",
        &[
            "NOT", "NULL", "DEFAULT", "PRIMARY", "UNIQUE", "CHECK", "REFERENCES",
            "IDENTITY", "COLLATE", "CONSTRAINT", "SPARSE", "FILESTREAM",
            "ROWGUIDCOL", "PERSISTED", "GENERATED", "MASKED", "ENCRYPTED",
        ],
    );
    assert_has("CREATE TABLE dbo.t (id INT MASKED WITH (", &["FUNCTION"]);
    assert_has(
        "CREATE TABLE dbo.t (id INT IDENTITY ",
        &["(", "NOT FOR REPLICATION"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT GENERATED ALWAYS AS ROW ",
        &["START", "END"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT ENCRYPTED WITH (",
        &["COLUMN_ENCRYPTION_KEY", "ENCRYPTION_TYPE", "ALGORITHM"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT ENCRYPTED WITH (ENCRYPTION_TYPE = ",
        &["DETERMINISTIC", "RANDOMIZED"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, c AS ",
        &["id", "ABS", "GETDATE"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, c AS id + 1 ",
        &["PERSISTED", "NOT", "PRIMARY"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT PRIMARY KEY ",
        &["CLUSTERED", "NONCLUSTERED"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, CONSTRAINT pk PRIMARY KEY CLUSTERED (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, FOREIGN KEY (id) REFERENCES ",
        &["dbo.users", "dbo.orders"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, FOREIGN KEY (id) REFERENCES dbo.users (id) ON UPDATE ",
        &["NO ACTION", "CASCADE", "SET NULL", "SET DEFAULT"],
    );
    assert_has("CREATE TABLE dbo.t (id INT, DEFAULT 0 FOR ", &["id"]);
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (",
        &[
            "DATA_COMPRESSION", "MEMORY_OPTIMIZED", "DURABILITY",
            "LOCK_ESCALATION", "SYSTEM_VERSIONING", "XML_COMPRESSION",
            "REMOTE_DATA_ARCHIVE",
        ],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (DATA_COMPRESSION = ",
        &["NONE", "ROW", "PAGE"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (MEMORY_OPTIMIZED = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (DURABILITY = ",
        &["SCHEMA_AND_DATA", "SCHEMA_ONLY"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (LOCK_ESCALATION = ",
        &["AUTO", "TABLE", "DISABLE"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (",
        &["HISTORY_TABLE", "DATA_CONSISTENCY_CHECK", "HISTORY_RETENTION_PERIOD"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (HISTORY_TABLE = ",
        &["dbo.users", "dbo.orders"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (DATA_CONSISTENCY_CHECK = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT) WITH (SYSTEM_VERSIONING = ON (HISTORY_RETENTION_PERIOD = ",
        &["INFINITE", "DAY", "MONTH", "YEAR"],
    );
    assert_has("CREATE TABLE dbo.t (id INT) ON ", &["DEFAULT", "PRIMARY"]);
    assert_has("CREATE TABLE dbo.t (id INT) TEXTIMAGE_ON ", &["DEFAULT", "PRIMARY"]);
    assert_has("CREATE TABLE dbo.t (id INT) FILESTREAM_ON ", &["DEFAULT", "PRIMARY"]);
    assert_has("CREATE TABLE dbo.t (id INT) WITH (XML_COMPRESSION = ", &["ON", "OFF"]);

    // 5.3 ALTER TABLE.
    assert_has(
        "ALTER TABLE dbo.users ",
        &[
            "ADD", "ALTER", "DROP", "WITH", "CHECK", "NOCHECK",
            "ENABLE", "DISABLE", "SET", "SWITCH", "REBUILD", "CONSTRAINT",
        ],
    );
    assert_has("ALTER TABLE dbo.users WITH ", &["CHECK", "NOCHECK"]);
    assert_has("ALTER TABLE dbo.users ALTER COLUMN name ", &["INT", "NVARCHAR"]);
    assert_has(
        "ALTER TABLE dbo.users ALTER COLUMN name NVARCHAR(100) COLLATE ",
        &["Chinese_PRC_CI_AS", "DATABASE_DEFAULT"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD ",
        &[
            "COLUMN", "CONSTRAINT", "PRIMARY", "FOREIGN", "UNIQUE",
            "CHECK", "DEFAULT", "PERIOD",
        ],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD CONSTRAINT pk ",
        &["PRIMARY", "FOREIGN", "UNIQUE", "CHECK", "DEFAULT"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD PRIMARY KEY ",
        &["CLUSTERED", "NONCLUSTERED"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD COLUMN age INT ",
        &["NOT", "NULL", "DEFAULT", "PRIMARY", "UNIQUE", "CHECK"],
    );
    assert_has(
        "ALTER TABLE dbo.users DROP ",
        &["COLUMN", "CONSTRAINT", "PERIOD"],
    );
    assert_has(
        "ALTER TABLE dbo.users DROP COLUMN ",
        &["id", "name", "email", "IF"],
    );
    assert_has("ALTER TABLE dbo.users DROP COLUMN IF ", &["EXISTS"]);
    assert_has(
        "ALTER TABLE dbo.users DROP CONSTRAINT ",
        &["PK_users", "FK_users_orders", "IF"],
    );
    assert_has("ALTER TABLE dbo.users DROP CONSTRAINT IF ", &["EXISTS"]);
    assert_has("ALTER TABLE dbo.users DROP PERIOD FOR ", &["SYSTEM_TIME"]);
    assert_has("ALTER TABLE dbo.users CHECK ", &["CONSTRAINT"]);
    assert_has(
        "ALTER TABLE dbo.users CHECK CONSTRAINT ",
        &["ALL", "PK_users", "FK_users_orders"],
    );
    assert_has("ALTER TABLE dbo.users NOCHECK ", &["CONSTRAINT"]);
    assert_has(
        "ALTER TABLE dbo.users ENABLE ",
        &["TRIGGER", "CHANGE_TRACKING", "CHANGE_DATA_CAPTURE", "CHANGE_TABLE"],
    );
    assert_has(
        "ALTER TABLE dbo.users DISABLE ",
        &["TRIGGER", "CHANGE_TRACKING", "CHANGE_DATA_CAPTURE", "CHANGE_TABLE"],
    );
    assert_has(
        "ALTER TABLE dbo.users ENABLE TRIGGER ",
        &["ALL", "trg_users_audit"],
    );
    assert_has(
        "ALTER TABLE dbo.users SET (",
        &["LOCK_ESCALATION", "SYSTEM_VERSIONING", "DATA_COMPRESSION"],
    );
    assert_has("ALTER TABLE dbo.users SWITCH ", &["PARTITION"]);
    assert_has("ALTER TABLE dbo.users SWITCH PARTITION 1 ", &["TO"]);
    assert_has(
        "ALTER TABLE dbo.users SWITCH PARTITION 1 TO ",
        &["dbo.users", "dbo.orders"],
    );
    assert_has(
        "ALTER TABLE dbo.users SWITCH PARTITION 1 TO dbo.orders ",
        &["PARTITION", "WITH"],
    );
    assert_has("ALTER TABLE dbo.users REBUILD ", &["PARTITION", "WITH"]);
    assert_has(
        "ALTER TABLE dbo.users REBUILD WITH (",
        &["ONLINE", "MAXDOP", "DATA_COMPRESSION", "WAIT_AT_LOW_PRIORITY"],
    );
    assert_has("ALTER TABLE dbo.users REBUILD PARTITION = ALL ", &["WITH"]);

    // 5.4 CREATE / ALTER / DROP INDEX.
    assert_has("CREATE UNIQUE INDEX ix ON dbo.users (", &["id", "name", "email"]);
    assert_has("CREATE CLUSTERED INDEX ix ON dbo.users (", &["id", "name", "email"]);
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) INCLUDE (",
        &["email", "id", "name"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (",
        &[
            "ONLINE", "DROP_EXISTING", "MAXDOP", "DATA_COMPRESSION",
            "FILLFACTOR", "PAD_INDEX", "SORT_IN_TEMPDB", "RESUMABLE",
            "OPTIMIZE_FOR_SEQUENTIAL_KEY", "MEMORY_OPTIMIZED", "BUCKET_COUNT",
        ],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (DATA_COMPRESSION = ",
        &["NONE", "ROW", "PAGE", "COLUMNSTORE", "COLUMNSTORE_ARCHIVE"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (XML_COMPRESSION = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (ONLINE = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (RESUMABLE = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (MEMORY_OPTIMIZED = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) ",
        &["INCLUDE", "WHERE", "WITH", "ON"],
    );
    assert_has("CREATE INDEX ix ON dbo.users (id) ON ", &["DEFAULT", "PRIMARY"]);
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) FILESTREAM_ON ",
        &["DEFAULT", "PRIMARY"],
    );
    assert_has(
        "CREATE CLUSTERED COLUMNSTORE INDEX cci ON dbo.users ",
        &["ORDER", "WITH", "ON"],
    );
    assert_has(
        "CREATE XML INDEX xi ON dbo.users (name) USING XML INDEX IX_users_email FOR ",
        &["VALUE", "PATH", "PROPERTY"],
    );
    assert_has(
        "CREATE SPATIAL INDEX sp ON dbo.users (name) USING ",
        &[
            "GEOMETRY_GRID", "GEOGRAPHY_GRID",
            "GEOMETRY_AUTO_GRID", "GEOGRAPHY_AUTO_GRID",
        ],
    );
    assert_has(
        "CREATE SPATIAL INDEX sp ON dbo.users (name) WITH (",
        &["BOUNDING_BOX", "GRIDS", "CELLS_PER_OBJECT", "PADDING"],
    );
    assert_has(
        "CREATE SPATIAL INDEX sp ON dbo.users (name) WITH (GRIDS = ",
        &["LEVEL_1", "LEVEL_2", "LEVEL_3", "LEVEL_4", "AUTO_GRID"],
    );
    assert_has("DROP INDEX ", &["IF", "IX_users_email", "PK_users"]);
    assert_has("DROP INDEX ix ON ", &["dbo.users", "dbo.orders"]);
    assert_has("DROP INDEX ix ON dbo.users ", &["WITH"]);
    assert_has("ALTER INDEX ", &["ALL", "IX_users_email", "PK_users"]);
    assert_has(
        "ALTER INDEX ix ON dbo.users ",
        &[
            "REBUILD", "REORGANIZE", "DISABLE", "ENABLE", "SET",
            "RESUME", "PAUSE", "ABORT",
        ],
    );
    assert_has("ALTER INDEX ix ON dbo.users REBUILD ", &["PARTITION", "WITH"]);
    assert_has("ALTER INDEX ix ON dbo.users REBUILD PARTITION = ", &["ALL"]);
    assert_has(
        "ALTER INDEX ix ON dbo.users REORGANIZE WITH (",
        &["LOB_COMPACTION"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REORGANIZE WITH (LOB_COMPACTION = ",
        &["ON", "OFF"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users ENABLE (",
        &["id", "name", "email"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users SET (",
        &["ALLOW_ROW_LOCKS", "ALLOW_PAGE_LOCKS", "MAXDOP", "DATA_COMPRESSION"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users SET (ALLOW_ROW_LOCKS = ",
        &["ON", "OFF"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REBUILD WITH (WAIT_AT_LOW_PRIORITY (",
        &["MAX_DURATION", "ABORT_AFTER_WAIT"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REBUILD WITH (WAIT_AT_LOW_PRIORITY (ABORT_AFTER_WAIT = ",
        &["NONE", "SELF", "BLOCKERS"],
    );

    // 5.5-5.9 views / routines / triggers / other DDL / security.
    assert_has("CREATE VIEW dbo.v ", &["AS", "WITH"]);
    assert_has("CREATE VIEW dbo.v (a, b) ", &["AS", "WITH"]);
    assert_has(
        "CREATE VIEW dbo.v WITH ",
        &["ENCRYPTION", "SCHEMABINDING", "VIEW_METADATA"],
    );
    assert_has("CREATE VIEW dbo.v AS ", &["SELECT", "WITH"]);
    assert_has(
        "CREATE VIEW dbo.v AS SELECT * FROM dbo.users WHERE id = 1 WITH ",
        &["CHECK"],
    );
    assert_has("ALTER VIEW dbo.v ", &["AS", "WITH"]);
    assert_has("DROP VIEW dbo.v ", &["dbo.v_users"]);
    assert_has("CREATE PROCEDURE dbo.p ", &["AS", "WITH"]);
    assert_has(
        "CREATE PROCEDURE dbo.p @a INT ",
        &[
            "OUTPUT", "OUT", "READONLY", "VARYING", "DEFAULT",
            "WITH", "AS", "FOR",
        ],
    );
    assert_has(
        "CREATE PROCEDURE dbo.p WITH ",
        &["RECOMPILE", "ENCRYPTION", "EXECUTE AS"],
    );
    assert_has("CREATE PROCEDURE dbo.p FOR ", &["REPLICATION"]);
    assert_has("ALTER PROCEDURE dbo.p ", &["AS", "WITH"]);
    assert_has("DROP PROCEDURE ", &["dbo.sp_test"]);
    assert_has("EXECUTE ", &["dbo.sp_test"]);
    assert_has("EXEC dbo.sp_test WITH ", &["RECOMPILE", "RESULT SETS"]);
    assert_has("CREATE FUNCTION dbo.f ", &["RETURNS"]);
    assert_has(
        "CREATE FUNCTION dbo.f (@a INT ",
        &["OUTPUT", "OUT", "READONLY", "VARYING", "DEFAULT"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f (@a INT = 0) RETURNS TABLE ",
        &["WITH", "AS"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f (@a INT = 0) RETURNS TABLE WITH ",
        &[
            "SCHEMABINDING", "ENCRYPTION",
            "RETURNS NULL ON NULL INPUT", "CALLED ON NULL INPUT",
            "EXECUTE AS",
        ],
    );
    assert_has(
        "CREATE FUNCTION dbo.f () RETURNS INT AS ",
        &["RETURN", "BEGIN"],
    );
    assert_has("ALTER FUNCTION dbo.f ", &["RETURNS"]);
    assert_has("CREATE TRIGGER tr ", &["ON"]);
    assert_has(
        "CREATE TRIGGER tr ON ",
        &["DATABASE", "ALL", "dbo.users", "dbo.orders"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users ",
        &["FOR", "AFTER", "INSTEAD OF", "WITH", "NOT"],
    );
    assert_has(
        "CREATE TRIGGER tr ON dbo.users WITH ",
        &["ENCRYPTION", "EXECUTE AS"],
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
        "CREATE TRIGGER tr ON dbo.users AFTER INSERT NOT ",
        &["FOR"],
    );
    assert_has("CREATE TRIGGER tr ON DATABASE ", &["FOR", "AFTER"]);
    assert_has(
        "CREATE TRIGGER tr ON DATABASE FOR ",
        &["LOGON", "CREATE_TABLE", "ALTER_TABLE", "DROP_TABLE"],
    );
    assert_has("CREATE TRIGGER tr ON ALL SERVER ", &["FOR", "AFTER"]);
    assert_has("DROP TRIGGER ", &["trg_users_audit", "IF"]);
    assert_has("DROP SCHEMA ", &["dbo", "INFORMATION_SCHEMA", "sys"]);
    assert_has(
        "CREATE USER u1 WITH DEFAULT_SCHEMA = ",
        &["dbo", "INFORMATION_SCHEMA", "sys"],
    );
    assert_has("CREATE LOGIN l ", &["WITH", "FROM"]);
    assert_has(
        "CREATE LOGIN l WITH ",
        &[
            "PASSWORD", "DEFAULT_DATABASE", "DEFAULT_LANGUAGE",
            "CHECK_EXPIRATION", "CHECK_POLICY",
        ],
    );
    assert_has("CREATE LOGIN l FROM ", &["WINDOWS"]);
    assert_has(
        "CREATE SEQUENCE dbo.seq ",
        &[
            "AS", "START", "INCREMENT", "MINVALUE", "MAXVALUE",
            "CYCLE", "NO", "CACHE",
        ],
    );
    assert_has("CREATE SEQUENCE dbo.seq AS ", &["INT", "BIGINT"]);
    assert_has("CREATE SEQUENCE dbo.seq NO ", &["CYCLE", "CACHE"]);
    assert_has("CREATE SYNONYM dbo.syn ", &["FOR"]);
    assert_has(
        "CREATE SYNONYM dbo.syn FOR dbo.",
        &["users", "orders", "v_users"],
    );
    assert_has("CREATE TYPE dbo.t FROM ", &["INT", "NVARCHAR"]);
    assert_has("CREATE TYPE dbo.t FROM INT ", &["NULL", "NOT"]);
    assert_has("CREATE TYPE dbo.t AS ", &["TABLE"]);
    assert_has(
        "CREATE TYPE dbo.t AS TABLE (id INT, ",
        &["PRIMARY", "UNIQUE", "CHECK", "DEFAULT"],
    );
    assert_has("CREATE STATISTICS st ON dbo.users (", &["id", "name", "email"]);
    assert_has(
        "CREATE STATISTICS st ON dbo.users (name) ",
        &["WHERE", "WITH"],
    );
    assert_has(
        "CREATE STATISTICS st ON dbo.users (name) WITH ",
        &["FULLSCAN", "SAMPLE", "NORECOMPUTE", "INCREMENTAL", "RESAMPLE"],
    );
    assert_has("UPDATE STATISTICS dbo.users ", &["WITH", "ALL"]);
    assert_has(
        "UPDATE STATISTICS dbo.users (email) WITH ",
        &["FULLSCAN", "SAMPLE", "NORECOMPUTE"],
    );
    assert_has(
        "CREATE PARTITION FUNCTION pf (",
        &["INT", "BIGINT", "NVARCHAR"],
    );
    assert_has(
        "CREATE PARTITION FUNCTION pf (INT) AS RANGE ",
        &["LEFT", "RIGHT"],
    );
    assert_has(
        "CREATE PARTITION FUNCTION pf (INT) AS RANGE RIGHT FOR ",
        &["VALUES"],
    );
    assert_has("CREATE PARTITION SCHEME ps AS ", &["PARTITION"]);
    assert_has(
        "CREATE PARTITION SCHEME ps AS PARTITION pf TO (",
        &["DEFAULT", "PRIMARY"],
    );
    assert_has(
        "GRANT ",
        &[
            "SELECT", "INSERT", "UPDATE", "DELETE", "EXECUTE", "ALTER",
            "CONTROL", "REFERENCES", "VIEW DEFINITION", "TAKE OWNERSHIP",
            "IMPERSONATE", "CREATE TABLE", "CREATE VIEW", "BACKUP DATABASE", "ALL",
        ],
    );
    assert_has("GRANT SELECT ", &["ON", "TO"]);
    assert_has(
        "GRANT SELECT ON ",
        &["OBJECT", "SCHEMA", "DATABASE", "SERVER", "USER", "ROLE", "LOGIN", "TYPE"],
    );
    assert_has("GRANT SELECT ON SCHEMA::", &["dbo", "INFORMATION_SCHEMA", "sys"]);
    assert_has("GRANT SELECT ON DATABASE::", &["app"]);
    assert_has(
        "GRANT SELECT ON OBJECT::",
        &["dbo.users", "dbo.orders", "dbo.v_users"],
    );
    assert_has(
        "GRANT SELECT ON OBJECT::dbo.users TO ",
        &["PUBLIC", "dbo"],
    );
    assert_has(
        "GRANT SELECT ON OBJECT::dbo.users TO PUBLIC ",
        &["WITH", "AS"],
    );
    assert_has(
        "DENY SELECT ON OBJECT::dbo.users TO dbo ",
        &["CASCADE", "AS"],
    );
    assert_has(
        "DENY SELECT ON OBJECT::dbo.users TO dbo CASCADE ",
        &["AS"],
    );
    assert_has("REVOKE GRANT OPTION FOR SELECT ", &["ON", "FROM", "TO"]);
    assert_has(
        "REVOKE SELECT ON OBJECT::dbo.users FROM dbo ",
        &["CASCADE", "AS"],
    );
    assert_has(
        "REVOKE SELECT ON OBJECT::dbo.users FROM dbo CASCADE ",
        &["AS"],
    );

    // 5.10 / 7 / 8 / 9 transactions, SET, variables, control flow, admin.
    assert_has("BEGIN ", &["TRANSACTION", "TRAN", "DISTRIBUTED", "TRY"]);
    assert_has("BEGIN TRAN ", &["WITH"]);
    assert_has("BEGIN TRAN t WITH ", &["MARK"]);
    assert_has("BEGIN DISTRIBUTED ", &["TRANSACTION", "TRAN", "WORK"]);
    assert_has("COMMIT ", &["TRANSACTION", "TRAN", "WORK"]);
    assert_has("COMMIT TRAN t WITH ", &["("]);
    assert_has("COMMIT TRAN t WITH (", &["DELAYED_DURABILITY"]);
    assert_has("COMMIT TRAN t WITH (DELAYED_DURABILITY = ", &["ON", "OFF"]);
    assert_has("ROLLBACK ", &["TRANSACTION", "TRAN", "WORK"]);
    assert_has(
        "SET TRANSACTION ISOLATION LEVEL ",
        &[
            "READ UNCOMMITTED", "READ COMMITTED", "REPEATABLE READ",
            "SNAPSHOT", "SERIALIZABLE",
        ],
    );
    assert_has(
        "SET ",
        &[
            "NOCOUNT", "XACT_ABORT", "ANSI_NULLS", "QUOTED_IDENTIFIER",
            "ANSI_PADDING", "ANSI_WARNINGS", "ARITHABORT",
            "CONCAT_NULL_YIELDS_NULL", "NUMERIC_ROUNDABORT",
            "IMPLICIT_TRANSACTIONS", "FMTONLY", "SHOWPLAN_ALL",
            "SHOWPLAN_TEXT", "SHOWPLAN_XML", "STATISTICS", "TRANSACTION",
            "IDENTITY_INSERT", "DATEFORMAT", "DATEFIRST", "LANGUAGE",
            "LOCK_TIMEOUT", "DEADLOCK_PRIORITY", "ROWCOUNT", "CONTEXT_INFO",
        ],
    );
    assert_has("SET NOCOUNT ", &["ON", "OFF"]);
    assert_has("SET XACT_ABORT ", &["ON", "OFF"]);
    assert_has("SET QUOTED_IDENTIFIER ", &["ON", "OFF"]);
    assert_has("SET DATEFORMAT ", &["mdy", "dmy", "ymd", "ydm", "myd", "dym"]);
    assert_has("SET DATEFIRST ", &["1", "7"]);
    assert_has("SET LANGUAGE ", &["us_english"]);
    assert_has("SET DEADLOCK_PRIORITY ", &["LOW", "NORMAL", "HIGH"]);
    assert_has("SET STATISTICS ", &["IO", "TIME", "XML", "PROFILE"]);
    assert_has("SET STATISTICS IO ", &["ON", "OFF"]);
    assert_has("SET STATISTICS TIME ", &["ON", "OFF"]);
    assert_has("SET SHOWPLAN_XML ", &["ON", "OFF"]);
    assert_has("SET IDENTITY_INSERT ", &["dbo.users", "dbo.orders"]);
    assert_has("SET IDENTITY_INSERT dbo.users ", &["ON", "OFF"]);
    assert_has("SET @var = ", &["GETDATE", "ABS"]);
    assert_has(
        "SET @cur = CURSOR ",
        &[
            "LOCAL", "GLOBAL", "FORWARD_ONLY", "SCROLL", "STATIC", "KEYSET",
            "DYNAMIC", "FAST_FORWARD", "READ_ONLY", "SCROLL_LOCKS",
            "OPTIMISTIC", "TYPE_WARNING", "FOR",
        ],
    );
    assert_has("SET @cur = CURSOR FOR ", &["SELECT"]);
    assert_has("DECLARE @a ", &["INT", "NVARCHAR", "DATETIME2"]);
    assert_has(
        "DECLARE @cur CURSOR ",
        &["LOCAL", "GLOBAL", "SCROLL", "FAST_FORWARD", "FOR"],
    );
    assert_has("DECLARE @cur CURSOR FOR ", &["SELECT"]);
    assert_has(
        "DECLARE @t TABLE (",
        &["CONSTRAINT", "PRIMARY", "UNIQUE", "FOREIGN", "CHECK", "DEFAULT", "INDEX"],
    );
    assert_has(
        "FETCH ",
        &["NEXT", "PRIOR", "FIRST", "LAST", "ABSOLUTE", "RELATIVE"],
    );
    assert_has("FETCH NEXT FROM cur ", &["INTO"]);
    assert_has("BEGIN TRY ", &["SELECT", "INSERT", "SET"]);
    assert_has("BEGIN CATCH ", &["SELECT", "INSERT", "SET"]);
    assert_has("WAITFOR ", &["DELAY", "TIME"]);
    assert_has("PRINT ", &["ABS", "GETDATE"]);
    assert_has("BACKUP DATABASE app TO ", &["DISK", "TAPE"]);
    assert_has(
        "BACKUP DATABASE app TO DISK = 'x' WITH ",
        &["INIT", "NOINIT", "COPY_ONLY", "COMPRESSION", "STATS"],
    );
    assert_has("RESTORE DATABASE app FROM ", &["DISK", "TAPE"]);
    assert_has(
        "RESTORE DATABASE app FROM DISK = 'x' WITH ",
        &["NORECOVERY", "RECOVERY", "REPLACE", "MOVE", "FILE", "STOPAT"],
    );
    assert_has("KILL 52 ", &["WITH"]);
    assert_has("KILL 52 WITH ", &["STATUSONLY"]);
    assert_has("SHUTDOWN ", &["WITH"]);
    assert_has("SHUTDOWN WITH ", &["NOWAIT"]);
    assert_has("RECONFIGURE ", &["WITH"]);
    assert_has("RECONFIGURE WITH ", &["OVERRIDE"]);
    assert_has(
        "DBCC ",
        &["CHECKDB", "CHECKTABLE", "CHECKIDENT", "FREEPROCCACHE"],
    );
    assert_has("DBCC CHECKDB (app) ", &["WITH"]);
    assert_has(
        "DBCC CHECKDB (app) WITH ",
        &["ALL_ERRORMSGS", "DATA_PURITY", "ESTIMATEONLY", "NO_INFOMSGS", "MAXDOP"],
    );
    assert_has(
        "BULK INSERT dbo.users FROM 'x' WITH (",
        &[
            "FIELDTERMINATOR", "ROWTERMINATOR", "FIRSTROW", "LASTROW",
            "MAXERRORS", "CHECK_CONSTRAINTS", "TABLOCK", "ORDER",
        ],
    );
}

/// 第二轮审计新增缺口：按 MSSQL_SYNTAX.md 应当给出的补全。修复后移除 `#[ignore]`。
#[test]
fn mssql_second_audit_known_gaps() {
    // 6.2.1 多词查询提示的第二个关键字。
    assert_has("SELECT * FROM dbo.users OPTION (EXPAND ", &["VIEWS"]);
    assert_has("SELECT * FROM dbo.users OPTION (FORCE ", &["ORDER"]);
    assert_has("SELECT * FROM dbo.users OPTION (KEEP ", &["PLAN"]);
    assert_has("SELECT * FROM dbo.users OPTION (KEEPFIXED ", &["PLAN"]);
    assert_has("SELECT * FROM dbo.users OPTION (ROBUST ", &["PLAN"]);

    // 6.2.2 CTE 头部与主体语句。
    assert_clause("WITH cte AS (", "mssql-select-start");
    assert_clause("WITH cte (a, b) AS (", "mssql-select-start");
    assert_has(
        "WITH cte AS (SELECT id FROM dbo.users) ",
        &["SELECT", "INSERT", "UPDATE", "DELETE"],
    );
    assert_absent(
        "WITH cte AS (SELECT id FROM dbo.users) ",
        &["dbo.orders", "dbo.v_users"],
    );

    // 6.2.3 RETURNS NULL ON NULL INPUT / CALLED ON NULL INPUT。
    assert_has(
        "CREATE FUNCTION dbo.f () RETURNS INT WITH RETURNS NULL ON ",
        &["NULL"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f () RETURNS INT WITH CALLED ON ",
        &["NULL"],
    );

    // 6.2.4 内联表值函数 RETURN ( 后应是 select_statement。
    assert_has(
        "CREATE FUNCTION dbo.f () RETURNS TABLE AS RETURN (",
        &["SELECT"],
    );
    assert_absent(
        "CREATE FUNCTION dbo.f () RETURNS TABLE AS RETURN (",
        &["dbo.orders"],
    );

    // 6.2.5 函数体 RETURN 表达式与 ALTER TABLE ADD 计算列表达式。
    assert_has(
        "CREATE FUNCTION dbo.f () RETURNS INT AS BEGIN RETURN ",
        &["ABS", "GETDATE"],
    );
    assert_has(
        "ALTER TABLE dbo.users ADD c AS ",
        &["id", "ABS", "GETDATE"],
    );

    // 6.2.6 UPDATE STATISTICS 括号内应是索引名 / ALL。
    assert_has(
        "UPDATE STATISTICS dbo.users (",
        &["PK_users", "IX_users_email", "ALL"],
    );

    // 6.2.7 XML 索引引用的被引用索引名。
    assert_has(
        "CREATE XML INDEX xi ON dbo.users (name) USING XML INDEX ",
        &["PK_users", "IX_users_email"],
    );

    // 6.2.8 ALTER INDEX ... REORGANIZE PARTITION = 应提示 ALL。
    assert_has(
        "ALTER INDEX ix ON dbo.users REORGANIZE PARTITION = ",
        &["ALL"],
    );

    // 6.2.9 分区方案 AS PARTITION / TO / TO (PRIMARY 续接。
    assert_has(
        "CREATE PARTITION SCHEME ps AS PARTITION ",
        &["pf"],
    );
    assert_has(
        "CREATE PARTITION SCHEME ps AS PARTITION pf TO ",
        &["("],
    );
    assert_has(
        "CREATE PARTITION SCHEME ps AS PARTITION pf TO (PRIMARY ",
        &["DEFAULT", "PRIMARY"],
    );

    // 6.2.10 安全对象 TYPE:: 候选。
    assert_not_empty("GRANT SELECT ON TYPE::");

    // 6.2.11 DECLARE 变量默认值 / 多变量 / 表变量。
    assert_has("DECLARE @a INT = ", &["ABS", "GETDATE"]);
    assert_has("DECLARE @a INT, ", &["@b"]);
    assert_has("DECLARE @a INT = 1, @b INT = ", &["ABS", "GETDATE"]);
    assert_has("DECLARE @t ", &["TABLE", "CURSOR"]);

    // 6.2.12 IF/WHILE 块与 TRY/CATCH 尾部。
    assert_clause("IF 1 = 1 BEGIN ", "mssql-statement-start");
    assert_clause("WHILE 1 = 1 BEGIN ", "mssql-statement-start");
    assert_has("BEGIN TRY SELECT 1; END TRY ", &["BEGIN", "CATCH"]);
    assert_has("END TRY ", &["BEGIN", "CATCH"]);
    assert_absent(
        "IF 1 = 1 BEGIN SELECT 1; END ",
        &["ABS", "AVG", "GETDATE"],
    );

    // 6.2.13 DELETE 省略 FROM、INSERT 值列表结束与 INSERT ... EXEC 尾部。
    assert_has("DELETE dbo.users ", &["WHERE", "OUTPUT", "WITH"]);
    assert_absent("DELETE dbo.users ", &["ADD", "ALTER", "DROP"]);
    assert_absent("INSERT INTO dbo.users (id) VALUES (1) ", &["ADD", "ALTER"]);
    assert_absent("INSERT INTO dbo.users (id) VALUES (1), (2) ", &["ADD", "ALTER"]);
    assert_empty("INSERT INTO dbo.users DEFAULT VALUES ");
    assert_empty("INSERT INTO dbo.users (id) EXEC dbo.sp_test ");

    // 6.2.14 GROUP BY 表达式后的尾随子句。
    assert_has(
        "SELECT * FROM dbo.users GROUP BY id ",
        &["HAVING", "ORDER BY", "OPTION"],
    );

    // 6.2.15 ALTER TABLE ... REBUILD PARTITION = 应提示 ALL。
    assert_has(
        "ALTER TABLE dbo.users REBUILD PARTITION = ",
        &["ALL"],
    );

    // 6.2.16 内联索引 / 唯一约束 CLUSTERED 变体的尾部选项。
    assert_has(
        "CREATE TABLE dbo.t (id INT, UNIQUE CLUSTERED (id) ",
        &["WITH", "ON"],
    );
    assert_has(
        "CREATE TABLE dbo.t (id INT, INDEX ix CLUSTERED (id) ",
        &["WITH", "ON"],
    );

    // 6.2.17 系统变量 @@ 候选。
    assert_has(
        "SELECT @@",
        &["ROWCOUNT", "IDENTITY", "TRANCOUNT", "ERROR", "VERSION"],
    );

    // 6.2.18 EXEC 参数值与元数据对象名（Catalog 未提供时的元数据缺口）。
    assert_has("EXEC dbo.sp_test @a = ", &["ABS", "GETDATE"]);
    assert_has("CREATE SCHEMA s AUTHORIZATION ", &["dbo"]);
    assert_has("CREATE USER u1 FOR LOGIN ", &["sa"]);
    assert_has("DROP USER IF EXISTS ", &["u1"]);
    assert_has("DROP ROLE IF EXISTS ", &["r1"]);
    assert_has("DROP LOGIN IF EXISTS ", &["l1"]);
    assert_has("DROP TYPE IF EXISTS ", &["dbo.t"]);

    // 6.2.19 FOR XML 括号/选项尾随与 ALTER TABLE DROP COLUMN 后的 WITH。
    assert_absent(
        "SELECT * FROM dbo.users FOR XML RAW (",
        &["dbo.orders"],
    );
    assert_absent(
        "SELECT * FROM dbo.users FOR XML PATH ('row') ROOT (",
        &["dbo.orders"],
    );
    assert_absent(
        "SELECT * FROM dbo.users FOR XML PATH ('row') ELEMENTS ",
        &["dbo.orders"],
    );
    assert_has(
        "ALTER TABLE dbo.users DROP COLUMN name ",
        &["WITH"],
    );
}

#[test]
fn mssql_third_audit_supported_features() {
    // 6.1 表提示与连接、派生表。
    assert_has(
        "SELECT * FROM dbo.users WITH (INDEX = IX_users_email) ",
        &["WHERE", "JOIN"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (FORCESEEK(IX_users_email(email))) ",
        &["WHERE", "JOIN"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (FORCESCAN) ",
        &["WHERE"],
    );
    assert_has(
        "SELECT * FROM dbo.users WITH (NOLOCK, ROWLOCK) WHERE ",
        &["id", "email"],
    );
    assert_has(
        "SELECT * FROM dbo.users FULL JOIN dbo.orders ON ",
        &["id", "amount", "user_id"],
    );
    assert_has(
        "SELECT * FROM dbo.users u, dbo.orders o WHERE u.id = o.user_id AND ",
        &["amount", "user_id"],
    );
    assert_has("SELECT * FROM (SELECT id FROM dbo.users) x (a) WHERE x.", &["a"]);
    assert_has(
        "SELECT * FROM dbo.users CROSS APPLY dbo.orders ",
        &["WHERE"],
    );

    // 3.1 / 3.3 / 3.4 OFFSET/FETCH、系统时间、TABLESAMPLE、CTE、FOR XML。
    assert_has(
        "SELECT * FROM dbo.users ORDER BY id OFFSET 10 ROWS ",
        &["FETCH"],
    );
    assert_has(
        "SELECT * FROM dbo.users ORDER BY id OFFSET 10 ROWS FETCH NEXT 5 ROWS ONLY ",
        &["OPTION"],
    );
    assert_has(
        "SELECT * FROM dbo.users FOR SYSTEM_TIME ALL WHERE ",
        &["id", "email"],
    );
    assert_has(
        "SELECT * FROM dbo.users TABLESAMPLE (10 PERCENT) WHERE ",
        &["id", "email"],
    );
    assert_has(
        "WITH a AS (SELECT id FROM dbo.users), b AS (SELECT * FROM a WHERE ",
        &["id", "email"],
    );
    assert_has(
        "WITH cte AS (SELECT id FROM dbo.users) UPDATE cte SET ",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM dbo.users FOR XML RAW ('row') ",
        &["ROOT", "ELEMENTS"],
    );

    // 4.x DML 尾部。
    assert_has(
        "UPDATE dbo.users SET name .WRITE ('x', 0, 1) WHERE ",
        &["id", "email"],
    );
    assert_has(
        "DELETE FROM dbo.users OUTPUT DELETED.* WHERE ",
        &["id", "email"],
    );
    assert_has("TRUNCATE TABLE dbo.users ", &["WITH"]);

    // 5.1 / 5.2 / 5.3 数据库与表选项。
    assert_has(
        "CREATE DATABASE db COLLATE ",
        &["SQL_Latin1_General_CP1_CI_AS", "DATABASE_DEFAULT"],
    );
    assert_has(
        "CREATE DATABASE db WITH CATALOG_COLLATION = ",
        &["DATABASE_DEFAULT", "SQL_Latin1_General_CP1_CI_AS"],
    );
    assert_has(
        "ALTER DATABASE app SET PAGE_VERIFY ",
        &["CHECKSUM", "NONE"],
    );
    assert_has(
        "CREATE TABLE dbo.users (id INT) WITH (DATA_COMPRESSION = ",
        &["NONE", "ROW", "PAGE"],
    );
    assert_has(
        "CREATE TABLE dbo.users (id INT) WITH (LOCK_ESCALATION = ",
        &["AUTO", "TABLE", "DISABLE"],
    );
    assert_has(
        "CREATE TABLE dbo.users (id INT) WITH (MEMORY_OPTIMIZED = ON, DURABILITY = ",
        &["SCHEMA_AND_DATA", "SCHEMA_ONLY"],
    );
    assert_has(
        "CREATE TABLE dbo.users (id INT ENCRYPTED WITH (ENCRYPTION_TYPE = ",
        &["DETERMINISTIC", "RANDOMIZED"],
    );
    assert_has(
        "ALTER TABLE dbo.users SWITCH PARTITION 1 TO ",
        &["dbo.orders", "dbo.users"],
    );

    // 5.4 索引。
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) INCLUDE (name) ",
        &["WHERE", "WITH", "ON"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) WITH (ONLINE = ",
        &["ON", "OFF"],
    );
    assert_has(
        "CREATE CLUSTERED COLUMNSTORE INDEX cci ON dbo.users ORDER (id DESC, ",
        &["email", "name"],
    );
    assert_has(
        "ALTER INDEX ix ON dbo.users REORGANIZE WITH (LOB_COMPACTION = ",
        &["ON", "OFF"],
    );
    assert_has(
        "DROP INDEX ix ON dbo.users WITH (ONLINE = ",
        &["ON", "OFF"],
    );

    // 5.5 / 5.6 视图、过程、函数、类型、统计、分区函数。
    assert_has(
        "CREATE VIEW dbo.v WITH ENCRYPTION, VIEW_METADATA AS ",
        &["SELECT", "WITH"],
    );
    assert_has(
        "CREATE OR ALTER VIEW dbo.v (a, b) ",
        &["AS", "WITH"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f (@a INT) RETURNS INT WITH EXECUTE AS ",
        &["CALLER", "SELF", "OWNER"],
    );
    assert_has(
        "CREATE PROCEDURE dbo.p @id INT WITH EXECUTE AS ",
        &["CALLER", "SELF", "OWNER"],
    );
    assert_has(
        "CREATE FUNCTION dbo.f (@a INT) RETURNS INT AS BEGIN ",
        &["SELECT", "IF", "RETURN"],
    );
    assert_has("CREATE TYPE dbo.udt FROM ", &["INT", "BIGINT"]);
    assert_has("CREATE TYPE dbo.udt FROM INT ", &["NULL", "NOT"]);
    assert_has(
        "CREATE STATISTICS st ON dbo.users (id, name) ",
        &["WHERE", "WITH"],
    );
    assert_has(
        "UPDATE STATISTICS dbo.users (PK_users) WITH ",
        &["FULLSCAN", "SAMPLE", "NORECOMPUTE"],
    );
    assert_has(
        "CREATE PARTITION FUNCTION pf (INT) AS RANGE ",
        &["LEFT", "RIGHT"],
    );

    // 5.7 / 5.8 触发器、同义词、DDL。
    assert_has(
        "CREATE TRIGGER trg ON dbo.users FOR INSERT, UPDATE, DELETE ",
        &["AS", "NOT"],
    );
    assert_has(
        "CREATE TRIGGER trg ON ALL SERVER FOR LOGON ",
        &["AS", "NOT"],
    );
    assert_has("CREATE SYNONYM dbo.syn FOR dbo.", &["users", "orders"]);
    assert_has("ALTER TABLE dbo.users DROP COLUMN IF ", &["EXISTS"]);
    assert_has(
        "ALTER TABLE dbo.users DISABLE TRIGGER ",
        &["ALL", "trg_users_audit"],
    );

    // 5.9 / 5.10 / 6 / 7 / 8 / 9 权限、事务、SET、游标、EXEC、批量与管理。
    assert_has(
        "DENY SELECT ON SCHEMA::dbo TO ",
        &["PUBLIC", "dbo"],
    );
    assert_has(
        "REVOKE SELECT ON SCHEMA::dbo FROM PUBLIC CASCADE ",
        &["AS"],
    );
    assert_has(
        "COMMIT TRAN t WITH (DELAYED_DURABILITY = ",
        &["ON", "OFF"],
    );
    assert_has("SET DATEFORMAT ", &["mdy", "dmy", "ymd"]);
    assert_has(
        "SET DEADLOCK_PRIORITY ",
        &["LOW", "NORMAL", "HIGH"],
    );
    assert_has(
        "SET STATISTICS ",
        &["IO", "TIME", "XML", "PROFILE"],
    );
    assert_has(
        "SET @cur = CURSOR ",
        &["LOCAL", "GLOBAL", "FAST_FORWARD", "FOR"],
    );
    assert_has(
        "SET @cur = CURSOR LOCAL FAST_FORWARD FOR SELECT * FROM dbo.users WHERE ",
        &["id", "email"],
    );
    assert_has(
        "DECLARE @cur CURSOR LOCAL FAST_FORWARD FOR SELECT * FROM dbo.users WHERE ",
        &["id", "email"],
    );
    assert_has(
        "FETCH ",
        &["NEXT", "PRIOR", "FIRST", "LAST", "ABSOLUTE", "RELATIVE"],
    );
    assert_has("WAITFOR ", &["DELAY", "TIME"]);
    assert_has(
        "EXEC dbo.sp_test @id = 1 WITH ",
        &["RECOMPILE", "RESULT SETS"],
    );
    assert_has("EXEC sp_", &["dbo.sp_test"]);
    assert_has(
        "BULK INSERT dbo.users FROM 'x' WITH (FIELDTERMINATOR = ',', ",
        &["ROWTERMINATOR", "FIRSTROW"],
    );
    assert_has(
        "BACKUP DATABASE app TO DISK = 'x' WITH (INIT, ",
        &["COPY_ONLY", "COMPRESSION"],
    );
    assert_has(
        "DBCC CHECKDB (app) WITH ",
        &["NO_INFOMSGS", "MAXDOP", "PHYSICAL_ONLY"],
    );

    // 1.1 / 3.3 / 10 标识符、临时表、表变量与系统目录。
    assert_has("SELECT * FROM sys.", &["objects", "tables"]);
    assert_has(
        "SELECT * FROM sys.objects WHERE ",
        &["object_id", "name", "type"],
    );
    assert_has(
        "SELECT * FROM INFORMATION_SCHEMA.",
        &["TABLES", "COLUMNS"],
    );
    assert_has("SELECT * FROM app.dbo.", &["users", "orders"]);
    assert_has(
        "SELECT * FROM dbo.users WHERE $PARTITION.pf(id) = 1 AND ",
        &["id", "email"],
    );
    assert_has(
        "CREATE TABLE #tmp (id INT); SELECT * FROM #tmp WHERE ",
        &["id"],
    );
    assert_has(
        "DECLARE @t TABLE (id INT); SELECT * FROM @t WHERE ",
        &["id"],
    );
}

/// 第三轮审计新增缺口：按 MSSQL_SYNTAX.md 应当给出的补全。修复后移除 `#[ignore]`。
#[test]
fn mssql_third_audit_known_gaps() {
    // 7.2.1 INSERT 列清单闭合后应接 VALUES / SELECT / DEFAULT / OUTPUT / EXEC。
    assert_has(
        "INSERT INTO dbo.users (id, name) ",
        &["VALUES", "SELECT", "DEFAULT", "OUTPUT", "EXEC"],
    );
    assert_absent("INSERT INTO dbo.users (id, name) ", &["dbo.orders"]);

    // 7.2.2 DELETE TOP 省略 FROM 时的目标表与 WHERE 列补全。
    assert_has("DELETE TOP (10) dbo.users ", &["WHERE", "OUTPUT"]);
    assert_absent("DELETE TOP (10) dbo.users ", &["dbo.orders"]);
    assert_has(
        "DELETE TOP (10) dbo.users WHERE ",
        &["id", "email", "name"],
    );
    assert_absent("DELETE TOP (10) dbo.users WHERE ", &["dbo.orders"]);

    // 7.2.3 CREATE STATISTICS 过滤谓词。
    assert_has(
        "CREATE STATISTICS st ON dbo.users (id) WHERE ",
        &["id", "email", "name"],
    );
    assert_absent(
        "CREATE STATISTICS st ON dbo.users (id) WHERE ",
        &["ALTER", "DATABASE"],
    );

    // 7.2.4 触发器 UPDATE(col) 与 inserted / deleted 伪表列推导。
    assert_has(
        "CREATE TRIGGER trg ON dbo.users AFTER UPDATE AS IF UPDATE(",
        &["id", "name", "email"],
    );
    assert_absent(
        "CREATE TRIGGER trg ON dbo.users AFTER UPDATE AS IF UPDATE(",
        &["dbo.orders", "dbo.users"],
    );
    for sql in [
        "CREATE TRIGGER trg ON dbo.users AFTER INSERT AS SELECT * FROM inserted WHERE ",
        "CREATE TRIGGER trg ON dbo.users AFTER DELETE AS SELECT * FROM deleted WHERE ",
    ] {
        assert_has(sql, &["id", "name", "email"]);
    }

    // 7.2.5 ALTER DATABASE SET 选项尾部。
    assert_absent(
        "ALTER DATABASE app SET READ_ONLY ",
        &["COLLATE", "AUTHORIZATION", "FROM"],
    );
    assert_has(
        "ALTER DATABASE app SET SINGLE_USER WITH ",
        &["ROLLBACK", "NO_WAIT"],
    );

    // 7.2.6 表 / 索引的 ON filegroup、TEXTIMAGE_ON、FILESTREAM_ON 尾随。
    assert_has(
        "CREATE TABLE dbo.users (id INT) ON [PRIMARY] ",
        &["TEXTIMAGE_ON", "FILESTREAM_ON"],
    );
    assert_has(
        "CREATE TABLE dbo.users (id INT) TEXTIMAGE_ON [PRIMARY] ",
        &["FILESTREAM_ON"],
    );
    assert_has(
        "CREATE INDEX ix ON dbo.users (id) ON [PRIMARY] ",
        &["FILESTREAM_ON"],
    );

    // 7.2.7 窗口 ORDER BY 后的帧子句 ROWS / RANGE。
    assert_has(
        "SELECT ROW_NUMBER() OVER (ORDER BY id ",
        &["ROWS", "RANGE"],
    );
    assert_has(
        "SELECT * FROM dbo.users WINDOW w AS (ORDER BY id ",
        &["ROWS", "RANGE"],
    );

    // 7.2.8 语句 / 存储过程语句体结束后的语句起始补全。
    for sql in [
        "SELECT 1; ",
        "USE app; ",
        "SET NOCOUNT ON; ",
        "CREATE PROCEDURE dbo.p AS BEGIN SELECT 1; ",
    ] {
        assert_absent(sql, &["ABS", "SYSDATETIME"]);
    }

    // 7.2.9 VALUES 派生表别名列后的 FROM 尾随。
    assert_has(
        "SELECT * FROM (VALUES (1, 'a')) AS t (id, name) ",
        &["WHERE", "JOIN"],
    );

    // 7.2.10 DROP INDEX table.index 完成后不应再给索引/IF 候选。
    assert_absent("DROP INDEX dbo.users.ix ", &["IF", "PK_users"]);
}
