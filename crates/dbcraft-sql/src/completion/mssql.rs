//! SQL Server (T-SQL) completion states and candidate lists derived from
//! `prd/MSSQL_SYNTAX.md`.
//!
//! The detector below inspects the tokens before the cursor (comments and
//! string literals are already blanked by the scanner) and returns a clause id
//! that `core`/`engine` map to keywords, objects or columns. Every list carries
//! a short Chinese detail so the completion popup explains the option.

use super::core::completion_kind_priority;
use super::{CompletionCandidate, CompletionKind};

mod states;

pub(crate) use states::{
    active_trigger_target, index_target_table, mssql_clause, mssql_merge_update_complete,
    mssql_system_time_complete, opens_on_comma,
    opens_on_equals, opens_on_open_paren, bulk_target_table, insert_target_table,
    opens_on_space, referenced_table, statistics_target_table, table_definition_columns,
    trigger_target_table, update_statistics_target_table,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Word(String),
    Open,
    Close,
    Comma,
    Eq,
    Dot,
    Other(char),
}

fn tokenize(text: &str) -> Vec<Tok> {
    let mut tokens = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let (_, character) = chars[index];
        if matches!(character, '[' | '"' | '`') {
            // Quoted identifiers stay one token; keep the quotes in the token
            // so a quoted `[ON]` is never mistaken for the ON keyword.
            let close = if character == '[' { ']' } else { character };
            let start_byte = chars[index].0;
            let mut cursor = index + 1;
            while cursor < chars.len() {
                if chars[cursor].1 == close {
                    if cursor + 1 < chars.len() && chars[cursor + 1].1 == close {
                        cursor += 2;
                        continue;
                    }
                    cursor += 1;
                    break;
                }
                cursor += 1;
            }
            let end_byte = if cursor < chars.len() {
                chars[cursor].0
            } else {
                text.len()
            };
            tokens.push(Tok::Word(text[start_byte..end_byte].to_ascii_uppercase()));
            index = cursor;
            continue;
        }
        if character.is_alphanumeric() || matches!(character, '_' | '@' | '#' | '$') {
            let mut end = index + 1;
            while end < chars.len() {
                let next = chars[end].1;
                if next.is_alphanumeric() || matches!(next, '_' | '@' | '#' | '$') {
                    end += 1;
                } else {
                    break;
                }
            }
            let start_byte = chars[index].0;
            let end_byte = if end < chars.len() {
                chars[end].0
            } else {
                text.len()
            };
            tokens.push(Tok::Word(text[start_byte..end_byte].to_ascii_uppercase()));
            index = end;
            continue;
        }
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        match character {
            '(' => tokens.push(Tok::Open),
            ')' => tokens.push(Tok::Close),
            ',' => tokens.push(Tok::Comma),
            '=' => tokens.push(Tok::Eq),
            '.' => tokens.push(Tok::Dot),
            _ => tokens.push(Tok::Other(character)),
        }
        index += 1;
    }
    tokens
}

fn is_word(token: &Tok, expected: &str) -> bool {
    matches!(token, Tok::Word(word) if word == expected)
}

fn word(token: &Tok) -> Option<&str> {
    match token {
        Tok::Word(word) => Some(word.as_str()),
        _ => None,
    }
}

fn unmatched_opens(tokens: &[Tok]) -> Vec<usize> {
    let mut stack = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::Open => stack.push(index),
            Tok::Close => {
                stack.pop();
            }
            _ => {}
        }
    }
    stack
}

/// Split tokens inside a paren group into top-level comma separated items.
/// Nested parenthesised groups are omitted from the returned items.
fn split_top_items(tokens: &[Tok]) -> Vec<Vec<Tok>> {
    let mut items = vec![Vec::new()];
    let mut depth = 0i32;
    for token in tokens {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Comma if depth == 0 => items.push(Vec::new()),
            other if depth == 0 => items
                .last_mut()
                .expect("at least one item")
                .push(other.clone()),
            _ => {}
        }
    }
    items
}

fn current_item(items: &[Vec<Tok>]) -> &[Tok] {
    items.last().map(Vec::as_slice).unwrap_or(&[])
}

fn top_words(items: &[Vec<Tok>]) -> Vec<&str> {
    current_item(items)
        .iter()
        .filter_map(|token| word(token))
        .collect()
}

fn item_ended_with_close(tokens: &[Tok]) -> bool {
    matches!(tokens.last(), Some(Tok::Close))
}

fn first_word(tokens: &[Tok]) -> Option<&str> {
    tokens.iter().find_map(|token| word(token))
}

fn last_word(tokens: &[Tok]) -> Option<&str> {
    tokens.iter().rev().find_map(|token| word(token))
}

fn last_token_is_word(tokens: &[Tok], expected: &str) -> bool {
    tokens.last().is_some_and(|token| is_word(token, expected))
}

fn word_before(tokens: &[Tok], index: usize) -> Option<&str> {
    tokens[..index].iter().rev().find_map(|token| word(token))
}

fn prev_word_before(tokens: &[Tok], index: usize) -> Option<&str> {
    let mut found = 0usize;
    for token in tokens[..index].iter().rev() {
        if let Some(word) = word(token) {
            found += 1;
            if found == 2 {
                return Some(word);
            }
        }
    }
    None
}

fn find_word(tokens: &[Tok], expected: &str) -> Option<usize> {
    tokens.iter().position(|token| is_word(token, expected))
}

/// Consume a possibly schema-qualified identifier starting at `start`.
/// Returns the index just past the identifier, or `None` if no identifier
/// starts there.
fn skip_identifier(tokens: &[Tok], mut start: usize) -> Option<usize> {
    match tokens.get(start) {
        Some(Tok::Word(_)) => start += 1,
        _ => return None,
    }
    loop {
        match (tokens.get(start), tokens.get(start + 1)) {
            (Some(Tok::Dot), Some(Tok::Word(_))) => start += 2,
            (Some(Tok::Dot), None) => {
                start += 1;
                break;
            }
            _ => break,
        }
    }
    Some(start)
}

fn data_type_entries() -> Vec<CompletionCandidate> {
    candidate_list(DATA_TYPES, CompletionKind::Type)
}

