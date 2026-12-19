use std::sync::LazyLock;

use regex::Regex;

use super::*;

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

fn top_level_clause(tokens: &[Tok]) -> Option<&'static str> {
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
    let mut depth = 0i32;
    while index < rest.len() {
        match &rest[index] {
            Tok::Other('\'') | Tok::Other('"') => {
                // Consume to the matching closing quote; SQL escapes use ''.
                index += 1;
                if matches!(rest.get(index), Some(Tok::Other('\'')) | Some(Tok::Other('"'))) {
                    index += 1;
                    continue;
                }
                if depth == 0 {
                    return Some(index);
                }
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

// --- CREATE / ALTER / DROP ------------------------------------------------

fn create_clause(tokens: &[Tok]) -> Option<&'static str> {
    if let Some((object, position)) = create_object_word(tokens) {
        return match object {
            "TABLE" => create_table_clause(tokens, position),
            "VIEW" => view_clause(tokens, position),
            "INDEX" => create_index_clause(tokens, position),
            "PROCEDURE" | "PROC" => procedure_clause(tokens, position),
            "FUNCTION" => function_clause(tokens, position),
            "TRIGGER" => trigger_clause(tokens, position),
            "DATABASE" => database_create_clause(tokens, position),
            "SCHEMA" => schema_clause(tokens, position),
            "USER" => user_clause(tokens, position),
            "SEQUENCE" => sequence_clause(tokens, position),
            "STATISTICS" => statistics_clause(tokens, position),
            "TYPE" => type_clause(tokens, position),
            "SYNONYM" => synonym_clause(tokens, position),
            "LOGIN" => login_clause(tokens, position),
            "ROLE" => role_clause(tokens, position),
            "PARTITION" => partition_clause(tokens, position),
            "RULE" | "DEFAULT" => rule_default_clause(tokens, position),
            "ASSEMBLY" => assembly_clause(tokens, position),
            "AGGREGATE" => aggregate_clause(tokens, position),
            "ENDPOINT" | "CREDENTIAL" => Some(NO_SUGGEST),
            _ => None,
        };
    }
    create_modifier_tail(tokens)
}

fn create_modifier_tail(tokens: &[Tok]) -> Option<&'static str> {
    let last = last_word(tokens)?;
    match last {
        "OR" => Some("mssql-create-alter"),
        "UNIQUE" => Some("mssql-create-unique-tw"),
        "CLUSTERED" => Some("mssql-create-clustered-tw"),
        "NONCLUSTERED" => Some("mssql-create-nonclustered-tw"),
        "COLUMNSTORE" | "HASH" | "XML" | "SPATIAL" => Some("mssql-create-order-tw"),
        "PRIMARY" => Some("mssql-create-primary-tw"),
        "ALTER" if tokens.len() == 3 && is_word(&tokens[1], "OR") => {
            Some("mssql-create-or-alter-objects")
        }
        _ => {
            if tokens.len() == 1 {
                Some("mssql-create-object-keywords")
            } else if tokens[1..]
                .iter()
                .all(|token| word(token).is_some_and(is_create_modifier))
            {
                Some("mssql-create-object-keywords")
            } else {
                None
            }
        }
    }
}

fn alter_clause(tokens: &[Tok]) -> Option<&'static str> {
    let position = alter_object_position(tokens)?;
    let object = object_word_at(tokens, position)?;
    match object {
        "TABLE" => alter_table_clause(tokens, position),
        "INDEX" => alter_index_clause(tokens, position),
        "VIEW" => view_clause(tokens, position),
        "PROCEDURE" | "PROC" => procedure_clause(tokens, position),
        "FUNCTION" => function_clause(tokens, position),
        "TRIGGER" => trigger_clause(tokens, position),
        "DATABASE" => database_alter_clause(tokens, position),
        _ => None,
    }
}

fn drop_clause(tokens: &[Tok]) -> Option<&'static str> {
    if let Some(index_pos) = find_word(tokens, "INDEX")
        && index_pos == 1
    {
        return Some(drop_index_clause(tokens, index_pos));
    }
    if tokens.get(1).is_some_and(|token| is_word(token, "STATISTICS")) {
        return Some(if tokens.len() <= 2 {
            "mssql-drop-statistics-name"
        } else {
            NO_SUGGEST
        });
    }
    if tokens.get(1).is_some_and(|token| is_word(token, "TRIGGER")) {
        if tokens.len() <= 2 {
            return Some("mssql-trigger-drop-name");
        }
        if is_word(&tokens[2], "IF") && tokens.len() == 3 {
            return Some("mssql-exists");
        }
        if is_word(&tokens[2], "IF") && tokens.get(3).is_some_and(|token| is_word(token, "EXISTS")) && tokens.len() == 4 {
            return Some("mssql-trigger-drop-name");
        }
        return Some(NO_SUGGEST);
    }
    let object = word(tokens.get(1)?)?;
    let name_clause = match object {
        "TABLE" => "drop-table-name",
        "VIEW" => "drop-view-name",
        "PROCEDURE" | "PROC" => "drop-procedure-name",
        "FUNCTION" => "drop-function-name",
        "SCHEMA" => "mssql-schema-name",
        "DATABASE" => "mssql-database-name",
        "USER" => "mssql-drop-user-name",
        "ROLE" => "mssql-drop-role-name",
        "LOGIN" => "mssql-drop-login-name",
        "TYPE" => "mssql-drop-type-name",
        "SEQUENCE" => "mssql-drop-sequence-name",
        "SYNONYM" => "mssql-drop-synonym-name",
        "ASSEMBLY" => "mssql-drop-assembly-name",
        "ENDPOINT" => NO_SUGGEST,
        _ => return None,
    };
    let rest = &tokens[2..];
    if rest.is_empty() {
        return Some(name_clause);
    }
    if is_word(&rest[0], "IF") {
        if rest.len() == 1 {
            return Some("mssql-exists");
        }
        if is_word(&rest[1], "EXISTS") {
            if rest.len() == 2 {
                return Some(name_clause);
            }
            return Some(NO_SUGGEST);
        }
        return Some(NO_SUGGEST);
    }
    if matches!(rest.last(), Some(Tok::Comma)) {
        return Some(name_clause);
    }
    Some(name_clause)
}

fn drop_index_clause(tokens: &[Tok], object_pos: usize) -> &'static str {
    let mut i = object_pos + 1;
    if i >= tokens.len() {
        return "mssql-drop-index-name";
    }
    if is_word(&tokens[i], "IF") {
        i += 1;
        if i >= tokens.len() {
            return "mssql-exists";
        }
        if !is_word(&tokens[i], "EXISTS") {
            return NO_SUGGEST;
        }
        i += 1;
        if i >= tokens.len() {
            return "mssql-drop-index-name";
        }
    }
    let name_end = match skip_identifier(tokens, i) {
        Some(end) => end,
        None => return NO_SUGGEST,
    };
    let qualified = tokens[i..name_end]
        .iter()
        .any(|token| matches!(token, Tok::Dot));
    if name_end >= tokens.len() {
        if qualified {
            return NO_SUGGEST;
        }
        return "mssql-drop-index-name";
    }
    if is_word(&tokens[name_end], "ON") {
        let table_start = name_end + 1;
        if table_start >= tokens.len() {
            return "mssql-table-name";
        }
        let table_end = match skip_identifier(tokens, table_start) {
            Some(end) => end,
            None => return "mssql-table-name",
        };
        if table_end >= tokens.len() {
            return "mssql-drop-index-with";
        }
        if is_word(&tokens[table_end], "WITH") {
            if matches!(tokens.get(table_end + 1), Some(Tok::Open)) {
                return NO_SUGGEST;
            }
            return "mssql-option-paren-start";
        }
        return NO_SUGGEST;
    }
    NO_SUGGEST
}

fn truncate_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("truncate");
    }
    if is_word(&tokens[1], "TABLE") {
        let table_start = 2;
        if table_start >= tokens.len() {
            return Some("drop-table-name");
        }
        let table_end = skip_identifier(tokens, table_start)?;
        if table_end >= tokens.len() {
            return Some("mssql-truncate-after-target");
        }
        if is_word(&tokens[table_end], "WITH") {
            if matches!(tokens.get(table_end + 1), Some(Tok::Open)) {
                return Some(NO_SUGGEST);
            }
            return Some("mssql-option-paren-start");
        }
        return Some(NO_SUGGEST);
    }
    None
}

// --- CREATE TABLE --------------------------------------------

fn create_table_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-table-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-wait-paren");
    }
    let mut i = name_end;
    if matches!(tokens.get(i), Some(Tok::Open)) {
        i = skip_closed_group(tokens, i)?;
        if i >= tokens.len() {
            return Some("mssql-table-after-def");
        }
    }
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Open => {
                i = skip_closed_group(tokens, i)?;
            }
            Tok::Word(word) => match word.as_str() {
                "WITH" => {
                    if matches!(tokens.get(i + 1), Some(Tok::Open)) {
                        i = skip_closed_group(tokens, i + 1)?;
                        if i >= tokens.len() {
                            return Some("mssql-table-after-with");
                        }
                        continue;
                    }
                    if i + 1 >= tokens.len() {
                        return Some("mssql-option-paren-start");
                    }
                    i += 1;
                }
                "ON" | "TEXTIMAGE_ON" | "FILESTREAM_ON" => {
                    let keyword = word.clone();
                    i += 1;
                    let mut consumed_target = false;
                    if let Some(end) = skip_identifier(tokens, i) {
                        i = end;
                        consumed_target = true;
                    }
                    if matches!(tokens.get(i), Some(Tok::Open)) {
                        i = skip_closed_group(tokens, i)?;
                        consumed_target = true;
                    }
                    if i >= tokens.len() {
                        if !consumed_target {
                            return Some("mssql-storage-target");
                        }
                        return Some(match keyword.as_str() {
                            "ON" => "mssql-table-after-on",
                            "TEXTIMAGE_ON" => "mssql-table-after-textimage",
                            _ => NO_SUGGEST,
                        });
                    }
                }
                _ => i += 1,
            },
            _ => i += 1,
        }
    }
    None
}

// --- Views ----------------------------------------------------------------

fn view_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-view-name");
    }
    let mut i = skip_identifier(tokens, name_start)?;
    if i >= tokens.len() {
        return Some("mssql-view-after-name");
    }
    if matches!(tokens.get(i), Some(Tok::Open)) {
        i = skip_closed_group(tokens, i)?;
        if i >= tokens.len() {
            return Some("mssql-view-after-name");
        }
    }
    if is_word(&tokens[i], "WITH") {
        i += 1;
        if i >= tokens.len() {
            return Some("mssql-view-options");
        }
        let mut last_word_seen = None;
        while i < tokens.len() {
            if is_word(&tokens[i], "AS") {
                break;
            }
            if matches!(tokens.get(i), Some(Tok::Comma)) {
                if i + 1 >= tokens.len() {
                    return Some("mssql-view-options-tail");
                }
                i += 1;
                continue;
            }
            if let Some(word) = word(&tokens[i]) {
                last_word_seen = Some(word);
            }
            i += 1;
        }
        if i >= tokens.len() {
            return Some(match last_word_seen {
                Some(word) if matches!(word, "ENCRYPTION" | "SCHEMABINDING" | "VIEW_METADATA") => {
                    "mssql-view-options-tail"
                }
                Some("WITH") | None => "mssql-view-options",
                _ => "mssql-view-options-tail",
            });
        }
    }
    if is_word(&tokens[i], "AS") {
        let after = &tokens[i + 1..];
        if after.is_empty() {
            return Some("create-view-as");
        }
        if after.iter().any(|token| {
            word(token).is_some_and(|word| {
                matches!(word, "SELECT" | "WITH" | "INSERT" | "UPDATE" | "DELETE")
            })
        }) {
            let last = last_word(tokens).unwrap_or("");
            if last == "WITH" {
                return Some("mssql-view-check");
            }
            if last == "CHECK" {
                return Some("mssql-view-check-option");
            }
            if last == "OPTION" {
                return Some(NO_SUGGEST);
            }
            return None;
        }
        return Some("create-view-as");
    }
    Some("mssql-view-after-name")
}

// --- Indexes --------------------------------------------------------------

