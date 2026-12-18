use super::*;
use super::states::*;

fn is_mariadb_dialect(dialect: Option<Dialect>) -> bool {
    matches!(dialect, Some(Dialect::MariaDb))
}

// ---------------------------------------------------------------------------
// View header: [ALGORITHM = ...] [DEFINER = ...] [SQL SECURITY ...] VIEW
// ---------------------------------------------------------------------------

fn create_view_header_clause(
    tokens: &[Tok],
    dialect: Option<Dialect>,
) -> Option<Option<&'static str>> {
    let mut i = 1usize;
    if tokens.get(i).is_some_and(|token| is_word(token, "OR")) {
        if tokens.get(i + 1).is_some_and(|token| is_word(token, "REPLACE")) {
            i += 2;
        } else {
            return None;
        }
    }
    let first = word(tokens.get(i)?)?;
    if !matches!(first, "ALGORITHM" | "DEFINER" | "SQL" | "VIEW") {
        return None;
    }
    Some(parse_view_header_clause(tokens, i, dialect))
}

fn alter_view_header_clause(
    tokens: &[Tok],
    dialect: Option<Dialect>,
) -> Option<Option<&'static str>> {
    let first = word(tokens.get(1)?)?;
    if !matches!(first, "ALGORITHM" | "DEFINER" | "SQL" | "VIEW") {
        return None;
    }
    Some(parse_view_header_clause(tokens, 1, dialect))
}

fn parse_view_header_clause(
    tokens: &[Tok],
    mut i: usize,
    _dialect: Option<Dialect>,
) -> Option<&'static str> {
    let mut last_modifier = "";
    loop {
        let Some(token) = tokens.get(i) else {
            return Some(match last_modifier {
                "algorithm" => "mysql-view-header-after-algorithm",
                "definer" => "mysql-view-header-after-definer",
                "security" => "mysql-view-header-after-security",
                _ => NO_SUGGEST,
            });
        };
        let Some(current_word) = word(token) else {
            return Some(NO_SUGGEST);
        };
        match current_word {
            "ALGORITHM" => {
                i += 1;
                if matches!(tokens.get(i), Some(Tok::Eq)) {
                    i += 1;
                }
                let Some(value) = tokens.get(i) else {
                    return Some("mysql-view-algorithm");
                };
                if !matches!(word(value), Some("UNDEFINED" | "MERGE" | "TEMPTABLE")) {
                    return Some(NO_SUGGEST);
                }
                i += 1;
                last_modifier = "algorithm";
            }
            "DEFINER" => {
                i += 1;
                if matches!(tokens.get(i), Some(Tok::Eq)) {
                    i += 1;
                }
                if i >= tokens.len() {
                    return Some("mysql-create-definer");
                }
                let start = i;
                while i < tokens.len() {
                    if let Tok::Word(word) = &tokens[i] {
                        if matches!(
                            word.as_str(),
                            "ALGORITHM"
                                | "DEFINER"
                                | "SQL"
                                | "VIEW"
                                | "TABLE"
                                | "PROCEDURE"
                                | "FUNCTION"
                                | "TRIGGER"
                                | "EVENT"
                                | "DATABASE"
                                | "SCHEMA"
                                | "USER"
                                | "ROLE"
                                | "TABLESPACE"
                                | "SERVER"
                                | "LOGFILE"
                                | "REFERENCE"
                                | "TEMPORARY"
                                | "UNIQUE"
                                | "FULLTEXT"
                                | "SPATIAL"
                                | "OR"
                                | "UNDO"
                        ) {
                            break;
                        }
                    }
                    i += 1;
                }
                if i == start {
                    return Some("mysql-create-definer");
                }
                last_modifier = "definer";
            }
            "SQL" => {
                i += 1;
                let Some(security) = tokens.get(i) else {
                    return Some("mysql-create-sql-security");
                };
                if !is_word(security, "SECURITY") {
                    return Some("mysql-create-sql-security");
                }
                i += 1;
                let Some(value) = tokens.get(i) else {
                    return Some("mysql-create-security");
                };
                if !matches!(word(value), Some("DEFINER" | "INVOKER")) {
                    return Some("mysql-create-security");
                }
                i += 1;
                last_modifier = "security";
            }
            "VIEW" => {
                return view_clause(tokens, i);
            }
            "TABLE" | "PROCEDURE" | "FUNCTION" | "TRIGGER" | "EVENT" | "DATABASE"
            | "SCHEMA" | "INDEX" | "USER" | "ROLE" | "TABLESPACE" | "SERVER" | "LOGFILE"
            | "REFERENCE" | "TEMPORARY" | "UNIQUE" | "FULLTEXT" | "SPATIAL" | "OR" | "UNDO" => {
                return None;
            }
            _ => return Some(NO_SUGGEST),
        }
    }
}

// ---------------------------------------------------------------------------
// ALTER TABLESPACE / SERVER / LOGFILE GROUP
// ---------------------------------------------------------------------------

fn alter_tablespace_clause(tokens: &[Tok], tablespace_pos: usize) -> Option<&'static str> {
    let after = &tokens[tablespace_pos + 1..];
    let Some(name_end) = skip_identifier(after, 0) else {
        return Some("mysql-alter-tablespace-name");
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-alter-tablespace-options");
    }
    let words: Vec<&str> = rest.iter().filter_map(word).collect();
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    if matches!(rest.last(), Some(Tok::String)) {
        return Some(NO_SUGGEST);
    }
    if matches!(last, "ENGINE") {
        return Some("mysql-table-engine");
    }
    if last == "ENCRYPTION" {
        return Some("mysql-encryption-value");
    }
    if matches!(last, "AUTOEXTEND_SIZE" | "BANDWIDTH") {
        return Some("mysql-table-option-eq");
    }
    match last {
        "ADD" => Some("mysql-tablespace-add"),
        "DROP" => Some("mysql-tablespace-drop"),
        "RENAME" => Some("mysql-tablespace-rename"),
        "TO" => Some(NO_SUGGEST),
        "DATAFILE" if matches!(prev, "ADD" | "DROP") => Some("mysql-string-value"),
        "WAIT" | "NO_WAIT" => Some(NO_SUGGEST),
        _ => {
            if matches!(rest.last(), Some(Tok::String)) {
                Some(NO_SUGGEST)
            } else if matches!(rest.last(), Some(Tok::Eq)) {
                Some(match prev {
                    "ENGINE" => "mysql-table-engine",
                    "AUTOEXTEND_SIZE" | "BANDWIDTH" => "mysql-table-option-number",
                    "ENCRYPTION" => "mysql-encryption-value",
                    _ => "mysql-alter-tablespace-options",
                })
            } else {
                Some(NO_SUGGEST)
            }
        }
    }
}

fn alter_server_clause(tokens: &[Tok], server_pos: usize) -> Option<&'static str> {
    let after = &tokens[server_pos + 1..];
    let Some(name_end) = skip_identifier(after, 0) else {
        return Some("mysql-alter-server-name");
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-alter-server-tail");
    }
    if last_word(rest) == Some("OPTIONS") {
        return Some("mysql-server-options");
    }
    Some(NO_SUGGEST)
}

fn alter_logfile_clause(tokens: &[Tok], logfile_pos: usize) -> Option<&'static str> {
    let after = &tokens[logfile_pos + 1..];
    if after.is_empty() {
        return Some("mysql-create-logfile");
    }
    if !is_word(&after[0], "GROUP") {
        return Some(NO_SUGGEST);
    }
    let rest = &after[1..];
    let Some(name_end) = skip_identifier(rest, 0) else {
        return Some("mysql-alter-logrp-name");
    };
    let tail = &rest[name_end..];
    if tail.is_empty() {
        return Some("mysql-alter-logrp-options");
    }
    logfile_group_options_clause(tail)
}

fn create_logfile_group_clause(tokens: &[Tok], name_pos: usize) -> Option<&'static str> {
    let after = &tokens[name_pos..];
    let Some(name_end) = skip_identifier(after, 0) else {
        return Some("mysql-tablespace-name");
    };
    let tail = &after[name_end..];
    if tail.is_empty() {
        return Some("mysql-alter-logrp-options");
    }
    logfile_group_options_clause(tail)
}

fn logfile_group_options_clause(tail: &[Tok]) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-alter-logrp-options");
    }
    let mut i = 0usize;
    while i < tail.len() {
        match &tail[i] {
            Tok::Word(word) if word == "ADD" => {
                i += 1;
                if i >= tail.len() || !is_word(&tail[i], "UNDOFILE") {
                    return Some("mysql-logrp-add");
                }
                i += 1;
                if i >= tail.len() {
                    return Some("mysql-string-value");
                }
                match &tail[i] {
                    Tok::String => i += 1,
                    _ => return Some("mysql-string-value"),
                }
            }
            Tok::Word(word) if word == "UNDOFILE" => {
                i += 1;
                if i >= tail.len() {
                    return Some("mysql-string-value");
                }
                match &tail[i] {
                    Tok::String => i += 1,
                    _ => return Some("mysql-string-value"),
                }
            }
            Tok::Word(word)
                if matches!(
                    word.as_str(),
                    "INITIAL_SIZE" | "UNDO_BUFFER_SIZE" | "REDO_BUFFER_SIZE" | "NODEGROUP"
                ) =>
            {
                let keyword = word.as_str();
                i += 1;
                if matches!(tail.get(i), Some(Tok::Eq)) {
                    i += 1;
                } else if i >= tail.len() {
                    return Some("mysql-table-option-eq");
                }
                if i >= tail.len() {
                    return Some("mysql-table-option-number");
                }
                match &tail[i] {
                    Tok::Word(_) | Tok::Other(_) => i += 1,
                    _ => {
                        let _ = keyword;
                        return Some("mysql-table-option-number");
                    }
                }
            }
            Tok::Word(word) if word == "ENGINE" => {
                i += 1;
                if matches!(tail.get(i), Some(Tok::Eq)) {
                    i += 1;
                }
                if i >= tail.len() {
                    return Some("mysql-table-engine");
                }
                match &tail[i] {
                    Tok::Word(_) => i += 1,
                    _ => return Some("mysql-table-engine"),
                }
            }
            Tok::Word(word) if word == "COMMENT" => {
                i += 1;
                if matches!(tail.get(i), Some(Tok::Eq)) {
                    i += 1;
                }
                if i >= tail.len() {
                    return Some("mysql-string-value");
                }
                match &tail[i] {
                    Tok::String => i += 1,
                    _ => return Some("mysql-string-value"),
                }
            }
            Tok::Word(word) if matches!(word.as_str(), "WAIT" | "NO_WAIT") => {
                i += 1;
            }
            _ => return Some(NO_SUGGEST),
        }
    }
    Some("mysql-alter-logrp-options")
}

// ---------------------------------------------------------------------------
// CREATE
// ---------------------------------------------------------------------------

pub(super) fn create_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if let Some(Some(result)) = create_view_header_clause(tokens, dialect) {
        return Some(result);
    }
    // Locate the object keyword, skipping modifiers such as OR REPLACE,
    // TEMPORARY, UNIQUE/FULLTEXT/SPATIAL, DEFINER = ..., ALGORITHM = ..., SQL SECURITY ...
    let mut i = 1usize;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Word(word) => match word.as_str() {
                "OR" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-or");
                    }
                    if !is_word(&tokens[i + 1], "REPLACE") {
                        return Some(NO_SUGGEST);
                    }
                    if i + 2 >= tokens.len() {
                        return Some("mysql-create-or-replace");
                    }
                    i += 2;
                }
                "REPLACE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-or-replace");
                    }
                    i += 1;
                }
                "TEMPORARY" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-temporary");
                    }
                    i += 1;
                }
                "UNIQUE" | "FULLTEXT" | "SPATIAL" => {
                    if i + 1 >= tokens.len() {
                        return Some(match word.as_str() {
                            "UNIQUE" => "mysql-create-unique",
                            "FULLTEXT" => "mysql-create-fulltext",
                            _ => "mysql-create-spatial",
                        });
                    }
                    // CREATE SPATIAL REFERENCE SYSTEM ...
                    if word == "SPATIAL" && is_word(&tokens[i + 1], "REFERENCE") {
                        if i + 2 >= tokens.len() {
                            return Some("mysql-create-spatial-ref-system");
                        }
                        if is_word(&tokens[i + 2], "SYSTEM") {
                            if tokens.len() <= i + 3 {
                                return Some(NO_SUGGEST);
                            }
                            return Some("mysql-spatial-ref-options");
                        }
                        return Some("mysql-create-spatial-ref-system");
                    }
                    if is_word(&tokens[i + 1], "INDEX") {
                        i += 1;
                    } else {
                        return Some(NO_SUGGEST);
                    }
                }
                "ALGORITHM" => {
                    return create_option_value(tokens, i, "mysql-create-algorithm");
                }
                "DEFINER" => {
                    return create_definer_clause(tokens, i);
                }
                "SQL" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-security");
                    }
                    if is_word(&tokens[i + 1], "SECURITY") && i + 2 >= tokens.len() {
                        return Some("mysql-create-security");
                    }
                    i += 2;
                }
                "UNDO" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-undo");
                    }
                    if is_word(&tokens[i + 1], "TABLESPACE") {
                        return create_tablespace_clause(tokens, i + 1);
                    }
                    return Some(NO_SUGGEST);
                }
                "LOGFILE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-logfile");
                    }
                    if is_word(&tokens[i + 1], "GROUP") {
                        if i + 2 >= tokens.len() {
                            return Some("mysql-tablespace-name");
                        }
                        return create_logfile_group_clause(tokens, i + 2);
                    }
                    return Some(NO_SUGGEST);
                }
                "TABLE" => {
                    if i + 1 >= tokens.len() {
                        return Some(NO_SUGGEST);
                    }
                    return create_table_clause(tokens, i);
                }
                "VIEW" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-view-name");
                    }
                    return view_clause(tokens, i);
                }
                "INDEX" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-index-name");
                    }
                    return create_index_clause(tokens, i);
                }
                "DATABASE" | "SCHEMA" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-database-name");
                    }
                    return database_clause(tokens, i, false);
                }
                "PROCEDURE" | "FUNCTION" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-routine-name");
                    }
                    return routine_clause(tokens, i, dialect);
                }
                "TRIGGER" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-trigger-name");
                    }
                    return trigger_clause(tokens, i);
                }
                "EVENT" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-event-name");
                    }
                    return event_clause(tokens, i);
                }
                "USER" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-user-target");
                    }
                    return create_user_clause(tokens, i);
                }
                "ROLE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-role-name");
                    }
                    return role_create_clause(tokens, i);
                }
                "TABLESPACE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-tablespace-name");
                    }
                    return create_tablespace_clause(tokens, i);
                }
                "SERVER" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-server-name");
                    }
                    return create_server_clause(tokens, i);
                }
                "REFERENCE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-spatial-ref");
                    }
                    return Some("mysql-create-spatial-ref");
                }
                "SEQUENCE" if is_mariadb_dialect(dialect) => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-sequence-name");
                    }
                    return sequence_clause(&tokens[i + 1..]);
                }
                _ => return Some(NO_SUGGEST),
            },
            _ => return Some(NO_SUGGEST),
        }
    }
    Some("mysql-create-keywords")
}

fn sequence_clause(after: &[Tok]) -> Option<&'static str> {
    let mut i = 0usize;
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
        return Some("mysql-sequence-name");
    };
    let rest = &after[end..];
    if rest.is_empty() {
        return Some("mysql-sequence-options");
    }
    let words: Vec<&str> = rest.iter().filter_map(word).collect();
    let last = words.last().copied().unwrap_or("");
    if last == "AS" {
        return Some("mysql-sequence-type");
    }
    Some("mysql-sequence-options")
}

