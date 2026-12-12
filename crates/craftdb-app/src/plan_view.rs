use std::collections::{HashMap, HashSet};

use craftdb_core::DbValue;
use egui_snarl::ui::{PinInfo, SnarlStyle, SnarlViewer, SnarlWidget};
use egui_snarl::{InPin, InPinId, NodeId, OutPin, OutPinId, Snarl};

#[derive(Clone, Debug)]
struct PlanNode {
    detail: String,
}

struct PlanDef {
    id: i64,
    parent: i64,
    detail: String,
}

pub struct PlanView {
    snarl: Snarl<PlanNode>,
    viewer: PlanViewer,
    node_count: usize,
}

impl PlanView {
    /// Builds a view from SQLite's `EXPLAIN QUERY PLAN` rows
    /// (`id, parent, notused, detail`).
    pub fn from_rows(rows: &[Vec<DbValue>]) -> Self {
        let mut defs = Vec::new();
        for row in rows {
            let Some(DbValue::Integer(id)) = row.first() else {
                continue;
            };
            let Some(DbValue::Integer(parent)) = row.get(1) else {
                continue;
            };
            let detail = match row.get(3) {
                Some(DbValue::Text(detail)) => detail.clone(),
                _ => match row.get(2) {
                    Some(DbValue::Text(detail)) => detail.clone(),
                    _ => "?".to_string(),
                },
            };
            defs.push(PlanDef {
                id: *id,
                parent: *parent,
                detail,
            });
        }

        let mut by_parent: HashMap<i64, Vec<PlanDef>> = HashMap::new();
        let ids: HashSet<i64> = defs.iter().map(|def| def.id).collect();
        let mut roots = Vec::new();
        for def in defs {
            if def.parent == 0 || !ids.contains(&def.parent) {
                roots.push(def);
            } else {
                by_parent.entry(def.parent).or_default().push(def);
            }
        }

        let mut snarl = Snarl::new();
        let viewer = PlanViewer::default();
        let mut next_leaf = 0usize;
        let mut count = 0usize;
        let mut visited = HashSet::new();
        let mut id_map = HashMap::new();
        for root in &roots {
            insert_subtree(
                &mut snarl,
                root,
                &by_parent,
                0,
                &mut next_leaf,
                &mut count,
                &mut visited,
                &mut id_map,
            );
        }

        Self {
            snarl,
            viewer,
            node_count: count,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.node_count == 0 {
            ui.weak("没有可显示的计划节点");
            return;
        }
        ui.horizontal(|ui| {
            ui.weak(format!("{} 个节点", self.node_count));
            ui.separator();
            ui.weak("滚轮缩放 / 拖拽空白平移");
        });
        ui.separator();
        SnarlWidget::new()
            .id_salt("explain-plan-graph")
            .style(SnarlStyle::new())
            .show(&mut self.snarl, &mut self.viewer, ui);
    }
}

fn insert_subtree(
    snarl: &mut Snarl<PlanNode>,
    def: &PlanDef,
    by_parent: &HashMap<i64, Vec<PlanDef>>,
    depth: usize,
    next_leaf: &mut usize,
    count: &mut usize,
    visited: &mut HashSet<i64>,
    id_map: &mut HashMap<i64, NodeId>,
) -> Option<f32> {
    if !visited.insert(def.id) {
        return None;
    }

    let mut children = Vec::new();
    let mut child_centers = Vec::new();
    if let Some(children_defs) = by_parent.get(&def.id) {
        for child in children_defs {
            children.push(child);
        }
    }
    for child in &children {
        if let Some(center) = insert_subtree(
            snarl,
            child,
            by_parent,
            depth + 1,
            next_leaf,
            count,
            visited,
            id_map,
        ) {
            child_centers.push(center);
        }
    }

    let center_y = 30.0 + depth as f32 * 155.0;
    let center_x = if child_centers.is_empty() {
        let x = 160.0 + *next_leaf as f32 * 320.0;
        *next_leaf += 1;
        x
    } else {
        (child_centers[0] + child_centers[child_centers.len() - 1]) / 2.0
    };

    let node = PlanNode {
        detail: def.detail.clone(),
    };
    let id = snarl.insert_node(egui::pos2(center_x - 140.0, center_y), node);
    id_map.insert(def.id, id);
    *count += 1;

    for child in &children {
        if let Some(child_id) = id_map.get(&child.id) {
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
    }

    Some(center_x)
}

#[derive(Default)]
struct PlanViewer;

impl SnarlViewer<PlanNode> for PlanViewer {
    fn title(&mut self, node: &PlanNode) -> String {
        let title: String = node.detail.chars().take(48).collect();
        if node.detail.chars().count() > 48 {
            format!("{title}…")
        } else {
            title
        }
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
    ) -> PinInfo {
        PinInfo::circle().with_fill(egui::Color32::from_rgb(90, 150, 220))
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
        _node: NodeId,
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
        node_id: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut egui::Ui,
        snarl: &mut Snarl<PlanNode>,
    ) {
        let detail = snarl[node_id].detail.clone();
        ui.set_min_width(250.0);
        ui.label(egui::RichText::new(detail).size(12.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_nodes_from_sqlite_rows() {
        let rows = vec![
            vec![
                DbValue::Integer(2),
                DbValue::Integer(0),
                DbValue::Integer(0),
                DbValue::Text("SCAN users".into()),
            ],
            vec![
                DbValue::Integer(6),
                DbValue::Integer(2),
                DbValue::Integer(0),
                DbValue::Text("SEARCH orders USING INDEX".into()),
            ],
        ];
        let view = PlanView::from_rows(&rows);
        assert_eq!(view.node_count, 2);
    }
}
