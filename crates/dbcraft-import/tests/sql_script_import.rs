mod common;

use common::{RecordingSession, sqlite, sqlite_with};
use dbcraft_core::{DbValue, Session};
use dbcraft_import::{
    DatabaseKind, ImportReporter, detect_sql_dialect, import_sql_script,
};

#[test]
fn sql_01_detects_export_headers() {
    assert_eq!(
        detect_sql_dialect("-- DBCraft database export\nPRAGMA foreign_keys=OFF;"),
        Some(DatabaseKind::Sqlite)
    );
    assert_eq!(
        detect_sql_dialect("-- DBCraft MySQL database export\nSET NAMES utf8mb4;"),
        Some(DatabaseKind::Mysql)
    );
    assert_eq!(
        detect_sql_dialect("-- DBCraft MSSQL database export\nUSE [fanr];\nGO"),
        Some(DatabaseKind::Mssql)
    );
}

#[test]
fn sql_02_detects_dialect_from_syntax_features() {
    assert_eq!(
        detect_sql_dialect("PRAGMA foreign_keys=OFF;\nBEGIN TRANSACTION;\n"),
        Some(DatabaseKind::Sqlite)
    );
    assert_eq!(
        detect_sql_dialect("SET FOREIGN_KEY_CHECKS=0;\nCREATE TABLE `t` (`id` int);"),
        Some(DatabaseKind::Mysql)
    );
    assert_eq!(
        detect_sql_dialect("DELIMITER ;;\nCREATE PROCEDURE p() BEGIN SELECT 1; END;;\nDELIMITER ;"),
        Some(DatabaseKind::Mysql)
    );
    assert_eq!(
        detect_sql_dialect("USE [fanr];\nGO\nSET NOCOUNT ON;\nGO"),
        Some(DatabaseKind::Mssql)
    );
    assert_eq!(
        detect_sql_dialect("CREATE TABLE [dbo].[t] ([id] int);"),
        Some(DatabaseKind::Mssql)
    );
    assert_eq!(detect_sql_dialect("CREATE TABLE t (id INTEGER);"), None);
}

#[test]
fn sql_03_imports_full_sqlite_export_script() {
    let script = "\
-- DBCraft database export
PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
INSERT INTO \"users\" (\"id\", \"name\") VALUES (1, 'O''Reilly');
INSERT INTO \"users\" (\"id\", \"name\") VALUES (2, '中文;--');
CREATE TABLE audit (id INTEGER PRIMARY KEY, user_id INTEGER);
CREATE INDEX idx_users_name ON users(name);
CREATE TABLE gen (a INTEGER, b INTEGER GENERATED ALWAYS AS (a * 2) STORED);
INSERT INTO \"gen\" (\"a\") VALUES (3);
CREATE TRIGGER users_ai AFTER INSERT ON users BEGIN INSERT INTO audit(user_id) VALUES (new.id); END;
CREATE VIEW active_users AS SELECT * FROM users;
COMMIT;
PRAGMA foreign_keys=ON;
";
    let target = sqlite();
    let reporter = ImportReporter::new();
    let outcome = import_sql_script(&target, DatabaseKind::Sqlite, None, script, &reporter).unwrap();

    assert_eq!(outcome.rows, 3, "two user inserts and one generated-table insert");
    assert_eq!(outcome.statements, 13);
    let progress = reporter.progress();
    assert_eq!(progress.total, 13);
    assert_eq!(progress.done, 13);
    assert_eq!(progress.rows, 3);

    let users = target
        .execute("SELECT id, name FROM users ORDER BY id", 100)
        .unwrap();
    assert_eq!(users.rows.len(), 2);
    assert_eq!(users.rows[0][1], DbValue::Text("O'Reilly".into()));
    assert_eq!(users.rows[1][1], DbValue::Text("中文;--".into()));

    let generated = target.execute("SELECT a, b FROM gen", 10).unwrap();
    assert_eq!(generated.rows[0][1], DbValue::Integer(6));

    let view = target.execute("SELECT COUNT(*) FROM active_users", 10).unwrap();
    assert_eq!(view.rows[0][0], DbValue::Integer(2));

    let index = target
        .execute(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'index' AND name = 'idx_users_name'",
            10,
        )
        .unwrap();
    assert_eq!(index.rows[0][0], DbValue::Integer(1));

    // Existing rows were imported before the trigger existed, so the audit
    // table starts empty and the trigger only fires for new inserts.
    let audit = target.execute("SELECT COUNT(*) FROM audit", 10).unwrap();
    assert_eq!(audit.rows[0][0], DbValue::Integer(0));
    target
        .execute("INSERT INTO users (id, name) VALUES (3, 'new')", 10)
        .unwrap();
    let audit = target.execute("SELECT user_id FROM audit", 10).unwrap();
    assert_eq!(audit.rows.len(), 1);
    assert_eq!(audit.rows[0][0], DbValue::Integer(3));
}

