use super::*;
use super::states::*;

// ---------------------------------------------------------------------------
// INSERT / REPLACE
// ---------------------------------------------------------------------------

pub(super) fn insert_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let mut i = 1usize;
    // Modifiers
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Word(w) if matches!(w.as_str(), "LOW_PRIORITY" | "DELAYED" | "HIGH_PRIORITY" | "IGNORE") => {
                i += 1;
            }
            Tok::Word(w) if w == "INTO" => {
                i += 1;
                if i >= tokens.len() {
                    return Some("mysql-insert-target-only");
                }
                if matches!(tokens[i], Tok::Word(_)) {
                    // table identifier follows
                    break;
                }
                return Some("mysql-insert-target-only");
            }
            _ => break,
        }
    }
    if i >= tokens.len() {
        return Some("mysql-insert-target");
    }
    // Check if only modifiers typed (cursor right after modifier)
    if matches!(tokens.last(), Some(Tok::Word(w)) if matches!(w.as_str(), "LOW_PRIORITY" | "DELAYED" | "HIGH_PRIORITY" | "IGNORE" | "INTO"))
    {
        return Some("mysql-insert-target");
    }
    // Target table identifier
    let Some(target_end) = skip_identifier(tokens, i) else {
        return Some("mysql-insert-target");
    };
    // If cursor is inside target identifier, clause extraction excludes the
    // fragment, so target_end == tokens.len() means target typed with trailing
    // space or still incomplete; treat as after target.
    let mut rest = &tokens[target_end..];
    if rest.is_empty() {
        return Some("mysql-insert-after-table");
    }
    // PARTITION (...)
    if is_word(&rest[0], "PARTITION") {
        if rest.len() == 1 {
            return Some("mysql-partition-open");
        }
        if !matches!(rest.get(1), Some(Tok::Open)) {
            return Some(NO_SUGGEST);
        }
        let Some(close) = skip_closed_group(rest, 1) else {
            // Inside `PARTITION (...)` is handled by paren_state.
            return Some(NO_SUGGEST);
        };
        rest = &rest[close..];
        if rest.is_empty() {
            return Some("mysql-insert-after-partition");
        }
    }
    match &rest[0] {
        Tok::Open => {
            // Column list: insert_column_list regex handles column completion.
            // Determine if closed.
            if let Some(close) = skip_closed_group(rest, 0) {
                let tail = &rest[close..];
                if tail.is_empty() {
                    return Some("mysql-insert-after-columns");
                }
                return insert_after_columns(tail, dialect, "mysql-insert-values-tail");
            }
            Some("mysql-insert-columns")
        }
        Tok::Word(w) if matches!(w.as_str(), "VALUES" | "VALUE") => {
            insert_values_clause(&rest[1..], dialect, "mysql-insert-values-tail")
        }
        Tok::Word(w) if w == "SET" => {
            if rest.len() == 1 {
                return Some("set");
            }
            insert_set_clause(&rest[1..], dialect)
        }
        Tok::Word(w) if matches!(w.as_str(), "SELECT" | "WITH" | "TABLE") => {
            insert_select_clause(rest, dialect)
        }
        _ => Some(NO_SUGGEST),
    }
}

/// `INSERT ... SELECT ...` may end with `ON DUPLICATE KEY UPDATE`, which must
/// not be mistaken for a JOIN `ON` condition inside the SELECT.
fn insert_select_clause(rest: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let words = top_level_word_positions(rest);
    for (index, &(pos, word)) in words.iter().enumerate() {
        if word == "ON"
            && words.get(index + 1).is_some_and(|(_, w)| *w == "DUPLICATE")
            && words.get(index + 2).is_some_and(|(_, w)| *w == "KEY")
            && words.get(index + 3).is_some_and(|(_, w)| *w == "UPDATE")
        {
            return duplicate_clause(&rest[pos..], dialect);
        }
    }
    let clause = select_clause(rest, dialect);
    if matches!(dialect, Some(Dialect::MariaDb))
        && matches!(
            clause,
            Some(
                "mysql-from-after-source"
                    | "mysql-after-join-source"
                    | "mysql-group-tail"
                    | "mysql-order-tail"
                    | "mysql-having-tail"
                    | "mysql-where-tail"
                    | "mysql-order-by"
                    | "mysql-group-by"
            )
        )
    {
        return Some("mysql-insert-select-tail");
    }
    clause
}

fn insert_after_columns(
    rest: &[Tok],
    dialect: Option<Dialect>,
    values_tail_clause: &'static str,
) -> Option<&'static str> {
    match &rest[0] {
        Tok::Word(w) if matches!(w.as_str(), "VALUES" | "VALUE") => {
            insert_values_clause(&rest[1..], dialect, values_tail_clause)
        }
        Tok::Word(w) if w == "SET" => {
            if rest.len() == 1 {
                return Some("set");
            }
            insert_set_clause(&rest[1..], dialect)
        }
        Tok::Word(w) if matches!(w.as_str(), "SELECT" | "WITH" | "TABLE") => {
            insert_select_clause(rest, dialect)
        }
        _ => Some(NO_SUGGEST),
    }
}

