use eframe::egui;
use egui_snarl::ui::{PinInfo, SnarlStyle, SnarlViewer, SnarlWidget};
use egui_snarl::{InPin, InPinId, OutPin, OutPinId, Snarl};

#[derive(Clone, Debug)]
struct PlanNode {
    name: String,
    object: String,
    cost_percent: f64,
    rows: u64,
    parallel: Option<u32>,
    detail: String,
}

struct PlanDef {
    name: &'static str,
    object: &'static str,
    cost_percent: f64,
    rows: u64,
    parallel: Option<u32>,
    detail: &'static str,
    children: Vec<PlanDef>,
}

fn sample_plan() -> PlanDef {
    PlanDef {
        name: "SELECT",
        object: "",
        cost_percent: 100.0,
        rows: 37,
        parallel: None,
        detail: "最终 SELECT 结果集",
        children: vec![PlanDef {
            name: "Nested Loops",
            object: "Inner Join",
            cost_percent: 87.0,
            rows: 37,
            parallel: None,
            detail: "按 user_id 连接 users 与 orders",
            children: vec![
                PlanDef {
                    name: "Index Seek",
                    object: "users.PK_users",
                    cost_percent: 12.0,
                    rows: 37,
                    parallel: None,
                    detail: "Seek Keys: status = 'active'",
                    children: vec![],
                },
                PlanDef {
                    name: "Clustered Index Scan",
                    object: "orders.PK_orders",
                    cost_percent: 61.0,
                    rows: 120_000,
                    parallel: Some(4),
                    detail: "扫描 orders 并按 user_id 关联",
                    children: vec![PlanDef {
                        name: "Table Spool",
                        object: "Eager Spool",
                        cost_percent: 14.0,
                        rows: 120_000,
                        parallel: None,
                        detail: "为 Nested Loops 缓存内表",
                        children: vec![],
                    }],
                },
            ],
        }],
    }
}

pub struct PlanPane {
    snarl: Snarl<PlanNode>,
    viewer: PlanViewer,
    node_count: usize,
}

impl PlanPane {
    pub fn new() -> Self {
        let mut pane = Self {
            snarl: Snarl::new(),
            viewer: PlanViewer::default(),
            node_count: 0,
        };
        pane.rebuild();
        pane
    }

    pub fn node_count(&self) -> usize {
        self.node_count
    }

    fn rebuild(&mut self) {
        self.snarl = Snarl::new();
        self.viewer = PlanViewer::default();
        let def = sample_plan();
        let mut next_leaf = 0usize;
        let mut count = 0usize;
        insert_plan(&mut self.snarl, &def, 0, &mut next_leaf, &mut count);
        self.node_count = count;
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("执行计划（模拟 Showplan 树）");
            ui.separator();
            if ui.button("重新布局").clicked() {
                self.rebuild();
            }
            ui.label(format!("{} 个节点", self.node_count));
            ui.separator();
            ui.label("滚轮缩放 / 拖拽空白平移；点击节点查看属性");
        });
        ui.separator();

        let height = ui.available_height();
        ui.horizontal(|ui| {
            let graph_width = (ui.available_width() - 300.0).max(320.0);
            ui.allocate_ui_with_layout(
                egui::vec2(graph_width, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    SnarlWidget::new()
                        .id_salt("spike-plan-graph")
                        .style(SnarlStyle::new())
                        .show(&mut self.snarl, &mut self.viewer, ui);
                },
            );

            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.set_min_width(270.0);
                ui.heading("节点属性");
                ui.separator();
                if let Some(node) = &self.viewer.selected {
                    property(ui, "操作符", &node.name);
                    if !node.object.is_empty() {
                        property(ui, "对象", &node.object);
                    }
                    property(ui, "估计成本", &format!("{:.1}%", node.cost_percent));
                    property(ui, "估计行数", &format_number(node.rows));
                    if let Some(dop) = node.parallel {
                        property(ui, "并行度", &dop.to_string());
                    }
                    ui.separator();
                    ui.label(&node.detail);
                } else {
                    ui.label("点击左侧节点查看属性。");
                }
            });
        });
    }
}

fn property(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.weak(label);
        ui.strong(value);
    });
}