#[test]
fn sql_04_roundtrips_real_sqlite_export() {
    // SQL-04 is exercised from the app crate where `write_sqlite_database`
    // lives; this test keeps the import side honest with a generated dump that
    // matches the exporter's ordering and statements.
    let source = sqlite_with(
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);
         CREATE INDEX idx_notes_body ON notes(body);
         INSERT INTO notes (id, body) VALUES (1, 'one'), (2, 'two');
         CREATE VIEW note_ids AS SELECT id FROM notes;",
    );
    let script = "\
-- DBCraft database export
PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);
INSERT INTO \"notes\" (\"id\", \"body\") VALUES (1, 'one');
INSERT INTO \"notes\" (\"id\", \"body\") VALUES (2, 'two');
CREATE INDEX idx_notes_body ON notes(body);
CREATE VIEW note_ids AS SELECT id FROM notes;
COMMIT;
PRAGMA foreign_keys=ON;
";
    let target = sqlite();
    import_sql_script(&target, DatabaseKind::Sqlite, None, script, &ImportReporter::new()).unwrap();
    let rows = source
        .execute("SELECT id, body FROM notes ORDER BY id", 10)
        .unwrap();
    let restored = target
        .execute("SELECT id, body FROM notes ORDER BY id", 10)
        .unwrap();
    assert_eq!(restored.rows, rows.rows);
    let view = target.execute("SELECT id FROM note_ids ORDER BY id", 10).unwrap();
    assert_eq!(view.rows.len(), 2);
}

#[test]
fn sql_05_trigger_body_with_case_and_semicolons_stays_together() {
    let script = "\
-- DBCraft database export
PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE items (id INTEGER PRIMARY KEY, amount INTEGER, label TEXT);
CREATE TRIGGER items_au AFTER UPDATE ON items
BEGIN
  UPDATE items
     SET label = CASE WHEN new.amount > 0 THEN 'pos' ELSE 'neg' END
   WHERE id = new.id;
END;
COMMIT;
PRAGMA foreign_keys=ON;
";
    let target = sqlite();
    import_sql_script(&target, DatabaseKind::Sqlite, None, script, &ImportReporter::new()).unwrap();
    target
        .execute("INSERT INTO items (id, amount) VALUES (1, 5)", 10)
        .unwrap();
    target
        .execute("UPDATE items SET amount = -1 WHERE id = 1", 10)
        .unwrap();
    let result = target.execute("SELECT label FROM items WHERE id = 1", 10).unwrap();
    assert_eq!(result.rows[0][0], DbValue::Text("neg".into()));
}

#[test]
fn sql_06_failed_sqlite_script_rolls_back_and_restores_pragmas() {
    let script = "\
-- DBCraft database export
PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE ok (id INTEGER);
INSERT INTO \"ok\" (\"id\") VALUES (1);
INSERT INTO \"missing\" (\"id\") VALUES (2);
COMMIT;
PRAGMA foreign_keys=ON;
";
    let target = sqlite();
    let error = import_sql_script(
        &target,
        DatabaseKind::Sqlite,
        None,
        script,
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("第 5 条语句执行失败"), "{error}");
    assert!(error.contains("missing"), "{error}");

    let tables = target
        .execute(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name = 'ok'",
            10,
        )
        .unwrap();
    assert_eq!(tables.rows[0][0], DbValue::Integer(0));

    let foreign_keys = target.execute("PRAGMA foreign_keys", 10).unwrap();
    assert_eq!(foreign_keys.rows[0][0], DbValue::Integer(1));
}

