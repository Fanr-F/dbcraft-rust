use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use mysql::consts::{CapabilityFlags, ColumnFlags, ColumnType};
use mysql::prelude::Queryable;
use mysql::{Column, Conn, OptsBuilder, Params, SslOpts, Value};

use crate::session::{DbError, ParamStatement, QueryColumn, QueryResult, Session};
use crate::value::DbValue;

#[derive(Clone)]
pub struct MysqlConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub database: Option<String>,
    /// Require TLS. Self-signed server certificates are accepted because MySQL
    /// commonly generates them automatically; use a private network for now.
    pub tls: bool,
}

/// One physical MySQL connection.
///
/// The app calls this synchronously from its query thread. `interrupt` opens a
/// short-lived control connection and sends `KILL QUERY <connection_id>`.
pub struct MysqlSession {
    conn: Mutex<Conn>,
    config: MysqlConfig,
    connection_id: u32,
}

impl MysqlSession {
    pub fn connect(config: MysqlConfig) -> Result<Self, DbError> {
        let conn = open_connection(&config)?;
        let connection_id = conn.connection_id();
        Ok(Self {
            conn: Mutex::new(conn),
            config,
            connection_id,
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Conn>, DbError> {
        self.conn
            .lock()
            .map_err(|_| DbError::Other("MySQL connection lock poisoned".into()))
    }

    fn run(
        &self,
        sql: &str,
        params: Option<&[DbValue]>,
        max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        let mut conn = self.lock()?;
        let started = Instant::now();
        let mut result = match params {
            Some(params) => {
                let values = params.iter().map(param_to_value).collect::<Vec<_>>();
                let mut query = conn
                    .exec_iter(sql, Params::Positional(values))
                    .map_err(mysql_error)?;
                let result = collect_query(&mut query, max_rows)?;
                drop(query);
                result
            }
            None => {
                let mut query = conn.query_iter(sql).map_err(mysql_error)?;
                let result = collect_query(&mut query, max_rows)?;
                drop(query);
                result
            }
        };
        result.elapsed = started.elapsed();
        Ok(result)
    }
}

impl Session for MysqlSession {
    fn execute(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        self.run(sql, None, max_rows)
    }

    fn execute_params(&self, sql: &str, params: &[DbValue]) -> Result<QueryResult, DbError> {
        self.run(sql, Some(params), usize::MAX)
    }

    fn query_params(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        self.run(sql, Some(params), max_rows)
    }

    fn for_each_row(
        &self,
        sql: &str,
        max_rows: usize,
        visit: &mut dyn FnMut(&[DbValue]) -> Result<(), DbError>,
    ) -> Result<usize, DbError> {
        let mut conn = self.lock()?;
        let mut query = conn.query_iter(sql).map_err(mysql_error)?;
        let columns = query.columns().as_ref().to_vec();
        let mut count = 0;
        if !columns.is_empty() {
            for row in query.by_ref() {
                let row = row.map_err(mysql_error)?;
                if count >= max_rows {
                    break;
                }
                let values = row
                    .unwrap()
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| value_to_db(value, columns.get(index)))
                    .collect::<Vec<_>>();
                visit(&values)?;
                count += 1;
            }
        }
        Ok(count)
    }

    fn actual_plan(&self, sql: &str) -> Result<String, DbError> {
        let result = self.run(&format!("EXPLAIN ANALYZE {sql}"), None, 5_000)?;
        let text = result
            .rows
            .iter()
            .filter_map(|row| row.first())
            .map(DbValue::display)
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return Err(DbError::Other("EXPLAIN ANALYZE 没有返回计划".into()));
        }
        Ok(text)
    }

    fn execute_params_batch(&self, statements: &[ParamStatement]) -> Result<u64, DbError> {
        let mut conn = self.lock()?;
        conn.query_drop("START TRANSACTION").map_err(mysql_error)?;

        let mut affected_total = 0;
        for statement in statements {
            let values = statement
                .params
                .iter()
                .map(param_to_value)
                .collect::<Vec<_>>();
            let outcome = {
                match conn.exec_iter(&statement.sql, Params::Positional(values)) {
                    Ok(result) => {
                        let affected = result.affected_rows();
                        drop(result);
                        Ok(affected)
                    }
                    Err(error) => Err(mysql_error(error)),
                }
            };
            let affected = match outcome {
                Ok(affected) => affected,
                Err(error) => {
                    let _ = conn.query_drop("ROLLBACK");
                    return Err(error);
                }
            };
            if let Some(expected) = statement.expect_affected
                && affected != expected
            {
                let _ = conn.query_drop("ROLLBACK");
                return Err(DbError::Conflict(format!(
                    "expected {expected} affected row(s), got {affected}"
                )));
            }
            affected_total += affected;
        }

        conn.query_drop("COMMIT").map_err(mysql_error)?;
        Ok(affected_total)
    }

    fn interrupt(&self) {
        let mut config = self.config.clone();
        // The control connection only needs authentication; don't depend on
        // the target database still existing.
        config.database = None;
        let connection_id = self.connection_id;
        // Opening a control connection can block; do not hold up the UI.
        std::thread::spawn(move || {
            if let Ok(mut conn) = open_connection(&config) {
                let _ = conn.query_drop(format!("KILL QUERY {connection_id}"));
            }
        });
    }
}

fn open_connection(config: &MysqlConfig) -> Result<Conn, DbError> {
    let mut builder = OptsBuilder::new()
        .ip_or_hostname(Some(config.host.as_str()))
        .tcp_port(config.port)
        .user(Some(config.user.as_str()))
        .pass(Some(config.password.as_str()))
        .prefer_socket(false)
        .tcp_connect_timeout(Some(crate::connect_timeout()))
        // Report matched rows rather than changed rows so optimistic edits can
        // tell "row missing" from "same value written back".
        .additional_capabilities(CapabilityFlags::CLIENT_FOUND_ROWS);

    if let Some(database) = config.database.as_deref().filter(|value| !value.is_empty()) {
        builder = builder.db_name(Some(database));
    }
    if config.tls {
        let ssl = SslOpts::default()
            .with_danger_accept_invalid_certs(true)
            .with_danger_skip_domain_validation(true);
        builder = builder.ssl_opts(Some(ssl));
    }

    Conn::new(builder).map_err(mysql_error)
}

fn collect_query<T: mysql::prelude::Protocol>(
    query: &mut mysql::QueryResult<'_, '_, '_, T>,
    max_rows: usize,
) -> Result<QueryResult, DbError> {
    let columns = query.columns().as_ref().to_vec();
    let query_columns = columns
        .iter()
        .map(|column| QueryColumn {
            name: column.name_str().into_owned(),
            declared_type: Some(column_type_name(column).to_string()),
        })
        .collect::<Vec<_>>();

    let mut rows = Vec::new();
    let mut truncated = false;
    if !columns.is_empty() {
        for row in query.by_ref() {
            let row = row.map_err(mysql_error)?;
            if rows.len() >= max_rows {
                truncated = true;
                continue;
            }
            rows.push(
                row.unwrap()
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| value_to_db(value, columns.get(index)))
                    .collect(),
            );
        }
    }

