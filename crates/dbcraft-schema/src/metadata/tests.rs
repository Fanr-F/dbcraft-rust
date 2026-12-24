use std::time::Duration;

use dbcraft_core::{DbError, QueryResult};

use super::*;

struct FakeMysql;

impl Session for FakeMysql {
    fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
        let rows = if sql.starts_with("SELECT DATABASE()") {
            vec![vec![DbValue::Text("dbcraft_test".into())]]
        } else if sql.starts_with("SELECT SCHEMA_NAME") {
            vec![
                vec![DbValue::Text("analytics".into())],
                vec![DbValue::Text("dbcraft_test".into())],
            ]
        } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE") {
            vec![
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("active_users".into()),
                    DbValue::Text("VIEW".into()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("orders".into()),
                    DbValue::Text("BASE TABLE".into()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("BASE TABLE".into()),
                ],
            ]
        } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME") {
            vec![
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("active_users".into()),
                    DbValue::Text("id".into()),
                    DbValue::Text("bigint".into()),
                    DbValue::Text("YES".into()),
                    DbValue::Text(String::new()),
                    DbValue::Text("0".into()),
                    DbValue::Text(String::new()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("orders".into()),
                    DbValue::Text("id".into()),
                    DbValue::Text("bigint".into()),
                    DbValue::Text("NO".into()),
                    DbValue::Text("PRI".into()),
                    DbValue::Null,
                    DbValue::Text("auto_increment".into()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("orders".into()),
                    DbValue::Text("user_id".into()),
                    DbValue::Text("bigint".into()),
                    DbValue::Text("NO".into()),
                    DbValue::Text("MUL".into()),
                    DbValue::Null,
                    DbValue::Text(String::new()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("id".into()),
                    DbValue::Text("bigint unsigned".into()),
                    DbValue::Text("NO".into()),
                    DbValue::Text("PRI".into()),
                    DbValue::Null,
                    DbValue::Text("auto_increment".into()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("name".into()),
                    DbValue::Text("varchar(100)".into()),
                    DbValue::Text("NO".into()),
                    DbValue::Text(String::new()),
                    DbValue::Null,
                    DbValue::Text(String::new()),
                ],
            ]
        } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, INDEX_NAME") {
            vec![
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("orders".into()),
                    DbValue::Text("idx_user".into()),
                    DbValue::Integer(1),
                    DbValue::Text("user_id".into()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("PRIMARY".into()),
                    DbValue::Integer(0),
                    DbValue::Text("id".into()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("idx_name".into()),
                    DbValue::Integer(1),
                    DbValue::Text("name".into()),
                ],
            ]
        } else if sql.starts_with("SELECT k.TABLE_SCHEMA") {
            vec![vec![
                DbValue::Text("dbcraft_test".into()),
                DbValue::Text("orders".into()),
                DbValue::Text("fk_user".into()),
                DbValue::Text("user_id".into()),
                DbValue::Text("users".into()),
                DbValue::Text("id".into()),
                DbValue::Text("CASCADE".into()),
                DbValue::Text("RESTRICT".into()),
            ]]
        } else if sql.starts_with("SELECT tc.TABLE_SCHEMA") {
            vec![vec![
                DbValue::Text("dbcraft_test".into()),
                DbValue::Text("users".into()),
                DbValue::Text("chk_users_name".into()),
                DbValue::Text("(`name` <> '')".into()),
            ]]
        } else if sql.starts_with("SELECT TRIGGER_SCHEMA") {
            vec![vec![
                DbValue::Text("dbcraft_test".into()),
                DbValue::Text("orders".into()),
                DbValue::Text("trg_orders_ai".into()),
                DbValue::Text("AFTER".into()),
                DbValue::Text("INSERT".into()),
            ]]
        } else if sql.starts_with("SELECT ROUTINE_SCHEMA") {
            vec![
                vec![
                    DbValue::Text("analytics".into()),
                    DbValue::Text("sp_refresh".into()),
                    DbValue::Text("PROCEDURE".into()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("fn_double".into()),
                    DbValue::Text("FUNCTION".into()),
                ],
            ]
        } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, PARTITION_NAME") {
            vec![
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("orders".into()),
                    DbValue::Text("p_2024".into()),
                ],
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("orders".into()),
                    DbValue::Text("p_2025".into()),
                ],
            ]
        } else if sql.starts_with("SELECT EVENT_SCHEMA") {
            vec![
                vec![
                    DbValue::Text("dbcraft_test".into()),
                    DbValue::Text("ev_cleanup".into()),
                ],
                vec![
                    DbValue::Text("analytics".into()),
                    DbValue::Text("ev_rollup".into()),
                ],
            ]
        } else if sql.starts_with("SELECT User, Host") {
            vec![
                vec![
                    DbValue::Text("alice".into()),
                    DbValue::Text("%".into()),
                ],
                vec![
                    DbValue::Text("root".into()),
                    DbValue::Text("localhost".into()),
                ],
            ]
        } else if sql.starts_with("SELECT DISTINCT FROM_USER") {
            vec![vec![
                DbValue::Text("report_reader".into()),
                DbValue::Text("%".into()),
            ]]
        } else if sql.starts_with("SELECT NAME FROM information_schema.INNODB_TABLESPACES") {
            vec![
                vec![DbValue::Text("ts_orders".into())],
                vec![DbValue::Text("dbcraft_test/orders".into())],
                vec![DbValue::Text("innodb_system".into())],
            ]
        } else if sql.starts_with("SELECT Server_name") {
            vec![vec![DbValue::Text("srv_report".into())]]
        } else if sql.starts_with("SELECT DISTINCT LOGFILE_GROUP_NAME") {
            vec![vec![DbValue::Text("lg_data".into())]]
        } else {
            Vec::new()
        };
        Ok(QueryResult {
            columns: Vec::new(),
            rows,
            affected_rows: None,
            elapsed: Duration::ZERO,
            truncated: false,
        })
    }

    fn interrupt(&self) {}
}

