//! Query history window, filtering and export helpers.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistorySort {
    TimeDesc,
    TimeAsc,
    DurationDesc,
    DurationAsc,
}

impl HistorySort {
    const ALL: [Self; 4] = [
        Self::TimeDesc,
        Self::TimeAsc,
        Self::DurationDesc,
        Self::DurationAsc,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::TimeDesc => "时间 · 最新",
            Self::TimeAsc => "时间 · 最早",
            Self::DurationDesc => "耗时 · 最长",
            Self::DurationAsc => "耗时 · 最短",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryTimeRange {
    All,
    Today,
    Days1,
    Days7,
    Days30,
}

impl HistoryTimeRange {
    const ALL: [Self; 5] = [Self::All, Self::Today, Self::Days1, Self::Days7, Self::Days30];

    fn label(self) -> &'static str {
        match self {
            Self::All => "全部时间",
            Self::Today => "今天",
            Self::Days1 => "最近 1 天",
            Self::Days7 => "最近 7 天",
            Self::Days30 => "最近 30 天",
        }
    }

    fn cutoff_ms(self, now_ms: u64) -> Option<u64> {
        match self {
            Self::All => None,
            Self::Today => Some(now_ms - now_ms % 86_400_000),
            Self::Days1 => Some(now_ms.saturating_sub(86_400_000)),
            Self::Days7 => Some(now_ms.saturating_sub(7 * 86_400_000)),
            Self::Days30 => Some(now_ms.saturating_sub(30 * 86_400_000)),
        }
    }
}

impl DbCraftApp {
    pub(super) fn show_history_window(&mut self, ctx: &egui::Context) {
        if !self.show_history {
            return;
        }
        let tokens = Tokens::of(ctx);
        let faint = faint_color(self.dark);
        let editor_tokens = EditorTokens::of(ctx);
        let mut open = self.show_history;
        let mut search = self.history_search.clone();
        let mut status_filter = self.history_status_filter;
        let mut dialect_filter = self.history_dialect_filter.clone();
        let mut source_filter = self.history_source_filter.clone();
        let mut connection_filter = self.history_connection_filter;
        let mut database_filter = self.history_database_filter.clone();
        let mut sort = self.history_sort;
        let mut time_range = self.history_time_range;
        let mut masked = self.history_masked;
        let mut selected_id = self.history_selected_id;
        let mut limit = self.history_limit;
        let mut notice = self.history_notice.clone();
        let mut copy_text: Option<String> = None;
        let mut insert_entry: Option<HistoryEntry> = None;
        let mut run_entry: Option<HistoryEntry> = None;
        let mut delete_id: Option<u64> = None;
        let mut clear_all = false;
        let mut clear_connection = false;
        let mut export_format: Option<&'static str> = None;
        let mut export_now = false;

        let connection_options: Vec<(u64, String)> = self
            .connections
            .list()
            .iter()
            .map(|profile| (profile.id, profile.name.clone()))
            .collect();
        let dialect_options = ["SQLite", "MySQL", "MSSQL"];
        let source_options = ["编辑器", "表数据"];

        let all_entries = history_entries_filtered(
            &self.history,
            &search,
            status_filter,
            dialect_filter.as_deref(),
            source_filter.as_deref(),
            connection_filter,
            &database_filter,
            sort,
            time_range,
        );
        let filtered_total = all_entries.len();
        let entries: Vec<HistoryEntry> = all_entries.into_iter().take(limit).collect();
        let has_filters = !search.trim().is_empty()
            || status_filter.is_some()
            || dialect_filter.is_some()
            || source_filter.is_some()
            || connection_filter.is_some()
            || !database_filter.trim().is_empty()
            || time_range != HistoryTimeRange::All;

        let default_size = egui::vec2(1080.0, 680.0);
        let pos = *self
            .history_window_pos
            .get_or_insert_with(|| floating_window_default_pos(ctx, default_size));
        let mut drag_delta = egui::Vec2::ZERO;

        let window_response = egui::Window::new("查询历史")
            .id(egui::Id::unique("history-window"))
            .title_bar(false)
            .movable(true)
            .resizable(true)
            .collapsible(false)
            .order(egui::Order::Middle)
            .default_size(default_size)
            .min_size([820.0, 560.0])
            .current_pos(pos)
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                floating_window_block_body_drag(ui, "history-window");
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_width(ui.available_width());
                if !egui::Popup::is_any_open(ctx)
                    && ctx.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    })
                {
                    open = false;
                }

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
                                ui.set_max_width((ui.available_width() - 44.0).max(200.0));
                                ui.label(
                                    egui::RichText::new("查询历史")
                                        .strong()
                                        .size(16.0)
                                        .color(tokens.text.strong),
                                );
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "单击记录在右侧预览 SQL（语法高亮）；双击或点「插入编辑器」在标签栏打开。当前最多展示 {limit} 条，可按 200 条加载更多。Ctrl+E 可随时打开。"
                                        ))
                                        .size(11.0)
                                        .color(faint),
                                    )
                                    .wrap(),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Min),
                                |ui| {
                                    let close_response = toolbar_icon_button(
                                        ui,
                                        "关闭",
                                        false,
                                        |p, rect, color| {
                                            Icon::Close.paint(p, rect, color);
                                        },
                                    );
                                    close_rect = Some(close_response.rect);
                                    if close_response.clicked() {
                                        open = false;
                                    }
                                },
                            );
                        });
                    });
                let (header_line, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(header_line, 0.0, tokens.border.default);
                drag_delta = floating_window_header_drag(
                    ui,
                    &ModalHeaderMetrics {
                        rect: header_response.response.rect.union(header_line),
                        close_rect,
                    },
                    egui::Id::unique("history-window-header-drag"),
                );

                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 12,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 10.0;

                        egui::Frame::new()
                            .fill(tokens.surface.panel)
                            .stroke(egui::Stroke::new(1.0, tokens.border.default))
                            .corner_radius(7.0)
                            .inner_margin(egui::Margin::symmetric(8, 0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), 28.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let (icon_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(13.0, 13.0),
                                            egui::Sense::hover(),
                                        );
                                        Icon::Search.paint(
                                            ui.painter(),
                                            icon_rect,
                                            tokens.text.muted,
                                        );
                                        ui.add(
                                            egui::TextEdit::singleline(&mut search)
                                                .frame(egui::Frame::NONE)
                                                .hint_text(
                                                    egui::RichText::new("按 SQL 内容搜索…")
                                                        .size(11.0)
                                                        .color(faint),
                                                )
                                                .desired_width(
                                                    ui.available_width().max(20.0),
                                                )
                                                .margin(egui::Margin::symmetric(0, 5)),
                                        );
                                    },
                                );
                            });

                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            // 数据库类型
                            let mut dialect_choice = dialect_filter.clone();
                            egui::ComboBox::from_id_salt("history-dialect")
                                .selected_text(
                                    egui::RichText::new(
                                        dialect_choice.as_deref().unwrap_or("全部类型"),
                                    )
                                    .size(11.0),
                                )
                                .width(84.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(dialect_choice.is_none(), "全部类型")
                                        .clicked()
                                    {
                                        dialect_choice = None;
                                        ui.close();
                                    }
                                    for option in dialect_options {
                                        if ui
                                            .selectable_label(
                                                dialect_choice.as_deref() == Some(option),
                                                option,
                                            )
                                            .clicked()
                                        {
                                            dialect_choice = Some(option.to_string());
                                            ui.close();
                                        }
                                    }
                                });
                            dialect_filter = dialect_choice;

                            // 状态
                            let mut status_choice = status_filter;
                            egui::ComboBox::from_id_salt("history-status")
                                .selected_text(
                                    egui::RichText::new(match status_choice {
                                        None => "全部状态",
                                        Some(true) => "成功",
                                        Some(false) => "失败",
                                    })
                                    .size(11.0),
                                )
                                .width(78.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(status_choice.is_none(), "全部状态")
                                        .clicked()
                                    {
                                        status_choice = None;
                                        ui.close();
                                    }
                                    if ui
                                        .selectable_label(
                                            status_choice == Some(true),
                                            "成功",
                                        )
                                        .clicked()
                                    {
                                        status_choice = Some(true);
                                        ui.close();
                                    }
                                    if ui
                                        .selectable_label(
                                            status_choice == Some(false),
                                            "失败",
                                        )
                                        .clicked()
                                    {
                                        status_choice = Some(false);
                                        ui.close();
                                    }
                                });
                            status_filter = status_choice;

                            // 来源
                            let mut source_choice = source_filter.clone();
                            egui::ComboBox::from_id_salt("history-source")
                                .selected_text(
                                    egui::RichText::new(
                                        source_choice.as_deref().unwrap_or("全部来源"),
                                    )
                                    .size(11.0),
                                )
                                .width(84.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(source_choice.is_none(), "全部来源")
                                        .clicked()
                                    {
                                        source_choice = None;
                                        ui.close();
                                    }
                                    for option in source_options {
                                        if ui
                                            .selectable_label(
                                                source_choice.as_deref() == Some(option),
                                                option,
                                            )
                                            .clicked()
                                        {
                                            source_choice = Some(option.to_string());
                                            ui.close();
                                        }
                                    }
                                });
                            source_filter = source_choice;

                            // 连接
                            let mut connection_choice = connection_filter;
                            let current_connection_label = connection_choice
                                .and_then(|id| {
                                    connection_options
                                        .iter()
                                        .find(|(option, _)| *option == id)
                                        .map(|(_, name)| name.clone())
                                })
                                .or_else(|| {
                                    connection_choice.and_then(|id| {
                                        entries
                                            .iter()
                                            .find(|entry| entry.connection_id == Some(id))
                                            .map(|entry| {
                                                if entry.connection_name.is_empty() {
                                                    format!("连接 {id}（已删除）")
                                                } else {
                                                    format!("{}（已删除）", entry.connection_name)
                                                }
                                            })
                                    })
                                })
                                .unwrap_or_else(|| "全部连接".to_string());
                            egui::ComboBox::from_id_salt("history-connection")
                                .selected_text(
                                    egui::RichText::new(current_connection_label).size(11.0),
                                )
                                .width(110.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(connection_choice.is_none(), "全部连接")
                                        .clicked()
                                    {
                                        connection_choice = None;
                                        ui.close();
                                    }
                                    for (id, name) in &connection_options {
                                        if ui
                                            .selectable_label(
                                                connection_choice == Some(*id),
                                                name,
                                            )
                                            .clicked()
                                        {
                                            connection_choice = Some(*id);
                                            ui.close();
                                        }
                                    }
                                });
                            connection_filter = connection_choice;

                            // 排序
                            let mut sort_choice = sort;
                            egui::ComboBox::from_id_salt("history-sort")
                                .selected_text(
                                    egui::RichText::new(sort_choice.label()).size(11.0),
                                )
                                .width(102.0)
                                .show_ui(ui, |ui| {
                                    for option in HistorySort::ALL {
                                        if ui
                                            .selectable_label(
                                                sort_choice == option,
                                                option.label(),
                                            )
                                            .clicked()
                                        {
                                            sort_choice = option;
                                            ui.close();
                                        }
                                    }
                                });
                            sort = sort_choice;

                            // 时间范围
                            let mut range_choice = time_range;
                            egui::ComboBox::from_id_salt("history-time-range")
                                .selected_text(
                                    egui::RichText::new(range_choice.label()).size(11.0),
                                )
                                .width(96.0)
                                .show_ui(ui, |ui| {
                                    for option in HistoryTimeRange::ALL {
                                        if ui
                                            .selectable_label(
                                                range_choice == option,
                                                option.label(),
                                            )
                                            .clicked()
                                        {
                                            range_choice = option;
                                            ui.close();
                                        }
                                    }
                                });
                            time_range = range_choice;

                            ui.add(
                                egui::TextEdit::singleline(&mut database_filter)
                                    .hint_text(
                                        egui::RichText::new("数据库包含…").size(11.0),
                                    )
                                    .desired_width(104.0)
                                    .margin(egui::Margin::symmetric(6, 4)),
                            );
                            ui.checkbox(
                                &mut masked,
                                egui::RichText::new("脱敏显示")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        });

                        if !notice.is_empty() {
                            ui.label(
                                egui::RichText::new(&notice)
                                    .size(11.0)
                                    .color(tokens.accent.default),
                            );
                        }

                        let footer_height = 1.0 + 20.0 + ui.spacing().interact_size.y;
                        let split_height = (ui.available_height() - footer_height).max(200.0);
                        let mut current_selected = selected_id
                            .and_then(|id| entries.iter().find(|entry| entry.id == id))
                            .or_else(|| entries.first())
                            .cloned();
                        if let Some(selected) = &current_selected {
                            selected_id = Some(selected.id);
                        }

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let total_width = ui.available_width();
                            let list_width =
                                ((total_width - 10.0) * 0.42).max(300.0).min(total_width - 330.0);
                            let preview_width =
                                (total_width - 10.0 - list_width).max(300.0);

                            // Left list
                            let (list_rect, _) = ui.allocate_exact_size(
                                egui::vec2(list_width, split_height),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(list_rect, 8.0, tokens.surface.overlay);
                            ui.painter().rect_stroke(
                                list_rect,
                                8.0,
                                egui::Stroke::new(1.0, tokens.border.default),
                                egui::StrokeKind::Inside,
                            );
                            let list_inner = list_rect.shrink(1.0);
                            let list_clip = ui.clip_rect().intersect(list_rect);
                            let mut list_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(list_inner)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            list_ui.set_clip_rect(list_clip);
                            egui::ScrollArea::vertical()
                                .id_salt("history-list-scroll")
                                .auto_shrink([false, false])
                                .max_height(list_inner.height())
                                .show(&mut list_ui, |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                                    ui.set_width(ui.available_width());
                                    if entries.is_empty() {
                                        ui.add_space(150.0);
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                egui::RichText::new(if has_filters {
                                                    "没有匹配的历史记录"
                                                } else {
                                                    "执行任意 SQL 后，这里会自动保存记录"
                                                })
                                                .size(12.0)
                                                .color(faint),
                                            );
                                        });
                                        return;
                                    }
                                    for entry in &entries {
                                        let is_selected = current_selected
                                            .as_ref()
                                            .is_some_and(|selected| selected.id == entry.id);
                                        let (rect, response) = ui.allocate_exact_size(
                                            egui::vec2(ui.available_width(), 54.0),
                                            egui::Sense::click(),
                                        );
                                        let hovered = response.hovered();
                                        let painter = ui.painter();
                                        if is_selected {
                                            painter.rect_filled(
                                                rect,
                                                0.0,
                                                tokens.surface.raised,
                                            );
                                            painter.rect_filled(
                                                egui::Rect::from_min_size(
                                                    rect.min,
                                                    egui::vec2(2.0, rect.height()),
                                                ),
                                                0.0,
                                                tokens.accent.default,
                                            );
                                        } else if hovered {
                                            painter.rect_filled(
                                                rect,
                                                0.0,
                                                tokens.surface.raised,
                                            );
                                        }
                                        painter.line_segment(
                                            [
                                                egui::pos2(rect.left(), rect.bottom() - 0.5),
                                                egui::pos2(rect.right(), rect.bottom() - 0.5),
                                            ],
                                            egui::Stroke::new(1.0, tokens.border.default),
                                        );
                                        let actions_width = 66.0;
                                        let sql_left = rect.left() + 10.0;
                                        let sql_max =
                                            (rect.width() - 20.0 - actions_width).max(60.0);
                                        let display_sql = if masked {
                                            mask_sensitive_sql(&entry.sql)
                                        } else {
                                            entry.sql.clone()
                                        };
                                        let snippet =
                                            history_snippet(&display_sql, &search, 200);
                                        paint_elided(
                                            painter,
                                            egui::pos2(sql_left, rect.top() + 7.0),
                                            &snippet,
                                            egui::FontId::new(
                                                12.0,
                                                egui::FontFamily::Monospace,
                                            ),
                                            if is_selected {
                                                tokens.text.default
                                            } else {
                                                tokens.text.default
                                            },
                                            sql_max,
                                        );
                                        let meta_font = egui::FontId::new(
                                            10.0,
                                            egui::FontFamily::Proportional,
                                        );
                                        let badge_font = egui::FontId::new(
                                            9.5,
                                            egui::FontFamily::Proportional,
                                        );
                                        let status_color = if entry.success {
                                            tokens.status.success
                                        } else {
                                            tokens.status.danger
                                        };
                                        let mut meta_x = sql_left;
                                        meta_x += paint_badge(
                                            painter,
                                            meta_x,
                                            rect.top() + 35.0,
                                            if entry.success { "成功" } else { "失败" },
                                            status_color,
                                            mix_color(tokens.border.default, status_color, 0.4),
                                            &badge_font,
                                        );
                                        let mut push_meta = |text: String, color: egui::Color32| {
                                            if meta_x > rect.right() - 74.0 {
                                                return;
                                            }
                                            let galley = painter.layout_no_wrap(
                                                text,
                                                meta_font.clone(),
                                                color,
                                            );
                                            let width = galley.size().x;
                                            if meta_x + width > rect.right() - 74.0 {
                                                return;
                                            }
                                            painter.galley(
                                                egui::pos2(meta_x, rect.top() + 29.0),
                                                galley,
                                                color,
                                            );
                                            meta_x += width + 8.0;
                                        };
                                        push_meta(
                                            format_history_time(entry.executed_at_ms),
                                            faint,
                                        );
                                        push_meta(format!("{} ms", entry.duration_ms), faint);
                                        if entry.executions > 1 {
                                            push_meta(
                                                format!("×{} 次", entry.executions),
                                                faint,
                                            );
                                        }
                                        if !entry.dialect.is_empty() {
                                            push_meta(entry.dialect.clone(), faint);
                                        }
                                        if !entry.source.is_empty() {
                                            push_meta(entry.source.clone(), faint);
                                        }
                                        if !entry.connection_name.is_empty() {
                                            push_meta(entry.connection_name.clone(), faint);
                                        }
                                        if let Some(database) = &entry.database_name
                                            && !database.is_empty()
                                        {
                                            push_meta(database.clone(), faint);
                                        }

                                        let action_x = rect.right() - 10.0 - 60.0;
                                        let copy_rect = egui::Rect::from_min_size(
                                            egui::pos2(action_x, rect.center().y - 9.04),
                                            egui::vec2(18.35, 18.08),
                                        );
                                        let play_rect = egui::Rect::from_min_size(
                                            egui::pos2(action_x + 20.0, rect.center().y - 9.04),
                                            egui::vec2(18.35, 18.08),
                                        );
                                        let delete_rect = egui::Rect::from_min_size(
                                            egui::pos2(action_x + 40.0, rect.center().y - 9.04),
                                            egui::vec2(18.35, 18.08),
                                        );
                                        let copy_response = ui.interact(
                                            copy_rect,
                                            ui.scope_id().with(("history-copy", entry.id)),
                                            egui::Sense::click(),
                                        );
                                        let play_response = ui.interact(
                                            play_rect,
                                            ui.scope_id().with(("history-play", entry.id)),
                                            egui::Sense::click(),
                                        );
                                        let delete_response = ui.interact(
                                            delete_rect,
                                            ui.scope_id().with(("history-delete", entry.id)),
                                            egui::Sense::click(),
                                        );
                                        if hovered {
                                            let icon_color = tokens.text.default;
                                            if copy_response.hovered() {
                                                painter.rect_filled(
                                                    copy_rect,
                                                    4.0,
                                                    tokens.border.default,
                                                );
                                            }
                                            Icon::Copy.paint(painter, copy_rect, icon_color);
                                            if play_response.hovered() {
                                                painter.rect_filled(
                                                    play_rect,
                                                    4.0,
                                                    tokens.border.default,
                                                );
                                            }
                                            Icon::TriangleRight.paint(
                                                painter,
                                                play_rect,
                                                icon_color,
                                            );
                                            if delete_response.hovered() {
                                                painter.rect_filled(
                                                    delete_rect,
                                                    4.0,
                                                    tokens.border.default,
                                                );
                                            }
                                            Icon::Close.paint(
                                                painter,
                                                delete_rect,
                                                if delete_response.hovered() {
                                                    tokens.status.danger
                                                } else {
                                                    icon_color
                                                },
                                            );
                                        }
                                        if copy_response
                                            .clone()
                                            .on_hover_text("复制 SQL")
                                            .clicked()
                                        {
                                            copy_text = Some(entry.sql.clone());
                                        }
                                        if play_response
                                            .clone()
                                            .on_hover_text("插入并执行")
                                            .clicked()
                                        {
                                            run_entry = Some(entry.clone());
                                        }
                                        if delete_response
                                            .clone()
                                            .on_hover_text("删除此条")
                                            .clicked()
                                        {
                                            delete_id = Some(entry.id);
                                        }
                                        if response.clicked()
                                            && !copy_response.hovered()
                                            && !play_response.hovered()
                                            && !delete_response.hovered()
                                        {
                                            selected_id = Some(entry.id);
                                            current_selected = Some(entry.clone());
                                        }
                                        if response.double_clicked() {
                                            selected_id = Some(entry.id);
                                            current_selected = Some(entry.clone());
                                            insert_entry = Some(entry.clone());
                                        }
                                    }
                                });

                            // Right preview
                            let (preview_rect, _) = ui.allocate_exact_size(
                                egui::vec2(preview_width, split_height),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(preview_rect, 8.0, tokens.surface.canvas);
                            ui.painter().rect_stroke(
                                preview_rect,
                                8.0,
                                egui::Stroke::new(1.0, tokens.border.default),
                                egui::StrokeKind::Inside,
                            );
                            let preview_inner =
                                preview_rect.shrink2(egui::vec2(12.0, 10.0));
                            let preview_clip = ui.clip_rect().intersect(preview_rect);
                            let mut preview_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(preview_inner)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            preview_ui.set_clip_rect(preview_clip);
                            preview_ui.set_width(preview_inner.width());
                            if let Some(entry) = &current_selected {
                                preview_ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(9.0, 4.0);
                                    let status_color = if entry.success {
                                        tokens.status.success
                                    } else {
                                        tokens.status.danger
                                    };
                                    egui::Frame::new()
                                        .fill(mix_color(
                                            tokens.surface.canvas,
                                            status_color,
                                            0.12,
                                        ))
                                        .corner_radius(999.0)
                                        .inner_margin(egui::Margin::symmetric(7, 2))
                                        .show(ui, |ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0;
                                            ui.label(
                                                egui::RichText::new(if entry.success {
                                                    "成功"
                                                } else {
                                                    "失败"
                                                })
                                                .size(10.0)
                                                .color(status_color),
                                            );
                                        });
                                    let mut meta = |text: String| {
                                        ui.label(
                                            egui::RichText::new(text)
                                                .size(10.0)
                                                .color(faint),
                                        );
                                    };
                                    meta(format_history_time(entry.executed_at_ms));
                                    meta(format!(
                                        "{} ms{}",
                                        entry.duration_ms,
                                        if entry.executions > 1 {
                                            format!(" · ×{} 次", entry.executions)
                                        } else {
                                            String::new()
                                        }
                                    ));
                                    if !entry.dialect.is_empty() {
                                        meta(entry.dialect.clone());
                                    }
                                    if !entry.source.is_empty() {
                                        meta(entry.source.clone());
                                    }
                                    if let Some(database) = &entry.database_name
                                        && !database.is_empty()
                                    {
                                        meta(database.clone());
                                    }
                                    if !entry.connection_name.is_empty() {
                                        meta(entry.connection_name.clone());
                                    }
                                    if masked {
                                        egui::Frame::new()
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                tokens.border.strong,
                                            ))
                                            .corner_radius(4.0)
                                            .inner_margin(egui::Margin::symmetric(5, 1))
                                            .show(ui, |ui| {
                                                ui.spacing_mut().item_spacing.x = 0.0;
                                                ui.label(
                                                    egui::RichText::new("脱敏显示")
                                                        .size(9.5)
                                                        .color(faint),
                                                );
                                            });
                                    }
                                });
                                preview_ui.add_space(6.0);
                                let code_height = (preview_ui.available_height() - 38.0).max(120.0);
                                let (code_rect, _) = preview_ui.allocate_exact_size(
                                    egui::vec2(preview_ui.available_width(), code_height),
                                    egui::Sense::hover(),
                                );
                                preview_ui.painter().rect_filled(
                                    code_rect,
                                    6.0,
                                    tokens.surface.overlay,
                                );
                                preview_ui.painter().rect_stroke(
                                    code_rect,
                                    6.0,
                                    egui::Stroke::new(1.0, tokens.border.default),
                                    egui::StrokeKind::Inside,
                                );
                                let code_inner = code_rect.shrink2(egui::vec2(12.0, 10.0));
                                let code_clip =
                                    preview_ui.clip_rect().intersect(code_rect);
                                let mut code_ui = preview_ui.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(code_inner)
                                        .layout(egui::Layout::top_down(egui::Align::Min)),
                                );
                                code_ui.set_clip_rect(code_clip);
                                let display_sql = if masked {
                                    mask_sensitive_sql(&entry.sql)
                                } else {
                                    entry.sql.clone()
                                };
                                let mut font = egui::TextStyle::Monospace.resolve(code_ui.style());
                                font.size = 12.0;
                                let wrap_width = (code_inner.width() - 14.0).max(100.0);
                                let job = sql_preview_job(
                                    &display_sql,
                                    dialect_for_history_label(&entry.dialect),
                                    font,
                                    &editor_tokens,
                                    wrap_width,
                                    Some(search.trim()),
                                );
                                egui::ScrollArea::both()
                                    .id_salt("history-preview-scroll")
                                    .auto_shrink([false, false])
                                    .max_height(code_inner.height())
                                    .show(&mut code_ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(egui::Label::new(job).selectable(true));
                                    });
                                preview_ui.add_space(8.0);
                                preview_ui.horizontal(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            let primary = egui::Button::new(
                                                egui::RichText::new("插入并执行")
                                                    .strong()
                                                    .color(tokens.text.on_accent),
                                            )
                                            .fill(tokens.accent.active)
                                            .stroke(egui::Stroke::NONE)
                                            .corner_radius(7);
                                            if ui.add(primary).clicked() {
                                                run_entry = Some(entry.clone());
                                            }
                                            if ui
                                                .button("插入编辑器")
                                                .on_hover_text("在标签栏打开新标签（双击记录同效）")
                                                .clicked()
                                            {
                                                insert_entry = Some(entry.clone());
                                            }
                                            if ui.button("复制 SQL").clicked() {
                                                copy_text = Some(entry.sql.clone());
                                            }
                                        },
                                    );
                                });
                            } else {
                                preview_ui.add_space(160.0);
                                preview_ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new("从左侧选择一条记录查看 SQL")
                                            .size(12.0)
                                            .color(faint),
                                    );
                                });
                            }
                        });
                    });

                let (footer_line, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(footer_line, 0.0, tokens.border.default);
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
                            if ui.button("关闭").clicked() {
                                open = false;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if ui
                                        .button(
                                            egui::RichText::new("清空全部")
                                                .color(tokens.status.danger),
                                        )
                                        .clicked()
                                    {
                                        clear_all = true;
                                    }
                                    if connection_filter.is_some()
                                        && ui
                                            .button(
                                                egui::RichText::new("清空当前连接")
                                                    .color(tokens.status.danger),
                                            )
                                            .clicked()
                                    {
                                        clear_connection = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            !entries.is_empty(),
                                            egui::Button::new("导出 CSV"),
                                        )
                                        .clicked()
                                    {
                                        export_format = Some("csv");
                                        export_now = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            !entries.is_empty(),
                                            egui::Button::new("导出 SQL"),
                                        )
                                        .clicked()
                                    {
                                        export_format = Some("sql");
                                        export_now = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            !entries.is_empty(),
                                            egui::Button::new("导出 JSON"),
                                        )
                                        .clicked()
                                    {
                                        export_format = Some("json");
                                        export_now = true;
                                    }
                                    if ui.button("刷新").clicked() {
                                        notice = "已刷新".into();
                                    }
                                    if filtered_total >= limit
                                        && limit < 1000
                                        && ui.button("加载更多").clicked()
                                    {
                                        limit = (limit + 200).min(1000);
                                    }
                                },
                            );
                        });
                    });
            });

        if let Some(response) = window_response {
            finish_floating_window(
                ctx,
                &mut self.history_window_pos,
                response.response.rect,
                drag_delta,
            );
        }

        self.show_history = open;
        self.history_search = search;
        self.history_status_filter = status_filter;
        self.history_dialect_filter = dialect_filter;
        self.history_source_filter = source_filter;
        self.history_connection_filter = connection_filter;
        self.history_database_filter = database_filter;
        self.history_sort = sort;
        self.history_time_range = time_range;
        self.history_masked = masked;
        self.history_selected_id = selected_id;
        self.history_limit = limit;

        if let Some(text) = copy_text {
            ctx.copy_text(text);
            notice = "SQL 已复制到剪贴板。".into();
        }
        if let Some(id) = delete_id {
            if self.history.remove(id) {
                self.save_history();
                notice = "已删除该条历史记录。".into();
                if self.history_selected_id == Some(id) {
                    self.history_selected_id = None;
                }
            }
        }
        if let Some(entry) = insert_entry {
            self.show_history = false;
            if let Some(connection_id) = history_connection_id(self, &entry) {
                let sql = entry.sql.clone();
                if let Some(index) = self.create_tab_with_sql(connection_id, sql, false) {
                    let _ = index;
                }
            } else {
                self.status = "请先打开一个数据库".into();
            }
        } else if let Some(entry) = run_entry {
            self.show_history = false;
            if let Some(connection_id) = history_connection_id(self, &entry) {
                let sql = entry.sql.clone();
                self.create_tab_with_sql(connection_id, sql, true);
            } else {
                self.status = "请先打开一个数据库".into();
            }
        }
        if clear_all {
            self.confirm_clear_history = true;
        }
        if clear_connection && let Some(connection_id) = connection_filter {
            self.confirm_clear_history_connection = Some(connection_id);
        }
        if export_now && let Some(format) = export_format {
            let label = match format {
                "json" => "JSON",
                "sql" => "SQL",
                _ => "CSV",
            };
            let entries_for_export: Vec<HistoryEntry> = entries
                .iter()
                .cloned()
                .map(|mut entry| {
                    if masked {
                        entry.sql = mask_sensitive_sql(&entry.sql);
                    }
                    entry
                })
                .collect();
            let content = history_export_contents(&entries_for_export, format);
            let extension = format;
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name(format!("dbcraft-history.{extension}"))
                .add_filter(label, &[extension])
                .save_file()
            {
                match std::fs::write(&path, content) {
                    Ok(()) => {
                        notice = format!("已完成导出：{}", path.display());
                        self.status = format!("历史记录已导出：{}", path.display());
                    }
                    Err(error) => {
                        notice = format!("导出失败：{error}");
                        self.status = format!("导出历史失败：{error}");
                    }
                }
            }
        }
        self.history_notice = notice;
    }

    pub(super) fn show_clear_history_modal(&mut self, ctx: &egui::Context) {
        let clear_connection = self.confirm_clear_history_connection;
        let clear_all = self.confirm_clear_history;
        if !clear_all && clear_connection.is_none() {
            return;
        }
        let connection_name = clear_connection
            .and_then(|id| self.connections.get(id).map(|profile| profile.name.clone()))
            .unwrap_or_else(|| "当前连接".to_string());
        let title = if clear_connection.is_some() {
            "清空当前连接的查询历史"
        } else {
            "清空查询历史"
        };
        let message = if clear_connection.is_some() {
            format!("将删除「{connection_name}」的全部查询历史，此操作不可撤销。")
        } else {
            "将删除全部查询历史，此操作不可撤销。".to_string()
        };
        let decision = reference_confirm_modal(
            ctx,
            "confirm-clear-history",
            title,
            "",
            520.0,
            "清空",
            |ui, tokens| {
                ui.label(message);
                ui.add_space(10.0);
                modal_note(ui, "清空后无法恢复。", tokens);
            },
        );
        match decision {
            Some(true) => {
                if let Some(connection_id) = clear_connection {
                    self.history.clear_connection(Some(connection_id));
                    self.status = format!("已清空「{connection_name}」的查询历史");
                    self.confirm_clear_history_connection = None;
                } else {
                    self.history = HistoryStore::default();
                    self.status = "已清空查询历史".into();
                    self.confirm_clear_history = false;
                }
                self.save_history();
            }
            Some(false) => {
                self.confirm_clear_history = false;
                self.confirm_clear_history_connection = None;
            }
            None => {}
        }
    }
}

