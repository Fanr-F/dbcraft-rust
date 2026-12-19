//! SQL syntax highlighting for the query editor and read-only previews.
//!
//! The dialect-aware lexer lives in `dbcraft-sql`; this module adapts its
//! tokens to `egui-pop-editors`'s [`Highlighter`] contract and preview
//! colours.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use dbcraft_sql::Dialect;
use dbcraft_sql::highlight::{HighlightKind, HighlightState, highlight_line};
use dbcraft_storage::ConnectionKind;
use egui_pop_editors::buffer::Buffer;
use egui_pop_editors::highlight::{Highlighter, Kind, Run, Runs};

/// Lines between saved lexer checkpoints.
const STRIDE: usize = 64;

/// At most this many lines' runs are cached.
const CACHE: usize = 4096;

/// Maps a dialect-independent SQL token class to the editor's colour kind.
pub fn egui_kind(kind: HighlightKind) -> Kind {
    match kind {
        HighlightKind::Plain | HighlightKind::Identifier => Kind::Plain,
        HighlightKind::Keyword => Kind::Keyword,
        HighlightKind::Type => Kind::Type,
        HighlightKind::Function => Kind::Function,
        HighlightKind::String => Kind::String,
        HighlightKind::Number => Kind::Number,
        HighlightKind::Constant => Kind::Constant,
        HighlightKind::Comment => Kind::Comment,
        HighlightKind::Operator => Kind::Operator,
    }
}

/// Maps a connection type to the dialect used for its query tabs.
pub fn dialect_for_connection_kind(kind: ConnectionKind) -> Dialect {
    match kind {
        ConnectionKind::Sqlite => Dialect::Sqlite,
        ConnectionKind::Mysql => Dialect::MySql,
        ConnectionKind::Mssql => Dialect::MsSql,
    }
}

/// Parses a history entry's dialect label (`SQLite`, `MySQL`, `MSSQL`, ...).
pub fn dialect_from_label(label: &str) -> Option<Dialect> {
    match label.trim().to_ascii_lowercase().as_str() {
        "sqlite" | "sqlite3" => Some(Dialect::Sqlite),
        "mysql" | "percona" => Some(Dialect::MySql),
        "mariadb" | "maria" => Some(Dialect::MariaDb),
        "mssql" | "sql server" | "sqlserver" | "t-sql" | "tsql" => Some(Dialect::MsSql),
        _ => None,
    }
}

/// History labels fall back to SQLite when empty or unknown.
pub fn dialect_for_history_label(label: &str) -> Dialect {
    dialect_from_label(label).unwrap_or(Dialect::Sqlite)
}

/// Highlights one line into editor runs, merging adjacent equal kinds.
pub fn line_runs(line: &str, state: HighlightState, dialect: Dialect) -> (Runs, HighlightState) {
    let (tokens, next) = highlight_line(line, state, dialect);
    let mut runs: Vec<Run> = Vec::with_capacity(tokens.len().max(1));
    for token in tokens {
        let kind = egui_kind(token.kind);
        if let Some(last) = runs.last_mut()
            && last.kind == kind
            && last.bytes.end == token.bytes.start
        {
            last.bytes.end = token.bytes.end;
        } else {
            runs.push(Run {
                bytes: token.bytes,
                kind,
            });
        }
    }
    if runs.is_empty() {
        runs.push(Run {
            bytes: 0..line.len(),
            kind: Kind::Plain,
        });
    }
    (Arc::from(runs), next)
}

/// Incremental SQL highlighter for one query editor (one fixed dialect).
pub struct SqlHighlighter {
    dialect: Dialect,
    /// Lexer state at the start of line `k * STRIDE`.
    checkpoints: Vec<HighlightState>,
    /// The first line whose start state is not known past `front`.
    frontier: usize,
    front: HighlightState,
    cache: HashMap<usize, Runs>,
}

impl SqlHighlighter {
    pub fn new(dialect: Dialect) -> Self {
        let start = HighlightState::default();
        Self {
            dialect,
            checkpoints: vec![start],
            frontier: 0,
            front: start,
            cache: HashMap::new(),
        }
    }

    fn advance(&mut self, buffer: &Buffer, keep: bool) {
        let (runs, next) = line_runs(buffer.line(self.frontier), self.front, self.dialect);
        if keep {
            self.cache.insert(self.frontier, runs);
        }
        self.frontier += 1;
        self.front = next;
        if self.frontier.is_multiple_of(STRIDE) && self.checkpoints.len() == self.frontier / STRIDE
        {
            self.checkpoints.push(self.front);
        }
    }

