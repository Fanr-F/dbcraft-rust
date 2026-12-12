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
    let masked = mask_chars(&chars, dialect);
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

            if dialect.supports_delimiter_command() {
                if let Some(value) = delimiter_command(trimmed) {
                    push_segment(&chars, start, i, &mut statements);
                    if !value.is_empty() {
                        delimiter = value.chars().collect();
                    }
                    i = skip_newline(&chars, line_end);
                    start = i;
                    continue;
                }
            }

            if dialect.supports_go_batches() && is_go_line(trimmed) {
                push_segment(&chars, start, i, &mut statements);
                i = skip_newline(&chars, line_end);
                start = i;
                continue;
            }
        }

        if matches_at(&masked, i, &delimiter) {
            push_segment(&chars, start, i, &mut statements);
            i += delimiter.len();
            start = i;
            continue;
        }

        i += 1;
    }

    push_segment(&chars, start, chars.len(), &mut statements);
    statements
}

fn skip_newline(chars: &[char], line_end: usize) -> usize {
    if line_end < chars.len() && chars[line_end] == '\n' {
        line_end + 1
    } else {
        line_end
    }
}

fn push_segment(chars: &[char], start: usize, end: usize, out: &mut Vec<String>) {
    if start >= end {
        return;
    }
    let text: String = chars[start..end].iter().collect();
    let text = text.trim();
    if !text.is_empty() {
        out.push(text.to_string());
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
}
