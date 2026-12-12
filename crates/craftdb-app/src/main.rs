mod fonts;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 600.0])
            .with_title("CraftDB"),
        ..Default::default()
    };

    eframe::run_native(
        "CraftDB",
        options,
        Box::new(|cc| {
            fonts::install_cjk_font(&cc.egui_ctx);
            fonts::apply_theme(&cc.egui_ctx, true);
            Ok(Box::new(CraftDbApp::default()))
        }),
    )
}

#[derive(Default)]
struct CraftDbApp {
    tab: MainTab,
    dark: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum MainTab {
    #[default]
    Query,
    TableData,
}

impl eframe::App for CraftDbApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("文件", |ui| {
                    ui.label("导入 / 导出（待实现）");
                });
                ui.menu_button("连接", |ui| {
                    ui.label("新建连接（待实现）");
                });
                ui.menu_button("帮助", |ui| {
                    ui.label("CraftDB 0.1.0");
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .selectable_label(self.dark, if self.dark { "深色" } else { "浅色" })
                        .clicked()
                    {
                        self.dark = !self.dark;
                        fonts::apply_theme(ui.ctx(), self.dark);
                    }
                });
            });
        });

        egui::Panel::left("objects")
            .resizable(true)
            .default_size(250.0)
            .show(ui, |ui| {
                ui.heading("对象树");
                ui.separator();
                ui.label("连接（待实现）");
                ui.add_space(8.0);
                ui.label("SQLite / MySQL / MariaDB / MSSQL");
            });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("就绪");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label("0.1.0");
                });
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, MainTab::Query, "查询 1");
                ui.selectable_value(&mut self.tab, MainTab::TableData, "表数据");
            });
            ui.separator();
            match self.tab {
                MainTab::Query => {
                    ui.label("SQL 编辑器将在下一步接入（egui-pop-editors）。");
                }
                MainTab::TableData => {
                    ui.label("表数据网格将在下一步接入（egui-selectable-table）。");
                }
            }
        });
    }
}
