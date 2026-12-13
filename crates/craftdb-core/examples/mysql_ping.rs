use craftdb_core::{DbValue, MysqlConfig, MysqlSession, Session};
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
        "SELECT name, amount, payload, created_at FROM craftdb_probe WHERE name = ?",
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
