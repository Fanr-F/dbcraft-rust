use mysql::prelude::*;
use mysql::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = std::env::var("CRAFTDB_MYSQL_HOST")?;
    let port: u16 = std::env::var("CRAFTDB_MYSQL_PORT")
        .unwrap_or_else(|_| "3306".to_string())
        .parse()?;
    let user = std::env::var("CRAFTDB_MYSQL_USER")?;
    let pass = std::env::var("CRAFTDB_MYSQL_PASSWORD")?;

    let opts = OptsBuilder::new()
        .ip_or_hostname(Some(host))
        .tcp_port(port)
        .user(Some(user))
        .pass(Some(pass))
        .prefer_socket(false)
        .ssl_opts(None);
    let mut connection = Conn::new(opts)?;
    let version: Option<String> = connection.query_first("SELECT VERSION()")?;
    println!("version={version:?}");

    let databases: Vec<String> = connection.query("SHOW DATABASES")?;
    println!("databases={databases:?}");
    Ok(())
}
