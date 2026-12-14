use std::collections::{HashMap, HashSet};

use craftdb_core::DbValue;
use egui_snarl::ui::{PinInfo, SnarlStyle, SnarlViewer, SnarlWidget};
use egui_snarl::{InPin, InPinId, NodeId, OutPin, OutPinId, Snarl};

#[derive(Clone, Debug)]
struct PlanNode {
    detail: String,
}

#[derive(Clone)]
struct PlanDef {
    id: i64,
    parent: i64,
    detail: String,
}

struct LayoutCtx<'a> {
    by_parent: &'a HashMap<i64, Vec<PlanDef>>,
    next_leaf: usize,
    count: usize,
    visited: HashSet<i64>,
    id_map: HashMap<i64, NodeId>,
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

        Self::from_defs(defs)
    }

    /// Builds a view from MySQL's `EXPLAIN FORMAT=JSON` output.
    pub fn from_mysql_json(text: &str) -> Result<Self, String> {
        let value: serde_json::Value = serde_json::from_str(text)
            .map_err(|error| format!("解析 EXPLAIN JSON 失败：{error}"))?;
        let Some(query_block) = value.get("query_block") else {
            return Err("EXPLAIN JSON 中没有 query_block".into());
        };
        let mut defs = Vec::new();
        let mut next_id = 1;
        let root = next_id;
        next_id += 1;
        defs.push(PlanDef {
            id: root,
            parent: 0,
            detail: mysql_query_block_detail(query_block),
        });
        collect_mysql_children(query_block, root, &mut defs, &mut next_id);
        Ok(Self::from_defs(defs))
    }

    /// Builds a view from MySQL's `EXPLAIN ANALYZE` text output.
    ///
    /// MySQL prints an indented tree (`-> node`, four spaces per level) with
    /// estimated and actual cost / rows / time on each line.
    pub fn from_mysql_analyze(text: &str) -> Result<Self, String> {
        let mut defs = Vec::new();
        let mut stack: Vec<(usize, i64)> = Vec::new();
        let mut next_id = 1;
        for line in text.lines() {
            let trimmed = line.trim_start();
            let Some(detail) = trimmed.strip_prefix("->") else {
                continue;
            };
            let indent: usize = line[..line.len() - trimmed.len()]
                .chars()
                .map(|character| if character == '\t' { 4 } else { 1 })
                .sum();
            let depth = indent / 4;
            while stack.last().is_some_and(|(level, _)| *level >= depth) {
                stack.pop();
            }
            let parent = stack.last().map(|(_, id)| *id).unwrap_or(0);
            let id = next_id;
            next_id += 1;
            defs.push(PlanDef {
                id,
                parent,
                detail: detail.trim().to_string(),
            });
            stack.push((depth, id));
        }
        if defs.is_empty() {
            return Err("EXPLAIN ANALYZE 没有返回计划节点".into());
        }
        Ok(Self::from_defs(defs))
    }

    /// Builds a view from SQL Server's `SET SHOWPLAN_XML ON` output.
    ///
    /// Only the `RelOp` hierarchy is needed, so a small tag scanner is used
    /// instead of pulling in an XML parser dependency. Actual plans also carry
    /// `RunTimeCountersPerThread` children, whose counters are appended to the
    /// owning node.
    pub fn from_mssql_showplan_xml(xml: &str) -> Result<Self, String> {
        let mut defs = Vec::new();
        let mut stack: Vec<i64> = Vec::new();
        let mut next_id = 1;
        let mut pos = 0;
        while let Some(offset) = xml[pos..].find('<') {
            let start = pos + offset;
            let Some(end_offset) = xml[start..].find('>') else {
                break;
            };
            let end = start + end_offset;
            let tag = &xml[start + 1..end];
            if tag.starts_with("/RelOp") {
                stack.pop();
            } else if tag.starts_with("RelOp")
                && tag[5..]
                    .chars()
                    .next()
                    .is_none_or(|next| next.is_whitespace() || next == '/')
            {
                let id = next_id;
                next_id += 1;
                let parent = stack.last().copied().unwrap_or(0);
                defs.push(PlanDef {
                    id,
                    parent,
                    detail: mssql_relop_detail(tag),
                });
                if !tag.trim_end().ends_with('/') {
                    stack.push(id);
                }
            } else if tag.starts_with("RunTimeCountersPerThread")
                && let Some(id) = stack.last()
                && let Some(def) = defs.iter_mut().find(|def| def.id == *id)
            {
                let mut actual = Vec::new();
                if let Some(rows) = xml_attr(tag, "ActualRows") {
                    actual.push(format!("actual rows: {rows}"));
                }
                if let Some(time) = xml_attr(tag, "ActualTotalTime") {
                    actual.push(format!("actual time: {time} ms"));
                }
                if let Some(executions) = xml_attr(tag, "ActualExecutions") {
                    actual.push(format!("executions: {executions}"));
                }
                if !actual.is_empty() {
                    def.detail.push('\n');
                    def.detail.push_str(&actual.join(" · "));
                }
            }
            pos = end + 1;
        }
        if defs.is_empty() {
            return Err("Showplan XML 中没有 RelOp 节点".into());
        }
        Ok(Self::from_defs(defs))
    }

    fn from_defs(defs: Vec<PlanDef>) -> Self {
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
        let viewer = PlanViewer;
        let mut layout = LayoutCtx {
            by_parent: &by_parent,
            next_leaf: 0,
            count: 0,
            visited: HashSet::new(),
            id_map: HashMap::new(),
        };
        for root in &roots {
            insert_subtree(&mut snarl, root, 0, &mut layout);
        }

        Self {
            snarl,
            viewer,
            node_count: layout.count,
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

fn mysql_query_block_detail(query_block: &serde_json::Value) -> String {
    let mut detail = "query_block".to_string();
    if let Some(select_id) = query_block
        .get("select_id")
        .and_then(|value| value.as_u64())
    {
        detail.push_str(&format!(" #{select_id}"));
    }
    if let Some(cost) = query_block
        .pointer("/cost_info/query_cost")
        .and_then(|value| value.as_str())
    {
        detail.push_str(&format!("\ncost: {cost}"));
    }
    detail
}

fn mysql_table_detail(table: &serde_json::Value) -> String {
    let mut title = "table".to_string();
    if let Some(name) = table.get("table_name").and_then(|value| value.as_str()) {
        title.push(' ');
        title.push_str(name);
    }
    let mut access = Vec::new();
    if let Some(value) = table.get("access_type").and_then(|value| value.as_str()) {
        access.push(format!("access: {value}"));
    }
    if let Some(value) = table.get("key").and_then(|value| value.as_str()) {
        access.push(format!("key: {value}"));
    }
    let mut stats = Vec::new();
    if let Some(value) = table
        .get("rows_examined_per_scan")
        .and_then(|value| value.as_u64())
    {
        stats.push(format!("rows: {value}"));
    }
    if let Some(value) = table
        .pointer("/cost_info/read_cost")
        .and_then(|value| value.as_str())
    {
        stats.push(format!("cost: {value}"));
    }
    if let Some(value) = table.get("filtered").and_then(|value| value.as_str()) {
        stats.push(format!("filtered: {value}%"));
    }
    [title, access.join(" · "), stats.join(" · ")]
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn collect_mysql_children(
    object: &serde_json::Value,
    parent: i64,
    defs: &mut Vec<PlanDef>,
    next_id: &mut i64,
) {
    for key in [
        "table",
        "ordering_operation",
        "grouping_operation",
        "duplicates_removal",
        "materialized_from_subquery",
        "union_result",
    ] {
        if let Some(value) = object.get(key) {
            let detail = if key == "table" {
                mysql_table_detail(value)
            } else {
                let mut detail = key.to_string();
                if value
                    .get("using_filesort")
                    .and_then(|value| value.as_bool())
                    == Some(true)
                {
                    detail.push_str("\nusing filesort");
                }
                if value
                    .get("using_temporary_table")
                    .and_then(|value| value.as_bool())
                    == Some(true)
                {
                    detail.push_str("\nusing temporary table");
                }
                detail
            };
            let id = *next_id;
            *next_id += 1;
            defs.push(PlanDef { id, parent, detail });
            collect_mysql_children(value, id, defs, next_id);
        }
    }

    if let Some(nested) = object.get("nested_loop").and_then(|value| value.as_array()) {
        for item in nested {
            collect_mysql_children(item, parent, defs, next_id);
        }
    }

    if let Some(query_block) = object.get("query_block") {
        let id = *next_id;
        *next_id += 1;
        defs.push(PlanDef {
            id,
            parent,
            detail: mysql_query_block_detail(query_block),
        });
        collect_mysql_children(query_block, id, defs, next_id);
    }

    for key in ["attached_subqueries", "query_specifications"] {
        if let Some(items) = object.get(key).and_then(|value| value.as_array()) {
            for item in items {
                collect_mysql_children(item, parent, defs, next_id);
            }
        }
    }
}

fn mssql_relop_detail(tag: &str) -> String {
    let physical = xml_attr(tag, "PhysicalOp").unwrap_or_else(|| "RelOp".into());
    let logical = xml_attr(tag, "LogicalOp");
    let mut lines = vec![match logical {
        Some(logical) if !logical.eq_ignore_ascii_case(&physical) => {
            format!("{physical}\nlogical: {logical}")
        }
        _ => physical,
    }];
    let mut stats = Vec::new();
    if let Some(rows) = xml_attr(tag, "EstimateRows") {
        stats.push(format!("rows: {rows}"));
    }
    if let Some(cost) = xml_attr(tag, "EstimatedTotalSubtreeCost") {
        stats.push(format!("cost: {cost}"));
    }
    if !stats.is_empty() {
        lines.push(stats.join(" · "));
    }
    lines.join("\n")
}

fn xml_attr(tag: &str, name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        if let Some(start) = tag.find(&needle) {
            let value_start = start + needle.len();
            if let Some(end) = tag[value_start..].find(quote) {
                return Some(
                    tag[value_start..value_start + end]
                        .replace("&quot;", "\"")
                        .replace("&apos;", "'")
                        .replace("&lt;", "<")
                        .replace("&gt;", ">")
                        .replace("&amp;", "&"),
                );
            }
        }
    }
    None
}

fn insert_subtree(
    snarl: &mut Snarl<PlanNode>,
    def: &PlanDef,
    depth: usize,
    layout: &mut LayoutCtx<'_>,
) -> Option<f32> {
    if !layout.visited.insert(def.id) {
        return None;
    }

    let children: Vec<PlanDef> = layout.by_parent.get(&def.id).cloned().unwrap_or_default();
    let mut child_centers = Vec::new();
    for child in &children {
        if let Some(center) = insert_subtree(snarl, child, depth + 1, layout) {
            child_centers.push(center);
        }
    }

    let center_y = 30.0 + depth as f32 * 155.0;
    let center_x = if child_centers.is_empty() {
        let x = 160.0 + layout.next_leaf as f32 * 320.0;
        layout.next_leaf += 1;
        x
    } else {
        (child_centers[0] + child_centers[child_centers.len() - 1]) / 2.0
    };

    let node = PlanNode {
        detail: def.detail.clone(),
    };
    let id = snarl.insert_node(egui::pos2(center_x - 140.0, center_y), node);
    layout.id_map.insert(def.id, id);
    layout.count += 1;

    for child in &children {
        if let Some(child_id) = layout.id_map.get(&child.id) {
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
    fn builds_nodes_from_mysql_json() {
        let json = r#"{
            "query_block": {
                "select_id": 1,
                "cost_info": { "query_cost": "1.20" },
                "nested_loop": [
                    { "table": {
                        "table_name": "users",
                        "access_type": "ALL",
                        "rows_examined_per_scan": 2,
                        "cost_info": { "read_cost": "0.25" }
                    }},
                    { "table": {
                        "table_name": "orders",
                        "access_type": "ref",
                        "key": "idx_user",
                        "rows_examined_per_scan": 1
                    }}
                ]
            }
        }"#;
        let view = PlanView::from_mysql_json(json).unwrap();
        assert_eq!(view.node_count, 3);
        assert_eq!(view.snarl.wires().count(), 2);
    }

    #[test]
    fn builds_nodes_from_mssql_showplan_xml() {
        let xml = r#"<?xml version="1.0"?>
        <ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan">
          <BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join"
                   EstimateRows="2" EstimatedTotalSubtreeCost="0.01">
              <RelOp NodeId="1" PhysicalOp="Clustered Index Scan"
                     LogicalOp="Clustered Index Scan" EstimateRows="2">
                <OutputList />
              </RelOp>
              <RelOp NodeId="2" PhysicalOp="Clustered Index Seek"
                     LogicalOp="Clustered Index Seek" EstimateRows="1" />
            </RelOp>
          </QueryPlan></StmtSimple></Statements></Batch></BatchSequence>
        </ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        assert_eq!(view.node_count, 3);
        assert_eq!(view.snarl.wires().count(), 2);
    }

    #[test]
    fn builds_nodes_from_mysql_explain_analyze() {
        let text = "-> Nested loop inner join  (cost=0.70 rows=1) (actual time=0.065..0.072 rows=1 loops=1)\n    -> Filter: (o.user_id = u.id)  (cost=0.35 rows=1) (actual time=0.020..0.025 rows=1 loops=1)\n        -> Table scan on o  (cost=0.35 rows=1) (actual time=0.012..0.020 rows=1 loops=1)\n    -> Single-row index lookup on u using PRIMARY (id=o.user_id)  (cost=0.35 rows=1) (actual time=0.010..0.011 rows=1 loops=1)\n";
        let view = PlanView::from_mysql_analyze(text).unwrap();
        assert_eq!(view.node_count, 4);
        assert_eq!(view.snarl.wires().count(), 3);
        let details: Vec<String> = view.snarl.nodes().map(|node| node.detail.clone()).collect();
        assert!(details.iter().any(|detail| detail.starts_with("Nested loop")));
        assert!(
            details
                .iter()
                .any(|detail| detail.contains("actual time=0.010..0.011"))
        );
    }

    #[test]
    fn adds_actual_counters_to_mssql_nodes() {
        let xml = r#"<?xml version="1.0"?>
        <ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan">
          <BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                   EstimateRows="2" EstimatedTotalSubtreeCost="0.01">
              <RunTimeInformation>
                <RunTimeCountersPerThread Thread="0" ActualRows="2" ActualExecutions="1"
                                          ActualTotalTime="0.04" />
              </RunTimeInformation>
            </RelOp>
          </QueryPlan></StmtSimple></Statements></Batch></BatchSequence>
        </ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        let detail = view.snarl.nodes().next().unwrap().detail.clone();
        assert!(detail.contains("actual rows: 2"));
        assert!(detail.contains("actual time: 0.04 ms"));
    }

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
        assert_eq!(view.snarl.wires().count(), 1);
    }
}
