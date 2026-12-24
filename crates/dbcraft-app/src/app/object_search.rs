//! Object search, preview and definition search helpers.

use super::*;

#[derive(Clone)]
pub(super) enum SearchTarget {
    Table(TableRef),
    View(TableRef),
    Routine(RoutineRef),
    Trigger(TableRef, String),
}

#[derive(Clone)]
pub(super) struct ObjectMatch {
    pub(super) connection_id: u64,
    pub(super) connection_kind: ConnectionKind,
    pub(super) connection_name: String,
    pub(super) label: String,
    pub(super) detail: String,
    pub(super) target: SearchTarget,
    pub(super) name_matched: bool,
    pub(super) definition_matched: bool,
}

/// The object kinds the search groups results by, in the reference
/// project's display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ObjectSearchKind {
    Procedure,
    Function,
    View,
    Trigger,
    Table,
}

impl ObjectSearchKind {
    const ALL: [Self; 5] = [
        Self::Procedure,
        Self::Function,
        Self::View,
        Self::Trigger,
        Self::Table,
    ];

    pub(super) fn index(self) -> usize {
        match self {
            Self::Procedure => 0,
            Self::Function => 1,
            Self::View => 2,
            Self::Trigger => 3,
            Self::Table => 4,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Procedure => "存储过程",
            Self::Function => "函数",
            Self::View => "视图",
            Self::Trigger => "触发器",
            Self::Table => "表",
        }
    }

    pub(super) fn of(item: &ObjectMatch) -> Self {
        match &item.target {
            SearchTarget::Table(_) => Self::Table,
            SearchTarget::View(_) => Self::View,
            SearchTarget::Routine(routine) => match routine.kind {
                RoutineKind::Procedure => Self::Procedure,
                RoutineKind::Function => Self::Function,
            },
            SearchTarget::Trigger(_, _) => Self::Trigger,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ObjectSearchScope {
    SingleDatabase,
    AllDatabases,
}

#[derive(Clone, Debug)]
pub(super) struct ObjectSearchApplied {
    pub(super) connection_id: u64,
    pub(super) context_key: String,
    pub(super) query: String,
    pub(super) scope: ObjectSearchScope,
    pub(super) database: Option<String>,
    pub(super) ignore_case: bool,
    pub(super) search_definitions: bool,
    pub(super) limit: usize,
    pub(super) kinds: [bool; 5],
}

pub(super) struct DefinitionSearchJob {
    pub(super) receiver: std::sync::mpsc::Receiver<Vec<ObjectMatch>>,
    pub(super) context: String,
}

pub(super) enum SearchAction {
    TableData(u64, TableRef),
    GenerateCall(u64, RoutineRef),
    OpenDefinition(u64, ObjectMatch),
}

impl DbCraftApp {
    pub(super) fn show_object_search_window(&mut self, ctx: &egui::Context) {
        if !self.show_object_search {
            return;
        }
        let Some(connection) = self.object_search_profile() else {
            let tokens = Tokens::of(ctx);
            let default_size = egui::vec2(520.0, 132.0);
            let pos = *self
                .object_search_window_pos
                .get_or_insert_with(|| floating_window_default_pos(ctx, default_size));
            let mut open = self.show_object_search;
            let mut drag_delta = egui::Vec2::ZERO;
            let window_response = egui::Window::new("对象搜索")
                .id(egui::Id::unique("object-search-empty-window"))
                .title_bar(false)
                .movable(true)
                .resizable(true)
                .collapsible(false)
                .order(egui::Order::Middle)
                .default_size(default_size)
                .min_size([420.0, 120.0])
                .current_pos(pos)
                .frame(modal_frame(&tokens))
                .show(ctx, |ui| {
                    floating_window_block_body_drag(ui, "object-search-empty-window");
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(ui.available_width());
                    if !egui::Popup::is_any_open(ctx)
                        && ctx.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                        })
                    {
                        open = false;
                    }
                    let mut close_header = false;
                    let header =
                        modal_header_with_metrics(ui, "对象搜索", "", &tokens, &mut close_header);
                    if close_header {
                        open = false;
                    }
                    drag_delta = floating_window_header_drag(
                        ui,
                        &header,
                        egui::Id::unique("object-search-empty-window-header-drag"),
                    );
                    modal_body(ui, |ui| {
                        ui.set_min_height(ui.available_height());
                        ui.add_space(18.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new("请先打开一个数据库连接")
                                    .color(tokens.text.default),
                            );
                        });
                    });
                });
            if let Some(response) = window_response {
                finish_floating_window(
                    ctx,
                    &mut self.object_search_window_pos,
                    response.response.rect,
                    drag_delta,
                );
            }
            self.show_object_search = open;
            return;
        };
        let metadata = self.metadata.get(&connection.id).cloned().unwrap_or_default();
        let preview_dialect = dialect_for_connection_kind(connection.kind);
        let visible_databases = object_search_visible_databases(&connection, &metadata);
        let mut scope = self.object_search_scope;
        let mut selected_database = self.object_search_database.clone();
        let mut effective_database = object_search_effective_database(
            scope,
            selected_database.as_deref(),
            &visible_databases,
            metadata.current_database.as_deref(),
        );
        let mut ignore_case = self.object_search_ignore_case;
        let mut limit = self.object_search_limit;

        let mut open = self.show_object_search;
        let mut query = self.object_search.clone();
        let mut action: Option<SearchAction> = None;
        let mut copy_text: Option<String> = None;
        let mut submit_search = false;
        let mut preview_target = self.object_search_preview_target.clone();
        let mut kinds = self.object_search_kinds;
        let mut collapsed = self.object_search_collapsed;
        let mut search_definitions = self.search_definitions;

        let applied = self
            .object_search_applied
            .clone()
            .filter(|applied| applied.connection_id == connection.id);
        if let Some(applied) = &applied {
            self.poll_definition_search(&applied.context_key);
        }
        let has_applied = applied.is_some();
        let active_query = applied
            .as_ref()
            .map(|applied| applied.query.as_str())
            .unwrap_or("");
        let applied_limit = applied.as_ref().map_or(limit, |applied| applied.limit);
        let active_scope = applied.as_ref().map_or(scope, |applied| applied.scope);
        let active_database = applied
            .as_ref()
            .and_then(|applied| applied.database.as_deref());
        let defining = applied.as_ref().is_some_and(|applied| {
            applied.search_definitions
                && self
                    .definition_search_job
                    .as_ref()
                    .is_some_and(|job| job.context == applied.context_key)
        });

