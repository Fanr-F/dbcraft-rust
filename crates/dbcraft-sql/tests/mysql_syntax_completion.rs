use dbcraft_sql::{
    Catalog, ColumnInfo, CompletionEngine, CompletionKind, Dialect, IndexInfo, RoutineInfo,
    RoutineKind, TableInfo, TriggerInfo, extract_completion_context, keyword_completions,
    should_open_completion_on_input,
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
    assert_empty("SELECT * FROM users PARTITION (");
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
    assert_has("INSERT INTO users (id, name) VALUES (1, 'a') ", &["ON DUPLICATE KEY UPDATE", "AS", "RETURNING"]);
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
    assert_has("HANDLER users READ ", &["FIRST", "NEXT", "PREV", "LAST", "=", "<="]);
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
    assert_has("ALTER TABLE users ADD COLUMN age INT FIRST ", &["id", "name", "email"]);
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
    assert_has("SET autocommit = ", &["NOW", "CONCAT"]);
    assert_has("SET autocommit = 1, ", &["sql_mode", "autocommit"]);
    assert_has("SET @x ", &["=", ":="]);
    assert_has("SET @@session.sql_mode = ", &["NOW", "CONCAT"]);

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