fn keyword_entries(list: &[&'static str]) -> Vec<CompletionCandidate> {
    list.iter()
        .enumerate()
        .map(|(index, label)| {
            let mut item = CompletionCandidate::new(*label, CompletionKind::Keyword);
            item.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            item.boost = 500 - (index as i32) * 3;
            item
        })
        .collect()
}

fn candidate_list(
    list: &[(&'static str, &'static str)],
    kind: CompletionKind,
) -> Vec<CompletionCandidate> {
    list.iter()
        .enumerate()
        .map(|(index, (label, detail))| {
            let mut item = CompletionCandidate::new(*label, kind);
            item.priority = Some(completion_kind_priority(kind));
            item.detail = Some((*detail).to_string());
            item.boost = 500 - (index as i32) * 3;
            item
        })
        .collect()
}

fn option_list(list: &[(&'static str, &'static str)]) -> Vec<CompletionCandidate> {
    candidate_list(list, CompletionKind::Keyword)
}

// ---------------------------------------------------------------------------
// Candidate tables (see prd/MSSQL_SYNTAX.md for the syntax behind each item)
// ---------------------------------------------------------------------------

const DATA_TYPES: &[(&str, &str)] = &[
    ("INT", "4 字节整数"),
    ("BIGINT", "8 字节整数"),
    ("SMALLINT", "2 字节整数"),
    ("TINYINT", "0–255 整数"),
    ("DECIMAL", "定点数 DECIMAL(p,s)"),
    ("NUMERIC", "等价 DECIMAL(p,s)"),
    ("MONEY", "货币，8 字节"),
    ("SMALLMONEY", "货币，4 字节"),
    ("BIT", "位，0/1/NULL"),
    ("FLOAT", "浮点数"),
    ("REAL", "4 字节浮点数"),
    ("DATE", "日期"),
    ("TIME", "时间"),
    ("DATETIME", "日期时间"),
    ("DATETIME2", "高精度日期时间"),
    ("SMALLDATETIME", "分钟精度日期时间"),
    ("DATETIMEOFFSET", "带时区偏移的日期时间"),
    ("CHAR", "定长字符 CHAR(n)"),
    ("VARCHAR", "变长字符 VARCHAR(n|MAX)"),
    ("TEXT", "长文本（Legacy）"),
    ("NCHAR", "定长 Unicode 字符"),
    ("NVARCHAR", "变长 Unicode 字符 NVARCHAR(n|MAX)"),
    ("NTEXT", "长 Unicode 文本（Legacy）"),
    ("BINARY", "定长二进制"),
    ("VARBINARY", "变长二进制 VARBINARY(n|MAX)"),
    ("IMAGE", "大二进制（Legacy）"),
    ("UNIQUEIDENTIFIER", "GUID"),
    ("XML", "XML 数据"),
    ("HIERARCHYID", "层次结构 ID"),
    ("SQL_VARIANT", "可存多种 SQL 类型的变体"),
    ("ROWVERSION", "行版本（等价 TIMESTAMP）"),
    ("TIMESTAMP", "行版本（非时间类型）"),
    ("GEOGRAPHY", "地理坐标数据"),
    ("GEOMETRY", "平面几何数据"),
];

pub(crate) const TABLE_HINTS: &[(&str, &str)] = &[
    ("NOLOCK", "不申请共享锁，允许脏读（等价 READUNCOMMITTED）"),
    ("READUNCOMMITTED", "允许脏读"),
    ("READCOMMITTED", "使用提交读隔离级别"),
    ("READCOMMITTEDLOCK", "提交读并持有共享锁，不读行版本"),
    ("REPEATABLEREAD", "使用可重复读隔离级别"),
    ("SERIALIZABLE", "使用可串行化隔离级别"),
    ("SNAPSHOT", "使用行版本快照读（需库开启快照隔离）"),
    ("HOLDLOCK", "等价 SERIALIZABLE，锁保持到事务结束"),
    ("UPDLOCK", "读取时持更新锁直到事务结束"),
    ("XLOCK", "持有排他锁直到事务结束"),
    ("ROWLOCK", "使用行级锁"),
    ("PAGLOCK", "使用页级锁"),
    ("TABLOCK", "使用表级共享锁"),
    ("TABLOCKX", "使用表级排他锁"),
    ("READPAST", "跳过已锁定的行"),
    ("NOEXPAND", "不展开索引视图，直接使用索引视图索引"),
    (
        "INDEX",
        "指定索引：INDEX (index_name) 或 INDEX = index_name",
    ),
    (
        "FORCESEEK",
        "强制索引查找：FORCESEEK [(index_name (col,...))]",
    ),
    ("FORCESCAN", "强制索引扫描"),
    ("KEEPIDENTITY", "批量导入时保留源 IDENTITY 值"),
    ("KEEPDEFAULTS", "批量导入时保留列默认值"),
    ("IGNORE_CONSTRAINTS", "批量导入时忽略约束检查"),
    ("IGNORE_TRIGGERS", "批量导入时忽略触发器"),
    (
        "SPATIAL_WINDOW_MAX_CELLS",
        "空间索引查询窗口最大单元格数：= integer",
    ),
];

const FILESPEC_OPTIONS: &[(&str, &str)] = &[
    ("NAME", "逻辑文件名：NAME = logical_name"),
    ("FILENAME", "物理文件路径：FILENAME = 'path'"),
    ("SIZE", "初始大小：SIZE = size [ KB | MB | GB | TB ]"),
    ("MAXSIZE", "最大大小：MAXSIZE = max_size | UNLIMITED"),
    ("FILEGROWTH", "自动增长：FILEGROWTH = growth [ KB | MB | GB | TB | % ]"),
];

const COLLATIONS: &[(&str, &str)] = &[
    ("Chinese_PRC_CI_AS", "简体中文，不区分大小写，区分重音"),
    ("Chinese_PRC_CS_AS", "简体中文，区分大小写和重音"),
    ("Chinese_PRC_90_CI_AS", "简体中文（SQL Server 2005 排序规则）"),
    ("SQL_Latin1_General_CP1_CI_AS", "Latin1 通用，不区分大小写，区分重音"),
    ("Latin1_General_CI_AS", "Latin1 通用，不区分大小写，区分重音"),
    ("Latin1_General_100_CI_AS_SC_UTF8", "UTF-8 排序规则（SQL Server 2019+）"),
    ("DATABASE_DEFAULT", "使用数据库默认排序规则"),
];

const STORAGE_TARGETS: &[(&str, &str)] = &[
    ("DEFAULT", "默认文件组"),
    ("PRIMARY", "主文件组"),
];

const TABLE_HINT_SPATIAL_VALUES: &[(&str, &str)] = &[
    ("64", "空间索引网格常用值（整数 1–8192）"),
    ("256", "空间索引网格常用值"),
    ("1024", "空间索引网格常用值"),
];

pub(crate) const QUERY_HINTS: &[(&str, &str)] = &[
    ("RECOMPILE", "每次执行重新编译，不缓存执行计划"),
    (
        "MAXDOP",
        "查询最大并行度：MAXDOP number（0 使用服务器设置，1 禁用并行）",
    ),
    (
        "MAXRECURSION",
        "CTE 最大递归次数：MAXRECURSION number（0–32767，0 不限）",
    ),
    (
        "OPTIMIZE FOR",
        "按指定参数值优化：OPTIMIZE FOR (@var = value)",
    ),
    ("OPTIMIZE FOR UNKNOWN", "按平均分布优化参数"),
    ("USE PLAN", "强制使用指定 XML 执行计划：USE PLAN N'...'"),
    ("USE HINT", "启用优化器提示：USE HINT('hint_name')"),
    (
        "PARAMETERIZATION",
        "参数化行为：PARAMETERIZATION { SIMPLE | FORCED }",
    ),
    ("FORCE ORDER", "按 FROM 子句的连接顺序执行"),
    ("KEEP PLAN", "统计信息更新时减少重编译"),
    ("KEEPFIXED PLAN", "统计信息更新时不重编译"),
    ("EXPAND VIEWS", "展开索引视图，禁用索引视图优化"),
    ("ROBUST PLAN", "生成可容忍最坏行宽的执行计划"),
    ("FAST", "优先快速返回前 n 行：FAST number_rows"),
    (
        "QUERYTRACEON",
        "启用跟踪标志：QUERYTRACEON number（需 sysadmin）",
    ),
    ("LABEL", "查询标签：LABEL = 'label'"),
    ("DISABLE_OPTIMIZER_ROWGOAL", "禁用行目标优化"),
    ("ENABLE_QUERY_OPTIMIZER_HOTFIXES", "启用查询优化器热修复"),
    ("NO_PERFORMANCE_SPOOL", "禁用性能 spool 运算符"),
    (
        "DISABLE_BATCH_MODE_ADAPTIVE_JOINS",
        "禁用批处理模式自适应连接",
    ),
    (
        "IGNORE_NONCLUSTERED_COLUMNSTORE_INDEX",
        "忽略非聚集列存储索引",
    ),
    ("LOOP JOIN", "使用嵌套循环连接"),
    ("MERGE JOIN", "使用合并连接"),
    ("HASH JOIN", "使用哈希连接"),
    ("CONCAT UNION", "使用拼接方式执行集合运算"),
    ("MERGE UNION", "使用合并方式执行集合运算"),
    ("HASH UNION", "使用哈希方式执行集合运算"),
    ("ORDER GROUP", "按顺序执行分组聚合"),
    ("HASH GROUP", "使用哈希执行分组聚合"),
];

const USE_HINTS: &[(&str, &str)] = &[
    (
        "FORCE_LEGACY_CARDINALITY_ESTIMATION",
        "强制使用旧版基数估计",
    ),
    ("ENABLE_HIST_AMENDMENT_FOR_ASC_KEYS", "启用升序键直方图修订"),
    (
        "ASSUME_MIN_SELECTIVITY_FOR_FILTER_ESTIMATES",
        "过滤条件按最小选择性估计",
    ),
    (
        "ASSUME_FULL_SELECTIVITY_FOR_FILTER_ESTIMATES",
        "过滤条件按完全选择性估计",
    ),
    ("FORCE_DEFAULT_CARDINALITY_ESTIMATION", "强制默认基数估计"),
    ("USE_CURRENT_CARDINALITY_ESTIMATION", "使用当前基数估计"),
    ("DISABLE_OPTIMIZED_PLAN_FORCING", "禁用优化计划强制"),
    ("DISABLE_PARAMETER_SNIFFING", "禁用参数嗅探"),
    (
        "DISABLE_BATCH_MODE_ADAPTIVE_JOINS",
        "禁用批处理模式自适应连接",
    ),
    (
        "DISABLE_BATCH_MODE_ON_MEMORY_OPTIMIZED_TABLES",
        "禁用内存优化表的批处理模式",
    ),
    ("DISABLE_DEFERRED_COMPILATION_TV", "禁用表变量延迟编译"),
    ("DISABLE_INTERLEAVED_EXECUTION_TVF", "禁用表值函数交错执行"),
    ("QUERY_OPTIMIZER_HOTFIXES", "启用查询优化器热修复"),
];

const INDEX_OPTIONS: &[(&str, &str)] = &[
    ("ONLINE", "在线创建/重建索引：ONLINE = { ON | OFF }"),
    (
        "DROP_EXISTING",
        "删除并重建同名索引：DROP_EXISTING = { ON | OFF }",
    ),
    ("MAXDOP", "最大并行度：MAXDOP = max_degree_of_parallelism"),
    (
        "DATA_COMPRESSION",
        "数据压缩：DATA_COMPRESSION = NONE | ROW | PAGE | COLUMNSTORE | COLUMNSTORE_ARCHIVE",
    ),
    ("FILLFACTOR", "叶级页填充百分比：FILLFACTOR = 1..100"),
    (
        "PAD_INDEX",
        "中间层索引页按 FILLFACTOR 留空：PAD_INDEX = { ON | OFF }",
    ),
    (
        "SORT_IN_TEMPDB",
        "排序中间结果放 tempdb：SORT_IN_TEMPDB = { ON | OFF }",
    ),
    (
        "IGNORE_DUP_KEY",
        "忽略重复键：IGNORE_DUP_KEY = { ON | OFF }",
    ),
    (
        "STATISTICS_NORECOMPUTE",
        "不自动更新统计信息：STATISTICS_NORECOMPUTE = { ON | OFF }",
    ),
    (
        "STATISTICS_INCREMENTAL",
        "分区表增量统计信息：STATISTICS_INCREMENTAL = { ON | OFF }",
    ),
    ("RESUMABLE", "可暂停/恢复在线操作：RESUMABLE = { ON | OFF }"),
    (
        "MAX_DURATION",
        "可恢复在线操作每次恢复运行分钟数：MAX_DURATION = minutes",
    ),
    (
        "ALLOW_ROW_LOCKS",
        "允许行锁：ALLOW_ROW_LOCKS = { ON | OFF }",
    ),
    (
        "ALLOW_PAGE_LOCKS",
        "允许页锁：ALLOW_PAGE_LOCKS = { ON | OFF }",
    ),
    (
        "XML_COMPRESSION",
        "XML 数据压缩：XML_COMPRESSION = { ON | OFF }",
    ),
    (
        "OPTIMIZE_FOR_SEQUENTIAL_KEY",
        "优化最后插入页争用：OPTIMIZE_FOR_SEQUENTIAL_KEY = { ON | OFF }",
    ),
    (
        "COMPRESSION_DELAY",
        "列存储增量行组等待分钟数：COMPRESSION_DELAY = { 0 | minutes }",
    ),
    (
        "MEMORY_OPTIMIZED",
        "内存优化索引：MEMORY_OPTIMIZED = { ON | OFF }",
    ),
    ("BUCKET_COUNT", "哈希索引桶数：BUCKET_COUNT = n"),
    (
        "WAIT_AT_LOW_PRIORITY",
        "低优先级等待：WAIT_AT_LOW_PRIORITY ( MAX_DURATION = minutes, ABORT_AFTER_WAIT = NONE | SELF | BLOCKERS )",
    ),
    (
        "LOB_COMPACTION",
        "重组时压缩 LOB：LOB_COMPACTION = { ON | OFF }",
    ),
];

const INDEX_OPTION_VALUES_ON_OFF: &[(&str, &str)] = &[("ON", "启用该选项"), ("OFF", "关闭该选项")];

const DATA_COMPRESSION_VALUES: &[(&str, &str)] = &[
    ("NONE", "不压缩"),
    ("ROW", "行压缩"),
    ("PAGE", "页压缩"),
    ("COLUMNSTORE", "列存储压缩（列存储索引）"),
    ("COLUMNSTORE_ARCHIVE", "列存储归档压缩（列存储索引）"),
];

const TABLE_OPTIONS: &[(&str, &str)] = &[
    (
        "DATA_COMPRESSION",
        "表数据压缩：DATA_COMPRESSION = { NONE | ROW | PAGE }",
    ),
    (
        "MEMORY_OPTIMIZED",
        "内存优化表：MEMORY_OPTIMIZED = { ON | OFF }",
    ),
    (
        "DURABILITY",
        "内存优化表持久性：DURABILITY = { SCHEMA_AND_DATA | SCHEMA_ONLY }",
    ),
    (
        "LOCK_ESCALATION",
        "锁升级行为：LOCK_ESCALATION = { AUTO | TABLE | DISABLE }",
    ),
    (
        "SYSTEM_VERSIONING",
        "系统版本管理（时态表）：SYSTEM_VERSIONING = { ON | OFF }",
    ),
    (
        "XML_COMPRESSION",
        "XML 数据压缩：XML_COMPRESSION = { ON | OFF }",
    ),
    (
        "REMOTE_DATA_ARCHIVE",
        "远程数据归档：REMOTE_DATA_ARCHIVE = { ON | OFF }",
    ),
];

const TABLE_DATA_COMPRESSION_VALUES: &[(&str, &str)] =
    &[("NONE", "不压缩"), ("ROW", "行压缩"), ("PAGE", "页压缩")];

const DURABILITY_VALUES: &[(&str, &str)] = &[
    ("SCHEMA_AND_DATA", "表结构与数据都持久化"),
    ("SCHEMA_ONLY", "仅持久化表结构，数据不持久化"),
];

const LOCK_ESCALATION_VALUES: &[(&str, &str)] = &[
    ("AUTO", "由引擎自动选择表或分区升级"),
    ("TABLE", "升级到表级锁"),
    ("DISABLE", "禁用锁升级（使用分区锁）"),
];

const SYSTEM_VERSIONING_OPTIONS: &[(&str, &str)] = &[
    ("HISTORY_TABLE", "历史表：HISTORY_TABLE = schema.table"),
    (
        "DATA_CONSISTENCY_CHECK",
        "数据一致性检查：DATA_CONSISTENCY_CHECK = { ON | OFF }",
    ),
    (
        "HISTORY_RETENTION_PERIOD",
        "历史保留期：HISTORY_RETENTION_PERIOD = INFINITE | n DAY | WEEK | MONTH | YEAR",
    ),
];

const HISTORY_RETENTION_VALUES: &[(&str, &str)] = &[
    ("INFINITE", "永久保留"),
    ("DAY", "按天保留"),
    ("DAYS", "按天保留"),
    ("WEEK", "按周保留"),
    ("WEEKS", "按周保留"),
    ("MONTH", "按月保留"),
    ("MONTHS", "按月保留"),
    ("YEAR", "按年保留"),
    ("YEARS", "按年保留"),
];

const WAIT_AT_LOW_PRIORITY_OPTIONS: &[(&str, &str)] = &[
    (
        "MAX_DURATION",
        "低优先级等待分钟数：MAX_DURATION = minutes [ MINUTES ]",
    ),
    (
        "ABORT_AFTER_WAIT",
        "等待超时后的行为：ABORT_AFTER_WAIT = { NONE | SELF | BLOCKERS }",
    ),
];

const ABORT_AFTER_WAIT_VALUES: &[(&str, &str)] = &[
    ("NONE", "继续正常等待锁"),
    ("SELF", "中止当前操作"),
    ("BLOCKERS", "中止阻塞当前操作的会话"),
];

const BULK_OPTIONS: &[(&str, &str)] = &[
    ("FIELDTERMINATOR", "字段分隔符：FIELDTERMINATOR = '...'"),
    ("ROWTERMINATOR", "行终止符：ROWTERMINATOR = '...'"),
    ("FIRSTROW", "起始行号：FIRSTROW = n"),
    ("LASTROW", "结束行号：LASTROW = n"),
    ("MAXERRORS", "最大可容忍错误数：MAXERRORS = n"),
    (
        "CODEPAGE",
        "文件代码页：CODEPAGE = { 'RAW' | 'ACP' | 'OEM' | n }",
    ),
    ("FIELDQUOTE", "引号字符：FIELDQUOTE = '...'"),
    ("FORMAT", "文件格式：FORMAT = { 'CSV' | 'FIELDTERMINATOR' }"),
    (
        "DATAFILETYPE",
        "文件数据类型：DATAFILETYPE = { char | native | widechar | widenative }",
    ),
    ("ERRORFILE", "错误行文件路径：ERRORFILE = '...'"),
    ("BATCHSIZE", "每批行数：BATCHSIZE = n"),
    ("ROWS_PER_BATCH", "每批读取行数：ROWS_PER_BATCH = n"),
    ("ORDER", "按指定列排序导入：ORDER (column [ASC|DESC], ...)"),
    ("CHECK_CONSTRAINTS", "导入时检查约束"),
    ("FIRE_TRIGGERS", "导入时触发 INSERT 触发器"),
    ("KEEP_NULLS", "保留 NULL（不转为列默认值）"),
    ("KEEPIDENTITY", "保留源 IDENTITY 值"),
    ("KEEPDEFAULTS", "保留列默认值"),
    ("TABLOCK", "导入期间持有表级锁"),
    ("UNEXPECTED_DATA", "允许跳过无法解析的字段"),
];

const DATA_FILE_TYPES: &[(&str, &str)] = &[
    ("char", "字符格式"),
    ("native", "本机数据库格式"),
    ("widechar", "Unicode 字符格式"),
    ("widenative", "Unicode 本机格式"),
];

const CODEPAGE_VALUES: &[(&str, &str)] = &[
    ("RAW", "不转换代码页"),
    ("ACP", "ANSI 代码页"),
    ("OEM", "OEM 代码页"),
];

// ---------------------------------------------------------------------------
// SET / transactions / MERGE / DDL keyword lists
// ---------------------------------------------------------------------------

const SET_ON_OFF_OPTIONS: &[&str] = &[
    "NOCOUNT",
    "XACT_ABORT",
    "ANSI_NULLS",
    "QUOTED_IDENTIFIER",
    "ANSI_PADDING",
    "ANSI_WARNINGS",
    "ARITHABORT",
    "CONCAT_NULL_YIELDS_NULL",
    "NUMERIC_ROUNDABORT",
    "IMPLICIT_TRANSACTIONS",
    "FMTONLY",
    "NOEXEC",
    "PARSEONLY",
    "ANSI_DEFAULTS",
    "FORCEPLAN",
    "SHOWPLAN_ALL",
    "SHOWPLAN_TEXT",
    "SHOWPLAN_XML",
];

const SET_OPTIONS: &[(&str, &str)] = &[
    ("NOCOUNT", "不返回受影响行数消息：SET NOCOUNT { ON | OFF }"),
    ("XACT_ABORT", "运行时错误自动回滚整个事务：{ ON | OFF }"),
    ("ANSI_NULLS", "= NULL 比较语义：{ ON | OFF }"),
    ("QUOTED_IDENTIFIER", "双引号作为标识符：{ ON | OFF }"),
    ("ANSI_PADDING", "ANSI 填充语义：{ ON | OFF }"),
    ("ANSI_WARNINGS", "ANSI 警告：{ ON | OFF }"),
    ("ARITHABORT", "算术错误终止查询：{ ON | OFF }"),
    (
        "CONCAT_NULL_YIELDS_NULL",
        "拼接含 NULL 结果为 NULL：{ ON | OFF }",
    ),
    ("NUMERIC_ROUNDABORT", "数值舍入精度丢失时报错：{ ON | OFF }"),
    ("IMPLICIT_TRANSACTIONS", "隐式开启事务：{ ON | OFF }"),
    ("ANSI_DEFAULTS", "启用一组 ANSI 默认选项：{ ON | OFF }"),
    ("FORCEPLAN", "强制按 FROM 顺序连接：{ ON | OFF }"),
    ("FMTONLY", "只返回元数据（已弃用）：{ ON | OFF }"),
    ("NOEXEC", "编译但不执行后续语句：{ ON | OFF }"),
    ("PARSEONLY", "只解析语句：{ ON | OFF }"),
    ("SHOWPLAN_ALL", "返回估计执行计划文本：{ ON | OFF }"),
    ("SHOWPLAN_TEXT", "返回估计执行计划：{ ON | OFF }"),
    ("SHOWPLAN_XML", "返回 XML 执行计划：{ ON | OFF }"),
    (
        "STATISTICS",
        "输出统计信息：STATISTICS { IO | TIME | XML | PROFILE } { ON | OFF }",
    ),
    (
        "TRANSACTION",
        "事务隔离级别：TRANSACTION ISOLATION LEVEL ...",
    ),
    (
        "IDENTITY_INSERT",
        "允许显式插入 IDENTITY 值：IDENTITY_INSERT table { ON | OFF }",
    ),
    (
        "DATEFORMAT",
        "日期解析顺序：{ mdy | dmy | ymd | ydm | myd | dym }",
    ),
    ("DATEFIRST", "每周第一天 1–7：DATEFIRST n"),
    ("LANGUAGE", "消息/日期语言：LANGUAGE language_name"),
    ("LOCK_TIMEOUT", "锁等待超时毫秒：LOCK_TIMEOUT ms（-1 无限）"),
    ("DEADLOCK_PRIORITY", "死锁优先级：{ LOW | NORMAL | HIGH }"),
    ("ROWCOUNT", "限制返回/影响行数：ROWCOUNT n"),
    ("CONTEXT_INFO", "会话上下文二进制值：CONTEXT_INFO 0x..."),
    ("QUERY_GOVERNOR_COST_LIMIT", "查询成本上限"),
];

const STATISTICS_KINDS: &[(&str, &str)] = &[
    ("IO", "输出 IO 统计"),
    ("TIME", "输出时间统计"),
    ("XML", "以 XML 输出统计"),
    ("PROFILE", "输出各级操作统计"),
];

const DATE_FORMATS: &[(&str, &str)] = &[
    ("mdy", "月/日/年"),
    ("dmy", "日/月/年"),
    ("ymd", "年/月/日"),
    ("ydm", "年/日/月"),
    ("myd", "月/年/日"),
    ("dym", "日/年/月"),
];

const DEADLOCK_PRIORITIES: &[(&str, &str)] = &[
    ("LOW", "低优先级（更易被选为牺牲者）"),
    ("NORMAL", "普通优先级"),
    ("HIGH", "高优先级"),
];

const LANGUAGES: &[(&str, &str)] = &[
    ("us_english", "英语（美国）"),
    ("British", "英语（英国）"),
    ("Deutsch", "德语"),
    ("Français", "法语"),
    ("Español", "西班牙语"),
    ("Italiano", "意大利语"),
    ("日本語", "日语"),
    ("한국어", "韩语"),
    ("简体中文", "简体中文"),
    ("繁體中文", "繁体中文"),
];

const ISOLATION_LEVELS: &[(&str, &str)] = &[
    ("READ UNCOMMITTED", "读未提交（允许脏读）"),
    ("READ COMMITTED", "读已提交（默认）"),
    ("REPEATABLE READ", "可重复读"),
    ("SNAPSHOT", "快照隔离"),
    ("SERIALIZABLE", "可串行化"),
];

const VIEW_OPTIONS: &[(&str, &str)] = &[
    ("ENCRYPTION", "加密视图定义"),
    ("SCHEMABINDING", "将视图绑定到引用的表/视图"),
    ("VIEW_METADATA", "在元数据中返回视图信息"),
];

const VIEW_OPTIONS_TAIL: &[&str] = &["ENCRYPTION", "SCHEMABINDING", "VIEW_METADATA", "AS"];

const PROCEDURE_WITH_OPTIONS: &[(&str, &str)] = &[
    ("RECOMPILE", "不缓存过程执行计划"),
    ("ENCRYPTION", "加密过程定义"),
    (
        "EXECUTE AS",
        "指定执行上下文：EXECUTE AS { CALLER | SELF | OWNER }",
    ),
];

const PROCEDURE_WITH_OPTIONS_TAIL: &[&str] = &["RECOMPILE", "ENCRYPTION", "EXECUTE AS", "AS"];

const FUNCTION_WITH_OPTIONS: &[(&str, &str)] = &[
    ("SCHEMABINDING", "将函数绑定到引用的对象"),
    ("ENCRYPTION", "加密函数定义"),
    ("RETURNS NULL ON NULL INPUT", "参数为 NULL 时直接返回 NULL"),
    ("CALLED ON NULL INPUT", "参数为 NULL 时仍调用函数"),
    (
        "EXECUTE AS",
        "指定执行上下文：EXECUTE AS { CALLER | SELF | OWNER }",
    ),
];

const FUNCTION_WITH_OPTIONS_TAIL: &[&str] = &[
    "SCHEMABINDING",
    "ENCRYPTION",
    "RETURNS NULL ON NULL INPUT",
    "CALLED ON NULL INPUT",
    "EXECUTE AS",
    "AS",
];

const EXECUTE_AS_TARGETS: &[(&str, &str)] = &[
    ("CALLER", "以调用者身份执行"),
    ("SELF", "以对象创建者身份执行"),
    ("OWNER", "以对象所有者身份执行"),
];

const TRIGGER_WITH_OPTIONS: &[(&str, &str)] = &[
    ("ENCRYPTION", "加密触发器定义"),
    (
        "EXECUTE AS",
        "指定执行上下文：EXECUTE AS { CALLER | SELF | OWNER }",
    ),
];

const TRIGGER_TIMINGS: &[(&str, &str)] = &[
    (
        "FOR",
        "指定触发器触发时机：FOR { INSERT | UPDATE | DELETE }",
    ),
    ("AFTER", "在 DML 操作之后触发"),
    ("INSTEAD OF", "替代原 DML 操作触发"),
    ("WITH", "触发器选项：WITH ENCRYPTION | EXECUTE AS ..."),
    ("NOT", "NOT FOR REPLICATION"),
];

const TRIGGER_EVENTS: &[(&str, &str)] = &[
    ("INSERT", "INSERT 事件"),
    ("UPDATE", "UPDATE 事件"),
    ("DELETE", "DELETE 事件"),
];

const DDL_TRIGGER_EVENTS: &[(&str, &str)] = &[
    ("LOGON", "登录事件"),
    ("CREATE_TABLE", "CREATE TABLE 事件"),
    ("ALTER_TABLE", "ALTER TABLE 事件"),
    ("DROP_TABLE", "DROP TABLE 事件"),
    ("CREATE_INDEX", "CREATE INDEX 事件"),
    ("ALTER_INDEX", "ALTER INDEX 事件"),
    ("DROP_INDEX", "DROP INDEX 事件"),
    ("CREATE_VIEW", "CREATE VIEW 事件"),
    ("ALTER_VIEW", "ALTER VIEW 事件"),
    ("DROP_VIEW", "DROP VIEW 事件"),
    ("CREATE_PROCEDURE", "CREATE PROCEDURE 事件"),
    ("ALTER_PROCEDURE", "ALTER PROCEDURE 事件"),
    ("DROP_PROCEDURE", "DROP PROCEDURE 事件"),
    ("CREATE_FUNCTION", "CREATE FUNCTION 事件"),
    ("ALTER_FUNCTION", "ALTER FUNCTION 事件"),
    ("DROP_FUNCTION", "DROP FUNCTION 事件"),
];

const MERGE_THEN_ACTIONS: &[(&str, &str)] = &[
    ("UPDATE", "WHEN MATCHED THEN UPDATE SET ..."),
    ("DELETE", "WHEN MATCHED THEN DELETE"),
    ("INSERT", "WHEN NOT MATCHED THEN INSERT ..."),
];

const COLUMN_OPTIONS: &[(&str, &str)] = &[
    ("NOT", "NOT NULL 约束"),
    ("NULL", "允许 NULL"),
    ("DEFAULT", "默认值：DEFAULT constant_expression"),
    ("PRIMARY", "主键约束：PRIMARY KEY"),
    ("UNIQUE", "唯一约束"),
    ("CHECK", "检查约束：CHECK (expression)"),
    ("REFERENCES", "外键引用：REFERENCES table (column)"),
    ("IDENTITY", "自增列：IDENTITY [(seed, increment)]"),
    ("COLLATE", "排序规则：COLLATE collation_name"),
    ("CONSTRAINT", "命名约束：CONSTRAINT name ..."),
    ("SPARSE", "稀疏列"),
    ("FILESTREAM", "FILESTREAM 存储"),
    ("ROWGUIDCOL", "全局唯一标识列"),
    ("PERSISTED", "持久化计算列"),
    ("GENERATED", "GENERATED ALWAYS AS ROW START | END"),
    ("HIDDEN", "隐藏时态列"),
    ("MASKED", "掩码列：MASKED WITH (FUNCTION = '...')"),
    ("ENCRYPTED", "加密列：ENCRYPTED WITH (...)"),
];

const TABLE_CONSTRAINT_STARTERS: &[(&str, &str)] = &[
    ("CONSTRAINT", "命名约束：CONSTRAINT name ..."),
    (
        "PRIMARY",
        "主键：PRIMARY KEY [CLUSTERED | NONCLUSTERED] (...)",
    ),
    (
        "UNIQUE",
        "唯一约束：UNIQUE [CLUSTERED | NONCLUSTERED] (...)",
    ),
    ("FOREIGN", "外键：FOREIGN KEY (...) REFERENCES ..."),
    ("CHECK", "检查约束：CHECK (expression)"),
    ("DEFAULT", "默认约束：DEFAULT expression FOR column"),
    (
        "INDEX",
        "表内索引：INDEX name [CLUSTERED | NONCLUSTERED] (...)",
    ),
    ("PERIOD", "时态表期间：PERIOD FOR SYSTEM_TIME (start, end)"),
];

const CONSTRAINT_KINDS: &[(&str, &str)] = &[
    ("PRIMARY", "主键约束 PRIMARY KEY"),
    ("FOREIGN", "外键约束 FOREIGN KEY"),
    ("UNIQUE", "唯一约束 UNIQUE"),
    ("CHECK", "检查约束 CHECK"),
    ("DEFAULT", "默认约束 DEFAULT ... FOR column"),
];

const ALTER_TABLE_ACTIONS: &[(&str, &str)] = &[
    ("ADD", "添加列、计算列或表约束"),
    (
        "ALTER",
        "修改列定义：ALTER COLUMN column_name data_type ...",
    ),
    ("DROP", "删除列、约束或期间"),
    ("WITH", "约束检查模式：WITH { CHECK | NOCHECK }"),
    ("CHECK", "检查约束：CHECK CONSTRAINT { ALL | name }"),
    ("NOCHECK", "不检查约束：NOCHECK CONSTRAINT { ALL | name }"),
    ("ENABLE", "启用触发器/变更跟踪等"),
    ("DISABLE", "禁用触发器/变更跟踪等"),
    (
        "SET",
        "修改表选项：SET (LOCK_ESCALATION = ..., SYSTEM_VERSIONING = ..., ...)",
    ),
    (
        "SWITCH",
        "切换分区：SWITCH [PARTITION n] TO target [PARTITION n]",
    ),
    (
        "REBUILD",
        "重建表/分区：REBUILD [PARTITION = ALL] [WITH (...)]",
    ),
    ("CONSTRAINT", "约束相关操作"),
];

const ALTER_TABLE_ADD_KINDS: &[(&str, &str)] = &[
    ("COLUMN", "添加列：ADD [COLUMN] column_definition"),
    ("CONSTRAINT", "添加命名约束：ADD CONSTRAINT name ..."),
    (
        "PRIMARY",
        "添加主键：ADD PRIMARY KEY [CLUSTERED | NONCLUSTERED] (...)",
    ),
    ("FOREIGN", "添加外键：ADD FOREIGN KEY (...) REFERENCES ..."),
    ("UNIQUE", "添加唯一约束"),
    ("CHECK", "添加检查约束"),
    ("DEFAULT", "添加默认约束：ADD DEFAULT expression FOR column"),
    ("PERIOD", "添加时态期间：ADD PERIOD FOR SYSTEM_TIME (...)"),
];

const ALTER_TABLE_DROP_KINDS: &[(&str, &str)] = &[
    ("COLUMN", "删除列：DROP COLUMN [IF EXISTS] column_name"),
    (
        "CONSTRAINT",
        "删除约束：DROP CONSTRAINT [IF EXISTS] constraint_name",
    ),
    ("PERIOD", "删除时态期间：DROP PERIOD FOR SYSTEM_TIME"),
];

const TABLE_SET_OPTIONS: &[(&str, &str)] = &[
    (
        "LOCK_ESCALATION",
        "锁升级行为：LOCK_ESCALATION = { AUTO | TABLE | DISABLE }",
    ),
    (
        "SYSTEM_VERSIONING",
        "系统版本管理：SYSTEM_VERSIONING = { ON | OFF }",
    ),
    (
        "DATA_COMPRESSION",
        "数据压缩：DATA_COMPRESSION = { NONE | ROW | PAGE }",
    ),
];

const ALTER_INDEX_ACTIONS: &[(&str, &str)] = &[
    (
        "REBUILD",
        "重建索引：REBUILD [PARTITION = ...] [WITH (...)]",
    ),
    (
        "REORGANIZE",
        "重组索引：REORGANIZE [PARTITION = ...] [WITH (LOB_COMPACTION = ...)]",
    ),
    ("DISABLE", "禁用索引"),
    ("ENABLE", "启用索引：ENABLE [(column_name)]"),
    ("SET", "设置索引选项：SET (index_option [,...])"),
    ("RESUME", "恢复已暂停的索引操作"),
    ("PAUSE", "暂停在线索引操作"),
    ("ABORT", "中止正在进行的在线索引操作"),
];

const ALTER_TABLE_WITH_MODES: &[(&str, &str)] = &[
    (
        "CHECK",
        "检查约束：WITH CHECK ADD ... / WITH CHECK CHECK CONSTRAINT",
    ),
    ("NOCHECK", "不检查约束：WITH NOCHECK ADD ..."),
];

const ENABLE_DISABLE_TARGETS: &[(&str, &str)] = &[
    ("TRIGGER", "启用/禁用触发器：TRIGGER { ALL | trigger_name }"),
    ("CHANGE_TRACKING", "启用/禁用变更跟踪"),
    ("CHANGE_DATA_CAPTURE", "启用/禁用变更数据捕获"),
    ("CHANGE_TABLE", "启用/禁用变更表"),
];

const CREATE_OBJECT_STARTERS: &[(&str, &str)] = &[
    ("TABLE", "创建表：CREATE TABLE ..."),
    ("VIEW", "创建视图：CREATE [OR ALTER] VIEW ..."),
    (
        "INDEX",
        "创建索引：CREATE [UNIQUE] [CLUSTERED | NONCLUSTERED] INDEX ...",
    ),
    ("UNIQUE", "唯一索引"),
    ("CLUSTERED", "聚集索引 / 聚集列存储索引"),
    ("NONCLUSTERED", "非聚集索引"),
    ("COLUMNSTORE", "列存储索引"),
    ("SPATIAL", "空间索引：CREATE SPATIAL INDEX ..."),
    ("PRIMARY", "主 XML 索引：CREATE PRIMARY XML INDEX ..."),
    ("XML", "XML 索引：CREATE XML INDEX ..."),
    ("PROCEDURE", "创建存储过程：CREATE [OR ALTER] PROCEDURE ..."),
    ("PROC", "CREATE PROCEDURE 的简写"),
    ("FUNCTION", "创建函数：CREATE [OR ALTER] FUNCTION ..."),
    ("TRIGGER", "创建触发器：CREATE [OR ALTER] TRIGGER ..."),
    ("DATABASE", "创建数据库：CREATE DATABASE ..."),
    ("SCHEMA", "创建架构：CREATE SCHEMA ..."),
    ("USER", "创建数据库用户：CREATE USER ..."),
    ("ROLE", "创建数据库角色：CREATE ROLE ..."),
    ("LOGIN", "创建登录名：CREATE LOGIN ..."),
    ("SEQUENCE", "创建序列：CREATE SEQUENCE ..."),
    ("SYNONYM", "创建同义词：CREATE SYNONYM ..."),
    ("TYPE", "创建用户定义类型：CREATE TYPE ..."),
    ("STATISTICS", "创建统计信息：CREATE STATISTICS ..."),
    (
        "PARTITION",
        "创建分区函数/方案：CREATE PARTITION FUNCTION | SCHEME ...",
    ),
    ("AGGREGATE", "创建聚合函数：CREATE AGGREGATE ..."),
    ("RULE", "创建规则：CREATE RULE ..."),
    ("DEFAULT", "创建默认值对象：CREATE DEFAULT ..."),
    ("ASSEMBLY", "创建程序集：CREATE ASSEMBLY ..."),
    ("CREDENTIAL", "创建凭据：CREATE CREDENTIAL ..."),
    ("ENDPOINT", "创建端点：CREATE ENDPOINT ..."),
    ("OR", "CREATE OR ALTER：创建或修改对象"),
    ("EXTERNAL", "外部对象：CREATE EXTERNAL ..."),
];

const CREATE_MODIFIER_TAIL_UNIQUE: &[&str] = &[
    "CLUSTERED",
    "NONCLUSTERED",
    "INDEX",
    "COLUMNSTORE",
    "HASH",
    "XML",
    "SPATIAL",
];
const CREATE_MODIFIER_TAIL_CLUSTERED: &[&str] = &["COLUMNSTORE", "INDEX"];
const CREATE_MODIFIER_TAIL_NONCLUSTERED: &[&str] = &["COLUMNSTORE", "HASH", "INDEX"];
const CREATE_MODIFIER_TAIL_ORDER: &[&str] = &["INDEX"];

const TRANSACTION_KEYWORDS: &[&str] = &["TRANSACTION", "TRAN", "WORK"];
const BEGIN_KEYWORDS: &[&str] = &["TRANSACTION", "TRAN", "DISTRIBUTED", "TRY"];

const MERGE_TARGET_KEYWORDS: &[&str] = &["INTO", "TOP"];
const MERGE_AFTER_TARGET: &[&str] = &["USING", "WITH", "AS"];
const MERGE_SOURCE_TAIL: &[&str] = &["ON", "AS"];
const MERGE_WHEN: &[&str] = &["MATCHED", "NOT"];
const MERGE_THEN: &[&str] = &["THEN"];

const INSERT_AFTER_TARGET: &[(&str, &str)] = &[
    ("VALUES", "插入值列表：VALUES (...), (...)"),
    ("SELECT", "从查询结果插入"),
    ("DEFAULT", "插入所有默认值：DEFAULT VALUES"),
    ("OUTPUT", "返回受影响的行：OUTPUT INSERTED.* ..."),
    ("WITH", "表提示：WITH (table_hint)"),
    ("EXEC", "执行存储过程插入：EXEC procedure ..."),
    ("EXECUTE", "执行存储过程插入：EXECUTE procedure ..."),
];

const UPDATE_AFTER_TARGET: &[(&str, &str)] = &[
    ("SET", "设置要更新的列：SET column = expression"),
    ("WITH", "表提示：WITH (table_hint)"),
];

const DELETE_AFTER_TARGET: &[(&str, &str)] = &[
    ("WHERE", "指定删除条件"),
    ("OUTPUT", "返回被删除的行：OUTPUT DELETED.* ..."),
    ("WITH", "表提示：WITH (table_hint)"),
];

const OUTPUT_COLUMNS: &[(&str, &str)] = &[
    ("INSERTED.*", "插入/更新后的新行所有列"),
    ("DELETED.*", "删除/更新前的旧行所有列"),
    ("$action", "MERGE 当前动作：'INSERT' | 'UPDATE' | 'DELETE'"),
];

const BACKUP_OPTIONS: &[(&str, &str)] = &[
    ("INIT", "覆盖现有备份集（默认）"),
    ("NOINIT", "追加到现有备份集"),
    ("FORMAT", "重新格式化备份介质"),
    ("COPY_ONLY", "仅复制备份，不影响日志链"),
    ("COMPRESSION", "启用备份压缩"),
    ("CHECKSUM", "计算备份校验和"),
    ("STATS", "显示备份进度百分比：STATS [= percentage]"),
    ("NAME", "备份集名称：NAME = 'backup name'"),
    ("DESCRIPTION", "备份描述：DESCRIPTION = '...'"),
    ("DIFFERENTIAL", "差异备份"),
    ("NORECOVERY", "还原后不恢复数据库，保留还原链"),
    ("RECOVERY", "还原后恢复数据库（默认）"),
    ("REPLACE", "覆盖同名现有数据库"),
    ("MOVE", "移动文件：MOVE 'logical' TO 'physical'"),
    ("FILE", "指定备份集文件号：FILE = n"),
    ("STOPAT", "还原到指定时间点：STOPAT = '...'"),
    ("CONTINUE_AFTER_ERROR", "遇到错误后继续备份/还原"),
    ("SKIP", "跳过备份集过期/名称检查"),
];

const GRANT_PRIVILEGES: &[(&str, &str)] = &[
    ("SELECT", "查询权限"),
    ("INSERT", "插入权限"),
    ("UPDATE", "更新权限"),
    ("DELETE", "删除权限"),
    ("EXECUTE", "执行存储过程/函数权限"),
    ("ALTER", "修改对象权限"),
    ("CONTROL", "完全控制权限"),
    ("REFERENCES", "引用外键权限"),
    ("VIEW DEFINITION", "查看定义权限"),
    ("TAKE OWNERSHIP", "取得所有权权限"),
    ("IMPERSONATE", "模拟用户权限"),
    ("CONNECT", "连接数据库权限"),
    ("CREATE TABLE", "创建表权限"),
    ("CREATE VIEW", "创建视图权限"),
    ("CREATE PROCEDURE", "创建存储过程权限"),
    ("CREATE FUNCTION", "创建函数权限"),
    ("BACKUP DATABASE", "备份数据库权限"),
    ("BACKUP LOG", "备份日志权限"),
    ("ALL", "全部权限"),
    ("ALL PRIVILEGES", "全部权限"),
];

const SECURABLE_CLASSES: &[(&str, &str)] = &[
    ("OBJECT", "对象级安全对象：OBJECT::schema.object"),
    ("SCHEMA", "架构级安全对象：SCHEMA::schema"),
    ("DATABASE", "数据库级安全对象：DATABASE::db"),
    ("SERVER", "服务器级安全对象：SERVER::server"),
    ("USER", "用户：USER::user"),
    ("ROLE", "角色：ROLE::role"),
    ("LOGIN", "登录名：LOGIN::login"),
    ("TYPE", "类型：TYPE::schema.type"),
    ("XML SCHEMA COLLECTION", "XML 架构集合"),
];

const FOR_XML_MODES: &[(&str, &str)] = &[
    ("RAW", "FOR XML RAW [('root')]"),
    ("AUTO", "FOR XML AUTO"),
    ("EXPLICIT", "FOR XML EXPLICIT"),
    ("PATH", "FOR XML PATH [('root')]"),
];

const FOR_JSON_MODES: &[(&str, &str)] = &[("AUTO", "FOR JSON AUTO"), ("PATH", "FOR JSON PATH")];

const FOR_XML_OPTIONS: &[(&str, &str)] = &[
    ("ROOT", "指定根元素：ROOT [('root')]"),
    ("ELEMENTS", "列作为 XML 元素而非属性"),
    ("XSINIL", "ELEMENTS 为 NULL 时生成 xsi:nil 元素"),
    ("BINARY", "BASE64 编码二进制"),
    ("BINARY BASE64", "BASE64 编码二进制"),
    ("TYPE", "返回 XML 类型"),
    ("XMLDATA", "返回 XDR 架构（已弃用）"),
];

const FOR_JSON_OPTIONS: &[(&str, &str)] = &[
    ("ROOT", "指定根元素：ROOT [('root')]"),
    ("INCLUDE_NULL_VALUES", "输出 NULL 值字段"),
    ("WITHOUT_ARRAY_WRAPPER", "不输出外层方括号"),
];

const TRUNCATE_AFTER_TARGET: &[(&str, &str)] = &[("WITH", "分区截断：WITH (PARTITIONS (...))")];

const PARTITION_KEYWORDS: &[&str] = &["PARTITIONS"];

const DATABASE_CREATE_OPTIONS: &[(&str, &str)] = &[
    (
        "CONTAINMENT",
        "包含数据库模式：CONTAINMENT = { NONE | PARTIAL }",
    ),
    ("ON", "指定主数据文件：ON PRIMARY (...)"),
    ("LOG", "指定日志文件：LOG ON (...)"),
    ("COLLATE", "数据库排序规则：COLLATE collation_name"),
    (
        "WITH",
        "数据库选项：WITH DB_CHAINING | TRUSTWORTHY | CATALOG_COLLATION",
    ),
];

const DATABASE_CONTAINMENT_VALUES: &[(&str, &str)] =
    &[("NONE", "普通数据库"), ("PARTIAL", "部分包含数据库")];

const DATABASE_WITH_OPTIONS: &[(&str, &str)] = &[
    (
        "DB_CHAINING",
        "跨数据库所有权链：DB_CHAINING = { ON | OFF }",
    ),
    ("TRUSTWORTHY", "信任数据库：TRUSTWORTHY = { ON | OFF }"),
    (
        "CATALOG_COLLATION",
        "元数据目录排序规则：CATALOG_COLLATION = DATABASE_DEFAULT | SQL_Latin1_General_CP1_CI_AS",
    ),
];

const DATABASE_ALTER_OPTIONS: &[(&str, &str)] = &[
    (
        "MODIFY",
        "修改数据库名称/文件：MODIFY NAME = new_name | MODIFY FILE (...)",
    ),
    ("COLLATE", "修改排序规则：COLLATE collation_name"),
    (
        "SET",
        "修改数据库选项：SET { READ_ONLY | READ_WRITE | SINGLE_USER | ... }",
    ),
    ("ADD", "添加文件：ADD FILE (...) / ADD LOG FILE (...)"),
    ("REMOVE", "移除文件：REMOVE FILE logical_file_name"),
    ("FAILOVER", "配置故障转移"),
];

const DATABASE_SET_OPTIONS: &[(&str, &str)] = &[
    ("READ_ONLY", "只读"),
    ("READ_WRITE", "可读写"),
    ("SINGLE_USER", "单用户模式"),
    ("RESTRICTED_USER", "仅 db_owner/dbcreator/sysadmin 可连接"),
    ("MULTI_USER", "多用户模式"),
    (
        "RECOVERY",
        "恢复模式：RECOVERY { FULL | BULK_LOGGED | SIMPLE }",
    ),
    (
        "PAGE_VERIFY",
        "页校验：PAGE_VERIFY { CHECKSUM | TORN_PAGE_DETECTION | NONE }",
    ),
];

const RECOVERY_MODELS: &[(&str, &str)] = &[
    ("FULL", "完整恢复模式"),
    ("BULK_LOGGED", "大容量日志恢复模式"),
    ("SIMPLE", "简单恢复模式"),
];

const PAGE_VERIFY_VALUES: &[(&str, &str)] = &[
    ("CHECKSUM", "校验和"),
    ("TORN_PAGE_DETECTION", "撕裂页检测"),
    ("NONE", "不校验"),
];

const SEQUENCE_OPTIONS: &[(&str, &str)] = &[
    ("AS", "序列数据类型：AS data_type"),
    ("START", "起始值：START WITH constant"),
    ("INCREMENT", "增量：INCREMENT BY constant"),
    ("MINVALUE", "最小值"),
    ("MAXVALUE", "最大值"),
    ("CYCLE", "达到边界后循环"),
    ("NO", "NO CYCLE / NO CACHE"),
    ("CACHE", "缓存数量：CACHE [constant]"),
];

const USER_OPTIONS: &[(&str, &str)] = &[
    ("FOR", "映射登录名：FOR LOGIN login_name"),
    ("WITH", "用户选项：WITH DEFAULT_SCHEMA = schema_name"),
    ("DEFAULT_SCHEMA", "默认架构：DEFAULT_SCHEMA = schema_name"),
];

const SEQUENCE_TYPE_FOLLOWUP: &[&str] = &["WITH", "NO", "CYCLE", "CACHE"];

// ---------------------------------------------------------------------------
// Candidate lookup
// ---------------------------------------------------------------------------

/// DML trigger pseudo tables available in `FROM` / `JOIN` inside a trigger
/// body. Both tables exist for INSERT, UPDATE and DELETE triggers.
pub(crate) fn trigger_pseudo_table_candidates() -> Vec<CompletionCandidate> {
    const PSEUDO_TABLES: &[(&str, &str)] = &[
        ("inserted", "触发器伪表：插入/更新后的新行"),
        ("deleted", "触发器伪表：删除/更新前的旧行"),
    ];
    PSEUDO_TABLES
        .iter()
        .enumerate()
        .map(|(index, (label, detail))| {
            let mut item = CompletionCandidate::new(*label, CompletionKind::Table);
            item.detail = Some((*detail).to_string());
            item.priority = Some(completion_kind_priority(CompletionKind::Table));
            item.boost = 90 - index as i32 * 5;
            item
        })
        .collect()
}

/// Fixed candidates for MSSQL-specific clause ids. `None` means the clause is
/// handled by the generic object/column paths in `core`/`engine`.
pub(crate) fn mssql_candidates(clause: &str) -> Option<Vec<CompletionCandidate>> {
    let mut items = match clause {
        "table-hint" => option_list(TABLE_HINTS),
        "query-hint" => option_list(QUERY_HINTS),
        "mssql-use-hint" => {
            let mut list = option_list(USE_HINTS);
            for item in &mut list {
                item.insert_text = Some(format!("'{}'", item.label));
            }
            list
        }
        "mssql-hint-argument" | "mssql-optimize-for" | NO_SUGGEST => Vec::new(),
        "mssql-table-hint-index"
        | "mssql-table-hint-index-space"
        | "mssql-table-hint-forceseek"
        | "mssql-table-hint-forceseek-columns" => Vec::new(),
        "mssql-table-hint-spatial" => option_list(TABLE_HINT_SPATIAL_VALUES),
        "mssql-order-by-tail" => keyword_entries(&["ASC", "DESC", "OFFSET"]),
        "mssql-order-by-after-direction" => keyword_entries(&["OFFSET"]),
        "mssql-offset-row" => keyword_entries(&["ROW", "ROWS"]),
        "mssql-offset-after-rows" => keyword_entries(&["FETCH"]),
        "mssql-fetch-keywords" => keyword_entries(&["FIRST", "NEXT"]),
        "mssql-fetch-row" => keyword_entries(&["ROW", "ROWS"]),
        "mssql-fetch-only" => keyword_entries(&["ONLY"]),
        "mssql-fetch-after-only" => keyword_entries(&["OPTION"]),
        "mssql-set-union-tail" => keyword_entries(&["ALL", "SELECT"]),
        "mssql-set-select-tail" => keyword_entries(&["SELECT"]),
        "mssql-system-time-modes" => {
            keyword_entries(&["AS OF", "FROM", "BETWEEN", "CONTAINED IN", "ALL"])
        }
        "mssql-system-time-of" => keyword_entries(&["OF"]),
        "mssql-system-time-in" => keyword_entries(&["IN"]),
        "mssql-group-by-tail" => keyword_entries(&["WITH", "HAVING", "ORDER BY", "OPTION"]),
        "mssql-group-by-with" => keyword_entries(&["ROLLUP", "CUBE"]),
        "mssql-grouping-type" => keyword_entries(&["SETS"]),
        "mssql-pivot-for" => keyword_entries(&["FOR"]),
        "mssql-from-after-source" => keyword_entries(&[
            "JOIN",
            "INNER",
            "LEFT",
            "RIGHT",
            "FULL",
            "CROSS",
            "OUTER",
            "WHERE",
            "GROUP BY",
            "ORDER BY",
            "HAVING",
            "OPTION",
            "FOR",
            "UNION",
        ]),
        "mssql-top-ties" => keyword_entries(&["TIES"]),
        "mssql-fk-on" => keyword_entries(&["DELETE", "UPDATE"]),
        "mssql-fk-on-action" => keyword_entries(&["NO ACTION", "CASCADE", "SET NULL", "SET DEFAULT"]),
        "mssql-fk-next" => keyword_entries(&["ON"]),
        "mssql-database-filespec-start" => keyword_entries(&["("]),
        "mssql-partition-to" => keyword_entries(&["TO"]),
        "mssql-partition-switch-tail" => keyword_entries(&["PARTITION", "WITH"]),
        "mssql-rebuild-with" => keyword_entries(&["WITH"]),
        "mssql-function-table-return" => keyword_entries(&["RETURN"]),
        "mssql-dbcc-with" => keyword_entries(&["WITH"]),
        "mssql-masked-function" => keyword_entries(&["FUNCTION"]),
        "mssql-encrypted-option" => option_list(&[
            (
                "COLUMN_ENCRYPTION_KEY",
                "列加密密钥：COLUMN_ENCRYPTION_KEY = key_name",
            ),
            (
                "ENCRYPTION_TYPE",
                "加密类型：ENCRYPTION_TYPE = DETERMINISTIC | RANDOMIZED",
            ),
            (
                "ALGORITHM",
                "加密算法：ALGORITHM = 'AEAD_AES_256_CBC_HMAC_SHA_256'",
            ),
        ]),
        "mssql-encryption-type" => keyword_entries(&["DETERMINISTIC", "RANDOMIZED"]),
        "mssql-identity-options" => keyword_entries(&[
            "(",
            "NOT FOR REPLICATION",
            "PRIMARY",
            "UNIQUE",
            "DEFAULT",
            "CHECK",
            "REFERENCES",
            "CONSTRAINT",
            "NOT",
            "NULL",
        ]),
        "mssql-spatial-grids" => keyword_entries(&[
            "LEVEL_1",
            "LEVEL_2",
            "LEVEL_3",
            "LEVEL_4",
            "AUTO_GRID",
        ]),
        "table-hint-paren" => keyword_entries(&["("]),
        "mssql-option-paren-start" => keyword_entries(&["("]),
        "mssql-filespec-option" => option_list(FILESPEC_OPTIONS),
        "mssql-collation-name" => option_list(COLLATIONS),
        "mssql-storage-target" => option_list(STORAGE_TARGETS),
        "mssql-role-with" => keyword_entries(&["AUTHORIZATION"]),
        "mssql-login-start" => keyword_entries(&["WITH", "FROM"]),
        "mssql-login-from" => keyword_entries(&["WINDOWS"]),
        "mssql-login-after-password" => keyword_entries(&[
            "MUST_CHANGE",
            "CHECK_EXPIRATION",
            "CHECK_POLICY",
            "DEFAULT_DATABASE",
            "DEFAULT_LANGUAGE",
        ]),
        "mssql-partition-range" => keyword_entries(&["LEFT", "RIGHT"]),
        "mssql-partition-for" => keyword_entries(&["FOR"]),
        "mssql-partition-values" => keyword_entries(&["VALUES"]),
        "mssql-partition-scheme-to" => keyword_entries(&["TO"]),
        "mssql-partition-filegroup" => option_list(STORAGE_TARGETS),
        "mssql-update-statistics-target" => keyword_entries(&["WITH", "ALL"]),
        "mssql-drop-statistics-name" => Vec::new(),
        "mssql-waitfor-modes" => keyword_entries(&["DELAY", "TIME"]),
        "mssql-shutdown-with" => keyword_entries(&["WITH"]),
        "mssql-shutdown-nowait" => keyword_entries(&["NOWAIT"]),
        "mssql-reconfigure-with" => keyword_entries(&["WITH"]),
        "mssql-reconfigure-override" => keyword_entries(&["OVERRIDE"]),
        "mssql-kill-with" => keyword_entries(&["WITH"]),
        "mssql-kill-statusonly" => keyword_entries(&["STATUSONLY"]),
        "mssql-commit-option" => option_list(&[(
            "DELAYED_DURABILITY",
            "延迟持久性：DELAYED_DURABILITY = { ON | OFF }",
        )]),
        "mssql-begin-with" => keyword_entries(&["MARK"]),
        "mssql-exec-options" => keyword_entries(&["WITH"]),
        "mssql-exec-option-list" => keyword_entries(&["RECOMPILE", "RESULT SETS"]),
        "mssql-cursor-for" => keyword_entries(&["SELECT"]),
        "mssql-cursor-fetch-mode" => {
            keyword_entries(&["NEXT", "PRIOR", "FIRST", "LAST", "ABSOLUTE", "RELATIVE"])
        }
        "mssql-cursor-name" => Vec::new(),
        "mssql-view-check" => keyword_entries(&["CHECK"]),
        "mssql-view-check-option" => keyword_entries(&["OPTION"]),
        "mssql-grant-class-separator" => keyword_entries(&["::"]),
        "mssql-grant-principal" => keyword_entries(&["PUBLIC", "dbo"]),
        "mssql-trigger-enable-name" => keyword_entries(&["ALL"]),
        "mssql-trigger-drop-name" => Vec::new(),
        "mssql-drop-constraint-name" => Vec::new(),
        "mssql-spatial-option" => option_list(&[
            ("BOUNDING_BOX", "边界框：BOUNDING_BOX = (xmin, ymin, xmax, ymax)"),
            ("GRIDS", "网格密度：GRIDS = { LEVEL_1 | LEVEL_2 | LEVEL_3 | LEVEL_4 | AUTO_GRID }"),
            ("CELLS_PER_OBJECT", "每个对象的单元格数：CELLS_PER_OBJECT = 1..8192"),
            ("PADDING", "填充百分比：PADDING = 0..99"),
        ]),
        "mssql-cdc-option" => option_list(&[(
            "TRACK_COLUMNS_UPDATED",
            "跟踪列更新：TRACK_COLUMNS_UPDATED = { ON | OFF }",
        )]),
        "mssql-cdc-onoff" => option_list(INDEX_OPTION_VALUES_ON_OFF),
        "mssql-set-datefirst" => keyword_entries(&["1", "2", "3", "4", "5", "6", "7"]),
        "mssql-join-inner" => keyword_entries(&["JOIN", "LOOP", "HASH", "MERGE", "REMOTE"]),
        "mssql-join-left" | "mssql-join-right" | "mssql-join-full" => {
            keyword_entries(&["OUTER", "JOIN", "LOOP", "HASH", "MERGE", "REMOTE"])
        }
        "mssql-join-after-outer" => {
            keyword_entries(&["JOIN", "LOOP", "HASH", "MERGE", "REMOTE"])
        }
        "mssql-join-hint-join" => keyword_entries(&["JOIN"]),
        "mssql-join-cross" => keyword_entries(&["JOIN", "APPLY"]),
        "mssql-join-outer-apply" => keyword_entries(&["APPLY"]),
        "mssql-join-on" => keyword_entries(&["ON"]),
        "mssql-after-join-source" => keyword_entries(&[
            "INNER",
            "LEFT",
            "RIGHT",
            "FULL",
            "CROSS",
            "OUTER",
            "WHERE",
            "GROUP BY",
            "ORDER BY",
            "OPTION",
        ]),
        "mssql-partition-as" => keyword_entries(&["AS"]),
        "mssql-partition-range-start" => keyword_entries(&["RANGE"]),
        "mssql-partition-scheme-partition" => keyword_entries(&["PARTITION"]),
        "mssql-rule-as" => keyword_entries(&["AS"]),
        "mssql-assembly-start" => keyword_entries(&["FROM", "WITH"]),
        "mssql-assembly-with" => keyword_entries(&["PERMISSION_SET"]),
        "mssql-type-nullability" => keyword_entries(&["NULL", "NOT"]),
        "mssql-fetch-into" => keyword_entries(&["INTO"]),
        "mssql-update-statistics-after-index" => keyword_entries(&["WITH"]),
        "mssql-grant-as" => keyword_entries(&["AS"]),
        "mssql-grant-with-option" => {
            option_list(&[("GRANT OPTION", "允许被授权者继续授予该权限：WITH GRANT OPTION")])
        }
        "mssql-grant-tail" => keyword_entries(&["WITH", "AS"]),
        "mssql-deny-tail" => keyword_entries(&["CASCADE", "AS"]),
        "mssql-begin-transaction-tail" => keyword_entries(&["WITH"]),
        "mssql-commit-transaction-tail" => keyword_entries(&["WITH"]),
        "mssql-commit-with-paren" => keyword_entries(&["("]),
        "mssql-savepoint-name" => Vec::new(),
        "mssql-backup-tail" | "mssql-restore-tail" => keyword_entries(&["WITH"]),
        "mssql-fetch-from" => keyword_entries(&["FROM"]),
        "mssql-exec-params" => Vec::new(),
        "mssql-grant-object" => Vec::new(),
        "mssql-query-hint-expand" => keyword_entries(&["VIEWS"]),
        "mssql-query-hint-force" => keyword_entries(&["ORDER"]),
        "mssql-query-hint-keep" => keyword_entries(&["PLAN"]),
        "mssql-query-hint-keepfixed" => keyword_entries(&["PLAN"]),
        "mssql-query-hint-robust" => keyword_entries(&["PLAN"]),
        "mssql-query-hint-read" => keyword_entries(&["COMMITTED", "UNCOMMITTED"]),
        "mssql-query-hint-repeatable" => keyword_entries(&["READ"]),
        "mssql-query-hint-optimize" => keyword_entries(&["FOR"]),
        "mssql-query-hint-optimize-for" => keyword_entries(&["UNKNOWN"]),
        "mssql-query-hint-use" => keyword_entries(&["HINT", "PLAN"]),
        "mssql-query-hint-use-hint-paren" => keyword_entries(&["HINT"]),
        "mssql-query-hint-group" => keyword_entries(&["GROUP", "JOIN", "UNION"]),
        "mssql-query-hint-join-union" => keyword_entries(&["JOIN", "UNION"]),
        "mssql-query-hint-loop" => keyword_entries(&["JOIN"]),
        "mssql-query-hint-order" => keyword_entries(&["GROUP"]),
        "mssql-query-hint-concat" => keyword_entries(&["UNION"]),
        "mssql-index-option" => option_list(INDEX_OPTIONS),
        "mssql-alter-index-option" => {
            let mut list = option_list(INDEX_OPTIONS);
            // Put WAIT_AT_LOW_PRIORITY/Lob compaction already in the table.
            for item in &mut list {
                if matches!(
                    item.label.as_str(),
                    "WAIT_AT_LOW_PRIORITY" | "LOB_COMPACTION"
                ) {
                    item.boost = 500;
                }
            }
            list
        }
        "mssql-index-option-set" => option_list(&INDEX_OPTIONS[..INDEX_OPTIONS.len().min(19)])
            .into_iter()
            .filter(|item| item.label != "WAIT_AT_LOW_PRIORITY" && item.label != "LOB_COMPACTION")
            .collect(),
        "mssql-lob-compaction" => option_list(&[(
            "LOB_COMPACTION",
            "重组时压缩 LOB：LOB_COMPACTION = { ON | OFF }",
        )]),
        "mssql-index-option-onoff"
        | "mssql-table-option-onoff"
        | "mssql-lob-compaction-value"
        | "mssql-system-versioning-value"
        | "mssql-drop-index-with-onoff"
        | "mssql-set-on-off-value"
        | "mssql-data-consistency-check-value" => option_list(INDEX_OPTION_VALUES_ON_OFF),
        "mssql-index-option-compression" => option_list(DATA_COMPRESSION_VALUES),
        "mssql-table-data-compression" => option_list(TABLE_DATA_COMPRESSION_VALUES),
        "mssql-table-durability" => option_list(DURABILITY_VALUES),
        "mssql-table-lock-escalation" => option_list(LOCK_ESCALATION_VALUES),
        "mssql-table-option" => option_list(TABLE_OPTIONS),
        "mssql-table-set-option" => option_list(TABLE_SET_OPTIONS),
        "mssql-system-versioning-option" => option_list(SYSTEM_VERSIONING_OPTIONS),
        "mssql-history-retention" => option_list(HISTORY_RETENTION_VALUES),
        "mssql-wait-at-low-priority-option" => option_list(WAIT_AT_LOW_PRIORITY_OPTIONS),
        "mssql-abort-after-wait" => option_list(ABORT_AFTER_WAIT_VALUES),
        "mssql-wait-minutes" => keyword_entries(&["MINUTES"]),
        "mssql-bulk-option" => option_list(BULK_OPTIONS),
        "mssql-bulk-datafiletype" => option_list(DATA_FILE_TYPES),
        "mssql-bulk-codepage" => option_list(CODEPAGE_VALUES),
        "mssql-set-option" => option_list(SET_OPTIONS),
        "mssql-set-on-off" => keyword_entries(SET_ON_OFF_OPTIONS),
        "mssql-set-statistics" => option_list(STATISTICS_KINDS),
        "mssql-set-dateformat" => option_list(DATE_FORMATS),
        "mssql-set-deadlock" => option_list(DEADLOCK_PRIORITIES),
        "mssql-set-language" => option_list(LANGUAGES),
        "mssql-set-isolation" => option_list(ISOLATION_LEVELS),
        "mssql-set-isolation-read" => keyword_entries(&["COMMITTED", "UNCOMMITTED"]),
        "mssql-set-isolation-repeatable" => keyword_entries(&["READ"]),
        "mssql-set-transaction" => keyword_entries(&["ISOLATION"]),
        "mssql-set-transaction-isolation" => keyword_entries(&["LEVEL"]),
        "mssql-view-options" => option_list(VIEW_OPTIONS),
        "mssql-view-options-tail" => keyword_entries(VIEW_OPTIONS_TAIL),
        "mssql-view-after-name" => keyword_entries(&["AS", "WITH"]),
        "mssql-procedure-options" => option_list(PROCEDURE_WITH_OPTIONS),
        "mssql-procedure-options-tail" => keyword_entries(PROCEDURE_WITH_OPTIONS_TAIL),
        "mssql-function-options" => option_list(FUNCTION_WITH_OPTIONS),
        "mssql-function-options-tail" => keyword_entries(FUNCTION_WITH_OPTIONS_TAIL),
        "mssql-execute-as" => option_list(EXECUTE_AS_TARGETS),
        "mssql-trigger-options" => option_list(TRIGGER_WITH_OPTIONS),
        "mssql-trigger-timings" => option_list(TRIGGER_TIMINGS),
        "mssql-trigger-events" => option_list(TRIGGER_EVENTS),
        "mssql-trigger-ddl-events" => option_list(DDL_TRIGGER_EVENTS),
        "mssql-trigger-events-tail" => keyword_entries(&["AS", "NOT"]),
        "mssql-trigger-not" => keyword_entries(&["FOR"]),
        "mssql-trigger-not-for" => keyword_entries(&["REPLICATION"]),
        "mssql-trigger-instead" => keyword_entries(&["OF"]),
        "mssql-merge-when" => keyword_entries(MERGE_WHEN),
        "mssql-merge-when-matched" => keyword_entries(&["AND", "THEN"]),
        "mssql-merge-when-not-matched" => keyword_entries(&["BY", "AND", "THEN"]),
        "mssql-merge-by" => keyword_entries(&["TARGET", "SOURCE"]),
        "mssql-merge-then" => keyword_entries(MERGE_THEN),
        "mssql-merge-then-actions" => option_list(MERGE_THEN_ACTIONS),
        "mssql-merge-update" => keyword_entries(&["SET"]),
        "mssql-merge-insert" => keyword_entries(&["VALUES", "DEFAULT", "OUTPUT"]),
        "mssql-merge-insert-default" => keyword_entries(&["VALUES"]),
        "mssql-data-type" => data_type_entries(),
        "mssql-declare-type" => {
            let mut items = data_type_entries();
            items.extend(keyword_entries(&["TABLE", "CURSOR"]));
            items
        }
        "mssql-declare-var-name" => keyword_entries(&["@b"]),
        "mssql-select-start" => keyword_entries(&["SELECT", "WITH"]),
        "mssql-create-or-alter-objects" => {
            keyword_entries(&["VIEW", "PROCEDURE", "PROC", "FUNCTION", "TRIGGER"])
        }
        "mssql-constraint-after-columns" => keyword_entries(&["WITH", "ON"]),
        "mssql-constraint-after-with" => keyword_entries(&["ON"]),
        "mssql-fk-on-tail" => keyword_entries(&["ON"]),
        "mssql-drop-column-with" => keyword_entries(&["WITH"]),
        "mssql-table-after-on" => keyword_entries(&["TEXTIMAGE_ON", "FILESTREAM_ON"]),
        "mssql-table-after-textimage" => keyword_entries(&["FILESTREAM_ON"]),
        "mssql-index-after-on" => keyword_entries(&["FILESTREAM_ON"]),
        "mssql-alter-index-reorganize-after" => keyword_entries(&["WITH"]),
        "mssql-login-from-windows" => keyword_entries(&["WITH"]),
        "mssql-login-onoff" => keyword_entries(&["ON", "OFF"]),
        "mssql-login-language" => option_list(LANGUAGES),
        "mssql-login-name" => keyword_entries(&["sa", "l1"]),
        "mssql-grant-user-name" => keyword_entries(&["u1"]),
        "mssql-grant-role-name" => keyword_entries(&["r1"]),
        "mssql-grant-server-name" => keyword_entries(&["sa"]),
        "mssql-grant-type-name" => keyword_entries(&["dbo.t"]),
        "mssql-grant-login-name" => keyword_entries(&["l1"]),
        "mssql-drop-user-name" => keyword_entries(&["u1"]),
        "mssql-drop-role-name" => keyword_entries(&["r1"]),
        "mssql-drop-login-name" => keyword_entries(&["l1"]),
        "mssql-drop-type-name" => keyword_entries(&["dbo.t"]),
        "mssql-drop-sequence-name" => keyword_entries(&["dbo.s"]),
        "mssql-drop-synonym-name" => keyword_entries(&["dbo.s"]),
        "mssql-drop-assembly-name" => Vec::new(),
        "mssql-raiserror-with" => keyword_entries(&["LOG", "NOWAIT", "SETERROR"]),
        "mssql-exec-result-sets" => keyword_entries(&["("]),
        "mssql-exec-result-sets-open" => keyword_entries(&["("]),
        "mssql-database-set-with" => keyword_entries(&["ROLLBACK", "NO_WAIT"]),
        "mssql-function-null-on" => keyword_entries(&["NULL"]),
        "mssql-partition-function-name" => keyword_entries(&["pf"]),
        "mssql-partition-scheme-open" => keyword_entries(&["("]),
        "mssql-update-statistics-index" => Vec::new(),
        "mssql-xml-index-base-name" => Vec::new(),
        "mssql-system-variable" => keyword_entries(&[
            "ROWCOUNT",
            "IDENTITY",
            "TRANCOUNT",
            "ERROR",
            "VERSION",
            "SERVERNAME",
            "SPID",
            "LANGUAGE",
            "FETCH_STATUS",
            "NESTLEVEL",
            "OPTIONS",
            "PROCID",
            "DBTS",
            "MAX_CONNECTIONS",
            "PACK_RECEIVED",
            "PACK_SENT",
            "PACKET_ERRORS",
            "TOTAL_READ",
            "TOTAL_WRITE",
            "TEXTSIZE",
            "DATEFIRST",
        ]),
        "mssql-window-spec" => keyword_entries(&["PARTITION BY", "ORDER BY", "ROWS", "RANGE"]),
        "mssql-window-order-tail" => keyword_entries(&["ROWS", "RANGE", "ASC", "DESC"]),
        "mssql-cte-body" => keyword_entries(&["SELECT", "INSERT", "UPDATE", "DELETE", "MERGE"]),
        "mssql-try-end" => keyword_entries(&["BEGIN", "CATCH"]),
        "mssql-group-by-after" => keyword_entries(&["HAVING", "ORDER BY", "OPTION"]),
        "mssql-select-into-from" => keyword_entries(&["FROM"]),
        "mssql-assembly-options" => keyword_entries(&["PERMISSION_SET"]),
        "mssql-table-def-start" => option_list(TABLE_CONSTRAINT_STARTERS),
        "mssql-constraint-kind" => option_list(CONSTRAINT_KINDS),
        "mssql-column-options" => option_list(COLUMN_OPTIONS),
        "mssql-primary-key" | "mssql-foreign-key" => keyword_entries(&["KEY"]),
        "mssql-key-index-kind" => keyword_entries(&["CLUSTERED", "NONCLUSTERED"]),
        "mssql-not-null" => keyword_entries(&["NULL"]),
        "mssql-generated-always" => keyword_entries(&["ALWAYS"]),
        "mssql-generated-as" => keyword_entries(&["AS"]),
        "mssql-generated-row" => keyword_entries(&["ROW"]),
        "mssql-generated-position" => keyword_entries(&["START", "END"]),
        "mssql-masked-with" | "mssql-encrypted-with" => keyword_entries(&["WITH"]),
        "mssql-routine-param-tail" => keyword_entries(&[
            "OUTPUT",
            "OUT",
            "READONLY",
            "VARYING",
            "DEFAULT",
            "WITH",
            "AS",
            "FOR",
        ]),
        "mssql-routine-param-options" => {
            keyword_entries(&["OUTPUT", "OUT", "READONLY", "VARYING", "DEFAULT"])
        }
        "mssql-alter-table-action" => option_list(ALTER_TABLE_ACTIONS),
        "mssql-alter-table-add" => option_list(ALTER_TABLE_ADD_KINDS),
        "mssql-alter-table-drop" => option_list(ALTER_TABLE_DROP_KINDS),
        "mssql-alter-table-with" => option_list(ALTER_TABLE_WITH_MODES),
        "mssql-alter-table-with-check" => keyword_entries(&["ADD", "CHECK", "NOCHECK"]),
        "mssql-alter-table-with-check-constraint" => keyword_entries(&["CONSTRAINT"]),
        "mssql-enable-disable" => option_list(ENABLE_DISABLE_TARGETS),
        "mssql-drop-if-exists" => keyword_entries(&["IF"]),
        "mssql-exists" => keyword_entries(&["EXISTS"]),
        "mssql-for" => keyword_entries(&["FOR"]),
        "mssql-system-time" => keyword_entries(&["SYSTEM_TIME"]),
        "mssql-partition" => keyword_entries(&["PARTITION"]),
        "mssql-partition-all" => keyword_entries(&["ALL"]),
        "mssql-prefix" => keyword_entries(&[
            "PRIMARY", "FOREIGN", "UNIQUE", "CHECK", "DEFAULT", "PERIOD", "INDEX",
        ]),
        "mssql-alter-index-name" => keyword_entries(&["ALL"]),
        "mssql-alter-index-on" | "mssql-drop-index-on" => keyword_entries(&["ON"]),
        "mssql-alter-index-action" => option_list(ALTER_INDEX_ACTIONS),
        "mssql-alter-index-rebuild" => keyword_entries(&["PARTITION", "WITH"]),
        "mssql-alter-index-reorganize" => keyword_entries(&["PARTITION", "WITH"]),
        "mssql-alter-index-set-wait" => keyword_entries(&["("]),
        "mssql-drop-index-with" => keyword_entries(&["WITH"]),
        "mssql-index-with" => keyword_entries(&["WITH"]),
        "mssql-index-on" => keyword_entries(&["ON"]),
        "mssql-index-column-sort" => keyword_entries(&["ASC", "DESC"]),
        "mssql-index-after-columns" => keyword_entries(&["INCLUDE", "WHERE", "WITH", "ON"]),
        "mssql-index-after-include" => keyword_entries(&["WHERE", "WITH", "ON"]),
        "mssql-index-after-with" => keyword_entries(&["ON"]),
        "mssql-index-after-using" => keyword_entries(&["WITH", "ON"]),
        "mssql-index-using-grid" => option_list(&[
            ("GEOMETRY_GRID", "平面几何网格"),
            ("GEOGRAPHY_GRID", "地理网格"),
            ("GEOMETRY_AUTO_GRID", "平面几何自动网格（2012+）"),
            ("GEOGRAPHY_AUTO_GRID", "地理自动网格（2012+）"),
        ]),
        "mssql-xml-index-using" => keyword_entries(&["XML"]),
        "mssql-xml-index-index" => keyword_entries(&["INDEX"]),
        "mssql-xml-index-for" => keyword_entries(&["FOR"]),
        "mssql-xml-index-for-target" => keyword_entries(&["VALUE", "PATH", "PROPERTY"]),
        "mssql-columnstore-columns" => keyword_entries(&["ORDER", "WITH", "ON"]),
        "mssql-insert-after-target" => option_list(INSERT_AFTER_TARGET),
        "mssql-insert-after-columns" => option_list(INSERT_AFTER_TARGET),
        "mssql-insert-after-with" => {
            let mut items = keyword_entries(&["("]);
            items.extend(option_list(INSERT_AFTER_TARGET));
            items
        }
        "mssql-insert-after-output" => option_list(INSERT_AFTER_TARGET),
        "mssql-insert-values-paren" => keyword_entries(&["(", "DEFAULT", "NULL"]),
        "mssql-insert-values-comma" => keyword_entries(&["(", "DEFAULT", "NULL"]),
        "mssql-insert-columns" | "mssql-bulk-columns" => Vec::new(),
        "mssql-update-after-with" => option_list(UPDATE_AFTER_TARGET),
        "mssql-delete-after-with" => option_list(DELETE_AFTER_TARGET),
        "mssql-merge-after-on" | "mssql-merge-after-action" => {
            keyword_entries(&["WHEN", "OUTPUT", "OPTION"])
        }
        "mssql-update-after-target" => option_list(UPDATE_AFTER_TARGET),
        "mssql-delete-after-target" => option_list(DELETE_AFTER_TARGET),
        "mssql-insert-default" => keyword_entries(&["VALUES"]),
        "mssql-output" => option_list(OUTPUT_COLUMNS),
        "mssql-backup-target" | "mssql-restore-target" => keyword_entries(&["DATABASE", "LOG"]),
        "mssql-backup-after-database" => keyword_entries(&["TO"]),
        "mssql-restore-after-database" => keyword_entries(&["FROM"]),
        "mssql-backup-device" | "mssql-restore-device" => keyword_entries(&["DISK", "TAPE"]),
        "mssql-backup-with" | "mssql-restore-with" => option_list(BACKUP_OPTIONS),
        "mssql-grant-privileges" => option_list(GRANT_PRIVILEGES),
        "mssql-grant-on" => option_list(SECURABLE_CLASSES),
        "mssql-grant-to" => keyword_entries(&["TO", "FROM"]),
        "mssql-for-clause" => keyword_entries(&["XML", "JSON"]),
        "mssql-for-xml-modes" => option_list(FOR_XML_MODES),
        "mssql-for-json-modes" => option_list(FOR_JSON_MODES),
        "mssql-for-xml-options" => option_list(FOR_XML_OPTIONS),
        "mssql-for-json-options" => option_list(FOR_JSON_OPTIONS),
        "mssql-truncate-after-target" => option_list(TRUNCATE_AFTER_TARGET),
        "mssql-partition-keyword" => keyword_entries(PARTITION_KEYWORDS),
        "mssql-database-create-options" => option_list(DATABASE_CREATE_OPTIONS),
        "mssql-database-containment" => option_list(DATABASE_CONTAINMENT_VALUES),
        "mssql-database-with" => option_list(DATABASE_WITH_OPTIONS),
        "mssql-database-alter" => option_list(DATABASE_ALTER_OPTIONS),
        "mssql-database-set" => option_list(DATABASE_SET_OPTIONS),
        "mssql-database-recovery" => option_list(RECOVERY_MODELS),
        "mssql-database-page-verify" => option_list(PAGE_VERIFY_VALUES),
        "mssql-sequence-options" => option_list(SEQUENCE_OPTIONS),
        "mssql-sequence-tail" => keyword_entries(SEQUENCE_TYPE_FOLLOWUP),
        "mssql-user-options" => option_list(USER_OPTIONS),
        "mssql-login-options" => keyword_entries(&[
            "PASSWORD",
            "DEFAULT_DATABASE",
            "DEFAULT_LANGUAGE",
            "CHECK_EXPIRATION",
            "CHECK_POLICY",
        ]),
        "mssql-statistics-with" => option_list(&[
            ("FULLSCAN", "全表扫描统计"),
            ("SAMPLE", "抽样统计：SAMPLE n PERCENT | n ROWS"),
            ("NORECOMPUTE", "不自动更新统计信息"),
            ("INCREMENTAL", "分区表增量统计"),
            ("RESAMPLE", "重新采样"),
        ]),
        "mssql-trigger-target-keyword" => keyword_entries(&["DATABASE", "ALL"]),
        "mssql-merge-target-keyword" => keyword_entries(MERGE_TARGET_KEYWORDS),
        "mssql-merge-after-target" => keyword_entries(MERGE_AFTER_TARGET),
        "mssql-merge-source-tail" => keyword_entries(MERGE_SOURCE_TAIL),
        "mssql-create-alter" => keyword_entries(&["ALTER"]),
        "mssql-create-unique-tw" => keyword_entries(CREATE_MODIFIER_TAIL_UNIQUE),
        "mssql-create-clustered-tw" => keyword_entries(CREATE_MODIFIER_TAIL_CLUSTERED),
        "mssql-create-nonclustered-tw" => keyword_entries(CREATE_MODIFIER_TAIL_NONCLUSTERED),
        "mssql-create-order-tw" => keyword_entries(CREATE_MODIFIER_TAIL_ORDER),
        "mssql-transaction-keywords" => keyword_entries(TRANSACTION_KEYWORDS),
        "mssql-begin-keywords" => keyword_entries(BEGIN_KEYWORDS),
        "mssql-statement-start" => {
            let mut items = keyword_entries(&[
                "SELECT",
                "INSERT",
                "UPDATE",
                "DELETE",
                "MERGE",
                "SET",
                "DECLARE",
                "IF",
                "WHILE",
                "BEGIN",
                "RETURN",
                "EXEC",
                "EXECUTE",
                "PRINT",
                "RAISERROR",
                "THROW",
                "WAITFOR",
                "TRUNCATE",
                "WITH",
                "CREATE",
                "ALTER",
                "DROP",
                "GRANT",
                "DENY",
                "REVOKE",
                "COMMIT",
                "ROLLBACK",
                "SAVE",
                "DBCC",
                "BACKUP",
                "RESTORE",
                "OPEN",
                "FETCH",
                "CLOSE",
                "DEALLOCATE",
                "BREAK",
                "CONTINUE",
                "GOTO",
            ]);
            let mut go = CompletionCandidate::new("GO", CompletionKind::Keyword);
            go.detail = Some("批处理分隔符：单独一行提交前面的批处理".to_string());
            go.priority = Some(completion_kind_priority(CompletionKind::Keyword));
            go.boost = 500 - items.len() as i32 * 3;
            items.push(go);
            items
        }
        "mssql-declare-cursor-options" => keyword_entries(&[
            "LOCAL",
            "GLOBAL",
            "FORWARD_ONLY",
            "SCROLL",
            "STATIC",
            "KEYSET",
            "DYNAMIC",
            "FAST_FORWARD",
            "READ_ONLY",
            "SCROLL_LOCKS",
            "OPTIMISTIC",
            "TYPE_WARNING",
            "FOR",
        ]),
        "mssql-declare-table" => keyword_entries(&["TABLE"]),
        "mssql-create-object-keywords" => option_list(CREATE_OBJECT_STARTERS),
        "create-index-after-name" => keyword_entries(&["ON"]),
        "create-view-after-name" => keyword_entries(&["AS"]),
        "mssql-create-primary-tw" => keyword_entries(&["XML"]),
        "mssql-table-after-def" => {
            keyword_entries(&["WITH", "ON", "TEXTIMAGE_ON", "FILESTREAM_ON"])
        }
        "mssql-table-after-with" => keyword_entries(&["ON", "TEXTIMAGE_ON", "FILESTREAM_ON"]),
        "mssql-wait-paren"
        | "mssql-index-columns-start"
        | "mssql-index-include-start"
        | "mssql-index-order-start"
        | "mssql-declare-after-type"
        | "mssql-column-name"
        | "mssql-drop-column-name"
        | "mssql-constraint-columns"
        | "mssql-referenced-columns"
        | "mssql-merge-insert-columns"
        | "mssql-statistics-name"
        | "mssql-statistics-columns-start" => Vec::new(),
        "mssql-drop-index-name" => keyword_entries(&["IF"]),
        "mssql-columnstore-after-order" => keyword_entries(&["WITH", "ON"]),
        "mssql-drop-index-with-option" => {
            option_list(&[("ONLINE", "在线删除索引：ONLINE = { ON | OFF }")])
        }
        "mssql-truncate-with" => keyword_entries(&["PARTITIONS"]),
        "mssql-database-with-value" => option_list(INDEX_OPTION_VALUES_ON_OFF),
        "mssql-catalog-collation" => option_list(&[
            ("DATABASE_DEFAULT", "使用数据库默认排序规则"),
            (
                "SQL_Latin1_General_CP1_CI_AS",
                "SQL_Latin1_General_CP1_CI_AS",
            ),
        ]),
        "mssql-database-primary" => keyword_entries(&["PRIMARY"]),
        "mssql-database-log" => keyword_entries(&["ON"]),
        "mssql-database-modify" => keyword_entries(&["NAME", "FILE"]),
        "mssql-database-add" => keyword_entries(&["FILE", "LOG"]),
        "mssql-database-remove" => keyword_entries(&["FILE"]),
        "mssql-schema-after-name" => keyword_entries(&[
            "AUTHORIZATION",
            "TABLE",
            "VIEW",
            "PROCEDURE",
            "FUNCTION",
            "GRANT",
            "DENY",
            "REVOKE",
        ]),
        "mssql-user-for" => keyword_entries(&["LOGIN"]),
        "mssql-user-with" => keyword_entries(&["DEFAULT_SCHEMA"]),
        "mssql-sequence-no" => keyword_entries(&["CYCLE", "CACHE"]),
        "mssql-sequence-start" => keyword_entries(&["WITH"]),
        "mssql-sequence-increment" => keyword_entries(&["BY"]),
        "mssql-statistics-on" => keyword_entries(&["ON"]),
        "mssql-statistics-after-columns" => keyword_entries(&["WHERE", "WITH"]),
        "mssql-type-after-name" => keyword_entries(&["FROM", "AS"]),
        "mssql-type-as" => keyword_entries(&["TABLE"]),
        "mssql-synonym-for" => keyword_entries(&["FOR"]),
        "mssql-grant-after-privilege" => keyword_entries(&["ON", "TO"]),
        "mssql-revoke-after-privilege" => keyword_entries(&["ON", "FROM", "TO"]),
        "mssql-grant-table" => keyword_entries(&["TO", "FROM"]),
        "mssql-insert-bulk-tail" => keyword_entries(&["WITH"]),
        "mssql-bulk-after-table" => keyword_entries(&["FROM", "WITH"]),
        "mssql-alter-table-check-constraint" => keyword_entries(&["CONSTRAINT"]),
        "mssql-update-statistics-with" => option_list(&[
            ("FULLSCAN", "全表扫描统计"),
            ("SAMPLE", "抽样统计：SAMPLE n PERCENT | n ROWS"),
            ("RESAMPLE", "重新采样"),
            ("NORECOMPUTE", "不自动更新统计信息"),
        ]),
        "mssql-check-constraint-target" => keyword_entries(&["ALL"]),
        "mssql-all" => keyword_entries(&["ALL"]),
        "mssql-column-keyword" => keyword_entries(&["COLUMN"]),
        "mssql-trigger-after-name" => keyword_entries(&["ON"]),
        "mssql-trigger-target" => keyword_entries(&["DATABASE", "ALL"]),
        "mssql-all-server" => keyword_entries(&["SERVER"]),
        "mssql-trigger-ddl-timings" => keyword_entries(&["FOR", "AFTER"]),
        "mssql-execute-as-keyword" => keyword_entries(&["AS"]),
        "mssql-as" => keyword_entries(&["AS"]),
        "mssql-for-replication" => keyword_entries(&["REPLICATION"]),
        "mssql-function-after-name" => keyword_entries(&["RETURNS"]),
        "mssql-function-returns" => {
            let mut items = keyword_entries(&["TABLE"]);
            items.extend(data_type_entries());
            items
        }
        "mssql-function-table-tail" => keyword_entries(&["WITH", "AS"]),
        "mssql-function-as-start" => keyword_entries(&["RETURN", "BEGIN"]),
        "mssql-function-after-returns" => keyword_entries(&["WITH", "AS"]),
        "mssql-routine-after-name" => keyword_entries(&["AS", "WITH"]),
        "mssql-merge-target" => keyword_entries(MERGE_TARGET_KEYWORDS),
        "mssql-merge-when-not" => keyword_entries(&["MATCHED"]),
        "mssql-merge-then-keyword" => keyword_entries(&["THEN"]),
        "mssql-merge-then-matched" => keyword_entries(&["UPDATE", "DELETE"]),
        "mssql-merge-then-insert" => keyword_entries(&["INSERT"]),
        "mssql-merge-then-source" => keyword_entries(&["UPDATE", "DELETE"]),
        "mssql-trigger-body-start" => keyword_entries(&[
            "SELECT",
            "INSERT",
            "UPDATE",
            "DELETE",
            "MERGE",
            "SET",
            "DECLARE",
            "IF",
            "WHILE",
            "BEGIN",
            "RETURN",
            "EXEC",
            "EXECUTE",
            "PRINT",
            "RAISERROR",
            "THROW",
            "WAITFOR",
            "TRUNCATE",
            "WITH",
            "CREATE",
            "ALTER",
            "DROP",
            "GRANT",
            "DENY",
            "REVOKE",
            "COMMIT",
            "ROLLBACK",
            "SAVE",
            "DBCC",
            "BACKUP",
            "RESTORE",
        ]),
        "mssql-merge-source" => return None,
        "mssql-table-name" => return None,
        "mssql-create-index-columns" => return None,
        "mssql-create-index-include-columns" => return None,
        "mssql-schema-name" => return None,
        _ => return None,
    };
    if clause == "table-hint" || clause == "query-hint" {
        // keep ordering already set by candidate_list
    }
    let _ = &mut items;
    Some(items)
}

// ---------------------------------------------------------------------------
// Clause detection
// ---------------------------------------------------------------------------

pub(crate) const NO_SUGGEST: &str = "mssql-no-suggest";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    QueryHint,
    TableHint,
    UseHint,
    OptimizeFor,
    HintIndex,
    HintForceSeek,
    HintForceSeekColumns,
    WaitAtLowPriority,
    PartitionList,
    TruncateWith,
    IndexOption,
    IndexOptionSet,
    LobCompaction,
    DropIndexWith,
    TableOption,
    TableSetOption,
    StatisticsWith,
    SystemVersioning,
    BulkOption,
    DbccWith,
    IndexColumns,
    IncludeColumns,
    IndexOrderColumns,
    TableDef,
    RoutineParams,
    SelectStart,
    AssemblyWith,
    PartitionFunctionValues,
    UnpivotParen,
    UnpivotValues,
    WindowSpec,
    DatabaseFileSpec,
    ConstraintColumns,
    ReferencedColumns,
    CdcOption,
    CommitOption,
    BackupWith,
    RestoreWith,
    PartitionFunctionArgs,
    PartitionFilegroups,
    PivotParen,
    PivotArg,
    PivotValues,
    SpatialOption,
    MaskedWith,
    EncryptedWith,
    IndexEnableColumns,
    UpdateStatisticsList,
    ComputedExpression,
    RowsetColumns,
    MergeInsertColumns,
    BulkOrderColumns,
    NoSuggest,
}