        let mut matches = Vec::new();
        if let Some(applied) = applied.as_ref() {
            for table in &metadata.tables {
                let table_ref = TableRef {
                    database: table.database.clone(),
                    schema: table.schema.clone(),
                    name: table.name.clone(),
                };
                let label = table_ref.label();
                let detail = format!("表 · {} 列", table.columns.len());
                push_object_match_with(
                    &mut matches,
                    &connection,
                    &applied.query,
                    applied.ignore_case,
                    label,
                    detail,
                    SearchTarget::Table(table_ref),
                );
            }
            for view in &metadata.views {
                let table_ref = TableRef {
                    database: view.database.clone(),
                    schema: view.schema.clone(),
                    name: view.name.clone(),
                };
                let label = table_ref.label();
                let detail = format!("视图 · {} 列", view.columns.len());
                push_object_match_with(
                    &mut matches,
                    &connection,
                    &applied.query,
                    applied.ignore_case,
                    label,
                    detail,
                    SearchTarget::View(table_ref),
                );
            }
            for routine in &metadata.routines {
                let routine_ref = RoutineRef {
                    database: routine.database.clone(),
                    schema: routine.schema.clone(),
                    name: routine.name.clone(),
                    kind: routine.kind,
                };
                let label = routine_ref.label();
                let detail = routine.kind.label().to_string();
                push_object_match_with(
                    &mut matches,
                    &connection,
                    &applied.query,
                    applied.ignore_case,
                    label,
                    detail,
                    SearchTarget::Routine(routine_ref),
                );
            }
            for table in metadata.tables.iter().chain(metadata.views.iter()) {
                let table_ref = TableRef {
                    database: table.database.clone(),
                    schema: table.schema.clone(),
                    name: table.name.clone(),
                };
                for trigger in &table.triggers {
                    let label = format!("{}.{}", table_ref.label(), trigger.name);
                    let detail = format!("触发器 · {} {}", trigger.timing, trigger.events);
                    push_object_match_with(
                        &mut matches,
                        &connection,
                        &applied.query,
                        applied.ignore_case,
                        label,
                        detail,
                        SearchTarget::Trigger(table_ref.clone(), trigger.name.clone()),
                    );
                }
            }
            if applied.search_definitions {
                for definition in self.definition_matches.iter().cloned() {
                    if definition.connection_id != connection.id {
                        continue;
                    }
                    let key = search_target_key(definition.connection_id, &definition.target);
                    if let Some(existing) = matches
                        .iter_mut()
                        .find(|item| search_target_key(item.connection_id, &item.target) == key)
                    {
                        existing.definition_matched = true;
                    } else {
                        matches.push(definition);
                    }
                }
            }
            matches.retain(|item| {
                if item.connection_id != connection.id {
                    return false;
                }
                if !applied.kinds[ObjectSearchKind::of(item).index()] {
                    return false;
                }
                if object_match_is_system(item, connection.kind) {
                    return false;
                }
                match applied.scope {
                    ObjectSearchScope::SingleDatabase => applied
                        .database
                        .as_deref()
                        .is_some_and(|database| {
                            object_match_database_name(item, connection.kind) == database
                        }),
                    ObjectSearchScope::AllDatabases => true,
                }
            });
            matches.sort_by(|left, right| {
                ObjectSearchKind::of(left)
                    .index()
                    .cmp(&ObjectSearchKind::of(right).index())
                    .then_with(|| {
                        object_match_rank(left, &applied.query, applied.ignore_case)
                            .cmp(&object_match_rank(right, &applied.query, applied.ignore_case))
                    })
                    .then_with(|| {
                        object_match_database_name(left, connection.kind)
                            .to_lowercase()
                            .cmp(
                                &object_match_database_name(right, connection.kind).to_lowercase(),
                            )
                    })
                    .then_with(|| {
                        object_match_schema(left)
                            .unwrap_or("")
                            .to_lowercase()
                            .cmp(&object_match_schema(right).unwrap_or("").to_lowercase())
                    })
                    .then_with(|| left.label.to_lowercase().cmp(&right.label.to_lowercase()))
            });
        }
        let total_matches = matches.len();
        let truncated = total_matches > applied_limit;
        matches.truncate(applied_limit);

        let search_id = egui::Id::unique("object-search-input");
        if self.focus_object_search {
            ctx.memory_mut(|memory| memory.request_focus(search_id));
            self.focus_object_search = false;
        }
        let mut selected = self.object_search_selected.min(matches.len().saturating_sub(1));
        let mut activate = false;
        let input_focused = ctx.memory(|memory| memory.has_focus(search_id));
        if input_focused {
            let enter =
                ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            if enter {
                submit_search = true;
            }
        }
        if input_focused && !matches.is_empty() {
            let (down, up) = ctx.input_mut(|input| {
                (
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                )
            });
            if down || up {
                let current = matches.iter().position(|item| {
                    Some(object_search_item_key(item).as_str()) == preview_target.as_deref()
                });
                selected = match current {
                    Some(current) if down => (current + 1).min(matches.len() - 1),
                    Some(current) => current.saturating_sub(1),
                    None if down => 0,
                    None => matches.len() - 1,
                };
                preview_target = Some(object_search_item_key(&matches[selected]));
            }
        }
        if preview_target.is_none()
            && !input_focused
            && !active_query.is_empty()
            && let Some(item) = matches.get(selected)
        {
            preview_target = Some(object_search_item_key(item));
        }
        if let Some(item) = matches.get(selected) {
            let key = object_search_item_key(item);
            if preview_target.as_deref() == Some(key.as_str())
                && !matches!(item.target, SearchTarget::Table(_))
            {
                self.ensure_object_preview(item, &key);
            }
        }

        let tokens = Tokens::of(ctx);
        let faint = faint_color(self.dark);
        let connection_name = connection.name.clone();
        let connection_kind = connection.kind;
        let has_procedural = !matches!(connection.kind, ConnectionKind::Sqlite);
        let scope_hint = if visible_databases.len() > 1 {
            format!("可访问 {} 个库", visible_databases.len())
        } else {
            "单库连接".to_string()
        };
        let default_size = egui::vec2(1120.0, 720.0);
        let pos = *self
            .object_search_window_pos
            .get_or_insert_with(|| floating_window_default_pos(ctx, default_size));
        let previews = &self.object_search_previews;
        let editor_tokens = EditorTokens::of(ctx);
        let mut drag_delta = egui::Vec2::ZERO;