fn create_option_value(tokens: &[Tok], keyword_pos: usize, clause: &'static str) -> Option<&'static str> {
    let after = &tokens[keyword_pos + 1..];
    let after = match after.first() {
        Some(Tok::Eq) => &after[1..],
        _ => after,
    };
    if after.is_empty() {
        return Some(clause);
    }
    Some(NO_SUGGEST)
}

fn create_definer_clause(tokens: &[Tok], definer_pos: usize) -> Option<&'static str> {
    let after = &tokens[definer_pos + 1..];
    let after = match after.first() {
        Some(Tok::Eq) => &after[1..],
        _ => after,
    };
    if after.is_empty() {
        return Some("mysql-create-definer");
    }
    // Skip user [@ host] and continue looking for the object keyword.
    if matches!(after.last(), Some(Tok::Word(w)) if w == "CURRENT_USER") {
        // Could be followed by @ host; otherwise still need object keyword.
    }
    let mut i = definer_pos + 1;
    while i < tokens.len() && matches!(tokens[i], Tok::Eq | Tok::Word(_) | Tok::Other('@')) {
        if let Tok::Word(word) = &tokens[i] {
            if matches!(
                word.as_str(),
                "TABLE" | "VIEW" | "PROCEDURE" | "FUNCTION" | "TRIGGER" | "EVENT" | "SQL" | "ALGORITHM"
            ) {
                break;
            }
        }
        i += 1;
    }
    if i < tokens.len() {
        // Continue from the object/SQL token by reusing create_clause on a
        // synthetic slice starting with CREATE.
        let mut synthetic = vec![Tok::Word("CREATE".into())];
        synthetic.extend_from_slice(&tokens[i..]);
        if let Some(clause) = create_clause(&synthetic, None) {
            if clause == "mysql-create-keywords" {
                return Some("mysql-create-keywords");
            }
            if clause == "mysql-create-security" || clause == "mysql-create-algorithm" {
                return Some(clause);
            }
            return Some(clause);
        }
    }
    Some(NO_SUGGEST)
}

// ---------------------------------------------------------------------------
// CREATE TABLE
// ---------------------------------------------------------------------------

fn create_table_clause(tokens: &[Tok], table_pos: usize) -> Option<&'static str> {
    let after = &tokens[table_pos + 1..];
    // Optional IF NOT EXISTS
    let mut i = 0usize;
    if is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if i >= after.len() {
            return Some("mysql-if-not");
        }
        if is_word(&after[i], "NOT") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-not-exists");
            }
        }
        if is_word(&after[i], "EXISTS") {
            i += 1;
            if i >= after.len() {
                return Some(NO_SUGGEST);
            }
        }
    }
    // Table name
    let Some(name_end) = skip_identifier(after, i) else {
        return Some(NO_SUGGEST);
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-create-table-tail");
    }
    if is_word(&rest[0], "LIKE") {
        if rest.len() == 1 {
            return Some("mysql-create-table-like");
        }
        return Some(NO_SUGGEST);
    }
    if is_word(&rest[0], "AS") {
        let body = &rest[1..];
        if body.is_empty() {
            return Some("mysql-view-as");
        }
        return select_clause(body, None);
    }
    if matches!(rest[0], Tok::Open) {
        let close = skip_closed_group(rest, 0);
        if close.is_none() {
            // Unmatched: handled by paren_state TableDef.
            return Some("mysql-table-def-start");
        }
        let after_def = &rest[close.unwrap()..];
        if after_def.is_empty() {
            return Some("mysql-table-after-definition");
        }
        return create_table_tail(after_def);
    }
    // Table options directly after table name
    create_table_tail(rest)
}

fn create_table_tail(tail: &[Tok]) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-table-after-definition");
    }
    {
        let tail_words: Vec<&str> = tail.iter().filter_map(word).collect();
        if tail_words.last() == Some(&"SYSTEM")
            && tail_words.len() >= 2
            && tail_words[tail_words.len() - 2] == "WITH"
        {
            return Some("mysql-with-system");
        }
        if tail_words
            .windows(3)
            .any(|w| w == ["WITH", "SYSTEM", "VERSIONING"])
        {
            return Some("mysql-table-options");
        }
    }
    // CREATE TABLE ... [options] AS SELECT / SELECT ...
    let top = top_level_word_positions(tail);
    if let Some((as_pos, w)) = top.iter().find(|(_, w)| *w == "AS").copied() {
        let body = &tail[as_pos + 1..];
        if body.is_empty() {
            return Some("mysql-view-as");
        }
        if matches!(first_word(body), Some("SELECT" | "WITH" | "TABLE" | "VALUES")) {
            return select_clause(body, None);
        }
        let _ = w;
    }
    if let Some((select_pos, _)) = top
        .iter()
        .find(|(_, w)| matches!(*w, "SELECT" | "WITH" | "TABLE" | "VALUES"))
        .copied()
    {
        return select_clause(&tail[select_pos..], None);
    }
    // Table options are comma separated. Analyze the last option.
    let items = split_top_items(tail);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some("mysql-table-options");
    }
    let original_words: Vec<&str> = current.iter().filter_map(word).collect();
    let last = last_word(current).unwrap_or("");
    let prev = if original_words.len() >= 2 {
        original_words[original_words.len() - 2]
    } else {
        ""
    };
    let ends_with_value = matches!(current.last(), Some(Tok::String));
    if ends_with_value {
        // Find the option keyword before the string.
        let prev = current
            .iter()
            .rev()
            .filter_map(word)
            .find(|w| !matches!(*w, "DEFAULT"))
            .unwrap_or("");
        return match prev {
            "COMMENT" | "COMPRESSION" | "ENCRYPTION" | "ENGINE_ATTRIBUTE"
            | "SECONDARY_ENGINE_ATTRIBUTE" | "DIRECTORY" => Some("mysql-table-options"),
            "CHARACTER" | "SET" | "CHARSET" | "COLLATE" => Some("mysql-table-options"),
            _ => Some("mysql-table-options"),
        };
    }
    // PARTITION options inside CREATE TABLE tail.
    if let Some(part_index) = current.iter().position(|t| is_word(t, "PARTITION")) {
        let partition_words: Vec<&str> = current[part_index..].iter().filter_map(word).collect();
        if partition_words.len() >= 2 && partition_words[1] == "BY" {
            if let Some(clause) = partition_by_clause(&partition_words) {
                return Some(clause);
            }
        }
    }
    if matches!(current.last(), Some(Tok::Eq)) {
        let words: Vec<&str> = current.iter().filter_map(word).collect();
        let option = words.last().copied().unwrap_or("");
        if option == "SET"
            && words
                .len()
                .checked_sub(2)
                .is_some_and(|index| words[index] == "CHARACTER")
        {
            return Some("mysql-charset-name");
        }
        return Some(table_option_value_clause(option));
    }
    if current.iter().any(|t| is_word(t, "=")) {
        // `ENGINE = InnoDB ` -> next option
        return Some("mysql-table-options");
    }
    match last {
        "ENGINE" => Some("mysql-table-engine"),
        "AUTO_INCREMENT" => Some("mysql-table-option-number"),
        "CHARACTER" => Some("mysql-database-character"),
        "SET" if prev == "CHARACTER" => Some("mysql-charset-name"),
        "CHARSET" | "COLLATE" => Some(if last == "COLLATE" {
            "mysql-collation-name"
        } else {
            "mysql-charset-name"
        }),
        "COMMENT" | "COMPRESSION" | "ENCRYPTION" | "ENGINE_ATTRIBUTE"
        | "SECONDARY_ENGINE_ATTRIBUTE" => {
            if last == "ENCRYPTION" {
                Some("mysql-encryption-value")
            } else {
                Some("mysql-string-value")
            }
        }
        "DATA" | "INDEX" => Some("mysql-table-option-directory"),
        "DIRECTORY" => Some("mysql-string-value"),
        "TABLESPACE" => Some("mysql-tablespace-option-name"),
        "ROW_FORMAT" => Some("mysql-row-format"),
        "KEY_BLOCK_SIZE" | "STATS_SAMPLE_PAGES" | "AVG_ROW_LENGTH" | "MAX_ROWS" | "MIN_ROWS"
        | "DELAY_KEY_WRITE" => Some("mysql-table-option-number"),
        "STATS_AUTO_RECALC" | "STATS_PERSISTENT" | "PACK_KEYS" => Some("mysql-collation-option"),
        "CHECKSUM" => Some("mysql-checksum-value"),
        "INSERT_METHOD" => Some("mysql-insert-method"),
        "UNION" => Some("mysql-index-columns-paren"),
        "DEFAULT" => Some("mysql-default-table-option"),
        "PARTITION" => Some("mysql-partition-by"),
        "AS" => Some("mysql-view-as"),
        "SELECT" | "WITH" | "TABLE" | "VALUES" => None,
        "INTO" | "FROM" => Some("mysql-table-options"),
        _ => Some("mysql-table-options"),
    }
}

fn table_option_value_clause(option: &str) -> &'static str {
    match option {
        "ENGINE" => "mysql-table-engine",
        "CHARACTER" | "CHARSET" => "mysql-charset-name",
        "COLLATE" => "mysql-collation-name",
        "ROW_FORMAT" => "mysql-row-format",
        "ENCRYPTION" => "mysql-encryption-value",
        "COMPRESSION" => "mysql-compression-value",
        "DELAY_KEY_WRITE" => "mysql-delay-key-write",
        "STATS_SAMPLE_PAGES" => "mysql-collation-option",
        "PACK_KEYS" => "mysql-pack-keys",
        "CHECKSUM" => "mysql-checksum-value",
        "INSERT_METHOD" => "mysql-insert-method",
        "STATS_AUTO_RECALC" | "STATS_PERSISTENT" => "mysql-collation-option",
        "COMMENT" | "DATA" | "INDEX" | "DIRECTORY" | "ENGINE_ATTRIBUTE"
        | "SECONDARY_ENGINE_ATTRIBUTE" => "mysql-string-value",
        "TABLESPACE" => "mysql-tablespace-option-name",
        "UNION" => "mysql-index-columns-paren",
        "AUTO_INCREMENT" | "KEY_BLOCK_SIZE" | "STATS_SAMPLE_PAGES" | "AVG_ROW_LENGTH"
        | "MAX_ROWS" | "MIN_ROWS" | "DELAY_KEY_WRITE" => {
            "mysql-table-option-number"
        }
        _ => "mysql-string-value",
    }
}

// ---------------------------------------------------------------------------
// Table definition parentheses
// ---------------------------------------------------------------------------

pub(crate) fn table_def_paren(inner: &[Tok]) -> &'static str {
    let items = split_top_items(inner);
    let words = top_words(&items);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return "mysql-table-def-start";
    }
    let first = *words.first().unwrap_or(&"");
    if first == "CONSTRAINT" {
        let (start, prefix) = if words.len() == 1 {
            return "mysql-constraint-kind";
        } else if matches!(words[1], "PRIMARY" | "UNIQUE" | "FOREIGN" | "CHECK") {
            (1, true)
        } else {
            // symbol at words[1]; if only symbol so far, expect kind
            if words.len() == 2 && matches!(current.last(), Some(Tok::Word(_))) {
                return "mysql-constraint-kind";
            }
            (2, false)
        };
        let _ = prefix;
        if start >= words.len() {
            return "mysql-constraint-kind";
        }
        return constraint_clause(&words[start..], current);
    }
    if matches!(
        first,
        "PRIMARY" | "UNIQUE" | "FOREIGN" | "CHECK" | "INDEX" | "KEY" | "FULLTEXT" | "SPATIAL"
    ) {
        return constraint_clause(&words, current);
    }
    // Column definition: col_name data_type [options...]
    if words.len() == 1 {
        return "mysql-data-type";
    }
    // Find whether data type is present; words[1] is type.
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    if matches!(current.last(), Some(Tok::String))
        && matches!(last, "COMMENT" | "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE")
    {
        return "mysql-column-options";
    }
    // Foreign key / references tail inside column definition.
    if words.contains(&"REFERENCES") {
        if let Some(fk) = foreign_key_tail(&words) {
            return fk;
        }
        if matches!(current.last(), Some(Tok::Close)) {
            return "mysql-fk-tail";
        }
        if matches!(current.last(), Some(Tok::Word(_))) {
            return "mysql-fk-ref-paren";
        }
    }
    if words.contains(&"CHECK") {
        if last == "NOT" {
            return "mysql-not-enforced";
        }
        if last == "ENFORCED" || last == "DEFERRED" {
            return "mysql-column-options";
        }
        if matches!(current.last(), Some(Tok::Close)) {
            return "mysql-check-tail";
        }
    }
    if words.contains(&"AS") || words.contains(&"GENERATED") {
        if last == "GENERATED" || last == "ALWAYS" && !words.contains(&"AS") {
            return if last == "GENERATED" {
                "mysql-generated-always"
            } else {
                "mysql-generated-as"
            };
        }
        if last == "AS" && matches!(current.last(), Some(Tok::Word(_))) {
            return "mysql-generated-as";
        }
        if matches!(current.last(), Some(Tok::Close)) {
            if words.iter().any(|w| matches!(*w, "VIRTUAL" | "STORED")) {
                return "mysql-column-options";
            }
            return "mysql-generated-kind";
        }
    }
    match last {
        "NOT" => "mysql-not-null",
        "PRIMARY" => "mysql-primary",
        "KEY" if matches!(prev, "PRIMARY" | "UNIQUE") => "mysql-column-options",
        "UNIQUE" => "mysql-column-after-unique",
        "GENERATED" => "mysql-generated-always",
        "ALWAYS" if prev == "GENERATED" => "mysql-generated-as",
        "AS" if prev == "ALWAYS" => "mysql-generated-as",
        "VIRTUAL" | "STORED" => "mysql-column-options",
        "REFERENCES" => "mysql-fk-references-table",
        "COLLATE" => "mysql-collation-name",
        "CHARACTER" => "mysql-database-character",
        "SET" if prev == "CHARACTER" => "mysql-charset-name",
        "CHARSET" => "mysql-charset-name",
        "COLUMN_FORMAT" => "mysql-column-format",
        "STORAGE" => "mysql-column-storage",
        "COMMENT" => "mysql-string-value",
        "SRID" => "mysql-srid-value",
        "ON" if words.iter().any(|w| matches!(*w, "FOREIGN" | "REFERENCES")) => "mysql-fk-on",
        "ON" => "mysql-column-on",
        "MATCH" => "mysql-fk-match",
        "DEFAULT" => "mysql-expression",
        "CHECK" => "mysql-check-tail",
        "ENFORCED" => "mysql-column-options",
        "CONSTRAINT" => "mysql-column-options",
        "OFFSET" => "mysql-column-options",
        "UPDATE" if prev == "ON" => "mysql-on-update",
        "VISIBLE" | "INVISIBLE" | "AUTO_INCREMENT" | "NULL" => "mysql-column-options",
        "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE" => "mysql-table-option-value-string",
        _ => {
            // If the last token was a type parameter close e.g. VARCHAR(50), we
            // may be at column options.
            if words.len() >= 2 && is_type_word(prev) && matches!(current.last(), Some(Tok::Close)) {
                return "mysql-column-options";
            }
            if words.len() >= 2 {
                "mysql-column-options"
            } else {
                "mysql-data-type"
            }
        }
    }
}

