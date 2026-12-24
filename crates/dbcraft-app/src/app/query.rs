//! Query tabs, execution lifecycle, metadata refresh and job polling.

use super::*;

impl DbCraftApp {
    pub(super) fn create_tab(&mut self, connection_id: u64) -> Option<usize> {
        self.create_tab_with_options(connection_id, None, true)
    }

    /// Opens a blank query tab bound to `connection_id` (matching the
    /// reference double-click / "查询" behavior), optionally connecting to a
    /// specific database.
    pub(super) fn create_empty_query_tab(
        &mut self,
        connection_id: u64,
        database: Option<&str>,
    ) -> Option<usize> {
        self.create_tab_with_options(connection_id, database, false)
    }

    pub(super) fn create_tab_with_options(
        &mut self,
        connection_id: u64,
        database_override: Option<&str>,
        template: bool,
    ) -> Option<usize> {
        let profile = self.connections.get(connection_id)?.clone();
        let show_system = self
            .tree_states
            .get(&connection_id)
            .map(|state| state.show_system_objects)
            .unwrap_or(self.settings.show_system_objects);
        let database_override = database_override
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let session: Arc<dyn Session> = match profile.kind {
            ConnectionKind::Sqlite => match SqliteSession::open(&profile.target) {
                Ok(session) => Arc::new(session),
                Err(error) => {
                    self.status = format!("无法打开 {}：{error}", profile.target);
                    return None;
                }
            },
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return None;
                };
                if let Some(database) = database_override {
                    config.database = Some(database.to_string());
                }
                match MysqlSession::connect(config) {
                    Ok(session) => Arc::new(session),
                    Err(error) => {
                        self.status = format!("无法连接 {}：{error}", profile.name);
                        return None;
                    }
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return None;
                };
                if let Some(database) = database_override {
                    config.database = Some(database.to_string());
                }
                match MssqlSession::connect(config) {
                    Ok(session) => Arc::new(session),
                    Err(error) => {
                        self.status = format!("无法连接 {}：{error}", profile.name);
                        return None;
                    }
                }
            }
        };

        if !self.metadata.contains_key(&connection_id) {
            let metadata = match profile.kind {
                ConnectionKind::Mysql => Metadata::load_mysql(session.as_ref(), show_system),
                ConnectionKind::Mssql => Metadata::load_mssql(session.as_ref(), show_system),
                ConnectionKind::Sqlite => {
                    Metadata::load_with_system(&profile.target, show_system)
                }
            };
            self.metadata.insert(connection_id, metadata);
        }
        if let Some(database) = database_override
            && let Some(metadata) = self.metadata.get_mut(&connection_id)
        {
            let has_objects = metadata
                .tables
                .iter()
                .chain(metadata.views.iter())
                .any(|table| {
                    table
                        .database
                        .as_deref()
                        .is_some_and(|target| target.eq_ignore_ascii_case(database))
                });
            if !has_objects {
                let loaded = match profile.kind {
                    ConnectionKind::Mysql => {
                        Metadata::load_mysql_database(session.as_ref(), database, show_system)
                    }
                    ConnectionKind::Mssql => {
                        Metadata::load_mssql_database(session.as_ref(), database, show_system)
                    }
                    ConnectionKind::Sqlite => Metadata::default(),
                };
                metadata.merge_database_objects(database, loaded);
            }
        }
        if let Some(state) = self.tree_states.get_mut(&connection_id)
            && state.status == sidebar::TreeStatus::Idle
        {
            state.status = sidebar::TreeStatus::Ready;
        }

        self.connections.mark_used(connection_id, now_millis());
        self.save_connections();

        let dialect = match profile.kind {
            ConnectionKind::Sqlite => Dialect::Sqlite,
            ConnectionKind::Mysql => Dialect::MySql,
            ConnectionKind::Mssql => Dialect::MsSql,
        };
        let sql = if template {
            let default_table = self
                .metadata
                .get(&connection_id)
                .and_then(|metadata| metadata.tables.first())
                .map(|table| TableRef {
                    database: table.database.clone(),
                    schema: table.schema.clone(),
                    name: table.name.clone(),
                });
            std::env::var("DBCRAFT_SQL").unwrap_or_else(|_| match default_table {
                Some(table) => format!(
                    "-- {} · Ctrl+Space 补全，F5 执行\n{}",
                    profile.name,
                    select_preview_sql(profile.kind, &table)
                ),
                None => format!("-- {} · 还没有表\nSELECT 1;\n", profile.name),
            })
        } else {
            String::new()
        };

        self.next_tab_id += 1;
        let id = self.next_tab_id;
        let (editor, completion_catalog) = self.make_editor(
            format!("query-{id}"),
            connection_id,
            profile.kind,
            dialect,
            &sql,
            database_override,
        );
        let session: Arc<dyn Session> = if profile.read_only {
            Arc::new(ReadOnlySession::new(session))
        } else {
            session
        };
        self.tabs.push(QueryTab {
            id,
            title: format!("查询 {id}"),
            file_path: None,
            connection_id,
            connection_name: profile.name,
            kind: profile.kind,
            dialect,
            session: Some(session),
            editor,
            job: None,
            results: Vec::new(),
            selected_result: 0,
            result_pane: ResultPane::Results,
            result_heights: HashMap::new(),
            result_top_baseline: None,
            failed_statement: None,
            results_hidden: false,
            summary: "尚未执行".into(),
            error: None,
            current_sql: String::new(),
            statement_total: 0,
            last_run_ms: 0.0,
            table: None,
            table_design: None,
            plan_blocks: Vec::new(),
            plan_error: None,
            plan_actual: false,
            plan_elapsed_ms: 0.0,
            plan_view_mode: PlanMode::default(),
            plan_search: String::new(),
            plan_min_cost: 0.0,
            plan_index_notice: None,
            previous_plans: Vec::new(),
            in_transaction: false,
            snippet_jumps: Vec::new(),
            snippet_text_len: 0,
            completion_database: database_override.map(str::to_string),
            completion_catalog,
        });
        self.active_tab = Some(self.tabs.len() - 1);
        Some(self.tabs.len() - 1)
    }

    /// Reconnects a tab's session on demand after "断开连接" or a session
    /// failure. Returns the shared session for query/transaction operations.
    pub(super) fn ensure_tab_session(&mut self, index: usize) -> Option<Arc<dyn Session>> {
        if let Some(session) = self.tabs.get(index).and_then(|tab| tab.session.clone()) {
            return Some(session);
        }
        let Some(tab) = self.tabs.get(index) else {
            return None;
        };
        let connection_id = tab.connection_id;
        let database_hint = tab
            .table
            .as_ref()
            .and_then(|table| table.database.clone());
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            self.status = "保存连接已删除，无法重连".into();
            return None;
        };
        let result: Result<Arc<dyn Session>, String> = match profile.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .map(|session| Arc::new(session) as Arc<dyn Session>)
                .map_err(|error| format!("无法打开 {}：{error}", profile.target)),
            ConnectionKind::Mysql => match self.server_configs.get(&connection_id).cloned() {
                Some(ServerConfig::Mysql(mut config)) => {
                    if let Some(database) = database_hint {
                        config.database = Some(database);
                    }
                    MysqlSession::connect(config)
                        .map(|session| Arc::new(session) as Arc<dyn Session>)
                        .map_err(|error| format!("无法连接 {}：{error}", profile.name))
                }
                _ => Err("该 MySQL 连接缺少密码，请重新编辑连接".into()),
            },
            ConnectionKind::Mssql => match self.server_configs.get(&connection_id).cloned() {
                Some(ServerConfig::Mssql(mut config)) => {
                    if let Some(database) = database_hint {
                        config.database = Some(database);
                    }
                    MssqlSession::connect(config)
                        .map(|session| Arc::new(session) as Arc<dyn Session>)
                        .map_err(|error| format!("无法连接 {}：{error}", profile.name))
                }
                _ => Err("该 MSSQL 连接缺少密码，请重新编辑连接".into()),
            },
        };
        match result {
            Ok(session) => {
                let session: Arc<dyn Session> = if profile.read_only {
                    Arc::new(ReadOnlySession::new(session))
                } else {
                    session
                };
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.session = Some(session.clone());
                    tab.error = None;
                }
                Some(session)
            }
            Err(error) => {
                self.status = error.clone();
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.error = Some(error);
                }
                None
            }
        }
    }

    pub(super) fn table_ref(&self, connection_id: u64, name: &str) -> TableRef {
        self.metadata
            .get(&connection_id)
            .and_then(|metadata| {
                metadata
                    .tables
                    .iter()
                    .chain(metadata.views.iter())
                    .find(|table| table.name.eq_ignore_ascii_case(name))
            })
            .map(|table| TableRef {
                database: table.database.clone(),
                schema: table.schema.clone(),
                name: table.name.clone(),
            })
            .unwrap_or_else(|| TableRef {
                database: None,
                schema: None,
                name: name.to_string(),
            })
    }

    pub(super) fn close_tabs_for_object(&mut self, connection_id: u64, table: &TableRef) {
        let mut index = self.tabs.len();
        while index > 0 {
            index -= 1;
            let matches = self.tabs.get(index).is_some_and(|tab| {
                tab.connection_id == connection_id
                    && tab.table.as_ref().is_some_and(|candidate| {
                        candidate.table.eq_ignore_ascii_case(&table.name)
                            && candidate.database.as_deref() == table.database.as_deref()
                    })
            });
            if matches {
                self.close_tab(index);
            }
        }
    }

    pub(super) fn create_tab_with_sql(
        &mut self,
        connection_id: u64,
        sql: String,
        auto_run: bool,
    ) -> Option<usize> {
        let index = self.create_tab(connection_id)?;
        if let Some(tab) = self.tabs.get_mut(index) {
            let _ = tab.editor.set_text(None, &sql, "table");
        }
        if auto_run {
            self.start_run(index);
        }
        Some(index)
    }

    pub(super) fn new_query(&mut self) {
        let connection_id = self
            .active_tab
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.connection_id)
            .or_else(|| self.connections.list().first().map(|profile| profile.id));
        if let Some(id) = connection_id {
            self.create_tab(id);
        } else {
            self.status = "请先打开一个数据库".into();
        }
    }

    pub(super) fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if let Some(job) = self.tabs[index].job.take() {
            job.cancel();
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active_tab = None;
        } else if let Some(active) = self.active_tab {
            self.active_tab = Some(if index < active {
                active - 1
            } else {
                index.min(self.tabs.len() - 1)
            });
        }
    }

    pub(super) fn close_other_tabs(&mut self, keep: usize) {
        if keep >= self.tabs.len() {
            return;
        }
        let keep_id = self.tabs[keep].id;
        let mut index = self.tabs.len();
        while index > 0 {
            index -= 1;
            if index != keep {
                self.close_tab(index);
            }
        }
        if let Some(position) = self.tabs.iter().position(|tab| tab.id == keep_id) {
            self.active_tab = Some(position);
        }
    }

    pub(super) fn close_tabs_to_right(&mut self, keep_up_to: usize) {
        if keep_up_to + 1 >= self.tabs.len() {
            return;
        }
        let mut index = self.tabs.len();
        while index > keep_up_to + 1 {
            index -= 1;
            self.close_tab(index);
        }
    }

    pub(super) fn close_all_tabs(&mut self) {
        while let Some(index) = self.tabs.len().checked_sub(1) {
            self.close_tab(index);
        }
    }

    pub(super) fn duplicate_tab(&mut self, index: usize) {
        let Some(source) = self.tabs.get(index) else {
            return;
        };
        if source.table.is_some() {
            self.status = "表数据标签不能复制".into();
            return;
        }
        if source.table_design.is_some() {
            self.status = "表设计标签不能复制".into();
            return;
        }
        let connection_id = source.connection_id;
        let sql = source.editor.text();
        let title = source.title.clone();
        if let Some(new_index) = self.create_tab(connection_id) {
            if let Some(tab) = self.tabs.get_mut(new_index) {
                tab.editor.load(&sql);
                tab.title = title;
                tab.summary = "已复制标签".into();
                tab.results.clear();
                tab.error = None;
                tab.result_pane = ResultPane::Results;
                tab.result_heights.clear();
                tab.result_top_baseline = None;
                tab.failed_statement = None;
            }
            self.active_tab = Some(new_index);
            self.results_pane_height = 0.0;
        }
    }

    pub(super) fn refresh_metadata(&mut self, id: u64) {
        self.refresh_metadata_with_system(id, self.settings.show_system_objects);
    }

    /// Reloads one connection's metadata, choosing whether system databases
    /// and objects are included. The object search window can ask for them
    /// independently of the object tree's "显示系统对象" setting.
    pub(super) fn refresh_metadata_with_system(&mut self, id: u64, include_system: bool) {
        let Some(profile) = self.connections.get(id) else {
            return;
        };
        let kind = profile.kind;
        let name = profile.name.clone();
        let target = profile.target.clone();
        match kind {
            ConnectionKind::Sqlite => {
                self.metadata.insert(id, Metadata::load(&target));
                self.status = format!("已刷新 {name}");
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) = self.server_configs.get(&id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                match MysqlSession::connect(config) {
                    Ok(session) => {
                        self.metadata.insert(
                            id,
                            Metadata::load_mysql(&session, include_system),
                        );
                        self.status = format!("已刷新 {name}");
                    }
                    Err(error) => self.status = format!("刷新失败：{error}"),
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) = self.server_configs.get(&id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                match MssqlSession::connect(config) {
                    Ok(session) => {
                        self.metadata.insert(
                            id,
                            Metadata::load_mssql(&session, include_system),
                        );
                        self.status = format!("已刷新 {name}");
                    }
                    Err(error) => self.status = format!("刷新失败：{error}"),
                }
            }
        }
        self.sync_completion_catalogs();
    }

    pub(super) fn start_or_cancel(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs[index].job.is_some() {
            if let Some(job) = &self.tabs[index].job {
                job.cancel();
            }
            self.tabs[index].summary = "正在取消…".into();
            return;
        }
        if self.tabs[index].table.is_some() {
            self.run_table_query(index);
            return;
        }
        // F5 / 工具栏执行与参考应用一致：有选区只执行选区，无选区执行整段 SQL。
        let selected = {
            let tab = &self.tabs[index];
            let selection = tab.editor.selection();
            if selection.is_empty() {
                String::new()
            } else {
                tab.editor.selected_text().trim().to_string()
            }
        };
        if selected.is_empty() {
            self.start_run(index);
        } else {
            self.start_run_sql(index, selected);
        }
    }

    pub(super) fn start_run(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs[index].table.is_some() {
            self.run_table_query(index);
            return;
        }
        let sql = self.tabs[index].editor.text();
        self.start_run_sql(index, sql);
    }

    /// Opens the DDL of the table/view/routine under the caret in a new tab.
    pub(super) fn goto_definition(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let connection_id = tab.connection_id;
        let kind = tab.kind;
        let selection = tab.editor.selection();
        let text = tab.editor.text();
        let Some((parts, hint)) = definition_target_at(&text, selection.head) else {
            self.status = "光标不在对象名上".into();
            return;
        };
        let label = parts.join(".");

        let target = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| find_definition(metadata, kind, &parts, hint));

        match target {
            Some(DefinitionTarget::Table(table)) => {
                self.ddl_view = None;
                self.show_ddl(connection_id, &table);
                self.open_ddl_tab(connection_id, format!("定义 · {}", table.name));
            }
            Some(DefinitionTarget::Routine(routine)) => {
                self.ddl_view = None;
                self.show_routine_sql(connection_id, &routine);
                self.open_ddl_tab(connection_id, format!("定义 · {}", routine.name));
            }
            None => self.status = format!("没有找到「{label}」的定义"),
        }
    }

    pub(super) fn start_run_at_cursor(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs[index].table.is_some() {
            self.run_table_query(index);
            return;
        }
        let sql = {
            let tab = &self.tabs[index];
            let selection = tab.editor.selection();
            let selected = if selection.is_empty() {
                String::new()
            } else {
                tab.editor.selected_text().trim().to_string()
            };
            if !selected.is_empty() {
                selected
            } else {
                let text = tab.editor.text();
                let cursor = cursor_char_offset(&text, selection.head.line, selection.head.col);
                statement_at(&text, tab.dialect, cursor).unwrap_or(text)
            }
        };
        self.start_run_sql(index, sql);
    }

    pub(super) fn start_run_sql(&mut self, index: usize, sql: String) {
        if index >= self.tabs.len() || self.tabs[index].job.is_some() {
            return;
        }
        if sql.trim().is_empty() {
            self.tabs[index].error = Some("SQL 为空".into());
            return;
        }

        let dialect = self.tabs[index].dialect;
        let mut warnings = Vec::new();
        for statement in split_statements(&sql, dialect) {
            for issue in check_statement(&statement, dialect) {
                if !warnings.contains(&issue.message) {
                    warnings.push(issue.message);
                }
            }
        }

        if warnings.is_empty() {
            self.begin_run(index, sql);
        } else {
            self.pending_run = Some(PendingRun {
                tab_id: self.tabs[index].id,
                sql,
                warnings,
            });
        }
    }

    pub(super) fn begin_run(&mut self, index: usize, sql: String) {
        self.begin_run_inner(index, sql, None);
    }

    pub(super) fn begin_run_with_params(&mut self, index: usize, sql: String, params: Vec<DbValue>) {
        self.begin_run_inner(index, sql, Some(params));
    }

    pub(super) fn begin_run_inner(&mut self, index: usize, sql: String, params: Option<Vec<DbValue>>) {
        if self.tabs.get(index).is_none_or(|tab| tab.job.is_some()) {
            return;
        }
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let max_rows = self.settings.max_result_rows;
        let ctx = self.ctx.clone();
        let dialect = tab.dialect;
        let timeout = (self.settings.query_timeout_secs > 0)
            .then(|| Duration::from_secs(self.settings.query_timeout_secs));
        let job = match params {
            Some(params) => QueryJob::start_with_params(
                session, sql, params, max_rows, dialect, ctx, timeout,
            ),
            None => QueryJob::start(session, sql, max_rows, dialect, ctx, timeout),
        };
        tab.results.clear();
        tab.selected_result = 0;
        tab.result_pane = ResultPane::Results;
        tab.result_heights.clear();
        tab.result_top_baseline = None;
        tab.failed_statement = None;
        tab.results_hidden = false;
        tab.error = None;
        tab.summary = "执行中…".into();
        tab.current_sql.clear();
        tab.statement_total = 0;
        tab.job = Some(job);
    }

    pub(super) fn begin_run_by_id(&mut self, tab_id: u64, sql: String) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == tab_id) {
            self.begin_run(index, sql);
        }
    }

    pub(super) fn poll_jobs(&mut self, ctx: &egui::Context) {
        let mut history_events: Vec<(String, u64, bool, HistoryMeta)> = Vec::new();
        let mut use_events: Vec<(usize, u64, String)> = Vec::new();
        let mut any_running = false;

        for index in 0..self.tabs.len() {
            let Some(job) = self.tabs[index].job.take() else {
                continue;
            };
            let mut keep = true;
            let connection_id = self.tabs[index].connection_id;
            let tab_kind = self.tabs[index].kind;
            let layout_key = self.tabs[index]
                .table
                .as_ref()
                .map(|table| grid_layout_key(connection_id, table));
            let saved_layout = layout_key
                .as_ref()
                .and_then(|key| self.settings.grid_layouts.get(key).cloned());
            let history_meta = HistoryMeta {
                connection_id: Some(connection_id),
                connection_name: self
                    .connections
                    .get(connection_id)
                    .map(|profile| profile.name.clone())
                    .unwrap_or_default(),
                dialect: tab_kind.label().to_string(),
                database_name: self
                    .metadata
                    .get(&connection_id)
                    .and_then(|metadata| metadata.current_database.clone()),
                source: if self.tabs[index].table.is_some() {
                    "表数据".into()
                } else {
                    "编辑器".into()
                },
            };
            let mut use_candidate: Option<(usize, String)> = None;
            let mut applied_use: Option<String> = None;
            {
                let tab = &mut self.tabs[index];
                while let Ok(event) = job.receiver.try_recv() {
                    match event {
                        QueryEvent::Statement {
                            index: statement,
                            total,
                            sql,
                        } => {
                            if tab_kind != ConnectionKind::Sqlite
                                && let Some(database) = parse_use_database(&sql)
                            {
                                use_candidate = Some((statement, database));
                            }
                            tab.current_sql = sql;
                            tab.statement_total = total;
                            tab.summary = format!("执行第 {}/{} 条…", statement + 1, total);
                        }
                        QueryEvent::Result {
                            index: statement,
                            results,
                        } => {
                            if use_candidate
                                .as_ref()
                                .is_some_and(|(index, _)| *index == statement)
                            {
                                applied_use = use_candidate.take().map(|(_, database)| database);
                            }
                            let duration = results
                                .iter()
                                .map(|result| result.elapsed.as_millis() as u64)
                                .max()
                                .unwrap_or(0);
                            for result in results {
                                let mut grid = ResultGrid::default();
                                if let Some(table) = &tab.table
                                    && supports_inline_edit(table.kind)
                                    && !table.read_only
                                {
                                    grid.set_editable(
                                        table.table.clone(),
                                        table.pk_columns.clone(),
                                        table.kind,
                                        table.database.clone(),
                                        table.schema.clone(),
                                    );
                                    grid.set_editing(table.editing);
                                }
                                grid.set_result(&result);
                                grid.set_statement(tab.current_sql.clone());
                                if let Some(table) = &tab.table {
                                    if let Some(key) = &layout_key {
                                        grid.set_layout_key(Some(key.clone()));
                                        if let Some(layout) = &saved_layout {
                                            grid.apply_layout(layout);
                                        }
                                        grid.set_required_columns(
                                            table
                                                .columns
                                                .iter()
                                                .filter(|column| {
                                                    column.not_null && !column.auto_increment
                                                })
                                                .map(|column| column.name.clone())
                                                .collect(),
                                        );
                                    }
                                    if let Some(rowid) = &table.rowid {
                                        grid.hide_column(rowid);
                                    }
                                    grid.set_server_sort(&table.sort);
                                }
                                tab.results.push(grid);
                            }
                            tab.selected_result = tab.results.len().saturating_sub(1);
                            tab.summary = format!(
                                "第 {}/{} 条完成",
                                statement + 1,
                                tab.statement_total.max(1)
                            );
                            history_events.push((tab.current_sql.clone(), duration, true, history_meta.clone()));
                        }
                        QueryEvent::Error {
                            index: statement,
                            message,
                            cancelled,
                        } => {
                            if use_candidate
                                .as_ref()
                                .is_some_and(|(index, _)| *index == statement)
                            {
                                use_candidate = None;
                            }
                            tab.failed_statement = Some(QueryFailure {
                                sql: tab.current_sql.clone(),
                                message: message.clone(),
                                cancelled,
                                timed_out: message.contains("超时"),
                            });
                            tab.error = Some(message.clone());
                            tab.summary = if cancelled {
                                "已取消".into()
                            } else {
                                format!(
                                    "失败（第 {}/{} 条）",
                                    statement + 1,
                                    tab.statement_total.max(1)
                                )
                            };
                            history_events.push((tab.current_sql.clone(), 0, false, history_meta.clone()));
                        }
                        QueryEvent::Finished {
                            elapsed_ms,
                            cancelled,
                        } => {
                            tab.last_run_ms = elapsed_ms;
                            if cancelled {
                                tab.summary = "已取消".into();
                            } else if tab.error.is_none() {
                                tab.summary = format!("完成 / {elapsed_ms:.1} ms");
                                if let Some(database) = applied_use.take() {
                                    use_events.push((index, connection_id, database));
                                }
                            }
                            keep = false;
                        }
                    }
                }
            }

            if keep {
                self.tabs[index].job = Some(job);
                any_running = true;
            }
        }

        if !history_events.is_empty() && self.settings.history_enabled {
            let dedupe = self.settings.history_dedupe;
            for (sql, duration_ms, success, meta) in history_events {
                if sql.trim().is_empty() {
                    continue;
                }
                self.history
                    .add_record_with_dedupe(sql, duration_ms, success, meta, dedupe);
            }
            self.history.trim_to(self.settings.history_limit);
            self.save_history();
        }

        for (tab_index, connection_id, database) in use_events {
            if let Some(tab) = self.tabs.get_mut(tab_index) {
                tab.completion_database = Some(database.clone());
            }
            self.apply_current_database(connection_id, database);
        }

        if any_running {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
}
