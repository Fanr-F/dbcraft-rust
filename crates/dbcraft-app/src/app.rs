use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dbcraft_core::{
    DbError, DbValue, MssqlConfig, MssqlSession, MysqlConfig, MysqlSession, ParamStatement,
    Session, SqliteSession,
};
use dbcraft_export::{InsertDialect, to_insert_sql_dialect, to_json, to_xlsx};
use dbcraft_sql::highlight::HighlightKind;
use dbcraft_sql::{Catalog, Dialect, check_statement, split_statements};
use dbcraft_storage::{
    AppSettings, ConnectionKind, ConnectionProfile, ConnectionStore, CustomSnippet, DraftStore,
    GridLayoutSettings, HistoryEntry, HistoryFilter, HistoryMeta, HistorySort, HistoryStore,
    ParsedSnippetFile, QueryDraft, SnippetDialect, SqlKeywordCase, ThemeMode, default_snippets,
    merge_snippets, normalize_shortcut, normalize_snippets, overwrite_with_imported,
    parse_snippet_file, serialize_snippets, snippet_scopes_conflict,
};
use eframe::egui;
use egui_pop_core::icon::Icon;
use egui_pop_core::theme::Tokens;
use egui_pop_editors::buffer::Pos;
use egui_pop_editors::history::EditKind;
use egui_pop_editors::selection::Selection;
use egui_pop_editors::tokens::EditorTokens;
use egui_pop_editors::{CodeEditor, EditorState};

use crate::features::agent_job::*;
use crate::features::db_export::ExportMode;
use crate::platform::fonts;
use dbcraft_schema::{
    ColumnMeta, Metadata, RoutineKind, RoutineMeta, TableMeta, mssql_create_table_ddl,
    quote_identifier,
};
use crate::platform::paths;
use crate::platform::update;
use crate::features::plan_view::{
    MissingIndex, PlanMode, PlanNodeDetail, PlanSnapshot, PlanView, format_row_count,
};
use crate::features::query::{QueryEvent, QueryJob};
use crate::features::result_grid::{ResultGrid, SortSpec};
use crate::features::sql_assist::{CompletionRuntime, SharedCatalog, SqlAssist};
use crate::features::sql_highlight::{
    SqlHighlighter, dialect_for_connection_kind, dialect_for_history_label, egui_kind,
};

mod agent_job_ui;
mod agent_log_ui;
mod import;
mod sidebar;
mod sql_builders;
mod ui;

