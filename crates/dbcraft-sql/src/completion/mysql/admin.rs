use super::*;
use super::states::*;

// ---------------------------------------------------------------------------
// SET
// ---------------------------------------------------------------------------

pub(super) fn set_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let _ = dialect;
    if tokens.len() <= 1 {
        return Some("mysql-set-options");
    }
    let after = &tokens[1..];
    let first = first_word(after)?;
    if first.starts_with("@@") {
        return set_system_variable_clause(after);
    }
    match first {
        "NAMES" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-set-names");
            }
            if matches!(rest.last(), Some(Tok::String)) || matches!(rest.last(), Some(Tok::Word(_))) {
                // after charset name
                let last = last_word(rest).unwrap_or("");
                if last == "COLLATE" {
                    return Some("mysql-collation-name");
                }
                if matches!(rest.last(), Some(Tok::Word(_))) && rest.len() == 1 {
                    return Some("mysql-set-names-tail");
                }
                if matches!(rest.last(), Some(Tok::Word(_))) && rest.len() >= 2 {
                    // e.g. names utf8mb4 collate ...
                    return Some("mysql-set-names-tail");
                }
                return Some("mysql-set-names-tail");
            }
            Some("mysql-set-names")
        }
        "CHARACTER" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-set-character");
            }
            if is_word(&rest[0], "SET") {
                let after_set = &rest[1..];
                if after_set.is_empty() {
                    return Some("mysql-charset-name");
                }
                return Some(NO_SUGGEST);
            }
            Some("mysql-set-character")
        }
        "CHARSET" => {
            if after.len() == 1 {
                Some("mysql-charset-name")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "TRANSACTION" => set_transaction_clause(&after[1..]),
        "SESSION" | "GLOBAL" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-set-scope-options");
            }
            if is_word(&rest[0], "TRANSACTION") {
                return set_transaction_clause(&rest[1..]);
            }
            set_variable_tail(rest)
        }
        "PERSIST" | "PERSIST_ONLY" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-set-variable");
            }
            if is_word(&rest[0], "RESOURCE") {
                return Some("mysql-set-resource-group");
            }
            set_variable_tail(rest)
        }
        "ROLE" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-set-role");
            }
            match last_word(rest) {
                Some("ALL") => Some("mysql-set-role-after-all"),
                Some("EXCEPT") => Some("mysql-set-role-after-except"),
                Some("DEFAULT") | Some("NONE") => Some(NO_SUGGEST),
                _ => {
                    if matches!(rest.last(), Some(Tok::Comma)) {
                        Some("mysql-set-role-role-name")
                    } else {
                        Some(NO_SUGGEST)
                    }
                }
            }
        }
        "DEFAULT" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-set-default-role");
            }
            if is_word(&rest[0], "ROLE") {
                let tail = &rest[1..];
                if tail.is_empty() {
                    return Some("mysql-set-default-role");
                }
                if let Some(to_pos) = top_level_word_positions(tail)
                    .iter()
                    .rev()
                    .find(|(_, w)| *w == "TO")
                    .map(|(pos, _)| *pos)
                {
                    let after_to = &tail[to_pos + 1..];
                    if after_to.is_empty() || matches!(after_to.last(), Some(Tok::Comma)) {
                        return Some("mysql-existing-user-name");
                    }
                    return Some(NO_SUGGEST);
                }
                if matches!(tail.last(), Some(Tok::Comma)) {
                    return Some("mysql-existing-role-name");
                }
                match last_word(tail) {
                    Some("NONE") | Some("ALL") => Some("mysql-set-default-role-to"),
                    _ => Some("mysql-set-default-role-to"),
                }
            } else if is_word(&rest[0], "CHARACTER") {
                let tail = &rest[1..];
                if tail.is_empty() {
                    Some("mysql-database-character")
                } else if is_word(&tail[0], "SET") {
                    if tail.len() == 1 {
                        Some("mysql-charset-name")
                    } else {
                        Some(NO_SUGGEST)
                    }
                } else {
                    Some("mysql-database-character")
                }
            } else if is_word(&rest[0], "COLLATE") {
                if rest.len() == 1 {
                    Some("mysql-collation-name")
                } else {
                    Some(NO_SUGGEST)
                }
            } else {
                Some(NO_SUGGEST)
            }
        }
        "PASSWORD" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-set-password");
            }
            if is_word(&rest[0], "FOR") {
                if rest.len() == 1 {
                    return Some("mysql-existing-user-name");
                }
                let tail = &rest[1..];
                if let Some(eq_pos) = tail.iter().rposition(|t| matches!(t, Tok::Eq)) {
                    if eq_pos + 1 >= tail.len() {
                        return Some("mysql-set-password-value");
                    }
                    return Some(NO_SUGGEST);
                }
                return Some("mysql-set-operator");
            }
            if matches!(rest[0], Tok::Eq) {
                if rest.len() == 1 {
                    return Some("mysql-set-password-value");
                }
                return Some(NO_SUGGEST);
            }
            Some("mysql-set-password")
        }
        "RESOURCE" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-set-resource-group");
            }
            if is_word(&rest[0], "GROUP") {
                let tail = &rest[1..];
                if tail.is_empty() {
                    return Some("mysql-resource-group-name");
                }
                if let Some((for_pos, _)) = top_level_word_positions(tail)
                    .iter()
                    .rev()
                    .find(|(_, word)| *word == "FOR")
                    .copied()
                {
                    let after_for = &tail[for_pos + 1..];
                    // `FOR thread_id [, thread_id] ...` expects numeric IDs.
                    if after_for.is_empty()
                        || matches!(after_for.last(), Some(Tok::Comma))
                        || after_for.iter().any(|t| matches!(t, Tok::Word(_)))
                    {
                        return Some(NO_SUGGEST);
                    }
                    return Some(NO_SUGGEST);
                }
                return Some("mysql-set-resource-group");
            }
            Some("mysql-set-resource-group")
        }
        word if word.starts_with('@') => set_variable_tail(after),
        _ => {
            // System variable or unknown; if only the variable name has been
            // typed (possibly with scope prefix), expect assignment operator.
            if after.len() == 1 && matches!(after.last(), Some(Tok::Word(_))) {
                return Some("mysql-set-operator");
            }
            if matches!(after.last(), Some(Tok::Eq)) {
                if let Some(clause) = set_variable_tail(after) {
                    return Some(clause);
                }
                return Some("mysql-expression");
            }
            if matches!(after.last(), Some(Tok::Comma)) {
                return Some("mysql-set-variable");
            }
            if after.iter().any(|t| matches!(t, Tok::Eq)) {
                // After a complete value expression, tail.
                if let Some(last) = after.last() {
                    if is_incomplete_expression(last) {
                        return Some("mysql-expression");
                    }
                    if matches!(last, Tok::Other(_)) {
                        return Some("mysql-expression");
                    }
                    return Some("mysql-set-assignment-tail");
                }
            }
            if after.len() >= 2 && matches!(after.last(), Some(Tok::Word(_))) {
                if let Some(op) = set_operator_tail(after) {
                    return Some(op);
                }
            }
            Some("mysql-set-options")
        }
    }
}

fn set_system_variable_clause(after: &[Tok]) -> Option<&'static str> {
    let dot_index = after.iter().position(|token| matches!(token, Tok::Dot));
    let variable_tokens = if let Some(dot_index) = dot_index {
        &after[dot_index + 1..]
    } else {
        &after[1..]
    };
    if variable_tokens.is_empty() {
        return Some("mysql-set-variable");
    }
    if variable_tokens.iter().any(|token| matches!(token, Tok::Eq)) {
        return set_variable_tail(after);
    }
    if matches!(variable_tokens.last(), Some(Tok::Comma)) {
        return Some("mysql-set-variable");
    }
    if matches!(variable_tokens.last(), Some(Tok::Word(_))) {
        return Some("mysql-set-operator");
    }
    Some("mysql-set-variable")
}

fn set_operator_tail(after: &[Tok]) -> Option<&'static str> {
    // `SET @x := expr` / `SET @x = ...`; tokens may have `:` or `+` etc before Eq.
    for (index, token) in after.iter().enumerate() {
        if matches!(token, Tok::Eq) {
            if index + 1 >= after.len() {
                return Some("mysql-expression");
            }
            return None;
        }
        if let Tok::Other(c) = token {
            if matches!(c, ':' | '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^') {
                return Some("mysql-set-operator");
            }
        }
    }
    None
}

