use crate::dialect::Dialect;

/// Replaces literals and comments with spaces, preserving newlines and the
/// number of characters.
///
/// The result is only used for scanning (`WHERE`, `GO`, `;`); it must never be
/// sent to a database or shown to a user.
pub fn mask_sql(sql: &str, dialect: Dialect) -> String {
    let chars: Vec<char> = sql.chars().collect();
    mask_chars(&chars, dialect).into_iter().collect()
}

pub(crate) fn mask_chars(chars: &[char], dialect: Dialect) -> Vec<char> {
    let mut out = chars.to_vec();
    let mut i = 0;
    let len = chars.len();

    while i < len {
        let current = chars[i];
        let next = chars.get(i + 1).copied();

        if current == '-' && next == Some('-') {
            mask_until_newline(chars, &mut out, &mut i);
        } else if current == '/' && next == Some('*') {
            mask_block_comment(chars, &mut out, &mut i);
        } else if current == '#' && dialect.is_mysql_family() {
            mask_until_newline(chars, &mut out, &mut i);
        } else if current == '\'' {
            mask_quoted(chars, &mut out, &mut i, '\'', true, false);
        } else if current == '"' {
            mask_quoted(chars, &mut out, &mut i, '"', false, true);
        } else if current == '`' {
            mask_quoted(chars, &mut out, &mut i, '`', false, false);
        } else if current == '[' && dialect.is_mssql() {
            mask_bracketed_identifier(chars, &mut out, &mut i);
        } else {
            i += 1;
        }
    }

    out
}

fn mask_until_newline(chars: &[char], out: &mut [char], i: &mut usize) {
    while *i < chars.len() && chars[*i] != '\n' {
        out[*i] = ' ';
        *i += 1;
    }
}

fn mask_block_comment(chars: &[char], out: &mut [char], i: &mut usize) {
    let mut depth = 0usize;
    while *i < chars.len() {
        if chars[*i] == '/' && chars.get(*i + 1) == Some(&'*') {
            depth += 1;
            out[*i] = ' ';
            if *i + 1 < chars.len() {
                out[*i + 1] = ' ';
            }
            *i += 2;
        } else if chars[*i] == '*' && chars.get(*i + 1) == Some(&'/') {
            out[*i] = ' ';
            if *i + 1 < chars.len() {
                out[*i + 1] = ' ';
            }
            *i += 2;
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return;
            }
        } else {
            if chars[*i] != '\n' {
                out[*i] = ' ';
            }
            *i += 1;
        }
    }
}

fn mask_quoted(
    chars: &[char],
    out: &mut [char],
    i: &mut usize,
    quote: char,
    backslash_escapes: bool,
    doubled_quotes: bool,
) {
    out[*i] = ' ';
    *i += 1;
    while *i < chars.len() {
        let c = chars[*i];
        if c == '\n' {
            // Keep newlines so line-based scanners stay aligned.
            *i += 1;
            continue;
        }
        if backslash_escapes && c == '\\' {
            out[*i] = ' ';
            if *i + 1 < chars.len() {
                if chars[*i + 1] != '\n' {
                    out[*i + 1] = ' ';
                }
                *i += 2;
            } else {
                *i += 1;
            }
            continue;
        }
        if c == quote {
            if doubled_quotes && chars.get(*i + 1) == Some(&quote) {
                out[*i] = ' ';
                out[*i + 1] = ' ';
                *i += 2;
                continue;
            }
            out[*i] = ' ';
            *i += 1;
            return;
        }
        out[*i] = ' ';
        *i += 1;
    }
}

fn mask_bracketed_identifier(chars: &[char], out: &mut [char], i: &mut usize) {
    out[*i] = ' ';
    *i += 1;
    while *i < chars.len() {
        let c = chars[*i];
        if c == ']' {
            if chars.get(*i + 1) == Some(&']') {
                out[*i] = ' ';
                out[*i + 1] = ' ';
                *i += 2;
                continue;
            }
            out[*i] = ' ';
            *i += 1;
            return;
        }
        if c != '\n' {
            out[*i] = ' ';
        }
        *i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_strings_and_comments() {
        let sql = "SELECT 'a;b' -- ; comment\nFROM t /* ; */ WHERE x = 1";
        let masked = mask_sql(sql, Dialect::Sqlite);
        assert!(!masked.contains("a;b"));
        assert!(!masked.contains("comment"));
        assert!(!masked.contains("; */"));
        assert!(masked.contains("WHERE x = 1"));
        assert_eq!(masked.chars().count(), sql.chars().count());
    }

    #[test]
    fn masks_mssql_brackets() {
        let masked = mask_sql("SELECT [odd]name] FROM t", Dialect::MsSql);
        assert!(masked.contains(" FROM t"));
        assert!(!masked.contains("odd"));
    }

    #[test]
    fn does_not_treat_hash_as_comment_outside_mysql() {
        let masked = mask_sql("SELECT * FROM #temp", Dialect::MsSql);
        assert!(masked.contains("#temp"));
    }
}
