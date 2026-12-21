use dbcraft_sql::{
    Catalog, ColumnInfo, CompletionEngine, CompletionKind, Dialect, EventInfo, IndexInfo,
    RoutineInfo, RoutineKind, TableInfo, TriggerInfo, extract_completion_context,
    keyword_completions, should_open_completion_on_input,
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

fn engine() -> CompletionEngine {
    let mut engine = CompletionEngine::new(Dialect::MySql);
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
    extract_completion_context(sql, sql.len(), Some(Dialect::MySql)).clause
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

fn assert_empty(sql: &str) {
    let items = labels(sql);
    assert!(items.is_empty(), "{sql:?} should be empty: {items:?}");
}

#[test]
fn mysql_show_variables_like_completes_variable_names_in_pattern() {
    let sql = "SHOW VARIABLES LIKE '%buffer%'";
    for cursor in [sql.len() - 1, sql.len()] {
        let items = engine().complete(sql, cursor);
        let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        assert!(labels.contains(&"innodb_buffer_pool_size"), "{labels:?}");
        assert!(labels.contains(&"sort_buffer_size"), "{labels:?}");
        assert!(labels.contains(&"join_buffer_size"), "{labels:?}");
        assert!(!labels.contains(&"autocommit"), "{labels:?}");

        let item = items
            .iter()
            .find(|item| item.label == "innodb_buffer_pool_size")
            .expect("matching variable");
        assert_eq!(item.kind, CompletionKind::Variable);
        assert_eq!(&sql[item.replace_start..item.replace_end], "buffer");
        let updated = format!(
            "{}{}{}",
            &sql[..item.replace_start],
            item.insert,
            &sql[item.replace_end..]
        );
        assert_eq!(updated, "SHOW VARIABLES LIKE '%innodb_buffer_pool_size%'");
    }

    for prefix in [
        "SHOW GLOBAL VARIABLES LIKE '%jo",
        "SHOW SESSION VARIABLES LIKE \"%jo",
        "show variables like '%buffer%'",
    ] {
        let items = engine().complete(prefix, prefix.len());
        let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        assert!(labels.contains(&"join_buffer_size"), "{prefix:?}: {labels:?}");
    }

    let sql = "SHOW VARIABLES LIKE '%bu";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MySql));
    assert!(context.in_literal);
    assert!(context.allows_literal_completion());
    assert_eq!(context.needle, "bu");
    assert!(should_open_completion_on_input(
        sql,
        sql.len(),
        true,
        Some(&context),
        Some(Dialect::MySql),
    ));

    let generated = "SELECT * FROM users WHERE name LIKE '%bu";
    let generated_context =
        extract_completion_context(generated, generated.len(), Some(Dialect::MySql));
    assert!(generated_context.in_literal);
    assert!(!generated_context.allows_literal_completion());
    assert!(engine().complete(generated, generated.len()).is_empty());
    assert!(!should_open_completion_on_input(
        generated,
        generated.len(),
        true,
        Some(&generated_context),
        Some(Dialect::MySql),
    ));
}

#[test]
fn mysql_keywords_and_identifier_lexing_follow_prd() {
    let keywords = keyword_completions(Some(Dialect::MySql), Some("8.0.44"));
    for expected in [
        "CALL", "SHOW", "LIMIT", "AUTO_INCREMENT", "REPLACE", "IGNORE", "COMMIT", "ROLLBACK",
        "SAVEPOINT", "START", "OUTFILE", "DUMPFILE", "FIELDS", "TERMINATED", "ALGORITHM",
        "INPLACE", "ENUM", "JSON", "VISIBLE", "INVISIBLE", "ENFORCED", "RECURSIVE",
    ] {
        assert!(keywords.contains(&expected.to_string()), "mysql missing {expected}");
    }

    // Backtick identifiers stay intact and are not mistaken for keywords.
    assert_has("SELECT * FROM `users` WHERE ", &["addtime", "email", "id", "name"]);
    // `#` line comments are skipped by the MySQL tokenizer.
    assert_has("# comment\nSELECT * FROM users WHERE ", &["addtime", "email", "id"]);
    // Double-quoted strings are literals, not identifiers.
    assert_has("SELECT * FROM users WHERE name = \"from\" AND ", &["id", "name", "status", "AND"]);
    let literal = "SELECT * FROM users WHERE name = 'abc";
    let context = extract_completion_context(literal, literal.len(), Some(Dialect::MySql));
    assert!(context.in_literal);
    assert_empty(literal);
}

#[test]
fn mysql_select_query_tail_and_join_completion_follow_prd() {
    // SELECT modifiers / from / join keywords
    assert_has("SELECT ", &["DISTINCT", "DISTINCTROW", "COUNT"]);
    assert_has("SELECT * FROM ", &["users", "orders", "v_users"]);
    assert_has("INSERT INTO ", &["users", "orders"]);
    assert_has("SELECT * FROM users ", &[
        "JOIN", "INNER JOIN", "LEFT JOIN", "RIGHT JOIN", "CROSS JOIN", "NATURAL JOIN",
        "STRAIGHT_JOIN", "WHERE", "GROUP BY", "ORDER BY", "LIMIT", "UNION", "FOR UPDATE",
    ]);
    assert_has("SELECT * FROM users INNER ", &["JOIN"]);
    assert_has("SELECT * FROM users LEFT ", &["OUTER", "JOIN"]);
    assert_has("SELECT * FROM users LEFT OUTER ", &["JOIN"]);
    assert_has("SELECT * FROM users RIGHT ", &["OUTER", "JOIN"]);
    assert_has("SELECT * FROM users CROSS ", &["JOIN"]);
    assert_has("SELECT * FROM users NATURAL ", &["JOIN", "LEFT", "RIGHT"]);
    assert_has("SELECT * FROM users NATURAL LEFT ", &["OUTER", "JOIN"]);
    assert_absent("SELECT * FROM users FULL ", &["JOIN", "OUTER"]);
    assert_has("SELECT * FROM users JOIN ", &["orders", "users"]);
    assert_has("SELECT * FROM users JOIN orders o ", &["ON", "USING"]);
    assert_has("SELECT * FROM users JOIN orders o ON ", &["id", "addtime", "amount", "user_id"]);
    assert_has("SELECT * FROM users JOIN orders o USING ", &["("]);
    assert_has("SELECT * FROM users JOIN orders o USING (", &["id", "user_id", "amount", "name"]);
    assert_has("SELECT * FROM users JOIN orders o USING (user_", &["user_id"]);

    // Expressions and query tails
    assert_has("SELECT * FROM users WHERE ", &["addtime", "email", "id", "name", "status"]);
    assert_has("SELECT * FROM users WHERE addtime = ", &["addtime", "id", "NOW", "DATE_ADD"]);
    assert_has("SELECT * FROM users WHERE addtime = 1 ", &["AND", "OR", "GROUP BY", "ORDER BY", "LIMIT"]);
    assert_has("SELECT * FROM users GROUP BY status ", &["ASC", "DESC", "WITH ROLLUP", "HAVING", "ORDER BY"]);
    assert_has("SELECT * FROM users GROUP BY status WITH ", &["ROLLUP"]);
    assert_has("SELECT * FROM users HAVING COUNT(*) > 1 ", &["ORDER BY", "LIMIT", "WINDOW"]);
    assert_has("SELECT * FROM users ORDER BY id ", &["ASC", "DESC", "LIMIT", "FOR UPDATE"]);
    assert_empty("SELECT * FROM users LIMIT ");
    assert_has("SELECT * FROM users LIMIT 10 ", &["OFFSET", "FOR UPDATE", "UNION"]);
    assert_has("SELECT * FROM users FOR ", &["UPDATE", "SHARE"]);
    assert_has("SELECT * FROM users FOR UPDATE ", &["OF", "NOWAIT", "SKIP LOCKED"]);
    assert_has("SELECT * FROM users FOR UPDATE OF ", &["users"]);
    assert_has("SELECT * FROM users FOR SHARE ", &["OF", "NOWAIT", "SKIP LOCKED"]);
    assert_has("SELECT * FROM users LOCK IN ", &["SHARE"]);
    assert_has("SELECT * FROM users LOCK IN SHARE ", &["MODE"]);
    assert_has("SELECT * FROM users WINDOW w AS (", &["PARTITION BY", "ORDER BY", "ROWS", "RANGE"]);
    assert_has(
        "SELECT ROW_NUMBER() OVER (PARTITION BY status ORDER BY id) FROM users WHERE ",
        &["id", "status"],
    );
    assert_has("SELECT * FROM users INTO ", &["OUTFILE", "DUMPFILE"]);
    assert_has("SELECT * FROM users INTO OUTFILE ", &[]);
    assert_has("SELECT * FROM users INTO OUTFILE 'f' ", &["CHARACTER SET", "FIELDS", "LINES"]);
    assert_has("SELECT * FROM users INTO OUTFILE 'f' FIELDS ", &["TERMINATED BY", "OPTIONALLY ENCLOSED BY", "ENCLOSED BY", "ESCAPED BY"]);
    assert_has("SELECT * FROM users INTO OUTFILE 'f' LINES ", &["STARTING BY", "TERMINATED BY"]);
    assert_has("SELECT * FROM users UNION ", &["ALL", "DISTINCT", "SELECT", "TABLE", "VALUES"]);
    assert_has("SELECT * FROM users UNION ALL ", &["SELECT", "TABLE", "VALUES"]);
    assert_has("SELECT * FROM users INTERSECT ", &["ALL", "DISTINCT", "SELECT"]);
    assert_has("SELECT * FROM users EXCEPT ", &["ALL", "DISTINCT", "SELECT"]);

    // TABLE / VALUES query forms
    assert_has("TABLE ", &["users", "orders"]);
    assert_has("TABLE users ", &["ORDER BY", "LIMIT"]);
    assert_has("TABLE users ORDER BY ", &["id", "name", "addtime"]);
    assert_has("TABLE users ORDER BY id ", &["ASC", "DESC", "LIMIT"]);
    assert_has("VALUES ", &["ROW"]);

    // Optimizer hints
    let hint = "SELECT /*+ ";
    assert_eq!(clause(hint), "mysql-optimizer-hint");
    assert_has(hint, &["MAX_EXECUTION_TIME", "NO_MERGE", "JOIN_ORDER", "SET_VAR", "QB_NAME"]);
    assert_has("SELECT /*+ SET_VAR(", &["sql_mode", "autocommit", "time_zone"]);
}

#[test]
fn mysql_index_hints_and_partition_lists_complete_indexes() {
    assert_has("SELECT * FROM users USE ", &["INDEX", "KEY"]);
    assert_has("SELECT * FROM users USE INDEX ", &["FOR", "("]);
    assert_has("SELECT * FROM users USE INDEX FOR ", &["JOIN", "ORDER BY", "GROUP BY"]);
    assert_has("SELECT * FROM users USE INDEX FOR ORDER BY ", &["("]);
    assert_has("SELECT * FROM users USE INDEX (", &["PRIMARY", "idx_users_email"]);
    assert_has("SELECT * FROM users USE INDEX (idx_users_email, ", &["PRIMARY", "idx_users_email"]);
    assert_has("SELECT * FROM users FORCE INDEX (", &["PRIMARY", "idx_users_email"]);
    assert_has("SELECT * FROM users IGNORE KEY (", &["PRIMARY", "idx_users_email"]);
    let sql = "SELECT * FROM users USE INDEX (";
    let items = engine().complete(sql, sql.len());
    let index = items
        .iter()
        .find(|item| item.label == "idx_users_email")
        .expect("index completion");
    assert_eq!(index.kind, CompletionKind::Index);
    assert!(index.detail.contains("email"));
    assert_eq!(
        clause("SELECT * FROM users USE INDEX FOR ORDER BY (idx_users_email) "),
        "mysql-from-after-source"
    );
    assert_has("SELECT * FROM users PARTITION (", &["p0", "p1", "p_future"]);
}

