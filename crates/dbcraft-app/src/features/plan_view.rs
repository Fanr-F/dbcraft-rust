use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};

use dbcraft_core::DbValue;
use dbcraft_plan::{PlanData, PlanDef, build_node_detail, one_line};
pub use dbcraft_plan::{
    MissingIndex, PlanComparison, PlanNodeDetail, PlanSnapshot, format_row_count,
};
use egui::emath::TSTransform;
use egui::{
    Align2, Color32, FontFamily, FontId, Frame, Margin, Pos2, Rect, Sense, Stroke, Vec2, pos2,
    vec2,
};
use egui_pop_core::theme::Tokens;
use egui_snarl::ui::{
    BackgroundPattern, PinWireInfo, SnarlPin, SnarlStyle, SnarlViewer, SnarlWidget, WireStyle,
};
use egui_snarl::{InPin, InPinId, NodeId, OutPin, OutPinId, Snarl};

const GRAPH_NODE_WIDTH: f32 = 272.0;
const GRAPH_CARD_WIDTH: f32 = 252.0;
const GRAPH_BODY_HEIGHT: f32 = 46.0;
const GRAPH_NODE_HEIGHT: f32 = 84.0;
const GRAPH_GAP_X: f32 = 68.0;
const GRAPH_GAP_Y: f32 = 16.0;
const GRAPH_PAD: f32 = 28.0;
const GRAPH_VIEW_HEIGHT: f32 = 360.0;

const SVG_NODE_WIDTH: f32 = 224.0;
const SVG_NODE_HEIGHT: f32 = 76.0;
const SVG_GAP_X: f32 = 56.0;
const SVG_GAP_Y: f32 = 18.0;
const SVG_PAD: f32 = 24.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlanMode {
    #[default]
    Graph,
    Tree,
    Raw,
    Table,
}

#[derive(Clone, Copy, Debug)]
struct GraphMetrics {
    node_width: f32,
    node_height: f32,
    gap_x: f32,
    gap_y: f32,
    pad: f32,
}

const GRAPH_METRICS: GraphMetrics = GraphMetrics {
    node_width: GRAPH_NODE_WIDTH,
    node_height: GRAPH_NODE_HEIGHT,
    gap_x: GRAPH_GAP_X,
    gap_y: GRAPH_GAP_Y,
    pad: GRAPH_PAD,
};

const SVG_METRICS: GraphMetrics = GraphMetrics {
    node_width: SVG_NODE_WIDTH,
    node_height: SVG_NODE_HEIGHT,
    gap_x: SVG_GAP_X,
    gap_y: SVG_GAP_Y,
    pad: SVG_PAD,
};

#[derive(Clone, Copy, Debug)]
struct GraphSlot {
    pos: Pos2,
    depth: usize,
}

/// One top-level statement parsed from a SQL Server Showplan XML batch.
pub struct MssqlStatementPlan {
    pub statement_text: Option<String>,
    pub result: Result<PlanView, String>,
}

#[derive(Clone, Debug)]
struct PlanNode {
    id: i64,
    detail: String,
    operation: String,
    logical_operation: Option<String>,
    object: Option<String>,
    rows: Option<f64>,
    cost_percent: Option<f64>,
    parallel: bool,
    warnings: Vec<String>,
    depth: usize,
    layout_pos: Pos2,
    has_children: bool,
    collapsed: bool,
    selected: bool,
    matched: bool,
    dimmed: bool,
}

pub struct PlanView {
    snarl: Snarl<PlanNode>,
    viewer: PlanViewer,
    data: PlanData,
    mode: PlanMode,
    search: String,
    selected: Option<i64>,
    notice: Option<String>,
    comparison: Option<PlanComparison>,
    /// Hides nodes whose cost percentage is below this threshold in tree /
    /// table views and dims them in the graph.
    min_cost: f64,
    collapsed_nodes: HashSet<i64>,
    tree_collapsed: HashSet<i64>,
    needs_fit: bool,
}