fn is_object_word(word: &str) -> bool {
    matches!(
        word,
        "TABLE"
            | "VIEW"
            | "INDEX"
            | "PROCEDURE"
            | "PROC"
            | "FUNCTION"
            | "TRIGGER"
            | "DATABASE"
            | "SCHEMA"
            | "USER"
            | "ROLE"
            | "LOGIN"
            | "SEQUENCE"
            | "SYNONYM"
            | "TYPE"
            | "STATISTICS"
            | "PARTITION"
            | "AGGREGATE"
            | "RULE"
            | "DEFAULT"
            | "ASSEMBLY"
            | "CREDENTIAL"
            | "ENDPOINT"
    )
}

fn is_create_modifier(word: &str) -> bool {
    matches!(
        word,
        "OR" | "ALTER"
            | "UNIQUE"
            | "CLUSTERED"
            | "NONCLUSTERED"
            | "COLUMNSTORE"
            | "PRIMARY"
            | "XML"
            | "SPATIAL"
            | "HASH"
            | "FULLTEXT"
            | "EXTERNAL"
            | "TEMPORARY"
    )
}

/// Position of the object keyword after `CREATE` (or `ALTER` for ALTER
/// statements when `allow_alter` is true is not needed; callers pass tokens
/// starting at the verb).
fn create_object_position(tokens: &[Tok]) -> Option<usize> {
    let mut index = 1usize;
    while index < tokens.len() {
        let Some(word) = word(&tokens[index]) else {
            return None;
        };
        if is_create_modifier(word) {
            index += 1;
            continue;
        }
        if is_object_word(word) {
            return Some(index);
        }
        return None;
    }
    None
}

