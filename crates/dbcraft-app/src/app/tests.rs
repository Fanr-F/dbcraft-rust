use super::*;

#[test]
fn result_export_default_names_follow_reference_rules() {
    let mut draft = ResultExportDraft {
        connection_id: 7,
        connection_kind: ConnectionKind::Sqlite,
        database: Some("sales".into()),
        columns: vec!["id".into()],
        rows: vec![vec![DbValue::Integer(1)]],
        format: ExportKind::Csv,
        delimiter: ",".into(),
        header: true,
        null_marker: String::new(),
        table_name: "export_data".into(),
        error: None,
    };
    assert_eq!(result_export_default_filename(&draft), "result.csv");
    draft.format = ExportKind::Json;
    assert_eq!(result_export_default_filename(&draft), "result.json");
    draft.format = ExportKind::Xlsx;
    assert_eq!(result_export_default_filename(&draft), "result.xlsx");
    draft.format = ExportKind::Sql;
    draft.table_name = "orders".into();
    assert_eq!(result_export_default_filename(&draft), "orders.sql");
    draft.table_name = "a/b:c".into();
    assert_eq!(result_export_default_filename(&draft), "a_b_c.sql");
    draft.table_name = "   ".into();
    assert_eq!(result_export_default_filename(&draft), "result.sql");
}

#[test]
fn result_export_sql_uses_dialect_and_requires_table_name() {
    let mut draft = ResultExportDraft {
        connection_id: 3,
        connection_kind: ConnectionKind::Sqlite,
        database: None,
        columns: vec!["id".into(), "note".into()],
        rows: vec![
            vec![DbValue::Integer(1), DbValue::Text("it's".into())],
            vec![DbValue::Null, DbValue::Text("b".into())],
        ],
        format: ExportKind::Sql,
        delimiter: ",".into(),
        header: true,
        null_marker: String::new(),
        table_name: " members ".into(),
        error: None,
    };
    assert_eq!(
        result_export_insert_sql(&draft).unwrap(),
        "INSERT INTO \"members\" (\"id\", \"note\") VALUES (1, 'it''s');\n\
         INSERT INTO \"members\" (\"id\", \"note\") VALUES (NULL, 'b');\n"
    );

    draft.connection_kind = ConnectionKind::Mysql;
    draft.table_name = "orders".into();
    assert!(
        result_export_insert_sql(&draft)
            .unwrap()
            .starts_with("INSERT INTO `orders` (`id`, `note`) VALUES (1, 'it''s');")
    );

    draft.connection_kind = ConnectionKind::Mssql;
    assert!(
        result_export_insert_sql(&draft)
            .unwrap()
            .starts_with("INSERT INTO [orders] ([id], [note]) VALUES (1, 'it''s');")
    );

    draft.table_name = "   ".into();
    assert_eq!(
        result_export_insert_sql(&draft).unwrap_err(),
        "SQL Insert 需要填写目标表名。"
    );
}

#[test]
fn result_export_context_prefers_table_database_over_completion_database() {
    assert_eq!(
        result_export_database(Some("sales"), Some("stale")),
        Some("sales".into())
    );
    assert_eq!(
        result_export_database(None, Some("analytics")),
        Some("analytics".into())
    );
    assert_eq!(result_export_database(Some("  "), Some(" ")), None);
    assert_eq!(result_export_database(None, None), None);
}

fn sample_result_sql_draft(connection_id: u64) -> ResultExportDraft {
    ResultExportDraft {
        connection_id,
        connection_kind: ConnectionKind::Sqlite,
        database: None,
        columns: vec!["id".into(), "note".into()],
        rows: vec![
            vec![DbValue::Integer(1), DbValue::Text("a".into())],
            vec![DbValue::Integer(2), DbValue::Null],
        ],
        format: ExportKind::Sql,
        delimiter: ",".into(),
        header: true,
        null_marker: String::new(),
        table_name: "members".into(),
        error: None,
    }
}

fn test_app() -> (DbCraftApp, egui::Context, PathBuf) {
    static NEXT_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let data_dir = std::env::temp_dir().join(format!(
        "dbcraft-result-export-test-{}-{nanos}-{unique}",
        std::process::id()
    ));
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let app = DbCraftApp::new_in(&cc, data_dir.clone());
    (app, ctx, data_dir)
}

fn history_window_frame(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    events: Vec<egui::Event>,
    time: &mut f64,
) -> egui::FullOutput {
    *time += 1.0 / 60.0;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 900.0),
        )),
        time: Some(*time),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(raw, |ui| app.show_history_window(ui.ctx()));
    output.textures_delta.clear();
    output
}

#[test]
fn history_window_is_draggable_and_resizable() {
    let (mut app, ctx, data_dir) = test_app();
    app.show_history = true;
    let mut time = 0.0;
    let window_id = egui::Id::unique("history-window");
    for _ in 0..3 {
        let _ = history_window_frame(&ctx, &mut app, vec![], &mut time);
    }
    let rect = ctx
        .memory(|memory| memory.area_rect(window_id))
        .expect("history window must be visible");
    let before_pos = app.history_window_pos.expect("history window position");
    let start = egui::pos2(rect.left() + 160.0, rect.top() + 28.0);
    let end = start + egui::vec2(90.0, 50.0);
    let _ = history_window_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(start)],
        &mut time,
    );
    let _ = history_window_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
        &mut time,
    );
    for step in 1..=6 {
        let t = step as f32 / 6.0;
        let pos = start + (end - start) * t;
        let _ = history_window_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(pos)],
            &mut time,
        );
    }
    let _ = history_window_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        &mut time,
    );
    for _ in 0..3 {
        let _ = history_window_frame(&ctx, &mut app, vec![], &mut time);
    }
    let moved_pos = app.history_window_pos.expect("history window position");
    assert!(
        (moved_pos - before_pos - egui::vec2(90.0, 50.0)).length() < 2.0,
        "header drag must move the window: before={before_pos:?}, after={moved_pos:?}"
    );
    let rect = ctx
        .memory(|memory| memory.area_rect(window_id))
        .expect("history window must remain visible");
    assert!((rect.left() - moved_pos.x).abs() < 2.0);
    assert!((rect.top() - moved_pos.y).abs() < 2.0);

    let before_size = rect.size();
    let corner = rect.right_bottom() - egui::vec2(4.0, 4.0);
    let corner_end = corner + egui::vec2(80.0, 60.0);
    let _ = history_window_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(corner)],
        &mut time,
    );
    let _ = history_window_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerButton {
            pos: corner,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
        &mut time,
    );
    for step in 1..=6 {
        let t = step as f32 / 6.0;
        let pos = corner + (corner_end - corner) * t;
        let _ = history_window_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(pos)],
            &mut time,
        );
    }
    let _ = history_window_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerButton {
            pos: corner_end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        &mut time,
    );
    for _ in 0..3 {
        let _ = history_window_frame(&ctx, &mut app, vec![], &mut time);
    }
    let resized = ctx
        .memory(|memory| memory.area_rect(window_id))
        .expect("history window must remain visible");
    assert!(
        resized.width() >= before_size.x + 75.0,
        "bottom-right corner drag must widen the window: before={before_size:?}, after={:?}",
        resized.size()
    );
    assert!(
        resized.height() >= before_size.y + 55.0,
        "bottom-right corner drag must grow the window: before={before_size:?}, after={:?}",
        resized.size()
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

fn object_search_window_frame(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    events: Vec<egui::Event>,
    time: &mut f64,
) -> egui::FullOutput {
    *time += 1.0 / 60.0;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 900.0),
        )),
        time: Some(*time),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(raw, |ui| app.show_object_search_window(ui.ctx()));
    output.textures_delta.clear();
    output
}

fn click_object_search_button(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    time: &mut f64,
    label: &str,
) {
    let _ = object_search_window_frame(ctx, app, vec![], time);
    let output = object_search_window_frame(ctx, app, vec![], time);
    let rect = accesskit_rect(&output, label)
        .unwrap_or_else(|| panic!("object search button {label} not found"));
    let pos = rect.center();
    let _ = object_search_window_frame(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos)],
        time,
    );
    let _ = object_search_window_frame(
        ctx,
        app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
        time,
    );
    let _ = object_search_window_frame(
        ctx,
        app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        time,
    );
}

#[test]
fn object_search_runs_only_on_search_button_and_skips_system_objects() {
    let (mut app, ctx, data_dir) = test_app();
    app.show_object_search = true;
    app.focus_object_search = false;
    app.object_search = "user".into();
    app.search_definitions = true;
    let mut time = 0.0;
    for _ in 0..4 {
        let _ = object_search_window_frame(&ctx, &mut app, vec![], &mut time);
    }
    assert!(
        app.object_search_applied.is_none(),
        "typing/rendering must not execute a search before the button is clicked"
    );
    assert!(
        app.definition_search_job.is_none(),
        "definition search must not run before the button is clicked"
    );

    click_object_search_button(&ctx, &mut app, &mut time, "搜索");
    let applied = app
        .object_search_applied
        .as_ref()
        .expect("clicking search must apply the query");
    assert_eq!(applied.query, "user");
    assert_eq!(applied.connection_id, app.object_search_profile().unwrap().id);
    assert!(app.definition_search_job.is_some());

    app.object_search = "orders".into();
    let _ = object_search_window_frame(&ctx, &mut app, vec![], &mut time);
    let applied = app.object_search_applied.as_ref().unwrap();
    assert_eq!(
        applied.query, "user",
        "draft edits must not replace the applied search until Search is clicked"
    );

    let sqlite = profile(1, "local", None);
    let mut sqlite_meta = Metadata::default();
    sqlite_meta.databases = vec![
        "main".into(),
        "temp".into(),
        "sqlite_temp_master".into(),
    ];
    assert_eq!(
        object_search_visible_databases(&sqlite, &sqlite_meta),
        vec!["main".to_string()]
    );
    let mysql = ConnectionProfile {
        kind: ConnectionKind::Mysql,
        ..profile(2, "mysql", None)
    };
    let mut mysql_meta = Metadata::default();
    mysql_meta.databases = vec![
        "fanr".into(),
        "mysql".into(),
        "information_schema".into(),
        "performance_schema".into(),
        "sys".into(),
    ];
    assert_eq!(
        object_search_visible_databases(&mysql, &mysql_meta),
        vec!["fanr".to_string()]
    );
    let mssql = ConnectionProfile {
        kind: ConnectionKind::Mssql,
        ..profile(3, "mssql", None)
    };
    let mut mssql_meta = Metadata::default();
    mssql_meta.databases = vec![
        "master".into(),
        "fanr".into(),
        "msdb".into(),
        "tempdb".into(),
        "model".into(),
    ];
    assert_eq!(
        object_search_visible_databases(&mssql, &mssql_meta),
        vec!["fanr".to_string()]
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn object_search_enter_submits_search_without_closing_window() {
    let (mut app, ctx, data_dir) = test_app();
    app.show_object_search = true;
    app.focus_object_search = false;
    app.object_search = "users".into();
    app.search_definitions = false;
    app.object_search_kinds[ObjectSearchKind::Table.index()] = true;
    app.object_search_scope = ObjectSearchScope::SingleDatabase;
    app.object_search_database = None;
    let mut time = 0.0;
    for _ in 0..3 {
        let _ = object_search_window_frame(&ctx, &mut app, vec![], &mut time);
    }
    let press_enter = |ctx: &egui::Context,
                       app: &mut DbCraftApp,
                       time: &mut f64| {
        app.focus_object_search = true;
        let _ = object_search_window_frame(ctx, app, vec![], time);
        let _ = object_search_window_frame(
            ctx,
            app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
            time,
        );
    };

    press_enter(&ctx, &mut app, &mut time);
    assert!(
        app.show_object_search,
        "pressing Enter to search must keep the object search window open"
    );
    assert_eq!(
        app.object_search_applied
            .as_ref()
            .expect("pressing Enter must apply the search")
            .query,
        "users"
    );

    // With existing results displayed, editing the query and pressing Enter
    // must submit the new search instead of activating the selected result.
    app.object_search = "user".into();
    press_enter(&ctx, &mut app, &mut time);
    assert!(
        app.show_object_search,
        "Enter must not activate a result and close the window"
    );
    assert_eq!(
        app.object_search_applied
            .as_ref()
            .expect("Enter must apply the edited query")
            .query,
        "user"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn object_search_close_button_closes_window() {
    let (mut app, ctx, data_dir) = test_app();
    app.show_object_search = true;
    app.focus_object_search = false;
    let mut time = 0.0;
    for _ in 0..3 {
        let _ = object_search_window_frame(&ctx, &mut app, vec![], &mut time);
    }
    click_object_search_button(&ctx, &mut app, &mut time, "关闭");
    let _ = object_search_window_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        !app.show_object_search,
        "clicking the close button must close the object search window"
    );

    app.show_object_search = true;
    app.active_tab = None;
    app.object_search_connection_id = None;
    while let Some(id) = app.connections.list().first().map(|profile| profile.id) {
        app.connections.remove(id);
    }
    assert!(app.object_search_profile().is_none());
    for _ in 0..3 {
        let _ = object_search_window_frame(&ctx, &mut app, vec![], &mut time);
    }
    click_object_search_button(&ctx, &mut app, &mut time, "关闭");
    let _ = object_search_window_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        !app.show_object_search,
        "clicking the close button must close the empty-state object search window"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

fn export_modal_frame(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    events: Vec<egui::Event>,
    time: &mut f64,
) -> egui::FullOutput {
    *time += 1.0 / 60.0;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 650.0),
        )),
        time: Some(*time),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(raw, |ui| app.show_result_export_dialog(ui.ctx()));
    output.textures_delta.clear();
    output
}

fn output_texts(output: &egui::FullOutput) -> Vec<String> {
    fn visit(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => texts.push(text.galley.text().to_string()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    visit(shape, texts);
                }
            }
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        visit(&clipped.shape, &mut texts);
    }
    texts
}

#[test]
fn object_search_shows_table_structure_for_selected_table() {
    let (mut app, ctx, data_dir) = test_app();
    app.show_object_search = true;
    app.focus_object_search = false;
    app.object_search = "users".into();
    app.search_definitions = false;
    app.object_search_kinds[ObjectSearchKind::Table.index()] = true;
    app.object_search_scope = ObjectSearchScope::SingleDatabase;
    app.object_search_database = None;
    let mut time = 0.0;
    click_object_search_button(&ctx, &mut app, &mut time, "搜索");
    let mut output = None;
    for _ in 0..4 {
        output = Some(object_search_window_frame(&ctx, &mut app, vec![], &mut time));
    }
    let texts = output_texts(output.as_ref().unwrap());
    assert!(
        texts.iter().any(|text| text == "表结构"),
        "selected table must render its structure in the preview pane: {texts:?}"
    );
    for column in ["id", "name", "email", "status", "created_at"] {
        assert!(
            texts.iter().any(|text| text == column),
            "table structure preview is missing column {column}: {texts:?}"
        );
    }
    assert!(
        !texts
            .iter()
            .any(|text| text.contains("表没有 SQL 定义")),
        "table preview must not show the old no-definition placeholder: {texts:?}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

fn accesskit_rect(output: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
    let update = output.platform_output.accesskit_update.as_ref()?;
    update.nodes.iter().find_map(|(_, node)| {
        if node.label() != Some(label) {
            return None;
        }
        let bounds = node.bounds()?;
        Some(egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        ))
    })
}

fn accesskit_role_rect(
    output: &egui::FullOutput,
    role: egui::accesskit::Role,
) -> Option<egui::Rect> {
    let update = output.platform_output.accesskit_update.as_ref()?;
    update.nodes.iter().find_map(|(_, node)| {
        if node.role() != role {
            return None;
        }
        let bounds = node.bounds()?;
        Some(egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        ))
    })
}

fn click_agent_log_point(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    time: &mut f64,
    pos: egui::Pos2,
) {
    click_agent_log_point_with_focus(ctx, app, time, pos, true);
}

fn click_agent_log_point_with_focus(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    time: &mut f64,
    pos: egui::Pos2,
    focused: bool,
) {
    let frame = |ctx: &egui::Context,
                 app: &mut DbCraftApp,
                 events: Vec<egui::Event>,
                 time: &mut f64| {
        agent_log_dialog_frame_with_focus(ctx, app, events, time, focused)
    };
    let _ = frame(ctx, app, vec![egui::Event::PointerMoved(pos)], time);
    let _ = frame(
        ctx,
        app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
        time,
    );
    let _ = frame(
        ctx,
        app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        time,
    );
    let _ = frame(ctx, app, vec![], time);
}

fn click_export_modal_button(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    time: &mut f64,
    label: &str,
) {
    let _ = export_modal_frame(ctx, app, vec![], time);
    let output = export_modal_frame(ctx, app, vec![], time);
    let rect = accesskit_rect(&output, label)
        .unwrap_or_else(|| panic!("export modal button {label} not found"));
    let pos = rect.center();
    let _ = export_modal_frame(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos)],
        time,
    );
    let _ = export_modal_frame(
        ctx,
        app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
        time,
    );
    let _ = export_modal_frame(
        ctx,
        app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        time,
    );
    let _ = export_modal_frame(ctx, app, vec![], time);
}

#[test]
fn result_export_dialog_opens_sql_in_query_tab() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let before = app.tabs.len();
    app.result_export_dialog = Some(sample_result_sql_draft(connection_id));
    let mut time = 0.0;
    let first = export_modal_frame(&ctx, &mut app, vec![], &mut time);
    let second = export_modal_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&first, "在查询中打开").is_some()
            || accesskit_rect(&second, "在查询中打开").is_some(),
        "SQL Insert export dialog must expose the open-in-query action"
    );
    click_export_modal_button(&ctx, &mut app, &mut time, "在查询中打开");

    assert!(app.result_export_dialog.is_none());
    assert_eq!(app.tabs.len(), before + 1);
    let index = app.active_tab.expect("new query tab must be active");
    let tab = &app.tabs[index];
    assert_eq!(tab.connection_id, connection_id);
    assert_eq!(tab.title, "SQL 导出 · members");
    assert_eq!(
        tab.editor.text(),
        "INSERT INTO \"members\" (\"id\", \"note\") VALUES (1, 'a');\n\
         INSERT INTO \"members\" (\"id\", \"note\") VALUES (2, NULL);\n"
    );
    assert!(!tab.editor.is_dirty());
    assert!(tab.table.is_none());
    assert!(tab.results.is_empty());
    assert_eq!(app.status, "已在新查询中打开 2 条 INSERT 语句");

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn result_export_dialog_only_offers_open_in_query_for_sql() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let mut draft = sample_result_sql_draft(connection_id);
    draft.format = ExportKind::Csv;
    app.result_export_dialog = Some(draft);
    let mut time = 0.0;
    let first = export_modal_frame(&ctx, &mut app, vec![], &mut time);
    let second = export_modal_frame(&ctx, &mut app, vec![], &mut time);
    assert!(accesskit_rect(&first, "在查询中打开").is_none());
    assert!(accesskit_rect(&second, "在查询中打开").is_none());

    app.result_export_dialog
        .as_mut()
        .expect("csv draft stays open")
        .format = ExportKind::Sql;
    let sql_first = export_modal_frame(&ctx, &mut app, vec![], &mut time);
    let sql_second = export_modal_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&sql_first, "在查询中打开").is_some()
            || accesskit_rect(&sql_second, "在查询中打开").is_some(),
        "switching to SQL Insert must reveal the open-in-query action"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn open_result_sql_in_query_validates_before_creating_tab() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let before = app.tabs.len();
    let mut draft = sample_result_sql_draft(connection_id);

    draft.table_name = "  ".into();
    assert_eq!(
        app.open_result_sql_in_query(&draft).unwrap_err(),
        "SQL Insert 需要填写目标表名。"
    );
    assert_eq!(app.tabs.len(), before);

    draft.table_name = "members".into();
    draft.rows.clear();
    assert_eq!(
        app.open_result_sql_in_query(&draft).unwrap_err(),
        "没有可导出的数据。"
    );
    assert_eq!(app.tabs.len(), before);

    draft.rows = sample_result_sql_draft(connection_id).rows;
    draft.connection_id = connection_id.saturating_add(10_000);
    assert!(
        app.open_result_sql_in_query(&draft)
            .unwrap_err()
            .contains("原连接已不存在")
    );
    assert_eq!(app.tabs.len(), before);

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn separates_statement_responses_from_result_sets() {
    let response = || {
        let mut grid = ResultGrid::default();
        grid.set_result(&dbcraft_core::QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows: Some(0),
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        grid.set_statement("SET @min_total = 1000".into());
        grid
    };
    let mut result = ResultGrid::default();
    result.set_result(&dbcraft_core::QueryResult {
        columns: vec![dbcraft_core::QueryColumn {
            name: "@min_total".into(),
            declared_type: None,
        }],
        rows: vec![vec![DbValue::Integer(1000)]],
        affected_rows: None,
        elapsed: std::time::Duration::ZERO,
        truncated: false,
    });
    result.set_statement("select @min_total".into());

    let results = vec![response(), response(), result];
    assert_eq!(result_set_indices(&results), vec![2]);
    assert_eq!(response_indices(&results), vec![0, 1, 2]);
    assert_eq!(results[0].summary(), "影响 0 行");
    assert_eq!(results[2].summary(), "1 列 / 1 行");
    assert_eq!(results[0].meta_text(), "0 行受影响 · 0 ms");
    assert_eq!(results[2].meta_text(), "1 行 · 0 ms");
    assert_eq!(
        sql_preview("-- 阈值\nSET @run_date = CURDATE()", 110),
        "SET @run_date = CURDATE()"
    );
}

#[test]
fn condenses_batch_preview_for_card_headers() {
    let batch = "CREATE TABLE #day (id int, c int);\n\
                 IF DATEPART(dd, GETDATE()) NOT IN (1, 2, 3)\n\
                     INSERT INTO #day (id, c) VALUES (1, 2);\n\
                 ELSE\n\
                     INSERT INTO #day (id, c) SELECT 1, 2;\n\
                 SELECT * FROM #day;";
    assert_eq!(
        sql_header_preview(batch, Dialect::MsSql),
        "4 条语句 · SELECT * FROM #day"
    );
    assert_eq!(
        sql_header_preview("SELECT * FROM users", Dialect::Sqlite),
        "SELECT * FROM users"
    );
    assert_eq!(
        sql_header_preview("SET @a = 1;\nSET @b = 2;", Dialect::MySql),
        "2 条语句"
    );
    assert_eq!(
        sql_header_preview("SELECT 1;\nSELECT 2;", Dialect::MySql),
        "2 条语句 · SELECT 1; SELECT 2"
    );
}

#[test]
fn snippet_search_matches_prefix_name_group_sql_and_dialect() {
    let mut snippet = CustomSnippet::new("j", "JOIN ");
    snippet.name = "JOIN fragment".into();
    snippet.group = "查询".into();
    assert!(snippet_matches_search(&snippet, "j"));
    assert!(snippet_matches_search(&snippet, "join"));
    assert!(snippet_matches_search(&snippet, "查询"));
    assert!(snippet_matches_search(&snippet, "join 查询"));
    assert!(!snippet_matches_search(&snippet, "mssql"));
    snippet.dialect = SnippetDialect::MsSql;
    assert!(snippet_matches_search(&snippet, "mssql"));
}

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
fn explains_unsupported_plan_statements() {
    assert!(plan_unsupported_reason(
        ConnectionKind::Mysql,
        "CALL refresh_stats()",
        false
    )
    .is_some_and(|reason| reason.contains("存储过程")));
    assert!(plan_unsupported_reason(
        ConnectionKind::Mysql,
        "CREATE TABLE t (id INT)",
        false
    )
    .is_some_and(|reason| reason.contains("DDL")));
    assert_eq!(
        plan_unsupported_reason(ConnectionKind::Mysql, "SELECT 1", false),
        None
    );
    assert!(plan_unsupported_reason(
        ConnectionKind::Sqlite,
        "PRAGMA table_info(users)",
        false
    )
    .is_some_and(|reason| reason.contains("PRAGMA")));
    assert!(plan_unsupported_reason(
        ConnectionKind::Mssql,
        "SET NOCOUNT ON",
        false
    )
    .is_some_and(|reason| reason.contains("SET")));
    assert!(plan_unsupported_reason(
        ConnectionKind::Mssql,
        "DROP TABLE t",
        true
    )
    .is_some_and(|reason| reason.contains("实际计划")));
    // MSSQL expands EXEC stored procedure plans; MySQL CALL stays unsupported.
    assert_eq!(
        plan_unsupported_reason(ConnectionKind::Mssql, "EXEC dbo.usp_run 1", false),
        None
    );
    assert!(
        plan_unsupported_reason(ConnectionKind::Mssql, "EXECUTE dbo.usp_run", true)
            .is_some_and(|reason| reason.contains("实际计划"))
    );
    assert_eq!(
        plan_unsupported_reason(ConnectionKind::Sqlite, "-- note\nWITH x AS (SELECT 1) SELECT * FROM x", false),
        None
    );
}

fn sample_plan_block(index: usize, error: Option<&str>) -> PlanBlock {
    PlanBlock {
        index,
        sql: "SELECT 1".into(),
        elapsed_ms: 0.0,
        error: error.map(str::to_string),
        plan: error.is_none().then(|| PlanView::from_rows(&[])),
        collapsed: false,
        notice: None,
    }
}

fn mssql_plan_stmt(statement_text: &str, physical_op: &str) -> String {
    format!(
        r#"<StmtSimple StatementText="{statement_text}"><QueryPlan>
          <RelOp NodeId="0" PhysicalOp="{physical_op}" LogicalOp="{physical_op}"
                 EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
        </QueryPlan></StmtSimple>"#
    )
}

struct MssqlBatchPlanSession;

impl Session for MssqlBatchPlanSession {
    fn execute(
        &self,
        _sql: &str,
        _max_rows: usize,
    ) -> Result<dbcraft_core::QueryResult, DbError> {
        Err(DbError::Other("estimated_plans expected".into()))
    }

    fn estimated_plans(&self, sql: &str) -> Result<Vec<String>, DbError> {
        if sql.contains("broken") {
            return Err(DbError::Other("simulated plan failure".into()));
        }
        let objects = mssql_plan_stmt(
            "SELECT TOP 1 * FROM sys.objects",
            "Clustered Index Scan",
        );
        let tables = mssql_plan_stmt("SELECT TOP 1 * FROM sys.tables", "Table Scan");
        let xml = match (sql.contains("sys.objects"), sql.contains("sys.tables")) {
            (true, true) => format!(
                "<ShowPlanXML><BatchSequence><Batch><Statements>{objects}{tables}</Statements></Batch></BatchSequence></ShowPlanXML>"
            ),
            (true, false) => format!(
                "<ShowPlanXML><BatchSequence><Batch><Statements>{objects}</Statements></Batch></BatchSequence></ShowPlanXML>"
            ),
            (false, true) => format!(
                "<ShowPlanXML><BatchSequence><Batch><Statements>{tables}</Statements></Batch></BatchSequence></ShowPlanXML>"
            ),
            (false, false) => {
                return Err(DbError::Other("simulated plan failure".into()));
            }
        };
        Ok(vec![xml])
    }

    fn interrupt(&self) {}
}

#[test]
fn actual_plan_only_allows_read_only_select() {
    assert_eq!(
        plan_unsupported_reason(ConnectionKind::Mysql, "SELECT * FROM users", true),
        None
    );
    assert_eq!(
        plan_unsupported_reason(
            ConnectionKind::Mysql,
            "/* note */ SELECT 'into the void' AS note",
            true
        ),
        None
    );
    assert_eq!(
        plan_unsupported_reason(
            ConnectionKind::Mssql,
            "SELECT TOP 1 * FROM dbo.users WITH (NOLOCK)",
            true
        ),
        None
    );
    for (kind, sql) in [
        (ConnectionKind::Mysql, "SELECT * INTO #tmp FROM users"),
        (ConnectionKind::Mysql, "SELECT * FROM users FOR UPDATE"),
        (ConnectionKind::Mysql, "SELECT * FROM users FOR SHARE"),
        (
            ConnectionKind::Mysql,
            "SELECT * FROM users LOCK IN SHARE MODE",
        ),
        (ConnectionKind::Mysql, "UPDATE users SET name = 'x'"),
        (ConnectionKind::Mysql, "DELETE FROM users"),
        (ConnectionKind::Mssql, "WITH cte AS (SELECT 1) SELECT * FROM cte"),
        (ConnectionKind::Mssql, "EXEC dbo.usp_run"),
        (ConnectionKind::Mssql, "SELECT 1\nDELETE FROM users"),
        (ConnectionKind::Mssql, "DROP TABLE dbo.users"),
    ] {
        assert!(
            plan_unsupported_reason(kind, sql, true)
                .as_deref()
                .is_some_and(|reason| reason.contains("只读 SELECT")),
            "{kind:?} actual plan should reject {sql}"
        );
    }
}

#[test]
fn expands_mssql_batch_statements_without_semicolons_into_separate_blocks() {
    let sql = "SELECT TOP 1 * FROM sys.objects\nSELECT TOP 1 * FROM sys.tables";
    assert_eq!(split_statements(sql, Dialect::MsSql).len(), 1);
    let mut previous = Vec::new();
    let outcome = collect_plan_blocks(
        &MssqlBatchPlanSession,
        ConnectionKind::Mssql,
        Dialect::MsSql,
        sql,
        false,
        &mut previous,
    );
    assert_eq!(
        outcome.blocks.len(),
        2,
        "two top-level StmtSimple in one MSSQL batch must produce two blocks"
    );
    assert_eq!(
        outcome.blocks[0].sql,
        "SELECT TOP 1 * FROM sys.objects"
    );
    assert_eq!(outcome.blocks[1].sql, "SELECT TOP 1 * FROM sys.tables");
    for block in &outcome.blocks {
        assert!(block.error.is_none(), "{:?}", block.error);
        assert!(block.plan.is_some());
    }
    let first_svg = outcome.blocks[0].plan.as_ref().unwrap().to_svg();
    let second_svg = outcome.blocks[1].plan.as_ref().unwrap().to_svg();
    assert!(first_svg.contains("Clustered Index Scan"));
    assert!(!first_svg.contains("Table Scan"));
    assert!(second_svg.contains("Table Scan"));
    assert!(!second_svg.contains("Clustered Index Scan"));
    assert!(previous.len() >= 2);
    assert!(previous[0].is_some());
    assert!(previous[1].is_some());
}

#[test]
fn collects_mssql_semicolon_statements_as_multiple_blocks() {
    let sql = "SELECT TOP 1 * FROM sys.objects;\nSELECT TOP 1 * FROM sys.tables;";
    let mut previous = Vec::new();
    let outcome = collect_plan_blocks(
        &MssqlBatchPlanSession,
        ConnectionKind::Mssql,
        Dialect::MsSql,
        sql,
        false,
        &mut previous,
    );
    assert_eq!(outcome.blocks.len(), 2);
    for block in &outcome.blocks {
        assert!(block.error.is_none(), "{:?}", block.error);
        assert!(block.plan.is_some());
        assert_eq!(block.sql, block.sql.trim());
    }
    assert!(outcome.blocks[0].sql.contains("sys.objects"));
    assert!(outcome.blocks[1].sql.contains("sys.tables"));
}

#[test]
fn collects_mssql_error_block_and_continues() {
    let sql = "SELECT broken; SELECT TOP 1 * FROM sys.objects;";
    let mut previous = Vec::new();
    let outcome = collect_plan_blocks(
        &MssqlBatchPlanSession,
        ConnectionKind::Mssql,
        Dialect::MsSql,
        sql,
        false,
        &mut previous,
    );
    assert_eq!(outcome.blocks.len(), 2);
    assert!(
        outcome.blocks[0]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("simulated plan failure"))
    );
    assert!(outcome.blocks[0].plan.is_none());
    assert!(outcome.blocks[1].error.is_none());
    assert!(outcome.blocks[1].plan.is_some());
}

