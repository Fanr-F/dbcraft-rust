use std::sync::LazyLock;

use regex::Regex;

use super::*;
use super::admin::*;
use super::ddl::*;
use super::dml::*;

// ---------------------------------------------------------------------------
// Top-level statement states
// ---------------------------------------------------------------------------

/// Detect the MySQL / MariaDB completion clause for the raw text before the
/// current identifier fragment. Returns `None` when the generic query clause
/// scanner should handle expression positions.
pub(crate) fn mysql_clause(before: &str, dialect: Option<Dialect>) -> Option<&'static str> {
    let tokens = tokenize(before);
    if tokens.is_empty() {
        return None;
    }
    let stack = unmatched_opens(&tokens);
    if !stack.is_empty() {
        if let Some(clause) = paren_state(&tokens, &stack, dialect) {
            return Some(clause);
        }
        // Unmatched parentheses inside EXPLAIN/DESCRIBE statements should be
        // delegated to the wrapped statement's clause handler.
        if matches!(first_word(&tokens), Some("EXPLAIN" | "DESCRIBE" | "DESC")) {
            return describe_clause(&tokens, dialect);
        }
        // Parentheses inside DDL/program bodies (for example
        // `CREATE PROCEDURE p() BEGIN INSERT INTO users (`) are handled by
        // the enclosing statement parser.
        if matches!(first_word(&tokens), Some("CREATE" | "ALTER" | "DROP")) {
            return top_level_clause(&tokens, dialect);
        }
        return None;
    }
    top_level_clause(&tokens, dialect)
}

fn is_mariadb(dialect: Option<Dialect>) -> bool {
    matches!(dialect, Some(Dialect::MariaDb))
}

fn top_level_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let first = first_word(tokens)?;
    match first {
        "USE" => {
            if tokens.len() <= 1 {
                Some("use")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "CREATE" => create_clause(tokens, dialect),
        "ALTER" => alter_clause(tokens, dialect),
        "DROP" => drop_clause(tokens, dialect),
        "RENAME" => rename_clause(tokens, dialect),
        "TRUNCATE" => truncate_clause(tokens),
        "INSERT" => insert_clause(tokens, dialect),
        "REPLACE" => replace_clause(tokens, dialect),
        "UPDATE" => update_clause(tokens),
        "DELETE" => {
            let clause = delete_clause(tokens);
            if is_mariadb(dialect)
                && matches!(
                    clause,
                    Some("mysql-where-tail") | Some("mysql-delete-after-table")
                )
            {
                Some("mysql-delete-returning-tail")
            } else {
                clause
            }
        }
        "LOAD" => load_clause(tokens),
        "DO" => Some("mysql-expression"),
        "CALL" => call_clause(tokens),
        "HANDLER" => handler_clause(tokens),
        "GRANT" | "REVOKE" => grant_clause(tokens, dialect, first),
        "SET" => set_clause(tokens, dialect),
        "SHOW" => show_clause(tokens),
        "DESCRIBE" | "DESC" | "EXPLAIN" => describe_clause(tokens, dialect),
        "ANALYZE" | "CHECK" | "CHECKSUM" | "OPTIMIZE" | "REPAIR" => {
            maintenance_clause(tokens, first)
        }
        "FLUSH" => flush_clause(tokens),
        "KILL" => kill_clause(tokens),
        "RESET" => reset_clause(tokens),
        "PURGE" => purge_clause(tokens),
        "START" => start_clause(tokens),
        "STOP" => stop_clause(tokens),
        "BEGIN" | "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "LOCK" | "UNLOCK" => {
            transaction_clause(tokens, dialect, first)
        }
        "XA" => xa_clause(tokens),
        "DECLARE" => declare_clause(tokens, dialect),
        "IF" | "ELSEIF" | "ELSE" | "END" | "CASE" | "WHEN" | "LOOP" | "REPEAT" | "WHILE"
        | "UNTIL" | "LEAVE" | "ITERATE" | "RETURN" | "SIGNAL" | "RESIGNAL" | "GET" | "OPEN"
        | "FETCH" | "CLOSE" => program_clause(tokens, dialect),
        "SELECT" | "WITH" | "TABLE" | "VALUES" => select_clause(tokens, dialect),
        "INSTALL" => misc_keyword_clause(tokens, "mysql-install-options"),
        "UNINSTALL" => misc_keyword_clause(tokens, "mysql-uninstall-options"),
        "IMPORT" => import_clause(tokens),
        "CHANGE" => change_clause(tokens),
        "CLONE" => clone_clause(tokens),
        "RESTART" | "SHUTDOWN" | "HELP" | "DELIMITER" => Some(NO_SUGGEST),
        _ => None,
    }
}

fn misc_keyword_clause(tokens: &[Tok], clause: &'static str) -> Option<&'static str> {
    if tokens.len() == 1 {
        Some(clause)
    } else if tokens.len() == 2 && clause == "mysql-install-options" {
        if matches!(last_word(tokens), Some("PLUGIN" | "COMPONENT")) {
            Some("mysql-plugin-name")
        } else {
            Some(NO_SUGGEST)
        }
    } else {
        Some(NO_SUGGEST)
    }
}

fn import_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-import-table");
    }
    if is_word(&tokens[1], "TABLE") {
        if tokens.len() == 2 {
            return Some("mysql-show-table-name");
        }
        if tokens.len() == 3 {
            return Some("mysql-import-from");
        }
        if is_word(tokens.last().unwrap_or(&Tok::Comma), "FROM") {
            return Some("mysql-string-value");
        }
        return Some("mysql-import-from");
    }
    if is_word(tokens.last()?, "FROM") {
        return Some("mysql-string-value");
    }
    None
}

fn clone_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-clone");
    }
    match word(&tokens[1]) {
        Some("LOCAL") | Some("INSTANCE") => {
            if tokens.len() == 2 {
                Some("mysql-clone-target")
            } else {
                Some(NO_SUGGEST)
            }
        }
        _ => Some("mysql-clone"),
    }
}

fn change_clause(tokens: &[Tok]) -> Option<&'static str> {
    match tokens.len() {
        1 => Some("mysql-change"),
        2 if last_word(tokens).is_some_and(|w| matches!(w, "REPLICATION" | "MASTER")) => {
            Some("mysql-replication-source")
        }
        2 if is_word(&tokens[1], "REPLICATION") => Some("mysql-replication-to"),
        _ => {
            let last = last_word(tokens)?;
            if last == "TO" {
                Some("mysql-replication-options")
            } else {
                Some("mysql-replication-options")
            }
        }
    }
}

// ---------------------------------------------------------------------------
// SELECT / query states
// ---------------------------------------------------------------------------

pub(crate) fn select_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if tokens.is_empty() {
        return None;
    }
    let first = first_word(tokens)?;
    match first {
        "WITH" => return with_clause(tokens, dialect),
        "TABLE" => {
            return if tokens.len() == 1 {
                Some("table")
            } else {
                table_query_tail(tokens, dialect)
            };
        }
        "VALUES" => {
            if tokens.len() == 1 {
                return Some("mysql-values-row");
            }
            if last_token_is_word(tokens, "ROW") {
                return Some("mysql-row-paren");
            }
            if last_token_is_word(tokens, "VALUES") || is_word(&tokens[1], "ROW") {
                return Some("mysql-row-paren");
            }
            if tokens.len() >= 2 && is_word(&tokens[1], "ROW") && matches!(tokens.last(), Some(Tok::Open)) {
                return Some("mysql-expression");
            }
            return Some("mysql-expression");
        }
        _ => {}
    }
    // CTE body or set-operation query after UNION / INTERSECT / EXCEPT.
    if let Some(set_tail) = set_operation_clause(tokens) {
        return Some(set_tail);
    }
    // Find the active top-level clause inside a SELECT statement.
    let words = top_level_word_positions(tokens);
    if words.windows(3).any(|w| {
        matches!(
            (w[0].1, w[1].1, w[2].1),
            ("NEXT" | "PREVIOUS", "VALUE", "FOR")
        )
    }) {
        return Some("mysql-sequence-value");
    }
    // Explicit alias position (`SELECT expr AS `): alias names are free-form.
    if tokens.last().is_some_and(|t| is_word(t, "AS")) {
        return Some(NO_SUGGEST);
    }
    // SELECT ... INTO at the end / INTO OUTFILE options.
    if let Some(into) = select_into_clause(tokens, &words) {
        return Some(into);
    }
    // Index hints (`USE INDEX FOR ORDER BY ...`) must be checked before the
    // generic query-clause tail scanner treats their `FOR ORDER BY` as a query
    // ORDER BY clause or locking FOR clause.
    if let Some(from_pos) = top_level_word_index(tokens, "FROM") {
        if let Some(hint) = index_hint_clause(&tokens[from_pos + 1..]) {
            return Some(hint);
        }
    }
    // Locking / FOR clauses.
    if let Some(tail) = select_lock_clause(tokens) {
        return Some(tail);
    }
    // WINDOW named window definition.
    if let Some(window) = window_clause(tokens) {
        return Some(window);
    }
    // Group / order / having / limit tail states.
    if let Some(tail) = query_tail_clause(tokens) {
        return Some(tail);
    }
    // FROM and JOIN table source completion.
    if let Some(join) = from_join_clause(tokens, dialect) {
        return Some(join);
    }
    // WINDOW ... AS ( handled by paren_state; ordinary expression positions
    // fall back to SELECT-expression completion rather than the generic
    // scanner (which can mistake keywords inside closed function parens such as
    // `EXTRACT(YEAR FROM NOW())` for a top-level FROM clause).
    let _ = words;
    Some("select")
}

fn table_query_tail(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    if tokens.len() <= 2 {
        return Some("mysql-table-statement-tail");
    }
    let last_word_pos = words.last().map(|(p, _)| *p);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    // ORDER BY ...
    if let Some(order_idx) = words.iter().rposition(|(_, w)| *w == "ORDER") {
        let order_pos = words[order_idx].0;
        if words.get(order_idx + 1).is_some_and(|(_, w)| *w == "BY") && words[order_idx + 1].0 == last_word_pos.unwrap_or(usize::MAX) {
            return Some("mysql-table-order-columns");
        }
        let tail = &tokens[order_pos + 1..];
        if tail.is_empty() {
            return Some("mysql-order-by");
        }
        let tail_last = tail.last()?;
        if matches!(tail_last, Tok::Word(w) if w == "BY") {
            return Some("mysql-table-order-columns");
        }
        if matches!(tail_last, Tok::Comma) {
            return Some("mysql-table-order-columns");
        }
        if matches!(tail_last, Tok::Word(_) | Tok::Close | Tok::String)
            && !is_incomplete_expression_keyword(last)
        {
            return Some("mysql-dml-order-tail");
        }
        return Some("mysql-table-order-columns");
    }
    // LIMIT ... for TABLE statement
    if let Some(limit_pos) = top_level_word_index(tokens, "LIMIT") {
        let tail = &tokens[limit_pos + 1..];
        if tail.is_empty() || matches!(tail.last(), Some(Tok::Comma)) || matches!(tail.last(), Some(Tok::Word(w)) if w == "OFFSET") {
            return Some("mysql-limit-number");
        }
        if tail.len() == 1 && matches!(tail[0], Tok::Word(_)) {
            return Some("mysql-limit-number");
        }
        return Some("mysql-limit-number");
    }
    if last == "ORDER" {
        return Some("mysql-order-by");
    }
    let _ = dialect;
    Some("mysql-table-statement-tail")
}

fn with_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    // Main statement after the CTE list: `WITH ... SELECT/INSERT/UPDATE/...`.
    if let Some(body) = cte_body_start(tokens) {
        let tail = &tokens[body..];
        if tail.is_empty() {
            return Some("mysql-cte-tail");
        }
        return match first_word(tail)? {
            "SELECT" | "WITH" | "TABLE" | "VALUES" => select_clause(tail, dialect),
            "INSERT" => insert_clause(tail, dialect),
            "REPLACE" => replace_clause(tail, dialect),
            "UPDATE" => update_clause(tail),
            "DELETE" => delete_clause(tail),
            _ => None,
        };
    }
    if tokens.len() == 1 {
        return Some("mysql-with-start");
    }
    let mut i = 1usize;
    if is_word(tokens.get(i).unwrap_or(&Tok::Comma), "RECURSIVE") {
        i += 1;
        if i >= tokens.len() {
            return Some("mysql-cte-name");
        }
    }
    // Parse `cte_name [(columns)] AS (body)` items one by one. The fallback
    // scanner used to jump straight to `mysql-select-start` as soon as any AS
    // existed, which broke multi-CTE and CTE column-list completion.
    loop {
        if i >= tokens.len() {
            return Some("mysql-cte-name");
        }
        if !matches!(tokens[i], Tok::Word(_)) {
            return Some("mysql-cte-name");
        }
        i += 1;
        // Optional CTE column list.
        if matches!(tokens.get(i), Some(Tok::Open)) {
            match skip_closed_group(tokens, i) {
                Some(end) => i = end,
                None => return Some("mysql-cte-columns"),
            }
        }
        if i >= tokens.len() {
            return Some("mysql-cte-as");
        }
        if !is_word(&tokens[i], "AS") {
            return Some("mysql-cte-as");
        }
        i += 1;
        if i >= tokens.len() {
            return Some("mysql-cte-open");
        }
        if !matches!(tokens[i], Tok::Open) {
            return Some("mysql-cte-open");
        }
        match skip_closed_group(tokens, i) {
            Some(end) => i = end,
            None => return Some("mysql-select-start"),
        }
        if i >= tokens.len() {
            return Some("mysql-cte-tail");
        }
        if matches!(tokens[i], Tok::Comma) {
            i += 1;
            if i >= tokens.len() {
                return Some("mysql-cte-name");
            }
            continue;
        }
        return Some("mysql-cte-tail");
    }
}

