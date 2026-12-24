use super::*;

fn profile(id: u64, name: &str, group: Option<&str>) -> ConnectionProfile {
    ConnectionProfile {
        id,
        name: name.into(),
        kind: ConnectionKind::Sqlite,
        target: format!("{name}.db"),
        instance: None,
        encrypted_password: None,
        production: false,
        environment: None,
        user: None,
        database: None,
        tls: false,
        group: group.map(str::to_string),
        read_only: false,
        server_name: None,
        show_system_objects: None,
        last_used: 0,
    }
}

#[test]
fn builds_nested_group_tree_sorted_by_name() {
    let profiles = vec![
        profile(1, "zeta", None),
        profile(2, "beta", Some("工作/报表")),
        profile(3, "alpha", Some("工作")),
        profile(4, "gamma", Some("本地")),
        profile(5, "delta", Some("工作/报表")),
    ];
    let (groups, ungrouped, has_groups) = build_group_tree(&profiles);
    assert!(has_groups);
    assert_eq!(
        ungrouped.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        vec!["zeta"]
    );
    let names: Vec<_> = groups
        .iter()
        .map(|group| (group.name.as_str(), count_group(group)))
        .collect();
    assert_eq!(names, vec![("工作", 3), ("本地", 1)]);
    let work = &groups[0];
    assert_eq!(
        work.connections.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        vec!["alpha"]
    );
    assert_eq!(work.children.len(), 1);
    assert_eq!(work.children[0].path, "工作/报表");
    assert_eq!(
        work.children[0]
            .connections
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        vec!["beta", "delta"]
    );
}

#[test]
fn flat_connections_are_sorted_without_ungrouped_header() {
    let profiles = vec![
        profile(2, "Beta", None),
        profile(1, "alpha", None),
    ];
    let (groups, ungrouped, has_groups) = build_group_tree(&profiles);
    assert!(!has_groups);
    assert!(groups.is_empty());
    assert_eq!(
        ungrouped.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        vec!["alpha", "Beta"]
    );
}

#[test]
fn search_matches_connection_fields_and_loaded_objects() {
    let mut metadata = Metadata::default();
    metadata.databases.push("sales".into());
    metadata.tables.push(TableMeta {
        database: Some("sales".into()),
        schema: None,
        name: "orders".into(),
        comment: None,
        columns: Vec::new(),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        check_constraints: Vec::new(),
        triggers: Vec::new(),
        partitions: Vec::new(),
    });
    let mut map = HashMap::new();
    map.insert(1, metadata);
    let profile = profile(1, "Local", Some("工作"));
    let states = HashMap::new();
    assert!(connection_matches_search(&profile, "local", &map, &states));
    assert!(connection_matches_search(&profile, "工作", &map, &states));
    assert!(connection_matches_search(&profile, "sqlite", &map, &states));
    assert!(connection_matches_search(&profile, "sales", &map, &states));
    assert!(connection_matches_search(&profile, "orders", &map, &states));
    assert!(!connection_matches_search(&profile, "missing", &map, &states));
}

#[test]
fn environment_tag_defaults_from_production_flag() {
    let mut p = profile(1, "a", None);
    assert_eq!(environment_tag(&p).1, "dev");
    p.environment = Some("test".into());
    assert_eq!(environment_tag(&p).0, "测试");
    p.environment = Some("prod".into());
    assert_eq!(environment_tag(&p).0, "生产");
    p.environment = None;
    p.production = true;
    assert_eq!(environment_tag(&p).0, "生产");
}

#[test]
fn identifies_system_databases() {
    assert!(is_system_database(ConnectionKind::Mssql, "master"));
    assert!(is_system_database(ConnectionKind::Mysql, "information_schema"));
    assert!(!is_system_database(ConnectionKind::Mssql, "sales"));
    assert!(!is_system_database(ConnectionKind::Sqlite, "main"));
}

#[test]
fn read_only_connection_blocks_table_edits_and_write_actions() {
    let mut p = profile(1, "prod", None);
    p.read_only = true;
    let metadata = Metadata::default();
    let table = TableMeta {
        database: None,
        schema: None,
        name: "users".into(),
        comment: None,
        columns: Vec::new(),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        check_constraints: Vec::new(),
        triggers: Vec::new(),
        partitions: Vec::new(),
    };
    assert!(!connection_can_edit_table(&p, &metadata, &table));
    p.read_only = false;
    assert!(connection_can_edit_table(&p, &metadata, &table));
    assert_eq!(
        tree_action_write_connection(&TreeAction::TruncateTable(
            1,
            TableRef {
                database: None,
                schema: None,
                name: "users".into(),
            },
        )),
        Some(1)
    );
    assert_eq!(
        tree_action_write_connection(&TreeAction::NewTableIn {
            connection_id: 2,
            database: None,
            schema: None,
        }),
        Some(2)
    );
    assert_eq!(
        tree_action_write_connection(&TreeAction::ImportDatabase(3, None)),
        Some(3)
    );
    assert_eq!(
        tree_action_write_connection(&TreeAction::TableData(
            1,
            TableRef {
                database: None,
                schema: None,
                name: "users".into(),
            },
        )),
        None
    );
}

