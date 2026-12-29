//! Shared UI widgets, preview states, table helpers and tab formatting.

use super::*;

pub(super) fn supports_table_page(kind: ConnectionKind) -> bool {
    matches!(
        kind,
        ConnectionKind::Sqlite | ConnectionKind::Mysql | ConnectionKind::Mssql
    )
}

pub(super) fn supports_inline_edit(kind: ConnectionKind) -> bool {
    matches!(
        kind,
        ConnectionKind::Sqlite | ConnectionKind::Mysql | ConnectionKind::Mssql
    )
}

#[cfg(test)]
pub(super) fn supports_ddl(kind: ConnectionKind) -> bool {
    matches!(
        kind,
        ConnectionKind::Sqlite | ConnectionKind::Mysql | ConnectionKind::Mssql
    )
}

pub(super) fn quote_identifier_for(kind: ConnectionKind, identifier: &str) -> String {
    match kind {
        ConnectionKind::Sqlite => quote_identifier(identifier),
        ConnectionKind::Mysql => format!("`{}`", identifier.replace('`', "``")),
        ConnectionKind::Mssql => format!("[{}]", identifier.replace(']', "]]")),
    }
}

pub(super) fn quote_qualified_table(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
) -> String {
    let table = quote_identifier_for(kind, table);
    match kind {
        ConnectionKind::Mssql => {
            let database = database.filter(|part| !part.is_empty());
            let schema = schema.filter(|part| !part.is_empty());
            match (database, schema) {
                (Some(database), Some(schema)) => format!(
                    "{}.{}.{table}",
                    quote_identifier_for(kind, database),
                    quote_identifier_for(kind, schema)
                ),
                (Some(database), None) => {
                    format!("{}.{table}", quote_identifier_for(kind, database))
                }
                (None, Some(schema)) => {
                    format!("{}.{table}", quote_identifier_for(kind, schema))
                }
                (None, None) => table,
            }
        }
        _ => match database.filter(|database| !database.is_empty()) {
            Some(database) => format!("{}.{table}", quote_identifier_for(kind, database)),
            None => table,
        },
    }
}

pub(super) fn quote_table_ref(kind: ConnectionKind, table: &TableRef) -> String {
    quote_qualified_table(
        kind,
        table.database.as_deref(),
        table.schema.as_deref(),
        &table.name,
    )
}

pub(super) fn select_preview_sql(kind: ConnectionKind, table: &TableRef) -> String {
    let identifier = quote_table_ref(kind, table);
    match kind {
        ConnectionKind::Mssql => format!("SELECT TOP 100 *\nFROM {identifier};\n"),
        _ => format!("SELECT *\nFROM {identifier}\nLIMIT 100;\n"),
    }
}

pub(super) fn is_sql_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("sql" | "txt")
    )
}

pub(super) fn file_label(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("SQL")
        .to_string()
}

/// Extracts the database name from a standalone `USE` statement.
pub(super) fn parse_use_database(sql: &str) -> Option<String> {
    let trimmed = sql.trim().trim_end_matches(';').trim();
    let keyword = trimmed.get(..3)?;
    if !keyword.eq_ignore_ascii_case("use") {
        return None;
    }
    let rest = trimmed.get(3..)?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim().trim_end_matches(';').trim();
    if rest.is_empty() {
        return None;
    }
    let name = if rest.len() >= 2
        && ((rest.starts_with('[') && rest.ends_with(']'))
            || (rest.starts_with('`') && rest.ends_with('`'))
            || (rest.starts_with('"') && rest.ends_with('"')))
    {
        &rest[1..rest.len() - 1]
    } else {
        rest
    };
    let name = name
        .replace("]]", "]")
        .replace("``", "`")
        .replace("\"\"", "\"");
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

pub(super) fn parse_line_col(value: &str) -> Option<(usize, usize)> {
    let (line, col) = value.split_once(':')?;
    Some((line.trim().parse().ok()?, col.trim().parse().ok()?))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SearchButtonStyle {
    Primary,
    MiniPrimary,
    Mini,
}

pub(super) fn faint_color(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(100, 116, 139)
    } else {
        egui::Color32::from_rgb(91, 103, 123)
    }
}

pub(super) fn mix_color(base: egui::Color32, overlay: egui::Color32, amount: f32) -> egui::Color32 {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount.clamp(0.0, 1.0)).round() as u8;
    egui::Color32::from_rgb(
        mix(base.r(), overlay.r()),
        mix(base.g(), overlay.g()),
        mix(base.b(), overlay.b()),
    )
}