pub(super) fn history_entries_filtered(
    store: &HistoryStore,
    search: &str,
    status: Option<bool>,
    dialect: Option<&str>,
    source: Option<&str>,
    connection_id: Option<u64>,
    database: &str,
    sort: HistorySort,
    time_range: HistoryTimeRange,
) -> Vec<HistoryEntry> {
    let needle = search.trim().to_lowercase();
    let database_needle = database.trim().to_lowercase();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    let cutoff = time_range.cutoff_ms(now_ms);
    let mut results: Vec<HistoryEntry> = store
        .entries()
        .iter()
        .filter(|entry| {
            if !needle.is_empty() && !entry.sql.to_lowercase().contains(&needle) {
                return false;
            }
            if let Some(status) = status
                && entry.success != status
            {
                return false;
            }
            if let Some(dialect) = dialect
                && !entry.dialect.eq_ignore_ascii_case(dialect)
            {
                return false;
            }
            if let Some(source) = source
                && !entry.source.eq_ignore_ascii_case(source)
            {
                return false;
            }
            if let Some(connection_id) = connection_id
                && entry.connection_id != Some(connection_id)
            {
                return false;
            }
            if !database_needle.is_empty()
                && !entry
                    .database_name
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&database_needle)
            {
                return false;
            }
            if let Some(cutoff) = cutoff
                && entry.executed_at_ms < cutoff
            {
                return false;
            }
            true
        })
        .cloned()
        .collect();
    match sort {
        HistorySort::TimeDesc => results.sort_by(|left, right| {
            right
                .executed_at_ms
                .cmp(&left.executed_at_ms)
                .then_with(|| right.id.cmp(&left.id))
        }),
        HistorySort::TimeAsc => results.sort_by(|left, right| {
            left.executed_at_ms
                .cmp(&right.executed_at_ms)
                .then_with(|| left.id.cmp(&right.id))
        }),
        HistorySort::DurationDesc => results.sort_by(|left, right| {
            right
                .duration_ms
                .cmp(&left.duration_ms)
                .then_with(|| right.executed_at_ms.cmp(&left.executed_at_ms))
        }),
        HistorySort::DurationAsc => results.sort_by(|left, right| {
            left.duration_ms
                .cmp(&right.duration_ms)
                .then_with(|| right.executed_at_ms.cmp(&left.executed_at_ms))
        }),
    }
    results
}

