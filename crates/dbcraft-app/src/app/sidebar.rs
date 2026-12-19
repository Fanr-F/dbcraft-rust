//! Object-tree sidebar rendering and tree-scoped asynchronous loading.
//!
//! The reference app keeps a dedicated `browse-<connectionId>` session per
//! connection, loading objects asynchronously and exposing connection status
//! in the tree. DBCraft tracks the same per-connection state here while
//! keeping `self.metadata` in sync for completions and other features.

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use super::*;
use crate::metadata::{DatabaseInfo, TableExtras};

pub(super) const COLLAPSE_DELAY: Duration = Duration::from_millis(250);
const TREE_ROW_HEIGHT: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TreeStatus {
    Idle,
    Opening,
    Ready,
    Error,
}

#[derive(Clone, Debug, Default)]
pub(super) struct AgentTreeState {
    pub expanded: bool,
    pub jobs_expanded: bool,
    pub jobs: Option<Result<Vec<AgentJob>, String>>,
    pub loading: bool,
    pub selected_job: Option<String>,
    pub last_loaded: Option<Instant>,
}

pub(super) struct ConnectionTreeState {
    pub status: TreeStatus,
    pub message: Option<String>,
    pub show_system_objects: bool,
    pub schema_loading: bool,
    pub session: Option<Arc<dyn Session>>,
    pub loading_databases: HashSet<String>,
    /// Databases whose objects have been loaded (server dialects load on
    /// demand; SQLite loads its single database with the connection).
    pub loaded_databases: HashSet<String>,
    pub loaded_table_extras: HashSet<String>,
    pub loading_table_extras: HashSet<String>,
    pub failed_table_extras: HashSet<String>,
    pub expanded_tables: HashSet<String>,
    pub open_columns: HashSet<String>,
    pub collapsed_subfolders: HashSet<String>,
    pub object_limits: HashMap<String, usize>,
    pub selected: Option<String>,
    pub agent: AgentTreeState,
    pub generation: u64,
}

impl ConnectionTreeState {
    pub(super) fn new(show_system_objects: bool) -> Self {
        Self {
            status: TreeStatus::Idle,
            message: None,
            show_system_objects,
            schema_loading: false,
            session: None,
            loading_databases: HashSet::new(),
            loaded_databases: HashSet::new(),
            loaded_table_extras: HashSet::new(),
            loading_table_extras: HashSet::new(),
            failed_table_extras: HashSet::new(),
            expanded_tables: HashSet::new(),
            open_columns: HashSet::new(),
            collapsed_subfolders: HashSet::new(),
            object_limits: HashMap::new(),
            selected: None,
            agent: AgentTreeState::default(),
            generation: 0,
        }
    }
}

pub(super) struct TreeJob {
    pub(super) connection_id: u64,
    generation: u64,
    kind: TreeJobKind,
    receiver: Receiver<TreeJobOutcome>,
}

#[derive(Clone, Debug)]
enum TreeJobKind {
    Metadata { database: Option<String> },
    AgentJobs,
    TableExtras { table: TableRef },
}

enum TreeJobOutcome {
    Metadata(Result<(Arc<dyn Session>, Metadata), String>),
    AgentJobs(Result<Vec<AgentJob>, String>),
    TableExtras(Result<(TableRef, TableExtras), String>),
}

#[derive(Clone, Debug)]
pub(super) struct GroupRenameState {
    pub path: String,
    pub name: String,
    pub value: String,
    pub focus: bool,
}

fn session_config_with_database(
    server_configs: &HashMap<u64, ServerConfig>,
    connection_id: u64,
    database: Option<&str>,
) -> Result<ServerConfig, String> {
    let config = server_configs
        .get(&connection_id)
        .cloned()
        .ok_or_else(|| "该连接缺少密码，请重新编辑连接".to_string())?;
    Ok(match config {
        ServerConfig::Mysql(mut config) => {
            if let Some(database) = database {
                config.database = Some(database.to_string());
            }
            ServerConfig::Mysql(config)
        }
        ServerConfig::Mssql(mut config) => {
            if let Some(database) = database {
                config.database = Some(database.to_string());
            }
            ServerConfig::Mssql(config)
        }
    })
}

fn table_extras_key(connection_id: u64, table: &TableRef) -> String {
    format!(
        "{connection_id}:{}:{}:{}",
        table.database.as_deref().unwrap_or(""),
        table.schema.as_deref().unwrap_or(""),
        table.name
    )
}

impl DbCraftApp {
    pub(super) fn ensure_tree_state(&mut self, connection_id: u64) -> &mut ConnectionTreeState {
        let default_system = self.settings.show_system_objects;
        let show_system = self
            .connections
            .get(connection_id)
            .and_then(|profile| profile.show_system_objects)
            .unwrap_or(default_system);
        self.tree_states
            .entry(connection_id)
            .or_insert_with(|| ConnectionTreeState::new(show_system))
    }

    /// Loads (or refreshes) one connection's object tree on a worker thread.
    /// The existing synchronous metadata loaders are reused and the resulting
    /// snapshot replaces the connection metadata when it arrives.
    pub(super) fn open_connection_tree(
        &mut self,
        ctx: &egui::Context,
        connection_id: u64,
        refresh_database: Option<String>,
    ) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let show_system = self
            .ensure_tree_state(connection_id)
            .show_system_objects;
        if self
            .tree_states
            .get(&connection_id)
            .is_some_and(|state| state.status == TreeStatus::Opening)
            && refresh_database.is_none()
        {
            return;
        }
        let config = if profile.kind == ConnectionKind::Sqlite {
            Ok(ServerConfig::Mysql(MysqlConfig {
                host: String::new(),
                port: 0,
                user: String::new(),
                password: String::new(),
                database: None,
                tls: false,
            }))
        } else {
            session_config_with_database(
                &self.server_configs,
                connection_id,
                refresh_database.as_deref(),
            )
        };
        let config = match config {
            Ok(config) => config,
            Err(error) => {
                let state = self.ensure_tree_state(connection_id);
                state.status = TreeStatus::Error;
                state.message = Some(error.clone());
                state.schema_loading = false;
                if let Some(database) = refresh_database {
                    state.loading_databases.remove(&database);
                }
                self.status = error;
                return;
            }
        };
        self.next_tree_job_id += 1;
        let generation = self.next_tree_job_id;
        let has_metadata = self.metadata.contains_key(&connection_id);
        let state = self.ensure_tree_state(connection_id);
        // Full refreshes invalidate older jobs via `generation`; per-database
        // jobs may overlap (search expansion loads several databases at once).
        if refresh_database.is_none() {
            state.generation = generation;
        }
        state.message = None;
        if let Some(database) = refresh_database.clone() {
            state.loading_databases.insert(database);
            if !has_metadata {
                state.status = TreeStatus::Opening;
            }
        } else if state.status == TreeStatus::Idle || state.status == TreeStatus::Error {
            state.status = TreeStatus::Opening;
            state.schema_loading = false;
        } else {
            state.schema_loading = true;
        }

