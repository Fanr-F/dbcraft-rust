use super::*;
use super::states::*;

// --- MERGE ----------------------------------------------------------------

pub(super) fn merge_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn insert_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn update_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn delete_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn bulk_insert_clause(tokens: &[Tok]) -> Option<&'static str> {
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
