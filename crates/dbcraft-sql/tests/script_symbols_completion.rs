use dbcraft_sql::{
    Catalog, ColumnInfo, Completion, CompletionEngine, CompletionKind, Dialect, TableInfo,
    clear_script_symbols_cache, extract_script_symbols,
};

fn catalog_with_users() -> Catalog {
    Catalog {
        tables: vec![TableInfo {
            name: "users".into(),
            columns: vec![
                ColumnInfo::new("id", "INT"),
                ColumnInfo::new("name", "VARCHAR(50)"),
                ColumnInfo::new("email", "VARCHAR(100)"),
            ],
            ..TableInfo::default()
        }],
        ..Catalog::default()
    }
}

fn engine(dialect: Dialect) -> CompletionEngine {
    let mut engine = CompletionEngine::new(dialect);
    engine.set_catalog(catalog_with_users());
    engine
}

fn complete_at(engine: &CompletionEngine, sql: &str, marker: &str) -> Vec<Completion> {
    let cursor = sql.find(marker).expect("marker exists") + marker.len();
    engine.complete(sql, cursor)
}

fn labels(items: &[Completion]) -> Vec<String> {
    items.iter().map(|item| item.label.clone()).collect()
}

fn has(items: &[Completion], label: &str) -> bool {
    items.iter().any(|item| item.label == label)
}

#[test]
fn tsql_scalar_variables_and_go_scope() {
    let engine = engine(Dialect::MsSql);
    let sql = "DECLARE @x INT;\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "@x"
        && item.kind == CompletionKind::Variable
        && item.detail == "INT (变量)"));
    assert!(items.iter().all(|item| item.kind == CompletionKind::Variable
        || (item.kind == CompletionKind::Table && item.label.starts_with('@'))));

    let sql = "DECLARE @a INT, @b VARCHAR(10) = 'a';\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(items
        .iter()
        .any(|item| item.label == "@a" && item.detail == "INT (变量)"));
    assert!(items
        .iter()
        .any(|item| item.label == "@b" && item.detail == "VARCHAR(10) (变量)"));

    let sql = "DECLARE @x INT;\nGO\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "@x"));
    assert!(items.iter().any(|item| item.label == "@@ROWCOUNT"
        && item.kind == CompletionKind::Variable));

    let sql = "DECLARE @x INT;\nSELECT @x, @";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "@x"));

    let sql = "SET @y = 1;\nSELECT @z = 2;\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "@y"));
    assert!(!has(&items, "@z"));
}

#[test]
fn tsql_incomplete_declare_and_cursor_name() {
    let symbols = extract_script_symbols(
        "DECLARE @x IN",
        Dialect::MsSql,
        &Catalog::default(),
    );
    assert_eq!(symbols.variables.len(), 1);
    assert_eq!(symbols.variables[0].name, "@x");
    assert_eq!(symbols.variables[0].data_type, "");
    assert_eq!(symbols.variables[0].scope, dbcraft_sql::SymbolScope::Batch);

    let engine = engine(Dialect::MsSql);
    let sql = "DECLARE c CURSOR;\nSELECT ";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "c"
        && item.kind == CompletionKind::Variable
        && item.detail.as_str().contains("游标")));
}

#[test]
fn tsql_temp_tables_cross_go_and_drop() {
    let engine = engine(Dialect::MsSql);
    let sql = "CREATE TABLE #t (id INT, name NVARCHAR(20));\nGO\nSELECT * FROM #";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "#t"
        && item.detail == "临时表"
        && item.insert == "[#t]"));
    assert!(items.iter().all(|item| item.label.starts_with('#')));

    let sql = "CREATE TABLE #t (id INT);\nDROP TABLE #t;\nSELECT * FROM #";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "#t"));

    let sql = "CREATE TABLE #t (id INT);\nDROP TABLE IF EXISTS #t;\nSELECT * FROM #";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "#t"));

    let sql = "CREATE TABLE #t (id INT);\nSELECT #t. FROM #t";
    let items = complete_at(&engine, sql, "#t.");
    assert!(items.iter().any(|item| item.label == "id" && item.detail == "INT"));
}

