mod app;
mod editor;
mod fonts;
mod grid;
mod plan;

use std::path::PathBuf;
use std::time::Instant;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let mut tab = "editor".to_string();
    let mut screenshot: Option<PathBuf> = None;
    let mut smoke = false;
    let mut rows = 100_000usize;

    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--tab" => tab = args.next().unwrap_or(tab),
            "--screenshot" => screenshot = args.next().map(PathBuf::from),
            "--smoke" => smoke = true,
            "--rows" => {
                rows = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(rows);
            }
            _ => {}
        }
    }

    let started = Instant::now();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1000.0, 650.0])
            .with_title("CraftDB Spike"),
        ..Default::default()
    };

    eframe::run_native(
        "CraftDB Spike",
        options,
        Box::new(move |cc| {
            fonts::install_cjk_font(&cc.egui_ctx);
            fonts::apply_theme(&cc.egui_ctx, true);
            Ok(Box::new(app::SpikeApp::new(
                started, &tab, screenshot, smoke, rows,
            )))
        }),
    )
}
