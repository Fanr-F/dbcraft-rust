use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use craftdb_core::{DbValue, QueryColumn, QueryResult};
use eframe::egui;
use egui_extras::Column as TableColumn;
use egui_selectable_table::{
    ColumnOperations, ColumnOrdering, SelectableRow, SelectableTable, SortOrder,
};

#[derive(Clone, Debug, Default)]
pub struct GridConfig {
    pub columns: Vec<QueryColumn>,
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
    pub table: String,
    pub column: String,
    pub value: DbValue,
    pub primary_key: Vec<(String, DbValue)>,
}

impl EditRequest {
    pub fn sql(&self) -> String {
        let clauses: Vec<String> = self
            .primary_key
            .iter()
            .map(|(column, _)| format!("{} = ?", quote_identifier(column)))
            .collect();
        format!(
            "UPDATE {} SET {} = ? WHERE {}",
            quote_identifier(&self.table),
            quote_identifier(&self.column),
            clauses.join(" AND ")
        )
    }

    pub fn params(&self) -> Vec<DbValue> {
        let mut params = vec![self.value.clone()];
        params.extend(self.primary_key.iter().map(|(_, value)| value.clone()));
        params
    }
}

fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

pub struct ResultGrid {
    table: SelectableTable<Vec<DbValue>, ColumnId, GridConfig>,
    summary: String,
    has_result: bool,
    edit_target: Option<(String, Vec<String>)>,
    editing: bool,
}

impl Default for ResultGrid {
    fn default() -> Self {
        Self {
            table: empty_table(),
            summary: String::new(),
            has_result: false,
            edit_target: None,
            editing: false,
        }
    }
}

impl ResultGrid {
    /// Enables table editing for rows whose primary key is known.
    pub fn set_editable(&mut self, table: String, pk_columns: Vec<String>) {
        self.edit_target = Some((table, pk_columns));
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
        let mut table = SelectableTable::new((0..columns.len()).map(ColumnId).collect())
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
        });
        for row in &result.rows {
            table.add_unsorted_row(row.clone());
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

    pub fn summary(&self) -> &str {
        &self.summary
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
            .map(|row| row.row_data.clone())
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
                let Some(value) = row.row_data.get(index) else {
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

    /// Takes the edited cells and turns them into parameterized UPDATE data.
    pub fn drain_edits(&mut self) -> Vec<EditRequest> {
        let Some((table_name, pk_columns)) = self.edit_target.clone() else {
            return Vec::new();
        };
        let columns = self.table.config.columns.clone();
        let mut pending = Vec::new();

        if let Some(edit) = self.table.config.edit.as_mut() {
            if !edit.editing {
                return Vec::new();
            }
            let dirty: Vec<(i64, usize)> = edit.dirty.drain().collect();
            for (row_id, column) in dirty {
                if let Some(text) = edit
                    .buffers
                    .get(&row_id)
                    .and_then(|buffer| buffer.get(column))
                    .cloned()
                {
                    pending.push((row_id, column, text));
                }
            }
        }

        let mut requests = Vec::new();
        for (row_id, column_index, text) in pending {
            let Some(row) = self.table.get_all_rows().get(&row_id) else {
                continue;
            };
            let Some(column) = columns.get(column_index) else {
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
                let Some(value) = row.row_data.get(index) else {
                    missing = true;
                    break;
                };
                primary_key.push((pk_name.clone(), value.clone()));
            }
            if missing {
                continue;
            }

            requests.push(EditRequest {
                table: table_name.clone(),
                column: column.name.clone(),
                value: parse_edit_value(&text, original),
                primary_key,
            });
        }

        requests
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if !self.has_result {
            ui.weak("执行查询后显示结果");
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
        let name = table
            .config
            .columns
            .get(self.0)
            .map(|column| column.name.as_str())
            .unwrap_or("?");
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

        if !read_only {
            if let Some(edit) = table.config.edit.as_mut().filter(|edit| edit.editing) {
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
        }

        let value = row.row_data.get(self.0).unwrap_or(&DbValue::Null);
        match value {
            DbValue::Null => ui.add(egui::Label::new(
                egui::RichText::new("NULL").weak().italics(),
            )),
            _ => {
                let text = value.display();
                let response = ui.add(egui::Label::new(text.clone()).truncate());
                if text.chars().count() > 24 {
                    response.on_hover_text(text)
                } else {
                    response
                }
            }
        }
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
        grid.set_editable("users".into(), vec!["id".into()]);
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
            .or_insert_with(|| vec!["1".into(), "old".into()])[1] = "new".into();
        edit.dirty.insert((0, 1));

        let requests = grid.drain_edits();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].table, "users");
        assert_eq!(requests[0].column, "name");
        assert_eq!(requests[0].value, DbValue::Text("new".into()));
        assert_eq!(
            requests[0].primary_key,
            vec![("id".to_string(), DbValue::Integer(1))]
        );
    }

    #[test]
    fn selected_rows_expose_primary_keys() {
        let mut grid = ResultGrid::default();
        grid.set_editable("users".into(), vec!["id".into()]);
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
        grid.set_editable("users".into(), vec!["id".into()]);
        grid.set_editing(true);
        grid.set_result(&result);
        let edit = grid.table.config.edit.as_mut().unwrap();
        edit.buffers
            .entry(0)
            .or_insert_with(|| vec!["1".into(), "old".into()])[1] = "new".into();
        edit.dirty.insert((0, 1));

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
        assert_eq!(grid.rows().len(), 2);
        assert_eq!(grid.row_count(), 2);
    }
}