        let window_response = egui::Window::new("对象搜索")
            .id(egui::Id::unique("object-search-window"))
            .title_bar(false)
            .movable(true)
            .resizable(true)
            .collapsible(false)
            .order(egui::Order::Middle)
            .default_size(default_size)
            .min_size([820.0, 520.0])
            .current_pos(pos)
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                floating_window_block_body_drag(ui, "object-search-window");
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                ui.set_width(ui.available_width());
                if !egui::Popup::is_any_open(ctx)
                    && ctx.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    })
                {
                    open = false;
                }
                let mut close_header = false;
                let header =
                    modal_header_with_metrics(ui, "对象搜索", "", &tokens, &mut close_header);
                if close_header {
                    open = false;
                }
                drag_delta = floating_window_header_drag(
                    ui,
                    &header,
                    egui::Id::unique("object-search-window-header-drag"),
                );
                modal_body(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    ui.style_mut().visuals.extreme_bg_color = tokens.surface.overlay;
                    ui.style_mut().visuals.widgets.inactive.bg_stroke =
                        egui::Stroke::new(1.0, tokens.border.strong);
                    ui.style_mut().visuals.widgets.hovered.bg_stroke =
                        egui::Stroke::new(1.0, tokens.accent.default);
                    ui.style_mut().visuals.widgets.active.bg_stroke =
                        egui::Stroke::new(1.0, tokens.accent.default);

                    egui::Frame::new()
                        .fill(tokens.surface.panel)
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 8.0;

                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            let (icon_rect, _) = ui.allocate_exact_size(
                                egui::vec2(16.0, 16.0),
                                egui::Sense::hover(),
                            );
                            Icon::Search.paint(ui.painter(), icon_rect, tokens.text.default);
                            ui.label(
                                egui::RichText::new("对象搜索")
                                    .strong()
                                    .color(tokens.text.default),
                            );
                            ui.label(
                                egui::RichText::new(&connection_name)
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("范围")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let all_label = if connection_kind == ConnectionKind::Sqlite {
                                "所有附加库"
                            } else {
                                "所有可见库"
                            };
                            let mut scope_choice = scope;
                            egui::ComboBox::from_id_salt("object-search-scope")
                                .selected_text(
                                    egui::RichText::new(match scope {
                                        ObjectSearchScope::SingleDatabase => "单个数据库",
                                        ObjectSearchScope::AllDatabases => all_label,
                                    })
                                    .size(11.0),
                                )
                                .width(108.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut scope_choice,
                                        ObjectSearchScope::SingleDatabase,
                                        "单个数据库",
                                    );
                                    ui.selectable_value(
                                        &mut scope_choice,
                                        ObjectSearchScope::AllDatabases,
                                        all_label,
                                    );
                                });
                            if scope_choice != scope {
                                scope = scope_choice;
                                if scope == ObjectSearchScope::AllDatabases {
                                    selected_database = None;
                                    effective_database = None;
                                }
                            }
                            if scope == ObjectSearchScope::SingleDatabase {
                                ui.label(
                                    egui::RichText::new("数据库")
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                );
                                let database_label = effective_database
                                    .clone()
                                    .unwrap_or_else(|| "未选择数据库".to_string());
                                let mut chosen_database = None;
                                egui::ComboBox::from_id_salt("object-search-database")
                                    .selected_text(
                                        egui::RichText::new(database_label).size(11.0),
                                    )
                                    .width(132.0)
                                    .show_ui(ui, |ui| {
                                        if visible_databases.is_empty() {
                                            ui.weak("未选择数据库");
                                        }
                                        for database in &visible_databases {
                                            let selected = effective_database.as_deref()
                                                == Some(database.as_str());
                                            if ui
                                                .selectable_label(selected, database)
                                                .clicked()
                                            {
                                                chosen_database = Some(database.clone());
                                            }
                                        }
                                    });
                                if let Some(database) = chosen_database {
                                    selected_database = Some(database.clone());
                                    effective_database = Some(database);
                                }
                            }
                            ui.checkbox(
                                &mut ignore_case,
                                egui::RichText::new("忽略大小写")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        });

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let button_width = 72.0;
                            let edit_width =
                                (ui.available_width() - button_width - 8.0).max(160.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut query)
                                    .id(search_id)
                                    .hint_text(
                                        "输入对象名、表名、字段名或 SQL 片段（至少 2 个字符，回车搜索）",
                                    )
                                    .desired_width(edit_width)
                                    .margin(egui::Margin::symmetric(10, 5))
                                    .align(egui::Align2::LEFT_CENTER),
                            );
                            if search_button(
                                ui,
                                "搜索",
                                SearchButtonStyle::Primary,
                                Some(Icon::Search),
                                true,
                                &tokens,
                            )
                            .clicked()
                            {
                                submit_search = true;
                            }
                        });

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for kind in ObjectSearchKind::ALL {
                                let index = kind.index();
                                let supported = !matches!(
                                    kind,
                                    ObjectSearchKind::Procedure | ObjectSearchKind::Function
                                ) || has_procedural;
                                let active = kinds[index];
                                if search_chip(ui, kind.label(), active, supported, &tokens)
                                    .clicked()
                                {
                                    kinds[index] = !active;
                                }
                            }
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("匹配")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let mut match_defs = search_definitions;
                            egui::ComboBox::from_id_salt("object-search-match-mode")
                                .selected_text(
                                    egui::RichText::new(if match_defs {
                                        "名称 + 定义"
                                    } else {
                                        "仅名称"
                                    })
                                    .size(11.0),
                                )
                                .width(112.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut match_defs, true, "名称 + 定义");
                                    ui.selectable_value(&mut match_defs, false, "仅名称");
                                });
                            if match_defs != search_definitions {
                                search_definitions = match_defs;
                            }
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("上限")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let mut limit_choice = limit;
                            egui::ComboBox::from_id_salt("object-search-limit")
                                .selected_text(egui::RichText::new(limit.to_string()).size(11.0))
                                .width(64.0)
                                .show_ui(ui, |ui| {
                                    for option in [100usize, 200, 500, 1000] {
                                        ui.selectable_value(
                                            &mut limit_choice,
                                            option,
                                            option.to_string(),
                                        );
                                    }
                                });
                            limit = limit_choice;
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(&scope_hint)
                                            .size(10.0)
                                            .color(faint),
                                    );
                                },
                            );
                        });
                    });

                let (divider, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(divider, 0.0, tokens.border.default);

                let body_height = ui.available_height().max(220.0);
                let total_width = ui.available_width();
                let left_width =
                    (total_width * 0.42).clamp(300.0, (total_width - 281.0).max(300.0));
                let right_width = (total_width - left_width - 1.0).max(200.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_width, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(egui::vec2(left_width, body_height));
                            egui::Frame::new()
                                .fill(tokens.surface.raised)
                                .inner_margin(egui::Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let heading = if !has_applied {
                                            "尚未搜索".to_string()
                                        } else if active_query.trim().is_empty() {
                                            "搜索结果".to_string()
                                        } else if defining {
                                            "正在搜索定义…".to_string()
                                        } else if matches.is_empty() {
                                            "没有结果".to_string()
                                        } else {
                                            format!(
                                                "结果 {} 条{}",
                                                matches.len(),
                                                if truncated { "+" } else { "" }
                                            )
                                        };
                                        ui.label(
                                            egui::RichText::new(heading)
                                                .size(11.0)
                                                .color(tokens.text.muted),
                                        );
                                    });
                                });
                            let (head_line, _) = ui.allocate_exact_size(
                                egui::vec2(left_width, 1.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(head_line, 0.0, tokens.border.default);
                            if truncated {
                                egui::Frame::new()
                                    .fill(mix_color(
                                        tokens.surface.canvas,
                                        tokens.status.warning,
                                        0.10,
                                    ))
                                    .inner_margin(egui::Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "结果已达到上限 {applied_limit} 条，请补充关键字或缩小范围。"
                                            ))
                                            .size(11.0)
                                            .color(tokens.status.warning),
                                        );
                                    });
                                let (warning_line, _) = ui.allocate_exact_size(
                                    egui::vec2(left_width, 1.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter()
                                    .rect_filled(warning_line, 0.0, tokens.border.default);
                            }
                            let list_height = ui.available_height().max(100.0);
                            egui::ScrollArea::vertical()
                                .id_salt("object-search-results")
                                .max_height(list_height)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                                    let row_width = ui.available_width().max(120.0);
                                    ui.set_width(row_width);
                                    if !has_applied {
                                        search_empty_state(
                                            ui,
                                            "输入关键字后按 Enter 或点击「搜索」。",
                                            "输入对象名、表名、字段名或 SQL 片段后按 Enter 或点击搜索。",
                                            &tokens,
                                        );
                                    } else if active_query.trim().is_empty() {
                                        search_empty_state(
                                            ui,
                                            "按名称或定义搜索当前连接中的数据库对象。",
                                            "定义搜索可以按表名、字段名或业务关键字定位存储过程、函数、视图和触发器。",
                                            &tokens,
                                        );
                                    } else if active_scope == ObjectSearchScope::SingleDatabase
                                        && active_database.is_none()
                                    {
                                        search_empty_state(
                                            ui,
                                            "请选择数据库。",
                                            "当前连接没有可搜索的数据库，或元数据尚未加载。",
                                            &tokens,
                                        );
                                    } else if matches.is_empty() {
                                        if defining {
                                            ui.add_space(36.0);
                                            ui.vertical_centered(|ui| {
                                                ui.spinner();
                                                ui.add_space(4.0);
                                                ui.label(
                                                    egui::RichText::new("正在读取数据字典…")
                                                        .size(11.0)
                                                        .color(tokens.text.muted),
                                                );
                                            });
                                        } else {
                                            search_empty_state(
                                                ui,
                                                "未找到匹配对象。",
                                                "可以尝试：打开「名称 + 定义」、勾选更多对象类型或缩短关键字。",
                                                &tokens,
                                            );
                                        }
                                    } else {
                                        for kind in ObjectSearchKind::ALL {
                                            let group: Vec<usize> = matches
                                                .iter()
                                                .enumerate()
                                                .filter(|(_, item)| ObjectSearchKind::of(item) == kind)
                                                .map(|(index, _)| index)
                                                .collect();
                                            if group.is_empty() {
                                                continue;
                                            }
                                            let is_collapsed = collapsed[kind.index()];
                                            let (head_rect, head_response) = ui
                                                .allocate_exact_size(
                                                    egui::vec2(row_width, 22.0),
                                                    egui::Sense::click(),
                                                );
                                            let head_hovered = head_response.hovered();
                                            let painter = ui.painter();
                                            painter.rect_filled(
                                                head_rect,
                                                0.0,
                                                tokens.surface.raised,
                                            );
                                            let chevron_rect = egui::Rect::from_min_size(
                                                egui::pos2(
                                                    head_rect.left() + 8.0,
                                                    head_rect.center().y - 5.0,
                                                ),
                                                egui::vec2(10.0, 10.0),
                                            );
                                            let chevron = if is_collapsed {
                                                Icon::ChevronRight
                                            } else {
                                                Icon::ChevronDown
                                            };
                                            chevron.paint(
                                                painter,
                                                chevron_rect,
                                                if head_hovered {
                                                    tokens.text.default
                                                } else {
                                                    tokens.text.muted
                                                },
                                            );
                                            let head_color = if head_hovered {
                                                tokens.text.default
                                            } else {
                                                tokens.text.muted
                                            };
                                            let label_font = egui::FontId::new(
                                                10.0,
                                                egui::FontFamily::Proportional,
                                            );
                                            let label_width = painter
                                                .layout_no_wrap(
                                                    kind.label().to_string(),
                                                    label_font.clone(),
                                                    head_color,
                                                )
                                                .size()
                                                .x;
                                            painter.text(
                                                egui::pos2(
                                                    head_rect.left() + 22.0,
                                                    head_rect.center().y,
                                                ),
                                                egui::Align2::LEFT_CENTER,
                                                kind.label(),
                                                label_font,
                                                head_color,
                                            );
                                            painter.text(
                                                egui::pos2(
                                                    head_rect.left() + 22.0 + label_width + 6.0,
                                                    head_rect.center().y,
                                                ),
                                                egui::Align2::LEFT_CENTER,
                                                group.len().to_string(),
                                                egui::FontId::new(
                                                    10.0,
                                                    egui::FontFamily::Proportional,
                                                ),
                                                faint,
                                            );
                                            if head_response
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                collapsed[kind.index()] = !is_collapsed;
                                            }
                                            if is_collapsed {
                                                continue;
                                            }
                                            for index in group {
                                                let item = &matches[index];
                                                let item_key = object_search_item_key(item);
                                                let is_selected = index == selected
                                                    && preview_target.as_deref()
                                                        == Some(item_key.as_str());
                                                let (rect, response) = ui.allocate_exact_size(
                                                    egui::vec2(row_width, 46.0),
                                                    egui::Sense::click(),
                                                );
                                                let hovered = response.hovered();
                                                let background = if is_selected {
                                                    mix_color(
                                                        tokens.surface.canvas,
                                                        tokens.accent.default,
                                                        0.10,
                                                    )
                                                } else if hovered {
                                                    tokens.surface.raised
                                                } else {
                                                    egui::Color32::TRANSPARENT
                                                };
                                                let painter = ui.painter();
                                                if background.a() > 0 {
                                                    painter.rect_filled(
                                                        rect,
                                                        0.0,
                                                        background,
                                                    );
                                                }
                                                if is_selected {
                                                    painter.rect_filled(
                                                        egui::Rect::from_min_size(
                                                            rect.min,
                                                            egui::vec2(2.0, rect.height()),
                                                        ),
                                                        0.0,
                                                        tokens.accent.default,
                                                    );
                                                }
                                                let icon_rect = egui::Rect::from_min_size(
                                                    egui::pos2(
                                                        rect.left() + 10.0,
                                                        rect.top() + 8.0,
                                                    ),
                                                    egui::vec2(14.0, 14.0),
                                                );
                                                paint_object_kind_icon(
                                                    painter,
                                                    kind,
                                                    icon_rect,
                                                    tokens.accent.default,
                                                );
                                                let badge_font = egui::FontId::new(
                                                    9.5,
                                                    egui::FontFamily::Proportional,
                                                );
                                                let mut badges: Vec<(
                                                    String,
                                                    egui::Color32,
                                                    egui::Color32,
                                                )> = Vec::new();
                                                let item_database =
                                                    object_match_database_name(item, connection_kind);
                                                if scope == ObjectSearchScope::AllDatabases
                                                    && !item_database.is_empty()
                                                    && !item.label.starts_with(&format!(
                                                        "{item_database}."
                                                    ))
                                                {
                                                    badges.push((
                                                        item_database.to_string(),
                                                        tokens.text.muted,
                                                        tokens.border.strong,
                                                    ));
                                                }
                                                if item.name_matched {
                                                    badges.push((
                                                        "名称".into(),
                                                        tokens.accent.default,
                                                        tokens.accent.default,
                                                    ));
                                                }
                                                if item.definition_matched {
                                                    badges.push((
                                                        "定义".into(),
                                                        tokens.accent.default,
                                                        tokens.accent.default,
                                                    ));
                                                }
                                                let badges_width: f32 = badges
                                                    .iter()
                                                    .map(|(text, _, _)| {
                                                        painter
                                                            .layout_no_wrap(
                                                                text.clone(),
                                                                badge_font.clone(),
                                                                tokens.text.default,
                                                            )
                                                            .size()
                                                            .x
                                                            + 14.0
                                                    })
                                                    .sum();
                                                let name_max = (rect.width()
                                                    - 40.0
                                                    - badges_width)
                                                    .max(48.0);
                                                let name_font = egui::FontId::new(
                                                    12.0,
                                                    egui::FontFamily::Monospace,
                                                );
                                                let name_width = paint_elided(
                                                    painter,
                                                    egui::pos2(
                                                        rect.left() + 30.0,
                                                        rect.top() + 6.0,
                                                    ),
                                                    &item.label,
                                                    name_font,
                                                    tokens.text.default,
                                                    name_max,
                                                );
                                                let mut badge_x =
                                                    rect.left() + 30.0 + name_width + 5.0;
                                                for (text, color, border) in badges {
                                                    badge_x += paint_badge(
                                                        painter,
                                                        badge_x,
                                                        rect.top() + 14.0,
                                                        &text,
                                                        color,
                                                        border,
                                                        &badge_font,
                                                    );
                                                }
                                                let detail_font = egui::FontId::new(
                                                    10.0,
                                                    egui::FontFamily::Proportional,
                                                );
                                                let detail_max = (rect.width() - 40.0).max(40.0);
                                                paint_elided(
                                                    painter,
                                                    egui::pos2(
                                                        rect.left() + 30.0,
                                                        rect.top() + 25.0,
                                                    ),
                                                    &item.detail,
                                                    detail_font,
                                                    tokens.text.muted,
                                                    detail_max,
                                                );
                                                let response = response.on_hover_cursor(
                                                    egui::CursorIcon::PointingHand,
                                                );
                                                if response.clicked() {
                                                    selected = index;
                                                    preview_target = Some(item_key.clone());
                                                    ui.ctx().request_repaint();
                                                }
                                                if response.double_clicked() {
                                                    selected = index;
                                                    preview_target = Some(item_key.clone());
                                                    activate = true;
                                                }
                                            }
                                        }
                                    }
                                });
                        },
                    );
                    let (separator, _) =
                        ui.allocate_exact_size(egui::vec2(1.0, body_height), egui::Sense::hover());
                    ui.painter().rect_filled(separator, 0.0, tokens.border.default);
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_width, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(egui::vec2(right_width, body_height));
                            let selected_item = matches.get(selected).cloned();
                            let Some(item) = selected_item else {
                                preview_empty_state(
                                    ui,
                                    ui.available_rect_before_wrap(),
                                    "选择一个结果查看定义。",
                                    "单击结果预览定义，双击打开定义。",
                                    &tokens,
                                );
                                return;
                            };
                            let kind = ObjectSearchKind::of(&item);
                            let key = object_search_item_key(&item);
                            let is_preview_target =
                                preview_target.as_deref() == Some(key.as_str());
                            let preview = if is_preview_target {
                                previews.get(&key)
                            } else {
                                None
                            };
                            egui::Frame::new()
                                .fill(tokens.surface.panel)
                                .inner_margin(egui::Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            let actions_width = match kind {
                                                ObjectSearchKind::Table => 160.0,
                                                ObjectSearchKind::View => 360.0,
                                                ObjectSearchKind::Trigger => 270.0,
                                                ObjectSearchKind::Procedure
                                                | ObjectSearchKind::Function => 360.0,
                                            };
                                            ui.set_max_width(
                                                (right_width - actions_width).max(120.0),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&item.label)
                                                        .monospace()
                                                        .size(12.0)
                                                        .strong()
                                                        .color(tokens.text.default),
                                                )
                                                .truncate(),
                                            );
                                            ui.add_space(2.0);
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "{} · {}",
                                                    kind.label(),
                                                    item.connection_name
                                                ))
                                                .size(10.0)
                                                .color(tokens.text.muted),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                let has_ddl =
                                                    matches!(preview, Some(Ok(_)));
                                                match &item.target {
                                                    SearchTarget::Table(table) => {
                                                        if search_button(
                                                            ui,
                                                            "复制限定名",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            copy_text =
                                                                Some(item.label.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "查看数据",
                                                            SearchButtonStyle::MiniPrimary,
                                                            None,
                                                            supports_table_page(
                                                                item.connection_kind,
                                                            ),
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action =
                                                                Some(SearchAction::TableData(
                                                                    item.connection_id,
                                                                    table.clone(),
                                                                ));
                                                        }
                                                    }
                                                    SearchTarget::View(table) => {
                                                        if search_button(
                                                            ui,
                                                            "复制限定名",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            copy_text =
                                                                Some(item.label.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "复制 DDL",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                            && let Some(Ok(sql)) = preview
                                                        {
                                                            copy_text = Some(sql.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "在编辑器中打开",
                                                            SearchButtonStyle::MiniPrimary,
                                                            None,
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action = Some(
                                                                SearchAction::OpenDefinition(
                                                                    item.connection_id,
                                                                    item.clone(),
                                                                ),
                                                            );
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "查看数据",
                                                            SearchButtonStyle::Mini,
                                                            None,
                                                            supports_table_page(
                                                                item.connection_kind,
                                                            ),
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action =
                                                                Some(SearchAction::TableData(
                                                                    item.connection_id,
                                                                    table.clone(),
                                                                ));
                                                        }
                                                    }
                                                    SearchTarget::Routine(routine) => {
                                                        if search_button(
                                                            ui,
                                                            "复制限定名",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            copy_text =
                                                                Some(item.label.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "复制 DDL",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                            && let Some(Ok(sql)) = preview
                                                        {
                                                            copy_text = Some(sql.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "在编辑器中打开",
                                                            SearchButtonStyle::MiniPrimary,
                                                            None,
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action = Some(
                                                                SearchAction::OpenDefinition(
                                                                    item.connection_id,
                                                                    item.clone(),
                                                                ),
                                                            );
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "生成调用 SQL",
                                                            SearchButtonStyle::Mini,
                                                            None,
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action =
                                                                Some(SearchAction::GenerateCall(
                                                                    item.connection_id,
                                                                    routine.clone(),
                                                                ));
                                                        }
                                                    }
                                                    SearchTarget::Trigger(_, _) => {
                                                        if search_button(
                                                            ui,
                                                            "复制限定名",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            copy_text =
                                                                Some(item.label.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "复制 DDL",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                            && let Some(Ok(sql)) = preview
                                                        {
                                                            copy_text = Some(sql.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "在编辑器中打开",
                                                            SearchButtonStyle::MiniPrimary,
                                                            None,
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action = Some(
                                                                SearchAction::OpenDefinition(
                                                                    item.connection_id,
                                                                    item.clone(),
                                                                ),
                                                            );
                                                        }
                                                    }
                                                }
                                            },
                                        );
                                    });
                                });
                            let (preview_line, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 1.0),
                                egui::Sense::hover(),
                            );
                            ui.painter()
                                .rect_filled(preview_line, 0.0, tokens.border.default);
                            let area = ui.available_rect_before_wrap();
                            if let SearchTarget::Table(table_ref) = &item.target {
                                if !is_preview_target {
                                    preview_empty_state(
                                        ui,
                                        area,
                                        "选择一个结果查看表结构。",
                                        "单击结果预览表结构，双击查看数据。",
                                        &tokens,
                                    );
                                } else if let Some(table) = metadata.find_table(
                                    table_ref.database.as_deref(),
                                    table_ref.schema.as_deref(),
                                    &table_ref.name,
                                ) {
                                    preview_table_structure_state(ui, area, table, &tokens);
                                } else {
                                    preview_empty_state(
                                        ui,
                                        area,
                                        "未找到表结构。",
                                        "请刷新元数据后重试。",
                                        &tokens,
                                    );
                                }
                            } else if !is_preview_target {
                                preview_empty_state(
                                    ui,
                                    area,
                                    "选择一个结果查看定义。",
                                    "单击结果预览定义，双击打开定义。",
                                    &tokens,
                                );
                            } else {
                                match preview {
                                    None => {
                                        ui.ctx().request_repaint();
                                        preview_loading_state(ui, area, &tokens);
                                    }
                                    Some(Ok(sql)) => {
                                        preview_code_state(
                                            ui,
                                            area,
                                            sql,
                                            preview_dialect,
                                            &tokens,
                                            &editor_tokens,
                                        );
                                    }
                                    Some(Err(message)) => {
                                        preview_error_state(ui, area, message, &tokens);
                                    }
                                }
                            }
                            let _ = ui.allocate_rect(area, egui::Sense::hover());
                        },
                    );
                });
                });
            });

        if let Some(response) = window_response {
            finish_floating_window(
                ctx,
                &mut self.object_search_window_pos,
                response.response.rect,
                drag_delta,
            );
        }

        if let Some(text) = copy_text {
            ctx.copy_text(text);
        }
        self.show_object_search = open;
        self.object_search = query.clone();
        self.object_search_selected = selected;
        self.object_search_kinds = kinds;
        self.object_search_collapsed = collapsed;
        self.object_search_preview_target = preview_target;
        self.object_search_scope = scope;
        self.object_search_database = selected_database;
        self.object_search_ignore_case = ignore_case;
        self.object_search_limit = limit;
        self.search_definitions = search_definitions;
        if submit_search {
            let submitted_query = query.trim().to_string();
            let context_key = object_search_context_key(
                &connection,
                scope,
                effective_database.as_deref(),
                &submitted_query,
                ignore_case,
            );
            let should_search_definitions =
                search_definitions && submitted_query.chars().count() >= 2;
            self.object_search_applied = Some(ObjectSearchApplied {
                connection_id: connection.id,
                context_key: context_key.clone(),
                query: submitted_query,
                scope,
                database: effective_database.clone(),
                ignore_case,
                search_definitions,
                limit,
                kinds,
            });
            self.object_search_previews.clear();
            self.definition_search_job = None;
            self.definition_matches.clear();
            self.object_search_selected = 0;
            self.object_search_preview_target = None;
            if should_search_definitions {
                self.start_definition_search(&context_key);
            }
        }
        if !open {
            self.object_search_connection_id = None;
            self.reset_object_search_results();
        }
        if action.is_none()
            && activate
            && let Some(item) = matches.get(selected)
        {
            action = Some(match &item.target {
                SearchTarget::Table(table) => {
                    SearchAction::TableData(item.connection_id, table.clone())
                }
                SearchTarget::View(_)
                | SearchTarget::Routine(_)
                | SearchTarget::Trigger(_, _) => {
                    SearchAction::OpenDefinition(item.connection_id, item.clone())
                }
            });
        }
        let mut performed = false;
        match action {
            Some(SearchAction::TableData(connection_id, table)) => {
                self.open_table(connection_id, table);
                performed = true;
            }
            Some(SearchAction::GenerateCall(connection_id, routine)) => {
                let Some(profile) = self.connections.get(connection_id).cloned() else {
                    return;
                };
                let identifier = |name: &str| quote_identifier_for(profile.kind, name);
                let target = match profile.kind {
                    ConnectionKind::Mssql => match routine.schema.as_deref() {
                        Some(schema) if !schema.is_empty() => {
                            format!("{}.{}", identifier(schema), identifier(&routine.name))
                        }
                        _ => identifier(&routine.name),
                    },
                    ConnectionKind::Mysql => match routine.database.as_deref() {
                        Some(database) if !database.is_empty() => {
                            format!("{}.{}", identifier(database), identifier(&routine.name))
                        }
                        _ => identifier(&routine.name),
                    },
                    ConnectionKind::Sqlite => return,
                };
                let sql = match routine.kind {
                    RoutineKind::Procedure if profile.kind == ConnectionKind::Mssql => {
                        format!("EXEC {target};")
                    }
                    RoutineKind::Procedure => format!("CALL {target}();"),
                    RoutineKind::Function => format!("SELECT {target}();"),
                };
                if let Some(index) = self.create_tab_with_sql(connection_id, sql, false) {
                    if let Some(tab) = self.tabs.get_mut(index) {
                        tab.title = format!("调用 · {}", routine.name);
                    }
                    performed = true;
                }
            }
            Some(SearchAction::OpenDefinition(connection_id, item)) => {
                match self.object_search_definition(&item) {
                    Ok(sql) => {
                        if let Some(index) =
                            self.create_tab_with_sql(connection_id, sql, false)
                        {
                            if let Some(tab) = self.tabs.get_mut(index) {
                                tab.title =
                                    format!("定义 · {}", object_match_object_name(&item));
                            }
                            performed = true;
                        }
                    }
                    Err(message) => {
                        self.status = message;
                    }
                }
            }
            None => {}
        }
        if performed {
            self.show_object_search = false;
            self.object_search_connection_id = None;
            self.reset_object_search_results();
        }
    }

    pub(super) fn reset_object_search_results(&mut self) {
        self.object_search_applied = None;
        self.definition_search_job = None;
        self.definition_matches.clear();
        self.object_search_previews.clear();
        self.object_search_preview_target = None;
        self.object_search_selected = 0;
    }

    pub(super) fn object_search_definition(&mut self, item: &ObjectMatch) -> Result<String, String> {
        if matches!(item.target, SearchTarget::Table(_)) {
            return Err("表没有 SQL 定义。".to_string());
        }
        let key = object_search_item_key(item);
        self.ensure_object_preview(item, &key);
        self.object_search_previews
            .get(&key)
            .cloned()
            .unwrap_or_else(|| Err("无法读取对象定义。".to_string()))
    }

    /// Loads the SQL definition shown in the object search preview pane,
    /// caching one result per object. The existing definition actions fill
    /// `ddl_view`, so their output is captured here and any open DDL window
    /// or status message is restored afterwards.
    pub(super) fn ensure_object_preview(&mut self, item: &ObjectMatch, key: &str) {
        if matches!(item.target, SearchTarget::Table(_))
            || self.object_search_previews.contains_key(key)
        {
            return;
        }
        let saved_ddl = self.ddl_view.take();
        let old_status = self.status.clone();
        match &item.target {
            SearchTarget::View(table) => self.show_ddl(item.connection_id, table),
            SearchTarget::Routine(routine) => {
                self.show_routine_sql(item.connection_id, routine)
            }
            SearchTarget::Trigger(table, trigger) => {
                self.show_trigger_sql(item.connection_id, table, trigger)
            }
            SearchTarget::Table(_) => {}
        }
        let new_status = self.status.clone();
        let result = if let Some(view) = self.ddl_view.take() {
            let sql = view.sql.trim().to_string();
            if sql.is_empty() || sql.eq_ignore_ascii_case("NULL") {
                Err("该对象没有可用的 SQL 定义。".to_string())
            } else {
                Ok(view.sql)
            }
        } else if new_status != old_status && !new_status.is_empty() {
            Err(new_status)
        } else {
            Err("无法读取对象定义。".to_string())
        };
        self.ddl_view = saved_ddl;
        self.status = old_status;
        self.object_search_previews.insert(key.to_string(), result);
    }

    pub(super) fn object_search_profile(&self) -> Option<ConnectionProfile> {
        if let Some(connection_id) = self.object_search_connection_id
            && let Some(profile) = self.connections.get(connection_id)
        {
            return Some(profile.clone());
        }
        self.active_tab
            .and_then(|index| self.tabs.get(index))
            .and_then(|tab| self.connections.get(tab.connection_id))
            .cloned()
            .or_else(|| self.connections.list().first().cloned())
    }

    pub(super) fn poll_definition_search(&mut self, context: &str) {
        let Some(job) = &self.definition_search_job else {
            return;
        };
        match job.receiver.try_recv() {
            Ok(matches) => {
                let job_context = job.context.clone();
                self.definition_search_job = None;
                if job_context == context {
                    self.definition_matches = matches;
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.definition_search_job = None;
            }
        }
    }

    pub(super) fn start_definition_search(&mut self, context: &str) {
        let Some(applied) = self.object_search_applied.clone() else {
            return;
        };
        let Some(profile) = self.connections.get(applied.connection_id).cloned() else {
            return;
        };
        let metadata = self.metadata.get(&profile.id).cloned().unwrap_or_default();
        let visible = object_search_visible_databases(&profile, &metadata);
        let effective = object_search_effective_database(
            applied.scope,
            applied.database.as_deref(),
            &visible,
            metadata.current_database.as_deref(),
        );
        let databases: Vec<String> = match applied.scope {
            ObjectSearchScope::SingleDatabase => effective.into_iter().collect(),
            ObjectSearchScope::AllDatabases => {
                let mut list = visible;
                if let Some(current) = metadata.current_database.as_ref()
                    && let Some(position) = list.iter().position(|database| database == current)
                {
                    let current = list.remove(position);
                    list.insert(0, current);
                }
                list.truncate(100);
                list
            }
        };
        if databases.is_empty() {
            self.definition_matches.clear();
            return;
        }
        let needle = applied.query;
        let ignore_case = applied.ignore_case;
        let config = self.server_configs.get(&profile.id).cloned();
        let targets = vec![(profile.clone(), config, databases)];
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let matches = search_definition_text(&targets, &needle, ignore_case);
            let _ = sender.send(matches);
        });
        self.definition_search_job = Some(DefinitionSearchJob {
            receiver,
            context: context.to_string(),
        });
    }
}