impl Deref for PlanView {
    type Target = PlanData;

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl DerefMut for PlanView {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl PlanView {
    fn from_data(data: PlanData) -> Self {
        let collapsed_nodes: HashSet<i64> = if data.defs.len() > 1000 {
            data.defs
                .iter()
                .filter(|def| def.depth >= 3 && def.child_count > 0)
                .map(|def| def.id)
                .collect()
        } else {
            HashSet::new()
        };
        let snarl = build_snarl(
            &data.defs,
            &data.roots,
            &data.children,
            &collapsed_nodes,
            None,
        );
        Self {
            snarl,
            viewer: PlanViewer::default(),
            data,
            mode: PlanMode::Graph,
            search: String::new(),
            selected: None,
            notice: None,
            comparison: None,
            min_cost: 0.0,
            collapsed_nodes,
            tree_collapsed: HashSet::new(),
            needs_fit: true,
        }
    }

    /// Builds a view from SQLite's `EXPLAIN QUERY PLAN` rows
    /// (`id, parent, notused, detail`).
    pub fn from_rows(rows: &[Vec<DbValue>]) -> Self {
        Self::from_data(PlanData::from_rows(rows))
    }

    /// Builds a view from MySQL's `EXPLAIN FORMAT=JSON` output.
    pub fn from_mysql_json(text: &str) -> Result<Self, String> {
        PlanData::from_mysql_json(text).map(Self::from_data)
    }

    /// Builds a view from MySQL's `EXPLAIN ANALYZE` text output.
    pub fn from_mysql_analyze(text: &str) -> Result<Self, String> {
        PlanData::from_mysql_analyze(text).map(Self::from_data)
    }

    /// Builds a view from SQL Server's `SET SHOWPLAN_XML ON` output.
    #[allow(dead_code)]
    pub fn from_mssql_showplan_xml(xml: &str) -> Result<Self, String> {
        PlanData::from_mssql_showplan_xml(xml).map(Self::from_data)
    }

    /// Splits one or more concatenated Showplan XML documents into top-level
    /// `<StmtSimple>` statements.
    pub fn mssql_statement_plans(xml: &str) -> Vec<MssqlStatementPlan> {
        PlanData::mssql_statement_plans(xml)
            .into_iter()
            .map(|statement| MssqlStatementPlan {
                statement_text: statement.statement_text,
                result: statement.result.map(Self::from_data),
            })
            .collect()
    }

    pub fn set_comparison(&mut self, comparison: Option<PlanComparison>) {
        self.comparison = comparison;
    }

    #[cfg(test)]
    pub fn node_count(&self) -> usize {
        self.node_count
    }

    pub fn missing_indexes(&self) -> &[MissingIndex] {
        &self.missing_indexes
    }

    pub fn summary_items(&self) -> &[(String, String)] {
        &self.summary
    }

    pub fn parallel(&self) -> bool {
        self.parallel
    }

    pub fn degree_of_parallelism(&self) -> Option<u32> {
        self.degree_of_parallelism
    }

    #[cfg(test)]
    pub fn warnings_count(&self) -> usize {
        self.warnings_count
    }

    pub fn search_match_count(&self, query: &str) -> usize {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return 0;
        }
        self.defs
            .iter()
            .filter(|def| def.matches_query(&needle))
            .count()
    }

    pub fn selected_node_id(&self) -> Option<i64> {
        self.selected
    }

    pub fn selected_node_detail(&self) -> Option<PlanNodeDetail> {
        let selected = self.selected?;
        let def = self.defs.iter().find(|def| def.id == selected)?;
        Some(build_node_detail(def))
    }

    pub fn clear_selection(&mut self) {
        self.selected = None;
        for node in self.snarl.nodes_mut() {
            node.selected = false;
        }
    }

    #[cfg(test)]
    pub fn select_node(&mut self, id: i64) {
        self.selected = Some(id);
        for node in self.snarl.nodes_mut() {
            node.selected = node.id == id;
        }
    }

    #[cfg(test)]
    pub fn select_node_by_operation(&mut self, operation: &str) -> bool {
        if let Some(id) = self
            .defs
            .iter()
            .find(|def| def.operation == operation)
            .map(|def| def.id)
        {
            self.select_node(id);
            true
        } else {
            false
        }
    }

    pub fn toggle_graph_node_collapse(&mut self, id: i64) {
        if !self.collapsed_nodes.remove(&id) {
            self.collapsed_nodes.insert(id);
        }
        self.rebuild_graph();
        self.needs_fit = true;
    }

    fn rebuild_graph(&mut self) {
        self.snarl = build_snarl(
            &self.defs,
            &self.roots,
            &self.children,
            &self.collapsed_nodes,
            self.selected,
        );
        self.apply_search();
    }

    /// Renders one plan block body using the shared plan-view state without
    /// its own view toolbar (the plan pane owns the global toolbar).
    pub fn show_block(
        &mut self,
        ui: &mut egui::Ui,
        mode: PlanMode,
        search: &str,
        min_cost: f64,
    ) {
        if self.node_count == 0 {
            ui.weak("没有可显示的计划节点");
            return;
        }
        self.mode = mode;
        self.search = search.to_string();
        self.min_cost = min_cost;
        self.apply_search();
        if let Some(comparison) = &self.comparison {
            show_comparison_section(ui, comparison);
        }
        self.show_info_section(ui);
        if mode == PlanMode::Raw {
            self.show_raw_actions(ui);
        }
        ui.separator();
        self.show_body(ui);
    }

    fn save_raw_plan(&mut self) {
        let extension = self.raw_extension;
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("execution-plan.{extension}"))
            .add_filter("执行计划", &[extension])
            .set_title("保存执行计划")
            .save_file()
        {
            self.notice = Some(match std::fs::write(&path, &self.raw) {
                Ok(()) => format!("已保存 {}", path.display()),
                Err(error) => format!("保存失败：{error}"),
            });
        }
    }

