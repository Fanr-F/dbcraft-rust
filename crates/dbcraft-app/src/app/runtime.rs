//! Eframe application loop and cell viewer behavior.

use super::*;

impl eframe::App for DbCraftApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_jobs(ctx);
        self.poll_tree_jobs(ctx);
        self.tick_sidebar_state(ctx);
        self.poll_auto_commit(ctx);
        self.poll_export();
        self.poll_import();
        self.poll_update();
        if self.update_job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.open_dropped_files(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame_count += 1;
        if self.smoke || self.screenshot_path.is_some() {
            ui.ctx().request_repaint();
        }
        if self.settings.theme == ThemeMode::System
            && let Some(theme) = ui.ctx().system_theme()
        {
            let dark = theme == egui::Theme::Dark;
            if dark != self.dark {
                self.dark = dark;
                fonts::apply_theme(
                    ui.ctx(),
                    egui::ThemePreference::System,
                    self.settings.editor_font_size,
                    &self.settings.editor_font_family,
                );
            }
        }
        if self.cancel_frame == Some(self.frame_count)
            && let Some(index) = self.active_tab
        {
            self.start_or_cancel(index);
        }
        // While the Settings modal is open (especially while capturing a new
        // shortcut), global shortcuts must not fire behind it.
        let settings_modal = self.show_settings;
        let search_key = !settings_modal
            && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.object_search);
        if search_key {
            self.show_object_search = true;
            self.focus_object_search = true;
        }
        if !settings_modal && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.history) {
            self.show_history = true;
        }
        if !settings_modal
            && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.toggle_results)
            && let Some(index) = self.active_tab
            && let Some(tab) = self.tabs.get_mut(index)
            && tab.table.is_none()
        {
            tab.results_hidden = !tab.results_hidden;
        }

        let mut open_sql_dialog = false;
        let mut save_sql = false;
        let mut save_sql_as = false;
        let mut refresh_all = false;
        let save_key = !settings_modal && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.save);

        let (open_key, save_as_key, close_tab_key) =
            ui.ctx().input(|input| {
                if settings_modal {
                    return (false, false, false);
                }
                let ctrl = input.modifiers.ctrl;
                (
                    ctrl && !input.modifiers.shift && input.key_pressed(egui::Key::O),
                    ctrl && input.modifiers.shift && input.key_pressed(egui::Key::S),
                    ctrl && !input.modifiers.shift && input.key_pressed(egui::Key::W),
                )
            });
        if close_tab_key
            && let Some(index) = self.active_tab
        {
            self.close_tab(index);
        }
        if open_key {
            open_sql_dialog = true;
        }
        if save_as_key {
            save_sql_as = true;
        } else if save_key {
            save_sql = true;
        }

        let tokens = Tokens::of(ui.ctx());
        if self.logo_texture.is_none() {
            self.logo_texture = load_logo_texture(ui.ctx());
        }
        egui::Panel::top("toolbar")
            .exact_size(52.0)
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.overlay)
                    .inner_margin(egui::Margin::symmetric(14, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if let Some(texture) = &self.logo_texture {
                        let image = egui::Image::new((texture.id(), egui::vec2(30.0, 30.0)))
                            .corner_radius(9.0);
                        ui.add(image);
                    }
                    ui.label(
                        egui::RichText::new("DBCraft")
                            .strong()
                            .size(14.0)
                            .color(tokens.text.strong),
                    );
                    ui.add_space(2.0);
                    if toolbar_primary_button(ui, "新建连接", Some(Icon::Plus), &tokens).clicked()
                    {
                        self.show_new_connection_dialog = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if toolbar_icon_button(ui, "设置", false, |p, rect, color| {
                            Icon::Settings.paint(p, rect, color);
                        })
                        .clicked()
                        {
                            self.show_settings = true;
                        }
                        if toolbar_icon_button(ui, "查询历史 (Ctrl+E)", false, |p, rect, color| {
                            // The tooltip keeps the default shortcut; the configured
                            // shortcut is matched above in `ui()`.
                            Icon::History.paint(p, rect, color);
                        })
                        .clicked()
                        {
                            self.show_history = true;
                        }
                        if toolbar_icon_button(
                            ui,
                            "搜索数据库对象 (Ctrl+Shift+F)",
                            false,
                            |p, rect, color| {
                                Icon::Search.paint(p, rect, color);
                            },
                        )
                        .clicked()
                        {
                            self.show_object_search = true;
                            self.focus_object_search = true;
                        }
                        if toolbar_icon_button(
                            ui,
                            "刷新全部连接与对象树",
                            false,
                            paint_refresh_icon,
                        )
                        .clicked()
                        {
                            refresh_all = true;
                        }
                    });
                });
            });
        if refresh_all {
            self.refresh_all_objects();
        }

        egui::Panel::bottom("status")
            .exact_size(26.0)
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.panel)
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| self.show_status(ui));

        let panel = egui::Panel::left(("objects", self.sidebar_epoch))
            .resizable(true)
            .default_size(self.settings.sidebar_width.max(180) as f32)
            .min_size(180.0)
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.panel)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ui, |ui| self.show_object_tree(ui));
        let panel_rect = panel.response.rect;
        let reset_width = ui.ctx().input(|input| {
            input
                .pointer
                .button_double_clicked(egui::PointerButton::Primary)
                && input
                    .pointer
                    .interact_pos()
                    .or_else(|| input.pointer.latest_pos())
                    .is_some_and(|pos| {
                        (pos.x - panel_rect.right()).abs() <= 8.0
                            && pos.y >= panel_rect.top()
                            && pos.y <= panel_rect.bottom()
                    })
        });
        if reset_width {
            self.settings.sidebar_width = 270;
            self.sidebar_epoch = self.sidebar_epoch.wrapping_add(1);
            self.sidebar_width_dirty = false;
            self.save_settings();
            self.status = "已恢复对象树默认宽度".into();
        } else {
            let width = panel.response.rect.width().round() as u32;
            if width != self.settings.sidebar_width {
                self.settings.sidebar_width = width;
                self.sidebar_width_dirty = true;
            }
            if self.sidebar_width_dirty && !ui.ctx().egui_is_using_pointer() {
                self.sidebar_width_dirty = false;
                self.save_settings();
            }
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.canvas)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ui, |ui| {
                self.show_tabs(ui);
                let area = ui.available_rect_before_wrap();
                if area.height() <= 0.0 {
                    return;
                }
                boost_query_area_wheel(ui, area);
                if self.tabs.is_empty() {
                    ui.allocate_ui_with_layout(
                        egui::vec2(area.width(), area.height()),
                        egui::Layout::top_down(egui::Align::Center),
                        |ui| {
                            ui.add_space((area.height() * 0.32).max(40.0));
                            ui.label(
                                egui::RichText::new("没有打开的标签")
                                    .size(13.0)
                                    .color(tokens.text.muted),
                            );
                            ui.add_space(10.0);
                            let button = egui::Button::new(
                                egui::RichText::new("新建查询")
                                    .strong()
                                    .color(tokens.text.on_accent),
                            )
                            .fill(tokens.accent.default)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(7)
                            .min_size(egui::vec2(92.0, 30.0));
                            if ui.add(button).clicked() {
                                self.new_query();
                            }
                        },
                    );
                    return;
                }
                let is_table_tab = self
                    .active_tab
                    .and_then(|index| self.tabs.get(index))
                    .is_some_and(|tab| tab.table.is_some());
                if is_table_tab {
                    self.show_results(ui);
                    let _ = ui.allocate_rect(area, egui::Sense::hover());
                    return;
                }
                let is_design_tab = self
                    .active_tab
                    .and_then(|index| self.tabs.get(index))
                    .is_some_and(|tab| tab.table_design.is_some());
                if is_design_tab {
                    self.show_table_design_tab(ui);
                    let _ = ui.allocate_rect(area, egui::Sense::hover());
                    return;
                }
                let results_hidden = self
                    .active_tab
                    .and_then(|index| self.tabs.get(index))
                    .is_some_and(|tab| tab.results_hidden);
                if results_hidden {
                    self.show_active_editor(ui);
                    let _ = ui.allocate_rect(area, egui::Sense::hover());
                    return;
                }
                let splitter_height = 7.0;
                let min_editor = 170.0f32.min(area.height() * 0.5);
                let min_results = 120.0f32.min(area.height() - min_editor - splitter_height);
                // The reference defaults to 38% editor / 62% results.
                let auto_results = area.height() * 0.62;
                let mut results_height = if self.results_pane_height > 0.0 {
                    self.results_pane_height
                } else {
                    auto_results
                };
                let max_results = (area.height() - min_editor - splitter_height).max(min_results);
                results_height = results_height.clamp(min_results, max_results);
                let editor_rect = egui::Rect::from_min_max(
                    area.min,
                    egui::pos2(area.max.x, area.max.y - results_height - splitter_height),
                );
                let splitter_rect = egui::Rect::from_min_size(
                    egui::pos2(area.min.x, editor_rect.max.y),
                    egui::vec2(area.width(), splitter_height),
                );
                let results_rect = egui::Rect::from_min_max(
                    egui::pos2(area.min.x, splitter_rect.max.y),
                    area.max,
                );
                let splitter_response = ui.interact(
                    splitter_rect,
                    ui.scope_id().with("results-splitter"),
                    egui::Sense::click_and_drag(),
                );
                if splitter_response.dragged() {
                    let delta = ui.input(|input| input.pointer.delta().y);
                    results_height = (results_height - delta).clamp(min_results, max_results);
                    self.results_pane_height = results_height;
                }
                if splitter_response.double_clicked() {
                    self.results_pane_height = 0.0;
                }
                let splitter_active =
                    splitter_response.hovered() || splitter_response.dragged();
                if splitter_active {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeRow);
                }
                ui.painter()
                    .rect_filled(splitter_rect, 0.0, tokens.surface.canvas);
                ui.painter().hline(
                    splitter_rect.x_range(),
                    splitter_rect.center().y,
                    egui::Stroke::new(
                        2.0,
                        if splitter_active {
                            tokens.accent.default
                        } else {
                            tokens.border.default
                        },
                    ),
                );
                if splitter_active
                    && splitter_response
                        .on_hover_text("拖动调整编辑器与查询结果的高度；双击恢复默认")
                        .hovered()
                {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeRow);
                }
                {
                    let clip = ui.clip_rect().intersect(editor_rect);
                    let mut editor_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(editor_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    editor_ui.set_clip_rect(clip);
                    self.show_active_editor(&mut editor_ui);
                }
                {
                    self.results_pane_current_height = results_height;
                    ui.painter()
                        .rect_filled(results_rect, 0.0, tokens.surface.canvas);
                    let clip = ui.clip_rect().intersect(results_rect);
                    let mut results_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(results_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    results_ui.set_clip_rect(clip);
                    self.show_results(&mut results_ui);
                }
                let _ = ui.allocate_rect(area, egui::Sense::hover());
            });

        if open_sql_dialog {
            self.open_sql_dialog();
        }
        if save_sql {
            self.save_sql(false);
        }
        if save_sql_as {
            self.save_sql(true);
        }

        self.show_new_connection_dialog(ui.ctx());
        self.show_settings_window(ui.ctx());
        self.show_update_window(ui.ctx());
        self.show_history_window(ui.ctx());
        self.show_object_search_window(ui.ctx());
        self.show_ddl_window(ui.ctx());
        self.show_actual_plan_modal(ui.ctx());
        self.show_cell_viewer_window(ui.ctx());
        self.show_filter_window(ui.ctx());
        self.show_create_table_window(ui.ctx());
        self.show_index_window(ui.ctx());
        self.show_add_column_window(ui.ctx());
        self.show_drop_column_window(ui.ctx());
        self.show_rename_column_window(ui.ctx());
        self.show_rename_table_window(ui.ctx());
        self.show_rebuild_table_window(ui.ctx());
        self.show_modify_column_window(ui.ctx());
        self.show_column_attr_window(ui.ctx());
        self.show_foreign_key_window(ui.ctx());
        self.show_check_window(ui.ctx());
        self.show_export_window(ui.ctx());
        self.show_import_window(ui.ctx());
        self.show_result_export_dialog(ui.ctx());
        self.show_trigger_window(ui.ctx());
        self.show_tab_rename_window(ui.ctx());
        self.show_view_window(ui.ctx());
        self.show_rename_routine_window(ui.ctx());
        self.show_routine_drop_modal(ui.ctx());
        self.show_view_edit_window(ui.ctx());
        self.show_table_comment_window(ui.ctx());
        self.show_server_window(ui.ctx());
        self.show_insert_window(ui.ctx());
        self.show_delete_modal(ui.ctx());
        self.show_drop_modal(ui.ctx());
        self.show_truncate_modal(ui.ctx());
        self.show_rebuild_table_modal(ui.ctx());
        self.show_index_drop_modal(ui.ctx());
        self.show_foreign_key_drop_modal(ui.ctx());
        self.show_check_drop_modal(ui.ctx());
        self.show_trigger_drop_modal(ui.ctx());
        self.show_clear_history_modal(ui.ctx());
        self.show_commit_confirm_modal(ui.ctx());
        self.show_confirm_modal(ui.ctx());
        self.show_sidebar_modals(ui.ctx());
        self.show_agent_job_dialog(ui.ctx());
        self.show_agent_log_dialog(ui.ctx());

        if !self.auto_update_checked && self.frame_count >= 30 {
            self.auto_update_checked = true;
            if self.settings.auto_check_updates
                && !self.settings.update_manifest_url.trim().is_empty()
            {
                self.start_update_check(false);
            }
        }
        if self.auto_run && !self.auto_run_done && self.frame_count >= 8 {
            self.auto_run_done = true;
            if let Some(index) = self.active_tab {
                self.start_run(index);
            }
        }
        if self.auto_run_current && !self.auto_run_current_done && self.frame_count >= 8 {
            self.auto_run_current_done = true;
            if let Some(index) = self.active_tab {
                self.start_run_at_cursor(index);
            }
        }
        if self.auto_filter && !self.auto_filter_done && self.frame_count >= 12 {
            self.auto_filter_done = true;
            if let Some(index) = self.active_tab {
                self.open_filter_dialog(index);
            }
        }
        if self.auto_mssql_dialog && !self.auto_mssql_dialog_done && self.frame_count >= 12 {
            self.auto_mssql_dialog_done = true;
            self.open_mssql_dialog();
        }
        if self.auto_mysql_dialog && !self.auto_mysql_dialog_done && self.frame_count >= 12 {
            self.auto_mysql_dialog_done = true;
            self.open_mysql_dialog();
        }
        if self.auto_create_table && !self.auto_create_table_done && self.frame_count >= 12 {
            self.auto_create_table_done = true;
            let connection_id = self
                .active_tab
                .and_then(|index| self.tabs.get(index))
                .map(|tab| tab.connection_id)
                .or_else(|| self.connections.list().first().map(|profile| profile.id));
            if let Some(connection_id) = connection_id {
                self.open_create_table_dialog(connection_id);
            }
        }
        if self.auto_create_table_run && !self.auto_create_table_run_done && self.frame_count >= 20
        {
            self.auto_create_table_run_done = true;
            if let Some(draft) = self.create_table_dialog.take() {
                self.create_table(draft);
            }
        }
        if self.auto_cell && !self.auto_cell_done && self.frame_count >= 20 {
            self.auto_cell_done = true;
            if let Some(index) = self.active_tab
                && let Some(grid) = self.tabs[index].results.first()
            {
                let column = grid.column_names().first().cloned();
                let value = grid.rows().first().and_then(|row| row.first().cloned());
                if let (Some(column), Some(value)) = (column, value) {
                    self.cell_viewer = Some(CellViewer::from_value(column, value));
                }
            }
        }
        if self.auto_plan && !self.auto_plan_done && self.frame_count >= 12 {
            self.auto_plan_done = true;
            if let Some(index) = self.active_tab {
                self.build_plan(index);
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.result_pane = ResultPane::Plan;
                }
            }
        }
        if !self.auto_export_sql_done
            && self.frame_count >= 12
            && let Some(path) = self.auto_export_sql.clone()
        {
            self.auto_export_sql_done = true;
            let connection_id = self
                .active_tab
                .and_then(|index| self.tabs.get(index))
                .map(|tab| tab.connection_id)
                .or_else(|| self.connections.list().first().map(|profile| profile.id));
            if let Some(connection_id) = connection_id {
                let mode = match std::env::var("DBCRAFT_EXPORT_MODE").as_deref() {
                    Ok("schema") => ExportMode::Schema,
                    Ok("data") => ExportMode::Data,
                    _ => ExportMode::SchemaAndData,
                };
                self.start_database_export(
                    connection_id,
                    None,
                    path,
                    mode,
                    crate::features::db_export::ExportSelection::default(),
                );
            }
        }

        if self.frame_count == 40
            && let Some(path) = self.screenshot_path.clone()
            && !self.screenshot_requested
        {
            self.screenshot_requested = true;
            ui.ctx().request_screenshot(move |image| {
                if let Err(error) = crate::platform::screenshot::save_png(&path, &image) {
                    eprintln!("screenshot failed: {error}");
                }
            });
        }

        if self.smoke
            && self.frame_count >= 70
            && self.export_job.is_none()
            && self.import_job.is_none()
        {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.screenshot_path.is_none() {
            self.autosave_drafts(ui.ctx());
        }
    }
}

