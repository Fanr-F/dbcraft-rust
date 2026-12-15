use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use dbcraft_core::{MysqlConfig, MysqlSession, Session};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = std::env::var("DBCRAFT_MYSQL_HOST")?;
    let port: u16 = std::env::var("DBCRAFT_MYSQL_PORT")
        .unwrap_or_else(|_| "3306".to_string())
        .parse()?;
    let user = std::env::var("DBCRAFT_MYSQL_USER")?;
    let password = std::env::var("DBCRAFT_MYSQL_PASSWORD")?;
    let database = std::env::var("DBCRAFT_MYSQL_DATABASE")
        .ok()
        .filter(|value| !value.is_empty());
    let tls = std::env::var("DBCRAFT_MYSQL_TLS")
        .map(|value| matches!(value.as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);

    let session: Arc<dyn Session> = Arc::new(MysqlSession::connect(MysqlConfig {
        host,
        port,
        user,
        password,
        database,
        tls,
    })?);

    let sql =
        std::env::var("DBCRAFT_CANCEL_SQL").unwrap_or_else(|_| "SELECT SLEEP(15)".to_string());
    let started = Instant::now();
    let worker = session.clone();
    let query = thread::spawn(move || worker.execute(&sql, 10));
    thread::sleep(Duration::from_millis(700));
    session.interrupt();
    let result = query.join().expect("query thread");
    println!(
        "elapsed_ms={:.1} result={result:?}",
        started.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}
