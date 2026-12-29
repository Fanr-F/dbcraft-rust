use crate::dialect::Dialect;
use crate::mask::mask_chars;

/// Splits a script into executable statements for a dialect.
///
/// * `;` separates statements, except inside strings, quoted identifiers and
///   comments.
/// * SQL Server `GO` lines separate batches and are not part of a statement.
///   `GO <count>` repeats the preceding batch `<count>` times, as in SSMS.
/// * MySQL/MariaDB `DELIMITER` lines change the separator and are dropped.
pub fn split_statements(sql: &str, dialect: Dialect) -> Vec<String> {
    let chars: Vec<char> = sql.chars().collect();
    split_chars(&chars, dialect, true)
        .into_iter()
        .map(|(start, end)| chars[start..end].iter().collect())
        .collect()
}

/// Splits a script into units that must be sent to the server as one batch.
///
/// SQLite and MySQL/MariaDB use the same `;` statement splitting as
/// [`split_statements`]. SQL Server only splits at `GO` batch separators:
/// semicolons stay inside the batch so batch-scoped state (local temp tables,
/// variables, `IF ... ELSE` blocks and `SET` options) is preserved.
pub fn split_batches(sql: &str, dialect: Dialect) -> Vec<String> {
    let chars: Vec<char> = sql.chars().collect();
    split_chars(&chars, dialect, !dialect.is_mssql())
        .into_iter()
        .map(|(start, end)| chars[start..end].iter().collect())
        .collect()
}

/// Like [`split_statements`], but returns character offsets into the original
/// text. The ranges are trimmed and exclude separators.
pub fn split_statement_spans(sql: &str, dialect: Dialect) -> Vec<(usize, usize)> {
    let chars: Vec<char> = sql.chars().collect();
    split_chars(&chars, dialect, true)
}

/// Returns the statement containing `cursor` (a character offset).
///
/// The end of a statement counts as inside it, so a caret sitting immediately
/// before `;` still executes that statement.
pub fn statement_at(sql: &str, dialect: Dialect, cursor: usize) -> Option<String> {
    let chars: Vec<char> = sql.chars().collect();
    let cursor = cursor.min(chars.len());
    split_chars(&chars, dialect, true)
        .into_iter()
        .find(|(start, end)| *start <= cursor && cursor <= *end)
        .map(|(start, end)| chars[start..end].iter().collect())
}

fn split_chars(chars: &[char], dialect: Dialect, split_semicolons: bool) -> Vec<(usize, usize)> {
    let masked = mask_chars(chars, dialect);
    let mut statements = Vec::new();
    let mut delimiter: Vec<char> = vec![';'];
    let mut batch_start = 0usize;
    let mut start = 0usize;
    let mut i = 0usize;

    while i < chars.len() {
        if i == 0 || masked[i - 1] == '\n' {
            let line_end = masked[i..]
                .iter()
                .position(|c| *c == '\n')
                .map(|offset| i + offset)
                .unwrap_or(masked.len());
            let line: String = masked[i..line_end].iter().collect();
            let trimmed = line.trim();

            if split_semicolons
                && dialect.supports_delimiter_command()
                && let Some(value) = delimiter_command(trimmed)
            {
                push_segment(chars, start, i, &mut statements);
                if !value.is_empty() {
                    delimiter = value.chars().collect();
                }
                i = skip_newline(chars, line_end);
                start = i;
                continue;
            }

            if dialect.supports_go_batches()
                && let Some(repeat) = go_batch_repeat(trimmed)
            {
                push_segment(chars, start, i, &mut statements);
                repeat_batch(&mut statements, batch_start, repeat);
                batch_start = statements.len();
                i = skip_newline(chars, line_end);
                start = i;
                continue;
            }
        }

        if split_semicolons && matches_at(&masked, i, &delimiter) {
            // T-SQL routine and trigger bodies contain semicolons. Keep a
            // definition in one piece until its GO batch ends.
            if dialect.is_mssql() && is_mssql_definition(&masked, start, i) {
                i += delimiter.len();
                continue;
            }
            // SQLite trigger bodies are `CREATE ... TRIGGER ... BEGIN ... END`
            // blocks whose inner statements end with semicolons.
            if dialect == Dialect::Sqlite && sqlite_trigger_depth(&masked[start..i]) > 0 {
                i += delimiter.len();
                continue;
            }
            push_segment(chars, start, i, &mut statements);
            i += delimiter.len();
            start = i;
            continue;
        }

        i += 1;
    }

    push_segment(chars, start, chars.len(), &mut statements);
    statements
}