fn cte_body_start(tokens: &[Tok]) -> Option<usize> {
    let mut depth = 0i32;
    let mut index = 0usize;
    while index < tokens.len() {
        match &tokens[index] {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Word(word) if depth == 0 && matches!(word.as_str(), "SELECT" | "INSERT" | "REPLACE" | "UPDATE" | "DELETE" | "TABLE" | "VALUES") => {
                return Some(index);
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn set_operation_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    let Some(&(last_pos, last)) = words.last() else {
        return None;
    };
    if matches!(last, "UNION" | "INTERSECT" | "EXCEPT") {
        return Some("mysql-set-op-tail");
    }
    if matches!(last, "ALL" | "DISTINCT")
        && words.len() >= 2
        && matches!(words[words.len() - 2].1, "UNION" | "INTERSECT" | "EXCEPT")
    {
        return Some("mysql-set-op-after");
    }
    if matches!(last, "SELECT" | "TABLE" | "VALUES")
        && words.len() >= 2
        && matches!(words[words.len() - 2].1, "UNION" | "INTERSECT" | "EXCEPT" | "ALL" | "DISTINCT")
    {
        return Some(match last {
            "SELECT" => "select",
            "TABLE" => "mysql-table-statement",
            _ => "mysql-values-row",
        });
    }
    let _ = last_pos;
    None
}

fn select_into_clause(tokens: &[Tok], words: &[(usize, &str)]) -> Option<&'static str> {
    // Find a top-level INTO after the latest SELECT (MySQL SELECT ... INTO).
    let select_pos = words
        .iter()
        .rev()
        .find(|(_, w)| *w == "SELECT")
        .map(|(pos, _)| *pos)?;
    let Some(into_pos) = words
        .iter()
        .rev()
        .find(|(pos, w)| *pos > select_pos && *w == "INTO")
        .map(|(pos, _)| *pos)
    else {
        return None;
    };
    let tail = &tokens[into_pos + 1..];
    if tail.is_empty() {
        return Some("mysql-select-into");
    }
    match &tail[0] {
        Tok::Word(word) if word == "OUTFILE" => Some(outfile_clause(&tail[1..])),
        Tok::Word(word) if word == "DUMPFILE" => {
            if tail.len() == 1 {
                Some("mysql-string-value")
            } else {
                Some(NO_SUGGEST)
            }
        }
        Tok::Word(word) if word.starts_with('@') => {
            let mut index = 0usize;
            while index < tail.len() {
                match &tail[index] {
                    Tok::Word(word) if word.starts_with('@') => index += 1,
                    Tok::Comma => index += 1,
                    _ => break,
                }
            }
            if index >= tail.len() {
                if words
                    .iter()
                    .any(|(pos, word)| *word == "FROM" && *pos < into_pos)
                {
                    Some(NO_SUGGEST)
                } else {
                    Some("mysql-from")
                }
            } else {
                None
            }
        }
        Tok::String => Some("mysql-outfile-option-tail"),
        _ => None,
    }
}

fn outfile_clause(tail: &[Tok]) -> &'static str {
    if tail.is_empty() {
        return "mysql-string-value";
    }
    if tail.len() == 1 && matches!(tail[0], Tok::String) {
        return "mysql-outfile-tail";
    }
    let words: Vec<(usize, &str)> = tail
        .iter()
        .enumerate()
        .filter_map(|(i, t)| word(t).map(|w| (i, w)))
        .collect();
    let last_token = tail.last();
    let last = last_word(tail).unwrap_or("");
    // After a string literal, determine the next option.
    if matches!(last_token, Some(Tok::String)) {
        // Find the keyword preceding the string.
        let prev = words.last().map(|(_, w)| *w).unwrap_or("");
        if matches!(prev, "TERMINATED" | "ENCLOSED" | "ESCAPED" | "STARTING") {
            // We are after BY '...' — fields/lines option tail.
            if tail_contains_word(tail, &["LINES"]) && !tail_contains_word(tail, &["FIELDS", "COLUMNS"]) {
                return "mysql-load-lines-tail";
            }
            return "mysql-load-fields-tail";
        }
        return "mysql-outfile-option-tail";
    }
    let prev_word = if last_token == Some(&Tok::Eq) {
        words.last().map(|(_, w)| *w).unwrap_or("")
    } else {
        ""
    };
    let effective = if !prev_word.is_empty() { prev_word } else { last };
    match effective {
        "CHARACTER" | "CHARSET" => "mysql-charset-name",
        "COLLATE" => "mysql-collation-name",
        "FIELDS" | "COLUMNS" => "mysql-fields-option",
        "LINES" => "mysql-lines-option",
        "TERMINATED" | "ENCLOSED" | "ESCAPED" | "STARTING" => "mysql-by",
        "OPTIONALLY" => "mysql-optionally-enclosed",
        "SET" => "mysql-charset-name",
        _ => {
            if last_word(tail).is_some_and(|w| w == "OUTFILE" || w == "DUMPFILE") {
                "mysql-string-value"
            } else {
                "mysql-outfile-option-tail"
            }
        }
    }
}

pub(crate) fn tail_contains_word(tail: &[Tok], words: &[&str]) -> bool {
    tail.iter()
        .filter_map(word)
        .any(|w| words.iter().any(|expected| w.eq_ignore_ascii_case(expected)))
}

fn select_lock_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    if words.is_empty() {
        return None;
    }
    // Locking read: FOR [UPDATE | SHARE] [OF tbl [, ...]] [NOWAIT | SKIP LOCKED].
    // `FOR` in `NEXT VALUE FOR` / index hints is not a locking clause.
    let mut for_index = None;
    for (index, &(_, word)) in words.iter().enumerate() {
        if word != "FOR" {
            continue;
        }
        let prev = index.checked_sub(1).map(|i| words[i].1);
        if matches!(prev, Some("VALUE" | "INDEX" | "KEY")) {
            continue;
        }
        let next = words.get(index + 1).map(|(_, word)| *word);
        if next.is_none() || matches!(next, Some("UPDATE" | "SHARE")) {
            for_index = Some(index);
        }
    }
    if let Some(index) = for_index {
        let rest = &words[index + 1..];
        if rest.is_empty() {
            return Some("mysql-for-lock");
        }
        if !matches!(rest[0].1, "UPDATE" | "SHARE") {
            return Some("mysql-for-lock");
        }
        if rest.len() == 1 {
            return Some("mysql-for-lock-tail");
        }
        if rest[1].1 == "OF" {
            let of_pos = rest[1].0;
            let tail_tokens = &tokens[of_pos + 1..];
            if tail_tokens.is_empty() {
                return Some("mysql-for-of-table");
            }
            let after_of = &rest[2..];
            if let Some(&(_, last)) = after_of.last() {
                if last == "SKIP" {
                    return Some("mysql-for-lock-skip");
                }
                if last == "NOWAIT" {
                    return Some("mysql-no-suggest");
                }
                if last == "LOCKED"
                    && after_of.len() >= 2
                    && after_of[after_of.len() - 2].1 == "SKIP"
                {
                    return Some("mysql-no-suggest");
                }
            }
            if matches!(tail_tokens.last(), Some(Tok::Comma)) {
                return Some("mysql-for-of-table");
            }
            return Some("mysql-for-lock-after-of");
        }
        if rest[1].1 == "SKIP" {
            if rest.len() == 2 {
                return Some("mysql-for-lock-skip");
            }
            return Some("mysql-no-suggest");
        }
        if rest[1].1 == "NOWAIT" {
            return Some("mysql-no-suggest");
        }
        return Some("mysql-no-suggest");
    }
    // LOCK IN SHARE MODE (legacy syntax).
    let last = words.last().map(|(_, word)| *word)?;
    match last {
        "LOCK" => Some("mysql-lock-in"),
        "IN" if words.len() >= 2 && words[words.len() - 2].1 == "LOCK" => Some("mysql-lock-share"),
        "SHARE"
            if words.len() >= 3
                && words[words.len() - 2].1 == "IN"
                && words[words.len() - 3].1 == "LOCK" =>
        {
            Some("mysql-lock-share-mode")
        }
        "MODE"
            if words.len() >= 4
                && words[words.len() - 2].1 == "SHARE"
                && words[words.len() - 3].1 == "IN"
                && words[words.len() - 4].1 == "LOCK" =>
        {
            Some(NO_SUGGEST)
        }
        _ => None,
    }
}

fn window_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    let window_pos = words.iter().rfind(|(_, w)| *w == "WINDOW")?.0;
    let tail = &tokens[window_pos + 1..];
    if tail.is_empty() {
        return Some("mysql-window-name");
    }
    // A named window item: name AS (spec), comma separated.
    let last = last_word(tail).unwrap_or("");
    if last == "AS" {
        return Some("mysql-window-spec");
    }
    if last == "WINDOW" {
        return Some("mysql-window-name");
    }
    if matches!(tail.last(), Some(Tok::Comma)) {
        return Some("mysql-window-name");
    }
    if matches!(tail.last(), Some(Tok::Close)) {
        return Some("mysql-query-tail");
    }
    if tail.iter().any(|t| is_word(t, "AS")) {
        Some("mysql-window-spec")
    } else {
        Some("mysql-window-after-name")
    }
}

fn is_index_hint_for_word(words: &[(usize, &str)], index: usize) -> bool {
    index > 0
        && matches!(words[index].1, "FOR")
        && matches!(words[index - 1].1, "INDEX" | "KEY")
}

fn is_index_hint_order_group(words: &[(usize, &str)], index: usize) -> bool {
    index > 0
        && matches!(words[index].1, "ORDER" | "GROUP")
        && matches!(words[index - 1].1, "FOR")
        && words[..index - 1]
            .iter()
            .rev()
            .take(4)
            .any(|(_, w)| matches!(*w, "INDEX" | "KEY"))
}

fn query_tail_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    if words.is_empty() {
        return None;
    }
    // Find the last top-level query clause keyword.
    let mut clause_pos = None;
    let mut clause_word = "";
    let mut i = 0;
    while i < words.len() {
        let (pos, word) = words[i];
        if matches!(word, "GROUP" | "ORDER")
            && words.get(i + 1).is_some_and(|(_, w)| *w == "BY")
        {
            if !is_index_hint_order_group(&words, i) {
                clause_pos = Some(words[i + 1].0);
                clause_word = if word == "GROUP" { "group by" } else { "order by" };
            }
            i += 2;
            continue;
        }
        if matches!(word, "WHERE" | "HAVING" | "LIMIT" | "OFFSET" | "WINDOW" | "FOR" | "INTO" | "UNION" | "INTERSECT" | "EXCEPT") {
            // INTO/FOR/LOCK may belong to other statements; only apply to SELECT queries.
            if is_index_hint_for_word(&words, i) {
                i += 1;
                continue;
            }
            if first_word(tokens).is_some_and(|f| matches!(f, "SELECT" | "WITH" | "TABLE" | "VALUES")) {
                clause_pos = Some(pos);
                clause_word = match word {
                    "WHERE" => "where",
                    "HAVING" => "having",
                    "LIMIT" => "limit",
                    "OFFSET" => "offset",
                    "WINDOW" => "window",
                    "FOR" => "for",
                    "INTO" => "into",
                    "UNION" => "union",
                    "INTERSECT" => "intersect",
                    "EXCEPT" => "except",
                    _ => "other",
                };
            }
        }
        i += 1;
    }
    let clause_pos = clause_pos?;
    let tail = &tokens[clause_pos + 1..];
    if tail.is_empty() {
        return match clause_word {
            "where" => Some("where"),
            "having" => Some("having"),
            "group by" => Some("group by"),
            "order by" => Some("order by"),
            "limit" | "offset" => Some("mysql-limit-number"),
            "window" => Some("mysql-window-name"),
            _ => None,
        };
    }
    let last_tok = tail.last()?;
    let last = last_word(tail).unwrap_or("");
    let complete = matches!(last_tok, Tok::Word(_) | Tok::Close | Tok::String)
        && !is_incomplete_expression_keyword(last);
    match clause_word {
        "group by" => {
            if !complete {
                return Some("group by");
            }
            if last == "WITH" {
                return Some("mysql-group-with");
            }
            if last == "ROLLUP" {
                return Some("mysql-having-tail");
            }
            if tail_contains_word(tail, &["WITH"]) && !tail_contains_word(tail, &["ROLLUP"]) {
                return Some("mysql-group-with");
            }
            Some("mysql-group-tail")
        }
        "order by" => {
            if !complete {
                return Some("order by");
            }
            if matches!(last, "ASC" | "DESC") {
                return Some("mysql-order-tail");
            }
            Some("mysql-order-tail")
        }
        "having" => {
            if !complete {
                return Some("having");
            }
            Some("mysql-having-tail")
        }
        "limit" | "offset" => {
            if matches!(last_tok, Tok::Comma) {
                return Some("mysql-limit-number");
            }
            if last_token_is_word(tail, "LIMIT") || last_token_is_word(tail, "OFFSET") {
                return None;
            }
            if is_word(last_tok, "OFFSET") {
                return None;
            }
            // `LIMIT 10` / `LIMIT 10, 20` → tail keywords.
            if last_tok.is_numeric_word_like() {
                return Some("mysql-limit-tail");
            }
            if matches!(last_tok, Tok::Word(_)) && last.parse::<u64>().is_ok() {
                return Some("mysql-limit-tail");
            }
            Some("mysql-limit-tail")
        }
        "window" => None,
        "where" => {
            if !complete {
                return Some("where");
            }
            Some("mysql-where-tail")
        }
        _ => None,
    }
}