#[test]
fn tsql_table_variable_and_columns() {
    let engine = engine(Dialect::MsSql);
    let sql = "DECLARE @t TABLE (id INT, name NVARCHAR(20));\nSELECT * FROM @t";
    let items = engine.complete(sql, sql.len());
    assert!(items
        .iter()
        .any(|item| item.label == "@t" && item.detail == "表变量"));

    let sql = "DECLARE @t TABLE (id INT, total DECIMAL(10, 2));\nSELECT @t. FROM";
    let items = complete_at(&engine, sql, "@t.");
    assert!(items.iter().any(|item| item.label == "id" && item.detail == "INT"));
    assert!(items
        .iter()
        .any(|item| item.label == "total" && item.detail == "DECIMAL(10, 2)"));

    let sql = "DECLARE @t TABLE (id INT);\nSELECT * FROM @t WHERE ";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "id"));

    let sql = "DECLARE @t TABLE (id INT, total DECIMAL(10, 2));\nINSERT INTO @t (";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "id"));
    assert!(has(&items, "total"));

    let sql = "CREATE TABLE #t (id INT, total DECIMAL(10, 2));\nINSERT INTO #t (";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "id"));
    assert!(has(&items, "total"));
}

#[test]
fn tsql_procedure_parameters_only_visible_inside_body() {
    let engine = engine(Dialect::MsSql);
    let sql = "CREATE PROCEDURE dbo.p @a INT, @b VARCHAR(20) AS BEGIN\nSELECT @\nEND";
    let items = complete_at(&engine, sql, "SELECT @");
    assert!(items.iter().any(|item| item.label == "@a"
        && item.kind == CompletionKind::Variable
        && item.detail == "INT (参数)"));
    assert!(items.iter().any(|item| item.label == "@b"
        && item.kind == CompletionKind::Variable
        && item.detail == "VARCHAR(20) (参数)"));

    let symbols = extract_script_symbols(
        "CREATE PROCEDURE dbo.p @a INT, @b VARCHAR(20) ",
        Dialect::MsSql,
        &Catalog::default(),
    );
    assert!(symbols.variables.is_empty());

    let sql = "CREATE PROCEDURE dbo.p @a INT AS BEGIN\nSELECT @a;\nEND\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "@a"));

    let sql = "CREATE PROCEDURE dbo.p @a INT AS\nSELECT @a;\nGO\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "@a"));
}

#[test]
fn tsql_inner_block_shadows_outer_variable() {
    let engine = engine(Dialect::MsSql);
    let sql = "DECLARE @x INT;\nBEGIN\n  DECLARE @x VARCHAR(10);\n  SELECT @\nEND";
    let items = complete_at(&engine, sql, "SELECT @");
    let matches: Vec<_> = items.iter().filter(|item| item.label == "@x").collect();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].detail, "VARCHAR(10) (变量)");
}

#[test]
fn tsql_select_into_column_inference() {
    let engine = engine(Dialect::MsSql);
    let sql = "SELECT u.id AS user_id, u.name AS user_name INTO #copy FROM users u;\nSELECT #copy. FROM #copy";
    let items = complete_at(&engine, sql, "#copy.");
    assert!(items.iter().any(|item| item.label == "user_id" && item.detail == "INT"));
    assert!(items.iter().any(|item| item.label == "user_name" && item.detail == "VARCHAR(50)"));

    let sql = "SELECT * INTO #copy_star FROM users;\nSELECT #copy_star. FROM #copy_star";
    let items = complete_at(&engine, sql, "#copy_star.");
    assert!(has(&items, "id"));
    assert!(has(&items, "name"));
    assert!(has(&items, "email"));

    let sql = "SELECT u.* INTO #copy_qualified FROM users u;\nSELECT #copy_qualified. FROM #copy_qualified";
    let items = complete_at(&engine, sql, "#copy_qualified.");
    assert!(has(&items, "id"));
    assert!(has(&items, "name"));

    let sql = "SELECT aliased = u.id, another = u.email INTO #copy_alias FROM users u;\nSELECT #copy_alias. FROM #copy_alias";
    let items = complete_at(&engine, sql, "#copy_alias.");
    assert!(items.iter().any(|item| item.label == "aliased" && item.detail == "INT"));
    assert!(items.iter().any(|item| item.label == "another" && item.detail == "VARCHAR(100)"));

    let sql = "WITH cte AS (SELECT id, name FROM users) SELECT * INTO #copy_cte FROM cte;\nSELECT #copy_cte. FROM #copy_cte";
    let items = complete_at(&engine, sql, "#copy_cte.");
    assert!(has(&items, "id"), "{:?}", labels(&items));
    assert!(has(&items, "name"), "{:?}", labels(&items));
    assert!(!has(&items, "email"), "{:?}", labels(&items));

    let sql = "SELECT * INTO #copy_src FROM users;\nSELECT t.* INTO #copy_from_temp FROM #copy_src t;\nSELECT #copy_from_temp. FROM #copy_from_temp";
    let items = complete_at(&engine, sql, "#copy_from_temp.");
    assert!(has(&items, "id"), "{:?}", labels(&items));
    assert!(has(&items, "name"), "{:?}", labels(&items));
}

