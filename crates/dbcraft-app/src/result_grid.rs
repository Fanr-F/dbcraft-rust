use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use dbcraft_core::{DbValue, QueryColumn, QueryResult};
use dbcraft_storage::ConnectionKind;
use eframe::egui;
use egui_extras::Column as TableColumn;
use egui_pop_core::theme::Tokens;
use egui_selectable_table::{
    ColumnOperations, ColumnOrdering, SelectableRow, SelectableTable, SortOrder,
};

/// One column of a server-side `ORDER BY`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortSpec {
    pub column: String,
    pub descending: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GridConfig {
    pub columns: Vec<QueryColumn>,
    server_sort: bool,
    sort_specs: Vec<(usize, bool)>,
    pending_sort: Option<(usize, bool)>,
    cell_activated: Option<(i64, usize)>,
    edit: Option<EditConfig>,
    /// Config indices of columns hidden from the grid.
    hidden: HashSet<usize>,
    /// User / auto-fit column widths keyed by config index.
    widths: HashMap<usize, f32>,
    /// Number of leading visible columns frozen while scrolling horizontally.
    frozen_columns: usize,
    column_action: Option<ColumnAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColumnAction {
    SetHidden(usize, bool),
    ShowAll,
    AutoFitAll,
    AutoFit(usize),
}

const DEFAULT_COLUMN_WIDTH: f32 = 140.0;
const MIN_COLUMN_WIDTH: f32 = 50.0;
const MAX_COLUMN_WIDTH: f32 = 520.0;
const AUTO_FIT_SAMPLE_ROWS: usize = 200;

/// Typing in one cell is coalesced into a single undo step while the user
/// keeps editing without a long pause.
const TEXT_EDIT_COALESCE: Duration = Duration::from_millis(900);

#[derive(Clone, Debug)]
struct EditConfig {
    editing: bool,
    pk_indices: Vec<usize>,
    buffers: HashMap<i64, Vec<String>>,
    dirty: HashSet<(i64, usize)>,
    undo: Vec<EditAction>,
    redo: Vec<EditAction>,
    pending_text: Option<PendingText>,
    last_edit_at: Option<Instant>,
    notice: Option<String>,
}

/// One cell value replaced by an edit. `column` is the internal column id
/// (ordinal column `0`, data columns start at `1`).
#[derive(Clone, Debug)]
struct CellChange {
    row_id: i64,
    column: usize,
    before: String,
    after: String,
}

#[derive(Clone, Debug)]
struct EditAction {
    label: String,
    changes: Vec<CellChange>,
}

#[derive(Clone, Debug)]
struct PendingText {
    row_id: i64,
    column: usize,
    before: String,
    after: String,
    updated_at: Instant,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct ColumnId(usize);

#[derive(Clone, Debug)]
pub struct EditRequest {
    pub kind: ConnectionKind,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub table: String,
    pub column: String,
    pub value: DbValue,
    pub original: DbValue,
    pub primary_key: Vec<(String, DbValue)>,
}

impl EditRequest {
    pub fn sql(&self) -> String {
        let clauses: Vec<String> = self
            .primary_key
            .iter()
            .map(|(column, _)| format!("{} = ?", quote_identifier_for(self.kind, column)))
            .collect();
        format!(
            "UPDATE {} SET {} = ? WHERE {} AND {}",
            quote_qualified_table(
                self.kind,
                self.database.as_deref(),
                self.schema.as_deref(),
                &self.table
            ),
            quote_identifier_for(self.kind, &self.column),
            clauses.join(" AND "),
            null_safe_equals(self.kind, &self.column, "?")
        )
    }

    pub fn params(&self) -> Vec<DbValue> {
        let mut params = vec![self.value.clone()];
        params.extend(self.primary_key.iter().map(|(_, value)| value.clone()));
        params.push(self.original.clone());
        if self.kind == ConnectionKind::Mssql {
            params.push(self.original.clone());
        }
        params
    }
}

fn quote_identifier_for(kind: ConnectionKind, identifier: &str) -> String {
    match kind {
        ConnectionKind::Sqlite => format!("\"{}\"", identifier.replace('"', "\"\"")),
        ConnectionKind::Mysql => format!("`{}`", identifier.replace('`', "``")),
        ConnectionKind::Mssql => format!("[{}]", identifier.replace(']', "]]")),
    }
}

fn quote_qualified_table(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
) -> String {
    let table = quote_identifier_for(kind, table);
    match kind {
        ConnectionKind::Mssql => {
            let database = database.filter(|part| !part.is_empty());
            let schema = schema.filter(|part| !part.is_empty());
            match (database, schema) {
                (Some(database), Some(schema)) => format!(
                    "{}.{}.{table}",
                    quote_identifier_for(kind, database),
                    quote_identifier_for(kind, schema)
                ),
                (Some(database), None) => {
                    format!("{}.{table}", quote_identifier_for(kind, database))
                }
                (None, Some(schema)) => {
                    format!("{}.{table}", quote_identifier_for(kind, schema))
                }
                (None, None) => table,
            }
        }
        _ => match database.filter(|database| !database.is_empty()) {
            Some(database) => format!("{}.{table}", quote_identifier_for(kind, database)),
            None => table,
        },
    }
}

fn null_safe_equals(kind: ConnectionKind, column: &str, placeholder: &str) -> String {
    let quoted = quote_identifier_for(kind, column);
    match kind {
        ConnectionKind::Sqlite => format!("{quoted} IS {placeholder}"),
        ConnectionKind::Mysql => format!("{quoted} <=> {placeholder}"),
        ConnectionKind::Mssql => {
            format!("({quoted} = {placeholder} OR ({quoted} IS NULL AND {placeholder} IS NULL))")
        }
    }
}

pub struct ResultGrid {
    table: SelectableTable<Vec<DbValue>, ColumnId, GridConfig>,
    summary: String,
    statement: String,
    has_result: bool,
    elapsed: Duration,
    affected_rows: Option<u64>,
    edit_target: Option<(String, Vec<String>)>,
    edit_kind: ConnectionKind,
    edit_database: Option<String>,
    edit_schema: Option<String>,
    editing: bool,
}

impl Default for ResultGrid {
    fn default() -> Self {
        Self {
            table: empty_table(),
            summary: String::new(),
            statement: String::new(),
            has_result: false,
            elapsed: Duration::ZERO,
            affected_rows: None,
            edit_target: None,
            edit_kind: ConnectionKind::Sqlite,
            edit_database: None,
            edit_schema: None,
            editing: false,
        }
    }
}

impl ResultGrid {
    /// Enables table editing for rows whose primary key is known.
    pub fn set_editable(
        &mut self,
        table: String,
        pk_columns: Vec<String>,
        kind: ConnectionKind,
        database: Option<String>,
        schema: Option<String>,
    ) {
        self.edit_target = Some((table, pk_columns));
        self.edit_kind = kind;
        self.edit_database = database;
        self.edit_schema = schema;
        self.editing = false;
    }

    pub fn is_editable(&self) -> bool {
        self.has_result
            && self
                .edit_target
                .as_ref()
                .is_some_and(|(_, pk)| !pk.is_empty())
    }

    pub fn editing(&self) -> bool {
        self.editing
    }

    pub fn set_editing(&mut self, editing: bool) {
        self.editing = editing;
        if self.edit_target.is_none() {
            return;
        }
        match self.table.config.edit.as_mut() {
            Some(config) => {
                config.editing = editing;
                config.dirty.clear();
                config.buffers.clear();
                config.undo.clear();
                config.redo.clear();
                config.pending_text = None;
                config.last_edit_at = None;
                config.notice = None;
            }
            None if editing => {
                let pk_indices = self
                    .edit_target
                    .as_ref()
                    .map(|(_, pk_columns)| pk_indices(&self.table.config.columns, pk_columns))
                    .unwrap_or_default();
                self.table.config.edit = Some(EditConfig {
                    editing: true,
                    pk_indices,
                    buffers: HashMap::new(),
                    dirty: HashSet::new(),
                    undo: Vec::new(),
                    redo: Vec::new(),
                    pending_text: None,
                    last_edit_at: None,
                    notice: None,
                });
            }
            None => {}
        }
    }

    pub fn pending_edits(&self) -> usize {
        self.table
            .config
            .edit
            .as_ref()
            .map(|edit| edit.dirty.len())
            .unwrap_or(0)
    }

    /// Whether auto-commit is enabled for this grid and edits have been idle
    /// for at least `idle`.
    pub fn auto_commit_ready(&self, idle: Duration) -> bool {
        let Some(edit) = self.table.config.edit.as_ref() else {
            return false;
        };
        if !edit.editing || edit.dirty.is_empty() {
            return false;
        }
        let last = edit
            .pending_text
            .as_ref()
            .map(|pending| pending.updated_at)
            .or(edit.last_edit_at);
        last.is_some_and(|time| time.elapsed() >= idle)
    }

    /// Number of cells that can still be undone. Typing that has not been
    /// flushed into an action yet counts as one step.
    pub fn undo_depth(&self) -> usize {
        self.table
            .config
            .edit
            .as_ref()
            .filter(|edit| edit.editing)
            .map(|edit| edit.undo.len() + usize::from(edit.pending_text.is_some()))
            .unwrap_or(0)
    }

    pub fn redo_depth(&self) -> usize {
        self.table
            .config
            .edit
            .as_ref()
            .filter(|edit| edit.editing)
            .map(|edit| edit.redo.len())
            .unwrap_or(0)
    }

    /// Text describing the last clipboard paste or undo/redo step.
    pub fn action_notice(&self) -> Option<&str> {
        self.table
            .config
            .edit
            .as_ref()
            .and_then(|edit| edit.notice.as_deref())
    }

    pub fn undo(&mut self) -> bool {
        let Some(action) = undo_table_edit(&mut self.table) else {
            return false;
        };
        if let Some(edit) = self.table.config.edit.as_mut() {
            edit.notice = Some(format!("已撤销：{}", action.label));
        }
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(action) = redo_table_edit(&mut self.table) else {
            return false;
        };
        if let Some(edit) = self.table.config.edit.as_mut() {
            edit.notice = Some(format!("已重做：{}", action.label));
        }
        true
    }

    pub fn set_result(&mut self, result: &QueryResult) {
        let columns = result.columns.clone();
        // Keep column visibility and widths across page reloads / reruns when
        // the same column name is still present.
        let previous: Vec<(String, bool, Option<f32>)> = self
            .table
            .config
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                (
                    column.name.clone(),
                    self.table.config.hidden.contains(&index),
                    self.table.config.widths.get(&index).copied(),
                )
            })
            .collect();
        let mut hidden = HashSet::new();
        let mut widths = HashMap::new();
        for (index, column) in columns.iter().enumerate() {
            if let Some((_, was_hidden, width)) = previous
                .iter()
                .find(|(name, _, _)| name.eq_ignore_ascii_case(&column.name))
            {
                if *was_hidden {
                    hidden.insert(index);
                }
                if let Some(width) = width {
                    widths.insert(index, *width);
                }
            }
        }
        if hidden.len() >= columns.len() {
            hidden.clear();
        }
        // ColumnId(0) is reserved for the hidden stable-order key. Real
        // columns start at 1 so the widget crate's default `sorted_by`
        // preserves the SQL result order instead of sorting by column 0.
        let mut table = SelectableTable::new(
            (0..columns.len())
                .filter(|index| !hidden.contains(index))
                .map(|index| ColumnId(index + 1))
                .collect(),
        )
        .serial_column()
        .horizontal_scroll()
        .row_height(24.0)
        .header_height(26.0);
        let edit = self.edit_target.as_ref().map(|(_, pk_columns)| EditConfig {
            editing: self.editing,
            pk_indices: pk_indices(&columns, pk_columns),
            buffers: HashMap::new(),
            dirty: HashSet::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            pending_text: None,
            last_edit_at: None,
            notice: None,
        });
        let frozen_columns = self.table.config.frozen_columns;
        table.set_config(GridConfig {
            columns: columns.clone(),
            hidden,
            widths,
            frozen_columns,
            edit,
            ..GridConfig::default()
        });
        for (ordinal, row) in result.rows.iter().enumerate() {
            let mut data = Vec::with_capacity(row.len() + 1);
            data.push(DbValue::Integer(ordinal as i64));
            data.extend(row.iter().cloned());
            table.add_unsorted_row(data);
        }
        table.recreate_rows();

        self.table = table;
        self.has_result = true;
        self.elapsed = result.elapsed;
        self.affected_rows = result.affected_rows;
        self.summary = if columns.is_empty() {
            match result.affected_rows {
                Some(affected) => format!("影响 {affected} 行"),
                None => "语句已执行".to_string(),
            }
        } else {
            format!(
                "{} 列 / {} 行{}{}",
                columns.len(),
                result.rows.len(),
                if result.truncated {
                    "（已截断）"
                } else {
                    ""
                },
                result
                    .affected_rows
                    .map(|affected| format!(" / 影响 {affected} 行"))
                    .unwrap_or_default()
            )
        };
    }

    pub fn has_result(&self) -> bool {
        self.has_result
    }

    pub fn has_columns(&self) -> bool {
        !self.table.config.columns.is_empty()
    }

    pub fn summary(&self) -> &str {
        &self.summary
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.elapsed.as_millis() as u64
    }

    pub fn affected_rows(&self) -> Option<u64> {
        self.affected_rows
    }

    /// Compact execution summary in the reference project's wording.
    pub fn meta_text(&self) -> String {
        if self.has_columns() {
            format!("{} 行 · {} ms", self.row_count(), self.elapsed_ms())
        } else {
            format!(
                "{} 行受影响 · {} ms",
                self.affected_rows.unwrap_or(0),
                self.elapsed_ms()
            )
        }
    }

    pub fn set_statement(&mut self, statement: String) {
        self.statement = statement;
    }

    pub fn statement(&self) -> &str {
        &self.statement
    }

    /// Marks header clicks as server-side sort requests and shows the current
    /// `ORDER BY` state. Used by the table-data page.
    pub fn set_server_sort(&mut self, sort: &[SortSpec]) {
        self.table.config.server_sort = true;
        self.table.config.sort_specs = sort
            .iter()
            .filter_map(|spec| {
                self.table
                    .config
                    .columns
                    .iter()
                    .position(|column| column.name.eq_ignore_ascii_case(&spec.column))
                    .map(|index| (index + 1, spec.descending))
            })
            .collect();
    }

    /// Returns `(column name, shift-click)` for the last header click.
    pub fn take_sort_request(&mut self) -> Option<(String, bool)> {
        let (column, shift) = self.table.config.pending_sort.take()?;
        let config_index = column.checked_sub(1)?;
        let name = self.table.config.columns.get(config_index)?.name.clone();
        Some((name, shift))
    }

    /// Returns the cell double-clicked since the last frame.
    pub fn take_activated_cell(&mut self) -> Option<(String, DbValue)> {
        let (row_id, column) = self.table.config.cell_activated.take()?;
        let config_index = column.checked_sub(1)?;
        let name = self.table.config.columns.get(config_index)?.name.clone();
        let value = self
            .table
            .get_all_rows()
            .get(&row_id)?
            .row_data
            .get(column)?
            .clone();
        Some((name, value))
    }

    pub fn row_count(&self) -> usize {
        self.table.total_rows()
    }

    pub fn column_names(&self) -> Vec<String> {
        self.table
            .config
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect()
    }

    pub fn rows(&self) -> Vec<Vec<DbValue>> {
        self.table
            .get_displayed_rows()
            .iter()
            .map(|row| row.row_data.iter().skip(1).cloned().collect())
            .collect()
    }

    pub fn selected_row_count(&mut self) -> usize {
        self.table.get_total_selected_rows()
    }

    /// Full rows that contain selected cells, in display order.
    #[cfg(test)]
    pub fn selected_rows(&mut self) -> Option<Vec<Vec<DbValue>>> {
        let rows = self
            .table
            .get_selected_rows()
            .iter()
            .map(|row| row.row_data.iter().skip(1).cloned().collect())
            .collect::<Vec<_>>();
        (!rows.is_empty()).then_some(rows)
    }

    /// Selected cell values limited to the columns that are actually selected,
    /// in visible column order. Used by "export selected area".
    pub fn selected_cells(&mut self) -> Option<(Vec<String>, Vec<Vec<DbValue>>)> {
        let visible = self.visible_indices();
        let selected_rows = self.table.get_selected_rows();
        if selected_rows.is_empty() {
            return None;
        }
        let mut columns = HashSet::new();
        for row in &selected_rows {
            for &column in &row.selected_columns {
                if column.0 >= 1 && !self.table.config.hidden.contains(&(column.0 - 1)) {
                    columns.insert(column.0 - 1);
                }
            }
        }
        let columns: Vec<usize> = visible
            .into_iter()
            .filter(|index| columns.contains(index))
            .collect();
        if columns.is_empty() {
            return None;
        }
        let names = columns
            .iter()
            .filter_map(|index| {
                self.table
                    .config
                    .columns
                    .get(*index)
                    .map(|column| column.name.clone())
            })
            .collect::<Vec<_>>();
        let rows = selected_rows
            .iter()
            .map(|row| {
                columns
                    .iter()
                    .map(|index| row.row_data.get(index + 1).cloned().unwrap_or(DbValue::Null))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        Some((names, rows))
    }

    /// Number of selected cells across all selected rows.
    pub fn selected_cell_count(&mut self) -> usize {
        let hidden = self.table.config.hidden.clone();
        self.table
            .get_selected_rows()
            .iter()
            .map(|row| {
                row.selected_columns
                    .iter()
                    .filter(|column| column.0 >= 1 && !hidden.contains(&(column.0 - 1)))
                    .count()
            })
            .sum()
    }

    /// Primary keys of the selected rows, for parameterized DELETE.
    pub fn selected_primary_keys(&mut self) -> Vec<Vec<(String, DbValue)>> {
        let Some((_, pk_columns)) = self.edit_target.clone() else {
            return Vec::new();
        };
        let columns = self.table.config.columns.clone();
        let rows = self.table.get_selected_rows();
        let mut result = Vec::new();
        for row in rows {
            let mut keys = Vec::new();
            let mut complete = true;
            for pk_name in &pk_columns {
                let Some(index) = columns
                    .iter()
                    .position(|column| column.name.eq_ignore_ascii_case(pk_name))
                else {
                    complete = false;
                    break;
                };
                let Some(value) = row.row_data.get(index + 1) else {
                    complete = false;
                    break;
                };
                keys.push((pk_name.clone(), value.clone()));
            }
            if complete && !keys.is_empty() {
                result.push(keys);
            }
        }
        result
    }

    /// Builds parameterized UPDATE data without clearing the edit buffers.
    ///
    /// The caller keeps the edits on screen when the transaction fails, so a
    /// conflict can be resolved and retried instead of losing typed values.
    pub fn pending_edit_requests(&self) -> Vec<EditRequest> {
        let Some((table_name, pk_columns)) = self.edit_target.clone() else {
            return Vec::new();
        };
        let Some(edit) = self.table.config.edit.as_ref() else {
            return Vec::new();
        };
        if !edit.editing {
            return Vec::new();
        }
        let columns = self.table.config.columns.clone();
        let mut pending = Vec::new();
        for &(row_id, column) in &edit.dirty {
            if let Some(text) = edit
                .buffers
                .get(&row_id)
                .and_then(|buffer| buffer.get(column))
                .cloned()
            {
                pending.push((row_id, column, text));
            }
        }

        let mut requests = Vec::new();
        for (row_id, column_index, text) in pending {
            let Some(row) = self.table.get_all_rows().get(&row_id) else {
                continue;
            };
            let Some(config_index) = column_index.checked_sub(1) else {
                continue;
            };
            let Some(column) = columns.get(config_index) else {
                continue;
            };
            let Some(original) = row.row_data.get(column_index) else {
                continue;
            };
            if matches!(original, DbValue::Blob(_)) {
                continue;
            }

            let mut primary_key = Vec::new();
            let mut missing = false;
            for pk_name in &pk_columns {
                let Some((index, _)) = columns
                    .iter()
                    .enumerate()
                    .find(|(_, candidate)| candidate.name.eq_ignore_ascii_case(pk_name))
                else {
                    missing = true;
                    break;
                };
                let Some(value) = row.row_data.get(index + 1) else {
                    missing = true;
                    break;
                };
                primary_key.push((pk_name.clone(), value.clone()));
            }
            if missing {
                continue;
            }

            requests.push(EditRequest {
                kind: self.edit_kind,
                database: self.edit_database.clone(),
                schema: self.edit_schema.clone(),
                table: table_name.clone(),
                column: column.name.clone(),
                value: parse_edit_value(&text, original),
                original: original.clone(),
                primary_key,
            });
        }

        requests
    }

    /// Clears typed edit buffers after a successful commit.
    pub fn clear_edits(&mut self) {
        if let Some(edit) = self.table.config.edit.as_mut() {
            edit.dirty.clear();
            edit.buffers.clear();
            edit.undo.clear();
            edit.redo.clear();
            edit.pending_text = None;
            edit.notice = None;
        }
    }

    /// Takes the edited cells and turns them into parameterized UPDATE data.
    #[cfg(test)]
    pub fn drain_edits(&mut self) -> Vec<EditRequest> {
        let requests = self.pending_edit_requests();
        self.clear_edits();
        requests
    }

    /// Ctrl+Z / Ctrl+Y (and Ctrl+Shift+Z) drive the grid-level undo stack.
    /// The events are consumed before the focused `TextEdit` sees them so the
    /// whole edit history stays consistent.
    fn handle_edit_shortcuts(&mut self, ui: &mut egui::Ui) {
        let editing = self
            .table
            .config
            .edit
            .as_ref()
            .is_some_and(|edit| edit.editing);
        if !editing || !self.grid_cell_focused(ui) {
            return;
        }
        let (undo, redo) = ui.input_mut(|input| {
            let mut undo = false;
            let mut redo = false;
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                if !modifiers.command || modifiers.alt {
                    return true;
                }
                match key {
                    egui::Key::Z if modifiers.shift => {
                        redo = true;
                        false
                    }
                    egui::Key::Z => {
                        undo = true;
                        false
                    }
                    egui::Key::Y => {
                        redo = true;
                        false
                    }
                    _ => true,
                }
            });
            (undo, redo)
        });
        if undo {
            self.undo();
        } else if redo {
            self.redo();
        }
    }

    /// Whether a grid cell's inline editor owns keyboard focus. Grid undo/redo
    /// shortcuts must not consume Ctrl+Z from the SQL editor or another input.
    fn grid_cell_focused(&self, ui: &egui::Ui) -> bool {
        let Some(focused) = ui.memory(|memory| memory.focused()) else {
            return false;
        };
        let columns = self.table.config.columns.len();
        self.table.get_displayed_rows().iter().any(|row| {
            (0..=columns).any(|index| {
                focused == egui::Id::unique(("dbcraft-grid-cell", row.id, ColumnId(index)))
            })
        })
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if !self.has_result {
            ui.weak("执行查询后显示结果");
            return;
        }
        if !self.has_columns() {
            ui.label(&self.summary);
            return;
        }

        self.handle_edit_shortcuts(ui);
        if self.table.config.frozen_columns == 0
            && let Ok(value) = std::env::var("DBCRAFT_FROZEN_COLUMNS")
            && let Ok(count) = value.parse::<usize>()
        {
            self.table.config.frozen_columns = count;
        }
        // Only the editable table-data page exposes the column bar; query
        // results stay clean like the reference ResultGrid.
        if self.edit_target.is_some() {
            self.show_column_bar(ui);
        }

        let visible = self.visible_indices();
        let max_frozen = visible.len().saturating_sub(1);
        if self.table.config.frozen_columns > max_frozen {
            self.table.config.frozen_columns = max_frozen;
        }
        let frozen = self.table.config.frozen_columns;
        let widths: HashMap<usize, f32> = visible
            .iter()
            .map(|&index| {
                (
                    index,
                    self.table
                        .config
                        .widths
                        .get(&index)
                        .copied()
                        .unwrap_or(DEFAULT_COLUMN_WIDTH),
                )
            })
            .collect();
        let frozen_width = if frozen == 0 {
            0.0
        } else {
            25.0 + visible[..frozen]
                .iter()
                .map(|index| widths.get(index).copied().unwrap_or(DEFAULT_COLUMN_WIDTH))
                .sum::<f32>()
        };
        self.table.set_frozen_columns(frozen);
        self.table.set_frozen_width(frozen_width);
        let tokens = Tokens::of(ui.ctx());
        let frame_width = ui.available_width();
        egui::Frame::new()
            .fill(tokens.surface.canvas)
            .stroke(egui::Stroke::new(1.0, tokens.border.default))
            .corner_radius(8)
            .inner_margin(egui::Margin::same(1))
            .show(ui, |ui| {
                ui.set_min_width((frame_width - 2.0).max(0.0));
                ui.scope(|ui| {
                    let visuals = ui.visuals_mut();
                    visuals.faint_bg_color = mix_color(
                        tokens.surface.canvas,
                        tokens.surface.panel,
                        0.45,
                    );
                    visuals.widgets.noninteractive.bg_stroke =
                        egui::Stroke::new(1.0, tokens.border.default);
                    self.table.show_ui_with(ui, |builder, columns| {
                        let mut builder = builder
                            .striped(true)
                            .resizable(true)
                            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
                        for column in columns {
                            let index = column.0.saturating_sub(1);
                            let width = widths
                                .get(&index)
                                .copied()
                                .unwrap_or(DEFAULT_COLUMN_WIDTH);
                            builder = builder.column(
                                TableColumn::initial(width)
                                    .at_least(MIN_COLUMN_WIDTH)
                                    .clip(true),
                            );
                        }
                        builder
                    });
                });
            });
        self.apply_pending_column_action(ui);
    }

    fn visible_indices(&self) -> Vec<usize> {
        (0..self.table.config.columns.len())
            .filter(|index| !self.table.config.hidden.contains(index))
            .collect()
    }

    fn editing_locked(&self) -> bool {
        self.table
            .config
            .edit
            .as_ref()
            .is_some_and(|edit| edit.editing)
    }

    pub fn hide_column(&mut self, name: &str) {
        let Some(index) = self
            .table
            .config
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
        else {
            return;
        };
        let visible = self.table.config.columns.len().saturating_sub(self.table.config.hidden.len());
        if visible <= 1 || self.table.config.hidden.contains(&index) {
            return;
        }
        self.table.config.hidden.insert(index);
        self.rebuild_visible_columns();
    }

    /// Slim toolbar above the grid: hide / show columns and fit widths.
    fn show_column_bar(&mut self, ui: &mut egui::Ui) {
        let total = self.table.config.columns.len();
        if total <= 1 {
            return;
        }
        let names: Vec<String> = self
            .table
            .config
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect();
        let hidden = self.table.config.hidden.clone();
        let locked = self.editing_locked();
        let visible = total - hidden.len();
        let mut frozen = self
            .table
            .config
            .frozen_columns
            .min(visible.saturating_sub(1));
        let mut frozen_changed = false;
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.menu_button(
                format!("列 {}/{}", total - hidden.len(), total),
                |ui| {
                    if locked {
                        ui.weak("编辑模式下不能隐藏列，请先退出编辑");
                        return;
                    }
                    if !hidden.is_empty() && ui.button("显示全部列").clicked() {
                        action = Some(ColumnAction::ShowAll);
                        ui.close();
                    }
                    ui.separator();
                    for (index, name) in names.iter().enumerate() {
                        let mut shown = !hidden.contains(&index);
                        if ui.checkbox(&mut shown, name).changed() {
                            action = Some(ColumnAction::SetHidden(index, !shown));
                            ui.close();
                        }
                    }
                },
            );
            if ui.small_button("自适应列宽").clicked() {
                action = Some(ColumnAction::AutoFitAll);
            }
            if visible > 1 {
                ui.separator();
                ui.label("固定前");
                let response = ui
                    .add(
                        egui::DragValue::new(&mut frozen)
                            .range(0..=visible.saturating_sub(1))
                            .speed(1.0),
                    )
                    .on_hover_text("冻结最左侧的 N 个可见列，横向滚动时保持不动");
                if response.changed() {
                    frozen_changed = true;
                }
                ui.weak("列");
            }
            if !hidden.is_empty() {
                ui.weak(format!("已隐藏 {} 列", hidden.len()));
            }
        });
        if frozen_changed {
            self.table.config.frozen_columns = frozen;
        }
        if let Some(action) = action {
            self.apply_column_action(ui, action);
        }
    }

    fn apply_pending_column_action(&mut self, ui: &mut egui::Ui) {
        if let Some(action) = self.table.config.column_action.take() {
            self.apply_column_action(ui, action);
        }
    }

    fn apply_column_action(&mut self, ui: &mut egui::Ui, action: ColumnAction) {
        let total = self.table.config.columns.len();
        match action {
            ColumnAction::SetHidden(index, hide) => {
                if self.editing_locked() || index >= total {
                    return;
                }
                if hide {
                    if total.saturating_sub(self.table.config.hidden.len()) <= 1 {
                        return;
                    }
                    if self.table.config.hidden.insert(index) {
                        self.rebuild_visible_columns();
                    }
                } else if self.table.config.hidden.remove(&index) {
                    self.rebuild_visible_columns();
                }
            }
            ColumnAction::ShowAll => {
                if !self.table.config.hidden.is_empty() {
                    self.table.config.hidden.clear();
                    self.rebuild_visible_columns();
                }
            }
            ColumnAction::AutoFitAll => {
                let indices = self.visible_indices();
                self.fit_widths(ui, &indices);
            }
            ColumnAction::AutoFit(index) => {
                if index < total && !self.table.config.hidden.contains(&index) {
                    self.fit_widths(ui, &[index]);
                }
            }
        }
    }

    fn fit_widths(&mut self, ui: &egui::Ui, indices: &[usize]) {
        if indices.is_empty() {
            return;
        }
        let font = egui::TextStyle::Body.resolve(ui.style());
        let sample_rows = self
            .table
            .get_displayed_rows()
            .iter()
            .take(AUTO_FIT_SAMPLE_ROWS)
            .map(|row| row.row_data.clone())
            .collect::<Vec<_>>();
        let measure = |text: &str| {
            let text: String = text.chars().take(160).collect();
            ui.ctx().fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(text, font.clone(), egui::Color32::PLACEHOLDER)
                    .size()
                    .x
            })
        };
        for &index in indices {
            let Some(column) = self.table.config.columns.get(index) else {
                continue;
            };
            let mut width = measure(&column.name);
            for row in &sample_rows {
                let text = match row.get(index + 1) {
                    Some(DbValue::Null) | None => "NULL".to_string(),
                    Some(DbValue::Blob(_)) => "<BLOB>".to_string(),
                    Some(value) => value.display(),
                };
                width = width.max(measure(&text));
            }
            self.table
                .config
                .widths
                .insert(index, (width + 22.0).clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH));
        }
    }

    /// Recreates the widget because the table crate fixes its column list at
    /// construction. Rows keep their display order through the hidden ordinal
    /// column, and edit state is remapped to the new row ids.
    fn rebuild_visible_columns(&mut self) {
        let visible = self.visible_indices();
        let column_ids = visible
            .iter()
            .map(|index| ColumnId(index + 1))
            .collect::<Vec<_>>();
        let mut rows = self
            .table
            .get_all_rows()
            .values()
            .map(|row| (row.id, row.row_data.clone()))
            .collect::<Vec<_>>();
        rows.sort_by_key(|(_, data)| match data.first() {
            Some(DbValue::Integer(ordinal)) => *ordinal,
            _ => i64::MAX,
        });
        let new_ids: HashMap<i64, i64> = rows
            .iter()
            .enumerate()
            .map(|(index, (old_id, _))| (*old_id, index as i64))
            .collect();
        let mut config = self.table.config.clone();
        config.column_action = None;
        if let Some(edit) = config.edit.as_mut() {
            let buffers = edit
                .buffers
                .iter()
                .filter_map(|(row_id, buffer)| {
                    new_ids
                        .get(row_id)
                        .map(|new_id| (*new_id, buffer.clone()))
                })
                .collect();
            edit.buffers = buffers;
            edit.dirty = edit
                .dirty
                .iter()
                .filter_map(|(row_id, column)| {
                    new_ids
                        .get(row_id)
                        .map(|new_id| (*new_id, *column))
                })
                .collect();
            for action in edit.undo.iter_mut().chain(edit.redo.iter_mut()) {
                for change in &mut action.changes {
                    if let Some(new_id) = new_ids.get(&change.row_id) {
                        change.row_id = *new_id;
                    }
                }
            }
            if let Some(pending) = edit.pending_text.as_mut()
                && let Some(new_id) = new_ids.get(&pending.row_id)
            {
                pending.row_id = *new_id;
            }
        }

        let mut table = SelectableTable::new(column_ids)
            .serial_column()
            .horizontal_scroll()
            .row_height(24.0)
            .header_height(26.0);
        table.set_config(config);
        for (_, data) in rows {
            table.add_unsorted_row(data);
        }
        table.recreate_rows();
        self.table = table;
    }

    /// Renders the grid into a fixed-height block, used when several statement
    /// results are stacked vertically.
    pub fn show_sized(&mut self, ui: &mut egui::Ui, height: f32) {
        if !self.has_result {
            ui.weak("执行查询后显示结果");
            return;
        }
        if !self.has_columns() {
            ui.label(&self.summary);
            return;
        }
        let width = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(width, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| self.show(ui),
        );
    }
}