fn is_incomplete_expression(token: &Tok) -> bool {
    matches!(token, Tok::Word(w) if matches!(w.as_str(), "AND" | "OR" | "NOT" | "IS" | "LIKE" | "IN" | "BETWEEN" | "CASE" | "WHEN" | "THEN" | "ELSE" | "DIV" | "MOD" | "BINARY" | "INTERVAL" | "COLLATE"))
}

fn set_variable_name_before_eq(rest: &[Tok], eq_index: usize) -> Option<String> {
    let raw = rest[..eq_index].iter().rev().find_map(|token| match token {
        Tok::Word(word)
            if !matches!(
                word.as_str(),
                "SESSION" | "GLOBAL" | "PERSIST" | "PERSIST_ONLY"
            ) =>
        {
            Some(word.as_str())
        }
        _ => None,
    })?;
    let name = raw
        .trim_start_matches("@@")
        .rsplit('.')
        .next()
        .unwrap_or(raw);
    Some(name.to_ascii_lowercase())
}

fn set_variable_value_clause(variable: &str) -> Option<&'static str> {
    match variable {
        "autocommit"
        | "foreign_key_checks"
        | "unique_checks"
        | "sql_auto_is_null"
        | "sql_notes"
        | "sql_warnings"
        | "sql_quote_show_create"
        | "sql_safe_updates"
        | "sql_log_bin"
        | "transaction_read_only"
        | "read_only"
        | "super_read_only"
        | "enforce_gtid_consistency"
        | "profiling"
        | "slow_query_log"
        | "general_log"
        | "explicit_defaults_for_timestamp" => Some("mysql-set-boolean-value"),
        "sql_mode" => Some("mysql-set-sql-mode-value"),
        "transaction_isolation" => Some("mysql-set-isolation-value"),
        "binlog_format" => Some("mysql-set-binlog-format-value"),
        "gtid_mode" => Some("mysql-set-gtid-mode-value"),
        "default_storage_engine" | "storage_engine" => Some("mysql-table-engine"),
        _ => None,
    }
}

fn set_variable_tail(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-set-variable");
    }
    if matches!(rest.last(), Some(Tok::Comma)) {
        return Some("mysql-set-variable");
    }
    // Find Eq or compound assignment
    for (index, token) in rest.iter().enumerate() {
        if matches!(token, Tok::Eq) {
            let rhs = &rest[index + 1..];
            if rhs.is_empty() {
                if let Some(variable) = set_variable_name_before_eq(rest, index)
                    && let Some(clause) = set_variable_value_clause(&variable)
                {
                    return Some(clause);
                }
                return Some("mysql-expression");
            }
            if matches!(rhs.last(), Some(Tok::Comma)) {
                return Some("mysql-set-variable");
            }
            if let Some(last) = rhs.last() {
                if is_incomplete_expression(last) || matches!(last, Tok::Other(_)) {
                    return Some("mysql-expression");
                }
            }
            return Some("mysql-set-assignment-tail");
        }
        if let Tok::Other(c) = token {
            if *c == ':' {
                continue;
            }
            if matches!(c, '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^') {
                return Some("mysql-set-assignment-operator-tail");
            }
        }
    }
    Some("mysql-set-operator")
}

fn set_transaction_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-set-transaction");
    }
    let words = top_level_word_positions(rest);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    let prev = if words.len() >= 2 {
        words[words.len() - 2].1
    } else {
        ""
    };
    match last {
        "ISOLATION" => Some("mysql-set-isolation"),
        "LEVEL" => Some("mysql-set-isolation-level"),
        "READ" => {
            if prev == "LEVEL" || prev == "ISOLATION" {
                Some("mysql-set-isolation-read")
            } else {
                Some("mysql-set-transaction-read")
            }
        }
        "REPEATABLE" => Some("mysql-set-isolation-repeatable"),
        "SERIALIZABLE" => Some("mysql-set-transaction-characteristic-done"),
        "COMMITTED" | "UNCOMMITTED" | "ONLY" | "WRITE" => {
            if matches!(rest.last(), Some(Tok::Comma)) {
                Some("mysql-set-transaction")
            } else {
                Some("mysql-set-transaction-characteristic-done")
            }
        }
        _ => {
            if matches!(rest.last(), Some(Tok::Comma)) {
                Some("mysql-set-transaction")
            } else {
                Some("mysql-set-transaction")
            }
        }
    }
}

// ---------------------------------------------------------------------------
// GRANT / REVOKE
// ---------------------------------------------------------------------------

pub(super) fn grant_clause(
    tokens: &[Tok],
    dialect: Option<Dialect>,
    verb: &str,
) -> Option<&'static str> {
    let _ = dialect;
    if tokens.len() <= 1 {
        return Some("mysql-grant-privileges");
    }
    let after = &tokens[1..];
    let words = top_level_word_positions(after);
    if verb == "REVOKE" {
        if words.first().is_some_and(|(_, word)| *word == "GRANT")
            && words.get(1).is_some_and(|(_, word)| *word == "OPTION")
            && words.get(2).is_some_and(|(_, word)| *word == "FOR")
        {
            let rest = &after[words[2].0 + 1..];
            if rest.is_empty() {
                return Some("mysql-grant-privileges");
            }
            let mut synthetic = vec![Tok::Word("REVOKE".into())];
            synthetic.extend_from_slice(rest);
            return grant_clause(&synthetic, dialect, "REVOKE");
        }
        if words.first().is_some_and(|(_, word)| *word == "ADMIN")
            && words.get(1).is_some_and(|(_, word)| *word == "OPTION")
            && words.get(2).is_some_and(|(_, word)| *word == "FOR")
        {
            let rest = &after[words[2].0 + 1..];
            if rest.is_empty() || matches!(rest.last(), Some(Tok::Comma)) {
                return Some("mysql-existing-role-name");
            }
            if top_level_word_positions(rest)
                .iter()
                .any(|(_, word)| *word == "FROM")
            {
                return grant_principal_clause(rest, verb);
            }
            return Some("mysql-revoke-role-from");
        }
    }
    let on_pos = words.iter().find(|(_, w)| *w == "ON").map(|(p, _)| *p);
    if let Some(on_pos) = on_pos {
        let after_on = &after[on_pos + 1..];
        return grant_on_clause(after_on, verb, after, on_pos);
    }
    // No ON: either still typing privileges or role grant `GRANT role TO user`.
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    if matches!(last, "WITH" | "AS") || words.iter().any(|(_, w)| matches!(*w, "WITH" | "TO" | "FROM")) {
        return grant_principal_clause(after, verb);
    }
    if matches!(after.last(), Some(Tok::Comma)) {
        return Some("mysql-grant-privileges");
    }
    // If last word is a known privilege or a role identifier after space, offer tail.
    if matches!(last, "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "ALL" | "USAGE" | "CREATE" | "DROP" | "ALTER" | "EXECUTE" | "INDEX" | "TRIGGER" | "EVENT" | "FILE" | "PROCESS" | "RELOAD" | "SHUTDOWN" | "SUPER" | "REFERENCES") {
        // This can alternatively be a role name, but ON/TO are the next choices.
        return Some(if verb == "GRANT" {
            "mysql-grant-after-privilege"
        } else {
            "mysql-grant-after-privilege"
        });
    }
    if after.len() == 1 {
        return Some("mysql-grant-after-privilege");
    }
    Some("mysql-grant-after-privilege")
}

