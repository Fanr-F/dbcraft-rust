//! Result rendering and modal/window UI helpers.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResultPane {
    Results,
    Responses,
    Plan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResultBodyMode {
    All,
    ResultSets,
    Responses,
}

pub(super) fn result_set_indices(results: &[ResultGrid]) -> Vec<usize> {
    results
        .iter()
        .enumerate()
        .filter(|(_, grid)| grid.has_columns())
        .map(|(index, _)| index)
        .collect()
}

pub(super) fn response_indices(results: &[ResultGrid]) -> Vec<usize> {
    // The response tab logs every executed statement, including statements
    // that also returned a result set shown under the Results tab.
    (0..results.len()).collect()
}

pub(super) fn is_script_tab(tab: &QueryTab) -> bool {
    tab.statement_total > 1 || tab.results.len() > 1
}

pub(super) const MIN_SCRIPT_RESULT_HEIGHT: f32 = 120.0;
pub(super) const MAX_SCRIPT_RESULT_HEIGHT: f32 = 1600.0;

pub(super) fn script_grid_height(rows: usize) -> f32 {
    (rows as f32 * 28.0 + 56.0).clamp(180.0, 460.0)
}

pub(super) fn script_card_height(tab: &QueryTab, result_index: usize, rows: usize) -> f32 {
    tab.result_heights
        .get(&result_index)
        .copied()
        .unwrap_or_else(|| script_grid_height(rows))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ScriptResizeEdge {
    Top,
    Bottom,
}

pub(super) fn draw_table_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let stroke = egui::Stroke::new(1.5, color);
    let inner = rect.shrink(3.0);
    painter.rect_stroke(inner, 3.0, stroke, egui::StrokeKind::Inside);
    painter.hline(inner.x_range(), inner.center().y, stroke);
    painter.vline(inner.center().x, inner.y_range(), stroke);
}

pub(super) fn render_result_running(ui: &mut egui::Ui, tokens: &Tokens) {
    let available = ui.available_rect_before_wrap();
    let rect = egui::Rect::from_min_size(
        available.min,
        egui::vec2(available.width(), available.height().max(200.0)),
    );
    let inner = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 10.0, rect.top() + 8.0),
        egui::pos2(rect.right() - 10.0, rect.bottom() - 10.0),
    );
    if inner.width() > 1.0 && inner.height() > 1.0 {
        ui.painter().rect_filled(
            inner,
            8.0,
            mix_color(tokens.surface.canvas, tokens.surface.overlay, 0.45),
        );
        ui.painter().rect_stroke(
            inner,
            8.0,
            egui::Stroke::new(1.0, tokens.border.strong),
            egui::StrokeKind::Inside,
        );
        let clip = ui.clip_rect().intersect(inner);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        child.set_clip_rect(clip);
        child.add_space((inner.height() * 0.28).max(24.0));
        child.add(egui::Spinner::new().size(18.0));
        child.add_space(8.0);
        child.label(
            egui::RichText::new("执行中…")
                .strong()
                .size(13.0)
                .color(tokens.text.default),
        );
        child.add_space(3.0);
        child.label(
            egui::RichText::new("正在等待数据库返回结果")
                .size(11.0)
                .color(tokens.text.muted),
        );
    }
    ui.allocate_rect(rect, egui::Sense::hover());
}

pub(super) fn render_grid_empty_state(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    icon_table: bool,
    tokens: &Tokens,
) {
    let available = ui.available_rect_before_wrap();
    let rect = egui::Rect::from_min_size(
        available.min,
        egui::vec2(available.width(), available.height().max(160.0)),
    );
    let inner = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 10.0, rect.top() + 8.0),
        egui::pos2(rect.right() - 10.0, rect.bottom() - 10.0),
    );
    if inner.width() > 1.0 && inner.height() > 1.0 {
        ui.painter().rect_filled(
            inner,
            8.0,
            mix_color(tokens.surface.canvas, tokens.surface.overlay, 0.45),
        );
        ui.painter().rect_stroke(
            inner,
            8.0,
            egui::Stroke::new(1.0, tokens.border.strong),
            egui::StrokeKind::Inside,
        );
        let clip = ui.clip_rect().intersect(inner);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        child.set_clip_rect(clip);
        child.add_space((inner.height() * 0.32).max(20.0));
        if icon_table {
            let (icon_rect, _) = child
                .allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
            draw_table_icon(child.painter(), icon_rect, tokens.text.muted);
            child.add_space(6.0);
        }
        child.label(
            egui::RichText::new(title)
                .strong()
                .size(12.0)
                .color(tokens.text.muted),
        );
        if !subtitle.is_empty() {
            child.add_space(4.0);
            child.label(
                egui::RichText::new(subtitle)
                    .size(11.0)
                    .color(tokens.text.muted),
            );
        }
    }
    ui.allocate_rect(rect, egui::Sense::hover());
}

