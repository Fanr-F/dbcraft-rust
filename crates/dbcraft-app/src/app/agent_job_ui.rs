//! SQL Server Agent 作业新建 / 编辑对话框的 egui 渲染与加载 / 执行衔接。

use super::*;

const DIALOG_WIDTH: f32 = 1040.0;
const NAV_WIDTH: f32 = 176.0;
const BODY_HEIGHT: f32 = 540.0;
const PREVIEW_HEIGHT: f32 = 104.0;
const LIST_PANE_WIDTH: f32 = 248.0;
const LIST_PANE_MARGIN: f32 = 10.0;
const FIELD_LABEL_WIDTH: f32 = 112.0;

impl DbCraftApp {
    pub(super) fn open_new_agent_job_dialog(&mut self, connection_id: u64) {
        let Some(profile) = self.connections.get(connection_id) else {
            return;
        };
        if profile.kind != ConnectionKind::Mssql {
            self.status = "SQL Server Agent 仅适用于 MSSQL 连接".into();
            return;
        }
        self.agent_job_dialog = Some(AgentJobDialogState::new(AgentJobDraft::new(connection_id)));
    }

    pub(super) fn open_edit_agent_job_dialog(&mut self, connection_id: u64, job_name: &str) {
        let Some(profile) = self.connections.get(connection_id) else {
            return;
        };
        if profile.kind != ConnectionKind::Mssql {
            self.status = "SQL Server Agent 仅适用于 MSSQL 连接".into();
            return;
        }
        match self.load_agent_job_draft_for_edit(connection_id, job_name) {
            Ok(draft) => {
                self.agent_job_dialog = Some(AgentJobDialogState::new(draft));
                self.status = format!("已打开作业「{job_name}」属性");
            }
            Err(error) => {
                self.status = format!("打开作业「{job_name}」失败：{error}");
            }
        }
    }

    fn load_agent_job_draft_for_edit(
        &self,
        connection_id: u64,
        job: &str,
    ) -> Result<AgentJobDraft, String> {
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
        let alerts = parse_agent_job_alerts(&query(mssql_agent_job_alerts_sql(job))?);
        Ok(agent_job_draft_from_loaded(
            connection_id,
            &info,
            &steps,
            &schedules,
            &servers,
            alerts,
        ))
    }

    fn execute_agent_job_script(&self, connection_id: u64, script: &str) -> Result<(), String> {
        let session = self.connect_mssql_admin(connection_id)?;
        session
            .execute(&execution_sql(script), 10)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    pub(super) fn show_agent_job_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.agent_job_dialog.take() else {
            return;
        };
        let tokens = Tokens::of(ctx);
        let connection_id = state.draft.connection_id;
        let connection_name = self
            .connections
            .get(connection_id)
            .map(|profile| profile.name.clone())
            .unwrap_or_else(|| "未知连接".into());
        let editing = state.draft.is_edit();
        let original_name = state
            .draft
            .original
            .as_ref()
            .map(|original| original.name.clone());
        let title = match &original_name {
            Some(name) => format!("编辑作业 · {name}"),
            None => "新建作业".into(),
        };
        let subtitle = format!("{connection_name} · SQL Server Agent");

        let mut close = false;
        let mut submit = false;
        let mut copy_script = false;

        let response = egui::Modal::new(egui::Id::unique("agent-job-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(DIALOG_WIDTH);
                modal_header(ui, &title, &subtitle, &tokens, &mut close);
                if state.error.is_some() || state.message.is_some() {
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 18,
                            right: 18,
                            top: 8,
                            bottom: 0,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if let Some(error) = &state.error {
                                modal_error(ui, error, &tokens);
                            }
                            if let Some(message) = &state.message {
                                ui.label(
                                    egui::RichText::new(message)
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                );
                            }
                        });
                }
                let body_height = BODY_HEIGHT;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let (nav_rect, _) = ui.allocate_exact_size(
                        egui::vec2(NAV_WIDTH, body_height),
                        egui::Sense::hover(),
                    );
                    ui.painter()
                        .rect_filled(nav_rect, 0.0, tokens.surface.panel);
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(nav_rect.right() - 1.0, nav_rect.top()),
                            egui::vec2(1.0, body_height),
                        ),
                        0.0,
                        tokens.border.default,
                    );
                    let nav_inner = nav_rect.shrink2(egui::vec2(12.0, 12.0));
                    let nav_clip = ui.clip_rect().intersect(nav_rect);
                    let mut nav_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(nav_inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    nav_ui.set_clip_rect(nav_clip);
                    nav_ui.spacing_mut().item_spacing.y = 2.0;
                    for page in AgentJobPage::ALL {
                        let active = state.draft.page == page;
                        let response =
                            settings_nav_item(&mut nav_ui, page.label(), active, &tokens);
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, page.label())
                        });
                        if response.clicked() {
                            state.draft.page = page;
                        }
                    }

                    let content_rect = egui::Rect::from_min_max(
                        egui::pos2(nav_rect.right(), nav_rect.top()),
                        egui::pos2(ui.max_rect().right(), nav_rect.bottom()),
                    );
                    let content_inner = content_rect.shrink2(egui::vec2(18.0, 14.0));
                    let content_clip = ui.clip_rect().intersect(content_rect);
                    let mut content_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(content_inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    content_ui.set_clip_rect(content_clip);
                    egui::ScrollArea::vertical()
                        .id_salt(("agent-job-page-scroll", state.draft.page))
                        .max_height(content_inner.height())
                        .auto_shrink([false, false])
                        .show(&mut content_ui, |ui| {
                            ui.set_width(ui.available_width());
                            render_agent_job_page(ui, &mut state, &tokens);
                        });
                });
                render_agent_job_preview(ui, &state, &tokens);
                let (footer_sep, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(footer_sep, 0.0, tokens.border.default);
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if ui.button("取消").clicked() {
                                close = true;
                            }
                            if ui.button("复制脚本").clicked() {
                                copy_script = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if accent_button(
                                        ui,
                                        if editing { "保存" } else { "创建" },
                                        true,
                                        &tokens,
                                    )
                                    .clicked()
                                    {
                                        submit = true;
                                    }
                                },
                            );
                        });
                    });
            });
        if response.should_close() {
            close = true;
        }

        if submit {
            match state.preview_sql() {
                Ok(script) => {
                    let name = state.draft.name.trim().to_string();
                    match self.execute_agent_job_script(connection_id, &script) {
                        Ok(()) => {
                            self.status = if editing {
                                format!("已更新作业「{name}」")
                            } else {
                                format!("已创建作业「{name}」")
                            };
                            self.load_agent_jobs_async(ctx, connection_id);
                            self.agent_job_dialog = None;
                            return;
                        }
                        Err(error) => {
                            state.error = Some(format!("保存作业失败：{error}"));
                            state.message = None;
                        }
                    }
                }
                Err(error) => {
                    state.draft.page = error.page;
                    state.error = Some(error.message);
                    state.message = None;
                }
            }
        }
        if copy_script && !close {
            match state.preview_sql() {
                Ok(script) => {
                    ctx.copy_text(script);
                    state.error = None;
                    state.message = Some(if editing {
                        "已复制更新脚本".into()
                    } else {
                        "已复制创建脚本".into()
                    });
                }
                Err(error) => {
                    state.draft.page = error.page;
                    state.message = None;
                    state.error = Some(format!("无法生成脚本：{}", error.message));
                }
            }
        }
        if !close {
            self.agent_job_dialog = Some(state);
        }
    }
}

