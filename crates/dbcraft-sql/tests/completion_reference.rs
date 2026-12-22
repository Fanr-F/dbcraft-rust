use std::collections::BTreeMap;

use dbcraft_sql::{
    Catalog, ColumnInfo, CompletionCandidate, CompletionColumn,
    CompletionEnvironment, CompletionForeignKey, CompletionGroups, CompletionKind,
    CompletionMetadataProvider, CompletionObject, CompletionObjectKind, Dialect, ForeignKeyInfo,
    MetadataTarget, RoutineInfo, RoutineKind, SnippetInfo, SnippetScope, SystemObjectInfo,
    TableInfo,
    apply_completion, build_join_condition, complete_with_provider,
    completion_candidates_for_context, completion_expectation, completion_result_limit,
    completion_snippet_candidates, extract_attached_databases, extract_completion_context,
    extract_signature_help, extract_virtual_tables, exclude_referenced_tables,
    filter_completions, find_snippet_for_prefix, foreign_key_equalities,
    foreign_key_join_targets, function_completions, keyword_completions, match_completion_case,
    normalize_completion_name_case, qualified_object_name, quote_completion_identifier,
    rank_completions, should_auto_trigger_completion, should_open_completion_on_input,
    snippet_scope_for_dialect, split_qualifier, strip_schema_prefix, suggest_join_alias,

};

fn cand(label: &str, kind: CompletionKind) -> CompletionCandidate {
    CompletionCandidate::new(label, kind)
}

#[test]
fn context_extracts_prefix_qualifier_tables_clause() {
    let text = "SELECT * FROM demo_us";
    let context = extract_completion_context(text, text.len(), None);
    assert_eq!(context.prefix, "demo_us");
    assert_eq!(context.start, text.len() - "demo_us".len());

    let dotted = extract_completion_context("SELECT db.us", 13, None);
    assert_eq!(dotted.prefix, "db.us");
    assert_eq!(dotted.qualifier, "db");
    assert_eq!(dotted.needle, "us");
    assert_eq!(dotted.replace_start, 10);

    let alias_context = extract_completion_context("SELECT u. FROM users u", 9, None);
    assert_eq!(alias_context.qualifier, "u");
    assert_eq!(alias_context.needle, "");
    assert_eq!(alias_context.replace_start, 9);

    let join_text = "SELECT u.id FROM users u JOIN orders o ON u.id = o.user_id";
    let join_context = extract_completion_context(join_text, join_text.len(), None);
    assert_eq!(join_context.tables.len(), 2);
    assert_eq!(join_context.tables[0].table, "users");
    assert_eq!(join_context.tables[0].alias.as_deref(), Some("u"));
    assert_eq!(join_context.tables[1].table, "orders");
    assert_eq!(join_context.tables[1].alias.as_deref(), Some("o"));
    assert_eq!(join_context.clause, "on");

    let empty = extract_completion_context("SELECT * FROM ", 14, None);
    assert_eq!(empty.prefix, "");
    assert_eq!(empty.start, 14);

    assert!(function_completions(Dialect::Sqlite).contains(&"COUNT"));
    assert!(function_completions(Dialect::MsSql).contains(&"GETDATE"));
}

#[test]
fn signatures_match_reference() {
    let dateadd = extract_signature_help("SELECT DATEADD(", 15, Dialect::MsSql).unwrap();
    assert_eq!(dateadd.name, "DATEADD");
    assert_eq!(dateadd.parameters.len(), 3);
    assert_eq!(dateadd.active_parameter, 0);

    let concat = extract_signature_help("SELECT CONCAT(a, ", 17, Dialect::MySql).unwrap();
    assert_eq!(concat.name, "CONCAT");
    assert_eq!(concat.active_parameter, 1);

    let strftime =
        extract_signature_help("SELECT STRFTIME('%Y', ", 22, Dialect::Sqlite).unwrap();
    assert_eq!(strftime.name, "STRFTIME");
    assert_eq!(strftime.active_parameter, 1);

    assert!(extract_signature_help("SELECT COUNT(id)", 17, Dialect::Sqlite).is_none());
}

#[test]
fn filters_and_applies_completions() {
    let items = vec!["users", "demo_users", "orders", "user_roles", "Users"];
    let items: Vec<String> = items.into_iter().map(str::to_string).collect();
    assert_eq!(
        filter_completions(&items, "user", 50),
        vec!["user_roles", "users", "demo_users"]
    );
    assert!(filter_completions(&items, "zzz", 50).is_empty());
    assert_eq!(filter_completions(&["a", "A", "a "].map(str::to_string).to_vec(), "", 50).len(), 1);
    assert_eq!(filter_completions(&items, "user", 2).len(), 2);

    let applied = apply_completion("SELECT * FROM demo_us", 14, 21, "demo_users", None);
    assert_eq!(applied.0, "SELECT * FROM demo_users");
    assert_eq!(applied.1, "SELECT * FROM demo_users".len());
    let middle = apply_completion("SELECT  FROM t", 7, 7, "name", None);
    assert_eq!(middle.0, "SELECT name FROM t");
}

#[test]
fn qualifiers_and_table_parsing_match_reference() {
    assert_eq!(split_qualifier("db.[dbo].`users`"), vec!["db", "dbo", "users"]);

    let sql = "SELECT * FROM [demo].[dbo].[users] u";
    let context = extract_completion_context(sql, sql.len(), None);
    assert_eq!(context.tables.len(), 1);
    assert_eq!(context.tables[0].parts, vec!["demo", "dbo", "users"]);
    assert_eq!(context.tables[0].alias.as_deref(), Some("u"));

    let sql = "SELECT * FROM `demo`.`users` u";
    let context = extract_completion_context(sql, sql.len(), None);
    assert_eq!(context.tables[0].parts, vec!["demo", "users"]);

    let sql = "SELECT * FROM users u, orders o WHERE ";
    let context = extract_completion_context(sql, sql.len(), None);
    assert_eq!(context.tables.len(), 2);
    assert_eq!(context.tables[1].alias.as_deref(), Some("o"));

    let sql = "SELECT * FROM users ORDER  BY name";
    let context = extract_completion_context(sql, sql.len(), None);
    assert_eq!(context.clause, "order by");
}

#[test]
fn attached_databases_case_and_triggers() {
    let attached =
        extract_attached_databases("ATTACH DATABASE 'C:\\\\data\\\\aux.db' AS aux;\nSELECT * FROM aux.users;");
    assert_eq!(attached, vec!["aux"]);

    assert_eq!(match_completion_case("SELECT", "sel"), "select");
    assert_eq!(match_completion_case("select", "SEL"), "SELECT");
    assert_eq!(match_completion_case("DemoUsers", "dem"), "DemoUsers");
    assert_eq!(
        apply_completion("SEL", 0, 3, "SELECT", None).0,
        "SELECT"
    );
    assert_eq!(
        apply_completion("select * from DEMO_US", 14, 21, "demo_users", None).0,
        "select * from DEMO_USERS"
    );

    let trigger = |sql: &str| should_auto_trigger_completion(sql);
    assert!(trigger("SELECT "));
    assert!(trigger("SELECT DISTINCT "));
    assert!(should_open_completion_on_input("SELECT ", 7, true, None, None));
    assert!(trigger("SELECT * FROM "));
    assert!(!trigger("SELECT * FROM demo "));
    assert!(!trigger("SELECT * FRO "));
    assert!(should_open_completion_on_input("sele", 4, true, None, None));
    assert!(should_open_completion_on_input("select u.", 9, true, None, None));
    assert!(!should_open_completion_on_input(
        "sele",
        4,
        false,
        None,
        None
    ));
    assert!(!should_open_completion_on_input(
        "SELECT 1 ",
        9,
        true,
        None,
        None
    ));
    assert!(trigger("SELECT * FROM users WHERE "));
    assert!(trigger("SELECT * FROM users ORDER BY "));
    assert!(trigger("SELECT * FROM users GROUP BY "));
    assert!(trigger("SELECT * FROM users HAVING "));
    assert!(trigger("SELECT * FROM users u JOIN orders o ON "));
    assert!(!trigger("CREATE INDEX idx ON users "));
    assert!(should_open_completion_on_input("SELECT id, ", 11, true, None, None));
    assert!(should_open_completion_on_input("SELECT * FROM users, ", 22, true, None, None));
    assert!(should_open_completion_on_input("SELECT * FROM users ORDER BY id, ", 33, true, None, None));
    assert!(!should_open_completion_on_input("INSERT INTO users VALUES (1, ", 29, true, None, None));
}

#[test]
fn context_candidates_filter_by_clause() {
    let groups = CompletionGroups {
        keywords: std::sync::Arc::from([String::from("SELECT"), String::from("FROM")]),
        functions: std::sync::Arc::from([String::from("COUNT")]),
        objects: vec![
            dbcraft_sql::GroupObject {
                name: "users".into(),
                kind: CompletionKind::Table,
                schema: None,
            },
            dbcraft_sql::GroupObject {
                name: "v_users".into(),
                kind: CompletionKind::View,
                schema: None,
            },
            dbcraft_sql::GroupObject {
                name: "p_refresh".into(),
                kind: CompletionKind::Procedure,
                schema: None,
            },
        ],
        databases: vec!["fanr".into()],
        schemas: vec!["dbo".into()],
    };
    let labels_of = |sql: &str| -> Vec<String> {
        let context = extract_completion_context(sql, sql.len(), None);
        completion_candidates_for_context(&context, &groups)
            .into_iter()
            .map(|item| item.label)
            .collect()
    };
    let from = labels_of("SELECT * FROM ");
    assert!(from.contains(&"users".to_string()));
    assert!(from.contains(&"v_users".to_string()));
    assert!(from.contains(&"dbo".to_string()));
    assert!(from.contains(&"fanr".to_string()));
    assert!(!from.contains(&"p_refresh".to_string()));
    assert!(!from.contains(&"COUNT".to_string()));
    assert!(!from.contains(&"SELECT".to_string()));
    let exec = labels_of("EXEC ");
    assert_eq!(exec, vec!["p_refresh"]);
    let select = labels_of("SELECT ");
    assert!(select.contains(&"COUNT".to_string()));
    assert!(select.contains(&"SELECT".to_string()));
    assert!(!select.contains(&"users".to_string()));
    let use_labels = labels_of("USE ");
    assert_eq!(use_labels, vec!["fanr"]);
    assert!(labels_of("SELECT u.").is_empty());
}

#[test]
fn literals_quotes_and_brackets() {
    let context = extract_completion_context("SELECT 'a;b' FROM users u WHERE u.", 34, None);
    assert_eq!(context.tables.len(), 1);
    assert_eq!(context.qualifier, "u");
    assert!(!context.in_literal);
    assert!(extract_completion_context("SELECT 'ab", 10, None).in_literal);
    assert!(!should_open_completion_on_input(
        "SELECT 'ab",
        10,
        true,
        None,
        None
    ));
    assert!(extract_completion_context("SELECT -- note", 14, None).in_literal);

    let bracket = extract_completion_context("SELECT [us", 10, None);
    assert_eq!(bracket.needle, "us");
    assert_eq!(bracket.replace_start, 7);
    assert_eq!(bracket.replace_end, 10);
    assert!(!bracket.in_literal);
    assert_eq!(
        apply_completion("SELECT [us", 7, 10, "users", Some("[users]")).0,
        "SELECT [users]"
    );
    let bracket_closed = extract_completion_context("SELECT [us]", 10, None);
    assert_eq!(bracket_closed.replace_end, 11);
    assert_eq!(bracket_closed.needle, "us");
    let backtick = extract_completion_context("SELECT `us", 10, None);
    assert_eq!(backtick.needle, "us");
    assert_eq!(backtick.replace_start, 7);
    let quoted_qualifier = extract_completion_context("SELECT [dbo].[us", 16, None);
    assert_eq!(quoted_qualifier.qualifier, "[dbo]");
    assert_eq!(quoted_qualifier.needle, "us");
    assert_eq!(quoted_qualifier.replace_start, 13);
}