pub(super) fn format_history_time(ms: u64) -> String {
    let total_seconds = ms / 1000;
    let days = (total_seconds / 86_400) as i64;
    let remaining = total_seconds % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        remaining / 3600,
        (remaining % 3600) / 60,
        remaining % 60
    )
}

pub(super) fn history_snippet(sql: &str, query: &str, max_chars: usize) -> String {
    let collapsed = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let needle = query.trim();
    if !needle.is_empty() {
        let lower = collapsed.to_lowercase();
        let lower_needle = needle.to_lowercase();
        if let Some(byte_pos) = lower.find(&lower_needle) {
            let char_pos = lower[..byte_pos].chars().count();
            let needle_chars = needle.chars().count();
            let chars: Vec<char> = collapsed.chars().collect();
            let start = char_pos.saturating_sub(30);
            let end = (char_pos + needle_chars + 70).min(chars.len());
            let mut text: String = chars[start..end].iter().collect();
            if start > 0 {
                text.insert(0, '…');
            }
            if end < chars.len() {
                text.push('…');
            }
            return text;
        }
    }
    if collapsed.chars().count() > max_chars {
        let mut text: String = collapsed.chars().take(max_chars).collect();
        text.push('…');
        text
    } else {
        collapsed
    }
}

pub(super) fn mask_sensitive_sql(sql: &str) -> String {
    const SENSITIVE: &[&str] = &[
        "password",
        "passwd",
        "pwd",
        "token",
        "secret",
        "access_token",
        "api_key",
        "apikey",
        "authorization",
    ];
    let chars: Vec<char> = sql.chars().collect();
    let mut output = String::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_alphabetic() || ch == '_' {
            let start = index;
            while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_') {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            output.push_str(&word);
            if SENSITIVE.contains(&word.to_lowercase().as_str()) {
                let mut look = index;
                while look < chars.len() && chars[look].is_whitespace() {
                    look += 1;
                }
                if look < chars.len()
                    && chars[look] == '='
                    && chars.get(look + 1) != Some(&'=')
                {
                    while index < look {
                        output.push(chars[index]);
                        index += 1;
                    }
                    output.push('=');
                    index += 1;
                    let mut value_start = index;
                    while value_start < chars.len() && chars[value_start].is_whitespace() {
                        value_start += 1;
                    }
                    while index < value_start {
                        output.push(chars[index]);
                        index += 1;
                    }
                    if index < chars.len() {
                        let first = chars[index];
                        if first == '\'' || first == '"' {
                            let quote = first;
                            index += 1;
                            while index < chars.len() {
                                let current = chars[index];
                                index += 1;
                                if current == quote {
                                    if index < chars.len() && chars[index] == quote {
                                        index += 1;
                                        continue;
                                    }
                                    break;
                                } else if current == '\\' && index < chars.len() {
                                    index += 1;
                                }
                            }
                            output.push_str("'***'");
                            continue;
                        } else if first.is_alphanumeric()
                            || matches!(first, '-' | '_' | '.' | '@' | '$' | ':')
                        {
                            while index < chars.len()
                                && !chars[index].is_whitespace()
                                && !matches!(chars[index], ',' | ';' | ')')
                            {
                                index += 1;
                            }
                            output.push_str("'***'");
                            continue;
                        }
                    }
                }
            }
            continue;
        }
        output.push(ch);
        index += 1;
    }
    output
}