fn mix_color(base: egui::Color32, overlay: egui::Color32, amount: f32) -> egui::Color32 {
    let mix =
        |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount.clamp(0.0, 1.0)).round() as u8;
    egui::Color32::from_rgb(
        mix(base.r(), overlay.r()),
        mix(base.g(), overlay.g()),
        mix(base.b(), overlay.b()),
    )
}

fn empty_table() -> SelectableTable<Vec<DbValue>, ColumnId, GridConfig> {
    SelectableTable::new(Vec::new())
        .serial_column()
        .horizontal_scroll()
        .row_height(24.0)
        .header_height(26.0)
}

impl ColumnOrdering<Vec<DbValue>> for ColumnId {
    fn order_by(&self, left: &Vec<DbValue>, right: &Vec<DbValue>) -> Ordering {
        // ColumnId(0) is the hidden row ordinal. Sorting by it restores the
        // SQL result order after the widget crate round-trips rows through a
        // HashMap.
        let left = left.get(self.0).unwrap_or(&DbValue::Null);
        let right = right.get(self.0).unwrap_or(&DbValue::Null);
        compare_values(left, right)
    }
}

impl ColumnOperations<Vec<DbValue>, ColumnId, GridConfig> for ColumnId {
    fn create_header(
        &self,
        ui: &mut egui::Ui,
        sort_order: Option<SortOrder>,
        table: &mut SelectableTable<Vec<DbValue>, ColumnId, GridConfig>,
    ) -> Option<egui::Response> {
        let name = self
            .0
            .checked_sub(1)
            .and_then(|index| table.config.columns.get(index))
            .map(|column| column.name.clone())
            .unwrap_or_else(|| "?".to_string());

        let index = self.0.saturating_sub(1);
        // Double-clicking the right border of a header cell auto-fits that
        // column, matching spreadsheet behavior.
        let border_double_click = {
            let rect = ui.max_rect();
            ui.input(|input| {
                input
                    .pointer
                    .button_double_clicked(egui::PointerButton::Primary)
                    && input.pointer.latest_pos().is_some_and(|pos| {
                        (pos.x - rect.right()).abs() <= 5.0
                            && pos.y >= rect.top()
                            && pos.y <= rect.bottom()
                    })
            })
        };
        if border_double_click {
            table.config.column_action = Some(ColumnAction::AutoFit(index));
        }
        if table.config.server_sort {
            let found = table
                .config
                .sort_specs
                .iter()
                .enumerate()
                .find(|(_, (index, _))| *index == self.0);
            let mut label = name;
            if let Some((position, (_, descending))) = found {
                label.push_str(if *descending { " ▼" } else { " ▲" });
                if table.config.sort_specs.len() > 1 {
                    label.push_str(&(position + 1).to_string());
                }
            }
            let active = found.is_some();
            let response = ui.selectable_label(active, label);
            let response = column_header_menu(response, index, table);
            if response.clicked() {
                let shift = ui.ctx().input(|input| input.modifiers.shift);
                table.config.pending_sort = Some((self.0, shift));
            }
            // Returning None keeps the widget crate from also sorting the
            // current page in memory; the app re-runs the query with ORDER BY.
            return None;
        }

        let arrow = match sort_order {
            Some(SortOrder::Ascending) => " ▲",
            Some(SortOrder::Descending) => " ▼",
            None => "",
        };
        let response = ui.selectable_label(sort_order.is_some(), format!("{name}{arrow}"));
        let response = column_header_menu(response, index, table);
        Some(response)
    }

