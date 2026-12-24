//! Query planning, EXPLAIN execution and temporary-agent demo helpers.

use super::*;

pub(super) fn insert_value(text: &str, data_type: &str, not_null: bool) -> DbValue {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("NULL") {
        return DbValue::Null;
    }
    if trimmed.is_empty() && !not_null {
        return DbValue::Null;
    }
    let upper = data_type.to_uppercase();
    if (upper.contains("INT") || upper.contains("BOOL"))
        && let Ok(value) = trimmed.parse::<i64>()
    {
        return DbValue::Integer(value);
    }
    if ["REAL", "FLOA", "DOUB", "NUM", "DEC"]
        .iter()
        .any(|keyword| upper.contains(keyword))
        && let Ok(value) = trimmed.parse::<f64>()
    {
        return DbValue::Real(value);
    }
    DbValue::Text(text.to_string())
}

/// First keyword of a statement, skipping leading whitespace, `--` comments
/// and `/* ... */` blocks.
pub(super) fn leading_statement_keyword(sql: &str) -> String {
    let mut rest = sql.trim_start();
    loop {
        if let Some(tail) = rest.strip_prefix("--") {
            rest = tail.find('\n').map_or("", |index| &tail[index + 1..]);
            rest = rest.trim_start();
        } else if let Some(tail) = rest.strip_prefix("/*") {
            rest = tail.find("*/").map_or("", |index| &tail[index + 2..]);
            rest = rest.trim_start();
        } else {
            break;
        }
    }
    rest.split(|character: char| {
        character.is_whitespace() || matches!(character, '(' | ';' | '\n' | '\r')
    })
    .next()
    .unwrap_or("")
    .to_ascii_uppercase()
}

pub(super) const PLAN_SQL_LIMIT_CHARS: usize = 1_000_000;

pub(super) struct ExplainedPlan {
    pub(super) statement_text: Option<String>,
    pub(super) result: Result<PlanView, String>,
}

pub(super) fn plan_sql_source(text: &str, selected: &str) -> String {
    let selected = selected.trim();
    if selected.is_empty() {
        text.to_string()
    } else {
        selected.to_string()
    }
}

pub(super) fn prepare_plan_statements(sql: &str, dialect: Dialect) -> Result<Vec<String>, String> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err("SQL 不能为空".into());
    }
    if sql.chars().count() > PLAN_SQL_LIMIT_CHARS {
        return Err("SQL 超过 1 MB，无法分析；请拆分语句或保存为 .sql 文件".into());
    }
    let statements: Vec<String> = split_statements(trimmed, dialect)
        .into_iter()
        .filter(|statement| !leading_statement_keyword(statement).is_empty())
        .collect();
    if statements.is_empty() {
        return Err("没有可分析的语句".into());
    }
    Ok(statements)
}

pub(super) fn actual_plan_unavailable_reason(
    kind: ConnectionKind,
    read_only: bool,
) -> Option<&'static str> {
    match kind {
        ConnectionKind::Sqlite => Some("实际执行计划目前支持 MySQL / MSSQL（SQLite 不支持）"),
        _ if read_only => Some("当前为只读连接，不支持实际执行计划。"),
        _ => None,
    }
}

pub(super) fn plan_summary_text(blocks: &[PlanBlock], elapsed_ms: f64) -> String {
    let ok = blocks.iter().filter(|block| block.is_ok()).count();
    let failed = blocks.len() - ok;
    let mut text = format!("{} 条 · 成功 {ok}", blocks.len());
    if failed > 0 {
        text.push_str(&format!(" · 失败 {failed}"));
    }
    text.push_str(&format!(" · {elapsed_ms:.0} ms"));
    text
}