pub(super) fn paint_object_kind_icon(
    painter: &egui::Painter,
    kind: ObjectSearchKind,
    rect: egui::Rect,
    color: egui::Color32,
) {
    match kind {
        ObjectSearchKind::View => Icon::Visible.paint(painter, rect, color),
        ObjectSearchKind::Table => {
            let stroke = egui::Stroke::new((rect.width() / 11.0).max(1.25), color);
            let inner = rect.shrink(rect.width() * 0.06);
            painter.rect_stroke(
                inner,
                1.5,
                stroke,
                egui::StrokeKind::Inside,
            );
            let top = inner.top() + inner.height() * 0.34;
            painter.line_segment(
                [egui::pos2(inner.left(), top), egui::pos2(inner.right(), top)],
                stroke,
            );
            let middle = inner.left() + inner.width() * 0.4;
            painter.line_segment(
                [egui::pos2(middle, top), egui::pos2(middle, inner.bottom())],
                stroke,
            );
        }
        ObjectSearchKind::Procedure
        | ObjectSearchKind::Function
        | ObjectSearchKind::Trigger => {
            Icon::File.paint(painter, rect, color);
        }
    }
}

pub(super) fn paint_elided(
    painter: &egui::Painter,
    pos: egui::Pos2,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> f32 {
    let full = painter.layout_no_wrap(text.to_string(), font.clone(), color);
    if full.size().x <= max_width {
        let width = full.size().x;
        painter.galley(pos, full, color);
        return width;
    }
    let mut chars: Vec<char> = text.chars().collect();
    loop {
        let candidate: String = chars.iter().collect::<String>() + "…";
        let galley = painter.layout_no_wrap(candidate, font.clone(), color);
        let width = galley.size().x;
        if width <= max_width || chars.is_empty() {
            painter.galley(pos, galley, color);
            return width.min(max_width);
        }
        chars.pop();
    }
}

pub(super) fn paint_badge(
    painter: &egui::Painter,
    x: f32,
    center_y: f32,
    text: &str,
    color: egui::Color32,
    border: egui::Color32,
    font: &egui::FontId,
) -> f32 {
    let galley = painter.layout_no_wrap(text.to_string(), font.clone(), color);
    let width = galley.size().x + 10.0;
    let height = 15.0;
    let rect = egui::Rect::from_min_size(
        egui::pos2(x, center_y - height / 2.0),
        egui::vec2(width, height),
    );
    painter.rect_stroke(
        rect,
        7.5,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(x + 5.0, center_y - galley.size().y / 2.0),
        galley,
        color,
    );
    width + 4.0
}

pub(super) fn status_sep(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(1.0, 11.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, color);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PaneButtonKind {
    Default,
    Primary,
    Run,
    Danger,
    Tab,
}

/// Draws a reference-style `.btn` (30px tall, 7px radius) for the query
/// toolbars so they match the Electron app's editor and table toolbars.
pub(super) fn pane_button(
    ui: &mut egui::Ui,
    label: &str,
    kind: PaneButtonKind,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let text_color = tokens.text.default;
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), text_color);
    let width = (galley.size().x + 20.0).max(28.0);
    let height = if kind == PaneButtonKind::Tab { 26.0 } else { 30.0 };
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), sense);
    let hovered = enabled && (response.hovered() || response.has_focus());
    let (fill, stroke_color, label_color) = match kind {
        PaneButtonKind::Default => (
            if hovered {
                mix_color(tokens.surface.panel, tokens.border.default, 0.55)
            } else {
                tokens.border.default
            },
            if hovered {
                tokens.accent.default
            } else {
                tokens.border.strong
            },
            if hovered {
                tokens.text.strong
            } else {
                tokens.text.default
            },
        ),
        PaneButtonKind::Primary => (
            if hovered {
                mix_color(tokens.accent.active, tokens.accent.hover, 0.18)
            } else {
                tokens.accent.active
            },
            tokens.accent.active,
            tokens.text.on_accent,
        ),
        PaneButtonKind::Run => (
            if hovered {
                egui::Color32::from_rgb(15, 118, 110)
            } else {
                egui::Color32::from_rgb(13, 148, 136)
            },
            if hovered {
                egui::Color32::from_rgb(45, 212, 191)
            } else {
                egui::Color32::from_rgb(15, 118, 110)
            },
            egui::Color32::from_rgb(240, 253, 250),
        ),
        PaneButtonKind::Danger => (
            mix_color(tokens.surface.canvas, tokens.status.danger, 0.16),
            mix_color(tokens.surface.canvas, tokens.status.danger, 0.45),
            mix_color(tokens.status.danger, tokens.text.strong, 0.25),
        ),
        PaneButtonKind::Tab => (
            if hovered && !enabled {
                tokens.border.default
            } else if hovered {
                tokens.border.default
            } else {
                egui::Color32::TRANSPARENT
            },
            if hovered {
                tokens.border.strong
            } else {
                tokens.border.default
            },
            tokens.text.default,
        ),
    };
    let (fill, stroke_color, label_color) = if enabled {
        (fill, stroke_color, label_color)
    } else {
        (
            mix_color(fill, tokens.surface.canvas, 0.55),
            mix_color(stroke_color, tokens.surface.canvas, 0.55),
            mix_color(label_color, tokens.surface.canvas, 0.55),
        )
    };
    if kind == PaneButtonKind::Tab {
        let painter = ui.painter();
        if enabled && hovered {
            painter.rect_filled(rect, 5.0, tokens.surface.raised);
        }
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, label_color);
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
        });
        return response;
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, fill);
    painter.rect_stroke(
        rect,
        7.0,
        egui::Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, label_color);
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response
}