fn alter_object_position(tokens: &[Tok]) -> Option<usize> {
    match tokens.get(1) {
        Some(token) if word(token).is_some_and(is_object_word) => Some(1),
        _ => None,
    }
}

fn object_word_at(tokens: &[Tok], position: usize) -> Option<&str> {
    word(tokens.get(position)?)
}

fn create_object_word(tokens: &[Tok]) -> Option<(&str, usize)> {
    let position = create_object_position(tokens)?;
    Some((object_word_at(tokens, position)?, position))
}

fn skip_closed_group(tokens: &[Tok], open: usize) -> Option<usize> {
    if !matches!(tokens.get(open), Some(Tok::Open)) {
        return None;
    }
    let mut depth = 0i32;
    for (offset, token) in tokens[open..].iter().enumerate() {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_columnstore_index(tokens: &[Tok], object_pos: usize) -> bool {
    tokens[..object_pos]
        .iter()
        .any(|token| is_word(token, "COLUMNSTORE"))
        && !tokens[..object_pos]
            .iter()
            .any(|token| is_word(token, "NONCLUSTERED"))
}

fn is_xml_index(tokens: &[Tok], object_pos: usize) -> bool {
    tokens[..object_pos]
        .iter()
        .any(|token| is_word(token, "XML"))
}

fn is_spatial_index(tokens: &[Tok], object_pos: usize) -> bool {
    tokens[..object_pos]
        .iter()
        .any(|token| is_word(token, "SPATIAL"))
}

fn is_index_statement(tokens: &[Tok]) -> bool {
    match first_word(tokens) {
        Some("CREATE") => matches!(create_object_word(tokens), Some(("INDEX", _))),
        Some("ALTER") => {
            matches!(alter_object_position(tokens), Some(position) if word(&tokens[position]) == Some("INDEX"))
        }
        Some("DROP") => matches!(tokens.get(1), Some(token) if is_word(token, "INDEX")),
        _ => false,
    }
}

fn is_table_statement(tokens: &[Tok]) -> bool {
    match first_word(tokens) {
        Some("CREATE") | Some("ALTER") => {
            let position = if first_word(tokens) == Some("ALTER") {
                alter_object_position(tokens)
            } else {
                create_object_position(tokens)
            };
            position.is_some_and(|position| word(&tokens[position]) == Some("TABLE"))
        }
        _ => false,
    }
}

fn is_database_statement(tokens: &[Tok]) -> bool {
    match first_word(tokens) {
        Some("CREATE") => matches!(create_object_word(tokens), Some(("DATABASE", _))),
        Some("ALTER") => matches!(
            alter_object_position(tokens),
            Some(position) if word(&tokens[position]) == Some("DATABASE")
        ),
        _ => false,
    }
}

fn is_update_statistics_statement(tokens: &[Tok]) -> bool {
    first_word(tokens) == Some("UPDATE")
        && tokens.get(1).is_some_and(|token| is_word(token, "STATISTICS"))
}

fn with_after_rowset_function(before: &[Tok]) -> bool {
    let mut end = before.len();
    if end > 0 && is_word(&before[end - 1], "WITH") {
        end -= 1;
    }
    if end == 0 || !matches!(before.get(end - 1), Some(Tok::Close)) {
        return false;
    }
    let mut depth = 0i32;
    let mut index = end;
    while index > 0 {
        index -= 1;
        match before[index] {
            Tok::Close => depth += 1,
            Tok::Open => {
                depth -= 1;
                if depth == 0 {
                    return index > 0
                        && matches!(
                            word(&before[index - 1]),
                            Some("OPENJSON" | "OPENROWSET" | "OPENXML")
                        );
                }
            }
            _ => {}
        }
    }
    false
}

fn with_owner(tokens: &[Tok], open: usize) -> Owner {
    let before = &tokens[..open];
    let first = first_word(before).unwrap_or("");
    if is_update_statistics_statement(before) {
        return Owner::StatisticsWith;
    }
    if with_after_rowset_function(before) {
        return Owner::RowsetColumns;
    }
    match first {
        "DBCC" => Owner::DbccWith,
        "BULK" => Owner::BulkOption,
        "TRUNCATE" => Owner::TruncateWith,
        "BACKUP" => Owner::BackupWith,
        "RESTORE" => Owner::RestoreWith,
        "COMMIT" => Owner::CommitOption,
        "CREATE" => match create_object_word(before) {
            Some(("INDEX", _)) if before.iter().any(|token| is_word(token, "SPATIAL")) => {
                Owner::SpatialOption
            }
            Some(("INDEX", _)) => Owner::IndexOption,
            Some(("TABLE", _)) => Owner::TableOption,
            Some(("STATISTICS", _)) => Owner::StatisticsWith,
            Some(("ASSEMBLY", _)) => Owner::AssemblyWith,
            _ => Owner::TableHint,
        },
        "ALTER" => {
            if is_index_statement(before) {
                let last_words: Vec<&str> = before
                    .iter()
                    .rev()
                    .filter_map(|token| word(token))
                    .take(4)
                    .collect();
                if before.iter().any(|token| is_word(token, "REORGANIZE")) {
                    Owner::LobCompaction
                } else if last_words.iter().any(|word| *word == "SET")
                    && !before.iter().any(|token| is_word(token, "REBUILD"))
                {
                    Owner::IndexOptionSet
                } else if before.iter().any(|token| is_word(token, "REBUILD")) {
                    Owner::IndexOption
                } else {
                    Owner::IndexOption
                }
            } else if is_table_statement(before) {
                if before.iter().any(|token| is_word(token, "REBUILD")) {
                    Owner::IndexOption
                } else if before.iter().any(|token| is_word(token, "DROP"))
                    && before.iter().any(|token| is_word(token, "COLUMN"))
                {
                    Owner::DropIndexWith
                } else {
                    Owner::TableOption
                }
            } else {
                Owner::TableHint
            }
        }
        "DROP" if is_index_statement(before) => Owner::DropIndexWith,
        _ => Owner::TableHint,
    }
}

fn is_table_def_statement(tokens: &[Tok], open: usize) -> bool {
    if is_table_statement(tokens) {
        return true;
    }
    // CREATE TYPE name AS TABLE ( ... )
    if first_word(tokens) == Some("CREATE") {
        if let Some((object, _)) = create_object_word(tokens) {
            if object == "TYPE" && last_word(&tokens[..open]) == Some("TABLE") {
                return true;
            }
        }
        // CREATE PARTITION FUNCTION pf ( data_type ) ...
        if tokens.get(1).is_some_and(|token| is_word(token, "PARTITION"))
            && tokens.get(2).is_some_and(|token| is_word(token, "FUNCTION"))
        {
            if let Some(name_end) = skip_identifier(tokens, 3) {
                if name_end == open {
                    return true;
                }
            }
        }
    }
    // DECLARE @t TABLE ( ... )
    if last_word(&tokens[..open]) == Some("TABLE") && first_word(tokens) == Some("DECLARE") {
        return true;
    }
    // CREATE FUNCTION fn(...) RETURNS @t TABLE ( ... ) or RETURNS TABLE (...)
    if find_word(&tokens[..open], "RETURNS").is_some()
        && last_word(&tokens[..open]) == Some("TABLE")
        && find_word(&tokens[..open], "FUNCTION").is_some()
    {
        return true;
    }
    false
}

/// Detect the `(` in `REFERENCES dbo.users (` after skipping the qualified
/// table name backwards.
fn references_columns_paren(tokens: &[Tok], open: usize) -> bool {
    let mut i = open;
    if i == 0 {
        return false;
    }
    i -= 1;
    let Some(Tok::Word(_)) = tokens.get(i) else {
        return false;
    };
    while i >= 2
        && matches!(tokens.get(i - 1), Some(Tok::Dot))
        && matches!(tokens.get(i - 2), Some(Tok::Word(_)))
    {
        i -= 2;
    }
    i > 0 && is_word(&tokens[i - 1], "REFERENCES")
}

fn is_constraint_columns_paren(tokens: &[Tok], open: usize) -> bool {
    let mut j = open;
    if j > 0
        && matches!(
            word(&tokens[j - 1]),
            Some("CLUSTERED" | "NONCLUSTERED")
        )
    {
        j -= 1;
    }
    if j >= 2
        && is_word(&tokens[j - 1], "KEY")
        && matches!(word(&tokens[j - 2]), Some("PRIMARY" | "FOREIGN"))
    {
        return true;
    }
    if j >= 1
        && is_word(&tokens[j - 1], "UNIQUE")
        && matches!(first_word(tokens), Some("CREATE" | "ALTER"))
        && find_word(&tokens[..open], "TABLE").is_some()
    {
        return true;
    }
    let prev = word_before(tokens, open);
    let prev2 = prev_word_before(tokens, open);
    matches!((prev, prev2), (Some("SYSTEM_TIME"), Some("FOR")))
        && find_word(&tokens[..open], "PERIOD").is_some()
}

fn base_owner(
    tokens: &[Tok],
    stack: &[usize],
    depth: usize,
    parent: Option<Owner>,
) -> Option<Owner> {
    let open = stack[depth];
    let prev = word_before(tokens, open);
    let prev2 = prev_word_before(tokens, open);
    if prev == Some("WITH") {
        if prev2 == Some("MASKED") {
            return Some(Owner::MaskedWith);
        }
        if prev2 == Some("ENCRYPTED") {
            return Some(Owner::EncryptedWith);
        }
        if first_word(tokens) == Some("CREATE")
            && matches!(create_object_word(tokens), Some(("ASSEMBLY", _)))
        {
            return Some(Owner::AssemblyWith);
        }
    }
    if prev == Some("OVER") {
        return Some(Owner::WindowSpec);
    }
    if prev == Some("UPDATE")
        && first_word(tokens) == Some("CREATE")
        && find_word(&tokens[..open], "TRIGGER").is_some()
        && find_word(&tokens[..open], "IF").is_some()
    {
        return Some(Owner::IndexEnableColumns);
    }
    if prev == Some("AS")
        && matches!(first_word(tokens), Some("SELECT" | "WITH"))
        && find_word(&tokens[..open], "WINDOW").is_some()
    {
        return Some(Owner::WindowSpec);
    }
    if prev == Some("RETURN") && open + 1 >= tokens.len() {
        return Some(Owner::SelectStart);
    }
    if first_word(tokens) == Some("WITH")
        && prev == Some("AS")
        && open + 1 >= tokens.len()
    {
        return Some(Owner::SelectStart);
    }
    if prev == Some("VALUES")
        && first_word(tokens) == Some("CREATE")
        && matches!(
            tokens.get(1),
            Some(token) if is_word(token, "PARTITION")
        )
        && tokens
            .get(2)
            .is_some_and(|token| is_word(token, "FUNCTION"))
    {
        return Some(Owner::PartitionFunctionValues);
    }
    if matches!(prev, Some("OPENROWSET" | "OPENQUERY" | "OPENJSON")) {
        return Some(Owner::NoSuggest);
    }
    if let Some(prev_word) = prev {
        match prev_word {
            "OPTION" if depth == 0 => return Some(Owner::QueryHint),
            "WITH" => {
                if depth > 0 {
                    if parent == Some(Owner::TableDef) {
                        if open >= 2 {
                            match word(&tokens[open - 2]) {
                                Some("MASKED") => return Some(Owner::MaskedWith),
                                Some("ENCRYPTED") => return Some(Owner::EncryptedWith),
                                _ => {}
                            }
                        }
                        return Some(Owner::IndexOption);
                    }
                    return Some(Owner::NoSuggest);
                }
                return Some(with_owner(tokens, open));
            }
            "TABLESAMPLE" => return Some(Owner::NoSuggest),
            "IN"
                if find_word(&tokens[..open], "SYSTEM_TIME").is_some()
                    && find_word(&tokens[..open], "CONTAINED").is_some() =>
            {
                return Some(Owner::NoSuggest);
            }
            "ENABLE" if is_index_statement(tokens) => {
                return Some(Owner::IndexEnableColumns);
            }
            "INDEX" if parent == Some(Owner::TableHint) => return Some(Owner::HintIndex),
            "FORCESEEK" if parent == Some(Owner::TableHint) => return Some(Owner::HintForceSeek),
            "HINT" if prev2 == Some("USE") && parent == Some(Owner::QueryHint) => {
                return Some(Owner::UseHint);
            }
            "FOR" if prev2 == Some("OPTIMIZE") && parent == Some(Owner::QueryHint) => {
                return Some(Owner::OptimizeFor);
            }
            "WAIT_AT_LOW_PRIORITY"
                if matches!(
                    parent,
                    Some(Owner::IndexOption) | Some(Owner::IndexOptionSet)
                ) =>
            {
                return Some(Owner::WaitAtLowPriority);
            }
            "PARTITIONS" => return Some(Owner::PartitionList),
            "ON" if open >= 3
                && matches!(tokens[open - 2], Tok::Eq)
                && is_word(&tokens[open - 3], "SYSTEM_VERSIONING") =>
            {
                return Some(Owner::SystemVersioning);
            }
            _ => {}
        }
    }
    if parent == Some(Owner::HintForceSeek) {
        return Some(Owner::HintForceSeekColumns);
    }
    if prev == Some("INSERT")
        && first_word(tokens) == Some("MERGE")
        && find_word(&tokens[..open], "WHEN").is_some()
    {
        return Some(Owner::MergeInsertColumns);
    }
    if parent == Some(Owner::BulkOption) && prev == Some("ORDER") {
        return Some(Owner::BulkOrderColumns);
    }
    if parent == Some(Owner::TableDef) {
        if prev == Some("AS") {
            return Some(Owner::ComputedExpression);
        }
        let mut j = open;
        if j > 0 && matches!(tokens.get(j - 1), Some(Tok::Word(_))) {
            j -= 1;
        }
        if j > 0
            && matches!(
                word(&tokens[j - 1]),
                Some("CLUSTERED" | "NONCLUSTERED")
            )
        {
            j -= 1;
        }
        if j > 0 && is_word(&tokens[j - 1], "INDEX") {
            return Some(Owner::ConstraintColumns);
        }
    }
    if is_update_statistics_statement(tokens) && parent.is_none() {
        return Some(Owner::UpdateStatisticsList);
    }
    if parent == Some(Owner::PivotParen) {
        if prev == Some("IN") {
            return Some(Owner::PivotValues);
        }
        return Some(Owner::PivotArg);
    }
    if parent == Some(Owner::UnpivotParen) {
        if prev == Some("IN") {
            return Some(Owner::UnpivotValues);
        }
        return Some(Owner::PivotArg);
    }
    if matches!(first_word(tokens), Some("DBCC" | "RAISERROR")) && parent.is_none() {
        return Some(Owner::NoSuggest);
    }
    if references_columns_paren(tokens, open) {
        return Some(Owner::ReferencedColumns);
    }
    if is_constraint_columns_paren(tokens, open) {
        return Some(Owner::ConstraintColumns);
    }
    if prev == Some("CHECK")
        && matches!(first_word(tokens), Some("CREATE" | "ALTER"))
        && (find_word(&tokens[..open], "TABLE").is_some())
    {
        return Some(Owner::ConstraintColumns);
    }
    if prev == Some("CHANGE_DATA_CAPTURE") {
        return Some(Owner::CdcOption);
    }
    if prev == Some("PIVOT") {
        return Some(Owner::PivotParen);
    }
    if prev == Some("UNPIVOT") {
        return Some(Owner::UnpivotParen);
    }
    if first_word(tokens) == Some("CREATE")
        && tokens.get(1).is_some_and(|token| is_word(token, "PARTITION"))
        && tokens.get(2).is_some_and(|token| is_word(token, "SCHEME"))
        && prev == Some("TO")
    {
        return Some(Owner::PartitionFilegroups);
    }
    if is_database_statement(tokens)
        && matches!(prev, Some("FILE" | "PRIMARY" | "ON"))
    {
        return Some(Owner::DatabaseFileSpec);
    }
    if depth == 0 && prev == Some("SET") {
        if is_index_statement(tokens) {
            return Some(Owner::IndexOptionSet);
        }
        if is_table_statement(tokens) {
            return Some(Owner::TableSetOption);
        }
    }
    if depth > 0 {
        return if parent.is_some() {
            Some(Owner::NoSuggest)
        } else {
            None
        };
    }
    // Statement-level parentheses (outermost unmatched group).
    if prev == Some("INCLUDE") && is_index_statement(tokens) {
        return Some(Owner::IncludeColumns);
    }
    if prev == Some("ORDER") && is_index_statement(tokens) {
        return Some(Owner::IndexOrderColumns);
    }
    if first_word(tokens) == Some("CREATE") {
        if let Some((object, position)) = create_object_word(tokens) {
            match object {
                "TABLE" => {
                    let table_name = position + 1;
                    if skip_identifier(tokens, table_name) == Some(open) {
                        return Some(Owner::TableDef);
                    }
                }
                "TYPE" => {
                    if last_word(&tokens[..open]) == Some("TABLE") {
                        return Some(Owner::TableDef);
                    }
                }
                "PARTITION" => {
                    if tokens.get(position + 1).is_some_and(|token| is_word(token, "FUNCTION"))
                        && skip_identifier(tokens, position + 2) == Some(open)
                    {
                        return Some(Owner::PartitionFunctionArgs);
                    }
                }
                "VIEW" => {
                    if skip_identifier(tokens, position + 1) == Some(open) {
                        return Some(Owner::NoSuggest);
                    }
                }
                "INDEX" | "STATISTICS" => {
                    if let Some(on_pos) = last_top_word_before(tokens, open, "ON") {
                        if let Some(end) = skip_identifier(tokens, on_pos + 1) {
                            if end == open {
                                return Some(Owner::IndexColumns);
                            }
                        }
                    }
                }
                "PROCEDURE" | "PROC" | "FUNCTION" => {
                    if skip_identifier(tokens, position + 1) == Some(open) {
                        return Some(Owner::RoutineParams);
                    }
                }
                _ => {}
            }
        }
    }
    if first_word(tokens) == Some("ALTER") {
        if let Some(position) = alter_object_position(tokens) {
            match word(&tokens[position]) {
                Some("PROCEDURE" | "PROC" | "FUNCTION") => {
                    if skip_identifier(tokens, position + 1) == Some(open) {
                        return Some(Owner::RoutineParams);
                    }
                }
                Some("INDEX") => {
                    if let Some(on_pos) = last_top_word_before(tokens, open, "ON") {
                        if skip_identifier(tokens, on_pos + 1) == Some(open) {
                            return Some(Owner::IndexColumns);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if is_table_def_statement(tokens, open) {
        // The outermost unmatched group of a table definition is its column list.
        return Some(Owner::TableDef);
    }
    None
}

fn last_top_word_before(tokens: &[Tok], end: usize, expected: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut found = None;
    for (index, token) in tokens[..end].iter().enumerate() {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            other if depth == 0 && is_word(other, expected) => found = Some(index),
            _ => {}
        }
    }
    found
}

fn owner_for_open(tokens: &[Tok], stack: &[usize], depth: usize) -> Option<Owner> {
    let parent = if depth > 0 {
        owner_for_open(tokens, stack, depth - 1)
    } else {
        None
    };
    let mut owner = base_owner(tokens, stack, depth, parent);
    if owner.is_none() && parent.is_some() {
        owner = Some(Owner::NoSuggest);
    }
    owner
}

fn paren_state(tokens: &[Tok], stack: &[usize], depth: usize) -> Option<&'static str> {
    let open = stack[depth];
    let inner = &tokens[open + 1..];
    let owner = owner_for_open(tokens, stack, depth)?;
    if matches!(owner, Owner::PartitionList | Owner::NoSuggest) {
        return Some(NO_SUGGEST);
    }
    let hint_item_tokens = hint_item(inner);
    let hint_words: Vec<&str> = hint_item_tokens
        .iter()
        .filter_map(|token| word(token))
        .collect();
    let hint_ends_eq = matches!(hint_item_tokens.last(), Some(Tok::Eq));
    match owner {
        Owner::HintIndex => {
            return Some(if hint_words.is_empty() {
                "mssql-table-hint-index"
            } else {
                NO_SUGGEST
            });
        }
        Owner::HintForceSeek => {
            return Some(if hint_words.is_empty() {
                "mssql-table-hint-forceseek"
            } else {
                NO_SUGGEST
            });
        }
        Owner::HintForceSeekColumns => {
            return Some(if hint_words.is_empty() {
                "mssql-table-hint-forceseek-columns"
            } else {
                NO_SUGGEST
            });
        }
        Owner::ConstraintColumns => {
            return Some(if hint_words.is_empty() {
                "mssql-constraint-columns"
            } else {
                NO_SUGGEST
            });
        }
        Owner::ReferencedColumns => {
            return Some(if hint_words.is_empty() {
                "mssql-referenced-columns"
            } else {
                NO_SUGGEST
            });
        }
        Owner::DatabaseFileSpec => {
            return Some(if hint_words.is_empty() {
                "mssql-filespec-option"
            } else if hint_ends_eq {
                NO_SUGGEST
            } else {
                NO_SUGGEST
            });
        }
        Owner::BackupWith => {
            return Some(if hint_words.is_empty() {
                "mssql-backup-with"
            } else {
                NO_SUGGEST
            });
        }
        Owner::RestoreWith => {
            return Some(if hint_words.is_empty() {
                "mssql-restore-with"
            } else {
                NO_SUGGEST
            });
        }
        Owner::CommitOption => {
            return Some(if hint_words.is_empty() {
                "mssql-commit-option"
            } else if hint_ends_eq {
                "mssql-index-option-onoff"
            } else {
                NO_SUGGEST
            });
        }
        Owner::CdcOption => {
            return Some(if hint_words.is_empty() {
                "mssql-cdc-option"
            } else if hint_ends_eq {
                "mssql-cdc-onoff"
            } else {
                NO_SUGGEST
            });
        }
        Owner::PartitionFunctionArgs => {
            return Some(if hint_words.is_empty() {
                "mssql-data-type"
            } else {
                NO_SUGGEST
            });
        }
        Owner::PartitionFilegroups => return Some("mssql-partition-filegroup"),
        Owner::UpdateStatisticsList => {
            return Some(if hint_words.is_empty() {
                "mssql-update-statistics-index"
            } else {
                NO_SUGGEST
            });
        }
        Owner::ComputedExpression => {
            return Some(if hint_words.is_empty() {
                "mssql-computed-expression"
            } else {
                NO_SUGGEST
            });
        }
        Owner::SelectStart => return Some("mssql-select-start"),
        Owner::WindowSpec => return Some(window_spec_paren(inner)),
        Owner::AssemblyWith => {
            return Some(if hint_words.is_empty() {
                "mssql-assembly-options"
            } else {
                NO_SUGGEST
            });
        }
        Owner::PartitionFunctionValues => return Some(NO_SUGGEST),
        Owner::UnpivotValues => return Some("mssql-column-name"),
        Owner::UnpivotParen => {
            let last = hint_words.last().copied().unwrap_or("");
            return Some(if hint_words.is_empty() || last == "FOR" {
                "select"
            } else if last == "IN" {
                NO_SUGGEST
            } else {
                NO_SUGGEST
            });
        }
        Owner::RowsetColumns => {
            return Some(if hint_words.len() == 1 {
                "mssql-data-type"
            } else {
                NO_SUGGEST
            });
        }
        Owner::SpatialOption => {
            if hint_words.is_empty() {
                return Some("mssql-spatial-option");
            }
            if hint_ends_eq && hint_words.last() == Some(&"GRIDS") {
                return Some("mssql-spatial-grids");
            }
            return Some(NO_SUGGEST);
        }
        Owner::PivotParen => {
            let last = hint_words.last().copied().unwrap_or("");
            return Some(if hint_words.is_empty() || last == "FOR" {
                "select"
            } else if matches!(last, "IN" | "ON") {
                NO_SUGGEST
            } else if hint_item_tokens
                .iter()
                .any(|token| matches!(token, Tok::Other('(')))
            {
                "mssql-pivot-for"
            } else {
                NO_SUGGEST
            });
        }
        Owner::PivotArg => {
            return Some(if hint_words.is_empty() {
                "select"
            } else {
                NO_SUGGEST
            });
        }
        Owner::PivotValues => return Some(NO_SUGGEST),
        Owner::MaskedWith => {
            return Some(if hint_words.is_empty() {
                "mssql-masked-function"
            } else {
                NO_SUGGEST
            });
        }
        Owner::EncryptedWith => {
            if hint_words.is_empty() {
                return Some("mssql-encrypted-option");
            }
            if hint_ends_eq && hint_words.last() == Some(&"ENCRYPTION_TYPE") {
                return Some("mssql-encryption-type");
            }
            return Some(NO_SUGGEST);
        }
        Owner::IndexEnableColumns => {
            return Some(if hint_words.is_empty() {
                "mssql-column-name"
            } else {
                NO_SUGGEST
            });
        }
        Owner::MergeInsertColumns => {
            return Some(if hint_words.is_empty() {
                "mssql-merge-insert-columns"
            } else {
                NO_SUGGEST
            });
        }
        Owner::BulkOrderColumns => {
            return Some(if hint_words.is_empty() {
                "mssql-constraint-columns"
            } else {
                "mssql-index-column-sort"
            });
        }
        _ => {}
    }
    let items = split_top_items(inner);
    let words = top_words(&items);
    let ended_close = item_ended_with_close(inner);
    match owner {
        Owner::QueryHint => Some(query_hint_paren(&words, ended_close)),
        Owner::TableHint => Some(table_hint_paren(inner, ended_close)),
        Owner::UseHint => Some(if words.is_empty() {
            "mssql-use-hint"
        } else {
            NO_SUGGEST
        }),
        Owner::OptimizeFor => Some(optimize_for_paren(&words)),
        Owner::WaitAtLowPriority => Some(wait_at_low_priority_paren(&words, inner)),
        Owner::TruncateWith => Some("mssql-truncate-with"),
        Owner::IndexOption => Some(index_option_paren(&words, inner, false)),
        Owner::IndexOptionSet => Some(index_option_paren(&words, inner, true)),
        Owner::LobCompaction => Some(lob_compaction_paren(&words, inner)),
        Owner::DropIndexWith => Some(drop_index_with_paren(&words, inner)),
        Owner::TableOption => Some(table_option_paren(&words, inner)),
        Owner::TableSetOption => Some(table_set_option_paren(&words, inner)),
        Owner::StatisticsWith => Some("mssql-statistics-with"),
        Owner::SystemVersioning => Some(system_versioning_paren(&words, inner)),
        Owner::BulkOption => Some(bulk_option_paren(&words, inner)),
        Owner::DbccWith => Some("dbcc-with"),
        Owner::IndexColumns => Some(if words.is_empty() {
            "mssql-create-index-columns"
        } else {
            "mssql-index-column-sort"
        }),
        Owner::IncludeColumns | Owner::IndexOrderColumns => {
            if words.is_empty() {
                Some(if owner == Owner::IncludeColumns {
                    "mssql-create-index-include-columns"
                } else {
                    "mssql-create-index-columns"
                })
            } else if owner == Owner::IndexOrderColumns {
                Some("mssql-index-column-sort")
            } else {
                Some(NO_SUGGEST)
            }
        }
        Owner::TableDef => Some(table_def_paren(inner)),
        Owner::RoutineParams => Some(routine_params_paren(&words)),
        _ => None,
    }
}

fn window_spec_paren(inner: &[Tok]) -> &'static str {
    let words: Vec<&str> = inner.iter().filter_map(|token| word(token)).collect();
    if words.is_empty() {
        return "mssql-window-spec";
    }
    if let Some(order_pos) = words.iter().rposition(|word| *word == "ORDER") {
        if words.get(order_pos + 1).copied() == Some("BY") {
            if order_pos + 2 >= words.len() {
                return "mssql-column-name";
            }
            let last = *words.last().unwrap_or(&"");
            if matches!(last, "ASC" | "DESC") {
                return "mssql-window-order-tail";
            }
            if matches!(
                inner.last(),
                Some(Tok::Word(_) | Tok::Close | Tok::Other('\''))
            ) {
                return "mssql-window-order-tail";
            }
            return "mssql-column-name";
        }
    }
    if words.iter().any(|word| *word == "PARTITION") {
        return "mssql-column-name";
    }
    "mssql-window-spec"
}

fn query_hint_paren(words: &[&str], ended_close: bool) -> &'static str {
    if words.is_empty() {
        return "query-hint";
    }
    let first = words[0];
    match first {
        "EXPAND" => {
            return if words.len() == 1 {
                "mssql-query-hint-expand"
            } else {
                NO_SUGGEST
            };
        }
        "FORCE" => {
            return if words.len() == 1 {
                "mssql-query-hint-force"
            } else {
                NO_SUGGEST
            };
        }
        "KEEP" => {
            return if words.len() == 1 {
                "mssql-query-hint-keep"
            } else {
                NO_SUGGEST
            };
        }
        "KEEPFIXED" => {
            return if words.len() == 1 {
                "mssql-query-hint-keepfixed"
            } else {
                NO_SUGGEST
            };
        }
        "ROBUST" => {
            return if words.len() == 1 {
                "mssql-query-hint-robust"
            } else {
                NO_SUGGEST
            };
        }
        "PARAMETERIZATION" => {
            if words.len() == 1 {
                return "query-hint-parameterization";
            }
            NO_SUGGEST
        }
        "MAXDOP" | "MAXRECURSION" | "FAST" | "QUERYTRACEON" => {
            if words.len() == 1 {
                "mssql-hint-argument"
            } else {
                NO_SUGGEST
            }
        }
        "LABEL" => NO_SUGGEST,
        "USE" => {
            if words.len() == 1 {
                "mssql-query-hint-use"
            } else if words.len() == 2 && words[1] == "HINT" {
                NO_SUGGEST
            } else {
                NO_SUGGEST
            }
        }
        "OPTIMIZE" => {
            if words.len() == 1 {
                "mssql-query-hint-optimize"
            } else if words.len() == 2 && words[1] == "FOR" {
                if ended_close {
                    NO_SUGGEST
                } else {
                    "mssql-query-hint-optimize-for"
                }
            } else {
                NO_SUGGEST
            }
        }
        "HASH" => {
            if words.len() == 1 {
                "mssql-query-hint-group"
            } else {
                NO_SUGGEST
            }
        }
        "ORDER" => {
            if words.len() == 1 {
                "mssql-query-hint-order"
            } else {
                NO_SUGGEST
            }
        }
        "MERGE" => {
            if words.len() == 1 {
                "mssql-query-hint-join-union"
            } else {
                NO_SUGGEST
            }
        }
        "LOOP" => {
            if words.len() == 1 {
                "mssql-query-hint-loop"
            } else {
                NO_SUGGEST
            }
        }
        "CONCAT" => {
            if words.len() == 1 {
                "mssql-query-hint-concat"
            } else {
                NO_SUGGEST
            }
        }
        _ => NO_SUGGEST,
    }
}

/// Collect the current top-level table-hint item (the tokens after the last
/// top-level comma). Nested parenthesised groups are represented by a single
/// `Tok::Other('(')` marker so callers can tell `INDEX (...)` from a bare
/// `INDEX`.
fn hint_item(inner: &[Tok]) -> Vec<Tok> {
    let mut item = Vec::new();
    let mut depth = 0i32;
    for token in inner {
        match token {
            Tok::Open if depth == 0 => {
                depth = 1;
                item.push(Tok::Other('('));
            }
            Tok::Open => depth += 1,
            Tok::Close if depth > 0 => depth -= 1,
            Tok::Comma if depth == 0 => item.clear(),
            other if depth == 0 => item.push(other.clone()),
            _ => {}
        }
    }
    item
}

fn table_hint_paren(inner: &[Tok], ended_close: bool) -> &'static str {
    let _ = ended_close;
    let current = hint_item(inner);
    let words: Vec<&str> = current.iter().filter_map(|token| word(token)).collect();
    if words.is_empty() {
        return "table-hint";
    }
    let ends_eq = matches!(current.last(), Some(Tok::Eq));
    let has_group = current
        .iter()
        .any(|token| matches!(token, Tok::Other('(')));
    match words[0] {
        "INDEX" => {
            if words.len() > 1 || has_group {
                NO_SUGGEST
            } else if ends_eq {
                "mssql-table-hint-index"
            } else if current.len() == 1 {
                "mssql-table-hint-index-space"
            } else {
                NO_SUGGEST
            }
        }
        "SPATIAL_WINDOW_MAX_CELLS" => {
            if words.len() == 1 && !has_group && ends_eq {
                "mssql-table-hint-spatial"
            } else {
                NO_SUGGEST
            }
        }
        // `FORCESEEK (...)` is handled by the nested paren owner. Bare
        // `FORCESEEK` is complete by itself, and another comma opens the next
        // hint through the empty current item path.
        "FORCESEEK" => NO_SUGGEST,
        _ => NO_SUGGEST,
    }
}

fn optimize_for_paren(words: &[&str]) -> &'static str {
    if words.is_empty() {
        return NO_SUGGEST;
    }
    if words.len() == 1 && words[0].starts_with('@') {
        return "mssql-query-hint-optimize-for";
    }
    NO_SUGGEST
}

fn wait_at_low_priority_paren(words: &[&str], inner: &[Tok]) -> &'static str {
    if words.is_empty() {
        return "mssql-wait-at-low-priority-option";
    }
    let current_eq = matches!(inner.last(), Some(Tok::Eq));
    match words[0] {
        "MAX_DURATION" => {
            if current_eq {
                NO_SUGGEST
            } else if words.len() >= 2
                && words
                    .last()
                    .is_some_and(|word| word.chars().all(|c| c.is_ascii_digit()))
            {
                "mssql-wait-minutes"
            } else {
                NO_SUGGEST
            }
        }
        "ABORT_AFTER_WAIT" => {
            if current_eq {
                "mssql-abort-after-wait"
            } else {
                NO_SUGGEST
            }
        }
        _ => NO_SUGGEST,
    }
}

fn index_option_value_clause(option: &str) -> &'static str {
    match option {
        "PAD_INDEX"
        | "SORT_IN_TEMPDB"
        | "IGNORE_DUP_KEY"
        | "STATISTICS_NORECOMPUTE"
        | "STATISTICS_INCREMENTAL"
        | "DROP_EXISTING"
        | "ONLINE"
        | "RESUMABLE"
        | "ALLOW_ROW_LOCKS"
        | "ALLOW_PAGE_LOCKS"
        | "OPTIMIZE_FOR_SEQUENTIAL_KEY"
        | "XML_COMPRESSION"
        | "MEMORY_OPTIMIZED" => "mssql-index-option-onoff",
        "DATA_COMPRESSION" => "mssql-index-option-compression",
        _ => NO_SUGGEST,
    }
}

