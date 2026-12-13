use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Instant;

use craftdb_core::{DbError, DbValue, QueryResult, Session};
use craftdb_sql::{Dialect, split_statements};

pub enum QueryEvent {
    Statement {
        index: usize,
        total: usize,
        sql: String,
    },
    Result {
        index: usize,
        result: QueryResult,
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
    ) -> Self {
        Self::start_inner(session, sql, None, max_rows, dialect, ctx)
    }

    /// Runs a single parameterized statement, used by the filtered table page.
    pub fn start_with_params(
        session: Arc<dyn Session>,
        sql: String,
        params: Vec<DbValue>,
        max_rows: usize,
        dialect: Dialect,
        ctx: egui::Context,
    ) -> Self {
        Self::start_inner(session, sql, Some(params), max_rows, dialect, ctx)
    }

    fn start_inner(
        session: Arc<dyn Session>,
        sql: String,
        params: Option<Vec<DbValue>>,
        max_rows: usize,
        dialect: Dialect,
        ctx: egui::Context,
    ) -> Self {
        let (sender, receiver) = channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel_flag.clone();
        let worker_session = session.clone();

        thread::spawn(move || {
            let started = Instant::now();
            let statements = split_statements(&sql, dialect);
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
                        message: "已取消".into(),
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

                let result = match params.as_ref() {
                    Some(params) => worker_session.query_params(&statement, params, max_rows),
                    None => worker_session.execute(&statement, max_rows),
                };
                match result {
                    Ok(result) => {
                        // Some MySQL functions (SLEEP, BENCHMARK) return a value
                        // instead of an error when KILL QUERY interrupts them.
                        // Treat any result that arrives after cancellation as
                        // cancelled so the UI does not show it as successful.
                        if worker_cancel.load(Ordering::Relaxed) {
                            let _ = sender.send(QueryEvent::Error {
                                index,
                                message: "已取消".into(),
                                cancelled: true,
                            });
                            let _ = sender.send(QueryEvent::Finished {
                                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                                cancelled: true,
                            });
                            ctx.request_repaint();
                            return;
                        }
                        let _ = sender.send(QueryEvent::Result { index, result });
                    }
                    Err(error) => {
                        let cancelled = worker_cancel.load(Ordering::Relaxed);
                        let message = if cancelled {
                            "已取消".to_string()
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

fn format_error(error: &DbError) -> String {
    match error {
        DbError::Sqlite(error) => format!("SQLite: {error}"),
        DbError::Conflict(message) => format!("冲突：{message}"),
        DbError::Other(message) => message.clone(),
    }
}