    fn create_table_row(
        &self,
        ui: &mut egui::Ui,
        row: &SelectableRow<Vec<DbValue>, ColumnId>,
        _column_selected: bool,
        table: &mut SelectableTable<Vec<DbValue>, ColumnId, GridConfig>,
    ) -> egui::Response {
        let read_only = table
            .config
            .edit
            .as_ref()
            .is_some_and(|edit| edit.editing && edit.pk_indices.contains(&self.0));
        let cell_id = egui::Id::unique(("dbcraft-grid-cell", row.id, self.0));

        // A tab/newline separated clipboard payload pastes as a rectangle
        // starting at the focused cell. Plain single-cell text is left to the
        // normal `TextEdit` paste path below.
        if !read_only
            && ui.memory(|memory| memory.has_focus(cell_id))
            && let Some(text) = ui.input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::Paste(text) if is_tabular_paste(text) => Some(text.clone()),
                    _ => None,
                })
            })
        {
            ui.input_mut(|input| {
                input
                    .events
                    .retain(|event| !matches!(event, egui::Event::Paste(_)));
            });
            paste_table_text(table, row.id, self.0, &text);
        }

        if !read_only && let Some(edit) = table.config.edit.as_mut().filter(|edit| edit.editing) {
            let original = row.row_data.get(self.0).cloned().unwrap_or(DbValue::Null);
            if matches!(original, DbValue::Blob(_)) {
                return ui.add(egui::Label::new(
                    egui::RichText::new("<BLOB>").weak().italics(),
                ));
            }

            let (response, before_text, after_text) = {
                let buffer = edit.buffers.entry(row.id).or_insert_with(|| {
                    row.row_data
                        .iter()
                        .map(DbValue::display)
                        .collect::<Vec<_>>()
                });
                let Some(text) = buffer.get_mut(self.0) else {
                    return ui.label("?");
                };
                let before_text = text.clone();
                let response = ui.add(
                    egui::TextEdit::singleline(text)
                        .id(cell_id)
                        .desired_width(ui.available_width())
                        .frame(egui::Frame::NONE),
                );
                (response, before_text, text.clone())
            };
            if response.changed() {
                edit.dirty.insert((row.id, self.0));
                record_text_change(edit, row.id, self.0, before_text, after_text);
            }
            return response;
        }

        let value = row.row_data.get(self.0).unwrap_or(&DbValue::Null);
        let tokens = Tokens::of(ui.ctx());
        let declared_type = table
            .config
            .columns
            .get(self.0.saturating_sub(1))
            .and_then(|column| column.declared_type.as_deref())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let date_like = declared_type.contains("date")
            || declared_type.contains("time")
            || declared_type.contains("year");
        let numeric = matches!(value, DbValue::Integer(_) | DbValue::Real(_));
        let right_aligned = numeric || date_like;
        let response = match value {
            DbValue::Null => {
                let label = egui::Label::new(
                    egui::RichText::new("NULL")
                        .italics()
                        .color(tokens.text.muted),
                )
                .sense(egui::Sense::click());
                ui.add(label)
            }
            _ => {
                let text = value.display();
                let label = egui::Label::new(text.clone())
                    .truncate()
                    .sense(egui::Sense::click());
                let response = if right_aligned {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(label)
                    })
                    .inner
                } else {
                    ui.add(label)
                };
                if text.chars().count() > 24 {
                    response.on_hover_text(text)
                } else {
                    response
                }
            }
        };
        if response.double_clicked() {
            table.config.cell_activated = Some((row.id, self.0));
        }
        // Selecting a result cell takes keyboard ownership away from the SQL
        // editor (or any other input) so Ctrl+C copies the grid selection.
        if response.clicked() || response.drag_started() {
            ui.memory_mut(|memory| memory.stop_text_input());
        }
        response
    }

    fn column_text(&self, row: &Vec<DbValue>) -> String {
        row.get(self.0).unwrap_or(&DbValue::Null).display()
    }
}

