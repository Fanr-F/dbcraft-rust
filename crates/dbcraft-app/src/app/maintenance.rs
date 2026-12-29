//! Update checks, metadata refresh and local data backup/restore/reset helpers.

use super::*;

const DATA_FILES: [&str; 4] = [
    "settings.json",
    "history.db",
    "connections.json",
    "drafts.json",
];
const LEGACY_HISTORY_FILE: &str = "history.json";

impl DbCraftApp {
    pub(super) fn poll_update(&mut self) {
        let Some(job) = self.update_job.take() else {
            return;
        };
        match job {
            UpdateJob::Checking(receiver) => match receiver.try_recv() {
                Ok(Ok(manifest)) => {
                    let newer = update::is_newer(&manifest.version, VERSION);
                    let version = manifest.version.clone();
                    self.update_manifest = Some(manifest);
                    self.update_error = None;
                    if newer {
                        self.show_update = true;
                        self.status = format!("发现新版本 {version}（当前 {VERSION}）");
                    } else if self.update_manual {
                        self.show_update = true;
                        self.status = "当前已是最新版本".into();
                    } else {
                        self.status = "当前已是最新版本".into();
                    }
                }
                Ok(Err(error)) => {
                    if self.update_manual {
                        self.show_update = true;
                    }
                    self.status = format!("检查更新失败：{error}");
                    self.update_error = Some(error);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.update_job = Some(UpdateJob::Checking(receiver));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if self.update_manual {
                        self.show_update = true;
                    }
                    self.update_error = Some("检查更新线程异常退出".into());
                }
            },
            UpdateJob::Downloading(receiver) => match receiver.try_recv() {
                Ok(Ok(path)) => {
                    self.update_error = None;
                    self.status = format!("更新已下载：{}", path.display());
                    self.update_downloaded = Some(path);
                }
                Ok(Err(error)) => {
                    self.status = format!("下载更新失败：{error}");
                    self.update_error = Some(error);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.update_job = Some(UpdateJob::Downloading(receiver));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.update_error = Some("下载更新线程异常退出".into());
                }
            },
        }
    }