/// 把从 `msdb` 读取的作业 / 步骤 / 计划 / 目标 / 警报转换为可编辑草稿。
pub(super) fn agent_job_draft_from_loaded(
    connection_id: u64,
    info: &AgentJobCreateInfo,
    steps: &[AgentJobStepInfo],
    schedules: &[AgentJobScheduleInfo],
    servers: &[String],
    alerts: Vec<AgentJobAlert>,
) -> AgentJobDraft {
    let mut draft = AgentJobDraft::new(connection_id);
    draft.name = info.name.clone();
    draft.enabled = info.enabled;
    draft.description = info.description.clone();
    draft.category = if info.category_name.trim().is_empty() {
        DEFAULT_JOB_CATEGORY.into()
    } else {
        info.category_name.clone()
    };
    draft.owner_login = info.owner_login_name.clone();
    draft.notify_level_eventlog = info.notify_level_eventlog;
    draft.notify_level_email = info.notify_level_email;
    draft.notify_level_netsend = info.notify_level_netsend;
    draft.notify_level_page = info.notify_level_page;
    draft.delete_level = info.delete_level;
    draft.notify_email_operator = info.notify_email_operator.clone();
    draft.notify_netsend_operator = info.notify_netsend_operator.clone();
    draft.notify_page_operator = info.notify_page_operator.clone();
    draft.alerts = alerts;

    draft.steps = steps
        .iter()
        .map(|step| AgentJobStepDraft {
            step_id: step.step_id,
            name: step.step_name.clone(),
            subsystem: if step.subsystem.trim().is_empty() {
                "TSQL".into()
            } else {
                step.subsystem.clone()
            },
            command: step.command.clone(),
            database_name: step.database_name.clone(),
            database_user_name: step.database_user_name.clone(),
            proxy_name: step.proxy_name.clone(),
            additional_parameters: step.additional_parameters.clone(),
            cmdexec_success_code: step.cmdexec_success_code,
            on_success_action: step.on_success_action,
            on_success_step_id: step.on_success_step_id,
            on_fail_action: step.on_fail_action,
            on_fail_step_id: step.on_fail_step_id,
            retry_attempts: step.retry_attempts,
            retry_interval: step.retry_interval,
            os_run_priority: step.os_run_priority,
            output_file_name: step.output_file_name.clone(),
            flags: step.flags,
        })
        .collect();
    draft.start_step_id = if info.start_step_id > 0 {
        info.start_step_id
    } else {
        draft.steps.first().map(|step| step.step_id).unwrap_or(0)
    };

    draft.schedules = schedules
        .iter()
        .map(|schedule| AgentJobScheduleDraft {
            name: schedule.name.clone(),
            enabled: schedule.enabled,
            freq_type: schedule.freq_type,
            freq_interval: schedule.freq_interval,
            freq_subday_type: schedule.freq_subday_type,
            freq_subday_interval: schedule.freq_subday_interval,
            freq_relative_interval: schedule.freq_relative_interval,
            freq_recurrence_factor: schedule.freq_recurrence_factor,
            active_start_date: format_db_date(schedule.active_start_date, "19900101"),
            active_end_date: format_db_date(schedule.active_end_date, "99991231"),
            active_start_time: format_db_time(schedule.active_start_time),
            active_end_time: format_db_time(schedule.active_end_time),
        })
        .collect();

    let mut targets: Vec<String> = Vec::new();
    for server in servers {
        let trimmed = server.trim();
        if trimmed.is_empty() {
            continue;
        }
        let normalized = if trimmed.eq_ignore_ascii_case("(local)") {
            "(local)".to_string()
        } else {
            trimmed.to_string()
        };
        if !targets
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&normalized))
        {
            targets.push(normalized);
        }
    }
    if targets.is_empty() {
        targets.push("(local)".into());
    }
    draft.multi_server = targets.len() > 1
        || targets
            .iter()
            .any(|target| !target.eq_ignore_ascii_case("(local)"));
    draft.targets = targets.clone();

    draft.original = Some(AgentJobOriginal {
        name: info.name.clone(),
        step_ids: draft.steps.iter().map(|step| step.step_id).collect(),
        schedule_names: draft
            .schedules
            .iter()
            .map(|schedule| schedule.name.clone())
            .collect(),
        targets,
    });
    draft
}

fn format_db_date(value: i64, fallback: &str) -> String {
    if value <= 0 {
        fallback.into()
    } else {
        format!("{value:08}")
    }
}

fn format_db_time(value: i64) -> String {
    format!("{value:06}")
}

fn render_agent_job_preview(ui: &mut egui::Ui, state: &AgentJobDialogState, tokens: &Tokens) {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 18,
            right: 18,
            top: 4,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::CollapsingHeader::new(
                egui::RichText::new("SQL 预览")
                    .strong()
                    .size(12.5)
                    .color(tokens.text.strong),
            )
            .id_salt("agent-job-sql-preview")
            .default_open(state.sql_preview_open)
            .show(ui, |ui| match state.preview_sql() {
                Ok(sql) => modal_pre(ui, &sql, tokens, PREVIEW_HEIGHT),
                Err(error) => {
                    ui.label(
                        egui::RichText::new(format!("无法生成脚本：{}", error.message))
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
            });
        });
}

fn render_agent_job_page(ui: &mut egui::Ui, state: &mut AgentJobDialogState, tokens: &Tokens) {
    match state.draft.page {
        AgentJobPage::General => render_general_page(ui, &mut state.draft, tokens),
        AgentJobPage::Steps => render_steps_page(ui, state, tokens),
        AgentJobPage::Schedules => render_schedules_page(ui, state, tokens),
        AgentJobPage::Alerts => render_alerts_page(ui, &state.draft, tokens),
        AgentJobPage::Notifications => render_notifications_page(ui, &mut state.draft, tokens),
        AgentJobPage::Targets => render_targets_page(ui, state, tokens),
    }
}

fn page_heading(ui: &mut egui::Ui, title: &str, note: &str, tokens: &Tokens) {
    ui.label(
        egui::RichText::new(title)
            .strong()
            .size(15.0)
            .color(tokens.text.strong),
    );
    if !note.is_empty() {
        ui.add_space(3.0);
        ui.label(
            egui::RichText::new(note)
                .size(11.0)
                .color(faint_color(ui.visuals().dark_mode)),
        );
    }
    ui.add_space(12.0);
}