/// Right-click actions on a column header. The action is applied after the
/// table finishes drawing, because hiding a column rebuilds the widget.
fn column_header_menu(
    response: egui::Response,
    index: usize,
    table: &mut SelectableTable<Vec<DbValue>, ColumnId, GridConfig>,
) -> egui::Response {
    response.context_menu(|ui| {
        let locked = table
            .config
            .edit
            .as_ref()
            .is_some_and(|edit| edit.editing);
        if locked {
            ui.weak("编辑模式下不能隐藏列");
            return;
        }
        let visible = table.config.columns.len() - table.config.hidden.len();
        if visible > 1 && !table.config.hidden.contains(&index)
            && ui.button("隐藏此列").clicked()
        {
            table.config.column_action = Some(ColumnAction::SetHidden(index, true));
            ui.close();
        }
        if ui.button("自适应此列宽").clicked() {
            table.config.column_action = Some(ColumnAction::AutoFit(index));
            ui.close();
        }
        if !table.config.hidden.is_empty() && ui.button("显示全部列").clicked() {
            table.config.column_action = Some(ColumnAction::ShowAll);
            ui.close();
        }
    });
    response
}

type EditableTable = SelectableTable<Vec<DbValue>, ColumnId, GridConfig>;

/// Splits clipboard text copied from Excel / a spreadsheet into rows and
/// columns. A single trailing newline (added by most clipboard sources) is
/// ignored.
fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.strip_suffix('\n').unwrap_or(&normalized);
    trimmed
        .split('\n')
        .map(|line| line.split('\t').map(str::to_string).collect())
        .collect()
}

