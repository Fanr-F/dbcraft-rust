use super::*;
use dbcraft_schema::{ColumnMeta, Metadata, TableMeta};
use std::sync::mpsc;
use std::time::Duration;

fn test_app() -> (DbCraftApp, egui::Context, PathBuf) {
    static NEXT_DIR: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    let unique = NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let data_dir = std::env::temp_dir().join(format!(
        "dbcraft-import-test-{}-{nanos}-{unique}",
        std::process::id()
    ));
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let app = DbCraftApp::new_in(&cc, data_dir.clone());
    (app, ctx, data_dir)
}

fn modal_frame(
    ctx: &egui::Context,
    app: &mut DbCraftApp,
    time: &mut f64,
) -> egui::FullOutput {
    *time += 1.0 / 60.0;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1100.0, 760.0),
        )),
        time: Some(*time),
        events: Vec::new(),
        ..Default::default()
    };
    let mut output = ctx.run_ui(raw, |ui| app.show_import_window(ui.ctx()));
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

fn request_error(app: &DbCraftApp, draft: &ImportDraft) -> String {
    match app.build_import_request(draft) {
        Ok(_) => panic!("expected import validation error"),
        Err(error) => error,
    }
}

fn cleanup(app: DbCraftApp, ctx: egui::Context, data_dir: PathBuf) {
    drop(app);
    drop(ctx);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn ui_02_opens_import_dialog_with_target_context() {
    let (mut app, ctx, data_dir) = test_app();
    let mysql_id = app
        .connections
        .add("mysql-target", ConnectionKind::Mysql, "127.0.0.1:3306");
    app.open_import_dialog(mysql_id, Some("sales".into()));
    let draft = app.import_dialog.as_ref().expect("dialog draft");
    assert_eq!(draft.target_connection_id, mysql_id);
    assert_eq!(draft.target_database.as_deref(), Some("sales"));
    assert_eq!(draft.source_kind, ImportSourceKind::SqlScript);
    assert_eq!(draft.mode, ImportTargetMode::CreateNew);
    assert_eq!(draft.on_exists, OnTableExists::Fail);
    assert!(draft.empty_as_null);
    assert!(draft.table_name.is_empty());

    let sqlite_path = data_dir.join("target.db");
    let sqlite_id = app.connections.add(
        "sqlite-target",
        ConnectionKind::Sqlite,
        sqlite_path.to_string_lossy().to_string(),
    );
    app.handle_tree_action(
        &ctx,
        TreeAction::ImportDatabase(sqlite_id, Some("ignored".into())),
    );
    let draft = app.import_dialog.as_ref().expect("dialog draft");
    assert_eq!(draft.target_connection_id, sqlite_id);
    assert!(draft.target_database.is_none());

    cleanup(app, ctx, data_dir);
}

#[test]
fn ui_03_renders_import_dialog_controls() {
    let (mut app, ctx, data_dir) = test_app();
    let target = data_dir.join("target.db");
    let id = app.connections.add(
        "target-db",
        ConnectionKind::Sqlite,
        target.to_string_lossy().to_string(),
    );
    app.open_import_dialog(id, None);
    let mut time = 0.0;
    let mut texts = Vec::new();
    for _ in 0..2 {
        texts = output_texts(&modal_frame(&ctx, &mut app, &mut time));
    }
    for expected in [
        "导入数据",
        "SQL 脚本 · 导出格式",
        "CSV · 表格",
        "JSON · 对象数组",
        "Excel · XLSX",
        "其他数据库 · 跨库复制",
        "开始导入",
        "取消",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "missing dialog text {expected}: {texts:?}"
        );
    }
    assert!(app.import_dialog.is_some());
    cleanup(app, ctx, data_dir);
}

