use super::*;
use super::states::*;

fn is_mariadb_dialect(dialect: Option<Dialect>) -> bool {
    matches!(dialect, Some(Dialect::MariaDb))
}

// ---------------------------------------------------------------------------
// CREATE
// ---------------------------------------------------------------------------

pub(super) fn create_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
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
                    // CREATE SPATIAL REFERENCE SYSTEM / CREATE UNIQUE INDEX ...
                    if word == "SPATIAL" && is_word(&tokens[i + 1], "REFERENCE") {
                        if i + 2 >= tokens.len() {
                            return Some("mysql-create-spatial-ref");
                        }
                        return Some("mysql-create-spatial-ref");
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
                        i += 2;
                    }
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
                        return Some("mysql-routine-name");
                    }
                    return Some(NO_SUGGEST);
                }
                _ => return Some(NO_SUGGEST),
            },
            _ => return Some(NO_SUGGEST),
        }
    }
    Some("mysql-create-keywords")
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
        let option = current
            .iter()
            .rev()
            .filter_map(word)
            .next()
            .unwrap_or("");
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
        "COMMENT" | "COMPRESSION" | "DATA" | "INDEX" | "ENCRYPTION" | "ENGINE_ATTRIBUTE"
        | "SECONDARY_ENGINE_ATTRIBUTE" => {
            if last == "DATA" || last == "INDEX" {
                Some("mysql-table-options")
            } else if last == "ENCRYPTION" {
                Some("mysql-encryption-value")
            } else {
                Some("mysql-string-value")
            }
        }
        "ROW_FORMAT" => Some("mysql-row-format"),
        "KEY_BLOCK_SIZE" | "STATS_SAMPLE_PAGES" | "AVG_ROW_LENGTH" | "MAX_ROWS" | "MIN_ROWS"
        | "DELAY_KEY_WRITE" | "TABLESPACE" => Some("mysql-table-option-number"),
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
        "PACK_KEYS" => "mysql-pack-keys",
        "CHECKSUM" => "mysql-checksum-value",
        "INSERT_METHOD" => "mysql-insert-method",
        "STATS_AUTO_RECALC" | "STATS_PERSISTENT" => "mysql-collation-option",
        "COMMENT" | "COMPRESSION" | "DATA" | "INDEX" | "ENGINE_ATTRIBUTE"
        | "SECONDARY_ENGINE_ATTRIBUTE" => "mysql-string-value",
        "AUTO_INCREMENT" | "KEY_BLOCK_SIZE" | "STATS_SAMPLE_PAGES" | "AVG_ROW_LENGTH"
        | "MAX_ROWS" | "MIN_ROWS" | "DELAY_KEY_WRITE" | "TABLESPACE" => {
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
        "KEY" if matches!(prev, "PRIMARY" | "FOREIGN") => "mysql-key-index-kind",
        "UNIQUE" => "mysql-key-index-kind",
        "GENERATED" => "mysql-generated-always",
        "ALWAYS" if prev == "GENERATED" => "mysql-generated-as",
        "AS" if prev == "ALWAYS" => "mysql-generated-as",
        "VIRTUAL" | "STORED" => "mysql-column-options",
        "REFERENCES" => "mysql-fk-references-table",
        "COLLATE" => "mysql-collation-name",
        "CHARACTER" => "mysql-database-character",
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
    if has_close
        && matches!(
            first,
            "INDEX" | "KEY" | "UNIQUE" | "PRIMARY" | "FULLTEXT" | "SPATIAL"
        )
    {
        // After the key_part list, remaining words are index options.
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
    if last == "ON" {
        return Some("mysql-fk-on");
    }
    if words.len() >= 2
        && words[words.len() - 2] == "ON"
        && matches!(last, "DELETE" | "UPDATE")
    {
        return Some("mysql-fk-on-action");
    }
    if matches!(last, "ACTION" | "CASCADE" | "NULL" | "DEFAULT" | "RESTRICT")
        && words.contains(&"ON")
    {
        return Some("mysql-fk-next");
    }
    if last == "MATCH" {
        return Some("mysql-fk-match");
    }
    if matches!(last, "FULL" | "PARTIAL" | "SIMPLE") && words.contains(&"MATCH") {
        return Some("mysql-fk-tail");
    }
    if last == "REFERENCES" {
        return Some("mysql-fk-references-table");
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
    if len >= 3
        && words[len - 3].1 == "WITH"
        && matches!(words[len - 2].1, "CASCADED" | "LOCAL")
        && words[len - 1].1 == "CHECK"
    {
        return Some("mysql-view-check-option");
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
    _is_function: bool,
    dialect: Option<Dialect>,
) -> Option<&'static str> {
    if tail.is_empty() {
        return Some("mysql-routine-characteristics");
    }
    // Characteristics are a sequence; inspect last words.
    let items = split_top_items(tail);
    let current = current_item(&items);
    let words = top_words(&items);
    if current.is_empty() {
        return Some("mysql-routine-characteristics");
    }
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    // If a body statement has started, delegate to program/query handling.
    if let Some(first) = words.first() {
        if matches!(*first, "BEGIN" | "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "SET" | "DECLARE" | "IF" | "CASE" | "LOOP" | "REPEAT" | "WHILE" | "RETURN" | "CALL") {
            if matches!(*first, "SELECT") {
                return select_clause(tail, dialect);
            }
            if matches!(*first, "INSERT") {
                return super::dml::insert_clause(tail, dialect);
            }
            if matches!(*first, "UPDATE") {
                return super::dml::update_clause(tail);
            }
            if matches!(*first, "DELETE") {
                return super::dml::delete_clause(tail);
            }
            return super::admin::program_clause(tail, dialect);
        }
    }
    match last {
        "RETURNS" => Some("mysql-data-type"),
        "LANGUAGE" => Some("mysql-routine-language"),
        "NOT" => Some("mysql-routine-not-deterministic"),
        "DETERMINISTIC" => Some("mysql-routine-characteristics"),
        "CONTAINS" | "NO" => Some("mysql-routine-sql"),
        "READS" | "MODIFIES" => Some("mysql-routine-sql"),
        "SQL" => {
            if prev == "SECURITY" {
                Some("mysql-routine-security")
            } else {
                Some("mysql-routine-sql-data")
            }
        }
        "COMMENT" => Some("mysql-string-value"),
        "SECURITY" => Some("mysql-routine-security"),
        "DATA" if matches!(prev, "SQL" | "CONTAINS") => Some("mysql-routine-characteristics"),
        "DEFINER" | "INVOKER" if prev == "SECURITY" => Some("mysql-routine-characteristics"),
        _ => {
            if matches!(current.last(), Some(Tok::String)) {
                Some("mysql-routine-characteristics")
            } else {
                Some("mysql-routine-characteristics")
            }
        }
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
                if body.first().is_some_and(|t| is_word(t, "FOLLOWS") || is_word(t, "PRECEDES")) {
                    body = &body[1..];
                    if !body.is_empty() {
                        body = &body[1..];
                    }
                }
                if body.is_empty() {
                    return Some("mysql-trigger-order");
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
    let (last_pos, last) = *words.last()?;
    let prev = if words.len() >= 2 {
        words[words.len() - 2].1
    } else {
        ""
    };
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
        "AT" | "EVERY" => Some("mysql-event-time"),
        "STARTS" | "ENDS" => Some("mysql-event-time"),
        "COMPLETION" => Some("mysql-event-completion-tail"),
        "NOT" if words.len() >= 2 && words[words.len() - 2].1 == "COMPLETION" => {
            Some("mysql-event-preserve")
        }
        "PRESERVE" => Some("mysql-event-tail"),
        "ENABLE" | "DISABLE" => Some("mysql-event-enable-disable"),
        "REPLICA" if words.len() >= 2 && words[words.len() - 2].1 == "ON" => {
            Some("mysql-event-tail")
        }
        "COMMENT" => Some("mysql-string-value"),
        "DO" => Some("mysql-event-do-start"),
        _ => {
            if is_numeric_word(&rest[last_pos]) {
                return Some("mysql-event-interval-unit");
            }
            if tail_contains_word(rest, &["DO"]) {
                return program_tail(rest, None);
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
    if matches!(current.last(), Some(Tok::String)) {
        if matches!(last, "BY" | "AS") {
            return Some("mysql-user-tail");
        }
        return Some("mysql-user-tail");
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
        return Some("mysql-if-not");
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
    if is_word(&rest[0], "ADD") {
        if rest.len() == 1 {
            return Some("mysql-datafile-option");
        }
        if is_word(&rest[1], "DATAFILE") {
            if rest.len() == 2 {
                return Some("mysql-string-value");
            }
            return Some("mysql-tablespace-tail");
        }
    }
    if is_word(&rest[0], "ENGINE") {
        if rest.len() == 1 {
            return Some("mysql-engine-option");
        }
        return Some("mysql-tablespace-tail");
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
    let last = last_word(rest).unwrap_or("");
    match last {
        "WRAPPER" => Some("mysql-server-wrapper"),
        "OPTIONS" => Some("mysql-server-options"),
        _ => Some("mysql-server-tail"),
    }
}

// ---------------------------------------------------------------------------
// ALTER
// ---------------------------------------------------------------------------

pub(super) fn alter_clause(tokens: &[Tok], dialect: Option<Dialect>) -> Option<&'static str> {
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
                        return Some("mysql-event-name");
                    }
                    return alter_event_clause(tokens, i);
                }
                "USER" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-user-name");
                    }
                    return alter_user_clause(tokens, i);
                }
                "INSTANCE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-instance-options");
                    }
                    return instance_clause(tokens, i);
                }
                "TABLESPACE" | "SERVER" | "LOGFILE" | "REFERENCE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-tablespace-name");
                    }
                    return Some(NO_SUGGEST);
                }
                "TRIGGER" | "ROLE" => {
                    if i + 1 >= tokens.len() {
                        return Some("mysql-trigger-name");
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
        return Some("mysql-routine-characteristics");
    }
    routine_body_clause(rest, false, None)
}