/// Mouse-wheel multiplier for the central query workspace (SQL editor and
/// query results). egui advances 40 pt per wheel notch, which is under two
/// lines of the editor and under two rows of the 24 pt result grid; scaling
/// that to ~70 pt makes one notch scroll about three lines / rows, matching
/// native editors.
const QUERY_AREA_WHEEL_MULTIPLIER: f32 = 1.75;

fn boost_query_area_wheel(ui: &egui::Ui, area: egui::Rect) {
    if !ui.rect_contains_pointer(area) {
        return;
    }
    ui.ctx().input_mut(|input| {
        input.smooth_scroll_delta *= QUERY_AREA_WHEEL_MULTIPLIER;
    });
}

#[cfg(test)]
mod wheel_tests {
    use super::*;

    fn wheel_scale_at(pointer: egui::Pos2) -> (f32, f32) {
        let ctx = egui::Context::default();
        let area = egui::Rect::from_min_max(
            egui::pos2(100.0, 100.0),
            egui::pos2(500.0, 400.0),
        );
        let mut time = 0.0;
        let run = |events: Vec<egui::Event>, observe: bool, time: &mut f64| {
            *time += 1.0 / 60.0;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                time: Some(*time),
                events,
                ..Default::default()
            };
            let mut observed = (0.0, 0.0);
            let mut output = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    if observe {
                        let before = ui.ctx().input(|input| input.smooth_scroll_delta.y);
                        boost_query_area_wheel(ui, area);
                        let after = ui.ctx().input(|input| input.smooth_scroll_delta.y);
                        observed = (before, after);
                    }
                });
            });
            output.textures_delta.clear();
            observed
        };
        let _ = run(vec![egui::Event::PointerMoved(pointer)], false, &mut time);
        run(
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, -1.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Wheel,
            }],
            true,
            &mut time,
        )
    }

    #[test]
    fn query_area_wheel_boost_applies_only_inside_the_query_area() {
        let (inside_before, inside_after) = wheel_scale_at(egui::pos2(200.0, 200.0));
        assert!(inside_before < 0.0, "wheel event should produce delta");
        assert!(
            (inside_after / inside_before - QUERY_AREA_WHEEL_MULTIPLIER).abs() < 1e-4,
            "inside query area: before={inside_before} after={inside_after}"
        );

        let (outside_before, outside_after) = wheel_scale_at(egui::pos2(20.0, 20.0));
        assert!(outside_before < 0.0, "wheel event should produce delta");
        assert!(
            (outside_after - outside_before).abs() < 1e-4,
            "outside query area must keep speed: before={outside_before} after={outside_after}"
        );
    }
}