#[test]
fn collects_plan_blocks_for_each_sqlite_statement() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .execute(
            "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);",
            10,
        )
        .unwrap();
    let mut previous = Vec::new();
    let outcome = collect_plan_blocks(
        &session,
        ConnectionKind::Sqlite,
        Dialect::Sqlite,
        "SELECT * FROM users; SELECT * FROM missing_plan_table; SELECT * FROM users;",
        false,
        &mut previous,
    );
    assert_eq!(outcome.blocks.len(), 3);
    assert_eq!(outcome.blocks[0].index, 0);
    assert_eq!(outcome.blocks[1].index, 1);
    assert_eq!(outcome.blocks[2].index, 2);
    assert!(outcome.blocks[0].error.is_none());
    assert!(outcome.blocks[0].plan.is_some());
    assert!(
        outcome.blocks[1]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("missing_plan_table")),
        "{:?}",
        outcome.blocks[1].error
    );
    assert!(outcome.blocks[1].plan.is_none());
    assert!(outcome.blocks[2].error.is_none());
    assert!(outcome.blocks[2].plan.is_some());
    assert!(previous[0].is_some());
    assert!(previous[1].is_none());
    assert!(previous[2].is_some());
    let users_svg = outcome.blocks[2].plan.as_ref().unwrap().to_svg();
    assert!(users_svg.contains("users"));
}

#[test]
fn collects_blocks_for_unsupported_statements_and_continues() {
    let session = SqliteSession::open_in_memory().unwrap();
    let mut previous = Vec::new();
    let outcome = collect_plan_blocks(
        &session,
        ConnectionKind::Sqlite,
        Dialect::Sqlite,
        "PRAGMA table_info(users); SELECT 1;",
        false,
        &mut previous,
    );
    assert_eq!(outcome.blocks.len(), 2);
    assert!(
        outcome.blocks[0]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("PRAGMA")),
        "{:?}",
        outcome.blocks[0].error
    );
    assert!(outcome.blocks[0].plan.is_none());
    assert!(outcome.blocks[1].error.is_none());
    assert!(outcome.blocks[1].plan.is_some());
}

#[test]
fn plan_sql_source_prefers_selection_and_falls_back_to_full_text() {
    assert_eq!(
        plan_sql_source("SELECT 1;\nSELECT 2;", " SELECT 2; "),
        "SELECT 2;"
    );
    assert_eq!(
        plan_sql_source("SELECT 1;\nSELECT 2;", "  \n\t"),
        "SELECT 1;\nSELECT 2;"
    );
    assert_eq!(plan_sql_source("", "SELECT 7;"), "SELECT 7;");
}

#[test]
fn prepare_plan_statements_rejects_empty_comment_only_and_oversized() {
    assert_eq!(
        prepare_plan_statements("   \n\t", Dialect::Sqlite).unwrap_err(),
        "SQL 不能为空"
    );
    assert_eq!(
        prepare_plan_statements("-- only comment\n/* block */", Dialect::Sqlite).unwrap_err(),
        "没有可分析的语句"
    );
    let huge = format!("SELECT '{}';", "a".repeat(1_000_010));
    assert!(
        prepare_plan_statements(&huge, Dialect::Sqlite)
            .unwrap_err()
            .contains("1 MB")
    );
    assert_eq!(
        prepare_plan_statements("SELECT 1;\nGO\nSELECT 2;", Dialect::MsSql).unwrap(),
        vec!["SELECT 1", "SELECT 2"]
    );
    assert_eq!(
        prepare_plan_statements(
            "SELECT * FROM users; SELECT * FROM orders;",
            Dialect::Sqlite
        )
        .unwrap(),
        vec!["SELECT * FROM users", "SELECT * FROM orders"]
    );
}

#[test]
fn actual_plan_unavailable_reason_checks_dialect_and_read_only() {
    assert!(
        actual_plan_unavailable_reason(ConnectionKind::Sqlite, false)
            .is_some_and(|reason| reason.contains("SQLite"))
    );
    assert!(
        actual_plan_unavailable_reason(ConnectionKind::Mysql, true)
            .is_some_and(|reason| reason.contains("只读"))
    );
    assert!(
        actual_plan_unavailable_reason(ConnectionKind::Mssql, true)
            .is_some_and(|reason| reason.contains("只读"))
    );
    assert_eq!(
        actual_plan_unavailable_reason(ConnectionKind::Mysql, false),
        None
    );
    assert_eq!(
        actual_plan_unavailable_reason(ConnectionKind::Mssql, false),
        None
    );
}

#[test]
fn plan_summary_counts_success_and_failure() {
    let mixed = vec![
        sample_plan_block(0, None),
        sample_plan_block(1, Some("boom")),
    ];
    assert_eq!(
        plan_summary_text(&mixed, 12.2),
        "2 条 · 成功 1 · 失败 1 · 12 ms"
    );
    let ok = vec![sample_plan_block(0, None)];
    assert_eq!(plan_summary_text(&ok, 3.0), "1 条 · 成功 1 · 3 ms");
}

fn painted_texts(shape: &egui::Shape, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(text) => out.push(text.galley.text().to_string()),
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                painted_texts(shape, out);
            }
        }
        _ => {}
    }
}

fn egui_id_clash_texts(output: &egui::FullOutput) -> Vec<String> {
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        painted_texts(&clipped.shape, &mut texts);
    }
    texts
        .into_iter()
        .filter(|text| text.contains("use of widget ID") || text.contains("ID clashes"))
        .collect()
}

fn painted_text_items(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::Shape::Text(text) => out.push((
            text.galley.text().to_string(),
            egui::Rect::from_min_size(text.pos, text.galley.size()),
        )),
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                painted_text_items(shape, out);
            }
        }
        _ => {}
    }
}

fn output_text_items(output: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    let mut items = Vec::new();
    for clipped in &output.shapes {
        painted_text_items(&clipped.shape, &mut items);
    }
    items
}

fn rich_ui_plan_xml() -> &'static str {
    r#"<ShowPlanXML><BatchSequence><Batch><Statements>
      <StmtSimple StatementType="SELECT" StatementSubTreeCost="1.0" StatementEstRows="10">
        <QueryPlan DegreeOfParallelism="4">
          <MemoryGrantInfo SerialRequiredMemory="512" SerialDesiredMemory="1024"
                           GrantedMemory="2048" MaxUsedMemory="1024" />
          <QueryTimeStats CpuTime="3" ElapsedTime="8" />
          <MissingIndexes><MissingIndexGroup Impact="83.2">
            <MissingIndex Database="[fanr]" Schema="[dbo]" Table="[orders]">
              <ColumnGroup Usage="EQUALITY"><Column Name="[user_id]" /></ColumnGroup>
              <ColumnGroup Usage="INCLUDE"><Column Name="[total]" /></ColumnGroup>
            </MissingIndex>
          </MissingIndexGroup></MissingIndexes>
          <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join"
                 EstimateRows="5" EstimatedTotalSubtreeCost="1.0" Parallel="1">
            <RelOp NodeId="1" PhysicalOp="Clustered Index Scan" LogicalOp="Index Scan"
                   EstimateRows="4" EstimatedTotalSubtreeCost="0.4" Parallel="1">
              <IndexScan>
                <Object Database="[fanr]" Schema="[dbo]" Table="[users]" Index="[PK_users]" />
              </IndexScan>
              <Predicate><ScalarOperator ScalarString="[users].[name]=(1)" /></Predicate>
              <Warnings><PlanAffectingConvert ConvertIssue="Cardinality Estimate" /></Warnings>
              <RunTimeInformation>
                <RunTimeCountersPerThread Thread="0" ActualRows="5" ActualRowsRead="6"
                                          ActualElapsedms="4" ActualCPUms="2" ActualExecutions="1"
                                          ActualLogicalReads="12" ActualPhysicalReads="3" />
              </RunTimeInformation>
            </RelOp>
            <RelOp NodeId="2" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek"
                   EstimateRows="1" EstimatedTotalSubtreeCost="0.2">
              <IndexScan>
                <Object Database="[fanr]" Schema="[dbo]" Table="[orders]" Index="[IX_orders]" />
              </IndexScan>
            </RelOp>
          </RelOp>
          <WaitStats>
            <Wait WaitType="SOS_SCHEDULER_YIELD" WaitTimeMs="12" WaitCount="3" />
          </WaitStats>
        </QueryPlan>
      </StmtSimple>
    </Statements></Batch></BatchSequence></ShowPlanXML>"#
}

fn install_rich_mssql_plan(app: &mut DbCraftApp, index: usize) {
    let plan = PlanView::from_mssql_showplan_xml(rich_ui_plan_xml()).unwrap();
    let tab = &mut app.tabs[index];
    tab.plan_blocks = vec![PlanBlock {
        index: 0,
        sql: "SELECT u.name FROM dbo.users u JOIN dbo.orders o ON o.user_id = u.id".into(),
        elapsed_ms: 12.0,
        error: None,
        plan: Some(plan),
        collapsed: false,
        notice: None,
    }];
    tab.plan_error = None;
    tab.plan_actual = false;
    tab.plan_elapsed_ms = 12.0;
    tab.plan_search.clear();
    tab.plan_min_cost = 0.0;
    tab.plan_index_notice = None;
}

fn render_plan_frames(
    app: &mut DbCraftApp,
    ctx: &egui::Context,
    index: usize,
    frames: usize,
    width: f32,
    height: f32,
) -> (Vec<(String, egui::Rect)>, Vec<String>) {
    let mut time = 0.0;
    let mut items = Vec::new();
    let mut clashes = Vec::new();
    for _ in 0..frames {
        time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, height),
            )),
            time: Some(time),
            ..Default::default()
        };
        let mut frame = ctx.run_ui(raw, |ui| {
            let tab = &mut app.tabs[index];
            let tokens = Tokens::of(ui.ctx());
            render_plan_inline(ui, tab, &tokens);
        });
        items.extend(output_text_items(&frame));
        clashes.extend(egui_id_clash_texts(&frame));
        frame.textures_delta.clear();
    }
    (items, clashes)
}

#[test]
fn stacked_plan_blocks_render_without_egui_id_clashes() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let index = app.create_tab(connection_id).unwrap();
    app.tabs[index].editor.load(
        "SELECT u.name, o.total FROM users u JOIN orders o ON o.user_id = u.id;\
         SELECT o.total, u.name FROM orders o JOIN users u ON o.user_id = u.id;\
         SELECT * FROM missing_plan_table;",
    );
    app.build_plan(index);
    {
        let tab = &app.tabs[index];
        assert!(tab.plan_error.is_none(), "{:?}", tab.plan_error);
        assert_eq!(tab.plan_blocks.len(), 3);
        assert!(tab.plan_blocks[0].is_ok());
        assert!(tab.plan_blocks[1].is_ok());
        assert!(tab.plan_blocks[2].plan.is_none());
        assert!(
            tab.plan_blocks[0].plan.as_ref().unwrap().node_count() > 1,
            "tree view needs a multi-node plan to exercise nested headers"
        );
    }

    let mut time = 0.0;
    for mode in [
        PlanMode::Graph,
        PlanMode::Tree,
        PlanMode::Raw,
        PlanMode::Table,
    ] {
        app.tabs[index].plan_view_mode = mode;
        for _ in 0..2 {
            time += 1.0 / 60.0;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 800.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut frame = ctx.run_ui(raw, |ui| {
                let tab = &mut app.tabs[index];
                let tokens = Tokens::of(ui.ctx());
                render_plan_inline(ui, tab, &tokens);
            });
            let clashes = egui_id_clash_texts(&frame);
            frame.textures_delta.clear();
            assert!(
                clashes.is_empty(),
                "mode {mode:?} rendered duplicate egui widget IDs: {clashes:?}"
            );
        }
    }

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn builds_and_renders_stacked_plan_blocks_in_app() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let index = app.create_tab(connection_id).unwrap();
    app.tabs[index].editor.load(
        "SELECT * FROM users; SELECT * FROM missing_plan_table; SELECT * FROM orders;",
    );
    app.build_plan(index);
    {
        let tab = &app.tabs[index];
        assert!(tab.plan_error.is_none(), "{:?}", tab.plan_error);
        assert_eq!(tab.plan_blocks.len(), 3);
        assert!(tab.plan_blocks[0].is_ok());
        assert!(
            tab.plan_blocks[1]
                .error
                .as_deref()
                .is_some_and(|error| error.contains("missing_plan_table")),
            "{:?}",
            tab.plan_blocks[1].error
        );
        assert!(tab.plan_blocks[1].plan.is_none());
        assert!(tab.plan_blocks[2].is_ok());
        assert!(
            tab.plan_blocks[0]
                .plan
                .as_ref()
                .unwrap()
                .to_svg()
                .contains("users")
        );
        assert!(
            tab.plan_blocks[2]
                .plan
                .as_ref()
                .unwrap()
                .to_svg()
                .contains("orders")
        );
    }

    let mut time = 0.0;
    let mut labels: Vec<String> = Vec::new();
    for _ in 0..2 {
        time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 800.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        let mut frame = ctx.run_ui(raw, |ui| {
            let tab = &mut app.tabs[index];
            let tokens = Tokens::of(ui.ctx());
            render_plan_inline(ui, tab, &tokens);
        });
        if labels.is_empty()
            && let Some(update) = frame.platform_output.accesskit_update.as_ref()
        {
            labels.extend(
                update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| node.label().map(str::to_string)),
            );
        }
        frame.textures_delta.clear();
    }
    assert_eq!(
        labels
            .iter()
            .filter(|label| label.as_str() == "导出 SVG")
            .count(),
        2,
        "successful plan blocks should expose an SVG export action: {labels:?}"
    );
    assert!(labels.iter().any(|label| label == "图形"));
    assert!(labels.iter().any(|label| label == "原始"));
    assert!(labels.iter().any(|label| label == "表格"));

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn renders_plan_summary_parallel_badge_search_count_and_missing_indexes() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let index = app.create_tab(connection_id).unwrap();
    install_rich_mssql_plan(&mut app, index);
    app.tabs[index].plan_search = "users".into();
    app.tabs[index].plan_view_mode = PlanMode::Graph;
    let (items, clashes) = render_plan_frames(&mut app, &ctx, index, 2, 1280.0, 900.0);
    assert!(clashes.is_empty(), "{clashes:?}");
    let texts: Vec<&str> = items.iter().map(|(text, _)| text.as_str()).collect();
    for expected in [
        "总代价",
        "1.0",
        "并行计划",
        "是",
        "警告",
        "缺失索引",
        "1 个匹配",
        "并行 ×4",
        "缺失索引建议 (1)",
        "影响 83.2%",
        "图形",
        "树",
        "原始",
        "表格",
    ] {
        assert!(
            texts.iter().any(|text| *text == expected || text.contains(expected)),
            "missing painted text {expected:?}; painted={:?}",
            texts.iter().take(100).collect::<Vec<_>>()
        );
    }
    assert!(
        texts.iter().any(|text| text.contains("EQUALITY: user_id")),
        "missing index column groups should include equality columns"
    );
    assert!(
        texts.iter().any(|text| text.contains("INCLUDE: total")),
        "missing index column groups should include INCLUDE columns"
    );
    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn renders_tree_rows_with_logical_object_cost_rows_and_warning_badge() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let index = app.create_tab(connection_id).unwrap();
    install_rich_mssql_plan(&mut app, index);
    app.tabs[index].plan_view_mode = PlanMode::Tree;
    app.tabs[index].plan_search = "users".into();
    let (items, clashes) = render_plan_frames(&mut app, &ctx, index, 2, 1280.0, 900.0);
    assert!(clashes.is_empty(), "{clashes:?}");
    let texts: Vec<&str> = items.iter().map(|(text, _)| text.as_str()).collect();
    for expected in [
        "Nested Loops",
        "Inner Join",
        "Clustered Index Scan",
        "Index Scan",
        "dbo.users.PK_users",
        "40%",
        "5 行",
        "!",
        "1 个匹配",
    ] {
        assert!(
            texts.iter().any(|text| *text == expected || text.contains(expected)),
            "missing tree text {expected:?}; painted={:?}",
            texts.iter().take(120).collect::<Vec<_>>()
        );
    }
    assert!(
        !texts.iter().any(|text| text.contains("dbo.orders.IX_orders")),
        "non-matching tree branch should be filtered out by search"
    );
    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn renders_selected_node_detail_panel_with_structured_fields() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let index = app.create_tab(connection_id).unwrap();
    install_rich_mssql_plan(&mut app, index);
    assert!(
        app.tabs[index].plan_blocks[0]
            .plan
            .as_mut()
            .unwrap()
            .select_node_by_operation("Clustered Index Scan")
    );
    app.tabs[index].plan_view_mode = PlanMode::Graph;
    let (items, clashes) = render_plan_frames(&mut app, &ctx, index, 2, 1280.0, 900.0);
    assert!(clashes.is_empty(), "{clashes:?}");
    let texts: Vec<&str> = items.iter().map(|(text, _)| text.as_str()).collect();
    for expected in [
        "节点详情",
        "Clustered Index Scan",
        "Index Scan",
        "dbo.users.PK_users",
        "行数",
        "估算代价",
        "0.400000",
        "占比",
        "40%",
        "实际耗时",
        "4 ms",
        "并行执行",
        "隐式转换影响计划",
        "实际行数",
        "实际逻辑读",
        "✕",
    ] {
        assert!(
            texts.iter().any(|text| *text == expected || text.contains(expected)),
            "missing node detail text {expected:?}; painted={:?}",
            texts.iter().take(140).collect::<Vec<_>>()
        );
    }
    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn renders_graph_nodes_with_compact_cards_and_bounded_height() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let index = app.create_tab(connection_id).unwrap();
    install_rich_mssql_plan(&mut app, index);
    app.tabs[index].plan_view_mode = PlanMode::Graph;
    let (items, clashes) = render_plan_frames(&mut app, &ctx, index, 2, 1280.0, 900.0);
    assert!(clashes.is_empty(), "{clashes:?}");
    let texts: Vec<&str> = items.iter().map(|(text, _)| text.as_str()).collect();
    for expected in [
        "SELECT",
        "SQL",
        "0%",
        "10 行",
        "Nested Loops",
        "Inner Join",
        "Clustered Index Scan",
        "dbo.users.PK_users",
        "Clustered Index Seek",
        "dbo.orders.IX_orders",
        "40%",
        "20%",
        "5 行",
        "1 行",
        "L0",
        "L1",
        "L2",
    ] {
        assert!(
            texts.iter().any(|text| *text == expected || text.contains(expected)),
            "missing graph card text {expected:?}; painted={:?}",
            texts.iter().take(180).collect::<Vec<_>>()
        );
    }
    assert!(
        !texts
            .iter()
            .any(|text| text.to_ascii_lowercase().contains("predicate:")),
        "graph node cards should not dump raw multi-line detail"
    );
    let hint_rect = items
        .iter()
        .find(|(text, _)| text.starts_with("Ctrl + 滚轮缩放"))
        .map(|(_, rect)| *rect)
        .expect("graph hint should be painted");
    let node_texts = [
        "SELECT",
        "SQL",
        "0%",
        "10 行",
        "Nested Loops",
        "Inner Join",
        "Clustered Index Scan",
        "dbo.users.PK_users",
        "Clustered Index Seek",
        "dbo.orders.IX_orders",
        "40%",
        "20%",
        "5 行",
        "1 行",
        "L0",
        "L1",
        "L2",
    ];
    let rects: Vec<egui::Rect> = items
        .iter()
        .filter(|(text, rect)| {
            node_texts.contains(&text.as_str()) && rect.top() > hint_rect.bottom()
        })
        .map(|(_, rect)| *rect)
        .collect();
    assert!(rects.len() >= 12, "node card texts should be painted");
    assert!(
        items
            .iter()
            .any(|(text, rect)| text == "SELECT" && rect.top() > hint_rect.bottom()),
        "SELECT statement root node must be painted inside the graph viewport"
    );
    assert!(
        items
            .iter()
            .any(|(text, rect)| text == "0%" && rect.top() > hint_rect.bottom()),
        "SELECT root cost percentage should be painted inside the graph viewport"
    );
    assert!(
        items
            .iter()
            .any(|(text, rect)| text == "SQL" && rect.top() > hint_rect.bottom()),
        "SELECT root op chip should be painted inside the graph viewport"
    );
    let min_y = rects
        .iter()
        .map(|rect| rect.top())
        .fold(f32::INFINITY, f32::min);
    let max_y = rects
        .iter()
        .map(|rect| rect.bottom())
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_y - min_y <= 420.0,
        "graph nodes should fit the bounded viewport: y range {min_y}..{max_y}"
    );
    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn plain_wheel_over_graph_scrolls_plan_list_without_panning_graph() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let index = app.create_tab(connection_id).unwrap();
    install_rich_mssql_plan(&mut app, index);
    app.tabs[index].plan_view_mode = PlanMode::Graph;

    let mut time = 0.0;
    let render = |app: &mut DbCraftApp,
                      events: Vec<egui::Event>,
                      time: &mut f64|
     -> Vec<(String, egui::Rect)> {
        *time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 650.0),
            )),
            time: Some(*time),
            events,
            ..Default::default()
        };
        let mut frame = ctx.run_ui(raw, |ui| {
            let tab = &mut app.tabs[index];
            let tokens = Tokens::of(ui.ctx());
            render_plan_inline(ui, tab, &tokens);
        });
        let items = output_text_items(&frame);
        assert!(egui_id_clash_texts(&frame).is_empty());
        frame.textures_delta.clear();
        items
    };

    let _ = render(&mut app, Vec::new(), &mut time);
    let _ = render(&mut app, Vec::new(), &mut time);
    let items = render(&mut app, Vec::new(), &mut time);
    let hint_of = |items: &[(String, egui::Rect)]| {
        items
            .iter()
            .find(|(text, _)| text.starts_with("Ctrl + 滚轮缩放"))
            .map(|(_, rect)| *rect)
    };
    let text_below = |items: &[(String, egui::Rect)], needle: &str, min_y: f32| {
        items
            .iter()
            .find(|(text, rect)| text == needle && rect.top() > min_y)
            .map(|(_, rect)| *rect)
    };

    let before_hint = hint_of(&items).expect("graph hint before wheel");
    let before_select =
        text_below(&items, "SELECT", before_hint.bottom()).expect("SELECT node below hint");
    let before_relative = before_select.top() - before_hint.top();
    let pointer = egui::pos2(300.0, before_hint.bottom() + 80.0);

    // Plain wheel: outer plan list scrolls; Snarl graph must not pan.
    let plain_wheel = vec![
        egui::Event::PointerMoved(pointer),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -2.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let _ = render(&mut app, plain_wheel, &mut time);
    let mut after_items = Vec::new();
    let mut previous_hint_top: Option<f32> = None;
    let mut stable_frames = 0usize;
    for _ in 0..120 {
        after_items = render(&mut app, Vec::new(), &mut time);
        let Some(hint) = hint_of(&after_items) else {
            continue;
        };
        if previous_hint_top
            .is_some_and(|previous| (hint.top() - previous).abs() < 0.01)
        {
            stable_frames += 1;
            if stable_frames >= 3 {
                break;
            }
        } else {
            stable_frames = 0;
        }
        previous_hint_top = Some(hint.top());
    }
    let after_hint = hint_of(&after_items).expect("graph hint after wheel");
    let after_select = text_below(&after_items, "SELECT", after_hint.bottom())
        .expect("SELECT node still painted after scroll");
    let after_relative = after_select.top() - after_hint.top();
    assert!(
        (after_hint.top() - before_hint.top()).abs() > 0.5,
        "plain wheel over graph should scroll the outer plan list: before={before_hint:?} after={after_hint:?}"
    );
    assert!(
        (after_relative - before_relative).abs() < 1.0,
        "plain wheel must not pan the graph: before_rel={before_relative} after_rel={after_relative}"
    );

    // Ctrl + wheel: graph zooms; outer plan list stays still.
    let before_zoom_hint = hint_of(&after_items).expect("graph hint before zoom");
    let before_zoom_select =
        text_below(&after_items, "SELECT", before_zoom_hint.bottom()).unwrap();
    let before_zoom_join =
        text_below(&after_items, "Nested Loops", before_zoom_hint.bottom()).unwrap();
    let before_distance = (before_zoom_join.left() - before_zoom_select.left()).abs();
    let zoom_pointer = egui::pos2(300.0, before_zoom_hint.bottom() + 80.0);
    let ctrl_wheel = vec![
        egui::Event::PointerMoved(zoom_pointer),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 80.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::CTRL,
        },
    ];
    let _ = render(&mut app, ctrl_wheel, &mut time);
    let mut zoomed_items = Vec::new();
    for _ in 0..20 {
        zoomed_items = render(&mut app, Vec::new(), &mut time);
    }
    let zoomed_hint = hint_of(&zoomed_items).expect("graph hint after zoom");
    let zoomed_select =
        text_below(&zoomed_items, "SELECT", zoomed_hint.bottom()).unwrap();
    let zoomed_join =
        text_below(&zoomed_items, "Nested Loops", zoomed_hint.bottom()).unwrap();
    let zoomed_distance = (zoomed_join.left() - zoomed_select.left()).abs();
    assert!(
        (zoomed_hint.top() - before_zoom_hint.top()).abs() < 1.0,
        "Ctrl + wheel should not scroll the outer plan list"
    );
    assert!(
        (zoomed_distance - before_distance).abs() > 0.5,
        "Ctrl + wheel should zoom the graph: before={before_distance} after={zoomed_distance}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn completion_usage_counts_history_words_and_ignores_strings() {
    let mut history = HistoryStore::default();
    history.add("SELECT * FROM users WHERE name = 'orders'", 1, true);
    history.add("select id from orders", 1, true);
    let usage = completion_usage(&history);
    assert_eq!(usage.get("users"), Some(&3));
    assert_eq!(usage.get("orders"), Some(&3));
    assert_eq!(usage.get("select"), Some(&6));
}

