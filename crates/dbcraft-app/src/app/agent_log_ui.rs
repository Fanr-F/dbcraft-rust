//! SQL Server Agent 作业日志查看模态窗口。

use super::*;

const LOG_DIALOG_WIDTH: f32 = 1020.0;
const LOG_LIST_HEIGHT: f32 = 404.0;
const LOG_TIME_WIDTH: f32 = 146.0;
const LOG_DURATION_WIDTH: f32 = 78.0;
const LOG_JOB_WIDTH: f32 = 150.0;
const LOG_STEP_WIDTH: f32 = 164.0;
const LOG_STATUS_WIDTH: f32 = 56.0;
const LOG_MESSAGE_WIDTH: f32 = 300.0;

impl DbCraftApp {
    pub(super) fn open_agent_log_dialog(&mut self, connection_id: u64, job: Option<String>) {
        let Some(profile) = self.connections.get(connection_id) else {
            return;
        };
        if profile.kind != ConnectionKind::Mssql {
            self.status = "SQL Server Agent 仅适用于 MSSQL 连接".into();
            return;
        }
        let mut state = AgentLogDialogState::new(connection_id, job);
        self.reload_agent_log_dialog(&mut state);
        if let Some(job) = &state.job {
            self.status = format!("已打开作业日志 · {job}");
        } else {
            self.status = "已打开 SQL Server Agent 作业日志".into();
        }
        self.agent_log_dialog = Some(state);
    }

    fn reload_agent_log_dialog(&self, state: &mut AgentLogDialogState) {
        let session = match self.connect_mssql_admin(state.connection_id) {
            Ok(session) => session,
            Err(error) => {
                state.error = Some(format!("读取作业日志失败：{error}"));
                state.ensure_selected_job_option();
                return;
            }
        };
        match session.execute(
            &mssql_agent_job_logs_sql(state.job.as_deref()),
            AGENT_LOG_LIMIT,
        ) {
            Ok(result) => {
                state.entries = parse_agent_job_logs(&result);
                state.error = None;
            }
            Err(error) => {
                state.error = Some(format!("读取作业日志失败：{error}"));
            }
        }
        match session.execute(mssql_agent_job_names_sql(), 10_000) {
            Ok(result) => {
                let mut jobs = parse_agent_job_names(&result);
                if let Some(selected) = state.job.as_deref()
                    && !jobs.iter().any(|name| name == selected)
                {
                    jobs.push(selected.to_string());
                    jobs.sort_by_key(|name| name.to_lowercase());
                }
                state.jobs = jobs;
            }
            Err(_) => state.ensure_selected_job_option(),
        }
    }

    pub(super) fn show_agent_log_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.agent_log_dialog.take() else {
            return;
        };
        let tokens = Tokens::of(ctx);
        let connection_name = self
            .connections
            .get(state.connection_id)
            .map(|profile| profile.name.clone())
            .unwrap_or_else(|| "未知连接".into());
        let subtitle = match &state.job {
            Some(job) => format!("{connection_name} · 作业「{job}」 · 最近 {AGENT_LOG_LIMIT} 条"),
            None => format!("{connection_name} · SQL Server Agent · 最近 {AGENT_LOG_LIMIT} 条"),
        };

