use super::*;
use super::states::*;

// --- SET options ----------------------------------------------------------

pub(super) fn set_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn declare_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn transaction_clause(tokens: &[Tok], verb: &str) -> Option<&'static str> {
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

pub(super) fn grant_clause(tokens: &[Tok], verb: &str) -> Option<&'static str> {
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

pub(super) fn backup_restore_clause(tokens: &[Tok], verb: &str) -> Option<&'static str> {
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

pub(super) fn update_statistics_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn enable_disable_clause(tokens: &[Tok], _verb: &str) -> Option<&'static str> {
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

pub(super) fn dbcc_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("dbcc");
    }
    if top_level_word_position(tokens, "WITH").is_some() {
        return Some("dbcc-with");
    }
    Some("mssql-dbcc-with")
}

pub(super) fn raiserror_clause(tokens: &[Tok]) -> Option<&'static str> {
    if last_word(tokens) == Some("WITH") {
        return Some("mssql-raiserror-with");
    }
    Some(NO_SUGGEST)
}

pub(super) fn waitfor_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-waitfor-modes");
    }
    Some(NO_SUGGEST)
}

pub(super) fn shutdown_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn reconfigure_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn kill_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn fetch_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn cursor_statement_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-cursor-name");
    }
    Some(NO_SUGGEST)
}

pub(super) fn else_clause(tokens: &[Tok]) -> Option<&'static str> {
    if tokens.len() <= 1 {
        return Some("mssql-statement-start");
    }
    None
}

pub(super) fn exec_clause(tokens: &[Tok]) -> Option<&'static str> {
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

// --- GRANT helpers ---------------------------------------------------------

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