#[test]
fn sql_07_rejects_dialect_mismatch() {
    let script = "-- DBCraft MySQL database export\nSET NAMES utf8mb4;\nCREATE TABLE `t` (`id` int);\n";
    let target = sqlite();
    let error = import_sql_script(
        &target,
        DatabaseKind::Sqlite,
        None,
        script,
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("MySQL"), "{error}");
    assert!(error.contains("SQLite"), "{error}");
    assert!(error.contains("不一致"), "{error}");
    let tables = target
        .execute("SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name = 't'", 10)
        .unwrap();
    assert_eq!(tables.rows[0][0], DbValue::Integer(0));
}

#[test]
fn sql_08_mysql_script_skips_database_statements_and_rewrites_qualified_inserts() {
    let script = "\
-- DBCraft MySQL database export
SET NAMES utf8mb4;
SET FOREIGN_KEY_CHECKS=0;

CREATE DATABASE IF NOT EXISTS `old` /*!40100 DEFAULT CHARACTER SET utf8mb4 */;
USE `old`;

CREATE TABLE `users` (`id` int NOT NULL, PRIMARY KEY (`id`));
INSERT INTO `old`.`users` (`id`) VALUES (1);
INSERT INTO `old`.`users` (`id`) VALUES (2);
CREATE VIEW `v` AS select 1 AS `one`;
DELIMITER ;;
CREATE TRIGGER `trg` AFTER INSERT ON `users` FOR EACH ROW BEGIN SET @x = 1; END;;
DELIMITER ;
SET FOREIGN_KEY_CHECKS=1;
";
    let target = RecordingSession::new(false);
    let reporter = ImportReporter::new();
    let outcome = import_sql_script(
        &target,
        DatabaseKind::Mysql,
        Some("target"),
        script,
        &reporter,
    )
    .unwrap();

    assert_eq!(outcome.statements, 8, "{outcome:?}");
    assert_eq!(outcome.rows, 2);
    let executed = target.executed();
    assert_eq!(executed[0], "USE `target`");
    assert!(!executed.iter().any(|sql| sql.to_ascii_uppercase().starts_with("CREATE DATABASE")));
    assert!(!executed.iter().any(|sql| sql.eq_ignore_ascii_case("USE `old`")));
    assert!(executed.iter().any(|sql| sql == "SET NAMES utf8mb4"));
    assert!(executed.iter().any(|sql| sql == "CREATE TABLE `users` (`id` int NOT NULL, PRIMARY KEY (`id`))"));
    let inserts: Vec<&String> = executed
        .iter()
        .filter(|sql| sql.starts_with("INSERT INTO"))
        .collect();
    assert_eq!(inserts.len(), 2);
    assert_eq!(inserts[0], "INSERT INTO `users` (`id`) VALUES (1)");
    assert_eq!(inserts[1], "INSERT INTO `users` (`id`) VALUES (2)");
    assert!(!executed.iter().any(|sql| sql.contains("`old`")));
    let trigger = executed
        .iter()
        .find(|sql| sql.contains("CREATE TRIGGER"))
        .expect("trigger should execute");
    assert!(trigger.contains("BEGIN SET @x = 1; END"), "{trigger}");
    assert!(executed.iter().any(|sql| sql == "SET FOREIGN_KEY_CHECKS=1"));
    assert_eq!(reporter.progress().rows, 2);
}