pub(crate) fn is_incomplete_expression_keyword(word: &str) -> bool {
    matches!(
        word,
        "AND" | "OR" | "XOR" | "NOT" | "IS" | "LIKE" | "REGEXP" | "RLIKE" | "IN" | "BETWEEN"
            | "CASE" | "WHEN" | "THEN" | "ELSE" | "DIV" | "MOD" | "BINARY" | "INTERVAL" | "COLLATE"
            | "AS" | "ON" | "USING" | "BY"
    )
}

trait NumericTokenExt {
    fn is_numeric_word_like(&self) -> bool;
}
impl NumericTokenExt for Tok {
    fn is_numeric_word_like(&self) -> bool {
        matches!(self, Tok::Word(w) if !w.is_empty() && w.chars().all(|c| c.is_ascii_digit() || c == '.'))
    }
}

// ---------------------------------------------------------------------------
// FROM / JOIN source states
// ---------------------------------------------------------------------------

fn from_join_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if !matches!(first_word(tokens), Some("SELECT" | "WITH" | "TABLE" | "VALUES")) {
        return None;
    }
    let words = top_level_word_positions(tokens);
    let from_pos = words.iter().rfind(|(_, w)| *w == "FROM")?.0;
    // If a later top-level clause keyword exists, it is not a FROM tail.
    let mut after_from = false;
    let mut wi = 0usize;
    while wi < words.len() {
        let (pos, w) = words[wi];
        if pos > from_pos {
            if matches!(w, "GROUP" | "ORDER")
                && words.get(wi + 1).is_some_and(|(_, next)| *next == "BY")
            {
                if !is_index_hint_order_group(&words, wi) {
                    after_from = true;
                }
                wi += 2;
                continue;
            }
            if matches!(w, "WHERE" | "HAVING" | "LIMIT" | "WINDOW" | "FOR" | "INTO" | "UNION" | "INTERSECT" | "EXCEPT" | "LOCK")
                && !is_index_hint_for_word(&words, wi)
            {
                after_from = true;
            }
        }
        wi += 1;
    }
    if !after_from {
        return from_tail_clause(tokens, from_pos, dialect);
    }
    // Inside ON condition etc. fall through to generic (None) except JOIN keyword states.
    join_keyword_clause(tokens)
}

fn from_tail_clause(tokens: &[Tok], from_pos: usize, dialect: Option<Dialect>) -> Option<&'static str> {
    let _ = dialect;
    let tail = &tokens[from_pos + 1..];
    if tail.is_empty() {
        return Some("from");
    }
    // Incomplete clause keywords immediately after a table source.
    if let Some(Tok::Word(word)) = tail.last() {
        match word.as_str() {
            "GROUP" => return Some("mysql-group-by"),
            "ORDER" => return Some("mysql-order-by"),
            "PARTITION" => return Some("mysql-partition-open"),
            _ => {}
        }
    }
    // MySQL `PROCEDURE ANALYSE(...)` extension after the FROM clause.
    if let Some((proc_pos, _)) = top_level_word_positions(tail)
        .iter()
        .rev()
        .find(|(_, word)| *word == "PROCEDURE")
        .copied()
    {
        let after_proc = &tail[proc_pos + 1..];
        if after_proc.is_empty() {
            return Some("mysql-procedure-name");
        }
        if is_word(&after_proc[0], "ANALYSE") {
            let rest = &after_proc[1..];
            if rest.is_empty() {
                return Some("mysql-procedure-open");
            }
            if matches!(rest[0], Tok::Open) {
                if let Some(close) = skip_closed_group(rest, 0) {
                    if close == rest.len() {
                        return Some("mysql-procedure-tail");
                    }
                }
                return Some("mysql-expression");
            }
        }
        return Some(NO_SUGGEST);
    }
    // Find the last join keyword in the FROM tail.
    let words = top_level_word_positions(tail);
    if let Some(join) = last_join_keyword_state(&words) {
        return Some(join);
    }
    // Index hint states inside the FROM tail.
    if let Some(hint) = index_hint_clause(&tail[..]) {
        return Some(hint);
    }
    // Determine the start of the last join / table source.
    let last_join_pos = words
        .iter()
        .rev()
        .find(|(_, w)| matches!(*w, "JOIN" | "STRAIGHT_JOIN"))
        .map(|(p, _)| *p);
    let source_start = last_join_pos.map(|p| p + 1).unwrap_or(0);
    // A comma starts another table factor.
    if matches!(tail.last(), Some(Tok::Comma)) {
        return Some("from");
    }
    let source_tail = &tail[source_start..];
    if source_tail.is_empty() {
        return Some("join");
    }
    if last_join_pos.is_none() {
        // First table factor in FROM.
        if source_tail.len() == 1 && is_word(&source_tail[0], "FROM") {
            return Some("from");
        }
    }
    if let Some(on_pos) = top_level_word_positions(source_tail)
        .iter()
        .find(|(_, word)| *word == "ON")
        .map(|(pos, _)| *pos)
    {
        let condition = &source_tail[on_pos + 1..];
        if condition.is_empty() {
            return Some("on");
        }
        let complete = condition.last().is_some_and(|token| {
            matches!(token, Tok::Word(_) | Tok::Close | Tok::String)
                && !is_incomplete_expression_keyword(last_word(condition).unwrap_or(""))
        });
        return Some(if complete {
            "mysql-after-join-source"
        } else {
            "on"
        });
    }
    // Check if source is complete (table + optional alias + partition + hints).
    let consumed = skip_table_source(source_tail);
    if consumed >= source_tail.len() {
        if let Some(pos) = last_join_pos {
            let using_complete = top_level_word_positions(source_tail).iter().any(|&(index, w)| {
                w == "USING"
                    && matches!(source_tail.get(index + 1), Some(Tok::Open))
                    && skip_closed_group(source_tail, index + 1) == Some(source_tail.len())
            });
            if using_complete {
                return Some("mysql-after-join-source");
            }
            return Some(join_after_source_clause(tail, pos, &words));
        }
        return Some("mysql-from-after-source");
    }
    // Still typing table name/alias/index hint or inside ON/USING.
    if last_word(source_tail).is_some_and(|w| w == "USING") {
        return Some("mysql-join-using-paren");
    }
    if last_word(source_tail).is_some_and(|w| w == "ON") {
        return Some("on");
    }
    // If source starts with a table but the alias is being typed, keep from.
    if source_tail.len() == 1 && matches!(source_tail[0], Tok::Word(_)) {
        return Some("from");
    }
    if matches!(source_tail.first(), Some(Tok::Word(w)) if matches!(w.as_str(), "LATERAL" | "JSON_TABLE")) {
        return Some("join");
    }
    Some("from")
}

pub(super) fn skip_table_source(tail: &[Tok]) -> usize {
    let mut i = 0usize;
    if is_word(tail.get(i).unwrap_or(&Tok::Comma), "LATERAL") {
        i += 1;
        if matches!(tail.get(i), Some(Tok::Open)) {
            i = skip_closed_group(tail, i).unwrap_or(tail.len());
        }
    } else if is_word(tail.get(i).unwrap_or(&Tok::Comma), "JSON_TABLE") {
        i += 1;
        if matches!(tail.get(i), Some(Tok::Open)) {
            i = skip_closed_group(tail, i).unwrap_or(tail.len());
        }
    } else if matches!(tail.get(i), Some(Tok::Open)) {
        i = skip_closed_group(tail, i).unwrap_or(tail.len());
    } else {
        match skip_identifier(tail, i) {
            Some(end) => i = end,
            None => return 0,
        }
    }
    // PARTITION (list)
    if i < tail.len() && is_word(&tail[i], "PARTITION") {
        i += 1;
        if matches!(tail.get(i), Some(Tok::Open)) {
            i = skip_closed_group(tail, i).unwrap_or(tail.len());
        }
    }
    // Optional alias (AS alias | alias)
    if is_word(tail.get(i).unwrap_or(&Tok::Comma), "AS") {
        i += 1;
        if matches!(tail.get(i), Some(Tok::Word(_))) {
            i += 1;
        }
        // optional alias column list
        if matches!(tail.get(i), Some(Tok::Open)) {
            i = skip_closed_group(tail, i).unwrap_or(tail.len());
        }
    } else if let Some(Tok::Word(word)) = tail.get(i) {
        if !is_source_stop(word) && !is_index_hint_word(word) {
            i += 1;
            if matches!(tail.get(i), Some(Tok::Open)) {
                i = skip_closed_group(tail, i).unwrap_or(tail.len());
            }
        }
    }
    // Some MySQL docs/skeletons show PARTITION after the table alias too;
    // accept it in both positions for completion.
    if i < tail.len() && is_word(&tail[i], "PARTITION") {
        i += 1;
        if matches!(tail.get(i), Some(Tok::Open)) {
            i = skip_closed_group(tail, i).unwrap_or(tail.len());
        }
    }
    // Index hints after the alias.
    loop {
        if i >= tail.len() || !is_word(&tail[i], "USE") && !is_word(&tail[i], "IGNORE") && !is_word(&tail[i], "FORCE") {
            break;
        }
        i += 1;
        if i >= tail.len() || !(is_word(&tail[i], "INDEX") || is_word(&tail[i], "KEY")) {
            break;
        }
        i += 1;
        if i < tail.len() && is_word(&tail[i], "FOR") {
            i += 1;
            if i < tail.len() && (is_word(&tail[i], "JOIN") || is_word(&tail[i], "ORDER") || is_word(&tail[i], "GROUP")) {
                let group_or_order = is_word(&tail[i], "ORDER") || is_word(&tail[i], "GROUP");
                i += 1;
                if group_or_order && i < tail.len() && is_word(&tail[i], "BY") {
                    i += 1;
                }
            }
        }
        if i < tail.len() && matches!(tail[i], Tok::Open) {
            i = match skip_closed_group(tail, i) {
                Some(end) => end,
                None => tail.len(),
            };
        }
    }
    // Optional join condition `USING (col_list)` after the table source.
    if i < tail.len() && is_word(&tail[i], "USING") && matches!(tail.get(i + 1), Some(Tok::Open)) {
        if let Some(end) = skip_closed_group(tail, i + 1) {
            i = end;
        }
    }
    i
}

fn is_source_stop(word: &str) -> bool {
    matches!(
        word,
        "WHERE" | "GROUP" | "HAVING" | "ORDER" | "LIMIT" | "WINDOW" | "FOR" | "INTO" | "UNION"
            | "INTERSECT" | "EXCEPT" | "JOIN" | "INNER" | "LEFT" | "RIGHT" | "CROSS" | "NATURAL"
            | "FULL" | "OUTER" | "STRAIGHT_JOIN" | "ON" | "USING" | "SET" | "PARTITION"
            | "INDEX" | "KEY" | "USE" | "IGNORE" | "FORCE" | "AS" | "LOCK" | "VALUES"
    )
}

fn is_index_hint_word(word: &str) -> bool {
    matches!(word, "USE" | "IGNORE" | "FORCE")
}