fn insert_values_clause(
    rest: &[Tok],
    dialect: Option<Dialect>,
    complete_clause: &'static str,
) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-insert-values-start");
    }
    // Parse one or more tuples / AS alias / ON DUPLICATE KEY UPDATE / RETURNING.
    let mut pos = 0usize;
    while pos < rest.len() {
        match &rest[pos] {
            Tok::Open => {
                if let Some(close) = skip_closed_group(rest, pos) {
                    pos = close;
                } else {
                    return Some("values");
                }
            }
            Tok::Comma => {
                pos += 1;
                if pos >= rest.len() {
                    return Some("mysql-insert-values-paren");
                }
            }
            Tok::Word(w) if w == "AS" => {
                return insert_row_alias_clause(&rest[pos + 1..], dialect);
            }
            Tok::Word(w) if w == "ON" => return duplicate_clause(&rest[pos..], dialect),
            Tok::Word(w) if w == "RETURNING" => {
                if matches!(w.as_str(), "RETURNING") {
                    return returning_clause(&rest[pos + 1..], dialect);
                }
                return Some(NO_SUGGEST);
            }
            _ => return Some(NO_SUGGEST),
        }
    }
    Some(complete_clause)
}

fn insert_row_alias_clause(tail: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-as-row-alias");
    }
    // row alias then optional column alias list
    let Some(end) = skip_identifier(tail, 0) else {
        return Some("mysql-as-row-alias");
    };
    let after_alias = &tail[end..];
    if after_alias.is_empty() {
        return Some("mysql-insert-row-alias-tail");
    }
    if matches!(after_alias[0], Tok::Open) {
        if let Some(close) = skip_closed_group(after_alias, 0) {
            let tail2 = &after_alias[close..];
            if tail2.is_empty() {
                return Some("mysql-insert-row-alias-columns-tail");
            }
            return duplicate_tail(tail2, dialect);
        }
        return Some("mysql-insert-values-paren");
    }
    duplicate_tail(after_alias, dialect)
}

fn insert_set_clause(tail: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let words = top_level_word_positions(tail);
    if let Some(&(pos, keyword)) = words
        .iter()
        .find(|(_, word)| matches!(*word, "AS" | "ON"))
    {
        let before = &tail[..pos];
        if !before.is_empty()
            && matches!(
                before.last(),
                Some(Tok::Word(_) | Tok::Close | Tok::String)
            )
        {
            if keyword == "ON" {
                return duplicate_clause(&tail[pos..], dialect);
            }
            return insert_row_alias_clause(&tail[pos + 1..], dialect);
        }
    }
    assignment_list_clause(tail, true, "mysql-insert-set-tail")
}

fn duplicate_tail(rest: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-insert-values-tail");
    }
    match &rest[0] {
        Tok::Comma => Some(NO_SUGGEST),
        Tok::Word(w) if w == "ON" => duplicate_clause(rest, dialect),
        Tok::Word(w) if w == "RETURNING" => returning_clause(&rest[1..], dialect),
        _ => Some(NO_SUGGEST),
    }
}

fn duplicate_clause(rest: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let _ = dialect;
    // rest starts with ON [DUPLICATE [KEY [UPDATE ...]]]
    match rest.len() {
        1 => Some("mysql-on-duplicate"),
        2 if is_word(&rest[1], "DUPLICATE") => Some("mysql-on-duplicate-key"),
        3 if is_word(&rest[2], "KEY") => Some("mysql-on-duplicate-update"),
        4 if is_word(&rest[3], "UPDATE") => Some("mysql-assignment-columns"),
        _ => {
            // Validate keywords then assignment list.
            if !is_word(&rest[1], "DUPLICATE") {
                return Some(NO_SUGGEST);
            }
            if rest.len() >= 3 && !is_word(&rest[2], "KEY") {
                return Some(NO_SUGGEST);
            }
            if rest.len() >= 4 && !is_word(&rest[3], "UPDATE") {
                return Some(NO_SUGGEST);
            }
            let tail = &rest[4..];
            if tail.is_empty() {
                return Some("mysql-assignment-columns");
            }
            assignment_list_clause(tail, true, "mysql-insert-assignment-tail")
        }
    }
}

fn returning_clause(rest: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    // MariaDB RETURNING col, ...; reuse returning column clause when type exists.
    if rest.is_empty() {
        return Some("returning");
    }
    // Detect complete expression-ish list and tail.
    let last = rest.last()?;
    if matches!(last, Tok::Close | Tok::Word(_) | Tok::String) && !is_expression_incomplete(last) {
        return Some("returning");
    }
    let _ = dialect;
    Some("returning")
}

fn word_before(tokens: &[Tok], index: usize) -> Option<&str> {
    tokens[..index].iter().rev().find_map(word)
}

fn is_expression_incomplete(token: &Tok) -> bool {
    matches!(token, Tok::Eq | Tok::Comma | Tok::Other(_))
        || matches!(token, Tok::Word(w) if matches!(w.as_str(), "AND" | "OR" | "NOT" | "IS" | "LIKE" | "IN" | "BETWEEN" | "CASE" | "WHEN" | "THEN" | "ELSE" | "AS" | "BY" | "ON" | "DIV" | "MOD" | "BINARY" | "INTERVAL" | "COLLATE"))
}