#[test]
fn sql_09_mssql_script_skips_use_keeps_go_batches_and_identity_insert() {
    let script = "\
-- DBCraft MSSQL database export
USE [fanr];
GO
SET NOCOUNT ON;
GO

CREATE TABLE [dbo].[users] ([id] int IDENTITY(1,1) NOT NULL, [name] nvarchar(50) NULL);
GO
SET IDENTITY_INSERT [dbo].[users] ON;
INSERT INTO [dbo].[users] ([id], [name]) VALUES (1, 'a');
INSERT INTO [dbo].[users] ([id], [name]) VALUES (2, N'b');
SET IDENTITY_INSERT [dbo].[users] OFF;
GO
CREATE TRIGGER [dbo].[trg] ON [dbo].[users] AFTER INSERT AS BEGIN SET NOCOUNT ON; SELECT 1; END;
GO
";
    let target = RecordingSession::new(false);
    let reporter = ImportReporter::new();
    let outcome = import_sql_script(&target, DatabaseKind::Mssql, None, script, &reporter).unwrap();

    assert_eq!(outcome.statements, 7, "{outcome:?}");
    assert_eq!(outcome.rows, 2);
    let executed = target.executed();
    assert!(!executed.iter().any(|sql| sql.trim().eq_ignore_ascii_case("USE [fanr]")));
    assert!(executed.iter().any(|sql| sql == "SET NOCOUNT ON"));
    assert!(executed.iter().any(|sql| sql == "CREATE TABLE [dbo].[users] ([id] int IDENTITY(1,1) NOT NULL, [name] nvarchar(50) NULL)"));
    assert!(executed.iter().any(|sql| sql == "SET IDENTITY_INSERT [dbo].[users] ON"));
    assert!(executed.iter().any(|sql| sql == "SET IDENTITY_INSERT [dbo].[users] OFF"));
    assert_eq!(
        executed.iter().filter(|sql| sql.starts_with("INSERT INTO [dbo].[users]")).count(),
        2
    );
    let trigger = executed
        .iter()
        .find(|sql| sql.contains("CREATE TRIGGER"))
        .expect("trigger should execute");
    assert!(trigger.contains("SELECT 1; END"), "{trigger}");
}

#[test]
fn sql_10_rejects_empty_or_comment_only_script() {
    let target = sqlite();
    let error = import_sql_script(
        &target,
        DatabaseKind::Sqlite,
        None,
        "-- only a comment\n/* still a comment */\n",
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("为空或没有可执行语句"), "{error}");

    let error = import_sql_script(
        &target,
        DatabaseKind::Sqlite,
        None,
        "   \n\t\n",
        &ImportReporter::new(),
    )
    .unwrap_err();
    assert!(error.contains("为空或没有可执行语句"), "{error}");
}

#[test]
fn sql_11_reports_cancellation_before_running_statements() {
    let target = RecordingSession::new(false);
    let reporter = ImportReporter::new();
    reporter.cancel();
    let error = import_sql_script(
        &target,
        DatabaseKind::Sqlite,
        None,
        "CREATE TABLE t (id INTEGER);",
        &reporter,
    )
    .unwrap_err();
    assert!(error.contains("已取消"), "{error}");
    assert!(target.executed().is_empty());
}

#[test]
fn sql_12_switches_to_the_requested_target_database() {
    let mysql = RecordingSession::new(false);
    import_sql_script(
        &mysql,
        DatabaseKind::Mysql,
        Some("app"),
        "CREATE TABLE `t` (`id` INT);",
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(mysql.executed()[0], "USE `app`");

    let mssql = RecordingSession::new(false);
    import_sql_script(
        &mssql,
        DatabaseKind::Mssql,
        Some("app"),
        "CREATE TABLE [dbo].[t] ([id] INT);\nGO",
        &ImportReporter::new(),
    )
    .unwrap();
    assert_eq!(mssql.executed()[0], "USE [app]");

    let sqlite_target = sqlite();
    import_sql_script(
        &sqlite_target,
        DatabaseKind::Sqlite,
        Some("ignored"),
        "CREATE TABLE t (id INTEGER);",
        &ImportReporter::new(),
    )
    .unwrap();
    let tables = sqlite_target
        .execute("SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='t'", 10)
        .unwrap();
    assert_eq!(tables.rows[0][0], DbValue::Integer(1));
}

#[test]
fn sql_13_progress_and_affected_rows() {
    let target = RecordingSession::with_affected(Some(1));
    let reporter = ImportReporter::new();
    let outcome = import_sql_script(
        &target,
        DatabaseKind::Mysql,
        None,
        "CREATE TABLE `t` (`id` INT);\nINSERT INTO `t` (`id`) VALUES (1);\nINSERT INTO `t` (`id`) VALUES (2);\n",
        &reporter,
    )
    .unwrap();
    assert_eq!(outcome.statements, 3);
    assert_eq!(outcome.rows, 2);
    let progress = reporter.progress();
    assert_eq!(progress.done, 3);
    assert_eq!(progress.total, 3);
    assert_eq!(progress.rows, 2);
    assert!(!progress.current.is_empty());
}