        let (sender, receiver) = mpsc::channel();
        let worker_ctx = ctx.clone();
        let worker_profile = profile.clone();
        let worker_database = refresh_database.clone();
        thread::spawn(move || {
            let outcome = match worker_profile.kind {
                ConnectionKind::Sqlite => SqliteSession::open(&worker_profile.target)
                    .map_err(|error| format!("无法打开 {}：{error}", worker_profile.target))
                    .map(|session| {
                        let metadata = Metadata::from_session_lazy(&session, show_system);
                        (Arc::new(session) as Arc<dyn Session>, metadata)
                    }),
                ConnectionKind::Mysql => {
                    let ServerConfig::Mysql(config) = config else {
                        unreachable!();
                    };
                    MysqlSession::connect(config)
                        .map_err(|error| format!("无法连接 {}：{error}", worker_profile.name))
                        .map(|session| {
                            let metadata = match worker_database.as_deref() {
                                Some(database) => {
                                    Metadata::load_mysql_database(&session, database, show_system)
                                }
                                None => {
                                    let mut metadata =
                                        Metadata::load_mysql_databases(&session, show_system);
                                    if metadata.error.is_none()
                                        && let Some(current) =
                                            metadata.current_database.clone()
                                    {
                                        let accessible = metadata
                                            .database_infos
                                            .iter()
                                            .find(|info| info.name.eq_ignore_ascii_case(&current))
                                            .is_none_or(|info| info.accessible);
                                        if accessible {
                                            let objects = Metadata::load_mysql_database(
                                                &session,
                                                &current,
                                                show_system,
                                            );
                                            metadata.merge_database_objects(&current, objects);
                                        }
                                    }
                                    metadata
                                }
                            };
                            (Arc::new(session) as Arc<dyn Session>, metadata)
                        })
                }
                ConnectionKind::Mssql => {
                    let ServerConfig::Mssql(config) = config else {
                        unreachable!();
                    };
                    MssqlSession::connect(config)
                        .map_err(|error| format!("无法连接 {}：{error}", worker_profile.name))
                        .map(|session| {
                            let metadata = match worker_database.as_deref() {
                                Some(database) => {
                                    Metadata::load_mssql_database(&session, database, show_system)
                                }
                                None => {
                                    let mut metadata =
                                        Metadata::load_mssql_databases(&session, show_system);
                                    if metadata.error.is_none()
                                        && let Some(current) =
                                            metadata.current_database.clone()
                                    {
                                        let accessible = metadata
                                            .database_infos
                                            .iter()
                                            .find(|info| info.name.eq_ignore_ascii_case(&current))
                                            .is_none_or(|info| info.accessible);
                                        if accessible {
                                            let objects = Metadata::load_mssql_database(
                                                &session,
                                                &current,
                                                show_system,
                                            );
                                            metadata.merge_database_objects(&current, objects);
                                        }
                                    }
                                    metadata
                                }
                            };
                            (Arc::new(session) as Arc<dyn Session>, metadata)
                        })
                }
            };
            let _ = sender.send(TreeJobOutcome::Metadata(outcome));
            worker_ctx.request_repaint();
        });
        self.tree_jobs.push(TreeJob {
            connection_id,
            generation,
            kind: TreeJobKind::Metadata {
                database: refresh_database,
            },
            receiver,
        });
    }

    pub(super) fn load_agent_jobs_async(&mut self, ctx: &egui::Context, connection_id: u64) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        if profile.kind != ConnectionKind::Mssql {
            return;
        }
        let config = self.server_configs.get(&connection_id).cloned();
        let state = self.ensure_tree_state(connection_id);
        if state.agent.loading {
            return;
        }
        let session = state.session.clone();
        state.agent.loading = true;
        let (sender, receiver) = mpsc::channel();
        let worker_ctx = ctx.clone();
        thread::spawn(move || {
            let result = (|| -> Result<Vec<AgentJob>, String> {
                if let Some(session) = session {
                    let result = session
                        .execute(mssql_agent_jobs_sql(), 10_000)
                        .map_err(|error| error.to_string())?;
                    return Ok(parse_agent_jobs(&result));
                }
                let Some(ServerConfig::Mssql(config)) = config else {
                    return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                };
                let session = MssqlSession::connect(config).map_err(|error| error.to_string())?;
                let result = session
                    .execute(mssql_agent_jobs_sql(), 10_000)
                    .map_err(|error| error.to_string())?;
                Ok(parse_agent_jobs(&result))
            })();
            let _ = sender.send(TreeJobOutcome::AgentJobs(result));
            worker_ctx.request_repaint();
        });
        self.tree_jobs.push(TreeJob {
            connection_id,
            generation: 0,
            kind: TreeJobKind::AgentJobs,
            receiver,
        });
    }

    /// Loads (or reloads) one table's constraints / triggers / indexes on a
    /// background thread when the table row is expanded.
    pub(super) fn load_table_extras_async(
        &mut self,
        ctx: &egui::Context,
        connection_id: u64,
        table: TableRef,
        force: bool,
    ) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let key = table_extras_key(connection_id, &table);
        let show_system = self.ensure_tree_state(connection_id).show_system_objects;
        {
            let state = self.ensure_tree_state(connection_id);
            if state.loading_table_extras.contains(&key) {
                return;
            }
            if !force && state.loaded_table_extras.contains(&key) {
                return;
            }
            state.loaded_table_extras.remove(&key);
            state.failed_table_extras.remove(&key);
            state.loading_table_extras.insert(key.clone());
        }
        let is_view = self.metadata.get(&connection_id).is_some_and(|metadata| {
            metadata.views.iter().any(|view| {
                view.name.eq_ignore_ascii_case(&table.name)
                    && view.database == table.database
                    && view.schema == table.schema
            })
        });
        let config = if profile.kind == ConnectionKind::Sqlite {
            Ok(None)
        } else {
            session_config_with_database(
                &self.server_configs,
                connection_id,
                table.database.as_deref(),
            )
            .map(Some)
        };
        let config = match config {
            Ok(config) => config,
            Err(error) => {
                let state = self.ensure_tree_state(connection_id);
                state.loading_table_extras.remove(&key);
                state.failed_table_extras.insert(key);
                state.message = Some(format!("加载表子对象失败：{error}"));
                return;
            }
        };
        let _ = show_system;
        let (sender, receiver) = mpsc::channel();
        let worker_ctx = ctx.clone();
        let worker_table = table.clone();
        let worker_profile = profile.clone();
        thread::spawn(move || {
            let result: Result<TableExtras, String> = match worker_profile.kind {
                ConnectionKind::Sqlite => SqliteSession::open(&worker_profile.target)
                    .map_err(|error| format!("无法打开 {}：{error}", worker_profile.target))
                    .and_then(|session| {
                        Metadata::load_sqlite_table_extras(
                            &session,
                            &worker_table.name,
                            is_view,
                        )
                    }),
                ConnectionKind::Mysql => match config {
                    Some(ServerConfig::Mysql(config)) => {
                        let database = worker_table
                            .database
                            .clone()
                            .or_else(|| worker_profile.database.clone())
                            .unwrap_or_default();
                        MysqlSession::connect(config)
                            .map_err(|error| {
                                format!("无法连接 {}：{error}", worker_profile.name)
                            })
                            .and_then(|session| {
                                crate::metadata::load_mysql_table_extras(
                                    &session,
                                    &database,
                                    &worker_table.name,
                                )
                            })
                    }
                    _ => Err("该 MySQL 连接缺少密码，请重新编辑连接".into()),
                },
                ConnectionKind::Mssql => match config {
                    Some(ServerConfig::Mssql(config)) => {
                        let database = worker_table
                            .database
                            .clone()
                            .or_else(|| worker_profile.database.clone())
                            .unwrap_or_else(|| "master".into());
                        MssqlSession::connect(config)
                            .map_err(|error| {
                                format!("无法连接 {}：{error}", worker_profile.name)
                            })
                            .and_then(|session| {
                                crate::metadata::load_mssql_table_extras(
                                    &session,
                                    &database,
                                    worker_table.schema.as_deref(),
                                    &worker_table.name,
                                )
                            })
                    }
                    _ => Err("该 MSSQL 连接缺少密码，请重新编辑连接".into()),
                },
            };
            let _ = sender.send(TreeJobOutcome::TableExtras(
                result.map(|extras| (worker_table, extras)),
            ));
            worker_ctx.request_repaint();
        });
        self.tree_jobs.push(TreeJob {
            connection_id,
            generation: 0,
            kind: TreeJobKind::TableExtras { table },
            receiver,
        });
    }

    pub(super) fn poll_tree_jobs(&mut self, _ctx: &egui::Context) {
        let mut index = 0;
        while index < self.tree_jobs.len() {
            let outcome = match self.tree_jobs[index].receiver.try_recv() {
                Ok(outcome) => outcome,
                Err(mpsc::TryRecvError::Empty) => {
                    index += 1;
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.tree_jobs.remove(index);
                    continue;
                }
            };
            let job = self.tree_jobs.remove(index);
            self.apply_tree_job(job, outcome);
        }
    }

    fn apply_tree_job(&mut self, job: TreeJob, outcome: TreeJobOutcome) {
        if self.connections.get(job.connection_id).is_none() {
            return;
        }
        match (job.kind, outcome) {
            (TreeJobKind::Metadata { database }, TreeJobOutcome::Metadata(result)) => {
                let state = self.ensure_tree_state(job.connection_id);
                let stale = match &database {
                    None => state.generation != job.generation,
                    Some(_) => job.generation < state.generation,
                };
                if stale {
                    return;
                }
                state.schema_loading = false;
                if let Some(database) = &database {
                    state.loading_databases.remove(database);
                } else {
                    state.loading_databases.clear();
                }
                match result {
                    Ok((session, metadata)) => {
                        let metadata_error = metadata.error.clone();
                        if let Some(database) = &database {
                            let current = self
                                .metadata
                                .get(&job.connection_id)
                                .and_then(|existing| existing.current_database.clone())
                                .is_some_and(|current| {
                                    current.eq_ignore_ascii_case(database)
                                });
                            let current_schema = metadata.current_schema.clone();
                            let has_objects = !metadata.tables.is_empty()
                                || !metadata.views.is_empty()
                                || !metadata.routines.is_empty();
                            if metadata_error.is_none() || has_objects {
                                let base = self
                                    .metadata
                                    .entry(job.connection_id)
                                    .or_insert_with(Metadata::default);
                                base.merge_database_objects(database, metadata);
                                if current && current_schema.is_some() {
                                    base.current_schema = current_schema;
                                }
                            }
                        } else {
                            let current = metadata.current_database.clone();
                            let accessible = current.as_ref().is_some_and(|current| {
                                metadata.database_infos.is_empty()
                                    || metadata
                                        .database_infos
                                        .iter()
                                        .find(|info| {
                                            info.name.eq_ignore_ascii_case(current)
                                        })
                                        .is_none_or(|info| info.accessible)
                            });
                            self.metadata.insert(job.connection_id, metadata);
                            let state = self.ensure_tree_state(job.connection_id);
                            state.loaded_databases.clear();
                            if accessible && let Some(current) = current {
                                state.loaded_databases.insert(current);
                            }
                        }
                        let state = self.ensure_tree_state(job.connection_id);
                        if database.is_some() && metadata_error.is_none() {
                            if let Some(database) = &database {
                                state.loaded_databases.insert(database.clone());
                            }
                        }
                        match &database {
                            Some(database) => {
                                let prefix = format!("{}:{}:", job.connection_id, database);
                                state
                                    .loaded_table_extras
                                    .retain(|item| !item.starts_with(&prefix));
                                state
                                    .loading_table_extras
                                    .retain(|item| !item.starts_with(&prefix));
                                state
                                    .failed_table_extras
                                    .retain(|item| !item.starts_with(&prefix));
                            }
                            None => {
                                state.loaded_table_extras.clear();
                                state.loading_table_extras.clear();
                                state.failed_table_extras.clear();
                            }
                        }
                        state.session = Some(session);
                        state.status = TreeStatus::Ready;
                        state.message = metadata_error;
                        self.sync_completion_catalogs();
                    }
                    Err(error) => {
                        let has_metadata = self.metadata.contains_key(&job.connection_id);
                        let state = self.ensure_tree_state(job.connection_id);
                        if database.is_some() && has_metadata {
                            state.message = Some(format!("刷新失败：{error}"));
                        } else {
                            state.status = TreeStatus::Error;
                            state.message = Some(error.clone());
                            state.session = None;
                        }
                    }
                }
            }
            (TreeJobKind::AgentJobs, TreeJobOutcome::AgentJobs(result)) => {
                let state = self.ensure_tree_state(job.connection_id);
                state.agent.loading = false;
                state.agent.last_loaded = Some(Instant::now());
                state.agent.jobs = Some(result);
            }
            (TreeJobKind::TableExtras { table }, TreeJobOutcome::TableExtras(result)) => {
                let key = table_extras_key(job.connection_id, &table);
                {
                    let state = self.ensure_tree_state(job.connection_id);
                    state.loading_table_extras.remove(&key);
                }
                match result {
                    Ok((table, extras)) => {
                        let applied = self
                            .metadata
                            .get_mut(&job.connection_id)
                            .is_some_and(|metadata| {
                                metadata.apply_table_extras(
                                    table.database.as_deref(),
                                    table.schema.as_deref(),
                                    &table.name,
                                    extras,
                                )
                            });
                        let state = self.ensure_tree_state(job.connection_id);
                        if applied {
                            state.failed_table_extras.remove(&key);
                            state.loaded_table_extras.insert(key);
                            self.sync_completion_catalogs();
                        } else {
                            state.failed_table_extras.insert(key);
                            state.message =
                                Some(format!("表 {} 已不存在或元数据已刷新", table.label()));
                        }
                    }
                    Err(error) => {
                        let state = self.ensure_tree_state(job.connection_id);
                        state.failed_table_extras.insert(key);
                        state.message = Some(format!("加载表子对象失败：{error}"));
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn tick_sidebar_state(&mut self, ctx: &egui::Context) {
        if let Some((connection_id, started)) = self.pending_connection_collapse {
            let elapsed = started.elapsed();
            if elapsed >= COLLAPSE_DELAY {
                self.pending_connection_collapse = None;
                let key = format!("connection:{connection_id}");
                let nodes = &mut self.settings.collapsed_tree_nodes;
                if collapsing_is_open(nodes, &key, false) {
                    record_collapsing_click(nodes, &key, false);
                    self.save_settings();
                }
            } else {
                ctx.request_repaint_after(COLLAPSE_DELAY - elapsed);
            }
        }
        let candidates: Vec<u64> = self
            .connections
            .list()
            .iter()
            .filter(|profile| profile.kind == ConnectionKind::Mssql)
            .map(|profile| profile.id)
            .collect();
        for connection_id in candidates {
            let Some(state) = self.tree_states.get(&connection_id) else {
                continue;
            };
            if state.status != TreeStatus::Ready {
                continue;
            }
            let agent = &state.agent;
            if agent.loading {
                continue;
            }
            let stale = agent
                .last_loaded
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(30));
            if agent.expanded && agent.jobs_expanded && (agent.jobs.is_none() || stale) {
                self.load_agent_jobs_async(ctx, connection_id);
            }
        }
    }
}

/// Write-oriented tree actions blocked on connections marked read-only.
fn tree_action_write_connection(action: &TreeAction) -> Option<u64> {
    match action {
        TreeAction::CreateTable(id)
        | TreeAction::CreateIndex(id, _)
        | TreeAction::EditIndex(id, _, _)
        | TreeAction::DropIndex(id, _, _)
        | TreeAction::AddColumn(id, _)
        | TreeAction::DropColumn(id, _)
        | TreeAction::RenameColumn(id, _)
        | TreeAction::ModifyColumn(id, _)
        | TreeAction::EditColumn(id, _, _)
        | TreeAction::AddForeignKey(id, _)
        | TreeAction::EditForeignKey(id, _, _)
        | TreeAction::DropForeignKey(id, _, _)
        | TreeAction::AddCheck(id, _)
        | TreeAction::DropCheck(id, _, _)
        | TreeAction::CreateView(id, _)
        | TreeAction::EditView(id, _)
        | TreeAction::CreateRoutine(id, _, _, _)
        | TreeAction::RenameRoutine(id, _)
        | TreeAction::DropRoutine(id, _)
        | TreeAction::DropTrigger(id, _, _)
        | TreeAction::CreateTrigger(id, _)
        | TreeAction::RenameTable(id, _)
        | TreeAction::RebuildTable(id, _)
        | TreeAction::TruncateTable(id, _)
        | TreeAction::EditTableComment(id, _)
        | TreeAction::DropObject(id, _, _)
        | TreeAction::NewTableIn { connection_id: id, .. }
        | TreeAction::NewViewIn { connection_id: id, .. }
        | TreeAction::NewRoutineIn { connection_id: id, .. }
        | TreeAction::NewTableExtra(id, _, _)
        | TreeAction::ToggleTrigger(id, _, _, _) => Some(*id),
        _ => None,
    }
}

impl DbCraftApp {
    pub(super) fn handle_tree_action(&mut self, ctx: &egui::Context, action: TreeAction) {
        if let Some(connection_id) = tree_action_write_connection(&action)
            && self
                .connections
                .get(connection_id)
                .is_some_and(|profile| profile.read_only)
        {
            self.status = "当前为只读连接：只允许查询与查看，已阻止修改操作。".into();
            return;
        }
        match action {
            TreeAction::OpenFile => self.open_sqlite_dialog(),
            TreeAction::OpenServer(kind) => self.open_server_dialog(kind),
            TreeAction::NewConnection => {
                self.new_connection_draft =
                    Some(ConnectionDraft::for_kind(ConnectionKind::Mysql));
                self.show_new_connection_dialog = true;
            }
            TreeAction::NewTab(id) => {
                self.pending_connection_collapse = None;
                self.create_empty_query_tab(id, None);
            }
            TreeAction::Refresh(id) => {
                self.open_connection_tree(ctx, id, None);
            }
            TreeAction::Remove(id) => {
                self.remove_connection(id);
            }
            TreeAction::ToggleProduction(id) => self.toggle_production(id),
            TreeAction::QueryTable(id, table) => {
                self.query_table_preview(id, &table);
            }
            TreeAction::TableData(id, table) => {
                self.open_table(id, table);
            }
            TreeAction::ShowDdl(id, name) => {
                let key = format!("ddl:{id}:{}", name.label());
                if self.allow_definition_open(key) {
                    self.show_ddl(id, &name);
                    self.open_ddl_tab(id, format!("定义 · {}", name.name));
                }
            }
            TreeAction::ExportDatabase(id, database) => {
                self.open_export_dialog(id, database);
            }
            TreeAction::ExportMysqlUsers(id) => {
                self.export_mysql_users(id);
            }
            TreeAction::CreateTable(id) => {
                self.open_create_table_dialog(id);
            }
            TreeAction::CreateIndex(id, table) => {
                self.open_index_dialog(id, table);
            }
            TreeAction::EditIndex(id, table, index) => {
                self.open_index_edit_dialog(id, table, index);
            }
            TreeAction::DropIndex(id, table, index) => {
                self.pending_index_drop = Some(PendingIndexDrop {
                    connection_id: id,
                    table,
                    index,
                });
            }
            TreeAction::AddColumn(id, table) => {
                self.open_add_column_dialog(id, table);
            }
            TreeAction::DropColumn(id, table) => {
                self.open_drop_column_dialog(id, table);
            }
            TreeAction::RenameColumn(id, table) => {
                self.open_rename_column_dialog(id, table);
            }
            TreeAction::ModifyColumn(id, table) => {
                self.open_modify_column_dialog(id, table);
            }
            TreeAction::EditColumn(id, table, column) => {
                self.open_column_attr_dialog(id, table, column);
            }
            TreeAction::AddForeignKey(id, table) => {
                self.open_foreign_key_dialog(id, table);
            }
            TreeAction::EditForeignKey(id, table, foreign_key) => {
                self.open_foreign_key_edit_dialog(id, table, foreign_key);
            }
            TreeAction::DropForeignKey(id, table, name) => {
                self.pending_foreign_key_drop = Some(PendingForeignKeyDrop {
                    connection_id: id,
                    table,
                    name,
                });
            }
            TreeAction::AddCheck(id, table) => {
                self.open_check_dialog(id, table);
            }
            TreeAction::DropCheck(id, table, name) => {
                self.pending_check_drop = Some(PendingCheckDrop {
                    connection_id: id,
                    table,
                    name,
                });
            }
            TreeAction::CreateView(id, database) => {
                self.open_view_dialog(id, database);
            }
            TreeAction::EditView(id, table) => {
                self.open_view_edit_dialog(id, table);
            }
            TreeAction::CreateRoutine(id, database, schema, kind) => {
                self.open_routine_dialog(id, database, schema, kind);
            }
            TreeAction::CallRoutine(id, routine) => {
                self.open_routine_call(id, &routine);
            }
            TreeAction::RenameRoutine(id, routine) => {
                self.open_rename_routine_dialog(id, routine);
            }
            TreeAction::DropRoutine(id, routine) => {
                self.pending_routine_drop = Some((id, routine));
            }
            TreeAction::MoveToGroup(id, group) => {
                self.move_to_group(id, group);
            }
            TreeAction::ShowTrigger(id, table, trigger) => {
                let key = format!("trigger:{id}:{}:{}", table.label(), trigger);
                if self.allow_definition_open(key) {
                    self.show_trigger_sql(id, &table, &trigger);
                    self.open_ddl_tab(id, format!("触发器 · {trigger}"));
                }
            }
            TreeAction::ShowRoutine(id, routine) => {
                let key = format!(
                    "routine:{id}:{}:{}:{}",
                    routine.kind.label(),
                    routine.database.as_deref().unwrap_or(""),
                    routine.label()
                );
                if self.allow_definition_open(key) {
                    self.show_routine_sql(id, &routine);
                    self.open_ddl_tab(id, format!("定义 · {}", routine.name));
                }
            }
            TreeAction::ShowAgent(id) => {
                self.open_agent_window(id);
            }
            TreeAction::RenameTable(id, table) => {
                self.open_rename_table_dialog(id, table);
            }
            TreeAction::RebuildTable(id, table) => {
                self.open_rebuild_table_dialog(id, table);
            }
            TreeAction::TruncateTable(id, table) => {
                self.pending_truncate = Some(PendingTruncate {
                    connection_id: id,
                    table,
                });
            }
            TreeAction::CreateTrigger(id, table) => {
                self.open_trigger_dialog(id, table);
            }
            TreeAction::DropTrigger(id, table, trigger) => {
                self.pending_trigger_drop = Some(PendingTriggerDrop {
                    connection_id: id,
                    table,
                    name: trigger,
                });
            }
            TreeAction::EditTableComment(id, table) => {
                self.open_table_comment_dialog(id, table);
            }
            TreeAction::Rename(id) => self.rename_connection(id),
            TreeAction::Group(id) => self.group_connection(id),
            TreeAction::EditServer(id) => self.open_edit_connection_dialog(id),
            TreeAction::Duplicate(id) => self.open_duplicate_connection_dialog(id),
            TreeAction::TestConnection(id) => self.test_connection(id),
            TreeAction::ExportConnections => self.export_connections_dialog(),
            TreeAction::ImportConnections => self.import_connections_dialog(),
            TreeAction::OpenObjectSearch(query) => {
                self.object_search_connection_id = self
                    .active_tab
                    .and_then(|index| self.tabs.get(index))
                    .map(|tab| tab.connection_id);
                self.object_search = query;
                self.reset_object_search_results();
                self.show_object_search = true;
                self.focus_object_search = true;
            }
            TreeAction::OpenObjectSearchFor {
                connection_id,
                query,
                database,
            } => {
                self.object_search_connection_id = Some(connection_id);
                if let Some(query) = query {
                    self.object_search = query;
                }
                self.object_search_scope = if database.is_some() {
                    ObjectSearchScope::SingleDatabase
                } else {
                    ObjectSearchScope::AllDatabases
                };
                self.object_search_database = database;
                self.reset_object_search_results();
                self.show_object_search = true;
                self.focus_object_search = true;
            }
            TreeAction::SearchInDatabase(id, database) => {
                self.object_search_connection_id = Some(id);
                self.object_search_scope = ObjectSearchScope::SingleDatabase;
                self.object_search_database = Some(database);
                self.reset_object_search_results();
                self.show_object_search = true;
                self.focus_object_search = true;
            }
            TreeAction::ToggleSystemObjects(value) => {
                self.settings.show_system_objects = value;
                self.save_settings();
                let ids: Vec<u64> = self.connections.list().iter().map(|p| p.id).collect();
                for id in ids {
                    self.ensure_tree_state(id).show_system_objects = value;
                    self.open_connection_tree(ctx, id, None);
                }
            }
            TreeAction::DropObject(id, table, is_view) => {
                self.pending_drop = Some(PendingDrop {
                    connection_id: id,
                    table,
                    is_view,
                });
            }
            TreeAction::OpenExportConnectionPicker => {
                self.export_connection_picker = true;
            }
            TreeAction::ExportConnection(id) => {
                self.export_single_connection(id);
            }
            TreeAction::OpenTree(id) => {
                self.browse_connection_id = Some(id);
                let ready = self
                    .tree_states
                    .get(&id)
                    .is_some_and(|state| state.status == TreeStatus::Ready);
                if !ready {
                    let state = self.ensure_tree_state(id);
                    if state.status == TreeStatus::Error {
                        state.status = TreeStatus::Idle;
                    }
                }
                self.open_connection_tree(ctx, id, None);
            }
            TreeAction::NewQueryInDatabase {
                connection_id,
                database,
            } => {
                self.create_empty_query_tab(connection_id, database.as_deref());
            }
            TreeAction::NewTableIn {
                connection_id,
                database,
                schema,
            } => {
                self.open_create_table_dialog_at(connection_id, database, schema);
            }
            TreeAction::NewViewIn {
                connection_id,
                database,
            } => {
                self.open_view_dialog_at(connection_id, database, None);
            }
            TreeAction::NewRoutineIn {
                connection_id,
                database,
                schema,
                kind,
            } => {
                self.open_routine_dialog(connection_id, database, schema, kind);
            }
            TreeAction::ToggleSystemObjectsFor(connection_id, value) => {
                if let Some(profile) = self.connections.get_mut(connection_id) {
                    profile.show_system_objects = Some(value);
                }
                self.save_connections();
                let state = self.ensure_tree_state(connection_id);
                state.show_system_objects = value;
                state.message = None;
                state.status = TreeStatus::Idle;
                state.loaded_databases.clear();
                state.loading_databases.clear();
                state.loaded_table_extras.clear();
                state.loading_table_extras.clear();
                state.failed_table_extras.clear();
                self.open_connection_tree(ctx, connection_id, None);
            }
            TreeAction::SetCurrentDatabase(connection_id, database) => {
                self.set_tree_current_database(connection_id, database.clone());
                let loaded = self
                    .tree_states
                    .get(&connection_id)
                    .is_some_and(|state| state.loaded_databases.contains(&database));
                let loading = self
                    .tree_states
                    .get(&connection_id)
                    .is_some_and(|state| state.loading_databases.contains(&database));
                if !loaded && !loading {
                    self.open_connection_tree(ctx, connection_id, Some(database));
                }
            }
            TreeAction::RefreshDatabase(connection_id, database) => {
                self.open_connection_tree(ctx, connection_id, Some(database));
            }
            TreeAction::RefreshTableExtras(connection_id, table) => {
                self.status = format!("正在加载 {} 的表子对象…", table.label());
                self.load_table_extras_async(ctx, connection_id, table, true);
            }
            TreeAction::NewTableExtra(connection_id, table, folder) => {
                self.open_new_table_extra(connection_id, table, folder);
            }
            TreeAction::ShowDetailSql(connection_id, table, kind, name) => {
                self.show_table_extra_sql(connection_id, &table, kind, &name);
            }
            TreeAction::ShowTableStructure(connection_id, table) => {
                self.open_table_design_tab(ctx, connection_id, table);
            }
            TreeAction::CopyTableDdl(connection_id, table) => {
                self.show_ddl(connection_id, &table);
                if let Some(view) = self.ddl_view.take() {
                    ctx.copy_text(view.sql);
                    self.status = format!("已复制 {} 的 DDL", table.label());
                }
            }
            TreeAction::CopyRoutineDdl(connection_id, routine) => {
                self.show_routine_sql(connection_id, &routine);
                if let Some(view) = self.ddl_view.take() {
                    ctx.copy_text(view.sql);
                    self.status = format!("已复制 {} 的 DDL", routine.label());
                }
            }
            TreeAction::ToggleTrigger(connection_id, table, name, enabled) => {
                self.toggle_mssql_trigger(connection_id, &table, &name, enabled);
            }
            TreeAction::RenameGroup { old, new } => {
                self.rename_group(&old, &new);
            }
            TreeAction::RequestDeleteGroup(path) => {
                self.pending_group_delete = Some(path);
            }
            TreeAction::RequestDeleteConnection(id) => {
                self.pending_connection_remove = Some(id);
            }
            TreeAction::EditConnection(id) => {
                self.open_edit_connection_dialog(id);
            }
            TreeAction::DuplicateConnection(id) => {
                self.open_duplicate_connection_dialog(id);
            }
            TreeAction::DisconnectConnection(id) => {
                self.disconnect_connection(id);
            }
            TreeAction::LoadAgentJobs(id) => {
                self.load_agent_jobs_async(ctx, id);
            }
            TreeAction::OpenAgentJob(id, job) => {
                self.open_agent_job_tab(id, &job);
            }
            TreeAction::ToggleTreeKey { key, default_open } => {
                let was_open = collapsing_is_open(
                    &self.settings.collapsed_tree_nodes,
                    &key,
                    default_open,
                );
                record_collapsing_click(
                    &mut self.settings.collapsed_tree_nodes,
                    &key,
                    default_open,
                );
                self.save_settings();
                if !was_open
                    && let Some(id) = key
                        .strip_prefix("connection:")
                        .and_then(|value| value.parse::<u64>().ok())
                {
                    self.browse_connection_id = Some(id);
                    self.open_connection_tree(ctx, id, None);
                }
            }
            TreeAction::RunAgentAction {
                connection_id,
                job,
                action,
            } => {
                if matches!(action, AgentAction::Stop | AgentAction::Disable) {
                    self.pending_agent_confirm = Some((connection_id, job, action));
                } else {
                    self.run_tree_agent_action(ctx, connection_id, &job, action);
                }
            }
        }
    }
}

impl DbCraftApp {
    pub(super) fn query_table_preview(&mut self, connection_id: u64, table: &TableRef) {
        let Some(kind) = self.connections.get(connection_id).map(|profile| profile.kind) else {
            return;
        };
        let sql = select_preview_sql(kind, table);
        if let Some(index) = self.active_tab
            && let Some(tab) = self.tabs.get(index)
            && tab.connection_id == connection_id
            && tab.table.is_none()
            && tab.job.is_none()
        {
            if let Some(tab) = self.tabs.get_mut(index) {
                let _ = tab.editor.set_text(None, &sql, "table");
                tab.summary = "表预览".into();
                tab.error = None;
            }
            self.status = format!("已填入 {} 查询，按 Ctrl+Enter 执行。", table.name);
            return;
        }
        self.create_empty_query_tab(connection_id, table.database.as_deref());
        if let Some(index) = self.active_tab
            && let Some(tab) = self.tabs.get_mut(index)
        {
            let _ = tab.editor.set_text(None, &sql, "table");
            tab.summary = "表预览".into();
        }
    }

    pub(super) fn open_create_table_dialog_at(
        &mut self,
        connection_id: u64,
        database: Option<String>,
        schema: Option<String>,
    ) {
        self.open_create_table_dialog(connection_id);
        if let Some(draft) = self.create_table_dialog.as_mut() {
            if let Some(database) = database {
                draft.database = Some(database);
            }
            if let Some(schema) = schema {
                draft.schema = Some(schema);
            }
        }
    }

    pub(super) fn open_view_dialog_at(
        &mut self,
        connection_id: u64,
        database: Option<String>,
        schema: Option<String>,
    ) {
        self.open_view_dialog(connection_id, database);
        if let Some(draft) = self.view_dialog.as_mut()
            && let Some(schema) = schema
        {
            draft.schema = Some(schema);
        }
    }

    pub(super) fn set_tree_current_database(&mut self, connection_id: u64, database: String) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        if profile.kind == ConnectionKind::Sqlite {
            return;
        }
        if let Some(state) = self.tree_states.get(&connection_id)
            && let Some(session) = state.session.as_ref()
        {
            let use_sql = match profile.kind {
                ConnectionKind::Mssql => format!("USE [{}];", database.replace(']', "]]")),
                _ => format!("USE `{}`;", database.replace('`', "``")),
            };
            if let Err(error) = session.execute(&use_sql, 1) {
                self.status = format!("切换数据库失败：{error}");
                return;
            }
        }
        if let Some(profile_mut) = self.connections.get_mut(connection_id) {
            profile_mut.database = Some(database.clone());
        }
        match self.server_configs.get_mut(&connection_id) {
            Some(ServerConfig::Mysql(config)) => config.database = Some(database.clone()),
            Some(ServerConfig::Mssql(config)) => config.database = Some(database.clone()),
            _ => {}
        }
        if let Some(metadata) = self.metadata.get_mut(&connection_id) {
            metadata.current_database = Some(database.clone());
        }
        self.sync_completion_catalogs();
        self.save_connections();
        self.status = format!("{} 当前库已切换为 {database}", profile.name);
    }

    fn open_new_table_extra(
        &mut self,
        connection_id: u64,
        table: TableRef,
        folder: TableExtraFolder,
    ) {
        let Some(kind) = self.connections.get(connection_id).map(|p| p.kind) else {
            return;
        };
        let label = match folder {
            TableExtraFolder::Constraints => "约束",
            TableExtraFolder::Triggers => "触发器",
            TableExtraFolder::Indexes => "索引",
        };
        let table_name = quote_qualified_table(
            kind,
            table.database.as_deref(),
            table.schema.as_deref(),
            &table.name,
        );
        let sql = match folder {
            TableExtraFolder::Constraints => format!(
                "-- 新建约束 · {}\nALTER TABLE {table_name}\n  ADD CONSTRAINT \n",
                table.label()
            ),
            TableExtraFolder::Triggers => format!(
                "-- 新建触发器 · {}\nCREATE TRIGGER \nON {table_name}\nAFTER INSERT\nAS\nBEGIN\n  -- TODO\nEND;\n",
                table.label()
            ),
            TableExtraFolder::Indexes => format!(
                "-- 新建索引 · {}\nCREATE INDEX \nON {table_name} ();\n",
                table.label()
            ),
        };
        self.create_empty_query_tab(connection_id, table.database.as_deref());
        if let Some(index) = self.active_tab
            && let Some(tab) = self.tabs.get_mut(index)
        {
            let _ = tab.editor.set_text(None, &sql, "table");
            tab.title = format!("新建{label} · {}", table.name);
            tab.summary = format!("{label}模板");
        }
    }

    fn toggle_mssql_trigger(
        &mut self,
        connection_id: u64,
        table: &TableRef,
        trigger: &str,
        enabled: bool,
    ) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        if profile.kind != ConnectionKind::Mssql {
            return;
        }
        let table_name = quote_qualified_table(
            profile.kind,
            table.database.as_deref(),
            table.schema.as_deref(),
            &table.name,
        );
        let trigger_name = quote_qualified_table(
            profile.kind,
            None,
            table.schema.as_deref(),
            trigger,
        );
        let action = if enabled { "ENABLE" } else { "DISABLE" };
        let sql = format!("{action} TRIGGER {trigger_name} ON {table_name};");
        let mut config = match self.server_configs.get(&connection_id).cloned() {
            Some(ServerConfig::Mssql(config)) => config,
            _ => {
                self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                return;
            }
        };
        if let Some(database) = table.database.as_ref() {
            config.database = Some(database.clone());
        }
        match MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10)) {
            Ok(_) => {
                self.status = format!(
                    "已{}触发器 {trigger}",
                    if enabled { "启用" } else { "禁用" }
                );
                let database = table.database.clone();
                let ctx = self.ctx.clone();
                self.open_connection_tree(&ctx, connection_id, database);
            }
            Err(error) => {
                self.status = format!(
                    "{}触发器失败：{error}",
                    if enabled { "启用" } else { "禁用" }
                );
            }
        }
    }

    fn show_table_extra_sql(
        &mut self,
        connection_id: u64,
        table: &TableRef,
        kind: TableExtraKind,
        name: &str,
    ) {
        if kind == TableExtraKind::Trigger {
            self.show_trigger_sql(connection_id, table, name);
            self.open_ddl_tab(connection_id, format!("触发器 · {name}"));
            return;
        }
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let Some(metadata) = self.metadata.get(&connection_id) else {
            self.status = "对象元数据尚未加载".into();
            return;
        };
        let Some(table_meta) = metadata.find_table(
            table.database.as_deref(),
            table.schema.as_deref(),
            &table.name,
        ) else {
            self.status = "已删除的对象".into();
            return;
        };
        let qualified = quote_qualified_table(
            profile.kind,
            table.database.as_deref(),
            table.schema.as_deref(),
            &table.name,
        );
        let constraint_sql = |name: &str| -> String {
            if let Some(index) = table_meta
                .indexes
                .iter()
                .find(|index| index.name.eq_ignore_ascii_case(name))
            {
                if index.primary {
                    format!(
                        "ALTER TABLE {qualified} ADD CONSTRAINT {} PRIMARY KEY ({});",
                        quote_identifier_for(profile.kind, &index.name),
                        index.columns.join(", ")
                    )
                } else {
                    let op = if index.unique {
                        "UNIQUE INDEX"
                    } else {
                        "INDEX"
                    };
                    format!(
                        "CREATE {op} {} ON {qualified} ({});",
                        quote_identifier_for(profile.kind, &index.name),
                        index.columns.join(", ")
                    )
                }
            } else if let Some(fk) = table_meta
                .foreign_keys
                .iter()
                .find(|fk| fk.name.eq_ignore_ascii_case(name))
            {
                format!(
                    "ALTER TABLE {qualified} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}) ON DELETE {} ON UPDATE {};",
                    quote_identifier_for(profile.kind, &fk.name),
                    fk.columns.join(", "),
                    fk.referenced_table,
                    fk.referenced_columns.join(", "),
                    fk.on_delete,
                    fk.on_update
                )
            } else if let Some(check) = table_meta
                .check_constraints
                .iter()
                .find(|check| check.name.eq_ignore_ascii_case(name))
            {
                format!(
                    "ALTER TABLE {qualified} ADD CONSTRAINT {} CHECK ({});",
                    quote_identifier_for(profile.kind, &check.name),
                    check.expression
                )
            } else {
                format!("-- 未找到约束 {name}")
            }
        };
        let sql = match kind {
            TableExtraKind::Constraint => constraint_sql(name),
            TableExtraKind::ForeignKey => constraint_sql(name),
            TableExtraKind::Check => constraint_sql(name),
            TableExtraKind::Index => table_meta
                .indexes
                .iter()
                .find(|index| index.name.eq_ignore_ascii_case(name))
                .map(|index| {
                    let unique = if index.unique { "UNIQUE " } else { "" };
                    let mut sql = format!(
                        "CREATE {unique}INDEX {} ON {qualified} ({})",
                        quote_identifier_for(profile.kind, &index.name),
                        index.columns.join(", ")
                    );
                    if !index.included.is_empty() {
                        sql.push_str(&format!(" INCLUDE ({})", index.included.join(", ")));
                    }
                    if let Some(filter) = &index.filter {
                        sql.push_str(&format!(" WHERE {filter}"));
                    }
                    sql.push(';');
                    sql
                })
                .unwrap_or_else(|| format!("-- 未找到索引 {name}")),
            TableExtraKind::Trigger => unreachable!(),
        };
        let label = match kind {
            TableExtraKind::Constraint => "约束",
            TableExtraKind::ForeignKey => "外键",
            TableExtraKind::Check => "CHECK 约束",
            TableExtraKind::Trigger => "触发器",
            TableExtraKind::Index => "索引",
        };
        self.ddl_view = Some(DdlView {
            title: format!("{label} · {name}"),
            source: "DDL 由对象元数据生成".into(),
            sql,
        });
        self.open_ddl_tab(connection_id, format!("{label} · {name}"));
    }

    pub(super) fn rename_group(&mut self, old: &str, new: &str) {
        let new = new.trim();
        if new.is_empty() || new.contains('/') {
            self.status = "分组名不能为空，也不能包含 “/”".into();
            return;
        }
        let old_trimmed = old.trim_matches('/');
        if old_trimmed == new {
            return;
        }
        let mut updated = 0usize;
        let old_prefix = format!("{old_trimmed}/");
        let ids = self
            .connections
            .list()
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>();
        for id in ids {
            let Some(profile) = self.connections.get_mut(id) else {
                continue;
            };
            let Some(group) = profile.group.clone() else {
                continue;
            };
            if group == old_trimmed {
                profile.group = Some(new.to_string());
                updated += 1;
            } else if let Some(rest) = group.strip_prefix(&old_prefix) {
                profile.group = Some(format!("{new}/{rest}"));
                updated += 1;
            }
        }
        self.save_connections();
        self.status = if updated == 0 {
            "没有可重命名的分组".into()
        } else {
            format!("分组已重命名为「{new}」。")
        };
    }

    pub(super) fn delete_group(&mut self, path: &str) {
        let path = path.trim_matches('/');
        let mut updated = 0usize;
        let prefix = format!("{path}/");
        let ids = self
            .connections
            .list()
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>();
        for id in ids {
            let Some(profile) = self.connections.get_mut(id) else {
                continue;
            };
            if let Some(group) = profile.group.as_deref()
                && (group == path || group.starts_with(&prefix))
            {
                profile.group = None;
                updated += 1;
            }
        }
        self.save_connections();
        self.status = if updated > 0 {
            "分组已删除，连接已移到未分组。".into()
        } else {
            "没有可删除的分组".into()
        };
    }

    pub(super) fn export_single_connection(&mut self, id: u64) {
        let profile_name = self
            .connections
            .get(id)
            .map(|profile| profile.name.clone())
            .unwrap_or_else(|| format!("connection-{id}"));
        let json = match self.connections.export_connection_json(id) {
            Ok(Some(json)) => json,
            Ok(None) => {
                self.status = "连接已不存在".into();
                return;
            }
            Err(error) => {
                self.status = format!("导出连接失败：{error}");
                return;
            }
        };
        let file_name = format!(
            "dbcraft-connection-{}.json",
            profile_name
                .chars()
                .map(|ch| {
                    if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                        ch
                    } else {
                        '_'
                    }
                })
                .collect::<String>()
        );
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&file_name)
            .add_filter("JSON", &["json"])
            .set_title("导出连接配置")
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, json) {
            Ok(()) => self.status = format!("已导出连接配置 {}", path.display()),
            Err(error) => self.status = format!("导出连接失败：{error}"),
        }
    }

    pub(super) fn open_edit_connection_dialog(&mut self, id: u64) {
        let Some(profile) = self.connections.get(id).cloned() else {
            return;
        };
        let mut draft = ConnectionDraft::for_kind(profile.kind);
        draft.connection_id = Some(id);
        draft.name = profile.name.clone();
        draft.group = profile.group.clone().unwrap_or_default();
        draft.read_only = profile.read_only;
        draft.server_name = profile.server_name.clone().unwrap_or_default();
        draft.environment = profile
            .environment
            .clone()
            .unwrap_or_else(|| {
                if profile.production {
                    "prod".into()
                } else {
                    "dev".into()
                }
            });
        match profile.kind {
            ConnectionKind::Sqlite => {
                draft.file_path = profile.target.clone();
                draft.save_password = true;
            }
            ConnectionKind::Mysql | ConnectionKind::Mssql => {
                let default_port = if profile.kind == ConnectionKind::Mysql {
                    3306
                } else {
                    1433
                };
                let (host, port) = split_server_target(&profile.target, default_port);
                draft.host = host;
                draft.port = port;
                draft.instance = profile.instance.clone().unwrap_or_default();
                draft.user = profile.user.clone().unwrap_or_else(|| {
                    if profile.kind == ConnectionKind::Mysql {
                        "root".into()
                    } else {
                        "sa".into()
                    }
                });
                draft.database = profile.database.clone().unwrap_or_default();
                draft.tls = profile.tls;
                if let Some(config) = self.server_configs.get(&id) {
                    match config {
                        ServerConfig::Mysql(config) => {
                            draft.password = config.password.clone();
                            draft.host = config.host.clone();
                            draft.port = config.port.to_string();
                            draft.user = config.user.clone();
                            draft.database = config.database.clone().unwrap_or_default();
                            draft.tls = config.tls;
                        }
                        ServerConfig::Mssql(config) => {
                            draft.password = config.password.clone();
                            draft.host = config.host.clone();
                            draft.port = config.port.to_string();
                            draft.instance = config.instance.clone().unwrap_or_default();
                            draft.user = config.user.clone();
                            draft.database = config.database.clone().unwrap_or_default();
                        }
                    }
                }
                draft.save_password = profile.encrypted_password.is_some();
            }
        }
        self.new_connection_draft = Some(draft);
        self.show_new_connection_dialog = true;
    }

    pub(super) fn open_duplicate_connection_dialog(&mut self, id: u64) {
        let Some(profile) = self.connections.get(id).cloned() else {
            return;
        };
        self.open_edit_connection_dialog(id);
        let name = unique_connection_name(
            self.connections.list(),
            &format!("{} 副本", profile.name),
        );
        if let Some(draft) = self.new_connection_draft.as_mut() {
            draft.connection_id = None;
            draft.name = name;
            draft.allow_duplicate_target = true;
            draft.save_password = profile.encrypted_password.is_some() && !draft.password.is_empty();
        }
    }

    pub(super) fn disconnect_connection(&mut self, id: u64) {
        let mut closed = 0usize;
        for tab in &mut self.tabs {
            if tab.connection_id == id {
                if tab.session.take().is_some() {
                    closed += 1;
                }
                if let Some(job) = tab.job.take() {
                    job.cancel();
                    closed += 1;
                }
            }
        }
        let had_tree = self.tree_states.get(&id).is_some_and(|state| {
            state.session.is_some() || state.status == TreeStatus::Ready
        });
        if let Some(state) = self.tree_states.get_mut(&id) {
            state.session = None;
            state.status = TreeStatus::Idle;
            state.message = None;
            state.agent.jobs = None;
            state.agent.loading = false;
            state.loading_databases.clear();
            state.loaded_databases.clear();
            state.loaded_table_extras.clear();
            state.loading_table_extras.clear();
            state.failed_table_extras.clear();
            state.schema_loading = false;
        }
        self.metadata.remove(&id);
        if self.browse_connection_id == Some(id) {
            self.browse_connection_id = None;
        }
        // Reference app collapses the tree row after disconnecting.
        let key = format!("connection:{id}");
        let nodes = &mut self.settings.collapsed_tree_nodes;
        if collapsing_is_open(nodes, &key, false) {
            record_collapsing_click(nodes, &key, false);
            self.save_settings();
        }
        self.status = if had_tree || closed > 0 {
            "已断开连接，标签保留，下次执行会重新连接。".into()
        } else {
            "该连接当前没有活动会话。".into()
        };
    }

    fn open_table_design_tab(
        &mut self,
        ctx: &egui::Context,
        connection_id: u64,
        table: TableRef,
    ) {
        if let Some(index) = self.tabs.iter().position(|tab| {
            tab.table_design.as_ref().is_some_and(|detail| {
                detail.connection_id == connection_id
                    && detail.table.database == table.database
                    && detail.table.schema == table.schema
                    && detail.table.name.eq_ignore_ascii_case(&table.name)
            })
        }) {
            self.active_tab = Some(index);
            return;
        }
        let Some(index) = self.create_empty_query_tab(connection_id, table.database.as_deref())
        else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.title = format!("表设计 · {}", table.label());
            tab.summary = "表结构设计".into();
            tab.results.clear();
            tab.error = None;
            tab.table_design = Some(TableDesignTabState {
                connection_id,
                table: table.clone(),
                selected_column: None,
                message: None,
            });
        }
        self.active_tab = Some(index);
        self.status = format!("已打开表设计 · {}", table.label());
        self.load_table_extras_async(ctx, connection_id, table, false);
    }

    /// Renders the active table-design tab: structure overview plus entry
    /// points into the existing column/index/constraint/trigger dialogs.
    pub(super) fn show_table_design_tab(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.active_tab else {
            return;
        };
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let Some(detail) = tab.table_design.as_ref() else {
            return;
        };
        let connection_id = detail.connection_id;
        let table_ref = detail.table.clone();
        let connection_name = tab.connection_name.clone();
        let mut selected_column = detail.selected_column.clone();
        let message = detail.message.clone();
        let read_only = self
            .connections
            .get(connection_id)
            .is_some_and(|profile| profile.read_only);
        let kind = self
            .connections
            .get(connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let table_meta = self.metadata.get(&connection_id).and_then(|metadata| {
            metadata
                .find_table(
                    table_ref.database.as_deref(),
                    table_ref.schema.as_deref(),
                    &table_ref.name,
                )
                .cloned()
        });
        let is_view = self
            .metadata
            .get(&connection_id)
            .is_some_and(|metadata| {
                metadata.views.iter().any(|view| {
                    view.name.eq_ignore_ascii_case(&table_ref.name)
                        && view.database == table_ref.database
                        && view.schema == table_ref.schema
                })
            });
        let extras_key = table_extras_key(connection_id, &table_ref);
        let (extras_loaded, extras_loading, extras_failed) = self
            .tree_states
            .get(&connection_id)
            .map(|state| {
                (
                    state.loaded_table_extras.contains(&extras_key),
                    state.loading_table_extras.contains(&extras_key),
                    state.failed_table_extras.contains(&extras_key),
                )
            })
            .unwrap_or((false, false, false));
        let tokens = Tokens::of(ui.ctx());
        let mut action: Option<TreeAction> = None;
        let can_edit = !read_only;
        egui::Frame::new()
            .fill(tokens.surface.canvas)
            .inner_margin(egui::Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(format!("表设计 · {}", table_ref.label()))
                                .strong()
                                .size(16.0)
                                .color(tokens.text.strong),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{connection_name} · {}",
                                if is_view { "视图" } else { "表结构" }
                            ))
                            .size(11.0)
                            .color(tokens.text.muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if pane_button(
                            ui,
                            "刷新结构",
                            PaneButtonKind::Default,
                            true,
                            &tokens,
                        )
                        .clicked()
                        {
                            action = Some(TreeAction::RefreshTableExtras(
                                connection_id,
                                table_ref.clone(),
                            ));
                        }
                    });
                });
                ui.add_space(10.0);
                if read_only {
                    ui.colored_label(
                        tokens.status.warning,
                        "当前为只读连接：仅可查看结构，修改入口已禁用。",
                    );
                    ui.add_space(6.0);
                }
                if let Some(note) = &message {
                    ui.label(
                        egui::RichText::new(note)
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    if is_view {
                        if pane_button(
                            ui,
                            "编辑视图定义…",
                            PaneButtonKind::Default,
                            can_edit,
                            &tokens,
                        )
                        .clicked()
                        {
                            action = Some(TreeAction::EditView(connection_id, table_ref.clone()));
                        }
                    } else {
                        if pane_button(
                            ui,
                            "添加列…",
                            PaneButtonKind::Default,
                            can_edit,
                            &tokens,
                        )
                        .clicked()
                        {
                            action = Some(TreeAction::AddColumn(connection_id, table_ref.clone()));
                        }
                        let selected_meta = selected_column.as_deref().and_then(|name| {
                            table_meta.as_ref().and_then(|table| {
                                table
                                    .columns
                                    .iter()
                                    .find(|column| column.name == name)
                                    .cloned()
                            })
                        });
                        if pane_button(
                            ui,
                            "编辑列属性…",
                            PaneButtonKind::Default,
                            can_edit && selected_meta.is_some(),
                            &tokens,
                        )
                        .on_hover_text("先在下方列表选择一个列")
                        .clicked()
                            && let Some(column) = selected_meta.clone()
                        {
                            action = Some(TreeAction::EditColumn(
                                connection_id,
                                table_ref.clone(),
                                column,
                            ));
                        }
                        if pane_button(
                            ui,
                            "删除列…",
                            PaneButtonKind::Default,
                            can_edit && selected_meta.is_some(),
                            &tokens,
                        )
                        .on_hover_text("先在下方列表选择一个列")
                        .clicked()
                        {
                            action = Some(TreeAction::DropColumn(
                                connection_id,
                                table_ref.clone(),
                            ));
                        }
                        if pane_button(
                            ui,
                            "重命名表…",
                            PaneButtonKind::Default,
                            can_edit,
                            &tokens,
                        )
                        .clicked()
                        {
                            action = Some(TreeAction::RenameTable(
                                connection_id,
                                table_ref.clone(),
                            ));
                        }
                        if pane_button(
                            ui,
                            "新建索引…",
                            PaneButtonKind::Default,
                            can_edit,
                            &tokens,
                        )
                        .clicked()
                        {
                            action = Some(TreeAction::CreateIndex(
                                connection_id,
                                table_ref.clone(),
                            ));
                        }
                        if pane_button(
                            ui,
                            "新建外键…",
                            PaneButtonKind::Default,
                            can_edit,
                            &tokens,
                        )
                        .clicked()
                        {
                            action = Some(TreeAction::AddForeignKey(
                                connection_id,
                                table_ref.clone(),
                            ));
                        }
                        if pane_button(
                            ui,
                            "新建检查约束…",
                            PaneButtonKind::Default,
                            can_edit,
                            &tokens,
                        )
                        .clicked()
                        {
                            action = Some(TreeAction::AddCheck(connection_id, table_ref.clone()));
                        }
                        if pane_button(
                            ui,
                            "新建触发器…",
                            PaneButtonKind::Default,
                            can_edit,
                            &tokens,
                        )
                        .clicked()
                        {
                            action = Some(TreeAction::CreateTrigger(
                                connection_id,
                                table_ref.clone(),
                            ));
                        }
                        if pane_button(
                            ui,
                            "表注释…",
                            PaneButtonKind::Default,
                            can_edit,
                            &tokens,
                        )
                        .clicked()
                        {
                            action = Some(TreeAction::EditTableComment(
                                connection_id,
                                table_ref.clone(),
                            ));
                        }
                    }
                });
                ui.add_space(8.0);
                ui.separator();
                let Some(table) = &table_meta else {
                    ui.label(
                        egui::RichText::new("对象元数据尚未加载，可点击「刷新结构」。")
                            .color(tokens.text.muted),
                    );
                    return;
                };
                let body_height = (ui.available_height() - 8.0).max(120.0);
                egui::ScrollArea::vertical()
                    .id_salt(("table-design-tab", connection_id, &table_ref.name))
                    .max_height(body_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.strong(format!("列 ({})", table.columns.len()));
                        ui.add_space(4.0);
                        for column in &table.columns {
                            let selected =
                                selected_column.as_deref() == Some(column.name.as_str());
                            let mut tags = Vec::new();
                            if column.primary_key {
                                tags.push("PK".to_string());
                            }
                            if column.auto_increment {
                                tags.push("AUTO".to_string());
                            }
                            if column.not_null {
                                tags.push("NOT NULL".to_string());
                            }
                            let mut line = format!(
                                "{} · {}",
                                column.name, column.data_type
                            );
                            if !tags.is_empty() {
                                line.push_str(&format!(" · {}", tags.join(" · ")));
                            }
                            if let Some(default) = &column.default_value {
                                line.push_str(&format!(" · DEFAULT {default}"));
                            }
                            if let Some(comment) = &column.comment {
                                line.push_str(&format!(" · {comment}"));
                            }
                            let response = ui.selectable_label(selected, line);
                            if response.clicked() {
                                selected_column = Some(column.name.clone());
                            }
                            if response.double_clicked() && can_edit {
                                action = Some(TreeAction::EditColumn(
                                    connection_id,
                                    table_ref.clone(),
                                    column.clone(),
                                ));
                            }
                        }
                        if !extras_loaded {
                            ui.add_space(10.0);
                            ui.separator();
                            if extras_failed {
                                ui.colored_label(
                                    tokens.status.danger,
                                    "表子对象加载失败，可点击「刷新结构」重试。",
                                );
                            } else {
                                let _ = extras_loading;
                                ui.label(
                                    egui::RichText::new("正在加载表子对象…")
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                );
                            }
                            return;
                        }
                        ui.add_space(10.0);
                        ui.separator();
                        ui.strong(format!("索引 ({})", table.indexes.len()));
                        for index in &table.indexes {
                            let tag = if index.primary {
                                "PK"
                            } else if index.unique {
                                "UNIQUE"
                            } else {
                                "INDEX"
                            };
                            let mut line = format!(
                                "{} · {} · {}",
                                index.name,
                                tag,
                                index.columns.join(", ")
                            );
                            if !index.included.is_empty() {
                                line.push_str(&format!(
                                    " · INCLUDE ({})",
                                    index.included.join(", ")
                                ));
                            }
                            if let Some(filter) = &index.filter {
                                line.push_str(&format!(" · WHERE {filter}"));
                            }
                            ui.label(line);
                        }
                        ui.add_space(10.0);
                        ui.separator();
                        ui.strong(format!("外键 ({})", table.foreign_keys.len()));
                        for fk in &table.foreign_keys {
                            ui.label(format!(
                                "{} · ({}) → {}({}) · ON DELETE {} · ON UPDATE {}",
                                fk.name,
                                fk.columns.join(", "),
                                fk.referenced_table,
                                fk.referenced_columns.join(", "),
                                fk.on_delete,
                                fk.on_update
                            ));
                        }
                        ui.add_space(10.0);
                        ui.separator();
                        ui.strong(format!("CHECK 约束 ({})", table.check_constraints.len()));
                        for check in &table.check_constraints {
                            ui.label(format!("{} · {}", check.name, check.expression));
                        }
                        ui.add_space(10.0);
                        ui.separator();
                        ui.strong(format!("触发器 ({})", table.triggers.len()));
                        for trigger in &table.triggers {
                            let mut line = format!(
                                "{} · {} {}",
                                trigger.name, trigger.timing, trigger.events
                            );
                            if trigger.disabled {
                                line.push_str(" · 禁用");
                            }
                            let response = ui.selectable_label(false, line);
                            if kind == ConnectionKind::Mssql && can_edit && response.double_clicked()
                            {
                                action = Some(TreeAction::ToggleTrigger(
                                    connection_id,
                                    table_ref.clone(),
                                    trigger.name.clone(),
                                    trigger.disabled,
                                ));
                            }
                        }
                    });
                ui.add_space(4.0);
                ui.weak("提示：双击列可编辑属性；MSSQL 双击触发器可切换启用/禁用。");
            });
        if let Some(state) = self.tabs.get_mut(index).and_then(|tab| tab.table_design.as_mut()) {
            state.selected_column = selected_column;
        }
        if let Some(action) = action {
            self.handle_tree_action(ui.ctx(), action);
        }
    }

    fn open_agent_job_tab(&mut self, connection_id: u64, job_name: &str) {
        if let Some(index) = self.tabs.iter().position(|tab| {
            tab.agent_job.as_ref().is_some_and(|detail| {
                detail.connection_id == connection_id && detail.job == job_name
            })
        }) {
            self.active_tab = Some(index);
            return;
        }
        let snapshot = self
            .tree_states
            .get(&connection_id)
            .and_then(|state| match &state.agent.jobs {
                Some(Ok(jobs)) => jobs.iter().find(|job| job.name == job_name).cloned(),
                _ => None,
            });
        let Some(index) = self.create_empty_query_tab(connection_id, None) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.title = format!("作业 · {job_name}");
            tab.summary = "SQL Server Agent 作业详情".into();
            tab.results.clear();
            tab.error = None;
            tab.agent_job = Some(AgentJobTabState {
                connection_id,
                job: job_name.to_string(),
                snapshot,
                history: None,
                message: None,
            });
        }
        self.active_tab = Some(index);
        self.status = format!("已打开作业 · {job_name}");
    }

    /// Renders the active SQL Server Agent job detail tab.
    pub(super) fn show_agent_detail_tab(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.active_tab else {
            return;
        };
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let Some(detail) = tab.agent_job.as_ref() else {
            return;
        };
        let connection_id = detail.connection_id;
        let job_name = detail.job.clone();
        let connection_name = tab.connection_name.clone();
        let mut snapshot = detail.snapshot.clone();
        let mut history = detail.history.clone();
        let mut message = detail.message.clone();
        if let Some(state) = self.tree_states.get(&connection_id)
            && let Some(Ok(jobs)) = &state.agent.jobs
            && let Some(job) = jobs.iter().find(|job| job.name == job_name)
        {
            snapshot = Some(job.clone());
        }
        let tokens = Tokens::of(ui.ctx());
        let loading_jobs = self
            .tree_states
            .get(&connection_id)
            .is_some_and(|state| state.agent.loading);
        let mut run_action: Option<AgentAction> = None;
        let mut confirm_action: Option<AgentAction> = None;
        let mut refresh = false;
        let mut reload_history = false;
        let mut copy_script: Option<String> = None;
        let mut copy_name = false;
        egui::Frame::new()
            .fill(tokens.surface.canvas)
            .inner_margin(egui::Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(format!("作业 · {job_name}"))
                                .strong()
                                .size(16.0)
                                .color(tokens.text.strong),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{connection_name} · SQL Server Agent"
                            ))
                            .size(11.0)
                            .color(tokens.text.muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if pane_button(
                            ui,
                            "刷新作业",
                            PaneButtonKind::Default,
                            !loading_jobs,
                            &tokens,
                        )
                        .clicked()
                        {
                            refresh = true;
                        }
                        if pane_button(
                            ui,
                            "刷新历史",
                            PaneButtonKind::Default,
                            true,
                            &tokens,
                        )
                        .clicked()
                        {
                            reload_history = true;
                        }
                    });
                });
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    let Some(job) = &snapshot else {
                        ui.label(
                            egui::RichText::new("作业信息尚未加载，可点击「刷新作业」")
                                .color(tokens.text.muted),
                        );
                        return;
                    };
                    if job.enabled {
                        ui.colored_label(tokens.status.success, "已启用");
                    } else {
                        ui.colored_label(tokens.status.warning, "已禁用");
                    }
                    if job.running {
                        ui.colored_label(tokens.accent.default, "运行中");
                    } else {
                        ui.weak("空闲");
                    }
                    if job.multi_server {
                        ui.colored_label(tokens.accent.default, "多服务器（MSX）");
                    } else {
                        ui.weak("本地服务器");
                    }
                });
                ui.add_space(10.0);
                if let Some(error) = history.as_ref().and_then(|result| result.as_ref().err()) {
                    ui.colored_label(tokens.status.danger, format!("读取作业历史失败：{error}"));
                }
                if let Some(note) = &message {
                    ui.label(egui::RichText::new(note).size(11.0).color(tokens.text.muted));
                }
                ui.separator();
                if let Some(job) = &snapshot {
                    egui::Grid::new(("agent-tab-meta", connection_id))
                        .num_columns(2)
                        .spacing([18.0, 8.0])
                        .show(ui, |ui| {
                            ui.weak("作业名称");
                            ui.label(&job.name);
                            ui.end_row();
                            ui.weak("状态");
                            ui.label(if job.enabled { "已启用" } else { "已禁用" });
                            ui.end_row();
                            ui.weak("当前运行");
                            ui.label(if job.running { "运行中" } else { "空闲" });
                            ui.end_row();
                            ui.weak("目标服务器");
                            ui.label(if job.multi_server {
                                "多服务器作业（MSX）"
                            } else {
                                "本地服务器"
                            });
                            ui.end_row();
                            ui.weak("上次运行");
                            ui.label(job.last_run_at.as_deref().unwrap_or("暂无记录"));
                            ui.end_row();
                            ui.weak("描述");
                            ui.label(if job.description.trim().is_empty() {
                                "（无）"
                            } else {
                                job.description.trim()
                            });
                            ui.end_row();
                        });
                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        if pane_button(
                            ui,
                            "启动",
                            PaneButtonKind::Default,
                            job.enabled && !job.running && !loading_jobs,
                            &tokens,
                        )
                        .on_hover_text("启动该作业（立即执行，无需确认）")
                        .clicked()
                        {
                            run_action = Some(AgentAction::Start);
                        }
                        if pane_button(
                            ui,
                            "停止",
                            PaneButtonKind::Default,
                            job.running && !loading_jobs,
                            &tokens,
                        )
                        .on_hover_text("停止正在运行的作业（会先确认）")
                        .clicked()
                        {
                            confirm_action = Some(AgentAction::Stop);
                        }
                        if pane_button(
                            ui,
                            "启用",
                            PaneButtonKind::Default,
                            !job.enabled && !loading_jobs,
                            &tokens,
                        )
                        .clicked()
                        {
                            run_action = Some(AgentAction::Enable);
                        }
                        if pane_button(
                            ui,
                            "禁用",
                            PaneButtonKind::Default,
                            job.enabled && !loading_jobs,
                            &tokens,
                        )
                        .on_hover_text("禁用后该作业的后续计划不再运行（会先确认）")
                        .clicked()
                        {
                            confirm_action = Some(AgentAction::Disable);
                        }
                        if pane_button(
                            ui,
                            "复制 sp_update_job 脚本",
                            PaneButtonKind::Default,
                            true,
                            &tokens,
                        )
                        .clicked()
                        {
                            copy_script = Some(mssql_agent_update_script(&job_name));
                        }
                        if pane_button(
                            ui,
                            "复制作业名",
                            PaneButtonKind::Default,
                            true,
                            &tokens,
                        )
                        .clicked()
                        {
                            copy_name = true;
                        }
                    });
                }
                ui.add_space(14.0);
                ui.separator();
                ui.strong("最近历史");
                ui.weak("来自 msdb.dbo.sysjobhistory，最多 20 条");
                ui.add_space(6.0);
                match &history {
                    None => {
                        ui.label(
                            egui::RichText::new("正在加载最近历史…")
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    }
                    Some(Ok(lines)) if lines.is_empty() => {
                        ui.weak("暂无历史记录");
                    }
                    Some(Ok(lines)) => {
                        egui::ScrollArea::vertical()
                            .id_salt(("agent-tab-history", connection_id))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for line in lines {
                                    ui.label(
                                        egui::RichText::new(line)
                                            .monospace()
                                            .size(11.0)
                                            .color(tokens.text.default),
                                    );
                                }
                            });
                    }
                    Some(Err(_)) => {}
                }
            });
        if refresh {
            self.load_agent_jobs_async(ui.ctx(), connection_id);
            reload_history = true;
        }
        if copy_name {
            ui.ctx().copy_text(job_name.clone());
            message = Some("已复制作业名".into());
        }
        if let Some(script) = copy_script {
            ui.ctx().copy_text(script);
            message = Some("已复制 sp_update_job 脚本".into());
        }
        if let Some(action) = confirm_action {
            self.pending_agent_confirm = Some((connection_id, job_name.clone(), action));
        } else if let Some(action) = run_action {
            self.run_tree_agent_action(ui.ctx(), connection_id, &job_name, action);
            message = Some(format!("{}已提交", action.label()));
            reload_history = true;
        }
        if reload_history || history.is_none() {
            history = Some(self.load_agent_history(connection_id, &job_name));
        }
        if let Some(tab) = self.tabs.get_mut(index)
            && let Some(detail) = tab.agent_job.as_mut()
        {
            detail.snapshot = snapshot;
            detail.history = history;
            detail.message = message;
        }
    }

    fn run_tree_agent_action(
        &mut self,
        ctx: &egui::Context,
        connection_id: u64,
        job: &str,
        action: AgentAction,
    ) {
        match self.run_agent_action(connection_id, action, job) {
            Ok(()) => {
                self.status = format!("{}成功", action.label());
                self.load_agent_jobs_async(ctx, connection_id);
            }
            Err(error) => {
                self.status = format!("{}失败：{error}", action.label());
            }
        }
    }

    pub(super) fn show_sidebar_modals(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.pending_connection_remove.take() {
            let Some(profile) = self.connections.get(id).cloned() else {
                return;
            };
            let decision = reference_confirm_modal(
                ctx,
                "confirm-remove-connection",
                "删除连接",
                &profile.name,
                480.0,
                "删除连接",
                |ui, tokens| {
                    ui.label(format!(
                        "确定删除连接「{}」？本地保存的配置与密码会一并移除。",
                        profile.name
                    ));
                    ui.add_space(10.0);
                    modal_note(ui, "已打开的标签会保留原会话，关闭后不可重连。", tokens);
                },
            );
            match decision {
                Some(true) => self.remove_connection(id),
                Some(false) => {}
                None => self.pending_connection_remove = Some(id),
            }
        }
        if let Some(path) = self.pending_group_delete.take() {
            let name = path.rsplit('/').next().unwrap_or(path.as_str()).to_string();
            let decision = reference_confirm_modal(
                ctx,
                "confirm-delete-group",
                "删除分组",
                &name,
                460.0,
                "删除分组",
                |ui, tokens| {
                    ui.label(format!(
                        "删除分组「{name}」？组内连接会移到「未分组」，连接本身不会被删除。"
                    ));
                    let _ = tokens;
                },
            );
            match decision {
                Some(true) => self.delete_group(&path),
                Some(false) => {}
                None => self.pending_group_delete = Some(path),
            }
        }
        if let Some((connection_id, job, action)) = self.pending_agent_confirm.take() {
            let title = match action {
                AgentAction::Stop => "停止作业",
                AgentAction::Disable => "禁用作业",
                _ => "执行作业操作",
            };
            let message = match action {
                AgentAction::Stop => "停止作业会中断当前正在运行的作业，确定继续吗？",
                AgentAction::Disable => "禁用后该作业的后续计划不再运行，确定继续吗？",
                _ => "确定继续吗？",
            };
            let decision = reference_confirm_modal(
                ctx,
                "confirm-agent-action",
                title,
                &job,
                460.0,
                "确认",
                |ui, tokens| {
                    ui.label(message);
                    let _ = tokens;
                },
            );
            match decision {
                Some(true) => self.run_tree_agent_action(ctx, connection_id, &job, action),
                Some(false) => {}
                None => self.pending_agent_confirm = Some((connection_id, job, action)),
            }
        }
        if let Some((connection_id, table_ref)) = self.table_structure.clone() {
            let tokens = Tokens::of(ctx);
            let mut close = false;
            let table_meta = self
                .metadata
                .get(&connection_id)
                .and_then(|metadata| {
                    metadata.find_table(
                        table_ref.database.as_deref(),
                        table_ref.schema.as_deref(),
                        &table_ref.name,
                    )
                })
                .cloned();
            let response = egui::Modal::new(egui::Id::unique("table-structure-detail"))
                .frame(modal_frame(&tokens))
                .show(ctx, |ui| {
                    ui.set_width(680.0);
                    modal_header(
                        ui,
                        &format!("表结构详情 · {}", table_ref.label()),
                        "列 / 主键 / 索引 / 约束 / 触发器",
                        &tokens,
                        &mut close,
                    );
                    modal_body(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(520.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                let Some(table) = &table_meta else {
                                    ui.weak("对象已不存在或元数据尚未加载");
                                    return;
                                };
                                ui.strong(format!("列 ({})", table.columns.len()));
                                for column in &table.columns {
                                    let mut tags = Vec::new();
                                    if column.primary_key {
                                        tags.push("PK");
                                    }
                                    if column.auto_increment {
                                        tags.push("AUTO");
                                    }
                                    if column.not_null {
                                        tags.push("NOT NULL");
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(&column.name);
                                        ui.weak(&column.data_type);
                                        if !tags.is_empty() {
                                            ui.weak(tags.join(" · "));
                                        }
                                        if let Some(default) = &column.default_value {
                                            ui.weak(format!("DEFAULT {default}"));
                                        }
                                        if let Some(comment) = &column.comment {
                                            ui.weak(format!("· {comment}"));
                                        }
                                    });
                                }
                                ui.separator();
                                ui.strong(format!("索引 ({})", table.indexes.len()));
                                for index in &table.indexes {
                                    let tag = if index.primary {
                                        "PK"
                                    } else if index.unique {
                                        "UNIQUE"
                                    } else {
                                        "INDEX"
                                    };
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(&index.name);
                                        ui.weak(tag);
                                        ui.weak(index.columns.join(", "));
                                    });
                                }
                                ui.separator();
                                ui.strong(format!("外键 ({})", table.foreign_keys.len()));
                                for fk in &table.foreign_keys {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(&fk.name);
                                        ui.weak(format!(
                                            "({}) → {}({}) ON DELETE {} ON UPDATE {}",
                                            fk.columns.join(", "),
                                            fk.referenced_table,
                                            fk.referenced_columns.join(", "),
                                            fk.on_delete,
                                            fk.on_update
                                        ));
                                    });
                                }
                                ui.separator();
                                ui.strong(format!(
                                    "CHECK 约束 ({})",
                                    table.check_constraints.len()
                                ));
                                for check in &table.check_constraints {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(&check.name);
                                        ui.weak(&check.expression);
                                    });
                                }
                                ui.separator();
                                ui.strong(format!("触发器 ({})", table.triggers.len()));
                                for trigger in &table.triggers {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(&trigger.name);
                                        ui.weak(format!("{} {}", trigger.timing, trigger.events));
                                        if trigger.disabled {
                                            ui.weak("禁用");
                                        }
                                    });
                                }
                            });
                    });
                    modal_footer(ui, &tokens, "关闭", &mut close, |_ui| {});
                });
            if response.should_close() {
                close = true;
            }
            if !close {
                self.table_structure = Some((connection_id, table_ref));
            }
        }
        if self.export_connection_picker {
            let connections = self.connections.list().to_vec();
            let tokens = Tokens::of(ctx);
            let mut close = false;
            let mut export: Option<u64> = None;
            let response = egui::Modal::new(egui::Id::unique("export-connection-picker"))
                .frame(modal_frame(&tokens))
                .show(ctx, |ui| {
                    ui.set_width(420.0);
                    modal_header(ui, "导出连接配置", "选择要导出的连接", &tokens, &mut close);
                    modal_body(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(360.0)
                            .show(ui, |ui| {
                                for profile in &connections {
                                    let label = match profile
                                        .group
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|group| !group.is_empty())
                                    {
                                        Some(group) => format!("{group} / {}", profile.name),
                                        None => profile.name.clone(),
                                    };
                                    if pane_button(
                                        ui,
                                        &label,
                                        PaneButtonKind::Default,
                                        true,
                                        &tokens,
                                    )
                                    .clicked()
                                    {
                                        export = Some(profile.id);
                                    }
                                }
                            });
                    });
                    modal_footer(ui, &tokens, "取消", &mut close, |_ui| {});
                });
            if response.should_close() {
                close = true;
            }
            if let Some(id) = export {
                self.export_single_connection(id);
                self.export_connection_picker = false;
            } else if close {
                self.export_connection_picker = false;
            }
        }
    }
}