fn grant_on_clause(
    after_on: &[Tok],
    verb: &str,
    _all: &[Tok],
    _on_pos: usize,
) -> Option<&'static str> {
    if after_on.is_empty() {
        return Some("mysql-grant-on");
    }
    let words = top_level_word_positions(after_on);
    let to_pos = words
        .iter()
        .find(|(_, w)| *w == "TO" || *w == "FROM")
        .map(|(p, _)| *p);
    if let Some(pos) = to_pos {
        let after_to = &after_on[pos + 1..];
        if after_to.is_empty() {
            return Some("mysql-existing-user-name");
        }
        return grant_principal_clause(after_to, verb);
    }
    // Object type keyword prefix: ON TABLE [db.]tbl / ON FUNCTION / PROCEDURE.
    if let Some(first) = first_word(after_on) {
        if matches!(first, "TABLE" | "FUNCTION" | "PROCEDURE") {
            let rest = &after_on[1..];
            if rest.is_empty() {
                return Some(match first {
                    "TABLE" => "mysql-grant-table",
                    "FUNCTION" => "drop-function-name",
                    _ => "call",
                });
            }
            if first != "TABLE" {
                let state = if first == "FUNCTION" {
                    "drop-function-name"
                } else {
                    "call"
                };
                if rest.last().is_some_and(|t| matches!(t, Tok::Dot)) {
                    return Some(state);
                }
                return Some(NO_SUGGEST);
            }
            // TABLE db.tbl: table names / qualifier completion.
            if matches!(rest.last(), Some(Tok::Dot)) {
                return None;
            }
            if matches!(rest.last(), Some(Tok::Word(_)) | Some(Tok::Other('*'))) {
                return Some(if verb == "GRANT" {
                    "mysql-grant-to"
                } else {
                    "mysql-revoke-from"
                });
            }
            return Some("mysql-grant-table");
        }
    }
    // Privilege level without object type: *.* / db.* / db.tbl / *
    let last = after_on.last()?;
    if matches!(last, Tok::Dot) {
        return None;
    }
    if matches!(last, Tok::Word(_) | Tok::Other('*')) {
        return Some(if verb == "GRANT" {
            "mysql-grant-to"
        } else {
            "mysql-revoke-from"
        });
    }
    None
}

fn grant_principal_clause(tail: &[Tok], verb: &str) -> Option<&'static str> {
    // Role grants omit ON, so the slice passed from `grant_clause` still
    // contains the role list and TO/FROM. Focus on the grantee section.
    let words = top_level_word_positions(tail);
    if let Some((pos, _)) = words
        .iter()
        .rev()
        .find(|(_, w)| matches!(*w, "TO" | "FROM"))
        .copied()
    {
        return grant_grantee_clause(&tail[pos + 1..], verb);
    }
    grant_grantee_clause(tail, verb)
}

fn grant_grantee_clause(tail: &[Tok], verb: &str) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-existing-user-name");
    }
    let words = top_level_word_positions(tail);
    let role_list = words
        .windows(2)
        .any(|pair| pair[0].1 == "WITH" && pair[1].1 == "ROLE");
    if matches!(tail.last(), Some(Tok::Comma)) {
        return Some(if role_list {
            "mysql-existing-role-name"
        } else {
            "mysql-existing-user-name"
        });
    }
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    let prev = if words.len() >= 2 {
        words[words.len() - 2].1
    } else {
        ""
    };
    let tail_clause = if verb == "REVOKE" {
        "mysql-revoke-tail"
    } else {
        "mysql-grant-tail"
    };
    match last {
        "WITH" => {
            if words.iter().any(|(_, word)| *word == "AS") {
                Some("mysql-grant-with-role")
            } else {
                Some("mysql-grant-with")
            }
        }
        "GRANT" | "ADMIN" if prev == "WITH" => Some("mysql-grant-with-option"),
        "OPTION" if prev == "GRANT" || prev == "ADMIN" => {
            if verb == "GRANT" {
                Some("mysql-grant-after-option")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "AS" => Some("mysql-grant-as"),
        "CASCADE" | "RESTRICT" => Some(NO_SUGGEST),
        "USING" => Some("mysql-existing-role-name"),
        "ROLE" if prev == "WITH" => Some("mysql-existing-role-name"),
        _ => {
            if matches!(tail.last(), Some(Tok::String)) {
                return Some(tail_clause);
            }
            if words.iter().any(|(_, w)| *w == "WITH") && !tail.iter().any(|t| is_word(t, "OPTION")) {
                if last == "GRANT" || last == "ADMIN" {
                    return Some("mysql-grant-with-option");
                }
            }
            Some(tail_clause)
        }
    }
}

// ---------------------------------------------------------------------------
// SHOW
// ---------------------------------------------------------------------------

pub(super) fn show_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-show-keywords");
    }
    let after = &tokens[1..];
    let first = first_word(after)?;
    match first {
        "GLOBAL" | "SESSION" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-show-scope");
            }
            match first_word(rest) {
                Some("VARIABLES") | Some("STATUS") => show_like_where_tail(&rest[1..]),
                _ => Some("mysql-show-scope"),
            }
        }
        "DATABASES" | "SCHEMAS" => show_like_where_tail(&after[1..]),
        "FULL" => show_full_clause(&after[1..]),
        "EXTENDED" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-show-full");
            }
            show_clause(&[Tok::Word("SHOW".into())].into_iter().chain(rest.iter().cloned()).collect::<Vec<_>>())
        }
        "TABLES" => show_from_db_tail(&after[1..]),
        "COLUMNS" | "FIELDS" => show_columns_clause(&after[1..]),
        "INDEX" | "INDEXES" | "KEYS" => show_columns_clause(&after[1..]),
        "CREATE" => show_create_clause(&after[1..]),
        "TRIGGERS" => show_from_db_tail(&after[1..]),
        "EVENTS" => show_from_db_tail(&after[1..]),
        "PROCEDURE" | "FUNCTION" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-show-status-word");
            }
            if is_word(&rest[0], "STATUS") {
                return show_like_where_tail(&rest[1..]);
            }
            Some("mysql-show-status-word")
        }
        "TABLE" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-show-table-status-word");
            }
            if is_word(&rest[0], "STATUS") {
                return show_from_db_tail(&rest[1..]);
            }
            Some("mysql-show-table-status-word")
        }
        "VARIABLES" | "STATUS" => show_like_where_tail(&after[1..]),
        "PROCESSLIST" => Some(NO_SUGGEST),
        "GRANTS" => show_grants_clause(&after[1..]),
        "ENGINES" | "PRIVILEGES" | "PLUGINS" | "PROFILES" | "REPLICAS" | "BUDGET_SPILL" => {
            Some(NO_SUGGEST)
        }
        "COLLATION" | "COLLATIONS" | "CHARSET" | "CHARACTER" => {
            show_like_where_tail(&after[1..])
        }
        "WARNINGS" | "ERRORS" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-show-warnings-tail");
            }
            if is_word(&rest[0], "LIMIT") {
                return Some("mysql-limit-number");
            }
            Some(NO_SUGGEST)
        }
        "OPEN" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-show-open-tables-word");
            }
            if is_word(&rest[0], "TABLES") {
                return show_from_db_tail(&rest[1..]);
            }
            Some("mysql-show-open-tables-word")
        }
        "ENGINE" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-show-engine");
            }
            if matches!(last_word(rest), Some("INNODB" | "MYISAM")) {
                return Some("mysql-show-engine-status");
            }
            Some(NO_SUGGEST)
        }
        "BINARY" => show_word_then(&after[1..], "LOGS"),
        "BINLOG" => show_word_then(&after[1..], "EVENTS"),
        "RELAYLOG" => show_word_then(&after[1..], "EVENTS"),
        "REPLICA" => show_word_then(&after[1..], "STATUS"),
        "PROFILE" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-show-profile-options");
            }
            let words = top_level_word_positions(rest);
            let last = words.last().map(|(_, w)| *w).unwrap_or("");
            if matches!(rest.last(), Some(Tok::Comma)) {
                return Some("mysql-show-profile-options");
            }
            match last {
                "FOR" => Some("mysql-show-profile-query"),
                "QUERY" | "LIMIT" => Some("mysql-limit-number"),
                _ => Some("mysql-show-profile-options"),
            }
        }
        "LIKE" => Some("mysql-string-value"),
        "WHERE" => Some(NO_SUGGEST),
        _ => Some("mysql-show-tail"),
    }
}