fn format_number(value: u64) -> String {
    let text = value.to_string();
    let mut out = String::new();
    for (index, character) in text.chars().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            out.push(',');
        }
        out.push(character);
    }
    out.chars().rev().collect()
}

fn insert_plan(
    snarl: &mut Snarl<PlanNode>,
    def: &PlanDef,
    depth: usize,
    next_leaf: &mut usize,
    count: &mut usize,
) -> (egui_snarl::NodeId, f32, f32) {
    let mut children = Vec::new();
    for child in &def.children {
        children.push(insert_plan(snarl, child, depth + 1, next_leaf, count));
    }

    let center_y = -10.0 + depth as f32 * 145.0;
    let center_x = if children.is_empty() {
        let x = 120.0 + *next_leaf as f32 * 260.0;
        *next_leaf += 1;
        x
    } else {
        let first = children[0].1;
        let last = children[children.len() - 1].1;
        (first + last) / 2.0
    };

    let node = PlanNode {
        name: def.name.to_string(),
        object: def.object.to_string(),
        cost_percent: def.cost_percent,
        rows: def.rows,
        parallel: def.parallel,
        detail: def.detail.to_string(),
    };
    let id = snarl.insert_node(egui::pos2(center_x - 110.0, center_y), node);
    *count += 1;

    for (child_id, _, _) in &children {
        snarl.connect(
            OutPinId {
                node: id,
                output: 0,
            },
            InPinId {
                node: *child_id,
                input: 0,
            },
        );
    }

    (id, center_x, center_y)
}

#[derive(Default)]
struct PlanViewer {
    selected: Option<PlanNode>,
}

impl SnarlViewer<PlanNode> for PlanViewer {
    fn title(&mut self, node: &PlanNode) -> String {
        node.name.clone()
    }

    fn inputs(&mut self, _node: &PlanNode) -> usize {
        1
    }

    #[allow(refining_impl_trait)]
    fn show_input(
        &mut self,
        _pin: &InPin,
        _ui: &mut egui::Ui,
        _snarl: &mut Snarl<PlanNode>,
    ) -> PinInfo {
        PinInfo::circle().with_fill(egui::Color32::from_rgb(90, 150, 220))
    }

    fn outputs(&mut self, _node: &PlanNode) -> usize {
        1
    }

    #[allow(refining_impl_trait)]
    fn show_output(
        &mut self,
        _pin: &OutPin,
        _ui: &mut egui::Ui,
        _snarl: &mut Snarl<PlanNode>,
    ) -> PinInfo {
        PinInfo::circle().with_fill(egui::Color32::from_rgb(120, 190, 140))
    }

    fn node_layout(
        &mut self,
        _default: egui_snarl::ui::NodeLayout,
        _node: egui_snarl::NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        _snarl: &Snarl<PlanNode>,
    ) -> egui_snarl::ui::NodeLayout {
        egui_snarl::ui::NodeLayout::sandwich()
    }

    fn has_body(&mut self, _node: &PlanNode) -> bool {
        true
    }

    fn show_body(
        &mut self,
        node_id: egui_snarl::NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut egui::Ui,
        snarl: &mut Snarl<PlanNode>,
    ) {
        let node = snarl[node_id].clone();
        ui.set_min_width(220.0);
        let body = ui.vertical(|ui| {
            if !node.object.is_empty() {
                ui.label(egui::RichText::new(&node.object).weak().size(12.0));
            }
            ui.add(
                egui::ProgressBar::new((node.cost_percent / 100.0) as f32)
                    .desired_width(190.0)
                    .text(format!("成本 {:.1}%", node.cost_percent)),
            );
            ui.horizontal(|ui| {
                ui.label(format!("估计 {} 行", format_number(node.rows)));
                if let Some(dop) = node.parallel {
                    ui.label(
                        egui::RichText::new(format!("并行 DOP {dop}"))
                            .small()
                            .color(egui::Color32::from_rgb(230, 180, 90)),
                    );
                }
            });
        });
        let response = ui.interact(
            body.response.rect,
            ui.scope_id().with(node_id),
            egui::Sense::click(),
        );
        if response.clicked() {
            self.selected = Some(node);
        }
    }
}
