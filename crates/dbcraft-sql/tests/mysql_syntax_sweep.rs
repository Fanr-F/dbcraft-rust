use dbcraft_sql::{
    Catalog, ColumnInfo, CompletionEngine, Dialect, EventInfo, IndexInfo, RoutineInfo,
    RoutineKind, TableInfo, TriggerInfo, extract_completion_context,
};

fn catalog() -> Catalog {
    Catalog {
        tables: vec![
            TableInfo {
                database: Some("app".into()),
                name: "users".into(),
                columns: vec![
                    ColumnInfo::new("id", "int"),
                    ColumnInfo::new("name", "varchar(100)"),
                    ColumnInfo::new("email", "varchar(200)"),
                    ColumnInfo::new("addtime", "datetime"),
                    ColumnInfo::new("status", "varchar(20)"),
                ],
                indexes: vec![
                    IndexInfo::new("PRIMARY", vec!["id".into()]),
                    IndexInfo::new("idx_users_email", vec!["email".into()]),
                ],
                triggers: vec![TriggerInfo {
                    name: "trg_users_ai".into(),
                    disabled: false,
                }],
                constraints: vec![
                    "PRIMARY".into(),
                    "fk_users_orders".into(),
                    "chk_users_name".into(),
                ],
                partitions: vec!["p0".into(), "p1".into(), "p_future".into()],
                ..TableInfo::default()
            },
            TableInfo {
                database: Some("app".into()),
                name: "orders".into(),
                columns: vec![
                    ColumnInfo::new("id", "int"),
                    ColumnInfo::new("user_id", "int"),
                    ColumnInfo::new("amount", "decimal(10,2)"),
                    ColumnInfo::new("created_at", "datetime"),
                ],
                indexes: vec![
                    IndexInfo::new("PRIMARY", vec!["id".into()]),
                    IndexInfo::new("idx_orders_user", vec!["user_id".into()]),
                ],
                partitions: vec!["p_2024".into(), "p_2025".into()],
                ..TableInfo::default()
            },
        ],
        views: vec![TableInfo {
            database: Some("app".into()),
            name: "v_users".into(),
            ..TableInfo::default()
        }],
        routines: vec![
            RoutineInfo {
                database: Some("app".into()),
                schema: None,
                name: "sp_rebuild".into(),
                kind: RoutineKind::Procedure,
                table_valued: false,
            },
            RoutineInfo {
                database: Some("app".into()),
                schema: None,
                name: "fn_total".into(),
                kind: RoutineKind::Function,
                table_valued: false,
            },
        ],
        events: vec![
            EventInfo {
                database: Some("app".into()),
                name: "ev_cleanup".into(),
            },
            EventInfo {
                database: Some("app".into()),
                name: "ev_archive".into(),
            },
            EventInfo {
                database: Some("shop".into()),
                name: "ev_shop_rollup".into(),
            },
        ],
        users: vec!["'alice'@'%'".into(), "'root'@'localhost'".into()],
        roles: vec!["'report_reader'@'%'".into(), "'admin_role'@'%'".into()],
        tablespaces: vec!["ts_users".into(), "ts_archive".into()],
        servers: vec!["srv_remote".into()],
        logfile_groups: vec!["lg_users".into()],
        databases: vec!["app".into(), "shop".into()],
        active_database: Some("app".into()),
        ..Catalog::default()
    }
}

fn labels(sql: &str) -> Vec<String> {
    labels_with_dialect(Dialect::MySql, sql)
}

fn labels_with_dialect(dialect: Dialect, sql: &str) -> Vec<String> {
    let mut engine = CompletionEngine::new(dialect);
    engine.set_catalog(catalog());
    engine
        .complete(sql, sql.len())
        .into_iter()
        .map(|item| item.label)
        .collect()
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

fn assert_has_dialect(dialect: Dialect, sql: &str, expected: &[&str]) {
    let items = labels_with_dialect(dialect, sql);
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
        &format!("{dialect:?}"),
        sql,
        &expected.join(" | "),
        passed,
        &detail,
    );
    if !passed && !audit_mode() {
        let label = missing[0];
        panic!("{dialect:?} {sql:?} missing {label}: {items:?}");
    }
}

fn assert_absent_dialect(dialect: Dialect, sql: &str, absent: &[&str]) {
    let items = labels_with_dialect(dialect, sql);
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
        &format!("{dialect:?}"),
        sql,
        &absent.join(" | "),
        passed,
        &detail,
    );
    if !passed && !audit_mode() {
        let label = present[0];
        panic!("{dialect:?} {sql:?} should not include {label}: {items:?}");
    }
}

fn clause(sql: &str) -> String {
    extract_completion_context(sql, sql.len(), Some(Dialect::MySql)).clause
}