fn show_word_then(rest: &[Tok], expected: &'static str) -> Option<&'static str> {
    if rest.is_empty() {
        // return clause-specific keyword list
        return Some(match expected {
            "LOGS" => "mysql-show-binary",
            "EVENTS" => "mysql-show-binlog",
            _ => "mysql-show-replica-status",
        });
    }
    if is_word(&rest[0], expected) {
        if expected == "EVENTS" {
            return Some("mysql-show-events-tail");
        }
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

fn show_like_where_tail(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-show-like-where");
    }
    if matches!(rest.last(), Some(Tok::String)) {
        return Some(NO_SUGGEST);
    }
    let words = top_level_word_positions(rest);
    let last = words.last().map(|(_, word)| *word).unwrap_or("");
    if last == "LIKE" {
        return Some("mysql-string-value");
    }
    if last == "WHERE" {
        return Some("mysql-show-where");
    }
    if words.iter().any(|(_, word)| *word == "WHERE") {
        let token = rest.last();
        if matches!(token, Some(Tok::Eq | Tok::Comma | Tok::Other('<' | '>' | '=' | '!')))
            || matches!(last, "AND" | "OR" | "NOT" | "IS" | "LIKE" | "IN")
        {
            return Some("mysql-show-where");
        }
        return Some(NO_SUGGEST);
    }
    Some("mysql-show-like-where")
}

fn show_from_db_tail(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-show-tables-tail");
    }
    if matches!(rest.last(), Some(Tok::String)) {
        return Some(NO_SUGGEST);
    }
    let words = top_level_word_positions(rest);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    if last == "WHERE" {
        return Some("mysql-show-where");
    }
    if words.iter().any(|(_, word)| *word == "WHERE") {
        let token = rest.last();
        if matches!(token, Some(Tok::Eq | Tok::Comma | Tok::Other('<' | '>' | '=' | '!')))
            || matches!(last, "AND" | "OR" | "NOT" | "IS" | "LIKE" | "IN")
        {
            return Some("mysql-show-where");
        }
        return Some(NO_SUGGEST);
    }
    match last {
        "FROM" | "IN" => Some("use"),
        "LIKE" => Some("mysql-string-value"),
        _ => {
            if words.iter().any(|(_, w)| matches!(*w, "FROM" | "IN")) {
                match last {
                    "FROM" | "IN" => Some("use"),
                    _ => Some("mysql-show-like-where"),
                }
            } else {
                Some("mysql-show-tables-tail")
            }
        }
    }
}

fn show_columns_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-show-columns-from");
    }
    if matches!(rest.last(), Some(Tok::String)) {
        return Some(NO_SUGGEST);
    }
    let words = top_level_word_positions(rest);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    if last == "WHERE" {
        return Some("mysql-show-where");
    }
    if words.iter().any(|(_, word)| *word == "WHERE") {
        let token = rest.last();
        if matches!(token, Some(Tok::Eq | Tok::Comma | Tok::Other('<' | '>' | '=' | '!')))
            || matches!(last, "AND" | "OR" | "NOT" | "IS" | "LIKE" | "IN")
        {
            return Some("mysql-show-where");
        }
        return Some(NO_SUGGEST);
    }
    match last {
        "FROM" | "IN" => {
            // if a FROM/IN appeared earlier, this is the database; otherwise table
            let count = words.iter().filter(|(_, w)| matches!(*w, "FROM" | "IN")).count();
            if count >= 2 {
                Some("use")
            } else {
                Some("table")
            }
        }
        "LIKE" => Some("mysql-string-value"),
        "WHERE" => Some("mysql-show-where"),
        _ => {
            let count = words.iter().filter(|(_, w)| matches!(*w, "FROM" | "IN")).count();
            if count == 0 {
                Some("mysql-show-columns-from")
            } else if count == 1 {
                Some("mysql-show-columns-tail")
            } else {
                Some("mysql-show-like-where")
            }
        }
    }
}