struct NavEntry {
    key: String,
    connection_id: u64,
    action: Option<TreeAction>,
    rect: egui::Rect,
}

#[derive(Clone, Debug)]
struct GroupNode {
    name: String,
    path: String,
    children: Vec<GroupNode>,
    connections: Vec<ConnectionProfile>,
}

fn compare_name(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| left.cmp(right))
}

fn build_group_tree(
    profiles: &[ConnectionProfile],
) -> (Vec<GroupNode>, Vec<ConnectionProfile>, bool) {
    let mut root = GroupNode {
        name: String::new(),
        path: String::new(),
        children: Vec::new(),
        connections: Vec::new(),
    };
    let mut has_groups = false;
    for profile in profiles {
        let segments: Vec<&str> = profile
            .group
            .as_deref()
            .unwrap_or("")
            .split('/')
            .map(str::trim)
            .filter(|segment| !segment.is_empty())
            .collect();
        if segments.is_empty() {
            root.connections.push(profile.clone());
            continue;
        }
        has_groups = true;
        let mut path = String::new();
        let mut current = &mut root;
        for segment in segments {
            path = if path.is_empty() {
                segment.to_string()
            } else {
                format!("{path}/{segment}")
            };
            let position = current.children.iter().position(|child| child.path == path);
            let index = match position {
                Some(index) => index,
                None => {
                    current.children.push(GroupNode {
                        name: segment.to_string(),
                        path: path.clone(),
                        children: Vec::new(),
                        connections: Vec::new(),
                    });
                    current.children.len() - 1
                }
            };
            current = &mut current.children[index];
        }
        current.connections.push(profile.clone());
    }
    root.connections
        .sort_by(|left, right| compare_name(&left.name, &right.name).then(left.id.cmp(&right.id)));
    let mut ungrouped = root.connections;
    let mut groups = root.children;
    fn sort_node(node: &mut GroupNode) {
        node.children
            .sort_by(|left, right| compare_name(&left.name, &right.name));
        for child in &mut node.children {
            sort_node(child);
        }
        node.connections
            .sort_by(|left, right| compare_name(&left.name, &right.name).then(left.id.cmp(&right.id)));
    }
    groups.sort_by(|left, right| compare_name(&left.name, &right.name));
    for group in &mut groups {
        sort_node(group);
    }
    if !has_groups {
        // No named groups: the reference renders connections flat and sorted.
        ungrouped.sort_by(|left, right| {
            compare_name(&left.name, &right.name).then(left.id.cmp(&right.id))
        });
    }
    (groups, std::mem::take(&mut ungrouped), has_groups)
}

