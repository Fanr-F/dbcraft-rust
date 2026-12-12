mod app;
mod fonts;
mod metadata;
mod paths;
mod plan_view;
mod query;
mod result_grid;
mod screenshot;
mod sql_assist;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1000.0, 650.0])
            .with_title("CraftDB"),
        ..Default::default()
    };

    eframe::run_native(
        "CraftDB",
        options,
        Box::new(|cc| Ok(Box::new(app::CraftDbApp::new(cc)))),
    )
}
