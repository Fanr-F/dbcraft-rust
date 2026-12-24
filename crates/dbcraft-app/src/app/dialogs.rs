//! Modal dialogs and floating windows for tables, indexes, constraints, exports and plans.

use super::*;

impl DbCraftApp {
    pub(super) fn show_actual_plan_modal(&mut self, ctx: &egui::Context) {
        let Some(index) = self.pending_actual_plan else {
            return;
        };
        let Some(tab) = self.tabs.get(index) else {
            self.pending_actual_plan = None;
            return;
        };
        let statements = {
            let source = plan_sql_source(&tab.editor.text(), &tab.editor.selected_text());
            prepare_plan_statements(&source, tab.dialect).unwrap_or_default()
        };
        let multiple = statements.len() > 1;
        let mut decision = None;

        let tokens = Tokens::of(ctx);
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-actual-plan"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(560.0);
                modal_header(
                    ui,
                    "实际执行计划",
                    "实际计划会真正执行语句，请确认。",
                    &tokens,
                    &mut close,
                );
                modal_body(ui, |ui| {
                    if multiple {
                        ui.label(format!(
                            "实际计划会真正执行当前脚本中的全部 {} 条语句。若包含 INSERT / UPDATE / DELETE / DDL，\
                             数据会被修改且不能自动回滚。建议只对 SELECT 使用。",
                            statements.len()
                        ));
                    } else {
                        ui.label(
                            "实际计划会真正执行当前语句。若语句包含 INSERT / UPDATE / DELETE / DDL，\
                             数据会被修改且不能自动回滚。建议只对 SELECT 使用。",
                        );
                    }
                    ui.add_space(10.0);
                    let preview: String = if multiple {
                        let mut lines = Vec::new();
                        for (index, statement) in statements.iter().enumerate().take(5) {
                            lines.push(format!(
                                "{}. {}",
                                index + 1,
                                sql_preview(statement, 160)
                            ));
                        }
                        if statements.len() > 5 {
                            lines.push(format!("… 以及其余 {} 条语句", statements.len() - 5));
                        }
                        lines.join("\n")
                    } else {
                        statements
                            .first()
                            .map(|statement| sql_preview(statement, 200))
                            .unwrap_or_default()
                    };
                    modal_pre(ui, &preview, &tokens, 220.0);
                    ui.add_space(10.0);
                    modal_note(
                        ui,
                        "确认后语句将真正执行，无法自动回滚。",
                        &tokens,
                    );
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "执行并生成实际计划",
                        PaneButtonKind::Danger,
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
                self.pending_actual_plan = None;
                self.build_actual_plan(index);
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.result_pane = ResultPane::Plan;
                }
            }
            Some(false) => self.pending_actual_plan = None,
            None => {}
        }
    }

    pub(super) fn show_cell_viewer_window(&mut self, ctx: &egui::Context) {
        let mut copy = false;
        let mut close = false;
        let tokens = Tokens::of(ctx);
        if let Some(viewer) = self.cell_viewer.as_mut() {
            let response = egui::Modal::new(egui::Id::unique("cell-viewer-modal"))
                .frame(modal_frame(&tokens))
                .show(ctx, |ui| {
                    ui.set_width(760.0);
                    let subtitle = viewer.note.clone();
                    modal_header(ui, &viewer.column, &subtitle, &tokens, &mut close);
                    modal_body(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut viewer.wrap, "自动换行");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} 字符",
                                            viewer.text.chars().count()
                                        ))
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                    );
                                },
                            );
                        });
                        ui.add_space(8.0);
                        egui::Frame::new()
                            .fill(tokens.surface.canvas)
                            .stroke(egui::Stroke::new(1.0, tokens.border.default))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_min_height(300.0);
                                egui::ScrollArea::both()
                                    .id_salt("cell-viewer-scroll")
                                    .max_height(440.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let label = egui::Label::new(
                                            egui::RichText::new(&viewer.text).monospace(),
                                        )
                                        .selectable(true);
                                        let label = if viewer.wrap {
                                            label.wrap()
                                        } else {
                                            label.extend()
                                        };
                                        ui.add(label);
                                    });
                            });
                    });
                    modal_footer(ui, &tokens, "关闭", &mut close, |ui| {
                        if pane_button(
                            ui,
                            "复制内容",
                            PaneButtonKind::Primary,
                            true,
                            &tokens,
                        )
                        .clicked()
                        {
                            copy = true;
                        }
                    });
                });
            if response.should_close() {
                close = true;
            }
        }
        if copy {
            let text = self
                .cell_viewer
                .as_ref()
                .map(|viewer| viewer.text.clone())
                .unwrap_or_default();
            ctx.copy_text(text);
            self.status = "已复制单元格内容".into();
        }
        if close {
            self.cell_viewer = None;
        }
    }

    pub(super) fn show_server_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.server_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut connect = false;
        let mut cancelled = false;
        let title = format!("{} 连接", draft.kind.label());

        reference_window(title)
            .open(&mut open)
            .default_pos(egui::pos2(300.0, 110.0))
            .default_width(440.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_min_width(400.0);
                server_field(ui, "名称", &mut draft.name, false);
                server_field(ui, "分组", &mut draft.group, false);
                server_field(ui, "主机", &mut draft.host, false);
                server_field(ui, "端口", &mut draft.port, false);
                if draft.kind == ConnectionKind::Mssql {
                    ui.horizontal(|ui| {
                        ui.label("实例");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.instance)
                                .desired_width(260.0)
                                .hint_text("可选，例如 SQLEXPRESS"),
                        );
                    });
                }
                server_field(ui, "用户", &mut draft.user, false);
                server_field(ui, "密码", &mut draft.password, true);
                server_field(ui, "数据库", &mut draft.database, false);
                if draft.kind == ConnectionKind::Mysql {
                    ui.checkbox(&mut draft.tls, "使用 TLS")
                        .on_hover_text("要求加密连接；自签名服务器证书会被接受。");
                }
                ui.checkbox(&mut draft.save_password, "保存密码")
                    .on_hover_text(
                        "使用 Windows DPAPI 按当前用户加密保存在本机；导出连接配置不会包含密码。",
                    );
                if draft.save_password {
                    ui.weak("密码会加密保存在本机，重启后无需重新输入。");
                } else {
                    ui.weak("密码只保存在当前进程内；重启后需要重新输入。");
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("连接").clicked() {
                        connect = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if connect {
            self.connect_server_draft(draft);
        } else if open && !cancelled {
            self.server_dialog = Some(draft);
        }
    }

    pub(super) fn show_index_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.index_dialog.take() else {
            return;
        };
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let columns = parse_index_columns(&draft.columns);
        let included = parse_index_columns(&draft.included);
        let filter = draft.filter.trim();
        let filter = (!filter.is_empty()).then_some(filter);
        let preview = create_index_sql_with_options(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            &columns,
            draft.unique,
            &included,
            filter,
        )
        .ok();
        let editing = draft.original_name.is_some();
        let title = if editing { "编辑索引" } else { "创建索引" };
        let subtitle = format!("表：{}", draft.table.label());
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let mut create = false;
        let response = egui::Modal::new(egui::Id::unique("index-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(600.0);
                modal_header(ui, title, &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    if let Some(original) = &draft.original_name {
                        modal_note(
                            ui,
                            &format!("原索引 {original}：保存时会删除旧索引后重建。"),
                            &tokens,
                        );
                        ui.add_space(8.0);
                    }
                    modal_field_label(ui, "列（逗号分隔）", &tokens);
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.columns)
                            .desired_width(f32::INFINITY)
                            .hint_text("例如：status, created_at"),
                    );
                    ui.add_space(12.0);
                    modal_field_label(ui, "索引名（可留空自动生成）", &tokens);
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(f32::INFINITY)
                            .hint_text("例如：idx_orders_status"),
                    );
                    if kind == ConnectionKind::Mssql {
                        ui.add_space(12.0);
                        modal_field_label(ui, "INCLUDE（可选）", &tokens);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.included)
                                .desired_width(f32::INFINITY)
                                .hint_text("包含列 col3, col4"),
                        );
                        ui.add_space(12.0);
                        modal_field_label(ui, "筛选条件（可选）", &tokens);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.filter)
                                .desired_width(f32::INFINITY)
                                .hint_text("例如 status = 1"),
                        );
                    }
                    ui.add_space(10.0);
                    ui.checkbox(&mut draft.unique, "唯一索引");
                    ui.add_space(10.0);
                    if let Some(sql) = &preview {
                        modal_pre(ui, sql, &tokens, 220.0);
                        ui.add_space(8.0);
                    }
                    if let Some(error) = &draft.error {
                        modal_error(ui, error, &tokens);
                        ui.add_space(6.0);
                    }
                    modal_note(ui, "DDL 会在当前连接上直接执行。", &tokens);
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        if editing { "保存" } else { "执行" },
                        PaneButtonKind::Primary,
                        true,
                        &tokens,
                    )
                    .clicked()
                    {
                        create = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if create {
            self.create_index(draft);
        } else if !close {
            self.index_dialog = Some(draft);
        }
    }

    pub(super) fn show_index_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_index_drop.take() else {
            return;
        };
        let tokens = Tokens::of(ctx);
        let mut decision = None;
        let mut close = false;
        let subtitle = format!("表：{}", pending.table.label());
        let response = egui::Modal::new(egui::Id::unique("confirm-drop-index"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(520.0);
                modal_header(ui, "删除索引", &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    ui.label(format!(
                        "将从 {} 删除索引「{}」。",
                        pending.table.label(),
                        pending.index
                    ));
                    ui.add_space(10.0);
                    modal_note(ui, "删除操作不可撤销，建议先备份。", &tokens);
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "确认删除",
                        PaneButtonKind::Danger,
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
            Some(true) => self.execute_index_drop(pending),
            Some(false) => {}
            None => self.pending_index_drop = Some(pending),
        }
    }

    pub(super) fn show_add_column_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.add_column_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut add = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = add_column_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            draft.data_type.trim(),
            draft.not_null,
            draft.default_value.trim(),
        )
        .ok();

        reference_window("添加列")
            .open(&mut open)
            .default_width(520.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.horizontal(|ui| {
                    ui.label("列名");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(320.0)
                            .hint_text("column_name"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("类型");
                    data_type_input(
                        ui,
                        egui::Id::unique("add-column-type"),
                        &mut draft.data_type,
                        kind,
                        320.0,
                        22.0,
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("默认值");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.default_value)
                            .desired_width(320.0)
                            .hint_text("留空表示无默认值，例如 0 或 'x'"),
                    );
                });
                ui.checkbox(&mut draft.not_null, "NOT NULL");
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
                    if ui.button("添加").clicked() {
                        add = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if add {
            self.add_column(draft);
        } else if open && !cancelled {
            self.add_column_dialog = Some(draft);
        }
    }

    pub(super) fn show_drop_column_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.drop_column_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut drop = false;
        let mut cancelled = false;

        reference_window("删除列")
            .open(&mut open)
            .default_width(460.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                if draft.columns.is_empty() {
                    ui.weak("没有可删除的列信息");
                } else {
                    egui::ComboBox::from_label("列")
                        .selected_text(draft.column.as_deref().unwrap_or("请选择"))
                        .show_ui(ui, |ui| {
                            for column in &draft.columns {
                                ui.selectable_value(
                                    &mut draft.column,
                                    Some(column.clone()),
                                    column,
                                );
                            }
                        });
                }
                ui.colored_label(
                    egui::Color32::from_rgb(230, 170, 70),
                    "删除列会丢失该列数据，且不可撤销。",
                );
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("删除").clicked() {
                        drop = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if drop {
            self.drop_column(draft);
        } else if open && !cancelled {
            self.drop_column_dialog = Some(draft);
        }
    }

    pub(super) fn show_rename_table_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rename_table_dialog.take() else {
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
        let preview = rename_table_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.new_name.trim(),
        )
        .ok();

        reference_window("重命名表")
            .open(&mut open)
            .default_width(520.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.horizontal(|ui| {
                    ui.label("新名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.new_name)
                            .desired_width(300.0)
                            .hint_text("new_table_name"),
                    );
                });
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
                    if ui.button("重命名").clicked() {
                        rename = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if rename {
            self.rename_table(draft);
        } else if open && !cancelled {
            self.rename_table_dialog = Some(draft);
        }
    }

    pub(super) fn show_rebuild_table_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rebuild_table_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut request = false;
        let mut cancelled = false;
        let preview = sqlite_rebuild_preview(&draft.table.name, &draft.body, &draft.suffix);

        reference_window("重建表")
            .open(&mut open)
            .default_width(760.0)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.label(
                    "编辑括号内的列与约束定义：可以修改列类型、外键或 CHECK，删除不需要的约束。\
                     执行时会创建临时表、复制同名数据列、删除旧表并改名，然后重建索引与触发器。",
                );
                egui::CollapsingHeader::new("原始建表语句")
                    .id_salt("rebuild-source-sql")
                    .show(ui, |ui| {
                        let mut source = draft.source_sql.clone();
                        ui.add(
                            egui::TextEdit::multiline(&mut source)
                                .code_editor()
                                .desired_rows(4)
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                    });
                ui.add(
                    egui::TextEdit::multiline(&mut draft.body)
                        .id(egui::Id::unique("rebuild-table-body"))
                        .font(egui::TextStyle::Monospace)
                        .cursor_at_end(false)
                        .desired_rows(10)
                        .desired_width(f32::INFINITY),
                );
                if !draft.suffix.is_empty() {
                    ui.weak(format!("表选项：{}", draft.suffix));
                }
                ui.separator();
                ui.strong("重建脚本预览");
                match &preview {
                    Ok(sql) => {
                        let mut text = sql.clone();
                        ui.add(
                            egui::TextEdit::multiline(&mut text)
                                .code_editor()
                                .desired_rows(7)
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                    }
                    Err(error) => {
                        ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                    }
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(preview.is_ok(), egui::Button::new("重建表…"))
                        .on_disabled_hover_text("先修正列定义")
                        .clicked()
                    {
                        request = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if request {
            self.pending_rebuild = Some(draft);
        } else if open && !cancelled {
            self.rebuild_table_dialog = Some(draft);
        }
    }

    pub(super) fn show_rebuild_table_modal(&mut self, ctx: &egui::Context) {
        let Some(draft) = self.pending_rebuild.take() else {
            return;
        };
        let preview = sqlite_rebuild_preview(&draft.table.name, &draft.body, &draft.suffix)
            .unwrap_or_default();

        let subtitle = format!("表：{}", draft.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-rebuild-table",
            "确认重建表",
            &subtitle,
            640.0,
            "重建",
            |ui, tokens| {
                ui.label(format!(
                    "将重建表「{}」。应用会在一个事务里创建临时表、复制数据、删除旧表并改名，\
                     索引与触发器按原定义重建。",
                    draft.table.label()
                ));
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("重建期间请勿让其他连接写入该表；失败会整体回滚。")
                        .size(12.0)
                        .color(tokens.status.warning),
                );
                ui.add_space(10.0);
                if !preview.trim().is_empty() {
                    modal_pre(ui, &preview, tokens, 260.0);
                }
            },
        );

        match decision {
            Some(true) => self.rebuild_table(draft),
            Some(false) => {}
            None => self.pending_rebuild = Some(draft),
        }
    }

    pub(super) fn show_rename_column_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rename_column_dialog.take() else {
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
        let preview = draft.column.as_deref().and_then(|column| {
            rename_column_sql(
                kind,
                draft.table.database.as_deref(),
                draft.table.schema.as_deref(),
                &draft.table.name,
                column,
                draft.new_name.trim(),
            )
            .ok()
        });

        reference_window("重命名列")
            .open(&mut open)
            .default_width(520.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                if draft.columns.is_empty() {
                    ui.weak("没有可重命名的列信息");
                } else {
                    egui::ComboBox::from_label("列")
                        .selected_text(draft.column.as_deref().unwrap_or("请选择"))
                        .show_ui(ui, |ui| {
                            for column in &draft.columns {
                                ui.selectable_value(
                                    &mut draft.column,
                                    Some(column.clone()),
                                    column,
                                );
                            }
                        });
                }
                ui.horizontal(|ui| {
                    ui.label("新名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.new_name)
                            .desired_width(300.0)
                            .hint_text("new_column_name"),
                    );
                });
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
                    if ui.button("重命名").clicked() {
                        rename = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if rename {
            self.rename_column(draft);
        } else if open && !cancelled {
            self.rename_column_dialog = Some(draft);
        }
    }

    pub(super) fn show_modify_column_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.modify_column_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut modify = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let selected = draft
            .column
            .as_deref()
            .and_then(|name| draft.columns.iter().find(|column| column.name == name))
            .cloned();
        let preview = selected.as_ref().and_then(|column| {
            modify_column_sql(
                kind,
                draft.table.database.as_deref(),
                draft.table.schema.as_deref(),
                &draft.table.name,
                column,
                draft.data_type.trim(),
            )
            .ok()
        });

        reference_window("修改列类型")
            .open(&mut open)
            .default_width(540.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                if draft.columns.is_empty() {
                    ui.weak("没有可修改的列信息");
                } else {
                    let previous = draft.column.clone();
                    egui::ComboBox::from_label("列")
                        .selected_text(draft.column.as_deref().unwrap_or("请选择"))
                        .show_ui(ui, |ui| {
                            for column in &draft.columns {
                                ui.selectable_value(
                                    &mut draft.column,
                                    Some(column.name.clone()),
                                    &column.name,
                                );
                            }
                        });
                    if draft.column != previous {
                        let data_type = draft
                            .column
                            .as_deref()
                            .and_then(|name| {
                                draft.columns.iter().find(|column| column.name == name)
                            })
                            .map(|column| column.data_type.clone());
                        if let Some(data_type) = data_type {
                            draft.data_type = data_type;
                        }
                    }
                }
                ui.horizontal(|ui| {
                    ui.label("新类型");
                    data_type_input(
                        ui,
                        egui::Id::unique("modify-column-type"),
                        &mut draft.data_type,
                        kind,
                        300.0,
                        22.0,
                    );
                });
                if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 不支持直接修改列类型，请使用「编辑表结构」中的「重建表…」编辑列定义。",
                    );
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
                    let enabled = kind != ConnectionKind::Sqlite && selected.is_some();
                    if ui.add_enabled(enabled, egui::Button::new("修改")).clicked() {
                        modify = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if modify {
            self.modify_column(draft);
        } else if open && !cancelled {
            self.modify_column_dialog = Some(draft);
        }
    }

    pub(super) fn show_foreign_key_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.foreign_key_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview_columns = parse_index_columns(&draft.columns);
        let preview_referenced = parse_index_columns(&draft.referenced_columns);
        let preview = add_foreign_key_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &ForeignKeySpec {
                name: draft.name.trim(),
                columns: &preview_columns,
                referenced_table: draft.referenced_table.trim(),
                referenced_columns: &preview_referenced,
                on_delete: &draft.on_delete,
                on_update: &draft.on_update,
            },
        )
        .ok();

        let editing = draft.original_name.is_some();
        let title = if editing { "编辑外键" } else { "新建外键" };
        reference_window(title)
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                if let Some(original) = &draft.original_name {
                    ui.weak(format!("原外键 {original}：保存时会删除旧外键后重建"));
                }
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(340.0)
                            .hint_text("fk_orders_user"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("本地列");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.columns)
                            .desired_width(340.0)
                            .hint_text("user_id"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("引用表");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.referenced_table)
                            .desired_width(340.0)
                            .hint_text("db.users 或 users"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("引用列");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.referenced_columns)
                            .desired_width(340.0)
                            .hint_text("id"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("ON DELETE");
                    egui::ComboBox::from_id_salt("fk-on-delete")
                        .selected_text(&draft.on_delete)
                        .show_ui(ui, |ui| {
                            for action in ["NO ACTION", "CASCADE", "SET NULL", "SET DEFAULT"] {
                                ui.selectable_value(
                                    &mut draft.on_delete,
                                    action.to_string(),
                                    action,
                                );
                            }
                        });
                    ui.label("ON UPDATE");
                    egui::ComboBox::from_id_salt("fk-on-update")
                        .selected_text(&draft.on_update)
                        .show_ui(ui, |ui| {
                            for action in ["NO ACTION", "CASCADE", "SET NULL", "SET DEFAULT"] {
                                ui.selectable_value(
                                    &mut draft.on_update,
                                    action.to_string(),
                                    action,
                                );
                            }
                        });
                });
                if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 需要重建表才能添加外键，请使用「编辑表结构」中的「重建表…」。",
                    );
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
                    let button = if editing { "保存" } else { "创建" };
                    if ui.add_enabled(enabled, egui::Button::new(button)).clicked() {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if create {
            self.add_foreign_key(draft);
        } else if open && !cancelled {
            self.foreign_key_dialog = Some(draft);
        }
    }

    pub(super) fn perform_result_export(&mut self, draft: &ResultExportDraft) -> Result<bool, String> {
        let sql_script = if draft.format == ExportKind::Sql {
            Some(result_export_insert_sql(draft)?)
        } else {
            None
        };
        let (extension, label) = match draft.format {
            ExportKind::Csv => ("csv", "CSV"),
            ExportKind::Json => ("json", "JSON"),
            ExportKind::Sql => ("sql", "SQL"),
            ExportKind::Xlsx => ("xlsx", "Excel"),
        };
        let default_name = result_export_default_filename(draft);
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter(label, &[extension])
            .set_title("导出结果")
            .save_file()
        else {
            return Ok(true);
        };
        let content: Vec<u8> = match draft.format {
            ExportKind::Csv => {
                let mut csv = to_csv_with_options(
                    &draft.columns,
                    &draft.rows,
                    &draft.delimiter,
                    draft.header,
                    &draft.null_marker,
                );
                csv.insert(0, '\u{feff}');
                csv.into_bytes()
            }
            ExportKind::Json => to_json(&draft.columns, &draft.rows).into_bytes(),
            ExportKind::Sql => sql_script.unwrap_or_default().into_bytes(),
            ExportKind::Xlsx => to_xlsx(&draft.columns, &draft.rows)
                .map_err(|error| format!("导出失败：{error}"))?,
        };
        std::fs::write(&path, content).map_err(|error| format!("导出失败：{error}"))?;
        self.status = format!("已导出 {}", path.display());
        Ok(true)
    }

    pub(super) fn open_result_sql_in_query(&mut self, draft: &ResultExportDraft) -> Result<(), String> {
        if draft.format != ExportKind::Sql {
            return Err("只有 SQL Insert 支持在查询中打开。".into());
        }
        if draft.rows.is_empty() {
            return Err("没有可导出的数据。".into());
        }
        let sql = result_export_insert_sql(draft)?;
        if self.connections.get(draft.connection_id).is_none() {
            return Err("原连接已不存在，无法在查询中打开。".into());
        }
        let Some(index) =
            self.create_empty_query_tab(draft.connection_id, draft.database.as_deref())
        else {
            return Err(format!("无法在查询中打开：{}", self.status));
        };
        let table = draft.table_name.trim();
        let title = format!("SQL 导出 · {table}");
        let row_count = draft.rows.len();
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.editor.load(&sql);
            tab.title = title;
            tab.summary = format!("已生成 {row_count} 条 INSERT 语句");
            tab.results.clear();
            tab.selected_result = 0;
            tab.error = None;
            tab.current_sql.clear();
            tab.statement_total = 0;
            tab.failed_statement = None;
            tab.plan_blocks.clear();
            tab.plan_error = None;
            tab.plan_actual = false;
            tab.plan_elapsed_ms = 0.0;
            tab.plan_search.clear();
            tab.plan_min_cost = 0.0;
            tab.plan_index_notice = None;
        }
        self.status = format!("已在新查询中打开 {row_count} 条 INSERT 语句");
        Ok(())
    }

    pub(super) fn open_agent_job_demo(&mut self, connection_id: u64) {
        if self.connections.get(connection_id).is_none() {
            return;
        }
        let sql = mssql_agent_job_demo_sql().to_string();
        let Some(index) = self.create_tab_with_sql(connection_id, sql, false) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.title = "创建作业示例".into();
        }
        self.status = "已在新查询中打开 SQL Server Agent 创建作业示例".into();
    }

    pub(super) fn open_agent_job_create_sql(&mut self, connection_id: u64, job: &str) {
        match self.load_agent_job_create_script(connection_id, job) {
            Ok(sql) => {
                let Some(index) = self.create_tab_with_sql(connection_id, sql, false) else {
                    return;
                };
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.title = format!("创建作业 · {job}");
                }
                self.status = format!("已生成作业「{job}」的创建 SQL");
            }
            Err(error) => {
                self.status = format!("生成作业创建 SQL 失败：{error}");
            }
        }
    }

    pub(super) fn load_agent_job_create_script(
        &self,
        connection_id: u64,
        job: &str,
    ) -> Result<String, String> {
        let session = self.connect_mssql_admin(connection_id)?;
        let query = |sql: String| {
            session
                .execute(&sql, 10_000)
                .map_err(|error| error.to_string())
        };
        let definition = query(mssql_agent_job_definition_sql(job))?;
        let info = parse_agent_job_create_info(&definition)
            .ok_or_else(|| format!("未找到作业「{job}」"))?;
        let steps = parse_agent_job_steps(&query(mssql_agent_job_steps_sql(job))?);
        let schedules = parse_agent_job_schedules(&query(mssql_agent_job_schedules_sql(job))?);
        let servers = parse_agent_job_servers(&query(mssql_agent_job_servers_sql(job))?);
        Ok(format_agent_job_create_sql(&info, &steps, &schedules, &servers))
    }

    pub(super) fn show_result_export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.result_export_dialog.take() else {
            return;
        };
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let mut do_export = false;
        let mut do_open_in_query = false;
        let subtitle = if draft.format == ExportKind::Sql {
            format!(
                "将 {} 行 × {} 列导出为 SQL Insert 文件，或直接在查询中打开；数据以数据库返回值为准。",
                draft.rows.len(),
                draft.columns.len()
            )
        } else {
            format!(
                "将 {} 行 × {} 列导出为文件；数据以数据库返回值为准。",
                draft.rows.len(),
                draft.columns.len()
            )
        };
        let row_count = draft.rows.len();
        let can_export = row_count > 0;
        let response = egui::Modal::new(egui::Id::unique("result-export-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(680.0);
                modal_header(ui, "导出结果", &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    modal_note(
                        ui,
                        "导出文件将包含完整查询结果；如包含密码、令牌或个人数据，请妥善保管并在必要时脱敏。",
                        &tokens,
                    );
                    ui.add_space(12.0);
                    modal_field_label(ui, "格式", &tokens);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(14.0, 6.0);
                        for (fmt, label) in [
                            (ExportKind::Csv, "CSV（Excel 兼容）"),
                            (ExportKind::Json, "JSON"),
                            (ExportKind::Sql, "SQL Insert"),
                            (ExportKind::Xlsx, "Excel（.xlsx）"),
                        ] {
                            if ui.radio_value(&mut draft.format, fmt, label).changed() {
                                draft.error = None;
                            }
                        }
                    });
                    ui.add_space(12.0);
                    if draft.format == ExportKind::Csv {
                        modal_field_label(ui, "CSV 选项", &tokens);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(12.0, 6.0);
                            ui.label("分隔符");
                            let delimiter_label = match draft.delimiter.as_str() {
                                ";" => "分号",
                                "\t" => "Tab",
                                _ => "逗号",
                            };
                            egui::ComboBox::from_id_salt("export-csv-delimiter")
                                .selected_text(delimiter_label)
                                .width(76.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut draft.delimiter,
                                        ",".to_string(),
                                        "逗号",
                                    );
                                    ui.selectable_value(
                                        &mut draft.delimiter,
                                        ";".to_string(),
                                        "分号",
                                    );
                                    ui.selectable_value(
                                        &mut draft.delimiter,
                                        "\t".to_string(),
                                        "Tab",
                                    );
                                });
                            ui.checkbox(&mut draft.header, "包含表头");
                            ui.label("NULL 标记");
                            let null_label = if draft.null_marker.is_empty() {
                                "空字段"
                            } else {
                                "\\N"
                            };
                            egui::ComboBox::from_id_salt("export-csv-null")
                                .selected_text(null_label)
                                .width(82.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut draft.null_marker,
                                        String::new(),
                                        "空字段",
                                    );
                                    ui.selectable_value(
                                        &mut draft.null_marker,
                                        "\\N".to_string(),
                                        "\\N",
                                    );
                                });
                        });
                        ui.add_space(12.0);
                    }
                    if draft.format == ExportKind::Sql {
                        modal_field_label(ui, "目标表名", &tokens);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.table_name)
                                .desired_width(f32::INFINITY)
                                .hint_text("例如：orders"),
                        );
                        ui.add_space(12.0);
                    }
                    modal_note(
                        ui,
                        &format!(
                            "CSV 使用 UTF-8 BOM + CRLF，NULL 按上方选项输出；JSON 区分 null 与空串；SQL Insert 按当前方言转义标识符与字符串；Excel 生成单工作表 .xlsx，数字保持数值、NULL 留空。导出只包含已加载的 {row_count} 行。SQL Insert 还可选择「在查询中打开」直接载入新查询标签，不会自动执行。"
                        ),
                        &tokens,
                    );
                    if let Some(error) = &draft.error {
                        ui.add_space(8.0);
                        modal_error(ui, error, &tokens);
                    }
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "导出",
                        PaneButtonKind::Primary,
                        can_export,
                        &tokens,
                    )
                    .on_hover_text("选择保存位置并导出为文件")
                    .clicked()
                    {
                        do_export = true;
                    }
                    if draft.format == ExportKind::Sql
                        && pane_button(
                            ui,
                            "在查询中打开",
                            PaneButtonKind::Default,
                            can_export,
                            &tokens,
                        )
                        .on_hover_text("生成 SQL Insert 并载入新的查询标签，不会自动执行")
                        .clicked()
                    {
                        do_open_in_query = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if do_open_in_query {
            if let Err(error) = self.open_result_sql_in_query(&draft) {
                draft.error = Some(error);
                self.result_export_dialog = Some(draft);
            }
        } else if do_export {
            match self.perform_result_export(&draft) {
                Ok(true) => {}
                Ok(false) => self.result_export_dialog = Some(draft),
                Err(error) => {
                    draft.error = Some(error);
                    self.result_export_dialog = Some(draft);
                }
            }
        } else if !close {
            self.result_export_dialog = Some(draft);
        }
    }

    pub(super) fn show_export_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.export_dialog.take() else {
            return;
        };
        let mut export = false;
        let mut close = false;
        let connection = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.name.clone())
            .unwrap_or_default();
        let tokens = Tokens::of(ctx);
        let subtitle = match &draft.database {
            Some(database) => format!("{connection} · {database}"),
            None => connection.clone(),
        };
        let primary_label = match draft.format {
            ExportFormat::Sql => match draft.mode {
                ExportMode::Schema => "导出结构",
                ExportMode::Data => "导出数据",
                ExportMode::SchemaAndData => "导出结构与数据",
            },
            _ => "导出数据",
        };
        let response = egui::Modal::new(egui::Id::unique("database-export-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(760.0);
                modal_header(ui, "导出数据库", &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    modal_field_label(ui, "导出格式", &tokens);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for (fmt, label, hint) in [
                            (ExportFormat::Sql, "SQL 脚本", "INSERT / DDL"),
                            (ExportFormat::Csv, "CSV", "Excel 兼容"),
                            (ExportFormat::Json, "JSON", "数组对象"),
                            (ExportFormat::Xlsx, "Excel", "单工作表"),
                        ] {
                            let active = draft.format == fmt;
                            let label = format!("{label} · {hint}");
                            if pane_button(
                                ui,
                                &label,
                                if active {
                                    PaneButtonKind::Primary
                                } else {
                                    PaneButtonKind::Default
                                },
                                true,
                                &tokens,
                            )
                            .clicked()
                            {
                                draft.format = fmt;
                            }
                        }
                    });
                    ui.add_space(12.0);
                    if draft.format == ExportFormat::Sql {
                        modal_field_label(ui, "导出内容", &tokens);
                        ui.radio_value(
                            &mut draft.mode,
                            ExportMode::Schema,
                            "仅结构（表 / 视图 / 索引 / 触发器 / 例程）",
                        );
                        ui.radio_value(&mut draft.mode, ExportMode::Data, "仅数据（INSERT 语句）");
                        ui.radio_value(
                            &mut draft.mode,
                            ExportMode::SchemaAndData,
                            "结构 + 数据（可恢复完整脚本）",
                        );
                        if draft.mode == ExportMode::Data {
                            ui.add_space(4.0);
                            modal_note(ui, "仅数据脚本假定目标表已经存在。", &tokens);
                        }
                    } else {
                        modal_note(
                            ui,
                            "导出所选表 / 视图的全部数据；单个对象保存为文件，多个对象选择目录并为每个对象写一个文件。",
                            &tokens,
                        );
                    }
                    ui.add_space(10.0);
                    let show_selection = draft.filterable || draft.format != ExportFormat::Sql;
                    if show_selection
                        && (!draft.tables.is_empty()
                            || !draft.views.is_empty()
                            || (draft.format == ExportFormat::Sql
                                && (!draft.routines.is_empty() || !draft.triggers.is_empty())))
                    {
                        modal_field_label(ui, "导出对象", &tokens);
                        modal_note(ui, "取消勾选即排除该对象；表与视图为空时不会导出。", &tokens);
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(tokens.surface.canvas)
                            .stroke(egui::Stroke::new(1.0, tokens.border.default))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .id_salt("export-objects-scroll")
                                    .max_height(300.0)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        show_export_selection(
                                            ui,
                                            "表",
                                            crate::features::db_export::ExportSection::Table,
                                            &draft.tables,
                                            &mut draft.selection,
                                        );
                                        show_export_selection(
                                            ui,
                                            "视图",
                                            crate::features::db_export::ExportSection::View,
                                            &draft.views,
                                            &mut draft.selection,
                                        );
                                        if draft.format == ExportFormat::Sql {
                                            show_export_selection(
                                                ui,
                                                "例程",
                                                crate::features::db_export::ExportSection::Routine,
                                                &draft.routines,
                                                &mut draft.selection,
                                            );
                                            show_export_selection(
                                                ui,
                                                "触发器",
                                                crate::features::db_export::ExportSection::Trigger,
                                                &draft.triggers,
                                                &mut draft.selection,
                                            );
                                        }
                                    });
                            });
                    }
                    ui.add_space(10.0);
                    modal_note(
                        ui,
                        "导出脚本使用当前数据库方言转义标识符与字符串；导出不包含连接密码。",
                        &tokens,
                    );
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(ui, primary_label, PaneButtonKind::Primary, true, &tokens)
                        .clicked()
                    {
                        export = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }

        if export {
            if draft.format == ExportFormat::Sql {
                self.export_database_sql(
                    draft.connection_id,
                    draft.database,
                    draft.mode,
                    draft.selection,
                );
            } else {
                let mut names = Vec::new();
                for name in &draft.tables {
                    if draft
                        .selection
                        .includes(crate::features::db_export::ExportSection::Table, name)
                    {
                        names.push((false, name.clone()));
                    }
                }
                for name in &draft.views {
                    if draft
                        .selection
                        .includes(crate::features::db_export::ExportSection::View, name)
                    {
                        names.push((true, name.clone()));
                    }
                }
                if names.is_empty() {
                    self.status = "请选择至少一个表或视图".into();
                    self.export_dialog = Some(draft);
                    return;
                }
                let tables = self.resolve_data_export_tables(
                    draft.connection_id,
                    draft.database.as_deref(),
                    &names,
                );
                let format = match draft.format {
                    ExportFormat::Csv => crate::features::db_export::DataExportFormat::Csv,
                    ExportFormat::Json => crate::features::db_export::DataExportFormat::Json,
                    _ => crate::features::db_export::DataExportFormat::Xlsx,
                };
                self.export_database_data(draft.connection_id, draft.database, format, tables);
            }
        } else if !close {
            self.export_dialog = Some(draft);
        }
    }

    pub(super) fn show_trigger_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.trigger_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = create_trigger_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            &draft.timing,
            &draft.event,
            &draft.body,
        )
        .ok();
        if !trigger_timings(kind).contains(&draft.timing.as_str()) {
            draft.timing = trigger_timings(kind)[0].to_string();
        }

        reference_window("新建触发器")
            .open(&mut open)
            .default_width(620.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(300.0)
                            .hint_text("trg_orders_insert"),
                    );
                    ui.label("时机");
                    egui::ComboBox::from_id_salt(("trigger-timing", draft.connection_id))
                        .selected_text(&draft.timing)
                        .show_ui(ui, |ui| {
                            for timing in trigger_timings(kind) {
                                ui.selectable_value(
                                    &mut draft.timing,
                                    timing.to_string(),
                                    *timing,
                                );
                            }
                        });
                    ui.label("事件");
                    egui::ComboBox::from_id_salt(("trigger-event", draft.connection_id))
                        .selected_text(&draft.event)
                        .show_ui(ui, |ui| {
                            for event in ["INSERT", "UPDATE", "DELETE"] {
                                ui.selectable_value(
                                    &mut draft.event,
                                    event.to_string(),
                                    event,
                                );
                            }
                        });
                });
                ui.label("触发器体");
                ui.add(
                    egui::TextEdit::multiline(&mut draft.body)
                        .desired_rows(8)
                        .desired_width(f32::INFINITY)
                        .code_editor()
                        .hint_text("UPDATE orders SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.id;"),
                );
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
                    if ui.button("创建").clicked() {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if create {
            self.create_trigger(draft);
        } else if open && !cancelled {
            self.trigger_dialog = Some(draft);
        }
    }

    pub(super) fn show_view_edit_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.view_edit_dialog.take() else {
            return;
        };
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = update_view_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.definition,
        )
        .ok();
        let subtitle = format!("视图：{}", draft.table.label());
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let mut save = false;
        let response = egui::Modal::new(egui::Id::unique("edit-view-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(720.0);
                modal_header(ui, "编辑视图定义", &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    modal_field_label(ui, "定义（SELECT）", &tokens);
                    ui.add(
                        egui::TextEdit::multiline(&mut draft.definition)
                            .desired_rows(14)
                            .desired_width(f32::INFINITY)
                            .code_editor(),
                    );
                    ui.add_space(12.0);
                    if let Some(sql) = &preview {
                        modal_pre(ui, sql, &tokens, 200.0);
                    }
                    if let Some(error) = &draft.error {
                        ui.add_space(8.0);
                        modal_error(ui, error, &tokens);
                    }
                    ui.add_space(8.0);
                    modal_note(ui, "保存后在当前连接更新视图定义。", &tokens);
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(ui, "保存", PaneButtonKind::Primary, true, &tokens).clicked() {
                        save = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if save {
            self.update_view(draft);
        } else if !close {
            self.view_edit_dialog = Some(draft);
        }
    }

    pub(super) fn show_view_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.view_dialog.take() else {
            return;
        };
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = create_view_sql(
            kind,
            draft.database.as_deref(),
            draft.schema.as_deref(),
            draft.name.trim(),
            &draft.query,
        )
        .ok();
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let mut create = false;
        let response = egui::Modal::new(egui::Id::unique("create-view-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(680.0);
                modal_header(
                    ui,
                    "新建视图",
                    "填写视图名与 SELECT 定义，预览后执行。",
                    &tokens,
                    &mut close,
                );
                modal_body(ui, |ui| {
                    if let Some(database) = &draft.database {
                        modal_note(ui, &format!("范围 {database}"), &tokens);
                        ui.add_space(6.0);
                    }
                    modal_field_label(ui, "视图名", &tokens);
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(f32::INFINITY)
                            .hint_text("视图名"),
                    );
                    ui.add_space(12.0);
                    modal_field_label(ui, "视图定义（SELECT / WITH）", &tokens);
                    ui.add(
                        egui::TextEdit::multiline(&mut draft.query)
                            .desired_rows(10)
                            .desired_width(f32::INFINITY)
                            .code_editor(),
                    );
                    ui.add_space(12.0);
                    if let Some(sql) = &preview {
                        modal_pre(ui, sql, &tokens, 220.0);
                    } else if draft.name.trim().is_empty() && draft.query.trim().is_empty() {
                        modal_note(ui, "填写视图名与 SELECT 定义后显示 SQL 预览。", &tokens);
                    }
                    if let Some(error) = &draft.error {
                        ui.add_space(8.0);
                        modal_error(ui, error, &tokens);
                    }
                    ui.add_space(8.0);
                    modal_note(ui, "执行后将在当前连接创建该视图。", &tokens);
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(ui, "执行", PaneButtonKind::Primary, true, &tokens).clicked() {
                        create = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if create {
            self.create_view(draft);
        } else if !close {
            self.view_dialog = Some(draft);
        }
    }

    pub(super) fn show_check_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.check_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = add_check_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            draft.expression.trim(),
        )
        .ok();

        reference_window("新建 CHECK 约束")
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(340.0)
                            .hint_text("chk_users_age"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("表达式");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.expression)
                            .desired_width(340.0)
                            .hint_text("age >= 0"),
                    );
                });
                if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 需要重建表才能添加 CHECK 约束，请使用「编辑表结构」中的「重建表…」。",
                    );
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
                    if ui.add_enabled(enabled, egui::Button::new("创建")).clicked() {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if create {
            self.add_check(draft);
        } else if open && !cancelled {
            self.check_dialog = Some(draft);
        }
    }

    pub(super) fn show_check_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_check_drop.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-check",
            "删除 CHECK 约束",
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将从 {} 删除 CHECK 约束「{}」。",
                    pending.table.label(),
                    pending.name
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_check_drop(pending),
            Some(false) => {}
            None => self.pending_check_drop = Some(pending),
        }
    }

    pub(super) fn show_foreign_key_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_foreign_key_drop.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-foreign-key",
            "删除外键",
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将从 {} 删除外键「{}」。",
                    pending.table.label(),
                    pending.name
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_foreign_key_drop(pending),
            Some(false) => {}
            None => self.pending_foreign_key_drop = Some(pending),
        }
    }

    pub(super) fn show_trigger_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_trigger_drop.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-trigger",
            "删除触发器",
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将从 {} 删除触发器「{}」。",
                    pending.table.label(),
                    pending.name
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_trigger_drop(pending),
            Some(false) => {}
            None => self.pending_trigger_drop = Some(pending),
        }
    }

    pub(super) fn show_table_comment_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.table_comment_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = table_comment_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.comment,
        )
        .ok();

        reference_window("表注释")
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.add(
                    egui::TextEdit::multiline(&mut draft.comment)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .hint_text("留空表示删除注释"),
                );
                if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 不支持表注释。",
                    );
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
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if save {
            self.apply_table_comment(draft);
        } else if open && !cancelled {
            self.table_comment_dialog = Some(draft);
        }
    }

    pub(super) fn show_create_table_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.create_table_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancelled = false;

        reference_window("新建表")
            .open(&mut open)
            .default_pos(egui::pos2(260.0, 80.0))
            .default_size([760.0, 540.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.set_min_width(680.0);
                ui.horizontal(|ui| {
                    ui.label("表名");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(200.0)
                            .hint_text("table_name"),
                    );
                    if draft.kind == ConnectionKind::Mssql {
                        ui.add_space(12.0);
                        ui.label("Schema");
                        let schema = draft.schema.get_or_insert_with(String::new);
                        ui.add(
                            egui::TextEdit::singleline(schema)
                                .desired_width(160.0)
                                .hint_text("dbo"),
                        );
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.strong("列定义");
                    if ui.button("添加列").clicked() {
                        draft.columns.push(NewColumn {
                            name: next_create_column_name(&draft.columns),
                            data_type: create_table_default_type(draft.kind).into(),
                            primary_key: false,
                            autoincrement: false,
                            not_null: false,
                            default_value: String::new(),
                        });
                    }
                    ui.weak("主键列可勾选自增；复合主键请勾选多列主键。");
                });

                egui::ScrollArea::vertical()
                    .id_salt("create-table-columns")
                    .max_height(180.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [110.0, 20.0],
                                egui::Label::new(egui::RichText::new("列名").strong()),
                            );
                            ui.add_sized(
                                [100.0, 20.0],
                                egui::Label::new(egui::RichText::new("类型").strong()),
                            );
                            ui.add_sized(
                                [52.0, 20.0],
                                egui::Label::new(egui::RichText::new("主键").strong()),
                            );
                            ui.add_sized(
                                [52.0, 20.0],
                                egui::Label::new(egui::RichText::new("自增").strong()),
                            );
                            ui.add_sized(
                                [82.0, 20.0],
                                egui::Label::new(egui::RichText::new("NOT NULL").strong()),
                            );
                            ui.add_sized(
                                [140.0, 20.0],
                                egui::Label::new(egui::RichText::new("默认值").strong()),
                            );
                        });
                        ui.separator();

                        let mut remove = None;
                        for (index, column) in draft.columns.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [110.0, 22.0],
                                    egui::TextEdit::singleline(&mut column.name).hint_text("列名"),
                                );
                                data_type_input(
                                    ui,
                                    ui.make_persistent_id(("create-table-type", index)),
                                    &mut column.data_type,
                                    draft.kind,
                                    100.0,
                                    22.0,
                                );
                                ui.add_sized(
                                    [52.0, 22.0],
                                    egui::Checkbox::new(&mut column.primary_key, ""),
                                );
                                let can_auto = column.primary_key
                                    && column_type_supports_autoincrement(
                                        draft.kind,
                                        &column.data_type,
                                    );
                                if !can_auto {
                                    column.autoincrement = false;
                                }
                                ui.add_enabled_ui(can_auto, |ui| {
                                    ui.add_sized(
                                        [52.0, 22.0],
                                        egui::Checkbox::new(&mut column.autoincrement, ""),
                                    );
                                });
                                ui.add_sized(
                                    [82.0, 22.0],
                                    egui::Checkbox::new(&mut column.not_null, ""),
                                );
                                ui.add_sized(
                                    [140.0, 22.0],
                                    egui::TextEdit::singleline(&mut column.default_value)
                                        .hint_text("SQL 表达式"),
                                );
                                if ui.small_button("×").clicked() {
                                    remove = Some(index);
                                }
                            });
                        }
                        if let Some(index) = remove {
                            draft.columns.remove(index);
                        }
                        if draft
                            .columns
                            .iter()
                            .filter(|column| column.primary_key)
                            .count()
                            > 1
                        {
                            for column in &mut draft.columns {
                                column.autoincrement = false;
                            }
                        }
                    });

                ui.separator();
                let sql = create_table_sql(&draft);
                egui::CollapsingHeader::new("SQL 预览")
                    .default_open(true)
                    .show(ui, |ui| match &sql {
                        Ok(sql) => {
                            let mut preview = sql.clone();
                            ui.add(
                                egui::TextEdit::multiline(&mut preview)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(4)
                                    .interactive(false),
                            );
                        }
                        Err(_) => {
                            ui.weak("修正下方错误后显示 SQL 预览。");
                        }
                    });

                if let Some(error) = sql.as_ref().err() {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(sql.is_ok(), egui::Button::new("创建"))
                        .clicked()
                    {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if create {
            self.create_table(draft);
        } else if open && !cancelled {
            self.create_table_dialog = Some(draft);
        }
    }

    pub(super) fn show_filter_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.filter_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancelled = false;
        let tab_id = draft.tab_id;

        reference_window("筛选条件")
            .open(&mut open)
            .default_pos(egui::pos2(300.0, 100.0))
            .default_width(720.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.weak("多个条件按 AND 组合；上方的原始 WHERE 条件仍然生效。");
                ui.separator();
                let columns = draft.columns.clone();
                let mut remove = None;

                for (index, filter) in draft.filters.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(format!("{}", index + 1));
                        let mut selected = filter.column.clone();
                        egui::ComboBox::from_id_salt(("filter-column", tab_id, index))
                            .selected_text(selected.clone())
                            .show_ui(ui, |ui| {
                                for column in &columns {
                                    if ui
                                        .selectable_label(
                                            filter.column == column.name,
                                            &column.name,
                                        )
                                        .clicked()
                                    {
                                        selected = column.name.clone();
                                    }
                                }
                            });
                        if selected != filter.column {
                            filter.column = selected;
                            if let Some(column) =
                                columns.iter().find(|column| column.name == filter.column)
                            {
                                filter.data_type = column.data_type.clone();
                            }
                        }

                        egui::ComboBox::from_id_salt(("filter-op", tab_id, index))
                            .selected_text(filter.op.label())
                            .show_ui(ui, |ui| {
                                for op in FilterOp::ALL {
                                    ui.selectable_value(&mut filter.op, op, op.label());
                                }
                            });

                        if filter.op.needs_value() {
                            ui.add(
                                egui::TextEdit::singleline(&mut filter.value)
                                    .hint_text("值")
                                    .desired_width(180.0),
                            );
                        } else {
                            ui.weak("—");
                        }
                        if ui.small_button("×").clicked() {
                            remove = Some(index);
                        }
                    });
                }

                if let Some(index) = remove {
                    draft.filters.remove(index);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("添加条件").clicked()
                        && let Some(column) = columns.first()
                    {
                        draft.filters.push(ColumnFilter {
                            column: column.name.clone(),
                            data_type: column.data_type.clone(),
                            op: default_filter_op(&column.data_type),
                            value: String::new(),
                        });
                    }
                    if ui.button("清空条件").clicked() {
                        draft.filters.clear();
                    }
                    ui.separator();
                    if ui.button("应用").clicked() {
                        apply = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if apply {
            self.apply_filter_dialog(draft);
        } else if open && !cancelled {
            self.filter_dialog = Some(draft);
        }
    }

    pub(super) fn show_insert_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.insert_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancelled = false;

        reference_window(format!("插入行 · {}", draft.table))
            .open(&mut open)
            .default_width(480.0)
            .resizable(false)
            .show(ctx, |ui| {
                if draft.fields.is_empty() {
                    ui.label("该表只有自增主键，将插入一行默认值。");
                } else {
                    egui::Grid::new("insert-fields")
                        .num_columns(3)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            for field in &mut draft.fields {
                                ui.label(&field.name);
                                ui.weak(field.data_type.as_str());
                                let hint = if field.default_value.is_some() {
                                    "留空使用默认值"
                                } else if field.not_null {
                                    "NOT NULL"
                                } else {
                                    "可空；输入 NULL 表示空值"
                                };
                                ui.add(
                                    egui::TextEdit::singleline(&mut field.value)
                                        .hint_text(hint)
                                        .desired_width(260.0),
                                );
                                ui.end_row();
                            }
                        });
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("插入").clicked() {
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if save {
            self.save_insert(draft);
        } else if open && !cancelled {
            self.insert_dialog = Some(draft);
        }
    }

    pub(super) fn show_delete_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_delete.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table);
        let decision = reference_confirm_modal(
            ctx,
            "confirm-delete",
            "删除行",
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!("将从表 {} 删除 {} 行，是否继续？", pending.table, pending.keys.len()));
                ui.add_space(10.0);
                modal_note(ui, "删除操作提交后不可撤销。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_delete(pending),
            Some(false) => {}
            None => self.pending_delete = Some(pending),
        }
    }

    pub(super) fn show_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_drop.take() else {
            return;
        };
        let title = if pending.is_view { "删除视图" } else { "删除表" };
        let subtitle = format!("对象：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-object",
            title,
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将永久删除{}「{}」。",
                    if pending.is_view { "视图" } else { "表" },
                    pending.table.label()
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_drop(pending),
            Some(false) => {}
            None => self.pending_drop = Some(pending),
        }
    }

    pub(super) fn show_truncate_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_truncate.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-truncate-table",
            "清空表",
            &subtitle,
            520.0,
            "清空",
            |ui, tokens| {
                ui.label(format!(
                    "将删除表「{}」的全部数据，保留表结构。",
                    pending.table.label()
                ));
                ui.add_space(10.0);
                modal_note(ui, "此操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_truncate(pending),
            Some(false) => {}
            None => self.pending_truncate = Some(pending),
        }
    }

    pub(super) fn show_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_run.take() else {
            return;
        };
        let mut decision = None;
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-dangerous"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(680.0);
                modal_header(
                    ui,
                    "确认执行危险语句",
                    "以下语句会修改或删除数据，请确认：",
                    &tokens,
                    &mut close,
                );
                modal_body(ui, |ui| {
                    for warning in &pending.warnings {
                        ui.label(
                            egui::RichText::new(format!("⚠ {warning}"))
                                .size(12.0)
                                .color(tokens.status.warning),
                        );
                    }
                    ui.add_space(8.0);
                    modal_pre(ui, &pending.sql, &tokens, 260.0);
                    ui.add_space(10.0);
                    modal_note(
                        ui,
                        "确认后将按上方 SQL 原样执行，且该操作可能无法撤销。",
                        &tokens,
                    );
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "仍然执行",
                        PaneButtonKind::Danger,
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
            Some(true) => self.begin_run_by_id(pending.tab_id, pending.sql),
            Some(false) => {}
            None => self.pending_run = Some(pending),
        }
    }
}