#[test]
fn tsql_table_valued_type_variable() {
    let engine = engine(Dialect::MsSql);
    let sql = "DECLARE @tv dbo.MyTableType READONLY;\nSELECT * FROM ";
    let items = engine.complete(sql, sql.len());
    assert!(items
        .iter()
        .any(|item| item.label == "@tv" && item.detail == "表变量"));

    let mut engine = CompletionEngine::new(Dialect::MsSql);
    engine.set_catalog(Catalog {
        tables: vec![TableInfo {
            name: "MyTableType".into(),
            columns: vec![ColumnInfo::new("id", "INT")],
            ..TableInfo::default()
        }],
        ..Catalog::default()
    });
    let sql = "DECLARE @tv dbo.MyTableType READONLY;\nSELECT @tv. FROM @tv";
    let items = complete_at(&engine, sql, "@tv.");
    assert!(has(&items, "id"));
}

#[test]
fn tsql_cursor_position_literals_comments_and_priority() {
    let engine = engine(Dialect::MsSql);
    let sql = "DECLARE @a INT;\nSELECT \nDECLARE @b INT;";
    let items = complete_at(&engine, sql, "SELECT ");
    assert!(!has(&items, "@b"));

    let sql = "SELECT 'DECLARE @z INT';\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "@z"));

    let sql = "-- DECLARE @y INT\n/* DECLARE @w INT */\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "@y"));
    assert!(!has(&items, "@w"));

    let sql = "CREATE TABLE #t (temp_col INT);\nWITH cte (cte_col) AS (SELECT 1) SELECT cte. FROM cte";
    let items = complete_at(&engine, sql, "cte.");
    assert!(has(&items, "cte_col"));
    assert!(!has(&items, "temp_col"));

    let mut engine_same = CompletionEngine::new(Dialect::MsSql);
    engine_same.set_catalog(Catalog {
        tables: vec![TableInfo {
            name: "#t".into(),
            columns: vec![ColumnInfo::new("catalog_col", "INT")],
            ..TableInfo::default()
        }],
        ..Catalog::default()
    });
    let sql = "CREATE TABLE #t (temp_col INT);\nSELECT * FROM ";
    let items = engine_same.complete(sql, sql.len());
    let matches: Vec<_> = items.iter().filter(|item| item.label == "#t").collect();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].detail, "临时表");
}

#[test]
fn mysql_user_variables_session_scope() {
    clear_script_symbols_cache();
    let engine = engine(Dialect::MySql);
    for sql in [
        "SET @x = 1;\nSELECT @",
        "SET @x := 1;\nSELECT @",
        "SELECT 1 INTO @x;\nSELECT @",
    ] {
        let items = engine.complete(sql, sql.len());
        assert!(
            items.iter().any(|item| item.label == "@x"
                && item.kind == CompletionKind::Variable
                && item.detail.contains("变量")),
            "{sql}: {:?}",
            labels(&items)
        );
    }

    let sql = "SELECT 1, 2 INTO @x, @y;\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "@x"));
    assert!(has(&items, "@y"));

    let sql = "SELECT id FROM users INTO @from_after;\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "@from_after"));

    let sql = "SELECT @assigned := 1, @other := @assigned + 1;\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "@assigned"
        && item.kind == CompletionKind::Variable
        && item.detail.contains("变量")));
    assert!(has(&items, "@other"));
    let assigned = items.iter().position(|item| item.label == "@assigned").unwrap();
    let system = items
        .iter()
        .position(|item| item.label == "@@autocommit")
        .unwrap();
    assert!(assigned < system);

    let sql = "SELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "@@autocommit"
        && item.kind == CompletionKind::Variable
        && item.detail == "系统变量"));
    assert!(items.iter().all(|item| item.label.starts_with('@')
        && item.kind == CompletionKind::Variable));

    let sql = "SELECT 1 INTO OUTFILE '/tmp/x';\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().all(|item| item.label != "OUTFILE" && item.label != "DUMPFILE"));

    let sql = "SET @x = 1;\nSELECT * FROM users WHERE ";
    let items = engine.complete(sql, sql.len());
    assert!(items
        .iter()
        .any(|item| item.label == "@x" && item.kind == CompletionKind::Variable));
}

