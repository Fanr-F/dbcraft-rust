//! Database export orchestration and background export jobs.

use super::*;

impl DbCraftApp {
    pub(super) fn switch_tab_database(&mut self, index: usize, database: String) {
        let Some((kind, connection_id, busy)) = self
            .tabs
            .get(index)
            .map(|tab| (tab.kind, tab.connection_id, tab.job.is_some()))
        else {
            return;
        };
        if busy || kind == ConnectionKind::Sqlite {
            return;
        }
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        let use_sql = match kind {
            ConnectionKind::Mssql => format!("USE [{}];", database.replace(']', "]]")),
            _ => format!("USE `{}`;", database.replace('`', "``")),
        };
        match session.execute(&use_sql, 1) {
            Ok(_) => {
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.completion_database = Some(database.clone());
                }
                self.apply_current_database(connection_id, database);
            }
            Err(error) => {
                self.status = format!("切换数据库失败：{error}");
            }
        }
    }

    pub(super) fn apply_current_database(&mut self, connection_id: u64, database: String) {
        let Some((kind, name)) = self
            .connections
            .get(connection_id)
            .map(|profile| (profile.kind, profile.name.clone()))
        else {
            return;
        };
        if kind == ConnectionKind::Sqlite {
            return;
        }
        if let Some(profile) = self.connections.get_mut(connection_id) {
            profile.database = Some(database.clone());
        }
        match self.server_configs.get_mut(&connection_id) {
            Some(ServerConfig::Mysql(config)) => config.database = Some(database.clone()),
            Some(ServerConfig::Mssql(config)) => config.database = Some(database.clone()),
            _ => {}
        }
        if let Some(metadata) = self.metadata.get_mut(&connection_id) {
            metadata.current_database = Some(database.clone());
        }
        self.save_connections();
        self.refresh_metadata(connection_id);
        self.sync_completion_catalogs();
        self.status = format!("{name} 当前库已切换为 {database}");
    }

    pub(super) fn open_export_dialog(&mut self, connection_id: u64, database: Option<String>) {
        if self.export_job.is_some() {
            self.status = "已有导出任务在进行".into();
            return;
        }
        let kind = self
            .connections
            .get(connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let filterable = kind == ConnectionKind::Sqlite || database.is_some();
        let mut tables = Vec::new();
        let mut views = Vec::new();
        let mut routines = Vec::new();
        let mut triggers = Vec::new();
        if let Some(metadata) = self.metadata.get(&connection_id) {
            let in_scope = |item_database: Option<&str>| match kind {
                ConnectionKind::Sqlite => true,
                _ => match (database.as_deref(), item_database) {
                    (Some(scope), Some(item)) => scope.eq_ignore_ascii_case(item),
                    (Some(_), None) => false,
                    (None, _) => true,
                },
            };
            for table in metadata.tables.iter().filter(|table| in_scope(table.database.as_deref()))
            {
                tables.push(table.name.clone());
                triggers.extend(table.triggers.iter().map(|trigger| trigger.name.clone()));
            }
            views.extend(
                metadata
                    .views
                    .iter()
                    .filter(|view| in_scope(view.database.as_deref()))
                    .map(|view| view.name.clone()),
            );
            routines.extend(
                metadata
                    .routines
                    .iter()
                    .filter(|routine| in_scope(routine.database.as_deref()))
                    .map(|routine| routine.name.clone()),
            );
        }
        // SQLite metadata does not cache triggers, so read their names from
        // the schema for the export dialog.
        if kind == ConnectionKind::Sqlite
            && filterable
            && let Some(target) = self
                .connections
                .get(connection_id)
                .map(|profile| profile.target.clone())
            && let Ok(session) = SqliteSession::open(&target)
            && let Ok(result) = session.execute(
                "SELECT name FROM sqlite_schema \
                 WHERE type = 'trigger' AND name NOT LIKE 'sqlite_%' ORDER BY name",
                10_000,
            )
        {
            triggers.extend(result.rows.iter().filter_map(|row| match row.first() {
                Some(DbValue::Text(name)) => Some(name.clone()),
                _ => None,
            }));
        }
        for list in [&mut tables, &mut views, &mut routines, &mut triggers] {
            list.sort();
            list.dedup();
        }
        self.export_dialog = Some(ExportDraft {
            connection_id,
            database,
            mode: ExportMode::SchemaAndData,
            format: ExportFormat::Sql,
            tables,
            views,
            routines,
            triggers,
            selection: crate::features::db_export::ExportSelection::default(),
            filterable,
        });
    }

    pub(super) fn export_database_sql(
        &mut self,
        connection_id: u64,
        database: Option<String>,
        mode: ExportMode,
        selection: crate::features::db_export::ExportSelection,
    ) {
        if self.export_job.is_some() {
            self.status = "已有导出任务在进行".into();
            return;
        }
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let server = match profile.kind {
            ConnectionKind::Sqlite => None,
            ConnectionKind::Mysql => match self.server_configs.get(&connection_id).cloned() {
                Some(config @ ServerConfig::Mysql(_)) => Some(config),
                _ => None,
            },
            ConnectionKind::Mssql => match self.server_configs.get(&connection_id).cloned() {
                Some(config @ ServerConfig::Mssql(_)) => Some(config),
                _ => None,
            },
        };
        if !matches!(profile.kind, ConnectionKind::Sqlite) && server.is_none() {
            self.status = format!(
                "该 {} 连接缺少密码，请重新编辑连接",
                profile.kind.label()
            );
            return;
        }
        let stem = match profile.kind {
            ConnectionKind::Sqlite => Path::new(&profile.target)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("database")
                .to_string(),
            _ => database
                .clone()
                .filter(|database| !database.is_empty())
                .or_else(|| {
                    profile
                        .database
                        .clone()
                        .filter(|database| !database.is_empty())
                })
                .unwrap_or_else(|| profile.name.clone()),
        };
        let stem = crate::features::db_export::safe_file_stem(&stem);
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{stem}.sql"))
            .add_filter("SQL 文件", &["sql"])
            .set_title("导出数据库 SQL")
            .save_file()
        else {
            return;
        };
        self.start_database_export(connection_id, database, path, mode, selection);
    }

    pub(super) fn resolve_data_export_tables(
        &self,
        connection_id: u64,
        database: Option<&str>,
        names: &[(bool, String)],
    ) -> Vec<crate::features::db_export::DataExportTable> {
        let metadata = self.metadata.get(&connection_id);
        names
            .iter()
            .map(|(is_view, name)| {
                let resolved = metadata.and_then(|metadata| {
                    let list = if *is_view {
                        &metadata.views
                    } else {
                        &metadata.tables
                    };
                    list.iter().find(|table| {
                        table.name.eq_ignore_ascii_case(name)
                            && match database {
                                Some(database) => table
                                    .database
                                    .as_deref()
                                    .is_some_and(|item| item.eq_ignore_ascii_case(database)),
                                None => true,
                            }
                    })
                });
                match resolved {
                    Some(table) => crate::features::db_export::DataExportTable {
                        database: table.database.clone(),
                        schema: table.schema.clone(),
                        name: table.name.clone(),
                    },
                    None => crate::features::db_export::DataExportTable {
                        database: database.map(str::to_string),
                        schema: None,
                        name: name.clone(),
                    },
                }
            })
            .collect()
    }

    pub(super) fn export_database_data(
        &mut self,
        connection_id: u64,
        database: Option<String>,
        format: crate::features::db_export::DataExportFormat,
        tables: Vec<crate::features::db_export::DataExportTable>,
    ) {
        let _ = database;
        if self.export_job.is_some() {
            self.status = "已有导出任务在进行".into();
            return;
        }
        if tables.is_empty() {
            self.status = "请选择至少一个表或视图".into();
            return;
        }
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let server = match profile.kind {
            ConnectionKind::Sqlite => None,
            ConnectionKind::Mysql => match self.server_configs.get(&connection_id).cloned() {
                Some(config @ ServerConfig::Mysql(_)) => Some(config),
                _ => None,
            },
            ConnectionKind::Mssql => match self.server_configs.get(&connection_id).cloned() {
                Some(config @ ServerConfig::Mssql(_)) => Some(config),
                _ => None,
            },
        };
        if !matches!(profile.kind, ConnectionKind::Sqlite) && server.is_none() {
            self.status = format!(
                "该 {} 连接缺少密码，请重新编辑连接",
                profile.kind.label()
            );
            return;
        }
        let extension = format.extension();
        let destination = if tables.len() == 1 {
            let stem = crate::features::db_export::safe_file_stem(&tables[0].name);
            let Some(path) = rfd::FileDialog::new()
                .set_file_name(format!("{stem}.{extension}"))
                .add_filter(format.label(), &[extension])
                .set_title("导出表数据")
                .save_file()
            else {
                return;
            };
            path
        } else {
            let Some(directory) = rfd::FileDialog::new()
                .set_title("选择表数据导出目录")
                .pick_folder()
            else {
                return;
            };
            directory
        };
        let target = profile.target.clone();
        let kind = profile.kind;
        let ctx = self.ctx.clone();
        let thread_destination = destination.clone();
        let table_list = tables;
        let (sender, receiver) = std::sync::mpsc::channel();
        let reporter = std::sync::Arc::new(crate::features::db_export::ExportReporter::new());
        let thread_reporter = reporter.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                match kind {
                    ConnectionKind::Sqlite => {
                        let session =
                            SqliteSession::open(&target).map_err(|error| error.to_string())?;
                        crate::features::db_export::write_table_data_files(
                            &session,
                            kind,
                            &table_list,
                            format,
                            &thread_destination,
                            &thread_reporter,
                        )
                    }
                    ConnectionKind::Mysql => {
                        let Some(ServerConfig::Mysql(config)) = server else {
                            return Err("缺少 MySQL 连接配置".into());
                        };
                        let session =
                            MysqlSession::connect(config).map_err(|error| error.to_string())?;
                        crate::features::db_export::write_table_data_files(
                            &session,
                            kind,
                            &table_list,
                            format,
                            &thread_destination,
                            &thread_reporter,
                        )
                    }
                    ConnectionKind::Mssql => {
                        let Some(ServerConfig::Mssql(config)) = server else {
                            return Err("缺少 MSSQL 连接配置".into());
                        };
                        let session =
                            MssqlSession::connect(config).map_err(|error| error.to_string())?;
                        crate::features::db_export::write_table_data_files(
                            &session,
                            kind,
                            &table_list,
                            format,
                            &thread_destination,
                            &thread_reporter,
                        )
                    }
                }
            })();
            let _ = sender.send(result);
            ctx.request_repaint();
        });
        self.status = format!("正在导出表数据到 {}", destination.display());
        self.export_job = Some(ExportJob {
            receiver,
            reporter,
            path: destination,
        });
    }

    pub(super) fn start_database_export(
        &mut self,
        connection_id: u64,
        database: Option<String>,
        path: PathBuf,
        mode: ExportMode,
        selection: crate::features::db_export::ExportSelection,
    ) {
        if self.export_job.is_some() {
            self.status = "已有导出任务在进行".into();
            return;
        }
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let server = match profile.kind {
            ConnectionKind::Sqlite => None,
            ConnectionKind::Mysql => match self.server_configs.get(&connection_id).cloned() {
                Some(config @ ServerConfig::Mysql(_)) => Some(config),
                _ => None,
            },
            ConnectionKind::Mssql => match self.server_configs.get(&connection_id).cloned() {
                Some(config @ ServerConfig::Mssql(_)) => Some(config),
                _ => None,
            },
        };
        if !matches!(profile.kind, ConnectionKind::Sqlite) && server.is_none() {
            self.status = format!(
                "该 {} 连接缺少密码，请重新编辑连接",
                profile.kind.label()
            );
            return;
        }
        let database = database
            .filter(|database| !database.is_empty())
            .or_else(|| {
                profile
                    .database
                    .clone()
                    .filter(|database| !database.is_empty())
            });
        let temp = path.with_extension("sql.tmp");
        let target = profile.target.clone();
        let kind = profile.kind;
        let thread_path = path.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let reporter = std::sync::Arc::new(crate::features::db_export::ExportReporter::new());
        let thread_reporter = reporter.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let file = std::fs::File::create(&temp).map_err(|error| error.to_string())?;
                let mut writer = BufWriter::new(file);
                match kind {
                    ConnectionKind::Sqlite => {
                        let session =
                            SqliteSession::open(&target).map_err(|error| error.to_string())?;
                        crate::features::db_export::write_sqlite_database(
                            &session,
                            &mut writer,
                            mode,
                            &selection,
                            &thread_reporter,
                        )?;
                    }
                    ConnectionKind::Mysql => {
                        let Some(ServerConfig::Mysql(config)) = server.clone() else {
                            return Err("缺少 MySQL 连接配置".into());
                        };
                        let session =
                            MysqlSession::connect(config).map_err(|error| error.to_string())?;
                        crate::features::db_export::write_mysql_database(
                            &session,
                            database.as_deref(),
                            &mut writer,
                            mode,
                            &selection,
                            &thread_reporter,
                        )?;
                    }
                    ConnectionKind::Mssql => {
                        let Some(ServerConfig::Mssql(config)) = server.clone() else {
                            return Err("缺少 MSSQL 连接配置".into());
                        };
                        let session =
                            MssqlSession::connect(config).map_err(|error| error.to_string())?;
                        // Reload instead of using the tree cache so the dump
                        // reflects the database as it is now.
                        let metadata = Metadata::load_mssql(&session, false);
                        crate::features::db_export::write_mssql_database(
                            &session,
                            &metadata,
                            database.as_deref(),
                            &mut writer,
                            mode,
                            &selection,
                            &thread_reporter,
                        )?;
                    }
                }
                writer.flush().map_err(|error| error.to_string())?;
                drop(writer);
                if thread_path.exists() {
                    std::fs::remove_file(&thread_path).map_err(|error| error.to_string())?;
                }
                std::fs::rename(&temp, &thread_path).map_err(|error| error.to_string())?;
                Ok(())
            })();
            if result.is_err() {
                let _ = std::fs::remove_file(&temp);
            }
            let _ = sender.send(result);
            ctx.request_repaint();
        });
        self.status = format!("正在导出 {}", path.display());
        self.export_job = Some(ExportJob {
            receiver,
            reporter,
            path,
        });
    }

    pub(super) fn poll_export(&mut self) {
        let Some(job) = self.export_job.as_ref() else {
            return;
        };
        let outcome = job.receiver.try_recv();
        let path = job.path.clone();
        match outcome {
            Ok(Ok(())) => {
                self.export_job = None;
                self.status = format!("已导出 {}", path.display());
            }
            Ok(Err(error)) => {
                self.export_job = None;
                self.status = if error.contains("已取消") {
                    format!("已取消导出 {}", path.display())
                } else {
                    format!("导出失败：{error}")
                };
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                let progress = job.reporter.progress();
                if progress.total > 0 || !progress.current.is_empty() {
                    self.status = format!(
                        "正在导出 {}（{}/{} 个对象）· {} 行",
                        progress.current,
                        progress.done.min(progress.total),
                        progress.total,
                        progress.rows
                    );
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.export_job = None;
                self.status = "导出线程已退出".into();
            }
        }
    }
}