#[test]
fn wildcard_and_insert_column_lists() {
    let wildcard = extract_completion_context("SELECT * FROM users", 8, None);
    assert!(wildcard.wildcard);
    assert_eq!(wildcard.replace_start, 7);
    assert_eq!(wildcard.replace_end, 8);
    assert!(!extract_completion_context("SELECT COUNT(*) FROM users", 13, None).wildcard);
    assert!(!extract_completion_context("SELECT a * b FROM t", 10, None).wildcard);

    let insert = extract_completion_context("INSERT INTO demo_users (", 25, None);
    assert!(insert.insert_column_list);
    assert_eq!(insert.insert_table.as_ref().unwrap().table, "demo_users");
    assert!(completion_candidates_for_context(&insert, &groups_empty()).is_empty());
    assert!(should_open_completion_on_input(
        "INSERT INTO demo_users (",
        25,
        true,
        None,
        None
    ));
    assert!(should_open_completion_on_input(
        "INSERT INTO demo_users (id,",
        28,
        true,
        None,
        None
    ));
    assert!(!should_open_completion_on_input(
        "INSERT INTO demo_users VALUES (",
        31,
        true,
        None,
        None
    ));
    let qualified = extract_completion_context("INSERT INTO [demo].[dbo].[users] (", 36, None);
    assert_eq!(
        qualified.insert_table.unwrap().parts,
        vec!["demo", "dbo", "users"]
    );
    let ignore = extract_completion_context("INSERT IGNORE INTO `db`.`users` (", 34, None);
    assert_eq!(ignore.insert_table.unwrap().table, "users");
    assert!(!extract_completion_context("SELECT fn(", 10, None).insert_column_list);
}

fn groups_empty() -> CompletionGroups {
    CompletionGroups::default()
}

#[test]
fn dbcc_and_use_context() {
    let context = extract_completion_context("DBCC ", 5, None);
    assert_eq!(context.clause, "dbcc");
    let candidates = completion_candidates_for_context(&context, &groups_empty());
    assert!(candidates.iter().any(|item| item.label == "CHECKDB"));
    assert!(candidates.iter().any(|item| item.label == "SHOW_STATISTICS"));
    let partial = extract_completion_context("DBCC CHECK", 10, None);
    assert_eq!(partial.clause, "dbcc");
    assert_eq!(partial.needle, "CHECK");
    let ranked = rank_completions(candidates.clone(), "CHECKDB", Some(&partial), 50);
    assert_eq!(ranked[0].label, "CHECKDB");
    assert!(should_open_completion_on_input("DBCC ", 5, true, None, None));
    let with_context = extract_completion_context("DBCC CHECKDB WITH ", 18, None);
    assert_eq!(with_context.clause, "dbcc-with");
    let options = completion_candidates_for_context(&with_context, &groups_empty());
    assert!(options.iter().any(|item| item.label == "NO_INFOMSGS"));
    assert!(!options.iter().any(|item| item.label == "REPAIR_ALLOW_DATA_LOSS"));
    assert!(should_open_completion_on_input(
        "DBCC CHECKDB WITH ",
        18,
        true,
        None,
        None
    ));
    assert_eq!(
        extract_completion_context("DBCC CHECKDB ", 14, None).clause,
        ""
    );
}

#[test]
fn ranking_rules_match_reference() {
    let ranked = rank_completions(
        vec![
            cand("SELECT", CompletionKind::Keyword),
            cand("orders", CompletionKind::Table),
            {
                let mut users = cand("users", CompletionKind::Table);
                users.priority = Some(0);
                users
            },
            cand("user_roles", CompletionKind::Table),
            cand("zzz", CompletionKind::Table),
        ],
        "us",
        None,
        50,
    );
    let labels: Vec<&str> = ranked.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["users", "user_roles"]);
    assert_eq!(ranked[0].matches, vec![0, 1]);

    let fuzzy = rank_completions(vec![cand("created_at", CompletionKind::Column)], "ca", None, 50);
    assert_eq!(fuzzy.len(), 1);
    assert_eq!(fuzzy[0].matches, vec![0, 8]);

    let fr = rank_completions(
        vec![
            cand("FREE", CompletionKind::Keyword),
            cand("FREETEXT", CompletionKind::Keyword),
            cand("FROM", CompletionKind::Keyword),
        ],
        "fr",
        None,
        50,
    );
    assert_eq!(fr[0].label, "FROM");

    let co = rank_completions(
        vec![
            cand("COMMIT", CompletionKind::Keyword),
            cand("COUNT", CompletionKind::Function),
        ],
        "co",
        None,
        50,
    );
    assert_eq!(co[0].label, "COUNT");

    let strict = rank_completions(
        vec![
            cand("sessions", CompletionKind::Table),
            cand("users", CompletionKind::Table),
            cand("user_settings", CompletionKind::Table),
            cand("SELECT", CompletionKind::Keyword),
        ],
        "se",
        None,
        50,
    );
    let labels: Vec<&str> = strict.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["sessions", "SELECT"]);

    let fallback = rank_completions(
        vec![
            cand("users", CompletionKind::Table),
            cand("releases", CompletionKind::Table),
        ],
        "se",
        None,
        50,
    );
    assert!(fallback.iter().any(|item| item.label == "releases"));

    let weighted = rank_completions(
        vec![
            cand("UNION", CompletionKind::Keyword),
            cand("users", CompletionKind::Table),
            cand("user_id", CompletionKind::Column),
        ],
        "u",
        None,
        50,
    );
    let labels: Vec<&str> = weighted.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["user_id", "users", "UNION"]);

    let exact = rank_completions(
        vec![
            cand("user_roles", CompletionKind::Table),
            cand("user", CompletionKind::Table),
        ],
        "user",
        None,
        50,
    );
    assert_eq!(exact[0].label, "user");

    let mut boosted_a = cand("users", CompletionKind::Table);
    boosted_a.boost = -20;
    let boosted = rank_completions(
        vec![boosted_a, cand("user_roles", CompletionKind::Table)],
        "user",
        None,
        50,
    );
    assert_eq!(boosted[0].label, "user_roles");

    let mut id = cand("id", CompletionKind::Column);
    id.priority = Some(1);
    let mut name = cand("name", CompletionKind::Column);
    name.priority = Some(0);
    let priority = rank_completions(vec![id, name], "", None, 50);
    let labels: Vec<&str> = priority.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["name", "id"]);

    let mut system_users = cand("users", CompletionKind::Table);
    system_users.boost = -20;
    system_users.detail = Some("system".into());
    let mut user_users = cand("users", CompletionKind::Table);
    user_users.detail = Some("user".into());
    let deduped = rank_completions(vec![system_users, user_users], "us", None, 50);
    assert_eq!(deduped.len(), 1);
    assert_eq!(deduped[0].detail.as_deref(), Some("user"));
}

#[test]
fn segment_matching_and_limits() {
    let segment = rank_completions(
        vec![
            cand("dm_sql_referenced_entities", CompletionKind::View),
            cand("dm_exec_sql_text", CompletionKind::View),
            cand("dm_exec_requests", CompletionKind::View),
        ],
        "dm_sql",
        None,
        50,
    );
    let labels: Vec<&str> = segment.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["dm_sql_referenced_entities", "dm_exec_sql_text"]);

    let segment_only = rank_completions(
        vec![cand("dm_exec_sql_text", CompletionKind::View)],
        "dm_sql",
        None,
        50,
    );
    assert_eq!(segment_only.len(), 1);

    let sql_ctx = extract_completion_context("SELECT * FROM sys.sql", 21, None);
    let qualified = rank_completions(
        vec![
            cand("sql_modules", CompletionKind::View),
            cand("dm_exec_sql_text", CompletionKind::View),
        ],
        "sql",
        Some(&sql_ctx),
        50,
    );
    let labels: Vec<&str> = qualified.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["sql_modules", "dm_exec_sql_text"]);
    let plain = rank_completions(
        vec![
            cand("sql_modules", CompletionKind::View),
            cand("dm_exec_sql_text", CompletionKind::View),
        ],
        "sql",
        None,
        50,
    );
    assert_eq!(plain.len(), 1);

    let file_ctx = extract_completion_context("SELECT * FROM sys.file", 22, Some(Dialect::MySql));
    let file = rank_completions(
        vec![
            cand("host_summary_by_file_io", CompletionKind::View),
            cand("file_summary_by_instance", CompletionKind::View),
        ],
        "file",
        Some(&file_ctx),
        50,
    );
    let labels: Vec<&str> = file.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(
        labels,
        vec!["file_summary_by_instance", "host_summary_by_file_io"]
    );

    let file_io_ctx =
        extract_completion_context("SELECT * FROM sys.file_io", 25, Some(Dialect::MySql));
    let file_io = rank_completions(
        vec![
            cand("host_summary_by_file_io", CompletionKind::View),
            cand("latest_file_io", CompletionKind::View),
            cand("file_io", CompletionKind::View),
        ],
        "file_io",
        Some(&file_io_ctx),
        50,
    );
    let labels: Vec<&str> = file_io.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(
        labels,
        vec!["file_io", "host_summary_by_file_io", "latest_file_io"]
    );

    let qualified_ctx = extract_completion_context("SELECT * FROM sys.", 18, None);
    assert_eq!(completion_result_limit(&qualified_ctx), 2000);
    assert_eq!(
        completion_result_limit(&extract_completion_context("SELECT * FROM ", 14, None)),
        200
    );
    let mut many: Vec<CompletionCandidate> = (0..200)
        .map(|index| cand(&format!("a_{index:03}"), CompletionKind::View))
        .collect();
    many.push(cand("databases", CompletionKind::View));
    assert!(!rank_completions(many.clone(), "", None, 200)
        .iter()
        .any(|item| item.label == "databases"));
    assert!(rank_completions(many, "", Some(&qualified_ctx), 2000)
        .iter()
        .any(|item| item.label == "databases"));

    let relation_order = rank_completions(
        vec![
            cand("dm_b", CompletionKind::View),
            cand("dm_a", CompletionKind::View),
            cand("dm_table", CompletionKind::Table),
        ],
        "dm",
        None,
        50,
    );
    let labels: Vec<&str> = relation_order.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["dm_table", "dm_a", "dm_b"]);

    let noise = rank_completions(
        vec![
            cand("name", CompletionKind::Column),
            cand("CURRENT_TIMESTAMP", CompletionKind::Keyword),
            cand("JSON_EXTRACT", CompletionKind::Function),
        ],
        "na",
        None,
        50,
    );
    let labels: Vec<&str> = noise.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["name"]);
}