    pub(super) fn start_update_check(&mut self, manual: bool) {
        if self.update_job.is_some() {
            if manual {
                self.show_update = true;
            }
            return;
        }
        let url = self.settings.update_manifest_url.trim().to_string();
        if url.is_empty() {
            self.update_manual = manual;
            self.update_error = Some("请在设置中填写更新清单地址".into());
            self.show_update = true;
            return;
        }
        self.update_manual = manual;
        self.update_manifest = None;
        self.update_error = None;
        self.update_downloaded = None;
        self.update_manifest_source = url.clone();
        if manual {
            self.show_update = true;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = update::fetch_text(&url, 256 * 1024)
                .and_then(|text| update::parse_manifest(&text));
            let _ = sender.send(result);
        });
        self.update_job = Some(UpdateJob::Checking(receiver));
    }

    pub(super) fn start_update_download(&mut self) {
        if self.update_job.is_some() {
            return;
        }
        let Some(manifest) = self.update_manifest.clone() else {
            self.update_error = Some("请先检查更新".into());
            return;
        };
        let Some(url) = manifest
            .url
            .clone()
            .filter(|url| !url.trim().is_empty())
        else {
            self.update_error = Some("更新清单没有提供下载地址".into());
            return;
        };
        if let Err(error) = update::parse_url(&url) {
            self.update_error = Some(error);
            return;
        }
        let destination = update::download_path(&self.data_dir, &manifest.version);
        self.update_error = None;
        self.update_downloaded = None;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = update::download_update(&url, &destination);
            let _ = sender.send(result);
        });
        self.update_job = Some(UpdateJob::Downloading(receiver));
    }

    pub(super) fn install_downloaded_update(&mut self, ctx: &egui::Context) {
        let Some(new_exe) = self.update_downloaded.clone() else {
            self.update_error = Some("还没有下载更新文件".into());
            return;
        };
        if !new_exe.exists() {
            self.update_error = Some(format!("更新文件不存在：{}", new_exe.display()));
            return;
        }
        let target = match std::env::current_exe() {
            Ok(path) => path,
            Err(error) => {
                self.update_error = Some(format!("无法确定当前程序路径：{error}"));
                return;
            }
        };
        let script_dir = self.data_dir.join("updates");
        match update::launch_installer(&script_dir, &new_exe, &target) {
            Ok(_) => {
                self.status = "正在安装更新并重启 DBCraft…".into();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(error) => {
                self.update_error = Some(error);
            }
        }
    }

    pub(super) fn show_update_window(&mut self, ctx: &egui::Context) {
        if !self.show_update {
            return;
        }
        let mut open = self.show_update;
        let mut close = false;
        let mut check = false;
        let mut download = false;
        let mut install = false;
        let mut open_url: Option<String> = None;
        let error = self.update_error.clone();
        let manifest = self.update_manifest.clone();
        let downloaded = self.update_downloaded.clone();
        let source = self.update_manifest_source.clone();
        let checking = matches!(self.update_job, Some(UpdateJob::Checking(_)));
        let downloading = matches!(self.update_job, Some(UpdateJob::Downloading(_)));
        let busy = self.update_job.is_some();

        reference_window("检查更新")
            .open(&mut open)
            .default_width(560.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("当前版本");
                    ui.strong(VERSION);
                });
                if !source.is_empty() {
                    ui.weak(format!("更新清单：{source}"));
                }
                if let Some(error) = &error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                if checking {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("正在检查更新…");
                    });
                } else if downloading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("正在下载更新…");
                    });
                }
                if let Some(manifest) = &manifest {
                    let newer = update::is_newer(&manifest.version, VERSION);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("最新版本");
                        ui.strong(&manifest.version);
                        if newer {
                            ui.colored_label(
                                egui::Color32::from_rgb(120, 200, 120),
                                "有新版本可用",
                            );
                        } else {
                            ui.label("已是最新版本");
                        }
                    });
                    if !manifest.notes.trim().is_empty() {
                        ui.weak("更新说明");
                        egui::ScrollArea::vertical()
                            .max_height(180.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(manifest.notes.as_str())
                                        .wrap()
                                        .selectable(true),
                                );
                            });
                    }
                    if newer {
                        ui.separator();
                        if let Some(path) = &downloaded {
                            ui.weak(format!("已下载：{}", path.display()));
                            ui.label("安装会用新版本替换当前程序并重启 DBCraft。");
                            if ui.button("安装并重启").clicked() {
                                install = true;
                            }
                        } else if manifest
                            .url
                            .as_deref()
                            .is_some_and(|url| !url.trim().is_empty())
                        {
                            if ui.add_enabled(!busy, egui::Button::new("下载更新")).clicked() {
                                download = true;
                            }
                        } else {
                            ui.weak("更新清单没有提供下载地址");
                        }
                    }
                    let page = manifest
                        .page_url
                        .clone()
                        .filter(|url| !url.trim().is_empty())
                        .or_else(|| manifest.url.clone().filter(|url| !url.trim().is_empty()));
                    if let Some(page) = page
                        && ui.button("打开发布页").clicked()
                    {
                        open_url = Some(page);
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy, egui::Button::new("重新检查")).clicked() {
                        check = true;
                    }
                    if ui.button("关闭").clicked() {
                        close = true;
                    }
                });
            });

        self.show_update = open && !close;
        if let Some(url) = open_url {
            ctx.open_url(egui::OpenUrl::new_tab(url));
        }
        if check {
            self.start_update_check(true);
        }
        if download {
            self.start_update_download();
        }
        if install {
            self.install_downloaded_update(ctx);
        }
    }

    pub(super) fn refresh_all_metadata(&mut self) {
        for profile in self.connections.list().to_vec() {
            if matches!(profile.kind, ConnectionKind::Mysql | ConnectionKind::Mssql) {
                self.refresh_metadata(profile.id);
            }
        }
    }

    /// Top-bar refresh action: reconnects/refreshes every connection's
    /// object tree and reloads the active table page when there is one.
    pub(super) fn refresh_all_objects(&mut self) {
        let profiles = self.connections.list().to_vec();
        for profile in &profiles {
            self.refresh_metadata(profile.id);
        }
        if let Some(index) = self.active_tab
            && self
                .tabs
                .get(index)
                .is_some_and(|tab| tab.table.is_some() && tab.job.is_none())
        {
            self.run_table_query(index);
        }
        self.status = "已刷新全部连接与对象树".into();
    }

    pub(super) fn backup_data_files(&mut self) -> String {
        let Some(root) = rfd::FileDialog::new()
            .set_title("选择备份目录")
            .pick_folder()
        else {
            return "已取消备份。".into();
        };
        let destination = root.join(format!("DBCraft-backup-{}", now_millis()));
        if let Err(error) = std::fs::create_dir_all(&destination) {
            return format!("创建备份目录失败：{error}");
        }
        let mut copied = 0usize;
        for name in DATA_FILES {
            let source = self.data_dir.join(name);
            if !source.is_file() {
                continue;
            }
            if let Err(error) = std::fs::copy(&source, destination.join(name)) {
                return format!("备份 {name} 失败：{error}");
            }
            copied += 1;
        }
        format!("已备份 {copied} 个文件到 {}", destination.display())
    }

    pub(super) fn restore_data_files(&mut self) -> String {
        let Some(source_dir) = rfd::FileDialog::new()
            .set_title("选择备份目录")
            .pick_folder()
        else {
            return "已取消恢复。".into();
        };
        let has_any = DATA_FILES
            .iter()
            .any(|name| source_dir.join(name).is_file())
            || source_dir.join(LEGACY_HISTORY_FILE).is_file();
        if !has_any {
            return "所选目录没有可恢复的数据文件。".into();
        }
        let confirmed = rfd::MessageDialog::new()
            .set_title("恢复备份")
            .set_description("恢复备份会覆盖当前连接、查询历史、草稿与设置，并关闭所有标签。继续吗？")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;
        if !confirmed {
            return "已取消恢复。".into();
        }
        let pre_restore = self
            .data_dir
            .join("backups")
            .join(format!("pre-restore-{}", now_millis()));
        let _ = std::fs::create_dir_all(&pre_restore);
        for name in DATA_FILES.into_iter().chain([LEGACY_HISTORY_FILE]) {
            let current = self.data_dir.join(name);
            if current.is_file() {
                let _ = std::fs::copy(&current, pre_restore.join(name));
            }
        }
        let mut restored = 0usize;
        for name in DATA_FILES {
            let source = source_dir.join(name);
            if name == "history.db" && !source.is_file() {
                // Backups created before history moved to SQLite only contain
                // `history.json`; restore it so startup migrates it in place.
                let legacy_source = source_dir.join(LEGACY_HISTORY_FILE);
                if legacy_source.is_file() {
                    if let Err(error) =
                        std::fs::copy(&legacy_source, self.data_dir.join(LEGACY_HISTORY_FILE))
                    {
                        return format!("恢复 {LEGACY_HISTORY_FILE} 失败：{error}");
                    }
                    let db = self.data_dir.join("history.db");
                    if db.is_file()
                        && let Err(error) = std::fs::remove_file(&db)
                    {
                        return format!("恢复 history.db 失败：{error}");
                    }
                    restored += 1;
                }
                continue;
            }
            if !source.is_file() {
                continue;
            }
            if let Err(error) = std::fs::copy(&source, self.data_dir.join(name)) {
                return format!("恢复 {name} 失败：{error}");
            }
            if name == "history.db" {
                let _ = std::fs::remove_file(self.data_dir.join(LEGACY_HISTORY_FILE));
            }
            restored += 1;
        }
        self.reload_data_from_disk();
        format!(
            "已恢复 {restored} 个数据文件并重新加载（恢复前备份：{}）",
            pre_restore.display()
        )
    }

    pub(super) fn reset_all_data(&mut self) -> String {
        let confirmed = rfd::MessageDialog::new()
            .set_title("重置应用数据")
            .set_description("将删除所有已保存连接、清空查询历史并恢复默认设置。此操作不可撤销。继续吗？")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;
        if !confirmed {
            return "已取消重置。".into();
        }
        for name in DATA_FILES.into_iter().chain([LEGACY_HISTORY_FILE]) {
            let path = self.data_dir.join(name);
            if path.is_file() {
                let _ = std::fs::remove_file(path);
            }
        }
        self.close_all_tabs();
        self.settings = AppSettings::default();
        self.connections = ConnectionStore::default();
        self.history = HistoryStore::default();
        self.history_query_cache = None;
        self.server_configs.clear();
        self.metadata.clear();
        self.draft_signature.clear();
        self.draft_dirty_since = None;
        self.history_masked = self.settings.history_mask;
        dbcraft_core::set_connect_timeout_ms(self.settings.connect_timeout_ms as u64);
        self.completion_runtime.update(
            self.settings.completion_enabled,
            self.settings.completion_auto_trigger,
            self.settings.completion_table_alias,
            self.settings.completion_delay_ms,
        );
        self.save_settings();
        self.save_history();
        self.save_connections();
        self.apply_theme();
        self.status = "已重置应用数据".into();
        "已重置应用数据。".into()
    }

    pub(super) fn reload_data_from_disk(&mut self) {
        self.close_all_tabs();
        self.settings = AppSettings::load_or_default(paths::settings_path(&self.data_dir));
        self.settings.normalize();
        self.connections =
            ConnectionStore::load_or_default(paths::connections_path(&self.data_dir));
        self.history = HistoryStore::load_or_default(paths::history_path(&self.data_dir));
        self.history_query_cache = None;
        self.server_configs.clear();
        self.metadata.clear();
        self.load_saved_passwords();
        self.load_all_metadata();
        if let Ok(drafts) = DraftStore::load(paths::drafts_path(&self.data_dir)) {
            self.restore_drafts(drafts.drafts);
        }
        self.history_masked = self.settings.history_mask;
        self.completion_runtime.update(
            self.settings.completion_enabled,
            self.settings.completion_auto_trigger,
            self.settings.completion_table_alias,
            self.settings.completion_delay_ms,
        );
        dbcraft_core::set_connect_timeout_ms(self.settings.connect_timeout_ms as u64);
        self.apply_theme();
    }
}