pub(super) fn render_result_body(
    ui: &mut egui::Ui,
    tab: &mut QueryTab,
    tokens: &Tokens,
    export: &mut Option<ResultExportDraft>,
    activated_cell: &mut Option<(String, DbValue)>,
    sort_request: &mut Option<(usize, String, bool)>,
    mode: ResultBodyMode,
    results_pane_height: &mut f32,
    current_results_height: f32,
) {
    if tab.job.is_some() {
        render_result_running(ui, tokens);
        return;
    }

    let script = is_script_tab(tab);
    if !script && let Some(error) = &tab.error {
        render_result_error(ui, error, tokens);
    }

    if mode == ResultBodyMode::Responses {
        render_response_body(ui, tab, tokens);
        return;
    }

    let export_context = ResultExportContext::from_tab(tab);
    if mode == ResultBodyMode::All {
        render_generic_results(
            ui,
            tab,
            tokens,
            &export_context,
            export,
            activated_cell,
            sort_request,
        );
        return;
    }

    if !script {
        if tab.results.is_empty() {
            if tab.error.is_none() {
                render_grid_empty_state(
                    ui,
                    "还没有结果",
                    "连接 SQLite 后执行查询，结果会显示在这里。",
                    true,
                    tokens,
                );
            }
            return;
        }
        let result_index = 0;
        if tab.results.len() == 1 && !tab.results[result_index].has_columns() {
            let grid = &tab.results[result_index];
            let subtitle = format!(
                "{} 行受影响 · {} ms",
                grid.affected_rows().unwrap_or(0),
                grid.elapsed_ms()
            );
            render_grid_empty_state(ui, "执行成功", &subtitle, true, tokens);
            return;
        }
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 10,
                right: 10,
                top: 8,
                bottom: 10,
            })
            .show(ui, |ui| {
                let height = (ui.available_height() - 2.0).max(180.0);
                let grid = &mut tab.results[result_index];
                grid.show_sized(ui, height);
                take_grid_export_request(grid, &export_context, export);
                if let Some((column, value)) = grid.take_activated_cell() {
                    *activated_cell = Some((column, value));
                }
                if let Some((column, shift)) = grid.take_sort_request() {
                    *sort_request = Some((result_index, column, shift));
                }
            });
        return;
    }

    let indices = result_set_indices(&tab.results);
    if indices.is_empty() && tab.failed_statement.is_none() {
        if tab.error.is_none() {
            render_grid_empty_state(ui, "没有返回结果集", "", true, tokens);
        }
        return;
    }

    let tab_id = tab.id;
    let result_count = indices.len();
    egui::ScrollArea::vertical()
        .id_salt(("results-scroll", tab_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 12,
                    top: 10,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (display_index, result_index) in indices.iter().copied().enumerate() {
                        if display_index > 0 {
                            ui.add_space(10.0);
                        }
                        let _ = ui.push_id(("result-block", tab_id, result_index), |ui| {
                            let rows = tab.results[result_index].row_count();
                            let statement =
                                tab.results[result_index].statement().to_string();
                            let meta = tab.results[result_index].meta_text();
                            let prev = if display_index > 0 {
                                let prev_index = indices[display_index - 1];
                                Some((
                                    prev_index,
                                    script_grid_height(
                                        tab.results[prev_index].row_count(),
                                    ),
                                ))
                            } else {
                                None
                            };
                            script_card_frame(ui, tokens, false, |ui| {
                                render_script_resizer(
                                    ui,
                                    tab,
                                    result_index,
                                    prev,
                                    ScriptResizeEdge::Top,
                                    tokens,
                                    results_pane_height,
                                    current_results_height,
                                );
                                script_card_head_frame(ui, tokens, |ui| {
                                    render_script_card_header(
                                        ui,
                                        &format!("结果 {}", display_index + 1),
                                        "成功",
                                        tokens.status.success,
                                        &meta,
                                        &statement,
                                        tab.dialect,
                                        tokens,
                                        |_| {},
                                    );
                                });
                                render_card_divider(ui, tokens);
                                egui::Frame::new()
                                    .inner_margin(egui::Margin {
                                        left: 10,
                                        right: 10,
                                        top: 8,
                                        bottom: 10,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        let height =
                                            script_card_height(tab, result_index, rows);
                                        let grid = &mut tab.results[result_index];
                                        grid.show_sized(ui, height);
                                        take_grid_export_request(grid, &export_context, export);
                                        if let Some((column, value)) =
                                            grid.take_activated_cell()
                                        {
                                            *activated_cell = Some((column, value));
                                        }
                                        if let Some((column, shift)) =
                                            grid.take_sort_request()
                                        {
                                            *sort_request =
                                                Some((result_index, column, shift));
                                        }
                                    });
                                render_script_resizer(
                                    ui,
                                    tab,
                                    result_index,
                                    None,
                                    ScriptResizeEdge::Bottom,
                                    tokens,
                                    results_pane_height,
                                    current_results_height,
                                );
                            });
                        });
                    }
                    if let Some(failure) = tab.failed_statement.clone() {
                        if result_count > 0 {
                            ui.add_space(10.0);
                        }
                        let _ = ui.push_id(("result-failure", tab_id), |ui| {
                            render_failed_script_card(
                                ui,
                                &format!("结果 {}", result_count + 1),
                                &failure,
                                tab.dialect,
                                tokens,
                            );
                        });
                    }
                    render_script_stopped_note(ui, tab, tokens);
                });
        });
}

pub(super) fn render_generic_results(
    ui: &mut egui::Ui,
    tab: &mut QueryTab,
    tokens: &Tokens,
    export_context: &ResultExportContext,
    export: &mut Option<ResultExportDraft>,
    activated_cell: &mut Option<(String, DbValue)>,
    sort_request: &mut Option<(usize, String, bool)>,
) {
    if tab.results.is_empty() {
        if tab.error.is_none() {
            render_grid_empty_state(
                ui,
                "还没有结果",
                "连接 SQLite 后执行查询，结果会显示在这里。",
                true,
                tokens,
            );
        }
        return;
    }
    if tab.results.len() == 1 {
        let has_columns = tab.results[0].has_columns();
        if !has_columns {
            let summary = tab.results[0].summary().to_string();
            render_grid_empty_state(ui, "执行成功", &summary, true, tokens);
            return;
        }
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 10,
                right: 10,
                top: 8,
                bottom: 10,
            })
            .show(ui, |ui| {
                let height = (ui.available_height() - 2.0).max(180.0);
                let grid = &mut tab.results[0];
                grid.show_sized(ui, height);
                take_grid_export_request(grid, export_context, export);
                if let Some((column, value)) = grid.take_activated_cell() {
                    *activated_cell = Some((column, value));
                }
                if let Some((column, shift)) = grid.take_sort_request() {
                    *sort_request = Some((0, column, shift));
                }
            });
        return;
    }
    let tab_id = tab.id;
    egui::ScrollArea::vertical()
        .id_salt(("results-scroll", tab_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for result_index in 0..tab.results.len() {
                let _ = ui.push_id(("result-block", tab_id, result_index), |ui| {
                    let statement = tab.results[result_index].statement().to_string();
                    let meta = tab.results[result_index].meta_text();
                    let rows = tab.results[result_index].row_count();
                    script_card_frame(ui, tokens, false, |ui| {
                        script_card_head_frame(ui, tokens, |ui| {
                            render_script_card_header(
                                ui,
                                &format!("结果 {}", result_index + 1),
                                "成功",
                                tokens.status.success,
                                &meta,
                                &statement,
                                tab.dialect,
                                tokens,
                                |_| {},
                            );
                        });
                        render_card_divider(ui, tokens);
                        if tab.results[result_index].has_columns() {
                            egui::Frame::new()
                                .inner_margin(egui::Margin {
                                    left: 10,
                                    right: 10,
                                    top: 8,
                                    bottom: 10,
                                })
                                .show(ui, |ui| {
                                    let height = script_grid_height(rows);
                                    let grid = &mut tab.results[result_index];
                                    grid.show_sized(ui, height);
                                    take_grid_export_request(grid, export_context, export);
                                    if let Some((column, value)) =
                                        grid.take_activated_cell()
                                    {
                                        *activated_cell = Some((column, value));
                                    }
                                    if let Some((column, shift)) =
                                        grid.take_sort_request()
                                    {
                                        *sort_request =
                                            Some((result_index, column, shift));
                                    }
                                });
                        }
                    });
                    ui.add_space(10.0);
                });
            }
        });
}

pub(super) fn script_card_frame(
    ui: &mut egui::Ui,
    tokens: &Tokens,
    failed: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(tokens.surface.overlay)
        .stroke(egui::Stroke::new(
            1.0,
            if failed {
                tokens.status.danger
            } else {
                tokens.border.default
            },
        ))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

pub(super) fn script_card_head_frame(
    ui: &mut egui::Ui,
    tokens: &Tokens,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(mix_color(
            tokens.surface.overlay,
            tokens.surface.canvas,
            0.45,
        ))
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 4,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.set_min_height(22.0);
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

pub(super) fn render_card_divider(ui: &mut egui::Ui, tokens: &Tokens) {
    let (line, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 1.0),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(line, 0.0, tokens.border.default);
}

pub(super) fn render_script_card_header(
    ui: &mut egui::Ui,
    title: &str,
    status_text: &str,
    status_color: egui::Color32,
    meta: &str,
    statement: &str,
    dialect: Dialect,
    tokens: &Tokens,
    right_extra: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            egui::RichText::new(title)
                .strong()
                .size(12.0)
                .color(tokens.text.default),
        );
        compact_badge(ui, status_text, status_color, tokens);
        if !meta.is_empty() {
            ui.label(
                egui::RichText::new(meta)
                    .size(12.0)
                    .color(tokens.text.muted),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            right_extra(ui);
            if !statement.is_empty() {
                let preview = sql_header_preview(statement, dialect);
                let response = ui.add(
                    egui::Label::new(
                        egui::RichText::new(preview)
                            .monospace()
                            .size(11.0)
                            .color(tokens.text.muted),
                    )
                    .truncate()
                    .sense(egui::Sense::click()),
                );
                let _ = response.on_hover_text(statement);
            }
        });
    });
}