fn index_option_paren(words: &[&str], inner: &[Tok], set_mode: bool) -> &'static str {
    if words.is_empty() {
        return if set_mode {
            "mssql-index-option-set"
        } else {
            "mssql-index-option"
        };
    }
    let first = words[0];
    let current_eq = matches!(inner.last(), Some(Tok::Eq));
    match first {
        "WAIT_AT_LOW_PRIORITY" => NO_SUGGEST,
        "DATA_COMPRESSION" => {
            if current_eq {
                "mssql-index-option-compression"
            } else if words.len() == 1 {
                NO_SUGGEST
            } else if words.last() == Some(&"ON") {
                "mssql-partition-keyword"
            } else {
                NO_SUGGEST
            }
        }
        "LOB_COMPACTION" => {
            if current_eq {
                "mssql-lob-compaction-value"
            } else {
                NO_SUGGEST
            }
        }
        _ => {
            if current_eq && words.len() == 1 {
                index_option_value_clause(first)
            } else if words.len() == 1 {
                NO_SUGGEST
            } else if words.last() == Some(&"ON") && first == "DATA_COMPRESSION" {
                "mssql-partition-keyword"
            } else {
                NO_SUGGEST
            }
        }
    }
}

fn lob_compaction_paren(words: &[&str], inner: &[Tok]) -> &'static str {
    if words.is_empty() {
        return "mssql-lob-compaction";
    }
    let current_eq = matches!(inner.last(), Some(Tok::Eq));
    if words[0] == "LOB_COMPACTION" && current_eq {
        return "mssql-lob-compaction-value";
    }
    NO_SUGGEST
}