pub(super) fn search_target_key(connection_id: u64, target: &SearchTarget) -> String {
    match target {
        SearchTarget::Table(table) => format!(
            "{connection_id}:table:{}:{}:{}",
            table.database.as_deref().unwrap_or(""),
            table.schema.as_deref().unwrap_or(""),
            table.name
        ),
        SearchTarget::View(table) => format!(
            "{connection_id}:view:{}:{}:{}",
            table.database.as_deref().unwrap_or(""),
            table.schema.as_deref().unwrap_or(""),
            table.name
        ),
        SearchTarget::Routine(routine) => format!(
            "{connection_id}:routine:{}:{}:{}:{}",
            routine.kind.label(),
            routine.database.as_deref().unwrap_or(""),
            routine.schema.as_deref().unwrap_or(""),
            routine.name
        ),
        SearchTarget::Trigger(table, trigger) => format!(
            "{connection_id}:trigger:{}:{}:{}:{}",
            table.database.as_deref().unwrap_or(""),
            table.schema.as_deref().unwrap_or(""),
            table.name,
            trigger
        ),
    }
}

pub(super) fn object_search_item_key(item: &ObjectMatch) -> String {
    search_target_key(item.connection_id, &item.target)
}

pub(super) fn object_search_visible_databases(
    connection: &ConnectionProfile,
    metadata: &Metadata,
) -> Vec<String> {
    let mut databases = metadata.databases.clone();
    if connection.kind == ConnectionKind::Sqlite && !databases.iter().any(|db| db == "main") {
        databases.insert(0, "main".to_string());
    }
    if databases.is_empty() {
        if let Some(current) = metadata.current_database.clone() {
            databases.push(current);
        } else if connection.kind != ConnectionKind::Sqlite
            && let Some(database) = connection.database.clone()
        {
            databases.push(database);
        }
    }
    databases.retain(|database| !is_system_database(connection.kind, database));
    databases
}

