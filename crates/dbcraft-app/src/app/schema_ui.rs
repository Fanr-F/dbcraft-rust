//! DDL, trigger and routine SQL windows and actions.

use super::*;

impl DbCraftApp {
    pub(super) fn show_ddl(&mut self, connection_id: u64, table: &TableRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let name = table.name.as_str();
        if profile.kind == ConnectionKind::Mssql {
            let Some(metadata) = self.metadata.get(&connection_id) else {
                self.status = "MSSQL 元数据尚未加载".into();
                return;
            };
            let is_view = metadata.views.iter().any(|view| {
                view.name.eq_ignore_ascii_case(name)
                    && view.database.as_deref() == table.database.as_deref()
                    && view.schema.as_deref() == table.schema.as_deref()
            });
            if is_view {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                if let Some(database) = table.database.as_ref() {
                    config.database = Some(database.clone());
                }
                let object = quote_table_ref(profile.kind, table);
                let ddl = match MssqlSession::connect(config) {
                    Ok(session) => session.execute_params(
                        "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                        &[DbValue::Text(object)],
                    ),
                    Err(error) => Err(error),
                };
                match ddl {
                    Ok(result) => {
                        let ddl = result
                            .rows
                            .first()
                            .and_then(|row| row.first())
                            .map(|value| value.display())
                            .unwrap_or_else(|| "(没有可用的 DDL)".to_string());
                        self.ddl_view = Some(DdlView {
                            title: table.label(),
                            source: "结构来自 OBJECT_DEFINITION".into(),
                            sql: ddl,
                        });
                    }
                    Err(error) => self.status = format!("读取 DDL 失败：{error}"),
                }
            } else if let Some(table_meta) =
                metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name)
            {
                let mut trigger_ddls = Vec::new();
                if !table_meta.triggers.is_empty()
                    && let Some(ServerConfig::Mssql(mut config)) =
                        self.server_configs.get(&connection_id).cloned()
                {
                    if let Some(database) = table.database.as_ref() {
                        config.database = Some(database.clone());
                    }
                    if let Ok(session) = MssqlSession::connect(config) {
                        for trigger in &table_meta.triggers {
                            let object = quote_qualified_table(
                                profile.kind,
                                None,
                                table_meta.schema.as_deref(),
                                &trigger.name,
                            );
                            if let Ok(result) = session.execute_params(
                                "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                                &[DbValue::Text(object)],
                            ) && let Some(ddl) = result
                                .rows
                                .first()
                                .and_then(|row| row.first())
                                .map(DbValue::display)
                                .filter(|ddl| !ddl.trim().is_empty())
                            {
                                trigger_ddls.push(ddl);
                            }
                        }
                    }
                }
                self.ddl_view = Some(DdlView {
                    title: table.label(),
                    source: "结构来自 INFORMATION_SCHEMA / sys 元数据".into(),
                    sql: mssql_table_view_ddl(table_meta, &trigger_ddls),
                });
            } else {
                self.status = "没有找到表的列信息".into();
            }
            return;
        }
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                let Ok(session) = SqliteSession::open(&profile.target) else {
                    self.status = "无法打开数据库读取 DDL".into();
                    return;
                };
                let escaped = name.replace('\'', "''");
                let sql = format!(
                    "SELECT sql FROM sqlite_schema WHERE name = '{escaped}' \
                     ORDER BY CASE type WHEN 'table' THEN 0 WHEN 'view' THEN 1 ELSE 2 END LIMIT 1"
                );
                session.execute(&sql, 10)
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                let is_view = self.metadata.get(&connection_id).is_some_and(|metadata| {
                    metadata.views.iter().any(|view| {
                        view.name.eq_ignore_ascii_case(name)
                            && view.database.as_deref() == table.database.as_deref()
                            && view.schema.as_deref() == table.schema.as_deref()
                    })
                });
                let kind = if is_view { "VIEW" } else { "TABLE" };
                let sql = format!(
                    "SHOW CREATE {kind} {}",
                    quote_qualified_table(
                        profile.kind,
                        table.database.as_deref(),
                        None,
                        &table.name
                    )
                );
                match MysqlSession::connect(config) {
                    Ok(session) => session.execute(&sql, 10),
                    Err(error) => Err(error),
                }
            }
            ConnectionKind::Mssql => {
                self.status = "MSSQL 对象 SQL 尚未接入".into();
                return;
            }
        };
        match result {
            Ok(result) => {
                let index = if profile.kind == ConnectionKind::Mysql {
                    1
                } else {
                    0
                };
                let ddl = result
                    .rows
                    .first()
                    .and_then(|row| row.get(index))
                    .map(|value| value.display())
                    .unwrap_or_else(|| "(没有可用的 DDL)".to_string());
                let source = match profile.kind {
                    ConnectionKind::Sqlite => "结构来自 sqlite_schema",
                    ConnectionKind::Mysql => "结构来自 SHOW CREATE",
                    ConnectionKind::Mssql => "结构来自 MSSQL",
                };
                self.ddl_view = Some(DdlView {
                    title: table.label(),
                    source: source.into(),
                    sql: ddl,
                });
            }
            Err(error) => self.status = format!("读取 DDL 失败：{error}"),
        }
    }

    pub(super) fn show_trigger_sql(&mut self, connection_id: u64, table: &TableRef, trigger: &str) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                let Ok(session) = SqliteSession::open(&profile.target) else {
                    self.status = "无法打开数据库读取触发器".into();
                    return;
                };
                let escaped = trigger.replace('\'', "''");
                session.execute(
                    &format!(
                        "SELECT sql FROM sqlite_schema \
                         WHERE type = 'trigger' AND name = '{escaped}' LIMIT 1"
                    ),
                    10,
                )
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                let sql = format!(
                    "SHOW CREATE TRIGGER {}",
                    quote_qualified_table(
                        profile.kind,
                        table.database.as_deref(),
                        None,
                        trigger
                    )
                );
                match MysqlSession::connect(config) {
                    Ok(session) => session.execute(&sql, 10),
                    Err(error) => Err(error),
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                if let Some(database) = table.database.as_ref() {
                    config.database = Some(database.clone());
                }
                let object = quote_qualified_table(
                    profile.kind,
                    None,
                    table.schema.as_deref(),
                    trigger,
                );
                match MssqlSession::connect(config) {
                    Ok(session) => session.execute_params(
                        "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                        &[DbValue::Text(object)],
                    ),
                    Err(error) => Err(error),
                }
            }
        };
        match result {
            Ok(result) => {
                let index = if profile.kind == ConnectionKind::Mysql { 2 } else { 0 };
                let sql = result
                    .rows
                    .first()
                    .and_then(|row| row.get(index))
                    .map(|value| value.display())
                    .filter(|sql| !sql.trim().is_empty())
                    .unwrap_or_else(|| "(没有可用的触发器定义)".to_string());
                let source = match profile.kind {
                    ConnectionKind::Sqlite => "定义来自 sqlite_schema",
                    ConnectionKind::Mysql => "定义来自 SHOW CREATE TRIGGER",
                    ConnectionKind::Mssql => "定义来自 OBJECT_DEFINITION",
                };
                self.ddl_view = Some(DdlView {
                    title: format!("触发器 {} · {}", table.label(), trigger),
                    source: source.into(),
                    sql,
                });
            }
            Err(error) => self.status = format!("读取触发器失败：{error}"),
        }
    }

    pub(super) fn allow_definition_open(&mut self, key: String) -> bool {
        let now = Instant::now();
        if self
            .last_definition_open
            .as_ref()
            .is_some_and(|(last, at)| *last == key && now.duration_since(*at) < Duration::from_millis(400))
        {
            return false;
        }
        self.last_definition_open = Some((key, now));
        true
    }

    /// Opens a DDL result captured in `ddl_view` as a new query tab instead of
    /// a modal, matching the reference app's "定义 · 对象" tab.
    pub(super) fn open_ddl_tab(&mut self, connection_id: u64, title: String) {
        let Some(view) = self.ddl_view.take() else {
            return;
        };
        let Some(index) = self.create_tab(connection_id) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.editor.load(&view.sql);
            tab.title = title.clone();
            tab.summary = view.source;
            tab.results.clear();
            tab.selected_result = 0;
            tab.error = None;
            tab.current_sql.clear();
            tab.statement_total = 0;
            tab.table = None;
        }
        self.status = format!("已打开 {title}");
    }

    pub(super) fn show_routine_sql(&mut self, connection_id: u64, routine: &RoutineRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                self.status = "SQLite 不支持存储过程或函数".into();
                return;
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                let sql = format!(
                    "SHOW CREATE {} {}",
                    routine.kind.sql_keyword(),
                    quote_qualified_table(
                        profile.kind,
                        routine.database.as_deref(),
                        None,
                        &routine.name
                    )
                );
                match MysqlSession::connect(config) {
                    Ok(session) => session.execute(&sql, 10),
                    Err(error) => Err(error),
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                if let Some(database) = routine.database.as_ref() {
                    config.database = Some(database.clone());
                }
                let object = quote_qualified_table(
                    profile.kind,
                    None,
                    routine.schema.as_deref(),
                    &routine.name,
                );
                match MssqlSession::connect(config) {
                    Ok(session) => session.execute_params(
                        "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                        &[DbValue::Text(object)],
                    ),
                    Err(error) => Err(error),
                }
            }
        };
        match result {
            Ok(result) => {
                let index = if profile.kind == ConnectionKind::Mysql { 2 } else { 0 };
                let sql = result
                    .rows
                    .first()
                    .and_then(|row| row.get(index))
                    .map(|value| value.display())
                    .filter(|sql| !sql.trim().is_empty())
                    .unwrap_or_else(|| {
                        format!("(没有可用的{}定义)", routine.kind.label())
                    });
                let source = match profile.kind {
                    ConnectionKind::Mysql => match routine.kind {
                        RoutineKind::Procedure => "定义来自 SHOW CREATE PROCEDURE",
                        RoutineKind::Function => "定义来自 SHOW CREATE FUNCTION",
                    },
                    ConnectionKind::Mssql => "定义来自 OBJECT_DEFINITION",
                    ConnectionKind::Sqlite => "SQLite 不支持例程",
                };
                self.ddl_view = Some(DdlView {
                    title: format!("{} {}", routine.kind.label(), routine.label()),
                    source: source.into(),
                    sql,
                });
            }
            Err(error) => {
                self.status = format!("读取{}失败：{error}", routine.kind.label());
            }
        }
    }

    pub(super) fn open_routine_call(&mut self, connection_id: u64, routine: &RoutineRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let sql = match routine_call_sql(profile.kind, routine) {
            Ok(sql) => sql,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let Some(index) = self.create_tab(connection_id) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.editor.load(&sql);
            tab.summary = "例程调用模板".into();
        }
        self.status = format!("已生成{} {} 的调用 SQL", routine.kind.label(), routine.label());
    }

    pub(super) fn execute_routine_drop(&mut self, connection_id: u64, routine: RoutineRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let sql = match drop_routine_sql(profile.kind, &routine) {
            Ok(sql) => sql,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        match self.run_admin_sql(connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(connection_id);
                self.status = format!("已删除{} {}", routine.kind.label(), routine.label());
            }
            Err(error) => {
                self.status = format!("删除{}失败：{error}", routine.kind.label());
            }
        }
    }

    pub(super) fn open_rename_routine_dialog(&mut self, connection_id: u64, routine: RoutineRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        if profile.kind == ConnectionKind::Sqlite {
            self.status = "SQLite 不支持存储过程或函数".into();
            return;
        }
        let definition = if profile.kind == ConnectionKind::Mysql {
            let Some(ServerConfig::Mysql(config)) =
                self.server_configs.get(&connection_id).cloned()
            else {
                self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                return;
            };
            let sql = format!(
                "SHOW CREATE {} {}",
                routine.kind.sql_keyword(),
                quote_qualified_table(
                    profile.kind,
                    routine.database.as_deref(),
                    None,
                    &routine.name
                )
            );
            let result = MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10));
            match result {
                Ok(result) => result
                    .rows
                    .first()
                    .and_then(|row| row.get(2))
                    .map(|value| value.display())
                    .filter(|sql| !sql.trim().is_empty()),
                Err(error) => {
                    self.status = format!("读取{}定义失败：{error}", routine.kind.label());
                    return;
                }
            }
        } else {
            None
        };
        if profile.kind == ConnectionKind::Mysql && definition.is_none() {
            self.status = format!("没有可用的{}定义", routine.kind.label());
            return;
        }
        self.rename_routine_dialog = Some(RenameRoutineDraft {
            connection_id,
            new_name: routine.name.clone(),
            routine,
            definition,
            error: None,
        });
    }

    pub(super) fn rename_routine(&mut self, mut draft: RenameRoutineDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let new_name = draft.new_name.trim().to_string();
        let preview = match rename_routine_sql(
            profile.kind,
            &draft.routine,
            &new_name,
            draft.definition.as_deref(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.rename_routine_dialog = Some(draft);
                return;
            }
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => unreachable!(),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.rename_routine_dialog = Some(draft);
                    return;
                };
                let Some(definition) = draft.definition.as_deref() else {
                    draft.error = Some("缺少例程定义，无法重命名".into());
                    self.rename_routine_dialog = Some(draft);
                    return;
                };
                let renamed = rename_mysql_routine_definition(
                    definition,
                    draft.routine.kind,
                    &new_name,
                );
                let drop = drop_routine_sql(profile.kind, &draft.routine);
                match (renamed, drop) {
                    (Ok(renamed), Ok(drop)) => MysqlSession::connect(config).and_then(|session| {
                        session.execute(&renamed, 10)?;
                        session.execute(&drop, 10)
                    }),
                    (Err(error), _) | (_, Err(error)) => Err(dbcraft_core::DbError::Other(error)),
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.rename_routine_dialog = Some(draft);
                    return;
                };
                if draft.routine.database.is_some() {
                    config.database = draft.routine.database.clone();
                }
                MssqlSession::connect(config).and_then(|session| session.execute(&preview, 10))
            }
        };
        match result {
            Ok(_) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已将{} {} 重命名为 {}",
                    draft.routine.kind.label(),
                    draft.routine.label(),
                    new_name
                );
                self.rename_routine_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error.to_string());
                self.rename_routine_dialog = Some(draft);
            }
        }
    }

    pub(super) fn show_rename_routine_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rename_routine_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut rename = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = rename_routine_sql(
            kind,
            &draft.routine,
            draft.new_name.trim(),
            draft.definition.as_deref(),
        )
        .ok();
        let title = format!("重命名{}", draft.routine.kind.label());
        let label = draft.routine.kind.label();
        reference_window(title)
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!(
                    "{} {}",
                    label,
                    draft.routine.label()
                ));
                ui.horizontal(|ui| {
                    ui.label("新名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.new_name)
                            .desired_width(300.0)
                            .hint_text("new_routine_name"),
                    );
                });
                if kind == ConnectionKind::Mysql {
                    ui.weak("MySQL 没有重命名语句，将按原定义以新名称重建后再删除旧例程");
                }
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    egui::ScrollArea::vertical()
                        .max_height(140.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(sql).monospace())
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("重命名").clicked() {
                        rename = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });
        if rename {
            self.rename_routine(draft);
        } else if open && !cancelled {
            self.rename_routine_dialog = Some(draft);
        }
    }

    pub(super) fn show_routine_drop_modal(&mut self, ctx: &egui::Context) {
        let Some((connection_id, routine)) = self.pending_routine_drop.take() else {
            return;
        };
        let title = format!("删除{}", routine.kind.label());
        let subtitle = format!("对象：{}", routine.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-routine",
            &title,
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将删除{}「{}」。",
                    routine.kind.label(),
                    routine.label()
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );
        match decision {
            Some(true) => self.execute_routine_drop(connection_id, routine),
            Some(false) => {}
            None => self.pending_routine_drop = Some((connection_id, routine)),
        }
    }

    pub(super) fn connect_mssql_admin(&self, connection_id: u64) -> Result<MssqlSession, String> {
        let Some(ServerConfig::Mssql(config)) = self.server_configs.get(&connection_id).cloned()
        else {
            return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into());
        };
        MssqlSession::connect(config).map_err(|error| error.to_string())
    }

    pub(super) fn run_agent_action(
        &self,
        connection_id: u64,
        action: AgentAction,
        job: &str,
    ) -> Result<(), String> {
        let session = self.connect_mssql_admin(connection_id)?;
        session
            .execute(&mssql_agent_action_sql(action, job), 10)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    pub(super) fn show_ddl_window(&mut self, ctx: &egui::Context) {
        let Some(view) = self.ddl_view.take() else {
            return;
        };
        let mut open = true;
        let sql = view.sql.clone();
        let source = view.source.clone();
        reference_window(format!("SQL · {}", view.title))
            .open(&mut open)
            .default_size([760.0, 520.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("复制 SQL").clicked() {
                        ui.ctx().copy_text(sql.clone());
                    }
                    ui.weak(&source);
                });
                ui.separator();
                egui::ScrollArea::both().show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(&sql).monospace()).selectable(true),
                    );
                });
            });
        if open {
            self.ddl_view = Some(view);
        }
    }
}
