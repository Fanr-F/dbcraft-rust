use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;

use crate::dialect::Dialect;

use super::analysis::analyze_statement;
use super::keywords::{dialect_keyword_words, SQL_KEYWORD_LIST};
use super::{
    CompletionCandidate, CompletionContext, CompletionGroups, CompletionKind, SnippetInfo,
    SnippetScope, TableReference, VirtualTable,
};

/// Unified cursor position expectation derived from the clause state machine.
/// New candidate sources should branch on this slot instead of adding more
/// scattered clause-string checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompletionSlot {
    Expression,
    Relation,
    ColumnName,
    ObjectName,
    DataType,
    KeywordOnly,
    Procedure,
    Database,
    Schema,
    #[default]
    Unknown,
}

/// Central `clause -> CompletionSlot` map. Covers expression and relation
/// slots first; specialized slots preserve the existing clause-specific
/// behavior without spreading clause string checks through the engine.
pub fn completion_slot_for_clause(clause: &str) -> CompletionSlot {
    if matches!(clause, "exec" | "execute" | "call") {
        return CompletionSlot::Procedure;
    }
    if matches!(
        clause,
        "use"
            | "mssql-database-name"
            | "mysql-drop-database-name"
            | "drop-database-name"
            | "alter-database-name"
    ) {
        return CompletionSlot::Database;
    }
    if matches!(
        clause,
        "mssql-schema-name"
            | "mysql-schema-name"
            | "drop-schema-name"
            | "alter-schema-name"
    ) {
        return CompletionSlot::Schema;
    }
    if matches!(
        clause,
        "mssql-data-type" | "mssql-declare-type" | "mysql-data-type"
    ) {
        return CompletionSlot::DataType;
    }
    if matches!(
        clause,
        "mssql-create-index-columns"
            | "mssql-create-index-include-columns"
            | "mssql-insert-columns"
            | "mssql-bulk-columns"
            | "mssql-column-name"
            | "mssql-drop-column-name"
            | "mssql-constraint-columns"
            | "mssql-referenced-columns"
            | "mssql-merge-insert-columns"
            | "mssql-computed-expression"
            | "mysql-create-index-columns"
            | "mysql-index-columns"
            | "mysql-index-column-tail"
            | "mysql-referenced-columns"
            | "mysql-load-columns"
            | "mysql-load-set-columns"
            | "mysql-table-def-columns"
            | "mysql-alter-table-column-name"
            | "mysql-alter-column-name"
            | "mysql-change-old-column"
            | "mysql-modify-column-name"
            | "mysql-partition-columns"
            | "mysql-alter-order-columns"
            | "mysql-insert-columns"
            | "mysql-update-set-columns"
            | "mysql-assignment-columns"
            | "mysql-insert-assignment-columns"
            | "mysql-join-using-columns"
            | "mysql-describe-column"
            | "mysql-table-order-columns"
            | "mysql-dml-order-columns"
            | "mysql-values-columns"
            | "mysql-grant-columns"
            | "mysql-handler-where"
            | "mysql-window-spec-columns"
            | "mysql-json-table-columns"
            | "mysql-partition-expression"
            | "mysql-window-order-tail"
    ) {
        return CompletionSlot::ColumnName;
    }
    let kinds = relation_kinds_for_clause(clause);
    if kinds
        .iter()
        .any(|kind| matches!(kind, CompletionKind::Table | CompletionKind::View))
    {
        return CompletionSlot::Relation;
    }
    if matches!(
        clause,
        "select"
            | "where"
            | "on"
            | "set"
            | "order by"
            | "group by"
            | "having"
            | "returning"
            | "values"
            | "mssql-expression"
            | "mysql-expression"
            | "mysql-expression-columns"
    ) || super::mysql::is_mysql_column_clause(clause)
    {
        return CompletionSlot::Expression;
    }
    if is_keyword_only_clause(clause)
        || matches!(clause, "mssql-no-suggest" | "mysql-no-suggest")
    {
        return CompletionSlot::KeywordOnly;
    }
    if clause.ends_with("-name") || clause.ends_with("-object-name") {
        return CompletionSlot::ObjectName;
    }
    CompletionSlot::Unknown
}

pub fn relation_kinds_for_clause(clause: &str) -> Vec<CompletionKind> {
    if clause == "exec" || clause == "execute" || clause == "call" {
        vec![CompletionKind::Procedure]
    } else if clause == "use" {
        vec![CompletionKind::Database]
    } else if [
        "from",
        "join",
        "into",
        "update",
        "table",
        "view",
        "create-index-on",
        "create-trigger-on",
        "mssql-table-name",
        "mssql-trigger-target",
        "mssql-merge-target",
        "mssql-merge-source",
    ]
    .contains(&clause)
        || matches!(
            clause,
            "mysql-insert-target"
                | "mysql-insert-target-only"
                | "mysql-replace-target"
                | "mysql-replace-target-only"
                | "mysql-update-target"
                | "mysql-update-target-only"
                | "mysql-delete-target"
                | "mysql-delete-target-only"
                | "mysql-delete-from-target"
                | "mysql-delete-using"
                | "mysql-handler-start"
                | "mysql-load-table"
                | "mysql-create-table-like"
                | "mysql-create-index-on"
                | "mysql-create-trigger-on"
                | "mysql-fk-references-table"
                | "mysql-grant-table"
                | "mysql-grant-on"
                | "mysql-show-table"
                | "mysql-show-table-name"
                | "mysql-show-create-table"
                | "mysql-show-create-view"
                | "mysql-show-create-routine"
                | "mysql-show-create-trigger"
                | "mysql-describe-table"
                | "mysql-maintenance-table"
                | "mysql-lock-table"
                | "mysql-drop-table-name"
                | "mysql-drop-table-target"
                | "mysql-drop-view-name"
                | "mysql-drop-procedure-name"
                | "mysql-drop-function-name"
                | "mysql-drop-trigger-name"
                | "mysql-truncate-table"
                | "mysql-alter-table-name"
                | "mysql-show-database"
                | "mysql-rename-table-name"
                | "mysql-optimizer-hint-table"
                | "mysql-flush-tables-tail"
        )
    {
        vec![CompletionKind::Table, CompletionKind::View]
    } else {
        Vec::new()
    }
}

const COLUMN_CLAUSES: &[&str] = &[
    "select",
    "where",
    "on",
    "set",
    "order by",
    "group by",
    "having",
    "returning",
    "values",
    "mssql-create-index-columns",
    "mssql-create-index-include-columns",
];
const TABLE_CLAUSES: &[&str] = &["from", "join", "into", "update", "table", "view"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompletionExpectation {
    pub columns: bool,
    pub tables: bool,
    pub procedures: bool,
    pub schemas: bool,
    pub databases: bool,
    pub join_on: bool,
    pub column_names: bool,
}

pub fn completion_expectation(context: &CompletionContext) -> CompletionExpectation {
    let clause = context.clause.as_str();
    let table_position = TABLE_CLAUSES.contains(&clause)
        || matches!(
            clause,
            "mysql-insert-target"
                | "mysql-insert-target-only"
                | "mysql-replace-target"
                | "mysql-replace-target-only"
                | "mysql-update-target"
                | "mysql-update-target-only"
                | "mysql-delete-target"
                | "mysql-delete-target-only"
                | "mysql-delete-from-target"
                | "mysql-delete-using"
                | "mysql-handler-start"
                | "mysql-load-table"
                | "mysql-create-table-like"
                | "mysql-create-index-on"
                | "mysql-create-trigger-on"
                | "mysql-fk-references-table"
                | "mysql-grant-table"
                | "mysql-grant-on"
                | "mysql-show-table"
                | "mysql-show-table-name"
                | "mysql-show-create-table"
                | "mysql-show-create-view"
                | "mysql-show-create-routine"
                | "mysql-show-create-trigger"
                | "mysql-describe-table"
                | "mysql-maintenance-table"
                | "mysql-lock-table"
                | "mysql-drop-table-name"
                | "mysql-drop-table-target"
                | "mysql-drop-view-name"
                | "mysql-drop-procedure-name"
                | "mysql-drop-function-name"
                | "mysql-drop-trigger-name"
                | "mysql-truncate-table"
                | "mysql-alter-table-name"
                | "mysql-show-database"
                | "mysql-rename-table-name"
                | "mysql-optimizer-hint-table"
                | "mysql-flush-tables-tail"
        );
    CompletionExpectation {
        columns: context.insert_column_list
            || COLUMN_CLAUSES.contains(&clause)
            || super::mysql::is_mysql_column_clause(clause),
        tables: table_position,
        procedures: clause == "exec" || clause == "execute",
        schemas: table_position,
        databases: table_position
            || clause == "use"
            || clause == "mysql-drop-database-name",
        join_on: clause == "on",
        column_names: context.insert_column_list,
    }
}

/// Default presentation priority (smaller comes first).
pub fn completion_kind_priority(kind: CompletionKind) -> i32 {
    match kind {
        CompletionKind::Snippet | CompletionKind::Column | CompletionKind::Variable => 0,
        CompletionKind::Index => 1,
        CompletionKind::Alias => 1,
        CompletionKind::Table => 2,
        CompletionKind::View => 3,
        CompletionKind::Procedure => 4,
        CompletionKind::Schema => 5,
        CompletionKind::Database => 6,
        CompletionKind::Function => 7,
        CompletionKind::Keyword | CompletionKind::Type => 8,
    }
}

fn kind_score(kind: CompletionKind) -> i64 {
    match kind {
        CompletionKind::Variable => 125,
        CompletionKind::Column => 120,
        CompletionKind::Index => 115,
        CompletionKind::Alias => 110,
        CompletionKind::Snippet => 105,
        CompletionKind::Table => 100,
        CompletionKind::View => 95,
        CompletionKind::Procedure => 85,
        CompletionKind::Schema => 60,
        CompletionKind::Database => 50,
        CompletionKind::Function => 30,
        CompletionKind::Keyword | CompletionKind::Type => 10,
    }
}

pub fn completion_kind_label(kind: CompletionKind) -> &'static str {
    match kind {
        CompletionKind::Keyword => "关键字",
        CompletionKind::Function => "函数",
        CompletionKind::Type => "类型",
        CompletionKind::Table => "表",
        CompletionKind::View => "视图",
        CompletionKind::Procedure => "存储过程",
        CompletionKind::Column => "列",
        CompletionKind::Variable => "变量",
        CompletionKind::Index => "索引",
        CompletionKind::Alias => "别名",
        CompletionKind::Schema => "Schema",
        CompletionKind::Database => "数据库",
        CompletionKind::Snippet => "片段",
    }
}

const KEYWORD_ONLY_CLAUSES: &[&str] = &[
    "create",
    "alter",
    "drop",
    "truncate",
    "replace",
    "merge",
    "grant",
    "revoke",
    "show",
    "describe",
    "explain",
    "analyze",
    "begin",
    "start",
    "commit",
    "rollback",
    "savepoint",
    "release",
    "with",
    "union",
    "intersect",
    "except",
    "declare",
    "delete",
    "insert",
    "values",
    "create-index-after-name",
    "create-index-using",
    "create-trigger-after-name",
    "create-trigger-timing",
    "create-trigger-event",
    "create-trigger-tail",
    "create-view-as",
    "create-view-after-name",
    "statement-start",
    "alter-table-action",
    "alter-table-add",
    "alter-table-drop",
    "routine-after-name",
    "create-object-options",
    "query-hint-parameterization",
];

pub const MSSQL_TABLE_HINTS: &[(&str, &str)] = &[
    ("NOLOCK", "不发出共享锁，允许脏读（READ UNCOMMITTED）"),
    ("READUNCOMMITTED", "允许脏读"),
    ("HOLDLOCK", "可串行化隔离级别，等价于 SERIALIZABLE"),
    ("UPDLOCK", "读取时持有更新锁直到事务结束"),
    ("ROWLOCK", "使用行级锁"),
    ("PAGLOCK", "使用页级锁"),
    ("TABLOCK", "使用表级共享锁"),
    ("TABLOCKX", "对表使用排他锁"),
    ("READPAST", "跳过已锁定的行"),
    ("READCOMMITTED", "使用提交读隔离级别"),
    ("READCOMMITTEDLOCK", "使用提交读锁，不读取行版本"),
    ("SERIALIZABLE", "使用可串行化隔离级别"),
    ("REPEATABLEREAD", "使用可重复读隔离级别"),
    ("SNAPSHOT", "使用快照隔离（行版本控制）"),
    ("XLOCK", "持有排他锁直到事务结束"),
    ("NOEXPAND", "对索引视图不使用索引视图扩展"),
    ("INDEX", "指定使用的索引：INDEX (index_name)"),
    ("FORCESEEK", "强制优化器使用索引查找"),
    ("FORCESCAN", "强制优化器使用索引扫描"),
    ("KEEPIDENTITY", "批量导入时保留 identity 值"),
    ("KEEPDEFAULTS", "批量导入时保留列默认值"),
    ("IGNORE_CONSTRAINTS", "批量导入时忽略约束检查"),
    ("IGNORE_TRIGGERS", "批量导入时忽略触发器"),
    (
        "SPATIAL_WINDOW_MAX_CELLS",
        "空间索引查询使用的窗口最大单元格数",
    ),
];

pub const MSSQL_QUERY_HINTS: &[(&str, &str)] = &[
    ("RECOMPILE", "每次都重新编译查询计划"),
    ("MAXDOP", "限制最大并行度：MAXDOP n"),
    ("MAXRECURSION", "限制 CTE 递归次数：MAXRECURSION n"),
    ("OPTIMIZE FOR UNKNOWN", "按平均分布优化参数"),
    ("OPTIMIZE FOR", "为指定参数值优化：OPTIMIZE FOR (@var = value)"),
    ("USE PLAN", "使用指定的执行计划：USE PLAN N'...'"),
    ("FORCE ORDER", "强制按 FROM 子句顺序连接"),
    ("KEEP PLAN", "减少统计信息变化导致的重新编译"),
    ("KEEPFIXED PLAN", "禁止因统计信息变化而重新编译"),
    ("EXPAND VIEWS", "展开索引视图"),
    ("FAST", "优先返回前 n 行：FAST n"),
    ("HASH JOIN", "使用哈希连接"),
    ("LOOP JOIN", "使用嵌套循环连接"),
    ("MERGE JOIN", "使用合并连接"),
    ("HASH UNION", "使用哈希联合"),
    ("CONCAT UNION", "使用拼接联合"),
    ("MERGE UNION", "使用合并联合"),
    ("HASH GROUP", "使用哈希聚合"),
    ("ORDER GROUP", "按顺序聚合"),
    ("MERGE GROUP", "使用合并聚合"),
    ("QUERYTRACEON", "启用跟踪标志：QUERYTRACEON n"),
    ("LABEL", "为查询添加标签：LABEL = '...'"),
    ("USE HINT", "启用查询提示：USE HINT('...')"),
    ("DISABLE_OPTIMIZER_ROWGOAL", "禁用行目标优化"),
    (
        "IGNORE_NONCLUSTERED_COLUMNSTORE_INDEX",
        "忽略非聚集列存储索引",
    ),
    ("ROBUST PLAN", "强制使用健壮的执行计划"),
    ("NO_PERFORMANCE_SPOOL", "禁用性能 spool 运算符"),
    ("ENABLE_QUERY_OPTIMIZER_HOTFIXES", "启用查询优化器热修复"),
    ("PARAMETERIZATION", "参数化选项：SIMPLE 或 FORCED"),
];

fn hint_candidates(hints: &[(&str, &str)]) -> Vec<CompletionCandidate> {
    hints
        .iter()
        .enumerate()
        .map(|(index, (label, detail))| {
            let mut item = CompletionCandidate::new(*label, CompletionKind::Keyword);
            item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            item.detail = Some((*detail).to_string());
            item.boost = 500 - (index as i32) * 5;
            item
        })
        .collect()
}

/// Clauses where only a small, syntax-specific set of keywords makes sense.
/// Returns `None` for open-ended keyword contexts that should show the whole
/// dialect keyword list.
fn keyword_clause_allowed(clause: &str) -> Option<&'static [&'static str]> {
    match clause {
        "create-index-after-name" | "create-trigger-after-name" => Some(&["ON"]),
        "create-index-using" => Some(&["BTREE", "HASH"]),
        "create-trigger-timing" => Some(&["BEFORE", "AFTER"]),
        "create-trigger-event" => Some(&["INSERT", "UPDATE", "DELETE"]),
        "create-trigger-tail" => Some(&[
            "FOR", "AFTER", "INSTEAD", "OF", "WITH", "AS", "ON", "EACH", "ROW", "BEGIN",
        ]),
        "create-view-after-name" => Some(&["AS"]),
        "create-view-as" => Some(&["SELECT", "WITH"]),
        "statement-start" => Some(&[
            "SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "BEGIN", "DECLARE", "SET", "IF",
            "RETURN", "EXEC", "EXECUTE", "PRINT",
        ]),
        "alter-table-action" => Some(ALTER_TABLE_ACTIONS),
        "alter-table-add" => Some(&[
            "COLUMN", "CONSTRAINT", "INDEX", "KEY", "FULLTEXT", "SPATIAL", "PRIMARY", "FOREIGN",
            "UNIQUE", "CHECK", "DEFAULT", "PARTITION",
        ]),
        "alter-table-drop" => Some(&[
            "COLUMN", "CONSTRAINT", "INDEX", "KEY", "PRIMARY", "FOREIGN", "PARTITION",
        ]),
        "routine-after-name" => Some(&["AS", "EXTERNAL", "LANGUAGE", "RETURNS", "WITH"]),
        "query-hint-parameterization" => Some(&["SIMPLE", "FORCED"]),
        "create-object-options" => Some(&[
            "WITH", "FROM", "AS", "START", "INCREMENT", "MINVALUE", "MAXVALUE", "CYCLE",
            "CACHE", "COLLATE", "CHARACTER", "CHARSET", "AUTHORIZATION", "DEFAULT", "SCHEMA",
            "OWNER", "TO", "PASSWORD", "CHECK_POLICY", "ENCRYPTION",
        ]),
        _ => None,
    }
}

fn is_keyword_only_clause(clause: &str) -> bool {
    KEYWORD_ONLY_CLAUSES.contains(&clause)
}

/// Clauses where the previous identifier is complete and the next token
/// should be a keyword, so whitespace alone opens completion.
fn clause_expects_keyword_after_identifier(clause: &str) -> bool {
    matches!(
        clause,
        "create-index-after-name"
            | "create-index-using"
            | "create-trigger-after-name"
            | "create-trigger-timing"
            | "create-trigger-event"
            | "create-trigger-tail"
            | "create-view-after-name"
            | "create-view-as"
            | "statement-start"
            | "alter-table-action"
            | "alter-table-add"
            | "alter-table-drop"
            | "routine-after-name"
            | "create-object-options"
    )
}