#[test]
fn mysql_dml_and_load_data_completion_follow_prd() {
    // INSERT / REPLACE
    assert_has("INSERT ", &["LOW_PRIORITY", "DELAYED", "HIGH_PRIORITY", "IGNORE", "INTO", "users"]);
    assert_has("INSERT INTO ", &["users", "orders"]);
    assert_has("INSERT INTO users ", &["(", "PARTITION", "VALUES", "VALUE", "SET", "SELECT", "TABLE", "WITH"]);
    assert_has("INSERT INTO users (", &["id", "name", "email", "addtime", "status"]);
    assert_has("INSERT IGNORE INTO users (id, ", &["id", "name", "email"]);
    assert_has("REPLACE INTO users (name, ", &["id", "name", "email"]);
    assert_has("INSERT INTO users (id, name) ", &["VALUES", "SET", "SELECT", "TABLE"]);
    assert_has("INSERT INTO users (id, name) VALUES ", &["("]);
    assert_has("INSERT INTO users (id, name) VALUES (", &["DEFAULT", "NULL", "NOW"]);
    assert_has("INSERT INTO users (id, name) VALUES (1, 'a') ", &["ON DUPLICATE KEY UPDATE", "AS"]);
    assert_absent("INSERT INTO users (id, name) VALUES (1, 'a') ", &["RETURNING"]);
    assert_has("INSERT INTO users (id, name) VALUES (1, 'a') ON ", &["DUPLICATE"]);
    assert_has("INSERT INTO users (id, name) VALUES (1, 'a') ON DUPLICATE KEY ", &["UPDATE"]);
    assert_has("INSERT INTO users (id, name) VALUES (1, 'a') ON DUPLICATE KEY UPDATE ", &["name", "email", "status"]);
    assert_has("INSERT INTO users (id, name) VALUES (1, 'a'), ", &["("]);
    assert_has("INSERT INTO users SET ", &["name", "email", "id"]);
    assert_has("INSERT INTO users SET name = ", &["NOW", "id", "CONCAT"]);

    // UPDATE / DELETE
    assert_has("UPDATE ", &["LOW_PRIORITY", "IGNORE", "users", "orders"]);
    assert_has("UPDATE users ", &["SET", "JOIN", "INNER JOIN", "LEFT JOIN", "STRAIGHT_JOIN"]);
    assert_has("UPDATE users SET ", &["id", "name", "email", "NOW"]);
    assert_has("UPDATE users SET name ", &["=", "+=", "-="]);
    assert_has("UPDATE users SET name = ", &["NOW", "CONCAT", "id", "status"]);
    assert_has("UPDATE users SET name = 'a' ", &["WHERE", "ORDER BY", "LIMIT"]);
    assert_has("UPDATE users SET name = 'a' WHERE id = 1 ", &["AND", "OR", "ORDER BY"]);
    assert_has("UPDATE users SET name = 'a' ORDER BY id ", &["ASC", "DESC", "LIMIT"]);
    assert_has("UPDATE users u JOIN orders o ", &["ON", "USING"]);
    assert_has("UPDATE users u JOIN orders o ON u.id = o.user_id SET ", &["name", "amount", "o", "u"]);
    assert_has("DELETE ", &["LOW_PRIORITY", "QUICK", "IGNORE", "FROM", "users"]);
    assert_has("DELETE FROM ", &["users", "orders"]);
    assert_has("DELETE FROM users ", &["WHERE", "ORDER BY", "LIMIT", "USING", "PARTITION"]);
    assert_has("DELETE FROM users WHERE ", &["id", "email", "status"]);
    assert_has("DELETE FROM users WHERE id = 1 ", &["AND", "OR", "ORDER BY"]);
    assert_has("DELETE FROM users ORDER BY id ", &["ASC", "DESC", "LIMIT"]);
    assert_empty("DELETE FROM users LIMIT 1 ");
    assert_has("DELETE FROM users USING ", &["users", "orders"]);
    assert_has("DELETE t1 FROM ", &["users", "orders"]);
    assert_has("DELETE users FROM users JOIN orders ON users.id = orders.user_id WHERE ", &["id", "amount", "user_id"]);

    // LOAD DATA / LOAD XML
    assert_has("LOAD ", &["DATA", "XML"]);
    assert_has("LOAD DATA ", &["LOW_PRIORITY", "CONCURRENT", "LOCAL", "INFILE"]);
    assert_has("LOAD DATA INFILE ", &[]);
    assert_has("LOAD DATA INFILE 'x' ", &["REPLACE", "IGNORE", "INTO"]);
    assert_has("LOAD DATA INFILE 'x' INTO ", &["TABLE"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE ", &["users", "orders"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE users ", &["CHARACTER SET", "FIELDS", "COLUMNS", "LINES", "SET", "PARTITION"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE users CHARACTER SET ", &["utf8mb4", "utf8mb3"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE users FIELDS ", &["TERMINATED BY", "OPTIONALLY ENCLOSED BY", "ENCLOSED BY", "ESCAPED BY"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE users FIELDS TERMINATED ", &["BY"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE users LINES ", &["STARTING BY", "TERMINATED BY"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE users IGNORE 1 ", &["LINES"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE users (", &["id", "name", "email"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE users SET ", &["name", "email", "id"]);
    assert_has("LOAD XML INFILE 'x' INTO TABLE users ROWS ", &["IDENTIFIED"]);
    assert_has("LOAD XML INFILE 'x' INTO TABLE users ROWS IDENTIFIED ", &["BY"]);

    // CALL / HANDLER
    assert_has("CALL ", &["sp_rebuild"]);
    assert_has("CALL sp_rebuild(", &["NOW", "CONCAT"]);
    assert_has("HANDLER users ", &["OPEN", "READ", "CLOSE"]);
    assert_has("HANDLER users OPEN ", &["AS"]);
    assert_has("HANDLER users READ ", &["PRIMARY", "idx_users_email"]);
    assert_has("HANDLER users READ idx_users_email ", &["FIRST", "NEXT", "PREV", "LAST", "=", "<="]);
}

#[test]
fn mysql_create_table_and_index_completion_follow_prd() {
    assert_has("CREATE ", &["TABLE", "VIEW", "INDEX", "UNIQUE", "FULLTEXT", "SPATIAL", "OR", "ALGORITHM", "DEFINER", "DATABASE", "SCHEMA", "PROCEDURE", "FUNCTION", "TRIGGER", "EVENT", "USER", "ROLE", "TABLESPACE", "SERVER"]);
    assert_has("CREATE OR ", &["REPLACE"]);
    assert_has("CREATE UNIQUE ", &["INDEX"]);
    assert_has("CREATE FULLTEXT ", &["INDEX"]);
    assert_has("CREATE SPATIAL ", &["INDEX"]);
    assert_has("CREATE TEMPORARY ", &["TABLE"]);
    assert_empty("CREATE TABLE ");
    assert_has("CREATE TABLE users ", &["(", "LIKE", "AS"]);
    assert_has("CREATE TABLE users (", &["PRIMARY", "UNIQUE", "FOREIGN", "CHECK", "CONSTRAINT", "INDEX", "KEY", "FULLTEXT", "SPATIAL"]);
    assert_has("CREATE TABLE users (id ", &["INT", "BIGINT", "VARCHAR", "DATETIME", "DECIMAL", "JSON", "ENUM"]);
    assert_has("CREATE TABLE users (id INT ", &["NOT", "NULL", "DEFAULT", "AUTO_INCREMENT", "PRIMARY", "UNIQUE", "COMMENT", "COLLATE", "CHECK", "REFERENCES", "GENERATED"]);
    assert_has("CREATE TABLE users (id INT NOT ", &["NULL"]);
    assert_has("CREATE TABLE users (id INT PRIMARY ", &["KEY"]);
    assert_has("CREATE TABLE users (id INT, ", &["PRIMARY", "UNIQUE", "FOREIGN", "CHECK", "INDEX", "KEY"]);
    assert_has("CREATE TABLE users (id INT, PRIMARY KEY (", &["id"]);
    assert_has("CREATE TABLE users (id INT, PRIMARY KEY (id) ", &["USING", "KEY_BLOCK_SIZE", "COMMENT", "VISIBLE"]);
    assert_has("CREATE TABLE users (id INT, INDEX idx (", &["id"]);
    assert_has("CREATE TABLE users (id INT, UNIQUE KEY uk (id) ", &["USING", "COMMENT"]);
    assert_has("CREATE TABLE users (id INT, FOREIGN KEY (", &["id"]);
    assert_has("CREATE TABLE users (id INT, CONSTRAINT fk FOREIGN KEY (id) REFERENCES ", &["users", "orders", "v_users"]);
    assert_has("CREATE TABLE users (id INT, CONSTRAINT fk FOREIGN KEY (id) REFERENCES orders (", &["id", "user_id", "amount"]);
    assert_has("CREATE TABLE users (id INT, CONSTRAINT fk FOREIGN KEY (id) REFERENCES orders (id) ON ", &["DELETE", "UPDATE"]);
    assert_has("CREATE TABLE users (id INT, CONSTRAINT fk FOREIGN KEY (id) REFERENCES orders (id) ON DELETE ", &["RESTRICT", "CASCADE", "SET NULL", "NO ACTION", "SET DEFAULT"]);
    assert_has("CREATE TABLE users (id INT, CONSTRAINT fk FOREIGN KEY (id) REFERENCES orders (id) MATCH ", &["FULL", "PARTIAL", "SIMPLE"]);
    assert_has("CREATE TABLE users (id INT, CHECK (", &["id"]);
    assert_has("CREATE TABLE users (id INT) ", &["ENGINE", "AUTO_INCREMENT", "DEFAULT", "CHARACTER SET", "COLLATE", "COMMENT", "ROW_FORMAT", "PARTITION", "AS", "SELECT"]);
    assert_has("CREATE TABLE users (id INT) ENGINE ", &["InnoDB", "MyISAM", "MEMORY"]);
    assert_has("CREATE TABLE users (id INT) ENGINE = ", &["InnoDB", "MyISAM"]);
    assert_has("CREATE TABLE users (id INT) DEFAULT CHARACTER SET ", &["utf8mb4", "utf8mb3", "latin1"]);
    assert_has("CREATE TABLE users (id INT) COLLATE ", &["utf8mb4_0900_ai_ci", "utf8mb4_general_ci"]);
    assert_has("CREATE TABLE users (id INT) ROW_FORMAT ", &["DEFAULT", "DYNAMIC", "COMPRESSED"]);
    assert_has("CREATE TABLE users (id INT, name VARCHAR(20) AS (CONCAT(", &["id", "name"]);
    assert_has("CREATE TABLE users (id INT, name VARCHAR(20) AS (CONCAT('a', id)) ", &["VIRTUAL", "STORED"]);
    assert_has("CREATE TABLE users (id DATETIME ON ", &["UPDATE"]);
    assert_has("CREATE TABLE users (id DATETIME ON UPDATE ", &["CURRENT_TIMESTAMP", "NOW"]);
    assert_has("CREATE TABLE users (id INT) PARTITION ", &["BY"]);
    assert_has("CREATE TABLE users (id INT) PARTITION BY ", &["HASH", "KEY", "RANGE", "LIST", "LINEAR", "COLUMNS"]);
    assert_has("CREATE TABLE users (id INT) PARTITION BY KEY (", &["id"]);
    assert_has("CREATE TABLE users (id INT) PARTITION BY HASH (id) ", &["PARTITIONS", "SUBPARTITION", "PARTITION"]);
    assert_has("CREATE TABLE new_users LIKE ", &["users", "orders"]);
    assert_has("CREATE TABLE new_users AS ", &["SELECT", "WITH", "TABLE", "VALUES"]);
    assert_has("CREATE TABLE new_users AS SELECT * FROM users WHERE ", &["id", "addtime"]);
    assert_has("CREATE TABLE new_users (id INT) AS SELECT * FROM users WHERE ", &["id", "addtime"]);

    // CREATE INDEX (PRD key section)
    assert_empty("CREATE INDEX ");
    assert_empty("CREATE UNIQUE INDEX ");
    assert_empty("CREATE FULLTEXT INDEX ");
    assert_has("CREATE INDEX ix ", &["USING", "ON"]);
    assert_has("CREATE INDEX ix USING ", &["BTREE", "HASH"]);
    assert_has("CREATE INDEX ix USING BTREE ON ", &["users", "orders"]);
    assert_has("CREATE INDEX ix ON ", &["users", "orders", "v_users"]);
    assert_has("CREATE INDEX ix ON users ", &["("]);
    assert_has("CREATE INDEX ix ON users (", &["id", "name", "email", "addtime"]);
    assert_has("CREATE INDEX ix ON users (email(191) ", &["ASC", "DESC"]);
    assert_has("CREATE INDEX ix ON users (email(191) DESC, ", &["id", "name", "email"]);
    assert_has("CREATE INDEX ix ON users (email(191) DESC, name ", &["id", "name", "email"]);
    assert_has("CREATE INDEX ix ON users ((LOWER(name))) ", &["USING", "KEY_BLOCK_SIZE", "COMMENT", "VISIBLE", "ALGORITHM", "LOCK"]);
    assert_has("CREATE INDEX ix ON users (id) USING ", &["BTREE", "HASH"]);
    assert_has("CREATE INDEX ix ON users (id) COMMENT ", &[]);
    assert_has("CREATE INDEX ix ON users (id) WITH ", &["PARSER"]);
    assert_has("CREATE FULLTEXT INDEX ft ON users (name) WITH PARSER ", &["ngram", "mecab"]);
    assert_has("CREATE INDEX ix ON users (id) ALGORITHM ", &["DEFAULT", "INPLACE", "COPY"]);
    assert_has("CREATE INDEX ix ON users (id) LOCK ", &["DEFAULT", "NONE", "SHARED", "EXCLUSIVE"]);
    assert_has("CREATE SPATIAL INDEX sp ON users (name) ", &["USING", "COMMENT", "VISIBLE"]);
    assert_has("DROP INDEX ", &["PRIMARY", "idx_users_email", "idx_orders_user"]);
    assert_has("DROP INDEX idx_users_email ON ", &["users", "orders"]);
    assert_has("DROP INDEX idx_users_email ON users ", &["ALGORITHM", "LOCK"]);
    assert_has("DROP INDEX idx_users_email ON users ALGORITHM ", &["DEFAULT", "INPLACE", "COPY"]);
}

#[test]
fn mysql_alter_table_and_drop_completion_follow_prd() {
    assert_has("ALTER ", &["TABLE", "VIEW", "DATABASE", "SCHEMA", "PROCEDURE", "FUNCTION", "USER", "INSTANCE"]);
    assert_has("ALTER TABLE ", &["users", "orders"]);
    assert_has("ALTER TABLE users ", &["ADD", "ALTER", "CHANGE", "MODIFY", "DROP", "RENAME", "CONVERT", "ENGINE", "ALGORITHM", "LOCK", "FORCE", "ORDER", "PARTITION"]);
    assert_has("ALTER TABLE users ADD ", &["COLUMN", "CONSTRAINT", "INDEX", "KEY", "UNIQUE", "FULLTEXT", "SPATIAL", "PRIMARY", "FOREIGN", "CHECK", "PARTITION"]);
    assert_empty("ALTER TABLE users ADD COLUMN ");
    assert_has("ALTER TABLE users ADD COLUMN age ", &["INT", "VARCHAR", "DATETIME", "DECIMAL"]);
    assert_has("ALTER TABLE users ADD COLUMN age INT ", &["NOT", "DEFAULT", "AFTER", "FIRST", "AUTO_INCREMENT"]);
    assert_has("ALTER TABLE users ADD COLUMN age INT FIRST ", &["ADD", "DROP", "MODIFY"]);
    assert_absent("ALTER TABLE users ADD COLUMN age INT FIRST ", &["id", "name", "email"]);
    assert_has("ALTER TABLE users ADD COLUMN age INT AFTER ", &["id", "name", "email"]);
    assert_has("ALTER TABLE users ADD INDEX ", &["USING", "("]);
    assert_has("ALTER TABLE users ADD INDEX idx (", &["id", "name", "email"]);
    assert_has("ALTER TABLE users ADD INDEX idx (name) ", &["USING", "COMMENT", "VISIBLE"]);
    assert_has("ALTER TABLE users ADD CONSTRAINT fk FOREIGN ", &["KEY"]);
    assert_has("ALTER TABLE users ADD CONSTRAINT fk FOREIGN KEY (id) REFERENCES ", &["orders", "users"]);
    assert_has("ALTER TABLE users ADD CONSTRAINT fk FOREIGN KEY (id) REFERENCES orders (", &["id", "user_id"]);
    assert_has("ALTER TABLE users ADD CONSTRAINT fk FOREIGN KEY (id) REFERENCES orders (id) ON DELETE ", &["CASCADE", "SET NULL"]);
    assert_has("ALTER TABLE users ADD CHECK (", &["id", "name"]);
    assert_has("ALTER TABLE users DROP ", &["COLUMN", "INDEX", "KEY", "PRIMARY", "FOREIGN", "CONSTRAINT", "CHECK", "PARTITION"]);
    assert_has("ALTER TABLE users DROP COLUMN ", &["id", "name", "email"]);
    assert_has("ALTER TABLE users DROP INDEX ", &["idx_users_email", "PRIMARY"]);
    assert_has("ALTER TABLE users DROP FOREIGN KEY ", &["fk_users_orders", "chk_users_name"]);
    assert_has("ALTER TABLE users MODIFY ", &["COLUMN", "id", "name", "email"]);
    assert_has("ALTER TABLE users CHANGE ", &["COLUMN", "id", "name", "email"]);
    assert_has("ALTER TABLE users RENAME ", &["COLUMN", "INDEX", "KEY", "TO", "AS"]);
    assert_has("ALTER TABLE users ALTER ", &["COLUMN", "INDEX", "CHECK", "CONSTRAINT"]);
    assert_has("ALTER TABLE users ALTER INDEX ", &["idx_users_email", "PRIMARY"]);
    assert_has("ALTER TABLE users ENGINE ", &["InnoDB", "MyISAM", "MEMORY"]);
    assert_has("ALTER TABLE users ALGORITHM = ", &["DEFAULT", "INPLACE", "COPY"]);
    assert_has("ALTER TABLE users LOCK = ", &["DEFAULT", "NONE", "SHARED", "EXCLUSIVE"]);
    assert_has("ALTER TABLE users ORDER ", &["BY"]);
    assert_has("ALTER TABLE users ORDER BY ", &["id", "name", "email"]);
    assert_has("ALTER TABLE users CONVERT ", &["TO"]);
    assert_has("ALTER TABLE users CONVERT TO CHARACTER SET ", &["utf8mb4", "utf8mb3"]);
    assert_has("ALTER TABLE users PARTITION ", &["BY"]);
    assert_has("ALTER TABLE users ADD PARTITION ", &["("]);
    assert_has("ALTER TABLE users DROP PARTITION ", &[]);
    assert_has("ALTER TABLE users TRUNCATE PARTITION ", &["ALL"]);
    assert_has("ALTER TABLE users REORGANIZE PARTITION p0 INTO ", &["("]);
    assert_has("ALTER TABLE users EXCHANGE PARTITION p0 WITH ", &["TABLE"]);
    assert_has("ALTER TABLE users EXCHANGE PARTITION p0 WITH TABLE ", &["users", "orders"]);
    assert_has("ALTER TABLE users EXCHANGE PARTITION p0 WITH TABLE orders ", &["WITHOUT"]);
    assert_has("ALTER TABLE users EXCHANGE PARTITION p0 WITH TABLE orders WITHOUT ", &["VALIDATION"]);
    assert_has("ALTER TABLE users REMOVE ", &["PARTITIONING"]);
    assert_has("ALTER TABLE users ANALYZE PARTITION ", &["ALL"]);

    // DROP / RENAME / TRUNCATE
    assert_has("DROP ", &["TABLE", "VIEW", "INDEX", "DATABASE", "SCHEMA", "PROCEDURE", "FUNCTION", "TRIGGER", "EVENT", "USER", "ROLE"]);
    assert_has("DROP TABLE ", &["IF", "users", "orders"]);
    assert_has("DROP TABLE IF ", &["EXISTS"]);
    assert_has("DROP TABLE IF EXISTS ", &["users", "orders"]);
    assert_has("DROP TABLE users ", &["RESTRICT", "CASCADE"]);
    assert_has("DROP VIEW ", &["IF", "users", "v_users"]);
    assert_has("DROP TRIGGER ", &["IF", "trg_users_ai"]);
    assert_has("TRUNCATE ", &["TABLE", "users", "orders"]);
    assert_has("TRUNCATE TABLE ", &["users", "orders"]);
    assert_has("RENAME ", &["TABLE", "USER"]);
    assert_has("RENAME TABLE ", &["users", "orders"]);
    assert_has("RENAME TABLE users ", &["TO"]);
    assert_empty("RENAME TABLE users TO ");
    assert_has("RENAME TABLE users TO users2, ", &["users", "orders"]);
}

#[test]
fn mysql_view_routine_trigger_event_and_admin_completion_follow_prd() {
    // Views
    assert_has("CREATE OR REPLACE ", &["VIEW"]);
    assert_has("CREATE VIEW v_users2 ", &["AS", "("]);
    assert_has("CREATE VIEW v_users2 AS ", &["SELECT", "WITH", "TABLE", "VALUES"]);
    assert_has("CREATE VIEW v_users2 AS SELECT * FROM users WHERE ", &["id", "addtime"]);
    assert_has("CREATE VIEW v_users2 AS SELECT * FROM users WITH ", &["CHECK", "CASCADED", "LOCAL"]);
    assert_has("CREATE VIEW v_users2 AS SELECT * FROM users WITH CASCADED ", &["CHECK"]);
    assert_has("CREATE VIEW v_users2 AS SELECT * FROM users WITH LOCAL CHECK ", &["OPTION"]);
    assert_has("ALTER VIEW v_users AS SELECT * FROM users WHERE ", &["id", "addtime"]);

    // Routines
    assert_empty("CREATE PROCEDURE ");
    assert_empty("CREATE FUNCTION ");
    assert_has("CREATE PROCEDURE sp_test ", &["("]);
    assert_has("CREATE PROCEDURE sp_test (", &["IN", "OUT", "INOUT"]);
    assert_has("CREATE PROCEDURE sp_test (IN ", &[]);
    assert_has("CREATE PROCEDURE sp_test (IN id ", &["INT", "VARCHAR", "DATETIME"]);
    assert_has("CREATE PROCEDURE sp_test (IN id INT) ", &["COMMENT", "LANGUAGE", "DETERMINISTIC", "SQL", "BEGIN", "SELECT"]);
    assert_has("CREATE FUNCTION fn_total (a INT) ", &["RETURNS"]);
    assert_has("CREATE FUNCTION fn_total (a INT) RETURNS ", &["INT", "VARCHAR", "DECIMAL"]);
    assert_has("CREATE FUNCTION fn_total (a INT) RETURNS INT ", &["RETURNS", "COMMENT", "DETERMINISTIC", "BEGIN", "RETURN"]);
    assert_has("CREATE PROCEDURE sp_test () BEGIN SELECT * FROM users WHERE ", &["id", "addtime"]);
    assert_has("CREATE PROCEDURE sp_test () BEGIN DECLARE v ", &["INT", "VARCHAR", "DATETIME"]);

    // Triggers
    assert_empty("CREATE TRIGGER ");
    assert_has("CREATE TRIGGER trg_users ", &["BEFORE", "AFTER"]);
    assert_has("CREATE TRIGGER trg_users BEFORE ", &["INSERT", "UPDATE", "DELETE"]);
    assert_has("CREATE TRIGGER trg_users BEFORE INSERT ", &["ON"]);
    assert_has("CREATE TRIGGER trg_users BEFORE INSERT ON ", &["users", "orders"]);
    assert_has("CREATE TRIGGER trg_users BEFORE INSERT ON users ", &["FOR"]);
    assert_has("CREATE TRIGGER trg_users BEFORE INSERT ON users FOR ", &["EACH"]);
    assert_has("CREATE TRIGGER trg_users BEFORE INSERT ON users FOR EACH ", &["ROW"]);
    assert_has("CREATE TRIGGER trg_users BEFORE INSERT ON users FOR EACH ROW ", &["FOLLOWS", "PRECEDES", "BEGIN", "SELECT", "SET"]);
    assert_has("CREATE TRIGGER trg_users BEFORE INSERT ON users FOR EACH ROW FOLLOWS ", &["trg_users_ai"]);
    assert_has("CREATE TRIGGER trg_users AFTER UPDATE ON users FOR EACH ROW BEGIN SET NEW.", &["id", "name", "email"]);
    assert_has("CREATE TRIGGER trg_users AFTER UPDATE ON users FOR EACH ROW BEGIN SELECT * FROM users WHERE ", &["id", "addtime"]);

    // Events
    assert_empty("CREATE EVENT ");
    assert_has("CREATE EVENT ev_cleanup ", &["ON"]);
    assert_has("CREATE EVENT ev_cleanup ON ", &["SCHEDULE"]);
    assert_has("CREATE EVENT ev_cleanup ON SCHEDULE ", &["AT", "EVERY"]);
    assert_has("CREATE EVENT ev_cleanup ON SCHEDULE EVERY ", &[]);
    assert_has("CREATE EVENT ev_cleanup ON SCHEDULE EVERY 1 ", &["SECOND", "MINUTE", "HOUR", "DAY", "WEEK", "MONTH", "YEAR"]);
    assert_has("CREATE EVENT ev_cleanup ON SCHEDULE EVERY 1 DAY ", &["ON COMPLETION", "ENABLE", "DISABLE", "COMMENT", "DO", "STARTS", "ENDS"]);
    assert_has("CREATE EVENT ev_cleanup ON SCHEDULE EVERY 1 DAY ON ", &["COMPLETION"]);
    assert_has("CREATE EVENT ev_cleanup ON SCHEDULE EVERY 1 DAY ON COMPLETION ", &["NOT", "PRESERVE"]);
    assert_has("CREATE EVENT ev_cleanup ON SCHEDULE EVERY 1 DAY DISABLE ON ", &["REPLICA"]);
    assert_has("CREATE EVENT ev_cleanup ON SCHEDULE AT CURRENT_TIMESTAMP DO ", &["SELECT", "INSERT", "UPDATE", "DELETE", "SET", "BEGIN"]);

    // Users / roles / privileges
    assert_has("CREATE USER ", &["IF"]);
    assert_has("CREATE USER 'u'@'%' ", &["IDENTIFIED BY", "IDENTIFIED WITH", "REQUIRE", "PASSWORD"]);
    assert_has("CREATE USER 'u'@'%' IDENTIFIED ", &["BY", "WITH"]);
    assert_has("CREATE USER 'u'@'%' IDENTIFIED BY ", &["RANDOM PASSWORD"]);
    assert_has("CREATE USER 'u'@'%' IDENTIFIED WITH ", &[]);
    assert_has("CREATE USER 'u'@'%' IDENTIFIED WITH plugin ", &["BY", "AS"]);
    assert_has("ALTER USER 'u'@'%' ", &["IDENTIFIED BY", "PASSWORD EXPIRE", "ACCOUNT LOCK", "ACCOUNT UNLOCK", "REQUIRE"]);
    assert_has("ALTER USER 'u'@'%' ACCOUNT ", &["LOCK", "UNLOCK"]);
    assert_has("CREATE ROLE ", &[]);
    assert_has("GRANT ", &["SELECT", "INSERT", "UPDATE", "DELETE", "ALL PRIVILEGES", "CREATE", "DROP", "ALTER", "EXECUTE", "USAGE"]);
    assert_has("GRANT SELECT ", &["ON", "TO", "(", ","]);
    assert_has("GRANT SELECT ON ", &["TABLE", "FUNCTION", "PROCEDURE", "*.*", "users"]);
    assert_has("GRANT SELECT ON *.* ", &["TO"]);
    assert_has("GRANT SELECT ON TABLE ", &["users", "orders"]);
    assert_has("GRANT SELECT ON FUNCTION ", &["fn_total"]);
    assert_has("GRANT SELECT ON PROCEDURE ", &["sp_rebuild"]);
    assert_has("GRANT SELECT ON users TO ", &[]);
    assert_has("GRANT SELECT ON users TO 'u' ", &["WITH GRANT OPTION", "AS"]);
    assert_has("GRANT SELECT ON users TO 'u' WITH GRANT ", &["OPTION"]);
    assert_has("REVOKE SELECT ON users FROM 'u' ", &["CASCADE", "RESTRICT"]);
    assert_has("SET ROLE ", &["DEFAULT", "NONE", "ALL", "EXCEPT"]);
    assert_has("SET DEFAULT ROLE ", &["NONE", "ALL"]);
    assert_has("SET DEFAULT ROLE r1 ", &["TO"]);

    // SHOW / DESCRIBE / EXPLAIN
    assert_has("SHOW ", &["DATABASES", "TABLES", "COLUMNS", "INDEX", "CREATE", "VARIABLES", "STATUS", "GRANTS", "TRIGGERS", "EVENTS", "ENGINES", "WARNINGS", "PROCESSLIST"]);
    assert_has("SHOW TABLES ", &["FROM", "IN", "LIKE", "WHERE"]);
    assert_has("SHOW TABLES FROM ", &["app", "shop"]);
    assert_has("SHOW COLUMNS ", &["FROM", "IN"]);
    assert_has("SHOW COLUMNS FROM ", &["users", "orders"]);
    assert_has("SHOW COLUMNS FROM users ", &["LIKE", "WHERE"]);
    assert_has("SHOW INDEX FROM ", &["users", "orders"]);
    assert_has("SHOW CREATE ", &["DATABASE", "TABLE", "VIEW", "PROCEDURE", "FUNCTION", "TRIGGER", "EVENT", "USER"]);
    assert_has("SHOW CREATE TABLE ", &["users", "orders"]);
    assert_has("SHOW CREATE VIEW ", &["v_users"]);
    assert_has("SHOW CREATE PROCEDURE ", &["sp_rebuild"]);
    assert_has("SHOW CREATE FUNCTION ", &["fn_total"]);
    assert_has("SHOW CREATE TRIGGER ", &["trg_users_ai"]);
    assert_absent("SHOW CREATE TRIGGER ", &["IF"]);
    assert_has("SHOW VARIABLES ", &["LIKE", "WHERE"]);
    assert_has("SHOW GLOBAL ", &["VARIABLES", "STATUS"]);
    assert_has("SHOW GLOBAL VARIABLES ", &["LIKE", "WHERE"]);
    assert_has("SHOW GRANTS ", &["FOR"]);
    assert_has("SHOW GRANTS FOR ", &[]);
    assert_has("SHOW GRANTS FOR 'u' ", &["USING"]);
    assert_has("SHOW WARNINGS ", &[]);
    assert_has("SHOW ENGINE ", &["INNODB", "MYISAM"]);
    assert_has("DESC ", &["users", "orders", "v_users"]);
    assert_has("DESC users ", &["id", "name", "email", "addtime"]);
    assert_has("EXPLAIN ", &["SELECT", "INSERT", "UPDATE", "DELETE", "FORMAT", "ANALYZE"]);
    assert_has("EXPLAIN FORMAT ", &["="]);
    assert_has("EXPLAIN FORMAT = ", &["TRADITIONAL", "JSON", "TREE"]);
    assert_has("EXPLAIN FORMAT = JSON ", &["SELECT", "INSERT", "UPDATE", "DELETE", "TABLE"]);
    assert_has("EXPLAIN ANALYZE ", &["SELECT", "TABLE"]);
    assert_has("EXPLAIN SELECT * FROM users WHERE ", &["id", "addtime"]);

    // Maintenance / admin
    assert_has("ANALYZE ", &["NO_WRITE_TO_BINLOG", "LOCAL", "TABLE"]);
    assert_has("ANALYZE TABLE ", &["users", "orders"]);
    assert_has("ANALYZE TABLE users ", &["FOR UPGRADE", "QUICK", "FAST", "MEDIUM", "EXTENDED", "CHANGED"]);
    assert_has("CHECK TABLE users ", &["QUICK", "EXTENDED"]);
    assert_has("CHECKSUM TABLE users ", &["QUICK", "EXTENDED"]);
    assert_has("OPTIMIZE TABLE users ", &["QUICK", "EXTENDED"]);
    assert_has("REPAIR TABLE users ", &["QUICK", "EXTENDED", "USE_FRM"]);
    assert_has("FLUSH ", &["PRIVILEGES", "TABLES", "LOGS", "STATUS"]);
    assert_has("KILL ", &["CONNECTION", "QUERY"]);
    assert_has("RESET ", &["QUERY", "MASTER", "REPLICA", "PERSIST"]);
    assert_has("RESET QUERY ", &["CACHE"]);
    assert_has("PURGE ", &["BINARY", "MASTER"]);
    assert_has("PURGE BINARY ", &["LOGS"]);
    assert_has("PURGE BINARY LOGS ", &["TO", "BEFORE"]);
}

#[test]
fn mysql_set_transactions_and_stored_programs_follow_prd() {
    assert_has("SET ", &["SESSION", "GLOBAL", "PERSIST", "NAMES", "CHARACTER", "TRANSACTION", "ROLE", "PASSWORD", "autocommit", "sql_mode"]);
    assert_has("SET SESSION ", &["TRANSACTION", "sql_mode", "autocommit"]);
    assert_has("SET GLOBAL ", &["sql_mode", "autocommit"]);
    assert_has("SET PERSIST ", &["sql_mode", "autocommit", "time_zone"]);
    assert_has("SET NAMES ", &["utf8mb4", "utf8mb3", "latin1"]);
    assert_has("SET NAMES utf8mb4 ", &["COLLATE"]);
    assert_has("SET CHARACTER ", &["SET"]);
    assert_has("SET CHARACTER SET ", &["utf8mb4", "utf8"]);
    assert_has("SET TRANSACTION ", &["ISOLATION", "READ"]);
    assert_has("SET TRANSACTION ISOLATION ", &["LEVEL"]);
    assert_has("SET TRANSACTION ISOLATION LEVEL ", &["READ", "REPEATABLE", "SERIALIZABLE"]);
    assert_has("SET TRANSACTION ISOLATION LEVEL READ ", &["COMMITTED", "UNCOMMITTED"]);
    assert_has("SET TRANSACTION ISOLATION LEVEL REPEATABLE ", &["READ"]);
    assert_has("SET TRANSACTION READ ", &["WRITE", "ONLY"]);
    assert_has("SET autocommit ", &["=", ":="]);
    assert_has("SET autocommit = ", &["ON", "OFF", "0", "1", "DEFAULT"]);
    assert_has("SET autocommit = 1, ", &["sql_mode", "autocommit"]);
    assert_has("SET @x ", &["=", ":="]);
    assert_has(
        "SET @@session.sql_mode = ",
        &["STRICT_TRANS_TABLES", "ONLY_FULL_GROUP_BY", "ANSI_QUOTES", "DEFAULT"],
    );

    assert_has("START ", &["TRANSACTION", "REPLICA", "GROUP_REPLICATION"]);
    assert_has("START TRANSACTION ", &["WITH CONSISTENT SNAPSHOT", "READ WRITE", "READ ONLY"]);
    assert_has("START TRANSACTION READ ", &["WRITE", "ONLY"]);
    assert_has("START TRANSACTION WITH ", &["CONSISTENT"]);
    assert_has("COMMIT ", &["WORK", "AND", "NO", "RELEASE"]);
    assert_has("COMMIT WORK ", &["AND", "NO", "RELEASE"]);
    assert_has("COMMIT AND ", &["CHAIN", "NO"]);
    assert_has("ROLLBACK ", &["WORK", "AND", "NO", "RELEASE"]);
    assert_has("ROLLBACK TO ", &["SAVEPOINT"]);
    assert_has("SAVEPOINT ", &[]);
    assert_has("RELEASE ", &["SAVEPOINT"]);
    assert_has("LOCK ", &["TABLES"]);
    assert_has("LOCK TABLES ", &["users", "orders"]);
    assert_has("LOCK TABLES users ", &["READ", "WRITE"]);
    assert_has("LOCK TABLES users READ ", &["LOCAL"]);
    assert_has("UNLOCK ", &["TABLES"]);
    assert_has("XA ", &["START", "BEGIN", "END", "PREPARE", "COMMIT", "ROLLBACK", "RECOVER"]);
    assert_has("XA END xid ", &["SUSPEND"]);
    assert_has("XA COMMIT xid ", &["ONE"]);
    assert_has("XA RECOVER ", &["CONVERT"]);

    // Stored-program statements
    assert_has("DECLARE ", &["CONTINUE", "EXIT", "UNDO"]);
    assert_has("DECLARE CONTINUE ", &["HANDLER"]);
    assert_has("DECLARE CONTINUE HANDLER FOR ", &["SQLSTATE", "SQLWARNING", "NOT FOUND", "SQLEXCEPTION"]);
    assert_has("DECLARE v ", &["INT", "VARCHAR", "DATETIME"]);
    assert_has("DECLARE v INT ", &["DEFAULT", "COLLATE"]);
    assert_has("DECLARE v INT DEFAULT ", &["NOW", "CONCAT"]);
    assert_has("DECLARE cur CURSOR ", &["FOR"]);
    assert_has("DECLARE cur CURSOR FOR ", &["SELECT", "WITH", "TABLE", "VALUES"]);
    assert_has("DECLARE cond CONDITION ", &["FOR"]);
    assert_has("IF x = 1 ", &["THEN"]);
    assert_has("IF x = 1 THEN ", &["SELECT", "INSERT", "UPDATE", "DELETE", "SET", "DECLARE", "IF", "BEGIN", "RETURN", "SIGNAL"]);
    assert_has("ELSEIF x ", &["THEN"]);
    assert_has("ELSE ", &["SELECT", "SET", "BEGIN"]);
    assert_has("END ", &["IF", "CASE", "LOOP", "REPEAT", "WHILE"]);
    assert_has("CASE ", &["WHEN"]);
    assert_has("WHEN x ", &["THEN"]);
    assert_has("WHILE x = 1 ", &["DO"]);
    assert_has("REPEAT ", &["SELECT", "SET", "BEGIN"]);
    assert_has("UNTIL ", &["NOW", "CONCAT"]);
    assert_has("LEAVE ", &[]);
    assert_has("ITERATE ", &[]);
    assert_has("RETURN ", &["NOW", "CONCAT"]);
    assert_has("SIGNAL ", &["SQLSTATE"]);
    assert_has("SIGNAL SQLSTATE '45000' ", &["SET"]);
    assert_has("SIGNAL SQLSTATE '45000' SET ", &["MESSAGE_TEXT", "MYSQL_ERRNO", "TABLE_NAME"]);
    assert_has("SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT ", &["="]);
    assert_has("RESIGNAL ", &["SQLSTATE"]);
    assert_has("GET ", &["CURRENT", "STACKED"]);
    assert_has("GET CURRENT ", &["DIAGNOSTICS"]);
    assert_has("FETCH ", &["NEXT", "PRIOR", "FIRST", "LAST", "ABSOLUTE", "RELATIVE", "FROM"]);
    assert_has("FETCH NEXT ", &["FROM"]);
    assert_has("CLOSE ", &[]);
}

#[test]
fn mysql_auto_open_and_edge_positions_avoid_noise() {
    let context = |sql: &str| extract_completion_context(sql, sql.len(), Some(Dialect::MySql));
    for sql in [
        "SELECT * FROM users ",
        "SELECT * FROM users WHERE ",
        "SELECT * FROM users WHERE addtime = ",
        "SELECT * FROM users ORDER BY id ",
        "SELECT * FROM users GROUP BY id ",
        "SELECT * FROM users USE INDEX ",
        "SELECT * FROM users USE INDEX (",
        "INSERT INTO users ",
        "INSERT INTO users (",
        "UPDATE users SET name ",
        "UPDATE users SET name = ",
        "ALTER TABLE users ",
        "ALTER TABLE users ADD ",
        "CREATE TABLE users (",
        "CREATE TABLE users (id ",
        "CREATE TABLE users (id INT ",
        "CREATE INDEX ix ON users (",
        "SELECT * FROM users JOIN orders USING (",
        "SELECT /*+ ",
        "WITH cte ",
        "SELECT CAST(id AS ",
        "SELECT EXTRACT(YEAR ",
        "SELECT * FROM users FOR UPDATE SKIP ",
        "SELECT * FROM users FOR UPDATE OF users ",
        "SELECT * FROM users USE INDEX (idx_users_email) , ",
        "SELECT CASE WHEN id = 1 ",
        "SELECT /*+ SET_VAR(sort_buffer_size ",
        "SELECT * FROM JSON_TABLE(profile, '$.x' COLUMNS (item_id INT PATH '$.id')) AS jt WHERE jt.",
    ] {
        let ctx = context(sql);
        assert!(
            should_open_completion_on_input(sql, sql.len(), true, Some(&ctx), Some(Dialect::MySql)),
            "{sql:?} clause={:?}",
            ctx.clause
        );
    }
    // No auto-open inside literals or `#` comments.
    for sql in [
        "SELECT * FROM users WHERE name = 'abc",
        "SELECT * FROM users WHERE name = \"abc",
        "SELECT * FROM users # comment",
    ] {
        let ctx = context(sql);
        assert!(
            !should_open_completion_on_input(sql, sql.len(), true, Some(&ctx), Some(Dialect::MySql)),
            "{sql:?} clause={:?}",
            ctx.clause
        );
    }

    // Positions where only a literal/free identifier is valid stay quiet.
    assert_empty("CREATE INDEX ");
    assert_empty("CREATE TABLE ");
    assert_empty("ALTER TABLE users ADD COLUMN ");
    assert_empty("SELECT * FROM users LIMIT ");
    assert_empty("SELECT * FROM users LIMIT 10, ");
    assert_empty("LOAD DATA INFILE ");
    assert_empty("SELECT * FROM users INTO OUTFILE ");

    // Trigger `NEW.` / `OLD.` qualifier resolves to the trigger table columns.
    assert_has(
        "CREATE TRIGGER trg AFTER UPDATE ON users FOR EACH ROW SET NEW.",
        &["id", "name", "email", "addtime"],
    );
    assert_has(
        "CREATE TRIGGER trg AFTER UPDATE ON users FOR EACH ROW SET OLD.",
        &["id", "name", "email", "addtime"],
    );

    // Double-quoted and backtick quoted identifiers / literals.
    assert_has("SELECT * FROM users WHERE `name` = ", &["id", "name", "email"]);
    assert_has("WITH cte AS (SELECT id, name FROM users) SELECT cte.", &["id", "name"]);
    assert_has("SELECT * FROM (SELECT id, name FROM users) d WHERE d.", &["id", "name"]);
    assert_has("SELECT * FROM users u WHERE u.", &["id", "name", "email", "addtime"]);
}

#[test]
fn mysql_p0_gaps_are_covered() {
    // 1. CTE headers / multiple CTEs / CTE column lists.
    assert_empty("WITH a AS (SELECT 1), ");
    assert_has("WITH a AS (SELECT 1), b ", &["AS"]);
    assert_has("WITH a AS (SELECT 1), b AS ", &["("]);
    assert_empty("WITH a AS (SELECT 1), b AS (SELECT 2), ");
    assert_empty("WITH cte (id, ");
    assert_has("WITH cte (id, name) ", &["AS"]);
    assert_has("WITH cte (id, name) AS ", &["("]);
    assert_has("WITH cte (id, name) AS (", &["SELECT", "WITH", "TABLE", "VALUES"]);
    assert_has(
        "WITH a AS (SELECT id, name FROM users), b AS (SELECT id FROM orders) SELECT * FROM b WHERE b.",
        &["id"],
    );
    assert_has(
        "WITH a AS (SELECT id, name FROM users), b AS (SELECT id FROM orders) SELECT * FROM a WHERE a.",
        &["id", "name"],
    );

    // 2. CAST / CONVERT / EXTRACT / INTERVAL / CASE / expanded functions.
    assert_has(
        "SELECT CAST(id AS ",
        &["SIGNED", "UNSIGNED", "CHAR", "DECIMAL", "DATETIME", "JSON", "BINARY"],
    );
    assert_has("SELECT CAST(id AS CH", &["CHAR"]);
    assert_has("SELECT CAST(id AS CHAR ", &["CHARACTER SET"]);
    assert_has("SELECT CAST(id AS CHAR CHARACTER ", &["SET"]);
    assert_has("SELECT CAST(id AS CHAR CHARACTER SET ", &["utf8mb4", "utf8mb3"]);
    assert_empty("SELECT CAST(id AS SIGNED ");
    assert_has("SELECT CONVERT(id USING ", &["utf8mb4", "latin1"]);
    assert_has("SELECT CONVERT(id, ", &["SIGNED", "CHAR", "DECIMAL", "DATETIME"]);
    assert_has("SELECT EXTRACT(", &["YEAR", "MONTH", "DAY", "HOUR"]);
    assert_has("SELECT EXTRACT(YEAR ", &["FROM"]);
    assert_has("SELECT EXTRACT(YEAR FROM ", &["NOW", "CONCAT"]);
    assert_has(
        "SELECT * FROM users WHERE EXTRACT(YEAR FROM ",
        &["id", "name", "addtime", "NOW"],
    );
    assert_has(
        "SELECT * FROM users WHERE addtime > NOW() - INTERVAL 1 ",
        &["DAY", "HOUR", "MONTH", "YEAR"],
    );
    assert_has("SELECT DATE_ADD(addtime, INTERVAL 1 ", &["DAY", "HOUR", "MONTH"]);
    assert_has("SELECT CASE ", &["WHEN"]);
    assert_has("SELECT CASE WHEN id = 1 ", &["THEN"]);
    assert_has("SELECT CASE WHEN id = 1 THEN ", &["ABS", "NOW", "COUNT"]);
    assert_has("SELECT CASE WHEN id = 1 THEN 1 ", &["ELSE", "END", "WHEN"]);
    assert_has("SELECT CASE WHEN id = 1 THEN 1 ELSE 2 ", &["ELSE", "END"]);
    assert_has("SELECT ", &["ROW_NUMBER", "RANK", "LAG", "JSON_OBJECT", "JSON_ARRAY", "ST_AsText", "TRIM", "IF"]);

    // 3. Window frames and named-window tail.
    assert_has(
        "SELECT * FROM users WINDOW w AS (ROWS BETWEEN UNBOUNDED PRECEDING ",
        &["AND"],
    );
    assert_has("SELECT * FROM users WINDOW w AS (ROWS BETWEEN CURRENT ", &["ROW"]);
    assert_has(
        "SELECT * FROM users WINDOW w AS (ROWS BETWEEN CURRENT ROW AND ",
        &["CURRENT ROW", "UNBOUNDED FOLLOWING"],
    );
    assert_has(
        "SELECT * FROM users WINDOW w AS (ROWS BETWEEN CURRENT ROW AND CURRENT ROW ",
        &["EXCLUDE"],
    );
    assert_has(
        "SELECT * FROM users WINDOW w AS (ORDER BY id) ",
        &["ORDER BY", "LIMIT", "FOR UPDATE"],
    );
    assert_absent(
        "SELECT * FROM users WINDOW w AS (ORDER BY id) ",
        &["DISTINCT", "SELECT", "TABLE"],
    );

    // 4. Locking read tails and NEXT VALUE FOR false positive.
    assert_has("SELECT * FROM users FOR UPDATE SKIP ", &["LOCKED"]);
    assert_has("SELECT * FROM users FOR UPDATE OF users, ", &["users"]);
    assert_absent("SELECT * FROM users FOR UPDATE OF users, ", &["orders", "app", "shop"]);
    assert_has("SELECT * FROM users FOR UPDATE OF users ", &["NOWAIT", "SKIP LOCKED"]);
    assert_empty("SELECT * FROM users FOR UPDATE NOWAIT ");
    assert_empty("SELECT * FROM users FOR UPDATE OF users SKIP LOCKED ");
    assert_empty("SELECT * FROM users LOCK IN SHARE MODE ");
    let maria_clause = |sql: &str| {
        extract_completion_context(sql, sql.len(), Some(Dialect::MariaDb)).clause
    };
    assert_ne!(maria_clause("SELECT NEXT VALUE FOR "), "mysql-for-lock");
    assert_ne!(maria_clause("SELECT PREVIOUS VALUE FOR "), "mysql-for-lock");

    // 5. Index hint separator.
    assert_has(
        "SELECT * FROM users USE INDEX (idx_users_email) , ",
        &["USE", "IGNORE", "FORCE"],
    );
    assert_absent(
        "SELECT * FROM users USE INDEX (idx_users_email) , ",
        &["idx_users_email", "PRIMARY"],
    );
    assert_has(
        "SELECT * FROM users USE INDEX (idx_users_email) , USE ",
        &["INDEX", "KEY"],
    );

    // 6. Optimizer hint table arguments / SET_VAR.
    assert_has("SELECT /*+ NO_MERGE(", &["users", "orders"]);
    assert_has("SELECT /*+ NO_MERGE(us", &["users"]);
    assert_absent("SELECT /*+ NO_MERGE(us", &["orders"]);
    assert_has("SELECT /*+ JOIN_ORDER(users, ", &["orders", "users"]);
    assert_has("SELECT /*+ BKA(", &["users", "orders"]);
    assert_has("SELECT /*+ SET_VAR(sort_buffer_size ", &["="]);
    assert_has("SELECT /*+ SET_VAR(sort_buf", &["sort_buffer_size"]);

    // 7. FROM/JOIN USING tail, LATERAL, JSON_TABLE, PROCEDURE ANALYSE.
    assert_has(
        "SELECT * FROM users JOIN orders USING (id) ",
        &["JOIN", "WHERE", "ORDER BY"],
    );
    assert_absent(
        "SELECT * FROM users JOIN orders USING (id) ",
        &["app", "shop", "information_schema"],
    );
    assert_has(
        "SELECT * FROM LATERAL (SELECT id FROM users) l WHERE l.",
        &["id"],
    );
    assert_has(
        "SELECT * FROM JSON_TABLE(profile, '$.x' COLUMNS (item_id INT PATH '$.id', title VARCHAR(10) PATH '$.t')) AS jt WHERE jt.",
        &["item_id", "title"],
    );
    assert_has(
        "SELECT * FROM JSON_TABLE(profile, '$.x' COLUMNS (item_id INT PATH '$.id')) jt WHERE jt.",
        &["item_id"],
    );
    assert_has("SELECT * FROM users PROCEDURE ANALYSE (", &["id", "NOW"]);
    assert_eq!(
        clause("SELECT * FROM users PROCEDURE ANALYSE ("),
        "mysql-expression"
    );
    assert_absent("SELECT * FROM users PROCEDURE ANALYSE (", &["INOUT"]);

    // 8. Executable comments, `--` without whitespace, VALUES ROW.
    assert_has("/*!80000 SELECT * FROM users WHERE ", &["id", "name", "addtime"]);
    assert_has("SELECT /*!80000 * FROM users WHERE ", &["id", "name", "addtime"]);
    assert_has("SELECT 1--2 + ", &["NOW", "CONCAT", "COUNT"]);
    assert_has("VALUES ROW(1, 2), ROW(", &["NOW", "CONCAT"]);
    let ctx = extract_completion_context("SELECT 1--2 + ", 14, Some(Dialect::MySql));
    assert!(!ctx.in_literal);
}

#[test]
fn mysql_p1_ddl_gaps_are_covered() {
    // 1. Column-level PRIMARY/UNIQUE, CHARACTER SET, index_type USING, FK REFERENCES/actions.
    assert_has("CREATE TABLE users (id INT PRIMARY KEY ", &["NOT", "DEFAULT", "AUTO_INCREMENT", "COMMENT"]);
    assert_absent("CREATE TABLE users (id INT PRIMARY KEY ", &["INDEX"]);
    assert_has("CREATE TABLE users (id INT UNIQUE ", &["KEY", "NOT", "DEFAULT"]);
    assert_has("CREATE TABLE users (id VARCHAR(10) CHARACTER SET ", &["utf8mb4", "latin1"]);
    assert_has(
        "CREATE TABLE users (id VARCHAR(10) CHARACTER SET utf8mb4 ",
        &["NOT", "DEFAULT", "COLLATE"],
    );
    assert_has("CREATE TABLE users (id INT, PRIMARY KEY USING ", &["BTREE", "HASH"]);
    assert_has("CREATE TABLE users (id INT, PRIMARY KEY USING BTREE ", &["("]);
    assert_has("CREATE TABLE users (id INT, INDEX idx USING HASH ", &["("]);
    assert_has("CREATE TABLE users (id INT, UNIQUE KEY uk USING ", &["BTREE", "HASH"]);
    assert_has("CREATE TABLE users (id INT, FOREIGN KEY (id) ", &["REFERENCES"]);
    assert_has("CREATE TABLE users (id INT, FOREIGN KEY fk_name (id) ", &["REFERENCES"]);
    assert_has("ALTER TABLE users ADD CONSTRAINT fk FOREIGN KEY (id) ", &["REFERENCES"]);
    assert_has("ALTER TABLE users ADD FOREIGN KEY (id) ", &["REFERENCES"]);
    assert_has(
        "CREATE TABLE users (id INT, FOREIGN KEY (id) REFERENCES orders (id) ON DELETE SET ",
        &["NULL", "DEFAULT"],
    );
    assert_has(
        "CREATE TABLE users (id INT, FOREIGN KEY (id) REFERENCES orders (id) ON DELETE NO ",
        &["ACTION"],
    );
    assert_has(
        "CREATE TABLE users (id INT, FOREIGN KEY (id) REFERENCES orders (id) ON DELETE CASCADE ",
        &["ON"],
    );
    assert_empty(
        "CREATE TABLE users (id INT, FOREIGN KEY (id) REFERENCES orders (id) ON UPDATE CASCADE ",
    );
    assert_empty(
        "CREATE TABLE users (id INT, FOREIGN KEY (id) REFERENCES orders (id) ON DELETE CASCADE ON UPDATE CASCADE ",
    );
    assert_has("ALTER TABLE users ADD CONSTRAINT fk FOREIGN KEY (id) REFERENCES orders (id) ON DELETE SET ", &["NULL", "DEFAULT"]);
    assert_has("CREATE TABLE users (id INT) DEFAULT CHARACTER SET = ", &["utf8mb4"]);
    assert_has("CREATE TABLE users (id INT) CHARACTER SET = ", &["utf8mb4"]);
    assert_has("CREATE TABLE users (id INT) ENGINE = InnoDB DEFAULT CHARSET = ", &["utf8mb4"]);

    // 2. Partition expressions and definitions (CREATE / ALTER).
    assert_has("CREATE TABLE users (id INT) PARTITION BY RANGE (", &["id", "NOW"]);
    assert_has("CREATE TABLE users (id INT) PARTITION BY HASH (", &["id", "ABS"]);
    assert_has("CREATE TABLE users (id INT) PARTITION BY KEY (", &["id"]);
    assert_has("CREATE TABLE users (id INT) PARTITION BY RANGE COLUMNS (", &["id"]);
    assert_has("CREATE TABLE users (id INT) PARTITION BY HASH (id) (", &["PARTITION"]);
    assert_empty(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION ",
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 ",
        &["VALUES", "ENGINE", "COMMENT", "MAX_ROWS", "TABLESPACE"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES ",
        &["LESS THAN", "IN"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS ",
        &["THAN"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS THAN ",
        &["MAXVALUE", "("],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS THAN (",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 VALUES LESS THAN (10) ",
        &["VALUES", "ENGINE", "COMMENT"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY LIST (id) (PARTITION p0 VALUES IN (",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 ENGINE ",
        &["InnoDB", "MyISAM"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 ENGINE = ",
        &["InnoDB", "MyISAM"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 ENGINE = InnoDB ",
        &["VALUES", "ENGINE", "COMMENT"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 STORAGE ",
        &["ENGINE"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 COMMENT 'x' ",
        &["VALUES", "ENGINE"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0, ",
        &["PARTITION"],
    );
    assert_has(
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0, PARTITION p1 ",
        &["VALUES", "ENGINE"],
    );
    assert_has("ALTER TABLE users ADD PARTITION (", &["PARTITION"]);
    assert_has("ALTER TABLE users ADD PARTITION (PARTITION p0 ", &["VALUES", "ENGINE"]);
    assert_has(
        "ALTER TABLE users ADD PARTITION (PARTITION p0 VALUES IN (1) ",
        &["VALUES", "ENGINE"],
    );
    assert_has("ALTER TABLE users REORGANIZE PARTITION p0 ", &["INTO"]);
    assert_has("ALTER TABLE users REORGANIZE PARTITION p0 INTO (", &["PARTITION"]);
    assert_has(
        "ALTER TABLE users REORGANIZE PARTITION p0 INTO (PARTITION p0 VALUES LESS THAN (10), ",
        &["PARTITION"],
    );
    assert_has("ALTER TABLE users EXCHANGE PARTITION p0 ", &["WITH"]);
    assert_has("ALTER TABLE users EXCHANGE PARTITION p0 WITH ", &["TABLE"]);

    // 3. ALTER TABLE details.
    assert_has("ALTER TABLE users ALTER COLUMN name ", &["SET", "DROP"]);
    assert_has("ALTER TABLE users ALTER COLUMN name SET ", &["DEFAULT", "VISIBLE", "INVISIBLE"]);
    assert_has("ALTER TABLE users ALTER COLUMN name SET DEFAULT ", &["NOW", "CONCAT"]);
    assert_has("ALTER TABLE users ALTER COLUMN name DROP ", &["DEFAULT"]);
    assert_has("ALTER TABLE users ALTER COLUMN name DROP DEFAULT ", &["ADD", "DROP", "MODIFY"]);
    assert_has("ALTER TABLE users ALTER name ", &["SET", "DROP"]);
    assert_has("ALTER TABLE users DEFAULT COLLATE ", &["utf8mb4_0900_ai_ci", "utf8mb4_bin"]);
    assert_has("ALTER TABLE users DEFAULT COLLATE = ", &["utf8mb4_0900_ai_ci"]);
    assert_has("ALTER TABLE users DEFAULT CHARACTER SET = ", &["utf8mb4"]);
    assert_has("ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 ", &["COLLATE"]);
    assert_absent("ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 ", &["TO"]);
    assert_has(
        "ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 COLLATE ",
        &["utf8mb4_bin", "utf8mb4_general_ci"],
    );
    assert_has(
        "ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ",
        &["ADD", "ALTER", "MODIFY"],
    );
    assert_has(
        "ALTER TABLE users ALGORITHM = INPLACE LOCK = ",
        &["DEFAULT", "NONE", "SHARED", "EXCLUSIVE"],
    );
    assert_has("ALTER TABLE users ALGORITHM = INPLACE, ", &["ALGORITHM", "LOCK"]);
    assert_has("ALTER TABLE users ORDER BY name ASC, ", &["id", "name", "email"]);
    assert_has("ALTER TABLE users ORDER BY name ASC, age ", &["ASC", "DESC"]);
    assert_empty("ALTER TABLE users ADD COLUMN (");
    assert_has("ALTER TABLE users ADD COLUMN (age ", &["INT", "VARCHAR", "DATETIME"]);
    assert_empty("ALTER TABLE users ADD COLUMN (age INT, ");
    assert_has("ALTER TABLE users ADD COLUMN (age INT, b ", &["INT", "VARCHAR"]);
    assert_empty("ALTER TABLE users ADD (");
    assert_has("ALTER TABLE users ADD (age INT) ", &["FIRST", "AFTER", "NOT"]);
    assert_has("ALTER TABLE users ADD COLUMN age INT CHARACTER SET ", &["utf8mb4"]);
    assert_has("ALTER TABLE users ADD COLUMN age INT UNIQUE ", &["KEY", "NOT", "DEFAULT"]);
    assert_has("ALTER TABLE users MODIFY COLUMN name VARCHAR(10) CHARACTER SET ", &["utf8mb4"]);
    assert_has("ALTER TABLE users ADD COLUMN age INT PRIMARY KEY ", &["NOT", "DEFAULT"]);

    // 4. Function index expression columns.
    assert_has("CREATE INDEX ix ON users ((LOWER(", &["id", "name", "email"]);
    assert_has("CREATE INDEX ix ON users ((LOWER(name))) ", &["USING", "COMMENT", "ALGORITHM", "LOCK"]);

    // 5. Views: header algorithm/definer/security, ALTER header, WITH CHECK OPTION.
    assert_has("CREATE ALGORITHM ", &["UNDEFINED", "MERGE", "TEMPTABLE"]);
    assert_absent("CREATE ALGORITHM ", &["INPLACE", "COPY"]);
    assert_has("CREATE ALGORITHM = MERGE ", &["DEFINER", "SQL SECURITY", "VIEW"]);
    assert_empty("CREATE ALGORITHM = MERGE VIEW ");
    assert_has(
        "CREATE ALGORITHM = MERGE VIEW v AS SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );
    assert_has("CREATE DEFINER = CURRENT_USER ", &["SQL SECURITY", "VIEW"]);
    assert_has("CREATE SQL ", &["SECURITY"]);
    assert_has("CREATE SQL SECURITY ", &["DEFINER", "INVOKER"]);
    assert_has("CREATE SQL SECURITY DEFINER ", &["VIEW"]);
    assert_empty("CREATE SQL SECURITY DEFINER VIEW ");
    assert_has(
        "CREATE SQL SECURITY DEFINER VIEW v AS SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );
    assert_has(
        "CREATE VIEW v AS SELECT * FROM users WITH CHECK ",
        &["OPTION"],
    );
    assert_absent("CREATE VIEW v AS SELECT * FROM users WITH CHECK ", &["app", "shop", "orders"]);
    assert_empty("CREATE VIEW v AS SELECT * FROM users WITH CHECK OPTION ");
    assert_has("CREATE VIEW v AS SELECT * FROM users WITH CASCADED CHECK ", &["OPTION"]);
    assert_empty("CREATE VIEW v AS SELECT * FROM users WITH CASCADED CHECK OPTION ");
    assert_has(
        "ALTER ALGORITHM = MERGE VIEW v_users AS SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );
    assert_has(
        "ALTER DEFINER = CURRENT_USER VIEW v_users AS SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );

    // 6. Other DDL.
    assert_has("DROP DATABASE ", &["IF", "app", "shop"]);
    assert_has("DROP DATABASE IF ", &["EXISTS"]);
    assert_has("DROP DATABASE IF EXISTS ", &["app", "shop"]);
    assert_absent("DROP DATABASE IF EXISTS ", &["IF"]);
    assert_empty("DROP SPATIAL REFERENCE SYSTEM ");
    assert_absent("DROP SPATIAL REFERENCE SYSTEM ", &["TABLE", "VIEW", "INDEX"]);
    assert_has("DROP SPATIAL ", &["REFERENCE"]);
    assert_has("DROP SPATIAL REFERENCE ", &["SYSTEM"]);
    assert_has("CREATE SPATIAL ", &["INDEX", "REFERENCE"]);
    assert_has("CREATE SPATIAL REFERENCE ", &["SYSTEM"]);
    assert_empty("CREATE SPATIAL REFERENCE SYSTEM ");
    assert_has(
        "CREATE SERVER srv FOREIGN DATA WRAPPER mysql OPTIONS (",
        &["HOST", "DATABASE", "USER", "PASSWORD", "SOCKET", "OWNER", "PORT"],
    );
    assert_has("ALTER SERVER srv ", &["OPTIONS", "ONLINE"]);
    assert_has("ALTER SERVER srv OPTIONS (", &["HOST", "USER", "PASSWORD"]);
    assert_has("ALTER TABLESPACE ", &[]);
    assert_has(
        "ALTER TABLESPACE ts ",
        &["ADD DATAFILE", "DROP DATAFILE", "RENAME TO", "ENGINE", "ENCRYPTION"],
    );
    assert_has("ALTER TABLESPACE ts ADD ", &["DATAFILE"]);
    assert_has("ALTER TABLESPACE ts RENAME ", &["TO"]);
    assert_has("ALTER TABLESPACE ts ENGINE ", &["InnoDB", "MyISAM"]);
    assert_has(
        "ALTER LOGFILE GROUP lg ",
        &["ADD UNDOFILE", "ENGINE", "WAIT", "NO_WAIT"],
    );
    assert_has("ALTER LOGFILE GROUP lg ADD ", &["UNDOFILE"]);
    assert_has("ALTER LOGFILE GROUP lg ENGINE ", &["InnoDB", "MyISAM"]);
    assert_has("DROP LOGFILE ", &["GROUP"]);
    assert_empty("DROP LOGFILE GROUP lg ");
    assert_absent("DROP LOGFILE GROUP lg ", &["TABLE", "VIEW"]);
}

#[test]
fn mysql_p2_program_admin_gaps_are_covered() {
    // 1. DECLARE / handler condition lists / body dispatch.
    assert_has("DECLARE cur ", &["CURSOR", "CONDITION", "INT", "VARCHAR"]);
    assert_has("DECLARE v ", &["CURSOR", "CONDITION", "INT", "DATETIME"]);
    assert_has("DECLARE a, b ", &["INT", "VARCHAR"]);
    assert_absent("DECLARE a, b ", &["CURSOR"]);
    assert_has("DECLARE cur CURSOR FOR SELECT * FROM users WHERE ", &["id", "addtime"]);
    assert_has(
        "DECLARE CONTINUE HANDLER FOR SQLWARNING, ",
        &["SQLSTATE", "SQLWARNING", "NOT FOUND", "SQLEXCEPTION"],
    );
    assert_has("DECLARE CONTINUE HANDLER FOR NOT ", &["FOUND"]);
    assert_has(
        "DECLARE CONTINUE HANDLER FOR SQLSTATE '45000', ",
        &["SQLSTATE", "SQLWARNING", "NOT FOUND"],
    );
    assert_has(
        "DECLARE CONTINUE HANDLER FOR NOT FOUND SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN DECLARE CONTINUE HANDLER FOR NOT FOUND SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );

    // 2. SIGNAL / RESIGNAL / GET DIAGNOSTICS.
    assert_has("SIGNAL mycond ", &["SET"]);
    assert_absent("SIGNAL mycond ", &["SQLSTATE"]);
    assert_has("SIGNAL mycond SET ", &["MESSAGE_TEXT", "MYSQL_ERRNO", "TABLE_NAME"]);
    assert_has("SIGNAL mycond SET MESSAGE_TEXT ", &["="]);
    assert_has(
        "SIGNAL SQLSTATE '45000' ",
        &["SET"],
    );
    assert_has(
        "SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = ",
        &["NOW", "CONCAT", "COUNT"],
    );
    assert_has(
        "SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'x', ",
        &["MESSAGE_TEXT", "MYSQL_ERRNO", "TABLE_NAME"],
    );
    assert_has("RESIGNAL ", &["SQLSTATE"]);
    assert_has("RESIGNAL SET ", &["MESSAGE_TEXT", "MYSQL_ERRNO"]);
    assert_has("GET CURRENT DIAGNOSTICS @c ", &["="]);
    assert_has(
        "GET CURRENT DIAGNOSTICS @c = ",
        &["NUMBER", "ROW_COUNT", "MESSAGE_TEXT", "MYSQL_ERRNO", "TABLE_NAME"],
    );
    assert_has("GET STACKED DIAGNOSTICS CONDITION 1 @p ", &["="]);
    assert_has(
        "GET STACKED DIAGNOSTICS CONDITION 1 @p = ",
        &["MESSAGE_TEXT", "RETURNED_SQLSTATE", "COLUMN_NAME"],
    );
    assert_eq!(
        clause("GET CURRENT DIAGNOSTICS "),
        "mysql-diagnostics-target"
    );
    assert_eq!(
        clause("GET CURRENT DIAGNOSTICS @a = NUMBER, "),
        "mysql-diagnostics-target"
    );

    // 3. Routines / events / labels.
    assert_has(
        "CREATE FUNCTION f() RETURNS INT DETERMINISTIC RETURN ",
        &["NOW", "CONCAT", "COUNT"],
    );
    assert_has(
        "CREATE FUNCTION f() RETURNS INT DETERMINISTIC RETURN (",
        &["NOW", "CONCAT", "COUNT"],
    );
    assert_has("CREATE FUNCTION f() RETURNS INT BEGIN RETURN ", &["NOW", "CONCAT"]);
    assert_has(
        "CREATE PROCEDURE p() COMMENT 'x' ",
        &["COMMENT", "LANGUAGE", "BEGIN", "SELECT"],
    );
    assert_has(
        "CREATE FUNCTION f() RETURNS INT COMMENT 'x' ",
        &["RETURNS", "DETERMINISTIC", "BEGIN", "RETURN"],
    );
    assert_has(
        "CREATE PROCEDURE p() BEGIN lbl: LOOP SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );
    assert_has("CREATE PROCEDURE p() BEGIN lbl: LOOP ", &["SELECT", "SET", "BEGIN"]);
    assert_has(
        "CREATE TRIGGER trg BEFORE INSERT ON users FOR EACH ROW BEGIN lbl: LOOP SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY COMMENT 'x' ",
        &["ON COMPLETION", "ENABLE", "DISABLE", "DO"],
    );
    assert_has("CREATE EVENT ev ON SCHEDULE AT ", &["NOW", "CONCAT", "CURRENT_TIMESTAMP"]);
    assert_has("CREATE EVENT ev ON SCHEDULE EVERY 1 DAY STARTS ", &["NOW", "CONCAT"]);
    assert_has("CREATE EVENT ev ON SCHEDULE EVERY 1 DAY ENDS ", &["NOW", "CONCAT"]);
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY DO BEGIN IF x THEN SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY DO BEGIN SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );

    // 4. HANDLER.
    assert_has("HANDLER users READ ", &["PRIMARY", "idx_users_email"]);
    assert_has(
        "HANDLER users READ idx_users_email ",
        &["FIRST", "NEXT", "PREV", "LAST", "=", "<="],
    );
    assert_has(
        "HANDLER users READ idx_users_email FIRST ",
        &["WHERE", "LIMIT"],
    );
    assert_has("HANDLER users READ idx_users_email = ", &["("]);
    assert_has("HANDLER users READ idx_users_email <= ", &["("]);
    assert_has("HANDLER users READ idx_users_email = (", &["NOW", "CONCAT"]);
    assert_has(
        "HANDLER users READ idx_users_email = (1) ",
        &["WHERE", "LIMIT"],
    );
    assert_has(
        "HANDLER users READ idx_users_email = (1) WHERE ",
        &["id", "name", "email"],
    );
    assert_has(
        "HANDLER users READ idx_users_email FIRST WHERE ",
        &["id", "name", "email"],
    );
    assert_empty(
        "HANDLER users READ idx_users_email = (1) WHERE id = 1 LIMIT ",
    );
    assert_empty("HANDLER users OPEN AS h ");
    assert_empty("HANDLER users OPEN AS ");
    assert_empty("HANDLER users CLOSE ");

    // 5. EXPLAIN / DESCRIBE.
    assert_has("DESC SELECT * FROM users WHERE ", &["id", "name", "addtime"]);
    assert_has("DESCRIBE SELECT * FROM users WHERE ", &["id", "name", "addtime"]);
    assert_has(
        "DESCRIBE FORMAT = JSON SELECT * FROM users WHERE ",
        &["id", "name", "addtime"],
    );
    assert_has("EXPLAIN INSERT INTO users (", &["id", "name", "email"]);
    assert_has("DESCRIBE INSERT INTO users (", &["id", "name", "email"]);
    assert_has("EXPLAIN REPLACE INTO users (", &["id", "name", "email"]);
    assert_has("EXPLAIN FORMAT = JSON INSERT INTO users (", &["id", "name", "email"]);
    assert_has("EXPLAIN FOR CONNECTION 1 ", &["FORMAT"]);
    assert_absent("EXPLAIN FOR CONNECTION 1 ", &["="]);
    assert_has("EXPLAIN FOR CONNECTION 1 FORMAT ", &["="]);
    assert_has(
        "EXPLAIN FOR CONNECTION 1 FORMAT = ",
        &["TRADITIONAL", "JSON", "TREE"],
    );

    // 6. SET / system variables.
    assert_has("SET @@", &["autocommit", "sql_mode", "time_zone"]);
    assert_has("SET @@session.", &["autocommit", "sql_mode"]);
    assert_has("SET @@global.", &["autocommit", "sql_mode"]);
    assert_has("SET @@session.sql", &["sql_mode", "sql_safe_updates"]);
    assert_has("SET @@session.sql_mode ", &["=", ":="]);
    assert_has(
        "SET @@session.sql_mode = ",
        &["STRICT_TRANS_TABLES", "ONLY_FULL_GROUP_BY", "DEFAULT"],
    );
    assert_has("SET @@session.autocommit = ", &["ON", "OFF", "0", "1"]);
    assert_has("SET binlog_format = ", &["ROW", "STATEMENT", "MIXED"]);
    assert_has("SET gtid_mode = ", &["OFF", "ON", "OFF_PERMISSIVE", "ON_PERMISSIVE"]);
    assert_has("SELECT @@", &["autocommit", "sql_mode", "version"]);
    assert_has("SELECT @@session.", &["autocommit", "sql_mode"]);
    assert_has("SELECT @@version", &["version"]);
    assert_has("SET @x := ", &["NOW", "CONCAT", "COUNT"]);
    assert_absent("SET @x := ", &[":="]);
    assert_has("SET @x = ", &["NOW", "CONCAT"]);

    // 7. LOCK TABLES / FLUSH / RESET / SHOW PROFILE.
    assert_has("LOCK TABLES users ", &["READ", "WRITE"]);
    assert_empty("LOCK TABLES users AS ");
    assert_has("LOCK TABLES users AS u ", &["READ", "WRITE"]);
    assert_has("LOCK TABLES users u ", &["READ", "WRITE"]);
    assert_has("LOCK TABLES users READ ", &["LOCAL"]);
    assert_empty("LOCK TABLES users WRITE ");
    assert_has("LOCK TABLES users READ, ", &["users", "orders"]);
    assert_has("FLUSH TABLES ", &["WITH", "users", "orders"]);
    assert_has("FLUSH TABLES WITH ", &["READ"]);
    assert_has("FLUSH TABLES WITH READ ", &["LOCK"]);
    assert_empty("FLUSH TABLES WITH READ LOCK ");
    assert_has("FLUSH TABLES users ", &["users", "orders"]);
    assert_has("FLUSH TABLES users, ", &["orders", "users"]);
    assert_has("FLUSH BINARY ", &["LOGS"]);
    assert_has("FLUSH ENGINE ", &["LOGS"]);
    assert_has("FLUSH ERROR ", &["LOGS"]);
    assert_has("FLUSH GENERAL ", &["LOGS"]);
    assert_has("FLUSH SLOW ", &["LOGS"]);
    assert_has("FLUSH RELAY ", &["LOGS"]);
    assert_has("RESET PERSIST IF ", &["EXISTS"]);
    assert_has("RESET PERSIST IF EXISTS ", &["autocommit", "sql_mode"]);
    assert_has("RESET PERSIST_ONLY ", &["autocommit", "sql_mode"]);
    assert_has(
        "SHOW PROFILE ",
        &["ALL", "CPU", "MEMORY", "SOURCE", "FOR", "LIMIT"],
    );
    assert_has("SHOW PROFILE FOR ", &["QUERY"]);

    // 8. User/account/privilege option chains.
    assert_has(
        "CREATE USER 'u'@'%' REQUIRE SSL ",
        &["AND", "CIPHER", "ISSUER", "SUBJECT"],
    );
    assert_absent("CREATE USER 'u'@'%' REQUIRE SSL ", &["IDENTIFIED BY"]);
    assert_has(
        "CREATE USER 'u'@'%' REQUIRE SSL AND ",
        &["CIPHER", "ISSUER", "SUBJECT"],
    );
    assert_has(
        "CREATE USER 'u'@'%' REQUIRE CIPHER 'x' ",
        &["AND", "CIPHER", "ISSUER"],
    );
    assert_has("CREATE USER 'u'@'%' PASSWORD HISTORY ", &["DEFAULT", "MAX"]);
    assert_has("CREATE USER 'u'@'%' PASSWORD REUSE ", &["INTERVAL"]);
    assert_has("CREATE USER 'u'@'%' PASSWORD REQUIRE ", &["CURRENT", "DEFAULT"]);
    assert_has(
        "ALTER USER 'u'@'%' REQUIRE SSL ",
        &["AND", "CIPHER", "ISSUER", "SUBJECT"],
    );
    assert_has("ALTER USER 'u'@'%' PASSWORD HISTORY ", &["DEFAULT", "MAX"]);
    assert_has("ALTER USER 'u'@'%' PASSWORD REUSE ", &["INTERVAL"]);
    assert_has(
        "GRANT SELECT ON users TO 'u' AS 'v' WITH ",
        &["ROLE"],
    );
    assert_absent("GRANT SELECT ON users TO 'u' AS 'v' WITH ", &["GRANT", "ADMIN"]);
    assert_has("GRANT SELECT ON users TO 'u' WITH ", &["GRANT", "ADMIN"]);
}

#[test]
fn mysql_p2_auto_open_covers_new_states() {
    let context = |sql: &str| extract_completion_context(sql, sql.len(), Some(Dialect::MySql));
    for sql in [
        "DECLARE cur ",
        "DECLARE CONTINUE HANDLER FOR SQLWARNING, ",
        "DECLARE CONTINUE HANDLER FOR NOT ",
        "SIGNAL mycond ",
        "SIGNAL mycond SET ",
        "GET CURRENT DIAGNOSTICS @c ",
        "GET CURRENT DIAGNOSTICS @c = ",
        "EXPLAIN FOR CONNECTION 1 ",
        "HANDLER users READ ",
        "HANDLER users READ idx_users_email ",
        "HANDLER users READ idx_users_email = ",
        "HANDLER users READ idx_users_email = (1) ",
        "HANDLER users READ idx_users_email = (1) WHERE ",
        "SHOW PROFILE ",
        "FLUSH TABLES WITH ",
        "FLUSH TABLES WITH READ ",
        "FLUSH BINARY ",
        "RESET PERSIST IF ",
        "CREATE USER 'u'@'%' REQUIRE SSL ",
        "CREATE USER 'u'@'%' PASSWORD HISTORY ",
        "GRANT SELECT ON users TO 'u' AS 'v' WITH ",
        "CREATE ALGORITHM = MERGE ",
        "CREATE TABLE users (id INT, FOREIGN KEY (id) ",
        "CREATE TABLE users (id INT) PARTITION BY HASH (id) (PARTITION p0 ",
    ] {
        let ctx = context(sql);
        assert!(
            should_open_completion_on_input(sql, sql.len(), true, Some(&ctx), Some(Dialect::MySql)),
            "{sql:?} clause={:?}",
            ctx.clause
        );
    }
}

#[test]
fn mysql_p4_metadata_dependent_completions() {
    // 1. Partitions from table metadata.
    assert_has("SELECT * FROM users PARTITION (", &["p0", "p1", "p_future"]);
    assert_absent("SELECT * FROM users PARTITION (", &["p_2024"]);
    assert_has("SELECT * FROM orders PARTITION (", &["p_2024", "p_2025"]);
    assert_has("INSERT INTO users PARTITION (", &["p0", "p1"]);
    assert_has("LOAD DATA INFILE 'x' INTO TABLE users PARTITION (", &["p0", "p1"]);
    assert_has("DELETE FROM users PARTITION (", &["p0", "p1"]);
    assert_has("ANALYZE TABLE users PARTITION (", &["p0", "p1"]);
    assert_has("ALTER TABLE users DROP PARTITION ", &["p0", "p1"]);
    assert_has("ALTER TABLE users TRUNCATE PARTITION ", &["p0", "p1", "ALL"]);
    assert_has("ALTER TABLE users ANALYZE PARTITION ", &["p0", "p1", "ALL"]);
    assert_has("ALTER TABLE users REORGANIZE PARTITION ", &["p0", "p1"]);
    assert_has("ALTER TABLE users EXCHANGE PARTITION ", &["p0", "p1"]);
    assert_has("ALTER TABLE users COALESCE ", &["PARTITION"]);
    assert_empty("ALTER TABLE users COALESCE PARTITION ");
    assert_absent("ALTER TABLE orders DROP PARTITION ", &["p0"]);

    // 2. Events filtered by active database.
    assert_has("ALTER EVENT ", &["ev_cleanup", "ev_archive"]);
    assert_absent("ALTER EVENT ", &["ev_shop_rollup"]);
    assert_has("DROP EVENT ", &["IF", "ev_cleanup", "ev_archive"]);
    assert_has("DROP EVENT IF EXISTS ", &["ev_cleanup", "ev_archive"]);
    assert_has("SHOW CREATE EVENT ", &["ev_cleanup", "ev_archive"]);
    assert_empty("CREATE EVENT ");

    // 3. Existing user positions (new user names stay quiet).
    assert_has("ALTER USER ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has("ALTER USER IF EXISTS ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has("DROP USER ", &["IF", "'alice'@'%'", "'root'@'localhost'"]);
    assert_has("DROP USER IF EXISTS ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has("SET PASSWORD FOR ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has("SHOW CREATE USER ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has("SHOW GRANTS FOR ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has(
        "SHOW GRANTS FOR 'alice'@'%' USING ",
        &["'report_reader'@'%'", "'admin_role'@'%'"],
    );
    assert_has("GRANT SELECT ON users TO ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has(
        "GRANT SELECT ON users TO 'alice'@'%', ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has("REVOKE SELECT ON users FROM ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has("CREATE USER ", &["IF"]);
    assert_absent("CREATE USER ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_empty("RENAME USER 'alice'@'%' TO ");

    // 4. Existing role positions / role grant tails.
    assert_has("DROP ROLE ", &["IF", "'report_reader'@'%'", "'admin_role'@'%'"]);
    assert_has("DROP ROLE IF EXISTS ", &["'report_reader'@'%'", "'admin_role'@'%'"]);
    assert_has("ALTER ROLE ", &["'report_reader'@'%'", "'admin_role'@'%'"]);
    assert_empty("CREATE ROLE ");
    assert_has("SET ROLE ", &["DEFAULT", "NONE", "ALL", "EXCEPT", "'report_reader'@'%'"]);
    assert_has("SET ROLE 'report_reader'@'%', ", &["'report_reader'@'%'", "'admin_role'@'%'"]);
    assert_has("SET ROLE ALL EXCEPT ", &["'report_reader'@'%'", "'admin_role'@'%'"]);
    assert_has("SET DEFAULT ROLE ", &["NONE", "ALL", "'report_reader'@'%'"]);
    assert_has(
        "SET DEFAULT ROLE 'report_reader'@'%', ",
        &["'report_reader'@'%'", "'admin_role'@'%'"],
    );
    assert_has(
        "SET DEFAULT ROLE 'report_reader'@'%' TO ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has("GRANT ", &["SELECT", "'report_reader'@'%'"]);
    assert_has("GRANT 'report_reader'@'%' TO ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has(
        "GRANT SELECT ON users TO 'alice'@'%' AS ",
        &["'alice'@'%'", "'root'@'localhost'"],
    );
    assert_has(
        "GRANT SELECT ON users TO 'alice'@'%' WITH ROLE ",
        &["'report_reader'@'%'", "'admin_role'@'%'"],
    );
    assert_has(
        "GRANT SELECT ON users TO 'alice'@'%' WITH ROLE 'report_reader'@'%', ",
        &["'report_reader'@'%'", "'admin_role'@'%'"],
    );

    // 5. Tablespaces, foreign servers and logfile groups.
    assert_has("ALTER TABLESPACE ", &["ts_users", "ts_archive"]);
    assert_has("DROP TABLESPACE ", &["ts_users", "ts_archive"]);
    assert_empty("CREATE TABLESPACE ");
    assert_has("ALTER SERVER ", &["srv_remote"]);
    assert_has("DROP SERVER ", &["IF", "srv_remote"]);
    assert_has("DROP SERVER IF EXISTS ", &["srv_remote"]);
    assert_empty("CREATE SERVER ");
    assert_has("ALTER LOGFILE GROUP ", &["lg_users"]);
    assert_has("DROP LOGFILE GROUP ", &["lg_users"]);
    assert_empty("DROP LOGFILE GROUP lg_users ");
}


#[test]
fn mysql_followup_scope_gaps_are_covered() {
    // P1 table options / ALTER TABLE parity / partitions / CREATE TABLESPACE / SERVER / LOGFILE.
    assert_has("CREATE TABLE t (id INT) DATA ", &["DIRECTORY"]);
    assert_empty("CREATE TABLE t (id INT) DATA DIRECTORY ");
    assert_empty("CREATE TABLE t (id INT) ENGINE_ATTRIBUTE = ");
    assert_has("CREATE TABLE t (id INT) TABLESPACE ", &["ts_users", "ts_archive"]);
    assert_has("CREATE TABLE t (id INT) TABLESPACE = ", &["ts_users", "ts_archive"]);
    assert_has("CREATE TABLE t (id INT) UNION = (", &["users", "orders", "v_users"]);
    assert_absent("CREATE TABLE t (id INT) UNION = (", &["ABS", "NOW"]);
    assert_has("ALTER TABLE t DATA ", &["DIRECTORY"]);
    assert_has("ALTER TABLE t COMPRESSION 'x' ", &["ADD"]);
    assert_has("ALTER TABLE t ENGINE_ATTRIBUTE 'x' ", &["ADD"]);
    assert_has("ALTER TABLE t TABLESPACE ", &["ts_users", "ts_archive"]);
    assert_has("ALTER TABLE t UNION = (", &["users", "orders"]);
    assert_has("CREATE TABLE t (id INT) PARTITION BY HASH (id) ", &["ALGORITHM"]);
    assert_absent("CREATE TABLE t (id INT) PARTITION BY RANGE (id) ", &["ALGORITHM"]);
    assert_has(
        "CREATE TABLE t (id INT) PARTITION BY HASH (id) (PARTITION p0 TABLESPACE = ",
        &["ts_users", "ts_archive"],
    );

    assert_has("CREATE TABLESPACE ts ADD DATAFILE 'f' ENGINE ", &["InnoDB", "MyISAM"]);
    assert_has("CREATE TABLESPACE ts ENGINE = ", &["InnoDB", "MyISAM"]);
    assert_has("CREATE TABLESPACE ts ENGINE = InnoDB ", &["ENGINE"]);
    assert_has("CREATE SERVER srv ", &["FOREIGN"]);
    assert_has("CREATE SERVER srv FOREIGN ", &["DATA"]);
    assert_has("CREATE SERVER srv FOREIGN DATA ", &["WRAPPER"]);
    assert_empty("CREATE SERVER srv FOREIGN DATA WRAPPER ");
    assert_has("CREATE SERVER srv FOREIGN DATA WRAPPER mysql ", &["OPTIONS"]);
    assert_has("CREATE LOGFILE GROUP lg ", &["ADD UNDOFILE", "ENGINE"]);
    assert_has("CREATE LOGFILE GROUP lg ADD ", &["UNDOFILE"]);
    assert_empty("CREATE LOGFILE GROUP lg ADD UNDOFILE ");
    assert_has("CREATE LOGFILE GROUP lg ADD UNDOFILE 'f' ENGINE ", &["InnoDB", "MyISAM"]);
    assert_empty("ALTER LOGFILE GROUP lg INITIAL_SIZE = ");

    // Routine characteristics and procedure/function distinctions.
    assert_has("CREATE PROCEDURE p() LANGUAGE SQL ", &["COMMENT", "LANGUAGE"]);
    assert_absent("CREATE PROCEDURE p() LANGUAGE SQL ", &["SECURITY", "RETURNS"]);
    assert_has("CREATE PROCEDURE p() ", &["COMMENT", "DETERMINISTIC", "BEGIN", "SELECT"]);
    assert_absent("CREATE PROCEDURE p() ", &["RETURNS"]);
    assert_has("CREATE FUNCTION f(a INT) RETURNS INT SQL ", &["SECURITY"]);
    assert_absent("CREATE FUNCTION f(a INT) RETURNS INT SQL ", &["DATA"]);
    assert_has("ALTER PROCEDURE p ", &["COMMENT", "LANGUAGE"]);
    assert_absent("ALTER PROCEDURE p ", &["RETURNS"]);
    assert_has("ALTER PROCEDURE p LANGUAGE SQL ", &["COMMENT"]);
    assert_absent("ALTER PROCEDURE p LANGUAGE SQL ", &["SECURITY"]);

    // Trigger / event tails.
    assert_has(
        "CREATE TRIGGER trg BEFORE INSERT ON users FOR EACH ROW FOLLOWS trg_users_ai ",
        &["SELECT", "BEGIN"],
    );
    assert_absent(
        "CREATE TRIGGER trg BEFORE INSERT ON users FOR EACH ROW FOLLOWS trg_users_ai ",
        &["FOLLOWS", "PRECEDES"],
    );
    assert_has("ALTER EVENT ev ", &["ON SCHEDULE", "ON COMPLETION"]);

    // Role / user / DROP IF EXISTS.
    assert_has("CREATE ROLE IF ", &["NOT"]);
    assert_has("CREATE ROLE IF NOT ", &["EXISTS"]);
    assert_empty("CREATE ROLE IF NOT EXISTS ");
    assert_has("ALTER USER 'alice'@'%', ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has("DROP EVENT IF EXISTS ", &["ev_cleanup"]);
    assert_absent("DROP EVENT IF EXISTS ", &["IF"]);
    assert_has("DROP TRIGGER IF EXISTS ", &["trg_users_ai"]);
    assert_absent("DROP TRIGGER IF EXISTS ", &["IF"]);
    assert_has("DROP PROCEDURE IF EXISTS ", &["sp_rebuild"]);
    assert_absent("DROP PROCEDURE IF EXISTS ", &["IF"]);
    assert_has("DROP EVENT ", &["IF", "ev_cleanup"]);

    // GRANT / REVOKE.
    assert_has(
        "GRANT SELECT ON users TO 'alice'@'%' WITH GRANT OPTION ",
        &["AS"],
    );
    assert_absent(
        "GRANT SELECT ON users TO 'alice'@'%' WITH GRANT OPTION ",
        &["WITH GRANT OPTION"],
    );
    assert_has("REVOKE GRANT OPTION FOR ", &["SELECT", "INSERT"]);
    assert_has("REVOKE ADMIN OPTION FOR ", &["'report_reader'@'%'"]);
    assert_has(
        "REVOKE ADMIN OPTION FOR 'report_reader'@'%' ",
        &["FROM"],
    );

    // SHOW WHERE fields / after LIKE or condition stays quiet.
    assert_has("SHOW TABLES WHERE ", &["Tables_in_app", "Table_type"]);
    assert_has("SHOW COLUMNS FROM users WHERE ", &["Field", "Type", "Null"]);
    assert_has("SHOW PROCEDURE STATUS WHERE ", &["Db", "Name", "Definer"]);
    assert_absent("SHOW PROCEDURE STATUS WHERE ", &["Variable_name"]);
    assert_has("SHOW OPEN TABLES WHERE ", &["Database", "Table", "In_use"]);
    assert_empty("SHOW TABLES LIKE 'a%' ");
    assert_empty("SHOW SCHEMAS WHERE Tables_in_app ");

    // SELECT / DML tails.
    assert_has("SELECT * FROM users JOIN orders ON ", &["id", "email", "amount", "user_id"]);
    assert_has(
        "SELECT * FROM users JOIN orders ON users.id = orders.user_id ",
        &["WHERE", "JOIN"],
    );
    assert_has(
        "SELECT * FROM users JOIN orders ON users.id = orders.user_id AND ",
        &["id", "email", "status", "amount"],
    );
    assert_has(
        "SELECT * FROM users WHERE id IN (SELECT id FROM users) AND ",
        &["id", "name"],
    );
    assert_has("SELECT * FROM LATERAL (", &["SELECT", "WITH"]);
    assert_empty("SELECT * FROM (SELECT id FROM users) d (");
    assert_empty("SELECT * FROM users AS u (");
    assert_has("SELECT * FROM users WHERE EXISTS (", &["SELECT", "WITH"]);
    assert_has("SELECT * FROM users WHERE id = ANY ", &["("]);
    assert_has("SELECT GROUP_CONCAT(name ", &["ORDER BY", "SEPARATOR"]);
    assert_has("SELECT GROUP_CONCAT(name ORDER BY id ASC ", &["SEPARATOR"]);
    assert_empty("SELECT GROUP_CONCAT(name SEPARATOR ");
    assert_empty("SELECT CAST(id AS DECIMAL(");
    assert_has("SELECT /*+ SEMIJOIN(", &["MATERIALIZATION", "DUPSWEEDOUT"]);
    assert_absent("SELECT /*+ SEMIJOIN(", &["users"]);

    assert_has("UPDATE users JOIN orders ON ", &["id", "email", "amount", "user_id"]);
    assert_has("UPDATE users JOIN orders ON users.id = orders.user_id ", &["SET"]);
    assert_has("UPDATE users, ", &["users", "orders"]);
    assert_has("DELETE FROM users JOIN orders ON ", &["id", "email", "amount"]);
    assert_has(
        "DELETE FROM users JOIN orders ON users.id = orders.user_id ",
        &["WHERE"],
    );
    assert_has("DELETE users, ", &["orders", "users"]);
    assert_has("DELETE FROM users PARTITION (p0) ", &["WHERE", "ORDER BY", "LIMIT"]);
    assert_has("INSERT INTO users SET name = 'x' ON ", &["DUPLICATE"]);
    assert_has("INSERT INTO users SET name = 'x' AS new ", &["ON DUPLICATE KEY UPDATE"]);
    assert_empty("INSERT INTO users VALUES (1) AS new (a, ");
    assert_empty("REPLACE INTO users (id) VALUES (1) ");
    assert_has(
        "LOAD DATA INFILE 'f' INTO TABLE users IGNORE 1 LINES ",
        &["SET", "FIELDS"],
    );

    // Misc admin / transaction / program tails.
    assert_has("SET PASSWORD FOR 'alice'@'%' = ", &["PASSWORD"]);
    assert_empty("SET PASSWORD FOR 'alice'@'%' = PASSWORD('x') ");
    assert_has("SET PASSWORD FOR 'alice'@'%' = PASSWORD(", &["NOW", "CONCAT"]);
    assert_has("ANALYZE NO_WRITE_TO_BINLOG ", &["TABLE"]);
    assert_absent("ANALYZE NO_WRITE_TO_BINLOG ", &["LOCAL"]);
    assert_empty("ROLLBACK TO SAVEPOINT sp1 ");
    assert_has("COMMIT WORK AND NO CHAIN ", &["RELEASE"]);
    assert_absent("COMMIT WORK AND NO CHAIN ", &["CHAIN"]);
    assert_has("ROLLBACK WORK AND CHAIN NO ", &["RELEASE"]);
    assert_absent("ROLLBACK WORK AND CHAIN NO ", &["CHAIN"]);
    assert_has("DECLARE cur INSENSITIVE SCROLL ", &["CURSOR"]);
    assert_absent("DECLARE cur INSENSITIVE SCROLL ", &["INSENSITIVE", "SCROLL"]);
    assert_has("DECLARE cur SCROLL ", &["INSENSITIVE", "CURSOR"]);
    assert_absent("DECLARE cur SCROLL ", &["SCROLL"]);
    assert_has("EXPLAIN FORMAT = JSON FOR CONNECTION 1 ", &["FORMAT"]);
    assert_empty("SHOW BUDGET_SPILL ");
    assert_has("CREATE FUNCTION f(a INT) RETURNS INT LANGUAGE SQL ", &["COMMENT"]);
    assert_absent("CREATE FUNCTION f(a INT) RETURNS INT LANGUAGE SQL ", &["SECURITY"]);
}

#[test]
fn mysql_partition_alias_and_full_syntax_audit_fixes_are_covered() {
    // Table source modifiers after a table name or alias.
    assert_has(
        "SELECT * FROM users p ",
        &[
            "PARTITION",
            "USE INDEX",
            "IGNORE INDEX",
            "FORCE INDEX",
            "JOIN",
            "WHERE",
        ],
    );
    assert_has("SELECT * FROM users ", &["PARTITION", "USE INDEX"]);
    assert_has("SELECT * FROM users PARTITION ", &["("]);
    assert_has("SELECT * FROM users p PARTITION ", &["("]);
    assert_has("SELECT * FROM users p PARTITION (p0) ", &["WHERE", "JOIN"]);
    assert_has("SELECT * FROM users p USE INDEX (", &["PRIMARY", "idx_users_email"]);
    assert_has("SELECT * FROM users p USE INDEX (idx_users_email) ", &["WHERE"]);

    // Partial/incomplete clauses and expression openers.
    assert_has("SELECT * FROM users GROUP ", &["BY"]);
    assert_has("SELECT * FROM users ORDER ", &["BY"]);
    assert_has("SELECT * FROM users WHERE id IN ", &["("]);
    assert_has("SELECT * FROM users WHERE id NOT IN ", &["("]);
    assert_has("SELECT * FROM users WHERE EXISTS ", &["("]);
    assert_has("SELECT * FROM users WHERE NOT EXISTS ", &["("]);
    assert_empty("SELECT id AS ");

    // INSERT/REPLACE partition and INSERT ... SELECT ON DUPLICATE KEY UPDATE.
    assert_has(
        "INSERT INTO users PARTITION (p0) ",
        &["(", "VALUES", "SET", "SELECT", "TABLE"],
    );
    assert_has("INSERT INTO users PARTITION (p0) (", &["email", "id", "name"]);
    assert_has(
        "INSERT INTO users PARTITION (p0) (id, name) ",
        &["VALUES", "SET", "SELECT"],
    );
    assert_has("REPLACE INTO users PARTITION (p0) ", &["VALUES", "SET", "SELECT"]);
    assert_has(
        "INSERT INTO users (id) SELECT id FROM orders ON DUPLICATE KEY UPDATE ",
        &["id", "name", "email", "user_id"],
    );
    assert_has(
        "INSERT INTO users (id) SELECT id FROM orders ON DUPLICATE KEY UPDATE name = ",
        &["NOW", "CONCAT"],
    );
    assert_has(
        "INSERT INTO users (id) SELECT id FROM orders ON DUPLICATE KEY UPDATE name = 'x', ",
        &["id", "name", "email"],
    );

    // UPDATE / DELETE table sources and USING/JOIN tails.
    assert_has("UPDATE users ", &["SET", "PARTITION", "USE INDEX", "JOIN"]);
    assert_has("UPDATE users PARTITION ", &["("]);
    assert_has("UPDATE users PARTITION (p0) ", &["SET"]);
    assert_has("UPDATE users USE INDEX (idx_users_email) ", &["SET"]);
    assert_has("DELETE FROM users p ", &["WHERE", "ORDER BY", "LIMIT"]);
    assert_has("DELETE FROM users AS p ", &["WHERE", "ORDER BY", "LIMIT"]);
    assert_has("DELETE FROM users PARTITION ", &["("]);
    assert_has("DELETE FROM users USING users JOIN orders ON ", &["id", "email", "amount"]);
    assert_has(
        "DELETE FROM users USING users JOIN orders ON users.id = orders.user_id ",
        &["WHERE"],
    );
    assert_has("DELETE FROM users u JOIN orders o USING (id) ", &["WHERE"]);
    assert_has("DELETE FROM users u JOIN orders o USING (id) WHERE ", &["id", "email", "status"]);
    assert_has("HANDLER ", &["users", "orders"]);

    // DDL/event/admin tails that previously fell back to string/tableView states.
    assert_has(
        "CREATE TABLE t (id INT COMMENT 'x' ",
        &["NOT", "DEFAULT", "AUTO_INCREMENT", "COMMENT"],
    );
    assert_has(
        "CREATE TABLE t (id INT, INDEX idx (id) COMMENT 'x' ",
        &["USING", "COMMENT", "VISIBLE", "ALGORITHM"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE AT '2026-01-01' ",
        &["ON COMPLETION", "ENABLE", "DISABLE", "DO"],
    );
    assert_has(
        "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY STARTS '2026-01-01' ",
        &["ON COMPLETION", "ENDS", "DO"],
    );
    assert_has(
        "ANALYZE TABLE users PARTITION (p0) ",
        &["QUICK", "FOR UPGRADE", "MEDIUM"],
    );
    assert_absent("ANALYZE TABLE users PARTITION (p0) ", &["("]);
    assert_has("ALTER TABLE users DROP PARTITION p0, ", &["p0", "p1"]);
    assert_has("ALTER TABLE users TRUNCATE PARTITION p0, ", &["p0", "p1"]);
    assert_has("ALTER TABLE users REORGANIZE PARTITION p0, ", &["p0", "p1"]);
    assert_has("DROP TABLESPACE IF ", &["EXISTS"]);
    assert_has("DROP TABLESPACE IF EXISTS ", &["ts_users", "ts_archive"]);
    assert_has("DROP LOGFILE GROUP IF ", &["EXISTS"]);
    assert_has("DROP LOGFILE GROUP IF EXISTS ", &["lg_users"]);
    assert_has("DROP USER IF EXISTS ", &["'alice'@'%'", "'root'@'localhost'"]);
    assert_has("SHOW DATABASES WHERE ", &["Database"]);
    assert_has("SHOW WARNINGS ", &["LIMIT"]);
    assert_has(
        "CREATE USER 'new'@'%' IDENTIFIED WITH ",
        &["caching_sha2_password", "mysql_native_password", "sha256_password"],
    );
    assert_has(
        "CREATE TABLE t (id INT) PARTITION BY HASH (id) SUBPARTITION ",
        &["BY"],
    );
    assert_has(
        "CREATE TABLE t (id INT) PARTITION BY HASH (id) SUBPARTITION BY ",
        &["HASH", "KEY", "LINEAR"],
    );
    assert_absent(
        "CREATE TABLE t (id INT) PARTITION BY HASH (id) SUBPARTITION BY ",
        &["RANGE", "LIST", "COLUMNS"],
    );

    // SELECT ... PROCEDURE ANALYSE and SET system variable value enums.
    assert_has("SELECT * FROM users PROCEDURE ", &["ANALYSE"]);
    assert_has("SELECT * FROM users PROCEDURE ANALYSE ", &["("]);
    assert_has(
        "SELECT * FROM users PROCEDURE ANALYSE (100, 100) ",
        &["INTO", "FOR UPDATE", "UNION"],
    );
    assert_has("SET autocommit = ", &["ON", "OFF", "0", "1", "DEFAULT"]);
    assert_has("SET GLOBAL transaction_isolation = ", &["READ COMMITTED", "REPEATABLE READ", "SERIALIZABLE"]);
    assert_has("SET @@session.autocommit = ", &["ON", "OFF", "0", "1"]);
    assert_has("SET binlog_format = ", &["ROW", "STATEMENT", "MIXED"]);
    assert_has("SET gtid_mode = ", &["OFF", "ON", "OFF_PERMISSIVE", "ON_PERMISSIVE"]);
    assert_has("SET default_storage_engine = ", &["InnoDB", "MyISAM"]);
    assert_has("SET @x = ", &["NOW", "CONCAT"]);

    // Second full scan: routine body commas, qualified grants, column/index
    // tails, tablespace datafile, COLLATE, SELECT INTO and union qualifiers.
    assert_empty("CREATE PROCEDURE p () BEGIN DECLARE a, ");
    assert_has("CREATE PROCEDURE p () BEGIN DECLARE a, b ", &["INT", "VARCHAR"]);
    assert_has(
        "CREATE TABLE t (id INT, UNIQUE KEY uk (id) USING BTREE ",
        &["USING", "COMMENT", "VISIBLE", "ALGORITHM"],
    );
    assert_empty("ALTER TABLESPACE ts_users DROP DATAFILE 'f' ");
    assert_has("GRANT SELECT ON FUNCTION app. ", &["fn_total"]);
    assert_has("GRANT SELECT ON PROCEDURE app. ", &["sp_rebuild"]);
    assert_has("SELECT * FROM users WHERE name = 'a' COLLATE ", &["utf8mb4_0900_ai_ci", "utf8mb4_bin"]);
    assert_has("SELECT id INTO ", &["OUTFILE", "DUMPFILE", "@"]);
    assert_absent("SELECT EXTRACT(YEAR FROM NOW()) ", &["orders", "v_users"]);
    assert_has("CREATE EVENT ev ON SCHEDULE AT '2026-01-01' + ", &["INTERVAL"]);
    assert_has("ALTER INSTANCE ", &["ROTATE", "RELOAD", "ENABLE", "DISABLE"]);
    assert_has("ALTER INSTANCE ENABLE ", &["INNODB"]);
    assert_has("ALTER INSTANCE ENABLE INNODB ", &["REDO_LOG"]);
    assert_absent("SELECT * FROM users UNION ALL ", &["ALL", "DISTINCT"]);
    assert_has("SELECT * FROM users UNION ", &["ALL", "DISTINCT", "SELECT"]);
    assert_has("SET RESOURCE GROUP rg ", &["FOR"]);
    assert_absent("SET RESOURCE GROUP rg ", &["THREAD_PRIORITY", "ENABLE"]);
    assert_empty("SET RESOURCE GROUP rg FOR ");
    assert_empty("ALTER USER 'alice'@'%' PASSWORD EXPIRE INTERVAL ");
    assert_empty("SELECT * FROM users WHERE name LIKE 'a%' ESCAPE ");
}
