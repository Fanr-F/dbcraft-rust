//! Settings window rendering and snippet management helpers.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsCategory {
    General,
    Editor,
    Completion,
    Snippets,
    History,
    Execution,
    Table,
    Shortcuts,
    Data,
    ObjectTree,
    Update,
}

impl SettingsCategory {
    const ALL: [Self; 11] = [
        Self::General,
        Self::Editor,
        Self::Completion,
        Self::Snippets,
        Self::History,
        Self::Execution,
        Self::Table,
        Self::Shortcuts,
        Self::Data,
        Self::ObjectTree,
        Self::Update,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "通用",
            Self::Editor => "编辑器",
            Self::Completion => "补全",
            Self::Snippets => "SQL 片段",
            Self::History => "查询历史",
            Self::Execution => "执行与连接",
            Self::Table => "表数据",
            Self::Shortcuts => "快捷键",
            Self::Data => "数据与备份",
            Self::ObjectTree => "对象树",
            Self::Update => "更新",
        }
    }
}

impl DbCraftApp {
    pub(super) fn show_settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let fresh = self.settings_draft.is_none();
        if fresh {
            self.settings_category = SettingsCategory::General;
            self.shortcut_capture = None;
            self.settings_notice.clear();
            self.settings_error.clear();
            self.snippet_editor = None;
            self.snippet_dialect_filter = None;
            self.snippet_group_filter = "any".into();
            self.snippet_search.clear();
            self.snippet_pending_import = None;
            self.snippet_message.clear();
        }
        let tokens = Tokens::of(ctx);
        let faint = faint_color(self.dark);
        let mut draft = self.settings_draft.take().unwrap_or_else(|| self.settings.clone());
        let mut category = self.settings_category;
        let mut shortcut_capture = self.shortcut_capture;
        let mut notice = self.settings_notice.clone();
        let mut error = self.settings_error.clone();
        let data_dir = self.data_dir.clone();
        let mut snippet_editor = self.snippet_editor.take();
        let mut snippet_dialect_filter = self.snippet_dialect_filter;
        let mut snippet_group_filter = std::mem::take(&mut self.snippet_group_filter);
        let mut snippet_search = std::mem::take(&mut self.snippet_search);
        let mut snippet_pending_import = self.snippet_pending_import.take();
        let mut snippet_message = std::mem::take(&mut self.snippet_message);
        let mut check_update = false;
        let mut open_data_dir = false;
        let mut backup_data = false;
        let mut restore_data = false;
        let mut reset_all_data = false;
        let mut clear_history = false;
        let mut copy_stats = false;
        let mut save = false;
        let mut cancel = false;
        let mut restore_defaults = false;
        let header_line = format!(
            "连接 {} 个 · 历史 {} 条 · 设置 1 项 · 元数据库 {:.1} KB",
            self.connections.list().len(),
            self.history.len(),
            settings_data_bytes(&data_dir) as f64 / 1024.0
        );
        let stats_json = serde_json::json!({
            "exportedAt": dbcraft_storage::iso8601_now(),
            "connections": self.connections.list().len(),
            "history": self.history.len(),
            "settings": 1,
            "databaseBytes": settings_data_bytes(&data_dir),
        })
        .to_string();

        if let Some(index) = shortcut_capture {
            if let Some(result) = capture_shortcut_key(ctx) {
                if let Some(accelerator) = result {
                    let mut values = draft.shortcuts.entries_mut();
                    if let Some((_, _, value)) = values.get_mut(index) {
                        **value = accelerator;
                    }
                }
                shortcut_capture = None;
            }
        }