/// Keywords that most naturally follow a statement keyword get a boost so
/// they stay at the top of the list instead of being lost in the full SQL
/// keyword table.
fn keyword_clause_boost(clause: &str, label: &str) -> i32 {
    let upper = label.to_ascii_uppercase();
    let next: &[&str] = match clause {
        "create" => &[
            "TABLE", "VIEW", "INDEX", "PROCEDURE", "PROC", "FUNCTION", "TRIGGER", "DATABASE",
            "SCHEMA", "TEMPORARY", "UNIQUE", "OR", "ALTER", "USER", "ROLE", "LOGIN", "SEQUENCE",
            "TYPE", "AGGREGATE", "RULE", "SYNONYM",
        ],
        "alter" => &[
            "TABLE", "VIEW", "INDEX", "PROCEDURE", "PROC", "FUNCTION", "TRIGGER", "DATABASE",
            "SCHEMA", "USER", "ROLE", "LOGIN", "SEQUENCE", "TYPE", "COLUMN", "ADD", "DROP",
            "ALTER", "AUTHORIZATION",
        ],
        "drop" => &[
            "TABLE", "VIEW", "INDEX", "PROCEDURE", "PROC", "FUNCTION", "TRIGGER", "DATABASE",
            "SCHEMA", "USER", "ROLE", "LOGIN", "SEQUENCE", "TYPE", "COLUMN", "CONSTRAINT",
            "DEFAULT", "SYNONYM",
        ],
        "insert" => &[
            "INTO",
            "IGNORE",
            "OVERWRITE",
            "LOW_PRIORITY",
            "DELAYED",
            "HIGH_PRIORITY",
        ],
        "select" => &[
            "DISTINCT",
            "DISTINCTROW",
            "ALL",
            "HIGH_PRIORITY",
            "STRAIGHT_JOIN",
            "SQL_SMALL_RESULT",
            "SQL_BIG_RESULT",
            "SQL_BUFFER_RESULT",
            "SQL_NO_CACHE",
            "SQL_CALC_FOUND_ROWS",
            "INTO",
        ],
        "replace" => &["INTO", "LOW_PRIORITY", "DELAYED"],
        "delete" => &["FROM", "IGNORE", "LOW_PRIORITY", "QUICK"],
        "truncate" => &["TABLE"],
        "merge" => &["INTO", "USING", "WITH", "TOP"],
        "grant" => &[
            "SELECT", "INSERT", "UPDATE", "DELETE", "ALL", "EXECUTE", "USAGE", "CREATE", "DROP",
            "ALTER", "REFERENCES", "INDEX", "TRIGGER", "ON", "TO", "WITH", "GRANT", "OPTION",
            "PROCEDURE", "FUNCTION",
        ],
        "revoke" => &[
            "SELECT", "INSERT", "UPDATE", "DELETE", "ALL", "EXECUTE", "USAGE", "CREATE", "DROP",
            "ALTER", "REFERENCES", "INDEX", "TRIGGER", "ON", "FROM", "GRANT", "OPTION",
            "PROCEDURE", "FUNCTION",
        ],
        "show" => &[
            "TABLES", "DATABASES", "SCHEMAS", "COLUMNS", "FIELDS", "INDEX", "INDEXES", "KEYS",
            "CREATE", "VARIABLES", "STATUS", "PROCESSLIST", "GRANTS", "TRIGGERS", "PROCEDURE",
            "FUNCTION", "PROCEDURES", "FUNCTIONS", "EVENTS", "ENGINES", "COLLATION", "CHARSET",
            "WARNINGS", "ERRORS", "FULL", "GLOBAL", "SESSION", "LIKE", "WHERE", "TABLE",
        ],
        "describe" | "explain" => &[
            "SELECT", "INSERT", "UPDATE", "DELETE", "REPLACE", "TABLE", "QUERY", "PLAN",
            "ANALYZE", "FORMAT", "EXTENDED", "PARTITIONS",
        ],
        "begin" | "start" => &[
            "TRANSACTION",
            "WORK",
            "DEFERRED",
            "IMMEDIATE",
            "EXCLUSIVE",
            "DISTRIBUTED",
            "TRAN",
        ],
        "commit" | "rollback" => &["TRANSACTION", "WORK", "TRAN"],
        "savepoint" => &["TRANSACTION"],
        "with" => &["RECURSIVE"],
        "union" | "intersect" | "except" => &["ALL", "SELECT", "DISTINCT"],
        "values" => &["NULL", "DEFAULT"],
        "declare" => &["CURSOR", "TABLE", "LOCAL", "GLOBAL"],
        "create-index-after-name" | "create-trigger-after-name" => &["ON"],
        "create-view-after-name" => &["AS"],
        "create-index-using" => &["BTREE", "HASH"],
        "create-trigger-timing" => &["BEFORE", "AFTER"],
        "create-trigger-event" => &["INSERT", "UPDATE", "DELETE"],
        "create-trigger-tail" => &[
            "FOR", "AFTER", "INSTEAD", "OF", "WITH", "AS", "ON", "EACH", "ROW", "BEGIN",
        ],
        "create-view-as" | "statement-start" => &[
            "SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "BEGIN", "DECLARE", "SET", "IF",
            "RETURN", "EXEC", "EXECUTE", "PRINT",
        ],
        "alter-table-action" => &[
            "ADD", "ALTER", "COLUMN", "CONSTRAINT", "CHECK", "NOCHECK", "ENABLE", "DISABLE",
            "DROP", "RENAME", "SWITCH", "SET", "WITH", "CHANGE", "MODIFY", "CONVERT", "ENGINE",
            "AUTO_INCREMENT", "COMMENT", "ALGORITHM", "LOCK", "FORCE", "ORDER", "DISCARD",
            "IMPORT",
        ],
        "alter-table-add" => &[
            "COLUMN", "CONSTRAINT", "INDEX", "KEY", "FULLTEXT", "SPATIAL", "PRIMARY", "FOREIGN",
            "UNIQUE", "CHECK", "DEFAULT", "PARTITION",
        ],
        "alter-table-drop" => &[
            "COLUMN", "CONSTRAINT", "INDEX", "KEY", "PRIMARY", "FOREIGN", "PARTITION",
        ],
        "routine-after-name" => &["AS", "EXTERNAL", "LANGUAGE", "RETURNS", "WITH"],
        "create-object-options" => &[
            "WITH", "FROM", "AS", "START", "INCREMENT", "MINVALUE", "MAXVALUE", "CYCLE",
            "CACHE", "COLLATE", "CHARACTER", "CHARSET", "AUTHORIZATION", "DEFAULT", "SCHEMA",
            "OWNER", "TO", "PASSWORD", "CHECK_POLICY", "ENCRYPTION",
        ],
        _ => &[],
    };
    if next.contains(&upper.as_str()) {
        500
    } else {
        0
    }
}

/// Base candidates from the cursor context (keywords/functions/objects/schemas).
pub fn completion_candidates_for_context(
    context: &CompletionContext,
    groups: &CompletionGroups,
) -> Vec<CompletionCandidate> {
    completion_candidates_for_context_with_dialect(context, groups, None)
}

pub fn completion_candidates_for_context_with_dialect(
    context: &CompletionContext,
    groups: &CompletionGroups,
    dialect: Option<Dialect>,
) -> Vec<CompletionCandidate> {
    if context.insert_column_list {
        return Vec::new();
    }
    if !context.qualifier.is_empty() || context.wildcard {
        return Vec::new();
    }
    if let Some(items) = super::mysql::candidates(&context.clause, dialect) {
        return items;
    }
    if let Some(items) = super::mssql::mssql_candidates(&context.clause) {
        return items;
    }
    if context.clause == "mssql-database-name" {
        return groups
            .databases
            .iter()
            .map(|label| {
                let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Database);
                item.priority = Some(completion_kind_priority(CompletionKind::Database));
                item
            })
            .collect();
    }
    if context.clause == "mssql-schema-name" {
        return groups
            .schemas
            .iter()
            .map(|label| {
                let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Schema);
                item.priority = Some(completion_kind_priority(CompletionKind::Schema));
                item
            })
            .collect();
    }
    if context.clause == "dbcc" || context.clause == "dbcc-with" {
        let labels: &[&str] = if context.clause == "dbcc" {
            DBCC_COMMANDS
        } else {
            DBCC_OPTIONS
        };
        return labels
            .iter()
            .map(|label| {
                let mut item = CompletionCandidate::new(*label, CompletionKind::Keyword);
                item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
                item.boost = 20;
                item
            })
            .collect();
    }
    if context.clause == "table-hint" {
        return hint_candidates(MSSQL_TABLE_HINTS);
    }
    if context.clause == "query-hint" {
        return hint_candidates(MSSQL_QUERY_HINTS);
    }
    if matches!(
        context.clause.as_str(),
        "create-table-name"
            | "create-table-def"
            | "create-view-name"
            | "create-index-name"
            | "create-index-columns"
            | "create-index-column-list"
            | "create-trigger-name"
            | "create-routine-name"
            | "create-object-name"
            | "alter-table-column-name"
            | "alter-table-constraint-name"
            | "alter-index-name"
            | "alter-object-name"
            | "drop-object-name"
            | "drop-index-name"
            | "alter-trigger-name"
            | "create-table-columns"
            | "mssql-create-index-columns"
            | "mssql-create-index-include-columns"
            | "table-hint-paren"
            | "option"
            | "hint-argument"
    ) {
        return Vec::new();
    }
    match context.clause.as_str() {
        "alter-table-name" | "drop-table-name" | "truncate-table-name" => {
            return groups
                .objects
                .iter()
                .filter(|object| object.kind == CompletionKind::Table)
                .map(|object| {
                    let mut item = CompletionCandidate::new(object.name.clone(), object.kind);
                    item.priority = Some(completion_kind_priority(object.kind));
                    item.schema = object.schema.clone();
                    item
                })
                .collect();
        }
        "alter-view-name" | "drop-view-name" => {
            return groups
                .objects
                .iter()
                .filter(|object| object.kind == CompletionKind::View)
                .map(|object| {
                    let mut item = CompletionCandidate::new(object.name.clone(), object.kind);
                    item.priority = Some(completion_kind_priority(object.kind));
                    item.schema = object.schema.clone();
                    item
                })
                .collect();
        }
        "alter-procedure-name" | "drop-procedure-name" => {
            return groups
                .objects
                .iter()
                .filter(|object| object.kind == CompletionKind::Procedure)
                .map(|object| {
                    let mut item = CompletionCandidate::new(object.name.clone(), object.kind);
                    item.priority = Some(completion_kind_priority(object.kind));
                    item.schema = object.schema.clone();
                    item
                })
                .collect();
        }
        "alter-function-name" | "drop-function-name" => {
            return groups
                .objects
                .iter()
                .filter(|object| object.kind == CompletionKind::Function)
                .map(|object| {
                    let mut item = CompletionCandidate::new(object.name.clone(), object.kind);
                    item.priority = Some(completion_kind_priority(object.kind));
                    item.schema = object.schema.clone();
                    item
                })
                .collect();
        }
        "drop-database-name" => {
            return groups
                .databases
                .iter()
                .map(|label| {
                    let mut item =
                        CompletionCandidate::new(label.clone(), CompletionKind::Database);
                    item.priority = Some(completion_kind_priority(CompletionKind::Database));
                    item
                })
                .collect();
        }
        "drop-schema-name" | "alter-schema-name" => {
            return groups
                .schemas
                .iter()
                .map(|label| {
                    let mut item =
                        CompletionCandidate::new(label.clone(), CompletionKind::Schema);
                    item.priority = Some(completion_kind_priority(CompletionKind::Schema));
                    item
                })
                .collect();
        }
        "alter-database-name" => {
            return groups
                .databases
                .iter()
                .map(|label| {
                    let mut item =
                        CompletionCandidate::new(label.clone(), CompletionKind::Database);
                    item.priority = Some(completion_kind_priority(CompletionKind::Database));
                    item
                })
                .collect();
        }
        _ => {}
    }
    let kinds = relation_kinds_for_clause(&context.clause);
    if context.clause == "use" {
        return groups
            .databases
            .iter()
            .map(|label| {
                let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Database);
                item.priority = Some(completion_kind_priority(CompletionKind::Database));
                item
            })
            .collect();
    }
    if !kinds.is_empty() {
        let mut candidates: Vec<CompletionCandidate> = groups
            .objects
            .iter()
            .filter(|object| kinds.contains(&object.kind))
            .map(|object| {
                let mut item = CompletionCandidate::new(object.name.clone(), object.kind);
                item.priority = Some(completion_kind_priority(object.kind));
                item.schema = object.schema.clone();
                item
            })
            .collect();
        if kinds.contains(&CompletionKind::Table) {
            for label in &groups.schemas {
                let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Schema);
                item.priority = Some(completion_kind_priority(CompletionKind::Schema));
                candidates.push(item);
            }
            for label in &groups.databases {
                let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Database);
                item.priority = Some(completion_kind_priority(CompletionKind::Database));
                candidates.push(item);
            }
        }
        return candidates;
    }
    if is_keyword_only_clause(&context.clause) {
        if let Some(allowed) = keyword_clause_allowed(&context.clause) {
            return allowed
                .iter()
                .filter(|label| {
                    groups
                        .keywords
                        .iter()
                        .any(|keyword| keyword.eq_ignore_ascii_case(label))
                })
                .enumerate()
                .map(|(index, label)| {
                    let mut item =
                        CompletionCandidate::new((*label).to_string(), CompletionKind::Keyword);
                    item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
                    item.boost = 500 - (index as i32) * 5;
                    item
                })
                .collect();
        }
        return groups
            .keywords
            .iter()
            .map(|label| {
                let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Keyword);
                item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
                item.boost = keyword_clause_boost(&context.clause, label);
                item
            })
            .collect();
    }
    let mut items = Vec::new();
    let modifier_filtered = matches!(
        context.clause.as_str(),
        "where" | "having" | "group by" | "order by" | "on" | "set" | "mysql-expression"
    );
    let mssql_expr_clause = dialect == Some(Dialect::MsSql)
        && matches!(
            context.clause.as_str(),
            "where" | "having" | "group by" | "order by" | "on" | "set"
        );
    for label in groups.keywords.iter() {
        if modifier_filtered
            && matches!(
                label.to_ascii_uppercase().as_str(),
                "ALL"
                    | "DISTINCT"
                    | "DISTINCTROW"
                    | "HIGH_PRIORITY"
                    | "STRAIGHT_JOIN"
                    | "SQL_SMALL_RESULT"
                    | "SQL_BIG_RESULT"
                    | "SQL_BUFFER_RESULT"
                    | "SQL_NO_CACHE"
                    | "SQL_CALC_FOUND_ROWS"
                    | "INTO"
            )
        {
            continue;
        }
        if mssql_expr_clause
            && matches!(
                label.to_ascii_uppercase().as_str(),
                "ALTER"
                    | "DATABASE"
                    | "CREATE"
                    | "DROP"
                    | "EXEC"
                    | "EXECUTE"
                    | "GRANT"
                    | "DENY"
                    | "REVOKE"
                    | "BACKUP"
                    | "RESTORE"
                    | "DBCC"
                    | "TRUNCATE"
                    | "MERGE"
                    | "DECLARE"
                    | "PRINT"
                    | "RAISERROR"
                    | "THROW"
                    | "WAITFOR"
                    | "BEGIN"
                    | "COMMIT"
                    | "ROLLBACK"
                    | "SAVE"
                    | "USE"
                    | "KILL"
                    | "SHUTDOWN"
                    | "RECONFIGURE"
                    | "CHECKPOINT"
                    | "OPEN"
                    | "CLOSE"
                    | "DEALLOCATE"
                    | "FETCH"
            )
        {
            continue;
        }
        let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Keyword);
        item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
        item.boost = keyword_clause_boost(&context.clause, label);
        items.push(item);
    }
    for label in groups.functions.iter() {
        let mut item = CompletionCandidate::new(label.clone(), CompletionKind::Function);
        item.priority = Some(completion_kind_priority(CompletionKind::Function));
        items.push(item);
    }
    items
}

pub fn snippet_scope_for_dialect(dialect: Option<Dialect>) -> Option<SnippetScope> {
    match dialect {
        Some(Dialect::MsSql) => Some(SnippetScope::MsSql),
        Some(Dialect::MySql) | Some(Dialect::MariaDb) => Some(SnippetScope::MySql),
        Some(Dialect::Sqlite) => Some(SnippetScope::Sqlite),
        None => None,
    }
}

pub fn snippet_detail(name: &str, sql: &str) -> String {
    let name = name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    let first_line = sql
        .split(['\r', '\n'])
        .next()
        .unwrap_or("")
        .replace("$CURSOR$", "")
        .replace("{{cursor}}", "")
        .replace("{{selection}}", "")
        .replace("$SELECTEDTEXT$", "")
        .replace("$SELECTIONSTART$", "")
        .replace("$SELECTIONEND$", "");
    first_line.trim().chars().take(60).collect()
}

/// Snippet candidates: only when there is a typed prefix, not in strings/comments,
/// not qualified and not wildcard.
pub fn completion_snippet_candidates(
    snippets: &[SnippetInfo],
    context: &CompletionContext,
    dialect: Option<Dialect>,
) -> Vec<CompletionCandidate> {
    let needle = context.needle.trim();
    if needle.is_empty() || context.in_literal || !context.qualifier.is_empty() || context.wildcard
    {
        return Vec::new();
    }
    if context
        .prefix
        .chars()
        .any(|character| matches!(character, '[' | ']' | '`' | '"'))
    {
        return Vec::new();
    }
    let scope = snippet_scope_for_dialect(dialect);
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    let needle_lower = needle.to_lowercase();
    let needle_chars = needle.chars().count();
    for snippet in snippets {
        if !snippet.enabled {
            continue;
        }
        if snippet.scope != SnippetScope::All && Some(snippet.scope) != scope {
            continue;
        }
        let prefix = snippet.prefix.trim();
        if prefix.is_empty() || snippet.body.trim().is_empty() {
            continue;
        }
        if needle_chars < 2 && prefix.to_lowercase() != needle_lower {
            continue;
        }
        let key = prefix.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let detail = snippet_detail(&snippet.name, &snippet.body);
        let mut item = CompletionCandidate::new(prefix.to_string(), CompletionKind::Snippet);
        item.detail = Some(if detail.is_empty() {
            "片段".into()
        } else {
            detail
        });
        item.insert_text = Some(snippet.body.clone());
        item.priority = Some(completion_kind_priority(CompletionKind::Snippet));
        item.boost = snippet.boost;
        item.snippet_id = snippet.id.clone();
        result.push(item);
    }
    result
}

