use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use craftdb_core::{DbValue, QueryColumn, QueryResult};
use craftdb_storage::ConnectionKind;
use eframe::egui;
use egui_extras::Column as TableColumn;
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
}

#[derive(Clone, Debug)]
struct EditConfig {
    editing: bool,
    pk_indices: Vec<usize>,
    buffers: HashMap<i64, Vec<String>>,
    dirty: HashSet<(i64, usize)>,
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

    pub fn set_result(&mut self, result: &QueryResult) {
        let columns = result.columns.clone();
        // ColumnId(0) is reserved for the hidden stable-order key. Real
        // columns start at 1 so the widget crate's default `sorted_by`
        // preserves the SQL result order instead of sorting by column 0.
        let mut table = SelectableTable::new(
            (0..columns.len())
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
        });
        table.set_config(GridConfig {
            columns: columns.clone(),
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
        }
    }

    /// Takes the edited cells and turns them into parameterized UPDATE data.
    #[cfg(test)]
    pub fn drain_edits(&mut self) -> Vec<EditRequest> {
        let requests = self.pending_edit_requests();
        self.clear_edits();
        requests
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

        let column_count = self.table.config.columns.len();
        self.table.show_ui(ui, |builder| {
            let mut builder = builder
                .striped(true)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
            for _ in 0..column_count {
                builder = builder.column(TableColumn::initial(140.0).at_least(60.0).clip(true));
            }
            builder
        });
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
        Some(ui.selectable_label(sort_order.is_some(), format!("{name}{arrow}")))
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

        if !read_only && let Some(edit) = table.config.edit.as_mut().filter(|edit| edit.editing) {
            let original = row.row_data.get(self.0).cloned().unwrap_or(DbValue::Null);
            if matches!(original, DbValue::Blob(_)) {
                return ui.add(egui::Label::new(
                    egui::RichText::new("<BLOB>").weak().italics(),
                ));
            }

            let response = {
                let buffer = edit.buffers.entry(row.id).or_insert_with(|| {
                    row.row_data
                        .iter()
                        .map(DbValue::display)
                        .collect::<Vec<_>>()
                });
                let Some(text) = buffer.get_mut(self.0) else {
                    return ui.label("?");
                };
                ui.add(
                    egui::TextEdit::singleline(text)
                        .desired_width(ui.available_width())
                        .frame(egui::Frame::NONE),
                )
            };
            if response.changed() {
                edit.dirty.insert((row.id, self.0));
            }
            return response;
        }

        let value = row.row_data.get(self.0).unwrap_or(&DbValue::Null);
        let response = match value {
            DbValue::Null => ui.add(
                egui::Label::new(egui::RichText::new("NULL").weak().italics())
                    .sense(egui::Sense::click()),
            ),
            _ => {
                let text = value.display();
                let response = ui.add(
                    egui::Label::new(text.clone())
                        .truncate()
                        .sense(egui::Sense::click()),
                );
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
        response
    }

    fn column_text(&self, row: &Vec<DbValue>) -> String {
        row.get(self.0).unwrap_or(&DbValue::Null).display()
    }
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
    use craftdb_core::QueryColumn;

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
        use craftdb_core::{Session, SqliteSession};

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
        use craftdb_core::{Session, SqliteSession};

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