fn render_general_page(ui: &mut egui::Ui, draft: &mut AgentJobDraft, tokens: &Tokens) {
    page_heading(
        ui,
        "常规",
        "填写作业名称、启用状态与说明；名称必填，类别留空时使用 [Uncategorized (Local)]。",
        tokens,
    );
    modal_field_label(ui, "名称", tokens);
    ui.add(
        egui::TextEdit::singleline(&mut draft.name)
            .desired_width(520.0)
            .hint_text("例如：每日备份"),
    );
    ui.add_space(10.0);
    ui.checkbox(&mut draft.enabled, "已启用");
    ui.add_space(10.0);
    modal_field_label(ui, "描述", tokens);
    ui.add(
        egui::TextEdit::multiline(&mut draft.description)
            .desired_width(560.0)
            .desired_rows(3)
            .hint_text("作业用途、维护窗口等"),
    );
    ui.add_space(10.0);
    modal_field_label(ui, "类别", tokens);
    ui.add(
        egui::TextEdit::singleline(&mut draft.category)
            .desired_width(420.0)
            .hint_text("[Uncategorized (Local)]"),
    );
    ui.add_space(10.0);
    modal_field_label(ui, "所有者", tokens);
    ui.add(
        egui::TextEdit::singleline(&mut draft.owner_login)
            .desired_width(420.0)
            .hint_text("留空表示当前登录"),
    );
    ui.add_space(12.0);
    ui.label(
        egui::RichText::new(format!(
            "步骤 {} 个 · 计划 {} 个 · 警报 {} 条",
            draft.steps.len(),
            draft.schedules.len(),
            draft.alerts.len()
        ))
        .size(11.0)
        .color(tokens.text.muted),
    );
}

fn render_steps_page(ui: &mut egui::Ui, state: &mut AgentJobDialogState, tokens: &Tokens) {
    let mut add = false;
    let mut delete = false;
    let mut move_up = false;
    let mut move_down = false;
    let mut clicked_step = None;
    let selected_index = state
        .selected_step
        .filter(|index| *index < state.draft.steps.len());
    let steps_len = state.draft.steps.len();
    let can_move_up = selected_index.is_some_and(|index| index > 0);
    let can_move_down = selected_index.is_some_and(|index| index + 1 < steps_len);
    let gap = 14.0;
    let left_width = LIST_PANE_WIDTH;
    let right_width =
        (ui.available_width() - left_width - LIST_PANE_MARGIN * 2.0 - 2.0 - gap).max(320.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        egui::Frame::new()
            .fill(tokens.surface.panel)
            .stroke(egui::Stroke::new(1.0, tokens.border.default))
            .corner_radius(8)
            .inner_margin(egui::Margin::same(LIST_PANE_MARGIN as i8))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(left_width);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("步骤")
                            .strong()
                            .size(13.0)
                            .color(tokens.text.strong),
                    );
                    ui.label(
                        egui::RichText::new(format!("{steps_len} 个"))
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ghost_button(ui, "添加步骤", true, tokens).clicked() {
                            add = true;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if ghost_button(ui, "删除步骤", selected_index.is_some(), tokens).clicked() {
                        delete = true;
                    }
                    if ghost_button(ui, "上移", can_move_up, tokens)
                        .on_hover_text("上移选中步骤；步骤按新顺序重新编号，起始步骤与跳转目标自动跟随")
                        .clicked()
                    {
                        move_up = true;
                    }
                    if ghost_button(ui, "下移", can_move_down, tokens)
                        .on_hover_text("下移选中步骤；步骤按新顺序重新编号，起始步骤与跳转目标自动跟随")
                        .clicked()
                    {
                        move_down = true;
                    }
                });
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(tokens.surface.canvas)
                    .stroke(egui::Stroke::new(1.0, tokens.border.default))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .id_salt("agent-job-steps-list")
                            .max_height(330.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if state.draft.steps.is_empty() {
                                    ui.add_space(16.0);
                                    ui.label(
                                        egui::RichText::new(
                                            "尚未添加步骤。作业可以只有计划而没有步骤，但执行前请至少添加一个步骤。",
                                        )
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                    );
                                    ui.add_space(16.0);
                                } else {
                                    for (index, step) in
                                        state.draft.steps.iter().enumerate()
                                    {
                                        if step_list_item(
                                            ui,
                                            step,
                                            selected_index == Some(index),
                                            tokens,
                                        )
                                        .clicked()
                                        {
                                            clicked_step = Some(index);
                                        }
                                        ui.add_space(4.0);
                                    }
                                }
                            });
                    });
                if steps_len > 0 {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new("起始步骤")
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                    ui.add_space(4.0);
                    let options: Vec<(i64, String)> = state
                        .draft
                        .steps
                        .iter()
                        .map(|step| (step.step_id, step.name.clone()))
                        .collect();
                    let selected = options
                        .iter()
                        .find(|(id, _)| *id == state.draft.start_step_id)
                        .map(|(id, name)| format!("{id} · {name}"))
                        .unwrap_or_else(|| "请选择起始步骤".into());
                    egui::ComboBox::from_id_salt("agent-job-start-step")
                        .selected_text(selected)
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for (id, name) in &options {
                                ui.selectable_value(
                                    &mut state.draft.start_step_id,
                                    *id,
                                    format!("{id} · {name}"),
                                );
                            }
                        });
                }
                });
            });

        ui.allocate_ui_with_layout(
            egui::vec2(right_width, 10.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(right_width);
                let Some(index) = selected_index else {
                    placeholder_panel(
                        ui,
                        "步骤属性",
                        "从左侧选择步骤查看和编辑属性；点击「添加步骤」创建新步骤。",
                        tokens,
                    );
                    return;
                };
                let step_id = state.draft.steps[index].step_id;
                let step_name = state.draft.steps[index].name.clone();
                ui.label(
                    egui::RichText::new(format!("步骤 {step_id}"))
                        .size(11.0)
                        .color(tokens.text.muted),
                );
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(if step_name.trim().is_empty() {
                        "未命名步骤"
                    } else {
                        step_name.trim()
                    })
                    .strong()
                    .size(15.0)
                    .color(tokens.text.strong),
                );
                ui.add_space(8.0);
                let mut next_step_page = state.step_page;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if segment_tab(
                        ui,
                        "基本",
                        state.step_page == AgentJobStepPage::General,
                        tokens,
                    )
                    .clicked()
                    {
                        next_step_page = AgentJobStepPage::General;
                    }
                    if segment_tab(
                        ui,
                        "高级",
                        state.step_page == AgentJobStepPage::Advanced,
                        tokens,
                    )
                    .clicked()
                    {
                        next_step_page = AgentJobStepPage::Advanced;
                    }
                });
                if next_step_page != state.step_page {
                    state.step_page = next_step_page;
                }
                let step_page = state.step_page;
                ui.add_space(8.0);
                let other_steps: Vec<(i64, String)> = state
                    .draft
                    .steps
                    .iter()
                    .enumerate()
                    .filter(|(other, _)| *other != index)
                    .map(|(_, step)| (step.step_id, step.name.clone()))
                    .collect();
                let step = &mut state.draft.steps[index];
                match step_page {
                    AgentJobStepPage::General => render_step_basic(ui, step, index, tokens),
                    AgentJobStepPage::Advanced => {
                        render_step_advanced(ui, step, index, &other_steps, tokens)
                    }
                }
            },
        );
    });

    if add {
        state.add_step();
    }
    if delete {
        state.delete_selected_step();
    }
    if move_up {
        state.move_selected_step_up();
    }
    if move_down {
        state.move_selected_step_down();
    }
    if let Some(index) = clicked_step
        && index < state.draft.steps.len()
    {
        state.selected_step = Some(index);
        state.step_page = AgentJobStepPage::General;
    }
    if state
        .selected_step
        .is_some_and(|index| index >= state.draft.steps.len())
    {
        state.selected_step = (!state.draft.steps.is_empty()).then_some(0);
    }
}