        egui::Modal::new(egui::Id::unique("settings-modal"))
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.overlay)
                    .stroke(egui::Stroke::new(
                        1.0,
                        mix_color(tokens.border.default, tokens.border.strong, 0.45),
                    ))
                    .corner_radius(14.0)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ctx, |ui| {
                ui.set_width(1080.0);
                if shortcut_capture.is_none()
                    && ctx.input(|input| input.key_pressed(egui::Key::Escape))
                {
                    cancel = true;
                }

                egui::Frame::new()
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
                                    egui::RichText::new("设置")
                                        .strong()
                                        .size(16.0)
                                        .color(tokens.text.strong),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(
                                        "设置保存在本地元数据库中，重启后仍然有效。",
                                    )
                                    .size(11.0)
                                    .color(faint),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Min),
                                |ui| {
                                    if toolbar_icon_button(ui, "关闭", false, |p, rect, color| {
                                        Icon::Close.paint(p, rect, color);
                                    })
                                    .clicked()
                                    {
                                        cancel = true;
                                    }
                                },
                            );
                        });
                    });
                let (header_sep, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(header_sep, 0.0, tokens.border.default);

                let body_height = 540.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let (nav_rect, _) = ui.allocate_exact_size(
                        egui::vec2(180.0, body_height),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(nav_rect, 0.0, tokens.surface.panel);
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
                    for option in SettingsCategory::ALL {
                        if settings_nav_item(
                            &mut nav_ui,
                            option.label(),
                            category == option,
                            &tokens,
                        )
                        .clicked()
                        {
                            category = option;
                            shortcut_capture = None;
                            error.clear();
                        }
                    }

                    let content_rect = egui::Rect::from_min_max(
                        egui::pos2(nav_rect.right(), nav_rect.top()),
                        egui::pos2(ui.max_rect().right(), nav_rect.bottom()),
                    );
                    let content_inner = content_rect.shrink2(egui::vec2(18.0, 16.0));
                    let content_clip = ui.clip_rect().intersect(content_rect);
                    let mut content_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(content_inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    content_ui.set_clip_rect(content_clip);
                    egui::ScrollArea::vertical()
                        .id_salt("settings-content-scroll")
                        .max_height(content_inner.height())
                        .auto_shrink([false, false])
                        .show(&mut content_ui, |ui| {
                            ui.set_width(ui.available_width());
                            match category {
                                SettingsCategory::General => {
                                    settings_field_label(ui, "主题", &tokens);
                                    settings_select(
                                        ui,
                                        "settings-theme",
                                        260.0,
                                        &mut draft.theme,
                                        &[
                                            (ThemeMode::Dark, "深色"),
                                            (ThemeMode::Light, "浅色"),
                                            (ThemeMode::System, "跟随系统"),
                                        ],
                                    );
                                    settings_note(
                                        ui,
                                        "切换界面深色 / 浅色主题，保存后立即生效。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Editor => {
                                    settings_field_label(ui, "编辑器字号", &tokens);
                                    settings_select(
                                        ui,
                                        "settings-editor-font-size",
                                        260.0,
                                        &mut draft.editor_font_size,
                                        &[
                                            (12, "12 px"),
                                            (13, "13 px"),
                                            (14, "14 px"),
                                            (16, "16 px"),
                                        ],
                                    );
                                    settings_field_label(ui, "编辑器字体", &tokens);
                                    let font_labels = [
                                        ("default", "默认（Cascadia Code）"),
                                        ("consolas", "Consolas"),
                                        ("cascadia", "Cascadia Code"),
                                        ("jetbrains", "JetBrains Mono"),
                                    ];
                                    let current_font = font_labels
                                        .iter()
                                        .find(|(value, _)| *value == draft.editor_font_family)
                                        .map(|(_, label)| *label)
                                        .unwrap_or("默认（Cascadia Code）");
                                    egui::ComboBox::from_id_salt("settings-editor-font-family")
                                        .selected_text(current_font)
                                        .width(260.0)
                                        .show_ui(ui, |ui| {
                                            for (value, label) in font_labels {
                                                ui.selectable_value(
                                                    &mut draft.editor_font_family,
                                                    value.to_string(),
                                                    label,
                                                );
                                            }
                                        });
                                    settings_field_label(ui, "Tab 宽度", &tokens);
                                    settings_select(
                                        ui,
                                        "settings-editor-tab-size",
                                        260.0,
                                        &mut draft.editor_tab_size,
                                        &[(2, "2"), (4, "4"), (8, "8")],
                                    );
                                    settings_field_label(
                                        ui,
                                        "格式化关键字大小写",
                                        &tokens,
                                    );
                                    settings_select(
                                        ui,
                                        "settings-sql-keyword-case",
                                        260.0,
                                        &mut draft.sql_keyword_case,
                                        &[
                                            (SqlKeywordCase::Upper, "大写"),
                                            (SqlKeywordCase::Lower, "小写"),
                                            (SqlKeywordCase::Preserve, "保持原样"),
                                        ],
                                    );
                                    settings_note(
                                        ui,
                                        "字号与字体保存后立即应用到编辑器；Tab 宽度用于新打开的编辑器和缩进行为。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Completion => {
                                    ui.checkbox(
                                        &mut draft.completion_enabled,
                                        "启用 SQL 补全",
                                    );
                                    settings_note(
                                        ui,
                                        "SQL 片段也属于补全；关闭后补全弹层与短码直接 Tab 展开都会停用。",
                                        &tokens,
                                    );
                                    let enabled = draft.completion_enabled;
                                    let mut auto_trigger = draft.completion_auto_trigger;
                                    ui.add_enabled(
                                        enabled,
                                        egui::Checkbox::new(
                                            &mut auto_trigger,
                                            "输入时自动弹出补全",
                                        ),
                                    );
                                    if enabled {
                                        draft.completion_auto_trigger = auto_trigger;
                                    }
                                    let mut table_alias =
                                        draft.completion_table_alias;
                                    ui.add_enabled(
                                        enabled,
                                        egui::Checkbox::new(
                                            &mut table_alias,
                                            "FROM/JOIN 表名自动加别名",
                                        ),
                                    );
                                    if enabled {
                                        draft.completion_table_alias = table_alias;
                                    }
                                    settings_field_label(
                                        ui,
                                        "自动补全延迟",
                                        &tokens,
                                    );
                                    let delay_enabled =
                                        draft.completion_enabled && draft.completion_auto_trigger;
                                    let mut delay = draft.completion_delay_ms;
                                    ui.add_enabled_ui(delay_enabled, |ui| {
                                        settings_select(
                                            ui,
                                            "settings-completion-delay",
                                            260.0,
                                            &mut delay,
                                            &[
                                                (0, "立即"),
                                                (100, "100 ms"),
                                                (300, "300 ms"),
                                                (500, "500 ms"),
                                            ],
                                        );
                                    });
                                    if delay_enabled {
                                        draft.completion_delay_ms = delay;
                                    }
                                    settings_note(
                                        ui,
                                        "关闭自动弹出后仍可用快捷键手动触发补全；延迟档位用于自动触发节奏。",
                                        &tokens,
                                    );
                                    settings_field_label(ui, "补全置顶", &tokens);
                                    settings_note(
                                        ui,
                                        "置顶名称在补全候选中始终排在最前（不区分大小写），保存后对新标签生效。",
                                        &tokens,
                                    );
                                    let mut remove_pin = None;
                                    for (index, label) in
                                        draft.pinned_completions.iter_mut().enumerate()
                                    {
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(label)
                                                    .desired_width(240.0)
                                                    .hint_text("例如 users 或 count"),
                                            );
                                            if ui.small_button("删除").clicked() {
                                                remove_pin = Some(index);
                                            }
                                        });
                                    }
                                    if let Some(index) = remove_pin {
                                        draft.pinned_completions.remove(index);
                                    }
                                    if ui.button("添加置顶").clicked() {
                                        draft.pinned_completions.push(String::new());
                                    }
                                }
                                SettingsCategory::Snippets => {
                                    show_settings_snippets(
                                        ui,
                                        &mut draft.custom_snippets,
                                        &tokens,
                                        &mut snippet_editor,
                                        &mut snippet_dialect_filter,
                                        &mut snippet_group_filter,
                                        &mut snippet_search,
                                        &mut snippet_pending_import,
                                        &mut snippet_message,
                                    );
                                }
                                SettingsCategory::History => {
                                    settings_field_label(
                                        ui,
                                        "查询历史保留条数",
                                        &tokens,
                                    );
                                    settings_select(
                                        ui,
                                        "settings-history-retention",
                                        260.0,
                                        &mut draft.history_limit,
                                        &[
                                            (1000, "1000 条"),
                                            (5000, "5000 条"),
                                            (10_000, "10000 条"),
                                            (50_000, "50000 条"),
                                            (0, "不限制"),
                                        ],
                                    );
                                    settings_note(
                                        ui,
                                        "超出保留条数后按最后执行时间淘汰；修改在下次写入历史时生效。选择「不限制」后不会自动淘汰，超过 50,000 条时搜索可能变慢。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.history_enabled,
                                        "记录查询历史",
                                    );
                                    settings_note(
                                        ui,
                                        "关闭后新执行的查询不再写入历史；已有记录保留，可随时在历史面板清理。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.history_dedupe,
                                        "60 秒内相同 SQL 合并为一条",
                                    );
                                    settings_note(
                                        ui,
                                        "开启后同连接同 SQL 在 60 秒内重复执行只保留一条并累计执行次数；关闭后每次都单独记录。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.history_mask,
                                        "历史默认脱敏显示",
                                    );
                                    settings_note(
                                        ui,
                                        "开启后列表与右侧预览把 `password` / `token` 等赋值字面量显示为 `***`；搜索仍匹配原文。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Execution => {
                                    settings_field_label(ui, "查询超时", &tokens);
                                    settings_select(
                                        ui,
                                        "settings-query-timeout",
                                        260.0,
                                        &mut draft.query_timeout_secs,
                                        &[
                                            (0, "不自动取消"),
                                            (10, "10 秒"),
                                            (30, "30 秒"),
                                            (60, "60 秒"),
                                            (120, "120 秒"),
                                        ],
                                    );
                                    settings_note(
                                        ui,
                                        "超时后复用取消逻辑；SQLite 会断开会话，需要点「重连」恢复。",
                                        &tokens,
                                    );
                                    let connect_labels = [
                                        (3_000, "3 秒"),
                                        (5_000, "5 秒"),
                                        (8_000, "8 秒"),
                                        (10_000, "10 秒"),
                                        (30_000, "30 秒"),
                                    ];
                                    let connect_text = connect_labels
                                        .iter()
                                        .find(|(value, _)| *value == draft.connect_timeout_ms)
                                        .map(|(_, label)| *label)
                                        .unwrap_or("8 秒");
                                    settings_field_label(
                                        ui,
                                        "连接/测试超时",
                                        &tokens,
                                    );
                                    egui::ComboBox::from_id_salt("settings-connect-timeout")
                                        .selected_text(connect_text)
                                        .width(260.0)
                                        .show_ui(ui, |ui| {
                                            for (value, label) in connect_labels {
                                                ui.selectable_value(
                                                    &mut draft.connect_timeout_ms,
                                                    value,
                                                    label,
                                                );
                                            }
                                        });
                                    settings_note(
                                        ui,
                                        "建立连接与测试连接时的等待上限，超时返回可读错误；修改在下次连接时生效。",
                                        &tokens,
                                    );
                                    settings_field_label(
                                        ui,
                                        "结果最大行数",
                                        &tokens,
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut draft.max_result_rows)
                                            .range(100..=1_000_000)
                                            .speed(100.0),
                                    );
                                    settings_note(
                                        ui,
                                        "查询结果最多保留的行数；导出时也受该上限约束。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Table => {
                                    ui.checkbox(
                                        &mut draft.grid_auto_commit,
                                        "表数据默认自动提交",
                                    );
                                    settings_note(
                                        ui,
                                        "开启后，已有行的修改在停止编辑 800ms 后自动提交；新增行仍需手动提交或关闭自动提交。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.grid_confirm_commit,
                                        "表数据提交前确认",
                                    );
                                    settings_note(
                                        ui,
                                        "每次提交前弹出确认，自动提交时尤其建议开启；每个标签仍可单独切换。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Shortcuts => {
                                    settings_field_label(ui, "快捷键", &tokens);
                                    for (index, (_action, label, value)) in draft
                                        .shortcuts
                                        .entries_mut()
                                        .into_iter()
                                        .enumerate()
                                    {
                                        let capturing = shortcut_capture == Some(index);
                                        ui.horizontal(|ui| {
                                            ui.add_sized(
                                                [170.0, 24.0],
                                                egui::Label::new(label),
                                            );
                                            let button = egui::Button::new(
                                                egui::RichText::new(if capturing {
                                                    "请按下快捷键…（Esc 取消）"
                                                } else {
                                                    value.as_str()
                                                })
                                                .size(12.0)
                                                .color(if capturing {
                                                    tokens.text.strong
                                                } else {
                                                    tokens.text.default
                                                }),
                                            )
                                            .min_size(egui::vec2(220.0, 24.0))
                                            .fill(if capturing {
                                                mix_color(
                                                    tokens.surface.panel,
                                                    tokens.accent.default,
                                                    0.28,
                                                )
                                            } else {
                                                tokens.surface.raised
                                            });
                                            let response = ui
                                                .add(button)
                                                .on_hover_text("点击后直接按下组合键录入")
                                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                                            if response.clicked() {
                                                shortcut_capture = if capturing {
                                                    None
                                                } else {
                                                    Some(index)
                                                };
                                            }
                                        });
                                    }
                                    settings_note(
                                        ui,
                                        "点击快捷键框后直接按下组合键即可录入（Esc 取消）；保存时会自动规范化并检测重复。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Data => {
                                    settings_field_label(
                                        ui,
                                        "本地数据目录",
                                        &tokens,
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(
                                                data_dir.display().to_string(),
                                            )
                                            .size(11.0)
                                            .color(tokens.text.default),
                                        )
                                        .selectable(true),
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("打开数据目录").clicked() {
                                            open_data_dir = true;
                                        }
                                        if ui.button("备份数据…").clicked() {
                                            backup_data = true;
                                        }
                                        if ui.button("恢复备份…").clicked() {
                                            restore_data = true;
                                        }
                                        if ui
                                            .add(
                                                egui::Button::new("重置应用数据…")
                                                    .fill(mix_color(
                                                        tokens.surface.canvas,
                                                        tokens.status.danger,
                                                        0.16,
                                                    )),
                                            )
                                            .clicked()
                                        {
                                            reset_all_data = true;
                                        }
                                    });
                                    settings_note(
                                        ui,
                                        "连接配置、查询历史、草稿与设置保存在此目录；若程序目录不可写会回退到 %LOCALAPPDATA%\\DBCraft。",
                                        &tokens,
                                    );
                                    settings_field_label(ui, "本地统计", &tokens);
                                    ui.label(
                                        egui::RichText::new(&header_line)
                                            .size(11.0)
                                            .color(faint),
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("复制统计").clicked() {
                                            copy_stats = true;
                                        }
                                        if ui.button("清空查询历史").clicked() {
                                            clear_history = true;
                                        }
                                    });
                                    settings_note(
                                        ui,
                                        "备份会复制当前数据目录中的 JSON 配置到所选目录下的 DBCraft 备份子目录。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::ObjectTree => {
                                    ui.checkbox(
                                        &mut draft.show_system_objects,
                                        "显示系统数据库（MySQL / MSSQL）",
                                    )
                                    .on_hover_text(
                                        "显示 information_schema、mysql、performance_schema、sys 中的对象。",
                                    );
                                    settings_note(
                                        ui,
                                        "保存后会重新加载已连接服务器的元数据；对象搜索中的系统对象开关独立于此设置。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Update => {
                                    settings_field_label(ui, "更新清单地址", &tokens);
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut draft.update_manifest_url,
                                        )
                                        .desired_width(520.0)
                                        .hint_text("https://example.com/dbcraft-update.json"),
                                    );
                                    settings_note(
                                        ui,
                                        "清单 JSON 字段：version、url（更新程序下载地址）、notes、page_url。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.auto_check_updates,
                                        "启动时自动检查更新",
                                    );
                                    if ui.button("检查更新…").clicked() {
                                        check_update = true;
                                    }
                                }
                            }
                            if !notice.is_empty() {
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(&notice)
                                        .size(11.0)
                                        .color(tokens.accent.default),
                                );
                            }
                            if !error.is_empty() {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(&error)
                                        .size(11.0)
                                        .color(tokens.status.danger),
                                );
                            }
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
                            if ui.button("取消").clicked() {
                                cancel = true;
                            }
                            if ui.button("恢复默认").clicked() {
                                restore_defaults = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let can_save = draft != self.settings;
                                    let save_button = egui::Button::new(
                                        egui::RichText::new("保存")
                                            .strong()
                                            .color(tokens.text.on_accent),
                                    )
                                    .fill(tokens.accent.active)
                                    .stroke(egui::Stroke::NONE)
                                    .corner_radius(7);
                                    if ui
                                        .add_enabled(can_save, save_button)
                                        .clicked()
                                    {
                                        save = true;
                                    }
                                },
                            );
                        });
                    });
            });

        if restore_defaults {
            draft = AppSettings::default();
            snippet_editor = None;
            snippet_pending_import = None;
            snippet_message.clear();
            notice = "已恢复默认值，点击「保存」后生效。".into();
            error.clear();
        }
        if save {
            let normalized = normalize_snippets(draft.custom_snippets.clone());
            if normalized.len() != draft.custom_snippets.len() {
                error = "片段配置无效：请检查短码、SQL 与方言作用域是否冲突。".into();
                save = false;
            } else {
                match draft.shortcuts.validated() {
                    Ok(shortcuts) => {
                        draft.shortcuts = shortcuts;
                        draft.custom_snippets = normalized;
                    }
                    Err(message) => {
                        error = message;
                        save = false;
                    }
                }
            }
        }
        if backup_data {
            notice = self.backup_data_files();
        }
        if restore_data {
            notice = self.restore_data_files();
            draft = self.settings.clone();
            snippet_editor = None;
            snippet_pending_import = None;
            snippet_message.clear();
            error.clear();
        }
        if reset_all_data {
            notice = self.reset_all_data();
            draft = self.settings.clone();
            snippet_editor = None;
            snippet_pending_import = None;
            snippet_message.clear();
            error.clear();
        }
        if clear_history {
            let confirmed = rfd::MessageDialog::new()
                .set_title("清空查询历史")
                .set_description("清空全部查询历史？该操作不可撤销。")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes;
            if confirmed {
                self.history.clear();
                self.save_history();
                notice = "查询历史已清空。".into();
            } else {
                notice = "已取消清空历史。".into();
            }
        }
        if copy_stats {
            ctx.copy_text(stats_json);
            notice = "统计已复制到剪贴板。".into();
        }
        if save {
            let previous = self.settings.clone();
            let refresh_metadata =
                draft.show_system_objects != previous.show_system_objects;
            let completion_changed = draft.completion_enabled != previous.completion_enabled
                || draft.completion_auto_trigger != previous.completion_auto_trigger
                || draft.completion_table_alias != previous.completion_table_alias
                || draft.completion_delay_ms != previous.completion_delay_ms;
            let history_mask_changed = draft.history_mask != previous.history_mask;
            let editors_changed = draft.editor_tab_size != previous.editor_tab_size
                || draft.custom_snippets != previous.custom_snippets
                || draft.pinned_completions != previous.pinned_completions;
            self.completion_runtime.update(
                draft.completion_enabled,
                draft.completion_auto_trigger,
                draft.completion_table_alias,
                draft.completion_delay_ms,
            );
            dbcraft_core::set_connect_timeout_ms(draft.connect_timeout_ms as u64);
            self.settings = draft;
            self.save_settings();
            self.apply_theme();
            if editors_changed {
                self.rebuild_all_editors();
            }
            if history_mask_changed {
                self.history_masked = self.settings.history_mask;
            }
            if refresh_metadata {
                self.refresh_all_metadata();
            }
            if completion_changed {
                self.status = "补全设置已更新".into();
            }
            self.settings_draft = None;
            self.shortcut_capture = None;
            self.settings_notice.clear();
            self.settings_error.clear();
            self.snippet_editor = None;
            self.snippet_search.clear();
            self.snippet_pending_import = None;
            self.settings_category = category;
            self.show_settings = false;
        } else if cancel {
            self.settings_draft = None;
            self.shortcut_capture = None;
            self.settings_notice.clear();
            self.settings_error.clear();
            self.snippet_editor = None;
            self.snippet_search.clear();
            self.snippet_pending_import = None;
            self.snippet_message.clear();
            self.show_settings = false;
        } else {
            self.settings_draft = Some(draft);
            self.settings_category = category;
            self.shortcut_capture = shortcut_capture;
            self.settings_notice = notice;
            self.settings_error = error;
            self.snippet_editor = snippet_editor;
            self.snippet_dialect_filter = snippet_dialect_filter;
            self.snippet_group_filter = snippet_group_filter;
            self.snippet_search = snippet_search;
            self.snippet_pending_import = snippet_pending_import;
            self.snippet_message = snippet_message;
        }
        if check_update {
            self.start_update_check(true);
        }
        if open_data_dir {
            let _ = std::process::Command::new("explorer")
                .arg(&data_dir)
                .spawn();
        }
    }
}