pub(super) fn replace_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let _ = dialect;
    let mut i = 1usize;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Word(w) if matches!(w.as_str(), "LOW_PRIORITY" | "DELAYED") => i += 1,
            Tok::Word(w) if w == "INTO" => {
                i += 1;
                if i >= tokens.len() {
                    return Some("mysql-replace-target-only");
                }
                break;
            }
            _ => break,
        }
    }
    if i >= tokens.len() {
        if tokens.last().is_some_and(|t| is_word(t, "REPLACE") || is_word(t, "LOW_PRIORITY") || is_word(t, "DELAYED")) {
            return Some("mysql-replace-target");
        }
        return Some("mysql-replace-target");
    }
    let Some(target_end) = skip_identifier(tokens, i) else {
        return Some("mysql-replace-target");
    };
    let rest = &tokens[target_end..];
    if rest.is_empty() {
        return Some("mysql-insert-after-table");
    }
    let mut rest = rest;
    if is_word(&rest[0], "PARTITION") {
        if rest.len() == 1 {
            return Some("mysql-partition-open");
        }
        if !matches!(rest.get(1), Some(Tok::Open)) {
            return Some(NO_SUGGEST);
        }
        let Some(close) = skip_closed_group(rest, 1) else {
            return Some(NO_SUGGEST);
        };
        rest = &rest[close..];
        if rest.is_empty() {
            return Some("mysql-insert-after-partition");
        }
    }
    match &rest[0] {
        Tok::Open => {
            if let Some(close) = skip_closed_group(rest, 0) {
                let tail = &rest[close..];
                if tail.is_empty() {
                    return Some("mysql-replace-tail");
                }
                return insert_after_columns(tail, dialect, "mysql-replace-tail");
            }
            Some("mysql-insert-columns")
        }
        Tok::Word(w) if matches!(w.as_str(), "VALUES" | "VALUE") => {
            insert_values_clause(&rest[1..], dialect, "mysql-replace-tail")
        }
        Tok::Word(w) if w == "SET" => {
            if rest.len() == 1 {
                Some("set")
            } else {
                assignment_list_clause(&rest[1..], true, "mysql-replace-set-tail")
            }
        }
        Tok::Word(w) if matches!(w.as_str(), "SELECT" | "WITH" | "TABLE") => {
            select_clause(rest, dialect)
        }
        _ => Some(NO_SUGGEST),
    }
}

// ---------------------------------------------------------------------------
// UPDATE
// ---------------------------------------------------------------------------

pub(super) fn update_clause(tokens: &[Tok]) -> Option<&'static str> {
    // UPDATE [LOW_PRIORITY] [IGNORE] table_references SET assignment_list...
    let mut i = 1usize;
    while i < tokens.len() {
        if let Tok::Word(w) = &tokens[i] {
            if matches!(w.as_str(), "LOW_PRIORITY" | "IGNORE") {
                i += 1;
                continue;
            }
        }
        break;
    }
    if tokens.last().is_some_and(|t| {
        matches!(word(t), Some("UPDATE" | "LOW_PRIORITY" | "IGNORE"))
    }) {
        return Some("mysql-update-target");
    }
    let set_pos = top_level_word_index(tokens, "SET");
    if let Some(set_pos) = set_pos {
        // Validate there is a target before SET.
        let tail = &tokens[set_pos + 1..];
        if tail.is_empty() {
            return Some("mysql-update-set-columns");
        }
        // If WHERE / ORDER / LIMIT follow the assignment list, let generic
        // scanner handle them.
        if let Some(tail_clause) = update_tail_after_set(tokens, set_pos) {
            return Some(tail_clause);
        }
        return assignment_list_clause(tail, false, "mysql-update-set-tail");
    }
    // No SET yet: analyze table references.
    let tail = &tokens[i..];
    if tail.is_empty() {
        return Some("mysql-update-target");
    }
    // Join keyword states before SET.
    let words = top_level_word_positions(tail);
    if let Some(join) = join_keyword_state(&words) {
        return Some(join);
    }
    // Index hint states.
    if let Some(hint) = update_index_hint_clause(tail) {
        return Some(hint);
    }
    if tail.last().is_some_and(|t| is_word(t, "PARTITION")) {
        return Some("mysql-partition-open");
    }
    // Find last join keyword and source.
    if let Some(join_pos) = words
        .iter()
        .rev()
        .find(|(_, w)| matches!(*w, "JOIN" | "STRAIGHT_JOIN"))
        .map(|(p, _)| *p)
    {
        let source = &tail[join_pos + 1..];
        if source.is_empty() {
            return Some("join");
        }
        if matches!(source.last(), Some(Tok::Comma)) {
            return Some("mysql-update-target-only");
        }
        if let Some(on_pos) = top_level_word_positions(source)
            .iter()
            .find(|(_, word)| *word == "ON")
            .map(|(pos, _)| *pos)
        {
            let condition = &source[on_pos + 1..];
            if condition.is_empty() {
                return Some("on");
            }
            let complete = condition.last().is_some_and(|token| {
                matches!(token, Tok::Word(_) | Tok::Close | Tok::String)
                    && !is_incomplete_expression_keyword(
                        last_word(condition).unwrap_or(""),
                    )
            });
            return Some(if complete {
                "mysql-update-after-table"
            } else {
                "on"
            });
        }
        if update_source_complete(source) {
            return Some(if words.iter().any(|(p, w)| *p < join_pos && *w == "CROSS" || *w == "NATURAL") {
                "mysql-update-after-table"
            } else {
                "mysql-update-join-on"
            });
        }
        if last_word(source).is_some_and(|w| w == "USING") {
            return Some("on");
        }
        return Some(if source.len() <= 1 { "join" } else { "on" });
    }
    if matches!(tail.last(), Some(Tok::Comma)) {
        return Some("mysql-update-target-only");
    }
    if update_source_complete(tail) {
        return Some("mysql-update-after-table");
    }
    if tail.len() <= 1 {
        return Some("mysql-update-target");
    }
    Some("on")
}