fn drop_index_with_paren(words: &[&str], inner: &[Tok]) -> &'static str {
    if words.is_empty() {
        return "mssql-drop-index-with-option";
    }
    if words[0] == "ONLINE" && matches!(inner.last(), Some(Tok::Eq)) {
        return "mssql-index-option-onoff";
    }
    NO_SUGGEST
}

fn table_option_value_clause(option: &str) -> &'static str {
    match option {
        "DATA_COMPRESSION" => "mssql-table-data-compression",
        "MEMORY_OPTIMIZED" | "XML_COMPRESSION" | "REMOTE_DATA_ARCHIVE" => {
            "mssql-table-option-onoff"
        }
        "DURABILITY" => "mssql-table-durability",
        "LOCK_ESCALATION" => "mssql-table-lock-escalation",
        "SYSTEM_VERSIONING" => "mssql-system-versioning-value",
        _ => NO_SUGGEST,
    }
}

fn table_option_paren(words: &[&str], inner: &[Tok]) -> &'static str {
    if words.is_empty() {
        return "mssql-table-option";
    }
    let first = words[0];
    let current_eq = matches!(inner.last(), Some(Tok::Eq));
    if current_eq && words.len() == 1 {
        return table_option_value_clause(first);
    }
    if words.len() == 1 {
        return NO_SUGGEST;
    }
    if first == "DATA_COMPRESSION" && words.last() == Some(&"ON") {
        return "mssql-partition-keyword";
    }
    NO_SUGGEST
}