pub(super) fn object_search_effective_database(
    scope: ObjectSearchScope,
    selected: Option<&str>,
    visible: &[String],
    current: Option<&str>,
) -> Option<String> {
    if scope != ObjectSearchScope::SingleDatabase {
        return None;
    }
    if let Some(selected) = selected.filter(|value| !value.is_empty())
        && visible.iter().any(|database| database == selected)
    {
        return Some(selected.to_string());
    }
    if let Some(current) = current.filter(|value| !value.is_empty())
        && visible.iter().any(|database| database == current)
    {
        return Some(current.to_string());
    }
    visible.first().cloned()
}

pub(super) fn object_search_context_key(
    connection: &ConnectionProfile,
    scope: ObjectSearchScope,
    database: Option<&str>,
    query: &str,
    ignore_case: bool,
) -> String {
    format!(
        "{}|{:?}|{}|{}|{}",
        connection.id,
        scope,
        database.unwrap_or(""),
        query,
        ignore_case
    )
}

pub(super) fn object_match_database(item: &ObjectMatch) -> Option<&str> {
    match &item.target {
        SearchTarget::Table(table) | SearchTarget::View(table) => table.database.as_deref(),
        SearchTarget::Routine(routine) => routine.database.as_deref(),
        SearchTarget::Trigger(table, _) => table.database.as_deref(),
    }
}