pub(super) fn settings_data_bytes(data_dir: &Path) -> u64 {
    [
        "settings.json",
        "history.db",
        "history.json",
        "connections.json",
        "drafts.json",
    ]
    .iter()
    .filter_map(|name| std::fs::metadata(data_dir.join(name)).ok())
    .map(|metadata| metadata.len())
    .sum()
}

pub(super) fn settings_select<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    selected: &mut T,
    options: &[(T, &str)],
) {
    let current = options
        .iter()
        .find(|(value, _)| *value == *selected)
        .map(|(_, label)| *label)
        .unwrap_or("");
    egui::ComboBox::from_id_salt(id)
        .selected_text(current)
        .width(width)
        .show_ui(ui, |ui| {
            for (value, label) in options {
                ui.selectable_value(selected, *value, *label);
            }
        });
}

pub(super) fn snippet_matches_search(snippet: &CustomSnippet, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let haystacks = [
        snippet.prefix.to_lowercase(),
        snippet.name.to_lowercase(),
        snippet.group.to_lowercase(),
        snippet.sql.to_lowercase(),
        snippet.dialect.label().to_lowercase(),
    ];
    query
        .split_whitespace()
        .all(|term| haystacks.iter().any(|haystack| haystack.contains(term)))
}

pub(super) fn snippet_summary(sql: &str) -> String {
    let first_line = sql
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .replace("$CURSOR$", "");
    let trimmed = first_line.trim();
    let mut summary: String = trimmed.chars().take(80).collect();
    if trimmed.chars().count() > 80 {
        summary.push('…');
    }
    summary
}