pub(super) fn render_script_resizer(
    ui: &mut egui::Ui,
    tab: &mut QueryTab,
    result_index: usize,
    prev: Option<(usize, f32)>,
    edge: ScriptResizeEdge,
    tokens: &Tokens,
    results_pane_height: &mut f32,
    current_results_height: f32,
) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 9.0),
        egui::Sense::click_and_drag(),
    );
    let active = response.hovered() || response.dragged();
    if active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeRow);
    }
    let handle = egui::Rect::from_center_size(rect.center(), egui::vec2(42.0, 3.0));
    ui.painter().rect_filled(
        handle,
        1.5,
        if active {
            tokens.accent.default
        } else {
            tokens.border.strong
        },
    );

    if response.drag_started()
        && edge == ScriptResizeEdge::Top
        && result_index == 0
        && prev.is_none()
    {
        tab.result_top_baseline = Some(*results_pane_height);
    }

    if response.dragged() {
        let delta = ui.input(|input| input.pointer.delta().y);
        if delta != 0.0 {
            let rows = tab
                .results
                .get(result_index)
                .map(ResultGrid::row_count)
                .unwrap_or(0);
            let current_auto = script_grid_height(rows);
            match (edge, prev) {
                (ScriptResizeEdge::Top, Some((prev_index, prev_auto))) => {
                    let h_cur = tab
                        .result_heights
                        .get(&result_index)
                        .copied()
                        .unwrap_or(current_auto);
                    let h_prev = tab
                        .result_heights
                        .get(&prev_index)
                        .copied()
                        .unwrap_or(prev_auto);
                    let new_cur = (h_cur - delta)
                        .clamp(MIN_SCRIPT_RESULT_HEIGHT, MAX_SCRIPT_RESULT_HEIGHT);
                    let applied = new_cur - h_cur;
                    let new_prev = (h_prev - applied)
                        .clamp(MIN_SCRIPT_RESULT_HEIGHT, MAX_SCRIPT_RESULT_HEIGHT);
                    let applied_prev = h_prev - new_prev;
                    let final_cur = (h_cur + applied_prev)
                        .clamp(MIN_SCRIPT_RESULT_HEIGHT, MAX_SCRIPT_RESULT_HEIGHT);
                    tab.result_heights.insert(prev_index, new_prev);
                    tab.result_heights.insert(result_index, final_cur);
                }
                (ScriptResizeEdge::Top, None) => {
                    let h_cur = tab
                        .result_heights
                        .get(&result_index)
                        .copied()
                        .unwrap_or(current_auto);
                    let new_cur = (h_cur - delta)
                        .clamp(MIN_SCRIPT_RESULT_HEIGHT, MAX_SCRIPT_RESULT_HEIGHT);
                    let applied = new_cur - h_cur;
                    if applied != 0.0 {
                        tab.result_heights.insert(result_index, new_cur);
                        let base = if *results_pane_height > 0.0 {
                            *results_pane_height
                        } else {
                            current_results_height
                        };
                        *results_pane_height = (base + applied).max(1.0);
                    }
                }
                (ScriptResizeEdge::Bottom, _) => {
                    let h_cur = tab
                        .result_heights
                        .get(&result_index)
                        .copied()
                        .unwrap_or(current_auto);
                    let new_cur = (h_cur + delta)
                        .clamp(MIN_SCRIPT_RESULT_HEIGHT, MAX_SCRIPT_RESULT_HEIGHT);
                    if (new_cur - h_cur).abs() > f32::EPSILON {
                        tab.result_heights.insert(result_index, new_cur);
                    }
                }
            }
        }
    }

    if response.double_clicked() {
        match edge {
            ScriptResizeEdge::Top => {
                if let Some((prev_index, _)) = prev {
                    tab.result_heights.remove(&result_index);
                    tab.result_heights.remove(&prev_index);
                } else {
                    tab.result_heights.remove(&result_index);
                    if result_index == 0
                        && let Some(baseline) = tab.result_top_baseline.take()
                    {
                        *results_pane_height = baseline;
                    }
                }
            }
            ScriptResizeEdge::Bottom => {
                tab.result_heights.remove(&result_index);
            }
        }
    }
}

pub(super) fn render_script_stopped_note(ui: &mut egui::Ui, tab: &QueryTab, tokens: &Tokens) {
    let failed = usize::from(tab.failed_statement.is_some());
    let executed = tab.results.len() + failed;
    let total = tab.statement_total.max(executed);
    if executed < total {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new(format!(
                    "已在第 {executed} 条后停止，后续 {} 条未执行。",
                    total - executed
                ))
                .size(12.0)
                .color(tokens.text.muted),
            );
        });
    }
}

pub(super) fn render_failed_script_card(
    ui: &mut egui::Ui,
    title: &str,
    failure: &QueryFailure,
    dialect: Dialect,
    tokens: &Tokens,
) {
    let (status, color) = if failure.timed_out {
        ("超时", tokens.status.warning)
    } else if failure.cancelled {
        ("已取消", tokens.status.warning)
    } else {
        ("失败", tokens.status.danger)
    };
    script_card_frame(ui, tokens, true, |ui| {
        script_card_head_frame(ui, tokens, |ui| {
            render_script_card_header(
                ui,
                title,
                status,
                color,
                "",
                &failure.sql,
                dialect,
                tokens,
                |_| {},
            );
        });
        render_card_divider(ui, tokens);
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 10,
                right: 10,
                top: 7,
                bottom: 8,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&failure.message)
                            .size(12.0)
                            .color(mix_color(
                                tokens.status.danger,
                                tokens.text.strong,
                                0.35,
                            )),
                    )
                    .wrap()
                    .selectable(true),
                );
            });
    });
}

pub(super) fn render_response_body(ui: &mut egui::Ui, tab: &mut QueryTab, tokens: &Tokens) {
    let indices = response_indices(&tab.results);
    let has_failure = tab.failed_statement.is_some();
    if indices.is_empty() && !has_failure {
        if tab.error.is_none() {
            render_grid_empty_state(ui, "没有执行响应", "", false, tokens);
        }
        return;
    }

    let tab_id = tab.id;
    egui::ScrollArea::vertical()
        .id_salt(("responses-scroll", tab_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 12,
                    top: 10,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let mut shown = 0usize;
                    for result_index in indices {
                        if shown > 0 {
                            ui.add_space(10.0);
                        }
                        let statement = tab.results[result_index].statement().to_string();
                        let meta = tab.results[result_index].meta_text();
                        let _ = ui.push_id(("response-block", tab_id, result_index), |ui| {
                            script_card_frame(ui, tokens, false, |ui| {
                                script_card_head_frame(ui, tokens, |ui| {
                                    render_script_card_header(
                                        ui,
                                        &format!("响应 {}", shown + 1),
                                        "成功",
                                        tokens.status.success,
                                        &meta,
                                        &statement,
                                        tab.dialect,
                                        tokens,
                                        |_| {},
                                    );
                                });
                                render_card_divider(ui, tokens);
                            });
                        });
                        shown += 1;
                    }
                    if let Some(failure) = tab.failed_statement.clone() {
                        if shown > 0 {
                            ui.add_space(10.0);
                        }
                        let _ = ui.push_id(("response-failure", tab_id), |ui| {
                            render_failed_script_card(
                                ui,
                                &format!("响应 {}", shown + 1),
                                &failure,
                                tab.dialect,
                                tokens,
                            );
                        });
                    }
                    render_script_stopped_note(ui, tab, tokens);
                });
        });
}