#[test]
fn remembers_collapsed_tree_nodes() {
    let mut nodes = Vec::new();
    assert!(collapsing_is_open(&nodes, "connection:1", true));
    assert!(!collapsing_is_open(&nodes, "database:1:sales", false));
    assert!(record_collapsing_click(&mut nodes, "connection:1", true));
    assert!(!collapsing_is_open(&nodes, "connection:1", true));
    assert!(nodes.contains(&"-connection:1".to_string()));
    assert!(record_collapsing_click(&mut nodes, "connection:1", true));
    assert!(collapsing_is_open(&nodes, "connection:1", true));
    assert!(nodes.contains(&"+connection:1".to_string()));
    assert!(!nodes.contains(&"-connection:1".to_string()));
    assert!(record_collapsing_click(&mut nodes, "database:1:sales", false));
    assert!(collapsing_is_open(&nodes, "database:1:sales", false));
    assert!(nodes.contains(&"+database:1:sales".to_string()));
}

#[test]
fn filters_object_search_matches_by_name_detail_and_connection() {
    let profile = profile(1, "本地", None);
    let mut matches = Vec::new();
    push_object_match(
        &mut matches,
        &profile,
        "orders",
        "dbo.orders".into(),
        "表 · 3 列".into(),
        SearchTarget::Table(TableRef {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "orders".into(),
        }),
    );
    assert_eq!(matches.len(), 1);

    push_object_match(
        &mut matches,
        &profile,
        "触发器",
        "dbo.users.trg_users".into(),
        "触发器 · AFTER INSERT".into(),
        SearchTarget::Trigger(
            TableRef {
                database: Some("fanr".into()),
                schema: Some("dbo".into()),
                name: "users".into(),
            },
            "trg_users".into(),
        ),
    );
    assert_eq!(matches.len(), 2);

    push_object_match(
        &mut matches,
        &profile,
        "zzz",
        "dbo.users".into(),
        "表 · 1 列".into(),
        SearchTarget::Table(TableRef {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
        }),
    );
    assert_eq!(matches.len(), 2);
}

#[test]
fn builds_index_sql_for_each_dialect() {
    let columns = vec!["name".to_string(), "created_at".to_string()];
    let sqlite = create_index_sql(
        ConnectionKind::Sqlite,
        None,
        None,
        "users",
        "idx_users_name",
        &columns,
        true,
    )
    .unwrap();
    assert_eq!(
        sqlite,
        "CREATE UNIQUE INDEX \"idx_users_name\" ON \"users\" (\"name\", \"created_at\");"
    );
    let mysql = create_index_sql(
        ConnectionKind::Mysql,
        Some("dbcraft_test"),
        None,
        "users",
        "idx_users_name",
        &columns,
        false,
    )
    .unwrap();
    assert_eq!(
        mysql,
        "CREATE INDEX `idx_users_name` ON `dbcraft_test`.`users` (`name`, `created_at`);"
    );
    let mssql = create_index_sql(
        ConnectionKind::Mssql,
        Some("dbo"),
        None,
        "users",
        "idx_users_name",
        &columns,
        true,
    )
    .unwrap();
    assert_eq!(
        mssql,
        "CREATE UNIQUE INDEX [idx_users_name] ON [dbo].[users] ([name], [created_at]);"
    );
    let filtered = create_index_sql_with_options(
        ConnectionKind::Mssql,
        Some("fanr"),
        Some("dbo"),
        "orders",
        "ix_orders_active",
        &["user_id".into()],
        false,
        &["total".into(), "created_at".into()],
        Some("status = 1"),
    )
    .unwrap();
    assert_eq!(
        filtered,
        "CREATE INDEX [ix_orders_active] ON [fanr].[dbo].[orders] ([user_id]) INCLUDE ([total], [created_at]) WHERE status = 1;"
    );
    let mysql_ignores_options = create_index_sql_with_options(
        ConnectionKind::Mysql,
        Some("db"),
        None,
        "orders",
        "ix_orders",
        &["user_id".into()],
        false,
        &["total".into()],
        Some("status = 1"),
    )
    .unwrap();
    assert_eq!(
        mysql_ignores_options,
        "CREATE INDEX `ix_orders` ON `db`.`orders` (`user_id`);"
    );
    assert!(create_index_sql(ConnectionKind::Sqlite, None,
        None, "users", "", &columns, false).is_err());
    assert!(create_index_sql(ConnectionKind::Sqlite, None,
        None, "users", "idx", &[], false).is_err());
}

#[test]
fn builds_drop_index_sql_for_each_dialect() {
    assert_eq!(
        drop_index_sql(ConnectionKind::Sqlite, None,
            None, "users", "idx"),
        "DROP INDEX IF EXISTS \"idx\";"
    );
    assert_eq!(
        drop_index_sql(ConnectionKind::Mysql, Some("db"),
            None, "users", "idx"),
        "DROP INDEX `idx` ON `db`.`users`;"
    );
    assert_eq!(
        drop_index_sql(ConnectionKind::Mssql, Some("dbo"),
            None, "users", "idx"),
        "DROP INDEX IF EXISTS [idx] ON [dbo].[users];"
    );
}

#[test]
fn creates_and_drops_sqlite_indexes() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);",
            )?;
            Ok(())
        })
        .unwrap();
    let create = create_index_sql(
        ConnectionKind::Sqlite,
        None,
        None,
        "users",
        "idx_users_name",
        &["name".into()],
        true,
    )
    .unwrap();
    session.execute(&create, 10).unwrap();
    let listed = session.execute("PRAGMA index_list(users)", 10).unwrap();
    assert!(listed.rows.iter().any(|row| {
        row.get(1) == Some(&DbValue::Text("idx_users_name".into()))
    }));

    let drop = drop_index_sql(ConnectionKind::Sqlite, None,
        None, "users", "idx_users_name");
    session.execute(&drop, 10).unwrap();
    let listed = session.execute("PRAGMA index_list(users)", 10).unwrap();
    assert!(!listed.rows.iter().any(|row| {
        row.get(1) == Some(&DbValue::Text("idx_users_name".into()))
    }));
}

#[test]
fn builds_add_and_drop_column_sql() {
    assert_eq!(
        add_column_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "age",
            "INTEGER",
            true,
            "0"
        )
        .unwrap(),
        "ALTER TABLE \"users\" ADD COLUMN \"age\" INTEGER NOT NULL DEFAULT 0;"
    );
    assert_eq!(
        add_column_sql(
            ConnectionKind::Mysql,
            Some("db"),
            None,
            "users",
            "age",
            "INT",
            false,
            ""
        )
        .unwrap(),
        "ALTER TABLE `db`.`users` ADD COLUMN `age` INT;"
    );
    assert_eq!(
        add_column_sql(
            ConnectionKind::Mssql,
            Some("dbo"),
            None,
            "users",
            "age",
            "INT",
            false,
            ""
        )
        .unwrap(),
        "ALTER TABLE [dbo].[users] ADD [age] INT;"
    );
    assert!(add_column_sql(
        ConnectionKind::Sqlite,
        None,
        None,
        "users",
        "",
        "INT",
        false,
        ""
    )
    .is_err());
    assert!(add_column_sql(
        ConnectionKind::Sqlite,
        None,
        None,
        "users",
        "age",
        "",
        false,
        ""
    )
    .is_err());

    assert_eq!(
        drop_column_sql(ConnectionKind::Sqlite, None,
            None, "users", "age"),
        "ALTER TABLE \"users\" DROP COLUMN \"age\";"
    );
    assert_eq!(
        drop_column_sql(ConnectionKind::Mysql, Some("db"),
            None, "users", "age"),
        "ALTER TABLE `db`.`users` DROP COLUMN `age`;"
    );
    assert_eq!(
        drop_column_sql(ConnectionKind::Mssql, Some("dbo"),
            None, "users", "age"),
        "ALTER TABLE [dbo].[users] DROP COLUMN [age];"
    );
}

#[test]
fn builds_rename_column_sql() {
    assert_eq!(
        rename_column_sql(ConnectionKind::Sqlite, None,
            None, "users", "old", "new").unwrap(),
        "ALTER TABLE \"users\" RENAME COLUMN \"old\" TO \"new\";"
    );
    assert_eq!(
        rename_column_sql(ConnectionKind::Mysql, Some("db"),
            None, "users", "old", "new").unwrap(),
        "ALTER TABLE `db`.`users` RENAME COLUMN `old` TO `new`;"
    );
    assert_eq!(
        rename_column_sql(ConnectionKind::Mssql, None,
            Some("dbo"), "users", "old", "new").unwrap(),
        "EXEC sp_rename N'[dbo].[users].[old]', N'new', N'COLUMN';"
    );
    assert!(rename_column_sql(ConnectionKind::Sqlite, None,
        None, "users", "old", "").is_err());
}

#[test]
fn builds_rename_table_sql() {
    assert_eq!(
        rename_table_sql(ConnectionKind::Sqlite, None, None, "users", "members").unwrap(),
        "ALTER TABLE \"users\" RENAME TO \"members\";"
    );
    assert_eq!(
        rename_table_sql(ConnectionKind::Mysql, Some("db"), None, "users", "members").unwrap(),
        "RENAME TABLE `db`.`users` TO `db`.`members`;"
    );
    assert_eq!(
        rename_table_sql(ConnectionKind::Mssql, None, Some("dbo"), "users", "members")
            .unwrap(),
        "EXEC sp_rename N'[dbo].[users]', N'members', N'OBJECT';"
    );
    assert!(rename_table_sql(ConnectionKind::Sqlite, None, None, "users", "").is_err());
    assert!(rename_table_sql(ConnectionKind::Sqlite, None, None, "users", "USERS").is_err());
}

#[test]
fn builds_truncate_table_sql() {
    assert_eq!(
        truncate_table_sql(ConnectionKind::Sqlite, None, None, "users"),
        "DELETE FROM \"users\";"
    );
    assert_eq!(
        truncate_table_sql(ConnectionKind::Mysql, Some("db"), None, "users"),
        "TRUNCATE TABLE `db`.`users`;"
    );
    assert_eq!(
        truncate_table_sql(ConnectionKind::Mssql, None, Some("dbo"), "users"),
        "TRUNCATE TABLE [dbo].[users];"
    );
}

#[test]
fn quotes_mssql_three_part_names() {
    assert_eq!(
        quote_qualified_table(
            ConnectionKind::Mssql,
            Some("fanr"),
            Some("dbo"),
            "users"
        ),
        "[fanr].[dbo].[users]"
    );
    assert_eq!(
        quote_qualified_table(ConnectionKind::Mssql, Some("fanr"), None, "users"),
        "[fanr].[users]"
    );
    let table = TableRef {
        database: Some("fanr".into()),
        schema: Some("dbo".into()),
        name: "users".into(),
    };
    assert_eq!(table.label(), "fanr.dbo.users");
}

#[test]
fn builds_server_configs_from_saved_profiles() {
    let mut mysql = profile(1, "mysql", None);
    mysql.kind = ConnectionKind::Mysql;
    mysql.target = "db.example:3307".into();
    mysql.user = Some("app_user".into());
    mysql.database = Some("shop".into());
    mysql.tls = true;
    match server_config_from_profile(&mysql, "pw".into()).unwrap() {
        ServerConfig::Mysql(config) => {
            assert_eq!(config.host, "db.example");
            assert_eq!(config.port, 3307);
            assert_eq!(config.user, "app_user");
            assert_eq!(config.password, "pw");
            assert_eq!(config.database.as_deref(), Some("shop"));
            assert!(config.tls);
        }
        ServerConfig::Mssql(_) => panic!("expected MySQL config"),
    }

    let mut mssql = profile(2, "mssql", None);
    mssql.kind = ConnectionKind::Mssql;
    mssql.target = "db.example:1433".into();
    mssql.database = Some("fanr".into());
    mssql.instance = Some("SQLEXPRESS".into());
    match server_config_from_profile(&mssql, "pw".into()).unwrap() {
        ServerConfig::Mssql(config) => {
            assert_eq!(config.host, "db.example");
            assert_eq!(config.port, 1433);
            assert_eq!(config.user, "sa");
            assert_eq!(config.database.as_deref(), Some("fanr"));
            assert_eq!(config.instance.as_deref(), Some("SQLEXPRESS"));
        }
        ServerConfig::Mysql(_) => panic!("expected MSSQL config"),
    }

    let sqlite = profile(3, "sqlite", None);
    assert!(server_config_from_profile(&sqlite, "pw".into()).is_none());
}

#[test]
fn parses_use_statements() {
    assert_eq!(parse_use_database("USE [fanr];"), Some("fanr".into()));
    assert_eq!(parse_use_database("  use `db`"), Some("db".into()));
    assert_eq!(parse_use_database("USE \"my db\""), Some("my db".into()));
    assert_eq!(parse_use_database("USE fanr"), Some("fanr".into()));
    assert_eq!(parse_use_database("SELECT 1"), None);
    assert_eq!(parse_use_database("user"), None);
    assert_eq!(parse_use_database("USE "), None);
}

#[test]
fn labels_named_instances_without_the_ignored_port() {
    let mut mssql = profile(1, "mssql", None);
    mssql.kind = ConnectionKind::Mssql;
    mssql.target = "db.example:1433".into();
    mssql.instance = Some("SQLEXPRESS".into());
    assert_eq!(connection_target_label(&mssql), "db.example\\SQLEXPRESS");
    mssql.instance = None;
    assert_eq!(connection_target_label(&mssql), "db.example:1433");
    let sqlite = profile(2, "sqlite", None);
    assert_eq!(connection_target_label(&sqlite), "sqlite.db");
}

fn table_meta(database: &str, schema: Option<&str>, name: &str, columns: &[(&str, &str)]) -> TableMeta {
    TableMeta {
        database: Some(database.into()),
        schema: schema.map(str::to_string),
        name: name.into(),
        comment: None,
        columns: columns
            .iter()
            .map(|(name, data_type)| ColumnMeta {
                name: (*name).into(),
                data_type: (*data_type).into(),
                primary_key: false,
                not_null: false,
                auto_increment: false,
                default_value: None,
                computed: None,
                comment: None,
                collation: None,
                persisted: false,
            })
            .collect(),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        check_constraints: Vec::new(),
        triggers: Vec::new(),
        partitions: Vec::new(),
    }
}

#[test]
fn resolves_definition_targets() {
    let mut metadata = Metadata {
        current_database: Some("db".into()),
        ..Metadata::default()
    };
    metadata
        .tables
        .push(table_meta("other", None, "users", &[("id", "bigint")]));
    metadata
        .tables
        .push(table_meta("db", None, "users", &[("id", "bigint")]));
    metadata
        .tables
        .push(table_meta("other", None, "orders", &[("amount", "decimal")]));
    metadata.routines.push(RoutineMeta {
        database: Some("db".into()),
        schema: None,
        name: "fn_double".into(),
        kind: RoutineKind::Function,
        table_valued: false,
    });

    let kind = ConnectionKind::Mssql;
    match find_definition(&metadata, kind, &["users".into()], None) {
        Some(DefinitionTarget::Table(table)) => {
            assert_eq!(table.database.as_deref(), Some("db"));
        }
        _ => panic!("users should resolve to the current database table"),
    }
    match find_definition(&metadata, kind, &["amount".into()], None) {
        Some(DefinitionTarget::Table(table)) => assert_eq!(table.name, "orders"),
        _ => panic!("a unique column should resolve to its table"),
    }
    match find_definition(&metadata, kind, &["fn_double".into()], None) {
        Some(DefinitionTarget::Routine(routine)) => {
            assert_eq!(routine.kind, RoutineKind::Function);
            assert_eq!(routine.database.as_deref(), Some("db"));
        }
        _ => panic!("fn_double should resolve to a routine"),
    }
    assert!(find_definition(&metadata, kind, &["missing".into()], None).is_none());
}

#[test]
fn parses_qualified_definition_targets_with_context() {
    let text = "exec dbo.sp_aaa";
    let (parts, hint) = definition_target_at(text, Pos::new(0, text.len())).unwrap();
    assert_eq!(parts, vec!["dbo", "sp_aaa"]);
    assert_eq!(hint, Some(DefinitionHint::Routine));

    let quoted = "SELECT * FROM [fanr].[dbo].[v_orders]";
    let (parts, hint) =
        definition_target_at(quoted, Pos::new(0, quoted.len())).unwrap();
    assert_eq!(parts, vec!["fanr", "dbo", "v_orders"]);
    assert_eq!(hint, Some(DefinitionHint::Relation));

    let call = "SELECT dbo.fn_double(1)";
    let (parts, hint) = definition_target_at(call, Pos::new(0, 16)).unwrap();
    assert_eq!(parts, vec!["dbo", "fn_double"]);
    assert_eq!(hint, Some(DefinitionHint::Function));

    assert!(definition_target_at("SELECT @p1", Pos::new(0, 10)).is_none());
    assert!(definition_target_at("SELECT 'users'", Pos::new(0, 10)).is_none());
}

#[test]
fn exec_prefers_routine_over_same_named_table() {
    let metadata = Metadata {
        current_database: Some("fanr".into()),
        current_schema: Some("dbo".into()),
        tables: vec![table_meta("fanr", Some("dbo"), "sp_aaa", &[("id", "int")])],
        routines: vec![RoutineMeta {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "sp_aaa".into(),
            kind: RoutineKind::Procedure,
            table_valued: false,
        }],
        ..Metadata::default()
    };
    let parts = vec!["dbo".to_string(), "sp_aaa".to_string()];
    match find_definition(
        &metadata,
        ConnectionKind::Mssql,
        &parts,
        Some(DefinitionHint::Routine),
    ) {
        Some(DefinitionTarget::Routine(routine)) => {
            assert_eq!(routine.name, "sp_aaa");
            assert_eq!(routine.kind, RoutineKind::Procedure);
            assert_eq!(routine.database.as_deref(), Some("fanr"));
            assert_eq!(routine.schema.as_deref(), Some("dbo"));
        }
        _ => panic!("EXEC dbo.sp_aaa must resolve to the procedure"),
    }
}

