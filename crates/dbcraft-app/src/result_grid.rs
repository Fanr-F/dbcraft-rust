use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{Duration, Instant};

use dbcraft_core::{DbValue, QueryColumn, QueryResult};
use dbcraft_storage::{ConnectionKind, GridLayoutSettings};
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
    /// One-shot copy toast queued by a cell context-menu action.
    copy_notice: Option<String>,
    /// Set by the cell context menu when the user asks to export the selection.
    export_requested: bool,
    /// Unique ResultGrid id, used to scope cell widget ids across grids.
    grid_id: u64,
    /// Columns rendered with a required ` *` suffix in the header.
    required_columns: HashSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColumnAction {
    SetHidden(usize, bool),
    ShowAll,
    AutoFit(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutPanelAction {
    SetPinned(usize),
    SetHidden(usize, bool),
    Reset,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TypedEditorKind {
    Text,
    Number,
    Date,
    Boolean,
    Textarea,
    Enum(Vec<String>),
}

fn parse_enum_values(declared_type: &str) -> Vec<String> {
    let trimmed = declared_type.trim();
    let lowercase = trimmed.to_ascii_lowercase();
    if !lowercase.starts_with("enum(") || !trimmed.ends_with(')') {
        return Vec::new();
    }
    let inner = &trimmed[5..trimmed.len() - 1];
    let mut values = Vec::new();
    let chars: Vec<char> = inner.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        let mut value = String::new();
        if chars[index] == '\'' || chars[index] == '"' {
            let quote = chars[index];
            index += 1;
            while index < chars.len() {
                if chars[index] == quote {
                    if chars.get(index + 1) == Some(&quote) {
                        value.push(quote);
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                value.push(chars[index]);
                index += 1;
            }
            while index < chars.len() && chars[index] != ',' {
                index += 1;
            }
        } else {
            while index < chars.len() && chars[index] != ',' {
                value.push(chars[index]);
                index += 1;
            }
            value = value.trim().to_string();
        }
        if index < chars.len() && chars[index] == ',' {
            index += 1;
        }
        if !value.is_empty() {
            values.push(value);
        }
    }
    values
}

fn typed_editor_kind(declared_type: Option<&str>) -> TypedEditorKind {
    let raw = declared_type.unwrap_or_default().trim();
    let lowered = raw.to_ascii_lowercase();
    if lowered.is_empty() {
        return TypedEditorKind::Text;
    }
    if lowered.starts_with("enum(") {
        let options = parse_enum_values(raw);
        if !options.is_empty() {
            return TypedEditorKind::Enum(options);
        }
        return TypedEditorKind::Text;
    }
    if lowered.contains("bit") || lowered.contains("bool") {
        return TypedEditorKind::Boolean;
    }
    if [
        "int", "numeric", "decimal", "number", "real", "float", "double", "money", "serial",
    ]
    .iter()
    .any(|word| lowered.contains(word))
    {
        return TypedEditorKind::Number;
    }
    if !lowered.contains("datetime")
        && !lowered.contains("timestamp")
        && type_has_word(&lowered, "date")
    {
        return TypedEditorKind::Date;
    }
    if ["text", "blob", "json", "clob"]
        .iter()
        .any(|word| lowered.contains(word))
    {
        return TypedEditorKind::Textarea;
    }
    TypedEditorKind::Text
}

fn type_has_word(lowered_type: &str, word: &str) -> bool {
    lowered_type
        .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .any(|part| part == word)
}

const DEFAULT_COLUMN_MIN_WIDTH: f32 = 120.0;
const DEFAULT_COLUMN_MAX_WIDTH: f32 = 360.0;
const AUTO_FIT_MIN_WIDTH: f32 = 60.0;
const AUTO_FIT_MAX_WIDTH: f32 = 1800.0;
const DEFAULT_COLUMN_WIDTH: f32 = DEFAULT_COLUMN_MIN_WIDTH;
const MIN_COLUMN_WIDTH: f32 = AUTO_FIT_MIN_WIDTH;
const AUTO_FIT_SAMPLE_ROWS: usize = 50;
const MAX_LAYOUT_PINNED_COLUMNS: usize = 5;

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
    invalid: HashMap<(i64, usize), String>,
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

static NEXT_GRID_ID: AtomicU64 = AtomicU64::new(1);

fn active_grid_key() -> egui::Id {
    egui::Id::unique("dbcraft-active-result-grid")
}

pub struct ResultGrid {
    id: u64,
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
    copy_toast: Option<(String, Instant)>,
    export_requested: bool,
    delete_requested: bool,
    layout_key: Option<String>,
    layout_dirty: bool,
    layout_revision: u64,
    required_columns: HashSet<String>,
}

impl Default for ResultGrid {
    fn default() -> Self {
        Self {
            id: NEXT_GRID_ID.fetch_add(1, AtomicOrdering::Relaxed),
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
            copy_toast: None,
            export_requested: false,
            delete_requested: false,
            layout_key: None,
            layout_dirty: false,
            layout_revision: 0,
            required_columns: HashSet::new(),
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

    pub fn set_required_columns(&mut self, columns: Vec<String>) {
        self.required_columns = columns
            .into_iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
    }

    pub fn set_layout_key(&mut self, key: Option<String>) {
        self.layout_key = key;
        self.layout_dirty = false;
    }

    pub fn apply_layout(&mut self, layout: &GridLayoutSettings) {
        let columns = self.table.config.columns.clone();
        if columns.is_empty() {
            return;
        }
        let mut hidden = HashSet::new();
        for name in &layout.hidden {
            if let Some(index) = columns
                .iter()
                .position(|column| column.name == *name)
            {
                hidden.insert(index);
            }
        }
        if hidden.len() >= columns.len() {
            hidden.clear();
        }
        let mut widths = HashMap::new();
        for (index, column) in columns.iter().enumerate() {
            if let Some(width) = layout.widths.get(&column.name) {
                widths.insert(index, clamp_auto_fit_width(*width));
            }
        }
        let previous_hidden = self.table.config.hidden.clone();
        self.table.config.hidden = hidden;
        self.table.config.widths = widths;
        let visible_count = columns.len().saturating_sub(self.table.config.hidden.len());
        self.table.config.frozen_columns = layout
            .pinned
            .min(MAX_LAYOUT_PINNED_COLUMNS)
            .min(visible_count.saturating_sub(1));
        if previous_hidden != self.table.config.hidden {
            self.rebuild_visible_columns();
        }
        self.bump_layout_revision();
        self.layout_dirty = false;
    }

    pub fn layout_snapshot(&self) -> GridLayoutSettings {
        let mut widths = BTreeMap::new();
        let mut hidden = Vec::new();
        for (index, column) in self.table.config.columns.iter().enumerate() {
            if let Some(width) = self.table.config.widths.get(&index) {
                widths.insert(column.name.clone(), *width);
            }
            if self.table.config.hidden.contains(&index) {
                hidden.push(column.name.clone());
            }
        }
        GridLayoutSettings {
            widths,
            hidden,
            pinned: self.table.config.frozen_columns,
        }
    }

    pub fn take_layout_update(&mut self) -> Option<(String, GridLayoutSettings)> {
        if !self.layout_dirty {
            return None;
        }
        self.layout_dirty = false;
        let key = self.layout_key.clone()?;
        Some((key, self.layout_snapshot()))
    }

    fn bump_layout_revision(&mut self) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        self.table.set_layout_revision(self.layout_revision);
    }

    fn mark_layout_dirty(&mut self) {
        if self.layout_key.is_some() {
            self.layout_dirty = true;
        }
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
                config.invalid.clear();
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
                    invalid: HashMap::new(),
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
            invalid: HashMap::new(),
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
        self.table.set_layout_revision(self.layout_revision);
        self.has_result = true;
        self.elapsed = result.elapsed;
        self.affected_rows = result.affected_rows;
        self.copy_toast = None;
        self.export_requested = false;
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
        let (columns, rows) = selected_table_cells(&mut self.table)?;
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
        Some((names, rows))
    }

    /// Returns the selected area once after the cell context menu's
    /// "导出选中区域…" action was clicked.
    pub fn take_export_request(&mut self) -> Option<(Vec<String>, Vec<Vec<DbValue>>)> {
        if !self.export_requested {
            return None;
        }
        self.export_requested = false;
        self.selected_cells()
    }

    pub fn take_delete_request(&mut self) -> bool {
        std::mem::take(&mut self.delete_requested)
    }

    fn focus_first_selected_cell(&mut self, ui: &egui::Ui) {
        let selected = self.table.get_selected_rows();
        let Some(row) = selected.first() else {
            return;
        };
        let Some(column) = row.selected_columns.iter().min().copied() else {
            return;
        };
        let cell_id = egui::Id::unique((
            "dbcraft-grid-cell",
            self.table.config.grid_id,
            row.id,
            column,
        ));
        ui.memory_mut(|memory| memory.request_focus(cell_id));
        ui.ctx().request_repaint();
    }

    /// Number of selected cells across all selected rows.
    #[cfg(test)]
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
            edit.invalid.clear();
        }
    }

    /// Toolbar "从 Excel 粘贴": paste clipboard text starting at the first
    /// displayed row's first writable visible column.
    pub fn paste_clipboard_at_start(&mut self, text: &str) -> usize {
        let Some(edit) = self
            .table
            .config
            .edit
            .as_ref()
            .filter(|edit| edit.editing)
        else {
            return 0;
        };
        let pk_indices = edit.pk_indices.clone();
        let Some(row) = self.table.get_displayed_rows().first().cloned() else {
            return 0;
        };
        let visible: Vec<usize> = (0..self.table.config.columns.len())
            .filter(|index| !self.table.config.hidden.contains(index))
            .map(|index| index + 1)
            .collect();
        let Some(start_column) = visible.into_iter().find(|column| {
            !pk_indices.contains(column)
                && !matches!(
                    row.row_data.get(*column),
                    Some(DbValue::Blob(_))
                )
        }) else {
            return 0;
        };
        paste_table_text(&mut self.table, row.id, start_column, text)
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
        let grid_id = self.table.config.grid_id;
        self.table.get_displayed_rows().iter().any(|row| {
            (0..=columns).any(|index| {
                focused
                    == egui::Id::unique(("dbcraft-grid-cell", grid_id, row.id, ColumnId(index)))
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

        // Keyboard shortcuts are scoped to the grid that was last clicked;
        // the widget crate's global Ctrl+A/C capture is disabled here.
        self.table.set_no_ctrl_a_capture(true);
        self.table.set_no_copy_capture(true);
        self.table.config.grid_id = self.id;
        self.table.config.required_columns = self.required_columns.clone();
        self.table.set_layout_revision(self.layout_revision);
        let active_id = ui
            .ctx()
            .data(|data| data.get_temp::<u64>(active_grid_key()));
        let is_active = active_id == Some(self.id);
        let text_edit_focused = ui.ctx().text_edit_focused();
        if is_active && !text_edit_focused {
            let ctrl_a = ui.ctx().input(|input| {
                input.key_pressed(egui::Key::A)
                    && (input.modifiers.ctrl || input.modifiers.command)
            });
            if ctrl_a {
                self.table.select_all();
                ui.ctx().request_repaint();
            }
            let copy_requested = ui
                .ctx()
                .input(|input| input.events.contains(&egui::Event::Copy));
            if copy_requested {
                self.table.copy_selected_cells(ui);
            }
            if self.edit_target.is_some() && self.editing {
                if ui.ctx().input(|input| input.key_pressed(egui::Key::Delete)) {
                    self.delete_requested = true;
                    ui.ctx().request_repaint();
                }
                if ui.ctx().input(|input| input.key_pressed(egui::Key::F2)) {
                    self.focus_first_selected_cell(ui);
                }
            }
        }

        self.handle_edit_shortcuts(ui);
        if self.table.config.frozen_columns == 0
            && let Ok(value) = std::env::var("DBCRAFT_FROZEN_COLUMNS")
            && let Ok(count) = value.parse::<usize>()
        {
            self.table.config.frozen_columns = count;
        }

        let visible = self.visible_indices();
        let max_frozen = visible.len().saturating_sub(1).min(MAX_LAYOUT_PINNED_COLUMNS);
        if self.table.config.frozen_columns > max_frozen {
            self.table.config.frozen_columns = max_frozen;
        }
        let frozen = self.table.config.frozen_columns;
        let config_columns = self.table.config.columns.clone();
        let displayed_rows = self.table.get_displayed_rows().clone();
        let widths: HashMap<usize, f32> = visible
            .iter()
            .map(|&index| {
                let width = self
                    .table
                    .config
                    .widths
                    .get(&index)
                    .copied()
                    .unwrap_or_else(|| {
                        let name = config_columns
                            .get(index)
                            .map(|column| column.name.as_str())
                            .unwrap_or("");
                        let content_chars = displayed_rows
                            .iter()
                            .take(AUTO_FIT_SAMPLE_ROWS)
                            .filter_map(|row| row.row_data.get(index + 1))
                            .filter(|value| !matches!(value, DbValue::Null))
                            .map(|value| value.display().chars().count())
                            .max()
                            .unwrap_or(0);
                        default_column_width(name, content_chars)
                    });
                (index, width)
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
        let frame_response = egui::Frame::new()
            .fill(tokens.surface.canvas)
            .stroke(egui::Stroke::new(1.0, tokens.border.default))
            .corner_radius(8)
            .inner_margin(egui::Margin::same(1))
            .show(ui, |ui| {
                ui.set_min_width((frame_width - 2.0).max(0.0));
                ui.scope(|ui| {
                    // The app theme turns on `always_scroll_the_only_direction`
                    // for single-axis strips. The grid nests a vertical table
                    // scroll area inside a horizontal column scroll area, so
                    // that flag would turn plain wheel scrolling over the header
                    // or a scrollbar into horizontal scrolling.
                    ui.style_mut().always_scroll_the_only_direction = false;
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
        self.show_layout_panel(ui, frame_response.response.rect, &tokens);
        if let Some(notice) = self.table.config.copy_notice.take() {
            self.copy_toast = Some((notice, Instant::now()));
        }
        if self.table.config.export_requested {
            self.table.config.export_requested = false;
            self.export_requested = true;
        }
        let any_click = ui
            .ctx()
            .input(|input| input.pointer.any_click());
        if any_click {
            let pointer = ui.ctx().input(|input| {
                input
                    .pointer
                    .latest_pos()
                    .or(input.pointer.interact_pos())
            });
            let grid_rect = frame_response.response.rect;
            if pointer.is_some_and(|pos| grid_rect.contains(pos)) {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(active_grid_key(), self.id));
            } else if ui
                .ctx()
                .data(|data| data.get_temp::<u64>(active_grid_key()))
                == Some(self.id)
            {
                ui.ctx()
                    .data_mut(|data| data.remove::<u64>(active_grid_key()));
            }
        }
        if let Some((message, started)) = self.copy_toast.clone() {
            if started.elapsed() < Duration::from_millis(1600) {
                ui.ctx().request_repaint_after(Duration::from_millis(50));
                paint_copy_toast(ui, frame_response.response.rect, &message, &tokens);
            } else {
                self.copy_toast = None;
            }
        }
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
        self.bump_layout_revision();
    }

    fn show_layout_panel(&mut self, ui: &egui::Ui, grid_rect: egui::Rect, tokens: &Tokens) {
        if self.layout_key.is_none() {
            return;
        }
        let columns = self.table.config.columns.clone();
        let hidden = self.table.config.hidden.clone();
        let pinned = self
            .table
            .config
            .frozen_columns
            .min(MAX_LAYOUT_PINNED_COLUMNS);
        let ctx = ui.ctx().clone();
        let mut action: Option<LayoutPanelAction> = None;
        let top_left = egui::pos2(
            (grid_rect.right() - 58.0).max(grid_rect.left() + 4.0),
            grid_rect.top() + 14.0,
        );
        egui::Area::new(egui::Id::unique(("grid-layout-panel", self.id)))
            .order(egui::Order::Foreground)
            .fixed_pos(top_left)
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(tokens.surface.panel)
                    .stroke(egui::Stroke::new(1.0, tokens.border.default))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(7, 3))
                    .show(ui, |ui| {
                        ui.menu_button(
                            egui::RichText::new("列")
                                .size(12.0)
                                .color(tokens.text.default),
                            |ui| {
                                ui.set_min_width(220.0);
                                ui.horizontal(|ui| {
                                    ui.label("固定前");
                                    let mut selected = pinned;
                                    egui::ComboBox::from_id_salt(("grid-layout-pin", self.id))
                                        .selected_text(selected.to_string())
                                        .width(54.0)
                                        .show_ui(ui, |ui| {
                                            for count in 0..=MAX_LAYOUT_PINNED_COLUMNS {
                                                if ui
                                                    .selectable_value(
                                                        &mut selected,
                                                        count,
                                                        count.to_string(),
                                                    )
                                                    .changed()
                                                {
                                                    action =
                                                        Some(LayoutPanelAction::SetPinned(count));
                                                }
                                            }
                                        });
                                    ui.label("个");
                                });
                                ui.separator();
                                egui::ScrollArea::vertical()
                                    .id_salt(("grid-layout-columns", self.id))
                                    .max_height(190.0)
                                    .show(ui, |ui| {
                                        for (index, column) in columns.iter().enumerate() {
                                            let mut shown = !hidden.contains(&index);
                                            let response = ui.checkbox(&mut shown, &column.name);
                                            let response = if let Some(declared) =
                                                column.declared_type.as_deref()
                                            {
                                                response.on_hover_text(declared)
                                            } else {
                                                response
                                            };
                                            if response.changed() {
                                                action = Some(LayoutPanelAction::SetHidden(
                                                    index, !shown,
                                                ));
                                            }
                                        }
                                    });
                                ui.separator();
                                if ui.button("重置列宽与隐藏").clicked() {
                                    action = Some(LayoutPanelAction::Reset);
                                    ui.close();
                                }
                            },
                        );
                    });
            });
        if let Some(action) = action {
            self.apply_layout_panel_action(action);
        }
    }

    fn apply_layout_panel_action(&mut self, action: LayoutPanelAction) {
        match action {
            LayoutPanelAction::SetPinned(count) => {
                let visible = self.visible_indices().len();
                self.table.config.frozen_columns = count
                    .min(MAX_LAYOUT_PINNED_COLUMNS)
                    .min(visible.saturating_sub(1));
                self.mark_layout_dirty();
            }
            LayoutPanelAction::SetHidden(index, hide) => {
                if index >= self.table.config.columns.len() {
                    return;
                }
                if hide {
                    let visible = self
                        .table
                        .config
                        .columns
                        .len()
                        .saturating_sub(self.table.config.hidden.len());
                    if visible <= 1 || self.table.config.hidden.contains(&index) {
                        return;
                    }
                    self.table.config.hidden.insert(index);
                } else if !self.table.config.hidden.remove(&index) {
                    return;
                }
                self.rebuild_visible_columns();
                self.bump_layout_revision();
                self.mark_layout_dirty();
            }
            LayoutPanelAction::Reset => {
                self.table.config.hidden.clear();
                self.table.config.widths.clear();
                self.table.config.frozen_columns = 0;
                self.rebuild_visible_columns();
                self.bump_layout_revision();
                self.mark_layout_dirty();
            }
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
                let changed = if hide {
                    if total.saturating_sub(self.table.config.hidden.len()) <= 1 {
                        false
                    } else {
                        self.table.config.hidden.insert(index)
                    }
                } else {
                    self.table.config.hidden.remove(&index)
                };
                if changed {
                    self.rebuild_visible_columns();
                    self.bump_layout_revision();
                    self.mark_layout_dirty();
                }
            }
            ColumnAction::ShowAll => {
                if !self.table.config.hidden.is_empty() {
                    self.table.config.hidden.clear();
                    self.rebuild_visible_columns();
                    self.bump_layout_revision();
                    self.mark_layout_dirty();
                }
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
            .map(|row| row.row_data.clone())
            .collect::<Vec<_>>();
        let measure = |text: &str| {
            ui.ctx().fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(text.to_string(), font.clone(), egui::Color32::PLACEHOLDER)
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
                .insert(index, clamp_auto_fit_width(width + 22.0));
        }
        self.bump_layout_revision();
        self.mark_layout_dirty();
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
            edit.invalid = std::mem::take(&mut edit.invalid)
                .into_iter()
                .filter_map(|((row_id, column), reason)| {
                    new_ids
                        .get(&row_id)
                        .map(|new_id| ((*new_id, column), reason))
                })
                .collect();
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
        table.set_layout_revision(self.layout_revision);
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

fn long_text_preview(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > 4096 {
        let mut preview: String = chars[..4096].iter().collect();
        preview.push('…');
        preview
    } else {
        text.to_string()
    }
}

fn clamp_auto_fit_width(width: f32) -> f32 {
    if !width.is_finite() {
        return DEFAULT_COLUMN_MIN_WIDTH;
    }
    width.clamp(AUTO_FIT_MIN_WIDTH, AUTO_FIT_MAX_WIDTH)
}

fn default_column_width(name: &str, content_chars: usize) -> f32 {
    let name_width = name.chars().count() as f32 * 9.0 + 56.0;
    let content_width = content_chars as f32 * 8.0 + 28.0;
    name_width
        .max(content_width)
        .clamp(DEFAULT_COLUMN_MIN_WIDTH, DEFAULT_COLUMN_MAX_WIDTH)
}

fn column_header_label(name: &str, sort_label: Option<&str>, required: bool) -> String {
    let mut label = match sort_label {
        Some(sort) if !sort.is_empty() => format!("{name} {sort}"),
        _ => name.to_string(),
    };
    if required {
        label.push_str(" *");
    }
    label
}

fn column_header_tooltip(
    name: &str,
    declared_type: Option<&str>,
    required: bool,
    selectable_column: bool,
) -> String {
    let mut parts = vec![name.to_string()];
    if let Some(declared_type) = declared_type.filter(|value| !value.is_empty()) {
        parts.push(declared_type.to_string());
    }
    if required {
        parts.push("必填".to_string());
    }
    if selectable_column {
        parts.push("点击列头选中整列".to_string());
    }
    parts.join(" · ")
}

fn strip_sign(text: &str) -> &str {
    text.strip_prefix('+')
        .or_else(|| text.strip_prefix('-'))
        .unwrap_or(text)
}

fn looks_like_time(text: &str) -> bool {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return false;
    }
    let (Some(hours), Some(minutes)) = (
        parts.first().and_then(|value| value.parse::<u32>().ok()),
        parts.get(1).and_then(|value| value.parse::<u32>().ok()),
    ) else {
        return false;
    };
    if parts[0].is_empty() || parts[0].len() > 2 || parts[1].len() != 2 {
        return false;
    }
    if !parts[0].chars().all(|c| c.is_ascii_digit())
        || !parts[1].chars().all(|c| c.is_ascii_digit())
    {
        return false;
    }
    let seconds = if let Some(seconds) = parts.get(2) {
        let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
        if whole.len() != 2
            || !whole.chars().all(|c| c.is_ascii_digit())
            || (!fraction.is_empty() && !fraction.chars().all(|c| c.is_ascii_digit()))
        {
            return false;
        }
        whole.parse::<u32>().ok().unwrap_or(60)
    } else {
        0
    };
    hours <= 23 && minutes <= 59 && seconds <= 59
}

fn parse_date_part(text: &str) -> Option<(u32, u32, u32)> {
    let parts: Vec<&str> = text.split(['-', '/']).collect();
    if parts.len() != 3 || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    let year = parts[0].parse::<u32>().ok()?;
    let month = parts[1].parse::<u32>().ok()?;
    let day = parts[2].parse::<u32>().ok()?;
    if parts[0].len() == 4
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
    {
        Some((year, month, day))
    } else {
        None
    }
}

fn looks_like_datetime(text: &str) -> bool {
    let trimmed = text.trim();
    let (date_part, time_part) = if let Some((date, time)) = trimmed
        .split_once('T')
        .or_else(|| trimmed.split_once(' '))
    {
        (date, Some(time.trim()))
    } else {
        (trimmed, None)
    };
    if parse_date_part(date_part).is_none() {
        return false;
    }
    let Some(time_part) = time_part.filter(|value| !value.is_empty()) else {
        return true;
    };
    let time_core = time_part
        .trim_end_matches('Z')
        .split_once(['+', '-'])
        .map(|(time, _)| time)
        .unwrap_or(time_part.trim_end_matches('Z'));
    looks_like_time(time_core)
}

fn looks_like_decimal(text: &str) -> bool {
    let text = text.trim();
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(index) => (&text[..index], Some(&text[index + 1..])),
        None => (text, None),
    };
    if let Some(exponent) = exponent {
        let exponent = strip_sign(exponent);
        if exponent.is_empty() || !exponent.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
    }
    let mantissa = strip_sign(mantissa);
    let mut parts = mantissa.split('.');
    let left = parts.next().unwrap_or("");
    let right = parts.next();
    if parts.next().is_some() {
        return false;
    }
    if !left.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    if let Some(right) = right
        && !right.chars().all(|c| c.is_ascii_digit())
    {
        return false;
    }
    !left.is_empty() || right.is_some_and(|value| !value.is_empty())
}

fn varchar_length_limit(lowered_type: &str) -> Option<usize> {
    const PREFIXES: [&str; 7] = [
        "character varying",
        "nvarchar2",
        "varchar2",
        "nvarchar",
        "varchar",
        "nchar",
        "char",
    ];
    for prefix in PREFIXES {
        if let Some(rest) = lowered_type.strip_prefix(prefix) {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('(') {
                let end = rest.find(')')?;
                return rest[..end].trim().parse::<usize>().ok();
            }
        }
    }
    None
}

fn pasted_value_error(declared_type: &str, raw_value: &str) -> Option<String> {
    let declared_type = declared_type.trim();
    if declared_type.is_empty() {
        return None;
    }
    let lowered = declared_type.to_ascii_lowercase();
    let value = raw_value.trim();
    if value.is_empty() {
        return None;
    }
    if lowered.starts_with("enum(") {
        let options = parse_enum_values(declared_type);
        return (!options.is_empty() && !options.iter().any(|option| option == raw_value))
            .then(|| "不在枚举可选值内".to_string());
    }
    if let Some(limit) = varchar_length_limit(&lowered)
        && raw_value.chars().count() > limit
    {
        return Some(format!("超过长度 {limit}"));
    }
    if type_has_word(&lowered, "bit")
        || type_has_word(&lowered, "bool")
        || type_has_word(&lowered, "boolean")
        || lowered
            .strip_prefix("tinyint")
            .map(|rest| rest.trim() == "(1)")
            .unwrap_or(false)
    {
        let valid = matches!(
            value.to_ascii_lowercase().as_str(),
            "0" | "1" | "true" | "false"
        );
        return (!valid).then(|| "需要 0/1 或 true/false".to_string());
    }
    if [
        "tinyint", "smallint", "mediumint", "int", "integer", "bigint", "serial", "bigserial",
        "smallserial",
    ]
    .iter()
    .any(|word| type_has_word(&lowered, word))
    {
        let digits = strip_sign(value);
        return (!(!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())))
            .then(|| "需要整数".to_string());
    }
    if [
        "decimal", "numeric", "number", "float", "double", "real", "money", "smallmoney",
    ]
    .iter()
    .any(|word| type_has_word(&lowered, word))
    {
        return (!looks_like_decimal(value)).then(|| "需要数字".to_string());
    }
    if lowered == "time" || lowered.starts_with("time(") || lowered.starts_with("time ") {
        return (!looks_like_time(value)).then(|| "需要 HH:MM[:SS] 格式".to_string());
    }
    if [
        "date",
        "datetime",
        "datetime2",
        "smalldatetime",
        "datetimeoffset",
        "timestamp",
    ]
    .iter()
    .any(|word| type_has_word(&lowered, word))
    {
        return (!looks_like_datetime(value)).then(|| "日期时间格式无法识别".to_string());
    }
    if type_has_word(&lowered, "year") {
        return (!(value.len() == 4 && value.chars().all(|c| c.is_ascii_digit())))
            .then(|| "需要四位年份".to_string());
    }
    None
}

fn paint_copy_toast(ui: &egui::Ui, host_rect: egui::Rect, message: &str, tokens: &Tokens) {
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(host_rect));
    let galley = painter.layout_no_wrap(
        message.to_string(),
        egui::FontId::proportional(12.0),
        tokens.text.default,
    );
    let padding = egui::vec2(10.0, 5.0);
    let size = galley.size() + padding * 2.0;
    let pos = egui::pos2(
        host_rect.center().x - size.x / 2.0,
        host_rect.top() + 14.0,
    );
    let rect = egui::Rect::from_min_size(pos, size);
    painter.rect_filled(rect, 12.0, tokens.surface.panel);
    painter.rect_stroke(
        rect,
        12.0,
        egui::Stroke::new(1.0, tokens.border.default),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(rect.left() + padding.x, rect.center().y - galley.size().y / 2.0),
        galley,
        tokens.text.default,
    );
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
        _sort_order: Option<SortOrder>,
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
            let sort_label = found.map(|(position, (_, descending))| {
                let mut label = if *descending { "▼".to_string() } else { "▲".to_string() };
                if table.config.sort_specs.len() > 1 {
                    label.push_str(&(position + 1).to_string());
                }
                label
            });
            let required = table
                .config
                .required_columns
                .contains(&name.to_ascii_lowercase());
            let label = column_header_label(&name, sort_label.as_deref(), required);
            let active = found.is_some();
            let declared_type = table
                .config
                .columns
                .get(index)
                .and_then(|column| column.declared_type.clone());
            let response = ui.selectable_label(active, label);
            let response = response.on_hover_text(column_header_tooltip(
                &name,
                declared_type.as_deref(),
                required,
                false,
            ));
            let response = column_header_menu(response, index, table);
            if response.clicked() {
                let shift = ui.ctx().input(|input| input.modifiers.shift);
                table.config.pending_sort = Some((self.0, shift));
            }
            // Returning None keeps the widget crate from also sorting the
            // current page in memory; the app re-runs the query with ORDER BY.
            return None;
        }

        let required = table
            .config
            .required_columns
            .contains(&name.to_ascii_lowercase());
        let declared_type = table
            .config
            .columns
            .get(index)
            .and_then(|column| column.declared_type.clone());
        let label = column_header_label(&name, None, required);
        let response = ui.selectable_label(false, label);
        let response = response.on_hover_text(column_header_tooltip(
            &name,
            declared_type.as_deref(),
            required,
            true,
        ));
        let response = column_header_menu(response, index, table);
        if response.clicked() {
            ui.memory_mut(|memory| memory.stop_text_input());
            table.select_column(self);
        }
        // Query results select a whole column on header click and do not sort
        // locally; table-data pages take the server-sort path above.
        None
    }

    fn create_table_row(
        &self,
        ui: &mut egui::Ui,
        row: &SelectableRow<Vec<DbValue>, ColumnId>,
        column_selected: bool,
        table: &mut SelectableTable<Vec<DbValue>, ColumnId, GridConfig>,
    ) -> egui::Response {
        let tokens = Tokens::of(ui.ctx());
        let query_result_grid = table.config.edit.is_none();
        let editing = table
            .config
            .edit
            .as_ref()
            .is_some_and(|edit| edit.editing);
        let pk_locked = table
            .config
            .edit
            .as_ref()
            .is_some_and(|edit| edit.pk_indices.contains(&self.0));
        let read_only = editing && pk_locked;
        let cell_id = egui::Id::unique((
            "dbcraft-grid-cell",
            table.config.grid_id,
            row.id,
            self.0,
        ));
        if column_selected {
            let tint = egui::Color32::from_rgba_unmultiplied(
                tokens.accent.default.r(),
                tokens.accent.default.g(),
                tokens.accent.default.b(),
                32,
            );
            ui.painter().rect_filled(ui.max_rect(), 0.0, tint);
        }
        let invalid_reason = if editing {
            table
                .config
                .edit
                .as_ref()
                .and_then(|edit| edit.invalid.get(&(row.id, self.0)).cloned())
        } else {
            None
        };
        if let Some(reason) = &invalid_reason {
            let background = egui::Color32::from_rgba_unmultiplied(
                tokens.status.danger.r(),
                tokens.status.danger.g(),
                tokens.status.danger.b(),
                40,
            );
            ui.painter().rect_filled(ui.max_rect(), 0.0, background);
            ui.painter().rect_stroke(
                ui.max_rect().shrink(0.5),
                0.0,
                egui::Stroke::new(1.0, tokens.status.danger),
                egui::StrokeKind::Inside,
            );
            let _ = reason;
        }

        // A tab/newline separated clipboard payload pastes as a rectangle
        // starting at the focused cell. Plain single-cell text is left to the
        // normal `TextEdit` paste path below.
        if !read_only
            && editing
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

        let original = row.row_data.get(self.0).cloned().unwrap_or(DbValue::Null);
        let declared_type = table
            .config
            .columns
            .get(self.0.saturating_sub(1))
            .and_then(|column| column.declared_type.clone());
        let mut text_change: Option<(String, String)> = None;
        let mut allow_double_click = false;
        let mut long_readonly = false;
        let mut hover_text: Option<String> = invalid_reason;
        let response = if editing && !pk_locked && !matches!(original, DbValue::Blob(_)) {
            let edit = table
                .config
                .edit
                .as_mut()
                .expect("editing grid must have edit config");
            let buffer = edit.buffers.entry(row.id).or_insert_with(|| {
                row.row_data
                    .iter()
                    .map(DbValue::display)
                    .collect::<Vec<_>>()
            });
            if let Some(text) = buffer.get_mut(self.0) {
                let before_text = text.clone();
                let response = match typed_editor_kind(declared_type.as_deref()) {
                    TypedEditorKind::Boolean => {
                        let current = text.trim().to_ascii_lowercase();
                        let mut selected = if current == "1" || current == "true" {
                            "1"
                        } else if current == "0" || current == "false" {
                            "0"
                        } else {
                            ""
                        };
                        let initial = selected;
                        let response = egui::ComboBox::from_id_salt(cell_id)
                            .selected_text(match selected {
                                "1" => "true / 1",
                                "0" => "false / 0",
                                _ => "NULL",
                            })
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut selected, "", "NULL");
                                ui.selectable_value(&mut selected, "1", "true / 1");
                                ui.selectable_value(&mut selected, "0", "false / 0");
                            })
                            .response;
                        if selected != initial {
                            *text = if selected.is_empty() {
                                "NULL".to_string()
                            } else {
                                selected.to_string()
                            };
                            text_change = Some((before_text, text.clone()));
                        }
                        response
                    }
                    TypedEditorKind::Enum(options) => {
                        let mut selected = if options.iter().any(|option| option == text) {
                            text.clone()
                        } else {
                            String::new()
                        };
                        let initial = selected.clone();
                        let response = egui::ComboBox::from_id_salt(cell_id)
                            .selected_text(if selected.is_empty() {
                                "NULL".to_string()
                            } else {
                                selected.clone()
                            })
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut selected, String::new(), "NULL");
                                for option in &options {
                                    ui.selectable_value(
                                        &mut selected,
                                        option.clone(),
                                        option.as_str(),
                                    );
                                }
                            })
                            .response;
                        if selected != initial {
                            *text = if selected.is_empty() {
                                "NULL".to_string()
                            } else {
                                selected
                            };
                            text_change = Some((before_text, text.clone()));
                        }
                        response
                    }
                    TypedEditorKind::Textarea => {
                        let response = ui.add(
                            egui::TextEdit::multiline(text)
                                .id(cell_id)
                                .desired_rows(1)
                                .desired_width(ui.available_width())
                                .frame(egui::Frame::NONE),
                        );
                        if response.changed() {
                            text_change = Some((before_text, text.clone()));
                        }
                        response
                    }
                    TypedEditorKind::Text
                    | TypedEditorKind::Number
                    | TypedEditorKind::Date => {
                        let response = ui.add(
                            egui::TextEdit::singleline(text)
                                .id(cell_id)
                                .desired_width(ui.available_width())
                                .frame(egui::Frame::NONE),
                        );
                        if response.changed() {
                            text_change = Some((before_text, text.clone()));
                        }
                        response
                    }
                };
                response
            } else {
                ui.label("?")
            }
        } else {
            allow_double_click = true;
            if editing && !pk_locked && matches!(original, DbValue::Blob(_)) {
                ui.add(egui::Label::new(
                    egui::RichText::new("<BLOB>").weak().italics(),
                ));
            } else {
                let declared_type = declared_type
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let date_like = declared_type.contains("date")
                    || declared_type.contains("time")
                    || declared_type.contains("year");
                let numeric = matches!(original, DbValue::Integer(_) | DbValue::Real(_));
                let right_aligned = numeric || date_like;
                match &original {
                    DbValue::Null => {
                        ui.add(egui::Label::new(
                            egui::RichText::new("NULL")
                                .italics()
                                .color(tokens.text.muted),
                        ));
                    }
                    value => {
                        let text = value.display();
                        let label = egui::Label::new(text.clone()).truncate();
                        if right_aligned {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add(label);
                                },
                            );
                        } else {
                            ui.add(label);
                        }
                        if matches!(value, DbValue::Text(_)) && text.chars().count() > 120 {
                            let preview = long_text_preview(&text);
                            if hover_text.is_none() {
                                hover_text = Some(if query_result_grid {
                                    long_readonly = true;
                                    format!("{preview}\n\n双击查看完整内容")
                                } else {
                                    preview
                                });
                            }
                        }
                    }
                }
            }
            // The whole cell rect must be clickable/draggable/right-clickable,
            // not just the text label inside it.
            ui.interact(ui.max_rect(), cell_id, egui::Sense::click())
        };
        let response = if allow_double_click && long_readonly {
            response.on_hover_cursor(egui::CursorIcon::ZoomIn)
        } else {
            response
        };
        let response = if let Some(text) = hover_text {
            response.on_hover_text(text)
        } else {
            response
        };
        if let Some((before, after)) = text_change
            && let Some(edit) = table.config.edit.as_mut()
        {
            edit.dirty.insert((row.id, self.0));
            edit.invalid.remove(&(row.id, self.0));
            record_text_change(edit, row.id, self.0, before, after);
        }
        if allow_double_click && long_readonly && response.double_clicked() {
            table.config.cell_activated = Some((row.id, self.0));
        }
        // Selecting a result cell takes keyboard ownership away from the SQL
        // editor (or any other input) so Ctrl+C copies the grid selection.
        if allow_double_click && (response.clicked() || response.drag_started()) {
            ui.memory_mut(|memory| memory.stop_text_input());
        }
        let menu_value = if editing {
            table
                .config
                .edit
                .as_ref()
                .and_then(|edit| edit.buffers.get(&row.id))
                .and_then(|buffer| buffer.get(self.0))
                .map(|text| {
                    if text.eq_ignore_ascii_case("NULL") {
                        DbValue::Null
                    } else {
                        DbValue::Text(text.clone())
                    }
                })
                .unwrap_or_else(|| original.clone())
        } else {
            original.clone()
        };
        let can_set_null = editing && !pk_locked && !matches!(original, DbValue::Blob(_));
        response.context_menu(|ui| {
            cell_context_menu(ui, table, row.id, *self, menu_value, can_set_null);
        });
        response
    }

    fn column_text(&self, row: &Vec<DbValue>) -> String {
        row.get(self.0).unwrap_or(&DbValue::Null).display()
    }

    fn clipboard_text(&self, row: &Vec<DbValue>) -> String {
        match row.get(self.0) {
            None | Some(DbValue::Null) => String::new(),
            Some(value) => value.display(),
        }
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

/// Cell right-click menu shared by query results and table-data grids.
fn cell_context_menu(
    ui: &mut egui::Ui,
    table: &mut EditableTable,
    row_id: i64,
    column: ColumnId,
    value: DbValue,
    can_set_null: bool,
) {
    if ui.button("复制区域（TSV）").clicked() {
        if let Some((text, rows, columns)) = selected_tsv(table) {
            ui.ctx().copy_text(text);
            table.config.copy_notice = Some(format!("已复制 {rows} 行 × {columns} 列"));
        }
        ui.close();
    }
    if ui.button("复制单元格").clicked() {
        let text = match &value {
            DbValue::Null => String::new(),
            _ => value.display(),
        };
        ui.ctx().copy_text(text);
        ui.close();
    }
    if ui.button("查看单元格…").clicked() {
        table.config.cell_activated = Some((row_id, column.0));
        ui.close();
    }
    if ui.button("导出选中区域…").clicked() {
        table.config.export_requested = true;
        ui.close();
    }
    if ui
        .add_enabled(can_set_null, egui::Button::new("设为 NULL"))
        .clicked()
    {
        set_cell_null(table, row_id, column);
        ui.close();
    }
    if ui
        .add_enabled(false, egui::Button::new("使用默认值"))
        .clicked()
    {
        ui.close();
    }
}

/// Selected cells in visible column order. Hidden columns are excluded.
fn selected_table_cells(table: &mut EditableTable) -> Option<(Vec<usize>, Vec<Vec<DbValue>>)> {
    let visible: Vec<usize> = (0..table.config.columns.len())
        .filter(|index| !table.config.hidden.contains(index))
        .collect();
    let selected_rows = table.get_selected_rows();
    if selected_rows.is_empty() {
        return None;
    }
    let mut selected_columns = HashSet::new();
    for row in &selected_rows {
        for column in &row.selected_columns {
            if column.0 >= 1 && !table.config.hidden.contains(&(column.0 - 1)) {
                selected_columns.insert(column.0 - 1);
            }
        }
    }
    let columns: Vec<usize> = visible
        .into_iter()
        .filter(|index| selected_columns.contains(index))
        .collect();
    if columns.is_empty() {
        return None;
    }
    let rows = selected_rows
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|index| {
                    row.row_data
                        .get(index + 1)
                        .cloned()
                        .unwrap_or(DbValue::Null)
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    Some((columns, rows))
}

/// Tab-separated clipboard payload for the context menu's copy selection
/// action. NULL becomes an empty field and embedded tabs/newlines are folded
/// into spaces, matching the reference `copySelection`.
fn selected_tsv(table: &mut EditableTable) -> Option<(String, usize, usize)> {
    let (_, rows) = selected_table_cells(table)?;
    let columns = rows.first().map(Vec::len).unwrap_or(0);
    if rows.is_empty() || columns == 0 {
        return None;
    }
    let text = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| match value {
                    DbValue::Null => String::new(),
                    _ => value
                        .display()
                        .replace('\t', " ")
                        .replace(['\r', '\n'], " "),
                })
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n");
    Some((text, rows.len(), columns))
}

/// Sets an editable cell to NULL, recording an undo step like manual editing.
fn set_cell_null(table: &mut EditableTable, row_id: i64, column: ColumnId) {
    let Some(row) = table.get_all_rows().get(&row_id).cloned() else {
        return;
    };
    let original = row.row_data.get(column.0).cloned().unwrap_or(DbValue::Null);
    if matches!(original, DbValue::Blob(_)) {
        return;
    }
    let Some(edit) = table.config.edit.as_mut() else {
        return;
    };
    if !edit.editing || edit.pk_indices.contains(&column.0) {
        return;
    }
    flush_pending_text(edit);
    let original_texts: Vec<String> = row.row_data.iter().map(DbValue::display).collect();
    let buffer = edit
        .buffers
        .entry(row_id)
        .or_insert_with(|| original_texts.clone());
    if buffer.len() <= column.0 {
        buffer.resize(column.0 + 1, String::new());
    }
    let before = buffer.get(column.0).cloned().unwrap_or_default();
    let after = "NULL".to_string();
    if before == after {
        return;
    }
    buffer[column.0] = after.clone();
    if matches!(original, DbValue::Null) {
        edit.dirty.remove(&(row_id, column.0));
    } else {
        edit.dirty.insert((row_id, column.0));
    }
    edit.undo.push(EditAction {
        label: "设为 NULL".into(),
        changes: vec![CellChange {
            row_id,
            column: column.0,
            before,
            after,
        }],
    });
    edit.redo.clear();
    edit.invalid.remove(&(row_id, column.0));
    edit.last_edit_at = Some(Instant::now());
    edit.notice = Some("已设为 NULL".into());
}

/// Splits clipboard text copied from Excel / a spreadsheet into rows and
/// columns. Supports quoted fields with embedded tabs/newlines and doubled
/// quotes, matching the reference `parseClipboardTsv`.
fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if quoted {
            if character == '"' {
                if chars.get(index + 1) == Some(&'"') {
                    field.push('"');
                    index += 2;
                    continue;
                }
                quoted = false;
                index += 1;
                continue;
            }
            field.push(character);
            index += 1;
            continue;
        }
        if character == '"' && field.is_empty() {
            quoted = true;
            index += 1;
            continue;
        }
        if character == '\t' {
            row.push(std::mem::take(&mut field));
            index += 1;
            continue;
        }
        if character == '\r' || character == '\n' {
            if character == '\r' && chars.get(index + 1) == Some(&'\n') {
                index += 1;
            }
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            index += 1;
            continue;
        }
        field.push(character);
        index += 1;
    }
    row.push(field);
    rows.push(row);
    while rows.len() > 1 {
        let last = rows.last().expect("non-empty rows");
        if last.len() == 1 && last[0].is_empty() {
            rows.pop();
        } else {
            break;
        }
    }
    rows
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
    let mut rows = parse_tsv(text);
    // Excel selections often end with empty rows; do not turn them into edits.
    while rows
        .last()
        .is_some_and(|row| row.iter().all(String::is_empty))
    {
        rows.pop();
    }
    if rows.is_empty() {
        return 0;
    }
    let declared_types: Vec<String> = table
        .config
        .columns
        .iter()
        .map(|column| column.declared_type.clone().unwrap_or_default())
        .collect();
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
    // Internal column ids correspond to visible columns only; hidden columns
    // are skipped so pasting aligns with what the user sees.
    let visible_columns: Vec<usize> = (0..table.config.columns.len())
        .filter(|index| !table.config.hidden.contains(index))
        .map(|index| index + 1)
        .collect();
    let Some(start_visible) = visible_columns.iter().position(|id| *id == start_column) else {
        return 0;
    };
    let row_ids: HashSet<i64> = displayed.iter().copied().collect();
    let (originals, blobs) = snapshot_rows(table, &row_ids);

    let Some(edit) = table.config.edit.as_mut() else {
        return 0;
    };
    let mut changes = Vec::new();
    let mut invalid = HashMap::new();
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
        for (column_offset, raw_value) in line.iter().enumerate() {
            let Some(&column) = visible_columns.get(start_visible + column_offset) else {
                continue;
            };
            if column == 0 || pk_indices.contains(&column) {
                continue;
            }
            if blobs.contains(&(row_id, column)) {
                continue;
            }
            if !raw_value.trim().is_empty()
                && let Some(reason) = declared_types
                    .get(column - 1)
                    .and_then(|declared| pasted_value_error(declared, raw_value))
            {
                invalid.insert((row_id, column), reason);
            }
            let value = if raw_value.is_empty() {
                "NULL".to_string()
            } else {
                raw_value.clone()
            };
            let Some(previous) = edit
                .buffers
                .get(&row_id)
                .and_then(|buffer| buffer.get(column))
                .cloned()
            else {
                continue;
            };
            if previous == value {
                continue;
            }
            if let Some(buffer) = edit.buffers.get_mut(&row_id) {
                buffer[column] = value.clone();
            }
            if original.get(column) == Some(&value) {
                edit.dirty.remove(&(row_id, column));
            } else {
                edit.dirty.insert((row_id, column));
            }
            changes.push(CellChange {
                row_id,
                column,
                before: previous,
                after: value,
            });
        }
    }

    if changes.is_empty() {
        return 0;
    }
    edit.invalid = invalid;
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
    fn parses_quoted_excel_tsv_cells() {
        assert_eq!(
            parse_tsv("\"a\tb\"\t\"line1\nline2\"\r\n\"say \"\"hi\"\"\"\tc\r\n"),
            vec![
                vec!["a\tb".to_string(), "line1\nline2".to_string()],
                vec!["say \"hi\"".to_string(), "c".to_string()]
            ]
        );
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
    fn pastes_empty_cells_as_null_and_ignores_trailing_blank_rows() {
        let mut grid = editable_grid();
        let changed = paste_table_text(&mut grid.table, 0, 2, "x\t\n\ty\r\n\t\r\n");
        assert_eq!(changed, 4);
        let edit = grid.table.config.edit.as_ref().unwrap();
        assert_eq!(edit.buffers[&0][2], "x");
        assert_eq!(edit.buffers[&0][3], "NULL");
        assert_eq!(edit.buffers[&1][2], "NULL");
        assert_eq!(edit.buffers[&1][3], "y");
        assert_eq!(edit.dirty.len(), 4);
    }

    #[test]
    fn copies_selection_as_tsv_with_empty_nulls_and_folded_controls() {
        let mut grid = ResultGrid::default();
        grid.set_result(&QueryResult {
            columns: vec![
                QueryColumn {
                    name: "a".into(),
                    declared_type: None,
                },
                QueryColumn {
                    name: "b".into(),
                    declared_type: None,
                },
            ],
            rows: vec![vec![DbValue::Null, DbValue::Text("tab\tnew\nline".into())]],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        grid.table.mark_row_as_selected(0, None);
        let (text, rows, columns) = selected_tsv(&mut grid.table).unwrap();
        assert_eq!(text, "\ttab new line");
        assert_eq!(rows, 1);
        assert_eq!(columns, 2);
    }

    #[test]
    fn export_request_uses_selected_cells_once() {
        let mut grid = editable_grid();
        grid.table
            .mark_row_as_selected(0, Some(vec![ColumnId(2)]));
        assert!(grid.take_export_request().is_none());
        grid.export_requested = true;
        let (columns, rows) = grid.take_export_request().unwrap();
        assert_eq!(columns, vec!["name".to_string()]);
        assert_eq!(rows, vec![vec![DbValue::Text("name-0".into())]]);
        assert!(grid.take_export_request().is_none());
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
    fn sets_an_editable_cell_to_null_and_undoes_it() {
        let mut grid = editable_grid();
        set_cell_null(&mut grid.table, 0, ColumnId(2));
        {
            let edit = grid.table.config.edit.as_ref().unwrap();
            assert_eq!(edit.buffers[&0][2], "NULL");
            assert!(edit.dirty.contains(&(0, 2)));
        }
        assert!(grid.undo());
        let edit = grid.table.config.edit.as_ref().unwrap();
        assert_eq!(edit.buffers[&0][2], "name-0");
        assert!(!edit.dirty.contains(&(0, 2)));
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

    struct GridHarness {
        ctx: egui::Context,
        time: f64,
    }

    impl GridHarness {
        fn new() -> Self {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            Self { ctx, time: 0.0 }
        }

        fn frame(
            &mut self,
            events: Vec<egui::Event>,
            mut build: impl FnMut(&mut egui::Ui),
        ) -> egui::FullOutput {
            self.time += 1.0 / 60.0;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(raw, |ui| build(ui));
            output.textures_delta.clear();
            output
        }

        fn click(
            &mut self,
            pos: egui::Pos2,
            button: egui::PointerButton,
            mut build: impl FnMut(&mut egui::Ui),
        ) -> egui::FullOutput {
            let mut earlier_commands = Vec::new();
            let mut output =
                self.frame(vec![egui::Event::PointerMoved(pos)], |ui| build(ui));
            earlier_commands.extend(output.platform_output.commands.drain(..));
            output = self.frame(
                vec![egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                }],
                |ui| build(ui),
            );
            earlier_commands.extend(output.platform_output.commands.drain(..));
            output = self.frame(
                vec![egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    modifiers: egui::Modifiers::default(),
                }],
                |ui| build(ui),
            );
            earlier_commands.extend(output.platform_output.commands.drain(..));
            output = self.frame(vec![], |ui| build(ui));
            earlier_commands.extend(output.platform_output.commands.drain(..));
            output.platform_output.commands = earlier_commands;
            output
        }
    }

    fn readonly_grid(pair: &str) -> ResultGrid {
        let mut grid = ResultGrid::default();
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
                vec![DbValue::Integer(1), DbValue::Text(format!("A1-{pair}"))],
                vec![DbValue::Integer(2), DbValue::Text(format!("A2-{pair}"))],
            ],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        grid
    }

    fn show_grids(ui: &mut egui::Ui, grids: &mut [ResultGrid]) {
        let ctx = ui.ctx().clone();
        for (index, grid) in grids.iter_mut().enumerate() {
            let top = index as f32 * 180.0;
            egui::Area::new(egui::Id::unique(("test-grid-area", index)))
                .fixed_pos(egui::pos2(0.0, top))
                .show(&ctx, |ui| {
                    ui.set_width(420.0);
                    grid.show_sized(ui, 150.0);
                });
        }
    }

    fn cell_pos(grid_index: usize, row: usize) -> egui::Pos2 {
        // First visible data column (after the 25px row-number column).
        egui::pos2(
            50.426,
            grid_index as f32 * 180.0 + 1.0 + 26.0 + 24.0 * row as f32 + 12.5,
        )
    }

    fn corner_pos(grid_index: usize) -> egui::Pos2 {
        egui::pos2(13.0, grid_index as f32 * 180.0 + 1.0 + 13.0)
    }

    fn ctrl_a_event() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                ctrl: true,
                ..Default::default()
            },
        }
    }

    fn press_ctrl_a(harness: &mut GridHarness, grids: &mut [ResultGrid]) {
        harness.frame(
            vec![
                egui::Event::ModifiersChanged(egui::Modifiers {
                    ctrl: true,
                    ..Default::default()
                }),
                ctrl_a_event(),
            ],
            |ui| show_grids(ui, grids),
        );
        harness.frame(
            vec![
                egui::Event::ModifiersChanged(egui::Modifiers::default()),
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers {
                        ctrl: true,
                        ..Default::default()
                    },
                },
            ],
            |ui| show_grids(ui, grids),
        );
        harness.frame(vec![], |ui| show_grids(ui, grids));
    }

    fn copied_text(output: &egui::FullOutput) -> Option<String> {
        output
            .platform_output
            .commands
            .iter()
            .rev()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
    }

    fn accesskit_rect(output: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
        let update = output.platform_output.accesskit_update.as_ref()?;
        update.nodes.iter().find_map(|(_, node)| {
            if node.label() != Some(label) {
                return None;
            }
            let bounds = node.bounds()?;
            Some(egui::Rect::from_min_max(
                egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
            ))
        })
    }

    #[test]
    fn selection_click_after_select_all_collapses_to_single_cell() {
        let mut harness = GridHarness::new();
        let mut grids = [readonly_grid("a")];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        harness.click(corner_pos(0), egui::PointerButton::Primary, |ui| {
            show_grids(ui, &mut grids);
        });
        assert_eq!(grids[0].selected_cell_count(), 4, "corner click selects all");

        harness.click(
            cell_pos(0, 0),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        assert_eq!(
            grids[0].selected_cell_count(),
            1,
            "clicking a cell after select-all must collapse the selection"
        );
        let (columns, rows) = grids[0].selected_cells().unwrap();
        assert_eq!(columns, vec!["id".to_string()]);
        assert_eq!(rows, vec![vec![DbValue::Integer(1)]]);
    }

    #[test]
    fn ctrl_a_selects_only_the_active_grid() {
        let mut harness = GridHarness::new();
        let mut grids = [readonly_grid("a"), readonly_grid("b")];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));

        harness.click(
            cell_pos(0, 0),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        press_ctrl_a(&mut harness, &mut grids);
        assert_eq!(grids[0].selected_cell_count(), 4);
        assert_eq!(
            grids[1].selected_cell_count(),
            0,
            "Ctrl+A must only select the active grid"
        );

        grids[0].table.unselect_all();
        harness.click(
            cell_pos(1, 0),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        press_ctrl_a(&mut harness, &mut grids);
        assert_eq!(grids[0].selected_cell_count(), 0);
        assert_eq!(grids[1].selected_cell_count(), 4);
    }

    #[test]
    fn ctrl_c_copies_only_the_active_grid() {
        let mut harness = GridHarness::new();
        let mut grids = [readonly_grid("a"), readonly_grid("b")];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        // Select a cell in grid B, then activate grid A while B keeps its selection.
        harness.click(
            cell_pos(1, 0),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        harness.click(
            cell_pos(0, 1),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        assert!(grids[1].selected_cell_count() > 0);
        assert_eq!(grids[0].selected_cell_count(), 1);
        let output = harness.frame(vec![egui::Event::Copy], |ui| {
            show_grids(ui, &mut grids)
        });
        assert_eq!(copied_text(&output).as_deref(), Some("2"));
    }

    #[test]
    fn right_click_inside_selection_keeps_range_and_outside_collapses() {
        let mut harness = GridHarness::new();
        let mut grids = [readonly_grid("a")];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        harness.click(corner_pos(0), egui::PointerButton::Primary, |ui| {
            show_grids(ui, &mut grids);
        });
        assert_eq!(grids[0].selected_cell_count(), 4);
        // Right-click inside the selected range keeps the range.
        let output = harness.click(
            cell_pos(0, 0),
            egui::PointerButton::Secondary,
            |ui| show_grids(ui, &mut grids),
        );
        assert_eq!(grids[0].selected_cell_count(), 4);
        assert!(accesskit_rect(&output, "导出选中区域…").is_some());
        // Escape closes the context menu.
        harness.frame(
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
            |ui| show_grids(ui, &mut grids),
        );
        // Collapse to one cell, then right-click outside that cell.
        harness.click(
            cell_pos(0, 0),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        assert_eq!(grids[0].selected_cell_count(), 1);
        harness.click(
            cell_pos(0, 1),
            egui::PointerButton::Secondary,
            |ui| show_grids(ui, &mut grids),
        );
        assert_eq!(grids[0].selected_cell_count(), 1);
        let (columns, rows) = grids[0].selected_cells().unwrap();
        assert_eq!(columns, vec!["id".to_string()]);
        assert_eq!(rows, vec![vec![DbValue::Integer(2)]]);
    }

    #[test]
    fn right_click_export_selection_opens_export_request() {
        let mut harness = GridHarness::new();
        let mut grids = [readonly_grid("a")];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        harness.click(
            cell_pos(0, 1),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        let output = harness.click(
            cell_pos(0, 1),
            egui::PointerButton::Secondary,
            |ui| show_grids(ui, &mut grids),
        );
        let item_rect = accesskit_rect(&output, "导出选中区域…")
            .expect("right-click menu must expose export action");
        harness.click(
            item_rect.center(),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        let (columns, rows) = grids[0]
            .take_export_request()
            .expect("export action must reach the grid");
        assert_eq!(columns, vec!["id".to_string()]);
        assert_eq!(rows, vec![vec![DbValue::Integer(2)]]);
    }

    #[test]
    fn right_click_view_cell_opens_activated_cell() {
        let mut harness = GridHarness::new();
        let mut grids = [readonly_grid("a")];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        let output = harness.click(
            cell_pos(0, 1),
            egui::PointerButton::Secondary,
            |ui| show_grids(ui, &mut grids),
        );
        let item_rect = accesskit_rect(&output, "查看单元格…")
            .expect("right-click menu must expose view cell action");
        harness.click(
            item_rect.center(),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        let (column, value) = grids[0]
            .take_activated_cell()
            .expect("view cell action must activate the clicked cell");
        assert_eq!(column, "id");
        assert_eq!(value, DbValue::Integer(2));
    }

    #[test]
    fn right_click_copy_region_sets_clipboard_and_toast() {
        let mut harness = GridHarness::new();
        let mut grids = [readonly_grid("a")];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        harness.click(
            cell_pos(0, 0),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        let output = harness.click(
            cell_pos(0, 0),
            egui::PointerButton::Secondary,
            |ui| show_grids(ui, &mut grids),
        );
        let item_rect = accesskit_rect(&output, "复制区域（TSV）")
            .expect("right-click menu must expose copy region action");
        let output = harness.click(
            item_rect.center(),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        assert_eq!(copied_text(&output).as_deref(), Some("1"));
        assert_eq!(
            grids[0].copy_toast.as_ref().map(|(text, _)| text.as_str()),
            Some("已复制 1 行 × 1 列")
        );
    }

    #[test]
    fn column_header_click_selects_whole_column_without_local_sort() {
        let mut harness = GridHarness::new();
        let mut grids = [readonly_grid("a")];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        let header_pos = egui::pos2(50.426, 1.0 + 13.0);
        harness.click(header_pos, egui::PointerButton::Primary, |ui| {
            show_grids(ui, &mut grids);
        });
        assert_eq!(grids[0].selected_cell_count(), 2);
        let (columns, rows) = grids[0].selected_cells().unwrap();
        assert_eq!(columns, vec!["id".to_string()]);
        assert_eq!(
            rows,
            vec![vec![DbValue::Integer(1)], vec![DbValue::Integer(2)]]
        );
    }

    #[test]
    fn clicking_outside_grid_deactivates_ctrl_a_scope() {
        let mut harness = GridHarness::new();
        let mut grids = [readonly_grid("a")];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        harness.click(
            cell_pos(0, 0),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        harness.click(
            egui::pos2(700.0, 500.0),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        press_ctrl_a(&mut harness, &mut grids);
        assert_eq!(grids[0].selected_cell_count(), 1);
    }

    #[test]
    fn long_text_preview_truncates_after_4096_chars() {
        let short = "x".repeat(4096);
        assert_eq!(long_text_preview(&short), short);
        let long = "y".repeat(4097);
        let preview = long_text_preview(&long);
        assert_eq!(preview.chars().count(), 4097);
        assert!(preview.ends_with('…'));
    }

    #[test]
    fn delete_and_f2_shortcuts_work_on_active_editable_grid() {
        let mut harness = GridHarness::new();
        let mut grids = [editable_grid()];
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        harness.click(corner_pos(0), egui::PointerButton::Primary, |ui| {
            show_grids(ui, &mut grids);
        });
        assert_eq!(grids[0].selected_cell_count(), 6);

        harness.frame(
            vec![egui::Event::Key {
                key: egui::Key::F2,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
            |ui| show_grids(ui, &mut grids),
        );
        harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        let expected_cell = egui::Id::unique((
            "dbcraft-grid-cell",
            grids[0].id,
            0,
            ColumnId(1),
        ));
        assert_eq!(harness.ctx.memory(|memory| memory.focused()), Some(expected_cell));

        harness.frame(
            vec![egui::Event::Key {
                key: egui::Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
            |ui| show_grids(ui, &mut grids),
        );
        assert!(grids[0].take_delete_request());
        assert!(!grids[0].take_delete_request());
    }

    #[test]
    fn default_column_width_and_auto_fit_clamps_follow_reference() {
        assert_eq!(clamp_auto_fit_width(10.0), 60.0);
        assert_eq!(clamp_auto_fit_width(4000.0), 1800.0);
        assert_eq!(clamp_auto_fit_width(f32::NAN), 120.0);
        assert_eq!(default_column_width("id", 1), 120.0);
        assert_eq!(default_column_width("very_long_column_name_here", 0), 290.0);
        assert_eq!(default_column_width("a", 200), 360.0);
    }

    #[test]
    fn column_header_labels_and_tooltips_match_reference() {
        assert_eq!(column_header_label("id", None, false), "id");
        assert_eq!(column_header_label("id", Some("▲1"), false), "id ▲1");
        assert_eq!(column_header_label("id", Some("▼2"), true), "id ▼2 *");
        assert_eq!(
            column_header_tooltip("id", Some("INT"), true, true),
            "id · INT · 必填 · 点击列头选中整列"
        );
        assert_eq!(
            column_header_tooltip("id", None, false, false),
            "id"
        );
    }

    #[test]
    fn typed_editor_kind_mapping_covers_reference_editors() {
        assert_eq!(
            typed_editor_kind(Some("enum('open','closed')")),
            TypedEditorKind::Enum(vec!["open".into(), "closed".into()])
        );
        assert_eq!(
            typed_editor_kind(Some("tinyint(1)")),
            TypedEditorKind::Number
        );
        assert_eq!(typed_editor_kind(Some("bit")), TypedEditorKind::Boolean);
        assert_eq!(typed_editor_kind(Some("BIGINT")), TypedEditorKind::Number);
        assert_eq!(
            typed_editor_kind(Some("decimal(10,2)")),
            TypedEditorKind::Number
        );
        assert_eq!(typed_editor_kind(Some("date")), TypedEditorKind::Date);
        assert_eq!(
            typed_editor_kind(Some("datetime")),
            TypedEditorKind::Text
        );
        assert_eq!(
            typed_editor_kind(Some("LONGTEXT")),
            TypedEditorKind::Textarea
        );
        assert_eq!(typed_editor_kind(Some("varchar(20)")), TypedEditorKind::Text);
        assert_eq!(typed_editor_kind(None), TypedEditorKind::Text);
    }

    #[test]
    fn paste_validation_reports_reference_reasons() {
        assert_eq!(pasted_value_error("", "anything"), None);
        assert_eq!(pasted_value_error("varchar(3)", "abcd"), Some("超过长度 3".into()));
        assert_eq!(pasted_value_error("varchar(3)", "abc"), None);
        assert_eq!(
            pasted_value_error("enum('a','b')", "c"),
            Some("不在枚举可选值内".into())
        );
        assert_eq!(pasted_value_error("enum('a','b')", "b"), None);
        assert_eq!(
            pasted_value_error("bit", "2"),
            Some("需要 0/1 或 true/false".into())
        );
        assert_eq!(pasted_value_error("bit", "true"), None);
        assert_eq!(pasted_value_error("int", "1.5"), Some("需要整数".into()));
        assert_eq!(pasted_value_error("int", "-12"), None);
        assert_eq!(pasted_value_error("decimal(10,2)", "abc"), Some("需要数字".into()));
        assert_eq!(pasted_value_error("decimal(10,2)", ".5"), None);
        assert_eq!(
            pasted_value_error("time", "25:00"),
            Some("需要 HH:MM[:SS] 格式".into())
        );
        assert_eq!(pasted_value_error("time", "12:34:56"), None);
        assert_eq!(
            pasted_value_error("datetime", "bad-date"),
            Some("日期时间格式无法识别".into())
        );
        assert_eq!(pasted_value_error("datetime", "2024-01-02 12:30:00"), None);
        assert_eq!(pasted_value_error("year", "24"), Some("需要四位年份".into()));
        assert_eq!(pasted_value_error("year", "2024"), None);
    }

    #[test]
    fn paste_marks_invalid_cells_and_toolbar_paste_starts_at_first_writable_column() {
        let mut grid = ResultGrid::default();
        grid.set_editable(
            "items".into(),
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
                    name: "qty".into(),
                    declared_type: Some("INTEGER".into()),
                },
                QueryColumn {
                    name: "active".into(),
                    declared_type: Some("BIT".into()),
                },
                QueryColumn {
                    name: "code".into(),
                    declared_type: Some("VARCHAR(3)".into()),
                },
            ],
            rows: vec![vec![
                DbValue::Integer(1),
                DbValue::Integer(2),
                DbValue::Integer(1),
                DbValue::Text("abc".into()),
            ]],
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        let changed = paste_table_text(&mut grid.table, 0, 2, "bad\tmaybe\tlong");
        assert_eq!(changed, 3);
        let edit = grid.table.config.edit.as_ref().unwrap();
        assert_eq!(edit.invalid.get(&(0, 2)).map(String::as_str), Some("需要整数"));
        assert_eq!(
            edit.invalid.get(&(0, 3)).map(String::as_str),
            Some("需要 0/1 或 true/false")
        );
        assert_eq!(
            edit.invalid.get(&(0, 4)).map(String::as_str),
            Some("超过长度 3")
        );

        let changed = grid.paste_clipboard_at_start("9\ttrue\tok");
        assert_eq!(changed, 3);
        let edit = grid.table.config.edit.as_ref().unwrap();
        assert_eq!(edit.buffers[&0][2], "9");
        assert_eq!(edit.buffers[&0][3], "true");
        assert_eq!(edit.buffers[&0][4], "ok");
        assert!(!edit.invalid.contains_key(&(0, 2)));
        assert!(!edit.invalid.contains_key(&(0, 3)));
        assert!(!edit.invalid.contains_key(&(0, 4)));
    }

    #[test]
    fn layout_panel_reset_button_clears_persisted_columns() {
        let mut harness = GridHarness::new();
        let mut grids = [editable_grid()];
        grids[0].set_layout_key(Some("1:main:users".into()));
        grids[0].apply_layout(&GridLayoutSettings {
            widths: BTreeMap::from([("name".to_string(), 240.0f32)]),
            hidden: vec!["note".into()],
            pinned: 1,
        });
        let output = harness.frame(vec![], |ui| show_grids(ui, &mut grids));
        assert!(
            accesskit_rect(&output, "列").is_some()
                || output.platform_output.accesskit_update.is_some()
        );
        let output = harness.click(
            egui::pos2(378.0, 25.0),
            egui::PointerButton::Primary,
            |ui| show_grids(ui, &mut grids),
        );
        let reset = accesskit_rect(&output, "重置列宽与隐藏").expect("layout reset action");
        harness.click(reset.center(), egui::PointerButton::Primary, |ui| {
            show_grids(ui, &mut grids);
        });
        assert!(grids[0].table.config.hidden.is_empty());
        assert!(grids[0].table.config.widths.is_empty());
        assert_eq!(grids[0].table.config.frozen_columns, 0);
        let (key, snapshot) = grids[0].take_layout_update().expect("reset marks dirty");
        assert_eq!(key, "1:main:users");
        assert_eq!(snapshot, GridLayoutSettings::default());
    }

    #[test]
    fn column_layout_snapshot_apply_reset_and_hide_guard() {
        let mut grid = editable_grid();
        grid.set_layout_key(Some("1:main:users".into()));
        let layout = GridLayoutSettings {
            widths: BTreeMap::from([("name".to_string(), 240.0f32)]),
            hidden: vec!["note".into()],
            pinned: 1,
        };
        grid.apply_layout(&layout);
        assert!(grid.table.config.hidden.contains(&2));
        assert_eq!(grid.table.config.widths.get(&1), Some(&240.0));
        assert_eq!(grid.table.config.frozen_columns, 1);
        assert_eq!(grid.layout_snapshot(), layout);

        grid.apply_layout_panel_action(LayoutPanelAction::SetHidden(0, true));
        assert!(grid.table.config.hidden.contains(&0));
        grid.apply_layout_panel_action(LayoutPanelAction::SetHidden(1, true));
        assert!(!grid.table.config.hidden.contains(&1));
        assert_eq!(grid.table.config.hidden.len(), 2);

        grid.apply_layout_panel_action(LayoutPanelAction::Reset);
        assert!(grid.table.config.hidden.is_empty());
        assert!(grid.table.config.widths.is_empty());
        assert_eq!(grid.table.config.frozen_columns, 0);
        let (key, snapshot) = grid.take_layout_update().expect("reset marks dirty");
        assert_eq!(key, "1:main:users");
        assert_eq!(snapshot, GridLayoutSettings::default());
        assert!(grid.take_layout_update().is_none());

        let json = serde_json::to_string(&layout).unwrap();
        let restored: GridLayoutSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, layout);
    }

    fn grid_text_pos(output: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
        fn visit(shape: &egui::Shape, needle: &str, found: &mut Option<egui::Pos2>) {
            match shape {
                egui::Shape::Text(text) => {
                    if text.galley.text() == needle {
                        *found = Some(text.pos);
                    }
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        visit(shape, needle, found);
                    }
                }
                _ => {}
            }
        }
        let mut found = None;
        for clipped in &output.shapes {
            visit(&clipped.shape, needle, &mut found);
        }
        found
    }

    fn wide_scrollable_grid() -> ResultGrid {
        let mut grid = ResultGrid::default();
        let columns = (0..14)
            .map(|c| QueryColumn {
                name: format!("column_{c:02}"),
                declared_type: Some("TEXT".into()),
            })
            .collect();
        let rows = (0..120)
            .map(|r| {
                (0..14)
                    .map(|c| DbValue::Text(format!("r{r:03}c{c:02}")))
                    .collect()
            })
            .collect();
        grid.set_result(&QueryResult {
            columns,
            rows,
            affected_rows: None,
            elapsed: std::time::Duration::ZERO,
            truncated: false,
        });
        grid
    }

    fn wheel_event(delta_y: f32, shift: bool) -> egui::Event {
        let modifiers = egui::Modifiers {
            shift,
            ..Default::default()
        };
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, delta_y),
            phase: egui::TouchPhase::Move,
            modifiers,
            source: egui::MouseWheelSource::Wheel,
        }
    }

    fn run_scroll_probe(
        ctx: &egui::Context,
        grid: &mut ResultGrid,
        time: &mut f64,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        *time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 600.0),
            )),
            time: Some(*time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            // Mirror the app theme's setting, which is intended for
            // single-axis strips and must not leak into the 2-axis grid.
            ui.style_mut().always_scroll_the_only_direction = true;
            egui::Area::new(egui::Id::unique("grid-scroll-probe"))
                .fixed_pos(egui::pos2(0.0, 0.0))
                .show(ui.ctx(), |ui| {
                    ui.set_width(420.0);
                    grid.show_sized(ui, 150.0);
                });
        });
        output.textures_delta.clear();
        output
    }

    #[test]
    fn plain_wheel_scrolls_rows_vertically_without_moving_horizontal_bar() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut grid = wide_scrollable_grid();
        let mut time = 0.0;

        // Wheel over the column header must not scroll the horizontal strip.
        run_scroll_probe(
            &ctx,
            &mut grid,
            &mut time,
            vec![egui::Event::PointerMoved(egui::pos2(200.0, 8.0))],
        );
        let output = run_scroll_probe(&ctx, &mut grid, &mut time, vec![]);
        let header_before = grid_text_pos(&output, "column_00").expect("header before");
        let row_before = grid_text_pos(&output, "r000c00").expect("row before");
        run_scroll_probe(&ctx, &mut grid, &mut time, vec![wheel_event(-3.0, false)]);
        let mut header_after = None;
        let mut row_after = None;
        for _ in 0..12 {
            let output = run_scroll_probe(&ctx, &mut grid, &mut time, vec![]);
            header_after = grid_text_pos(&output, "column_00");
            row_after = grid_text_pos(&output, "r000c00");
        }
        assert_eq!(header_after.map(|pos| pos.x), Some(header_before.x));
        assert_eq!(row_after, Some(row_before));

        // Wheel over the body scrolls rows vertically; horizontal offset stays put.
        run_scroll_probe(
            &ctx,
            &mut grid,
            &mut time,
            vec![egui::Event::PointerMoved(egui::pos2(200.0, 100.0))],
        );
        let output = run_scroll_probe(&ctx, &mut grid, &mut time, vec![]);
        let header_before = grid_text_pos(&output, "column_00").expect("header before body");
        let row2_before = grid_text_pos(&output, "r002c00").expect("row2 before");
        run_scroll_probe(&ctx, &mut grid, &mut time, vec![wheel_event(-1.0, false)]);
        let mut header_after = None;
        let mut row2_after = None;
        for _ in 0..12 {
            let output = run_scroll_probe(&ctx, &mut grid, &mut time, vec![]);
            header_after = grid_text_pos(&output, "column_00");
            row2_after = grid_text_pos(&output, "r002c00");
        }
        assert_eq!(header_after.map(|pos| pos.x), Some(header_before.x));
        let row2_after = row2_after.expect("row2 should remain visible after a small scroll");
        assert!(
            row2_after.y < row2_before.y - 1.0,
            "plain wheel must scroll rows vertically: before={row2_before:?} after={row2_after:?}"
        );
        assert!(
            (row2_after.x - row2_before.x).abs() < 0.01,
            "vertical wheel must not scroll columns horizontally: before={row2_before:?} after={row2_after:?}"
        );
    }

    #[test]
    fn shift_wheel_still_scrolls_columns_horizontally() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut grid = wide_scrollable_grid();
        let mut time = 0.0;
        run_scroll_probe(
            &ctx,
            &mut grid,
            &mut time,
            vec![egui::Event::PointerMoved(egui::pos2(200.0, 100.0))],
        );
        let output = run_scroll_probe(&ctx, &mut grid, &mut time, vec![]);
        let header_before = grid_text_pos(&output, "column_00").expect("header before");
        run_scroll_probe(&ctx, &mut grid, &mut time, vec![wheel_event(-3.0, true)]);
        let mut header_after = None;
        for _ in 0..12 {
            let output = run_scroll_probe(&ctx, &mut grid, &mut time, vec![]);
            header_after = grid_text_pos(&output, "column_00");
        }
        let moved_left = header_after.is_none_or(|pos| pos.x < header_before.x - 1.0);
        assert!(
            moved_left,
            "Shift + wheel must scroll columns horizontally: before={header_before:?} after={header_after:?}"
        );
    }
}