fn count_group(node: &GroupNode) -> usize {
    node.connections.len() + node.children.iter().map(count_group).sum::<usize>()
}

fn first_connection_id(node: &GroupNode) -> Option<u64> {
    node.connections
        .first()
        .map(|profile| profile.id)
        .or_else(|| node.children.iter().find_map(first_connection_id))
}

fn environment_tag(profile: &ConnectionProfile) -> (&'static str, &'static str) {
    match profile
        .environment
        .as_deref()
        .unwrap_or(if profile.production { "prod" } else { "dev" })
    {
        "prod" => ("生产", "prod"),
        "test" => ("测试", "test"),
        _ => ("开发", "dev"),
    }
}

pub(super) fn connection_matches_search(
    profile: &ConnectionProfile,
    needle: &str,
    metadata: &HashMap<u64, Metadata>,
    tree_states: &HashMap<u64, ConnectionTreeState>,
) -> bool {
    if needle.is_empty() {
        return true;
    }
    let fields = [
        profile.name.as_str(),
        profile.group.as_deref().unwrap_or(""),
        profile.kind.label(),
        profile.target.as_str(),
        profile.database.as_deref().unwrap_or(""),
    ];
    if fields
        .iter()
        .any(|value| value.to_lowercase().contains(needle))
    {
        return true;
    }
    if let Some(metadata) = metadata.get(&profile.id) {
        if metadata
            .databases
            .iter()
            .any(|database| database.to_lowercase().contains(needle))
        {
            return true;
        }
        if metadata
            .tables
            .iter()
            .chain(metadata.views.iter())
            .any(|table| table.name.to_lowercase().contains(needle))
        {
            return true;
        }
        if metadata
            .routines
            .iter()
            .any(|routine| routine.name.to_lowercase().contains(needle))
        {
            return true;
        }
    }
    if let Some(state) = tree_states.get(&profile.id)
        && let Some(Ok(jobs)) = &state.agent.jobs
        && jobs
            .iter()
            .any(|job| job.name.to_lowercase().contains(needle))
    {
        return true;
    }
    false
}

fn is_system_database(kind: ConnectionKind, name: &str) -> bool {
    match kind {
        ConnectionKind::Mysql => {
            matches!(
                name.to_ascii_lowercase().as_str(),
                "mysql" | "information_schema" | "performance_schema" | "sys"
            )
        }
        ConnectionKind::Mssql => {
            matches!(
                name.to_ascii_lowercase().as_str(),
                "master" | "model" | "msdb" | "tempdb"
            )
        }
        ConnectionKind::Sqlite => false,
    }
}

#[derive(Clone, Copy)]
enum TreeIcon {
    Database,
    Folder,
    Table,
    View,
    Procedure,
    Function,
    Agent,
    Dot,
}

fn paint_tree_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    icon: TreeIcon,
    color: egui::Color32,
) {
    let k = rect.width().min(rect.height()) / 24.0;
    let at = |x: f32, y: f32| {
        egui::pos2(rect.left() + x * k, rect.top() + y * k)
    };
    let stroke = egui::Stroke::new((1.7 * k).max(1.0), color);
    let arc = |cx: f32, cy: f32, rx: f32, ry: f32, from: f32, to: f32, steps: usize| {
        (0..=steps)
            .map(|index| {
                let t = from + (to - from) * index as f32 / steps as f32;
                at(cx + rx * t.cos(), cy + ry * t.sin())
            })
            .collect::<Vec<_>>()
    };
    let quad = |p0: (f32, f32), control: (f32, f32), p1: (f32, f32), steps: usize| {
        (0..=steps)
            .map(|index| {
                let t = index as f32 / steps as f32;
                let u = 1.0 - t;
                at(
                    u * u * p0.0 + 2.0 * u * t * control.0 + t * t * p1.0,
                    u * u * p0.1 + 2.0 * u * t * control.1 + t * t * p1.1,
                )
            })
            .collect::<Vec<_>>()
    };
    match icon {
        // Lucide `database`: top ellipse + cylinder body + middle band.
        TreeIcon::Database => {
            let mut top = arc(12.0, 5.0, 9.0, 3.0, 0.0, std::f32::consts::TAU, 28);
            top.pop();
            painter.add(egui::Shape::closed_line(top, stroke));
            let mut body = vec![at(3.0, 5.0), at(3.0, 19.0)];
            body.extend(arc(12.0, 19.0, 9.0, 3.0, std::f32::consts::PI, 0.0, 18));
            body.push(at(21.0, 5.0));
            painter.add(egui::Shape::line(body, stroke));
            let mut middle = arc(12.0, 12.0, 9.0, 3.0, std::f32::consts::PI, 0.0, 18);
            middle.pop();
            painter.add(egui::Shape::line(middle, stroke));
        }
        // Lucide `folder`: tab on the left, rounded corners, body below y=6.
        TreeIcon::Folder => {
            let mut points = vec![at(20.0, 20.0)];
            points.extend(arc(20.0, 18.0, 2.0, 2.0, std::f32::consts::FRAC_PI_2, 0.0, 6));
            points.push(at(22.0, 8.0));
            points.extend(arc(20.0, 8.0, 2.0, 2.0, 0.0, -std::f32::consts::FRAC_PI_2, 6));
            points.push(at(12.1, 6.0));
            points.extend(quad((12.1, 6.0), (11.0, 6.0), (10.41, 5.1), 4));
            points.push(at(9.6, 3.9));
            points.extend(quad((9.6, 3.9), (9.1, 3.2), (7.93, 3.0), 4));
            points.push(at(4.0, 3.0));
            points.extend(arc(4.0, 5.0, 2.0, 2.0, -std::f32::consts::FRAC_PI_2, -std::f32::consts::PI, 6));
            points.push(at(2.0, 18.0));
            points.extend(arc(4.0, 18.0, 2.0, 2.0, std::f32::consts::PI, std::f32::consts::FRAC_PI_2, 6));
            painter.add(egui::Shape::closed_line(points, stroke));
        }
        // Lucide `table-2`: rounded square with a top header row and left column.
        TreeIcon::Table => {
            let bounds = egui::Rect::from_min_max(at(3.0, 3.0), at(21.0, 21.0));
            painter.rect_stroke(bounds, 2.0 * k, stroke, egui::StrokeKind::Middle);
            painter.line_segment([at(3.0, 9.0), at(21.0, 9.0)], stroke);
            painter.line_segment([at(9.0, 3.0), at(9.0, 21.0)], stroke);
        }
        // Lucide `eye`: lens outline + pupil.
        TreeIcon::View => {
            let mut lens = arc(12.0, 12.0, 9.9, 6.6, 0.0, std::f32::consts::TAU, 30);
            lens.pop();
            painter.add(egui::Shape::closed_line(lens, stroke));
            painter.circle_stroke(at(12.0, 12.0), 3.0 * k, stroke);
        }
        // Lucide `file-code-2` (script): folded page with code brackets.
        TreeIcon::Procedure | TreeIcon::Function => {
            let mut page = vec![at(4.0, 12.15), at(4.0, 4.0)];
            page.extend(arc(6.0, 4.0, 2.0, 2.0, std::f32::consts::PI, 1.5 * std::f32::consts::PI, 6));
            page.push(at(14.0, 2.0));
            page.extend(quad((14.0, 2.0), (18.6, 2.8), (20.0, 8.0), 8));
            page.push(at(20.0, 20.0));
            page.extend(arc(18.0, 20.0, 2.0, 2.0, 0.0, std::f32::consts::FRAC_PI_2, 6));
            page.push(at(14.65, 22.0));
            painter.add(egui::Shape::line(page, stroke));
            let mut fold = vec![at(14.0, 2.0), at(14.0, 7.0)];
            fold.extend(quad((14.0, 7.0), (14.0, 8.0), (15.0, 8.0), 3));
            fold.push(at(20.0, 8.0));
            painter.add(egui::Shape::line(fold, stroke));
            painter.add(egui::Shape::line(
                vec![at(5.0, 16.0), at(2.0, 19.0), at(5.0, 22.0)],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![at(9.0, 22.0), at(12.0, 19.0), at(9.0, 16.0)],
                stroke,
            ));
        }
        // Lucide `play`: rounded outlined triangle for SQL Server Agent.
        TreeIcon::Agent => {
            let points = vec![
                at(5.0, 6.1),
                at(5.5, 4.8),
                at(7.0, 4.4),
                at(18.3, 10.5),
                at(19.5, 11.3),
                at(20.0, 12.0),
                at(19.5, 12.7),
                at(18.3, 13.5),
                at(7.0, 19.6),
                at(5.5, 19.2),
                at(5.0, 17.9),
            ];
            painter.add(egui::Shape::closed_line(points, stroke));
        }
        TreeIcon::Dot => {
            painter.circle_filled(rect.center(), 3.5, color);
        }
    }
}

fn paint_plug_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let stroke = egui::Stroke::new(1.4, color);
    let c = rect.center();
    painter.line_segment([egui::pos2(c.x - 4.0, c.y - 9.0), egui::pos2(c.x - 4.0, c.y - 4.0)], stroke);
    painter.line_segment([egui::pos2(c.x + 4.0, c.y - 9.0), egui::pos2(c.x + 4.0, c.y - 4.0)], stroke);
    painter.rect_stroke(
        egui::Rect::from_center_size(egui::pos2(c.x, c.y + 1.0), egui::vec2(12.0, 10.0)),
        3.0,
        stroke,
        egui::StrokeKind::Inside,
    );
    painter.line_segment([egui::pos2(c.x, c.y + 6.0), egui::pos2(c.x, c.y + 11.0)], stroke);
}

struct TreeRow {
    response: egui::Response,
    chevron_rect: Option<egui::Rect>,
}

