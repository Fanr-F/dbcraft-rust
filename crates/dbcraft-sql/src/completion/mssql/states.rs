use std::sync::LazyLock;

use regex::Regex;

use super::*;
use super::admin::*;
use super::ddl::*;
use super::dml::*;

pub(crate) fn mssql_merge_update_complete(raw: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bMERGE\b.*\bWHEN\b.*\bTHEN\s+UPDATE\s+SET\s+[^=]+=\s*(?:N?'[^']*'|[^\s]+)\s*$"#,
        )
        .expect("merge update complete regex")
    });
    RE.is_match(raw)
}

pub(crate) fn mssql_system_time_complete(raw: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bFOR\s+SYSTEM_TIME\s+(?:AS\s+OF\s+'[^']*'|FROM\s+'[^']*'\s+TO\s+'[^']*'|BETWEEN\s+'[^']*'\s+AND\s+'[^']*'|CONTAINED\s+IN\s*\([^)]*\)|ALL)\s*$"#,
        )
        .expect("system time complete regex")
    });
    RE.is_match(raw)
}

// ---------------------------------------------------------------------------
// Top-level statement states
// ---------------------------------------------------------------------------

/// Detect the MSSQL completion clause for the text before the current
/// identifier fragment. Returns `None` when the generic query clause scanner
/// should handle the position (plain SELECT/WHERE/...).
pub(crate) fn mssql_clause(before: &str) -> Option<&'static str> {
    let tokens = tokenize(before);
    if tokens.is_empty() {
        return None;
    }
    let stack = unmatched_opens(&tokens);
    if !stack.is_empty() {
        if let Some(clause) = paren_state(&tokens, &stack, stack.len() - 1) {
            return Some(clause);
        }
        if let Some(clause) = for_xml_json_clause(&tokens) {
            return Some(clause);
        }
        if matches!(
            first_word(&tokens),
            Some("INSERT" | "UPDATE" | "DELETE" | "EXEC" | "EXECUTE")
        ) {
            return top_level_clause(&tokens);
        }
        return None;
    }
    top_level_clause(&tokens)
}

pub(super) fn top_level_clause(tokens: &[Tok]) -> Option<&'static str> {
    let first = first_word(tokens)?;
    // `OPTION ` (before its `(`) is always a query hint clause.
    if last_token_is_word(tokens, "OPTION")
        && tokens.len() > 1
        && !matches!(first, "GRANT" | "DENY" | "REVOKE")
    {
        return Some("option");
    }
    if first == "IF" || first == "WHILE" {
        return control_flow_clause(tokens);
    }
    if first == "END" {
        if tokens.get(1).is_some_and(|token| is_word(token, "TRY")) {
            return Some("mssql-try-end");
        }
        return Some("mssql-statement-start");
    }
    if first == "RETURN" {
        return Some("mssql-expression");
    }
    if first == "WITH" && cte_definitions_complete(tokens) {
        return Some("mssql-cte-body");
    }
    if matches!(first, "SELECT" | "WITH")
        && let Some(into_clause) = select_into_clause(tokens)
    {
        return Some(into_clause);
    }
    if let Some(join) = join_completion_clause(tokens) {
        return Some(join);
    }
    if let Some(from) = from_completion_clause(tokens) {
        return Some(from);
    }
    match first {
        "CREATE" => create_clause(tokens),
        "ALTER" => alter_clause(tokens),
        "DROP" => drop_clause(tokens),
        "TRUNCATE" => truncate_clause(tokens),
        "BULK" => bulk_insert_clause(tokens),
        "INSERT" => insert_clause(tokens),
        "UPDATE" if tokens.get(1).is_some_and(|token| is_word(token, "STATISTICS")) => {
            update_statistics_clause(tokens)
        }
        "UPDATE" => update_clause(tokens),
        "DELETE" => delete_clause(tokens),
        "MERGE" => merge_clause(tokens),
        "SET" => set_clause(tokens),
        "DECLARE" => declare_clause(tokens),
        "BEGIN" | "COMMIT" | "ROLLBACK" | "SAVE" => transaction_clause(tokens, first),
        "GRANT" | "DENY" | "REVOKE" => grant_clause(tokens, first),
        "BACKUP" | "RESTORE" => backup_restore_clause(tokens, first),
        "ENABLE" | "DISABLE" => enable_disable_clause(tokens, first),
        "DBCC" => dbcc_clause(tokens),
        "WAITFOR" => waitfor_clause(tokens),
        "SHUTDOWN" => shutdown_clause(tokens),
        "RECONFIGURE" => reconfigure_clause(tokens),
        "KILL" => kill_clause(tokens),
        "FETCH" => fetch_clause(tokens),
        "OPEN" | "CLOSE" | "DEALLOCATE" => cursor_statement_clause(tokens),
        "ELSE" => else_clause(tokens),
        "RAISERROR" => raiserror_clause(tokens),
        "CHECKPOINT" | "THROW" | "GOTO" => Some(NO_SUGGEST),
        "EXEC" | "EXECUTE" => exec_clause(tokens),
        "SELECT" | "WITH" => select_extra_clause(tokens),
        _ => None,
    }
}