pub fn find_snippet_for_prefix<'a>(
    snippets: &'a [SnippetInfo],
    prefix: &str,
    dialect: Option<Dialect>,
) -> Option<&'a SnippetInfo> {
    let needle = prefix.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    let scope = snippet_scope_for_dialect(dialect);
    snippets.iter().find(|snippet| {
        snippet.enabled
            && (snippet.scope == SnippetScope::All || Some(snippet.scope) == scope)
            && snippet.prefix.trim().to_lowercase() == needle
    })
}

pub const DBCC_COMMANDS: &[&str] = &[
    "CHECKALLOC",
    "CHECKCATALOG",
    "CHECKCONSTRAINTS",
    "CHECKDB",
    "CHECKFILEGROUP",
    "CHECKIDENT",
    "CHECKPRIMARYFILE",
    "CHECKSTORAGE",
    "CHECKTABLE",
    "CLEANTABLE",
    "CLONEDATABASE",
    "DBINFO",
    "DBREINDEX",
    "DBREPAIR",
    "DROPCLEANBUFFERS",
    "FLUSHAUTHCACHE",
    "FLUSHPROCINDB",
    "FREEPROCCACHE",
    "FREESESSIONCACHE",
    "FREESYSTEMCACHE",
    "FREETABLECACHE",
    "HELP",
    "IND",
    "INDEXDEFRAG",
    "INPUTBUFFER",
    "LOGINFO",
    "OPENTRAN",
    "OUTPUTBUFFER",
    "PAGE",
    "PINTABLE",
    "PROCCACHE",
    "REINDEX",
    "SHOWCONTIG",
    "SHOWSTATISTICS",
    "SHOW_STATISTICS",
    "SHRINKDATABASE",
    "SHRINKFILE",
    "SQLPERF",
    "TRACEOFF",
    "TRACEON",
    "TRACESTATUS",
    "UNPINTABLE",
    "UPDATEUSAGE",
    "USEROPTIONS",
    "WRITETRACEFILE",
];

pub const DBCC_OPTIONS: &[&str] = &[
    "ALL_ERRORMSGS",
    "DATA_PURITY",
    "ESTIMATEONLY",
    "EXTENDED_LOGICAL_CHECKS",
    "HISTOGRAM",
    "MAXDOP",
    "NO_INFOMSGS",
    "NOINDEX",
    "PHYSICAL_ONLY",
    "STAT_IO",
    "STAT_TIME",
    "TABLERESULT",
    "TABLERESULTS",
];

const COMMON_KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "GROUP", "ORDER", "BY", "HAVING", "JOIN", "LEFT", "RIGHT",
    "INNER", "OUTER", "FULL", "CROSS", "ON", "AS", "AND", "OR", "NOT", "NULL", "IS", "IN",
    "LIKE", "BETWEEN", "EXISTS", "CASE", "WHEN", "THEN", "ELSE", "END", "DISTINCT", "TOP",
    "LIMIT", "OFFSET", "UNION", "ALL", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
    "CREATE", "TABLE", "VIEW", "INDEX", "ALTER", "DROP", "ADD", "COLUMN", "PRIMARY", "KEY",
    "FOREIGN", "REFERENCES", "UNIQUE", "DEFAULT", "CHECK", "CONSTRAINT", "EXEC", "EXECUTE",
    "DECLARE", "BEGIN", "COMMIT", "ROLLBACK", "USE", "WITH", "RETURNING", "OVER", "PARTITION",
];

const RESERVED_KEYWORDS: &[&str] = &[
    "select",
    "from",
    "where",
    "join",
    "left",
    "right",
    "inner",
    "outer",
    "full",
    "cross",
    "on",
    "using",
    "group",
    "by",
    "order",
    "having",
    "limit",
    "offset",
    "union",
    "all",
    "insert",
    "into",
    "values",
    "update",
    "set",
    "delete",
    "create",
    "alter",
    "drop",
    "table",
    "view",
    "index",
    "as",
    "and",
    "or",
    "not",
    "null",
    "is",
    "in",
    "exists",
    "between",
    "like",
    "case",
    "when",
    "then",
    "else",
    "end",
    "with",
    "returning",
    "option",
    "output",
    "apply",
    "pivot",
    "unpivot",
    "for",
    "include",
    "when",
];

pub fn is_keyword(value: &str) -> bool {
    let lower = value.to_lowercase();
    RESERVED_KEYWORDS.contains(&lower.as_str())
}

pub fn unquote_identifier(value: &str) -> String {
    value
        .trim_start_matches(|character| matches!(character, '`' | '"' | '['))
        .trim_end_matches(|character| matches!(character, '`' | '"' | ']'))
        .to_string()
}

/// Strip an already-typed `schema.` prefix from an object name.
pub fn strip_schema_prefix(name: &str, schema: &str) -> String {
    let prefix = format!("{schema}.");
    if name.to_lowercase().starts_with(&prefix.to_lowercase()) {
        name[prefix.len()..].to_string()
    } else {
        name.to_string()
    }
}

/// Complete object name for MSSQL: always include schema, without duplicating it.
pub fn qualified_object_name(name: &str, schema: Option<&str>) -> String {
    let Some(schema) = schema.map(str::trim).filter(|schema| !schema.is_empty()) else {
        return name.to_string();
    };
    let prefix = format!("{schema}.");
    if name.to_lowercase().starts_with(&prefix.to_lowercase()) {
        name.to_string()
    } else {
        format!("{schema}.{name}")
    }
}

fn split_identifier(token: &str) -> Vec<String> {
    token
        .split('.')
        .map(|part| unquote_identifier(part.trim()))
        .filter(|part| !part.is_empty())
        .collect()
}

pub fn split_qualifier(value: &str) -> Vec<String> {
    split_identifier(value)
}

pub const SQL_FUNCTIONS_SQLITE: &[&str] = &[
    "COUNT", "SUM", "AVG", "MIN", "MAX", "COALESCE", "IFNULL", "NULLIF", "LENGTH", "SUBSTR",
    "UPPER", "LOWER", "TRIM", "DATE", "TIME", "DATETIME", "STRFTIME", "JULIANDAY", "ROUND",
    "ABS", "RANDOM", "TYPEOF", "JSON_EXTRACT",
];
pub const SQL_FUNCTIONS_MYSQL: &[&str] = &[
    // aggregate
    "COUNT", "SUM", "AVG", "MIN", "MAX", "GROUP_CONCAT", "STD", "STDDEV", "STDDEV_POP",
    "STDDEV_SAMP", "VARIANCE", "VAR_POP", "VAR_SAMP", "BIT_AND", "BIT_OR", "BIT_XOR",
    "JSON_ARRAYAGG", "JSON_OBJECTAGG", "ANY_VALUE",
    // window
    "ROW_NUMBER", "RANK", "DENSE_RANK", "NTILE", "LAG", "LEAD", "FIRST_VALUE", "LAST_VALUE",
    "NTH_VALUE", "CUME_DIST", "PERCENT_RANK",
    // string
    "CONCAT", "CONCAT_WS", "SUBSTRING", "SUBSTR", "LEFT", "RIGHT", "LENGTH", "CHAR_LENGTH",
    "UPPER", "LOWER", "TRIM", "LTRIM", "RTRIM", "REPLACE", "LOCATE", "INSTR", "LPAD", "RPAD",
    "REPEAT", "REVERSE", "FORMAT", "REGEXP_LIKE", "REGEXP_REPLACE", "REGEXP_SUBSTR",
    "REGEXP_INSTR", "FIND_IN_SET", "FIELD", "ELT", "QUOTE",
    // date/time
    "NOW", "CURDATE", "CURTIME", "CURRENT_TIMESTAMP", "CURRENT_DATE", "CURRENT_TIME",
    "DATE_ADD", "ADDDATE", "DATE_SUB", "SUBDATE", "DATEDIFF", "TIMESTAMPDIFF", "TIMESTAMPADD",
    "DATE_FORMAT", "STR_TO_DATE", "UNIX_TIMESTAMP", "FROM_UNIXTIME", "YEAR", "MONTH", "DAY",
    "HOUR", "MINUTE", "SECOND", "EXTRACT", "LAST_DAY", "MAKEDATE", "ADDTIME", "SUBTIME",
    // math
    "ABS", "CEIL", "CEILING", "FLOOR", "ROUND", "TRUNCATE", "MOD", "POW", "POWER", "SQRT",
    "RAND", "SIGN", "LOG", "LOG10", "LN", "EXP", "PI",
    // conditional / control flow
    "IF", "IFNULL", "NULLIF", "COALESCE", "CASE", "CAST", "CONVERT",
    // JSON
    "JSON_EXTRACT", "JSON_UNQUOTE", "JSON_OBJECT", "JSON_ARRAY", "JSON_CONTAINS",
    "JSON_CONTAINS_PATH", "JSON_KEYS", "JSON_LENGTH", "JSON_SET", "JSON_INSERT", "JSON_REPLACE",
    "JSON_REMOVE", "JSON_TYPE", "JSON_VALID", "JSON_SEARCH", "JSON_TABLE", "JSON_PRETTY",
    // system / information
    "DATABASE", "SCHEMA", "USER", "CURRENT_USER", "VERSION", "CONNECTION_ID",
    "LAST_INSERT_ID", "ROW_COUNT", "FOUND_ROWS", "BENCHMARK", "SLEEP", "GET_LOCK",
    "RELEASE_LOCK", "UUID", "MD5", "SHA1", "SHA2", "AES_ENCRYPT", "AES_DECRYPT",
    // spatial
    "ST_GeomFromText", "ST_AsText", "ST_Distance", "ST_Contains", "ST_Within", "ST_Intersects",
    "ST_Buffer", "POINT", "MBRContains",
];
pub const SQL_FUNCTIONS_MARIADB: &[&str] = &[
    "COUNT", "SUM", "AVG", "MIN", "MAX", "GROUP_CONCAT", "STD", "STDDEV", "STDDEV_POP",
    "STDDEV_SAMP", "VARIANCE", "VAR_POP", "VAR_SAMP", "BIT_AND", "BIT_OR", "BIT_XOR",
    "JSON_ARRAYAGG", "JSON_OBJECTAGG", "ROW_NUMBER", "RANK", "DENSE_RANK", "NTILE", "LAG",
    "LEAD", "FIRST_VALUE", "LAST_VALUE", "NTH_VALUE", "CUME_DIST", "PERCENT_RANK",
    "PERCENTILE_CONT", "PERCENTILE_DISC", "CONCAT", "CONCAT_WS", "SUBSTRING", "SUBSTR", "LEFT",
    "RIGHT", "LENGTH", "CHAR_LENGTH", "UPPER", "LOWER", "TRIM", "LTRIM", "RTRIM", "REPLACE",
    "LOCATE", "INSTR", "LPAD", "RPAD", "REPEAT", "REVERSE", "FORMAT", "REGEXP_LIKE",
    "REGEXP_REPLACE", "REGEXP_SUBSTR", "REGEXP_INSTR", "FIND_IN_SET", "FIELD", "ELT", "QUOTE",
    "NOW", "CURDATE", "CURTIME", "CURRENT_TIMESTAMP", "CURRENT_DATE", "CURRENT_TIME",
    "DATE_ADD", "ADDDATE", "DATE_SUB", "SUBDATE", "DATEDIFF", "TIMESTAMPDIFF", "TIMESTAMPADD",
    "DATE_FORMAT", "STR_TO_DATE", "UNIX_TIMESTAMP", "FROM_UNIXTIME", "YEAR", "MONTH", "DAY",
    "HOUR", "MINUTE", "SECOND", "EXTRACT", "LAST_DAY", "MAKEDATE", "ABS", "CEIL", "CEILING",
    "FLOOR", "ROUND", "TRUNCATE", "MOD", "POW", "POWER", "SQRT", "RAND", "SIGN", "LOG", "LOG10",
    "LN", "EXP", "PI", "IF", "IFNULL", "NULLIF", "COALESCE", "CASE", "CAST", "CONVERT",
    "JSON_EXTRACT", "JSON_UNQUOTE", "JSON_OBJECT", "JSON_ARRAY", "JSON_CONTAINS",
    "JSON_CONTAINS_PATH", "JSON_KEYS", "JSON_LENGTH", "JSON_SET", "JSON_INSERT", "JSON_REPLACE",
    "JSON_REMOVE", "JSON_TYPE", "JSON_VALID", "JSON_SEARCH", "JSON_TABLE", "DATABASE", "SCHEMA",
    "USER", "CURRENT_USER", "VERSION", "CONNECTION_ID", "LAST_INSERT_ID", "ROW_COUNT",
    "FOUND_ROWS", "BENCHMARK", "SLEEP", "GET_LOCK", "RELEASE_LOCK", "UUID", "MD5", "SHA1",
    "SHA2", "AES_ENCRYPT", "AES_DECRYPT", "ST_GeomFromText", "ST_AsText", "ST_Distance",
    "ST_Contains", "ST_Within", "ST_Intersects", "ST_Buffer", "POINT", "MBRContains", "SETVAL",
];
pub const SQL_FUNCTIONS_MSSQL: &[&str] = &[
    "COUNT",
    "SUM",
    "AVG",
    "MIN",
    "MAX",
    "COALESCE",
    "ISNULL",
    "NULLIF",
    "LEN",
    "CONCAT",
    "GETDATE",
    "SYSDATETIME",
    "DATEADD",
    "DATEDIFF",
    "FORMAT",
    "CONVERT",
    "CAST",
    "STRING_AGG",
    "JSON_VALUE",
    "JSON_QUERY",
    "ROUND",
    "ABS",
    "UPPER",
    "LOWER",
];

pub fn function_completions(dialect: Dialect) -> &'static [&'static str] {
    match dialect {
        Dialect::Sqlite => SQL_FUNCTIONS_SQLITE,
        Dialect::MySql => SQL_FUNCTIONS_MYSQL,
        Dialect::MariaDb => SQL_FUNCTIONS_MARIADB,
        Dialect::MsSql => SQL_FUNCTIONS_MSSQL,
    }
}

pub fn parse_server_version(version: Option<&str>) -> Option<(u32, u32)> {
    static VERSION_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d+)\.(\d+)").expect("version regex"));
    let captures = VERSION_RE.captures(version?)?;
    let major = captures.get(1)?.as_str().parse().ok()?;
    let minor = captures.get(2)?.as_str().parse().ok()?;
    Some((major, minor))
}

fn version_at_least(version: Option<&str>, major: u32, minor: u32) -> bool {
    match parse_server_version(version) {
        None => true,
        Some((actual_major, actual_minor)) => {
            actual_major > major || (actual_major == major && actual_minor >= minor)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SqlFeature {
    Cte,
    Window,
    Returning,
    Strict,
}

pub fn supports_sql_feature(
    dialect: Option<Dialect>,
    version: Option<&str>,
    feature: SqlFeature,
) -> bool {
    let Some(dialect) = dialect else {
        return true;
    };
    match feature {
        SqlFeature::Cte => match dialect {
            Dialect::MySql => version_at_least(version, 8, 0),
            Dialect::MariaDb => version_at_least(version, 10, 2),
            Dialect::Sqlite => version_at_least(version, 3, 8),
            Dialect::MsSql => true,
        },
        SqlFeature::Window => match dialect {
            Dialect::MySql => version_at_least(version, 8, 0),
            Dialect::MariaDb => version_at_least(version, 10, 2),
            Dialect::Sqlite => version_at_least(version, 3, 25),
            Dialect::MsSql => true,
        },
        SqlFeature::Returning => match dialect {
            Dialect::Sqlite => version_at_least(version, 3, 35),
            Dialect::MariaDb => version_at_least(version, 10, 5),
            _ => false,
        },
        SqlFeature::Strict => dialect == Dialect::Sqlite && version_at_least(version, 3, 37),
    }
}

static KEYWORD_COMPLETIONS_CACHE: LazyLock<
    Mutex<HashMap<(Option<Dialect>, Option<(u32, u32)>), Arc<[String]>>>,
> = LazyLock::new(|| Mutex::new(HashMap::new()));
static FUNCTION_COMPLETIONS_CACHE: LazyLock<Mutex<HashMap<Dialect, Arc<[String]>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn build_keyword_completions(dialect: Option<Dialect>, version: Option<&str>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for keyword in SQL_KEYWORD_LIST {
        if seen.insert((*keyword).to_string()) {
            candidates.push((*keyword).to_string());
        }
    }
    if let Some(dialect) = dialect {
        for keyword in dialect_keyword_words(dialect) {
            let upper = keyword.to_uppercase();
            if seen.insert(upper.clone()) {
                candidates.push(upper);
            }
        }
    }
    candidates.retain(|keyword| {
        if keyword == "WITH" || keyword == "RECURSIVE" {
            supports_sql_feature(dialect, version, SqlFeature::Cte)
        } else if keyword == "OVER" || keyword == "PARTITION" || keyword == "WINDOW" {
            supports_sql_feature(dialect, version, SqlFeature::Window)
        } else if keyword == "RETURNING" {
            supports_sql_feature(dialect, version, SqlFeature::Returning)
        } else if keyword == "STRICT" {
            supports_sql_feature(dialect, version, SqlFeature::Strict)
        } else if keyword == "LIMIT" && dialect == Some(Dialect::MsSql) {
            false
        } else {
            true
        }
    });
    candidates
}

/// Cached keyword candidates shared across completion requests.
pub(crate) fn keyword_completions_arc(
    dialect: Option<Dialect>,
    version: Option<&str>,
) -> Arc<[String]> {
    let key = (dialect, parse_server_version(version));
    if let Ok(cache) = KEYWORD_COMPLETIONS_CACHE.lock()
        && let Some(cached) = cache.get(&key)
    {
        return cached.clone();
    }
    let built: Arc<[String]> = Arc::from(build_keyword_completions(dialect, version));
    if let Ok(mut cache) = KEYWORD_COMPLETIONS_CACHE.lock() {
        return cache.entry(key).or_insert(built).clone();
    }
    built
}

/// Cached function candidates shared across completion requests.
pub(crate) fn function_completions_arc(dialect: Dialect) -> Arc<[String]> {
    if let Ok(cache) = FUNCTION_COMPLETIONS_CACHE.lock()
        && let Some(cached) = cache.get(&dialect)
    {
        return cached.clone();
    }
    let built: Arc<[String]> =
        Arc::from(function_completions(dialect).iter().map(|name| (*name).to_string()).collect::<Vec<_>>());
    if let Ok(mut cache) = FUNCTION_COMPLETIONS_CACHE.lock() {
        return cache.entry(dialect).or_insert(built).clone();
    }
    built
}

/// Keywords: shared list + dialect list, filtered by server version.
pub fn keyword_completions(dialect: Option<Dialect>, version: Option<&str>) -> Vec<String> {
    keyword_completions_arc(dialect, version).to_vec()
}

fn keyword_exists_in_dialect(dialect: Dialect, upper: &str) -> bool {
    SQL_KEYWORD_LIST.contains(&upper)
        || dialect_keyword_words(dialect).contains(&upper)
}

static SIMPLE_IDENTIFIER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_$]*$").expect("simple identifier regex"));

/// Quote an identifier unconditionally using the dialect's quote style.
pub fn quote_identifier(dialect: Dialect, name: &str) -> String {
    match dialect {
        Dialect::MySql | Dialect::MariaDb => format!("`{}`", name.replace('`', "``")),
        Dialect::MsSql => name
            .split('.')
            .map(|part| format!("[{}]", part.replace(']', "]]")))
            .collect::<Vec<_>>()
            .join("."),
        Dialect::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// Quote a completion identifier only when needed (not a simple non-keyword).
pub fn quote_completion_identifier(dialect: Option<Dialect>, name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return name.to_string();
    }
    if SIMPLE_IDENTIFIER_RE.is_match(trimmed) && !is_keyword(trimmed) {
        return trimmed.to_string();
    }
    quote_identifier(dialect.unwrap_or(Dialect::Sqlite), trimmed)
}

pub fn normalize_completion_name_case(name: &str, lower_case_table_names: Option<u8>) -> String {
    if lower_case_table_names == Some(1) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

pub(crate) fn char_at(text: &str, index: usize) -> Option<char> {
    text.get(index..)?.chars().next()
}

pub(crate) fn prev_char(text: &str, index: usize) -> Option<(usize, char)> {
    let end = index.min(text.len());
    let character = text.get(..end)?.chars().next_back()?;
    Some((end - character.len_utf8(), character))
}

fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = open;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn top_level_from(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => depth = (depth - 1).max(0),
            _ => {
                if depth == 0
                    && text
                        .get(index..index + 4)
                        .is_some_and(|word| word.eq_ignore_ascii_case("from"))
                {
                    let boundary = text
                        .get(index + 4..)
                        .and_then(|rest| rest.chars().next())
                        .map(|character| !(character.is_ascii_alphanumeric() || character == '_'))
                        .unwrap_or(true);
                    if boundary {
                        return Some(index);
                    }
                }
            }
        }
        index += 1;
    }
    None
}

static AS_ALIAS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.*?)\s+as\s+([A-Za-z_][A-Za-z0-9_$]*)$").expect("alias regex")
});
static BARE_COLUMN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Za-z_][A-Za-z0-9_$]*\.)*([A-Za-z_][A-Za-z0-9_$]*)$")
        .expect("bare column regex")
});
static TRAILING_WORD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(.*[^\s])\s+([A-Za-z_][A-Za-z0-9_$]*)$").expect("trailing word regex")
});