pub(super) fn validate_snippet_draft(
    draft: &CustomSnippet,
    snippets: &[CustomSnippet],
    editing_id: Option<&str>,
) -> Result<(), String> {
    let prefix = draft.prefix.trim();
    if prefix.is_empty()
        || prefix.chars().count() > 32
        || !prefix
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Err("短码需为 1–32 个字母、数字或下划线。".into());
    }
    if draft.sql.trim().is_empty() {
        return Err("SQL 不能为空。".into());
    }
    if draft.sql.chars().count() > 20_000 {
        return Err("SQL 超过 20,000 字符上限。".into());
    }
    if draft.name.trim().chars().count() > 80 {
        return Err("名称不能超过 80 字符。".into());
    }
    if draft.group.trim().chars().count() > 40 {
        return Err("分类不能超过 40 字符。".into());
    }
    let mut candidate = draft.clone();
    candidate.prefix = prefix.to_string();
    if snippets.iter().any(|snippet| {
        Some(snippet.id.as_str()) != editing_id
            && snippet_scopes_conflict(&candidate, snippet)
    }) {
        return Err("该短码在当前方言作用域下已存在；不同方言可以共用同一短码。".into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show_settings_snippets(
    ui: &mut egui::Ui,
    snippets: &mut Vec<CustomSnippet>,
    tokens: &Tokens,
    editor: &mut Option<SnippetEditState>,
    dialect_filter: &mut Option<SnippetDialect>,
    group_filter: &mut String,
    search: &mut String,
    pending_import: &mut Option<ParsedSnippetFile>,
    message: &mut String,
) {
    if let Some(mut state) = editor.take() {
        let editing = state.editing_id.is_some();
        let mut cancel = false;
        let mut save = false;
        ui.horizontal(|ui| {
            if ui.button("返回列表").clicked() {
                cancel = true;
            }
            ui.add_space(6.0);
            ui.strong(if editing { "编辑片段" } else { "新增片段" });
        });
        ui.add_space(8.0);
        settings_field_label(ui, "短码", tokens);
        ui.add(
            egui::TextEdit::singleline(&mut state.draft.prefix)
                .desired_width(260.0)
                .char_limit(32)
                .hint_text("如 ssf"),
        );
        settings_field_label(ui, "名称", tokens);
        ui.add(
            egui::TextEdit::singleline(&mut state.draft.name)
                .desired_width(360.0)
                .char_limit(80)
                .hint_text("可空，用于补全弹层右侧说明"),
        );
        settings_field_label(ui, "分类", tokens);
        ui.add(
            egui::TextEdit::singleline(&mut state.draft.group)
                .desired_width(260.0)
                .char_limit(40)
                .hint_text("如 查询 / DDL / 自定义"),
        );
        settings_field_label(ui, "方言", tokens);
        let dialect_options = [
            (SnippetDialect::All, "全部方言"),
            (SnippetDialect::MsSql, "MSSQL"),
            (SnippetDialect::MySql, "MySQL 系"),
            (SnippetDialect::Sqlite, "SQLite"),
        ];
        let dialect_text = dialect_options
            .iter()
            .find(|(value, _)| *value == state.draft.dialect)
            .map(|(_, label)| *label)
            .unwrap_or("全部方言");
        egui::ComboBox::from_id_salt("snippet-edit-dialect")
            .selected_text(dialect_text)
            .width(260.0)
            .show_ui(ui, |ui| {
                for (value, label) in dialect_options {
                    ui.selectable_value(&mut state.draft.dialect, value, label);
                }
            });
        ui.add_space(6.0);
        ui.checkbox(&mut state.draft.enabled, "启用（出现在补全中）");
        settings_field_label(ui, "SQL", tokens);
        ui.add(
            egui::TextEdit::multiline(&mut state.draft.sql)
                .desired_rows(8)
                .desired_width(f32::INFINITY)
                .code_editor()
                .hint_text("插入文本；可用 $CURSOR$、$table_name$ 或 ${1:default}"),
        );
        settings_note(
            ui,
            "输入短码后按 Tab 或回车插入。$CURSOR$ 定位最终光标；$name$ 或 ${1:default} 会变成可 Tab 跳转的字段；$SELECTEDTEXT$ 插入当前选区。",
            tokens,
        );
        if !state.error.is_empty() {
            ui.label(
                egui::RichText::new(&state.error)
                    .size(11.0)
                    .color(tokens.status.danger),
            );
        }
        ui.horizontal(|ui| {
            if ui.button("取消").clicked() {
                cancel = true;
            }
            if ui.button("保存片段").clicked() {
                save = true;
            }
        });
        if save {
            match validate_snippet_draft(
                &state.draft,
                snippets,
                state.editing_id.as_deref(),
            ) {
                Ok(()) => {
                    let mut snippet = state.draft.clone();
                    snippet.prefix = snippet.prefix.trim().to_string();
                    snippet.name = snippet.name.trim().to_string();
                    snippet.group = snippet.group.trim().to_string();
                    if let Some(id) = state.editing_id.as_deref() {
                        if let Some(existing) = snippets
                            .iter_mut()
                            .find(|candidate| candidate.id == id)
                        {
                            snippet.id = existing.id.clone();
                            *existing = snippet;
                        }
                    } else {
                        if snippet.id.trim().is_empty() {
                            snippet.id = format!(
                                "snippet-{}-{}",
                                now_millis(),
                                snippet.prefix.to_ascii_lowercase()
                            );
                        }
                        snippets.push(snippet);
                    }
                    *message = "已保存片段（点击设置底部「保存」后生效）。".into();
                    cancel = true;
                }
                Err(error) => state.error = error,
            }
        }
        if !cancel {
            *editor = Some(state);
        }
        return;
    }

    let mut new_clicked = false;
    let mut restore_clicked = false;
    let mut import_clicked = false;
    let mut export_clicked = false;
    ui.horizontal_wrapped(|ui| {
        new_clicked = ui.button("新增片段").clicked();
        restore_clicked = ui.button("恢复默认片段").clicked();
        import_clicked = ui.button("导入 JSON…").clicked();
        export_clicked = ui.button("导出 JSON…").clicked();
    });
    if restore_clicked {
        *snippets = default_snippets();
        *message = "已恢复默认片段（点击设置底部「保存」后生效）。".into();
    }
    if import_clicked
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .set_title("导入 SQL 片段")
            .pick_file()
    {
        match std::fs::read(&path)
            .map_err(|error| format!("读取片段文件失败：{error}"))
            .and_then(|bytes| parse_snippet_file(&bytes))
        {
            Ok(parsed) => {
                if parsed.snippets.is_empty() {
                    *message = if parsed.skipped > 0 {
                        format!(
                            "文件中的 {} 条片段均无效（短码/SQL/方言不合法）。",
                            parsed.skipped
                        )
                    } else {
                        "文件中没有片段。".into()
                    };
                } else {
                    *pending_import = Some(parsed);
                    message.clear();
                }
            }
            Err(error) => *message = error,
        }
    }
    if export_clicked
        && let Some(path) = rfd::FileDialog::new()
            .set_file_name("dbcraft-snippets.json")
            .add_filter("JSON", &["json"])
            .set_title("导出 SQL 片段")
            .save_file()
    {
        let json = serialize_snippets(snippets)
            .unwrap_or_else(|_| "{\"version\":1,\"snippets\":[]}".into());
        match std::fs::write(&path, json) {
            Ok(()) => *message = format!("已导出 {} 条片段到 {}", snippets.len(), path.display()),
            Err(error) => *message = format!("导出失败：{error}"),
        }
    }

    let mut groups: Vec<String> = Vec::new();
    for snippet in snippets.iter() {
        if !snippet.group.is_empty() && !groups.contains(&snippet.group) {
            groups.push(snippet.group.clone());
        }
    }
    groups.sort_by_key(|group| group.to_lowercase());
    ui.horizontal_wrapped(|ui| {
        let dialect_text = match *dialect_filter {
            None => "全部作用域",
            Some(SnippetDialect::All) => "全部方言",
            Some(SnippetDialect::MsSql) => "MSSQL",
            Some(SnippetDialect::MySql) => "MySQL 系",
            Some(SnippetDialect::Sqlite) => "SQLite",
        };
        egui::ComboBox::from_id_salt("snippet-filter-dialect")
            .selected_text(dialect_text)
            .width(120.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(dialect_filter, None, "全部作用域");
                for dialect in SnippetDialect::ALL {
                    ui.selectable_value(dialect_filter, Some(dialect), dialect.label());
                }
            });
        let group_text = match group_filter.as_str() {
            "any" => "全部分类".to_string(),
            "__ungrouped__" => "未分类".to_string(),
            group => group.to_string(),
        };
        egui::ComboBox::from_id_salt("snippet-filter-group")
            .selected_text(group_text)
            .width(140.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(group_filter, "any".to_string(), "全部分类");
                ui.selectable_value(group_filter, "__ungrouped__".to_string(), "未分类");
                for group in &groups {
                    ui.selectable_value(group_filter, group.clone(), group);
                }
            });
        ui.add(
            egui::TextEdit::singleline(search)
                .desired_width(240.0)
                .hint_text("搜索短码 / 名称 / 分类 / SQL…"),
        );
        if !search.is_empty() && ui.small_button("清空").clicked() {
            search.clear();
        }
    });
    settings_note(
        ui,
        "片段会出现在补全列表中；输入短码后按 Tab 或回车插入。默认片段来自内置转换集，可编辑、禁用或删除。另有少量编辑器内置短码（如 join / leftjoin / cte）不在此列表中。",
        tokens,
    );

    if let Some(parsed) = pending_import.take() {
        let count = parsed.snippets.len();
        let skipped = parsed.skipped;
        ui.label(
            egui::RichText::new(format!(
                "将导入 {count} 条，跳过 {skipped} 条无效条目；导入后仍需点设置底部「保存」。"
            ))
            .size(11.0)
            .color(tokens.text.default),
        );
        let mut merge = false;
        let mut overwrite = false;
        let mut cancel_import = false;
        ui.horizontal(|ui| {
            merge = ui.button("合并").clicked();
            overwrite = ui.button("覆盖").clicked();
            cancel_import = ui.button("取消").clicked();
        });
        if merge {
            let (merged, added, conflicts) =
                merge_snippets(snippets, &parsed.snippets);
            *snippets = merged;
            *message = format!(
                "已合并 {added} 条，跳过 {} 条（冲突/无效/达到上限）。",
                conflicts + skipped
            );
        } else if overwrite {
            *snippets = overwrite_with_imported(&parsed.snippets);
            *message = format!(
                "已覆盖为 {} 条，跳过 {} 条无效条目。",
                snippets.len(),
                skipped
            );
        } else if !cancel_import {
            *pending_import = Some(parsed);
        } else {
            *message = "已取消导入。".into();
        }
    }
    if !message.is_empty() {
        ui.label(
            egui::RichText::new(message.as_str())
                .size(11.0)
                .color(tokens.accent.default),
        );
    }

    let search_query = search.trim().to_lowercase();
    let mut visible: Vec<usize> = snippets
        .iter()
        .enumerate()
        .filter(|(_, snippet)| {
            let dialect_ok = dialect_filter
                .map(|dialect| snippet.dialect == dialect)
                .unwrap_or(true);
            let group_ok = match group_filter.as_str() {
                "any" => true,
                "__ungrouped__" => snippet.group.is_empty(),
                group => snippet.group == group,
            };
            dialect_ok && group_ok && snippet_matches_search(snippet, &search_query)
        })
        .map(|(index, _)| index)
        .collect();
    visible.sort_by_key(|&index| {
        let snippet = &snippets[index];
        (
            if snippet.group.is_empty() {
                (1u8, String::new())
            } else {
                (0u8, snippet.group.to_lowercase())
            },
            index,
        )
    });

    if visible.is_empty() {
        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("没有匹配的片段")
                .size(12.0)
                .color(tokens.text.muted),
        );
        return;
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let muted = |text: &'static str| {
            egui::RichText::new(text)
                .size(10.5)
                .color(tokens.text.muted)
        };
        ui.add_sized([32.0, 18.0], egui::Label::new(muted("启用")));
        ui.add_sized([96.0, 18.0], egui::Label::new(muted("短码")));
        ui.add_sized([140.0, 18.0], egui::Label::new(muted("名称")));
        ui.add_sized([78.0, 18.0], egui::Label::new(muted("方言")));
        ui.label(muted("SQL"));
    });

    let mut current_group: Option<String> = None;
    let mut edit_index: Option<usize> = None;
    let mut delete_index: Option<usize> = None;
    for index in visible {
        let snippet = &snippets[index];
        let group = snippet.group.clone();
        if current_group.as_deref() != Some(group.as_str()) {
            current_group = Some(group.clone());
            let count = snippets
                .iter()
                .filter(|candidate| {
                    candidate.group == group
                        && snippet_matches_search(candidate, &search_query)
                        && dialect_filter
                            .map(|dialect| candidate.dialect == dialect)
                            .unwrap_or(true)
                })
                .count();
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!(
                    "{}  ({count})",
                    if group.is_empty() { "未分类" } else { &group }
                ))
                .strong()
                .size(11.0)
                .color(tokens.text.muted),
            );
        }
        let prefix = snippet.prefix.clone();
        let name = if snippet.name.is_empty() {
            "—".to_string()
        } else {
            snippet.name.clone()
        };
        let dialect_label = snippet.dialect.label();
        let summary = snippet_summary(&snippet.sql);
        let full_sql = snippet.sql.clone();
        let mut enabled = snippet.enabled;
        let row_color = if enabled {
            tokens.text.default
        } else {
            tokens.text.muted
        };
        ui.horizontal(|ui| {
            if ui.checkbox(&mut enabled, "").changed() {
                snippets[index].enabled = enabled;
            }
            ui.add_sized(
                [96.0, 20.0],
                egui::Label::new(
                    egui::RichText::new(&prefix)
                        .monospace()
                        .size(12.0)
                        .color(row_color),
                ),
            );
            ui.add_sized(
                [140.0, 20.0],
                egui::Label::new(egui::RichText::new(&name).size(12.0).color(row_color)),
            );
            ui.add_sized(
                [78.0, 20.0],
                egui::Label::new(
                    egui::RichText::new(dialect_label)
                        .size(11.0)
                        .color(tokens.text.muted),
                ),
            );
            let summary_width = (ui.available_width() - 96.0).max(120.0);
            ui.add_sized(
                [summary_width, 20.0],
                egui::Label::new(
                    egui::RichText::new(summary)
                        .size(11.0)
                        .color(tokens.text.muted),
                )
                .truncate(),
            )
            .on_hover_text(full_sql);
            if ui.small_button("编辑").clicked() {
                edit_index = Some(index);
            }
            if ui.small_button("删除").clicked() {
                delete_index = Some(index);
            }
        });
    }
    if let Some(index) = edit_index
        && let Some(snippet) = snippets.get(index)
    {
        *editor = Some(SnippetEditState {
            editing_id: Some(snippet.id.clone()),
            draft: snippet.clone(),
            error: String::new(),
        });
    } else if let Some(index) = delete_index
        && index < snippets.len()
    {
        let removed = snippets.remove(index);
        *message = format!("已删除片段「{}」（点击设置底部「保存」后生效）。", removed.prefix);
    }
}

pub(super) fn settings_nav_item(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    tokens: &Tokens,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 6.0, tokens.surface.raised);
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())),
            0.0,
            tokens.accent.default,
        );
    } else if hovered {
        painter.rect_filled(rect, 6.0, tokens.surface.raised);
    }
    painter.text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        if selected {
            tokens.accent.default
        } else if hovered {
            tokens.text.default
        } else {
            tokens.text.muted
        },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn settings_field_label(ui: &mut egui::Ui, label: &str, tokens: &Tokens) {
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(label)
            .size(11.0)
            .color(tokens.text.muted),
    );
    ui.add_space(4.0);
}

pub(super) fn settings_note(ui: &mut egui::Ui, text: &str, tokens: &Tokens) {
    ui.add_space(5.0);
    ui.label(
        egui::RichText::new(text)
            .size(11.0)
            .color(faint_color(ui.visuals().dark_mode)),
    );
    ui.add_space(8.0);
    let _ = tokens;
}