    fn show_raw_actions(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("复制原始计划").clicked() {
                ui.ctx().copy_text(self.raw.clone());
                self.notice = Some("已复制原始计划".into());
            }
            if ui.button("保存原始计划…").clicked() {
                self.save_raw_plan();
            }
            if let Some(notice) = &self.notice {
                ui.weak(notice);
            }
        });
    }

    fn show_info_section(&self, ui: &mut egui::Ui) {
        if self.info.is_empty() {
            return;
        }
        egui::CollapsingHeader::new("计划属性 / 编译信息 / 等待")
            .id_salt("plan-info")
            .default_open(false)
            .show(ui, |ui| {
                for line in &self.info {
                    ui.add(
                        egui::Label::new(egui::RichText::new(line).monospace().size(12.0))
                            .wrap()
                            .selectable(true),
                    );
                }
            });
    }

    /// Renders the aggregated missing-index suggestions section.
    pub fn show_missing_indexes(
        ui: &mut egui::Ui,
        indexes: &[MissingIndex],
        notice: &mut Option<String>,
    ) {
        if indexes.is_empty() {
            return;
        }
        let tokens = Tokens::of(ui.ctx());
        let mut copy: Option<String> = None;
        egui::CollapsingHeader::new(format!("缺失索引建议 ({})", indexes.len()))
            .id_salt("plan-missing-indexes")
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(
                            "来自 SQL Server MissingIndexes，请在测试环境评估后再执行",
                        )
                        .size(11.0)
                        .color(tokens.text.muted),
                    );
                    if let Some(text) = notice.as_deref() {
                        ui.label(
                            egui::RichText::new(text)
                                .size(11.0)
                                .color(tokens.status.success),
                        );
                    }
                });
                for index in indexes {
                    egui::Frame::new()
                        .fill(tokens.surface.panel)
                        .stroke(egui::Stroke::new(1.0, tokens.border.default))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(index.table_label())
                                        .monospace()
                                        .strong()
                                        .size(12.0)
                                        .color(tokens.text.default),
                                );
                                if let Some(impact) = index.impact() {
                                    pill_badge(
                                        ui,
                                        &format!("影响 {impact:.1}%"),
                                        tokens.status.warning,
                                        &tokens,
                                    );
                                }
                                let sql = index.create_sql();
                                if sql.is_empty() {
                                    ui.label(
                                        egui::RichText::new("仅有 INCLUDE 列，无法单独建索引")
                                            .size(11.0)
                                            .color(tokens.text.muted),
                                    );
                                } else if ui.small_button("复制 SQL").clicked() {
                                    copy = Some(sql.clone());
                                }
                            });
                            let groups = index.column_groups_text();
                            if !groups.is_empty() {
                                ui.label(
                                    egui::RichText::new(groups)
                                        .size(10.5)
                                        .color(tokens.text.muted),
                                );
                            }
                            let sql = index.create_sql();
                            if !sql.is_empty() {
                                egui::Frame::new()
                                    .fill(tokens.surface.sunken)
                                    .corner_radius(4)
                                    .inner_margin(egui::Margin::symmetric(6, 4))
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(sql)
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(tokens.text.default),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    });
                            }
                        });
                    ui.add_space(4.0);
                }
                if indexes.len() > 1 && ui.small_button("复制全部建议").clicked() {
                    copy = Some(
                        indexes
                            .iter()
                            .map(MissingIndex::create_sql)
                            .filter(|sql| !sql.is_empty())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            });
        if let Some(sql) = copy {
            ui.ctx().copy_text(sql);
            *notice = Some("已复制缺失索引建议".into());
            ui.ctx().request_repaint();
        }
    }

    fn show_body(&mut self, ui: &mut egui::Ui) {
        match self.mode {
            PlanMode::Graph => {
                let tokens = Tokens::of(ui.ctx());
                ui.label(
                    egui::RichText::new(
                        "Ctrl + 滚轮缩放 / 拖拽空白平移；双击空白适配视图；点击节点查看完整属性",
                    )
                    .size(11.0)
                    .color(tokens.text.muted),
                );
                self.viewer.tokens = (*tokens).clone();
                let width = ui.available_width().max(240.0);
                let viewport = Rect::from_min_size(
                    ui.cursor().min,
                    vec2(width, GRAPH_VIEW_HEIGHT),
                );
                self.viewer.viewport = viewport;
                if self.needs_fit {
                    if let Some(bounds) = graph_bounds(&self.snarl) {
                        self.viewer.fit = Some(fit_graph_transform(bounds, viewport));
                    }
                    self.needs_fit = false;
                }
                let mut style = SnarlStyle::new();
                style.collapsible = Some(false);
                style.pin_size = Some(0.0);
                style.header_drag_space = Some(Vec2::ZERO);
                style.bg_frame = Some(
                    Frame::new()
                        .fill(tokens.surface.canvas)
                        .stroke(Stroke::new(1.0, tokens.border.default))
                        .corner_radius(8),
                );
                style.bg_pattern = Some(BackgroundPattern::grid(vec2(22.0, 22.0), 0.0));
                style.bg_pattern_stroke = Some(Stroke::new(
                    1.0,
                    mix_color(tokens.surface.canvas, tokens.border.default, 0.35),
                ));
                style.wire_width = Some(1.5);
                style.wire_style = Some(WireStyle::Bezier3);
                style.wire_frame_size = Some(32.0);
                style.min_scale = Some(0.25);
                style.max_scale = Some(2.0);
                style.select_fill = Some(Color32::TRANSPARENT);
                style.select_stoke = Some(Stroke::NONE);
                style.centering = Some(true);
                // Snarl's Scene treats plain wheel input as panning, which
                // fights the outer plan-list scroll area. Hide the scroll delta
                // from Snarl while it draws; Ctrl+wheel uses egui's separate
                // zoom delta and still zooms the graph. Restore afterwards so
                // the enclosing ScrollArea handles normal wheel scrolling.
                let saved_scroll_delta = ui.ctx().input(|input| input.smooth_scroll_delta);
                if saved_scroll_delta != Vec2::ZERO {
                    ui.ctx()
                        .input_mut(|input| input.smooth_scroll_delta = Vec2::ZERO);
                }
                SnarlWidget::new()
                    .id_salt("explain-plan-graph")
                    .style(style)
                    .min_size(vec2(width, GRAPH_VIEW_HEIGHT))
                    .max_size(vec2(f32::INFINITY, GRAPH_VIEW_HEIGHT))
                    .show(&mut self.snarl, &mut self.viewer, ui);
                if saved_scroll_delta != Vec2::ZERO {
                    ui.ctx()
                        .input_mut(|input| input.smooth_scroll_delta = saved_scroll_delta);
                }
                if let Some(id) = self.viewer.toggle_collapse.take() {
                    self.toggle_graph_node_collapse(id);
                } else {
                    // Keep the tidy layout fixed even if a node frame drag was
                    // started: snap any moved node back to its layout slot.
                    let ids: Vec<NodeId> = self.snarl.node_ids().map(|(id, _)| id).collect();
                    for id in ids {
                        if let Some(info) = self.snarl.get_node_info_mut(id) {
                            info.pos = info.value.layout_pos;
                        }
                    }
                }
                self.selected = self
                    .snarl
                    .nodes()
                    .find(|node| node.selected)
                    .map(|node| node.id);
            }
            PlanMode::Tree => {
                let tokens = Tokens::of(ui.ctx());
                let tokens = tokens.as_ref();
                for root in self.roots.clone() {
                    self.show_tree_node(ui, root, 0, tokens);
                }
            }
            PlanMode::Raw => {
                egui::ScrollArea::both()
                    .id_salt("plan-raw-scroll")
                    .max_height(320.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&self.raw).monospace().size(11.5),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    });
            }
            PlanMode::Table => {
                let tokens = Tokens::of(ui.ctx());
                let tokens = tokens.as_ref();
                let mut new_selected = self.selected;
                egui::Grid::new("plan-node-table")
                    .striped(true)
                    .num_columns(5)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        ui.strong("节点");
                        ui.strong("父");
                        ui.strong("代价");
                        ui.strong("占比");
                        ui.strong("详情");
                        ui.end_row();
                        for def in &self.defs {
                            if !self.def_matches(def) {
                                continue;
                            }
                            let title = match &def.logical_operation {
                                Some(logical) => format!("{} · {logical}", def.operation),
                                None => def.operation.clone(),
                            };
                            let selected = self.selected == Some(def.id);
                            let label = ui.selectable_label(
                                selected,
                                egui::RichText::new(truncate_chars(&title, 48))
                                    .size(12.0)
                                    .color(if selected {
                                        tokens.accent.hover
                                    } else {
                                        tokens.text.default
                                    }),
                            );
                            if label.clicked() {
                                new_selected = Some(def.id);
                            }
                            ui.label(def.parent.to_string());
                            ui.label(
                                def.cost
                                    .map(|cost| format!("{cost:.4}"))
                                    .unwrap_or_else(|| "-".into()),
                            );
                            ui.label(
                                def.cost_percent
                                    .map(|share| format!("{share:.1}%"))
                                    .unwrap_or_else(|| "-".into()),
                            );
                            let detail = def
                                .object
                                .clone()
                                .unwrap_or_else(|| one_line(&def.detail));
                            ui.label(one_line(&detail)).on_hover_text(&def.detail);
                            ui.end_row();
                        }
                    });
                self.selected = new_selected;
            }
        }
    }

    /// Renders the plan as a standalone left-to-right SVG document using the
    /// reference dark palette, card layout, arrows and edge row labels.
    pub fn to_svg(&self) -> String {
        let slots = layout_graph_slots_with(
            &self.defs,
            &self.roots,
            &self.children,
            &HashSet::new(),
            SVG_METRICS,
        );
        if slots.is_empty() {
            return "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"320\" height=\"120\"></svg>\n"
                .to_string();
        }
        let mut max_x = 0.0f32;
        let mut max_y = 0.0f32;
        for slot in slots.values() {
            max_x = max_x.max(slot.pos.x + SVG_NODE_WIDTH);
            max_y = max_y.max(slot.pos.y + SVG_NODE_HEIGHT);
        }
        let width = (max_x + SVG_PAD).max(320.0);
        let height = (max_y + SVG_PAD).max(120.0);
        let by_id: HashMap<i64, &PlanDef> = self.defs.iter().map(|def| (def.id, def)).collect();
        let max_rows = self
            .defs
            .iter()
            .filter(|def| slots.contains_key(&def.id))
            .filter_map(PlanDef::effective_rows)
            .fold(0.0f64, f64::max);

        let mut svg = String::new();
        svg.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        svg.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.0}\" height=\"{height:.0}\" viewBox=\"0 0 {width:.0} {height:.0}\">\n"
        ));
        let summary = self
            .summary
            .iter()
            .map(|(label, value)| format!("{label} {value}"))
            .collect::<Vec<_>>()
            .join(" · ");
        svg.push_str(&format!(
            "<title>{}</title>\n",
            xml_escape(if summary.is_empty() {
                "DBCraft 执行计划"
            } else {
                &summary
            })
        ));
        svg.push_str("<defs><marker id=\"plan-arrow\" viewBox=\"0 0 10 10\" refX=\"10\" refY=\"5\" markerWidth=\"8\" markerHeight=\"8\" markerUnits=\"userSpaceOnUse\" orient=\"auto-start-reverse\"><path d=\"M 0 0 L 10 5 L 0 10 z\" fill=\"#475569\"/></marker></defs>\n");
        svg.push_str("<rect width=\"100%\" height=\"100%\" fill=\"#0b1120\"/>\n");
        svg.push_str("<g font-family=\"Cascadia Code, JetBrains Mono, Consolas, Microsoft YaHei, monospace\">\n");

        for def in &self.defs {
            let Some(parent) = slots.get(&def.id) else {
                continue;
            };
            let Some(children) = self.children.get(&def.id) else {
                continue;
            };
            for child_id in children {
                let Some(child) = slots.get(child_id) else {
                    continue;
                };
                let start_x = child.pos.x;
                let start_y = child.pos.y + SVG_NODE_HEIGHT / 2.0;
                let end_x = parent.pos.x + SVG_NODE_WIDTH;
                let end_y = parent.pos.y + SVG_NODE_HEIGHT / 2.0;
                let bend = ((start_x - end_x) / 2.0).max(24.0);
                let rows = by_id.get(child_id).and_then(|def| def.effective_rows());
                let stroke_width = svg_edge_width(rows, max_rows);
                svg.push_str(&format!(
                    "<path d=\"M {start_x:.1} {start_y:.1} C {:.1} {start_y:.1}, {:.1} {end_y:.1}, {end_x:.1} {end_y:.1}\" fill=\"none\" stroke=\"#475569\" stroke-width=\"{stroke_width:.2}\" stroke-linecap=\"round\" marker-end=\"url(#plan-arrow)\" />\n",
                    start_x - bend,
                    end_x + bend
                ));
                if let Some(rows) = rows {
                    svg.push_str(&format!(
                        "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#94a3b8\" font-size=\"9\">{}</text>\n",
                        (start_x + end_x) / 2.0,
                        (start_y + end_y) / 2.0 - 6.0,
                        xml_escape(&format_row_count(rows))
                    ));
                }
            }
        }

        for def in &self.defs {
            let Some(slot) = slots.get(&def.id) else {
                continue;
            };
            let x = slot.pos.x;
            let y = slot.pos.y;
            let border = if def.warnings.is_empty() {
                "#334155"
            } else {
                "#fbbf24"
            };
            svg.push_str(&format!(
                "<g><rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{SVG_NODE_WIDTH:.0}\" height=\"{SVG_NODE_HEIGHT:.0}\" rx=\"8\" fill=\"#0f172a\" stroke=\"{border}\" stroke-width=\"1\"/>\n"
            ));
            let operation = truncate_chars(&def.operation, 26);
            svg.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#e2e8f0\" font-size=\"12\" font-weight=\"600\">{}</text>\n",
                x + 10.0,
                y + 21.0,
                xml_escape(&operation)
            ));
            let object = def
                .object
                .clone()
                .or_else(|| def.logical_operation.clone())
                .unwrap_or_default();
            if !object.is_empty() {
                svg.push_str(&format!(
                    "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#94a3b8\" font-size=\"10\">{}</text>\n",
                    x + 10.0,
                    y + 40.0,
                    xml_escape(&truncate_chars(&object, 34))
                ));
            }
            let mut meta = Vec::new();
            if let Some(percent) = def.cost_percent {
                meta.push(format!("{:.0}%", percent.round()));
            }
            if let Some(rows) = def.effective_rows() {
                meta.push(format!("{} 行", format_row_count(rows)));
            }
            if def.parallel {
                meta.push("并行".to_string());
            }
            if !meta.is_empty() {
                svg.push_str(&format!(
                    "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#38bdf8\" font-size=\"10\">{}</text>\n",
                    x + 10.0,
                    y + 60.0,
                    xml_escape(&meta.join(" · "))
                ));
            }
            svg.push_str("</g>\n");
        }
        svg.push_str("</g>\n</svg>\n");
        svg
    }

    fn apply_search(&mut self) {
        let needle = self.search.trim().to_lowercase();
        let active = !needle.is_empty();
        let threshold = self.min_cost;
        for node in self.snarl.nodes_mut() {
            let matched = active
                && (node.detail.to_lowercase().contains(&needle)
                    || node
                        .warnings
                        .iter()
                        .any(|warning| warning.to_lowercase().contains(&needle)));
            let low_cost = threshold > 0.0 && node.cost_percent.unwrap_or(0.0) < threshold;
            node.matched = matched;
            node.dimmed = !node.selected && ((active && !matched) || low_cost);
        }
    }

    fn show_tree_node(
        &mut self,
        ui: &mut egui::Ui,
        id: i64,
        depth: usize,
        tokens: &Tokens,
    ) {
        if !self.tree_visible(id) {
            return;
        }
        let Some(def) = self.defs.iter().find(|def| def.id == id).cloned() else {
            return;
        };
        let children = self.children.get(&id).cloned().unwrap_or_default();
        let collapsed = self.tree_collapsed.contains(&id);
        let selected = self.selected == Some(id);
        let matched = !self.search.trim().is_empty() && self.def_matches(&def);
        let has_warning = !def.warnings.is_empty();
        let row_fill = if selected {
            mix_color(tokens.surface.canvas, tokens.accent.default, 0.14)
        } else if matched {
            mix_color(tokens.surface.canvas, tokens.accent.default, 0.08)
        } else {
            Color32::TRANSPARENT
        };
        let stroke_color = if selected {
            tokens.accent.default
        } else if matched {
            mix_color(tokens.border.default, tokens.accent.default, 0.6)
        } else if has_warning {
            mix_color(tokens.border.default, tokens.status.warning, 0.35)
        } else {
            Color32::TRANSPARENT
        };
        let mut toggle = false;
        let mut title_clicked = false;
        let inner = Frame::new()
            .fill(row_fill)
            .stroke(Stroke::new(if selected { 1.0 } else { 0.8 }, stroke_color))
            .corner_radius(5)
            .inner_margin(egui::Margin::symmetric(6, 3))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add_space(depth as f32 * 16.0);
                    if children.is_empty() {
                        ui.add_space(18.0);
                    } else {
                        let arrow = if collapsed { "▸" } else { "▾" };
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(arrow)
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                )
                                .frame(false)
                                .small(),
                            )
                            .clicked()
                        {
                            toggle = true;
                        }
                    }
                    let title = ui.add(
                        egui::Label::new(
                            egui::RichText::new(truncate_chars(&def.operation, 46))
                                .strong()
                                .size(12.0)
                                .color(tokens.text.default),
                        )
                        .sense(Sense::click()),
                    );
                    if title.clicked() {
                        title_clicked = true;
                    }
                    title.on_hover_text(&def.detail);
                    if def.parallel {
                        pill_badge(ui, "并行", tokens.status.info, tokens);
                    }
                    if let Some(logical) = &def.logical_operation {
                        ui.label(
                            egui::RichText::new(truncate_chars(logical, 24))
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    }
                    if let Some(object) = &def.object {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(truncate_chars(object, 32))
                                    .monospace()
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text(object);
                    }
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if has_warning {
                                ui.label(
                                    egui::RichText::new("!")
                                        .strong()
                                        .size(11.0)
                                        .color(tokens.status.warning),
                                )
                                .on_hover_text(def.warnings.join("、"));
                            }
                            if let Some(rows) = def.effective_rows() {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} 行",
                                        format_row_count(rows)
                                    ))
                                    .size(11.0)
                                    .color(tokens.text.muted),
                                );
                            }
                            if let Some(percent) = def.cost_percent {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{:.0}%",
                                        percent.round()
                                    ))
                                    .strong()
                                    .size(11.0)
                                    .color(tokens.accent.default),
                                );
                            }
                        },
                    );
                });
            });
        let row_response = ui.interact(
            inner.response.rect,
            ui.scope_id().with(("plan-tree-row", id)),
            Sense::click(),
        );
        if toggle {
            if !self.tree_collapsed.remove(&id) {
                self.tree_collapsed.insert(id);
            }
        }
        if title_clicked || (row_response.clicked() && !toggle) {
            self.selected = Some(id);
        }
        if !children.is_empty() && !collapsed {
            for child in children {
                self.show_tree_node(ui, child, depth + 1, tokens);
            }
        }
    }

    fn tree_visible(&self, id: i64) -> bool {
        if self.selected == Some(id) {
            return true;
        }
        if self.search.trim().is_empty() && self.min_cost <= 0.0 {
            return true;
        }
        self.def_matches_id(id)
            || self
                .children
                .get(&id)
                .is_some_and(|children| children.iter().any(|child| self.tree_visible(*child)))
    }

    fn def_matches(&self, def: &PlanDef) -> bool {
        let needle = self.search.trim().to_lowercase();
        let search_ok = needle.is_empty() || def.matches_query(&needle);
        let cost_ok = self.min_cost <= 0.0
            || def.cost_percent.unwrap_or(0.0) >= self.min_cost
            || self.selected == Some(def.id);
        search_ok && cost_ok
    }

    fn def_matches_id(&self, id: i64) -> bool {
        self.defs
            .iter()
            .find(|def| def.id == id)
            .is_some_and(|def| self.def_matches(def))
    }
}

fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut result: String = text.chars().take(limit).collect();
    result.push('…');
    result
}

fn xml_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len() + 8);
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn mix_color(base: Color32, overlay: Color32, amount: f32) -> Color32 {
    let mix = |a: u8, b: u8| -> u8 {
        (a as f32 + (b as f32 - a as f32) * amount.clamp(0.0, 1.0)).round() as u8
    };
    Color32::from_rgb(
        mix(base.r(), overlay.r()),
        mix(base.g(), overlay.g()),
        mix(base.b(), overlay.b()),
    )
}

fn pill_badge(ui: &mut egui::Ui, text: &str, color: Color32, _tokens: &Tokens) -> egui::Response {
    let font = FontId::new(9.5, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, color);
    let width = (galley.size().x + 10.0).max(18.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
    ui.painter().rect_filled(
        rect,
        8.0,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 34),
    );
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
    response
}

fn operation_chip(operation: &str) -> &'static str {
    let op = operation.to_ascii_lowercase();
    let op = op.trim();
    if op == "select" {
        "SQL"
    } else if op.contains("scan") {
        "SCAN"
    } else if op.contains("seek") || op.contains("lookup") {
        "SEEK"
    } else if op.contains("loop")
        || op.contains("join")
        || op.contains("merge")
        || op.contains("hash match")
    {
        "JOIN"
    } else if op.contains("sort") {
        "SORT"
    } else if op.contains("aggregate") || op.contains("group") {
        "AGG"
    } else if op.contains("parallel") || op.contains("exchange") {
        "PAR"
    } else if op.contains("spool") {
        "SPOOL"
    } else if op.contains("insert")
        || op.contains("update")
        || op.contains("delete")
        || op.contains("merge")
    {
        "DML"
    } else {
        "OP"
    }
}