fn select_list_columns(select_sql: &str) -> Vec<String> {
    let text = select_sql.trim();
    if !text
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("select"))
    {
        return Vec::new();
    }
    let boundary = text
        .get(6..)
        .and_then(|rest| rest.chars().next())
        .map(|character| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(true);
    if !boundary {
        return Vec::new();
    }
    let trimmed = text[6..].trim_start();
    let stripped = ["distinct", "all"].iter().find_map(|word| {
        trimmed
            .get(..word.len())
            .filter(|prefix| prefix.eq_ignore_ascii_case(word))
            .and_then(|_| trimmed.get(word.len()..))
            .filter(|rest| {
                rest.chars()
                    .next()
                    .map(char::is_whitespace)
                    .unwrap_or(false)
            })
            .map(str::trim_start)
    });
    let body = stripped.unwrap_or(trimmed);
    let list = match top_level_from(body) {
        Some(index) => &body[..index],
        None => body,
    };
    let mut items = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for character in list.chars() {
        match character {
            '(' => {
                depth += 1;
                current.push(character);
            }
            ')' => {
                depth = (depth - 1).max(0);
                current.push(character);
            }
            ',' if depth == 0 => items.push(std::mem::take(&mut current)),
            _ => current.push(character),
        }
    }
    if !current.trim().is_empty() {
        items.push(current);
    }
    let mut columns = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        let expression = item.trim();
        if expression.is_empty() || expression == "*" || expression.ends_with(".*") {
            continue;
        }
        let name = if let Some(captures) = AS_ALIAS_RE.captures(expression) {
            captures.get(2).map(|value| value.as_str().to_string())
        } else if let Some(captures) = BARE_COLUMN_RE.captures(expression) {
            captures.get(1).map(|value| value.as_str().to_string())
        } else if let Some(captures) = TRAILING_WORD_RE.captures(expression) {
            let left = captures.get(1).map(|value| value.as_str()).unwrap_or("");
            if left
                .trim_end()
                .chars()
                .last()
                .is_some_and(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '|' | '&' | '<' | '>' | '='))
            {
                None
            } else {
                captures.get(2).map(|value| value.as_str().to_string())
            }
        } else {
            None
        };
        if let Some(name) = name
            && !is_keyword(&name)
            && seen.insert(name.to_lowercase())
        {
            columns.push(name);
        }
    }
    columns
}

static CTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([A-Za-z_][A-Za-z0-9_$]*)\s*(?:\(([^()]*)\))?\s+as\s*\(")
        .expect("cte regex")
});
static DERIVED_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\(\s*(?:select|values)\b").expect("derived regex"));
static DERIVED_ALIAS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:as\s+)?([A-Za-z_][A-Za-z0-9_$`]*)\s*(?:\(([^()]*)\))?")
        .expect("derived alias regex")
});
static FROM_JOIN_COMMA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:from|join|,)\s*(?:lateral\s*)?$").expect("derived before regex"));

/// Extract CTE and derived-table output columns for column completion.
pub fn extract_virtual_tables(statement: &str, dialect: Option<Dialect>) -> Vec<VirtualTable> {
    if statement.len() > 50_000 {
        return Vec::new();
    }
    if dialect == Some(Dialect::MsSql) {
        let analysis = crate::tsql::analyze_statement(statement);
        let mut tables = Vec::new();
        for cte in analysis.ctes {
            if cte.columns.is_empty() {
                continue;
            }
            tables.push(VirtualTable {
                name: cte.name,
                columns: cte.columns,
                ..VirtualTable::default()
            });
        }
        for derived in analysis.derived_tables {
            if derived.columns.is_empty() {
                continue;
            }
            tables.push(VirtualTable {
                name: derived.name,
                columns: derived.columns,
                ..VirtualTable::default()
            });
        }
        return tables;
    }
    // AST analysis takes priority for CTE output columns; parsing failures
    // (common while typing incomplete SQL) fall back to the built-in scanner.
    if let Some(analysis) = dialect.and_then(|d| analyze_statement(statement, Some(d)))
        && !analysis.ctes.is_empty()
    {
        return analysis.ctes;
    }
    let lower = statement.to_lowercase();
    let has_json_table = matches!(dialect, Some(Dialect::MySql | Dialect::MariaDb))
        && lower.contains("json_table");
    if !lower.contains("with") && !DERIVED_RE.is_match(statement) && !has_json_table {
        return Vec::new();
    }
    let masked = scan_sql(statement, statement.len()).masked;
    let mut tables = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |name: String, columns: Vec<String>, tables: &mut Vec<VirtualTable>| {
        if name.is_empty() || columns.is_empty() {
            return;
        }
        let key = name.to_lowercase();
        if seen.insert(key) {
            tables.push(VirtualTable {
                name,
                columns,
                ..VirtualTable::default()
            });
        }
    };
    let mut position = 0usize;
    while position < masked.len() {
        let Some(captures) = CTE_RE.captures(&masked[position..]) else {
            break;
        };
        let Some(whole) = captures.get(0) else {
            break;
        };
        let open = position + whole.end() - 1;
        let Some(close) = matching_paren(&masked, open) else {
            position += whole.end();
            continue;
        };
        let name = captures
            .get(1)
            .map(|value| value.as_str().to_string())
            .unwrap_or_default();
        let explicit: Vec<String> = captures
            .get(2)
            .map(|value| {
                value
                    .as_str()
                    .split(',')
                    .map(|part| part.trim().to_string())
                    .filter(|part| !part.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let columns = if explicit.is_empty() {
            select_list_columns(&masked[open + 1..close])
        } else {
            explicit
        };
        push(name, columns, &mut tables);
        position = close + 1;
    }
    for matched in DERIVED_RE.find_iter(&masked) {
        let open = matched.start();
        let Some(close) = matching_paren(&masked, open) else {
            continue;
        };
        let tail = &masked[close + 1..];
        let Some(captures) = DERIVED_ALIAS_RE.captures(tail) else {
            continue;
        };
        let alias = captures
            .get(1)
            .map(|value| value.as_str().to_string())
            .unwrap_or_default();
        if is_keyword(&alias) || !FROM_JOIN_COMMA_RE.is_match(&masked[..open]) {
            continue;
        }
        let explicit_columns: Vec<String> = captures
            .get(2)
            .map(|value| {
                value
                    .as_str()
                    .split(',')
                    .map(|part| part.trim().trim_matches('`').to_string())
                    .filter(|part| !part.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let columns = if explicit_columns.is_empty() {
            select_list_columns(&masked[open + 1..close])
        } else {
            explicit_columns
        };
        push(alias, columns, &mut tables);
    }
    if matches!(dialect, Some(Dialect::MySql | Dialect::MariaDb)) {
        for table in extract_json_table_tables(statement) {
            push(table.name, table.columns, &mut tables);
        }
    }
    tables
}

static JSON_TABLE_ALIAS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:as\s+)?([A-Za-z_`][A-Za-z0-9_$`]*)").expect("json_table alias regex")
});

fn json_table_first_identifier(item: &str) -> String {
    let trimmed = item.trim_start();
    let Some(first) = trimmed.chars().next() else {
        return String::new();
    };
    if first == '`' {
        let mut name = String::new();
        let mut chars = trimmed[1..].chars().peekable();
        while let Some(character) = chars.next() {
            if character == '`' {
                if chars.peek() == Some(&'`') {
                    chars.next();
                    name.push('`');
                    continue;
                }
                break;
            }
            name.push(character);
        }
        return name;
    }
    if !(first.is_alphanumeric() || first == '_' || first == '$') {
        return String::new();
    }
    trimmed
        .chars()
        .take_while(|character| character.is_alphanumeric() || matches!(character, '_' | '$'))
        .collect()
}

fn json_table_columns(inner: &str) -> Vec<String> {
    let mut depth = 0i32;
    let mut columns_open = None;
    for (index, character) in inner.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0
            && inner
                .get(index..)
                .and_then(|rest| rest.get(..7))
                .is_some_and(|word| word.eq_ignore_ascii_case("columns"))
        {
            let before_ok = inner[..index]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '$')));
            let after_ok = inner
                .get(index + 7..)
                .and_then(|rest| rest.chars().next())
                .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '$')));
            if before_ok && after_ok {
                let rest = &inner[index + 7..];
                if let Some(rel) = rest.find('(') {
                    if rest[..rel].trim().is_empty() {
                        columns_open = Some(index + 7 + rel);
                        break;
                    }
                }
            }
        }
    }
    let Some(columns_open) = columns_open else {
        return Vec::new();
    };
    let Some(columns_close) = matching_paren(inner, columns_open) else {
        return Vec::new();
    };
    let body = &inner[columns_open + 1..columns_close];
    let mut columns = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    let mut push_item = |item: &str| {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            return;
        }
        let upper = trimmed.to_ascii_uppercase();
        if upper.starts_with("NESTED")
            && upper
                .get(6..)
                .and_then(|rest| rest.chars().next())
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
        {
            return;
        }
        let name = json_table_first_identifier(trimmed);
        if !name.is_empty() {
            columns.push(name);
        }
    };
    for (index, character) in body.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                push_item(&body[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    push_item(&body[start..]);
    columns
}

fn extract_json_table_tables(statement: &str) -> Vec<VirtualTable> {
    let masked = super::mysql::mysql_mask_text(statement);
    let lower = masked.to_ascii_lowercase();
    let mut tables = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) = lower[cursor..].find("json_table") {
        let start = cursor + relative;
        let end_keyword = start + "json_table".len();
        cursor = end_keyword;
        let before_ok = masked[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '$')));
        let after_ok = masked[end_keyword..]
            .chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '$')));
        if !before_ok || !after_ok {
            continue;
        }
        let rest = &masked[end_keyword..];
        let Some(rel_open) = rest.find('(') else {
            continue;
        };
        if !rest[..rel_open].trim().is_empty() {
            continue;
        }
        let open = end_keyword + rel_open;
        let Some(close) = matching_paren(&masked, open) else {
            continue;
        };
        let columns = json_table_columns(&masked[open + 1..close]);
        if columns.is_empty() {
            continue;
        }
        let tail = &masked[close + 1..];
        let Some(captures) = JSON_TABLE_ALIAS_RE.captures(tail) else {
            continue;
        };
        let alias = captures
            .get(1)
            .map(|value| unquote_identifier(value.as_str()))
            .unwrap_or_default();
        if alias.is_empty() {
            continue;
        }
        tables.push(VirtualTable {
            name: alias,
            columns,
            ..VirtualTable::default()
        });
    }
    tables
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureHelp {
    pub name: String,
    pub parameters: Vec<String>,
    pub active_parameter: usize,
}

fn signature_definition(dialect: Dialect, name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    match dialect {
        Dialect::Sqlite => match lower.as_str() {
            "count" => Some("COUNT(expression)"),
            "sum" => Some("SUM(expression)"),
            "avg" => Some("AVG(expression)"),
            "min" => Some("MIN(expression)"),
            "max" => Some("MAX(expression)"),
            "coalesce" => Some("COALESCE(value, ...)"),
            "ifnull" => Some("IFNULL(value, fallback)"),
            "nullif" => Some("NULLIF(value1, value2)"),
            "length" => Some("LENGTH(text)"),
            "substr" => Some("SUBSTR(text, start, length)"),
            "upper" => Some("UPPER(text)"),
            "lower" => Some("LOWER(text)"),
            "trim" => Some("TRIM(text)"),
            "date" => Some("DATE(time-value, modifier, ...)"),
            "time" => Some("TIME(time-value, modifier, ...)"),
            "datetime" => Some("DATETIME(time-value, modifier, ...)"),
            "strftime" => Some("STRFTIME(format, time-value, modifier, ...)"),
            "julianday" => Some("JULIANDAY(time-value, modifier, ...)"),
            "round" => Some("ROUND(value, digits)"),
            "abs" => Some("ABS(value)"),
            "random" => Some("RANDOM()"),
            "typeof" => Some("TYPEOF(value)"),
            "json_extract" => Some("JSON_EXTRACT(json, path)"),
            _ => None,
        },
        Dialect::MySql | Dialect::MariaDb => match lower.as_str() {
            "count" => Some("COUNT(expression)"),
            "sum" => Some("SUM(expression)"),
            "avg" => Some("AVG(expression)"),
            "min" => Some("MIN(expression)"),
            "max" => Some("MAX(expression)"),
            "coalesce" => Some("COALESCE(value, ...)"),
            "ifnull" => Some("IFNULL(value, fallback)"),
            "nullif" => Some("NULLIF(value1, value2)"),
            "concat" => Some("CONCAT(str1, str2, ...)"),
            "group_concat" => Some("GROUP_CONCAT(expression ORDER BY ... SEPARATOR ...)"),
            "now" => Some("NOW()"),
            "curdate" => Some("CURDATE()"),
            "curtime" => Some("CURTIME()"),
            "date_format" => Some("DATE_FORMAT(date, format)"),
            "str_to_date" => Some("STR_TO_DATE(str, format)"),
            "datediff" => Some("DATEDIFF(date1, date2)"),
            "date_add" => Some("DATE_ADD(date, INTERVAL value unit)"),
            "date_sub" => Some("DATE_SUB(date, INTERVAL value unit)"),
            "json_extract" => Some("JSON_EXTRACT(json, path)"),
            "json_unquote" => Some("JSON_UNQUOTE(value)"),
            "round" => Some("ROUND(value, digits)"),
            "abs" => Some("ABS(value)"),
            "length" => Some("LENGTH(str)"),
            "substring" => Some("SUBSTRING(str, pos, len)"),
            "upper" => Some("UPPER(str)"),
            "lower" => Some("LOWER(str)"),
            _ => None,
        },
        Dialect::MsSql => match lower.as_str() {
            "count" => Some("COUNT(expression)"),
            "sum" => Some("SUM(expression)"),
            "avg" => Some("AVG(expression)"),
            "min" => Some("MIN(expression)"),
            "max" => Some("MAX(expression)"),
            "coalesce" => Some("COALESCE(value, ...)"),
            "isnull" => Some("ISNULL(check_expression, replacement)"),
            "nullif" => Some("NULLIF(value1, value2)"),
            "len" => Some("LEN(string)"),
            "concat" => Some("CONCAT(str1, str2, ...)"),
            "getdate" => Some("GETDATE()"),
            "sysdatetime" => Some("SYSDATETIME()"),
            "dateadd" => Some("DATEADD(datepart, number, date)"),
            "datediff" => Some("DATEDIFF(datepart, startdate, enddate)"),
            "format" => Some("FORMAT(value, format, culture)"),
            "convert" => Some("CONVERT(data_type, expression, style)"),
            "cast" => Some("CAST(expression AS data_type)"),
            "string_agg" => Some("STRING_AGG(expression, separator)"),
            "json_value" => Some("JSON_VALUE(expression, path)"),
            "json_query" => Some("JSON_QUERY(expression, path)"),
            "round" => Some("ROUND(numeric, length)"),
            "abs" => Some("ABS(numeric)"),
            "upper" => Some("UPPER(text)"),
            "lower" => Some("LOWER(text)"),
            _ => None,
        },
    }
}

static SIG_NAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([A-Za-z_][A-Za-z0-9_$]*(?:\.[A-Za-z_][A-Za-z0-9_$]*)*)\s*$")
        .expect("signature name regex")
});