    let affected_rows = if columns.is_empty() {
        Some(query.affected_rows())
    } else {
        None
    };

    Ok(QueryResult {
        columns: query_columns,
        rows,
        affected_rows,
        elapsed: Duration::ZERO,
        truncated,
    })
}

fn mysql_error(error: mysql::Error) -> DbError {
    if let mysql::Error::MySqlError(server) = &error
        && server.code == 1045
    {
        return DbError::Other(format!(
            "MySQL: 登录失败（1045）；请检查用户名、密码和账号来源 IP（{server}）"
        ));
    }
    DbError::Other(format!("MySQL: {error}"))
}

fn param_to_value(value: &DbValue) -> Value {
    match value {
        DbValue::Null => Value::NULL,
        DbValue::Integer(value) => Value::Int(*value),
        DbValue::Real(value) => Value::Double(*value),
        DbValue::Text(value) => Value::Bytes(value.as_bytes().to_vec()),
        DbValue::Blob(value) => Value::Bytes(value.clone()),
    }
}

fn value_to_db(value: Value, column: Option<&Column>) -> DbValue {
    match value {
        Value::NULL => DbValue::Null,
        Value::Int(value) => DbValue::Integer(value),
        Value::UInt(value) => unsigned_value(value),
        Value::Float(value) => DbValue::Real(f64::from(value)),
        Value::Double(value) => DbValue::Real(value),
        Value::Date(year, month, day, hour, minute, second, micros) => {
            DbValue::Text(binary_datetime(
                column,
                DateParts {
                    year,
                    month,
                    day,
                    hour,
                    minute,
                    second,
                    micros,
                },
            ))
        }
        Value::Time(negative, days, hours, minutes, seconds, micros) => DbValue::Text(binary_time(
            column, negative, days, hours, minutes, seconds, micros,
        )),
        Value::Bytes(bytes) => bytes_to_db(bytes, column),
    }
}

