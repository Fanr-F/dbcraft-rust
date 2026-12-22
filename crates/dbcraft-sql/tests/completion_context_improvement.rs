use dbcraft_sql::{
    Catalog, ColumnInfo, Completion, CompletionConfig, CompletionEngine, CompletionKind, Dialect,
    SnippetInfo, TableInfo, extract_completion_context, function_completions, keyword_completions,
    should_open_completion_on_input,
};

fn catalog() -> Catalog {
    Catalog {
        tables: vec![TableInfo {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
            columns: vec![
                ColumnInfo::new("id", "INT"),
                ColumnInfo::new("name", "NVARCHAR(100)"),
            ],
            ..TableInfo::default()
        }],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        active_schema: Some("dbo".into()),
        ..Catalog::default()
    }
}

fn engine(dialect: Dialect) -> CompletionEngine {
    let mut engine = CompletionEngine::new(dialect);
    engine.set_catalog(catalog());
    engine
}

fn labels(engine: &CompletionEngine, sql: &str) -> Vec<String> {
    engine
        .complete(sql, sql.len())
        .into_iter()
        .map(|item| item.label)
        .collect()
}

fn assert_has(items: &[String], expected: &str, context: &str) {
    assert!(
        items.iter().any(|item| item == expected),
        "{context}: missing {expected}: {items:?}"
    );
}

fn assert_completions_eq(left: &[Completion], right: &[Completion], context: &str) {
    assert_eq!(left.len(), right.len(), "{context}: length mismatch");
    for (index, (left, right)) in left.iter().zip(right).enumerate() {
        assert_eq!(left.label, right.label, "{context}[{index}]: label");
        assert_eq!(left.insert, right.insert, "{context}[{index}]: insert");
        assert_eq!(left.detail, right.detail, "{context}[{index}]: detail");
        assert_eq!(left.kind, right.kind, "{context}[{index}]: kind");
        assert_eq!(
            left.replace_start, right.replace_start,
            "{context}[{index}]: replace_start"
        );
        assert_eq!(
            left.replace_end, right.replace_end,
            "{context}[{index}]: replace_end"
        );
        assert_eq!(
            left.cursor_offset, right.cursor_offset,
            "{context}[{index}]: cursor_offset"
        );
        assert_eq!(left.matches, right.matches, "{context}[{index}]: matches");
        assert_eq!(
            left.snippet_id, right.snippet_id,
            "{context}[{index}]: snippet_id"
        );
    }
}

#[test]
fn tc01_mssql_dbcc_prefixes_keep_suggestions() {
    let engine = engine(Dialect::MsSql);
    for prefix in ["d", "db", "dbc", "dbcc"] {
        let items = labels(&engine, prefix);
        assert!(
            !items.is_empty(),
            "typing {prefix:?} should keep completion non-empty"
        );
        if prefix == "dbcc" {
            assert_has(&items, "DBCC", "dbcc full keyword");
        }
        let context = extract_completion_context(prefix, prefix.len(), Some(Dialect::MsSql));
        assert!(should_open_completion_on_input(
            prefix,
            prefix.len(),
            true,
            Some(&context),
            Some(Dialect::MsSql)
        ));
    }
}

#[test]
fn tc02_mssql_dbcc_space_lists_commands() {
    let engine = engine(Dialect::MsSql);
    let items = labels(&engine, "DBCC ");
    for expected in ["CHECKDB", "CHECKALLOC", "CHECKTABLE"] {
        assert_has(&items, expected, "DBCC space");
    }
}

#[test]
fn tc03_mssql_dbcc_with_full_keyword_keeps_suggestion() {
    let sql = "DBCC CHECKDB WITH";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert_ne!(context.clause, "dbcc-with");
    let engine = engine(Dialect::MsSql);
    let items = labels(&engine, sql);
    assert_has(&items, "WITH", "DBCC CHECKDB WITH without space");
}

#[test]
fn tc04_mssql_dbcc_with_space_lists_options() {
    let sql = "DBCC CHECKDB WITH ";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert_eq!(context.clause, "dbcc-with");
    let engine = engine(Dialect::MsSql);
    let items = labels(&engine, sql);
    assert_has(&items, "NO_INFOMSGS", "DBCC CHECKDB WITH space");
}

#[test]
fn tc05_mssql_for_system_time_waits_for_delimiter() {
    let without_space = "SELECT * FROM t FOR SYSTEM_TIME ALL";
    let with_space = "SELECT * FROM t FOR SYSTEM_TIME ALL ";
    let without_context = extract_completion_context(
        without_space,
        without_space.len(),
        Some(Dialect::MsSql),
    );
    let with_context =
        extract_completion_context(with_space, with_space.len(), Some(Dialect::MsSql));
    assert_ne!(without_context.clause, "mssql-from-after-source");
    assert_eq!(with_context.clause, "mssql-from-after-source");
}

