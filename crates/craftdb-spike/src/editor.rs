use std::sync::Arc;
use std::time::Instant;

use craftdb_core::{DbError, DbValue, QueryResult, Session, SqliteSession};
use craftdb_sql::{
    Catalog, ColumnInfo, CompletionEngine, CompletionKind, Dialect, TableInfo, check_statement,
    split_statements,
};
use eframe::egui;
use egui_pop_editors::assist::{
    AssistProvider, CompletionItem, Hover, ItemKind, Reply, Request, Trigger,
};
use egui_pop_editors::buffer::Pos;
use egui_pop_editors::{CodeEditor, EditorState};

const SAMPLE_SQL: &str = "-- Ctrl+Space 手动补全；输入 FROM 后可补全表名\n\
-- 输入 u. 可补全 users 的列\n\
SELECT u.id, u.name, u.email, u.amount\n\
FROM users u\n\
WHERE u.status = 'active'\n\
ORDER BY u.id\n\
LIMIT 50;\n";

pub struct EditorPane {
    state: EditorState,
    session: Arc<SqliteSession>,
    ime_test: String,
    preview: Option<Preview>,
    error: Option<String>,
    run_ms: f64,
    last_summary: String,
}

struct Preview {
    columns: Vec<String>,
    rows: Vec<Vec<DbValue>>,
    truncated: bool,
}

impl EditorPane {
    pub fn new() -> Self {
        let session =
            Arc::new(SqliteSession::open_in_memory().expect("in-memory SQLite must open"));
        setup_demo_data(&session);
        let catalog = load_catalog(&session);

        let mut engine = CompletionEngine::new(Dialect::Sqlite);
        engine.set_catalog(catalog);

        let state = EditorState::new("query-1", SAMPLE_SQL)
            .language("sql")
            .assist(Box::new(SqlAssist { engine }));

        Self {
            state,
            session,
            ime_test: String::new(),
            preview: None,
            error: None,
            run_ms: 0.0,
            last_summary: "尚未执行".into(),
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let run = ui.button("执行 (F5)").clicked()
                || ui.input(|input| input.key_pressed(egui::Key::F5));
            if run {
                self.run();
            }
            if ui.button("插入中文测试").clicked() {
                let _ = self.state.set_text(
                    None,
                    "-- 中文注释：查询活跃用户\nSELECT * FROM users LIMIT 5;",
                    "spike",
                );
            }
            ui.separator();
            ui.label("IME 测试：");
            ui.add(egui::TextEdit::singleline(&mut self.ime_test).hint_text("在这里输入中文"));
            ui.separator();
            ui.label(&self.last_summary);
        });

        ui.separator();

        let editor_height = (ui.available_height() * 0.58).clamp(220.0, 560.0);
        let _output = CodeEditor::new()
            .label("SQL 查询")
            .height(editor_height)
            .show(ui, &self.state);

        ui.separator();

        if let Some(error) = &self.error {
            ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
        }

        if let Some(preview) = &self.preview {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "{} 列 / {} 行{} / {:.1} ms",
                    preview.columns.len(),
                    preview.rows.len(),
                    if preview.truncated {
                        "（已截断）"
                    } else {
                        ""
                    },
                    self.run_ms
                ));
            });
            egui::ScrollArea::both()
                .max_height(ui.available_height())
                .show(ui, |ui| {
                    egui::Grid::new("editor-preview")
                        .striped(true)
                        .min_col_width(80.0)
                        .show(ui, |ui| {
                            for column in &preview.columns {
                                ui.strong(column);
                            }
                            ui.end_row();
                            for row in preview.rows.iter().take(50) {
                                for value in row {
                                    let text = value.display();
                                    let short: String = text.chars().take(80).collect();
                                    ui.add(
                                        egui::Label::new(short)
                                            .truncate()
                                            .sense(egui::Sense::hover()),
                                    )
                                    .on_hover_text(text);
                                }
                                ui.end_row();
                            }
                        });
                });
        } else {
            ui.label("执行上方 SQL 后，结果会显示在这里。");
        }
    }

    fn run(&mut self) {
        let sql = self.state.text();
        let statements = split_statements(&sql, Dialect::Sqlite);
        if statements.is_empty() {
            self.error = Some("没有可执行的语句".into());
            self.preview = None;
            return;
        }

        let started = Instant::now();
        let mut last_result: Option<QueryResult> = None;
        let mut executed = 0usize;
        let mut warnings = Vec::new();

        for statement in statements {
            for issue in check_statement(&statement, Dialect::Sqlite) {
                warnings.push(issue.message);
            }
            match self.session.execute(&statement, 500) {
                Ok(result) => {
                    executed += 1;
                    last_result = Some(result);
                }
                Err(error) => {
                    self.error = Some(format_db_error(&error));
                    self.preview = None;
                    self.last_summary = format!("执行失败（第 {} 条）", executed + 1);
                    self.run_ms = started.elapsed().as_secs_f64() * 1000.0;
                    return;
                }
            }
        }

        self.run_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.error = if warnings.is_empty() {
            None
        } else {
            Some(warnings.join("\n"))
        };
        self.last_summary = format!("执行 {executed} 条语句 / {:.1} ms", self.run_ms);

        self.preview = last_result.map(|result| Preview {
            columns: result
                .columns
                .into_iter()
                .map(|column| column.name)
                .collect(),
            rows: result.rows,
            truncated: result.truncated,
        });
    }
}