fn chip_color(code: &str, tokens: &Tokens) -> Color32 {
    match code {
        "SCAN" => tokens.status.success,
        "SEEK" => tokens.accent.default,
        "JOIN" => tokens.status.warning,
        "SORT" | "AGG" => tokens.status.info,
        "PAR" | "SPOOL" => tokens.text.muted,
        "SQL" => tokens.accent.default,
        "DML" => tokens.status.danger,
        _ => tokens.text.muted,
    }
}

fn layout_fit_galley(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let chars: Vec<char> = text.chars().collect();
    let mut limit = chars.len();
    loop {
        let mut candidate: String = chars.iter().take(limit).collect();
        if limit < chars.len() {
            candidate.push('…');
        }
        let galley = painter.layout_no_wrap(candidate, font.clone(), color);
        if galley.size().x <= max_width || limit == 0 {
            return galley;
        }
        limit -= 1;
    }
}

fn layout_graph_slots(
    defs: &[PlanDef],
    roots: &[i64],
    children: &HashMap<i64, Vec<i64>>,
    collapsed: &HashSet<i64>,
) -> HashMap<i64, GraphSlot> {
    layout_graph_slots_with(defs, roots, children, collapsed, GRAPH_METRICS)
}

fn layout_graph_slots_with(
    defs: &[PlanDef],
    roots: &[i64],
    children: &HashMap<i64, Vec<i64>>,
    collapsed: &HashSet<i64>,
    metrics: GraphMetrics,
) -> HashMap<i64, GraphSlot> {
    struct Work {
        id: i64,
        depth: usize,
        height: f32,
        children: Vec<Work>,
    }

    fn build(
        id: i64,
        depth: usize,
        by_id: &HashMap<i64, &PlanDef>,
        children: &HashMap<i64, Vec<i64>>,
        collapsed: &HashSet<i64>,
        visited: &mut HashSet<i64>,
        metrics: GraphMetrics,
    ) -> Option<Work> {
        if !by_id.contains_key(&id) || !visited.insert(id) {
            return None;
        }
        let mut kids = Vec::new();
        if !collapsed.contains(&id) {
            if let Some(list) = children.get(&id) {
                for child in list {
                    if let Some(work) = build(
                        *child,
                        depth + 1,
                        by_id,
                        children,
                        collapsed,
                        visited,
                        metrics,
                    ) {
                        kids.push(work);
                    }
                }
            }
        }
        let children_height = kids.iter().map(|kid| kid.height).sum::<f32>()
            + if kids.len() > 1 {
                (kids.len() - 1) as f32 * metrics.gap_y
            } else {
                0.0
            };
        Some(Work {
            id,
            depth,
            height: metrics.node_height.max(children_height),
            children: kids,
        })
    }

    fn place(
        work: &Work,
        top: f32,
        slots: &mut HashMap<i64, GraphSlot>,
        metrics: GraphMetrics,
    ) {
        let x = metrics.pad + work.depth as f32 * (metrics.node_width + metrics.gap_x);
        let y = top + (work.height - metrics.node_height) / 2.0;
        slots.insert(
            work.id,
            GraphSlot {
                pos: pos2(x, y),
                depth: work.depth,
            },
        );
        let mut cursor = top;
        for child in &work.children {
            place(child, cursor, slots, metrics);
            cursor += child.height + metrics.gap_y;
        }
    }

    let by_id: HashMap<i64, &PlanDef> = defs.iter().map(|def| (def.id, def)).collect();
    let mut visited = HashSet::new();
    let mut slots = HashMap::new();
    let mut cursor = metrics.pad;
    for root in roots {
        if let Some(work) = build(
            *root,
            0,
            &by_id,
            children,
            collapsed,
            &mut visited,
            metrics,
        ) {
            place(&work, cursor, &mut slots, metrics);
            cursor += work.height + metrics.gap_y;
        }
    }
    slots
}