#[test]
fn expectations_and_context_weighting() {
    let from = completion_expectation(&extract_completion_context("SELECT * FROM ", 14, None));
    assert!(from.tables && from.schemas && !from.columns);
    let where_exp =
        completion_expectation(&extract_completion_context("SELECT * FROM users WHERE ", 26, None));
    assert!(where_exp.columns && !where_exp.tables);
    let on_sql = "SELECT * FROM users u JOIN orders o ON ";
    let on = completion_expectation(&extract_completion_context(on_sql, on_sql.len(), None));
    assert!(on.columns && on.join_on);
    let insert_sql = "INSERT INTO users (";
    let insert = completion_expectation(&extract_completion_context(
        insert_sql,
        insert_sql.len(),
        None,
    ));
    assert!(insert.column_names && insert.columns);

    let qualified_ctx = extract_completion_context("SELECT u. FROM users u", 9, None);
    let mut orders_alpha = cand("alpha", CompletionKind::Column);
    orders_alpha.table = Some("orders".into());
    let mut users_zeta = cand("zeta", CompletionKind::Column);
    users_zeta.table = Some("users".into());
    let ranked = rank_completions(
        vec![orders_alpha, users_zeta],
        "",
        Some(&qualified_ctx),
        50,
    );
    assert_eq!(ranked[0].label, "zeta");

    let schema_ctx = extract_completion_context("SELECT * FROM dbo.", 18, None);
    let mut sys_objects = cand("sys_objects", CompletionKind::Table);
    sys_objects.schema = Some("sys".into());
    let mut dbo_users = cand("users", CompletionKind::Table);
    dbo_users.schema = Some("dbo".into());
    let ranked = rank_completions(vec![sys_objects, dbo_users], "", Some(&schema_ctx), 50);
    assert_eq!(ranked[0].label, "users");

    let on_ctx = extract_completion_context(on_sql, on_sql.len(), None);
    let id = cand("id", CompletionKind::Column);
    let mut user_id = cand("user_id", CompletionKind::Column);
    user_id.primary_key = true;
    let ranked = rank_completions(vec![id, user_id], "", Some(&on_ctx), 50);
    assert_eq!(ranked[0].label, "user_id");

    let where_ctx = extract_completion_context("SELECT * FROM users WHERE ", 26, None);
    let mut zzz = cand("zzz", CompletionKind::Function);
    zzz.table = None;
    let mut aaa = cand("aaa", CompletionKind::Column);
    aaa.table = Some("users".into());
    let ranked = rank_completions(vec![zzz, aaa], "", Some(&where_ctx), 50);
    assert_eq!(ranked[0].label, "aaa");
}

#[test]
fn foreign_key_helpers_and_table_exclusion() {
    let references = vec![
        dbcraft_sql::ForeignKeyJoinReference {
            table: "orders".into(),
            columns: vec!["user_id".into()],
            referenced_table: "users".into(),
            referenced_columns: vec!["id".into()],
        },
        dbcraft_sql::ForeignKeyJoinReference {
            table: "orders".into(),
            columns: vec!["user_id".into()],
            referenced_table: "users".into(),
            referenced_columns: vec!["id".into()],
        },
        dbcraft_sql::ForeignKeyJoinReference {
            table: "orders".into(),
            columns: vec!["role_id".into()],
            referenced_table: "roles".into(),
            referenced_columns: vec!["id".into()],
        },
        dbcraft_sql::ForeignKeyJoinReference {
            table: "orders".into(),
            columns: vec!["org_id".into()],
            referenced_table: "dbo.orgs".into(),
            referenced_columns: vec!["id".into()],
        },
    ];
    let targets = foreign_key_join_targets(
        &references,
        &["orders".to_string(), "users".to_string()],
    );
    let target_names: Vec<&str> = targets
        .iter()
        .map(|item| item.referenced_table.as_str())
        .collect();
    assert_eq!(target_names, vec!["roles", "dbo.orgs"]);
    assert!(foreign_key_join_targets(
        &references,
        &[
            "orders".to_string(),
            "users".to_string(),
            "roles".to_string(),
            "orgs".to_string()
        ]
    )
    .is_empty());
    assert!(foreign_key_equalities(&references, &["orders".to_string()]).is_empty());
    assert_eq!(
        foreign_key_equalities(
            &references,
            &[
                "orders".to_string(),
                "users".to_string(),
                "roles".to_string(),
                "orgs".to_string()
            ]
        )
        .len(),
        3
    );
    assert!(foreign_key_equalities(
        &[dbcraft_sql::ForeignKeyJoinReference {
            table: "users".into(),
            columns: vec!["manager_id".into()],
            referenced_table: "users".into(),
            referenced_columns: vec!["id".into()],
        }],
        &["users".to_string()]
    )
    .is_empty());

    assert_eq!(suggest_join_alias("orders", &[]), "o1");
    assert_eq!(
        suggest_join_alias("dbo.users", &["u1".to_string()]),
        "u2"
    );
    assert_eq!(suggest_join_alias("123_table", &[]), "t1");
    assert_eq!(
        build_join_condition(
            "o1",
            "u1",
            &["user_id".to_string()],
            &["id".to_string()]
        ),
        "o1.user_id = u1.id"
    );
    assert_eq!(
        build_join_condition(
            "o1",
            "u1",
            &["tenant_id".to_string(), "user_id".to_string()],
            &["tenant_id".to_string(), "id".to_string()]
        ),
        "o1.tenant_id = u1.tenant_id AND o1.user_id = u1.id"
    );
    assert_eq!(
        build_join_condition("o1", "u1", &["user_id".to_string()], &[]),
        "o1.user_id = u1.user_id"
    );

    let from_text = "SELECT * FROM users, ";
    let from_ctx = extract_completion_context(from_text, from_text.len(), None);
    let filtered = exclude_referenced_tables(
        vec![
            cand("users", CompletionKind::Table),
            cand("orders", CompletionKind::Table),
            cand("user_id", CompletionKind::Column),
        ],
        &from_ctx,
    );
    let labels: Vec<&str> = filtered.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["orders", "user_id"]);
    let join_text = "SELECT * FROM users JOIN ";
    let join_ctx = extract_completion_context(join_text, join_text.len(), None);
    assert_eq!(
        exclude_referenced_tables(vec![cand("users", CompletionKind::Table)], &join_ctx).len(),
        1
    );
    let editing = "SELECT * FROM sys.databases";
    for cursor in [18, editing.len()] {
        let ctx = extract_completion_context(editing, cursor, None);
        let kept = exclude_referenced_tables(vec![cand("databases", CompletionKind::View)], &ctx);
        assert_eq!(kept.len(), 1);
    }
}

#[test]
fn keywords_versioning_quotes_and_snippets() {
    assert!(keyword_completions(Some(Dialect::MsSql), Some("16.0")).contains(&"TOP".into()));
    assert!(keyword_completions(Some(Dialect::MsSql), Some("16.0"))
        .contains(&"WAITFOR".into()));
    assert!(keyword_completions(Some(Dialect::MsSql), Some("16.0")).contains(&"DBCC".into()));
    assert!(!keyword_completions(Some(Dialect::Sqlite), Some("3.45")).contains(&"TOP".into()));
    assert!(keyword_completions(Some(Dialect::Sqlite), Some("3.35")).contains(&"RETURNING".into()));
    assert!(!keyword_completions(Some(Dialect::Sqlite), Some("3.34")).contains(&"RETURNING".into()));
    assert!(!keyword_completions(Some(Dialect::MySql), Some("5.7.44")).contains(&"WITH".into()));
    assert!(keyword_completions(Some(Dialect::MySql), Some("8.0.44")).contains(&"WITH".into()));

    assert_eq!(quote_completion_identifier(Some(Dialect::MsSql), "users"), "users");
    assert_eq!(
        quote_completion_identifier(Some(Dialect::MsSql), "my table"),
        "[my table]"
    );
    assert_eq!(
        quote_completion_identifier(Some(Dialect::MySql), "select"),
        "`select`"
    );
    assert_eq!(
        quote_completion_identifier(Some(Dialect::Sqlite), "a-b"),
        "\"a-b\""
    );
    assert_eq!(
        apply_completion("SELECT * FROM ", 14, 14, "my table", Some("[my table]")).0,
        "SELECT * FROM [my table]"
    );

    assert_eq!(normalize_completion_name_case("Users", Some(1)), "users");
    assert_eq!(normalize_completion_name_case("Users", Some(0)), "Users");
    assert_eq!(normalize_completion_name_case("Users", Some(2)), "Users");
    assert_eq!(strip_schema_prefix("sys.tables", "sys"), "tables");
    assert_eq!(strip_schema_prefix("users", "dbo"), "users");
    assert_eq!(strip_schema_prefix("dbo.users", "dbo"), "users");
    assert_eq!(strip_schema_prefix("SYS.tables", "sys"), "tables");
    assert_eq!(qualified_object_name("users", Some("dbo")), "dbo.users");
    assert_eq!(
        qualified_object_name("sales.orders", Some("sales")),
        "sales.orders"
    );
    assert_eq!(qualified_object_name("users", None), "users");

    assert_eq!(snippet_scope_for_dialect(Some(Dialect::MySql)), Some(SnippetScope::MySql));
    assert_eq!(
        snippet_scope_for_dialect(Some(Dialect::MariaDb)),
        Some(SnippetScope::MySql)
    );
    assert_eq!(snippet_scope_for_dialect(Some(Dialect::MsSql)), Some(SnippetScope::MsSql));
    assert_eq!(snippet_scope_for_dialect(Some(Dialect::Sqlite)), Some(SnippetScope::Sqlite));
    assert_eq!(snippet_scope_for_dialect(None), None);

    let snippets = vec![
        SnippetInfo::new("ssf", "SELECT * FROM", "SELECT * FROM "),
        {
            let mut s = SnippetInfo::new("st100", "TOP 100", "SELECT TOP 100 * FROM ");
            s.scope = SnippetScope::MsSql;
            s
        },
        {
            let mut s = SnippetInfo::new("st100", "LIMIT 100", "SELECT * FROM  LIMIT 100");
            s.scope = SnippetScope::MySql;
            s
        },
        {
            let mut s = SnippetInfo::new("off", "", "SELECT 1");
            s.enabled = false;
            s
        },
        SnippetInfo::new("blank", "", "   "),
    ];
    let sqlite_ctx = extract_completion_context("SELECT ssf", 10, Some(Dialect::Sqlite));
    let sqlite_snippets =
        completion_snippet_candidates(&snippets, &sqlite_ctx, Some(Dialect::Sqlite));
    assert!(sqlite_snippets.iter().any(|item| item.label == "ssf"));
    assert!(!sqlite_snippets.iter().any(|item| item.label == "st100"));
    assert!(!sqlite_snippets
        .iter()
        .any(|item| item.label == "off" || item.label == "blank"));

    let mssql_ctx = extract_completion_context("SELECT st100", 12, Some(Dialect::MsSql));
    let mssql_snippets = completion_snippet_candidates(&snippets, &mssql_ctx, Some(Dialect::MsSql));
    assert!(mssql_snippets
        .iter()
        .any(|item| item.label == "st100"
            && item.insert_text.as_deref().unwrap_or("").contains("TOP 100")));
    let mysql_ctx = extract_completion_context("SELECT st100", 12, Some(Dialect::MySql));
    let mysql_snippets = completion_snippet_candidates(&snippets, &mysql_ctx, Some(Dialect::MySql));
    assert!(mysql_snippets
        .iter()
        .any(|item| item.label == "st100"
            && item.insert_text.as_deref().unwrap_or("").contains("LIMIT 100")));

    let literal_ctx = extract_completion_context("SELECT 'ssf", 11, Some(Dialect::Sqlite));
    assert!(completion_snippet_candidates(&snippets, &literal_ctx, Some(Dialect::Sqlite)).is_empty());
    let qualifier_ctx = extract_completion_context("SELECT dbo.ssf", 14, Some(Dialect::MsSql));
    assert!(completion_snippet_candidates(&snippets, &qualifier_ctx, Some(Dialect::MsSql)).is_empty());
    let empty_ctx = extract_completion_context("SELECT ", 7, Some(Dialect::Sqlite));
    assert!(completion_snippet_candidates(&snippets, &empty_ctx, Some(Dialect::Sqlite)).is_empty());
    let one_char = extract_completion_context("SELECT s", 8, Some(Dialect::Sqlite));
    assert!(completion_snippet_candidates(&snippets, &one_char, Some(Dialect::Sqlite)).is_empty());

    assert!(find_snippet_for_prefix(&snippets, "ST100", Some(Dialect::MsSql))
        .unwrap()
        .body
        .contains("TOP 100"));
    assert!(find_snippet_for_prefix(&snippets, "st100", Some(Dialect::Sqlite)).is_none());

    let ranked = rank_completions(
        vec![
            completion_snippet_candidates(&snippets, &mssql_ctx, Some(Dialect::MsSql))
                .into_iter()
                .find(|item| item.label == "st100")
                .unwrap(),
            cand("st100", CompletionKind::Table),
        ],
        "st100",
        Some(&mssql_ctx),
        10,
    );
    assert_eq!(ranked[0].kind, CompletionKind::Snippet);
}