fn skip_join_source(tail: &[Tok]) -> Option<usize> {
    let mut i = 0usize;
    if matches!(tail.get(i), Some(Tok::Open)) {
        i = skip_closed_group(tail, i)?;
    } else {
        i = skip_identifier(tail, i)?;
        if matches!(tail.get(i), Some(Tok::Open)) {
            i = skip_closed_group(tail, i)?;
        }
    }
    if is_word(tail.get(i).unwrap_or(&Tok::Comma), "AS") {
        i += 1;
        if matches!(tail.get(i), Some(Tok::Word(_))) {
            i += 1;
        }
    } else if matches!(tail.get(i), Some(Tok::Word(word)) if !is_join_source_stop(word)) {
        i += 1;
    }
    if matches!(tail.get(i), Some(Tok::Open))
        && let Some(close) = skip_closed_group(tail, i)
    {
        i = close;
    }
    loop {
        if is_word(tail.get(i).unwrap_or(&Tok::Comma), "WITH")
            && matches!(tail.get(i + 1), Some(Tok::Open))
        {
            i = skip_closed_group(tail, i + 1)?;
            continue;
        }
        if is_word(tail.get(i).unwrap_or(&Tok::Comma), "TABLESAMPLE")
            && matches!(tail.get(i + 1), Some(Tok::Open))
        {
            i = skip_closed_group(tail, i + 1)?;
            continue;
        }
        if is_word(tail.get(i).unwrap_or(&Tok::Comma), "PIVOT")
            || is_word(tail.get(i).unwrap_or(&Tok::Comma), "UNPIVOT")
        {
            if matches!(tail.get(i + 1), Some(Tok::Open)) {
                i = skip_closed_group(tail, i + 1)?;
                if is_word(tail.get(i).unwrap_or(&Tok::Comma), "AS") {
                    i += 1;
                }
                if matches!(tail.get(i), Some(Tok::Word(word)) if !is_join_source_stop(word)) {
                    i += 1;
                }
                continue;
            }
            return None;
        }
        if is_word(tail.get(i).unwrap_or(&Tok::Comma), "FOR")
            && is_word(tail.get(i + 1).unwrap_or(&Tok::Comma), "SYSTEM_TIME")
        {
            let rest = &tail[i + 2..];
            let consumed = skip_system_time_spec(rest)?;
            i += 2 + consumed;
            continue;
        }
        break;
    }
    Some(i)
}

/// Consume a complete `FOR SYSTEM_TIME` temporal specification. Returns the
/// number of tokens consumed, or `None` when the specification is incomplete.
fn skip_quoted_literal(rest: &[Tok], start: usize) -> Option<usize> {
    let mut index = start;
    if matches!(rest.get(index), Some(Tok::Word(w)) if w == "N") {
        index += 1;
    }
    match rest.get(index) {
        Some(Tok::Other('\'')) | Some(Tok::Other('"')) => index += 1,
        _ => return None,
    }
    while index < rest.len() {
        match &rest[index] {
            Tok::Other('\'') | Tok::Other('"') => {
                // Consume to the matching closing quote; SQL escapes use ''.
                index += 1;
                if matches!(rest.get(index), Some(Tok::Other('\'')) | Some(Tok::Other('"'))) {
                    index += 1;
                    continue;
                }
                return Some(index);
            }
            _ => index += 1,
        }
    }
    None
}

