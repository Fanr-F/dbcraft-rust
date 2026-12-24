//! Connection profiles, saved passwords, connection dialogs and server config helpers.

use super::*;

impl DbCraftApp {
    pub(super) fn load_saved_passwords(&mut self) {
        for profile in self.connections.list().to_vec() {
            if profile.kind == ConnectionKind::Sqlite
                || self.server_configs.contains_key(&profile.id)
            {
                continue;
            }
            let Some(token) = profile.encrypted_password.as_deref() else {
                continue;
            };
            let Ok(password) = crate::platform::secrets::unprotect(token) else {
                continue;
            };
            let Some(config) = server_config_from_profile(&profile, password) else {
                continue;
            };
            self.server_configs.insert(profile.id, config);
        }
    }

    pub(super) fn open_mysql_dialog(&mut self) {
        self.open_server_dialog(ConnectionKind::Mysql);
    }

    pub(super) fn open_mssql_dialog(&mut self) {
        self.open_server_dialog(ConnectionKind::Mssql);
    }

    pub(super) fn open_server_dialog(&mut self, kind: ConnectionKind) {
        self.new_connection_draft = Some(ConnectionDraft::for_kind(kind));
        self.show_new_connection_dialog = true;
        self.server_dialog = None;
    }

    pub(super) fn connect_server_draft(&mut self, mut draft: ServerDraft) {
        let editing = draft.connection_id.is_some();
        let name = draft.name.trim().to_string();
        let host = draft.host.trim().to_string();
        let user = draft.user.trim().to_string();
        let instance = {
            let value = draft.instance.trim();
            if draft.kind == ConnectionKind::Mssql && !value.is_empty() {
                Some(value.to_string())
            } else {
                None
            }
        };
        let port: u16 = match draft.port.trim().parse() {
            Ok(port) if port > 0 => port,
            _ => {
                draft.error = Some("端口必须是 1-65535 的数字".into());
                self.server_dialog = Some(draft);
                return;
            }
        };
        if name.is_empty() || host.is_empty() || user.is_empty() {
            draft.error = Some("名称、主机和用户不能为空".into());
            self.server_dialog = Some(draft);
            return;
        }
        let database = {
            let value = draft.database.trim();
            if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            }
        };
        let server_name = {
            let value = draft.server_name.trim();
            (!value.is_empty()).then(|| value.to_string())
        };
        let group = {
            let value = draft.group.trim();
            if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            }
        };
        let config = match draft.kind {
            ConnectionKind::Mysql => ServerConfig::Mysql(MysqlConfig {
                host: host.clone(),
                port,
                user: user.clone(),
                password: draft.password.clone(),
                database: database.clone(),
                tls: draft.tls,
            }),
            ConnectionKind::Mssql => ServerConfig::Mssql(MssqlConfig {
                host: host.clone(),
                port,
                user: user.clone(),
                password: draft.password.clone(),
                database: database.clone(),
                instance: instance.clone(),
            }),
            ConnectionKind::Sqlite => return,
        };

        let attempted = match &config {
            ServerConfig::Mysql(config) => MysqlSession::connect(config.clone()).map(|_| ()),
            ServerConfig::Mssql(config) => MssqlSession::connect(config.clone()).map(|_| ()),
        };
        match attempted {
            Ok(()) => {
                let mut display_name = name.clone();
                let id = if let Some(id) = draft.connection_id {
                    if let Some(profile) = self.connections.get_mut(id) {
                        profile.name = name.clone();
                        profile.target = format!("{host}:{port}");
                        profile.instance = instance.clone();
                        profile.user = Some(user.clone());
                        profile.database = database.clone();
                        profile.tls = draft.kind == ConnectionKind::Mysql && draft.tls;
                        profile.group = group.clone();
                        profile.environment = Some(draft.environment.clone());
                        profile.production = draft.environment == "prod";
                        profile.read_only = draft.read_only;
                        profile.server_name = server_name.clone();
                    }
                    for tab in &mut self.tabs {
                        if tab.connection_id == id {
                            tab.connection_name = name.clone();
                        }
                    }
                    id
                } else {
                    let name = unique_connection_name(self.connections.list(), &name);
                    display_name = name.clone();
                    let id =
                        self.connections
                            .add(name.clone(), draft.kind, format!("{host}:{port}"));
                    if let Some(profile) = self.connections.get_mut(id) {
                        profile.instance = instance.clone();
                        profile.user = Some(user.clone());
                        profile.database = database.clone();
                        profile.tls = draft.kind == ConnectionKind::Mysql && draft.tls;
                        profile.group = group.clone();
                        profile.environment = Some(draft.environment.clone());
                        profile.production = draft.environment == "prod";
                        profile.read_only = draft.read_only;
                        profile.server_name = server_name.clone();
                    }
                    id
                };
                let encrypted_password = if draft.save_password {
                    crate::platform::secrets::protect(&draft.password).ok()
                } else {
                    None
                };
                if let Some(profile) = self.connections.get_mut(id) {
                    profile.encrypted_password = encrypted_password;
                }
                self.server_configs.insert(id, config);
                self.metadata.remove(&id);
                self.tree_states.remove(&id);
                if self.browse_connection_id == Some(id) {
                    self.browse_connection_id = None;
                }
                self.save_connections();
                self.server_dialog = None;
                if editing {
                    self.status = format!(
                        "连接「{display_name}」已更新；已打开的标签保持原会话，左侧树已关闭。"
                    );
                } else {
                    self.status = format!(
                        "连接「{display_name}」已保存；双击连接打开对象树，右击选择「查询」创建标签。"
                    );
                }
            }
            Err(error) => {
                draft.error = Some(format!("连接失败：{error}"));
                self.server_dialog = Some(draft);
            }
        }
    }
    pub(super) fn remove_connection(&mut self, id: u64) {
        let Some(profile) = self.connections.remove(id) else {
            return;
        };
        let tab_count = self
            .tabs
            .iter()
            .filter(|tab| tab.connection_id == id)
            .count();
        self.metadata.remove(&id);
        self.server_configs.remove(&id);
        self.tree_states.remove(&id);
        self.tree_jobs.retain(|job| job.connection_id != id);
        if self.browse_connection_id == Some(id) {
            self.browse_connection_id = None;
        }
        if self.pending_connection_collapse.is_some_and(|(pending, _)| pending == id) {
            self.pending_connection_collapse = None;
        }
        self.save_connections();
        if tab_count > 0 {
            self.status = format!(
                "连接「{}」已删除；{tab_count} 个标签保留原会话，关闭后不可重连。",
                profile.name
            );
        } else {
            self.status = format!("连接「{}」已删除", profile.name);
        }
    }
    pub(super) fn move_to_group(&mut self, connection_id: u64, group: Option<String>) {
        let group = group.filter(|group| !group.is_empty());
        let Some(profile) = self.connections.get_mut(connection_id) else {
            return;
        };
        if profile.group == group {
            return;
        }
        profile.group = group.clone();
        self.save_connections();
        self.status = match group {
            Some(name) => format!("已移动到分组 {name}"),
            None => "已移出分组".into(),
        };
    }

    pub(super) fn export_connections_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name("dbcraft-connections.json")
            .add_filter("JSON", &["json"])
            .set_title("导出连接配置")
            .save_file()
        else {
            return;
        };
        let json = match self.connections.export_json() {
            Ok(json) => json,
            Err(error) => {
                self.status = format!("导出连接失败：{error}");
                return;
            }
        };
        match std::fs::write(&path, json) {
            Ok(()) => self.status = format!("已导出连接配置 {}", path.display()),
            Err(error) => self.status = format!("导出连接失败：{error}"),
        }
    }

    pub(super) fn import_connections_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .set_title("导入连接配置")
            .pick_file()
        else {
            return;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                self.status = format!("读取连接配置失败：{error}");
                return;
            }
        };
        match self.connections.import_json(&text) {
            Ok(summary) => {
                self.save_connections();
                self.load_all_metadata();
                self.status = format!(
                    "已导入 {} 个连接，跳过 {} 个重复连接",
                    summary.added, summary.skipped
                );
            }
            Err(error) => self.status = format!("导入连接配置失败：{error}"),
        }
    }
    pub(super) fn validate_connection_draft(&mut self, draft: &mut ConnectionDraft) -> bool {
        draft.error = None;
        if draft.name.trim().is_empty() {
            draft.error = Some("请填写连接名称".into());
            return false;
        }
        if draft.kind == ConnectionKind::Sqlite {
            if draft.file_path.trim().is_empty() {
                draft.error = Some("请选择 SQLite 数据库文件".into());
                return false;
            }
            return true;
        }
        if draft.host.trim().is_empty() {
            draft.error = Some("请填写主机地址".into());
            return false;
        }
        let instance = draft.instance.trim();
        let has_instance = draft.kind == ConnectionKind::Mssql && !instance.is_empty();
        if !has_instance {
            match draft.port.trim().parse::<u16>() {
                Ok(port) if port > 0 => {}
                _ => {
                    draft.error = Some("端口必须是 1-65535 的整数".into());
                    return false;
                }
            }
        }
        if draft.user.trim().is_empty() {
            draft.error = Some("请填写用户名".into());
            return false;
        }
        true
    }

    pub(super) fn connection_draft_config(&self, draft: &ConnectionDraft) -> Result<ServerConfig, String> {
        let host = draft.host.trim().to_string();
        let user = draft.user.trim().to_string();
        let port = draft
            .port
            .trim()
            .parse::<u16>()
            .map_err(|_| "端口必须是 1-65535 的整数".to_string())?;
        if port == 0 {
            return Err("端口必须是 1-65535 的整数".into());
        }
        let database = {
            let value = draft.database.trim();
            (!value.is_empty()).then(|| value.to_string())
        };
        let instance = {
            let value = draft.instance.trim();
            (draft.kind == ConnectionKind::Mssql && !value.is_empty())
                .then(|| value.to_string())
        };
        match draft.kind {
            ConnectionKind::Mysql => Ok(ServerConfig::Mysql(MysqlConfig {
                host,
                port,
                user,
                password: draft.password.clone(),
                database,
                tls: draft.tls,
            })),
            ConnectionKind::Mssql => Ok(ServerConfig::Mssql(MssqlConfig {
                host,
                port,
                user,
                password: draft.password.clone(),
                database,
                instance,
            })),
            ConnectionKind::Sqlite => Err("SQLite 连接不需要服务器配置".into()),
        }
    }

    pub(super) fn test_connection_draft(&mut self, draft: &mut ConnectionDraft) {
        draft.error = None;
        draft.test_result = None;
        if draft.kind == ConnectionKind::Sqlite {
            if draft.file_path.trim().is_empty() {
                draft.error = Some("请选择 SQLite 数据库文件".into());
                return;
            }
            let started = Instant::now();
            let result = SqliteSession::open(Path::new(draft.file_path.trim()));
            draft.test_result = Some((
                result.is_ok(),
                match result {
                    Ok(_) => format!("SQLite 连接成功 · {} ms", started.elapsed().as_millis()),
                    Err(error) => format!("SQLite 连接失败：{error}"),
                },
            ));
            return;
        }
        if draft.name.trim().is_empty() {
            draft.error = Some("请填写连接名称".into());
            return;
        }
        if draft.host.trim().is_empty() {
            draft.error = Some("请填写主机地址".into());
            return;
        }
        if draft.user.trim().is_empty() {
            draft.error = Some("请填写用户名".into());
            return;
        }
        let config = match self.connection_draft_config(draft) {
            Ok(config) => config,
            Err(error) => {
                draft.error = Some(error);
                return;
            }
        };
        let started = Instant::now();
        let result = match config {
            ServerConfig::Mysql(config) => MysqlSession::connect(config).map(|_| ()),
            ServerConfig::Mssql(config) => MssqlSession::connect(config).map(|_| ()),
        };
        draft.test_result = Some((
            result.is_ok(),
            match result {
                Ok(()) => format!("连接成功 · {} ms", started.elapsed().as_millis()),
                Err(error) => format!("连接失败：{error}"),
            },
        ));
    }

    pub(super) fn apply_new_connection(&mut self, mut draft: ConnectionDraft) -> bool {
        if !self.validate_connection_draft(&mut draft) {
            self.new_connection_draft = Some(draft);
            return false;
        }
        if draft.kind == ConnectionKind::Sqlite {
            let raw_path = PathBuf::from(draft.file_path.trim());
            let path = std::fs::canonicalize(&raw_path).unwrap_or(raw_path);
            let target = path.to_string_lossy().to_string();
            let name = draft.name.trim().to_string();
            let group = {
                let value = draft.group.trim();
                (!value.is_empty()).then(|| value.to_string())
            };
            if let Some(existing_id) = draft.connection_id {
                if let Some(profile) = self.connections.get_mut(existing_id) {
                    profile.name = name.clone();
                    profile.group = group;
                    profile.target = target.clone();
                    profile.environment = Some(draft.environment.clone());
                    profile.production = draft.environment == "prod";
                    profile.read_only = draft.read_only;
                    profile.server_name = Some(draft.server_name.trim().to_string()).filter(|value| !value.is_empty());
                }
                self.metadata.insert(existing_id, Metadata::load(&target));
                self.tree_states.remove(&existing_id);
                self.save_connections();
                self.status = format!(
                    "连接「{name}」已更新；已打开的标签保持原会话，左侧树已关闭。"
                );
                self.new_connection_draft = None;
                self.show_new_connection_dialog = false;
                return true;
            }
            if !draft.allow_duplicate_target
                && let Some(existing_id) = self
                    .connections
                    .list()
                    .iter()
                    .find(|profile| {
                        profile.kind == ConnectionKind::Sqlite
                            && profile.target.eq_ignore_ascii_case(&target)
                    })
                    .map(|profile| profile.id)
            {
                if let Some(profile) = self.connections.get_mut(existing_id) {
                    profile.name = name.clone();
                    profile.group = group;
                    profile.environment = Some(draft.environment.clone());
                    profile.production = draft.environment == "prod";
                    profile.read_only = draft.read_only;
                    profile.server_name = Some(draft.server_name.trim().to_string()).filter(|value| !value.is_empty());
                }
                self.metadata.insert(existing_id, Metadata::load(&target));
                self.tree_states.remove(&existing_id);
                self.save_connections();
                self.status = format!(
                    "连接「{name}」已保存；双击连接打开对象树，右击选择「查询」创建标签。"
                );
            } else {
                let display_name =
                    unique_connection_name(self.connections.list(), &name);
                let id = self
                    .connections
                    .add(display_name.clone(), ConnectionKind::Sqlite, &target);
                if let Some(profile) = self.connections.get_mut(id) {
                    profile.group = group;
                    profile.environment = Some(draft.environment.clone());
                    profile.production = draft.environment == "prod";
                    profile.read_only = draft.read_only;
                    profile.server_name = Some(draft.server_name.trim().to_string()).filter(|value| !value.is_empty());
                }
                self.metadata.insert(id, Metadata::load(&target));
                self.save_connections();
                self.status = format!(
                    "连接「{display_name}」已保存；双击连接打开对象树，右击选择「查询」创建标签。"
                );
            }
            self.new_connection_draft = None;
            self.show_new_connection_dialog = false;
            return true;
        }
        let group = draft.group.trim().to_string();
        let was_new = draft.connection_id.is_none();
        let mut server = draft.to_server();
        server.group = group.clone();
        if !was_new {
            let id = server.connection_id;
            if let Some(id) = id {
                // Existing server connections use the same connect path; keep
                // the draft on failure.
                self.connect_server_draft(server);
                if let Some(failed) = self.server_dialog.take() {
                    let _ = id;
                    self.new_connection_draft =
                        Some(ConnectionDraft::from_server(failed));
                    return false;
                }
                self.new_connection_draft = None;
                self.show_new_connection_dialog = false;
                return true;
            }
        }
        self.connect_server_draft(server);
        if let Some(failed) = self.server_dialog.take() {
            self.new_connection_draft = Some(ConnectionDraft::from_server(failed));
            false
        } else {
            self.new_connection_draft = None;
            self.show_new_connection_dialog = false;
            true
        }
    }

    pub(super) fn show_new_connection_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_new_connection_dialog {
            return;
        }
        if self.new_connection_draft.is_none() {
            self.new_connection_draft = Some(ConnectionDraft::for_kind(ConnectionKind::Sqlite));
        }
        let tokens = Tokens::of(ctx);
        let mut draft = self.new_connection_draft.take().unwrap_or_else(|| {
            ConnectionDraft::for_kind(ConnectionKind::Sqlite)
        });
        let mut close = false;
        let mut save = false;
        let mut test = false;
        let mut browse = false;
        let mut new_kind: Option<ConnectionKind> = None;

        let modal_response = egui::Modal::new(egui::Id::unique("new-connection-choice"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(780.0);
                if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                let title = if draft.connection_id.is_some() {
                    "编辑连接"
                } else {
                    "新建连接"
                };
                let subtitle = if draft.connection_id.is_some() {
                    "修改连接配置并重新连接。"
                } else {
                    "选择数据库类型，填写连接信息。"
                };
                modal_header(ui, title, subtitle, &tokens, &mut close);
                egui::ScrollArea::vertical()
                    .id_salt("connection-form-scroll")
                    .max_height(620.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        modal_body(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.columns(3, |columns| {
                                    for (index, kind) in [
                                        ConnectionKind::Sqlite,
                                        ConnectionKind::Mysql,
                                        ConnectionKind::Mssql,
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    {
                                        if connection_type_card(
                                            &mut columns[index],
                                            kind,
                                            draft.kind == kind,
                                            &tokens,
                                        )
                                        .clicked()
                                            && draft.kind != kind
                                        {
                                            new_kind = Some(kind);
                                        }
                                    }
                                });
                            });
                            ui.add_space(16.0);

                            let field_width =
                                ((ui.available_width() - 14.0) / 2.0 - 2.0).max(140.0);
                            egui::Grid::new("connection-form")
                                .num_columns(2)
                                .spacing([14.0, 12.0])
                                .show(ui, |ui| {
                                    // Connection name / group.
                                    ui.vertical(|ui| {
                                        modal_field_label(ui, "连接名称", &tokens);
                                        ui.add(
                                            egui::TextEdit::singleline(&mut draft.name)
                                                .desired_width(field_width)
                                                .hint_text("例如：本地开发库"),
                                        );
                                    });
                                    ui.vertical(|ui| {
                                        modal_field_label(ui, "分组", &tokens);
                                        ui.add(
                                            egui::TextEdit::singleline(&mut draft.group)
                                                .desired_width(field_width)
                                                .hint_text("可选"),
                                        );
                                    });
                                    ui.end_row();

                                    ui.vertical(|ui| {
                                        modal_field_label(ui, "环境", &tokens);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            for (value, label) in [
                                                ("dev", "开发"),
                                                ("test", "测试"),
                                                ("prod", "生产"),
                                            ] {
                                                if ui
                                                    .selectable_label(
                                                        draft.environment == value,
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    draft.environment = value.into();
                                                }
                                            }
                                        });
                                    });
                                    ui.end_row();

                                    if draft.kind != ConnectionKind::Sqlite {
                                        ui.vertical(|ui| {
                                            modal_field_label(
                                                ui,
                                                if draft.kind == ConnectionKind::Mssql {
                                                    "主机 / host\\实例名"
                                                } else {
                                                    "主机"
                                                },
                                                &tokens,
                                            );
                                            ui.add(
                                                egui::TextEdit::singleline(&mut draft.host)
                                                    .desired_width(field_width)
                                                    .hint_text(if draft.kind
                                                        == ConnectionKind::Mssql
                                                    {
                                                        "127.0.0.1 或 192.168.0.52\\SQLEXPRESS"
                                                    } else {
                                                        "127.0.0.1"
                                                    }),
                                            );
                                        });
                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "端口", &tokens);
                                            ui.add(
                                                egui::TextEdit::singleline(&mut draft.port)
                                                    .desired_width(field_width)
                                                    .hint_text("3306 / 1433"),
                                            );
                                        });
                                        ui.end_row();

                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "用户名", &tokens);
                                            ui.add(
                                                egui::TextEdit::singleline(&mut draft.user)
                                                    .desired_width(field_width),
                                            );
                                        });
                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "密码", &tokens);
                                            ui.add(
                                                egui::TextEdit::singleline(&mut draft.password)
                                                    .password(true)
                                                    .desired_width(field_width),
                                            );
                                        });
                                        ui.end_row();

                                        if draft.kind == ConnectionKind::Mssql {
                                            ui.vertical(|ui| {
                                                modal_field_label(ui, "实例名（可选）", &tokens);
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut draft.instance,
                                                    )
                                                    .desired_width(field_width)
                                                    .hint_text("如 SQLEXPRESS"),
                                                );
                                            });
                                            ui.vertical(|ui| {
                                                modal_field_label(ui, "数据库", &tokens);
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut draft.database,
                                                    )
                                                    .desired_width(field_width)
                                                    .hint_text("可选"),
                                                );
                                            });
                                            ui.end_row();
                                        } else {
                                            ui.vertical(|ui| {
                                                modal_field_label(ui, "数据库", &tokens);
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut draft.database,
                                                    )
                                                    .desired_width(field_width)
                                                    .hint_text("可选"),
                                                );
                                            });
                                            ui.vertical(|ui| {
                                                modal_field_label(ui, "连接安全", &tokens);
                                                ui.checkbox(&mut draft.tls, "使用 TLS");
                                            });
                                            ui.end_row();
                                        }

                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "密码保存", &tokens);
                                            ui.checkbox(&mut draft.save_password, "保存到本地");
                                        });
                                        ui.end_row();

                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "服务器显示名（可选）", &tokens);
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut draft.server_name,
                                                )
                                                .desired_width(field_width)
                                                .hint_text("例如：生产主库"),
                                            );
                                        });
                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "访问模式", &tokens);
                                            ui.checkbox(
                                                &mut draft.read_only,
                                                "只读连接（禁止编辑 / DDL）",
                                            );
                                        });
                                        ui.end_row();
                                    }
                                });
                            if draft.kind == ConnectionKind::Sqlite {
                                ui.add_space(12.0);
                                modal_field_label(ui, "数据库文件", &tokens);
                                let browse_width = 72.0;
                                let input_width =
                                    (ui.available_width() - browse_width - 8.0).max(180.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    ui.add(
                                        egui::TextEdit::singleline(&mut draft.file_path)
                                            .desired_width(input_width)
                                            .hint_text("选择或粘贴 .db / .sqlite 文件路径"),
                                    );
                                    if pane_button(
                                        ui,
                                        "浏览…",
                                        PaneButtonKind::Default,
                                        true,
                                        &tokens,
                                    )
                                    .clicked()
                                    {
                                        browse = true;
                                    }
                                });
                                ui.add_space(12.0);
                                modal_field_label(ui, "访问模式", &tokens);
                                ui.checkbox(
                                    &mut draft.read_only,
                                    "只读连接（禁止编辑 / DDL）",
                                );
                            }
                            ui.add_space(10.0);
                            if let Some(error) = &draft.error {
                                modal_error(ui, error, &tokens);
                                ui.add_space(6.0);
                            }
                            if let Some((ok, message)) = &draft.test_result {
                                let color = if *ok {
                                    tokens.status.success
                                } else {
                                    tokens.status.danger
                                };
                                egui::Frame::new()
                                    .fill(mix_color(tokens.surface.canvas, color, 0.08))
                                    .stroke(egui::Stroke::new(
                                        1.0,
                                        mix_color(tokens.surface.canvas, color, 0.30),
                                    ))
                                    .corner_radius(7)
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.painter().circle_filled(
                                                ui.cursor().min
                                                    + egui::vec2(4.0, 8.0),
                                                3.5,
                                                color,
                                            );
                                            ui.add_space(10.0);
                                            ui.label(
                                                egui::RichText::new(message)
                                                    .size(11.0)
                                                    .color(color),
                                            );
                                        });
                                    });
                                ui.add_space(8.0);
                            }
                            if draft.kind == ConnectionKind::Sqlite {
                                modal_note(
                                    ui,
                                    "连接配置保存在本地元数据库；SQLite 连接直接使用本地数据库文件，无需密码。",
                                    &tokens,
                                );
                            } else if draft.kind == ConnectionKind::Mssql {
                                modal_note(
                                    ui,
                                    "连接配置保存在本地元数据库，密码经系统加密后落盘；导出的配置不包含密码。MSSQL 使用 SQL 认证；命名实例需要 SQL Server Browser（UDP 1434），填写实例名后忽略端口。",
                                    &tokens,
                                );
                            } else {
                                modal_note(
                                    ui,
                                    "连接配置保存在本地元数据库，密码经系统加密后落盘；导出的配置不包含密码。勾选保存到本地后，重启无需重新输入密码。",
                                    &tokens,
                                );
                            }
                        });
                    });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(ui, "保存", PaneButtonKind::Primary, true, &tokens).clicked() {
                        save = true;
                    }
                    if pane_button(ui, "测试连接", PaneButtonKind::Default, true, &tokens)
                        .on_hover_text("使用当前填写的参数测试连接，不保存")
                        .clicked()
                    {
                        test = true;
                    }
                });
            });
        if modal_response.should_close() {
            close = true;
        }

        if let Some(kind) = new_kind {
            let mut next = ConnectionDraft::for_kind(kind);
            if !draft.name.is_empty() {
                next.name = draft.name.clone();
            }
            next.group = draft.group.clone();
            next.environment = draft.environment.clone();
            if !draft.file_path.is_empty() {
                next.file_path = draft.file_path.clone();
            }
            next.save_password = draft.save_password;
            draft = next;
        }
        if browse {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("SQLite 数据库", &["db", "sqlite", "sqlite3"])
                .set_title("选择 SQLite 数据库文件")
                .pick_file()
            {
                let canonical = std::fs::canonicalize(&path).unwrap_or(path);
                draft.file_path = canonical.to_string_lossy().to_string();
                if draft.name.trim().is_empty() {
                    draft.name = canonical
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or("SQLite")
                        .to_string();
                }
                draft.error = None;
                draft.test_result = None;
            }
        }
        if test && !save {
            self.new_connection_draft = Some(draft);
            let mut draft = self.new_connection_draft.take().unwrap();
            self.test_connection_draft(&mut draft);
            self.new_connection_draft = Some(draft);
            return;
        }
        if save {
            let _ = self.apply_new_connection(draft);
            return;
        }
        if close {
            self.show_new_connection_dialog = false;
            self.new_connection_draft = None;
        } else {
            self.new_connection_draft = Some(draft);
        }
    }
}

