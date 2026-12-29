use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use dbcraft_sql::{
    Dialect, TsqlTokenKind, lex_tsql, mssql_placeholders, split_statements,
};
use futures_util::StreamExt;
use tiberius::{
    AuthMethod, Client, ColumnData, ColumnType, Config, EncryptionLevel, QueryItem, QueryStream,
    SqlBrowser, ToSql,
};
use tokio::net::TcpStream;
use tokio::runtime::Runtime;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use crate::session::{DbError, ParamStatement, QueryColumn, QueryResult, Session};
use crate::value::DbValue;

#[derive(Clone)]
pub struct MssqlConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub database: Option<String>,
    /// SQL Server named instance (`host\instance`); the SQL Browser resolves
    /// the actual TCP port.
    pub instance: Option<String>,
}

type MssqlClient = Client<Compat<TcpStream>>;

/// One physical SQL Server connection, driven by a small Tokio runtime.
///
/// The app calls this synchronously from its query thread. `interrupt` opens a
/// short-lived control connection and sends `KILL <spid>`.
pub struct MssqlSession {
    runtime: Runtime,
    client: Mutex<MssqlClient>,
    config: MssqlConfig,
    spid: i32,
}

impl MssqlSession {
    pub fn connect(config: MssqlConfig) -> Result<Self, DbError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| DbError::Other(format!("MSSQL runtime: {error}")))?;
        let timeout = crate::connect_timeout();
        let connect = runtime.block_on(async {
            tokio::time::timeout(timeout, connect_client(&config)).await
        });
        let mut client = connect.map_err(|_| {
            DbError::Other(format!(
                "连接超时（{} 秒）",
                timeout.as_secs_f32().max(1.0)
            ))
        })??;
        let spid = runtime
            .block_on(async {
                let row = client
                    .simple_query("SELECT @@SPID")
                    .await?
                    .into_row()
                    .await?;
                Ok::<i32, tiberius::error::Error>(row.and_then(|row| row.get(0)).unwrap_or(0))
            })
            .map_err(mssql_error)?;

        Ok(Self {
            runtime,
            client: Mutex::new(client),
            config,
            spid,
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, MssqlClient>, DbError> {
        self.client
            .lock()
            .map_err(|_| DbError::Other("MSSQL connection lock poisoned".into()))
    }

    fn run_query_sets(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<Vec<QueryResult>, DbError> {
        let mut client = self.lock()?;
        let started = Instant::now();
        let bound: Vec<SqlParam> = params.iter().cloned().map(SqlParam).collect();
        let refs: Vec<&dyn ToSql> = bound.iter().map(|param| param as &dyn ToSql).collect();
        let sql = if params.is_empty() {
            sql.to_string()
        } else {
            mssql_placeholders(sql)
        };

        let stream = self
            .runtime
            .block_on(async {
                if refs.is_empty() {
                    client.simple_query(sql).await
                } else {
                    client.query(sql, &refs).await
                }
            })
            .map_err(mssql_error)?;
        let mut results = self
            .runtime
            .block_on(collect_query_sets(stream, max_rows))
            .map_err(mssql_error)?;
        if results.is_empty() {
            results.push(QueryResult::empty());
        }
        // Match the reference UI: the whole batch time is attributed to the
        // first result set, later sets show 0 ms.
        if let Some(first) = results.first_mut() {
            first.elapsed = started.elapsed();
        }
        Ok(results)
    }

    fn run_query(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        let mut results = self.run_query_sets(sql, params, max_rows)?;
        Ok(results.remove(0))
    }

    fn run_execute(&self, sql: &str, params: &[DbValue]) -> Result<QueryResult, DbError> {
        let mut client = self.lock()?;
        let started = Instant::now();
        let bound: Vec<SqlParam> = params.iter().cloned().map(SqlParam).collect();
        let refs: Vec<&dyn ToSql> = bound.iter().map(|param| param as &dyn ToSql).collect();
        let sql = if params.is_empty() {
            sql.to_string()
        } else {
            mssql_placeholders(sql)
        };

        let result = self
            .runtime
            .block_on(client.execute(sql, &refs))
            .map_err(mssql_error)?;
        Ok(QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows: Some(result.rows_affected().iter().sum()),
            elapsed: started.elapsed(),
            truncated: false,
        })
    }

    /// Runs `sql` with either estimated (`SHOWPLAN_XML`) or actual
    /// (`STATISTICS XML`) plan capture and returns every Showplan XML document
    /// from all result sets. Executing a stored procedure this way yields one
    /// document per inner statement.
    fn plan_documents(&self, sql: &str, estimated: bool) -> Result<Vec<String>, DbError> {
        let (on, off) = if estimated {
            ("SET SHOWPLAN_XML ON", "SET SHOWPLAN_XML OFF")
        } else {
            ("SET STATISTICS XML ON", "SET STATISTICS XML OFF")
        };
        let mut client = self.lock()?;
        mssql_control(&self.runtime, &mut client, on)?;
        let result = self.runtime.block_on(async {
            let mut stream = client.simple_query(sql).await.map_err(mssql_error)?;
            let mut plans = Vec::new();
            while let Some(item) = stream.next().await {
                let QueryItem::Row(row) = item.map_err(mssql_error)? else {
                    continue;
                };
                for value in row.into_iter() {
                    let text = match value {
                        ColumnData::Xml(Some(value)) => Some(value.to_string()),
                        ColumnData::String(Some(value)) => Some(value.into_owned()),
                        _ => None,
                    };
                    if let Some(text) = text
                        && text.contains("ShowPlanXML")
                    {
                        plans.push(text);
                    }
                }
            }
            Ok::<Vec<String>, DbError>(plans)
        });
        let off_result = mssql_control(&self.runtime, &mut client, off);
        let plans = result?;
        off_result?;
        if plans.is_empty() {
            return Err(DbError::Other(if estimated {
                "SET SHOWPLAN_XML 没有返回 Showplan".into()
            } else {
                "SET STATISTICS XML 没有返回 Showplan".into()
            }));
        }
        Ok(plans)
    }
}

impl Session for MssqlSession {
    fn execute(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        if needs_simple_query(sql) {
            self.run_query(sql, &[], max_rows)
        } else {
            self.run_execute(sql, &[])
        }
    }

    fn execute_result_sets(
        &self,
        sql: &str,
        max_rows: usize,
    ) -> Result<Vec<QueryResult>, DbError> {
        if needs_simple_query(sql) {
            self.run_query_sets(sql, &[], max_rows)
        } else {
            self.run_execute(sql, &[]).map(|result| vec![result])
        }
    }

    fn execute_params(&self, sql: &str, params: &[DbValue]) -> Result<QueryResult, DbError> {
        if returns_rows(sql) {
            self.run_query(sql, params, usize::MAX)
        } else {
            self.run_execute(sql, params)
        }
    }

    fn query_params(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<QueryResult, DbError> {
        self.run_query(sql, params, max_rows)
    }

    fn for_each_row(
        &self,
        sql: &str,
        max_rows: usize,
        visit: &mut dyn FnMut(&[DbValue]) -> Result<(), DbError>,
    ) -> Result<usize, DbError> {
        let mut client = self.lock()?;
        let stream = self
            .runtime
            .block_on(client.simple_query(sql))
            .map_err(mssql_error)?;
        self.runtime.block_on(async {
            let mut stream = stream;
            let mut first_result: Option<usize> = None;
            let mut count = 0;
            while let Some(item) = stream.next().await {
                match item.map_err(mssql_error)? {
                    QueryItem::Metadata(metadata) => {
                        if first_result.is_none() {
                            first_result = Some(metadata.result_index());
                        }
                    }
                    QueryItem::Row(row) => {
                        if Some(row.result_index()) != first_result {
                            continue;
                        }
                        if count >= max_rows {
                            break;
                        }
                        let values = row.into_iter().map(column_data_to_value).collect::<Vec<_>>();
                        visit(&values)?;
                        count += 1;
                    }
                }
            }
            Ok::<usize, DbError>(count)
        })
    }

    fn actual_plan(&self, sql: &str) -> Result<String, DbError> {
        Ok(self.plan_documents(sql, false)?.join("\n"))
    }

    fn estimated_plans(&self, sql: &str) -> Result<Vec<String>, DbError> {
        self.plan_documents(sql, true)
    }

    fn actual_plans(&self, sql: &str) -> Result<Vec<String>, DbError> {
        self.plan_documents(sql, false)
    }

    fn execute_params_batch(&self, statements: &[ParamStatement]) -> Result<u64, DbError> {
        let mut client = self.lock()?;
        mssql_control(&self.runtime, &mut client, "BEGIN TRANSACTION")?;

        let mut affected_total = 0;
        for statement in statements {
            let bound: Vec<SqlParam> = statement.params.iter().cloned().map(SqlParam).collect();
            let refs: Vec<&dyn ToSql> = bound.iter().map(|param| param as &dyn ToSql).collect();
            let sql = if statement.params.is_empty() {
                statement.sql.clone()
            } else {
                mssql_placeholders(&statement.sql)
            };

            match self.runtime.block_on(client.execute(sql, &refs)) {
                Ok(result) => {
                    let affected: u64 = result.rows_affected().iter().sum();
                    if let Some(expected) = statement.expect_affected
                        && affected != expected
                    {
                        let _ = mssql_control(&self.runtime, &mut client, "ROLLBACK TRANSACTION");
                        return Err(DbError::Conflict(format!(
                            "expected {expected} affected row(s), got {affected}"
                        )));
                    }
                    affected_total += affected;
                }
                Err(error) => {
                    let _ = mssql_control(&self.runtime, &mut client, "ROLLBACK TRANSACTION");
                    return Err(mssql_error(error));
                }
            }
        }

        mssql_control(&self.runtime, &mut client, "COMMIT TRANSACTION")?;
        Ok(affected_total)
    }

    fn interrupt(&self) {
        if self.spid <= 0 {
            return;
        }
        let config = self.config.clone();
        let spid = self.spid;
        let _ = self.runtime.block_on(async move {
            let mut client = connect_client(&config).await?;
            client
                .simple_query(format!("KILL {spid}"))
                .await
                .map_err(mssql_error)?;
            Ok::<(), DbError>(())
        });
    }
}

async fn connect_client(config: &MssqlConfig) -> Result<MssqlClient, DbError> {
    let mut sql_config = Config::new();
    sql_config.host(&config.host);
    if let Some(instance) = &config.instance {
        sql_config.instance_name(instance);
    } else {
        sql_config.port(config.port);
    }
    sql_config.application_name("DBCraft");
    if let Some(database) = &config.database {
        sql_config.database(database);
    }
    sql_config.authentication(AuthMethod::sql_server(&config.user, &config.password));
    sql_config.encryption(EncryptionLevel::Required);
    sql_config.trust_cert();

    let tcp = if config.instance.is_some() {
        TcpStream::connect_named(&sql_config)
            .await
            .map_err(mssql_error)?
    } else {
        TcpStream::connect(sql_config.get_addr())
            .await
            .map_err(mssql_io_error)?
    };
    tcp.set_nodelay(true).map_err(mssql_io_error)?;
    Client::connect(sql_config, tcp.compat_write())
        .await
        .map_err(mssql_error)
}

async fn collect_query_sets(
    mut stream: QueryStream<'_>,
    max_rows: usize,
) -> Result<Vec<QueryResult>, tiberius::error::Error> {
    let mut results: Vec<QueryResult> = Vec::new();

    while let Some(item) = stream.next().await {
        match item? {
            QueryItem::Metadata(metadata) => {
                let index = metadata.result_index();
                if results.len() <= index {
                    results.resize_with(index + 1, QueryResult::empty);
                }
                results[index].columns = metadata
                    .columns()
                    .iter()
                    .map(|column| QueryColumn {
                        name: column.name().to_string(),
                        declared_type: Some(column_type_name(column.column_type())),
                    })
                    .collect();
            }
            QueryItem::Row(row) => {
                let index = row.result_index();
                if results.len() <= index {
                    results.resize_with(index + 1, QueryResult::empty);
                }
                let result = &mut results[index];
                if result.rows.len() >= max_rows {
                    result.truncated = true;
                    continue;
                }
                result
                    .rows
                    .push(row.into_iter().map(column_data_to_value).collect());
            }
        }
    }

    Ok(results)
}

struct SqlParam(DbValue);

impl ToSql for SqlParam {
    fn to_sql(&self) -> ColumnData<'_> {
        match &self.0 {
            DbValue::Null => ColumnData::String(None),
            DbValue::Integer(value) => ColumnData::I64(Some(*value)),
            DbValue::Real(value) => ColumnData::F64(Some(*value)),
            DbValue::Text(value) => {
                ColumnData::String(Some(std::borrow::Cow::Borrowed(value.as_str())))
            }
            DbValue::Blob(value) => {
                ColumnData::Binary(Some(std::borrow::Cow::Borrowed(value.as_slice())))
            }
        }
    }
}

fn needs_simple_query(sql: &str) -> bool {
    needs_simple_batch(sql) || returns_rows(sql) || uses_temp_table(sql)
}

/// Statements that must reach SQL Server as a plain batch. `sp_executesql`
/// would either scope their SET options to the call or reject DDL that must be
/// the first statement of a batch, such as `CREATE VIEW`.
fn needs_simple_batch(sql: &str) -> bool {
    let upper = sql.trim_start().to_ascii_uppercase();
    upper.starts_with("SET SHOWPLAN_XML")
        || upper.starts_with("SET IDENTITY_INSERT")
        || upper.starts_with("CREATE VIEW")
        || upper.starts_with("ALTER VIEW")
        || upper.starts_with("CREATE PROCEDURE")
        || upper.starts_with("ALTER PROCEDURE")
        || upper.starts_with("CREATE FUNCTION")
        || upper.starts_with("ALTER FUNCTION")
        || upper.starts_with("CREATE TRIGGER")
        || upper.starts_with("ALTER TRIGGER")
        || upper.starts_with("CREATE OR ALTER")
        || upper.starts_with("BEGIN TRAN")
        || upper.starts_with("COMMIT TRAN")
        || upper.starts_with("ROLLBACK TRAN")
        || upper.starts_with("USE ")
}

/// Local temp tables (`#t`) are scoped to the plain SQL batch. Running the
/// batch through `sp_executesql` drops them when that call returns, so a later
/// `GO` batch or statement could no longer see the table.
fn uses_temp_table(sql: &str) -> bool {
    lex_tsql(sql).iter().any(|token| {
        token.kind == TsqlTokenKind::TempTable
            || (token.kind == TsqlTokenKind::QuotedIdentifier
                && token.text.starts_with('#'))
    })
}

fn returns_rows(sql: &str) -> bool {
    split_statements(sql, Dialect::MsSql)
        .iter()
        .any(|statement| statement_returns_rows(statement))
}

fn statement_returns_rows(sql: &str) -> bool {
    let tokens = lex_tsql(sql);
    let Some(first_index) = tokens
        .iter()
        .position(|token| token.kind != TsqlTokenKind::Semicolon)
    else {
        return false;
    };
    let first = tokens[first_index].keyword_upper().unwrap_or_default();
    match first.as_str() {
        "SELECT" | "WITH" | "EXEC" | "EXECUTE" | "DECLARE" | "SHOW" | "DBCC" => true,
        "INSERT" | "UPDATE" | "DELETE" => {
            has_top_level_keyword(&tokens[first_index + 1..], "OUTPUT")
        }
        // A batch can start with SET / DDL / IF and still end in SELECT, e.g.
        // `SET NOCOUNT ON\nSELECT * FROM #tmp`.
        _ => has_top_level_keyword(&tokens[first_index..], "SELECT"),
    }
}

fn has_top_level_keyword(tokens: &[dbcraft_sql::TsqlToken], keyword: &str) -> bool {
    let mut depth = 0i32;
    for token in tokens {
        match token.kind {
            TsqlTokenKind::OpenParen => depth += 1,
            TsqlTokenKind::CloseParen => depth = (depth - 1).max(0),
            _ if depth == 0 && token.is_keyword(keyword) => return true,
            _ => {}
        }
    }
    false
}

fn column_data_to_value(data: ColumnData<'static>) -> DbValue {
    match data {
        ColumnData::U8(value) => integer(value.map(i64::from)),
        ColumnData::I16(value) => integer(value.map(i64::from)),
        ColumnData::I32(value) => integer(value.map(i64::from)),
        ColumnData::I64(value) => integer(value),
        ColumnData::F32(value) => real(value.map(f64::from)),
        ColumnData::F64(value) => real(value),
        ColumnData::Bit(value) => integer(value.map(i64::from)),
        ColumnData::String(value) => text(value.map(|value| value.into_owned())),
        ColumnData::Guid(value) => text(value.map(|value| value.to_string())),
        ColumnData::Binary(value) => match value {
            Some(value) => DbValue::Blob(value.into_owned()),
            None => DbValue::Null,
        },
        ColumnData::Numeric(value) => text(value.map(|value| value.to_string())),
        ColumnData::Xml(value) => text(value.map(|value| value.to_string())),
        ColumnData::DateTime(value) => text(
            value.map(|value| format_datetime_since_1900(value.days(), value.seconds_fragments())),
        ),
        ColumnData::SmallDateTime(value) => text(value.map(|value| {
            format_datetime_since_1900(
                i32::from(value.days()),
                u32::from(value.seconds_fragments()),
            )
        })),
        ColumnData::Time(value) => {
            text(value.map(|value| format_time(value.increments(), value.scale())))
        }
        ColumnData::Date(value) => text(value.map(|value| format_date_since_year1(value.days()))),
        ColumnData::DateTime2(value) => text(value.map(|value| {
            format!(
                "{} {}",
                format_date_since_year1(value.date().days()),
                format_time(value.time().increments(), value.time().scale())
            )
        })),
        ColumnData::DateTimeOffset(value) => text(value.map(|value| {
            format!(
                "{} {}{}",
                format_date_since_year1(value.datetime2().date().days()),
                format_time(
                    value.datetime2().time().increments(),
                    value.datetime2().time().scale()
                ),
                format_offset(value.offset())
            )
        })),
    }
}

fn integer(value: Option<i64>) -> DbValue {
    value.map(DbValue::Integer).unwrap_or(DbValue::Null)
}

fn real(value: Option<f64>) -> DbValue {
    value.map(DbValue::Real).unwrap_or(DbValue::Null)
}

fn text(value: Option<String>) -> DbValue {
    value.map(DbValue::Text).unwrap_or(DbValue::Null)
}

fn format_date_since_year1(days: u32) -> String {
    format_civil_days(i64::from(days) - 719_162)
}

fn format_datetime_since_1900(days: i32, fragments: u32) -> String {
    let date = format_civil_days(i64::from(days) - 25_567);
    let seconds = fragments / 300;
    let remainder = fragments % 300;
    let mut time = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    );
    if remainder > 0 {
        let millis = u128::from(remainder) * 1_000_000_000 / 300 / 1_000_000;
        time.push_str(&format!(".{millis:03}"));
    }
    format!("{date} {time}")
}