fn skip_system_time_spec(rest: &[Tok]) -> Option<usize> {
    let word_at = |index: usize| -> Option<&str> { rest.get(index).and_then(|t| word(t)) };
    match word_at(0)? {
        "ALL" => Some(1),
        "AS" => {
            if word_at(1) == Some("OF") {
                skip_quoted_literal(rest, 2)
            } else {
                None
            }
        }
        "FROM" => {
            let after_from = skip_quoted_literal(rest, 1)?;
            if word_at(after_from) == Some("TO") {
                skip_quoted_literal(rest, after_from + 1)
            } else {
                None
            }
        }
        "BETWEEN" => {
            let after_between = skip_quoted_literal(rest, 1)?;
            if word_at(after_between) == Some("AND") {
                skip_quoted_literal(rest, after_between + 1)
            } else {
                None
            }
        }
        "CONTAINED" => {
            if word_at(1) == Some("IN")
                && matches!(rest.get(2), Some(Tok::Open))
                && let Some(close) = skip_closed_group(rest, 2)
            {
                Some(close)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn control_flow_clause(tokens: &[Tok]) -> Option<&'static str> {
    let last = last_word(tokens).unwrap_or("");
    if matches!(last, "BEGIN" | "ELSE" | "TRY" | "CATCH") {
        return Some("mssql-statement-start");
    }
    if tokens.len() <= 1 {
        return None;
    }
    let last_token = tokens.last()?;
    if matches!(last_token, Tok::Word(_) | Tok::Close | Tok::Other('\''))
        && !matches!(
            last,
            "AND" | "OR" | "NOT" | "IN" | "BETWEEN" | "LIKE" | "IS"
        )
    {
        return Some("mssql-statement-start");
    }
    None
}

fn cte_definitions_complete(tokens: &[Tok]) -> bool {
    if !tokens.first().is_some_and(|t| is_word(t, "WITH")) {
        return false;
    }
    let mut index = 1usize;
    loop {
        let Some(end) = skip_identifier(tokens, index) else {
            return false;
        };
        index = end;
        if matches!(tokens.get(index), Some(Tok::Open)) {
            let Some(close) = skip_closed_group(tokens, index) else {
                return false;
            };
            index = close;
        }
        if !is_word(tokens.get(index).unwrap_or(&Tok::Comma), "AS") {
            return false;
        }
        index += 1;
        if !matches!(tokens.get(index), Some(Tok::Open)) {
            return false;
        }
        let Some(close) = skip_closed_group(tokens, index) else {
            return false;
        };
        index = close;
        if index >= tokens.len() {
            return true;
        }
        if matches!(tokens.get(index), Some(Tok::Comma)) {
            index += 1;
            continue;
        }
        return false;
    }
}

fn select_into_clause(tokens: &[Tok]) -> Option<&'static str> {
    let into_pos = top_level_word_position(tokens, "INTO")?;
    if top_level_word_position(&tokens[..into_pos], "FROM").is_some() {
        // `SELECT * FROM t INTO #tmp` is already complete once the target is
        // typed; later clauses use the normal scanner.
        let tail = &tokens[into_pos + 1..];
        let end = skip_identifier(tail, 0)?;
        if end >= tail.len() {
            return Some(NO_SUGGEST);
        }
        return None;
    }
    let tail = &tokens[into_pos + 1..];
    if tail.is_empty() {
        return Some("mssql-table-name");
    }
    let end = skip_identifier(tail, 0)?;
    if end >= tail.len() {
        return Some("mssql-select-into-from");
    }
    None
}

fn from_completion_clause(tokens: &[Tok]) -> Option<&'static str> {
    if !matches!(first_word(tokens), Some("SELECT" | "WITH")) {
        return None;
    }
    let words = top_level_word_indices(tokens);
    if !words.iter().any(|(_, word)| *word == "FROM") {
        return None;
    }
    let Some(&(from_pos, _)) = words.iter().rfind(|(_, word)| *word == "FROM") else {
        return None;
    };
    // Only when FROM is the trailing clause (no WHERE/ORDER/... after table source).
    let tail = &tokens[from_pos + 1..];
    if tail.is_empty() {
        return None;
    }
    if tail.len() == 1 && word(&tail[0]).is_some_and(is_join_source_stop) {
        return None;
    }
    let consumed = skip_join_source(tail)?;
    if consumed < tail.len() {
        return None;
    }
    if matches!(tail.last(), Some(Tok::Comma)) {
        return None;
    }
    Some("mssql-from-after-source")
}

fn is_join_source_stop(word: &str) -> bool {
    matches!(
        word,
        "TABLESAMPLE"
            | "EXEC"
            | "EXECUTE"
            | "SELECT"
            | "INSERT"
            | "UPDATE"
            | "DELETE"
            | "MERGE"
            | "CREATE"
            | "ALTER"
            | "DROP"
            | "SET"
            | "DECLARE"
            | "IF"
            | "WHILE"
            | "BEGIN"
            | "RETURN"
            | "PRINT"
            | "WAITFOR"
            | "TRUNCATE"
            | "COMMIT"
            | "ROLLBACK"
            | "SAVE"
            | "GRANT"
            | "DENY"
            | "REVOKE"
            | "DBCC"
            | "BACKUP"
            | "RESTORE"
            | "USE"
            | "FROM"
            | "AND"
            | "OR"
            | "NOT"
            | "NULL"
            | "DEFAULT"
            | "VALUES"
            | "CASE"
            | "WHEN"
            | "THEN"
            | "ELSE"
            | "END"
            | "FOR"
            | "XML"
            | "JSON"
            | "PIVOT"
            | "UNPIVOT"
            | "ON"
            | "WHERE"
            | "GROUP"
            | "ORDER"
            | "HAVING"
            | "OPTION"
            | "UNION"
            | "EXCEPT"
            | "INTERSECT"
            | "INNER"
            | "LEFT"
            | "RIGHT"
            | "FULL"
            | "CROSS"
            | "OUTER"
            | "JOIN"
            | "APPLY"
            | "WITH"
            | "OUTPUT"
            | "USING"
    )
}

fn join_completion_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_indices(tokens);
    if !words
        .iter()
        .any(|(_, word)| matches!(*word, "FROM" | "JOIN"))
    {
        return None;
    }
    let &(_last_pos, last) = words.last()?;
    match last {
        "INNER" => return Some("mssql-join-inner"),
        "LEFT" => return Some("mssql-join-left"),
        "RIGHT" => return Some("mssql-join-right"),
        "FULL" => return Some("mssql-join-full"),
        "CROSS" => return Some("mssql-join-cross"),
        "OUTER" => {
            let prev = words
                .iter()
                .rev()
                .nth(1)
                .map(|(_, word)| *word);
            return Some(if matches!(prev, Some("LEFT" | "RIGHT" | "FULL")) {
                "mssql-join-after-outer"
            } else {
                "mssql-join-outer-apply"
            });
        }
        "LOOP" | "HASH" | "MERGE" | "REMOTE" => {
            let prev = words
                .iter()
                .rev()
                .nth(1)
                .map(|(_, word)| *word);
            if matches!(prev, Some("INNER" | "LEFT" | "RIGHT" | "FULL" | "OUTER")) {
                return Some("mssql-join-hint-join");
            }
        }
        _ => {}
    }

    // After a JOIN / APPLY table source (and optional alias / table hint),
    // suggest ON for qualified joins or the next FROM clause otherwise.
    let &(join_pos, join_kw) = words
        .iter()
        .rev()
        .find(|(_, word)| matches!(*word, "JOIN" | "APPLY"))?;
    let tail = &tokens[join_pos + 1..];
    if tail.is_empty() {
        return None;
    }
    let consumed = skip_join_source(tail)?;
    if consumed < tail.len() {
        // Still inside the ON/WHERE/search condition or another clause.
        if words.last().is_some_and(|(pos, _)| *pos > join_pos) {
            return None;
        }
        return None;
    }
    let prev = words
        .iter()
        .rev()
        .find(|(pos, _)| *pos < join_pos)
        .map(|(_, word)| *word);
    let needs_on = join_kw == "JOIN" && prev != Some("CROSS");
    Some(if needs_on {
        "mssql-join-on"
    } else {
        "mssql-after-join-source"
    })
}

// ---------------------------------------------------------------------------
// Parenthesized / clause detection helpers
// ---------------------------------------------------------------------------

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

pub(super) fn is_create_modifier(word: &str) -> bool {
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

pub(super) fn alter_object_position(tokens: &[Tok]) -> Option<usize> {
    match tokens.get(1) {
        Some(token) if word(token).is_some_and(is_object_word) => Some(1),
        _ => None,
    }
}

pub(super) fn object_word_at(tokens: &[Tok], position: usize) -> Option<&str> {
    word(tokens.get(position)?)
}

pub(super) fn create_object_word(tokens: &[Tok]) -> Option<(&str, usize)> {
    let position = create_object_position(tokens)?;
    Some((object_word_at(tokens, position)?, position))
}

pub(super) fn skip_closed_group(tokens: &[Tok], open: usize) -> Option<usize> {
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

pub(super) fn is_columnstore_index(tokens: &[Tok], object_pos: usize) -> bool {
    tokens[..object_pos]
        .iter()
        .any(|token| is_word(token, "COLUMNSTORE"))
        && !tokens[..object_pos]
            .iter()
            .any(|token| is_word(token, "NONCLUSTERED"))
}

pub(super) fn is_xml_index(tokens: &[Tok], object_pos: usize) -> bool {
    tokens[..object_pos]
        .iter()
        .any(|token| is_word(token, "XML"))
}

pub(super) fn is_spatial_index(tokens: &[Tok], object_pos: usize) -> bool {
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

// --- Shared top-level word helpers ------------------------------------------

pub(super) fn top_level_word_position(tokens: &[Tok], expected: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            other if depth == 0 && is_word(other, expected) => return Some(index),
            _ => {}
        }
    }
    None
}

pub(super) fn last_select_top_word(tokens: &[Tok]) -> Option<&str> {
    let mut depth = 0i32;
    let mut found = None;
    for token in tokens {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            other if depth == 0 => {
                if let Some(word) = word(other) {
                    found = Some(word);
                }
            }
            _ => {}
        }
    }
    found
}

