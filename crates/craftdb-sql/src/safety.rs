use crate::dialect::Dialect;
use crate::mask::mask_sql;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SafetyKind {
    Drop,
    Truncate,
    UpdateWithoutWhere,
    DeleteWithoutWhere,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafetyIssue {
    pub kind: SafetyKind,
    pub message: String,
}

/// Finds statements that need an explicit confirmation before running,
/// especially on production connections.
///
/// This is intentionally conservative: it works on the statement text after
/// literals and comments are masked, so a `WHERE` inside a string does not
/// count and a semicolon inside a comment does not split a statement.
pub fn check_statement(sql: &str, dialect: Dialect) -> Vec<SafetyIssue> {
    let masked = mask_sql(sql, dialect);
    let upper = masked.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return Vec::new();
    }

    let mut issues = Vec::new();

    if starts_with_keyword(&upper, "DROP") || starts_with_keyword(&upper, "TRUNCATE") {
        let kind = if starts_with_keyword(&upper, "DROP") {
            SafetyKind::Drop
        } else {
            SafetyKind::Truncate
        };
        issues.push(SafetyIssue {
            kind,
            message: "该语句会删除数据库对象：建议先预览并在生产连接上确认。".into(),
        });
    } else if starts_with_keyword(&upper, "ALTER") && upper.contains(" DROP ") {
        issues.push(SafetyIssue {
            kind: SafetyKind::Drop,
            message: "ALTER TABLE 中包含 DROP 操作：执行前请确认。".into(),
        });
    } else if starts_with_keyword(&upper, "UPDATE") && !has_where(&upper) {
        issues.push(SafetyIssue {
            kind: SafetyKind::UpdateWithoutWhere,
            message: "UPDATE 没有 WHERE 条件，会更新整张表。".into(),
        });
    } else if starts_with_keyword(&upper, "DELETE") && !has_where(&upper) {
        issues.push(SafetyIssue {
            kind: SafetyKind::DeleteWithoutWhere,
            message: "DELETE 没有 WHERE 条件，会清空整张表。".into(),
        });
    }

    issues
}

fn starts_with_keyword(upper: &str, keyword: &str) -> bool {
    upper
        .strip_prefix(keyword)
        .is_some_and(|rest| rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace))
}

fn has_where(upper: &str) -> bool {
    upper
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|word| word == "WHERE")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_drop_and_truncate() {
        assert_eq!(
            check_statement("DROP TABLE users", Dialect::Sqlite)[0].kind,
            SafetyKind::Drop
        );
        assert_eq!(
            check_statement("truncate table users", Dialect::Sqlite)[0].kind,
            SafetyKind::Truncate
        );
    }

    #[test]
    fn flags_unconditional_updates_and_deletes() {
        assert_eq!(
            check_statement("UPDATE users SET name = 'x'", Dialect::Sqlite)[0].kind,
            SafetyKind::UpdateWithoutWhere
        );
        assert_eq!(
            check_statement("DELETE FROM users", Dialect::Sqlite)[0].kind,
            SafetyKind::DeleteWithoutWhere
        );
    }

    #[test]
    fn does_not_flag_where_inside_literal_or_comment() {
        let issues = check_statement("UPDATE users SET note = 'WHERE x'", Dialect::Sqlite);
        assert_eq!(issues[0].kind, SafetyKind::UpdateWithoutWhere);

        let issues = check_statement("UPDATE users SET n = 1 -- WHERE\n", Dialect::Sqlite);
        assert_eq!(issues[0].kind, SafetyKind::UpdateWithoutWhere);
    }

    #[test]
    fn allows_conditional_statements() {
        assert!(check_statement("UPDATE users SET n = 1 WHERE id = 2", Dialect::Sqlite).is_empty());
        assert!(check_statement("DELETE FROM users WHERE id = 2", Dialect::Sqlite).is_empty());
    }
}