fn setup_demo_data(session: &SqliteSession) {
    let setup = "
        CREATE TABLE users (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            email TEXT,
            amount REAL,
            status TEXT,
            created_at TEXT
        );
        WITH RECURSIVE n(x) AS (
            SELECT 1
            UNION ALL
            SELECT x + 1 FROM n WHERE x < 10000
        )
        INSERT INTO users (id, name, email, amount, status, created_at)
        SELECT
            x,
            '用户' || x,
            'user' || x || '@example.com',
            x * 1.5,
            CASE WHEN x % 3 = 0 THEN 'active' ELSE 'paused' END,
            datetime('now')
        FROM n;
    ";
    let _ = session.with_connection(|connection| {
        connection.execute_batch(setup)?;
        Ok(())
    });
}

fn load_catalog(session: &SqliteSession) -> Catalog {
    let columns = session
        .with_connection(|connection| {
            let mut statement = connection.prepare("PRAGMA table_info(users)")?;
            let rows = statement.query_map([], |row| {
                Ok(ColumnInfo {
                    name: row.get::<_, String>(1)?,
                    data_type: row.get::<_, String>(2)?,
                })
            })?;
            let mut columns = Vec::new();
            for row in rows {
                columns.push(row?);
            }
            Ok(columns)
        })
        .unwrap_or_default();

    Catalog {
        snippets: Vec::new(),
        tables: vec![
            TableInfo {
                database: None,
                schema: None,
                name: "users".into(),
                columns,
            },
            TableInfo {
                database: None,
                schema: None,
                name: "orders".into(),
                columns: vec![
                    ColumnInfo {
                        name: "id".into(),
                        data_type: "INTEGER".into(),
                    },
                    ColumnInfo {
                        name: "user_id".into(),
                        data_type: "INTEGER".into(),
                    },
                    ColumnInfo {
                        name: "total".into(),
                        data_type: "REAL".into(),
                    },
                ],
            },
        ],
    }
}

struct SqlAssist {
    engine: CompletionEngine,
}

impl AssistProvider for SqlAssist {
    fn name(&self) -> String {
        "craftdb-sql".into()
    }

    fn trigger_characters(&self) -> Vec<char> {
        vec!['.']
    }

    fn complete(&mut self, request: &Request, reply: Reply<Vec<CompletionItem>>) {
        let text = request.state.text();
        let offset = byte_offset(&text, request.at);
        let prefix = word_before_offset(&text, offset);

        if prefix.is_empty()
            && !matches!(request.trigger, Trigger::Explicit | Trigger::Character('.'))
        {
            reply.deliver(Vec::new());
            return;
        }

        let items = self
            .engine
            .complete(&text, offset)
            .into_iter()
            .map(|completion| {
                CompletionItem::new(completion.label)
                    .insert(completion.insert)
                    .detail(completion.detail)
                    .kind(match completion.kind {
                        CompletionKind::Keyword => ItemKind::Keyword,
                        CompletionKind::Function => ItemKind::Function,
                        CompletionKind::Type => ItemKind::Type,
                        CompletionKind::Table => ItemKind::Module,
                        CompletionKind::Column => ItemKind::Field,
                        CompletionKind::Schema => ItemKind::Module,
                        CompletionKind::Snippet => ItemKind::Snippet,
                    })
            })
            .collect();
        reply.deliver(items);
    }

