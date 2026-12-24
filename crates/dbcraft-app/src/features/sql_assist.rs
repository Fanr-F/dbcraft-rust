use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use dbcraft_sql::{
    Catalog, Completion, CompletionConfig, CompletionEngine, CompletionKind, Dialect,
    expand_snippet_template, extract_completion_context, extract_signature_help,
    should_open_completion_on_input,
};
use egui_pop_editors::assist::{
    AssistProvider, CompletionItem, Hover, ItemKind, Reply, Request, Signature, SignatureHelp,
    Trigger,
};
use egui_pop_editors::buffer::{Pos, Span};

/// Completion switches shared by every open editor so saving Settings takes
/// effect on existing tabs immediately.
pub struct CompletionRuntime {
    enabled: AtomicBool,
    auto_trigger: AtomicBool,
    table_alias: AtomicBool,
    delay_ms: AtomicU32,
}

impl CompletionRuntime {
    pub fn new(
        enabled: bool,
        auto_trigger: bool,
        table_alias: bool,
        delay_ms: u32,
    ) -> Arc<Self> {
        Arc::new(Self {
            enabled: AtomicBool::new(enabled),
            auto_trigger: AtomicBool::new(auto_trigger),
            table_alias: AtomicBool::new(table_alias),
            delay_ms: AtomicU32::new(delay_ms),
        })
    }

    pub fn update(
        &self,
        enabled: bool,
        auto_trigger: bool,
        table_alias: bool,
        delay_ms: u32,
    ) {
        self.enabled.store(enabled, Ordering::Relaxed);
        self.auto_trigger.store(auto_trigger, Ordering::Relaxed);
        self.table_alias.store(table_alias, Ordering::Relaxed);
        self.delay_ms.store(delay_ms, Ordering::Relaxed);
    }

    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    fn auto_trigger(&self) -> bool {
        self.auto_trigger.load(Ordering::Relaxed)
    }

    fn table_alias(&self) -> bool {
        self.table_alias.load(Ordering::Relaxed)
    }

    fn delay_ms(&self) -> u32 {
        self.delay_ms.load(Ordering::Relaxed)
    }
}

/// Live completion catalog shared between the app and one editor.
///
/// The editor's provider keeps its own `CompletionEngine`, but reads the
/// catalog through this handle so metadata reloads, object-tree lazy loads and
/// database switches reach already-open query tabs without rebuilding the
/// editor (which would drop focus and undo history).
#[derive(Clone)]
pub struct SharedCatalog {
    state: Arc<RwLock<SharedCatalogState>>,
}

struct SharedCatalogState {
    revision: u64,
    catalog: Catalog,
}

impl SharedCatalog {
    pub fn new(catalog: Catalog) -> Self {
        Self {
            state: Arc::new(RwLock::new(SharedCatalogState {
                revision: 1,
                catalog,
            })),
        }
    }

    /// Monotonic revision bumped on every [`SharedCatalog::replace`].
    pub fn revision(&self) -> u64 {
        self.state
            .read()
            .map(|state| state.revision)
            .unwrap_or(0)
    }

    pub fn snapshot(&self) -> Catalog {
        self.state
            .read()
            .map(|state| state.catalog.clone())
            .unwrap_or_default()
    }

    /// Replaces the catalog and notifies editors on their next request.
    pub fn replace(&self, catalog: Catalog) {
        if let Ok(mut state) = self.state.write() {
            state.catalog = catalog;
            state.revision = state.revision.wrapping_add(1);
        }
    }
}

/// Bridges the dialect completion core to egui-pop-editors' LSP-like provider.
pub struct SqlAssist {
    engine: CompletionEngine,
    catalog: SharedCatalog,
    catalog_revision: u64,
    runtime: Arc<CompletionRuntime>,
}

impl SqlAssist {
    #[cfg(test)]
    pub fn new(catalog: Catalog) -> Self {
        Self::new_with_usage(catalog, BTreeMap::new(), Vec::new(), Dialect::Sqlite)
    }

    #[cfg(test)]
    pub fn new_with_usage(
        catalog: Catalog,
        usage: BTreeMap<String, u64>,
        pinned: Vec<String>,
        dialect: Dialect,
    ) -> Self {
        Self::new_with_shared_usage(SharedCatalog::new(catalog), usage, pinned, dialect)
    }