pub(super) fn object_match_schema(item: &ObjectMatch) -> Option<&str> {
    match &item.target {
        SearchTarget::Table(table) | SearchTarget::View(table) => table.schema.as_deref(),
        SearchTarget::Routine(routine) => routine.schema.as_deref(),
        SearchTarget::Trigger(table, _) => table.schema.as_deref(),
    }
}

pub(super) fn object_match_object_name(item: &ObjectMatch) -> &str {
    match &item.target {
        SearchTarget::Table(table) | SearchTarget::View(table) => &table.name,
        SearchTarget::Routine(routine) => &routine.name,
        SearchTarget::Trigger(_, trigger) => trigger,
    }
}

pub(super) fn object_match_database_name(item: &ObjectMatch, kind: ConnectionKind) -> &str {
    match object_match_database(item) {
        Some(database) => database,
        None if kind == ConnectionKind::Sqlite => "main",
        None => "",
    }
}

pub(super) fn is_system_database(kind: ConnectionKind, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match kind {
        ConnectionKind::Sqlite => lower == "temp" || lower.starts_with("sqlite_"),
        ConnectionKind::Mysql => matches!(
            lower.as_str(),
            "information_schema" | "mysql" | "performance_schema" | "sys"
        ),
        ConnectionKind::Mssql => {
            matches!(lower.as_str(), "master" | "tempdb" | "model" | "msdb")
        }
    }
}

