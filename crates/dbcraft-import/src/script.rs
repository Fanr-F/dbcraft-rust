use dbcraft_core::Session;
use dbcraft_sql::split_statements;

use crate::{
    DatabaseKind, ImportOutcome, ImportReporter, qualified_table, quote_identifier,
};
use dbcraft_sql::Dialect;

/// Best-effort detection of the SQL dialect a dump was produced with.
pub fn detect_sql_dialect(script: &str) -> Option<DatabaseKind> {
    if script.contains("-- DBCraft MySQL database export") {
        return Some(DatabaseKind::Mysql);
    }
    if script.contains("-- DBCraft MSSQL database export") {
        return Some(DatabaseKind::Mssql);
    }
    if script.contains("-- DBCraft database export") {
        return Some(DatabaseKind::Sqlite);
    }

    let upper = script.to_ascii_uppercase();
    let mut sqlite = 0i32;
    let mut mysql = 0i32;
    let mut mssql = 0i32;

    if upper.contains("PRAGMA FOREIGN_KEYS") {
        sqlite += 3;
    }
    if upper.contains("AUTOINCREMENT") {
        sqlite += 2;
    }
    if upper.contains("SQLITE_SCHEMA") {
        sqlite += 2;
    }

    if upper.contains("SET FOREIGN_KEY_CHECKS") {
        mysql += 3;
    }
    if upper.contains("DELIMITER ") {
        mysql += 3;
    }
    if script.contains('`') {
        mysql += 1;
    }
    if upper.contains("ENGINE=INNODB") || upper.contains("ENGINE = INNODB") {
        mysql += 1;
    }

    if upper.contains("SET NOCOUNT ON") {
        mssql += 3;
    }
    if upper.contains("SET IDENTITY_INSERT") {
        mssql += 2;
    }
    if script
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("GO"))
    {
        mssql += 3;
    }
    if script.contains("[dbo]") || upper.contains("NVARCHAR(") {
        mssql += 2;
    }

    let max = sqlite.max(mysql).max(mssql);
    if max == 0 {
        return None;
    }
    let mut winners = Vec::new();
    if sqlite == max {
        winners.push(DatabaseKind::Sqlite);
    }
    if mysql == max {
        winners.push(DatabaseKind::Mysql);
    }
    if mssql == max {
        winners.push(DatabaseKind::Mssql);
    }
    if winners.len() == 1 {
        Some(winners[0])
    } else {
        None
    }
}

/// Executes a SQL dump exported by DBCraft (or a compatible script) against
/// `session`. The session must already point at the target database unless
/// `target_database` is supplied.
pub fn import_sql_script(
    session: &dyn Session,
    target_kind: DatabaseKind,
    target_database: Option<&str>,
    script: &str,
    reporter: &ImportReporter,
) -> Result<ImportOutcome, String> {
    reporter.check()?;
    let detected = detect_sql_dialect(script);
    if let Some(detected) = detected
        && detected != target_kind
    {
        return Err(format!(
            "SQL 脚本方言为 {}，目标连接为 {}，方言不一致；跨数据库迁移请使用「从数据库导入」。",
            detected.label(),
            target_kind.label()
        ));
    }
    let script_kind = detected.unwrap_or(target_kind);
    let statements = prepare_statements(script_kind, script);
    if statements.is_empty() {
        return Err("SQL 脚本为空或没有可执行语句".into());
    }

    if let Some(database) = target_database.filter(|value| !value.trim().is_empty()) {
        match target_kind {
            DatabaseKind::Sqlite => {}
            DatabaseKind::Mysql => {
                session
                    .execute(
                        &format!("USE {}", quote_identifier(DatabaseKind::Mysql, database)),
                        1,
                    )
                    .map_err(|error| format!("切换目标数据库 {database} 失败：{error}"))?;
            }
            DatabaseKind::Mssql => {
                session
                    .execute(
                        &format!("USE {}", quote_identifier(DatabaseKind::Mssql, database)),
                        1,
                    )
                    .map_err(|error| format!("切换目标数据库 {database} 失败：{error}"))?;
            }
        }
    }

    reporter.add_total(statements.len());
    let restore_foreign_keys = script_kind == DatabaseKind::Sqlite
        && normalized(&script.to_ascii_lowercase()).contains("pragmaforeign_keys=off");
    let mut outcome = ImportOutcome::default();
    let mut in_transaction = false;

    for (index, statement) in statements.iter().enumerate() {
        if let Err(error) = reporter.check() {
            rollback_if_needed(session, script_kind, in_transaction);
            restore_pragma(session, restore_foreign_keys);
            return Err(error);
        }
        reporter.object(format!("语句 {}/{}", index + 1, statements.len()));
        let first = first_keyword(statement);
        if first == "BEGIN" || first == "START" {
            in_transaction = true;
        }
        match session.execute(statement, usize::MAX) {
            Ok(result) => {
                outcome.statements += 1;
                if is_dml_keyword(&first)
                    && let Some(affected) = result.affected_rows
                {
                    outcome.rows += affected;
                    reporter.add_rows(affected);
                }
            }
            Err(error) => {
                rollback_if_needed(session, script_kind, in_transaction);
                restore_pragma(session, restore_foreign_keys);
                return Err(format!(
                    "第 {} 条语句执行失败：{error}（{}）",
                    index + 1,
                    preview(statement)
                ));
            }
        }
    }

    restore_pragma(session, restore_foreign_keys);
    Ok(outcome)
}