#[allow(clippy::too_many_arguments)]
fn tree_row(
    ui: &mut egui::Ui,
    depth: usize,
    label: &str,
    right: Option<&str>,
    chevron: Option<bool>,
    icon: Option<TreeIcon>,
    selected: bool,
    muted: bool,
) -> TreeRow {
    tree_row_inner(
        ui, depth, label, right, chevron, icon, selected, muted, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn tree_row_with_status(
    ui: &mut egui::Ui,
    depth: usize,
    label: &str,
    right: Option<&str>,
    chevron: Option<bool>,
    icon: Option<TreeIcon>,
    selected: bool,
    muted: bool,
    inline_status: Option<(&str, egui::Color32)>,
) -> TreeRow {
    tree_row_inner(
        ui,
        depth,
        label,
        right,
        chevron,
        icon,
        selected,
        muted,
        inline_status,
    )
}

#[allow(clippy::too_many_arguments)]
fn tree_row_inner(
    ui: &mut egui::Ui,
    depth: usize,
    label: &str,
    right: Option<&str>,
    chevron: Option<bool>,
    icon: Option<TreeIcon>,
    selected: bool,
    muted: bool,
    inline_status: Option<(&str, egui::Color32)>,
) -> TreeRow {
    let tokens = Tokens::of(ui.ctx());
    let faint = faint_color(ui.visuals().dark_mode);
    let width = ui.available_width().max(80.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, TREE_ROW_HEIGHT), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let row_rect = rect.shrink2(egui::vec2(2.0, 1.0));
    if selected {
        painter.rect_filled(
            row_rect,
            5.0,
            mix_color(tokens.surface.panel, tokens.accent.default, 0.14),
        );
    } else if hovered {
        painter.rect_filled(row_rect, 5.0, tokens.surface.raised);
    }
    let mut x = rect.left() + 6.0 + depth as f32 * 14.0;
    let mut chevron_rect = None;
    if let Some(open) = chevron {
        let cr = egui::Rect::from_center_size(
            egui::pos2(x + 6.0, rect.center().y),
            egui::vec2(12.0, 12.0),
        );
        chevron_rect = Some(cr);
        if open {
            Icon::ChevronDown.paint(
                painter,
                cr,
                if hovered || selected {
                    tokens.text.default
                } else {
                    tokens.text.muted
                },
            );
        } else {
            Icon::ChevronRight.paint(
                painter,
                cr,
                if hovered || selected {
                    tokens.text.default
                } else {
                    tokens.text.muted
                },
            );
        }
        x += 15.0;
    }
    let soft_text = mix_color(tokens.text.default, tokens.text.muted, 0.32);
    let text_color = if muted {
        faint
    } else if selected || hovered {
        tokens.text.default
    } else {
        soft_text
    };
    if let Some(icon) = icon {
        let icon_size = match icon {
            TreeIcon::Folder => 13.0,
            TreeIcon::Dot => 7.0,
            _ => 14.0,
        };
        let ir = egui::Rect::from_center_size(
            egui::pos2(x + 7.0, rect.center().y),
            egui::vec2(icon_size, icon_size),
        );
        let icon_color = if matches!(icon, TreeIcon::Dot) && !muted {
            tokens.status.success
        } else {
            text_color
        };
        paint_tree_icon(painter, ir, icon, icon_color);
        x += 18.0;
    }
    let label_font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let right_font = egui::FontId::new(10.0, egui::FontFamily::Proportional);
    let mut right_width = 0.0;
    if let Some(right) = right {
        let galley = painter.layout_no_wrap(right.to_string(), right_font.clone(), faint);
        right_width = galley.size().x;
        painter.galley(
            egui::pos2(
                rect.right() - 8.0 - right_width,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            faint,
        );
    }
    let available_end = rect.right()
        - 8.0
        - right_width
        - if right.is_some() { 6.0 } else { 0.0 };
    let max_width = (available_end - x).max(12.0);
    if let Some((status, status_color)) = inline_status {
        let status_font = egui::FontId::new(10.5, egui::FontFamily::Proportional);
        let status_galley = painter.layout_no_wrap(
            format!("({status})"),
            status_font,
            status_color,
        );
        let status_width = status_galley.size().x;
        let gap = 5.0;
        let label_max = (available_end - x - status_width - gap).max(12.0);
        let label_width = paint_elided(
            painter,
            egui::pos2(x, rect.center().y - 7.0),
            label,
            label_font,
            text_color,
            label_max,
        );
        let status_x = (x + label_width + gap).min((available_end - status_width).max(x));
        painter.galley(
            egui::pos2(
                status_x,
                rect.center().y - status_galley.size().y / 2.0,
            ),
            status_galley,
            status_color,
        );
    } else {
        paint_elided(
            painter,
            egui::pos2(x, rect.center().y - 7.0),
            label,
            label_font,
            text_color,
            max_width,
        );
    }
    TreeRow {
        response,
        chevron_rect,
    }
}

fn tree_empty(ui: &mut egui::Ui, depth: usize, text: &str, danger: bool) {
    let tokens = Tokens::of(ui.ctx());
    let color = if danger {
        tokens.status.danger
    } else {
        faint_color(ui.visuals().dark_mode)
    };
    ui.horizontal(|ui| {
        ui.add_space(12.0 + depth as f32 * 14.0);
        ui.add(
            egui::Label::new(egui::RichText::new(text).size(11.0).color(color)).wrap(),
        );
    });
}

struct TreeUi<'a> {
    states: &'a mut HashMap<u64, ConnectionTreeState>,
    collapsed_nodes: &'a mut Vec<String>,
    active_connection_id: Option<u64>,
    browse_connection_id: Option<u64>,
    search: &'a str,
    dark: bool,
    active_sessions: &'a HashSet<u64>,
    action: &'a mut Option<TreeAction>,
    tree_changed: &'a mut bool,
    pending_collapse: &'a mut Option<(u64, Instant)>,
    group_rename: &'a mut Option<GroupRenameState>,
    nav_items: Vec<NavEntry>,
}

impl<'a> TreeUi<'a> {
    fn toggle_open(&mut self, key: &str, default_open: bool) {
        if record_collapsing_click(self.collapsed_nodes, key, default_open) {
            *self.tree_changed = true;
        }
    }

    fn row_matches(&self, name: &str) -> bool {
        self.search.is_empty() || name.to_lowercase().contains(self.search)
    }
}

impl DbCraftApp {
    pub(super) fn show_object_tree(&mut self, ui: &mut egui::Ui) {
        let mut action: Option<TreeAction> = None;
        let tokens = Tokens::of(ui.ctx());
        let faint = faint_color(self.dark);
        let dark = self.dark;

        egui::Frame::new()
            .fill(tokens.surface.panel)
            .inner_margin(egui::Margin {
                left: 12,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 36.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.label(
                            egui::RichText::new("连接")
                                .strong()
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let plus = toolbar_icon_button(ui, "新建连接", false, |painter, rect, color| {
                                Icon::Plus.paint(painter, rect, color);
                            });
                            if plus.clicked() {
                                action = Some(TreeAction::NewConnection);
                            }
                            let transfer = toolbar_icon_button(
                                ui,
                                "导入 / 导出连接配置",
                                false,
                                paint_transfer_icon,
                            );
                            let has_connections = !self.connections.is_empty();
                            egui::Popup::menu(&transfer).show(|ui| {
                                if ui
                                    .add_enabled(
                                        has_connections,
                                        egui::Button::new("导出连接配置…"),
                                    )
                                    .clicked()
                                {
                                    action = Some(TreeAction::OpenExportConnectionPicker);
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(
                                        has_connections,
                                        egui::Button::new("导出全部连接"),
                                    )
                                    .clicked()
                                {
                                    action = Some(TreeAction::ExportConnections);
                                    ui.close();
                                }
                                if ui.button("导入连接…").clicked() {
                                    action = Some(TreeAction::ImportConnections);
                                    ui.close();
                                }
                            });
                        });
                    },
                );
            });
        let (header_line, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(header_line, 0.0, tokens.border.default);

        if self.connections.is_empty() {
            let tokens = Tokens::of(ui.ctx());
            let faint = faint_color(dark);
            ui.add_space(64.0);
            ui.vertical_centered(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                paint_plug_icon(ui.painter(), icon_rect, faint);
                ui.add_space(8.0);
                ui.label(egui::RichText::new("还没有连接").size(12.0).color(faint));
                ui.add_space(8.0);
                let button = egui::Button::new(
                    egui::RichText::new("新建第一个连接").size(11.5),
                )
                .fill(tokens.surface.overlay)
                .stroke(egui::Stroke::new(1.0, tokens.border.default))
                .corner_radius(6);
                if ui.add(button).clicked() {
                    action = Some(TreeAction::NewConnection);
                }
            });
            if let Some(action) = action {
                self.handle_tree_action(ui.ctx(), action);
            }
            return;
        }

        // Search box.
        egui::Frame::new()
            .fill(tokens.surface.overlay)
            .stroke(egui::Stroke::new(1.0, tokens.border.default))
            .corner_radius(7.0)
            .inner_margin(egui::Margin::symmetric(8, 0))
            .outer_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 28.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (icon_rect, _) =
                            ui.allocate_exact_size(egui::vec2(13.0, 13.0), egui::Sense::hover());
                        Icon::Search.paint(ui.painter(), icon_rect, tokens.text.muted);
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.connection_search)
                                .frame(egui::Frame::NONE)
                                .hint_text(
                                    egui::RichText::new("搜索连接 / 表 / 视图 / 作业…（Enter 搜定义）")
                                        .size(11.0)
                                        .color(faint),
                                )
                                .desired_width(ui.available_width().max(20.0))
                                .margin(egui::Margin::symmetric(0, 5)),
                        );
                        if response.has_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Escape))
                        {
                            self.connection_search.clear();
                        }
                        if response.has_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter))
                        {
                            let query = self.connection_search.trim().to_string();
                            if !query.is_empty() {
                                let active_connection_id = self
                                    .active_tab
                                    .and_then(|index| self.tabs.get(index))
                                    .map(|tab| tab.connection_id);
                                if active_connection_id.is_some() {
                                    action = Some(TreeAction::OpenObjectSearch(query));
                                } else {
                                    self.status = "请先选择一个连接".into();
                                }
                            }
                        }
                    },
                );
            });

        let needle = self.connection_search.trim().to_lowercase();
        let default_system = self.settings.show_system_objects;
        let connection_ids: Vec<u64> =
            self.connections.list().iter().map(|profile| profile.id).collect();
        for id in connection_ids {
            let show_system = self
                .connections
                .get(id)
                .and_then(|profile| profile.show_system_objects)
                .unwrap_or(default_system);
            self.tree_states
                .entry(id)
                .or_insert_with(|| ConnectionTreeState::new(show_system));
        }
        let profiles: Vec<ConnectionProfile> = self
            .connections
            .list()
            .iter()
            .filter(|profile| {
                connection_matches_search(profile, &needle, &self.metadata, &self.tree_states)
            })
            .cloned()
            .collect();
        let (groups, ungrouped, has_groups) = build_group_tree(&profiles);
        // Expanding a connection from persisted state should start loading its
        // browse session immediately instead of waiting for a click.
        let expanded_ids: Vec<u64> = self
            .connections
            .list()
            .iter()
            .filter(|profile| {
                collapsing_is_open(
                    &self.settings.collapsed_tree_nodes,
                    &format!("connection:{}", profile.id),
                    false,
                )
            })
            .map(|profile| profile.id)
            .collect();
        for id in expanded_ids {
            let needs_load = self.tree_states.get(&id).is_some_and(|state| {
                state.status == TreeStatus::Idle || state.status == TreeStatus::Error
            });
            if needs_load {
                self.open_connection_tree(ui.ctx(), id, None);
            }
        }
        let active_connection_id = self
            .active_tab
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.connection_id);
        let browse_connection_id = self.browse_connection_id;
        let active_sessions: HashSet<u64> = self
            .tabs
            .iter()
            .filter(|tab| tab.session.is_some())
            .map(|tab| tab.connection_id)
            .collect();
        let mut group_rename = self.group_rename.take();
        let mut tree_changed = false;

        {
            let metadata = &self.metadata;
            let mut tree = TreeUi {
                states: &mut self.tree_states,
                collapsed_nodes: &mut self.settings.collapsed_tree_nodes,
                active_connection_id,
                browse_connection_id,
                search: &needle,
                dark,
                active_sessions: &active_sessions,
                action: &mut action,
                tree_changed: &mut tree_changed,
                pending_collapse: &mut self.pending_connection_collapse,
                group_rename: &mut group_rename,
                nav_items: Vec::new(),
            };
            let pointer_in_sidebar = ui.rect_contains_pointer(ui.max_rect());
            egui::ScrollArea::vertical()
                .id_salt("sidebar-tree-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if profiles.is_empty() {
                        ui.add_space(16.0);
                        tree_empty(ui, 0, "没有匹配的连接或对象", false);
                        return;
                    }
                    if has_groups {
                        if !ungrouped.is_empty() {
                            let open = tree.render_group_header(
                                ui,
                                "未分组",
                                "",
                                ungrouped.len(),
                                0,
                                ungrouped.first().map(|profile| profile.id),
                                false,
                                metadata,
                            );
                            if open {
                                for profile in &ungrouped {
                                    tree.render_connection(ui, profile, metadata);
                                }
                            }
                        }
                        for node in &groups {
                            tree.render_group_node(ui, node, 0, metadata);
                        }
                    } else {
                        for profile in &profiles {
                            tree.render_connection(ui, profile, metadata);
                        }
                    }
                    tree.handle_keyboard(ui, pointer_in_sidebar);
                });
        }
        self.group_rename = group_rename;
        if tree_changed {
            self.save_settings();
        }
        if let Some(action) = action {
            self.handle_tree_action(ui.ctx(), action);
        }
    }
}

impl<'a> TreeUi<'a> {
    fn push_nav(
        &mut self,
        key: impl Into<String>,
        connection_id: u64,
        action: Option<TreeAction>,
        rect: egui::Rect,
    ) {
        self.nav_items.push(NavEntry {
            key: key.into(),
            connection_id,
            action,
            rect,
        });
    }

    fn handle_keyboard(&mut self, ui: &mut egui::Ui, pointer_in_sidebar: bool) {
        if !pointer_in_sidebar || self.nav_items.is_empty() {
            return;
        }
        if ui.ctx().memory(|memory| memory.focused()).is_some() {
            return;
        }
        let (down, up, home, end, enter) = ui.input_mut(|input| {
            (
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                input.consume_key(egui::Modifiers::NONE, egui::Key::Home),
                input.consume_key(egui::Modifiers::NONE, egui::Key::End),
                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
            )
        });
        if !(down || up || home || end || enter) {
            return;
        }
        let selected_key = self
            .states
            .values()
            .find_map(|state| state.selected.clone());
        let current = selected_key
            .as_deref()
            .and_then(|key| self.nav_items.iter().position(|item| item.key == key));
        if enter {
            if let Some(index) = current
                && let Some(action) = self.nav_items[index].action.clone()
            {
                *self.action = Some(action);
            }
            return;
        }
        let last = self.nav_items.len() - 1;
        let target_index = if home {
            0
        } else if end {
            last
        } else if down {
            current.map_or(0, |index| (index + 1).min(last))
        } else {
            current.map_or(0, |index| index.saturating_sub(1))
        };
        let key = self.nav_items[target_index].key.clone();
        let connection_id = self.nav_items[target_index].connection_id;
        let rect = self.nav_items[target_index].rect;
        for state in self.states.values_mut() {
            state.selected = None;
        }
        if let Some(state) = self.states.get_mut(&connection_id) {
            state.selected = Some(key);
        }
        ui.scroll_to_rect(rect.expand2(egui::vec2(0.0, 4.0)), Some(egui::Align::Center));
        ui.ctx().request_repaint();
    }