pub fn extract_signature_help(
    text: &str,
    cursor_byte: usize,
    dialect: Dialect,
) -> Option<SignatureHelp> {
    let cursor = floor_char_boundary(text, cursor_byte.min(text.len()));
    let statement_start = text[..cursor].rfind(';').map(|index| index + 1).unwrap_or(0);
    let statement = &text[statement_start..cursor];

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Normal,
        Single,
        Double,
        Backtick,
        Bracket,
        Line,
        Block,
    }
    let mut stack: Vec<usize> = Vec::new();
    let mut state = State::Normal;
    let mut index = 0usize;
    while index < statement.len() {
        let Some(character) = char_at(statement, index) else {
            break;
        };
        let next = char_at(statement, index + character.len_utf8());
        match state {
            State::Single => {
                if character == '\'' && next == Some('\'') {
                    index += 2;
                } else if character == '\'' {
                    state = State::Normal;
                    index += 1;
                } else {
                    index += character.len_utf8();
                }
                continue;
            }
            State::Double => {
                if character == '"' && next == Some('"') {
                    index += 2;
                } else if character == '"' {
                    state = State::Normal;
                    index += 1;
                } else {
                    index += character.len_utf8();
                }
                continue;
            }
            State::Backtick => {
                if character == '`' {
                    state = State::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            State::Bracket => {
                if character == ']' {
                    state = State::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            State::Line => {
                if character == '\n' {
                    state = State::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            State::Block => {
                if character == '*' && next == Some('/') {
                    state = State::Normal;
                    index += 2;
                } else {
                    index += character.len_utf8();
                }
                continue;
            }
            State::Normal => {}
        }
        match character {
            '\'' => {
                state = State::Single;
                index += 1;
            }
            '"' => {
                state = State::Double;
                index += 1;
            }
            '`' => {
                state = State::Backtick;
                index += 1;
            }
            '[' => {
                state = State::Bracket;
                index += 1;
            }
            '-' if next == Some('-') => {
                state = State::Line;
                index += 2;
            }
            '/' if next == Some('*') => {
                state = State::Block;
                index += 2;
            }
            '(' => {
                stack.push(index);
                index += 1;
            }
            ')' => {
                stack.pop();
                index += 1;
            }
            _ => index += character.len_utf8(),
        }
    }

    let open_index = *stack.last()?;
    let before = &statement[..open_index];
    let captures = SIG_NAME_RE.captures(before)?;
    let full_name = captures.get(1)?.as_str();
    let name = full_name.rsplit('.').next().unwrap_or(full_name);
    let definition = signature_definition(dialect, name)?;
    let open_paren = definition.find('(')?;
    let close_paren = definition.rfind(')')?;
    if close_paren < open_paren {
        return None;
    }
    let signature_name = &definition[..open_paren];
    let parameters: Vec<String> = definition[open_paren + 1..close_paren]
        .split(',')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect();

    let mut active_parameter = 0usize;
    let mut depth = 0i32;
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ArgState {
        Normal,
        Single,
        Double,
    }
    let mut argument_state = ArgState::Normal;
    let mut index = open_index + 1;
    while index < statement.len() {
        let Some(character) = char_at(statement, index) else {
            break;
        };
        let next = char_at(statement, index + character.len_utf8());
        match argument_state {
            ArgState::Single => {
                if character == '\'' && next == Some('\'') {
                    index += 2;
                    continue;
                }
                if character == '\'' {
                    argument_state = ArgState::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            ArgState::Double => {
                if character == '"' && next == Some('"') {
                    index += 2;
                    continue;
                }
                if character == '"' {
                    argument_state = ArgState::Normal;
                }
                index += character.len_utf8();
                continue;
            }
            ArgState::Normal => {}
        }
        match character {
            '\'' => argument_state = ArgState::Single,
            '"' => argument_state = ArgState::Double,
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            ',' if depth == 0 => active_parameter += 1,
            _ => {}
        }
        index += character.len_utf8();
    }
    if !parameters.is_empty() {
        active_parameter = active_parameter.min(parameters.len() - 1);
    }
    Some(SignatureHelp {
        name: signature_name.to_string(),
        parameters,
        active_parameter,
    })
}

pub(crate) fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScanMode {
    Normal,
    Single,
    Double,
    Backtick,
    Bracket,
    Line,
    Block,
}

pub(crate) struct SqlScanResult {
    pub masked: String,
    pub mode: ScanMode,
    pub depth: usize,
    pub statement_start: usize,
    pub statement_end: usize,
}

fn blank_char(masked: &mut [u8], start: usize, character: char) {
    if character == '\n' {
        return;
    }
    let end = (start + character.len_utf8()).min(masked.len());
    for byte in &mut masked[start..end] {
        *byte = b' ';
    }
}

pub(crate) fn scan_sql(text: &str, cursor: usize) -> SqlScanResult {
    let length = text.len();
    let mut masked = text.as_bytes().to_vec();
    let mut mode = ScanMode::Normal;
    let mut depth = 0usize;
    let mut cursor_mode = ScanMode::Normal;
    let mut cursor_depth = 0usize;
    let mut statement_start = 0usize;
    let mut statement_end = length;
    let mut end_found = false;

    let mut index = 0usize;
    while index < length {
        if index == cursor {
            cursor_mode = mode;
            cursor_depth = depth;
        }
        let Some(character) = char_at(text, index) else {
            break;
        };
        let next_index = index + character.len_utf8();
        let next = char_at(text, next_index);
        match mode {
            ScanMode::Single => {
                blank_char(&mut masked, index, character);
                if character == '\\' && let Some(next_char) = next {
                    blank_char(&mut masked, next_index, next_char);
                    index = next_index + next_char.len_utf8();
                } else if character == '\'' && next == Some('\'') {
                    blank_char(&mut masked, next_index, '\'');
                    index = next_index + 1;
                } else if character == '\'' {
                    mode = ScanMode::Normal;
                    index = next_index;
                } else {
                    index = next_index;
                }
                continue;
            }
            ScanMode::Double => {
                if character == '"' && next == Some('"') {
                    index = next_index + 1;
                } else if character == '"' {
                    mode = ScanMode::Normal;
                    index = next_index;
                } else {
                    index = next_index;
                }
                continue;
            }
            ScanMode::Backtick => {
                if character == '`' {
                    mode = ScanMode::Normal;
                }
                index = next_index;
                continue;
            }
            ScanMode::Bracket => {
                if character == ']' && next == Some(']') {
                    index = next_index + 1;
                } else if character == ']' {
                    mode = ScanMode::Normal;
                    index = next_index;
                } else {
                    index = next_index;
                }
                continue;
            }
            ScanMode::Line => {
                blank_char(&mut masked, index, character);
                if character == '\n' {
                    mode = ScanMode::Normal;
                }
                index = next_index;
                continue;
            }
            ScanMode::Block => {
                blank_char(&mut masked, index, character);
                if character == '*' && next == Some('/') {
                    blank_char(&mut masked, next_index, '/');
                    mode = ScanMode::Normal;
                    index = next_index + 1;
                } else {
                    index = next_index;
                }
                continue;
            }
            ScanMode::Normal => {}
        }
        match character {
            '\'' => {
                mode = ScanMode::Single;
                blank_char(&mut masked, index, character);
                index = next_index;
            }
            '"' => {
                mode = ScanMode::Double;
                index = next_index;
            }
            '`' => {
                mode = ScanMode::Backtick;
                index = next_index;
            }
            '[' => {
                mode = ScanMode::Bracket;
                index = next_index;
            }
            '-' if next == Some('-') => {
                mode = ScanMode::Line;
                blank_char(&mut masked, index, character);
                blank_char(&mut masked, next_index, '-');
                index = next_index + 1;
            }
            '/' if next == Some('*') => {
                mode = ScanMode::Block;
                blank_char(&mut masked, index, character);
                blank_char(&mut masked, next_index, '*');
                index = next_index + 1;
            }
            '(' => {
                depth += 1;
                index = next_index;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                index = next_index;
            }
            ';' => {
                if index < cursor {
                    statement_start = index + 1;
                } else if !end_found {
                    statement_end = index;
                    end_found = true;
                }
                index = next_index;
            }
            _ => index = next_index,
        }
    }
    if cursor >= length {
        cursor_mode = mode;
        cursor_depth = depth;
    }
    let masked = String::from_utf8(masked).unwrap_or_default();
    let (statement_start, statement_end) =
        refine_statement_bounds(&masked, cursor.min(length), statement_start, statement_end);
    SqlScanResult {
        masked,
        mode: cursor_mode,
        depth: cursor_depth,
        statement_start,
        statement_end,
    }
}

fn is_go_line(trimmed: &str) -> bool {
    let mut parts = trimmed.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    first.eq_ignore_ascii_case("GO")
        && parts.all(|part| !part.is_empty() && part.chars().all(|character| character.is_ascii_digit()))
}

/// True when the text typed on the current line is a partial `GO` batch
/// separator (`G` / `GO`) on its own line, even if the previous statement was
/// not terminated with `;`.
fn mssql_go_prefix_line(raw_before: &str) -> bool {
    let line = raw_before.rsplit('\n').next().unwrap_or("").trim();
    line.eq_ignore_ascii_case("G") || line.eq_ignore_ascii_case("GO")
}

fn leading_word_upper(trimmed: &str) -> Option<String> {
    let end = trimmed
        .char_indices()
        .find(|(_, character)| {
            !(character.is_alphanumeric() || *character == '_')
        })
        .map(|(index, _)| index)
        .unwrap_or(trimmed.len());
    let word = &trimmed[..end];
    if word.is_empty() {
        None
    } else {
        Some(word.to_ascii_uppercase())
    }
}

fn is_statement_leading_keyword(word: &str) -> bool {
    matches!(
        word,
        "CREATE"
            | "ALTER"
            | "DROP"
            | "TRUNCATE"
            | "MERGE"
            | "GRANT"
            | "DENY"
            | "REVOKE"
            | "USE"
            | "EXEC"
            | "EXECUTE"
            | "DECLARE"
            | "BACKUP"
            | "RESTORE"
            | "DBCC"
            | "SELECT"
            | "INSERT"
            | "UPDATE"
            | "DELETE"
            | "COMMIT"
            | "ROLLBACK"
            | "SAVE"
            | "PRINT"
            | "RAISERROR"
            | "THROW"
            | "WAITFOR"
    )
}

fn trailing_word_upper(trimmed: &str) -> Option<String> {
    let word: String = trimmed
        .chars()
        .rev()
        .take_while(|character| character.is_alphanumeric() || *character == '_')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if word.is_empty() {
        None
    } else {
        Some(word.to_ascii_uppercase())
    }
}

fn previous_line_blocks_split(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }
    if let Some(last) = trimmed.chars().last()
        && matches!(
            last,
            '(' | ','
                | '+'
                | '-'
                | '*'
                | '/'
                | '%'
                | '='
                | '<'
                | '>'
                | '&'
                | '|'
                | '^'
                | '~'
                | '.'
                | ':'
        )
    {
        return true;
    }
    trailing_word_upper(trimmed).is_some_and(|word| {
        matches!(
            word.as_str(),
            "UNION"
                | "ALL"
                | "INTERSECT"
                | "EXCEPT"
                | "INSERT"
                | "UPDATE"
                | "DELETE"
                | "MERGE"
                | "INTO"
                | "FROM"
                | "JOIN"
                | "WHERE"
                | "ON"
                | "AND"
                | "OR"
                | "NOT"
                | "SET"
                | "AS"
                | "BY"
                | "THEN"
                | "ELSE"
                | "WHEN"
                | "HAVING"
                | "VALUES"
                | "OUTPUT"
                | "USING"
                | "WITH"
        )
    })
}

/// Expands `statement_start` to the start of the current statement on the
/// current line when the editor contains scripts that separate statements
/// with `GO` batches or newlines instead of semicolons (common in T-SQL).
fn refine_statement_bounds(
    masked: &str,
    cursor: usize,
    statement_start: usize,
    statement_end: usize,
) -> (usize, usize) {
    let slice_end = cursor.min(masked.len());
    if slice_end <= statement_start || masked.is_empty() {
        return (statement_start, statement_end);
    }
    let mut best_start = statement_start;
    let mut previous_line_trimmed = String::new();
    let mut line_start = 0usize;
    while line_start <= masked.len() {
        let line_end = masked[line_start..]
            .find('\n')
            .map(|offset| line_start + offset)
            .unwrap_or(masked.len());
        let line = &masked[line_start..line_end];
        let trimmed = line.trim();
        if line_start < slice_end && line_start >= statement_start {
            if is_go_line(trimmed) {
                let after_line = if line_end < masked.len() {
                    line_end + 1
                } else {
                    line_end
                };
                if after_line <= slice_end {
                    best_start = best_start.max(after_line);
                }
            } else if line_start > 0 {
                if let Some(word) = leading_word_upper(trimmed)
                    && is_statement_leading_keyword(&word)
                    && !previous_line_blocks_split(&previous_line_trimmed)
                {
                    let leading = line.len() - line.trim_start().len();
                    let candidate = line_start + leading;
                    if candidate <= slice_end {
                        best_start = best_start.max(candidate);
                    }
                }
            }
        }
        previous_line_trimmed.clear();
        previous_line_trimmed.push_str(trimmed.trim_end());
        if line_start >= slice_end || line_end >= masked.len() {
            break;
        }
        line_start = line_end + 1;
    }
    (best_start.min(slice_end), statement_end)
}

static RELATION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(FROM|JOIN|UPDATE|INTO|USING)\b").expect("relation regex")
});
static RELATION_STOP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:WHERE|ON|JOIN|INNER|LEFT|RIGHT|FULL|CROSS|OUTER|GROUP|ORDER|HAVING|LIMIT|OFFSET|UNION|EXCEPT|INTERSECT|SET|VALUES|RETURNING|WINDOW|FOR|OPTION|OUTPUT|USING|WITH|WHEN|THEN|INCLUDE|PIVOT|UNPIVOT|TABLESAMPLE)\b")
        .expect("relation stop regex")
});
static TABLE_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)^([`"\[]?[A-Za-z0-9_$#@]+[`"\]]?(?:\s*\.\s*[`"\[]?[A-Za-z0-9_$#@]+[`"\]]?){0,2})(?:\s+(?:AS\s+)?([A-Za-z_][A-Za-z0-9_$]*))?"#)
        .expect("table token regex")
});

pub(crate) fn parse_tables(statement: &str) -> Vec<TableReference> {
    let mut tables = Vec::new();
    for relation in RELATION_RE.find_iter(statement) {
        let mut rest = &statement[relation.end()..];
        if relation.as_str().eq_ignore_ascii_case("UPDATE") {
            loop {
                let trimmed = rest.trim_start();
                let mut parts = trimmed.splitn(2, char::is_whitespace);
                let first = parts.next().unwrap_or("");
                if first.eq_ignore_ascii_case("LOW_PRIORITY") || first.eq_ignore_ascii_case("IGNORE") {
                    rest = parts.next().unwrap_or("");
                } else {
                    rest = trimmed;
                    break;
                }
            }
        }
        let segment = match RELATION_STOP_RE.find(rest) {
            Some(found) => &rest[..found.start()],
            None => rest,
        };
        let mut items = Vec::new();
        let mut depth = 0i32;
        let mut current = String::new();
        for character in segment.chars() {
            match character {
                '(' => {
                    depth += 1;
                    current.push(character);
                }
                ')' => {
                    depth = (depth - 1).max(0);
                    current.push(character);
                }
                ',' if depth == 0 => items.push(std::mem::take(&mut current)),
                _ => current.push(character),
            }
        }
        if !current.trim().is_empty() {
            items.push(current);
        }
        for item in items {
            let trimmed = item.trim();
            if trimmed.is_empty() || trimmed.starts_with('(') {
                continue;
            }
            let Some(captures) = TABLE_TOKEN_RE.captures(trimmed) else {
                continue;
            };
            let raw = captures
                .get(1)
                .map(|value| value.as_str().to_string())
                .unwrap_or_default();
            let parts = split_identifier(&raw);
            let Some(table) = parts.last().cloned() else {
                continue;
            };
            let alias_candidate = captures
                .get(2)
                .map(|value| value.as_str().to_string())
                .unwrap_or_default();
            let alias = (!alias_candidate.is_empty()
                && !is_keyword(&alias_candidate)
                && !matches!(
                    alias_candidate.to_ascii_uppercase().as_str(),
                    "PARTITION"
                        | "USE"
                        | "IGNORE"
                        | "FORCE"
                        | "SET"
                        | "WHERE"
                        | "ORDER"
                        | "GROUP"
                        | "LIMIT"
                        | "JOIN"
                        | "ON"
                        | "USING"
                        | "VALUES"
                ))
            .then_some(alias_candidate);
            let schema = (parts.len() >= 3).then(|| parts[parts.len() - 2].clone());
            let database = (parts.len() >= 3).then(|| parts[0].clone());
            tables.push(TableReference {
                raw: raw.split_whitespace().collect(),
                parts,
                table,
                schema,
                database,
                alias,
            });
        }
    }
    tables
}

fn is_relation_clause(clause: &str) -> bool {
    matches!(
        clause,
        "from" | "join" | "into" | "update" | "table" | "view"
    )
}

fn clause_words(statement: &str) -> Vec<(usize, usize, &str)> {
    let mut words = Vec::new();
    let mut index = 0usize;
    while index < statement.len() {
        let Some(character) = char_at(statement, index) else {
            break;
        };
        if character.is_alphanumeric() || matches!(character, '_' | '@' | '#' | '$') {
            let start = index;
            index += character.len_utf8();
            while let Some(next) = char_at(statement, index) {
                if next.is_alphanumeric() || matches!(next, '_' | '@' | '#' | '$') {
                    index += next.len_utf8();
                } else {
                    break;
                }
            }
            words.push((start, index, &statement[start..index]));
        } else {
            index += character.len_utf8();
        }
    }
    words
}

/// Last SQL clause keyword before the cursor, ignoring keywords that are
/// being used as an object name (for example `SELECT * FROM exec` must stay in
/// the FROM clause rather than switching to EXEC).
pub(crate) fn clause_at(statement: &str) -> String {
    let words = clause_words(statement);
    let mut clause = String::new();
    let mut seen_relation_object = false;
    let mut index = 0usize;
    while index < words.len() {
        let (start, _, word) = words[index];
        let upper = word.to_ascii_uppercase();
        if matches!(upper.as_str(), "GROUP" | "ORDER")
            && words
                .get(index + 1)
                .is_some_and(|(_, _, next)| next.eq_ignore_ascii_case("BY"))
        {
            if !is_relation_clause(&clause) || seen_relation_object {
                clause = format!("{} by", upper.to_ascii_lowercase());
                seen_relation_object = false;
            } else {
                seen_relation_object = true;
            }
            index += 2;
            continue;
        }
        let relation = is_relation_clause(&clause);
        let previous_character = statement[..start].trim_end().chars().last();
        let keyword = match upper.as_str() {
            "SELECT" => {
                if !relation || seen_relation_object || previous_character == Some('(') {
                    clause = "select".into();
                    seen_relation_object = false;
                } else {
                    seen_relation_object = true;
                }
                true
            }
            "FROM" => {
                clause = "from".into();
                seen_relation_object = false;
                true
            }
            "JOIN" => {
                clause = "join".into();
                seen_relation_object = false;
                true
            }
            "UPDATE" => {
                if !relation || seen_relation_object {
                    clause = "update".into();
                    seen_relation_object = false;
                } else {
                    seen_relation_object = true;
                }
                true
            }
            "INSERT" => {
                if !relation {
                    clause = "insert".into();
                    seen_relation_object = false;
                } else {
                    seen_relation_object = true;
                }
                true
            }
            "INTO" | "WHERE" | "ON" | "SET" | "HAVING" | "LIMIT" | "OFFSET" | "FETCH"
            | "VALUES" | "RETURNING" => {
                if !relation || seen_relation_object {
                    clause = upper.to_ascii_lowercase();
                    seen_relation_object = false;
                } else {
                    seen_relation_object = true;
                }
                true
            }
            "EXEC" | "EXECUTE" | "USE" | "CALL" => {
                if !relation {
                    clause = upper.to_ascii_lowercase();
                    seen_relation_object = false;
                } else {
                    seen_relation_object = true;
                }
                true
            }
            "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "MERGE" | "GRANT" | "REVOKE" | "SHOW"
            | "DESCRIBE" | "EXPLAIN" | "ANALYZE" | "BEGIN" | "START" | "COMMIT" | "ROLLBACK"
            | "SAVEPOINT" | "RELEASE" | "DECLARE" => {
                if !relation {
                    clause = upper.to_ascii_lowercase();
                    seen_relation_object = false;
                } else {
                    seen_relation_object = true;
                }
                true
            }
            "DELETE" => {
                if !relation && clause != "on" {
                    clause = "delete".into();
                    seen_relation_object = false;
                }
                true
            }
            "REPLACE" => {
                if !relation && !matches!(clause.as_str(), "create" | "alter") {
                    clause = "replace".into();
                    seen_relation_object = false;
                }
                true
            }
            "UNION" | "INTERSECT" | "EXCEPT" | "WITH" => {
                if !relation {
                    clause = upper.to_ascii_lowercase();
                    seen_relation_object = false;
                } else {
                    seen_relation_object = true;
                }
                true
            }
            "OPTION" => {
                clause = "option".into();
                seen_relation_object = false;
                true
            }
            "TABLE" => {
                clause = "table".into();
                seen_relation_object = false;
                true
            }
            "VIEW" => {
                clause = "view".into();
                seen_relation_object = false;
                true
            }
            _ => false,
        };
        if !keyword && is_relation_clause(&clause) {
            seen_relation_object = true;
        }
        index += 1;
    }
    clause
}

fn skip_ddl_prefix_words<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut index = 0;
    while index < words.len() {
        let upper = words[index].to_ascii_uppercase();
        if matches!(upper.as_str(), "IF" | "NOT" | "EXISTS") {
            index += 1;
        } else {
            break;
        }
    }
    words[index..].to_vec()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DdlObjectKind {
    Table,
    View,
    Index,
    Procedure,
    Function,
    Trigger,
    Database,
    Schema,
    Other,
}

fn ddl_object_kind(word: &str) -> Option<DdlObjectKind> {
    match word.to_ascii_uppercase().as_str() {
        "TABLE" => Some(DdlObjectKind::Table),
        "VIEW" => Some(DdlObjectKind::View),
        "INDEX" => Some(DdlObjectKind::Index),
        "PROCEDURE" | "PROC" => Some(DdlObjectKind::Procedure),
        "FUNCTION" => Some(DdlObjectKind::Function),
        "TRIGGER" => Some(DdlObjectKind::Trigger),
        "DATABASE" => Some(DdlObjectKind::Database),
        "SCHEMA" => Some(DdlObjectKind::Schema),
        "USER" | "ROLE" | "LOGIN" | "SEQUENCE" | "TYPE" | "AGGREGATE" | "RULE" | "SYNONYM"
        | "ASSEMBLY" | "CREDENTIAL" => Some(DdlObjectKind::Other),
        _ => None,
    }
}

const ALTER_TABLE_ACTIONS: &[&str] = &[
    "ADD",
    "ALTER",
    "DROP",
    "RENAME",
    "CHANGE",
    "MODIFY",
    "COLUMN",
    "CONSTRAINT",
    "INDEX",
    "KEY",
    "PRIMARY",
    "FOREIGN",
    "UNIQUE",
    "CHECK",
    "DEFAULT",
    "ENABLE",
    "DISABLE",
    "SWITCH",
    "SET",
    "WITH",
    "CONVERT",
    "CHARACTER",
    "COLLATE",
    "ENGINE",
    "AUTO_INCREMENT",
    "COMMENT",
    "ALGORITHM",
    "LOCK",
    "FORCE",
    "ORDER",
    "DISCARD",
    "IMPORT",
    "PARTITION",
    "FULLTEXT",
    "SPATIAL",
];

/// Statement-aware clause detection for DDL. Returns `None` for statements
/// that should use the regular clause scanner (for example once a
/// `CREATE VIEW ... AS SELECT` body has started).
fn ddl_clause(text: &str, dialect: Option<Dialect>) -> Option<String> {
    let words: Vec<&str> = clause_words(text)
        .into_iter()
        .map(|(_, _, word)| word)
        .collect();
    let first = words.first()?.to_ascii_uppercase();
    let is_mysql = matches!(dialect, Some(Dialect::MySql) | Some(Dialect::MariaDb));
    let has_statement_start = |tokens: &[&str]| {
        tokens.iter().any(|word| {
            matches!(
                word.to_ascii_uppercase().as_str(),
                "SELECT" | "WITH" | "INSERT" | "UPDATE" | "DELETE"
            )
        })
    };
    match first.as_str() {
        "CREATE" => {
            let Some(pos) = words.iter().position(|word| ddl_object_kind(word).is_some()) else {
                return Some("create".into());
            };
            let object = ddl_object_kind(words[pos])?;
            let rest = skip_ddl_prefix_words(&words[pos + 1..]);
            match object {
                DdlObjectKind::Table => {
                    if rest.is_empty() {
                        Some("create-table-name".into())
                    } else if has_statement_start(&rest) {
                        None
                    } else {
                        Some("create-table-def".into())
                    }
                }
                DdlObjectKind::View => {
                    if rest.is_empty() {
                        return Some("create-view-name".into());
                    }
                    if let Some(as_pos) =
                        rest.iter().position(|word| word.eq_ignore_ascii_case("AS"))
                    {
                        let after = &rest[as_pos + 1..];
                        if after.is_empty() || !has_statement_start(after) {
                            Some("create-view-as".into())
                        } else {
                            None
                        }
                    } else {
                        Some("create-view-after-name".into())
                    }
                }
                DdlObjectKind::Index => {
                    if rest.is_empty() {
                        return Some("create-index-name".into());
                    }
                    let after_name = &rest[1..];
                    if after_name.is_empty() {
                        return Some("create-index-after-name".into());
                    }
                    if let Some(on_pos) =
                        after_name.iter().position(|word| word.eq_ignore_ascii_case("ON"))
                    {
                        let after_on = &after_name[on_pos + 1..];
                        if after_on.is_empty() {
                            Some("create-index-on".into())
                        } else if text
                            .rfind('(')
                            .is_some_and(|open| !text[open..].contains(')'))
                        {
                            Some("create-index-column-list".into())
                        } else {
                            Some("create-index-columns".into())
                        }
                    } else if after_name
                        .last()
                        .is_some_and(|word| word.eq_ignore_ascii_case("USING"))
                    {
                        Some("create-index-using".into())
                    } else {
                        Some("create-index-after-name".into())
                    }
                }
                DdlObjectKind::Trigger => {
                    if rest.is_empty() {
                        return Some("create-trigger-name".into());
                    }
                    let after_name = &rest[1..];
                    if after_name.is_empty() {
                        return Some(if is_mysql {
                            "create-trigger-timing".into()
                        } else {
                            "create-trigger-after-name".into()
                        });
                    }
                    if is_mysql {
                        let last = after_name
                            .last()
                            .map(|word| word.to_ascii_uppercase())
                            .unwrap_or_default();
                        if matches!(last.as_str(), "BEFORE" | "AFTER") {
                            return Some("create-trigger-event".into());
                        }
                        if matches!(last.as_str(), "INSERT" | "UPDATE" | "DELETE") {
                            return Some("create-trigger-after-name".into());
                        }
                        if last == "ON" {
                            return Some("create-trigger-on".into());
                        }
                        if let Some(on_pos) =
                            after_name.iter().position(|word| word.eq_ignore_ascii_case("ON"))
                        {
                            if has_statement_start(&after_name[on_pos + 1..]) {
                                return None;
                            }
                            return Some("create-trigger-tail".into());
                        }
                        Some("create-trigger-timing".into())
                    } else {
                        if after_name
                            .last()
                            .is_some_and(|word| word.eq_ignore_ascii_case("ON"))
                        {
                            return Some("create-trigger-on".into());
                        }
                        if let Some(on_pos) =
                            after_name.iter().position(|word| word.eq_ignore_ascii_case("ON"))
                        {
                            if has_statement_start(&after_name[on_pos + 1..]) {
                                return None;
                            }
                            return Some("create-trigger-tail".into());
                        }
                        Some("create-trigger-after-name".into())
                    }
                }
                DdlObjectKind::Procedure | DdlObjectKind::Function => {
                    if rest.is_empty() {
                        return Some("create-routine-name".into());
                    }
                    if let Some(as_pos) =
                        rest.iter().position(|word| word.eq_ignore_ascii_case("AS"))
                    {
                        let after = &rest[as_pos + 1..];
                        if after.is_empty()
                            || !after.iter().any(|word| {
                                matches!(
                                    word.to_ascii_uppercase().as_str(),
                                    "SELECT"
                                        | "WITH"
                                        | "INSERT"
                                        | "UPDATE"
                                        | "DELETE"
                                        | "BEGIN"
                                        | "SET"
                                        | "DECLARE"
                                        | "IF"
                                        | "RETURN"
                                        | "EXEC"
                                        | "EXECUTE"
                                        | "PRINT"
                                )
                            })
                        {
                            Some("statement-start".into())
                        } else {
                            None
                        }
                    } else {
                        Some("routine-after-name".into())
                    }
                }
                DdlObjectKind::Database | DdlObjectKind::Schema | DdlObjectKind::Other => {
                    if rest.is_empty() {
                        Some("create-object-name".into())
                    } else {
                        Some("create-object-options".into())
                    }
                }
            }
        }
        "ALTER" => {
            let pos = words.iter().position(|word| ddl_object_kind(word).is_some())?;
            let object = ddl_object_kind(words[pos])?;
            let rest = skip_ddl_prefix_words(&words[pos + 1..]);
            match object {
                DdlObjectKind::Table => {
                    if rest.is_empty() || text.trim_end().ends_with('.') {
                        return Some("alter-table-name".into());
                    }
                    let Some(action_pos) = rest.iter().position(|word| {
                        ALTER_TABLE_ACTIONS.contains(&word.to_ascii_uppercase().as_str())
                    }) else {
                        return Some("alter-table-action".into());
                    };
                    let action: Vec<String> = rest[action_pos..]
                        .iter()
                        .map(|word| word.to_ascii_uppercase())
                        .collect();
                    let last = action.last().map(String::as_str).unwrap_or("");
                    if action.len() == 1 {
                        return Some(match last {
                            "ADD" => "alter-table-add".into(),
                            "DROP" => "alter-table-drop".into(),
                            "COLUMN" => "alter-table-column-name".into(),
                            "CONSTRAINT" | "INDEX" | "KEY" => {
                                "alter-table-constraint-name".into()
                            }
                            _ => "alter-table-action".into(),
                        });
                    }
                    let prev = action[action.len() - 2].as_str();
                    if matches!(last, "COLUMN")
                        && matches!(prev, "ADD" | "DROP" | "ALTER" | "RENAME" | "MODIFY" | "CHANGE")
                    {
                        Some("alter-table-column-name".into())
                    } else if matches!(prev, "ADD" | "DROP")
                        && matches!(last, "PRIMARY" | "FOREIGN" | "UNIQUE" | "FULLTEXT" | "SPATIAL")
                    {
                        Some(if prev == "ADD" {
                            "alter-table-add".into()
                        } else {
                            "alter-table-drop".into()
                        })
                    } else if matches!(prev, "ADD" | "DROP")
                        && matches!(last, "CONSTRAINT" | "INDEX" | "KEY" | "DEFAULT" | "CHECK")
                    {
                        if matches!(last, "DEFAULT" | "CHECK") {
                            Some("alter-table-action".into())
                        } else {
                            Some("alter-table-constraint-name".into())
                        }
                    } else if matches!(last, "TO" | "AS")
                        && action.iter().any(|word| word == "RENAME")
                    {
                        Some("alter-table-column-name".into())
                    } else if prev == "CONSTRAINT" || prev == "INDEX" || prev == "KEY" {
                        Some("alter-table-constraint-name".into())
                    } else if last == "COLUMN" {
                        Some("alter-table-column-name".into())
                    } else {
                        Some("alter-table-action".into())
                    }
                }
                DdlObjectKind::View => {
                    if rest.is_empty() {
                        Some("alter-view-name".into())
                    } else if rest
                        .last()
                        .is_some_and(|word| word.eq_ignore_ascii_case("AS"))
                    {
                        Some("statement-start".into())
                    } else if has_statement_start(&rest) {
                        None
                    } else {
                        Some("routine-after-name".into())
                    }
                }
                DdlObjectKind::Procedure => {
                    if rest.is_empty() {
                        Some("alter-procedure-name".into())
                    } else if rest
                        .last()
                        .is_some_and(|word| word.eq_ignore_ascii_case("AS"))
                    {
                        Some("statement-start".into())
                    } else if has_statement_start(&rest) {
                        None
                    } else {
                        Some("routine-after-name".into())
                    }
                }
                DdlObjectKind::Function => {
                    if rest.is_empty() {
                        Some("alter-function-name".into())
                    } else if rest
                        .last()
                        .is_some_and(|word| word.eq_ignore_ascii_case("AS"))
                    {
                        Some("statement-start".into())
                    } else if has_statement_start(&rest) {
                        None
                    } else {
                        Some("routine-after-name".into())
                    }
                }
                DdlObjectKind::Trigger => {
                    if rest.is_empty() {
                        Some("alter-trigger-name".into())
                    } else if has_statement_start(&rest) {
                        None
                    } else {
                        Some("create-trigger-tail".into())
                    }
                }
                DdlObjectKind::Index => {
                    if rest.is_empty() {
                        Some("alter-index-name".into())
                    } else if rest
                        .last()
                        .is_some_and(|word| word.eq_ignore_ascii_case("ON"))
                    {
                        Some("create-index-on".into())
                    } else if rest.len() == 1 {
                        Some("create-index-after-name".into())
                    } else {
                        Some("alter-index-name".into())
                    }
                }
                DdlObjectKind::Database => {
                    if rest.is_empty() {
                        Some("alter-database-name".into())
                    } else {
                        Some("create-object-options".into())
                    }
                }
                DdlObjectKind::Schema => {
                    if rest.is_empty() {
                        Some("alter-schema-name".into())
                    } else {
                        Some("create-object-options".into())
                    }
                }
                DdlObjectKind::Other => {
                    if rest.is_empty() {
                        Some("alter-object-name".into())
                    } else {
                        Some("create-object-options".into())
                    }
                }
            }
        }
        "DROP" => {
            let pos = words.iter().position(|word| ddl_object_kind(word).is_some())?;
            let object = ddl_object_kind(words[pos])?;
            Some(
                match object {
                    DdlObjectKind::Table => "drop-table-name",
                    DdlObjectKind::View => "drop-view-name",
                    DdlObjectKind::Procedure => "drop-procedure-name",
                    DdlObjectKind::Function => "drop-function-name",
                    DdlObjectKind::Database => "drop-database-name",
                    DdlObjectKind::Schema => "drop-schema-name",
                    DdlObjectKind::Index => "drop-index-name",
                    DdlObjectKind::Trigger | DdlObjectKind::Other => "drop-object-name",
                }
                .into(),
            )
        }
        "TRUNCATE" => {
            if words.len() <= 1 {
                Some("truncate".into())
            } else {
                Some("drop-table-name".into())
            }
        }
        _ => None,
    }
}

/// Detect completion inside SQL Server table hints `WITH (...)` and query
/// hints `OPTION (...)`.
fn mssql_hint_clause(text: &str, dialect: Option<Dialect>) -> Option<&'static str> {
    if dialect != Some(Dialect::MsSql) {
        return None;
    }
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = bytes.len();
    while index > 0 {
        index -= 1;
        match bytes[index] {
            b')' => depth += 1,
            b'(' => {
                if depth > 0 {
                    depth -= 1;
                } else {
                    let before = text[..index].trim_end();
                    let word = before
                        .rsplit(|character: char| {
                            !(character.is_alphanumeric() || character == '_')
                        })
                        .next()
                        .unwrap_or("");
                    if word.eq_ignore_ascii_case("OPTION") {
                        let inner = &text[index + 1..];
                        if inner.ends_with(char::is_whitespace) {
                            let trimmed = inner.trim_end().to_ascii_uppercase();
                            let last = trimmed
                                .rsplit(|character: char| {
                                    !(character.is_alphanumeric() || character == '_')
                                })
                                .next()
                                .unwrap_or("");
                            if last == "PARAMETERIZATION" {
                                return Some("query-hint-parameterization");
                            }
                            if matches!(
                                last,
                                "MAXDOP" | "MAXRECURSION" | "FAST" | "QUERYTRACEON" | "LABEL"
                            ) || trimmed.ends_with("USE PLAN")
                                || trimmed.ends_with("OPTIMIZE FOR")
                                || trimmed.ends_with("OPTIMIZE FOR UNKNOWN")
                                || trimmed.ends_with("USE HINT")
                            {
                                return Some("hint-argument");
                            }
                        }
                        return Some("query-hint");
                    }
                    if word.eq_ignore_ascii_case("WITH") {
                        let inner = &text[index + 1..];
                        if inner.ends_with(char::is_whitespace) {
                            let trimmed = inner.trim_end().to_ascii_uppercase();
                            let last = trimmed
                                .rsplit(|character: char| {
                                    !(character.is_alphanumeric() || character == '_')
                                })
                                .next()
                                .unwrap_or("");
                            if matches!(
                                last,
                                "INDEX" | "FORCESEEK" | "SPATIAL_WINDOW_MAX_CELLS"
                            ) {
                                return Some("hint-argument");
                            }
                        }
                        return Some("table-hint");
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn wildcard_star_index(text: &str, cursor: usize, depth: usize) -> Option<usize> {
    if depth != 0 {
        return None;
    }
    let mut star: Option<usize> = None;
    if char_at(text, cursor) == Some('*') {
        star = Some(cursor);
    } else if let Some((prev_index, character)) = prev_non_space(text, cursor)
        && character == '*'
    {
        star = Some(prev_index);
    }
    let star = star?;
    let Some((before_index, before)) = prev_non_space(text, star) else {
        return Some(star);
    };
    if before == ',' || before == '(' {
        return Some(star);
    }
    let mut word_start = before_index;
    while let Some((prev_index, character)) = prev_char(text, word_start) {
        if character.is_ascii_alphabetic() || character == '_' {
            word_start = prev_index;
        } else {
            break;
        }
    }
    let word_end = before_index + before.len_utf8();
    let word = text[word_start..word_end].to_lowercase();
    if ["select", "distinct", "all", "top"].contains(&word.as_str()) {
        Some(star)
    } else {
        None
    }
}

fn prev_non_space(text: &str, index: usize) -> Option<(usize, char)> {
    let mut position = index;
    while let Some((prev_index, character)) = prev_char(text, position) {
        if !character.is_whitespace() {
            return Some((prev_index, character));
        }
        position = prev_index;
    }
    None
}

static INSERT_COLUMN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:^|[;\n])\s*(?:insert|replace)\s+(?:(?:low_priority|delayed|high_priority|ignore)\s+)*(?:into\s+)?([`"\[\]A-Za-z0-9_$#@.]+)\s*(?:partition\s*\([^)]*\)\s*)?$"#)
        .expect("insert column regex")
});

fn insert_column_table(masked_before: &str, original_before: &str) -> Option<TableReference> {
    let bytes = masked_before.as_bytes();
    let mut depth = 0i32;
    let mut open = None;
    for index in (0..bytes.len()).rev() {
        match bytes[index] {
            b')' => depth += 1,
            b'(' => {
                if depth == 0 {
                    open = Some(index);
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    let open = open?;
    let before = original_before.get(..open)?;
    let captures = INSERT_COLUMN_RE.captures(before)?;
    let raw: String = captures
        .get(1)?
        .as_str()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let parts = split_identifier(&raw);
    let table = parts.last()?.clone();
    let schema = (parts.len() >= 3).then(|| parts[parts.len() - 2].clone());
    let database = (parts.len() >= 3).then(|| parts[0].clone());
    Some(TableReference {
        raw,
        parts,
        table,
        schema,
        database,
        alias: None,
    })
}

fn is_completion_prefix_char(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(character, '_' | '$' | '#' | '@' | '.' | '[' | ']' | '`')
        || character as u32 >= 0x80
}

static DBCC_COMMAND_CONTEXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bDBCC\s*$").expect("dbcc context regex"));
static DBCC_PARTIAL_CONTEXT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bDBCC\s+[A-Za-z_][A-Za-z0-9_$]*$").expect("dbcc partial regex")
});
static DBCC_WITH_CONTEXT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bDBCC\s+[A-Za-z_][A-Za-z0-9_$]*\s+WITH\s*$").expect("dbcc with regex")
});
static DBCC_WITH_PARTIAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bDBCC\s+[A-Za-z_][A-Za-z0-9_$]*\s+WITH\s+[A-Za-z_][A-Za-z0-9_$]*$")
        .expect("dbcc with partial regex")
});

