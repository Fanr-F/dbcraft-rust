//! Execution plan parsing, models and comparison for SQLite, MySQL and SQL Server.

use std::collections::{HashMap, HashSet};

use dbcraft_core::DbValue;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CostMode {
    Subtree,
    Operator,
}

#[derive(Clone, Debug)]
pub struct PlanDef {
    pub id: i64,
    pub parent: i64,
    pub detail: String,
    pub operation: String,
    pub logical_operation: Option<String>,
    pub object: Option<String>,
    pub estimated_rows: Option<f64>,
    pub actual_rows: Option<f64>,
    pub actual_time_ms: Option<f64>,
    pub cost: Option<f64>,
    pub cost_percent: Option<f64>,
    pub parallel: bool,
    pub warnings: Vec<String>,
    pub depth: usize,
    pub child_count: usize,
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

    pub fn effective_rows(&self) -> Option<f64> {
        self.actual_rows.or(self.estimated_rows)
    }

    pub fn matches_query(&self, needle: &str) -> bool {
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
    pub cost: Option<f64>,
    pub cost_percent: Option<f64>,
    pub actual_time_ms: Option<f64>,
    pub parallel: bool,
    pub warnings: Vec<String>,
    pub fields: Vec<(String, String)>,
}

/// One entry from a SQL Server Showplan `<MissingIndexes>` section.
#[derive(Clone, Debug, PartialEq)]
pub struct MissingIndex {
    pub database: String,
    pub schema: String,
    pub table: String,
    pub equality: Vec<String>,
    pub inequality: Vec<String>,
    pub include: Vec<String>,
    pub impact: Option<f64>,
}

impl MissingIndex {
    /// Key columns: equality columns first (the optimizer's preferred order),
    /// then inequality columns.
    pub fn key_columns(&self) -> Vec<&str> {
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

#[derive(Clone, Debug)]
pub struct PlanData {
    pub node_count: usize,
    pub raw: String,
    pub defs: Vec<PlanDef>,
    pub roots: Vec<i64>,
    pub children: HashMap<i64, Vec<i64>>,
    pub total_cost: Option<f64>,
    pub missing_indexes: Vec<MissingIndex>,
    pub info: Vec<String>,
    pub summary: Vec<(String, String)>,
    pub parallel: bool,
    pub degree_of_parallelism: Option<u32>,
    pub warnings_count: usize,
    pub raw_extension: &'static str,
}

/// One top-level statement parsed from a SQL Server Showplan XML batch.
pub struct ParsedMssqlStatement {
    pub statement_text: Option<String>,
    pub result: Result<PlanData, String>,
}

impl PlanData {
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
    pub fn mssql_statement_plans(xml: &str) -> Vec<ParsedMssqlStatement> {
        let fragments = mssql_top_level_statements(xml);
        if fragments.is_empty() {
            return vec![ParsedMssqlStatement {
                statement_text: None,
                result: Self::from_mssql_showplan_xml(xml),
            }];
        }
        fragments
            .into_iter()
            .map(|(statement_text, fragment)| ParsedMssqlStatement {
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
        let warnings_count = defs.iter().map(|def| def.warnings.len()).sum();
        let parallel = defs.iter().any(|def| def.parallel);
        let node_count = defs.len();
        let summary = if roots.len() > 1 {
            vec![("计划数".to_string(), roots.len().to_string())]
        } else {
            vec![("节点数".to_string(), node_count.to_string())]
        };

        PlanData {
            node_count,
            raw,
            defs,
            roots,
            children,
            total_cost,
            missing_indexes: Vec::new(),
            info: Vec::new(),
            summary,
            parallel,
            degree_of_parallelism: None,
            warnings_count,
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

pub fn build_node_detail(def: &PlanDef) -> PlanNodeDetail {
    PlanNodeDetail {
        id: def.id,
        operation: def.operation.clone(),
        logical_operation: def.logical_operation.clone(),
        object: def.object.clone(),
        rows: def.effective_rows(),
        cost: def.cost,
        cost_percent: def.cost_percent,
        actual_time_ms: def.actual_time_ms,
        parallel: def.parallel,
        warnings: def.warnings.clone(),
        fields: build_detail_fields(def),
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

fn node_key(detail: &str) -> String {
    let line = detail.lines().next().unwrap_or("").trim();
    let lower = line.to_lowercase();
    let operation = match lower.find("(cost") {
        Some(position) => line[..position].trim_end(),
        None => line,
    };
    operation.to_lowercase()
}

pub fn one_line(detail: &str) -> String {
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
pub fn parse_cost(detail: &str) -> Option<f64> {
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
pub fn parse_missing_indexes(xml: &str) -> Vec<MissingIndex> {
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