/// True when the text from `start` begins a `CREATE` / `ALTER` definition for
/// a view, routine or trigger, whose body may contain semicolons.
fn is_mssql_definition(masked: &[char], start: usize, end: usize) -> bool {
    let text: String = masked[start..end].iter().collect();
    let mut words = text.split_whitespace().map(|word| {
        word.trim_matches(|character: char| !character.is_alphanumeric() && character != '_')
            .to_ascii_uppercase()
    });
    let first = words.next().unwrap_or_default();
    if first != "CREATE" && first != "ALTER" {
        return false;
    }
    let mut second = words.next().unwrap_or_default();
    if second == "OR" {
        words.next();
        second = words.next().unwrap_or_default();
    }
    matches!(
        second.as_str(),
        "TRIGGER" | "PROCEDURE" | "PROC" | "FUNCTION" | "VIEW"
    )
}

/// Returns the open `BEGIN ... END` nesting depth when `statement` starts a
/// SQLite `CREATE [TEMP|TEMPORARY] TRIGGER`. `CASE ... END` inside the trigger
/// body also opens a level, so a nested `END` cannot close the trigger early.
fn sqlite_trigger_depth(statement: &[char]) -> usize {
    let mut words = statement
        .split(|character: &char| !character.is_alphanumeric() && *character != '_')
        .filter(|word| !word.is_empty())
        .map(|word| word.iter().collect::<String>().to_ascii_uppercase());
    let Some(first) = words.next() else {
        return 0;
    };
    if first != "CREATE" {
        return 0;
    }
    let mut next = words.next().unwrap_or_default();
    if next == "TEMP" || next == "TEMPORARY" {
        next = words.next().unwrap_or_default();
    }
    if next != "TRIGGER" {
        return 0;
    }
    let mut started = false;
    let mut depth = 0usize;
    for word in words {
        if !started {
            if word == "BEGIN" {
                started = true;
                depth = 1;
            }
            continue;
        }
        match word.as_str() {
            "BEGIN" | "CASE" => depth += 1,
            "END" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    started = false;
                }
            }
            _ => {}
        }
    }
    depth
}

fn skip_newline(chars: &[char], line_end: usize) -> usize {
    if line_end < chars.len() && chars[line_end] == '\n' {
        line_end + 1
    } else {
        line_end
    }
}

fn push_segment(chars: &[char], start: usize, end: usize, out: &mut Vec<(usize, usize)>) {
    if start >= end {
        return;
    }
    let mut start = start;
    let mut end = end;
    while start < end && chars[start].is_whitespace() {
        start += 1;
    }
    while end > start && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    if start < end {
        out.push((start, end));
    }
}

fn matches_at(haystack: &[char], at: usize, needle: &[char]) -> bool {
    if needle.is_empty() || at + needle.len() > haystack.len() {
        return false;
    }
    &haystack[at..at + needle.len()] == needle
}

fn delimiter_command(line: &str) -> Option<&str> {
    const WORD: &str = "delimiter";
    let prefix = line.get(..WORD.len())?;
    if !prefix.eq_ignore_ascii_case(WORD) {
        return None;
    }
    let rest = line.get(WORD.len()..)?;
    if !rest.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    Some(rest.trim())
}