pub fn extract_completion_context(
    text: &str,
    cursor_byte: usize,
    dialect: Option<Dialect>,
) -> CompletionContext {
    let _ = dialect;
    let safe_cursor = floor_char_boundary(text, cursor_byte.min(text.len()));
    let mut start = safe_cursor;
    while let Some((prev_index, character)) = prev_char(text, start) {
        if !is_completion_prefix_char(character) {
            break;
        }
        start = prev_index;
    }
    let mut prefix = text[start..safe_cursor].to_string();
    let dot = prefix.rfind('.');
    let mut qualifier = dot
        .map(|index| prefix[..index].to_string())
        .unwrap_or_default();
    let mut needle = dot
        .map(|index| prefix[index + 1..].to_string())
        .unwrap_or_else(|| prefix.clone());
    let mut replace_start = start + dot.map(|index| index + 1).unwrap_or(0);

    let scan = scan_sql(text, safe_cursor);
    let statement = text
        .get(scan.statement_start..scan.statement_end)
        .unwrap_or("")
        .to_string();
    let raw_statement = text
        .get(scan.statement_start..scan.statement_end)
        .unwrap_or("");
    let raw_before = text.get(scan.statement_start..safe_cursor).unwrap_or("");
    let is_mysql_family = matches!(dialect, Some(Dialect::MySql) | Some(Dialect::MariaDb));
    let mysql_show_like = if is_mysql_family {
        super::mysql::mysql_show_variables_like(raw_before, scan.statement_start)
    } else {
        None
    };
    let mysql_system_variable = if is_mysql_family && mysql_show_like.is_none() {
        super::mysql::mysql_system_variable_prefix(text, start, safe_cursor)
    } else {
        None
    };
    if let Some(like) = &mysql_show_like {
        prefix = like.needle.clone();
        needle = like.needle.clone();
        qualifier.clear();
        replace_start = like.replace_start;
    }
    if let Some((variable_start, variable_needle)) = &mysql_system_variable {
        prefix = variable_needle.clone();
        needle = variable_needle.clone();
        qualifier.clear();
        replace_start = *variable_start;
    }
    let is_mssql = dialect == Some(Dialect::MsSql);
    let mssql_system_variable = is_mssql
        && text
            .get(..safe_cursor)
            .unwrap_or("")
            .trim_end()
            .ends_with("@@");
    if mssql_system_variable {
        prefix.clear();
        needle.clear();
        qualifier.clear();
        replace_start = safe_cursor;
    }
    let (masked_statement, masked_before) = if is_mysql_family {
        (
            super::mysql::mysql_mask_text(raw_statement),
            super::mysql::mysql_mask_text(raw_before),
        )
    } else {
        (
            scan.masked
                .get(scan.statement_start..scan.statement_end)
                .unwrap_or("")
                .to_string(),
            scan.masked
                .get(scan.statement_start..safe_cursor)
                .unwrap_or("")
                .to_string(),
        )
    };
    let optimizer_hint = if is_mysql_family {
        super::mysql::mysql_optimizer_hint(raw_before)
    } else {
        None
    };
    let executable_comment_open = is_mysql_family
        && super::mysql::mysql_in_executable_comment(raw_before);
    let mut in_literal = matches!(
        scan.mode,
        ScanMode::Single | ScanMode::Double | ScanMode::Line | ScanMode::Block
    );
    if is_mysql_family {
        in_literal = match scan.mode {
            ScanMode::Single | ScanMode::Double => true,
            ScanMode::Line => super::mysql::mysql_in_line_comment(raw_before),
            ScanMode::Block => !executable_comment_open,
            _ => false,
        };
    }
    if optimizer_hint.is_some() || executable_comment_open {
        in_literal = false;
    }
    if is_mysql_family && super::mysql::mysql_in_line_comment(raw_before) {
        in_literal = true;
    }
    let star = wildcard_star_index(text, safe_cursor, scan.depth);
    let mut replace_end = safe_cursor;
    if let Some(like) = &mysql_show_like {
        replace_end = like.replace_end;
    } else if let Some(star_index) = star
        && !in_literal
    {
        prefix.clear();
        qualifier.clear();
        needle.clear();
        replace_start = star_index;
        replace_end = star_index + 1;
    } else if scan.mode == ScanMode::Bracket || scan.mode == ScanMode::Backtick {
        let (quote, close_quote) = if scan.mode == ScanMode::Bracket {
            ('[', ']')
        } else {
            ('`', '`')
        };
        if text
            .get(replace_start..)
            .is_some_and(|rest| rest.starts_with(quote))
        {
            if needle.starts_with(quote) {
                needle = needle[quote.len_utf8()..].to_string();
            }
            replace_end = if char_at(text, safe_cursor) == Some(close_quote) {
                safe_cursor + close_quote.len_utf8()
            } else {
                safe_cursor
            };
        }
    }

    let insert_table = if in_literal {
        None
    } else {
        insert_column_table(&masked_before, raw_before)
    };
    let tables = dialect
        .and_then(|target| analyze_statement(&statement, Some(target)))
        .filter(|analysis| !analysis.tables.is_empty())
        .map(|analysis| analysis.tables)
        .unwrap_or_else(|| parse_tables(&masked_statement));
    // Exclude the identifier fragment currently being typed from all clause
    // detection. The fragment is only used to match candidates and compute the
    // replacement range, so a completed keyword keeps its own suggestion until
    // a delimiter (space, comma, paren, etc.) is typed.
    let fragment_end = start
        .saturating_sub(scan.statement_start)
        .min(masked_before.len());
    let clause_source = masked_before
        .get(..fragment_end)
        .unwrap_or(masked_before.as_str());
    let raw_clause_source = raw_before
        .get(..fragment_end.min(raw_before.len()))
        .unwrap_or(raw_before);
    let dbcc_context = DBCC_COMMAND_CONTEXT_RE.is_match(clause_source)
        || DBCC_PARTIAL_CONTEXT_RE.is_match(clause_source);
    let dbcc_with_context = DBCC_WITH_CONTEXT_RE.is_match(clause_source)
        || DBCC_WITH_PARTIAL_RE.is_match(clause_source);
    let clause = if mysql_show_like.is_some() {
        super::mysql::SHOW_VARIABLES_LIKE_CLAUSE.to_string()
    } else if mysql_system_variable.is_some() {
        "mysql-system-variable".to_string()
    } else if mssql_system_variable {
        "mssql-system-variable".to_string()
    } else if dialect == Some(Dialect::MsSql)
        && raw_before.trim().is_empty()
        && !text.trim().is_empty()
    {
        "mssql-statement-start".to_string()
    } else if is_mysql_family
        && text
            .get(..safe_cursor)
            .unwrap_or("")
            .trim_start()
            .to_ascii_uppercase()
            .starts_with("BEGIN NOT ATOMIC")
        && raw_before.trim_start().to_ascii_uppercase().starts_with("END")
    {
        "mysql-no-suggest".to_string()
    } else if is_mysql_family
        && raw_before.trim().is_empty()
        && !raw_before.is_empty()
    {
        let full_before = text.get(..safe_cursor).unwrap_or("");
        let upper = full_before.trim_start().to_ascii_uppercase();
        let starts_program = ["CREATE PROCEDURE", "CREATE FUNCTION", "CREATE TRIGGER", "CREATE EVENT", "CREATE DEFINER"]
            .iter()
            .any(|prefix| upper.starts_with(prefix))
            || upper.starts_with("BEGIN NOT ATOMIC");
        if starts_program && upper.contains("BEGIN") {
            if upper.starts_with("BEGIN NOT ATOMIC") {
                "mysql-no-suggest".to_string()
            } else {
                "mysql-program-statement".to_string()
            }
        } else {
            "mysql-statement-start".to_string()
        }
    } else if let Some(hint) = optimizer_hint {
        hint.to_string()
    } else if dbcc_context {
        "dbcc".to_string()
    } else if dbcc_with_context {
        "dbcc-with".to_string()
    } else if dialect == Some(Dialect::MsSql) && mssql_go_prefix_line(raw_before) {
        "mssql-statement-start".to_string()
    } else {
        // Do not let the identifier currently being typed look like a clause
        // keyword: in `SELECT * FROM ex|` the fragment `ex` is the needle, and
        // even a complete word like `exec` after FROM is an object prefix.
        if is_mysql_family {
            let trimmed_source = raw_clause_source.trim_start();
            let first_word: String = trimmed_source
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect::<String>()
                .to_ascii_uppercase();
            let skip_expression_override = matches!(
                first_word.as_str(),
                "CREATE" | "ALTER" | "DROP" | "BEGIN" | "START" | "DELIMITER"
            );
            if !skip_expression_override
                && let Some(expr) = super::mysql::mysql_expression_clause(raw_clause_source)
            {
                expr.to_string()
            } else if let Some(mysql) = super::mysql::mysql_clause(raw_clause_source, dialect) {
                mysql.to_string()
            } else {
                clause_at(clause_source)
            }
        } else if dialect == Some(Dialect::MsSql)
            && super::mssql::mssql_system_time_complete(raw_clause_source)
        {
            "mssql-from-after-source".to_string()
        } else if dialect == Some(Dialect::MsSql)
            && super::mssql::mssql_merge_update_complete(raw_clause_source)
        {
            "mssql-merge-after-action".to_string()
        } else if dialect == Some(Dialect::MsSql)
            && let Some(mssql) = super::mssql::mssql_clause(clause_source)
        {
            mssql.to_string()
        } else if let Some(hint) = mssql_hint_clause(&masked_before, dialect) {
            hint.to_string()
        } else if let Some(ddl) = ddl_clause(clause_source, dialect) {
            ddl
        } else {
            let scanned = clause_at(clause_source);
            let last_word = clause_source
                .trim_end()
                .rsplit(|character: char| !(character.is_alphanumeric() || character == '_'))
                .next()
                .unwrap_or("");
            if dialect == Some(Dialect::MsSql)
                && is_relation_clause(&scanned)
                && last_word.eq_ignore_ascii_case("WITH")
            {
                "table-hint-paren".into()
            } else {
                scanned
            }
        }
    };
    let mut tables = tables;
    if dialect == Some(Dialect::MsSql)
        && tables.is_empty()
        && matches!(
            clause.as_str(),
            "mssql-create-index-columns" | "mssql-create-index-include-columns"
        )
    {
        let raw = super::mssql::index_target_table(&statement)
            .or_else(|| super::mssql::statistics_target_table(&statement));
        if let Some(raw) = raw {
            let parts = split_identifier(&raw);
            if let Some(table) = parts.last().cloned() {
                let schema = (parts.len() >= 2).then(|| parts[parts.len() - 2].clone());
                let database = (parts.len() >= 3).then(|| parts[0].clone());
                tables.push(TableReference {
                    raw,
                    parts,
                    table,
                    schema,
                    database,
                    alias: None,
                });
            }
        }
    }
    let mut slot = completion_slot_for_clause(&clause);
    if insert_table.is_some() {
        slot = CompletionSlot::ColumnName;
    } else if !qualifier.is_empty() && slot == CompletionSlot::Expression {
        slot = CompletionSlot::ColumnName;
    }
    let trigger_target = if dialect == Some(Dialect::MsSql) {
        super::mssql::active_trigger_target(text.get(..safe_cursor).unwrap_or(""))
    } else {
        None
    };
    CompletionContext {
        prefix,
        start,
        needle,
        qualifier,
        replace_start,
        replace_end,
        statement,
        statement_start: scan.statement_start,
        tables,
        clause,
        slot,
        wildcard: star.is_some(),
        in_literal,
        depth: scan.depth,
        insert_column_list: insert_table.is_some(),
        insert_table,
        trigger_target,
    }
}