impl CellViewer {
    pub(super) fn from_value(column: String, value: DbValue) -> Self {
        const MAX_TEXT_BYTES: usize = 64 * 1024;
        const MAX_BLOB_BYTES: usize = 16 * 1024;

        match value {
            DbValue::Null => Self {
                column,
                text: "NULL".into(),
                note: "NULL".into(),
                wrap: true,
            },
            DbValue::Integer(value) => Self {
                column,
                text: value.to_string(),
                note: "INTEGER".into(),
                wrap: true,
            },
            DbValue::Real(value) => Self {
                column,
                text: value.to_string(),
                note: "REAL".into(),
                wrap: true,
            },
            DbValue::Text(text) => {
                let chars = text.chars().count();
                let bytes = text.len();
                let truncated = bytes > MAX_TEXT_BYTES;
                let mut text = if truncated {
                    let mut end = MAX_TEXT_BYTES;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text[..end].to_string()
                } else {
                    text
                };
                if truncated {
                    text.push_str("\n…（预览已截断）");
                }
                Self {
                    column,
                    text,
                    note: format!(
                        "TEXT · {chars} 字符 / {bytes} 字节{}",
                        if truncated {
                            " · 仅显示前 64 KB"
                        } else {
                            ""
                        }
                    ),
                    wrap: true,
                }
            }
            DbValue::Blob(bytes) => {
                let truncated = bytes.len() > MAX_BLOB_BYTES;
                let shown = &bytes[..bytes.len().min(MAX_BLOB_BYTES)];
                let mut text = String::with_capacity(shown.len() * 4);
                for (offset, chunk) in shown.chunks(16).enumerate() {
                    let mut hex = String::with_capacity(48);
                    let mut ascii = String::with_capacity(16);
                    for byte in chunk {
                        hex.push_str(&format!("{byte:02x} "));
                        ascii.push(if byte.is_ascii_graphic() || *byte == b' ' {
                            *byte as char
                        } else {
                            '.'
                        });
                    }
                    text.push_str(&format!("{:08x}  {hex:<48}  {ascii}\n", offset * 16));
                }
                if truncated {
                    text.push_str("\n…（预览已截断）");
                }
                Self {
                    column,
                    text,
                    note: format!(
                        "BLOB · {} 字节{}",
                        bytes.len(),
                        if truncated {
                            " · 仅显示前 16 KB"
                        } else {
                            ""
                        }
                    ),
                    wrap: false,
                }
            }
        }
    }
}
