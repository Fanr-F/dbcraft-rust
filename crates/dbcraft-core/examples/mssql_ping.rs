use dbcraft_core::{DbValue, MssqlConfig, MssqlSession, Session};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = MssqlConfig {
        host: std::env::var("DBCRAFT_MSSQL_HOST")?,
        port: std::env::var("DBCRAFT_MSSQL_PORT")
            .unwrap_or_else(|_| "1433".to_string())
            .parse()?,
        user: std::env::var("DBCRAFT_MSSQL_USER")?,
        password: std::env::var("DBCRAFT_MSSQL_PASSWORD")?,
        database: std::env::var("DBCRAFT_MSSQL_DATABASE").ok(),
        instance: std::env::var("DBCRAFT_MSSQL_INSTANCE")
            .ok()
            .filter(|value| !value.is_empty()),
    };
    let session = MssqlSession::connect(config)?;
    let result = session.execute(
        "SELECT @@VERSION AS version, DB_NAME() AS db, CAST(1.5 AS decimal(10, 2)) AS amount",
        10,
    )?;
    for row in &result.rows {
        for (column, value) in result.columns.iter().zip(row) {
            println!("{} = {}", column.name, display(value));
        }
    }
    Ok(())
}

fn display(value: &DbValue) -> String {
    match value {
        DbValue::Null => "NULL".into(),
        other => other.display(),
    }
}