fn alter_event_clause(tokens: &[Tok], event_pos: usize) -> Option<&'static str> {
    let after = &tokens[event_pos + 1..];
    if after.is_empty() {
        return Some("mysql-event-name");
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
        return Some("mysql-user-name");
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
                return Some("mysql-user-name");
            }
        }
    }
    let Some(name_end) = skip_user_account(after, i) else {
        return Some("mysql-user-name");
    };
    let rest = &after[name_end..];
    if rest.is_empty() {
        return Some("mysql-alter-user-after-name");
    }
    let words = top_level_word_positions(rest);
    let last = words.last().map(|(_, w)| *w).unwrap_or("");
    let prev = if words.len() >= 2 {
        words[words.len() - 2].1
    } else {
        ""
    };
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
        "INNODB" if words.len() >= 2 && words[words.len() - 2].1 == "DISABLE" => {
            Some("mysql-instance-redolog")
        }
        "INNODB" | "BINLOG" => Some("mysql-instance-master"),
        "MASTER" => Some("mysql-instance-key"),
        "RELOAD" => Some("mysql-instance-reload"),
        "DISABLE" => Some("mysql-instance-disable"),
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
        return Some("mysql-alter-table-action");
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
    let last = *words.last().unwrap_or(&"");
    let prev = if words.len() >= 2 {
        words[words.len() - 2]
    } else {
        ""
    };
    match first {
        "ADD" => {
            if words.len() == 1 {
                return Some("mysql-alter-table-add");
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
            match last {
                "TO" => Some("mysql-convert-character"),
                "CHARACTER" => Some("mysql-charset-keyword"),
                "SET" if prev == "CHARACTER" => Some("mysql-charset-name"),
                "COLLATE" => Some("mysql-collation-name"),
                _ => Some("mysql-convert-to"),
            }
        }
        "CHARACTER" | "CHARSET" | "COLLATE" | "DEFAULT" | "ENGINE" | "AUTO_INCREMENT"
        | "COMMENT" | "ROW_FORMAT" | "KEY_BLOCK_SIZE" | "ENCRYPTION" | "PACK_KEYS"
        | "CHECKSUM" | "INSERT_METHOD" | "ALGORITHM" | "LOCK" | "FORCE" | "ORDER" | "ENABLE"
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
                    "mysql-alter-column-set"
                } else {
                    "mysql-alter-table-column-name"
                });
            }
            match last {
                "SET" => Some("mysql-alter-column-set"),
                "DROP" => Some("mysql-alter-column-drop"),
                "DEFAULT" => Some("mysql-expression"),
                "VISIBLE" | "INVISIBLE" => Some("mysql-alter-table-tail"),
                _ => Some("mysql-alter-column-set"),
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
                    "mysql-alter-column-set"
                } else {
                    "mysql-alter-table-column-name"
                });
            }
            match last {
                "SET" => Some("mysql-alter-column-set"),
                "DROP" => Some("mysql-alter-column-drop"),
                "DEFAULT" => Some("mysql-expression"),
                _ => {
                    let _ = prev;
                    Some("mysql-alter-table-tail")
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
            Some("mysql-alter-table-tail")
        }
        "DEFAULT" => Some("mysql-alter-table-tail"),
        _ => {
            // DROP [COLUMN] omitted
            if words.len() == 1 {
                if matches!(current.last(), Some(Tok::Word(_))) {
                    return Some("mysql-alter-table-column-name");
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
        "FIRST" | "AFTER" => "mysql-alter-table-column-name",
        "NOT" => "mysql-not-null",
        "PRIMARY" => "mysql-primary",
        "UNIQUE" => "mysql-key-index-kind",
        "KEY" if matches!(prev, "PRIMARY" | "FOREIGN") => "mysql-key-index-kind",
        "REFERENCES" => "mysql-fk-references-table",
        "COLLATE" => "mysql-collation-name",
        "CHARACTER" => "mysql-database-character",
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
        | "MAX_ROWS" | "MIN_ROWS" => {
            if matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-table-option-number")
            } else if words.len() == 1 {
                Some("mysql-alter-table-tail")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "CHARACTER" | "CHARSET" => {
            if words.len() == 1 || last == "CHARACTER" || last == "CHARSET" {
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
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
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
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-index-algorithm")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "LOCK" => {
            if words.len() == 1 || matches!(current.last(), Some(Tok::Eq)) {
                Some("mysql-index-lock")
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
                Some("mysql-alter-table-tail")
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
                Some("mysql-partition-name")
            } else if last == "PARTITION" {
                Some("mysql-partition-count")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "REORGANIZE" => {
            if words.len() == 1 {
                Some("mysql-partition-name")
            } else if last == "INTO" {
                Some("mysql-partition-reorganize-open")
            } else {
                Some("mysql-alter-table-tail")
            }
        }
        "EXCHANGE" => {
            if words.len() == 1 {
                Some("mysql-partition-name")
            } else if last == "WITH" {
                Some("mysql-partition-exchange-table")
            } else if last == "TABLE" {
                Some("drop-table-name")
            } else if last == "WITHOUT" {
                Some("mysql-partition-validation")
            } else if words.iter().any(|w| *w == "WITH") && !words.iter().any(|w| *w == "TABLE") {
                Some("mysql-partition-with")
            } else if let Some(table_idx) = words.iter().position(|w| *w == "TABLE") {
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
        "SECONDARY_LOAD" | "SECONDARY_UNLOAD" => Some("mysql-alter-table-tail"),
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
        "SUBPARTITION" => Some("mysql-partition-by"),
        "BY" if prev == "SUBPARTITION" || prev == "PARTITION" => Some("mysql-partition-kind"),
        "SUBPARTITIONS" => Some("mysql-partition-count"),
        _ => {
            if words.iter().any(|w| *w == "SUBPARTITION") && after.iter().any(|w| matches!(*w, "HASH" | "KEY" | "RANGE" | "LIST")) {
                Some("mysql-partition-tail")
            } else if after.iter().any(|w| matches!(*w, "COLUMNS" | "HASH" | "KEY" | "RANGE" | "LIST")) {
                Some("mysql-partition-tail")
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
    let Some(object_pos) = tokens.iter().position(|t| is_word(t, "TABLE") || is_word(t, "VIEW") || is_word(t, "INDEX") || is_word(t, "DATABASE") || is_word(t, "SCHEMA") || is_word(t, "PROCEDURE") || is_word(t, "FUNCTION") || is_word(t, "TRIGGER") || is_word(t, "EVENT") || is_word(t, "USER") || is_word(t, "ROLE") || is_word(t, "TABLESPACE") || is_word(t, "SERVER") || is_word(t, "TEMPORARY")) else {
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
        _ => Some(NO_SUGGEST),
    }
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
        return Some("mysql-drop-if");
    }
    if is_word(&after[0], "IF") {
        if after.len() == 1 {
            return Some("mysql-if-exists");
        }
        return Some("use");
    }
    Some(NO_SUGGEST)
}

fn drop_named(
    tokens: &[Tok],
    object_pos: usize,
    name_clause: &'static str,
    if_clause: &'static str,
) -> Option<&'static str> {
    let after = &tokens[object_pos + 1..];
    if after.is_empty() {
        if matches!(
            name_clause,
            "mysql-drop-trigger-name" | "mysql-drop-procedure-name" | "mysql-drop-function-name"
        ) {
            return Some(name_clause);
        }
        return Some(if_clause);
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
            "mysql-user-name"
        } else {
            "mysql-rename-table-name"
        });
    }
    if matches!(rest.last(), Some(Tok::Comma)) {
        return Some(if is_user {
            "mysql-user-name"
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
                "mysql-user-name"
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
        return Some("mysql-user-name");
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
