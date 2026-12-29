use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use dbcraft_core::{DbError, DbValue, QueryResult, Session};
use dbcraft_sql::{Dialect, split_batches};

pub enum QueryEvent {
    Statement {
        index: usize,
        total: usize,
        sql: String,
    },
    Result {
        index: usize,
        results: Vec<QueryResult>,
    },
    Error {
        index: usize,
        message: String,
        cancelled: bool,
    },
    Finished {
        elapsed_ms: f64,
        cancelled: bool,
    },
}

pub struct QueryJob {
    pub receiver: Receiver<QueryEvent>,
    cancel_flag: Arc<AtomicBool>,
    session: Arc<dyn Session>,
}

impl QueryJob {
    pub fn start(
        session: Arc<dyn Session>,
        sql: String,
        max_rows: usize,
        dialect: Dialect,
        ctx: egui::Context,
        timeout: Option<Duration>,
    ) -> Self {
        Self::start_inner(session, sql, None, max_rows, dialect, ctx, timeout)
    }

    /// Runs a single parameterized statement, used by the filtered table page.
    pub fn start_with_params(
        session: Arc<dyn Session>,
        sql: String,
        params: Vec<DbValue>,
        max_rows: usize,
        dialect: Dialect,
        ctx: egui::Context,
        timeout: Option<Duration>,
    ) -> Self {
        Self::start_inner(session, sql, Some(params), max_rows, dialect, ctx, timeout)
    }

    fn start_inner(
        session: Arc<dyn Session>,
        sql: String,
        params: Option<Vec<DbValue>>,
        max_rows: usize,
        dialect: Dialect,
        ctx: egui::Context,
        timeout: Option<Duration>,
    ) -> Self {
        let (sender, receiver) = channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let timed_out = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel_flag.clone();
        let worker_timed_out = timed_out.clone();
        let worker_session = session.clone();
        let worker_finished = finished.clone();

        if let Some(timeout) = timeout {
            let watchdog_cancel = cancel_flag.clone();
            let watchdog_timed_out = timed_out.clone();
            let watchdog_finished = finished.clone();
            let watchdog_session = session.clone();
            thread::spawn(move || {
                let deadline = Instant::now() + timeout;
                while Instant::now() < deadline {
                    if watchdog_finished.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                if !watchdog_finished.load(Ordering::Relaxed) {
                    watchdog_timed_out.store(true, Ordering::Relaxed);
                    watchdog_cancel.store(true, Ordering::Relaxed);
                    watchdog_session.interrupt();
                }
            });
        }

        thread::spawn(move || {
            let _finished = FinishedGuard(worker_finished);
            let started = Instant::now();
            let statements = split_batches(&sql, dialect);
            if statements.is_empty() {
                let _ = sender.send(QueryEvent::Error {
                    index: 0,
                    message: "没有可执行的语句".into(),
                    cancelled: false,
                });
                let _ = sender.send(QueryEvent::Finished {
                    elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                    cancelled: false,
                });
                ctx.request_repaint();
                return;
            }

            let total = statements.len();
            for (index, statement) in statements.into_iter().enumerate() {
                if worker_cancel.load(Ordering::Relaxed) {
                    let _ = sender.send(QueryEvent::Error {
                        index,
                        message: cancel_message(&worker_timed_out),
                        cancelled: true,
                    });
                    let _ = sender.send(QueryEvent::Finished {
                        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                        cancelled: true,
                    });
                    ctx.request_repaint();
                    return;
                }

                let _ = sender.send(QueryEvent::Statement {
                    index,
                    total,
                    sql: statement.clone(),
                });

                let results = match params.as_ref() {
                    Some(params) => worker_session
                        .query_params(&statement, params, max_rows)
                        .map(|result| vec![result]),
                    None => worker_session.execute_result_sets(&statement, max_rows),
                };
                match results {
                    Ok(mut results) => {
                        // Some MySQL functions (SLEEP, BENCHMARK) return a value
                        // instead of an error when KILL QUERY interrupts them.
                        // Treat any result that arrives after cancellation as
                        // cancelled so the UI does not show it as successful.
                        if worker_cancel.load(Ordering::Relaxed) {
                            let _ = sender.send(QueryEvent::Error {
                                index,
                                message: cancel_message(&worker_timed_out),
                                cancelled: true,
                            });
                            let _ = sender.send(QueryEvent::Finished {
                                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                                cancelled: true,
                            });
                            ctx.request_repaint();
                            return;
                        }
                        if results.is_empty() {
                            results.push(QueryResult::empty());
                        }
                        let _ = sender.send(QueryEvent::Result { index, results });
                    }
                    Err(error) => {
                        let cancelled = worker_cancel.load(Ordering::Relaxed);
                        let message = if cancelled {
                            cancel_message(&worker_timed_out)
                        } else {
                            format_error(&error)
                        };
                        let _ = sender.send(QueryEvent::Error {
                            index,
                            message,
                            cancelled,
                        });
                        let _ = sender.send(QueryEvent::Finished {
                            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                            cancelled,
                        });
                        ctx.request_repaint();
                        return;
                    }
                }
                ctx.request_repaint();
            }

            let _ = sender.send(QueryEvent::Finished {
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                cancelled: false,
            });
            ctx.request_repaint();
        });

        Self {
            receiver,
            cancel_flag,
            session,
        }
    }

    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        self.session.interrupt();
    }
}

struct FinishedGuard(Arc<AtomicBool>);

impl Drop for FinishedGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn cancel_message(timed_out: &AtomicBool) -> String {
    if timed_out.load(Ordering::Relaxed) {
        "查询超时（已取消）".into()
    } else {
        "已取消".into()
    }
}