/// Generates the estimated or actual plan(s) for one statement. MSSQL batches
/// can contain several top-level statements without semicolons; those are
/// returned as one `ExplainedPlan` per top-level `StmtSimple`.
pub(super) fn explain_statement_plans(
    session: &dyn Session,
    kind: ConnectionKind,
    statement: &str,
    actual: bool,
) -> Result<Vec<ExplainedPlan>, String> {
    match kind {
        ConnectionKind::Mssql => {
            let documents = if actual {
                session.actual_plans(statement)
            } else {
                session.estimated_plans(statement)
            }
            .map_err(|error| error.to_string())?;
            if documents.is_empty() {
                return Err(if actual {
                    "SET STATISTICS XML 没有返回 Showplan".into()
                } else {
                    "SET SHOWPLAN_XML 没有返回 Showplan".into()
                });
            }
            let joined = documents.join("\n");
            let parts = PlanView::mssql_statement_plans(&joined);
            if parts.is_empty() {
                return Err("没有返回可解析的 Showplan".into());
            }
            Ok(parts
                .into_iter()
                .map(|part| ExplainedPlan {
                    statement_text: part.statement_text,
                    result: part.result,
                })
                .collect())
        }
        ConnectionKind::Mysql if actual => {
            let text = session
                .actual_plan(statement)
                .map_err(|error| error.to_string())?;
            Ok(vec![ExplainedPlan {
                statement_text: None,
                result: PlanView::from_mysql_analyze(&text),
            }])
        }
        ConnectionKind::Mysql => {
            let explain = format!("EXPLAIN FORMAT=JSON {statement}");
            match session.execute(&explain, 5_000) {
                Ok(result) => {
                    let parsed = result
                        .rows
                        .first()
                        .and_then(|row| row.first())
                        .map(|value| value.display())
                        .ok_or_else(|| "EXPLAIN 没有返回 JSON".to_string())
                        .and_then(|json| PlanView::from_mysql_json(&json));
                    Ok(vec![ExplainedPlan {
                        statement_text: None,
                        result: parsed,
                    }])
                }
                Err(error) => Err(error.to_string()),
            }
        }
        ConnectionKind::Sqlite => {
            if actual {
                return Err("SQLite 没有实际执行计划".into());
            }
            let explain = format!("EXPLAIN QUERY PLAN {statement}");
            match session.execute(&explain, 5_000) {
                Ok(result) => Ok(vec![ExplainedPlan {
                    statement_text: None,
                    result: Ok(PlanView::from_rows(&result.rows)),
                }]),
                Err(error) => Err(error.to_string()),
            }
        }
    }
}

/// Generates an estimated plan for one statement using the engine's EXPLAIN
/// facility.
#[cfg(test)]
pub(super) fn explain_statement(
    session: &dyn Session,
    kind: ConnectionKind,
    statement: &str,
) -> Result<PlanView, String> {
    explain_statement_plans(session, kind, statement, false)?
        .into_iter()
        .next()
        .ok_or_else(|| "没有返回执行计划".to_string())?
        .result
}

pub(super) fn collect_plan_blocks_with_statements(
    session: &dyn Session,
    kind: ConnectionKind,
    _dialect: Dialect,
    statements: &[String],
    actual: bool,
    previous_plans: &mut Vec<Option<PlanSnapshot>>,
) -> PlanBuildOutcome {
    let started = Instant::now();
    let mut blocks: Vec<PlanBlock> = Vec::new();
    for statement in statements {
        let index = blocks.len();
        if let Some(reason) = plan_unsupported_reason(kind, statement, actual) {
            blocks.push(PlanBlock {
                index,
                sql: statement.clone(),
                elapsed_ms: 0.0,
                error: Some(reason),
                plan: None,
                collapsed: false,
                notice: None,
            });
            continue;
        }
        let statement_started = Instant::now();
        let explained = explain_statement_plans(session, kind, statement, actual);
        let elapsed_ms = statement_started.elapsed().as_secs_f64() * 1000.0;
        match explained {
            Ok(parts) => {
                if parts.is_empty() {
                    blocks.push(PlanBlock {
                        index,
                        sql: statement.clone(),
                        elapsed_ms,
                        error: Some("数据库没有返回执行计划".into()),
                        plan: None,
                        collapsed: false,
                        notice: None,
                    });
                    continue;
                }
                for part in parts {
                    let index = blocks.len();
                    let sql = part
                        .statement_text
                        .filter(|text| !text.trim().is_empty())
                        .unwrap_or_else(|| statement.clone());
                    match part.result {
                        Ok(mut plan) => {
                            let comparison = previous_plans
                                .get(index)
                                .and_then(|previous| previous.as_ref())
                                .map(|previous| plan.compare(previous));
                            let snapshot = plan.snapshot();
                            if previous_plans.len() <= index {
                                previous_plans.resize(index + 1, None);
                            }
                            previous_plans[index] = Some(snapshot);
                            plan.set_comparison(comparison);
                            blocks.push(PlanBlock {
                                index,
                                sql,
                                elapsed_ms,
                                error: None,
                                plan: Some(plan),
                                collapsed: false,
                                notice: None,
                            });
                        }
                        Err(error) => blocks.push(PlanBlock {
                            index,
                            sql,
                            elapsed_ms,
                            error: Some(error),
                            plan: None,
                            collapsed: false,
                            notice: None,
                        }),
                    }
                }
            }
            Err(error) => blocks.push(PlanBlock {
                index,
                sql: statement.clone(),
                elapsed_ms,
                error: Some(error),
                plan: None,
                collapsed: false,
                notice: None,
            }),
        }
    }
    PlanBuildOutcome {
        blocks,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

#[cfg(test)]
pub(super) fn collect_plan_blocks(
    session: &dyn Session,
    kind: ConnectionKind,
    dialect: Dialect,
    sql: &str,
    actual: bool,
    previous_plans: &mut Vec<Option<PlanSnapshot>>,
) -> PlanBuildOutcome {
    let statements = prepare_plan_statements(sql, dialect).unwrap_or_default();
    collect_plan_blocks_with_statements(
        session,
        kind,
        dialect,
        &statements,
        actual,
        previous_plans,
    )
}

/// Actual plans really execute the submitted SQL. Only readonly SELECT is
/// accepted: reject WITH / DML / DDL / EXEC and `SELECT ... INTO`,
/// `FOR UPDATE` / `FOR SHARE` / `LOCK IN SHARE MODE`.
pub(super) fn actual_plan_is_readonly_select(kind: ConnectionKind, statement: &str) -> bool {
    if leading_statement_keyword(statement) != "SELECT" {
        return false;
    }
    let dialect = match kind {
        ConnectionKind::Sqlite => Dialect::Sqlite,
        ConnectionKind::Mysql => Dialect::MySql,
        ConnectionKind::Mssql => Dialect::MsSql,
    };
    let masked = dbcraft_sql::mask_sql(statement, dialect);
    let tokens: Vec<String> = masked
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .filter(|token| !token.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "insert"
                | "update"
                | "delete"
                | "merge"
                | "exec"
                | "execute"
                | "create"
                | "alter"
                | "drop"
                | "truncate"
                | "into"
                | "grant"
                | "revoke"
                | "deny"
        )
    }) {
        return false;
    }
    if tokens
        .windows(2)
        .any(|pair| pair == ["for", "update"] || pair == ["for", "share"])
    {
        return false;
    }
    if tokens
        .windows(4)
        .any(|words| words == ["lock", "in", "share", "mode"])
    {
        return false;
    }
    true
}