pub(super) fn object_match_is_system(item: &ObjectMatch, kind: ConnectionKind) -> bool {
    if let Some(database) = object_match_database(item)
        && is_system_database(kind, database)
    {
        return true;
    }
    if let Some(schema) = object_match_schema(item) {
        let lower = schema.to_ascii_lowercase();
        if lower == "sys" || lower == "information_schema" {
            return true;
        }
    }
    if kind == ConnectionKind::Sqlite
        && object_match_object_name(item)
            .to_ascii_lowercase()
            .starts_with("sqlite_")
    {
        return true;
    }
    false
}

pub(super) fn object_match_rank(item: &ObjectMatch, needle: &str, ignore_case: bool) -> u8 {
    if needle.is_empty() {
        return 0;
    }
    if !item.name_matched {
        return 4;
    }
    let name = object_match_object_name(item);
    let (name, needle) = if ignore_case {
        (name.to_lowercase(), needle.to_lowercase())
    } else {
        (name.to_string(), needle.to_string())
    };
    if name == needle {
        0
    } else if name.starts_with(&needle) {
        1
    } else if name.contains(&needle) {
        2
    } else {
        3
    }
}

pub(crate) fn sql_preview_job(
    text: &str,
    dialect: Dialect,
    font: egui::FontId,
    editor_tokens: &EditorTokens,
    wrap_width: f32,
    highlight: Option<&str>,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width.max(80.0);
    let highlight = highlight.map(str::trim).filter(|value| !value.is_empty());
    for token in dbcraft_sql::highlight_sql(text, dialect) {
        let format = egui::TextFormat {
            font_id: font.clone(),
            color: editor_tokens.kind(egui_kind(token.kind)),
            line_height: Some(20.0),
            italics: token.kind == HighlightKind::Comment,
            ..Default::default()
        };
        append_highlighted(&mut job, &text[token.bytes], &format, highlight);
    }
    job
}

pub(super) fn append_highlighted(
    job: &mut egui::text::LayoutJob,
    segment: &str,
    base: &egui::TextFormat,
    highlight: Option<&str>,
) {
    let Some(needle) = highlight else {
        job.append(segment, 0.0, base.clone());
        return;
    };
    let lower_segment = segment.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_needle.is_empty() {
        job.append(segment, 0.0, base.clone());
        return;
    }
    let mut cursor = 0;
    while cursor < segment.len() {
        let Some(position) = lower_segment[cursor..].find(&lower_needle) else {
            job.append(&segment[cursor..], 0.0, base.clone());
            return;
        };
        let begin = cursor + position;
        let finish = begin + lower_needle.len();
        if !segment.is_char_boundary(begin) || !segment.is_char_boundary(finish) {
            job.append(&segment[cursor..], 0.0, base.clone());
            return;
        }
        if begin > cursor {
            job.append(&segment[cursor..begin], 0.0, base.clone());
        }
        let mut matched = base.clone();
        matched.background = egui::Color32::from_rgba_unmultiplied(250, 204, 21, 72);
        job.append(&segment[begin..finish], 0.0, matched);
        cursor = finish;
    }
}