#[test]
fn mysql_stored_program_locals_params_and_scope() {
    let engine = engine(Dialect::MySql);
    let sql = "CREATE PROCEDURE p(IN x INT, OUT y VARCHAR(20))\nBEGIN\n  DECLARE local_v INT DEFAULT 0;\n  SELECT ";
    let items = engine.complete(sql, sql.len());
    assert!(items
        .iter()
        .any(|item| item.label == "x" && item.detail == "INT (参数)"));
    assert!(items
        .iter()
        .any(|item| item.label == "y" && item.detail == "VARCHAR(20) (参数)"));
    assert!(items
        .iter()
        .any(|item| item.label == "local_v" && item.detail == "INT (变量)"));

    let sql = "CREATE PROCEDURE p(IN x INT)\nBEGIN\n  DECLARE local_v INT;\nEND;\nSELECT ";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "x"));
    assert!(!has(&items, "local_v"));

    let symbols = extract_script_symbols(
        "CREATE PROCEDURE p(IN x INT, OUT y VARCHAR(20)) ",
        Dialect::MySql,
        &Catalog::default(),
    );
    assert!(symbols.variables.is_empty());

    let sql = "CREATE PROCEDURE p()\nBEGIN\n  DECLARE c CURSOR FOR SELECT id FROM users;\n  DECLARE cond CONDITION FOR SQLSTATE '45000';\n  DECLARE CONTINUE HANDLER FOR SQLEXCEPTION SET @err = 1;\n  DECLARE v INT;\n  SELECT ";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "v"));
    assert!(!has(&items, "c"));
    assert!(!has(&items, "cond"));

    let sql = "CREATE PROCEDURE p()\nBEGIN\n  BEGIN\n    DECLARE inner_v INT;\n  END;\n  SELECT ";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "inner_v"));

    let sql = "CREATE PROCEDURE p()\nBEGIN\n  DECLARE outer_v INT;\n  BEGIN\n    DECLARE inner_v INT;\n    SELECT ";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "outer_v"));
    assert!(has(&items, "inner_v"));

    let sql = "CREATE PROCEDURE p()\nBEGIN\n  DECLARE v INT;\n  IF 1 = 1 THEN\n    SELECT ";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "v"));
}

#[test]
fn mysql_local_variable_shadows_column() {
    let engine = engine(Dialect::MySql);
    let sql = "CREATE PROCEDURE p()\nBEGIN\n  DECLARE name INT;\n  SELECT * FROM users WHERE ";
    let items = engine.complete(sql, sql.len());
    let matches: Vec<_> = items.iter().filter(|item| item.label == "name").collect();
    assert_eq!(matches.len(), 1, "{:?}", labels(&items));
    assert_eq!(matches[0].kind, CompletionKind::Variable);
    assert_eq!(matches[0].detail, "INT (变量)");
}

#[test]
fn mysql_temporary_tables_and_drop() {
    let engine = engine(Dialect::MySql);
    let sql = "CREATE TEMPORARY TABLE t (id INT, label VARCHAR(20));\nSELECT t. FROM t";
    let items = complete_at(&engine, sql, "t.");
    assert!(items.iter().any(|item| item.label == "id" && item.detail == "INT"));
    assert!(items
        .iter()
        .any(|item| item.label == "label" && item.detail == "VARCHAR(20)"));

    let sql = "CREATE TEMPORARY TABLE t (id INT);\nSELECT * FROM ";
    let items = engine.complete(sql, sql.len());
    assert!(items
        .iter()
        .any(|item| item.label == "t" && item.detail == "临时表"));

    let sql = "CREATE TEMPORARY TABLE t LIKE users;\nSELECT t. FROM t";
    let items = complete_at(&engine, sql, "t.");
    assert!(has(&items, "id"));
    assert!(has(&items, "name"));

    let sql = "CREATE TEMPORARY TABLE t AS SELECT id, name FROM users;\nSELECT t. FROM t";
    let items = complete_at(&engine, sql, "t.");
    assert!(has(&items, "id"));
    assert!(has(&items, "name"));

    let sql = "CREATE TEMPORARY TABLE t AS SELECT * FROM users;\nSELECT t. FROM t";
    let items = complete_at(&engine, sql, "t.");
    assert!(has(&items, "id"));
    assert!(has(&items, "email"));

    let sql = "CREATE TEMPORARY TABLE t AS WITH cte AS (SELECT id, name FROM users) SELECT * FROM cte;\nSELECT t. FROM t";
    let items = complete_at(&engine, sql, "t.");
    assert!(has(&items, "id"), "{:?}", labels(&items));
    assert!(has(&items, "name"), "{:?}", labels(&items));
    assert!(!has(&items, "email"), "{:?}", labels(&items));

    let sql = "CREATE TEMPORARY TABLE t (id INT);\nDROP TEMPORARY TABLE t;\nSELECT * FROM ";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "t"));

    let sql = "CREATE TEMPORARY TABLE t (id INT);\nDROP TEMPORARY TABLE IF EXISTS t;\nSELECT * FROM ";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "t"));
}