fn unsigned_value(value: u64) -> DbValue {
    if value <= i64::MAX as u64 {
        DbValue::Integer(value as i64)
    } else {
        // DbValue has no unsigned integer variant; text avoids losing precision.
        DbValue::Text(value.to_string())
    }
}

fn bytes_to_db(bytes: Vec<u8>, column: Option<&Column>) -> DbValue {
    let Some(column) = column else {
        return text_or_blob(bytes);
    };
    let column_type = column.column_type();
    let unsigned = column.flags().contains(ColumnFlags::UNSIGNED_FLAG);

    match column_type {
        ColumnType::MYSQL_TYPE_TINY
        | ColumnType::MYSQL_TYPE_SHORT
        | ColumnType::MYSQL_TYPE_INT24
        | ColumnType::MYSQL_TYPE_LONG
        | ColumnType::MYSQL_TYPE_LONGLONG
        | ColumnType::MYSQL_TYPE_YEAR => parse_integer(&bytes, unsigned),
        ColumnType::MYSQL_TYPE_FLOAT | ColumnType::MYSQL_TYPE_DOUBLE => parse_real(&bytes),
        ColumnType::MYSQL_TYPE_DECIMAL | ColumnType::MYSQL_TYPE_NEWDECIMAL => text_or_blob(bytes),
        ColumnType::MYSQL_TYPE_BIT => bit_value(&bytes),
        ColumnType::MYSQL_TYPE_TINY_BLOB
        | ColumnType::MYSQL_TYPE_MEDIUM_BLOB
        | ColumnType::MYSQL_TYPE_LONG_BLOB
        | ColumnType::MYSQL_TYPE_BLOB => {
            if column.character_set() == 63 {
                DbValue::Blob(bytes)
            } else {
                text_or_blob(bytes)
            }
        }
        ColumnType::MYSQL_TYPE_GEOMETRY | ColumnType::MYSQL_TYPE_VECTOR => DbValue::Blob(bytes),
        ColumnType::MYSQL_TYPE_STRING
        | ColumnType::MYSQL_TYPE_VAR_STRING
        | ColumnType::MYSQL_TYPE_VARCHAR
            if column.character_set() == 63 =>
        {
            DbValue::Blob(bytes)
        }
        _ => text_or_blob(bytes),
    }
}

fn parse_integer(bytes: &[u8], unsigned: bool) -> DbValue {
    let text = String::from_utf8_lossy(bytes);
    if unsigned {
        match text.parse::<u64>() {
            Ok(value) => unsigned_value(value),
            Err(_) => DbValue::Text(text.into_owned()),
        }
    } else {
        match text.parse::<i64>() {
            Ok(value) => DbValue::Integer(value),
            Err(_) => DbValue::Text(text.into_owned()),
        }
    }
}

fn parse_real(bytes: &[u8]) -> DbValue {
    let text = String::from_utf8_lossy(bytes);
    match text.parse::<f64>() {
        Ok(value) => DbValue::Real(value),
        Err(_) => DbValue::Text(text.into_owned()),
    }
}

fn bit_value(bytes: &[u8]) -> DbValue {
    if bytes.len() <= std::mem::size_of::<u64>() {
        let mut value = 0u64;
        for byte in bytes {
            value = (value << 8) | u64::from(*byte);
        }
        unsigned_value(value)
    } else {
        DbValue::Blob(bytes.to_vec())
    }
}

fn text_or_blob(bytes: Vec<u8>) -> DbValue {
    match String::from_utf8(bytes) {
        Ok(value) => DbValue::Text(value),
        Err(error) => DbValue::Blob(error.into_bytes()),
    }
}

struct DateParts {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    micros: u32,
}