fn last_join_keyword_state(words: &[(usize, &str)]) -> Option<&'static str> {
    let last = words.last()?;
    match last.1 {
        "INNER" => Some("mysql-join-inner"),
        "CROSS" => Some("mysql-join-cross"),
        "LEFT" | "RIGHT" => {
            let prev = words.len().checked_sub(2).map(|i| words[i].1);
            if matches!(prev, Some("NATURAL")) {
                Some("mysql-join-natural-left-right")
            } else {
                Some("mysql-join-left")
            }
        }
        "OUTER" => {
            let prev = words.len().checked_sub(2).map(|i| words[i].1);
            if matches!(prev, Some("LEFT" | "RIGHT" | "FULL")) {
                Some("mysql-join-after-outer")
            } else if words.len() >= 3 && matches!(words[words.len() - 3].1, "NATURAL") {
                Some("mysql-join-natural-after-outer")
            } else {
                None
            }
        }
        "NATURAL" => Some("mysql-join-natural"),
        _ => None,
    }
}

fn index_hint_clause(tail: &[Tok]) -> Option<&'static str> {
    // Index hints only appear after a table source: USE/IGNORE/FORCE INDEX/KEY
    let last = tail.last()?;
    let words: Vec<(usize, &str)> = top_level_word_positions(tail);
    let hint_start = words
        .iter()
        .rposition(|(_, w)| matches!(*w, "USE" | "IGNORE" | "FORCE"))?;
    let (start_pos, _) = words[hint_start];
    // Must follow a table source (at least one token before hint).
    if start_pos == 0 {
        return None;
    }
    let hint = &tail[start_pos + 1..];
    if hint.is_empty() {
        return Some("mysql-index-hint-kind");
    }
    let first = first_word(hint)?;
    if !(first == "INDEX" || first == "KEY") {
        return Some("mysql-index-hint-kind");
    }
    let rest = &hint[hint.iter().position(|t| is_word(t, "INDEX") || is_word(t, "KEY")).map(|i| i + 1)?..];
    if rest.is_empty() {
        return Some("mysql-index-hint-after-type");
    }
    if matches!(rest.last(), Some(Tok::Comma)) && rest.iter().any(|t| matches!(t, Tok::Open)) {
        let mut depth = 0i32;
        let mut balanced = true;
        for token in rest {
            match token {
                Tok::Open => depth += 1,
                Tok::Close => depth -= 1,
                _ => {}
            }
            if depth < 0 {
                balanced = false;
                break;
            }
        }
        if balanced && depth == 0 {
            return Some("mysql-index-hint-tail");
        }
    }
    if last_token_is_word(rest, "FOR") {
        return Some("mysql-index-hint-for");
    }
    if last_token_is_word(rest, "JOIN") {
        return Some("mysql-index-hint-after-type");
    }
    let rest_words: Vec<(usize, &str)> = top_level_word_positions(rest);
    if let Some(&(_, "ORDER" | "GROUP")) = rest_words.last() {
        return Some(if rest_words.last().unwrap().1 == "ORDER" {
            "mysql-index-hint-for-order"
        } else {
            "mysql-index-hint-for-group"
        });
    }
    if let Some(&(pos, "BY")) = rest_words.last() {
        if rest_words.len() >= 2 && matches!(rest_words[rest_words.len() - 2].1, "ORDER" | "GROUP") {
            if pos + 1 < rest.len() {
                // `BY` followed by `(` etc.
                return None;
            }
            return Some("mysql-index-hint-open");
        }
    }
    if matches!(rest.last(), Some(Tok::Open)) || last_word(rest).is_some_and(|w| w == "INDEX" || w == "KEY") {
        return Some("mysql-index-hint-index");
    }
    if matches!(rest.last(), Some(Tok::Comma)) {
        // A comma after a closed index-list group separates index hints
        // (`USE INDEX (...) , USE INDEX (...)`).
        let mut depth = 0i32;
        let mut closed_group = false;
        for token in rest {
            match token {
                Tok::Open => depth += 1,
                Tok::Close => {
                    depth -= 1;
                    if depth == 0 {
                        closed_group = true;
                    }
                }
                _ => {}
            }
        }
        if closed_group && depth == 0 {
            return Some("mysql-index-hint-tail");
        }
        return Some("mysql-index-hint-index");
    }
    let _ = last;
    None
}

fn join_after_source_clause(
    _tail: &[Tok],
    join_pos: usize,
    words: &[(usize, &str)],
) -> &'static str {
    let join_word = words
        .iter()
        .rev()
        .find(|(pos, w)| *pos == join_pos && matches!(*w, "JOIN" | "STRAIGHT_JOIN"))
        .map(|(_, w)| *w)
        .unwrap_or("JOIN");
    if join_word == "STRAIGHT_JOIN" {
        return "mysql-join-on";
    }
    let prefix_words: Vec<&str> = words
        .iter()
        .filter(|(pos, _)| *pos < join_pos)
        .map(|(_, w)| *w)
        .collect();
    let natural = prefix_words.iter().rev().take(3).any(|w| *w == "NATURAL");
    let cross = prefix_words
        .iter()
        .rev()
        .skip_while(|w| **w == "OUTER" || **w == "LEFT" || **w == "RIGHT" || **w == "NATURAL")
        .find(|w| !matches!(**w, "JOIN" | "STRAIGHT_JOIN"))
        .is_some_and(|w| *w == "CROSS");
    if natural || cross {
        "mysql-after-join-source"
    } else {
        "mysql-join-on"
    }
}

fn join_keyword_clause(tokens: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    last_join_keyword_state(&words)
}

// ---------------------------------------------------------------------------
// Parenthesized states
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParenOwner {
    TableDef,
    IndexColumns,
    IndexExpression,
    IndexHint,
    ReferencedColumns,
    LoadColumns,
    LoadSetColumns,
    ViewColumns,
    RoutineParams,
    WindowSpec,
    CheckExpression,
    GeneratedExpression,
    PartitionList,
    PartitionDefinition,
    PartitionExpression,
    PartitionColumns,
    PartitionValues,
    UnionTables,
    InsertColumns,
    InsertValues,
    JoinUsingColumns,
    JsonTableColumns,
    IndexExpressionColumns,
    AlterColumnDef,
    ServerOptions,
    HandlerValues,
    ReturnExpression,
    Subquery,
    GrantColumns,
    Expression,
    NoSuggest,
}

pub(crate) fn paren_state(tokens: &[Tok], stack: &[usize], dialect: Option<Dialect>) -> Option<&'static str> {
    let open = *stack.last()?;
    if tokens.first().is_some_and(|t| is_word(t, "CALL")) {
        return Some("mysql-expression");
    }
    let owner = paren_owner(tokens, stack, open, dialect);
    let inner = &tokens[open + 1..];
    match owner {
        ParenOwner::TableDef => Some(table_def_paren(inner)),
        ParenOwner::IndexColumns => {
            // Current key_part inside the parentheses.
            let items = split_top_items(inner);
            let current = current_item(&items);
            let words = top_words(&items);
            let current_ends_close = matches!(current.last(), Some(Tok::Close));
            if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
                return Some("mysql-create-index-columns");
            }
            if current_ends_close {
                // prefix length or expression closed → ASC/DESC or next
                if words.is_empty() || current.iter().any(|t| is_word(t, "LOWER") || is_word(t, "UPPER")) {
                    return Some("mysql-index-column-sort");
                }
                return Some("mysql-index-column-sort");
            }
            if last_token_is_word(current, "ASC") || last_token_is_word(current, "DESC") {
                return Some("mysql-index-column-sort");
            }
            if matches!(current.last(), Some(Tok::Word(_))) && words.len() == 1 {
                return Some("mysql-index-column-tail");
            }
            if is_word(current.last().unwrap_or(&Tok::Comma), "USING") {
                return Some("mysql-index-using-type");
            }
            Some("mysql-create-index-columns")
        }
        ParenOwner::IndexExpression => Some("mysql-expression"),
        ParenOwner::IndexExpressionColumns => Some("mysql-create-index-columns"),
        ParenOwner::IndexHint => Some("mysql-index-hint-index"),
        ParenOwner::ReferencedColumns => Some("mysql-referenced-columns"),
        ParenOwner::LoadColumns => Some("mysql-load-columns"),
        ParenOwner::LoadSetColumns => Some("mysql-load-set-columns"),
        ParenOwner::ViewColumns => Some(NO_SUGGEST),
        ParenOwner::RoutineParams => Some(routine_params_clause(inner, tokens, dialect)),
        ParenOwner::WindowSpec => Some(window_spec_paren(inner)),
        ParenOwner::CheckExpression => Some("mysql-table-def-columns"),
        ParenOwner::GeneratedExpression => Some("mysql-table-def-columns"),
        ParenOwner::PartitionList => Some("mysql-partition-list"),
        ParenOwner::PartitionDefinition => Some(partition_definitions_clause(inner)),
        ParenOwner::PartitionExpression => Some("mysql-partition-expression"),
        ParenOwner::PartitionColumns => Some("mysql-partition-columns"),
        ParenOwner::PartitionValues => Some("mysql-expression"),
        ParenOwner::UnionTables => Some("mysql-union-tables"),
        ParenOwner::InsertColumns => Some("mysql-insert-columns"),
        ParenOwner::InsertValues => Some("mysql-value-expression"),
        ParenOwner::JoinUsingColumns => Some("mysql-join-using-columns"),
        ParenOwner::JsonTableColumns => Some(json_table_columns_clause(inner)),
        ParenOwner::AlterColumnDef => Some(alter_column_definitions_clause(inner)),
        ParenOwner::ServerOptions => Some(server_options_clause(inner)),
        ParenOwner::HandlerValues => Some("mysql-expression"),
        ParenOwner::ReturnExpression => Some("mysql-expression"),
        ParenOwner::GrantColumns => Some("mysql-grant-columns"),
        ParenOwner::Subquery => {
            let inner_first = first_word(inner);
            match inner_first {
                Some("SELECT") if inner.len() == 1 => Some("mysql-select-start"),
                Some("SELECT" | "WITH" | "TABLE" | "VALUES") => select_clause(inner, dialect),
                _ => Some("mysql-select-start"),
            }
        }
        ParenOwner::Expression => {
            if tokens.first().is_some_and(|t| is_word(t, "CREATE") || is_word(t, "ALTER"))
                && tokens.iter().any(|t| is_word(t, "TABLE"))
            {
                Some("mysql-table-def-columns")
            } else {
                None
            }
        }
        ParenOwner::NoSuggest => Some(NO_SUGGEST),
    }
}

