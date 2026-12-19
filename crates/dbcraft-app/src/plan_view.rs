use std::collections::{HashMap, HashSet};

use dbcraft_core::DbValue;
use egui_snarl::ui::{PinInfo, SnarlStyle, SnarlViewer, SnarlWidget};
use egui_snarl::{InPin, InPinId, NodeId, OutPin, OutPinId, Snarl};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlanMode {
    #[default]
    Graph,
    Tree,
    Raw,
    Table,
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
    cost: Option<f64>,
    share: Option<f64>,
    matched: bool,
    dimmed: bool,
    selected: bool,
}

#[derive(Clone, Debug)]
struct PlanDef {
    id: i64,
    parent: i64,
    detail: String,
    cost: Option<f64>,
}

/// One entry from a SQL Server Showplan `<MissingIndexes>` section.
#[derive(Clone, Debug, PartialEq)]
pub struct MissingIndex {
    database: String,
    schema: String,
    table: String,
    equality: Vec<String>,
    inequality: Vec<String>,
    include: Vec<String>,
    impact: Option<f64>,
}

impl MissingIndex {
    /// Key columns: equality columns first (the optimizer's preferred order),
    /// then inequality columns.
    fn key_columns(&self) -> Vec<&str> {
        self.equality
            .iter()
            .chain(self.inequality.iter())
            .map(String::as_str)
            .collect()
    }

    fn index_name(&self) -> String {
        let mut name = format!(
            "IX_{}_{}_{}",
            self.schema,
            self.table,
            self.key_columns().join("_")
        );
        name = name
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || character == '_' {
                    character
                } else {
                    '_'
                }
            })
            .take(128)
            .collect();
        name
    }

    /// A ready-to-run `CREATE NONCLUSTERED INDEX` statement. Empty when the
    /// plan only names included columns, which cannot form an index key.
    pub fn create_sql(&self) -> String {
        let keys = self.key_columns();
        if keys.is_empty() {
            return String::new();
        }
        let mut sql = format!(
            "CREATE NONCLUSTERED INDEX {} ON {}.{}.{} ({})",
            mssql_quote(&self.index_name()),
            mssql_quote(&self.database),
            mssql_quote(&self.schema),
            mssql_quote(&self.table),
            keys.iter()
                .map(|column| mssql_quote(column))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if !self.include.is_empty() {
            sql.push_str(" INCLUDE (");
            sql.push_str(
                &self
                    .include
                    .iter()
                    .map(|column| mssql_quote(column))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            sql.push(')');
        }
        sql.push(';');
        sql
    }

    pub fn table_label(&self) -> String {
        format!("{}.{}.{}", self.database, self.schema, self.table)
    }

    pub fn impact(&self) -> Option<f64> {
        self.impact
    }
}

fn mssql_quote(identifier: &str) -> String {
    format!("[{}]", identifier.replace(']', "]]"))
}

impl PlanDef {
    fn new(id: i64, parent: i64, detail: String) -> Self {
        let cost = parse_cost(&detail);
        Self {
            id,
            parent,
            detail,
            cost,
        }
    }
}

struct LayoutCtx<'a> {
    by_parent: &'a HashMap<i64, Vec<PlanDef>>,
    next_leaf: usize,
    count: usize,
    visited: HashSet<i64>,
    id_map: HashMap<i64, NodeId>,
    total_cost: Option<f64>,
}

pub struct PlanView {
    snarl: Snarl<PlanNode>,
    viewer: PlanViewer,
    node_count: usize,
    mode: PlanMode,
    search: String,
    raw: String,
    defs: Vec<PlanDef>,
    roots: Vec<i64>,
    children: HashMap<i64, Vec<i64>>,
    total_cost: Option<f64>,
    selected: Option<i64>,
    notice: Option<String>,
    missing_indexes: Vec<MissingIndex>,
    comparison: Option<PlanComparison>,
    /// Plan-level attributes collected from Showplan (DOP, memory grant,
    /// compile / query time, wait stats).
    info: Vec<String>,
    /// Hides nodes whose cost is below this threshold in tree / table views
    /// and dims them in the graph.
    min_cost: f64,
    /// Default extension when saving the raw plan text.
    raw_extension: &'static str,
}

/// Lightweight copy of a plan used to diff the next plan against it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanSnapshot {
    nodes: Vec<SnapshotNode>,
    total_cost: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
struct SnapshotNode {
    key: String,
    title: String,
    cost: Option<f64>,
}

/// Difference between the current plan and the previous plan for the same tab.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanComparison {
    pub previous_total: Option<f64>,
    pub current_total: Option<f64>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub cost_changes: Vec<(String, f64, f64)>,
}