fn top_level_word_indices(tokens: &[Tok]) -> Vec<(usize, &str)> {
    let mut depth = 0i32;
    let mut found = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            other if depth == 0 => {
                if let Some(word) = word(other) {
                    found.push((index, word));
                }
            }
            _ => {}
        }
    }
    found
}

pub(super) fn last_top_level_word_position(tokens: &[Tok], expected: &str) -> Option<usize> {
    top_level_word_indices(tokens)
        .into_iter()
        .filter(|(_, word)| *word == expected)
        .map(|(index, _)| index)
        .next_back()
}

fn last_top_level_token_index(tokens: &[Tok]) -> Option<usize> {
    let mut depth = 0i32;
    let mut last = None;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::Open => {
                depth += 1;
                if depth == 1 {
                    last = Some(index);
                }
            }
            Tok::Close => {
                depth -= 1;
                if depth == 0 {
                    last = Some(index);
                }
            }
            _ if depth == 0 => last = Some(index),
            _ => {}
        }
    }
    last
}

fn query_tail_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_indices(tokens);
    let Some(&(last_word_pos, last_word)) = words.last() else {
        return None;
    };

    // `SELECT TOP n ... WITH` -> TIES.
    if last_word == "WITH"
        && words.iter().any(|(_, word)| *word == "TOP")
        && !words.iter().any(|(_, word)| {
            matches!(*word, "GROUP" | "ORDER" | "FOR" | "OPTION" | "FROM" | "WHERE")
        })
    {
        return Some("mssql-top-ties");
    }
    if last_word == "TIES"
        && words.iter().any(|(_, word)| *word == "TOP")
    {
        return Some("select");
    }

    // Set operators: UNION [ALL], INTERSECT, EXCEPT.
    if let Some(union_pos) = last_top_level_word_position(tokens, "UNION") {
        if last_word_pos == union_pos {
            return Some("mssql-set-union-tail");
        }
        let prev = words
            .iter()
            .rev()
            .find(|(_, word)| *word != "ALL")
            .map(|(_, word)| *word);
        if last_word == "ALL" && prev == Some("UNION") {
            return Some("mssql-set-select-tail");
        }
    }
    if matches!(last_word, "INTERSECT" | "EXCEPT") {
        return Some("mssql-set-select-tail");
    }

    // FOR SYSTEM_TIME <temporal option>.
    if let Some(pair) = words.windows(2).rfind(|pair| {
        pair[0].1 == "FOR" && pair[1].1 == "SYSTEM_TIME"
    }) {
        let system_time_pos = pair[1].0;
        let after: Vec<&str> = words
            .iter()
            .filter(|(index, _)| *index > system_time_pos)
            .map(|(_, word)| *word)
            .collect();
        let temporal_words = [
            "AS",
            "OF",
            "FROM",
            "TO",
            "BETWEEN",
            "AND",
            "ALL",
            "CONTAINED",
            "IN",
        ];
        {
            let tokens_after = &tokens[system_time_pos + 1..];
            if let Some(consumed) = skip_system_time_spec(tokens_after)
                && system_time_pos + 1 + consumed >= tokens.len()
            {
                return Some("mssql-from-after-source");
            }
            if after.iter().all(|word| temporal_words.contains(word)) {
                return Some(match after.last().copied() {
                    None => "mssql-system-time-modes",
                    Some("AS") => "mssql-system-time-of",
                    Some("CONTAINED") => "mssql-system-time-in",
                    Some(_) => NO_SUGGEST,
                });
            }
        }
    }

    // ORDER BY / OFFSET / FETCH tails.
    if let Some(fetch_pos) = last_top_level_word_position(tokens, "FETCH") {
        let after: Vec<&str> = words
            .iter()
            .filter(|(index, _)| *index > fetch_pos)
            .map(|(_, word)| *word)
            .collect();
        return Some(match after.as_slice() {
            [] => "mssql-fetch-keywords",
            [.., "ONLY"] => "mssql-fetch-after-only",
            [.., "ROW" | "ROWS"] => "mssql-fetch-only",
            [.., last] if last.chars().all(|c| c.is_ascii_digit()) => "mssql-fetch-row",
            _ => NO_SUGGEST,
        });
    }
    if let Some(offset_pos) = last_top_level_word_position(tokens, "OFFSET") {
        let after: Vec<&str> = words
            .iter()
            .filter(|(index, _)| *index > offset_pos)
            .map(|(_, word)| *word)
            .collect();
        return Some(match after.as_slice() {
            [.., "ROW" | "ROWS"] => "mssql-offset-after-rows",
            [.., last] if last.chars().all(|c| c.is_ascii_digit()) => "mssql-offset-row",
            _ => NO_SUGGEST,
        });
    }

    // GROUP BY WITH ROLLUP / GROUPING SETS tails.
    if let Some(group_pos) = last_top_level_word_position(tokens, "GROUP")
        && !last_top_level_word_position(tokens, "ORDER").is_some_and(|pos| pos > group_pos)
    {
        let after_group: Vec<(usize, &str)> = words
            .iter()
            .filter(|(index, _)| *index > group_pos)
            .copied()
            .collect();
        if after_group.first().map(|(_, word)| *word) == Some("BY") {
            let by_pos = after_group[0].0;
            let after_by: Vec<&str> = after_group[1..]
                .iter()
                .map(|(_, word)| *word)
                .collect();
            if !after_by.is_empty() {
                if after_by.iter().any(|word| {
                    matches!(*word, "FOR" | "XML" | "JSON" | "HAVING" | "OPTION")
                }) {
                    return None;
                }
                if matches!(last_word, "AS" | "OFFSET" | "FETCH")
                    || last_word.chars().all(|c| c.is_ascii_digit())
                {
                    // Unrelated tail.
                } else if let Some(last_token) = last_top_level_token_index(tokens) {
                    if last_token < by_pos {
                        return None;
                    }
                    if matches!(tokens.get(last_token), Some(Tok::Comma)) {
                        return None;
                    }
                    if last_word == "GROUPING" {
                        return Some("mssql-grouping-type");
                    }
                    if last_word == "WITH" {
                        return Some("mssql-group-by-with");
                    }
                    if matches!(last_word, "SETS" | "CUBE" | "ROLLUP") {
                        return Some("mssql-group-by-after");
                    }
                    return Some("mssql-group-by-tail");
                }
            }
        }
    }

    // ORDER BY expression tails.
    if let Some(order_pos) = last_top_level_word_position(tokens, "ORDER") {
        if let Some(by_pos) = last_top_level_word_position(tokens, "BY") {
            if by_pos > order_pos {
                let last_token = last_top_level_token_index(tokens)?;
                if last_token <= by_pos {
                    return None;
                }
                if matches!(tokens.get(last_token), Some(Tok::Comma)) {
                    return None;
                }
                if matches!(last_word, "ASC" | "DESC") {
                    return Some("mssql-order-by-after-direction");
                }
                return Some("mssql-order-by-tail");
            }
        }
    }
    None
}

