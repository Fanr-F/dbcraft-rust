use dbcraft_core::{DbValue, MssqlConfig, MssqlSession, Session};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = std::env::var("DBCRAFT_MSSQL_HOST")?;
    let port: u16 = std::env::var("DBCRAFT_MSSQL_PORT")
        .unwrap_or_else(|_| "1433".to_string())
        .parse()?;
    let user = std::env::var("DBCRAFT_MSSQL_USER")?;
    let password = std::env::var("DBCRAFT_MSSQL_PASSWORD")?;
    let database = std::env::var("DBCRAFT_MSSQL_DATABASE").ok();
    let instance = std::env::var("DBCRAFT_MSSQL_INSTANCE")
        .ok()
        .filter(|value| !value.is_empty());
    let session = MssqlSession::connect(MssqlConfig {
        host,
        port,
        user,
        password,
        database,
        instance,
    })?;

    session.execute("SET SHOWPLAN_XML ON", 1)?;
    let result = session.query_params("SELECT * FROM dbo.aaa_rename WHERE id = 4", &[], 10);
    let _ = session.execute("SET SHOWPLAN_XML OFF", 1);
    match result {
        Ok(result) => {
            println!(
                "columns={:?} rows={}",
                result
                    .columns
                    .iter()
                    .map(|column| (&column.name, &column.declared_type))
                    .collect::<Vec<_>>(),
                result.rows.len()
            );
            if let Some(value) = result.rows.first().and_then(|row| row.first()) {
                let text = value.display();
                println!("len={} head={:?}", text.len(), &text[..text.len().min(500)]);
                println!("has_relop={}", text.contains("RelOp"));
                if let DbValue::Text(text) = value {
                    println!("tail={:?}", &text[text.len().saturating_sub(200)..]);
                }
            }
        }
        Err(error) => println!("error={error}"),
    }
    Ok(())
}