/// The reference editor toolbar's single 执行 / 取消 button with play/stop icon.
pub(super) fn pane_run_button(
    ui: &mut egui::Ui,
    running: bool,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let label = if running { "取消" } else { "执行" };
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), tokens.text.default);
    let width = (galley.size().x + 13.0 + 6.0 + 22.0).max(62.0);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 30.0),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let (fill, stroke_color, label_color, icon_color) = if running {
        (
            mix_color(tokens.surface.canvas, tokens.status.danger, if hovered { 0.26 } else { 0.16 }),
            mix_color(
                tokens.surface.canvas,
                tokens.status.danger,
                if hovered { 0.6 } else { 0.45 },
            ),
            mix_color(tokens.status.danger, tokens.text.strong, 0.25),
            mix_color(tokens.status.danger, tokens.text.strong, 0.25),
        )
    } else if hovered {
        (
            tokens.accent.active,
            tokens.accent.active,
            tokens.text.on_accent,
            tokens.text.on_accent,
        )
    } else {
        (
            tokens.accent.default,
            tokens.accent.default,
            tokens.text.on_accent,
            tokens.text.on_accent,
        )
    };
    let (fill, stroke_color, label_color, icon_color) = if enabled {
        (fill, stroke_color, label_color, icon_color)
    } else {
        (
            mix_color(fill, tokens.surface.canvas, 0.55),
            mix_color(stroke_color, tokens.surface.canvas, 0.55),
            mix_color(label_color, tokens.surface.canvas, 0.55),
            mix_color(icon_color, tokens.surface.canvas, 0.55),
        )
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, fill);
    painter.rect_stroke(
        rect,
        7.0,
        egui::Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    let content_width = 13.0 + 6.0 + galley.size().x;
    let mut x = rect.center().x - content_width / 2.0;
    let icon_center = egui::pos2(x + 6.5, rect.center().y);
    if running {
        painter.rect_filled(
            egui::Rect::from_center_size(icon_center, egui::vec2(9.5, 9.5)),
            1.5,
            icon_color,
        );
    } else {
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(icon_center.x - 5.0, icon_center.y - 6.5),
                egui::pos2(icon_center.x - 5.0, icon_center.y + 6.5),
                egui::pos2(icon_center.x + 7.0, icon_center.y),
            ],
            icon_color,
            egui::Stroke::NONE,
        ));
    }
    x += 13.0 + 6.0;
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        label_color,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// 执行计划 button including the 估计 / 实际 mode chip.
pub(super) fn pane_plan_button(
    ui: &mut egui::Ui,
    actual: bool,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let chip_font = egui::FontId::new(9.0, egui::FontFamily::Proportional);
    let chip_label = if actual { "实际" } else { "估计" };
    let galley = ui
        .painter()
        .layout_no_wrap("执行计划".to_string(), font.clone(), tokens.text.default);
    let chip_galley = ui
        .painter()
        .layout_no_wrap(chip_label.to_string(), chip_font.clone(), tokens.text.default);
    let chip_width = chip_galley.size().x + 10.0;
    let width = 10.0 + 13.0 + 6.0 + galley.size().x + 5.0 + chip_width + 10.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 30.0),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let base = if enabled {
        (
            mix_color(
                tokens.surface.canvas,
                tokens.accent.default,
                if hovered { 0.16 } else { 0.09 },
            ),
            if hovered {
                tokens.accent.default
            } else {
                mix_color(tokens.surface.canvas, tokens.accent.default, 0.32)
            },
            tokens.accent.default,
        )
    } else {
        (
            mix_color(
                mix_color(tokens.surface.canvas, tokens.accent.default, 0.09),
                tokens.surface.canvas,
                0.55,
            ),
            mix_color(
                mix_color(tokens.surface.canvas, tokens.accent.default, 0.32),
                tokens.surface.canvas,
                0.55,
            ),
            mix_color(tokens.accent.default, tokens.surface.canvas, 0.55),
        )
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, base.0);
    painter.rect_stroke(
        rect,
        7.0,
        egui::Stroke::new(1.0, base.1),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.left() + 10.0;
    // Small plan glyph: three connected nodes.
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(x, rect.center().y - 6.5),
        egui::vec2(13.0, 13.0),
    );
    let c = icon_rect.center();
    painter.line_segment(
        [egui::pos2(c.x, c.y - 4.0), egui::pos2(c.x, c.y)],
        egui::Stroke::new(1.2, base.2),
    );
    painter.line_segment(
        [egui::pos2(c.x, c.y), egui::pos2(c.x - 4.0, c.y + 4.0)],
        egui::Stroke::new(1.2, base.2),
    );
    painter.line_segment(
        [egui::pos2(c.x, c.y), egui::pos2(c.x + 4.0, c.y + 4.0)],
        egui::Stroke::new(1.2, base.2),
    );
    for point in [
        egui::pos2(c.x, c.y - 4.5),
        egui::pos2(c.x - 4.5, c.y + 4.5),
        egui::pos2(c.x + 4.5, c.y + 4.5),
    ] {
        painter.circle_filled(point, 1.8, base.2);
    }
    x += 13.36 + 6.0;
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "执行计划",
        font,
        base.2,
    );
    x += galley.size().x + 5.44;
    let chip_rect = egui::Rect::from_center_size(
        egui::pos2(x + chip_width / 2.0, rect.center().y),
        egui::vec2(chip_width, 16.5),
    );
    let chip_fill = if actual {
        mix_color(tokens.surface.canvas, tokens.status.warning, 0.18)
    } else {
        mix_color(tokens.surface.canvas, tokens.accent.default, 0.16)
    };
    let chip_text = if actual {
        tokens.status.warning
    } else {
        tokens.accent.default
    };
    let chip_fill = if enabled {
        chip_fill
    } else {
        mix_color(chip_fill, tokens.surface.canvas, 0.55)
    };
    let chip_text = if enabled {
        chip_text
    } else {
        mix_color(chip_text, tokens.surface.canvas, 0.55)
    };
    painter.rect_filled(chip_rect, 8.0, chip_fill);
    painter.galley(
        egui::pos2(
            chip_rect.center().x - chip_galley.size().x / 2.0,
            chip_rect.center().y - chip_galley.size().y / 2.0,
        ),
        chip_galley,
        chip_text,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Result view tab (结果 / 执行计划) from the reference explain.css.
pub(super) fn result_view_tab(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), tokens.text.default);
    let width = galley.size().x + 20.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 5.0, tokens.surface.raised);
        painter.rect_stroke(
            rect,
            5.0,
            egui::Stroke::new(1.0, tokens.border.default),
            egui::StrokeKind::Inside,
        );
    }
    let color = if active || hovered {
        tokens.text.default
    } else {
        tokens.text.muted
    };
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn compact_badge(ui: &mut egui::Ui, text: &str, color: egui::Color32, tokens: &Tokens) {
    let font = egui::FontId::new(10.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, color);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + 14.0, 18.0),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(
        rect,
        9.0,
        egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 30),
    );
    ui.painter().galley(
        egui::pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    let _ = tokens;
}