fn render_step_basic(
    ui: &mut egui::Ui,
    step: &mut AgentJobStepDraft,
    index: usize,
    tokens: &Tokens,
) {
    section_card(ui, Some("基本属性"), tokens, |ui| {
        field_row(ui, "步骤名称", tokens, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut step.name)
                    .desired_width(360.0)
                    .hint_text("例如：备份数据库"),
            );
        });
        ui.add_space(6.0);
        field_row(ui, "类型", tokens, |ui| {
            egui::ComboBox::from_id_salt(("agent-step-subsystem", index))
                .selected_text(subsystem_label(&step.subsystem))
                .width(260.0)
                .show_ui(ui, |ui| {
                    for (value, label) in STEP_SUBSYSTEMS {
                        ui.selectable_value(&mut step.subsystem, value.to_string(), label);
                    }
                });
        });
        ui.add_space(6.0);
        field_row(ui, "数据库", tokens, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut step.database_name)
                    .desired_width(260.0)
                    .hint_text("master"),
            );
        });
        ui.add_space(6.0);
        field_row(ui, "运行身份（代理）", tokens, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut step.proxy_name)
                    .desired_width(340.0)
                    .hint_text("留空使用 SQL Server Agent 服务账号"),
            );
        });
        ui.add_space(6.0);
        field_row(ui, "数据库用户名", tokens, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut step.database_user_name)
                    .desired_width(260.0)
                    .hint_text("可选"),
            );
        });
    });
    ui.add_space(8.0);
    section_card(ui, Some("命令"), tokens, |ui| {
        ui.add(
            egui::TextEdit::multiline(&mut step.command)
                .font(egui::TextStyle::Monospace)
                .desired_width(f32::INFINITY)
                .desired_rows(7)
                .hint_text("例如：BACKUP DATABASE [app] TO DISK = N'C:\\backup\\app.bak'"),
        );
    });
}

fn render_step_advanced(
    ui: &mut egui::Ui,
    step: &mut AgentJobStepDraft,
    index: usize,
    other_steps: &[(i64, String)],
    tokens: &Tokens,
) {
    section_card(ui, Some("完成后的操作"), tokens, |ui| {
        let previous_success = step.on_success_action;
        field_row(ui, "成功时操作", tokens, |ui| {
            step_action_combo(
                ui,
                ("agent-step-success", index),
                &mut step.on_success_action,
            );
        });
        if step.on_success_action == 4 {
            if previous_success != 4
                && !other_steps
                    .iter()
                    .any(|(id, _)| *id == step.on_success_step_id)
            {
                step.on_success_step_id = other_steps.first().map(|(id, _)| *id).unwrap_or(0);
            }
            ui.add_space(6.0);
            field_row(ui, "成功时转到步骤", tokens, |ui| {
                step_target_combo(
                    ui,
                    ("agent-step-success-target", index),
                    &mut step.on_success_step_id,
                    other_steps,
                );
            });
        }
        ui.add_space(8.0);
        let previous_fail = step.on_fail_action;
        field_row(ui, "失败时操作", tokens, |ui| {
            step_action_combo(ui, ("agent-step-fail", index), &mut step.on_fail_action);
        });
        if step.on_fail_action == 4 {
            if previous_fail != 4
                && !other_steps
                    .iter()
                    .any(|(id, _)| *id == step.on_fail_step_id)
            {
                step.on_fail_step_id = other_steps.first().map(|(id, _)| *id).unwrap_or(0);
            }
            ui.add_space(6.0);
            field_row(ui, "失败时转到步骤", tokens, |ui| {
                step_target_combo(
                    ui,
                    ("agent-step-fail-target", index),
                    &mut step.on_fail_step_id,
                    other_steps,
                );
            });
        }
    });
    ui.add_space(8.0);
    section_card(ui, Some("重试与优先级"), tokens, |ui| {
        field_row(ui, "重试次数", tokens, |ui| {
            ui.add(egui::DragValue::new(&mut step.retry_attempts).range(0..=999));
        });
        ui.add_space(6.0);
        field_row(ui, "重试间隔（分钟）", tokens, |ui| {
            ui.add(egui::DragValue::new(&mut step.retry_interval).range(0..=999));
        });
        ui.add_space(6.0);
        field_row(ui, "操作系统运行优先级", tokens, |ui| {
            ui.add(egui::DragValue::new(&mut step.os_run_priority).range(-20..=20));
        });
        ui.add_space(6.0);
        field_row(ui, "命令执行成功代码", tokens, |ui| {
            ui.add(egui::DragValue::new(&mut step.cmdexec_success_code).range(0..=999));
        });
    });
    ui.add_space(8.0);
    section_card(ui, Some("输出与参数"), tokens, |ui| {
        field_row(ui, "输出文件", tokens, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut step.output_file_name)
                    .desired_width(360.0)
                    .hint_text("可选，例如 C:\\temp\\step.log"),
            );
        });
        ui.add_space(6.0);
        field_row(ui, "附加参数", tokens, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut step.additional_parameters)
                    .desired_width(360.0)
                    .hint_text("可选，传给子系统命令行的附加参数"),
            );
        });
    });
}

fn step_action_combo(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    value: &mut i64,
) {
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(step_action_label(*value))
        .width(240.0)
        .show_ui(ui, |ui| {
            for (action, label) in STEP_ACTIONS {
                ui.selectable_value(value, action, label);
            }
        });
}