fn build_snarl(
    defs: &[PlanDef],
    roots: &[i64],
    children: &HashMap<i64, Vec<i64>>,
    collapsed: &HashSet<i64>,
    selected: Option<i64>,
) -> Snarl<PlanNode> {
    let slots = layout_graph_slots(defs, roots, children, collapsed);
    let mut snarl = Snarl::new();
    let mut node_ids: HashMap<i64, NodeId> = HashMap::new();
    for def in defs {
        let Some(slot) = slots.get(&def.id) else {
            continue;
        };
        let node = PlanNode {
            id: def.id,
            detail: def.detail.clone(),
            operation: def.operation.clone(),
            logical_operation: def.logical_operation.clone(),
            object: def.object.clone(),
            rows: def.effective_rows(),
            cost_percent: def.cost_percent,
            parallel: def.parallel,
            warnings: def.warnings.clone(),
            depth: slot.depth,
            layout_pos: slot.pos,
            has_children: def.child_count > 0,
            collapsed: collapsed.contains(&def.id),
            selected: selected == Some(def.id),
            matched: false,
            dimmed: false,
        };
        let node_id = snarl.insert_node(slot.pos, node);
        node_ids.insert(def.id, node_id);
    }
    for (parent, kids) in children {
        let Some(parent_id) = node_ids.get(parent).copied() else {
            continue;
        };
        for child in kids {
            let Some(child_id) = node_ids.get(child).copied() else {
                continue;
            };
            let _ = snarl.connect(
                OutPinId {
                    node: parent_id,
                    output: 0,
                },
                InPinId {
                    node: child_id,
                    input: 0,
                },
            );
        }
    }
    snarl
}

fn graph_bounds(snarl: &Snarl<PlanNode>) -> Option<Rect> {
    let mut bounds = Rect::NOTHING;
    for (pos, _) in snarl.nodes_pos() {
        bounds = bounds.union(Rect::from_min_size(
            pos,
            vec2(GRAPH_NODE_WIDTH, GRAPH_NODE_HEIGHT),
        ));
    }
    bounds.is_finite().then_some(bounds)
}

fn fit_graph_transform(bounds: Rect, viewport: Rect) -> TSTransform {
    let padding = 16.0;
    let available_width = (viewport.width() - padding * 2.0).max(1.0);
    let available_height = (viewport.height() - padding * 2.0).max(1.0);
    let scale = (available_width / bounds.width().max(1.0))
        .min(available_height / bounds.height().max(1.0))
        .clamp(0.25, 1.0);
    let translation =
        viewport.center().to_vec2() - bounds.center().to_vec2() * scale;
    TSTransform::new(translation, scale)
}

fn svg_edge_width(rows: Option<f64>, max_rows: f64) -> f64 {
    let Some(rows) = rows.filter(|rows| *rows > 0.0) else {
        return 1.25;
    };
    if max_rows <= 0.0 {
        return 1.25;
    }
    let relative = (rows + 1.0).ln() / (max_rows + 1.0).ln();
    let absolute = ((max_rows + 1.0).ln() / 1_000_000.0_f64.ln()).min(1.0);
    1.25 + 2.75 * relative * absolute
}

fn show_comparison_section(ui: &mut egui::Ui, comparison: &PlanComparison) {
    egui::CollapsingHeader::new("与上次计划对比")
        .id_salt("plan-comparison")
        .default_open(true)
        .show(ui, |ui| {
            if comparison.is_unchanged() {
                ui.weak("与上次计划一致");
                return;
            }
            if comparison.previous_total != comparison.current_total {
                ui.label(format!(
                    "总代价：{} → {}",
                    format_cost_option(comparison.previous_total),
                    format_cost_option(comparison.current_total)
                ));
            }
            for title in &comparison.added {
                ui.colored_label(
                    egui::Color32::from_rgb(120, 200, 140),
                    format!("+ {title}"),
                );
            }
            for title in &comparison.removed {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 120, 120),
                    format!("- {title}"),
                );
            }
            for (title, before, after) in &comparison.cost_changes {
                let arrow = if after > before { "↑" } else { "↓" };
                ui.colored_label(
                    egui::Color32::from_rgb(230, 170, 70),
                    format!("{title}：{before:.4} → {after:.4} {arrow}"),
                );
            }
        });
}