fn show_create_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-show-create");
    }
    let first = first_word(rest)?;
    let tail = &rest[1..];
    match first {
        "DATABASE" | "SCHEMA" => {
            if tail.is_empty() {
                Some("use")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "TABLE" => {
            if tail.is_empty() {
                Some("table")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "VIEW" => {
            if tail.is_empty() {
                Some("view")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "PROCEDURE" => {
            if tail.is_empty() {
                Some("call")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "FUNCTION" => {
            if tail.is_empty() {
                Some("drop-function-name")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "TRIGGER" => {
            if tail.is_empty() {
                Some("mysql-show-trigger-name")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "EVENT" => {
            if tail.is_empty() {
                Some("mysql-show-create-event")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "USER" => {
            if tail.is_empty() {
                Some("mysql-show-create-user")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "SEQUENCE" => {
            if tail.is_empty() {
                Some("mysql-show-create-sequence")
            } else {
                Some(NO_SUGGEST)
            }
        }
        _ => Some("mysql-show-create"),
    }
}

fn show_grants_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-show-grants-for");
    }
    if rest.last().is_some_and(|t| is_word(t, "FOR")) {
        return Some("mysql-existing-user-name");
    }
    if rest.last().is_some_and(|t| is_word(t, "USING")) {
        return Some("mysql-existing-role-name");
    }
    let words = top_level_word_positions(rest);
    if words.iter().any(|(_, w)| *w == "USING") {
        Some(NO_SUGGEST)
    } else if words.iter().any(|(_, w)| *w == "FOR") {
        if rest.len() >= 2 {
            Some("mysql-show-grants-using")
        } else {
            Some("mysql-existing-user-name")
        }
    } else {
        Some("mysql-show-grants-for")
    }
}

fn show_full_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-show-full");
    }
    let first = first_word(rest)?;
    let tail = &rest[1..];
    match first {
        "TABLES" => show_from_db_tail(tail),
        "COLUMNS" | "FIELDS" => show_columns_clause(tail),
        "INDEX" | "INDEXES" | "KEYS" => show_columns_clause(tail),
        "PROCESSLIST" => Some(NO_SUGGEST),
        "COLLATION" | "COLLATIONS" => show_like_where_tail(tail),
        _ => Some("mysql-show-full"),
    }
}

// ---------------------------------------------------------------------------
// DESCRIBE / EXPLAIN
// ---------------------------------------------------------------------------

pub(super) fn describe_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let first = first_word(tokens)?;
    if first == "DESC" || first == "DESCRIBE" {
        if tokens.len() == 1 {
            return Some("table");
        }
        // DESCRIBE tbl [col | wild] or the EXPLAIN compatibility form
        // `DESCRIBE/DESC SELECT ...` / `DESCRIBE FORMAT = JSON SELECT ...`.
        let after = &tokens[1..];
        if let Some(first) = first_word(after) {
            if matches!(
                first,
                "SELECT"
                    | "WITH"
                    | "TABLE"
                    | "VALUES"
                    | "INSERT"
                    | "REPLACE"
                    | "UPDATE"
                    | "DELETE"
                    | "FORMAT"
                    | "ANALYZE"
                    | "FOR"
            ) {
                return explain_clause(after, dialect);
            }
        }
        if let Some(end) = skip_identifier(after, 0) {
            if end >= after.len() {
                return Some("mysql-describe-column");
            }
        }
        return Some(NO_SUGGEST);
    }
    // EXPLAIN ...
    let after = &tokens[1..];
    explain_clause(after, dialect)
}

fn explain_clause(after: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if after.is_empty() {
        return Some("mysql-describe-target");
    }
    let first = first_word(after)?;
    match first {
        "FORMAT" => {
            if after.len() == 1 {
                return Some("mysql-explain-format-eq");
            }
            // FORMAT = <format>
            let rest = &after[1..];
            let rest = match rest.first() {
                Some(Tok::Eq) => &rest[1..],
                _ => rest,
            };
            if rest.is_empty() {
                return Some("mysql-explain-format");
            }
            let consumed = rest
                .iter()
                .position(|t| !matches!(t, Tok::Word(w) if matches!(w.as_str(), "TRADITIONAL" | "JSON" | "TREE")))
                .unwrap_or(rest.len());
            let body = &rest[consumed..];
            if body.is_empty() {
                return Some("mysql-explain-body");
            }
            if is_word(&body[0], "FOR") {
                return explain_clause(body, dialect);
            }
            return explain_body_clause(body, dialect);
        }
        "ANALYZE" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-explain-analyze");
            }
            return explain_body_clause(rest, dialect);
        }
        "FOR" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-explain-connection");
            }
            if is_word(&rest[0], "CONNECTION") {
                let after_connection = &rest[1..];
                if after_connection.is_empty() {
                    return Some("mysql-limit-number");
                }
                // Connection id consumed; optional FORMAT follows.
                let tail = &after_connection[1..];
                if tail.is_empty() {
                    return Some("mysql-explain-connection-tail");
                }
                if is_word(&tail[0], "FORMAT") {
                    let after_format = &tail[1..];
                    if after_format.is_empty() {
                        return Some("mysql-explain-format-eq");
                    }
                    let after_format = match after_format.first() {
                        Some(Tok::Eq) => &after_format[1..],
                        _ => after_format,
                    };
                    if after_format.is_empty() {
                        return Some("mysql-explain-format");
                    }
                    let consumed = after_format
                        .iter()
                        .position(|token| {
                            !matches!(
                                token,
                                Tok::Word(w) if matches!(w.as_str(), "TRADITIONAL" | "JSON" | "TREE")
                            )
                        })
                        .unwrap_or(after_format.len());
                    if consumed == after_format.len() {
                        return Some(NO_SUGGEST);
                    }
                    return Some(NO_SUGGEST);
                }
                return Some(NO_SUGGEST);
            }
            return Some("mysql-explain-connection");
        }
        _ => explain_body_clause(after, dialect),
    }
}

fn explain_body_clause(body: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if body.is_empty() {
        return Some("mysql-explain-body");
    }
    match first_word(body)? {
        "SELECT" | "WITH" | "TABLE" | "VALUES" => select_clause(body, dialect),
        "INSERT" => super::dml::insert_clause(body, dialect),
        "REPLACE" => super::dml::replace_clause(body, dialect),
        "UPDATE" => super::dml::update_clause(body),
        "DELETE" => super::dml::delete_clause(body),
        _ => Some("mysql-explain-body"),
    }
}

// ---------------------------------------------------------------------------
// Table maintenance / FLUSH / KILL / RESET / PURGE
// ---------------------------------------------------------------------------

pub(super) fn maintenance_clause(tokens: &[Tok], verb: &str) -> Option<&'static str> {
    let after = &tokens[1..];
    if verb == "ANALYZE" && after.first().is_some_and(|t| is_word(t, "FORMAT")) {
        let mut rest = &after[1..];
        if matches!(rest.first(), Some(Tok::Eq)) {
            rest = &rest[1..];
        }
        if !rest.is_empty() {
            rest = &rest[1..];
        }
        if rest.is_empty() {
            return Some("mysql-analyze-format-tail");
        }
        return select_clause(rest, None);
    }
    let mut i = 0usize;
    while i < after.len() {
        if matches!(word(&after[i]), Some("NO_WRITE_TO_BINLOG" | "LOCAL")) {
            i += 1;
        } else {
            break;
        }
    }
    if i >= after.len() {
        return Some(if i > 0 {
            "mysql-maintenance-table-keyword"
        } else {
            "mysql-maintenance-verb"
        });
    }
    if !is_word(&after[i], "TABLE") {
        return Some("mysql-maintenance-verb");
    }
    let tables = &after[i + 1..];
    if tables.is_empty() {
        return Some("table");
    }
    let items = split_top_items(tables);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some("table");
    }
    let words = top_words(&items);
    let last = *words.last().unwrap_or(&"");
    if matches!(last, "QUICK" | "FAST" | "MEDIUM" | "EXTENDED" | "CHANGED" | "FOR" | "UPGRADE" | "USE_FRM") {
        if verb == "CHECKSUM" {
            return Some("mysql-checksum-tail");
        }
        if verb == "REPAIR" {
            return Some("mysql-repair-tail");
        }
        return Some("mysql-maintenance-tail");
    }
    if matches!(tables.last(), Some(Tok::Close)) && tail_has_word(tables, "PARTITION") {
        // After a closed PARTITION (...) list.
        return Some("mysql-maintenance-tail");
    }
    if tables.last().is_some_and(|t| is_word(t, "PARTITION")) {
        return Some("mysql-partition-open");
    }
    // Last item may have multiple words: table name + option tail.
    if words.len() >= 2 {
        if verb == "CHECKSUM" {
            return Some("mysql-checksum-tail");
        }
        if verb == "REPAIR" {
            return Some("mysql-repair-tail");
        }
        return Some("mysql-maintenance-tail");
    }
    // Single table name typed: if trailing space, options may follow; but could
    // also be about to type comma for another table. Offer table + options via
    // maintenance-tail (keywords only); tables via comma trigger.
    if verb == "CHECKSUM" {
        Some("mysql-checksum-tail")
    } else if verb == "REPAIR" {
        Some("mysql-repair-tail")
    } else {
        Some("mysql-maintenance-tail")
    }
}

fn tail_has_word(tokens: &[Tok], expected: &str) -> bool {
    tokens.iter().any(|t| is_word(t, expected))
}

pub(super) fn flush_clause(tokens: &[Tok]) -> Option<&'static str> {
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-flush-target");
    }
    let mut start = 0usize;
    while is_word(after.get(start).unwrap_or(&Tok::Comma), "NO_WRITE_TO_BINLOG")
        || is_word(after.get(start).unwrap_or(&Tok::Comma), "LOCAL")
    {
        start += 1;
    }
    if start >= after.len() {
        return Some("mysql-flush-target");
    }
    let rest = &after[start..];
    let words = top_level_word_positions(rest);
    let last = words.last().map(|(_, word)| *word)?;
    if let Some(&(tables_pos, _)) = words.iter().find(|(_, word)| *word == "TABLES") {
        let tail = &rest[tables_pos + 1..];
        if tail.is_empty() {
            return Some("mysql-flush-tables-tail");
        }
        if is_word(&tail[0], "WITH") {
            let after_with = &tail[1..];
            if after_with.is_empty() {
                return Some("mysql-flush-with-read");
            }
            if is_word(&after_with[0], "READ") {
                let after_read = &after_with[1..];
                if after_read.is_empty() {
                    return Some("mysql-flush-read-lock");
                }
                return Some(NO_SUGGEST);
            }
            return Some("mysql-flush-with-read");
        }
        // Table list: FLUSH TABLES tbl [, tbl ...].
        return Some("mysql-flush-tables-tail");
    }
    if matches!(rest.last(), Some(Tok::Comma)) {
        return Some("mysql-flush-target");
    }
    if matches!(
        last,
        "BINARY" | "ENGINE" | "ERROR" | "GENERAL" | "SLOW" | "RELAY"
    ) && matches!(rest.last(), Some(Tok::Word(_)))
    {
        return Some("mysql-flush-logs");
    }
    if matches!(last, "LOGS" | "PRIVILEGES" | "HOSTS" | "STATUS" | "USER_RESOURCES" | "OPTIMIZER_COSTS") {
        return Some("mysql-flush-target");
    }
    Some("mysql-flush-target")
}

pub(super) fn kill_clause(tokens: &[Tok]) -> Option<&'static str> {
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-kill-options");
    }
    if matches!(after.last(), Some(Tok::Word(w)) if matches!(w.as_str(), "CONNECTION" | "QUERY")) {
        return Some("mysql-kill-id");
    }
    // KILL id -> no suggest
    Some(NO_SUGGEST)
}

pub(super) fn reset_clause(tokens: &[Tok]) -> Option<&'static str> {
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-reset-options");
    }
    let first = first_word(after)?;
    match first {
        "QUERY" => {
            if after.len() == 1 {
                Some("mysql-reset-query")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "PERSIST" | "PERSIST_ONLY" => {
            let rest = &after[1..];
            if rest.is_empty() {
                Some("mysql-reset-persist")
            } else if is_word(&rest[0], "IF") {
                if rest.len() == 1 {
                    Some("mysql-if-exists")
                } else if is_word(&rest[1], "EXISTS") {
                    if rest.len() == 2 || matches!(rest.last(), Some(Tok::Comma)) {
                        Some("mysql-reset-persist")
                    } else {
                        Some(NO_SUGGEST)
                    }
                } else {
                    Some("mysql-if-exists")
                }
            } else if matches!(rest.last(), Some(Tok::Comma)) {
                Some("mysql-reset-persist")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "MASTER" | "REPLICA" => Some(NO_SUGGEST),
        _ => Some("mysql-reset-options"),
    }
}

pub(super) fn purge_clause(tokens: &[Tok]) -> Option<&'static str> {
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-purge-options");
    }
    let words = top_level_word_positions(after);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    match last {
        "BINARY" | "MASTER" => Some("mysql-purge-logs"),
        "LOGS" => Some("mysql-purge-tail"),
        "TO" | "BEFORE" => Some("mysql-purge-value"),
        _ => Some(NO_SUGGEST),
    }
}

// ---------------------------------------------------------------------------
// Transactions / locks / XA
// ---------------------------------------------------------------------------

pub(super) fn start_clause(tokens: &[Tok]) -> Option<&'static str> {
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-start-options");
    }
    let first = first_word(after)?;
    match first {
        "TRANSACTION" => transaction_characteristics_clause(&after[1..]),
        "REPLICA" | "SLAVE" => {
            if after.len() == 1 {
                Some("mysql-start-replica")
            } else if matches!(after.last(), Some(Tok::Comma)) {
                Some("mysql-start-replica")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "GROUP_REPLICATION" => Some(NO_SUGGEST),
        _ => Some("mysql-start-options"),
    }
}

fn transaction_characteristics_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-start-transaction");
    }
    let items = split_top_items(rest);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some("mysql-start-transaction");
    }
    let words = top_words(&items);
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    match last {
        "WITH" => Some("mysql-start-with"),
        "CONSISTENT" => Some("mysql-start-snapshot"),
        "SNAPSHOT" => Some("mysql-start-transaction"),
        "READ" => Some("mysql-start-read"),
        "WRITE" | "ONLY" if prev == "READ" => Some("mysql-start-transaction"),
        _ => Some("mysql-start-transaction"),
    }
}

