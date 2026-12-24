//! SQL file open/save, editor construction and completion catalog wiring.

use super::*;

impl DbCraftApp {
    pub(super) fn open_sql_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("SQL 文件", &["sql", "txt"])
            .set_title("打开 SQL 文件")
            .pick_file()
        {
            self.open_sql_path(path);
        }
    }

    pub(super) fn open_dropped_files(&mut self, ctx: &egui::Context) {
        let paths = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect::<Vec<_>>()
        });
        for path in paths {
            if is_sql_path(&path) {
                self.open_sql_path(path);
            }
        }
    }

    pub(super) fn open_sql_path(&mut self, path: PathBuf) {
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.file_path.as_ref() == Some(&path))
        {
            self.active_tab = Some(index);
            return;
        }

        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                self.status = format!("无法读取 {}：{error}", path.display());
                return;
            }
        };
        let connection_id = self
            .active_tab
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.connection_id)
            .or_else(|| self.connections.list().first().map(|profile| profile.id));
        let Some(connection_id) = connection_id else {
            self.status = "请先打开一个数据库".into();
            return;
        };
        let Some(index) = self.create_tab(connection_id) else {
            return;
        };

        if let Some(tab) = self.tabs.get_mut(index) {
            tab.editor.load(&text);
            tab.file_path = Some(path.clone());
            tab.title = format!("SQL {}", file_label(&path));
            tab.summary = "已打开 SQL 文件".into();
            tab.results.clear();
            tab.error = None;
        }
        self.remember_recent_file(&path);
        self.status = format!("已打开 {}", path.display());
    }

    pub(super) fn save_sql(&mut self, save_as: bool) {
        let Some(index) = self.active_tab else {
            self.status = "没有打开的查询".into();
            return;
        };
        let existing = if save_as {
            None
        } else {
            self.tabs[index].file_path.clone()
        };
        let path = match existing {
            Some(path) => path,
            None => {
                let default = self.tabs[index]
                    .file_path
                    .as_ref()
                    .map(|path| file_label(path))
                    .unwrap_or_else(|| format!("{}.sql", self.tabs[index].title.replace(' ', "_")));
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("SQL 文件", &["sql"])
                    .set_file_name(default)
                    .set_title("保存 SQL 文件")
                    .save_file()
                else {
                    return;
                };
                path
            }
        };

        let text = self.tabs[index].editor.text();
        match std::fs::write(&path, text) {
            Ok(()) => {
                let tab = &mut self.tabs[index];
                tab.editor.mark_saved();
                tab.file_path = Some(path.clone());
                tab.title = format!("SQL {}", file_label(&path));
                self.remember_recent_file(&path);
                self.status = format!("已保存 {}", path.display());
            }
            Err(error) => {
                self.status = format!("保存失败 {}：{error}", path.display());
            }
        }
    }

    pub(super) fn remember_recent_file(&mut self, path: &Path) {
        let value = path.to_string_lossy().to_string();
        self.settings.recent_sql_files.retain(|item| item != &value);
        self.settings.recent_sql_files.insert(0, value);
        self.settings.recent_sql_files.truncate(10);
        self.save_settings();
    }

    /// Builds the catalog snapshot used to seed an editor's completion
    /// provider for the given connection and optional explicit database.
    pub(super) fn completion_catalog_for(
        &self,
        connection_id: u64,
        kind: ConnectionKind,
        database: Option<&str>,
    ) -> Catalog {
        let mut catalog = self
            .metadata
            .get(&connection_id)
            .map(Metadata::catalog)
            .unwrap_or_default();
        if let Some(database) = database.map(str::trim).filter(|value| !value.is_empty()) {
            catalog.active_database = Some(database.to_string());
        }
        if catalog.active_database.is_none() {
            catalog.active_database = self
                .connections
                .get(connection_id)
                .and_then(|profile| profile.database.clone())
                .or_else(|| catalog.databases.first().cloned());
        }
        catalog.snippets = self.completion_snippets_for_kind(kind);
        catalog
    }

    pub(super) fn completion_snippets_for_kind(&self, kind: ConnectionKind) -> Vec<dbcraft_sql::SnippetInfo> {
        self.settings
            .custom_snippets
            .iter()
            .filter(|snippet| {
                snippet.enabled && snippet_dialect_matches_kind(snippet.dialect, kind)
            })
            .map(|snippet| dbcraft_sql::SnippetInfo {
                prefix: snippet.prefix.clone(),
                name: snippet.name.clone(),
                body: snippet.sql.clone(),
                scope: match snippet.dialect {
                    dbcraft_storage::SnippetDialect::All => dbcraft_sql::SnippetScope::All,
                    dbcraft_storage::SnippetDialect::MsSql => dbcraft_sql::SnippetScope::MsSql,
                    dbcraft_storage::SnippetDialect::MySql => dbcraft_sql::SnippetScope::MySql,
                    dbcraft_storage::SnippetDialect::Sqlite => dbcraft_sql::SnippetScope::Sqlite,
                },
                enabled: snippet.enabled,
                boost: dbcraft_storage::snippet_usage_boost(
                    &self.settings.snippet_usage,
                    &snippet.id,
                    now_millis(),
                ),
                id: Some(snippet.id.clone()),
            })
            .collect()
    }

    /// Pushes fresh metadata into every open editor's live completion catalog.
    pub(super) fn sync_completion_catalogs(&mut self) {
        let updates: Vec<(usize, Catalog)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                (
                    index,
                    self.completion_catalog_for(
                        tab.connection_id,
                        tab.kind,
                        tab.completion_database.as_deref(),
                    ),
                )
            })
            .collect();
        for (index, catalog) in updates {
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.completion_catalog.replace(catalog);
            }
        }
    }

    pub(super) fn make_editor(
        &self,
        editor_id: String,
        connection_id: u64,
        kind: ConnectionKind,
        dialect: Dialect,
        sql: &str,
        database: Option<&str>,
    ) -> (EditorState, SharedCatalog) {
        let usage = completion_usage(&self.history);
        let catalog = self.completion_catalog_for(connection_id, kind, database);
        let indent = " ".repeat(self.settings.editor_tab_size.clamp(1, 16) as usize);
        let shared = SharedCatalog::new(catalog);
        let editor = EditorState::new(editor_id, sql)
            .highlighter(Box::new(SqlHighlighter::new(dialect)))
            .indent_with(&indent)
            .assist(Box::new(
                SqlAssist::new_with_shared_usage(
                    shared.clone(),
                    usage,
                    self.settings.pinned_completions.clone(),
                    dialect,
                )
                .with_runtime(self.completion_runtime.clone()),
            ));
        (editor, shared)
    }

    pub(super) fn rebuild_all_editors(&mut self) {
        let snapshots: Vec<(u64, String, Selection, ConnectionKind, Dialect, Option<String>)> = self
            .tabs
            .iter()
            .map(|tab| {
                (
                    tab.id,
                    tab.editor.text(),
                    tab.editor.selection(),
                    tab.kind,
                    tab.dialect,
                    tab.completion_database.clone(),
                )
            })
            .collect();
        let rebuilt: Vec<(u64, EditorState, Selection, SharedCatalog)> = snapshots
            .into_iter()
            .map(|(id, text, selection, kind, dialect, database)| {
                let connection_id = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| tab.connection_id)
                    .unwrap_or_default();
                let (editor, catalog) = self.make_editor(
                    format!("query-{id}"),
                    connection_id,
                    kind,
                    dialect,
                    &text,
                    database.as_deref(),
                );
                let _ = editor.set_selection(selection);
                (id, editor, selection, catalog)
            })
            .collect();
        for (id, editor, selection, catalog) in rebuilt {
            if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                tab.editor = editor;
                tab.editor.set_selection(selection);
                tab.completion_catalog = catalog;
                tab.snippet_jumps.clear();
            }
        }
    }
}
