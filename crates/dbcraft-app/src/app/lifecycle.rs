//! Application construction, draft persistence, theme and storage helpers.

use super::*;

impl DbCraftApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::new_in(cc, paths::data_dir())
    }

    pub(super) fn new_in(cc: &eframe::CreationContext<'_>, data_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&data_dir);

        let mut settings = AppSettings::load_or_default(paths::settings_path(&data_dir));
        settings.normalize();
        if std::env::var_os("DBCRAFT_SHOW_SYSTEM").is_some() {
            settings.show_system_objects = true;
        }
        let history_masked = settings.history_mask;
        dbcraft_core::set_connect_timeout_ms(settings.connect_timeout_ms as u64);
        let completion_runtime = CompletionRuntime::new(
            settings.completion_enabled,
            settings.completion_auto_trigger,
            settings.completion_table_alias,
            settings.completion_delay_ms,
        );
        let _ = settings.save(paths::settings_path(&data_dir));
        let history = HistoryStore::load_or_default(paths::history_path(&data_dir));
        let connections = ConnectionStore::load_or_default(paths::connections_path(&data_dir));

        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            data_dir,
            settings,
            completion_runtime,
            history,
            connections,
            server_configs: HashMap::new(),
            metadata: HashMap::new(),
            tree_states: HashMap::new(),
            tree_jobs: Vec::new(),
            next_tree_job_id: 0,
            pending_connection_collapse: None,
            group_rename: None,
            pending_connection_remove: None,
            pending_group_delete: None,
            pending_agent_confirm: None,
            agent_job_dialog: None,
            agent_log_dialog: None,
            table_structure: None,
            export_connection_picker: false,
            browse_connection_id: None,
            object_search_connection_id: None,
            tabs: Vec::new(),
            active_tab: None,
            next_tab_id: 0,
            draft_signature: Vec::new(),
            draft_dirty_since: None,
            sidebar_width_dirty: false,
            sidebar_epoch: 0,
            show_settings: std::env::var_os("DBCRAFT_SHOW_SETTINGS").is_some(),
            settings_draft: None,
            settings_category: SettingsCategory::General,
            shortcut_capture: None,
            settings_notice: String::new(),
            settings_error: String::new(),
            snippet_editor: None,
            snippet_dialect_filter: None,
            snippet_group_filter: "any".into(),
            snippet_search: String::new(),
            snippet_pending_import: None,
            snippet_message: String::new(),
            results_pane_height: 0.0,
            results_pane_current_height: 0.0,
            show_history: std::env::var_os("DBCRAFT_SHOW_HISTORY").is_some(),
            history_window_pos: None,
            confirm_clear_history: false,
            confirm_clear_history_connection: None,
            history_notice: String::new(),
            show_object_search: std::env::var_os("DBCRAFT_SHOW_SEARCH").is_some(),
            object_search_window_pos: None,
            object_search: std::env::var("DBCRAFT_SEARCH").unwrap_or_default(),
            object_search_selected: 0,
            focus_object_search: false,
            object_search_kinds: [true, true, true, true, false],
            object_search_collapsed: [false; 5],
            object_search_previews: HashMap::new(),
            object_search_preview_target: None,
            object_search_scope: ObjectSearchScope::SingleDatabase,
            object_search_database: None,
            object_search_ignore_case: true,
            object_search_limit: 200,
            search_definitions: true,
            object_search_applied: None,
            definition_search_job: None,
            definition_matches: Vec::new(),
            connection_search: String::new(),
            ddl_view: None,
            last_definition_open: None,
            history_search: String::new(),
            history_status_filter: None,
            history_dialect_filter: None,
            history_source_filter: None,
            history_connection_filter: None,
            history_database_filter: String::new(),
            history_sort: HistorySort::TimeDesc,
            history_time_range: HistoryTimeRange::All,
            history_masked,
            history_selected_id: None,
            history_limit: 200,
            history_query_cache: None,
            pending_run: None,
            pending_commit: None,
            auto_commit_blocked: None,
            pending_delete: None,
            pending_drop: None,
            pending_truncate: None,
            insert_dialog: None,
            filter_dialog: None,
            create_table_dialog: None,
            index_dialog: None,
            pending_index_drop: None,
            add_column_dialog: None,
            drop_column_dialog: None,
            rename_column_dialog: None,
            modify_column_dialog: None,
            column_attr_dialog: None,
            rename_table_dialog: None,
            rebuild_table_dialog: None,
            pending_rebuild: None,
            foreign_key_dialog: None,
            pending_foreign_key_drop: None,
            check_dialog: None,
            pending_check_drop: None,
            view_dialog: None,
            view_edit_dialog: None,
            rename_routine_dialog: None,
            pending_routine_drop: None,
            pending_trigger_drop: None,
            trigger_dialog: None,
            tab_rename_dialog: None,
            table_comment_dialog: None,
            server_dialog: None,
            export_job: None,
            export_dialog: None,
            import_job: None,
            import_dialog: None,
            result_export_dialog: None,
            cell_viewer: None,
            dark: true,
            status: "就绪".into(),
            frame_count: 0,
            screenshot_path: std::env::var_os("DBCRAFT_SCREENSHOT").map(PathBuf::from),
            logo_texture: None,
            show_new_connection_dialog: false,
            new_connection_draft: None,
            screenshot_requested: false,
            smoke: std::env::var_os("DBCRAFT_SMOKE").is_some(),
            auto_run: std::env::var_os("DBCRAFT_AUTO_RUN").is_some(),
            auto_run_done: false,
            auto_run_current: std::env::var_os("DBCRAFT_AUTO_RUN_CURRENT").is_some(),
            auto_run_current_done: false,
            auto_filter: std::env::var_os("DBCRAFT_SHOW_FILTER").is_some(),
            auto_filter_done: false,
            auto_create_table: std::env::var_os("DBCRAFT_SHOW_CREATE_TABLE").is_some(),
            auto_create_table_done: false,
            auto_create_table_run: std::env::var_os("DBCRAFT_AUTO_CREATE_TABLE").is_some(),
            auto_create_table_run_done: false,
            auto_mssql_dialog: std::env::var_os("DBCRAFT_SHOW_MSSQL_DIALOG").is_some(),
            auto_mssql_dialog_done: false,
            auto_mysql_dialog: std::env::var_os("DBCRAFT_SHOW_MYSQL_DIALOG").is_some(),
            auto_mysql_dialog_done: false,
            auto_cell: std::env::var_os("DBCRAFT_AUTO_CELL").is_some(),
            auto_cell_done: false,
            auto_plan: std::env::var_os("DBCRAFT_AUTO_PLAN").is_some(),
            auto_plan_done: false,
            auto_export_sql: std::env::var_os("DBCRAFT_AUTO_EXPORT_SQL").map(PathBuf::from),
            auto_export_sql_done: false,
            pending_actual_plan: None,
            cancel_frame: std::env::var("DBCRAFT_CANCEL_FRAME")
                .ok()
                .and_then(|value| value.parse().ok()),
            update_job: None,
            show_update: false,
            update_manifest: None,
            update_manifest_source: String::new(),
            update_manual: false,
            update_error: None,
            update_downloaded: None,
            auto_update_checked: false,
        };

        app.apply_theme();
        if let Some(window) = cc.winit_window() {
            let preference = match app.settings.theme {
                ThemeMode::Light => egui::ThemePreference::Light,
                ThemeMode::Dark => egui::ThemePreference::Dark,
                ThemeMode::System => egui::ThemePreference::System,
            };
            fonts::apply_window_theme(window, preference);
        }
        app.ensure_demo_connection();
        app.load_saved_passwords();
        app.load_all_metadata();

        if let Some(first) = app.connections.list().first().map(|profile| profile.id) {
            app.create_tab(first);
            if let Ok(table) = std::env::var("DBCRAFT_OPEN_TABLE") {
                let table = app.table_ref(first, &table);
                app.open_table(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_DDL") {
                let table = app.table_ref(first, &table);
                app.show_ddl(first, &table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_INDEX") {
                let table = app.table_ref(first, &table);
                app.open_index_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_ADD_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_add_column_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_DROP_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_drop_column_dialog(first, table, None);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_RENAME_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_rename_column_dialog(first, table, None);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_REBUILD") {
                let table = app.table_ref(first, &table);
                app.open_rebuild_table_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MODIFY_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_modify_column_dialog(first, table, None);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_FOREIGN_KEY") {
                let table = app.table_ref(first, &table);
                app.open_foreign_key_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_TABLE_COMMENT") {
                let table = app.table_ref(first, &table);
                app.open_table_comment_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_CHECK") {
                let table = app.table_ref(first, &table);
                app.open_check_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_TRIGGER_DIALOG") {
                let table = app.table_ref(first, &table);
                app.open_trigger_dialog(first, table);
            }
            if std::env::var_os("DBCRAFT_SHOW_EXPORT").is_some() {
                app.open_export_dialog(first, None);
            }
            if std::env::var_os("DBCRAFT_SHOW_CREATE_VIEW").is_some() {
                let database = app
                    .metadata
                    .get(&first)
                    .and_then(|metadata| metadata.current_database.clone());
                app.open_view_dialog(first, database);
            }
        }
        if let Ok(path) = std::env::var("DBCRAFT_OPEN_SQL") {
            app.open_sql_path(PathBuf::from(path));
        }
        if std::env::var_os("DBCRAFT_OPEN_MSSQL").is_some()
            && let (Ok(host), Ok(user), Ok(password)) = (
                std::env::var("DBCRAFT_MSSQL_HOST"),
                std::env::var("DBCRAFT_MSSQL_USER"),
                std::env::var("DBCRAFT_MSSQL_PASSWORD"),
            )
        {
            let port = std::env::var("DBCRAFT_MSSQL_PORT")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(1433);
            let database = std::env::var("DBCRAFT_MSSQL_DATABASE").ok();
            let instance = std::env::var("DBCRAFT_MSSQL_INSTANCE")
                .ok()
                .filter(|value| !value.is_empty());
            let name = unique_connection_name(app.connections.list(), "MSSQL 测试");
            let id = app
                .connections
                .add(name, ConnectionKind::Mssql, format!("{host}:{port}"));
            if let Some(profile) = app.connections.get_mut(id) {
                profile.instance = instance.clone();
            }
            app.server_configs.insert(
                id,
                ServerConfig::Mssql(MssqlConfig {
                    host,
                    port,
                    user,
                    password,
                    database,
                    instance,
                }),
            );
            app.create_tab(id);
            if let Ok(table) = std::env::var("DBCRAFT_OPEN_MSSQL_TABLE") {
                let table = app.table_ref(id, &table);
                app.open_table(id, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_DDL") {
                let table = app.table_ref(id, &table);
                app.show_ddl(id, &table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_INDEX") {
                let table = app.table_ref(id, &table);
                app.open_index_dialog(id, table);
            }
            if let Ok(value) = std::env::var("DBCRAFT_SHOW_MSSQL_TRIGGER")
                && let Some((table, trigger)) = value.split_once('|')
            {
                let table = app.table_ref(id, table);
                app.show_trigger_sql(id, &table, trigger);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_CHECK") {
                let table = app.table_ref(id, &table);
                app.open_check_dialog(id, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_TRIGGER_DIALOG") {
                let table = app.table_ref(id, &table);
                app.open_trigger_dialog(id, table);
            }
            if std::env::var_os("DBCRAFT_SHOW_MSSQL_EXPORT").is_some() {
                app.open_export_dialog(id, None);
            }
            if std::env::var_os("DBCRAFT_SHOW_MSSQL_CREATE_VIEW").is_some() {
                let database = app
                    .metadata
                    .get(&id)
                    .and_then(|metadata| metadata.current_database.clone());
                app.open_view_dialog(id, database);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_EDIT_VIEW") {
                let table = app.table_ref(id, &table);
                app.open_view_edit_dialog(id, table);
            }
        }
        if std::env::var_os("DBCRAFT_OPEN_MYSQL").is_some()
            && let (Ok(host), Ok(user), Ok(password)) = (
                std::env::var("DBCRAFT_MYSQL_HOST"),
                std::env::var("DBCRAFT_MYSQL_USER"),
                std::env::var("DBCRAFT_MYSQL_PASSWORD"),
            )
        {
            let port = std::env::var("DBCRAFT_MYSQL_PORT")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(3306);
            let database = std::env::var("DBCRAFT_MYSQL_DATABASE")
                .ok()
                .filter(|value| !value.is_empty());
            let tls = std::env::var("DBCRAFT_MYSQL_TLS")
                .map(|value| matches!(value.as_str(), "1" | "true" | "yes"))
                .unwrap_or(false);
            let name = unique_connection_name(app.connections.list(), "MySQL 测试");
            let id = app
                .connections
                .add(name, ConnectionKind::Mysql, format!("{host}:{port}"));
            if let Some(profile) = app.connections.get_mut(id) {
                profile.user = Some(user.clone());
                profile.database = database.clone();
                profile.tls = tls;
            }
            app.server_configs.insert(
                id,
                ServerConfig::Mysql(MysqlConfig {
                    host,
                    port,
                    user,
                    password,
                    database,
                    tls,
                }),
            );
            app.create_tab(id);
            if let Ok(table) = std::env::var("DBCRAFT_OPEN_MYSQL_TABLE") {
                let table = app.table_ref(id, &table);
                app.open_table(id, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_DDL") {
                let table = app.table_ref(id, &table);
                app.show_ddl(id, &table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_INDEX") {
                let table = app.table_ref(id, &table);
                app.open_index_dialog(id, table);
            }
            if let Ok(value) = std::env::var("DBCRAFT_SHOW_MYSQL_TRIGGER")
                && let Some((table, trigger)) = value.split_once('|')
            {
                let table = app.table_ref(id, table);
                app.show_trigger_sql(id, &table, trigger);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_CHECK") {
                let table = app.table_ref(id, &table);
                app.open_check_dialog(id, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_TRIGGER_DIALOG") {
                let table = app.table_ref(id, &table);
                app.open_trigger_dialog(id, table);
            }
            if std::env::var_os("DBCRAFT_SHOW_MYSQL_EXPORT").is_some() {
                let database = app
                    .metadata
                    .get(&id)
                    .and_then(|metadata| metadata.current_database.clone());
                app.open_export_dialog(id, database);
            }
            if std::env::var_os("DBCRAFT_SHOW_MYSQL_CREATE_VIEW").is_some() {
                let database = app
                    .metadata
                    .get(&id)
                    .and_then(|metadata| metadata.current_database.clone());
                app.open_view_dialog(id, database);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_EDIT_VIEW") {
                let table = app.table_ref(id, &table);
                app.open_view_edit_dialog(id, table);
            }
        }
        if let Ok(cursor) = std::env::var("DBCRAFT_CURSOR")
            && let Some((line, col)) = parse_line_col(&cursor)
            && let Some(index) = app.active_tab
            && let Some(tab) = app.tabs.get(index)
        {
            tab.editor
                .set_selection(Selection::caret(Pos::new(line, col)));
        }
        if let Ok(drafts) = DraftStore::load(paths::drafts_path(&app.data_dir)) {
            app.restore_drafts(drafts.drafts);
        }
        app
    }

    /// Restores query tabs from `drafts.json` after a crash or restart.
    pub(super) fn restore_drafts(&mut self, drafts: Vec<QueryDraft>) {
        let valid: Vec<QueryDraft> = drafts
            .into_iter()
            .filter(|draft| !draft.sql.trim().is_empty())
            .collect();
        if valid.is_empty() {
            return;
        }
        if self.tabs.len() <= 1
            && self.tabs.iter().all(|tab| {
                tab.file_path.is_none()
                    && tab.table.is_none()
                    && tab.results.is_empty()
                    && tab.job.is_none()
            })
        {
            self.tabs.clear();
            self.active_tab = None;
        }
        let fallback = self.connections.list().first().map(|profile| profile.id);
        let mut restored = 0usize;
        for draft in valid {
            let connection_id = if self.connections.get(draft.connection_id).is_some() {
                draft.connection_id
            } else if let Some(fallback) = fallback {
                fallback
            } else {
                continue;
            };
            let Some(index) = self.create_tab(connection_id) else {
                continue;
            };
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.editor.load(&draft.sql);
                if draft.dirty {
                    let _ = tab.editor.set_text(None, &draft.sql, "draft");
                }
                if !draft.title.trim().is_empty() {
                    tab.title = draft.title;
                }
                tab.file_path = draft.file_path.map(PathBuf::from);
                tab.summary = "已恢复草稿".into();
            }
            restored += 1;
        }
        if restored > 0 {
            self.active_tab = Some(self.tabs.len() - 1);
            self.status = format!("已恢复 {} 个草稿标签", restored);
        }
    }

    pub(super) fn collect_drafts(&self) -> DraftStore {
        DraftStore {
            drafts: self
                .tabs
                .iter()
                .filter_map(|tab| {
                    if tab.table.is_some() {
                        return None;
                    }
                    let sql = tab.editor.text();
                    if sql.trim().is_empty() {
                        return None;
                    }
                    Some(QueryDraft {
                        connection_id: tab.connection_id,
                        title: tab.title.clone(),
                        file_path: tab
                            .file_path
                            .as_ref()
                            .map(|path| path.to_string_lossy().to_string()),
                        sql,
                        dirty: tab.file_path.is_some() && tab.editor.is_dirty(),
                    })
                })
                .collect(),
        }
    }

    pub(super) fn autosave_drafts(&mut self, ctx: &egui::Context) {
        const DEBOUNCE: Duration = Duration::from_millis(500);
        let signature: Vec<(u64, u64, bool, bool, String, Option<PathBuf>)> = self
            .tabs
            .iter()
            .map(|tab| {
                (
                    tab.id,
                    tab.editor.version(),
                    tab.editor.is_dirty(),
                    tab.table.is_some(),
                    tab.title.clone(),
                    tab.file_path.clone(),
                )
            })
            .collect();
        if signature != self.draft_signature {
            self.draft_signature = signature;
            self.draft_dirty_since = Some(Instant::now());
            ctx.request_repaint_after(DEBOUNCE);
            return;
        }
        let Some(since) = self.draft_dirty_since else {
            return;
        };
        let elapsed = since.elapsed();
        if elapsed < DEBOUNCE {
            ctx.request_repaint_after(DEBOUNCE - elapsed);
            return;
        }
        let store = self.collect_drafts();
        if let Err(error) = store.save(paths::drafts_path(&self.data_dir)) {
            self.status = format!("草稿保存失败：{error}");
        }
        self.draft_dirty_since = None;
    }

    pub(super) fn ensure_demo_connection(&mut self) {
        if !self.connections.is_empty() {
            return;
        }

        let path = self.data_dir.join("demo.db");
        let missing_or_empty = !path.exists()
            || std::fs::metadata(&path)
                .map(|metadata| metadata.len() == 0)
                .unwrap_or(false);
        if missing_or_empty && let Ok(session) = SqliteSession::open(&path) {
            let _ = session.with_connection(|connection| {
                connection.execute_batch(DEMO_SQL)?;
                Ok(())
            });
        }

        let target = path.to_string_lossy().to_string();
        let id = self
            .connections
            .add("演示数据库", ConnectionKind::Sqlite, &target);
        self.save_connections();
        self.status = format!("已创建演示数据库 {}", path.display());
        let _ = id;
    }

    pub(super) fn load_all_metadata(&mut self) {
        self.metadata.clear();
        for profile in self.connections.list().to_vec() {
            if matches!(profile.kind, ConnectionKind::Sqlite) {
                self.metadata
                    .insert(profile.id, Metadata::load(&profile.target));
            }
        }
    }

    pub(super) fn apply_theme(&mut self) {
        let preference = match self.settings.theme {
            ThemeMode::Light => egui::ThemePreference::Light,
            ThemeMode::Dark => egui::ThemePreference::Dark,
            ThemeMode::System => egui::ThemePreference::System,
        };
        self.dark = match self.settings.theme {
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::System => {
                self.ctx.system_theme().unwrap_or(egui::Theme::Dark) == egui::Theme::Dark
            }
        };
        fonts::apply_theme(
            &self.ctx,
            preference,
            self.settings.editor_font_size,
            &self.settings.editor_font_family,
        );
    }

    pub(super) fn save_settings(&self) {
        let _ = self.settings.save(paths::settings_path(&self.data_dir));
    }

    pub(super) fn save_history(&mut self) {
        let _ = self.history.save(paths::history_path(&self.data_dir));
    }

    pub(super) fn save_connections(&self) {
        let _ = self
            .connections
            .save(paths::connections_path(&self.data_dir));
    }
}