pub(super) fn stop_clause(tokens: &[Tok]) -> Option<&'static str> {
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-stop-options");
    }
    if after.len() == 1 && matches!(word(&after[0]), Some("REPLICA" | "SLAVE")) {
        return Some("mysql-stop-thread-options");
    }
    Some(NO_SUGGEST)
}

pub(super) fn transaction_clause(
    tokens: &[Tok],
    _dialect: Option<Dialect>,
    verb: &str,
) -> Option<&'static str> {
    let after = &tokens[1..];
    match verb {
        "BEGIN" => {
            if after.is_empty() {
                Some("mysql-begin")
            } else if is_word(&after[0], "NOT") {
                if after.len() == 1 {
                    Some("mysql-not-atomic")
                } else if is_word(&after[1], "ATOMIC") {
                    if after.len() == 2 {
                        Some("mysql-program-statement")
                    } else {
                        dispatch_program_body(&after[2..], _dialect)
                    }
                } else {
                    Some(NO_SUGGEST)
                }
            } else {
                Some(NO_SUGGEST)
            }
        }
        "COMMIT" => commit_rollback_clause(after, false),
        "ROLLBACK" => commit_rollback_clause(after, true),
        "SAVEPOINT" => {
            if after.is_empty() {
                Some("mysql-savepoint-name")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "RELEASE" => {
            if after.is_empty() {
                Some("mysql-release")
            } else if matches!(after.last(), Some(Tok::Word(w)) if w == "SAVEPOINT") {
                Some("mysql-savepoint-name")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "LOCK" => lock_clause(after),
        "UNLOCK" => {
            if after.is_empty() {
                Some("mysql-unlock-tables")
            } else {
                Some(NO_SUGGEST)
            }
        }
        _ => None,
    }
}

fn commit_rollback_clause(after: &[Tok], rollback: bool) -> Option<&'static str> {
    if after.is_empty() {
        return Some("mysql-transaction-after-commit");
    }
    let words = top_level_word_positions(after);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    if rollback
        && let Some(to_index) = words.iter().rposition(|(_, word)| *word == "TO")
    {
        let after_to = &words[to_index + 1..];
        if after_to.is_empty() {
            return Some("mysql-rollback-to");
        }
        if after_to.len() == 1 && after_to[0].1 == "SAVEPOINT" {
            return Some("mysql-savepoint-name");
        }
        return Some(NO_SUGGEST);
    }
    match last {
        "WORK" => Some("mysql-transaction-after-work"),
        "AND" => Some("mysql-transaction-after-and"),
        "NO" if words.iter().any(|(_, word)| *word == "CHAIN") => {
            Some("mysql-transaction-release")
        }
        "NO" => Some("mysql-transaction-after-no"),
        "CHAIN" => Some("mysql-transaction-after-chain"),
        "RELEASE" => Some(NO_SUGGEST),
        "TO" if rollback => Some("mysql-rollback-to"),
        _ => Some("mysql-transaction-after-commit"),
    }
}

fn lock_clause(after: &[Tok]) -> Option<&'static str> {
    if after.is_empty() {
        return Some("mysql-lock-tables");
    }
    if is_word(&after[0], "TABLES") {
        let rest = &after[1..];
        if rest.is_empty() {
            return Some("drop-table-name");
        }
        // Parse table factors with READ [LOCAL] | WRITE.
        let items = split_top_items(rest);
        let current = current_item(&items);
        if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
            return Some("drop-table-name");
        }
        let words = top_words(&items);
        let last = *words.last().unwrap_or(&"");
        match last {
            "READ" => Some("mysql-lock-read-local"),
            "LOCAL" if prev_word_of(&words, "READ") => Some(NO_SUGGEST),
            "WRITE" => Some(NO_SUGGEST),
            "AS" => Some(NO_SUGGEST),
            _ => {
                if words.iter().any(|w| matches!(*w, "READ" | "WRITE" | "LOCAL")) {
                    return Some(NO_SUGGEST);
                }
                if matches!(current.last(), Some(Tok::Word(_))) {
                    // Table name (optionally followed by alias) typed -> READ/WRITE.
                    return Some("mysql-lock-kind");
                }
                Some("drop-table-name")
            }
        }
    } else {
        Some("mysql-lock-tables")
    }
}

fn prev_word_of(words: &[&str], expected: &str) -> bool {
    words.len() >= 2 && words[words.len() - 2] == expected
}