#[test]
fn renames_and_truncates_sqlite_tables() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                 INSERT INTO users (name) VALUES ('a');",
            )?;
            Ok(())
        })
        .unwrap();
    let sql = rename_table_sql(ConnectionKind::Sqlite, None, None, "users", "members")
        .unwrap();
    session.execute(&sql, 10).unwrap();
    let rows = session.execute("SELECT name FROM members", 10).unwrap();
    assert_eq!(rows.rows[0][0], DbValue::Text("a".into()));

    let sql = truncate_table_sql(ConnectionKind::Sqlite, None, None, "members");
    session.execute(&sql, 10).unwrap();
    let rows = session.execute("SELECT COUNT(*) FROM members", 10).unwrap();
    assert_eq!(rows.rows[0][0], DbValue::Integer(0));
    let info = session.execute("PRAGMA table_info(members)", 10).unwrap();
    assert_eq!(info.rows.len(), 2);
}

#[test]
fn extracts_and_updates_view_definitions() {
    assert_eq!(
        view_select_body("CREATE VIEW v AS SELECT a AS b FROM t").as_deref(),
        Some("SELECT a AS b FROM t")
    );
    assert_eq!(
        view_select_body(
            "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER VIEW `v` AS select 1"
        )
        .as_deref(),
        Some("select 1")
    );
    assert_eq!(
        view_select_body(
            "CREATE VIEW [dbo].[v] WITH SCHEMABINDING AS SELECT CASE WHEN 1 THEN 'AS' END"
        )
        .as_deref(),
        Some("SELECT CASE WHEN 1 THEN 'AS' END")
    );
    assert!(view_select_body("SELECT 1").is_none());

    assert_eq!(
        update_view_sql(ConnectionKind::Sqlite, None, None, "v", "SELECT 2").unwrap(),
        "DROP VIEW IF EXISTS \"v\";\nCREATE VIEW \"v\" AS\nSELECT 2;"
    );
    assert_eq!(
        update_view_sql(ConnectionKind::Mysql, Some("db"), None, "v", "SELECT 2").unwrap(),
        "CREATE OR REPLACE VIEW `db`.`v` AS\nSELECT 2;"
    );
    assert_eq!(
        update_view_sql(
            ConnectionKind::Mssql,
            Some("fanr"),
            Some("dbo"),
            "v",
            "SELECT 2"
        )
        .unwrap(),
        "CREATE OR ALTER VIEW [dbo].[v] AS\nSELECT 2;"
    );
    assert!(update_view_sql(ConnectionKind::Sqlite, None, None, "v", " ").is_err());
}

#[test]
fn updates_sqlite_view_in_a_transaction() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .execute("CREATE TABLE t (id INTEGER)", 10)
        .unwrap();
    session
        .execute("CREATE VIEW v AS SELECT id FROM t", 10)
        .unwrap();
    let sql = update_view_sql(
        ConnectionKind::Sqlite,
        None,
        None,
        "v",
        "SELECT id + 1 AS id FROM t",
    )
    .unwrap();
    session
        .with_connection(|connection| {
            let transaction = connection.unchecked_transaction()?;
            transaction.execute_batch(&sql)?;
            transaction.commit()?;
            Ok(())
        })
        .unwrap();
    let rows = session
        .execute(
            "SELECT sql FROM sqlite_schema WHERE type = 'view' AND name = 'v'",
            10,
        )
        .unwrap();
    let definition = rows.rows[0][0].display();
    assert!(definition.contains("id + 1"));
}

#[test]
fn builds_table_comment_sql() {
    assert_eq!(
        table_comment_sql(ConnectionKind::Mysql, Some("db"),
            None, "users", "hello").unwrap(),
        "ALTER TABLE `db`.`users` COMMENT = 'hello';"
    );
    assert!(
        table_comment_sql(ConnectionKind::Sqlite, None,
            None, "users", "hello").is_err()
    );

    let add = table_comment_sql(ConnectionKind::Mssql, Some("dbo"),
        None, "users", "hello").unwrap();
    assert!(add.contains("sp_updateextendedproperty"));
    assert!(add.contains("sp_addextendedproperty"));
    assert!(add.contains("OBJECT_ID(N'[dbo].[users]')"));
    assert!(add.contains("@value=N'hello'"));

    let drop = table_comment_sql(ConnectionKind::Mssql, Some("dbo"),
        None, "users", "").unwrap();
    assert!(drop.contains("sp_dropextendedproperty"));
    assert!(!drop.contains("sp_addextendedproperty"));
}

#[test]
fn builds_foreign_key_sql() {
    let columns = vec!["user_id".to_string()];
    let referenced = vec!["id".to_string()];
    assert_eq!(
        add_foreign_key_sql(
            ConnectionKind::Mysql,
            Some("db"),
            None,
            "orders",
            &ForeignKeySpec {
                name: "fk_user",
                columns: &columns,
                referenced_table: "users",
                referenced_columns: &referenced,
                on_delete: "CASCADE",
                on_update: "NO ACTION",
            },
        )
        .unwrap(),
        "ALTER TABLE `db`.`orders` ADD CONSTRAINT `fk_user` FOREIGN KEY (`user_id`) \
         REFERENCES `db`.`users` (`id`) ON DELETE CASCADE;"
    );
    assert_eq!(
        add_foreign_key_sql(
            ConnectionKind::Mssql,
            None,
            Some("dbo"),
            "orders",
            &ForeignKeySpec {
                name: "fk_user",
                columns: &columns,
                referenced_table: "dbo.users",
                referenced_columns: &referenced,
                on_delete: "NO ACTION",
                on_update: "SET NULL",
            },
        )
        .unwrap(),
        "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [fk_user] FOREIGN KEY ([user_id]) \
         REFERENCES [dbo].[users] ([id]) ON UPDATE SET NULL;"
    );
    assert!(
        add_foreign_key_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "orders",
            &ForeignKeySpec {
                name: "fk_user",
                columns: &columns,
                referenced_table: "users",
                referenced_columns: &referenced,
                on_delete: "NO ACTION",
                on_update: "NO ACTION",
            },
        )
        .is_err()
    );
    assert_eq!(
        drop_foreign_key_sql(ConnectionKind::Mysql, Some("db"),
            None, "orders", "fk_user")
            .unwrap(),
        "ALTER TABLE `db`.`orders` DROP FOREIGN KEY `fk_user`;"
    );
    assert_eq!(
        drop_foreign_key_sql(ConnectionKind::Mssql,
            None, Some("dbo"), "orders", "fk_user")
            .unwrap(),
        "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [fk_user];"
    );
    assert!(drop_foreign_key_sql(ConnectionKind::Sqlite, None,
        None, "orders", "fk_user").is_err());
}

#[test]
fn accepts_sql_and_text_drops_only() {
    assert!(is_sql_path(Path::new("query.sql")));
    assert!(is_sql_path(Path::new("QUERY.SQL")));
    assert!(is_sql_path(Path::new("notes.txt")));
    assert!(!is_sql_path(Path::new("database.db")));
    assert!(!is_sql_path(Path::new("query.sql.bak")));
    assert!(!is_sql_path(Path::new("query")));
}

#[test]
fn builds_and_runs_create_trigger_sql() {
    assert_eq!(
        create_trigger_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "trg_users",
            "AFTER",
            "INSERT",
            "SELECT 1"
        )
        .unwrap(),
        "CREATE TRIGGER \"trg_users\" AFTER INSERT ON \"users\"\nBEGIN\nSELECT 1;\nEND;"
    );
    assert_eq!(
        create_trigger_sql(
            ConnectionKind::Mysql,
            Some("db"),
            None,
            "users",
            "trg_users",
            "BEFORE",
            "UPDATE",
            "SET @x = 1;"
        )
        .unwrap(),
        "CREATE TRIGGER `db`.`trg_users` BEFORE UPDATE ON `db`.`users` FOR EACH ROW\nSET @x = 1;"
    );
    assert_eq!(
        create_trigger_sql(
            ConnectionKind::Mssql,
            None,
            Some("dbo"),
            "users",
            "trg_users",
            "AFTER",
            "DELETE",
            "SELECT 1"
        )
        .unwrap(),
        "CREATE TRIGGER [dbo].[trg_users] ON [dbo].[users] AFTER DELETE AS\nBEGIN\nSELECT 1\nEND;"
    );
    assert!(
        create_trigger_sql(
            ConnectionKind::Mysql,
            Some("db"),
            None,
            "users",
            "trg_users",
            "INSTEAD OF",
            "INSERT",
            "SET @x = 1"
        )
        .is_err()
    );
    assert!(
        create_trigger_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "",
            "AFTER",
            "INSERT",
            "SELECT 1"
        )
        .is_err()
    );
    assert!(
        create_trigger_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "trg_users",
            "AFTER",
            "INSERT",
            " "
        )
        .is_err()
    );

    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch("CREATE TABLE users (id INTEGER PRIMARY KEY);")?;
            Ok(())
        })
        .unwrap();
    session
        .execute(
            &create_trigger_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "users",
                "trg_users",
                "AFTER",
                "INSERT",
                "SELECT 1",
            )
            .unwrap(),
            10,
        )
        .unwrap();
    let created = session
        .execute(
            "SELECT count(*) FROM sqlite_schema \
             WHERE type = 'trigger' AND name = 'trg_users'",
            10,
        )
        .unwrap();
    assert_eq!(created.rows[0][0].display(), "1");
}

#[test]
fn explains_each_sqlite_statement_independently() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                 CREATE INDEX idx_users_name ON users(name);",
            )?;
            Ok(())
        })
        .unwrap();
    let first = explain_statement(
        &session,
        ConnectionKind::Sqlite,
        "SELECT * FROM users WHERE id = 1",
    )
    .unwrap();
    let second = explain_statement(&session, ConnectionKind::Sqlite, "SELECT 1")
        .unwrap();
    let first_svg = first.to_svg();
    let second_svg = second.to_svg();
    assert!(first_svg.contains("users"));
    assert!(!second_svg.contains("users"));
}

#[test]
fn mssql_transaction_actions_map_to_batches() {
    assert_eq!(mssql_tx_sql(MssqlTxAction::Begin), "BEGIN TRANSACTION");
    assert_eq!(mssql_tx_sql(MssqlTxAction::Commit), "COMMIT TRANSACTION");
    assert_eq!(
        mssql_tx_sql(MssqlTxAction::Rollback),
        "ROLLBACK TRANSACTION"
    );
    assert_eq!(MssqlTxAction::Begin.label(), "开始事务");
    assert_eq!(MssqlTxAction::Rollback.label(), "回滚事务");
}

#[test]
fn builds_routine_call_and_drop_sql() {
    let procedure = RoutineRef {
        database: Some("db".into()),
        schema: None,
        name: "refresh".into(),
        kind: RoutineKind::Procedure,
    };
    assert_eq!(
        routine_call_sql(ConnectionKind::Mysql, &procedure).unwrap(),
        "CALL `db`.`refresh`(/* 参数 */);"
    );
    let mssql_procedure = RoutineRef {
        database: Some("fanr".into()),
        schema: Some("dbo".into()),
        name: "usp_aaa".into(),
        kind: RoutineKind::Procedure,
    };
    assert_eq!(
        routine_call_sql(ConnectionKind::Mssql, &mssql_procedure).unwrap(),
        "EXEC [fanr].[dbo].[usp_aaa] /* 参数 */;"
    );
    let function = RoutineRef {
        database: Some("fanr".into()),
        schema: Some("dbo".into()),
        name: "fn_double".into(),
        kind: RoutineKind::Function,
    };
    assert_eq!(
        routine_call_sql(ConnectionKind::Mssql, &function).unwrap(),
        "SELECT [fanr].[dbo].[fn_double](/* 参数 */) AS result;"
    );
    assert!(routine_call_sql(ConnectionKind::Sqlite, &procedure).is_err());
    assert_eq!(
        drop_routine_sql(ConnectionKind::Mysql, &procedure).unwrap(),
        "DROP PROCEDURE IF EXISTS `db`.`refresh`;"
    );
    assert_eq!(
        drop_routine_sql(ConnectionKind::Mssql, &function).unwrap(),
        "DROP FUNCTION IF EXISTS [fanr].[dbo].[fn_double];"
    );
}

#[test]
fn builds_routine_rename_sql() {
    let mysql_procedure = RoutineRef {
        database: Some("db".into()),
        schema: None,
        name: "refresh".into(),
        kind: RoutineKind::Procedure,
    };
    let definition = "CREATE DEFINER=`root`@`%` PROCEDURE `db`.`refresh`(IN p_id INT)\nBEGIN\nSELECT p_id;\nEND";
    assert_eq!(
        rename_routine_sql(
            ConnectionKind::Mysql,
            &mysql_procedure,
            "rebuild",
            Some(definition)
        )
        .unwrap(),
        "CREATE DEFINER=`root`@`%` PROCEDURE `db`.`rebuild`(IN p_id INT)\nBEGIN\nSELECT p_id;\nEND;\nDROP PROCEDURE IF EXISTS `db`.`refresh`;"
    );
    assert_eq!(
        rename_mysql_routine_definition(definition, RoutineKind::Procedure, "rebuild")
            .unwrap(),
        "CREATE DEFINER=`root`@`%` PROCEDURE `db`.`rebuild`(IN p_id INT)\nBEGIN\nSELECT p_id;\nEND"
    );
    // The keyword inside the DEFINER user name must not be touched.
    let tricky = "CREATE DEFINER=`function`@`%` FUNCTION `double`(x INT) RETURNS INT DETERMINISTIC RETURN x * 2";
    assert_eq!(
        rename_mysql_routine_definition(tricky, RoutineKind::Function, "triple").unwrap(),
        "CREATE DEFINER=`function`@`%` FUNCTION `triple`(x INT) RETURNS INT DETERMINISTIC RETURN x * 2"
    );
    assert!(
        rename_routine_sql(ConnectionKind::Mysql, &mysql_procedure, "rebuild", None).is_err()
    );
    let mssql_function = RoutineRef {
        database: Some("fanr".into()),
        schema: Some("dbo".into()),
        name: "fn_double".into(),
        kind: RoutineKind::Function,
    };
    assert_eq!(
        rename_routine_sql(ConnectionKind::Mssql, &mssql_function, "fn_triple", None)
            .unwrap(),
        "EXEC sp_rename N'[dbo].[fn_double]', N'fn_triple', N'OBJECT';"
    );
    assert!(
        rename_routine_sql(ConnectionKind::Mssql, &mssql_function, "FN_DOUBLE", None)
            .is_err()
    );
    assert!(
        rename_routine_sql(ConnectionKind::Mssql, &mssql_function, " ", None).is_err()
    );
    assert!(rename_routine_sql(ConnectionKind::Sqlite, &mssql_function, "x", None).is_err());
}

#[test]
fn builds_full_mssql_table_view_ddl() {
    let table = TableMeta {
        database: Some("fanr".into()),
        schema: Some("dbo".into()),
        name: "users".into(),
        comment: None,
        columns: vec![ColumnMeta {
            name: "id".into(),
            data_type: "int".into(),
            primary_key: true,
            not_null: true,
            auto_increment: false,
            default_value: None,
            computed: None,
            comment: None,
            collation: None,
            persisted: false,
        }],
        indexes: vec![
            dbcraft_schema::IndexMeta {
                name: "PK_users".into(),
                unique: true,
                primary: true,
                droppable: false,
                columns: vec!["id".into()],
                included: Vec::new(),
                filter: None,
            },
            dbcraft_schema::IndexMeta {
                name: "IX_users_active".into(),
                unique: false,
                primary: false,
                droppable: true,
                columns: vec!["id".into()],
                included: vec!["name".into()],
                filter: Some("([active]=(1))".into()),
            },
        ],
        foreign_keys: vec![dbcraft_schema::ForeignKeyMeta {
            name: "FK_users_role".into(),
            columns: vec!["id".into()],
            referenced_table: "dbo.roles".into(),
            referenced_columns: vec!["id".into()],
            on_delete: "CASCADE".into(),
            on_update: "NO_ACTION".into(),
        }],
        check_constraints: Vec::new(),
        triggers: vec![dbcraft_schema::TriggerMeta {
            name: "trg_users".into(),
            timing: "AFTER".into(),
            events: "INSERT".into(),
            disabled: false,
        }],
        partitions: Vec::new(),
    };
    let ddl = mssql_table_view_ddl(
        &table,
        &["CREATE TRIGGER [dbo].[trg_users] ON [dbo].[users] AFTER INSERT AS SELECT 1".into()],
    );
    assert!(ddl.contains("CREATE TABLE [dbo].[users]"));
    assert!(ddl.contains(
        "CREATE INDEX [IX_users_active] ON [dbo].[users] ([id]) INCLUDE ([name]) WHERE ([active]=(1));"
    ));
    assert!(!ddl.contains("CREATE INDEX [PK_users]"));
    assert!(ddl.contains(
        "ALTER TABLE [dbo].[users] ADD CONSTRAINT [FK_users_role] FOREIGN KEY ([id]) REFERENCES [dbo].[roles] ([id]) ON DELETE CASCADE;"
    ));
    assert!(ddl.contains(
        "CREATE TRIGGER [dbo].[trg_users] ON [dbo].[users] AFTER INSERT AS SELECT 1;"
    ));
}

#[test]
fn builds_and_runs_create_view_sql() {
    assert_eq!(
        create_view_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "active_users",
            "SELECT * FROM users;"
        )
        .unwrap(),
        "CREATE VIEW \"active_users\" AS\nSELECT * FROM users;"
    );
    assert_eq!(
        create_view_sql(ConnectionKind::Mysql, Some("db"),
            None, "active_users", "SELECT 1")
            .unwrap(),
        "CREATE VIEW `db`.`active_users` AS\nSELECT 1;"
    );
    assert_eq!(
        create_view_sql(ConnectionKind::Mssql, None,
            Some("dbo"), "active_users", "SELECT 1")
            .unwrap(),
        "CREATE VIEW [dbo].[active_users] AS\nSELECT 1;"
    );
    assert!(create_view_sql(ConnectionKind::Sqlite, None,
        None, "", "SELECT 1").is_err());
    assert!(create_view_sql(ConnectionKind::Sqlite, None,
        None, "v", " ; ").is_err());

    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch("CREATE TABLE users (id INTEGER PRIMARY KEY);")?;
            Ok(())
        })
        .unwrap();
    session
        .execute(
            &create_view_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "active_users",
                "SELECT * FROM users",
            )
            .unwrap(),
            10,
        )
        .unwrap();
    let created = session
        .execute(
            "SELECT count(*) FROM sqlite_schema \
             WHERE type = 'view' AND name = 'active_users'",
            10,
        )
        .unwrap();
    assert_eq!(created.rows[0][0].display(), "1");
}

#[test]
fn builds_check_constraint_sql() {
    assert_eq!(
        add_check_sql(ConnectionKind::Mysql, Some("db"),
            None, "users", "chk_age", "age >= 0")
            .unwrap(),
        "ALTER TABLE `db`.`users` ADD CONSTRAINT `chk_age` CHECK (age >= 0);"
    );
    assert_eq!(
        add_check_sql(
            ConnectionKind::Mssql,
            Some("dbo"),
            None,
            "users",
            "chk_age",
            "age >= 0"
        )
        .unwrap(),
        "ALTER TABLE [dbo].[users] ADD CONSTRAINT [chk_age] CHECK (age >= 0);"
    );
    assert!(
        add_check_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "chk_age",
            "age >= 0"
        )
        .is_err()
    );
    assert!(
        add_check_sql(ConnectionKind::Mysql, None,
            None, "users", "", "age >= 0").is_err()
    );
    assert!(add_check_sql(ConnectionKind::Mysql, None,
        None, "users", "chk_age", " ").is_err());
    assert_eq!(
        drop_check_sql(ConnectionKind::Mysql, Some("db"),
            None, "users", "chk_age").unwrap(),
        "ALTER TABLE `db`.`users` DROP CHECK `chk_age`;"
    );
    assert_eq!(
        drop_check_sql(ConnectionKind::Mssql, Some("dbo"),
            None, "users", "chk_age").unwrap(),
        "ALTER TABLE [dbo].[users] DROP CONSTRAINT [chk_age];"
    );
    assert!(drop_check_sql(ConnectionKind::Sqlite, None,
        None, "users", "chk_age").is_err());
}

#[test]
fn builds_and_runs_drop_trigger_sql() {
    assert_eq!(
        drop_trigger_sql(ConnectionKind::Sqlite, None,
            None, "trg_users_ai"),
        "DROP TRIGGER \"trg_users_ai\";"
    );
    assert_eq!(
        drop_trigger_sql(ConnectionKind::Mysql, Some("db"),
            None, "trg_users_ai"),
        "DROP TRIGGER `db`.`trg_users_ai`;"
    );
    assert_eq!(
        drop_trigger_sql(ConnectionKind::Mssql, None,
            Some("dbo"), "trg_users_ai"),
        "DROP TRIGGER [dbo].[trg_users_ai];"
    );

    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY);\
                 CREATE TRIGGER trg_users_ai AFTER INSERT ON users \
                     BEGIN SELECT 1; END;",
            )?;
            Ok(())
        })
        .unwrap();
    session
        .execute(
            &drop_trigger_sql(ConnectionKind::Sqlite, None,
                None, "trg_users_ai"),
            10,
        )
        .unwrap();
    let remaining = session
        .execute(
            "SELECT count(*) FROM sqlite_schema WHERE type = 'trigger'",
            10,
        )
        .unwrap();
    assert_eq!(remaining.rows[0][0].display(), "0");
}

#[test]
fn builds_modify_column_sql() {
    let column = ColumnMeta {
        name: "age".into(),
        data_type: "INT".into(),
        primary_key: false,
        not_null: true,
        auto_increment: false,
        default_value: Some("0".into()),
        computed: None,
        comment: None,
        collation: None,
        persisted: false,
    };
    assert_eq!(
        modify_column_sql(ConnectionKind::Mysql, Some("db"),
            None, "users", &column, "BIGINT")
            .unwrap(),
        "ALTER TABLE `db`.`users` MODIFY COLUMN `age` BIGINT NOT NULL DEFAULT 0;"
    );
    assert_eq!(
        modify_column_sql(ConnectionKind::Mssql, Some("dbo"),
            None, "users", &column, "BIGINT")
            .unwrap(),
        "ALTER TABLE [dbo].[users] ALTER COLUMN [age] BIGINT NOT NULL;"
    );
    assert!(
        modify_column_sql(ConnectionKind::Sqlite, None,
            None, "users", &column, "BIGINT").is_err()
    );

    let identity = ColumnMeta {
        name: "id".into(),
        data_type: "INT".into(),
        primary_key: true,
        not_null: true,
        auto_increment: true,
        default_value: None,
        computed: None,
        comment: None,
        collation: None,
        persisted: false,
    };
    assert_eq!(
        modify_column_sql(ConnectionKind::Mysql, Some("db"),
            None, "users", &identity, "BIGINT")
            .unwrap(),
        "ALTER TABLE `db`.`users` MODIFY COLUMN `id` BIGINT NOT NULL AUTO_INCREMENT;"
    );
}