pub(super) fn render_plan_inline(ui: &mut egui::Ui, tab: &mut QueryTab, tokens: &Tokens) {
    let search_trimmed = tab.plan_search.trim().to_string();
    let search_matches: usize = if search_trimmed.is_empty() {
        0
    } else {
        tab.plan_blocks
            .iter()
            .filter_map(|block| block.plan.as_ref())
            .map(|plan| plan.search_match_count(&search_trimmed))
            .sum()
    };
    egui::Frame::new()
        .fill(mix_color(tokens.surface.canvas, tokens.surface.panel, 0.55))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (mode, label) in [
                    (PlanMode::Graph, "图形"),
                    (PlanMode::Tree, "树"),
                    (PlanMode::Raw, "原始"),
                    (PlanMode::Table, "表格"),
                ] {
                    if ui
                        .selectable_label(tab.plan_view_mode == mode, label)
                        .clicked()
                    {
                        tab.plan_view_mode = mode;
                    }
                }
                ui.separator();
                ui.label(
                    egui::RichText::new("搜索")
                        .size(11.0)
                        .color(tokens.text.muted),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut tab.plan_search)
                        .hint_text("节点名称 / 属性")
                        .desired_width(180.0),
                );
                if !search_trimmed.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("{search_matches} 个匹配"))
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
                ui.separator();
                ui.label(
                    egui::RichText::new("代价 ≥")
                        .size(11.0)
                        .color(tokens.text.muted),
                );
                let threshold_label = if tab.plan_min_cost <= 0.0 {
                    "全部节点".to_string()
                } else {
                    format!("代价 ≥ {:.0}%", tab.plan_min_cost)
                };
                egui::ComboBox::from_id_salt(("plan-min-cost", tab.id))
                    .selected_text(threshold_label)
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        for threshold in [0.0, 5.0, 10.0, 25.0, 50.0] {
                            let label = if threshold <= 0.0 {
                                "全部节点".to_string()
                            } else {
                                format!("代价 ≥ {threshold:.0}%")
                            };
                            ui.selectable_value(&mut tab.plan_min_cost, threshold, label);
                        }
                    });
                ui.separator();
                if tab.plan_actual {
                    compact_badge(
                        ui,
                        "实际计划 · 已执行 SQL",
                        tokens.status.warning,
                        tokens,
                    );
                } else {
                    compact_badge(ui, "估计计划", tokens.status.success, tokens);
                }
                if tab.plan_error.is_some() {
                    compact_badge(ui, "执行计划失败", tokens.status.danger, tokens);
                } else if tab.plan_blocks.is_empty() {
                    ui.label(
                        egui::RichText::new("尚未生成执行计划")
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(plan_summary_text(
                            &tab.plan_blocks,
                            tab.plan_elapsed_ms,
                        ))
                        .size(11.0)
                        .color(tokens.text.muted),
                    );
                }
            });
        });

    if let Some(error) = &tab.plan_error {
        render_result_error(ui, error, tokens);
    }

    if let Some(summary) = plan_summary_items(&tab.plan_blocks) {
        render_plan_summary_line(ui, summary, tokens);
    }

    if tab.plan_blocks.is_empty() {
        if tab.plan_error.is_none() {
            let height = ui.available_height().max(160.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::top_down(egui::Align::Center),
                |ui| {
                    ui.add_space((height * 0.32).max(20.0));
                    ui.label(
                        egui::RichText::new(
                            "点击工具栏「执行计划」生成估计计划，或「实际执行计划」真正执行后生成实际计划",
                        )
                        .size(11.0)
                        .color(tokens.text.muted),
                    );
                },
            );
        }
        return;
    }

    let mut indexes: Vec<MissingIndex> = Vec::new();
    for block in &tab.plan_blocks {
        let Some(plan) = block.plan.as_ref() else {
            continue;
        };
        for index in plan.missing_indexes() {
            let duplicate = indexes.iter().any(|existing| {
                existing.table_label() == index.table_label()
                    && existing.create_sql() == index.create_sql()
            });
            if !duplicate {
                indexes.push(index.clone());
            }
        }
    }
    if !indexes.is_empty() {
        let mut notice = tab.plan_index_notice.take();
        egui::Frame::new()
            .fill(mix_color(
                tokens.surface.canvas,
                tokens.status.warning,
                0.05,
            ))
            .stroke(egui::Stroke::new(
                1.0,
                mix_color(tokens.border.default, tokens.status.warning, 0.45),
            ))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .outer_margin(egui::Margin {
                left: 10,
                right: 10,
                top: 8,
                bottom: 0,
            })
            .show(ui, |ui| {
                PlanView::show_missing_indexes(ui, &indexes, &mut notice);
            });
        tab.plan_index_notice = notice;
    }

    let mode = tab.plan_view_mode;
    let search = tab.plan_search.clone();
    let min_cost = tab.plan_min_cost;
    let tab_id = tab.id;
    let selected_detail = tab
        .plan_blocks
        .iter()
        .rev()
        .find_map(|block| block.plan.as_ref().and_then(PlanView::selected_node_detail));
    let panel_width = 320.0;
    let total_width = ui.available_width();
    let available_height = ui.available_height().max(220.0);
    let blocks_width = if selected_detail.is_some() {
        (total_width - panel_width - 12.0).max(320.0)
    } else {
        total_width
    };
    let mut close_detail = false;
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(blocks_width, available_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("plan-blocks", tab_id))
                    .max_height(available_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(8.0);
                        render_plan_block_list(
                            ui,
                            &mut tab.plan_blocks,
                            tab_id,
                            mode,
                            &search,
                            min_cost,
                            tokens,
                        );
                        ui.add_space(4.0);
                    });
            },
        );
        if let Some(detail) = selected_detail {
            ui.add_space(8.0);
            render_plan_node_detail_panel(ui, &detail, tokens, available_height, &mut close_detail);
        }
    });
    if close_detail {
        for block in &mut tab.plan_blocks {
            if let Some(plan) = block.plan.as_mut() {
                plan.clear_selection();
            }
        }
    }
}

pub(super) fn plan_summary_items(blocks: &[PlanBlock]) -> Option<&[(String, String)]> {
    blocks
        .iter()
        .filter_map(|block| block.plan.as_ref())
        .find_map(|plan| {
            let items = plan.summary_items();
            (!items.is_empty()).then_some(items)
        })
}

pub(super) fn render_plan_summary_line(ui: &mut egui::Ui, summary: &[(String, String)], tokens: &Tokens) {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 4,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.spacing_mut().item_spacing.y = 2.0;
                for (label, value) in summary {
                    ui.label(
                        egui::RichText::new(label)
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                    ui.label(
                        egui::RichText::new(value)
                            .strong()
                            .size(11.0)
                            .color(tokens.text.default),
                    );
                    ui.add_space(8.0);
                }
            });
        });
}