#[test]
fn classifies_read_only_statements_and_wraps_sessions() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingSession {
        executed: AtomicUsize,
    }
    impl Session for CountingSession {
        fn execute(
            &self,
            _sql: &str,
            _max_rows: usize,
        ) -> Result<dbcraft_core::QueryResult, dbcraft_core::DbError> {
            self.executed.fetch_add(1, Ordering::SeqCst);
            Ok(dbcraft_core::QueryResult::empty())
        }
        fn interrupt(&self) {}
    }
    assert!(is_read_only_statement("  -- note\nSELECT 1"));
    assert!(is_read_only_statement("/* c */ with x as (select 1) select * from x"));
    assert!(is_read_only_statement("EXPLAIN SELECT 1"));
    assert!(!is_read_only_statement("UPDATE users SET name = 'x'"));
    assert!(!is_read_only_statement("delete from users"));
    assert!(!is_read_only_statement("CREATE TABLE t (id int)"));
    assert!(!is_read_only_statement("PRAGMA writable_schema = 1"));

    let inner = Arc::new(CountingSession {
        executed: AtomicUsize::new(0),
    });
    let session = ReadOnlySession::new(inner.clone());
    assert!(session.execute("DELETE FROM users", 10).is_err());
    assert!(session.execute("PRAGMA writable_schema = 1", 10).is_err());
    assert!(session.actual_plan("SELECT 1").is_err());
    assert_eq!(inner.executed.load(Ordering::SeqCst), 0);
    assert!(session.execute("SELECT 1", 10).is_ok());
    assert!(session.execute("USE sales", 1).is_ok());
    assert_eq!(inner.executed.load(Ordering::SeqCst), 2);
    let batch = vec![
        dbcraft_core::ParamStatement::new("SELECT 1", Vec::new()),
        dbcraft_core::ParamStatement::new("DELETE FROM users", Vec::new()),
    ];
    assert!(session.execute_params_batch(&batch).is_err());
    assert_eq!(inner.executed.load(Ordering::SeqCst), 2);
}

#[test]
fn agent_job_row_double_click_requests_edit_dialog() {
    let mut states = HashMap::new();
    let mut state = ConnectionTreeState::new(false);
    state.status = TreeStatus::Ready;
    state.agent = AgentTreeState {
        expanded: true,
        jobs_expanded: true,
        jobs: Some(Ok(vec![AgentJob {
            name: "nightly".into(),
            enabled: true,
            description: String::new(),
            multi_server: false,
            last_run_at: None,
            running: false,
        }])),
        loading: false,
        selected_job: None,
        last_loaded: Some(std::time::Instant::now()),
    };
    states.insert(1, state);

    let mut connection = profile(1, "mssql", None);
    connection.kind = ConnectionKind::Mssql;

    let mut collapsed_nodes = Vec::new();
    let mut action = None;
    let mut tree_changed = false;
    let mut pending_collapse = None;
    let mut group_rename = None;
    let active_sessions = HashSet::new();
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(240.0, 240.0));
    // Three rows stacked top-to-bottom without item spacing:
    // SQL Server Agent, 作业, then the job row.
    let job_pos = egui::pos2(100.0, 60.0);
    let mut time = 0.0;

    let mut frame = |events: Vec<egui::Event>, time: &mut f64| {
        *time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(*time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut tree = TreeUi {
                states: &mut states,
                collapsed_nodes: &mut collapsed_nodes,
                active_connection_id: None,
                browse_connection_id: None,
                search: "",
                dark: false,
                active_sessions: &active_sessions,
                action: &mut action,
                tree_changed: &mut tree_changed,
                pending_collapse: &mut pending_collapse,
                group_rename: &mut group_rename,
                nav_items: Vec::new(),
            };
            tree.render_agent_section(ui, &connection, 0);
        });
        output.textures_delta.clear();
    };

    frame(vec![], &mut time);
    frame(vec![egui::Event::PointerMoved(job_pos)], &mut time);
    let button = |pressed| egui::Event::PointerButton {
        pos: job_pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    for _ in 0..2 {
        frame(vec![button(true)], &mut time);
        frame(vec![button(false)], &mut time);
    }
    drop(frame);

    match action {
        Some(TreeAction::EditAgentJob(id, job)) if id == 1 && job == "nightly" => {}
        Some(TreeAction::EditAgentJob(id, job)) => {
            panic!("unexpected edit target: {id} {job}")
        }
        Some(_) => panic!("double-clicking a job row must open the edit dialog"),
        None => panic!("double-clicking a job row must select an edit action"),
    }
    assert_eq!(
        states.get(&1).and_then(|state| state.agent.selected_job.as_deref()),
        Some("nightly")
    );
}