pub(super) fn pane_chip(ui: &mut egui::Ui, label: &str, tokens: &Tokens) -> egui::Response {
    let font = egui::FontId::new(10.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, tokens.accent.default);
    let width = galley.size().x + 16.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        999.0,
        mix_color(tokens.surface.canvas, tokens.accent.default, 0.10),
    );
    painter.rect_stroke(
        rect,
        999.0,
        egui::Stroke::new(
            1.0,
            mix_color(tokens.border.default, tokens.accent.default, 0.20),
        ),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
        galley,
        tokens.accent.default,
    );
    response
}

pub(super) fn search_chip(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font = egui::FontId::new(11.0, egui::FontFamily::Proportional);
    let width = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), tokens.text.default)
        .size()
        .x
        + 18.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 24.0),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let border = if !enabled {
        tokens.border.default
    } else if active || hovered {
        tokens.accent.default
    } else {
        tokens.border.strong
    };
    let fill = if active && enabled {
        egui::Color32::from_rgba_unmultiplied(
            tokens.accent.default.r(),
            tokens.accent.default.g(),
            tokens.accent.default.b(),
            46,
        )
    } else {
        egui::Color32::TRANSPARENT
    };
    let text_color = if !enabled {
        tokens.text.muted
    } else if active || hovered {
        tokens.text.default
    } else {
        tokens.text.muted
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 12.0, fill);
    painter.rect_stroke(
        rect,
        12.0,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        text_color,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub(super) fn search_button(
    ui: &mut egui::Ui,
    label: &str,
    style: SearchButtonStyle,
    icon: Option<Icon>,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font_size = if style == SearchButtonStyle::Primary {
        12.0
    } else {
        11.0
    };
    let height = if style == SearchButtonStyle::Primary {
        28.0
    } else {
        22.0
    };
    let padding = if style == SearchButtonStyle::Primary {
        10.0
    } else {
        6.0
    };
    let icon_side = if style == SearchButtonStyle::Primary {
        13.0
    } else {
        12.0
    };
    let font = egui::FontId::new(font_size, egui::FontFamily::Proportional);
    let text_color = if !enabled {
        tokens.text.muted
    } else if matches!(
        style,
        SearchButtonStyle::Primary | SearchButtonStyle::MiniPrimary
    ) {
        tokens.text.on_accent
    } else {
        tokens.text.default
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), text_color);
    let content_width = galley.size().x + icon.map_or(0.0, |_| icon_side + 5.0);
    let width = (content_width + padding * 2.0).max(height);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, height),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let (fill, stroke, stroke_color) = match style {
        SearchButtonStyle::Primary | SearchButtonStyle::MiniPrimary => {
            if !enabled {
                (tokens.border.default, false, egui::Color32::TRANSPARENT)
            } else if hovered {
                (
                    mix_color(tokens.accent.active, tokens.accent.hover, 0.18),
                    false,
                    egui::Color32::TRANSPARENT,
                )
            } else {
                (tokens.accent.active, false, egui::Color32::TRANSPARENT)
            }
        }
        SearchButtonStyle::Mini => {
            if !enabled {
                (tokens.surface.panel, true, tokens.border.default)
            } else if hovered {
                (tokens.surface.hover, true, tokens.accent.default)
            } else {
                (tokens.border.default, true, tokens.border.strong)
            }
        }
    };
    let text_color = if hovered && style == SearchButtonStyle::Mini {
        tokens.text.strong
    } else {
        text_color
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, fill);
    if stroke {
        painter.rect_stroke(
            rect,
            6.0,
            egui::Stroke::new(1.0, stroke_color),
            egui::StrokeKind::Inside,
        );
    }
    let mut x = rect.center().x - content_width / 2.0;
    if let Some(icon) = icon {
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(x, rect.center().y - icon_side / 2.0),
            egui::vec2(icon_side, icon_side),
        );
        icon.paint(painter, icon_rect, text_color);
        x += icon_side + 5.0;
    }
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        text_color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
    });
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub(super) fn search_empty_state(ui: &mut egui::Ui, title: &str, hint: &str, tokens: &Tokens) {
    ui.add_space(42.0);
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(title).size(12.0).color(tokens.text.default));
        ui.add_space(5.0);
        ui.label(egui::RichText::new(hint).size(11.0).color(tokens.text.muted));
    });
}