#[test]
fn mssql_agent_job_demo_opens_query_tab() {
    let sql = mssql_agent_job_demo_sql();
    for expected in [
        "USE [msdb]",
        "BEGIN TRANSACTION",
        "msdb.dbo.sp_add_category",
        "msdb.dbo.sp_add_job",
        "msdb.dbo.sp_add_jobstep",
        "msdb.dbo.sp_add_jobschedule",
        "msdb.dbo.sp_add_jobserver",
        "QuitWithRollback",
    ] {
        assert!(sql.contains(expected), "demo SQL missing {expected}");
    }

    let (mut app, ctx, data_dir) = test_app();
    let target = data_dir.join("agent-demo.db").to_string_lossy().to_string();
    let id = app
        .connections
        .add("demo", ConnectionKind::Sqlite, target);
    app.handle_tree_action(&ctx, TreeAction::AgentJobDemo(id));
    let tab = app.tabs.last().expect("query tab");
    assert_eq!(tab.title, "创建作业示例");
    assert!(tab.editor.text().contains("msdb.dbo.sp_add_job"));
    assert!(app.status.contains("创建作业示例"));

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn formats_mssql_agent_job_create_script_like_ssms() {
    let definition = dbcraft_core::QueryResult {
        columns: Vec::new(),
        rows: vec![vec![
            DbValue::Text("nightly's job".into()),
            DbValue::Integer(1),
            DbValue::Text("desc 'x'".into()),
            DbValue::Text("sa".into()),
            DbValue::Text("[Uncategorized (Local)]".into()),
            DbValue::Integer(2),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Integer(1),
            DbValue::Text("ops".into()),
            DbValue::Text(String::new()),
            DbValue::Text(String::new()),
        ]],
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    };
    let info = parse_agent_job_create_info(&definition).expect("job definition");
    let steps = parse_agent_job_steps(&dbcraft_core::QueryResult {
        columns: Vec::new(),
        rows: vec![vec![
            DbValue::Integer(1),
            DbValue::Text("步骤 1".into()),
            DbValue::Text("TSQL".into()),
            DbValue::Text("SELECT 1;".into()),
            DbValue::Text(String::new()),
            DbValue::Integer(0),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(2),
            DbValue::Integer(0),
            DbValue::Text("master".into()),
            DbValue::Text(String::new()),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text(String::new()),
            DbValue::Integer(0),
            DbValue::Text(String::new()),
        ]],
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    });
    let schedules = parse_agent_job_schedules(&dbcraft_core::QueryResult {
        columns: Vec::new(),
        rows: vec![vec![
            DbValue::Text("每日计划".into()),
            DbValue::Integer(1),
            DbValue::Integer(4),
            DbValue::Integer(1),
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Integer(20261221),
            DbValue::Integer(99991231),
            DbValue::Integer(20000),
            DbValue::Integer(235959),
        ]],
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    });
    let servers = parse_agent_job_servers(&dbcraft_core::QueryResult {
        columns: Vec::new(),
        rows: vec![vec![DbValue::Text("(local)".into())]],
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    });
    let sql = format_agent_job_create_sql(&info, &steps, &schedules, &servers);
    for expected in [
        "USE [msdb]\nGO\n",
        "BEGIN TRANSACTION",
        "msdb.dbo.sp_add_category",
        "msdb.dbo.sp_add_job",
        "@job_name=N'nightly''s job'",
        "@description=N'desc ''x'''",
        "@owner_login_name=N'sa'",
        "@notify_email_operator_name=N'ops'",
        "msdb.dbo.sp_add_jobstep",
        "@step_name=N'步骤 1'",
        "@command=N'SELECT 1;'",
        "@database_name=N'master'",
        "msdb.dbo.sp_update_job @job_id = @jobId, @start_step_id = 1",
        "msdb.dbo.sp_add_jobschedule",
        "@name=N'每日计划'",
        "@active_start_time=20000",
        "msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'(local)'",
        "ROLLBACK TRANSACTION",
        "COMMIT TRANSACTION",
        "EndSave:\nGO",
    ] {
        assert!(sql.contains(expected), "generated SQL missing {expected}:\n{sql}");
    }
}

#[test]
fn builds_and_parses_mssql_agent_jobs() {
    let jobs_sql = mssql_agent_jobs_sql();
    assert!(jobs_sql.contains("msdb.dbo.sysjobs"));
    assert!(jobs_sql.contains("msdb.dbo.sysjobservers"));
    assert!(jobs_sql.contains("lr.last_run_date > 0"));
    assert!(!jobs_sql.contains("ja.last_run_date"));
    assert_eq!(
        mssql_agent_action_sql(AgentAction::Start, "nightly's"),
        "EXEC msdb.dbo.sp_start_job @job_name = N'nightly''s';"
    );
    assert_eq!(
        mssql_agent_action_sql(AgentAction::Stop, "nightly"),
        "EXEC msdb.dbo.sp_stop_job @job_name = N'nightly';"
    );
    assert_eq!(
        mssql_agent_action_sql(AgentAction::Enable, "nightly"),
        "EXEC msdb.dbo.sp_update_job @job_name = N'nightly', @enabled = 1;"
    );
    assert_eq!(
        mssql_agent_action_sql(AgentAction::Disable, "nightly"),
        "EXEC msdb.dbo.sp_update_job @job_name = N'nightly', @enabled = 0;"
    );
    assert!(
        mssql_agent_job_logs_sql(Some("nightly")).contains("j.name = N'nightly'")
    );

    let result = dbcraft_core::QueryResult {
        columns: Vec::new(),
        rows: vec![
            vec![
                DbValue::Text("backup".into()),
                DbValue::Integer(1),
                DbValue::Text("每日备份".into()),
                DbValue::Integer(1),
                DbValue::Text("2026-12-16 02:00:00".into()),
                DbValue::Integer(1),
            ],
            vec![
                DbValue::Text("cleanup".into()),
                DbValue::Integer(0),
                DbValue::Text(String::new()),
                DbValue::Integer(0),
                DbValue::Text(String::new()),
                DbValue::Integer(0),
            ],
        ],
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    };
    let jobs = parse_agent_jobs(&result);
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].name, "backup");
    assert!(jobs[0].enabled);
    assert_eq!(jobs[0].description, "每日备份");
    assert!(jobs[0].multi_server);
    assert_eq!(jobs[0].last_run_at.as_deref(), Some("2026-12-16 02:00:00"));
    assert!(jobs[0].running);
    assert!(!jobs[1].enabled);
    assert!(!jobs[1].multi_server);
    assert_eq!(jobs[1].last_run_at, None);
    assert!(!jobs[1].running);
}

#[test]
fn builds_column_attribute_sql() {
    let column = ColumnMeta {
        name: "age".into(),
        data_type: "INT".into(),
        primary_key: false,
        not_null: true,
        auto_increment: false,
        default_value: Some("0".into()),
        computed: None,
        comment: None,
        collation: None,
        persisted: false,
    };
    assert_eq!(
        column_attr_sql(
            ConnectionKind::Mysql,
            Some("db"),
            None,
            "users",
            &column,
            "7",
            "年龄",
            "id",
        )
        .unwrap(),
        vec![
            "ALTER TABLE `db`.`users` MODIFY COLUMN `age` INT NOT NULL DEFAULT 7 COMMENT '年龄' AFTER `id`;"
                .to_string()
        ]
    );
    assert_eq!(
        column_attr_sql(
            ConnectionKind::Mysql,
            Some("db"),
            None,
            "users",
            &column,
            "",
            "",
            "__first__",
        )
        .unwrap(),
        vec![
            "ALTER TABLE `db`.`users` MODIFY COLUMN `age` INT NOT NULL FIRST;".to_string()
        ]
    );
    assert!(
        column_attr_sql(
            ConnectionKind::Mysql,
            Some("db"),
            None,
            "users",
            &column,
            "0",
            "",
            "",
        )
        .is_err()
    );
    assert!(
        column_attr_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            &column,
            "7",
            "x",
            "",
        )
        .is_err()
    );

    let mssql_column = ColumnMeta {
        name: "age".into(),
        data_type: "int".into(),
        primary_key: false,
        not_null: true,
        auto_increment: false,
        default_value: Some("((0))".into()),
        computed: None,
        comment: Some("old".into()),
        collation: None,
        persisted: false,
    };
    let statements = column_attr_sql(
        ConnectionKind::Mssql,
        Some("db"),
        Some("dbo"),
        "users",
        &mssql_column,
        "(5)",
        "new 'comment'",
        "",
    )
    .unwrap();
    assert_eq!(statements.len(), 3);
    assert!(statements[0].contains("sys.default_constraints"));
    assert!(statements[0].contains("DROP CONSTRAINT"));
    assert_eq!(
        statements[1],
        "ALTER TABLE [db].[dbo].[users] ADD DEFAULT (5) FOR [age];"
    );
    assert!(statements[2].contains("sp_updateextendedproperty"));
    assert!(statements[2].contains("sp_addextendedproperty"));
    assert!(statements[2].contains("@value=N'new ''comment'''"));
    let clear = column_attr_sql(
        ConnectionKind::Mssql,
        Some("db"),
        Some("dbo"),
        "users",
        &mssql_column,
        "((0))",
        "",
        "",
    )
    .unwrap();
    assert_eq!(clear.len(), 1);
    assert!(clear[0].contains("sp_dropextendedproperty"));
    assert!(
        column_attr_sql(
            ConnectionKind::Mssql,
            Some("db"),
            Some("dbo"),
            "users",
            &mssql_column,
            "((0))",
            "old",
            "",
        )
        .is_err()
    );
}

#[test]
fn renames_sqlite_columns() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, note TEXT);\
                 INSERT INTO users (note) VALUES ('a');",
            )?;
            Ok(())
        })
        .unwrap();
    let sql = rename_column_sql(ConnectionKind::Sqlite, None,
        None, "users", "note", "label").unwrap();
    session.execute(&sql, 10).unwrap();
    let rows = session.execute("SELECT label FROM users", 10).unwrap();
    assert_eq!(rows.rows[0][0], DbValue::Text("a".into()));
    let info = session.execute("PRAGMA table_info(users)", 10).unwrap();
    assert!(info.rows.iter().any(|row| {
        row.get(1) == Some(&DbValue::Text("label".into()))
    }));
}

#[test]
fn adds_and_drops_sqlite_columns() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                 INSERT INTO users (name) VALUES ('a');",
            )?;
            Ok(())
        })
        .unwrap();
    let add = add_column_sql(
        ConnectionKind::Sqlite,
        None,
        None,
        "users",
        "age",
        "INTEGER",
        false,
        "7",
    )
    .unwrap();
    session.execute(&add, 10).unwrap();
    let rows = session.execute("SELECT age FROM users", 10).unwrap();
    assert_eq!(rows.rows[0][0], DbValue::Integer(7));

    let drop = drop_column_sql(ConnectionKind::Sqlite, None,
        None, "users", "age");
    session.execute(&drop, 10).unwrap();
    let info = session.execute("PRAGMA table_info(users)", 10).unwrap();
    assert!(!info.rows.iter().any(|row| {
        row.get(1) == Some(&DbValue::Text("age".into()))
    }));
}

#[test]
fn parses_index_column_lists() {
    assert_eq!(
        parse_index_columns(" `a` , \"b\", [c], , "),
        vec!["a", "b", "c"]
    );
}

#[test]
fn quotes_server_identifiers_for_preview_queries() {
    assert_eq!(quote_identifier_for(ConnectionKind::Mysql, "a`b"), "`a``b`");
    assert_eq!(quote_identifier_for(ConnectionKind::Mssql, "a]b"), "[a]]b]");
    let users = TableRef {
        database: None,
        schema: None,
        name: "users".into(),
    };
    assert!(select_preview_sql(ConnectionKind::Mysql, &users).contains("LIMIT 100"));
    assert!(select_preview_sql(ConnectionKind::Mssql, &users).contains("TOP 100"));
    let qualified = TableRef {
        database: Some("shop".into()),
        schema: None,
        name: "users".into(),
    };
    assert!(
        select_preview_sql(ConnectionKind::Mysql, &qualified).contains("FROM `shop`.`users`")
    );
}

#[test]
fn mysql_table_query_uses_backticks_and_limit() {
    let (sql, params) = table_sql(
        ConnectionKind::Mysql,
        &TableRef {
            database: Some("shop".into()),
            schema: None,
            name: "a`b".into(),
        },
        1,
        20,
        "",
        &[ColumnFilter {
            column: "na`me".into(),
            data_type: "VARCHAR(50)".into(),
            op: FilterOp::Contains,
            value: "50%_off".into(),
        }],
        &[SortSpec {
            column: "id".into(),
            descending: true,
        }],
    );
    assert!(sql.contains("FROM `shop`.`a``b`"));
    assert!(sql.contains("WHERE `na``me` LIKE ? ESCAPE '!'"));
    assert!(sql.contains("ORDER BY `id` DESC"));
    assert!(sql.contains("LIMIT 20 OFFSET 20;"));
    assert_eq!(params, vec![DbValue::Text("%50!%!_off%".into())]);
}

#[test]
fn server_table_pages_support_expected_actions() {
    assert!(supports_table_page(ConnectionKind::Mysql));
    assert!(supports_inline_edit(ConnectionKind::Mysql));
    assert!(supports_inline_edit(ConnectionKind::Sqlite));
    assert!(supports_table_page(ConnectionKind::Mssql));
    assert!(supports_inline_edit(ConnectionKind::Mssql));
    assert!(supports_ddl(ConnectionKind::Mssql));
}

#[test]
fn builds_mssql_create_table_ddl() {
    let table = TableMeta {
        database: None,
        schema: Some("dbo".into()),
        name: "users".into(),
        comment: None,
        columns: vec![
            ColumnMeta {
                name: "id".into(),
                data_type: "int".into(),
                primary_key: true,
                not_null: true,
                auto_increment: true,
                default_value: None,
                computed: None,
                comment: None,
                collation: None,
                persisted: false,
            },
            ColumnMeta {
                name: "name".into(),
                data_type: "nvarchar(100)".into(),
                primary_key: false,
                not_null: true,
                auto_increment: false,
                default_value: Some("('')".into()),
                computed: None,
                comment: None,
                collation: None,
                persisted: false,
            },
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        check_constraints: vec![dbcraft_schema::CheckMeta {
            name: "CK_users_name".into(),
            expression: "([name]<>'')".into(),
        }],
        triggers: Vec::new(),
        partitions: Vec::new(),
    };
    let ddl = mssql_create_table_ddl(&table);
    assert!(ddl.contains("CREATE TABLE [dbo].[users]"));
    assert!(ddl.contains("[id] int IDENTITY(1,1) NOT NULL"));
    assert!(ddl.contains("[name] nvarchar(100) NOT NULL DEFAULT ('')"));
    assert!(ddl.contains("PRIMARY KEY ([id])"));
    assert!(ddl.contains("CONSTRAINT [CK_users_name] CHECK ([name]<>'')"));
}

#[test]
fn selects_rowid_for_sqlite_tables_without_primary_key() {
    let table = TableRef {
        database: None,
        schema: None,
        name: "notes".into(),
    };
    let (sql, params) = table_sql_with_rowid(
        ConnectionKind::Sqlite,
        &table,
        0,
        50,
        "",
        &[],
        &[],
        Some("rowid"),
    );
    assert!(params.is_empty());
    assert!(sql.starts_with("SELECT *, rowid\nFROM \"notes\"\n"));
    let plain = table_sql_with_rowid(
        ConnectionKind::Sqlite,
        &table,
        0,
        50,
        "",
        &[],
        &[],
        None,
    );
    assert!(plain.0.starts_with("SELECT *\nFROM \"notes\"\n"));
}

#[test]
fn mssql_table_query_uses_schema_and_offset_fetch() {
    let table = TableRef {
        database: None,
        schema: Some("dbo".into()),
        name: "users".into(),
    };
    let (sql, params) = table_sql(ConnectionKind::Mssql, &table, 2, 50, "", &[], &[]);
    assert!(params.is_empty());
    assert!(sql.contains("FROM [dbo].[users]"));
    assert!(sql.contains("ORDER BY (SELECT NULL)"));
    assert!(sql.contains("OFFSET 100 ROWS\nFETCH NEXT 50 ROWS ONLY;"));
    assert!(!sql.contains("LIMIT"));

    let sorted = table_sql(
        ConnectionKind::Mssql,
        &table,
        0,
        20,
        "",
        &[],
        &[SortSpec {
            column: "name".into(),
            descending: true,
        }],
    )
    .0;
    assert!(sorted.contains("ORDER BY [name] DESC\nOFFSET 0 ROWS"));
    assert!(!sorted.contains("(SELECT NULL)"));
}

#[test]
fn splits_server_targets_and_uses_default_ports() {
    assert_eq!(
        split_server_target("db.example:3307", 3306),
        ("db.example".into(), "3307".into())
    );
    assert_eq!(
        split_server_target("db.example", 3306),
        ("db.example".into(), "3306".into())
    );
    assert_eq!(
        split_server_target("[::1]:1433", 3306),
        ("[::1]".into(), "1433".into())
    );
}

#[test]
fn table_query_places_multi_column_sort_before_limit() {
    let (sql, params) = table_sql(
        ConnectionKind::Sqlite,
        &TableRef {
            database: None,
            schema: None,
            name: "users".into(),
        },
        2,
        50,
        "id > 0",
        &[],
        &[
            SortSpec {
                column: "name".into(),
                descending: false,
            },
            SortSpec {
                column: "id".into(),
                descending: true,
            },
        ],
    );
    assert!(params.is_empty());
    assert!(
        sql.contains("WHERE (id > 0)\nORDER BY \"name\", \"id\" DESC\nLIMIT 50 OFFSET 100;")
    );
}

#[test]
fn table_filters_bind_typed_values_and_escape_like() {
    let (sql, params) = table_sql(
        ConnectionKind::Sqlite,
        &TableRef {
            database: None,
            schema: None,
            name: "users".into(),
        },
        0,
        50,
        "",
        &[
            ColumnFilter {
                column: "name".into(),
                data_type: "TEXT".into(),
                op: FilterOp::Contains,
                value: "50%_off".into(),
            },
            ColumnFilter {
                column: "id".into(),
                data_type: "INTEGER".into(),
                op: FilterOp::GreaterEqual,
                value: "10".into(),
            },
            ColumnFilter {
                column: "email".into(),
                data_type: "TEXT".into(),
                op: FilterOp::IsNull,
                value: String::new(),
            },
        ],
        &[],
    );
    assert!(
        sql.contains(
            "WHERE \"name\" LIKE ? ESCAPE '!' AND \"id\" >= ? AND \"email\" IS NULL\n"
        )
    );
    assert_eq!(
        params,
        vec![DbValue::Text("%50!%!_off%".into()), DbValue::Integer(10)]
    );
}

#[test]
fn empty_numeric_filters_are_ignored() {
    let (sql, params) = table_sql(
        ConnectionKind::Sqlite,
        &TableRef {
            database: None,
            schema: None,
            name: "users".into(),
        },
        0,
        50,
        "",
        &[ColumnFilter {
            column: "id".into(),
            data_type: "INTEGER".into(),
            op: FilterOp::Equals,
            value: String::new(),
        }],
        &[],
    );
    assert!(!sql.contains("WHERE"));
    assert!(params.is_empty());
}

fn test_column(name: &str, data_type: &str, primary_key: bool) -> NewColumn {
    NewColumn {
        name: name.into(),
        data_type: data_type.into(),
        primary_key,
        autoincrement: false,
        not_null: primary_key,
        default_value: String::new(),
    }
}

#[test]
fn builds_create_table_sql() {
    let mut id = test_column("id", "INTEGER", true);
    id.autoincrement = true;
    let draft = CreateTableDraft {
        connection_id: 1,
        kind: ConnectionKind::Sqlite,
        database: None,
        schema: None,
        name: "users".into(),
        columns: vec![id, test_column("name", "TEXT", false)],
        error: None,
    };
    let sql = create_table_sql(&draft).unwrap();
    assert!(sql.starts_with("CREATE TABLE \"users\" ("));
    assert!(sql.contains("\"id\" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL"));
    assert!(sql.ends_with(");"));
}

#[test]
fn builds_mysql_create_table_sql() {
    let mut id = test_column("id", "BIGINT", true);
    id.autoincrement = true;
    let draft = CreateTableDraft {
        connection_id: 1,
        kind: ConnectionKind::Mysql,
        database: Some("shop".into()),
        schema: None,
        name: "users".into(),
        columns: vec![id, test_column("name", "VARCHAR(255)", false)],
        error: None,
    };
    let sql = create_table_sql(&draft).unwrap();
    assert!(sql.starts_with("CREATE TABLE `shop`.`users` ("));
    assert!(sql.contains("`id` BIGINT AUTO_INCREMENT NOT NULL"));
    assert!(sql.contains("PRIMARY KEY (`id`)"));
}

#[test]
fn builds_mssql_create_table_sql() {
    let mut id = test_column("id", "INT", true);
    id.autoincrement = true;
    let mut draft = CreateTableDraft {
        connection_id: 1,
        kind: ConnectionKind::Mssql,
        database: None,
        schema: Some("dbo".into()),
        name: "users".into(),
        columns: vec![id, test_column("name", "NVARCHAR(255)", false)],
        error: None,
    };
    let sql = create_table_sql(&draft).unwrap();
    assert!(sql.starts_with("CREATE TABLE [dbo].[users] ("));
    assert!(sql.contains("[id] INT IDENTITY(1,1) NOT NULL"));
    assert!(sql.contains("PRIMARY KEY ([id])"));

    draft.database = Some("appdb".into());
    draft.schema = Some(" sales ".into());
    let sql = create_table_sql(&draft).unwrap();
    assert!(sql.starts_with("CREATE TABLE [appdb].[sales].[users] ("));

    draft.schema = Some("   ".into());
    let sql = create_table_sql(&draft).unwrap();
    assert!(sql.starts_with("CREATE TABLE [appdb].[users] ("));
}

#[test]
fn builds_composite_primary_key() {
    let draft = CreateTableDraft {
        connection_id: 1,
        kind: ConnectionKind::Sqlite,
        database: None,
        schema: None,
        name: "members".into(),
        columns: vec![
            test_column("team_id", "INTEGER", true),
            test_column("user_id", "INTEGER", true),
        ],
        error: None,
    };
    let sql = create_table_sql(&draft).unwrap();
    assert!(sql.contains("PRIMARY KEY (\"team_id\", \"user_id\")"));
    assert!(!sql.contains("\"team_id\" INTEGER PRIMARY KEY"));
}

#[test]
fn rejects_duplicate_column_names() {
    let draft = CreateTableDraft {
        connection_id: 1,
        kind: ConnectionKind::Sqlite,
        database: None,
        schema: None,
        name: "bad".into(),
        columns: vec![
            test_column("id", "INTEGER", true),
            test_column("ID", "TEXT", false),
        ],
        error: None,
    };
    assert!(create_table_sql(&draft).is_err());
}

#[test]
fn parses_insert_values_by_declared_type() {
    assert_eq!(insert_value("42", "INTEGER", true), DbValue::Integer(42));
    assert_eq!(insert_value("1.5", "REAL", true), DbValue::Real(1.5));
    assert_eq!(
        insert_value("hello", "TEXT", true),
        DbValue::Text("hello".into())
    );
    assert_eq!(insert_value("NULL", "TEXT", true), DbValue::Null);
    assert_eq!(insert_value("", "TEXT", false), DbValue::Null);
    assert_eq!(insert_value("", "TEXT", true), DbValue::Text(String::new()));
}

#[test]
fn definition_snippets_are_case_insensitive_and_trimmed() {
    let text = "CREATE VIEW v AS\nSELECT * FROM users WHERE name = 'NEEDLE'";
    let snippet = definition_snippet(text, "needle");
    assert!(snippet.contains("NEEDLE"));
    assert!(!snippet.contains('\n'));
}

#[test]
fn searches_sqlite_definition_bodies() {
    let path = std::env::temp_dir().join(format!(
        "dbcraft-def-search-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let session = SqliteSession::open(&path).unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE needle_table (id INTEGER, note TEXT);\
                     CREATE VIEW needle_view AS SELECT id, note FROM needle_table;",
                )?;
                Ok(())
            })
            .unwrap();
    }
    let mut connection = profile(7, "local", None);
    connection.target = path.to_string_lossy().to_string();
    let matches = search_definition_text(
        &[(connection, None, vec!["main".to_string()])],
        "needle",
        true,
    );
    assert!(matches.iter().any(|item| item.label == "needle_table"));
    assert!(matches.iter().any(|item| item.label == "needle_view"));
    assert!(matches.iter().all(|item| item.detail.starts_with("定义 · ")));
    let _ = std::fs::remove_file(path);
}

#[test]
fn expands_snippet_placeholders() {
    let (text, cursors) =
        expand_snippet("SELECT {{selection}} FROM {{cursor}} WHERE {{cursor}}", "name");
    assert_eq!(text, "SELECT name FROM  WHERE ");
    assert_eq!(
        cursors,
        vec![
            "SELECT name FROM ".chars().count(),
            "SELECT name FROM  WHERE ".chars().count()
        ]
    );
}

#[test]
fn reads_the_snippet_word_before_the_cursor() {
    let editor = EditorState::new("snippet-test", "SELECT sel");
    editor.set_selection(Selection::caret(Pos::new(0, 10)));
    let (replace, selected, word) = snippet_word(&editor).unwrap();
    assert_eq!(word, "sel");
    assert!(selected.is_empty());
    assert_eq!(replace.span().start, Pos::new(0, 7));
}

#[test]
fn finds_builtin_and_custom_snippets() {
    let custom = vec![CustomSnippet::new("my", "SELECT 1;")];
    assert_eq!(
        find_snippet(&custom, Dialect::Sqlite, "my"),
        Some("SELECT 1;")
    );
    assert!(find_snippet(&custom, Dialect::Sqlite, "sel").is_some());

    let scoped = vec![
        CustomSnippet {
            id: "a".into(),
            prefix: "st100".into(),
            name: String::new(),
            group: String::new(),
            sql: "SELECT TOP 100 * FROM ".into(),
            dialect: SnippetDialect::MsSql,
            enabled: true,
        },
        CustomSnippet {
            id: "b".into(),
            prefix: "st100".into(),
            name: String::new(),
            group: String::new(),
            sql: "SELECT * FROM ".into(),
            dialect: SnippetDialect::Sqlite,
            enabled: true,
        },
        CustomSnippet {
            id: "c".into(),
            prefix: "off".into(),
            name: String::new(),
            group: String::new(),
            sql: "SELECT 2;".into(),
            dialect: SnippetDialect::All,
            enabled: false,
        },
    ];
    assert_eq!(
        find_snippet(&scoped, Dialect::Sqlite, "st100"),
        Some("SELECT * FROM ")
    );
    assert_eq!(
        find_snippet(&scoped, Dialect::MsSql, "st100"),
        Some("SELECT TOP 100 * FROM ")
    );
    assert_eq!(find_snippet(&scoped, Dialect::Sqlite, "off"), None);
}

