//! Table, column, index, constraint, trigger, view and data-edit operations.

use super::*;

impl DbCraftApp {
    pub(super) fn open_table(&mut self, connection_id: u64, table: TableRef) {
        let Some(kind) = self
            .connections
            .get(connection_id)
            .map(|profile| profile.kind)
        else {
            return;
        };
        if !supports_table_page(kind) {
            self.status = format!("{} 表数据页尚未接入", kind.label());
            return;
        }
        let target = self
            .connections
            .get(connection_id)
            .map(|profile| profile.target.clone())
            .unwrap_or_default();
        let Some(index) = self.create_tab(connection_id) else {
            return;
        };
        let columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .map(|metadata| metadata.columns.clone())
            .unwrap_or_default();
        let mut pk_columns = columns
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| column.name.clone())
            .collect::<Vec<_>>();
        let mut rowid = None;
        if kind == ConnectionKind::Sqlite && pk_columns.is_empty() {
            rowid = sqlite_rowid_column(&target, &table, &columns);
            if let Some(column) = &rowid {
                pk_columns.push(column.clone());
            }
        }

        let page_size = 200;
        let sort = sort_from_env();
        let filters = filters_from_env(&columns);
        let label = table.label();
        let read_only = self
            .connections
            .get(connection_id)
            .is_some_and(|profile| profile.read_only);
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.title = format!("表 {label}");
            tab.table = Some(TableData {
                kind,
                database: table.database,
                schema: table.schema,
                table: table.name,
                page: 0,
                page_size,
                filter: String::new(),
                filters,
                sort,
                columns,
                pk_columns,
                rowid,
                editing: !read_only && std::env::var_os("DBCRAFT_AUTO_EDIT").is_some(),
                read_only,
                filter_column: String::new(),
                filter_op: FilterOp::Contains,
                filter_value: String::new(),
            });
        }
        self.run_table_query(index);
        if std::env::var_os("DBCRAFT_AUTO_INSERT").is_some() {
            self.open_insert_dialog(index);
        }
    }

    pub(super) fn run_table_query(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let Some(table) = &tab.table else {
            return;
        };
        let table_ref = TableRef {
            database: table.database.clone(),
            schema: table.schema.clone(),
            name: table.table.clone(),
        };
        let (sql, params) = table_sql_with_rowid(
            table.kind,
            &table_ref,
            table.page,
            table.page_size,
            &table.filter,
            &table.filters,
            &table.sort,
            table.rowid.as_deref(),
        );
        let _ = tab.editor.set_text(None, &sql, "table");
        self.begin_run_with_params(index, sql, params);
    }

    pub(super) fn request_save_table_edits(&mut self, index: usize, auto: bool) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if tab.job.is_some() {
            return;
        }
        let edits = tab
            .results
            .get(tab.selected_result)
            .map(ResultGrid::pending_edits)
            .unwrap_or(0);
        if edits == 0 {
            return;
        }
        if self.settings.grid_confirm_commit {
            let tab_id = tab.id;
            self.pending_commit = Some(PendingCommit {
                tab_id,
                edits,
                auto,
            });
        } else {
            self.save_table_edits(index);
        }
    }

    pub(super) fn poll_auto_commit(&mut self, ctx: &egui::Context) {
        if !self.settings.grid_auto_commit || self.pending_commit.is_some() {
            return;
        }
        let mut ready = None;
        for (index, tab) in self.tabs.iter().enumerate() {
            if tab.job.is_some() || tab.table.is_none() {
                continue;
            }
            let Some(grid) = tab.results.get(tab.selected_result) else {
                continue;
            };
            let pending = grid.pending_edits();
            if pending == 0 {
                continue;
            }
            if self.auto_commit_blocked == Some((tab.id, pending)) {
                continue;
            }
            if grid.auto_commit_ready(Duration::from_millis(800)) {
                ready = Some(index);
                break;
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(index) = ready {
            self.request_save_table_edits(index, true);
        }
    }

    pub(super) fn show_commit_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_commit.take() else {
            return;
        };
        let mut decision = None;
        let mut close = false;
        let tokens = Tokens::of(ctx);
        let response = egui::Modal::new(egui::Id::unique("confirm-commit-edits"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(500.0);
                modal_header(
                    ui,
                    "确认提交修改",
                    "将在一个事务中提交当前表数据的全部修改。",
                    &tokens,
                    &mut close,
                );
                modal_body(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!("待提交 {} 处单元格修改。", pending.edits))
                            .size(12.0)
                            .color(tokens.text.default),
                    );
                    ui.add_space(8.0);
                    modal_note(
                        ui,
                        "提交前会校验主键并执行乐观并发检查；任一修改失败将整体回滚。",
                        &tokens,
                    );
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "提交修改",
                        PaneButtonKind::Primary,
                        true,
                        &tokens,
                    )
                    .clicked()
                    {
                        decision = Some(true);
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if close && decision.is_none() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.id == pending.tab_id) {
                    self.save_table_edits(index);
                    if self.tabs[index].error.is_some() && pending.auto {
                        self.auto_commit_blocked = Some((pending.tab_id, pending.edits));
                    }
                }
            }
            Some(false) => {
                if pending.auto {
                    self.auto_commit_blocked = Some((pending.tab_id, pending.edits));
                }
            }
            None => self.pending_commit = Some(pending),
        }
    }

    pub(super) fn save_table_edits(&mut self, index: usize) {
        if index >= self.tabs.len() || self.tabs[index].job.is_some() {
            return;
        }
        let selected = self.tabs[index].selected_result;
        let Some(grid) = self.tabs[index].results.get(selected) else {
            return;
        };
        let edits = grid.pending_edit_requests();
        if edits.is_empty() {
            return;
        }
        if edits.iter().any(|edit| edit.primary_key.is_empty()) {
            self.tabs[index].error = Some("表没有主键，无法安全更新".into());
            return;
        }

        let edit_count = edits.len();
        let statements: Vec<ParamStatement> = edits
            .iter()
            .map(|edit| ParamStatement::expect_one(edit.sql(), edit.params()))
            .collect();
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };

        match session.execute_params_batch(&statements) {
            Ok(_) => {
                if let Some(grid) = self.tabs[index].results.get_mut(selected) {
                    grid.clear_edits();
                }
                self.status = format!("已保存 {edit_count} 处修改（单事务）");
                self.tabs[index].error = None;
                self.run_table_query(index);
            }
            Err(DbError::Conflict(_)) => {
                self.tabs[index].error =
                    Some("未找到要更新的行（可能已被其他会话修改），本次修改已回滚".into());
            }
            Err(error) => {
                self.tabs[index].error = Some(format!("保存失败（已回滚）：{error}"));
            }
        }
    }

    pub(super) fn open_insert_dialog(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let Some(table) = &tab.table else {
            return;
        };
        if !supports_inline_edit(table.kind) {
            self.status = format!("{} 表数据目前为只读", table.kind.label());
            return;
        }
        let Some(metadata) = self.metadata.get(&tab.connection_id) else {
            return;
        };
        if metadata.views.iter().any(|view| {
            view.name.eq_ignore_ascii_case(&table.table)
                && view.database.as_deref() == table.database.as_deref()
        }) {
            self.status = "视图不支持插入行".into();
            return;
        }
        let Some(definition) = metadata.tables.iter().find(|candidate| {
            candidate.name.eq_ignore_ascii_case(&table.table)
                && candidate.database.as_deref() == table.database.as_deref()
        }) else {
            return;
        };

        let pk_count = definition
            .columns
            .iter()
            .filter(|column| column.primary_key)
            .count();
        let auto_pk = if pk_count == 1 {
            definition
                .columns
                .iter()
                .find(|column| {
                    column.primary_key
                        && (column.auto_increment
                            || (tab.kind == ConnectionKind::Sqlite
                                && column.data_type.trim().eq_ignore_ascii_case("INTEGER")))
                })
                .map(|column| column.name.as_str())
        } else {
            None
        };

        let fields = definition
            .columns
            .iter()
            .filter(|column| Some(column.name.as_str()) != auto_pk)
            .map(|column| InsertField {
                name: column.name.clone(),
                data_type: column.data_type.clone(),
                not_null: column.not_null,
                value: if tab.kind == ConnectionKind::Sqlite {
                    column.default_value.clone().unwrap_or_default()
                } else {
                    String::new()
                },
                default_value: if tab.kind == ConnectionKind::Sqlite {
                    None
                } else {
                    column.default_value.clone()
                },
            })
            .collect();

        self.insert_dialog = Some(InsertDraft {
            tab_id: tab.id,
            database: table.database.clone(),
            schema: table.schema.clone(),
            table: table.table.clone(),
            fields,
        });
    }

    pub(super) fn open_filter_dialog(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let Some(table) = &tab.table else {
            return;
        };
        if table.columns.is_empty() {
            self.status = "没有列信息，无法筛选".into();
            return;
        }
        self.filter_dialog = Some(FilterDraft {
            tab_id: tab.id,
            filters: table.filters.clone(),
            columns: table.columns.clone(),
        });
    }

    pub(super) fn apply_filter_dialog(&mut self, draft: FilterDraft) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == draft.tab_id) else {
            return;
        };
        let Some(table) = self.tabs[index].table.as_mut() else {
            return;
        };
        table.filters = draft.filters;
        table.page = 0;
        self.run_table_query(index);
    }

    pub(super) fn open_create_table_dialog(&mut self, connection_id: u64) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let id_type = match profile.kind {
            ConnectionKind::Sqlite => "INTEGER",
            ConnectionKind::Mysql => "BIGINT",
            ConnectionKind::Mssql => "INT",
        };
        let name_type = create_table_default_type(profile.kind);
        let database = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.current_database.clone());
        let schema = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.current_schema.clone())
            .or_else(|| {
                (profile.kind == ConnectionKind::Mssql).then(|| "dbo".to_string())
            });
        self.create_table_dialog = Some(CreateTableDraft {
            connection_id,
            kind: profile.kind,
            database,
            schema,
            name: "new_table".into(),
            columns: vec![
                NewColumn {
                    name: "id".into(),
                    data_type: id_type.into(),
                    primary_key: true,
                    autoincrement: true,
                    not_null: true,
                    default_value: String::new(),
                },
                NewColumn {
                    name: "name".into(),
                    data_type: name_type.into(),
                    primary_key: false,
                    autoincrement: false,
                    not_null: true,
                    default_value: String::new(),
                },
            ],
            error: None,
        });
    }

    pub(super) fn create_table(&mut self, mut draft: CreateTableDraft) {
        draft.schema = draft
            .schema
            .as_deref()
            .map(str::trim)
            .filter(|schema| !schema.is_empty())
            .map(str::to_string);
        let sql = match create_table_sql(&draft) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.create_table_dialog = Some(draft);
                return;
            }
        };
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let result = match draft.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .and_then(|session| session.execute(&sql, 10_000)),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.create_table_dialog = Some(draft);
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10_000))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.create_table_dialog = Some(draft);
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10_000))
            }
        };
        match result {
            Ok(_) => {
                let name = draft.name.trim().to_string();
                self.refresh_metadata(draft.connection_id);
                self.status = format!("已创建表 {name}");
                self.create_table_dialog = None;
                self.open_table(
                    draft.connection_id,
                    TableRef {
                        database: draft.database.clone(),
                        schema: draft.schema.clone(),
                        name,
                    },
                );
            }
            Err(error) => {
                draft.error = Some(error.to_string());
                self.create_table_dialog = Some(draft);
            }
        }
    }

    pub(super) fn open_index_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.index_dialog = Some(IndexDraft {
            connection_id,
            table,
            name: String::new(),
            columns: String::new(),
            included: String::new(),
            filter: String::new(),
            unique: false,
            original_name: None,
            error: None,
        });
    }

    pub(super) fn open_index_edit_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        index: dbcraft_schema::IndexMeta,
    ) {
        self.index_dialog = Some(IndexDraft {
            connection_id,
            table,
            name: index.name.clone(),
            columns: index.columns.join(", "),
            included: index.included.join(", "),
            filter: index.filter.unwrap_or_default(),
            unique: index.unique,
            original_name: Some(index.name),
            error: None,
        });
    }

    pub(super) fn create_index(&mut self, mut draft: IndexDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let columns = parse_index_columns(&draft.columns);
        let included = parse_index_columns(&draft.included);
        let filter = draft.filter.trim();
        let filter = (!filter.is_empty()).then_some(filter);
        let create = match create_index_sql_with_options(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            &columns,
            draft.unique,
            &included,
            filter,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.index_dialog = Some(draft);
                return;
            }
        };
        let mut statements = Vec::new();
        if let Some(original) = &draft.original_name {
            statements.push(drop_index_sql(
                profile.kind,
                draft.table.database.as_deref(),
                draft.table.schema.as_deref(),
                &draft.table.name,
                original,
            ));
        }
        statements.push(create);
        let result: Result<(), String> = match profile.kind {
            ConnectionKind::Sqlite => (|| {
                let session = SqliteSession::open(&profile.target).map_err(|e| e.to_string())?;
                for sql in &statements {
                    session.execute(sql, 10_000).map_err(|e| e.to_string())?;
                }
                Ok(())
            })(),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.index_dialog = Some(draft);
                    return;
                };
                (|| {
                    let session = MysqlSession::connect(config).map_err(|e| e.to_string())?;
                    for sql in &statements {
                        session.execute(sql, 10_000).map_err(|e| e.to_string())?;
                    }
                    Ok(())
                })()
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.index_dialog = Some(draft);
                    return;
                };
                (|| {
                    let session = MssqlSession::connect(config).map_err(|e| e.to_string())?;
                    for sql in &statements {
                        session.execute(sql, 10_000).map_err(|e| e.to_string())?;
                    }
                    Ok(())
                })()
            }
        };
        match result {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                let name = draft.name.trim();
                self.status = match &draft.original_name {
                    Some(original) if !original.eq_ignore_ascii_case(name) => format!(
                        "已将索引 {original} 重命名为 {name}（{}）",
                        draft.table.label()
                    ),
                    Some(_) => format!("已更新索引 {name}（{}）", draft.table.label()),
                    None => format!("已在 {} 创建索引 {name}", draft.table.label()),
                };
                self.index_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.index_dialog = Some(draft);
            }
        }
    }

    pub(super) fn execute_index_drop(&mut self, pending: PendingIndexDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = drop_index_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.table.name,
            &pending.index,
        );
        let result = match profile.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .and_then(|session| session.execute(&sql, 10)),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
        };
        match result {
            Ok(_) => {
                self.refresh_metadata(pending.connection_id);
                self.status = format!(
                    "已删除索引 {}（{}）",
                    pending.index,
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除索引失败：{error}");
            }
        }
    }

    pub(super) fn open_add_column_dialog(&mut self, connection_id: u64, table: TableRef) {
        let data_type = self
            .connections
            .get(connection_id)
            .map(|profile| match profile.kind {
                ConnectionKind::Sqlite => "TEXT",
                ConnectionKind::Mysql => "VARCHAR(100)",
                ConnectionKind::Mssql => "NVARCHAR(100)",
            })
            .unwrap_or("TEXT");
        self.add_column_dialog = Some(AddColumnDraft {
            connection_id,
            table,
            name: String::new(),
            data_type: data_type.into(),
            not_null: false,
            default_value: String::new(),
            error: None,
        });
    }

    pub(super) fn add_column(&mut self, mut draft: AddColumnDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match add_column_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            draft.data_type.trim(),
            draft.not_null,
            draft.default_value.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.add_column_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已向 {} 添加列 {}",
                    draft.table.label(),
                    draft.name.trim()
                );
                self.add_column_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.add_column_dialog = Some(draft);
            }
        }
    }

    pub(super) fn open_drop_column_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        column: Option<String>,
    ) {
        let columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .map(|table| {
                table
                    .columns
                    .iter()
                    .map(|column| column.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let column = column.filter(|name| columns.iter().any(|candidate| candidate == name));
        self.drop_column_dialog = Some(DropColumnDraft {
            connection_id,
            table,
            columns,
            column,
            error: None,
        });
    }

    pub(super) fn drop_column(&mut self, mut draft: DropColumnDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let Some(column) = draft.column.clone() else {
            draft.error = Some("请选择要删除的列".into());
            self.drop_column_dialog = Some(draft);
            return;
        };
        let sql = drop_column_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &column,
        );
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.close_tabs_for_object(draft.connection_id, &draft.table);
                self.status = format!("已从 {} 删除列 {}", draft.table.label(), column);
                self.drop_column_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.drop_column_dialog = Some(draft);
            }
        }
    }

    pub(super) fn open_rename_table_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.rename_table_dialog = Some(RenameTableDraft {
            connection_id,
            new_name: table.name.clone(),
            table,
            error: None,
        });
    }

    pub(super) fn rename_table(&mut self, mut draft: RenameTableDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match rename_table_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.new_name.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.rename_table_dialog = Some(draft);
                return;
            }
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .and_then(|session| session.execute(&sql, 10)),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.rename_table_dialog = Some(draft);
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.rename_table_dialog = Some(draft);
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
        };
        match result {
            Ok(_) => {
                let old = draft.table.clone();
                let new_name = draft.new_name.trim().to_string();
                self.refresh_metadata(draft.connection_id);
                self.close_tabs_for_object(draft.connection_id, &old);
                self.status = format!("已将表 {} 重命名为 {}", old.label(), new_name);
                self.rename_table_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error.to_string());
                self.rename_table_dialog = Some(draft);
            }
        }
    }

    pub(super) fn open_rebuild_table_dialog(&mut self, connection_id: u64, table: TableRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        if profile.kind != ConnectionKind::Sqlite {
            self.status = "重建表目前只支持 SQLite".into();
            return;
        }
        let result = SqliteSession::open(&profile.target).and_then(|session| {
            session.query_params(
                "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                &[DbValue::Text(table.name.clone())],
                1,
            )
        });
        let source_sql = match result {
            Ok(result) => result
                .rows
                .first()
                .and_then(|row| match row.first() {
                    Some(DbValue::Text(sql)) => Some(sql.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
            Err(error) => {
                self.status = format!("读取建表语句失败：{error}");
                return;
            }
        };
        let Some((body, suffix)) = sqlite_create_table_parts(&source_sql) else {
            self.status = "该表没有可解析的 CREATE TABLE，暂不支持重建".into();
            return;
        };
        self.rebuild_table_dialog = Some(RebuildTableDraft {
            connection_id,
            table,
            source_sql,
            body,
            suffix,
            error: None,
        });
    }

    pub(super) fn rebuild_table(&mut self, draft: RebuildTableDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        if profile.kind != ConnectionKind::Sqlite {
            self.status = "重建表目前只支持 SQLite".into();
            return;
        }
        let outcome = (|| -> Result<(SqliteRebuildPlan, u64), String> {
            let session = SqliteSession::open(&profile.target).map_err(|error| error.to_string())?;
            let plan = sqlite_rebuild_plan(
                &session,
                &draft.table.name,
                &draft.body,
                &draft.suffix,
            )?;
            let rows = session
                .query_params(
                    &format!(
                        "SELECT COUNT(*) FROM {}",
                        quote_identifier(&draft.table.name)
                    ),
                    &[],
                    1,
                )
                .map_err(|error| error.to_string())?
                .rows
                .first()
                .and_then(|row| row.first())
                .and_then(|value| match value {
                    DbValue::Integer(rows) => Some(*rows as u64),
                    _ => None,
                })
                .unwrap_or(0);

            session
                .execute("PRAGMA foreign_keys = OFF", 1)
                .map_err(|error| format!("关闭外键检查失败：{error}"))?;
            session
                .execute("PRAGMA legacy_alter_table = ON", 1)
                .map_err(|error| format!("设置 legacy_alter_table 失败：{error}"))?;
            let statements: Vec<ParamStatement> = plan
                .statements
                .iter()
                .map(|sql| ParamStatement::new(sql.clone(), Vec::new()))
                .collect();
            let result = session.execute_params_batch(&statements);
            let _ = session.execute("PRAGMA legacy_alter_table = OFF", 1);
            let _ = session.execute("PRAGMA foreign_keys = ON", 1);
            result.map_err(|error| format!("重建失败（已回滚）：{error}"))?;
            Ok((plan, rows))
        })();

        match outcome {
            Ok((plan, rows)) => {
                self.refresh_metadata(draft.connection_id);
                let columns = self
                    .metadata
                    .get(&draft.connection_id)
                    .and_then(|metadata| {
                        metadata
                            .tables
                            .iter()
                            .find(|candidate| {
                                candidate.name.eq_ignore_ascii_case(&draft.table.name)
                            })
                            .cloned()
                    });
                let reload = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| {
                        tab.connection_id == draft.connection_id
                            && tab.table.as_ref().is_some_and(|table| {
                                table.table.eq_ignore_ascii_case(&draft.table.name)
                            })
                    })
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                for index in reload {
                    if let Some(definition) = &columns
                        && let Some(table) = self.tabs[index].table.as_mut()
                    {
                        table.columns = definition.columns.clone();
                        table.pk_columns = definition
                            .columns
                            .iter()
                            .filter(|column| column.primary_key)
                            .map(|column| column.name.clone())
                            .collect();
                        if table.pk_columns.is_empty() {
                            if let Some(rowid) = &table.rowid {
                                table.pk_columns.push(rowid.clone());
                            }
                        } else {
                            table.rowid = None;
                        }
                    }
                    self.run_table_query(index);
                }
                self.status = format!(
                    "已重建表 {}（复制 {rows} 行 / {} 列，临时表 {}）",
                    draft.table.label(),
                    plan.copy_columns.len(),
                    plan.temp_table
                );
            }
            Err(error) => self.status = error,
        }
    }

    pub(super) fn open_rename_column_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        column: Option<String>,
    ) {
        let columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .map(|table| {
                table
                    .columns
                    .iter()
                    .map(|column| column.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let column = column.filter(|name| columns.iter().any(|candidate| candidate == name));
        let new_name = column.clone().unwrap_or_default();
        self.rename_column_dialog = Some(RenameColumnDraft {
            connection_id,
            table,
            columns,
            column,
            new_name,
            error: None,
        });
    }

    pub(super) fn rename_column(&mut self, mut draft: RenameColumnDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let Some(column) = draft.column.clone() else {
            draft.error = Some("请选择要重命名的列".into());
            self.rename_column_dialog = Some(draft);
            return;
        };
        let sql = match rename_column_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &column,
            draft.new_name.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.rename_column_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.close_tabs_for_object(draft.connection_id, &draft.table);
                self.status = format!(
                    "已将 {} 的列 {} 重命名为 {}",
                    draft.table.label(),
                    column,
                    draft.new_name.trim()
                );
                self.rename_column_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.rename_column_dialog = Some(draft);
            }
        }
    }

    pub(super) fn open_modify_column_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        column: Option<String>,
    ) {
        let columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .map(|table| {
                table
                    .columns
                    .iter()
                    .filter(|column| column.computed.is_none())
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let column = column.filter(|name| columns.iter().any(|candidate| &candidate.name == name));
        let data_type = column
            .as_deref()
            .and_then(|name| columns.iter().find(|candidate| candidate.name == name))
            .map(|column| column.data_type.clone())
            .unwrap_or_default();
        self.modify_column_dialog = Some(ModifyColumnDraft {
            connection_id,
            table,
            columns,
            column,
            data_type,
            error: None,
        });
    }

    pub(super) fn modify_column(&mut self, mut draft: ModifyColumnDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let Some(column_name) = draft.column.clone() else {
            draft.error = Some("请选择要修改的列".into());
            self.modify_column_dialog = Some(draft);
            return;
        };
        let Some(column) = draft
            .columns
            .iter()
            .find(|column| column.name == column_name)
            .cloned()
        else {
            draft.error = Some("没有找到列信息".into());
            self.modify_column_dialog = Some(draft);
            return;
        };
        let sql = match modify_column_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &column,
            draft.data_type.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.modify_column_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.close_tabs_for_object(draft.connection_id, &draft.table);
                self.status = format!(
                    "已将 {} 的列 {} 类型改为 {}",
                    draft.table.label(),
                    column_name,
                    draft.data_type.trim()
                );
                self.modify_column_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.modify_column_dialog = Some(draft);
            }
        }
    }

    pub(super) fn open_column_attr_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        column: ColumnMeta,
    ) {
        let other_columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| {
                metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name)
            })
            .map(|table| {
                table
                    .columns
                    .iter()
                    .filter(|candidate| !candidate.name.eq_ignore_ascii_case(&column.name))
                    .map(|candidate| candidate.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        self.column_attr_dialog = Some(ColumnAttrDraft {
            connection_id,
            table,
            default_value: column.default_value.clone().unwrap_or_default(),
            comment: column.comment.clone().unwrap_or_default(),
            position: String::new(),
            column,
            other_columns,
            error: None,
        });
    }

    pub(super) fn apply_column_attr(&mut self, mut draft: ColumnAttrDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let statements = match column_attr_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.column,
            &draft.default_value,
            &draft.comment,
            &draft.position,
        ) {
            Ok(statements) => statements,
            Err(error) => {
                draft.error = Some(error);
                self.column_attr_dialog = Some(draft);
                return;
            }
        };
        let mut failure = None;
        for statement in &statements {
            if let Err(error) = self.run_admin_sql(draft.connection_id, statement) {
                failure = Some(error);
                break;
            }
        }
        match failure {
            None => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已更新 {} 的列属性 {}",
                    draft.table.label(),
                    draft.column.name
                );
                self.column_attr_dialog = None;
            }
            Some(error) => {
                draft.error = Some(error);
                self.column_attr_dialog = Some(draft);
            }
        }
    }

    pub(super) fn show_column_attr_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.column_attr_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = column_attr_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.column,
            &draft.default_value,
            &draft.comment,
            &draft.position,
        )
        .ok()
        .map(|statements| statements.join("\n\n"));
        let position_label = if draft.position.is_empty() {
            "不改变顺序".to_string()
        } else if draft.position == "__first__" {
            "移到第一位".to_string()
        } else {
            format!("移到 {} 之后", draft.position)
        };

        reference_window(format!("列属性 · {}", draft.column.name))
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!(
                    "表 {} · 类型 {}",
                    draft.table.label(),
                    draft.column.data_type
                ));
                ui.horizontal(|ui| {
                    ui.label("默认值");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.default_value)
                            .desired_width(340.0)
                            .hint_text("例如 0、'abc'；留空表示无默认值"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("注释");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.comment)
                            .desired_width(340.0)
                            .hint_text("留空表示清除注释"),
                    );
                });
                if kind == ConnectionKind::Mysql {
                    let other_columns = draft.other_columns.clone();
                    egui::ComboBox::from_label("列顺序")
                        .selected_text(position_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut draft.position,
                                String::new(),
                                "不改变顺序",
                            );
                            ui.selectable_value(
                                &mut draft.position,
                                "__first__".to_string(),
                                "移到第一位",
                            );
                            for column in other_columns {
                                ui.selectable_value(
                                    &mut draft.position,
                                    column.clone(),
                                    format!("移到 {column} 之后"),
                                );
                            }
                        });
                } else if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 不支持直接修改列属性，请使用「编辑表结构」中的「重建表…」编辑列定义。",
                    );
                } else {
                    ui.weak("MSSQL 不支持调整列顺序；默认值与注释可直接修改。");
                }
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let enabled = kind != ConnectionKind::Sqlite;
                    if ui.add_enabled(enabled, egui::Button::new("保存")).clicked() {
                        apply = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if apply {
            self.apply_column_attr(draft);
        } else if open && !cancelled {
            self.column_attr_dialog = Some(draft);
        }
    }

    pub(super) fn open_foreign_key_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.foreign_key_dialog = Some(ForeignKeyDraft {
            connection_id,
            table,
            name: String::new(),
            columns: String::new(),
            referenced_table: String::new(),
            referenced_columns: String::new(),
            on_delete: "NO ACTION".into(),
            on_update: "NO ACTION".into(),
            original_name: None,
            error: None,
        });
    }

    pub(super) fn open_foreign_key_edit_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        foreign_key: dbcraft_schema::ForeignKeyMeta,
    ) {
        self.foreign_key_dialog = Some(ForeignKeyDraft {
            connection_id,
            table,
            name: foreign_key.name.clone(),
            columns: foreign_key.columns.join(", "),
            referenced_table: foreign_key.referenced_table.clone(),
            referenced_columns: foreign_key.referenced_columns.join(", "),
            on_delete: foreign_key.on_delete.replace('_', " "),
            on_update: foreign_key.on_update.replace('_', " "),
            original_name: Some(foreign_key.name),
            error: None,
        });
    }

    pub(super) fn add_foreign_key(&mut self, mut draft: ForeignKeyDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let columns = parse_index_columns(&draft.columns);
        let referenced_columns = parse_index_columns(&draft.referenced_columns);
        let sql = match add_foreign_key_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &ForeignKeySpec {
                name: draft.name.trim(),
                columns: &columns,
                referenced_table: draft.referenced_table.trim(),
                referenced_columns: &referenced_columns,
                on_delete: &draft.on_delete,
                on_update: &draft.on_update,
            },
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.foreign_key_dialog = Some(draft);
                return;
            }
        };
        let mut statements = Vec::new();
        if let Some(original) = &draft.original_name {
            match drop_foreign_key_sql(
                profile.kind,
                draft.table.database.as_deref(),
                draft.table.schema.as_deref(),
                &draft.table.name,
                original,
            ) {
                Ok(drop) => statements.push(drop),
                Err(error) => {
                    draft.error = Some(error);
                    self.foreign_key_dialog = Some(draft);
                    return;
                }
            }
        }
        statements.push(sql);
        let mut result = Ok(());
        for statement in &statements {
            if let Err(error) = self.run_admin_sql(draft.connection_id, statement) {
                result = Err(error);
                break;
            }
        }
        match result {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                let name = draft.name.trim();
                self.status = match &draft.original_name {
                    Some(original) if !original.eq_ignore_ascii_case(name) => format!(
                        "已将外键 {original} 重命名为 {name}（{}）",
                        draft.table.label()
                    ),
                    Some(_) => format!("已更新外键 {name}（{}）", draft.table.label()),
                    None => format!("已在 {} 创建外键 {name}", draft.table.label()),
                };
                self.foreign_key_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.foreign_key_dialog = Some(draft);
            }
        }
    }

    pub(super) fn execute_foreign_key_drop(&mut self, pending: PendingForeignKeyDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = match drop_foreign_key_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.table.name,
            &pending.name,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                self.status = format!("删除外键失败：{error}");
                return;
            }
        };
        match self.run_admin_sql(pending.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(pending.connection_id);
                self.status = format!(
                    "已删除外键 {}（{}）",
                    pending.name,
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除外键失败：{error}");
            }
        }
    }

    pub(super) fn execute_trigger_drop(&mut self, pending: PendingTriggerDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = drop_trigger_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.name,
        );
        match self.run_admin_sql(pending.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(pending.connection_id);
                self.status = format!(
                    "已删除触发器 {}（{}）",
                    pending.name,
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除触发器失败：{error}");
            }
        }
    }

    pub(super) fn open_trigger_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.trigger_dialog = Some(TriggerDraft {
            connection_id,
            table,
            name: String::new(),
            timing: "AFTER".into(),
            event: "INSERT".into(),
            body: String::new(),
            error: None,
        });
    }

    pub(super) fn create_trigger(&mut self, mut draft: TriggerDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match create_trigger_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            &draft.timing,
            &draft.event,
            &draft.body,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.trigger_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已在 {} 创建触发器 {}",
                    draft.table.label(),
                    draft.name.trim()
                );
                self.trigger_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.trigger_dialog = Some(draft);
            }
        }
    }

    pub(super) fn open_check_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.check_dialog = Some(CheckDraft {
            connection_id,
            table,
            name: String::new(),
            expression: String::new(),
            error: None,
        });
    }

    pub(super) fn add_check(&mut self, mut draft: CheckDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match add_check_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            draft.expression.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.check_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已在 {} 创建 CHECK 约束 {}",
                    draft.table.label(),
                    draft.name.trim()
                );
                self.check_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.check_dialog = Some(draft);
            }
        }
    }

    pub(super) fn execute_check_drop(&mut self, pending: PendingCheckDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = match drop_check_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.table.name,
            &pending.name,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                self.status = format!("删除 CHECK 约束失败：{error}");
                return;
            }
        };
        match self.run_admin_sql(pending.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(pending.connection_id);
                self.status = format!(
                    "已删除 CHECK 约束 {}（{}）",
                    pending.name,
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除 CHECK 约束失败：{error}");
            }
        }
    }

    pub(super) fn open_view_dialog(&mut self, connection_id: u64, database: Option<String>) {
        let schema = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.current_schema.clone());
        self.view_dialog = Some(ViewDraft {
            connection_id,
            database,
            schema,
            name: String::new(),
            query: "SELECT *\nFROM ".into(),
            error: None,
        });
    }

    pub(super) fn open_view_edit_dialog(&mut self, connection_id: u64, table: TableRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let definition = match self.load_view_definition(&profile, &table) {
            Ok(definition) => definition,
            Err(error) => {
                self.status = format!("读取视图定义失败：{error}");
                return;
            }
        };
        let Some(definition) = view_select_body(&definition) else {
            self.status = "无法从视图定义中解析出 SELECT 语句".into();
            return;
        };
        self.view_edit_dialog = Some(ViewEditDraft {
            connection_id,
            table,
            definition,
            error: None,
        });
    }

    pub(super) fn load_view_definition(
        &self,
        profile: &ConnectionProfile,
        table: &TableRef,
    ) -> Result<String, String> {
        let definition = match profile.kind {
            ConnectionKind::Sqlite => {
                let session = SqliteSession::open(&profile.target)
                    .map_err(|error| error.to_string())?;
                let escaped = table.name.replace('\'', "''");
                session
                    .execute(
                        &format!(
                            "SELECT sql FROM sqlite_schema \
                             WHERE type = 'view' AND name = '{escaped}' LIMIT 1"
                        ),
                        10,
                    )
                    .map_err(|error| error.to_string())?
                    .rows
                    .first()
                    .and_then(|row| row.first())
                    .map(|value| value.display())
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&profile.id).cloned()
                else {
                    return Err("该 MySQL 连接缺少密码，请重新编辑连接".into());
                };
                let sql = format!(
                    "SHOW CREATE VIEW {}",
                    quote_qualified_table(
                        profile.kind,
                        table.database.as_deref(),
                        None,
                        &table.name
                    )
                );
                let result = MysqlSession::connect(config)
                    .and_then(|session| session.execute(&sql, 10))
                    .map_err(|error| error.to_string())?;
                result
                    .rows
                    .first()
                    .and_then(|row| row.get(1))
                    .map(|value| value.display())
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&profile.id).cloned()
                else {
                    return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                };
                if table.database.is_some() {
                    config.database = table.database.clone();
                }
                let object = quote_qualified_table(
                    profile.kind,
                    None,
                    table.schema.as_deref(),
                    &table.name,
                );
                let result = MssqlSession::connect(config)
                    .and_then(|session| {
                        session.execute_params(
                            "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                            &[DbValue::Text(object)],
                        )
                    })
                    .map_err(|error| error.to_string())?;
                result
                    .rows
                    .first()
                    .and_then(|row| row.first())
                    .map(|value| value.display())
            }
        };
        definition
            .filter(|definition| !definition.trim().is_empty())
            .ok_or_else(|| "没有读取到视图定义".to_string())
    }

    pub(super) fn update_view(&mut self, mut draft: ViewEditDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match update_view_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.definition,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.view_edit_dialog = Some(draft);
                return;
            }
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                let session = match SqliteSession::open(&profile.target) {
                    Ok(session) => session,
                    Err(error) => {
                        draft.error = Some(error.to_string());
                        self.view_edit_dialog = Some(draft);
                        return;
                    }
                };
                session
                    .with_connection(|connection| {
                        let transaction = connection.unchecked_transaction()?;
                        transaction.execute_batch(&sql)?;
                        transaction.commit()?;
                        Ok(())
                    })
                    .map_err(|error| error.to_string())
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.view_edit_dialog = Some(draft);
                    return;
                };
                MysqlSession::connect(config)
                    .and_then(|session| session.execute(&sql, 10))
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.view_edit_dialog = Some(draft);
                    return;
                };
                if draft.table.database.is_some() {
                    config.database = draft.table.database.clone();
                }
                MssqlSession::connect(config)
                    .and_then(|session| session.execute(&sql, 10))
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
        };
        match result {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!("已更新视图 {}", draft.table.label());
                self.view_edit_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.view_edit_dialog = Some(draft);
            }
        }
    }

    pub(super) fn create_view(&mut self, mut draft: ViewDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match create_view_sql(
            profile.kind,
            draft.database.as_deref(),
            draft.schema.as_deref(),
            draft.name.trim(),
            &draft.query,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.view_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!("已创建视图 {}", draft.name.trim());
                self.view_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.view_dialog = Some(draft);
            }
        }
    }

    pub(super) fn open_table_comment_dialog(&mut self, connection_id: u64, table: TableRef) {
        let comment = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .and_then(|table| table.comment.clone())
            .unwrap_or_default();
        self.table_comment_dialog = Some(TableCommentDraft {
            connection_id,
            table,
            comment,
            error: None,
        });
    }

    pub(super) fn apply_table_comment(&mut self, mut draft: TableCommentDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match table_comment_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.comment,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.table_comment_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!("已更新 {} 的注释", draft.table.label());
                self.table_comment_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.table_comment_dialog = Some(draft);
            }
        }
    }

    /// Runs one schema-changing statement on a fresh session for the profile.
    pub(super) fn run_admin_sql(&mut self, connection_id: u64, sql: &str) -> Result<(), String> {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return Err("连接不存在".into());
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .and_then(|session| session.execute(sql, 10)),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    return Err("该 MySQL 连接缺少密码，请重新编辑连接".into());
                };
                MysqlSession::connect(config).and_then(|session| session.execute(sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                };
                MssqlSession::connect(config).and_then(|session| session.execute(sql, 10))
            }
        };
        result.map(|_| ()).map_err(|error| error.to_string())
    }

    pub(super) fn save_insert(&mut self, draft: InsertDraft) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == draft.tab_id) else {
            return;
        };
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        let kind = self.tabs[index].kind;
        let table = quote_qualified_table(
            kind,
            draft.database.as_deref(),
            draft.schema.as_deref(),
            &draft.table,
        );

        let fields = draft
            .fields
            .iter()
            .filter(|field| {
                !(kind != ConnectionKind::Sqlite
                    && field.value.trim().is_empty()
                    && field.default_value.is_some())
            })
            .collect::<Vec<_>>();
        let result = if fields.is_empty() {
            let sql = match kind {
                ConnectionKind::Mysql => format!("INSERT INTO {table} () VALUES ()"),
                _ => format!("INSERT INTO {table} DEFAULT VALUES"),
            };
            session.execute(&sql, 1)
        } else {
            let columns = fields
                .iter()
                .map(|field| quote_identifier_for(kind, &field.name))
                .collect::<Vec<_>>()
                .join(", ");
            let placeholders = vec!["?"; fields.len()].join(", ");
            let sql = format!("INSERT INTO {table} ({columns}) VALUES ({placeholders})");
            let params = fields
                .iter()
                .map(|field| insert_value(&field.value, &field.data_type, field.not_null))
                .collect::<Vec<_>>();
            session.execute_params(&sql, &params)
        };

        match result {
            Ok(result) => {
                let affected = result.affected_rows.unwrap_or(0);
                self.status = format!("已插入 {affected} 行");
                self.tabs[index].error = None;
                self.run_table_query(index);
            }
            Err(error) => {
                self.tabs[index].error = Some(format!("插入失败：{error}"));
            }
        }
    }

    pub(super) fn request_delete(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let Some(table) = &tab.table else {
            return;
        };
        let selected = tab.selected_result;
        let Some(grid) = tab.results.get_mut(selected) else {
            return;
        };
        let keys = grid.selected_primary_keys();
        if keys.is_empty() {
            return;
        }
        self.pending_delete = Some(PendingDelete {
            tab_id: tab.id,
            database: table.database.clone(),
            schema: table.schema.clone(),
            table: table.table.clone(),
            keys,
        });
    }

    pub(super) fn execute_delete(&mut self, pending: PendingDelete) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == pending.tab_id) else {
            return;
        };
        let kind = self.tabs[index].kind;
        let statements: Vec<ParamStatement> = pending
            .keys
            .iter()
            .map(|keys| {
                let clauses = keys
                    .iter()
                    .map(|(column, _)| format!("{} = ?", quote_identifier_for(kind, column)))
                    .collect::<Vec<_>>()
                    .join(" AND ");
                let sql = format!(
                    "DELETE FROM {} WHERE {clauses}",
                    quote_qualified_table(
                        kind,
                        pending.database.as_deref(),
                        pending.schema.as_deref(),
                        &pending.table
                    )
                );
                let params = keys
                    .iter()
                    .map(|(_, value)| value.clone())
                    .collect::<Vec<_>>();
                ParamStatement::expect_one(sql, params)
            })
            .collect();
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };

        match session.execute_params_batch(&statements) {
            Ok(deleted) => {
                self.status = format!("已删除 {deleted} 行（单事务）");
                self.tabs[index].error = None;
                self.run_table_query(index);
            }
            Err(DbError::Conflict(_)) => {
                self.tabs[index].error =
                    Some("部分行已不存在（可能已被其他会话删除），本次删除已回滚".into());
            }
            Err(error) => {
                self.tabs[index].error = Some(format!("删除失败（已回滚）：{error}"));
            }
        }
    }

    pub(super) fn execute_drop(&mut self, pending: PendingDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let kind = if pending.is_view { "VIEW" } else { "TABLE" };
        let sql = format!(
            "DROP {kind} IF EXISTS {}",
            quote_table_ref(profile.kind, &pending.table)
        );
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                SqliteSession::open(&profile.target).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
        };
        match result {
            Ok(_) => {
                self.refresh_metadata(pending.connection_id);
                self.close_tabs_for_object(pending.connection_id, &pending.table);
                self.status = format!(
                    "已删除{} {}",
                    if pending.is_view { "视图" } else { "表" },
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除失败：{error}");
            }
        }
    }

    pub(super) fn execute_truncate(&mut self, pending: PendingTruncate) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = truncate_table_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.table.name,
        );
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                SqliteSession::open(&profile.target).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
        };
        match result {
            Ok(_) => {
                let reload = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| {
                        tab.connection_id == pending.connection_id
                            && tab.table.as_ref().is_some_and(|table| {
                                table.table.eq_ignore_ascii_case(&pending.table.name)
                                    && table.database.as_deref()
                                        == pending.table.database.as_deref()
                            })
                    })
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                for index in reload {
                    self.run_table_query(index);
                }
                self.status = format!("已清空表 {}", pending.table.label());
            }
            Err(error) => {
                self.status = format!("清空表失败：{error}");
            }
        }
    }
}