fn binary_datetime(column: Option<&Column>, parts: DateParts) -> String {
    let column_type = column.map(|column| column.column_type());
    if matches!(
        column_type,
        Some(ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE)
    ) {
        return format!("{:04}-{:02}-{:02}", parts.year, parts.month, parts.day);
    }

    let mut value = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.second
    );
    let scale = column.map(|column| column.decimals()).unwrap_or(0);
    append_micros(&mut value, parts.micros, scale);
    value
}

fn binary_time(
    column: Option<&Column>,
    negative: bool,
    days: u32,
    hours: u8,
    minutes: u8,
    seconds: u8,
    micros: u32,
) -> String {
    let total_hours = days.saturating_mul(24).saturating_add(u32::from(hours));
    let mut value = format!(
        "{}{:02}:{:02}:{:02}",
        if negative { "-" } else { "" },
        total_hours,
        minutes,
        seconds
    );
    let scale = column.map(|column| column.decimals()).unwrap_or(0);
    append_micros(&mut value, micros, scale);
    value
}

fn append_micros(value: &mut String, micros: u32, scale: u8) {
    let scale = scale.min(6);
    if scale == 0 {
        return;
    }
    let divisor = 10u32.pow(6 - u32::from(scale));
    let fraction = micros / divisor;
    value.push_str(&format!(".{fraction:0width$}", width = usize::from(scale)));
}