#[test]
fn expands_reference_snippet_markers() {
    let (text, stops) = expand_snippet(
        "SELECT $SELECTEDTEXT$ FROM $table_name$ WHERE id = ${1:0}$CURSOR$",
        "name",
    );
    assert_eq!(text, "SELECT name FROM table_name WHERE id = 0");
    assert_eq!(
        stops,
        vec![
            "SELECT name FROM ".chars().count(),
            "SELECT name FROM table_name WHERE id = ".chars().count(),
            text.chars().count(),
        ]
    );

    let expanded = expand_snippet_full(
        "SELECT $SELECTIONSTART$name$SELECTIONEND$ FROM ${1:table}",
        "",
    );
    assert_eq!(expanded.text, "SELECT name FROM table");
    assert_eq!(expanded.selection, Some((7, 11)));
    assert_eq!(
        expanded.stops,
        vec![SnippetStop {
            start: 17,
            end: 22
        }]
    );
}

#[test]
fn parses_sqlite_create_table_body_and_options() {
    let sql = "CREATE TABLE \"weird(name)\" (\n  \"id\" INTEGER PRIMARY KEY,\n  \
               [label] TEXT CHECK (label <> 'a,b'),\n  amount REAL\n) WITHOUT ROWID";
    let (body, suffix) = sqlite_create_table_parts(sql).unwrap();
    assert!(body.contains("\"id\" INTEGER"));
    assert_eq!(suffix, "WITHOUT ROWID");
    assert_eq!(sqlite_copy_columns(&body), vec!["id", "label", "amount"]);
}

#[test]
fn skips_generated_columns_and_table_constraints() {
    let body = "a INTEGER, b INTEGER GENERATED ALWAYS AS (a * 2) STORED, \
                c AS (a + 1), PRIMARY KEY (a), CHECK (a > 0)";
    assert_eq!(sqlite_copy_columns(body), vec!["a"]);
}

#[test]
fn rebuilds_a_sqlite_table_and_preserves_data_indexes_and_triggers() {
    let session = SqliteSession::open_in_memory().unwrap();
    session
        .execute(
            "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, age TEXT)",
            10,
        )
        .unwrap();
    session
        .execute("CREATE INDEX idx_users_name ON users(name)", 10)
        .unwrap();
    session
        .execute(
            "CREATE TRIGGER users_ai AFTER INSERT ON users BEGIN SELECT 1; END",
            10,
        )
        .unwrap();
    session
        .execute(
            "INSERT INTO users (id, name, age) VALUES (1, 'a', '1'), (2, 'b', '2')",
            10,
        )
        .unwrap();

    let plan = sqlite_rebuild_plan(
        &session,
        "users",
        "id INTEGER PRIMARY KEY, name TEXT NOT NULL, age INTEGER",
        "",
    )
    .unwrap();
    assert_eq!(plan.copy_columns, vec!["id", "name", "age"]);
    assert!(plan.temp_table.starts_with("__dbcraft_rebuild_users"));

    session.execute("PRAGMA foreign_keys = OFF", 1).unwrap();
    session.execute("PRAGMA legacy_alter_table = ON", 1).unwrap();
    let statements = plan
        .statements
        .iter()
        .map(|sql| ParamStatement::new(sql.clone(), Vec::new()))
        .collect::<Vec<_>>();
    session.execute_params_batch(&statements).unwrap();
    session.execute("PRAGMA legacy_alter_table = OFF", 1).unwrap();
    session.execute("PRAGMA foreign_keys = ON", 1).unwrap();

    let rows = session
        .execute(
            "SELECT id, name, age, typeof(age) FROM users ORDER BY id",
            10,
        )
        .unwrap();
    assert_eq!(rows.rows.len(), 2);
    assert_eq!(rows.rows[1][1], DbValue::Text("b".into()));
    assert_eq!(rows.rows[0][2], DbValue::Integer(1));
    assert_eq!(rows.rows[0][3], DbValue::Text("integer".into()));

    let index = session
        .execute(
            "SELECT name FROM sqlite_schema WHERE type = 'index' AND name = 'idx_users_name'",
            10,
        )
        .unwrap();
    assert_eq!(index.rows.len(), 1);
    let trigger = session
        .execute(
            "SELECT name FROM sqlite_schema WHERE type = 'trigger' AND name = 'users_ai'",
            10,
        )
        .unwrap();
    assert_eq!(trigger.rows.len(), 1);
    let temp = session
        .execute(
            "SELECT name FROM sqlite_schema WHERE name LIKE '__dbcraft_rebuild%'",
            10,
        )
        .unwrap();
    assert!(temp.rows.is_empty());
}

fn live_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.trim().is_empty())
}

fn live_mssql_session() -> Option<MssqlSession> {
    let host = live_env("DBCRAFT_MSSQL_HOST")?;
    let config = MssqlConfig {
        host,
        port: live_env("DBCRAFT_MSSQL_PORT")
            .and_then(|value| value.parse().ok())
            .unwrap_or(1433),
        user: live_env("DBCRAFT_MSSQL_USER")?,
        password: live_env("DBCRAFT_MSSQL_PASSWORD").unwrap_or_default(),
        database: live_env("DBCRAFT_MSSQL_DATABASE"),
        instance: live_env("DBCRAFT_MSSQL_INSTANCE"),
    };
    Some(MssqlSession::connect(config).expect("connect to live MSSQL"))
}

fn live_mysql_session() -> Option<MysqlSession> {
    let host = live_env("DBCRAFT_MYSQL_HOST")?;
    let config = MysqlConfig {
        host,
        port: live_env("DBCRAFT_MYSQL_PORT")
            .and_then(|value| value.parse().ok())
            .unwrap_or(3306),
        user: live_env("DBCRAFT_MYSQL_USER")?,
        password: live_env("DBCRAFT_MYSQL_PASSWORD").unwrap_or_default(),
        database: live_env("DBCRAFT_MYSQL_DATABASE"),
        tls: live_env("DBCRAFT_MYSQL_TLS")
            .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true")),
    };
    Some(MysqlSession::connect(config).expect("connect to live MySQL"))
}

#[test]
#[ignore = "requires DBCRAFT_MSSQL_* environment variables"]
fn live_mssql_metadata_ddl_agent_and_system_toggle() {
    let Some(session) = live_mssql_session() else {
        return;
    };
    let _ = session.execute(
        "IF OBJECT_ID('dbo.dbcraft_verify_meta', 'U') IS NOT NULL \
         DROP TABLE dbo.dbcraft_verify_meta",
        10,
    );
    session
        .execute(
            "CREATE TABLE dbo.dbcraft_verify_meta (\
               id INT IDENTITY(1,1) PRIMARY KEY, \
               name NVARCHAR(50) COLLATE Chinese_PRC_CI_AS NOT NULL DEFAULT (N''), \
               amount INT NOT NULL, \
               CONSTRAINT CK_dbcraft_verify_amount CHECK (amount >= 0))",
            10,
        )
        .unwrap();
    session
        .execute(
            "CREATE INDEX IX_dbcraft_verify_name ON dbo.dbcraft_verify_meta(name) \
             INCLUDE (amount) WHERE amount > 0",
            10,
        )
        .unwrap();
    session
        .execute(
            "EXEC sp_addextendedproperty @name=N'MS_Description', @value=N'verify table', \
             @level0type=N'SCHEMA', @level0name=N'dbo', \
             @level1type=N'TABLE', @level1name=N'dbcraft_verify_meta'",
            10,
        )
        .unwrap();
    session
        .execute(
            "EXEC sp_addextendedproperty @name=N'MS_Description', @value=N'名称', \
             @level0type=N'SCHEMA', @level0name=N'dbo', \
             @level1type=N'TABLE', @level1name=N'dbcraft_verify_meta', \
             @level2type=N'COLUMN', @level2name=N'name'",
            10,
        )
        .unwrap();

    let metadata = Metadata::load_mssql(&session, false);
    assert_eq!(metadata.error, None);
    let current_database = metadata.current_database.clone().unwrap();
    let table = metadata
        .find_table(Some(&current_database), Some("dbo"), "dbcraft_verify_meta")
        .expect("verify table in metadata");
    assert_eq!(table.comment.as_deref(), Some("verify table"));
    assert_eq!(
        table.columns[1].collation.as_deref(),
        Some("Chinese_PRC_CI_AS")
    );
    assert_eq!(table.columns[1].comment.as_deref(), Some("名称"));
    assert!(table.columns[0].auto_increment);
    assert_eq!(table.check_constraints.len(), 1);
    let index = table
        .indexes
        .iter()
        .find(|index| index.name == "IX_dbcraft_verify_name")
        .expect("verify index");
    assert_eq!(index.included, vec!["amount".to_string()]);
    assert!(
        index
            .filter
            .as_deref()
            .is_some_and(|filter| filter.contains("amount"))
    );
    let ddl = mssql_table_view_ddl(table, &[]);
    assert!(ddl.contains("COLLATE Chinese_PRC_CI_AS"));
    assert!(ddl.contains("INCLUDE ([amount])"));
    assert!(ddl.contains("sp_addextendedproperty"));
    assert!(ddl.contains("@value=N'verify table'"));
    assert!(ddl.contains("@level2name=N'name'"));

    let jobs = parse_agent_jobs(&session.execute(mssql_agent_jobs_sql(), 100).unwrap());
    if let Some(job) = jobs.first() {
        let log_result = session
            .execute(&mssql_agent_job_logs_sql(Some(&job.name)), 100)
            .unwrap();
        let entries = parse_agent_job_logs(&log_result);
        if !log_result.rows.is_empty() {
            assert!(!entries.is_empty());
            assert!(!entries[0].status_label().is_empty());
        }
    }

    let all = Metadata::load_mssql(&session, true);
    assert!(all.databases.iter().any(|database| database == "master"));
    assert!(
        all.routines
            .iter()
            .any(|routine| routine.schema.as_deref() == Some("sys"))
    );

    session
        .execute("DROP TABLE dbo.dbcraft_verify_meta", 10)
        .unwrap();
    let metadata = Metadata::load_mssql(&session, false);
    assert!(
        metadata
            .find_table(Some(&current_database), Some("dbo"), "dbcraft_verify_meta")
            .is_none()
    );
}

#[test]
#[ignore = "requires DBCRAFT_MSSQL_* environment variables"]
fn live_mssql_transactions_and_exec_plans() {
    let Some(session) = live_mssql_session() else {
        return;
    };
    session
        .execute(mssql_tx_sql(MssqlTxAction::Begin), 1)
        .unwrap();
    let count = session.execute("SELECT @@TRANCOUNT", 10).unwrap();
    assert_eq!(count.rows[0][0].display(), "1");
    session
        .execute(mssql_tx_sql(MssqlTxAction::Rollback), 1)
        .unwrap();
    let count = session.execute("SELECT @@TRANCOUNT", 10).unwrap();
    assert_eq!(count.rows[0][0].display(), "0");

    session
        .execute(
            "IF OBJECT_ID('dbo.dbcraft_verify_plan_proc', 'P') IS NOT NULL \
             DROP PROCEDURE dbo.dbcraft_verify_plan_proc",
            10,
        )
        .unwrap();
    session
        .execute(
            "IF OBJECT_ID('dbo.dbcraft_verify_plan_table', 'U') IS NOT NULL \
             DROP TABLE dbo.dbcraft_verify_plan_table",
            10,
        )
        .unwrap();
    session
        .execute(
            "CREATE TABLE dbo.dbcraft_verify_plan_table (\
               id INT PRIMARY KEY, note NVARCHAR(50)); \
             INSERT INTO dbo.dbcraft_verify_plan_table VALUES (1, N'a'), (2, N'b');",
            10,
        )
        .unwrap();
    session
        .execute(
            "CREATE PROCEDURE dbo.dbcraft_verify_plan_proc AS \
             BEGIN SET NOCOUNT ON; \
               SELECT * FROM dbo.dbcraft_verify_plan_table; \
               SELECT TOP 1 * FROM dbo.dbcraft_verify_plan_table ORDER BY id DESC; \
             END",
            10,
        )
        .unwrap();

    let estimated = session
        .estimated_plans("EXEC dbo.dbcraft_verify_plan_proc")
        .unwrap();
    let estimated_xml = estimated.join("\n");
    assert!(estimated_xml.matches("<RelOp").count() >= 2);
    let estimated_view = PlanView::from_mssql_showplan_xml(&estimated_xml).unwrap();
    assert!(estimated_view.to_svg().contains("Clustered Index Scan"));
    assert!(estimated_xml.contains("dbcraft_verify_plan_table"));

    // 两条没有分号 / GO 的 T-SQL 语句在同一个批处理里：Showplan 返回一个
    // XML，其中有两个顶层 StmtSimple，必须拆成两个计划而不是合并成一个。
    let batch_sql = "SELECT TOP 1 * FROM dbo.dbcraft_verify_plan_table\n\
         SELECT TOP 1 * FROM dbo.dbcraft_verify_plan_table ORDER BY id DESC";
    let batch_docs = session.estimated_plans(batch_sql).unwrap();
    let batch_parts = PlanView::mssql_statement_plans(&batch_docs.join("\n"));
    assert_eq!(batch_parts.len(), 2, "no-semicolon T-SQL batch must expose two plans");
    assert!(batch_parts[0].result.is_ok());
    assert!(batch_parts[1].result.is_ok());
    assert_eq!(
        batch_parts[0].statement_text.as_deref(),
        Some("SELECT TOP 1 * FROM dbo.dbcraft_verify_plan_table")
    );
    assert!(
        batch_parts[1]
            .statement_text
            .as_deref()
            .is_some_and(|text| text.contains("ORDER BY id DESC"))
    );

    let actual = session
        .actual_plan("EXEC dbo.dbcraft_verify_plan_proc")
        .unwrap();
    assert!(actual.matches("<RelOp").count() >= 2);
    let actual_view = PlanView::from_mssql_showplan_xml(&actual).unwrap();
    let actual_svg = actual_view.to_svg();
    assert!(actual_svg.contains("Clustered Index Scan"));
    assert!(actual.contains("ActualRows"));

    session
        .execute("DROP PROCEDURE dbo.dbcraft_verify_plan_proc", 10)
        .unwrap();
    session
        .execute("DROP TABLE dbo.dbcraft_verify_plan_table", 10)
        .unwrap();
}

#[test]
#[ignore = "requires DBCRAFT_MYSQL_* environment variables"]
fn live_mysql_routine_rename_and_user_export() {
    let Some(session) = live_mysql_session() else {
        return;
    };
    let _ = session.execute(
        "DROP PROCEDURE IF EXISTS `dbcraft_verify_rename_old`",
        10,
    );
    let _ = session.execute(
        "DROP PROCEDURE IF EXISTS `dbcraft_verify_rename_new`",
        10,
    );
    session
        .execute(
            "CREATE PROCEDURE `dbcraft_verify_rename_old`(IN p_id INT) BEGIN SELECT p_id; END",
            10,
        )
        .unwrap();
    let shown = session
        .execute("SHOW CREATE PROCEDURE `dbcraft_verify_rename_old`", 10)
        .unwrap();
    let definition = shown.rows[0][2].display();
    let renamed =
        rename_mysql_routine_definition(&definition, RoutineKind::Procedure, "dbcraft_verify_rename_new")
            .unwrap();
    assert!(renamed.contains("dbcraft_verify_rename_new"));
    assert!(!renamed.contains("dbcraft_verify_rename_old"));
    session.execute(&renamed, 10).unwrap();
    session
        .execute("DROP PROCEDURE `dbcraft_verify_rename_old`", 10)
        .unwrap();
    let routines = session
        .execute(
            "SELECT ROUTINE_NAME FROM information_schema.ROUTINES \
             WHERE ROUTINE_SCHEMA = DATABASE() \
               AND ROUTINE_NAME IN ('dbcraft_verify_rename_old', 'dbcraft_verify_rename_new')",
            10,
        )
        .unwrap();
    assert_eq!(routines.rows.len(), 1);
    assert_eq!(routines.rows[0][0].display(), "dbcraft_verify_rename_new");
    session
        .execute("DROP PROCEDURE `dbcraft_verify_rename_new`", 10)
        .unwrap();

    let mut export = Vec::new();
    crate::features::db_export::write_mysql_users(&session, &mut export)
        .expect("export MySQL users and privileges");
    let text = String::from_utf8(export).unwrap();
    assert!(text.contains("CREATE USER"));
    assert!(text.contains("GRANT "));
    assert!(text.contains("FLUSH PRIVILEGES;"));
}

#[test]
#[ignore = "requires DBCRAFT_MSSQL_* and DBCRAFT_LIVE_AGENT=1 (creates and deletes a temp msdb job)"]
fn live_mssql_agent_actions() {
    if live_env("DBCRAFT_LIVE_AGENT").as_deref() != Some("1") {
        return;
    }
    let Some(session) = live_mssql_session() else {
        return;
    };
    const JOB: &str = "dbcraft_verify_agent_job";
    let job_sql = format!("N{}", sql_string_literal(JOB));
    let cleanup = |session: &MssqlSession| {
        let _ = session.execute(
            &format!(
                "IF EXISTS (SELECT 1 FROM msdb.dbo.sysjobs WHERE name = {job_sql}) \
                 EXEC msdb.dbo.sp_delete_job @job_name = {job_sql}, \
                      @delete_unused_schedule = 1"
            ),
            10,
        );
    };
    cleanup(&session);
    session
        .execute(
            &format!(
                "EXEC msdb.dbo.sp_add_job @job_name = {job_sql}, @enabled = 0, \
                 @description = N'DBCraft temporary verification job'"
            ),
            10,
        )
        .unwrap();
    session
        .execute(
            &format!(
                "EXEC msdb.dbo.sp_add_jobstep @job_name = {job_sql}, @step_id = 1, \
                 @step_name = N'wait', @subsystem = N'TSQL', \
                 @command = N'WAITFOR DELAY ''00:00:20''', @database_name = N'master'"
            ),
            10,
        )
        .unwrap();
    let server = session
        .execute(
            "SELECT CAST(SERVERPROPERTY('ServerName') AS nvarchar(128))",
            10,
        )
        .unwrap()
        .rows
        .first()
        .and_then(|row| row.first())
        .map(DbValue::display)
        .expect("server name");
    session
        .execute(
            &format!(
                "EXEC msdb.dbo.sp_add_jobserver @job_name = {job_sql}, \
                 @server_name = N{}",
                sql_string_literal(&server)
            ),
            10,
        )
        .unwrap();
    let enabled = |session: &MssqlSession| -> bool {
        let result = session
            .execute(
                &format!(
                    "SELECT enabled FROM msdb.dbo.sysjobs WHERE name = {job_sql}"
                ),
                10,
            )
            .unwrap();
        matches!(result.rows.first().and_then(|row| row.first()), Some(DbValue::Integer(1)))
    };
    session
        .execute(&mssql_agent_action_sql(AgentAction::Enable, JOB), 10)
        .unwrap();
    assert!(enabled(&session));
    session
        .execute(&mssql_agent_action_sql(AgentAction::Disable, JOB), 10)
        .unwrap();
    assert!(!enabled(&session));
    session
        .execute(&mssql_agent_action_sql(AgentAction::Enable, JOB), 10)
        .unwrap();
    assert!(enabled(&session));

    match session.execute(&mssql_agent_action_sql(AgentAction::Start, JOB), 10) {
        Ok(_) => {
            std::thread::sleep(std::time::Duration::from_millis(800));
            let stop = session.execute(&mssql_agent_action_sql(AgentAction::Stop, JOB), 10);
            let _ = stop;
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        Err(error) => {
            println!("SQL Server Agent start skipped: {error}");
        }
    }
    cleanup(&session);
    let remaining = session
        .execute(
            &format!("SELECT COUNT(*) FROM msdb.dbo.sysjobs WHERE name = {job_sql}"),
            10,
        )
        .unwrap();
    assert_eq!(
        remaining.rows.first().and_then(|row| row.first()).map(DbValue::display).as_deref(),
        Some("0")
    );
}

fn design_tab_test_app() -> (DbCraftApp, egui::Context, PathBuf, u64, TableRef) {
    let (mut app, ctx, data_dir) = test_app();
    let db_path = data_dir.join("design.db");
    {
        let session = SqliteSession::open(&db_path).unwrap();
        session
            .execute(
                "CREATE TABLE users (\
                   id INTEGER PRIMARY KEY, \
                   email TEXT NOT NULL, \
                   note TEXT)",
                10,
            )
            .unwrap();
    }
    let target = db_path.to_string_lossy().to_string();
    let id = app
        .connections
        .add("design-db", ConnectionKind::Sqlite, target.clone());
    app.metadata.insert(id, Metadata::load(&target));
    let table = TableRef {
        database: None,
        schema: None,
        name: "users".into(),
    };
    app.handle_tree_action(
        &ctx,
        TreeAction::ShowTableStructure(id, table.clone()),
    );
    (app, ctx, data_dir, id, table)
}

fn design_tab_frame(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    time: &mut f64,
) -> egui::FullOutput {
    *time += 1.0 / 60.0;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1400.0, 950.0),
        )),
        time: Some(*time),
        events: Vec::new(),
        ..Default::default()
    };
    let mut output = ctx.run_ui(raw, |ui| {
        app.show_table_design_tab(ui);
    });
    output.textures_delta.clear();
    output
}

#[test]
fn table_design_tab_contains_moved_ddl_actions() {
    let (mut app, ctx, data_dir, _id, _table) = design_tab_test_app();
    let mut time = 0.0;
    let mut texts = Vec::new();
    for _ in 0..2 {
        texts = output_texts(&design_tab_frame(&ctx, &mut app, &mut time));
    }
    for expected in [
        "表设计 · users",
        "添加列…",
        "编辑列属性…",
        "重命名列…",
        "修改列类型…",
        "删除列…",
        "新建索引…",
        "新建外键…",
        "新建检查约束…",
        "新建触发器…",
        "重命名表…",
        "重建表…",
        "清空表…",
        "查看 SQL",
        "复制 DDL",
        "刷新结构",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "missing design tab action {expected}: {texts:?}"
        );
    }
    assert!(
        !texts.iter().any(|text| text == "表注释…"),
        "SQLite design tab must hide the unsupported table comment action: {texts:?}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn design_tab_column_actions_preselect_selected_column() {
    let (mut app, ctx, data_dir, id, table) = design_tab_test_app();

    app.handle_tree_action(
        &ctx,
        TreeAction::RenameColumn(id, table.clone(), Some("email".into())),
    );
    let rename = app.rename_column_dialog.as_ref().expect("rename dialog");
    assert_eq!(rename.column.as_deref(), Some("email"));
    assert_eq!(rename.new_name, "email");
    app.rename_column_dialog = None;

    app.handle_tree_action(
        &ctx,
        TreeAction::ModifyColumn(id, table.clone(), Some("email".into())),
    );
    let modify = app.modify_column_dialog.as_ref().expect("modify dialog");
    assert_eq!(modify.column.as_deref(), Some("email"));
    assert!(modify.data_type.eq_ignore_ascii_case("TEXT"));
    app.modify_column_dialog = None;

    app.handle_tree_action(
        &ctx,
        TreeAction::DropColumn(id, table.clone(), Some("note".into())),
    );
    let drop_draft = app.drop_column_dialog.as_ref().expect("drop dialog");
    assert_eq!(drop_draft.column.as_deref(), Some("note"));
    app.drop_column_dialog = None;

    app.handle_tree_action(
        &ctx,
        TreeAction::DropColumn(id, table, Some("missing".into())),
    );
    let drop_draft = app.drop_column_dialog.as_ref().expect("drop dialog");
    assert_eq!(drop_draft.column, None);

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_create_table_dialog_exposes_schema_field() {
    let (mut app, ctx, data_dir) = test_app();
    let id = app
        .connections
        .add("mssql-db", ConnectionKind::Mssql, "127.0.0.1:1433");
    app.metadata.insert(
        id,
        Metadata {
            current_database: Some("appdb".into()),
            current_schema: Some("sales".into()),
            ..Metadata::default()
        },
    );
    app.open_create_table_dialog(id);
    assert_eq!(
        app.create_table_dialog
            .as_ref()
            .and_then(|draft| draft.schema.as_deref()),
        Some("sales")
    );
    let mut time = 0.0;
    let mut texts = Vec::new();
    for _ in 0..2 {
        time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 760.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            app.show_create_table_window(ui.ctx());
        });
        output.textures_delta.clear();
        texts = output_texts(&output);
    }
    assert!(
        texts.iter().any(|text| text == "Schema"),
        "MSSQL create-table dialog must show a Schema field: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "sales"),
        "schema value must be shown in the dialog: {texts:?}"
    );

    let fallback_id = app
        .connections
        .add("mssql-fallback", ConnectionKind::Mssql, "127.0.0.1:1433");
    app.open_create_table_dialog(fallback_id);
    assert_eq!(
        app.create_table_dialog
            .as_ref()
            .and_then(|draft| draft.schema.as_deref()),
        Some("dbo")
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

fn create_table_frame(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    events: Vec<egui::Event>,
    time: &mut f64,
) -> egui::FullOutput {
    *time += 1.0 / 60.0;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 1200.0),
        )),
        time: Some(*time),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(raw, |ui| {
        app.show_create_table_window(ui.ctx());
    });
    output.textures_delta.clear();
    output
}