fn is_type_word(word: &str) -> bool {
    matches!(
        word,
        "VARCHAR" | "CHAR" | "INT" | "INTEGER" | "TINYINT" | "SMALLINT" | "MEDIUMINT" | "BIGINT"
            | "DECIMAL" | "DEC" | "NUMERIC" | "FIXED" | "FLOAT" | "DOUBLE" | "REAL" | "BIT"
            | "DATETIME" | "TIMESTAMP" | "TIME" | "YEAR" | "BINARY" | "VARBINARY" | "BLOB"
            | "TEXT" | "ENUM" | "SET" | "JSON" | "GEOMETRY" | "POINT" | "LINESTRING"
            | "POLYGON" | "MULTIPOINT" | "MULTILINESTRING" | "MULTIPOLYGON"
            | "GEOMETRYCOLLECTION" | "VECTOR" | "BOOL" | "BOOLEAN" | "SERIAL"
    )
}

fn index_option_tail_word(last: &str) -> &'static str {
    match last {
        "USING" => "mysql-index-using-type",
        "KEY_BLOCK_SIZE" => "mysql-index-option-key-block",
        "WITH" => "mysql-index-option-with",
        "PARSER" => "mysql-index-parser-name",
        "COMMENT" => "mysql-string-value",
        "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE" => "mysql-index-option-eq",
        "ALGORITHM" => "mysql-index-algorithm",
        "LOCK" => "mysql-index-lock",
        "VISIBLE" | "INVISIBLE" => "mysql-index-options",
        "DEFAULT" | "INPLACE" | "COPY" | "NONE" | "SHARED" | "EXCLUSIVE" => {
            "mysql-index-algo-lock"
        }
        _ => "mysql-index-options",
    }
}

fn constraint_clause(words: &[&str], current: &[Tok]) -> &'static str {
    let Some(&first) = words.first() else {
        return "mysql-constraint-kind";
    };
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    let has_close = current.iter().any(|t| matches!(t, Tok::Close));
    if matches!(current.last(), Some(Tok::String))
        && matches!(last, "COMMENT" | "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE")
    {
        return "mysql-index-options";
    }
    // Index type before the key_part list: `PRIMARY KEY USING ` / `INDEX idx USING BTREE `.
    if !has_close {
        if last == "USING" {
            return "mysql-index-using-type";
        }
        if prev == "USING" && matches!(last, "BTREE" | "HASH") {
            return "mysql-index-columns-paren";
        }
    }
    if has_close
        && matches!(
            first,
            "INDEX" | "KEY" | "UNIQUE" | "PRIMARY" | "FULLTEXT" | "SPATIAL"
        )
    {
        // After the key_part list, remaining words are index options.
        if matches!(last, "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE") {
            if matches!(current.last(), Some(Tok::Eq)) {
                return "mysql-index-option-value";
            }
            if matches!(current.last(), Some(Tok::String)) {
                return "mysql-index-options";
            }
            return "mysql-index-option-eq";
        }
        if matches!(last, "COMMENT" | "USING" | "KEY_BLOCK_SIZE" | "WITH" | "PARSER"
            | "ALGORITHM" | "LOCK" | "VISIBLE" | "INVISIBLE" | "DEFAULT" | "INPLACE"
            | "COPY" | "NONE" | "SHARED" | "EXCLUSIVE")
            && !matches!(last, "INDEX" | "KEY")
        {
            return index_option_tail_word(last);
        }
        if current.last().is_some_and(|t| !matches!(t, Tok::Close | Tok::Word(_) | Tok::String)) {
            return index_option_tail_word(last);
        }
        if matches!(current.last(), Some(Tok::Close)) {
            return "mysql-index-options";
        }
        // Index option value consumed after the key-part list, e.g.
        // `UNIQUE KEY uk (id) USING BTREE ` or `KEY_BLOCK_SIZE = 8 `.
        if matches!(current.last(), Some(Tok::Word(_) | Tok::String)) {
            return "mysql-index-options";
        }
    }
    match first {
        "PRIMARY" => {
            if words.len() == 1 {
                "mysql-primary"
            } else if last == "KEY" {
                if matches!(current.last(), Some(Tok::Word(_))) && words.len() == 2 {
                    // KEY followed by space: may be using or "("
                    "mysql-index-type-or-paren"
                } else {
                    "mysql-index-type-or-paren"
                }
            } else if matches!(current.last(), Some(Tok::Close)) {
                "mysql-index-options"
            } else {
                "mysql-index-options"
            }
        }
        "UNIQUE" => {
            if words.len() == 1 {
                "mysql-key-index-kind"
            } else if last == "INDEX" || last == "KEY" {
                "mysql-index-type-or-paren"
            } else if matches!(current.last(), Some(Tok::Close)) {
                "mysql-index-options"
            } else if matches!(current.last(), Some(Tok::Word(_))) {
                // Could be index name → next is USING / (
                "mysql-index-type-or-paren"
            } else {
                "mysql-index-options"
            }
        }
        "FOREIGN" => {
            if let Some(fk) = foreign_key_tail(words) {
                return fk;
            }
            if words.contains(&"REFERENCES") {
                if close_after_references(current) {
                    return "mysql-fk-tail";
                }
                if matches!(current.last(), Some(Tok::Word(w)) if w != "REFERENCES") {
                    // Table name after REFERENCES typed → expect "(".
                    return "mysql-fk-ref-paren";
                }
                return "mysql-fk-references-table";
            }
            if words.len() == 1 {
                "mysql-foreign"
            } else if last == "KEY" && matches!(current.last(), Some(Tok::Word(_))) && words.len() == 2 {
                "mysql-fk-key-paren"
            } else if matches!(current.last(), Some(Tok::Close)) {
                "mysql-fk-references-keyword"
            } else if has_close && words.len() <= 4 {
                "mysql-fk-references-table"
            } else {
                "mysql-fk-references-table"
            }
        }
        "CHECK" => {
            if matches!(current.last(), Some(Tok::Close)) {
                "mysql-check-tail"
            } else if last == "NOT" {
                "mysql-not-enforced"
            } else {
                "mysql-check-tail"
            }
        }
        "INDEX" | "KEY" | "FULLTEXT" | "SPATIAL" => {
            if matches!(current.last(), Some(Tok::Close)) {
                "mysql-index-options"
            } else if matches!(current.last(), Some(Tok::Open)) {
                "mysql-create-index-columns"
            } else if matches!(current.last(), Some(Tok::Comma)) {
                "mysql-create-index-columns"
            } else if words.len() == 1 {
                "mysql-index-type-or-name"
            } else if words.len() == 2 && matches!(current.last(), Some(Tok::Word(_))) {
                // index name typed
                "mysql-index-type-or-paren"
            } else if last == "USING" {
                "mysql-index-using-type"
            } else if matches!(current.last(), Some(Tok::Word(_))) && prev == "INDEX" {
                "mysql-index-type-or-paren"
            } else {
                "mysql-index-options"
            }
        }
        _ => "mysql-index-options",
    }
}

fn close_after_references(tokens: &[Tok]) -> bool {
    let mut seen = false;
    for token in tokens {
        if is_word(token, "REFERENCES") {
            seen = true;
            continue;
        }
        if seen && matches!(token, Tok::Close) {
            return true;
        }
    }
    false
}

fn foreign_key_tail(words: &[&str]) -> Option<&'static str> {
    let last = *words.last()?;
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    if last == "ON" {
        return Some("mysql-fk-on");
    }
    if prev == "ON" && matches!(last, "DELETE" | "UPDATE") {
        return Some("mysql-fk-on-action");
    }
    if last == "SET" && matches!(prev, "DELETE" | "UPDATE") {
        return Some("mysql-fk-set-action");
    }
    if last == "NO" && matches!(prev, "DELETE" | "UPDATE") {
        return Some("mysql-fk-no-action");
    }
    if last == "MATCH" {
        return Some("mysql-fk-match");
    }
    if words.contains(&"REFERENCES") {
        let reference_index = words.iter().rposition(|word| *word == "REFERENCES")?;
        let after_reference = &words[reference_index + 1..];
        let mut action_name = None;
        let mut action_complete = false;
        let mut action_words: Vec<&str> = Vec::new();
        let mut index = 0usize;
        while index < after_reference.len() {
            if after_reference[index] == "ON"
                && after_reference
                    .get(index + 1)
                    .is_some_and(|word| matches!(*word, "DELETE" | "UPDATE"))
            {
                let name = after_reference[index + 1];
                let start = index + 2;
                let mut end = start;
                while end < after_reference.len() {
                    if after_reference[end] == "ON"
                        && after_reference
                            .get(end + 1)
                            .is_some_and(|word| matches!(*word, "DELETE" | "UPDATE"))
                    {
                        break;
                    }
                    if after_reference[end] == "MATCH" {
                        break;
                    }
                    end += 1;
                }
                let action = &after_reference[start..end];
                let complete = match action {
                    [single] => matches!(*single, "CASCADE" | "RESTRICT"),
                    [first, second] => {
                        (*first == "SET" && matches!(*second, "NULL" | "DEFAULT"))
                            || (*first == "NO" && *second == "ACTION")
                    }
                    _ => false,
                };
                action_name = Some(name);
                action_words = action.to_vec();
                action_complete = complete;
                index = end.max(index + 1);
            } else {
                index += 1;
            }
        }
        if let Some(name) = action_name {
            if action_complete {
                if name == "DELETE"
                    && !after_reference
                        .windows(2)
                        .any(|pair| pair[0] == "ON" && pair[1] == "UPDATE")
                {
                    return Some("mysql-fk-next");
                }
                return Some(NO_SUGGEST);
            }
            if action_words.is_empty() {
                return Some("mysql-fk-on-action");
            }
            return Some(NO_SUGGEST);
        }
        if matches!(last, "FULL" | "PARTIAL" | "SIMPLE") && words.contains(&"MATCH") {
            return Some("mysql-fk-next");
        }
        if last == "REFERENCES" {
            return Some("mysql-fk-references-table");
        }
    }
    if matches!(last, "FULL" | "PARTIAL" | "SIMPLE") && words.contains(&"MATCH") {
        return Some("mysql-fk-tail");
    }
    None
}

// ---------------------------------------------------------------------------
// Indexes
// ---------------------------------------------------------------------------

fn create_index_clause(tokens: &[Tok], index_pos: usize) -> Option<&'static str> {
    let after = &tokens[index_pos + 1..];
    if after.is_empty() {
        return Some("mysql-create-index-name");
    }
    // index name identifier
    let name_end = skip_identifier(after, 0)?;
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-create-index-after-name");
    }
    if is_word(&rest[0], "USING") {
        if rest.len() == 1 {
            return Some("mysql-index-using-type");
        }
        let after_type = &rest[2..];
        if after_type.is_empty() {
            return Some("mysql-create-index-after-name");
        }
        return index_after_on(after_type);
    }
    if is_word(&rest[0], "ON") {
        return index_after_on(&rest[1..]);
    }
    // Unexpected
    Some(NO_SUGGEST)
}

fn index_after_on(after_on: &[Tok]) -> Option<&'static str> {
    if after_on.is_empty() {
        return Some("mysql-create-index-on");
    }
    if is_word(&after_on[0], "ON") {
        return index_after_on(&after_on[1..]);
    }
    let table_end = skip_identifier(after_on, 0)?;
    let rest = &after_on[table_end..];
    if rest.is_empty() {
        return Some("mysql-index-columns-paren");
    }
    if matches!(rest[0], Tok::Open) {
        // open is handled by paren_state IndexColumns; if closed:
        let close = skip_closed_group(rest, 0);
        if close.is_none() {
            return Some("mysql-create-index-columns");
        }
        let tail = &rest[close.unwrap()..];
        if tail.is_empty() {
            return Some("mysql-create-index-tail");
        }
        return index_options_clause(tail);
    }
    Some(NO_SUGGEST)
}

fn index_options_clause(tail: &[Tok]) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-index-options");
    }
    let items = split_top_items(tail);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some("mysql-index-options");
    }
    if matches!(current.last(), Some(Tok::Eq)) {
        let option = current.iter().rev().filter_map(word).next().unwrap_or("");
        return Some(match option {
            "USING" | "TYPE" => "mysql-index-using-type",
            "ALGORITHM" => "mysql-index-algorithm",
            "LOCK" => "mysql-index-lock",
            "KEY_BLOCK_SIZE" | "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE" => "mysql-index-option-value",
            _ => "mysql-index-option-value",
        });
    }
    let last = last_word(current).unwrap_or("");
    let ends_string = matches!(current.last(), Some(Tok::String));
    if ends_string {
        return Some("mysql-index-options");
    }
    match last {
        "USING" => Some("mysql-index-using-type"),
        "KEY_BLOCK_SIZE" => Some("mysql-index-option-key-block"),
        "WITH" => Some("mysql-index-option-with"),
        "PARSER" => Some("mysql-index-parser-name"),
        "COMMENT" => Some("mysql-string-value"),
        "VISIBLE" | "INVISIBLE" => Some("mysql-index-options"),
        "ALGORITHM" => Some("mysql-index-algorithm"),
        "LOCK" => Some("mysql-index-lock"),
        "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE" => {
            Some("mysql-index-option-eq")
        }
        "DEFAULT" | "INPLACE" | "COPY" | "NONE" | "SHARED" | "EXCLUSIVE" => {
            Some("mysql-index-algo-lock")
        }
        _ => Some("mysql-index-options"),
    }
}

fn drop_index_clause(tokens: &[Tok]) -> Option<&'static str> {
    // tokens start with DROP INDEX / DROP KEY? PRD DROP INDEX index_name ON tbl
    let after = &tokens[2..];
    if after.is_empty() {
        return Some("mysql-drop-index-name");
    }
    let name_end = skip_identifier(after, 0)?;
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-drop-index-on");
    }
    if is_word(&rest[0], "ON") {
        let after_on = &rest[1..];
        if after_on.is_empty() {
            return Some("mysql-create-index-on");
        }
        let table_end = skip_identifier(after_on, 0)?;
        let tail = &after_on[table_end..];
        if tail.is_empty() {
            return Some("mysql-drop-index-tail");
        }
        let items = split_top_items(tail);
        let current = current_item(&items);
        if matches!(current.last(), Some(Tok::Eq)) {
            let option = current.iter().rev().filter_map(word).next().unwrap_or("");
            return Some(if option == "ALGORITHM" {
                "mysql-index-algorithm"
            } else {
                "mysql-index-lock"
            });
        }
        if matches!(last_word(current), Some("ALGORITHM")) {
            return Some("mysql-index-algorithm");
        }
        if matches!(last_word(current), Some("LOCK")) {
            return Some("mysql-index-lock");
        }
        return Some("mysql-index-algo-lock");
    }
    Some(NO_SUGGEST)
}

// ---------------------------------------------------------------------------
// Database / view / routine / trigger / event / user
// ---------------------------------------------------------------------------

fn database_clause(tokens: &[Tok], keyword_pos: usize, alter: bool) -> Option<&'static str> {
    let after = &tokens[keyword_pos + 1..];
    let mut i = 0usize;
    if !alter && is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if i >= after.len() {
            return Some("mysql-if-not");
        }
        if is_word(&after[i], "NOT") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-not-exists");
            }
        }
        if is_word(&after[i], "EXISTS") {
            i += 1;
            if i >= after.len() {
                return Some(NO_SUGGEST);
            }
        }
    }
    let Some(name_end) = skip_identifier(after, i) else {
        return Some(NO_SUGGEST);
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        if alter {
            return Some("mysql-database-alter-options");
        }
        return Some("mysql-database-create-options");
    }
    database_options_clause(rest, alter)
}