#[test]
fn virtual_tables_match_reference() {
    let cte = extract_virtual_tables(
        "WITH recent AS (SELECT id, name FROM users WHERE id > 1) SELECT * FROM recent",
        None,
    );
    assert_eq!(cte.len(), 1);
    assert_eq!(cte[0].name, "recent");
    assert_eq!(cte[0].columns, vec!["id", "name"]);
    let explicit = extract_virtual_tables(
        "WITH x(a, b) AS (SELECT id, name FROM users) SELECT * FROM x",
        None,
    );
    assert_eq!(explicit[0].columns, vec!["a", "b"]);
    let derived = extract_virtual_tables(
        "SELECT u.user_id FROM (SELECT id AS user_id, name FROM users) u",
        None,
    );
    assert_eq!(derived.len(), 1);
    assert_eq!(derived[0].name, "u");
    assert_eq!(derived[0].columns, vec!["user_id", "name"]);
    assert!(
        extract_virtual_tables("SELECT * FROM (SELECT * FROM users) u", None).is_empty()
    );
}

#[test]
fn ast_analysis_matches_reference() {
    use dbcraft_sql::{analyze_statement, clear_analysis_cache};

    clear_analysis_cache();
    let join_sql = "SELECT u.id FROM users u JOIN orders o ON o.user_id = u.id";
    let ctx = extract_completion_context(join_sql, join_sql.len(), Some(Dialect::MySql));
    let joined: Vec<String> = ctx
        .tables
        .iter()
        .map(|table| format!("{}:{}", table.table, table.alias.clone().unwrap_or_default()))
        .collect();
    assert_eq!(joined, vec!["users:u", "orders:o"]);

    let mssql_sql = "SELECT * FROM [dbo].[users] u";
    let mssql_ctx = extract_completion_context(mssql_sql, mssql_sql.len(), Some(Dialect::MsSql));
    assert_eq!(mssql_ctx.tables[0].parts, vec!["dbo", "users"]);
    assert_eq!(mssql_ctx.tables[0].schema.as_deref(), Some("dbo"));
    assert_eq!(mssql_ctx.tables[0].alias.as_deref(), Some("u"));

    let mysql_sql = "SELECT * FROM db1.users u";
    let mysql_ctx = extract_completion_context(mysql_sql, mysql_sql.len(), Some(Dialect::MySql));
    assert_eq!(mysql_ctx.tables[0].database.as_deref(), Some("db1"));
    assert_eq!(mysql_ctx.tables[0].parts, vec!["db1", "users"]);

    let incomplete_sql = "SELECT * FROM users WHERE ";
    let incomplete_ctx =
        extract_completion_context(incomplete_sql, incomplete_sql.len(), Some(Dialect::MySql));
    assert_eq!(
        incomplete_ctx
            .tables
            .iter()
            .map(|table| table.table.clone())
            .collect::<Vec<_>>(),
        vec!["users"]
    );

    let declared_cte = "WITH x(id, name) AS (SELECT id, name FROM users) SELECT * FROM x";
    let declared = extract_virtual_tables(declared_cte, Some(Dialect::MySql));
    assert_eq!(declared[0].name, "x");
    assert_eq!(declared[0].columns, vec!["id", "name"]);

    let inferred_cte = "WITH x AS (SELECT id AS uid, name FROM users) SELECT * FROM x";
    let inferred = extract_virtual_tables(inferred_cte, Some(Dialect::MySql));
    assert_eq!(inferred[0].name, "x");
    assert_eq!(inferred[0].columns, vec!["uid", "name"]);

    let derived = extract_virtual_tables(
        "SELECT u.user_id FROM (SELECT id AS user_id, name FROM users) u",
        Some(Dialect::MySql),
    );
    assert_eq!(derived.len(), 1);
    assert_eq!(derived[0].name, "u");
    assert_eq!(derived[0].columns, vec!["user_id", "name"]);

    let analysis = analyze_statement(join_sql, Some(Dialect::MySql)).expect("AST analysis");
    assert_eq!(analysis.tables.len(), 2);
}

struct MockProvider {
    user_objects: Vec<(String, Vec<CompletionObject>)>,
    system_objects: Vec<(String, Vec<CompletionObject>)>,
    columns: Vec<CompletionColumn>,
    foreign_keys: Vec<CompletionForeignKey>,
}

impl CompletionMetadataProvider for MockProvider {
    fn load_user_objects(&self, database: &str) -> Vec<CompletionObject> {
        self.user_objects
            .iter()
            .find(|(name, _)| name == database)
            .map(|(_, objects)| objects.clone())
            .unwrap_or_default()
    }

    fn load_system_objects(&self, database: &str) -> Vec<CompletionObject> {
        self.system_objects
            .iter()
            .find(|(name, _)| name == database)
            .map(|(_, objects)| objects.clone())
            .unwrap_or_default()
    }