pub(super) fn xa_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-xa-actions");
    }
    let after = &tokens[1..];
    let first = first_word(after)?;
    match first {
        "RECOVER" => {
            if after.len() == 1 {
                Some("mysql-xa-recover-tail")
            } else if matches!(last_word(after), Some("CONVERT")) {
                Some("mysql-xa-convert-xid")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "START" | "BEGIN" => {
            if after.len() == 1 {
                Some("mysql-xa-xid")
            } else if after.len() == 2 {
                if matches!(last_word(after), Some("JOIN" | "RESUME")) {
                    Some(NO_SUGGEST)
                } else {
                    Some("mysql-xa-join")
                }
            } else {
                Some(NO_SUGGEST)
            }
        }
        "END" => {
            if after.len() == 1 {
                Some("mysql-xa-xid")
            } else if after.len() == 2 {
                Some("mysql-xa-end-tail")
            } else if matches!(last_word(after), Some("SUSPEND")) {
                Some("mysql-xa-suspend-tail")
            } else if matches!(last_word(after), Some("FOR")) {
                Some("mysql-xa-migrate")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "PREPARE" | "ROLLBACK" => {
            if after.len() == 1 {
                Some("mysql-xa-xid")
            } else {
                Some(NO_SUGGEST)
            }
        }
        "COMMIT" => {
            if after.len() == 1 {
                Some("mysql-xa-xid")
            } else if after.len() == 2 {
                Some("mysql-xa-commit-tail")
            } else if matches!(last_word(after), Some("ONE")) {
                Some("mysql-xa-one-phase")
            } else {
                Some(NO_SUGGEST)
            }
        }
        _ => Some("mysql-xa-actions"),
    }
}

// ---------------------------------------------------------------------------
// Stored program statements / DECLARE
// ---------------------------------------------------------------------------

pub(super) fn declare_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let after = &tokens[1..];
    if after.is_empty() {
        return Some("mysql-declare-handler-actions");
    }
    let first = first_word(after)?;
    if matches!(first, "CONTINUE" | "EXIT" | "UNDO") {
        let rest = &after[1..];
        if rest.is_empty() {
            return Some("mysql-declare-handler");
        }
        if is_word(&rest[0], "HANDLER") {
            let tail = &rest[1..];
            if tail.is_empty() {
                return Some("mysql-declare-handler-for");
            }
            if is_word(&tail[0], "FOR") {
                let cond = &tail[1..];
                if cond.is_empty() {
                    return Some("mysql-declare-condition-value");
                }
                return declare_handler_condition_clause(cond, dialect);
            }
            return Some("mysql-declare-handler-for");
        }
        return Some("mysql-declare-handler");
    }
    // Cursor declaration: DECLARE name [INSENSITIVE] [SCROLL] CURSOR FOR select
    let words = top_level_word_positions(after);
    if let Some(cursor_pos) = words.iter().find(|(_, w)| *w == "CURSOR").map(|(p, _)| *p) {
        let mut tail = &after[cursor_pos + 1..];
        while tail.first().is_some_and(|t| is_word(t, "INSENSITIVE") || is_word(t, "SCROLL")) {
            tail = &tail[1..];
        }
        if tail.is_empty() {
            return Some("mysql-declare-cursor-for");
        }
        if is_word(&tail[0], "FOR") {
            let body = &tail[1..];
            if body.is_empty() {
                return Some("mysql-select-start");
            }
            return select_clause(body, dialect);
        }
        Some("mysql-declare-cursor-for")
    } else if words.iter().any(|(_, w)| matches!(*w, "INSENSITIVE" | "SCROLL"))
        && !words.iter().any(|(_, w)| *w == "CURSOR")
    {
        let has_insensitive = words.iter().any(|(_, w)| *w == "INSENSITIVE");
        let has_scroll = words.iter().any(|(_, w)| *w == "SCROLL");
        if has_insensitive && has_scroll {
            Some("mysql-declare-cursor")
        } else if has_insensitive {
            Some("mysql-declare-cursor-after-insensitive")
        } else {
            Some("mysql-declare-cursor-after-scroll")
        }
    } else if let Some(cond_pos) = words.iter().find(|(_, w)| *w == "CONDITION").map(|(p, _)| *p) {
        let tail = &after[cond_pos + 1..];
        if tail.is_empty() {
            return Some("mysql-declare-condition-for");
        }
        if is_word(&tail[0], "FOR") {
            let val = &tail[1..];
            if val.is_empty() {
                return Some("mysql-declare-condition-value");
            }
            return Some(NO_SUGGEST);
        }
        Some("mysql-declare-condition-for")
    } else if words.iter().any(|(_, w)| *w == "CURSOR") {
        Some("mysql-declare-cursor-options")
    } else {
        // Variable declaration: DECLARE var [, var] type [DEFAULT ...]
        let items = split_top_items(after);
        let current = current_item(&items);
        if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
            return Some("mysql-routine-param-name");
        }
        let cwords = top_words(&items);
        if matches!(cwords.last(), Some(&"DEFAULT")) {
            return Some("mysql-expression");
        }
        // If one word (var name) -> data type, CURSOR or CONDITION.
        if cwords.len() == 1 {
            return Some(if after.iter().any(|token| matches!(token, Tok::Comma)) {
                "mysql-data-type"
            } else {
                "mysql-declare-variable-kind"
            });
        }
        // If DEFAULT appears after type -> expression
        if cwords.iter().any(|w| *w == "DEFAULT") {
            return Some("mysql-expression");
        }
        if cwords.contains(&"DEFAULT") {
            let default_pos = words.iter().position(|(_, w)| *w == "DEFAULT").map(|i| words[i].0 + 1);
            if let Some(pos) = default_pos {
                let tail = &after[pos..];
                if tail.is_empty() {
                    return Some("mysql-expression");
                }
            }
        }
        Some("mysql-declare-variable-tail")
    }
}

fn declare_handler_condition_clause(
    cond: &[Tok],
    dialect: Option<Dialect>,
) -> Option<&'static str> {
    let mut index = 0usize;
    loop {
        if index >= cond.len() {
            return Some("mysql-declare-condition-value");
        }
        if matches!(cond[index], Tok::Comma) {
            index += 1;
            if index >= cond.len() {
                return Some("mysql-declare-condition-value");
            }
            continue;
        }
        match &cond[index] {
            Tok::Word(word) if word == "SQLSTATE" => {
                index += 1;
                if is_word(cond.get(index).unwrap_or(&Tok::Comma), "VALUE") {
                    index += 1;
                }
                match cond.get(index) {
                    Some(Tok::String) => index += 1,
                    _ => return Some("mysql-string-value"),
                }
            }
            Tok::Word(word) if word == "NOT" => {
                index += 1;
                if is_word(cond.get(index).unwrap_or(&Tok::Comma), "FOUND") {
                    index += 1;
                } else if cond.get(index).is_none() {
                    return Some("mysql-declare-not-found");
                } else {
                    return Some("mysql-declare-condition-value");
                }
            }
            Tok::Word(word)
                if matches!(word.as_str(), "SQLWARNING" | "SQLEXCEPTION") =>
            {
                index += 1;
            }
            Tok::Word(_) => {
                index += 1;
            }
            _ => break,
        }
        if matches!(cond.get(index), Some(Tok::Comma)) {
            index += 1;
            if index >= cond.len() {
                return Some("mysql-declare-condition-value");
            }
            continue;
        }
        let statement = &cond[index..];
        if statement.is_empty() {
            return Some("mysql-program-statement");
        }
        return dispatch_program_body(statement, dialect);
    }
    let statement = &cond[index..];
    if statement.is_empty() {
        Some("mysql-program-statement")
    } else {
        dispatch_program_body(statement, dialect)
    }
}

pub(super) fn program_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if tokens.is_empty() {
        return None;
    }
    let first = first_word(tokens)?;
    match first {
        "IF" | "ELSEIF" => if_clause(tokens, dialect),
        "ELSE" => {
            if tokens.len() == 1 {
                return Some("mysql-program-statement");
            }
            let body = &tokens[1..];
            if body.is_empty() {
                return Some("mysql-program-statement");
            }
            dispatch_program_body(body, dialect)
        }
        "END" => {
            if tokens.len() == 1 {
                return Some("mysql-end-kind");
            }
            let next = word(&tokens[1])?;
            if matches!(next, "IF" | "CASE" | "LOOP" | "REPEAT" | "WHILE" | "FOR") && tokens.len() == 2 {
                return Some("mysql-program-statement");
            }
            Some(NO_SUGGEST)
        }
        "CASE" => case_clause(tokens, dialect),
        "WHEN" => {
            if tokens.len() == 1 {
                return Some("mysql-expression");
            }
            when_clause(tokens, dialect)
        }
        "THEN" => {
            if tokens.len() == 1 {
                return Some("mysql-program-statement");
            }
            dispatch_program_body(&tokens[1..], dialect)
        }
        "LOOP" => {
            if tokens.len() == 1 {
                return Some("mysql-loop-body");
            }
            dispatch_program_body(&tokens[1..], dialect)
        }
        "REPEAT" => {
            if tokens.len() == 1 {
                return Some("mysql-loop-body");
            }
            dispatch_program_body(&tokens[1..], dialect)
        }
        "WHILE" => {
            if tokens.len() == 1 {
                return Some("mysql-expression");
            }
            let last = last_word(tokens).unwrap_or("");
            if last == "DO" {
                return Some("mysql-program-statement");
            }
            if last == "END" {
                return Some("mysql-end-kind");
            }
            if is_condition_complete(tokens) {
                Some("mysql-while-do")
            } else {
                Some("mysql-expression")
            }
        }
        "UNTIL" => {
            if tokens.len() == 1 {
                return Some("mysql-expression");
            }
            let last = last_word(tokens).unwrap_or("");
            if tokens.iter().any(|t| is_word(t, "END"))
                && matches!(last, "REPEAT" | "FOR" | "WHILE" | "LOOP")
            {
                return Some("mysql-program-statement");
            }
            Some("mysql-expression")
        }
        "DO" => Some("mysql-expression"),
        "LEAVE" | "ITERATE" => Some("mysql-leave-iterate"),
        "RETURN" => Some("mysql-expression"),
        "SIGNAL" => signal_clause(tokens, false, dialect),
        "RESIGNAL" => signal_clause(tokens, true, dialect),
        "GET" => get_clause(tokens),
        "OPEN" => Some("mysql-open-cursor"),
        "FETCH" => fetch_clause(tokens),
        "CLOSE" => Some("mysql-close-cursor"),
        "DECLARE" => declare_clause(tokens, dialect),
        "SET" => set_clause(tokens, dialect),
        "CALL" => super::dml::call_clause(tokens),
        "SELECT" | "WITH" | "TABLE" | "VALUES" => select_clause(tokens, dialect),
        "INSERT" => super::dml::insert_clause(tokens, dialect),
        "REPLACE" => super::dml::replace_clause(tokens, dialect),
        "UPDATE" => super::dml::update_clause(tokens),
        "DELETE" => super::dml::delete_clause(tokens),
        "BEGIN" => {
            if tokens.len() == 1 {
                return Some("mysql-program-statement");
            }
            dispatch_program_body(&tokens[1..], dialect)
        }
        "START" | "COMMIT" | "ROLLBACK" => transaction_clause(tokens, dialect, first),
        _ => Some("mysql-program-statement"),
    }
}