fn format_error(error: &DbError) -> String {
    match error {
        DbError::Sqlite(error) => format!("SQLite: {error}"),
        DbError::Conflict(message) => format!("冲突：{message}"),
        DbError::Other(message) => message.clone(),
    }
}

#[cfg(test)]
mod tests {
    use dbcraft_core::QueryColumn;

    use super::*;

    struct SlowSession;

    impl Session for SlowSession {
        fn execute(&self, _sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
            thread::sleep(Duration::from_millis(200));
            Ok(QueryResult::empty())
        }

        fn interrupt(&self) {}
    }

    #[test]
    fn times_out_a_slow_query() {
        let job = QueryJob::start(
            Arc::new(SlowSession),
            "SELECT 1".into(),
            100,
            Dialect::Sqlite,
            egui::Context::default(),
            Some(Duration::from_millis(30)),
        );
        let mut message = None;
        while let Ok(event) = job.receiver.recv_timeout(Duration::from_secs(2)) {
            match event {
                QueryEvent::Error {
                    message: text,
                    cancelled,
                    ..
                } => {
                    assert!(cancelled);
                    message = Some(text);
                }
                QueryEvent::Finished { .. } => break,
                _ => {}
            }
        }
        assert!(
            message.as_ref().is_some_and(|message| message.contains("超时")),
            "{message:?}"
        );
    }

    struct MultiResultSetSession;

    impl Session for MultiResultSetSession {
        fn execute(&self, _sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
            panic!("multi-result batches should use execute_result_sets")
        }

        fn execute_result_sets(
            &self,
            _sql: &str,
            _max_rows: usize,
        ) -> Result<Vec<QueryResult>, DbError> {
            let set = |value: i64| QueryResult {
                columns: vec![QueryColumn {
                    name: "value".into(),
                    declared_type: Some("int".into()),
                }],
                rows: vec![vec![DbValue::Integer(value)]],
                affected_rows: None,
                elapsed: Duration::ZERO,
                truncated: false,
            };
            Ok(vec![set(1), set(2)])
        }

        fn interrupt(&self) {}
    }

    struct RecordingBatchSession;

    impl Session for RecordingBatchSession {
        fn execute(&self, _sql: &str, _max_rows: usize) -> Result<QueryResult, DbError> {
            panic!("query jobs should use execute_result_sets")
        }

        fn execute_result_sets(
            &self,
            sql: &str,
            _max_rows: usize,
        ) -> Result<Vec<QueryResult>, DbError> {
            if sql.contains("#day") {
                assert!(
                    sql.contains("CREATE TABLE #day")
                        && sql.contains("IF DATEPART")
                        && sql.contains("SELECT * FROM #day"),
                    "the whole MSSQL batch must stay together: {sql}"
                );
                assert!(!sql.contains("GO"), "GO should separate batches: {sql}");
            } else {
                assert_eq!(sql, "SELECT 1;");
            }
            Ok(vec![QueryResult::empty()])
        }

        fn interrupt(&self) {}
    }

    #[test]
    fn sends_one_mssql_batch_with_temp_table_as_one_call() {
        let sql = "CREATE TABLE #day (id int, c int);\n\
                   IF DATEPART(dd, GETDATE()) NOT IN (1, 2, 3)\n\
                       INSERT INTO #day (id, c) VALUES (1, 2);\n\
                   ELSE\n\
                       INSERT INTO #day (id, c) SELECT 1, 2;\n\
                   SELECT * FROM #day;\n\
                   GO\n\
                   SELECT 1;";
        let job = QueryJob::start(
            Arc::new(RecordingBatchSession),
            sql.into(),
            100,
            Dialect::MsSql,
            egui::Context::default(),
            None,
        );
        let mut statements = Vec::new();
        let mut finished = false;
        while let Ok(event) = job.receiver.recv_timeout(Duration::from_secs(2)) {
            match event {
                QueryEvent::Statement { sql, .. } => statements.push(sql),
                QueryEvent::Finished { cancelled, .. } => {
                    assert!(!cancelled);
                    finished = true;
                    break;
                }
                QueryEvent::Error { message, .. } => panic!("unexpected error: {message}"),
                QueryEvent::Result { .. } => {}
            }
        }
        assert!(finished);
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert!(statements[0].contains("CREATE TABLE #day"));
        assert!(statements[0].contains("SELECT * FROM #day;"));
        assert_eq!(statements[1], "SELECT 1;");
    }

    #[test]
    fn emits_every_result_set_from_one_statement() {
        let job = QueryJob::start(
            Arc::new(MultiResultSetSession),
            "SELECT 1\nSELECT 2".into(),
            100,
            Dialect::MsSql,
            egui::Context::default(),
            None,
        );
        let mut results = Vec::new();
        let mut finished = false;
        while let Ok(event) = job.receiver.recv_timeout(Duration::from_secs(2)) {
            match event {
                QueryEvent::Result {
                    index,
                    results: sets,
                } => {
                    assert_eq!(index, 0);
                    results = sets;
                }
                QueryEvent::Finished { cancelled, .. } => {
                    assert!(!cancelled);
                    finished = true;
                    break;
                }
                QueryEvent::Error { message, .. } => panic!("unexpected error: {message}"),
                QueryEvent::Statement { .. } => {}
            }
        }
        assert!(finished);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].rows, vec![vec![DbValue::Integer(1)]]);
        assert_eq!(results[1].rows, vec![vec![DbValue::Integer(2)]]);
    }
}