fn database_options_clause(tail: &[Tok], alter: bool) -> Option<&'static str> {
    if tail.is_empty() {
        return Some(if alter {
            "mysql-database-alter-options"
        } else {
            "mysql-database-create-options"
        });
    }
    let items = split_top_items(tail);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some(if alter {
            "mysql-database-alter-options"
        } else {
            "mysql-database-create-options"
        });
    }
    if matches!(current.last(), Some(Tok::Eq)) {
        let option = current
            .iter()
            .rev()
            .filter_map(word)
            .find(|w| *w != "DEFAULT")
            .unwrap_or("");
        return Some(match option {
            "CHARACTER" | "CHARSET" | "SET" => "mysql-charset-name",
            "COLLATE" => "mysql-collation-name",
            "ENCRYPTION" => "mysql-encryption-value",
            "ONLY" | "READ" => "mysql-database-read-value",
            _ => "mysql-database-option-tail",
        });
    }
    let last = last_word(current).unwrap_or("");
    let prev = {
        let mut words = current.iter().filter_map(word);
        let last = words.next_back();
        let _ = last;
        words.next_back().unwrap_or("")
    };
    match last {
        "DEFAULT" => Some("mysql-database-default"),
        "CHARACTER" | "CHARSET" => Some("mysql-database-character"),
        "COLLATE" => Some("mysql-collation-name"),
        "SET" if prev == "CHARACTER" => Some("mysql-charset-name"),
        "ENCRYPTION" => Some("mysql-encryption-value"),
        "READ" => Some("mysql-database-read"),
        "ONLY" if prev == "READ" => Some("mysql-database-on-only"),
        "0" | "1" => Some("mysql-database-option-tail"),
        _ => {
            if matches!(current.last(), Some(Tok::String)) {
                Some("mysql-database-option-tail")
            } else {
                Some("mysql-database-option-tail")
            }
        }
    }
}

fn view_clause(tokens: &[Tok], view_pos: usize) -> Option<&'static str> {
    let after = &tokens[view_pos + 1..];
    if after.is_empty() {
        return Some("mysql-view-name");
    }
    let name_end = skip_identifier(after, 0)?;
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-view-tail");
    }
    if matches!(rest[0], Tok::Open) {
        if let Some(close) = skip_closed_group(rest, 0) {
            let tail = &rest[close..];
            if tail.is_empty() {
                return Some("mysql-view-after-columns");
            }
            return view_after_name(tail);
        }
        return Some("mysql-view-columns");
    }
    view_after_name(rest)
}

fn view_after_name(tail: &[Tok]) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-view-tail");
    }
    if is_word(&tail[0], "AS") {
        let body = &tail[1..];
        if body.is_empty() {
            return Some("mysql-view-as");
        }
        // Check for trailing WITH [CASCADED|LOCAL] CHECK OPTION.
        if let Some(check) = view_check_suffix(body) {
            return Some(check);
        }
        return select_clause(body, None);
    }
    Some("mysql-view-tail")
}

fn view_check_suffix(body: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(body);
    let len = words.len();
    if len >= 1 && words[len - 1].1 == "WITH" {
        return Some("mysql-view-check");
    }
    if len >= 2 && words[len - 2].1 == "WITH" && matches!(words[len - 1].1, "CASCADED" | "LOCAL") {
        return Some("mysql-view-after-check");
    }
    if len >= 2 && words[len - 2].1 == "WITH" && words[len - 1].1 == "CHECK" {
        return Some("mysql-view-check-option");
    }
    if len >= 3
        && words[len - 3].1 == "WITH"
        && matches!(words[len - 2].1, "CASCADED" | "LOCAL")
        && words[len - 1].1 == "CHECK"
    {
        return Some("mysql-view-check-option");
    }
    if len >= 3
        && words[len - 3].1 == "WITH"
        && words[len - 2].1 == "CHECK"
        && words[len - 1].1 == "OPTION"
    {
        return Some(NO_SUGGEST);
    }
    if len >= 4
        && words[len - 4].1 == "WITH"
        && matches!(words[len - 3].1, "CASCADED" | "LOCAL")
        && words[len - 2].1 == "CHECK"
        && words[len - 1].1 == "OPTION"
    {
        return Some(NO_SUGGEST);
    }
    None
}

fn routine_clause(tokens: &[Tok], kind_pos: usize, dialect: Option<Dialect>) -> Option<&'static str> {
    let is_function = is_word(&tokens[kind_pos], "FUNCTION");
    let after = &tokens[kind_pos + 1..];
    let mut i = 0usize;
    if is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if i >= after.len() {
            return Some("mysql-if-not");
        }
        if is_word(&after[i], "NOT") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-not-exists");
            }
        }
        if is_word(&after[i], "EXISTS") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-routine-name");
            }
        }
    }
    let Some(name_end) = skip_identifier(after, i) else {
        return Some("mysql-routine-name");
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-routine-after-name");
    }
    if matches!(rest[0], Tok::Open) {
        let close = skip_closed_group(rest, 0);
        let Some(close) = close else {
            return Some("mysql-routine-params");
        };
        return routine_after_params(&rest[close..], is_function, dialect);
    }
    if rest[0].is_word_public("RETURNS") {
        return routine_after_returns(&rest[1..], is_function, dialect);
    }
    routine_after_params(rest, is_function, dialect)
}

trait WordExt {
    fn is_word_public(&self, expected: &str) -> bool;
}
impl WordExt for Tok {
    fn is_word_public(&self, expected: &str) -> bool {
        is_word(self, expected)
    }
}

fn routine_after_params(
    tail: &[Tok],
    is_function: bool,
    dialect: Option<Dialect>,
) -> Option<&'static str> {
    if tail.is_empty() {
        return Some(if is_function {
            "mysql-function-returns"
        } else {
            "mysql-procedure-characteristics"
        });
    }
    if is_word(&tail[0], "RETURNS") {
        return routine_after_returns(&tail[1..], is_function, dialect);
    }
    routine_body_clause(tail, is_function, dialect)
}

fn routine_after_returns(
    tail: &[Tok],
    is_function: bool,
    dialect: Option<Dialect>,
) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-data-type");
    }
    // Consume data type identifier (possibly with type parameters).
    let Some(type_end) = skip_identifier(tail, 0) else {
        return Some("mysql-data-type");
    };
    let mut i = type_end;
    // Optional type parameters `(M,D)`.
    if matches!(tail.get(i), Some(Tok::Open)) {
        if let Some(close) = skip_closed_group(tail, i) {
            i = close;
        } else {
            return Some(NO_SUGGEST);
        }
    }
    // Multi-word types: DOUBLE PRECISION, CHARACTER VARYING, etc.
    let rest = &tail[i..];
    if rest.is_empty() {
        return Some("mysql-routine-characteristics");
    }
    // If rest contains body statement/characteristics, handle; else type may
    // have modifiers like UNSIGNED / ZEROFILL / CHARACTER SET / COLLATE.
    if let Some(clause) = routine_body_clause(rest, is_function, dialect) {
        return Some(clause);
    }
    Some("mysql-routine-characteristics")
}

fn routine_body_clause(
    tail: &[Tok],
    is_function: bool,
    dialect: Option<Dialect>,
) -> Option<&'static str> {
    let complete_clause = if is_function {
        "mysql-routine-characteristics"
    } else {
        "mysql-procedure-characteristics"
    };
    if tail.is_empty() {
        return Some(complete_clause);
    }
    // Once any statement starter appears (possibly after characteristics),
    // the routine body has begun; commas inside it must not be treated as
    // characteristic separators.
    let body_start = top_level_word_positions(tail)
        .into_iter()
        .find(|(_, word)| {
            matches!(
                *word,
                "BEGIN"
                    | "SELECT"
                    | "WITH"
                    | "TABLE"
                    | "VALUES"
                    | "INSERT"
                    | "REPLACE"
                    | "UPDATE"
                    | "DELETE"
                    | "SET"
                    | "DECLARE"
                    | "IF"
                    | "CASE"
                    | "LOOP"
                    | "REPEAT"
                    | "WHILE"
                    | "RETURN"
                    | "CALL"
                    | "SIGNAL"
                    | "RESIGNAL"
                    | "GET"
                    | "OPEN"
                    | "FETCH"
                    | "CLOSE"
                    | "LEAVE"
                    | "ITERATE"
                    | "DO"
                    | "START"
                    | "COMMIT"
                    | "ROLLBACK"
            )
        });
    if let Some((body_pos, first)) = body_start {
        let body = &tail[body_pos..];
        return match first {
            "SELECT" | "WITH" | "TABLE" | "VALUES" => select_clause(body, dialect),
            "INSERT" => super::dml::insert_clause(body, dialect),
            "REPLACE" => super::dml::replace_clause(body, dialect),
            "UPDATE" => super::dml::update_clause(body),
            "DELETE" => super::dml::delete_clause(body),
            _ => super::admin::program_clause(body, dialect),
        };
    }
    // Characteristics are a sequence; inspect last words.
    let items = split_top_items(tail);
    let current = current_item(&items);
    let words = top_words(&items);
    if current.is_empty() {
        return Some(complete_clause);
    }
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    if matches!(current.last(), Some(Tok::String)) && last == "COMMENT" {
        return Some(complete_clause);
    }
    match last {
        "RETURNS" => Some("mysql-data-type"),
        "LANGUAGE" => Some("mysql-routine-language"),
        "NOT" => Some("mysql-routine-not-deterministic"),
        "DETERMINISTIC" => Some(complete_clause),
        "CONTAINS" | "NO" => Some("mysql-routine-sql"),
        "READS" | "MODIFIES" => Some("mysql-routine-sql"),
        "SQL" => {
            if prev == "SECURITY" {
                Some("mysql-routine-security")
            } else if matches!(prev, "READS" | "MODIFIES") {
                Some("mysql-routine-sql-data")
            } else if matches!(prev, "CONTAINS" | "NO" | "LANGUAGE") {
                Some(complete_clause)
            } else {
                Some("mysql-routine-sql-security-keyword")
            }
        }
        "COMMENT" => Some(if matches!(current.last(), Some(Tok::String)) {
            complete_clause
        } else {
            "mysql-string-value"
        }),
        "SECURITY" => Some("mysql-routine-security"),
        "DATA" if matches!(prev, "SQL" | "CONTAINS") => Some(complete_clause),
        "DEFINER" | "INVOKER" if prev == "SECURITY" => Some(complete_clause),
        _ => Some(complete_clause),
    }
}

fn trigger_clause(tokens: &[Tok], trigger_pos: usize) -> Option<&'static str> {
    let after = &tokens[trigger_pos + 1..];
    let mut i = 0usize;
    if is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if i >= after.len() {
            return Some("mysql-if-not");
        }
        if is_word(&after[i], "NOT") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-not-exists");
            }
        }
        if is_word(&after[i], "EXISTS") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-trigger-name");
            }
        }
    }
    let Some(name_end) = skip_identifier(after, i) else {
        return Some("mysql-trigger-name");
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-trigger-timing");
    }
    let words = top_level_word_positions(rest);
    let Some(&(_, last)) = words.last() else {
        return Some("mysql-trigger-timing");
    };
    match last {
        "BEFORE" | "AFTER" => Some("mysql-trigger-event"),
        "INSERT" | "UPDATE" | "DELETE" => Some("mysql-trigger-on"),
        "ON" => Some("mysql-create-trigger-on"),
        "FOR" => Some("mysql-trigger-each"),
        "EACH" => Some("mysql-trigger-row"),
        "ROW" => Some("mysql-trigger-order"),
        "FOLLOWS" | "PRECEDES" => Some("mysql-trigger-other"),
        _ => {
            // Table name typed after ON: expect FOR.
            let on_pos = words.iter().position(|(_, w)| *w == "ON");
            if let Some(on_pos) = on_pos {
                let after_on = &rest[on_pos + 1..];
                if let Some(table_end) = skip_identifier(after_on, 0) {
                    if table_end == after_on.len() {
                        return Some("mysql-trigger-for");
                    }
                }
            }
            // After FOR EACH ROW / FOLLOWS other, the trigger body starts.
            if let Some(row_pos) = words.iter().position(|(_, w)| *w == "ROW").map(|i| words[i].0) {
                let mut body = &rest[row_pos + 1..];
                let mut had_order = false;
                if body.first().is_some_and(|t| is_word(t, "FOLLOWS") || is_word(t, "PRECEDES")) {
                    had_order = true;
                    body = &body[1..];
                    if !body.is_empty() {
                        body = &body[1..];
                    }
                }
                if body.is_empty() {
                    return Some(if had_order {
                        "mysql-trigger-body"
                    } else {
                        "mysql-trigger-order"
                    });
                }
                return dispatch_trigger_body(body);
            }
            if tail_contains_word(rest, &["FOLLOWS", "PRECEDES"]) {
                return Some("mysql-trigger-body");
            }
            program_tail(rest, None)
        }
    }
}

fn dispatch_trigger_body(body: &[Tok]) -> Option<&'static str> {
    match first_word(body)? {
        "BEGIN" => {
            if body.len() == 1 {
                return Some("mysql-trigger-body");
            }
            super::admin::program_clause(body, None)
        }
        "SELECT" | "WITH" | "TABLE" | "VALUES" => select_clause(body, None),
        "INSERT" => super::dml::insert_clause(body, None),
        "UPDATE" => super::dml::update_clause(body),
        "DELETE" => super::dml::delete_clause(body),
        "SET" => super::admin::set_clause(body, None),
        "DECLARE" => super::admin::declare_clause(body, None),
        _ => Some("mysql-trigger-body"),
    }
}

fn event_clause(tokens: &[Tok], event_pos: usize) -> Option<&'static str> {
    let after = &tokens[event_pos + 1..];
    let mut i = 0usize;
    if is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if i >= after.len() {
            return Some("mysql-if-not");
        }
        if is_word(&after[i], "NOT") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-not-exists");
            }
        }
        if is_word(&after[i], "EXISTS") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-event-name");
            }
        }
    }
    let Some(name_end) = skip_identifier(after, i) else {
        return Some("mysql-event-name");
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-event-on");
    }
    event_tail_clause(rest)
}