    fn load_columns(
        &self,
        _target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<CompletionColumn> {
        self.columns.clone()
    }

    fn load_foreign_keys(
        &self,
        _target: &MetadataTarget,
        _qualified_name: &str,
    ) -> Vec<CompletionForeignKey> {
        self.foreign_keys.clone()
    }
}

fn object(name: &str, kind: CompletionObjectKind, schema: Option<&str>) -> CompletionObject {
    CompletionObject {
        name: name.to_string(),
        kind,
        schema: schema.map(str::to_string),
        extended: false,
    }
}

fn env(database: &str, databases: &[&str], active_schema: Vec<CompletionObject>) -> CompletionEnvironment {
    CompletionEnvironment {
        database: database.to_string(),
        databases: databases.iter().map(|name| name.to_string()).collect(),
        active_schema,
        ..CompletionEnvironment::default()
    }
}

#[test]
fn provider_engine_matches_reference() {
    let provider = MockProvider {
        user_objects: vec![
            (
                "db1".into(),
                vec![
                    object("users", CompletionObjectKind::Table, None),
                    object("orders", CompletionObjectKind::View, None),
                ],
            ),
            (
                "app".into(),
                vec![object("app_table", CompletionObjectKind::Table, None)],
            ),
        ],
        system_objects: vec![(
            "app".into(),
            vec![
                object("sys.trace_xe_event_map", CompletionObjectKind::Table, Some("sys")),
                object("sys.databases", CompletionObjectKind::View, Some("sys")),
                object(
                    "sys.dm_exec_sql_text",
                    CompletionObjectKind::TableFunction,
                    Some("sys"),
                ),
            ],
        )],
        columns: vec![CompletionColumn {
            name: "name".into(),
            data_type: Some("nvarchar(50)".into()),
            primary_key: false,
        }],
        foreign_keys: vec![],
    };
    let sys_ctx = extract_completion_context("SELECT * FROM sys.", 18, Some(Dialect::MsSql));
    let sys_items = complete_with_provider(
        &provider,
        Dialect::MsSql,
        &sys_ctx,
        &env("app", &["app"], vec![]),
    );
    assert!(sys_items.iter().any(|item| item.label == "databases"));
    let trace = sys_items
        .iter()
        .position(|item| item.label == "trace_xe_event_map")
        .unwrap();
    let databases = sys_items
        .iter()
        .position(|item| item.label == "databases")
        .unwrap();
    assert!(trace < databases, "{:?}", sys_items.iter().map(|i| &i.label).collect::<Vec<_>>());
    let sql_ctx = extract_completion_context("SELECT * FROM sys.sql", 21, Some(Dialect::MsSql));
    let sql_items = complete_with_provider(
        &provider,
        Dialect::MsSql,
        &sql_ctx,
        &env("app", &["app"], vec![]),
    );
    assert!(sql_items.iter().any(|item| item.label == "dm_exec_sql_text"));

    let mssql_provider = MockProvider {
        user_objects: vec![(
            "app".into(),
            vec![
                object("users", CompletionObjectKind::Table, Some("dbo")),
                object("sales.orders", CompletionObjectKind::Table, Some("sales")),
                object("usp_refresh", CompletionObjectKind::Procedure, Some("dbo")),
            ],
        )],
        system_objects: vec![],
        columns: vec![CompletionColumn {
            name: "id".into(),
            data_type: Some("int".into()),
            primary_key: true,
        }],
        foreign_keys: vec![],
    };
    let from_ctx = extract_completion_context("SELECT * FROM ", 14, Some(Dialect::MsSql));
    let from_items = complete_with_provider(
        &mssql_provider,
        Dialect::MsSql,
        &from_ctx,
        &env("app", &["app"], vec![]),
    );
    assert!(from_items.iter().any(|item| item.label == "dbo.users"
        && item.insert_text.as_deref() == Some("[dbo].[users]")));
    assert!(from_items.iter().any(|item| item.label == "sales.orders"
        && item.insert_text.as_deref() == Some("[sales].[orders]")));
    let exec_ctx = extract_completion_context("EXEC ", 5, Some(Dialect::MsSql));
    let exec_items = complete_with_provider(
        &mssql_provider,
        Dialect::MsSql,
        &exec_ctx,
        &env("app", &["app"], vec![]),
    );
    assert!(exec_items.iter().any(|item| item.label == "dbo.usp_refresh"
        && item.insert_text.as_deref() == Some("[dbo].[usp_refresh]")));
    let schema_ctx = extract_completion_context("SELECT * FROM dbo.", 18, Some(Dialect::MsSql));
    let schema_items = complete_with_provider(
        &mssql_provider,
        Dialect::MsSql,
        &schema_ctx,
        &env("app", &["app"], vec![]),
    );
    assert!(schema_items.iter().any(|item| item.label == "users"));
    assert!(!schema_items.iter().any(|item| item.label == "dbo.users"));

    let mysql_ctx = extract_completion_context("SELECT * FROM db1.", 18, Some(Dialect::MySql));
    let mysql_items = complete_with_provider(
        &provider,
        Dialect::MySql,
        &mysql_ctx,
        &env("app", &["app", "db1"], vec![]),
    );
    assert!(mysql_items.iter().any(|item| item.label == "users"));

    let mysql_system_provider = MockProvider {
        user_objects: vec![(
            "app".into(),
            vec![object("app_table", CompletionObjectKind::Table, None)],
        )],
        system_objects: vec![(
            "information_schema".into(),
            vec![
                object("TABLES", CompletionObjectKind::View, None),
                object("COLUMNS", CompletionObjectKind::View, None),
            ],
        )],
        columns: vec![CompletionColumn {
            name: "TABLE_NAME".into(),
            data_type: Some("varchar(64)".into()),
            primary_key: false,
        }],
        foreign_keys: vec![],
    };
    let info_ctx = extract_completion_context(
        "SELECT * FROM information_schema.",
        33,
        Some(Dialect::MySql),
    );
    let info_items = complete_with_provider(
        &mysql_system_provider,
        Dialect::MySql,
        &info_ctx,
        &env("app", &["app", "information_schema"], vec![]),
    );
    assert!(info_items.iter().any(|item| item.label == "TABLES"));
}

fn engine_with_catalog(dialect: Dialect, catalog: Catalog) -> dbcraft_sql::CompletionEngine {
    let mut engine = dbcraft_sql::CompletionEngine::new(dialect);
    engine.set_catalog(catalog);
    engine
}

fn catalog_with_users() -> Catalog {
    Catalog {
        tables: vec![
            TableInfo {
                name: "users".into(),
                columns: vec![ColumnInfo::new("id", "INTEGER"), ColumnInfo::new("name", "TEXT")],
                ..TableInfo::default()
            },
            TableInfo {
                name: "orders".into(),
                columns: vec![ColumnInfo::new("id", "INTEGER"), ColumnInfo::new("total", "DECIMAL")],
                ..TableInfo::default()
            },
        ],
        ..Catalog::default()
    }
}

#[test]
fn engine_columns_qualifiers_and_wildcards() {
    let engine = engine_with_catalog(Dialect::Sqlite, catalog_with_users());
    let items = engine.complete("SELECT * FROM us", 16);
    assert!(items.iter().any(|item| item.label == "users"));
    let items = engine.complete("SELECT u. FROM users u", 9);
    assert!(items.iter().any(|item| item.label == "id"));
    assert!(items.iter().any(|item| item.label == "name"));
    let items = engine.complete("SELECT  FROM orders", 7);
    assert!(items.iter().any(|item| item.label == "total"));
    assert!(!items.iter().any(|item| item.label == "name"));
    let cte_sql = "WITH recent AS (SELECT id, name FROM users) SELECT recent. FROM recent";
    let cursor = cte_sql.find("recent. FROM").unwrap() + "recent.".len();
    let items = engine.complete(cte_sql, cursor);
    assert!(items.iter().any(|item| item.label == "id"));
    assert!(!items.iter().any(|item| item.label == "total"));

    let wildcard = engine.complete("SELECT * FROM users", 8);
    assert!(wildcard.iter().any(|item| item.label == "展开为 2 列"));
    assert!(wildcard.iter().any(|item| item.label == "id"));
    assert!(wildcard.iter().any(|item| item.label == "name"));
    assert_eq!(wildcard[0].label, "展开为 2 列");
}

#[test]
fn engine_cte_derived_temp_and_schema() {
    let engine = engine_with_catalog(Dialect::Sqlite, catalog_with_users());
    let sql = "WITH cte(a, b) AS (SELECT id, name FROM users) SELECT cte. FROM cte";
    let cursor = sql.find("cte. FROM").unwrap() + "cte.".len();
    let items = engine.complete(sql, cursor);
    assert!(items.iter().any(|item| item.label == "a"));
    assert!(items.iter().any(|item| item.label == "b"));
    assert!(!items.iter().any(|item| item.label == "id"));

    let sql = "SELECT x. FROM (SELECT id, name FROM users) AS x";
    let cursor = sql.find("x. FROM").unwrap() + "x.".len();
    let items = engine.complete(sql, cursor);
    assert!(items.iter().any(|item| item.label == "id"));
    assert!(items.iter().any(|item| item.label == "name"));

    let engine = engine_with_catalog(Dialect::MsSql, Catalog::default());
    let sql = "CREATE TABLE #tmp (id INT, name NVARCHAR(50), PRIMARY KEY (id));\nSELECT * FROM #tmp WHERE ";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "id"));
    assert!(items.iter().any(|item| item.label == "name"));
    let sql = "CREATE TABLE #tmp (id INT, name NVARCHAR(50));\nSELECT #tmp. FROM #tmp";
    let cursor = sql.find("#tmp.").unwrap() + "#tmp.".len();
    let items = engine.complete(sql, cursor);
    assert!(items.iter().any(|item| item.label == "id" && item.detail == "INT"));
    assert!(items
        .iter()
        .any(|item| item.label == "name" && item.detail == "NVARCHAR(50)"));
    let sql = "CREATE TABLE #tmp (id INT);\nSELECT * FROM ";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "#tmp"
        && item.detail == "临时表"
        && item.insert == "[#tmp]"));

    let engine = engine_with_catalog(Dialect::MsSql, Catalog::default());
    let sql = "DECLARE @t TABLE (id INT, total DECIMAL(10, 2));\nSELECT t. FROM @t t";
    let cursor = sql.find("t.").unwrap() + 2;
    let items = engine.complete(sql, cursor);
    assert!(items.iter().any(|item| item.label == "id" && item.detail == "INT"));
    assert!(items.iter().any(|item| item.label == "total" && item.detail == "DECIMAL(10, 2)"));
    let sql = "DECLARE @t AS TABLE (id INT);\nSELECT * FROM ";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "@t"
        && item.detail == "表变量"
        && item.insert == "@t"));

    let sql = "SELECT 1 AS a, 'x' AS b INTO #copy FROM users;\nSELECT #copy. FROM #copy";
    let cursor = sql.find("#copy.").unwrap() + "#copy.".len();
    let items = engine.complete(sql, cursor);
    assert!(items.iter().any(|item| item.label == "a"));
    assert!(items.iter().any(|item| item.label == "b"));

    let engine = engine_with_catalog(Dialect::MySql, Catalog::default());
    let sql = "CREATE TEMPORARY TABLE IF NOT EXISTS tmp (id INT, label VARCHAR(20), UNIQUE KEY uk_label (label));\nSELECT tmp. FROM tmp";
    let cursor = sql.find("tmp.").unwrap() + "tmp.".len();
    let items = engine.complete(sql, cursor);
    assert!(items.iter().any(|item| item.label == "id" && item.detail == "INT"));
    assert!(items.iter().any(|item| item.label == "label" && item.detail == "VARCHAR(20)"));
    assert!(!items.iter().any(|item| item.label == "UNIQUE"));
}

#[test]
fn engine_exec_quoted_and_system_completion() {
    let engine = engine_with_catalog(Dialect::MsSql, Catalog::default());
    let items = engine.complete("SELECT * FROM sys.", 18);
    assert!(items.iter().any(|item| item.label == "objects"));
    assert!(items.iter().any(|item| item.label == "tables"));
    let items = engine.complete("SELECT sys.objects.", 19);
    assert!(items.iter().any(|item| item.label == "object_id"));
    assert!(items.iter().any(|item| item.label == "name"));

    let engine = engine_with_catalog(Dialect::MsSql, Catalog::default());
    let items = engine.complete("DBCC ", 5);
    assert!(items.iter().any(|item| item.label == "CHECKDB"));
    assert!(items.iter().any(|item| item.label == "FREEPROCCACHE"));

    let mut engine = engine_with_catalog(
        Dialect::MsSql,
        Catalog {
            tables: vec![TableInfo {
                database: Some("fanr".into()),
                schema: Some("dbo".into()),
                name: "aaa_rename".into(),
                columns: vec![
                    ColumnInfo::new("id", "INT"),
                    ColumnInfo::new("title", "NVARCHAR(50)"),
                ],
                ..TableInfo::default()
            }],
            views: vec![TableInfo {
                database: Some("fanr".into()),
                schema: Some("dbo".into()),
                name: "v_users".into(),
                ..TableInfo::default()
            }],
            routines: vec![
                RoutineInfo {
                    database: Some("fanr".into()),
                    schema: Some("dbo".into()),
                    name: "sp_aaa".into(),
                    kind: RoutineKind::Procedure,
                    table_valued: false,
                },
                RoutineInfo {
                    database: Some("fanr".into()),
                    schema: Some("dbo".into()),
                    name: "fn_double".into(),
                    kind: RoutineKind::Function,
                    table_valued: false,
                },
            ],
            databases: vec!["fanr".into(), "sales".into()],
            active_database: Some("fanr".into()),
            active_schema: Some("dbo".into()),
            ..Catalog::default()
        },
    );
    let items = engine.complete("EXEC ", 5);
    assert!(items
        .iter()
        .any(|item| item.label == "dbo.sp_aaa" && item.kind == CompletionKind::Procedure));
    assert!(items.iter().any(|item| item.label.starts_with("sys.sp_")));
    assert!(items.iter().all(|item| item.kind == CompletionKind::Procedure));
    for sql in ["SELECT * FROM [fanr].[dbo].", "SELECT * FROM fanr.dbo."] {
        let items = engine.complete(sql, sql.len());
        assert!(items.iter().any(|item| item.label == "aaa_rename"), "{sql}");
        assert!(items.iter().any(|item| item.label == "v_users"), "{sql}");
        assert!(!items.iter().any(|item| item.label == "sp_aaa"), "{sql}");
        assert!(items
            .iter()
            .all(|item| !matches!(item.kind, CompletionKind::Keyword | CompletionKind::Function)));
    }
    let sql = "SELECT * FROM [fanr].[dbo].[aa";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "aaa_rename"));
    let sql = "EXEC [fanr].[dbo].";
    let items = engine.complete(sql, sql.len());
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "sp_aaa");
    let sql = "SELECT * FROM [fanr].";
    let items = engine.complete(sql, sql.len());
    assert!(items
        .iter()
        .any(|item| item.label == "dbo" && item.kind == CompletionKind::Schema));
    let sql = "SELECT * FROM [fanr].[dbo].[aaa_rename].";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "id" && item.detail == "INT"));
    assert!(items
        .iter()
        .any(|item| item.label == "title" && item.detail == "NVARCHAR(50)"));
    let _ = engine.catalog_mut();
}

#[test]
fn engine_usage_and_pinned_ranking() {
    let engine = engine_with_catalog(
        Dialect::Sqlite,
        Catalog {
            tables: vec![
                TableInfo {
                    name: "orders".into(),
                    ..TableInfo::default()
                },
                TableInfo {
                    name: "users".into(),
                    ..TableInfo::default()
                },
            ],
            ..Catalog::default()
        },
    );
    let alphabetical = engine.complete("SELECT * FROM ", 14);
    let position = |items: &[dbcraft_sql::Completion], label: &str| {
        items.iter().position(|item| item.label == label).unwrap()
    };
    assert!(position(&alphabetical, "orders") < position(&alphabetical, "users"));
    let mut usage = BTreeMap::new();
    usage.insert("users".to_string(), 12);
    let mut engine = engine_with_catalog(
        Dialect::Sqlite,
        Catalog {
            tables: vec![
                TableInfo {
                    name: "orders".into(),
                    ..TableInfo::default()
                },
                TableInfo {
                    name: "users".into(),
                    ..TableInfo::default()
                },
            ],
            ..Catalog::default()
        },
    );
    engine.set_usage(usage);
    let ranked = engine.complete("SELECT * FROM ", 14);
    assert!(position(&ranked, "users") < position(&ranked, "orders"));
    engine.set_pinned(vec!["orders".into()]);
    let pinned = engine.complete("SELECT * FROM ", 14);
    assert!(position(&pinned, "orders") < position(&pinned, "users"));
}