fn step_target_combo(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    value: &mut i64,
    options: &[(i64, String)],
) {
    let selected = options
        .iter()
        .find(|(id, _)| *id == *value)
        .map(|(id, name)| format!("{id} · {name}"))
        .unwrap_or_else(|| "请选择步骤".into());
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(selected)
        .width(240.0)
        .show_ui(ui, |ui| {
            for (id, name) in options {
                ui.selectable_value(value, *id, format!("{id} · {name}"));
            }
        });
}

fn render_schedules_page(ui: &mut egui::Ui, state: &mut AgentJobDialogState, tokens: &Tokens) {
    let mut add = false;
    let mut delete = false;
    let mut clicked_schedule = None;
    let selected_index = state
        .selected_schedule
        .filter(|index| *index < state.draft.schedules.len());
    let schedules_len = state.draft.schedules.len();
    let gap = 14.0;
    let left_width = LIST_PANE_WIDTH;
    let right_width =
        (ui.available_width() - left_width - LIST_PANE_MARGIN * 2.0 - 2.0 - gap).max(320.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        egui::Frame::new()
            .fill(tokens.surface.panel)
            .stroke(egui::Stroke::new(1.0, tokens.border.default))
            .corner_radius(8)
            .inner_margin(egui::Margin::same(LIST_PANE_MARGIN as i8))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(left_width);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("计划")
                                .strong()
                                .size(13.0)
                                .color(tokens.text.strong),
                        );
                        ui.label(
                            egui::RichText::new(format!("{schedules_len} 个"))
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ghost_button(ui, "添加计划", true, tokens).clicked() {
                                add = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if ghost_button(ui, "删除计划", selected_index.is_some(), tokens).clicked()
                        {
                            delete = true;
                        }
                    });
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(tokens.surface.canvas)
                        .stroke(egui::Stroke::new(1.0, tokens.border.default))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical()
                                .id_salt("agent-job-schedules-list")
                                .max_height(396.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if state.draft.schedules.is_empty() {
                                        ui.add_space(16.0);
                                        ui.label(
                                            egui::RichText::new(
                                                "此作业没有计划。可添加计划使作业按计划自动运行。",
                                            )
                                            .size(11.0)
                                            .color(tokens.text.muted),
                                        );
                                        ui.add_space(16.0);
                                    } else {
                                        for (index, schedule) in
                                            state.draft.schedules.iter().enumerate()
                                        {
                                            if schedule_list_item(
                                                ui,
                                                schedule,
                                                selected_index == Some(index),
                                                tokens,
                                            )
                                            .clicked()
                                            {
                                                clicked_schedule = Some(index);
                                            }
                                            ui.add_space(4.0);
                                        }
                                    }
                                });
                        });
                });
            });

        ui.allocate_ui_with_layout(
            egui::vec2(right_width, 10.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(right_width);
                let Some(index) = selected_index else {
                    placeholder_panel(
                        ui,
                        "计划属性",
                        "从左侧选择计划查看和编辑属性；点击「添加计划」创建计划。",
                        tokens,
                    );
                    return;
                };
                let schedule = &mut state.draft.schedules[index];
                egui::Frame::new()
                    .fill(mix_color(tokens.surface.panel, tokens.accent.default, 0.06))
                    .stroke(egui::Stroke::new(1.0, tokens.border.default))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let name = if schedule.name.trim().is_empty() {
                                "未命名计划"
                            } else {
                                schedule.name.trim()
                            };
                            ui.label(
                                egui::RichText::new(name)
                                    .strong()
                                    .size(15.0)
                                    .color(tokens.text.strong),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if schedule.enabled {
                                        ui.label(
                                            egui::RichText::new("已启用")
                                                .size(11.0)
                                                .color(tokens.status.success),
                                        );
                                    } else {
                                        ui.label(
                                            egui::RichText::new("已禁用")
                                                .size(11.0)
                                                .color(tokens.text.muted),
                                        );
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(format!("摘要：{}", schedule.summary()))
                                .size(11.5)
                                .color(tokens.text.default),
                        );
                    });
                ui.add_space(8.0);
                render_schedule_editor(ui, schedule, index, tokens);
            },
        );
    });

    if add {
        state.add_schedule();
    }
    if delete {
        state.delete_selected_schedule();
    }
    if let Some(index) = clicked_schedule
        && index < state.draft.schedules.len()
    {
        state.selected_schedule = Some(index);
    }
    if state
        .selected_schedule
        .is_some_and(|index| index >= state.draft.schedules.len())
    {
        state.selected_schedule = (!state.draft.schedules.is_empty()).then_some(0);
    }
}