fn event_tail_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-event-tail");
    }
    let words = top_level_word_positions(rest);
    // Once DO appears, delegate the event body to stored-program handling.
    if let Some(&(do_pos, _)) = words.iter().rev().find(|(_, word)| *word == "DO") {
        let body = &rest[do_pos + 1..];
        if body.is_empty() {
            return Some("mysql-event-do-start");
        }
        return super::admin::program_clause(body, None);
    }
    if matches!(rest.last(), Some(Tok::Other('+'))) {
        return Some("mysql-event-plus-tail");
    }
    if let Some(Tok::Word(word)) = rest.last()
        && word == "INTERVAL"
    {
        return Some("mysql-expression");
    }
    let (last_pos, last) = *words.last()?;
    let prev = if words.len() >= 2 {
        words[words.len() - 2].1
    } else {
        ""
    };
    if matches!(rest.last(), Some(Tok::String)) && matches!(last, "AT" | "STARTS" | "ENDS") {
        return Some("mysql-event-tail");
    }
    match last {
        "ON" => {
            if prev == "DISABLE" {
                Some("mysql-event-disable-on")
            } else if words.iter().any(|(_, w)| *w == "SCHEDULE") {
                Some("mysql-event-on-completion")
            } else {
                Some("mysql-event-schedule")
            }
        }
        "SCHEDULE" => Some("mysql-event-schedule-kind"),
        "AT" | "STARTS" | "ENDS" => Some("mysql-expression"),
        "EVERY" => Some(NO_SUGGEST),
        "COMPLETION" => Some("mysql-event-completion-tail"),
        "NOT" if words.len() >= 2 && words[words.len() - 2].1 == "COMPLETION" => {
            Some("mysql-event-preserve")
        }
        "PRESERVE" => Some("mysql-event-tail"),
        "ENABLE" | "DISABLE" => Some("mysql-event-enable-disable"),
        "REPLICA" if words.len() >= 2 && words[words.len() - 2].1 == "ON" => {
            Some("mysql-event-tail")
        }
        "COMMENT" => {
            if matches!(rest.last(), Some(Tok::String)) {
                Some("mysql-event-tail")
            } else {
                Some("mysql-string-value")
            }
        }
        "DO" => Some("mysql-event-do-start"),
        _ => {
            if is_numeric_word(&rest[last_pos]) {
                return Some("mysql-event-interval-unit");
            }
            if matches!(
                rest.last(),
                Some(Tok::Other('+' | '-' | '*' | '/' | '%'))
            ) {
                return Some("mysql-expression");
            }
            // After `EVERY 1 DAY` etc.
            if words.iter().rev().any(|(_, w)| matches!(*w, "YEAR" | "QUARTER" | "MONTH" | "WEEK" | "DAY" | "HOUR" | "MINUTE" | "SECOND" | "MICROSECOND" | "YEAR_MONTH" | "DAY_HOUR" | "DAY_MINUTE" | "DAY_SECOND" | "HOUR_MINUTE" | "HOUR_SECOND" | "MINUTE_SECOND" | "SECOND_MICROSECOND" | "MINUTE_MICROSECOND" | "HOUR_MICROSECOND" | "DAY_MICROSECOND")) {
                return Some("mysql-event-tail");
            }
            if matches!(rest.last(), Some(Tok::String)) {
                return Some("mysql-event-tail");
            }
            Some("mysql-event-tail")
        }
    }
}

fn program_tail(rest: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    // Delegate the last statement keyword to stored-program completion.
    let words = top_level_word_positions(rest);
    if words.is_empty() {
        return Some("mysql-trigger-body");
    }
    let (last_pos, last) = *words.last()?;
    let tail = &rest[last_pos..];
    match last {
        "SELECT" => select_clause(tail, dialect),
        "INSERT" => super::dml::insert_clause(tail, dialect),
        "UPDATE" => super::dml::update_clause(tail),
        "DELETE" => super::dml::delete_clause(tail),
        _ => Some("mysql-trigger-body"),
    }
}

fn skip_user_account(tokens: &[Tok], mut i: usize) -> Option<usize> {
    match tokens.get(i)? {
        Tok::String => i += 1,
        Tok::Word(_) => i += 1,
        _ => return None,
    }
    let at_sign = match tokens.get(i) {
        Some(Tok::Other('@')) => true,
        Some(Tok::Word(w)) => w == "@",
        _ => false,
    };
    if at_sign {
        i += 1;
        match tokens.get(i)? {
            Tok::String | Tok::Word(_) => i += 1,
            _ => return None,
        }
    }
    Some(i)
}

fn create_user_clause(tokens: &[Tok], user_pos: usize) -> Option<&'static str> {
    let after = &tokens[user_pos + 1..];
    let mut i = 0usize;
    if is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if i >= after.len() {
            return Some("mysql-if-not");
        }
        if is_word(&after[i], "NOT") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-not-exists");
            }
        }
        if is_word(&after[i], "EXISTS") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-user-name");
            }
        }
    }
    let rest = &after[i..];
    if rest.is_empty() {
        return Some("mysql-user-name");
    }
    if skip_user_account(rest, 0).is_none() {
        return Some("mysql-user-name");
    }
    user_tail_clause(rest)
}

fn user_tail_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-user-name");
    }
    let items = split_top_items(rest);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some("mysql-user-name");
    }
    let words = top_words(&items);
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    // First item contains just the account `'u'@'%'`.
    if words.is_empty() && current.iter().any(|t| matches!(t, Tok::String)) {
        return Some("mysql-user-tail");
    }
    let has_password = words.iter().any(|word| *word == "PASSWORD");
    let has_require = words.iter().any(|word| *word == "REQUIRE");
    if matches!(current.last(), Some(Tok::String)) {
        if has_require {
            return Some("mysql-user-require-tail");
        }
        return Some("mysql-user-tail");
    }
    if has_password {
        match last {
            "HISTORY" => return Some("mysql-user-password-history"),
            "REUSE" => return Some("mysql-user-password-reuse"),
            "INTERVAL" if words.iter().any(|word| *word == "REUSE") => {
                return Some(NO_SUGGEST);
            }
            "INTERVAL" if words.iter().any(|word| *word == "EXPIRE") => {
                return Some(NO_SUGGEST);
            }
            "REQUIRE" => return Some("mysql-user-password-require"),
            "CURRENT" | "DEFAULT" if words.iter().any(|word| *word == "REQUIRE") => {
                return Some("mysql-user-tail");
            }
            _ => {}
        }
    }
    if has_require {
        match last {
            "REQUIRE" => return Some("mysql-user-require"),
            "AND" => return Some("mysql-user-require-and"),
            "SSL" | "X509" | "NONE" if prev == "REQUIRE" => {
                return Some("mysql-user-require-tail");
            }
            "SSL" | "X509" | "NONE" => return Some("mysql-user-require-tail"),
            "CIPHER" | "ISSUER" | "SUBJECT" => return Some("mysql-string-value"),
            _ => {}
        }
    }
    match last {
        "IDENTIFIED" => Some("mysql-user-identified"),
        "BY" if prev == "IDENTIFIED" => Some("mysql-user-identified-by"),
        "WITH" if prev == "IDENTIFIED" => Some("mysql-user-plugin"),
        "RANDOM" if prev == "BY" => Some("mysql-user-random"),
        "PASSWORD" if prev == "RANDOM" => Some("mysql-user-tail"),
        "WITH" => Some("mysql-user-plugin"),
        "BY" if words.iter().any(|w| *w == "IDENTIFIED") => Some("mysql-string-value"),
        _ if prev == "WITH" => Some("mysql-user-auth-tail"),
        "REQUIRE" => Some("mysql-user-require"),
        "PASSWORD" => Some("mysql-user-password"),
        "EXPIRE" => Some("mysql-user-password-expire"),
        "ACCOUNT" => Some("mysql-user-account"),
        _ => Some("mysql-user-auth"),
    }
}

fn role_create_clause(tokens: &[Tok], role_pos: usize) -> Option<&'static str> {
    let after = &tokens[role_pos + 1..];
    if after.is_empty() {
        return Some("mysql-role-name");
    }
    if is_word(&after[0], "IF") {
        let mut i = 1usize;
        if i >= after.len() {
            return Some("mysql-if-not");
        }
        if !is_word(&after[i], "NOT") {
            return Some("mysql-if-not");
        }
        i += 1;
        if i >= after.len() {
            return Some("mysql-not-exists");
        }
        if !is_word(&after[i], "EXISTS") {
            return Some("mysql-not-exists");
        }
        i += 1;
        if i >= after.len() {
            return Some("mysql-role-name");
        }
        return if matches!(after.last(), Some(Tok::Comma)) {
            Some("mysql-role-name")
        } else {
            Some(NO_SUGGEST)
        };
    }
    if matches!(after.last(), Some(Tok::Comma)) {
        return Some("mysql-role-name");
    }
    Some(NO_SUGGEST)
}

fn create_tablespace_clause(tokens: &[Tok], ts_pos: usize) -> Option<&'static str> {
    let after = &tokens[ts_pos + 1..];
    if after.is_empty() {
        return Some("mysql-tablespace-name");
    }
    let name_end = skip_identifier(after, 0)?;
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-tablespace-tail");
    }
    tablespace_options_clause(rest)
}

fn tablespace_options_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-tablespace-tail");
    }
    let mut i = 0usize;
    while i < rest.len() {
        match &rest[i] {
            Tok::Word(word) if word == "ADD" => {
                i += 1;
                if i >= rest.len() || !is_word(&rest[i], "DATAFILE") {
                    return Some("mysql-datafile-option");
                }
                i += 1;
                if i >= rest.len() {
                    return Some("mysql-string-value");
                }
                match &rest[i] {
                    Tok::String => i += 1,
                    _ => return Some("mysql-string-value"),
                }
            }
            Tok::Word(word) if word == "ENGINE" => {
                i += 1;
                if matches!(rest.get(i), Some(Tok::Eq)) {
                    i += 1;
                }
                if i >= rest.len() {
                    return Some("mysql-engine-option");
                }
                match &rest[i] {
                    Tok::Word(_) => i += 1,
                    _ => return Some("mysql-engine-option"),
                }
            }
            Tok::Word(word) if word == "ENCRYPTION" => {
                i += 1;
                if matches!(rest.get(i), Some(Tok::Eq)) {
                    i += 1;
                }
                if i >= rest.len() {
                    return Some("mysql-encryption-value");
                }
                match &rest[i] {
                    Tok::String => i += 1,
                    _ => return Some("mysql-encryption-value"),
                }
            }
            Tok::Word(word) if word == "COMMENT" => {
                i += 1;
                if matches!(rest.get(i), Some(Tok::Eq)) {
                    i += 1;
                }
                if i >= rest.len() {
                    return Some("mysql-string-value");
                }
                match &rest[i] {
                    Tok::String => i += 1,
                    _ => return Some("mysql-string-value"),
                }
            }
            Tok::Word(word)
                if matches!(word.as_str(), "AUTOEXTEND_SIZE" | "FILE_BLOCK_SIZE") =>
            {
                i += 1;
                if matches!(rest.get(i), Some(Tok::Eq)) {
                    i += 1;
                } else if i >= rest.len() {
                    return Some("mysql-table-option-eq");
                }
                if i >= rest.len() {
                    return Some("mysql-table-option-number");
                }
                match &rest[i] {
                    Tok::Word(_) => i += 1,
                    _ => return Some("mysql-table-option-number"),
                }
            }
            Tok::Word(word)
                if matches!(word.as_str(), "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE") =>
            {
                i += 1;
                if matches!(rest.get(i), Some(Tok::Eq)) {
                    i += 1;
                }
                if i >= rest.len() {
                    return Some("mysql-string-value");
                }
                match &rest[i] {
                    Tok::String => i += 1,
                    _ => return Some("mysql-string-value"),
                }
            }
            Tok::Word(word) if matches!(word.as_str(), "WAIT" | "NO_WAIT") => {
                i += 1;
            }
            _ => return Some(NO_SUGGEST),
        }
    }
    Some("mysql-tablespace-tail")
}

fn create_server_clause(tokens: &[Tok], server_pos: usize) -> Option<&'static str> {
    let after = &tokens[server_pos + 1..];
    if after.is_empty() {
        return Some("mysql-create-server-name");
    }
    let Some(name_end) = skip_identifier(after, 0) else {
        return Some("mysql-create-server-name");
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-server-tail");
    }
    if !is_word(&rest[0], "FOREIGN") {
        return Some(NO_SUGGEST);
    }
    let rest = &rest[1..];
    if rest.is_empty() {
        return Some("mysql-server-data");
    }
    if !is_word(&rest[0], "DATA") {
        return Some(NO_SUGGEST);
    }
    let rest = &rest[1..];
    if rest.is_empty() {
        return Some("mysql-server-wrapper");
    }
    if !is_word(&rest[0], "WRAPPER") {
        return Some(NO_SUGGEST);
    }
    let rest = &rest[1..];
    if rest.is_empty() {
        return Some("mysql-server-wrapper-name");
    }
    let Some(wrapper_end) = skip_identifier(rest, 0) else {
        return Some("mysql-server-wrapper-name");
    };
    let tail = &rest[wrapper_end..];
    if tail.is_empty() {
        return Some("mysql-server-options-keyword");
    }
    if is_word(&tail[0], "OPTIONS") {
        if tail.len() == 1 {
            return Some("mysql-server-options");
        }
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

// ---------------------------------------------------------------------------
// ALTER
// ---------------------------------------------------------------------------

pub(super) fn alter_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if let Some(result) = alter_view_header_clause(tokens, dialect) {
        return result;
    }
    // Skip optional DEFINER = ... / ALGORITHM = ... / SQL SECURITY ... before VIEW.
    let mut i = 1usize;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Word(word) => match word.as_str() {
                "ALGORITHM" => {
                    let clause =
                        create_option_value(tokens, i, "mysql-create-algorithm");
                    if let Some(clause) = clause {
                        if clause != NO_SUGGEST {
                            return Some(clause);
                        }
                    }
                    return Some("mysql-create-algorithm");
                }
                "DEFINER" => {
                    return create_definer_clause(tokens, i);
                }
                "SQL" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-security");
                    }
                    if is_word(&tokens[i + 1], "SECURITY") && i + 2 >= tokens.len() {
                        return Some("mysql-create-security");
                    }
                    i += 2;
                }
                "TABLE" => {
                    if i + 1 >= tokens.len() {
                        return Some("alter-table-name");
                    }
                    return alter_table_clause(tokens, i, dialect);
                }
                "VIEW" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-view-name");
                    }
                    return view_clause(tokens, i);
                }
                "DATABASE" | "SCHEMA" => {
                    if i + 1 >= tokens.len() {
                        return Some("alter-database-name");
                    }
                    return database_clause(tokens, i, true);
                }
                "PROCEDURE" | "FUNCTION" => {
                    if i + 1 >= tokens.len() {
                        return Some(if word == "PROCEDURE" {
                            "alter-procedure-name"
                        } else {
                            "alter-function-name"
                        });
                    }
                    return alter_routine_clause(tokens, i);
                }
                "EVENT" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-alter-event-name");
                    }
                    return alter_event_clause(tokens, i);
                }
                "USER" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-existing-user-name");
                    }
                    return alter_user_clause(tokens, i);
                }
                "INSTANCE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-instance-options");
                    }
                    return instance_clause(tokens, i);
                }
                "TABLESPACE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-alter-tablespace-name");
                    }
                    return alter_tablespace_clause(tokens, i);
                }
                "SEQUENCE" if is_mariadb_dialect(dialect) => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-sequence-name");
                    }
                    return sequence_alter_clause(&tokens[i + 1..]);
                }
                "SERVER" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-alter-server-name");
                    }
                    return alter_server_clause(tokens, i);
                }
                "LOGFILE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-create-logfile");
                    }
                    if is_word(&tokens[i + 1], "GROUP") {
                        if i + 2 >= tokens.len() {
                            return Some("mysql-alter-logrp-name");
                        }
                        return alter_logfile_clause(tokens, i);
                    }
                    return Some(NO_SUGGEST);
                }
                "REFERENCE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-tablespace-name");
                    }
                    return Some(NO_SUGGEST);
                }
                "TRIGGER" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-trigger-name");
                    }
                    return Some(NO_SUGGEST);
                }
                "ROLE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-existing-role-name");
                    }
                    return Some(NO_SUGGEST);
                }
                _ => return Some(NO_SUGGEST),
            },
            _ => return Some(NO_SUGGEST),
        }
    }
    Some("mysql-alter-keywords")
}