pub(super) fn render_plan_block_list(
    ui: &mut egui::Ui,
    blocks: &mut [PlanBlock],
    tab_id: u64,
    mode: PlanMode,
    search: &str,
    min_cost: f64,
    tokens: &Tokens,
) {
    let before: Vec<Option<i64>> = blocks
        .iter()
        .map(|block| {
            block
                .plan
                .as_ref()
                .and_then(PlanView::selected_node_id)
        })
        .collect();
    let mut activated: Option<usize> = None;
    for (position, block) in blocks.iter_mut().enumerate() {
        let ok = block.is_ok();
        let mut toggle_collapse = false;
        let mut export_svg = false;
        let parallel_badge = block
            .plan
            .as_ref()
            .filter(|plan| plan.parallel())
            .map(|plan| match plan.degree_of_parallelism() {
                Some(dop) => format!("并行 ×{dop}"),
                None => "并行".to_string(),
            });
        // Each block owns widgets with explicit salts (Snarl graph, tree
        // headers, property grid); scope them so stacked blocks never
        // share egui widget IDs.
        ui.push_id(("plan-block", tab_id, block.index), |ui| {
            egui::Frame::new()
                .fill(mix_color(tokens.surface.canvas, tokens.surface.panel, 0.55))
                .stroke(egui::Stroke::new(
                    1.0,
                    if ok {
                        tokens.border.default
                    } else {
                        mix_color(tokens.border.default, tokens.status.danger, 0.45)
                    },
                ))
                .corner_radius(8)
                .inner_margin(egui::Margin::same(0))
                .outer_margin(egui::Margin {
                    left: 10,
                    right: 10,
                    top: 0,
                    bottom: 8,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::Frame::new()
                        .fill(mix_color(tokens.surface.panel, tokens.surface.raised, 0.55))
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let toggle = if block.collapsed { "▸" } else { "▾" };
                                if ui
                                    .small_button(toggle)
                                    .on_hover_text(if block.collapsed {
                                        "展开计划块"
                                    } else {
                                        "折叠计划块"
                                    })
                                    .clicked()
                                {
                                    toggle_collapse = true;
                                }
                                ui.label(
                                    egui::RichText::new(format!(
                                        "语句 {}",
                                        block.index + 1
                                    ))
                                    .strong()
                                    .size(12.0)
                                    .color(tokens.text.default),
                                );
                                if ok {
                                    compact_badge(ui, "成功", tokens.status.success, tokens);
                                } else {
                                    compact_badge(ui, "失败", tokens.status.danger, tokens);
                                }
                                if let Some(label) = &parallel_badge {
                                    compact_badge(ui, label, tokens.status.info, tokens);
                                }
                                ui.label(
                                    egui::RichText::new(format!("{:.0} ms", block.elapsed_ms))
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if let Some(notice) = &block.notice {
                                            ui.label(
                                                egui::RichText::new(notice)
                                                    .size(11.0)
                                                    .color(tokens.text.muted),
                                            );
                                        }
                                        if block.plan.is_some()
                                            && ui.button("导出 SVG").clicked()
                                        {
                                            export_svg = true;
                                        }
                                        let preview = sql_preview(&block.sql, 180);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(preview)
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(tokens.text.muted),
                                            )
                                            .truncate()
                                            .sense(egui::Sense::hover()),
                                        )
                                        .on_hover_text(&block.sql);
                                    },
                                );
                            });
                        });
                    if !block.collapsed {
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                left: 10,
                                right: 10,
                                top: 8,
                                bottom: 10,
                            })
                            .show(ui, |ui| {
                                if let Some(error) = &block.error {
                                    egui::Frame::new()
                                        .fill(mix_color(
                                            tokens.surface.canvas,
                                            tokens.status.danger,
                                            0.08,
                                        ))
                                        .stroke(egui::Stroke::new(
                                            1.0,
                                            mix_color(
                                                tokens.surface.canvas,
                                                tokens.status.danger,
                                                0.32,
                                            ),
                                        ))
                                        .corner_radius(7)
                                        .inner_margin(egui::Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(error)
                                                    .size(12.0)
                                                    .color(mix_color(
                                                        tokens.status.danger,
                                                        tokens.text.strong,
                                                        0.35,
                                                    )),
                                            );
                                        });
                                } else if let Some(plan) = block.plan.as_mut() {
                                    plan.show_block(ui, mode, search, min_cost);
                                }
                            });
                    }
                });
        });
        if toggle_collapse {
            block.collapsed = !block.collapsed;
        }
        if export_svg
            && let Some(plan) = block.plan.as_ref()
        {
            let svg = plan.to_svg();
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name(format!("execution-plan-{}.svg", block.index + 1))
                .add_filter("SVG", &["svg"])
                .set_title("导出执行计划 SVG")
                .save_file()
            {
                block.notice = Some(match std::fs::write(&path, svg) {
                    Ok(()) => format!("已导出 SVG {}", path.display()),
                    Err(error) => format!("导出 SVG 失败：{error}"),
                });
            }
        }
        if let Some(plan) = block.plan.as_ref() {
            let after = plan.selected_node_id();
            if after != before[position] && after.is_some() {
                activated = Some(position);
            }
        }
    }
    let active = activated.or_else(|| {
        blocks.iter().rposition(|block| {
            block
                .plan
                .as_ref()
                .is_some_and(|plan| plan.selected_node_id().is_some())
        })
    });
    if let Some(active) = active {
        for (position, block) in blocks.iter_mut().enumerate() {
            if position != active
                && let Some(plan) = block.plan.as_mut()
            {
                plan.clear_selection();
            }
        }
    }
}

pub(super) fn format_metric_number(value: f64) -> String {
    if (value.fract()).abs() < 1e-9 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

pub(super) fn render_detail_stat(ui: &mut egui::Ui, label: &str, value: String, tokens: &Tokens) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(
            egui::RichText::new(label)
                .size(11.0)
                .color(tokens.text.muted),
        );
        ui.label(
            egui::RichText::new(value)
                .strong()
                .size(11.0)
                .color(tokens.text.default),
        );
    });
}