fn create_index_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-index-name");
    }
    if !matches!(tokens[name_start], Tok::Word(_)) {
        return Some(NO_SUGGEST);
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("create-index-after-name");
    }
    if !is_word(&tokens[name_end], "ON") {
        return Some(NO_SUGGEST);
    }
    let target_start = name_end + 1;
    if target_start >= tokens.len() {
        return Some("create-index-on");
    }
    let target_end = skip_identifier(tokens, target_start)?;
    if target_end >= tokens.len() {
        if is_columnstore_index(tokens, object_pos) {
            return Some("mssql-columnstore-columns");
        }
        return Some("mssql-index-columns-start");
    }
    index_tail_clause(
        tokens,
        target_end,
        is_columnstore_index(tokens, object_pos),
        is_xml_index(tokens, object_pos),
        is_spatial_index(tokens, object_pos),
    )
}

fn find_after_where_terminator(tokens: &[Tok], start: usize) -> Option<usize> {
    let mut depth = 0i32;
    for index in start..tokens.len() {
        match &tokens[index] {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Word(word) if depth == 0 => {
                if word == "WITH" {
                    let next = tokens.get(index + 1);
                    if matches!(next, Some(Tok::Open)) || next.is_none() {
                        return Some(index);
                    }
                } else if word == "FILESTREAM_ON" {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn using_clause(tokens: &[Tok], using_pos: usize, is_xml: bool, is_spatial: bool) -> &'static str {
    let after = &tokens[using_pos + 1..];
    if is_spatial {
        if after.is_empty() {
            return "mssql-index-using-grid";
        }
        if after.len() == 1 {
            return "mssql-index-after-using";
        }
        return NO_SUGGEST;
    }
    if is_xml {
        if after.is_empty() {
            return "mssql-xml-index-using";
        }
        if is_word(&after[0], "XML") {
            if after.len() == 1 {
                return "mssql-xml-index-index";
            }
            if after.len() == 2 && is_word(&after[1], "INDEX") {
                return "mssql-xml-index-base-name";
            }
            let mut i = 2usize;
            if let Some(end) = skip_identifier(after, i) {
                i = end;
            } else {
                return NO_SUGGEST;
            }
            if i >= after.len() {
                return "mssql-xml-index-for";
            }
            if is_word(&after[i], "FOR") {
                if i + 1 >= after.len() {
                    return "mssql-xml-index-for-target";
                }
                return "mssql-index-after-using";
            }
            return NO_SUGGEST;
        }
        return NO_SUGGEST;
    }
    NO_SUGGEST
}

fn index_tail_clause(
    tokens: &[Tok],
    mut i: usize,
    is_columnstore: bool,
    is_xml: bool,
    is_spatial: bool,
) -> Option<&'static str> {
    let mut after_columns = false;
    let mut after_include = false;
    if matches!(tokens.get(i), Some(Tok::Open)) {
        i = skip_closed_group(tokens, i)?;
        after_columns = true;
        if i >= tokens.len() {
            return Some("mssql-index-after-columns");
        }
    }
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Open => {
                i = skip_closed_group(tokens, i)?;
            }
            Tok::Word(word) => match word.as_str() {
                "INCLUDE" => {
                    if matches!(tokens.get(i + 1), Some(Tok::Open)) {
                        i = skip_closed_group(tokens, i + 1)?;
                        after_include = true;
                        if i >= tokens.len() {
                            return Some("mssql-index-after-include");
                        }
                        continue;
                    }
                    return Some("mssql-index-include-start");
                }
                "ORDER" if is_columnstore => {
                    if matches!(tokens.get(i + 1), Some(Tok::Open)) {
                        i = skip_closed_group(tokens, i + 1)?;
                        if i >= tokens.len() {
                            return Some("mssql-columnstore-after-order");
                        }
                        continue;
                    }
                    return Some("mssql-index-order-start");
                }
                "WHERE" => match find_after_where_terminator(tokens, i + 1) {
                    Some(next) => {
                        i = next;
                        continue;
                    }
                    None => return Some("where"),
                },
                "WITH" => {
                    if matches!(tokens.get(i + 1), Some(Tok::Open)) {
                        i = skip_closed_group(tokens, i + 1)?;
                        if i >= tokens.len() {
                            return Some("mssql-index-after-with");
                        }
                        continue;
                    }
                    if i + 1 >= tokens.len() {
                        return Some("mssql-option-paren-start");
                    }
                    i += 1;
                }
                "USING" => return Some(using_clause(tokens, i, is_xml, is_spatial)),
                "FOR" if is_xml => {
                    let after = &tokens[i + 1..];
                    if after.is_empty() {
                        return Some("mssql-xml-index-for-target");
                    }
                    return Some("mssql-index-after-using");
                }
                "ON" | "FILESTREAM_ON" => {
                    let keyword = word.clone();
                    i += 1;
                    let mut consumed_target = false;
                    if i < tokens.len() {
                        if matches!(tokens.get(i), Some(Tok::Open)) {
                            i = skip_closed_group(tokens, i)?;
                            consumed_target = true;
                        } else if let Some(end) = skip_identifier(tokens, i) {
                            i = end;
                            consumed_target = true;
                        } else {
                            i += 1;
                        }
                        if matches!(tokens.get(i), Some(Tok::Open)) {
                            i = skip_closed_group(tokens, i)?;
                        }
                    }
                    if i >= tokens.len() {
                        if consumed_target && keyword == "ON" {
                            return Some("mssql-index-after-on");
                        }
                        return Some("mssql-storage-target");
                    }
                }
                _ => i += 1,
            },
            _ => i += 1,
        }
    }
    if after_include {
        Some("mssql-index-after-include")
    } else if after_columns {
        Some("mssql-index-after-columns")
    } else {
        None
    }
}

fn alter_index_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("mssql-alter-index-name");
    }
    let name_end = if is_word(&tokens[name_start], "ALL") {
        name_start + 1
    } else {
        skip_identifier(tokens, name_start)?
    };
    if name_end >= tokens.len() || !is_word(&tokens[name_end], "ON") {
        return Some("mssql-alter-index-on");
    }
    let table_start = name_end + 1;
    if table_start >= tokens.len() {
        return Some("mssql-table-name");
    }
    let table_end = skip_identifier(tokens, table_start)?;
    if table_end >= tokens.len() {
        return Some("mssql-alter-index-action");
    }
    let action = word(&tokens[table_end])?;
    let after = &tokens[table_end + 1..];
    match action {
        "REBUILD" => {
            if after.is_empty() {
                return Some("mssql-alter-index-rebuild");
            }
            if is_word(&after[0], "PARTITION") {
                if after.len() == 1 {
                    return Some("mssql-partition-all");
                }
                if matches!(after.get(1), Some(Tok::Eq)) {
                    return Some(if after.len() <= 2 {
                        "mssql-partition-all"
                    } else {
                        "mssql-alter-index-rebuild"
                    });
                }
            }
            if is_word(&after[0], "WITH") {
                if matches!(after.get(1), Some(Tok::Open)) {
                    return Some(NO_SUGGEST);
                }
                return Some("mssql-option-paren-start");
            }
            Some(NO_SUGGEST)
        }
        "REORGANIZE" => {
            if after.is_empty() {
                return Some("mssql-alter-index-reorganize");
            }
            if is_word(&after[0], "PARTITION") {
                let rest = &after[1..];
                if rest.is_empty() || matches!(rest.last(), Some(Tok::Eq)) {
                    return Some("mssql-partition-all");
                }
                return Some("mssql-alter-index-reorganize-after");
            }
            if is_word(&after[0], "WITH") {
                if matches!(after.get(1), Some(Tok::Open)) {
                    return Some(NO_SUGGEST);
                }
                return Some("mssql-option-paren-start");
            }
            Some(NO_SUGGEST)
        }
        "SET" | "ENABLE" => {
            if after.is_empty() {
                Some("mssql-option-paren-start")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "DISABLE" | "RESUME" | "PAUSE" | "ABORT" => None,
        _ => Some("mssql-alter-index-action"),
    }
}

// --- Procedures / functions ----------------------------------------------

fn has_statement_start(tokens: &[Tok]) -> bool {
    tokens.iter().any(|token| {
        word(token).is_some_and(|word| {
            matches!(
                word,
                "SELECT"
                    | "WITH"
                    | "INSERT"
                    | "UPDATE"
                    | "DELETE"
                    | "MERGE"
                    | "SET"
                    | "DECLARE"
                    | "IF"
                    | "WHILE"
                    | "BEGIN"
                    | "RETURN"
                    | "EXEC"
                    | "EXECUTE"
                    | "PRINT"
                    | "RAISERROR"
                    | "THROW"
                    | "WAITFOR"
                    | "TRUNCATE"
                    | "CREATE"
                    | "ALTER"
                    | "DROP"
                    | "GRANT"
                    | "DENY"
                    | "REVOKE"
                    | "COMMIT"
                    | "ROLLBACK"
                    | "SAVE"
                    | "DBCC"
                    | "BACKUP"
                    | "RESTORE"
            )
        })
    })
}

fn parse_routine_head(tokens: &[Tok], object_pos: usize) -> Option<usize> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return None;
    }
    let mut i = skip_identifier(tokens, name_start)?;
    if matches!(tokens.get(i), Some(Tok::Open)) {
        i = skip_closed_group(tokens, i)?;
    }
    Some(i)
}

fn procedure_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-routine-name");
    }
    let after_name = parse_routine_head(tokens, object_pos)?;
    if after_name >= tokens.len() {
        return Some("mssql-routine-after-name");
    }
    let tail = &tokens[after_name..];
    if is_word(&tail[0], "FOR") {
        if tail.len() == 1 {
            return Some("mssql-for-replication");
        }
        if is_word(&tail[1], "REPLICATION") {
            if tail.len() == 2 {
                return Some("mssql-as");
            }
            if is_word(&tail[2], "AS") {
                return procedure_body_clause(&tail[3..]);
            }
        }
        return Some(NO_SUGGEST);
    }
    if is_word(&tail[0], "WITH") {
        return with_options_clause(
            &tail[1..],
            true,
            "mssql-procedure-options",
            "mssql-procedure-options-tail",
        );
    }
    if is_word(&tail[0], "AS") {
        return procedure_body_clause(&tail[1..]);
    }
    if word(&tail[0]).is_some_and(|name| name.starts_with('@')) {
        return routine_top_level_params(tail);
    }
    Some(NO_SUGGEST)
}

fn routine_top_level_params(tail: &[Tok]) -> Option<&'static str> {
    let mut i = 0usize;
    loop {
        if i >= tail.len() {
            return Some("mssql-routine-param-tail");
        }
        let current = word(&tail[i])?;
        if current == "FOR" {
            return Some(if i + 1 >= tail.len() {
                "mssql-for-replication"
            } else {
                NO_SUGGEST
            });
        }
        if current == "WITH" {
            return with_options_clause(
                &tail[i + 1..],
                true,
                "mssql-procedure-options",
                "mssql-procedure-options-tail",
            );
        }
        if current == "AS" {
            return procedure_body_clause(&tail[i + 1..]);
        }
        if !current.starts_with('@') {
            return Some(NO_SUGGEST);
        }
        i += 1;
        if i >= tail.len() {
            return Some("mssql-data-type");
        }
        if is_word(&tail[i], "AS") {
            i += 1;
            if i >= tail.len() {
                return Some("mssql-data-type");
            }
        }
        let Some(type_end) = skip_identifier(tail, i) else {
            return Some("mssql-data-type");
        };
        i = type_end;
        if matches!(tail.get(i), Some(Tok::Open)) {
            i = skip_closed_group(tail, i)?;
        }
        if i >= tail.len() {
            return Some("mssql-routine-param-tail");
        }
        while i < tail.len()
            && !matches!(tail[i], Tok::Comma)
            && !matches!(word(&tail[i]), Some("AS" | "WITH" | "FOR"))
        {
            i += 1;
        }
        if i >= tail.len() {
            return Some("mssql-routine-param-tail");
        }
        if matches!(tail[i], Tok::Comma) {
            i += 1;
            if i >= tail.len() {
                return Some(NO_SUGGEST);
            }
            continue;
        }
    }
}

fn procedure_body_clause(after_as: &[Tok]) -> Option<&'static str> {
    if last_word(after_as) == Some("RETURN") {
        return Some("mssql-expression");
    }
    if after_as.is_empty() {
        return Some("mssql-statement-start");
    }
    if after_as.len() == 1
        && last_word(after_as).is_some_and(|last| matches!(last, "BEGIN" | "TRY"))
    {
        return Some("mssql-statement-start");
    }
    if has_statement_start(after_as) {
        None
    } else {
        Some("mssql-statement-start")
    }
}