fn sequence_alter_clause(after: &[Tok]) -> Option<&'static str> {
    let mut i = 0usize;
    if is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if is_word(after.get(i).unwrap_or(&Tok::Comma), "EXISTS") {
            i += 1;
        }
    }
    let Some(end) = skip_identifier(after, i) else {
        return Some("mysql-sequence-name");
    };
    let rest = &after[end..];
    if rest.is_empty() {
        return Some("mysql-alter-sequence-options");
    }
    Some("mysql-alter-sequence-options")
}

fn alter_routine_clause(tokens: &[Tok], kind_pos: usize) -> Option<&'static str> {
    let after = &tokens[kind_pos + 1..];
    if after.is_empty() {
        return Some(if is_word(&tokens[kind_pos], "PROCEDURE") {
            "alter-procedure-name"
        } else {
            "alter-function-name"
        });
    }
    let name_end = skip_identifier(after, 0)?;
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-alter-routine-characteristics");
    }
    alter_routine_tail_clause(rest)
}

fn alter_routine_tail_clause(tail: &[Tok]) -> Option<&'static str> {
    let words = top_level_word_positions(tail);
    let last = words.last().map(|(_, word)| *word).unwrap_or("");
    let prev = if words.len() >= 2 {
        words[words.len() - 2].1
    } else {
        ""
    };
    if matches!(tail.last(), Some(Tok::String)) && last == "COMMENT" {
        return Some("mysql-alter-routine-characteristics");
    }
    match last {
        "LANGUAGE" => Some("mysql-routine-language"),
        "NOT" => Some("mysql-routine-not-deterministic"),
        "CONTAINS" | "NO" | "READS" | "MODIFIES" => Some("mysql-routine-sql"),
        "SQL" => {
            if prev == "SECURITY" {
                Some("mysql-routine-security")
            } else if matches!(prev, "READS" | "MODIFIES") {
                Some("mysql-routine-sql-data")
            } else if matches!(prev, "CONTAINS" | "NO" | "LANGUAGE") {
                Some("mysql-alter-routine-characteristics")
            } else {
                Some("mysql-routine-sql-security-keyword")
            }
        }
        "COMMENT" => Some("mysql-string-value"),
        "SECURITY" => Some("mysql-routine-security"),
        "DATA" if matches!(prev, "SQL" | "CONTAINS") => {
            Some("mysql-alter-routine-characteristics")
        }
        "DEFINER" | "INVOKER" if prev == "SECURITY" => {
            Some("mysql-alter-routine-characteristics")
        }
        _ => {
            if matches!(tail.last(), Some(Tok::String)) {
                Some("mysql-alter-routine-characteristics")
            } else {
                Some(NO_SUGGEST)
            }
        }
    }
}

fn alter_event_clause(tokens: &[Tok], event_pos: usize) -> Option<&'static str> {
    let after = &tokens[event_pos + 1..];
    if after.is_empty() {
        return Some("mysql-alter-event-name");
    }
    let name_end = skip_identifier(after, 0)?;
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-event-tail");
    }
    event_tail_clause(rest)
}

fn alter_user_clause(tokens: &[Tok], user_pos: usize) -> Option<&'static str> {
    let after = &tokens[user_pos + 1..];
    if after.is_empty() {
        return Some("mysql-existing-user-name");
    }
    let mut i = 0usize;
    if is_word(&after[i], "IF") {
        i += 1;
        if i >= after.len() {
            return Some("mysql-if-exists");
        }
        if is_word(&after[i], "EXISTS") {
            i += 1;
            if i >= after.len() {
                return Some("mysql-existing-user-name");
            }
        }
    }
    let Some(name_end) = skip_user_account(after, i) else {
        return Some("mysql-existing-user-name");
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-alter-user-after-name");
    }
    if matches!(rest.last(), Some(Tok::Comma)) {
        return Some("mysql-existing-user-name");
    }
    let words = top_level_word_positions(rest);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    let prev = if words.len() >= 2 {
        words[words.len() - 2].1
    } else {
        ""
    };
    let word_list: Vec<&str> = words.iter().map(|(_, word)| *word).collect();
    let has_password = word_list.contains(&"PASSWORD");
    let has_require = word_list.contains(&"REQUIRE");
    if matches!(rest.last(), Some(Tok::String)) && has_require {
        return Some("mysql-user-require-tail");
    }
    if has_password {
        match last {
            "HISTORY" => return Some("mysql-user-password-history"),
            "REUSE" => return Some("mysql-user-password-reuse"),
            "INTERVAL" if word_list.contains(&"REUSE") => return Some(NO_SUGGEST),
            "INTERVAL" if word_list.contains(&"EXPIRE") => return Some(NO_SUGGEST),
            "REQUIRE" => return Some("mysql-user-password-require"),
            "CURRENT" | "DEFAULT" if word_list.contains(&"REQUIRE") => {
                return Some("mysql-alter-user-tail");
            }
            _ => {}
        }
    }
    if has_require {
        match last {
            "REQUIRE" => return Some("mysql-user-require"),
            "AND" => return Some("mysql-user-require-and"),
            "SSL" | "X509" | "NONE" if prev == "REQUIRE" => {
                return Some("mysql-user-require-tail");
            }
            "SSL" | "X509" | "NONE" => return Some("mysql-user-require-tail"),
            "CIPHER" | "ISSUER" | "SUBJECT" => return Some("mysql-string-value"),
            _ => {}
        }
    }
    match last {
        "IDENTIFIED" => Some("mysql-user-identified"),
        "BY" if prev == "IDENTIFIED" => Some("mysql-user-identified-by"),
        "WITH" if prev == "IDENTIFIED" => Some("mysql-user-plugin"),
        "REQUIRE" => Some("mysql-user-require"),
        "PASSWORD" => Some("mysql-user-password"),
        "EXPIRE" => Some("mysql-user-password-expire"),
        "ACCOUNT" => Some("mysql-user-account"),
        "LOCK" | "UNLOCK" if prev == "ACCOUNT" => Some("mysql-alter-user-tail"),
        "REPLICA" | "SLAVE" if prev == "ON" => Some("mysql-alter-user-tail"),
        _ => Some("mysql-alter-user-tail"),
    }
}

fn instance_clause(tokens: &[Tok], instance_pos: usize) -> Option<&'static str> {
    let after = &tokens[instance_pos + 1..];
    if after.is_empty() {
        return Some("mysql-instance-options");
    }
    let words = top_level_word_positions(after);
    let (_, last) = *words.last()?;
    match last {
        "ROTATE" => Some("mysql-instance-rotate"),
        "INNODB" if words.len() >= 2 && matches!(words[words.len() - 2].1, "DISABLE" | "ENABLE") => {
            Some("mysql-instance-redolog")
        }
        "INNODB" | "BINLOG" => Some("mysql-instance-master"),
        "MASTER" => Some("mysql-instance-key"),
        "RELOAD" => Some("mysql-instance-reload"),
        "DISABLE" | "ENABLE" => Some("mysql-instance-disable"),
        _ => Some(NO_SUGGEST),
    }
}

fn alter_table_clause(tokens: &[Tok], table_pos: usize, dialect: Option<Dialect>) -> Option<&'static str> {
    let after = &tokens[table_pos + 1..];
    let mut i = 0;
    if is_word(after.get(i).unwrap_or(&Tok::Comma), "IF") {
        i += 1;
        if i >= after.len() {
            return Some("mysql-if-exists");
        }
        if is_word(&after[i], "EXISTS") {
            i += 1;
            if i >= after.len() {
                return Some("alter-table-name");
            }
        }
    }
    let Some(name_end) = skip_identifier(after, i) else {
        return Some("alter-table-name");
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-alter-table-action");
    }
    // Comma-separated alter options. Work with the last option segment.
    let options = split_top_items(rest);
    let current = current_item(&options);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        if let Some(previous) = options.len().checked_sub(2).and_then(|index| options.get(index)) {
            let previous_words: Vec<&str> = previous.iter().filter_map(word).collect();
            if previous_words.get(1) == Some(&"PARTITION")
                && matches!(
                    previous_words.first().copied(),
                    Some(
                        "DROP" | "TRUNCATE" | "ANALYZE" | "CHECK" | "OPTIMIZE" | "REBUILD"
                            | "REPAIR" | "REORGANIZE"
                    )
                )
            {
                return Some("mysql-partition-name");
            }
            if previous_words.first() == Some(&"ORDER")
                && previous_words.get(1) == Some(&"BY")
            {
                return Some("mysql-alter-order-columns");
            }
            if previous_words
                .first()
                .is_some_and(|word| matches!(*word, "ALGORITHM" | "LOCK"))
            {
                return Some("mysql-alter-algorithm-lock-tail");
            }
        }
        return Some("mysql-alter-table-action");
    }
    if options.len() >= 2 {
        let first_words: Vec<&str> = options[0].iter().filter_map(word).collect();
        if first_words.first() == Some(&"ORDER") && first_words.get(1) == Some(&"BY") {
            let current_words: Vec<&str> = current.iter().filter_map(word).collect();
            if current_words.len() <= 1 {
                return Some(if matches!(current.last(), Some(Tok::Word(_))) {
                    "mysql-order-direction"
                } else {
                    "mysql-alter-order-columns"
                });
            }
            if matches!(current_words.last(), Some(&"ASC" | &"DESC")) {
                return Some("mysql-alter-table-tail");
            }
        }
    }
    alter_option_clause(current, rest, dialect)
}

fn alter_option_clause(
    current: &[Tok],
    all: &[Tok],
    dialect: Option<Dialect>,
) -> Option<&'static str> {
    let words = current.iter().filter_map(word).collect::<Vec<_>>();
    let Some(&first) = words.first() else {
        return Some("mysql-alter-table-action");
    };
    match first {
        "ADD" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-add");
            }
            if matches!(current.get(1), Some(Tok::Open))
                && skip_closed_group(current, 1) == Some(current.len())
                && current[1..].iter().any(|t| matches!(t, Tok::Comma))
            {
                return Some("mysql-alter-table-tail");
            }
            return alter_add_clause(&words[1..], current, all, dialect);
        }
        "ALTER" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-alter");
            }
            return alter_alter_clause(&words[1..], current, all);
        }
        "CHANGE" => {
            if words.len() == 1 {
                return Some("mysql-change-old-column");
            }
            let idx = if words[1] == "COLUMN" {
                if words.len() == 2 {
                    return Some("mysql-alter-table-column-name");
                }
                2
            } else {
                1
            };
            if words.len() == idx + 1 {
                // Old column name typed, now new column name.
                if matches!(current.last(), Some(Tok::Word(_))) {
                    return Some("mysql-alter-new-column-name");
                }
                return Some("mysql-alter-table-column-name");
            }
            return alter_column_definition_tail(&words[idx..], current, all, dialect);
        }
        "MODIFY" => {
            if words.len() == 1 {
                return Some("mysql-modify-column-name");
            }
            let idx = if words[1] == "COLUMN" {
                if words.len() == 2 {
                    return Some("mysql-alter-table-column-name");
                }
                2
            } else {
                1
            };
            return alter_column_definition_tail(&words[idx..], current, all, dialect);
        }
        "DROP" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-drop");
            }
            return alter_drop_clause(&words[1..], current, all);
        }
        "RENAME" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-rename");
            }
            return alter_rename_clause(&words[1..], current, all);
        }
        "CONVERT" => {
            if words.len() == 1 {
                return Some("mysql-convert-to");
            }
            let after_convert = &words[1..];
            let last = *after_convert.last().unwrap_or(&"");
            let prev = if after_convert.len() >= 2 {
                after_convert[after_convert.len() - 2]
            } else {
                ""
            };
            let has_to = after_convert.contains(&"TO");
            let character_pos = after_convert.iter().position(|word| *word == "CHARACTER");
            let set_pos = after_convert.iter().position(|word| *word == "SET");
            let collate_pos = after_convert.iter().position(|word| *word == "COLLATE");
            if last == "TO" && has_to {
                return Some("mysql-convert-character");
            }
            if last == "CHARACTER" && has_to {
                return Some("mysql-charset-keyword");
            }
            if last == "SET" && prev == "CHARACTER" {
                return Some("mysql-charset-name");
            }
            if last == "COLLATE" {
                return Some("mysql-collation-name");
            }
            if let Some(collate_pos) = collate_pos {
                if after_convert
                    .get(collate_pos + 1)
                    .is_some_and(|word| !matches!(*word, "CHARACTER" | "SET" | "TO"))
                {
                    return Some("mysql-alter-table-tail");
                }
                return Some("mysql-collation-name");
            }
            if character_pos.is_some() && set_pos.is_some() {
                return Some("mysql-convert-tail");
            }
            if words.len() == 1 {
                return Some("mysql-convert-to");
            }
            Some("mysql-convert-to")
        }
        "CHARACTER" | "CHARSET" | "COLLATE" | "DEFAULT" | "ENGINE" | "AUTO_INCREMENT"
        | "COMMENT" | "ROW_FORMAT" | "KEY_BLOCK_SIZE" | "ENCRYPTION" | "PACK_KEYS"
        | "CHECKSUM" | "INSERT_METHOD" | "COMPRESSION" | "DATA" | "INDEX" | "DIRECTORY"
        | "TABLESPACE" | "STATS_AUTO_RECALC" | "STATS_PERSISTENT" | "STATS_SAMPLE_PAGES"
        | "AVG_ROW_LENGTH" | "MAX_ROWS" | "MIN_ROWS" | "DELAY_KEY_WRITE" | "UNION"
        | "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE"
        | "ALGORITHM" | "LOCK" | "FORCE" | "ORDER" | "ENABLE"
        | "DISABLE" | "DISCARD" | "IMPORT" | "PARTITION" | "REMOVE" | "COALESCE"
        | "REORGANIZE" | "EXCHANGE" | "ANALYZE" | "CHECK" | "OPTIMIZE" | "REBUILD" | "REPAIR"
        | "TRUNCATE" | "SECONDARY_ENGINE" | "SECONDARY_LOAD" | "SECONDARY_UNLOAD" => {
            alter_table_option_clause(&words, current, dialect)
        }
        _ => Some("mysql-alter-table-action"),
    }
}

fn alter_add_clause(
    words: &[&str],
    current: &[Tok],
    _all: &[Tok],
    dialect: Option<Dialect>,
) -> Option<&'static str> {
    let first = *words.first()?;
    match first {
        "COLUMN" => {
            if words.len() == 1 {
                return Some("mysql-alter-new-column-name");
            }
            return alter_column_definition_tail(&words[1..], current, _all, dialect);
        }
        "CONSTRAINT" => {
            if words.len() == 1 {
                return Some("mysql-constraint-kind");
            }
            if matches!(words[1], "PRIMARY" | "UNIQUE" | "FOREIGN" | "CHECK") {
                Some(constraint_clause(&words[1..], current))
            } else if words.len() == 2 && matches!(current.last(), Some(Tok::Word(_))) {
                Some("mysql-constraint-kind")
            } else {
                Some(constraint_clause(&words[2..], current))
            }
        }
        "PRIMARY" | "UNIQUE" | "FOREIGN" | "CHECK" | "INDEX" | "KEY" | "FULLTEXT"
        | "SPATIAL" => {
            // Reuse table-definition constraint analysis.
            Some(constraint_clause(words, current))
        }
        "PARTITION" => {
            if words.len() == 1 {
                return Some("mysql-partition-open");
            }
            Some(NO_SUGGEST)
        }
        _ => {
            // ADD [COLUMN] col column_definition with optional COLUMN omitted.
            if words.len() == 1 {
                if matches!(current.last(), Some(Tok::Word(_))) {
                    return Some("mysql-data-type");
                }
                return Some("mysql-alter-column-name");
            }
            alter_column_definition_tail(words, current, _all, dialect)
        }
    }
}