#[test]
fn create_table_dialog_keeps_autoincrement_and_uses_dialect_default_types() {
    for (kind, target, id_type, name_type, add_type, auto_sql) in [
        (
            ConnectionKind::Sqlite,
            "sqlite",
            "INTEGER",
            "TEXT",
            "TEXT",
            "PRIMARY KEY AUTOINCREMENT",
        ),
        (
            ConnectionKind::Mysql,
            "mysql",
            "BIGINT",
            "VARCHAR(255)",
            "VARCHAR(255)",
            "AUTO_INCREMENT",
        ),
        (
            ConnectionKind::Mssql,
            "mssql",
            "INT",
            "NVARCHAR(255)",
            "NVARCHAR(255)",
            "IDENTITY(1,1)",
        ),
    ] {
        let (mut app, ctx, data_dir) = test_app();
        let id = app.connections.add("target", kind, target);
        if kind == ConnectionKind::Mssql {
            app.metadata.insert(
                id,
                Metadata {
                    current_database: Some("appdb".into()),
                    current_schema: Some("dbo".into()),
                    ..Metadata::default()
                },
            );
        }
        app.open_create_table_dialog(id);
        let mut time = 0.0;
        let _ = create_table_frame(&ctx, &mut app, vec![], &mut time);
        let draft = app.create_table_dialog.as_ref().expect("draft");
        assert_eq!(draft.columns[0].data_type, id_type, "{kind:?}");
        assert_eq!(draft.columns[1].data_type, name_type, "{kind:?}");
        assert!(
            draft.columns[0].autoincrement,
            "{kind:?} default primary key must stay auto increment after rendering"
        );
        let sql = create_table_sql(draft).unwrap();
        assert!(sql.contains(auto_sql), "{kind:?}: {sql}");
        assert_eq!(create_table_default_type(kind), add_type, "{kind:?}");
        let existing = [
            test_column("id", id_type, true),
            test_column("column_3", add_type, false),
        ];
        assert_eq!(
            next_create_column_name(&existing),
            "column_4",
            "{kind:?} must skip an existing auto column name"
        );

        drop(app);
        drop(ctx);
        let _ = std::fs::remove_dir_all(data_dir);
    }
}

#[test]
fn create_table_dialog_shows_columns_actions_without_scrolling() {
    let (mut app, ctx, data_dir) = test_app();
    let id = app
        .connections
        .add("mssql", ConnectionKind::Mssql, "127.0.0.1:1433");
    app.metadata.insert(
        id,
        Metadata {
            current_database: Some("appdb".into()),
            current_schema: Some("dbo".into()),
            ..Metadata::default()
        },
    );
    app.open_create_table_dialog(id);
    let mut time = 0.0;
    let mut texts = Vec::new();
    for _ in 0..2 {
        time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 760.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            app.show_create_table_window(ui.ctx());
        });
        output.textures_delta.clear();
        texts = output_texts(&output);
    }
    for expected in ["表名", "Schema", "列定义", "添加列", "SQL 预览", "创建", "取消"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "new table dialog must show {expected} without scrolling: {texts:?}"
        );
    }

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn create_table_dialog_add_column_button_adds_column() {
    let (mut app, ctx, data_dir) = test_app();
    let id = app
        .connections
        .add("mssql", ConnectionKind::Mssql, "127.0.0.1:1433");
    app.metadata.insert(
        id,
        Metadata {
            current_database: Some("appdb".into()),
            current_schema: Some("dbo".into()),
            ..Metadata::default()
        },
    );
    app.open_create_table_dialog(id);
    let mut time = 0.0;
    let _ = create_table_frame(&ctx, &mut app, vec![], &mut time);
    let output = create_table_frame(&ctx, &mut app, vec![], &mut time);
    let rect = accesskit_rect(&output, "添加列").expect("add column button");
    let pos = rect.center();
    let _ = create_table_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(pos)],
        &mut time,
    );
    let _ = create_table_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
        &mut time,
    );
    let _ = create_table_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        &mut time,
    );
    let draft = app
        .create_table_dialog
        .as_ref()
        .expect("draft after clicking add column");
    assert_eq!(draft.columns.len(), 3);
    assert_eq!(draft.columns[2].name, "column_3");
    assert_eq!(draft.columns[2].data_type, "NVARCHAR(255)");

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn data_type_suggestions_follow_dialect_and_rank_matches() {
    let sqlite = data_type_suggestions(ConnectionKind::Sqlite, "inte");
    assert_eq!(sqlite.first().map(String::as_str), Some("INTEGER"));
    assert!(sqlite.iter().any(|item| item == "INTEGER"));
    assert!(!sqlite.iter().any(|item| item == "NVARCHAR(255)"));

    let mysql = data_type_suggestions(ConnectionKind::Mysql, "big");
    assert_eq!(mysql.first().map(String::as_str), Some("BIGINT"));
    assert!(mysql.iter().any(|item| item == "BIGINT UNSIGNED"));

    let mssql = data_type_suggestions(ConnectionKind::Mssql, "NVARCHAR(255)");
    assert_eq!(mssql.first().map(String::as_str), Some("NVARCHAR(255)"));
    assert!(mssql.iter().any(|item| item == "NVARCHAR(MAX)"));
    assert!(mssql.iter().any(|item| item == "NVARCHAR(50)"));
    assert!(!mssql.iter().any(|item| item == "TEXT"));
}

#[test]
fn data_type_input_shows_completion_popup_and_applies_choice() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let id = egui::Id::unique("test-data-type-input");
    let mut value = "NVAR".to_string();
    let mut time = 0.0;
    let render = |events: Vec<egui::Event>, value: &mut String, time: &mut f64| {
        *time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            time: Some(*time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            ui.set_min_size(egui::vec2(600.0, 400.0));
            data_type_input(ui, id, value, ConnectionKind::Mssql, 200.0, 22.0);
        });
        output.textures_delta.clear();
        output
    };
    let _ = render(vec![], &mut value, &mut time);
    ctx.memory_mut(|memory| memory.request_focus(id));
    let mut output = None;
    for _ in 0..3 {
        output = Some(render(vec![], &mut value, &mut time));
    }
    let output = output.expect("rendered frame");
    let texts = output_texts(&output);
    for expected in ["NVARCHAR(255)", "NVARCHAR(MAX)", "NVARCHAR(50)"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "completion popup is missing {expected}: {texts:?}"
        );
    }
    let rect = accesskit_rect(&output, "NVARCHAR(MAX)").expect("suggestion rect");
    let pos = rect.center();
    let _ = render(vec![egui::Event::PointerMoved(pos)], &mut value, &mut time);
    let _ = render(
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
        &mut value,
        &mut time,
    );
    let _ = render(
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        &mut value,
        &mut time,
    );
    assert_eq!(value, "NVARCHAR(MAX)");
}

#[test]
fn create_table_sql_enforces_dialect_autoincrement_rules() {
    let build = |kind, data_type: &str| {
        let mut id = test_column("id", data_type, true);
        id.autoincrement = true;
        CreateTableDraft {
            connection_id: 1,
            kind,
            database: None,
            schema: None,
            name: "t".into(),
            columns: vec![id, test_column("v", "TEXT", false)],
            error: None,
        }
    };
    assert!(
        create_table_sql(&build(ConnectionKind::Sqlite, "INTEGER"))
            .unwrap()
            .contains("PRIMARY KEY AUTOINCREMENT")
    );
    assert!(create_table_sql(&build(ConnectionKind::Sqlite, "INT")).is_err());
    assert!(create_table_sql(&build(ConnectionKind::Sqlite, "BIGINT")).is_err());
    assert!(
        create_table_sql(&build(ConnectionKind::Mysql, "BIGINT"))
            .unwrap()
            .contains("AUTO_INCREMENT")
    );
    assert!(create_table_sql(&build(ConnectionKind::Mysql, "INT UNSIGNED")).is_ok());
    assert!(create_table_sql(&build(ConnectionKind::Mysql, "POINT")).is_err());
    assert!(
        create_table_sql(&build(ConnectionKind::Mssql, "INT"))
            .unwrap()
            .contains("IDENTITY(1,1)")
    );
    assert!(create_table_sql(&build(ConnectionKind::Mssql, "BIGINT")).is_ok());
    assert!(create_table_sql(&build(ConnectionKind::Mssql, "NVARCHAR(255)")).is_err());
}

#[test]
fn create_table_from_dialog_creates_sqlite_table_and_opens_it() {
    let (mut app, ctx, data_dir) = test_app();
    let db_path = data_dir.join("create-flow.db");
    SqliteSession::open(&db_path).unwrap();
    let target = db_path.to_string_lossy().to_string();
    let id = app
        .connections
        .add("create-sqlite", ConnectionKind::Sqlite, target.clone());
    app.metadata.insert(id, Metadata::load(&target));
    app.open_create_table_dialog(id);
    let mut draft = app.create_table_dialog.take().expect("draft");
    draft.name = "orders".into();
    draft.columns = vec![
        NewColumn {
            name: "id".into(),
            data_type: "INTEGER".into(),
            primary_key: true,
            autoincrement: true,
            not_null: true,
            default_value: String::new(),
        },
        NewColumn {
            name: "name".into(),
            data_type: "TEXT".into(),
            primary_key: false,
            autoincrement: false,
            not_null: true,
            default_value: String::new(),
        },
        NewColumn {
            name: "status".into(),
            data_type: "TEXT".into(),
            primary_key: false,
            autoincrement: false,
            not_null: false,
            default_value: "'new'".into(),
        },
    ];
    app.create_table(draft);

    assert!(app.status.contains("已创建表 orders"), "{}", app.status);
    let metadata = app.metadata.get(&id).expect("metadata");
    let table = metadata.find_table(None, None, "orders").expect("metadata table");
    assert_eq!(table.columns.len(), 3);
    assert!(table.columns[0].primary_key);

    let session = SqliteSession::open(&db_path).unwrap();
    let ddl = session
        .execute(
            "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = 'orders'",
            1,
        )
        .unwrap()
        .rows[0][0]
        .display();
    assert!(ddl.contains("AUTOINCREMENT"), "{ddl}");
    session
        .execute("INSERT INTO orders (name) VALUES ('alpha')", 1)
        .unwrap();
    let rows = session
        .execute("SELECT id, name, status FROM orders", 10)
        .unwrap();
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.rows[0][0].display(), "1");
    assert_eq!(rows.rows[0][1].display(), "alpha");
    assert_eq!(rows.rows[0][2].display(), "new");
    assert!(
        app.tabs
            .iter()
            .any(|tab| tab.table.as_ref().is_some_and(|data| data.table == "orders")),
        "created table should open a table tab"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

fn agent_job_dialog_frame(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    events: Vec<egui::Event>,
    time: &mut f64,
) -> egui::FullOutput {
    *time += 1.0 / 60.0;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 900.0),
        )),
        time: Some(*time),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(raw, |ui| app.show_agent_job_dialog(ui.ctx()));
    output.textures_delta.clear();
    output
}

fn accesskit_button_rect(output: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
    let update = output.platform_output.accesskit_update.as_ref()?;
    update.nodes.iter().find_map(|(_, node)| {
        if node.label() != Some(label) || node.role() != egui::accesskit::Role::Button {
            return None;
        }
        let bounds = node.bounds()?;
        Some(egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        ))
    })
}

fn click_agent_job_dialog_button(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    time: &mut f64,
    label: &str,
) {
    let _ = agent_job_dialog_frame(ctx, app, vec![], time);
    let output = agent_job_dialog_frame(ctx, app, vec![], time);
    let rect = accesskit_button_rect(&output, label).unwrap_or_else(|| {
        let texts = output_texts(&output);
        panic!("agent job dialog button {label} not found: {texts:?}")
    });
    let pos = rect.center();
    let _ = agent_job_dialog_frame(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos)],
        time,
    );
    let _ = agent_job_dialog_frame(
        ctx,
        app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
        time,
    );
    let _ = agent_job_dialog_frame(
        ctx,
        app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        time,
    );
    let _ = agent_job_dialog_frame(ctx, app, vec![], time);
}

fn add_mssql_connection(app: &mut DbCraftApp, name: &str) -> u64 {
    app.connections
        .add(name, ConnectionKind::Mssql, "127.0.0.1:1433")
}

fn rendered_agent_job_texts(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    time: &mut f64,
) -> Vec<String> {
    let _ = agent_job_dialog_frame(ctx, app, vec![], time);
    let output = agent_job_dialog_frame(ctx, app, vec![], time);
    output_texts(&output)
}

#[test]
fn mssql_job_dialog_opens_from_tree_action_with_ssms_pages() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-demo");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    let state = app.agent_job_dialog.as_ref().expect("new job dialog");
    assert_eq!(state.draft.connection_id, id);
    assert_eq!(state.draft.page, AgentJobPage::General);
    assert!(!state.draft.is_edit());
    assert!(state.draft.enabled);
    assert_eq!(state.draft.category, DEFAULT_JOB_CATEGORY);
    assert_eq!(state.selected_step, None);
    assert_eq!(state.selected_schedule, None);

    let mut time = 0.0;
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in [
        "新建作业",
        "mssql-demo · SQL Server Agent",
        "常规",
        "步骤",
        "计划",
        "警报",
        "通知",
        "目标",
        "名称",
        "已启用",
        "描述",
        "类别",
        "所有者",
        "取消",
        "复制脚本",
        "创建",
        "SQL 预览",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "new job dialog must show {expected}: {texts:?}"
        );
    }

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_dialog_navigates_pages_and_preserves_input() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-nav");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    {
        let state = app.agent_job_dialog.as_mut().unwrap();
        state.draft.name = "nightly".into();
        state.draft.description = "每日备份与清理".into();
    }
    let mut time = 0.0;
    let _ = agent_job_dialog_frame(&ctx, &mut app, vec![], &mut time);

    for (button, page, marker) in [
        ("步骤", AgentJobPage::Steps, "添加步骤"),
        ("计划", AgentJobPage::Schedules, "添加计划"),
        ("警报", AgentJobPage::Alerts, "警报"),
        (
            "通知",
            AgentJobPage::Notifications,
            "写入 Windows 应用程序事件日志",
        ),
        ("目标", AgentJobPage::Targets, "目标为本地服务器"),
        ("常规", AgentJobPage::General, "名称"),
    ] {
        click_agent_job_dialog_button(&ctx, &mut app, &mut time, button);
        {
            let state = app.agent_job_dialog.as_ref().expect("dialog stays open");
            assert_eq!(state.draft.page, page, "clicking {button} must select page");
            assert_eq!(state.draft.name, "nightly");
            assert_eq!(state.draft.description, "每日备份与清理");
        }
        let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
        assert!(
            texts.iter().any(|text| text == marker),
            "page {button} must show {marker}: {texts:?}"
        );
    }

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_dialog_adds_and_deletes_steps_and_schedules() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-add");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    let mut time = 0.0;
    let _ = agent_job_dialog_frame(&ctx, &mut app, vec![], &mut time);
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "步骤");

    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "添加步骤");
    {
        let state = app.agent_job_dialog.as_ref().unwrap();
        assert_eq!(state.draft.steps.len(), 1);
        assert_eq!(state.selected_step, Some(0));
        assert_eq!(state.draft.steps[0].step_id, 1);
        assert_eq!(state.draft.steps[0].name, "步骤 1");
        assert_eq!(state.draft.start_step_id, 1);
    }
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "添加步骤");
    {
        let state = app.agent_job_dialog.as_ref().unwrap();
        assert_eq!(state.draft.steps.len(), 2);
        assert_eq!(state.selected_step, Some(1));
        assert_eq!(state.draft.steps[1].step_id, 2);
        assert_eq!(state.draft.steps[1].name, "步骤 2");
    }
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "删除步骤");
    {
        let state = app.agent_job_dialog.as_ref().unwrap();
        assert_eq!(state.draft.steps.len(), 1);
        assert_eq!(state.selected_step, Some(0));
        assert_eq!(state.draft.start_step_id, 1);
    }
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "删除步骤");
    {
        let state = app.agent_job_dialog.as_ref().unwrap();
        assert!(state.draft.steps.is_empty());
        assert_eq!(state.selected_step, None);
        assert_eq!(state.draft.start_step_id, 0);
    }

    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "计划");
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "添加计划");
    {
        let state = app.agent_job_dialog.as_ref().unwrap();
        assert_eq!(state.draft.schedules.len(), 1);
        assert_eq!(state.selected_schedule, Some(0));
        assert_eq!(state.draft.schedules[0].name, "计划 1");
        assert_eq!(state.draft.schedules[0].freq_type, 4);
    }
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "删除计划");
    {
        let state = app.agent_job_dialog.as_ref().unwrap();
        assert!(state.draft.schedules.is_empty());
        assert_eq!(state.selected_schedule, None);
    }

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_dialog_step_advanced_editor_is_exposed() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-step");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    let mut time = 0.0;
    let _ = agent_job_dialog_frame(&ctx, &mut app, vec![], &mut time);
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "步骤");
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "添加步骤");

    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in [
        "步骤名称",
        "类型",
        "数据库",
        "运行身份（代理）",
        "数据库用户名",
        "命令",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "step basic editor must show {expected}: {texts:?}"
        );
    }

    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "高级");
    assert_eq!(
        app.agent_job_dialog.as_ref().unwrap().step_page,
        AgentJobStepPage::Advanced
    );
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in [
        "成功时操作",
        "失败时操作",
        "重试次数",
        "重试间隔（分钟）",
        "操作系统运行优先级",
        "命令执行成功代码",
        "输出文件",
        "附加参数",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "step advanced editor must show {expected}: {texts:?}"
        );
    }

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_dialog_schedule_controls_and_summary_are_exposed() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-schedule");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    let mut time = 0.0;
    let _ = agent_job_dialog_frame(&ctx, &mut app, vec![], &mut time);
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "计划");
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "添加计划");

    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in [
        "计划名称",
        "已启用",
        "安排方式",
        "重复执行",
        "一次性",
        "计划类型",
        "每天间隔（天）",
        "每日频率",
        "执行时间",
        "持续时间",
        "开始日期",
        "无结束日期",
        "结束日期",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "schedule editor must show {expected}: {texts:?}"
        );
    }
    assert!(
        texts.iter().any(|text| text.starts_with("摘要：每天 00:00:00")),
        "default daily schedule summary must be visible: {texts:?}"
    );

    {
        let state = app.agent_job_dialog.as_mut().unwrap();
        let schedule = &mut state.draft.schedules[0];
        schedule.freq_subday_type = 4;
        schedule.freq_subday_interval = 10;
        schedule.active_start_time = "010000".into();
        schedule.active_end_time = "050000".into();
    }
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in ["间隔", "开始时间", "结束时间"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "sub-day recurring schedule must show {expected}: {texts:?}"
        );
    }
    assert!(
        texts.iter().any(|text| text.contains("摘要：每天，每 10 分钟")),
        "sub-day summary must mention interval: {texts:?}"
    );

    {
        let state = app.agent_job_dialog.as_mut().unwrap();
        let schedule = &mut state.draft.schedules[0];
        schedule.set_one_time(true);
        schedule.active_start_date = "20261221".into();
        schedule.active_start_time = "023000".into();
    }
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in ["发生日期", "发生时间"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "one-time schedule must show {expected}: {texts:?}"
        );
    }
    assert!(
        texts
            .iter()
            .any(|text| text.contains("摘要：一次性 2026-12-21 02:30:00")),
        "one-time summary must show date and time: {texts:?}"
    );

    {
        let state = app.agent_job_dialog.as_mut().unwrap();
        let schedule = &mut state.draft.schedules[0];
        schedule.set_one_time(false);
        schedule.set_freq_type(32);
        schedule.freq_interval = 1;
        schedule.freq_relative_interval = 16;
        schedule.freq_recurrence_factor = 1;
        schedule.freq_subday_type = 1;
        schedule.active_start_time = "030000".into();
    }
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in ["每月", "反复出现（月）", "执行时间"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "monthly relative schedule must show {expected}: {texts:?}"
        );
    }
    assert!(
        texts
            .iter()
            .any(|text| text.contains("摘要：每月最后一个周日 03:00:00")),
        "monthly relative summary must update: {texts:?}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_dialog_reorders_steps_with_up_down_buttons() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-reorder");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    let mut time = 0.0;
    let _ = agent_job_dialog_frame(&ctx, &mut app, vec![], &mut time);
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "步骤");
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "添加步骤");
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "添加步骤");
    {
        let state = app.agent_job_dialog.as_mut().unwrap();
        state.draft.steps[0].name = "第一步".into();
        state.draft.steps[0].command = "SELECT 1;".into();
        state.draft.steps[1].name = "第二步".into();
        state.draft.steps[1].command = "SELECT 2;".into();
    }
    let _ = rendered_agent_job_texts(&ctx, &mut app, &mut time);

    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "上移");
    {
        let state = app.agent_job_dialog.as_ref().unwrap();
        let names: Vec<&str> = state
            .draft
            .steps
            .iter()
            .map(|step| step.name.as_str())
            .collect();
        assert_eq!(names, vec!["第二步", "第一步"]);
        assert_eq!(state.selected_step, Some(0));
        assert_eq!(state.draft.steps[0].step_id, 1);
        assert_eq!(state.draft.steps[1].step_id, 2);
        assert_eq!(state.draft.start_step_id, 2);
    }

    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "下移");
    {
        let state = app.agent_job_dialog.as_ref().unwrap();
        let names: Vec<&str> = state
            .draft
            .steps
            .iter()
            .map(|step| step.name.as_str())
            .collect();
        assert_eq!(names, vec!["第一步", "第二步"]);
        assert_eq!(state.selected_step, Some(1));
        assert_eq!(state.draft.start_step_id, 1);
    }

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}
#[test]
fn mssql_job_dialog_notifications_and_targets_are_exposed() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-notify");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    let mut time = 0.0;
    let _ = agent_job_dialog_frame(&ctx, &mut app, vec![], &mut time);
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "通知");
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in [
        "写入 Windows 应用程序事件日志",
        "电子邮件",
        "寻呼",
        "网络发送",
        "作业完成时自动删除",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "notifications page must show {expected}: {texts:?}"
        );
    }

    {
        let draft = &mut app.agent_job_dialog.as_mut().unwrap().draft;
        draft.notify_level_email = 2;
        draft.notify_email_operator = "ops@example.com".into();
    }
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in ["操作员", "ops@example.com", "通知时机"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "enabled email notification must show {expected}: {texts:?}"
        );
    }

    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "目标");
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in [
        "目标为本地服务器",
        "目标为多台服务器（MSX）",
        "作业将在本地服务器 (local) 上运行。",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "targets page must show {expected}: {texts:?}"
        );
    }
    {
        let draft = &mut app.agent_job_dialog.as_mut().unwrap().draft;
        draft.multi_server = true;
        draft.targets = vec!["srv1".into(), "srv2".into()];
    }
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in ["添加目标", "1. srv1", "2. srv2", "移除"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "multi-server targets page must show {expected}: {texts:?}"
        );
    }

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_dialog_validation_error_switches_to_page_and_stays_open() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-invalid");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    let mut time = 0.0;
    let _ = agent_job_dialog_frame(&ctx, &mut app, vec![], &mut time);

    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "创建");
    {
        let state = app.agent_job_dialog.as_ref().expect("dialog stays open");
        assert_eq!(state.draft.page, AgentJobPage::General);
        assert_eq!(state.error.as_deref(), Some("作业名称不能为空。"));
    }

    {
        let state = app.agent_job_dialog.as_mut().unwrap();
        state.draft.name = "nightly".into();
        state.add_step();
        state.draft.page = AgentJobPage::Schedules;
    }
    let _ = agent_job_dialog_frame(&ctx, &mut app, vec![], &mut time);
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "创建");
    {
        let state = app.agent_job_dialog.as_ref().expect("dialog stays open");
        assert_eq!(state.draft.page, AgentJobPage::Steps);
        assert_eq!(state.error.as_deref(), Some("步骤「步骤 1」缺少命令。"));
        assert_eq!(state.draft.name, "nightly");
        assert_eq!(state.draft.steps.len(), 1);
    }
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    assert!(
        texts.iter().any(|text| text == "步骤「步骤 1」缺少命令。"),
        "validation error must be visible: {texts:?}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_dialog_preview_and_copy_script() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-preview");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    {
        let state = app.agent_job_dialog.as_mut().unwrap();
        state.draft.name = "nightly".into();
        let step = state.add_step();
        state.draft.steps[step].command = "SELECT 1;".into();
    }
    let mut time = 0.0;
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    assert!(
        texts.iter().any(|text| text == "SQL 预览"),
        "SQL preview heading must be visible: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| {
            text.contains("USE [msdb]")
                && text.contains("msdb.dbo.sp_add_job")
                && text.contains("msdb.dbo.sp_add_jobstep")
        }),
        "SQL preview must render generated create script: {texts:?}"
    );

    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "复制脚本");
    {
        let state = app.agent_job_dialog.as_ref().expect("dialog stays open");
        assert_eq!(state.message.as_deref(), Some("已复制创建脚本"));
        assert!(state.error.is_none());
    }
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    assert!(texts.iter().any(|text| text == "已复制创建脚本"));

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