pub(super) fn preview_empty_state(
    ui: &mut egui::Ui,
    area: egui::Rect,
    title: &str,
    hint: &str,
    tokens: &Tokens,
) {
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    child.set_clip_rect(clip);
    child.add_space((area.height() * 0.28).max(24.0));
    let (icon_rect, _) = child.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
    Icon::File.paint(child.painter(), icon_rect, tokens.text.muted);
    child.add_space(6.0);
    child.label(egui::RichText::new(title).color(tokens.text.default));
    child.add_space(4.0);
    child.label(egui::RichText::new(hint).size(11.0).color(tokens.text.muted));
}

pub(super) fn preview_loading_state(ui: &mut egui::Ui, area: egui::Rect, tokens: &Tokens) {
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    child.set_clip_rect(clip);
    child.add_space((area.height() * 0.30).max(24.0));
    child.spinner();
    child.add_space(6.0);
    child.label(egui::RichText::new("正在读取定义…").size(11.0).color(tokens.text.muted));
}

pub(super) fn preview_code_state(
    ui: &mut egui::Ui,
    area: egui::Rect,
    sql: &str,
    dialect: Dialect,
    tokens: &Tokens,
    editor_tokens: &EditorTokens,
) {
    ui.painter().rect_filled(area, 0.0, tokens.surface.overlay);
    let inner = area.shrink2(egui::vec2(14.0, 12.0));
    if inner.width() <= 40.0 || inner.height() <= 20.0 {
        return;
    }
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(clip);
    let mut truncated = false;
    let preview_text: String = if sql.chars().count() > 120_000 {
        truncated = true;
        sql.chars().take(120_000).collect()
    } else {
        sql.to_string()
    };
    if truncated {
        child.label(
            egui::RichText::new("定义较长，已截断预览；查看定义可查看完整内容。")
                .size(11.0)
                .color(tokens.status.warning),
        );
        child.add_space(6.0);
    }
    let mut font = egui::TextStyle::Monospace.resolve(child.style());
    font.size = 12.0;
    let wrap_width = (inner.width() - 18.0).max(120.0);
    let job = sql_preview_job(&preview_text, dialect, font, editor_tokens, wrap_width, None);
    let max_height = child.available_height().max(60.0);
    egui::ScrollArea::vertical()
        .id_salt("object-search-preview-code")
        .max_height(max_height)
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(job).selectable(true));
        });
}