fn alter_alter_clause(words: &[&str], current: &[Tok], _all: &[Tok]) -> Option<&'static str> {
    let first = *words.first()?;
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    match first {
        "COLUMN" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-column-name");
            }
            if words.len() == 2 {
                return Some(if matches!(current.last(), Some(Tok::Word(_))) {
                    "mysql-alter-column-action"
                } else {
                    "mysql-alter-table-column-name"
                });
            }
            match last {
                "SET" => Some("mysql-alter-column-set"),
                "DROP" => Some("mysql-alter-column-drop"),
                "DEFAULT" if prev == "SET" => {
                    if matches!(current.last(), Some(Tok::String)) {
                        Some("mysql-alter-table-tail")
                    } else {
                        Some("mysql-expression")
                    }
                }
                "DEFAULT" => Some("mysql-alter-table-tail"),
                "VISIBLE" | "INVISIBLE" => Some("mysql-alter-table-tail"),
                _ => {
                    if matches!(current.last(), Some(Tok::String))
                        || words.iter().any(|word| *word == "DEFAULT")
                    {
                        Some("mysql-alter-table-tail")
                    } else {
                        Some("mysql-alter-column-set")
                    }
                }
            }
        }
        "INDEX" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-index-name");
            }
            if words.len() == 2 {
                return Some(if matches!(current.last(), Some(Tok::Word(_))) {
                    "mysql-alter-index-visibility"
                } else {
                    "mysql-alter-index-name"
                });
            }
            if last == "NOT" {
                return Some("mysql-alter-index-not");
            }
            Some("mysql-alter-table-tail")
        }
        "CHECK" | "CONSTRAINT" => {
            if words.len() == 1 {
                return Some("mysql-alter-check-name");
            }
            if words.len() == 2 {
                return Some(if matches!(current.last(), Some(Tok::Word(_))) {
                    "mysql-alter-check-tail"
                } else {
                    "mysql-alter-check-name"
                });
            }
            if last == "NOT" {
                return Some("mysql-not-enforced");
            }
            Some("mysql-alter-table-tail")
        }
        _ => {
            // ALTER COLUMN omitted: `ALTER old_col SET/DROP ...`
            if words.len() == 1 {
                return Some(if matches!(current.last(), Some(Tok::Word(_))) {
                    "mysql-alter-column-action"
                } else {
                    "mysql-alter-table-column-name"
                });
            }
            match last {
                "SET" => Some("mysql-alter-column-set"),
                "DROP" => Some("mysql-alter-column-drop"),
                "DEFAULT" if prev == "SET" => Some("mysql-expression"),
                "DEFAULT" => Some("mysql-alter-table-tail"),
                _ => {
                    let _ = prev;
                    if words.iter().any(|word| *word == "DEFAULT") {
                        Some("mysql-alter-table-tail")
                    } else {
                        Some("mysql-alter-table-tail")
                    }
                }
            }
        }
    }
}

fn alter_drop_clause(words: &[&str], current: &[Tok], _all: &[Tok]) -> Option<&'static str> {
    let first = *words.first()?;
    let last = *words.last().unwrap_or(&"");
    match first {
        "COLUMN" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-column-name");
            }
            Some("mysql-alter-table-tail")
        }
        "INDEX" | "KEY" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-index-name");
            }
            Some("mysql-alter-table-tail")
        }
        "PRIMARY" => {
            if words.len() == 1 {
                return Some("mysql-drop-primary-key");
            }
            Some("mysql-alter-table-tail")
        }
        "FOREIGN" => {
            if words.len() == 1 {
                return Some("mysql-drop-foreign-key");
            }
            if words.len() == 2 && last == "KEY" {
                return Some("mysql-drop-foreign-key-name");
            }
            Some("mysql-alter-table-tail")
        }
        "CONSTRAINT" => {
            if words.len() == 1 {
                return Some("mysql-drop-constraint-name");
            }
            Some("mysql-alter-table-tail")
        }
        "CHECK" => {
            if words.len() == 1 {
                return Some("mysql-drop-check-name");
            }
            Some("mysql-alter-table-tail")
        }
        "PARTITION" => {
            if words.len() == 1 {
                return Some("mysql-partition-name");
            }
            if matches!(current.last(), Some(Tok::Comma)) {
                return Some("mysql-partition-name-list");
            }
            Some("mysql-alter-table-tail")
        }
        "DEFAULT" => Some("mysql-alter-table-tail"),
        _ => {
            // DROP [COLUMN] omitted; a complete identifier means the column
            // name has been typed and the statement returns to the alter tail.
            if words.len() == 1 {
                if matches!(current.last(), Some(Tok::Word(_))) {
                    return Some("mysql-alter-table-tail");
                }
                return Some("mysql-alter-table-column-name");
            }
            Some("mysql-alter-table-tail")
        }
    }
}

fn alter_rename_clause(words: &[&str], current: &[Tok], _all: &[Tok]) -> Option<&'static str> {
    let first = *words.first()?;
    let last = *words.last().unwrap_or(&"");
    match first {
        "COLUMN" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-column-name");
            }
            if words.len() == 2 {
                return Some("mysql-rename-to");
            }
            if words.len() == 3 && last == "TO" {
                return Some("mysql-rename-new-name");
            }
            Some("mysql-alter-table-tail")
        }
        "INDEX" | "KEY" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-index-name");
            }
            if words.len() == 2 {
                return Some("mysql-rename-to");
            }
            if words.len() == 3 && last == "TO" {
                return Some("mysql-rename-new-name");
            }
            Some("mysql-alter-table-tail")
        }
        "TO" => {
            if words.len() == 1 {
                return Some("mysql-rename-new-name");
            }
            Some("mysql-alter-table-tail")
        }
        "AS" => {
            if words.len() == 1 {
                return Some("mysql-rename-new-name");
            }
            Some("mysql-alter-table-tail")
        }
        _ => {
            // RENAME new_name (no TO/AS)
            let _ = current;
            if words.len() == 1 {
                return Some("mysql-rename-to");
            }
            Some("mysql-alter-table-tail")
        }
    }
}

fn alter_column_definition_tail(
    words: &[&str],
    current: &[Tok],
    all: &[Tok],
    dialect: Option<Dialect>,
) -> Option<&'static str> {
    // words: column name, type, options...
    if words.len() == 1 {
        // After column name: type expected.
        return Some(if matches!(current.last(), Some(Tok::Word(_))) {
            "mysql-data-type"
        } else {
            "mysql-alter-column-name"
        });
    }
    let mut fake_inner = Vec::new();
    fake_inner.extend(current.iter().cloned());
    let _ = all;
    // Strip leading old/new column name for CHANGE: parse after type start.
    // If the second token is a known type or first is type, use table_def_paren.
    let clause = table_def_paren_inner(current);
    let _ = dialect;
    if clause == "mysql-column-options" {
        Some("mysql-alter-column-options")
    } else {
        Some(clause)
    }
}

fn table_def_paren_inner(current: &[Tok]) -> &'static str {
    // Build a fake token slice that table_def_paren can analyze.
    let words: Vec<&str> = current.iter().filter_map(word).collect();
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    match last {
        "FIRST" => "mysql-alter-table-tail",
        "AFTER" => "mysql-alter-table-column-name",
        "NOT" => "mysql-not-null",
        "PRIMARY" => "mysql-primary",
        "UNIQUE" => "mysql-column-after-unique",
        "KEY" if matches!(prev, "PRIMARY" | "UNIQUE") => "mysql-column-options",
        "REFERENCES" => "mysql-fk-references-table",
        "COLLATE" => "mysql-collation-name",
        "CHARACTER" => "mysql-database-character",
        "SET" if prev == "CHARACTER" => "mysql-charset-name",
        "CHARSET" => "mysql-charset-name",
        "COMMENT" => "mysql-string-value",
        "COLUMN_FORMAT" => "mysql-column-format",
        "STORAGE" => "mysql-column-storage",
        "DEFAULT" => "mysql-expression",
        "ON" if words.iter().any(|w| matches!(*w, "FOREIGN" | "REFERENCES")) => "mysql-fk-on",
        "ON" => "mysql-column-on",
        "MATCH" => "mysql-fk-match",
        "GENERATED" => "mysql-generated-always",
        "AS" => "mysql-generated-as",
        "VIRTUAL" | "STORED" => "mysql-column-options",
        "CHECK" => "mysql-check-tail",
        "ENFORCED" => "mysql-column-options",
        "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE" => "mysql-table-option-value-string",
        _ => {
            if words.len() == 1 {
                "mysql-data-type"
            } else if words.iter().any(|w| *w == "FIRST" || *w == "AFTER") {
                "mysql-alter-table-tail"
            } else {
                "mysql-column-options"
            }
        }
    }
}