pub(super) fn render_plan_node_detail_panel(
    ui: &mut egui::Ui,
    detail: &PlanNodeDetail,
    tokens: &Tokens,
    available_height: f32,
    close_detail: &mut bool,
) {
    let panel_width = 320.0;
    egui::Frame::new()
        .fill(tokens.surface.panel)
        .stroke(egui::Stroke::new(1.0, tokens.border.default))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.vertical(|ui| {
            ui.set_width(panel_width - 20.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("节点详情")
                        .strong()
                        .size(12.0)
                        .color(tokens.text.default),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("✕")
                        .on_hover_text("关闭详情")
                        .clicked()
                    {
                        *close_detail = true;
                    }
                });
            });
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(&detail.operation)
                        .strong()
                        .size(13.0)
                        .color(tokens.text.strong),
                );
                if let Some(logical) = &detail.logical_operation {
                    ui.label(
                        egui::RichText::new(logical)
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
            });
            if let Some(object) = &detail.object {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(object)
                            .monospace()
                            .size(11.0)
                            .color(tokens.text.muted),
                    )
                    .wrap()
                    .selectable(true),
                );
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if let Some(rows) = detail.rows {
                    render_detail_stat(
                        ui,
                        "行数",
                        format_row_count(rows),
                        tokens,
                    );
                }
                if let Some(cost) = detail.cost {
                    render_detail_stat(ui, "估算代价", format!("{cost:.6}"), tokens);
                }
                if let Some(percent) = detail.cost_percent {
                    render_detail_stat(
                        ui,
                        "占比",
                        format!("{:.0}%", percent.round()),
                        tokens,
                    );
                }
                if let Some(ms) = detail.actual_time_ms {
                    render_detail_stat(
                        ui,
                        "实际耗时",
                        format!("{} ms", format_metric_number(ms)),
                        tokens,
                    );
                }
                if detail.parallel {
                    render_detail_stat(ui, "并行执行", "是".to_string(), tokens);
                }
            });
            if !detail.warnings.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for warning in &detail.warnings {
                        compact_badge(ui, warning, tokens.status.warning, tokens);
                    }
                });
            }
            ui.add_space(4.0);
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt(("plan-node-detail-scroll", detail.id))
                .max_height((available_height - 150.0).max(120.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (label, value) in &detail.fields {
                        ui.label(
                            egui::RichText::new(label)
                                .size(10.5)
                                .color(tokens.text.muted),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(value)
                                    .monospace()
                                    .size(11.5)
                                    .color(tokens.text.default),
                            )
                            .wrap()
                            .selectable(true),
                        );
                        ui.add_space(4.0);
                    }
                });
            });
        });
}

pub(super) fn render_result_error(ui: &mut egui::Ui, error: &str, tokens: &Tokens) {
    egui::Frame::new()
        .fill(mix_color(tokens.surface.canvas, tokens.status.danger, 0.08))
        .stroke(egui::Stroke::new(
            1.0,
            mix_color(tokens.surface.canvas, tokens.status.danger, 0.32),
        ))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .outer_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 8,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(error)
                        .size(12.0)
                        .color(mix_color(tokens.status.danger, tokens.text.strong, 0.35)),
                )
                .wrap()
                .selectable(true),
            );
        });
}

pub(super) fn result_export_draft_from_selection(
    grid: &mut ResultGrid,
    context: &ResultExportContext,
) -> Option<ResultExportDraft> {
    let (columns, rows) = grid.take_export_request()?;
    Some(ResultExportDraft {
        connection_id: context.connection_id,
        connection_kind: context.connection_kind,
        database: context.database.clone(),
        columns,
        rows,
        format: ExportKind::Csv,
        delimiter: ",".into(),
        header: true,
        null_marker: String::new(),
        table_name: "export_data".into(),
        error: None,
    })
}

pub(super) fn result_export_insert_sql(draft: &ResultExportDraft) -> Result<String, String> {
    let table = draft.table_name.trim();
    if table.is_empty() {
        return Err("SQL Insert 需要填写目标表名。".into());
    }
    let dialect = match draft.connection_kind {
        ConnectionKind::Sqlite => InsertDialect::Sqlite,
        ConnectionKind::Mysql => InsertDialect::Mysql,
        ConnectionKind::Mssql => InsertDialect::Mssql,
    };
    Ok(to_insert_sql_dialect(
        table,
        &draft.columns,
        &draft.rows,
        dialect,
    ))
}

pub(super) fn result_export_default_filename(draft: &ResultExportDraft) -> String {
    let extension = match draft.format {
        ExportKind::Csv => "csv",
        ExportKind::Json => "json",
        ExportKind::Sql => "sql",
        ExportKind::Xlsx => "xlsx",
    };
    let base = match draft.format {
        ExportKind::Sql => {
            let cleaned: String = draft
                .table_name
                .trim()
                .chars()
                .map(|character| {
                    if "\\/:*?\"<>|".contains(character) {
                        '_'
                    } else {
                        character
                    }
                })
                .collect();
            if cleaned.trim().is_empty() {
                "result".into()
            } else {
                cleaned.trim().to_string()
            }
        }
        _ => "result".to_string(),
    };
    format!("{base}.{extension}")
}

pub(super) fn take_grid_export_request(
    grid: &mut ResultGrid,
    context: &ResultExportContext,
    export: &mut Option<ResultExportDraft>,
) {
    if let Some(draft) = result_export_draft_from_selection(grid, context) {
        *export = Some(draft);
    }
}

pub(super) fn to_csv_with_options(
    columns: &[String],
    rows: &[Vec<DbValue>],
    delimiter: &str,
    header: bool,
    null_marker: &str,
) -> String {
    pub(super) fn cell_text(value: Option<&DbValue>, null_marker: &str) -> String {
        match value {
            None | Some(DbValue::Null) => null_marker.to_string(),
            Some(value) => value.display(),
        }
    }
    pub(super) fn push_row(out: &mut String, cells: &[String], delimiter: &str) {
        for (index, cell) in cells.iter().enumerate() {
            if index > 0 {
                out.push_str(delimiter);
            }
            let needs_quote = cell.contains('"')
                || cell.contains('\n')
                || cell.contains('\r')
                || (!delimiter.is_empty() && cell.contains(delimiter));
            if needs_quote {
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(cell);
            }
        }
        out.push_str("\r\n");
    }
    let mut out = String::new();
    if header {
        push_row(&mut out, columns, delimiter);
    }
    for row in rows {
        let cells: Vec<String> = (0..columns.len().max(row.len()))
            .map(|index| cell_text(row.get(index), null_marker))
            .collect();
        push_row(&mut out, &cells, delimiter);
    }
    out
}

pub(super) fn filter_ops_for_type(data_type: &str) -> Vec<FilterOp> {
    let lowered = data_type.to_ascii_lowercase();
    if lowered.contains("bool") || lowered == "bit" {
        vec![
            FilterOp::Equals,
            FilterOp::NotEquals,
            FilterOp::IsNull,
            FilterOp::IsNotNull,
        ]
    } else if [
        "int", "num", "dec", "real", "float", "double", "money", "date", "time", "serial",
    ]
    .iter()
    .any(|needle| lowered.contains(needle))
    {
        vec![
            FilterOp::Equals,
            FilterOp::NotEquals,
            FilterOp::Greater,
            FilterOp::GreaterEqual,
            FilterOp::Less,
            FilterOp::LessEqual,
            FilterOp::IsNull,
            FilterOp::IsNotNull,
        ]
    } else {
        vec![
            FilterOp::Contains,
            FilterOp::Equals,
            FilterOp::NotEquals,
            FilterOp::IsNull,
            FilterOp::IsNotNull,
        ]
    }
}

pub(super) fn load_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let bytes = include_bytes!("../../../../resources/icon.png");
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes.as_slice()));
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    let data = &buffer[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        _ => return None,
    };
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [info.width as usize, info.height as usize],
        &rgba,
    );
    Some(ctx.load_texture("dbcraft-logo", image, egui::TextureOptions::LINEAR))
}

/// The filled accent button used by the main toolbar ("新建连接").
pub(super) fn modal_frame(tokens: &Tokens) -> egui::Frame {
    egui::Frame::new()
        .fill(tokens.surface.overlay)
        .stroke(egui::Stroke::new(
            1.0,
            mix_color(tokens.border.default, tokens.border.strong, 0.45),
        ))
        .corner_radius(14.0)
        .inner_margin(egui::Margin::same(0))
}

