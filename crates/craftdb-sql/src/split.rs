use crate::dialect::Dialect;
use crate::mask::mask_chars;

/// Splits a script into executable statements for a dialect.
///
/// * `;` separates statements, except inside strings, quoted identifiers and
///   comments.
/// * SQL Server `GO` lines separate batches and are not part of a statement.
/// * MySQL/MariaDB `DELIMITER` lines change the separator and are dropped.
pub fn split_statements(sql: &str, dialect: Dialect) -> Vec<String> {
    let chars: Vec<char> = sql.chars().collect();
    split_chars(&chars, dialect)
        .into_iter()
        .map(|(start, end)| chars[start..end].iter().collect())
        .collect()
}

/// Like [`split_statements`], but returns character offsets into the original
/// text. The ranges are trimmed and exclude separators.
pub fn split_statement_spans(sql: &str, dialect: Dialect) -> Vec<(usize, usize)> {
    let chars: Vec<char> = sql.chars().collect();
    split_chars(&chars, dialect)
}

/// Returns the statement containing `cursor` (a character offset).
///
/// The end of a statement counts as inside it, so a caret sitting immediately
/// before `;` still executes that statement.
pub fn statement_at(sql: &str, dialect: Dialect, cursor: usize) -> Option<String> {
    let chars: Vec<char> = sql.chars().collect();
    let cursor = cursor.min(chars.len());
    split_chars(&chars, dialect)
        .into_iter()
        .find(|(start, end)| *start <= cursor && cursor <= *end)
        .map(|(start, end)| chars[start..end].iter().collect())
}

fn split_chars(chars: &[char], dialect: Dialect) -> Vec<(usize, usize)> {
    let masked = mask_chars(chars, dialect);
    let mut statements = Vec::new();
    let mut delimiter: Vec<char> = vec![';'];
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

            if dialect.supports_delimiter_command()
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

            if dialect.supports_go_batches() && is_go_line(trimmed) {
                push_segment(chars, start, i, &mut statements);
                i = skip_newline(chars, line_end);
                start = i;
                continue;
            }
        }

        if matches_at(&masked, i, &delimiter) {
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

fn is_go_line(line: &str) -> bool {
    let mut parts = line.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    first.eq_ignore_ascii_case("GO") && parts.all(|part| part.chars().all(|c| c.is_ascii_digit()))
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
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert_eq!(parts[0].trim(), "SELECT 1");
        assert_eq!(parts[1].trim(), "SELECT 2");
        assert_eq!(parts[2].trim(), "SELECT 3");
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
    fn ignores_empty_statements() {
        let parts = split_statements(";; ;\n\t;", Dialect::Sqlite);
        assert!(parts.is_empty());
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