    pub fn new_with_shared_usage(
        catalog: SharedCatalog,
        usage: BTreeMap<String, u64>,
        pinned: Vec<String>,
        dialect: Dialect,
    ) -> Self {
        let mut engine = CompletionEngine::new(dialect);
        let revision = catalog.revision();
        engine.set_catalog(catalog.snapshot());
        engine.set_usage(usage);
        engine.set_pinned(pinned);
        Self {
            engine,
            catalog,
            catalog_revision: revision,
            runtime: CompletionRuntime::new(true, true, false, 0),
        }
    }

    pub fn with_runtime(mut self, runtime: Arc<CompletionRuntime>) -> Self {
        self.runtime = runtime;
        self
    }

    fn sync_catalog(&mut self) {
        let revision = self.catalog.revision();
        if revision != self.catalog_revision {
            self.engine.set_catalog(self.catalog.snapshot());
            self.catalog_revision = revision;
        }
    }
}

impl AssistProvider for SqlAssist {
    fn name(&self) -> String {
        "dbcraft-sql".into()
    }

    fn trigger_characters(&self) -> Vec<char> {
        // The reference editor asks its completion source after every input
        // and decides from `shouldOpenCompletionOnInput`; trigger every ASCII
        // word character plus punctuation that can open completion so each
        // keystroke gets a freshly ranked list.
        let mut chars: Vec<char> = (b'a'..=b'z').map(char::from).collect();
        chars.extend((b'A'..=b'Z').map(char::from));
        chars.extend(('0'..='9').collect::<Vec<_>>());
        chars.extend(['_', '$', '.', ',', ' ', '(', '=', ':', '@', '#']);
        chars
    }

    fn complete_while_typing(&self) -> bool {
        self.runtime.enabled() && self.runtime.auto_trigger()
    }