pub(super) fn preview_table_structure_state(
    ui: &mut egui::Ui,
    area: egui::Rect,
    table: &TableMeta,
    tokens: &Tokens,
) {
    ui.painter().rect_filled(area, 0.0, tokens.surface.overlay);
    let inner = area.shrink2(egui::vec2(14.0, 12.0));
    if inner.width() <= 40.0 || inner.height() <= 20.0 {
        return;
    }
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(clip);
    child.set_width(inner.width());
    egui::ScrollArea::vertical()
        .id_salt("object-search-preview-table-structure")
        .max_height(inner.height())
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    egui::RichText::new("表结构")
                        .strong()
                        .size(12.0)
                        .color(tokens.text.default),
                );
                ui.label(
                    egui::RichText::new(format!("{} 列", table.columns.len()))
                        .size(11.0)
                        .color(tokens.text.muted),
                );
                if let Some(comment) = table
                    .comment
                    .as_deref()
                    .map(str::trim)
                    .filter(|comment| !comment.is_empty())
                {
                    ui.label(
                        egui::RichText::new(comment)
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
            });

            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!("列 ({})", table.columns.len()))
                    .strong()
                    .size(11.0)
                    .color(tokens.text.default),
            );
            if table.columns.is_empty() {
                ui.label(
                    egui::RichText::new("未读取到列信息")
                        .size(11.0)
                        .color(tokens.text.muted),
                );
            }
            for column in &table.columns {
                let mut tags = Vec::new();
                if column.primary_key {
                    tags.push("PK");
                }
                if column.auto_increment {
                    tags.push("AUTO");
                }
                if column.not_null {
                    tags.push("NOT NULL");
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        egui::RichText::new(&column.name)
                            .monospace()
                            .size(11.5)
                            .strong()
                            .color(tokens.text.default),
                    );
                    ui.label(
                        egui::RichText::new(&column.data_type)
                            .monospace()
                            .size(11.0)
                            .color(tokens.accent.default),
                    );
                    if !tags.is_empty() {
                        ui.label(
                            egui::RichText::new(tags.join(" · "))
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                    if let Some(default) = column
                        .default_value
                        .as_deref()
                        .map(str::trim)
                        .filter(|default| !default.is_empty())
                    {
                        ui.label(
                            egui::RichText::new(format!("DEFAULT {default}"))
                                .monospace()
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                    if let Some(computed) = column
                        .computed
                        .as_deref()
                        .map(str::trim)
                        .filter(|computed| !computed.is_empty())
                    {
                        let persisted = if column.persisted { " PERSISTED" } else { "" };
                        ui.label(
                            egui::RichText::new(format!("AS {computed}{persisted}"))
                                .monospace()
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                    if let Some(collation) = column
                        .collation
                        .as_deref()
                        .map(str::trim)
                        .filter(|collation| !collation.is_empty())
                    {
                        ui.label(
                            egui::RichText::new(format!("COLLATE {collation}"))
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                    if let Some(comment) = column
                        .comment
                        .as_deref()
                        .map(str::trim)
                        .filter(|comment| !comment.is_empty())
                    {
                        ui.label(
                            egui::RichText::new(comment)
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                });
            }

            if !table.indexes.is_empty() {
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(format!("索引 ({})", table.indexes.len()))
                        .strong()
                        .size(11.0)
                        .color(tokens.text.default),
                );
                for index in &table.indexes {
                    let tag = if index.primary {
                        "PK"
                    } else if index.unique {
                        "UNIQUE"
                    } else {
                        "INDEX"
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(&index.name)
                                .monospace()
                                .size(11.0)
                                .color(tokens.text.default),
                        );
                        ui.label(
                            egui::RichText::new(tag)
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                        ui.label(
                            egui::RichText::new(index.columns.join(", "))
                                .monospace()
                                .size(10.5)
                                .color(tokens.text.muted),
                        );
                        if !index.included.is_empty() {
                            ui.label(
                                egui::RichText::new(format!(
                                    "INCLUDE ({})",
                                    index.included.join(", ")
                                ))
                                .size(10.0)
                                .color(tokens.text.muted),
                            );
                        }
                        if let Some(filter) = index
                            .filter
                            .as_deref()
                            .map(str::trim)
                            .filter(|filter| !filter.is_empty())
                        {
                            ui.label(
                                egui::RichText::new(format!("WHERE {filter}"))
                                    .monospace()
                                    .size(10.0)
                                    .color(tokens.text.muted),
                            );
                        }
                    });
                }
            }

            if !table.foreign_keys.is_empty() {
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(format!("外键 ({})", table.foreign_keys.len()))
                        .strong()
                        .size(11.0)
                        .color(tokens.text.default),
                );
                for fk in &table.foreign_keys {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(&fk.name)
                                .monospace()
                                .size(11.0)
                                .color(tokens.text.default),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "({}) → {}({}) ON DELETE {} ON UPDATE {}",
                                fk.columns.join(", "),
                                fk.referenced_table,
                                fk.referenced_columns.join(", "),
                                fk.on_delete,
                                fk.on_update
                            ))
                            .size(10.0)
                            .color(tokens.text.muted),
                        );
                    });
                }
            }

            if !table.check_constraints.is_empty() {
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(format!("CHECK 约束 ({})", table.check_constraints.len()))
                        .strong()
                        .size(11.0)
                        .color(tokens.text.default),
                );
                for check in &table.check_constraints {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(&check.name)
                                .monospace()
                                .size(11.0)
                                .color(tokens.text.default),
                        );
                        ui.label(
                            egui::RichText::new(&check.expression)
                                .monospace()
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    });
                }
            }

            if !table.triggers.is_empty() {
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(format!("触发器 ({})", table.triggers.len()))
                        .strong()
                        .size(11.0)
                        .color(tokens.text.default),
                );
                for trigger in &table.triggers {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(&trigger.name)
                                .monospace()
                                .size(11.0)
                                .color(tokens.text.default),
                        );
                        ui.label(
                            egui::RichText::new(format!("{} {}", trigger.timing, trigger.events))
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                        if trigger.disabled {
                            ui.label(
                                egui::RichText::new("禁用")
                                    .size(10.0)
                                    .color(tokens.status.warning),
                            );
                        }
                    });
                }
            }
        });
}