fn paren_owner(
    tokens: &[Tok],
    stack: &[usize],
    open: usize,
    dialect: Option<Dialect>,
) -> ParenOwner {
    let depth = stack.len();
    let parent_open = depth.checked_sub(2).map(|i| stack[i]);
    let before = &tokens[..open];
    let prev_word = last_word(before);
    // CTE column list `WITH cte (col, ...)` — names being defined, suggest nothing.
    if is_cte_columns_open(tokens, open) {
        return ParenOwner::NoSuggest;
    }
    // CTE body start `WITH cte AS (` — expect a query start.
    if first_word(tokens) == Some("WITH")
        && last_word(before) == Some("AS")
        && tokens.get(open + 1).is_none()
    {
        return ParenOwner::Subquery;
    }
    // LATERAL (subquery)
    if prev_word == Some("LATERAL") {
        return ParenOwner::Subquery;
    }
    // EXISTS (subquery)
    if prev_word == Some("EXISTS") {
        return ParenOwner::Subquery;
    }
    // INSERT/REPLACE ... AS row_alias (col_alias, ...) — names are being defined.
    if is_insert_row_alias_columns_open(tokens, open) {
        return ParenOwner::NoSuggest;
    }
    // INSERT/REPLACE [INTO] tbl [PARTITION (...)] (col_name, ...)
    if is_insert_column_list_open(tokens, open) {
        return ParenOwner::InsertColumns;
    }
    // SET PASSWORD = PASSWORD('...') — parentheses hold an expression.
    if first_word(tokens) == Some("SET")
        && prev_word == Some("PASSWORD")
    {
        return ParenOwner::HandlerValues;
    }
    // HANDLER tbl READ index_name = (value_list)
    if first_word(tokens) == Some("HANDLER")
        && matches!(
            tokens.get(open.wrapping_sub(1)),
            Some(Tok::Eq) | Some(Tok::Other('<' | '>'))
        )
    {
        return ParenOwner::HandlerValues;
    }
    // Stored function body: RETURN (expr).
    if prev_word == Some("RETURN")
        && tokens
            .first()
            .is_some_and(|token| is_word(token, "CREATE") || is_word(token, "ALTER"))
        && tokens
            .iter()
            .any(|token| is_word(token, "FUNCTION") || is_word(token, "PROCEDURE"))
    {
        return ParenOwner::ReturnExpression;
    }
    // CREATE/ALTER SERVER ... OPTIONS (option ...).
    if prev_word == Some("OPTIONS")
        && tokens
            .first()
            .is_some_and(|token| is_word(token, "CREATE") || is_word(token, "ALTER"))
        && tokens.iter().any(|token| is_word(token, "SERVER"))
    {
        return ParenOwner::ServerOptions;
    }
    // `REFERENCES tbl (col)` → referenced table columns
    if is_referenced_columns_open(before, open) {
        return ParenOwner::ReferencedColumns;
    }
    // `LOAD DATA ... (cols)` / `LOAD DATA ... SET ...` handled by clause; load
    // column list parentheses come after IGNORE n LINES or table options.
    if is_load_columns_open(before) {
        return ParenOwner::LoadColumns;
    }
    // Index hints: `USE|IGNORE|FORCE INDEX/KEY [FOR ...] (`
    if is_index_hint_open(before) {
        return ParenOwner::IndexHint;
    }
    // JSON_TABLE(... COLUMNS (
    if prev_word.is_some_and(|w| w == "COLUMNS") && tail_contains_word(before, &["JSON_TABLE"]) {
        return ParenOwner::JsonTableColumns;
    }
    // JOIN ... USING (col_list)
    if prev_word == Some("USING") {
        return ParenOwner::JoinUsingColumns;
    }
    // Derived/table alias column list: FROM (SELECT ...) d (a, b) / FROM t AS x (a, b)
    if is_from_alias_columns_open(tokens, open) {
        return ParenOwner::NoSuggest;
    }
    // WINDOW / OVER (window_spec)
    if prev_word.is_some_and(|w| w == "OVER") || is_window_named_open(before) {
        return ParenOwner::WindowSpec;
    }
    // CREATE VIEW name (columns)
    if is_view_columns_open(tokens, open) {
        return ParenOwner::ViewColumns;
    }
    // CREATE PROCEDURE/FUNCTION name (params)
    if is_routine_params_open(tokens, open) {
        return ParenOwner::RoutineParams;
    }
    // CREATE INDEX ... ON table (key_part)
    if is_create_index_open(tokens, open) {
        return ParenOwner::IndexColumns;
    }
    // CREATE TABLE ... ( table definition )
    if is_table_def_open(tokens, open) {
        return ParenOwner::TableDef;
    }
    // Parenthesized generated expression / CHECK inside table definition.
    if let Some(parent_open) = parent_open {
        let parent_owner = paren_owner(tokens, &stack[..stack.len() - 1], parent_open, dialect);
        match parent_owner {
            ParenOwner::TableDef => {
                if is_word(tokens.get(open.wrapping_sub(1)).unwrap_or(&Tok::Comma), "CHECK") {
                    return ParenOwner::CheckExpression;
                }
                if let Some(word) = prev_word {
                    if matches!(word, "AS") {
                        return ParenOwner::GeneratedExpression;
                    }
                    if is_index_columns_context_in_table_def(tokens, parent_open, open) {
                        return ParenOwner::IndexColumns;
                    }
                    if matches!(
                        word,
                        "VARCHAR" | "CHAR" | "INT" | "INTEGER" | "TINYINT" | "SMALLINT"
                            | "MEDIUMINT" | "BIGINT" | "DECIMAL" | "DEC" | "NUMERIC" | "FIXED"
                            | "FLOAT" | "DOUBLE" | "REAL" | "BIT" | "DATETIME" | "TIMESTAMP"
                            | "TIME" | "YEAR" | "BINARY" | "VARBINARY" | "BLOB" | "TEXT"
                            | "ENUM" | "SET" | "GEOMETRY" | "POINT" | "LINESTRING" | "POLYGON"
                            | "MULTIPOINT" | "MULTILINESTRING" | "MULTIPOLYGON"
                            | "GEOMETRYCOLLECTION" | "VECTOR"
                    ) {
                        return ParenOwner::NoSuggest;
                    }
                    if word == "DEFAULT" {
                        return ParenOwner::Expression;
                    }
                }
                if matches!(tokens.get(open.wrapping_sub(1)), Some(Tok::Word(w)) if is_type_word(w)) {
                    return ParenOwner::NoSuggest;
                }
                if is_index_columns_context_in_table_def(tokens, parent_open, open) {
                    return ParenOwner::IndexColumns;
                }
                return ParenOwner::NoSuggest;
            }
            ParenOwner::IndexColumns => {
                // Inner parentheses in `((expr))` function index.
                if matches!(tokens.get(open.wrapping_sub(1)), Some(Tok::Open | Tok::Comma)) {
                    return ParenOwner::IndexExpression;
                }
                return ParenOwner::NoSuggest;
            }
            ParenOwner::IndexExpression | ParenOwner::IndexExpressionColumns => {
                return ParenOwner::IndexExpressionColumns;
            }
            _ => {}
        }
    }
    if is_union_tables_open(tokens, open) {
        return ParenOwner::UnionTables;
    }
    // ALTER TABLE top-level parentheses.
    if let Some(owner) = alter_paren_owner(before) {
        return owner;
    }
    // PARTITION parentheses.
    if let Some(owner) = partition_paren_owner(before) {
        return owner;
    }
    // INSERT/REPLACE VALUES tuple.
    if is_insert_values_open(before) {
        return ParenOwner::InsertValues;
    }
    // Comparison predicates followed by a subquery: `IN (...)`, `= ANY (...)`, etc.
    if prev_word.is_some_and(|w| matches!(w, "IN" | "ANY" | "ALL" | "SOME"))
        && (tokens.get(open + 1).is_none()
            || matches!(tokens.get(open + 1), Some(Tok::Word(w)) if matches!(w.as_str(), "SELECT" | "WITH" | "TABLE" | "VALUES")))
    {
        return ParenOwner::Subquery;
    }
    // Subquery: `(SELECT ...` / `(WITH ...` / `(TABLE ...` / `(VALUES ...`
    if matches!(tokens.get(open + 1), Some(Tok::Word(w)) if matches!(w.as_str(), "SELECT" | "WITH" | "TABLE" | "VALUES")) {
        return ParenOwner::Subquery;
    }
    if is_word(tokens.get(open.wrapping_sub(1)).unwrap_or(&Tok::Comma), "SET") {
        return ParenOwner::LoadSetColumns;
    }
    // GRANT column-level privileges: GRANT SELECT (col1, col2) ON ...
    if first_word(tokens).is_some_and(|w| w == "GRANT" || w == "REVOKE") {
        return ParenOwner::GrantColumns;
    }
    // Default expression / function parens remain generic.
    ParenOwner::Expression
}

fn is_type_word(word: &str) -> bool {
    matches!(
        word,
        "VARCHAR" | "CHAR" | "INT" | "INTEGER" | "TINYINT" | "SMALLINT" | "MEDIUMINT" | "BIGINT"
            | "DECIMAL" | "DEC" | "NUMERIC" | "FIXED" | "FLOAT" | "DOUBLE" | "REAL" | "BIT"
            | "DATETIME" | "TIMESTAMP" | "TIME" | "YEAR" | "BINARY" | "VARBINARY" | "BLOB"
            | "TEXT" | "ENUM" | "SET" | "GEOMETRY" | "POINT" | "LINESTRING" | "POLYGON"
    )
}

fn is_referenced_columns_open(before: &[Tok], open: usize) -> bool {
    if open == 0 {
        return false;
    }
    // previous token is table identifier; look back for REFERENCES
    let mut i = open;
    // skip identifier (word(.word)*)
    if i == 0 || !matches!(tokens_get(before, i - 1), Some(Tok::Word(_))) {
        return false;
    }
    i -= 1;
    while i >= 2 && matches!(tokens_get(before, i - 1), Some(Tok::Dot)) && matches!(tokens_get(before, i - 2), Some(Tok::Word(_))) {
        i -= 2;
    }
    tokens_get(before, i.wrapping_sub(1)).is_some_and(|t| is_word(t, "REFERENCES"))
}

fn tokens_get(tokens: &[Tok], index: usize) -> Option<&Tok> {
    tokens.get(index)
}

fn is_load_columns_open(before: &[Tok]) -> bool {
    if !before.first().is_some_and(|t| is_word(t, "LOAD")) {
        return false;
    }
    if !before.iter().any(|t| is_word(t, "TABLE")) {
        return false;
    }
    // PARTITION (...) is a partition list, not a column list.
    if last_word(before) == Some("PARTITION") {
        return false;
    }
    // SET col = func( is an expression, not the column list.
    if let Some(set_pos) = before.iter().position(|t| is_word(t, "SET")) {
        if before[set_pos + 1..].iter().any(|t| matches!(t, Tok::Eq)) {
            return false;
        }
    }
    // LOAD DATA ... INTO TABLE tbl ... (col list)
    true
}

fn is_index_hint_open(before: &[Tok]) -> bool {
    // Scan the tokens before `(`: must end with USE|IGNORE|FORCE ... INDEX/KEY
    // possibly FOR JOIN|ORDER BY|GROUP BY.
    let words: Vec<&str> = before.iter().filter_map(word).collect();
    let Some(use_pos) = words
        .iter()
        .rposition(|w| matches!(*w, "USE" | "IGNORE" | "FORCE"))
    else {
        return false;
    };
    let rest = &words[use_pos + 1..];
    if rest.is_empty() {
        return false;
    }
    let mut i = 0;
    if !matches!(rest[i], "INDEX" | "KEY") {
        return false;
    }
    i += 1;
    if i == rest.len() {
        return true;
    }
    if rest[i] == "FOR" {
        i += 1;
        if i == rest.len() {
            return false;
        }
        match rest[i] {
            "JOIN" => i += 1,
            "ORDER" | "GROUP" => {
                i += 1;
                if i < rest.len() && rest[i] == "BY" {
                    i += 1;
                }
            }
            _ => return false,
        }
    }
    i == rest.len()
}

fn is_window_named_open(before: &[Tok]) -> bool {
    let words: Vec<&str> = before.iter().filter_map(word).collect();
    // WINDOW name AS (
    words.len() >= 2 && words[words.len() - 1] == "AS" && words.contains(&"WINDOW")
}

fn is_view_columns_open(tokens: &[Tok], open: usize) -> bool {
    let Some(create_pos) = tokens.iter().position(|t| is_word(t, "CREATE")) else {
        return false;
    };
    let Some(view_pos) = tokens.iter().position(|t| is_word(t, "VIEW")) else {
        return false;
    };
    if create_pos > view_pos || view_pos >= open {
        return false;
    }
    // After VIEW name: name already consumed before open and no AS yet.
    let between = &tokens[view_pos + 1..open];
    if between.iter().any(|t| is_word(t, "AS")) {
        return false;
    }
    // Must be the first open after the view name.
    let mut i = 0usize;
    if skip_identifier(between, i).is_none() {
        return false;
    }
    i = skip_identifier(between, i).unwrap_or(0);
    i == between.len()
}

fn is_routine_params_open(tokens: &[Tok], open: usize) -> bool {
    let Some(create_pos) = tokens.iter().position(|t| is_word(t, "CREATE")) else {
        return false;
    };
    let Some(kind_pos) = tokens.iter().position(|t| is_word(t, "PROCEDURE") || is_word(t, "FUNCTION")) else {
        return false;
    };
    if create_pos > kind_pos || kind_pos >= open {
        return false;
    }
    let after = &tokens[kind_pos + 1..open];
    // skip IF NOT EXISTS then routine name
    let mut i = 0;
    if is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if is_word(after.get(i).unwrap_or(&Tok::Comma), "NOT") {
            i += 1;
        }
        if is_word(after.get(i).unwrap_or(&Tok::Comma), "EXISTS") {
            i += 1;
        }
    }
    let Some(end) = skip_identifier(after, i) else {
        return false;
    };
    end == after.len()
}

fn is_create_index_open(tokens: &[Tok], open: usize) -> bool {
    if !tokens.first().is_some_and(|t| is_word(t, "CREATE")) {
        return false;
    }
    let Some(index_pos) = tokens.iter().position(|t| is_word(t, "INDEX")) else {
        return false;
    };
    if index_pos >= open {
        return false;
    }
    let rest = &tokens[index_pos + 1..open];
    // Find ON at depth 0 (within this slice no nested parens expected before open).
    let Some(on_pos) = rest.iter().position(|t| is_word(t, "ON")) else {
        return false;
    };
    let after_on = &rest[on_pos + 1..];
    let Some(end) = skip_identifier(after_on, 0) else {
        return false;
    };
    end == after_on.len()
}

fn is_table_def_open(tokens: &[Tok], open: usize) -> bool {
    if !tokens.first().is_some_and(|t| is_word(t, "CREATE")) {
        return false;
    }
    let Some(table_pos) = tokens.iter().position(|t| is_word(t, "TABLE")) else {
        return false;
    };
    if table_pos >= open {
        return false;
    }
    let after = &tokens[table_pos + 1..open];
    let mut i = 0;
    if is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if is_word(after.get(i).unwrap_or(&Tok::Comma), "NOT") {
            i += 1;
        }
        if is_word(after.get(i).unwrap_or(&Tok::Comma), "EXISTS") {
            i += 1;
        }
    }
    let Some(end) = skip_identifier(after, i) else {
        return false;
    };
    if end != after.len() {
        return false;
    }
    // Must be the first open after table name (no earlier open at top level).
    tokens[table_pos + 1..open]
        .iter()
        .all(|token| !matches!(token, Tok::Open | Tok::Close))
        && open > table_pos
}