fn is_tabular_paste(text: &str) -> bool {
    let rows = parse_tsv(text);
    rows.len() > 1 || rows.first().is_some_and(|row| row.len() > 1)
}

type RowSnapshot = (HashMap<i64, Vec<String>>, HashSet<(i64, usize)>);

fn snapshot_rows(table: &EditableTable, row_ids: &HashSet<i64>) -> RowSnapshot {
    let rows = table.get_all_rows();
    let mut texts = HashMap::new();
    let mut blobs = HashSet::new();
    for row_id in row_ids {
        let Some(row) = rows.get(row_id) else {
            continue;
        };
        texts.insert(
            *row_id,
            row.row_data.iter().map(DbValue::display).collect(),
        );
        for (index, value) in row.row_data.iter().enumerate() {
            if matches!(value, DbValue::Blob(_)) {
                blobs.insert((*row_id, index));
            }
        }
    }
    (texts, blobs)
}

/// Pastes a tab/newline separated rectangle starting at `start_column`
/// (an internal column id) on the row with `start_row_id`. Primary-key and
/// BLOB cells are skipped. Returns the number of changed cells.
fn paste_table_text(
    table: &mut EditableTable,
    start_row_id: i64,
    start_column: usize,
    text: &str,
) -> usize {
    let rows = parse_tsv(text);
    let pk_indices = {
        let Some(edit) = table.config.edit.as_mut() else {
            return 0;
        };
        if !edit.editing {
            return 0;
        }
        flush_pending_text(edit);
        edit.pk_indices.clone()
    };

    let displayed: Vec<i64> = table
        .get_displayed_rows()
        .iter()
        .map(|row| row.id)
        .collect();
    let Some(start) = displayed.iter().position(|id| *id == start_row_id) else {
        return 0;
    };
    let column_count = table.config.columns.len();
    let row_ids: HashSet<i64> = displayed.iter().copied().collect();
    let (originals, blobs) = snapshot_rows(table, &row_ids);

    let Some(edit) = table.config.edit.as_mut() else {
        return 0;
    };
    let mut changes = Vec::new();
    for (row_offset, line) in rows.iter().enumerate() {
        let Some(row_id) = displayed.get(start + row_offset).copied() else {
            break;
        };
        let Some(original) = originals.get(&row_id) else {
            continue;
        };
        edit.buffers
            .entry(row_id)
            .or_insert_with(|| original.clone());
        for (column_offset, value) in line.iter().enumerate() {
            let column = start_column + column_offset;
            if column == 0 || column > column_count || pk_indices.contains(&column) {
                continue;
            }
            if blobs.contains(&(row_id, column)) {
                continue;
            }
            let Some(previous) = edit
                .buffers
                .get(&row_id)
                .and_then(|buffer| buffer.get(column))
                .cloned()
            else {
                continue;
            };
            if previous == *value {
                continue;
            }
            if let Some(buffer) = edit.buffers.get_mut(&row_id) {
                buffer[column] = value.clone();
            }
            if original.get(column) == Some(value) {
                edit.dirty.remove(&(row_id, column));
            } else {
                edit.dirty.insert((row_id, column));
            }
            changes.push(CellChange {
                row_id,
                column,
                before: previous,
                after: value.clone(),
            });
        }
    }

    if changes.is_empty() {
        return 0;
    }
    let notice = format!("已粘贴 {} 个单元格", changes.len());
    edit.undo.push(EditAction {
        label: "粘贴".into(),
        changes,
    });
    edit.redo.clear();
    edit.last_edit_at = Some(Instant::now());
    edit.notice = Some(notice);
    edit.undo.last().map(|action| action.changes.len()).unwrap_or(0)
}