use sql_builders::*;
use ui::*;
mod history;
use history::*;
mod settings;
use settings::*;
mod dialogs;
mod object_search;
pub(crate) use object_search::sql_preview_job;
use object_search::*;
mod table_ops;
mod connections;
use connections::*;
mod editor;
mod query;
mod workspace;
mod export_ops;
mod maintenance;
mod schema_ui;
mod definition;
use definition::*;
mod planning;
use planning::*;
mod lifecycle;
mod runtime;
mod helpers;
use helpers::*;
mod shortcuts;
use shortcuts::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct DbCraftApp {
    ctx: egui::Context,
    data_dir: PathBuf,
    settings: AppSettings,
    completion_runtime: Arc<CompletionRuntime>,
    history: HistoryStore,
    connections: ConnectionStore,
    server_configs: HashMap<u64, ServerConfig>,
    metadata: HashMap<u64, Metadata>,
    tree_states: HashMap<u64, sidebar::ConnectionTreeState>,
    tree_jobs: Vec<sidebar::TreeJob>,
    next_tree_job_id: u64,
    pending_connection_collapse: Option<(u64, Instant)>,
    group_rename: Option<sidebar::GroupRenameState>,
    pending_connection_remove: Option<u64>,
    pending_group_delete: Option<String>,
    pending_agent_confirm: Option<(u64, String, AgentAction)>,
    agent_job_dialog: Option<AgentJobDialogState>,
    agent_log_dialog: Option<AgentLogDialogState>,
    table_structure: Option<(u64, TableRef)>,
    export_connection_picker: bool,
    browse_connection_id: Option<u64>,
    object_search_connection_id: Option<u64>,
    tabs: Vec<QueryTab>,
    active_tab: Option<usize>,
    next_tab_id: u64,
    /// Last observed tab / editor versions; a change starts the autosave
    /// debounce timer.
    draft_signature: Vec<(u64, u64, bool, bool, String, Option<PathBuf>)>,
    draft_dirty_since: Option<Instant>,
    sidebar_width_dirty: bool,
    /// Bumped to give the resizable object panel a fresh egui id after a
    /// double-click reset, discarding its stored width.
    sidebar_epoch: u64,
    logo_texture: Option<egui::TextureHandle>,
    show_new_connection_dialog: bool,
    new_connection_draft: Option<ConnectionDraft>,
    show_settings: bool,
    settings_draft: Option<AppSettings>,
    settings_category: SettingsCategory,
    /// Index of the shortcut row currently waiting for a key combination.
    shortcut_capture: Option<usize>,
    settings_notice: String,
    settings_error: String,
    snippet_editor: Option<SnippetEditState>,
    snippet_dialect_filter: Option<SnippetDialect>,
    snippet_group_filter: String,
    snippet_search: String,
    snippet_pending_import: Option<ParsedSnippetFile>,
    snippet_message: String,
    results_pane_height: f32,
    results_pane_current_height: f32,
    show_history: bool,
    history_window_pos: Option<egui::Pos2>,
    confirm_clear_history: bool,
    confirm_clear_history_connection: Option<u64>,
    history_notice: String,
    show_object_search: bool,
    object_search_window_pos: Option<egui::Pos2>,
    object_search: String,
    object_search_selected: usize,
    focus_object_search: bool,
    object_search_kinds: [bool; 5],
    object_search_collapsed: [bool; 5],
    object_search_previews: HashMap<String, Result<String, String>>,
    object_search_preview_target: Option<String>,
    object_search_scope: ObjectSearchScope,
    object_search_database: Option<String>,
    object_search_ignore_case: bool,
    object_search_limit: usize,
    search_definitions: bool,
    object_search_applied: Option<ObjectSearchApplied>,
    definition_search_job: Option<DefinitionSearchJob>,
    definition_matches: Vec<ObjectMatch>,
    connection_search: String,
    ddl_view: Option<DdlView>,
    /// Debounces definition opens triggered twice by a double-click, matching
    /// the reference app's 400ms guard.
    last_definition_open: Option<(String, Instant)>,
    history_search: String,
    history_status_filter: Option<bool>,
    history_dialect_filter: Option<String>,
    history_source_filter: Option<String>,
    history_connection_filter: Option<u64>,
    history_database_filter: String,
    history_sort: HistorySort,
    history_time_range: HistoryTimeRange,
    history_masked: bool,
    history_selected_id: Option<u64>,
    history_limit: usize,
    history_query_cache: Option<(HistoryQueryCacheKey, Arc<Vec<HistoryEntry>>)>,
    pending_run: Option<PendingRun>,
    pending_commit: Option<PendingCommit>,
    auto_commit_blocked: Option<(u64, usize)>,
    pending_delete: Option<PendingDelete>,
    pending_drop: Option<PendingDrop>,
    insert_dialog: Option<InsertDraft>,
    filter_dialog: Option<FilterDraft>,
    create_table_dialog: Option<CreateTableDraft>,
    index_dialog: Option<IndexDraft>,
    pending_index_drop: Option<PendingIndexDrop>,
    add_column_dialog: Option<AddColumnDraft>,
    drop_column_dialog: Option<DropColumnDraft>,
    rename_column_dialog: Option<RenameColumnDraft>,
    modify_column_dialog: Option<ModifyColumnDraft>,
    column_attr_dialog: Option<ColumnAttrDraft>,
    rename_table_dialog: Option<RenameTableDraft>,
    rebuild_table_dialog: Option<RebuildTableDraft>,
    pending_rebuild: Option<RebuildTableDraft>,
    pending_truncate: Option<PendingTruncate>,
    foreign_key_dialog: Option<ForeignKeyDraft>,
    pending_foreign_key_drop: Option<PendingForeignKeyDrop>,
    check_dialog: Option<CheckDraft>,
    pending_check_drop: Option<PendingCheckDrop>,
    view_dialog: Option<ViewDraft>,
    view_edit_dialog: Option<ViewEditDraft>,
    rename_routine_dialog: Option<RenameRoutineDraft>,
    pending_routine_drop: Option<(u64, RoutineRef)>,
    pending_trigger_drop: Option<PendingTriggerDrop>,
    trigger_dialog: Option<TriggerDraft>,
    tab_rename_dialog: Option<TabRenameDraft>,
    table_comment_dialog: Option<TableCommentDraft>,
    server_dialog: Option<ServerDraft>,
    export_job: Option<ExportJob>,
    export_dialog: Option<ExportDraft>,
    import_job: Option<import::ImportJob>,
    import_dialog: Option<import::ImportDraft>,
    result_export_dialog: Option<ResultExportDraft>,
    cell_viewer: Option<CellViewer>,
    dark: bool,
    status: String,
    frame_count: u64,
    screenshot_path: Option<PathBuf>,
    screenshot_requested: bool,
    smoke: bool,
    auto_run: bool,
    auto_run_done: bool,
    auto_run_current: bool,
    auto_run_current_done: bool,
    auto_filter: bool,
    auto_filter_done: bool,
    auto_create_table: bool,
    auto_create_table_done: bool,
    auto_create_table_run: bool,
    auto_create_table_run_done: bool,
    auto_mssql_dialog: bool,
    auto_mssql_dialog_done: bool,
    auto_mysql_dialog: bool,
    auto_mysql_dialog_done: bool,
    auto_cell: bool,
    auto_cell_done: bool,
    auto_plan: bool,
    auto_plan_done: bool,
    auto_export_sql: Option<PathBuf>,
    auto_export_sql_done: bool,
    pending_actual_plan: Option<usize>,
    cancel_frame: Option<u64>,
    update_job: Option<UpdateJob>,
    show_update: bool,
    update_manifest: Option<update::UpdateManifest>,
    update_manifest_source: String,
    update_manual: bool,
    update_error: Option<String>,
    update_downloaded: Option<PathBuf>,
    auto_update_checked: bool,
}