    fn again(&mut self, buffer: &Buffer, line: usize) -> Runs {
        let k = (line / STRIDE).min(self.checkpoints.len() - 1);
        let first = k * STRIDE;
        let (mut runs, mut state) =
            line_runs(buffer.line(first), self.checkpoints[k], self.dialect);
        if first >= line.saturating_sub(STRIDE) {
            self.cache.insert(first, runs.clone());
        }
        for current in first + 1..=line {
            let (line_runs, next) = line_runs(buffer.line(current), state, self.dialect);
            state = next;
            runs = line_runs;
            if current >= line.saturating_sub(STRIDE) {
                self.cache.insert(current, runs.clone());
            }
        }
        runs
    }
}

impl Highlighter for SqlHighlighter {
    fn name(&self) -> String {
        format!("dbcraft-sql: {}", self.dialect.label())
    }

    fn edited(&mut self, line: usize) {
        if line >= self.frontier {
            self.cache.retain(|&cached, _| cached < line);
            return;
        }
        let k = (line / STRIDE).min(self.checkpoints.len() - 1);
        self.checkpoints.truncate(k + 1);
        self.front = self.checkpoints[k];
        self.frontier = k * STRIDE;
        let from = self.frontier;
        self.cache.retain(|&cached, _| cached < from);
    }

    fn highlight(
        &mut self,
        buffer: &Buffer,
        lines: Range<usize>,
        budget: usize,
    ) -> Vec<Option<Runs>> {
        let count = buffer.line_count();
        let lines = lines.start.min(count)..lines.end.min(count);
        let mut left = budget;
        while self.frontier < lines.start && left > 0 {
            self.advance(buffer, false);
            left -= 1;
        }
        if self.cache.len() > CACHE {
            self.cache.retain(|line, _| lines.contains(line));
        }
        let mut out = Vec::with_capacity(lines.len());
        for index in lines.clone() {
            if let Some(runs) = self.cache.get(&index) {
                out.push(Some(runs.clone()));
            } else if index < self.frontier {
                out.push(Some(self.again(buffer, index)));
            } else if index == self.frontier && left > 0 {
                self.advance(buffer, true);
                left -= 1;
                out.push(self.cache.get(&index).cloned());
            } else {
                out.push(None);
            }
        }
        out
    }

