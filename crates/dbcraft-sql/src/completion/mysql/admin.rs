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
                match last_word(tail) {
                    Some("TO") => Some("mysql-user-name"),
                    Some("NONE") | Some("ALL") => Some("mysql-set-default-role-to"),
                    _ => {
                        if !tail.iter().any(|t| is_word(t, "TO")) {
                            Some("mysql-set-default-role-to")
                        } else {
                            Some(NO_SUGGEST)
                        }
                    }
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
                    return Some("mysql-user-name");
                }
                let tail = &rest[1..];
                if tail.iter().any(|t| matches!(t, Tok::Eq)) {
                    return Some("mysql-set-password-value");
                }
                return Some("mysql-set-operator");
            }
            if matches!(rest.last(), Some(Tok::Eq)) {
                let tail_before = &rest[..rest.len() - 1];
                if tail_before.iter().any(|t| matches!(t, Tok::Eq)) {
                    return Some("mysql-set-password-value");
                }
                return Some("mysql-set-password-value");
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
            if matches!(c, ':' | '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^') {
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
            return Some("mysql-user-name");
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

fn grant_principal_clause(tail: &[Tok], _verb: &str) -> Option<&'static str> {
    // tail begins after TO/FROM; user list may be quoted 'user'@'host'.
    if tail.is_empty() {
        return Some("mysql-user-name");
    }
    if matches!(tail.last(), Some(Tok::Comma)) {
        return Some("mysql-user-name");
    }
    let words = top_level_word_positions(tail);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    let prev = if words.len() >= 2 {
        words[words.len() - 2].1
    } else {
        ""
    };
    match last {
        "WITH" => Some("mysql-grant-with"),
        "GRANT" | "ADMIN" if prev == "WITH" => Some("mysql-grant-with-option"),
        "OPTION" if prev == "GRANT" || prev == "ADMIN" => Some("mysql-grant-tail"),
        "AS" => Some("mysql-grant-as"),
        "CASCADE" | "RESTRICT" => Some(NO_SUGGEST),
        "USING" => Some("mysql-user-name"),
        "ROLE" if prev == "WITH" => Some("mysql-role-name"),
        _ => {
            if matches!(tail.last(), Some(Tok::String)) {
                return Some("mysql-grant-tail");
            }
            if words.iter().any(|(_, w)| *w == "WITH") && !tail.iter().any(|t| is_word(t, "OPTION")) {
                if last == "GRANT" || last == "ADMIN" {
                    return Some("mysql-grant-with-option");
                }
            }
            Some("mysql-grant-tail")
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
        "ENGINES" | "PRIVILEGES" | "PLUGINS" | "PROFILES" | "REPLICAS" => Some(NO_SUGGEST),
        "COLLATION" | "COLLATIONS" | "CHARSET" | "CHARACTER" => {
            show_like_where_tail(&after[1..])
        }
        "WARNINGS" | "ERRORS" => {
            let rest = &after[1..];
            if rest.is_empty() {
                return Some("mysql-limit-number");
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
        "PROFILE" => Some(NO_SUGGEST),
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
        return Some(NO_SUGGEST);
    }
    Some(NO_SUGGEST)
}

fn show_like_where_tail(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-show-like-where");
    }
    let last = last_word(rest).unwrap_or("");
    if last == "LIKE" {
        return Some("mysql-string-value");
    }
    if last == "WHERE" {
        return Some("mysql-show-where");
    }
    if matches!(rest.last(), Some(Tok::String)) {
        return Some(NO_SUGGEST);
    }
    Some("mysql-show-like-where")
}

fn show_from_db_tail(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-show-tables-tail");
    }
    let words = top_level_word_positions(rest);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    match last {
        "FROM" | "IN" => Some("use"),
        "LIKE" => Some("mysql-string-value"),
        "WHERE" => Some("mysql-show-where"),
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
    let words = top_level_word_positions(rest);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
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
                Some("mysql-show-like-where")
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
        "EVENT" | "USER" => Some(NO_SUGGEST),
        _ => Some("mysql-show-create"),
    }
}

fn show_grants_clause(rest: &[Tok]) -> Option<&'static str> {
    if rest.is_empty() {
        return Some("mysql-show-grants-for");
    }
    if rest.last().is_some_and(|t| is_word(t, "FOR")) {
        return Some("mysql-user-name");
    }
    if rest.last().is_some_and(|t| is_word(t, "USING")) {
        return Some("mysql-role-name");
    }
    let words = top_level_word_positions(rest);
    if words.iter().any(|(_, w)| *w == "USING") {
        Some(NO_SUGGEST)
    } else if words.iter().any(|(_, w)| *w == "FOR") {
        if rest.len() >= 2 {
            Some("mysql-show-grants-using")
        } else {
            Some("mysql-user-name")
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
        // DESCRIBE tbl [col | wild]
        let after = &tokens[1..];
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
                if rest.len() == 1 {
                    return Some("mysql-limit-number");
                }
                // optional FORMAT after connection id
                let tail = &rest[2..];
                if tail.is_empty() {
                    return Some("mysql-explain-format-eq");
                }
                return Some("mysql-explain-format");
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
    let mut i = 0usize;
    while i < after.len() {
        if matches!(word(&after[i]), Some("NO_WRITE_TO_BINLOG" | "LOCAL")) {
            i += 1;
        } else {
            break;
        }
    }
    if i >= after.len() {
        return Some("mysql-maintenance-verb");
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
    if last == "PARTITION" {
        return Some("mysql-partition-open");
    }
    if matches!(tables.last(), Some(Tok::Close)) {
        // After PARTITION (...) or after table name? If last top-level was PARTITION list closed.
        if tail_has_word(tables, "PARTITION") {
            return Some("mysql-maintenance-tail");
        }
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
    let words = top_level_word_positions(after);
    if matches!(after.last(), Some(Tok::Comma)) {
        return Some("mysql-flush-target");
    }
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    if matches!(last, "NO_WRITE_TO_BINLOG" | "LOCAL") {
        return Some("mysql-flush-target");
    }
    // If we have a complete option, expect comma or end. Offer options again.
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
        "PERSIST" => {
            if after.len() == 1 {
                Some("mysql-reset-persist")
            } else if matches!(after.last(), Some(Tok::Comma)) {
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
    let prev = if words.len() >= 2 {
        words[words.len() - 2].1
    } else {
        ""
    };
    if rollback && last == "TO" {
        return Some("mysql-rollback-to");
    }
    if rollback && prev == "TO" {
        if last == "SAVEPOINT" {
            return Some("mysql-savepoint-name");
        }
        return Some(NO_SUGGEST);
    }
    match last {
        "WORK" => Some("mysql-transaction-after-work"),
        "AND" => Some("mysql-transaction-after-and"),
        "NO" => Some("mysql-transaction-after-no"),
        "CHAIN" => Some("mysql-transaction-after-no"),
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
            "LOCAL" if prev_word_of(&words, "READ") => Some("mysql-lock-kind"),
            "WRITE" => Some(NO_SUGGEST),
            _ => {
                if words.iter().any(|w| matches!(*w, "READ" | "WRITE" | "LOCAL")) {
                    return Some(NO_SUGGEST);
                }
                if matches!(current.last(), Some(Tok::Word(_))) && words.len() == 1 {
                    // table name typed -> READ/WRITE (or alias AS)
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
                // Handler condition list; after condition complete, body starts.
                let words = top_level_word_positions(cond);
                let last = words.last().map(|(_, w)| *w).unwrap_or("");
                if matches!(last, "SQLWARNING" | "SQLEXCEPTION" | "FOUND") {
                    return Some("mysql-program-statement");
                }
                if matches!(last, "SQLSTATE") || (words.len() >= 2 && words[words.len() - 2].1 == "SQLSTATE") {
                    return Some(NO_SUGGEST);
                }
                if matches!(cond.last(), Some(Tok::Word(_))) && words.len() == 1 {
                    return Some("mysql-handler-condition-tail");
                }
                return Some("mysql-program-statement");
            }
            return Some("mysql-declare-handler-for");
        }
        return Some("mysql-declare-handler");
    }
    // Cursor declaration: DECLARE name [INSENSITIVE] [SCROLL] CURSOR FOR select
    let words = top_level_word_positions(after);
    if let Some(cursor_pos) = words.iter().find(|(_, w)| *w == "CURSOR").map(|(p, _)| *p) {
        let tail = &after[cursor_pos + 1..];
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
    } else if words.iter().any(|(_, w)| matches!(*w, "INSENSITIVE" | "SCROLL")) && !words.iter().any(|(_, w)| *w == "CURSOR") {
        Some("mysql-declare-cursor-options")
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
        // If one word (var name) -> data type
        if cwords.len() == 1 {
            return Some("mysql-data-type");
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
            if matches!(next, "IF" | "CASE" | "LOOP" | "REPEAT" | "WHILE") && tokens.len() == 2 {
                return Some(NO_SUGGEST);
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

fn dispatch_program_body(body: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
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

fn signal_clause(tokens: &[Tok], resignal: bool, dialect: Option<Dialect>) -> Option<&'static str> {
    let _ = dialect;
    if tokens.len() == 1 {
        return Some("mysql-signal-sqlstate");
    }
    let first = first_word(&tokens[1..])?;
    match first {
        "SQLSTATE" => {
            let rest = &tokens[2..];
            if rest.is_empty() {
                return Some("mysql-string-value");
            }
            let words = top_level_word_positions(rest);
            let last = words.last().map(|(_, w)| *w).unwrap_or("");
            if matches!(rest.last(), Some(Tok::String)) && !words.iter().any(|(_, w)| *w == "SET") {
                return Some("mysql-signal-tail");
            }
            match last {
                "SET" => Some("mysql-signal-information"),
                "VALUE" => Some("mysql-string-value"),
                _ => {
                    if words.iter().any(|(_, w)| *w == "SET") {
                        if rest.iter().any(|t| matches!(t, Tok::Eq)) {
                            return Some("mysql-expression");
                        }
                        if matches!(rest.last(), Some(Tok::Comma)) {
                            return Some("mysql-signal-information");
                        }
                        if matches!(last, "MESSAGE_TEXT" | "MYSQL_ERRNO" | "SCHEMA_NAME" | "TABLE_NAME" | "COLUMN_NAME" | "CONSTRAINT_NAME" | "CURSOR_NAME") && matches!(rest.last(), Some(Tok::Word(_))) {
                            return Some("mysql-signal-operator");
                        }
                        return Some("mysql-signal-information");
                    }
                    Some(NO_SUGGEST)
                }
            }
        }
        "SET" => {
            let rest = &tokens[2..];
            if rest.is_empty() {
                Some("mysql-signal-information")
            } else if rest.iter().any(|t| matches!(t, Tok::Eq)) {
                Some("mysql-expression")
            } else {
                Some("mysql-signal-information")
            }
        }
        _ => {
            if resignal {
                Some("mysql-signal-sqlstate")
            } else {
                Some("mysql-signal-sqlstate")
            }
        }
    }
}

fn get_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() == 1 {
        return Some("mysql-get-diagnostics");
    }
    let words = top_level_word_positions(tokens);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    match last {
        "CURRENT" | "STACKED" => Some("mysql-get-current-diagnostics"),
        "DIAGNOSTICS" => Some("mysql-diagnostics-items"),
        _ => Some(NO_SUGGEST),
    }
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