fn for_xml_json_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_indices(tokens);
    let &(for_pos, _) = words
        .iter()
        .rev()
        .find(|(_, word)| *word == "FOR")?;
    let tail = &tokens[for_pos + 1..];
    let first = word(tail.first()?)?;
    if !matches!(first, "XML" | "JSON") {
        return None;
    }
    let is_xml = first == "XML";
    let after_kind = &tail[1..];
    if after_kind.is_empty() {
        return Some(if is_xml {
            "mssql-for-xml-modes"
        } else {
            "mssql-for-json-modes"
        });
    }
    // Require a mode keyword before treating the rest as option tail.
    let mode = word(&after_kind[0])?;
    let modes: &[&str] = if is_xml {
        &["RAW", "AUTO", "EXPLICIT", "PATH"]
    } else {
        &["AUTO", "PATH"]
    };
    if !modes.contains(&mode) {
        return Some(if is_xml {
            "mssql-for-xml-modes"
        } else {
            "mssql-for-json-modes"
        });
    }
    Some(if is_xml {
        "mssql-for-xml-options"
    } else {
        "mssql-for-json-options"
    })
}

fn select_extra_clause(tokens: &[Tok]) -> Option<&'static str> {
    if let Some(clause) = for_xml_json_clause(tokens) {
        return Some(clause);
    }
    if let Some(tail) = query_tail_clause(tokens) {
        return Some(tail);
    }
    let last = last_select_top_word(tokens)?;
    let prev = tokens
        .iter()
        .rev()
        .filter_map(|token| word(token))
        .nth(1)
        .unwrap_or("");
    if last == "FOR" && prev != "XML" && prev != "JSON" {
        return Some("mssql-for-clause");
    }
    if last == "XML" && prev == "FOR" {
        return Some("mssql-for-xml-modes");
    }
    if last == "JSON" && prev == "FOR" {
        return Some("mssql-for-json-modes");
    }
    if matches!(last, "RAW" | "AUTO" | "EXPLICIT" | "PATH") {
        let words: Vec<&str> = tokens.iter().filter_map(|token| word(token)).collect();
        let mut i = words.len();
        while i > 0 {
            i -= 1;
            if words[i] == "XML" && i > 0 && words[i - 1] == "FOR" {
                return Some("mssql-for-xml-options");
            }
            if words[i] == "JSON" && i > 0 && words[i - 1] == "FOR" {
                return Some("mssql-for-json-options");
            }
        }
        return None;
    }
    if last == "ROOT" || last == "ELEMENTS" || last == "BINARY" || last == "TYPE" {
        return None;
    }
    None
}

// ---------------------------------------------------------------------------
// Auto-trigger helpers
// ---------------------------------------------------------------------------