/// Explains why a statement cannot be analysed, instead of letting the engine
/// return a generic syntax error. `actual` selects the "actual plan" path,
/// which truly executes the statement on MySQL / MSSQL.
pub(super) fn plan_unsupported_reason(
    kind: ConnectionKind,
    statement: &str,
    actual: bool,
) -> Option<String> {
    let keyword = leading_statement_keyword(statement);
    if keyword.is_empty() {
        return Some("没有可分析的语句".into());
    }
    if keyword == "EXPLAIN" {
        return Some("语句已经是 EXPLAIN；请直接分析原始 SELECT / DML 语句".into());
    }
    if actual && !actual_plan_is_readonly_select(kind, statement) {
        return Some(
            "实际计划只支持只读 SELECT（不含 WITH / SELECT INTO / FOR UPDATE / FOR SHARE / \
             LOCK IN SHARE MODE 或批内其他写语句）；该语句已跳过。"
                .into(),
        );
    }
    match kind {
        ConnectionKind::Mysql => {
            if ["SELECT", "WITH", "TABLE", "VALUES", "INSERT", "UPDATE", "DELETE", "REPLACE"]
                .contains(&keyword.as_str())
            {
                return None;
            }
            Some(match keyword.as_str() {
                "CALL" | "EXEC" => {
                    "MySQL 的 EXPLAIN 不会展开存储过程内部语句：请打开过程定义，分析其中的 SQL"
                        .into()
                }
                "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" => {
                    format!("MySQL 的 EXPLAIN 不支持 {keyword} 等 DDL 语句")
                }
                "SHOW" | "DESCRIBE" | "DESC" | "USE" | "SET" | "GRANT" | "REVOKE"
                | "ANALYZE" | "OPTIMIZE" | "REPAIR" | "LOCK" | "UNLOCK" => format!(
                    "MySQL 的 EXPLAIN 只支持 SELECT / INSERT / UPDATE / DELETE / REPLACE，不支持 {keyword}"
                ),
                _ => format!("MySQL 的 EXPLAIN 不支持 {keyword} 语句"),
            })
        }
        ConnectionKind::Mssql => {
            if keyword == "SET" || keyword == "USE" || keyword == "GO" {
                return Some(format!(
                    "MSSQL 的执行计划不支持 {keyword}：请分析查询或 DML 语句"
                ));
            }
            if actual && ["CREATE", "ALTER", "DROP", "TRUNCATE"].contains(&keyword.as_str()) {
                return Some(format!(
                    "实际计划会真正执行语句，因此不支持 {keyword} 等 DDL；请改用「执行计划」"
                ));
            }
            None
        }
        ConnectionKind::Sqlite => {
            if ["SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "REPLACE"].contains(&keyword.as_str())
            {
                return None;
            }
            Some(match keyword.as_str() {
                "PRAGMA" | "ATTACH" | "DETACH" | "VACUUM" | "ANALYZE" | "REINDEX" => format!(
                    "SQLite 的 EXPLAIN QUERY PLAN 对 {keyword} 没有可用的计划"
                ),
                "CREATE" | "ALTER" | "DROP" => format!(
                    "SQLite 的 EXPLAIN QUERY PLAN 只分析查询与 DML，不支持 {keyword}"
                ),
                _ => format!("SQLite 的 EXPLAIN QUERY PLAN 不支持 {keyword} 语句"),
            })
        }
    }
}