fn is_index_columns_context_in_table_def(tokens: &[Tok], parent_open: usize, open: usize) -> bool {
    let inner_before = &tokens[parent_open + 1..open];
    // Split top-level items and examine the current item.
    let items = split_top_items(inner_before);
    let words = top_words(&items);
    let current = current_item(&items);
    let starts_index = words.first().is_some_and(|w| {
        matches!(
            *w,
            "INDEX" | "KEY" | "UNIQUE" | "PRIMARY" | "FOREIGN" | "FULLTEXT" | "SPATIAL" | "CONSTRAINT"
        )
    });
    if !starts_index {
        return false;
    }
    // Must not be a function call inside a CHECK or DEFAULT expression: require
    // the parenthesis to follow an index name or index kind keywords.
    let immediate = last_word(current);
    match immediate {
        Some("KEY") | Some("INDEX") | Some("UNIQUE") | Some("PRIMARY") | Some("FOREIGN")
        | Some("FULLTEXT") | Some("SPATIAL") | Some("CONSTRAINT") => true,
        Some(w) if is_index_name_candidate(w) => true,
        _ => {
            // `(name)` after INDEX/KEY etc. If current item only has one extra
            // identifier after prefix -> index name.
            !matches!(immediate, Some("CHECK") | Some("DEFAULT") | Some("AS"))
        }
    }
}

fn is_index_name_candidate(_word: &str) -> bool {
    true
}

fn is_cte_columns_open(tokens: &[Tok], open: usize) -> bool {
    if first_word(tokens) != Some("WITH") {
        return false;
    }
    let before = &tokens[..open];
    let mut depth = 0i32;
    let mut segment_start = 0usize;
    for (index, token) in before.iter().enumerate() {
        match token {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Comma if depth == 0 => segment_start = index + 1,
            _ => {}
        }
    }
    let mut segment = &before[segment_start..];
    if segment_start == 0 {
        if segment.first().is_some_and(|token| is_word(token, "WITH")) {
            segment = &segment[1..];
        }
        if segment.first().is_some_and(|token| is_word(token, "RECURSIVE")) {
            segment = &segment[1..];
        }
    }
    segment.len() == 1 && matches!(segment.first(), Some(Tok::Word(_)))
}

fn is_union_tables_open(tokens: &[Tok], open: usize) -> bool {
    if !matches!(first_word(tokens), Some("CREATE" | "ALTER")) {
        return false;
    }
    let before = &tokens[..open];
    let words = top_level_word_positions(before);
    let Some(&(union_pos, _)) = words.iter().rev().find(|(_, word)| *word == "UNION") else {
        return false;
    };
    let after = &before[union_pos + 1..];
    after.is_empty() || matches!(after, [Tok::Eq])
}

fn is_insert_column_list_open(tokens: &[Tok], open: usize) -> bool {
    let before = &tokens[..open];
    if !matches!(first_word(before), Some("INSERT" | "REPLACE")) {
        return false;
    }
    let mut i = 1usize;
    while is_word(before.get(i).unwrap_or(&Tok::Comma), "LOW_PRIORITY")
        || is_word(before.get(i).unwrap_or(&Tok::Comma), "DELAYED")
        || is_word(before.get(i).unwrap_or(&Tok::Comma), "HIGH_PRIORITY")
        || is_word(before.get(i).unwrap_or(&Tok::Comma), "IGNORE")
        || is_word(before.get(i).unwrap_or(&Tok::Comma), "INTO")
    {
        i += 1;
    }
    let Some(mut end) = skip_identifier(before, i) else {
        return false;
    };
    if end == before.len() {
        return true;
    }
    if is_word(&before[end], "PARTITION") {
        end += 1;
        if !matches!(before.get(end), Some(Tok::Open)) {
            return false;
        }
        let Some(close) = skip_closed_group(before, end) else {
            return false;
        };
        end = close;
    }
    end == before.len()
}

fn is_insert_row_alias_columns_open(tokens: &[Tok], open: usize) -> bool {
    if !matches!(first_word(tokens), Some("INSERT" | "REPLACE")) {
        return false;
    }
    open >= 2
        && is_word(&tokens[open - 2], "AS")
        && matches!(tokens[open - 1], Tok::Word(_))
}

fn is_from_alias_stop_word(word: &str) -> bool {
    matches!(
        word,
        "FROM" | "JOIN" | "INNER" | "LEFT" | "RIGHT" | "CROSS" | "NATURAL" | "OUTER"
            | "STRAIGHT_JOIN" | "ON" | "USING" | "WHERE" | "GROUP" | "BY" | "HAVING"
            | "ORDER" | "LIMIT" | "OFFSET" | "WINDOW" | "FOR" | "INTO" | "UNION"
            | "INTERSECT" | "EXCEPT" | "SET" | "VALUES" | "PARTITION" | "INDEX" | "KEY"
            | "USE" | "IGNORE" | "FORCE" | "AS" | "LOCK" | "AND" | "OR" | "XOR" | "NOT"
            | "IS" | "LIKE" | "REGEXP" | "RLIKE" | "IN" | "BETWEEN" | "CASE" | "WHEN"
            | "THEN" | "ELSE" | "DIV" | "MOD" | "COLLATE" | "SELECT"
    )
}

fn is_from_alias_columns_open(tokens: &[Tok], open: usize) -> bool {
    if open < 2 {
        return false;
    }
    if !matches!(
        first_word(tokens),
        Some("SELECT" | "WITH" | "TABLE" | "VALUES")
    ) {
        return false;
    }
    let before = &tokens[..open];
    if !top_level_word_positions(before)
        .iter()
        .any(|(_, word)| *word == "FROM")
    {
        return false;
    }
    let Some(Tok::Word(alias)) = tokens.get(open - 1) else {
        return false;
    };
    if is_from_alias_stop_word(alias.as_str()) {
        return false;
    }
    match &tokens[open - 2] {
        Tok::Close => true,
        Tok::Word(prev) if prev == "AS" => true,
        Tok::Word(prev) => !is_from_alias_stop_word(prev.as_str()),
        _ => false,
    }
}

fn is_insert_values_open(before: &[Tok]) -> bool {
    // `VALUES ROW(...), ROW(...)`: a ROW tuple after VALUES.
    if matches!(before.last(), Some(Tok::Word(word)) if word == "ROW")
        && before.iter().any(|token| is_word(token, "VALUES"))
    {
        return true;
    }
    let words: Vec<&str> = before.iter().filter_map(word).collect();
    // Find the last VALUES/VALUE keyword at top level-ish.
    for (index, word) in words.iter().enumerate().rev() {
        if matches!(*word, "VALUES" | "VALUE") {
            let rest = &words[index + 1..];
            return rest.is_empty() || (rest.len() == 1 && rest[0] == "ROW");
        }
    }
    false
}

fn alter_paren_owner(before: &[Tok]) -> Option<ParenOwner> {
    if !before.first().is_some_and(|t| is_word(t, "ALTER")) {
        return None;
    }
    if !before.iter().any(|t| is_word(t, "TABLE")) {
        return None;
    }
    let words: Vec<&str> = before.iter().filter_map(word).collect();
    let last = *words.last()?;
    if matches!(last, "INDEX" | "KEY" | "UNIQUE" | "PRIMARY" | "FULLTEXT" | "SPATIAL") {
        return Some(ParenOwner::IndexColumns);
    }
    if last == "CHECK" {
        return Some(ParenOwner::CheckExpression);
    }
    if last == "COLUMN" || last == "ADD" {
        // ALTER TABLE t ADD [COLUMN] (a INT, b VARCHAR(10))
        return Some(ParenOwner::AlterColumnDef);
    }
    if last == "FOREIGN" || last == "CONSTRAINT" {
        return Some(ParenOwner::NoSuggest);
    }
    // ADD [UNIQUE|FULLTEXT|SPATIAL] INDEX|KEY index_name (
    let has_add = words.iter().any(|w| *w == "ADD");
    let has_index = words.iter().any(|w| matches!(*w, "INDEX" | "KEY" | "UNIQUE" | "PRIMARY" | "FULLTEXT" | "SPATIAL"));
    if has_add && has_index {
        return Some(ParenOwner::IndexColumns);
    }
    // FOREIGN KEY [name] (
    if words.iter().any(|w| *w == "FOREIGN") && words.iter().any(|w| *w == "KEY") {
        return Some(ParenOwner::IndexColumns);
    }
    None
}

fn partition_paren_owner(before: &[Tok]) -> Option<ParenOwner> {
    // A PARTITION (...) group that has already been closed before the current
    // `(` does not own this parenthesis (for example the column list in
    // `INSERT INTO t PARTITION (p0) (id)`).
    let last_partition_pos = before.iter().rposition(|t| is_word(t, "PARTITION"))?;
    if matches!(before.get(last_partition_pos + 1), Some(Tok::Open))
        && skip_closed_group(before, last_partition_pos + 1).is_some()
    {
        return None;
    }
    let words: Vec<&str> = before.iter().filter_map(word).collect();
    let last_partition = words.iter().rposition(|w| *w == "PARTITION")?;
    let after = &words[last_partition + 1..];
    let last = words.last().copied().unwrap_or("");
    let prev = words
        .len()
        .checked_sub(2)
        .and_then(|index| words.get(index).copied())
        .unwrap_or("");
    // Partition value lists: `VALUES LESS THAN (expr, ...)` / `VALUES IN (...)`.
    if (last == "THAN" && prev == "LESS") || (last == "IN" && words.contains(&"VALUES")) {
        return Some(ParenOwner::PartitionValues);
    }
    let unmatched_before = unmatched_opens(before);
    // Nested parenthesis inside an already-open partition definition list
    // (for example a parenthesized subpartition definition).
    if !unmatched_before.is_empty() {
        return Some(ParenOwner::PartitionDefinition);
    }
    // `... SUBPARTITIONS n (PARTITION p0 ...)`
    if words.iter().any(|w| *w == "SUBPARTITIONS")
        && matches!(before.last(), Some(Tok::Word(w)) if w.chars().all(|c| c.is_ascii_digit()))
    {
        return Some(ParenOwner::PartitionDefinition);
    }
    if after.first() == Some(&"BY") {
        if matches!(before.last(), Some(Tok::Close)) {
            // After `PARTITION BY kind (expr)` the next `(` is the partition
            // definition list, not the partitioning expression.
            return Some(ParenOwner::PartitionDefinition);
        }
        // PARTITION BY kind ( ... )
        if after.iter().any(|w| matches!(*w, "COLUMNS" | "KEY")) {
            return Some(ParenOwner::PartitionColumns);
        }
        if after.iter().any(|w| matches!(*w, "HASH" | "RANGE" | "LIST")) {
            return Some(ParenOwner::PartitionExpression);
        }
        return Some(ParenOwner::PartitionExpression);
    }
    if after.is_empty() || after.iter().all(|w| matches!(*w, "PARTITIONS" | "ALL" | "SUB" | "SUBPARTITION" | "BY" | "LINEAR" | "HASH" | "KEY")) {
        if after.is_empty()
            && words.len() >= 2
            && matches!(words[words.len() - 2], "ADD" | "REORGANIZE" | "INTO")
        {
            return Some(ParenOwner::PartitionDefinition);
        }
        // table factor PARTITION (names) / INSERT/LOAD PARTITION (names)
        return Some(ParenOwner::PartitionList);
    }
    if after.first().is_some_and(|w| matches!(*w, "ADD" | "REORGANIZE" | "INTO")) || words.contains(&"INTO") {
        return Some(ParenOwner::PartitionDefinition);
    }
    if after.iter().any(|w| matches!(*w, "SUBPARTITION")) {
        if after.iter().any(|w| matches!(*w, "COLUMNS" | "KEY")) {
            return Some(ParenOwner::PartitionColumns);
        }
        return Some(ParenOwner::PartitionExpression);
    }
    Some(ParenOwner::PartitionDefinition)
}

// ---------------------------------------------------------------------------
// Table definition / routine / window helpers
// ---------------------------------------------------------------------------

fn routine_params_clause(inner: &[Tok], outer: &[Tok], dialect: Option<Dialect>) -> &'static str {
    let is_function = outer.iter().any(|t| is_word(t, "FUNCTION"));
    let items = split_top_items(inner);
    let words = top_words(&items);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return if is_function {
            "mysql-routine-params"
        } else {
            "mysql-routine-params"
        };
    }
    let last = *words.last().unwrap_or(&"");
    if last == "DEFAULT" {
        return "mysql-expression";
    }
    if matches!(last, "IN" | "OUT" | "INOUT") {
        return "mysql-routine-param-name";
    }
    if matches!(current.last(), Some(Tok::Open)) || current.last().is_some_and(|t| is_word(t, "VARCHAR") || is_word(t, "DECIMAL")) {
        return NO_SUGGEST;
    }
    // `IN id ` / `id ` -> data types; after type -> parameter tail.
    if words.len() <= 1 || (words.len() == 2 && matches!(words[0], "IN" | "OUT" | "INOUT")) {
        return "mysql-data-type";
    }
    if words.len() == 2 && !matches!(words[0], "IN" | "OUT" | "INOUT") {
        return if is_function {
            if is_mariadb(dialect) {
                "mysql-routine-param-tail"
            } else {
                NO_SUGGEST
            }
        } else if is_mariadb(dialect) {
            "mysql-routine-param-tail"
        } else {
            NO_SUGGEST
        };
    }
    let _ = last;
    if is_mariadb(dialect) {
        "mysql-routine-param-tail"
    } else {
        NO_SUGGEST
    }
}