/// Compatibility builder that turns the legacy `reference_window(...)`
/// popups into centered reference-style modal dialogs: dimmed backdrop,
/// 16px title header with subtitle area and close icon, padded body with a
/// bounded scroll area, 14px radius surface and Escape / backdrop dismissal.
/// The dialog body provides its own fields and action buttons.
pub(super) struct ReferenceWindow<'a> {
    pub(super) title: String,
    pub(super) width: f32,
    pub(super) open: Option<&'a mut bool>,
}

pub(super) fn reference_window(title: impl Into<String>) -> ReferenceWindow<'static> {
    ReferenceWindow {
        title: title.into(),
        width: 520.0,
        open: None,
    }
}

impl<'a> ReferenceWindow<'a> {
    pub(super) fn open<'b>(self, open: &'b mut bool) -> ReferenceWindow<'b> {
        ReferenceWindow {
            title: self.title,
            width: self.width,
            open: Some(open),
        }
    }

    pub(super) fn default_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub(super) fn default_size(mut self, size: [f32; 2]) -> Self {
        self.width = size[0];
        self
    }

    pub(super) fn default_pos(self, _pos: egui::Pos2) -> Self {
        self
    }

    pub(super) fn resizable(self, _resizable: bool) -> Self {
        self
    }

    pub(super) fn show<R>(
        self,
        ctx: &egui::Context,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) {
        if self.open.as_deref().is_some_and(|flag| !*flag) {
            return;
        }
        let open = self.open;
        let title = self.title;
        let width = self.width.clamp(320.0, 1120.0);
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let max_height = (ctx.content_rect().height() * 0.72).max(180.0);
        let response = egui::Modal::new(egui::Id::unique(("reference-window", &title)))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(width);
                modal_header(ui, &title, "", &tokens, &mut close);
                modal_body(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(("reference-window-scroll", &title))
                        .max_height(max_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let _ = add_contents(ui);
                        });
                });
            });
        if close || response.should_close() {
            if let Some(flag) = open {
                *flag = false;
            }
        }
    }
}

pub(super) struct ModalHeaderMetrics {
    pub(super) rect: egui::Rect,
    pub(super) close_rect: Option<egui::Rect>,
}

pub(super) fn modal_header(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    tokens: &Tokens,
    close: &mut bool,
) {
    let _ = modal_header_with_metrics(ui, title, subtitle, tokens, close);
}

pub(super) fn modal_header_with_metrics(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    tokens: &Tokens,
    close: &mut bool,
) -> ModalHeaderMetrics {
    let faint = faint_color(ui.visuals().dark_mode);
    let mut close_rect = None;
    let header_response = egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 18,
            right: 18,
            top: 14,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - 44.0).max(180.0));
                    ui.label(
                        egui::RichText::new(title)
                            .strong()
                            .size(16.0)
                            .color(tokens.text.strong),
                    );
                    if !subtitle.is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(subtitle)
                                .size(11.0)
                                .color(faint),
                        );
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let close_response =
                        toolbar_icon_button(ui, "关闭", false, |p, rect, color| {
                            Icon::Close.paint(p, rect, color);
                        });
                    close_rect = Some(close_response.rect);
                    if close_response.clicked() {
                        *close = true;
                    }
                });
            });
        });
    let (line, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 1.0),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(line, 0.0, tokens.border.default);
    ModalHeaderMetrics {
        rect: header_response.response.rect.union(line),
        close_rect,
    }
}

pub(super) fn floating_window_default_pos(ctx: &egui::Context, default_size: egui::Vec2) -> egui::Pos2 {
    let rect = ctx.content_rect();
    let size = egui::vec2(
        default_size.x.min((rect.width() - 24.0).max(320.0)),
        default_size.y.min((rect.height() - 24.0).max(200.0)),
    );
    rect.center() - size * 0.5
}

pub(super) fn floating_window_block_body_drag(ui: &mut egui::Ui, id_salt: &'static str) {
    let _ = ui.interact(
        ui.max_rect(),
        egui::Id::unique(("floating-window-body-blocker", id_salt)),
        egui::Sense::drag(),
    );
}

pub(super) fn floating_window_header_drag(
    ui: &mut egui::Ui,
    header: &ModalHeaderMetrics,
    id: egui::Id,
) -> egui::Vec2 {
    let mut drag_rect = header.rect;
    if let Some(close_rect) = header.close_rect {
        drag_rect.max.x = (close_rect.left() - 4.0).max(drag_rect.left());
    }
    if drag_rect.width() <= 0.0 || drag_rect.height() <= 0.0 {
        return egui::Vec2::ZERO;
    }
    let response = ui
        .interact(drag_rect, id, egui::Sense::drag())
        .on_hover_cursor(egui::CursorIcon::Grab);
    if response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        response.drag_delta()
    } else {
        egui::Vec2::ZERO
    }
}

pub(super) fn finish_floating_window(
    ctx: &egui::Context,
    stored_pos: &mut Option<egui::Pos2>,
    rect: egui::Rect,
    drag_delta: egui::Vec2,
) {
    let content = ctx.content_rect();
    let mut pos = (*stored_pos).unwrap_or(rect.min);
    if drag_delta != egui::Vec2::ZERO {
        let desired = pos + drag_delta;
        let max_x = (content.right() - rect.width()).max(content.left());
        let max_y = (content.bottom() - rect.height()).max(content.top());
        pos = egui::pos2(
            desired.x.clamp(content.left(), max_x),
            desired.y.clamp(content.top(), max_y),
        );
        ctx.request_repaint();
    } else {
        pos = rect.min;
    }
    *stored_pos = Some(pos);
}

pub(super) fn modal_footer(
    ui: &mut egui::Ui,
    tokens: &Tokens,
    cancel_label: &str,
    cancel: &mut bool,
    add_actions: impl FnOnce(&mut egui::Ui),
) {
    let (line, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 1.0),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(line, 0.0, tokens.border.default);
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 18,
            right: 18,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if pane_button(ui, cancel_label, PaneButtonKind::Default, true, tokens).clicked() {
                    *cancel = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    add_actions(ui);
                });
            });
        });
}

/// Shared danger-confirmation modal in the reference `DangerConfirmDialog`
/// layout. Returns `Some(true)` when confirmed, `Some(false)` when cancelled
/// or dismissed, and `None` while still open.
pub(super) fn reference_confirm_modal(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    subtitle: &str,
    width: f32,
    confirm_label: &str,
    add_body: impl FnOnce(&mut egui::Ui, &Tokens),
) -> Option<bool> {
    let tokens = Tokens::of(ctx);
    let mut close = false;
    let mut confirm = false;
    let response = egui::Modal::new(egui::Id::unique(id))
        .frame(modal_frame(&tokens))
        .show(ctx, |ui| {
            ui.set_width(width);
            modal_header(ui, title, subtitle, &tokens, &mut close);
            modal_body(ui, |ui| add_body(ui, &tokens));
            modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                if pane_button(
                    ui,
                    confirm_label,
                    PaneButtonKind::Danger,
                    true,
                    &tokens,
                )
                .clicked()
                {
                    confirm = true;
                }
            });
        });
    if response.should_close() {
        close = true;
    }
    if confirm {
        Some(true)
    } else if close {
        Some(false)
    } else {
        None
    }
}