fn column_type_name(column: &Column) -> &'static str {
    let column_type = column.column_type();
    let binary = column.character_set() == 63;
    match column_type {
        ColumnType::MYSQL_TYPE_DECIMAL | ColumnType::MYSQL_TYPE_NEWDECIMAL => "decimal",
        ColumnType::MYSQL_TYPE_TINY => "tinyint",
        ColumnType::MYSQL_TYPE_SHORT => "smallint",
        ColumnType::MYSQL_TYPE_LONG => "int",
        ColumnType::MYSQL_TYPE_FLOAT => "float",
        ColumnType::MYSQL_TYPE_DOUBLE => "double",
        ColumnType::MYSQL_TYPE_NULL => "null",
        ColumnType::MYSQL_TYPE_TIMESTAMP | ColumnType::MYSQL_TYPE_TIMESTAMP2 => "timestamp",
        ColumnType::MYSQL_TYPE_LONGLONG => "bigint",
        ColumnType::MYSQL_TYPE_INT24 => "mediumint",
        ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE => "date",
        ColumnType::MYSQL_TYPE_TIME | ColumnType::MYSQL_TYPE_TIME2 => "time",
        ColumnType::MYSQL_TYPE_DATETIME | ColumnType::MYSQL_TYPE_DATETIME2 => "datetime",
        ColumnType::MYSQL_TYPE_YEAR => "year",
        ColumnType::MYSQL_TYPE_VARCHAR | ColumnType::MYSQL_TYPE_VAR_STRING => {
            if binary {
                "varbinary"
            } else {
                "varchar"
            }
        }
        ColumnType::MYSQL_TYPE_BIT => "bit",
        ColumnType::MYSQL_TYPE_TYPED_ARRAY => "array",
        ColumnType::MYSQL_TYPE_VECTOR => "vector",
        ColumnType::MYSQL_TYPE_UNKNOWN => "unknown",
        ColumnType::MYSQL_TYPE_JSON => "json",
        ColumnType::MYSQL_TYPE_ENUM => "enum",
        ColumnType::MYSQL_TYPE_SET => "set",
        ColumnType::MYSQL_TYPE_TINY_BLOB if binary => "tinyblob",
        ColumnType::MYSQL_TYPE_MEDIUM_BLOB if binary => "mediumblob",
        ColumnType::MYSQL_TYPE_LONG_BLOB if binary => "longblob",
        ColumnType::MYSQL_TYPE_BLOB if binary => "blob",
        ColumnType::MYSQL_TYPE_TINY_BLOB => "tinytext",
        ColumnType::MYSQL_TYPE_MEDIUM_BLOB => "mediumtext",
        ColumnType::MYSQL_TYPE_LONG_BLOB => "longtext",
        ColumnType::MYSQL_TYPE_BLOB => "text",
        ColumnType::MYSQL_TYPE_STRING => {
            if binary {
                "binary"
            } else {
                "char"
            }
        }
        ColumnType::MYSQL_TYPE_GEOMETRY => "geometry",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(column_type: ColumnType) -> Column {
        Column::new(column_type)
    }

    #[test]
    fn maps_numeric_text_protocol_values() {
        assert_eq!(
            bytes_to_db(b"42".to_vec(), Some(&column(ColumnType::MYSQL_TYPE_LONG))),
            DbValue::Integer(42)
        );
        assert_eq!(
            bytes_to_db(
                b"18446744073709551615".to_vec(),
                Some(
                    &column(ColumnType::MYSQL_TYPE_LONGLONG).with_flags(ColumnFlags::UNSIGNED_FLAG)
                )
            ),
            DbValue::Text("18446744073709551615".into())
        );
        assert_eq!(
            bytes_to_db(
                b"3.5".to_vec(),
                Some(&column(ColumnType::MYSQL_TYPE_DOUBLE))
            ),
            DbValue::Real(3.5)
        );
        assert_eq!(
            bytes_to_db(
                b"123456789.012345".to_vec(),
                Some(&column(ColumnType::MYSQL_TYPE_NEWDECIMAL))
            ),
            DbValue::Text("123456789.012345".into())
        );
    }

    #[test]
    fn keeps_text_and_blob_distinct() {
        let text = column(ColumnType::MYSQL_TYPE_BLOB).with_character_set(255);
        assert_eq!(
            bytes_to_db(b"hello".to_vec(), Some(&text)),
            DbValue::Text("hello".into())
        );

        let blob = column(ColumnType::MYSQL_TYPE_BLOB).with_character_set(63);
        assert_eq!(
            bytes_to_db(vec![0, 1, 2], Some(&blob)),
            DbValue::Blob(vec![0, 1, 2])
        );
    }

    #[test]
    fn maps_binary_protocol_values() {
        assert_eq!(
            value_to_db(
                Value::Date(2026, 12, 13, 9, 8, 7, 123_000),
                Some(&column(ColumnType::MYSQL_TYPE_DATETIME).with_decimals(3))
            ),
            DbValue::Text("2026-12-13 09:08:07.123".into())
        );
        assert_eq!(
            value_to_db(
                Value::Time(true, 1, 2, 3, 4, 500_000),
                Some(&column(ColumnType::MYSQL_TYPE_TIME).with_decimals(6))
            ),
            DbValue::Text("-26:03:04.500000".into())
        );
        assert_eq!(
            value_to_db(
                Value::Date(2026, 12, 13, 0, 0, 0, 0),
                Some(&column(ColumnType::MYSQL_TYPE_DATE))
            ),
            DbValue::Text("2026-12-13".into())
        );
    }

    #[test]
    fn maps_parameters_without_interpolation() {
        assert_eq!(param_to_value(&DbValue::Null), Value::NULL);
        assert_eq!(param_to_value(&DbValue::Integer(7)), Value::Int(7));
        assert_eq!(param_to_value(&DbValue::Real(1.5)), Value::Double(1.5));
        assert_eq!(
            param_to_value(&DbValue::Text("O'Reilly".into())),
            Value::Bytes(b"O'Reilly".to_vec())
        );
        assert_eq!(
            param_to_value(&DbValue::Blob(vec![0, 255])),
            Value::Bytes(vec![0, 255])
        );
    }

    #[test]
    fn adds_a_hint_to_access_denied_errors() {
        let error = mysql_error(mysql::Error::MySqlError(mysql::MySqlError {
            state: "28000".into(),
            message: "Access denied".into(),
            code: 1045,
        }));
        let text = error.to_string();
        assert!(text.contains("1045"));
        assert!(text.contains("来源 IP"));
    }

    #[test]
    fn names_mysql_column_types() {
        assert_eq!(
            column_type_name(&column(ColumnType::MYSQL_TYPE_LONG)),
            "int"
        );
        assert_eq!(
            column_type_name(&column(ColumnType::MYSQL_TYPE_DATETIME2)),
            "datetime"
        );
        assert_eq!(
            column_type_name(&column(ColumnType::MYSQL_TYPE_JSON)),
            "json"
        );
        assert_eq!(
            column_type_name(&column(ColumnType::MYSQL_TYPE_GEOMETRY)),
            "geometry"
        );
        assert_eq!(
            column_type_name(&column(ColumnType::MYSQL_TYPE_BLOB).with_character_set(255)),
            "text"
        );
        assert_eq!(
            column_type_name(&column(ColumnType::MYSQL_TYPE_BLOB).with_character_set(63)),
            "blob"
        );
    }
}