fn window_spec_paren(inner: &[Tok]) -> &'static str {
    let items = split_top_items(inner);
    let current = current_item(&items);
    let words = top_words(&items);
    if current.is_empty() {
        return "mysql-window-spec";
    }
    if matches!(current.last(), Some(Tok::Open)) {
        return "mysql-expression";
    }
    let top = top_level_word_positions(current);
    if let Some(frame_index) = top.iter().rposition(|(_, word)| matches!(*word, "ROWS" | "RANGE")) {
        let frame_start = top[frame_index].0;
        let frame_words: Vec<&str> = top[frame_index + 1..]
            .iter()
            .map(|(_, word)| *word)
            .collect();
        let frame_tokens = &current[frame_start + 1..];
        match frame_words.last().copied() {
            None => return "mysql-window-frame",
            Some("BETWEEN") => return "mysql-window-frame-bound",
            Some("AND") => return "mysql-window-frame-tail",
            Some("EXCLUDE") => return "mysql-window-exclude",
            Some("UNBOUNDED") => return "mysql-window-frame-unbounded",
            Some("CURRENT") => return "mysql-window-frame-current",
            Some("PRECEDING" | "FOLLOWING" | "ROW") => {
                if frame_words.iter().any(|word| *word == "BETWEEN")
                    && !frame_words.iter().any(|word| *word == "AND")
                {
                    return "mysql-window-frame-and";
                }
                return "mysql-window-frame-complete";
            }
            _ => {}
        }
        if let Some(Tok::Word(word)) = frame_tokens.last() {
            if !word.is_empty()
                && word
                    .chars()
                    .all(|character| character.is_ascii_digit() || character == '.')
            {
                return "mysql-window-frame-offset";
            }
        }
        return "mysql-window-frame";
    }
    let last = *words.last().unwrap_or(&"");
    let last_tok = current.last();
    if matches!(last_tok, Some(Tok::Word(_)) | Some(Tok::Close) | Some(Tok::String)) {
        match last {
            "PARTITION" | "ORDER" | "BY" => return "mysql-window-spec-columns",
            "COLUMNS" => return "mysql-window-spec-columns",
            _ => {}
        }
    }
    if matches!(current.last(), Some(Tok::Comma)) {
        return "mysql-window-spec-columns";
    }
    // ORDER BY <expr> inside a window spec → ASC/DESC / frame clause.
    if words.iter().any(|w| *w == "ORDER")
        && matches!(
            current.last(),
            Some(Tok::Word(_) | Tok::Close | Tok::String)
        )
        && !matches!(last, "ORDER" | "BY" | "PARTITION")
    {
        return "mysql-window-order-tail";
    }
    // PARTITION BY / ORDER BY expression → columns/functions.
    if words.iter().any(|w| matches!(*w, "PARTITION" | "ORDER")) {
        return "mysql-window-spec-columns";
    }
    "mysql-window-spec"
}

fn alter_column_definitions_clause(inner: &[Tok]) -> &'static str {
    let items = split_top_items(inner);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return NO_SUGGEST;
    }
    table_def_paren(inner)
}

fn server_options_clause(inner: &[Tok]) -> &'static str {
    let items = split_top_items(inner);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return "mysql-server-option-name";
    }
    let words = top_words(&items);
    let last = *words.last().unwrap_or(&"");
    if matches!(current.last(), Some(Tok::Eq)) {
        return "mysql-string-value";
    }
    if matches!(current.last(), Some(Tok::String)) {
        return NO_SUGGEST;
    }
    if words.len() == 1 && matches!(current.last(), Some(Tok::Word(_))) {
        return if last == "PORT" {
            NO_SUGGEST
        } else {
            "mysql-string-value"
        };
    }
    if matches!(current.last(), Some(Tok::Word(_))) && words.len() >= 2 {
        return NO_SUGGEST;
    }
    "mysql-server-option-name"
}

fn partition_definitions_clause(inner: &[Tok]) -> &'static str {
    let items = split_top_items(inner);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return "mysql-partition-item-start";
    }
    let top = top_level_word_positions(current);
    let words: Vec<&str> = top.iter().map(|(_, word)| *word).collect();
    if !matches!(words.first(), Some(&"PARTITION") | Some(&"SUBPARTITION")) {
        return "mysql-partition-item-start";
    }
    if words.len() == 1 {
        return NO_SUGGEST;
    }
    if words.len() == 2 {
        return if matches!(current.last(), Some(Tok::Word(_))) {
            "mysql-partition-options"
        } else {
            NO_SUGGEST
        };
    }
    let last_tok = current.last().unwrap_or(&Tok::Comma);
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    if matches!(last_tok, Tok::Eq) {
        return match last {
            "ENGINE" => "mysql-table-engine",
            "TABLESPACE" => "mysql-tablespace-option-name",
            "MAX_ROWS" | "MIN_ROWS" => "mysql-table-option-number",
            "COMMENT" | "DIRECTORY" => "mysql-string-value",
            _ => "mysql-partition-options",
        };
    }
    if matches!(last_tok, Tok::String | Tok::Close) {
        return "mysql-partition-options";
    }
    match last {
        "VALUES" => "mysql-partition-values-kind",
        "LESS" => "mysql-partition-values-than",
        "THAN" => "mysql-partition-values-less-than",
        "IN" if prev == "VALUES" => "mysql-partition-values-open",
        "MAXVALUE" if prev == "THAN" => "mysql-partition-options",
        "STORAGE" => "mysql-partition-engine-keyword",
        "ENGINE" => "mysql-table-engine",
        "COMMENT" | "DIRECTORY" => "mysql-string-value",
        "DATA" | "INDEX" => "mysql-partition-directory-keyword",
        "TABLESPACE" => "mysql-tablespace-option-name",
        "MAX_ROWS" | "MIN_ROWS" => "mysql-table-option-eq",
        _ => "mysql-partition-options",
    }
}

fn json_table_columns_clause(inner: &[Tok]) -> &'static str {
    let items = split_top_items(inner);
    let current = current_item(&items);
    let words = top_words(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return NO_SUGGEST;
    }
    if words.len() == 1 {
        return "mysql-data-type";
    }
    let last = *words.last().unwrap_or(&"");
    if matches!(current.last(), Some(Tok::String)) && last == "PATH" {
        return "mysql-json-table-tail";
    }
    match last {
        "PATH" => "mysql-string-value",
        "DEFAULT" => "mysql-expression",
        "ON" => "mysql-json-table-on",
        _ => "mysql-json-table-tail",
    }
}

// Column name/data parsers -------------------------------------------------