fn with_options_clause(
    after_with: &[Tok],
    is_procedure: bool,
    options_clause: &'static str,
    tail_clause: &'static str,
) -> Option<&'static str> {
    if after_with.is_empty() || matches!(after_with.last(), Some(Tok::Comma)) {
        return Some(options_clause);
    }
    // Find a body-level `AS` (not the `AS` of `EXECUTE AS`).
    let mut depth = 0i32;
    for (index, token) in after_with.iter().enumerate() {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Word(word) if depth == 0 && word == "AS" => {
                let is_execute_as = index >= 1 && is_word(&after_with[index - 1], "EXECUTE");
                if !is_execute_as {
                    let body = &after_with[index + 1..];
                    return if is_procedure {
                        procedure_body_clause(body)
                    } else {
                        function_body_clause(body)
                    };
                }
            }
            _ => {}
        }
    }
    let words: Vec<&str> = after_with.iter().filter_map(|token| word(token)).collect();
    let last = words.last().copied().unwrap_or("");
    if last == "EXECUTE" {
        return Some("mssql-execute-as-keyword");
    }
    if words.len() >= 2 && words[words.len() - 2] == "EXECUTE" && last == "AS" {
        return Some("mssql-execute-as");
    }
    if last == "ON" && words.len() >= 2 && matches!(words[words.len() - 2], "NULL" | "CALLED") {
        return Some("mssql-function-null-on");
    }
    if matches!(last, "CALLER" | "SELF" | "OWNER") {
        return Some(tail_clause);
    }
    if matches!(last, "RECOMPILE" | "ENCRYPTION" | "SCHEMABINDING") {
        return Some(tail_clause);
    }
    if matches!(last, "INPUT" | "NULL") {
        return Some(tail_clause);
    }
    Some(options_clause)
}

fn function_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-routine-name");
    }
    let after_name = parse_routine_head(tokens, object_pos)?;
    if after_name >= tokens.len() {
        return Some("mssql-function-after-name");
    }
    let tail = &tokens[after_name..];
    if !is_word(&tail[0], "RETURNS") {
        return Some("mssql-function-after-name");
    }
    let after_returns = &tail[1..];
    if after_returns.is_empty() {
        return Some("mssql-function-returns");
    }
    if is_word(&after_returns[0], "TABLE") {
        return function_returns_tail(&after_returns[1..], true);
    }
    if matches!(after_returns[0], Tok::Word(_))
        && after_returns
            .get(1)
            .is_some_and(|token| is_word(token, "TABLE"))
    {
        if matches!(after_returns.get(2), Some(Tok::Open))
            && let Some(end) = skip_closed_group(after_returns, 2)
        {
            return function_returns_tail(&after_returns[end..], true);
        }
        return Some(NO_SUGGEST);
    }
    let mut i = 1usize;
    if matches!(after_returns.get(i), Some(Tok::Open)) {
        i = skip_closed_group(after_returns, i)?;
    }
    if i >= after_returns.len() {
        return Some("mssql-function-after-returns");
    }
    function_returns_tail(&after_returns[i..], false)
}

fn function_returns_tail(tail: &[Tok], table_valued: bool) -> Option<&'static str> {
    if tail.is_empty() {
        return Some(if table_valued {
            "mssql-function-table-tail"
        } else {
            "mssql-function-after-returns"
        });
    }
    if is_word(&tail[0], "WITH") {
        return with_options_clause(
            &tail[1..],
            false,
            "mssql-function-options",
            "mssql-function-options-tail",
        );
    }
    if is_word(&tail[0], "AS") {
        if table_valued && tail.len() == 1 {
            return Some("mssql-function-table-return");
        }
        return function_body_clause(&tail[1..]);
    }
    Some(NO_SUGGEST)
}

fn function_body_clause(after_as: &[Tok]) -> Option<&'static str> {
    if last_word(after_as) == Some("RETURN") {
        return Some("mssql-expression");
    }
    if after_as.is_empty() {
        return Some("mssql-function-as-start");
    }
    if after_as.len() == 1
        && last_word(after_as).is_some_and(|last| matches!(last, "BEGIN" | "RETURN"))
    {
        return Some("mssql-statement-start");
    }
    if has_statement_start(after_as) {
        None
    } else {
        Some("mssql-function-as-start")
    }
}

// --- Triggers -------------------------------------------------------------

fn trigger_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-trigger-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() || !is_word(&tokens[name_end], "ON") {
        return Some("mssql-trigger-after-name");
    }
    let target_start = name_end + 1;
    if target_start >= tokens.len() {
        return Some("mssql-trigger-target");
    }
    let ddl_trigger;
    let target_end;
    if is_word(&tokens[target_start], "DATABASE") {
        ddl_trigger = true;
        target_end = target_start + 1;
    } else if is_word(&tokens[target_start], "ALL") {
        if tokens.get(target_start + 1).is_none() {
            return Some("mssql-all-server");
        }
        if is_word(&tokens[target_start + 1], "SERVER") {
            ddl_trigger = true;
            target_end = target_start + 2;
        } else {
            return Some("mssql-all-server");
        }
    } else {
        let Some(end) = skip_identifier(tokens, target_start) else {
            return Some("mssql-trigger-target");
        };
        if end >= tokens.len() {
            return Some("mssql-trigger-timings");
        }
        return trigger_tail_clause(tokens, end, false);
    }
    if target_end >= tokens.len() {
        return Some(if ddl_trigger {
            "mssql-trigger-ddl-timings"
        } else {
            "mssql-trigger-timings"
        });
    }
    trigger_tail_clause(tokens, target_end, ddl_trigger)
}

fn trigger_tail_clause(
    tokens: &[Tok],
    target_end: usize,
    ddl_trigger: bool,
) -> Option<&'static str> {
    let tail = &tokens[target_end..];
    if tail.is_empty() {
        return Some("mssql-trigger-timings");
    }
    if is_word(&tail[0], "WITH") {
        let after_with = &tail[1..];
        if after_with.is_empty() || matches!(after_with.last(), Some(Tok::Comma)) {
            return Some("mssql-trigger-options");
        }
        let mut depth = 0i32;
        for (index, token) in after_with.iter().enumerate() {
            match token {
                Tok::Open => depth += 1,
                Tok::Close => depth -= 1,
                Tok::Word(word) if depth == 0 && word == "AS" => {
                    let is_execute_as = index >= 1 && is_word(&after_with[index - 1], "EXECUTE");
                    if !is_execute_as {
                        return trigger_body_clause(&after_with[index + 1..]);
                    }
                }
                _ => {}
            }
        }
        let words: Vec<&str> = after_with.iter().filter_map(|token| word(token)).collect();
        let last = words.last().copied().unwrap_or("");
        if last == "EXECUTE" {
            return Some("mssql-execute-as-keyword");
        }
        if words.len() >= 2 && words[words.len() - 2] == "EXECUTE" && last == "AS" {
            return Some("mssql-execute-as");
        }
        if matches!(last, "CALLER" | "SELF" | "OWNER" | "ENCRYPTION") {
            return Some("mssql-trigger-timings");
        }
        return Some("mssql-trigger-options");
    }
    let mut timing_pos = None;
    for (index, token) in tail.iter().enumerate() {
        if word(token).is_some_and(|word| matches!(word, "FOR" | "AFTER" | "INSTEAD")) {
            timing_pos = Some(index);
            break;
        }
    }
    let Some(tpos) = timing_pos else {
        if is_word(&tail[0], "NOT") {
            return Some("mssql-trigger-not");
        }
        return Some("mssql-trigger-timings");
    };
    let mut i = tpos + 1;
    if is_word(&tail[tpos], "INSTEAD") {
        if i >= tail.len() {
            return Some("mssql-trigger-instead");
        }
        if is_word(&tail[i], "OF") {
            i += 1;
        }
    }
    let events = &tail[i..];
    if let Some(as_pos) = top_level_word_position(events, "AS") {
        return trigger_body_clause(&events[as_pos + 1..]);
    }
    if events.is_empty() || matches!(events.last(), Some(Tok::Comma)) {
        return Some(if ddl_trigger {
            "mssql-trigger-ddl-events"
        } else {
            "mssql-trigger-events"
        });
    }
    let last = last_word(events).unwrap_or("");
    if last == "NOT" {
        return Some("mssql-trigger-not");
    }
    if events.len() >= 2 && is_word(&events[events.len() - 2], "NOT") && last == "FOR" {
        return Some("mssql-trigger-not-for");
    }
    if last == "REPLICATION" {
        return Some("mssql-as");
    }
    Some("mssql-trigger-events-tail")
}

fn trigger_body_clause(after_as: &[Tok]) -> Option<&'static str> {
    if last_word(after_as) == Some("RETURN") {
        return Some("mssql-expression");
    }
    if after_as.is_empty() {
        return Some("mssql-statement-start");
    }
    if after_as.len() == 1
        && last_word(after_as).is_some_and(|last| matches!(last, "BEGIN" | "TRY"))
    {
        return Some("mssql-statement-start");
    }
    if has_statement_start(after_as) {
        None
    } else {
        Some("mssql-statement-start")
    }
}

fn top_level_word_position(tokens: &[Tok], expected: &str) -> Option<usize> {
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

// --- Databases / schemas / users / sequences / statistics / types ---------

fn database_create_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-database-create-options");
    }
    let tail = &tokens[name_end..];
    if matches!(tail.last(), Some(Tok::Eq)) {
        let words: Vec<&str> = tail.iter().filter_map(|token| word(token)).collect();
        if words.contains(&"CATALOG_COLLATION") {
            return Some("mssql-catalog-collation");
        }
        if words.contains(&"CONTAINMENT") {
            return Some("mssql-database-containment");
        }
        if words
            .iter()
            .any(|word| matches!(*word, "DB_CHAINING" | "TRUSTWORTHY"))
        {
            return Some("mssql-table-option-onoff");
        }
        return Some(NO_SUGGEST);
    }
    let last = last_word(tail).unwrap_or("");
    match last {
        "CONTAINMENT" => Some("mssql-database-with-value"),
        "WITH" => Some("mssql-database-with"),
        "ON" => {
            let words: Vec<&str> = tail.iter().filter_map(|token| word(token)).collect();
            if words.len() >= 2 && words[words.len() - 2] == "LOG" {
                Some("mssql-database-filespec-start")
            } else {
                Some("mssql-database-primary")
            }
        }
        "LOG" => Some("mssql-database-log"),
        "COLLATE" => Some("mssql-collation-name"),
        "PRIMARY" => Some("mssql-database-filespec-start"),
        _ => {
            if tail.iter().any(|token| is_word(token, "WITH")) {
                Some("mssql-database-with")
            } else {
                Some(NO_SUGGEST)
            }
        }
    }
}

fn database_alter_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("alter-database-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-database-alter");
    }
    let tail = &tokens[name_end..];
    let first = word(&tail[0]).unwrap_or("");
    match first {
        "SET" => {
            if tail.len() == 1 {
                return Some("mssql-database-set");
            }
            let last = last_word(tail).unwrap_or("");
            match last {
                "SET" => Some("mssql-database-set"),
                "RECOVERY" => Some("mssql-database-recovery"),
                "PAGE_VERIFY" => Some("mssql-database-page-verify"),
                "COLLATE" => Some("mssql-collation-name"),
                "WITH" => Some("mssql-database-set-with"),
                "READ_ONLY" | "READ_WRITE" | "SINGLE_USER" | "RESTRICTED_USER"
                | "MULTI_USER" => Some(NO_SUGGEST),
                _ => None,
            }
        }
        "COLLATE" => Some("mssql-collation-name"),
        "MODIFY" => Some(if tail.len() == 1 {
            "mssql-database-modify"
        } else {
            NO_SUGGEST
        }),
        "ADD" => Some(if tail.len() == 1 {
            "mssql-database-add"
        } else {
            NO_SUGGEST
        }),
        "REMOVE" => Some(if tail.len() == 1 {
            "mssql-database-remove"
        } else {
            NO_SUGGEST
        }),
        _ => Some("mssql-database-alter"),
    }
}

fn schema_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-schema-after-name");
    }
    if last_word(&tokens[name_end..]) == Some("AUTHORIZATION") {
        return Some("mssql-schema-name");
    }
    Some("mssql-schema-after-name")
}