    fn filter_completions(&self, items: &[CompletionItem], prefix: &str) -> Vec<usize> {
        // The engine already applied the reference matching/ranking rules.
        // Keep that order, but prune stale items when the editor's word
        // changes (e.g. after Backspace or a context switch) before the next
        // request answers. The engine accepts prefix, segment and subsequence
        // matches, so handle all three here.
        let query: Vec<char> = prefix.trim().to_lowercase().chars().collect();
        if query.is_empty() {
            return (0..items.len()).collect();
        }
        items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                let label: Vec<char> = item.label.to_lowercase().chars().collect();
                if label.starts_with(&query) {
                    return true;
                }
                let mut position = 0usize;
                for character in &query {
                    let Some(offset) = label[position..]
                        .iter()
                        .position(|candidate| candidate == character)
                    else {
                        return false;
                    };
                    position += offset + 1;
                }
                true
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn complete(&mut self, request: &Request, reply: Reply<Vec<CompletionItem>>) {
        self.sync_catalog();
        if !self.runtime.enabled() {
            reply.deliver(Vec::new());
            return;
        }
        let explicit = matches!(request.trigger, Trigger::Explicit);
        if !self.runtime.auto_trigger() && !explicit {
            reply.deliver(Vec::new());
            return;
        }
        let text = request.state.text();
        let offset = byte_offset(&text, request.at);
        let dialect = self.engine.dialect();
        let context = extract_completion_context(&text, offset, Some(dialect));
        if context.in_literal && !context.allows_literal_completion() {
            reply.deliver(Vec::new());
            return;
        }
        if !explicit
            && self.runtime.auto_trigger()
            && !should_open_completion_on_input(
                &text,
                offset,
                true,
                Some(&context),
                Some(dialect),
            )
        {
            reply.deliver(Vec::new());
            return;
        }

        let selected_text = request.state.selected_text();
        let database_override = script_database_at(&text, offset, dialect);
        let items: Vec<CompletionItem> = self
            .engine
            .complete_with_context(
                &text,
                offset,
                &context,
                CompletionConfig {
                    table_alias: self.runtime.table_alias(),
                    database_override,
                },
            )
            .into_iter()
            .map(|completion| completion_item(&text, completion, &selected_text))
            .collect();
        let delay_ms = self.runtime.delay_ms();
        if delay_ms > 0 && !explicit {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(delay_ms as u64));
                reply.deliver(items);
            });
        } else {
            reply.deliver(items);
        }
    }

    fn hover(&mut self, request: &Request, reply: Reply<Option<Hover>>) {
        self.sync_catalog();
        let text = request.state.text();
        let Some(word) = word_at(&text, request.at) else {
            reply.deliver(None);
            return;
        };

        let catalog = self.engine.catalog();
        for table in catalog.tables.iter().chain(catalog.views.iter()) {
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

    fn signature_help(&mut self, request: &Request, reply: Reply<Option<SignatureHelp>>) {
        let text = request.state.text();
        let offset = byte_offset(&text, request.at);
        let Some(help) = extract_signature_help(&text, offset, self.engine.dialect()) else {
            reply.deliver(None);
            return;
        };
        let label = format!("{}({})", help.name, help.parameters.join(", "));
        let mut parameters: Vec<Range<usize>> = Vec::new();
        let mut cursor = help.name.len() + 1;
        for parameter in &help.parameters {
            if let Some(found) = label[cursor..].find(parameter.as_str()) {
                let start = cursor + found;
                let end = start + parameter.len();
                parameters.push(start..end);
                cursor = end;
            }
        }
        let active = help
            .active_parameter
            .min(parameters.len().saturating_sub(1));
        reply.deliver(Some(SignatureHelp {
            signatures: vec![Signature {
                label,
                parameters,
                documentation: String::new(),
            }],
            active: 0,
            parameter: active,
        }));
    }
}

/// Returns the database selected by the last completed `USE <db>` statement
/// before the cursor in the same script, so completion follows `USE ... GO`
/// batches instead of only the connection's current database.
fn script_database_at(text: &str, cursor_byte: usize, dialect: Dialect) -> Option<String> {
    let safe_cursor = cursor_byte.min(text.len());
    let cursor_chars = text
        .get(..safe_cursor)
        .unwrap_or(text)
        .chars()
        .count();
    let chars: Vec<char> = text.chars().collect();
    let mut database = None;
    for (start, end) in dbcraft_sql::split_statement_spans(text, dialect) {
        if end > cursor_chars || start >= chars.len() || end > chars.len() {
            continue;
        }
        let statement: String = chars[start..end].iter().collect();
        if let Some(selected) = parse_use_database(&statement) {
            database = Some(selected);
            continue;
        }
        // The statement splitter only breaks on `;` and `GO`; scripts also
        // separate statements with newlines, so inspect line starts too.
        for line in statement.lines() {
            if let Some(selected) = parse_use_database(line) {
                database = Some(selected);
            }
        }
    }
    database
}

fn parse_use_database(statement: &str) -> Option<String> {
    let chars: Vec<char> = statement.chars().collect();
    let mut index = 0usize;
    loop {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index + 1 < chars.len() && chars[index] == '-' && chars[index + 1] == '-' {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if index + 1 < chars.len() && chars[index] == '/' && chars[index + 1] == '*' {
            index += 2;
            while index + 1 < chars.len()
                && !(chars[index] == '*' && chars[index + 1] == '/')
            {
                index += 1;
            }
            index = (index + 2).min(chars.len());
            continue;
        }
        break;
    }
    let word_start = index;
    while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_') {
        index += 1;
    }
    let word: String = chars[word_start..index].iter().collect();
    if !word.eq_ignore_ascii_case("USE") {
        return None;
    }
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    if index >= chars.len() {
        return None;
    }
    let quote = chars[index];
    let value = if quote == '[' {
        index += 1;
        let start = index;
        while index < chars.len() && chars[index] != ']' {
            index += 1;
        }
        chars[start..index].iter().collect::<String>()
    } else if quote == '`' || quote == '"' {
        index += 1;
        let start = index;
        while index < chars.len() && chars[index] != quote {
            index += 1;
        }
        chars[start..index].iter().collect::<String>()
    } else {
        let start = index;
        while index < chars.len() && !chars[index].is_whitespace() && chars[index] != ';' {
            index += 1;
        }
        chars[start..index].iter().collect::<String>()
    };
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn completion_item(text: &str, completion: Completion, selected_text: &str) -> CompletionItem {
    let is_snippet = completion.kind == CompletionKind::Snippet;
    let (insert, snippet_fields, snippet_cursor) = if is_snippet {
        let expanded = expand_snippet_template(&completion.insert, selected_text);
        (expanded.text, expanded.fields, expanded.cursor)
    } else {
        (completion.insert.clone(), Vec::new(), None)
    };
    let mut item = CompletionItem::new(completion.label)
        .insert(insert)
        .detail(completion.detail)
        .kind(match completion.kind {
            CompletionKind::Keyword => ItemKind::Keyword,
            CompletionKind::Function => ItemKind::Function,
            CompletionKind::Type => ItemKind::Type,
            CompletionKind::Table
            | CompletionKind::View
            | CompletionKind::Procedure
            | CompletionKind::Schema
            | CompletionKind::Database => ItemKind::Module,
            CompletionKind::Column | CompletionKind::Alias | CompletionKind::Index => {
                ItemKind::Field
            }
            CompletionKind::Variable => ItemKind::Variable,
            CompletionKind::Snippet => ItemKind::Snippet,
        });
    item.replace = Some(Span::new(
        pos_for_byte_offset(text, completion.replace_start),
        pos_for_byte_offset(text, completion.replace_end),
    ));
    item.cursor = completion.cursor_offset;
    item.matches = completion.matches;
    item.snippet_id = completion.snippet_id;
    item.snippet_fields = snippet_fields;
    item.snippet_cursor = snippet_cursor;
    item.is_snippet = is_snippet;
    item
}

fn pos_for_byte_offset(text: &str, byte_offset: usize) -> Pos {
    let mut offset = byte_offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let line_start = before.rfind('\n').map(|index| index + 1).unwrap_or(0);
    let col = text[line_start..offset].chars().count();
    Pos::new(line, col)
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
    use dbcraft_sql::{ColumnInfo, SnippetInfo, TableInfo};
    use egui_pop_editors::EditorState;
    use egui_pop_editors::assist::{RequestId, reply_here};

    fn assist() -> SqlAssist {
        SqlAssist::new(Catalog {
            tables: vec![TableInfo {
                name: "users".into(),
                columns: vec![
                    ColumnInfo::new("id", "INTEGER"),
                    ColumnInfo::new("name", "TEXT"),
                ],
                ..TableInfo::default()
            }],
            ..Catalog::default()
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
    fn at_character_triggers_mssql_variable_completion() {
        let mut assist = SqlAssist::new_with_usage(
            Catalog::default(),
            BTreeMap::new(),
            Vec::new(),
            Dialect::MsSql,
        );
        assert!(assist.trigger_characters().contains(&'@'));
        assert!(assist.trigger_characters().contains(&'#'));

        let sql = "SELECT @";
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(3),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count()),
            trigger: Trigger::Character('@'),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        let items = answer.take().expect("provider must answer");
        assert!(
            items.iter().any(|item| item.label == "@@ROWCOUNT"),
            "{:?}",
            items.iter().map(|item| &item.label).collect::<Vec<_>>()
        );
    }

    #[test]
    fn completes_tables_after_from() {
        let items = completions("SELECT * FROM us", Pos::new(0, 16));
        assert!(items.iter().any(|item| item.label == "users"));
    }

    #[test]
    fn mysql_show_variables_like_completes_inside_literal() {
        let mut assist = SqlAssist::new_with_usage(
            Catalog::default(),
            BTreeMap::new(),
            Vec::new(),
            Dialect::MySql,
        );
        let sql = "SHOW VARIABLES LIKE '%buffer%'";
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(4),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count() - 1),
            trigger: Trigger::Character('r'),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        let items = answer.take().expect("provider must answer");
        assert!(
            items
                .iter()
                .any(|item| item.label == "innodb_buffer_pool_size"),
            "{:?}",
            items.iter().map(|item| &item.label).collect::<Vec<_>>()
        );
    }

    #[test]
    fn space_trigger_opens_completions_only_in_expected_contexts() {
        let sql = "SELECT * FROM ";
        let mut assist = assist();
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(1),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count()),
            trigger: Trigger::Character(' '),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        let items = answer.take().expect("provider must answer");
        assert!(items.iter().any(|item| item.label == "users"));

        let sql = "SELECT 1 ";
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(2),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count()),
            trigger: Trigger::Character(' '),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        assert!(answer.take().expect("provider must answer").is_empty());
    }

    #[test]
    fn exec_space_offers_mssql_procedures() {
        let mut assist = SqlAssist::new_with_usage(
            Catalog {
                routines: vec![dbcraft_sql::RoutineInfo {
                    database: Some("fanr".into()),
                    schema: Some("dbo".into()),
                    name: "sp_aaa".into(),
                    kind: dbcraft_sql::RoutineKind::Procedure,
                    table_valued: false,
                }],
                databases: vec!["fanr".into()],
                active_database: Some("fanr".into()),
                active_schema: Some("dbo".into()),
                ..Catalog::default()
            },
            BTreeMap::new(),
            Vec::new(),
            Dialect::MsSql,
        );
        for sql in ["EXEC ", "EXECUTE "] {
            let state = EditorState::new("test", sql);
            let request = Request {
                id: RequestId(1),
                editor: "test".into(),
                state,
                version: 0,
                at: Pos::new(0, sql.chars().count()),
                trigger: Trigger::Character(' '),
            };
            let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
            assist.complete(&request, reply);
            let items = answer.take().expect("provider must answer");
            assert!(
                items
                    .iter()
                    .any(|item| item.label == "dbo.sp_aaa" && item.kind == ItemKind::Module),
                "{sql}: {:?}",
                items.iter().map(|item| &item.label).collect::<Vec<_>>()
            );
            assert!(items.iter().all(|item| item.kind != ItemKind::Keyword));
        }
    }

    #[test]
    fn mssql_where_and_table_hint_index_complete() {
        let mut assist = SqlAssist::new_with_usage(
            Catalog {
                tables: vec![TableInfo {
                    database: Some("app".into()),
                    schema: Some("dbo".into()),
                    name: "aaa_rename".into(),
                    columns: vec![
                        ColumnInfo::new("id", "INT"),
                        ColumnInfo::new("addtime", "DATETIME"),
                        ColumnInfo::new("name", "NVARCHAR(50)"),
                    ],
                    indexes: vec![dbcraft_sql::IndexInfo::new(
                        "IX_aaa_rename_addtime",
                        vec!["addtime".into()],
                    )],
                    ..TableInfo::default()
                }],
                databases: vec!["app".into()],
                active_database: Some("app".into()),
                active_schema: Some("dbo".into()),
                ..Catalog::default()
            },
            BTreeMap::new(),
            Vec::new(),
            Dialect::MsSql,
        );
        for (sql, trigger, expected) in [
            (
                "SELECT * FROM [dbo].[aaa_rename] WHERE addtime",
                Trigger::Character('e'),
                "addtime",
            ),
            (
                "SELECT * FROM [dbo].[aaa_rename] WHERE addtime ",
                Trigger::Character(' '),
                "addtime",
            ),
            (
                "SELECT * FROM [dbo].[aaa_rename] WHERE addtime =",
                Trigger::Character('='),
                "addtime",
            ),
            (
                "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index",
                Trigger::Character('x'),
                "INDEX",
            ),
            (
                "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index=",
                Trigger::Character('='),
                "IX_aaa_rename_addtime",
            ),
            (
                "SELECT * FROM [dbo].[aaa_rename] with(NOLOCK,index=IX_",
                Trigger::Character('_'),
                "IX_aaa_rename_addtime",
            ),
            (
                "SELECT * FROM [dbo].[aaa_rename] WITH (FORCESEEK (",
                Trigger::Character('('),
                "IX_aaa_rename_addtime",
            ),
            (
                "GRANT SELECT ON OBJECT::",
                Trigger::Character(':'),
                "dbo.aaa_rename",
            ),
        ] {
            let state = EditorState::new("test", sql);
            let request = Request {
                id: RequestId(1),
                editor: "test".into(),
                state,
                version: 0,
                at: Pos::new(0, sql.chars().count()),
                trigger,
            };
            let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
            assist.complete(&request, reply);
            let items = answer.take().expect("provider must answer");
            assert!(
                items.iter().any(|item| item.label == expected),
                "{sql:?}: expected {expected}, got {:?}",
                items.iter().map(|item| &item.label).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn live_catalog_updates_reach_existing_editor() {
        let shared = SharedCatalog::new(Catalog {
            databases: vec!["app".into()],
            active_database: Some("app".into()),
            ..Catalog::default()
        });
        let mut assist = SqlAssist::new_with_shared_usage(
            shared.clone(),
            BTreeMap::new(),
            Vec::new(),
            Dialect::MsSql,
        );
        let sql = "create index ix on ";
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(1),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count()),
            trigger: Trigger::Character(' '),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        let before = answer.take().expect("provider must answer");
        assert!(
            before.iter().all(|item| !item.label.ends_with("users")),
            "{:?}",
            before.iter().map(|item| &item.label).collect::<Vec<_>>()
        );

        // Simulate the object tree / metadata refresh arriving while the tab
        // stays open.
        shared.replace(Catalog {
            tables: vec![TableInfo {
                database: Some("app".into()),
                schema: Some("dbo".into()),
                name: "users".into(),
                columns: vec![ColumnInfo::new("id", "INT")],
                ..TableInfo::default()
            }],
            databases: vec!["app".into()],
            active_database: Some("app".into()),
            active_schema: Some("dbo".into()),
            ..Catalog::default()
        });
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(2),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count()),
            trigger: Trigger::Character(' '),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        let after = answer.take().expect("provider must answer");
        assert!(
            after
                .iter()
                .any(|item| item.label.ends_with("users") && item.kind == ItemKind::Module),
            "{:?}",
            after.iter().map(|item| &item.label).collect::<Vec<_>>()
        );
    }

    #[test]
    fn script_use_database_drives_completion_after_go() {
        for sql in [
            "USE [app]\nGO\ncreate index ix on ",
            "SELECT 1\nuse app2\nGO\nSELECT ",
        ] {
            let expected = if sql.contains("app2") { "app2" } else { "app" };
            assert_eq!(
                script_database_at(sql, sql.len(), Dialect::MsSql).as_deref(),
                Some(expected),
                "{sql:?}"
            );
        }
        let sql = "SELECT 1; USE [other]\ncreate index ix on ";
        assert_eq!(
            script_database_at(sql, sql.len(), Dialect::MsSql).as_deref(),
            Some("other")
        );
        let catalog = Catalog {
            tables: vec![TableInfo {
                database: Some("app".into()),
                schema: Some("dbo".into()),
                name: "users".into(),
                columns: vec![ColumnInfo::new("id", "INT")],
                ..TableInfo::default()
            }],
            databases: vec!["master".into(), "app".into()],
            active_database: Some("master".into()),
            active_schema: Some("dbo".into()),
            ..Catalog::default()
        };
        let mut assist = SqlAssist::new_with_usage(
            catalog,
            BTreeMap::new(),
            Vec::new(),
            Dialect::MsSql,
        );
        let sql = "USE app\nGO\ncreate index ix on ";
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(1),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(2, 19),
            trigger: Trigger::Character(' '),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        let items = answer.take().expect("provider must answer");
        assert!(
            items.iter().any(|item| item.label.ends_with("users")),
            "{:?}",
            items.iter().map(|item| &item.label).collect::<Vec<_>>()
        );
    }

    #[test]
    fn snippet_requires_two_chars_and_shows_detail() {
        let mut assist = SqlAssist::new_with_usage(
            Catalog {
                snippets: vec![SnippetInfo::new("ssf", "SELECT * FROM", "SELECT * FROM ")],
                ..Catalog::default()
            },
            BTreeMap::new(),
            Vec::new(),
            Dialect::Sqlite,
        );
        let sql = "SELECT s";
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(1),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count()),
            trigger: Trigger::Character('s'),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        let items = answer.take().expect("provider must answer");
        assert!(!items.iter().any(|item| item.label == "ssf"));

        let sql = "SELECT ss";
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(2),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count()),
            trigger: Trigger::Character('s'),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        let items = answer.take().expect("provider must answer");
        let snippet = items.iter().find(|item| item.label == "ssf").unwrap();
        assert_eq!(snippet.detail, "SELECT * FROM");
        assert_eq!(snippet.insert, "SELECT * FROM ");
    }

    #[test]
    fn function_completion_inserts_parens_with_cursor_inside() {
        let mut assist = SqlAssist::new_with_usage(
            Catalog::default(),
            BTreeMap::new(),
            Vec::new(),
            Dialect::Sqlite,
        );
        let sql = "SELECT COU";
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(1),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count()),
            trigger: Trigger::Character('U'),
        };
        let (answer, reply) = reply_here::<Vec<CompletionItem>>(&request);
        assist.complete(&request, reply);
        let items = answer.take().expect("provider must answer");
        let count = items.iter().find(|item| item.label == "COUNT").unwrap();
        assert_eq!(count.insert, "COUNT()");
        assert_eq!(count.cursor, Some(6));
        assert!(count.replace.is_some());
    }

    #[test]
    fn signature_help_uses_reference_definitions() {
        let mut assist = SqlAssist::new_with_usage(
            Catalog::default(),
            BTreeMap::new(),
            Vec::new(),
            Dialect::MsSql,
        );
        let sql = "SELECT DATEADD(";
        let state = EditorState::new("test", sql);
        let request = Request {
            id: RequestId(1),
            editor: "test".into(),
            state,
            version: 0,
            at: Pos::new(0, sql.chars().count()),
            trigger: Trigger::Character('('),
        };
        let (answer, reply) = reply_here::<Option<SignatureHelp>>(&request);
        assist.signature_help(&request, reply);
        let help = answer.take().flatten().expect("signature help");
        assert_eq!(help.signatures[0].label, "DATEADD(datepart, number, date)");
        assert_eq!(help.signatures[0].parameters.len(), 3);
        assert_eq!(help.parameter, 0);
    }
}