pub(super) fn modal_body(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 18,
            right: 18,
            top: 16,
            bottom: 16,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

pub(super) fn modal_field_label(ui: &mut egui::Ui, label: &str, tokens: &Tokens) {
    ui.label(
        egui::RichText::new(label)
            .size(11.0)
            .color(tokens.text.muted),
    );
    ui.add_space(4.0);
}

pub(super) fn modal_note(ui: &mut egui::Ui, text: &str, tokens: &Tokens) {
    let faint = faint_color(ui.visuals().dark_mode);
    ui.label(
        egui::RichText::new(text)
            .size(11.0)
            .color(faint),
    );
    let _ = tokens;
}

pub(super) fn connection_type_card(
    ui: &mut egui::Ui,
    kind: ConnectionKind,
    active: bool,
    tokens: &Tokens,
) -> egui::Response {
    let (title, hint, dot_color) = match kind {
        ConnectionKind::Sqlite => (
            "SQLite",
            "本地数据库文件",
            egui::Color32::from_rgb(56, 189, 248),
        ),
        ConnectionKind::Mysql => (
            "MySQL",
            "服务器连接",
            egui::Color32::from_rgb(251, 191, 36),
        ),
        ConnectionKind::Mssql => (
            "SQL Server",
            "MSSQL / T-SQL",
            egui::Color32::from_rgb(192, 132, 252),
        ),
    };
    let width = ui.available_width().max(120.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 64.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let fill = if active {
        mix_color(tokens.surface.overlay, tokens.accent.default, 0.08)
    } else if hovered {
        mix_color(tokens.surface.overlay, tokens.surface.raised, 0.35)
    } else {
        tokens.surface.overlay
    };
    let stroke = if active {
        mix_color(tokens.surface.overlay, tokens.accent.default, 0.55)
    } else if hovered {
        tokens.border.strong
    } else {
        tokens.border.default
    };
    painter.rect_filled(rect, 9.0, fill);
    painter.rect_stroke(
        rect,
        9.0,
        egui::Stroke::new(1.0, stroke),
        egui::StrokeKind::Inside,
    );
    let pad = 10.0;
    painter.circle_filled(egui::pos2(rect.left() + pad + 4.0, rect.top() + 15.0), 4.0, dot_color);
    painter.text(
        egui::pos2(rect.left() + pad + 14.0, rect.top() + 15.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        tokens.text.strong,
    );
    painter.text(
        egui::pos2(rect.left() + pad, rect.top() + 38.0),
        egui::Align2::LEFT_CENTER,
        hint,
        egui::FontId::new(10.0, egui::FontFamily::Proportional),
        faint_color(ui.visuals().dark_mode),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn modal_pre(ui: &mut egui::Ui, text: &str, tokens: &Tokens, max_height: f32) {
    egui::Frame::new()
        .fill(tokens.surface.canvas)
        .stroke(egui::Stroke::new(1.0, tokens.border.default))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("modal-pre")
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .monospace()
                                .size(12.0)
                                .color(tokens.text.default),
                        )
                        .wrap()
                        .selectable(true),
                    );
                });
        });
}

pub(super) fn modal_error(ui: &mut egui::Ui, text: &str, tokens: &Tokens) {
    ui.label(
        egui::RichText::new(text)
            .size(12.0)
            .color(tokens.status.danger),
    );
}

pub(super) fn toolbar_primary_button(
    ui: &mut egui::Ui,
    label: &str,
    icon: Option<Icon>,
    tokens: &Tokens,
) -> egui::Response {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let icon_side = 14.0;
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), tokens.text.on_accent);
    let content_width = galley.size().x + icon.map_or(0.0, |_| icon_side + 6.0);
    let width = (content_width + 22.0).max(84.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 30.0), egui::Sense::click());
    let hovered = response.hovered();
    let fill = if hovered {
        mix_color(tokens.accent.active, tokens.accent.hover, 0.18)
    } else {
        tokens.accent.active
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, fill);
    let mut x = rect.center().x - content_width / 2.0;
    if let Some(icon) = icon {
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(x, rect.center().y - icon_side / 2.0),
            egui::vec2(icon_side, icon_side),
        );
        icon.paint(painter, icon_rect, tokens.text.on_accent);
        x += icon_side + 6.0;
    }
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        tokens.text.on_accent,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Icon-only top-bar button styled after the reference project's
/// `.icon-btn`: 28×28, transparent until hovered, muted icon turning to
/// the text colour on hover.
pub(super) fn toolbar_icon_button(
    ui: &mut egui::Ui,
    tooltip: &str,
    selected: bool,
    paint: impl FnOnce(&egui::Painter, egui::Rect, egui::Color32),
) -> egui::Response {
    let tokens = egui_pop_core::theme::Tokens::of(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
    let hovered = response.hovered() || response.has_focus();
    let color = if selected {
        tokens.accent.default
    } else if hovered {
        tokens.text.default
    } else {
        tokens.text.muted
    };
    if selected {
        ui.painter().rect_filled(rect, 7.0, tokens.accent.subtle);
    } else if hovered {
        ui.painter().rect_filled(rect, 7.0, tokens.surface.hover);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            7.0,
            egui::Stroke::new(1.0, tokens.focus_ring),
            egui::StrokeKind::Inside,
        );
    }
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(18.0, 18.0));
    paint(ui.painter(), icon_rect, color);
    response.on_hover_text(tooltip)
}

/// Lucide `refresh-cw`-style icon: two circular arrows.
pub(super) fn paint_refresh_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    use std::f32::consts::PI;

    let k = rect.width() / 24.0;
    let at = |x: f32, y: f32| egui::pos2(rect.left() + x * k, rect.top() + y * k);
    let stroke = egui::Stroke::new((rect.width() / 11.0).max(1.25), color);
    let arc = |cx: f32, cy: f32, radius: f32, from: f32, to: f32| -> Vec<egui::Pos2> {
        let steps = 12;
        (0..=steps)
            .map(|i| {
                let angle = from + (to - from) * i as f32 / steps as f32;
                at(cx + radius * angle.cos(), cy + radius * angle.sin())
            })
            .collect()
    };
    // Upper-left arc from (3, 12) to (12, 3), its short bend and arrow
    // corner at (21, 8).
    painter.add(egui::Shape::line(
        arc(12.0, 12.0, 9.0, PI, PI * 1.5),
        stroke,
    ));
    painter.add(egui::Shape::line(
        arc(12.0, 12.75, 9.75, -PI / 2.0, (-46.1f32).to_radians()),
        stroke,
    ));
    painter.line(vec![at(18.74, 5.74), at(21.0, 8.0)], stroke);
    painter.line(vec![at(21.0, 3.0), at(21.0, 8.0), at(16.0, 8.0)], stroke);
    // Lower-right arc from (21, 12) to (12, 21), its short bend and arrow
    // corner at (3, 16).
    painter.add(egui::Shape::line(
        arc(12.0, 12.0, 9.0, 0.0, PI / 2.0),
        stroke,
    ));
    painter.add(egui::Shape::line(
        arc(12.0, 11.25, 9.75, PI / 2.0, (133.9f32).to_radians()),
        stroke,
    ));
    painter.line(vec![at(5.26, 18.26), at(3.0, 16.0)], stroke);
    painter.line(vec![at(8.0, 16.0), at(3.0, 16.0), at(3.0, 21.0)], stroke);
}