fn render_schedule_editor(
    ui: &mut egui::Ui,
    schedule: &mut AgentJobScheduleDraft,
    index: usize,
    tokens: &Tokens,
) {
    section_card(ui, Some("基本信息"), tokens, |ui| {
        field_row(ui, "计划名称", tokens, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut schedule.name)
                    .desired_width(300.0)
                    .hint_text("例如：每日备份计划"),
            );
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(FIELD_LABEL_WIDTH + 10.0);
            ui.checkbox(&mut schedule.enabled, "已启用");
        });
        ui.add_space(6.0);
        field_row(ui, "安排方式", tokens, |ui| {
            let mut one_time = schedule.is_one_time();
            ui.horizontal(|ui| {
                ui.radio_value(&mut one_time, false, "重复执行");
                ui.add_space(12.0);
                ui.radio_value(&mut one_time, true, "一次性");
            });
            if one_time != schedule.is_one_time() {
                schedule.set_one_time(one_time);
            }
        });
    });

    if schedule.is_one_time() {
        ui.add_space(8.0);
        section_card(ui, Some("一次性执行"), tokens, |ui| {
            field_row(ui, "发生日期", tokens, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut schedule.active_start_date)
                        .desired_width(120.0)
                        .hint_text("YYYYMMDD"),
                );
            });
            ui.add_space(6.0);
            field_row(ui, "发生时间", tokens, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut schedule.active_start_time)
                        .desired_width(104.0)
                        .hint_text("HHMMSS"),
                );
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "日期格式 YYYYMMDD（例如 20261221），时间格式 HHMMSS（例如 020000 表示 02:00:00）。",
                )
                .size(10.5)
                .color(tokens.text.muted),
            );
        });
        return;
    }

    ui.add_space(8.0);
    section_card(ui, Some("重复频率"), tokens, |ui| {
        field_row(ui, "计划类型", tokens, |ui| {
            let selected = schedule_freq_label(schedule.freq_type);
            let mut chosen = schedule.freq_type;
            egui::ComboBox::from_id_salt(("agent-schedule-freq-type", index))
                .selected_text(selected)
                .width(240.0)
                .show_ui(ui, |ui| {
                    for (value, label) in SCHEDULE_FREQ_TYPES {
                        if value != 1 {
                            ui.selectable_value(&mut chosen, value, label);
                        }
                    }
                });
            if chosen != schedule.freq_type {
                schedule.set_freq_type(chosen);
            }
        });
        ui.add_space(6.0);
        match schedule.freq_type {
            4 => {
                field_row(ui, "每天间隔（天）", tokens, |ui| {
                    ui.add(egui::DragValue::new(&mut schedule.freq_interval).range(1..=365));
                });
            }
            8 => {
                field_row_top(ui, "星期", tokens, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (bit, label) in WEEKDAYS {
                            let mut selected = schedule.freq_interval & bit != 0;
                            if ui.checkbox(&mut selected, label).changed() {
                                if selected {
                                    schedule.freq_interval |= bit;
                                } else {
                                    schedule.freq_interval &= !bit;
                                }
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                field_row(ui, "反复出现（周）", tokens, |ui| {
                    ui.add(
                        egui::DragValue::new(&mut schedule.freq_recurrence_factor).range(1..=999),
                    );
                });
            }
            16 => {
                field_row(ui, "每月第（日）", tokens, |ui| {
                    ui.add(egui::DragValue::new(&mut schedule.freq_interval).range(1..=31));
                });
                ui.add_space(6.0);
                field_row(ui, "反复出现（月）", tokens, |ui| {
                    ui.add(
                        egui::DragValue::new(&mut schedule.freq_recurrence_factor).range(1..=999),
                    );
                });
            }
            32 => {
                field_row(ui, "每月", tokens, |ui| {
                    let relative_label = MONTH_RELATIVE_INTERVALS
                        .iter()
                        .find(|(value, _)| *value == schedule.freq_relative_interval)
                        .map(|(_, label)| *label)
                        .unwrap_or("第一个");
                    egui::ComboBox::from_id_salt(("agent-schedule-relative", index))
                        .selected_text(relative_label)
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            for (value, label) in MONTH_RELATIVE_INTERVALS {
                                ui.selectable_value(
                                    &mut schedule.freq_relative_interval,
                                    value,
                                    label,
                                );
                            }
                        });
                    ui.add_space(6.0);
                    let target_label = month_relative_target_label(schedule.freq_interval);
                    egui::ComboBox::from_id_salt(("agent-schedule-relative-target", index))
                        .selected_text(target_label)
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            for (weekday_index, (_, label)) in WEEKDAYS.iter().enumerate() {
                                ui.selectable_value(
                                    &mut schedule.freq_interval,
                                    (weekday_index + 1) as i64,
                                    *label,
                                );
                            }
                            ui.selectable_value(&mut schedule.freq_interval, 8, "日");
                            ui.selectable_value(&mut schedule.freq_interval, 9, "工作日");
                            ui.selectable_value(&mut schedule.freq_interval, 10, "周末");
                        });
                });
                ui.add_space(6.0);
                field_row(ui, "反复出现（月）", tokens, |ui| {
                    ui.add(
                        egui::DragValue::new(&mut schedule.freq_recurrence_factor).range(1..=999),
                    );
                });
            }
            64 | 128 => {
                ui.label(
                    egui::RichText::new(
                        "该类型在 SQL Server Agent 启动或 CPU 空闲时触发，不需要日期范围与每日频率。",
                    )
                    .size(11.0)
                    .color(tokens.text.muted),
                );
            }
            _ => {}
        }
    });

    if matches!(schedule.freq_type, 4 | 8 | 16 | 32) {
        ui.add_space(8.0);
        section_card(ui, Some("每日频率"), tokens, |ui| {
            field_row(ui, "频率", tokens, |ui| {
                let subday_label = SCHEDULE_SUBDAY_TYPES
                    .iter()
                    .find(|(value, _)| *value == schedule.freq_subday_type)
                    .map(|(_, label)| *label)
                    .unwrap_or("只在指定时间一次");
                egui::ComboBox::from_id_salt(("agent-schedule-subday", index))
                    .selected_text(subday_label)
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for (value, label) in SCHEDULE_SUBDAY_TYPES {
                            if ui
                                .selectable_value(&mut schedule.freq_subday_type, value, label)
                                .changed()
                                && value == 1
                            {
                                schedule.freq_subday_interval = 0;
                            }
                        }
                    });
            });
            ui.add_space(6.0);
            if schedule.freq_subday_type == 1 {
                field_row(ui, "执行时间", tokens, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut schedule.active_start_time)
                            .desired_width(104.0)
                            .hint_text("HHMMSS"),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("HHMMSS，例如 020000 表示 02:00:00")
                            .size(10.5)
                            .color(tokens.text.muted),
                    );
                });
            } else {
                field_row(ui, "间隔", tokens, |ui| {
                    ui.add(egui::DragValue::new(&mut schedule.freq_subday_interval).range(1..=999));
                    ui.add_space(4.0);
                    let unit = match schedule.freq_subday_type {
                        2 => "秒",
                        4 => "分钟",
                        8 => "小时",
                        _ => "",
                    };
                    ui.label(
                        egui::RichText::new(unit)
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                });
                ui.add_space(6.0);
                field_row(ui, "开始时间", tokens, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut schedule.active_start_time)
                            .desired_width(104.0)
                            .hint_text("HHMMSS"),
                    );
                });
                ui.add_space(6.0);
                field_row(ui, "结束时间", tokens, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut schedule.active_end_time)
                            .desired_width(104.0)
                            .hint_text("HHMMSS"),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("结束时间必须晚于开始时间")
                            .size(10.5)
                            .color(tokens.text.muted),
                    );
                });
            }
        });

        ui.add_space(8.0);
        section_card(ui, Some("持续时间"), tokens, |ui| {
            field_row(ui, "开始日期", tokens, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut schedule.active_start_date)
                        .desired_width(120.0)
                        .hint_text("YYYYMMDD"),
                );
            });
            ui.add_space(6.0);
            let no_end_before = schedule.active_end_date.trim() == "99991231";
            let mut no_end = no_end_before;
            field_row(ui, "结束日期", tokens, |ui| {
                ui.add_enabled(
                    !no_end,
                    egui::TextEdit::singleline(&mut schedule.active_end_date)
                        .desired_width(120.0)
                        .hint_text("YYYYMMDD"),
                );
                ui.add_space(10.0);
                ui.checkbox(&mut no_end, "无结束日期");
            });
            if no_end != no_end_before {
                if no_end {
                    schedule.active_end_date = "99991231".into();
                } else if schedule.active_end_date.trim() == "99991231" {
                    schedule.active_end_date = schedule.active_start_date.clone();
                }
            }
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("日期格式 YYYYMMDD；勾选「无结束日期」时使用 99991231。")
                    .size(10.5)
                    .color(tokens.text.muted),
            );
        });
    }
}