#[test]
fn builds_mysql_schema_filters() {
    assert_eq!(
        schema_filter("TABLE_SCHEMA", false),
        "TABLE_SCHEMA NOT IN ('information_schema','mysql','performance_schema','sys')"
    );
    assert_eq!(schema_filter("TABLE_SCHEMA", true), "1 = 1");
}

#[test]
fn loads_mysql_databases_tables_views_and_columns() {
    let metadata = Metadata::load_mysql(&FakeMysql, false);
    assert_eq!(metadata.databases, vec!["analytics", "dbcraft_test"]);
    assert_eq!(metadata.current_database.as_deref(), Some("dbcraft_test"));
    assert_eq!(metadata.tables.len(), 2);
    assert_eq!(metadata.views.len(), 1);
    let users = metadata.find_table(Some("dbcraft_test"), None, "users").unwrap();
    assert_eq!(users.database.as_deref(), Some("dbcraft_test"));
    assert_eq!(users.columns.len(), 2);
    assert!(users.columns[0].primary_key);
    assert!(users.columns[0].not_null);
    assert!(users.columns[0].auto_increment);
    assert_eq!(users.columns[0].data_type, "bigint unsigned");
    assert_eq!(users.indexes.len(), 2);
    assert!(users.indexes[0].unique);
    assert!(users.indexes[0].primary);
    assert_eq!(users.indexes[0].columns, vec!["id"]);
    assert!(!users.indexes[1].unique);
    assert_eq!(metadata.views[0].name, "active_users");
    assert_eq!(metadata.views[0].columns.len(), 1);
    assert_eq!(
        metadata.views[0].columns[0].default_value.as_deref(),
        Some("0")
    );
    let orders = metadata.find_table(Some("dbcraft_test"), None, "orders").unwrap();
    assert_eq!(orders.foreign_keys.len(), 1);
    assert_eq!(orders.foreign_keys[0].name, "fk_user");
    assert_eq!(orders.foreign_keys[0].columns, vec!["user_id"]);
    assert_eq!(orders.foreign_keys[0].referenced_table, "users");
    assert_eq!(orders.foreign_keys[0].on_delete, "CASCADE");
    assert_eq!(users.check_constraints.len(), 1);
    assert_eq!(users.check_constraints[0].name, "chk_users_name");
    assert_eq!(users.check_constraints[0].expression, "(`name` <> '')");
    assert_eq!(orders.triggers.len(), 1);
    assert_eq!(orders.triggers[0].name, "trg_orders_ai");
    assert_eq!(orders.triggers[0].timing, "AFTER");
    assert_eq!(orders.triggers[0].events, "INSERT");
    assert_eq!(metadata.routines.len(), 2);
    assert_eq!(metadata.routines[0].name, "sp_refresh");
    assert_eq!(metadata.routines[0].kind, RoutineKind::Procedure);
    assert_eq!(metadata.routines[0].database.as_deref(), Some("analytics"));
    assert_eq!(metadata.routines[1].name, "fn_double");
    assert_eq!(metadata.routines[1].kind, RoutineKind::Function);
    assert!(metadata.find_routine(Some("dbcraft_test"), None, "fn_double").is_some());
    assert!(metadata.find_routine(Some("analytics"), None, "fn_double").is_none());
    assert!(metadata.find_table(Some("analytics"), None, "users").is_none());
    assert_eq!(orders.partitions, vec!["p_2024", "p_2025"]);
    assert!(users.partitions.is_empty());
    assert_eq!(metadata.events.len(), 2);
    assert_eq!(metadata.events[0].database.as_deref(), Some("dbcraft_test"));
    assert_eq!(metadata.events[0].name, "ev_cleanup");
    assert_eq!(metadata.users, vec!["'alice'@'%'", "'root'@'localhost'"]);
    assert_eq!(metadata.roles, vec!["'report_reader'@'%'"]);
    assert_eq!(metadata.tablespaces, vec!["ts_orders"]);
    assert_eq!(metadata.servers, vec!["srv_report"]);
    assert_eq!(metadata.logfile_groups, vec!["lg_data"]);
    let catalog = metadata.catalog();
    assert_eq!(
        catalog.tables[0].schema.as_deref(),
        Some("dbcraft_test")
    );
    let orders_info = catalog
        .tables
        .iter()
        .find(|table| table.name == "orders")
        .unwrap();
    assert_eq!(orders_info.partitions, vec!["p_2024", "p_2025"]);
    assert_eq!(catalog.events.len(), 2);
    assert_eq!(catalog.users, vec!["'alice'@'%'", "'root'@'localhost'"]);
    assert_eq!(catalog.roles, vec!["'report_reader'@'%'"]);
    assert_eq!(catalog.tablespaces, vec!["ts_orders"]);
    assert_eq!(catalog.servers, vec!["srv_report"]);
    assert_eq!(catalog.logfile_groups, vec!["lg_data"]);
}