fn update_index_hint_clause(tail: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(tail);
    let hint_pos = words
        .iter()
        .rev()
        .find(|(_, w)| matches!(*w, "USE" | "IGNORE" | "FORCE"))
        .map(|(p, _)| *p)?;
    if hint_pos == 0 {
        return None;
    }
    match tail.last()? {
        Tok::Word(w) if matches!(w.as_str(), "USE" | "IGNORE" | "FORCE") => {
            Some("mysql-index-hint-kind")
        }
        Tok::Word(w) if matches!(w.as_str(), "INDEX" | "KEY") => Some("mysql-index-hint-after-type"),
        Tok::Word(w) if w == "FOR" => Some("mysql-index-hint-for"),
        Tok::Word(w) if w == "ORDER" || w == "GROUP" => Some(if w == "ORDER" {
            "mysql-index-hint-for-order"
        } else {
            "mysql-index-hint-for-group"
        }),
        Tok::Word(w) if w == "BY" => Some("mysql-index-hint-open"),
        Tok::Open => Some("mysql-index-hint-index"),
        Tok::Comma => Some("mysql-index-hint-index"),
        _ => None,
    }
}

fn join_keyword_state(words: &[(usize, &str)]) -> Option<&'static str> {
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
            if matches!(prev, Some("LEFT" | "RIGHT")) {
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

fn update_source_complete(source: &[Tok]) -> bool {
    // Table identifier + optional PARTITION / alias / index hints.
    skip_table_source(source) == source.len()
}

fn update_tail_after_set(tokens: &[Tok], set_pos: usize) -> Option<&'static str> {
    // Find top-level WHERE / ORDER BY / LIMIT after SET.
    let words = top_level_word_positions(tokens);
    let mut active: Option<(&str, usize)> = None;
    let mut i = 0;
    while i < words.len() {
        let (pos, word) = words[i];
        if pos <= set_pos {
            i += 1;
            continue;
        }
        if matches!(word, "WHERE" | "LIMIT") {
            active = Some((word, pos));
        } else if word == "ORDER" && words.get(i + 1).is_some_and(|(_, w)| *w == "BY") {
            active = Some(("order by", words[i + 1].0));
            i += 1;
        }
        i += 1;
    }
    let (clause, pos) = active?;
    let tail = &tokens[pos + 1..];
    let compact: Vec<Tok> = tail.to_vec();
    let last_tok = compact.last();
    match clause.to_ascii_lowercase().as_str() {
        "where" => {
            if tail.is_empty() {
                Some("where")
            } else if matches!(last_tok, Some(Tok::Word(_) | Tok::Close | Tok::String))
                && !last_tok.is_some_and(is_expression_incomplete)
            {
                Some("mysql-where-tail")
            } else {
                Some("where")
            }
        }
        "order by" => {
            if tail.is_empty() || matches!(last_tok, Some(Tok::Comma)) {
                Some("mysql-dml-order-columns")
            } else {
                Some("mysql-dml-order-tail")
            }
        }
        "limit" => {
            if matches!(last_tok, Some(Tok::Comma)) || matches!(last_tok, Some(Tok::Word(w)) if w == "OFFSET") {
                Some("mysql-limit-number")
            } else if matches!(last_tok, Some(Tok::Word(_))) {
                Some("mysql-limit-number")
            } else {
                Some("mysql-dml-limit-tail")
            }
        }
        _ => None,
    }
}

fn assignment_list_clause(
    tail: &[Tok],
    insert_style: bool,
    complete_clause: &'static str,
) -> Option<&'static str> {
    let items = split_top_items(tail);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some("mysql-assignment-columns");
    }
    // Determine if current assignment has an operator (Eq).
    let has_eq = current.iter().any(|t| matches!(t, Tok::Eq));
    if !has_eq {
        // LHS still typing or complete; if ends with word/close dotted identifier -> operator
        let last = current.last()?;
        if matches!(last, Tok::Word(_)) {
            let words: Vec<&str> = current.iter().filter_map(word).collect();
            if words.len() == 1 || (words.len() <= 3 && words.contains(&"") ) || current.iter().any(|t| matches!(t, Tok::Dot)) {
                if words.len() <= 2 {
                    return Some("mysql-assignment-operator");
                }
            }
            if words.len() == 1 {
                return Some("mysql-assignment-operator");
            }
            if words.len() == 2 && words[1].chars().all(|c| c.is_ascii_digit()) {
                return Some("mysql-assignment-operator");
            }
        }
        if matches!(last, Tok::Eq) {
            return Some("mysql-expression");
        }
        return Some("mysql-assignment-columns");
    }
    // Has Eq. Find last token after the Eq.
    let last_eq = current.iter().rposition(|t| matches!(t, Tok::Eq)).unwrap_or(0);
    let rhs = &current[last_eq + 1..];
    if rhs.is_empty() {
        return Some("mysql-expression");
    }
    let last = rhs.last()?;
    if is_expression_incomplete(last) {
        return Some("mysql-expression");
    }
    // If the whole item ends with an operator symbol (e.g. `+` before `=`).
    if matches!(last, Tok::Other(_)) {
        return Some("mysql-expression");
    }
    if insert_style
        && matches!(rhs.last(), Some(Tok::Word(_) | Tok::Close | Tok::String))
        && !rhs.is_empty()
    {
        return Some(complete_clause);
    }
    if update_tail_after_set(current, 0).is_some() {
        return Some(complete_clause);
    }
    Some(complete_clause)
}

// ---------------------------------------------------------------------------
// DELETE
// ---------------------------------------------------------------------------