pub fn filter_completions(items: &[String], prefix: &str, limit: usize) -> Vec<String> {
    let needle = prefix.trim().to_lowercase();
    let mut seen = HashSet::new();
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    for item in items {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if !seen.insert(key.clone()) {
            continue;
        }
        if needle.is_empty() || key.starts_with(&needle) {
            starts.push(trimmed.to_string());
        } else if key.contains(&needle) {
            contains.push(trimmed.to_string());
        }
    }
    let compare = |left: &String, right: &String| {
        left.to_lowercase()
            .cmp(&right.to_lowercase())
            .then_with(|| left.cmp(right))
    };
    starts.sort_by(compare);
    contains.sort_by(compare);
    starts.extend(contains);
    starts.truncate(limit.max(1));
    starts
}

pub fn completion_result_limit(context: &CompletionContext) -> usize {
    if context.qualifier.is_empty() {
        200
    } else {
        2000
    }
}

fn match_segment_indices(
    value: &[char],
    query: &str,
    allow_segment_anywhere: bool,
) -> Option<Vec<usize>> {
    let query_segments: Vec<Vec<char>> = query
        .split('_')
        .filter(|segment| !segment.is_empty())
        .map(|segment| segment.chars().collect())
        .collect();
    if query_segments.is_empty() {
        return None;
    }
    if query_segments.len() == 1 && !allow_segment_anywhere {
        return None;
    }
    let mut value_segments: Vec<(usize, &[char])> = Vec::new();
    let mut start = 0usize;
    for (index, character) in value.iter().enumerate() {
        if *character == '_' {
            value_segments.push((start, &value[start..index]));
            start = index + 1;
        }
    }
    value_segments.push((start, &value[start..]));
    let mut indices = Vec::new();
    let mut cursor = 0usize;
    for (query_index, segment) in query_segments.iter().enumerate() {
        let mut found = None;
        for (position, (_, text)) in value_segments.iter().enumerate().skip(cursor) {
            if text.starts_with(segment) {
                found = Some(position);
                break;
            }
        }
        let found = found?;
        if query_index == 0
            && query_segments.len() > 1
            && !allow_segment_anywhere
            && found != 0
        {
            return None;
        }
        let (segment_start, _) = value_segments[found];
        for offset in 0..segment.len() {
            indices.push(segment_start + offset);
        }
        cursor = found + 1;
    }
    Some(indices)
}

fn match_segment_prefix(value: &[char], query: &str, allow_segment_anywhere: bool) -> bool {
    match_segment_indices(value, query, allow_segment_anywhere).is_some()
}

fn match_subsequence(value: &[char], query: &str) -> Option<Vec<usize>> {
    let mut indices = Vec::new();
    let mut position = 0usize;
    for character in query.chars() {
        let mut found = None;
        for index in position..value.len() {
            if value[index] != character {
                continue;
            }
            let boundary = index == 0 || !value[index - 1].is_ascii_alphanumeric();
            if boundary {
                found = Some(index);
                break;
            }
        }
        if found.is_none() {
            found = (position..value.len()).find(|&index| value[index] == character);
        }
        let found = found?;
        indices.push(found);
        position = found + 1;
    }
    Some(indices)
}

fn candidate_matches(
    label: &str,
    query: &str,
    allow_segment_anywhere: bool,
) -> Option<Vec<usize>> {
    if query.is_empty() {
        return Some(Vec::new());
    }
    let lower: Vec<char> = label.to_lowercase().chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    if lower == query_chars {
        return Some((0..query_chars.len().min(lower.len())).collect());
    }
    if lower.starts_with(&query_chars) {
        return Some((0..query_chars.len()).collect());
    }
    if let Some(found) = match_segment_indices(&lower, query, allow_segment_anywhere) {
        return Some(found);
    }
    match_subsequence(&lower, query)
}

fn match_tier_for(label: &str, matches: &[usize], query: &str) -> u8 {
    if query.is_empty() {
        return 4;
    }
    let lower: Vec<char> = label.to_lowercase().chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    if lower == query_chars {
        return 0;
    }
    if lower.starts_with(&query_chars) {
        return 1;
    }
    let word_starts = matches.iter().all(|&index| {
        index == 0
            || !lower
                .get(index - 1)
                .is_some_and(|character| character.is_ascii_alphanumeric())
    });
    if word_starts { 2 } else { 3 }
}

fn match_score(tier: u8) -> i64 {
    match tier {
        0 => 2000,
        1 => 1600,
        2 => 600,
        3 => 200,
        _ => 0,
    }
}

struct RankContextInfo {
    expectation: CompletionExpectation,
    mentioned_tables: HashSet<String>,
    qualifier: String,
    qualifier_table: Option<String>,
    qualifier_schema: Option<String>,
}