#[test]
fn lazy_mysql_database_loading_lists_then_merges_one_database() {
    let mut metadata = Metadata::load_mysql_databases(&FakeMysql, false);
    assert_eq!(metadata.databases, vec!["analytics", "dbcraft_test"]);
    assert_eq!(metadata.database_infos.len(), 2);
    assert!(metadata.database_infos.iter().all(|info| info.accessible));
    assert!(metadata.tables.is_empty());
    assert!(metadata.views.is_empty());
    let current = metadata.current_database.clone().unwrap();
    assert_eq!(current, "dbcraft_test");
    let objects = Metadata::load_mysql_database(&FakeMysql, &current, false);
    assert_eq!(objects.tables.len(), 2);
    assert_eq!(objects.views.len(), 1);
    metadata.merge_database_objects(&current, objects);
    assert_eq!(metadata.tables.len(), 2);
    assert_eq!(metadata.views.len(), 1);
    assert_eq!(metadata.current_database.as_deref(), Some("dbcraft_test"));
}

#[test]
fn lazy_mssql_database_loading_reports_inaccessible_state() {
    let mut metadata = Metadata::load_mssql_databases(&FakeMssql, false);
    assert_eq!(metadata.databases, vec!["fanr", "sales"]);
    assert!(metadata.tables.is_empty());
    assert_eq!(metadata.database_infos.len(), 3);
    let restoring = metadata
        .database_infos
        .iter()
        .find(|info| info.name == "restoring_db")
        .expect("inaccessible database stays visible");
    assert!(!restoring.accessible);
    assert_eq!(restoring.state_label(), "恢复中");
    assert_eq!(restoring.status_text(), "恢复中");
    assert_eq!(restoring.status_severity(), DatabaseStatusSeverity::Warning);
    let fanr = metadata
        .database_infos
        .iter()
        .find(|info| info.name == "fanr")
        .unwrap();
    assert!(fanr.accessible);
    assert!(fanr.state_label() == "在线");
    assert_eq!(fanr.status_text(), "");
    assert!(!fanr.has_mirroring());
    let sales = metadata
        .database_infos
        .iter()
        .find(|info| info.name == "sales")
        .unwrap();
    assert!(sales.accessible);
    assert!(sales.has_mirroring());
    assert_eq!(sales.mirror_role_label(), "主体");
    assert_eq!(sales.mirror_state_label(), "已同步");
    assert_eq!(sales.status_text(), "主体，已同步");
    assert_eq!(sales.status_severity(), DatabaseStatusSeverity::Normal);
    assert_eq!(sales.mirror_safety_label(), "高安全（同步）");
    assert_eq!(sales.mirror_partner, "partner");
    assert_eq!(sales.mirror_witness, "witness");
    assert_eq!(sales.witness_state_label(), "已连接");
    assert_eq!(sales.status_text(), "主体，已同步");
    let objects = Metadata::load_mssql_database(&FakeMssql, "fanr", false);
    assert_eq!(objects.tables.len(), 1);
    metadata.merge_database_objects("fanr", objects);
    assert_eq!(metadata.tables.len(), 1);
    assert!(metadata.tables.iter().all(|table| {
        table.database.as_deref() == Some("fanr")
    }));
}