    fn ready(&self, line: usize) -> bool {
        self.frontier >= line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::epaint::text::ByteRangeExt;

    fn kind_at(runs: &Runs, byte: usize) -> Kind {
        runs.iter()
            .find(|run| run.bytes.contains(&byte))
            .map(|run| run.kind)
            .unwrap_or(Kind::Plain)
    }

    #[test]
    fn maps_token_kinds_to_editor_kinds() {
        assert_eq!(egui_kind(HighlightKind::Plain), Kind::Plain);
        assert_eq!(egui_kind(HighlightKind::Identifier), Kind::Plain);
        assert_eq!(egui_kind(HighlightKind::Keyword), Kind::Keyword);
        assert_eq!(egui_kind(HighlightKind::Type), Kind::Type);
        assert_eq!(egui_kind(HighlightKind::Function), Kind::Function);
        assert_eq!(egui_kind(HighlightKind::String), Kind::String);
        assert_eq!(egui_kind(HighlightKind::Number), Kind::Number);
        assert_eq!(egui_kind(HighlightKind::Constant), Kind::Constant);
        assert_eq!(egui_kind(HighlightKind::Comment), Kind::Comment);
        assert_eq!(egui_kind(HighlightKind::Operator), Kind::Operator);
    }

    #[test]
    fn parses_history_labels_and_connection_kinds() {
        assert_eq!(dialect_from_label("SQLite"), Some(Dialect::Sqlite));
        assert_eq!(dialect_from_label("MySQL"), Some(Dialect::MySql));
        assert_eq!(dialect_from_label("MariaDB"), Some(Dialect::MariaDb));
        assert_eq!(dialect_from_label(" MSSQL "), Some(Dialect::MsSql));
        assert_eq!(dialect_from_label("T-SQL"), Some(Dialect::MsSql));
        assert_eq!(dialect_from_label(""), None);
        assert_eq!(dialect_for_history_label(""), Dialect::Sqlite);
        assert_eq!(dialect_for_history_label("unknown"), Dialect::Sqlite);
        assert_eq!(
            dialect_for_connection_kind(ConnectionKind::Sqlite),
            Dialect::Sqlite
        );
        assert_eq!(
            dialect_for_connection_kind(ConnectionKind::Mysql),
            Dialect::MySql
        );
        assert_eq!(
            dialect_for_connection_kind(ConnectionKind::Mssql),
            Dialect::MsSql
        );
    }

    #[test]
    fn highlights_lines_with_dialect_aware_runs() {
        let sql = "SELECT GETDATE(), CAST(x AS NVARCHAR(10)) -- note";
        let mut highlighter = SqlHighlighter::new(Dialect::MsSql);
        let buffer = Buffer::from_text(sql);
        let out = highlighter.highlight(&buffer, 0..1, 100);
        let runs = out[0].as_ref().expect("line highlighted");
        assert_eq!(kind_at(runs, 0), Kind::Keyword);
        assert_eq!(kind_at(runs, sql.find("GETDATE").unwrap()), Kind::Function);
        assert_eq!(kind_at(runs, sql.find("CAST").unwrap()), Kind::Function);
        assert_eq!(kind_at(runs, sql.find("NVARCHAR").unwrap()), Kind::Type);
        assert_eq!(kind_at(runs, sql.find("-- note").unwrap()), Kind::Comment);
        assert_eq!(kind_at(runs, sql.find('(').unwrap()), Kind::Operator);
        assert_eq!(kind_at(runs, sql.find(',').unwrap()), Kind::Operator);
        assert_eq!(highlighter.name(), "dbcraft-sql: SQL Server");
        assert!(highlighter.ready(1));
    }

    #[test]
    fn edited_rewinds_and_carries_multiline_comments() {
        let mut highlighter = SqlHighlighter::new(Dialect::MsSql);
        let original = Buffer::from_text("SELECT 1\nSELECT 2\nSELECT 3");
        let out = highlighter.highlight(&original, 0..3, 100);
        assert_eq!(kind_at(out[2].as_ref().unwrap(), 0), Kind::Keyword);

        let edited = Buffer::from_text("SELECT 1\n/* open\nSELECT 3");
        highlighter.edited(1);
        let out = highlighter.highlight(&edited, 0..3, 100);
        assert_eq!(kind_at(out[1].as_ref().unwrap(), 0), Kind::Comment);
        assert_eq!(kind_at(out[2].as_ref().unwrap(), 0), Kind::Comment);

        let closed = Buffer::from_text("SELECT 1\n/* open\nstill */ SELECT 3");
        highlighter.edited(1);
        let out = highlighter.highlight(&closed, 0..3, 100);
        let third = out[2].as_ref().unwrap();
        assert_eq!(kind_at(third, 0), Kind::Comment);
        assert_eq!(
            kind_at(third, "still */ SELECT 3".find("SELECT").unwrap()),
            Kind::Keyword
        );
    }

    #[test]
    fn far_lines_wait_for_the_budget() {
        let mut highlighter = SqlHighlighter::new(Dialect::Sqlite);
        let text = "SELECT 1;\n".repeat(1000);
        let buffer = Buffer::from_text(&text);
        let out = highlighter.highlight(&buffer, 900..910, 100);
        assert!(out.iter().all(Option::is_none));
        for _ in 0..9 {
            highlighter.highlight(&buffer, 900..910, 100);
        }
        let out = highlighter.highlight(&buffer, 900..910, 100);
        assert!(out.iter().all(Option::is_some));
    }

    #[test]
    fn preview_job_uses_the_same_colours_and_italics_as_the_editor() {
        let ctx = egui::Context::default();
        let tokens = egui_pop_editors::tokens::EditorTokens::of(&ctx);
        let sql = "SELECT GETDATE(), CAST(x AS NVARCHAR(10)), 'ok', 12.5, NULL \
                   FROM t -- tail\nWHERE id = 1;";
        let job = crate::app::sql_preview_job(
            sql,
            Dialect::MsSql,
            egui::FontId::monospace(12.0),
            &tokens,
            600.0,
            None,
        );
        assert_eq!(job.text, sql);
        let format_at = |needle: &str| {
            let offset = sql.find(needle).expect("needle in sql");
            job.sections
                .iter()
                .find(|section| section.byte_range.as_usize().contains(&offset))
                .map(|section| &section.format)
                .expect("section at offset")
        };
        assert_eq!(format_at("SELECT").color, tokens.kind(Kind::Keyword));
        assert_eq!(format_at("GETDATE").color, tokens.kind(Kind::Function));
        assert_eq!(format_at("CAST").color, tokens.kind(Kind::Function));
        assert_eq!(format_at("NVARCHAR").color, tokens.kind(Kind::Type));
        assert_eq!(format_at("'ok'").color, tokens.kind(Kind::String));
        assert_eq!(format_at("12.5").color, tokens.kind(Kind::Number));
        assert_eq!(format_at("NULL").color, tokens.kind(Kind::Constant));
        assert_eq!(format_at("-- tail").color, tokens.kind(Kind::Comment));
        assert!(format_at("-- tail").italics);
        assert_eq!(format_at("(").color, tokens.kind(Kind::Operator));
        assert_eq!(format_at(";").color, tokens.kind(Kind::Operator));

        let searched = crate::app::sql_preview_job(
            sql,
            Dialect::MsSql,
            egui::FontId::monospace(12.0),
            &tokens,
            600.0,
            Some("GETDATE"),
        );
        let offset = sql.find("GETDATE").unwrap();
        let matched = searched
            .sections
            .iter()
            .find(|section| section.byte_range.as_usize().contains(&offset))
            .expect("GETDATE section");
        assert_ne!(matched.format.background, egui::Color32::TRANSPARENT);
    }
}