fn render_alerts_page(ui: &mut egui::Ui, draft: &AgentJobDraft, tokens: &Tokens) {
    page_heading(
        ui,
        "警报",
        "只读展示已关联到此作业的 SQL Server Agent 警报；新增或修改警报请在 SSMS 的 SQL Server Agent 警报中完成。",
        tokens,
    );
    if draft.alerts.is_empty() {
        placeholder_panel(
            ui,
            "暂无关联警报",
            "此作业没有关联的警报。本窗口仅支持查看已关联警报；新增或修改警报请在 SSMS 的 SQL Server Agent 警报中完成。",
            tokens,
        );
    } else {
        section_card(ui, Some("已关联警报"), tokens, |ui| {
            for alert in &draft.alerts {
                ui.label(
                    egui::RichText::new(alert.summary())
                        .size(12.0)
                        .color(tokens.text.default),
                );
                ui.add_space(3.0);
            }
        });
    }
}

fn notify_level_label(level: i64) -> String {
    NOTIFY_LEVELS
        .iter()
        .find(|(value, _)| *value == level)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| format!("级别 {level}"))
}

fn delete_level_label(level: i64) -> String {
    DELETE_LEVELS
        .iter()
        .find(|(value, _)| *value == level)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| format!("级别 {level}"))
}

fn render_notifications_page(ui: &mut egui::Ui, draft: &mut AgentJobDraft, tokens: &Tokens) {
    page_heading(
        ui,
        "通知",
        "选择作业完成时是否写入事件日志、发送通知或自动删除作业；启用邮件 / 寻呼 / 网络发送时必须填写操作员名称。",
        tokens,
    );
    section_card(ui, Some("日志与通知"), tokens, |ui| {
        field_row(ui, "写入 Windows 应用程序事件日志", tokens, |ui| {
            egui::ComboBox::from_id_salt("agent-job-notify-eventlog")
                .selected_text(notify_level_label(draft.notify_level_eventlog))
                .width(240.0)
                .show_ui(ui, |ui| {
                    for (value, label) in NOTIFY_LEVELS {
                        ui.selectable_value(&mut draft.notify_level_eventlog, value, label);
                    }
                });
        });
        ui.add_space(8.0);
        render_notification_channel(
            ui,
            tokens,
            "agent-job-notify-email",
            "电子邮件",
            &mut draft.notify_level_email,
            &mut draft.notify_email_operator,
        );
        ui.add_space(8.0);
        render_notification_channel(
            ui,
            tokens,
            "agent-job-notify-page",
            "寻呼",
            &mut draft.notify_level_page,
            &mut draft.notify_page_operator,
        );
        ui.add_space(8.0);
        render_notification_channel(
            ui,
            tokens,
            "agent-job-notify-netsend",
            "网络发送",
            &mut draft.notify_level_netsend,
            &mut draft.notify_netsend_operator,
        );
    });
    ui.add_space(8.0);
    section_card(ui, Some("自动删除"), tokens, |ui| {
        field_row(ui, "作业完成时自动删除", tokens, |ui| {
            egui::ComboBox::from_id_salt("agent-job-delete-level")
                .selected_text(delete_level_label(draft.delete_level))
                .width(240.0)
                .show_ui(ui, |ui| {
                    for (value, label) in DELETE_LEVELS {
                        ui.selectable_value(&mut draft.delete_level, value, label);
                    }
                });
        });
    });
}

fn render_notification_channel(
    ui: &mut egui::Ui,
    tokens: &Tokens,
    id_salt: &str,
    label: &str,
    level: &mut i64,
    operator: &mut String,
) {
    let mut enabled = *level > 0;
    if ui.checkbox(&mut enabled, label).changed() {
        if enabled {
            if *level == 0 {
                *level = 2;
            }
        } else {
            *level = 0;
        }
    }
    if *level > 0 {
        ui.horizontal(|ui| {
            ui.add_space(FIELD_LABEL_WIDTH + 10.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                egui::RichText::new("操作员")
                    .size(11.0)
                    .color(tokens.text.muted),
            );
            ui.add(
                egui::TextEdit::singleline(operator)
                    .desired_width(180.0)
                    .hint_text("操作员名称"),
            );
            ui.label(
                egui::RichText::new("通知时机")
                    .size(11.0)
                    .color(tokens.text.muted),
            );
            egui::ComboBox::from_id_salt(id_salt)
                .selected_text(notify_level_label(*level))
                .width(180.0)
                .show_ui(ui, |ui| {
                    for (value, label) in NOTIFY_LEVELS {
                        if value > 0 {
                            ui.selectable_value(level, value, label);
                        }
                    }
                });
        });
    }
}

fn render_targets_page(ui: &mut egui::Ui, state: &mut AgentJobDialogState, tokens: &Tokens) {
    page_heading(
        ui,
        "目标",
        "指定作业在本地服务器还是多台目标服务器（MSX）上运行；多服务器模式至少需要一个非空且不重复的服务器名称。",
        tokens,
    );
    ui.horizontal(|ui| {
        ui.radio_value(&mut state.draft.multi_server, false, "目标为本地服务器");
        ui.add_space(12.0);
        ui.radio_value(
            &mut state.draft.multi_server,
            true,
            "目标为多台服务器（MSX）",
        );
    });
    ui.add_space(10.0);
    if !state.draft.multi_server {
        placeholder_panel(
            ui,
            "本地服务器",
            "作业将在本地服务器 (local) 上运行。",
            tokens,
        );
        return;
    }
    let mut remove = None;
    section_card(ui, Some("目标服务器"), tokens, |ui| {
        if state.draft.targets.is_empty() {
            ui.label(
                egui::RichText::new("尚未添加目标服务器。")
                    .size(11.0)
                    .color(tokens.text.muted),
            );
        }
        for (index, target) in state.draft.targets.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("{}. {target}", index + 1))
                        .size(12.0)
                        .color(tokens.text.default),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ghost_button(ui, "移除", true, tokens).clicked() {
                        remove = Some(index);
                    }
                });
            });
            ui.add_space(2.0);
        }
    });
    if let Some(index) = remove
        && index < state.draft.targets.len()
    {
        state.draft.targets.remove(index);
    }
    ui.add_space(8.0);
    let can_add = !state.target_input.trim().is_empty();
    let mut add_target = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.add(
            egui::TextEdit::singleline(&mut state.target_input)
                .desired_width(260.0)
                .hint_text("服务器名称"),
        );
        if ghost_button(ui, "添加目标", can_add, tokens).clicked() {
            add_target = true;
        }
    });
    if add_target {
        let value = state.target_input.trim().to_string();
        if !value.is_empty() {
            state.draft.targets.push(value);
            state.target_input.clear();
        }
    }
}

fn accent_button(ui: &mut egui::Ui, label: &str, enabled: bool, tokens: &Tokens) -> egui::Response {
    let button = egui::Button::new(
        egui::RichText::new(label)
            .strong()
            .color(tokens.text.on_accent),
    )
    .fill(tokens.accent.active)
    .stroke(egui::Stroke::NONE)
    .corner_radius(7);
    ui.add_enabled(enabled, button)
}