struct FakeMssql;

impl Session for FakeMssql {
    fn execute(&self, sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
        let rows = if sql.starts_with("SELECT DB_NAME()") {
            vec![vec![DbValue::Text("fanr".into())]]
        } else if sql.starts_with("SELECT name FROM sys.databases") {
            vec![
                vec![DbValue::Text("fanr".into())],
                vec![DbValue::Text("sales".into())],
            ]
        } else if sql.starts_with("SELECT d.name, d.state_desc, CASE WHEN HAS_DBACCESS") {
            vec![
                vec![
                    DbValue::Text("fanr".into()),
                    DbValue::Text("ONLINE".into()),
                    DbValue::Integer(1),
                    DbValue::Integer(0),
                    DbValue::Integer(0),
                ],
                vec![
                    DbValue::Text("restoring_db".into()),
                    DbValue::Text("RESTORING".into()),
                    DbValue::Integer(0),
                    DbValue::Integer(0),
                    DbValue::Integer(0),
                ],
                vec![
                    DbValue::Text("sales".into()),
                    DbValue::Text("ONLINE".into()),
                    DbValue::Integer(1),
                    DbValue::Integer(0),
                    DbValue::Integer(0),
                ],
            ]
        } else if sql.starts_with("SELECT d.name, m.mirroring_role") {
            vec![vec![
                DbValue::Text("sales".into()),
                DbValue::Integer(1),
                DbValue::Integer(4),
                DbValue::Integer(2),
                DbValue::Text("partner".into()),
                DbValue::Text("witness".into()),
                DbValue::Integer(1),
            ]]
        } else if sql.starts_with("SELECT d.name, ag.name") {
            Vec::new()
        } else if sql.starts_with("SELECT d.name, d.state_desc") {
            vec![
                vec![
                    DbValue::Text("fanr".into()),
                    DbValue::Text("ONLINE".into()),
                    DbValue::Integer(0),
                    DbValue::Text("PRINCIPAL".into()),
                    DbValue::Text("SYNCHRONIZED".into()),
                    DbValue::Null,
                    DbValue::Null,
                ],
                vec![
                    DbValue::Text("sales".into()),
                    DbValue::Text("ONLINE".into()),
                    DbValue::Integer(0),
                    DbValue::Null,
                    DbValue::Null,
                    DbValue::Text("AG1".into()),
                    DbValue::Text("SYNCHRONIZING".into()),
                ],
            ]
        } else if sql.starts_with("SELECT SCHEMA_NAME()") {
            vec![vec![DbValue::Text("dbo".into())]]
        } else if sql.starts_with("SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE") {
            vec![
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("active_users".into()),
                    DbValue::Text("VIEW".into()),
                ],
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("BASE TABLE".into()),
                ],
                vec![
                    DbValue::Text("sys".into()),
                    DbValue::Text("dm_exec_requests".into()),
                    DbValue::Text("VIEW".into()),
                ],
            ]
        } else if sql.starts_with("SELECT k.TABLE_SCHEMA, k.TABLE_NAME, k.COLUMN_NAME") {
            vec![vec![
                DbValue::Text("dbo".into()),
                DbValue::Text("users".into()),
                DbValue::Text("id".into()),
            ]]
        } else if sql.starts_with("SELECT c.TABLE_SCHEMA") {
            vec![
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("active_users".into()),
                    DbValue::Text("id".into()),
                    DbValue::Text("bigint".into()),
                    DbValue::Null,
                    DbValue::Integer(19),
                    DbValue::Integer(0),
                    DbValue::Text("YES".into()),
                    DbValue::Null,
                    DbValue::Null,
                ],
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("id".into()),
                    DbValue::Text("bigint".into()),
                    DbValue::Null,
                    DbValue::Integer(19),
                    DbValue::Integer(0),
                    DbValue::Text("NO".into()),
                    DbValue::Null,
                    DbValue::Integer(1),
                    DbValue::Null,
                    DbValue::Null,
                ],
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("name".into()),
                    DbValue::Text("nvarchar".into()),
                    DbValue::Integer(100),
                    DbValue::Null,
                    DbValue::Null,
                    DbValue::Text("NO".into()),
                    DbValue::Text("('')".into()),
                    DbValue::Null,
                    DbValue::Null,
                    DbValue::Null,
                    DbValue::Text("Chinese_PRC_CI_AS".into()),
                ],
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("name_upper".into()),
                    DbValue::Text("nvarchar".into()),
                    DbValue::Integer(100),
                    DbValue::Null,
                    DbValue::Null,
                    DbValue::Text("YES".into()),
                    DbValue::Null,
                    DbValue::Null,
                    DbValue::Text("(upper([name]))".into()),
                    DbValue::Integer(0),
                ],
            ]
        } else if sql.starts_with("SELECT s.name, t.name, i.name") {
            vec![vec![
                DbValue::Text("dbo".into()),
                DbValue::Text("users".into()),
                DbValue::Text("PK_users".into()),
                DbValue::Integer(1),
                DbValue::Text("id".into()),
                DbValue::Integer(1),
                DbValue::Integer(0),
            ]]
        } else if sql.starts_with("SELECT s.name, t.name, ck.name") {
            vec![vec![
                DbValue::Text("dbo".into()),
                DbValue::Text("users".into()),
                DbValue::Text("CK_users_name".into()),
                DbValue::Text("([name]<>'')".into()),
            ]]
        } else if sql.starts_with("SELECT s.name, t.name, tr.name") {
            vec![
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("trg_users_au".into()),
                    DbValue::Integer(0),
                    DbValue::Text("INSERT".into()),
                ],
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("users".into()),
                    DbValue::Text("trg_users_au".into()),
                    DbValue::Integer(0),
                    DbValue::Text("UPDATE".into()),
                ],
            ]
        } else if sql.starts_with("SELECT s.name, o.name, o.type") {
            vec![
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("sp_refresh".into()),
                    DbValue::Text("P".into()),
                ],
                vec![
                    DbValue::Text("dbo".into()),
                    DbValue::Text("fn_double".into()),
                    DbValue::Text("FN".into()),
                ],
                vec![
                    DbValue::Text("sys".into()),
                    DbValue::Text("sp_sys_internal".into()),
                    DbValue::Text("P".into()),
                ],
            ]
        } else {
            Vec::new()
        };
        Ok(QueryResult {
            columns: Vec::new(),
            rows,
            affected_rows: None,
            elapsed: Duration::ZERO,
            truncated: false,
        })
    }

    fn interrupt(&self) {}
}