pub(super) fn search_definition_text(
    connections: &[(ConnectionProfile, Option<ServerConfig>, Vec<String>)],
    needle: &str,
    ignore_case: bool,
) -> Vec<ObjectMatch> {
    let pattern = format!("%{}%", needle.to_lowercase());
    let mut matches = Vec::new();
    for (profile, config, databases) in connections {
        if matches.len() >= 1000 {
            break;
        }
        match profile.kind {
            ConnectionKind::Sqlite => {
                let Ok(session) = SqliteSession::open(&profile.target) else {
                    continue;
                };
                let Ok(result) = session.query_params(
                    "SELECT type, name, tbl_name, sql FROM sqlite_schema \
                     WHERE sql IS NOT NULL AND type IN ('table','view','trigger') \
                       AND LOWER(sql) LIKE ?1 LIMIT 60",
                    &[DbValue::Text(pattern.clone())],
                    100,
                ) else {
                    continue;
                };
                for row in result.rows {
                    let (Some(kind), Some(name), Some(sql)) = (
                        definition_text(&row, 0),
                        definition_text(&row, 1),
                        definition_text(&row, 3),
                    ) else {
                        continue;
                    };
                    if !definition_contains(&sql, needle, ignore_case) {
                        continue;
                    }
                    let table = definition_text(&row, 2).unwrap_or_else(|| name.clone());
                    let (label, target) = match kind.as_str() {
                        "table" => (
                            name.clone(),
                            SearchTarget::Table(TableRef {
                                database: None,
                                schema: None,
                                name,
                            }),
                        ),
                        "view" => (
                            name.clone(),
                            SearchTarget::View(TableRef {
                                database: None,
                                schema: None,
                                name,
                            }),
                        ),
                        "trigger" => (
                            format!("{table}.{name}"),
                            SearchTarget::Trigger(
                                TableRef {
                                    database: None,
                                    schema: None,
                                    name: table,
                                },
                                name,
                            ),
                        ),
                        _ => continue,
                    };
                    matches.push(definition_match(profile, label, &sql, needle, target));
                }
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) = config else {
                    continue;
                };
                let Ok(session) = MysqlSession::connect(config.clone()) else {
                    continue;
                };
                for database in databases {
                    if matches.len() >= 1000 {
                        break;
                    }
                    let params = [
                        DbValue::Text(database.clone()),
                        DbValue::Text(pattern.clone()),
                    ];
                    if let Ok(result) = session.query_params(
                        "SELECT TABLE_SCHEMA, TABLE_NAME, VIEW_DEFINITION FROM information_schema.VIEWS \
                         WHERE TABLE_SCHEMA = ? AND LOWER(VIEW_DEFINITION) LIKE ? LIMIT 50",
                        &params,
                        100,
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(name), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 2),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            matches.push(definition_match(
                                profile,
                                format!("{schema}.{name}"),
                                &definition,
                                needle,
                                SearchTarget::View(TableRef {
                                    database: Some(schema),
                                    schema: None,
                                    name,
                                }),
                            ));
                        }
                    }
                    if let Ok(result) = session.query_params(
                        "SELECT ROUTINE_SCHEMA, ROUTINE_NAME, ROUTINE_TYPE, ROUTINE_DEFINITION \
                         FROM information_schema.ROUTINES \
                         WHERE ROUTINE_SCHEMA = ? AND LOWER(ROUTINE_DEFINITION) LIKE ? LIMIT 50",
                        &params,
                        100,
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(name), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 3),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            let kind = if definition_text(&row, 2)
                                .is_some_and(|kind| kind.eq_ignore_ascii_case("FUNCTION"))
                            {
                                RoutineKind::Function
                            } else {
                                RoutineKind::Procedure
                            };
                            matches.push(definition_match(
                                profile,
                                format!("{schema}.{name}"),
                                &definition,
                                needle,
                                SearchTarget::Routine(RoutineRef {
                                    database: Some(schema),
                                    schema: None,
                                    name,
                                    kind,
                                }),
                            ));
                        }
                    }
                    if let Ok(result) = session.query_params(
                        "SELECT TRIGGER_SCHEMA, TRIGGER_NAME, EVENT_OBJECT_TABLE, ACTION_STATEMENT \
                         FROM information_schema.TRIGGERS \
                         WHERE TRIGGER_SCHEMA = ? AND LOWER(ACTION_STATEMENT) LIKE ? LIMIT 50",
                        &params,
                        100,
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(name), Some(table), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 2),
                                definition_text(&row, 3),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            matches.push(definition_match(
                                profile,
                                format!("{schema}.{table}.{name}"),
                                &definition,
                                needle,
                                SearchTarget::Trigger(
                                    TableRef {
                                        database: Some(schema),
                                        schema: None,
                                        name: table,
                                    },
                                    name,
                                ),
                            ));
                        }
                    }
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) = config else {
                    continue;
                };
                let Ok(session) = MssqlSession::connect(config.clone()) else {
                    continue;
                };
                for database in databases {
                    if matches.len() >= 1000 {
                        break;
                    }
                    if session
                        .execute(
                            &format!("USE {}", dbcraft_schema::quote_mssql(database)),
                            1,
                        )
                        .is_err()
                    {
                        continue;
                    }
                    if let Ok(result) = session.execute_params(
                        "SELECT OBJECT_SCHEMA_NAME(o.object_id), o.name, o.type, m.definition \
                         FROM sys.sql_modules m JOIN sys.objects o ON o.object_id = m.object_id \
                         WHERE o.is_ms_shipped = 0 AND o.type IN ('V','P','FN','IF','TF','FS','FT') \
                           AND LOWER(m.definition) LIKE ?",
                        &[DbValue::Text(pattern.clone())],
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(name), Some(kind), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 2),
                                definition_text(&row, 3),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            let label = format!("{database}.{schema}.{name}");
                            let target = match kind.trim().to_ascii_uppercase().as_str() {
                                "V" => SearchTarget::View(TableRef {
                                    database: Some(database.clone()),
                                    schema: Some(schema),
                                    name,
                                }),
                                "P" => SearchTarget::Routine(RoutineRef {
                                    database: Some(database.clone()),
                                    schema: Some(schema),
                                    name,
                                    kind: RoutineKind::Procedure,
                                }),
                                _ => SearchTarget::Routine(RoutineRef {
                                    database: Some(database.clone()),
                                    schema: Some(schema),
                                    name,
                                    kind: RoutineKind::Function,
                                }),
                            };
                            matches.push(definition_match(
                                profile,
                                label,
                                &definition,
                                needle,
                                target,
                            ));
                        }
                    }
                    if let Ok(result) = session.execute_params(
                        "SELECT OBJECT_SCHEMA_NAME(t.parent_id), OBJECT_NAME(t.parent_id), t.name, m.definition \
                         FROM sys.triggers t JOIN sys.sql_modules m ON m.object_id = t.object_id \
                         WHERE t.is_ms_shipped = 0 AND LOWER(m.definition) LIKE ?",
                        &[DbValue::Text(pattern.clone())],
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(table), Some(name), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 2),
                                definition_text(&row, 3),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            matches.push(definition_match(
                                profile,
                                format!("{database}.{schema}.{table}.{name}"),
                                &definition,
                                needle,
                                SearchTarget::Trigger(
                                    TableRef {
                                        database: Some(database.clone()),
                                        schema: Some(schema),
                                        name: table,
                                    },
                                    name,
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }
    matches
}

pub(super) fn definition_contains(text: &str, needle: &str, ignore_case: bool) -> bool {
    if needle.is_empty() {
        return true;
    }
    if ignore_case {
        text.to_lowercase().contains(&needle.to_lowercase())
    } else {
        text.contains(needle)
    }
}

pub(super) fn definition_match(
    profile: &ConnectionProfile,
    label: String,
    definition: &str,
    needle: &str,
    target: SearchTarget,
) -> ObjectMatch {
    ObjectMatch {
        connection_id: profile.id,
        connection_kind: profile.kind,
        connection_name: profile.name.clone(),
        label,
        detail: format!("定义 · {}", definition_snippet(definition, needle)),
        target,
        name_matched: false,
        definition_matched: true,
    }
}

pub(super) fn definition_text(row: &[DbValue], index: usize) -> Option<String> {
    row.get(index).map(DbValue::display).filter(|text| !text.is_empty())
}

/// A one-line excerpt around the first case-insensitive hit.
pub(super) fn definition_snippet(text: &str, needle: &str) -> String {
    if needle.is_empty() {
        return "定义命中".into();
    }
    let hay: Vec<char> = text.chars().collect();
    let lower: Vec<char> = hay.iter().map(|c| c.to_ascii_lowercase()).collect();
    let needle: Vec<char> = needle.chars().map(|c| c.to_ascii_lowercase()).collect();
    let position = lower
        .windows(needle.len())
        .position(|window| window == needle.as_slice());
    let Some(position) = position else {
        return "定义命中".into();
    };
    let start = position.saturating_sub(30);
    let end = (position + needle.len() + 70).min(hay.len());
    let mut snippet: String = hay[start..end].iter().collect();
    snippet = snippet.replace(['\r', '\n', '\t'], " ");
    if start > 0 {
        snippet.insert(0, '…');
    }
    if end < hay.len() {
        snippet.push('…');
    }
    snippet
}

#[cfg(test)]
pub(super) fn push_object_match(
    matches: &mut Vec<ObjectMatch>,
    profile: &ConnectionProfile,
    needle: &str,
    label: String,
    detail: String,
    target: SearchTarget,
) {
    push_object_match_with(matches, profile, needle, true, label, detail, target);
}

pub(super) fn push_object_match_with(
    matches: &mut Vec<ObjectMatch>,
    profile: &ConnectionProfile,
    needle: &str,
    ignore_case: bool,
    label: String,
    detail: String,
    target: SearchTarget,
) {
    let matches_text = |text: &str| {
        if needle.is_empty() {
            return true;
        }
        if ignore_case {
            text.to_lowercase().contains(&needle.to_lowercase())
        } else {
            text.contains(needle)
        }
    };
    if matches_text(&label)
        || matches_text(&detail)
        || matches_text(&profile.name)
        || matches_text(profile.kind.label())
    {
        matches.push(ObjectMatch {
            connection_id: profile.id,
            connection_kind: profile.kind,
            connection_name: profile.name.clone(),
            label,
            detail,
            target,
            name_matched: true,
            definition_matched: false,
        });
    }
}