fn user_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-user-options");
    }
    let tail = &tokens[name_end..];
    let last = last_word(tail).unwrap_or("");
    match last {
        "FOR" => Some("mssql-user-for"),
        "WITH" => Some("mssql-user-with"),
        "LOGIN" => Some("mssql-login-name"),
        "DEFAULT_SCHEMA" => Some("mssql-schema-name"),
        _ => {
            if matches!(tail.last(), Some(Tok::Eq)) {
                let words: Vec<&str> = tail.iter().filter_map(|token| word(token)).collect();
                if words.last() == Some(&"DEFAULT_SCHEMA") {
                    return Some("mssql-schema-name");
                }
            }
            Some(NO_SUGGEST)
        }
    }
}

fn sequence_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-sequence-options");
    }
    let tail = &tokens[name_end..];
    let last = last_word(tail).unwrap_or("");
    match last {
        "AS" => Some("mssql-data-type"),
        "NO" => Some("mssql-sequence-no"),
        "START" => Some("mssql-sequence-start"),
        "INCREMENT" => Some("mssql-sequence-increment"),
        "MINVALUE" | "MAXVALUE" | "CYCLE" | "CACHE" | "WITH" | "BY" => Some(NO_SUGGEST),
        _ => Some("mssql-sequence-options"),
    }
}

fn statistics_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("mssql-statistics-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() || !is_word(&tokens[name_end], "ON") {
        return Some("mssql-statistics-on");
    }
    let table_start = name_end + 1;
    if table_start >= tokens.len() {
        return Some("mssql-table-name");
    }
    let table_end = skip_identifier(tokens, table_start)?;
    if table_end >= tokens.len() {
        return Some("mssql-statistics-columns-start");
    }
    if matches!(tokens.get(table_end), Some(Tok::Open)) {
        let after = skip_closed_group(tokens, table_end)?;
        if after >= tokens.len() {
            return Some("mssql-statistics-after-columns");
        }
        let rest = &tokens[after..];
        if is_word(&rest[0], "WITH") {
            return Some("mssql-statistics-with");
        }
        if is_word(&rest[0], "WHERE") {
            return Some("where");
        }
        return None;
    }
    Some(NO_SUGGEST)
}

fn type_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-type-after-name");
    }
    let tail = &tokens[name_end..];
    if is_word(&tail[0], "FROM") {
        let rest = &tail[1..];
        if rest.is_empty() {
            return Some("mssql-data-type");
        }
        let Some(type_end) = skip_identifier(rest, 0) else {
            return Some("mssql-data-type");
        };
        let mut i = type_end;
        if matches!(rest.get(i), Some(Tok::Open)) {
            i = skip_closed_group(rest, i)?;
        }
        if i >= rest.len() {
            return Some("mssql-type-nullability");
        }
        let last = last_word(&rest[i..]).unwrap_or("");
        Some(if matches!(last, "NULL" | "NOT") {
            "mssql-type-nullability"
        } else {
            NO_SUGGEST
        })
    } else if tail.len() == 1 && is_word(&tail[0], "AS") {
        Some("mssql-type-as")
    } else {
        Some(NO_SUGGEST)
    }
}

fn synonym_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-synonym-for");
    }
    if last_word(&tokens[name_end..]) == Some("FOR") {
        return Some("mssql-table-name");
    }
    Some(NO_SUGGEST)
}

fn login_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-login-start");
    }
    let tail = &tokens[name_end..];
    if is_word(&tail[0], "FROM") {
        if tail.len() == 1 {
            return Some("mssql-login-from");
        }
        if is_word(&tail[1], "WINDOWS") {
            if tail.len() == 2 {
                return Some("mssql-login-from-windows");
            }
            return login_options_tail(&tail[2..]);
        }
        return Some(NO_SUGGEST);
    }
    if is_word(&tail[0], "WITH") {
        return login_options_tail(&tail[1..]);
    }
    Some("mssql-login-start")
}

fn login_options_tail(after_with: &[Tok]) -> Option<&'static str> {
    if after_with.is_empty() || matches!(after_with.last(), Some(Tok::Comma)) {
        return Some("mssql-login-options");
    }
    let last = last_word(after_with).unwrap_or("");
    if matches!(
        last,
        "PASSWORD" | "DEFAULT_DATABASE" | "DEFAULT_LANGUAGE" | "CHECK_POLICY" | "CHECK_EXPIRATION"
    ) && !after_with.iter().any(|token| matches!(token, Tok::Eq))
    {
        return Some("mssql-login-options");
    }
    let eq_count = after_with
        .iter()
        .filter(|token| matches!(token, Tok::Eq))
        .count();
    if eq_count == 0 {
        return Some("mssql-login-options");
    }
    let last_eq = after_with
        .iter()
        .rposition(|token| matches!(token, Tok::Eq))?;
    let rhs = &after_with[last_eq + 1..];
    let option = after_with[..last_eq]
        .iter()
        .rev()
        .filter_map(|token| word(token))
        .find(|word| !matches!(*word, "WITH"))
        .unwrap_or("");
    if rhs.is_empty() {
        return Some(match option {
            "CHECK_POLICY" | "CHECK_EXPIRATION" | "MUST_CHANGE" => "mssql-login-onoff",
            "DEFAULT_DATABASE" => "mssql-database-name",
            "DEFAULT_LANGUAGE" => "mssql-login-language",
            "PASSWORD" => "mssql-login-after-password",
            _ => NO_SUGGEST,
        });
    }
    if !matches!(rhs.last(), Some(Tok::Other('\'')) | Some(Tok::Word(_)) | Some(Tok::Close)) {
        return Some(NO_SUGGEST);
    }
    // Value complete; continue with remaining options.
    if last_word(after_with) == Some("CHECK_POLICY")
        || last_word(after_with) == Some("CHECK_EXPIRATION")
        || last_word(after_with) == Some("DEFAULT_DATABASE")
        || last_word(after_with) == Some("DEFAULT_LANGUAGE")
        || last_word(after_with) == Some("PASSWORD")
        || matches!(rhs.last(), Some(Tok::Other('\'')))
    {
        return Some("mssql-login-after-password");
    }
    Some("mssql-login-options")
}

// --- ALTER TABLE ----------------------------------------------------------

fn alter_table_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("alter-table-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-alter-table-action");
    }
    let tail = &tokens[name_end..];
    let first = word(&tail[0]).unwrap_or("");
    match first {
        "WITH" => alter_table_with_clause(&tail[1..]),
        "ADD" => alter_table_add_clause(&tail[1..]),
        "DROP" => alter_table_drop_clause(&tail[1..]),
        "ALTER" => alter_table_alter_clause(&tail[1..]),
        "CHECK" | "NOCHECK" => {
            if tail.len() == 1 {
                Some("mssql-alter-table-check-constraint")
            } else if last_word(tail) == Some("CONSTRAINT") {
                Some("mssql-check-constraint-target")
            } else {
                None
            }
        }
        "ENABLE" | "DISABLE" => {
            if tail.len() == 1 {
                Some("mssql-enable-disable")
            } else if last_word(tail) == Some("TRIGGER") {
                Some("mssql-trigger-enable-name")
            } else if tail.get(1).is_some_and(|token| is_word(token, "TRIGGER")) {
                if last_word(tail) == Some("ON") || matches!(tail.last(), Some(Tok::Comma)) {
                    Some("mssql-table-name")
                } else {
                    Some(NO_SUGGEST)
                }
            } else if tail
                .get(1)
                .is_some_and(|token| is_word(token, "CHANGE_TRACKING"))
            {
                Some(NO_SUGGEST)
            } else if tail
                .get(1)
                .is_some_and(|token| is_word(token, "CHANGE_DATA_CAPTURE"))
            {
                Some(NO_SUGGEST)
            } else {
                None
            }
        }
        "SWITCH" => {
            if tail.len() == 1 {
                Some("mssql-partition")
            } else {
                let last = last_word(tail).unwrap_or("");
                if last == "PARTITION" {
                    Some(NO_SUGGEST)
                } else if last == "TO" {
                    Some("mssql-table-name")
                } else if let Some(to_pos) = top_level_word_position(tail, "TO") {
                    let after_to = &tail[to_pos + 1..];
                    if after_to.is_empty() {
                        Some("mssql-table-name")
                    } else if let Some(end) = skip_identifier(after_to, 0) {
                        if end >= after_to.len() {
                            Some("mssql-partition-switch-tail")
                        } else {
                            let remaining = &after_to[end..];
                            if is_word(&remaining[0], "PARTITION") {
                                let after_part = &remaining[1..];
                                if after_part.is_empty() {
                                    Some(NO_SUGGEST)
                                } else if matches!(after_part.last(), Some(Tok::Word(_))) {
                                    Some("mssql-partition-switch-tail")
                                } else {
                                    Some(NO_SUGGEST)
                                }
                            } else {
                                Some(NO_SUGGEST)
                            }
                        }
                    } else {
                        Some(NO_SUGGEST)
                    }
                } else if last.chars().all(|c| c.is_ascii_digit()) {
                    Some("mssql-partition-to")
                } else {
                    Some(NO_SUGGEST)
                }
            }
        }
        "REBUILD" => {
            if tail.len() == 1 {
                Some("mssql-alter-index-rebuild")
            } else if last_word(tail) == Some("WITH") {
                Some("mssql-option-paren-start")
            } else if let Some(part_pos) = top_level_word_position(tail, "PARTITION") {
                let after_part = &tail[part_pos + 1..];
                if after_part.is_empty()
                    || matches!(after_part.last(), Some(Tok::Eq))
                {
                    Some("mssql-partition-all")
                } else {
                    Some("mssql-rebuild-with")
                }
            } else {
                Some(NO_SUGGEST)
            }
        }
        "SET" => {
            if tail.len() == 1 {
                Some("mssql-option-paren-start")
            } else {
                Some(NO_SUGGEST)
            }
        }
        _ => Some("mssql-alter-table-action"),
    }
}

fn alter_table_with_clause(after_with: &[Tok]) -> Option<&'static str> {
    if after_with.is_empty() {
        return Some("mssql-alter-table-with");
    }
    let first = word(&after_with[0]).unwrap_or("");
    if (first == "CHECK" || first == "NOCHECK") && after_with.len() == 1 {
        return Some("mssql-alter-table-with-check");
    }
    if first == "CHECK" || first == "NOCHECK" {
        let rest = &after_with[1..];
        if rest.is_empty() {
            return Some("mssql-alter-table-with-check");
        }
        if is_word(&rest[0], "CHECK") {
            if rest.len() == 1 {
                return Some("mssql-alter-table-with-check-constraint");
            }
            if is_word(&rest[1], "CONSTRAINT") && rest.len() == 2 {
                return Some("mssql-check-constraint-target");
            }
            return None;
        }
        if is_word(&rest[0], "ADD") {
            return alter_table_add_clause(&rest[1..]);
        }
    }
    Some(NO_SUGGEST)
}

fn alter_table_add_clause(after_add: &[Tok]) -> Option<&'static str> {
    if after_add.is_empty() {
        return Some("mssql-alter-table-add");
    }
    let first = word(&after_add[0]).unwrap_or("");
    match first {
        "COLUMN" => {
            let rest = &after_add[1..];
            if rest.is_empty() {
                return Some("mssql-column-name");
            }
            let name_end = skip_identifier(rest, 0)?;
            if name_end >= rest.len() {
                return Some("mssql-data-type");
            }
            alter_column_tail_clause(&rest[name_end..])
        }
        "CONSTRAINT" => {
            let rest = &after_add[1..];
            if rest.is_empty() {
                return Some("mssql-column-name");
            }
            let name_end = skip_identifier(rest, 0)?;
            if name_end >= rest.len() {
                return Some("mssql-constraint-kind");
            }
            alter_constraint_tail_clause(&rest[name_end..])
        }
        "PRIMARY" | "FOREIGN" | "UNIQUE" | "CHECK" | "DEFAULT" | "PERIOD" => {
            alter_constraint_tail_clause(after_add)
        }
        _ => {
            let name_end = skip_identifier(after_add, 0)?;
            if name_end >= after_add.len() {
                return Some("mssql-data-type");
            }
            alter_column_tail_clause(&after_add[name_end..])
        }
    }
}