#[test]
fn tc06_mssql_merge_update_waits_for_delimiter() {
    let base = "MERGE INTO dbo.users AS t USING dbo.orders AS s ON t.id = s.user_id \
                WHEN MATCHED THEN UPDATE SET t.name = s.name";
    let without_context =
        extract_completion_context(base, base.len(), Some(Dialect::MsSql));
    let with_space = format!("{base} ");
    let with_context =
        extract_completion_context(&with_space, with_space.len(), Some(Dialect::MsSql));
    assert_ne!(without_context.clause, "mssql-merge-after-action");
    assert_eq!(with_context.clause, "mssql-merge-after-action");
}

#[test]
fn tc07_complete_with_context_matches_complete_with_config() {
    for (dialect, sql) in [
        (Dialect::MySql, "SELECT * FROM us"),
        (Dialect::MariaDb, "SELECT id, na"),
        (Dialect::MsSql, "SELECT * FROM dbo.us"),
        (Dialect::MsSql, "DBCC "),
        (Dialect::Sqlite, "SELECT * FROM us"),
    ] {
        let engine = engine(dialect);
        let cursor = sql.len();
        let expected = engine.complete(sql, cursor);
        let context = extract_completion_context(sql, cursor, Some(dialect));
        let actual = engine.complete_with_context(
            sql,
            cursor,
            &context,
            CompletionConfig::default(),
        );
        assert_completions_eq(&expected, &actual, &format!("{dialect:?} {sql:?}"));
    }

    // The passed-in context must be honored instead of being re-extracted.
    let engine = engine(Dialect::MsSql);
    let sql = "SELECT ";
    let mut context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    context.needle = "COU".into();
    let items: Vec<String> = engine
        .complete_with_context(sql, sql.len(), &context, CompletionConfig::default())
        .into_iter()
        .map(|item| item.label)
        .collect();
    assert_has(&items, "COUNT", "precomputed context needle");
}

#[test]
fn tc08_keyword_and_function_cache_preserve_version_filtering() {
    let mysql_old = keyword_completions(Some(Dialect::MySql), Some("5.7.44"));
    let mysql_new = keyword_completions(Some(Dialect::MySql), Some("8.0.44"));
    assert!(!mysql_old.iter().any(|item| item == "WITH"));
    assert!(mysql_new.iter().any(|item| item == "WITH"));
    // Repeated calls hit the same cache key and keep identical results.
    assert_eq!(
        keyword_completions(Some(Dialect::MySql), Some("8.0.44")),
        mysql_new
    );

    let mssql = keyword_completions(Some(Dialect::MsSql), Some("16.0"));
    assert!(mssql.iter().any(|item| item == "TOP"));
    assert!(mssql.iter().any(|item| item == "DBCC"));

    let sqlite_old = keyword_completions(Some(Dialect::Sqlite), Some("3.34"));
    let sqlite_new = keyword_completions(Some(Dialect::Sqlite), Some("3.35"));
    assert!(!sqlite_old.iter().any(|item| item == "RETURNING"));
    assert!(sqlite_new.iter().any(|item| item == "RETURNING"));

    assert!(function_completions(Dialect::MsSql).contains(&"COUNT"));
    assert!(function_completions(Dialect::MySql).contains(&"GROUP_CONCAT"));
}

#[test]
fn tc09_existing_select_and_snippet_behaviour_remains() {
    let select_items = labels(&engine(Dialect::MsSql), "select");
    assert_has(&select_items, "SELECT", "select full keyword");

    for dialect in [Dialect::MySql, Dialect::MsSql, Dialect::Sqlite] {
        let mut catalog = catalog();
        catalog.snippets.push(SnippetInfo {
            prefix: "ssf".into(),
            name: "SELECT * FROM fragment".into(),
            body: "SELECT * FROM ".into(),
            enabled: true,
            ..SnippetInfo::new("ssf", "SELECT * FROM fragment", "SELECT * FROM ")
        });
        let mut engine = CompletionEngine::new(dialect);
        engine.set_catalog(catalog);
        let items = engine.complete("ssf", 3);
        assert!(
            items
                .iter()
                .any(|item| item.label == "ssf" && item.kind == CompletionKind::Snippet),
            "{dialect:?}: ssf snippet missing"
        );
    }
}