fn format_cost_option(cost: Option<f64>) -> String {
    cost.map(|cost| format!("{cost:.4}"))
        .unwrap_or_else(|| "-".into())
}

struct PlanPin {
    color: Color32,
}

impl SnarlPin for PlanPin {
    fn pin_rect(&self, x: f32, y0: f32, y1: f32, _size: f32) -> Rect {
        let y = f32::midpoint(y0, y1);
        Rect::from_center_size(pos2(x, y), Vec2::ZERO)
    }

    fn draw(
        self,
        _snarl_style: &SnarlStyle,
        _style: &egui::Style,
        _rect: Rect,
        _painter: &egui::Painter,
    ) -> PinWireInfo {
        PinWireInfo {
            color: self.color,
            style: WireStyle::Bezier3,
        }
    }
}

struct PlanViewer {
    tokens: Tokens,
    toggle_collapse: Option<i64>,
    fit: Option<TSTransform>,
    viewport: Rect,
    last_viewport: Option<Rect>,
}

impl Default for PlanViewer {
    fn default() -> Self {
        Self {
            tokens: Tokens::default(),
            toggle_collapse: None,
            fit: None,
            viewport: Rect::NOTHING,
            last_viewport: None,
        }
    }
}

impl SnarlViewer<PlanNode> for PlanViewer {
    fn title(&mut self, node: &PlanNode) -> String {
        node.operation.clone()
    }

    fn inputs(&mut self, _node: &PlanNode) -> usize {
        1
    }

    fn outputs(&mut self, _node: &PlanNode) -> usize {
        1
    }

    #[allow(refining_impl_trait)]
    fn show_input(
        &mut self,
        _pin: &InPin,
        _ui: &mut egui::Ui,
        _snarl: &mut Snarl<PlanNode>,
    ) -> PlanPin {
        PlanPin {
            color: self.tokens.border.strong,
        }
    }

    #[allow(refining_impl_trait)]
    fn show_output(
        &mut self,
        _pin: &OutPin,
        _ui: &mut egui::Ui,
        _snarl: &mut Snarl<PlanNode>,
    ) -> PlanPin {
        PlanPin {
            color: self.tokens.border.strong,
        }
    }

    fn node_frame(
        &mut self,
        _default: Frame,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        snarl: &Snarl<PlanNode>,
    ) -> Frame {
        let data = &snarl[node];
        let tokens = &self.tokens;
        let base_border = if data.selected || data.matched {
            tokens.accent.default
        } else if !data.warnings.is_empty() {
            tokens.status.warning
        } else if data.parallel {
            mix_color(tokens.border.default, tokens.accent.default, 0.55)
        } else {
            tokens.border.default
        };
        let width = if data.selected {
            2.0
        } else if data.matched || !data.warnings.is_empty() || data.parallel {
            1.4
        } else {
            1.0
        };
        let dimmed = data.dimmed && !data.selected;
        let stroke_color = if dimmed {
            mix_color(base_border, tokens.surface.canvas, 0.55)
        } else {
            base_border
        };
        let fill = if dimmed {
            mix_color(tokens.surface.raised, tokens.surface.canvas, 0.55)
        } else {
            tokens.surface.raised
        };
        Frame::new()
            .fill(fill)
            .stroke(Stroke::new(width, stroke_color))
            .corner_radius(8)
            .inner_margin(Margin::same(0))
    }

    fn header_frame(
        &mut self,
        _default: Frame,
        _node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        _snarl: &Snarl<PlanNode>,
    ) -> Frame {
        Frame::new()
            .fill(Color32::TRANSPARENT)
            .inner_margin(Margin {
                left: 10,
                right: 10,
                top: 6,
                bottom: 3,
            })
    }

    fn has_body(&mut self, _node: &PlanNode) -> bool {
        true
    }