pub(super) fn delete_clause(tokens: &[Tok]) -> Option<&'static str> {
    let mut i = 1usize;
    while i < tokens.len() {
        if let Tok::Word(w) = &tokens[i] {
            if matches!(w.as_str(), "LOW_PRIORITY" | "QUICK" | "IGNORE") {
                i += 1;
                continue;
            }
        }
        break;
    }
    if tokens.last().is_some_and(|t| {
        matches!(
            word(t),
            Some("DELETE" | "LOW_PRIORITY" | "QUICK" | "IGNORE")
        )
    }) {
        return Some("mysql-delete-target");
    }
    let words = top_level_word_positions(tokens);
    let from_positions: Vec<usize> = words
        .iter()
        .filter(|(_, w)| *w == "FROM")
        .map(|(p, _)| *p)
        .collect();
    let using_pos = words
        .iter()
        .rev()
        .find(|(_, w)| *w == "USING")
        .map(|(p, _)| *p)
        .filter(|using| {
            // `... JOIN ... USING (col)` is a join condition, not the
            // multi-table `DELETE FROM ... USING table_references` keyword.
            !words
                .iter()
                .any(|(p, w)| *p < *using && matches!(*w, "JOIN" | "STRAIGHT_JOIN"))
        });
    if let Some(using) = using_pos {
        let after = &tokens[using + 1..];
        if after.is_empty() {
            return Some("mysql-delete-using");
        }
        if matches!(after.last(), Some(Tok::Comma)) {
            return Some("mysql-delete-using");
        }
        // table refs after USING: if complete and tail has WHERE etc, fallthrough
        if words.iter().any(|(p, w)| *p > using && matches!(*w, "WHERE" | "ORDER" | "LIMIT")) {
            return delete_tail_clause(tokens, using);
        }
        if top_level_word_positions(after)
            .iter()
            .any(|(_, word)| matches!(*word, "JOIN" | "STRAIGHT_JOIN"))
        {
            return delete_multi_from_clause(after);
        }
        if update_source_complete(after) {
            return Some("mysql-delete-after-multi");
        }
        return Some("mysql-delete-using");
    }
    let Some(&from_pos) = from_positions.first() else {
        // `DELETE t1, t2 FROM ...` target list before FROM
        let tail = &tokens[i..];
        if matches!(tail.last(), Some(Tok::Comma)) {
            return Some("mysql-delete-target-only");
        }
        // A table identifier followed by whitespace: expect FROM.
        if tail.iter().any(|t| is_word(t, "FROM")) {
            return Some("mysql-delete-using");
        }
        if tail.len() >= 1 && skip_identifier(tail, 0).is_some() {
            if tail.len() == 1 {
                return Some("mysql-delete-before-from");
            }
            // target list with comma / dot-star
            if tail.iter().any(|t| matches!(t, Tok::Comma)) {
                if matches!(tail.last(), Some(Tok::Comma)) {
                    return Some("mysql-delete-target");
                }
                return Some("mysql-delete-before-from");
            }
            return Some("mysql-delete-before-from");
        }
        return Some("mysql-delete-target");
    };
    let is_from_first = from_pos == i; // FROM right after DELETE/modifiers: single or USING form
    if is_from_first {
        let after_from = &tokens[from_pos + 1..];
        if after_from.is_empty() {
            return Some("mysql-delete-from-target");
        }
        // Multi-table USING form: FROM t1, t2 USING ...
        if using_pos.is_some() {
            return delete_multi_from_clause(after_from);
        }
        // Parse table list after FROM until WHERE/ORDER/LIMIT
        if let Some(tail) = delete_where_order_limit_tail(tokens, from_pos) {
            return Some(tail);
        }
        if top_level_word_positions(after_from)
            .iter()
            .any(|(_, word)| matches!(*word, "JOIN" | "STRAIGHT_JOIN"))
        {
            return delete_multi_from_clause(after_from);
        }
        let items = split_top_items_until_keyword(after_from, &["WHERE", "ORDER", "LIMIT"]);
        let current = current_item(&items);
        if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
            return Some("mysql-delete-from-target");
        }
        if matches!(current.last(), Some(Tok::Word(w)) if matches!(w.as_str(), "USING" | "WHERE" | "ORDER" | "LIMIT")) {
            return Some("mysql-delete-from-target");
        }
        if after_from.last().is_some_and(|t| is_word(t, "PARTITION")) {
            return Some("mysql-partition-open");
        }
        if update_source_complete(after_from) {
            return Some("mysql-delete-after-table");
        }
        if let Some(table_end) = skip_identifier(after_from, 0) {
            let mut end = table_end;
            if after_from.get(end).is_some_and(|t| is_word(t, "PARTITION"))
                && matches!(after_from.get(end + 1), Some(Tok::Open))
            {
                if let Some(after_partition) = skip_closed_group(after_from, end + 1) {
                    end = after_partition;
                }
            }
            if end >= after_from.len() {
                return Some("mysql-delete-after-table");
            }
        }
        return Some("mysql-delete-after-table");
    }
    // Multi-table form 1: DELETE t1[, t2] FROM ...
    let before_from = &tokens[i..from_pos];
    if before_from.is_empty() {
        return Some("mysql-delete-target");
    }
    if matches!(before_from.last(), Some(Tok::Comma)) {
        return Some("mysql-delete-target-only");
    }
    let after_from = &tokens[from_pos + 1..];
    if after_from.is_empty() {
        return Some("mysql-delete-from-target");
    }
    if let Some(tail) = delete_where_order_limit_tail(tokens, from_pos) {
        return Some(tail);
    }
    delete_multi_from_clause(after_from)
}

