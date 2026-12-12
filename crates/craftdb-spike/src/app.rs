use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;

use crate::editor::EditorPane;
use crate::fonts;
use crate::grid::GridPane;
use crate::plan::PlanPane;

pub struct SpikeApp {
    tab: Tab,
    editor: EditorPane,
    grid: GridPane,
    plan: PlanPane,
    started: Instant,
    first_frame_ms: Option<f64>,
    average_frame_ms: f64,
    dark: bool,
    frame_count: u64,
    screenshot: Option<PathBuf>,
    screenshot_requested: bool,
    smoke: bool,
    steady_total_ms: f64,
    steady_frames: u64,
    metrics_printed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Editor,
    Grid,
    Plan,
    Metrics,
}

impl SpikeApp {
    pub fn new(
        started: Instant,
        initial_tab: &str,
        screenshot: Option<PathBuf>,
        smoke: bool,
        rows: usize,
    ) -> Self {
        let tab = match initial_tab {
            "grid" => Tab::Grid,
            "plan" => Tab::Plan,
            "metrics" => Tab::Metrics,
            _ => Tab::Editor,
        };
        Self {
            tab,
            editor: EditorPane::new(),
            grid: GridPane::new(rows),
            plan: PlanPane::new(),
            started,
            first_frame_ms: None,
            average_frame_ms: 0.0,
            dark: true,
            frame_count: 0,
            screenshot,
            screenshot_requested: false,
            smoke,
            steady_total_ms: 0.0,
            steady_frames: 0,
            metrics_printed: false,
        }
    }

    fn sample_frame(&mut self, ctx: &egui::Context) {
        let frame_ms = ctx.input(|input| input.stable_dt as f64) * 1000.0;
        if self.first_frame_ms.is_none() {
            self.first_frame_ms = Some(self.started.elapsed().as_secs_f64() * 1000.0);
        }
        if self.average_frame_ms == 0.0 {
            self.average_frame_ms = frame_ms;
        } else {
            self.average_frame_ms = self.average_frame_ms * 0.9 + frame_ms * 0.1;
        }
        if self.frame_count > 15 {
            self.steady_total_ms += frame_ms;
            self.steady_frames += 1;
        }
    }

    fn steady_frame_ms(&self) -> f64 {
        if self.steady_frames == 0 {
            0.0
        } else {
            self.steady_total_ms / self.steady_frames as f64
        }
    }
}

impl eframe::App for SpikeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame_count += 1;
        self.sample_frame(ui.ctx());
        if self.smoke || self.screenshot.is_some() {
            ui.ctx().request_repaint();
        }

        egui::Panel::top("spike-tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("CraftDB Spike");
                ui.separator();
                ui.selectable_value(&mut self.tab, Tab::Editor, "1 查询编辑");
                ui.selectable_value(&mut self.tab, Tab::Grid, "2 结果网格");
                ui.selectable_value(&mut self.tab, Tab::Plan, "3 执行计划");
                ui.selectable_value(&mut self.tab, Tab::Metrics, "4 指标");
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

        egui::Panel::bottom("spike-status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "启动 {:.0} ms | 平均帧 {:.1} ms | 网格 {} 行",
                    self.first_frame_ms.unwrap_or_default(),
                    self.average_frame_ms,
                    self.grid.row_count()
                ));
                ui.separator();
                ui.label("SQLite 内存库 / 0.37 控件栈");
            });
        });

        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Editor => self.editor.show(ui),
            Tab::Grid => self.grid.show(ui),
            Tab::Plan => self.plan.show(ui),
            Tab::Metrics => self.show_metrics(ui),
        });

        if self.frame_count == 20 {
            if let Some(path) = self.screenshot.clone() {
                if !self.screenshot_requested {
                    self.screenshot_requested = true;
                    ui.ctx().request_screenshot(move |image| {
                        if let Err(error) = save_png(&path, &image) {
                            eprintln!("screenshot failed: {error}");
                        }
                    });
                }
            }
        }

        if self.smoke && self.frame_count >= 45 {
            if !self.metrics_printed {
                self.metrics_printed = true;
                self.print_metrics();
            }
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl SpikeApp {
    fn print_metrics(&self) {
        println!(
            "first_frame_ms={:.1} avg_frame_ms={:.2} steady_frame_ms={:.2} grid_rows={} grid_build_ms={:.1} plan_nodes={}",
            self.first_frame_ms.unwrap_or_default(),
            self.average_frame_ms,
            self.steady_frame_ms(),
            self.grid.row_count(),
            self.grid.build_ms(),
            self.plan.node_count()
        );
    }

    fn show_metrics(&mut self, ui: &mut egui::Ui) {
        ui.heading("Spike 指标");
        ui.add_space(8.0);
        egui::Grid::new("metrics")
            .num_columns(2)
            .spacing([24.0, 6.0])
            .show(ui, |ui| {
                ui.label("首帧耗时");
                ui.label(format!("{:.0} ms", self.first_frame_ms.unwrap_or_default()));
                ui.end_row();
                ui.label("平均帧时间");
                ui.label(format!("{:.1} ms", self.average_frame_ms));
                ui.end_row();
                ui.label("稳态帧时间（第 16 帧后）");
                ui.label(format!("{:.1} ms", self.steady_frame_ms()));
                ui.end_row();
                ui.label("网格当前行数");
                ui.label(self.grid.row_count().to_string());
                ui.end_row();
                ui.label("网格构建耗时");
                ui.label(format!("{:.0} ms", self.grid.build_ms()));
                ui.end_row();
                ui.label("执行计划节点");
                ui.label(self.plan.node_count().to_string());
                ui.end_row();
                ui.label("egui 版本");
                ui.label("0.37");
                ui.end_row();
                ui.label("编辑器");
                ui.label("egui-pop-editors 0.24");
                ui.end_row();
                ui.label("网格");
                ui.label("egui-selectable-table 0.9");
                ui.end_row();
                ui.label("执行计划图");
                ui.label("egui-snarl 0.13");
                ui.end_row();
            });
        ui.add_space(12.0);
        ui.label(
            "指标用于技术选型：启动、帧时间、10 万行网格、中文渲染、补全弹窗。\
             正式版本会把这份页面替换为真实的状态面板。",
        );
    }
}

fn save_png(path: &Path, image: &egui::ColorImage) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    let mut encoder = png::Encoder::new(
        BufWriter::new(file),
        image.size[0] as u32,
        image.size[1] as u32,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| io::Error::other(error.to_string()))?;
    let mut rgba = Vec::with_capacity(image.pixels.len() * 4);
    for pixel in &image.pixels {
        let [red, green, blue, alpha] = pixel.to_array();
        rgba.extend_from_slice(&[red, green, blue, alpha]);
    }
    writer
        .write_image_data(&rgba)
        .map_err(|error| io::Error::other(error.to_string()))?;
    Ok(())
}
