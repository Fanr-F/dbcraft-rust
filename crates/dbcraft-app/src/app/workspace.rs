//! Main workspace rendering: tabs, editor, plans, results and status bar.

use super::*;

impl DbCraftApp {
    pub(super) fn show_tabs(&mut self, ui: &mut egui::Ui) {
        #[derive(Clone, Copy)]
        enum TabMenuAction {
            Close(usize),
            CloseOthers(usize),
            CloseRight(usize),
            CloseAll,
            Duplicate(usize),
            Rename(usize),
            Cancel(usize),
        }

        let mut activate = None;
        let mut close = None;
        let mut new_tab = false;
        let mut rename_tab = None;
        let mut menu_action: Option<TabMenuAction> = None;
        let tokens = Tokens::of(ui.ctx());
        let dark = self.dark;
        let faint = faint_color(dark);
        let active = self.active_tab;
        let tab_count = self.tabs.len();

        egui::Frame::new()
            .fill(tokens.surface.panel)
            .inner_margin(egui::Margin {
                left: 8,
                right: 8,
                top: 4,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::horizontal()
                    .id_salt("query-tabs")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(3.0, 0.0);
                            for (index, tab) in self.tabs.iter().enumerate() {
                                let selected = active == Some(index);
                                let title = tab_title(tab);
                                let running = tab.job.is_some();
                                let failed = tab.error.is_some();
                                let dirty = (tab.file_path.is_some() && tab.editor.is_dirty())
                                    || tab
                                        .results
                                        .iter()
                                        .any(|grid| grid.pending_edits() > 0);
                                let is_table = tab.table.is_some()
                                    || tab.table_design.is_some();
                                let tab_id = tab.id;
                                let tab_name = tab.title.clone();
                                let font = egui::FontId::new(
                                    12.0,
                                    egui::FontFamily::Proportional,
                                );
                                let text_color = if selected {
                                    tokens.text.default
                                } else {
                                    tokens.text.muted
                                };
                                let galley = ui
                                    .painter()
                                    .layout_no_wrap(title, font, text_color);
                                let width = galley.size().x + 55.0;
                                let (rect, response) = ui.allocate_exact_size(
                                    egui::vec2(width, 30.0),
                                    egui::Sense::click(),
                                );
                                let hovered = response.hovered();
                                let close_rect = egui::Rect::from_center_size(
                                    egui::pos2(rect.right() - 4.0 - 8.5, rect.center().y),
                                    egui::vec2(17.0, 17.0),
                                );
                                let close_response = ui.interact(
                                    close_rect,
                                    ui.scope_id().with(("tab-close", tab.id)),
                                    egui::Sense::click(),
                                );
                                let close_hovered = close_response.hovered();
                                let painter = ui.painter();
                                if selected {
                                    painter.rect_filled(
                                        rect,
                                        egui::CornerRadius {
                                            nw: 7,
                                            ne: 7,
                                            sw: 0,
                                            se: 0,
                                        },
                                        tokens.surface.raised,
                                    );
                                    painter.rect_filled(
                                        egui::Rect::from_min_size(
                                            egui::pos2(rect.left() + 8.0, rect.top()),
                                            egui::vec2(rect.width() - 16.0, 2.0),
                                        ),
                                        egui::CornerRadius::same(1),
                                        tokens.accent.default,
                                    );
                                } else if hovered {
                                    painter.rect_filled(
                                        rect,
                                        egui::CornerRadius {
                                            nw: 7,
                                            ne: 7,
                                            sw: 0,
                                            se: 0,
                                        },
                                        mix_color(
                                            tokens.surface.panel,
                                            tokens.surface.raised,
                                            0.5,
                                        ),
                                    );
                                }
                                // Dialect colour bar (SQLite blue / MySQL amber / MSSQL purple).
                                let bar = egui::Rect::from_center_size(
                                    egui::pos2(rect.left() + 9.5, rect.center().y),
                                    egui::vec2(3.0, 14.0),
                                );
                                painter.rect_filled(
                                    bar,
                                    1.5,
                                    dialect_color(tab.kind, dark),
                                );
                                // Tab session state dot: running / failed / connected.
                                let dot_center =
                                    egui::pos2(rect.left() + 20.0, rect.center().y);
                                if running {
                                    painter.circle_filled(dot_center, 3.0, tokens.accent.default);
                                } else if failed {
                                    painter.circle_filled(dot_center, 3.0, tokens.status.danger);
                                } else {
                                    painter.circle_filled(dot_center, 3.0, tokens.status.success);
                                }
                                painter.galley(
                                    egui::pos2(
                                        rect.left() + 29.0,
                                        rect.center().y - galley.size().y / 2.0,
                                    ),
                                    galley,
                                    text_color,
                                );
                                if close_hovered {
                                    painter.rect_filled(close_rect, 4.0, tokens.border.default);
                                }
                                if dirty && !close_hovered {
                                    painter.circle_filled(
                                        close_rect.center(),
                                        3.5,
                                        tokens.status.warning,
                                    );
                                } else {
                                    Icon::Close.paint(
                                        painter,
                                        close_rect,
                                        if close_hovered {
                                            tokens.text.default
                                        } else {
                                            faint
                                        },
                                    );
                                }
                                let close_clicked = close_response
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(if dirty {
                                        "关闭（有未保存的 SQL 或未提交修改）"
                                    } else {
                                        "关闭"
                                    })
                                    .clicked();
                                if close_clicked {
                                    close = Some(index);
                                } else {
                                    let response = response
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let menu_response = response.clone();
                                    menu_response.context_menu(|ui| {
                                        if ui.button("关闭").clicked() {
                                            menu_action = Some(TabMenuAction::Close(index));
                                            ui.close();
                                        }
                                        if ui
                                            .add_enabled(
                                                tab_count > 1,
                                                egui::Button::new("关闭其他"),
                                            )
                                            .clicked()
                                        {
                                            menu_action =
                                                Some(TabMenuAction::CloseOthers(index));
                                            ui.close();
                                        }
                                        if ui
                                            .add_enabled(
                                                index + 1 < tab_count,
                                                egui::Button::new("关闭右侧"),
                                            )
                                            .clicked()
                                        {
                                            menu_action =
                                                Some(TabMenuAction::CloseRight(index));
                                            ui.close();
                                        }
                                        if ui
                                            .button(
                                                egui::RichText::new("全部关闭").color(
                                                    mix_color(
                                                        tokens.status.danger,
                                                        tokens.text.strong,
                                                        0.25,
                                                    ),
                                                ),
                                            )
                                            .clicked()
                                        {
                                            menu_action = Some(TabMenuAction::CloseAll);
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui
                                            .add_enabled(
                                                !is_table,
                                                egui::Button::new("复制标签"),
                                            )
                                            .clicked()
                                        {
                                            menu_action =
                                                Some(TabMenuAction::Duplicate(index));
                                            ui.close();
                                        }
                                        if ui.button("重命名").clicked() {
                                            menu_action = Some(TabMenuAction::Rename(index));
                                            ui.close();
                                        }
                                        if running {
                                            ui.separator();
                                            if ui
                                                .button(
                                                    egui::RichText::new("取消查询").color(
                                                        mix_color(
                                                            tokens.status.danger,
                                                            tokens.text.strong,
                                                            0.25,
                                                        ),
                                                    ),
                                                )
                                                .clicked()
                                            {
                                                menu_action =
                                                    Some(TabMenuAction::Cancel(index));
                                                ui.close();
                                            }
                                        }
                                    });
                                    if response.clicked() {
                                        activate = Some(index);
                                    }
                                    if response.double_clicked() {
                                        rename_tab = Some(TabRenameDraft {
                                            tab_id,
                                            name: tab_name,
                                        });
                                    }
                                }
                            }
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(26.0, 26.0),
                                egui::Sense::click(),
                            );
                            let hovered = response.hovered();
                            let painter = ui.painter();
                            if hovered {
                                painter.rect_filled(rect, 6.0, tokens.border.default);
                            }
                            Icon::Plus.paint(
                                painter,
                                rect.shrink(4.0),
                                if hovered { tokens.text.default } else { tokens.text.muted },
                            );
                            if response
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("新建查询")
                                .clicked()
                            {
                                new_tab = true;
                            }
                        });
                    });
            });
        let (line, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().rect_filled(line, 0.0, tokens.border.default);

        if let Some(action) = menu_action {
            match action {
                TabMenuAction::Close(index) => self.close_tab(index),
                TabMenuAction::CloseOthers(index) => self.close_other_tabs(index),
                TabMenuAction::CloseRight(index) => self.close_tabs_to_right(index),
                TabMenuAction::CloseAll => self.close_all_tabs(),
                TabMenuAction::Duplicate(index) => self.duplicate_tab(index),
                TabMenuAction::Rename(index) => {
                    if let Some(tab) = self.tabs.get(index) {
                        self.tab_rename_dialog = Some(TabRenameDraft {
                            tab_id: tab.id,
                            name: tab.title.clone(),
                        });
                    }
                }
                TabMenuAction::Cancel(index) => {
                    if let Some(tab) = self.tabs.get_mut(index)
                        && let Some(job) = &tab.job
                    {
                        job.cancel();
                        tab.summary = "正在取消…".into();
                    }
                }
            }
        }
        if let Some(index) = activate {
            self.active_tab = Some(index);
        }
        if let Some(index) = close {
            self.close_tab(index);
        }
        if new_tab {
            self.new_query();
        }
        if let Some(draft) = rename_tab {
            self.tab_rename_dialog = Some(draft);
        }
    }

    pub(super) fn show_tab_rename_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.tab_rename_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancelled = false;
        reference_window("重命名标签")
            .open(&mut open)
            .default_width(360.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut draft.name)
                        .desired_width(f32::INFINITY)
                        .hint_text("留空恢复默认名称"),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("保存").clicked() {
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });
        if save {
            if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == draft.tab_id) {
                let name = draft.name.trim();
                tab.title = if name.is_empty() {
                    format!("查询 {}", tab.id)
                } else {
                    name.to_string()
                };
            }
        } else if open && !cancelled {
            self.tab_rename_dialog = Some(draft);
        }
    }

    pub(super) fn show_active_editor(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.active_tab else {
            ui.centered_and_justified(|ui| {
                ui.weak("打开数据库或新建查询开始工作");
            });
            return;
        };
        if index >= self.tabs.len() {
            self.active_tab = None;
            return;
        }

        let mut toggle_run = false;
        let mut toolbar_new_query = false;
        let mut toolbar_open_sql = false;
        let mut toolbar_save_sql = false;
        let mut toolbar_save_sql_as = false;
        let mut toolbar_open_recent: Option<PathBuf> = None;
        let recent_sql = self.settings.recent_sql_files.clone();
        let mut snippet_record: Option<String> = None;
        let mut reopen_after_snippet = false;
        let mut reload_table = false;
        let mut save_edits = false;
        let mut format = false;
        let mut build_plan = false;
        let mut actual_plan = false;
        let mut open_filter = false;
        let mut delete_rows = false;
        let mut run_current = false;
        let mut goto_definition = false;
        let mut tx_action: Option<MssqlTxAction> = None;
        let mut switch_db: Option<String> = None;
        let (database_choices, current_database, tab_read_only) = {
            let tab = &self.tabs[index];
            let read_only = self
                .connections
                .get(tab.connection_id)
                .is_some_and(|profile| profile.read_only);
            match self.metadata.get(&tab.connection_id) {
                Some(metadata) => (
                    metadata.databases.clone(),
                    metadata.current_database.clone(),
                    read_only,
                ),
                None => (Vec::new(), None, read_only),
            }
        };
        {
            let tab = &mut self.tabs[index];
            let running = tab.job.is_some();

            if let Some(table) = tab.table.as_mut() {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("表数据");
                    ui.weak(&table.table);
                    ui.separator();
                    if ui.button("刷新").clicked() {
                        reload_table = true;
                    }
                    if ui
                        .add_enabled(table.page > 0, egui::Button::new("上一页"))
                        .clicked()
                    {
                        table.page = table.page.saturating_sub(1);
                        reload_table = true;
                    }
                    if ui.button("下一页").clicked() {
                        table.page += 1;
                        reload_table = true;
                    }
                    ui.label(format!("第 {} 页", table.page + 1));
                    ui.separator();
                    ui.label("每页");
                    let current = table.page_size;
                    egui::ComboBox::from_id_salt(("page-size", tab.id))
                        .selected_text(current.to_string())
                        .show_ui(ui, |ui| {
                            for size in [50usize, 200, 500] {
                                if ui
                                    .selectable_value(&mut table.page_size, size, size.to_string())
                                    .clicked()
                                {
                                    table.page = 0;
                                    reload_table = true;
                                }
                            }
                        });
                    ui.separator();
                    ui.label("WHERE");
                    let response =
                        ui.add(egui::TextEdit::singleline(&mut table.filter).desired_width(160.0));
                    if response.lost_focus()
                        && ui.ctx().input(|input| input.key_pressed(egui::Key::Enter))
                    {
                        table.page = 0;
                        reload_table = true;
                    }
                    if ui.button("应用").clicked() {
                        table.page = 0;
                        reload_table = true;
                    }
                    ui.separator();
                    if ui
                        .button(format!("筛选 ({})", table.filters.len()))
                        .clicked()
                    {
                        open_filter = true;
                    }
                    if !table.filters.is_empty() && ui.small_button("清除筛选").clicked() {
                        table.filters.clear();
                        table.page = 0;
                        reload_table = true;
                    }
                    if !table.sort.is_empty() {
                        ui.separator();
                        let label = table
                            .sort
                            .iter()
                            .map(|spec| {
                                format!(
                                    "{} {}",
                                    spec.column,
                                    if spec.descending { "↓" } else { "↑" }
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        ui.weak(format!("排序：{label}"));
                        if ui.small_button("清除排序").clicked() {
                            table.sort.clear();
                            table.page = 0;
                            reload_table = true;
                        }
                    }
                });

                ui.horizontal_wrapped(|ui| {
                    let selected = tab.selected_result;
                    let has_result = tab
                        .results
                        .get(selected)
                        .is_some_and(ResultGrid::has_result);
                    let editable = tab
                        .results
                        .get(selected)
                        .is_some_and(ResultGrid::is_editable);
                    if editable {
                        let mut editing =
                            tab.results.get(selected).is_some_and(ResultGrid::editing);
                        if ui.checkbox(&mut editing, "编辑数据").changed() {
                            if let Some(grid) = tab.results.get_mut(selected) {
                                grid.set_editing(editing);
                            }
                            table.editing = editing;
                        }
                        let pending = tab
                            .results
                            .get(selected)
                            .map(ResultGrid::pending_edits)
                            .unwrap_or(0);
                        if ui
                            .add_enabled(
                                editing && pending > 0 && tab.job.is_none(),
                                egui::Button::new(format!("保存修改 ({pending})")),
                            )
                            .clicked()
                        {
                            save_edits = true;
                        }
                        if ui
                            .add_enabled(
                                editing && pending > 0 && tab.job.is_none(),
                                egui::Button::new("放弃修改"),
                            )
                            .clicked()
                        {
                            if let Some(grid) = tab.results.get_mut(selected) {
                                grid.clear_edits();
                            }
                            reload_table = true;
                        }
                        let (can_undo, can_redo) = tab
                            .results
                            .get(selected)
                            .map(|grid| (grid.undo_depth(), grid.redo_depth()))
                            .unwrap_or((0, 0));
                        if ui
                            .add_enabled(
                                editing && can_undo > 0,
                                egui::Button::new(format!("撤销 ({can_undo})")),
                            )
                            .on_hover_text("Ctrl+Z")
                            .clicked()
                            && let Some(grid) = tab.results.get_mut(selected)
                        {
                            grid.undo();
                        }
                        if ui
                            .add_enabled(
                                editing && can_redo > 0,
                                egui::Button::new(format!("重做 ({can_redo})")),
                            )
                            .on_hover_text("Ctrl+Y / Ctrl+Shift+Z")
                            .clicked()
                            && let Some(grid) = tab.results.get_mut(selected)
                        {
                            grid.redo();
                        }
                        if let Some(notice) = tab
                            .results
                            .get(selected)
                            .and_then(|grid| grid.action_notice())
                        {
                            ui.weak(notice);
                        }
                        if let Some(rowid) = &table.rowid {
                            ui.weak(format!("无主键：使用隐藏的 {rowid} 定位行"));
                        } else if !table.pk_columns.is_empty() {
                            ui.weak(format!("主键：{}", table.pk_columns.join(", ")));
                        }
                        let _ = ui
                            .add_enabled(false, egui::Button::new("新增行"))
                            .on_hover_text("新增行已禁用");
                        let selected_count = tab
                            .results
                            .get_mut(selected)
                            .map(ResultGrid::selected_row_count)
                            .unwrap_or(0);
                        if ui
                            .add_enabled(
                                selected_count > 0 && tab.job.is_none(),
                                egui::Button::new(format!("删除选中 ({selected_count})")),
                            )
                            .clicked()
                        {
                            delete_rows = true;
                        }
                    } else if has_result && !supports_inline_edit(table.kind) {
                        ui.weak(format!("{} 表数据目前为只读", table.kind.label()));
                    } else if has_result {
                        ui.weak("该表没有主键，暂不支持内联编辑");
                    }
                });
                ui.separator();
            }

            {
                let tokens = Tokens::of(ui.ctx());
                let (bar_rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 38.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(bar_rect, 0.0, tokens.surface.panel);
                ui.painter().hline(
                    bar_rect.x_range(),
                    bar_rect.bottom(),
                    egui::Stroke::new(1.0, tokens.border.default),
                );
                let inner_rect = bar_rect.shrink2(egui::vec2(10.0, 4.0));
                let mut bar = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner_rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                bar.set_clip_rect(ui.clip_rect().intersect(bar_rect));
                bar.spacing_mut().item_spacing.x = 8.0;
                let bar_ui = &mut bar;
                if pane_run_button(bar_ui, running, true, &tokens)
                    .on_hover_text(if running {
                        "取消当前查询（F5）"
                    } else {
                        "执行 SQL（F5 / Ctrl+Enter）"
                    })
                    .clicked()
                {
                    toggle_run = true;
                }
                let can_plan = matches!(
                    tab.dialect,
                    Dialect::Sqlite | Dialect::MySql | Dialect::MsSql
                );
                let actual_block_reason =
                    actual_plan_unavailable_reason(tab.kind, tab_read_only);
                let can_actual_plan = actual_block_reason.is_none();
                let plan_response = pane_plan_button(
                    bar_ui,
                    tab.plan_actual,
                    !running && can_plan,
                    &tokens,
                );
                let plan_response = if can_plan {
                    plan_response.on_hover_text("查看执行计划（估计 / 实际）")
                } else {
                    plan_response.on_disabled_hover_text("执行计划目前支持 SQLite / MySQL / MSSQL")
                };
                egui::Popup::menu(&plan_response).show(|ui| {
                    if ui.button("估计执行计划（不执行）").clicked() {
                        build_plan = true;
                        ui.close();
                    }
                    let actual_label = if let Some(reason) = actual_block_reason {
                        if tab.kind == ConnectionKind::Sqlite {
                            "实际执行计划（SQLite 不支持）"
                        } else {
                            let _ = reason;
                            "实际执行计划（只读连接不支持）"
                        }
                    } else {
                        "实际执行计划（会执行 SELECT）"
                    };
                    if ui
                        .add_enabled(can_actual_plan, egui::Button::new(actual_label))
                        .on_disabled_hover_text(
                            actual_block_reason.unwrap_or("当前连接不支持实际执行计划"),
                        )
                        .clicked()
                    {
                        actual_plan = true;
                        ui.close();
                    }
                });
                if tab.kind != ConnectionKind::Sqlite && tab.table.is_none() {
                    let selected = current_database
                        .clone()
                        .or_else(|| database_choices.first().cloned())
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt(("tab-database", tab.id))
                        .selected_text(egui::RichText::new(selected).size(11.0))
                        .width(122.0)
                        .show_ui(bar_ui, |ui| {
                            for database in &database_choices {
                                let is_current = current_database.as_deref()
                                    == Some(database.as_str());
                                if ui.selectable_label(is_current, database).clicked()
                                    && !is_current
                                {
                                    switch_db = Some(database.clone());
                                    ui.close();
                                }
                            }
                        });
                }
                if pane_button(bar_ui, "新建查询", PaneButtonKind::Default, true, &tokens)
                    .on_hover_text("新建查询")
                    .clicked()
                {
                    toolbar_new_query = true;
                }
                if pane_button(bar_ui, "打开 SQL", PaneButtonKind::Default, true, &tokens)
                    .on_hover_text("打开 SQL 文件")
                    .clicked()
                {
                    toolbar_open_sql = true;
                }
                if pane_button(bar_ui, "保存 SQL", PaneButtonKind::Default, true, &tokens)
                    .on_hover_text("保存 SQL 文件（Ctrl+S）")
                    .clicked()
                {
                    toolbar_save_sql = true;
                }
                if pane_button(bar_ui, "另存为", PaneButtonKind::Default, true, &tokens)
                    .on_hover_text("另存为 SQL 文件")
                    .clicked()
                {
                    toolbar_save_sql_as = true;
                }
                if !recent_sql.is_empty() {
                    egui::ComboBox::from_id_salt(("recent-sql-files", tab.id))
                        .selected_text(egui::RichText::new("最近文件…").size(11.0))
                        .width(96.0)
                        .show_ui(bar_ui, |ui| {
                            for path in &recent_sql {
                                if ui
                                    .button(file_label(Path::new(path)))
                                    .on_hover_text(path)
                                    .clicked()
                                {
                                    toolbar_open_recent = Some(PathBuf::from(path));
                                    ui.close();
                                }
                            }
                        });
                }
                if pane_button(bar_ui, "格式化", PaneButtonKind::Default, !running, &tokens)
                    .on_hover_text("格式化 SQL（有选区只格式化选区；Shift+Alt+F）")
                    .clicked()
                {
                    format = true;
                }
                if tab.kind == ConnectionKind::Mssql {
                    if tab.in_transaction {
                        compact_badge(
                            bar_ui,
                            "事务中",
                            tokens.status.warning,
                            &tokens,
                        );
                        if pane_button(
                            bar_ui,
                            "提交",
                            PaneButtonKind::Default,
                            !running,
                            &tokens,
                        )
                        .on_hover_text("COMMIT TRANSACTION")
                        .clicked()
                        {
                            tx_action = Some(MssqlTxAction::Commit);
                        }
                        if pane_button(
                            bar_ui,
                            "回滚",
                            PaneButtonKind::Danger,
                            !running,
                            &tokens,
                        )
                        .on_hover_text("ROLLBACK TRANSACTION")
                        .clicked()
                        {
                            tx_action = Some(MssqlTxAction::Rollback);
                        }
                    } else if pane_button(
                        bar_ui,
                        "开始事务",
                        PaneButtonKind::Default,
                        !running && tab.job.is_none(),
                        &tokens,
                    )
                    .on_hover_text("在当前标签的 MSSQL 连接上执行 BEGIN TRANSACTION")
                    .clicked()
                    {
                        tx_action = Some(MssqlTxAction::Begin);
                    }
                }
                let dialect_label = match tab.kind {
                    ConnectionKind::Sqlite => "SQLite",
                    ConnectionKind::Mysql => "MySQL",
                    ConnectionKind::Mssql => "T-SQL",
                };
                pane_chip(bar_ui, dialect_label, &tokens);
                bar_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tab.error.is_some() {
                        compact_badge(ui, "执行失败", tokens.status.danger, &tokens);
                    } else {
                        compact_badge(
                            ui,
                            &format!("{dialect_label} 会话"),
                            tokens.status.success,
                            &tokens,
                        );
                    }
                });
            }

            let shortcuts_enabled = !self.show_settings;
            let f5 = shortcuts_enabled && ui.ctx().input(|input| input.key_pressed(egui::Key::F5));
            let run_shortcut = shortcuts_enabled
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.run);
            let format_key = shortcuts_enabled
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.format);
            let plan_key = shortcuts_enabled
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.explain);
            if f5 {
                toggle_run = true;
            }
            if run_shortcut {
                run_current = true;
            }
            if format_key {
                format = true;
            }
            if plan_key {
                build_plan = true;
            }

            let editor_id = egui::Id::unique(("egui_pop_editors", tab.editor.id()));
            let editor_focused =
                shortcuts_enabled && ui.memory(|memory| memory.has_focus(editor_id));
            if editor_focused
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.definition)
            {
                goto_definition = true;
            }
            if editor_focused
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.complete)
            {
                if let Some((modifiers, key)) =
                    shortcut_to_egui(&self.settings.shortcuts.complete)
                {
                    ui.ctx().input_mut(|input| {
                        input.consume_key(modifiers, key);
                    });
                }
                tab.editor.request_completion();
            }
            let tab_pressed = editor_focused
                && !tab.editor.completion_open()
                && ui.input(|input| {
                    input.key_pressed(egui::Key::Tab) && !input.modifiers.any()
                });
            if tab_pressed {
                let expansion = if self.settings.completion_enabled {
                    snippet_word(&tab.editor).and_then(|(replace, selected, word)| {
                        if word.chars().count() < 2 {
                            return None;
                        }
                        find_snippet_entry(&self.settings.custom_snippets, tab.dialect, &word)
                            .map(|(body, id)| (replace, selected, body, id.map(str::to_string)))
                    })
                } else {
                    None
                };
                if let Some((replace, selected, body, id)) = expansion {
                    if let Some(id) = id {
                        snippet_record = Some(id);
                    }
                    ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
                    });
                    let expanded = expand_snippet_full(body, &selected);
                    let start = pos_to_char_index(&tab.editor.text(), replace.span().start);
                    tab.editor.set_selection(replace);
                    let _ = tab.editor.insert(
                        None,
                        &expanded.text,
                        EditKind::Completion,
                        "snippet",
                    );
                    let text = tab.editor.text();
                    tab.snippet_text_len = text.chars().count();
                    let mut stops: Vec<(usize, usize)> = expanded
                        .stops
                        .iter()
                        .map(|stop| (start + stop.start, start + stop.end))
                        .collect();
                    let clamp_range = |(from, to): (usize, usize), length: usize| {
                        (from.min(length), to.min(length))
                    };
                    if let Some(selection) = expanded.selection {
                        let (from, to) = clamp_range(
                            (start + selection.0, start + selection.1),
                            tab.snippet_text_len,
                        );
                        tab.editor.set_selection(Selection::new(
                            char_index_to_pos(&text, from),
                            char_index_to_pos(&text, to),
                        ));
                        tab.snippet_jumps = stops;
                    } else if let Some(first) = stops.first().copied() {
                        let (from, to) = clamp_range(first, tab.snippet_text_len);
                        tab.editor.set_selection(Selection::new(
                            char_index_to_pos(&text, from),
                            char_index_to_pos(&text, to),
                        ));
                        tab.snippet_jumps = stops.split_off(1);
                    } else {
                        tab.snippet_jumps.clear();
                    }
                    if tab.editor.selection().is_empty()
                        && self.settings.completion_enabled
                        && self.settings.completion_auto_trigger
                    {
                        reopen_after_snippet = true;
                    }
                } else if !tab.snippet_jumps.is_empty() {
                    ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
                    });
                    let text = tab.editor.text();
                    let length = text.chars().count();
                    let delta = length as isize - tab.snippet_text_len as isize;
                    for stop in &mut tab.snippet_jumps {
                        stop.0 = (stop.0 as isize + delta).max(0) as usize;
                        stop.1 = (stop.1 as isize + delta).max(0) as usize;
                    }
                    let (from, to) = tab.snippet_jumps.remove(0);
                    tab.editor.set_selection(Selection::new(
                        char_index_to_pos(&text, from.min(length)),
                        char_index_to_pos(&text, to.min(length)),
                    ));
                    tab.snippet_text_len = length;
                }
            }

            let height = ui.available_height().max(220.0);
            let output = CodeEditor::new()
                .label(&tab.title)
                .height(height)
                .show(ui, &tab.editor);
            for signal in &output.signals {
                if let egui_pop_editors::Signal::SnippetAccepted { id, remaining } = signal {
                    let text = tab.editor.text();
                    tab.snippet_text_len = text.chars().count();
                    tab.snippet_jumps = remaining
                        .iter()
                        .map(|span| {
                            (
                                pos_to_char_index(&text, span.start),
                                pos_to_char_index(&text, span.end),
                            )
                        })
                        .collect();
                    if let Some(id) = id {
                        snippet_record.get_or_insert_with(|| id.clone());
                    }
                    if tab.editor.selection().is_empty()
                        && self.settings.completion_enabled
                        && self.settings.completion_auto_trigger
                    {
                        reopen_after_snippet = true;
                    }
                }
            }
            let has_selection = !tab.editor.selection().is_empty();
            output.response.context_menu(|ui| {
                if ui.button("执行 SQL").clicked() {
                    run_current = true;
                    ui.close();
                }
                if ui.button("查看执行计划").clicked() {
                    build_plan = true;
                    ui.close();
                }
                if ui.button("格式化 SQL").clicked() {
                    format = true;
                    ui.close();
                }
                if ui.button("转到定义").clicked() {
                    goto_definition = true;
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(has_selection, egui::Button::new("复制"))
                    .clicked()
                {
                    let text = tab.editor.selected_text();
                    if !text.is_empty() {
                        ui.ctx().copy_text(text);
                    }
                    tab.editor.request_focus();
                    ui.close();
                }
                if ui
                    .add_enabled(has_selection, egui::Button::new("剪切"))
                    .clicked()
                {
                    let text = tab.editor.selected_text();
                    if !text.is_empty() {
                        ui.ctx().copy_text(text);
                        let _ = tab
                            .editor
                            .insert(None, "", EditKind::Cut, "context-menu");
                    }
                    tab.editor.request_focus();
                    ui.close();
                }
                if ui.button("粘贴").clicked() {
                    let pasted = arboard::Clipboard::new()
                        .ok()
                        .and_then(|mut clipboard| clipboard.get_text().ok());
                    if let Some(text) = pasted.filter(|text| !text.is_empty()) {
                        let text = text.replace("\r\n", "\n");
                        let _ = tab
                            .editor
                            .insert(None, &text, EditKind::Paste, "context-menu");
                    }
                    tab.editor.request_focus();
                    ui.close();
                }
            });
        }

        if let Some(id) = snippet_record {
            dbcraft_storage::record_snippet_usage(
                &mut self.settings.snippet_usage,
                &id,
                now_millis(),
            );
            self.save_settings();
            let jumps = self.tabs[index].snippet_jumps.clone();
            let text_len = self.tabs[index].snippet_text_len;
            self.rebuild_all_editors();
            self.tabs[index].snippet_jumps = jumps;
            self.tabs[index].snippet_text_len = text_len;
        }
        if reopen_after_snippet {
            self.tabs[index].editor.request_completion_auto();
        }
        if let Some(database) = switch_db {
            self.switch_tab_database(index, database);
        }
        if run_current && self.tabs[index].job.is_none() {
            self.start_run_at_cursor(index);
        } else if format && self.tabs[index].job.is_none() {
            self.format_tab(index);
        }
        if build_plan && self.tabs[index].job.is_none() {
            self.build_plan(index);
            self.tabs[index].result_pane = ResultPane::Plan;
        }
        if actual_plan && self.tabs[index].job.is_none() {
            self.pending_actual_plan = Some(index);
        }
        if goto_definition && self.tabs[index].job.is_none() {
            self.goto_definition(index);
        }
        if let Some(action) = tx_action
            && self.tabs[index].job.is_none()
        {
            self.run_mssql_tx_action(index, action);
        }
        if open_filter {
            self.open_filter_dialog(index);
        }
        if delete_rows {
            self.request_delete(index);
        }
        if save_edits {
            self.request_save_table_edits(index, false);
        } else if reload_table {
            self.run_table_query(index);
        } else if toggle_run {
            self.start_or_cancel(index);
        }
        if toolbar_new_query {
            self.new_query();
        }
        if toolbar_open_sql {
            self.open_sql_dialog();
        }
        if toolbar_save_sql {
            self.save_sql(false);
        }
        if toolbar_save_sql_as {
            self.save_sql(true);
        }
        if let Some(path) = toolbar_open_recent {
            self.open_sql_path(path);
        }
    }

    pub(super) fn run_mssql_tx_action(&mut self, index: usize, action: MssqlTxAction) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if tab.kind != ConnectionKind::Mssql || tab.job.is_some() {
            return;
        }
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        match session.execute(mssql_tx_sql(action), 1) {
            Ok(_) => {
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.in_transaction = matches!(action, MssqlTxAction::Begin);
                }
                self.status = match action {
                    MssqlTxAction::Begin => "已开始事务",
                    MssqlTxAction::Commit => "事务已提交",
                    MssqlTxAction::Rollback => "事务已回滚",
                }
                .into();
            }
            Err(error) => {
                self.status = format!("{}失败：{error}", action.label());
            }
        }
    }

    pub(super) fn build_plan(&mut self, index: usize) {
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if !matches!(
            tab.kind,
            ConnectionKind::Sqlite | ConnectionKind::Mysql | ConnectionKind::Mssql
        ) {
            tab.plan_blocks.clear();
            tab.plan_error = Some("执行计划目前支持 SQLite / MySQL / MSSQL".into());
            tab.plan_elapsed_ms = 0.0;
            tab.plan_actual = false;
            tab.plan_index_notice = None;
            return;
        }
        let source = plan_sql_source(&tab.editor.text(), &tab.editor.selected_text());
        let statements = match prepare_plan_statements(&source, tab.dialect) {
            Ok(statements) => statements,
            Err(error) => {
                tab.plan_blocks.clear();
                tab.plan_error = Some(error);
                tab.plan_elapsed_ms = 0.0;
                tab.plan_actual = false;
                tab.plan_index_notice = None;
                return;
            }
        };
        let outcome = collect_plan_blocks_with_statements(
            session.as_ref(),
            tab.kind,
            tab.dialect,
            &statements,
            false,
            &mut tab.previous_plans,
        );
        tab.plan_blocks = outcome.blocks;
        tab.plan_elapsed_ms = outcome.elapsed_ms;
        tab.plan_error = None;
        tab.plan_actual = false;
        tab.plan_search.clear();
        tab.plan_min_cost = 0.0;
        tab.plan_index_notice = None;
    }

    /// Runs the statement for real and builds a plan from the engine's
    /// actual-execution output. The caller confirms with the user first.
    pub(super) fn build_actual_plan(&mut self, index: usize) {
        let read_only = self
            .tabs
            .get(index)
            .and_then(|tab| self.connections.get(tab.connection_id))
            .is_some_and(|profile| profile.read_only);
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if tab.job.is_some() {
            return;
        }
        if let Some(reason) = actual_plan_unavailable_reason(tab.kind, read_only) {
            tab.plan_blocks.clear();
            tab.plan_error = Some(reason.into());
            tab.plan_elapsed_ms = 0.0;
            tab.plan_actual = false;
            tab.plan_index_notice = None;
            return;
        }
        let source = plan_sql_source(&tab.editor.text(), &tab.editor.selected_text());
        let statements = match prepare_plan_statements(&source, tab.dialect) {
            Ok(statements) => statements,
            Err(error) => {
                tab.plan_blocks.clear();
                tab.plan_error = Some(error);
                tab.plan_elapsed_ms = 0.0;
                tab.plan_actual = false;
                tab.plan_index_notice = None;
                return;
            }
        };
        let outcome = collect_plan_blocks_with_statements(
            session.as_ref(),
            tab.kind,
            tab.dialect,
            &statements,
            true,
            &mut tab.previous_plans,
        );
        tab.plan_blocks = outcome.blocks;
        tab.plan_elapsed_ms = outcome.elapsed_ms;
        tab.plan_error = None;
        tab.plan_actual = true;
        tab.plan_search.clear();
        tab.plan_min_cost = 0.0;
        tab.plan_index_notice = None;
        self.status = if tab.plan_blocks.iter().all(PlanBlock::is_ok) {
            "已生成实际执行计划（语句已真正执行）".into()
        } else {
            "实际执行计划生成失败".into()
        };
    }

    pub(super) fn format_tab(&mut self, index: usize) {
        let keyword_case = self.settings.sql_keyword_case;
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let selection = tab.editor.selection();
        let source = if selection.is_empty() {
            tab.editor.text()
        } else {
            tab.editor.selected_text()
        };
        if source.trim().is_empty() {
            return;
        }
        let formatted = format_sql(&source, keyword_case);
        if selection.is_empty() {
            let _ = tab.editor.set_text(None, &formatted, "format");
        } else {
            let original = tab.editor.text();
            let start = pos_to_char_index(&original, selection.span().start);
            tab.editor.set_selection(selection);
            let _ = tab.editor.insert(None, &formatted, EditKind::Replace, "format");
            let updated = tab.editor.text();
            let end = start + formatted.chars().count();
            tab.editor.set_selection(Selection::new(
                char_index_to_pos(&updated, start),
                char_index_to_pos(&updated, end),
            ));
        }
        tab.summary = "已格式化".into();
    }

    pub(super) fn show_results(&mut self, ui: &mut egui::Ui) {
        let mut export: Option<ResultExportDraft> = None;
        let mut layout_update: Option<(String, GridLayoutSettings)> = None;
        let mut post_status: Option<String> = None;
        let mut activated_cell: Option<(String, DbValue)> = None;
        let mut sort_request: Option<(usize, String, bool)> = None;
        let mut view_toggle: Option<ResultPane> = None;
        let mut reload_table = false;
        let mut paste_clipboard = false;
        let mut delete_rows = false;
        let mut save_edits = false;

        if let Some(index) = self.active_tab {
            if index >= self.tabs.len() {
                self.active_tab = None;
                return;
            }
            let current_results_height = self.results_pane_current_height;
            let tokens = Tokens::of(ui.ctx());
            let tab = &mut self.tabs[index];
            let running = tab.job.is_some();
            let tab_id = tab.id;
            let show_plan = tab.result_pane == ResultPane::Plan;
            let requested_responses = tab.result_pane == ResultPane::Responses;
            let result_set_indices = result_set_indices(&tab.results);
            let response_indices = response_indices(&tab.results);
            // When a multi-statement script only produces execution responses
            // (SET/UPDATE/DDL), show the response tab instead of an empty
            // result pane. A single change statement keeps the reference
            // `.grid-empty` success view under the Results tab.
            let show_responses = !show_plan
                && (requested_responses
                    || (is_script_tab(tab)
                        && result_set_indices.is_empty()
                        && !response_indices.is_empty()));

            if let Some(table) = tab.table.as_mut() {
                let selected = tab.selected_result;
                let has_result = tab
                    .results
                    .get(selected)
                    .is_some_and(ResultGrid::has_result);
                let editable = tab
                    .results
                    .get(selected)
                    .is_some_and(ResultGrid::is_editable);
                let mut editing_now = tab
                    .results
                    .get(selected)
                    .is_some_and(ResultGrid::editing);
                let editing_toggle = editing_now;
                let pending = tab
                    .results
                    .get(selected)
                    .map(ResultGrid::pending_edits)
                    .unwrap_or(0);
                let (can_undo, can_redo) = tab
                    .results
                    .get(selected)
                    .map(|grid| (grid.undo_depth(), grid.redo_depth()))
                    .unwrap_or((0, 0));
                let selected_count = tab
                    .results
                    .get_mut(selected)
                    .map(ResultGrid::selected_row_count)
                    .unwrap_or(0);
                let action_notice = tab
                    .results
                    .get(selected)
                    .and_then(ResultGrid::action_notice)
                    .map(str::to_string);
                let header_hint = if running {
                    None
                } else if tab.error.is_some() && tab.results.is_empty() {
                    Some(("执行失败".to_string(), true))
                } else if let Some(grid) =
                    tab.results.get(selected).filter(|grid| grid.has_result())
                {
                    let hint = if grid.has_columns() {
                        format!("{} 行 · {:.0} ms", grid.row_count(), tab.last_run_ms)
                    } else {
                        format!("执行成功 · {} · {:.0} ms", grid.summary(), tab.last_run_ms)
                    };
                    Some((hint, false))
                } else {
                    Some(("尚未执行".to_string(), false))
                };
                let show_columns_hint = !editable && has_result;
                let read_only_hint = if table.read_only {
                    "当前为只读连接：禁止编辑数据与结构".to_string()
                } else if !supports_inline_edit(table.kind) {
                    format!("{} 表数据目前为只读", table.kind.label())
                } else {
                    "该表没有主键，暂不支持内联编辑".to_string()
                };
                let mut undo_clicked = false;
                let mut redo_clicked = false;
                let mut rollback_clicked = false;

                let header_rect = {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 38.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(rect, 0.0, tokens.surface.panel);
                    ui.painter().hline(
                        rect.x_range(),
                        rect.bottom(),
                        egui::Stroke::new(1.0, tokens.border.default),
                    );
                    rect
                };
                {
                    let mut bar = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(header_rect.shrink2(egui::vec2(10.0, 4.0)))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    bar.set_clip_rect(ui.clip_rect().intersect(header_rect));
                    bar.spacing_mut().item_spacing.x = 8.0;
                    bar.label(
                        egui::RichText::new("表数据")
                            .strong()
                            .color(tokens.text.default),
                    );
                    if running {
                        bar.spinner();
                        bar.label(
                            egui::RichText::new("执行中…")
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    } else if let Some((hint, failed)) = &header_hint {
                        if *failed {
                            compact_badge(&mut bar, hint, tokens.status.danger, &tokens);
                        } else {
                            bar.label(
                                egui::RichText::new(hint)
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        }
                    }
                }

                egui::Frame::new()
                    .fill(mix_color(tokens.surface.panel, tokens.surface.canvas, 0.35))
                    .inner_margin(egui::Margin {
                        left: 10,
                        right: 10,
                        top: 6,
                        bottom: 6,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = egui::vec2(7.0, 5.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(format!("表 {}", table.table))
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            if pane_button(ui, "刷新", PaneButtonKind::Default, !running, &tokens)
                                .on_hover_text("重新执行当前表查询")
                                .clicked()
                            {
                                reload_table = true;
                            }
                            if pane_button(
                                ui,
                                "上一页",
                                PaneButtonKind::Default,
                                !running && table.page > 0,
                                &tokens,
                            )
                            .on_hover_text("上一页")
                            .clicked()
                            {
                                table.page = table.page.saturating_sub(1);
                                reload_table = true;
                            }
                            ui.label(
                                egui::RichText::new(format!("第 {} 页", table.page + 1))
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            if pane_button(ui, "下一页", PaneButtonKind::Default, !running, &tokens)
                                .on_hover_text("下一页")
                                .clicked()
                            {
                                table.page += 1;
                                reload_table = true;
                            }
                            ui.label(
                                egui::RichText::new("每页")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let page_size = table.page_size;
                            egui::ComboBox::from_id_salt(("page-size", tab_id))
                                .selected_text(
                                    egui::RichText::new(page_size.to_string()).size(11.0),
                                )
                                .width(62.0)
                                .show_ui(ui, |ui| {
                                    for size in [50usize, 200, 500, 1000] {
                                        if ui
                                            .selectable_value(
                                                &mut table.page_size,
                                                size,
                                                size.to_string(),
                                            )
                                            .clicked()
                                        {
                                            table.page = 0;
                                            reload_table = true;
                                        }
                                    }
                                });

                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("排序")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let sort_columns: Vec<String> = table
                                .columns
                                .iter()
                                .map(|column| column.name.clone())
                                .collect();
                            let primary_sort = table.sort.first().cloned();
                            let sort_selected = primary_sort
                                .as_ref()
                                .map(|spec| spec.column.clone())
                                .unwrap_or_default();
                            egui::ComboBox::from_id_salt(("table-sort", tab_id))
                                .selected_text(
                                    egui::RichText::new(if sort_selected.is_empty() {
                                        "不排序".to_string()
                                    } else {
                                        sort_selected.clone()
                                    })
                                    .size(11.0),
                                )
                                .width(120.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(sort_selected.is_empty(), "不排序")
                                        .clicked()
                                    {
                                        table.sort.clear();
                                        table.page = 0;
                                        reload_table = true;
                                    }
                                    for column in &sort_columns {
                                        if ui
                                            .selectable_label(sort_selected == *column, column)
                                            .clicked()
                                        {
                                            let descending = primary_sort
                                                .as_ref()
                                                .is_some_and(|spec| {
                                                    spec.column.eq_ignore_ascii_case(column)
                                                        && spec.descending
                                                });
                                            table.sort = vec![SortSpec {
                                                column: column.clone(),
                                                descending,
                                            }];
                                            table.page = 0;
                                            reload_table = true;
                                        }
                                    }
                                });
                            if let Some(spec) = primary_sort.as_ref() {
                                if pane_button(
                                    ui,
                                    if spec.descending { "降序" } else { "升序" },
                                    PaneButtonKind::Default,
                                    !running,
                                    &tokens,
                                )
                                .on_hover_text("切换排序方向")
                                .clicked()
                                {
                                    if let Some(first) = table.sort.first_mut() {
                                        first.descending = !first.descending;
                                    }
                                    table.page = 0;
                                    reload_table = true;
                                }
                                for (position, spec) in table.sort.iter().enumerate() {
                                    compact_badge(
                                        ui,
                                        &format!(
                                            "{}. {} {}",
                                            position + 1,
                                            spec.column,
                                            if spec.descending { "↓" } else { "↑" }
                                        ),
                                        tokens.status.success,
                                        &tokens,
                                    );
                                }
                                if pane_button(
                                    ui,
                                    "清除排序",
                                    PaneButtonKind::Default,
                                    !running,
                                    &tokens,
                                )
                                .clicked()
                                {
                                    table.sort.clear();
                                    table.page = 0;
                                    reload_table = true;
                                }
                            }

                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("过滤")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let filter_columns: Vec<(String, String)> = table
                                .columns
                                .iter()
                                .map(|column| (column.name.clone(), column.data_type.clone()))
                                .collect();
                            let draft_column = if filter_columns
                                .iter()
                                .any(|(name, _)| *name == table.filter_column)
                            {
                                table.filter_column.clone()
                            } else {
                                filter_columns
                                    .first()
                                    .map(|(name, _)| name.clone())
                                    .unwrap_or_default()
                            };
                            if table.filter_column != draft_column {
                                table.filter_column = draft_column.clone();
                                if let Some((_, data_type)) = filter_columns
                                    .iter()
                                    .find(|(name, _)| *name == table.filter_column)
                                {
                                    table.filter_op = default_filter_op(data_type);
                                }
                            }
                            egui::ComboBox::from_id_salt(("filter-column", tab_id))
                                .selected_text(
                                    egui::RichText::new(if draft_column.is_empty() {
                                        "选择列".to_string()
                                    } else {
                                        draft_column.clone()
                                    })
                                    .size(11.0),
                                )
                                .width(112.0)
                                .show_ui(ui, |ui| {
                                    for (column, data_type) in &filter_columns {
                                        if ui
                                            .selectable_label(
                                                table.filter_column == *column,
                                                column,
                                            )
                                            .clicked()
                                        {
                                            table.filter_column = column.clone();
                                            table.filter_op = default_filter_op(data_type);
                                        }
                                    }
                                });
                            if !draft_column.is_empty() {
                                let data_type = filter_columns
                                    .iter()
                                    .find(|(name, _)| *name == draft_column)
                                    .map(|(_, data_type)| data_type.as_str())
                                    .unwrap_or("");
                                let operators = filter_ops_for_type(data_type);
                                egui::ComboBox::from_id_salt(("filter-op", tab_id))
                                    .selected_text(
                                        egui::RichText::new(table.filter_op.label()).size(11.0),
                                    )
                                    .width(86.0)
                                    .show_ui(ui, |ui| {
                                        for op in operators {
                                            ui.selectable_value(
                                                &mut table.filter_op,
                                                op,
                                                op.label(),
                                            );
                                        }
                                    });
                                if table.filter_op.needs_value() {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut table.filter_value)
                                            .hint_text("包含内容")
                                            .desired_width(100.0),
                                    );
                                }
                                if pane_button(
                                    ui,
                                    "添加条件",
                                    PaneButtonKind::Default,
                                    !running
                                        && (!table.filter_op.needs_value()
                                            || !table.filter_value.trim().is_empty()),
                                    &tokens,
                                )
                                .on_hover_text("添加条件（多个条件之间是 AND）")
                                .clicked()
                                {
                                    let data_type = filter_columns
                                        .iter()
                                        .find(|(name, _)| *name == table.filter_column)
                                        .map(|(_, data_type)| data_type.clone())
                                        .unwrap_or_default();
                                    table.filters.push(ColumnFilter {
                                        column: table.filter_column.clone(),
                                        data_type,
                                        op: table.filter_op,
                                        value: table.filter_value.trim().to_string(),
                                    });
                                    table.filter_value.clear();
                                    table.page = 0;
                                    reload_table = true;
                                }
                            }
                            let mut remove_filter = None;
                            for (filter_index, filter) in table.filters.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    compact_badge(
                                        ui,
                                        &format!(
                                            "{} {}{}",
                                            filter.column,
                                            filter.op.label(),
                                            if filter.value.is_empty() {
                                                String::new()
                                            } else {
                                                format!(" {}", filter.value)
                                            }
                                        ),
                                        tokens.status.success,
                                        &tokens,
                                    );
                                    if ui.small_button("×").on_hover_text("移除条件").clicked() {
                                        remove_filter = Some(filter_index);
                                    }
                                });
                            }
                            if let Some(filter_index) = remove_filter {
                                table.filters.remove(filter_index);
                                table.page = 0;
                                reload_table = true;
                            }
                            if !table.filters.is_empty()
                                && pane_button(ui, "清除", PaneButtonKind::Default, !running, &tokens)
                                    .clicked()
                            {
                                table.filters.clear();
                                table.page = 0;
                                reload_table = true;
                            }
                        });

                        if editable {
                            ui.add_space(2.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.checkbox(&mut editing_now, "编辑数据").changed() {
                                    // applied after the table borrow ends
                                }
                                if pending > 0 {
                                    compact_badge(
                                        ui,
                                        &format!("待提交 {pending} 项"),
                                        tokens.status.warning,
                                        &tokens,
                                    );
                                }
                                pane_button(
                                    ui,
                                    "新增行",
                                    PaneButtonKind::Default,
                                    false,
                                    &tokens,
                                )
                                .on_hover_text("新增行已禁用");
                                if pane_button(
                                    ui,
                                    "从 Excel 粘贴",
                                    PaneButtonKind::Default,
                                    editing_now && !running,
                                    &tokens,
                                )
                                .on_hover_text(
                                    "从 Excel / 剪贴板批量粘贴多行多列；从首个可写单元格开始写入待提交修改。按位置粘贴请用网格内 Ctrl+V",
                                )
                                .clicked()
                                {
                                    paste_clipboard = true;
                                }
                                if pane_button(
                                    ui,
                                    "撤销",
                                    PaneButtonKind::Default,
                                    editing_now && can_undo > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("撤销最近一步本地编辑（Ctrl+Z）")
                                .clicked()
                                {
                                    undo_clicked = true;
                                }
                                if pane_button(
                                    ui,
                                    "重做",
                                    PaneButtonKind::Default,
                                    editing_now && can_redo > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("重做（Ctrl+Y / Ctrl+Shift+Z）")
                                .clicked()
                                {
                                    redo_clicked = true;
                                }
                                let delete_label = if selected_count > 0 {
                                    format!("删除选中行 ({selected_count})")
                                } else {
                                    "删除选中行".to_string()
                                };
                                if pane_button(
                                    ui,
                                    &delete_label,
                                    PaneButtonKind::Default,
                                    selected_count > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("删除当前选中行，提交时执行 DELETE")
                                .clicked()
                                {
                                    delete_rows = true;
                                }
                                if let Some(rowid) = &table.rowid {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "无主键：使用隐藏的 {rowid} 定位行"
                                        ))
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                    );
                                } else if !table.pk_columns.is_empty() {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "主键：{}",
                                            table.pk_columns.join(", ")
                                        ))
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                    );
                                }
                                if pane_button(
                                    ui,
                                    "提交修改",
                                    PaneButtonKind::Run,
                                    editing_now && pending > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("在一个事务中提交全部修改")
                                .clicked()
                                {
                                    save_edits = true;
                                }
                                if pane_button(
                                    ui,
                                    "回滚",
                                    PaneButtonKind::Default,
                                    editing_now && pending > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("丢弃本次修改并重新加载")
                                .clicked()
                                {
                                    rollback_clicked = true;
                                }
                                if let Some(notice) = &action_notice {
                                    ui.label(
                                        egui::RichText::new(notice)
                                            .size(11.0)
                                            .color(tokens.text.muted),
                                    );
                                }
                            });
                        } else if show_columns_hint {
                            ui.label(
                                egui::RichText::new(&read_only_hint)
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        }
                    });
                let (line, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(line, 0.0, tokens.border.default);

                if editing_now != editing_toggle {
                    if let Some(grid) = tab.results.get_mut(selected) {
                        grid.set_editing(editing_now);
                    }
                    table.editing = editing_now;
                }
                if undo_clicked && let Some(grid) = tab.results.get_mut(selected) {
                    grid.undo();
                }
                if redo_clicked && let Some(grid) = tab.results.get_mut(selected) {
                    grid.redo();
                }
                if rollback_clicked {
                    if let Some(grid) = tab.results.get_mut(selected) {
                        grid.clear_edits();
                    }
                    table.editing = false;
                    reload_table = true;
                }
            }

            if tab.table.is_none() {
                let header_rect = {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 38.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(rect, 0.0, tokens.surface.panel);
                    ui.painter().hline(
                        rect.x_range(),
                        rect.bottom(),
                        egui::Stroke::new(1.0, tokens.border.default),
                    );
                    rect
                };
                {
                    let mut bar = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(header_rect.shrink2(egui::vec2(10.0, 4.0)))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    bar.set_clip_rect(ui.clip_rect().intersect(header_rect));
                    bar.spacing_mut().item_spacing.x = 2.0;
                    if result_view_tab(&mut bar, "结果", !show_plan && !show_responses, &tokens)
                        .clicked()
                    {
                        view_toggle = Some(ResultPane::Results);
                    }
                    if result_view_tab(&mut bar, "响应", show_responses, &tokens).clicked() {
                        view_toggle = Some(ResultPane::Responses);
                    }
                    if result_view_tab(&mut bar, "执行计划", show_plan, &tokens).clicked() {
                        view_toggle = Some(ResultPane::Plan);
                    }
                    bar.spacing_mut().item_spacing.x = 9.0;
                    bar.add_space(2.0);
                    if show_plan {
                        if let Some(error) = &tab.plan_error {
                            compact_badge(&mut bar, "执行计划失败", tokens.status.danger, &tokens);
                            if let Some(first) = error.lines().next() {
                                bar.label(
                                    egui::RichText::new(first)
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                );
                            }
                        } else if tab.plan_blocks.is_empty() {
                            bar.label(
                                egui::RichText::new("尚未生成执行计划")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        } else {
                            bar.label(
                                egui::RichText::new(format!(
                                    "{} · {}",
                                    plan_summary_text(&tab.plan_blocks, tab.plan_elapsed_ms),
                                    if tab.plan_actual { "实际计划" } else { "估计计划" }
                                ))
                                .size(11.0)
                                .color(tokens.text.muted),
                            );
                        }
                    } else if running {
                        bar.add(egui::Spinner::new().size(11.0));
                        bar.label(
                            egui::RichText::new("执行中…")
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    } else if is_script_tab(tab) {
                        let success = tab.results.len();
                        let failed = usize::from(tab.failed_statement.is_some());
                        let executed = success + failed;
                        let total = tab.statement_total.max(executed).max(1);
                        let mut hint = format!("{executed} / {total} 条 · 成功 {success}");
                        if failed > 0 {
                            hint.push_str(&format!(" · 失败 {failed}"));
                        }
                        hint.push_str(&format!(" · {:.0} ms", tab.last_run_ms));
                        bar.label(
                            egui::RichText::new(hint)
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    } else if tab.error.is_some() {
                        compact_badge(&mut bar, "执行失败", tokens.status.danger, &tokens);
                    } else if let Some(grid) = tab.results.first() {
                        let hint = if grid.has_columns() {
                            format!("{} 行 · {} ms", grid.row_count(), grid.elapsed_ms())
                        } else {
                            format!(
                                "执行成功 · {} 行受影响 · {} ms",
                                grid.affected_rows().unwrap_or(0),
                                grid.elapsed_ms()
                            )
                        };
                        bar.label(
                            egui::RichText::new(hint)
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    } else {
                        bar.label(
                            egui::RichText::new("尚未执行")
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    }
                }
                if show_plan {
                    render_plan_inline(ui, tab, &tokens);
                } else {
                    render_result_body(
                        ui,
                        tab,
                        &tokens,
                        &mut export,
                        &mut activated_cell,
                        &mut sort_request,
                        if show_responses {
                            ResultBodyMode::Responses
                        } else {
                            ResultBodyMode::ResultSets
                        },
                        &mut self.results_pane_height,
                        current_results_height,
                    );
                }
            } else {
                render_result_body(
                    ui,
                    tab,
                    &tokens,
                    &mut export,
                    &mut activated_cell,
                    &mut sort_request,
                    ResultBodyMode::All,
                    &mut self.results_pane_height,
                    current_results_height,
                );
            }

            if let Some(view) = view_toggle {
                tab.result_pane = view;
            }
            for grid in &mut tab.results {
                if let Some(update) = grid.take_layout_update() {
                    layout_update = Some(update);
                }
                if tab.table.is_some() && grid.take_delete_request() {
                    delete_rows = true;
                }
            }
            if paste_clipboard {
                let pasted = arboard::Clipboard::new()
                    .ok()
                    .and_then(|mut clipboard| clipboard.get_text().ok())
                    .unwrap_or_default();
                post_status = Some(if pasted.is_empty() {
                    "剪贴板没有可粘贴的文本".into()
                } else {
                    let selected = tab.selected_result;
                    let count = tab
                        .results
                        .get_mut(selected)
                        .map(|grid| grid.paste_clipboard_at_start(&pasted))
                        .unwrap_or(0);
                    if count > 0 {
                        format!("已粘贴 {count} 个单元格（待提交修改）")
                    } else {
                        "没有可粘贴的单元格，或当前网格不在编辑状态".into()
                    }
                });
            }
            if let Some((column, value)) = activated_cell {
                self.cell_viewer = Some(CellViewer::from_value(column, value));
            }
            if let Some((result_index, column, shift)) = sort_request {
                self.handle_sort_request(index, result_index, column, shift);
            }
            if let Some(request) = export {
                self.result_export_dialog = Some(request);
            }
            if reload_table {
                self.run_table_query(index);
            } else if save_edits {
                self.request_save_table_edits(index, false);
            }
            if delete_rows {
                self.request_delete(index);
            }
        } else {
            ui.weak("没有打开的查询");
        }
        if let Some((key, layout)) = layout_update {
            self.settings.grid_layouts.insert(key, layout);
            self.save_settings();
        }
        if let Some(message) = post_status {
            self.status = message;
        }
    }

    pub(super) fn handle_sort_request(
        &mut self,
        tab_index: usize,
        result_index: usize,
        column: String,
        shift: bool,
    ) {
        if tab_index >= self.tabs.len() {
            return;
        }
        if self.tabs[tab_index].job.is_some() {
            return;
        }
        if self.tabs[tab_index]
            .results
            .get(result_index)
            .is_some_and(|grid| grid.pending_edits() > 0)
        {
            self.status = "请先保存或放弃修改后再排序".into();
            return;
        }
        let Some(table) = self.tabs[tab_index].table.as_mut() else {
            return;
        };

        if shift {
            if let Some(existing) = table
                .sort
                .iter_mut()
                .find(|spec| spec.column.eq_ignore_ascii_case(&column))
            {
                existing.descending = !existing.descending;
            } else {
                table.sort.push(SortSpec {
                    column,
                    descending: false,
                });
            }
        } else if table.sort.len() == 1 && table.sort[0].column.eq_ignore_ascii_case(&column) {
            table.sort[0].descending = !table.sort[0].descending;
        } else {
            table.sort = vec![SortSpec {
                column,
                descending: false,
            }];
        }
        table.page = 0;
        self.run_table_query(tab_index);
    }

    pub(super) fn show_status(&mut self, ui: &mut egui::Ui) {
        let tokens = Tokens::of(ui.ctx());
        let faint = faint_color(self.dark);
        let active = self.active_tab.and_then(|index| self.tabs.get(index));
        let info = active.map(|tab| {
            (
                tab.connection_name.clone(),
                match tab.kind {
                    ConnectionKind::Sqlite => "SQLite",
                    ConnectionKind::Mysql => "MySQL",
                    ConnectionKind::Mssql => "T-SQL",
                },
                self.metadata
                    .get(&tab.connection_id)
                    .and_then(|metadata| metadata.current_database.clone())
                    .or_else(|| tab.table.as_ref().and_then(|table| table.database.clone())),
                tab.in_transaction,
                tab.job.is_some(),
                tab.error.is_some(),
                tab.results
                    .get(tab.selected_result)
                    .filter(|grid| grid.has_result())
                    .map(|grid| grid.row_count()),
                tab.last_run_ms,
                tab.summary.clone(),
            )
        });
        let session_count = self.tabs.len();
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 9.0;
            let (dot_rect, _) =
                ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
            let online = info.is_some();
            ui.painter().circle_filled(
                dot_rect.center(),
                3.5,
                if online {
                    tokens.status.success
                } else {
                    faint
                },
            );
            if let Some((
                connection_name,
                dialect,
                database,
                in_transaction,
                running,
                failed,
                rows,
                elapsed,
                summary,
            )) = &info
            {
                ui.label(
                    egui::RichText::new(connection_name)
                        .size(11.0)
                        .color(tokens.text.muted),
                );
                ui.label(
                    egui::RichText::new(*dialect)
                        .size(11.0)
                        .color(tokens.text.default),
                );
                if let Some(database) = database {
                    ui.label(
                        egui::RichText::new(format!("库 {database}"))
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
                if *in_transaction {
                    ui.label(
                        egui::RichText::new("事务中")
                            .size(11.0)
                            .color(tokens.status.warning),
                    );
                }
                status_sep(ui, tokens.border.default);
                let run_text = if *running {
                    "执行中…".to_string()
                } else if *failed {
                    "执行失败".to_string()
                } else if let Some(rows) = rows {
                    format!("{rows} 行")
                } else if summary == "尚未执行" || summary.is_empty() {
                    "—".to_string()
                } else {
                    summary.clone()
                };
                ui.label(
                    egui::RichText::new(run_text)
                        .size(11.0)
                        .color(if *failed {
                            tokens.status.danger
                        } else {
                            tokens.text.muted
                        }),
                );
                if *elapsed > 0.0 {
                    ui.label(
                        egui::RichText::new(format!("{elapsed:.0} ms"))
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
                status_sep(ui, tokens.border.default);
                ui.label(
                    egui::RichText::new(format!("{session_count} 个会话"))
                        .size(11.0)
                        .color(tokens.text.muted),
                );
            } else {
                ui.label(
                    egui::RichText::new("未连接")
                        .size(11.0)
                        .color(tokens.text.muted),
                );
                status_sep(ui, tokens.border.default);
                ui.label(
                    egui::RichText::new("—")
                        .size(11.0)
                        .color(tokens.text.muted),
                );
            }
            if let Some(job) = &self.export_job {
                status_sep(ui, tokens.border.default);
                let progress = job.reporter.progress();
                let fraction = if progress.total == 0 {
                    0.0
                } else {
                    progress.done.min(progress.total) as f32 / progress.total as f32
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(100.0)
                        .show_percentage(),
                )
                .on_hover_text(format!(
                    "{} · {} 行",
                    if progress.current.is_empty() {
                        "准备导出"
                    } else {
                        progress.current.as_str()
                    },
                    progress.rows
                ));
                if ui.small_button("取消导出").clicked() {
                    job.reporter.cancel();
                }
            }
            if let Some(job) = &self.import_job {
                status_sep(ui, tokens.border.default);
                let progress = job.reporter.progress();
                let fraction = if progress.total == 0 {
                    0.0
                } else {
                    progress.done.min(progress.total) as f32 / progress.total as f32
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(100.0)
                        .show_percentage(),
                )
                .on_hover_text(format!(
                    "{} · {} 行",
                    if progress.current.is_empty() {
                        "准备导入"
                    } else {
                        progress.current.as_str()
                    },
                    progress.rows
                ));
                if ui.small_button("取消导入").clicked() {
                    job.reporter.cancel();
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 9.0;
                ui.label(
                    egui::RichText::new(format!("v{VERSION}"))
                        .size(10.0)
                        .color(faint),
                );
                status_sep(ui, tokens.border.default);
                ui.label(
                    egui::RichText::new(&self.status)
                        .size(11.0)
                        .color(tokens.text.muted),
                );
            });
        });
    }
}
