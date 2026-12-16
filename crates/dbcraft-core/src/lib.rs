pub mod mssql;
pub mod mysql;
pub mod session;
pub mod sqlite;
pub mod value;

pub use mssql::{MssqlConfig, MssqlSession};
pub use mysql::{MysqlConfig, MysqlSession};
pub use session::{DbError, DbObject, ParamStatement, QueryColumn, QueryResult, Session};
pub use sqlite::SqliteSession;
pub use value::DbValue;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static CONNECT_TIMEOUT_MS: AtomicU64 = AtomicU64::new(8_000);

/// Sets the global connect/test timeout used by network database sessions.
pub fn set_connect_timeout_ms(milliseconds: u64) {
    CONNECT_TIMEOUT_MS.store(milliseconds.max(1), Ordering::Relaxed);
}

pub fn connect_timeout() -> Duration {
    Duration::from_millis(CONNECT_TIMEOUT_MS.load(Ordering::Relaxed).max(1))
}