pub(super) fn preview_error_state(
    ui: &mut egui::Ui,
    area: egui::Rect,
    message: &str,
    tokens: &Tokens,
) {
    let inner = area.shrink2(egui::vec2(12.0, 12.0));
    if inner.width() <= 40.0 || inner.height() <= 20.0 {
        return;
    }
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(clip);
    child.set_width(inner.width());
    egui::Frame::new()
        .fill(mix_color(tokens.surface.canvas, tokens.status.danger, 0.08))
        .stroke(egui::Stroke::new(
            1.0,
            mix_color(tokens.border.default, tokens.status.danger, 0.45),
        ))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::same(10))
        .show(&mut child, |ui| {
            ui.set_max_width((inner.width() - 22.0).max(80.0));
            ui.label(egui::RichText::new(message).size(12.0).color(tokens.status.danger));
        });
}

pub(super) fn tab_connection_prefix(tab: &QueryTab) -> Option<&str> {
    if tab.table.is_some() || tab.table_design.is_some() {
        return None;
    }
    let name = tab.connection_name.trim();
    (!name.is_empty()).then_some(name)
}

pub(super) fn tab_title(tab: &QueryTab) -> String {
    let mut title = tab
        .file_path
        .as_ref()
        .map(|path| file_label(path))
        .unwrap_or_else(|| tab.title.clone());
    if tab.file_path.is_some() && tab.editor.is_dirty() {
        title.push('*');
    }
    match tab_connection_prefix(tab) {
        Some(connection) if title.is_empty() => connection.to_string(),
        Some(connection) => format!("{connection} {title}"),
        None => title,
    }
}

pub(super) fn filters_from_env(columns: &[ColumnMeta]) -> Vec<ColumnFilter> {
    let Ok(value) = std::env::var("DBCRAFT_TABLE_FILTER") else {
        return Vec::new();
    };
    value
        .split(',')
        .filter_map(|part| {
            let mut pieces = part.splitn(3, ':');
            let column_name = pieces.next()?.trim();
            let op = parse_filter_op(pieces.next()?.trim())?;
            let value = pieces.next().unwrap_or("").to_string();
            let column = columns
                .iter()
                .find(|column| column.name.eq_ignore_ascii_case(column_name))?;
            Some(ColumnFilter {
                column: column.name.clone(),
                data_type: column.data_type.clone(),
                op,
                value,
            })
        })
        .collect()
}

pub(super) fn parse_filter_op(value: &str) -> Option<FilterOp> {
    match value.to_ascii_lowercase().as_str() {
        "contains" | "like" => Some(FilterOp::Contains),
        "eq" | "equals" => Some(FilterOp::Equals),
        "ne" | "not-equals" => Some(FilterOp::NotEquals),
        "gt" => Some(FilterOp::Greater),
        "ge" | "gte" => Some(FilterOp::GreaterEqual),
        "lt" => Some(FilterOp::Less),
        "le" | "lte" => Some(FilterOp::LessEqual),
        "null" | "is-null" => Some(FilterOp::IsNull),
        "not-null" | "is-not-null" => Some(FilterOp::IsNotNull),
        _ => None,
    }
}

pub(super) fn sort_from_env() -> Vec<SortSpec> {
    let Ok(value) = std::env::var("DBCRAFT_TABLE_SORT") else {
        return Vec::new();
    };
    value
        .split(',')
        .filter_map(|part| {
            let mut pieces = part.split(':');
            let column = pieces.next()?.trim();
            if column.is_empty() {
                return None;
            }
            Some(SortSpec {
                column: column.to_string(),
                descending: pieces
                    .next()
                    .is_some_and(|direction| direction.eq_ignore_ascii_case("desc")),
            })
        })
        .collect()
}

pub(super) fn sql_preview(sql: &str, max_chars: usize) -> String {
    // Statements after a separator inherit the previous line's trailing
    // comment as leading comment-only lines; hide them in compact previews.
    let mut start = 0usize;
    for line in sql.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("--") || trimmed.starts_with('#') {
            start += line.len();
            continue;
        }
        break;
    }
    let sql = if sql[start..].trim().is_empty() {
        sql
    } else {
        &sql[start..]
    };
    let collapsed = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_sql_preview(&collapsed, max_chars)
}

fn truncate_sql_preview(text: &str, max_chars: usize) -> String {
    let mut preview = text.chars().take(max_chars).collect::<String>();
    if text.chars().count() > max_chars {
        preview.push('…');
    }
    preview
}