fn delete_multi_from_clause(after_from: &[Tok]) -> Option<&'static str> {
    if after_from.is_empty() {
        return Some("mysql-delete-from-target");
    }
    let words = top_level_word_positions(after_from);
    if let Some(join) = join_keyword_state(&words) {
        return Some(join);
    }
    if let Some(join_pos) = words.iter().rev().find(|(_, w)| matches!(*w, "JOIN" | "STRAIGHT_JOIN")).map(|(p, _)| *p) {
        let source = &after_from[join_pos + 1..];
        if source.is_empty() {
            return Some("join");
        }
        if let Some(using_pos) = top_level_word_positions(source)
            .iter()
            .find(|(_, word)| *word == "USING")
            .map(|(pos, _)| *pos)
        {
            let condition = &source[using_pos + 1..];
            if condition.is_empty() {
                return Some("mysql-join-using-paren");
            }
            if matches!(condition[0], Tok::Open) {
                if let Some(close) = skip_closed_group(condition, 0) {
                    if close == condition.len() {
                        return Some("mysql-delete-after-multi");
                    }
                }
                return Some("mysql-join-using-columns");
            }
            return Some("mysql-join-using-paren");
        }
        if let Some(on_pos) = top_level_word_positions(source)
            .iter()
            .find(|(_, word)| *word == "ON")
            .map(|(pos, _)| *pos)
        {
            let condition = &source[on_pos + 1..];
            if condition.is_empty() {
                return Some("on");
            }
            let complete = condition.last().is_some_and(|token| {
                matches!(token, Tok::Word(_) | Tok::Close | Tok::String)
                    && !is_incomplete_expression_keyword(
                        last_word(condition).unwrap_or(""),
                    )
            });
            return Some(if complete {
                "mysql-delete-after-multi"
            } else {
                "on"
            });
        }
        if update_source_complete(source) {
            return Some("mysql-join-on");
        }
        return Some(if source.len() <= 1 { "join" } else { "on" });
    }
    if matches!(after_from.last(), Some(Tok::Comma)) {
        return Some("mysql-delete-from-target");
    }
    if update_source_complete(after_from) {
        return Some("mysql-delete-after-multi");
    }
    if after_from.len() <= 1 {
        return Some("mysql-delete-from-target");
    }
    Some("mysql-delete-after-table")
}

fn delete_where_order_limit_tail(tokens: &[Tok], after_pos: usize) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    let mut active: Option<(&str, usize)> = None;
    let mut i = 0;
    while i < words.len() {
        let (pos, word) = words[i];
        if pos <= after_pos {
            i += 1;
            continue;
        }
        if matches!(word, "WHERE" | "LIMIT") {
            active = Some((word, pos));
        } else if word == "ORDER" && words.get(i + 1).is_some_and(|(_, w)| *w == "BY") {
            active = Some(("ORDER BY", words[i + 1].0));
            i += 1;
        }
        i += 1;
    }
    let (clause, pos) = active?;
    let tail = &tokens[pos + 1..];
    if tail.is_empty() {
        return Some(match clause {
            "WHERE" => "where",
            "ORDER BY" => "order by",
            _ => "mysql-limit-number",
        });
    }
    match clause {
        "WHERE" => {
            let last_tok = tail.last()?;
            if matches!(last_tok, Tok::Word(_) | Tok::Close | Tok::String)
                && !is_expression_incomplete(last_tok)
            {
                Some("mysql-where-tail")
            } else {
                Some("where")
            }
        }
        "ORDER BY" => Some("mysql-dml-order-tail"),
        "LIMIT" => {
            if matches!(tail.last(), Some(Tok::Comma)) {
                Some("mysql-limit-number")
            } else if matches!(tail.last(), Some(Tok::Word(_))) {
                Some("mysql-limit-number")
            } else {
                Some("mysql-dml-limit-tail")
            }
        }
        _ => None,
    }
}

fn delete_tail_clause(tokens: &[Tok], _using: usize) -> Option<&'static str> {
    let words = top_level_word_positions(tokens);
    let last = words.last()?;
    match last.1 {
        "WHERE" => None,
        "LIMIT" => Some("mysql-limit-tail"),
        "ORDER" => Some("mysql-order-by"),
        _ => None,
    }
}

fn split_top_items_until_keyword<'a>(tokens: &'a [Tok], keywords: &[&str]) -> Vec<Vec<Tok>> {
    let mut items = vec![Vec::new()];
    let mut depth = 0i32;
    for token in tokens {
        match token {
            Tok::Open => {
                depth += 1;
                items.last_mut().unwrap().push(token.clone());
            }
            Tok::Close => {
                depth -= 1;
                items.last_mut().unwrap().push(token.clone());
            }
            Tok::Word(w) if depth == 0 && keywords.iter().any(|k| w.eq_ignore_ascii_case(k)) => break,
            Tok::Comma if depth == 0 => items.push(Vec::new()),
            other => items.last_mut().unwrap().push(other.clone()),
        }
    }
    items
}

// ---------------------------------------------------------------------------
// LOAD DATA / LOAD XML
// ---------------------------------------------------------------------------