pub(super) fn server_field(ui: &mut egui::Ui, label: &str, value: &mut String, password: bool) {
    ui.horizontal(|ui| {
        ui.add_sized([70.0, 20.0], egui::Label::new(egui::RichText::new(label)));
        let edit = egui::TextEdit::singleline(value).desired_width(280.0);
        ui.add(if password { edit.password(true) } else { edit });
    });
    ui.add_space(4.0);
}

pub(super) fn split_server_target(target: &str, default_port: u16) -> (String, String) {
    match target.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => (host.to_string(), port.to_string()),
        _ => (target.to_string(), default_port.to_string()),
    }
}

pub(super) fn connection_target_label(profile: &ConnectionProfile) -> String {
    match profile.instance.as_deref().filter(|value| !value.is_empty()) {
        Some(instance) => {
            let default_port = if profile.kind == ConnectionKind::Mysql {
                3306
            } else {
                1433
            };
            let (host, _) = split_server_target(&profile.target, default_port);
            format!("{host}\\{instance}")
        }
        None => profile.target.clone(),
    }
}

pub(super) fn server_config_from_profile(
    profile: &ConnectionProfile,
    password: String,
) -> Option<ServerConfig> {
    if profile.kind == ConnectionKind::Sqlite {
        return None;
    }
    let default_port = if profile.kind == ConnectionKind::Mysql {
        3306
    } else {
        1433
    };
    let (host, port_text) = split_server_target(&profile.target, default_port);
    let port = port_text.parse::<u16>().ok()?;
    let user = profile.user.clone().unwrap_or_else(|| {
        if profile.kind == ConnectionKind::Mysql {
            "root".into()
        } else {
            "sa".into()
        }
    });
    Some(match profile.kind {
        ConnectionKind::Mysql => ServerConfig::Mysql(MysqlConfig {
            host,
            port,
            user,
            password,
            database: profile.database.clone(),
            tls: profile.tls,
        }),
        ConnectionKind::Mssql => ServerConfig::Mssql(MssqlConfig {
            host,
            port,
            user,
            password,
            database: profile.database.clone(),
            instance: profile.instance.clone(),
        }),
        ConnectionKind::Sqlite => return None,
    })
}