fn alter_table_option_clause(
    words: &[&str],
    current: &[Tok],
    _dialect: Option<Dialect>,
) -> Option<&'static str> {
    let first = *words.first()?;
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    match first {
        "ENGINE" => {
            if words.len() == 1 || last == "ENGINE" {
                Some("mysql-table-engine")
            } else if matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-table-engine")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "AUTO_INCREMENT" | "KEY_BLOCK_SIZE" | "STATS_SAMPLE_PAGES" | "AVG_ROW_LENGTH"
        | "MAX_ROWS" | "MIN_ROWS" | "DELAY_KEY_WRITE" => {
            if matches!(current.last(), Some(Tok::Eq)) || words.len() == 1 {
                Some("mysql-table-option-number")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "COMPRESSION" => {
            if matches!(current.last(), Some(Tok::String)) {
                Some("mysql-alter-table-tail")
            } else if words.len() == 1 || last == "COMPRESSION" || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-string-value")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "DATA" | "INDEX" => {
            if matches!(current.last(), Some(Tok::String)) {
                Some("mysql-alter-table-tail")
            } else if words.iter().any(|word| *word == "DIRECTORY") {
                if matches!(current.last(), Some(Tok::Eq)) || last == "DIRECTORY" {
                    Some("mysql-string-value")
                } else {
                    Some("mysql-alter-table-tail")
                }
            } else {
                Some("mysql-table-option-directory")
            }
        }
        "DIRECTORY" => {
            if matches!(current.last(), Some(Tok::Eq)) || last == "DIRECTORY" {
                Some("mysql-string-value")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "TABLESPACE" => {
            if words.len() == 1 || last == "TABLESPACE" || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-tablespace-option-name")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "STATS_AUTO_RECALC" | "STATS_PERSISTENT" | "PACK_KEYS" => {
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-collation-option")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "CHECKSUM" => {
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-checksum-value")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "INSERT_METHOD" => {
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-insert-method")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "UNION" => {
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-index-columns-paren")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "ENGINE_ATTRIBUTE" | "SECONDARY_ENGINE_ATTRIBUTE" => {
            if matches!(current.last(), Some(Tok::String)) {
                Some("mysql-alter-table-tail")
            } else if words.len() == 1 || last == "ENGINE_ATTRIBUTE" || last == "SECONDARY_ENGINE_ATTRIBUTE"
                || matches!(current.last(), Some(Tok::Eq))
            {
                Some("mysql-string-value")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "CHARACTER" | "CHARSET" => {
            if words.len() == 1 || last == "CHARACTER" || last == "CHARSET" || last == "SET" {
                Some("mysql-charset-name")
            } else if matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-charset-name")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "COLLATE" => {
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) || last == "COLLATE" {
                Some("mysql-collation-name")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "DEFAULT" => {
            if words.len() == 1 {
                Some("mysql-default-table-option")
            } else if last == "COLLATE" {
                Some("mysql-collation-name")
            } else if last == "CHARACTER" || last == "CHARSET" {
                Some("mysql-charset-name")
            } else if last == "SET" {
                Some("mysql-charset-name")
            } else if matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-charset-name")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "COMMENT" => {
            if matches!(current.last(), Some(Tok::String)) {
                Some("mysql-alter-table-tail")
            } else if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-string-value")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "ROW_FORMAT" => {
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-row-format")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "ENCRYPTION" => {
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-encryption-value")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "ALGORITHM" => {
            if words.len() == 1 || last == "ALGORITHM" {
                Some("mysql-index-algorithm")
            } else if last == "LOCK" {
                Some("mysql-index-lock")
            } else if matches!(current.last(), Some(Tok::Eq))
                && !matches!(last, "INPLACE" | "COPY" | "DEFAULT")
            {
                Some("mysql-index-algorithm")
            } else if words
                .iter()
                .skip(1)
                .all(|word| !matches!(*word, "INPLACE" | "COPY" | "DEFAULT"))
            {
                Some("mysql-index-algorithm")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "LOCK" => {
            if words.len() == 1 || last == "LOCK" {
                Some("mysql-index-lock")
            } else if matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-index-lock")
            } else if matches!(last, "DEFAULT" | "NONE" | "SHARED" | "EXCLUSIVE") {
                Some("mysql-alter-table-tail")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "FORCE" => Some("mysql-alter-table-tail"),
        "ORDER" => {
            if words.len() == 1 {
                Some("mysql-index-order-by")
            } else if last == "BY" {
                Some("mysql-alter-table-column-name")
            } else if words.iter().any(|w| *w == "BY") {
                if matches!(current.last(), Some(Tok::Word(_))) && !matches!(last, "ASC" | "DESC") {
                    Some("mysql-order-direction")
                } else {
                    Some("mysql-alter-table-tail")
                }
            } else {
                Some("mysql-index-order-by")
            }
        }
        "ENABLE" | "DISABLE" => {
            if words.len() == 1 {
                Some("mysql-enable-disable")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "DISCARD" | "IMPORT" => {
            if words.len() == 1 {
                Some("mysql-discard-import")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "PARTITION" => {
            if words.len() == 1 {
                Some("mysql-partition-by")
            } else {
                partition_tail_clause(words)
            }
        }
        "REMOVE" => {
            if words.len() == 1 {
                Some("mysql-remove-partitioning")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "COALESCE" => {
            if words.len() == 1 {
                Some("mysql-partition-coalesce")
            } else if last == "PARTITION" {
                Some("mysql-partition-count")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "REORGANIZE" => {
            if words.len() == 1 {
                Some("mysql-partition-name")
            } else if last == "PARTITION" {
                Some("mysql-partition-name")
            } else if last == "INTO" {
                Some("mysql-partition-reorganize-open")
            } else if !words.iter().any(|word| *word == "INTO") {
                Some("mysql-partition-into-keyword")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "EXCHANGE" => {
            if words.len() == 1 {
                Some("mysql-partition-name")
            } else if last == "PARTITION" {
                Some("mysql-partition-name")
            } else if last == "WITH" {
                Some("mysql-partition-exchange-table")
            } else if last == "TABLE" {
                Some("drop-table-name")
            } else if last == "WITHOUT" {
                Some("mysql-partition-validation")
            } else if !words.iter().any(|word| matches!(*word, "WITH" | "TABLE")) {
                Some("mysql-partition-with")
            } else if words.iter().any(|word| *word == "WITH")
                && !words.iter().any(|word| *word == "TABLE")
            {
                Some("mysql-partition-with")
            } else if let Some(table_idx) = words.iter().position(|word| *word == "TABLE") {
                if table_idx + 1 < words.len() {
                    if last == "VALIDATION" {
                        Some("mysql-alter-table-tail")
                    } else {
                        Some("mysql-partition-without")
                    }
                } else {
                    Some("drop-table-name")
                }
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "ANALYZE" | "CHECK" | "OPTIMIZE" | "REBUILD" | "REPAIR" | "TRUNCATE" => {
            if words.len() == 1 {
                Some("mysql-partition-action")
            } else if last == "PARTITION" {
                Some("mysql-partition-action-all")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "SECONDARY_ENGINE" => {
            if words.len() == 1 {
                Some("mysql-table-engine")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "SECONDARY_LOAD" | "SECONDARY_UNLOAD" => Some(NO_SUGGEST),
        _ => {
            let _ = prev;
            Some("mysql-alter-table-tail")
        }
    }
}

fn partition_tail_clause(words: &[&str]) -> Option<&'static str> {
    // words starting with PARTITION (ALTER TABLE ... PARTITION ...)
    if words.len() == 1 {
        return Some("mysql-partition-by");
    }
    let second = words[1];
    match second {
        "BY" => partition_by_clause(words),
        "ADD" => {
            if words.len() == 2 {
                Some("mysql-partition-action-all")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "DROP" | "TRUNCATE" | "ANALYZE" | "CHECK" | "OPTIMIZE" | "REBUILD" | "REPAIR" => {
            if words.len() == 2 {
                Some("mysql-partition-name")
            } else if words.last() == Some(&"PARTITION") {
                Some("mysql-partition-action-all")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "REMOVE" => {
            if words.len() == 2 {
                Some("mysql-remove-partitioning")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "REORGANIZE" | "EXCHANGE" | "COALESCE" => {
            // Delegate to alter_table_option_clause on PARTITION + rest.
            alter_table_option_clause(&words[1..], &[], None)
        }
        _ => Some("mysql-partition-action"),
    }
}

fn partition_by_clause(words: &[&str]) -> Option<&'static str> {
    // words e.g. ["PARTITION","BY",...]
    let after = &words[2..];
    if after.is_empty() {
        return Some("mysql-partition-kind");
    }
    let last = *after.last().unwrap_or(&"");
    let prev = if after.len() >= 2 {
        after[after.len() - 2]
    } else {
        ""
    };
    match last {
        "LINEAR" => Some("mysql-partition-linear"),
        "HASH" | "KEY" | "RANGE" | "LIST" => {
            if prev == "SUBPARTITION" || after.iter().any(|w| *w == "SUBPARTITION") {
                Some("mysql-partition-open")
            } else if matches!(last, "KEY" | "HASH") {
                Some("mysql-partition-algorithm-or-open")
            } else {
                Some("mysql-partition-open")
            }
        }
        "COLUMNS" => Some("mysql-partition-open"),
        "ALGORITHM" => Some("mysql-partition-algorithm"),
        "PARTITIONS" => Some("mysql-partition-count"),
        "SUBPARTITION" => Some("mysql-subpartition-by"),
        "BY" if prev == "SUBPARTITION" => Some("mysql-subpartition-kind"),
        "BY" if prev == "PARTITION" => Some("mysql-partition-kind"),
        "SUBPARTITIONS" => Some("mysql-partition-count"),
        _ => {
            if words.iter().any(|w| *w == "SUBPARTITION")
                && after.iter().any(|w| matches!(*w, "HASH" | "KEY" | "RANGE" | "LIST"))
            {
                Some("mysql-partition-tail")
            } else if after.iter().any(|w| matches!(*w, "COLUMNS" | "HASH" | "KEY" | "RANGE" | "LIST")) {
                if after.iter().any(|w| matches!(*w, "HASH" | "KEY")) {
                    Some("mysql-partition-tail-hash")
                } else {
                    Some("mysql-partition-tail")
                }
            } else {
                Some("mysql-partition-kind")
            }
        }
    }
}

// ---------------------------------------------------------------------------
// DROP / RENAME / TRUNCATE
// ---------------------------------------------------------------------------

pub(super) fn drop_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let Some(object_pos) = tokens.iter().position(|t| is_word(t, "TABLE") || is_word(t, "VIEW") || is_word(t, "INDEX") || is_word(t, "DATABASE") || is_word(t, "SCHEMA") || is_word(t, "PROCEDURE") || is_word(t, "FUNCTION") || is_word(t, "TRIGGER") || is_word(t, "EVENT") || is_word(t, "USER") || is_word(t, "ROLE") || is_word(t, "TABLESPACE") || is_word(t, "SERVER") || is_word(t, "LOGFILE") || is_word(t, "SPATIAL") || is_word(t, "REFERENCE") || is_word(t, "TEMPORARY") || is_word(t, "SEQUENCE")) else {
        return Some("mysql-drop-keywords");
    };
    let object = word(&tokens[object_pos])?.to_string();
    if object == "TEMPORARY" {
        // DROP TEMPORARY TABLE ...
        let next = tokens.get(object_pos + 1);
        if next.is_none() {
            return Some("mysql-drop-object-keywords");
        }
        if is_word(next.unwrap(), "TABLE") {
            return drop_table_like(tokens, object_pos + 1, "drop-table-name", dialect);
        }
        return Some(NO_SUGGEST);
    }
    match object.as_str() {
        "INDEX" => drop_index_clause(&tokens),
        "TABLE" => drop_table_like(tokens, object_pos, "drop-table-name", dialect),
        "VIEW" => drop_table_like(tokens, object_pos, "drop-view-name", dialect),
        "DATABASE" | "SCHEMA" => drop_database_like(tokens, object_pos),
        "PROCEDURE" => drop_named(tokens, object_pos, "mysql-drop-procedure-name", "mysql-drop-if"),
        "FUNCTION" => drop_named(tokens, object_pos, "mysql-drop-function-name", "mysql-drop-if"),
        "TRIGGER" => drop_named(tokens, object_pos, "mysql-drop-trigger-name", "mysql-drop-if"),
        "EVENT" => drop_named(tokens, object_pos, "mysql-drop-event-name", "mysql-drop-if"),
        "USER" => drop_named(tokens, object_pos, "mysql-drop-user-name", "mysql-drop-if"),
        "ROLE" => drop_named(tokens, object_pos, "mysql-drop-role-name", "mysql-drop-if"),
        "TABLESPACE" => drop_tablespace_clause(tokens, object_pos),
        "SERVER" => drop_named(tokens, object_pos, "mysql-drop-server-name", "mysql-drop-if"),
        "LOGFILE" => drop_logfile_clause(tokens, object_pos),
        "SPATIAL" | "REFERENCE" => drop_spatial_reference_clause(tokens, object_pos),
        "SEQUENCE" => {
            let after = &tokens[object_pos + 1..];
            if after.is_empty() {
                Some("mysql-sequence-name")
            } else if is_word(&after[0], "IF") {
                if after.len() == 1 {
                    Some("mysql-if-exists")
                } else if is_word(&after[1], "EXISTS") && after.len() == 2 {
                    Some("mysql-sequence-name")
                } else {
                    Some(NO_SUGGEST)
                }
            } else {
                Some(NO_SUGGEST)
            }
        }
        _ => Some(NO_SUGGEST),
    }
}

fn drop_logfile_clause(tokens: &[Tok], logfile_pos: usize) -> Option<&'static str> {
    let after = &tokens[logfile_pos + 1..];
    if after.is_empty() {
        return Some("mysql-create-logfile");
    }
    if !is_word(&after[0], "GROUP") {
        return Some(NO_SUGGEST);
    }
    let rest = &after[1..];
    let mut rest = rest;
    if is_word(rest.first().unwrap_or(&Tok::Comma), "IF") {
        if rest.len() == 1 {
            return Some("mysql-if-exists");
        }
        if is_word(&rest[1], "EXISTS") {
            if rest.len() == 2 {
                return Some("mysql-drop-logrp-name");
            }
            rest = &rest[2..];
        } else {
            return Some(NO_SUGGEST);
        }
    }
    let Some(name_end) = skip_identifier(rest, 0) else {
        return Some("mysql-drop-logrp-name");
    };
    let tail = &rest[name_end..];
    if tail.is_empty() {
        return Some(NO_SUGGEST);
    }
    if last_word(tail) == Some("ENGINE") {
        return Some("mysql-table-engine");
    }
    Some(NO_SUGGEST)
}

fn drop_tablespace_clause(tokens: &[Tok], tablespace_pos: usize) -> Option<&'static str> {
    let after = &tokens[tablespace_pos + 1..];
    if after.is_empty() {
        return Some("mysql-drop-tablespace-name");
    }
    let mut after = after;
    if is_word(&after[0], "IF") {
        if after.len() == 1 {
            return Some("mysql-if-exists");
        }
        if is_word(&after[1], "EXISTS") {
            if after.len() == 2 {
                return Some("mysql-drop-tablespace-name");
            }
            after = &after[2..];
        } else {
            return Some(NO_SUGGEST);
        }
    }
    let Some(name_end) = skip_identifier(after, 0) else {
        return Some("mysql-drop-tablespace-name");
    };
    let tail = &after[name_end..];
    if tail.is_empty() {
        return Some(NO_SUGGEST);
    }
    if last_word(tail) == Some("ENGINE") {
        return Some("mysql-table-engine");
    }
    Some(NO_SUGGEST)
}

fn drop_spatial_reference_clause(tokens: &[Tok], reference_pos: usize) -> Option<&'static str> {
    let after = &tokens[reference_pos + 1..];
    if after.is_empty() {
        if is_word(&tokens[reference_pos], "SPATIAL") {
            return Some("mysql-create-spatial-ref");
        }
        return Some(NO_SUGGEST);
    }
    if is_word(&after[0], "REFERENCE") && after.len() == 1 {
        return Some("mysql-create-spatial-ref-system");
    }
    // `DROP SPATIAL REFERENCE SYSTEM srid` ends after the numeric SRID.
    Some(NO_SUGGEST)
}

fn drop_table_like(
    tokens: &[Tok],
    object_pos: usize,
    name_clause: &'static str,
    _dialect: Option<Dialect>,
) -> Option<&'static str> {
    let after = &tokens[object_pos + 1..];
    if after.is_empty() {
        return Some("mysql-drop-table-target");
    }
    let mut i = 0;
    if is_word(&after[i], "IF") {
        i += 1;
        if i >= after.len() {
            return Some("mysql-if-exists");
        }
        if is_word(&after[i], "EXISTS") {
            i += 1;
            if i >= after.len() {
                return Some(name_clause);
            }
        }
    }
    let rest = &after[i..];
    if rest.is_empty() {
        return Some(name_clause);
    }
    let mut pos = 0usize;
    while pos < rest.len() {
        if let Some(end) = skip_identifier(rest, pos) {
            pos = end;
        } else {
            break;
        }
        if pos >= rest.len() {
            return Some("mysql-drop-tail-options");
        }
        if matches!(rest[pos], Tok::Comma) {
            pos += 1;
            if pos >= rest.len() {
                return Some(name_clause);
            }
            continue;
        }
        break;
    }
    let last = last_word(rest).unwrap_or("");
    if matches!(last, "CASCADE" | "RESTRICT") {
        return Some(NO_SUGGEST);
    }
    if matches!(last, "IF") {
        return Some("mysql-if-exists");
    }
    Some("mysql-drop-tail-options")
}

fn drop_database_like(tokens: &[Tok], object_pos: usize) -> Option<&'static str> {
    let after = &tokens[object_pos + 1..];
    if after.is_empty() {
        return Some("mysql-drop-database-name");
    }
    if is_word(&after[0], "IF") {
        if after.len() == 1 {
            return Some("mysql-if-exists");
        }
        if is_word(&after[1], "EXISTS") {
            if after.len() == 2 {
                return Some("use");
            }
            return Some(NO_SUGGEST);
        }
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

fn drop_named(
    tokens: &[Tok],
    object_pos: usize,
    name_clause: &'static str,
    _if_clause: &'static str,
) -> Option<&'static str> {
    let after = &tokens[object_pos + 1..];
    if after.is_empty() {
        return Some(name_clause);
    }
    if is_word(&after[0], "IF") {
        if after.len() == 1 {
            return Some("mysql-if-exists");
        }
        if is_word(&after[1], "EXISTS") {
            if after.len() == 2 {
                return Some(name_clause);
            }
            if matches!(after.last(), Some(Tok::Comma)) {
                return Some(name_clause);
            }
        }
    } else if matches!(after.last(), Some(Tok::Comma)) {
        return Some(name_clause);
    }
    // Trigger / user list names can be qualified (db.trg / 'user'@'host').
    if matches!(after.last(), Some(Tok::Comma)) {
        return Some(name_clause);
    }
    Some(NO_SUGGEST)
}

pub(super) fn rename_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let _ = dialect;
    // RENAME TABLE a TO b [, c TO d] / RENAME USER old TO new
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-rename-table");
    }
    let is_user = is_word(&after[0], "USER");
    if !is_user && !is_word(&after[0], "TABLE") {
        return Some("mysql-rename-table");
    }
    let rest = &after[1..];
    if rest.is_empty() {
        return Some(if is_user {
            "mysql-existing-user-name"
        } else {
            "mysql-rename-table-name"
        });
    }
    if matches!(rest.last(), Some(Tok::Comma)) {
        return Some(if is_user {
            "mysql-existing-user-name"
        } else {
            "mysql-rename-table-name"
        });
    }
    let words = top_level_word_positions(rest);
    let to_pos = words.iter().rfind(|(_, w)| *w == "TO").map(|(p, _)| *p);
    if let Some(pos) = to_pos {
        let tail = &rest[pos + 1..];
        if tail.is_empty() {
            return Some(if is_user {
                "mysql-user-name"
            } else {
                "mysql-rename-new-name"
            });
        }
        // New name typed; optional comma starts another pair.
        if rest.last().is_some_and(|t| matches!(t, Tok::Comma)) {
            return Some(if is_user {
                "mysql-existing-user-name"
            } else {
                "mysql-rename-table-name"
            });
        }
        return Some(NO_SUGGEST);
    }
    // No TO yet.
    if is_user {
        if words.is_empty() && rest.iter().any(|t| matches!(t, Tok::String)) {
            return Some("mysql-rename-table-to");
        }
        if matches!(rest.last(), Some(Tok::String | Tok::Word(_))) && rest.len() >= 1 {
            return Some("mysql-rename-table-to");
        }
        return Some("mysql-existing-user-name");
    }
    // TABLE: target list only, expect TO after table name.
    if update_like_table_complete(rest) {
        Some("mysql-rename-table-to")
    } else {
        Some("mysql-rename-table-name")
    }
}

fn update_like_table_complete(tail: &[Tok]) -> bool {
    let consumed = skip_identifier(tail, 0);
    match consumed {
        Some(end) if end == tail.len() => true,
        Some(end) if is_word(&tail[end], "AS") => end + 2 <= tail.len(),
        Some(end) if matches!(tail.get(end), Some(Tok::Word(_))) => end + 1 == tail.len(),
        _ => false,
    }
}

pub(super) fn truncate_clause(tokens: &[Tok]) -> Option<&'static str> {
    // TRUNCATE [TABLE] tbl_name
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-truncate-table");
    }
    let table_pos = if is_word(&after[0], "TABLE") {
        if after.len() == 1 {
            return Some("drop-table-name");
        }
        1
    } else {
        0
    };
    let rest = &after[table_pos..];
    let Some(end) = skip_identifier(rest, 0) else {
        return Some("drop-table-name");
    };
    if end >= rest.len() {
        Some(NO_SUGGEST)
    } else {
        Some(NO_SUGGEST)
    }
}