#[test]
fn loads_mssql_tables_columns_and_primary_keys() {
    let metadata = Metadata::load_mssql(&FakeMssql, false);
    assert_eq!(metadata.current_database.as_deref(), Some("fanr"));
    assert_eq!(metadata.current_schema.as_deref(), Some("dbo"));
    assert_eq!(metadata.databases, vec!["fanr", "sales"]);
    assert_eq!(
        metadata.database_status.get("fanr").map(String::as_str),
        Some("主体，已同步")
    );
    assert_eq!(
        metadata.database_status.get("sales").map(String::as_str),
        Some("可用性组 AG1，同步中")
    );
    assert_eq!(metadata.tables.len(), 2);
    assert_eq!(metadata.views.len(), 2);
    let users = metadata
        .find_table(Some("fanr"), Some("dbo"), "users")
        .unwrap();
    assert_eq!(users.database.as_deref(), Some("fanr"));
    assert_eq!(users.schema.as_deref(), Some("dbo"));
    assert!(
        metadata
            .find_table(Some("sales"), Some("dbo"), "users")
            .is_some()
    );
    assert_eq!(users.columns.len(), 3);
    assert!(users.columns[0].primary_key);
    assert!(users.columns[0].auto_increment);
    assert_eq!(
        users.columns[2].computed.as_deref(),
        Some("(upper([name]))")
    );
    assert_eq!(users.indexes.len(), 1);
    assert!(users.indexes[0].unique);
    assert!(users.indexes[0].primary);
    assert_eq!(users.indexes[0].columns, vec!["id"]);
    assert_eq!(users.columns[1].data_type, "nvarchar(100)");
    assert_eq!(
        users.columns[1].collation.as_deref(),
        Some("Chinese_PRC_CI_AS")
    );
    assert_eq!(users.columns[1].default_value.as_deref(), Some("('')"));
    assert_eq!(users.check_constraints.len(), 1);
    assert_eq!(users.check_constraints[0].name, "CK_users_name");
    assert_eq!(users.check_constraints[0].expression, "([name]<>'')");
    assert_eq!(users.triggers.len(), 1);
    assert_eq!(users.triggers[0].name, "trg_users_au");
    assert_eq!(users.triggers[0].timing, "AFTER");
    assert_eq!(users.triggers[0].events, "INSERT/UPDATE");
    assert_eq!(metadata.routines.len(), 4);
    assert_eq!(metadata.routines[0].name, "sp_refresh");
    assert_eq!(metadata.routines[0].kind, RoutineKind::Procedure);
    assert_eq!(metadata.routines[0].database.as_deref(), Some("fanr"));
    assert_eq!(metadata.routines[0].schema.as_deref(), Some("dbo"));
    assert_eq!(metadata.routines[1].name, "fn_double");
    assert_eq!(metadata.routines[1].kind, RoutineKind::Function);
    assert_eq!(metadata.routines[1].database.as_deref(), Some("fanr"));
    assert_eq!(metadata.routines[1].schema.as_deref(), Some("dbo"));
    assert_eq!(metadata.routines[2].database.as_deref(), Some("sales"));
    assert!(metadata.find_routine(Some("sales"), Some("dbo"), "fn_double").is_some());
    assert!(metadata.find_routine(Some("fanr"), Some("dbo"), "fn_double").is_some());
    assert_eq!(metadata.views[0].name, "active_users");
    let catalog = metadata.catalog();
    assert_eq!(catalog.tables.len(), 2);
    assert_eq!(catalog.views.len(), 2);
    assert_eq!(catalog.routines.len(), 4);
    assert!(
        metadata
            .views
            .iter()
            .all(|view| view.schema.as_deref() != Some("sys"))
    );
    assert!(
        metadata
            .routines
            .iter()
            .all(|routine| routine.schema.as_deref() != Some("sys"))
    );
}