#[test]
fn ui_04_validates_import_draft_before_starting() {
    let (mut app, ctx, data_dir) = test_app();
    let target = data_dir.join("target.db");
    SqliteSession::open(&target).unwrap();
    let target_id = app.connections.add(
        "target-db",
        ConnectionKind::Sqlite,
        target.to_string_lossy().to_string(),
    );
    app.open_import_dialog(target_id, None);
    let mut draft = app.import_dialog.take().unwrap();

    draft.source_kind = ImportSourceKind::Csv;
    draft.file_paths.clear();
    let error = request_error(&app, &draft);
    assert!(error.contains("请选择至少一个数据文件"), "{error}");

    draft.source_kind = ImportSourceKind::SqlScript;
    let error = request_error(&app, &draft);
    assert!(error.contains("请选择至少一个 SQL 脚本文件"), "{error}");

    draft.file_paths = vec![data_dir.join("missing.sql")];
    let error = request_error(&app, &draft);
    assert!(error.contains("文件不存在"), "{error}");

    draft.source_kind = ImportSourceKind::Database;
    draft.file_paths.clear();
    let error = request_error(&app, &draft);
    assert!(error.contains("请选择源连接"), "{error}");

    draft.source_connection_id = Some(target_id);
    draft.source_tables = vec!["demo".into()];
    let error = request_error(&app, &draft);
    assert!(error.contains("同一个 SQLite"), "{error}");

    // Same MySQL connection + same database is rejected.
    let mysql_id = app
        .connections
        .add("mysql-db", ConnectionKind::Mysql, "127.0.0.1:3306");
    app.server_configs.insert(
        mysql_id,
        ServerConfig::Mysql(MysqlConfig {
            host: "127.0.0.1".into(),
            port: 3306,
            user: "root".into(),
            password: String::new(),
            database: Some("sales".into()),
            tls: false,
        }),
    );
    app.open_import_dialog(mysql_id, Some("sales".into()));
    let mut mysql_draft = app.import_dialog.take().unwrap();
    mysql_draft.source_kind = ImportSourceKind::Database;
    mysql_draft.source_connection_id = Some(mysql_id);
    mysql_draft.source_database = Some("sales".into());
    mysql_draft.source_tables = vec!["orders".into()];
    let error = request_error(&app, &mysql_draft);
    assert!(error.contains("源数据库与目标数据库不能相同"), "{error}");

    // Read-only target is blocked.
    let read_only_id = app.connections.add(
        "ro-db",
        ConnectionKind::Sqlite,
        data_dir.join("ro.db").to_string_lossy().to_string(),
    );
    if let Some(profile) = app.connections.get_mut(read_only_id) {
        profile.read_only = true;
    }
    app.open_import_dialog(read_only_id, None);
    let ro_draft = app.import_dialog.take().unwrap();
    let error = request_error(&app, &ro_draft);
    assert!(error.contains("只读"), "{error}");

    // Invalid draft keeps the dialog open with an inline error.
    draft.source_kind = ImportSourceKind::Csv;
    draft.file_paths.clear();
    draft.error = None;
    app.start_import(draft);
    assert!(app.import_job.is_none());
    let draft = app.import_dialog.as_ref().expect("dialog stays open");
    assert!(
        draft
            .error
            .as_deref()
            .is_some_and(|error| error.contains("请选择至少一个数据文件")),
        "{:?}",
        draft.error
    );

    cleanup(app, ctx, data_dir);
}

#[test]
fn ui_05_imports_csv_through_background_job_and_refreshes_metadata() {
    let (mut app, ctx, data_dir) = test_app();
    let target = data_dir.join("target.db");
    SqliteSession::open(&target).unwrap();
    let csv = data_dir.join("people.csv");
    std::fs::write(&csv, "id,name\n1,Alice\n2,中文\n").unwrap();
    let target_id = app.connections.add(
        "target-db",
        ConnectionKind::Sqlite,
        target.to_string_lossy().to_string(),
    );
    app.open_import_dialog(target_id, None);
    let mut draft = app.import_dialog.take().unwrap();
    draft.source_kind = ImportSourceKind::Csv;
    draft.file_paths = vec![csv];
    draft.table_name = "imported".into();
    app.start_import(draft);
    assert!(app.import_job.is_some(), "background import should start");

    for _ in 0..500 {
        app.poll_import();
        if app.import_job.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.import_job.is_none(), "import job should finish");
    assert!(app.status.contains("导入完成"), "{}", app.status);
    assert!(
        app.metadata.get(&target_id).is_some_and(|metadata| {
            metadata.tables.iter().any(|table| table.name == "imported")
        }),
        "metadata should be refreshed after import"
    );

    let session = SqliteSession::open(&target).unwrap();
    let rows = session
        .execute("SELECT id, name FROM imported ORDER BY id", 10)
        .unwrap();
    assert_eq!(rows.rows.len(), 2);
    assert_eq!(rows.rows[0][1], dbcraft_core::DbValue::Text("Alice".into()));
    assert_eq!(rows.rows[1][1], dbcraft_core::DbValue::Text("中文".into()));
    drop(session);
    cleanup(app, ctx, data_dir);
}