    fn show_header(
        &mut self,
        node_id: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut egui::Ui,
        snarl: &mut Snarl<PlanNode>,
    ) {
        let node = snarl[node_id].clone();
        let tokens = self.tokens.clone();
        let (rect, response) = ui.allocate_exact_size(
            vec2(GRAPH_CARD_WIDTH, 18.0),
            Sense::click(),
        );
        let hover_text = if node.warnings.is_empty() {
            node.detail.clone()
        } else {
            format!("{}\n{}", node.detail, node.warnings.join("、"))
        };
        let response = response.on_hover_text(hover_text);
        let painter = ui.painter().clone();
        if node.parallel {
            let stripe_color = if node.dimmed && !node.selected {
                mix_color(tokens.accent.default, tokens.surface.raised, 0.55)
            } else {
                tokens.accent.default
            };
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(rect.left() - 10.0, rect.top()),
                    pos2(rect.left() - 7.0, rect.bottom() + 5.0),
                ),
                2.0,
                stripe_color,
            );
        }
        let mut x = rect.left();

        let code = operation_chip(&node.operation);
        let color = chip_color(code, &tokens);
        let chip_rect = Rect::from_min_size(pos2(x, rect.center().y - 8.0), vec2(34.0, 16.0));
        painter.rect_filled(
            chip_rect,
            4.0,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 34),
        );
        let chip_galley = painter.layout_no_wrap(
            code.to_string(),
            FontId::new(9.0, FontFamily::Proportional),
            color,
        );
        painter.galley(
            pos2(
                chip_rect.center().x - chip_galley.size().x / 2.0,
                chip_rect.center().y - chip_galley.size().y / 2.0,
            ),
            chip_galley,
            color,
        );
        x += 34.0 + 6.0;

        let badge_font = FontId::new(9.5, FontFamily::Proportional);
        let parallel = node.parallel.then(|| {
            painter.layout_no_wrap("并行".to_string(), badge_font.clone(), tokens.status.info)
        });
        let warning = (!node.warnings.is_empty()).then(|| {
            painter.layout_no_wrap("!".to_string(), badge_font, tokens.status.warning)
        });
        let badge_width = |galley: &std::sync::Arc<egui::Galley>| (galley.size().x + 10.0).max(18.0);
        let collapse_width = if node.has_children { 18.0 } else { 0.0 };
        let badges_width = parallel.as_ref().map_or(0.0, |galley| badge_width(galley) + 5.0)
            + warning.as_ref().map_or(0.0, |galley| badge_width(galley) + 5.0);
        let max_title_width = (rect.right() - x - collapse_width - badges_width - 2.0).max(12.0);
        let title_color = if node.dimmed && !node.selected {
            mix_color(tokens.text.strong, tokens.surface.raised, 0.55)
        } else {
            tokens.text.strong
        };
        let title_galley = layout_fit_galley(
            &painter,
            &node.operation,
            FontId::new(12.0, FontFamily::Proportional),
            title_color,
            max_title_width,
        );
        let title_width = title_galley.size().x;
        painter.galley(
            pos2(x, rect.center().y - title_galley.size().y / 2.0),
            title_galley,
            title_color,
        );
        x += title_width + 5.0;

        if let Some(galley) = parallel {
            let width = badge_width(&galley);
            let badge_rect = Rect::from_min_size(
                pos2(x, rect.center().y - 8.0),
                vec2(width, 16.0),
            );
            let color = tokens.status.info;
            painter.rect_filled(
                badge_rect,
                8.0,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 34),
            );
            painter.galley(
                pos2(
                    badge_rect.center().x - galley.size().x / 2.0,
                    badge_rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                color,
            );
            x += width + 5.0;
        }
        if let Some(galley) = warning {
            let width = badge_width(&galley);
            let badge_rect = Rect::from_min_size(
                pos2(x, rect.center().y - 8.0),
                vec2(width, 16.0),
            );
            let color = tokens.status.warning;
            painter.rect_filled(
                badge_rect,
                8.0,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 34),
            );
            painter.galley(
                pos2(
                    badge_rect.center().x - galley.size().x / 2.0,
                    badge_rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                color,
            );
            let _ = x;
        }

        let mut toggle = false;
        if node.has_children {
            let button_rect = Rect::from_min_size(
                pos2(rect.right() - 16.0, rect.center().y - 8.0),
                vec2(16.0, 16.0),
            );
            let button_response = ui
                .interact(
                    button_rect,
                    ui.scope_id().with(("plan-node-collapse", node.id)),
                    Sense::click(),
                )
                .on_hover_text(if node.collapsed {
                    "展开子树"
                } else {
                    "折叠子树"
                });
            let fill = if button_response.hovered() {
                tokens.surface.hover
            } else {
                tokens.surface.panel
            };
            painter.rect_filled(button_rect, 4.0, fill);
            painter.rect_stroke(
                button_rect,
                4.0,
                Stroke::new(1.0, tokens.border.default),
                egui::StrokeKind::Inside,
            );
            let label = if node.collapsed { "+" } else { "−" };
            let glyph = painter.layout_no_wrap(
                label.to_string(),
                FontId::new(11.0, FontFamily::Proportional),
                tokens.text.muted,
            );
            painter.galley(
                pos2(
                    button_rect.center().x - glyph.size().x / 2.0,
                    button_rect.center().y - glyph.size().y / 2.0,
                ),
                glyph,
                tokens.text.muted,
            );
            if button_response.clicked() {
                toggle = true;
            }
        }
        if toggle {
            self.toggle_collapse = Some(node.id);
        } else if response.clicked() {
            for node in snarl.nodes_mut() {
                node.selected = false;
            }
            snarl[node_id].selected = true;
        }
    }

    fn show_body(
        &mut self,
        node_id: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut egui::Ui,
        snarl: &mut Snarl<PlanNode>,
    ) {
        let node = snarl[node_id].clone();
        let tokens = self.tokens.clone();
        let (rect, response) = ui.allocate_exact_size(
            vec2(GRAPH_CARD_WIDTH, GRAPH_BODY_HEIGHT),
            Sense::click(),
        );
        let response = response.on_hover_text(&node.detail);
        let dim = node.dimmed && !node.selected;
        let blend = |color: Color32| -> Color32 {
            if dim {
                mix_color(color, tokens.surface.raised, 0.55)
            } else {
                color
            }
        };
        let painter = ui.painter();
        let content_left = rect.left() - 2.0;
        let content_right = rect.right() - 2.0;
        if node.parallel {
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(rect.left() - 12.0, rect.top()),
                    pos2(rect.left() - 9.0, rect.max.y),
                ),
                2.0,
                blend(tokens.accent.default),
            );
        }
        let object = node
            .object
            .clone()
            .or_else(|| node.logical_operation.clone())
            .unwrap_or_else(|| "—".to_string());
        painter.text(
            pos2(content_left, rect.top() + 5.0),
            Align2::LEFT_TOP,
            truncate_chars(&object, 36),
            FontId::new(10.5, FontFamily::Monospace),
            blend(tokens.text.muted),
        );
        let meta_y = rect.top() + 27.0;
        let mut x = content_left;
        if let Some(percent) = node.cost_percent {
            let text = format!("{:.0}%", percent.round());
            let color = blend(tokens.accent.default);
            let galley = painter.layout_no_wrap(text, FontId::new(11.0, FontFamily::Proportional), color);
            let width = galley.size().x;
            painter.galley(pos2(x, meta_y), galley, color);
            x += width + 10.0;
        }
        if let Some(rows) = node.rows {
            let text = format!("{} 行", format_row_count(rows));
            let color = blend(tokens.text.muted);
            let galley =
                painter.layout_no_wrap(text, FontId::new(10.5, FontFamily::Proportional), color);
            let width = galley.size().x;
            painter.galley(pos2(x, meta_y), galley, color);
            x += width + 10.0;
        }
        let _ = x;
        let depth_text = format!("L{}", node.depth);
        let depth_color = blend(tokens.text.muted);
        let depth_galley = painter.layout_no_wrap(
            depth_text,
            FontId::new(10.0, FontFamily::Monospace),
            depth_color,
        );
        let depth_x = content_right - depth_galley.size().x;
        painter.galley(pos2(depth_x, meta_y), depth_galley, depth_color);
        if response.clicked() {
            for node in snarl.nodes_mut() {
                node.selected = false;
            }
            snarl[node_id].selected = true;
        }
    }

    fn current_transform(&mut self, to_global: &mut TSTransform, _snarl: &mut Snarl<PlanNode>) {
        if let Some(fit) = self.fit.take() {
            *to_global = fit;
        } else if let Some(previous) = self.last_viewport {
            // Snarl stores an absolute screen-space transform. When the outer
            // plan list scrolls, move the graph layer with its viewport so the
            // diagram stays anchored inside its block.
            let delta = self.viewport.min - previous.min;
            if delta != Vec2::ZERO {
                to_global.translation += delta;
            }
        }
        self.last_viewport = Some(self.viewport);
    }

    fn connect(&mut self, _from: &OutPin, _to: &InPin, _snarl: &mut Snarl<PlanNode>) {}

    fn disconnect(&mut self, _from: &OutPin, _to: &InPin, _snarl: &mut Snarl<PlanNode>) {}

    fn drop_outputs(&mut self, _pin: &OutPin, _snarl: &mut Snarl<PlanNode>) {}

    fn drop_inputs(&mut self, _pin: &InPin, _snarl: &mut Snarl<PlanNode>) {}
}

#[cfg(test)]
mod tests;
