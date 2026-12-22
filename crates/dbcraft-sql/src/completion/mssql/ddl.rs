use super::*;
use super::states::*;

// --- CREATE / ALTER / DROP ------------------------------------------------

pub(super) fn create_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn alter_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn drop_clause(tokens: &[Tok]) -> Option<&'static str> {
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

pub(super) fn truncate_clause(tokens: &[Tok]) -> Option<&'static str> {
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