    #[allow(clippy::too_many_arguments)]
    fn render_group_header(
        &mut self,
        ui: &mut egui::Ui,
        name: &str,
        path: &str,
        count: usize,
        depth: usize,
        nav_connection: Option<u64>,
        editable: bool,
        _metadata: &HashMap<u64, Metadata>,
    ) -> bool {
        let key = if path.is_empty() {
            "group:".to_string()
        } else {
            format!("group:{path}")
        };
        let mut open = if !self.search.is_empty() {
            true
        } else {
            collapsing_is_open(self.collapsed_nodes, &key, true)
        };
        let renaming = self
            .group_rename
            .as_ref()
            .is_some_and(|state| state.path == path);
        if renaming {
            let tokens = Tokens::of(ui.ctx());
            let dark = self.dark;
            let faint = faint_color(dark);
            let width = ui.available_width().max(80.0);
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(width, TREE_ROW_HEIGHT), egui::Sense::hover());
            let painter = ui.painter();
            let x = rect.left() + 6.0 + depth as f32 * 14.0;
            let cr = egui::Rect::from_center_size(
                egui::pos2(x + 6.0, rect.center().y),
                egui::vec2(12.0, 12.0),
            );
            if open {
                Icon::ChevronDown.paint(painter, cr, tokens.text.muted);
            } else {
                Icon::ChevronRight.paint(painter, cr, tokens.text.muted);
            }
            let count_text = count.to_string();
            let right_font = egui::FontId::new(10.0, egui::FontFamily::Proportional);
            let galley = painter.layout_no_wrap(count_text, right_font, faint);
            let right_width = galley.size().x;
            painter.galley(
                egui::pos2(rect.right() - 8.0 - right_width, rect.center().y - galley.size().y / 2.0),
                galley,
                faint,
            );
            let edit_rect = egui::Rect::from_min_max(
                egui::pos2(x + 16.0, rect.top() + 2.0),
                egui::pos2(rect.right() - right_width - 12.0, rect.bottom() - 2.0),
            );
            let mut commit = false;
            let mut cancel = false;
            if let Some(state) = self.group_rename.as_mut() {
                let response = ui.put(
                    edit_rect,
                    egui::TextEdit::singleline(&mut state.value)
                        .frame(egui::Frame::NONE)
                        .font(egui::FontId::new(11.5, egui::FontFamily::Proportional)),
                );
                if state.focus {
                    response.request_focus();
                    state.focus = false;
                }
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
                if enter && (response.has_focus() || response.lost_focus()) {
                    commit = true;
                } else if escape && response.has_focus() {
                    cancel = true;
                } else if response.lost_focus() {
                    cancel = true;
                }
            }
            if commit {
                if let Some(state) = self.group_rename.take() {
                    let value = state.value.trim().to_string();
                    if !value.is_empty() && !value.contains('/') && value != state.name {
                        *self.action = Some(TreeAction::RenameGroup {
                            old: state.path,
                            new: value,
                        });
                    } else if value.contains('/') {
                        *self.group_rename = Some(GroupRenameState {
                            path: state.path,
                            name: state.name,
                            value,
                            focus: true,
                        });
                    }
                }
            } else if cancel {
                *self.group_rename = None;
            }
            return open;
        }
        let count_text = count.to_string();
        let selected = nav_connection.is_some_and(|connection_id| {
            self.states.get(&connection_id).is_some_and(|state| {
                state.selected.as_deref() == Some(key.as_str())
            })
        });
        let row = tree_row(
            ui,
            depth,
            name,
            Some(&count_text),
            Some(open),
            None,
            selected,
            false,
        );
        let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Some(connection_id) = nav_connection {
            self.push_nav(
                key.clone(),
                connection_id,
                Some(TreeAction::ToggleTreeKey {
                    key: key.clone(),
                    default_open: true,
                }),
                response.rect,
            );
        }
        if let Some(id) = response.dnd_release_payload::<u64>() {
            *self.action = Some(TreeAction::MoveToGroup(
                *id,
                if path.is_empty() {
                    None
                } else {
                    Some(path.to_string())
                },
            ));
        }
        if response.clicked() && editable && self.search.is_empty() {
            self.toggle_open(&key, true);
            open = !open;
        }
        if editable {
            let mut rename = false;
            let mut delete = false;
            response.clone().context_menu(|ui| {
                if ui.button("重命名分组").clicked() {
                    rename = true;
                    ui.close();
                }
                if ui
                    .button(egui::RichText::new("删除分组").color(Tokens::of(ui.ctx()).status.danger))
                    .clicked()
                {
                    delete = true;
                    ui.close();
                }
            });
            if rename {
                *self.group_rename = Some(GroupRenameState {
                    path: path.to_string(),
                    name: name.to_string(),
                    value: name.to_string(),
                    focus: true,
                });
            }
            if delete {
                *self.action = Some(TreeAction::RequestDeleteGroup(path.to_string()));
            }
        }
        open
    }

    fn render_group_node(
        &mut self,
        ui: &mut egui::Ui,
        node: &GroupNode,
        depth: usize,
        metadata: &HashMap<u64, Metadata>,
    ) {
        let open = self.render_group_header(
            ui,
            &node.name,
            &node.path,
            count_group(node),
            depth,
            first_connection_id(node),
            true,
            metadata,
        );
        if !open {
            return;
        }
        for profile in &node.connections {
            self.render_connection(ui, profile, metadata);
        }
        for child in &node.children {
            self.render_group_node(ui, child, depth + 1, metadata);
        }
    }

    fn render_connection(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        metadata: &HashMap<u64, Metadata>,
    ) {
        let connection_id = profile.id;
        let tokens = Tokens::of(ui.ctx());
        let dark = self.dark;
        let faint = faint_color(dark);
        let key = format!("connection:{connection_id}");
        let mut open = collapsing_is_open(self.collapsed_nodes, &key, false);
        let (status, status_message) = {
            let state = self.states.get(&connection_id);
            let raw = state.map(|state| state.status).unwrap_or(TreeStatus::Idle);
            let effective = if raw == TreeStatus::Idle
                && self.active_sessions.contains(&connection_id)
            {
                TreeStatus::Ready
            } else {
                raw
            };
            (effective, state.and_then(|state| state.message.clone()))
        };

        let width = ui.available_width().max(120.0);
        let (outer_rect, _) =
            ui.allocate_exact_size(egui::vec2(width, 42.0), egui::Sense::hover());
        let expand_rect =
            egui::Rect::from_min_size(outer_rect.min, egui::vec2(18.0, 42.0));
        let delete_rect = egui::Rect::from_min_max(
            egui::pos2(outer_rect.right() - 22.0, outer_rect.top()),
            outer_rect.max,
        );
        let card_rect = egui::Rect::from_min_max(
            egui::pos2(outer_rect.left() + 18.0, outer_rect.top()),
            egui::pos2(outer_rect.right() - 22.0, outer_rect.bottom()),
        );
        let expand_resp = ui.interact(
            expand_rect,
            ui.make_persistent_id(("connection-expand", connection_id)),
            egui::Sense::click(),
        );
        let card_resp = ui.interact(
            card_rect,
            ui.make_persistent_id(("connection-card", connection_id)),
            egui::Sense::click(),
        );
        let delete_resp = ui.interact(
            delete_rect,
            ui.make_persistent_id(("connection-delete", connection_id)),
            egui::Sense::click(),
        );
        let row_hovered = expand_resp.hovered() || card_resp.hovered() || delete_resp.hovered();
        let active = self.active_connection_id == Some(connection_id)
            || self.browse_connection_id == Some(connection_id);
        let selected = self.states.get(&connection_id).is_some_and(|state| {
            state.selected.as_deref() == Some(key.as_str())
        });
        self.push_nav(
            key.clone(),
            connection_id,
            Some(TreeAction::ToggleTreeKey {
                key: key.clone(),
                default_open: false,
            }),
            card_rect,
        );

        let painter = ui.painter();
        if expand_resp.hovered() || expand_resp.has_focus() {
            painter.rect_filled(expand_rect.shrink(2.0), 5.0, tokens.surface.raised);
        }
        let card = egui::Rect::from_min_max(
            egui::pos2(card_rect.left(), card_rect.top() + 1.0),
            egui::pos2(card_rect.right(), card_rect.bottom() - 2.0),
        );
        if active || selected {
            painter.rect_filled(
                card,
                8.0,
                mix_color(
                    tokens.surface.panel,
                    tokens.accent.default,
                    if selected { 0.14 } else { 0.08 },
                ),
            );
            painter.rect_stroke(
                card,
                8.0,
                egui::Stroke::new(
                    1.0,
                    mix_color(
                        tokens.border.default,
                        tokens.accent.default,
                        if selected { 0.45 } else { 0.28 },
                    ),
                ),
                egui::StrokeKind::Inside,
            );
        } else if card_resp.hovered() {
            painter.rect_filled(card, 8.0, tokens.surface.raised);
        }
        let expand_color = if expand_resp.hovered() {
            tokens.text.default
        } else {
            tokens.text.muted
        };
        let chevron_rect =
            egui::Rect::from_center_size(expand_rect.center(), egui::vec2(10.0, 10.0));
        if open {
            Icon::ChevronDown.paint(painter, chevron_rect, expand_color);
        } else {
            Icon::ChevronRight.paint(painter, chevron_rect, expand_color);
        }

        let bar = egui::Rect::from_min_size(
            egui::pos2(card.left() + 4.0, card.top() + 6.0),
            egui::vec2(3.0, card.height() - 12.0),
        );
        painter.rect_filled(bar, 1.5, dialect_color(profile.kind, dark));
        // Reference connection row shows both the inset dialect bar and an
        // 8px colored dot before the connection name.
        painter.circle_filled(
            egui::pos2(card.left() + 17.0, card.center().y),
            4.0,
            dialect_color(profile.kind, dark),
        );

        // Environment badge and status dot at the right side of the card.
        let (env_label, env_tag) = environment_tag(profile);
        let badge_font = egui::FontId::new(9.0, egui::FontFamily::Proportional);
        let (badge_text_color, badge_bg) = environment_colors(env_tag, dark);
        let badge_galley = painter.layout_no_wrap(env_label.to_string(), badge_font, badge_text_color);
        let badge_w = badge_galley.size().x + 8.0;
        let badge_rect = egui::Rect::from_center_size(
            egui::pos2(card.right() - 8.0 - badge_w / 2.0, card.center().y),
            egui::vec2(badge_w, 16.0),
        );
        painter.rect_filled(badge_rect, 4.0, badge_bg);
        painter.galley(
            egui::pos2(
                badge_rect.center().x - badge_galley.size().x / 2.0,
                badge_rect.center().y - badge_galley.size().y / 2.0,
            ),
            badge_galley,
            badge_text_color,
        );
        let dot_center = egui::pos2(badge_rect.left() - 10.0, card.center().y);
        let dot_color = match status {
            TreeStatus::Ready => tokens.status.success,
            TreeStatus::Opening => tokens.status.warning,
            TreeStatus::Error => tokens.status.danger,
            TreeStatus::Idle => faint,
        };
        if status == TreeStatus::Ready {
            painter.circle_filled(dot_center, 5.0, mix_color(tokens.surface.panel, tokens.status.success, 0.18));
        }
        painter.circle_filled(dot_center, 3.5, dot_color);

        let text_x = card.left() + 29.0;
        let right_reserved = badge_w + 24.0;
        let name_max = (card.right() - right_reserved - text_x).max(30.0);
        paint_elided(
            painter,
            egui::pos2(text_x, card.top() + 6.0),
            &profile.name,
            egui::FontId::new(12.0, egui::FontFamily::Proportional),
            if active { tokens.text.strong } else { tokens.text.default },
            name_max,
        );
        let summary = match profile.kind {
            // SQLite 显示完整文件路径。
            ConnectionKind::Sqlite => profile.target.clone(),
            // 连接级只显示服务地址（IP/主机），不显示数据库名。
            ConnectionKind::Mysql | ConnectionKind::Mssql => {
                connection_target_label(profile)
            }
        };
        let mut subtitle_parts = vec![profile.kind.label().to_string()];
        if let Some(server_name) = profile
            .server_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            subtitle_parts.push(server_name.to_string());
        }
        if profile.read_only {
            subtitle_parts.push("只读".into());
        }
        subtitle_parts.push(summary);
        let subtitle = subtitle_parts.join(" · ");
        paint_elided(
            painter,
            egui::pos2(text_x, card.top() + 23.0),
            &subtitle,
            egui::FontId::new(10.0, egui::FontFamily::Proportional),
            faint,
            (card.right() - right_reserved - text_x).max(30.0),
        );

        // Hover-only delete button (X).
        if row_hovered || delete_resp.has_focus() {
            if delete_resp.hovered() {
                painter.rect_filled(delete_rect.shrink(3.0), 5.0, mix_color(tokens.surface.panel, tokens.status.danger, 0.16));
            }
            let color = if delete_resp.hovered() {
                tokens.status.danger
            } else {
                tokens.text.muted
            };
            let center = delete_rect.center();
            let stroke = egui::Stroke::new(1.3, color);
            painter.line_segment(
                [egui::pos2(center.x - 3.5, center.y - 3.5), egui::pos2(center.x + 3.5, center.y + 3.5)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(center.x + 3.5, center.y - 3.5), egui::pos2(center.x - 3.5, center.y + 3.5)],
                stroke,
            );
        }

        let expand_clicked = expand_resp.clicked();
        let card_clicked = card_resp.clicked();
        let card_double = card_resp.double_clicked();
        let delete_clicked = delete_resp.clicked();

        let mut hover_text = format!(
            "{} · {}\n单击展开对象，双击新建查询，右键查看更多操作",
            profile.name,
            profile.kind.label()
        );
        if profile.read_only {
            hover_text.push_str("\n只读连接：禁止编辑数据与结构");
        }
        if let Some(server_name) = profile
            .server_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            hover_text.push_str(&format!("\n服务器：{server_name}"));
        }
        if status == TreeStatus::Error {
            if let Some(message) = &status_message {
                hover_text.push_str(&format!("\n连接失败：{message}"));
            }
        } else if status == TreeStatus::Opening {
            hover_text.push_str("\n连接中");
        }
        let _ = card_resp.clone().on_hover_text(hover_text);
        let _ = expand_resp
            .clone()
            .on_hover_text(if open { "收起对象" } else { "展开对象" });

        if delete_clicked {
            *self.pending_collapse = None;
            *self.action = Some(TreeAction::RequestDeleteConnection(connection_id));
        }
        card_resp.dnd_set_drag_payload(profile.id);
        if let Some(id) = card_resp.dnd_release_payload::<u64>() {
            if *id != profile.id {
                *self.action = Some(TreeAction::MoveToGroup(*id, profile.group.clone()));
            }
        }
        if expand_clicked {
            if open {
                self.toggle_open(&key, false);
                open = false;
            } else {
                self.toggle_open(&key, false);
                open = true;
                *self.action = Some(TreeAction::OpenTree(connection_id));
            }
        }
        if card_double {
            *self.pending_collapse = None;
            *self.action = Some(TreeAction::NewTab(connection_id));
        } else if card_clicked {
            if !open {
                self.toggle_open(&key, false);
                open = true;
                *self.action = Some(TreeAction::OpenTree(connection_id));
            } else {
                *self.pending_collapse = Some((connection_id, Instant::now()));
                ui.ctx().request_repaint_after(COLLAPSE_DELAY);
            }
        }

        let profile_for_menu = profile.clone();
        let mut menu_action: Option<TreeAction> = None;
        card_resp.clone().context_menu(|ui| {
            let tokens = Tokens::of(ui.ctx());
            if ui.button("编辑连接").clicked() {
                menu_action = Some(TreeAction::EditConnection(profile_for_menu.id));
                ui.close();
            }
            if ui.button("复制连接").clicked() {
                menu_action = Some(TreeAction::DuplicateConnection(profile_for_menu.id));
                ui.close();
            }
            if ui.button("查询").clicked() {
                menu_action = Some(TreeAction::NewTab(profile_for_menu.id));
                ui.close();
            }
            if ui.button("对象搜索…").clicked() {
                menu_action = Some(TreeAction::OpenObjectSearchFor {
                    connection_id: profile_for_menu.id,
                    query: None,
                    database: None,
                });
                ui.close();
            }
            if ui
                .add_enabled(
                    status == TreeStatus::Ready,
                    egui::Button::new("刷新对象树"),
                )
                .clicked()
            {
                menu_action = Some(TreeAction::OpenTree(profile_for_menu.id));
                ui.close();
            }
            if ui.button("新建表…").clicked() {
                menu_action = Some(TreeAction::NewTableIn {
                    connection_id: profile_for_menu.id,
                    database: None,
                    schema: None,
                });
                ui.close();
            }
            if ui.button("导出数据库…").clicked() {
                menu_action = Some(TreeAction::ExportDatabase(profile_for_menu.id, None));
                ui.close();
            }
            if ui.button("断开连接").clicked() {
                menu_action = Some(TreeAction::DisconnectConnection(profile_for_menu.id));
                ui.close();
            }
            if ui
                .add_enabled(
                    profile_for_menu
                        .group
                        .as_deref()
                        .is_some_and(|group| !group.trim().is_empty()),
                    egui::Button::new("移到未分组"),
                )
                .clicked()
            {
                menu_action = Some(TreeAction::MoveToGroup(profile_for_menu.id, None));
                ui.close();
            }
            if ui
                .button(egui::RichText::new("删除连接").color(tokens.status.danger))
                .clicked()
            {
                menu_action =
                    Some(TreeAction::RequestDeleteConnection(profile_for_menu.id));
                ui.close();
            }
            ui.separator();
            if ui.button("重命名…").clicked() {
                menu_action = Some(TreeAction::Rename(profile_for_menu.id));
                ui.close();
            }
            if ui.button("分组…").clicked() {
                menu_action = Some(TreeAction::Group(profile_for_menu.id));
                ui.close();
            }
            if profile_for_menu.kind == ConnectionKind::Mysql && ui.button("导出用户与权限…").clicked() {
                menu_action = Some(TreeAction::ExportMysqlUsers(profile_for_menu.id));
                ui.close();
            }
            if ui.button("复制地址").clicked() {
                ui.ctx().copy_text(connection_target_label(&profile_for_menu));
                ui.close();
            }
            if ui.button("测试连接").clicked() {
                menu_action = Some(TreeAction::TestConnection(profile_for_menu.id));
                ui.close();
            }
        });
        if let Some(action) = menu_action {
            *self.action = Some(action);
        }

        if open {
            self.render_connection_body(ui, profile, metadata, 1);
        }
    }

    fn render_connection_body(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        metadata_map: &HashMap<u64, Metadata>,
        depth: usize,
    ) {
        let connection_id = profile.id;
        let metadata = metadata_map.get(&connection_id);
        let (status, message, show_system, schema_loading) = {
            let state = self.states.get(&connection_id);
            let raw = state.map(|state| state.status).unwrap_or(TreeStatus::Idle);
            let effective = if raw == TreeStatus::Idle
                && self.active_sessions.contains(&connection_id)
            {
                TreeStatus::Ready
            } else {
                raw
            };
            (
                effective,
                state.and_then(|state| state.message.clone()),
                state.map(|state| state.show_system_objects).unwrap_or(false),
                state.map(|state| state.schema_loading).unwrap_or(false),
            )
        };

        match status {
            TreeStatus::Opening => {
                tree_empty(ui, depth, "正在连接…", false);
                return;
            }
            TreeStatus::Error => {
                let text = format!(
                    "连接失败：{}",
                    message.as_deref().unwrap_or("原因未知")
                );
                tree_empty(ui, depth, &text, true);
                return;
            }
            TreeStatus::Idle => {
                tree_empty(ui, depth, "未连接", false);
                if !matches!(*self.action, Some(TreeAction::OpenTree(id)) if id == connection_id) {
                    *self.action = Some(TreeAction::OpenTree(connection_id));
                }
                return;
            }
            TreeStatus::Ready => {}
        }

        let tokens = Tokens::of(ui.ctx());
        let faint = faint_color(self.dark);
        let supported = matches!(profile.kind, ConnectionKind::Sqlite | ConnectionKind::Mssql);
        let mut system_enabled = show_system;
        ui.horizontal(|ui| {
            ui.add_space(14.0 + depth as f32 * 14.0);
            let response = ui
                .add_enabled(
                    supported && !schema_loading,
                    egui::Checkbox::new(&mut system_enabled, "显示系统对象"),
                )
                .on_hover_text(if supported {
                    "显示或隐藏数据库系统对象（如 sqlite_*、sys.*、master/msdb 系统表）"
                } else {
                    "当前连接类型没有可显示的系统对象"
                });
            if response.changed() {
                *self.action = Some(TreeAction::ToggleSystemObjectsFor(
                    connection_id,
                    system_enabled,
                ));
            }
        });
        if let Some(message) = message.filter(|message| !message.trim().is_empty()) {
            tree_empty(ui, depth, &message, true);
        }
        if schema_loading {
            tree_empty(ui, depth, "正在加载对象…", false);
        }
        ui.add_space(2.0);
        let Some(metadata) = metadata else {
            tree_empty(ui, depth, "元数据加载中…", false);
            return;
        };
        if profile.kind != ConnectionKind::Sqlite
            && (!metadata.database_infos.is_empty() || !metadata.databases.is_empty())
        {
            let infos: Vec<DatabaseInfo> = if !metadata.database_infos.is_empty() {
                metadata.database_infos.clone()
            } else {
                metadata
                    .databases
                    .iter()
                    .map(|database| DatabaseInfo::accessible(database))
                    .collect()
            };
            for info in &infos {
                self.render_database(ui, profile, metadata, info, depth);
            }
        } else {
            self.render_folders_for_db(ui, profile, metadata, None, None, depth);
        }
        if profile.kind == ConnectionKind::Mssql {
            self.render_agent_section(ui, profile, depth);
        }
        let _ = (tokens, faint);
    }

    fn render_database(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        metadata: &Metadata,
        info: &DatabaseInfo,
        depth: usize,
    ) {
        let database = info.name.as_str();
        let connection_id = profile.id;
        let tokens = Tokens::of(ui.ctx());
        let faint = faint_color(self.dark);
        let accessible = info.accessible;
        let current = metadata.current_database.as_deref() == Some(database);
        let system = is_system_database(profile.kind, database);
        let default_open = accessible && (!self.search.is_empty() || (current && !system));
        let key = format!("database:{connection_id}:{database}");
        let mut open = collapsing_is_open(self.collapsed_nodes, &key, default_open);
        if !self.search.is_empty() && accessible {
            open = true;
        }
        let loading = accessible
            && self
                .states
                .get(&connection_id)
                .is_some_and(|state| state.loading_databases.contains(database));
        let loaded = accessible
            && self
                .states
                .get(&connection_id)
                .is_some_and(|state| state.loaded_databases.contains(database));
        let status_text = info.status_text();
        let status_color = match info.status_severity() {
            crate::metadata::DatabaseStatusSeverity::Error => tokens.status.danger,
            crate::metadata::DatabaseStatusSeverity::Warning => tokens.status.warning,
            _ if info.has_mirroring() => tokens.accent.default,
            _ => faint,
        };
        let mut right = String::new();
        if current {
            right.push_str("当前");
        } else if system {
            right.push_str("系统");
        }
        let right_opt = if right.is_empty() { None } else { Some(right.as_str()) };
        let selected = self.states.get(&connection_id).is_some_and(|state| {
            state.selected.as_deref() == Some(key.as_str())
        });
        let inline_status = (!status_text.is_empty())
            .then_some((status_text.as_str(), status_color));
        let row = tree_row_with_status(
            ui,
            depth,
            database,
            right_opt,
            accessible.then_some(open),
            Some(TreeIcon::Database),
            selected,
            !accessible || (system && !current),
            inline_status,
        );
        let mut detail = if system {
            format!("{database}（系统数据库，默认收起）")
        } else {
            database.to_string()
        };
        if !info.state.is_empty() {
            let state_label = info.state_label();
            let label = if state_label.is_empty() {
                info.state.as_str()
            } else {
                state_label
            };
            detail.push_str(&format!("\n状态：{label}（{}）", info.state));
        }
        if info.has_mirroring() {
            detail.push_str(&format!(
                "\n镜像：{}",
                info.mirror_role_label()
            ));
            detail.push_str(&format!(
                "\n同步：{}",
                info.mirror_state_label()
            ));
            detail.push_str(&format!(
                "\n安全级别：{}",
                info.mirror_safety_label()
            ));
            if !info.mirror_partner.is_empty() {
                detail.push_str(&format!("\n伙伴：{}", info.mirror_partner));
            }
            if !info.mirror_witness.is_empty() {
                let witness_state = info.witness_state_label();
                detail.push_str(&format!(
                    "\n见证：{}{}",
                    info.mirror_witness,
                    if witness_state.is_empty() {
                        String::new()
                    } else {
                        format!("（{witness_state}）")
                    }
                ));
            }
        }
        if !info.availability_group.is_empty() {
            detail.push_str(&format!("\n可用性组：{}", info.availability_group));
        }
        if !info.sync_state.is_empty() {
            detail.push_str(&format!("\n同步状态：{}", info.sync_state));
        }
        if info.read_only {
            detail.push_str("\n只读数据库");
        }
        if !accessible {
            detail.push_str("\n该数据库当前不可访问；恢复或故障转移完成前不能展开。");
        }
        let response = row
            .response
            .on_hover_cursor(if accessible {
                egui::CursorIcon::PointingHand
            } else {
                egui::CursorIcon::NotAllowed
            })
            .on_hover_text(detail);
        let db_nav_key = format!("database:{connection_id}:{database}");
        let db_nav_action = if !accessible || current {
            None
        } else {
            Some(TreeAction::SetCurrentDatabase(
                connection_id,
                database.to_string(),
            ))
        };
        if accessible {
            self.push_nav(db_nav_key, connection_id, db_nav_action, response.rect);
        }
        let mut clicked_arrow = false;
        let mut clicked_label = false;
        if accessible && response.clicked() {
            if let Some(pointer) = response.interact_pointer_pos() {
                if row
                    .chevron_rect
                    .is_some_and(|rect| rect.contains(pointer))
                {
                    clicked_arrow = true;
                } else {
                    clicked_label = true;
                }
            }
        }
        if clicked_arrow && self.search.is_empty() {
            self.toggle_open(&key, default_open);
            open = !open;
            if open && accessible && !loading {
                *self.action = Some(TreeAction::RefreshDatabase(
                    connection_id,
                    database.to_string(),
                ));
            }
        }
        if clicked_label {
            let was_open = open;
            if self.search.is_empty() {
                self.toggle_open(&key, default_open);
                open = !open;
            }
            if open {
                if !current {
                    *self.action = Some(TreeAction::SetCurrentDatabase(
                        connection_id,
                        database.to_string(),
                    ));
                } else if !was_open || !loaded {
                    *self.action = Some(TreeAction::RefreshDatabase(
                        connection_id,
                        database.to_string(),
                    ));
                }
            }
        }
        if open
            && !loaded
            && !loading
            && self.action.is_none()
            && self
                .states
                .get(&connection_id)
                .is_some_and(|state| state.status == TreeStatus::Ready)
        {
            *self.action = Some(TreeAction::RefreshDatabase(
                connection_id,
                database.to_string(),
            ));
        }
        let database_owned = database.to_string();
        let profile_owned = profile.clone();
        let mut menu_action: Option<TreeAction> = None;
        if accessible {
        response.clone().context_menu(|ui| {
            let tokens = Tokens::of(ui.ctx());
            if ui
                .add_enabled(!current, egui::Button::new("设为当前库"))
                .clicked()
            {
                menu_action = Some(TreeAction::SetCurrentDatabase(
                    profile_owned.id,
                    database_owned.clone(),
                ));
                ui.close();
            }
            if ui.button("新建查询").clicked() {
                menu_action = Some(TreeAction::NewQueryInDatabase {
                    connection_id: profile_owned.id,
                    database: Some(database_owned.clone()),
                });
                ui.close();
            }
            if ui.button("在数据库中搜索…").clicked() {
                menu_action = Some(TreeAction::SearchInDatabase(
                    profile_owned.id,
                    database_owned.clone(),
                ));
                ui.close();
            }
            if ui.button("新建表…").clicked() {
                menu_action = Some(TreeAction::NewTableIn {
                    connection_id: profile_owned.id,
                    database: Some(database_owned.clone()),
                    schema: None,
                });
                ui.close();
            }
            if ui.button("新建视图…").clicked() {
                menu_action = Some(TreeAction::NewViewIn {
                    connection_id: profile_owned.id,
                    database: Some(database_owned.clone()),
                });
                ui.close();
            }
            if ui.button("导出数据库…").clicked() {
                menu_action = Some(TreeAction::ExportDatabase(
                    profile_owned.id,
                    Some(database_owned.clone()),
                ));
                ui.close();
            }
            if ui.button("刷新此库对象").clicked() {
                menu_action = Some(TreeAction::RefreshDatabase(
                    profile_owned.id,
                    database_owned.clone(),
                ));
                ui.close();
            }
            if ui.button("复制数据库名").clicked() {
                ui.ctx().copy_text(database_owned.clone());
                ui.close();
            }
            let _ = tokens;
        });
        }
        if let Some(action) = menu_action {
            *self.action = Some(action);
        }

        if !open || !accessible {
            return;
        }
        if loading {
            tree_empty(ui, depth + 1, "正在加载对象…", false);
        }
        self.render_folders_for_db(ui, profile, metadata, Some(database), None, depth + 1);
    }
}

fn group_by_schema<'a, T: ?Sized>(
    items: &[&'a T],
    schema_of: impl Fn(&'a T) -> Option<&'a str>,
) -> std::collections::BTreeMap<String, Vec<&'a T>> {
    let mut groups: std::collections::BTreeMap<String, Vec<&'a T>> =
        std::collections::BTreeMap::new();
    for item in items {
        let schema = schema_of(*item).unwrap_or("dbo").to_string();
        groups.entry(schema).or_default().push(*item);
    }
    groups
}

#[derive(Clone, Copy)]
enum ObjectFolderKind {
    Tables,
    Views,
    Procedures,
}

fn environment_colors(tag: &str, dark: bool) -> (egui::Color32, egui::Color32) {
    let (r, g, b): (u8, u8, u8) = match tag {
        "prod" => (248, 113, 113),
        "test" => (251, 191, 36),
        _ => (56, 189, 248),
    };
    let text = if dark {
        egui::Color32::from_rgb(
            r.saturating_add(125).min(255),
            g.saturating_add(125).min(255),
            b.saturating_add(125).min(255),
        )
    } else {
        egui::Color32::from_rgb(r.min(180), g.min(150), b.min(160))
    };
    let bg = egui::Color32::from_rgba_unmultiplied(r, g, b, if dark { 32 } else { 24 });
    (text, bg)
}

impl<'a> TreeUi<'a> {
    fn render_folders_for_db(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        metadata: &Metadata,
        database: Option<&str>,
        schema: Option<&str>,
        depth: usize,
    ) {
        let connection_id = profile.id;
        let db_matches = |item_db: Option<&str>| match (profile.kind, database, item_db) {
            (ConnectionKind::Sqlite, _, _) => true,
            (_, Some(database), item_db) => {
                item_db.is_some_and(|db| db.eq_ignore_ascii_case(database))
            }
            (_, None, _) => true,
        };
        let schema_matches = |item_schema: Option<&str>| match schema {
            Some(schema) => item_schema.is_some_and(|item| item.eq_ignore_ascii_case(schema)),
            None => true,
        };
        let tables: Vec<&TableMeta> = metadata
            .tables
            .iter()
            .filter(|table| {
                db_matches(table.database.as_deref())
                    && schema_matches(table.schema.as_deref())
                    && self.row_matches(&table.name)
            })
            .collect();
        let views: Vec<&TableMeta> = metadata
            .views
            .iter()
            .filter(|view| {
                db_matches(view.database.as_deref())
                    && schema_matches(view.schema.as_deref())
                    && self.row_matches(&view.name)
            })
            .collect();
        let routines: Vec<&RoutineMeta> = metadata
            .routines
            .iter()
            .filter(|routine| {
                db_matches(routine.database.as_deref())
                    && schema_matches(routine.schema.as_deref())
                    && self.row_matches(&routine.name)
            })
            .collect();

        let tables_key = format!(
            "tables:{connection_id}:{}:{}",
            database.unwrap_or(""),
            schema.unwrap_or("")
        );
        let open_tables = self.render_object_folder_header(
            ui,
            profile,
            database,
            schema,
            depth,
            ObjectFolderKind::Tables,
            "表",
            tables.len(),
        );
        if open_tables {
            let limit = self.object_limit(connection_id, &tables_key);
            let visible = &tables[..limit.min(tables.len())];
            if profile.kind == ConnectionKind::Mssql {
                let groups = group_by_schema(visible, |table| table.schema.as_deref());
                let schema_count = groups.len();
                for (schema_name, items) in groups {
                    let open_schema = self.render_mssql_schema_row(
                        ui,
                        profile,
                        database.unwrap_or(""),
                        "tables",
                        &schema_name,
                        items.len(),
                        depth + 1,
                        schema_count,
                    );
                    if open_schema {
                        for table in items {
                            self.render_table_row(ui, profile, metadata, table, depth + 2);
                        }
                    }
                }
            } else {
                for table in visible {
                    self.render_table_row(ui, profile, metadata, table, depth + 1);
                }
            }
            if tables.len() > visible.len() {
                self.render_show_more(
                    ui,
                    connection_id,
                    &tables_key,
                    tables.len() - visible.len(),
                    if profile.kind == ConnectionKind::Mssql { depth + 2 } else { depth + 1 },
                );
            }
        }

        let views_key = format!(
            "views:{connection_id}:{}:{}",
            database.unwrap_or(""),
            schema.unwrap_or("")
        );
        let open_views = self.render_object_folder_header(
            ui,
            profile,
            database,
            schema,
            depth,
            ObjectFolderKind::Views,
            "视图",
            views.len(),
        );
        if open_views {
            let limit = self.object_limit(connection_id, &views_key);
            let visible = &views[..limit.min(views.len())];
            if profile.kind == ConnectionKind::Mssql {
                let groups = group_by_schema(visible, |view| view.schema.as_deref());
                let schema_count = groups.len();
                for (schema_name, items) in groups {
                    let open_schema = self.render_mssql_schema_row(
                        ui,
                        profile,
                        database.unwrap_or(""),
                        "views",
                        &schema_name,
                        items.len(),
                        depth + 1,
                        schema_count,
                    );
                    if open_schema {
                        for view in items {
                            self.render_view_row(ui, profile, view, depth + 2);
                        }
                    }
                }
            } else {
                for view in visible {
                    self.render_view_row(ui, profile, view, depth + 1);
                }
            }
            if views.len() > visible.len() {
                self.render_show_more(
                    ui,
                    connection_id,
                    &views_key,
                    views.len() - visible.len(),
                    if profile.kind == ConnectionKind::Mssql { depth + 2 } else { depth + 1 },
                );
            }
        }

        if profile.kind != ConnectionKind::Sqlite {
            let routines_key = format!(
                "procedures:{connection_id}:{}:{}",
                database.unwrap_or(""),
                schema.unwrap_or("")
            );
            let open_procedures = self.render_object_folder_header(
                ui,
                profile,
                database,
                schema,
                depth,
                ObjectFolderKind::Procedures,
                "存储过程",
                routines.len(),
            );
            if open_procedures {
                let limit = self.object_limit(connection_id, &routines_key);
                let visible = &routines[..limit.min(routines.len())];
                if profile.kind == ConnectionKind::Mssql {
                    let groups = group_by_schema(visible, |routine| routine.schema.as_deref());
                    let schema_count = groups.len();
                    for (schema_name, items) in groups {
                        let open_schema = self.render_mssql_schema_row(
                            ui,
                            profile,
                            database.unwrap_or(""),
                            "procedures",
                            &schema_name,
                            items.len(),
                            depth + 1,
                            schema_count,
                        );
                        if open_schema {
                            for routine in items {
                                self.render_routine_row(ui, profile, routine, depth + 2);
                            }
                        }
                    }
                } else {
                    for routine in visible {
                        self.render_routine_row(ui, profile, routine, depth + 1);
                    }
                }
                if routines.len() > visible.len() {
                    self.render_show_more(
                        ui,
                        connection_id,
                        &routines_key,
                        routines.len() - visible.len(),
                        if profile.kind == ConnectionKind::Mssql { depth + 2 } else { depth + 1 },
                    );
                }
            }
        }
    }

    fn object_limit(&self, connection_id: u64, key: &str) -> usize {
        self.states
            .get(&connection_id)
            .and_then(|state| state.object_limits.get(key).copied())
            .unwrap_or(200)
    }