    fn hover(&mut self, request: &Request, reply: Reply<Option<Hover>>) {
        let text = request.state.text();
        let Some(word) = word_at(&text, request.at) else {
            reply.deliver(None);
            return;
        };

        for table in &self.engine.catalog().tables {
            if table.name.eq_ignore_ascii_case(&word) {
                let columns = table
                    .columns
                    .iter()
                    .map(|column| format!("{} {}", column.name, column.data_type))
                    .collect::<Vec<_>>()
                    .join("\n");
                reply.deliver(Some(Hover {
                    text: format!("表 {}（{} 列）\n{columns}", table.name, table.columns.len()),
                    code: None,
                    span: None,
                }));
                return;
            }
            for column in &table.columns {
                if column.name.eq_ignore_ascii_case(&word) {
                    reply.deliver(Some(Hover {
                        text: format!("{}.{} · {}", table.name, column.name, column.data_type),
                        code: None,
                        span: None,
                    }));
                    return;
                }
            }
        }

        if matches!(
            word.to_ascii_uppercase().as_str(),
            "SELECT" | "FROM" | "WHERE" | "JOIN" | "UPDATE" | "INSERT" | "DELETE"
        ) {
            reply.deliver(Some(Hover {
                text: format!("SQL 关键字 {word}"),
                code: None,
                span: None,
            }));
        } else {
            reply.deliver(None);
        }
    }
}

fn byte_offset(text: &str, position: Pos) -> usize {
    let mut offset = 0usize;
    for (index, line) in text.split('\n').enumerate() {
        if index == position.line {
            for (column, (byte, _)) in line.char_indices().enumerate() {
                if column == position.col {
                    return offset + byte;
                }
            }
            return offset + line.len();
        }
        offset += line.len() + 1;
    }
    text.len()
}

fn word_before_offset(text: &str, offset: usize) -> String {
    let before = &text[..offset.min(text.len())];
    let mut word = String::new();
    for character in before.chars().rev() {
        if character.is_alphanumeric() || character == '_' {
            word.push(character);
        } else {
            break;
        }
    }
    word.chars().rev().collect()
}

fn word_at(text: &str, position: Pos) -> Option<String> {
    let line = text.split('\n').nth(position.line)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() || position.col >= chars.len() {
        return None;
    }
    let mut start = position.col;
    let mut end = position.col;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    if start == end {
        return None;
    }
    Some(chars[start..end].iter().collect())
}

fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

fn format_db_error(error: &DbError) -> String {
    match error {
        DbError::Sqlite(error) => format!("SQLite: {error}"),
        DbError::Conflict(message) => format!("冲突：{message}"),
        DbError::Other(message) => message.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_pop_editors::assist::{RequestId, reply_here};

    fn assist() -> SqlAssist {
        let mut engine = CompletionEngine::new(Dialect::Sqlite);
        engine.set_catalog(Catalog {
            snippets: Vec::new(),
            tables: vec![TableInfo {
                database: None,
                schema: None,
                name: "users".into(),
                columns: vec![
                    ColumnInfo {
                        name: "id".into(),
                        data_type: "INTEGER".into(),
                    },
                    ColumnInfo {
                        name: "name".into(),
                        data_type: "TEXT".into(),
                    },
                ],
            }],
        });
        SqlAssist { engine }
    }

    fn request(state: &EditorState, at: Pos) -> Request {
        Request {
            id: RequestId(1),
            editor: "test".into(),
            state: state.clone(),
            version: 0,
            at,
            trigger: Trigger::Explicit,
        }
    }

    fn completions(sql: &str, at: Pos) -> Vec<CompletionItem> {
        let mut assist = assist();
        let state = EditorState::new("test", sql);
        let request = request(&state, at);
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        answer.take().expect("provider must answer")
    }

    #[test]
    fn provider_completes_tables_after_from() {
        let items = completions("SELECT * FROM us", Pos::new(0, 16));
        assert!(items.iter().any(|item| item.label == "users"));
    }

    #[test]
    fn provider_completes_columns_after_qualifier() {
        let items = completions("SELECT u. FROM users u", Pos::new(0, 9));
        assert!(items.iter().any(|item| item.label == "id"));
        assert!(items.iter().any(|item| item.label == "name"));
    }

    #[test]
    fn provider_answers_unknown_words_with_none() {
        let mut assist = assist();
        let state = EditorState::new("test", "SELECT xyz FROM users");
        let request = request(&state, Pos::new(0, 9));
        let (answer, reply) = reply_here::<Option<Hover>>(&request);
        assist.hover(&request, reply);
        assert!(answer.take().is_some_and(|hover| hover.is_none()));
    }
}