fn alter_constraint_tail_clause(words: &[Tok]) -> Option<&'static str> {
    let top: Vec<&str> = words.iter().filter_map(|token| word(token)).collect();
    if top.is_empty() {
        return Some("mssql-constraint-kind");
    }
    if top == ["PERIOD", "FOR"] {
        return Some("mssql-system-time");
    }
    if top.last() == Some(&"FOR") {
        let prev = top.len().checked_sub(2).and_then(|index| top.get(index));
        if prev == Some(&"PERIOD") {
            return Some("mssql-system-time");
        }
    }
    if matches!(words.last(), Some(Tok::Close)) {
        if top.iter().any(|word| *word == "WITH") {
            return Some("mssql-constraint-after-with");
        }
        if top.iter().any(|word| *word == "REFERENCES") {
            return Some("mssql-fk-on-tail");
        }
        if top.first().is_some_and(|word| {
            matches!(
                *word,
                "PRIMARY" | "UNIQUE" | "INDEX" | "FOREIGN" | "CONSTRAINT"
            )
        }) {
            return Some("mssql-constraint-after-columns");
        }
    }
    if top.last() == Some(&"REFERENCES") {
        return Some("mssql-table-name");
    }
    if top.contains(&"REFERENCES") {
        return Some(if matches!(words.last(), Some(Tok::Open)) {
            "mssql-referenced-columns"
        } else {
            "mssql-referenced-columns"
        });
    }
    let clause = match top[0] {
        "PRIMARY" => {
            if top.len() == 1 {
                "mssql-primary-key"
            } else if top.len() == 2 && top[1] == "KEY" {
                "mssql-key-index-kind"
            } else {
                NO_SUGGEST
            }
        }
        "FOREIGN" => {
            if top.len() == 1 {
                "mssql-primary-key"
            } else {
                NO_SUGGEST
            }
        }
        "UNIQUE" => {
            if top.len() == 1 {
                "mssql-key-index-kind"
            } else {
                NO_SUGGEST
            }
        }
        "PERIOD" => {
            if top.len() == 1 {
                "mssql-for"
            } else {
                NO_SUGGEST
            }
        }
        _ => NO_SUGGEST,
    };
    Some(clause)
}

fn alter_column_tail_clause(tail: &[Tok]) -> Option<&'static str> {
    let top: Vec<&str> = tail.iter().filter_map(|token| word(token)).collect();
    if top.is_empty() {
        return Some("mssql-data-type");
    }
    let last = *top.last().unwrap();
    let prev = if top.len() >= 2 {
        top[top.len() - 2]
    } else {
        ""
    };
    match last {
        "NOT" => Some("mssql-not-null"),
        "PRIMARY" | "FOREIGN" => Some("mssql-primary-key"),
        "GENERATED" => Some("mssql-generated-always"),
        "ALWAYS" if prev == "GENERATED" => Some("mssql-generated-as"),
        "MASKED" => Some("mssql-masked-with"),
        "ENCRYPTED" => Some("mssql-encrypted-with"),
        "COLLATE" => Some("mssql-collation-name"),
        "AS" => Some("mssql-computed-expression"),
        "FOR" if prev == "NOT" => Some("mssql-for-replication"),
        _ => Some("mssql-column-options"),
    }
}

fn alter_table_drop_clause(after_drop: &[Tok]) -> Option<&'static str> {
    if after_drop.is_empty() {
        return Some("mssql-alter-table-drop");
    }
    let first = word(&after_drop[0]).unwrap_or("");
    if after_drop.len() == 1 && first == "PERIOD" {
        return Some("mssql-drop-if-exists");
    }
    if first == "COLUMN" {
        let rest = &after_drop[1..];
        if rest.is_empty() {
            return Some("mssql-drop-column-name");
        }
        if is_word(&rest[0], "IF") {
            return Some(match rest.get(1) {
                None => "mssql-exists",
                Some(token) if is_word(token, "EXISTS") && rest.len() == 2 => {
                    "mssql-drop-column-name"
                }
                _ => NO_SUGGEST,
            });
        }
        if is_word(&rest[0], "EXISTS") {
            return Some(if rest.len() == 1 {
                "mssql-drop-column-name"
            } else {
                NO_SUGGEST
            });
        }
        if matches!(rest.last(), Some(Tok::Word(_))) {
            return Some("mssql-drop-column-with");
        }
        return Some("mssql-drop-column-name");
    }
    if first == "CONSTRAINT" {
        let rest = &after_drop[1..];
        if rest.is_empty() {
            return Some("mssql-drop-constraint-name");
        }
        if is_word(&rest[0], "IF") {
            return Some(match rest.get(1) {
                None => "mssql-exists",
                Some(token) if is_word(token, "EXISTS") && rest.len() == 2 => {
                    "mssql-drop-constraint-name"
                }
                _ => NO_SUGGEST,
            });
        }
        if is_word(&rest[0], "EXISTS") {
            return Some(if rest.len() == 1 {
                "mssql-drop-constraint-name"
            } else {
                NO_SUGGEST
            });
        }
        return Some("mssql-drop-constraint-name");
    }
    if first == "PERIOD" {
        let rest = &after_drop[1..];
        if rest.is_empty() {
            return Some("mssql-for");
        }
        if is_word(&rest[0], "FOR") && rest.len() == 1 {
            return Some("mssql-system-time");
        }
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

fn alter_table_alter_clause(after_alter: &[Tok]) -> Option<&'static str> {
    if after_alter.is_empty() {
        return Some("mssql-column-keyword");
    }
    if !is_word(&after_alter[0], "COLUMN") {
        return Some("mssql-column-keyword");
    }
    let rest = &after_alter[1..];
    if rest.is_empty() {
        return Some("mssql-column-name");
    }
    let name_end = skip_identifier(rest, 0)?;
    if name_end >= rest.len() {
        return Some("mssql-data-type");
    }
    alter_column_tail_clause(&rest[name_end..])
}

// --- MERGE ----------------------------------------------------------------

fn merge_clause(tokens: &[Tok]) -> Option<&'static str> {
    if let Some(output) = output_continuation_clause(tokens) {
        return Some(output);
    }
    if last_token_is_word(tokens, "OUTPUT") {
        return Some("mssql-output");
    }
    if last_select_top_word(tokens) == Some("OUTPUT") {
        return Some("mssql-output");
    }
    let Some(using_pos) = top_level_word_position(tokens, "USING") else {
        return merge_before_using(tokens);
    };
    if let Some(relative) = top_level_word_position(&tokens[using_pos..], "WHEN") {
        return merge_when_clause(&tokens[using_pos + relative..]);
    }
    let after_using = using_pos + 1;
    if after_using >= tokens.len() {
        return Some("mssql-merge-source");
    }
    let mut i = if matches!(tokens.get(after_using), Some(Tok::Open)) {
        skip_closed_group(tokens, after_using)?
    } else {
        skip_identifier(tokens, after_using)?
    };
    if i >= tokens.len() {
        return Some("mssql-merge-source-tail");
    }
    let rest = &tokens[i..];
    if is_word(&rest[0], "AS") {
        if rest.len() == 1 {
            return Some(NO_SUGGEST);
        }
        i += 2;
        if i >= tokens.len() {
            return Some("mssql-merge-source-tail");
        }
    } else if matches!(rest.first(), Some(Tok::Word(_)))
        && !is_word(&rest[0], "ON")
        && !is_word(&rest[0], "WITH")
    {
        i += 1;
        if i >= tokens.len() {
            return Some("mssql-merge-source-tail");
        }
    }
    let rest = &tokens[i..];
    if is_word(&rest[0], "ON") {
        let after_on = &rest[1..];
        if after_on.is_empty() {
            return None;
        }
        return merge_condition_state(rest);
    }
    if is_word(&rest[0], "WITH") {
        if rest.len() == 1 {
            return Some("mssql-option-paren-start");
        }
        return Some(NO_SUGGEST);
    }
    Some("mssql-merge-source-tail")
}

fn merge_condition_state(rest: &[Tok]) -> Option<&'static str> {
    if let Some(position) = top_level_word_position(rest, "WHEN") {
        return merge_when_clause(&rest[position..]);
    }
    let last = last_word(rest).unwrap_or("");
    if rest.len() > 1
        && matches!(rest.last(), Some(Tok::Word(_) | Tok::Close | Tok::Other('\'')))
        && !matches!(
            last,
            "AND" | "OR" | "NOT" | "IN" | "BETWEEN" | "LIKE" | "IS" | "BY"
        )
        && !matches!(rest.last(), Some(Tok::Eq))
    {
        return Some("mssql-merge-after-on");
    }
    None
}

fn merge_before_using(tokens: &[Tok]) -> Option<&'static str> {
    let mut i = 1usize;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Open => {
                i = skip_closed_group(tokens, i)?;
            }
            Tok::Word(word)
                if matches!(word.as_str(), "INTO" | "TOP" | "PERCENT" | "AS" | "WITH") =>
            {
                i += 1;
            }
            Tok::Word(_) => {
                let target_end = skip_identifier(tokens, i)?;
                if target_end >= tokens.len() {
                    return Some("mssql-merge-after-target");
                }
                return merge_after_target(&tokens[target_end..]);
            }
            _ => i += 1,
        }
    }
    Some("mssql-merge-target")
}

fn merge_after_target(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mssql-merge-after-target");
    }
    match &rest[0] {
        Tok::Word(word) if word == "AS" => {
            if rest.len() == 1 {
                return Some(NO_SUGGEST);
            }
            if rest.len() == 2 {
                return Some("mssql-merge-after-target");
            }
            merge_after_target(&rest[2..])
        }
        Tok::Word(word) if word == "WITH" => {
            if rest.len() == 1 {
                return Some("mssql-option-paren-start");
            }
            if matches!(rest.get(1), Some(Tok::Open)) {
                let after = skip_closed_group(rest, 1)?;
                if after >= rest.len() {
                    return Some("mssql-merge-after-target");
                }
                return merge_after_target(&rest[after..]);
            }
            Some(NO_SUGGEST)
        }
        Tok::Word(word) if word == "USING" => {
            if rest.len() == 1 {
                Some("mssql-merge-source")
            } else {
                None
            }
        }
        _ => Some("mssql-merge-after-target"),
    }
}

fn merge_when_clause(when_tokens: &[Tok]) -> Option<&'static str> {
    let after_when = &when_tokens[1..];
    if after_when.is_empty() {
        return Some("mssql-merge-when");
    }
    let then_pos = top_level_word_position(after_when, "THEN");
    let clause_slice = match then_pos {
        Some(position) => &after_when[..position],
        None => after_when,
    };
    let words: Vec<&str> = clause_slice
        .iter()
        .filter_map(|token| word(token))
        .collect();
    let Some(then_pos) = then_pos else {
        if words.is_empty() {
            return Some("mssql-merge-when");
        }
        if words.len() == 1 {
            return Some(match words[0] {
                "MATCHED" => "mssql-merge-when-matched",
                "NOT" => "mssql-merge-when-not",
                _ => NO_SUGGEST,
            });
        }
        if words.len() == 2 && words[0] == "NOT" && words[1] == "MATCHED" {
            return Some("mssql-merge-when-not-matched");
        }
        if words.len() == 3 && words[0] == "NOT" && words[1] == "MATCHED" && words[2] == "BY" {
            return Some("mssql-merge-by");
        }
        if words.last() == Some(&"AND") {
            return Some("where");
        }
        return Some("mssql-merge-then-keyword");
    };
    let after_then = &after_when[then_pos + 1..];
    if after_then.is_empty() {
        let is_not_matched = words.first() == Some(&"NOT");
        let by_source = words.windows(2).any(|pair| pair == ["BY", "SOURCE"]);
        return Some(if is_not_matched {
            if by_source {
                "mssql-merge-then-source"
            } else {
                "mssql-merge-then-insert"
            }
        } else {
            "mssql-merge-then-matched"
        });
    }
    let first = word(&after_then[0])?;
    match first {
        "UPDATE" => {
            if after_then.len() == 1 {
                Some("mssql-merge-update")
            } else if is_word(&after_then[1], "SET") {
                let assignments = &after_then[2..];
                if assignments.is_empty() {
                    Some("set")
                } else if assignments.iter().any(|token| matches!(token, Tok::Eq))
                    && matches!(
                        assignments.last(),
                        Some(Tok::Word(_) | Tok::Close | Tok::Other('\''))
                    )
                {
                    Some("mssql-merge-after-action")
                } else {
                    Some("set")
                }
            } else {
                Some("mssql-merge-update")
            }
        }
        "DELETE" => {
            if after_then.len() == 1 {
                Some("mssql-merge-after-action")
            } else {
                Some("mssql-merge-after-action")
            }
        }
        "INSERT" => {
            if after_then.len() == 1 {
                return Some("mssql-merge-insert");
            }
            if matches!(after_then.get(1), Some(Tok::Open)) {
                if let Some(after_columns) = skip_closed_group(after_then, 1) {
                    if after_columns >= after_then.len() {
                        return Some("mssql-merge-insert");
                    }
                    let tail = &after_then[after_columns..];
                    if is_word(&tail[0], "VALUES") {
                        return None;
                    }
                    if is_word(&tail[0], "DEFAULT") {
                        return Some("mssql-merge-insert-default");
                    }
                    return Some(NO_SUGGEST);
                }
                return Some("mssql-merge-insert-columns");
            }
            if is_word(&after_then[1], "DEFAULT") {
                return Some("mssql-merge-insert-default");
            }
            if is_word(&after_then[1], "VALUES") {
                return None;
            }
            if let Some(position) = top_level_word_position(after_then, "WHEN") {
                return merge_when_clause(&after_then[position..]);
            }
            Some(NO_SUGGEST)
        }
        _ => {
            if let Some(position) = top_level_word_position(after_then, "WHEN") {
                return merge_when_clause(&after_then[position..]);
            }
            Some(NO_SUGGEST)
        }
    }
}