/// Short preview for result/response card headers. A multi-statement batch
/// (e.g. an MSSQL temp-table script) is summarized as `N 条语句 · …` with
/// only statements that can return rows, so setup SQL does not crowd the
/// header; the full SQL stays in the hover tooltip.
pub(super) fn sql_header_preview(sql: &str, dialect: Dialect) -> String {
    const MAX_CHARS: usize = 64;
    let statements = split_statements(sql, dialect);
    if statements.len() <= 1 {
        return sql_preview(sql, MAX_CHARS);
    }
    let previews: Vec<String> = statements
        .iter()
        .map(|statement| sql_preview(statement, MAX_CHARS))
        .filter(|preview| sql_preview_returns_rows(preview))
        .collect();
    let count = statements.len();
    if previews.is_empty() {
        return format!("{count} 条语句");
    }
    let prefix = format!("{count} 条语句 · ");
    let detail_budget = MAX_CHARS.saturating_sub(prefix.chars().count()).max(24);
    let detail = truncate_sql_preview(&previews.join("; "), detail_budget);
    format!("{prefix}{detail}")
}

fn sql_preview_returns_rows(preview: &str) -> bool {
    let upper = preview.to_ascii_uppercase();
    let first = upper.split_whitespace().next().unwrap_or("");
    matches!(
        first,
        "SELECT"
            | "WITH"
            | "EXEC"
            | "EXECUTE"
            | "SHOW"
            | "CALL"
            | "PRAGMA"
            | "EXPLAIN"
            | "VALUES"
            | "TABLE"
            | "DESCRIBE"
            | "DESC"
    ) || (matches!(first, "INSERT" | "UPDATE" | "DELETE") && upper.contains(" OUTPUT "))
}

/// Groups connections by their optional group name. Named groups sort
/// alphabetically before the ungrouped section, and members keep their input
/// order (recently used first).
/// Searches object definition bodies for the selected database(s) of one
/// connection. Runs on a background thread because it opens a short-lived
/// session and queries one database at a time.
pub(super) fn show_export_selection(
    ui: &mut egui::Ui,
    label: &str,
    section: crate::features::db_export::ExportSection,
    universe: &[String],
    selection: &mut crate::features::db_export::ExportSelection,
) {
    if universe.is_empty() {
        return;
    }
    let selected = selection.selected_count(section, universe);
    egui::CollapsingHeader::new(format!("{label} ({selected}/{})", universe.len()))
        .id_salt(("export-selection", label))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("全选").clicked() {
                    selection.select_all(section);
                }
                if ui.small_button("全不选").clicked() {
                    selection.select_none(section);
                }
            });
            for name in universe {
                let mut checked = selection.includes(section, name);
                if ui.checkbox(&mut checked, name).changed() {
                    selection.set(section, name, checked, universe);
                }
            }
        });
}

pub(super) fn collapsing_is_open(nodes: &[String], key: &str, default_open: bool) -> bool {
    let collapse_key = format!("-{key}");
    let expand_key = format!("+{key}");
    if nodes.iter().any(|item| item == &expand_key) {
        true
    } else if nodes.iter().any(|item| item == &collapse_key) {
        false
    } else {
        default_open
    }
}

/// Flips the stored open state after a header click and returns whether the
/// settings need saving.
pub(super) fn record_collapsing_click(nodes: &mut Vec<String>, key: &str, default_open: bool) -> bool {
    let was_open = collapsing_is_open(nodes, key, default_open);
    let collapse_key = format!("-{key}");
    let expand_key = format!("+{key}");
    nodes.retain(|item| item != &collapse_key && item != &expand_key);
    if was_open {
        nodes.push(collapse_key);
    } else {
        nodes.push(expand_key);
    }
    true
}

pub(super) fn dialect_color(kind: ConnectionKind, dark: bool) -> egui::Color32 {
    match kind {
        ConnectionKind::Sqlite => {
            if dark {
                egui::Color32::from_rgb(56, 189, 248)
            } else {
                egui::Color32::from_rgb(2, 132, 199)
            }
        }
        ConnectionKind::Mysql => {
            if dark {
                egui::Color32::from_rgb(251, 191, 36)
            } else {
                egui::Color32::from_rgb(180, 83, 9)
            }
        }
        ConnectionKind::Mssql => {
            if dark {
                egui::Color32::from_rgb(192, 132, 252)
            } else {
                egui::Color32::from_rgb(126, 34, 206)
            }
        }
    }
}

pub(super) fn paint_transfer_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let scale = rect.width() / 24.0;
    let at = |x: f32, y: f32| {
        egui::pos2(rect.left() + x * scale, rect.top() + y * scale)
    };
    let stroke = egui::Stroke::new((rect.width() / 11.0).max(1.25), color);
    painter.line(vec![at(8.0, 19.0), at(8.0, 5.0)], stroke);
    painter.line(vec![at(4.0, 9.0), at(8.0, 5.0), at(12.0, 9.0)], stroke);
    painter.line(vec![at(16.0, 5.0), at(16.0, 19.0)], stroke);
    painter.line(vec![at(12.0, 15.0), at(16.0, 19.0), at(20.0, 15.0)], stroke);
}