/// Clauses whose completion should open when the user types whitespace (the
/// previous character is typically part of a keyword/option or a closing
/// parenthesis).
pub(crate) fn opens_on_space(clause: &str) -> bool {
    matches!(
        clause,
        "mssql-table-hint-index"
            | "mssql-table-hint-index-space"
            | "mssql-table-hint-forceseek-columns"
            | "mssql-table-hint-spatial"
            | "mssql-index-after-columns"
            | "mssql-index-after-include"
            | "mssql-index-after-with"
            | "mssql-index-after-using"
            | "mssql-columnstore-columns"
            | "mssql-columnstore-after-order"
            | "mssql-index-option-onoff"
            | "mssql-index-option-compression"
            | "mssql-table-option-onoff"
            | "mssql-table-data-compression"
            | "mssql-table-durability"
            | "mssql-table-lock-escalation"
            | "mssql-table-option"
            | "mssql-system-versioning-value"
            | "mssql-system-versioning-option"
            | "mssql-lob-compaction-value"
            | "mssql-lob-compaction"
            | "mssql-bulk-datafiletype"
            | "mssql-bulk-codepage"
            | "mssql-abort-after-wait"
            | "mssql-wait-minutes"
            | "mssql-history-retention"
            | "mssql-table-after-def"
            | "mssql-table-after-with"
            | "mssql-trigger-timings"
            | "mssql-trigger-ddl-timings"
            | "mssql-trigger-events-tail"
            | "mssql-alter-index-action"
            | "mssql-alter-index-rebuild"
            | "mssql-alter-index-reorganize"
            | "mssql-alter-table-action"
            | "mssql-alter-table-add"
            | "mssql-alter-table-drop"
            | "mssql-alter-table-with"
            | "mssql-alter-table-with-check"
            | "mssql-enable-disable"
            | "mssql-view-options-tail"
            | "mssql-procedure-options-tail"
            | "mssql-function-options-tail"
            | "mssql-function-table-tail"
            | "mssql-function-after-returns"
            | "mssql-function-after-name"
            | "mssql-routine-after-name"
            | "mssql-merge-after-target"
            | "mssql-merge-source-tail"
            | "mssql-merge-when"
            | "mssql-merge-when-matched"
            | "mssql-merge-when-not"
            | "mssql-merge-when-not-matched"
            | "mssql-merge-then-keyword"
            | "mssql-merge-then-matched"
            | "mssql-merge-then-insert"
            | "mssql-merge-then-source"
            | "mssql-merge-then-actions"
            | "mssql-merge-update"
            | "mssql-merge-insert"
            | "mssql-merge-insert-default"
            | "mssql-set-option"
            | "mssql-set-on-off-value"
            | "mssql-set-statistics"
            | "mssql-set-dateformat"
            | "mssql-set-deadlock"
            | "mssql-set-language"
            | "mssql-set-isolation"
            | "mssql-set-transaction"
            | "mssql-set-transaction-isolation"
            | "mssql-set-isolation-read"
            | "mssql-set-isolation-repeatable"
            | "mssql-database-create-options"
            | "mssql-database-with"
            | "mssql-database-alter"
            | "mssql-database-set"
            | "mssql-database-recovery"
            | "mssql-database-page-verify"
            | "mssql-database-modify"
            | "mssql-database-add"
            | "mssql-database-remove"
            | "mssql-database-primary"
            | "mssql-database-log"
            | "mssql-sequence-options"
            | "mssql-sequence-no"
            | "mssql-sequence-start"
            | "mssql-sequence-increment"
            | "mssql-statistics-with"
            | "mssql-statistics-after-columns"
            | "mssql-type-after-name"
            | "mssql-type-as"
            | "mssql-user-options"
            | "mssql-user-for"
            | "mssql-user-with"
            | "mssql-schema-after-name"
            | "mssql-grant-privileges"
            | "mssql-grant-after-privilege"
            | "mssql-grant-on"
            | "mssql-grant-to"
            | "mssql-insert-after-target"
            | "mssql-update-after-target"
            | "mssql-delete-after-target"
            | "mssql-truncate-after-target"
            | "mssql-for-clause"
            | "mssql-for-xml-modes"
            | "mssql-for-json-modes"
            | "mssql-for-xml-options"
            | "mssql-for-json-options"
            | "mssql-begin-keywords"
            | "mssql-transaction-keywords"
            | "mssql-statement-start"
            | "mssql-trigger-body-start"
            | "mssql-function-as-start"
            | "mssql-declare-cursor-options"
            | "mssql-drop-index-with"
            | "mssql-index-column-sort"
            | "mssql-trigger-after-name"
            | "mssql-trigger-target"
            | "mssql-all-server"
            | "mssql-trigger-options"
            | "mssql-trigger-events"
            | "mssql-trigger-ddl-events"
            | "mssql-trigger-not"
            | "mssql-trigger-not-for"
            | "mssql-trigger-instead"
            | "mssql-alter-table-with-check-constraint"
            | "mssql-check-constraint-target"
            | "mssql-partition"
            | "mssql-partition-all"
            | "mssql-for-replication"
            | "mssql-as"
            | "mssql-execute-as"
            | "mssql-execute-as-keyword"
            | "mssql-column-options"
            | "mssql-table-def-start"
            | "mssql-constraint-kind"
            | "mssql-key-index-kind"
            | "mssql-primary-key"
            | "mssql-not-null"
            | "mssql-generated-always"
            | "mssql-generated-as"
            | "mssql-generated-row"
            | "mssql-generated-position"
            | "mssql-masked-with"
            | "mssql-encrypted-with"
            | "mssql-option-paren-start"
            | "mssql-bulk-after-table"
            | "mssql-insert-bulk-tail"
            | "mssql-partition-keyword"
            | "option"
            | "table-hint-paren"
    ) || clause.starts_with("mssql-")
}

/// Clauses that open completion right after typing `(` (the cursor is already
/// inside the parenthesis when the context is extracted).
pub(crate) fn opens_on_open_paren(clause: &str) -> bool {
    matches!(
        clause,
        "table-hint"
            | "query-hint"
            | "mssql-use-hint"
            | "mssql-index-option"
            | "mssql-index-option-set"
            | "mssql-lob-compaction"
            | "mssql-drop-index-with-option"
            | "mssql-table-option"
            | "mssql-system-versioning-option"
            | "mssql-bulk-option"
            | "mssql-create-index-columns"
            | "mssql-create-index-include-columns"
            | "mssql-index-column-sort"
            | "mssql-table-def-start"
            | "mssql-constraint-kind"
            | "mssql-data-type"
            | "mssql-routine-param-options"
            | "mssql-wait-at-low-priority-option"
            | "mssql-abort-after-wait"
            | "dbcc-with"
    ) || clause.starts_with("mssql-")
}

/// Clauses whose completion opens right after typing `=`.
pub(crate) fn opens_on_equals(clause: &str) -> bool {
    matches!(
        clause,
        "mssql-index-option-onoff"
            | "mssql-index-option-compression"
            | "mssql-table-hint-index"
            | "mssql-table-hint-spatial"
            | "where"
            | "on"
            | "having"
            | "set"
            | "mssql-table-option-onoff"
            | "mssql-table-data-compression"
            | "mssql-table-durability"
            | "mssql-table-lock-escalation"
            | "mssql-system-versioning-value"
            | "mssql-system-versioning-option"
            | "mssql-data-consistency-check-value"
            | "mssql-lob-compaction-value"
            | "mssql-abort-after-wait"
            | "mssql-bulk-datafiletype"
            | "mssql-bulk-codepage"
            | "mssql-database-containment"
            | "mssql-database-with-value"
            | "mssql-catalog-collation"
            | "query-hint-parameterization"
    )
}

