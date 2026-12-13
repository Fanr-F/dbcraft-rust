use craftdb_core::{DbValue, MysqlConfig, MysqlSession, ParamStatement, Session};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = std::env::var("CRAFTDB_MYSQL_HOST")?;
    let port: u16 = std::env::var("CRAFTDB_MYSQL_PORT")
        .unwrap_or_else(|_| "3306".to_string())
        .parse()?;
    let user = std::env::var("CRAFTDB_MYSQL_USER")?;
    let password = std::env::var("CRAFTDB_MYSQL_PASSWORD")?;
    let tls = std::env::var("CRAFTDB_MYSQL_TLS")
        .map(|value| matches!(value.as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);

    let session = MysqlSession::connect(MysqlConfig {
        host,
        port,
        user,
        password,
        database: None,
        tls,
    })?;

    let version = session.execute("SELECT VERSION(), CURRENT_USER()", 10)?;
    for row in &version.rows {
        println!(
            "version={} user={}",
            row.first().map(DbValue::display).unwrap_or_default(),
            row.get(1).map(DbValue::display).unwrap_or_default()
        );
    }

    session.execute(
        "CREATE DATABASE IF NOT EXISTS craftdb_test \
         CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
        1,
    )?;
    session.execute("USE craftdb_test", 1)?;
    session.execute(
        "CREATE TABLE IF NOT EXISTS craftdb_probe (
            id BIGINT PRIMARY KEY AUTO_INCREMENT,
            name VARCHAR(100) NOT NULL,
            amount DECIMAL(12, 3),
            payload BLOB,
            created_at DATETIME(3) DEFAULT CURRENT_TIMESTAMP(3)
        ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
        1,
    )?;
    session.execute("DELETE FROM craftdb_probe", 1)?;

    let started = Instant::now();
    session.execute_params(
        "INSERT INTO craftdb_probe (name, amount, payload) VALUES (?, ?, ?)",
        &[
            DbValue::Text("测试".into()),
            DbValue::Text("123.450".into()),
            DbValue::Blob(vec![0, 1, 2, 255]),
        ],
    )?;
    let selected = session.query_params(
        "SELECT id, name, amount, payload, created_at FROM craftdb_probe WHERE name = ?",
        &[DbValue::Text("测试".into())],
        10,
    )?;
    println!(
        "columns={:?} row={:?} elapsed={:?}",
        selected
            .columns
            .iter()
            .map(|column| (&column.name, &column.declared_type))
            .collect::<Vec<_>>(),
        selected.rows,
        started.elapsed()
    );

    let id = match selected.rows.first().and_then(|row| row.first()) {
        Some(DbValue::Integer(id)) => *id,
        other => return Err(format!("unexpected probe id: {other:?}").into()),
    };
    let updated = session.execute_params(
        "UPDATE `craftdb_probe` SET `name` = ? WHERE `id` = ? AND `name` <=> ?",
        &[
            DbValue::Text("已修改".into()),
            DbValue::Integer(id),
            DbValue::Text("测试".into()),
        ],
    )?;
    let stale = session.execute_params(
        "UPDATE `craftdb_probe` SET `name` = ? WHERE `id` = ? AND `name` <=> ?",
        &[
            DbValue::Text("不应写入".into()),
            DbValue::Integer(id),
            DbValue::Text("测试".into()),
        ],
    )?;
    let reread = session.query_params(
        "SELECT name FROM craftdb_probe WHERE id = ?",
        &[DbValue::Integer(id)],
        1,
    )?;
    println!(
        "edit affected={:?} stale={:?} value={:?}",
        updated.affected_rows,
        stale.affected_rows,
        reread.rows.first().and_then(|row| row.first())
    );

    session.execute_params(
        "UPDATE craftdb_probe SET name = ? WHERE id = ?",
        &[DbValue::Text("batch-old".into()), DbValue::Integer(id)],
    )?;
    let batch = session.execute_params_batch(&[
        ParamStatement::expect_one(
            "UPDATE craftdb_probe SET name = ? WHERE id = ? AND name <=> ?",
            vec![
                DbValue::Text("batch-new".into()),
                DbValue::Integer(id),
                DbValue::Text("batch-old".into()),
            ],
        ),
        ParamStatement::expect_one(
            "UPDATE craftdb_probe SET name = ? WHERE id = ? AND name <=> ?",
            vec![
                DbValue::Text("batch-bad".into()),
                DbValue::Integer(id),
                DbValue::Text("missing".into()),
            ],
        ),
    ]);
    let after_batch = session.query_params(
        "SELECT name FROM craftdb_probe WHERE id = ?",
        &[DbValue::Integer(id)],
        1,
    )?;
    println!(
        "batch={batch:?} after_batch={:?}",
        after_batch.rows.first().and_then(|row| row.first())
    );

    session.execute(
        "CREATE TABLE IF NOT EXISTS craftdb_auto (
            id BIGINT PRIMARY KEY AUTO_INCREMENT,
            note VARCHAR(20) NULL
        ) ENGINE=InnoDB",
        1,
    )?;
    session.execute("DELETE FROM craftdb_auto", 1)?;
    session.execute("INSERT INTO craftdb_auto () VALUES ()", 1)?;
    let auto = session.execute("SELECT id, note FROM craftdb_auto", 1)?;
    println!("auto_insert={:?}", auto.rows);

    let types = session.execute(
        "SELECT CAST(1 AS UNSIGNED) AS u, \
                CAST(18446744073709551615 AS UNSIGNED) AS big_u, \
                CAST(123.450 AS DECIMAL(12,3)) AS dec_val, \
                CAST(1.5 AS DOUBLE) AS dbl, \
                CAST('abc' AS BINARY) AS bin, \
                CAST('hello' AS CHAR) AS txt, \
                CAST('2026-12-13 09:08:07.123' AS DATETIME(3)) AS dt, \
                CAST('12:34:56.123456' AS TIME(6)) AS tm, \
                CAST('{\"a\":1}' AS JSON) AS js, \
                NULL AS n",
        1,
    )?;
    println!(
        "types={:?}",
        types
            .columns
            .iter()
            .map(|column| (&column.name, &column.declared_type))
            .collect::<Vec<_>>()
    );
    println!("type_rows={:?}", types.rows);

    let databases = session.execute("SHOW DATABASES", 100)?;
    println!(
        "databases={:?}",
        databases
            .rows
            .iter()
            .filter_map(|row| row.first().map(DbValue::display))
            .collect::<Vec<_>>()
    );
    Ok(())
}