fn restore_pragma(session: &dyn Session, restore_foreign_keys: bool) {
    if restore_foreign_keys {
        let _ = session.execute("PRAGMA foreign_keys=ON", 1);
    }
}

fn rollback_if_needed(session: &dyn Session, kind: DatabaseKind, in_transaction: bool) {
    if !in_transaction {
        return;
    }
    let sql = match kind {
        DatabaseKind::Sqlite | DatabaseKind::Mysql => "ROLLBACK",
        DatabaseKind::Mssql => "ROLLBACK TRANSACTION",
    };
    let _ = session.execute(sql, 1);
}

fn normalized(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

fn is_dml_keyword(keyword: &str) -> bool {
    matches!(keyword, "INSERT" | "REPLACE" | "UPDATE" | "DELETE")
}

fn preview(statement: &str) -> String {
    let single_line = statement
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if single_line.chars().count() <= 80 {
        single_line
    } else {
        let mut short: String = single_line.chars().take(80).collect();
        short.push('…');
        short
    }
}

fn first_keyword(statement: &str) -> String {
    first_words(statement, 1)
        .into_iter()
        .next()
        .unwrap_or_default()
}

fn first_words(statement: &str, count: usize) -> Vec<String> {
    statement
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|character: char| {
                !character.is_alphanumeric() && character != '_'
            })
            .to_ascii_uppercase()
        })
        .filter(|word| !word.is_empty())
        .take(count)
        .collect()
}

fn prepare_statements(kind: DatabaseKind, script: &str) -> Vec<String> {
    let dialect = match kind {
        DatabaseKind::Sqlite => Dialect::Sqlite,
        DatabaseKind::Mysql => Dialect::MySql,
        DatabaseKind::Mssql => Dialect::MsSql,
    };
    let mut statements = Vec::new();
    for raw in split_statements(script, dialect) {
        let cleaned = strip_leading_comments(&raw, kind);
        let cleaned = cleaned.trim();
        if cleaned.is_empty() {
            continue;
        }
        let words = first_words(cleaned, 2);
        let first = words.first().map(String::as_str).unwrap_or("");
        let second = words.get(1).map(String::as_str).unwrap_or("");
        match kind {
            DatabaseKind::Sqlite => statements.push(cleaned.to_string()),
            DatabaseKind::Mysql => {
                if first == "USE"
                    || (matches!(first, "CREATE" | "DROP")
                        && matches!(second, "DATABASE" | "SCHEMA"))
                {
                    continue;
                }
                let sql = rewrite_mysql_qualified_insert(cleaned)
                    .unwrap_or_else(|| cleaned.to_string());
                statements.push(sql);
            }
            DatabaseKind::Mssql => {
                if first == "USE" {
                    continue;
                }
                statements.push(cleaned.to_string());
            }
        }
    }
    statements
}

fn strip_leading_comments(sql: &str, kind: DatabaseKind) -> &str {
    let mut text = sql.trim_start();
    loop {
        if let Some(rest) = text.strip_prefix("--") {
            text = rest.split_once('\n').map_or("", |(_, tail)| tail).trim_start();
            continue;
        }
        if kind == DatabaseKind::Mysql
            && let Some(rest) = text.strip_prefix('#')
        {
            text = rest.split_once('\n').map_or("", |(_, tail)| tail).trim_start();
            continue;
        }
        if let Some(rest) = text.strip_prefix("/*") {
            if let Some((_, tail)) = rest.split_once("*/") {
                text = tail.trim_start();
                continue;
            }
            return "";
        }
        break;
    }
    text.trim()
}

fn read_mysql_backtick_identifier(sql: &str, start: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    if bytes.get(start) != Some(&b'`') {
        return None;
    }
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            if bytes.get(index + 1) == Some(&b'`') {
                index += 2;
                continue;
            }
            return Some(index + 1);
        }
        index += 1;
    }
    None
}

/// Turns ``INSERT INTO `db`.`table` ...`` into ``INSERT INTO `table` ...``
/// so a dump can be restored into a differently named target database.
fn rewrite_mysql_qualified_insert(sql: &str) -> Option<String> {
    let bytes = sql.as_bytes();
    let mut index = 0usize;
    let mut words = 0usize;
    let mut into_end = None;
    while index < bytes.len() && words < 5 {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
        {
            index += 1;
        }
        if start == index {
            break;
        }
        let word = &sql[start..index];
        words += 1;
        if words == 1 && !word.eq_ignore_ascii_case("INSERT") && !word.eq_ignore_ascii_case("REPLACE") {
            return None;
        }
        if word.eq_ignore_ascii_case("INTO") {
            into_end = Some(index);
            break;
        }
    }
    let mut index = into_end?;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let first_start = index;
    let first_end = read_mysql_backtick_identifier(sql, first_start)?;
    if bytes.get(first_end) != Some(&b'.') {
        return None;
    }
    let second_start = first_end + 1;
    let _second_end = read_mysql_backtick_identifier(sql, second_start)?;
    let mut rewritten = String::with_capacity(sql.len());
    rewritten.push_str(&sql[..first_start]);
    rewritten.push_str(&sql[second_start..]);
    Some(rewritten)
}

/// Used by tests / UI previews to qualify a target table name consistently.
pub fn target_table_sql(
    kind: DatabaseKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
) -> String {
    qualified_table(kind, database, schema, table)
}