fn record_text_change(
    edit: &mut EditConfig,
    row_id: i64,
    column: usize,
    before: String,
    after: String,
) {
    let now = Instant::now();
    edit.last_edit_at = Some(now);
    let coalesce = edit.pending_text.as_ref().is_some_and(|pending| {
        pending.row_id == row_id
            && pending.column == column
            && now.duration_since(pending.updated_at) < TEXT_EDIT_COALESCE
    });
    if coalesce {
        if let Some(pending) = edit.pending_text.as_mut() {
            pending.after = after;
            pending.updated_at = now;
        }
        return;
    }
    flush_pending_text(edit);
    if before != after {
        edit.redo.clear();
        edit.pending_text = Some(PendingText {
            row_id,
            column,
            before,
            after,
            updated_at: now,
        });
    }
}

fn flush_pending_text(edit: &mut EditConfig) {
    let Some(pending) = edit.pending_text.take() else {
        return;
    };
    if pending.before == pending.after {
        return;
    }
    edit.undo.push(EditAction {
        label: "单元格编辑".into(),
        changes: vec![CellChange {
            row_id: pending.row_id,
            column: pending.column,
            before: pending.before,
            after: pending.after,
        }],
    });
    edit.redo.clear();
}

fn apply_cell_changes(table: &mut EditableTable, changes: &[CellChange], before: bool) -> usize {
    let row_ids: HashSet<i64> = changes.iter().map(|change| change.row_id).collect();
    let (originals, _) = snapshot_rows(table, &row_ids);
    let Some(edit) = table.config.edit.as_mut() else {
        return 0;
    };
    let mut applied = 0;
    for change in changes {
        let Some(original) = originals.get(&change.row_id) else {
            continue;
        };
        if change.column == 0 || change.column >= original.len() {
            continue;
        }
        let value = if before {
            change.before.clone()
        } else {
            change.after.clone()
        };
        let Some(buffer) = edit.buffers.get_mut(&change.row_id) else {
            continue;
        };
        if change.column >= buffer.len() {
            continue;
        }
        buffer[change.column] = value.clone();
        if original.get(change.column) == Some(&value) {
            edit.dirty.remove(&(change.row_id, change.column));
        } else {
            edit.dirty.insert((change.row_id, change.column));
        }
        applied += 1;
    }
    if applied > 0
        && let Some(edit) = table.config.edit.as_mut()
    {
        edit.last_edit_at = Some(Instant::now());
    }
    applied
}

fn undo_table_edit(table: &mut EditableTable) -> Option<EditAction> {
    {
        let edit = table.config.edit.as_mut()?;
        if !edit.editing {
            return None;
        }
        flush_pending_text(edit);
    }
    let action = {
        let edit = table.config.edit.as_mut()?;
        edit.undo.pop()?
    };
    apply_cell_changes(table, &action.changes, true);
    if let Some(edit) = table.config.edit.as_mut() {
        edit.redo.push(action.clone());
    }
    Some(action)
}

fn redo_table_edit(table: &mut EditableTable) -> Option<EditAction> {
    {
        let edit = table.config.edit.as_mut()?;
        if !edit.editing {
            return None;
        }
        flush_pending_text(edit);
    }
    let action = {
        let edit = table.config.edit.as_mut()?;
        edit.redo.pop()?
    };
    apply_cell_changes(table, &action.changes, false);
    if let Some(edit) = table.config.edit.as_mut() {
        edit.undo.push(action.clone());
    }
    Some(action)
}

fn pk_indices(columns: &[QueryColumn], pk_columns: &[String]) -> Vec<usize> {
    pk_columns
        .iter()
        .filter_map(|name| {
            columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(name))
                .map(|index| index + 1)
        })
        .collect()
}

fn parse_edit_value(text: &str, original: &DbValue) -> DbValue {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("NULL") {
        return DbValue::Null;
    }
    match original {
        DbValue::Integer(_) => trimmed
            .parse::<i64>()
            .map(DbValue::Integer)
            .unwrap_or_else(|_| DbValue::Text(text.to_string())),
        DbValue::Real(_) => trimmed
            .parse::<f64>()
            .map(DbValue::Real)
            .unwrap_or_else(|_| DbValue::Text(text.to_string())),
        _ => DbValue::Text(text.to_string()),
    }
}

fn compare_values(left: &DbValue, right: &DbValue) -> Ordering {
    match (left, right) {
        (DbValue::Null, DbValue::Null) => Ordering::Equal,
        (DbValue::Null, _) => Ordering::Less,
        (_, DbValue::Null) => Ordering::Greater,
        (DbValue::Integer(left), DbValue::Integer(right)) => left.cmp(right),
        (DbValue::Real(left), DbValue::Real(right)) => {
            left.partial_cmp(right).unwrap_or(Ordering::Equal)
        }
        (DbValue::Text(left), DbValue::Text(right)) => {
            left.to_lowercase().cmp(&right.to_lowercase())
        }
        (DbValue::Blob(left), DbValue::Blob(right)) => left.cmp(right),
        (left, right) => type_rank(left).cmp(&type_rank(right)),
    }
}