fn sample_loaded_agent_job(connection_id: u64) -> AgentJobDraft {
    let info = AgentJobCreateInfo {
        name: "nightly's job".into(),
        enabled: false,
        description: "夜间批处理".into(),
        owner_login_name: "sa".into(),
        category_name: "[Uncategorized (Local)]".into(),
        notify_level_eventlog: 2,
        notify_level_email: 1,
        notify_level_netsend: 0,
        notify_level_page: 0,
        delete_level: 0,
        start_step_id: 1,
        notify_email_operator: "ops".into(),
        notify_netsend_operator: String::new(),
        notify_page_operator: String::new(),
    };
    let steps = vec![AgentJobStepInfo {
        step_id: 1,
        step_name: "步骤 1".into(),
        subsystem: "TSQL".into(),
        command: "SELECT 1;".into(),
        additional_parameters: String::new(),
        cmdexec_success_code: 0,
        on_success_action: 1,
        on_success_step_id: 0,
        on_fail_action: 2,
        on_fail_step_id: 0,
        database_name: "master".into(),
        database_user_name: String::new(),
        retry_attempts: 0,
        retry_interval: 0,
        os_run_priority: 0,
        output_file_name: String::new(),
        flags: 0,
        proxy_name: String::new(),
    }];
    let schedules = vec![AgentJobScheduleInfo {
        name: "每日计划".into(),
        enabled: true,
        freq_type: 4,
        freq_interval: 1,
        freq_subday_type: 1,
        freq_subday_interval: 0,
        freq_relative_interval: 0,
        freq_recurrence_factor: 0,
        active_start_date: 20261221,
        active_end_date: 99991231,
        active_start_time: 20000,
        active_end_time: 235959,
    }];
    let servers = vec!["(local)".to_string()];
    let alerts = vec![AgentJobAlert {
        name: "Severity 17".into(),
        severity: 17,
        message_id: 50001,
    }];
    super::agent_job_ui::agent_job_draft_from_loaded(
        connection_id,
        &info,
        &steps,
        &schedules,
        &servers,
        alerts,
    )
}

#[test]
fn mssql_job_dialog_edit_mode_loads_saved_values_and_update_sql() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-edit");
    let draft = sample_loaded_agent_job(id);
    assert!(draft.is_edit());
    assert_eq!(draft.name, "nightly's job");
    assert!(!draft.enabled);
    assert_eq!(draft.description, "夜间批处理");
    assert_eq!(draft.owner_login, "sa");
    assert_eq!(draft.category, "[Uncategorized (Local)]");
    assert_eq!(draft.notify_level_email, 1);
    assert_eq!(draft.notify_email_operator, "ops");
    assert_eq!(draft.start_step_id, 1);
    assert_eq!(draft.steps.len(), 1);
    assert_eq!(draft.steps[0].name, "步骤 1");
    assert_eq!(draft.steps[0].command, "SELECT 1;");
    assert_eq!(draft.steps[0].database_name, "master");
    assert_eq!(draft.schedules.len(), 1);
    assert_eq!(draft.schedules[0].name, "每日计划");
    assert_eq!(draft.schedules[0].active_start_date, "20261221");
    assert_eq!(draft.schedules[0].active_start_time, "020000");
    assert_eq!(draft.schedules[0].active_end_time, "235959");
    assert!(!draft.multi_server);
    assert_eq!(draft.targets, vec!["(local)".to_string()]);
    assert_eq!(draft.alerts.len(), 1);
    assert_eq!(draft.alerts[0].severity, 17);
    let original = draft.original.as_ref().expect("original job");
    assert_eq!(original.name, "nightly's job");
    assert_eq!(original.step_ids, vec![1]);
    assert_eq!(original.schedule_names, vec!["每日计划".to_string()]);
    assert_eq!(original.targets, vec!["(local)".to_string()]);

    let expected_sql = draft.update_sql().unwrap();
    for expected in [
        "SELECT @jobId = job_id FROM msdb.dbo.sysjobs WHERE name = N'nightly''s job'",
        "msdb.dbo.sp_update_job @job_id = @jobId",
        "msdb.dbo.sp_update_jobstep @job_id = @jobId",
        "msdb.dbo.sp_detach_schedule @job_id = @jobId, @schedule_name = N'每日计划'",
        "msdb.dbo.sp_add_jobschedule",
    ] {
        assert!(expected_sql.contains(expected), "missing {expected}: {expected_sql}");
    }
    assert!(!expected_sql.contains("@new_name"));

    app.agent_job_dialog = Some(AgentJobDialogState::new(draft));
    let mut time = 0.0;
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    for expected in ["编辑作业 · nightly's job", "保存", "nightly's job", "夜间批处理"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "edit dialog must show {expected}: {texts:?}"
        );
    }

    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "步骤");
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    assert!(
        texts.iter().any(|text| text.contains("步骤 1")),
        "edit dialog steps page must show saved step: {texts:?}"
    );
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "计划");
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    assert!(
        texts.iter().any(|text| text.contains("每日计划")),
        "edit dialog schedules page must show saved schedule: {texts:?}"
    );
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "警报");
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    assert!(
        texts
            .iter()
            .any(|text| text == "Severity 17 · 严重性 17 · 消息 50001"),
        "edit dialog alerts page must show linked alerts: {texts:?}"
    );
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "通知");
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    assert!(
        texts.iter().any(|text| text == "ops"),
        "edit dialog notifications page must show saved operator: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| {
            text.contains("USE [msdb]")
                && text.contains("msdb.dbo.sp_update_job")
                && text.contains("@jobId")
        }),
        "edit dialog preview must show update SQL: {texts:?}"
    );

    {
        let state = app.agent_job_dialog.as_mut().unwrap();
        state.draft.name = "renamed job".into();
    }
    let _ = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    let state = app.agent_job_dialog.as_ref().unwrap();
    let preview = state.preview_sql().unwrap();
    assert!(preview.contains("@new_name=N'renamed job'"), "{preview}");

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_dialog_submit_failure_keeps_open_with_error() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-save-fail");
    app.handle_tree_action(&ctx, TreeAction::NewAgentJob(id));
    {
        let state = app.agent_job_dialog.as_mut().unwrap();
        state.draft.name = "nightly".into();
        let step = state.add_step();
        state.draft.steps[step].command = "SELECT 1;".into();
    }
    let mut time = 0.0;
    let _ = agent_job_dialog_frame(&ctx, &mut app, vec![], &mut time);
    click_agent_job_dialog_button(&ctx, &mut app, &mut time, "创建");
    let state = app.agent_job_dialog.as_ref().expect("dialog stays open");
    assert_eq!(state.draft.name, "nightly");
    assert_eq!(state.draft.steps.len(), 1);
    let error = state.error.as_deref().expect("execution error");
    assert!(error.contains("保存作业失败"), "{error}");
    assert!(error.contains("缺少密码"), "{error}");
    let texts = rendered_agent_job_texts(&ctx, &mut app, &mut time);
    assert!(
        texts.iter().any(|text| text.contains("保存作业失败")),
        "execution error must be visible: {texts:?}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_dialog_edit_entry_failure_reports_status() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-edit-fail");
    app.handle_tree_action(&ctx, TreeAction::EditAgentJob(id, "nightly".into()));
    assert!(app.agent_job_dialog.is_none());
    assert!(app.status.contains("打开作业「nightly」失败"), "{}", app.status);
    assert!(app.status.contains("缺少密码"), "{}", app.status);

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

fn agent_log_dialog_frame(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    events: Vec<egui::Event>,
    time: &mut f64,
) -> egui::FullOutput {
    agent_log_dialog_frame_with_focus(ctx, app, events, time, true)
}

fn agent_log_dialog_frame_with_focus(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    events: Vec<egui::Event>,
    time: &mut f64,
    focused: bool,
) -> egui::FullOutput {
    *time += 1.0 / 60.0;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 900.0),
        )),
        time: Some(*time),
        focused,
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(raw, |ui| app.show_agent_log_dialog(ui.ctx()));
    output.textures_delta.clear();
    output
}

fn full_app_frame(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    events: Vec<egui::Event>,
    time: &mut f64,
) -> egui::FullOutput {
    *time += 1.0 / 60.0;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 900.0),
        )),
        time: Some(*time),
        events,
        ..Default::default()
    };
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(raw, |ui| {
        <DbCraftApp as eframe::App>::ui(app, ui, &mut frame);
    });
    output.textures_delta.clear();
    output
}

#[test]
fn mssql_job_log_dialog_opens_and_renders_entries() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-logs");
    app.handle_tree_action(
        &ctx,
        TreeAction::ViewAgentLogs(id, Some("DB nightly".into())),
    );
    assert_eq!(app.status, "已打开作业日志 · DB nightly");
    let state = app.agent_log_dialog.as_ref().expect("log dialog");
    assert_eq!(state.connection_id, id);
    assert_eq!(state.job.as_deref(), Some("DB nightly"));
    assert!(
        state
            .error
            .as_deref()
            .is_some_and(|error| error.contains("缺少密码")),
        "missing password must be reported: {:?}",
        state.error
    );

    let mut time = 0.0;
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    for expected in [
        "作业日志",
        "mssql-logs · 作业「DB nightly」 · 最近 200 条",
        "作业筛选",
        "DB nightly",
        "共 0 条记录",
        "刷新",
        "关闭",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "log dialog must show {expected}: {texts:?}"
        );
    }
    assert!(
        texts.iter().any(|text| text.contains("读取作业日志失败：")),
        "log load error must be visible: {texts:?}"
    );
    assert!(accesskit_button_rect(&output, "刷新").is_some());

    {
        let state = app.agent_log_dialog.as_mut().unwrap();
        state.error = None;
        state.entries = vec![
            AgentJobLogEntry {
                job_name: "DB nightly".into(),
                run_date: "20261221".into(),
                run_time: "230000".into(),
                run_duration: 130,
                step_id: 0,
                step_name: "(作业结果)".into(),
                run_status: 1,
                message: "完成".into(),
            },
            AgentJobLogEntry {
                job_name: "DB nightly".into(),
                run_date: "20261221".into(),
                run_time: "020000".into(),
                run_duration: 10000,
                step_id: 1,
                step_name: "步骤 1".into(),
                run_status: 0,
                message: "磁盘已满".into(),
            },
        ];
    }
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    for expected in [
        "共 2 条记录",
        "运行时间",
        "持续时间",
        "作业",
        "步骤",
        "状态",
        "消息",
        "2026-12-21 23:00:00",
        "2026-12-21 02:00:00",
        "00:01:30",
        "01:00:00",
        "DB nightly",
        "0 · (作业结果)",
        "1 · 步骤 1",
        "成功",
        "失败",
        "完成",
        "磁盘已满",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "log dialog must render {expected}: {texts:?}"
        );
    }

    app.agent_log_dialog = None;
    app.handle_tree_action(&ctx, TreeAction::ViewAgentLogs(id, None));
    let state = app.agent_log_dialog.as_ref().expect("agent log dialog");
    assert_eq!(state.job, None);
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    assert!(
        texts
            .iter()
            .any(|text| text == "mssql-logs · SQL Server Agent · 最近 200 条"),
        "agent-level log dialog subtitle must be visible: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text == "全部作业（输入以筛选）"),
        "empty job filter hint must be visible: {texts:?}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_log_dialog_filters_jobs_by_typed_query() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-log-filter");
    app.handle_tree_action(&ctx, TreeAction::ViewAgentLogs(id, None));
    {
        let state = app.agent_log_dialog.as_mut().unwrap();
        state.error = None;
        state.jobs = vec!["backup".into(), "DB nightly".into(), "cleanup".into()];
    }
    let input_id = egui::Id::unique(("agent-log-job-filter", id));
    let mut time = 0.0;
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    ctx.memory_mut(|memory| memory.request_focus(input_id));
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    for expected in ["作业筛选", "全部作业", "backup", "DB nightly", "cleanup"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "job filter popup must show {expected}: {texts:?}"
        );
    }

    let _ = agent_log_dialog_frame(
        &ctx,
        &mut app,
        vec![egui::Event::Text("night".into())],
        &mut time,
    );
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    assert!(
        texts.iter().any(|text| text == "DB nightly"),
        "typed query must keep matching job: {texts:?}"
    );
    for hidden in ["backup", "cleanup", "全部作业"] {
        assert!(
            !texts.iter().any(|text| text == hidden),
            "typed query must hide {hidden}: {texts:?}"
        );
    }

    let _ = agent_log_dialog_frame(
        &ctx,
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        }],
        &mut time,
    );
    let state = app.agent_log_dialog.as_ref().expect("log dialog");
    assert_eq!(state.job.as_deref(), Some("DB nightly"));
    assert_eq!(state.job_query, "DB nightly");
    assert_eq!(app.status, "已筛选作业日志 · DB nightly");

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_log_dialog_job_popup_reopens_after_selection_and_click() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-log-reopen");
    app.handle_tree_action(&ctx, TreeAction::ViewAgentLogs(id, None));
    {
        let state = app.agent_log_dialog.as_mut().unwrap();
        state.error = None;
        state.jobs = vec!["backup".into(), "DB nightly".into(), "cleanup".into()];
    }
    let mut time = 0.0;
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click_agent_log_point(&ctx, &mut app, &mut time, input.center());
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    assert!(
        texts.iter().any(|text| text == "全部作业"),
        "first click on input must open job popup: {texts:?}"
    );

    let backup = accesskit_rect(&output, "backup").expect("backup option");
    click_agent_log_point(&ctx, &mut app, &mut time, backup.center());
    assert_eq!(
        app.agent_log_dialog.as_ref().unwrap().job.as_deref(),
        Some("backup")
    );

    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click_agent_log_point(&ctx, &mut app, &mut time, input.center());
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&output, "调整作业列表高度").is_some(),
        "clicking input after selection must reopen popup"
    );

    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    let outside_popup = input.center() + egui::vec2(400.0, 0.0);
    click_agent_log_point(&ctx, &mut app, &mut time, outside_popup);
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&output, "调整作业列表高度").is_none(),
        "clicking outside the popup must close it"
    );
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click_agent_log_point(&ctx, &mut app, &mut time, input.center());
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&output, "调整作业列表高度").is_some(),
        "clicking input after closing popup must reopen it"
    );

    app.agent_log_dialog = None;
    app.handle_tree_action(&ctx, TreeAction::ViewAgentLogs(id, None));
    {
        let state = app.agent_log_dialog.as_mut().unwrap();
        state.error = None;
        state.jobs = vec!["backup".into(), "DB nightly".into()];
    }
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click_agent_log_point(&ctx, &mut app, &mut time, input.center());
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    assert!(
        texts.iter().any(|text| text == "全部作业"),
        "reopened dialog must show job popup on click: {texts:?}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_log_dialog_job_popup_opens_when_window_focus_flag_is_false() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-log-unfocused");
    app.handle_tree_action(&ctx, TreeAction::ViewAgentLogs(id, None));
    {
        let state = app.agent_log_dialog.as_mut().unwrap();
        state.error = None;
        state.jobs = vec!["backup".into(), "DB nightly".into()];
    }
    let mut time = 0.0;
    let _ = agent_log_dialog_frame_with_focus(&ctx, &mut app, vec![], &mut time, false);
    let output =
        agent_log_dialog_frame_with_focus(&ctx, &mut app, vec![], &mut time, false);
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click_agent_log_point_with_focus(&ctx, &mut app, &mut time, input.center(), false);
    let _ = agent_log_dialog_frame_with_focus(&ctx, &mut app, vec![], &mut time, false);
    let output =
        agent_log_dialog_frame_with_focus(&ctx, &mut app, vec![], &mut time, false);
    let texts = output_texts(&output);
    assert!(
        texts.iter().any(|text| text == "全部作业"),
        "job popup must open even when egui window focus flag is false: {texts:?}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_log_dialog_job_popup_opens_in_full_app_after_losing_focus() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-log-full-app");
    app.handle_tree_action(&ctx, TreeAction::ViewAgentLogs(id, None));
    {
        let state = app.agent_log_dialog.as_mut().unwrap();
        state.error = None;
        state.jobs = vec!["backup".into(), "DB nightly".into(), "cleanup".into()];
    }
    let mut time = 0.0;
    let click = |ctx: &egui::Context,
                 app: &mut DbCraftApp,
                 time: &mut f64,
                 pos: egui::Pos2| {
        let _ = full_app_frame(ctx, app, vec![egui::Event::PointerMoved(pos)], time);
        let _ = full_app_frame(
            ctx,
            app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            }],
            time,
        );
        let _ = full_app_frame(
            ctx,
            app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }],
            time,
        );
        let _ = full_app_frame(ctx, app, vec![], time);
    };
    for _ in 0..3 {
        let _ = full_app_frame(&ctx, &mut app, vec![], &mut time);
    }
    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click(&ctx, &mut app, &mut time, input.center());
    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    assert!(
        texts.iter().any(|text| text == "全部作业"),
        "first click on input must open job popup: {texts:?}"
    );

    let outside_popup = input.center() + egui::vec2(300.0, 90.0);
    click(&ctx, &mut app, &mut time, outside_popup);
    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&output, "调整作业列表高度").is_none(),
        "clicking outside popup must close it"
    );

    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click(&ctx, &mut app, &mut time, input.center());
    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    assert!(
        texts.iter().any(|text| text == "全部作业"),
        "second click on input must reopen job popup: {texts:?}"
    );

    let backup = accesskit_rect(&output, "backup").expect("backup option");
    click(&ctx, &mut app, &mut time, backup.center());
    assert_eq!(
        app.agent_log_dialog.as_ref().unwrap().job.as_deref(),
        Some("backup")
    );
    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click(&ctx, &mut app, &mut time, input.center());
    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&output, "调整作业列表高度").is_some(),
        "clicking input after selecting a job must reopen popup"
    );

    let handle = accesskit_rect(&output, "调整作业列表高度").expect("resize handle");
    click(&ctx, &mut app, &mut time, handle.center());
    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&output, "调整作业列表高度").is_none(),
        "clicking resize handle without dragging must let popup close"
    );
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click(&ctx, &mut app, &mut time, input.center());
    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&output, "调整作业列表高度").is_some(),
        "clicking input after handle click must reopen popup"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn mssql_job_log_dialog_job_list_height_can_be_dragged() {
    let (mut app, ctx, data_dir) = test_app();
    let id = add_mssql_connection(&mut app, "mssql-log-resize");
    app.handle_tree_action(&ctx, TreeAction::ViewAgentLogs(id, None));
    {
        let state = app.agent_log_dialog.as_mut().unwrap();
        state.error = None;
        state.jobs = (1..=30).map(|index| format!("job {index:02}")).collect();
    }
    let input_id = egui::Id::unique(("agent-log-job-filter", id));
    let mut time = 0.0;
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    ctx.memory_mut(|memory| memory.request_focus(input_id));
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let handle = accesskit_rect(&output, "调整作业列表高度").expect("job list resize handle");
    let start = handle.center();
    let _ = agent_log_dialog_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(start)],
        &mut time,
    );
    let _ = agent_log_dialog_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
        &mut time,
    );
    let _ = agent_log_dialog_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(start + egui::vec2(0.0, 40.0))],
        &mut time,
    );
    let _ = agent_log_dialog_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(start + egui::vec2(0.0, 80.0))],
        &mut time,
    );
    let _ = agent_log_dialog_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerButton {
            pos: start + egui::vec2(0.0, 80.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        &mut time,
    );
    let state = app.agent_log_dialog.as_ref().expect("log dialog");
    assert!(
        state.job_list_height > AGENT_LOG_JOB_LIST_DEFAULT_HEIGHT,
        "dragging the handle down must grow the list: {}",
        state.job_list_height
    );
    assert!(!state.job_list_resizing);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let texts = output_texts(&output);
    assert!(
        texts.iter().any(|text| text == "job 01"),
        "job popup must remain open after resizing: {texts:?}"
    );

    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    let outside_popup = input.center() + egui::vec2(400.0, 0.0);
    click_agent_log_point(&ctx, &mut app, &mut time, outside_popup);
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&output, "调整作业列表高度").is_none(),
        "popup must close after clicking outside"
    );
    let input = accesskit_role_rect(&output, egui::accesskit::Role::TextInput)
        .expect("job filter text input");
    click_agent_log_point(&ctx, &mut app, &mut time, input.center());
    let _ = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    let output = agent_log_dialog_frame(&ctx, &mut app, vec![], &mut time);
    assert!(
        accesskit_rect(&output, "调整作业列表高度").is_some(),
        "popup must reopen after resizing and clicking outside"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn completion_popup_is_draggable_and_rows_can_be_resized() {
    let (mut app, ctx, data_dir) = test_app();
    let connection_id = app.connections.list().first().unwrap().id;
    let index = app.create_tab(connection_id).unwrap();
    app.tabs[index].editor.load("S");
    app.tabs[index]
        .editor
        .set_selection(Selection::caret(Pos::new(0, 1)));
    app.tabs[index].editor.request_focus();
    let mut time = 0.0;
    let _ = full_app_frame(&ctx, &mut app, vec![], &mut time);
    app.tabs[index].editor.request_completion();
    for _ in 0..3 {
        let _ = full_app_frame(&ctx, &mut app, vec![], &mut time);
    }
    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    let editor_id = egui::Id::unique(("egui_pop_editors", app.tabs[index].editor.id()));
    let popup_id = editor_id.with("completion");
    let popup_before = ctx
        .memory(|memory| memory.area_rect(popup_id))
        .expect("completion popup must render");
    let move_handle = accesskit_rect(&output, "移动补全弹窗").expect("move handle");
    let _ = accesskit_rect(&output, "调整补全列表高度").expect("resize handle");

    let drag = |ctx: &egui::Context,
                app: &mut DbCraftApp,
                time: &mut f64,
                start: egui::Pos2,
                end: egui::Pos2| {
        let _ = full_app_frame(
            ctx,
            app,
            vec![egui::Event::PointerMoved(start)],
            time,
        );
        let _ = full_app_frame(
            ctx,
            app,
            vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            }],
            time,
        );
        for step in 1..=6 {
            let t = step as f32 / 6.0;
            let pos = start + (end - start) * t;
            let _ = full_app_frame(
                ctx,
                app,
                vec![egui::Event::PointerMoved(pos)],
                time,
            );
        }
        let _ = full_app_frame(
            ctx,
            app,
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }],
            time,
        );
        for _ in 0..2 {
            let _ = full_app_frame(ctx, app, vec![], time);
        }
    };

    let move_delta = egui::vec2(70.0, 45.0);
    drag(
        &ctx,
        &mut app,
        &mut time,
        move_handle.center(),
        move_handle.center() + move_delta,
    );
    let popup_moved = ctx
        .memory(|memory| memory.area_rect(popup_id))
        .expect("completion popup must stay visible");
    assert!(
        (popup_moved.min - popup_before.min - move_delta).length() < 3.0,
        "dragging the popup handle must move the popup: before={:?}, after={:?}",
        popup_before.min,
        popup_moved.min
    );
    assert!(
        app.tabs[index].editor.completion_open(),
        "dragging the popup must keep completion open"
    );

    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    let resize_handle =
        accesskit_rect(&output, "调整补全列表高度").expect("resize handle after move");
    let before_resize_height = ctx
        .memory(|memory| memory.area_rect(popup_id))
        .expect("completion popup")
        .height();
    drag(
        &ctx,
        &mut app,
        &mut time,
        resize_handle.center(),
        resize_handle.center() + egui::vec2(0.0, 78.0),
    );
    let grown_height = ctx
        .memory(|memory| memory.area_rect(popup_id))
        .expect("completion popup")
        .height();
    assert!(
        grown_height > before_resize_height + 50.0,
        "dragging the resize handle down must show more rows: before={before_resize_height}, after={grown_height}"
    );
    assert!(
        app.tabs[index].editor.completion_open(),
        "resizing the popup must keep completion open"
    );

    let output = full_app_frame(&ctx, &mut app, vec![], &mut time);
    let resize_handle =
        accesskit_rect(&output, "调整补全列表高度").expect("resize handle after grow");
    drag(
        &ctx,
        &mut app,
        &mut time,
        resize_handle.center(),
        resize_handle.center() - egui::vec2(0.0, 52.0),
    );
    let shrunk_height = ctx
        .memory(|memory| memory.area_rect(popup_id))
        .expect("completion popup")
        .height();
    assert!(
        shrunk_height < grown_height - 25.0,
        "dragging the resize handle up must show fewer rows: before={grown_height}, after={shrunk_height}"
    );

    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}