/// Parses a `GO [count]` batch separator line and returns the repetition
/// count. Returns `None` when the line is not a batch separator.
fn go_batch_repeat(line: &str) -> Option<usize> {
    let mut parts = line.split_whitespace();
    let first = parts.next()?;
    if !first.eq_ignore_ascii_case("GO") {
        return None;
    }
    let Some(count) = parts.next() else {
        return Some(1);
    };
    if parts.next().is_some()
        || count.is_empty()
        || !count.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    count.parse::<usize>().ok()
}

/// Repeats the statements of the current batch `repeat` times, mirroring
/// `GO <count>`. The batch's statements are already present once.
fn repeat_batch(statements: &mut Vec<(usize, usize)>, batch_start: usize, repeat: usize) {
    if repeat == 1 {
        return;
    }
    if repeat == 0 {
        statements.truncate(batch_start);
        return;
    }
    let batch: Vec<(usize, usize)> = statements[batch_start..].to_vec();
    if batch.is_empty() {
        return;
    }
    for _ in 1..repeat {
        statements.extend_from_slice(&batch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_semicolons_outside_literals() {
        let sql = "SELECT ';' AS s; -- comment;\nSELECT 2; /* ; */ SELECT 3";
        let parts = split_statements(sql, Dialect::Sqlite);
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert!(parts[0].contains("';'"));
        assert!(parts[2].contains("SELECT 3"));
    }

    #[test]
    fn splits_mssql_go_batches() {
        let sql = "SELECT 1\nGO\nSELECT 2;\nGO 3\nSELECT 3";
        let parts = split_statements(sql, Dialect::MsSql);
        assert_eq!(parts.len(), 5, "{parts:?}");
        assert_eq!(parts[0].trim(), "SELECT 1");
        assert_eq!(parts[1].trim(), "SELECT 2");
        assert_eq!(parts[2].trim(), "SELECT 2");
        assert_eq!(parts[3].trim(), "SELECT 2");
        assert_eq!(parts[4].trim(), "SELECT 3");
    }

    #[test]
    fn repeats_mssql_go_batch_count() {
        let sql = "SELECT * FROM [dbo].ccc\ngo 10";
        let parts = split_statements(sql, Dialect::MsSql);
        assert_eq!(parts.len(), 10, "{parts:?}");
        assert!(parts.iter().all(|part| part == "SELECT * FROM [dbo].ccc"));

        // `GO 0` never executes the batch; invalid counts are not separators.
        let sql = "SELECT 1; SELECT 2;\nGO 3\nSELECT 3";
        assert_eq!(
            split_statements(sql, Dialect::MsSql),
            vec![
                "SELECT 1", "SELECT 2", "SELECT 1", "SELECT 2", "SELECT 1", "SELECT 2", "SELECT 3"
            ]
        );

        assert!(split_statements("SELECT 1\nGO 0", Dialect::MsSql).is_empty());
        assert_eq!(
            split_statements("SELECT 1\nGO 2 3", Dialect::MsSql),
            vec!["SELECT 1\nGO 2 3"]
        );
        // The repeat syntax only applies to dialects with GO batches.
        assert_eq!(
            split_statements("SELECT 1\nGO 3", Dialect::Sqlite),
            vec!["SELECT 1\nGO 3"]
        );
    }

    #[test]
    fn keeps_mssql_definition_bodies_together() {
        let sql = "CREATE TRIGGER dbo.trg ON dbo.t AFTER INSERT AS \
                   BEGIN SET NOCOUNT ON; SELECT 1; END\nGO\nSELECT 1;";
        let parts = split_statements(sql, Dialect::MsSql);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(parts[0].contains("SELECT 1; END"));
        assert_eq!(parts[1], "SELECT 1");

        let sql = "CREATE OR ALTER PROCEDURE dbo.p AS BEGIN SELECT 1; END\nGO";
        let parts = split_statements(sql, Dialect::MsSql);
        assert_eq!(parts.len(), 1, "{parts:?}");
        assert!(parts[0].contains("SELECT 1; END"));
    }

    #[test]
    fn mysql_delimiter_changes_separator() {
        let sql =
            "DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT ';'; END$$\nDELIMITER ;\nSELECT 1;";
        let parts = split_statements(sql, Dialect::MySql);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(parts[0].contains("CREATE PROCEDURE"));
        assert!(parts[0].ends_with("END"));
        assert_eq!(parts[1], "SELECT 1");
    }

    #[test]
    fn sqlite_trigger_bodies_keep_internal_semicolons() {
        let sql = "CREATE TABLE t (id INTEGER, note TEXT);\n\
                   CREATE TRIGGER trg AFTER UPDATE ON t BEGIN \
                     UPDATE t SET note = CASE WHEN new.id > 0 THEN 'pos;' ELSE 'neg' END WHERE id = new.id; \
                   END;\n\
                   SELECT 1;";
        let parts = split_statements(sql, Dialect::Sqlite);
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert!(parts[0].starts_with("CREATE TABLE t"));
        assert!(parts[1].starts_with("CREATE TRIGGER trg"), "{parts:?}");
        assert!(parts[1].contains("'pos;'"), "{parts:?}");
        assert!(parts[1].trim_end().ends_with("END"), "{parts:?}");
        assert_eq!(parts[2], "SELECT 1");
    }

    #[test]
    fn ignores_empty_statements() {
        let parts = split_statements(";; ;\n\t;", Dialect::Sqlite);
        assert!(parts.is_empty());
    }

    #[test]
    fn mssql_batches_keep_semicolon_statements_and_temp_tables_together() {
        let sql = "CREATE TABLE #day (\n    id INT,\n    c INT\n);\n\
                   -- fill the temp table\n\
                   IF DATEPART(dd, GETDATE()) NOT IN (1, 2, 3)\n\
                       INSERT INTO #day (id, c) VALUES (1, 2);\n\
                   ELSE\n\
                       INSERT INTO #day (id, c) VALUES (3, 4);\n\
                   SELECT * FROM #day;\n\
                   GO\n\
                   SELECT 2;";
        let parts = split_batches(sql, Dialect::MsSql);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(parts[0].starts_with("CREATE TABLE #day"));
        assert!(parts[0].contains("IF DATEPART(dd, GETDATE()) NOT IN (1, 2, 3)"));
        assert!(parts[0].contains("ELSE"));
        assert!(parts[0].ends_with("SELECT * FROM #day;"));
        assert_eq!(parts[1], "SELECT 2;");
        // GO repetition still works for batches.
        assert_eq!(
            split_batches("SELECT 1;\nGO 2\nSELECT 2;", Dialect::MsSql),
            vec!["SELECT 1;", "SELECT 1;", "SELECT 2;"]
        );
        // Other dialects keep semicolon statement splitting.
        let sql = "SELECT 1; SELECT 2;";
        assert_eq!(
            split_batches(sql, Dialect::Sqlite),
            split_statements(sql, Dialect::Sqlite)
        );
        assert_eq!(
            split_batches(sql, Dialect::MySql),
            split_statements(sql, Dialect::MySql)
        );
        // Strings and comments containing GO or semicolons are not separators.
        let sql = "SELECT 'GO';\n-- GO\n/* GO */ SELECT 2;\nGO\nSELECT 3;";
        let parts = split_batches(sql, Dialect::MsSql);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(parts[0].contains("'GO'"));
        assert!(parts[0].contains("SELECT 2;"));
        assert_eq!(parts[1], "SELECT 3;");
    }



    #[test]
    fn locates_the_statement_under_the_cursor() {
        let sql = "SELECT 1;\n  SELECT ';' AS s;";
        let spans = split_statement_spans(sql, Dialect::Sqlite);
        assert_eq!(spans.len(), 2);
        assert_eq!(
            statement_at(sql, Dialect::Sqlite, 3).as_deref(),
            Some("SELECT 1")
        );
        assert_eq!(
            statement_at(sql, Dialect::Sqlite, sql.chars().count() - 2).as_deref(),
            Some("SELECT ';' AS s")
        );
        assert_eq!(statement_at(sql, Dialect::Sqlite, 9), None);
    }
}