fn type_rank(value: &DbValue) -> u8 {
    match value {
        DbValue::Null => 0,
        DbValue::Integer(_) => 1,
        DbValue::Real(_) => 2,
        DbValue::Text(_) => 3,
        DbValue::Blob(_) => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbcraft_core::QueryColumn;

    #[test]
    fn sorts_integer_and_text_columns() {
        assert_eq!(
            compare_values(&DbValue::Integer(2), &DbValue::Integer(10)),
            Ordering::Less
        );
        assert_eq!(
            compare_values(&DbValue::Text("a".into()), &DbValue::Text("B".into())),
            Ordering::Less
        );
        assert_eq!(
            compare_values(&DbValue::Null, &DbValue::Integer(0)),
            Ordering::Less
        );
    }

    #[test]
    fn drains_edits_with_primary_key() {
        let mut grid = ResultGrid::default();
        grid.set_editable(
            "users".into(),
            vec!["id".into()],
            ConnectionKind::Sqlite,
            None,
            None,
        );
        grid.set_editing(true);
        grid.set_result(&QueryResult {
            columns: vec![
                QueryColumn {
                    name: "id".into(),
                    declared_type: Some("INTEGER".into()),
                },
                QueryColumn {
                    name: "name".into(),
                    declared_type: Some("TEXT".into()),
                },
            ],
            rows: vec![vec![DbValue::Integer(1), DbValue::Text("old".into())]],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });

        let edit = grid.table.config.edit.as_mut().unwrap();
        edit.buffers
            .entry(0)
            .or_insert_with(|| vec!["0".into(), "1".into(), "old".into()])[2] = "new".into();
        edit.dirty.insert((0, 2));

        let requests = grid.drain_edits();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].table, "users");
        assert_eq!(requests[0].column, "name");
        assert_eq!(requests[0].value, DbValue::Text("new".into()));
        assert_eq!(requests[0].original, DbValue::Text("old".into()));
        assert_eq!(
            requests[0].primary_key,
            vec![("id".to_string(), DbValue::Integer(1))]
        );
        assert_eq!(
            requests[0].params(),
            vec![
                DbValue::Text("new".into()),
                DbValue::Integer(1),
                DbValue::Text("old".into())
            ]
        );
        assert!(requests[0].sql().contains("\"name\" IS ?"));
    }

    #[test]
    fn mysql_edit_uses_backticks_and_null_safe_equals() {
        let mut grid = ResultGrid::default();
        grid.set_editable(
            "a`b".into(),
            vec!["id".into()],
            ConnectionKind::Mysql,
            Some("db`1".into()),
            None,
        );
        grid.set_editing(true);
        grid.set_result(&QueryResult {
            columns: vec![
                QueryColumn {
                    name: "id".into(),
                    declared_type: Some("BIGINT".into()),
                },
                QueryColumn {
                    name: "na`me".into(),
                    declared_type: Some("VARCHAR(50)".into()),
                },
            ],
            rows: vec![vec![DbValue::Integer(1), DbValue::Text("old".into())]],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        let edit = grid.table.config.edit.as_mut().unwrap();
        edit.buffers
            .entry(0)
            .or_insert_with(|| vec!["0".into(), "1".into(), "old".into()])[2] = "new".into();
        edit.dirty.insert((0, 2));

        let requests = grid.drain_edits();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].sql(),
            "UPDATE `db``1`.`a``b` SET `na``me` = ? WHERE `id` = ? AND `na``me` <=> ?"
        );
        assert_eq!(
            requests[0].params(),
            vec![
                DbValue::Text("new".into()),
                DbValue::Integer(1),
                DbValue::Text("old".into())
            ]
        );
    }

    #[test]
    fn mssql_edit_uses_brackets_and_null_safe_predicate() {
        let mut grid = ResultGrid::default();
        grid.set_editable(
            "users".into(),
            vec!["id".into()],
            ConnectionKind::Mssql,
            Some("dbo".into()),
            None,
        );
        grid.set_editing(true);
        grid.set_result(&QueryResult {
            columns: vec![
                QueryColumn {
                    name: "id".into(),
                    declared_type: Some("bigint".into()),
                },
                QueryColumn {
                    name: "name".into(),
                    declared_type: Some("nvarchar(100)".into()),
                },
            ],
            rows: vec![vec![DbValue::Integer(1), DbValue::Text("old".into())]],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        let edit = grid.table.config.edit.as_mut().unwrap();
        edit.buffers
            .entry(0)
            .or_insert_with(|| vec!["0".into(), "1".into(), "old".into()])[2] = "new".into();
        edit.dirty.insert((0, 2));

        let requests = grid.drain_edits();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].sql(),
            "UPDATE [dbo].[users] SET [name] = ? WHERE [id] = ? AND ([name] = ? OR ([name] IS NULL AND ? IS NULL))"
        );
        assert_eq!(
            requests[0].params(),
            vec![
                DbValue::Text("new".into()),
                DbValue::Integer(1),
                DbValue::Text("old".into()),
                DbValue::Text("old".into())
            ]
        );
    }

    #[test]
    fn selected_rows_expose_primary_keys() {
        let mut grid = ResultGrid::default();
        grid.set_editable(
            "users".into(),
            vec!["id".into()],
            ConnectionKind::Sqlite,
            None,
            None,
        );
        grid.set_result(&QueryResult {
            columns: vec![
                QueryColumn {
                    name: "id".into(),
                    declared_type: Some("INTEGER".into()),
                },
                QueryColumn {
                    name: "name".into(),
                    declared_type: Some("TEXT".into()),
                },
            ],
            rows: vec![
                vec![DbValue::Integer(1), DbValue::Text("a".into())],
                vec![DbValue::Integer(2), DbValue::Text("b".into())],
            ],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        grid.table.mark_row_as_selected(0, None);
        let keys = grid.selected_primary_keys();
        assert_eq!(keys, vec![vec![("id".to_string(), DbValue::Integer(1))]]);
    }

    #[test]
    fn edit_request_updates_a_sqlite_row() {
        use dbcraft_core::{Session, SqliteSession};

        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)",
                100,
            )
            .unwrap();
        session
            .execute("INSERT INTO users VALUES (1, 'old')", 100)
            .unwrap();
        let result = session.execute("SELECT id, name FROM users", 100).unwrap();

        let mut grid = ResultGrid::default();
        grid.set_editable(
            "users".into(),
            vec!["id".into()],
            ConnectionKind::Sqlite,
            None,
            None,
        );
        grid.set_editing(true);
        grid.set_result(&result);
        let edit = grid.table.config.edit.as_mut().unwrap();
        edit.buffers
            .entry(0)
            .or_insert_with(|| vec!["0".into(), "1".into(), "old".into()])[2] = "new".into();
        edit.dirty.insert((0, 2));

        let requests = grid.drain_edits();
        assert_eq!(requests.len(), 1);
        for request in &requests {
            session
                .execute_params(&request.sql(), &request.params())
                .unwrap();
        }

        let after = session.execute("SELECT name FROM users", 100).unwrap();
        assert_eq!(after.rows[0][0], DbValue::Text("new".into()));
    }

    #[test]
    fn optimistic_lock_rejects_a_stale_cell() {
        use dbcraft_core::{Session, SqliteSession};

        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)",
                100,
            )
            .unwrap();
        session
            .execute("INSERT INTO users VALUES (1, 'old')", 100)
            .unwrap();
        let result = session.execute("SELECT id, name FROM users", 100).unwrap();

        let mut grid = ResultGrid::default();
        grid.set_editable(
            "users".into(),
            vec!["id".into()],
            ConnectionKind::Sqlite,
            None,
            None,
        );
        grid.set_editing(true);
        grid.set_result(&result);
        let edit = grid.table.config.edit.as_mut().unwrap();
        edit.buffers
            .entry(0)
            .or_insert_with(|| vec!["0".into(), "1".into(), "old".into()])[2] = "mine".into();
        edit.dirty.insert((0, 2));
        let requests = grid.pending_edit_requests();

        session
            .execute("UPDATE users SET name = 'theirs' WHERE id = 1", 100)
            .unwrap();
        let updated = session
            .execute_params(&requests[0].sql(), &requests[0].params())
            .unwrap();
        assert_eq!(updated.affected_rows, Some(0));

        let after = session.execute("SELECT name FROM users", 100).unwrap();
        assert_eq!(after.rows[0][0], DbValue::Text("theirs".into()));
    }

    fn editable_grid() -> ResultGrid {
        let mut grid = ResultGrid::default();
        grid.set_editable(
            "users".into(),
            vec!["id".into()],
            ConnectionKind::Sqlite,
            None,
            None,
        );
        grid.set_editing(true);
        grid.set_result(&QueryResult {
            columns: vec![
                QueryColumn {
                    name: "id".into(),
                    declared_type: Some("INTEGER".into()),
                },
                QueryColumn {
                    name: "name".into(),
                    declared_type: Some("TEXT".into()),
                },
                QueryColumn {
                    name: "note".into(),
                    declared_type: Some("TEXT".into()),
                },
            ],
            rows: vec![
                vec![
                    DbValue::Integer(1),
                    DbValue::Text("name-0".into()),
                    DbValue::Text("note-0".into()),
                ],
                vec![
                    DbValue::Integer(2),
                    DbValue::Text("name-1".into()),
                    DbValue::Text("note-1".into()),
                ],
            ],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        grid
    }

    #[test]
    fn parses_excel_style_tsv() {
        assert_eq!(
            parse_tsv("a\tb\r\nc\td\r\n"),
            vec![
                vec!["a".to_string(), "b".to_string()],
                vec!["c".to_string(), "d".to_string()]
            ]
        );
        assert!(!is_tabular_paste("hello"));
        assert!(is_tabular_paste("a\tb"));
        assert!(is_tabular_paste("a\nb"));
    }

    #[test]
    fn pastes_a_tsv_rectangle_and_undoes_it() {
        let mut grid = editable_grid();
        let changed = paste_table_text(&mut grid.table, 0, 2, "a\tb\nc\td\n");
        assert_eq!(changed, 4);
        {
            let edit = grid.table.config.edit.as_ref().unwrap();
            assert_eq!(edit.buffers[&0][2], "a");
            assert_eq!(edit.buffers[&0][3], "b");
            assert_eq!(edit.buffers[&1][2], "c");
            assert_eq!(edit.buffers[&1][3], "d");
            assert_eq!(edit.dirty.len(), 4);
        }
        assert_eq!(grid.undo_depth(), 1);

        assert!(grid.undo());
        {
            let edit = grid.table.config.edit.as_ref().unwrap();
            assert_eq!(edit.buffers[&0][2], "name-0");
            assert_eq!(edit.buffers[&1][3], "note-1");
            assert!(edit.dirty.is_empty());
        }
        assert_eq!(grid.redo_depth(), 1);

        assert!(grid.redo());
        {
            let edit = grid.table.config.edit.as_ref().unwrap();
            assert_eq!(edit.buffers[&0][2], "a");
            assert_eq!(edit.buffers[&1][3], "d");
            assert_eq!(edit.dirty.len(), 4);
        }
    }

    #[test]
    fn paste_skips_primary_key_cells() {
        let mut grid = editable_grid();
        let changed = paste_table_text(&mut grid.table, 0, 1, "999\tnew-name");
        assert_eq!(changed, 1);
        let edit = grid.table.config.edit.as_ref().unwrap();
        assert_eq!(edit.buffers[&0][1], "1");
        assert_eq!(edit.buffers[&0][2], "new-name");
        assert!(!edit.dirty.contains(&(0, 1)));
        assert!(edit.dirty.contains(&(0, 2)));
    }

    #[test]
    fn coalesces_typing_into_one_undo_step() {
        let mut grid = editable_grid();
        {
            let edit = grid.table.config.edit.as_mut().unwrap();
            edit.buffers
                .entry(0)
                .or_insert_with(|| vec!["0".into(), "1".into(), "name-0".into(), "note-0".into()]);
            edit.buffers.get_mut(&0).unwrap()[2] = "n".into();
            edit.dirty.insert((0, 2));
            record_text_change(edit, 0, 2, "name-0".into(), "n".into());
            edit.buffers.get_mut(&0).unwrap()[2] = "new".into();
            record_text_change(edit, 0, 2, "n".into(), "new".into());
        }
        assert_eq!(grid.undo_depth(), 1);
        assert!(grid.undo());
        let edit = grid.table.config.edit.as_ref().unwrap();
        assert_eq!(edit.buffers[&0][2], "name-0");
        assert!(!edit.dirty.contains(&(0, 2)));
    }

    #[test]
    fn keeps_the_sql_result_order_by_default() {
        let mut grid = ResultGrid::default();
        grid.set_result(&QueryResult {
            columns: vec![QueryColumn {
                name: "id".into(),
                declared_type: Some("INTEGER".into()),
            }],
            rows: vec![
                vec![DbValue::Integer(3)],
                vec![DbValue::Integer(1)],
                vec![DbValue::Integer(2)],
            ],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        assert_eq!(
            grid.rows(),
            vec![
                vec![DbValue::Integer(3)],
                vec![DbValue::Integer(1)],
                vec![DbValue::Integer(2)]
            ]
        );
    }

    #[test]
    fn hidden_columns_survive_a_reload_by_name() {
        let mut grid = editable_grid();
        grid.table.config.hidden.insert(1);
        grid.table.config.widths.insert(2, 260.0);
        let result = QueryResult {
            columns: vec![
                QueryColumn {
                    name: "id".into(),
                    declared_type: Some("INTEGER".into()),
                },
                QueryColumn {
                    name: "name".into(),
                    declared_type: Some("TEXT".into()),
                },
                QueryColumn {
                    name: "note".into(),
                    declared_type: Some("TEXT".into()),
                },
            ],
            rows: vec![vec![
                DbValue::Integer(3),
                DbValue::Text("x".into()),
                DbValue::Text("y".into()),
            ]],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        };
        grid.set_result(&result);
        assert!(grid.table.config.hidden.contains(&1));
        assert_eq!(grid.table.config.widths.get(&2), Some(&260.0));
        assert_eq!(grid.rows()[0][1], DbValue::Text("x".into()));
    }

    #[test]
    fn rebuilding_visible_columns_keeps_rows_and_edit_buffers() {
        let mut grid = editable_grid();
        {
            let edit = grid.table.config.edit.as_mut().unwrap();
            edit.buffers
                .entry(0)
                .or_insert_with(|| vec!["0".into(), "1".into(), "name-0".into(), "note-0".into()]);
            edit.buffers.get_mut(&0).unwrap()[2] = "edited".into();
            edit.dirty.insert((0, 2));
        }
        grid.table.config.hidden.insert(2);
        grid.rebuild_visible_columns();
        assert_eq!(grid.row_count(), 2);
        assert_eq!(grid.rows()[0][0], DbValue::Integer(1));
        let edit = grid.table.config.edit.as_ref().unwrap();
        assert_eq!(edit.buffers[&0][2], "edited");
        assert!(edit.dirty.contains(&(0, 2)));
    }

    #[test]
    fn edits_sqlite_rows_by_rowid_without_primary_key() {
        use dbcraft_core::{Session, SqliteSession};

        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute("CREATE TABLE notes (title TEXT, body TEXT)", 100)
            .unwrap();
        session
            .execute("INSERT INTO notes VALUES ('a', 'old1'), ('b', 'old2')", 100)
            .unwrap();
        let result = session.execute("SELECT *, rowid FROM notes", 100).unwrap();
        assert_eq!(result.columns.last().unwrap().name, "rowid");

        let mut grid = ResultGrid::default();
        grid.set_editable(
            "notes".into(),
            vec!["rowid".into()],
            ConnectionKind::Sqlite,
            None,
            None,
        );
        grid.set_editing(true);
        grid.set_result(&result);
        grid.hide_column("rowid");
        assert!(grid.table.config.hidden.contains(&2));
        assert_eq!(grid.rows()[0].len(), 3);

        let edit = grid.table.config.edit.as_mut().unwrap();
        edit.buffers
            .entry(0)
            .or_insert_with(|| vec!["0".into(), "a".into(), "old1".into(), "1".into()])[1] =
            "a2".into();
        edit.dirty.insert((0, 1));

        let requests = grid.drain_edits();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].sql().contains("\"rowid\" = ?"));
        for request in &requests {
            session
                .execute_params(&request.sql(), &request.params())
                .unwrap();
        }
        let rows = session
            .execute("SELECT title, body FROM notes ORDER BY rowid", 100)
            .unwrap();
        assert_eq!(rows.rows[0][0], DbValue::Text("a2".into()));
        assert_eq!(rows.rows[1][0], DbValue::Text("b".into()));
        assert_eq!(rows.rows[1][1], DbValue::Text("old2".into()));
    }

    #[test]
    fn exports_only_selected_rows() {
        let mut grid = editable_grid();
        assert_eq!(grid.selected_rows(), None);
        grid.table.mark_row_as_selected(1, None);
        assert_eq!(
            grid.selected_rows(),
            Some(vec![vec![
                DbValue::Integer(2),
                DbValue::Text("name-1".into()),
                DbValue::Text("note-1".into()),
            ]])
        );
    }

    #[test]
    fn frozen_column_count_survives_a_reload() {
        let mut grid = editable_grid();
        grid.table.config.frozen_columns = 1;
        grid.set_result(&QueryResult {
            columns: vec![
                QueryColumn {
                    name: "id".into(),
                    declared_type: Some("INTEGER".into()),
                },
                QueryColumn {
                    name: "name".into(),
                    declared_type: Some("TEXT".into()),
                },
            ],
            rows: vec![vec![DbValue::Integer(1), DbValue::Text("a".into())]],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        assert_eq!(grid.table.config.frozen_columns, 1);
    }

    #[test]
    fn exports_only_selected_cell_rectangle() {
        let mut grid = editable_grid();
        assert_eq!(grid.selected_cells(), None);
        grid.table
            .mark_row_as_selected(0, Some(vec![ColumnId(2), ColumnId(3)]));
        grid.table
            .mark_row_as_selected(1, Some(vec![ColumnId(2), ColumnId(3)]));
        assert_eq!(grid.selected_cell_count(), 4);
        let (columns, rows) = grid.selected_cells().unwrap();
        assert_eq!(columns, vec!["name".to_string(), "note".to_string()]);
        assert_eq!(
            rows,
            vec![
                vec![
                    DbValue::Text("name-0".into()),
                    DbValue::Text("note-0".into()),
                ],
                vec![
                    DbValue::Text("name-1".into()),
                    DbValue::Text("note-1".into()),
                ],
            ]
        );
        // Hidden columns are excluded from the exported rectangle and count
        // even if a stale selection still references them.
        grid.hide_column("name");
        grid.table
            .mark_row_as_selected(0, Some(vec![ColumnId(2), ColumnId(3)]));
        grid.table
            .mark_row_as_selected(1, Some(vec![ColumnId(2), ColumnId(3)]));
        assert_eq!(grid.selected_cell_count(), 2);
        let (columns, rows) = grid.selected_cells().unwrap();
        assert_eq!(columns, vec!["note".to_string()]);
        assert_eq!(
            rows,
            vec![
                vec![DbValue::Text("note-0".into())],
                vec![DbValue::Text("note-1".into())],
            ]
        );
    }

    #[test]
    fn reports_column_names_and_rows() {
        let mut grid = ResultGrid::default();
        grid.set_result(&QueryResult {
            columns: vec![QueryColumn {
                name: "id".into(),
                declared_type: Some("INTEGER".into()),
            }],
            rows: vec![vec![DbValue::Integer(1)], vec![DbValue::Integer(2)]],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        assert_eq!(grid.column_names(), vec!["id".to_string()]);
        assert_eq!(
            grid.rows(),
            vec![vec![DbValue::Integer(1)], vec![DbValue::Integer(2)]]
        );
        assert_eq!(grid.row_count(), 2);
    }
}