pub(super) fn history_export_contents(entries: &[HistoryEntry], format: &str) -> String {
    match format {
        "json" => serde_json::to_string_pretty(entries).unwrap_or_default(),
        "sql" => {
            let mut output = String::new();
            for entry in entries {
                output.push_str(&format!(
                    "-- {} · {} · {} ms\n{}\n\n",
                    format_history_time(entry.executed_at_ms),
                    if entry.success { "成功" } else { "失败" },
                    entry.duration_ms,
                    if entry.sql.trim_end().ends_with(';') {
                        entry.sql.clone()
                    } else {
                        format!("{};", entry.sql)
                    }
                ));
            }
            output
        }
        _ => {
            let mut output = String::from(
                "id,executed_at,status,duration_ms,dialect,source,connection,database,sql\n",
            );
            let escape = |value: &str| format!("\"{}\"", value.replace('"', "\"\""));
            for entry in entries {
                output.push_str(&format!(
                    "{},{},{},{},{},{},{},{},{}\n",
                    entry.id,
                    escape(&format_history_time(entry.executed_at_ms)),
                    if entry.success { "success" } else { "failed" },
                    entry.duration_ms,
                    escape(&entry.dialect),
                    escape(&entry.source),
                    escape(&entry.connection_name),
                    escape(entry.database_name.as_deref().unwrap_or("")),
                    escape(&entry.sql),
                ));
            }
            output
        }
    }
}

pub(super) fn history_connection_id(app: &DbCraftApp, entry: &HistoryEntry) -> Option<u64> {
    entry
        .connection_id
        .filter(|id| app.connections.get(*id).is_some())
        .or_else(|| {
            app.active_tab
                .and_then(|index| app.tabs.get(index))
                .map(|tab| tab.connection_id)
        })
        .or_else(|| app.connections.list().first().map(|profile| profile.id))
}