impl PlanComparison {
    pub fn is_unchanged(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.cost_changes.is_empty()
            && match (self.previous_total, self.current_total) {
                (Some(previous), Some(current)) => (previous - current).abs() < 1e-9,
                _ => true,
            }
    }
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
            defs.push(PlanDef::new(*id, *parent, detail));
        }
        let raw = defs
            .iter()
            .map(|def| format!("{} {}", def.id, def.detail))
            .collect::<Vec<_>>()
            .join("\n");
        Self::from_defs(defs, raw)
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
        defs.push(PlanDef::new(
            root,
            0,
            mysql_query_block_detail(query_block),
        ));
        collect_mysql_children(query_block, root, &mut defs, &mut next_id);
        let mut view = Self::from_defs(defs, text.to_string());
        view.raw_extension = "json";
        Ok(view)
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
            defs.push(PlanDef::new(id, parent, detail.trim().to_string()));
            stack.push((depth, id));
        }
        if defs.is_empty() {
            return Err("EXPLAIN ANALYZE 没有返回计划节点".into());
        }
        Ok(Self::from_defs(defs, text.to_string()))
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
        let mut info = Vec::new();
        let mut predicate_target: Option<i64> = None;
        let mut predicate_captured = false;
        let mut seek_target: Option<i64> = None;
        let mut seek_columns: Vec<String> = Vec::new();
        let mut seek_expressions: Vec<String> = Vec::new();
        let mut output_target: Option<i64> = None;
        let mut output_columns: Vec<String> = Vec::new();
        let mut pos = 0;
        while let Some(offset) = xml[pos..].find('<') {
            let start = pos + offset;
            let Some(end_offset) = xml[start..].find('>') else {
                break;
            };
            let end = start + end_offset;
            let tag = &xml[start + 1..end];
            let name = xml_tag_name(tag);
            let closing = tag.starts_with('/');
            if !closing && name == "QueryPlan" {
                if let Some(dop) = xml_attr(tag, "DegreeOfParallelism") {
                    info.push(format!("DOP: {dop}"));
                }
                if let Some(reason) = xml_attr(tag, "NonParallelPlanReason") {
                    info.push(format!("non-parallel: {reason}"));
                }
                let mut compile = Vec::new();
                if let Some(time) = xml_attr(tag, "CompileTime") {
                    compile.push(format!("compile {time} ms"));
                }
                if let Some(cpu) = xml_attr(tag, "CompileCPU") {
                    compile.push(format!("compile cpu {cpu} ms"));
                }
                if let Some(memory) = xml_attr(tag, "CompileMemory") {
                    compile.push(format!("compile memory {memory} KB"));
                }
                if !compile.is_empty() {
                    info.push(compile.join(" · "));
                }
            } else if !closing && name == "MemoryGrantInfo" {
                let mut parts = Vec::new();
                for (attribute, label) in [
                    ("GrantedMemory", "granted"),
                    ("SerialRequiredMemory", "required"),
                    ("SerialDesiredMemory", "desired"),
                    ("MaxUsedMemory", "max used"),
                ] {
                    if let Some(value) = xml_attr(tag, attribute) {
                        parts.push(format!("{label} {value} KB"));
                    }
                }
                if !parts.is_empty() {
                    info.push(format!("memory: {}", parts.join(" · ")));
                }
            } else if !closing && name == "QueryTimeStats" {
                let mut parts = Vec::new();
                if let Some(cpu) = xml_attr(tag, "CpuTime") {
                    parts.push(format!("cpu {cpu} ms"));
                }
                if let Some(elapsed) = xml_attr(tag, "ElapsedTime") {
                    parts.push(format!("elapsed {elapsed} ms"));
                }
                if !parts.is_empty() {
                    info.push(parts.join(" · "));
                }
            } else if !closing
                && name == "Wait"
                && let Some(wait_type) = xml_attr(tag, "WaitType")
            {
                let mut line = format!("wait: {wait_type}");
                if let Some(ms) = xml_attr(tag, "WaitTimeMs") {
                    line.push_str(&format!(" {ms} ms"));
                }
                if let Some(count) = xml_attr(tag, "WaitCount") {
                    line.push_str(&format!(" ×{count}"));
                }
                info.push(line);
            } else if name == "RelOp" {
                if closing {
                    stack.pop();
                } else {
                    let self_closing = tag.trim_end().ends_with('/');
                    let id = next_id;
                    next_id += 1;
                    let parent = stack.last().copied().unwrap_or(0);
                    defs.push(PlanDef::new(id, parent, mssql_relop_detail(tag)));
                    if !self_closing {
                        stack.push(id);
                    }
                }
            } else if !closing && name == "Object" {
                if let Some(id) = stack.last().copied()
                    && let Some(table) = xml_attr(tag, "Table")
                    && let Some(def) = defs.iter_mut().find(|def| def.id == id)
                    && !def.detail.contains("\nobject: ")
                {
                    let table = unquote_mssql(&table);
                    let schema = xml_attr(tag, "Schema")
                        .map(|schema| unquote_mssql(&schema))
                        .filter(|schema| !schema.is_empty());
                    let mut line = match schema {
                        Some(schema) => format!("\nobject: {schema}.{table}"),
                        None => format!("\nobject: {table}"),
                    };
                    if let Some(index) = xml_attr(tag, "Index")
                        .map(|index| unquote_mssql(&index))
                        .filter(|index| !index.is_empty())
                    {
                        line.push_str(" · index: ");
                        line.push_str(&index);
                    }
                    def.detail.push_str(&line);
                }
            } else if name == "RunTimeCountersPerThread" && !closing {
                let Some(id) = stack.last() else {
                    pos = end + 1;
                    continue;
                };
                if let Some(def) = defs.iter_mut().find(|def| def.id == *id) {
                    let mut actual = Vec::new();
                    if let Some(rows) = xml_attr(tag, "ActualRows") {
                        actual.push(format!("actual rows: {rows}"));
                    }
                    if let Some(rows) = xml_attr(tag, "ActualRowsRead") {
                        actual.push(format!("rows read: {rows}"));
                    }
                    if let Some(time) = xml_attr(tag, "ActualTotalTime")
                        .or_else(|| xml_attr(tag, "ActualElapsedms"))
                    {
                        actual.push(format!("actual time: {time} ms"));
                    }
                    if let Some(cpu) = xml_attr(tag, "ActualCPUms") {
                        actual.push(format!("cpu: {cpu} ms"));
                    }
                    if let Some(executions) = xml_attr(tag, "ActualExecutions") {
                        actual.push(format!("executions: {executions}"));
                    }
                    if let Some(reads) = xml_attr(tag, "ActualLogicalReads") {
                        actual.push(format!("logical reads: {reads}"));
                    }
                    if let Some(reads) = xml_attr(tag, "ActualPhysicalReads") {
                        actual.push(format!("physical reads: {reads}"));
                    }
                    if !actual.is_empty() {
                        def.detail.push('\n');
                        def.detail.push_str(&actual.join(" · "));
                    }
                }
            } else if name == "Predicate" {
                if closing {
                    predicate_target = None;
                    predicate_captured = false;
                } else {
                    predicate_target = if tag.trim_end().ends_with('/') {
                        None
                    } else {
                        stack.last().copied()
                    };
                    predicate_captured = false;
                }
            } else if !closing && name == "ScalarOperator" {
                if let Some(value) = xml_attr(tag, "ScalarString") {
                    if let Some(id) = predicate_target.filter(|_| !predicate_captured) {
                        if let Some(def) = defs.iter_mut().find(|def| def.id == id) {
                            def.detail.push_str("\npredicate: ");
                            def.detail.push_str(&value);
                        }
                        predicate_captured = true;
                    } else if seek_target.is_some() {
                        seek_expressions.push(value);
                    }
                }
            } else if name == "SeekPredicates" {
                if closing {
                    if let Some(id) = seek_target.take()
                        && let Some(def) = defs.iter_mut().find(|def| def.id == id)
                    {
                        let count = seek_columns.len().max(seek_expressions.len());
                        let mut parts = Vec::new();
                        for index in 0..count {
                            let column = seek_columns.get(index).cloned().unwrap_or_default();
                            let expression =
                                seek_expressions.get(index).cloned().unwrap_or_default();
                            if column.is_empty() && expression.is_empty() {
                                continue;
                            }
                            if expression.is_empty() {
                                parts.push(column);
                            } else if column.is_empty() {
                                parts.push(expression);
                            } else {
                                parts.push(format!("{column} = {expression}"));
                            }
                        }
                        if !parts.is_empty() {
                            def.detail.push_str("\nseek: ");
                            def.detail.push_str(&parts.join(" AND "));
                        }
                    }
                    seek_columns.clear();
                    seek_expressions.clear();
                } else {
                    seek_target = if tag.trim_end().ends_with('/') {
                        None
                    } else {
                        stack.last().copied()
                    };
                    seek_columns.clear();
                    seek_expressions.clear();
                }
            } else if name == "OutputList" {
                if closing {
                    if let Some(id) = output_target.take()
                        && let Some(def) = defs.iter_mut().find(|def| def.id == id)
                        && !output_columns.is_empty()
                    {
                        let shown = output_columns
                            .iter()
                            .take(12)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        let suffix = if output_columns.len() > 12 { " …" } else { "" };
                        def.detail.push_str("\noutput: ");
                        def.detail.push_str(&shown);
                        def.detail.push_str(suffix);
                    }
                    output_columns.clear();
                } else {
                    output_target = if tag.trim_end().ends_with('/') {
                        None
                    } else {
                        stack.last().copied()
                    };
                    output_columns.clear();
                }
            } else if !closing && name == "ColumnReference" {
                let current = stack.last().copied();
                if let Some(column) = xml_attr(tag, "Column") {
                    if seek_target.is_some_and(|target| current == Some(target))
                        && !seek_columns.contains(&column)
                    {
                        seek_columns.push(column.clone());
                    }
                    if output_target.is_some_and(|target| current == Some(target)) {
                        output_columns.push(column);
                    }
                }
            }
            pos = end + 1;
        }
        if defs.is_empty() {
            return Err("Showplan XML 中没有 RelOp 节点".into());
        }
        let mut view = Self::from_defs(defs, xml.to_string());
        view.missing_indexes = parse_missing_indexes(xml);
        view.info = info;
        view.raw_extension = "sqlplan";
        Ok(view)
    }

    /// Splits one or more concatenated Showplan XML documents into top-level
    /// `<StmtSimple>` statements. Nested statements inside
    /// `StoredProc/Statements` stay attached to the outer `EXEC` statement so a
    /// stored procedure call renders as one plan block.
    pub fn mssql_statement_plans(xml: &str) -> Vec<MssqlStatementPlan> {
        let fragments = mssql_top_level_statements(xml);
        if fragments.is_empty() {
            return vec![MssqlStatementPlan {
                statement_text: None,
                result: Self::from_mssql_showplan_xml(xml),
            }];
        }
        fragments
            .into_iter()
            .map(|(statement_text, fragment)| MssqlStatementPlan {
                statement_text: statement_text
                    .map(|text| text.trim().to_string())
                    .filter(|text| !text.is_empty()),
                result: Self::from_mssql_showplan_xml(&fragment),
            })
            .collect()
    }

    fn from_defs(defs: Vec<PlanDef>, raw: String) -> Self {
        let mut by_parent: HashMap<i64, Vec<PlanDef>> = HashMap::new();
        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        let ids: HashSet<i64> = defs.iter().map(|def| def.id).collect();
        let total_cost = defs
            .iter()
            .filter_map(|def| def.cost)
            .fold(None, |total: Option<f64>, cost| {
                Some(total.map_or(cost, |total| total.max(cost)))
            });
        let mut roots = Vec::new();
        for def in &defs {
            if def.parent == 0 || !ids.contains(&def.parent) {
                roots.push(def.id);
            } else {
                by_parent.entry(def.parent).or_default().push(def.clone());
                children.entry(def.parent).or_default().push(def.id);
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
            total_cost,
        };
        for root in &roots {
            if let Some(def) = defs.iter().find(|def| def.id == *root) {
                insert_subtree(&mut snarl, def, 0, &mut layout);
            }
        }

        Self {
            snarl,
            viewer,
            node_count: layout.count,
            mode: PlanMode::Graph,
            search: String::new(),
            raw,
            defs,
            roots,
            children,
            total_cost,
            selected: None,
            notice: None,
            missing_indexes: Vec::new(),
            comparison: None,
            info: Vec::new(),
            min_cost: 0.0,
            raw_extension: "txt",
        }
    }

    pub fn snapshot(&self) -> PlanSnapshot {
        PlanSnapshot {
            nodes: self
                .defs
                .iter()
                .map(|def| SnapshotNode {
                    key: node_key(&def.detail),
                    title: plan_title(&def.detail, 60),
                    cost: def.cost,
                })
                .collect(),
            total_cost: self.total_cost,
        }
    }

    pub fn compare(&self, previous: &PlanSnapshot) -> PlanComparison {
        let current = self.snapshot();
        let mut matched = vec![false; previous.nodes.len()];
        let mut added = Vec::new();
        let mut cost_changes = Vec::new();
        for node in &current.nodes {
            if let Some((index, previous_node)) = previous
                .nodes
                .iter()
                .enumerate()
                .find(|(index, candidate)| !matched[*index] && candidate.key == node.key)
            {
                matched[index] = true;
                if let (Some(before), Some(after)) = (previous_node.cost, node.cost)
                    && (before - after).abs() > 1e-9
                {
                    cost_changes.push((node.title.clone(), before, after));
                }
            } else {
                added.push(node.title.clone());
            }
        }
        let removed = previous
            .nodes
            .iter()
            .enumerate()
            .filter(|(index, _)| !matched[*index])
            .map(|(_, node)| node.title.clone())
            .collect();
        PlanComparison {
            previous_total: previous.total_cost,
            current_total: current.total_cost,
            added,
            removed,
            cost_changes,
        }
    }

    pub fn set_comparison(&mut self, comparison: Option<PlanComparison>) {
        self.comparison = comparison;
    }

    pub fn node_count(&self) -> usize {
        self.node_count
    }

    pub fn missing_indexes(&self) -> &[MissingIndex] {
        &self.missing_indexes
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
        self.show_selected_detail(ui);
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
        egui::CollapsingHeader::new("计划属性 / 等待")
            .id_salt("plan-info")
            .default_open(true)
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
    ) -> Option<String> {
        if indexes.is_empty() {
            return None;
        }
        let mut copy: Option<String> = None;
        egui::CollapsingHeader::new(format!("缺失索引建议 ({})", indexes.len()))
            .id_salt("plan-missing-indexes")
            .default_open(true)
            .show(ui, |ui| {
                ui.weak("来自优化器对当前语句的估算，仅供参考；创建前请确认索引名称与列顺序。");
                for index in indexes {
                    ui.horizontal(|ui| {
                        ui.strong(index.table_label());
                        if let Some(impact) = index.impact() {
                            ui.weak(format!("预计提升 {impact:.1}%"));
                        }
                        let sql = index.create_sql();
                        if sql.is_empty() {
                            ui.weak("仅有 INCLUDE 列，无法单独建索引");
                        } else {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("复制").clicked() {
                                        copy = Some(sql.clone());
                                    }
                                },
                            );
                        }
                    });
                    let sql = index.create_sql();
                    if !sql.is_empty() {
                        ui.add(
                            egui::Label::new(egui::RichText::new(sql).monospace().size(12.0))
                                .wrap()
                                .selectable(true),
                        );
                    }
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
        copy.map(|sql| {
            ui.ctx().copy_text(sql);
            "已复制缺失索引建议".to_string()
        })
    }

    fn show_body(&mut self, ui: &mut egui::Ui) {
        match self.mode {
            PlanMode::Graph => {
                ui.weak("滚轮缩放 / 拖拽空白平移；点击节点查看完整属性");
                SnarlWidget::new()
                    .id_salt("explain-plan-graph")
                    .style(SnarlStyle::new())
                    .show(&mut self.snarl, &mut self.viewer, ui);
                self.selected = self
                    .snarl
                    .nodes()
                    .find(|node| node.selected)
                    .map(|node| node.id);
            }
            PlanMode::Tree => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for root in self.roots.clone() {
                            self.show_tree_node(ui, root);
                        }
                    });
            }
            PlanMode::Raw => {
                let mut raw = self.raw.clone();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut raw)
                                .code_editor()
                                .desired_rows(24)
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                    });
            }
            PlanMode::Table => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("plan-node-table")
                            .striped(true)
                            .num_columns(5)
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
                                    let label = ui.selectable_label(
                                        self.selected == Some(def.id),
                                        plan_title(&def.detail, 56),
                                    );
                                    if label.clicked() {
                                        self.selected = Some(def.id);
                                    }
                                    ui.label(def.parent.to_string());
                                    ui.label(
                                        def.cost
                                            .map(|cost| format!("{cost:.4}"))
                                            .unwrap_or_else(|| "-".into()),
                                    );
                                    ui.label(
                                        self.share(def.cost)
                                            .map(|share| format!("{share:.1}%"))
                                            .unwrap_or_else(|| "-".into()),
                                    );
                                    ui.label(one_line(&def.detail)).on_hover_text(&def.detail);
                                    ui.end_row();
                                }
                            });
                    });
            }
        }
    }

    fn show_selected_detail(&self, ui: &mut egui::Ui) {
        if let Some(selected) = self.selected
            && let Some(def) = self.defs.iter().find(|def| def.id == selected)
        {
            ui.separator();
            ui.strong(format!("节点 {} 属性", def.id));
            ui.add(
                egui::Label::new(egui::RichText::new(&def.detail).monospace().size(12.0))
                    .wrap()
                    .selectable(true),
            );
            if let Some(cost) = def.cost {
                ui.weak(match self.share(Some(cost)) {
                    Some(share) => format!("代价 {cost:.4} · 占总代价 {share:.1}%"),
                    None => format!("代价 {cost:.4}"),
                });
            }
        }
    }

    /// Renders the plan tree as a standalone SVG document (dark background,
    /// one box per node, curved connectors).
    pub fn to_svg(&self) -> String {
        const NODE_WIDTH: f32 = 240.0;
        const NODE_HEIGHT: f32 = 58.0;

        let mut positions: HashMap<i64, (f32, f32)> = HashMap::new();
        let mut cursor_x = 20.0 + NODE_WIDTH / 2.0;
        let mut max_bottom = NODE_HEIGHT + 20.0;
        let mut visited = HashSet::new();
        for root in &self.roots {
            place_svg_node(
                *root,
                0,
                &self.children,
                &mut positions,
                &mut cursor_x,
                &mut max_bottom,
                &mut visited,
            );
        }
        let width = (cursor_x + NODE_WIDTH / 2.0).max(320.0);
        let height = max_bottom + 24.0;

        let mut svg = String::new();
        svg.push_str(&format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.0}\" height=\"{height:.0}\" viewBox=\"0 0 {width:.0} {height:.0}\">\n"
        ));
        svg.push_str("<rect width=\"100%\" height=\"100%\" fill=\"#1e1e1e\"/>\n");
        svg.push_str("<g font-family=\"Microsoft YaHei, Segoe UI, Arial, sans-serif\">\n");

        for (parent, children) in &self.children {
            let Some(&(parent_left, parent_top)) = positions.get(parent) else {
                continue;
            };
            let px = parent_left + NODE_WIDTH / 2.0;
            let py = parent_top + NODE_HEIGHT;
            for child in children {
                let Some(&(child_left, child_top)) = positions.get(child) else {
                    continue;
                };
                let cx = child_left + NODE_WIDTH / 2.0;
                svg.push_str(&format!(
                    "<path d=\"M {px:.1} {py:.1} C {px:.1} {:.1}, {cx:.1} {:.1}, {cx:.1} {child_top:.1}\" fill=\"none\" stroke=\"#6b7280\" stroke-width=\"1.5\"/>\n",
                    py + 22.0,
                    child_top - 22.0
                ));
            }
        }

        for def in &self.defs {
            let Some(&(left, top)) = positions.get(&def.id) else {
                continue;
            };
            let title = truncate_chars(&format!("{} · {}", def.id, plan_title(&def.detail, 60)), 34);
            let mut stats = def
                .detail
                .lines()
                .skip(1)
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            if let Some(cost) = def.cost {
                if !stats.is_empty() {
                    stats.push_str(" · ");
                }
                stats.push_str(&format!("{cost:.4}"));
                if let Some(share) = self.share(Some(cost)) {
                    stats.push_str(&format!(" ({share:.1}%)"));
                }
            }
            let stats = truncate_chars(&stats, 40);
            svg.push_str(&format!(
                "<rect x=\"{left:.1}\" y=\"{top:.1}\" width=\"{NODE_WIDTH:.0}\" height=\"{NODE_HEIGHT:.0}\" rx=\"6\" fill=\"#2b2d31\" stroke=\"#5b6472\"/>\n"
            ));
            svg.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#e5e7eb\" font-size=\"12\" font-weight=\"600\">{}</text>\n",
                left + 12.0,
                top + 23.0,
                xml_escape(&title)
            ));
            if !stats.is_empty() {
                svg.push_str(&format!(
                    "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#9ca3af\" font-size=\"11\">{}</text>\n",
                    left + 12.0,
                    top + 43.0,
                    xml_escape(&stats)
                ));
            }
        }
        svg.push_str("</g>\n</svg>\n");
        svg
    }

    fn share(&self, cost: Option<f64>) -> Option<f64> {
        let total = self.total_cost?;
        let cost = cost?;
        (total > 0.0).then(|| cost / total * 100.0)
    }

    fn apply_search(&mut self) {
        let needle = self.search.to_lowercase();
        let threshold = self.min_cost;
        for node in self.snarl.nodes_mut() {
            node.matched = !needle.is_empty() && node.detail.to_lowercase().contains(&needle);
            node.dimmed = threshold > 0.0
                && node.cost.is_none_or(|cost| cost < threshold);
        }
    }

    fn show_tree_node(&mut self, ui: &mut egui::Ui, id: i64) {
        if !self.tree_visible(id) {
            return;
        }
        let Some(def) = self.defs.iter().find(|def| def.id == id).cloned() else {
            return;
        };
        let children = self.children.get(&id).cloned().unwrap_or_default();
        if children.is_empty() {
            let label = ui.selectable_label(
                self.selected == Some(id),
                format!("{} · {}", def.id, plan_title(&def.detail, 90)),
            );
            if label.clicked() {
                self.selected = Some(id);
            }
            if !self.search.is_empty() && self.def_matches(&def) {
                ui.weak("  搜索命中");
            }
            return;
        }
        let response = egui::CollapsingHeader::new(format!(
            "{} · {}",
            def.id,
            plan_title(&def.detail, 90)
        ))
        .id_salt(("plan-tree", id))
        .default_open(true)
        .show(ui, |ui| {
            for child in children {
                self.show_tree_node(ui, child);
            }
        });
        if response.header_response.clicked() {
            self.selected = Some(id);
        }
    }

    fn tree_visible(&self, id: i64) -> bool {
        if self.search.is_empty() && self.min_cost <= 0.0 {
            return true;
        }
        self.def_matches_id(id)
            || self
                .children
                .get(&id)
                .is_some_and(|children| children.iter().any(|child| self.tree_visible(*child)))
    }

    fn def_matches(&self, def: &PlanDef) -> bool {
        let search_ok = self.search.is_empty()
            || def.detail.to_lowercase().contains(&self.search.to_lowercase());
        let cost_ok = self.min_cost <= 0.0
            || def.cost.is_some_and(|cost| cost >= self.min_cost);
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

#[allow(clippy::too_many_arguments)]
fn place_svg_node(
    id: i64,
    depth: usize,
    children: &HashMap<i64, Vec<i64>>,
    positions: &mut HashMap<i64, (f32, f32)>,
    cursor_x: &mut f32,
    max_bottom: &mut f32,
    visited: &mut HashSet<i64>,
) -> f32 {
    const NODE_WIDTH: f32 = 240.0;
    const NODE_HEIGHT: f32 = 58.0;
    const COLUMN_GAP: f32 = 36.0;
    const LEVEL_GAP: f32 = 46.0;
    if !visited.insert(id) {
        return positions
            .get(&id)
            .map(|(left, _)| left + NODE_WIDTH / 2.0)
            .unwrap_or(*cursor_x);
    }
    let mut centers = Vec::new();
    if let Some(kids) = children.get(&id) {
        for kid in kids {
            centers.push(place_svg_node(
                *kid,
                depth + 1,
                children,
                positions,
                cursor_x,
                max_bottom,
                visited,
            ));
        }
    }
    let center = if centers.is_empty() {
        let center = *cursor_x;
        *cursor_x += NODE_WIDTH + COLUMN_GAP;
        center
    } else {
        (centers[0] + centers[centers.len() - 1]) / 2.0
    };
    let top = 20.0 + depth as f32 * (NODE_HEIGHT + LEVEL_GAP);
    positions.insert(id, (center - NODE_WIDTH / 2.0, top));
    *max_bottom = max_bottom.max(top + NODE_HEIGHT);
    center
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

/// Node identity for plan comparison: the operation line without the appended
/// stats / actual-counter lines or `(cost=...)` suffix.
fn node_key(detail: &str) -> String {
    let line = detail.lines().next().unwrap_or("").trim();
    let lower = line.to_lowercase();
    let operation = match lower.find("(cost") {
        Some(position) => line[..position].trim_end(),
        None => line,
    };
    operation.to_lowercase()
}

fn one_line(detail: &str) -> String {
    detail
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn plan_title(detail: &str, limit: usize) -> String {
    let first = detail.lines().next().unwrap_or("");
    let title: String = first.chars().take(limit).collect();
    if first.chars().count() > limit {
        format!("{title}…")
    } else {
        title
    }
}

/// Reads the first `cost: 1.2` or `cost=1.2` marker in a node detail.
fn parse_cost(detail: &str) -> Option<f64> {
    let lower = detail.to_ascii_lowercase();
    for marker in ["cost: ", "cost="] {
        if let Some(position) = lower.find(marker) {
            let rest = &lower[position + marker.len()..];
            let number: String = rest
                .chars()
                .take_while(|character| {
                    character.is_ascii_digit()
                        || matches!(character, '.' | 'e' | '-' | '+')
                })
                .collect();
            if let Ok(value) = number.parse::<f64>() {
                return Some(value);
            }
        }
    }
    None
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
            defs.push(PlanDef::new(id, parent, detail));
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
        defs.push(PlanDef::new(
            id,
            parent,
            mysql_query_block_detail(query_block),
        ));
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
    if let Some(cpu) = xml_attr(tag, "EstimateCPU") {
        stats.push(format!("est cpu: {cpu}"));
    }
    if let Some(io) = xml_attr(tag, "EstimateIO") {
        stats.push(format!("est io: {io}"));
    }
    if xml_attr(tag, "Parallel").as_deref() == Some("1") {
        stats.push("parallel".into());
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
                return Some(unescape_xml_entities(
                    &tag[value_start..value_start + end],
                ));
            }
        }
    }
    None
}

/// Decodes XML character references in one pass. Showplan attributes often
/// contain numeric references such as `&#xa;` for leading newlines in
/// `StatementText`, and named entities such as `&lt;` for SQL predicates.
fn unescape_xml_entities(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index..];
        let Some(semicolon) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        let entity = &after[1..semicolon];
        let decoded = match entity {
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => entity[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32),
            _ => None,
        };
        if let Some(character) = decoded {
            out.push(character);
            rest = &after[semicolon + 1..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Lower-case element name of an opening or closing tag.
fn xml_tag_name(tag: &str) -> &str {
    tag.trim()
        .trim_start_matches('/')
        .split(|character: char| character.is_whitespace() || character == '/')
        .next()
        .unwrap_or("")
}

/// Strips the square brackets SQL Server puts around identifiers in Showplan
/// attributes (`Table="[users]"`) and unescapes doubled closing brackets.
fn unquote_mssql(value: &str) -> String {
    let trimmed = value.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(trimmed);
    inner.replace("]]", "]")
}

fn mssql_top_level_statements(xml: &str) -> Vec<(Option<String>, String)> {
    let mut fragments = Vec::new();
    let mut depth = 0usize;
    let mut current_start: Option<usize> = None;
    let mut current_text: Option<String> = None;
    let mut pos = 0usize;
    while let Some(offset) = xml[pos..].find('<') {
        let start = pos + offset;
        let Some(end_offset) = xml[start..].find('>') else {
            break;
        };
        let end = start + end_offset;
        let tag = &xml[start + 1..end];
        let trimmed = tag.trim_start();
        if trimmed.starts_with('?') || trimmed.starts_with('!') || trimmed.starts_with("--") {
            pos = end + 1;
            continue;
        }
        let closing = trimmed.starts_with('/');
        let name = xml_tag_name(tag);
        if name == "StmtSimple" {
            if closing {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0
                        && let Some(stmt_start) = current_start.take()
                    {
                        fragments.push((
                            current_text.take(),
                            xml[stmt_start..end + 1].to_string(),
                        ));
                    }
                }
            } else {
                let self_closing = tag.trim_end().ends_with('/');
                if depth == 0 {
                    current_start = Some(start);
                    current_text = xml_attr(tag, "StatementText");
                    if self_closing {
                        fragments.push((
                            current_text.take(),
                            xml[start..end + 1].to_string(),
                        ));
                        current_start = None;
                    } else {
                        depth = 1;
                    }
                } else if !self_closing {
                    depth += 1;
                }
            }
        }
        pos = end + 1;
    }
    if let Some(stmt_start) = current_start
        && stmt_start < xml.len()
    {
        fragments.push((current_text.take(), xml[stmt_start..].to_string()));
    }
    fragments
}

/// Parses the `<MissingIndexes>` section of a Showplan XML document.
///
/// Example:
/// `<MissingIndexGroup Impact="83.2"><MissingIndex Database="[db]" ...>`
/// `<ColumnGroup Usage="EQUALITY"><Column Name="[id]" .../></ColumnGroup>`.
fn parse_missing_indexes(xml: &str) -> Vec<MissingIndex> {
    #[derive(Clone, Copy)]
    enum Group {
        Equality,
        Inequality,
        Include,
    }

    let mut result = Vec::new();
    let mut current: Option<(MissingIndex, Option<Group>)> = None;
    let mut group_impact: Option<f64> = None;
    let mut pos = 0;
    while let Some(offset) = xml[pos..].find('<') {
        let start = pos + offset;
        let Some(end_offset) = xml[start..].find('>') else {
            break;
        };
        let end = start + end_offset;
        let tag = &xml[start + 1..end];
        let closing = tag.starts_with('/');
        match xml_tag_name(tag) {
            "MissingIndexGroup" => {
                if closing {
                    group_impact = None;
                } else {
                    group_impact = xml_attr(tag, "Impact").and_then(|value| value.parse().ok());
                }
            }
            "MissingIndex" if !closing => {
                current = Some((
                    MissingIndex {
                        database: xml_attr(tag, "Database")
                            .map(|value| unquote_mssql(&value))
                            .unwrap_or_default(),
                        schema: xml_attr(tag, "Schema")
                            .map(|value| unquote_mssql(&value))
                            .unwrap_or_default(),
                        table: xml_attr(tag, "Table")
                            .map(|value| unquote_mssql(&value))
                            .unwrap_or_default(),
                        equality: Vec::new(),
                        inequality: Vec::new(),
                        include: Vec::new(),
                        impact: group_impact,
                    },
                    None,
                ));
            }
            "MissingIndex" => {
                if let Some((index, _)) = current.take()
                    && !index.table.is_empty()
                    && !index.key_columns().is_empty()
                {
                    result.push(index);
                }
            }
            "ColumnGroup" => {
                if let Some((_, group)) = current.as_mut() {
                    let usage = if closing {
                        None
                    } else {
                        xml_attr(tag, "Usage")
                    };
                    *group = usage.and_then(|usage| match usage.to_ascii_uppercase().as_str() {
                        "EQUALITY" => Some(Group::Equality),
                        "INEQUALITY" => Some(Group::Inequality),
                        "INCLUDE" => Some(Group::Include),
                        _ => None,
                    });
                }
            }
            "Column" if !closing => {
                if let Some((index, Some(group))) = current.as_mut()
                    && let Some(name) = xml_attr(tag, "Name")
                {
                    let name = unquote_mssql(&name);
                    match group {
                        Group::Equality => index.equality.push(name),
                        Group::Inequality => index.inequality.push(name),
                        Group::Include => index.include.push(name),
                    }
                }
            }
            _ => {}
        }
        pos = end + 1;
    }
    if let Some((index, _)) = current.take()
        && !index.table.is_empty()
        && !index.key_columns().is_empty()
    {
        result.push(index);
    }
    result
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

    let share = layout
        .total_cost
        .filter(|total| *total > 0.0)
        .and_then(|total| def.cost.map(|cost| cost / total * 100.0));
    let node = PlanNode {
        id: def.id,
        detail: def.detail.clone(),
        cost: def.cost,
        share,
        matched: false,
        dimmed: false,
        selected: false,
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
        plan_title(&node.detail, 48)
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
        let (detail, share, matched, dimmed, selected) = {
            let node = &snarl[node_id];
            (
                node.detail.clone(),
                node.share,
                node.matched,
                node.dimmed,
                node.selected,
            )
        };
        ui.set_min_width(250.0);
        let detail = match share {
            Some(share) => format!("{detail}\n占比: {share:.1}%"),
            None => detail,
        };
        let mut text = egui::RichText::new(&detail).size(12.0);
        if matched {
            text = text.color(egui::Color32::from_rgb(120, 200, 255));
        } else if dimmed {
            text = text.weak();
        }
        if selected {
            text = text.strong();
        }
        let response = ui.add(egui::Label::new(text).selectable(false).sense(egui::Sense::click()));
        if response.clicked() {
            for node in snarl.nodes_mut() {
                node.selected = false;
            }
            snarl[node_id].selected = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_missing_index_suggestions() {
        let xml = r#"<?xml version="1.0"?>
        <ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan">
          <BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                   EstimateRows="2" EstimatedTotalSubtreeCost="0.01" />
            <MissingIndexes>
              <MissingIndexGroup Impact="87.25">
                <MissingIndex Database="[fanr]" Schema="[dbo]" Table="[orders]">
                  <ColumnGroup Usage="EQUALITY">
                    <Column Name="[user_id]" ColumnId="2" />
                    <Column Name="[state]" ColumnId="3" />
                  </ColumnGroup>
                  <ColumnGroup Usage="INEQUALITY">
                    <Column Name="[created_at]" ColumnId="4" />
                  </ColumnGroup>
                  <ColumnGroup Usage="INCLUDE">
                    <Column Name="[total]" ColumnId="5" />
                  </ColumnGroup>
                </MissingIndex>
              </MissingIndexGroup>
            </MissingIndexes>
          </QueryPlan></StmtSimple></Statements></Batch></BatchSequence>
        </ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        assert_eq!(view.missing_indexes.len(), 1);
        let index = &view.missing_indexes[0];
        assert_eq!(index.table_label(), "fanr.dbo.orders");
        assert_eq!(index.key_columns(), vec!["user_id", "state", "created_at"]);
        assert_eq!(index.include, vec!["total".to_string()]);
        assert_eq!(index.impact(), Some(87.25));
        assert_eq!(
            index.create_sql(),
            "CREATE NONCLUSTERED INDEX [IX_dbo_orders_user_id_state_created_at] ON [fanr].[dbo].[orders] ([user_id], [state], [created_at]) INCLUDE ([total]);"
        );
    }

    #[test]
    fn parses_multiple_showplan_documents_from_a_procedure() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
          <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                 EstimateRows="2" EstimatedTotalSubtreeCost="0.01" />
        </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>
        <ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
          <RelOp NodeId="0" PhysicalOp="Table Insert" LogicalOp="Insert"
                 EstimateRows="1" EstimatedTotalSubtreeCost="0.02" />
        </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        let details: Vec<String> = view
            .snarl
            .nodes()
            .map(|node| node.detail.clone())
            .collect();
        assert_eq!(details.len(), 2);
        assert!(details.iter().any(|detail| detail.contains("Clustered Index Scan")));
        assert!(details.iter().any(|detail| detail.contains("Table Insert")));
        assert_eq!(view.roots.len(), 2);
    }

    #[test]
    fn missing_index_without_key_columns_is_ignored() {
        let xml = r#"<ShowPlanXML><MissingIndexes>
            <MissingIndexGroup Impact="10">
              <MissingIndex Database="[db]" Schema="[dbo]" Table="[t]">
                <ColumnGroup Usage="INCLUDE"><Column Name="[x]" /></ColumnGroup>
              </MissingIndex>
            </MissingIndexGroup>
        </MissingIndexes></ShowPlanXML>"#;
        let mut view = PlanView::from_rows(&[vec![
            DbValue::Integer(1),
            DbValue::Integer(0),
            DbValue::Integer(0),
            DbValue::Text("SCAN t".into()),
        ]]);
        view.missing_indexes = parse_missing_indexes(xml);
        assert!(view.missing_indexes.is_empty());
    }

    #[test]
    fn exports_plan_as_svg_with_escaped_text() {
        let rows = vec![
            vec![
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Integer(0),
                DbValue::Text("SCAN users".into()),
            ],
            vec![
                DbValue::Integer(2),
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Text("SEARCH <orders> & \"x\" (cost=1.25)".into()),
            ],
        ];
        let view = PlanView::from_rows(&rows);
        let svg = view.to_svg();
        assert!(svg.starts_with("<?xml version=\"1.0\""));
        assert!(svg.contains("</svg>"));
        assert!(svg.contains("1 · SCAN users"));
        assert!(svg.contains("SEARCH &lt;orders&gt; &amp; &quot;x&quot;"));
        assert!(svg.contains("<path d=\"M "));
        assert!(svg.contains("1.2500"));
        assert_eq!(svg.matches("<rect x=").count(), 2);
    }

    #[test]
    fn reads_extra_mssql_actual_counters_and_estimates() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
          <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                 EstimateRows="10" EstimateCPU="0.001" EstimateIO="0.02"
                 EstimatedTotalSubtreeCost="0.021">
            <RunTimeInformation>
              <RunTimeCountersPerThread Thread="0" ActualRows="8" ActualRowsRead="9"
                                        ActualElapsedms="4" ActualCPUms="2" ActualExecutions="1"
                                        ActualLogicalReads="12" ActualPhysicalReads="3" />
            </RunTimeInformation>
          </RelOp>
        </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        let detail = &view.snarl.nodes().next().unwrap().detail;
        assert!(detail.contains("est cpu: 0.001"));
        assert!(detail.contains("est io: 0.02"));
        assert!(detail.contains("actual rows: 8"));
        assert!(detail.contains("rows read: 9"));
        assert!(detail.contains("actual time: 4 ms"));
        assert!(detail.contains("cpu: 2 ms"));
        assert!(detail.contains("logical reads: 12"));
        assert!(detail.contains("physical reads: 3"));
    }

    #[test]
    fn compares_a_plan_with_the_previous_snapshot() {
        let before = PlanView::from_rows(&[
            vec![
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Integer(0),
                DbValue::Text("SCAN users (cost=1.0)".into()),
            ],
            vec![
                DbValue::Integer(2),
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Text("SEARCH old_idx (cost=0.2)".into()),
            ],
        ]);
        let snapshot = before.snapshot();
        assert!(before.compare(&snapshot).is_unchanged());

        let mut after = PlanView::from_rows(&[
            vec![
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Integer(0),
                DbValue::Text("SCAN users (cost=1.5)".into()),
            ],
            vec![
                DbValue::Integer(2),
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Text("SEARCH new_idx (cost=0.1)".into()),
            ],
        ]);
        let comparison = after.compare(&snapshot);
        assert_eq!(comparison.previous_total, Some(1.0));
        assert_eq!(comparison.current_total, Some(1.5));
        assert_eq!(comparison.added, vec!["SEARCH new_idx (cost=0.1)".to_string()]);
        assert_eq!(
            comparison.removed,
            vec!["SEARCH old_idx (cost=0.2)".to_string()]
        );
        assert_eq!(
            comparison.cost_changes,
            vec![("SCAN users (cost=1.5)".to_string(), 1.0, 1.5)]
        );

        after.set_comparison(Some(comparison));
        assert!(after.comparison.is_some());
    }

    #[test]
    fn filters_nodes_by_cost_threshold() {
        let rows = vec![
            vec![
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Integer(0),
                DbValue::Text("SCAN users (cost=1.50)".into()),
            ],
            vec![
                DbValue::Integer(2),
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Text("SEARCH orders USING INDEX (cost=0.05)".into()),
            ],
        ];
        let mut view = PlanView::from_rows(&rows);
        view.min_cost = 0.5;
        view.apply_search();
        assert!(view.def_matches(&view.defs[0]));
        assert!(!view.def_matches(&view.defs[1]));
        assert!(!view.tree_visible(2));
        assert_eq!(view.snarl.nodes().filter(|node| node.dimmed).count(), 1);
        assert!(view.def_matches_id(1));
        view.min_cost = 0.0;
        view.apply_search();
        assert!(view.tree_visible(2));
        assert_eq!(view.snarl.nodes().filter(|node| node.dimmed).count(), 0);
    }

    #[test]
    fn parses_mssql_predicates_seeks_output_and_plan_info() {
        let xml = r#"<?xml version="1.0"?>
        <ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan">
          <BatchSequence><Batch><Statements><StmtSimple><QueryPlan DegreeOfParallelism="4"
              CompileTime="7" CompileCPU="5" CompileMemory="128">
            <MemoryGrantInfo SerialRequiredMemory="512" SerialDesiredMemory="1024"
                             GrantedMemory="2048" MaxUsedMemory="1536" />
            <QueryTimeStats CpuTime="3" ElapsedTime="8" />
            <RelOp NodeId="0" PhysicalOp="Clustered Index Seek"
                   LogicalOp="Clustered Index Seek" EstimateRows="1"
                   EstimatedTotalSubtreeCost="0.01">
              <OutputList>
                <ColumnReference Column="[id]" />
                <ColumnReference Column="[name]" />
              </OutputList>
              <SeekPredicates>
                <SeekPredicateNew>
                  <SeekKeys>
                    <Prefix ScanType="EQ">
                      <RangeColumns>
                        <ColumnReference Column="[id]" />
                      </RangeColumns>
                      <RangeExpressions>
                        <ScalarOperator ScalarString="(4)" />
                      </RangeExpressions>
                    </Prefix>
                  </SeekKeys>
                </SeekPredicateNew>
              </SeekPredicates>
              <Predicate>
                <ScalarOperator ScalarString="[status]=('active')">
                  <Identifier>status</Identifier>
                </ScalarOperator>
              </Predicate>
            </RelOp>
            <WaitStats>
              <Wait WaitType="SOS_SCHEDULER_YIELD" WaitTimeMs="12" WaitCount="3" />
            </WaitStats>
          </QueryPlan></StmtSimple></Statements></Batch></BatchSequence>
        </ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        let detail = &view.snarl.nodes().next().unwrap().detail;
        assert!(detail.contains("predicate: [status]=('active')"));
        assert!(detail.contains("seek: [id] = (4)"));
        assert!(detail.contains("output: [id], [name]"));
        assert!(view.info.iter().any(|line| line == "DOP: 4"));
        assert!(
            view.info
                .iter()
                .any(|line| line.contains("memory: granted 2048 KB"))
        );
        assert!(
            view.info
                .iter()
                .any(|line| line.contains("compile 7 ms"))
        );
        assert!(
            view.info
                .iter()
                .any(|line| line.contains("cpu 3 ms · elapsed 8 ms"))
        );
        assert!(
            view.info
                .iter()
                .any(|line| line.contains("wait: SOS_SCHEDULER_YIELD 12 ms ×3"))
        );
    }

    #[test]
    fn reads_mssql_relop_object_table_and_index() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
          <RelOp NodeId="0" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek"
                 EstimateRows="1" EstimatedTotalSubtreeCost="0.003">
            <IndexScan>
              <Object Database="[fanr]" Schema="[dbo]" Table="[users]"
                      Index="[PK_users]" IndexKind="Clustered" />
            </IndexScan>
          </RelOp>
        </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        let detail = &view.snarl.nodes().next().unwrap().detail;
        assert!(detail.contains("object: dbo.users · index: PK_users"));
    }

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
        assert_eq!(view.total_cost, Some(1.2));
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
    fn adds_actual_counters_to_mssql_nodes() {
        let xml = r#"<?xml version="1.0"?>
        <ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan">
          <BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                   EstimateRows="2" EstimatedTotalSubtreeCost="0.01" Parallel="1">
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
        assert!(detail.contains("parallel"));
    }

    #[test]
    fn builds_nodes_from_mysql_explain_analyze() {
        let text = "-> Nested loop inner join  (cost=0.70 rows=1) (actual time=0.065..0.072 rows=1 loops=1)\n    -> Filter: (o.user_id = u.id)  (cost=0.35 rows=1) (actual time=0.020..0.025 rows=1 loops=1)\n        -> Table scan on o  (cost=0.35 rows=1) (actual time=0.012..0.020 rows=1 loops=1)\n    -> Single-row index lookup on u using PRIMARY (id=o.user_id)  (cost=0.35 rows=1) (actual time=0.010..0.011 rows=1 loops=1)\n";
        let view = PlanView::from_mysql_analyze(text).unwrap();
        assert_eq!(view.node_count, 4);
        assert_eq!(view.snarl.wires().count(), 3);
        let details: Vec<String> = view.snarl.nodes().map(|node| node.detail.clone()).collect();
        assert!(
            details
                .iter()
                .any(|detail| detail.starts_with("Nested loop"))
        );
        assert!(
            details
                .iter()
                .any(|detail| detail.contains("actual time=0.010..0.011"))
        );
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

    #[test]
    fn parses_plan_cost_markers() {
        assert_eq!(parse_cost("scan\ncost: 0.2500"), Some(0.25));
        assert_eq!(parse_cost("Nested loop (cost=1.20 rows=1)"), Some(1.2));
        assert_eq!(parse_cost("SCAN users"), None);
    }

    #[test]
    fn search_marks_matching_nodes_and_filters_tree() {
        let rows = vec![
            vec![
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Integer(0),
                DbValue::Text("SCAN users".into()),
            ],
            vec![
                DbValue::Integer(2),
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Text("SEARCH orders USING INDEX".into()),
            ],
        ];
        let mut view = PlanView::from_rows(&rows);
        view.search = "orders".into();
        view.apply_search();
        assert!(view.tree_visible(1));
        assert!(view.tree_visible(2));
        assert!(view.snarl.nodes().any(|node| node.matched));
        view.search = "missing".into();
        view.apply_search();
        assert!(!view.tree_visible(1));
    }

    #[test]
    fn splits_mssql_batch_statements_without_semicolons() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple StatementText="SELECT TOP 1 * FROM sys.objects"><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                   EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
          </QueryPlan></StmtSimple>
          <StmtSimple StatementText="SELECT TOP 1 * FROM sys.tables"><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Table Scan" LogicalOp="Table Scan"
                   EstimateRows="2" EstimatedTotalSubtreeCost="0.02" />
          </QueryPlan></StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let parts = PlanView::mssql_statement_plans(xml);
        assert_eq!(parts.len(), 2, "each top-level StmtSimple must be one plan");
        assert_eq!(
            parts[0].statement_text.as_deref(),
            Some("SELECT TOP 1 * FROM sys.objects")
        );
        assert_eq!(
            parts[1].statement_text.as_deref(),
            Some("SELECT TOP 1 * FROM sys.tables")
        );
        let first = parts[0].result.as_ref().unwrap();
        let second = parts[1].result.as_ref().unwrap();
        assert_eq!(first.node_count(), 1);
        assert_eq!(second.node_count(), 1);
        let first_svg = first.to_svg();
        let second_svg = second.to_svg();
        assert!(first_svg.contains("Clustered Index Scan"));
        assert!(!first_svg.contains("Table Scan"));
        assert!(second_svg.contains("Table Scan"));
        assert!(!second_svg.contains("Clustered Index Scan"));
    }

    #[test]
    fn decodes_xml_entities_in_mssql_statement_text() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple StatementText="SELECT * FROM [dbo].[a]"><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
          </QueryPlan></StmtSimple>
          <StmtSimple StatementText="&#xa;SELECT * FROM [dbo].[b] WHERE x &lt; 1 AND y &gt; 0 AND z &amp; 1 = 1"><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.02" />
          </QueryPlan></StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let parts = PlanView::mssql_statement_plans(xml);
        assert_eq!(parts.len(), 2);
        assert_eq!(
            parts[0].statement_text.as_deref(),
            Some("SELECT * FROM [dbo].[a]")
        );
        assert_eq!(
            parts[1].statement_text.as_deref(),
            Some("SELECT * FROM [dbo].[b] WHERE x < 1 AND y > 0 AND z & 1 = 1")
        );
    }

    #[test]
    fn keeps_mssql_stored_procedure_inner_statements_in_one_plan() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple StatementText="EXEC dbo.p" StatementType="EXECUTE PROC">
            <StoredProc ProcName="dbo.p"><Statements>
              <StmtSimple StatementText="SELECT * FROM users"><QueryPlan>
                <RelOp NodeId="0" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek"
                       EstimateRows="1" EstimatedTotalSubtreeCost="0.003" />
              </QueryPlan></StmtSimple>
              <StmtSimple StatementText="UPDATE users SET name = 'x'"><QueryPlan>
                <RelOp NodeId="1" PhysicalOp="Clustered Index Update" LogicalOp="Update"
                       EstimateRows="1" EstimatedTotalSubtreeCost="0.005" />
              </QueryPlan></StmtSimple>
            </Statements></StoredProc>
          </StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let parts = PlanView::mssql_statement_plans(xml);
        assert_eq!(parts.len(), 1, "stored procedure inner statements stay grouped");
        assert_eq!(parts[0].statement_text.as_deref(), Some("EXEC dbo.p"));
        let view = parts[0].result.as_ref().unwrap();
        assert_eq!(view.node_count(), 2);
        assert_eq!(view.roots.len(), 2);
        let svg = view.to_svg();
        assert!(svg.contains("Clustered Index Seek"));
        assert!(svg.contains("Clustered Index Update"));
    }

    #[test]
    fn splits_multiple_mssql_showplan_documents() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple StatementText="SELECT 1 FROM a"><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
          </QueryPlan></StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>
        <ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple StatementText="SELECT 2 FROM b"><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Index Seek" EstimateRows="1" EstimatedTotalSubtreeCost="0.02" />
          </QueryPlan></StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let parts = PlanView::mssql_statement_plans(xml);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].statement_text.as_deref(), Some("SELECT 1 FROM a"));
        assert_eq!(parts[1].statement_text.as_deref(), Some("SELECT 2 FROM b"));
        assert!(parts[0].result.as_ref().unwrap().to_svg().contains("Table Scan"));
        assert!(parts[1].result.as_ref().unwrap().to_svg().contains("Index Seek"));
    }

    #[test]
    fn preserves_missing_indexes_on_split_batch_statements() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple StatementText="SELECT * FROM orders WHERE user_id = 1"><QueryPlan>
            <MissingIndexes><MissingIndexGroup Impact="88">
              <MissingIndex Database="[db]" Schema="[dbo]" Table="[orders]">
                <ColumnGroup Usage="EQUALITY"><Column Name="[user_id]" /></ColumnGroup>
              </MissingIndex>
            </MissingIndexGroup></MissingIndexes>
            <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
          </QueryPlan></StmtSimple>
          <StmtSimple StatementText="SELECT * FROM users WHERE email = 'a'"><QueryPlan>
            <MissingIndexes><MissingIndexGroup Impact="77">
              <MissingIndex Database="[db]" Schema="[dbo]" Table="[users]">
                <ColumnGroup Usage="EQUALITY"><Column Name="[email]" /></ColumnGroup>
              </MissingIndex>
            </MissingIndexGroup></MissingIndexes>
            <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.02" />
          </QueryPlan></StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let parts = PlanView::mssql_statement_plans(xml);
        assert_eq!(parts.len(), 2);
        let first = parts[0].result.as_ref().unwrap();
        let second = parts[1].result.as_ref().unwrap();
        assert_eq!(first.missing_indexes().len(), 1);
        assert_eq!(first.missing_indexes()[0].table_label(), "db.dbo.orders");
        assert_eq!(second.missing_indexes().len(), 1);
        assert_eq!(second.missing_indexes()[0].table_label(), "db.dbo.users");
    }
}