/// Clauses whose completion opens right after typing `,`.
pub(crate) fn opens_on_comma(clause: &str) -> bool {
    matches!(
        clause,
        "table-hint"
            | "query-hint"
            | "mssql-use-hint"
            | "mssql-index-option"
            | "mssql-index-option-set"
            | "mssql-lob-compaction"
            | "mssql-table-option"
            | "mssql-system-versioning-option"
            | "mssql-bulk-option"
            | "mssql-wait-at-low-priority-option"
            | "mssql-create-index-columns"
            | "mssql-create-index-include-columns"
            | "mssql-table-def-start"
    ) || clause.starts_with("mssql-")
}

/// Tables used by `CREATE INDEX ... ON <table>` column completion.
pub(crate) fn index_target_table(statement: &str) -> Option<String> {
    static INDEX_TARGET_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bCREATE\s+(?:OR\s+ALTER\s+)?(?:UNIQUE\s+)?(?:(?:CLUSTERED|NONCLUSTERED)\s+)?(?:(?:COLUMNSTORE|HASH|SPATIAL|PRIMARY|XML)\s+)*(?:COLUMNSTORE\s+)?INDEX\b.*?\bON\s+([\[\]"`\w.#@]+(?:\s*\.\s*[\[\]"`\w.#@]+)*)"#,
        )
        .expect("index target regex")
    });
    let captures = INDEX_TARGET_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(
        raw.chars()
            .filter(|character| !character.is_whitespace())
            .collect(),
    )
}

/// True when `token` is the word `expected` (case-insensitive).
fn tsql_word_eq(token: &crate::tsql::Token, expected: &str) -> bool {
    token.kind == crate::tsql::TokenKind::Word && token.text.eq_ignore_ascii_case(expected)
}

fn tsql_name_token(token: &crate::tsql::Token) -> bool {
    matches!(
        token.kind,
        crate::tsql::TokenKind::Word
            | crate::tsql::TokenKind::QuotedIdentifier
            | crate::tsql::TokenKind::TempTable
    )
}

fn tsql_go_batch_line(before: &str, token: &crate::tsql::Token) -> bool {
    if !tsql_word_eq(token, "GO") {
        return false;
    }
    let line_start = before[..token.start]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let line_end = before[token.end..]
        .find('\n')
        .map(|index| token.end + index)
        .unwrap_or(before.len());
    let line = before[line_start..line_end].trim();
    let line = line.split("--").next().unwrap_or(line).trim();
    let mut parts = line.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    first.eq_ignore_ascii_case("GO")
        && parts.all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
}

fn skip_tsql_qualified_name(tokens: &[crate::tsql::Token], mut index: usize) -> Option<usize> {
    if !tokens.get(index).is_some_and(tsql_name_token) {
        return None;
    }
    index += 1;
    while tokens
        .get(index)
        .is_some_and(|token| token.kind == crate::tsql::TokenKind::Dot)
    {
        if tokens.get(index + 1).is_some_and(tsql_name_token) {
            index += 2;
        } else {
            break;
        }
    }
    Some(index)
}

fn parse_tsql_qualified_name(
    tokens: &[crate::tsql::Token],
    mut index: usize,
) -> Option<(String, usize)> {
    if !tokens.get(index).is_some_and(tsql_name_token) {
        return None;
    }
    let mut parts = vec![tokens[index].text.clone()];
    index += 1;
    while tokens
        .get(index)
        .is_some_and(|token| token.kind == crate::tsql::TokenKind::Dot)
    {
        if let Some(next) = tokens.get(index + 1).filter(|token| tsql_name_token(token)) {
            parts.push(next.text.clone());
            index += 2;
        } else {
            break;
        }
    }
    Some((parts.join("."), index))
}

/// Active DML trigger target table when `before` (text before the cursor)
/// ends inside a trigger body. The trigger header persists across
/// `;`-separated statements in the same batch and resets at `GO`.
pub(crate) fn active_trigger_target(before: &str) -> Option<String> {
    if before.len() < 7
        || !before
            .as_bytes()
            .windows(7)
            .any(|window| window.eq_ignore_ascii_case(b"trigger"))
    {
        return None;
    }
    let tokens = crate::tsql::lex_tsql(before);
    let mut active = None;
    let mut index = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        if tsql_go_batch_line(before, token) {
            active = None;
            index += 1;
            continue;
        }
        let trigger_header = if tsql_word_eq(token, "CREATE") {
            let mut next = index + 1;
            if tokens.get(next).is_some_and(|token| tsql_word_eq(token, "OR")) {
                if tokens
                    .get(next + 1)
                    .is_some_and(|token| tsql_word_eq(token, "ALTER"))
                {
                    next += 2;
                } else {
                    next = usize::MAX;
                }
            }
            if next != usize::MAX
                && tokens
                    .get(next)
                    .is_some_and(|token| tsql_word_eq(token, "TRIGGER"))
            {
                Some(next + 1)
            } else {
                None
            }
        } else if tsql_word_eq(token, "ALTER") {
            tokens
                .get(index + 1)
                .is_some_and(|token| tsql_word_eq(token, "TRIGGER"))
                .then_some(index + 2)
        } else {
            None
        };
        let Some(header_start) = trigger_header else {
            index += 1;
            continue;
        };
        let Some(after_name) = skip_tsql_qualified_name(&tokens, header_start) else {
            index += 1;
            continue;
        };
        if !tokens
            .get(after_name)
            .is_some_and(|token| tsql_word_eq(token, "ON"))
        {
            index = after_name.max(index + 1);
            continue;
        }
        let target_start = after_name + 1;
        if tokens.get(target_start).is_some_and(|token| {
            tsql_word_eq(token, "DATABASE") || tsql_word_eq(token, "ALL")
        }) {
            active = None;
            index = target_start + 1;
            continue;
        }
        let Some((target, after_target)) = parse_tsql_qualified_name(&tokens, target_start) else {
            active = None;
            index = target_start.max(index + 1);
            continue;
        };
        // Find the body-opening `AS`, skipping `WITH ... EXECUTE AS ...`.
        let mut cursor = after_target;
        let mut body_as = None;
        while cursor < tokens.len() {
            if tsql_word_eq(&tokens[cursor], "AS")
                && !(cursor > 0 && tsql_word_eq(&tokens[cursor - 1], "EXECUTE"))
            {
                body_as = Some(cursor);
                break;
            }
            if tsql_go_batch_line(before, &tokens[cursor]) {
                break;
            }
            cursor += 1;
        }
        if let Some(as_index) = body_as {
            active = Some(target);
            index = as_index + 1;
            continue;
        }
        // Trigger header is still incomplete at the cursor.
        index = cursor.max(index + 1);
    }
    active
}

/// Target table for `CREATE [OR ALTER] TRIGGER trg ON <table>`.
pub(crate) fn trigger_target_table(statement: &str) -> Option<String> {
    static TRIGGER_TARGET_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bTRIGGER\s+[\[\]"`\w.#@]+\s+ON\s+([\[\]"`\w.#@]+(?:\s*\.\s*[\[\]"`\w.#@]+)*)"#,
        )
        .expect("trigger target regex")
    });
    let captures = TRIGGER_TARGET_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(
        raw.chars()
            .filter(|character| !character.is_whitespace())
            .collect(),
    )
}

