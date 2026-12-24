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