#[test]
fn engine_mysql_lower_case_table_names_and_fk_join() {
    let mut table_orders = TableInfo {
        database: Some("app".into()),
        name: "Orders".into(),
        columns: vec![ColumnInfo::new("id", "int")],
        foreign_keys: vec![ForeignKeyInfo {
            columns: vec!["user_id".into()],
            referenced_table: "Users".into(),
            referenced_columns: vec!["id".into()],
        }],
        ..TableInfo::default()
    };
    let _ = &mut table_orders;
    let catalog = Catalog {
        tables: vec![
            TableInfo {
                database: Some("app".into()),
                name: "Users".into(),
                columns: vec![
                    ColumnInfo::new("id", "int"),
                    ColumnInfo::new("user_id", "int"),
                ],
                ..TableInfo::default()
            },
            table_orders,
        ],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        lower_case_table_names: Some(1),
        ..Catalog::default()
    };
    let engine = engine_with_catalog(Dialect::MySql, catalog);
    let items = engine.complete("SELECT * FROM ", 14);
    assert!(items
        .iter()
        .any(|item| item.label == "Orders" && item.insert == "orders"));

    let fk_catalog = Catalog {
        tables: vec![
            TableInfo {
                database: Some("app".into()),
                name: "users".into(),
                columns: vec![ColumnInfo::new("id", "int")],
                ..TableInfo::default()
            },
            TableInfo {
                database: Some("app".into()),
                name: "orders".into(),
                columns: vec![ColumnInfo::new("user_id", "int")],
                foreign_keys: vec![ForeignKeyInfo {
                    columns: vec!["user_id".into()],
                    referenced_table: "users".into(),
                    referenced_columns: vec!["id".into()],
                }],
                ..TableInfo::default()
            },
        ],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        ..Catalog::default()
    };
    let engine = engine_with_catalog(Dialect::Sqlite, fk_catalog);
    let sql = "SELECT * FROM orders o JOIN users u ON ";
    let items = engine.complete(sql, sql.len());
    assert!(items
        .iter()
        .any(|item| item.label == "o.user_id = u.id" && item.kind == CompletionKind::Column));
    let sql = "SELECT * FROM orders o JOIN ";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "users u1 ON o.user_id = u1.id"));
    let sql = "SELECT * FROM orders o JOIN users u ON o.user_id = u.id WHERE ";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "o"));
}

#[test]
fn engine_table_alias_insert_columns_and_wildcard_expansion() {
    use dbcraft_sql::{CompletionConfig, CompletionEngine};
    let catalog = Catalog {
        tables: vec![
            TableInfo {
                name: "users".into(),
                columns: vec![
                    ColumnInfo::new("id", "INTEGER"),
                    ColumnInfo::new("name", "TEXT"),
                ],
                ..TableInfo::default()
            },
            TableInfo {
                name: "orders".into(),
                columns: vec![
                    ColumnInfo::new("id", "INTEGER"),
                    ColumnInfo::new("user_id", "INTEGER"),
                ],
                ..TableInfo::default()
            },
        ],
        ..Catalog::default()
    };
    let mut engine = CompletionEngine::new(Dialect::Sqlite);
    engine.set_catalog(catalog);

    let items = engine.complete_with_config(
        "SELECT * FROM ",
        14,
        CompletionConfig {
        table_alias: true,
        ..Default::default()
    },
    );
    let users = items.iter().find(|item| item.label == "users").unwrap();
    assert_eq!(users.insert, "users AS u1");
    let orders = items.iter().find(|item| item.label == "orders").unwrap();
    assert_eq!(orders.insert, "orders AS o1");

    let items = engine.complete("INSERT INTO users (", 20);
    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["id", "name"]);

    let sql = "SELECT * FROM users, orders";
    let items = engine.complete(sql, 8);
    assert!(items.iter().any(|item| item.label == "展开为 3 列"));
    assert!(items.iter().any(|item| item.label == "name"));
    let expand = items.iter().find(|item| item.label == "展开为 3 列").unwrap();
    assert_eq!(expand.insert, "id, name, user_id");
}

#[test]
fn engine_lists_mssql_dmvs_dmfs_and_system_procedures() {
    let engine = engine_with_catalog(Dialect::MsSql, Catalog::default());

    let items = engine.complete("SELECT * FROM sys.", 18);
    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert!(labels.contains(&"dm_exec_requests"), "{labels:?}");
    assert!(labels.contains(&"dm_exec_sessions"));
    assert!(labels.contains(&"dm_os_wait_stats"));
    assert!(labels.contains(&"dm_tran_locks"));
    assert!(labels.contains(&"dm_exec_sql_text"));
    assert!(labels.contains(&"dm_db_index_physical_stats"));
    assert!(labels.contains(&"dm_io_virtual_file_stats"));
    assert!(labels.contains(&"objects"));
    assert!(!labels.contains(&"sys.sp_who"));

    let sql = "SELECT * FROM sys.dm_exec_";
    let items = engine.complete(sql, sql.len());
    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert!(labels.contains(&"dm_exec_requests"), "{labels:?}");
    assert!(labels.contains(&"dm_exec_sql_text"));
    assert!(labels.contains(&"dm_exec_query_stats"));

    let items = engine.complete("EXEC sys.", 9);
    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert!(labels.contains(&"sp_who"), "{labels:?}");
    assert!(labels.contains(&"sp_help"));
    assert!(labels.contains(&"sp_executesql"));
    assert!(labels.contains(&"sp_configure"));

    let items = engine.complete("EXEC sp_w", 9);
    assert!(items.iter().any(|item| item.label == "sys.sp_who"));
    assert!(items.iter().all(|item| item.kind == CompletionKind::Procedure));

    let items = engine.complete("SELECT sys.dm_exec_requests.", 29);
    assert!(items.iter().any(|item| item.label == "session_id"));
    assert!(items.iter().any(|item| item.label == "blocking_session_id"));
}

#[test]
fn snippet_template_expands_selection_fields_and_cursor() {
    use dbcraft_sql::expand_snippet_template;
    let expanded = expand_snippet_template("SELECT $CURSOR$ FROM users", "");
    assert_eq!(expanded.text, "SELECT  FROM users");
    assert_eq!(expanded.cursor, Some(7));

    let expanded = expand_snippet_template("SELECT $SELECTEDTEXT$ FROM t", "id, name");
    assert_eq!(expanded.text, "SELECT id, name FROM t");

    let expanded = expand_snippet_template(
        "SELECT $table_name$ FROM $SELECTIONSTART$users$SELECTIONEND$",
        "",
    );
    assert_eq!(expanded.text, "SELECT table_name FROM users");
    assert_eq!(expanded.fields.len(), 2);
    assert_eq!(&expanded.text[expanded.fields[0].0..expanded.fields[0].1], "table_name");
    assert_eq!(&expanded.text[expanded.fields[1].0..expanded.fields[1].1], "users");

    let expanded = expand_snippet_template("SELECT * FROM ${1:users} WHERE ${2:id} = $CURSOR$", "");
    assert_eq!(expanded.text, "SELECT * FROM users WHERE id = ");
    assert_eq!(expanded.fields.len(), 2);
    assert_eq!(expanded.cursor, Some(expanded.text.len()));

    let legacy = expand_snippet_template("SELECT {{cursor}} FROM {{cursor}}", "");
    assert_eq!(legacy.text, "SELECT  FROM ");
    assert_eq!(legacy.fields, vec![(7, 7), (13, 13)]);
}

#[test]
fn engine_lists_mysql_information_schema_system_objects() {
    let engine = engine_with_catalog(Dialect::MySql, Catalog::default());
    let sql = "SELECT * FROM information_schema.";
    let items = engine.complete(sql, sql.len());
    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert!(labels.contains(&"TABLES"), "{labels:?}");
    assert!(labels.contains(&"COLUMNS"));
    assert!(labels.contains(&"SCHEMATA"));

    let sql = "SELECT information_schema.TABLES.";
    let items = engine.complete(sql, sql.len());
    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert!(labels.contains(&"TABLE_NAME"), "{labels:?}");
    assert!(labels.contains(&"TABLE_ROWS"));
}

#[test]
fn mysql_static_system_objects_respect_their_own_schema() {
    let mut catalog = Catalog::default();
    catalog.system_objects = vec![
        SystemObjectInfo {
            database: Some("mysql".into()),
            schema: Some("mysql".into()),
            name: "user".into(),
            kind: CompletionObjectKind::Table,
            extended: false,
            columns: vec![],
        },
        SystemObjectInfo {
            database: Some("information_schema".into()),
            schema: Some("information_schema".into()),
            name: "EVENTS".into(),
            kind: CompletionObjectKind::View,
            extended: false,
            columns: vec![],
        },
    ];
    let engine = engine_with_catalog(Dialect::MySql, catalog);
    let labels_for = |sql: &str| -> Vec<String> {
        engine
            .complete(sql, sql.len())
            .into_iter()
            .map(|item| item.label)
            .collect()
    };

    let mysql = labels_for("SELECT * FROM mysql.");
    assert!(mysql.iter().any(|label| label == "user"), "{mysql:?}");
    assert!(!mysql.iter().any(|label| label == "EVENTS"), "{mysql:?}");
    assert!(!mysql.iter().any(|label| label == "TABLES"), "{mysql:?}");
    assert!(!mysql.iter().any(|label| label == "innodb_lock_waits"), "{mysql:?}");

    let information_schema = labels_for("SELECT * FROM information_schema.");
    assert!(information_schema.iter().any(|label| label == "EVENTS"));
    assert!(information_schema.iter().any(|label| label == "TABLES"));
    assert!(!information_schema
        .iter()
        .any(|label| label == "innodb_lock_waits"));

    let sys = labels_for("SELECT * FROM sys.");
    assert!(sys.iter().any(|label| label == "innodb_lock_waits"));
    assert!(!sys.iter().any(|label| label == "EVENTS"));
    assert!(!sys.iter().any(|label| label == "TABLES"));

    let performance_schema = labels_for("SELECT * FROM performance_schema.");
    assert!(!performance_schema.iter().any(|label| label == "EVENTS"));
    assert!(!performance_schema.iter().any(|label| label == "TABLES"));

    // Static information_schema columns must not leak into mysql tables with
    // the same name.
    assert!(engine
        .complete("SELECT mysql.TABLES.", "SELECT mysql.TABLES.".len())
        .is_empty());
    assert!(engine
        .complete(
            "SELECT information_schema.TABLES.",
            "SELECT information_schema.TABLES.".len(),
        )
        .iter()
        .any(|item| item.label == "TABLE_NAME"));
}