    fn render_show_more(
        &mut self,
        ui: &mut egui::Ui,
        connection_id: u64,
        key: &str,
        remaining: usize,
        depth: usize,
    ) {
        let label = format!("显示更多（剩余 {remaining}）");
        let row = tree_row(ui, depth, &label, None, None, None, false, true);
        let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked()
            && let Some(state) = self.states.get_mut(&connection_id)
        {
            let entry = state
                .object_limits
                .entry(key.to_string())
                .or_insert(200);
            *entry = entry.saturating_add(200);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_mssql_schema_row(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        database: &str,
        folder: &str,
        schema: &str,
        count: usize,
        depth: usize,
        schema_count: usize,
    ) -> bool {
        let connection_id = profile.id;
        let default_open = !self.search.is_empty() || schema_count <= 1;
        let key = format!("schema:{folder}:{connection_id}:{database}:{schema}");
        let mut open = collapsing_is_open(self.collapsed_nodes, &key, default_open);
        if !self.search.is_empty() {
            open = true;
        }
        let count_text = count.to_string();
        let selected = self.states.get(&connection_id).is_some_and(|state| {
            state.selected.as_deref() == Some(key.as_str())
        });
        let row = tree_row(
            ui,
            depth,
            schema,
            Some(&count_text),
            Some(open),
            Some(TreeIcon::Folder),
            selected,
            true,
        );
        let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
        self.push_nav(
            key.clone(),
            connection_id,
            Some(TreeAction::ToggleTreeKey {
                key: key.clone(),
                default_open,
            }),
            response.rect,
        );
        if response.clicked() && self.search.is_empty() {
            self.toggle_open(&key, default_open);
            open = !open;
        }
        let profile_owned = profile.clone();
        let database_owned = database.to_string();
        let schema_owned = schema.to_string();
        let mut menu_action: Option<TreeAction> = None;
        response.clone().context_menu(|ui| {
            if ui.button("新建表…").clicked() {
                menu_action = Some(TreeAction::NewTableIn {
                    connection_id: profile_owned.id,
                    database: Some(database_owned.clone()),
                    schema: Some(schema_owned.clone()),
                });
                ui.close();
            }
            if ui.button("新建查询").clicked() {
                menu_action = Some(TreeAction::NewQueryInDatabase {
                    connection_id: profile_owned.id,
                    database: Some(database_owned.clone()),
                });
                ui.close();
            }
            if ui.button("刷新此库对象").clicked() {
                menu_action = Some(TreeAction::RefreshDatabase(
                    profile_owned.id,
                    database_owned.clone(),
                ));
                ui.close();
            }
            if ui.button("复制 schema 名").clicked() {
                ui.ctx().copy_text(schema_owned.clone());
                ui.close();
            }
        });
        if let Some(action) = menu_action {
            *self.action = Some(action);
        }
        open
    }

    #[allow(clippy::too_many_arguments)]
    fn render_object_folder_header(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        database: Option<&str>,
        schema: Option<&str>,
        depth: usize,
        kind: ObjectFolderKind,
        label: &str,
        count: usize,
    ) -> bool {
        let connection_id = profile.id;
        let prefix = match kind {
            ObjectFolderKind::Tables => "tables",
            ObjectFolderKind::Views => "views",
            ObjectFolderKind::Procedures => "procedures",
        };
        let key = format!(
            "{prefix}:{connection_id}:{}:{}",
            database.unwrap_or(""),
            schema.unwrap_or("")
        );
        let default_open = true;
        let mut open = collapsing_is_open(self.collapsed_nodes, &key, default_open);
        let count_text = count.to_string();
        let selected = self.states.get(&connection_id).is_some_and(|state| {
            state.selected.as_deref() == Some(key.as_str())
        });
        let row = tree_row(
            ui,
            depth,
            label,
            Some(&count_text),
            Some(open),
            Some(TreeIcon::Folder),
            selected,
            true,
        );
        let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
        self.push_nav(
            key.clone(),
            connection_id,
            Some(TreeAction::ToggleTreeKey {
                key: key.clone(),
                default_open,
            }),
            response.rect,
        );
        if response.clicked() {
            self.toggle_open(&key, default_open);
            open = !open;
            if open
                && let Some(database) = database
            {
                *self.action = Some(TreeAction::RefreshDatabase(
                    connection_id,
                    database.to_string(),
                ));
            }
        }
        let profile_owned = profile.clone();
        let database_owned = database.map(str::to_string);
        let schema_owned = schema.map(str::to_string);
        let mut menu_action: Option<TreeAction> = None;
        response.clone().context_menu(|ui| {
            match kind {
                ObjectFolderKind::Tables => {
                    if ui.button("新建表…").clicked() {
                        menu_action = Some(TreeAction::NewTableIn {
                            connection_id: profile_owned.id,
                            database: database_owned.clone(),
                            schema: schema_owned.clone(),
                        });
                        ui.close();
                    }
                }
                ObjectFolderKind::Views => {
                    if ui.button("新建视图…").clicked() {
                        menu_action = Some(TreeAction::NewViewIn {
                            connection_id: profile_owned.id,
                            database: database_owned.clone(),
                        });
                        ui.close();
                    }
                }
                ObjectFolderKind::Procedures => {}
            }
            if ui.button("新建查询").clicked() {
                menu_action = Some(TreeAction::NewQueryInDatabase {
                    connection_id: profile_owned.id,
                    database: database_owned.clone(),
                });
                ui.close();
            }
            if ui.button("在数据库中搜索…").clicked() {
                menu_action = Some(TreeAction::OpenObjectSearchFor {
                    connection_id: profile_owned.id,
                    query: None,
                    database: database_owned.clone(),
                });
                ui.close();
            }
            if ui.button("刷新此库对象").clicked() {
                if let Some(database) = &database_owned {
                    menu_action = Some(TreeAction::RefreshDatabase(
                        profile_owned.id,
                        database.clone(),
                    ));
                } else {
                    menu_action = Some(TreeAction::OpenTree(profile_owned.id));
                }
                ui.close();
            }
            if ui.button("复制数据库名").clicked() {
                ui.ctx()
                    .copy_text(database_owned.clone().unwrap_or_else(|| "main".into()));
                ui.close();
            }
        });
        if let Some(action) = menu_action {
            *self.action = Some(action);
        }
        open
    }

    fn render_table_row(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        metadata: &Metadata,
        table: &TableMeta,
        depth: usize,
    ) {
        let connection_id = profile.id;
        let base = format!(
            "{connection_id}:{}:{}:{}",
            table.database.as_deref().unwrap_or(""),
            table.schema.as_deref().unwrap_or(""),
            table.name
        );
        let row_key = format!("table:{base}");
        let table_ref = TableRef {
            database: table.database.clone(),
            schema: table.schema.clone(),
            name: table.name.clone(),
        };
        let (expanded, selected) = self
            .states
            .get(&connection_id)
            .map(|state| {
                (
                    state.expanded_tables.contains(&base),
                    state.selected.as_deref() == Some(row_key.as_str()),
                )
            })
            .unwrap_or((false, false));
        let row = tree_row(
            ui,
            depth,
            &table.name,
            None,
            Some(expanded),
            Some(TreeIcon::Table),
            selected,
            false,
        );
        let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
        self.push_nav(
            row_key.clone(),
            connection_id,
            Some(TreeAction::QueryTable(connection_id, table_ref.clone())),
            response.rect,
        );
        let double = response.double_clicked();
        let clicked = response.clicked();
        let _ = response
            .clone()
            .on_hover_text("单击展开 / 收起，双击打开表数据，右键查看更多操作");
        if double {
            if let Some(state) = self.states.get_mut(&connection_id) {
                state.selected = Some(row_key.clone());
            }
            *self.action = Some(TreeAction::TableData(connection_id, table_ref.clone()));
        } else if clicked {
            let mut opened = false;
            if let Some(state) = self.states.get_mut(&connection_id) {
                state.selected = Some(row_key.clone());
                if !state.expanded_tables.remove(&base) {
                    state.expanded_tables.insert(base.clone());
                    opened = true;
                }
            }
            if opened {
                *self.action = Some(TreeAction::RefreshTableExtras(
                    connection_id,
                    table_ref.clone(),
                ));
            }
        }

        let profile_owned = profile.clone();
        let table_ref_menu = table_ref.clone();
        let Some(table_meta) = metadata.find_table(
            table.database.as_deref(),
            table.schema.as_deref(),
            &table.name,
        ) else {
            return;
        };
        let table_meta = table_meta.clone();
        let kind = profile.kind;
        let is_view = metadata
            .views
            .iter()
            .any(|view| view.name == table.name && view.database == table.database && view.schema == table.schema);
        let can_edit = connection_can_edit_table(profile, metadata, table);
        let table_for_menu = table.clone();
        let mut menu_action: Option<TreeAction> = None;
        response.clone().context_menu(|ui| {
            let tokens = Tokens::of(ui.ctx());
            let open_data_label = if is_view { "打开视图数据" } else { "打开表数据" };
            if ui.button(open_data_label).clicked() {
                menu_action = Some(TreeAction::TableData(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if !is_view && ui.button("查询前 100 行").clicked() {
                menu_action = Some(TreeAction::QueryTable(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if !is_view && ui.button("编辑表结构（设计页签）…").clicked() {
                menu_action = Some(TreeAction::ShowTableStructure(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            } else if is_view && ui.button("设计 / 结构总览…").clicked() {
                menu_action = Some(TreeAction::ShowTableStructure(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("查看 SQL").clicked() {
                menu_action = Some(TreeAction::ShowDdl(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if is_view && ui.button("编辑视图定义…").clicked() {
                menu_action = Some(TreeAction::EditView(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("刷新对象").clicked() {
                if let Some(database) = table_for_menu.database.clone() {
                    menu_action = Some(TreeAction::RefreshDatabase(profile_owned.id, database));
                } else {
                    menu_action = Some(TreeAction::OpenTree(profile_owned.id));
                }
                ui.close();
            }
            if ui.button("复制 DDL").clicked() {
                menu_action = Some(TreeAction::CopyTableDdl(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if !is_view && ui.button("新建索引…").clicked() {
                menu_action = Some(TreeAction::CreateIndex(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("复制名称").clicked() {
                ui.ctx().copy_text(table_for_menu.name.clone());
                ui.close();
            }
            if ui.button("复制限定名").clicked() {
                ui.ctx().copy_text(quote_qualified_table(
                    kind,
                    table_for_menu.database.as_deref(),
                    table_for_menu.schema.as_deref(),
                    &table_for_menu.name,
                ));
                ui.close();
            }
            if can_edit && !is_view {
                ui.separator();
                if ui.button("添加列…").clicked() {
                    menu_action = Some(TreeAction::AddColumn(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if ui.button("删除列…").clicked() {
                    menu_action = Some(TreeAction::DropColumn(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if ui.button("重命名列…").clicked() {
                    menu_action = Some(TreeAction::RenameColumn(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if ui.button("修改列类型…").clicked() {
                    menu_action = Some(TreeAction::ModifyColumn(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if ui.button("新建外键…").clicked() {
                    menu_action = Some(TreeAction::AddForeignKey(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if ui.button("新建 CHECK 约束…").clicked() {
                    menu_action = Some(TreeAction::AddCheck(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if ui.button("新建触发器…").clicked() {
                    menu_action = Some(TreeAction::CreateTrigger(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if kind != ConnectionKind::Sqlite && ui.button("编辑表注释…").clicked() {
                    menu_action = Some(TreeAction::EditTableComment(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if ui.button("重命名表…").clicked() {
                    menu_action = Some(TreeAction::RenameTable(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if kind == ConnectionKind::Sqlite && ui.button("重建表…").clicked() {
                    menu_action = Some(TreeAction::RebuildTable(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
                if ui.button("清空表…").clicked() {
                    menu_action = Some(TreeAction::TruncateTable(
                        profile_owned.id,
                        table_ref_menu.clone(),
                    ));
                    ui.close();
                }
            }
            ui.separator();
            if ui
                .button(
                    egui::RichText::new(if is_view { "删除视图…" } else { "删除表…" })
                        .color(tokens.status.danger),
                )
                .clicked()
            {
                menu_action = Some(TreeAction::DropObject(
                    profile_owned.id,
                    table_ref_menu.clone(),
                    is_view,
                ));
                ui.close();
            }
        });
        if let Some(action) = menu_action {
            *self.action = Some(action);
        }

        if expanded {
            self.render_table_children(
                ui,
                profile,
                &table_ref,
                &table_meta,
                can_edit,
                depth + 1,
            );
        }
    }

    fn render_view_row(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        view: &TableMeta,
        depth: usize,
    ) {
        let connection_id = profile.id;
        let row_key = format!(
            "view:{connection_id}:{}:{}:{}",
            view.database.as_deref().unwrap_or(""),
            view.schema.as_deref().unwrap_or(""),
            view.name
        );
        let selected = self
            .states
            .get(&connection_id)
            .is_some_and(|state| state.selected.as_deref() == Some(row_key.as_str()));
        let table_ref = TableRef {
            database: view.database.clone(),
            schema: view.schema.clone(),
            name: view.name.clone(),
        };
        let row = tree_row(
            ui,
            depth,
            &view.name,
            None,
            None,
            Some(TreeIcon::View),
            selected,
            false,
        );
        let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
        let _ = response.clone().on_hover_text(format!("打开视图 {} 的定义", view.name));
        self.push_nav(
            row_key.clone(),
            connection_id,
            Some(TreeAction::ShowDdl(connection_id, table_ref.clone())),
            response.rect,
        );
        if response.double_clicked() || response.clicked() {
            if let Some(state) = self.states.get_mut(&connection_id) {
                state.selected = Some(row_key);
            }
            let key = format!("ddl:{connection_id}:{}", table_ref.label());
            if self
                .states
                .get(&connection_id)
                .is_some_and(|_| true)
            {
                *self.action = Some(TreeAction::ShowDdl(connection_id, table_ref.clone()));
                let _ = key;
            }
        }
        let profile_owned = profile.clone();
        let table_ref_menu = table_ref.clone();
        let view_name = view.name.clone();
        let mut menu_action: Option<TreeAction> = None;
        response.clone().context_menu(|ui| {
            let tokens = Tokens::of(ui.ctx());
            if ui.button("打开视图数据").clicked() {
                menu_action = Some(TreeAction::TableData(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("编辑视图定义…").clicked() {
                menu_action = Some(TreeAction::EditView(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("刷新对象").clicked() {
                if let Some(database) = table_ref_menu.database.clone() {
                    menu_action = Some(TreeAction::RefreshDatabase(profile_owned.id, database));
                } else {
                    menu_action = Some(TreeAction::OpenTree(profile_owned.id));
                }
                ui.close();
            }
            if ui.button("查看定义").clicked() {
                menu_action = Some(TreeAction::ShowDdl(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("复制 DDL").clicked() {
                menu_action = Some(TreeAction::CopyTableDdl(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("复制名称").clicked() {
                ui.ctx().copy_text(view_name.clone());
                ui.close();
            }
            if ui.button("复制限定名").clicked() {
                ui.ctx().copy_text(quote_qualified_table(
                    profile_owned.kind,
                    table_ref_menu.database.as_deref(),
                    table_ref_menu.schema.as_deref(),
                    &table_ref_menu.name,
                ));
                ui.close();
            }
            ui.separator();
            if ui
                .button(egui::RichText::new("删除视图…").color(tokens.status.danger))
                .clicked()
            {
                menu_action = Some(TreeAction::DropObject(
                    profile_owned.id,
                    table_ref_menu.clone(),
                    true,
                ));
                ui.close();
            }
        });
        if let Some(action) = menu_action {
            *self.action = Some(action);
        }
    }

    fn render_routine_row(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        routine: &RoutineMeta,
        depth: usize,
    ) {
        let connection_id = profile.id;
        let row_key = format!(
            "routine:{connection_id}:{}:{}:{}:{}",
            routine.kind.label(),
            routine.database.as_deref().unwrap_or(""),
            routine.schema.as_deref().unwrap_or(""),
            routine.name
        );
        let selected = self
            .states
            .get(&connection_id)
            .is_some_and(|state| state.selected.as_deref() == Some(row_key.as_str()));
        let routine_ref = RoutineRef {
            database: routine.database.clone(),
            schema: routine.schema.clone(),
            name: routine.name.clone(),
            kind: routine.kind,
        };
        let icon = match routine.kind {
            RoutineKind::Procedure => TreeIcon::Procedure,
            RoutineKind::Function => TreeIcon::Function,
        };
        let row = tree_row(
            ui,
            depth,
            &routine.name,
            None,
            None,
            Some(icon),
            selected,
            false,
        );
        let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
        let _ = response.clone().on_hover_text(format!(
            "打开{} {} 的定义",
            routine.kind.label(),
            routine.name
        ));
        self.push_nav(
            row_key.clone(),
            connection_id,
            Some(TreeAction::ShowRoutine(connection_id, routine_ref.clone())),
            response.rect,
        );
        if response.double_clicked() || response.clicked() {
            if let Some(state) = self.states.get_mut(&connection_id) {
                state.selected = Some(row_key);
            }
            *self.action = Some(TreeAction::ShowRoutine(
                connection_id,
                routine_ref.clone(),
            ));
        }
        let profile_owned = profile.clone();
        let routine_for_menu = routine_ref.clone();
        let routine_name = routine.name.clone();
        let routine_label = routine.kind.label();
        let mut menu_action: Option<TreeAction> = None;
        response.clone().context_menu(|ui| {
            let tokens = Tokens::of(ui.ctx());
            if ui.button("生成调用 SQL").clicked() {
                menu_action = Some(TreeAction::CallRoutine(
                    profile_owned.id,
                    routine_for_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("查看定义").clicked() {
                menu_action = Some(TreeAction::ShowRoutine(
                    profile_owned.id,
                    routine_for_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("编辑定义…").clicked() {
                menu_action = Some(TreeAction::ShowRoutine(
                    profile_owned.id,
                    routine_for_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("刷新对象").clicked() {
                if let Some(database) = routine_for_menu.database.clone() {
                    menu_action = Some(TreeAction::RefreshDatabase(profile_owned.id, database));
                } else {
                    menu_action = Some(TreeAction::OpenTree(profile_owned.id));
                }
                ui.close();
            }
            if ui.button("复制 DDL").clicked() {
                menu_action = Some(TreeAction::CopyRoutineDdl(
                    profile_owned.id,
                    routine_for_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("重命名…").clicked() {
                menu_action = Some(TreeAction::RenameRoutine(
                    profile_owned.id,
                    routine_for_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("复制名称").clicked() {
                ui.ctx().copy_text(routine_name.clone());
                ui.close();
            }
            if ui.button("复制限定名").clicked() {
                ui.ctx().copy_text(quote_qualified_table(
                    profile_owned.kind,
                    routine_for_menu.database.as_deref(),
                    routine_for_menu.schema.as_deref(),
                    &routine_for_menu.name,
                ));
                ui.close();
            }
            ui.separator();
            if ui
                .button(egui::RichText::new(format!("删除{routine_label}…")).color(tokens.status.danger))
                .clicked()
            {
                menu_action = Some(TreeAction::DropRoutine(
                    profile_owned.id,
                    routine_for_menu.clone(),
                ));
                ui.close();
            }
        });
        if let Some(action) = menu_action {
            *self.action = Some(action);
        }
    }
}

fn connection_can_edit_table(
    profile: &ConnectionProfile,
    metadata: &Metadata,
    table: &TableMeta,
) -> bool {
    if profile.read_only {
        return false;
    }
    match profile.kind {
        ConnectionKind::Mssql => {
            metadata.current_database.as_deref() == table.database.as_deref()
        }
        _ => true,
    }
}

impl<'a> TreeUi<'a> {
    #[allow(clippy::too_many_arguments)]
    fn render_extra_folder_header(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        table_ref: &TableRef,
        key: &str,
        label: &str,
        count: usize,
        depth: usize,
        folder: TableExtraFolder,
    ) -> bool {
        let connection_id = profile.id;
        let mut open = !self
            .states
            .get(&connection_id)
            .is_some_and(|state| state.collapsed_subfolders.contains(key));
        let count_text = count.to_string();
        let row = tree_row(
            ui,
            depth,
            label,
            Some(&count_text),
            Some(open),
            Some(TreeIcon::Folder),
            false,
            true,
        );
        let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            if let Some(state) = self.states.get_mut(&connection_id) {
                if !state.collapsed_subfolders.remove(key) {
                    state.collapsed_subfolders.insert(key.to_string());
                }
            }
            open = !open;
        }
        let profile_owned = profile.clone();
        let table_ref_menu = table_ref.clone();
        let label_owned = label.to_string();
        let mut menu_action: Option<TreeAction> = None;
        response.clone().context_menu(|ui| {
            let new_label = match folder {
                TableExtraFolder::Constraints => "新建约束",
                TableExtraFolder::Triggers => "新建触发器",
                TableExtraFolder::Indexes => "新建索引",
            };
            if ui.button(new_label).clicked() {
                menu_action = Some(TreeAction::NewTableExtra(
                    profile_owned.id,
                    table_ref_menu.clone(),
                    folder,
                ));
                ui.close();
            }
            if ui.button("刷新此项").clicked() {
                menu_action = Some(TreeAction::RefreshTableExtras(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("表结构详情…").clicked() {
                menu_action = Some(TreeAction::ShowTableStructure(
                    profile_owned.id,
                    table_ref_menu.clone(),
                ));
                ui.close();
            }
            if ui.button("复制名称").clicked() {
                ui.ctx().copy_text(label_owned.clone());
                ui.close();
            }
        });
        if let Some(action) = menu_action {
            *self.action = Some(action);
        }
        open
    }

    fn render_table_children(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        table_ref: &TableRef,
        table: &TableMeta,
        can_edit: bool,
        depth: usize,
    ) {
        let connection_id = profile.id;
        let base = format!(
            "{connection_id}:{}:{}:{}",
            table_ref.database.as_deref().unwrap_or(""),
            table_ref.schema.as_deref().unwrap_or(""),
            table_ref.name
        );
        let type_label = |kind: TableExtraKind, name: &str| -> String {
            match kind {
                TableExtraKind::ForeignKey => "FOREIGN KEY".into(),
                TableExtraKind::Check => "CHECK".into(),
                TableExtraKind::Trigger => "TRIGGER".into(),
                TableExtraKind::Index => name.to_string(),
                TableExtraKind::Constraint => "CONSTRAINT".into(),
            }
        };
        let _ = type_label;
        let (extras_loaded, extras_loading, extras_failed) = self
            .states
            .get(&connection_id)
            .map(|state| {
                (
                    state.loaded_table_extras.contains(&base),
                    state.loading_table_extras.contains(&base),
                    state.failed_table_extras.contains(&base),
                )
            })
            .unwrap_or((false, false, false));
        if !extras_loaded {
            if extras_failed {
                tree_empty(ui, depth, "表子对象加载失败", true);
            } else if extras_loading {
                tree_empty(ui, depth, "正在加载表子对象…", false);
            } else {
                tree_empty(ui, depth, "正在加载表子对象…", false);
                if self.action.is_none() {
                    *self.action = Some(TreeAction::RefreshTableExtras(
                        connection_id,
                        table_ref.clone(),
                    ));
                }
            }
            return;
        }

        // Constraints folder: foreign keys, check constraints, and primary/unique indexes.
        let constraint_indexes: Vec<&crate::metadata::IndexMeta> = table
            .indexes
            .iter()
            .filter(|index| index.primary || index.unique)
            .collect();
        let constraint_count =
            table.foreign_keys.len() + table.check_constraints.len() + constraint_indexes.len();
        let constraints_key = format!("constraints:{base}");
        if self.render_extra_folder_header(
            ui,
            profile,
            table_ref,
            &constraints_key,
            "约束",
            constraint_count,
            depth,
            TableExtraFolder::Constraints,
        ) {
            for fk in &table.foreign_keys {
                let detail_key = format!("detail:fk:{base}:{}", fk.name);
                let selected = self
                    .states
                    .get(&connection_id)
                    .is_some_and(|state| state.selected.as_deref() == Some(detail_key.as_str()));
                let row = tree_row(
                    ui,
                    depth + 1,
                    &fk.name,
                    Some("FOREIGN KEY"),
                    None,
                    None,
                    selected,
                    false,
                );
                let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
                self.push_nav(
                    detail_key.clone(),
                    connection_id,
                    Some(TreeAction::ShowDetailSql(
                        connection_id,
                        table_ref.clone(),
                        TableExtraKind::ForeignKey,
                        fk.name.clone(),
                    )),
                    response.rect,
                );
                if response.clicked() || response.double_clicked() {
                    if let Some(state) = self.states.get_mut(&connection_id) {
                        state.selected = Some(detail_key);
                    }
                    *self.action = Some(TreeAction::ShowDetailSql(
                        connection_id,
                        table_ref.clone(),
                        TableExtraKind::ForeignKey,
                        fk.name.clone(),
                    ));
                }
                let profile_owned = profile.clone();
                let table_ref_menu = table_ref.clone();
                let fk_menu = fk.clone();
                let mut menu_action: Option<TreeAction> = None;
                response.clone().context_menu(|ui| {
                    let tokens = Tokens::of(ui.ctx());
                    if ui.button("查看 SQL").clicked() {
                        menu_action = Some(TreeAction::ShowDetailSql(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            TableExtraKind::ForeignKey,
                            fk_menu.name.clone(),
                        ));
                        ui.close();
                    }
                    if ui.button("编辑外键…").clicked() {
                        menu_action = Some(TreeAction::EditForeignKey(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            fk_menu.clone(),
                        ));
                        ui.close();
                    }
                    if ui.button("删除外键…").clicked() {
                        menu_action = Some(TreeAction::DropForeignKey(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            fk_menu.name.clone(),
                        ));
                        ui.close();
                    }
                    if ui.button("复制名称").clicked() {
                        ui.ctx().copy_text(fk_menu.name.clone());
                        ui.close();
                    }
                    let _ = tokens;
                });
                if let Some(action) = menu_action {
                    *self.action = Some(action);
                }
            }
            for check in &table.check_constraints {
                let detail_key = format!("detail:check:{base}:{}", check.name);
                let selected = self
                    .states
                    .get(&connection_id)
                    .is_some_and(|state| state.selected.as_deref() == Some(detail_key.as_str()));
                let row = tree_row(
                    ui,
                    depth + 1,
                    &check.name,
                    Some("CHECK"),
                    None,
                    None,
                    selected,
                    false,
                );
                let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
                self.push_nav(
                    detail_key.clone(),
                    connection_id,
                    Some(TreeAction::ShowDetailSql(
                        connection_id,
                        table_ref.clone(),
                        TableExtraKind::Check,
                        check.name.clone(),
                    )),
                    response.rect,
                );
                if response.clicked() || response.double_clicked() {
                    if let Some(state) = self.states.get_mut(&connection_id) {
                        state.selected = Some(detail_key);
                    }
                    *self.action = Some(TreeAction::ShowDetailSql(
                        connection_id,
                        table_ref.clone(),
                        TableExtraKind::Check,
                        check.name.clone(),
                    ));
                }
                let profile_owned = profile.clone();
                let table_ref_menu = table_ref.clone();
                let check_name = check.name.clone();
                let mut menu_action: Option<TreeAction> = None;
                response.clone().context_menu(|ui| {
                    let tokens = Tokens::of(ui.ctx());
                    if ui.button("查看 SQL").clicked() {
                        menu_action = Some(TreeAction::ShowDetailSql(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            TableExtraKind::Check,
                            check_name.clone(),
                        ));
                        ui.close();
                    }
                    if can_edit
                        && profile_owned.kind != ConnectionKind::Sqlite
                        && ui.button("删除 CHECK 约束…").clicked()
                    {
                        menu_action = Some(TreeAction::DropCheck(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            check_name.clone(),
                        ));
                        ui.close();
                    }
                    if ui.button("复制名称").clicked() {
                        ui.ctx().copy_text(check_name.clone());
                        ui.close();
                    }
                    let _ = tokens;
                });
                if let Some(action) = menu_action {
                    *self.action = Some(action);
                }
            }
            for index in constraint_indexes {
                let detail_key = format!("detail:constraint:{base}:{}", index.name);
                let selected = self
                    .states
                    .get(&connection_id)
                    .is_some_and(|state| state.selected.as_deref() == Some(detail_key.as_str()));
                let tag = if index.primary { "PRIMARY KEY" } else { "UNIQUE" };
                let row = tree_row(
                    ui,
                    depth + 1,
                    &index.name,
                    Some(tag),
                    None,
                    None,
                    selected,
                    false,
                );
                let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() || response.double_clicked() {
                    if let Some(state) = self.states.get_mut(&connection_id) {
                        state.selected = Some(detail_key);
                    }
                    *self.action = Some(TreeAction::ShowDetailSql(
                        connection_id,
                        table_ref.clone(),
                        TableExtraKind::Constraint,
                        index.name.clone(),
                    ));
                }
                let index_name = index.name.clone();
                response.clone().context_menu(|ui| {
                    if ui.button("复制名称").clicked() {
                        ui.ctx().copy_text(index_name.clone());
                        ui.close();
                    }
                });
            }
        }

        // Triggers folder.
        let triggers_key = format!("triggers:{base}");
        if self.render_extra_folder_header(
            ui,
            profile,
            table_ref,
            &triggers_key,
            "触发器",
            table.triggers.len(),
            depth,
            TableExtraFolder::Triggers,
        ) {
            for trigger in &table.triggers {
                let detail_key = format!("detail:trigger:{base}:{}", trigger.name);
                let selected = self
                    .states
                    .get(&connection_id)
                    .is_some_and(|state| state.selected.as_deref() == Some(detail_key.as_str()));
                let right = if trigger.disabled { Some("禁用") } else { None };
                let row = tree_row(
                    ui,
                    depth + 1,
                    &trigger.name,
                    right,
                    None,
                    None,
                    selected,
                    false,
                );
                let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
                self.push_nav(
                    detail_key.clone(),
                    connection_id,
                    Some(TreeAction::ShowDetailSql(
                        connection_id,
                        table_ref.clone(),
                        TableExtraKind::Trigger,
                        trigger.name.clone(),
                    )),
                    response.rect,
                );
                if response.clicked() || response.double_clicked() {
                    if let Some(state) = self.states.get_mut(&connection_id) {
                        state.selected = Some(detail_key);
                    }
                    *self.action = Some(TreeAction::ShowDetailSql(
                        connection_id,
                        table_ref.clone(),
                        TableExtraKind::Trigger,
                        trigger.name.clone(),
                    ));
                }
                let profile_owned = profile.clone();
                let table_ref_menu = table_ref.clone();
                let trigger_menu = trigger.clone();
                let mut menu_action: Option<TreeAction> = None;
                response.clone().context_menu(|ui| {
                    let tokens = Tokens::of(ui.ctx());
                    if ui.button("查看 SQL").clicked() {
                        menu_action = Some(TreeAction::ShowDetailSql(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            TableExtraKind::Trigger,
                            trigger_menu.name.clone(),
                        ));
                        ui.close();
                    }
                    if can_edit && ui.button("删除触发器…").clicked() {
                        menu_action = Some(TreeAction::DropTrigger(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            trigger_menu.name.clone(),
                        ));
                        ui.close();
                    }
                    if profile_owned.kind == ConnectionKind::Mssql {
                        let label = if trigger_menu.disabled {
                            "启用触发器"
                        } else {
                            "禁用触发器"
                        };
                        if ui.button(label).clicked() {
                            menu_action = Some(TreeAction::ToggleTrigger(
                                profile_owned.id,
                                table_ref_menu.clone(),
                                trigger_menu.name.clone(),
                                trigger_menu.disabled,
                            ));
                            ui.close();
                        }
                    }
                    if ui.button("复制名称").clicked() {
                        ui.ctx().copy_text(trigger_menu.name.clone());
                        ui.close();
                    }
                    let _ = tokens;
                });
                if let Some(action) = menu_action {
                    *self.action = Some(action);
                }
            }
        }

        // Indexes folder.
        let indexes_key = format!("indexes:{base}");
        if self.render_extra_folder_header(
            ui,
            profile,
            table_ref,
            &indexes_key,
            "索引",
            table.indexes.len(),
            depth,
            TableExtraFolder::Indexes,
        ) {
            for index in &table.indexes {
                let detail_key = format!("detail:index:{base}:{}", index.name);
                let selected = self
                    .states
                    .get(&connection_id)
                    .is_some_and(|state| state.selected.as_deref() == Some(detail_key.as_str()));
                let tag = if index.primary {
                    "PK"
                } else if index.unique {
                    "UNIQUE"
                } else {
                    "INDEX"
                };
                let row = tree_row(
                    ui,
                    depth + 1,
                    &index.name,
                    Some(tag),
                    None,
                    None,
                    selected,
                    false,
                );
                let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
                let _ = response.clone().on_hover_text(format!(
                    "{}（点击查看索引 SQL）",
                    index.columns.join(", ")
                ));
                self.push_nav(
                    detail_key.clone(),
                    connection_id,
                    Some(TreeAction::ShowDetailSql(
                        connection_id,
                        table_ref.clone(),
                        TableExtraKind::Index,
                        index.name.clone(),
                    )),
                    response.rect,
                );
                if response.clicked() || response.double_clicked() {
                    if let Some(state) = self.states.get_mut(&connection_id) {
                        state.selected = Some(detail_key);
                    }
                    *self.action = Some(TreeAction::ShowDetailSql(
                        connection_id,
                        table_ref.clone(),
                        TableExtraKind::Index,
                        index.name.clone(),
                    ));
                }
                let profile_owned = profile.clone();
                let table_ref_menu = table_ref.clone();
                let index_menu = index.clone();
                let mut menu_action: Option<TreeAction> = None;
                response.clone().context_menu(|ui| {
                    let tokens = Tokens::of(ui.ctx());
                    if ui.button("查看 SQL").clicked() {
                        menu_action = Some(TreeAction::ShowDetailSql(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            TableExtraKind::Index,
                            index_menu.name.clone(),
                        ));
                        ui.close();
                    }
                    if can_edit
                        && index_menu.droppable
                        && ui.button("编辑索引…").clicked()
                    {
                        menu_action = Some(TreeAction::EditIndex(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            index_menu.clone(),
                        ));
                        ui.close();
                    }
                    if can_edit
                        && index_menu.droppable
                        && ui.button("删除索引…").clicked()
                    {
                        menu_action = Some(TreeAction::DropIndex(
                            profile_owned.id,
                            table_ref_menu.clone(),
                            index_menu.name.clone(),
                        ));
                        ui.close();
                    }
                    if ui.button("复制名称").clicked() {
                        ui.ctx().copy_text(index_menu.name.clone());
                        ui.close();
                    }
                    let _ = tokens;
                });
                if let Some(action) = menu_action {
                    *self.action = Some(action);
                }
            }
        }

        // Columns folder (DBCraft extra over the reference tree).
        if !table.columns.is_empty() {
            let columns_key = format!("columns:{base}");
            let open_columns = self
                .states
                .get(&connection_id)
                .is_some_and(|state| state.open_columns.contains(&columns_key));
            let count_text = table.columns.len().to_string();
            let row = tree_row(
                ui,
                depth,
                "列",
                Some(&count_text),
                Some(open_columns),
                Some(TreeIcon::Folder),
                false,
                true,
            );
            let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked()
                && let Some(state) = self.states.get_mut(&connection_id)
            {
                if !state.open_columns.remove(&columns_key) {
                    state.open_columns.insert(columns_key.clone());
                }
            }
            if open_columns {
                for column in &table.columns {
                    let mut right = column.data_type.clone();
                    if column.primary_key {
                        right = format!("PK · {right}");
                    }
                    if column.auto_increment {
                        right = format!("{right} · AUTO");
                    }
                    let row = tree_row(
                        ui,
                        depth + 1,
                        &column.name,
                        Some(&right),
                        None,
                        None,
                        false,
                        false,
                    );
                    let response = row.response;
                    if can_edit {
                        let profile_owned = profile.clone();
                        let table_ref_menu = table_ref.clone();
                        let column_menu = column.clone();
                        let mut menu_action: Option<TreeAction> = None;
                        response.clone().context_menu(|ui| {
                            if ui.button("编辑列属性…").clicked() {
                                menu_action = Some(TreeAction::EditColumn(
                                    profile_owned.id,
                                    table_ref_menu.clone(),
                                    column_menu.clone(),
                                ));
                                ui.close();
                            }
                        });
                        if let Some(action) = menu_action {
                            *self.action = Some(action);
                        }
                    }
                }
            }
        }
    }

    fn render_agent_section(
        &mut self,
        ui: &mut egui::Ui,
        profile: &ConnectionProfile,
        depth: usize,
    ) {
        let connection_id = profile.id;
        let Some(state) = self.states.get(&connection_id) else {
            return;
        };
        let expanded = state.agent.expanded;
        let jobs_expanded = state.agent.jobs_expanded;
        let loading = state.agent.loading;
        let selected_job = state.agent.selected_job.clone();
        let jobs = state.agent.jobs.clone();

        let row = tree_row(
            ui,
            depth,
            "SQL Server Agent",
            None,
            Some(expanded),
            Some(TreeIcon::Agent),
            false,
            false,
        );
        let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
        let _ = response
            .clone()
            .on_hover_text("SQL Server Agent 作业（监控 + 启停/启用/禁用）");
        if response.clicked()
            && let Some(state) = self.states.get_mut(&connection_id)
        {
            state.agent.expanded = !state.agent.expanded;
        }
        if !expanded && !response.clicked() {
            return;
        }
        let expanded_now = self
            .states
            .get(&connection_id)
            .is_some_and(|state| state.agent.expanded);
        if !expanded_now {
            return;
        }
        let filtered_jobs: Vec<AgentJob> = match &jobs {
            Some(Ok(jobs)) => jobs
                .iter()
                .filter(|job| self.row_matches(&job.name))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        let jobs_count_text = if loading {
            "…".to_string()
        } else if jobs.is_some() {
            filtered_jobs.len().to_string()
        } else {
            String::new()
        };
        let jobs_row = tree_row(
            ui,
            depth + 1,
            "作业",
            if jobs_count_text.is_empty() {
                None
            } else {
                Some(&jobs_count_text)
            },
            Some(jobs_expanded),
            Some(TreeIcon::Folder),
            false,
            false,
        );
        let jobs_response = jobs_row
            .response
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let _ = jobs_response.clone().on_hover_text("展开/收起作业列表");
        if jobs_response.clicked() {
            let mut open_now = false;
            let mut need_load = false;
            if let Some(state) = self.states.get_mut(&connection_id) {
                state.agent.jobs_expanded = !state.agent.jobs_expanded;
                open_now = state.agent.jobs_expanded;
                need_load = open_now && state.agent.jobs.is_none();
            }
            if open_now {
                let expanded = self
                    .states
                    .get(&connection_id)
                    .is_some_and(|state| state.agent.jobs_expanded);
                if expanded && need_load {
                    *self.action = Some(TreeAction::LoadAgentJobs(connection_id));
                }
            }
        }
        let jobs_open_now = self
            .states
            .get(&connection_id)
            .is_some_and(|state| state.agent.jobs_expanded);
        if !jobs_open_now {
            return;
        }
        if loading {
            tree_empty(ui, depth + 2, "正在加载作业…", false);
            return;
        }
        match jobs {
            None => tree_empty(ui, depth + 2, "展开后加载作业", false),
            Some(Err(error)) => tree_empty(ui, depth + 2, &error, true),
            Some(Ok(_)) => {
                for job in &filtered_jobs {
                    let selected = selected_job.as_deref() == Some(job.name.as_str());
                    let right = if job.running {
                        Some("运行中")
                    } else if !job.enabled {
                        Some("禁用")
                    } else {
                        None
                    };
                    let row = tree_row(
                        ui,
                        depth + 2,
                        &job.name,
                        right,
                        None,
                        Some(TreeIcon::Dot),
                        selected,
                        !job.enabled,
                    );
                    let response = row.response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    let mut tooltip = format!(
                        "{} · {}",
                        if job.enabled { "已启用" } else { "已禁用" },
                        if job.running { "运行中" } else { "空闲" }
                    );
                    if job.multi_server {
                        tooltip.push_str(" · 多服务器（MSX）");
                    }
                    if let Some(last) = &job.last_run_at {
                        tooltip.push_str(&format!("\n上次运行：{last}"));
                    }
                    tooltip.push_str("\n单击选中，双击打开详情");
                    if !job.description.trim().is_empty() {
                        tooltip.push_str(&format!("\n{}", job.description.trim()));
                    }
                    let _ = response.clone().on_hover_text(tooltip);
                    let job_nav_key = format!("agent:{connection_id}:{}", job.name);
                    self.push_nav(
                        job_nav_key,
                        connection_id,
                        Some(TreeAction::OpenAgentJob(connection_id, job.name.clone())),
                        response.rect,
                    );
                    if response.double_clicked() {
                        if let Some(state) = self.states.get_mut(&connection_id) {
                            state.agent.selected_job = Some(job.name.clone());
                        }
                        *self.action =
                            Some(TreeAction::OpenAgentJob(connection_id, job.name.clone()));
                    } else if response.clicked()
                        && let Some(state) = self.states.get_mut(&connection_id)
                    {
                        state.agent.selected_job = Some(job.name.clone());
                    }
                    let profile_owned = profile.clone();
                    let job_menu = job.clone();
                    let mut menu_action: Option<TreeAction> = None;
                    response.clone().context_menu(|ui| {
                        let tokens = Tokens::of(ui.ctx());
                        if ui.button("打开详情").clicked() {
                            menu_action = Some(TreeAction::OpenAgentJob(
                                profile_owned.id,
                                job_menu.name.clone(),
                            ));
                            ui.close();
                        }
                        if ui
                            .add_enabled(job_menu.enabled, egui::Button::new("启动作业"))
                            .clicked()
                        {
                            menu_action = Some(TreeAction::RunAgentAction {
                                connection_id: profile_owned.id,
                                job: job_menu.name.clone(),
                                action: AgentAction::Start,
                            });
                            ui.close();
                        }
                        if ui.button("停止作业").clicked() {
                            menu_action = Some(TreeAction::RunAgentAction {
                                connection_id: profile_owned.id,
                                job: job_menu.name.clone(),
                                action: AgentAction::Stop,
                            });
                            ui.close();
                        }
                        if ui
                            .button(if job_menu.enabled { "禁用" } else { "启用" })
                            .clicked()
                        {
                            menu_action = Some(TreeAction::RunAgentAction {
                                connection_id: profile_owned.id,
                                job: job_menu.name.clone(),
                                action: if job_menu.enabled {
                                    AgentAction::Disable
                                } else {
                                    AgentAction::Enable
                                },
                            });
                            ui.close();
                        }
                        if ui.button("复制名称").clicked() {
                            ui.ctx().copy_text(job_menu.name.clone());
                            ui.close();
                        }
                        let _ = tokens;
                    });
                    if let Some(action) = menu_action {
                        *self.action = Some(action);
                    }
                }
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: u64, name: &str, group: Option<&str>) -> ConnectionProfile {
        ConnectionProfile {
            id,
            name: name.into(),
            kind: ConnectionKind::Sqlite,
            target: format!("{name}.db"),
            instance: None,
            encrypted_password: None,
            production: false,
            environment: None,
            user: None,
            database: None,
            tls: false,
            group: group.map(str::to_string),
            read_only: false,
            server_name: None,
            show_system_objects: None,
            last_used: 0,
        }
    }

    #[test]
    fn builds_nested_group_tree_sorted_by_name() {
        let profiles = vec![
            profile(1, "zeta", None),
            profile(2, "beta", Some("工作/报表")),
            profile(3, "alpha", Some("工作")),
            profile(4, "gamma", Some("本地")),
            profile(5, "delta", Some("工作/报表")),
        ];
        let (groups, ungrouped, has_groups) = build_group_tree(&profiles);
        assert!(has_groups);
        assert_eq!(
            ungrouped.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["zeta"]
        );
        let names: Vec<_> = groups
            .iter()
            .map(|group| (group.name.as_str(), count_group(group)))
            .collect();
        assert_eq!(names, vec![("工作", 3), ("本地", 1)]);
        let work = &groups[0];
        assert_eq!(
            work.connections.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["alpha"]
        );
        assert_eq!(work.children.len(), 1);
        assert_eq!(work.children[0].path, "工作/报表");
        assert_eq!(
            work.children[0]
                .connections
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            vec!["beta", "delta"]
        );
    }

    #[test]
    fn flat_connections_are_sorted_without_ungrouped_header() {
        let profiles = vec![
            profile(2, "Beta", None),
            profile(1, "alpha", None),
        ];
        let (groups, ungrouped, has_groups) = build_group_tree(&profiles);
        assert!(!has_groups);
        assert!(groups.is_empty());
        assert_eq!(
            ungrouped.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["alpha", "Beta"]
        );
    }

    #[test]
    fn search_matches_connection_fields_and_loaded_objects() {
        let mut metadata = Metadata::default();
        metadata.databases.push("sales".into());
        metadata.tables.push(TableMeta {
            database: Some("sales".into()),
            schema: None,
            name: "orders".into(),
            comment: None,
            columns: Vec::new(),
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            check_constraints: Vec::new(),
            triggers: Vec::new(),
            partitions: Vec::new(),
        });
        let mut map = HashMap::new();
        map.insert(1, metadata);
        let profile = profile(1, "Local", Some("工作"));
        let states = HashMap::new();
        assert!(connection_matches_search(&profile, "local", &map, &states));
        assert!(connection_matches_search(&profile, "工作", &map, &states));
        assert!(connection_matches_search(&profile, "sqlite", &map, &states));
        assert!(connection_matches_search(&profile, "sales", &map, &states));
        assert!(connection_matches_search(&profile, "orders", &map, &states));
        assert!(!connection_matches_search(&profile, "missing", &map, &states));
    }

    #[test]
    fn environment_tag_defaults_from_production_flag() {
        let mut p = profile(1, "a", None);
        assert_eq!(environment_tag(&p).1, "dev");
        p.environment = Some("test".into());
        assert_eq!(environment_tag(&p).0, "测试");
        p.environment = Some("prod".into());
        assert_eq!(environment_tag(&p).0, "生产");
        p.environment = None;
        p.production = true;
        assert_eq!(environment_tag(&p).0, "生产");
    }

    #[test]
    fn identifies_system_databases() {
        assert!(is_system_database(ConnectionKind::Mssql, "master"));
        assert!(is_system_database(ConnectionKind::Mysql, "information_schema"));
        assert!(!is_system_database(ConnectionKind::Mssql, "sales"));
        assert!(!is_system_database(ConnectionKind::Sqlite, "main"));
    }

    #[test]
    fn read_only_connection_blocks_table_edits_and_write_actions() {
        let mut p = profile(1, "prod", None);
        p.read_only = true;
        let metadata = Metadata::default();
        let table = TableMeta {
            database: None,
            schema: None,
            name: "users".into(),
            comment: None,
            columns: Vec::new(),
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            check_constraints: Vec::new(),
            triggers: Vec::new(),
            partitions: Vec::new(),
        };
        assert!(!connection_can_edit_table(&p, &metadata, &table));
        p.read_only = false;
        assert!(connection_can_edit_table(&p, &metadata, &table));
        assert_eq!(
            tree_action_write_connection(&TreeAction::TruncateTable(
                1,
                TableRef {
                    database: None,
                    schema: None,
                    name: "users".into(),
                },
            )),
            Some(1)
        );
        assert_eq!(
            tree_action_write_connection(&TreeAction::NewTableIn {
                connection_id: 2,
                database: None,
                schema: None,
            }),
            Some(2)
        );
        assert_eq!(
            tree_action_write_connection(&TreeAction::TableData(
                1,
                TableRef {
                    database: None,
                    schema: None,
                    name: "users".into(),
                },
            )),
            None
        );
    }

    #[test]
    fn classifies_read_only_statements_and_wraps_sessions() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingSession {
            executed: AtomicUsize,
        }
        impl Session for CountingSession {
            fn execute(
                &self,
                _sql: &str,
                _max_rows: usize,
            ) -> Result<dbcraft_core::QueryResult, dbcraft_core::DbError> {
                self.executed.fetch_add(1, Ordering::SeqCst);
                Ok(dbcraft_core::QueryResult::empty())
            }
            fn interrupt(&self) {}
        }
        assert!(is_read_only_statement("  -- note\nSELECT 1"));
        assert!(is_read_only_statement("/* c */ with x as (select 1) select * from x"));
        assert!(is_read_only_statement("EXPLAIN SELECT 1"));
        assert!(!is_read_only_statement("UPDATE users SET name = 'x'"));
        assert!(!is_read_only_statement("delete from users"));
        assert!(!is_read_only_statement("CREATE TABLE t (id int)"));
        assert!(!is_read_only_statement("PRAGMA writable_schema = 1"));

        let inner = Arc::new(CountingSession {
            executed: AtomicUsize::new(0),
        });
        let session = ReadOnlySession::new(inner.clone());
        assert!(session.execute("DELETE FROM users", 10).is_err());
        assert!(session.execute("PRAGMA writable_schema = 1", 10).is_err());
        assert!(session.actual_plan("SELECT 1").is_err());
        assert_eq!(inner.executed.load(Ordering::SeqCst), 0);
        assert!(session.execute("SELECT 1", 10).is_ok());
        assert!(session.execute("USE sales", 1).is_ok());
        assert_eq!(inner.executed.load(Ordering::SeqCst), 2);
        let batch = vec![
            dbcraft_core::ParamStatement::new("SELECT 1", Vec::new()),
            dbcraft_core::ParamStatement::new("DELETE FROM users", Vec::new()),
        ];
        assert!(session.execute_params_batch(&batch).is_err());
        assert_eq!(inner.executed.load(Ordering::SeqCst), 2);
    }
}