fn if_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let first = first_word(tokens)?;
    if matches!(first, "ELSEIF") {
        if tokens.len() == 1 {
            return Some("mysql-expression");
        }
        let last = last_word(tokens).unwrap_or("");
        if last == "THEN" {
            return Some("mysql-program-statement");
        }
        if is_condition_complete(tokens) {
            return Some("mysql-then");
        }
        return Some("mysql-expression");
    }
    // IF ... THEN <body>
    if let Some(then_pos) = top_level_word_index(tokens, "THEN") {
        let body = &tokens[then_pos + 1..];
        if body.is_empty() {
            return Some("mysql-program-statement");
        }
        return dispatch_program_body(body, dialect);
    }
    if tokens.len() == 1 {
        return Some("mysql-expression");
    }
    if is_condition_complete(tokens) {
        return Some("mysql-then");
    }
    Some("mysql-expression")
}

fn when_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if let Some(then_pos) = top_level_word_index(tokens, "THEN") {
        let body = &tokens[then_pos + 1..];
        if body.is_empty() {
            return Some("mysql-program-statement");
        }
        return dispatch_program_body(body, dialect);
    }
    if is_condition_complete(tokens) {
        return Some("mysql-case-when-then");
    }
    Some("mysql-expression")
}

fn case_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-case-start");
    }
    if let Some(then_pos) = top_level_word_index(tokens, "THEN") {
        let body = &tokens[then_pos + 1..];
        if body.is_empty() {
            return Some("mysql-program-statement");
        }
        return dispatch_program_body(body, dialect);
    }
    if let Some(else_pos) = top_level_word_index(tokens, "ELSE") {
        let body = &tokens[else_pos + 1..];
        if body.is_empty() {
            return Some("mysql-program-statement");
        }
        return dispatch_program_body(body, dialect);
    }
    let last = last_word(tokens).unwrap_or("");
    match last {
        "WHEN" => Some("mysql-expression"),
        "CASE" => Some("mysql-case-start"),
        _ => {
            if tokens.iter().any(|t| is_word(t, "WHEN")) {
                if is_condition_complete(tokens) {
                    Some("mysql-case-when-then")
                } else {
                    Some("mysql-expression")
                }
            } else {
                Some("mysql-case-start")
            }
        }
    }
}

fn is_condition_complete(tokens: &[Tok]) -> bool {
    let Some(last) = tokens.last() else {
        return false;
    };
    if !matches!(last, Tok::Word(_) | Tok::Close | Tok::String) {
        return false;
    }
    !is_incomplete_expression(last)
}

fn strip_statement_label(mut body: &[Tok]) -> &[Tok] {
    loop {
        if body.len() >= 2
            && matches!(body[0], Tok::Word(_))
            && matches!(body[1], Tok::Other(':'))
        {
            body = &body[2..];
        } else {
            break;
        }
    }
    body
}

fn dispatch_program_body(body: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
    let body = strip_statement_label(body);
    if body.is_empty() {
        return Some("mysql-program-statement");
    }
    // If a statement separator/semicolon isn't in tokens, the current fragment
    // may start with a new statement after a keyword (THEN/ELSE/DO/BEGIN).
    match first_word(body)? {
        "SELECT" | "WITH" | "TABLE" | "VALUES" => select_clause(body, dialect),
        "INSERT" => super::dml::insert_clause(body, dialect),
        "REPLACE" => super::dml::replace_clause(body, dialect),
        "UPDATE" => super::dml::update_clause(body),
        "DELETE" => super::dml::delete_clause(body),
        "SET" => set_clause(body, dialect),
        "DECLARE" => declare_clause(body, dialect),
        "IF" | "ELSEIF" | "ELSE" | "END" | "CASE" | "WHEN" | "THEN" | "LOOP" | "REPEAT"
        | "WHILE" | "UNTIL" | "LEAVE" | "ITERATE" | "RETURN" | "SIGNAL" | "RESIGNAL" | "GET"
        | "OPEN" | "FETCH" | "CLOSE" | "DO" | "CALL" | "BEGIN" | "START" | "COMMIT"
        | "ROLLBACK" => program_clause(body, dialect),
        _ => Some("mysql-program-statement"),
    }
}

fn signal_set_tail(tail: &[Tok]) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-signal-information");
    }
    let items = split_top_items(tail);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some("mysql-signal-information");
    }
    let words = top_words(&items);
    if let Some(equal_index) = current.iter().position(|token| matches!(token, Tok::Eq)) {
        let rhs = &current[equal_index + 1..];
        if rhs.is_empty() {
            return Some("mysql-expression");
        }
        let last = rhs.last().unwrap();
        if is_incomplete_expression(last) || matches!(last, Tok::Other(_)) {
            return Some("mysql-expression");
        }
        return Some(NO_SUGGEST);
    }
    if words.is_empty() {
        return Some("mysql-signal-information");
    }
    if matches!(current.last(), Some(Tok::Word(_))) {
        return Some("mysql-signal-operator");
    }
    Some("mysql-signal-information")
}

fn signal_clause(tokens: &[Tok], _resignal: bool, _dialect: Option<Dialect>) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-signal-sqlstate");
    }
    let after = &tokens[1..];
    let words = top_level_word_positions(after);
    if let Some(&(set_pos, _)) = words.iter().find(|(_, word)| *word == "SET") {
        return signal_set_tail(&after[set_pos + 1..]);
    }
    let first = first_word(after)?;
    if first == "SQLSTATE" {
        let rest = &after[1..];
        if rest.is_empty() {
            return Some("mysql-string-value");
        }
        let mut index = 0usize;
        if is_word(&rest[index], "VALUE") {
            index += 1;
            if index >= rest.len() {
                return Some("mysql-string-value");
            }
        }
        if matches!(rest.get(index), Some(Tok::String)) {
            return Some("mysql-signal-tail");
        }
        return Some("mysql-string-value");
    }
    if first == "SET" {
        return signal_set_tail(&after[1..]);
    }
    // SIGNAL/RESIGNAL condition_name: next is SET.
    Some("mysql-signal-tail")
}

fn get_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-get-diagnostics");
    }
    let after = &tokens[1..];
    let words = top_level_word_positions(after);
    let Some(&(diagnostics_pos, _)) = words
        .iter()
        .find(|(_, word)| *word == "DIAGNOSTICS")
    else {
        return match last_word(after) {
            Some("CURRENT" | "STACKED") => Some("mysql-get-current-diagnostics"),
            _ => Some(NO_SUGGEST),
        };
    };
    let rest = &after[diagnostics_pos + 1..];
    if rest.is_empty() {
        return Some("mysql-diagnostics-target");
    }
    let items = split_top_items(rest);
    let current = current_item(&items);
    if current.is_empty() || matches!(current.last(), Some(Tok::Comma)) {
        return Some("mysql-diagnostics-target");
    }
    let current_words: Vec<(usize, &str)> = top_level_word_positions(current);
    let mut offset = 0usize;
    if current_words
        .first()
        .is_some_and(|(_, word)| *word == "CONDITION")
    {
        let condition_pos = current_words[0].0;
        let after_condition = &current[condition_pos + 1..];
        if after_condition.is_empty() {
            return Some("mysql-diagnostics-target");
        }
        // Condition number/name token consumed; target variable follows.
        offset = condition_pos + 2;
    }
    let tail = &current[offset.min(current.len())..];
    if let Some(equal_index) = tail.iter().position(|token| matches!(token, Tok::Eq)) {
        let rhs = &tail[equal_index + 1..];
        if rhs.is_empty() {
            return Some("mysql-diagnostics-item");
        }
        if matches!(
            rhs.last(),
            Some(Tok::Other('+' | '-' | '*' | '/' | '%' | '&' | '|' | '^' | ','))
        ) {
            return Some("mysql-diagnostics-item");
        }
        return Some(NO_SUGGEST);
    }
    if !tail.is_empty() && matches!(tail.last(), Some(Tok::Word(_))) {
        return Some("mysql-diagnostics-eq");
    }
    Some("mysql-diagnostics-target")
}

fn fetch_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-fetch-modes");
    }
    let words = top_level_word_positions(tokens);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    match last {
        "NEXT" | "PRIOR" | "FIRST" | "LAST" | "ABSOLUTE" | "RELATIVE" => Some("mysql-fetch-from"),
        "FROM" => Some("mysql-cursor-name"),
        _ => {
            if words.iter().any(|(_, w)| *w == "FROM") {
                Some(NO_SUGGEST)
            } else {
                Some("mysql-fetch-from")
            }
        }
    }
}