/// Target table for `UPDATE STATISTICS <table> ...`.
pub(crate) fn update_statistics_target_table(statement: &str) -> Option<String> {
    static UPDATE_STATS_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bUPDATE\s+STATISTICS\s+([\[\]"`\w.#@]+(?:\s*\.\s*[\[\]"`\w.#@]+)*)"#,
        )
        .expect("update statistics target regex")
    });
    let captures = UPDATE_STATS_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(
        raw.chars()
            .filter(|character| !character.is_whitespace())
            .collect(),
    )
}

/// Target table for `INSERT [TOP (n)] [INTO] <table> ...`.
pub(crate) fn insert_target_table(statement: &str) -> Option<String> {
    static INSERT_TARGET_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bINSERT\s+(?:TOP\s*\([^)]*\)\s*(?:PERCENT\s*)?)?(?:INTO\s+)?([\[\]"`\w.#@]+(?:\s*\.\s*[\[\]"`\w.#@]+)*)"#,
        )
        .expect("insert target regex")
    });
    let captures = INSERT_TARGET_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(
        raw.chars()
            .filter(|character| !character.is_whitespace())
            .collect(),
    )
}

/// For `CREATE STATISTICS ... ON <table>`.
pub(crate) fn statistics_target_table(statement: &str) -> Option<String> {
    static STATS_TARGET_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bCREATE\s+STATISTICS\b.*?\bON\s+([\[\]"`\w.#@]+(?:\s*\.\s*[\[\]"`\w.#@]+)*)"#,
        )
        .expect("statistics target regex")
    });
    let captures = STATS_TARGET_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(
        raw.chars()
            .filter(|character| !character.is_whitespace())
            .collect(),
    )
}

/// Extract columns declared in the current CREATE TABLE / CREATE TYPE AS TABLE
/// definition so constraint column lists can be completed before the table
/// exists in the catalog.
pub(crate) fn table_definition_columns(statement: &str) -> Vec<String> {
    let tokens = crate::tsql::lex_tsql(statement);
    let mut seen_table = false;
    let mut open_index = None;
    let mut depth = 0i32;
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            crate::tsql::TokenKind::Word => {
                if token
                    .text
                    .eq_ignore_ascii_case("TABLE")
                    && depth == 0
                {
                    seen_table = true;
                }
            }
            crate::tsql::TokenKind::OpenParen if seen_table && depth == 0 => {
                open_index = Some(index);
                break;
            }
            crate::tsql::TokenKind::OpenParen => depth += 1,
            crate::tsql::TokenKind::CloseParen => depth -= 1,
            _ => {}
        }
    }
    let Some(open_index) = open_index else {
        return Vec::new();
    };
    let mut columns = Vec::new();
    let mut depth = 0i32;
    let mut segment_start = true;
    let constraint_words = [
        "CONSTRAINT",
        "PRIMARY",
        "UNIQUE",
        "FOREIGN",
        "CHECK",
        "DEFAULT",
        "PERIOD",
        "INDEX",
    ];
    for token in &tokens[open_index + 1..] {
        match token.kind {
            crate::tsql::TokenKind::OpenParen => depth += 1,
            crate::tsql::TokenKind::CloseParen => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            crate::tsql::TokenKind::Comma if depth == 0 => {
                segment_start = true;
            }
            crate::tsql::TokenKind::Word | crate::tsql::TokenKind::QuotedIdentifier
                if depth == 0 && segment_start =>
            {
                segment_start = false;
                let name = token.text.clone();
                let upper = name.to_ascii_uppercase();
                if !constraint_words.contains(&upper.as_str()) {
                    columns.push(name);
                }
            }
            _ if depth == 0 => {
                segment_start = false;
            }
            _ => {}
        }
    }
    columns
}

/// Table name after `REFERENCES` for foreign-key column completion.
pub(crate) fn referenced_table(statement: &str) -> Option<String> {
    static REFERENCES_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bREFERENCES\s+([\[\]"`\w.#@]+(?:\s*\.\s*[\[\]"`\w.#@]+)*)"#,
        )
        .expect("references regex")
    });
    let captures = REFERENCES_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(
        raw.chars()
            .filter(|character| !character.is_whitespace())
            .collect(),
    )
}

/// Target table for `BULK INSERT <table> ...`.
pub(crate) fn bulk_target_table(statement: &str) -> Option<String> {
    static BULK_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\b(?:BULK\s+INSERT|INSERT\s+BULK)\s+([\[\]"`\w.#@]+(?:\s*\.\s*[\[\]"`\w.#@]+)*)"#,
        )
        .expect("bulk insert regex")
    });
    let captures = BULK_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(
        raw.chars()
            .filter(|character| !character.is_whitespace())
            .collect(),
    )
}
