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
        match self.load_agent_job_logs(state.connection_id, state.job.as_deref()) {
            Ok(entries) => {
                state.entries = entries;
                state.error = None;
            }
            Err(error) => {
                state.error = Some(format!("读取作业日志失败：{error}"));
            }
        }
    }

    fn load_agent_job_logs(
        &self,
        connection_id: u64,
        job: Option<&str>,
    ) -> Result<Vec<AgentJobLogEntry>, String> {
        let session = self.connect_mssql_admin(connection_id)?;
        let result = session
            .execute(&mssql_agent_job_logs_sql(job), AGENT_LOG_LIMIT)
            .map_err(|error| error.to_string())?;
        Ok(parse_agent_job_logs(&result))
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
        let response = egui::Modal::new(egui::Id::unique("agent-log-dialog"))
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
        if refresh && !close {
            self.reload_agent_log_dialog(&mut state);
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