pub(super) fn load_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-load-target");
    }
    let second = word(&tokens[1])?;
    if !matches!(second, "DATA" | "XML") {
        return Some(NO_SUGGEST);
    }
    let is_xml = second == "XML";
    let rest = &tokens[2..];
    if rest.is_empty() {
        return Some("mysql-load-data-options");
    }
    // Find INFILE token.
    let words = top_level_word_positions(rest);
    let Some(infile_idx) = words.iter().find(|(_, w)| *w == "INFILE").map(|(p, _)| *p) else {
        // Still modifiers
        return load_data_clause(rest, is_xml);
    };
    let after_infile = &rest[infile_idx + 1..];
    if after_infile.is_empty() {
        return Some("mysql-string-value");
    }
    if matches!(after_infile[0], Tok::String) {
        if after_infile.len() == 1 {
            return Some("mysql-load-after-file");
        }
        return load_data_clause(&after_infile[1..], is_xml);
    }
    load_data_clause(after_infile, is_xml)
}

#[allow(unused_assignments)]
fn load_data_clause(tail: &[Tok], is_xml: bool) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-load-data-options");
    }
    // Check INFILE not yet seen (first option stage)
    let words = top_level_word_positions(tail);
    if !words.iter().any(|(_, w)| *w == "INFILE") {
        let last = words.last().map(|(_, w)| *w).unwrap_or("");
        if matches!(last, "LOAD" | "DATA" | "XML" | "LOW_PRIORITY" | "CONCURRENT" | "LOCAL") {
            return Some("mysql-load-data-options");
        }
        if matches!(tail.last(), Some(Tok::String)) {
            // INFILE file was masked before INFILE detection? Not expected, but
            // if mask stripped INFILE? no. Still fall through.
        }
    }
    // Find INTO TABLE
    let into_pos = words.iter().rfind(|(_, w)| *w == "INTO").map(|(p, _)| *p);
    let mut after_table: Option<&[Tok]> = None;
    if let Some(into_pos) = into_pos {
        let after_into = &tail[into_pos + 1..];
        if after_into.is_empty() {
            return Some("mysql-load-into-table");
        }
        if is_word(&after_into[0], "TABLE") {
            let after_table_kw = &after_into[1..];
            if after_table_kw.is_empty() {
                return Some("mysql-load-table");
            }
            let Some(table_end) = skip_identifier(after_table_kw, 0) else {
                return Some("mysql-load-table");
            };
            let rest = &after_table_kw[table_end..];
            if rest.is_empty() {
                return Some("mysql-load-after-table");
            }
            after_table = Some(rest);
        } else {
            return Some("mysql-load-into-table");
        }
    } else {
        // Before INTO TABLE: after file expect REPLACE/IGNORE/INTO
        if tail.iter().any(|t| matches!(t, Tok::String)) {
            let last = last_word(tail).unwrap_or("");
            if matches!(last, "REPLACE" | "IGNORE" | "LOCAL" | "LOW_PRIORITY" | "CONCURRENT") {
                return Some("mysql-load-after-file");
            }
            if matches!(last, "INTO" | "TABLE") {
                return Some("mysql-load-into-table");
            }
            return Some("mysql-load-after-file");
        }
        return Some("mysql-load-data-options");
    }
    let after_table = after_table.unwrap_or(&[]);
    load_after_table_clause(after_table, is_xml)
}

fn load_after_table_clause(tail: &[Tok], is_xml: bool) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-load-after-table");
    }
    // If SET clause exists (and is not `CHARACTER SET`), analyze assignments.
    if let Some(set_pos) = top_level_word_index(tail, "SET") {
        let prev = word_before(tail, set_pos);
        if prev != Some("CHARACTER") {
            let rest = &tail[set_pos + 1..];
            if rest.is_empty() {
                return Some("mysql-load-set-columns");
            }
            return assignment_list_clause(rest, false, "mysql-no-suggest");
        }
    }
    let items = split_top_items(tail);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some("mysql-load-after-table");
    }
    if matches!(current.last(), Some(Tok::Eq)) {
        let option = current.iter().rev().filter_map(word).next().unwrap_or("");
        return Some(match option {
            "CHARACTER" | "SET" | "CHARSET" => "mysql-charset-name",
            _ => "mysql-expression",
        });
    }
    if matches!(current.last(), Some(Tok::String)) {
        // After a string value: return to option tail depending on preceding keyword
        let prev = current.iter().rev().filter_map(word).find(|w| !matches!(*w, "BY")).unwrap_or("");
        if is_xml && prev == "IDENTIFIED" && current.iter().any(|t| is_word(t, "ROWS")) {
            return Some("mysql-load-xml-rows-tail");
        }
        return Some(match prev {
            "TERMINATED" | "STARTING" => "mysql-load-fields-tail",
            "ENCLOSED" | "ESCAPED" => "mysql-load-fields-tail",
            "CHARACTER" | "SET" | "CHARSET" | "COLLATE" => "mysql-load-tail",
            _ => "mysql-load-tail",
        });
    }
    let words = current.iter().filter_map(word).collect::<Vec<_>>();
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    if last == "LINES"
        && words.iter().any(|w| *w == "IGNORE")
        && words.iter().any(|w| w.chars().all(|c| c.is_ascii_digit()))
    {
        return Some("mysql-load-after-ignore-lines");
    }
    match last {
        "PARTITION" => Some("mysql-partition-open"),
        "CHARACTER" => Some("mysql-charset-keyword"),
        "SET" if prev == "CHARACTER" => Some("mysql-charset-name"),
        "CHARSET" => Some("mysql-charset-name"),
        "COLLATE" => Some("mysql-collation-name"),
        "SET" if words.len() == 1 => Some("mysql-load-set-columns"),
        "FIELDS" | "COLUMNS" => Some("mysql-fields-option"),
        "LINES" => {
            if words.iter().any(|word| *word == "IGNORE") && words.len() >= 3 {
                Some("mysql-load-tail")
            } else {
                Some("mysql-lines-option")
            }
        }
        "TERMINATED" | "ENCLOSED" | "ESCAPED" | "STARTING" => Some("mysql-by"),
        "OPTIONALLY" => Some("mysql-optionally-enclosed"),
        "BY" => Some("mysql-string-value"),
        "IGNORE" => {
            if is_numeric_word(&current.last().cloned().unwrap_or(Tok::Comma)) {
                Some("mysql-load-ignore-after-number")
            } else {
                Some("mysql-load-ignore-count")
            }
        }
        "ROWS" => Some("mysql-load-rows"),
        "IDENTIFIED" => Some("mysql-load-identified-by"),
        "TABLE" => Some("mysql-load-table"),
        "REPLACE" | "LOCAL" | "LOW_PRIORITY" | "CONCURRENT" | "INTO" => {
            Some("mysql-load-after-file")
        }
        _ => {
            if is_numeric_word(current.last().unwrap_or(&Tok::Comma)) && words.iter().any(|w| *w == "IGNORE") {
                return Some("mysql-load-ignore-after-number");
            }
            if words.iter().any(|w| *w == "ROWS") && is_xml {
                return Some("mysql-load-rows");
            }
            Some("mysql-load-tail")
        }
    }
}