fn ghost_button(ui: &mut egui::Ui, label: &str, enabled: bool, tokens: &Tokens) -> egui::Response {
    let font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), tokens.text.default);
    let width = (galley.size().x + 14.0).max(32.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 24.0), sense);
    let hovered = enabled && (response.hovered() || response.has_focus());
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, 5.0, tokens.surface.raised);
    }
    let color = if !enabled {
        mix_color(tokens.text.muted, tokens.surface.panel, 0.35)
    } else if hovered {
        tokens.text.strong
    } else {
        tokens.text.default
    };
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        color,
    );
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response
}

fn segment_tab(ui: &mut egui::Ui, label: &str, active: bool, tokens: &Tokens) -> egui::Response {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), tokens.text.default);
    let width = (galley.size().x + 22.0).max(56.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 6.0, tokens.surface.raised);
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(rect.left() + 8.0, rect.bottom() - 2.0),
                egui::vec2((rect.width() - 16.0).max(0.0), 2.0),
            ),
            1.0,
            tokens.accent.default,
        );
    } else if hovered {
        painter.rect_filled(rect, 6.0, tokens.surface.panel);
    }
    let color = if active {
        tokens.accent.default
    } else if hovered {
        tokens.text.default
    } else {
        tokens.text.muted
    };
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        color,
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    response
}

fn section_card(
    ui: &mut egui::Ui,
    title: Option<&str>,
    tokens: &Tokens,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(tokens.surface.panel)
        .stroke(egui::Stroke::new(1.0, tokens.border.default))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(title) = title {
                ui.label(
                    egui::RichText::new(title)
                        .strong()
                        .size(12.0)
                        .color(tokens.text.strong),
                );
                ui.add_space(8.0);
            }
            add_contents(ui);
        });
}

fn field_row(
    ui: &mut egui::Ui,
    label: &str,
    tokens: &Tokens,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_sized(
            [FIELD_LABEL_WIDTH, 24.0],
            egui::Label::new(
                egui::RichText::new(label)
                    .size(11.5)
                    .color(tokens.text.muted),
            ),
        );
        add_control(ui);
    });
}

fn field_row_top(
    ui: &mut egui::Ui,
    label: &str,
    tokens: &Tokens,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_sized(
            [FIELD_LABEL_WIDTH, 24.0],
            egui::Label::new(
                egui::RichText::new(label)
                    .size(11.5)
                    .color(tokens.text.muted),
            ),
        );
        add_control(ui);
    });
}

fn placeholder_panel(ui: &mut egui::Ui, title: &str, note: &str, tokens: &Tokens) {
    egui::Frame::new()
        .fill(tokens.surface.panel)
        .stroke(egui::Stroke::new(1.0, tokens.border.default))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(title)
                    .strong()
                    .size(13.0)
                    .color(tokens.text.strong),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(note)
                    .size(11.0)
                    .color(tokens.text.muted),
            );
        });
}

fn step_list_item(
    ui: &mut egui::Ui,
    step: &AgentJobStepDraft,
    selected: bool,
    tokens: &Tokens,
) -> egui::Response {
    let width = ui.available_width().max(120.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 48.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let fill = if selected {
        mix_color(tokens.surface.panel, tokens.accent.default, 0.16)
    } else if hovered {
        tokens.surface.raised
    } else {
        tokens.surface.panel
    };
    painter.rect_filled(rect, 6.0, fill);
    painter.rect_stroke(
        rect,
        6.0,
        egui::Stroke::new(
            1.0,
            if selected {
                mix_color(tokens.border.default, tokens.accent.default, 0.45)
            } else {
                tokens.border.default
            },
        ),
        egui::StrokeKind::Inside,
    );
    if selected {
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())),
            1.0,
            tokens.accent.default,
        );
    }
    let top_line = format!("{} · {}", step.step_id, step.name);
    paint_elided(
        painter,
        egui::pos2(rect.left() + 10.0, rect.top() + 7.0),
        &top_line,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        if selected || hovered {
            tokens.text.strong
        } else {
            tokens.text.default
        },
        (width - 20.0).max(20.0),
    );
    let second_line = format!(
        "{} · 成功：{} · 失败：{}",
        step.subsystem,
        step_action_label(step.on_success_action),
        step_action_label(step.on_fail_action)
    );
    paint_elided(
        painter,
        egui::pos2(rect.left() + 10.0, rect.top() + 26.0),
        &second_line,
        egui::FontId::new(10.0, egui::FontFamily::Proportional),
        tokens.text.muted,
        (width - 20.0).max(20.0),
    );
    let command_preview = step
        .command
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .take(80)
        .collect::<String>();
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!("步骤 {} {}", step.step_id, step.name),
        )
    });
    if command_preview.is_empty() {
        response.on_hover_text("（无命令）")
    } else {
        response.on_hover_text(format!("命令：{command_preview}"))
    }
}

fn schedule_list_item(
    ui: &mut egui::Ui,
    schedule: &AgentJobScheduleDraft,
    selected: bool,
    tokens: &Tokens,
) -> egui::Response {
    let width = ui.available_width().max(120.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 54.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let fill = if selected {
        mix_color(tokens.surface.panel, tokens.accent.default, 0.16)
    } else if hovered {
        tokens.surface.raised
    } else {
        tokens.surface.panel
    };
    painter.rect_filled(rect, 6.0, fill);
    painter.rect_stroke(
        rect,
        6.0,
        egui::Stroke::new(
            1.0,
            if selected {
                mix_color(tokens.border.default, tokens.accent.default, 0.45)
            } else {
                tokens.border.default
            },
        ),
        egui::StrokeKind::Inside,
    );
    if selected {
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())),
            1.0,
            tokens.accent.default,
        );
    }
    painter.circle_filled(
        egui::pos2(rect.right() - 12.0, rect.top() + 15.0),
        3.0,
        if schedule.enabled {
            tokens.status.success
        } else {
            tokens.text.muted
        },
    );
    paint_elided(
        painter,
        egui::pos2(rect.left() + 10.0, rect.top() + 7.0),
        if schedule.name.trim().is_empty() {
            "未命名计划"
        } else {
            schedule.name.trim()
        },
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        if selected || hovered {
            tokens.text.strong
        } else {
            tokens.text.default
        },
        (width - 34.0).max(20.0),
    );
    let summary = schedule.summary();
    paint_elided(
        painter,
        egui::pos2(rect.left() + 10.0, rect.top() + 28.0),
        &summary,
        egui::FontId::new(10.0, egui::FontFamily::Proportional),
        tokens.text.muted,
        (width - 20.0).max(20.0),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!(
                "{} {}",
                schedule.name,
                if schedule.enabled {
                    "已启用"
                } else {
                    "已禁用"
                }
            ),
        )
    });
    response.on_hover_text(if summary.is_empty() {
        "计划".to_string()
    } else {
        summary
    })
}