#[test]
fn mssql_ddl_keeps_collation_and_extended_property_comments() {
    let table = TableMeta {
        database: Some("fanr".into()),
        schema: Some("dbo".into()),
        name: "users".into(),
        comment: Some("用户 O'Brien".into()),
        columns: vec![
            ColumnMeta {
                name: "id".into(),
                data_type: "int".into(),
                primary_key: true,
                not_null: true,
                auto_increment: true,
                default_value: None,
                comment: None,
                computed: None,
                persisted: false,
                collation: None,
            },
            ColumnMeta {
                name: "name".into(),
                data_type: "nvarchar(100)".into(),
                primary_key: false,
                not_null: true,
                auto_increment: false,
                default_value: None,
                comment: Some("名称".into()),
                computed: None,
                persisted: false,
                collation: Some("Chinese_PRC_CI_AS".into()),
            },
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        check_constraints: Vec::new(),
        triggers: Vec::new(),
        partitions: Vec::new(),
    };
    let ddl = mssql_create_table_ddl(&table);
    assert!(ddl.contains("[name] nvarchar(100) COLLATE Chinese_PRC_CI_AS NOT NULL"));
    let statements = mssql_extended_property_ddl(&table);
    assert_eq!(statements.len(), 2);
    assert!(statements[0].contains("@value=N'用户 O''Brien'"));
    assert!(statements[0].contains("@level1name=N'users'"));
    assert!(statements[1].contains("@level2name=N'name'"));
    assert!(statements[1].contains("@value=N'名称'"));
}

#[test]
fn mssql_system_schema_objects_follow_the_system_toggle() {
    let metadata = Metadata::load_mssql(&FakeMssql, true);
    assert!(
        metadata
            .views
            .iter()
            .any(|view| view.schema.as_deref() == Some("sys"))
    );
    assert!(
        metadata
            .routines
            .iter()
            .any(|routine| routine.schema.as_deref() == Some("sys"))
    );
    assert!(metadata.databases.iter().any(|database| database == "fanr"));
}

#[test]
fn loads_tables_and_columns() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                 CREATE INDEX idx_users_name ON users(name);\
                 CREATE VIEW active_users AS SELECT * FROM users;\
                 CREATE TRIGGER trg_users_ai AFTER INSERT ON users \
                     BEGIN SELECT 1; END;",
            )?;
            Ok(())
        })
        .unwrap();
    let metadata = Metadata::from_session(&session, false);
    assert_eq!(metadata.tables.len(), 1);
    assert_eq!(metadata.tables[0].name, "users");
    assert_eq!(metadata.tables[0].columns.len(), 2);
    assert!(metadata.tables[0].columns[0].primary_key);
    assert_eq!(metadata.tables[0].indexes.len(), 1);
    assert_eq!(metadata.tables[0].indexes[0].name, "idx_users_name");
    assert!(metadata.tables[0].indexes[0].droppable);
    assert_eq!(metadata.tables[0].triggers.len(), 1);
    assert_eq!(metadata.tables[0].triggers[0].name, "trg_users_ai");
    assert_eq!(metadata.tables[0].triggers[0].timing, "AFTER");
    assert_eq!(metadata.tables[0].triggers[0].events, "INSERT");
    assert_eq!(metadata.views.len(), 1);
    assert_eq!(metadata.catalog().tables.len(), 1);
    assert_eq!(metadata.catalog().views.len(), 1);
}