        let mut close = false;
        let mut refresh = false;
        let mut job_choice: Option<Option<String>> = None;
        let modal_id = egui::Id::unique("agent-log-dialog");
        let response = egui::Modal::new(modal_id)
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(LOG_DIALOG_WIDTH);
                modal_header(ui, "作业日志", &subtitle, &tokens, &mut close);
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 14,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some(error) = &state.error {
                            modal_error(ui, error, &tokens);
                            ui.add_space(8.0);
                        }
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("作业筛选")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let input_id =
                                egui::Id::unique(("agent-log-job-filter", state.connection_id));
                            let input_focused = ui.memory(|memory| memory.has_focus(input_id));
                            let response = ui.add(
                                egui::TextEdit::singleline(&mut state.job_query)
                                    .id(input_id)
                                    .hint_text("全部作业（输入以筛选）")
                                    .desired_width(220.0),
                            );
                            let input_has_focus =
                                ui.memory(|memory| memory.has_focus(input_id));
                            let popup_id = response.id.with("popup");
                            let pointer_on_popup = ui
                                .ctx()
                                .memory(|memory| memory.area_rect(popup_id))
                                .is_some_and(|rect| {
                                    ui.ctx()
                                        .pointer_interact_pos()
                                        .is_some_and(|pos| rect.contains(pos))
                                        && ui.ctx().input(|input| {
                                            input.pointer.any_down() || input.pointer.any_released()
                                        })
                                });
                            if input_has_focus
                                || response.clicked()
                                || response.gained_focus()
                                || pointer_on_popup
                                || state.job_list_resizing
                            {
                                let query = state.job_query.trim().to_string();
                                let matches: Vec<String> = filter_job_names(&state.jobs, &query)
                                    .into_iter()
                                    .map(str::to_string)
                                    .collect();
                                let selected_job = state.job.clone();
                                let connection_id = state.connection_id;
                                let mut list_height = state.job_list_height.clamp(
                                    AGENT_LOG_JOB_LIST_MIN_HEIGHT,
                                    AGENT_LOG_JOB_LIST_MAX_HEIGHT,
                                );
                                let mut resizing = false;
                                let mut keep_focus = false;
                                // The modal and popup both use `Order::Foreground`. If the
                                // modal was moved to top after the popup closed, a reopened
                                // popup would render behind the modal and be unusable. Keep
                                // the popup as a sublayer so it is always placed directly
                                // above the modal.
                                ui.ctx().memory_mut(|memory| {
                                    memory.areas_mut().set_sublayer(
                                        egui::LayerId::new(
                                            egui::Order::Foreground,
                                            modal_id,
                                        ),
                                        egui::LayerId::new(
                                            egui::Order::Foreground,
                                            popup_id,
                                        ),
                                    );
                                });
                                egui::Popup::from_response(&response)
                                    .open(true)
                                    .gap(2.0)
                                    .width(240.0)
                                    .layout(egui::Layout::top_down_justified(egui::Align::Min))
                                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                    .show(|ui| {
                                        egui::ScrollArea::vertical()
                                            .id_salt(("agent-log-job-options", connection_id))
                                            .max_height(list_height)
                                            .show(ui, |ui| {
                                                if query.is_empty() {
                                                    if ui
                                                        .selectable_label(
                                                            selected_job.is_none(),
                                                            "全部作业",
                                                        )
                                                        .clicked()
                                                    {
                                                        job_choice = Some(None);
                                                        ui.close();
                                                    }
                                                    if !matches.is_empty() {
                                                        ui.separator();
                                                    }
                                                }
                                                for job in &matches {
                                                    let selected = selected_job.as_deref()
                                                        == Some(job.as_str());
                                                    if ui.selectable_label(selected, job).clicked()
                                                    {
                                                        job_choice = Some(Some(job.clone()));
                                                        ui.close();
                                                    }
                                                }
                                                if !query.is_empty() && matches.is_empty() {
                                                    ui.label(
                                                        egui::RichText::new("无匹配作业")
                                                            .size(11.0)
                                                            .color(tokens.text.muted),
                                                    );
                                                }
                                            });
                                        let (handle_rect, handle_response) = ui.allocate_exact_size(
                                            egui::vec2(ui.available_width(), 10.0),
                                            egui::Sense::drag(),
                                        );
                                        let dragging = handle_response.dragged();
                                        let hovered = handle_response.hovered();
                                        let delta = handle_response.drag_delta();
                                        handle_response.widget_info(|| {
                                            egui::WidgetInfo::labeled(
                                                egui::Role::Button,
                                                true,
                                                "调整作业列表高度",
                                            )
                                        });
                                        let _ = handle_response
                                            .on_hover_text("上下拖动调整显示的作业数量");
                                        if dragging {
                                            list_height = (list_height + delta.y).clamp(
                                                AGENT_LOG_JOB_LIST_MIN_HEIGHT,
                                                AGENT_LOG_JOB_LIST_MAX_HEIGHT,
                                            );
                                            keep_focus = true;
                                        }
                                        resizing = dragging;
                                        let active = hovered || dragging;
                                        if active {
                                            ui.ctx().set_cursor_icon(
                                                egui::CursorIcon::ResizeVertical,
                                            );
                                        }
                                        let color = if active {
                                            tokens.accent.default
                                        } else {
                                            tokens.border.default
                                        };
                                        let center = handle_rect.center();
                                        for offset in [-4.0f32, 0.0, 4.0] {
                                            ui.painter().circle_filled(
                                                egui::pos2(center.x + offset, center.y),
                                                1.2,
                                                color,
                                            );
                                        }
                                    });
                                state.job_list_height = list_height;
                                state.job_list_resizing = resizing;
                                if keep_focus {
                                    response.request_focus();
                                }
                            }
                            let enter = input_focused
                                && ui.input_mut(|input| {
                                    input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                });
                            if enter {
                                let query = state.job_query.trim().to_string();
                                if query.is_empty() {
                                    job_choice = Some(None);
                                    response.surrender_focus();
                                } else if let Some(job) = resolve_job_query(&state.jobs, &query) {
                                    job_choice = Some(Some(job));
                                    response.surrender_focus();
                                }
                            } else if response.lost_focus() && job_choice.is_none() {
                                state.job_query = state.job.clone().unwrap_or_default();
                            }
                            if job_choice.is_some() {
                                response.surrender_focus();
                            }
                            if ui
                                .small_button("全部")
                                .on_hover_text("显示全部作业日志")
                                .clicked()
                            {
                                job_choice = Some(None);
                            }
                            ui.label(
                                egui::RichText::new(format!("共 {} 条记录", state.entries.len()))
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(
                                            "来自 msdb.dbo.sysjobhistory，按运行时间倒序",
                                        )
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
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .id_salt(("agent-log-scroll", state.connection_id))
                                    .max_height(LOG_LIST_HEIGHT)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        if state.entries.is_empty() {
                                            ui.add_space(18.0);
                                            if state.error.is_none() {
                                                ui.vertical_centered(|ui| {
                                                    ui.label(
                                                        egui::RichText::new("暂无作业日志记录。")
                                                            .size(12.0)
                                                            .color(tokens.text.muted),
                                                    );
                                                });
                                                ui.add_space(18.0);
                                            }
                                            return;
                                        }
                                        egui::Grid::new(("agent-log-grid", state.connection_id))
                                            .num_columns(6)
                                            .striped(true)
                                            .spacing([14.0, 7.0])
                                            .min_col_width(0.0)
                                            .show(ui, |ui| {
                                                log_header_cell(
                                                    ui,
                                                    "运行时间",
                                                    LOG_TIME_WIDTH,
                                                    &tokens,
                                                );
                                                log_header_cell(
                                                    ui,
                                                    "持续时间",
                                                    LOG_DURATION_WIDTH,
                                                    &tokens,
                                                );
                                                log_header_cell(ui, "作业", LOG_JOB_WIDTH, &tokens);
                                                log_header_cell(
                                                    ui,
                                                    "步骤",
                                                    LOG_STEP_WIDTH,
                                                    &tokens,
                                                );
                                                log_header_cell(
                                                    ui,
                                                    "状态",
                                                    LOG_STATUS_WIDTH,
                                                    &tokens,
                                                );
                                                log_header_cell(
                                                    ui,
                                                    "消息",
                                                    LOG_MESSAGE_WIDTH,
                                                    &tokens,
                                                );
                                                ui.end_row();
                                                for entry in &state.entries {
                                                    let time = entry.time_label();
                                                    log_cell(
                                                        ui,
                                                        &time,
                                                        LOG_TIME_WIDTH,
                                                        &tokens,
                                                        tokens.text.default,
                                                        true,
                                                    );
                                                    let duration = entry.duration_label();
                                                    log_cell(
                                                        ui,
                                                        &duration,
                                                        LOG_DURATION_WIDTH,
                                                        &tokens,
                                                        if entry.run_duration > 0 {
                                                            tokens.text.default
                                                        } else {
                                                            tokens.text.muted
                                                        },
                                                        true,
                                                    );
                                                    log_cell(
                                                        ui,
                                                        &truncate_log_text(&entry.job_name, 22),
                                                        LOG_JOB_WIDTH,
                                                        &tokens,
                                                        tokens.text.default,
                                                        false,
                                                    )
                                                    .on_hover_text(&entry.job_name);
                                                    let step = entry.step_label();
                                                    log_cell(
                                                        ui,
                                                        &truncate_log_text(&step, 24),
                                                        LOG_STEP_WIDTH,
                                                        &tokens,
                                                        tokens.text.default,
                                                        false,
                                                    )
                                                    .on_hover_text(&step);
                                                    let status_color = match entry.run_status {
                                                        0 => tokens.status.danger,
                                                        1 => tokens.status.success,
                                                        2 | 3 => tokens.status.warning,
                                                        4 => tokens.accent.default,
                                                        _ => tokens.text.muted,
                                                    };
                                                    ui.add_sized(
                                                        [LOG_STATUS_WIDTH, 20.0],
                                                        egui::Label::new(
                                                            egui::RichText::new(
                                                                entry.status_label(),
                                                            )
                                                            .size(11.5)
                                                            .color(status_color),
                                                        ),
                                                    );
                                                    let message = entry
                                                        .message
                                                        .trim()
                                                        .replace(['\r', '\n'], " ");
                                                    let shown = truncate_log_text(&message, 46);
                                                    let response = log_cell(
                                                        ui,
                                                        &shown,
                                                        LOG_MESSAGE_WIDTH,
                                                        &tokens,
                                                        if message.is_empty() {
                                                            tokens.text.muted
                                                        } else {
                                                            tokens.text.default
                                                        },
                                                        false,
                                                    );
                                                    if shown != message && !message.is_empty() {
                                                        response.on_hover_text(&entry.message);
                                                    }
                                                    ui.end_row();
                                                }
                                            });
                                    });
                            });
                    });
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
                            if ui.button("刷新").clicked() {
                                refresh = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let button = egui::Button::new(
                                        egui::RichText::new("关闭")
                                            .strong()
                                            .color(tokens.text.on_accent),
                                    )
                                    .fill(tokens.accent.active)
                                    .stroke(egui::Stroke::NONE)
                                    .corner_radius(7);
                                    if ui.add(button).clicked() {
                                        close = true;
                                    }
                                },
                            );
                        });
                    });
            });
        if response.should_close() {
            close = true;
        }
        let mut filter_changed = false;
        if let Some(job) = job_choice {
            let previous = state.job.clone();
            state.set_job_filter(job);
            if state.job != previous {
                refresh = true;
                filter_changed = true;
            }
        }
        if refresh && !close {
            self.reload_agent_log_dialog(&mut state);
            if filter_changed {
                if let Some(job) = &state.job {
                    self.status = format!("已筛选作业日志 · {job}");
                } else {
                    self.status = "已显示全部作业日志".into();
                }
            }
        }
        if !close {
            self.agent_log_dialog = Some(state);
        }
    }
}

fn log_header_cell(ui: &mut egui::Ui, label: &str, width: f32, tokens: &Tokens) {
    ui.add_sized(
        [width, 20.0],
        egui::Label::new(
            egui::RichText::new(label)
                .strong()
                .size(11.0)
                .color(tokens.text.muted),
        ),
    );
}

fn log_cell(
    ui: &mut egui::Ui,
    text: &str,
    width: f32,
    tokens: &Tokens,
    color: egui::Color32,
    monospace: bool,
) -> egui::Response {
    let _ = tokens;
    let mut rich = egui::RichText::new(text).size(11.5).color(color);
    if monospace {
        rich = rich.monospace();
    }
    ui.add_sized(
        [width, 20.0],
        egui::Label::new(rich).truncate().selectable(false),
    )
}

fn truncate_log_text(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}
