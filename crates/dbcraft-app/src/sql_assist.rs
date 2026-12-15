use std::collections::BTreeMap;

use dbcraft_sql::{Catalog, CompletionEngine, CompletionKind, Dialect};
use egui_pop_editors::assist::{
    AssistProvider, CompletionItem, Hover, ItemKind, Reply, Request, Trigger,
};
use egui_pop_editors::buffer::Pos;

/// Bridges the dialect completion core to egui-pop-editors' LSP-like provider.
pub struct SqlAssist {
    engine: CompletionEngine,
}

impl SqlAssist {
    #[cfg(test)]
    pub fn new(catalog: Catalog) -> Self {
        Self::new_with_usage(catalog, BTreeMap::new(), Vec::new())
    }

    pub fn new_with_usage(
        catalog: Catalog,
        usage: BTreeMap<String, u64>,
        pinned: Vec<String>,
    ) -> Self {
        let mut engine = CompletionEngine::new(Dialect::Sqlite);
        engine.set_catalog(catalog);
        engine.set_usage(usage);
        engine.set_pinned(pinned);
        Self { engine }
    }
}

impl AssistProvider for SqlAssist {
    fn name(&self) -> String {
        "dbcraft-sql".into()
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

pub(crate) fn word_at(text: &str, position: Pos) -> Option<String> {
    let line = text.split('\n').nth(position.line)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() || position.col > chars.len() {
        return None;
    }
    if position.col < chars.len() && !is_word_char(chars[position.col]) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use dbcraft_sql::{ColumnInfo, TableInfo};
    use egui_pop_editors::EditorState;
    use egui_pop_editors::assist::{RequestId, reply_here};

    fn assist() -> SqlAssist {
        SqlAssist::new(Catalog {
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
        })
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
    fn completes_tables_after_from() {
        let items = completions("SELECT * FROM us", Pos::new(0, 16));
        assert!(items.iter().any(|item| item.label == "users"));
    }

    #[test]
    fn completes_columns_after_qualifier() {
        let items = completions("SELECT u. FROM users u", Pos::new(0, 9));
        assert!(items.iter().any(|item| item.label == "id"));
        assert!(items.iter().any(|item| item.label == "name"));
    }

    #[test]
    fn finds_words_with_the_cursor_after_the_word() {
        assert_eq!(word_at("SELECT users", Pos::new(0, 12)).as_deref(), Some("users"));
        assert_eq!(word_at("SELECT users", Pos::new(0, 9)).as_deref(), Some("users"));
        assert_eq!(word_at("SELECT users", Pos::new(0, 6)), None);
        assert_eq!(word_at("", Pos::new(0, 0)), None);
    }
}
