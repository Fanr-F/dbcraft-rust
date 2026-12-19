use std::collections::{HashMap, HashSet};

use dbcraft_core::DbValue;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CostMode {
    Subtree,
    Operator,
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

#[derive(Clone, Debug)]
struct PlanDef {
    id: i64,
    parent: i64,
    detail: String,
    operation: String,
    logical_operation: Option<String>,
    object: Option<String>,
    estimated_rows: Option<f64>,
    actual_rows: Option<f64>,
    actual_time_ms: Option<f64>,
    cost: Option<f64>,
    cost_percent: Option<f64>,
    parallel: bool,
    warnings: Vec<String>,
    depth: usize,
    child_count: usize,
}

#[derive(Debug, Default)]
struct DetailAnalysis {
    operation: String,
    logical_operation: Option<String>,
    object: Option<String>,
    estimated_rows: Option<f64>,
    actual_rows: Option<f64>,
    actual_time_ms: Option<f64>,
    cost: Option<f64>,
    parallel: bool,
}

impl PlanDef {
    fn new(id: i64, parent: i64, detail: String) -> Self {
        let mut def = Self {
            id,
            parent,
            detail,
            operation: String::new(),
            logical_operation: None,
            object: None,
            estimated_rows: None,
            actual_rows: None,
            actual_time_ms: None,
            cost: None,
            cost_percent: None,
            parallel: false,
            warnings: Vec::new(),
            depth: 0,
            child_count: 0,
        };
        def.refresh_analysis();
        def
    }

    fn refresh_analysis(&mut self) {
        let analysis = analyze_detail(&self.detail);
        self.operation = analysis.operation;
        self.logical_operation = analysis.logical_operation;
        self.object = analysis.object;
        self.estimated_rows = analysis.estimated_rows;
        self.actual_rows = analysis.actual_rows;
        self.actual_time_ms = analysis.actual_time_ms;
        self.cost = analysis.cost;
        self.parallel = analysis.parallel;
    }

    fn effective_rows(&self) -> Option<f64> {
        self.actual_rows.or(self.estimated_rows)
    }

    fn matches_query(&self, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        self.detail.to_lowercase().contains(needle)
            || self
                .warnings
                .iter()
                .any(|warning| warning.to_lowercase().contains(needle))
    }
}

/// Structured data for the node-detail side panel.
#[derive(Clone, Debug)]
pub struct PlanNodeDetail {
    pub id: i64,
    pub operation: String,
    pub logical_operation: Option<String>,
    pub object: Option<String>,
    pub rows: Option<f64>,
    pub estimated_rows: Option<f64>,
    pub actual_rows: Option<f64>,
    pub cost: Option<f64>,
    pub cost_percent: Option<f64>,
    pub actual_time_ms: Option<f64>,
    pub parallel: bool,
    pub warnings: Vec<String>,
    pub fields: Vec<(String, String)>,
    pub raw_detail: String,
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

    /// Column groups shown under each missing-index suggestion.
    pub fn column_groups_text(&self) -> String {
        let mut parts = Vec::new();
        if !self.equality.is_empty() {
            parts.push(format!("EQUALITY: {}", self.equality.join(", ")));
        }
        if !self.inequality.is_empty() {
            parts.push(format!("INEQUALITY: {}", self.inequality.join(", ")));
        }
        if !self.include.is_empty() {
            parts.push(format!("INCLUDE: {}", self.include.join(", ")));
        }
        parts.join(" · ")
    }
}

fn mssql_quote(identifier: &str) -> String {
    format!("[{}]", identifier.replace(']', "]]"))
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
    /// Ordered summary chips shown under the plan toolbar.
    summary: Vec<(String, String)>,
    parallel: bool,
    degree_of_parallelism: Option<u32>,
    warnings_count: usize,
    /// Hides nodes whose cost percentage is below this threshold in tree /
    /// table views and dims them in the graph.
    min_cost: f64,
    collapsed_nodes: HashSet<i64>,
    tree_collapsed: HashSet<i64>,
    needs_fit: bool,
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
        Self::from_defs(defs, raw, CostMode::Subtree)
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
        let mut view = Self::from_defs(defs, text.to_string(), CostMode::Subtree);
        let mut summary = Vec::new();
        if let Some(cost) = query_block
            .pointer("/cost_info/query_cost")
            .and_then(|value| value.as_str())
        {
            summary.push(("查询代价".to_string(), cost.to_string()));
        }
        summary.extend(view.summary);
        view.summary = summary;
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
        let mut view = Self::from_defs(defs, text.to_string(), CostMode::Subtree);
        let mut summary = vec![("计划类型".to_string(), "EXPLAIN ANALYZE".to_string())];
        summary.extend(view.summary);
        view.summary = summary;
        Ok(view)
    }

    /// Builds a view from SQL Server's `SET SHOWPLAN_XML ON` output.
    ///
    /// Only the `RelOp` hierarchy is needed, so a small tag scanner is used
    /// instead of pulling in an XML parser dependency. Actual plans also carry
    /// `RunTimeCountersPerThread` children, whose counters are appended to the
    /// owning node.
    pub fn from_mssql_showplan_xml(xml: &str) -> Result<Self, String> {
        let mut defs: Vec<PlanDef> = Vec::new();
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
        let mut warning_target: Option<i64> = None;
        let mut statement_type: Option<String> = None;
        let mut statement_cost: Option<String> = None;
        let mut statement_rows: Option<String> = None;
        let mut stored_proc_name: Option<String> = None;
        let mut degree_of_parallelism: Option<u32> = None;
        let mut non_parallel_reason: Option<String> = None;
        let mut memory_granted: Option<String> = None;
        let mut memory_used: Option<String> = None;
        let mut elapsed_time: Option<String> = None;
        let mut cpu_time: Option<String> = None;
        let mut waits: Vec<String> = Vec::new();
        let mut stmt_depth = 0usize;
        let mut top_stmt_count = 0usize;
        let mut has_nested_stmt = false;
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
            if name == "StmtSimple" {
                if closing {
                    stmt_depth = stmt_depth.saturating_sub(1);
                } else {
                    let self_closing = tag.trim_end().ends_with('/');
                    if stmt_depth == 0 {
                        top_stmt_count += 1;
                        if statement_type.is_none() {
                            statement_type = xml_attr(tag, "StatementType");
                        }
                        if statement_cost.is_none() {
                            statement_cost = xml_attr(tag, "StatementSubTreeCost");
                        }
                        if statement_rows.is_none() {
                            statement_rows = xml_attr(tag, "StatementEstRows");
                        }
                    } else {
                        has_nested_stmt = true;
                    }
                    if !self_closing {
                        stmt_depth += 1;
                    }
                }
            } else if !closing && name == "StoredProc" {
                if stored_proc_name.is_none() {
                    stored_proc_name = xml_attr(tag, "ProcName")
                        .map(|value| unquote_mssql(&value))
                        .filter(|value| !value.is_empty());
                }
            } else if name == "Warnings" {
                let self_closing = tag.trim_end().ends_with('/');
                if !closing
                    && let Some(id) = stack.last().copied()
                    && let Some(def) = defs.iter_mut().find(|def| def.id == id)
                {
                    for attribute in [
                        "NoJoinPredicate",
                        "ColumnsWithNoStatistics",
                        "SpillToTempDb",
                        "PlanAffectingConvert",
                        "UnmatchedIndexes",
                        "Wait",
                    ] {
                        if xml_attr(tag, attribute)
                            .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
                            && let Some(label) = mssql_warning_label(attribute)
                        {
                            push_plan_warning(def, label);
                        }
                    }
                }
                warning_target = if closing || self_closing {
                    None
                } else {
                    stack.last().copied()
                };
            } else if let Some(id) = warning_target
                && !closing
                && let Some(label) = mssql_warning_label(name)
            {
                if let Some(def) = defs.iter_mut().find(|def| def.id == id) {
                    push_plan_warning(def, label);
                }
            } else if !closing && name == "QueryPlan" {
                if let Some(dop) = xml_attr(tag, "DegreeOfParallelism") {
                    info.push(format!("DOP: {dop}"));
                    if let Ok(value) = dop.parse::<u32>()
                        && value > 1
                    {
                        degree_of_parallelism =
                            Some(degree_of_parallelism.unwrap_or(0).max(value));
                    }
                }
                if let Some(reason) = xml_attr(tag, "NonParallelPlanReason") {
                    info.push(format!("non-parallel: {reason}"));
                    if non_parallel_reason.is_none() {
                        non_parallel_reason = Some(reason);
                    }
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
                if let Some(granted) = xml_attr(tag, "GrantedMemory") {
                    memory_granted.get_or_insert(granted);
                }
                if let Some(used) = xml_attr(tag, "MaxUsedMemory") {
                    memory_used.get_or_insert(used);
                }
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
                if let Some(elapsed) = xml_attr(tag, "ElapsedTime") {
                    elapsed_time.get_or_insert(elapsed);
                }
                if let Some(cpu) = xml_attr(tag, "CpuTime") {
                    cpu_time.get_or_insert(cpu);
                }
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
                let ms = xml_attr(tag, "WaitTimeMs");
                let count = xml_attr(tag, "WaitCount");
                let mut line = format!("wait: {wait_type}");
                let mut summary = wait_type.clone();
                if let Some(ms) = &ms {
                    line.push_str(&format!(" {ms} ms"));
                    summary.push_str(&format!(" {ms} ms"));
                }
                if let Some(count) = &count {
                    line.push_str(&format!(" ×{count}"));
                    summary.push_str(&format!(" ×{count}"));
                }
                info.push(line);
                waits.push(summary);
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
        if top_stmt_count == 1
            && !has_nested_stmt
            && let Some(operation) = statement_type
                .as_deref()
                .and_then(mssql_statement_root_operation)
        {
            let root_id = next_id;
            let mut root_detail = operation;
            let mut root_stats = Vec::new();
            if let Some(rows) = &statement_rows {
                root_stats.push(format!("rows: {rows}"));
            }
            if let Some(cost) = &statement_cost {
                root_stats.push(format!("cost: {cost}"));
            }
            if !root_stats.is_empty() {
                root_detail.push('\n');
                root_detail.push_str(&root_stats.join(" · "));
            }
            let root = PlanDef::new(root_id, 0, root_detail);
            for def in &mut defs {
                if def.parent == 0 {
                    def.parent = root_id;
                }
            }
            defs.insert(0, root);
        }
        let mut view = Self::from_defs(defs, xml.to_string(), CostMode::Operator);
        view.missing_indexes = parse_missing_indexes(xml);
        view.info = info;
        view.raw_extension = "sqlplan";
        view.degree_of_parallelism = degree_of_parallelism;
        let parallel_nodes = view.defs.iter().filter(|def| def.parallel).count();
        view.parallel = parallel_nodes > 0 || degree_of_parallelism.is_some_and(|dop| dop > 1);
        let mut summary = Vec::new();
        if let Some(value) = statement_type {
            summary.push(("语句类型".to_string(), value));
        }
        if let Some(value) = stored_proc_name {
            summary.push(("存储过程".to_string(), value));
        }
        if let Some(value) = statement_cost {
            summary.push(("总代价".to_string(), value));
        }
        if let Some(value) = statement_rows {
            summary.push(("估算行数".to_string(), value));
        }
        if view.warnings_count > 0 {
            summary.push(("警告".to_string(), view.warnings_count.to_string()));
        }
        if let Some(value) = elapsed_time {
            summary.push(("执行耗时".to_string(), format!("{value} ms")));
        }
        if let Some(value) = cpu_time {
            summary.push(("执行 CPU".to_string(), format!("{value} ms")));
        }
        if let Some(value) = memory_granted {
            summary.push(("内存授予".to_string(), format_kb_value(&value)));
        }
        if let Some(value) = memory_used {
            summary.push(("内存峰值".to_string(), format_kb_value(&value)));
        }
        if !waits.is_empty() {
            summary.push(("等待".to_string(), format_waits(&waits)));
        }
        summary.push((
            "并行计划".to_string(),
            if view.parallel { "是" } else { "否" }.to_string(),
        ));
        if let Some(dop) = view.degree_of_parallelism {
            summary.push(("并行度".to_string(), dop.to_string()));
        }
        if parallel_nodes > 0 {
            summary.push(("并行节点".to_string(), parallel_nodes.to_string()));
        }
        if !view.parallel
            && let Some(reason) = non_parallel_reason
        {
            summary.push(("未并行原因".to_string(), reason));
        }
        if !view.missing_indexes.is_empty() {
            summary.push(("缺失索引".to_string(), view.missing_indexes.len().to_string()));
        }
        if view.roots.len() == 1 {
            summary.push(("节点数".to_string(), view.node_count.to_string()));
        } else {
            summary.push(("计划数".to_string(), view.roots.len().to_string()));
        }
        view.summary = summary;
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

    fn from_defs(mut defs: Vec<PlanDef>, raw: String, cost_mode: CostMode) -> Self {
        for def in &mut defs {
            def.refresh_analysis();
        }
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
                children.entry(def.parent).or_default().push(def.id);
            }
        }
        let mut depths: HashMap<i64, usize> = HashMap::new();
        let mut pending: Vec<(i64, usize)> = roots.iter().map(|id| (*id, 0)).collect();
        while let Some((id, depth)) = pending.pop() {
            if depths.contains_key(&id) {
                continue;
            }
            depths.insert(id, depth);
            if let Some(kids) = children.get(&id) {
                for kid in kids.iter().rev() {
                    pending.push((*kid, depth + 1));
                }
            }
        }
        for def in &mut defs {
            def.depth = depths.get(&def.id).copied().unwrap_or(0);
            def.child_count = children.get(&def.id).map_or(0, Vec::len);
        }
        assign_cost_percent(&mut defs, &roots, &children, cost_mode);
        let collapsed_nodes: HashSet<i64> = if defs.len() > 1000 {
            defs.iter()
                .filter(|def| def.depth >= 3 && def.child_count > 0)
                .map(|def| def.id)
                .collect()
        } else {
            HashSet::new()
        };
        let snarl = build_snarl(&defs, &roots, &children, &collapsed_nodes, None);
        let warnings_count = defs.iter().map(|def| def.warnings.len()).sum();
        let parallel = defs.iter().any(|def| def.parallel);
        let node_count = defs.len();
        let summary = if roots.len() > 1 {
            vec![("计划数".to_string(), roots.len().to_string())]
        } else {
            vec![("节点数".to_string(), node_count.to_string())]
        };

        Self {
            snarl,
            viewer: PlanViewer::default(),
            node_count,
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
            summary,
            parallel,
            degree_of_parallelism: None,
            warnings_count,
            min_cost: 0.0,
            collapsed_nodes,
            tree_collapsed: HashSet::new(),
            needs_fit: true,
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

    pub fn summary_items(&self) -> &[(String, String)] {
        &self.summary
    }

    pub fn parallel(&self) -> bool {
        self.parallel
    }

    pub fn degree_of_parallelism(&self) -> Option<u32> {
        self.degree_of_parallelism
    }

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

    pub fn select_node(&mut self, id: i64) {
        self.selected = Some(id);
        for node in self.snarl.nodes_mut() {
            node.selected = node.id == id;
        }
    }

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

fn mssql_statement_root_operation(statement_type: &str) -> Option<String> {
    let trimmed = statement_type.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    // EXEC / stored-procedure batches already contain their internal statements;
    // keep those as one plan block without an extra wrapper root.
    if upper.starts_with("EXEC") {
        return None;
    }
    Some(upper)
}

fn mssql_warning_label(name: &str) -> Option<&'static str> {
    match name {
        "NoJoinPredicate" => Some("无连接谓词"),
        "ColumnsWithNoStatistics" => Some("统计信息缺失"),
        "SpillToTempDb" => Some("溢出到 tempdb"),
        "PlanAffectingConvert" => Some("隐式转换影响计划"),
        "UnmatchedIndexes" => Some("索引未匹配"),
        "Wait" => Some("等待"),
        _ => None,
    }
}

fn push_plan_warning(def: &mut PlanDef, label: &str) {
    if !def.warnings.iter().any(|warning| warning == label) {
        def.warnings.push(label.to_string());
    }
}

fn format_kb_value(value: &str) -> String {
    let Ok(kb) = value.trim().parse::<f64>() else {
        return format!("{value} KB");
    };
    if kb >= 1024.0 * 1024.0 {
        format!("{:.1} GB", kb / 1024.0 / 1024.0)
    } else if kb >= 1024.0 {
        format!("{:.1} MB", kb / 1024.0)
    } else {
        format!("{kb:.0} KB")
    }
}

fn format_waits(waits: &[String]) -> String {
    let shown = waits.iter().take(3).cloned().collect::<Vec<_>>().join("，");
    if waits.len() > 3 {
        format!("{shown} 等 {} 项", waits.len())
    } else {
        shown
    }
}

pub fn format_row_count(value: f64) -> String {
    if !value.is_finite() {
        return String::new();
    }
    if value >= 1_000_000.0 {
        return format!("{:.1}M", value / 1_000_000.0);
    }
    if value >= 10_000.0 {
        return format!("{:.1}K", value / 1000.0);
    }
    format_with_commas(value.round().max(0.0) as u64)
}

fn format_with_commas(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(character);
    }
    out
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

fn strip_metric_suffix(line: &str) -> &str {
    let trimmed = line.trim();
    if let Some(position) = trimmed.find(" (cost=") {
        trimmed[..position].trim()
    } else {
        trimmed
    }
}

fn value_after<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let position = text.find(marker)?;
    Some(&text[position + marker.len()..])
}

fn leading_number(text: &str) -> Option<f64> {
    let trimmed = text.trim_start();
    let number: String = trimmed
        .chars()
        .take_while(|character| {
            character.is_ascii_digit() || matches!(character, '.' | '-' | '+' | 'e' | 'E')
        })
        .collect();
    if number.is_empty() {
        None
    } else {
        number.parse().ok()
    }
}

fn analyze_detail(detail: &str) -> DetailAnalysis {
    let lines: Vec<&str> = detail
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let first_line = lines.first().copied().unwrap_or("");
    let mut analysis = DetailAnalysis {
        operation: strip_metric_suffix(first_line).to_string(),
        cost: parse_cost(detail),
        ..Default::default()
    };
    let table_object = analysis
        .operation
        .strip_prefix("table ")
        .map(|rest| rest.trim().to_string());
    if let Some(object) = table_object {
        analysis.operation = "Table".to_string();
        analysis.object = Some(object);
    }
    for line in &lines {
        if let Some(rest) = line.strip_prefix("logical: ") {
            analysis.logical_operation = Some(rest.trim().to_string());
            continue;
        }
        if let Some(rest) = line.strip_prefix("object: ") {
            let object = rest.trim();
            analysis.object = Some(object.replacen(" · index: ", ".", 1));
            continue;
        }
        if line.contains("cost=")
            || line.contains("actual time=")
            || line.contains("actual rows: ")
        {
            let estimated_part = line.split("(actual").next().unwrap_or(line);
            if analysis.estimated_rows.is_none()
                && let Some(value) = value_after(estimated_part, "rows=")
            {
                analysis.estimated_rows = leading_number(value);
            }
            if analysis.cost.is_none()
                && let Some(value) = value_after(estimated_part, "cost=")
            {
                analysis.cost = leading_number(value);
            }
            if let Some(position) = line.find("actual time=") {
                let rest = &line[position + "actual time=".len()..];
                let group = rest.split(')').next().unwrap_or(rest);
                let token = group.split_whitespace().next().unwrap_or("");
                let last = token.rsplit("..").next().unwrap_or(token);
                analysis.actual_time_ms = leading_number(last);
                if let Some(value) = value_after(rest, "rows=") {
                    analysis.actual_rows = leading_number(value).or(analysis.actual_rows);
                }
            }
        }
        for token in line.split(" · ") {
            let token = token.trim();
            if let Some(value) = token.strip_prefix("rows: ") {
                analysis.estimated_rows = leading_number(value).or(analysis.estimated_rows);
            } else if let Some(value) = token.strip_prefix("cost: ") {
                if analysis.cost.is_none() {
                    analysis.cost = leading_number(value);
                }
            } else if let Some(value) = token.strip_prefix("actual rows: ") {
                if let Some(rows) = leading_number(value) {
                    analysis.actual_rows = Some(analysis.actual_rows.unwrap_or(0.0) + rows);
                }
            } else if let Some(value) = token.strip_prefix("actual time: ") {
                if let Some(ms) = leading_number(value) {
                    analysis.actual_time_ms =
                        Some(analysis.actual_time_ms.map_or(ms, |old| old.max(ms)));
                }
            } else if token == "parallel" {
                analysis.parallel = true;
            }
        }
    }
    if analysis.parallel
        || analysis
            .operation
            .to_ascii_lowercase()
            .contains("parallelism")
    {
        analysis.parallel = true;
    }
    if analysis.object.is_none() {
        let lower = analysis.operation.to_ascii_lowercase();
        if let Some(position) = lower.find(" on ") {
            let candidate = analysis.operation[position + 4..]
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|character| character == '(' || character == ')');
            if !candidate.is_empty() {
                analysis.object = Some(candidate.to_string());
            }
        }
    }
    analysis
}

fn build_node_detail(def: &PlanDef) -> PlanNodeDetail {
    PlanNodeDetail {
        id: def.id,
        operation: def.operation.clone(),
        logical_operation: def.logical_operation.clone(),
        object: def.object.clone(),
        rows: def.effective_rows(),
        estimated_rows: def.estimated_rows,
        actual_rows: def.actual_rows,
        cost: def.cost,
        cost_percent: def.cost_percent,
        actual_time_ms: def.actual_time_ms,
        parallel: def.parallel,
        warnings: def.warnings.clone(),
        fields: build_detail_fields(def),
        raw_detail: def.detail.clone(),
    }
}

fn push_detail_field(fields: &mut Vec<(String, String)>, label: &str, value: impl Into<String>) {
    let value = value.into();
    if value.trim().is_empty() {
        return;
    }
    if fields
        .iter()
        .any(|(existing_label, existing_value)| existing_label == label && existing_value == &value)
    {
        return;
    }
    fields.push((label.to_string(), value));
}

fn parse_inline_metric_fields(line: &str, fields: &mut Vec<(String, String)>) {
    if !line.contains("cost=") && !line.contains("actual time=") {
        return;
    }
    let estimated_part = line.split("(actual").next().unwrap_or(line);
    if let Some(value) = value_after(estimated_part, "cost=").and_then(leading_number) {
        push_detail_field(fields, "估算代价", format!("{value}"));
    }
    if let Some(value) = value_after(estimated_part, "rows=").and_then(leading_number) {
        push_detail_field(fields, "估算行数", format_row_count(value));
    }
    if let Some(position) = line.find("actual time=") {
        let rest = &line[position + "actual time=".len()..];
        let group = rest.split(')').next().unwrap_or(rest);
        let token = group.split_whitespace().next().unwrap_or("");
        let last = token.rsplit("..").next().unwrap_or(token);
        if let Some(value) = leading_number(last) {
            push_detail_field(fields, "实际耗时", format!("{value} ms"));
        }
        if let Some(value) = value_after(rest, "rows=").and_then(leading_number) {
            push_detail_field(fields, "实际行数", format_row_count(value));
        }
        if let Some(value) = value_after(rest, "loops=").and_then(leading_number) {
            push_detail_field(fields, "实际执行次数", format_row_count(value));
        }
    }
}

fn build_detail_fields(def: &PlanDef) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    for (index, raw_line) in def.detail.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if index == 0 {
            parse_inline_metric_fields(line, &mut fields);
            continue;
        }
        if let Some(rest) = line.strip_prefix("logical: ") {
            push_detail_field(&mut fields, "逻辑操作", rest);
            continue;
        }
        if let Some(rest) = line.strip_prefix("object: ") {
            push_detail_field(&mut fields, "对象", rest);
            continue;
        }
        if let Some(rest) = line.strip_prefix("predicate: ") {
            push_detail_field(&mut fields, "谓词", rest);
            continue;
        }
        if let Some(rest) = line.strip_prefix("seek: ") {
            push_detail_field(&mut fields, "Seek 条件", rest);
            continue;
        }
        if let Some(rest) = line.strip_prefix("output: ") {
            push_detail_field(&mut fields, "输出列", rest);
            continue;
        }
        let mut consumed = false;
        for token in line.split(" · ") {
            let token = token.trim();
            if let Some(value) = token.strip_prefix("rows: ") {
                push_detail_field(&mut fields, "估算行数", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("cost: ") {
                push_detail_field(&mut fields, "估算代价", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("est cpu: ") {
                push_detail_field(&mut fields, "估算 CPU", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("est io: ") {
                push_detail_field(&mut fields, "估算 I/O", value);
                consumed = true;
            } else if token == "parallel" {
                push_detail_field(&mut fields, "并行执行", "是");
                consumed = true;
            } else if let Some(value) = token.strip_prefix("actual rows: ") {
                push_detail_field(&mut fields, "实际行数", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("rows read: ") {
                push_detail_field(&mut fields, "实际读取行数", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("actual time: ") {
                push_detail_field(&mut fields, "实际耗时", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("cpu: ") {
                push_detail_field(&mut fields, "实际 CPU", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("executions: ") {
                push_detail_field(&mut fields, "实际执行次数", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("logical reads: ") {
                push_detail_field(&mut fields, "实际逻辑读", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("physical reads: ") {
                push_detail_field(&mut fields, "实际物理读", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("filtered: ") {
                push_detail_field(&mut fields, "过滤比例", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("access: ") {
                push_detail_field(&mut fields, "访问类型", value);
                consumed = true;
            } else if let Some(value) = token.strip_prefix("key: ") {
                push_detail_field(&mut fields, "索引", value);
                consumed = true;
            }
        }
        if !consumed {
            if let Some((label, value)) = line.split_once(": ") {
                push_detail_field(&mut fields, label, value);
            } else {
                push_detail_field(&mut fields, "说明", line);
            }
        }
    }
    fields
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

fn assign_cost_percent(
    defs: &mut [PlanDef],
    roots: &[i64],
    children: &HashMap<i64, Vec<i64>>,
    cost_mode: CostMode,
) {
    let costs: HashMap<i64, Option<f64>> = defs.iter().map(|def| (def.id, def.cost)).collect();
    let mut percents: HashMap<i64, f64> = HashMap::new();
    for root in roots {
        let Some(root_cost) = costs.get(root).copied().flatten() else {
            continue;
        };
        if root_cost <= 0.0 {
            continue;
        }
        let mut stack = vec![*root];
        let mut visited = HashSet::new();
        while let Some(id) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            if let Some(cost) = costs.get(&id).copied().flatten() {
                let own_cost = match cost_mode {
                    CostMode::Subtree => cost,
                    CostMode::Operator => {
                        let child_sum: f64 = children
                            .get(&id)
                            .into_iter()
                            .flatten()
                            .filter_map(|child| costs.get(child).copied().flatten())
                            .sum();
                        (cost - child_sum).max(0.0)
                    }
                };
                percents.insert(id, ((own_cost / root_cost) * 100.0).clamp(0.0, 100.0));
            }
            if let Some(kids) = children.get(&id) {
                stack.extend(kids.iter().copied());
            }
        }
    }
    for def in defs {
        def.cost_percent = percents.get(&def.id).copied();
    }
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
    let mut detail = "Query Block".to_string();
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

fn mysql_access_label(access: &str) -> &'static str {
    match access {
        "ALL" => "Table Scan",
        "index" => "Index Scan",
        "range" => "Index Range Scan",
        "ref" => "Index Lookup",
        "eq_ref" => "Unique Lookup",
        "const" => "Constant",
        "system" => "System",
        "fulltext" => "Full Text",
        "ref_or_null" => "Index Lookup",
        "index_merge" => "Index Merge",
        "unique_subquery" => "Unique Subquery",
        "index_subquery" => "Index Subquery",
        _ => "Table",
    }
}

fn mysql_table_detail(table: &serde_json::Value) -> String {
    let access_type = table
        .get("access_type")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let mut lines = vec![mysql_access_label(access_type).to_string()];
    if let Some(name) = table.get("table_name").and_then(|value| value.as_str()) {
        lines.push(format!("object: {name}"));
    }
    let mut extra = Vec::new();
    if !access_type.is_empty() {
        extra.push(format!("access: {access_type}"));
    }
    if let Some(value) = table.get("key").and_then(|value| value.as_str()) {
        extra.push(format!("key: {value}"));
    }
    if !extra.is_empty() {
        lines.push(extra.join(" · "));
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
    if !stats.is_empty() {
        lines.push(stats.join(" · "));
    }
    lines.join("\n")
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
        assert_eq!(
            index.column_groups_text(),
            "EQUALITY: user_id, state · INEQUALITY: created_at · INCLUDE: total"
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
        assert!(svg.contains("SCAN users"));
        assert!(svg.contains("SEARCH &lt;orders&gt; &amp; &quot;x&quot;"));
        assert!(svg.contains("<path d=\"M "));
        assert!(svg.contains("marker-end=\"url(#plan-arrow)\""));
        assert!(svg.contains("100%"));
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
        // Thresholds are percentages: root 100%, child ~3.3%.
        view.min_cost = 5.0;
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
        assert!(
            view.summary_items()
                .iter()
                .any(|(label, value)| label == "查询代价" && value == "1.20")
        );
        let scan = view
            .defs
            .iter()
            .find(|def| def.operation == "Table Scan")
            .expect("ALL access type becomes Table Scan");
        assert_eq!(scan.object.as_deref(), Some("users"));
        assert_eq!(scan.estimated_rows, Some(2.0));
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

    fn rich_mssql_plan_xml() -> &'static str {
        r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple StatementType="SELECT" StatementSubTreeCost="0.02" StatementEstRows="10">
            <QueryPlan DegreeOfParallelism="4" CompileTime="7" CompileCPU="5" CompileMemory="128">
              <MemoryGrantInfo SerialRequiredMemory="512" SerialDesiredMemory="1024"
                               GrantedMemory="2048" MaxUsedMemory="1024" />
              <QueryTimeStats CpuTime="3" ElapsedTime="8" />
              <MissingIndexes><MissingIndexGroup Impact="83.2">
                <MissingIndex Database="[fanr]" Schema="[dbo]" Table="[orders]">
                  <ColumnGroup Usage="EQUALITY"><Column Name="[user_id]" /></ColumnGroup>
                  <ColumnGroup Usage="INCLUDE"><Column Name="[total]" /></ColumnGroup>
                </MissingIndex>
              </MissingIndexGroup></MissingIndexes>
              <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join"
                     EstimateRows="5" EstimatedTotalSubtreeCost="0.02" Parallel="1">
                <RelOp NodeId="1" PhysicalOp="Clustered Index Seek" LogicalOp="Index Seek"
                       EstimateRows="2" EstimatedTotalSubtreeCost="0.01"
                       EstimateCPU="0.001" EstimateIO="0.002">
                  <IndexScan>
                    <Object Database="[fanr]" Schema="[dbo]" Table="[users]" Index="[PK_users]" />
                  </IndexScan>
                  <Warnings><PlanAffectingConvert ConvertIssue="Cardinality Estimate" /></Warnings>
                  <RunTimeInformation>
                    <RunTimeCountersPerThread Thread="0" ActualRows="5" ActualRowsRead="6"
                                              ActualElapsedms="4" ActualCPUms="2" ActualExecutions="1"
                                              ActualLogicalReads="12" ActualPhysicalReads="3" />
                  </RunTimeInformation>
                </RelOp>
              </RelOp>
              <WaitStats>
                <Wait WaitType="SOS_SCHEDULER_YIELD" WaitTimeMs="12" WaitCount="3" />
              </WaitStats>
            </QueryPlan>
          </StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#
    }

    #[test]
    fn mssql_cost_percent_uses_operator_own_cost() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join"
                   EstimateRows="1" EstimatedTotalSubtreeCost="1.0">
              <RelOp NodeId="1" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                     EstimateRows="1" EstimatedTotalSubtreeCost="0.5" />
              <RelOp NodeId="2" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek"
                     EstimateRows="1" EstimatedTotalSubtreeCost="0.3" />
            </RelOp>
          </QueryPlan></StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        let percent = |operation: &str| {
            view.defs
                .iter()
                .find(|def| def.operation == operation)
                .and_then(|def| def.cost_percent)
                .unwrap()
        };
        assert!((percent("Nested Loops") - 20.0).abs() < 1e-6);
        assert!((percent("Clustered Index Scan") - 50.0).abs() < 1e-6);
        assert!((percent("Clustered Index Seek") - 30.0).abs() < 1e-6);

        let json = r#"{
            "query_block": {
                "select_id": 1,
                "cost_info": { "query_cost": "2.0" },
                "table": {
                    "table_name": "users",
                    "access_type": "ALL",
                    "rows_examined_per_scan": 4,
                    "cost_info": { "read_cost": "0.5" }
                }
            }
        }"#;
        let mysql = PlanView::from_mysql_json(json).unwrap();
        let table = mysql
            .defs
            .iter()
            .find(|def| def.object.as_deref() == Some("users"))
            .unwrap();
        assert!((table.cost_percent.unwrap() - 25.0).abs() < 1e-6);
    }

    #[test]
    fn cost_threshold_filters_by_percent_not_absolute_cost() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Nested Loops" LogicalOp="Inner Join"
                   EstimateRows="1" EstimatedTotalSubtreeCost="1.0">
              <RelOp NodeId="1" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                     EstimateRows="1" EstimatedTotalSubtreeCost="0.5" />
              <RelOp NodeId="2" PhysicalOp="Clustered Index Seek" LogicalOp="Clustered Index Seek"
                     EstimateRows="1" EstimatedTotalSubtreeCost="0.05" />
            </RelOp>
          </QueryPlan></StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let mut view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        let root_id = view
            .defs
            .iter()
            .find(|def| def.operation == "Nested Loops")
            .unwrap()
            .id;
        let scan_id = view
            .defs
            .iter()
            .find(|def| def.operation == "Clustered Index Scan")
            .unwrap()
            .id;
        let seek_id = view
            .defs
            .iter()
            .find(|def| def.operation == "Clustered Index Seek")
            .unwrap()
            .id;
        // Root own cost 45%, scan 50%, seek 5%.
        view.min_cost = 25.0;
        view.apply_search();
        assert!(view.tree_visible(root_id));
        assert!(view.tree_visible(scan_id));
        assert!(!view.tree_visible(seek_id));
        let node_dimmed = |view: &PlanView, id: i64| {
            view.snarl
                .nodes()
                .find(|node| node.id == id)
                .is_some_and(|node| node.dimmed)
        };
        assert!(!node_dimmed(&view, root_id));
        assert!(!node_dimmed(&view, scan_id));
        assert!(node_dimmed(&view, seek_id));

        view.select_node(seek_id);
        view.apply_search();
        assert!(view.tree_visible(seek_id));
        assert!(!node_dimmed(&view, seek_id));
    }

    #[test]
    fn extracts_structured_node_fields_and_detail_panel() {
        let mut view = PlanView::from_mssql_showplan_xml(rich_mssql_plan_xml()).unwrap();
        let root = view
            .defs
            .iter()
            .find(|def| def.operation == "Nested Loops")
            .unwrap();
        assert_eq!(root.logical_operation.as_deref(), Some("Inner Join"));
        assert_eq!(root.estimated_rows, Some(5.0));
        assert!(root.parallel);
        assert!((root.cost_percent.unwrap() - 50.0).abs() < 1e-6);

        let child = view
            .defs
            .iter()
            .find(|def| def.operation == "Clustered Index Seek")
            .unwrap();
        assert_eq!(child.logical_operation.as_deref(), Some("Index Seek"));
        assert_eq!(child.object.as_deref(), Some("dbo.users.PK_users"));
        assert_eq!(child.estimated_rows, Some(2.0));
        assert_eq!(child.actual_rows, Some(5.0));
        assert_eq!(child.effective_rows(), Some(5.0));
        assert_eq!(child.actual_time_ms, Some(4.0));
        assert_eq!(child.warnings, vec!["隐式转换影响计划".to_string()]);
        assert_eq!(view.warnings_count(), 1);

        view.select_node(child.id);
        let detail = view.selected_node_detail().unwrap();
        assert_eq!(detail.operation, "Clustered Index Seek");
        assert_eq!(detail.logical_operation.as_deref(), Some("Index Seek"));
        assert_eq!(detail.object.as_deref(), Some("dbo.users.PK_users"));
        assert_eq!(detail.estimated_rows, Some(2.0));
        assert_eq!(detail.actual_rows, Some(5.0));
        assert_eq!(detail.rows, Some(5.0));
        assert_eq!(detail.actual_time_ms, Some(4.0));
        assert!(!detail.parallel);
        assert_eq!(detail.warnings, vec!["隐式转换影响计划".to_string()]);
        assert!(detail.raw_detail.contains("actual rows: 5"));
        let field = |label: &str| {
            detail
                .fields
                .iter()
                .find(|(field_label, _)| field_label == label)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(field("逻辑操作"), Some("Index Seek"));
        assert_eq!(field("对象"), Some("dbo.users · index: PK_users"));
        assert_eq!(field("估算行数"), Some("2"));
        assert_eq!(field("估算代价"), Some("0.01"));
        assert_eq!(field("估算 CPU"), Some("0.001"));
        assert_eq!(field("估算 I/O"), Some("0.002"));
        assert_eq!(field("实际行数"), Some("5"));
        assert_eq!(field("实际读取行数"), Some("6"));
        assert_eq!(field("实际耗时"), Some("4 ms"));
        assert_eq!(field("实际 CPU"), Some("2 ms"));
        assert_eq!(field("实际执行次数"), Some("1"));
        assert_eq!(field("实际逻辑读"), Some("12"));
        assert_eq!(field("实际物理读"), Some("3"));

        view.clear_selection();
        assert!(view.selected_node_detail().is_none());
    }

    #[test]
    fn mssql_plan_summary_includes_statement_parallel_memory_waits_and_indexes() {
        let view = PlanView::from_mssql_showplan_xml(rich_mssql_plan_xml()).unwrap();
        assert!(view.parallel());
        assert_eq!(view.degree_of_parallelism(), Some(4));
        assert_eq!(view.warnings_count(), 1);
        let value = |label: &str| {
            view.summary_items()
                .iter()
                .find(|(item_label, _)| item_label == label)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(value("语句类型"), Some("SELECT"));
        assert_eq!(value("总代价"), Some("0.02"));
        assert_eq!(value("估算行数"), Some("10"));
        assert_eq!(value("警告"), Some("1"));
        assert_eq!(value("执行耗时"), Some("8 ms"));
        assert_eq!(value("执行 CPU"), Some("3 ms"));
        assert_eq!(value("内存授予"), Some("2.0 MB"));
        assert_eq!(value("内存峰值"), Some("1.0 MB"));
        assert!(
            value("等待")
                .is_some_and(|wait| wait.contains("SOS_SCHEDULER_YIELD 12 ms ×3"))
        );
        assert_eq!(value("并行计划"), Some("是"));
        assert_eq!(value("并行度"), Some("4"));
        assert_eq!(value("并行节点"), Some("1"));
        assert_eq!(value("缺失索引"), Some("1"));
        assert_eq!(value("节点数"), Some("3"));
        assert_eq!(
            view.missing_indexes()[0].column_groups_text(),
            "EQUALITY: user_id · INCLUDE: total"
        );
    }

    #[test]
    fn graph_layout_places_root_left_of_children_and_centers_parent() {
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
                DbValue::Text("SEARCH orders".into()),
            ],
            vec![
                DbValue::Integer(3),
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Text("SEARCH items".into()),
            ],
        ];
        let view = PlanView::from_rows(&rows);
        let slots = layout_graph_slots(
            &view.defs,
            &view.roots,
            &view.children,
            &HashSet::new(),
        );
        let root = slots[&1];
        let first = slots[&2];
        let second = slots[&3];
        assert!(root.pos.x < first.pos.x);
        assert!(root.pos.x < second.pos.x);
        assert!((first.pos.x - second.pos.x).abs() < 0.01);
        assert!(first.pos.y < second.pos.y);
        assert!(
            (second.pos.y - first.pos.y) >= GRAPH_NODE_HEIGHT + GRAPH_GAP_Y - 0.01
        );
        assert!(root.pos.y > first.pos.y && root.pos.y < second.pos.y);
        let child_center_y = (first.pos.y + second.pos.y) / 2.0;
        assert!((root.pos.y - child_center_y).abs() < 0.01);

        let collapsed: HashSet<i64> = [1].into_iter().collect();
        let slots = layout_graph_slots(&view.defs, &view.roots, &view.children, &collapsed);
        assert!(slots.contains_key(&1));
        assert!(!slots.contains_key(&2));
        assert!(!slots.contains_key(&3));
    }

    #[test]
    fn graph_auto_collapses_deep_nodes_for_large_plans() {
        let mut rows = vec![
            vec![
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Integer(0),
                DbValue::Text("SCAN root".into()),
            ],
            vec![
                DbValue::Integer(2),
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Text("SCAN depth1".into()),
            ],
            vec![
                DbValue::Integer(3),
                DbValue::Integer(2),
                DbValue::Integer(0),
                DbValue::Text("SCAN depth2".into()),
            ],
            vec![
                DbValue::Integer(4),
                DbValue::Integer(3),
                DbValue::Integer(0),
                DbValue::Text("SCAN depth3".into()),
            ],
            vec![
                DbValue::Integer(5),
                DbValue::Integer(4),
                DbValue::Integer(0),
                DbValue::Text("SCAN depth4".into()),
            ],
        ];
        for index in 0..1001 {
            rows.push(vec![
                DbValue::Integer(10 + index),
                DbValue::Integer(1),
                DbValue::Integer(0),
                DbValue::Text(format!("SCAN leaf {index}")),
            ]);
        }
        let mut view = PlanView::from_rows(&rows);
        assert!(view.node_count() > 1000);
        assert!(view.collapsed_nodes.contains(&4));
        assert!(!view.collapsed_nodes.contains(&3));
        assert!(!view.collapsed_nodes.contains(&5));
        assert!(!view.collapsed_nodes.contains(&1));
        let slots = layout_graph_slots(
            &view.defs,
            &view.roots,
            &view.children,
            &view.collapsed_nodes,
        );
        assert!(slots.contains_key(&4));
        assert!(!slots.contains_key(&5));

        view.toggle_graph_node_collapse(4);
        assert!(!view.collapsed_nodes.contains(&4));
        let slots = layout_graph_slots(
            &view.defs,
            &view.roots,
            &view.children,
            &view.collapsed_nodes,
        );
        assert!(slots.contains_key(&5));
    }

    #[test]
    fn search_match_count_counts_matches_across_details() {
        let mut view = PlanView::from_mssql_showplan_xml(rich_mssql_plan_xml()).unwrap();
        assert_eq!(view.search_match_count(""), 0);
        assert_eq!(view.search_match_count("   "), 0);
        assert_eq!(view.search_match_count("NESTED"), 1);
        assert_eq!(view.search_match_count("USERS"), 1);
        assert_eq!(view.search_match_count("隐式转换"), 1);
        assert_eq!(view.search_match_count("no-such-node"), 0);

        view.search = "NESTED".into();
        view.apply_search();
        let root = view
            .snarl
            .nodes()
            .find(|node| node.operation == "Nested Loops")
            .unwrap();
        assert!(root.matched);
        assert!(!root.dimmed);
        let child = view
            .snarl
            .nodes()
            .find(|node| node.operation == "Clustered Index Seek")
            .unwrap();
        assert!(!child.matched);
        assert!(child.dimmed);
    }

    #[test]
    fn exports_left_to_right_svg_with_arrows_rows_and_warning_border() {
        let view = PlanView::from_mssql_showplan_xml(rich_mssql_plan_xml()).unwrap();
        let svg = view.to_svg();
        assert!(svg.contains("<marker id=\"plan-arrow\""));
        assert!(svg.contains("marker-end=\"url(#plan-arrow)\""));
        assert!(svg.contains("stroke=\"#fbbf24\""));
        assert!(svg.contains("SELECT"));
        assert!(svg.contains("Nested Loops"));
        assert!(svg.contains("Clustered Index Seek"));
        assert!(svg.contains("dbo.users.PK_users"));
        assert!(svg.contains("50%"));
        assert!(svg.contains(">5</text>"));
        let root_at = svg.find("<g><rect x=\"24.0\"").unwrap();
        let joined_at = svg.find("<g><rect x=\"304.0\"").unwrap();
        let leaf_at = svg.find("<g><rect x=\"584.0\"").unwrap();
        assert!(root_at < joined_at, "SELECT root must be placed left of its child");
        assert!(joined_at < leaf_at, "nested loops must be left of its leaf");

        let single = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple StatementType="SELECT" StatementSubTreeCost="0.01" StatementEstRows="1">
            <QueryPlan>
              <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                     EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
            </QueryPlan>
          </StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let single_view = PlanView::from_mssql_showplan_xml(single).unwrap();
        let svg = single_view.to_svg();
        let select_at = svg.find(">SELECT</text>").expect("SELECT root title");
        let scan_at = svg.find(">Clustered Index Scan</text>").unwrap();
        assert!(select_at < scan_at);
        assert!(svg.contains(">0% · 1 行</text>"));
    }

    #[test]
    fn sums_mssql_actual_rows_across_parallel_threads() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements><StmtSimple><QueryPlan>
          <RelOp NodeId="0" PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan"
                 EstimateRows="10" EstimatedTotalSubtreeCost="0.02" Parallel="1">
            <RunTimeInformation>
              <RunTimeCountersPerThread Thread="0" ActualRows="3" ActualElapsedms="2" ActualExecutions="1" />
              <RunTimeCountersPerThread Thread="1" ActualRows="4" ActualElapsedms="5" ActualExecutions="1" />
            </RunTimeInformation>
          </RelOp>
        </QueryPlan></StmtSimple></Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        let def = &view.defs[0];
        assert_eq!(def.actual_rows, Some(7.0));
        assert_eq!(def.actual_time_ms, Some(5.0));
        assert_eq!(def.effective_rows(), Some(7.0));
    }

    #[test]
    fn adds_select_statement_root_for_mssql_select() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple StatementType="SELECT" StatementSubTreeCost="0.01" StatementEstRows="10">
            <QueryPlan>
              <RelOp NodeId="0" PhysicalOp="Table Scan" LogicalOp="Table Scan"
                     EstimateRows="10" EstimatedTotalSubtreeCost="0.01" />
            </QueryPlan>
          </StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let mut view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        assert_eq!(view.node_count(), 2);
        assert_eq!(view.roots.len(), 1);
        let root = &view.defs[0];
        let child = &view.defs[1];
        let root_id = root.id;
        assert_eq!(root.operation, "SELECT");
        assert_eq!(root.parent, 0);
        assert_eq!(root.depth, 0);
        assert_eq!(root.estimated_rows, Some(10.0));
        assert_eq!(root.cost, Some(0.01));
        assert_eq!(root.cost_percent, Some(0.0));
        assert_eq!(operation_chip(&root.operation), "SQL");
        assert_eq!(child.operation, "Table Scan");
        assert_eq!(child.parent, root.id);
        assert_eq!(child.depth, 1);
        assert_eq!(child.cost_percent, Some(100.0));

        let slots = layout_graph_slots(
            &view.defs,
            &view.roots,
            &view.children,
            &HashSet::new(),
        );
        assert!(slots[&root.id].pos.x < slots[&child.id].pos.x);

        let summary_value = |label: &str| {
            view.summary_items()
                .iter()
                .find(|(item_label, _)| item_label == label)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(summary_value("语句类型"), Some("SELECT"));
        assert_eq!(summary_value("节点数"), Some("2"));

        view.select_node(root_id);
        let detail = view.selected_node_detail().unwrap();
        assert_eq!(detail.operation, "SELECT");
        assert_eq!(detail.rows, Some(10.0));
        assert_eq!(detail.cost, Some(0.01));
        assert_eq!(detail.cost_percent, Some(0.0));
        assert!(
            detail
                .fields
                .iter()
                .any(|(label, value)| label == "估算行数" && value == "10")
        );
    }

    #[test]
    fn fit_graph_transform_centers_bounds_in_viewport_rect() {
        let bounds = Rect::from_min_size(pos2(28.0, 28.0), vec2(272.0, 84.0));
        let viewport = Rect::from_min_size(pos2(100.0, 300.0), vec2(800.0, 360.0));
        let transform = fit_graph_transform(bounds, viewport);
        assert_eq!(transform.scaling, 1.0);
        let center = transform * bounds.center();
        assert!((center.x - viewport.center().x).abs() < 0.01);
        assert!((center.y - viewport.center().y).abs() < 0.01);

        let big_bounds = Rect::from_min_size(pos2(0.0, 0.0), vec2(2400.0, 400.0));
        let scaled = fit_graph_transform(big_bounds, viewport);
        assert!(scaled.scaling > 0.31 && scaled.scaling < 0.33);
        let scaled_center = scaled * big_bounds.center();
        assert!((scaled_center.x - viewport.center().x).abs() < 0.01);
        assert!((scaled_center.y - viewport.center().y).abs() < 0.01);
    }

    #[test]
    fn missing_index_exposes_equality_inequality_include_groups() {
        let xml = r#"<ShowPlanXML><BatchSequence><Batch><Statements>
          <StmtSimple><QueryPlan>
            <RelOp NodeId="0" PhysicalOp="Table Scan" EstimateRows="1" EstimatedTotalSubtreeCost="0.01" />
            <MissingIndexes><MissingIndexGroup Impact="75">
              <MissingIndex Database="[db]" Schema="[dbo]" Table="[orders]">
                <ColumnGroup Usage="EQUALITY"><Column Name="[a]" /></ColumnGroup>
                <ColumnGroup Usage="INEQUALITY"><Column Name="[b]" /></ColumnGroup>
                <ColumnGroup Usage="INCLUDE"><Column Name="[c]" /></ColumnGroup>
              </MissingIndex>
            </MissingIndexGroup></MissingIndexes>
          </QueryPlan></StmtSimple>
        </Statements></Batch></BatchSequence></ShowPlanXML>"#;
        let view = PlanView::from_mssql_showplan_xml(xml).unwrap();
        assert_eq!(
            view.missing_indexes()[0].column_groups_text(),
            "EQUALITY: a · INEQUALITY: b · INCLUDE: c"
        );

        let only_equality = r#"<ShowPlanXML><MissingIndexes>
            <MissingIndexGroup Impact="20">
              <MissingIndex Database="[db]" Schema="[dbo]" Table="[t]">
                <ColumnGroup Usage="EQUALITY"><Column Name="[id]" /></ColumnGroup>
              </MissingIndex>
            </MissingIndexGroup>
        </MissingIndexes></ShowPlanXML>"#;
        let indexes = parse_missing_indexes(only_equality);
        assert_eq!(indexes[0].column_groups_text(), "EQUALITY: id");
    }
}