#[test]
fn loads_sqlite_foreign_keys() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY);\
                 CREATE TABLE orders (\
                     id INTEGER PRIMARY KEY,\
                     user_id INTEGER REFERENCES users(id) ON DELETE CASCADE\
                 );",
            )?;
            Ok(())
        })
        .unwrap();
    let metadata = Metadata::from_session(&session, false);
    let orders = metadata.find_table(None, None, "orders").unwrap();
    assert_eq!(orders.foreign_keys.len(), 1);
    assert_eq!(orders.foreign_keys[0].columns, vec!["user_id"]);
    assert_eq!(orders.foreign_keys[0].referenced_table, "users");
    assert_eq!(orders.foreign_keys[0].referenced_columns, vec!["id"]);
    assert_eq!(orders.foreign_keys[0].on_delete, "CASCADE");
}

#[test]
fn lazy_sqlite_loader_defers_table_extras_until_requested() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                 CREATE INDEX idx_users_name ON users(name);\
                 CREATE TRIGGER trg_users_ai AFTER INSERT ON users \
                     BEGIN SELECT 1; END;",
            )?;
            Ok(())
        })
        .unwrap();
    let mut metadata = Metadata::from_session_lazy(&session, false);
    let users = metadata.find_table(None, None, "users").unwrap();
    assert_eq!(users.columns.len(), 2);
    assert!(users.indexes.is_empty());
    assert!(users.triggers.is_empty());
    let extras = Metadata::load_sqlite_table_extras(&session, "users", false).unwrap();
    assert_eq!(extras.indexes.len(), 1);
    assert_eq!(extras.indexes[0].name, "idx_users_name");
    assert_eq!(extras.triggers.len(), 1);
    assert_eq!(extras.triggers[0].name, "trg_users_ai");
    assert!(
        metadata.apply_table_extras(None, None, "users", extras)
    );
    let users = metadata.find_table(None, None, "users").unwrap();
    assert_eq!(users.indexes.len(), 1);
    assert_eq!(users.triggers.len(), 1);
}