// ---------------------------------------------------------------------------
// CALL / HANDLER / misc DML
// ---------------------------------------------------------------------------

pub(super) fn call_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("call");
    }
    // CALL sp_name (args)
    let after = &tokens[1..];
    let Some(end) = skip_identifier(after, 0) else {
        return Some("call");
    };
    let rest = &after[end..];
    if rest.is_empty() {
        return Some("call");
    }
    if matches!(rest[0], Tok::Open) {
        if skip_closed_group(rest, 0).is_none() {
            return Some("mysql-expression");
        }
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

pub(super) fn handler_clause(tokens: &[Tok]) -> Option<&'static str> {
    // HANDLER tbl OPEN [AS alias]
    // HANDLER tbl READ index_name { FIRST | NEXT | PREV | LAST | = | <= | >= | < | > } (values) [WHERE ...] [LIMIT ...]
    // HANDLER tbl CLOSE
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-handler-start");
    }
    let Some(end) = skip_identifier(after, 0) else {
        return Some("mysql-handler-start");
    };
    let rest = &after[end..];
    if rest.is_empty() {
        return Some("mysql-handler-action");
    }
    if is_word(&rest[0], "OPEN") {
        let tail = &rest[1..];
        if tail.is_empty() {
            return Some("mysql-handler-as");
        }
        return Some(NO_SUGGEST);
    }
    if is_word(&rest[0], "CLOSE") {
        return Some(NO_SUGGEST);
    }
    if !is_word(&rest[0], "READ") {
        return Some("mysql-handler-action");
    }
    let tail = &rest[1..];
    if tail.is_empty() {
        return Some("mysql-handler-index-name");
    }
    let Some(index_end) = skip_identifier(tail, 0) else {
        return Some("mysql-handler-index-name");
    };
    let after_index = &tail[index_end..];
    if after_index.is_empty() {
        return Some("mysql-handler-read-mode");
    }
    let mode_len = match &after_index[0] {
        Tok::Word(word) if matches!(word.as_str(), "FIRST" | "NEXT" | "PREV" | "LAST") => 1,
        Tok::Eq => 1,
        Tok::Other('<' | '>') => {
            if matches!(after_index.get(1), Some(Tok::Eq)) {
                2
            } else {
                1
            }
        }
        _ => return Some("mysql-handler-read-mode"),
    };
    let mode = &after_index[0];
    let after_mode = &after_index[mode_len..];
    let is_operator = matches!(mode, Tok::Eq | Tok::Other('<' | '>'));
    if is_operator {
        if after_mode.is_empty() {
            return Some("mysql-handler-values-open");
        }
        if !matches!(after_mode[0], Tok::Open) {
            return Some("mysql-handler-values-open");
        }
        let Some(close) = skip_closed_group(after_mode, 0) else {
            return Some("mysql-expression");
        };
        return handler_tail_clause(&after_mode[close..]);
    }
    if after_mode.is_empty() {
        return Some("mysql-handler-tail-keywords");
    }
    handler_tail_clause(after_mode)
}

fn handler_tail_clause(tail: &[Tok]) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-handler-tail-keywords");
    }
    let words = top_level_word_positions(tail);
    let last = words.last().map(|(_, word)| *word).unwrap_or("");
    if last == "LIMIT" {
        return Some(NO_SUGGEST);
    }
    if let Some(where_index) = words.iter().position(|(_, word)| *word == "WHERE") {
        let where_pos = words[where_index].0;
        let after_where = &tail[where_pos + 1..];
        if top_level_word_index(after_where, "LIMIT").is_some() {
            return Some(NO_SUGGEST);
        }
        return Some("mysql-handler-where");
    }
    if last == "WHERE" {
        return Some("mysql-handler-where");
    }
    if is_word(&tail[0], "WHERE") {
        return Some("mysql-handler-where");
    }
    if is_word(&tail[0], "LIMIT") {
        return Some(NO_SUGGEST);
    }
    Some("mysql-handler-tail-keywords")
}

// Re-export helper used by ddl?