fn assert_clause(sql: &str, expected: &str) {
    let actual = clause(sql);
    let passed = actual == expected;
    audit_record(
        "clause",
        "MySql",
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
        "MySql",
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
        "MySql",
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
    let detail = format!("n={} actual={:?}", items.len(), items.iter().take(15).collect::<Vec<_>>());
    audit_record("empty", "MySql", sql, "empty", passed, &detail);
    if !passed && !audit_mode() {
        panic!("{sql:?} should be empty: {items:?}");
    }
}


#[test]
fn mysql_query_sweep_follows_syntax_doc() {
    assert_has(
        "SELECT * FROM users WHERE name = 'it''s' AND ",
        &["id", "name", "addtime"],
    );
    assert_has(
        "WITH RECURSIVE cte AS (SELECT id FROM users UNION ALL SELECT ",
        &["id", "name", "addtime"],
    );
    assert_has(
        "SELECT * FROM users u STRAIGHT_JOIN orders o ON ",
        &["id", "addtime", "name"],
    );
    assert_has("SELECT * FROM users NATURAL RIGHT ", &["OUTER", "JOIN"]);
    assert_has("SELECT * FROM users NATURAL RIGHT OUTER ", &["JOIN"]);
    assert_has(
        "SELECT * FROM users GROUP BY id WITH ROLLUP ",
        &["ORDER BY", "LIMIT", "WINDOW"],
    );
    assert_has(
        "SELECT * FROM users ORDER BY id DESC ",
        &["LIMIT", "FOR UPDATE"],
    );
    assert_has("SELECT * FROM users FOR SHARE SKIP ", &["LOCKED"]);
    assert_has("SELECT * FROM users WHERE id BETWEEN 1 ", &["AND"]);
    assert_has(
        "SELECT * FROM users RIGHT OUTER JOIN orders ",
        &["ON", "USING"],
    );
    assert_has(
        "SELECT * FROM users CROSS JOIN orders ",
        &["WHERE", "JOIN", "ORDER BY"],
    );
    assert_has(
        "SELECT * FROM users IGNORE INDEX FOR GROUP BY (",
        &["PRIMARY", "idx_users_email"],
    );
    assert_has(
        "SELECT * FROM users FORCE KEY FOR JOIN (",
        &["PRIMARY", "idx_users_email"],
    );
    assert_has(
        "SELECT /*+ JOIN_PREFIX(",
        &["users", "orders"],
    );
    assert_has(
        "SELECT /*+ SEMIJOIN(@qb1 ",
        &["MATERIALIZATION", "DUPSWEEDOUT", "FIRSTMATCH"],
    );
    assert_has(
        "SELECT * FROM JSON_TABLE(profile, '$.items[*]' COLUMNS (item_id INT ",
        &["PATH", "DEFAULT", "NESTED"],
    );
    assert_has(
        "SELECT * FROM users WINDOW w AS (PARTITION BY ",
        &["id", "status"],
    );
    assert_has(
        "SELECT * FROM users WINDOW w AS (ORDER BY id ROWS ",
        &["BETWEEN", "UNBOUNDED PRECEDING", "CURRENT ROW"],
    );
    assert_has(
        "SELECT * FROM users WINDOW w AS (RANGE ",
        &["BETWEEN", "UNBOUNDED PRECEDING", "CURRENT ROW"],
    );
    assert_has(
        "SELECT * FROM users GROUP BY id ASC, ",
        &["id", "status"],
    );
}

#[test]
fn mysql_dml_sweep_follows_syntax_doc() {
    assert_has(
        "INSERT LOW_PRIORITY INTO users ",
        &["(", "VALUES", "VALUE", "SET", "SELECT"],
    );
    assert_has(
        "INSERT DELAYED INTO users (",
        &["id", "name", "email"],
    );
    assert_has("INSERT INTO users VALUE (", &["NOW", "CONCAT"]);
    assert_has(
        "INSERT INTO users (id) VALUES (DEFAULT) ",
        &["ON DUPLICATE KEY UPDATE"],
    );
    assert_has(
        "INSERT INTO users VALUES (1, 'a') AS new ON DUPLICATE KEY UPDATE ",
        &["id", "name", "email"],
    );
    assert_has("INSERT INTO users (id) TABLE ", &["orders", "v_users"]);
    assert_has(
        "REPLACE LOW_PRIORITY INTO users (",
        &["id", "name", "email"],
    );
    assert_has("REPLACE INTO users SET ", &["id", "name", "status"]);
    assert_has(
        "UPDATE users SET id += ",
        &["NOW", "CONCAT", "name"],
    );
    assert_has(
        "UPDATE users u LEFT JOIN orders o ",
        &["ON", "USING"],
    );
    assert_has(
        "UPDATE users JOIN orders ON users.id = orders.user_id SET users.",
        &["id", "name", "email", "addtime"],
    );
    assert_has(
        "DELETE QUICK IGNORE FROM users WHERE ",
        &["id", "email", "status"],
    );
    assert_has(
        "DELETE users.* FROM users JOIN orders ON users.id = orders.user_id WHERE ",
        &["id", "email", "amount", "user_id"],
    );
    assert_has(
        "DELETE FROM users PARTITION (p0) WHERE ",
        &["id", "email"],
    );
    assert_empty("DELETE FROM users WHERE id = 1 LIMIT 5 ");
    assert_has(
        "LOAD DATA LOCAL INFILE 'x' REPLACE INTO TABLE users COLUMNS ",
        &["TERMINATED BY", "ENCLOSED BY", "ESCAPED BY"],
    );
    assert_has(
        "LOAD DATA INFILE 'x' INTO TABLE users FIELDS TERMINATED BY ',' OPTIONALLY ",
        &["ENCLOSED"],
    );
    assert_has(
        "LOAD DATA INFILE 'x' INTO TABLE users LINES STARTING BY 'x' ",
        &["TERMINATED BY", "LINES", "IGNORE", "SET"],
    );
    assert_has(
        "LOAD DATA INFILE 'x' INTO TABLE users LINES TERMINATED BY '\\n' IGNORE 1 LINES (",
        &["id", "name", "email"],
    );
    assert_has(
        "LOAD XML INFILE 'x' INTO TABLE users (",
        &["id", "name", "email"],
    );
    assert_has(
        "LOAD XML INFILE 'x' INTO TABLE users SET ",
        &["id", "name", "email"],
    );
    assert_has("DO ", &["NOW", "CONCAT", "ABS"]);
    assert_empty("HANDLER users READ idx_users_email FIRST LIMIT 1 ");
}

#[test]
fn mysql_ddl_sweep_follows_syntax_doc() {
    assert_has(
        "ALTER DATABASE app ",
        &["CHARACTER SET", "COLLATE", "ENCRYPTION", "READ ONLY"],
    );
    assert_has(
        "ALTER DATABASE app READ ONLY = ",
        &["DEFAULT", "0", "1"],
    );
    assert_has("USE ", &["app", "shop"]);
    assert_has(
        "CREATE TEMPORARY TABLE users (",
        &["PRIMARY", "UNIQUE", "FOREIGN", "INDEX"],
    );
    assert_has(
        "CREATE TABLE IF NOT EXISTS users (",
        &["PRIMARY", "CHECK", "CONSTRAINT"],
    );
    assert_has(
        "CREATE TABLE users (id INT COLUMN_FORMAT ",
        &["FIXED", "DYNAMIC", "DEFAULT"],
    );
    assert_has(
        "CREATE TABLE users (id INT STORAGE ",
        &["DISK", "MEMORY"],
    );
    assert_has(
        "CREATE TABLE users (id INT CHECK (id > 0) NOT ",
        &["ENFORCED"],
    );
    assert_has(
        "CREATE TABLE users (id INT REFERENCES orders (id) ON DELETE ",
        &["RESTRICT", "CASCADE", "SET NULL", "NO ACTION", "SET DEFAULT"],
    );
    assert_has(
        "CREATE TABLE users (id INT GENERATED ALWAYS ",
        &["AS"],
    );
    assert_has(
        "CREATE TABLE users (id INT GENERATED ALWAYS AS (id + 1) STORED ",
        &["NOT", "DEFAULT", "UNIQUE", "COMMENT"],
    );
    assert_has(
        "CREATE TABLE users (id INT, CONSTRAINT uk UNIQUE (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE users (id INT, FULLTEXT INDEX ft (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE users (id INT, SPATIAL INDEX sp (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE users (id INT, INDEX idx (id) USING ",
        &["BTREE", "HASH"],
    );
    assert_has(
        "CREATE TABLE users (id INT) ENCRYPTION = ",
        &["'Y'", "'N'"],
    );
    assert_has(
        "CREATE TABLE users (id INT) ROW_FORMAT = ",
        &["DEFAULT", "DYNAMIC", "FIXED", "COMPRESSED", "REDUNDANT", "COMPACT"],
    );
    assert_has(
        "CREATE TABLE users (id INT) STATS_AUTO_RECALC = ",
        &["DEFAULT", "0", "1"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY LIST COLUMNS (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY LINEAR HASH (",
        &["id", "ABS"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS THAN MAXVALUE ",
        &["VALUES", "ENGINE", "COMMENT", "MAX_ROWS", "TABLESPACE"],
    );

    // ALTER TABLE
    assert_has(
        "ALTER TABLE users ADD CONSTRAINT ",
        &["PRIMARY KEY", "UNIQUE", "FOREIGN KEY", "CHECK"],
    );
    assert_has(
        "ALTER TABLE users ADD UNIQUE INDEX uk (",
        &["id", "email"],
    );
    assert_has(
        "ALTER TABLE users ADD FULLTEXT KEY ft (",
        &["id", "email"],
    );
    assert_has(
        "ALTER TABLE users ADD SPATIAL INDEX sp (",
        &["id", "email"],
    );
    assert_has(
        "ALTER TABLE users ADD PRIMARY KEY (",
        &["id", "email"],
    );
    assert_has(
        "ALTER TABLE users ADD COLUMN age INT AFTER ",
        &["id", "name", "email"],
    );
    assert_has(
        "ALTER TABLE users CHANGE COLUMN name new_name ",
        &["NOT", "DEFAULT", "FIRST", "AFTER"],
    );
    assert_has(
        "ALTER TABLE users MODIFY COLUMN name VARCHAR(100) ",
        &["NOT", "DEFAULT", "COMMENT", "COLLATE"],
    );
    assert_has("ALTER TABLE users RENAME COLUMN name ", &["TO"]);
    assert_has("ALTER TABLE users RENAME INDEX idx_users_email ", &["TO"]);
    assert_empty("ALTER TABLE users RENAME COLUMN name TO ");
    assert_has(
        "ALTER TABLE users ADD CONSTRAINT chk CHECK (id > 0) ",
        &["ENFORCED", "NOT ENFORCED"],
    );
    assert_has("ALTER TABLE users DROP CHECK ", &["chk_users_name"]);
    assert_has(
        "ALTER TABLE users ALTER INDEX idx_users_email ",
        &["VISIBLE", "INVISIBLE"],
    );
    assert_has(
        "ALTER TABLE users ALTER CHECK chk ",
        &["ENFORCED", "NOT ENFORCED"],
    );
    assert_has("ALTER TABLE users ENABLE ", &["KEYS"]);
    assert_has("ALTER TABLE users DISABLE ", &["KEYS"]);
    assert_has("ALTER TABLE users DISCARD ", &["TABLESPACE"]);
    assert_has("ALTER TABLE users IMPORT ", &["TABLESPACE"]);
    assert_has(
        "ALTER TABLE users REBUILD PARTITION ",
        &["ALL", "p0", "p1"],
    );
    assert_has(
        "ALTER TABLE users REPAIR PARTITION ",
        &["ALL", "p0", "p1"],
    );
    assert_has(
        "ALTER TABLE users OPTIMIZE PARTITION ",
        &["ALL", "p0", "p1"],
    );
    assert_has(
        "ALTER TABLE users CHECK PARTITION ",
        &["ALL", "p0", "p1"],
    );
    assert_has(
        "ALTER TABLE users DROP PRIMARY KEY ",
        &["ADD", "ALTER", "MODIFY", "DROP"],
    );
    assert_has(
        "ALTER TABLE users DROP FOREIGN KEY fk_users_orders ",
        &["ADD", "DROP", "MODIFY"],
    );

    // CREATE INDEX / DROP INDEX
    assert_has("CREATE INDEX ix ON users (id) KEY_BLOCK_SIZE ", &["="]);
    assert_has(
        "CREATE INDEX ix ON users (id) USING BTREE ",
        &["KEY_BLOCK_SIZE", "COMMENT", "VISIBLE", "ALGORITHM", "LOCK"],
    );
    assert_has(
        "CREATE INDEX ix ON users (id) SECONDARY_ENGINE_ATTRIBUTE ",
        &["="],
    );
    assert_has(
        "CREATE INDEX ix ON users (id) ENGINE_ATTRIBUTE ",
        &["="],
    );
    assert_has("CREATE FULLTEXT INDEX ft ON users (", &["name", "email"]);
    assert_has(
        "CREATE UNIQUE INDEX ix ON users (email ASC, ",
        &["id", "name", "email"],
    );
    assert_has(
        "CREATE INDEX ix ON users (name(10) ",
        &["ASC", "DESC"],
    );
    assert_has("CREATE INDEX ix ON users ((", &["ABS", "LOWER", "NOW"]);
    assert_has(
        "CREATE INDEX ix ON users (id) ALGORITHM = INPLACE ",
        &["LOCK"],
    );
    assert_has(
        "DROP INDEX idx_users_email ON users ALGORITHM = INPLACE ",
        &["LOCK"],
    );
    assert_has("CREATE VIEW v (a, b) ", &["AS"]);
}

#[test]
fn mysql_routine_admin_sweep_follows_syntax_doc() {
    assert_has("CREATE PROCEDURE p () NOT ", &["DETERMINISTIC"]);
    assert_has("CREATE PROCEDURE p () CONTAINS ", &["SQL"]);
    assert_has("CREATE PROCEDURE p () READS ", &["SQL"]);
    assert_has("CREATE PROCEDURE p () MODIFIES ", &["SQL"]);
    assert_has(
        "CREATE FUNCTION f() RETURNS INT SQL SECURITY ",
        &["DEFINER", "INVOKER"],
    );
    assert_has(
        "ALTER FUNCTION fn_total ",
        &["COMMENT", "LANGUAGE", "DETERMINISTIC", "SQL SECURITY"],
    );
    assert_has(
        "ALTER PROCEDURE sp_rebuild COMMENT 'x' ",
        &["COMMENT", "LANGUAGE", "DETERMINISTIC"],
    );
    assert_has("DROP FUNCTION IF EXISTS ", &["fn_total"]);
    assert_has("SHOW FUNCTION STATUS ", &["LIKE", "WHERE"]);
    assert_has("SHOW PROCEDURE STATUS ", &["LIKE", "WHERE"]);
    assert_has(
        "CREATE TRIGGER trg AFTER DELETE ON users FOR EACH ROW PRECEDES ",
        &["trg_users_ai"],
    );
    assert_has("ALTER EVENT ev_cleanup ON ", &["SCHEDULE"]);
    assert_has("ALTER EVENT ev_cleanup ON SCHEDULE ", &["AT", "EVERY"]);

    // Users / roles / grants
    assert_has(
        "CREATE USER IF NOT EXISTS 'x'@'%' IDENTIFIED BY RANDOM ",
        &["PASSWORD"],
    );
    assert_has(
        "ALTER USER IF EXISTS 'alice'@'%' ",
        &["IDENTIFIED BY", "ACCOUNT LOCK", "REQUIRE"],
    );
    assert_has("RENAME USER 'alice'@'%' ", &["TO"]);
    assert_empty("DROP USER IF EXISTS 'alice'@'%' ");
    assert_has(
        "GRANT ALL PRIVILEGES ON ",
        &["TABLE", "FUNCTION", "PROCEDURE", "*.*"],
    );
    assert_has("GRANT SELECT ON `app`.* ", &["TO"]);
    assert_has("GRANT SELECT ON app.users ", &["TO"]);
    assert_has("REVOKE SELECT ", &["ON", "FROM"]);
    assert_has(
        "GRANT 'report_reader'@'%' TO 'alice'@'%' WITH ",
        &["ADMIN", "GRANT"],
    );
    assert_has(
        "SET DEFAULT ROLE ALL TO ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has("SET DEFAULT ROLE NONE ", &["TO"]);

    // SHOW / EXPLAIN / maintenance
    assert_has("SHOW FULL TABLES ", &["FROM", "IN", "LIKE", "WHERE"]);
    assert_has("SHOW TABLE STATUS ", &["FROM", "LIKE", "WHERE"]);
    assert_has("SHOW TABLE STATUS FROM ", &["app", "shop"]);
    assert_has("SHOW SESSION ", &["VARIABLES", "STATUS"]);
    assert_has("SHOW GLOBAL STATUS ", &["LIKE", "WHERE"]);
    assert_has("SHOW ERRORS ", &["LIMIT"]);
    assert_has("SHOW ENGINE INNODB ", &["STATUS"]);
    assert_has("SHOW KEYS FROM ", &["users", "orders"]);
    assert_has("SHOW CREATE DATABASE ", &["app", "shop"]);
    assert_has("SHOW FUNCTION ", &["STATUS"]);
    assert_has("EXPLAIN TABLE ", &["users", "orders"]);
    assert_has("EXPLAIN ANALYZE TABLE ", &["users", "orders"]);
    assert_has(
        "EXPLAIN UPDATE users SET name = 'x' WHERE ",
        &["id", "email"],
    );
    assert_has("EXPLAIN DELETE FROM users WHERE ", &["id", "email"]);
    assert_has("ANALYZE LOCAL ", &["TABLE"]);
    assert_has(
        "CHECK TABLE users FOR ",
        &["FOR UPGRADE", "QUICK", "EXTENDED"],
    );
    assert_has("CHECKSUM TABLE ", &["users", "orders"]);
    assert_has("OPTIMIZE NO_WRITE_TO_BINLOG ", &["TABLE"]);
    assert_has(
        "REPAIR TABLE users QUICK ",
        &["QUICK", "EXTENDED", "USE_FRM"],
    );
    assert_has("FLUSH PRIVILEGES, ", &["TABLES", "LOGS", "STATUS"]);
    assert_empty("KILL QUERY ");
    assert_has("RESET PERSIST ", &["autocommit", "sql_mode"]);
    assert_has("PURGE MASTER ", &["LOGS"]);
    assert_has(
        "CHANGE REPLICATION SOURCE TO ",
        &["SOURCE_HOST", "SOURCE_PORT", "SOURCE_USER"],
    );
    assert_has("START REPLICA ", &["IO_THREAD", "SQL_THREAD"]);
    assert_has("INSTALL ", &["PLUGIN"]);
    assert_has("UNINSTALL ", &["PLUGIN"]);
}

#[test]
fn mysql_tx_set_program_sweep_follows_syntax_doc() {
    assert_has("START TRANSACTION WITH CONSISTENT ", &["SNAPSHOT"]);
    assert_has(
        "START TRANSACTION READ ONLY, ",
        &["READ WRITE", "READ ONLY", "WITH CONSISTENT SNAPSHOT"],
    );
    assert_has("COMMIT AND CHAIN ", &["NO", "RELEASE"]);
    assert_has(
        "LOCK TABLES users READ LOCAL, ",
        &["users", "orders"],
    );
    assert_has(
        "LOCK TABLES users WRITE, orders AS o ",
        &["READ", "WRITE"],
    );
    assert_has("XA END xid SUSPEND ", &["FOR"]);
    assert_has("XA END xid SUSPEND FOR ", &["MIGRATE"]);
    assert_has("XA COMMIT xid ONE ", &["PHASE"]);
    assert_has("XA RECOVER CONVERT ", &["XID"]);

    assert_has(
        "SET PERSIST_ONLY ",
        &["autocommit", "sql_mode", "time_zone"],
    );
    assert_has("SET GLOBAL TRANSACTION ", &["ISOLATION", "READ"]);
    assert_has(
        "SET NAMES utf8mb4 COLLATE ",
        &["utf8mb4_bin", "utf8mb4_general_ci"],
    );
    assert_has(
        "SET sql_safe_updates = ",
        &["ON", "OFF", "0", "1", "DEFAULT"],
    );
    assert_has("SET @@global.", &["autocommit", "sql_mode"]);

    assert_has(
        "DECLARE CONTINUE HANDLER FOR 1062 ",
        &["SELECT", "SET", "BEGIN"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN IF x THEN SELECT 1; ELSEIF x THEN SELECT 2; ELSE SELECT 3; END ",
        &["IF", "CASE", "LOOP", "WHILE"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN CASE x WHEN 1 THEN SELECT 1; END ",
        &["IF", "CASE", "LOOP", "WHILE"],
    );
    assert_empty("CREATE PROCEDURE p() BEGIN lbl: LOOP LEAVE ");
    assert_has(
        "RESIGNAL SET MESSAGE_TEXT = ",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "GET CURRENT DIAGNOSTICS @a = NUMBER, @b ",
        &["="],
    );
    assert_empty("OPEN ");
    assert_empty("CLOSE cur ");
}

/// 已知缺口：按 MySQL_SYNTAX.md 应当给出的补全。修复后移除 `#[ignore]`。
#[test]
fn mysql_known_syntax_gaps() {
    // G01: 多个索引提示逗号后继续提示索引提示关键字。
    assert_has(
        "SELECT * FROM users USE INDEX FOR ORDER BY (idx_users_email), ",
        &["USE", "IGNORE", "FORCE"],
    );
    assert_absent(
        "SELECT * FROM users USE INDEX FOR ORDER BY (idx_users_email), ",
        &["orders"],
    );

    // G02: INSERT ... AS row_alias，ON DUPLICATE KEY UPDATE 中可通过行别名限定列。
    assert_has(
        "INSERT INTO users VALUES (1, 'a') AS new ON DUPLICATE KEY UPDATE name = new.",
        &["id", "name", "email"],
    );

    // G03: CREATE DEFINER = CURRENT_USER PROCEDURE 之后的例程特征与语句体。
    assert_has(
        "CREATE DEFINER = CURRENT_USER PROCEDURE p () ",
        &["COMMENT", "LANGUAGE", "DETERMINISTIC", "BEGIN", "SELECT"],
    );

    // G04: IF 块内 SELECT 的 WHERE 仍应识别为 where 子句并补全列。
    assert_clause("CREATE PROCEDURE p() BEGIN IF v THEN SELECT * FROM users WHERE ", "where");

    // G05: CASE 分支内 SELECT 的 WHERE 应补全列。
    assert_has(
        "CREATE PROCEDURE p() BEGIN CASE x WHEN 1 THEN SELECT * FROM users WHERE ",
        &["id", "name", "email"],
    );

    // G06: 带修饰符的 UPDATE SET 应补全列名。
    assert_has(
        "UPDATE LOW_PRIORITY IGNORE users SET ",
        &["id", "name", "email"],
    );

    // G07: 聚合函数 DISTINCT 参数应补全列名/表达式。
    assert_has("SELECT COUNT(DISTINCT ", &["id", "name", "email"]);

    // G08: 分号后的第二条语句仍应识别 WHERE 子句。
    assert_clause("SET @x = 1; SELECT * FROM users WHERE ", "where");

    // G09: 反引号库限定名后的 WHERE 仍应识别为 where 子句。
    assert_clause("SELECT * FROM `app`.`users` WHERE ", "where");

    // G10: WHILE 块 END 之后应提示 WHILE 闭合，而不是再次 DO。
    assert_has(
        "CREATE PROCEDURE p() BEGIN WHILE x DO END ",
        &["WHILE"],
    );
    assert_absent(
        "CREATE PROCEDURE p() BEGIN WHILE x DO END ",
        &["DO"],
    );
}

#[test]
fn mysql_audit_supported_features_follow_syntax_doc() {
    // 5.2 表选项值域与选项续接
    assert_has(
        "CREATE TABLE users (id INT) PACK_KEYS = ",
        &["DEFAULT", "0", "1"],
    );
    assert_has("CREATE TABLE users (id INT) CHECKSUM = ", &["0", "1"]);
    assert_has(
        "CREATE TABLE users (id INT) INSERT_METHOD = ",
        &["NO", "FIRST", "LAST"],
    );
    assert_has(
        "CREATE TABLE users (id INT) STATS_PERSISTENT = ",
        &["DEFAULT", "0", "1"],
    );
    assert_has(
        "CREATE TABLE users (id INT) ENGINE = InnoDB ",
        &["KEY_BLOCK_SIZE", "COMPRESSION", "PACK_KEYS", "TABLESPACE"],
    );
    assert_has(
        "CREATE TABLE users (id INT, CHECK (id > 0) ",
        &["ENFORCED", "NOT ENFORCED"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) ALGORITHM = ",
        &["DEFAULT", "1", "2"],
    );

    // 5.3 ALTER TABLE 的约束、重命名、次要引擎与 FORCE
    assert_has(
        "ALTER TABLE users ADD CONSTRAINT pk PRIMARY KEY (",
        &["id", "email"],
    );
    assert_has(
        "ALTER TABLE users DROP CONSTRAINT ",
        &["chk_users_name", "fk_users_orders"],
    );
    assert_has(
        "ALTER TABLE users RENAME COLUMN name TO name2 ",
        &["ADD", "ALTER", "DROP"],
    );
    assert_has(
        "ALTER TABLE users SECONDARY_ENGINE = ",
        &["InnoDB", "MyISAM"],
    );
    assert_has(
        "ALTER TABLE users FORCE ",
        &["ADD", "DROP", "MODIFY"],
    );

    // 5.5 视图头组合与删除尾项
    assert_has(
        "CREATE OR REPLACE ALGORITHM = MERGE ",
        &["DEFINER", "SQL SECURITY", "VIEW"],
    );
    assert_has(
        "ALTER ALGORITHM = MERGE ",
        &["DEFINER", "SQL SECURITY", "VIEW"],
    );
    assert_has(
        "CREATE OR REPLACE DEFINER = CURRENT_USER ",
        &["SQL SECURITY", "VIEW"],
    );
    assert_has("ALTER VIEW v_users ", &["AS", "("]);
    assert_has("DROP VIEW users ", &["RESTRICT", "CASCADE"]);

    // 5.6 例程特征
    assert_has("CREATE PROCEDURE p() SQL ", &["SECURITY"]);
    assert_has("CREATE PROCEDURE p() NO ", &["SQL"]);
    assert_empty("CREATE PROCEDURE IF NOT EXISTS ");
    assert_empty("CREATE TRIGGER IF NOT EXISTS ");
    assert_empty("CREATE EVENT IF NOT EXISTS ");

    // 5.8 事件周期与 ALTER EVENT
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 ",
        &[
            "MICROSECOND",
            "SECOND",
            "MINUTE",
            "HOUR",
            "DAY",
            "WEEK",
            "MONTH",
            "QUARTER",
            "YEAR",
            "YEAR_MONTH",
        ],
    );
    assert_has(
        "ALTER EVENT ev ",
        &["ON SCHEDULE", "ON COMPLETION", "ENABLE", "DISABLE", "COMMENT", "DO"],
    );
    assert_has("ALTER EVENT ev DISABLE ", &["ON", "REPLICA"]);

    // 9 SHOW / EXPLAIN 与杂项管理
    assert_has("SHOW CREATE VIEW ", &["v_users"]);
    assert_has("SHOW CREATE FUNCTION ", &["fn_total"]);
    assert_has("SHOW CREATE TRIGGER ", &["trg_users_ai"]);
    assert_has("EXPLAIN REPLACE INTO users (", &["id", "name", "email"]);
    assert_empty("EXPLAIN FOR CONNECTION ");
    assert_empty("SHOW WARNINGS LIMIT ");
    assert_has(
        "FLUSH NO_WRITE_TO_BINLOG ",
        &["PRIVILEGES", "TABLES", "LOGS", "STATUS"],
    );
    assert_has(
        "FLUSH LOCAL ",
        &["PRIVILEGES", "TABLES", "LOGS", "STATUS"],
    );
    assert_has(
        "CHANGE MASTER TO ",
        &["MASTER_HOST", "SOURCE_HOST"],
    );
    assert_has("IMPORT ", &["TABLE"]);
    assert_empty("RESTART ");
    assert_empty("SHUTDOWN ");
    assert_empty("HELP ");
    assert_empty("DELIMITER ");
    assert_has("DESC users ", &["id", "name", "email"]);
    assert_empty("DESC users name ");

    // 3.1 / 3.5 查询与 CTE 已实现入口
    assert_has("WITH ", &["RECURSIVE"]);
    assert_has(
        "SELECT * FROM users FOR UPDATE OF users, orders ",
        &["NOWAIT", "SKIP LOCKED"],
    );
    assert_has(
        "SELECT * FROM users PARTITION (p0, ",
        &["p0", "p1"],
    );
    assert_has(
        "SELECT * FROM users UNION DISTINCT ",
        &["SELECT", "TABLE", "VALUES", "("],
    );
    assert_empty("SELECT * FROM users INTO @x ");
    assert_has(
        "SELECT * FROM JSON_TABLE(profile, '$.x' COLUMNS (item_id INT PATH '$.id' DEFAULT '' ON ",
        &["EMPTY", "ERROR"],
    );
}

/// 审计新增缺口：按 MySQL_SYNTAX.md 应当给出的补全。修复后移除 `#[ignore]`。
#[test]
fn mysql_audit_known_gaps() {
    // 表选项首层应包含文档列出的全部选项。
    assert_has(
        "CREATE TABLE users (id INT) ",
        &[
            "KEY_BLOCK_SIZE",
            "COMPRESSION",
            "DATA DIRECTORY",
            "INDEX DIRECTORY",
            "ENCRYPTION",
            "STATS_AUTO_RECALC",
            "STATS_PERSISTENT",
            "STATS_SAMPLE_PAGES",
            "AVG_ROW_LENGTH",
            "MAX_ROWS",
            "MIN_ROWS",
            "PACK_KEYS",
            "DELAY_KEY_WRITE",
            "CHECKSUM",
            "INSERT_METHOD",
            "UNION",
            "TABLESPACE",
            "ENGINE_ATTRIBUTE",
            "SECONDARY_ENGINE_ATTRIBUTE",
        ],
    );

    // 表选项值域：COMPRESSION / DELAY_KEY_WRITE / STATS_SAMPLE_PAGES。
    assert_has(
        "CREATE TABLE users (id INT) COMPRESSION = ",
        &["'ZLIB'", "'LZ4'", "'NONE'"],
    );
    assert_has("CREATE TABLE users (id INT) DELAY_KEY_WRITE = ", &["0", "1"]);
    assert_has(
        "CREATE TABLE users (id INT) STATS_SAMPLE_PAGES = ",
        &["DEFAULT", "0", "1"],
    );

    // 子分区定义后应补全分区定义选项。
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) SUBPARTITION BY HASH (id) SUBPARTITIONS 2 (PARTITION p0 ",
        &["VALUES", "ENGINE", "COMMENT"],
    );

    // 列级权限列表应补全列名。
    assert_has("GRANT SELECT (id, ", &["name", "email"]);

    // IMPORT TABLE 后应进入 FROM。
    assert_has("IMPORT TABLE users ", &["FROM"]);

    // CLONE 后应提示 LOCAL / INSTANCE。
    assert_has("CLONE ", &["LOCAL", "INSTANCE"]);

    // SHOW 日志事件应支持 IN / FROM / LIMIT。
    assert_has("SHOW BINLOG EVENTS ", &["IN", "FROM", "LIMIT"]);
    assert_has("SHOW RELAYLOG EVENTS ", &["IN", "FROM", "LIMIT"]);

    // 非 EXISTS 子查询开头应可补全 SELECT。
    assert_has("SELECT * FROM users WHERE id IN (", &["SELECT"]);
    assert_has("SELECT * FROM users WHERE id = ANY (", &["SELECT"]);
    assert_has("SELECT (SELECT ", &["SELECT"]);

    // GROUP BY ... WITH ROLLUP 后仍可继续 HAVING。
    assert_has(
        "SELECT * FROM users GROUP BY id WITH ROLLUP ",
        &["HAVING"],
    );

    // 窗口定义中的排序与帧子句。
    assert_has(
        "SELECT * FROM users WINDOW w AS (ORDER BY id ",
        &["ASC", "DESC", "ROWS", "RANGE"],
    );
    assert_has(
        "SELECT ROW_NUMBER() OVER (ORDER BY id ",
        &["ASC", "DESC", "ROWS", "RANGE"],
    );

    // UPDATE 修饰符后的 SET 列补全。
    assert_has(
        "UPDATE LOW_PRIORITY users SET ",
        &["id", "name", "email"],
    );
    assert_has("UPDATE IGNORE users SET ", &["id", "name", "email"]);

    // LOAD XML 行标识之后的选项。
    assert_has(
        "LOAD XML INFILE 'x' INTO TABLE users ROWS IDENTIFIED BY '<x>' ",
        &["(", "SET"],
    );
    assert_absent(
        "LOAD XML INFILE 'x' INTO TABLE users ROWS IDENTIFIED BY '<x>' ",
        &["REPLACE", "IGNORE", "INTO", "FIELDS"],
    );

    // ALTER TABLE 末尾已完成的独立选项不应再回落到 ALTER TABLE 起始选项。
    for sql in [
        "ALTER TABLE users DISCARD TABLESPACE ",
        "ALTER TABLE users IMPORT TABLESPACE ",
        "ALTER TABLE users SECONDARY_LOAD ",
        "ALTER TABLE users SECONDARY_UNLOAD ",
    ] {
        assert_absent(sql, &["ADD", "DROP", "MODIFY"]);
    }

    // SHOW FULL COLUMNS 支持可选的 FROM/IN 库限定。
    assert_has("SHOW FULL COLUMNS FROM users ", &["FROM", "IN", "LIKE", "WHERE"]);

    // STOP REPLICA 线程选项。
    assert_has("STOP REPLICA ", &["IO_THREAD", "SQL_THREAD"]);

    // 事件选项 ENABLE/DISABLE 后仍可继续 COMMENT / DO。
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY ENABLE ",
        &["COMMENT", "DO"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY DISABLE ",
        &["COMMENT", "DO"],
    );
    assert_has("ALTER EVENT ev ENABLE ", &["COMMENT", "DO"]);

    // 存储程序中循环/匿名块结束后的语句体续接。
    for sql in [
        "CREATE PROCEDURE p() BEGIN LOOP SELECT 1; END LOOP ",
        "CREATE PROCEDURE p() BEGIN WHILE x DO SELECT 1; END WHILE ",
        "CREATE PROCEDURE p() BEGIN REPEAT SELECT 1; UNTIL x END REPEAT ",
    ] {
        assert_has(sql, &["SELECT", "SET"]);
    }

    // 带括号/ODBC 转义的表引用后 WHERE 仍是 where 子句。
    assert_clause("SELECT * FROM (users JOIN orders ON users.id = orders.user_id) WHERE ", "where");
    assert_clause("SELECT * FROM { OJ users LEFT OUTER JOIN orders ON users.id = orders.user_id } WHERE ", "where");
}

/// 审计新增缺口：MySQL_SYNTAX.md 第 12 节 MariaDB 语法差异。修复后移除 `#[ignore]`。
#[test]
fn mariadb_syntax_audit_gaps() {
    let m = Dialect::MariaDb;
    assert_has_dialect(
        m,
        "CREATE OR REPLACE ",
        &["TABLE", "PROCEDURE", "FUNCTION", "TRIGGER", "VIEW"],
    );
    assert_has_dialect(m, "REPLACE INTO users (id) VALUES (1) ", &["RETURNING"]);
    assert_has_dialect(m, "REPLACE INTO users SET id = 1 ", &["RETURNING"]);
    assert_has_dialect(m, "DELETE FROM users WHERE id = 1 ", &["RETURNING"]);
    assert_has_dialect(
        m,
        "CREATE SEQUENCE seq1 ",
        &[
            "AS",
            "START",
            "INCREMENT",
            "MINVALUE",
            "MAXVALUE",
            "CYCLE",
            "CACHE",
        ],
    );
    assert_has_dialect(
        m,
        "CREATE OR REPLACE SEQUENCE seq1 ",
        &["AS", "START", "INCREMENT", "MINVALUE", "MAXVALUE", "CYCLE", "CACHE"],
    );
    assert_has_dialect(m, "CREATE SEQUENCE seq1 AS ", &["INT", "BIGINT"]);
    assert_has_dialect(
        m,
        "CREATE SEQUENCE seq1 NO ",
        &["MINVALUE", "MAXVALUE", "CYCLE", "CACHE"],
    );
    assert_has_dialect(
        m,
        "CREATE SEQUENCE seq1 START WITH 1 ",
        &["INCREMENT", "MINVALUE", "MAXVALUE", "CYCLE", "CACHE"],
    );
    assert_has_dialect(
        m,
        "CREATE SEQUENCE seq1 INCREMENT BY 1 ",
        &["START", "MINVALUE", "MAXVALUE", "CYCLE", "CACHE"],
    );
    assert_absent_dialect(m, "SELECT NEXT VALUE FOR ", &["ABS", "COUNT"]);
    assert_absent_dialect(m, "SELECT PREVIOUS VALUE FOR ", &["ABS", "COUNT"]);
    assert_has_dialect(
        m,
        "CREATE PROCEDURE p(IN id INT ",
        &["DEFAULT"],
    );
    assert_has_dialect(
        m,
        "CREATE PROCEDURE p(IN id INT DEFAULT ",
        &["NOW", "CONCAT"],
    );
    assert_has_dialect(
        m,
        "CREATE PROCEDURE p() BEGIN FOR i IN 1..10 DO SELECT 1; END ",
        &["FOR"],
    );
    assert_has_dialect(
        m,
        "CREATE PROCEDURE p() BEGIN FOR i IN 1..10 DO SELECT 1; END FOR ",
        &["SELECT", "SET", "FOR"],
    );
    assert_has_dialect(
        m,
        "BEGIN NOT ATOMIC ",
        &["SELECT", "SET", "BEGIN"],
    );
    assert_absent_dialect(
        m,
        "BEGIN NOT ATOMIC SELECT 1; END ",
        &["IF", "CASE", "LOOP", "REPEAT", "WHILE"],
    );
    assert_has_dialect(
        m,
        "CREATE TABLE users (id INT) WITH SYSTEM ",
        &["VERSIONING"],
    );
    assert_absent_dialect(
        m,
        "CREATE TABLE users (id INT) WITH SYSTEM VERSIONING ",
        &["AS"],
    );
    assert_has_dialect(
        m,
        "ALTER TABLE users ALTER INDEX idx_users_email ",
        &["VISIBLE", "INVISIBLE", "IGNORED"],
    );
    assert_has_dialect(
        m,
        "ALTER TABLE users ALTER INDEX idx_users_email NOT ",
        &["IGNORED"],
    );
    assert_has_dialect(
        m,
        "ANALYZE FORMAT = JSON SELECT * FROM users WHERE ",
        &["id", "email"],
    );
    assert_has_dialect(m, "ANALYZE FORMAT=JSON ", &["SELECT"]);
}

#[test]
fn mariadb_supported_syntax_follows_doc() {
    let m = Dialect::MariaDb;
    assert_has_dialect(m, "CREATE OR REPLACE TABLE users (", &["PRIMARY", "UNIQUE"]);
    assert_has_dialect(
        m,
        "CREATE OR REPLACE PROCEDURE p () ",
        &["BEGIN", "COMMENT"],
    );
    assert_has_dialect(
        m,
        "CREATE OR REPLACE FUNCTION f() RETURNS INT ",
        &["BEGIN", "RETURN"],
    );
    assert_has_dialect(
        m,
        "CREATE OR REPLACE TRIGGER trg BEFORE INSERT ON users FOR EACH ROW ",
        &["BEGIN", "SELECT"],
    );
    assert_has_dialect(m, "INSERT INTO users (id) VALUES (1) ", &["RETURNING"]);
    assert_has_dialect(
        m,
        "CREATE PROCEDURE p(IN id INT DEFAULT 0, ",
        &["IN", "OUT", "INOUT"],
    );
    assert_has_dialect(
        m,
        "CREATE PROCEDURE p() BEGIN FOR i IN 1..10 DO ",
        &["SELECT", "SET"],
    );
}

#[test]
fn mysql_extra_query_dml_sweep_follows_syntax_doc() {
    assert_has(
        "SELECT ",
        &[
            "GROUP_CONCAT",
            "STDDEV",
            "BIT_AND",
            "JSON_ARRAYAGG",
            "ROW_NUMBER",
            "RANK",
            "LAG",
            "FIRST_VALUE",
            "CONCAT_WS",
            "SUBSTRING",
            "LEFT",
            "LPAD",
            "REGEXP_LIKE",
            "FIND_IN_SET",
            "DATE_FORMAT",
            "STR_TO_DATE",
            "TIMESTAMPDIFF",
            "FROM_UNIXTIME",
            "CEIL",
            "FLOOR",
            "ROUND",
            "POW",
            "RAND",
            "IFNULL",
            "NULLIF",
            "COALESCE",
            "CAST",
            "CONVERT",
            "JSON_EXTRACT",
            "JSON_OBJECT",
            "JSON_TABLE",
            "DATABASE",
            "VERSION",
            "UUID",
            "ST_GeomFromText",
            "ST_Distance",
        ],
    );
    assert_has("SELECT HIGH_PRIORITY ", &["ABS", "NOW"]);
    assert_has("SELECT SQL_NO_CACHE ", &["ABS", "NOW"]);
    assert_has(
        "SELECT SQL_CALC_FOUND_ROWS * FROM users WHERE ",
        &["id", "name"],
    );
    assert_has("SELECT * FROM users WHERE id IS NOT ", &["NULL"]);
    assert_has(
        "SELECT * FROM users WHERE id BETWEEN 1 AND ",
        &["id", "name"],
    );
    assert_has("SELECT * FROM users WHERE name REGEXP ", &["id", "NOW"]);
    assert_has("SELECT * FROM users WHERE id <=> ", &["id", "NOW"]);
    assert_has(
        "SELECT * FROM users WHERE EXISTS (SELECT 1 FROM orders WHERE ",
        &["id", "amount"],
    );
    assert_has(
        "SELECT * FROM users UNION SELECT * FROM orders ORDER BY ",
        &["id", "amount"],
    );
    assert_has(
        "SELECT * FROM users INTERSECT SELECT * FROM orders ORDER BY ",
        &["id", "amount"],
    );
    assert_has(
        "WITH cte AS (SELECT id FROM users) DELETE FROM users WHERE ",
        &["id", "name"],
    );
    assert_has(
        "WITH cte AS (SELECT id FROM users) UPDATE users SET ",
        &["id", "name"],
    );
    assert_has(
        "WITH cte AS (SELECT id FROM users) INSERT INTO orders (user_id) SELECT ",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM users JOIN orders USING (id) ",
        &["WHERE", "JOIN"],
    );
    assert_has(
        "SELECT * FROM users NATURAL LEFT OUTER JOIN orders ",
        &["WHERE", "JOIN"],
    );
    assert_has(
        "SELECT * FROM users FORCE INDEX FOR ORDER BY (",
        &["PRIMARY", "idx_users_email"],
    );
    assert_has(
        "SELECT * FROM users JOIN orders USE INDEX (idx_users_email) ON ",
        &["id", "amount"],
    );
    assert_has(
        "SELECT * FROM users GROUP BY id WITH ROLLUP HAVING ",
        &["id", "COUNT"],
    );
    assert_has(
        "SELECT * FROM users WHERE addtime > DATE_SUB(NOW(), INTERVAL 1 ",
        &["DAY", "MONTH"],
    );
    assert_has("REPLACE INTO users (id) SELECT ", &["id", "name"]);
    assert_has(
        "DELETE users, orders FROM users JOIN orders ON users.id = orders.user_id WHERE ",
        &["id", "amount"],
    );
    assert_has(
        "DELETE FROM users USING users JOIN orders ON users.id = orders.user_id ",
        &["WHERE"],
    );
    assert_has(
        "LOAD DATA INFILE 'x' INTO TABLE users FIELDS TERMINATED BY ',' ",
        &["LINES", "IGNORE", "SET"],
    );
    assert_has(
        "LOAD DATA INFILE 'x' INTO TABLE users FIELDS ENCLOSED BY '\"' ",
        &["LINES", "IGNORE", "SET"],
    );
    assert_has(
        "LOAD DATA INFILE 'x' INTO TABLE users LINES TERMINATED BY '\\n' ",
        &["LINES", "IGNORE", "SET"],
    );
    assert_has(
        "LOAD DATA INFILE 'x' INTO TABLE users IGNORE 1 LINES (id, ",
        &["name", "email"],
    );
    assert_has(
        "LOAD DATA INFILE 'x' INTO TABLE users SET id = ",
        &["NOW", "CONCAT"],
    );
    assert_has("DO NOW(), ", &["NOW", "CONCAT"]);
}

#[test]
fn mysql_extra_ddl_sweep_follows_syntax_doc() {
    assert_has(
        "CREATE DATABASE app2 ",
        &["CHARACTER SET", "COLLATE", "ENCRYPTION"],
    );
    assert_has(
        "CREATE SCHEMA app2 ",
        &["CHARACTER SET", "COLLATE", "ENCRYPTION"],
    );
    assert_has(
        "CREATE DATABASE app2 CHARACTER SET ",
        &["utf8mb4", "latin1"],
    );
    assert_has("ALTER DATABASE app CHARACTER SET ", &["utf8mb4", "latin1"]);
    assert_has("ALTER DATABASE app COLLATE ", &["utf8mb4_0900_ai_ci"]);
    assert_has("ALTER DATABASE app READ ONLY = ", &["DEFAULT", "0", "1"]);

    assert_has(
        "CREATE TABLE users (id ",
        &[
            "TINYINT",
            "SMALLINT",
            "MEDIUMINT",
            "INT",
            "BIGINT",
            "DECIMAL",
            "FLOAT",
            "DOUBLE",
            "BIT",
            "DATE",
            "DATETIME",
            "TIMESTAMP",
            "TIME",
            "YEAR",
            "CHAR",
            "VARCHAR",
            "BINARY",
            "VARBINARY",
            "TINYBLOB",
            "BLOB",
            "MEDIUMBLOB",
            "LONGBLOB",
            "TINYTEXT",
            "TEXT",
            "MEDIUMTEXT",
            "LONGTEXT",
            "ENUM",
            "SET",
            "JSON",
            "GEOMETRY",
            "POINT",
            "LINESTRING",
            "POLYGON",
            "MULTIPOINT",
            "MULTILINESTRING",
            "MULTIPOLYGON",
            "GEOMETRYCOLLECTION",
        ],
    );
    assert_has("CREATE TABLE users (id INT) CHARSET = ", &["utf8mb4"]);
    assert_has(
        "CREATE TABLE users (id INT) ENGINE = InnoDB DEFAULT CHARSET = utf8mb4 ",
        &["COLLATE", "COMMENT"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY KEY () ALGORITHM = ",
        &["1", "2"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY LIST COLUMNS (id) (",
        &["PARTITION"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY RANGE COLUMNS (id) (",
        &["PARTITION"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) SUBPARTITION BY KEY (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS THAN (10), PARTITION p1 VALUES LESS THAN MAXVALUE, ",
        &["PARTITION"],
    );
    assert_has(
        "CREATE TABLE users (id INT, CONSTRAINT pk ",
        &["PRIMARY KEY", "UNIQUE", "FOREIGN KEY", "CHECK"],
    );
    assert_has(
        "CREATE TABLE users (id INT, CONSTRAINT pk PRIMARY KEY (id) ",
        &["USING", "KEY_BLOCK_SIZE", "COMMENT", "VISIBLE"],
    );
    assert_has(
        "CREATE TABLE users (id INT, KEY idx (id) USING ",
        &["BTREE", "HASH"],
    );
    assert_has(
        "CREATE TABLE users (id INT, INDEX (id) ",
        &["USING", "COMMENT", "VISIBLE"],
    );
    assert_has(
        "CREATE TABLE users (id INT, UNIQUE (id) ",
        &["USING", "COMMENT", "VISIBLE"],
    );
    assert_has("CREATE TABLE users (id INT INVISIBLE ", &["NOT", "DEFAULT"]);
    assert_has(
        "CREATE TABLE users (id INT CHECK (id > 0) ENFORCED ",
        &["NOT", "DEFAULT"],
    );
    assert_has(
        "CREATE TABLE users (id INT GENERATED ALWAYS AS (id + 1) VIRTUAL ",
        &["NOT", "DEFAULT", "UNIQUE", "COMMENT"],
    );
    assert_has(
        "CREATE TABLE users (id INT GENERATED ALWAYS AS (id + 1) STORED NOT NULL ",
        &["UNIQUE", "COMMENT", "DEFAULT"],
    );
    assert_has("CREATE TEMPORARY TABLE new_users LIKE ", &["users", "orders"]);
    assert_has(
        "CREATE TABLE users (id INT, FOREIGN KEY (id) REFERENCES orders (id) ON UPDATE SET ",
        &["NULL", "DEFAULT"],
    );
    assert_has(
        "CREATE TABLE users (id INT, FOREIGN KEY (id) REFERENCES orders (id) ON DELETE CASCADE ON ",
        &["UPDATE"],
    );

    assert_has("ALTER TABLE users ENABLE KEYS ", &["ADD", "DROP", "MODIFY"]);
    assert_has("ALTER TABLE users DISABLE KEYS ", &["ADD", "DROP", "MODIFY"]);
    assert_has(
        "ALTER TABLE users ADD UNIQUE KEY uk (id) ",
        &["USING", "COMMENT", "VISIBLE"],
    );
    assert_has(
        "ALTER TABLE users ADD FULLTEXT INDEX ft (name) ",
        &["WITH", "COMMENT", "VISIBLE"],
    );
    assert_has(
        "ALTER TABLE users ADD SPATIAL INDEX sp (name) ",
        &["USING", "COMMENT", "VISIBLE"],
    );
    assert_has(
        "ALTER TABLE users TRUNCATE PARTITION ALL ",
        &["ADD", "DROP", "MODIFY"],
    );
    assert_has(
        "ALTER TABLE users DROP CONSTRAINT fk_users_orders ",
        &["ADD", "DROP", "MODIFY"],
    );
    assert_has(
        "ALTER TABLE users ADD COLUMN age INT DEFAULT ",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "ALTER TABLE users ADD COLUMN age INT NOT NULL DEFAULT 0 ",
        &["AFTER", "FIRST", "COMMENT"],
    );
    assert_has(
        "ALTER TABLE users ADD COLUMN (a INT, b INT) ",
        &["FIRST", "AFTER"],
    );
    assert_has(
        "ALTER TABLE users RENAME COLUMN name TO name2 ",
        &["ADD", "DROP", "MODIFY"],
    );
    assert_has(
        "ALTER TABLE users ALGORITHM = INPLACE, LOCK = NONE ",
        &["ADD", "DROP", "MODIFY"],
    );
    assert_has(
        "ALTER TABLE users ENGINE = InnoDB ",
        &["ADD", "DROP", "MODIFY"],
    );

    assert_has(
        "CREATE INDEX ix ON users (id) COMMENT 'x' ",
        &["USING", "KEY_BLOCK_SIZE", "VISIBLE", "ALGORITHM", "LOCK"],
    );
    assert_has(
        "CREATE INDEX ix ON users (id) VISIBLE ",
        &["KEY_BLOCK_SIZE", "COMMENT", "ALGORITHM", "LOCK"],
    );
    assert_has(
        "CREATE INDEX ix ON users (id) ALGORITHM = INPLACE, ",
        &["ALGORITHM", "LOCK"],
    );
    assert_has(
        "CREATE INDEX ix ON users (id) LOCK = NONE ",
        &["ALGORITHM", "LOCK"],
    );
    assert_has(
        "CREATE FULLTEXT INDEX ft ON users (name) WITH PARSER ngram ",
        &["COMMENT", "VISIBLE", "ALGORITHM"],
    );
    assert_has("CREATE SPATIAL INDEX sp ON users (name) ", &["USING", "COMMENT", "VISIBLE"]);
    assert_has(
        "CREATE INDEX ix ON users ((LOWER(name)), ",
        &["id", "name", "email"],
    );
    assert_has(
        "CREATE INDEX ix ON users (name ASC, email DESC) ",
        &["ALGORITHM", "LOCK"],
    );
    assert_has(
        "ALTER TABLE users RENAME INDEX idx_users_email TO idx2 ",
        &["ADD", "DROP", "MODIFY"],
    );
    assert_has(
        "DROP INDEX idx_users_email ON users ALGORITHM = INPLACE, ",
        &["ALGORITHM", "LOCK"],
    );
    assert_has(
        "CREATE VIEW v AS SELECT * FROM users WITH LOCAL ",
        &["CHECK"],
    );
    assert_has(
        "CREATE OR REPLACE VIEW v AS SELECT * FROM users WHERE ",
        &["id", "name"],
    );
}

#[test]
fn mysql_extra_program_admin_sweep_follows_syntax_doc() {
    assert_has(
        "CREATE PROCEDURE p() BEGIN ",
        &["SELECT", "SET", "DECLARE"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN SELECT * FROM users ",
        &["WHERE", "ORDER BY", "LIMIT"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN SELECT * FROM users WHERE id = 1 ",
        &["AND", "OR"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN CASE x WHEN 1 THEN SELECT 1; ELSE ",
        &["SELECT", "SET"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN LOOP ",
        &["SELECT", "SET", "BEGIN"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN WHILE x DO ",
        &["SELECT", "SET", "BEGIN"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN REPEAT ",
        &["SELECT", "SET", "BEGIN"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN REPEAT SELECT 1; UNTIL ",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN DECLARE cond CONDITION FOR ",
        &["SQLSTATE"],
    );
    assert_has(
        "DECLARE CONTINUE HANDLER FOR 1062, ",
        &["SQLSTATE", "SQLWARNING", "NOT FOUND"],
    );
    assert_has(
        "RESIGNAL SQLSTATE '45000' ",
        &["SET"],
    );
    assert_has(
        "RESIGNAL SQLSTATE '45000' SET ",
        &["MESSAGE_TEXT", "MYSQL_ERRNO"],
    );
    assert_has(
        "GET CURRENT DIAGNOSTICS CONDITION 1 @a ",
        &["="],
    );
    assert_has(
        "GET CURRENT DIAGNOSTICS CONDITION 1 @a = ",
        &["NUMBER", "MESSAGE_TEXT"],
    );
    assert_has(
        "CREATE TRIGGER trg BEFORE INSERT ON users FOR EACH ROW ",
        &["BEGIN", "SELECT"],
    );
    assert_has(
        "CREATE TRIGGER trg AFTER UPDATE ON users FOR EACH ROW BEGIN ",
        &["SELECT", "SET", "BEGIN"],
    );
    assert_has(
        "CREATE FUNCTION f(a INT) RETURNS INT DETERMINISTIC ",
        &["RETURN", "BEGIN"],
    );
    assert_has(
        "CREATE FUNCTION f(a INT) RETURNS INT READS SQL DATA ",
        &["RETURN", "BEGIN"],
    );
    assert_has(
        "CREATE FUNCTION f(a INT) RETURNS INT MODIFIES SQL DATA ",
        &["RETURN", "BEGIN"],
    );
    assert_has(
        "CREATE PROCEDURE p() LANGUAGE SQL ",
        &["COMMENT", "DETERMINISTIC", "BEGIN"],
    );
    assert_has(
        "CREATE PROCEDURE p() COMMENT 'x' ",
        &["LANGUAGE", "DETERMINISTIC", "BEGIN"],
    );
    assert_has(
        "CREATE PROCEDURE p() SQL SECURITY ",
        &["DEFINER", "INVOKER"],
    );

    assert_has(
        "CREATE EVENT ev ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 ",
        &["DAY", "HOUR"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 ",
        &[
            "MICROSECOND",
            "SECOND",
            "MINUTE",
            "HOUR",
            "DAY",
            "WEEK",
            "MONTH",
            "QUARTER",
            "YEAR",
            "YEAR_MONTH",
            "DAY_HOUR",
            "DAY_MINUTE",
            "DAY_SECOND",
            "HOUR_MINUTE",
            "HOUR_SECOND",
            "MINUTE_SECOND",
        ],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY ON COMPLETION NOT ",
        &["PRESERVE"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY ON COMPLETION PRESERVE ",
        &["ENABLE", "DISABLE", "COMMENT", "DO"],
    );
    assert_has(
        "ALTER EVENT ev ON SCHEDULE EVERY 1 ",
        &["DAY", "HOUR", "MONTH"],
    );
    assert_has("ALTER EVENT ev ON COMPLETION ", &["NOT", "PRESERVE"]);
    assert_has(
        "ALTER EVENT ev COMMENT 'x' ",
        &["ON SCHEDULE", "ENABLE", "DISABLE", "DO"],
    );
    assert_has("ALTER EVENT ev DO ", &["SELECT", "INSERT", "SET"]);

    assert_has(
        "CREATE USER 'u'@'%' IDENTIFIED BY 'x' ",
        &["REQUIRE", "PASSWORD", "ACCOUNT"],
    );
    assert_has(
        "CREATE USER 'u'@'%' IDENTIFIED WITH mysql_native_password ",
        &["BY", "AS"],
    );
    assert_has(
        "ALTER USER 'u'@'%' PASSWORD EXPIRE ",
        &["DEFAULT", "INTERVAL", "NEVER"],
    );
    assert_has(
        "ALTER USER 'u'@'%' REQUIRE ",
        &["NONE", "SSL", "X509", "CIPHER", "ISSUER", "SUBJECT"],
    );
    assert_has(
        "DROP USER 'alice'@'%', ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has(
        "GRANT SELECT (id, name) ON users TO ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has("GRANT SELECT ON TABLE app.users TO ", &["'alice'@'%'"]);
    assert_has("GRANT ALL ON *.* TO ", &["'alice'@'%'"]);
    assert_has("GRANT ALL PRIVILEGES ON *.* TO ", &["'alice'@'%'"]);
    assert_has(
        "GRANT SELECT ON users TO 'alice'@'%', ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has("REVOKE 'report_reader'@'%' FROM ", &["'alice'@'%'"]);
    assert_has("SET PASSWORD FOR 'alice'@'%' = ", &["PASSWORD"]);
    assert_has("SET GLOBAL TRANSACTION READ ", &["WRITE", "ONLY"]);
    assert_has("SET foreign_key_checks = ", &["ON", "OFF"]);
    assert_has(
        "SET transaction_isolation = ",
        &["READ COMMITTED", "REPEATABLE READ"],
    );
    assert_has(
        "START TRANSACTION READ WRITE, ",
        &["READ WRITE", "READ ONLY", "WITH CONSISTENT SNAPSHOT"],
    );
    assert_has("ROLLBACK WORK ", &["AND", "NO", "RELEASE"]);
    assert_has("XA START xid ", &["JOIN", "RESUME"]);
    assert_has("XA END xid ", &["SUSPEND"]);
    assert_has("XA COMMIT xid ", &["ONE"]);

    assert_has("SHOW DATABASES ", &["LIKE", "WHERE"]);
    assert_has("SHOW SCHEMAS ", &["LIKE", "WHERE"]);
    assert_has(
        "SHOW EXTENDED FULL FIELDS FROM users ",
        &["LIKE", "WHERE"],
    );
    assert_has("SHOW CREATE SCHEMA ", &["app", "shop"]);
    assert_has("SHOW INDEX FROM users ", &["WHERE"]);
    assert_has("SHOW INDEXES IN users ", &["WHERE"]);
    assert_has("SHOW TRIGGERS ", &["FROM", "IN", "LIKE", "WHERE"]);
    assert_has("SHOW TRIGGERS FROM ", &["app", "shop"]);
    assert_has("SHOW EVENTS ", &["FROM", "IN", "LIKE", "WHERE"]);
    assert_has("SHOW EVENTS FROM ", &["app", "shop"]);
    assert_has("SHOW EVENTS WHERE ", &["Db", "Name"]);
    assert_has("SHOW COLLATION ", &["LIKE", "WHERE"]);
    assert_has("SHOW CHARACTER SET ", &["LIKE", "WHERE"]);
    assert_has("SHOW CHARSET ", &["LIKE", "WHERE"]);
    assert_has("SHOW OPEN TABLES ", &["FROM", "IN", "LIKE", "WHERE"]);
    assert_has("SHOW OPEN TABLES FROM ", &["app", "shop"]);
    assert_has("SHOW GRANTS FOR 'alice'@'%' ", &["USING"]);
    assert_has("SHOW GLOBAL VARIABLES ", &["LIKE", "WHERE"]);
    assert_has("SHOW SESSION STATUS ", &["LIKE", "WHERE"]);
    assert_has(
        "EXPLAIN FORMAT = TREE SELECT * FROM users WHERE ",
        &["id", "name"],
    );
    assert_has(
        "EXPLAIN ANALYZE SELECT * FROM users WHERE ",
        &["id", "name"],
    );
    assert_has(
        "EXPLAIN FORMAT = JSON UPDATE users SET name = 'x' WHERE ",
        &["id", "name"],
    );
    assert_has(
        "ANALYZE LOCAL TABLE users ",
        &["FOR UPGRADE", "QUICK"],
    );
    assert_has(
        "CHECK TABLE users FAST ",
        &["QUICK", "EXTENDED", "FOR UPGRADE"],
    );
    assert_has("CHECKSUM TABLE users QUICK ", &["EXTENDED"]);
    assert_has("OPTIMIZE LOCAL TABLE users ", &["QUICK", "EXTENDED"]);
    assert_has("OPTIMIZE TABLE users QUICK ", &["EXTENDED"]);
    assert_has(
        "REPAIR NO_WRITE_TO_BINLOG TABLE users ",
        &["QUICK", "EXTENDED", "USE_FRM"],
    );
    assert_has(
        "REPAIR LOCAL TABLE users ",
        &["QUICK", "EXTENDED", "USE_FRM"],
    );
    assert_has("FLUSH TABLES users ", &["users", "orders"]);
    assert_has(
        "RESET PERSIST autocommit, ",
        &["sql_mode", "time_zone"],
    );
    assert_has(
        "CHANGE MASTER TO MASTER_HOST = 'h', ",
        &["MASTER_USER", "MASTER_PASSWORD", "MASTER_PORT"],
    );
    assert_has("ALTER INSTANCE ROTATE ", &["INNODB", "BINLOG"]);
    assert_has("ALTER INSTANCE ROTATE INNODB ", &["MASTER"]);
    assert_has("ALTER INSTANCE RELOAD ", &["TLS"]);
    assert_has("ALTER INSTANCE DISABLE ", &["INNODB"]);
    assert_has(
        "CREATE SERVER srv FOREIGN DATA WRAPPER mysql OPTIONS (HOST 'x', ",
        &["HOST", "USER", "PASSWORD", "PORT"],
    );
    assert_has("CREATE TABLESPACE ts ADD DATAFILE 'f' ", &["ENGINE"]);
    assert_has("CREATE UNDO TABLESPACE ts ", &["ADD DATAFILE", "ENGINE"]);
    assert_has(
        "CREATE LOGFILE GROUP lg ADD UNDOFILE 'f' ",
        &["ENGINE"],
    );
    assert_has("DROP LOGFILE GROUP IF EXISTS ", &["lg_users"]);
}

#[test]
fn mysql_second_audit_supported_features() {
    // 1.x SELECT modifiers / literals / expressions.
    for sql in [
        "SELECT ALL ",
        "SELECT DISTINCTROW ",
        "SELECT SQL_SMALL_RESULT ",
        "SELECT SQL_BIG_RESULT ",
        "SELECT SQL_BUFFER_RESULT ",
        "SELECT STRAIGHT_JOIN ",
    ] {
        assert_has(sql, &["ABS", "NOW"]);
    }
    assert_has(
        "SELECT * FROM users WHERE name = N'x' AND ",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM users WHERE id = 0x1F AND ",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM users WHERE name = _utf8mb4'x' AND ",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM users WHERE id = 1 -- c\nAND ",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM users WHERE id = 1 # c\nAND ",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM users /*!80000 WHERE id = 1 */ ",
        &["AND", "ORDER BY"],
    );

    // 3.x query forms.
    assert_has("VALUES ROW(1, ", &["NOW", "CONCAT"]);
    assert_has(
        "SELECT * FROM users WHERE NOT EXISTS (",
        &["SELECT", "WITH"],
    );
    assert_has("SELECT * FROM users INTERSECT ALL ", &["SELECT", "TABLE"]);
    assert_has("SELECT * FROM users EXCEPT DISTINCT ", &["SELECT", "TABLE"]);
    assert_has(
        "WITH cte (id, name) AS (SELECT id, name FROM users) SELECT * FROM cte WHERE cte.",
        &["id", "name"],
    );
    assert_has(
        "SELECT * FROM users NATURAL JOIN orders ",
        &["WHERE", "JOIN"],
    );
    assert_has(
        "SELECT * FROM users NATURAL LEFT JOIN orders ",
        &["WHERE", "JOIN"],
    );
    assert_has(
        "SELECT * FROM users NATURAL RIGHT JOIN orders ",
        &["WHERE", "JOIN"],
    );
    assert_has(
        "SELECT * FROM users STRAIGHT_JOIN orders ",
        &["ON", "USING"],
    );
    assert_has(
        "SELECT * FROM users u, orders o WHERE ",
        &["id", "amount", "u", "o"],
    );

    // 4.x DML tails and assignments.
    assert_has(
        "INSERT INTO users SET id = 1 ",
        &["AS", "ON DUPLICATE KEY UPDATE"],
    );
    assert_has(
        "INSERT INTO users (id) VALUES (1) ON DUPLICATE KEY UPDATE name = ",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "UPDATE users SET id = DEFAULT ",
        &["WHERE", "ORDER BY", "LIMIT"],
    );
    assert_has(
        "DELETE FROM users WHERE id = 1 ORDER BY ",
        &["id", "email", "status"],
    );
    assert_has(
        "UPDATE users PARTITION (p0) SET ",
        &["id", "name", "email"],
    );

    // 5.2 data types / column definitions / constraints / partitions.
    assert_has(
        "CREATE TABLE users (id ",
        &[
            "INTEGER", "BOOL", "BOOLEAN", "SERIAL", "DEC", "NUMERIC", "FIXED", "REAL",
        ],
    );
    assert_has(
        "CREATE TABLE users (id INT REFERENCES orders (id) ON UPDATE ",
        &["RESTRICT", "CASCADE", "SET NULL", "NO ACTION", "SET DEFAULT"],
    );
    assert_has(
        "CREATE TABLE users (id INT GENERATED ALWAYS AS (id + 1) ",
        &["VIRTUAL", "STORED"],
    );
    assert_has(
        "CREATE TABLE users (id INT, PRIMARY KEY USING ",
        &["BTREE", "HASH"],
    );
    assert_has(
        "CREATE TABLE users (id INT, UNIQUE INDEX uk (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE users (id INT, FOREIGN KEY (id) REFERENCES orders (id) MATCH ",
        &["FULL", "PARTIAL", "SIMPLE"],
    );
    assert_has(
        "CREATE TABLE users (id INT, FOREIGN KEY (id) REFERENCES orders (id) ON UPDATE ",
        &["RESTRICT", "CASCADE", "SET NULL", "NO ACTION", "SET DEFAULT"],
    );
    assert_has(
        "CREATE TABLE users (id INT, INDEX idx (id) ",
        &["USING", "COMMENT", "VISIBLE"],
    );
    assert_has(
        "CREATE TABLE users (id INT, FULLTEXT INDEX ft (name) WITH PARSER ",
        &["ngram", "mecab"],
    );
    assert_has(
        "CREATE TABLE users (id INT, INDEX idx ((",
        &["ABS", "LOWER", "NOW"],
    );
    assert_has(
        "CREATE TABLE users (id INT) ENGINE = ",
        &["InnoDB", "MyISAM", "MEMORY", "CSV", "ARCHIVE"],
    );
    assert_has(
        "CREATE TABLE users (id INT) DEFAULT CHARACTER SET = ",
        &["utf8mb4", "latin1"],
    );
    assert_has(
        "CREATE TABLE users (id INT) DEFAULT COLLATE = ",
        &["utf8mb4_0900_ai_ci", "utf8mb4_bin"],
    );
    assert_has(
        "CREATE TABLE users (id INT) COMMENT = 'x' ",
        &["ENGINE", "ROW_FORMAT", "PARTITION"],
    );
    assert_has(
        "CREATE TABLE users (id INT) DATA DIRECTORY = 'x' ",
        &["ENGINE", "ROW_FORMAT"],
    );
    assert_has(
        "CREATE TABLE users (id INT) UNION = (",
        &["users", "orders"],
    );
    assert_has(
        "CREATE TABLE users (id INT) TABLESPACE = ",
        &["ts_users", "ts_archive"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY LINEAR ",
        &["HASH", "KEY"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY KEY ALGORITHM = ",
        &["DEFAULT", "1", "2"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY RANGE COLUMNS (",
        &["id"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY LIST (",
        &["id", "NOW"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) SUBPARTITION BY LINEAR ",
        &["HASH", "KEY"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY RANGE (id) (PARTITION p0 VALUES ",
        &["LESS THAN", "IN"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY RANGE (id) (PARTITION p0 VALUES LESS THAN (",
        &["NOW", "ABS"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS THAN (10) ENGINE = ",
        &["InnoDB", "MyISAM"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS THAN (10) COMMENT = 'x' ",
        &["VALUES", "ENGINE", "COMMENT"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS THAN (10), ",
        &["PARTITION"],
    );

    // 5.3 ALTER TABLE.
    assert_has(
        "ALTER TABLE users ALTER COLUMN name SET ",
        &["DEFAULT", "VISIBLE", "INVISIBLE"],
    );
    assert_has("ALTER TABLE users ALTER COLUMN name DROP ", &["DEFAULT"]);
    assert_has("ALTER TABLE users ADD INDEX idx (", &["id", "email"]);
    assert_has(
        "ALTER TABLE users ADD INDEX idx (id) USING ",
        &["BTREE", "HASH"],
    );
    assert_has(
        "ALTER TABLE users ADD CONSTRAINT fk FOREIGN KEY (id) REFERENCES ",
        &["orders", "users"],
    );
    assert_has(
        "ALTER TABLE users ADD CONSTRAINT fk FOREIGN KEY (id) REFERENCES orders (id) ON DELETE ",
        &["RESTRICT", "CASCADE", "SET NULL", "NO ACTION", "SET DEFAULT"],
    );
    assert_has(
        "ALTER TABLE users DROP INDEX ",
        &["idx_users_email", "PRIMARY"],
    );
    assert_has("ALTER TABLE users DROP KEY ", &["idx_users_email"]);
    assert_has("ALTER TABLE users DROP FOREIGN KEY ", &["fk_users_orders"]);
    assert_has("ALTER TABLE users CHANGE COLUMN ", &["id", "name", "email"]);
    assert_has("ALTER TABLE users MODIFY COLUMN ", &["id", "name", "email"]);
    assert_empty("ALTER TABLE users RENAME TO ");
    assert_empty("ALTER TABLE users RENAME AS ");
    assert_has(
        "ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 COLLATE ",
        &["utf8mb4_0900_ai_ci", "utf8mb4_bin"],
    );
    assert_has(
        "ALTER TABLE users DEFAULT CHARACTER SET = ",
        &["utf8mb4", "latin1"],
    );
    assert_has(
        "ALTER TABLE users DEFAULT COLLATE = ",
        &["utf8mb4_0900_ai_ci", "utf8mb4_bin"],
    );
    assert_has("ALTER TABLE users COLLATE ", &["utf8mb4_0900_ai_ci"]);
    assert_has("ALTER TABLE users ORDER BY ", &["id", "name", "email"]);
    assert_has("ALTER TABLE users ORDER BY id ", &["ASC", "DESC"]);
    assert_has(
        "ALTER TABLE users ORDER BY id ASC, ",
        &["id", "name", "email"],
    );
    assert_has("ALTER TABLE users ALGORITHM = ", &["DEFAULT", "INPLACE", "COPY"]);
    assert_has(
        "ALTER TABLE users LOCK = ",
        &["DEFAULT", "NONE", "SHARED", "EXCLUSIVE"],
    );
    assert_has(
        "ALTER TABLE users ALGORITHM = INPLACE, ",
        &["ALGORITHM", "LOCK"],
    );
    assert_has("ALTER TABLE users ADD PARTITION (", &["PARTITION"]);
    assert_has("ALTER TABLE users DROP PARTITION ", &["p0", "p1"]);
    assert_has("ALTER TABLE users TRUNCATE PARTITION ", &["ALL", "p0", "p1"]);
    assert_has("ALTER TABLE users REORGANIZE PARTITION ", &["p0", "p1"]);
    assert_has(
        "ALTER TABLE users REORGANIZE PARTITION p0 INTO (",
        &["PARTITION"],
    );
    assert_has("ALTER TABLE users EXCHANGE PARTITION p0 ", &["WITH"]);
    assert_has(
        "ALTER TABLE users EXCHANGE PARTITION p0 WITH TABLE ",
        &["users", "orders"],
    );
    assert_has("ALTER TABLE users ANALYZE PARTITION ", &["ALL", "p0", "p1"]);
    assert_has(
        "ALTER TABLE users REMOVE PARTITIONING ",
        &["ADD", "DROP", "MODIFY"],
    );
    assert_has(
        "ALTER TABLE users SECONDARY_ENGINE = InnoDB ",
        &["ADD", "DROP", "MODIFY"],
    );

    // 5.4 CREATE / DROP INDEX.
    assert_has("CREATE INDEX ix USING ", &["BTREE", "HASH"]);
    assert_has("CREATE INDEX ix USING BTREE ON ", &["users", "orders"]);
    assert_has("CREATE INDEX ix ON users ", &["("]);
    assert_has("CREATE INDEX ix ON users (id, ", &["name", "email"]);
    assert_has(
        "CREATE FULLTEXT INDEX ft ON users (name) WITH PARSER ",
        &["ngram", "mecab"],
    );
    assert_has(
        "CREATE INDEX ix ON users (id) ENGINE_ATTRIBUTE = 'x' ",
        &["COMMENT", "ALGORITHM", "LOCK"],
    );
    assert_has(
        "CREATE INDEX ix ON users (id) KEY_BLOCK_SIZE = 8 ",
        &["KEY_BLOCK_SIZE", "COMMENT", "ALGORITHM"],
    );
    assert_has(
        "CREATE INDEX ix ON users (id) ALGORITHM = DEFAULT ",
        &["LOCK"],
    );
    assert_has(
        "CREATE INDEX ix ON users (id) LOCK = SHARED ",
        &["ALGORITHM", "LOCK"],
    );
    assert_has("DROP INDEX idx_users_email ON ", &["users", "orders"]);
    assert_has(
        "DROP INDEX idx_users_email ON users ",
        &["ALGORITHM", "LOCK"],
    );

    // 5.5 views.
    assert_has("CREATE VIEW v ", &["AS", "("]);
    assert_has(
        "CREATE VIEW v AS SELECT * FROM users WITH ",
        &["CHECK", "CASCADED", "LOCAL"],
    );
    assert_has(
        "CREATE VIEW v AS SELECT * FROM users WITH CASCADED ",
        &["CHECK"],
    );
    assert_has(
        "ALTER VIEW v AS SELECT * FROM users WITH LOCAL ",
        &["CHECK"],
    );
    assert_has("DROP VIEW IF EXISTS ", &["v_users"]);

    // 5.6-5.8 routines / triggers / events.
    assert_has("CREATE PROCEDURE p (IN id INT, ", &["IN", "OUT", "INOUT"]);
    assert_has("CREATE PROCEDURE p (IN id ", &["INT", "VARCHAR"]);
    assert_has(
        "CREATE PROCEDURE p () NO SQL ",
        &["COMMENT", "DETERMINISTIC", "BEGIN"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN DECLARE v ",
        &["CURSOR", "CONDITION", "INT", "VARCHAR"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN DECLARE v INT ",
        &["DEFAULT", "COLLATE"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN DECLARE v CURSOR ",
        &["FOR"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN DECLARE v CURSOR INSENSITIVE ",
        &["FOR"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN DECLARE cur CURSOR FOR ",
        &["SELECT", "WITH", "TABLE"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN FETCH ",
        &["NEXT", "PRIOR", "FIRST", "LAST", "ABSOLUTE", "RELATIVE"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN SIGNAL SQLSTATE '45000' ",
        &["SET"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = ",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN GET CURRENT DIAGNOSTICS @a = ",
        &["NUMBER", "MESSAGE_TEXT"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN IF x THEN ",
        &["SELECT", "SET", "BEGIN"],
    );
    assert_has("CREATE PROCEDURE p () BEGIN CASE x ", &["WHEN"]);
    assert_has(
        "CREATE PROCEDURE p () BEGIN IF x THEN SELECT 1; ELSEIF ",
        &["NOW", "ABS"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN DECLARE CONTINUE HANDLER FOR ",
        &["SQLSTATE", "SQLWARNING", "NOT FOUND", "SQLEXCEPTION"],
    );
    assert_has(
        "CREATE TRIGGER trg ",
        &["BEFORE", "AFTER"],
    );
    assert_has(
        "CREATE TRIGGER trg BEFORE INSERT ON users ",
        &["FOR"],
    );
    assert_has(
        "CREATE TRIGGER trg BEFORE INSERT ON users FOR EACH ROW ",
        &["SELECT", "FOLLOWS", "PRECEDES"],
    );
    assert_has(
        "CREATE TRIGGER trg BEFORE UPDATE ON users FOR EACH ROW SET NEW.",
        &["id", "name", "email"],
    );
    assert_has(
        "CREATE TRIGGER trg AFTER INSERT ON users FOR EACH ROW BEGIN IF NEW.",
        &["id", "name", "email"],
    );
    assert_has(
        "CREATE TRIGGER trg AFTER DELETE ON users FOR EACH ROW FOLLOWS ",
        &["trg_users_ai"],
    );
    assert_has("DROP TRIGGER IF EXISTS ", &["trg_users_ai"]);
    assert_has("CREATE EVENT ev ", &["ON"]);
    assert_has("CREATE EVENT ev ON SCHEDULE ", &["AT", "EVERY"]);
    assert_has(
        "CREATE EVENT ev ON SCHEDULE AT CURRENT_TIMESTAMP + ",
        &["INTERVAL"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY STARTS ",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY ENDS ",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY ",
        &["ON COMPLETION", "ENABLE", "DISABLE", "COMMENT", "DO"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY DISABLE ON ",
        &["REPLICA"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY DO ",
        &["SELECT", "SET", "BEGIN"],
    );
    assert_has("DROP EVENT IF EXISTS ", &["ev_cleanup"]);
    assert_has("SHOW CREATE EVENT ", &["ev_cleanup"]);

    // 5.9 users / roles / privileges.
    assert_has(
        "CREATE USER 'u'@'%' ",
        &["IDENTIFIED BY", "IDENTIFIED WITH", "REQUIRE", "ACCOUNT"],
    );
    assert_has(
        "CREATE USER 'u'@'%' IDENTIFIED BY ",
        &["RANDOM PASSWORD"],
    );
    assert_has(
        "CREATE USER 'u'@'%' IDENTIFIED WITH ",
        &["mysql_native_password", "caching_sha2_password"],
    );
    assert_has("ALTER USER 'alice'@'%' ACCOUNT ", &["LOCK", "UNLOCK"]);
    assert_has(
        "ALTER USER 'alice'@'%' REQUIRE SSL ",
        &["AND", "CIPHER", "ISSUER", "SUBJECT"],
    );
    assert_has(
        "DROP ROLE IF EXISTS ",
        &["'report_reader'@'%'", "'admin_role'@'%'"],
    );
    assert_has(
        "SET DEFAULT ROLE ",
        &["NONE", "ALL", "'report_reader'@'%'"],
    );
    assert_has(
        "SET DEFAULT ROLE 'report_reader'@'%' TO ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has("SET ROLE ", &["DEFAULT", "NONE", "ALL", "EXCEPT"]);
    assert_has(
        "SET ROLE ALL EXCEPT ",
        &["'report_reader'@'%'", "'admin_role'@'%'"],
    );
    assert_has(
        "GRANT ",
        &["ALL PRIVILEGES", "SELECT", "INSERT", "CREATE", "EXECUTE", "USAGE"],
    );
    assert_has("GRANT SELECT, ", &["INSERT", "UPDATE", "DELETE"]);
    assert_has(
        "GRANT SELECT ON ",
        &["TABLE", "FUNCTION", "PROCEDURE", "*.*", "users"],
    );
    assert_has("GRANT SELECT ON TABLE ", &["users", "orders"]);
    assert_has("GRANT SELECT ON PROCEDURE app.", &["sp_rebuild"]);
    assert_has("GRANT SELECT ON FUNCTION app.", &["fn_total"]);
    assert_has("GRANT SELECT ON *.* ", &["TO"]);
    assert_has(
        "GRANT SELECT ON users TO 'alice'@'%' ",
        &["WITH GRANT OPTION", "WITH ADMIN OPTION", "AS"],
    );
    assert_has(
        "GRANT SELECT ON users TO 'alice'@'%' WITH GRANT OPTION ",
        &["AS"],
    );
    assert_has(
        "GRANT SELECT ON users TO 'alice'@'%' AS 'root'@'localhost' WITH ROLE ",
        &["'report_reader'@'%'"],
    );
    assert_has(
        "REVOKE SELECT ON users FROM 'alice'@'%' ",
        &["CASCADE", "RESTRICT"],
    );
    assert_has(
        "REVOKE ADMIN OPTION FOR ",
        &["'report_reader'@'%'", "'admin_role'@'%'"],
    );
    assert_has(
        "REVOKE 'report_reader'@'%' FROM ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has("SET PASSWORD = ", &["PASSWORD"]);
    assert_has("SHOW CREATE USER ", &["'alice'@'%'"]);
    assert_has(
        "ALTER USER 'alice'@'%', ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has("DROP USER ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has(
        "RENAME USER 'alice'@'%', ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );

    // 5.10 / 7 / 8 / 9 DDL, transactions, SET, SHOW, EXPLAIN, maintenance.
    assert_has(
        "ALTER TABLESPACE ts ",
        &["ADD DATAFILE", "DROP DATAFILE", "ENGINE"],
    );
    assert_has("DROP TABLESPACE IF EXISTS ", &["ts_users", "ts_archive"]);
    assert_has("CREATE SERVER srv ", &["FOREIGN"]);
    assert_has("ALTER SERVER srv ", &["OPTIONS", "ONLINE"]);
    assert_has("DROP SERVER IF EXISTS ", &["srv_remote"]);
    assert_has(
        "CREATE LOGFILE GROUP lg ",
        &["ADD UNDOFILE", "ENGINE"],
    );
    assert_has(
        "ALTER INSTANCE ",
        &["ROTATE", "RELOAD", "ENABLE", "DISABLE"],
    );
    assert_has("ROLLBACK TO ", &["SAVEPOINT"]);
    assert_has(
        "SET TRANSACTION ISOLATION LEVEL ",
        &["READ", "REPEATABLE", "SERIALIZABLE"],
    );
    assert_has(
        "START TRANSACTION ",
        &["WITH CONSISTENT SNAPSHOT", "READ WRITE", "READ ONLY"],
    );
    assert_has("LOCK TABLES ", &["users", "orders"]);
    assert_has("XA RECOVER ", &["CONVERT"]);
    assert_has(
        "SET ",
        &[
            "SESSION",
            "GLOBAL",
            "PERSIST",
            "PERSIST_ONLY",
            "TRANSACTION",
            "NAMES",
            "CHARACTER",
            "ROLE",
            "PASSWORD",
        ],
    );
    assert_has("SET @@session.", &["autocommit", "sql_mode"]);
    assert_has("SET @x := ", &["NOW", "CONCAT"]);
    assert_has("SET CHARACTER SET ", &["utf8mb4", "latin1"]);
    assert_has(
        "SET foreign_key_checks = ",
        &["ON", "OFF", "0", "1", "DEFAULT"],
    );
    assert_has(
        "SET sql_mode = ",
        &["STRICT_TRANS_TABLES", "ONLY_FULL_GROUP_BY", "ANSI_QUOTES"],
    );
    assert_has(
        "SET default_storage_engine = ",
        &["InnoDB", "MyISAM", "MEMORY"],
    );
    assert_has("SET gtid_mode = ", &["OFF", "ON"]);
    assert_has("SHOW TABLES ", &["FROM", "IN", "LIKE", "WHERE"]);
    assert_has("SHOW COLUMNS FROM ", &["users", "orders"]);
    assert_has("SHOW CREATE TABLE ", &["users", "orders"]);
    assert_has("SHOW CREATE PROCEDURE ", &["sp_rebuild"]);
    assert_has("SHOW CREATE USER ", &["'alice'@'%'"]);
    assert_has("SHOW INDEX FROM users ", &["LIKE", "WHERE"]);
    assert_has("SHOW TABLE STATUS FROM app ", &["LIKE", "WHERE"]);
    assert_has("SHOW VARIABLES WHERE ", &["Variable_name", "Value"]);
    assert_has("SHOW GRANTS ", &["FOR"]);
    assert_has(
        "SHOW GRANTS FOR ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has(
        "SHOW TRIGGERS WHERE ",
        &["Trigger", "Event", "Table"],
    );
    assert_has("SHOW TABLES WHERE ", &["Tables_in_app", "Table_type"]);
    assert_has("SHOW ENGINE ", &["INNODB", "MYISAM"]);
    assert_has("SHOW PROFILE ", &["ALL", "CPU", "FOR", "LIMIT"]);
    assert_has(
        "EXPLAIN ",
        &[
            "SELECT",
            "INSERT",
            "UPDATE",
            "DELETE",
            "REPLACE",
            "TABLE",
            "FORMAT",
            "ANALYZE",
            "FOR CONNECTION",
        ],
    );
    assert_has("EXPLAIN FORMAT = ", &["TRADITIONAL", "JSON", "TREE"]);
    assert_has("EXPLAIN INSERT INTO users (", &["id", "name", "email"]);
    assert_has("EXPLAIN FOR CONNECTION 1 ", &["FORMAT"]);
    assert_has("DESC SELECT * FROM users WHERE ", &["id", "name", "email"]);
    assert_has("DESCRIBE SELECT * FROM users WHERE ", &["id", "name"]);
    assert_has(
        "ANALYZE TABLE users PARTITION (",
        &["p0", "p1", "p_future"],
    );
    assert_has("ANALYZE TABLE users, ", &["users", "orders"]);
    assert_has(
        "FLUSH ",
        &[
            "PRIVILEGES",
            "TABLES",
            "LOGS",
            "STATUS",
            "BINARY LOGS",
            "OPTIMIZER_COSTS",
        ],
    );
    assert_has("FLUSH TABLES WITH ", &["READ"]);
    assert_has("FLUSH TABLES WITH READ ", &["LOCK"]);
    assert_has("FLUSH BINARY ", &["LOGS"]);
    assert_has("KILL ", &["CONNECTION", "QUERY"]);
    assert_has("RESET ", &["QUERY", "MASTER", "REPLICA", "PERSIST"]);
    assert_has("PURGE BINARY LOGS ", &["TO", "BEFORE"]);
    assert_empty("PURGE BINARY LOGS TO ");
}

#[test]
fn mariadb_second_audit_supported_features() {
    let m = Dialect::MariaDb;
    assert_has_dialect(m, "INSERT INTO users (id) VALUES (1) ", &["RETURNING"]);
    assert_has_dialect(m, "INSERT INTO users SET id = 1 ", &["RETURNING"]);
}

/// 第二轮审计新增缺口：按 MySQL_SYNTAX.md 应当给出的补全。修复后移除 `#[ignore]`。
#[test]
fn mysql_second_audit_known_gaps() {
    // 6.1.1 裸子句关键字应进入对应子句而非 SELECT 修饰词列表。
    for (sql, expected) in [
        ("SELECT * FROM users WHERE ", "where"),
        ("SELECT * FROM users\nWHERE ", "where"),
        ("SELECT * FROM users GROUP BY ", "group by"),
        ("SELECT * FROM users\nGROUP BY ", "group by"),
        ("SELECT * FROM users ORDER BY ", "order by"),
        ("SELECT * FROM users\nORDER BY ", "order by"),
        ("SELECT * FROM users HAVING ", "having"),
        ("SELECT * FROM users\nHAVING ", "having"),
        (
            "SELECT * FROM users # c\nWHERE ",
            "where",
        ),
        (
            "WITH cte (id, name) AS (SELECT id, name FROM users) SELECT * FROM cte WHERE ",
            "where",
        ),
        (
            "CREATE TABLE users AS SELECT * FROM users WHERE ",
            "where",
        ),
        (
            "CREATE VIEW v AS SELECT * FROM users WHERE ",
            "where",
        ),
        (
            "CREATE DEFINER = 'u'@'h' VIEW v AS SELECT * FROM users WHERE ",
            "where",
        ),
        (
            "ALTER VIEW v AS SELECT * FROM users WHERE ",
            "where",
        ),
        (
            "DESC SELECT * FROM users WHERE ",
            "where",
        ),
    ] {
        assert_clause(sql, expected);
        assert_absent(sql, &["DISTINCT", "INTO", "HIGH_PRIORITY"]);
    }

    // 6.1.2 MySQL 方言不应提示 MariaDB 的 RETURNING（现有
    // mysql_dml_and_load_data_completion_follow_prd 断言与此冲突，需同步修正）。
    assert_absent(
        "INSERT INTO users (id, name) VALUES (1, 'a') ",
        &["RETURNING"],
    );
    assert_absent("INSERT INTO users SET id = 1 ", &["RETURNING"]);

    // 6.1.3 UPDATE ... ORDER BY 后应补列名。
    assert_has(
        "UPDATE users SET id = 1 WHERE id = 1 ORDER BY ",
        &["id", "name", "email"],
    );
    assert_has("UPDATE users SET id = 1 ORDER BY ", &["id", "name", "email"]);
    assert_absent("UPDATE users SET id = 1 ORDER BY ", &["ASC", "DESC"]);

    // 6.1.4 UPDATE ... PARTITION (...) SET 后不应混入 PARTITION 关键字。
    assert_absent("UPDATE users PARTITION (p0) SET ", &["PARTITION"]);

    // 6.1.5 旧式 VALUES(col) 应补目标表列名。
    assert_has(
        "INSERT INTO users (id) VALUES (1) ON DUPLICATE KEY UPDATE name = VALUES(",
        &["id", "name", "email"],
    );

    // 6.1.6 派生表列别名列表应重命名列。
    assert_has(
        "SELECT * FROM (SELECT id, name FROM users) AS t (a, b) WHERE t.",
        &["a", "b"],
    );
    assert_absent(
        "SELECT * FROM (SELECT id, name FROM users) AS t (a, b) WHERE t.",
        &["id", "name"],
    );

    // 6.1.7 DEFINER 修饰的 FUNCTION / TRIGGER / EVENT 应进入各自的状态。
    assert_has(
        "CREATE DEFINER = CURRENT_USER FUNCTION f(a INT) RETURNS INT ",
        &["RETURN", "BEGIN", "DETERMINISTIC"],
    );
    assert_has(
        "CREATE DEFINER = CURRENT_USER TRIGGER trg AFTER DELETE ON users FOR EACH ROW ",
        &["SELECT", "BEGIN"],
    );
    assert_has(
        "CREATE DEFINER = CURRENT_USER EVENT ev ON SCHEDULE EVERY 1 DAY ",
        &["ON COMPLETION", "DO", "ENABLE"],
    );

    // 6.1.8 SCROLL 游标后的 SELECT 查询应回到 WHERE 列补全。
    assert_clause(
        "CREATE PROCEDURE p () BEGIN DECLARE v CURSOR SCROLL FOR SELECT * FROM users WHERE ",
        "where",
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN DECLARE v CURSOR SCROLL FOR SELECT * FROM users WHERE ",
        &["id", "name", "email"],
    );
    assert_has(
        "CREATE PROCEDURE p () BEGIN DECLARE v CURSOR INSENSITIVE SCROLL FOR SELECT * FROM users WHERE ",
        &["id", "name", "email"],
    );

    // 6.1.9 其它子查询开头应可补全 SELECT。
    assert_has("SELECT * FROM users WHERE id NOT IN (", &["SELECT"]);
    assert_has("SELECT * FROM users WHERE id = ALL (", &["SELECT"]);
    assert_has("SELECT * FROM users WHERE id = SOME (", &["SELECT"]);
    assert_has("UPDATE users SET id = (SELECT ", &["SELECT"]);

    // 6.1.10 CREATE INDEX 裸列后应补 ASC / DESC。
    assert_has("CREATE INDEX ix ON users (id ", &["ASC", "DESC"]);

    // 6.1.11 ALTER TABLE ... CHARACTER SET 应补字符集。
    assert_has(
        "ALTER TABLE users CHARACTER SET ",
        &["utf8mb4", "latin1"],
    );

    // 6.1.12 ON FUNCTION 限定名只应给出函数。
    assert_has("GRANT SELECT ON FUNCTION app.", &["fn_total"]);
    assert_absent("GRANT SELECT ON FUNCTION app.", &["orders", "users", "v_users"]);
}

#[test]
fn mariadb_second_audit_known_gaps() {
    let m = Dialect::MariaDb;
    assert_has_dialect(
        m,
        "INSERT INTO users (id) SELECT id FROM users ",
        &["RETURNING"],
    );
}

#[test]
fn mysql_third_audit_supported_features() {
    // 3.1 / 3.5 SELECT ... INTO OUTFILE 选项、LOCK IN SHARE MODE、TABLE 语句。
    assert_has(
        "SELECT * FROM users INTO OUTFILE 'x' ",
        &["CHARACTER SET", "FIELDS", "LINES"],
    );
    assert_has(
        "SELECT * FROM users INTO OUTFILE 'x' CHARACTER SET ",
        &["utf8mb4"],
    );
    assert_has(
        "SELECT * FROM users INTO OUTFILE 'x' FIELDS ",
        &["TERMINATED BY", "ENCLOSED BY", "ESCAPED BY"],
    );
    assert_has(
        "SELECT * FROM users INTO OUTFILE 'x' LINES ",
        &["STARTING BY", "TERMINATED BY"],
    );
    assert_has("SELECT * FROM users LOCK IN SHARE ", &["MODE"]);
    assert_has("TABLE users ORDER BY id ", &["ASC", "DESC", "LIMIT"]);

    // 3.1 窗口帧 EXCLUDE、JSON_TABLE ON EMPTY / ERROR。
    assert_has(
        "SELECT * FROM users WINDOW w AS (ORDER BY id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW EXCLUDE ",
        &["CURRENT ROW", "GROUP", "TIES", "NO OTHERS"],
    );
    assert_has(
        "SELECT * FROM JSON_TABLE(profile, '$.items[*]' COLUMNS (item_id INT PATH '$.id' DEFAULT 'x' ON ",
        &["EMPTY", "ERROR"],
    );

    // 10.2 CAST / CONVERT / INTERVAL 参数补全。
    assert_has(
        "SELECT CAST(id AS ",
        &["SIGNED", "UNSIGNED", "CHAR", "JSON"],
    );
    assert_has("SELECT CONVERT(name USING ", &["utf8mb4"]);
    assert_has(
        "SELECT DATE '2026-01-01' + INTERVAL 1 ",
        &["DAY", "HOUR", "MICROSECOND"],
    );

    // 3.4 / 6.2 优化器提示：空提示、表参数、SEMIJOIN 策略、SET_VAR 变量。
    assert_has(
        "SELECT /*+ ",
        &["MAX_EXECUTION_TIME", "NO_MERGE", "JOIN_ORDER", "SET_VAR"],
    );
    assert_has("SELECT /*+ JOIN_ORDER(users, ", &["orders", "users"]);
    assert_has(
        "SELECT /*+ SEMIJOIN(",
        &["DUPSWEEDOUT", "FIRSTMATCH", "LOOSESCAN", "MATERIALIZATION"],
    );
    assert_has(
        "SELECT /*+ SET_VAR(",
        &["autocommit", "sql_mode", "sort_buffer_size"],
    );

    // 5.2 / 5.3 表、分区与列定义。
    assert_has(
        "CREATE TEMPORARY TABLE IF NOT EXISTS temp_users LIKE ",
        &["users", "orders"],
    );
    assert_has(
        "CREATE DATABASE IF NOT EXISTS app CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ",
        &["ENCRYPTION", "READ ONLY"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY KEY ALGORITHM = ",
        &["DEFAULT", "1", "2"],
    );
    assert_has(
        "CREATE TABLE users (id INT, d DATE AS (id + 1) ",
        &["VIRTUAL", "STORED"],
    );
    assert_has(
        "CREATE TABLE users (id INT, CONSTRAINT fk FOREIGN KEY fk_idx (id) REFERENCES orders (id) ",
        &["MATCH", "ON"],
    );
    assert_has(
        "ALTER TABLE users ALTER COLUMN name SET DEFAULT (1) ",
        &["ADD", "DROP"],
    );
    assert_has(
        "ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ",
        &["ADD", "DROP"],
    );
    assert_has("ALTER TABLE users ORDER BY id ", &["ASC", "DESC"]);
    assert_has("ALTER TABLE users COALESCE PARTITION 2 ", &["ADD", "DROP"]);
    assert_has(
        "ALTER TABLE users EXCHANGE PARTITION p0 WITH TABLE ",
        &["orders"],
    );
    assert_has(
        "ALTER TABLE users RENAME ",
        &["COLUMN", "INDEX", "KEY", "TO", "AS"],
    );

    // 5.7 / 5.8 触发器与事件。
    assert_has(
        "CREATE EVENT ev ON SCHEDULE AT CURRENT_TIMESTAMP ON COMPLETION ",
        &["NOT", "PRESERVE"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY DISABLE ON ",
        &["REPLICA"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY DO ",
        &["SELECT", "BEGIN", "SET"],
    );
    assert_has(
        "CREATE TRIGGER trg AFTER UPDATE ON users FOR EACH ROW SET NEW.",
        &["id", "name", "email"],
    );

    // 5.9 账号与权限。
    assert_has(
        "CREATE USER 'x'@'%' IDENTIFIED WITH ",
        &["mysql_native_password", "caching_sha2_password"],
    );
    assert_has(
        "ALTER USER 'alice'@'%' PASSWORD EXPIRE ",
        &["INTERVAL", "NEVER", "DEFAULT"],
    );
    assert_has(
        "ALTER USER 'alice'@'%' REQUIRE SSL ",
        &["AND", "CIPHER", "ISSUER"],
    );
    assert_has("SET ROLE ALL EXCEPT ", &["'report_reader'@'%'"]);
    assert_has(
        "GRANT SELECT ON app.* TO 'alice'@'%' AS 'root'@'localhost' WITH ROLE ",
        &["'report_reader'@'%'"],
    );
    assert_has(
        "REVOKE INSERT, UPDATE ON app.users FROM 'alice'@'%' ",
        &["CASCADE", "RESTRICT"],
    );

    // 7 / 8 / 9 事务、SET、SHOW、EXPLAIN 与维护语句。
    assert_has(
        "START TRANSACTION ",
        &["WITH CONSISTENT SNAPSHOT", "READ WRITE", "READ ONLY"],
    );
    assert_has(
        "SET @@session.sql_mode = ",
        &["STRICT_TRANS_TABLES", "ONLY_FULL_GROUP_BY"],
    );
    assert_has("SET autocommit = ", &["ON", "OFF", "DEFAULT"]);
    assert_has("SHOW OPEN TABLES FROM ", &["app", "shop"]);
    assert_has(
        "SHOW OPEN TABLES WHERE ",
        &["Database", "In_use", "Table"],
    );
    assert_has(
        "SHOW INDEX FROM users FROM app WHERE ",
        &["Key_name", "Column_name"],
    );
    assert_has("SHOW COLLATION WHERE ", &["Charset", "Collation"]);
    assert_has(
        "SHOW PROFILE ",
        &["ALL", "BLOCK IO", "CPU", "FOR", "LIMIT"],
    );
    assert_has("SHOW TRIGGERS FROM app ", &["LIKE", "WHERE"]);
    assert_has("SHOW CREATE SCHEMA ", &["app"]);
    assert_has("SHOW CREATE PROCEDURE ", &["sp_rebuild"]);
    assert_has(
        "EXPLAIN FORMAT = ",
        &["JSON", "TREE", "TRADITIONAL"],
    );
    assert_has("EXPLAIN FOR CONNECTION 1 ", &["FORMAT"]);
    assert_has(
        "ANALYZE TABLE users, orders ",
        &["FOR UPGRADE", "QUICK"],
    );
    assert_has("CHECKSUM TABLE users QUICK ", &["EXTENDED"]);
    assert_has("XA START 'x' ", &["JOIN", "RESUME"]);

    // 5.6 / 11 存储程序语句。
    assert_has(
        "CREATE PROCEDURE p() BEGIN DECLARE c CONDITION FOR ",
        &["SQLSTATE", "SQLWARNING", "NOT FOUND", "SQLEXCEPTION"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN DECLARE CONTINUE HANDLER FOR NOT ",
        &["FOUND"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN SIGNAL SQLSTATE '45000' ",
        &["SET"],
    );
    assert_has("CREATE PROCEDURE p() BEGIN RESIGNAL ", &["SQLSTATE"]);
    assert_has(
        "CREATE PROCEDURE p() BEGIN GET STACKED DIAGNOSTICS @a = ",
        &["MESSAGE_TEXT", "MYSQL_ERRNO"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN IF x THEN ",
        &["SELECT", "SET", "DECLARE"],
    );
    assert_has("CREATE PROCEDURE p() BEGIN CASE ", &["WHEN"]);
    assert_has(
        "CREATE PROCEDURE p() BEGIN LOOP ",
        &["SELECT", "BEGIN"],
    );

    // 1.1 库限定对象。
    assert_has("SELECT * FROM app.", &["users", "orders"]);
}

#[test]
fn mariadb_third_audit_supported_features() {
    let m = Dialect::MariaDb;
    assert_has_dialect(m, "INSERT INTO users (id) VALUES (1) ", &["RETURNING"]);
    assert_has_dialect(
        m,
        "CREATE PROCEDURE p(IN id INT DEFAULT 0) ",
        &["COMMENT", "DETERMINISTIC", "BEGIN"],
    );
    assert_has_dialect(
        m,
        "CREATE PROCEDURE p() BEGIN FOR i IN 1..10 DO ",
        &["SELECT", "SET", "BEGIN"],
    );
    assert_has_dialect(
        m,
        "ALTER TABLE users ALTER INDEX idx_users_email IGNORED ",
        &["ADD", "DROP"],
    );
}

/// 第三轮审计新增缺口：按 MySQL_SYNTAX.md 应当给出的补全。修复后移除 `#[ignore]`。
#[test]
fn mysql_third_audit_known_gaps() {
    // 7.1.1 SELECT ... INTO @var 位于 FROM 前时，后续 FROM / WHERE 仍需补全。
    assert_clause("SELECT id INTO @a ", "mysql-from");
    assert_has("SELECT id INTO @a ", &["FROM"]);
    assert_clause("SELECT id INTO @a FROM users WHERE ", "where");
    assert_has("SELECT id INTO @a FROM users WHERE ", &["id", "email"]);

    // 7.1.2 事件 AT ... + INTERVAL 1 DAY 后应进入 DO 事件体。
    assert_clause("CREATE EVENT ev ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 DAY DO ", "mysql-event-do-start");
    assert_has(
        "CREATE EVENT ev ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 DAY DO ",
        &["SELECT", "BEGIN"],
    );

    // 7.1.3 CREATE SPATIAL REFERENCE SYSTEM 语句。
    assert_has(
        "CREATE SPATIAL REFERENCE SYSTEM 9999 ",
        &["NAME", "DEFINITION"],
    );

    // 7.1.4 ALTER TABLE ... DROP col（省略 COLUMN）完成后应回到 alter 选项尾。
    assert_has("ALTER TABLE users DROP name ", &["ADD", "DROP"]);
    assert_absent("ALTER TABLE users DROP name ", &["id", "email"]);

    // 7.1.5 ALTER TABLE ... COMMENT = 'x' 完成后应继续 alter 选项。
    assert_has("ALTER TABLE users COMMENT = 'x' ", &["ADD", "DROP"]);

    // 7.1.6 ALTER TABLE ... ALTER COLUMN ... SET DEFAULT literal 后应回到 alter 选项尾。
    assert_absent(
        "ALTER TABLE users ALTER COLUMN name SET DEFAULT 'x' ",
        &["addtime", "ABS"],
    );

    // 7.1.7 ALTER TABLE ... CONVERT TO CHARACTER SET 后仍可继续其它 alter 选项。
    assert_has(
        "ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 ",
        &["COLLATE", "ADD"],
    );

    // 7.1.8 ALTER TABLE ... ADD (col defs) 括号形式闭合后应回到 alter 选项尾。
    assert_has(
        "ALTER TABLE users ADD (age INT, b INT) ",
        &["ADD", "DROP"],
    );

    // 7.1.9 LOAD DATA ... IGNORE n LINES 后不应再建议已过去的选项。
    assert_absent(
        "LOAD DATA INFILE 'x' INTO TABLE users IGNORE 1 LINES ",
        &["REPLACE", "IGNORE", "INTO", "LINES"],
    );
    assert_has(
        "LOAD DATA INFILE 'x' INTO TABLE users IGNORE 1 LINES ",
        &["SET"],
    );

    // 7.1.10 子分区定义后应给分区选项。
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY RANGE (id) SUBPARTITION BY HASH (id) SUBPARTITIONS 2 (PARTITION p0 VALUES LESS THAN (10) (SUBPARTITION s0 ",
        &["ENGINE", "COMMENT", "TABLESPACE"],
    );

    // 7.1.11 存储程序体内的 INSERT 列清单应补列名。
    assert_has(
        "CREATE PROCEDURE p() BEGIN INSERT INTO users (",
        &["id", "name", "email"],
    );
    assert_absent(
        "CREATE PROCEDURE p() BEGIN INSERT INTO users (",
        &["orders", "v_users"],
    );

    // 7.1.12 存储程序多语句体：分号 / 块结束后应回到语句起始。
    for sql in [
        "CREATE PROCEDURE p() BEGIN SELECT 1; ",
        "CREATE PROCEDURE p() BEGIN IF x THEN SELECT 1; END IF; ",
    ] {
        assert_clause(sql, "mysql-program-statement");
        assert_has(sql, &["SELECT", "SET", "DECLARE"]);
        assert_absent(sql, &["ABS", "ADDDATE"]);
    }

    // 7.1.13 顶层多语句：分号后应回到语句起始而非表达式函数噪音。
    for sql in ["SELECT 1; ", "SET @x = 1; "] {
        assert_absent(sql, &["ABS", "ADDDATE"]);
        assert_has(sql, &["SELECT", "SET"]);
    }

    // 7.1.14 VALUES 表值构造器派生表的列别名。
    assert_has(
        "SELECT * FROM (VALUES ROW(1, 2)) AS t (a, b) WHERE t.",
        &["a", "b"],
    );
}

#[test]
fn mariadb_third_audit_known_gaps() {
    let m = Dialect::MariaDb;
    // 7.1.15 序列函数与序列管理语句。
    assert_absent_dialect(m, "SELECT SETVAL(", &["ABS", "COUNT"]);
    assert_has_dialect(
        m,
        "ALTER SEQUENCE seq1 ",
        &["RESTART", "INCREMENT", "MINVALUE", "MAXVALUE", "CACHE"],
    );
    assert_has_dialect(m, "SHOW CREATE ", &["SEQUENCE"]);
    assert_absent_dialect(m, "DROP SEQUENCE IF EXISTS ", &["TABLE", "VIEW"]);
}