#[test]
fn ui_06_poll_import_reports_progress_cancel_and_disconnect() {
    let (mut app, ctx, data_dir) = test_app();
    let target_id = app
        .connections
        .add("target-db", ConnectionKind::Sqlite, "unused.db");
    let (sender, receiver) = mpsc::channel();
    let reporter = Arc::new(ImportReporter::new());
    reporter.add_total(2);
    reporter.object("users");
    reporter.add_rows(5);
    app.import_job = Some(ImportJob {
        receiver,
        reporter,
        target_connection_id: target_id,
        target_database: None,
    });
    app.poll_import();
    assert_eq!(
        app.status,
        "正在导入 users（1/2 个对象）· 5 行"
    );

    sender.send(Err("导入已取消".into())).unwrap();
    app.poll_import();
    assert!(app.import_job.is_none());
    assert_eq!(app.status, "已取消导入");

    let (sender, receiver) = mpsc::channel::<Result<ImportOutcome, String>>();
    app.import_job = Some(ImportJob {
        receiver,
        reporter: Arc::new(ImportReporter::new()),
        target_connection_id: target_id,
        target_database: None,
    });
    drop(sender);
    app.poll_import();
    assert!(app.import_job.is_none());
    assert_eq!(app.status, "导入线程已退出");

    cleanup(app, ctx, data_dir);
}

#[test]
fn ui_07_converts_table_metadata_for_import() {
    let table = TableMeta {
        database: Some("app".into()),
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
                data_type: "nvarchar(50)".into(),
                primary_key: false,
                not_null: false,
                auto_increment: false,
                default_value: None,
                computed: None,
                comment: None,
                collation: None,
                persisted: false,
            },
            ColumnMeta {
                name: "total".into(),
                data_type: "int".into(),
                primary_key: false,
                not_null: false,
                auto_increment: false,
                default_value: None,
                computed: Some("price * qty".into()),
                comment: None,
                collation: None,
                persisted: false,
            },
            ColumnMeta {
                name: "created_at".into(),
                data_type: "datetime2".into(),
                primary_key: false,
                not_null: false,
                auto_increment: false,
                default_value: Some("sysdatetime()".into()),
                computed: None,
                comment: None,
                collation: None,
                persisted: false,
            },
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        check_constraints: Vec::new(),
        triggers: Vec::new(),
        partitions: Vec::new(),
    };
    let import = import_table_from_meta(&table);
    assert_eq!(import.database.as_deref(), Some("app"));
    assert_eq!(import.schema.as_deref(), Some("dbo"));
    assert_eq!(import.name, "users");
    assert_eq!(import.primary_key, vec!["id"]);
    assert_eq!(import.columns.len(), 4);
    assert!(!import.columns[0].nullable);
    assert_eq!(import.columns[0].data_type, "int");
    assert!(import.columns[0].auto_increment);
    assert!(import.columns[1].nullable);
    assert!(import.columns[2].computed);
    assert!(import.columns[3].has_default);

    let metadata = Metadata {
        tables: vec![table],
        ..Metadata::default()
    };
    assert!(find_meta_table(&metadata, ConnectionKind::Mssql, Some("app"), Some("dbo"), "users").is_some());
    assert!(find_meta_table(&metadata, ConnectionKind::Mssql, Some("app"), Some("sales"), "users").is_none());
    assert!(find_meta_table(&metadata, ConnectionKind::Mssql, Some("other"), Some("dbo"), "users").is_none());
}