fn format_time(increments: u64, scale: u8) -> String {
    let units = 10u64.saturating_pow(u32::from(scale));
    let seconds = increments.checked_div(units).unwrap_or(0);
    let remainder = increments.checked_rem(units).unwrap_or(0);
    let mut value = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    );
    if scale > 0 {
        value.push_str(&format!(".{remainder:0width$}", width = usize::from(scale)));
    }
    value
}

fn format_offset(minutes: i16) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let minutes = minutes.unsigned_abs();
    format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60)
}

fn format_civil_days(days_since_1970: i64) -> String {
    let (year, month, day) = civil_from_days(days_since_1970);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Howard Hinnant's civil_from_days, with days relative to 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

fn column_type_name(column_type: ColumnType) -> String {
    match column_type {
        ColumnType::Null => "null",
        ColumnType::Bit | ColumnType::Bitn => "bit",
        ColumnType::Int1 => "tinyint",
        ColumnType::Int2 => "smallint",
        ColumnType::Int4 | ColumnType::Intn => "int",
        ColumnType::Int8 => "bigint",
        ColumnType::Datetime4 | ColumnType::Datetime | ColumnType::Datetimen => "datetime",
        ColumnType::Float4 => "real",
        ColumnType::Float8 | ColumnType::Floatn => "float",
        ColumnType::Money | ColumnType::Money4 => "money",
        ColumnType::Guid => "uniqueidentifier",
        ColumnType::Decimaln | ColumnType::Numericn => "decimal",
        ColumnType::Daten => "date",
        ColumnType::Timen => "time",
        ColumnType::Datetime2 => "datetime2",
        ColumnType::DatetimeOffsetn => "datetimeoffset",
        ColumnType::BigVarBin | ColumnType::BigBinary | ColumnType::Image => "varbinary",
        ColumnType::BigVarChar | ColumnType::BigChar | ColumnType::Text => "varchar",
        ColumnType::NVarchar | ColumnType::NChar | ColumnType::NText => "nvarchar",
        ColumnType::Xml => "xml",
        ColumnType::Udt => "udt",
        ColumnType::SSVariant => "sql_variant",
    }
    .to_string()
}

fn mssql_control(runtime: &Runtime, client: &mut MssqlClient, sql: &str) -> Result<(), DbError> {
    runtime.block_on(async {
        let stream = client.simple_query(sql).await.map_err(mssql_error)?;
        stream.into_results().await.map_err(mssql_error)?;
        Ok(())
    })
}

fn mssql_error(error: tiberius::error::Error) -> DbError {
    DbError::Other(format!("MSSQL: {error}"))
}

fn mssql_io_error(error: std::io::Error) -> DbError {
    DbError::Other(format!("MSSQL network: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_civil_dates() {
        assert_eq!(format_civil_days(0), "1970-01-01");
        assert_eq!(format_civil_days(19_000), "2022-01-08");
        assert_eq!(format_date_since_year1(719_162), "1970-01-01");
    }

    #[test]
    fn formats_times_and_offsets() {
        assert_eq!(format_time(0, 0), "00:00:00");
        assert_eq!(format_time(452_960_000_000, 7), "12:34:56.0000000");
        assert_eq!(format_offset(-330), "-05:30");
    }

    #[test]
    fn routes_session_settings_and_batch_first_ddl_through_simple_query() {
        assert!(needs_simple_batch("SET SHOWPLAN_XML ON"));
        assert!(needs_simple_batch("  set identity_insert [dbo].[t] on"));
        assert!(needs_simple_batch("CREATE VIEW dbo.v AS SELECT 1"));
        assert!(needs_simple_batch("CREATE OR ALTER PROCEDURE dbo.p AS SELECT 1"));
        assert!(needs_simple_batch("BEGIN TRANSACTION"));
        assert!(needs_simple_batch("COMMIT TRANSACTION"));
        assert!(needs_simple_batch("ROLLBACK TRANSACTION"));
        assert!(needs_simple_batch("USE [app]"));
        assert!(!needs_simple_batch("CREATE TABLE t (id int)"));
        assert!(!needs_simple_batch("INSERT INTO t VALUES (1)"));
    }

    #[test]
    fn classifies_row_returning_statements() {
        assert!(returns_rows("SELECT 1"));
        assert!(returns_rows(
            "-- note\nWITH x AS (SELECT 1) SELECT * FROM x"
        ));
        assert!(!returns_rows("UPDATE t SET a = 1"));
        assert!(returns_rows("UPDATE t SET a = 1 OUTPUT inserted.a"));
        assert!(returns_rows("EXEC sp_who"));
        assert!(returns_rows("SET NOCOUNT ON;\nSELECT 1"));
        assert!(returns_rows("SET NOCOUNT ON\nSELECT 1"));
        assert!(!returns_rows(
            "CREATE TABLE #day (id int);\nIF 1 = 1 INSERT INTO #day VALUES (1);"
        ));
    }

    #[test]
    fn detects_temp_table_batches_and_routes_them_through_simple_query() {
        assert!(uses_temp_table("CREATE TABLE #day (id int, c int);"));
        assert!(uses_temp_table("INSERT INTO ##global_tmp VALUES (1)"));
        assert!(uses_temp_table("SELECT * FROM [#day]"));
        assert!(!uses_temp_table("SELECT '#not_a_table', 1 -- #comment\n"));
        assert!(needs_simple_query(
            "CREATE TABLE #day (id int);\nINSERT INTO #day VALUES (1);"
        ));
        assert!(needs_simple_query(
            "CREATE TABLE #day (id int, c int);\nIF DATEPART(dd, GETDATE()) NOT IN (1, 2, 3)\n    INSERT INTO #day (id, c) VALUES (1, 2);\nELSE\n    INSERT INTO #day SELECT 1, 2;"
        ));
        assert!(!needs_simple_query("UPDATE t SET a = 1 WHERE id = 2"));
    }
}