fn table_set_option_paren(words: &[&str], inner: &[Tok]) -> &'static str {
    if words.is_empty() {
        return "mssql-table-set-option";
    }
    let first = words[0];
    let current_eq = matches!(inner.last(), Some(Tok::Eq));
    if current_eq && words.len() == 1 {
        return match first {
            "LOCK_ESCALATION" => "mssql-table-lock-escalation",
            "SYSTEM_VERSIONING" => "mssql-system-versioning-value",
            "DATA_COMPRESSION" => "mssql-table-data-compression",
            _ => NO_SUGGEST,
        };
    }
    if words.len() == 1 {
        return NO_SUGGEST;
    }
    if first == "DATA_COMPRESSION" && words.last() == Some(&"ON") {
        return "mssql-partition-keyword";
    }
    NO_SUGGEST
}

fn system_versioning_paren(words: &[&str], inner: &[Tok]) -> &'static str {
    if words.is_empty() {
        return "mssql-system-versioning-option";
    }
    let first = words[0];
    let current_eq = matches!(inner.last(), Some(Tok::Eq));
    match first {
        "HISTORY_TABLE" => {
            if current_eq {
                "mssql-table-name"
            } else {
                NO_SUGGEST
            }
        }
        "DATA_CONSISTENCY_CHECK" => {
            if current_eq {
                "mssql-data-consistency-check-value"
            } else {
                NO_SUGGEST
            }
        }
        "HISTORY_RETENTION_PERIOD" => "mssql-history-retention",
        _ => NO_SUGGEST,
    }
}