// --- SET options ----------------------------------------------------------

fn set_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-set-option");
    }
    let second = word(&tokens[1])?;
    if second.starts_with('@') {
        if let Some(cursor_pos) = top_level_word_position(tokens, "CURSOR") {
            let tail = &tokens[cursor_pos + 1..];
            if tail.is_empty() || matches!(tail.last(), Some(Tok::Comma)) {
                return Some("mssql-declare-cursor-options");
            }
            if last_word(tail) == Some("FOR") {
                return Some("mssql-cursor-for");
            }
            if tail.iter().any(|token| is_word(token, "FOR")) {
                return None;
            }
            const CURSOR_OPTIONS: &[&str] = &[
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
            ];
            if last_word(tail).is_some_and(|word| CURSOR_OPTIONS.contains(&word)) {
                return Some("mssql-declare-cursor-options");
            }
            return Some(NO_SUGGEST);
        }
        return None;
    }
    if second == "TRANSACTION" {
        if tokens.len() == 2 {
            return Some("mssql-set-transaction");
        }
        if is_word(&tokens[2], "ISOLATION") {
            if tokens.len() == 3 {
                return Some("mssql-set-transaction-isolation");
            }
            if is_word(&tokens[3], "LEVEL") {
                if tokens.len() == 4 {
                    return Some("mssql-set-isolation");
                }
                return Some(match &tokens[4..] {
                    [first] if is_word(first, "READ") => "mssql-set-isolation-read",
                    [first] if is_word(first, "REPEATABLE") => "mssql-set-isolation-repeatable",
                    _ => NO_SUGGEST,
                });
            }
            return Some("mssql-set-transaction-isolation");
        }
        return Some("mssql-set-transaction");
    }
    if tokens.len() == 2 {
        return Some(if is_word(&tokens[1], "STATISTICS") {
            "mssql-set-statistics"
        } else if is_word(&tokens[1], "DATEFORMAT") {
            "mssql-set-dateformat"
        } else if is_word(&tokens[1], "DEADLOCK_PRIORITY") {
            "mssql-set-deadlock"
        } else if is_word(&tokens[1], "IDENTITY_INSERT") {
            "mssql-table-name"
        } else if is_word(&tokens[1], "LANGUAGE") {
            "mssql-set-language"
        } else if is_word(&tokens[1], "DATEFIRST") {
            "mssql-set-datefirst"
        } else if matches!(
            word(&tokens[1]),
            Some(
                "ROWCOUNT"
                    | "LOCK_TIMEOUT"
                    | "CONTEXT_INFO"
                    | "QUERY_GOVERNOR_COST_LIMIT"
            )
        ) {
            NO_SUGGEST
        } else {
            "mssql-set-on-off-value"
        });
    }
    match second {
        "STATISTICS" => {
            if tokens.len() == 3 {
                if matches!(word(&tokens[2]), Some("IO" | "TIME" | "XML" | "PROFILE")) {
                    Some("mssql-set-on-off-value")
                } else {
                    Some("mssql-set-statistics")
                }
            } else {
                None
            }
        }
        "IDENTITY_INSERT" => {
            if tokens.len() == 3 {
                return Some("mssql-table-name");
            }
            if skip_identifier(tokens, 2).is_some_and(|end| end >= tokens.len()) {
                return Some("mssql-set-on-off-value");
            }
            Some(NO_SUGGEST)
        }
        "DATEFORMAT" => Some(if tokens.len() == 3 {
            "mssql-set-dateformat"
        } else {
            NO_SUGGEST
        }),
        "DEADLOCK_PRIORITY" => Some(if tokens.len() == 3 {
            "mssql-set-deadlock"
        } else {
            NO_SUGGEST
        }),
        "LANGUAGE" => Some(if tokens.len() == 3 {
            "mssql-set-language"
        } else {
            NO_SUGGEST
        }),
        "DATEFIRST" => Some(if tokens.len() == 2 {
            "mssql-set-datefirst"
        } else {
            NO_SUGGEST
        }),
        "ROWCOUNT" | "LOCK_TIMEOUT" | "CONTEXT_INFO" | "QUERY_GOVERNOR_COST_LIMIT" => {
            Some(NO_SUGGEST)
        }
        _ => None,
    }
}

// --- DECLARE / transactions / GRANT --------------------------------------

fn declare_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return None;
    }
    if matches!(tokens.last(), Some(Tok::Eq)) {
        return Some("mssql-expression");
    }
    if matches!(tokens.last(), Some(Tok::Comma)) {
        return Some("mssql-declare-var-name");
    }
    if tokens
        .last()
        .and_then(|token| word(token))
        .is_some_and(|name| name.starts_with('@'))
    {
        return Some("mssql-declare-type");
    }
    if let Some(cursor_pos) = find_word(tokens, "CURSOR") {
        let tail = &tokens[cursor_pos + 1..];
        if tail.is_empty() || matches!(tail.last(), Some(Tok::Comma)) {
            return Some("mssql-declare-cursor-options");
        }
        if last_word(tail) == Some("FOR") {
            return Some("mssql-cursor-for");
        }
        if tail.iter().any(|token| is_word(token, "FOR")) {
            return None;
        }
        const CURSOR_OPTIONS: &[&str] = &[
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
        ];
        if last_word(tail).is_some_and(|word| CURSOR_OPTIONS.contains(&word)) {
            return Some("mssql-declare-cursor-options");
        }
        return Some(NO_SUGGEST);
    }
    if let Some(table_pos) = find_word(tokens, "TABLE") {
        if tokens.len() == table_pos + 1 {
            return Some(NO_SUGGEST);
        }
        if matches!(tokens.get(table_pos + 1), Some(Tok::Open)) {
            return None;
        }
    }
    if tokens.len() == 2 && word(&tokens[1]).is_some_and(|name| name.starts_with('@')) {
        return Some("mssql-declare-type");
    }
    if tokens.len() == 3 && word(&tokens[1]).is_some_and(|name| name.starts_with('@')) {
        return Some("mssql-declare-after-type");
    }
    None
}

fn transaction_clause(tokens: &[Tok], verb: &str) -> Option<&'static str> {
    match verb {
        "BEGIN" => {
            if tokens.len() == 1 {
                return Some("mssql-begin-keywords");
            }
            if is_word(&tokens[1], "TRY") || is_word(&tokens[1], "CATCH") {
                if tokens.len() == 2 {
                    return Some("mssql-statement-start");
                }
                let rest = &tokens[2..];
                if let Some(clause) = top_level_clause(rest) {
                    return Some(clause);
                }
                return None;
            }
            if is_word(&tokens[1], "DISTRIBUTED") {
                if tokens.len() == 2 {
                    return Some("mssql-transaction-keywords");
                }
                return Some(NO_SUGGEST);
            }
            if is_word(&tokens[1], "TRANSACTION") || is_word(&tokens[1], "TRAN") {
                if tokens.len() == 2 {
                    return Some("mssql-begin-transaction-tail");
                }
                if last_word(tokens) == Some("WITH") {
                    return Some("mssql-begin-with");
                }
                if last_word(tokens) == Some("MARK") || tokens.iter().any(|token| is_word(token, "MARK")) {
                    return Some(NO_SUGGEST);
                }
                return Some("mssql-begin-transaction-tail");
            }
            None
        }
        "COMMIT" => {
            if tokens.len() == 1 {
                return Some("mssql-transaction-keywords");
            }
            if tokens.get(1).is_some_and(|token| {
                is_word(token, "TRANSACTION") || is_word(token, "TRAN") || is_word(token, "WORK")
            }) {
                if last_word(tokens) == Some("WITH") {
                    return Some("mssql-commit-with-paren");
                }
                if tokens.len() == 2 {
                    return Some("mssql-commit-transaction-tail");
                }
                return Some(NO_SUGGEST);
            }
            None
        }
        "ROLLBACK" => {
            if tokens.len() == 1 {
                Some("mssql-transaction-keywords")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "SAVE" => {
            if tokens.len() == 1 {
                Some("mssql-transaction-keywords")
            } else if tokens.len() == 2
                && tokens.get(1).is_some_and(|token| {
                    is_word(token, "TRANSACTION") || is_word(token, "TRAN")
                })
            {
                Some("mssql-savepoint-name")
            } else {
                Some(NO_SUGGEST)
            }
        }
        _ => None,
    }
}

fn grant_clause(tokens: &[Tok], verb: &str) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-grant-privileges");
    }
    let after_privilege = if verb == "REVOKE" {
        "mssql-revoke-after-privilege"
    } else {
        "mssql-grant-after-privilege"
    };
    if let Some(on_pos) = top_level_word_position(tokens, "ON") {
        let rest = &tokens[on_pos + 1..];
        if rest.is_empty() {
            return Some("mssql-grant-on");
        }
        let last = last_word(rest).unwrap_or("");
        if matches!(last, "TO" | "FROM") {
            return Some("mssql-grant-principal");
        }
        if let Some(principal_pos) = top_level_word_position(rest, "TO")
            .or_else(|| top_level_word_position(rest, "FROM"))
            .or_else(|| top_level_word_position(rest, "WITH"))
            .or_else(|| top_level_word_position(rest, "CASCADE"))
        {
            let after = &rest[principal_pos + 1..];
            if !after.is_empty() {
                let default = if verb == "GRANT" {
                    "mssql-grant-tail"
                } else {
                    "mssql-deny-tail"
                };
                if let Some(tail) = grant_principal_tail(after, verb, default) {
                    return Some(tail);
                }
            }
        }
        let first = word(&rest[0]).unwrap_or("");
        let classes = [
            "OBJECT", "SCHEMA", "DATABASE", "SERVER", "USER", "ROLE", "LOGIN", "TYPE",
            "PARTITION", "SYNONYM", "VIEW", "PROCEDURE", "FUNCTION",
        ];
        if classes.contains(&first) {
            if rest.len() == 1 {
                return Some("mssql-grant-class-separator");
            }
            let mut colon_end = None;
            let mut i = 1usize;
            while i + 1 < rest.len() {
                if matches!(rest.get(i), Some(Tok::Other(':')))
                    && matches!(rest.get(i + 1), Some(Tok::Other(':')))
                {
                    colon_end = Some(i + 2);
                    break;
                }
                i += 1;
            }
            let Some(colon_end) = colon_end else {
                return Some("mssql-grant-class-separator");
            };
            let after_colons = &rest[colon_end..];
            if after_colons.is_empty() {
                return Some(match first {
                    "SCHEMA" => "mssql-schema-name",
                    "DATABASE" => "mssql-database-name",
                    "OBJECT" => "mssql-grant-object",
                    "USER" => "mssql-grant-user-name",
                    "ROLE" => "mssql-grant-role-name",
                    "SERVER" => "mssql-grant-server-name",
                    "TYPE" => "mssql-grant-type-name",
                    "LOGIN" => "mssql-grant-login-name",
                    _ => NO_SUGGEST,
                });
            }
            if last == "TO" || last == "FROM" {
                return Some("mssql-grant-principal");
            }
            if let Some(tail_pos) = top_level_word_position(after_colons, "TO")
                .or_else(|| top_level_word_position(after_colons, "FROM"))
                .or_else(|| top_level_word_position(after_colons, "WITH"))
                .or_else(|| top_level_word_position(after_colons, "CASCADE"))
            {
                let after = &after_colons[tail_pos + 1..];
                if !after.is_empty() {
                    let default = if verb == "GRANT" {
                        "mssql-grant-tail"
                    } else {
                        "mssql-deny-tail"
                    };
                    if let Some(tail) = grant_principal_tail(after, verb, default) {
                        return Some(tail);
                    }
                }
            }
            return Some("mssql-grant-to");
        }
        if rest.len() == 1 {
            return Some("mssql-grant-table");
        }
        if rest.iter().any(|token| matches!(token, Tok::Other(':'))) {
            return Some("mssql-grant-to");
        }
        return Some("mssql-grant-to");
    }
    if let Some(principal_pos) = top_level_word_position(tokens, "TO")
        .or_else(|| top_level_word_position(tokens, "FROM"))
    {
        let after = &tokens[principal_pos + 1..];
        if after.is_empty() {
            return Some("mssql-grant-principal");
        }
        let default = if verb == "GRANT" {
            "mssql-grant-tail"
        } else {
            "mssql-deny-tail"
        };
        if let Some(tail) = grant_principal_tail(after, verb, default) {
            return Some(tail);
        }
    }
    if matches!(tokens.last(), Some(Tok::Comma)) {
        return Some("mssql-grant-privileges");
    }
    Some(after_privilege)
}

