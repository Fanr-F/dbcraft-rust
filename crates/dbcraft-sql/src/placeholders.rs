use crate::dialect::Dialect;
use crate::mask::mask_chars;

/// Rewrites positional `?` placeholders outside literals and comments.
pub fn rewrite_placeholders(
    sql: &str,
    dialect: Dialect,
    mut replacement: impl FnMut(usize) -> String,
) -> String {
    let chars: Vec<char> = sql.chars().collect();
    let masked = mask_chars(&chars, dialect);
    let mut out = String::with_capacity(sql.len());
    let mut index = 0;
    for (position, character) in chars.iter().enumerate() {
        if *character == '?' && masked[position] == '?' {
            index += 1;
            out.push_str(&replacement(index));
        } else {
            out.push(*character);
        }
    }
    out
}

/// Converts `?` placeholders to SQL Server's `@P1`, `@P2`, ... form.
pub fn mssql_placeholders(sql: &str) -> String {
    rewrite_placeholders(sql, Dialect::MsSql, |index| format!("@P{index}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_only_real_placeholders() {
        let sql = "SELECT '?' AS literal, [?] AS ident FROM t WHERE a = ? AND b = ?";
        assert_eq!(
            mssql_placeholders(sql),
            "SELECT '?' AS literal, [?] AS ident FROM t WHERE a = @P1 AND b = @P2"
        );
    }
}