enum UpdateJob {
    Checking(std::sync::mpsc::Receiver<Result<update::UpdateManifest, String>>),
    Downloading(std::sync::mpsc::Receiver<Result<PathBuf, String>>),
}

/// Wraps a tab's session for connections marked "只读": only query keywords
/// mirroring the reference app's `READ_ONLY_KEYWORDS` are allowed through.
/// Internal `USE` is permitted so switching databases keeps working.
struct ReadOnlySession {
    inner: Arc<dyn Session>,
}

fn first_sql_keyword(sql: &str) -> String {
    let mut text = sql;
    loop {
        let trimmed = text.trim_start();
        if let Some(rest) = trimmed.strip_prefix("--") {
            text = rest.split_once('\n').map_or("", |(_, tail)| tail);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#') {
            text = rest.split_once('\n').map_or("", |(_, tail)| tail);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("/*") {
            text = rest.find("*/").map_or("", |end| &rest[end + 2..]);
            continue;
        }
        text = trimmed;
        break;
    }
    text.split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn is_read_only_statement(sql: &str) -> bool {
    matches!(
        first_sql_keyword(sql).as_str(),
        "select" | "with" | "show" | "describe" | "desc" | "explain" | "values" | "table" | "use"
    )
}

fn read_only_denied() -> DbError {
    DbError::Other(
        "当前为只读连接：只允许 SELECT/SHOW/DESCRIBE/EXPLAIN 等查询语句。".into(),
    )
}

impl ReadOnlySession {
    fn new(inner: Arc<dyn Session>) -> Self {
        Self { inner }
    }

    fn guard(sql: &str) -> Result<(), DbError> {
        if is_read_only_statement(sql) {
            Ok(())
        } else {
            Err(read_only_denied())
        }
    }
}

impl Session for ReadOnlySession {
    fn execute(&self, sql: &str, max_rows: usize) -> Result<dbcraft_core::QueryResult, DbError> {
        Self::guard(sql)?;
        self.inner.execute(sql, max_rows)
    }

    fn execute_result_sets(
        &self,
        sql: &str,
        max_rows: usize,
    ) -> Result<Vec<dbcraft_core::QueryResult>, DbError> {
        Self::guard(sql)?;
        self.inner.execute_result_sets(sql, max_rows)
    }

    fn execute_params(
        &self,
        sql: &str,
        params: &[DbValue],
    ) -> Result<dbcraft_core::QueryResult, DbError> {
        Self::guard(sql)?;
        self.inner.execute_params(sql, params)
    }

    fn query_params(
        &self,
        sql: &str,
        params: &[DbValue],
        max_rows: usize,
    ) -> Result<dbcraft_core::QueryResult, DbError> {
        Self::guard(sql)?;
        self.inner.query_params(sql, params, max_rows)
    }

    fn for_each_row(
        &self,
        sql: &str,
        max_rows: usize,
        visit: &mut dyn FnMut(&[DbValue]) -> Result<(), DbError>,
    ) -> Result<usize, DbError> {
        Self::guard(sql)?;
        self.inner.for_each_row(sql, max_rows, visit)
    }

    fn actual_plan(&self, _sql: &str) -> Result<String, DbError> {
        Err(DbError::Other(
            "当前为只读连接，不支持实际执行计划。".into(),
        ))
    }

    fn estimated_plans(&self, sql: &str) -> Result<Vec<String>, DbError> {
        Self::guard(sql)?;
        self.inner.estimated_plans(sql)
    }

    fn actual_plans(&self, _sql: &str) -> Result<Vec<String>, DbError> {
        Err(DbError::Other(
            "当前为只读连接，不支持实际执行计划。".into(),
        ))
    }

    fn execute_params_batch(
        &self,
        statements: &[dbcraft_core::ParamStatement],
    ) -> Result<u64, DbError> {
        for statement in statements {
            Self::guard(&statement.sql)?;
        }
        self.inner.execute_params_batch(statements)
    }

    fn interrupt(&self) {
        self.inner.interrupt();
    }
}

fn grid_layout_key(connection_id: u64, table: &TableData) -> String {
    format!(
        "{connection_id}:{}:{}",
        table.database.as_deref().unwrap_or(""),
        table.table
    )
}

/// One execution-plan block shown in the result pane. Successful blocks carry
/// a `PlanView`; failed/unsupported statements keep their error so later
/// statements still render.
struct PlanBlock {
    index: usize,
    sql: String,
    elapsed_ms: f64,
    error: Option<String>,
    plan: Option<PlanView>,
    collapsed: bool,
    notice: Option<String>,
}

impl PlanBlock {
    fn is_ok(&self) -> bool {
        self.error.is_none() && self.plan.is_some()
    }
}

struct PlanBuildOutcome {
    blocks: Vec<PlanBlock>,
    elapsed_ms: f64,
}

struct QueryTab {
    id: u64,
    title: String,
    file_path: Option<PathBuf>,
    connection_id: u64,
    connection_name: String,
    kind: ConnectionKind,
    dialect: Dialect,
    session: Option<Arc<dyn Session>>,
    editor: EditorState,
    job: Option<QueryJob>,
    results: Vec<ResultGrid>,
    selected_result: usize,
    /// Active view tab in the result pane (results / responses / plan), kept
    /// per query tab like the reference `resultViews` map.
    result_pane: ResultPane,
    /// Per-result card heights dragged by the user (keyed by result index).
    result_heights: HashMap<usize, f32>,
    /// Results-pane height before dragging the first multi-result card's top
    /// edge; restored when that edge is double-clicked.
    result_top_baseline: Option<f32>,
    /// Failed statement metadata for rendering script error cards.
    failed_statement: Option<QueryFailure>,
    /// Whether Ctrl+R hid the result pane for this tab.
    results_hidden: bool,
    summary: String,
    error: Option<String>,
    current_sql: String,
    statement_total: usize,
    last_run_ms: f64,
    table: Option<TableData>,
    /// Set for table-design tabs.
    table_design: Option<TableDesignTabState>,
    plan_blocks: Vec<PlanBlock>,
    /// Request-level plan error (empty SQL / unsupported dialect / read-only).
    plan_error: Option<String>,
    plan_actual: bool,
    plan_elapsed_ms: f64,
    plan_view_mode: PlanMode,
    plan_search: String,
    plan_min_cost: f64,
    plan_index_notice: Option<String>,
    /// Snapshots of the last successful plan per plan-block position, for
    /// comparison.
    previous_plans: Vec<Option<PlanSnapshot>>,
    /// True while a manual `BEGIN TRANSACTION` is open on this MSSQL tab.
    in_transaction: bool,
    /// Remaining snippet field/cursor stops from the last expanded snippet,
    /// as absolute character ranges (start..end; empty for a plain cursor).
    snippet_jumps: Vec<(usize, usize)>,
    snippet_text_len: usize,
    /// Database explicitly bound to this tab when it was opened from another
    /// database/table. `None` follows the connection's current database.
    completion_database: Option<String>,
    /// Live catalog shared with the editor's completion provider so metadata
    /// reloads reach open tabs without rebuilding the editor.
    completion_catalog: SharedCatalog,
}

#[derive(Clone, Debug)]
struct QueryFailure {
    sql: String,
    message: String,
    cancelled: bool,
    timed_out: bool,
}

struct PendingRun {
    tab_id: u64,
    sql: String,
    warnings: Vec<String>,
}

struct PendingCommit {
    tab_id: u64,
    edits: usize,
    auto: bool,
}

struct SnippetEditState {
    editing_id: Option<String>,
    draft: CustomSnippet,
    error: String,
}

struct DdlView {
    title: String,
    source: String,
    sql: String,
}

struct PendingDelete {
    tab_id: u64,
    database: Option<String>,
    schema: Option<String>,
    table: String,
    keys: Vec<Vec<(String, DbValue)>>,
}

struct PendingDrop {
    connection_id: u64,
    table: TableRef,
    is_view: bool,
}

struct PendingTruncate {
    connection_id: u64,
    table: TableRef,
}

/// Editable body of a SQLite `CREATE TABLE` used for the rebuild wizard.
#[derive(Clone)]
struct RebuildTableDraft {
    connection_id: u64,
    table: TableRef,
    source_sql: String,
    /// Column and constraint definitions inside the outer parentheses.
    body: String,
    /// Anything after the closing parenthesis, such as `WITHOUT ROWID` or
    /// `STRICT`.
    suffix: String,
    error: Option<String>,
}

struct PendingIndexDrop {
    connection_id: u64,
    table: TableRef,
    index: String,
}

struct IndexDraft {
    connection_id: u64,
    table: TableRef,
    name: String,
    columns: String,
    included: String,
    filter: String,
    unique: bool,
    /// Set when editing an existing index: the old name is dropped first.
    original_name: Option<String>,
    error: Option<String>,
}

struct AddColumnDraft {
    connection_id: u64,
    table: TableRef,
    name: String,
    data_type: String,
    not_null: bool,
    default_value: String,
    error: Option<String>,
}

struct ColumnAttrDraft {
    connection_id: u64,
    table: TableRef,
    column: ColumnMeta,
    default_value: String,
    comment: String,
    /// MySQL column position: empty keeps the current order, `__first__` or
    /// the name of the column to place this column after.
    position: String,
    other_columns: Vec<String>,
    error: Option<String>,
}

#[derive(Clone, Debug)]
struct AgentJob {
    name: String,
    enabled: bool,
    description: String,
    /// Job targets multiple servers (MSX / multiple target servers).
    multi_server: bool,
    /// Last run start time formatted by SQL Server, when known.
    last_run_at: Option<String>,
    /// Whether the latest job activity is currently executing.
    running: bool,
}

#[derive(Clone, Debug)]
struct TableDesignTabState {
    connection_id: u64,
    table: TableRef,
    selected_column: Option<String>,
    message: Option<String>,
}

struct DropColumnDraft {
    connection_id: u64,
    table: TableRef,
    columns: Vec<String>,
    column: Option<String>,
    error: Option<String>,
}

struct RenameColumnDraft {
    connection_id: u64,
    table: TableRef,
    columns: Vec<String>,
    column: Option<String>,
    new_name: String,
    error: Option<String>,
}

struct ModifyColumnDraft {
    connection_id: u64,
    table: TableRef,
    columns: Vec<ColumnMeta>,
    column: Option<String>,
    data_type: String,
    error: Option<String>,
}

struct RenameTableDraft {
    connection_id: u64,
    table: TableRef,
    new_name: String,
    error: Option<String>,
}

struct RenameRoutineDraft {
    connection_id: u64,
    routine: RoutineRef,
    new_name: String,
    /// Original `SHOW CREATE` definition for MySQL rename (drop + recreate).
    definition: Option<String>,
    error: Option<String>,
}

struct ForeignKeyDraft {
    connection_id: u64,
    table: TableRef,
    name: String,
    columns: String,
    referenced_table: String,
    referenced_columns: String,
    on_delete: String,
    on_update: String,
    /// Set when editing an existing foreign key: the old constraint is dropped.
    original_name: Option<String>,
    error: Option<String>,
}

struct PendingForeignKeyDrop {
    connection_id: u64,
    table: TableRef,
    name: String,
}

struct PendingTriggerDrop {
    connection_id: u64,
    table: TableRef,
    name: String,
}

struct CheckDraft {
    connection_id: u64,
    table: TableRef,
    name: String,
    expression: String,
    error: Option<String>,
}

struct ViewDraft {
    connection_id: u64,
    database: Option<String>,
    schema: Option<String>,
    name: String,
    query: String,
    error: Option<String>,
}

struct ViewEditDraft {
    connection_id: u64,
    table: TableRef,
    definition: String,
    error: Option<String>,
}

struct TabRenameDraft {
    tab_id: u64,
    name: String,
}

struct TriggerDraft {
    connection_id: u64,
    table: TableRef,
    name: String,
    timing: String,
    event: String,
    body: String,
    error: Option<String>,
}

struct PendingCheckDrop {
    connection_id: u64,
    table: TableRef,
    name: String,
}

struct TableCommentDraft {
    connection_id: u64,
    table: TableRef,
    comment: String,
    error: Option<String>,
}

struct InsertDraft {
    tab_id: u64,
    database: Option<String>,
    schema: Option<String>,
    table: String,
    fields: Vec<InsertField>,
}

struct InsertField {
    name: String,
    data_type: String,
    not_null: bool,
    value: String,
    default_value: Option<String>,
}

struct CellViewer {
    column: String,
    text: String,
    note: String,
    wrap: bool,
}

#[derive(Clone, Debug)]
struct TableRef {
    database: Option<String>,
    schema: Option<String>,
    name: String,
}

impl TableRef {
    fn label(&self) -> String {
        let mut parts = Vec::new();
        if let Some(database) = &self.database {
            parts.push(database.as_str());
        }
        if let Some(schema) = &self.schema {
            parts.push(schema.as_str());
        }
        parts.push(&self.name);
        parts.join(".")
    }
}

#[derive(Clone, Debug)]
struct RoutineRef {
    /// Database for MySQL, or database for MSSQL.
    database: Option<String>,
    /// MSSQL schema; `None` for MySQL.
    schema: Option<String>,
    name: String,
    kind: RoutineKind,
}

impl RoutineRef {
    fn label(&self) -> String {
        let mut parts = Vec::new();
        if let Some(database) = &self.database {
            parts.push(database.as_str());
        }
        if let Some(schema) = &self.schema {
            parts.push(schema.as_str());
        }
        parts.push(&self.name);
        parts.join(".")
    }
}

enum DefinitionTarget {
    Table(TableRef),
    Routine(RoutineRef),
}

#[derive(Clone)]
enum TreeAction {
    NewTab(u64),
    QueryTable(u64, TableRef),
    TableData(u64, TableRef),
    ShowDdl(u64, TableRef),
    ExportDatabase(u64, Option<String>),
    CreateIndex(u64, TableRef),
    EditIndex(u64, TableRef, dbcraft_schema::IndexMeta),
    DropIndex(u64, TableRef, String),
    AddColumn(u64, TableRef),
    DropColumn(u64, TableRef, Option<String>),
    RenameColumn(u64, TableRef, Option<String>),
    ModifyColumn(u64, TableRef, Option<String>),
    EditColumn(u64, TableRef, ColumnMeta),
    AddForeignKey(u64, TableRef),
    EditForeignKey(u64, TableRef, dbcraft_schema::ForeignKeyMeta),
    DropForeignKey(u64, TableRef, String),
    AddCheck(u64, TableRef),
    DropCheck(u64, TableRef, String),
    EditView(u64, TableRef),
    CallRoutine(u64, RoutineRef),
    RenameRoutine(u64, RoutineRef),
    DropRoutine(u64, RoutineRef),
    MoveToGroup(u64, Option<String>),
    DropTrigger(u64, TableRef, String),
    CreateTrigger(u64, TableRef),
    ShowRoutine(u64, RoutineRef),
    RenameTable(u64, TableRef),
    RebuildTable(u64, TableRef),
    TruncateTable(u64, TableRef),
    EditTableComment(u64, TableRef),
    ExportConnections,
    ImportConnections,
    OpenObjectSearch(String),
    DropObject(u64, TableRef, bool),
    NewConnection,
    OpenExportConnectionPicker,
    OpenTree(u64),
    OpenObjectSearchFor {
        connection_id: u64,
        query: Option<String>,
        database: Option<String>,
    },
    SearchInDatabase(u64, String),
    NewQueryInDatabase {
        connection_id: u64,
        database: Option<String>,
    },
    NewTableIn {
        connection_id: u64,
        database: Option<String>,
        schema: Option<String>,
    },
    ImportDatabase(u64, Option<String>),
    NewViewIn {
        connection_id: u64,
        database: Option<String>,
    },
    ToggleSystemObjectsFor(u64, bool),
    SetCurrentDatabase(u64, String),
    RefreshDatabase(u64, String),
    RefreshTableExtras(u64, TableRef),
    NewTableExtra(u64, TableRef, TableExtraFolder),
    ShowDetailSql(u64, TableRef, TableExtraKind, String),
    ShowTableStructure(u64, TableRef),
    CopyTableDdl(u64, TableRef),
    CopyRoutineDdl(u64, RoutineRef),
    ToggleTrigger(u64, TableRef, String, bool),
    RenameGroup {
        old: String,
        new: String,
    },
    RequestDeleteGroup(String),
    RequestDeleteConnection(u64),
    EditConnection(u64),
    DuplicateConnection(u64),
    DisconnectConnection(u64),
    LoadAgentJobs(u64),
    NewAgentJob(u64),
    EditAgentJob(u64, String),
    AgentJobDemo(u64),
    ViewAgentLogs(u64, Option<String>),
    CreateAgentJobScript(u64, String),
    RunAgentAction {
        connection_id: u64,
        job: String,
        action: AgentAction,
    },
    ToggleTreeKey {
        key: String,
        default_open: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TableExtraFolder {
    Constraints,
    Triggers,
    Indexes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TableExtraKind {
    Constraint,
    ForeignKey,
    Check,
    Trigger,
    Index,
}

#[derive(Clone)]
struct TableData {
    kind: ConnectionKind,
    database: Option<String>,
    schema: Option<String>,
    table: String,
    page: usize,
    page_size: usize,
    filter: String,
    filters: Vec<ColumnFilter>,
    sort: Vec<SortSpec>,
    columns: Vec<ColumnMeta>,
    pk_columns: Vec<String>,
    /// SQLite pseudo-column used as the row key for tables without a primary
    /// key (`rowid`, `_rowid_` or `oid`). It is selected with `*` and hidden in
    /// the grid.
    rowid: Option<String>,
    editing: bool,
    /// Connection was marked read-only; inline editing stays disabled.
    read_only: bool,
    /// Inline filter builder draft shown in the table-data toolbar.
    filter_column: String,
    filter_op: FilterOp,
    filter_value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FilterOp {
    Contains,
    Equals,
    NotEquals,
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
    IsNull,
    IsNotNull,
}

impl FilterOp {
    const ALL: [Self; 9] = [
        Self::Contains,
        Self::Equals,
        Self::NotEquals,
        Self::Greater,
        Self::GreaterEqual,
        Self::Less,
        Self::LessEqual,
        Self::IsNull,
        Self::IsNotNull,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Contains => "包含",
            Self::Equals => "等于",
            Self::NotEquals => "不等于",
            Self::Greater => "大于",
            Self::GreaterEqual => "大于等于",
            Self::Less => "小于",
            Self::LessEqual => "小于等于",
            Self::IsNull => "为 NULL",
            Self::IsNotNull => "不为 NULL",
        }
    }

    fn needs_value(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
    }

    fn sql(self, column: &str) -> String {
        match self {
            Self::Contains => format!("{column} LIKE ? ESCAPE '!'"),
            Self::Equals => format!("{column} = ?"),
            Self::NotEquals => format!("{column} <> ?"),
            Self::Greater => format!("{column} > ?"),
            Self::GreaterEqual => format!("{column} >= ?"),
            Self::Less => format!("{column} < ?"),
            Self::LessEqual => format!("{column} <= ?"),
            Self::IsNull => format!("{column} IS NULL"),
            Self::IsNotNull => format!("{column} IS NOT NULL"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ColumnFilter {
    column: String,
    data_type: String,
    op: FilterOp,
    value: String,
}

struct FilterDraft {
    tab_id: u64,
    filters: Vec<ColumnFilter>,
    columns: Vec<ColumnMeta>,
}

struct CreateTableDraft {
    connection_id: u64,
    kind: ConnectionKind,
    database: Option<String>,
    schema: Option<String>,
    name: String,
    columns: Vec<NewColumn>,
    error: Option<String>,
}

struct ExportDraft {
    connection_id: u64,
    database: Option<String>,
    mode: ExportMode,
    format: ExportFormat,
    tables: Vec<String>,
    views: Vec<String>,
    routines: Vec<String>,
    triggers: Vec<String>,
    selection: crate::features::db_export::ExportSelection,
    filterable: bool,
}

struct ExportJob {
    receiver: std::sync::mpsc::Receiver<Result<(), String>>,
    reporter: std::sync::Arc<crate::features::db_export::ExportReporter>,
    path: PathBuf,
}

#[derive(Clone)]
enum ServerConfig {
    Mysql(MysqlConfig),
    Mssql(MssqlConfig),
}

struct ServerDraft {
    connection_id: Option<u64>,
    kind: ConnectionKind,
    name: String,
    group: String,
    environment: String,
    host: String,
    port: String,
    instance: String,
    user: String,
    password: String,
    database: String,
    tls: bool,
    read_only: bool,
    server_name: String,
    save_password: bool,
    error: Option<String>,
}

/// Unified new-connection modal draft matching the reference ConnectionDialog
/// (SQLite file browser + MySQL / SQL Server server fields).
#[derive(Clone)]
struct ConnectionDraft {
    connection_id: Option<u64>,
    kind: ConnectionKind,
    name: String,
    group: String,
    environment: String,
    file_path: String,
    host: String,
    port: String,
    instance: String,
    user: String,
    password: String,
    database: String,
    tls: bool,
    read_only: bool,
    server_name: String,
    save_password: bool,
    allow_duplicate_target: bool,
    error: Option<String>,
    test_result: Option<(bool, String)>,
}

impl ConnectionDraft {
    fn for_kind(kind: ConnectionKind) -> Self {
        let (port, user, database, name) = match kind {
            ConnectionKind::Sqlite => (String::new(), String::new(), String::new(), String::new()),
            ConnectionKind::Mysql => (
                std::env::var("DBCRAFT_MYSQL_PORT").unwrap_or_else(|_| "3306".into()),
                std::env::var("DBCRAFT_MYSQL_USER").unwrap_or_else(|_| "root".into()),
                std::env::var("DBCRAFT_MYSQL_DATABASE").unwrap_or_default(),
                "MySQL".into(),
            ),
            ConnectionKind::Mssql => (
                std::env::var("DBCRAFT_MSSQL_PORT").unwrap_or_else(|_| "1433".into()),
                std::env::var("DBCRAFT_MSSQL_USER").unwrap_or_else(|_| "sa".into()),
                std::env::var("DBCRAFT_MSSQL_DATABASE").unwrap_or_else(|_| "master".into()),
                "MSSQL".into(),
            ),
        };
        let host = match kind {
            ConnectionKind::Mysql => {
                std::env::var("DBCRAFT_MYSQL_HOST").unwrap_or_else(|_| "127.0.0.1".into())
            }
            ConnectionKind::Mssql => {
                std::env::var("DBCRAFT_MSSQL_HOST").unwrap_or_else(|_| "127.0.0.1".into())
            }
            ConnectionKind::Sqlite => String::new(),
        };
        let password = match kind {
            ConnectionKind::Mysql => {
                std::env::var("DBCRAFT_MYSQL_PASSWORD").unwrap_or_default()
            }
            ConnectionKind::Mssql => {
                std::env::var("DBCRAFT_MSSQL_PASSWORD").unwrap_or_default()
            }
            ConnectionKind::Sqlite => String::new(),
        };
        let instance = match kind {
            ConnectionKind::Mssql => {
                std::env::var("DBCRAFT_MSSQL_INSTANCE").unwrap_or_default()
            }
            _ => String::new(),
        };
        let tls = kind == ConnectionKind::Mysql
            && std::env::var("DBCRAFT_MYSQL_TLS")
                .map(|value| matches!(value.as_str(), "1" | "true" | "yes"))
                .unwrap_or(false);
        let file_path = std::env::var("DBCRAFT_SQLITE_PATH").unwrap_or_default();
        Self {
            connection_id: None,
            kind,
            name,
            group: String::new(),
            environment: "dev".into(),
            file_path,
            host,
            port,
            instance,
            user,
            password,
            database,
            tls,
            read_only: false,
            server_name: String::new(),
            save_password: true,
            allow_duplicate_target: false,
            error: None,
            test_result: None,
        }
    }

    fn from_server(draft: ServerDraft) -> Self {
        Self {
            connection_id: draft.connection_id,
            kind: draft.kind,
            name: draft.name,
            group: draft.group,
            environment: draft.environment,
            file_path: String::new(),
            host: draft.host,
            port: draft.port,
            instance: draft.instance,
            user: draft.user,
            password: draft.password,
            database: draft.database,
            tls: draft.tls,
            read_only: draft.read_only,
            server_name: draft.server_name,
            save_password: draft.save_password,
            allow_duplicate_target: false,
            error: draft.error,
            test_result: None,
        }
    }

    fn to_server(&self) -> ServerDraft {
        ServerDraft {
            connection_id: self.connection_id,
            kind: self.kind,
            name: self.name.clone(),
            group: self.group.clone(),
            environment: self.environment.clone(),
            host: self.host.clone(),
            port: self.port.clone(),
            instance: self.instance.clone(),
            user: self.user.clone(),
            password: self.password.clone(),
            database: self.database.clone(),
            tls: self.tls,
            read_only: self.read_only,
            server_name: self.server_name.clone(),
            save_password: self.save_password,
            error: self.error.clone(),
        }
    }
}

#[derive(Clone)]
struct NewColumn {
    name: String,
    data_type: String,
    primary_key: bool,
    autoincrement: bool,
    not_null: bool,
    default_value: String,
}

#[derive(Clone, Copy)]
enum MssqlTxAction {
    Begin,
    Commit,
    Rollback,
}

impl MssqlTxAction {
    fn label(self) -> &'static str {
        match self {
            Self::Begin => "开始事务",
            Self::Commit => "提交事务",
            Self::Rollback => "回滚事务",
        }
    }
}

fn mssql_tx_sql(action: MssqlTxAction) -> &'static str {
    match action {
        MssqlTxAction::Begin => "BEGIN TRANSACTION",
        MssqlTxAction::Commit => "COMMIT TRANSACTION",
        MssqlTxAction::Rollback => "ROLLBACK TRANSACTION",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportKind {
    Csv,
    Json,
    Sql,
    Xlsx,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportFormat {
    Sql,
    Csv,
    Json,
    Xlsx,
}

/// State of the reference-style result export modal (`ExportDialog`).
#[derive(Clone)]
struct ResultExportDraft {
    connection_id: u64,
    connection_kind: ConnectionKind,
    /// Database bound to the source tab; `None` follows the connection's
    /// current database when opening the generated SQL in a new query tab.
    database: Option<String>,
    columns: Vec<String>,
    rows: Vec<Vec<DbValue>>,
    format: ExportKind,
    delimiter: String,
    header: bool,
    null_marker: String,
    table_name: String,
    error: Option<String>,
}

/// Connection context captured from a result grid's source tab so the
/// export dialog can both save SQL and open it in a query tab bound to the
/// same connection/database.
#[derive(Clone)]
struct ResultExportContext {
    connection_id: u64,
    connection_kind: ConnectionKind,
    database: Option<String>,
}

impl ResultExportContext {
    fn from_tab(tab: &QueryTab) -> Self {
        let table_database = tab
            .table
            .as_ref()
            .and_then(|table| table.database.as_deref());
        Self {
            connection_id: tab.connection_id,
            connection_kind: tab.kind,
            database: result_export_database(table_database, tab.completion_database.as_deref()),
        }
    }
}

fn result_export_database(
    table_database: Option<&str>,
    completion_database: Option<&str>,
) -> Option<String> {
    table_database
        .filter(|database| !database.trim().is_empty())
        .or_else(|| completion_database.filter(|database| !database.trim().is_empty()))
        .map(str::to_string)
}

impl DbCraftApp {

}

#[cfg(test)]
mod tests;