fn backup_restore_clause(tokens: &[Tok], verb: &str) -> Option<&'static str> {
    let is_backup = verb == "BACKUP";
    let target_clause = if is_backup {
        "mssql-backup-target"
    } else {
        "mssql-restore-target"
    };
    if tokens.len() <= 1 {
        return Some(target_clause);
    }
    if !is_word(&tokens[1], "DATABASE") && !is_word(&tokens[1], "LOG") {
        return Some(target_clause);
    }
    if tokens.len() == 2 {
        return Some("mssql-database-name");
    }
    let name_end = skip_identifier(tokens, 2)?;
    if name_end >= tokens.len() {
        return Some(if is_backup {
            "mssql-backup-after-database"
        } else {
            "mssql-restore-after-database"
        });
    }
    let tail = &tokens[name_end..];
    let with_clause = if is_backup {
        "mssql-backup-with"
    } else {
        "mssql-restore-with"
    };
    if matches!(tail.last(), Some(Tok::Comma)) {
        if tail.iter().any(|token| is_word(token, "WITH")) {
            return Some(with_clause);
        }
        return Some(if is_backup {
            "mssql-backup-device"
        } else {
            "mssql-restore-device"
        });
    }
    let last = last_word(tail).unwrap_or("");
    if last == "WITH" {
        return Some(with_clause);
    }
    if is_backup && last == "TO" {
        return Some("mssql-backup-device");
    }
    if !is_backup && last == "FROM" {
        return Some("mssql-restore-device");
    }
    if tail.iter().any(|token| is_word(token, "WITH")) {
        return Some(NO_SUGGEST);
    }
    if let Some(device_pos) = top_level_word_position(tail, "TO")
        .or_else(|| top_level_word_position(tail, "FROM"))
    {
        let after_device = &tail[device_pos + 1..];
        if !after_device.is_empty() {
            return Some(if is_backup {
                "mssql-backup-tail"
            } else {
                "mssql-restore-tail"
            });
        }
    }
    Some(NO_SUGGEST)
}

// --- More statement phases (PRD sections 3-9) ----------------------------

fn update_statistics_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 2 {
        return Some("mssql-table-name");
    }
    let table_end = skip_identifier(tokens, 2)?;
    if table_end >= tokens.len() {
        return Some("mssql-update-statistics-target");
    }
    let tail = &tokens[table_end..];
    let mut i = 0usize;
    if matches!(tail.get(i), Some(Tok::Open)) {
        i = skip_closed_group(tail, i)?;
        if i >= tail.len() {
            return Some("mssql-update-statistics-after-index");
        }
    }
    let rest = &tail[i..];
    if is_word(&rest[0], "WITH") {
        if rest.len() == 1 {
            return Some("mssql-statistics-with");
        }
        return Some(NO_SUGGEST);
    }
    Some("mssql-update-statistics-after-index")
}

fn enable_disable_clause(tokens: &[Tok], _verb: &str) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-enable-disable");
    }
    if !is_word(&tokens[1], "TRIGGER") {
        return Some(NO_SUGGEST);
    }
    if tokens.len() == 2 {
        return Some("mssql-trigger-enable-name");
    }
    let tail = &tokens[2..];
    let mut i = 0usize;
    while i < tail.len() && !is_word(&tail[i], "ON") {
        i += 1;
    }
    if i >= tail.len() {
        return Some("mssql-trigger-after-name");
    }
    let after_on = &tail[i + 1..];
    if after_on.is_empty() {
        return Some("mssql-table-name");
    }
    Some(NO_SUGGEST)
}

fn dbcc_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("dbcc");
    }
    if top_level_word_position(tokens, "WITH").is_some() {
        return Some("dbcc-with");
    }
    Some("mssql-dbcc-with")
}

fn raiserror_clause(tokens: &[Tok]) -> Option<&'static str> {
    if last_word(tokens) == Some("WITH") {
        return Some("mssql-raiserror-with");
    }
    Some(NO_SUGGEST)
}

fn waitfor_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-waitfor-modes");
    }
    Some(NO_SUGGEST)
}

fn shutdown_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-shutdown-with");
    }
    if is_word(&tokens[1], "WITH") {
        if tokens.len() == 2 {
            return Some("mssql-shutdown-nowait");
        }
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

fn reconfigure_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-reconfigure-with");
    }
    if is_word(&tokens[1], "WITH") {
        if tokens.len() == 2 {
            return Some("mssql-reconfigure-override");
        }
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

fn kill_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some(NO_SUGGEST);
    }
    if last_word(tokens) == Some("WITH") {
        return Some("mssql-kill-statusonly");
    }
    if tokens.iter().any(|token| is_word(token, "STATUSONLY")) {
        return Some(NO_SUGGEST);
    }
    Some("mssql-kill-with")
}

fn fetch_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-cursor-fetch-mode");
    }
    let last = last_word(tokens).unwrap_or("");
    match last {
        "NEXT" | "PRIOR" | "FIRST" | "LAST" => Some("mssql-fetch-from"),
        "FROM" => Some("mssql-cursor-name"),
        "INTO" => Some(NO_SUGGEST),
        "ABSOLUTE" | "RELATIVE" => Some(NO_SUGGEST),
        _ => {
            if tokens.iter().any(|token| is_word(token, "INTO")) {
                Some(NO_SUGGEST)
            } else if tokens.iter().any(|token| is_word(token, "FROM")) {
                Some("mssql-fetch-into")
            } else {
                Some(NO_SUGGEST)
            }
        }
    }
}

fn cursor_statement_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-cursor-name");
    }
    Some(NO_SUGGEST)
}

fn else_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-statement-start");
    }
    None
}

fn exec_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return None;
    }
    if matches!(tokens.get(1), Some(Tok::Open)) {
        if let Some(close) = skip_closed_group(tokens, 1) {
            if close >= tokens.len() {
                return Some(NO_SUGGEST);
            }
        }
        return None;
    }
    let mut i = 1usize;
    if tokens
        .get(i)
        .and_then(word)
        .is_some_and(|name| name.starts_with('@'))
        && matches!(tokens.get(i + 1), Some(Tok::Eq))
    {
        i += 2;
        if i >= tokens.len() {
            return None;
        }
    }
    let Some(end) = skip_identifier(tokens, i) else {
        return None;
    };
    if end >= tokens.len() {
        return Some("mssql-exec-params");
    }
    let tail = &tokens[end..];
    if last_word(tail) == Some("WITH") {
        return Some("mssql-exec-option-list");
    }
    if is_word(&tail[0], "WITH") {
        if tail.len() == 1 {
            return Some("mssql-exec-option-list");
        }
        // WITH RESULT SETS (
        if is_word(&tail[1], "RESULT")
            && tail.get(2).is_some_and(|token| is_word(token, "SETS"))
        {
            if tail.len() == 3 {
                return Some("mssql-exec-result-sets");
            }
            if matches!(tail.get(3), Some(Tok::Open)) {
                if tail.len() == 4 {
                    return Some("mssql-exec-result-sets-open");
                }
                return None;
            }
            return Some(NO_SUGGEST);
        }
        return Some(NO_SUGGEST);
    }
    if matches!(tail.last(), Some(Tok::Eq)) {
        return Some("mssql-expression");
    }
    Some("mssql-exec-params")
}

fn role_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-role-with");
    }
    if last_word(&tokens[name_end..]) == Some("AUTHORIZATION") {
        return Some(NO_SUGGEST);
    }
    Some("mssql-role-with")
}

fn rule_default_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-rule-as");
    }
    if is_word(&tokens[name_end], "AS") && tokens.len() == name_end + 1 {
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

fn assembly_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some("mssql-assembly-start");
    }
    let tail = &tokens[name_end..];
    if last_word(tail) == Some("FROM") {
        return Some(NO_SUGGEST);
    }
    if is_word(&tail[0], "WITH") && tail.len() == 1 {
        return Some("mssql-assembly-with");
    }
    Some(NO_SUGGEST)
}

fn aggregate_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let name_start = object_pos + 1;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if name_end >= tokens.len() {
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

fn partition_clause(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let kind = word(tokens.get(object_pos + 1)?)?;
    if kind != "FUNCTION" && kind != "SCHEME" {
        return Some(NO_SUGGEST);
    }
    let name_start = object_pos + 2;
    if name_start >= tokens.len() {
        return Some("create-object-name");
    }
    let name_end = skip_identifier(tokens, name_start)?;
    if kind == "FUNCTION" {
        let mut i = name_end;
        if matches!(tokens.get(i), Some(Tok::Open)) {
            i = skip_closed_group(tokens, i)?;
            if i >= tokens.len() {
                return Some("mssql-partition-as");
            }
        }
        let tail = &tokens[i..];
        let last = last_word(tail).unwrap_or("");
        return Some(match last {
            "AS" => "mssql-partition-range-start",
            "RANGE" => "mssql-partition-range",
            "LEFT" | "RIGHT" => "mssql-partition-for",
            "FOR" => "mssql-partition-values",
            "VALUES" => NO_SUGGEST,
            _ => {
                if matches!(tail.last(), Some(Tok::Close)) {
                    NO_SUGGEST
                } else {
                    "mssql-partition-as"
                }
            }
        });
    }
    let tail = &tokens[name_end..];
    let last = last_word(tail).unwrap_or("");
    Some(match last {
        "AS" => "mssql-partition-scheme-partition",
        "PARTITION" => "mssql-partition-function-name",
        "TO" => "mssql-partition-scheme-open",
        _ => {
            if tail.iter().any(|token| is_word(token, "TO")) {
                NO_SUGGEST
            } else if matches!(tail.last(), Some(Tok::Close)) {
                NO_SUGGEST
            } else {
                "mssql-partition-scheme-to"
            }
        }
    })
}

// --- DML / BULK / SELECT extras ------------------------------------------

fn output_continuation_clause(tokens: &[Tok]) -> Option<&'static str> {
    let output_pos = last_top_level_word_position(tokens, "OUTPUT")?;
    let tail = &tokens[output_pos + 1..];
    if tail.is_empty() {
        return Some("mssql-output");
    }
    if matches!(tail.last(), Some(Tok::Comma)) {
        return Some("mssql-output");
    }
    None
}