#[test]
fn mysql_comments_quotes_executable_comments_and_cache_keys() {
    let engine = engine(Dialect::MySql);
    let sql = "SET @x = 1; /* SET @y = 2 */\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(has(&items, "@x"));
    assert!(!has(&items, "@y"));

    let sql = "SELECT @only_compare = 1;\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "@only_compare"));

    let sql = "/*!40101 SET @z := 3 */\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "@z"));

    let sql = "SELECT 'SET @q = 1';\nSELECT @";
    let items = engine.complete(sql, sql.len());
    assert!(!has(&items, "@q"));

    clear_script_symbols_cache();
    let mysql_symbols = extract_script_symbols(
        "SET @x = 1;",
        Dialect::MySql,
        &catalog_with_users(),
    );
    let mssql_symbols = extract_script_symbols(
        "SET @x = 1;",
        Dialect::MsSql,
        &catalog_with_users(),
    );
    assert_eq!(mysql_symbols.variables.len(), 1);
    assert!(mssql_symbols.variables.is_empty());
}

#[test]
fn mssql_at_prefix_auto_opens_and_shows_variables() {
    use dbcraft_sql::should_open_completion_on_input;

    for sql in ["select @", "DECLARE @x INT;\nselect @"] {
        assert!(
            should_open_completion_on_input(sql, sql.len(), true, None, Some(Dialect::MsSql)),
            "typing @ must auto-open completion for {sql:?}"
        );
    }
    assert!(should_open_completion_on_input(
        "SELECT * FROM #",
        "SELECT * FROM #".len(),
        true,
        None,
        Some(Dialect::MsSql)
    ));

    let engine = engine(Dialect::MsSql);
    let items = engine.complete("select @", "select @".len());
    assert!(items.iter().any(|item| item.label == "@@ROWCOUNT"
        && item.kind == CompletionKind::Variable
        && item.detail == "系统变量"));
    assert!(items
        .iter()
        .all(|item| item.label.starts_with('@') && item.kind == CompletionKind::Variable));

    let sql = "DECLARE @x INT;\nselect @";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "@x"
        && item.kind == CompletionKind::Variable
        && item.detail == "INT (变量)"));
    assert!(items.iter().any(|item| item.label == "@@ROWCOUNT"));
    let x_index = items.iter().position(|item| item.label == "@x").unwrap();
    let sys_index = items
        .iter()
        .position(|item| item.label == "@@ROWCOUNT")
        .unwrap();
    assert!(x_index < sys_index);

    // MSSQL identifiers are case-insensitive; lowercase declarations and
    // references still complete by their @ / # prefix.
    let sql = "declare @foo int;\nselect @";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "@foo"
        && item.kind == CompletionKind::Variable));

    let sql = "create table #tmp (id int);\nselect * from #";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "#tmp"
        && item.detail == "临时表"
        && item.insert == "[#tmp]"));
    assert!(items.iter().all(|item| item.label.starts_with('#')));

    let sql = "create table #tmp (id int);\nselect #tmp. from #tmp";
    let items = engine.complete(sql, sql.find("#tmp.").unwrap() + "#tmp.".len());
    assert!(items.iter().any(|item| item.label == "id" && item.detail == "int"));
}

#[test]
fn mysql_slot_mapping_expression_and_relation() {
    let expression = extract_script_symbols(
        "SET @x = 1;",
        Dialect::MySql,
        &Catalog::default(),
    );
    assert_eq!(expression.variables.len(), 1);

    let context = dbcraft_sql::extract_completion_context(
        "SELECT * FROM users WHERE ",
        "SELECT * FROM users WHERE ".len(),
        Some(Dialect::MySql),
    );
    assert_eq!(context.slot, dbcraft_sql::CompletionSlot::Expression);
    let context = dbcraft_sql::extract_completion_context(
        "SELECT * FROM ",
        "SELECT * FROM ".len(),
        Some(Dialect::MySql),
    );
    assert_eq!(context.slot, dbcraft_sql::CompletionSlot::Relation);
    let context = dbcraft_sql::extract_completion_context(
        "INSERT INTO #tmp (",
        "INSERT INTO #tmp (".len(),
        Some(Dialect::MsSql),
    );
    assert_eq!(context.slot, dbcraft_sql::CompletionSlot::ColumnName);
}