#[test]
fn from_only_offers_relations_and_never_procedures_or_scalar_functions() {
    use dbcraft_sql::CompletionEngine;

    let mut engine = CompletionEngine::new(Dialect::MsSql);
    engine.set_catalog(Catalog {
        tables: vec![TableInfo {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
            ..TableInfo::default()
        }],
        views: vec![TableInfo {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "v_users".into(),
            ..TableInfo::default()
        }],
        routines: vec![
            RoutineInfo {
                database: Some("app".into()),
                schema: Some("dbo".into()),
                name: "sp_refresh".into(),
                kind: RoutineKind::Procedure,
                table_valued: false,
            },
            RoutineInfo {
                database: Some("app".into()),
                schema: Some("dbo".into()),
                name: "fn_double".into(),
                kind: RoutineKind::Function,
                table_valued: false,
            },
            RoutineInfo {
                database: Some("app".into()),
                schema: Some("dbo".into()),
                name: "tvf_users".into(),
                kind: RoutineKind::Function,
                table_valued: true,
            },
        ],
        system_objects: vec![
            SystemObjectInfo {
                database: Some("app".into()),
                schema: Some("sys".into()),
                name: "dm_exec_requests".into(),
                kind: CompletionObjectKind::View,
                extended: false,
                columns: vec![],
            },
            SystemObjectInfo {
                database: Some("app".into()),
                schema: Some("sys".into()),
                name: "dm_exec_sql_text".into(),
                kind: CompletionObjectKind::TableFunction,
                extended: false,
                columns: vec![],
            },
            SystemObjectInfo {
                database: Some("app".into()),
                schema: Some("sys".into()),
                name: "sp_who".into(),
                kind: CompletionObjectKind::Procedure,
                extended: false,
                columns: vec![],
            },
        ],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        active_schema: Some("dbo".into()),
        ..Catalog::default()
    });

    for sql in [
        "SELECT * FROM ",
        "SELECT * FROM d",
        "SELECT * FROM dbo.",
        "SELECT * FROM dbo.sp",
        "SELECT * FROM sys.",
        "SELECT * FROM sys.dm_exec_",
        "SELECT * FROM users JOIN ",
        "SELECT sys.",
    ] {
        let items = engine.complete(sql, sql.len());
        assert!(
            items.iter().all(|item| item.kind != CompletionKind::Procedure
                && item.kind != CompletionKind::Function),
            "{sql}: {:?}",
            items
                .iter()
                .map(|item| (&item.label, item.kind, &item.detail))
                .collect::<Vec<_>>()
        );
    }

    let from_items = engine.complete("SELECT * FROM ", 14);
    assert!(from_items.iter().any(|item| item.label == "dbo.users"));
    assert!(from_items.iter().any(|item| item.label == "dbo.v_users"));
    assert!(from_items
        .iter()
        .any(|item| item.label == "dbo.tvf_users" && item.detail == "表值函数"));
    assert!(!from_items.iter().any(|item| item.label == "dbo.sp_refresh"));
    assert!(!from_items.iter().any(|item| item.label == "dbo.fn_double"));

    let sys_items = engine.complete("SELECT * FROM sys.", 18);
    assert!(sys_items.iter().any(|item| item.label == "dm_exec_requests"));
    assert!(sys_items
        .iter()
        .any(|item| item.label == "dm_exec_sql_text" && item.detail == "表值函数"));
    assert!(!sys_items.iter().any(|item| item.label == "sp_who"));

    let exec_items = engine.complete("EXEC ", 5);
    assert!(exec_items.iter().all(|item| item.kind == CompletionKind::Procedure));
    assert!(exec_items.iter().any(|item| item.label == "dbo.sp_refresh"));

    let mut mysql = CompletionEngine::new(Dialect::MySql);
    mysql.set_catalog(Catalog {
        tables: vec![TableInfo {
            database: Some("app".into()),
            schema: Some("app".into()),
            name: "users".into(),
            ..TableInfo::default()
        }],
        routines: vec![
            RoutineInfo {
                database: Some("app".into()),
                schema: Some("app".into()),
                name: "sp_refresh".into(),
                kind: RoutineKind::Procedure,
                table_valued: false,
            },
            RoutineInfo {
                database: Some("app".into()),
                schema: Some("app".into()),
                name: "fn_double".into(),
                kind: RoutineKind::Function,
                table_valued: false,
            },
        ],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        ..Catalog::default()
    });
    for sql in ["SELECT * FROM ", "SELECT * FROM app."] {
        let items = mysql.complete(sql, sql.len());
        assert!(
            items.iter().all(|item| item.kind != CompletionKind::Procedure
                && item.kind != CompletionKind::Function),
            "{sql}: {:?}",
            items
                .iter()
                .map(|item| (&item.label, item.kind))
                .collect::<Vec<_>>()
        );
    }
    // In an expression context a schema-qualified scalar function is valid,
    // but a stored procedure is never offered.
    let expression_items = mysql.complete("SELECT app.", 11);
    assert!(expression_items
        .iter()
        .all(|item| item.kind != CompletionKind::Procedure));
}

#[test]
fn relation_keyword_prefixes_never_switch_to_exec_clause() {
    use dbcraft_sql::CompletionEngine;

    let mut engine = CompletionEngine::new(Dialect::MsSql);
    engine.set_catalog(Catalog {
        tables: vec![TableInfo {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "exec_log".into(),
            ..TableInfo::default()
        }],
        routines: vec![RoutineInfo {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "sp_exec_audit".into(),
            kind: RoutineKind::Procedure,
            table_valued: false,
        }],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        active_schema: Some("dbo".into()),
        ..Catalog::default()
    });

    for sql in ["SELECT * FROM exec", "SELECT * FROM exec ", "SELECT * FROM ex"] {
        let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
        assert_eq!(context.clause, "from", "{sql}");
        let items = engine.complete(sql, sql.len());
        assert!(
            items.iter().all(|item| item.kind != CompletionKind::Procedure),
            "{sql}: {:?}",
            items.iter().map(|item| (&item.label, item.kind)).collect::<Vec<_>>()
        );
    }
    let items = engine.complete("SELECT * FROM exec", 19);
    assert!(items.iter().any(|item| item.label == "dbo.exec_log"));
    let items = engine.complete("SELECT * FROM ex", 17);
    assert!(items.iter().any(|item| item.label == "dbo.exec_log"));
    let items = engine.complete("EXEC exec", 9);
    assert!(items.iter().all(|item| item.kind == CompletionKind::Procedure));
}


#[test]
fn statement_keywords_trigger_and_suggest_following_keywords() {
    for keyword in [
        "CREATE", "ALTER", "DROP", "INSERT", "DELETE", "BEGIN", "COMMIT", "ROLLBACK", "UNION",
    ] {
        let sql = format!("{keyword} ");
        for dialect in [
            Dialect::Sqlite,
            Dialect::MySql,
            Dialect::MariaDb,
            Dialect::MsSql,
        ] {
            assert!(
                dbcraft_sql::should_auto_trigger_completion_for(&sql, Some(dialect)),
                "{dialect:?} {keyword}"
            );
            assert!(
                should_open_completion_on_input(
                    &sql,
                    sql.len(),
                    true,
                    None,
                    Some(dialect),
                ),
                "{dialect:?} {keyword}"
            );
        }
    }

    let sqlite = dbcraft_sql::CompletionEngine::new(Dialect::Sqlite);
    assert_eq!(
        sqlite
            .complete("create", 6)
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        vec!["CREATE"]
    );
    let items = sqlite.complete("CREATE ", 7);
    assert!(items.iter().all(|item| item.kind == CompletionKind::Keyword));
    for expected in ["TABLE", "VIEW", "INDEX", "TRIGGER", "TEMPORARY", "VIRTUAL"] {
        assert!(
            items.iter().any(|item| item.label == expected),
            "sqlite missing {expected}: {:?}",
            items.iter().take(20).map(|item| &item.label).collect::<Vec<_>>()
        );
    }
    for absent in ["PROCEDURE", "FUNCTION", "CALL", "SCHEMA", "TRUNCATE", "SHOW"] {
        assert!(
            items.iter().all(|item| item.label != absent),
            "sqlite should not offer {absent}"
        );
    }
    for (sql, expected) in [
        ("ALTER ", "TABLE"),
        ("DROP ", "TABLE"),
        ("INSERT ", "INTO"),
        ("DELETE ", "FROM"),
        ("REPLACE ", "INTO"),
        ("EXPLAIN ", "QUERY"),
    ] {
        let items = sqlite.complete(sql, sql.len());
        assert!(
            items.iter().all(|item| item.kind == CompletionKind::Keyword),
            "{sql}: {:?}",
            items.iter().map(|item| (&item.label, item.kind)).collect::<Vec<_>>()
        );
        assert!(
            items.iter().any(|item| item.label == expected),
            "{sql}: {:?}",
            items.iter().take(20).map(|item| &item.label).collect::<Vec<_>>()
        );
    }

    let mssql = dbcraft_sql::CompletionEngine::new(Dialect::MsSql);
    let items = mssql.complete("CREATE ", 7);
    assert!(items.iter().all(|item| item.kind == CompletionKind::Keyword));
    for expected in [
        "TABLE", "VIEW", "INDEX", "PROCEDURE", "FUNCTION", "TRIGGER", "DATABASE", "SCHEMA",
    ] {
        assert!(
            items.iter().any(|item| item.label == expected),
            "mssql missing {expected}: {:?}",
            items.iter().take(20).map(|item| &item.label).collect::<Vec<_>>()
        );
    }
    assert!(items.iter().all(|item| item.label != "CALL"));
    for (sql, expected) in [
        ("ALTER ", "TABLE"),
        ("DROP ", "TABLE"),
        ("INSERT ", "INTO"),
        ("DELETE ", "FROM"),
        ("TRUNCATE ", "TABLE"),
        ("GRANT ", "SELECT"),
        ("REVOKE ", "SELECT"),
    ] {
        let items = mssql.complete(sql, sql.len());
        assert!(
            items.iter().all(|item| item.kind == CompletionKind::Keyword),
            "mssql {sql}: {:?}",
            items.iter().map(|item| (&item.label, item.kind)).collect::<Vec<_>>()
        );
        assert!(
            items.iter().any(|item| item.label == expected),
            "mssql {sql}: {:?}",
            items.iter().take(20).map(|item| &item.label).collect::<Vec<_>>()
        );
    }

    let mut mysql = dbcraft_sql::CompletionEngine::new(Dialect::MySql);
    mysql.set_catalog(Catalog {
        routines: vec![RoutineInfo {
            database: Some("app".into()),
            schema: None,
            name: "sp_refresh".into(),
            kind: RoutineKind::Procedure,
            table_valued: false,
        }],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        ..Catalog::default()
    });
    let items = mysql.complete("CALL ", 5);
    assert!(
        items.iter().any(|item| item.label == "sp_refresh"),
        "mysql CALL procedures: {:?}",
        items.into_iter().map(|item| (item.label, item.kind)).collect::<Vec<_>>()
    );
    for (sql, expected) in [
        ("CREATE ", "PROCEDURE"),
        ("CREATE ", "DATABASE"),
        ("REPLACE ", "INTO"),
        ("TRUNCATE ", "TABLE"),
        ("GRANT ", "SELECT"),
        ("SHOW ", "TABLES"),
    ] {
        let items = mysql.complete(sql, sql.len());
        assert!(
            items.iter().any(|item| item.label == expected),
            "mysql {sql}: {:?}",
            items.iter().take(20).map(|item| &item.label).collect::<Vec<_>>()
        );
    }
}

