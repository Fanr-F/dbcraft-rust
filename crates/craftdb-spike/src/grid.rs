use std::time::Instant;

use eframe::egui;
use egui_extras::Column as TableColumn;
use egui_selectable_table::{
    ColumnOperations, ColumnOrdering, SelectableRow, SelectableTable, SortOrder,
};

#[derive(Clone, Debug)]
struct DemoRow {
    id: i64,
    name: String,
    amount: f64,
    status: String,
    notes: String,
    created_at: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum GridColumn {
    #[default]
    Id,
    Name,
    Amount,
    Status,
    Notes,
    CreatedAt,
}

impl GridColumn {
    fn title(self) -> &'static str {
        match self {
            Self::Id => "ID",
            Self::Name => "名称",
            Self::Amount => "金额",
            Self::Status => "状态",
            Self::Notes => "备注",
            Self::CreatedAt => "创建时间",
        }
    }
}

const ALL_COLUMNS: [GridColumn; 6] = [
    GridColumn::Id,
    GridColumn::Name,
    GridColumn::Amount,
    GridColumn::Status,
    GridColumn::Notes,
    GridColumn::CreatedAt,
];

impl ColumnOrdering<DemoRow> for GridColumn {
    fn order_by(&self, left: &DemoRow, right: &DemoRow) -> std::cmp::Ordering {
        match self {
            Self::Id => left.id.cmp(&right.id),
            Self::Name => left.name.cmp(&right.name),
            Self::Amount => left
                .amount
                .partial_cmp(&right.amount)
                .unwrap_or(std::cmp::Ordering::Equal),
            Self::Status => left.status.cmp(&right.status),
            Self::Notes => left.notes.cmp(&right.notes),
            Self::CreatedAt => left.created_at.cmp(&right.created_at),
        }
    }
}

impl ColumnOperations<DemoRow, GridColumn, ()> for GridColumn {
    fn create_header(
        &self,
        ui: &mut egui::Ui,
        sort_order: Option<SortOrder>,
        _table: &mut SelectableTable<DemoRow, GridColumn, ()>,
    ) -> Option<egui::Response> {
        let arrow = match sort_order {
            Some(SortOrder::Ascending) => " ▲",
            Some(SortOrder::Descending) => " ▼",
            None => "",
        };
        Some(ui.selectable_label(sort_order.is_some(), format!("{}{arrow}", self.title())))
    }

    fn create_table_row(
        &self,
        ui: &mut egui::Ui,
        row: &SelectableRow<DemoRow, GridColumn>,
        _column_selected: bool,
        _table: &mut SelectableTable<DemoRow, GridColumn, ()>,
    ) -> egui::Response {
        let text = self.column_text(&row.row_data);
        let label = egui::Label::new(text.clone()).truncate();
        let response = ui.add(label);
        if text.chars().count() > 24 {
            response.on_hover_text(text)
        } else {
            response
        }
    }

    fn column_text(&self, row: &DemoRow) -> String {
        match self {
            Self::Id => row.id.to_string(),
            Self::Name => row.name.clone(),
            Self::Amount => format!("{:.2}", row.amount),
            Self::Status => row.status.clone(),
            Self::Notes => row.notes.clone(),
            Self::CreatedAt => row.created_at.clone(),
        }
    }
}

pub struct GridPane {
    table: SelectableTable<DemoRow, GridColumn, ()>,
    build_ms: f64,
}

impl GridPane {
    pub fn new(rows: usize) -> Self {
        let mut pane = Self {
            table: SelectableTable::new(ALL_COLUMNS.to_vec())
                .serial_column()
                .horizontal_scroll()
                .select_full_row()
                .row_height(24.0)
                .header_height(26.0),
            build_ms: 0.0,
        };
        pane.rebuild(rows);
        pane
    }

    pub fn row_count(&self) -> usize {
        self.table.total_rows()
    }

    pub fn build_ms(&self) -> f64 {
        self.build_ms
    }

    fn rebuild(&mut self, rows: usize) {
        let started = Instant::now();
        self.table.clear_all_rows();
        for index in 0..rows {
            self.table.add_unsorted_row(DemoRow {
                id: index as i64 + 1,
                name: format!("用户{}", index + 1),
                amount: (index as f64) * 1.5,
                status: if index % 3 == 0 { "active" } else { "paused" }.to_string(),
                notes: if index % 1000 == 0 {
                    format!(
                        "这是一条用于验证长文本截断与复制的备注，行号 {index}，包含中文、English 和数字 1234567890"
                    )
                } else {
                    format!("备注 {index}")
                },
                created_at: format!("2026-12-{:02} 12:00:00", (index % 28) + 1),
            });
        }
        self.table.recreate_rows();
        self.build_ms = started.elapsed().as_secs_f64() * 1000.0;
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("查询结果网格");
            ui.separator();
            ui.label(format!("{} 行", self.row_count()));
            ui.label(format!("构建 {:.0} ms", self.build_ms));
            ui.separator();
            for count in [10_000, 100_000, 250_000] {
                if ui
                    .button(format!("重建 {} 行", format_count(count)))
                    .clicked()
                {
                    self.rebuild(count);
                }
            }
        });
        ui.separator();
        ui.label("拖拽选择单元格，Ctrl+C 复制；拖动列边界调整列宽。");

        self.table.show_ui(ui, |builder| {
            builder
                .striped(true)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(TableColumn::initial(80.0).at_least(60.0).clip(true))
                .column(TableColumn::initial(140.0).at_least(90.0).clip(true))
                .column(TableColumn::initial(100.0).at_least(80.0).clip(true))
                .column(TableColumn::initial(100.0).at_least(80.0).clip(true))
                .column(TableColumn::initial(260.0).at_least(120.0).clip(true))
                .column(TableColumn::initial(170.0).at_least(120.0).clip(true))
        });
    }
}

fn format_count(count: usize) -> String {
    if count >= 1000 {
        format!("{}k", count / 1000)
    } else {
        count.to_string()
    }
}