fn bulk_option_paren(words: &[&str], inner: &[Tok]) -> &'static str {
    if words.is_empty() {
        return "mssql-bulk-option";
    }
    let current_eq = matches!(inner.last(), Some(Tok::Eq));
    if current_eq && words.len() == 1 {
        return match words[0] {
            "DATAFILETYPE" => "mssql-bulk-datafiletype",
            "CODEPAGE" => "mssql-bulk-codepage",
            _ => NO_SUGGEST,
        };
    }
    NO_SUGGEST
}

fn routine_params_paren(words: &[&str]) -> &'static str {
    if words.is_empty() {
        return NO_SUGGEST;
    }
    if words.len() == 1 && words[0].starts_with('@') {
        return "mssql-data-type";
    }
    if words.len() >= 2 {
        return "mssql-routine-param-options";
    }
    NO_SUGGEST
}

fn last_top_level_item(tokens: &[Tok]) -> &[Tok] {
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Comma if depth == 0 => start = index + 1,
            _ => {}
        }
    }
    &tokens[start..]
}

fn matching_open_back(tokens: &[Tok], close_index: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut index = close_index;
    loop {
        match &tokens[index] {
            Tok::Close => depth += 1,
            Tok::Open => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        if index == 0 {
            return None;
        }
        index -= 1;
    }
}

fn constraint_trailing_clause(inner: &[Tok]) -> Option<&'static str> {
    let item = last_top_level_item(inner);
    let last = item.last()?;
    if matches!(last, Tok::Close) {
        let open = matching_open_back(item, item.len() - 1)?;
        let before = &item[..open];
        let before_words: Vec<&str> = before.iter().filter_map(|token| word(token)).collect();
        if before_words.last() == Some(&"WITH") {
            return Some("mssql-constraint-after-with");
        }
        let item_words: Vec<&str> = item.iter().filter_map(|token| word(token)).collect();
        let first = *item_words.first()?;
        let is_constraint = matches!(
            first,
            "PRIMARY" | "UNIQUE" | "FOREIGN" | "INDEX" | "KEY" | "CONSTRAINT"
        );
        if is_constraint {
            if item_words.contains(&"REFERENCES") {
                return Some("mssql-fk-on-tail");
            }
            if !item_words.contains(&"CHECK") {
                return Some("mssql-constraint-after-columns");
            }
        }
        return None;
    }
    if let Some(last_word) = word(last) {
        if last_word == "FOR" {
            let prev = item.len().checked_sub(2).and_then(|index| word(&item[index]));
            if prev == Some("NOT") {
                return Some("mssql-for-replication");
            }
        }
    }
    None
}

fn table_def_paren(inner: &[Tok]) -> &'static str {
    if let Some(clause) = constraint_trailing_clause(inner) {
        return clause;
    }
    let items = split_top_items(inner);
    let words = top_words(&items);
    let current = current_item(&items);
    let current_eq = matches!(current.last(), Some(Tok::Eq));
    if words.is_empty() {
        return "mssql-table-def-start";
    }
    let first = words[0];
    if matches!(
        first,
        "CONSTRAINT" | "PRIMARY" | "FOREIGN" | "UNIQUE" | "CHECK" | "DEFAULT" | "PERIOD" | "INDEX"
    ) {
        let kind_words: &[&str] = if first == "CONSTRAINT" {
            if words.len() == 1 {
                return NO_SUGGEST;
            }
            &words[2..]
        } else {
            &words[..]
        };
        if kind_words.is_empty() {
            return "mssql-constraint-kind";
        }
        return constraint_tail_clause(kind_words, current_eq);
    }
    // Column definition: column_name data_type [column options...]
    if words.len() == 1 {
        return "mssql-data-type";
    }
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    if words.iter().any(|word| *word == "FOREIGN" || *word == "REFERENCES")
        && let Some(fk) = foreign_key_tail_clause(&words)
    {
        return fk;
    }
    if words.contains(&"DEFAULT") && last == "FOR" {
        return "mssql-constraint-columns";
    }
    match last {
        "NOT" => "mssql-not-null",
        "PRIMARY" | "FOREIGN" => "mssql-primary-key",
        "KEY" if matches!(prev, "PRIMARY" | "FOREIGN") => "mssql-key-index-kind",
        "UNIQUE" => "mssql-key-index-kind",
        "GENERATED" => "mssql-generated-always",
        "ALWAYS" if prev == "GENERATED" => "mssql-generated-as",
        "AS" if prev == "ALWAYS" => "mssql-generated-row",
        "ROW" if prev == "AS" => "mssql-generated-position",
        "AS" => "mssql-computed-expression",
        "MASKED" => "mssql-masked-with",
        "ENCRYPTED" => "mssql-encrypted-with",
        "REFERENCES" => "mssql-table-name",
        "COLLATE" => "mssql-collation-name",
        "IDENTITY" => "mssql-identity-options",
        "NULL" => "mssql-column-options",
        "DEFAULT" | "CHECK" | "CONSTRAINT" => {
            if current_eq {
                NO_SUGGEST
            } else {
                NO_SUGGEST
            }
        }
        _ => "mssql-column-options",
    }
}

fn foreign_key_tail_clause(words: &[&str]) -> Option<&'static str> {
    let last = *words.last()?;
    if last == "ON" {
        return Some("mssql-fk-on");
    }
    if words.len() >= 2
        && words[words.len() - 2] == "ON"
        && matches!(last, "DELETE" | "UPDATE")
    {
        return Some("mssql-fk-on-action");
    }
    if last == "REFERENCES" {
        return Some("mssql-table-name");
    }
    if matches!(last, "ACTION" | "CASCADE" | "NULL" | "DEFAULT") && words.contains(&"ON") {
        return Some("mssql-fk-next");
    }
    None
}

fn constraint_tail_clause(words: &[&str], current_eq: bool) -> &'static str {
    let first = words[0];
    match first {
        "PRIMARY" => {
            if words.len() == 1 {
                "mssql-primary-key"
            } else if words.len() == 2 && words[1] == "KEY" {
                "mssql-key-index-kind"
            } else {
                NO_SUGGEST
            }
        }
        "FOREIGN" => {
            if words.len() == 1 {
                "mssql-primary-key"
            } else if words.len() == 2 && words[1] == "KEY" {
                NO_SUGGEST
            } else if let Some(fk) = foreign_key_tail_clause(words) {
                fk
            } else {
                NO_SUGGEST
            }
        }
        "DEFAULT" => {
            if words.last() == Some(&"FOR") {
                "mssql-constraint-columns"
            } else {
                NO_SUGGEST
            }
        }
        "UNIQUE" => {
            if words.len() == 1 {
                "mssql-key-index-kind"
            } else {
                NO_SUGGEST
            }
        }
        "PERIOD" => {
            if words.len() == 1 {
                "mssql-for"
            } else if words.len() == 2 && words[1] == "FOR" {
                "mssql-system-time"
            } else {
                NO_SUGGEST
            }
        }
        "INDEX" => {
            if words.len() == 1 {
                NO_SUGGEST
            } else if words.len() == 2 && words[1] == "CLUSTERED" {
                "mssql-key-index-kind"
            } else {
                let _ = current_eq;
                NO_SUGGEST
            }
        }
        _ => NO_SUGGEST,
    }
}