fn insert_clause(tokens: &[Tok]) -> Option<&'static str> {
    if let Some(output) = output_continuation_clause(tokens) {
        return Some(output);
    }
    if last_token_is_word(tokens, "OUTPUT") {
        return Some("mssql-output");
    }
    if tokens.len() <= 1 {
        return None;
    }
    if is_word(&tokens[1], "BULK") {
        if tokens.len() == 2 {
            return Some("mssql-table-name");
        }
        let table_end = skip_identifier(tokens, 2)?;
        if table_end >= tokens.len() {
            return Some("mssql-insert-bulk-tail");
        }
        let rest = &tokens[table_end..];
        if matches!(rest.first(), Some(Tok::Open)) {
            return Some("mssql-bulk-columns");
        }
        if is_word(&rest[0], "WITH") {
            if matches!(rest.get(1), Some(Tok::Open)) {
                return Some(NO_SUGGEST);
            }
            return Some("mssql-option-paren-start");
        }
        return Some(NO_SUGGEST);
    }
    let mut i = 1usize;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Word(word) if matches!(word.as_str(), "INTO" | "TOP" | "PERCENT") => {
                i += 1;
            }
            Tok::Open => {
                i = skip_closed_group(tokens, i)?;
            }
            Tok::Word(_) => {
                let target_end = skip_identifier(tokens, i)?;
                if target_end >= tokens.len() {
                    return Some("mssql-insert-after-target");
                }
                let rest = &tokens[target_end..];
                return insert_after_target(rest);
            }
            _ => i += 1,
        }
    }
    None
}

fn insert_after_target(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mssql-insert-after-target");
    }
    if is_word(&rest[0], "WITH") && matches!(rest.get(1), Some(Tok::Open)) {
        let close = skip_closed_group(rest, 1)?;
        let tail = &rest[close..];
        if tail.is_empty() {
            return Some("mssql-insert-after-with");
        }
        return insert_after_target(tail);
    }
    match &rest[0] {
        Tok::Open => match skip_closed_group(rest, 0) {
            Some(close) => {
                let tail = &rest[close..];
                if tail.is_empty() {
                    Some("mssql-insert-after-columns")
                } else {
                    insert_after_columns_tail(tail)
                }
            }
            None => Some("mssql-insert-columns"),
        },
        Tok::Word(word) if word == "DEFAULT" => {
            if rest.len() == 1 {
                Some("mssql-insert-default")
            } else {
                Some(NO_SUGGEST)
            }
        }
        Tok::Word(word) if matches!(word.as_str(), "VALUES" | "VALUE") => {
            insert_values_tail(rest)
        }
        Tok::Word(word) if word == "OUTPUT" => output_tail_clause(rest, "mssql-insert-after-output"),
        Tok::Word(word) if matches!(word.as_str(), "EXEC" | "EXECUTE") => {
            if rest.len() == 1 {
                Some("exec")
            } else {
                Some(NO_SUGGEST)
            }
        }
        Tok::Word(word) if matches!(word.as_str(), "SELECT" | "WITH") => None,
        _ => Some(NO_SUGGEST),
    }
}

fn insert_after_columns_tail(tail: &[Tok]) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mssql-insert-after-columns");
    }
    match &tail[0] {
        Tok::Word(word) if matches!(word.as_str(), "VALUES" | "VALUE") => {
            insert_values_tail(tail)
        }
        Tok::Word(word) if word == "OUTPUT" => {
            output_tail_clause(tail, "mssql-insert-after-output")
        }
        Tok::Word(word) if word == "DEFAULT" => {
            if tail.len() == 1 {
                Some("mssql-insert-default")
            } else {
                Some(NO_SUGGEST)
            }
        }
        Tok::Word(word) if matches!(word.as_str(), "EXEC" | "EXECUTE") => {
            if tail.len() == 1 {
                Some("exec")
            } else {
                Some(NO_SUGGEST)
            }
        }
        Tok::Word(word) if word == "WITH" && matches!(tail.get(1), Some(Tok::Open)) => {
            let close = skip_closed_group(tail, 1)?;
            insert_after_columns_tail(&tail[close..])
        }
        Tok::Word(word) if matches!(word.as_str(), "SELECT" | "WITH") => None,
        _ => Some(NO_SUGGEST),
    }
}

fn insert_values_tail(rest: &[Tok]) -> Option<&'static str> {
    // rest starts with VALUES
    let mut pos = 1usize;
    if pos >= rest.len() {
        return Some("mssql-insert-values-paren");
    }
    let mut saw_group = false;
    while pos < rest.len() {
        match &rest[pos] {
            Tok::Open => {
                if let Some(close) = skip_closed_group(rest, pos) {
                    saw_group = true;
                    pos = close;
                } else {
                    return None;
                }
            }
            Tok::Comma => {
                pos += 1;
                if pos >= rest.len() {
                    return Some(if saw_group {
                        "mssql-insert-values-comma"
                    } else {
                        "mssql-insert-values-paren"
                    });
                }
            }
            Tok::Word(word) if word == "OUTPUT" => {
                return output_tail_clause(&rest[pos..], "mssql-insert-after-output");
            }
            _ => return Some(NO_SUGGEST),
        }
    }
    Some(NO_SUGGEST)
}

fn output_tail_clause(rest: &[Tok], after_output: &'static str) -> Option<&'static str> {
    // rest starts with OUTPUT
    let tail = &rest[1..];
    if tail.is_empty() || matches!(tail.last(), Some(Tok::Comma)) {
        return Some("mssql-output");
    }
    // Look for a later clause keyword at top level.
    let mut depth = 0i32;
    for (index, token) in tail.iter().enumerate() {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Word(word) if depth == 0 => match word.as_str() {
                "INTO" => {
                    let after_into = &tail[index + 1..];
                    if after_into.is_empty() {
                        return Some("mssql-table-name");
                    }
                    let Some(target_end) = skip_identifier(after_into, 0) else {
                        return Some(NO_SUGGEST);
                    };
                    let after_target = &after_into[target_end..];
                    if after_target.is_empty() {
                        return Some(NO_SUGGEST);
                    }
                    if matches!(after_target[0], Tok::Open) {
                        if let Some(close) = skip_closed_group(after_target, 0) {
                            let after_cols = &after_target[close..];
                            if after_cols.is_empty() {
                                return Some(NO_SUGGEST);
                            }
                            return insert_after_columns_tail(after_cols);
                        }
                        return Some(NO_SUGGEST);
                    }
                    return insert_after_columns_tail(after_target);
                }
                "VALUES" | "VALUE" => return insert_values_tail(&tail[index..]),
                "WHERE" | "SET" | "ORDER" | "OPTION" => return None,
                "SELECT" | "WITH" => return None,
                "DEFAULT" => {
                    return if index + 1 >= tail.len() {
                        Some("mssql-insert-default")
                    } else {
                        Some(NO_SUGGEST)
                    };
                }
                "EXEC" | "EXECUTE" => {
                    return if index + 1 >= tail.len() {
                        Some("exec")
                    } else {
                        Some(NO_SUGGEST)
                    };
                }
                _ => {}
            },
            _ => {}
        }
    }
    if matches!(tail.last(), Some(Tok::Dot)) {
        return Some("mssql-output");
    }
    if matches!(tail.last(), Some(Tok::Word(_) | Tok::Close | Tok::Other('\''))) {
        return Some(after_output);
    }
    None
}

fn update_clause(tokens: &[Tok]) -> Option<&'static str> {
    if let Some(output) = output_continuation_clause(tokens) {
        return Some(output);
    }
    if last_token_is_word(tokens, "OUTPUT") {
        return Some("mssql-output");
    }
    if tokens.len() <= 1 {
        return None;
    }
    let mut i = 1usize;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Word(word) if matches!(word.as_str(), "TOP" | "PERCENT") => i += 1,
            Tok::Open => i = skip_closed_group(tokens, i)?,
            Tok::Word(_) => {
                let target_end = skip_identifier(tokens, i)?;
                if target_end >= tokens.len() {
                    return Some("mssql-update-after-target");
                }
                let rest = &tokens[target_end..];
                return update_after_target(rest);
            }
            _ => i += 1,
        }
    }
    None
}

fn update_after_target(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mssql-update-after-target");
    }
    if is_word(&rest[0], "WITH") && matches!(rest.get(1), Some(Tok::Open)) {
        let close = skip_closed_group(rest, 1)?;
        let tail = &rest[close..];
        if tail.is_empty() {
            return Some("mssql-update-after-with");
        }
        return update_after_target(tail);
    }
    match &rest[0] {
        Tok::Word(word) if word == "SET" => None,
        Tok::Word(word) if word == "OUTPUT" => {
            output_tail_clause(rest, "mssql-update-after-output")
        }
        Tok::Word(word) if word == "WHERE" => None,
        _ => None,
    }
}

fn delete_clause(tokens: &[Tok]) -> Option<&'static str> {
    if let Some(output) = output_continuation_clause(tokens) {
        return Some(output);
    }
    if last_token_is_word(tokens, "OUTPUT") {
        return Some("mssql-output");
    }
    if tokens.len() <= 1 {
        return None;
    }
    let mut i = 1usize;
    if is_word(tokens.get(i).unwrap_or(&Tok::Comma), "TOP") {
        i += 1;
        if matches!(tokens.get(i), Some(Tok::Open)) {
            i = skip_closed_group(tokens, i)?;
        } else {
            i += 1;
        }
        if is_word(tokens.get(i).unwrap_or(&Tok::Comma), "PERCENT") {
            i += 1;
        }
    }
    if i < tokens.len() && is_word(&tokens[i], "FROM") {
        i += 1;
    }
    if i >= tokens.len() {
        return Some("from");
    }
    let target_end = match skip_identifier(tokens, i) {
        Some(end) => end,
        None => return None,
    };
    if target_end >= tokens.len() {
        return Some("mssql-delete-after-target");
    }
    let rest = &tokens[target_end..];
    delete_after_target(rest)
}

fn delete_after_target(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mssql-delete-after-target");
    }
    if is_word(&rest[0], "WITH") && matches!(rest.get(1), Some(Tok::Open)) {
        let close = skip_closed_group(rest, 1)?;
        let tail = &rest[close..];
        if tail.is_empty() {
            return Some("mssql-delete-after-with");
        }
        return delete_after_target(tail);
    }
    match &rest[0] {
        Tok::Word(word) if word == "WHERE" => None,
        Tok::Word(word) if word == "OUTPUT" => {
            output_tail_clause(rest, "mssql-delete-after-output")
        }
        _ => None,
    }
}

fn bulk_insert_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 || !is_word(&tokens[1], "INSERT") {
        return Some(NO_SUGGEST);
    }
    let table_start = 2;
    if table_start >= tokens.len() {
        return Some("mssql-table-name");
    }
    let table_end = skip_identifier(tokens, table_start)?;
    if table_end >= tokens.len() {
        return Some("mssql-bulk-after-table");
    }
    let rest = &tokens[table_end..];
    if matches!(rest.last(), Some(Tok::Comma)) {
        return Some(NO_SUGGEST);
    }
    let last = last_word(rest).unwrap_or("");
    if last == "WITH" {
        return Some("mssql-option-paren-start");
    }
    if last == "FROM" {
        return Some(NO_SUGGEST);
    }
    if matches!(rest.first(), Some(Tok::Word(word)) if word == "FROM" || word == "WITH") {
        return Some(NO_SUGGEST);
    }
    Some("mssql-bulk-after-table")
}

fn last_select_top_word(tokens: &[Tok]) -> Option<&str> {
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

fn last_top_level_word_position(tokens: &[Tok], expected: &str) -> Option<usize> {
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

fn grant_principal_tail(tokens: &[Tok], verb: &str, default: &'static str) -> Option<&'static str> {
    let last = last_word(tokens).unwrap_or("");
    if last == "WITH" && verb == "GRANT" {
        return Some("mssql-grant-with-option");
    }
    if last == "AS" {
        return Some("mssql-grant-principal");
    }
    if last == "CASCADE" {
        return Some("mssql-grant-as");
    }
    if last == "OPTION"
        && tokens
            .len()
            .checked_sub(2)
            .and_then(|index| tokens.get(index))
            .is_some_and(|token| is_word(token, "GRANT"))
    {
        return Some("mssql-grant-as");
    }
    if last == "GRANT" && tokens.iter().any(|token| is_word(token, "WITH")) {
        return Some("mssql-grant-with-option");
    }
    if last == "OPTION" {
        return Some(if verb == "GRANT" {
            "mssql-grant-with-option"
        } else {
            NO_SUGGEST
        });
    }
    if tokens.iter().any(|token| is_word(token, "CASCADE")) {
        return Some(if tokens.iter().any(|token| is_word(token, "AS")) {
            "mssql-grant-principal"
        } else {
            NO_SUGGEST
        });
    }
    if tokens.iter().any(|token| is_word(token, "WITH")) {
        return Some("mssql-grant-with-option");
    }
    Some(default)
}