#[test]
fn keyword_completions_are_dialect_specific() {
    let mssql = keyword_completions(Some(Dialect::MsSql), Some("16.0"));
    for expected in ["TOP", "DBCC", "WAITFOR", "APPLY", "EXEC", "EXECUTE", "MERGE", "PIVOT"] {
        assert!(mssql.contains(&expected.to_string()), "mssql missing {expected}");
    }
    for expected in ["TRUNCATE", "GRANT", "REVOKE", "USE", "MERGE"] {
        assert!(mssql.contains(&expected.to_string()), "mssql missing {expected}");
    }
    for absent in [
        "CALL", "LIMIT", "AUTO_INCREMENT", "PRAGMA", "SHOW", "REPLACE", "EXPLAIN",
    ] {
        assert!(!mssql.contains(&absent.to_string()), "mssql must not offer {absent}");
    }

    let mysql = keyword_completions(Some(Dialect::MySql), Some("8.0.44"));
    for expected in ["CALL", "SHOW", "LIMIT", "AUTO_INCREMENT", "REPLACE", "IGNORE"] {
        assert!(mysql.contains(&expected.to_string()), "mysql missing {expected}");
    }
    for absent in ["TOP", "DBCC", "EXEC", "PRAGMA", "PIVOT", "APPLY"] {
        assert!(!mysql.contains(&absent.to_string()), "mysql must not offer {absent}");
    }

    let sqlite = keyword_completions(Some(Dialect::Sqlite), Some("3.45"));
    for expected in [
        "PRAGMA", "ATTACH", "DETACH", "VACUUM", "WINDOW", "NULLS", "GENERATED", "ALWAYS",
        "STORED", "FILTER",
    ] {
        assert!(sqlite.contains(&expected.to_string()), "sqlite missing {expected}");
    }
    for absent in ["CALL", "PROCEDURE", "FUNCTION", "SHOW", "TRUNCATE", "TOP", "SCHEMA"] {
        assert!(!sqlite.contains(&absent.to_string()), "sqlite must not offer {absent}");
    }

    assert!(!dbcraft_sql::should_auto_trigger_completion_for("CALL ", Some(Dialect::MsSql)));
    assert!(dbcraft_sql::should_auto_trigger_completion_for("CALL ", Some(Dialect::MySql)));
    assert!(!dbcraft_sql::should_auto_trigger_completion_for("CALL ", Some(Dialect::Sqlite)));
    assert!(dbcraft_sql::should_auto_trigger_completion_for("SHOW ", Some(Dialect::MySql)));
    assert!(!dbcraft_sql::should_auto_trigger_completion_for("SHOW ", Some(Dialect::MsSql)));
}

#[test]
fn ddl_phases_do_not_spam_keywords() {
    let catalog = Catalog {
        tables: vec![TableInfo {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
            columns: vec![ColumnInfo::new("id", "INT")],
            ..TableInfo::default()
        }],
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
    };
    for dialect in [Dialect::MsSql, Dialect::MySql, Dialect::Sqlite] {
        let mut engine = dbcraft_sql::CompletionEngine::new(dialect);
        engine.set_catalog(catalog.clone());
        for sql in ["CREATE INDEX ", "CREATE TABLE ", "CREATE TRIGGER ", "CREATE PROCEDURE "] {
            let context = extract_completion_context(sql, sql.len(), Some(dialect));
            let items = engine.complete(sql, sql.len());
            assert!(items.is_empty(), "{dialect:?} {sql:?} -> {:?}", items.iter().map(|item| &item.label).collect::<Vec<_>>());
            if dialect == Dialect::Sqlite {
                // SQLite has no CREATE PROCEDURE keyword, but when explicitly triggered it still must not dump keywords.
                assert!(!context.clause.is_empty(), "{sql}");
            }
        }
        let sql = "CREATE INDEX idx ";
        let items = engine.complete(sql, sql.len());
        let expected_index_tail = if matches!(dialect, Dialect::MySql | Dialect::MariaDb) {
            vec!["USING", "ON"]
        } else {
            vec!["ON"]
        };
        assert_eq!(
            items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
            expected_index_tail,
            "{dialect:?}"
        );
        let sql = "CREATE INDEX idx ON ";
        let items = engine.complete(sql, sql.len());
        assert!(
            items.iter().any(|item| item.label.ends_with("users")),
            "{dialect:?}: {:?}",
            items.iter().map(|item| &item.label).collect::<Vec<_>>()
        );
        let sql = "CREATE VIEW v AS ";
        let items = engine.complete(sql, sql.len());
        let expected_view_start = if matches!(dialect, Dialect::MySql | Dialect::MariaDb) {
            vec!["SELECT", "WITH", "TABLE", "VALUES"]
        } else {
            vec!["SELECT", "WITH"]
        };
        assert_eq!(
            items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
            expected_view_start,
            "{dialect:?}"
        );
        let sql = "ALTER TABLE ";
        let items = engine.complete(sql, sql.len());
        assert!(
            items.iter().all(|item| item.label.ends_with("users") || item.kind == CompletionKind::Schema || item.kind == CompletionKind::Database),
            "{dialect:?}: {:?}",
            items.iter().map(|item| (&item.label, item.kind)).collect::<Vec<_>>()
        );
        let sql = "ALTER TABLE users ";
        let items = engine.complete(sql, sql.len());
        assert!(
            items.iter().all(|item| item.kind == CompletionKind::Keyword) && items.iter().all(|item| !item.label.is_empty()),
            "{dialect:?}"
        );
        // MySQL ALTER TABLE exposes the full PRD table_options set in addition
        // to structural actions; keep the list bounded while covering both.
        let action_limit = if matches!(dialect, Dialect::MySql | Dialect::MariaDb) {
            60
        } else {
            40
        };
        assert!(items.len() <= action_limit, "{dialect:?} action list too long: {}", items.len());
        assert!(items.iter().any(|item| item.label == "ADD"));
        assert!(items.iter().all(|item| item.label != "SELECT"));
        let mysql_family = matches!(dialect, Dialect::MySql | Dialect::MariaDb);
        let sql = "DROP TABLE ";
        let items = engine.complete(sql, sql.len());
        if mysql_family {
            assert!(items.iter().any(|item| item.label.ends_with("users")), "{dialect:?}");
        } else {
            assert!(items.iter().all(|item| item.label.ends_with("users")), "{dialect:?}");
        }
        let sql = "DROP VIEW ";
        let items = engine.complete(sql, sql.len());
        if mysql_family {
            assert!(items.iter().any(|item| item.label.ends_with("v_users")), "{dialect:?}");
        } else {
            assert!(items.iter().all(|item| item.label.ends_with("v_users")), "{dialect:?}");
        }
        let sql = "DROP PROCEDURE ";
        let items = engine.complete(sql, sql.len());
        if mysql_family {
            assert!(items.iter().any(|item| item.label.ends_with("sp_test")), "{dialect:?}");
        } else {
            assert!(items.iter().all(|item| item.label.ends_with("sp_test")), "{dialect:?}");
        }
    }
}

#[test]
fn mssql_table_and_query_hints_have_details() {
    let mut engine = dbcraft_sql::CompletionEngine::new(Dialect::MsSql);
    engine.set_catalog(Catalog {
        tables: vec![TableInfo {
            database: Some("app".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
            columns: vec![ColumnInfo::new("id", "INT")],
            ..TableInfo::default()
        }],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        active_schema: Some("dbo".into()),
        ..Catalog::default()
    });

    for sql in vec![
        "SELECT * FROM users WITH (",
        "SELECT * FROM users WITH (NOL",
        "SELECT * FROM users WITH (NOLOCK, ",
    ] {
        let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
        assert_eq!(context.clause, "table-hint", "{sql}");
        assert!(should_open_completion_on_input(sql, sql.len(), true, Some(&context), Some(Dialect::MsSql)), "{sql}");
        let items = engine.complete(sql, sql.len());
        assert!(items.iter().any(|item| item.label == "NOLOCK"), "{sql}");
        assert!(items.iter().all(|item| item.detail != "关键字"), "{sql}");
    }
    let sql = "SELECT * FROM users WITH (";
    let items = engine.complete(sql, sql.len());
    assert_eq!(items.first().map(|item| item.label.as_str()), Some("NOLOCK"));
    assert!(items.iter().any(|item| item.label == "INDEX"));

    for sql in vec![
        "SELECT * FROM users OPTION (",
        "SELECT * FROM users OPTION (RECOMPILE, ",
    ] {
        let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
        assert_eq!(context.clause, "query-hint", "{sql}");
        assert!(should_open_completion_on_input(sql, sql.len(), true, Some(&context), Some(Dialect::MsSql)), "{sql}");
        let items = engine.complete(sql, sql.len());
        assert!(items.iter().any(|item| item.label == "RECOMPILE"), "{sql}");
        assert!(items.iter().any(|item| item.label == "MAXDOP"), "{sql}");
        assert!(items.iter().any(|item| item.label == "USE HINT"), "{sql}");
        assert!(items.iter().all(|item| item.detail != "关键字"), "{sql}");
    }
    let sql = "SELECT * FROM users OPTION (";
    let items = engine.complete(sql, sql.len());
    assert_eq!(items.first().map(|item| item.label.as_str()), Some("RECOMPILE"));
    let sql = "SELECT * FROM users OPTION (MAXDOP ";
    assert!(engine.complete(sql, sql.len()).is_empty());
    let sql = "SELECT * FROM users OPTION (PARAMETERIZATION ";
    let items = engine.complete(sql, sql.len());
    assert_eq!(
        items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
        vec!["SIMPLE", "FORCED"]
    );

    // `WITH` after a relation but before `(` must not suggest tables; it only
    // offers the opening parenthesis; `OPTION ` waits for `(`.
    let sql = "SELECT * FROM users WITH ";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert_eq!(context.clause, "table-hint-paren");
    let items = engine.complete(sql, sql.len());
    assert_eq!(
        items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
        vec!["("]
    );
    let sql = "SELECT * FROM users OPTION ";
    let context = extract_completion_context(sql, sql.len(), Some(Dialect::MsSql));
    assert_eq!(context.clause, "option");
    assert!(engine.complete(sql, sql.len()).is_empty());
    let mssql_keywords = keyword_completions(Some(Dialect::MsSql), Some("16.0"));
    assert!(!mssql_keywords.contains(&"NOWAIT".to_string()));
    assert!(mssql_keywords.contains(&"AFTER".to_string()));
    assert!(mssql_keywords.contains(&"INCLUDE".to_string()));
    assert!(mssql_keywords.contains(&"MAXDOP".to_string()));
}

#[test]
fn mysql_trigger_ddl_phases_follow_mysql_syntax() {
    let mut engine = dbcraft_sql::CompletionEngine::new(Dialect::MySql);
    engine.set_catalog(Catalog {
        tables: vec![TableInfo {
            database: Some("app".into()),
            schema: None,
            name: "users".into(),
            ..TableInfo::default()
        }],
        databases: vec!["app".into()],
        active_database: Some("app".into()),
        ..Catalog::default()
    });
    let sql = "CREATE TRIGGER tr ";
    let items = engine.complete(sql, sql.len());
    assert_eq!(
        items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
        vec!["BEFORE", "AFTER"]
    );
    let sql = "CREATE TRIGGER tr BEFORE ";
    let items = engine.complete(sql, sql.len());
    assert_eq!(
        items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
        vec!["INSERT", "UPDATE", "DELETE"]
    );
    let sql = "CREATE TRIGGER tr BEFORE INSERT ";
    let items = engine.complete(sql, sql.len());
    assert_eq!(
        items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
        vec!["ON"]
    );
    let sql = "CREATE TRIGGER tr BEFORE INSERT ON ";
    let items = engine.complete(sql, sql.len());
    assert!(items.iter().any(|item| item.label == "users"));
}