fn describe_rank_context(context: Option<&CompletionContext>) -> Option<RankContextInfo> {
    let context = context?;
    let mentioned_tables: HashSet<String> = context
        .tables
        .iter()
        .map(|table| table.table.to_lowercase())
        .filter(|table| !table.is_empty())
        .collect();
    let qualifier = context.qualifier.trim().to_lowercase();
    let mut qualifier_table = None;
    let mut qualifier_schema = None;
    if !qualifier.is_empty() {
        for table in &context.tables {
            let table_name = table.table.to_lowercase();
            if table.alias.as_deref().map(str::to_lowercase).as_deref() == Some(qualifier.as_str())
                || table_name == qualifier
                || table.parts.join(".").to_lowercase() == qualifier
            {
                qualifier_table = Some(table_name.clone());
            }
            if table.schema.as_deref().map(str::to_lowercase).as_deref()
                == Some(qualifier.as_str())
                || table.database.as_deref().map(str::to_lowercase).as_deref()
                    == Some(qualifier.as_str())
            {
                qualifier_schema = Some(qualifier.clone());
            }
        }
    }
    Some(RankContextInfo {
        expectation: completion_expectation(context),
        mentioned_tables,
        qualifier,
        qualifier_table,
        qualifier_schema,
    })
}

fn context_score(candidate: &CompletionCandidate, info: Option<&RankContextInfo>) -> i64 {
    let Some(info) = info else {
        return 0;
    };
    let mut score = 0i64;
    let expectation = &info.expectation;
    match candidate.kind {
        CompletionKind::Column => {
            score += if expectation.columns { 40 } else { -20 };
            if expectation.join_on && candidate.primary_key {
                score += 40;
            }
        }
        CompletionKind::Variable => {
            score += if expectation.columns { 40 } else { -20 };
        }
        CompletionKind::Alias => {
            score += if expectation.columns { 40 } else { -10 };
        }
        CompletionKind::Table | CompletionKind::View => {
            score += if expectation.tables { 40 } else { -30 };
        }
        CompletionKind::Procedure => {
            score += if expectation.procedures { 40 } else { -30 };
        }
        CompletionKind::Function => {
            score += if expectation.columns { 20 } else { -10 };
        }
        CompletionKind::Schema => {
            score += if expectation.schemas { 20 } else { -10 };
        }
        CompletionKind::Database => {
            score += if expectation.databases { 20 } else { -10 };
        }
        _ => {}
    }
    if let Some(table) = candidate.table.as_deref() {
        let table = table.to_lowercase();
        if info.mentioned_tables.contains(&table) {
            score += 60;
        }
        if info.qualifier_table.as_deref() == Some(table.as_str()) {
            score += 120;
        }
        if !info.qualifier.is_empty() && table == info.qualifier {
            score += 80;
        }
    }
    if let Some(schema) = candidate.schema.as_deref()
        && !info.qualifier.is_empty()
    {
        let schema = schema.to_lowercase();
        if schema == info.qualifier {
            score += 80;
        } else if info.qualifier_schema.as_deref() == Some(schema.as_str()) {
            score += 60;
        }
    }
    score
}

fn is_common_keyword(candidate: &CompletionCandidate) -> bool {
    candidate.kind == CompletionKind::Keyword
        && COMMON_KEYWORDS.contains(&candidate.label.to_uppercase().as_str())
}

fn compare_labels(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| left.cmp(right))
}

/// Reference `rankCompletions`: scoring, strict-prefix filtering, dedupe and limit.
pub fn rank_completions(
    candidates: Vec<CompletionCandidate>,
    needle: &str,
    context: Option<&CompletionContext>,
    limit: usize,
) -> Vec<CompletionCandidate> {
    let query = needle.trim().to_lowercase();
    let allow_segment_anywhere = context
        .map(|context| !context.qualifier.is_empty())
        .unwrap_or(false);
    let rank_context = describe_rank_context(context);

    struct Scored {
        item: CompletionCandidate,
        score: i64,
        tier: u8,
        segment: bool,
    }

    let mut ranked = Vec::new();
    for mut candidate in candidates {
        let label = candidate.label.trim().to_string();
        if label.is_empty() {
            continue;
        }
        let Some(matches) = candidate_matches(&label, &query, allow_segment_anywhere) else {
            continue;
        };
        candidate.label = label;
        candidate.matches = matches;
        ranked.push(candidate);
    }

    let scored: Vec<Scored> = ranked
        .into_iter()
        .map(|item| {
            let lower: Vec<char> = item.label.to_lowercase().chars().collect();
            let tier = match_tier_for(&item.label, &item.matches, &query);
            let segment = tier > 1 && match_segment_prefix(&lower, &query, allow_segment_anywhere);
            let score = match_score(tier)
                + if segment { 900 } else { 0 }
                + kind_score(item.kind)
                + i64::from(item.boost)
                + context_score(&item, rank_context.as_ref());
            Scored {
                item,
                score,
                tier,
                segment,
            }
        })
        .collect();

    let mut visible = scored;
    if !query.is_empty() {
        let has_prefix = visible.iter().any(|entry| entry.tier <= 1);
        if has_prefix {
            visible.retain(|entry| entry.tier <= 1 || entry.segment);
        } else {
            let has_word_start = visible.iter().any(|entry| entry.tier == 2);
            if has_word_start {
                visible.retain(|entry| {
                    !(entry.tier == 3
                        && matches!(
                            entry.item.kind,
                            CompletionKind::Keyword
                                | CompletionKind::Function
                                | CompletionKind::Type
                        ))
                });
            }
        }
    }
    visible.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| {
                let left_priority = left
                    .item
                    .priority
                    .unwrap_or_else(|| completion_kind_priority(left.item.kind));
                let right_priority = right
                    .item
                    .priority
                    .unwrap_or_else(|| completion_kind_priority(right.item.kind));
                left_priority.cmp(&right_priority)
            })
            .then_with(|| {
                let left_common = is_common_keyword(&left.item);
                let right_common = is_common_keyword(&right.item);
                right_common.cmp(&left_common)
            })
            .then_with(|| right.item.usage.cmp(&left.item.usage))
            .then_with(|| compare_labels(&left.item.label, &right.item.label))
    });

    let mut seen = HashSet::new();
    let mut result = Vec::new();
    let cap = limit.max(1);
    for entry in visible {
        let key = entry.item.label.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        result.push(entry.item);
        if result.len() >= cap {
            break;
        }
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignKeyJoinReference {
    pub table: String,
    pub columns: Vec<String>,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
}

pub fn foreign_key_join_targets(
    references: &[ForeignKeyJoinReference],
    referenced_tables: &[String],
) -> Vec<ForeignKeyJoinReference> {
    let referenced: HashSet<String> = referenced_tables
        .iter()
        .filter_map(|name| name.split('.').last().map(str::to_lowercase))
        .filter(|name| !name.is_empty())
        .collect();
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for reference in references {
        let target = reference
            .referenced_table
            .split('.')
            .last()
            .unwrap_or("")
            .to_lowercase();
        if target.is_empty() || referenced.contains(&target) || !seen.insert(target) {
            continue;
        }
        result.push(reference.clone());
    }
    result
}

pub fn foreign_key_equalities(
    references: &[ForeignKeyJoinReference],
    referenced_tables: &[String],
) -> Vec<ForeignKeyJoinReference> {
    let last_of = |name: &str| name.split('.').last().unwrap_or("").to_lowercase();
    let referenced: HashSet<String> = referenced_tables
        .iter()
        .map(|name| last_of(name))
        .filter(|name| !name.is_empty())
        .collect();
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for reference in references {
        let source = last_of(&reference.table);
        let target = last_of(&reference.referenced_table);
        if source.is_empty()
            || target.is_empty()
            || source == target
            || !referenced.contains(&target)
        {
            continue;
        }
        let key = format!(
            "{}:{}:{}:{}",
            source,
            target,
            reference.columns.join(","),
            reference.referenced_columns.join(",")
        );
        if !seen.insert(key) {
            continue;
        }
        result.push(reference.clone());
    }
    result
}

pub fn suggest_join_alias(table_name: &str, used_aliases: &[String]) -> String {
    let bare = table_name
        .split('.')
        .last()
        .unwrap_or(table_name)
        .trim_matches(|character| matches!(character, '"' | '`' | '[' | ']'))
        .to_lowercase();
    let base = bare
        .chars()
        .find(|character| character.is_ascii_lowercase())
        .unwrap_or('t');
    let used: HashSet<String> = used_aliases.iter().map(|alias| alias.to_lowercase()).collect();
    for index in 1..1000 {
        let alias = format!("{base}{index}");
        if !used.contains(&alias) {
            return alias;
        }
    }
    format!("{base}1000")
}

pub fn build_join_condition(
    source_ref: &str,
    target_ref: &str,
    columns: &[String],
    referenced_columns: &[String],
) -> String {
    columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let referenced = referenced_columns
                .get(index)
                .filter(|value| !value.is_empty())
                .unwrap_or(column);
            format!("{source_ref}.{column} = {target_ref}.{referenced}")
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

pub fn exclude_referenced_tables(
    candidates: Vec<CompletionCandidate>,
    context: &CompletionContext,
) -> Vec<CompletionCandidate> {
    if !["from", "into", "update", "table", "view"].contains(&context.clause.as_str()) {
        return candidates;
    }
    let typing = context.prefix.trim().to_lowercase();
    let referenced: HashSet<String> = context
        .tables
        .iter()
        .filter(|table| {
            if typing.is_empty() {
                return true;
            }
            let raw = table.raw.to_lowercase();
            let qualified = table.parts.join(".").to_lowercase();
            !(raw.starts_with(&typing) || qualified.starts_with(&typing))
        })
        .map(|table| table.table.to_lowercase())
        .filter(|table| !table.is_empty())
        .collect();
    if referenced.is_empty() {
        return candidates;
    }
    candidates
        .into_iter()
        .filter(|candidate| {
            if !matches!(candidate.kind, CompletionKind::Table | CompletionKind::View) {
                return true;
            }
            let last = candidate
                .label
                .split('.')
                .last()
                .unwrap_or("")
                .to_lowercase();
            !referenced.contains(&last)
        })
        .collect()
}

pub fn match_completion_case(completion: &str, typed: &str) -> String {
    let typed_letters: String = typed
        .chars()
        .filter(|character| character.is_ascii_alphabetic())
        .collect();
    if typed_letters.is_empty() {
        return completion.to_string();
    }
    let completion_letters: String = completion
        .chars()
        .filter(|character| character.is_ascii_alphabetic())
        .collect();
    if completion_letters.is_empty() {
        return completion.to_string();
    }
    let all_lower = completion_letters == completion_letters.to_lowercase();
    let all_upper = completion_letters == completion_letters.to_uppercase();
    if !all_lower && !all_upper {
        return completion.to_string();
    }
    if typed_letters == typed_letters.to_uppercase() {
        completion.to_uppercase()
    } else if typed_letters == typed_letters.to_lowercase() {
        completion.to_lowercase()
    } else {
        completion.to_string()
    }
}

static ATTACHED_DATABASE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bATTACH\s+(?:DATABASE\s+)?(?:'[^']*'|"[^"]*")\s+AS\s+([`"\[]?[A-Za-z0-9_$]+[`"\]]?)"#)
        .expect("attach regex")
});

pub fn extract_attached_databases(text: &str) -> Vec<String> {
    let mut aliases: Vec<String> = Vec::new();
    for captures in ATTACHED_DATABASE_RE.captures_iter(text) {
        let Some(raw) = captures.get(1) else {
            continue;
        };
        let alias = unquote_identifier(raw.as_str());
        if !alias.is_empty()
            && !aliases
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&alias))
        {
            aliases.push(alias);
        }
    }
    aliases
}

static AUTO_ON_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bON\s+$").expect("auto on regex"));
static AUTO_JOIN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bJOIN\b").expect("auto join regex"));
static AUTO_DBCC_WITH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)\bDBCC\b[\s\S]*\bWITH\s+$").expect("auto dbcc with regex")
});
/// Auto-open completion after `JOIN ... ON`, `DBCC ... WITH`, or a keyword
/// supported by `dialect` followed by whitespace.
pub fn should_auto_trigger_completion_for(before: &str, dialect: Option<Dialect>) -> bool {
    if AUTO_ON_RE.is_match(before) && AUTO_JOIN_RE.is_match(before) {
        return true;
    }
    if AUTO_DBCC_WITH_RE.is_match(before) {
        return true;
    }
    if !before.ends_with(char::is_whitespace) {
        return false;
    }
    let trimmed = before.trim_end();
    let word = trimmed
        .rsplit(|character: char| !(character.is_alphanumeric() || character == '_'))
        .next()
        .unwrap_or("");
    if word.is_empty() {
        return false;
    }
    let upper = word.to_ascii_uppercase();
    match dialect {
        Some(dialect) => keyword_exists_in_dialect(dialect, &upper),
        None => {
            keyword_exists_in_dialect(Dialect::MsSql, &upper)
                || keyword_exists_in_dialect(Dialect::MySql, &upper)
                || keyword_exists_in_dialect(Dialect::MariaDb, &upper)
                || keyword_exists_in_dialect(Dialect::Sqlite, &upper)
        }
    }
}

/// Dialect-agnostic convenience wrapper.
pub fn should_auto_trigger_completion(before: &str) -> bool {
    should_auto_trigger_completion_for(before, None)
}

static COMMA_END_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r",\s*$").expect("comma regex"));
static OPEN_PAREN_END_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(\s*$").expect("paren regex"));
static TOP_END_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:SELECT|UPDATE|INSERT(?:\s+INTO)?|DELETE(?:\s+FROM)?)\s+(?:DISTINCT\s+|ALL\s+)?TOP\s*(?:\(\s*[^()]*\)|\d+)\s*(?:PERCENT\s*)?(?:WITH\s+TIES\s*)?$",
    )
    .expect("top regex")
});
static SELECT_TOP_PAREN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bSELECT\s+(?:DISTINCT\s+|ALL\s+)?TOP\s*\($").expect("top paren regex")
});
static PIVOT_OPEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:PIVOT|UNPIVOT)\s*\(\s*$").expect("pivot regex")
});

pub fn should_open_completion_on_input(
    text: &str,
    cursor_byte: usize,
    inserted: bool,
    context: Option<&CompletionContext>,
    dialect: Option<Dialect>,
) -> bool {
    let safe_cursor = floor_char_boundary(text, cursor_byte.min(text.len()));
    if text.len() > 1_000_000 {
        return false;
    }
    let typed = prev_char(text, safe_cursor).map(|(_, character)| character);
    let before_cursor = &text[..safe_cursor];
    let owned_context;
    let context = match context {
        Some(context) => context,
        None => {
            owned_context = extract_completion_context(text, safe_cursor, dialect);
            &owned_context
        }
    };
    if context.in_literal {
        return context.allows_literal_completion();
    }
    let hint_open = matches!(context.clause.as_str(), "table-hint" | "query-hint");
    if hint_open && typed.is_some_and(|character| matches!(character, '(' | ',') || character.is_whitespace()) {
        return true;
    }
    if typed == Some('(')
        && (super::mssql::opens_on_open_paren(&context.clause)
            || (dialect == Some(Dialect::MsSql)
                && matches!(context.clause.as_str(), "values" | "group by"))
            || (context.clause == "select"
                && (SELECT_TOP_PAREN_RE.is_match(before_cursor)
                    || PIVOT_OPEN_RE.is_match(before_cursor))))
    {
        return true;
    }
    if typed.is_some_and(char::is_whitespace)
        && context.clause == "select"
        && PIVOT_OPEN_RE.is_match(before_cursor)
    {
        return true;
    }
    if typed == Some(':')
        && before_cursor.ends_with("::")
        && context.clause.starts_with("mssql-")
    {
        return true;
    }
    if typed.is_some_and(char::is_whitespace) && TOP_END_RE.is_match(before_cursor) {
        return true;
    }
    if typed == Some('=') && super::mssql::opens_on_equals(&context.clause) {
        return true;
    }
    if typed == Some('=')
        && matches!(dialect, Some(Dialect::MySql) | Some(Dialect::MariaDb))
        && matches!(
            context.clause.as_str(),
            "where"
                | "on"
                | "having"
                | "set"
                | "mysql-set-operator"
                | "mysql-assignment-operator"
                | "mysql-index-option-eq"
                | "mysql-table-option-eq"
                | "mysql-explain-format"
                | "mysql-explain-format-eq"
                | "mysql-database-on-only"
                | "mysql-signal-operator"
        )
    {
        return true;
    }
    if typed == Some(',') && super::mssql::opens_on_comma(&context.clause) {
        return true;
    }
    if typed.is_some_and(char::is_whitespace) && super::mssql::opens_on_space(&context.clause) {
        return true;
    }
    if context.clause.starts_with("mysql-optimizer-hint")
        && typed.is_some_and(|character| character == '(' || character.is_whitespace())
    {
        return true;
    }
    if typed == Some('=') && super::mysql::mysql_opens_on_equals(&context.clause) {
        return true;
    }
    if typed == Some(',') && super::mysql::mysql_opens_on_comma(&context.clause) {
        return true;
    }
    if typed.is_some_and(char::is_whitespace) && super::mysql::mysql_opens_on_space(&context.clause)
    {
        return true;
    }
    if typed == Some('(') && super::mysql::mysql_opens_on_open_paren(&context.clause) {
        return true;
    }
    if typed.is_some_and(char::is_whitespace)
        && matches!(context.clause.as_str(), "where" | "on" | "having" | "set")
    {
        return true;
    }
    if typed.is_some_and(char::is_whitespace)
        && clause_expects_keyword_after_identifier(&context.clause)
    {
        return true;
    }
    if typed == Some('.') {
        return true;
    }
    if should_auto_trigger_completion_for(before_cursor, dialect) {
        return true;
    }
    if !inserted {
        return false;
    }
    let after_separator = COMMA_END_RE.is_match(before_cursor);
    if context.insert_column_list
        && (typed == Some('(')
            || typed == Some(',')
            || (typed.is_some_and(char::is_whitespace)
                && (after_separator || OPEN_PAREN_END_RE.is_match(before_cursor))))
    {
        return true;
    }
    if after_separator
        && [
            "select",
            "from",
            "join",
            "update",
            "into",
            "where",
            "on",
            "set",
            "order by",
            "group by",
            "having",
        ]
        .contains(&context.clause.as_str())
    {
        return true;
    }
    let Some(typed) = typed else {
        return false;
    };
    if !(typed.is_ascii_alphanumeric()
        || matches!(typed, '_' | '$' | '@' | '#')
        || typed as u32 >= 0x80)
    {
        return false;
    }
    !context.needle.is_empty()
}

pub fn apply_completion(
    text: &str,
    start: usize,
    end: usize,
    completion: &str,
    insert_text: Option<&str>,
) -> (String, usize) {
    let safe_start = floor_char_boundary(text, start.min(text.len()));
    let safe_end = floor_char_boundary(text, end.max(safe_start).min(text.len()));
    let typed = &text[safe_start..safe_end];
    let value = match insert_text {
        Some(insert_text) => insert_text.to_string(),
        None => match_completion_case(completion, typed),
    };
    let next = format!("{}{}{}", &text[..safe_start], value, &text[safe_end..]);
    let cursor = safe_start + value.len();
    (next, cursor)
}