pub(crate) fn is_mysql_table_clause(clause: &str) -> bool {
    matches!(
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
}

pub(crate) fn is_mysql_column_clause(clause: &str) -> bool {
    matches!(
        clause,
        "mysql-expression"
            | "mysql-create-index-columns"
            | "mysql-index-columns"
            | "mysql-referenced-columns"
            | "mysql-table-def-columns"
            | "mysql-computed-expression"
            | "mysql-alter-column-name"
            | "mysql-alter-table-column-name"
            | "mysql-change-old-column"
            | "mysql-modify-column-name"
            | "mysql-assignment-columns"
            | "mysql-insert-assignment-columns"
            | "mysql-update-set-columns"
            | "mysql-insert-columns"
            | "mysql-load-columns"
            | "mysql-load-set-columns"
            | "mysql-window-spec-columns"
            | "mysql-partition-columns"
            | "mysql-json-table-columns"
            | "mysql-join-using-columns"
            | "mysql-describe-column"
            | "mysql-table-order-columns"
            | "mysql-alter-order-columns"
            | "mysql-dml-order-columns"
            | "mysql-expression-columns"
            | "mysql-index-column-tail"
            | "mysql-window-order-tail"
            | "mysql-grant-columns"
            | "mysql-values-columns"
            | "mysql-handler-where"
    )
}

pub(crate) fn mysql_opens_on_space(clause: &str) -> bool {
    matches!(
        clause,
        "mysql-where-tail"
        | "mysql-group-tail"
        | "mysql-order-tail"
        | "mysql-having-tail"
        | "mysql-limit-tail"
        | "mysql-from-after-source"
        | "mysql-after-join-source"
        | "mysql-insert-after-table"
        | "mysql-insert-after-partition"
        | "mysql-insert-after-columns"
        | "mysql-group-by"
        | "mysql-order-by"
        | "mysql-update-after-table"
        | "mysql-update-set-tail"
        | "mysql-delete-after-table"
        | "mysql-alter-table-action"
        | "mysql-table-options"
        | "mysql-index-options"
        | "mysql-column-options"
        | "mysql-routine-characteristics"
        | "mysql-procedure-characteristics"
        | "mysql-event-tail"
        | "mysql-event-plus-tail"
        | "mysql-grant-after-privilege"
        | "mysql-grant-tail"
        | "mysql-show-keywords"
        | "mysql-show-tables-tail"
        | "mysql-maintenance-tail"
        | "mysql-create-table-tail"
        | "mysql-index-hint-kind"
        | "mysql-index-hint-after-type"
        | "mysql-index-hint-for"
        | "mysql-index-hint-for-order"
        | "mysql-index-hint-for-group"
        | "mysql-index-hint-open"
        | "mysql-for-lock-tail"
        | "mysql-for-lock"
        | "mysql-insert-values-tail"
        | "mysql-insert-values-start"
        | "mysql-create-index-after-name"
        | "mysql-create-index-tail"
        | "mysql-create-index-columns-start"
        | "mysql-create-index-columns"
        | "mysql-index-columns-paren"
        | "mysql-table-def-start"
        | "mysql-trigger-timing"
        | "mysql-trigger-event"
        | "mysql-trigger-for"
        | "mysql-trigger-each"
        | "mysql-trigger-row"
        | "mysql-trigger-order"
        | "mysql-trigger-body"
        | "mysql-event-do-start"
        | "mysql-event-body"
        | "mysql-event-schedule-kind"
        | "mysql-database-create-options"
        | "mysql-database-alter-options"
        | "mysql-alter-table-add"
        | "mysql-alter-table-drop"
        | "mysql-alter-table-alter"
        | "mysql-alter-table-rename"
        | "mysql-partition-by"
        | "mysql-partition-kind"
        | "mysql-partition-tail"
        | "mysql-partition-tail-hash"
        | "mysql-tablespace-option-name"
        | "mysql-table-option-directory"
        | "mysql-union-tables"
        | "mysql-show-where"
        | "mysql-insert-row-alias-tail"
        | "mysql-insert-row-alias-columns-tail"
        | "mysql-insert-set-tail"
        | "mysql-group-concat-tail"
        | "mysql-group-concat-order-tail"
        | "mysql-quantified-open"
        | "mysql-alter-routine-characteristics"
        | "mysql-routine-sql-security-keyword"
        | "mysql-transaction-release"
        | "mysql-transaction-after-chain"
        | "mysql-declare-cursor"
        | "mysql-declare-cursor-after-insensitive"
        | "mysql-declare-cursor-after-scroll"
        | "mysql-revoke-tail"
        | "mysql-grant-after-option"
        | "mysql-partition-action"
        | "mysql-privileges"
        | "mysql-grant-privileges"
        | "mysql-show-create"
        | "mysql-show-columns-from"
        | "mysql-show-like-where"
        | "mysql-set-options"
        | "mysql-set-scope-options"
        | "mysql-set-boolean-value"
        | "mysql-set-isolation-value"
        | "mysql-set-binlog-format-value"
        | "mysql-set-gtid-mode-value"
        | "mysql-set-sql-mode-value"
        | "mysql-set-names-tail"
        | "mysql-set-transaction"
        | "mysql-set-isolation"
        | "mysql-set-isolation-level"
        | "mysql-set-isolation-read"
        | "mysql-set-isolation-repeatable"
        | "mysql-set-transaction-read"
        | "mysql-set-role"
        | "mysql-set-default-role"
        | "mysql-start-transaction"
        | "mysql-start-options"
        | "mysql-transaction-after-commit"
        | "mysql-transaction-after-work"
        | "mysql-transaction-after-and"
        | "mysql-transaction-after-no"
        | "mysql-xa-actions"
        | "mysql-maintenance-verb"
        | "mysql-maintenance-table-keyword"
        | "mysql-show-warnings-tail"
        | "mysql-procedure-name"
        | "mysql-procedure-open"
        | "mysql-procedure-tail"
        | "mysql-subpartition-kind"
        | "mysql-flush-target"
        | "mysql-kill-options"
        | "mysql-reset-options"
        | "mysql-purge-options"
        | "mysql-purge-tail"
        | "mysql-check-tail"
        | "mysql-json-table-tail"
        | "mysql-table-statement-tail"
        | "mysql-table-after-definition"
        | "mysql-index-tail-options"
        | "mysql-routine-params"
        | "mysql-routine-param-name"
        | "mysql-function-returns"
        | "mysql-then"
        | "mysql-program-statement"
        | "mysql-loop-body"
        | "mysql-declare-handler-actions"
        | "mysql-fetch-modes"
        | "mysql-end-kind"
        | "mysql-expression"
        | "mysql-data-type"
        | "mysql-value-expression"
        | "mysql-assignment-operator"
        | "mysql-set-operator"
        | "mysql-explain-format-eq"
        | "mysql-explain-format"
        | "mysql-database-on-only"
        | "mysql-for-lock-after-of"
        | "mysql-for-lock-skip"
        | "mysql-window-frame-and"
        | "mysql-window-frame-tail"
        | "mysql-window-frame-unbounded"
        | "mysql-window-frame-offset"
        | "mysql-window-frame-complete"
        | "mysql-cte-as"
        | "mysql-cte-tail"
        | "mysql-case-then"
        | "mysql-case-tail"
        | "mysql-case-when"
        | "mysql-convert-tail"
        | "mysql-cast-char"
        | "mysql-cast-type"
        | "mysql-charset-name"
        | "mysql-set-var-eq"
        | "mysql-cte-open"
        | "mysql-extract-from"
        | "mysql-interval-unit"
        | "mysql-index-hint-tail"
        | "mysql-column-after-unique"
        | "mysql-fk-references-keyword"
        | "mysql-fk-set-action"
        | "mysql-fk-no-action"
        | "mysql-alter-column-action"
        | "mysql-alter-algorithm-lock-tail"
        | "mysql-alter-order-columns"
        | "mysql-partition-into-keyword"
        | "mysql-partition-with"
        | "mysql-partition-reorganize-open"
        | "mysql-partition-item-start"
        | "mysql-partition-options"
        | "mysql-partition-values-kind"
        | "mysql-partition-values-than"
        | "mysql-partition-values-less-than"
        | "mysql-partition-values-open"
        | "mysql-partition-engine-keyword"
        | "mysql-partition-directory-keyword"
        | "mysql-view-header-after-algorithm"
        | "mysql-view-header-after-definer"
        | "mysql-view-header-after-security"
        | "mysql-create-sql-security"
        | "mysql-create-spatial-ref-system"
        | "mysql-alter-tablespace-options"
        | "mysql-tablespace-add"
        | "mysql-tablespace-drop"
        | "mysql-tablespace-rename"
        | "mysql-alter-server-tail"
        | "mysql-server-options"
        | "mysql-alter-logrp-options"
        | "mysql-logrp-add"
        | "mysql-drop-database-name"
        | "mysql-declare-variable-kind"
        | "mysql-declare-condition-value"
        | "mysql-declare-not-found"
        | "mysql-signal-tail"
        | "mysql-signal-information"
        | "mysql-diagnostics-eq"
        | "mysql-diagnostics-item"
        | "mysql-explain-connection-tail"
        | "mysql-handler-action"
        | "mysql-handler-read-mode"
        | "mysql-handler-index-name"
        | "mysql-handler-values-open"
        | "mysql-handler-tail-keywords"
        | "mysql-handler-where"
        | "mysql-show-profile-options"
        | "mysql-flush-logs"
        | "mysql-flush-tables-tail"
        | "mysql-flush-with-read"
        | "mysql-flush-read-lock"
        | "mysql-reset-persist"
        | "mysql-user-require-tail"
        | "mysql-user-require-and"
        | "mysql-user-password-history"
        | "mysql-user-password-reuse"
        | "mysql-user-password-require"
        | "mysql-grant-with-role"
    )
}

pub(crate) fn mysql_opens_on_open_paren(clause: &str) -> bool {
    matches!(
        clause,
        "mysql-index-hint-after-type"
        | "mysql-index-hint-for"
        | "mysql-insert-values-start"
        | "mysql-join-using-paren"
        | "mysql-index-columns-paren"
        | "mysql-table-def-start"
        | "mysql-index-hint-index"
        | "mysql-index-hint-open"
        | "mysql-create-index-columns"
        | "mysql-index-columns"
        | "mysql-join-using-columns"
        | "mysql-partition-columns"
        | "mysql-load-columns"
        | "mysql-extract-unit"
    )
}

pub(crate) fn mysql_opens_on_equals(clause: &str) -> bool {
    matches!(
        clause,
        "mysql-assignment-operator"
        | "mysql-set-operator"
        | "mysql-index-option-eq"
        | "mysql-table-option-eq"
        | "mysql-explain-format"
        | "mysql-explain-format-eq"
        | "mysql-database-on-only"
    )
}

pub(crate) fn mysql_opens_on_comma(clause: &str) -> bool {
    matches!(
        clause,
        "mysql-create-index-columns"
        | "mysql-index-columns"
        | "mysql-create-table-tail"
        | "mysql-table-options"
        | "mysql-alter-table-action"
        | "mysql-table-def-start"
        | "mysql-insert-values-tail"
        | "mysql-set-options"
        | "mysql-grant-privileges"
        | "mysql-maintenance-tail"
        | "mysql-flush-target"
        | "mysql-index-hint-index"
        | "mysql-join-using-columns"
        | "mysql-load-columns"
        | "mysql-insert-columns"
        | "mysql-index-options"
        | "mysql-column-options"
        | "mysql-for-of-table"
        | "mysql-optimizer-hint-table"
        | "mysql-index-hint-tail"
        | "mysql-alter-order-columns"
        | "mysql-diagnostics-target"
    )
}

// ---------------------------------------------------------------------------
// Statement extractors (used by engine)
// ---------------------------------------------------------------------------

pub(crate) fn mysql_index_target_table(statement: &str) -> Option<String> {
    static INDEX_TARGET_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bCREATE\s+(?:OR\s+REPLACE\s+)?(?:UNIQUE\s+|FULLTEXT\s+|SPATIAL\s+)?INDEX\b.*?\bON\s+([`\w.$]+(?:\s*\.\s*[`\w.$]+)*)"#,
        )
        .expect("mysql index target regex")
    });
    let captures = INDEX_TARGET_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(raw.chars().filter(|c| !c.is_whitespace()).collect())
}

pub(crate) fn mysql_alter_target_table(statement: &str) -> Option<String> {
    static ALTER_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bALTER\s+TABLE\s+(?:IF\s+EXISTS\s+)?([`\w.$]+(?:\s*\.\s*[`\w.$]+)*)"#,
        )
        .expect("mysql alter target regex")
    });
    let captures = ALTER_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(raw.chars().filter(|c| !c.is_whitespace()).collect())
}

pub(crate) fn mysql_handler_target_table(statement: &str) -> Option<String> {
    static HANDLER_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bHANDLER\s+([`\w.$]+(?:\s*\.\s*[`\w.$]+)*)"#,
        )
        .expect("mysql handler target regex")
    });
    let captures = HANDLER_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(raw.chars().filter(|c| !c.is_whitespace()).collect())
}

pub(crate) fn mysql_load_target_table(statement: &str) -> Option<String> {
    static LOAD_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bLOAD\s+(?:DATA|XML)\b.*?\bINTO\s+TABLE\s+([`\w.$]+(?:\s*\.\s*[`\w.$]+)*)"#,
        )
        .expect("mysql load target regex")
    });
    let captures = LOAD_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(raw.chars().filter(|c| !c.is_whitespace()).collect())
}

pub(crate) fn mysql_trigger_target_table(statement: &str) -> Option<String> {
    static TRIGGER_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bCREATE\s+(?:OR\s+REPLACE\s+)?(?:DEFINER\s*=\s*\S+\s+)?TRIGGER\b.*?\bON\s+([`\w.$]+(?:\s*\.\s*[`\w.$]+)*)"#,
        )
        .expect("mysql trigger target regex")
    });
    let captures = TRIGGER_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(raw.chars().filter(|c| !c.is_whitespace()).collect())
}

pub(crate) fn mysql_referenced_table(statement: &str) -> Option<String> {
    static REFERENCES_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)\bREFERENCES\s+([`\w.$]+(?:\s*\.\s*[`\w.$]+)*)"#,
        )
        .expect("mysql references regex")
    });
    let captures = REFERENCES_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(raw.chars().filter(|c| !c.is_whitespace()).collect())
}

pub(crate) fn mysql_create_table_columns(statement: &str) -> Vec<String> {
    let chars: Vec<char> = statement.chars().collect();
    let mut i = 0usize;
    // Find TABLE keyword then the first top-level '('.
    let mut seen_table = false;
    let mut open_index = None;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' || c == '"' || c == '`' {
            let quote = c;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    if i + 1 < chars.len() && chars[i + 1] == quote {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c == '-' && i + 1 < chars.len() && chars[i + 1] == '-' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c.is_alphanumeric() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$'))
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if !seen_table && word.eq_ignore_ascii_case("TABLE") {
                seen_table = true;
            }
            continue;
        }
        if seen_table && c == '(' {
            open_index = Some(i);
            break;
        }
        i += 1;
    }
    let Some(open_index) = open_index else {
        return Vec::new();
    };
    let mut columns = Vec::new();
    let mut depth = 0i32;
    let mut segment_start = true;
    let mut i = open_index + 1;
    let constraint_words = [
        "CONSTRAINT", "PRIMARY", "UNIQUE", "FOREIGN", "CHECK", "DEFAULT", "INDEX", "KEY",
        "FULLTEXT", "SPATIAL",
    ];
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' || c == '"' {
            let quote = c;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    if i + 1 < chars.len() && chars[i + 1] == quote {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            segment_start = false;
            continue;
        }
        if c == '`' {
            if depth == 0 && segment_start {
                segment_start = false;
                i += 1;
                let start = i;
                let mut name = String::new();
                while i < chars.len() {
                    if chars[i] == '`' {
                        if i + 1 < chars.len() && chars[i + 1] == '`' {
                            name.push('`');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    name.push(chars[i]);
                    i += 1;
                }
                let _ = start;
                if !name.is_empty() {
                    columns.push(name);
                }
                continue;
            }
            i += 1;
            while i < chars.len() {
                if chars[i] == '`' {
                    if i + 1 < chars.len() && chars[i + 1] == '`' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        match c {
            '(' => {
                depth += 1;
                segment_start = false;
                i += 1;
            }
            ')' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                i += 1;
            }
            ',' if depth == 0 => {
                segment_start = true;
                i += 1;
            }
            c if depth == 0 && segment_start && (c.is_alphabetic() || c == '_') => {
                segment_start = false;
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$'))
                {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                if !constraint_words.contains(&name.to_ascii_uppercase().as_str()) {
                    columns.push(name);
                }
            }
            c if c.is_whitespace() => i += 1,
            _ => {
                if depth == 0 {
                    segment_start = false;
                }
                i += 1;
            }
        }
    }
    columns
}

pub(crate) fn mysql_table_statement_target(statement: &str) -> Option<String> {
    static TABLE_STATEMENT_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)^\s*TABLE\s+([`\w.$]+(?:\s*\.\s*[`\w.$]+)*)"#)
            .expect("mysql table statement regex")
    });
    let captures = TABLE_STATEMENT_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(raw.chars().filter(|c| !c.is_whitespace()).collect())
}

pub(crate) fn mysql_describe_target_table(statement: &str) -> Option<String> {
    static DESC_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)^\s*(?:DESCRIBE|DESC)\s+([`\w.$]+(?:\s*\.\s*[`\w.$]+)*)"#)
            .expect("mysql describe regex")
    });
    let captures = DESC_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(raw.chars().filter(|c| !c.is_whitespace()).collect())
}

/// Target table for a `PARTITION (...)` / partition-name clause used in
/// SELECT/DML/LOAD/maintenance statements.
pub(crate) fn mysql_partition_target_table(statement: &str) -> Option<String> {
    if let Some(target) = mysql_alter_target_table(statement) {
        return Some(target);
    }
    if let Some(target) = mysql_load_target_table(statement) {
        return Some(target);
    }
    static PARTITION_SOURCE_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?is)(?:^|\b(?:FROM|INTO|UPDATE|TABLE|JOIN))\s+([`\w.$]+(?:\s*\.\s*[`\w.$]+)*)\s+(?:(?:AS\s+[`\w$]+\s+)|(?:[`\w$]+\s+))?PARTITION\s*\("#,
        )
        .expect("mysql partition target regex")
    });
    let captures = PARTITION_SOURCE_RE.captures(statement)?;
    let raw = captures.get(1)?.as_str();
    Some(raw.chars().filter(|c| !c.is_whitespace()).collect())
}
