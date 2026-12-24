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
use dbcraft_sql::{Catalog, Dialect, check_statement, split_statements, statement_at};
use dbcraft_storage::{
    AppSettings, ConnectionKind, ConnectionProfile, ConnectionStore, CustomSnippet, DraftStore,
    GridLayoutSettings, HistoryEntry, HistoryMeta, HistoryStore, ParsedSnippetFile, QueryDraft,
    SnippetDialect, SqlKeywordCase, ThemeMode, default_snippets, merge_snippets, normalize_shortcut,
    normalize_snippets, overwrite_with_imported, parse_snippet_file, serialize_snippets,
    snippet_scopes_conflict,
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

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistorySort {
    TimeDesc,
    TimeAsc,
    DurationDesc,
    DurationAsc,
}

impl HistorySort {
    const ALL: [Self; 4] = [
        Self::TimeDesc,
        Self::TimeAsc,
        Self::DurationDesc,
        Self::DurationAsc,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::TimeDesc => "时间 · 最新",
            Self::TimeAsc => "时间 · 最早",
            Self::DurationDesc => "耗时 · 最长",
            Self::DurationAsc => "耗时 · 最短",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistoryTimeRange {
    All,
    Today,
    Days1,
    Days7,
    Days30,
}

impl HistoryTimeRange {
    const ALL: [Self; 5] = [Self::All, Self::Today, Self::Days1, Self::Days7, Self::Days30];

    fn label(self) -> &'static str {
        match self {
            Self::All => "全部时间",
            Self::Today => "今天",
            Self::Days1 => "最近 1 天",
            Self::Days7 => "最近 7 天",
            Self::Days30 => "最近 30 天",
        }
    }

    fn cutoff_ms(self, now_ms: u64) -> Option<u64> {
        match self {
            Self::All => None,
            Self::Today => Some(now_ms - now_ms % 86_400_000),
            Self::Days1 => Some(now_ms.saturating_sub(86_400_000)),
            Self::Days7 => Some(now_ms.saturating_sub(7 * 86_400_000)),
            Self::Days30 => Some(now_ms.saturating_sub(30 * 86_400_000)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsCategory {
    General,
    Editor,
    Completion,
    Snippets,
    History,
    Execution,
    Table,
    Shortcuts,
    Data,
    ObjectTree,
    Update,
}

impl SettingsCategory {
    const ALL: [Self; 11] = [
        Self::General,
        Self::Editor,
        Self::Completion,
        Self::Snippets,
        Self::History,
        Self::Execution,
        Self::Table,
        Self::Shortcuts,
        Self::Data,
        Self::ObjectTree,
        Self::Update,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "通用",
            Self::Editor => "编辑器",
            Self::Completion => "补全",
            Self::Snippets => "SQL 片段",
            Self::History => "查询历史",
            Self::Execution => "执行与连接",
            Self::Table => "表数据",
            Self::Shortcuts => "快捷键",
            Self::Data => "数据与备份",
            Self::ObjectTree => "对象树",
            Self::Update => "更新",
        }
    }
}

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

#[derive(Clone)]
enum SearchTarget {
    Table(TableRef),
    View(TableRef),
    Routine(RoutineRef),
    Trigger(TableRef, String),
}

#[derive(Clone)]
struct ObjectMatch {
    connection_id: u64,
    connection_kind: ConnectionKind,
    connection_name: String,
    label: String,
    detail: String,
    target: SearchTarget,
    name_matched: bool,
    definition_matched: bool,
}

/// The object kinds the search groups results by, in the reference
/// project's display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObjectSearchKind {
    Procedure,
    Function,
    View,
    Trigger,
    Table,
}

impl ObjectSearchKind {
    const ALL: [Self; 5] = [
        Self::Procedure,
        Self::Function,
        Self::View,
        Self::Trigger,
        Self::Table,
    ];

    fn index(self) -> usize {
        match self {
            Self::Procedure => 0,
            Self::Function => 1,
            Self::View => 2,
            Self::Trigger => 3,
            Self::Table => 4,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Procedure => "存储过程",
            Self::Function => "函数",
            Self::View => "视图",
            Self::Trigger => "触发器",
            Self::Table => "表",
        }
    }

    fn of(item: &ObjectMatch) -> Self {
        match &item.target {
            SearchTarget::Table(_) => Self::Table,
            SearchTarget::View(_) => Self::View,
            SearchTarget::Routine(routine) => match routine.kind {
                RoutineKind::Procedure => Self::Procedure,
                RoutineKind::Function => Self::Function,
            },
            SearchTarget::Trigger(_, _) => Self::Trigger,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObjectSearchScope {
    SingleDatabase,
    AllDatabases,
}

#[derive(Clone, Debug)]
struct ObjectSearchApplied {
    connection_id: u64,
    context_key: String,
    query: String,
    scope: ObjectSearchScope,
    database: Option<String>,
    ignore_case: bool,
    search_definitions: bool,
    limit: usize,
    kinds: [bool; 5],
}

struct DefinitionSearchJob {
    receiver: std::sync::mpsc::Receiver<Vec<ObjectMatch>>,
    context: String,
}

enum SearchAction {
    TableData(u64, TableRef),
    GenerateCall(u64, RoutineRef),
    OpenDefinition(u64, ObjectMatch),
}

impl DbCraftApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::new_in(cc, paths::data_dir())
    }

    fn new_in(cc: &eframe::CreationContext<'_>, data_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&data_dir);

        let mut settings = AppSettings::load_or_default(paths::settings_path(&data_dir));
        settings.normalize();
        if std::env::var_os("DBCRAFT_SHOW_SYSTEM").is_some() {
            settings.show_system_objects = true;
        }
        let history_masked = settings.history_mask;
        dbcraft_core::set_connect_timeout_ms(settings.connect_timeout_ms as u64);
        let completion_runtime = CompletionRuntime::new(
            settings.completion_enabled,
            settings.completion_auto_trigger,
            settings.completion_table_alias,
            settings.completion_delay_ms,
        );
        let _ = settings.save(paths::settings_path(&data_dir));
        let history = HistoryStore::load_or_default(paths::history_path(&data_dir));
        let connections = ConnectionStore::load_or_default(paths::connections_path(&data_dir));

        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            data_dir,
            settings,
            completion_runtime,
            history,
            connections,
            server_configs: HashMap::new(),
            metadata: HashMap::new(),
            tree_states: HashMap::new(),
            tree_jobs: Vec::new(),
            next_tree_job_id: 0,
            pending_connection_collapse: None,
            group_rename: None,
            pending_connection_remove: None,
            pending_group_delete: None,
            pending_agent_confirm: None,
            agent_job_dialog: None,
            agent_log_dialog: None,
            table_structure: None,
            export_connection_picker: false,
            browse_connection_id: None,
            object_search_connection_id: None,
            tabs: Vec::new(),
            active_tab: None,
            next_tab_id: 0,
            draft_signature: Vec::new(),
            draft_dirty_since: None,
            sidebar_width_dirty: false,
            sidebar_epoch: 0,
            show_settings: std::env::var_os("DBCRAFT_SHOW_SETTINGS").is_some(),
            settings_draft: None,
            settings_category: SettingsCategory::General,
            shortcut_capture: None,
            settings_notice: String::new(),
            settings_error: String::new(),
            snippet_editor: None,
            snippet_dialect_filter: None,
            snippet_group_filter: "any".into(),
            snippet_search: String::new(),
            snippet_pending_import: None,
            snippet_message: String::new(),
            results_pane_height: 0.0,
            results_pane_current_height: 0.0,
            show_history: std::env::var_os("DBCRAFT_SHOW_HISTORY").is_some(),
            history_window_pos: None,
            confirm_clear_history: false,
            confirm_clear_history_connection: None,
            history_notice: String::new(),
            show_object_search: std::env::var_os("DBCRAFT_SHOW_SEARCH").is_some(),
            object_search_window_pos: None,
            object_search: std::env::var("DBCRAFT_SEARCH").unwrap_or_default(),
            object_search_selected: 0,
            focus_object_search: false,
            object_search_kinds: [true, true, true, true, false],
            object_search_collapsed: [false; 5],
            object_search_previews: HashMap::new(),
            object_search_preview_target: None,
            object_search_scope: ObjectSearchScope::SingleDatabase,
            object_search_database: None,
            object_search_ignore_case: true,
            object_search_limit: 200,
            search_definitions: true,
            object_search_applied: None,
            definition_search_job: None,
            definition_matches: Vec::new(),
            connection_search: String::new(),
            ddl_view: None,
            last_definition_open: None,
            history_search: String::new(),
            history_status_filter: None,
            history_dialect_filter: None,
            history_source_filter: None,
            history_connection_filter: None,
            history_database_filter: String::new(),
            history_sort: HistorySort::TimeDesc,
            history_time_range: HistoryTimeRange::All,
            history_masked,
            history_selected_id: None,
            history_limit: 200,
            pending_run: None,
            pending_commit: None,
            auto_commit_blocked: None,
            pending_delete: None,
            pending_drop: None,
            pending_truncate: None,
            insert_dialog: None,
            filter_dialog: None,
            create_table_dialog: None,
            index_dialog: None,
            pending_index_drop: None,
            add_column_dialog: None,
            drop_column_dialog: None,
            rename_column_dialog: None,
            modify_column_dialog: None,
            column_attr_dialog: None,
            rename_table_dialog: None,
            rebuild_table_dialog: None,
            pending_rebuild: None,
            foreign_key_dialog: None,
            pending_foreign_key_drop: None,
            check_dialog: None,
            pending_check_drop: None,
            view_dialog: None,
            view_edit_dialog: None,
            rename_routine_dialog: None,
            pending_routine_drop: None,
            pending_trigger_drop: None,
            trigger_dialog: None,
            tab_rename_dialog: None,
            table_comment_dialog: None,
            server_dialog: None,
            export_job: None,
            export_dialog: None,
            import_job: None,
            import_dialog: None,
            result_export_dialog: None,
            cell_viewer: None,
            dark: true,
            status: "就绪".into(),
            frame_count: 0,
            screenshot_path: std::env::var_os("DBCRAFT_SCREENSHOT").map(PathBuf::from),
            logo_texture: None,
            show_new_connection_dialog: false,
            new_connection_draft: None,
            screenshot_requested: false,
            smoke: std::env::var_os("DBCRAFT_SMOKE").is_some(),
            auto_run: std::env::var_os("DBCRAFT_AUTO_RUN").is_some(),
            auto_run_done: false,
            auto_run_current: std::env::var_os("DBCRAFT_AUTO_RUN_CURRENT").is_some(),
            auto_run_current_done: false,
            auto_filter: std::env::var_os("DBCRAFT_SHOW_FILTER").is_some(),
            auto_filter_done: false,
            auto_create_table: std::env::var_os("DBCRAFT_SHOW_CREATE_TABLE").is_some(),
            auto_create_table_done: false,
            auto_create_table_run: std::env::var_os("DBCRAFT_AUTO_CREATE_TABLE").is_some(),
            auto_create_table_run_done: false,
            auto_mssql_dialog: std::env::var_os("DBCRAFT_SHOW_MSSQL_DIALOG").is_some(),
            auto_mssql_dialog_done: false,
            auto_mysql_dialog: std::env::var_os("DBCRAFT_SHOW_MYSQL_DIALOG").is_some(),
            auto_mysql_dialog_done: false,
            auto_cell: std::env::var_os("DBCRAFT_AUTO_CELL").is_some(),
            auto_cell_done: false,
            auto_plan: std::env::var_os("DBCRAFT_AUTO_PLAN").is_some(),
            auto_plan_done: false,
            auto_export_sql: std::env::var_os("DBCRAFT_AUTO_EXPORT_SQL").map(PathBuf::from),
            auto_export_sql_done: false,
            pending_actual_plan: None,
            cancel_frame: std::env::var("DBCRAFT_CANCEL_FRAME")
                .ok()
                .and_then(|value| value.parse().ok()),
            update_job: None,
            show_update: false,
            update_manifest: None,
            update_manifest_source: String::new(),
            update_manual: false,
            update_error: None,
            update_downloaded: None,
            auto_update_checked: false,
        };

        app.apply_theme();
        app.ensure_demo_connection();
        app.load_saved_passwords();
        app.load_all_metadata();

        if let Some(first) = app.connections.list().first().map(|profile| profile.id) {
            app.create_tab(first);
            if let Ok(table) = std::env::var("DBCRAFT_OPEN_TABLE") {
                let table = app.table_ref(first, &table);
                app.open_table(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_DDL") {
                let table = app.table_ref(first, &table);
                app.show_ddl(first, &table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_INDEX") {
                let table = app.table_ref(first, &table);
                app.open_index_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_ADD_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_add_column_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_DROP_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_drop_column_dialog(first, table, None);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_RENAME_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_rename_column_dialog(first, table, None);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_REBUILD") {
                let table = app.table_ref(first, &table);
                app.open_rebuild_table_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MODIFY_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_modify_column_dialog(first, table, None);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_FOREIGN_KEY") {
                let table = app.table_ref(first, &table);
                app.open_foreign_key_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_TABLE_COMMENT") {
                let table = app.table_ref(first, &table);
                app.open_table_comment_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_CHECK") {
                let table = app.table_ref(first, &table);
                app.open_check_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_TRIGGER_DIALOG") {
                let table = app.table_ref(first, &table);
                app.open_trigger_dialog(first, table);
            }
            if std::env::var_os("DBCRAFT_SHOW_EXPORT").is_some() {
                app.open_export_dialog(first, None);
            }
            if std::env::var_os("DBCRAFT_SHOW_CREATE_VIEW").is_some() {
                let database = app
                    .metadata
                    .get(&first)
                    .and_then(|metadata| metadata.current_database.clone());
                app.open_view_dialog(first, database);
            }
        }
        if let Ok(path) = std::env::var("DBCRAFT_OPEN_SQL") {
            app.open_sql_path(PathBuf::from(path));
        }
        if std::env::var_os("DBCRAFT_OPEN_MSSQL").is_some()
            && let (Ok(host), Ok(user), Ok(password)) = (
                std::env::var("DBCRAFT_MSSQL_HOST"),
                std::env::var("DBCRAFT_MSSQL_USER"),
                std::env::var("DBCRAFT_MSSQL_PASSWORD"),
            )
        {
            let port = std::env::var("DBCRAFT_MSSQL_PORT")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(1433);
            let database = std::env::var("DBCRAFT_MSSQL_DATABASE").ok();
            let instance = std::env::var("DBCRAFT_MSSQL_INSTANCE")
                .ok()
                .filter(|value| !value.is_empty());
            let name = unique_connection_name(app.connections.list(), "MSSQL 测试");
            let id = app
                .connections
                .add(name, ConnectionKind::Mssql, format!("{host}:{port}"));
            if let Some(profile) = app.connections.get_mut(id) {
                profile.instance = instance.clone();
            }
            app.server_configs.insert(
                id,
                ServerConfig::Mssql(MssqlConfig {
                    host,
                    port,
                    user,
                    password,
                    database,
                    instance,
                }),
            );
            app.create_tab(id);
            if let Ok(table) = std::env::var("DBCRAFT_OPEN_MSSQL_TABLE") {
                let table = app.table_ref(id, &table);
                app.open_table(id, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_DDL") {
                let table = app.table_ref(id, &table);
                app.show_ddl(id, &table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_INDEX") {
                let table = app.table_ref(id, &table);
                app.open_index_dialog(id, table);
            }
            if let Ok(value) = std::env::var("DBCRAFT_SHOW_MSSQL_TRIGGER")
                && let Some((table, trigger)) = value.split_once('|')
            {
                let table = app.table_ref(id, table);
                app.show_trigger_sql(id, &table, trigger);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_CHECK") {
                let table = app.table_ref(id, &table);
                app.open_check_dialog(id, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_TRIGGER_DIALOG") {
                let table = app.table_ref(id, &table);
                app.open_trigger_dialog(id, table);
            }
            if std::env::var_os("DBCRAFT_SHOW_MSSQL_EXPORT").is_some() {
                app.open_export_dialog(id, None);
            }
            if std::env::var_os("DBCRAFT_SHOW_MSSQL_CREATE_VIEW").is_some() {
                let database = app
                    .metadata
                    .get(&id)
                    .and_then(|metadata| metadata.current_database.clone());
                app.open_view_dialog(id, database);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MSSQL_EDIT_VIEW") {
                let table = app.table_ref(id, &table);
                app.open_view_edit_dialog(id, table);
            }
        }
        if std::env::var_os("DBCRAFT_OPEN_MYSQL").is_some()
            && let (Ok(host), Ok(user), Ok(password)) = (
                std::env::var("DBCRAFT_MYSQL_HOST"),
                std::env::var("DBCRAFT_MYSQL_USER"),
                std::env::var("DBCRAFT_MYSQL_PASSWORD"),
            )
        {
            let port = std::env::var("DBCRAFT_MYSQL_PORT")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(3306);
            let database = std::env::var("DBCRAFT_MYSQL_DATABASE")
                .ok()
                .filter(|value| !value.is_empty());
            let tls = std::env::var("DBCRAFT_MYSQL_TLS")
                .map(|value| matches!(value.as_str(), "1" | "true" | "yes"))
                .unwrap_or(false);
            let name = unique_connection_name(app.connections.list(), "MySQL 测试");
            let id = app
                .connections
                .add(name, ConnectionKind::Mysql, format!("{host}:{port}"));
            if let Some(profile) = app.connections.get_mut(id) {
                profile.user = Some(user.clone());
                profile.database = database.clone();
                profile.tls = tls;
            }
            app.server_configs.insert(
                id,
                ServerConfig::Mysql(MysqlConfig {
                    host,
                    port,
                    user,
                    password,
                    database,
                    tls,
                }),
            );
            app.create_tab(id);
            if let Ok(table) = std::env::var("DBCRAFT_OPEN_MYSQL_TABLE") {
                let table = app.table_ref(id, &table);
                app.open_table(id, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_DDL") {
                let table = app.table_ref(id, &table);
                app.show_ddl(id, &table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_INDEX") {
                let table = app.table_ref(id, &table);
                app.open_index_dialog(id, table);
            }
            if let Ok(value) = std::env::var("DBCRAFT_SHOW_MYSQL_TRIGGER")
                && let Some((table, trigger)) = value.split_once('|')
            {
                let table = app.table_ref(id, table);
                app.show_trigger_sql(id, &table, trigger);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_CHECK") {
                let table = app.table_ref(id, &table);
                app.open_check_dialog(id, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_TRIGGER_DIALOG") {
                let table = app.table_ref(id, &table);
                app.open_trigger_dialog(id, table);
            }
            if std::env::var_os("DBCRAFT_SHOW_MYSQL_EXPORT").is_some() {
                let database = app
                    .metadata
                    .get(&id)
                    .and_then(|metadata| metadata.current_database.clone());
                app.open_export_dialog(id, database);
            }
            if std::env::var_os("DBCRAFT_SHOW_MYSQL_CREATE_VIEW").is_some() {
                let database = app
                    .metadata
                    .get(&id)
                    .and_then(|metadata| metadata.current_database.clone());
                app.open_view_dialog(id, database);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MYSQL_EDIT_VIEW") {
                let table = app.table_ref(id, &table);
                app.open_view_edit_dialog(id, table);
            }
        }
        if let Ok(cursor) = std::env::var("DBCRAFT_CURSOR")
            && let Some((line, col)) = parse_line_col(&cursor)
            && let Some(index) = app.active_tab
            && let Some(tab) = app.tabs.get(index)
        {
            tab.editor
                .set_selection(Selection::caret(Pos::new(line, col)));
        }
        if let Ok(drafts) = DraftStore::load(paths::drafts_path(&app.data_dir)) {
            app.restore_drafts(drafts.drafts);
        }
        app
    }

    /// Restores query tabs from `drafts.json` after a crash or restart.
    fn restore_drafts(&mut self, drafts: Vec<QueryDraft>) {
        let valid: Vec<QueryDraft> = drafts
            .into_iter()
            .filter(|draft| !draft.sql.trim().is_empty())
            .collect();
        if valid.is_empty() {
            return;
        }
        if self.tabs.len() <= 1
            && self.tabs.iter().all(|tab| {
                tab.file_path.is_none()
                    && tab.table.is_none()
                    && tab.results.is_empty()
                    && tab.job.is_none()
            })
        {
            self.tabs.clear();
            self.active_tab = None;
        }
        let fallback = self.connections.list().first().map(|profile| profile.id);
        let mut restored = 0usize;
        for draft in valid {
            let connection_id = if self.connections.get(draft.connection_id).is_some() {
                draft.connection_id
            } else if let Some(fallback) = fallback {
                fallback
            } else {
                continue;
            };
            let Some(index) = self.create_tab(connection_id) else {
                continue;
            };
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.editor.load(&draft.sql);
                if draft.dirty {
                    let _ = tab.editor.set_text(None, &draft.sql, "draft");
                }
                if !draft.title.trim().is_empty() {
                    tab.title = draft.title;
                }
                tab.file_path = draft.file_path.map(PathBuf::from);
                tab.summary = "已恢复草稿".into();
            }
            restored += 1;
        }
        if restored > 0 {
            self.active_tab = Some(self.tabs.len() - 1);
            self.status = format!("已恢复 {} 个草稿标签", restored);
        }
    }

    fn collect_drafts(&self) -> DraftStore {
        DraftStore {
            drafts: self
                .tabs
                .iter()
                .filter_map(|tab| {
                    if tab.table.is_some() {
                        return None;
                    }
                    let sql = tab.editor.text();
                    if sql.trim().is_empty() {
                        return None;
                    }
                    Some(QueryDraft {
                        connection_id: tab.connection_id,
                        title: tab.title.clone(),
                        file_path: tab
                            .file_path
                            .as_ref()
                            .map(|path| path.to_string_lossy().to_string()),
                        sql,
                        dirty: tab.file_path.is_some() && tab.editor.is_dirty(),
                    })
                })
                .collect(),
        }
    }

    fn autosave_drafts(&mut self, ctx: &egui::Context) {
        const DEBOUNCE: Duration = Duration::from_millis(500);
        let signature: Vec<(u64, u64, bool, bool, String, Option<PathBuf>)> = self
            .tabs
            .iter()
            .map(|tab| {
                (
                    tab.id,
                    tab.editor.version(),
                    tab.editor.is_dirty(),
                    tab.table.is_some(),
                    tab.title.clone(),
                    tab.file_path.clone(),
                )
            })
            .collect();
        if signature != self.draft_signature {
            self.draft_signature = signature;
            self.draft_dirty_since = Some(Instant::now());
            ctx.request_repaint_after(DEBOUNCE);
            return;
        }
        let Some(since) = self.draft_dirty_since else {
            return;
        };
        let elapsed = since.elapsed();
        if elapsed < DEBOUNCE {
            ctx.request_repaint_after(DEBOUNCE - elapsed);
            return;
        }
        let store = self.collect_drafts();
        if let Err(error) = store.save(paths::drafts_path(&self.data_dir)) {
            self.status = format!("草稿保存失败：{error}");
        }
        self.draft_dirty_since = None;
    }

    fn ensure_demo_connection(&mut self) {
        if !self.connections.is_empty() {
            return;
        }

        let path = self.data_dir.join("demo.db");
        let missing_or_empty = !path.exists()
            || std::fs::metadata(&path)
                .map(|metadata| metadata.len() == 0)
                .unwrap_or(false);
        if missing_or_empty && let Ok(session) = SqliteSession::open(&path) {
            let _ = session.with_connection(|connection| {
                connection.execute_batch(DEMO_SQL)?;
                Ok(())
            });
        }

        let target = path.to_string_lossy().to_string();
        let id = self
            .connections
            .add("演示数据库", ConnectionKind::Sqlite, &target);
        self.save_connections();
        self.status = format!("已创建演示数据库 {}", path.display());
        let _ = id;
    }

    fn load_all_metadata(&mut self) {
        self.metadata.clear();
        for profile in self.connections.list().to_vec() {
            if matches!(profile.kind, ConnectionKind::Sqlite) {
                self.metadata
                    .insert(profile.id, Metadata::load(&profile.target));
            }
        }
    }

    fn apply_theme(&mut self) {
        let preference = match self.settings.theme {
            ThemeMode::Light => egui::ThemePreference::Light,
            ThemeMode::Dark => egui::ThemePreference::Dark,
            ThemeMode::System => egui::ThemePreference::System,
        };
        self.dark = match self.settings.theme {
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::System => {
                self.ctx.system_theme().unwrap_or(egui::Theme::Dark) == egui::Theme::Dark
            }
        };
        fonts::apply_theme(
            &self.ctx,
            preference,
            self.settings.editor_font_size,
            &self.settings.editor_font_family,
        );
    }

    fn save_settings(&self) {
        let _ = self.settings.save(paths::settings_path(&self.data_dir));
    }

    fn save_history(&self) {
        let _ = self.history.save(paths::history_path(&self.data_dir));
    }

    fn save_connections(&self) {
        let _ = self
            .connections
            .save(paths::connections_path(&self.data_dir));
    }

    fn load_saved_passwords(&mut self) {
        for profile in self.connections.list().to_vec() {
            if profile.kind == ConnectionKind::Sqlite
                || self.server_configs.contains_key(&profile.id)
            {
                continue;
            }
            let Some(token) = profile.encrypted_password.as_deref() else {
                continue;
            };
            let Ok(password) = crate::platform::secrets::unprotect(token) else {
                continue;
            };
            let Some(config) = server_config_from_profile(&profile, password) else {
                continue;
            };
            self.server_configs.insert(profile.id, config);
        }
    }

    fn open_mysql_dialog(&mut self) {
        self.open_server_dialog(ConnectionKind::Mysql);
    }

    fn open_mssql_dialog(&mut self) {
        self.open_server_dialog(ConnectionKind::Mssql);
    }

    fn open_server_dialog(&mut self, kind: ConnectionKind) {
        self.new_connection_draft = Some(ConnectionDraft::for_kind(kind));
        self.show_new_connection_dialog = true;
        self.server_dialog = None;
    }

    fn connect_server_draft(&mut self, mut draft: ServerDraft) {
        let editing = draft.connection_id.is_some();
        let name = draft.name.trim().to_string();
        let host = draft.host.trim().to_string();
        let user = draft.user.trim().to_string();
        let instance = {
            let value = draft.instance.trim();
            if draft.kind == ConnectionKind::Mssql && !value.is_empty() {
                Some(value.to_string())
            } else {
                None
            }
        };
        let port: u16 = match draft.port.trim().parse() {
            Ok(port) if port > 0 => port,
            _ => {
                draft.error = Some("端口必须是 1-65535 的数字".into());
                self.server_dialog = Some(draft);
                return;
            }
        };
        if name.is_empty() || host.is_empty() || user.is_empty() {
            draft.error = Some("名称、主机和用户不能为空".into());
            self.server_dialog = Some(draft);
            return;
        }
        let database = {
            let value = draft.database.trim();
            if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            }
        };
        let server_name = {
            let value = draft.server_name.trim();
            (!value.is_empty()).then(|| value.to_string())
        };
        let group = {
            let value = draft.group.trim();
            if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            }
        };
        let config = match draft.kind {
            ConnectionKind::Mysql => ServerConfig::Mysql(MysqlConfig {
                host: host.clone(),
                port,
                user: user.clone(),
                password: draft.password.clone(),
                database: database.clone(),
                tls: draft.tls,
            }),
            ConnectionKind::Mssql => ServerConfig::Mssql(MssqlConfig {
                host: host.clone(),
                port,
                user: user.clone(),
                password: draft.password.clone(),
                database: database.clone(),
                instance: instance.clone(),
            }),
            ConnectionKind::Sqlite => return,
        };

        let attempted = match &config {
            ServerConfig::Mysql(config) => MysqlSession::connect(config.clone()).map(|_| ()),
            ServerConfig::Mssql(config) => MssqlSession::connect(config.clone()).map(|_| ()),
        };
        match attempted {
            Ok(()) => {
                let mut display_name = name.clone();
                let id = if let Some(id) = draft.connection_id {
                    if let Some(profile) = self.connections.get_mut(id) {
                        profile.name = name.clone();
                        profile.target = format!("{host}:{port}");
                        profile.instance = instance.clone();
                        profile.user = Some(user.clone());
                        profile.database = database.clone();
                        profile.tls = draft.kind == ConnectionKind::Mysql && draft.tls;
                        profile.group = group.clone();
                        profile.environment = Some(draft.environment.clone());
                        profile.production = draft.environment == "prod";
                        profile.read_only = draft.read_only;
                        profile.server_name = server_name.clone();
                    }
                    for tab in &mut self.tabs {
                        if tab.connection_id == id {
                            tab.connection_name = name.clone();
                        }
                    }
                    id
                } else {
                    let name = unique_connection_name(self.connections.list(), &name);
                    display_name = name.clone();
                    let id =
                        self.connections
                            .add(name.clone(), draft.kind, format!("{host}:{port}"));
                    if let Some(profile) = self.connections.get_mut(id) {
                        profile.instance = instance.clone();
                        profile.user = Some(user.clone());
                        profile.database = database.clone();
                        profile.tls = draft.kind == ConnectionKind::Mysql && draft.tls;
                        profile.group = group.clone();
                        profile.environment = Some(draft.environment.clone());
                        profile.production = draft.environment == "prod";
                        profile.read_only = draft.read_only;
                        profile.server_name = server_name.clone();
                    }
                    id
                };
                let encrypted_password = if draft.save_password {
                    crate::platform::secrets::protect(&draft.password).ok()
                } else {
                    None
                };
                if let Some(profile) = self.connections.get_mut(id) {
                    profile.encrypted_password = encrypted_password;
                }
                self.server_configs.insert(id, config);
                self.metadata.remove(&id);
                self.tree_states.remove(&id);
                if self.browse_connection_id == Some(id) {
                    self.browse_connection_id = None;
                }
                self.save_connections();
                self.server_dialog = None;
                if editing {
                    self.status = format!(
                        "连接「{display_name}」已更新；已打开的标签保持原会话，左侧树已关闭。"
                    );
                } else {
                    self.status = format!(
                        "连接「{display_name}」已保存；双击连接打开对象树，右击选择「查询」创建标签。"
                    );
                }
            }
            Err(error) => {
                draft.error = Some(format!("连接失败：{error}"));
                self.server_dialog = Some(draft);
            }
        }
    }

    fn open_sql_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("SQL 文件", &["sql", "txt"])
            .set_title("打开 SQL 文件")
            .pick_file()
        {
            self.open_sql_path(path);
        }
    }

    fn open_dropped_files(&mut self, ctx: &egui::Context) {
        let paths = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect::<Vec<_>>()
        });
        for path in paths {
            if is_sql_path(&path) {
                self.open_sql_path(path);
            }
        }
    }

    fn open_sql_path(&mut self, path: PathBuf) {
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.file_path.as_ref() == Some(&path))
        {
            self.active_tab = Some(index);
            return;
        }

        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                self.status = format!("无法读取 {}：{error}", path.display());
                return;
            }
        };
        let connection_id = self
            .active_tab
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.connection_id)
            .or_else(|| self.connections.list().first().map(|profile| profile.id));
        let Some(connection_id) = connection_id else {
            self.status = "请先打开一个数据库".into();
            return;
        };
        let Some(index) = self.create_tab(connection_id) else {
            return;
        };

        if let Some(tab) = self.tabs.get_mut(index) {
            tab.editor.load(&text);
            tab.file_path = Some(path.clone());
            tab.title = format!("SQL {}", file_label(&path));
            tab.summary = "已打开 SQL 文件".into();
            tab.results.clear();
            tab.error = None;
        }
        self.remember_recent_file(&path);
        self.status = format!("已打开 {}", path.display());
    }

    fn save_sql(&mut self, save_as: bool) {
        let Some(index) = self.active_tab else {
            self.status = "没有打开的查询".into();
            return;
        };
        let existing = if save_as {
            None
        } else {
            self.tabs[index].file_path.clone()
        };
        let path = match existing {
            Some(path) => path,
            None => {
                let default = self.tabs[index]
                    .file_path
                    .as_ref()
                    .map(|path| file_label(path))
                    .unwrap_or_else(|| format!("{}.sql", self.tabs[index].title.replace(' ', "_")));
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("SQL 文件", &["sql"])
                    .set_file_name(default)
                    .set_title("保存 SQL 文件")
                    .save_file()
                else {
                    return;
                };
                path
            }
        };

        let text = self.tabs[index].editor.text();
        match std::fs::write(&path, text) {
            Ok(()) => {
                let tab = &mut self.tabs[index];
                tab.editor.mark_saved();
                tab.file_path = Some(path.clone());
                tab.title = format!("SQL {}", file_label(&path));
                self.remember_recent_file(&path);
                self.status = format!("已保存 {}", path.display());
            }
            Err(error) => {
                self.status = format!("保存失败 {}：{error}", path.display());
            }
        }
    }

    fn remember_recent_file(&mut self, path: &Path) {
        let value = path.to_string_lossy().to_string();
        self.settings.recent_sql_files.retain(|item| item != &value);
        self.settings.recent_sql_files.insert(0, value);
        self.settings.recent_sql_files.truncate(10);
        self.save_settings();
    }

    /// Builds the catalog snapshot used to seed an editor's completion
    /// provider for the given connection and optional explicit database.
    fn completion_catalog_for(
        &self,
        connection_id: u64,
        kind: ConnectionKind,
        database: Option<&str>,
    ) -> Catalog {
        let mut catalog = self
            .metadata
            .get(&connection_id)
            .map(Metadata::catalog)
            .unwrap_or_default();
        if let Some(database) = database.map(str::trim).filter(|value| !value.is_empty()) {
            catalog.active_database = Some(database.to_string());
        }
        if catalog.active_database.is_none() {
            catalog.active_database = self
                .connections
                .get(connection_id)
                .and_then(|profile| profile.database.clone())
                .or_else(|| catalog.databases.first().cloned());
        }
        catalog.snippets = self.completion_snippets_for_kind(kind);
        catalog
    }

    fn completion_snippets_for_kind(&self, kind: ConnectionKind) -> Vec<dbcraft_sql::SnippetInfo> {
        self.settings
            .custom_snippets
            .iter()
            .filter(|snippet| {
                snippet.enabled && snippet_dialect_matches_kind(snippet.dialect, kind)
            })
            .map(|snippet| dbcraft_sql::SnippetInfo {
                prefix: snippet.prefix.clone(),
                name: snippet.name.clone(),
                body: snippet.sql.clone(),
                scope: match snippet.dialect {
                    dbcraft_storage::SnippetDialect::All => dbcraft_sql::SnippetScope::All,
                    dbcraft_storage::SnippetDialect::MsSql => dbcraft_sql::SnippetScope::MsSql,
                    dbcraft_storage::SnippetDialect::MySql => dbcraft_sql::SnippetScope::MySql,
                    dbcraft_storage::SnippetDialect::Sqlite => dbcraft_sql::SnippetScope::Sqlite,
                },
                enabled: snippet.enabled,
                boost: dbcraft_storage::snippet_usage_boost(
                    &self.settings.snippet_usage,
                    &snippet.id,
                    now_millis(),
                ),
                id: Some(snippet.id.clone()),
            })
            .collect()
    }

    /// Pushes fresh metadata into every open editor's live completion catalog.
    fn sync_completion_catalogs(&mut self) {
        let updates: Vec<(usize, Catalog)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                (
                    index,
                    self.completion_catalog_for(
                        tab.connection_id,
                        tab.kind,
                        tab.completion_database.as_deref(),
                    ),
                )
            })
            .collect();
        for (index, catalog) in updates {
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.completion_catalog.replace(catalog);
            }
        }
    }

    fn make_editor(
        &self,
        editor_id: String,
        connection_id: u64,
        kind: ConnectionKind,
        dialect: Dialect,
        sql: &str,
        database: Option<&str>,
    ) -> (EditorState, SharedCatalog) {
        let usage = completion_usage(&self.history);
        let catalog = self.completion_catalog_for(connection_id, kind, database);
        let indent = " ".repeat(self.settings.editor_tab_size.clamp(1, 16) as usize);
        let shared = SharedCatalog::new(catalog);
        let editor = EditorState::new(editor_id, sql)
            .highlighter(Box::new(SqlHighlighter::new(dialect)))
            .indent_with(&indent)
            .assist(Box::new(
                SqlAssist::new_with_shared_usage(
                    shared.clone(),
                    usage,
                    self.settings.pinned_completions.clone(),
                    dialect,
                )
                .with_runtime(self.completion_runtime.clone()),
            ));
        (editor, shared)
    }

    fn rebuild_all_editors(&mut self) {
        let snapshots: Vec<(u64, String, Selection, ConnectionKind, Dialect, Option<String>)> = self
            .tabs
            .iter()
            .map(|tab| {
                (
                    tab.id,
                    tab.editor.text(),
                    tab.editor.selection(),
                    tab.kind,
                    tab.dialect,
                    tab.completion_database.clone(),
                )
            })
            .collect();
        let rebuilt: Vec<(u64, EditorState, Selection, SharedCatalog)> = snapshots
            .into_iter()
            .map(|(id, text, selection, kind, dialect, database)| {
                let connection_id = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| tab.connection_id)
                    .unwrap_or_default();
                let (editor, catalog) = self.make_editor(
                    format!("query-{id}"),
                    connection_id,
                    kind,
                    dialect,
                    &text,
                    database.as_deref(),
                );
                let _ = editor.set_selection(selection);
                (id, editor, selection, catalog)
            })
            .collect();
        for (id, editor, selection, catalog) in rebuilt {
            if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                tab.editor = editor;
                tab.editor.set_selection(selection);
                tab.completion_catalog = catalog;
                tab.snippet_jumps.clear();
            }
        }
    }

    fn create_tab(&mut self, connection_id: u64) -> Option<usize> {
        self.create_tab_with_options(connection_id, None, true)
    }

    /// Opens a blank query tab bound to `connection_id` (matching the
    /// reference double-click / "查询" behavior), optionally connecting to a
    /// specific database.
    fn create_empty_query_tab(
        &mut self,
        connection_id: u64,
        database: Option<&str>,
    ) -> Option<usize> {
        self.create_tab_with_options(connection_id, database, false)
    }

    fn create_tab_with_options(
        &mut self,
        connection_id: u64,
        database_override: Option<&str>,
        template: bool,
    ) -> Option<usize> {
        let profile = self.connections.get(connection_id)?.clone();
        let show_system = self
            .tree_states
            .get(&connection_id)
            .map(|state| state.show_system_objects)
            .unwrap_or(self.settings.show_system_objects);
        let database_override = database_override
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let session: Arc<dyn Session> = match profile.kind {
            ConnectionKind::Sqlite => match SqliteSession::open(&profile.target) {
                Ok(session) => Arc::new(session),
                Err(error) => {
                    self.status = format!("无法打开 {}：{error}", profile.target);
                    return None;
                }
            },
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return None;
                };
                if let Some(database) = database_override {
                    config.database = Some(database.to_string());
                }
                match MysqlSession::connect(config) {
                    Ok(session) => Arc::new(session),
                    Err(error) => {
                        self.status = format!("无法连接 {}：{error}", profile.name);
                        return None;
                    }
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return None;
                };
                if let Some(database) = database_override {
                    config.database = Some(database.to_string());
                }
                match MssqlSession::connect(config) {
                    Ok(session) => Arc::new(session),
                    Err(error) => {
                        self.status = format!("无法连接 {}：{error}", profile.name);
                        return None;
                    }
                }
            }
        };

        if !self.metadata.contains_key(&connection_id) {
            let metadata = match profile.kind {
                ConnectionKind::Mysql => Metadata::load_mysql(session.as_ref(), show_system),
                ConnectionKind::Mssql => Metadata::load_mssql(session.as_ref(), show_system),
                ConnectionKind::Sqlite => {
                    Metadata::load_with_system(&profile.target, show_system)
                }
            };
            self.metadata.insert(connection_id, metadata);
        }
        if let Some(database) = database_override
            && let Some(metadata) = self.metadata.get_mut(&connection_id)
        {
            let has_objects = metadata
                .tables
                .iter()
                .chain(metadata.views.iter())
                .any(|table| {
                    table
                        .database
                        .as_deref()
                        .is_some_and(|target| target.eq_ignore_ascii_case(database))
                });
            if !has_objects {
                let loaded = match profile.kind {
                    ConnectionKind::Mysql => {
                        Metadata::load_mysql_database(session.as_ref(), database, show_system)
                    }
                    ConnectionKind::Mssql => {
                        Metadata::load_mssql_database(session.as_ref(), database, show_system)
                    }
                    ConnectionKind::Sqlite => Metadata::default(),
                };
                metadata.merge_database_objects(database, loaded);
            }
        }
        if let Some(state) = self.tree_states.get_mut(&connection_id)
            && state.status == sidebar::TreeStatus::Idle
        {
            state.status = sidebar::TreeStatus::Ready;
        }

        self.connections.mark_used(connection_id, now_millis());
        self.save_connections();

        let dialect = match profile.kind {
            ConnectionKind::Sqlite => Dialect::Sqlite,
            ConnectionKind::Mysql => Dialect::MySql,
            ConnectionKind::Mssql => Dialect::MsSql,
        };
        let sql = if template {
            let default_table = self
                .metadata
                .get(&connection_id)
                .and_then(|metadata| metadata.tables.first())
                .map(|table| TableRef {
                    database: table.database.clone(),
                    schema: table.schema.clone(),
                    name: table.name.clone(),
                });
            std::env::var("DBCRAFT_SQL").unwrap_or_else(|_| match default_table {
                Some(table) => format!(
                    "-- {} · Ctrl+Space 补全，F5 执行\n{}",
                    profile.name,
                    select_preview_sql(profile.kind, &table)
                ),
                None => format!("-- {} · 还没有表\nSELECT 1;\n", profile.name),
            })
        } else {
            String::new()
        };

        self.next_tab_id += 1;
        let id = self.next_tab_id;
        let (editor, completion_catalog) = self.make_editor(
            format!("query-{id}"),
            connection_id,
            profile.kind,
            dialect,
            &sql,
            database_override,
        );
        let session: Arc<dyn Session> = if profile.read_only {
            Arc::new(ReadOnlySession::new(session))
        } else {
            session
        };
        self.tabs.push(QueryTab {
            id,
            title: format!("查询 {id}"),
            file_path: None,
            connection_id,
            connection_name: profile.name,
            kind: profile.kind,
            dialect,
            session: Some(session),
            editor,
            job: None,
            results: Vec::new(),
            selected_result: 0,
            result_pane: ResultPane::Results,
            result_heights: HashMap::new(),
            result_top_baseline: None,
            failed_statement: None,
            results_hidden: false,
            summary: "尚未执行".into(),
            error: None,
            current_sql: String::new(),
            statement_total: 0,
            last_run_ms: 0.0,
            table: None,
            table_design: None,
            plan_blocks: Vec::new(),
            plan_error: None,
            plan_actual: false,
            plan_elapsed_ms: 0.0,
            plan_view_mode: PlanMode::default(),
            plan_search: String::new(),
            plan_min_cost: 0.0,
            plan_index_notice: None,
            previous_plans: Vec::new(),
            in_transaction: false,
            snippet_jumps: Vec::new(),
            snippet_text_len: 0,
            completion_database: database_override.map(str::to_string),
            completion_catalog,
        });
        self.active_tab = Some(self.tabs.len() - 1);
        Some(self.tabs.len() - 1)
    }

    /// Reconnects a tab's session on demand after "断开连接" or a session
    /// failure. Returns the shared session for query/transaction operations.
    fn ensure_tab_session(&mut self, index: usize) -> Option<Arc<dyn Session>> {
        if let Some(session) = self.tabs.get(index).and_then(|tab| tab.session.clone()) {
            return Some(session);
        }
        let Some(tab) = self.tabs.get(index) else {
            return None;
        };
        let connection_id = tab.connection_id;
        let database_hint = tab
            .table
            .as_ref()
            .and_then(|table| table.database.clone());
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            self.status = "保存连接已删除，无法重连".into();
            return None;
        };
        let result: Result<Arc<dyn Session>, String> = match profile.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .map(|session| Arc::new(session) as Arc<dyn Session>)
                .map_err(|error| format!("无法打开 {}：{error}", profile.target)),
            ConnectionKind::Mysql => match self.server_configs.get(&connection_id).cloned() {
                Some(ServerConfig::Mysql(mut config)) => {
                    if let Some(database) = database_hint {
                        config.database = Some(database);
                    }
                    MysqlSession::connect(config)
                        .map(|session| Arc::new(session) as Arc<dyn Session>)
                        .map_err(|error| format!("无法连接 {}：{error}", profile.name))
                }
                _ => Err("该 MySQL 连接缺少密码，请重新编辑连接".into()),
            },
            ConnectionKind::Mssql => match self.server_configs.get(&connection_id).cloned() {
                Some(ServerConfig::Mssql(mut config)) => {
                    if let Some(database) = database_hint {
                        config.database = Some(database);
                    }
                    MssqlSession::connect(config)
                        .map(|session| Arc::new(session) as Arc<dyn Session>)
                        .map_err(|error| format!("无法连接 {}：{error}", profile.name))
                }
                _ => Err("该 MSSQL 连接缺少密码，请重新编辑连接".into()),
            },
        };
        match result {
            Ok(session) => {
                let session: Arc<dyn Session> = if profile.read_only {
                    Arc::new(ReadOnlySession::new(session))
                } else {
                    session
                };
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.session = Some(session.clone());
                    tab.error = None;
                }
                Some(session)
            }
            Err(error) => {
                self.status = error.clone();
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.error = Some(error);
                }
                None
            }
        }
    }

    fn table_ref(&self, connection_id: u64, name: &str) -> TableRef {
        self.metadata
            .get(&connection_id)
            .and_then(|metadata| {
                metadata
                    .tables
                    .iter()
                    .chain(metadata.views.iter())
                    .find(|table| table.name.eq_ignore_ascii_case(name))
            })
            .map(|table| TableRef {
                database: table.database.clone(),
                schema: table.schema.clone(),
                name: table.name.clone(),
            })
            .unwrap_or_else(|| TableRef {
                database: None,
                schema: None,
                name: name.to_string(),
            })
    }

    fn open_table(&mut self, connection_id: u64, table: TableRef) {
        let Some(kind) = self
            .connections
            .get(connection_id)
            .map(|profile| profile.kind)
        else {
            return;
        };
        if !supports_table_page(kind) {
            self.status = format!("{} 表数据页尚未接入", kind.label());
            return;
        }
        let target = self
            .connections
            .get(connection_id)
            .map(|profile| profile.target.clone())
            .unwrap_or_default();
        let Some(index) = self.create_tab(connection_id) else {
            return;
        };
        let columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .map(|metadata| metadata.columns.clone())
            .unwrap_or_default();
        let mut pk_columns = columns
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| column.name.clone())
            .collect::<Vec<_>>();
        let mut rowid = None;
        if kind == ConnectionKind::Sqlite && pk_columns.is_empty() {
            rowid = sqlite_rowid_column(&target, &table, &columns);
            if let Some(column) = &rowid {
                pk_columns.push(column.clone());
            }
        }

        let page_size = 200;
        let sort = sort_from_env();
        let filters = filters_from_env(&columns);
        let label = table.label();
        let read_only = self
            .connections
            .get(connection_id)
            .is_some_and(|profile| profile.read_only);
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.title = format!("表 {label}");
            tab.table = Some(TableData {
                kind,
                database: table.database,
                schema: table.schema,
                table: table.name,
                page: 0,
                page_size,
                filter: String::new(),
                filters,
                sort,
                columns,
                pk_columns,
                rowid,
                editing: !read_only && std::env::var_os("DBCRAFT_AUTO_EDIT").is_some(),
                read_only,
                filter_column: String::new(),
                filter_op: FilterOp::Contains,
                filter_value: String::new(),
            });
        }
        self.run_table_query(index);
        if std::env::var_os("DBCRAFT_AUTO_INSERT").is_some() {
            self.open_insert_dialog(index);
        }
    }

    fn run_table_query(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let Some(table) = &tab.table else {
            return;
        };
        let table_ref = TableRef {
            database: table.database.clone(),
            schema: table.schema.clone(),
            name: table.table.clone(),
        };
        let (sql, params) = table_sql_with_rowid(
            table.kind,
            &table_ref,
            table.page,
            table.page_size,
            &table.filter,
            &table.filters,
            &table.sort,
            table.rowid.as_deref(),
        );
        let _ = tab.editor.set_text(None, &sql, "table");
        self.begin_run_with_params(index, sql, params);
    }

    fn request_save_table_edits(&mut self, index: usize, auto: bool) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if tab.job.is_some() {
            return;
        }
        let edits = tab
            .results
            .get(tab.selected_result)
            .map(ResultGrid::pending_edits)
            .unwrap_or(0);
        if edits == 0 {
            return;
        }
        if self.settings.grid_confirm_commit {
            let tab_id = tab.id;
            self.pending_commit = Some(PendingCommit {
                tab_id,
                edits,
                auto,
            });
        } else {
            self.save_table_edits(index);
        }
    }

    fn poll_auto_commit(&mut self, ctx: &egui::Context) {
        if !self.settings.grid_auto_commit || self.pending_commit.is_some() {
            return;
        }
        let mut ready = None;
        for (index, tab) in self.tabs.iter().enumerate() {
            if tab.job.is_some() || tab.table.is_none() {
                continue;
            }
            let Some(grid) = tab.results.get(tab.selected_result) else {
                continue;
            };
            let pending = grid.pending_edits();
            if pending == 0 {
                continue;
            }
            if self.auto_commit_blocked == Some((tab.id, pending)) {
                continue;
            }
            if grid.auto_commit_ready(Duration::from_millis(800)) {
                ready = Some(index);
                break;
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(index) = ready {
            self.request_save_table_edits(index, true);
        }
    }

    fn show_commit_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_commit.take() else {
            return;
        };
        let mut decision = None;
        let mut close = false;
        let tokens = Tokens::of(ctx);
        let response = egui::Modal::new(egui::Id::unique("confirm-commit-edits"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(500.0);
                modal_header(
                    ui,
                    "确认提交修改",
                    "将在一个事务中提交当前表数据的全部修改。",
                    &tokens,
                    &mut close,
                );
                modal_body(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!("待提交 {} 处单元格修改。", pending.edits))
                            .size(12.0)
                            .color(tokens.text.default),
                    );
                    ui.add_space(8.0);
                    modal_note(
                        ui,
                        "提交前会校验主键并执行乐观并发检查；任一修改失败将整体回滚。",
                        &tokens,
                    );
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "提交修改",
                        PaneButtonKind::Primary,
                        true,
                        &tokens,
                    )
                    .clicked()
                    {
                        decision = Some(true);
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if close && decision.is_none() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.id == pending.tab_id) {
                    self.save_table_edits(index);
                    if self.tabs[index].error.is_some() && pending.auto {
                        self.auto_commit_blocked = Some((pending.tab_id, pending.edits));
                    }
                }
            }
            Some(false) => {
                if pending.auto {
                    self.auto_commit_blocked = Some((pending.tab_id, pending.edits));
                }
            }
            None => self.pending_commit = Some(pending),
        }
    }

    fn save_table_edits(&mut self, index: usize) {
        if index >= self.tabs.len() || self.tabs[index].job.is_some() {
            return;
        }
        let selected = self.tabs[index].selected_result;
        let Some(grid) = self.tabs[index].results.get(selected) else {
            return;
        };
        let edits = grid.pending_edit_requests();
        if edits.is_empty() {
            return;
        }
        if edits.iter().any(|edit| edit.primary_key.is_empty()) {
            self.tabs[index].error = Some("表没有主键，无法安全更新".into());
            return;
        }

        let edit_count = edits.len();
        let statements: Vec<ParamStatement> = edits
            .iter()
            .map(|edit| ParamStatement::expect_one(edit.sql(), edit.params()))
            .collect();
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };

        match session.execute_params_batch(&statements) {
            Ok(_) => {
                if let Some(grid) = self.tabs[index].results.get_mut(selected) {
                    grid.clear_edits();
                }
                self.status = format!("已保存 {edit_count} 处修改（单事务）");
                self.tabs[index].error = None;
                self.run_table_query(index);
            }
            Err(DbError::Conflict(_)) => {
                self.tabs[index].error =
                    Some("未找到要更新的行（可能已被其他会话修改），本次修改已回滚".into());
            }
            Err(error) => {
                self.tabs[index].error = Some(format!("保存失败（已回滚）：{error}"));
            }
        }
    }

    fn open_insert_dialog(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let Some(table) = &tab.table else {
            return;
        };
        if !supports_inline_edit(table.kind) {
            self.status = format!("{} 表数据目前为只读", table.kind.label());
            return;
        }
        let Some(metadata) = self.metadata.get(&tab.connection_id) else {
            return;
        };
        if metadata.views.iter().any(|view| {
            view.name.eq_ignore_ascii_case(&table.table)
                && view.database.as_deref() == table.database.as_deref()
        }) {
            self.status = "视图不支持插入行".into();
            return;
        }
        let Some(definition) = metadata.tables.iter().find(|candidate| {
            candidate.name.eq_ignore_ascii_case(&table.table)
                && candidate.database.as_deref() == table.database.as_deref()
        }) else {
            return;
        };

        let pk_count = definition
            .columns
            .iter()
            .filter(|column| column.primary_key)
            .count();
        let auto_pk = if pk_count == 1 {
            definition
                .columns
                .iter()
                .find(|column| {
                    column.primary_key
                        && (column.auto_increment
                            || (tab.kind == ConnectionKind::Sqlite
                                && column.data_type.trim().eq_ignore_ascii_case("INTEGER")))
                })
                .map(|column| column.name.as_str())
        } else {
            None
        };

        let fields = definition
            .columns
            .iter()
            .filter(|column| Some(column.name.as_str()) != auto_pk)
            .map(|column| InsertField {
                name: column.name.clone(),
                data_type: column.data_type.clone(),
                not_null: column.not_null,
                value: if tab.kind == ConnectionKind::Sqlite {
                    column.default_value.clone().unwrap_or_default()
                } else {
                    String::new()
                },
                default_value: if tab.kind == ConnectionKind::Sqlite {
                    None
                } else {
                    column.default_value.clone()
                },
            })
            .collect();

        self.insert_dialog = Some(InsertDraft {
            tab_id: tab.id,
            database: table.database.clone(),
            schema: table.schema.clone(),
            table: table.table.clone(),
            fields,
        });
    }

    fn open_filter_dialog(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let Some(table) = &tab.table else {
            return;
        };
        if table.columns.is_empty() {
            self.status = "没有列信息，无法筛选".into();
            return;
        }
        self.filter_dialog = Some(FilterDraft {
            tab_id: tab.id,
            filters: table.filters.clone(),
            columns: table.columns.clone(),
        });
    }

    fn apply_filter_dialog(&mut self, draft: FilterDraft) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == draft.tab_id) else {
            return;
        };
        let Some(table) = self.tabs[index].table.as_mut() else {
            return;
        };
        table.filters = draft.filters;
        table.page = 0;
        self.run_table_query(index);
    }

    fn open_create_table_dialog(&mut self, connection_id: u64) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let id_type = match profile.kind {
            ConnectionKind::Sqlite => "INTEGER",
            ConnectionKind::Mysql => "BIGINT",
            ConnectionKind::Mssql => "INT",
        };
        let name_type = create_table_default_type(profile.kind);
        let database = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.current_database.clone());
        let schema = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.current_schema.clone())
            .or_else(|| {
                (profile.kind == ConnectionKind::Mssql).then(|| "dbo".to_string())
            });
        self.create_table_dialog = Some(CreateTableDraft {
            connection_id,
            kind: profile.kind,
            database,
            schema,
            name: "new_table".into(),
            columns: vec![
                NewColumn {
                    name: "id".into(),
                    data_type: id_type.into(),
                    primary_key: true,
                    autoincrement: true,
                    not_null: true,
                    default_value: String::new(),
                },
                NewColumn {
                    name: "name".into(),
                    data_type: name_type.into(),
                    primary_key: false,
                    autoincrement: false,
                    not_null: true,
                    default_value: String::new(),
                },
            ],
            error: None,
        });
    }

    fn create_table(&mut self, mut draft: CreateTableDraft) {
        draft.schema = draft
            .schema
            .as_deref()
            .map(str::trim)
            .filter(|schema| !schema.is_empty())
            .map(str::to_string);
        let sql = match create_table_sql(&draft) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.create_table_dialog = Some(draft);
                return;
            }
        };
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let result = match draft.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .and_then(|session| session.execute(&sql, 10_000)),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.create_table_dialog = Some(draft);
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10_000))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.create_table_dialog = Some(draft);
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10_000))
            }
        };
        match result {
            Ok(_) => {
                let name = draft.name.trim().to_string();
                self.refresh_metadata(draft.connection_id);
                self.status = format!("已创建表 {name}");
                self.create_table_dialog = None;
                self.open_table(
                    draft.connection_id,
                    TableRef {
                        database: draft.database.clone(),
                        schema: draft.schema.clone(),
                        name,
                    },
                );
            }
            Err(error) => {
                draft.error = Some(error.to_string());
                self.create_table_dialog = Some(draft);
            }
        }
    }

    fn open_index_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.index_dialog = Some(IndexDraft {
            connection_id,
            table,
            name: String::new(),
            columns: String::new(),
            included: String::new(),
            filter: String::new(),
            unique: false,
            original_name: None,
            error: None,
        });
    }

    fn open_index_edit_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        index: dbcraft_schema::IndexMeta,
    ) {
        self.index_dialog = Some(IndexDraft {
            connection_id,
            table,
            name: index.name.clone(),
            columns: index.columns.join(", "),
            included: index.included.join(", "),
            filter: index.filter.unwrap_or_default(),
            unique: index.unique,
            original_name: Some(index.name),
            error: None,
        });
    }

    fn create_index(&mut self, mut draft: IndexDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let columns = parse_index_columns(&draft.columns);
        let included = parse_index_columns(&draft.included);
        let filter = draft.filter.trim();
        let filter = (!filter.is_empty()).then_some(filter);
        let create = match create_index_sql_with_options(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            &columns,
            draft.unique,
            &included,
            filter,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.index_dialog = Some(draft);
                return;
            }
        };
        let mut statements = Vec::new();
        if let Some(original) = &draft.original_name {
            statements.push(drop_index_sql(
                profile.kind,
                draft.table.database.as_deref(),
                draft.table.schema.as_deref(),
                &draft.table.name,
                original,
            ));
        }
        statements.push(create);
        let result: Result<(), String> = match profile.kind {
            ConnectionKind::Sqlite => (|| {
                let session = SqliteSession::open(&profile.target).map_err(|e| e.to_string())?;
                for sql in &statements {
                    session.execute(sql, 10_000).map_err(|e| e.to_string())?;
                }
                Ok(())
            })(),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.index_dialog = Some(draft);
                    return;
                };
                (|| {
                    let session = MysqlSession::connect(config).map_err(|e| e.to_string())?;
                    for sql in &statements {
                        session.execute(sql, 10_000).map_err(|e| e.to_string())?;
                    }
                    Ok(())
                })()
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.index_dialog = Some(draft);
                    return;
                };
                (|| {
                    let session = MssqlSession::connect(config).map_err(|e| e.to_string())?;
                    for sql in &statements {
                        session.execute(sql, 10_000).map_err(|e| e.to_string())?;
                    }
                    Ok(())
                })()
            }
        };
        match result {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                let name = draft.name.trim();
                self.status = match &draft.original_name {
                    Some(original) if !original.eq_ignore_ascii_case(name) => format!(
                        "已将索引 {original} 重命名为 {name}（{}）",
                        draft.table.label()
                    ),
                    Some(_) => format!("已更新索引 {name}（{}）", draft.table.label()),
                    None => format!("已在 {} 创建索引 {name}", draft.table.label()),
                };
                self.index_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.index_dialog = Some(draft);
            }
        }
    }

    fn execute_index_drop(&mut self, pending: PendingIndexDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = drop_index_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.table.name,
            &pending.index,
        );
        let result = match profile.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .and_then(|session| session.execute(&sql, 10)),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
        };
        match result {
            Ok(_) => {
                self.refresh_metadata(pending.connection_id);
                self.status = format!(
                    "已删除索引 {}（{}）",
                    pending.index,
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除索引失败：{error}");
            }
        }
    }

    fn open_add_column_dialog(&mut self, connection_id: u64, table: TableRef) {
        let data_type = self
            .connections
            .get(connection_id)
            .map(|profile| match profile.kind {
                ConnectionKind::Sqlite => "TEXT",
                ConnectionKind::Mysql => "VARCHAR(100)",
                ConnectionKind::Mssql => "NVARCHAR(100)",
            })
            .unwrap_or("TEXT");
        self.add_column_dialog = Some(AddColumnDraft {
            connection_id,
            table,
            name: String::new(),
            data_type: data_type.into(),
            not_null: false,
            default_value: String::new(),
            error: None,
        });
    }

    fn add_column(&mut self, mut draft: AddColumnDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match add_column_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            draft.data_type.trim(),
            draft.not_null,
            draft.default_value.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.add_column_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已向 {} 添加列 {}",
                    draft.table.label(),
                    draft.name.trim()
                );
                self.add_column_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.add_column_dialog = Some(draft);
            }
        }
    }

    fn open_drop_column_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        column: Option<String>,
    ) {
        let columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .map(|table| {
                table
                    .columns
                    .iter()
                    .map(|column| column.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let column = column.filter(|name| columns.iter().any(|candidate| candidate == name));
        self.drop_column_dialog = Some(DropColumnDraft {
            connection_id,
            table,
            columns,
            column,
            error: None,
        });
    }

    fn drop_column(&mut self, mut draft: DropColumnDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let Some(column) = draft.column.clone() else {
            draft.error = Some("请选择要删除的列".into());
            self.drop_column_dialog = Some(draft);
            return;
        };
        let sql = drop_column_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &column,
        );
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.close_tabs_for_object(draft.connection_id, &draft.table);
                self.status = format!("已从 {} 删除列 {}", draft.table.label(), column);
                self.drop_column_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.drop_column_dialog = Some(draft);
            }
        }
    }

    fn open_rename_table_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.rename_table_dialog = Some(RenameTableDraft {
            connection_id,
            new_name: table.name.clone(),
            table,
            error: None,
        });
    }

    fn rename_table(&mut self, mut draft: RenameTableDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match rename_table_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.new_name.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.rename_table_dialog = Some(draft);
                return;
            }
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .and_then(|session| session.execute(&sql, 10)),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.rename_table_dialog = Some(draft);
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.rename_table_dialog = Some(draft);
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
        };
        match result {
            Ok(_) => {
                let old = draft.table.clone();
                let new_name = draft.new_name.trim().to_string();
                self.refresh_metadata(draft.connection_id);
                self.close_tabs_for_object(draft.connection_id, &old);
                self.status = format!("已将表 {} 重命名为 {}", old.label(), new_name);
                self.rename_table_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error.to_string());
                self.rename_table_dialog = Some(draft);
            }
        }
    }

    fn open_rebuild_table_dialog(&mut self, connection_id: u64, table: TableRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        if profile.kind != ConnectionKind::Sqlite {
            self.status = "重建表目前只支持 SQLite".into();
            return;
        }
        let result = SqliteSession::open(&profile.target).and_then(|session| {
            session.query_params(
                "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                &[DbValue::Text(table.name.clone())],
                1,
            )
        });
        let source_sql = match result {
            Ok(result) => result
                .rows
                .first()
                .and_then(|row| match row.first() {
                    Some(DbValue::Text(sql)) => Some(sql.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
            Err(error) => {
                self.status = format!("读取建表语句失败：{error}");
                return;
            }
        };
        let Some((body, suffix)) = sqlite_create_table_parts(&source_sql) else {
            self.status = "该表没有可解析的 CREATE TABLE，暂不支持重建".into();
            return;
        };
        self.rebuild_table_dialog = Some(RebuildTableDraft {
            connection_id,
            table,
            source_sql,
            body,
            suffix,
            error: None,
        });
    }

    fn rebuild_table(&mut self, draft: RebuildTableDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        if profile.kind != ConnectionKind::Sqlite {
            self.status = "重建表目前只支持 SQLite".into();
            return;
        }
        let outcome = (|| -> Result<(SqliteRebuildPlan, u64), String> {
            let session = SqliteSession::open(&profile.target).map_err(|error| error.to_string())?;
            let plan = sqlite_rebuild_plan(
                &session,
                &draft.table.name,
                &draft.body,
                &draft.suffix,
            )?;
            let rows = session
                .query_params(
                    &format!(
                        "SELECT COUNT(*) FROM {}",
                        quote_identifier(&draft.table.name)
                    ),
                    &[],
                    1,
                )
                .map_err(|error| error.to_string())?
                .rows
                .first()
                .and_then(|row| row.first())
                .and_then(|value| match value {
                    DbValue::Integer(rows) => Some(*rows as u64),
                    _ => None,
                })
                .unwrap_or(0);

            session
                .execute("PRAGMA foreign_keys = OFF", 1)
                .map_err(|error| format!("关闭外键检查失败：{error}"))?;
            session
                .execute("PRAGMA legacy_alter_table = ON", 1)
                .map_err(|error| format!("设置 legacy_alter_table 失败：{error}"))?;
            let statements: Vec<ParamStatement> = plan
                .statements
                .iter()
                .map(|sql| ParamStatement::new(sql.clone(), Vec::new()))
                .collect();
            let result = session.execute_params_batch(&statements);
            let _ = session.execute("PRAGMA legacy_alter_table = OFF", 1);
            let _ = session.execute("PRAGMA foreign_keys = ON", 1);
            result.map_err(|error| format!("重建失败（已回滚）：{error}"))?;
            Ok((plan, rows))
        })();

        match outcome {
            Ok((plan, rows)) => {
                self.refresh_metadata(draft.connection_id);
                let columns = self
                    .metadata
                    .get(&draft.connection_id)
                    .and_then(|metadata| {
                        metadata
                            .tables
                            .iter()
                            .find(|candidate| {
                                candidate.name.eq_ignore_ascii_case(&draft.table.name)
                            })
                            .cloned()
                    });
                let reload = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| {
                        tab.connection_id == draft.connection_id
                            && tab.table.as_ref().is_some_and(|table| {
                                table.table.eq_ignore_ascii_case(&draft.table.name)
                            })
                    })
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                for index in reload {
                    if let Some(definition) = &columns
                        && let Some(table) = self.tabs[index].table.as_mut()
                    {
                        table.columns = definition.columns.clone();
                        table.pk_columns = definition
                            .columns
                            .iter()
                            .filter(|column| column.primary_key)
                            .map(|column| column.name.clone())
                            .collect();
                        if table.pk_columns.is_empty() {
                            if let Some(rowid) = &table.rowid {
                                table.pk_columns.push(rowid.clone());
                            }
                        } else {
                            table.rowid = None;
                        }
                    }
                    self.run_table_query(index);
                }
                self.status = format!(
                    "已重建表 {}（复制 {rows} 行 / {} 列，临时表 {}）",
                    draft.table.label(),
                    plan.copy_columns.len(),
                    plan.temp_table
                );
            }
            Err(error) => self.status = error,
        }
    }

    fn open_rename_column_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        column: Option<String>,
    ) {
        let columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .map(|table| {
                table
                    .columns
                    .iter()
                    .map(|column| column.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let column = column.filter(|name| columns.iter().any(|candidate| candidate == name));
        let new_name = column.clone().unwrap_or_default();
        self.rename_column_dialog = Some(RenameColumnDraft {
            connection_id,
            table,
            columns,
            column,
            new_name,
            error: None,
        });
    }

    fn rename_column(&mut self, mut draft: RenameColumnDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let Some(column) = draft.column.clone() else {
            draft.error = Some("请选择要重命名的列".into());
            self.rename_column_dialog = Some(draft);
            return;
        };
        let sql = match rename_column_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &column,
            draft.new_name.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.rename_column_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.close_tabs_for_object(draft.connection_id, &draft.table);
                self.status = format!(
                    "已将 {} 的列 {} 重命名为 {}",
                    draft.table.label(),
                    column,
                    draft.new_name.trim()
                );
                self.rename_column_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.rename_column_dialog = Some(draft);
            }
        }
    }

    fn open_modify_column_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        column: Option<String>,
    ) {
        let columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .map(|table| {
                table
                    .columns
                    .iter()
                    .filter(|column| column.computed.is_none())
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let column = column.filter(|name| columns.iter().any(|candidate| &candidate.name == name));
        let data_type = column
            .as_deref()
            .and_then(|name| columns.iter().find(|candidate| candidate.name == name))
            .map(|column| column.data_type.clone())
            .unwrap_or_default();
        self.modify_column_dialog = Some(ModifyColumnDraft {
            connection_id,
            table,
            columns,
            column,
            data_type,
            error: None,
        });
    }

    fn modify_column(&mut self, mut draft: ModifyColumnDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let Some(column_name) = draft.column.clone() else {
            draft.error = Some("请选择要修改的列".into());
            self.modify_column_dialog = Some(draft);
            return;
        };
        let Some(column) = draft
            .columns
            .iter()
            .find(|column| column.name == column_name)
            .cloned()
        else {
            draft.error = Some("没有找到列信息".into());
            self.modify_column_dialog = Some(draft);
            return;
        };
        let sql = match modify_column_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &column,
            draft.data_type.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.modify_column_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.close_tabs_for_object(draft.connection_id, &draft.table);
                self.status = format!(
                    "已将 {} 的列 {} 类型改为 {}",
                    draft.table.label(),
                    column_name,
                    draft.data_type.trim()
                );
                self.modify_column_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.modify_column_dialog = Some(draft);
            }
        }
    }

    fn open_column_attr_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        column: ColumnMeta,
    ) {
        let other_columns = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| {
                metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name)
            })
            .map(|table| {
                table
                    .columns
                    .iter()
                    .filter(|candidate| !candidate.name.eq_ignore_ascii_case(&column.name))
                    .map(|candidate| candidate.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        self.column_attr_dialog = Some(ColumnAttrDraft {
            connection_id,
            table,
            default_value: column.default_value.clone().unwrap_or_default(),
            comment: column.comment.clone().unwrap_or_default(),
            position: String::new(),
            column,
            other_columns,
            error: None,
        });
    }

    fn apply_column_attr(&mut self, mut draft: ColumnAttrDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let statements = match column_attr_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.column,
            &draft.default_value,
            &draft.comment,
            &draft.position,
        ) {
            Ok(statements) => statements,
            Err(error) => {
                draft.error = Some(error);
                self.column_attr_dialog = Some(draft);
                return;
            }
        };
        let mut failure = None;
        for statement in &statements {
            if let Err(error) = self.run_admin_sql(draft.connection_id, statement) {
                failure = Some(error);
                break;
            }
        }
        match failure {
            None => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已更新 {} 的列属性 {}",
                    draft.table.label(),
                    draft.column.name
                );
                self.column_attr_dialog = None;
            }
            Some(error) => {
                draft.error = Some(error);
                self.column_attr_dialog = Some(draft);
            }
        }
    }

    fn show_column_attr_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.column_attr_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = column_attr_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.column,
            &draft.default_value,
            &draft.comment,
            &draft.position,
        )
        .ok()
        .map(|statements| statements.join("\n\n"));
        let position_label = if draft.position.is_empty() {
            "不改变顺序".to_string()
        } else if draft.position == "__first__" {
            "移到第一位".to_string()
        } else {
            format!("移到 {} 之后", draft.position)
        };

        reference_window(format!("列属性 · {}", draft.column.name))
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!(
                    "表 {} · 类型 {}",
                    draft.table.label(),
                    draft.column.data_type
                ));
                ui.horizontal(|ui| {
                    ui.label("默认值");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.default_value)
                            .desired_width(340.0)
                            .hint_text("例如 0、'abc'；留空表示无默认值"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("注释");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.comment)
                            .desired_width(340.0)
                            .hint_text("留空表示清除注释"),
                    );
                });
                if kind == ConnectionKind::Mysql {
                    let other_columns = draft.other_columns.clone();
                    egui::ComboBox::from_label("列顺序")
                        .selected_text(position_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut draft.position,
                                String::new(),
                                "不改变顺序",
                            );
                            ui.selectable_value(
                                &mut draft.position,
                                "__first__".to_string(),
                                "移到第一位",
                            );
                            for column in other_columns {
                                ui.selectable_value(
                                    &mut draft.position,
                                    column.clone(),
                                    format!("移到 {column} 之后"),
                                );
                            }
                        });
                } else if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 不支持直接修改列属性，请使用「编辑表结构」中的「重建表…」编辑列定义。",
                    );
                } else {
                    ui.weak("MSSQL 不支持调整列顺序；默认值与注释可直接修改。");
                }
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let enabled = kind != ConnectionKind::Sqlite;
                    if ui.add_enabled(enabled, egui::Button::new("保存")).clicked() {
                        apply = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if apply {
            self.apply_column_attr(draft);
        } else if open && !cancelled {
            self.column_attr_dialog = Some(draft);
        }
    }

    fn open_foreign_key_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.foreign_key_dialog = Some(ForeignKeyDraft {
            connection_id,
            table,
            name: String::new(),
            columns: String::new(),
            referenced_table: String::new(),
            referenced_columns: String::new(),
            on_delete: "NO ACTION".into(),
            on_update: "NO ACTION".into(),
            original_name: None,
            error: None,
        });
    }

    fn open_foreign_key_edit_dialog(
        &mut self,
        connection_id: u64,
        table: TableRef,
        foreign_key: dbcraft_schema::ForeignKeyMeta,
    ) {
        self.foreign_key_dialog = Some(ForeignKeyDraft {
            connection_id,
            table,
            name: foreign_key.name.clone(),
            columns: foreign_key.columns.join(", "),
            referenced_table: foreign_key.referenced_table.clone(),
            referenced_columns: foreign_key.referenced_columns.join(", "),
            on_delete: foreign_key.on_delete.replace('_', " "),
            on_update: foreign_key.on_update.replace('_', " "),
            original_name: Some(foreign_key.name),
            error: None,
        });
    }

    fn add_foreign_key(&mut self, mut draft: ForeignKeyDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let columns = parse_index_columns(&draft.columns);
        let referenced_columns = parse_index_columns(&draft.referenced_columns);
        let sql = match add_foreign_key_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &ForeignKeySpec {
                name: draft.name.trim(),
                columns: &columns,
                referenced_table: draft.referenced_table.trim(),
                referenced_columns: &referenced_columns,
                on_delete: &draft.on_delete,
                on_update: &draft.on_update,
            },
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.foreign_key_dialog = Some(draft);
                return;
            }
        };
        let mut statements = Vec::new();
        if let Some(original) = &draft.original_name {
            match drop_foreign_key_sql(
                profile.kind,
                draft.table.database.as_deref(),
                draft.table.schema.as_deref(),
                &draft.table.name,
                original,
            ) {
                Ok(drop) => statements.push(drop),
                Err(error) => {
                    draft.error = Some(error);
                    self.foreign_key_dialog = Some(draft);
                    return;
                }
            }
        }
        statements.push(sql);
        let mut result = Ok(());
        for statement in &statements {
            if let Err(error) = self.run_admin_sql(draft.connection_id, statement) {
                result = Err(error);
                break;
            }
        }
        match result {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                let name = draft.name.trim();
                self.status = match &draft.original_name {
                    Some(original) if !original.eq_ignore_ascii_case(name) => format!(
                        "已将外键 {original} 重命名为 {name}（{}）",
                        draft.table.label()
                    ),
                    Some(_) => format!("已更新外键 {name}（{}）", draft.table.label()),
                    None => format!("已在 {} 创建外键 {name}", draft.table.label()),
                };
                self.foreign_key_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.foreign_key_dialog = Some(draft);
            }
        }
    }

    fn execute_foreign_key_drop(&mut self, pending: PendingForeignKeyDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = match drop_foreign_key_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.table.name,
            &pending.name,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                self.status = format!("删除外键失败：{error}");
                return;
            }
        };
        match self.run_admin_sql(pending.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(pending.connection_id);
                self.status = format!(
                    "已删除外键 {}（{}）",
                    pending.name,
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除外键失败：{error}");
            }
        }
    }

    fn execute_trigger_drop(&mut self, pending: PendingTriggerDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = drop_trigger_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.name,
        );
        match self.run_admin_sql(pending.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(pending.connection_id);
                self.status = format!(
                    "已删除触发器 {}（{}）",
                    pending.name,
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除触发器失败：{error}");
            }
        }
    }

    fn open_trigger_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.trigger_dialog = Some(TriggerDraft {
            connection_id,
            table,
            name: String::new(),
            timing: "AFTER".into(),
            event: "INSERT".into(),
            body: String::new(),
            error: None,
        });
    }

    fn create_trigger(&mut self, mut draft: TriggerDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match create_trigger_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            &draft.timing,
            &draft.event,
            &draft.body,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.trigger_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已在 {} 创建触发器 {}",
                    draft.table.label(),
                    draft.name.trim()
                );
                self.trigger_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.trigger_dialog = Some(draft);
            }
        }
    }

    fn open_check_dialog(&mut self, connection_id: u64, table: TableRef) {
        self.check_dialog = Some(CheckDraft {
            connection_id,
            table,
            name: String::new(),
            expression: String::new(),
            error: None,
        });
    }

    fn add_check(&mut self, mut draft: CheckDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match add_check_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            draft.expression.trim(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.check_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已在 {} 创建 CHECK 约束 {}",
                    draft.table.label(),
                    draft.name.trim()
                );
                self.check_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.check_dialog = Some(draft);
            }
        }
    }

    fn execute_check_drop(&mut self, pending: PendingCheckDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = match drop_check_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.table.name,
            &pending.name,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                self.status = format!("删除 CHECK 约束失败：{error}");
                return;
            }
        };
        match self.run_admin_sql(pending.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(pending.connection_id);
                self.status = format!(
                    "已删除 CHECK 约束 {}（{}）",
                    pending.name,
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除 CHECK 约束失败：{error}");
            }
        }
    }

    fn open_view_dialog(&mut self, connection_id: u64, database: Option<String>) {
        let schema = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.current_schema.clone());
        self.view_dialog = Some(ViewDraft {
            connection_id,
            database,
            schema,
            name: String::new(),
            query: "SELECT *\nFROM ".into(),
            error: None,
        });
    }

    fn open_view_edit_dialog(&mut self, connection_id: u64, table: TableRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let definition = match self.load_view_definition(&profile, &table) {
            Ok(definition) => definition,
            Err(error) => {
                self.status = format!("读取视图定义失败：{error}");
                return;
            }
        };
        let Some(definition) = view_select_body(&definition) else {
            self.status = "无法从视图定义中解析出 SELECT 语句".into();
            return;
        };
        self.view_edit_dialog = Some(ViewEditDraft {
            connection_id,
            table,
            definition,
            error: None,
        });
    }

    fn load_view_definition(
        &self,
        profile: &ConnectionProfile,
        table: &TableRef,
    ) -> Result<String, String> {
        let definition = match profile.kind {
            ConnectionKind::Sqlite => {
                let session = SqliteSession::open(&profile.target)
                    .map_err(|error| error.to_string())?;
                let escaped = table.name.replace('\'', "''");
                session
                    .execute(
                        &format!(
                            "SELECT sql FROM sqlite_schema \
                             WHERE type = 'view' AND name = '{escaped}' LIMIT 1"
                        ),
                        10,
                    )
                    .map_err(|error| error.to_string())?
                    .rows
                    .first()
                    .and_then(|row| row.first())
                    .map(|value| value.display())
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&profile.id).cloned()
                else {
                    return Err("该 MySQL 连接缺少密码，请重新编辑连接".into());
                };
                let sql = format!(
                    "SHOW CREATE VIEW {}",
                    quote_qualified_table(
                        profile.kind,
                        table.database.as_deref(),
                        None,
                        &table.name
                    )
                );
                let result = MysqlSession::connect(config)
                    .and_then(|session| session.execute(&sql, 10))
                    .map_err(|error| error.to_string())?;
                result
                    .rows
                    .first()
                    .and_then(|row| row.get(1))
                    .map(|value| value.display())
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&profile.id).cloned()
                else {
                    return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                };
                if table.database.is_some() {
                    config.database = table.database.clone();
                }
                let object = quote_qualified_table(
                    profile.kind,
                    None,
                    table.schema.as_deref(),
                    &table.name,
                );
                let result = MssqlSession::connect(config)
                    .and_then(|session| {
                        session.execute_params(
                            "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                            &[DbValue::Text(object)],
                        )
                    })
                    .map_err(|error| error.to_string())?;
                result
                    .rows
                    .first()
                    .and_then(|row| row.first())
                    .map(|value| value.display())
            }
        };
        definition
            .filter(|definition| !definition.trim().is_empty())
            .ok_or_else(|| "没有读取到视图定义".to_string())
    }

    fn update_view(&mut self, mut draft: ViewEditDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match update_view_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.definition,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.view_edit_dialog = Some(draft);
                return;
            }
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                let session = match SqliteSession::open(&profile.target) {
                    Ok(session) => session,
                    Err(error) => {
                        draft.error = Some(error.to_string());
                        self.view_edit_dialog = Some(draft);
                        return;
                    }
                };
                session
                    .with_connection(|connection| {
                        let transaction = connection.unchecked_transaction()?;
                        transaction.execute_batch(&sql)?;
                        transaction.commit()?;
                        Ok(())
                    })
                    .map_err(|error| error.to_string())
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.view_edit_dialog = Some(draft);
                    return;
                };
                MysqlSession::connect(config)
                    .and_then(|session| session.execute(&sql, 10))
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.view_edit_dialog = Some(draft);
                    return;
                };
                if draft.table.database.is_some() {
                    config.database = draft.table.database.clone();
                }
                MssqlSession::connect(config)
                    .and_then(|session| session.execute(&sql, 10))
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
        };
        match result {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!("已更新视图 {}", draft.table.label());
                self.view_edit_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.view_edit_dialog = Some(draft);
            }
        }
    }

    fn create_view(&mut self, mut draft: ViewDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match create_view_sql(
            profile.kind,
            draft.database.as_deref(),
            draft.schema.as_deref(),
            draft.name.trim(),
            &draft.query,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.view_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!("已创建视图 {}", draft.name.trim());
                self.view_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.view_dialog = Some(draft);
            }
        }
    }

    fn open_table_comment_dialog(&mut self, connection_id: u64, table: TableRef) {
        let comment = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name))
            .and_then(|table| table.comment.clone())
            .unwrap_or_default();
        self.table_comment_dialog = Some(TableCommentDraft {
            connection_id,
            table,
            comment,
            error: None,
        });
    }

    fn apply_table_comment(&mut self, mut draft: TableCommentDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match table_comment_sql(
            profile.kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.comment,
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.table_comment_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!("已更新 {} 的注释", draft.table.label());
                self.table_comment_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.table_comment_dialog = Some(draft);
            }
        }
    }

    /// Runs one schema-changing statement on a fresh session for the profile.
    fn run_admin_sql(&mut self, connection_id: u64, sql: &str) -> Result<(), String> {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return Err("连接不存在".into());
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .and_then(|session| session.execute(sql, 10)),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    return Err("该 MySQL 连接缺少密码，请重新编辑连接".into());
                };
                MysqlSession::connect(config).and_then(|session| session.execute(sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                };
                MssqlSession::connect(config).and_then(|session| session.execute(sql, 10))
            }
        };
        result.map(|_| ()).map_err(|error| error.to_string())
    }

    fn save_insert(&mut self, draft: InsertDraft) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == draft.tab_id) else {
            return;
        };
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        let kind = self.tabs[index].kind;
        let table = quote_qualified_table(
            kind,
            draft.database.as_deref(),
            draft.schema.as_deref(),
            &draft.table,
        );

        let fields = draft
            .fields
            .iter()
            .filter(|field| {
                !(kind != ConnectionKind::Sqlite
                    && field.value.trim().is_empty()
                    && field.default_value.is_some())
            })
            .collect::<Vec<_>>();
        let result = if fields.is_empty() {
            let sql = match kind {
                ConnectionKind::Mysql => format!("INSERT INTO {table} () VALUES ()"),
                _ => format!("INSERT INTO {table} DEFAULT VALUES"),
            };
            session.execute(&sql, 1)
        } else {
            let columns = fields
                .iter()
                .map(|field| quote_identifier_for(kind, &field.name))
                .collect::<Vec<_>>()
                .join(", ");
            let placeholders = vec!["?"; fields.len()].join(", ");
            let sql = format!("INSERT INTO {table} ({columns}) VALUES ({placeholders})");
            let params = fields
                .iter()
                .map(|field| insert_value(&field.value, &field.data_type, field.not_null))
                .collect::<Vec<_>>();
            session.execute_params(&sql, &params)
        };

        match result {
            Ok(result) => {
                let affected = result.affected_rows.unwrap_or(0);
                self.status = format!("已插入 {affected} 行");
                self.tabs[index].error = None;
                self.run_table_query(index);
            }
            Err(error) => {
                self.tabs[index].error = Some(format!("插入失败：{error}"));
            }
        }
    }

    fn request_delete(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let Some(table) = &tab.table else {
            return;
        };
        let selected = tab.selected_result;
        let Some(grid) = tab.results.get_mut(selected) else {
            return;
        };
        let keys = grid.selected_primary_keys();
        if keys.is_empty() {
            return;
        }
        self.pending_delete = Some(PendingDelete {
            tab_id: tab.id,
            database: table.database.clone(),
            schema: table.schema.clone(),
            table: table.table.clone(),
            keys,
        });
    }

    fn execute_delete(&mut self, pending: PendingDelete) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == pending.tab_id) else {
            return;
        };
        let kind = self.tabs[index].kind;
        let statements: Vec<ParamStatement> = pending
            .keys
            .iter()
            .map(|keys| {
                let clauses = keys
                    .iter()
                    .map(|(column, _)| format!("{} = ?", quote_identifier_for(kind, column)))
                    .collect::<Vec<_>>()
                    .join(" AND ");
                let sql = format!(
                    "DELETE FROM {} WHERE {clauses}",
                    quote_qualified_table(
                        kind,
                        pending.database.as_deref(),
                        pending.schema.as_deref(),
                        &pending.table
                    )
                );
                let params = keys
                    .iter()
                    .map(|(_, value)| value.clone())
                    .collect::<Vec<_>>();
                ParamStatement::expect_one(sql, params)
            })
            .collect();
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };

        match session.execute_params_batch(&statements) {
            Ok(deleted) => {
                self.status = format!("已删除 {deleted} 行（单事务）");
                self.tabs[index].error = None;
                self.run_table_query(index);
            }
            Err(DbError::Conflict(_)) => {
                self.tabs[index].error =
                    Some("部分行已不存在（可能已被其他会话删除），本次删除已回滚".into());
            }
            Err(error) => {
                self.tabs[index].error = Some(format!("删除失败（已回滚）：{error}"));
            }
        }
    }

    fn execute_drop(&mut self, pending: PendingDrop) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let kind = if pending.is_view { "VIEW" } else { "TABLE" };
        let sql = format!(
            "DROP {kind} IF EXISTS {}",
            quote_table_ref(profile.kind, &pending.table)
        );
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                SqliteSession::open(&profile.target).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
        };
        match result {
            Ok(_) => {
                self.refresh_metadata(pending.connection_id);
                self.close_tabs_for_object(pending.connection_id, &pending.table);
                self.status = format!(
                    "已删除{} {}",
                    if pending.is_view { "视图" } else { "表" },
                    pending.table.label()
                );
            }
            Err(error) => {
                self.status = format!("删除失败：{error}");
            }
        }
    }

    fn execute_truncate(&mut self, pending: PendingTruncate) {
        let Some(profile) = self.connections.get(pending.connection_id).cloned() else {
            return;
        };
        let sql = truncate_table_sql(
            profile.kind,
            pending.table.database.as_deref(),
            pending.table.schema.as_deref(),
            &pending.table.name,
        );
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                SqliteSession::open(&profile.target).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&pending.connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MssqlSession::connect(config).and_then(|session| session.execute(&sql, 10))
            }
        };
        match result {
            Ok(_) => {
                let reload = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| {
                        tab.connection_id == pending.connection_id
                            && tab.table.as_ref().is_some_and(|table| {
                                table.table.eq_ignore_ascii_case(&pending.table.name)
                                    && table.database.as_deref()
                                        == pending.table.database.as_deref()
                            })
                    })
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                for index in reload {
                    self.run_table_query(index);
                }
                self.status = format!("已清空表 {}", pending.table.label());
            }
            Err(error) => {
                self.status = format!("清空表失败：{error}");
            }
        }
    }

    fn close_tabs_for_object(&mut self, connection_id: u64, table: &TableRef) {
        let mut index = self.tabs.len();
        while index > 0 {
            index -= 1;
            let matches = self.tabs.get(index).is_some_and(|tab| {
                tab.connection_id == connection_id
                    && tab.table.as_ref().is_some_and(|candidate| {
                        candidate.table.eq_ignore_ascii_case(&table.name)
                            && candidate.database.as_deref() == table.database.as_deref()
                    })
            });
            if matches {
                self.close_tab(index);
            }
        }
    }

    fn create_tab_with_sql(
        &mut self,
        connection_id: u64,
        sql: String,
        auto_run: bool,
    ) -> Option<usize> {
        let index = self.create_tab(connection_id)?;
        if let Some(tab) = self.tabs.get_mut(index) {
            let _ = tab.editor.set_text(None, &sql, "table");
        }
        if auto_run {
            self.start_run(index);
        }
        Some(index)
    }

    fn new_query(&mut self) {
        let connection_id = self
            .active_tab
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.connection_id)
            .or_else(|| self.connections.list().first().map(|profile| profile.id));
        if let Some(id) = connection_id {
            self.create_tab(id);
        } else {
            self.status = "请先打开一个数据库".into();
        }
    }

    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if let Some(job) = self.tabs[index].job.take() {
            job.cancel();
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active_tab = None;
        } else if let Some(active) = self.active_tab {
            self.active_tab = Some(if index < active {
                active - 1
            } else {
                index.min(self.tabs.len() - 1)
            });
        }
    }

    fn close_other_tabs(&mut self, keep: usize) {
        if keep >= self.tabs.len() {
            return;
        }
        let keep_id = self.tabs[keep].id;
        let mut index = self.tabs.len();
        while index > 0 {
            index -= 1;
            if index != keep {
                self.close_tab(index);
            }
        }
        if let Some(position) = self.tabs.iter().position(|tab| tab.id == keep_id) {
            self.active_tab = Some(position);
        }
    }

    fn close_tabs_to_right(&mut self, keep_up_to: usize) {
        if keep_up_to + 1 >= self.tabs.len() {
            return;
        }
        let mut index = self.tabs.len();
        while index > keep_up_to + 1 {
            index -= 1;
            self.close_tab(index);
        }
    }

    fn close_all_tabs(&mut self) {
        while let Some(index) = self.tabs.len().checked_sub(1) {
            self.close_tab(index);
        }
    }

    fn duplicate_tab(&mut self, index: usize) {
        let Some(source) = self.tabs.get(index) else {
            return;
        };
        if source.table.is_some() {
            self.status = "表数据标签不能复制".into();
            return;
        }
        if source.table_design.is_some() {
            self.status = "表设计标签不能复制".into();
            return;
        }
        let connection_id = source.connection_id;
        let sql = source.editor.text();
        let title = source.title.clone();
        if let Some(new_index) = self.create_tab(connection_id) {
            if let Some(tab) = self.tabs.get_mut(new_index) {
                tab.editor.load(&sql);
                tab.title = title;
                tab.summary = "已复制标签".into();
                tab.results.clear();
                tab.error = None;
                tab.result_pane = ResultPane::Results;
                tab.result_heights.clear();
                tab.result_top_baseline = None;
                tab.failed_statement = None;
            }
            self.active_tab = Some(new_index);
            self.results_pane_height = 0.0;
        }
    }

    fn remove_connection(&mut self, id: u64) {
        let Some(profile) = self.connections.remove(id) else {
            return;
        };
        let tab_count = self
            .tabs
            .iter()
            .filter(|tab| tab.connection_id == id)
            .count();
        self.metadata.remove(&id);
        self.server_configs.remove(&id);
        self.tree_states.remove(&id);
        self.tree_jobs.retain(|job| job.connection_id != id);
        if self.browse_connection_id == Some(id) {
            self.browse_connection_id = None;
        }
        if self.pending_connection_collapse.is_some_and(|(pending, _)| pending == id) {
            self.pending_connection_collapse = None;
        }
        self.save_connections();
        if tab_count > 0 {
            self.status = format!(
                "连接「{}」已删除；{tab_count} 个标签保留原会话，关闭后不可重连。",
                profile.name
            );
        } else {
            self.status = format!("连接「{}」已删除", profile.name);
        }
    }

    fn refresh_metadata(&mut self, id: u64) {
        self.refresh_metadata_with_system(id, self.settings.show_system_objects);
    }

    /// Reloads one connection's metadata, choosing whether system databases
    /// and objects are included. The object search window can ask for them
    /// independently of the object tree's "显示系统对象" setting.
    fn refresh_metadata_with_system(&mut self, id: u64, include_system: bool) {
        let Some(profile) = self.connections.get(id) else {
            return;
        };
        let kind = profile.kind;
        let name = profile.name.clone();
        let target = profile.target.clone();
        match kind {
            ConnectionKind::Sqlite => {
                self.metadata.insert(id, Metadata::load(&target));
                self.status = format!("已刷新 {name}");
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) = self.server_configs.get(&id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                match MysqlSession::connect(config) {
                    Ok(session) => {
                        self.metadata.insert(
                            id,
                            Metadata::load_mysql(&session, include_system),
                        );
                        self.status = format!("已刷新 {name}");
                    }
                    Err(error) => self.status = format!("刷新失败：{error}"),
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) = self.server_configs.get(&id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                match MssqlSession::connect(config) {
                    Ok(session) => {
                        self.metadata.insert(
                            id,
                            Metadata::load_mssql(&session, include_system),
                        );
                        self.status = format!("已刷新 {name}");
                    }
                    Err(error) => self.status = format!("刷新失败：{error}"),
                }
            }
        }
        self.sync_completion_catalogs();
    }

    fn move_to_group(&mut self, connection_id: u64, group: Option<String>) {
        let group = group.filter(|group| !group.is_empty());
        let Some(profile) = self.connections.get_mut(connection_id) else {
            return;
        };
        if profile.group == group {
            return;
        }
        profile.group = group.clone();
        self.save_connections();
        self.status = match group {
            Some(name) => format!("已移动到分组 {name}"),
            None => "已移出分组".into(),
        };
    }

    fn export_connections_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name("dbcraft-connections.json")
            .add_filter("JSON", &["json"])
            .set_title("导出连接配置")
            .save_file()
        else {
            return;
        };
        let json = match self.connections.export_json() {
            Ok(json) => json,
            Err(error) => {
                self.status = format!("导出连接失败：{error}");
                return;
            }
        };
        match std::fs::write(&path, json) {
            Ok(()) => self.status = format!("已导出连接配置 {}", path.display()),
            Err(error) => self.status = format!("导出连接失败：{error}"),
        }
    }

    fn import_connections_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .set_title("导入连接配置")
            .pick_file()
        else {
            return;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                self.status = format!("读取连接配置失败：{error}");
                return;
            }
        };
        match self.connections.import_json(&text) {
            Ok(summary) => {
                self.save_connections();
                self.load_all_metadata();
                self.status = format!(
                    "已导入 {} 个连接，跳过 {} 个重复连接",
                    summary.added, summary.skipped
                );
            }
            Err(error) => self.status = format!("导入连接配置失败：{error}"),
        }
    }

    fn start_or_cancel(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs[index].job.is_some() {
            if let Some(job) = &self.tabs[index].job {
                job.cancel();
            }
            self.tabs[index].summary = "正在取消…".into();
            return;
        }
        if self.tabs[index].table.is_some() {
            self.run_table_query(index);
            return;
        }
        // F5 / 工具栏执行与参考应用一致：有选区只执行选区，无选区执行整段 SQL。
        let selected = {
            let tab = &self.tabs[index];
            let selection = tab.editor.selection();
            if selection.is_empty() {
                String::new()
            } else {
                tab.editor.selected_text().trim().to_string()
            }
        };
        if selected.is_empty() {
            self.start_run(index);
        } else {
            self.start_run_sql(index, selected);
        }
    }

    fn start_run(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs[index].table.is_some() {
            self.run_table_query(index);
            return;
        }
        let sql = self.tabs[index].editor.text();
        self.start_run_sql(index, sql);
    }

    /// Opens the DDL of the table/view/routine under the caret in a new tab.
    fn goto_definition(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let connection_id = tab.connection_id;
        let kind = tab.kind;
        let selection = tab.editor.selection();
        let text = tab.editor.text();
        let Some((parts, hint)) = definition_target_at(&text, selection.head) else {
            self.status = "光标不在对象名上".into();
            return;
        };
        let label = parts.join(".");

        let target = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| find_definition(metadata, kind, &parts, hint));

        match target {
            Some(DefinitionTarget::Table(table)) => {
                self.ddl_view = None;
                self.show_ddl(connection_id, &table);
                self.open_ddl_tab(connection_id, format!("定义 · {}", table.name));
            }
            Some(DefinitionTarget::Routine(routine)) => {
                self.ddl_view = None;
                self.show_routine_sql(connection_id, &routine);
                self.open_ddl_tab(connection_id, format!("定义 · {}", routine.name));
            }
            None => self.status = format!("没有找到「{label}」的定义"),
        }
    }

    fn start_run_at_cursor(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs[index].table.is_some() {
            self.run_table_query(index);
            return;
        }
        let sql = {
            let tab = &self.tabs[index];
            let selection = tab.editor.selection();
            let selected = if selection.is_empty() {
                String::new()
            } else {
                tab.editor.selected_text().trim().to_string()
            };
            if !selected.is_empty() {
                selected
            } else {
                let text = tab.editor.text();
                let cursor = cursor_char_offset(&text, selection.head.line, selection.head.col);
                statement_at(&text, tab.dialect, cursor).unwrap_or(text)
            }
        };
        self.start_run_sql(index, sql);
    }

    fn start_run_sql(&mut self, index: usize, sql: String) {
        if index >= self.tabs.len() || self.tabs[index].job.is_some() {
            return;
        }
        if sql.trim().is_empty() {
            self.tabs[index].error = Some("SQL 为空".into());
            return;
        }

        let dialect = self.tabs[index].dialect;
        let mut warnings = Vec::new();
        for statement in split_statements(&sql, dialect) {
            for issue in check_statement(&statement, dialect) {
                if !warnings.contains(&issue.message) {
                    warnings.push(issue.message);
                }
            }
        }

        if warnings.is_empty() {
            self.begin_run(index, sql);
        } else {
            self.pending_run = Some(PendingRun {
                tab_id: self.tabs[index].id,
                sql,
                warnings,
            });
        }
    }

    fn begin_run(&mut self, index: usize, sql: String) {
        self.begin_run_inner(index, sql, None);
    }

    fn begin_run_with_params(&mut self, index: usize, sql: String, params: Vec<DbValue>) {
        self.begin_run_inner(index, sql, Some(params));
    }

    fn begin_run_inner(&mut self, index: usize, sql: String, params: Option<Vec<DbValue>>) {
        if self.tabs.get(index).is_none_or(|tab| tab.job.is_some()) {
            return;
        }
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let max_rows = self.settings.max_result_rows;
        let ctx = self.ctx.clone();
        let dialect = tab.dialect;
        let timeout = (self.settings.query_timeout_secs > 0)
            .then(|| Duration::from_secs(self.settings.query_timeout_secs));
        let job = match params {
            Some(params) => QueryJob::start_with_params(
                session, sql, params, max_rows, dialect, ctx, timeout,
            ),
            None => QueryJob::start(session, sql, max_rows, dialect, ctx, timeout),
        };
        tab.results.clear();
        tab.selected_result = 0;
        tab.result_pane = ResultPane::Results;
        tab.result_heights.clear();
        tab.result_top_baseline = None;
        tab.failed_statement = None;
        tab.results_hidden = false;
        tab.error = None;
        tab.summary = "执行中…".into();
        tab.current_sql.clear();
        tab.statement_total = 0;
        tab.job = Some(job);
    }

    fn begin_run_by_id(&mut self, tab_id: u64, sql: String) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == tab_id) {
            self.begin_run(index, sql);
        }
    }

    fn poll_jobs(&mut self, ctx: &egui::Context) {
        let mut history_events: Vec<(String, u64, bool, HistoryMeta)> = Vec::new();
        let mut use_events: Vec<(usize, u64, String)> = Vec::new();
        let mut any_running = false;

        for index in 0..self.tabs.len() {
            let Some(job) = self.tabs[index].job.take() else {
                continue;
            };
            let mut keep = true;
            let connection_id = self.tabs[index].connection_id;
            let tab_kind = self.tabs[index].kind;
            let layout_key = self.tabs[index]
                .table
                .as_ref()
                .map(|table| grid_layout_key(connection_id, table));
            let saved_layout = layout_key
                .as_ref()
                .and_then(|key| self.settings.grid_layouts.get(key).cloned());
            let history_meta = HistoryMeta {
                connection_id: Some(connection_id),
                connection_name: self
                    .connections
                    .get(connection_id)
                    .map(|profile| profile.name.clone())
                    .unwrap_or_default(),
                dialect: tab_kind.label().to_string(),
                database_name: self
                    .metadata
                    .get(&connection_id)
                    .and_then(|metadata| metadata.current_database.clone()),
                source: if self.tabs[index].table.is_some() {
                    "表数据".into()
                } else {
                    "编辑器".into()
                },
            };
            let mut use_candidate: Option<(usize, String)> = None;
            let mut applied_use: Option<String> = None;
            {
                let tab = &mut self.tabs[index];
                while let Ok(event) = job.receiver.try_recv() {
                    match event {
                        QueryEvent::Statement {
                            index: statement,
                            total,
                            sql,
                        } => {
                            if tab_kind != ConnectionKind::Sqlite
                                && let Some(database) = parse_use_database(&sql)
                            {
                                use_candidate = Some((statement, database));
                            }
                            tab.current_sql = sql;
                            tab.statement_total = total;
                            tab.summary = format!("执行第 {}/{} 条…", statement + 1, total);
                        }
                        QueryEvent::Result {
                            index: statement,
                            results,
                        } => {
                            if use_candidate
                                .as_ref()
                                .is_some_and(|(index, _)| *index == statement)
                            {
                                applied_use = use_candidate.take().map(|(_, database)| database);
                            }
                            let duration = results
                                .iter()
                                .map(|result| result.elapsed.as_millis() as u64)
                                .max()
                                .unwrap_or(0);
                            for result in results {
                                let mut grid = ResultGrid::default();
                                if let Some(table) = &tab.table
                                    && supports_inline_edit(table.kind)
                                    && !table.read_only
                                {
                                    grid.set_editable(
                                        table.table.clone(),
                                        table.pk_columns.clone(),
                                        table.kind,
                                        table.database.clone(),
                                        table.schema.clone(),
                                    );
                                    grid.set_editing(table.editing);
                                }
                                grid.set_result(&result);
                                grid.set_statement(tab.current_sql.clone());
                                if let Some(table) = &tab.table {
                                    if let Some(key) = &layout_key {
                                        grid.set_layout_key(Some(key.clone()));
                                        if let Some(layout) = &saved_layout {
                                            grid.apply_layout(layout);
                                        }
                                        grid.set_required_columns(
                                            table
                                                .columns
                                                .iter()
                                                .filter(|column| {
                                                    column.not_null && !column.auto_increment
                                                })
                                                .map(|column| column.name.clone())
                                                .collect(),
                                        );
                                    }
                                    if let Some(rowid) = &table.rowid {
                                        grid.hide_column(rowid);
                                    }
                                    grid.set_server_sort(&table.sort);
                                }
                                tab.results.push(grid);
                            }
                            tab.selected_result = tab.results.len().saturating_sub(1);
                            tab.summary = format!(
                                "第 {}/{} 条完成",
                                statement + 1,
                                tab.statement_total.max(1)
                            );
                            history_events.push((tab.current_sql.clone(), duration, true, history_meta.clone()));
                        }
                        QueryEvent::Error {
                            index: statement,
                            message,
                            cancelled,
                        } => {
                            if use_candidate
                                .as_ref()
                                .is_some_and(|(index, _)| *index == statement)
                            {
                                use_candidate = None;
                            }
                            tab.failed_statement = Some(QueryFailure {
                                sql: tab.current_sql.clone(),
                                message: message.clone(),
                                cancelled,
                                timed_out: message.contains("超时"),
                            });
                            tab.error = Some(message.clone());
                            tab.summary = if cancelled {
                                "已取消".into()
                            } else {
                                format!(
                                    "失败（第 {}/{} 条）",
                                    statement + 1,
                                    tab.statement_total.max(1)
                                )
                            };
                            history_events.push((tab.current_sql.clone(), 0, false, history_meta.clone()));
                        }
                        QueryEvent::Finished {
                            elapsed_ms,
                            cancelled,
                        } => {
                            tab.last_run_ms = elapsed_ms;
                            if cancelled {
                                tab.summary = "已取消".into();
                            } else if tab.error.is_none() {
                                tab.summary = format!("完成 / {elapsed_ms:.1} ms");
                                if let Some(database) = applied_use.take() {
                                    use_events.push((index, connection_id, database));
                                }
                            }
                            keep = false;
                        }
                    }
                }
            }

            if keep {
                self.tabs[index].job = Some(job);
                any_running = true;
            }
        }

        if !history_events.is_empty() && self.settings.history_enabled {
            let dedupe = self.settings.history_dedupe;
            for (sql, duration_ms, success, meta) in history_events {
                if sql.trim().is_empty() {
                    continue;
                }
                self.history
                    .add_record_with_dedupe(sql, duration_ms, success, meta, dedupe);
            }
            self.history.trim_to(self.settings.history_limit);
            self.save_history();
        }

        for (tab_index, connection_id, database) in use_events {
            if let Some(tab) = self.tabs.get_mut(tab_index) {
                tab.completion_database = Some(database.clone());
            }
            self.apply_current_database(connection_id, database);
        }

        if any_running {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn switch_tab_database(&mut self, index: usize, database: String) {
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

    fn apply_current_database(&mut self, connection_id: u64, database: String) {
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

    fn open_export_dialog(&mut self, connection_id: u64, database: Option<String>) {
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

    fn export_database_sql(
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

    fn resolve_data_export_tables(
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

    fn export_database_data(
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

    fn start_database_export(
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

    fn poll_export(&mut self) {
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

    fn poll_update(&mut self) {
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

    fn start_update_check(&mut self, manual: bool) {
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

    fn start_update_download(&mut self) {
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

    fn install_downloaded_update(&mut self, ctx: &egui::Context) {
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

    fn show_update_window(&mut self, ctx: &egui::Context) {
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

    fn show_tabs(&mut self, ui: &mut egui::Ui) {
        #[derive(Clone, Copy)]
        enum TabMenuAction {
            Close(usize),
            CloseOthers(usize),
            CloseRight(usize),
            CloseAll,
            Duplicate(usize),
            Rename(usize),
            Cancel(usize),
        }

        let mut activate = None;
        let mut close = None;
        let mut new_tab = false;
        let mut rename_tab = None;
        let mut menu_action: Option<TabMenuAction> = None;
        let tokens = Tokens::of(ui.ctx());
        let dark = self.dark;
        let faint = faint_color(dark);
        let active = self.active_tab;
        let tab_count = self.tabs.len();

        egui::Frame::new()
            .fill(tokens.surface.panel)
            .inner_margin(egui::Margin {
                left: 8,
                right: 8,
                top: 4,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::horizontal()
                    .id_salt("query-tabs")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(3.0, 0.0);
                            for (index, tab) in self.tabs.iter().enumerate() {
                                let selected = active == Some(index);
                                let title = tab_title(tab);
                                let running = tab.job.is_some();
                                let failed = tab.error.is_some();
                                let dirty = (tab.file_path.is_some() && tab.editor.is_dirty())
                                    || tab
                                        .results
                                        .iter()
                                        .any(|grid| grid.pending_edits() > 0);
                                let is_table = tab.table.is_some()
                                    || tab.table_design.is_some();
                                let tab_id = tab.id;
                                let tab_name = tab.title.clone();
                                let font = egui::FontId::new(
                                    12.0,
                                    egui::FontFamily::Proportional,
                                );
                                let text_color = if selected {
                                    tokens.text.default
                                } else {
                                    tokens.text.muted
                                };
                                let galley = ui
                                    .painter()
                                    .layout_no_wrap(title, font, text_color);
                                let width = galley.size().x + 55.0;
                                let (rect, response) = ui.allocate_exact_size(
                                    egui::vec2(width, 30.0),
                                    egui::Sense::click(),
                                );
                                let hovered = response.hovered();
                                let close_rect = egui::Rect::from_center_size(
                                    egui::pos2(rect.right() - 4.0 - 8.5, rect.center().y),
                                    egui::vec2(17.0, 17.0),
                                );
                                let close_response = ui.interact(
                                    close_rect,
                                    ui.scope_id().with(("tab-close", tab.id)),
                                    egui::Sense::click(),
                                );
                                let close_hovered = close_response.hovered();
                                let painter = ui.painter();
                                if selected {
                                    painter.rect_filled(
                                        rect,
                                        egui::CornerRadius {
                                            nw: 7,
                                            ne: 7,
                                            sw: 0,
                                            se: 0,
                                        },
                                        tokens.surface.raised,
                                    );
                                    painter.rect_filled(
                                        egui::Rect::from_min_size(
                                            egui::pos2(rect.left() + 8.0, rect.top()),
                                            egui::vec2(rect.width() - 16.0, 2.0),
                                        ),
                                        egui::CornerRadius::same(1),
                                        tokens.accent.default,
                                    );
                                } else if hovered {
                                    painter.rect_filled(
                                        rect,
                                        egui::CornerRadius {
                                            nw: 7,
                                            ne: 7,
                                            sw: 0,
                                            se: 0,
                                        },
                                        mix_color(
                                            tokens.surface.panel,
                                            tokens.surface.raised,
                                            0.5,
                                        ),
                                    );
                                }
                                // Dialect colour bar (SQLite blue / MySQL amber / MSSQL purple).
                                let bar = egui::Rect::from_center_size(
                                    egui::pos2(rect.left() + 9.5, rect.center().y),
                                    egui::vec2(3.0, 14.0),
                                );
                                painter.rect_filled(
                                    bar,
                                    1.5,
                                    dialect_color(tab.kind, dark),
                                );
                                // Tab session state dot: running / failed / connected.
                                let dot_center =
                                    egui::pos2(rect.left() + 20.0, rect.center().y);
                                if running {
                                    painter.circle_filled(dot_center, 3.0, tokens.accent.default);
                                } else if failed {
                                    painter.circle_filled(dot_center, 3.0, tokens.status.danger);
                                } else {
                                    painter.circle_filled(dot_center, 3.0, tokens.status.success);
                                }
                                painter.galley(
                                    egui::pos2(
                                        rect.left() + 29.0,
                                        rect.center().y - galley.size().y / 2.0,
                                    ),
                                    galley,
                                    text_color,
                                );
                                if close_hovered {
                                    painter.rect_filled(close_rect, 4.0, tokens.border.default);
                                }
                                if dirty && !close_hovered {
                                    painter.circle_filled(
                                        close_rect.center(),
                                        3.5,
                                        tokens.status.warning,
                                    );
                                } else {
                                    Icon::Close.paint(
                                        painter,
                                        close_rect,
                                        if close_hovered {
                                            tokens.text.default
                                        } else {
                                            faint
                                        },
                                    );
                                }
                                let close_clicked = close_response
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(if dirty {
                                        "关闭（有未保存的 SQL 或未提交修改）"
                                    } else {
                                        "关闭"
                                    })
                                    .clicked();
                                if close_clicked {
                                    close = Some(index);
                                } else {
                                    let response = response
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let menu_response = response.clone();
                                    menu_response.context_menu(|ui| {
                                        if ui.button("关闭").clicked() {
                                            menu_action = Some(TabMenuAction::Close(index));
                                            ui.close();
                                        }
                                        if ui
                                            .add_enabled(
                                                tab_count > 1,
                                                egui::Button::new("关闭其他"),
                                            )
                                            .clicked()
                                        {
                                            menu_action =
                                                Some(TabMenuAction::CloseOthers(index));
                                            ui.close();
                                        }
                                        if ui
                                            .add_enabled(
                                                index + 1 < tab_count,
                                                egui::Button::new("关闭右侧"),
                                            )
                                            .clicked()
                                        {
                                            menu_action =
                                                Some(TabMenuAction::CloseRight(index));
                                            ui.close();
                                        }
                                        if ui
                                            .button(
                                                egui::RichText::new("全部关闭").color(
                                                    mix_color(
                                                        tokens.status.danger,
                                                        tokens.text.strong,
                                                        0.25,
                                                    ),
                                                ),
                                            )
                                            .clicked()
                                        {
                                            menu_action = Some(TabMenuAction::CloseAll);
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui
                                            .add_enabled(
                                                !is_table,
                                                egui::Button::new("复制标签"),
                                            )
                                            .clicked()
                                        {
                                            menu_action =
                                                Some(TabMenuAction::Duplicate(index));
                                            ui.close();
                                        }
                                        if ui.button("重命名").clicked() {
                                            menu_action = Some(TabMenuAction::Rename(index));
                                            ui.close();
                                        }
                                        if running {
                                            ui.separator();
                                            if ui
                                                .button(
                                                    egui::RichText::new("取消查询").color(
                                                        mix_color(
                                                            tokens.status.danger,
                                                            tokens.text.strong,
                                                            0.25,
                                                        ),
                                                    ),
                                                )
                                                .clicked()
                                            {
                                                menu_action =
                                                    Some(TabMenuAction::Cancel(index));
                                                ui.close();
                                            }
                                        }
                                    });
                                    if response.clicked() {
                                        activate = Some(index);
                                    }
                                    if response.double_clicked() {
                                        rename_tab = Some(TabRenameDraft {
                                            tab_id,
                                            name: tab_name,
                                        });
                                    }
                                }
                            }
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(26.0, 26.0),
                                egui::Sense::click(),
                            );
                            let hovered = response.hovered();
                            let painter = ui.painter();
                            if hovered {
                                painter.rect_filled(rect, 6.0, tokens.border.default);
                            }
                            Icon::Plus.paint(
                                painter,
                                rect.shrink(4.0),
                                if hovered { tokens.text.default } else { tokens.text.muted },
                            );
                            if response
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("新建查询")
                                .clicked()
                            {
                                new_tab = true;
                            }
                        });
                    });
            });
        let (line, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().rect_filled(line, 0.0, tokens.border.default);

        if let Some(action) = menu_action {
            match action {
                TabMenuAction::Close(index) => self.close_tab(index),
                TabMenuAction::CloseOthers(index) => self.close_other_tabs(index),
                TabMenuAction::CloseRight(index) => self.close_tabs_to_right(index),
                TabMenuAction::CloseAll => self.close_all_tabs(),
                TabMenuAction::Duplicate(index) => self.duplicate_tab(index),
                TabMenuAction::Rename(index) => {
                    if let Some(tab) = self.tabs.get(index) {
                        self.tab_rename_dialog = Some(TabRenameDraft {
                            tab_id: tab.id,
                            name: tab.title.clone(),
                        });
                    }
                }
                TabMenuAction::Cancel(index) => {
                    if let Some(tab) = self.tabs.get_mut(index)
                        && let Some(job) = &tab.job
                    {
                        job.cancel();
                        tab.summary = "正在取消…".into();
                    }
                }
            }
        }
        if let Some(index) = activate {
            self.active_tab = Some(index);
        }
        if let Some(index) = close {
            self.close_tab(index);
        }
        if new_tab {
            self.new_query();
        }
        if let Some(draft) = rename_tab {
            self.tab_rename_dialog = Some(draft);
        }
    }

    fn show_tab_rename_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.tab_rename_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancelled = false;
        reference_window("重命名标签")
            .open(&mut open)
            .default_width(360.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut draft.name)
                        .desired_width(f32::INFINITY)
                        .hint_text("留空恢复默认名称"),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("保存").clicked() {
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });
        if save {
            if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == draft.tab_id) {
                let name = draft.name.trim();
                tab.title = if name.is_empty() {
                    format!("查询 {}", tab.id)
                } else {
                    name.to_string()
                };
            }
        } else if open && !cancelled {
            self.tab_rename_dialog = Some(draft);
        }
    }

    fn show_active_editor(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.active_tab else {
            ui.centered_and_justified(|ui| {
                ui.weak("打开数据库或新建查询开始工作");
            });
            return;
        };
        if index >= self.tabs.len() {
            self.active_tab = None;
            return;
        }

        let mut toggle_run = false;
        let mut toolbar_new_query = false;
        let mut toolbar_open_sql = false;
        let mut toolbar_save_sql = false;
        let mut toolbar_save_sql_as = false;
        let mut toolbar_open_recent: Option<PathBuf> = None;
        let recent_sql = self.settings.recent_sql_files.clone();
        let mut snippet_record: Option<String> = None;
        let mut reopen_after_snippet = false;
        let mut reload_table = false;
        let mut save_edits = false;
        let mut format = false;
        let mut build_plan = false;
        let mut actual_plan = false;
        let mut open_filter = false;
        let mut delete_rows = false;
        let mut run_current = false;
        let mut goto_definition = false;
        let mut tx_action: Option<MssqlTxAction> = None;
        let mut switch_db: Option<String> = None;
        let (database_choices, current_database, tab_read_only) = {
            let tab = &self.tabs[index];
            let read_only = self
                .connections
                .get(tab.connection_id)
                .is_some_and(|profile| profile.read_only);
            match self.metadata.get(&tab.connection_id) {
                Some(metadata) => (
                    metadata.databases.clone(),
                    metadata.current_database.clone(),
                    read_only,
                ),
                None => (Vec::new(), None, read_only),
            }
        };
        {
            let tab = &mut self.tabs[index];
            let running = tab.job.is_some();

            if let Some(table) = tab.table.as_mut() {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("表数据");
                    ui.weak(&table.table);
                    ui.separator();
                    if ui.button("刷新").clicked() {
                        reload_table = true;
                    }
                    if ui
                        .add_enabled(table.page > 0, egui::Button::new("上一页"))
                        .clicked()
                    {
                        table.page = table.page.saturating_sub(1);
                        reload_table = true;
                    }
                    if ui.button("下一页").clicked() {
                        table.page += 1;
                        reload_table = true;
                    }
                    ui.label(format!("第 {} 页", table.page + 1));
                    ui.separator();
                    ui.label("每页");
                    let current = table.page_size;
                    egui::ComboBox::from_id_salt(("page-size", tab.id))
                        .selected_text(current.to_string())
                        .show_ui(ui, |ui| {
                            for size in [50usize, 200, 500] {
                                if ui
                                    .selectable_value(&mut table.page_size, size, size.to_string())
                                    .clicked()
                                {
                                    table.page = 0;
                                    reload_table = true;
                                }
                            }
                        });
                    ui.separator();
                    ui.label("WHERE");
                    let response =
                        ui.add(egui::TextEdit::singleline(&mut table.filter).desired_width(160.0));
                    if response.lost_focus()
                        && ui.ctx().input(|input| input.key_pressed(egui::Key::Enter))
                    {
                        table.page = 0;
                        reload_table = true;
                    }
                    if ui.button("应用").clicked() {
                        table.page = 0;
                        reload_table = true;
                    }
                    ui.separator();
                    if ui
                        .button(format!("筛选 ({})", table.filters.len()))
                        .clicked()
                    {
                        open_filter = true;
                    }
                    if !table.filters.is_empty() && ui.small_button("清除筛选").clicked() {
                        table.filters.clear();
                        table.page = 0;
                        reload_table = true;
                    }
                    if !table.sort.is_empty() {
                        ui.separator();
                        let label = table
                            .sort
                            .iter()
                            .map(|spec| {
                                format!(
                                    "{} {}",
                                    spec.column,
                                    if spec.descending { "↓" } else { "↑" }
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        ui.weak(format!("排序：{label}"));
                        if ui.small_button("清除排序").clicked() {
                            table.sort.clear();
                            table.page = 0;
                            reload_table = true;
                        }
                    }
                });

                ui.horizontal_wrapped(|ui| {
                    let selected = tab.selected_result;
                    let has_result = tab
                        .results
                        .get(selected)
                        .is_some_and(ResultGrid::has_result);
                    let editable = tab
                        .results
                        .get(selected)
                        .is_some_and(ResultGrid::is_editable);
                    if editable {
                        let mut editing =
                            tab.results.get(selected).is_some_and(ResultGrid::editing);
                        if ui.checkbox(&mut editing, "编辑数据").changed() {
                            if let Some(grid) = tab.results.get_mut(selected) {
                                grid.set_editing(editing);
                            }
                            table.editing = editing;
                        }
                        let pending = tab
                            .results
                            .get(selected)
                            .map(ResultGrid::pending_edits)
                            .unwrap_or(0);
                        if ui
                            .add_enabled(
                                editing && pending > 0 && tab.job.is_none(),
                                egui::Button::new(format!("保存修改 ({pending})")),
                            )
                            .clicked()
                        {
                            save_edits = true;
                        }
                        if ui
                            .add_enabled(
                                editing && pending > 0 && tab.job.is_none(),
                                egui::Button::new("放弃修改"),
                            )
                            .clicked()
                        {
                            if let Some(grid) = tab.results.get_mut(selected) {
                                grid.clear_edits();
                            }
                            reload_table = true;
                        }
                        let (can_undo, can_redo) = tab
                            .results
                            .get(selected)
                            .map(|grid| (grid.undo_depth(), grid.redo_depth()))
                            .unwrap_or((0, 0));
                        if ui
                            .add_enabled(
                                editing && can_undo > 0,
                                egui::Button::new(format!("撤销 ({can_undo})")),
                            )
                            .on_hover_text("Ctrl+Z")
                            .clicked()
                            && let Some(grid) = tab.results.get_mut(selected)
                        {
                            grid.undo();
                        }
                        if ui
                            .add_enabled(
                                editing && can_redo > 0,
                                egui::Button::new(format!("重做 ({can_redo})")),
                            )
                            .on_hover_text("Ctrl+Y / Ctrl+Shift+Z")
                            .clicked()
                            && let Some(grid) = tab.results.get_mut(selected)
                        {
                            grid.redo();
                        }
                        if let Some(notice) = tab
                            .results
                            .get(selected)
                            .and_then(|grid| grid.action_notice())
                        {
                            ui.weak(notice);
                        }
                        if let Some(rowid) = &table.rowid {
                            ui.weak(format!("无主键：使用隐藏的 {rowid} 定位行"));
                        } else if !table.pk_columns.is_empty() {
                            ui.weak(format!("主键：{}", table.pk_columns.join(", ")));
                        }
                        let _ = ui
                            .add_enabled(false, egui::Button::new("新增行"))
                            .on_hover_text("新增行已禁用");
                        let selected_count = tab
                            .results
                            .get_mut(selected)
                            .map(ResultGrid::selected_row_count)
                            .unwrap_or(0);
                        if ui
                            .add_enabled(
                                selected_count > 0 && tab.job.is_none(),
                                egui::Button::new(format!("删除选中 ({selected_count})")),
                            )
                            .clicked()
                        {
                            delete_rows = true;
                        }
                    } else if has_result && !supports_inline_edit(table.kind) {
                        ui.weak(format!("{} 表数据目前为只读", table.kind.label()));
                    } else if has_result {
                        ui.weak("该表没有主键，暂不支持内联编辑");
                    }
                });
                ui.separator();
            }

            {
                let tokens = Tokens::of(ui.ctx());
                let (bar_rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 38.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(bar_rect, 0.0, tokens.surface.panel);
                ui.painter().hline(
                    bar_rect.x_range(),
                    bar_rect.bottom(),
                    egui::Stroke::new(1.0, tokens.border.default),
                );
                let inner_rect = bar_rect.shrink2(egui::vec2(10.0, 4.0));
                let mut bar = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner_rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                bar.set_clip_rect(ui.clip_rect().intersect(bar_rect));
                bar.spacing_mut().item_spacing.x = 8.0;
                let bar_ui = &mut bar;
                if pane_run_button(bar_ui, running, true, &tokens)
                    .on_hover_text(if running {
                        "取消当前查询（F5）"
                    } else {
                        "执行 SQL（F5 / Ctrl+Enter）"
                    })
                    .clicked()
                {
                    toggle_run = true;
                }
                let can_plan = matches!(
                    tab.dialect,
                    Dialect::Sqlite | Dialect::MySql | Dialect::MsSql
                );
                let actual_block_reason =
                    actual_plan_unavailable_reason(tab.kind, tab_read_only);
                let can_actual_plan = actual_block_reason.is_none();
                let plan_response = pane_plan_button(
                    bar_ui,
                    tab.plan_actual,
                    !running && can_plan,
                    &tokens,
                );
                let plan_response = if can_plan {
                    plan_response.on_hover_text("查看执行计划（估计 / 实际）")
                } else {
                    plan_response.on_disabled_hover_text("执行计划目前支持 SQLite / MySQL / MSSQL")
                };
                egui::Popup::menu(&plan_response).show(|ui| {
                    if ui.button("估计执行计划（不执行）").clicked() {
                        build_plan = true;
                        ui.close();
                    }
                    let actual_label = if let Some(reason) = actual_block_reason {
                        if tab.kind == ConnectionKind::Sqlite {
                            "实际执行计划（SQLite 不支持）"
                        } else {
                            let _ = reason;
                            "实际执行计划（只读连接不支持）"
                        }
                    } else {
                        "实际执行计划（会执行 SELECT）"
                    };
                    if ui
                        .add_enabled(can_actual_plan, egui::Button::new(actual_label))
                        .on_disabled_hover_text(
                            actual_block_reason.unwrap_or("当前连接不支持实际执行计划"),
                        )
                        .clicked()
                    {
                        actual_plan = true;
                        ui.close();
                    }
                });
                if tab.kind != ConnectionKind::Sqlite && tab.table.is_none() {
                    let selected = current_database
                        .clone()
                        .or_else(|| database_choices.first().cloned())
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt(("tab-database", tab.id))
                        .selected_text(egui::RichText::new(selected).size(11.0))
                        .width(122.0)
                        .show_ui(bar_ui, |ui| {
                            for database in &database_choices {
                                let is_current = current_database.as_deref()
                                    == Some(database.as_str());
                                if ui.selectable_label(is_current, database).clicked()
                                    && !is_current
                                {
                                    switch_db = Some(database.clone());
                                    ui.close();
                                }
                            }
                        });
                }
                if pane_button(bar_ui, "新建查询", PaneButtonKind::Default, true, &tokens)
                    .on_hover_text("新建查询")
                    .clicked()
                {
                    toolbar_new_query = true;
                }
                if pane_button(bar_ui, "打开 SQL", PaneButtonKind::Default, true, &tokens)
                    .on_hover_text("打开 SQL 文件")
                    .clicked()
                {
                    toolbar_open_sql = true;
                }
                if pane_button(bar_ui, "保存 SQL", PaneButtonKind::Default, true, &tokens)
                    .on_hover_text("保存 SQL 文件（Ctrl+S）")
                    .clicked()
                {
                    toolbar_save_sql = true;
                }
                if pane_button(bar_ui, "另存为", PaneButtonKind::Default, true, &tokens)
                    .on_hover_text("另存为 SQL 文件")
                    .clicked()
                {
                    toolbar_save_sql_as = true;
                }
                if !recent_sql.is_empty() {
                    egui::ComboBox::from_id_salt(("recent-sql-files", tab.id))
                        .selected_text(egui::RichText::new("最近文件…").size(11.0))
                        .width(96.0)
                        .show_ui(bar_ui, |ui| {
                            for path in &recent_sql {
                                if ui
                                    .button(file_label(Path::new(path)))
                                    .on_hover_text(path)
                                    .clicked()
                                {
                                    toolbar_open_recent = Some(PathBuf::from(path));
                                    ui.close();
                                }
                            }
                        });
                }
                if pane_button(bar_ui, "格式化", PaneButtonKind::Default, !running, &tokens)
                    .on_hover_text("格式化 SQL（有选区只格式化选区；Shift+Alt+F）")
                    .clicked()
                {
                    format = true;
                }
                if tab.kind == ConnectionKind::Mssql {
                    if tab.in_transaction {
                        compact_badge(
                            bar_ui,
                            "事务中",
                            tokens.status.warning,
                            &tokens,
                        );
                        if pane_button(
                            bar_ui,
                            "提交",
                            PaneButtonKind::Default,
                            !running,
                            &tokens,
                        )
                        .on_hover_text("COMMIT TRANSACTION")
                        .clicked()
                        {
                            tx_action = Some(MssqlTxAction::Commit);
                        }
                        if pane_button(
                            bar_ui,
                            "回滚",
                            PaneButtonKind::Danger,
                            !running,
                            &tokens,
                        )
                        .on_hover_text("ROLLBACK TRANSACTION")
                        .clicked()
                        {
                            tx_action = Some(MssqlTxAction::Rollback);
                        }
                    } else if pane_button(
                        bar_ui,
                        "开始事务",
                        PaneButtonKind::Default,
                        !running && tab.job.is_none(),
                        &tokens,
                    )
                    .on_hover_text("在当前标签的 MSSQL 连接上执行 BEGIN TRANSACTION")
                    .clicked()
                    {
                        tx_action = Some(MssqlTxAction::Begin);
                    }
                }
                let dialect_label = match tab.kind {
                    ConnectionKind::Sqlite => "SQLite",
                    ConnectionKind::Mysql => "MySQL",
                    ConnectionKind::Mssql => "T-SQL",
                };
                pane_chip(bar_ui, dialect_label, &tokens);
                bar_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tab.error.is_some() {
                        compact_badge(ui, "执行失败", tokens.status.danger, &tokens);
                    } else {
                        compact_badge(
                            ui,
                            &format!("{dialect_label} 会话"),
                            tokens.status.success,
                            &tokens,
                        );
                    }
                });
            }

            let shortcuts_enabled = !self.show_settings;
            let f5 = shortcuts_enabled && ui.ctx().input(|input| input.key_pressed(egui::Key::F5));
            let run_shortcut = shortcuts_enabled
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.run);
            let format_key = shortcuts_enabled
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.format);
            let plan_key = shortcuts_enabled
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.explain);
            if f5 {
                toggle_run = true;
            }
            if run_shortcut {
                run_current = true;
            }
            if format_key {
                format = true;
            }
            if plan_key {
                build_plan = true;
            }

            let editor_id = egui::Id::unique(("egui_pop_editors", tab.editor.id()));
            let editor_focused =
                shortcuts_enabled && ui.memory(|memory| memory.has_focus(editor_id));
            if editor_focused
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.definition)
            {
                goto_definition = true;
            }
            if editor_focused
                && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.complete)
            {
                if let Some((modifiers, key)) =
                    shortcut_to_egui(&self.settings.shortcuts.complete)
                {
                    ui.ctx().input_mut(|input| {
                        input.consume_key(modifiers, key);
                    });
                }
                tab.editor.request_completion();
            }
            let tab_pressed = editor_focused
                && !tab.editor.completion_open()
                && ui.input(|input| {
                    input.key_pressed(egui::Key::Tab) && !input.modifiers.any()
                });
            if tab_pressed {
                let expansion = if self.settings.completion_enabled {
                    snippet_word(&tab.editor).and_then(|(replace, selected, word)| {
                        if word.chars().count() < 2 {
                            return None;
                        }
                        find_snippet_entry(&self.settings.custom_snippets, tab.dialect, &word)
                            .map(|(body, id)| (replace, selected, body, id.map(str::to_string)))
                    })
                } else {
                    None
                };
                if let Some((replace, selected, body, id)) = expansion {
                    if let Some(id) = id {
                        snippet_record = Some(id);
                    }
                    ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
                    });
                    let expanded = expand_snippet_full(body, &selected);
                    let start = pos_to_char_index(&tab.editor.text(), replace.span().start);
                    tab.editor.set_selection(replace);
                    let _ = tab.editor.insert(
                        None,
                        &expanded.text,
                        EditKind::Completion,
                        "snippet",
                    );
                    let text = tab.editor.text();
                    tab.snippet_text_len = text.chars().count();
                    let mut stops: Vec<(usize, usize)> = expanded
                        .stops
                        .iter()
                        .map(|stop| (start + stop.start, start + stop.end))
                        .collect();
                    let clamp_range = |(from, to): (usize, usize), length: usize| {
                        (from.min(length), to.min(length))
                    };
                    if let Some(selection) = expanded.selection {
                        let (from, to) = clamp_range(
                            (start + selection.0, start + selection.1),
                            tab.snippet_text_len,
                        );
                        tab.editor.set_selection(Selection::new(
                            char_index_to_pos(&text, from),
                            char_index_to_pos(&text, to),
                        ));
                        tab.snippet_jumps = stops;
                    } else if let Some(first) = stops.first().copied() {
                        let (from, to) = clamp_range(first, tab.snippet_text_len);
                        tab.editor.set_selection(Selection::new(
                            char_index_to_pos(&text, from),
                            char_index_to_pos(&text, to),
                        ));
                        tab.snippet_jumps = stops.split_off(1);
                    } else {
                        tab.snippet_jumps.clear();
                    }
                    if tab.editor.selection().is_empty()
                        && self.settings.completion_enabled
                        && self.settings.completion_auto_trigger
                    {
                        reopen_after_snippet = true;
                    }
                } else if !tab.snippet_jumps.is_empty() {
                    ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
                    });
                    let text = tab.editor.text();
                    let length = text.chars().count();
                    let delta = length as isize - tab.snippet_text_len as isize;
                    for stop in &mut tab.snippet_jumps {
                        stop.0 = (stop.0 as isize + delta).max(0) as usize;
                        stop.1 = (stop.1 as isize + delta).max(0) as usize;
                    }
                    let (from, to) = tab.snippet_jumps.remove(0);
                    tab.editor.set_selection(Selection::new(
                        char_index_to_pos(&text, from.min(length)),
                        char_index_to_pos(&text, to.min(length)),
                    ));
                    tab.snippet_text_len = length;
                }
            }

            let height = ui.available_height().max(220.0);
            let output = CodeEditor::new()
                .label(&tab.title)
                .height(height)
                .show(ui, &tab.editor);
            for signal in &output.signals {
                if let egui_pop_editors::Signal::SnippetAccepted { id, remaining } = signal {
                    let text = tab.editor.text();
                    tab.snippet_text_len = text.chars().count();
                    tab.snippet_jumps = remaining
                        .iter()
                        .map(|span| {
                            (
                                pos_to_char_index(&text, span.start),
                                pos_to_char_index(&text, span.end),
                            )
                        })
                        .collect();
                    if let Some(id) = id {
                        snippet_record.get_or_insert_with(|| id.clone());
                    }
                    if tab.editor.selection().is_empty()
                        && self.settings.completion_enabled
                        && self.settings.completion_auto_trigger
                    {
                        reopen_after_snippet = true;
                    }
                }
            }
            let has_selection = !tab.editor.selection().is_empty();
            output.response.context_menu(|ui| {
                if ui.button("执行 SQL").clicked() {
                    run_current = true;
                    ui.close();
                }
                if ui.button("查看执行计划").clicked() {
                    build_plan = true;
                    ui.close();
                }
                if ui.button("格式化 SQL").clicked() {
                    format = true;
                    ui.close();
                }
                if ui.button("转到定义").clicked() {
                    goto_definition = true;
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(has_selection, egui::Button::new("复制"))
                    .clicked()
                {
                    let text = tab.editor.selected_text();
                    if !text.is_empty() {
                        ui.ctx().copy_text(text);
                    }
                    tab.editor.request_focus();
                    ui.close();
                }
                if ui
                    .add_enabled(has_selection, egui::Button::new("剪切"))
                    .clicked()
                {
                    let text = tab.editor.selected_text();
                    if !text.is_empty() {
                        ui.ctx().copy_text(text);
                        let _ = tab
                            .editor
                            .insert(None, "", EditKind::Cut, "context-menu");
                    }
                    tab.editor.request_focus();
                    ui.close();
                }
                if ui.button("粘贴").clicked() {
                    let pasted = arboard::Clipboard::new()
                        .ok()
                        .and_then(|mut clipboard| clipboard.get_text().ok());
                    if let Some(text) = pasted.filter(|text| !text.is_empty()) {
                        let text = text.replace("\r\n", "\n");
                        let _ = tab
                            .editor
                            .insert(None, &text, EditKind::Paste, "context-menu");
                    }
                    tab.editor.request_focus();
                    ui.close();
                }
            });
        }

        if let Some(id) = snippet_record {
            dbcraft_storage::record_snippet_usage(
                &mut self.settings.snippet_usage,
                &id,
                now_millis(),
            );
            self.save_settings();
            let jumps = self.tabs[index].snippet_jumps.clone();
            let text_len = self.tabs[index].snippet_text_len;
            self.rebuild_all_editors();
            self.tabs[index].snippet_jumps = jumps;
            self.tabs[index].snippet_text_len = text_len;
        }
        if reopen_after_snippet {
            self.tabs[index].editor.request_completion_auto();
        }
        if let Some(database) = switch_db {
            self.switch_tab_database(index, database);
        }
        if run_current && self.tabs[index].job.is_none() {
            self.start_run_at_cursor(index);
        } else if format && self.tabs[index].job.is_none() {
            self.format_tab(index);
        }
        if build_plan && self.tabs[index].job.is_none() {
            self.build_plan(index);
            self.tabs[index].result_pane = ResultPane::Plan;
        }
        if actual_plan && self.tabs[index].job.is_none() {
            self.pending_actual_plan = Some(index);
        }
        if goto_definition && self.tabs[index].job.is_none() {
            self.goto_definition(index);
        }
        if let Some(action) = tx_action
            && self.tabs[index].job.is_none()
        {
            self.run_mssql_tx_action(index, action);
        }
        if open_filter {
            self.open_filter_dialog(index);
        }
        if delete_rows {
            self.request_delete(index);
        }
        if save_edits {
            self.request_save_table_edits(index, false);
        } else if reload_table {
            self.run_table_query(index);
        } else if toggle_run {
            self.start_or_cancel(index);
        }
        if toolbar_new_query {
            self.new_query();
        }
        if toolbar_open_sql {
            self.open_sql_dialog();
        }
        if toolbar_save_sql {
            self.save_sql(false);
        }
        if toolbar_save_sql_as {
            self.save_sql(true);
        }
        if let Some(path) = toolbar_open_recent {
            self.open_sql_path(path);
        }
    }

    fn run_mssql_tx_action(&mut self, index: usize, action: MssqlTxAction) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if tab.kind != ConnectionKind::Mssql || tab.job.is_some() {
            return;
        }
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        match session.execute(mssql_tx_sql(action), 1) {
            Ok(_) => {
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.in_transaction = matches!(action, MssqlTxAction::Begin);
                }
                self.status = match action {
                    MssqlTxAction::Begin => "已开始事务",
                    MssqlTxAction::Commit => "事务已提交",
                    MssqlTxAction::Rollback => "事务已回滚",
                }
                .into();
            }
            Err(error) => {
                self.status = format!("{}失败：{error}", action.label());
            }
        }
    }

    fn build_plan(&mut self, index: usize) {
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if !matches!(
            tab.kind,
            ConnectionKind::Sqlite | ConnectionKind::Mysql | ConnectionKind::Mssql
        ) {
            tab.plan_blocks.clear();
            tab.plan_error = Some("执行计划目前支持 SQLite / MySQL / MSSQL".into());
            tab.plan_elapsed_ms = 0.0;
            tab.plan_actual = false;
            tab.plan_index_notice = None;
            return;
        }
        let source = plan_sql_source(&tab.editor.text(), &tab.editor.selected_text());
        let statements = match prepare_plan_statements(&source, tab.dialect) {
            Ok(statements) => statements,
            Err(error) => {
                tab.plan_blocks.clear();
                tab.plan_error = Some(error);
                tab.plan_elapsed_ms = 0.0;
                tab.plan_actual = false;
                tab.plan_index_notice = None;
                return;
            }
        };
        let outcome = collect_plan_blocks_with_statements(
            session.as_ref(),
            tab.kind,
            tab.dialect,
            &statements,
            false,
            &mut tab.previous_plans,
        );
        tab.plan_blocks = outcome.blocks;
        tab.plan_elapsed_ms = outcome.elapsed_ms;
        tab.plan_error = None;
        tab.plan_actual = false;
        tab.plan_search.clear();
        tab.plan_min_cost = 0.0;
        tab.plan_index_notice = None;
    }

    /// Runs the statement for real and builds a plan from the engine's
    /// actual-execution output. The caller confirms with the user first.
    fn build_actual_plan(&mut self, index: usize) {
        let read_only = self
            .tabs
            .get(index)
            .and_then(|tab| self.connections.get(tab.connection_id))
            .is_some_and(|profile| profile.read_only);
        let Some(session) = self.ensure_tab_session(index) else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if tab.job.is_some() {
            return;
        }
        if let Some(reason) = actual_plan_unavailable_reason(tab.kind, read_only) {
            tab.plan_blocks.clear();
            tab.plan_error = Some(reason.into());
            tab.plan_elapsed_ms = 0.0;
            tab.plan_actual = false;
            tab.plan_index_notice = None;
            return;
        }
        let source = plan_sql_source(&tab.editor.text(), &tab.editor.selected_text());
        let statements = match prepare_plan_statements(&source, tab.dialect) {
            Ok(statements) => statements,
            Err(error) => {
                tab.plan_blocks.clear();
                tab.plan_error = Some(error);
                tab.plan_elapsed_ms = 0.0;
                tab.plan_actual = false;
                tab.plan_index_notice = None;
                return;
            }
        };
        let outcome = collect_plan_blocks_with_statements(
            session.as_ref(),
            tab.kind,
            tab.dialect,
            &statements,
            true,
            &mut tab.previous_plans,
        );
        tab.plan_blocks = outcome.blocks;
        tab.plan_elapsed_ms = outcome.elapsed_ms;
        tab.plan_error = None;
        tab.plan_actual = true;
        tab.plan_search.clear();
        tab.plan_min_cost = 0.0;
        tab.plan_index_notice = None;
        self.status = if tab.plan_blocks.iter().all(PlanBlock::is_ok) {
            "已生成实际执行计划（语句已真正执行）".into()
        } else {
            "实际执行计划生成失败".into()
        };
    }

    fn format_tab(&mut self, index: usize) {
        let keyword_case = self.settings.sql_keyword_case;
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let selection = tab.editor.selection();
        let source = if selection.is_empty() {
            tab.editor.text()
        } else {
            tab.editor.selected_text()
        };
        if source.trim().is_empty() {
            return;
        }
        let formatted = format_sql(&source, keyword_case);
        if selection.is_empty() {
            let _ = tab.editor.set_text(None, &formatted, "format");
        } else {
            let original = tab.editor.text();
            let start = pos_to_char_index(&original, selection.span().start);
            tab.editor.set_selection(selection);
            let _ = tab.editor.insert(None, &formatted, EditKind::Replace, "format");
            let updated = tab.editor.text();
            let end = start + formatted.chars().count();
            tab.editor.set_selection(Selection::new(
                char_index_to_pos(&updated, start),
                char_index_to_pos(&updated, end),
            ));
        }
        tab.summary = "已格式化".into();
    }

    fn show_results(&mut self, ui: &mut egui::Ui) {
        let mut export: Option<ResultExportDraft> = None;
        let mut layout_update: Option<(String, GridLayoutSettings)> = None;
        let mut post_status: Option<String> = None;
        let mut activated_cell: Option<(String, DbValue)> = None;
        let mut sort_request: Option<(usize, String, bool)> = None;
        let mut view_toggle: Option<ResultPane> = None;
        let mut reload_table = false;
        let mut paste_clipboard = false;
        let mut delete_rows = false;
        let mut save_edits = false;

        if let Some(index) = self.active_tab {
            if index >= self.tabs.len() {
                self.active_tab = None;
                return;
            }
            let current_results_height = self.results_pane_current_height;
            let tokens = Tokens::of(ui.ctx());
            let tab = &mut self.tabs[index];
            let running = tab.job.is_some();
            let tab_id = tab.id;
            let show_plan = tab.result_pane == ResultPane::Plan;
            let requested_responses = tab.result_pane == ResultPane::Responses;
            let result_set_indices = result_set_indices(&tab.results);
            let response_indices = response_indices(&tab.results);
            // When a multi-statement script only produces execution responses
            // (SET/UPDATE/DDL), show the response tab instead of an empty
            // result pane. A single change statement keeps the reference
            // `.grid-empty` success view under the Results tab.
            let show_responses = !show_plan
                && (requested_responses
                    || (is_script_tab(tab)
                        && result_set_indices.is_empty()
                        && !response_indices.is_empty()));

            if let Some(table) = tab.table.as_mut() {
                let selected = tab.selected_result;
                let has_result = tab
                    .results
                    .get(selected)
                    .is_some_and(ResultGrid::has_result);
                let editable = tab
                    .results
                    .get(selected)
                    .is_some_and(ResultGrid::is_editable);
                let mut editing_now = tab
                    .results
                    .get(selected)
                    .is_some_and(ResultGrid::editing);
                let editing_toggle = editing_now;
                let pending = tab
                    .results
                    .get(selected)
                    .map(ResultGrid::pending_edits)
                    .unwrap_or(0);
                let (can_undo, can_redo) = tab
                    .results
                    .get(selected)
                    .map(|grid| (grid.undo_depth(), grid.redo_depth()))
                    .unwrap_or((0, 0));
                let selected_count = tab
                    .results
                    .get_mut(selected)
                    .map(ResultGrid::selected_row_count)
                    .unwrap_or(0);
                let action_notice = tab
                    .results
                    .get(selected)
                    .and_then(ResultGrid::action_notice)
                    .map(str::to_string);
                let header_hint = if running {
                    None
                } else if tab.error.is_some() && tab.results.is_empty() {
                    Some(("执行失败".to_string(), true))
                } else if let Some(grid) =
                    tab.results.get(selected).filter(|grid| grid.has_result())
                {
                    let hint = if grid.has_columns() {
                        format!("{} 行 · {:.0} ms", grid.row_count(), tab.last_run_ms)
                    } else {
                        format!("执行成功 · {} · {:.0} ms", grid.summary(), tab.last_run_ms)
                    };
                    Some((hint, false))
                } else {
                    Some(("尚未执行".to_string(), false))
                };
                let show_columns_hint = !editable && has_result;
                let read_only_hint = if table.read_only {
                    "当前为只读连接：禁止编辑数据与结构".to_string()
                } else if !supports_inline_edit(table.kind) {
                    format!("{} 表数据目前为只读", table.kind.label())
                } else {
                    "该表没有主键，暂不支持内联编辑".to_string()
                };
                let mut undo_clicked = false;
                let mut redo_clicked = false;
                let mut rollback_clicked = false;

                let header_rect = {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 38.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(rect, 0.0, tokens.surface.panel);
                    ui.painter().hline(
                        rect.x_range(),
                        rect.bottom(),
                        egui::Stroke::new(1.0, tokens.border.default),
                    );
                    rect
                };
                {
                    let mut bar = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(header_rect.shrink2(egui::vec2(10.0, 4.0)))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    bar.set_clip_rect(ui.clip_rect().intersect(header_rect));
                    bar.spacing_mut().item_spacing.x = 8.0;
                    bar.label(
                        egui::RichText::new("表数据")
                            .strong()
                            .color(tokens.text.default),
                    );
                    if running {
                        bar.spinner();
                        bar.label(
                            egui::RichText::new("执行中…")
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    } else if let Some((hint, failed)) = &header_hint {
                        if *failed {
                            compact_badge(&mut bar, hint, tokens.status.danger, &tokens);
                        } else {
                            bar.label(
                                egui::RichText::new(hint)
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        }
                    }
                }

                egui::Frame::new()
                    .fill(mix_color(tokens.surface.panel, tokens.surface.canvas, 0.35))
                    .inner_margin(egui::Margin {
                        left: 10,
                        right: 10,
                        top: 6,
                        bottom: 6,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = egui::vec2(7.0, 5.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(format!("表 {}", table.table))
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            if pane_button(ui, "刷新", PaneButtonKind::Default, !running, &tokens)
                                .on_hover_text("重新执行当前表查询")
                                .clicked()
                            {
                                reload_table = true;
                            }
                            if pane_button(
                                ui,
                                "上一页",
                                PaneButtonKind::Default,
                                !running && table.page > 0,
                                &tokens,
                            )
                            .on_hover_text("上一页")
                            .clicked()
                            {
                                table.page = table.page.saturating_sub(1);
                                reload_table = true;
                            }
                            ui.label(
                                egui::RichText::new(format!("第 {} 页", table.page + 1))
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            if pane_button(ui, "下一页", PaneButtonKind::Default, !running, &tokens)
                                .on_hover_text("下一页")
                                .clicked()
                            {
                                table.page += 1;
                                reload_table = true;
                            }
                            ui.label(
                                egui::RichText::new("每页")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let page_size = table.page_size;
                            egui::ComboBox::from_id_salt(("page-size", tab_id))
                                .selected_text(
                                    egui::RichText::new(page_size.to_string()).size(11.0),
                                )
                                .width(62.0)
                                .show_ui(ui, |ui| {
                                    for size in [50usize, 200, 500, 1000] {
                                        if ui
                                            .selectable_value(
                                                &mut table.page_size,
                                                size,
                                                size.to_string(),
                                            )
                                            .clicked()
                                        {
                                            table.page = 0;
                                            reload_table = true;
                                        }
                                    }
                                });

                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("排序")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let sort_columns: Vec<String> = table
                                .columns
                                .iter()
                                .map(|column| column.name.clone())
                                .collect();
                            let primary_sort = table.sort.first().cloned();
                            let sort_selected = primary_sort
                                .as_ref()
                                .map(|spec| spec.column.clone())
                                .unwrap_or_default();
                            egui::ComboBox::from_id_salt(("table-sort", tab_id))
                                .selected_text(
                                    egui::RichText::new(if sort_selected.is_empty() {
                                        "不排序".to_string()
                                    } else {
                                        sort_selected.clone()
                                    })
                                    .size(11.0),
                                )
                                .width(120.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(sort_selected.is_empty(), "不排序")
                                        .clicked()
                                    {
                                        table.sort.clear();
                                        table.page = 0;
                                        reload_table = true;
                                    }
                                    for column in &sort_columns {
                                        if ui
                                            .selectable_label(sort_selected == *column, column)
                                            .clicked()
                                        {
                                            let descending = primary_sort
                                                .as_ref()
                                                .is_some_and(|spec| {
                                                    spec.column.eq_ignore_ascii_case(column)
                                                        && spec.descending
                                                });
                                            table.sort = vec![SortSpec {
                                                column: column.clone(),
                                                descending,
                                            }];
                                            table.page = 0;
                                            reload_table = true;
                                        }
                                    }
                                });
                            if let Some(spec) = primary_sort.as_ref() {
                                if pane_button(
                                    ui,
                                    if spec.descending { "降序" } else { "升序" },
                                    PaneButtonKind::Default,
                                    !running,
                                    &tokens,
                                )
                                .on_hover_text("切换排序方向")
                                .clicked()
                                {
                                    if let Some(first) = table.sort.first_mut() {
                                        first.descending = !first.descending;
                                    }
                                    table.page = 0;
                                    reload_table = true;
                                }
                                for (position, spec) in table.sort.iter().enumerate() {
                                    compact_badge(
                                        ui,
                                        &format!(
                                            "{}. {} {}",
                                            position + 1,
                                            spec.column,
                                            if spec.descending { "↓" } else { "↑" }
                                        ),
                                        tokens.status.success,
                                        &tokens,
                                    );
                                }
                                if pane_button(
                                    ui,
                                    "清除排序",
                                    PaneButtonKind::Default,
                                    !running,
                                    &tokens,
                                )
                                .clicked()
                                {
                                    table.sort.clear();
                                    table.page = 0;
                                    reload_table = true;
                                }
                            }

                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("过滤")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let filter_columns: Vec<(String, String)> = table
                                .columns
                                .iter()
                                .map(|column| (column.name.clone(), column.data_type.clone()))
                                .collect();
                            let draft_column = if filter_columns
                                .iter()
                                .any(|(name, _)| *name == table.filter_column)
                            {
                                table.filter_column.clone()
                            } else {
                                filter_columns
                                    .first()
                                    .map(|(name, _)| name.clone())
                                    .unwrap_or_default()
                            };
                            if table.filter_column != draft_column {
                                table.filter_column = draft_column.clone();
                                if let Some((_, data_type)) = filter_columns
                                    .iter()
                                    .find(|(name, _)| *name == table.filter_column)
                                {
                                    table.filter_op = default_filter_op(data_type);
                                }
                            }
                            egui::ComboBox::from_id_salt(("filter-column", tab_id))
                                .selected_text(
                                    egui::RichText::new(if draft_column.is_empty() {
                                        "选择列".to_string()
                                    } else {
                                        draft_column.clone()
                                    })
                                    .size(11.0),
                                )
                                .width(112.0)
                                .show_ui(ui, |ui| {
                                    for (column, data_type) in &filter_columns {
                                        if ui
                                            .selectable_label(
                                                table.filter_column == *column,
                                                column,
                                            )
                                            .clicked()
                                        {
                                            table.filter_column = column.clone();
                                            table.filter_op = default_filter_op(data_type);
                                        }
                                    }
                                });
                            if !draft_column.is_empty() {
                                let data_type = filter_columns
                                    .iter()
                                    .find(|(name, _)| *name == draft_column)
                                    .map(|(_, data_type)| data_type.as_str())
                                    .unwrap_or("");
                                let operators = filter_ops_for_type(data_type);
                                egui::ComboBox::from_id_salt(("filter-op", tab_id))
                                    .selected_text(
                                        egui::RichText::new(table.filter_op.label()).size(11.0),
                                    )
                                    .width(86.0)
                                    .show_ui(ui, |ui| {
                                        for op in operators {
                                            ui.selectable_value(
                                                &mut table.filter_op,
                                                op,
                                                op.label(),
                                            );
                                        }
                                    });
                                if table.filter_op.needs_value() {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut table.filter_value)
                                            .hint_text("包含内容")
                                            .desired_width(100.0),
                                    );
                                }
                                if pane_button(
                                    ui,
                                    "添加条件",
                                    PaneButtonKind::Default,
                                    !running
                                        && (!table.filter_op.needs_value()
                                            || !table.filter_value.trim().is_empty()),
                                    &tokens,
                                )
                                .on_hover_text("添加条件（多个条件之间是 AND）")
                                .clicked()
                                {
                                    let data_type = filter_columns
                                        .iter()
                                        .find(|(name, _)| *name == table.filter_column)
                                        .map(|(_, data_type)| data_type.clone())
                                        .unwrap_or_default();
                                    table.filters.push(ColumnFilter {
                                        column: table.filter_column.clone(),
                                        data_type,
                                        op: table.filter_op,
                                        value: table.filter_value.trim().to_string(),
                                    });
                                    table.filter_value.clear();
                                    table.page = 0;
                                    reload_table = true;
                                }
                            }
                            let mut remove_filter = None;
                            for (filter_index, filter) in table.filters.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    compact_badge(
                                        ui,
                                        &format!(
                                            "{} {}{}",
                                            filter.column,
                                            filter.op.label(),
                                            if filter.value.is_empty() {
                                                String::new()
                                            } else {
                                                format!(" {}", filter.value)
                                            }
                                        ),
                                        tokens.status.success,
                                        &tokens,
                                    );
                                    if ui.small_button("×").on_hover_text("移除条件").clicked() {
                                        remove_filter = Some(filter_index);
                                    }
                                });
                            }
                            if let Some(filter_index) = remove_filter {
                                table.filters.remove(filter_index);
                                table.page = 0;
                                reload_table = true;
                            }
                            if !table.filters.is_empty()
                                && pane_button(ui, "清除", PaneButtonKind::Default, !running, &tokens)
                                    .clicked()
                            {
                                table.filters.clear();
                                table.page = 0;
                                reload_table = true;
                            }
                        });

                        if editable {
                            ui.add_space(2.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.checkbox(&mut editing_now, "编辑数据").changed() {
                                    // applied after the table borrow ends
                                }
                                if pending > 0 {
                                    compact_badge(
                                        ui,
                                        &format!("待提交 {pending} 项"),
                                        tokens.status.warning,
                                        &tokens,
                                    );
                                }
                                pane_button(
                                    ui,
                                    "新增行",
                                    PaneButtonKind::Default,
                                    false,
                                    &tokens,
                                )
                                .on_hover_text("新增行已禁用");
                                if pane_button(
                                    ui,
                                    "从 Excel 粘贴",
                                    PaneButtonKind::Default,
                                    editing_now && !running,
                                    &tokens,
                                )
                                .on_hover_text(
                                    "从 Excel / 剪贴板批量粘贴多行多列；从首个可写单元格开始写入待提交修改。按位置粘贴请用网格内 Ctrl+V",
                                )
                                .clicked()
                                {
                                    paste_clipboard = true;
                                }
                                if pane_button(
                                    ui,
                                    "撤销",
                                    PaneButtonKind::Default,
                                    editing_now && can_undo > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("撤销最近一步本地编辑（Ctrl+Z）")
                                .clicked()
                                {
                                    undo_clicked = true;
                                }
                                if pane_button(
                                    ui,
                                    "重做",
                                    PaneButtonKind::Default,
                                    editing_now && can_redo > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("重做（Ctrl+Y / Ctrl+Shift+Z）")
                                .clicked()
                                {
                                    redo_clicked = true;
                                }
                                let delete_label = if selected_count > 0 {
                                    format!("删除选中行 ({selected_count})")
                                } else {
                                    "删除选中行".to_string()
                                };
                                if pane_button(
                                    ui,
                                    &delete_label,
                                    PaneButtonKind::Default,
                                    selected_count > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("删除当前选中行，提交时执行 DELETE")
                                .clicked()
                                {
                                    delete_rows = true;
                                }
                                if let Some(rowid) = &table.rowid {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "无主键：使用隐藏的 {rowid} 定位行"
                                        ))
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                    );
                                } else if !table.pk_columns.is_empty() {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "主键：{}",
                                            table.pk_columns.join(", ")
                                        ))
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                    );
                                }
                                if pane_button(
                                    ui,
                                    "提交修改",
                                    PaneButtonKind::Run,
                                    editing_now && pending > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("在一个事务中提交全部修改")
                                .clicked()
                                {
                                    save_edits = true;
                                }
                                if pane_button(
                                    ui,
                                    "回滚",
                                    PaneButtonKind::Default,
                                    editing_now && pending > 0 && !running,
                                    &tokens,
                                )
                                .on_hover_text("丢弃本次修改并重新加载")
                                .clicked()
                                {
                                    rollback_clicked = true;
                                }
                                if let Some(notice) = &action_notice {
                                    ui.label(
                                        egui::RichText::new(notice)
                                            .size(11.0)
                                            .color(tokens.text.muted),
                                    );
                                }
                            });
                        } else if show_columns_hint {
                            ui.label(
                                egui::RichText::new(&read_only_hint)
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        }
                    });
                let (line, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(line, 0.0, tokens.border.default);

                if editing_now != editing_toggle {
                    if let Some(grid) = tab.results.get_mut(selected) {
                        grid.set_editing(editing_now);
                    }
                    table.editing = editing_now;
                }
                if undo_clicked && let Some(grid) = tab.results.get_mut(selected) {
                    grid.undo();
                }
                if redo_clicked && let Some(grid) = tab.results.get_mut(selected) {
                    grid.redo();
                }
                if rollback_clicked {
                    if let Some(grid) = tab.results.get_mut(selected) {
                        grid.clear_edits();
                    }
                    table.editing = false;
                    reload_table = true;
                }
            }

            if tab.table.is_none() {
                let header_rect = {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 38.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(rect, 0.0, tokens.surface.panel);
                    ui.painter().hline(
                        rect.x_range(),
                        rect.bottom(),
                        egui::Stroke::new(1.0, tokens.border.default),
                    );
                    rect
                };
                {
                    let mut bar = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(header_rect.shrink2(egui::vec2(10.0, 4.0)))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    bar.set_clip_rect(ui.clip_rect().intersect(header_rect));
                    bar.spacing_mut().item_spacing.x = 2.0;
                    if result_view_tab(&mut bar, "结果", !show_plan && !show_responses, &tokens)
                        .clicked()
                    {
                        view_toggle = Some(ResultPane::Results);
                    }
                    if result_view_tab(&mut bar, "响应", show_responses, &tokens).clicked() {
                        view_toggle = Some(ResultPane::Responses);
                    }
                    if result_view_tab(&mut bar, "执行计划", show_plan, &tokens).clicked() {
                        view_toggle = Some(ResultPane::Plan);
                    }
                    bar.spacing_mut().item_spacing.x = 9.0;
                    bar.add_space(2.0);
                    if show_plan {
                        if let Some(error) = &tab.plan_error {
                            compact_badge(&mut bar, "执行计划失败", tokens.status.danger, &tokens);
                            if let Some(first) = error.lines().next() {
                                bar.label(
                                    egui::RichText::new(first)
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                );
                            }
                        } else if tab.plan_blocks.is_empty() {
                            bar.label(
                                egui::RichText::new("尚未生成执行计划")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        } else {
                            bar.label(
                                egui::RichText::new(format!(
                                    "{} · {}",
                                    plan_summary_text(&tab.plan_blocks, tab.plan_elapsed_ms),
                                    if tab.plan_actual { "实际计划" } else { "估计计划" }
                                ))
                                .size(11.0)
                                .color(tokens.text.muted),
                            );
                        }
                    } else if running {
                        bar.add(egui::Spinner::new().size(11.0));
                        bar.label(
                            egui::RichText::new("执行中…")
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    } else if is_script_tab(tab) {
                        let success = tab.results.len();
                        let failed = usize::from(tab.failed_statement.is_some());
                        let executed = success + failed;
                        let total = tab.statement_total.max(executed).max(1);
                        let mut hint = format!("{executed} / {total} 条 · 成功 {success}");
                        if failed > 0 {
                            hint.push_str(&format!(" · 失败 {failed}"));
                        }
                        hint.push_str(&format!(" · {:.0} ms", tab.last_run_ms));
                        bar.label(
                            egui::RichText::new(hint)
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    } else if tab.error.is_some() {
                        compact_badge(&mut bar, "执行失败", tokens.status.danger, &tokens);
                    } else if let Some(grid) = tab.results.first() {
                        let hint = if grid.has_columns() {
                            format!("{} 行 · {} ms", grid.row_count(), grid.elapsed_ms())
                        } else {
                            format!(
                                "执行成功 · {} 行受影响 · {} ms",
                                grid.affected_rows().unwrap_or(0),
                                grid.elapsed_ms()
                            )
                        };
                        bar.label(
                            egui::RichText::new(hint)
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    } else {
                        bar.label(
                            egui::RichText::new("尚未执行")
                                .size(11.0)
                                .color(tokens.text.muted),
                        );
                    }
                }
                if show_plan {
                    render_plan_inline(ui, tab, &tokens);
                } else {
                    render_result_body(
                        ui,
                        tab,
                        &tokens,
                        &mut export,
                        &mut activated_cell,
                        &mut sort_request,
                        if show_responses {
                            ResultBodyMode::Responses
                        } else {
                            ResultBodyMode::ResultSets
                        },
                        &mut self.results_pane_height,
                        current_results_height,
                    );
                }
            } else {
                render_result_body(
                    ui,
                    tab,
                    &tokens,
                    &mut export,
                    &mut activated_cell,
                    &mut sort_request,
                    ResultBodyMode::All,
                    &mut self.results_pane_height,
                    current_results_height,
                );
            }

            if let Some(view) = view_toggle {
                tab.result_pane = view;
            }
            for grid in &mut tab.results {
                if let Some(update) = grid.take_layout_update() {
                    layout_update = Some(update);
                }
                if tab.table.is_some() && grid.take_delete_request() {
                    delete_rows = true;
                }
            }
            if paste_clipboard {
                let pasted = arboard::Clipboard::new()
                    .ok()
                    .and_then(|mut clipboard| clipboard.get_text().ok())
                    .unwrap_or_default();
                post_status = Some(if pasted.is_empty() {
                    "剪贴板没有可粘贴的文本".into()
                } else {
                    let selected = tab.selected_result;
                    let count = tab
                        .results
                        .get_mut(selected)
                        .map(|grid| grid.paste_clipboard_at_start(&pasted))
                        .unwrap_or(0);
                    if count > 0 {
                        format!("已粘贴 {count} 个单元格（待提交修改）")
                    } else {
                        "没有可粘贴的单元格，或当前网格不在编辑状态".into()
                    }
                });
            }
            if let Some((column, value)) = activated_cell {
                self.cell_viewer = Some(CellViewer::from_value(column, value));
            }
            if let Some((result_index, column, shift)) = sort_request {
                self.handle_sort_request(index, result_index, column, shift);
            }
            if let Some(request) = export {
                self.result_export_dialog = Some(request);
            }
            if reload_table {
                self.run_table_query(index);
            } else if save_edits {
                self.request_save_table_edits(index, false);
            }
            if delete_rows {
                self.request_delete(index);
            }
        } else {
            ui.weak("没有打开的查询");
        }
        if let Some((key, layout)) = layout_update {
            self.settings.grid_layouts.insert(key, layout);
            self.save_settings();
        }
        if let Some(message) = post_status {
            self.status = message;
        }
    }

    fn handle_sort_request(
        &mut self,
        tab_index: usize,
        result_index: usize,
        column: String,
        shift: bool,
    ) {
        if tab_index >= self.tabs.len() {
            return;
        }
        if self.tabs[tab_index].job.is_some() {
            return;
        }
        if self.tabs[tab_index]
            .results
            .get(result_index)
            .is_some_and(|grid| grid.pending_edits() > 0)
        {
            self.status = "请先保存或放弃修改后再排序".into();
            return;
        }
        let Some(table) = self.tabs[tab_index].table.as_mut() else {
            return;
        };

        if shift {
            if let Some(existing) = table
                .sort
                .iter_mut()
                .find(|spec| spec.column.eq_ignore_ascii_case(&column))
            {
                existing.descending = !existing.descending;
            } else {
                table.sort.push(SortSpec {
                    column,
                    descending: false,
                });
            }
        } else if table.sort.len() == 1 && table.sort[0].column.eq_ignore_ascii_case(&column) {
            table.sort[0].descending = !table.sort[0].descending;
        } else {
            table.sort = vec![SortSpec {
                column,
                descending: false,
            }];
        }
        table.page = 0;
        self.run_table_query(tab_index);
    }

    fn show_status(&mut self, ui: &mut egui::Ui) {
        let tokens = Tokens::of(ui.ctx());
        let faint = faint_color(self.dark);
        let active = self.active_tab.and_then(|index| self.tabs.get(index));
        let info = active.map(|tab| {
            (
                tab.connection_name.clone(),
                match tab.kind {
                    ConnectionKind::Sqlite => "SQLite",
                    ConnectionKind::Mysql => "MySQL",
                    ConnectionKind::Mssql => "T-SQL",
                },
                self.metadata
                    .get(&tab.connection_id)
                    .and_then(|metadata| metadata.current_database.clone())
                    .or_else(|| tab.table.as_ref().and_then(|table| table.database.clone())),
                tab.in_transaction,
                tab.job.is_some(),
                tab.error.is_some(),
                tab.results
                    .get(tab.selected_result)
                    .filter(|grid| grid.has_result())
                    .map(|grid| grid.row_count()),
                tab.last_run_ms,
                tab.summary.clone(),
            )
        });
        let session_count = self.tabs.len();
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 9.0;
            let (dot_rect, _) =
                ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
            let online = info.is_some();
            ui.painter().circle_filled(
                dot_rect.center(),
                3.5,
                if online {
                    tokens.status.success
                } else {
                    faint
                },
            );
            if let Some((
                connection_name,
                dialect,
                database,
                in_transaction,
                running,
                failed,
                rows,
                elapsed,
                summary,
            )) = &info
            {
                ui.label(
                    egui::RichText::new(connection_name)
                        .size(11.0)
                        .color(tokens.text.muted),
                );
                ui.label(
                    egui::RichText::new(*dialect)
                        .size(11.0)
                        .color(tokens.text.default),
                );
                if let Some(database) = database {
                    ui.label(
                        egui::RichText::new(format!("库 {database}"))
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
                if *in_transaction {
                    ui.label(
                        egui::RichText::new("事务中")
                            .size(11.0)
                            .color(tokens.status.warning),
                    );
                }
                status_sep(ui, tokens.border.default);
                let run_text = if *running {
                    "执行中…".to_string()
                } else if *failed {
                    "执行失败".to_string()
                } else if let Some(rows) = rows {
                    format!("{rows} 行")
                } else if summary == "尚未执行" || summary.is_empty() {
                    "—".to_string()
                } else {
                    summary.clone()
                };
                ui.label(
                    egui::RichText::new(run_text)
                        .size(11.0)
                        .color(if *failed {
                            tokens.status.danger
                        } else {
                            tokens.text.muted
                        }),
                );
                if *elapsed > 0.0 {
                    ui.label(
                        egui::RichText::new(format!("{elapsed:.0} ms"))
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
                status_sep(ui, tokens.border.default);
                ui.label(
                    egui::RichText::new(format!("{session_count} 个会话"))
                        .size(11.0)
                        .color(tokens.text.muted),
                );
            } else {
                ui.label(
                    egui::RichText::new("未连接")
                        .size(11.0)
                        .color(tokens.text.muted),
                );
                status_sep(ui, tokens.border.default);
                ui.label(
                    egui::RichText::new("—")
                        .size(11.0)
                        .color(tokens.text.muted),
                );
            }
            if let Some(job) = &self.export_job {
                status_sep(ui, tokens.border.default);
                let progress = job.reporter.progress();
                let fraction = if progress.total == 0 {
                    0.0
                } else {
                    progress.done.min(progress.total) as f32 / progress.total as f32
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(100.0)
                        .show_percentage(),
                )
                .on_hover_text(format!(
                    "{} · {} 行",
                    if progress.current.is_empty() {
                        "准备导出"
                    } else {
                        progress.current.as_str()
                    },
                    progress.rows
                ));
                if ui.small_button("取消导出").clicked() {
                    job.reporter.cancel();
                }
            }
            if let Some(job) = &self.import_job {
                status_sep(ui, tokens.border.default);
                let progress = job.reporter.progress();
                let fraction = if progress.total == 0 {
                    0.0
                } else {
                    progress.done.min(progress.total) as f32 / progress.total as f32
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(100.0)
                        .show_percentage(),
                )
                .on_hover_text(format!(
                    "{} · {} 行",
                    if progress.current.is_empty() {
                        "准备导入"
                    } else {
                        progress.current.as_str()
                    },
                    progress.rows
                ));
                if ui.small_button("取消导入").clicked() {
                    job.reporter.cancel();
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 9.0;
                ui.label(
                    egui::RichText::new(format!("v{VERSION}"))
                        .size(10.0)
                        .color(faint),
                );
                status_sep(ui, tokens.border.default);
                ui.label(
                    egui::RichText::new(&self.status)
                        .size(11.0)
                        .color(tokens.text.muted),
                );
            });
        });
    }

    fn validate_connection_draft(&mut self, draft: &mut ConnectionDraft) -> bool {
        draft.error = None;
        if draft.name.trim().is_empty() {
            draft.error = Some("请填写连接名称".into());
            return false;
        }
        if draft.kind == ConnectionKind::Sqlite {
            if draft.file_path.trim().is_empty() {
                draft.error = Some("请选择 SQLite 数据库文件".into());
                return false;
            }
            return true;
        }
        if draft.host.trim().is_empty() {
            draft.error = Some("请填写主机地址".into());
            return false;
        }
        let instance = draft.instance.trim();
        let has_instance = draft.kind == ConnectionKind::Mssql && !instance.is_empty();
        if !has_instance {
            match draft.port.trim().parse::<u16>() {
                Ok(port) if port > 0 => {}
                _ => {
                    draft.error = Some("端口必须是 1-65535 的整数".into());
                    return false;
                }
            }
        }
        if draft.user.trim().is_empty() {
            draft.error = Some("请填写用户名".into());
            return false;
        }
        true
    }

    fn connection_draft_config(&self, draft: &ConnectionDraft) -> Result<ServerConfig, String> {
        let host = draft.host.trim().to_string();
        let user = draft.user.trim().to_string();
        let port = draft
            .port
            .trim()
            .parse::<u16>()
            .map_err(|_| "端口必须是 1-65535 的整数".to_string())?;
        if port == 0 {
            return Err("端口必须是 1-65535 的整数".into());
        }
        let database = {
            let value = draft.database.trim();
            (!value.is_empty()).then(|| value.to_string())
        };
        let instance = {
            let value = draft.instance.trim();
            (draft.kind == ConnectionKind::Mssql && !value.is_empty())
                .then(|| value.to_string())
        };
        match draft.kind {
            ConnectionKind::Mysql => Ok(ServerConfig::Mysql(MysqlConfig {
                host,
                port,
                user,
                password: draft.password.clone(),
                database,
                tls: draft.tls,
            })),
            ConnectionKind::Mssql => Ok(ServerConfig::Mssql(MssqlConfig {
                host,
                port,
                user,
                password: draft.password.clone(),
                database,
                instance,
            })),
            ConnectionKind::Sqlite => Err("SQLite 连接不需要服务器配置".into()),
        }
    }

    fn test_connection_draft(&mut self, draft: &mut ConnectionDraft) {
        draft.error = None;
        draft.test_result = None;
        if draft.kind == ConnectionKind::Sqlite {
            if draft.file_path.trim().is_empty() {
                draft.error = Some("请选择 SQLite 数据库文件".into());
                return;
            }
            let started = Instant::now();
            let result = SqliteSession::open(Path::new(draft.file_path.trim()));
            draft.test_result = Some((
                result.is_ok(),
                match result {
                    Ok(_) => format!("SQLite 连接成功 · {} ms", started.elapsed().as_millis()),
                    Err(error) => format!("SQLite 连接失败：{error}"),
                },
            ));
            return;
        }
        if draft.name.trim().is_empty() {
            draft.error = Some("请填写连接名称".into());
            return;
        }
        if draft.host.trim().is_empty() {
            draft.error = Some("请填写主机地址".into());
            return;
        }
        if draft.user.trim().is_empty() {
            draft.error = Some("请填写用户名".into());
            return;
        }
        let config = match self.connection_draft_config(draft) {
            Ok(config) => config,
            Err(error) => {
                draft.error = Some(error);
                return;
            }
        };
        let started = Instant::now();
        let result = match config {
            ServerConfig::Mysql(config) => MysqlSession::connect(config).map(|_| ()),
            ServerConfig::Mssql(config) => MssqlSession::connect(config).map(|_| ()),
        };
        draft.test_result = Some((
            result.is_ok(),
            match result {
                Ok(()) => format!("连接成功 · {} ms", started.elapsed().as_millis()),
                Err(error) => format!("连接失败：{error}"),
            },
        ));
    }

    fn apply_new_connection(&mut self, mut draft: ConnectionDraft) -> bool {
        if !self.validate_connection_draft(&mut draft) {
            self.new_connection_draft = Some(draft);
            return false;
        }
        if draft.kind == ConnectionKind::Sqlite {
            let raw_path = PathBuf::from(draft.file_path.trim());
            let path = std::fs::canonicalize(&raw_path).unwrap_or(raw_path);
            let target = path.to_string_lossy().to_string();
            let name = draft.name.trim().to_string();
            let group = {
                let value = draft.group.trim();
                (!value.is_empty()).then(|| value.to_string())
            };
            if let Some(existing_id) = draft.connection_id {
                if let Some(profile) = self.connections.get_mut(existing_id) {
                    profile.name = name.clone();
                    profile.group = group;
                    profile.target = target.clone();
                    profile.environment = Some(draft.environment.clone());
                    profile.production = draft.environment == "prod";
                    profile.read_only = draft.read_only;
                    profile.server_name = Some(draft.server_name.trim().to_string()).filter(|value| !value.is_empty());
                }
                self.metadata.insert(existing_id, Metadata::load(&target));
                self.tree_states.remove(&existing_id);
                self.save_connections();
                self.status = format!(
                    "连接「{name}」已更新；已打开的标签保持原会话，左侧树已关闭。"
                );
                self.new_connection_draft = None;
                self.show_new_connection_dialog = false;
                return true;
            }
            if !draft.allow_duplicate_target
                && let Some(existing_id) = self
                    .connections
                    .list()
                    .iter()
                    .find(|profile| {
                        profile.kind == ConnectionKind::Sqlite
                            && profile.target.eq_ignore_ascii_case(&target)
                    })
                    .map(|profile| profile.id)
            {
                if let Some(profile) = self.connections.get_mut(existing_id) {
                    profile.name = name.clone();
                    profile.group = group;
                    profile.environment = Some(draft.environment.clone());
                    profile.production = draft.environment == "prod";
                    profile.read_only = draft.read_only;
                    profile.server_name = Some(draft.server_name.trim().to_string()).filter(|value| !value.is_empty());
                }
                self.metadata.insert(existing_id, Metadata::load(&target));
                self.tree_states.remove(&existing_id);
                self.save_connections();
                self.status = format!(
                    "连接「{name}」已保存；双击连接打开对象树，右击选择「查询」创建标签。"
                );
            } else {
                let display_name =
                    unique_connection_name(self.connections.list(), &name);
                let id = self
                    .connections
                    .add(display_name.clone(), ConnectionKind::Sqlite, &target);
                if let Some(profile) = self.connections.get_mut(id) {
                    profile.group = group;
                    profile.environment = Some(draft.environment.clone());
                    profile.production = draft.environment == "prod";
                    profile.read_only = draft.read_only;
                    profile.server_name = Some(draft.server_name.trim().to_string()).filter(|value| !value.is_empty());
                }
                self.metadata.insert(id, Metadata::load(&target));
                self.save_connections();
                self.status = format!(
                    "连接「{display_name}」已保存；双击连接打开对象树，右击选择「查询」创建标签。"
                );
            }
            self.new_connection_draft = None;
            self.show_new_connection_dialog = false;
            return true;
        }
        let group = draft.group.trim().to_string();
        let was_new = draft.connection_id.is_none();
        let mut server = draft.to_server();
        server.group = group.clone();
        if !was_new {
            let id = server.connection_id;
            if let Some(id) = id {
                // Existing server connections use the same connect path; keep
                // the draft on failure.
                self.connect_server_draft(server);
                if let Some(failed) = self.server_dialog.take() {
                    let _ = id;
                    self.new_connection_draft =
                        Some(ConnectionDraft::from_server(failed));
                    return false;
                }
                self.new_connection_draft = None;
                self.show_new_connection_dialog = false;
                return true;
            }
        }
        self.connect_server_draft(server);
        if let Some(failed) = self.server_dialog.take() {
            self.new_connection_draft = Some(ConnectionDraft::from_server(failed));
            false
        } else {
            self.new_connection_draft = None;
            self.show_new_connection_dialog = false;
            true
        }
    }

    fn show_new_connection_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_new_connection_dialog {
            return;
        }
        if self.new_connection_draft.is_none() {
            self.new_connection_draft = Some(ConnectionDraft::for_kind(ConnectionKind::Sqlite));
        }
        let tokens = Tokens::of(ctx);
        let mut draft = self.new_connection_draft.take().unwrap_or_else(|| {
            ConnectionDraft::for_kind(ConnectionKind::Sqlite)
        });
        let mut close = false;
        let mut save = false;
        let mut test = false;
        let mut browse = false;
        let mut new_kind: Option<ConnectionKind> = None;

        let modal_response = egui::Modal::new(egui::Id::unique("new-connection-choice"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(780.0);
                if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                let title = if draft.connection_id.is_some() {
                    "编辑连接"
                } else {
                    "新建连接"
                };
                let subtitle = if draft.connection_id.is_some() {
                    "修改连接配置并重新连接。"
                } else {
                    "选择数据库类型，填写连接信息。"
                };
                modal_header(ui, title, subtitle, &tokens, &mut close);
                egui::ScrollArea::vertical()
                    .id_salt("connection-form-scroll")
                    .max_height(620.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        modal_body(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.columns(3, |columns| {
                                    for (index, kind) in [
                                        ConnectionKind::Sqlite,
                                        ConnectionKind::Mysql,
                                        ConnectionKind::Mssql,
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    {
                                        if connection_type_card(
                                            &mut columns[index],
                                            kind,
                                            draft.kind == kind,
                                            &tokens,
                                        )
                                        .clicked()
                                            && draft.kind != kind
                                        {
                                            new_kind = Some(kind);
                                        }
                                    }
                                });
                            });
                            ui.add_space(16.0);

                            let field_width =
                                ((ui.available_width() - 14.0) / 2.0 - 2.0).max(140.0);
                            egui::Grid::new("connection-form")
                                .num_columns(2)
                                .spacing([14.0, 12.0])
                                .show(ui, |ui| {
                                    // Connection name / group.
                                    ui.vertical(|ui| {
                                        modal_field_label(ui, "连接名称", &tokens);
                                        ui.add(
                                            egui::TextEdit::singleline(&mut draft.name)
                                                .desired_width(field_width)
                                                .hint_text("例如：本地开发库"),
                                        );
                                    });
                                    ui.vertical(|ui| {
                                        modal_field_label(ui, "分组", &tokens);
                                        ui.add(
                                            egui::TextEdit::singleline(&mut draft.group)
                                                .desired_width(field_width)
                                                .hint_text("可选"),
                                        );
                                    });
                                    ui.end_row();

                                    ui.vertical(|ui| {
                                        modal_field_label(ui, "环境", &tokens);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            for (value, label) in [
                                                ("dev", "开发"),
                                                ("test", "测试"),
                                                ("prod", "生产"),
                                            ] {
                                                if ui
                                                    .selectable_label(
                                                        draft.environment == value,
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    draft.environment = value.into();
                                                }
                                            }
                                        });
                                    });
                                    ui.end_row();

                                    if draft.kind != ConnectionKind::Sqlite {
                                        ui.vertical(|ui| {
                                            modal_field_label(
                                                ui,
                                                if draft.kind == ConnectionKind::Mssql {
                                                    "主机 / host\\实例名"
                                                } else {
                                                    "主机"
                                                },
                                                &tokens,
                                            );
                                            ui.add(
                                                egui::TextEdit::singleline(&mut draft.host)
                                                    .desired_width(field_width)
                                                    .hint_text(if draft.kind
                                                        == ConnectionKind::Mssql
                                                    {
                                                        "127.0.0.1 或 192.168.0.52\\SQLEXPRESS"
                                                    } else {
                                                        "127.0.0.1"
                                                    }),
                                            );
                                        });
                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "端口", &tokens);
                                            ui.add(
                                                egui::TextEdit::singleline(&mut draft.port)
                                                    .desired_width(field_width)
                                                    .hint_text("3306 / 1433"),
                                            );
                                        });
                                        ui.end_row();

                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "用户名", &tokens);
                                            ui.add(
                                                egui::TextEdit::singleline(&mut draft.user)
                                                    .desired_width(field_width),
                                            );
                                        });
                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "密码", &tokens);
                                            ui.add(
                                                egui::TextEdit::singleline(&mut draft.password)
                                                    .password(true)
                                                    .desired_width(field_width),
                                            );
                                        });
                                        ui.end_row();

                                        if draft.kind == ConnectionKind::Mssql {
                                            ui.vertical(|ui| {
                                                modal_field_label(ui, "实例名（可选）", &tokens);
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut draft.instance,
                                                    )
                                                    .desired_width(field_width)
                                                    .hint_text("如 SQLEXPRESS"),
                                                );
                                            });
                                            ui.vertical(|ui| {
                                                modal_field_label(ui, "数据库", &tokens);
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut draft.database,
                                                    )
                                                    .desired_width(field_width)
                                                    .hint_text("可选"),
                                                );
                                            });
                                            ui.end_row();
                                        } else {
                                            ui.vertical(|ui| {
                                                modal_field_label(ui, "数据库", &tokens);
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut draft.database,
                                                    )
                                                    .desired_width(field_width)
                                                    .hint_text("可选"),
                                                );
                                            });
                                            ui.vertical(|ui| {
                                                modal_field_label(ui, "连接安全", &tokens);
                                                ui.checkbox(&mut draft.tls, "使用 TLS");
                                            });
                                            ui.end_row();
                                        }

                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "密码保存", &tokens);
                                            ui.checkbox(&mut draft.save_password, "保存到本地");
                                        });
                                        ui.end_row();

                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "服务器显示名（可选）", &tokens);
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut draft.server_name,
                                                )
                                                .desired_width(field_width)
                                                .hint_text("例如：生产主库"),
                                            );
                                        });
                                        ui.vertical(|ui| {
                                            modal_field_label(ui, "访问模式", &tokens);
                                            ui.checkbox(
                                                &mut draft.read_only,
                                                "只读连接（禁止编辑 / DDL）",
                                            );
                                        });
                                        ui.end_row();
                                    }
                                });
                            if draft.kind == ConnectionKind::Sqlite {
                                ui.add_space(12.0);
                                modal_field_label(ui, "数据库文件", &tokens);
                                let browse_width = 72.0;
                                let input_width =
                                    (ui.available_width() - browse_width - 8.0).max(180.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    ui.add(
                                        egui::TextEdit::singleline(&mut draft.file_path)
                                            .desired_width(input_width)
                                            .hint_text("选择或粘贴 .db / .sqlite 文件路径"),
                                    );
                                    if pane_button(
                                        ui,
                                        "浏览…",
                                        PaneButtonKind::Default,
                                        true,
                                        &tokens,
                                    )
                                    .clicked()
                                    {
                                        browse = true;
                                    }
                                });
                                ui.add_space(12.0);
                                modal_field_label(ui, "访问模式", &tokens);
                                ui.checkbox(
                                    &mut draft.read_only,
                                    "只读连接（禁止编辑 / DDL）",
                                );
                            }
                            ui.add_space(10.0);
                            if let Some(error) = &draft.error {
                                modal_error(ui, error, &tokens);
                                ui.add_space(6.0);
                            }
                            if let Some((ok, message)) = &draft.test_result {
                                let color = if *ok {
                                    tokens.status.success
                                } else {
                                    tokens.status.danger
                                };
                                egui::Frame::new()
                                    .fill(mix_color(tokens.surface.canvas, color, 0.08))
                                    .stroke(egui::Stroke::new(
                                        1.0,
                                        mix_color(tokens.surface.canvas, color, 0.30),
                                    ))
                                    .corner_radius(7)
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.painter().circle_filled(
                                                ui.cursor().min
                                                    + egui::vec2(4.0, 8.0),
                                                3.5,
                                                color,
                                            );
                                            ui.add_space(10.0);
                                            ui.label(
                                                egui::RichText::new(message)
                                                    .size(11.0)
                                                    .color(color),
                                            );
                                        });
                                    });
                                ui.add_space(8.0);
                            }
                            if draft.kind == ConnectionKind::Sqlite {
                                modal_note(
                                    ui,
                                    "连接配置保存在本地元数据库；SQLite 连接直接使用本地数据库文件，无需密码。",
                                    &tokens,
                                );
                            } else if draft.kind == ConnectionKind::Mssql {
                                modal_note(
                                    ui,
                                    "连接配置保存在本地元数据库，密码经系统加密后落盘；导出的配置不包含密码。MSSQL 使用 SQL 认证；命名实例需要 SQL Server Browser（UDP 1434），填写实例名后忽略端口。",
                                    &tokens,
                                );
                            } else {
                                modal_note(
                                    ui,
                                    "连接配置保存在本地元数据库，密码经系统加密后落盘；导出的配置不包含密码。勾选保存到本地后，重启无需重新输入密码。",
                                    &tokens,
                                );
                            }
                        });
                    });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(ui, "保存", PaneButtonKind::Primary, true, &tokens).clicked() {
                        save = true;
                    }
                    if pane_button(ui, "测试连接", PaneButtonKind::Default, true, &tokens)
                        .on_hover_text("使用当前填写的参数测试连接，不保存")
                        .clicked()
                    {
                        test = true;
                    }
                });
            });
        if modal_response.should_close() {
            close = true;
        }

        if let Some(kind) = new_kind {
            let mut next = ConnectionDraft::for_kind(kind);
            if !draft.name.is_empty() {
                next.name = draft.name.clone();
            }
            next.group = draft.group.clone();
            next.environment = draft.environment.clone();
            if !draft.file_path.is_empty() {
                next.file_path = draft.file_path.clone();
            }
            next.save_password = draft.save_password;
            draft = next;
        }
        if browse {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("SQLite 数据库", &["db", "sqlite", "sqlite3"])
                .set_title("选择 SQLite 数据库文件")
                .pick_file()
            {
                let canonical = std::fs::canonicalize(&path).unwrap_or(path);
                draft.file_path = canonical.to_string_lossy().to_string();
                if draft.name.trim().is_empty() {
                    draft.name = canonical
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or("SQLite")
                        .to_string();
                }
                draft.error = None;
                draft.test_result = None;
            }
        }
        if test && !save {
            self.new_connection_draft = Some(draft);
            let mut draft = self.new_connection_draft.take().unwrap();
            self.test_connection_draft(&mut draft);
            self.new_connection_draft = Some(draft);
            return;
        }
        if save {
            let _ = self.apply_new_connection(draft);
            return;
        }
        if close {
            self.show_new_connection_dialog = false;
            self.new_connection_draft = None;
        } else {
            self.new_connection_draft = Some(draft);
        }
    }

    fn show_settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let fresh = self.settings_draft.is_none();
        if fresh {
            self.settings_category = SettingsCategory::General;
            self.shortcut_capture = None;
            self.settings_notice.clear();
            self.settings_error.clear();
            self.snippet_editor = None;
            self.snippet_dialect_filter = None;
            self.snippet_group_filter = "any".into();
            self.snippet_search.clear();
            self.snippet_pending_import = None;
            self.snippet_message.clear();
        }
        let tokens = Tokens::of(ctx);
        let faint = faint_color(self.dark);
        let mut draft = self.settings_draft.take().unwrap_or_else(|| self.settings.clone());
        let mut category = self.settings_category;
        let mut shortcut_capture = self.shortcut_capture;
        let mut notice = self.settings_notice.clone();
        let mut error = self.settings_error.clone();
        let data_dir = self.data_dir.clone();
        let mut snippet_editor = self.snippet_editor.take();
        let mut snippet_dialect_filter = self.snippet_dialect_filter;
        let mut snippet_group_filter = std::mem::take(&mut self.snippet_group_filter);
        let mut snippet_search = std::mem::take(&mut self.snippet_search);
        let mut snippet_pending_import = self.snippet_pending_import.take();
        let mut snippet_message = std::mem::take(&mut self.snippet_message);
        let mut check_update = false;
        let mut open_data_dir = false;
        let mut backup_data = false;
        let mut restore_data = false;
        let mut reset_all_data = false;
        let mut clear_history = false;
        let mut copy_stats = false;
        let mut save = false;
        let mut cancel = false;
        let mut restore_defaults = false;
        let header_line = format!(
            "连接 {} 个 · 历史 {} 条 · 设置 1 项 · 元数据库 {:.1} KB",
            self.connections.list().len(),
            self.history.len(),
            settings_data_bytes(&data_dir) as f64 / 1024.0
        );
        let stats_json = serde_json::json!({
            "exportedAt": dbcraft_storage::iso8601_now(),
            "connections": self.connections.list().len(),
            "history": self.history.len(),
            "settings": 1,
            "databaseBytes": settings_data_bytes(&data_dir),
        })
        .to_string();

        if let Some(index) = shortcut_capture {
            if let Some(result) = capture_shortcut_key(ctx) {
                if let Some(accelerator) = result {
                    let mut values = draft.shortcuts.entries_mut();
                    if let Some((_, _, value)) = values.get_mut(index) {
                        **value = accelerator;
                    }
                }
                shortcut_capture = None;
            }
        }

        egui::Modal::new(egui::Id::unique("settings-modal"))
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.overlay)
                    .stroke(egui::Stroke::new(
                        1.0,
                        mix_color(tokens.border.default, tokens.border.strong, 0.45),
                    ))
                    .corner_radius(14.0)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ctx, |ui| {
                ui.set_width(1080.0);
                if shortcut_capture.is_none()
                    && ctx.input(|input| input.key_pressed(egui::Key::Escape))
                {
                    cancel = true;
                }

                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 14,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_max_width((ui.available_width() - 44.0).max(200.0));
                                ui.label(
                                    egui::RichText::new("设置")
                                        .strong()
                                        .size(16.0)
                                        .color(tokens.text.strong),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(
                                        "设置保存在本地元数据库中，重启后仍然有效。",
                                    )
                                    .size(11.0)
                                    .color(faint),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Min),
                                |ui| {
                                    if toolbar_icon_button(ui, "关闭", false, |p, rect, color| {
                                        Icon::Close.paint(p, rect, color);
                                    })
                                    .clicked()
                                    {
                                        cancel = true;
                                    }
                                },
                            );
                        });
                    });
                let (header_sep, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(header_sep, 0.0, tokens.border.default);

                let body_height = 540.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let (nav_rect, _) = ui.allocate_exact_size(
                        egui::vec2(180.0, body_height),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(nav_rect, 0.0, tokens.surface.panel);
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(nav_rect.right() - 1.0, nav_rect.top()),
                            egui::vec2(1.0, body_height),
                        ),
                        0.0,
                        tokens.border.default,
                    );
                    let nav_inner = nav_rect.shrink2(egui::vec2(12.0, 12.0));
                    let nav_clip = ui.clip_rect().intersect(nav_rect);
                    let mut nav_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(nav_inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    nav_ui.set_clip_rect(nav_clip);
                    nav_ui.spacing_mut().item_spacing.y = 2.0;
                    for option in SettingsCategory::ALL {
                        if settings_nav_item(
                            &mut nav_ui,
                            option.label(),
                            category == option,
                            &tokens,
                        )
                        .clicked()
                        {
                            category = option;
                            shortcut_capture = None;
                            error.clear();
                        }
                    }

                    let content_rect = egui::Rect::from_min_max(
                        egui::pos2(nav_rect.right(), nav_rect.top()),
                        egui::pos2(ui.max_rect().right(), nav_rect.bottom()),
                    );
                    let content_inner = content_rect.shrink2(egui::vec2(18.0, 16.0));
                    let content_clip = ui.clip_rect().intersect(content_rect);
                    let mut content_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(content_inner)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    content_ui.set_clip_rect(content_clip);
                    egui::ScrollArea::vertical()
                        .id_salt("settings-content-scroll")
                        .max_height(content_inner.height())
                        .auto_shrink([false, false])
                        .show(&mut content_ui, |ui| {
                            ui.set_width(ui.available_width());
                            match category {
                                SettingsCategory::General => {
                                    settings_field_label(ui, "主题", &tokens);
                                    settings_select(
                                        ui,
                                        "settings-theme",
                                        260.0,
                                        &mut draft.theme,
                                        &[
                                            (ThemeMode::Dark, "深色"),
                                            (ThemeMode::Light, "浅色"),
                                            (ThemeMode::System, "跟随系统"),
                                        ],
                                    );
                                    settings_note(
                                        ui,
                                        "切换界面深色 / 浅色主题，保存后立即生效。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Editor => {
                                    settings_field_label(ui, "编辑器字号", &tokens);
                                    settings_select(
                                        ui,
                                        "settings-editor-font-size",
                                        260.0,
                                        &mut draft.editor_font_size,
                                        &[
                                            (12, "12 px"),
                                            (13, "13 px"),
                                            (14, "14 px"),
                                            (16, "16 px"),
                                        ],
                                    );
                                    settings_field_label(ui, "编辑器字体", &tokens);
                                    let font_labels = [
                                        ("default", "默认（Cascadia Code）"),
                                        ("consolas", "Consolas"),
                                        ("cascadia", "Cascadia Code"),
                                        ("jetbrains", "JetBrains Mono"),
                                    ];
                                    let current_font = font_labels
                                        .iter()
                                        .find(|(value, _)| *value == draft.editor_font_family)
                                        .map(|(_, label)| *label)
                                        .unwrap_or("默认（Cascadia Code）");
                                    egui::ComboBox::from_id_salt("settings-editor-font-family")
                                        .selected_text(current_font)
                                        .width(260.0)
                                        .show_ui(ui, |ui| {
                                            for (value, label) in font_labels {
                                                ui.selectable_value(
                                                    &mut draft.editor_font_family,
                                                    value.to_string(),
                                                    label,
                                                );
                                            }
                                        });
                                    settings_field_label(ui, "Tab 宽度", &tokens);
                                    settings_select(
                                        ui,
                                        "settings-editor-tab-size",
                                        260.0,
                                        &mut draft.editor_tab_size,
                                        &[(2, "2"), (4, "4"), (8, "8")],
                                    );
                                    settings_field_label(
                                        ui,
                                        "格式化关键字大小写",
                                        &tokens,
                                    );
                                    settings_select(
                                        ui,
                                        "settings-sql-keyword-case",
                                        260.0,
                                        &mut draft.sql_keyword_case,
                                        &[
                                            (SqlKeywordCase::Upper, "大写"),
                                            (SqlKeywordCase::Lower, "小写"),
                                            (SqlKeywordCase::Preserve, "保持原样"),
                                        ],
                                    );
                                    settings_note(
                                        ui,
                                        "字号与字体保存后立即应用到编辑器；Tab 宽度用于新打开的编辑器和缩进行为。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Completion => {
                                    ui.checkbox(
                                        &mut draft.completion_enabled,
                                        "启用 SQL 补全",
                                    );
                                    settings_note(
                                        ui,
                                        "SQL 片段也属于补全；关闭后补全弹层与短码直接 Tab 展开都会停用。",
                                        &tokens,
                                    );
                                    let enabled = draft.completion_enabled;
                                    let mut auto_trigger = draft.completion_auto_trigger;
                                    ui.add_enabled(
                                        enabled,
                                        egui::Checkbox::new(
                                            &mut auto_trigger,
                                            "输入时自动弹出补全",
                                        ),
                                    );
                                    if enabled {
                                        draft.completion_auto_trigger = auto_trigger;
                                    }
                                    let mut table_alias =
                                        draft.completion_table_alias;
                                    ui.add_enabled(
                                        enabled,
                                        egui::Checkbox::new(
                                            &mut table_alias,
                                            "FROM/JOIN 表名自动加别名",
                                        ),
                                    );
                                    if enabled {
                                        draft.completion_table_alias = table_alias;
                                    }
                                    settings_field_label(
                                        ui,
                                        "自动补全延迟",
                                        &tokens,
                                    );
                                    let delay_enabled =
                                        draft.completion_enabled && draft.completion_auto_trigger;
                                    let mut delay = draft.completion_delay_ms;
                                    ui.add_enabled_ui(delay_enabled, |ui| {
                                        settings_select(
                                            ui,
                                            "settings-completion-delay",
                                            260.0,
                                            &mut delay,
                                            &[
                                                (0, "立即"),
                                                (100, "100 ms"),
                                                (300, "300 ms"),
                                                (500, "500 ms"),
                                            ],
                                        );
                                    });
                                    if delay_enabled {
                                        draft.completion_delay_ms = delay;
                                    }
                                    settings_note(
                                        ui,
                                        "关闭自动弹出后仍可用快捷键手动触发补全；延迟档位用于自动触发节奏。",
                                        &tokens,
                                    );
                                    settings_field_label(ui, "补全置顶", &tokens);
                                    settings_note(
                                        ui,
                                        "置顶名称在补全候选中始终排在最前（不区分大小写），保存后对新标签生效。",
                                        &tokens,
                                    );
                                    let mut remove_pin = None;
                                    for (index, label) in
                                        draft.pinned_completions.iter_mut().enumerate()
                                    {
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(label)
                                                    .desired_width(240.0)
                                                    .hint_text("例如 users 或 count"),
                                            );
                                            if ui.small_button("删除").clicked() {
                                                remove_pin = Some(index);
                                            }
                                        });
                                    }
                                    if let Some(index) = remove_pin {
                                        draft.pinned_completions.remove(index);
                                    }
                                    if ui.button("添加置顶").clicked() {
                                        draft.pinned_completions.push(String::new());
                                    }
                                }
                                SettingsCategory::Snippets => {
                                    show_settings_snippets(
                                        ui,
                                        &mut draft.custom_snippets,
                                        &tokens,
                                        &mut snippet_editor,
                                        &mut snippet_dialect_filter,
                                        &mut snippet_group_filter,
                                        &mut snippet_search,
                                        &mut snippet_pending_import,
                                        &mut snippet_message,
                                    );
                                }
                                SettingsCategory::History => {
                                    settings_field_label(
                                        ui,
                                        "查询历史保留条数",
                                        &tokens,
                                    );
                                    settings_select(
                                        ui,
                                        "settings-history-retention",
                                        260.0,
                                        &mut draft.history_limit,
                                        &[
                                            (1000, "1000 条"),
                                            (5000, "5000 条"),
                                            (10_000, "10000 条"),
                                            (50_000, "50000 条"),
                                            (0, "不限制"),
                                        ],
                                    );
                                    settings_note(
                                        ui,
                                        "超出保留条数后按最后执行时间淘汰；修改在下次写入历史时生效。选择「不限制」后不会自动淘汰，超过 50,000 条时搜索可能变慢。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.history_enabled,
                                        "记录查询历史",
                                    );
                                    settings_note(
                                        ui,
                                        "关闭后新执行的查询不再写入历史；已有记录保留，可随时在历史面板清理。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.history_dedupe,
                                        "60 秒内相同 SQL 合并为一条",
                                    );
                                    settings_note(
                                        ui,
                                        "开启后同连接同 SQL 在 60 秒内重复执行只保留一条并累计执行次数；关闭后每次都单独记录。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.history_mask,
                                        "历史默认脱敏显示",
                                    );
                                    settings_note(
                                        ui,
                                        "开启后列表与右侧预览把 `password` / `token` 等赋值字面量显示为 `***`；搜索仍匹配原文。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Execution => {
                                    settings_field_label(ui, "查询超时", &tokens);
                                    settings_select(
                                        ui,
                                        "settings-query-timeout",
                                        260.0,
                                        &mut draft.query_timeout_secs,
                                        &[
                                            (0, "不自动取消"),
                                            (10, "10 秒"),
                                            (30, "30 秒"),
                                            (60, "60 秒"),
                                            (120, "120 秒"),
                                        ],
                                    );
                                    settings_note(
                                        ui,
                                        "超时后复用取消逻辑；SQLite 会断开会话，需要点「重连」恢复。",
                                        &tokens,
                                    );
                                    let connect_labels = [
                                        (3_000, "3 秒"),
                                        (5_000, "5 秒"),
                                        (8_000, "8 秒"),
                                        (10_000, "10 秒"),
                                        (30_000, "30 秒"),
                                    ];
                                    let connect_text = connect_labels
                                        .iter()
                                        .find(|(value, _)| *value == draft.connect_timeout_ms)
                                        .map(|(_, label)| *label)
                                        .unwrap_or("8 秒");
                                    settings_field_label(
                                        ui,
                                        "连接/测试超时",
                                        &tokens,
                                    );
                                    egui::ComboBox::from_id_salt("settings-connect-timeout")
                                        .selected_text(connect_text)
                                        .width(260.0)
                                        .show_ui(ui, |ui| {
                                            for (value, label) in connect_labels {
                                                ui.selectable_value(
                                                    &mut draft.connect_timeout_ms,
                                                    value,
                                                    label,
                                                );
                                            }
                                        });
                                    settings_note(
                                        ui,
                                        "建立连接与测试连接时的等待上限，超时返回可读错误；修改在下次连接时生效。",
                                        &tokens,
                                    );
                                    settings_field_label(
                                        ui,
                                        "结果最大行数",
                                        &tokens,
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut draft.max_result_rows)
                                            .range(100..=1_000_000)
                                            .speed(100.0),
                                    );
                                    settings_note(
                                        ui,
                                        "查询结果最多保留的行数；导出时也受该上限约束。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Table => {
                                    ui.checkbox(
                                        &mut draft.grid_auto_commit,
                                        "表数据默认自动提交",
                                    );
                                    settings_note(
                                        ui,
                                        "开启后，已有行的修改在停止编辑 800ms 后自动提交；新增行仍需手动提交或关闭自动提交。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.grid_confirm_commit,
                                        "表数据提交前确认",
                                    );
                                    settings_note(
                                        ui,
                                        "每次提交前弹出确认，自动提交时尤其建议开启；每个标签仍可单独切换。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Shortcuts => {
                                    settings_field_label(ui, "快捷键", &tokens);
                                    for (index, (_action, label, value)) in draft
                                        .shortcuts
                                        .entries_mut()
                                        .into_iter()
                                        .enumerate()
                                    {
                                        let capturing = shortcut_capture == Some(index);
                                        ui.horizontal(|ui| {
                                            ui.add_sized(
                                                [170.0, 24.0],
                                                egui::Label::new(label),
                                            );
                                            let button = egui::Button::new(
                                                egui::RichText::new(if capturing {
                                                    "请按下快捷键…（Esc 取消）"
                                                } else {
                                                    value.as_str()
                                                })
                                                .size(12.0)
                                                .color(if capturing {
                                                    tokens.text.strong
                                                } else {
                                                    tokens.text.default
                                                }),
                                            )
                                            .min_size(egui::vec2(220.0, 24.0))
                                            .fill(if capturing {
                                                mix_color(
                                                    tokens.surface.panel,
                                                    tokens.accent.default,
                                                    0.28,
                                                )
                                            } else {
                                                tokens.surface.raised
                                            });
                                            let response = ui
                                                .add(button)
                                                .on_hover_text("点击后直接按下组合键录入")
                                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                                            if response.clicked() {
                                                shortcut_capture = if capturing {
                                                    None
                                                } else {
                                                    Some(index)
                                                };
                                            }
                                        });
                                    }
                                    settings_note(
                                        ui,
                                        "点击快捷键框后直接按下组合键即可录入（Esc 取消）；保存时会自动规范化并检测重复。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Data => {
                                    settings_field_label(
                                        ui,
                                        "本地数据目录",
                                        &tokens,
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(
                                                data_dir.display().to_string(),
                                            )
                                            .size(11.0)
                                            .color(tokens.text.default),
                                        )
                                        .selectable(true),
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("打开数据目录").clicked() {
                                            open_data_dir = true;
                                        }
                                        if ui.button("备份数据…").clicked() {
                                            backup_data = true;
                                        }
                                        if ui.button("恢复备份…").clicked() {
                                            restore_data = true;
                                        }
                                        if ui
                                            .add(
                                                egui::Button::new("重置应用数据…")
                                                    .fill(mix_color(
                                                        tokens.surface.canvas,
                                                        tokens.status.danger,
                                                        0.16,
                                                    )),
                                            )
                                            .clicked()
                                        {
                                            reset_all_data = true;
                                        }
                                    });
                                    settings_note(
                                        ui,
                                        "连接配置、查询历史、草稿与设置保存在此目录；若程序目录不可写会回退到 %LOCALAPPDATA%\\DBCraft。",
                                        &tokens,
                                    );
                                    settings_field_label(ui, "本地统计", &tokens);
                                    ui.label(
                                        egui::RichText::new(&header_line)
                                            .size(11.0)
                                            .color(faint),
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("复制统计").clicked() {
                                            copy_stats = true;
                                        }
                                        if ui.button("清空查询历史").clicked() {
                                            clear_history = true;
                                        }
                                    });
                                    settings_note(
                                        ui,
                                        "备份会复制当前数据目录中的 JSON 配置到所选目录下的 DBCraft 备份子目录。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::ObjectTree => {
                                    ui.checkbox(
                                        &mut draft.show_system_objects,
                                        "显示系统数据库（MySQL / MSSQL）",
                                    )
                                    .on_hover_text(
                                        "显示 information_schema、mysql、performance_schema、sys 中的对象。",
                                    );
                                    settings_note(
                                        ui,
                                        "保存后会重新加载已连接服务器的元数据；对象搜索中的系统对象开关独立于此设置。",
                                        &tokens,
                                    );
                                }
                                SettingsCategory::Update => {
                                    settings_field_label(ui, "更新清单地址", &tokens);
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut draft.update_manifest_url,
                                        )
                                        .desired_width(520.0)
                                        .hint_text("https://example.com/dbcraft-update.json"),
                                    );
                                    settings_note(
                                        ui,
                                        "清单 JSON 字段：version、url（更新程序下载地址）、notes、page_url。",
                                        &tokens,
                                    );
                                    ui.checkbox(
                                        &mut draft.auto_check_updates,
                                        "启动时自动检查更新",
                                    );
                                    if ui.button("检查更新…").clicked() {
                                        check_update = true;
                                    }
                                }
                            }
                            if !notice.is_empty() {
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(&notice)
                                        .size(11.0)
                                        .color(tokens.accent.default),
                                );
                            }
                            if !error.is_empty() {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(&error)
                                        .size(11.0)
                                        .color(tokens.status.danger),
                                );
                            }
                        });
                });

                let (footer_sep, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(footer_sep, 0.0, tokens.border.default);
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if ui.button("取消").clicked() {
                                cancel = true;
                            }
                            if ui.button("恢复默认").clicked() {
                                restore_defaults = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let can_save = draft != self.settings;
                                    let save_button = egui::Button::new(
                                        egui::RichText::new("保存")
                                            .strong()
                                            .color(tokens.text.on_accent),
                                    )
                                    .fill(tokens.accent.active)
                                    .stroke(egui::Stroke::NONE)
                                    .corner_radius(7);
                                    if ui
                                        .add_enabled(can_save, save_button)
                                        .clicked()
                                    {
                                        save = true;
                                    }
                                },
                            );
                        });
                    });
            });

        if restore_defaults {
            draft = AppSettings::default();
            snippet_editor = None;
            snippet_pending_import = None;
            snippet_message.clear();
            notice = "已恢复默认值，点击「保存」后生效。".into();
            error.clear();
        }
        if save {
            let normalized = normalize_snippets(draft.custom_snippets.clone());
            if normalized.len() != draft.custom_snippets.len() {
                error = "片段配置无效：请检查短码、SQL 与方言作用域是否冲突。".into();
                save = false;
            } else {
                match draft.shortcuts.validated() {
                    Ok(shortcuts) => {
                        draft.shortcuts = shortcuts;
                        draft.custom_snippets = normalized;
                    }
                    Err(message) => {
                        error = message;
                        save = false;
                    }
                }
            }
        }
        if backup_data {
            notice = self.backup_data_files();
        }
        if restore_data {
            notice = self.restore_data_files();
            draft = self.settings.clone();
            snippet_editor = None;
            snippet_pending_import = None;
            snippet_message.clear();
            error.clear();
        }
        if reset_all_data {
            notice = self.reset_all_data();
            draft = self.settings.clone();
            snippet_editor = None;
            snippet_pending_import = None;
            snippet_message.clear();
            error.clear();
        }
        if clear_history {
            let confirmed = rfd::MessageDialog::new()
                .set_title("清空查询历史")
                .set_description("清空全部查询历史？该操作不可撤销。")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes;
            if confirmed {
                self.history.clear();
                self.save_history();
                notice = "查询历史已清空。".into();
            } else {
                notice = "已取消清空历史。".into();
            }
        }
        if copy_stats {
            ctx.copy_text(stats_json);
            notice = "统计已复制到剪贴板。".into();
        }
        if save {
            let previous = self.settings.clone();
            let refresh_metadata =
                draft.show_system_objects != previous.show_system_objects;
            let completion_changed = draft.completion_enabled != previous.completion_enabled
                || draft.completion_auto_trigger != previous.completion_auto_trigger
                || draft.completion_table_alias != previous.completion_table_alias
                || draft.completion_delay_ms != previous.completion_delay_ms;
            let history_mask_changed = draft.history_mask != previous.history_mask;
            let editors_changed = draft.editor_tab_size != previous.editor_tab_size
                || draft.custom_snippets != previous.custom_snippets
                || draft.pinned_completions != previous.pinned_completions;
            self.completion_runtime.update(
                draft.completion_enabled,
                draft.completion_auto_trigger,
                draft.completion_table_alias,
                draft.completion_delay_ms,
            );
            dbcraft_core::set_connect_timeout_ms(draft.connect_timeout_ms as u64);
            self.settings = draft;
            self.save_settings();
            self.apply_theme();
            if editors_changed {
                self.rebuild_all_editors();
            }
            if history_mask_changed {
                self.history_masked = self.settings.history_mask;
            }
            if refresh_metadata {
                self.refresh_all_metadata();
            }
            if completion_changed {
                self.status = "补全设置已更新".into();
            }
            self.settings_draft = None;
            self.shortcut_capture = None;
            self.settings_notice.clear();
            self.settings_error.clear();
            self.snippet_editor = None;
            self.snippet_search.clear();
            self.snippet_pending_import = None;
            self.settings_category = category;
            self.show_settings = false;
        } else if cancel {
            self.settings_draft = None;
            self.shortcut_capture = None;
            self.settings_notice.clear();
            self.settings_error.clear();
            self.snippet_editor = None;
            self.snippet_search.clear();
            self.snippet_pending_import = None;
            self.snippet_message.clear();
            self.show_settings = false;
        } else {
            self.settings_draft = Some(draft);
            self.settings_category = category;
            self.shortcut_capture = shortcut_capture;
            self.settings_notice = notice;
            self.settings_error = error;
            self.snippet_editor = snippet_editor;
            self.snippet_dialect_filter = snippet_dialect_filter;
            self.snippet_group_filter = snippet_group_filter;
            self.snippet_search = snippet_search;
            self.snippet_pending_import = snippet_pending_import;
            self.snippet_message = snippet_message;
        }
        if check_update {
            self.start_update_check(true);
        }
        if open_data_dir {
            let _ = std::process::Command::new("explorer")
                .arg(&data_dir)
                .spawn();
        }
    }

    fn refresh_all_metadata(&mut self) {
        for profile in self.connections.list().to_vec() {
            if matches!(profile.kind, ConnectionKind::Mysql | ConnectionKind::Mssql) {
                self.refresh_metadata(profile.id);
            }
        }
    }

    /// Top-bar refresh action: reconnects/refreshes every connection's
    /// object tree and reloads the active table page when there is one.
    fn refresh_all_objects(&mut self) {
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

    fn backup_data_files(&mut self) -> String {
        const FILES: [&str; 4] = [
            "settings.json",
            "history.json",
            "connections.json",
            "drafts.json",
        ];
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
        for name in FILES {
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

    fn restore_data_files(&mut self) -> String {
        const FILES: [&str; 4] = [
            "settings.json",
            "history.json",
            "connections.json",
            "drafts.json",
        ];
        let Some(source_dir) = rfd::FileDialog::new()
            .set_title("选择备份目录")
            .pick_folder()
        else {
            return "已取消恢复。".into();
        };
        let has_any = FILES
            .iter()
            .any(|name| source_dir.join(name).is_file());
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
        for name in FILES {
            let current = self.data_dir.join(name);
            if current.is_file() {
                let _ = std::fs::copy(&current, pre_restore.join(name));
            }
        }
        let mut restored = 0usize;
        for name in FILES {
            let source = source_dir.join(name);
            if !source.is_file() {
                continue;
            }
            if let Err(error) = std::fs::copy(&source, self.data_dir.join(name)) {
                return format!("恢复 {name} 失败：{error}");
            }
            restored += 1;
        }
        self.reload_data_from_disk();
        format!(
            "已恢复 {restored} 个数据文件并重新加载（恢复前备份：{}）",
            pre_restore.display()
        )
    }

    fn reset_all_data(&mut self) -> String {
        const FILES: [&str; 4] = [
            "settings.json",
            "history.json",
            "connections.json",
            "drafts.json",
        ];
        let confirmed = rfd::MessageDialog::new()
            .set_title("重置应用数据")
            .set_description("将删除所有已保存连接、清空查询历史并恢复默认设置。此操作不可撤销。继续吗？")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;
        if !confirmed {
            return "已取消重置。".into();
        }
        for name in FILES {
            let path = self.data_dir.join(name);
            if path.is_file() {
                let _ = std::fs::remove_file(path);
            }
        }
        self.close_all_tabs();
        self.settings = AppSettings::default();
        self.connections = ConnectionStore::default();
        self.history = HistoryStore::default();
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

    fn reload_data_from_disk(&mut self) {
        self.close_all_tabs();
        self.settings = AppSettings::load_or_default(paths::settings_path(&self.data_dir));
        self.settings.normalize();
        self.connections =
            ConnectionStore::load_or_default(paths::connections_path(&self.data_dir));
        self.history = HistoryStore::load_or_default(paths::history_path(&self.data_dir));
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

    fn show_history_window(&mut self, ctx: &egui::Context) {
        if !self.show_history {
            return;
        }
        let tokens = Tokens::of(ctx);
        let faint = faint_color(self.dark);
        let editor_tokens = EditorTokens::of(ctx);
        let mut open = self.show_history;
        let mut search = self.history_search.clone();
        let mut status_filter = self.history_status_filter;
        let mut dialect_filter = self.history_dialect_filter.clone();
        let mut source_filter = self.history_source_filter.clone();
        let mut connection_filter = self.history_connection_filter;
        let mut database_filter = self.history_database_filter.clone();
        let mut sort = self.history_sort;
        let mut time_range = self.history_time_range;
        let mut masked = self.history_masked;
        let mut selected_id = self.history_selected_id;
        let mut limit = self.history_limit;
        let mut notice = self.history_notice.clone();
        let mut copy_text: Option<String> = None;
        let mut insert_entry: Option<HistoryEntry> = None;
        let mut run_entry: Option<HistoryEntry> = None;
        let mut delete_id: Option<u64> = None;
        let mut clear_all = false;
        let mut clear_connection = false;
        let mut export_format: Option<&'static str> = None;
        let mut export_now = false;

        let connection_options: Vec<(u64, String)> = self
            .connections
            .list()
            .iter()
            .map(|profile| (profile.id, profile.name.clone()))
            .collect();
        let dialect_options = ["SQLite", "MySQL", "MSSQL"];
        let source_options = ["编辑器", "表数据"];

        let all_entries = history_entries_filtered(
            &self.history,
            &search,
            status_filter,
            dialect_filter.as_deref(),
            source_filter.as_deref(),
            connection_filter,
            &database_filter,
            sort,
            time_range,
        );
        let filtered_total = all_entries.len();
        let entries: Vec<HistoryEntry> = all_entries.into_iter().take(limit).collect();
        let has_filters = !search.trim().is_empty()
            || status_filter.is_some()
            || dialect_filter.is_some()
            || source_filter.is_some()
            || connection_filter.is_some()
            || !database_filter.trim().is_empty()
            || time_range != HistoryTimeRange::All;

        let default_size = egui::vec2(1080.0, 680.0);
        let pos = *self
            .history_window_pos
            .get_or_insert_with(|| floating_window_default_pos(ctx, default_size));
        let mut drag_delta = egui::Vec2::ZERO;

        let window_response = egui::Window::new("查询历史")
            .id(egui::Id::unique("history-window"))
            .title_bar(false)
            .movable(true)
            .resizable(true)
            .collapsible(false)
            .order(egui::Order::Middle)
            .default_size(default_size)
            .min_size([820.0, 560.0])
            .current_pos(pos)
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                floating_window_block_body_drag(ui, "history-window");
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_width(ui.available_width());
                if !egui::Popup::is_any_open(ctx)
                    && ctx.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    })
                {
                    open = false;
                }

                let mut close_rect = None;
                let header_response = egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 14,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_max_width((ui.available_width() - 44.0).max(200.0));
                                ui.label(
                                    egui::RichText::new("查询历史")
                                        .strong()
                                        .size(16.0)
                                        .color(tokens.text.strong),
                                );
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "单击记录在右侧预览 SQL（语法高亮）；双击或点「插入编辑器」在标签栏打开。当前最多展示 {limit} 条，可按 200 条加载更多。Ctrl+E 可随时打开。"
                                        ))
                                        .size(11.0)
                                        .color(faint),
                                    )
                                    .wrap(),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Min),
                                |ui| {
                                    let close_response = toolbar_icon_button(
                                        ui,
                                        "关闭",
                                        false,
                                        |p, rect, color| {
                                            Icon::Close.paint(p, rect, color);
                                        },
                                    );
                                    close_rect = Some(close_response.rect);
                                    if close_response.clicked() {
                                        open = false;
                                    }
                                },
                            );
                        });
                    });
                let (header_line, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(header_line, 0.0, tokens.border.default);
                drag_delta = floating_window_header_drag(
                    ui,
                    &ModalHeaderMetrics {
                        rect: header_response.response.rect.union(header_line),
                        close_rect,
                    },
                    egui::Id::unique("history-window-header-drag"),
                );

                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 12,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 10.0;

                        egui::Frame::new()
                            .fill(tokens.surface.panel)
                            .stroke(egui::Stroke::new(1.0, tokens.border.default))
                            .corner_radius(7.0)
                            .inner_margin(egui::Margin::symmetric(8, 0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), 28.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let (icon_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(13.0, 13.0),
                                            egui::Sense::hover(),
                                        );
                                        Icon::Search.paint(
                                            ui.painter(),
                                            icon_rect,
                                            tokens.text.muted,
                                        );
                                        ui.add(
                                            egui::TextEdit::singleline(&mut search)
                                                .frame(egui::Frame::NONE)
                                                .hint_text(
                                                    egui::RichText::new("按 SQL 内容搜索…")
                                                        .size(11.0)
                                                        .color(faint),
                                                )
                                                .desired_width(
                                                    ui.available_width().max(20.0),
                                                )
                                                .margin(egui::Margin::symmetric(0, 5)),
                                        );
                                    },
                                );
                            });

                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            // 数据库类型
                            let mut dialect_choice = dialect_filter.clone();
                            egui::ComboBox::from_id_salt("history-dialect")
                                .selected_text(
                                    egui::RichText::new(
                                        dialect_choice.as_deref().unwrap_or("全部类型"),
                                    )
                                    .size(11.0),
                                )
                                .width(84.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(dialect_choice.is_none(), "全部类型")
                                        .clicked()
                                    {
                                        dialect_choice = None;
                                        ui.close();
                                    }
                                    for option in dialect_options {
                                        if ui
                                            .selectable_label(
                                                dialect_choice.as_deref() == Some(option),
                                                option,
                                            )
                                            .clicked()
                                        {
                                            dialect_choice = Some(option.to_string());
                                            ui.close();
                                        }
                                    }
                                });
                            dialect_filter = dialect_choice;

                            // 状态
                            let mut status_choice = status_filter;
                            egui::ComboBox::from_id_salt("history-status")
                                .selected_text(
                                    egui::RichText::new(match status_choice {
                                        None => "全部状态",
                                        Some(true) => "成功",
                                        Some(false) => "失败",
                                    })
                                    .size(11.0),
                                )
                                .width(78.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(status_choice.is_none(), "全部状态")
                                        .clicked()
                                    {
                                        status_choice = None;
                                        ui.close();
                                    }
                                    if ui
                                        .selectable_label(
                                            status_choice == Some(true),
                                            "成功",
                                        )
                                        .clicked()
                                    {
                                        status_choice = Some(true);
                                        ui.close();
                                    }
                                    if ui
                                        .selectable_label(
                                            status_choice == Some(false),
                                            "失败",
                                        )
                                        .clicked()
                                    {
                                        status_choice = Some(false);
                                        ui.close();
                                    }
                                });
                            status_filter = status_choice;

                            // 来源
                            let mut source_choice = source_filter.clone();
                            egui::ComboBox::from_id_salt("history-source")
                                .selected_text(
                                    egui::RichText::new(
                                        source_choice.as_deref().unwrap_or("全部来源"),
                                    )
                                    .size(11.0),
                                )
                                .width(84.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(source_choice.is_none(), "全部来源")
                                        .clicked()
                                    {
                                        source_choice = None;
                                        ui.close();
                                    }
                                    for option in source_options {
                                        if ui
                                            .selectable_label(
                                                source_choice.as_deref() == Some(option),
                                                option,
                                            )
                                            .clicked()
                                        {
                                            source_choice = Some(option.to_string());
                                            ui.close();
                                        }
                                    }
                                });
                            source_filter = source_choice;

                            // 连接
                            let mut connection_choice = connection_filter;
                            let current_connection_label = connection_choice
                                .and_then(|id| {
                                    connection_options
                                        .iter()
                                        .find(|(option, _)| *option == id)
                                        .map(|(_, name)| name.clone())
                                })
                                .or_else(|| {
                                    connection_choice.and_then(|id| {
                                        entries
                                            .iter()
                                            .find(|entry| entry.connection_id == Some(id))
                                            .map(|entry| {
                                                if entry.connection_name.is_empty() {
                                                    format!("连接 {id}（已删除）")
                                                } else {
                                                    format!("{}（已删除）", entry.connection_name)
                                                }
                                            })
                                    })
                                })
                                .unwrap_or_else(|| "全部连接".to_string());
                            egui::ComboBox::from_id_salt("history-connection")
                                .selected_text(
                                    egui::RichText::new(current_connection_label).size(11.0),
                                )
                                .width(110.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(connection_choice.is_none(), "全部连接")
                                        .clicked()
                                    {
                                        connection_choice = None;
                                        ui.close();
                                    }
                                    for (id, name) in &connection_options {
                                        if ui
                                            .selectable_label(
                                                connection_choice == Some(*id),
                                                name,
                                            )
                                            .clicked()
                                        {
                                            connection_choice = Some(*id);
                                            ui.close();
                                        }
                                    }
                                });
                            connection_filter = connection_choice;

                            // 排序
                            let mut sort_choice = sort;
                            egui::ComboBox::from_id_salt("history-sort")
                                .selected_text(
                                    egui::RichText::new(sort_choice.label()).size(11.0),
                                )
                                .width(102.0)
                                .show_ui(ui, |ui| {
                                    for option in HistorySort::ALL {
                                        if ui
                                            .selectable_label(
                                                sort_choice == option,
                                                option.label(),
                                            )
                                            .clicked()
                                        {
                                            sort_choice = option;
                                            ui.close();
                                        }
                                    }
                                });
                            sort = sort_choice;

                            // 时间范围
                            let mut range_choice = time_range;
                            egui::ComboBox::from_id_salt("history-time-range")
                                .selected_text(
                                    egui::RichText::new(range_choice.label()).size(11.0),
                                )
                                .width(96.0)
                                .show_ui(ui, |ui| {
                                    for option in HistoryTimeRange::ALL {
                                        if ui
                                            .selectable_label(
                                                range_choice == option,
                                                option.label(),
                                            )
                                            .clicked()
                                        {
                                            range_choice = option;
                                            ui.close();
                                        }
                                    }
                                });
                            time_range = range_choice;

                            ui.add(
                                egui::TextEdit::singleline(&mut database_filter)
                                    .hint_text(
                                        egui::RichText::new("数据库包含…").size(11.0),
                                    )
                                    .desired_width(104.0)
                                    .margin(egui::Margin::symmetric(6, 4)),
                            );
                            ui.checkbox(
                                &mut masked,
                                egui::RichText::new("脱敏显示")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        });

                        if !notice.is_empty() {
                            ui.label(
                                egui::RichText::new(&notice)
                                    .size(11.0)
                                    .color(tokens.accent.default),
                            );
                        }

                        let footer_height = 1.0 + 20.0 + ui.spacing().interact_size.y;
                        let split_height = (ui.available_height() - footer_height).max(200.0);
                        let mut current_selected = selected_id
                            .and_then(|id| entries.iter().find(|entry| entry.id == id))
                            .or_else(|| entries.first())
                            .cloned();
                        if let Some(selected) = &current_selected {
                            selected_id = Some(selected.id);
                        }

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let total_width = ui.available_width();
                            let list_width =
                                ((total_width - 10.0) * 0.42).max(300.0).min(total_width - 330.0);
                            let preview_width =
                                (total_width - 10.0 - list_width).max(300.0);

                            // Left list
                            let (list_rect, _) = ui.allocate_exact_size(
                                egui::vec2(list_width, split_height),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(list_rect, 8.0, tokens.surface.overlay);
                            ui.painter().rect_stroke(
                                list_rect,
                                8.0,
                                egui::Stroke::new(1.0, tokens.border.default),
                                egui::StrokeKind::Inside,
                            );
                            let list_inner = list_rect.shrink(1.0);
                            let list_clip = ui.clip_rect().intersect(list_rect);
                            let mut list_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(list_inner)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            list_ui.set_clip_rect(list_clip);
                            egui::ScrollArea::vertical()
                                .id_salt("history-list-scroll")
                                .auto_shrink([false, false])
                                .max_height(list_inner.height())
                                .show(&mut list_ui, |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                                    ui.set_width(ui.available_width());
                                    if entries.is_empty() {
                                        ui.add_space(150.0);
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                egui::RichText::new(if has_filters {
                                                    "没有匹配的历史记录"
                                                } else {
                                                    "执行任意 SQL 后，这里会自动保存记录"
                                                })
                                                .size(12.0)
                                                .color(faint),
                                            );
                                        });
                                        return;
                                    }
                                    for entry in &entries {
                                        let is_selected = current_selected
                                            .as_ref()
                                            .is_some_and(|selected| selected.id == entry.id);
                                        let (rect, response) = ui.allocate_exact_size(
                                            egui::vec2(ui.available_width(), 54.0),
                                            egui::Sense::click(),
                                        );
                                        let hovered = response.hovered();
                                        let painter = ui.painter();
                                        if is_selected {
                                            painter.rect_filled(
                                                rect,
                                                0.0,
                                                tokens.surface.raised,
                                            );
                                            painter.rect_filled(
                                                egui::Rect::from_min_size(
                                                    rect.min,
                                                    egui::vec2(2.0, rect.height()),
                                                ),
                                                0.0,
                                                tokens.accent.default,
                                            );
                                        } else if hovered {
                                            painter.rect_filled(
                                                rect,
                                                0.0,
                                                tokens.surface.raised,
                                            );
                                        }
                                        painter.line_segment(
                                            [
                                                egui::pos2(rect.left(), rect.bottom() - 0.5),
                                                egui::pos2(rect.right(), rect.bottom() - 0.5),
                                            ],
                                            egui::Stroke::new(1.0, tokens.border.default),
                                        );
                                        let actions_width = 66.0;
                                        let sql_left = rect.left() + 10.0;
                                        let sql_max =
                                            (rect.width() - 20.0 - actions_width).max(60.0);
                                        let display_sql = if masked {
                                            mask_sensitive_sql(&entry.sql)
                                        } else {
                                            entry.sql.clone()
                                        };
                                        let snippet =
                                            history_snippet(&display_sql, &search, 200);
                                        paint_elided(
                                            painter,
                                            egui::pos2(sql_left, rect.top() + 7.0),
                                            &snippet,
                                            egui::FontId::new(
                                                12.0,
                                                egui::FontFamily::Monospace,
                                            ),
                                            if is_selected {
                                                tokens.text.default
                                            } else {
                                                tokens.text.default
                                            },
                                            sql_max,
                                        );
                                        let meta_font = egui::FontId::new(
                                            10.0,
                                            egui::FontFamily::Proportional,
                                        );
                                        let badge_font = egui::FontId::new(
                                            9.5,
                                            egui::FontFamily::Proportional,
                                        );
                                        let status_color = if entry.success {
                                            tokens.status.success
                                        } else {
                                            tokens.status.danger
                                        };
                                        let mut meta_x = sql_left;
                                        meta_x += paint_badge(
                                            painter,
                                            meta_x,
                                            rect.top() + 35.0,
                                            if entry.success { "成功" } else { "失败" },
                                            status_color,
                                            mix_color(tokens.border.default, status_color, 0.4),
                                            &badge_font,
                                        );
                                        let mut push_meta = |text: String, color: egui::Color32| {
                                            if meta_x > rect.right() - 74.0 {
                                                return;
                                            }
                                            let galley = painter.layout_no_wrap(
                                                text,
                                                meta_font.clone(),
                                                color,
                                            );
                                            let width = galley.size().x;
                                            if meta_x + width > rect.right() - 74.0 {
                                                return;
                                            }
                                            painter.galley(
                                                egui::pos2(meta_x, rect.top() + 29.0),
                                                galley,
                                                color,
                                            );
                                            meta_x += width + 8.0;
                                        };
                                        push_meta(
                                            format_history_time(entry.executed_at_ms),
                                            faint,
                                        );
                                        push_meta(format!("{} ms", entry.duration_ms), faint);
                                        if entry.executions > 1 {
                                            push_meta(
                                                format!("×{} 次", entry.executions),
                                                faint,
                                            );
                                        }
                                        if !entry.dialect.is_empty() {
                                            push_meta(entry.dialect.clone(), faint);
                                        }
                                        if !entry.source.is_empty() {
                                            push_meta(entry.source.clone(), faint);
                                        }
                                        if !entry.connection_name.is_empty() {
                                            push_meta(entry.connection_name.clone(), faint);
                                        }
                                        if let Some(database) = &entry.database_name
                                            && !database.is_empty()
                                        {
                                            push_meta(database.clone(), faint);
                                        }

                                        let action_x = rect.right() - 10.0 - 60.0;
                                        let copy_rect = egui::Rect::from_min_size(
                                            egui::pos2(action_x, rect.center().y - 9.04),
                                            egui::vec2(18.35, 18.08),
                                        );
                                        let play_rect = egui::Rect::from_min_size(
                                            egui::pos2(action_x + 20.0, rect.center().y - 9.04),
                                            egui::vec2(18.35, 18.08),
                                        );
                                        let delete_rect = egui::Rect::from_min_size(
                                            egui::pos2(action_x + 40.0, rect.center().y - 9.04),
                                            egui::vec2(18.35, 18.08),
                                        );
                                        let copy_response = ui.interact(
                                            copy_rect,
                                            ui.scope_id().with(("history-copy", entry.id)),
                                            egui::Sense::click(),
                                        );
                                        let play_response = ui.interact(
                                            play_rect,
                                            ui.scope_id().with(("history-play", entry.id)),
                                            egui::Sense::click(),
                                        );
                                        let delete_response = ui.interact(
                                            delete_rect,
                                            ui.scope_id().with(("history-delete", entry.id)),
                                            egui::Sense::click(),
                                        );
                                        if hovered {
                                            let icon_color = tokens.text.default;
                                            if copy_response.hovered() {
                                                painter.rect_filled(
                                                    copy_rect,
                                                    4.0,
                                                    tokens.border.default,
                                                );
                                            }
                                            Icon::Copy.paint(painter, copy_rect, icon_color);
                                            if play_response.hovered() {
                                                painter.rect_filled(
                                                    play_rect,
                                                    4.0,
                                                    tokens.border.default,
                                                );
                                            }
                                            Icon::TriangleRight.paint(
                                                painter,
                                                play_rect,
                                                icon_color,
                                            );
                                            if delete_response.hovered() {
                                                painter.rect_filled(
                                                    delete_rect,
                                                    4.0,
                                                    tokens.border.default,
                                                );
                                            }
                                            Icon::Close.paint(
                                                painter,
                                                delete_rect,
                                                if delete_response.hovered() {
                                                    tokens.status.danger
                                                } else {
                                                    icon_color
                                                },
                                            );
                                        }
                                        if copy_response
                                            .clone()
                                            .on_hover_text("复制 SQL")
                                            .clicked()
                                        {
                                            copy_text = Some(entry.sql.clone());
                                        }
                                        if play_response
                                            .clone()
                                            .on_hover_text("插入并执行")
                                            .clicked()
                                        {
                                            run_entry = Some(entry.clone());
                                        }
                                        if delete_response
                                            .clone()
                                            .on_hover_text("删除此条")
                                            .clicked()
                                        {
                                            delete_id = Some(entry.id);
                                        }
                                        if response.clicked()
                                            && !copy_response.hovered()
                                            && !play_response.hovered()
                                            && !delete_response.hovered()
                                        {
                                            selected_id = Some(entry.id);
                                            current_selected = Some(entry.clone());
                                        }
                                        if response.double_clicked() {
                                            selected_id = Some(entry.id);
                                            current_selected = Some(entry.clone());
                                            insert_entry = Some(entry.clone());
                                        }
                                    }
                                });

                            // Right preview
                            let (preview_rect, _) = ui.allocate_exact_size(
                                egui::vec2(preview_width, split_height),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(preview_rect, 8.0, tokens.surface.canvas);
                            ui.painter().rect_stroke(
                                preview_rect,
                                8.0,
                                egui::Stroke::new(1.0, tokens.border.default),
                                egui::StrokeKind::Inside,
                            );
                            let preview_inner =
                                preview_rect.shrink2(egui::vec2(12.0, 10.0));
                            let preview_clip = ui.clip_rect().intersect(preview_rect);
                            let mut preview_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(preview_inner)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            preview_ui.set_clip_rect(preview_clip);
                            preview_ui.set_width(preview_inner.width());
                            if let Some(entry) = &current_selected {
                                preview_ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(9.0, 4.0);
                                    let status_color = if entry.success {
                                        tokens.status.success
                                    } else {
                                        tokens.status.danger
                                    };
                                    egui::Frame::new()
                                        .fill(mix_color(
                                            tokens.surface.canvas,
                                            status_color,
                                            0.12,
                                        ))
                                        .corner_radius(999.0)
                                        .inner_margin(egui::Margin::symmetric(7, 2))
                                        .show(ui, |ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0;
                                            ui.label(
                                                egui::RichText::new(if entry.success {
                                                    "成功"
                                                } else {
                                                    "失败"
                                                })
                                                .size(10.0)
                                                .color(status_color),
                                            );
                                        });
                                    let mut meta = |text: String| {
                                        ui.label(
                                            egui::RichText::new(text)
                                                .size(10.0)
                                                .color(faint),
                                        );
                                    };
                                    meta(format_history_time(entry.executed_at_ms));
                                    meta(format!(
                                        "{} ms{}",
                                        entry.duration_ms,
                                        if entry.executions > 1 {
                                            format!(" · ×{} 次", entry.executions)
                                        } else {
                                            String::new()
                                        }
                                    ));
                                    if !entry.dialect.is_empty() {
                                        meta(entry.dialect.clone());
                                    }
                                    if !entry.source.is_empty() {
                                        meta(entry.source.clone());
                                    }
                                    if let Some(database) = &entry.database_name
                                        && !database.is_empty()
                                    {
                                        meta(database.clone());
                                    }
                                    if !entry.connection_name.is_empty() {
                                        meta(entry.connection_name.clone());
                                    }
                                    if masked {
                                        egui::Frame::new()
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                tokens.border.strong,
                                            ))
                                            .corner_radius(4.0)
                                            .inner_margin(egui::Margin::symmetric(5, 1))
                                            .show(ui, |ui| {
                                                ui.spacing_mut().item_spacing.x = 0.0;
                                                ui.label(
                                                    egui::RichText::new("脱敏显示")
                                                        .size(9.5)
                                                        .color(faint),
                                                );
                                            });
                                    }
                                });
                                preview_ui.add_space(6.0);
                                let code_height = (preview_ui.available_height() - 38.0).max(120.0);
                                let (code_rect, _) = preview_ui.allocate_exact_size(
                                    egui::vec2(preview_ui.available_width(), code_height),
                                    egui::Sense::hover(),
                                );
                                preview_ui.painter().rect_filled(
                                    code_rect,
                                    6.0,
                                    tokens.surface.overlay,
                                );
                                preview_ui.painter().rect_stroke(
                                    code_rect,
                                    6.0,
                                    egui::Stroke::new(1.0, tokens.border.default),
                                    egui::StrokeKind::Inside,
                                );
                                let code_inner = code_rect.shrink2(egui::vec2(12.0, 10.0));
                                let code_clip =
                                    preview_ui.clip_rect().intersect(code_rect);
                                let mut code_ui = preview_ui.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(code_inner)
                                        .layout(egui::Layout::top_down(egui::Align::Min)),
                                );
                                code_ui.set_clip_rect(code_clip);
                                let display_sql = if masked {
                                    mask_sensitive_sql(&entry.sql)
                                } else {
                                    entry.sql.clone()
                                };
                                let mut font = egui::TextStyle::Monospace.resolve(code_ui.style());
                                font.size = 12.0;
                                let wrap_width = (code_inner.width() - 14.0).max(100.0);
                                let job = sql_preview_job(
                                    &display_sql,
                                    dialect_for_history_label(&entry.dialect),
                                    font,
                                    &editor_tokens,
                                    wrap_width,
                                    Some(search.trim()),
                                );
                                egui::ScrollArea::both()
                                    .id_salt("history-preview-scroll")
                                    .auto_shrink([false, false])
                                    .max_height(code_inner.height())
                                    .show(&mut code_ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(egui::Label::new(job).selectable(true));
                                    });
                                preview_ui.add_space(8.0);
                                preview_ui.horizontal(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            let primary = egui::Button::new(
                                                egui::RichText::new("插入并执行")
                                                    .strong()
                                                    .color(tokens.text.on_accent),
                                            )
                                            .fill(tokens.accent.active)
                                            .stroke(egui::Stroke::NONE)
                                            .corner_radius(7);
                                            if ui.add(primary).clicked() {
                                                run_entry = Some(entry.clone());
                                            }
                                            if ui
                                                .button("插入编辑器")
                                                .on_hover_text("在标签栏打开新标签（双击记录同效）")
                                                .clicked()
                                            {
                                                insert_entry = Some(entry.clone());
                                            }
                                            if ui.button("复制 SQL").clicked() {
                                                copy_text = Some(entry.sql.clone());
                                            }
                                        },
                                    );
                                });
                            } else {
                                preview_ui.add_space(160.0);
                                preview_ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new("从左侧选择一条记录查看 SQL")
                                            .size(12.0)
                                            .color(faint),
                                    );
                                });
                            }
                        });
                    });

                let (footer_line, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(footer_line, 0.0, tokens.border.default);
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 18,
                        right: 18,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if ui.button("关闭").clicked() {
                                open = false;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if ui
                                        .button(
                                            egui::RichText::new("清空全部")
                                                .color(tokens.status.danger),
                                        )
                                        .clicked()
                                    {
                                        clear_all = true;
                                    }
                                    if connection_filter.is_some()
                                        && ui
                                            .button(
                                                egui::RichText::new("清空当前连接")
                                                    .color(tokens.status.danger),
                                            )
                                            .clicked()
                                    {
                                        clear_connection = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            !entries.is_empty(),
                                            egui::Button::new("导出 CSV"),
                                        )
                                        .clicked()
                                    {
                                        export_format = Some("csv");
                                        export_now = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            !entries.is_empty(),
                                            egui::Button::new("导出 SQL"),
                                        )
                                        .clicked()
                                    {
                                        export_format = Some("sql");
                                        export_now = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            !entries.is_empty(),
                                            egui::Button::new("导出 JSON"),
                                        )
                                        .clicked()
                                    {
                                        export_format = Some("json");
                                        export_now = true;
                                    }
                                    if ui.button("刷新").clicked() {
                                        notice = "已刷新".into();
                                    }
                                    if filtered_total >= limit
                                        && limit < 1000
                                        && ui.button("加载更多").clicked()
                                    {
                                        limit = (limit + 200).min(1000);
                                    }
                                },
                            );
                        });
                    });
            });

        if let Some(response) = window_response {
            finish_floating_window(
                ctx,
                &mut self.history_window_pos,
                response.response.rect,
                drag_delta,
            );
        }

        self.show_history = open;
        self.history_search = search;
        self.history_status_filter = status_filter;
        self.history_dialect_filter = dialect_filter;
        self.history_source_filter = source_filter;
        self.history_connection_filter = connection_filter;
        self.history_database_filter = database_filter;
        self.history_sort = sort;
        self.history_time_range = time_range;
        self.history_masked = masked;
        self.history_selected_id = selected_id;
        self.history_limit = limit;

        if let Some(text) = copy_text {
            ctx.copy_text(text);
            notice = "SQL 已复制到剪贴板。".into();
        }
        if let Some(id) = delete_id {
            if self.history.remove(id) {
                self.save_history();
                notice = "已删除该条历史记录。".into();
                if self.history_selected_id == Some(id) {
                    self.history_selected_id = None;
                }
            }
        }
        if let Some(entry) = insert_entry {
            self.show_history = false;
            if let Some(connection_id) = history_connection_id(self, &entry) {
                let sql = entry.sql.clone();
                if let Some(index) = self.create_tab_with_sql(connection_id, sql, false) {
                    let _ = index;
                }
            } else {
                self.status = "请先打开一个数据库".into();
            }
        } else if let Some(entry) = run_entry {
            self.show_history = false;
            if let Some(connection_id) = history_connection_id(self, &entry) {
                let sql = entry.sql.clone();
                self.create_tab_with_sql(connection_id, sql, true);
            } else {
                self.status = "请先打开一个数据库".into();
            }
        }
        if clear_all {
            self.confirm_clear_history = true;
        }
        if clear_connection && let Some(connection_id) = connection_filter {
            self.confirm_clear_history_connection = Some(connection_id);
        }
        if export_now && let Some(format) = export_format {
            let label = match format {
                "json" => "JSON",
                "sql" => "SQL",
                _ => "CSV",
            };
            let entries_for_export: Vec<HistoryEntry> = entries
                .iter()
                .cloned()
                .map(|mut entry| {
                    if masked {
                        entry.sql = mask_sensitive_sql(&entry.sql);
                    }
                    entry
                })
                .collect();
            let content = history_export_contents(&entries_for_export, format);
            let extension = format;
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name(format!("dbcraft-history.{extension}"))
                .add_filter(label, &[extension])
                .save_file()
            {
                match std::fs::write(&path, content) {
                    Ok(()) => {
                        notice = format!("已完成导出：{}", path.display());
                        self.status = format!("历史记录已导出：{}", path.display());
                    }
                    Err(error) => {
                        notice = format!("导出失败：{error}");
                        self.status = format!("导出历史失败：{error}");
                    }
                }
            }
        }
        self.history_notice = notice;
    }

    fn show_clear_history_modal(&mut self, ctx: &egui::Context) {
        let clear_connection = self.confirm_clear_history_connection;
        let clear_all = self.confirm_clear_history;
        if !clear_all && clear_connection.is_none() {
            return;
        }
        let connection_name = clear_connection
            .and_then(|id| self.connections.get(id).map(|profile| profile.name.clone()))
            .unwrap_or_else(|| "当前连接".to_string());
        let title = if clear_connection.is_some() {
            "清空当前连接的查询历史"
        } else {
            "清空查询历史"
        };
        let message = if clear_connection.is_some() {
            format!("将删除「{connection_name}」的全部查询历史，此操作不可撤销。")
        } else {
            "将删除全部查询历史，此操作不可撤销。".to_string()
        };
        let decision = reference_confirm_modal(
            ctx,
            "confirm-clear-history",
            title,
            "",
            520.0,
            "清空",
            |ui, tokens| {
                ui.label(message);
                ui.add_space(10.0);
                modal_note(ui, "清空后无法恢复。", tokens);
            },
        );
        match decision {
            Some(true) => {
                if let Some(connection_id) = clear_connection {
                    self.history.clear_connection(Some(connection_id));
                    self.status = format!("已清空「{connection_name}」的查询历史");
                    self.confirm_clear_history_connection = None;
                } else {
                    self.history = HistoryStore::default();
                    self.status = "已清空查询历史".into();
                    self.confirm_clear_history = false;
                }
                self.save_history();
            }
            Some(false) => {
                self.confirm_clear_history = false;
                self.confirm_clear_history_connection = None;
            }
            None => {}
        }
    }

    fn show_ddl(&mut self, connection_id: u64, table: &TableRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let name = table.name.as_str();
        if profile.kind == ConnectionKind::Mssql {
            let Some(metadata) = self.metadata.get(&connection_id) else {
                self.status = "MSSQL 元数据尚未加载".into();
                return;
            };
            let is_view = metadata.views.iter().any(|view| {
                view.name.eq_ignore_ascii_case(name)
                    && view.database.as_deref() == table.database.as_deref()
                    && view.schema.as_deref() == table.schema.as_deref()
            });
            if is_view {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                if let Some(database) = table.database.as_ref() {
                    config.database = Some(database.clone());
                }
                let object = quote_table_ref(profile.kind, table);
                let ddl = match MssqlSession::connect(config) {
                    Ok(session) => session.execute_params(
                        "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                        &[DbValue::Text(object)],
                    ),
                    Err(error) => Err(error),
                };
                match ddl {
                    Ok(result) => {
                        let ddl = result
                            .rows
                            .first()
                            .and_then(|row| row.first())
                            .map(|value| value.display())
                            .unwrap_or_else(|| "(没有可用的 DDL)".to_string());
                        self.ddl_view = Some(DdlView {
                            title: table.label(),
                            source: "结构来自 OBJECT_DEFINITION".into(),
                            sql: ddl,
                        });
                    }
                    Err(error) => self.status = format!("读取 DDL 失败：{error}"),
                }
            } else if let Some(table_meta) =
                metadata.find_table(table.database.as_deref(), table.schema.as_deref(), &table.name)
            {
                let mut trigger_ddls = Vec::new();
                if !table_meta.triggers.is_empty()
                    && let Some(ServerConfig::Mssql(mut config)) =
                        self.server_configs.get(&connection_id).cloned()
                {
                    if let Some(database) = table.database.as_ref() {
                        config.database = Some(database.clone());
                    }
                    if let Ok(session) = MssqlSession::connect(config) {
                        for trigger in &table_meta.triggers {
                            let object = quote_qualified_table(
                                profile.kind,
                                None,
                                table_meta.schema.as_deref(),
                                &trigger.name,
                            );
                            if let Ok(result) = session.execute_params(
                                "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                                &[DbValue::Text(object)],
                            ) && let Some(ddl) = result
                                .rows
                                .first()
                                .and_then(|row| row.first())
                                .map(DbValue::display)
                                .filter(|ddl| !ddl.trim().is_empty())
                            {
                                trigger_ddls.push(ddl);
                            }
                        }
                    }
                }
                self.ddl_view = Some(DdlView {
                    title: table.label(),
                    source: "结构来自 INFORMATION_SCHEMA / sys 元数据".into(),
                    sql: mssql_table_view_ddl(table_meta, &trigger_ddls),
                });
            } else {
                self.status = "没有找到表的列信息".into();
            }
            return;
        }
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                let Ok(session) = SqliteSession::open(&profile.target) else {
                    self.status = "无法打开数据库读取 DDL".into();
                    return;
                };
                let escaped = name.replace('\'', "''");
                let sql = format!(
                    "SELECT sql FROM sqlite_schema WHERE name = '{escaped}' \
                     ORDER BY CASE type WHEN 'table' THEN 0 WHEN 'view' THEN 1 ELSE 2 END LIMIT 1"
                );
                session.execute(&sql, 10)
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                let is_view = self.metadata.get(&connection_id).is_some_and(|metadata| {
                    metadata.views.iter().any(|view| {
                        view.name.eq_ignore_ascii_case(name)
                            && view.database.as_deref() == table.database.as_deref()
                            && view.schema.as_deref() == table.schema.as_deref()
                    })
                });
                let kind = if is_view { "VIEW" } else { "TABLE" };
                let sql = format!(
                    "SHOW CREATE {kind} {}",
                    quote_qualified_table(
                        profile.kind,
                        table.database.as_deref(),
                        None,
                        &table.name
                    )
                );
                match MysqlSession::connect(config) {
                    Ok(session) => session.execute(&sql, 10),
                    Err(error) => Err(error),
                }
            }
            ConnectionKind::Mssql => {
                self.status = "MSSQL 对象 SQL 尚未接入".into();
                return;
            }
        };
        match result {
            Ok(result) => {
                let index = if profile.kind == ConnectionKind::Mysql {
                    1
                } else {
                    0
                };
                let ddl = result
                    .rows
                    .first()
                    .and_then(|row| row.get(index))
                    .map(|value| value.display())
                    .unwrap_or_else(|| "(没有可用的 DDL)".to_string());
                let source = match profile.kind {
                    ConnectionKind::Sqlite => "结构来自 sqlite_schema",
                    ConnectionKind::Mysql => "结构来自 SHOW CREATE",
                    ConnectionKind::Mssql => "结构来自 MSSQL",
                };
                self.ddl_view = Some(DdlView {
                    title: table.label(),
                    source: source.into(),
                    sql: ddl,
                });
            }
            Err(error) => self.status = format!("读取 DDL 失败：{error}"),
        }
    }

    fn show_trigger_sql(&mut self, connection_id: u64, table: &TableRef, trigger: &str) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                let Ok(session) = SqliteSession::open(&profile.target) else {
                    self.status = "无法打开数据库读取触发器".into();
                    return;
                };
                let escaped = trigger.replace('\'', "''");
                session.execute(
                    &format!(
                        "SELECT sql FROM sqlite_schema \
                         WHERE type = 'trigger' AND name = '{escaped}' LIMIT 1"
                    ),
                    10,
                )
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                let sql = format!(
                    "SHOW CREATE TRIGGER {}",
                    quote_qualified_table(
                        profile.kind,
                        table.database.as_deref(),
                        None,
                        trigger
                    )
                );
                match MysqlSession::connect(config) {
                    Ok(session) => session.execute(&sql, 10),
                    Err(error) => Err(error),
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                if let Some(database) = table.database.as_ref() {
                    config.database = Some(database.clone());
                }
                let object = quote_qualified_table(
                    profile.kind,
                    None,
                    table.schema.as_deref(),
                    trigger,
                );
                match MssqlSession::connect(config) {
                    Ok(session) => session.execute_params(
                        "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                        &[DbValue::Text(object)],
                    ),
                    Err(error) => Err(error),
                }
            }
        };
        match result {
            Ok(result) => {
                let index = if profile.kind == ConnectionKind::Mysql { 2 } else { 0 };
                let sql = result
                    .rows
                    .first()
                    .and_then(|row| row.get(index))
                    .map(|value| value.display())
                    .filter(|sql| !sql.trim().is_empty())
                    .unwrap_or_else(|| "(没有可用的触发器定义)".to_string());
                let source = match profile.kind {
                    ConnectionKind::Sqlite => "定义来自 sqlite_schema",
                    ConnectionKind::Mysql => "定义来自 SHOW CREATE TRIGGER",
                    ConnectionKind::Mssql => "定义来自 OBJECT_DEFINITION",
                };
                self.ddl_view = Some(DdlView {
                    title: format!("触发器 {} · {}", table.label(), trigger),
                    source: source.into(),
                    sql,
                });
            }
            Err(error) => self.status = format!("读取触发器失败：{error}"),
        }
    }

    fn allow_definition_open(&mut self, key: String) -> bool {
        let now = Instant::now();
        if self
            .last_definition_open
            .as_ref()
            .is_some_and(|(last, at)| *last == key && now.duration_since(*at) < Duration::from_millis(400))
        {
            return false;
        }
        self.last_definition_open = Some((key, now));
        true
    }

    /// Opens a DDL result captured in `ddl_view` as a new query tab instead of
    /// a modal, matching the reference app's "定义 · 对象" tab.
    fn open_ddl_tab(&mut self, connection_id: u64, title: String) {
        let Some(view) = self.ddl_view.take() else {
            return;
        };
        let Some(index) = self.create_tab(connection_id) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.editor.load(&view.sql);
            tab.title = title.clone();
            tab.summary = view.source;
            tab.results.clear();
            tab.selected_result = 0;
            tab.error = None;
            tab.current_sql.clear();
            tab.statement_total = 0;
            tab.table = None;
        }
        self.status = format!("已打开 {title}");
    }

    fn show_routine_sql(&mut self, connection_id: u64, routine: &RoutineRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => {
                self.status = "SQLite 不支持存储过程或函数".into();
                return;
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                let sql = format!(
                    "SHOW CREATE {} {}",
                    routine.kind.sql_keyword(),
                    quote_qualified_table(
                        profile.kind,
                        routine.database.as_deref(),
                        None,
                        &routine.name
                    )
                );
                match MysqlSession::connect(config) {
                    Ok(session) => session.execute(&sql, 10),
                    Err(error) => Err(error),
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                if let Some(database) = routine.database.as_ref() {
                    config.database = Some(database.clone());
                }
                let object = quote_qualified_table(
                    profile.kind,
                    None,
                    routine.schema.as_deref(),
                    &routine.name,
                );
                match MssqlSession::connect(config) {
                    Ok(session) => session.execute_params(
                        "SELECT OBJECT_DEFINITION(OBJECT_ID(?)) AS ddl",
                        &[DbValue::Text(object)],
                    ),
                    Err(error) => Err(error),
                }
            }
        };
        match result {
            Ok(result) => {
                let index = if profile.kind == ConnectionKind::Mysql { 2 } else { 0 };
                let sql = result
                    .rows
                    .first()
                    .and_then(|row| row.get(index))
                    .map(|value| value.display())
                    .filter(|sql| !sql.trim().is_empty())
                    .unwrap_or_else(|| {
                        format!("(没有可用的{}定义)", routine.kind.label())
                    });
                let source = match profile.kind {
                    ConnectionKind::Mysql => match routine.kind {
                        RoutineKind::Procedure => "定义来自 SHOW CREATE PROCEDURE",
                        RoutineKind::Function => "定义来自 SHOW CREATE FUNCTION",
                    },
                    ConnectionKind::Mssql => "定义来自 OBJECT_DEFINITION",
                    ConnectionKind::Sqlite => "SQLite 不支持例程",
                };
                self.ddl_view = Some(DdlView {
                    title: format!("{} {}", routine.kind.label(), routine.label()),
                    source: source.into(),
                    sql,
                });
            }
            Err(error) => {
                self.status = format!("读取{}失败：{error}", routine.kind.label());
            }
        }
    }

    fn open_routine_call(&mut self, connection_id: u64, routine: &RoutineRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let sql = match routine_call_sql(profile.kind, routine) {
            Ok(sql) => sql,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let Some(index) = self.create_tab(connection_id) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.editor.load(&sql);
            tab.summary = "例程调用模板".into();
        }
        self.status = format!("已生成{} {} 的调用 SQL", routine.kind.label(), routine.label());
    }

    fn execute_routine_drop(&mut self, connection_id: u64, routine: RoutineRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        let sql = match drop_routine_sql(profile.kind, &routine) {
            Ok(sql) => sql,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        match self.run_admin_sql(connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(connection_id);
                self.status = format!("已删除{} {}", routine.kind.label(), routine.label());
            }
            Err(error) => {
                self.status = format!("删除{}失败：{error}", routine.kind.label());
            }
        }
    }

    fn open_rename_routine_dialog(&mut self, connection_id: u64, routine: RoutineRef) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        if profile.kind == ConnectionKind::Sqlite {
            self.status = "SQLite 不支持存储过程或函数".into();
            return;
        }
        let definition = if profile.kind == ConnectionKind::Mysql {
            let Some(ServerConfig::Mysql(config)) =
                self.server_configs.get(&connection_id).cloned()
            else {
                self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                return;
            };
            let sql = format!(
                "SHOW CREATE {} {}",
                routine.kind.sql_keyword(),
                quote_qualified_table(
                    profile.kind,
                    routine.database.as_deref(),
                    None,
                    &routine.name
                )
            );
            let result = MysqlSession::connect(config).and_then(|session| session.execute(&sql, 10));
            match result {
                Ok(result) => result
                    .rows
                    .first()
                    .and_then(|row| row.get(2))
                    .map(|value| value.display())
                    .filter(|sql| !sql.trim().is_empty()),
                Err(error) => {
                    self.status = format!("读取{}定义失败：{error}", routine.kind.label());
                    return;
                }
            }
        } else {
            None
        };
        if profile.kind == ConnectionKind::Mysql && definition.is_none() {
            self.status = format!("没有可用的{}定义", routine.kind.label());
            return;
        }
        self.rename_routine_dialog = Some(RenameRoutineDraft {
            connection_id,
            new_name: routine.name.clone(),
            routine,
            definition,
            error: None,
        });
    }

    fn rename_routine(&mut self, mut draft: RenameRoutineDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let new_name = draft.new_name.trim().to_string();
        let preview = match rename_routine_sql(
            profile.kind,
            &draft.routine,
            &new_name,
            draft.definition.as_deref(),
        ) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.rename_routine_dialog = Some(draft);
                return;
            }
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => unreachable!(),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MySQL 连接缺少密码，请重新编辑连接".into());
                    self.rename_routine_dialog = Some(draft);
                    return;
                };
                let Some(definition) = draft.definition.as_deref() else {
                    draft.error = Some("缺少例程定义，无法重命名".into());
                    self.rename_routine_dialog = Some(draft);
                    return;
                };
                let renamed = rename_mysql_routine_definition(
                    definition,
                    draft.routine.kind,
                    &new_name,
                );
                let drop = drop_routine_sql(profile.kind, &draft.routine);
                match (renamed, drop) {
                    (Ok(renamed), Ok(drop)) => MysqlSession::connect(config).and_then(|session| {
                        session.execute(&renamed, 10)?;
                        session.execute(&drop, 10)
                    }),
                    (Err(error), _) | (_, Err(error)) => Err(dbcraft_core::DbError::Other(error)),
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(mut config)) =
                    self.server_configs.get(&draft.connection_id).cloned()
                else {
                    draft.error = Some("该 MSSQL 连接缺少密码，请重新编辑连接".into());
                    self.rename_routine_dialog = Some(draft);
                    return;
                };
                if draft.routine.database.is_some() {
                    config.database = draft.routine.database.clone();
                }
                MssqlSession::connect(config).and_then(|session| session.execute(&preview, 10))
            }
        };
        match result {
            Ok(_) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已将{} {} 重命名为 {}",
                    draft.routine.kind.label(),
                    draft.routine.label(),
                    new_name
                );
                self.rename_routine_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error.to_string());
                self.rename_routine_dialog = Some(draft);
            }
        }
    }

    fn show_rename_routine_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rename_routine_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut rename = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = rename_routine_sql(
            kind,
            &draft.routine,
            draft.new_name.trim(),
            draft.definition.as_deref(),
        )
        .ok();
        let title = format!("重命名{}", draft.routine.kind.label());
        let label = draft.routine.kind.label();
        reference_window(title)
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!(
                    "{} {}",
                    label,
                    draft.routine.label()
                ));
                ui.horizontal(|ui| {
                    ui.label("新名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.new_name)
                            .desired_width(300.0)
                            .hint_text("new_routine_name"),
                    );
                });
                if kind == ConnectionKind::Mysql {
                    ui.weak("MySQL 没有重命名语句，将按原定义以新名称重建后再删除旧例程");
                }
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    egui::ScrollArea::vertical()
                        .max_height(140.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(sql).monospace())
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("重命名").clicked() {
                        rename = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });
        if rename {
            self.rename_routine(draft);
        } else if open && !cancelled {
            self.rename_routine_dialog = Some(draft);
        }
    }

    fn show_routine_drop_modal(&mut self, ctx: &egui::Context) {
        let Some((connection_id, routine)) = self.pending_routine_drop.take() else {
            return;
        };
        let title = format!("删除{}", routine.kind.label());
        let subtitle = format!("对象：{}", routine.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-routine",
            &title,
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将删除{}「{}」。",
                    routine.kind.label(),
                    routine.label()
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );
        match decision {
            Some(true) => self.execute_routine_drop(connection_id, routine),
            Some(false) => {}
            None => self.pending_routine_drop = Some((connection_id, routine)),
        }
    }

    fn connect_mssql_admin(&self, connection_id: u64) -> Result<MssqlSession, String> {
        let Some(ServerConfig::Mssql(config)) = self.server_configs.get(&connection_id).cloned()
        else {
            return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into());
        };
        MssqlSession::connect(config).map_err(|error| error.to_string())
    }

    fn run_agent_action(
        &self,
        connection_id: u64,
        action: AgentAction,
        job: &str,
    ) -> Result<(), String> {
        let session = self.connect_mssql_admin(connection_id)?;
        session
            .execute(&mssql_agent_action_sql(action, job), 10)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn show_ddl_window(&mut self, ctx: &egui::Context) {
        let Some(view) = self.ddl_view.take() else {
            return;
        };
        let mut open = true;
        let sql = view.sql.clone();
        let source = view.source.clone();
        reference_window(format!("SQL · {}", view.title))
            .open(&mut open)
            .default_size([760.0, 520.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("复制 SQL").clicked() {
                        ui.ctx().copy_text(sql.clone());
                    }
                    ui.weak(&source);
                });
                ui.separator();
                egui::ScrollArea::both().show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(&sql).monospace()).selectable(true),
                    );
                });
            });
        if open {
            self.ddl_view = Some(view);
        }
    }

    fn show_object_search_window(&mut self, ctx: &egui::Context) {
        if !self.show_object_search {
            return;
        }
        let Some(connection) = self.object_search_profile() else {
            let tokens = Tokens::of(ctx);
            let default_size = egui::vec2(520.0, 132.0);
            let pos = *self
                .object_search_window_pos
                .get_or_insert_with(|| floating_window_default_pos(ctx, default_size));
            let mut open = self.show_object_search;
            let mut drag_delta = egui::Vec2::ZERO;
            let window_response = egui::Window::new("对象搜索")
                .id(egui::Id::unique("object-search-empty-window"))
                .title_bar(false)
                .movable(true)
                .resizable(true)
                .collapsible(false)
                .order(egui::Order::Middle)
                .default_size(default_size)
                .min_size([420.0, 120.0])
                .current_pos(pos)
                .frame(modal_frame(&tokens))
                .show(ctx, |ui| {
                    floating_window_block_body_drag(ui, "object-search-empty-window");
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(ui.available_width());
                    if !egui::Popup::is_any_open(ctx)
                        && ctx.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                        })
                    {
                        open = false;
                    }
                    let mut close_header = false;
                    let header =
                        modal_header_with_metrics(ui, "对象搜索", "", &tokens, &mut close_header);
                    if close_header {
                        open = false;
                    }
                    drag_delta = floating_window_header_drag(
                        ui,
                        &header,
                        egui::Id::unique("object-search-empty-window-header-drag"),
                    );
                    modal_body(ui, |ui| {
                        ui.set_min_height(ui.available_height());
                        ui.add_space(18.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new("请先打开一个数据库连接")
                                    .color(tokens.text.default),
                            );
                        });
                    });
                });
            if let Some(response) = window_response {
                finish_floating_window(
                    ctx,
                    &mut self.object_search_window_pos,
                    response.response.rect,
                    drag_delta,
                );
            }
            self.show_object_search = open;
            return;
        };
        let metadata = self.metadata.get(&connection.id).cloned().unwrap_or_default();
        let preview_dialect = dialect_for_connection_kind(connection.kind);
        let visible_databases = object_search_visible_databases(&connection, &metadata);
        let mut scope = self.object_search_scope;
        let mut selected_database = self.object_search_database.clone();
        let mut effective_database = object_search_effective_database(
            scope,
            selected_database.as_deref(),
            &visible_databases,
            metadata.current_database.as_deref(),
        );
        let mut ignore_case = self.object_search_ignore_case;
        let mut limit = self.object_search_limit;

        let mut open = self.show_object_search;
        let mut query = self.object_search.clone();
        let mut action: Option<SearchAction> = None;
        let mut copy_text: Option<String> = None;
        let mut submit_search = false;
        let mut preview_target = self.object_search_preview_target.clone();
        let mut kinds = self.object_search_kinds;
        let mut collapsed = self.object_search_collapsed;
        let mut search_definitions = self.search_definitions;

        let applied = self
            .object_search_applied
            .clone()
            .filter(|applied| applied.connection_id == connection.id);
        if let Some(applied) = &applied {
            self.poll_definition_search(&applied.context_key);
        }
        let has_applied = applied.is_some();
        let active_query = applied
            .as_ref()
            .map(|applied| applied.query.as_str())
            .unwrap_or("");
        let applied_limit = applied.as_ref().map_or(limit, |applied| applied.limit);
        let active_scope = applied.as_ref().map_or(scope, |applied| applied.scope);
        let active_database = applied
            .as_ref()
            .and_then(|applied| applied.database.as_deref());
        let defining = applied.as_ref().is_some_and(|applied| {
            applied.search_definitions
                && self
                    .definition_search_job
                    .as_ref()
                    .is_some_and(|job| job.context == applied.context_key)
        });

        let mut matches = Vec::new();
        if let Some(applied) = applied.as_ref() {
            for table in &metadata.tables {
                let table_ref = TableRef {
                    database: table.database.clone(),
                    schema: table.schema.clone(),
                    name: table.name.clone(),
                };
                let label = table_ref.label();
                let detail = format!("表 · {} 列", table.columns.len());
                push_object_match_with(
                    &mut matches,
                    &connection,
                    &applied.query,
                    applied.ignore_case,
                    label,
                    detail,
                    SearchTarget::Table(table_ref),
                );
            }
            for view in &metadata.views {
                let table_ref = TableRef {
                    database: view.database.clone(),
                    schema: view.schema.clone(),
                    name: view.name.clone(),
                };
                let label = table_ref.label();
                let detail = format!("视图 · {} 列", view.columns.len());
                push_object_match_with(
                    &mut matches,
                    &connection,
                    &applied.query,
                    applied.ignore_case,
                    label,
                    detail,
                    SearchTarget::View(table_ref),
                );
            }
            for routine in &metadata.routines {
                let routine_ref = RoutineRef {
                    database: routine.database.clone(),
                    schema: routine.schema.clone(),
                    name: routine.name.clone(),
                    kind: routine.kind,
                };
                let label = routine_ref.label();
                let detail = routine.kind.label().to_string();
                push_object_match_with(
                    &mut matches,
                    &connection,
                    &applied.query,
                    applied.ignore_case,
                    label,
                    detail,
                    SearchTarget::Routine(routine_ref),
                );
            }
            for table in metadata.tables.iter().chain(metadata.views.iter()) {
                let table_ref = TableRef {
                    database: table.database.clone(),
                    schema: table.schema.clone(),
                    name: table.name.clone(),
                };
                for trigger in &table.triggers {
                    let label = format!("{}.{}", table_ref.label(), trigger.name);
                    let detail = format!("触发器 · {} {}", trigger.timing, trigger.events);
                    push_object_match_with(
                        &mut matches,
                        &connection,
                        &applied.query,
                        applied.ignore_case,
                        label,
                        detail,
                        SearchTarget::Trigger(table_ref.clone(), trigger.name.clone()),
                    );
                }
            }
            if applied.search_definitions {
                for definition in self.definition_matches.iter().cloned() {
                    if definition.connection_id != connection.id {
                        continue;
                    }
                    let key = search_target_key(definition.connection_id, &definition.target);
                    if let Some(existing) = matches
                        .iter_mut()
                        .find(|item| search_target_key(item.connection_id, &item.target) == key)
                    {
                        existing.definition_matched = true;
                    } else {
                        matches.push(definition);
                    }
                }
            }
            matches.retain(|item| {
                if item.connection_id != connection.id {
                    return false;
                }
                if !applied.kinds[ObjectSearchKind::of(item).index()] {
                    return false;
                }
                if object_match_is_system(item, connection.kind) {
                    return false;
                }
                match applied.scope {
                    ObjectSearchScope::SingleDatabase => applied
                        .database
                        .as_deref()
                        .is_some_and(|database| {
                            object_match_database_name(item, connection.kind) == database
                        }),
                    ObjectSearchScope::AllDatabases => true,
                }
            });
            matches.sort_by(|left, right| {
                ObjectSearchKind::of(left)
                    .index()
                    .cmp(&ObjectSearchKind::of(right).index())
                    .then_with(|| {
                        object_match_rank(left, &applied.query, applied.ignore_case)
                            .cmp(&object_match_rank(right, &applied.query, applied.ignore_case))
                    })
                    .then_with(|| {
                        object_match_database_name(left, connection.kind)
                            .to_lowercase()
                            .cmp(
                                &object_match_database_name(right, connection.kind).to_lowercase(),
                            )
                    })
                    .then_with(|| {
                        object_match_schema(left)
                            .unwrap_or("")
                            .to_lowercase()
                            .cmp(&object_match_schema(right).unwrap_or("").to_lowercase())
                    })
                    .then_with(|| left.label.to_lowercase().cmp(&right.label.to_lowercase()))
            });
        }
        let total_matches = matches.len();
        let truncated = total_matches > applied_limit;
        matches.truncate(applied_limit);

        let search_id = egui::Id::unique("object-search-input");
        if self.focus_object_search {
            ctx.memory_mut(|memory| memory.request_focus(search_id));
            self.focus_object_search = false;
        }
        let mut selected = self.object_search_selected.min(matches.len().saturating_sub(1));
        let mut activate = false;
        let input_focused = ctx.memory(|memory| memory.has_focus(search_id));
        if input_focused {
            let enter =
                ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            if enter {
                submit_search = true;
            }
        }
        if input_focused && !matches.is_empty() {
            let (down, up) = ctx.input_mut(|input| {
                (
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                )
            });
            if down || up {
                let current = matches.iter().position(|item| {
                    Some(object_search_item_key(item).as_str()) == preview_target.as_deref()
                });
                selected = match current {
                    Some(current) if down => (current + 1).min(matches.len() - 1),
                    Some(current) => current.saturating_sub(1),
                    None if down => 0,
                    None => matches.len() - 1,
                };
                preview_target = Some(object_search_item_key(&matches[selected]));
            }
        }
        if preview_target.is_none()
            && !input_focused
            && !active_query.is_empty()
            && let Some(item) = matches.get(selected)
        {
            preview_target = Some(object_search_item_key(item));
        }
        if let Some(item) = matches.get(selected) {
            let key = object_search_item_key(item);
            if preview_target.as_deref() == Some(key.as_str())
                && !matches!(item.target, SearchTarget::Table(_))
            {
                self.ensure_object_preview(item, &key);
            }
        }

        let tokens = Tokens::of(ctx);
        let faint = faint_color(self.dark);
        let connection_name = connection.name.clone();
        let connection_kind = connection.kind;
        let has_procedural = !matches!(connection.kind, ConnectionKind::Sqlite);
        let scope_hint = if visible_databases.len() > 1 {
            format!("可访问 {} 个库", visible_databases.len())
        } else {
            "单库连接".to_string()
        };
        let default_size = egui::vec2(1120.0, 720.0);
        let pos = *self
            .object_search_window_pos
            .get_or_insert_with(|| floating_window_default_pos(ctx, default_size));
        let previews = &self.object_search_previews;
        let editor_tokens = EditorTokens::of(ctx);
        let mut drag_delta = egui::Vec2::ZERO;

        let window_response = egui::Window::new("对象搜索")
            .id(egui::Id::unique("object-search-window"))
            .title_bar(false)
            .movable(true)
            .resizable(true)
            .collapsible(false)
            .order(egui::Order::Middle)
            .default_size(default_size)
            .min_size([820.0, 520.0])
            .current_pos(pos)
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                floating_window_block_body_drag(ui, "object-search-window");
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                ui.set_width(ui.available_width());
                if !egui::Popup::is_any_open(ctx)
                    && ctx.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    })
                {
                    open = false;
                }
                let mut close_header = false;
                let header =
                    modal_header_with_metrics(ui, "对象搜索", "", &tokens, &mut close_header);
                if close_header {
                    open = false;
                }
                drag_delta = floating_window_header_drag(
                    ui,
                    &header,
                    egui::Id::unique("object-search-window-header-drag"),
                );
                modal_body(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    ui.style_mut().visuals.extreme_bg_color = tokens.surface.overlay;
                    ui.style_mut().visuals.widgets.inactive.bg_stroke =
                        egui::Stroke::new(1.0, tokens.border.strong);
                    ui.style_mut().visuals.widgets.hovered.bg_stroke =
                        egui::Stroke::new(1.0, tokens.accent.default);
                    ui.style_mut().visuals.widgets.active.bg_stroke =
                        egui::Stroke::new(1.0, tokens.accent.default);

                    egui::Frame::new()
                        .fill(tokens.surface.panel)
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 8.0;

                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            let (icon_rect, _) = ui.allocate_exact_size(
                                egui::vec2(16.0, 16.0),
                                egui::Sense::hover(),
                            );
                            Icon::Search.paint(ui.painter(), icon_rect, tokens.text.default);
                            ui.label(
                                egui::RichText::new("对象搜索")
                                    .strong()
                                    .color(tokens.text.default),
                            );
                            ui.label(
                                egui::RichText::new(&connection_name)
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("范围")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let all_label = if connection_kind == ConnectionKind::Sqlite {
                                "所有附加库"
                            } else {
                                "所有可见库"
                            };
                            let mut scope_choice = scope;
                            egui::ComboBox::from_id_salt("object-search-scope")
                                .selected_text(
                                    egui::RichText::new(match scope {
                                        ObjectSearchScope::SingleDatabase => "单个数据库",
                                        ObjectSearchScope::AllDatabases => all_label,
                                    })
                                    .size(11.0),
                                )
                                .width(108.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut scope_choice,
                                        ObjectSearchScope::SingleDatabase,
                                        "单个数据库",
                                    );
                                    ui.selectable_value(
                                        &mut scope_choice,
                                        ObjectSearchScope::AllDatabases,
                                        all_label,
                                    );
                                });
                            if scope_choice != scope {
                                scope = scope_choice;
                                if scope == ObjectSearchScope::AllDatabases {
                                    selected_database = None;
                                    effective_database = None;
                                }
                            }
                            if scope == ObjectSearchScope::SingleDatabase {
                                ui.label(
                                    egui::RichText::new("数据库")
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                );
                                let database_label = effective_database
                                    .clone()
                                    .unwrap_or_else(|| "未选择数据库".to_string());
                                let mut chosen_database = None;
                                egui::ComboBox::from_id_salt("object-search-database")
                                    .selected_text(
                                        egui::RichText::new(database_label).size(11.0),
                                    )
                                    .width(132.0)
                                    .show_ui(ui, |ui| {
                                        if visible_databases.is_empty() {
                                            ui.weak("未选择数据库");
                                        }
                                        for database in &visible_databases {
                                            let selected = effective_database.as_deref()
                                                == Some(database.as_str());
                                            if ui
                                                .selectable_label(selected, database)
                                                .clicked()
                                            {
                                                chosen_database = Some(database.clone());
                                            }
                                        }
                                    });
                                if let Some(database) = chosen_database {
                                    selected_database = Some(database.clone());
                                    effective_database = Some(database);
                                }
                            }
                            ui.checkbox(
                                &mut ignore_case,
                                egui::RichText::new("忽略大小写")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                        });

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let button_width = 72.0;
                            let edit_width =
                                (ui.available_width() - button_width - 8.0).max(160.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut query)
                                    .id(search_id)
                                    .hint_text(
                                        "输入对象名、表名、字段名或 SQL 片段（至少 2 个字符，回车搜索）",
                                    )
                                    .desired_width(edit_width)
                                    .margin(egui::Margin::symmetric(10, 5))
                                    .align(egui::Align2::LEFT_CENTER),
                            );
                            if search_button(
                                ui,
                                "搜索",
                                SearchButtonStyle::Primary,
                                Some(Icon::Search),
                                true,
                                &tokens,
                            )
                            .clicked()
                            {
                                submit_search = true;
                            }
                        });

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for kind in ObjectSearchKind::ALL {
                                let index = kind.index();
                                let supported = !matches!(
                                    kind,
                                    ObjectSearchKind::Procedure | ObjectSearchKind::Function
                                ) || has_procedural;
                                let active = kinds[index];
                                if search_chip(ui, kind.label(), active, supported, &tokens)
                                    .clicked()
                                {
                                    kinds[index] = !active;
                                }
                            }
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("匹配")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let mut match_defs = search_definitions;
                            egui::ComboBox::from_id_salt("object-search-match-mode")
                                .selected_text(
                                    egui::RichText::new(if match_defs {
                                        "名称 + 定义"
                                    } else {
                                        "仅名称"
                                    })
                                    .size(11.0),
                                )
                                .width(112.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut match_defs, true, "名称 + 定义");
                                    ui.selectable_value(&mut match_defs, false, "仅名称");
                                });
                            if match_defs != search_definitions {
                                search_definitions = match_defs;
                            }
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("上限")
                                    .size(11.0)
                                    .color(tokens.text.muted),
                            );
                            let mut limit_choice = limit;
                            egui::ComboBox::from_id_salt("object-search-limit")
                                .selected_text(egui::RichText::new(limit.to_string()).size(11.0))
                                .width(64.0)
                                .show_ui(ui, |ui| {
                                    for option in [100usize, 200, 500, 1000] {
                                        ui.selectable_value(
                                            &mut limit_choice,
                                            option,
                                            option.to_string(),
                                        );
                                    }
                                });
                            limit = limit_choice;
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(&scope_hint)
                                            .size(10.0)
                                            .color(faint),
                                    );
                                },
                            );
                        });
                    });

                let (divider, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(divider, 0.0, tokens.border.default);

                let body_height = ui.available_height().max(220.0);
                let total_width = ui.available_width();
                let left_width =
                    (total_width * 0.42).clamp(300.0, (total_width - 281.0).max(300.0));
                let right_width = (total_width - left_width - 1.0).max(200.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_width, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(egui::vec2(left_width, body_height));
                            egui::Frame::new()
                                .fill(tokens.surface.raised)
                                .inner_margin(egui::Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let heading = if !has_applied {
                                            "尚未搜索".to_string()
                                        } else if active_query.trim().is_empty() {
                                            "搜索结果".to_string()
                                        } else if defining {
                                            "正在搜索定义…".to_string()
                                        } else if matches.is_empty() {
                                            "没有结果".to_string()
                                        } else {
                                            format!(
                                                "结果 {} 条{}",
                                                matches.len(),
                                                if truncated { "+" } else { "" }
                                            )
                                        };
                                        ui.label(
                                            egui::RichText::new(heading)
                                                .size(11.0)
                                                .color(tokens.text.muted),
                                        );
                                    });
                                });
                            let (head_line, _) = ui.allocate_exact_size(
                                egui::vec2(left_width, 1.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(head_line, 0.0, tokens.border.default);
                            if truncated {
                                egui::Frame::new()
                                    .fill(mix_color(
                                        tokens.surface.canvas,
                                        tokens.status.warning,
                                        0.10,
                                    ))
                                    .inner_margin(egui::Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "结果已达到上限 {applied_limit} 条，请补充关键字或缩小范围。"
                                            ))
                                            .size(11.0)
                                            .color(tokens.status.warning),
                                        );
                                    });
                                let (warning_line, _) = ui.allocate_exact_size(
                                    egui::vec2(left_width, 1.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter()
                                    .rect_filled(warning_line, 0.0, tokens.border.default);
                            }
                            let list_height = ui.available_height().max(100.0);
                            egui::ScrollArea::vertical()
                                .id_salt("object-search-results")
                                .max_height(list_height)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                                    let row_width = ui.available_width().max(120.0);
                                    ui.set_width(row_width);
                                    if !has_applied {
                                        search_empty_state(
                                            ui,
                                            "输入关键字后按 Enter 或点击「搜索」。",
                                            "输入对象名、表名、字段名或 SQL 片段后按 Enter 或点击搜索。",
                                            &tokens,
                                        );
                                    } else if active_query.trim().is_empty() {
                                        search_empty_state(
                                            ui,
                                            "按名称或定义搜索当前连接中的数据库对象。",
                                            "定义搜索可以按表名、字段名或业务关键字定位存储过程、函数、视图和触发器。",
                                            &tokens,
                                        );
                                    } else if active_scope == ObjectSearchScope::SingleDatabase
                                        && active_database.is_none()
                                    {
                                        search_empty_state(
                                            ui,
                                            "请选择数据库。",
                                            "当前连接没有可搜索的数据库，或元数据尚未加载。",
                                            &tokens,
                                        );
                                    } else if matches.is_empty() {
                                        if defining {
                                            ui.add_space(36.0);
                                            ui.vertical_centered(|ui| {
                                                ui.spinner();
                                                ui.add_space(4.0);
                                                ui.label(
                                                    egui::RichText::new("正在读取数据字典…")
                                                        .size(11.0)
                                                        .color(tokens.text.muted),
                                                );
                                            });
                                        } else {
                                            search_empty_state(
                                                ui,
                                                "未找到匹配对象。",
                                                "可以尝试：打开「名称 + 定义」、勾选更多对象类型或缩短关键字。",
                                                &tokens,
                                            );
                                        }
                                    } else {
                                        for kind in ObjectSearchKind::ALL {
                                            let group: Vec<usize> = matches
                                                .iter()
                                                .enumerate()
                                                .filter(|(_, item)| ObjectSearchKind::of(item) == kind)
                                                .map(|(index, _)| index)
                                                .collect();
                                            if group.is_empty() {
                                                continue;
                                            }
                                            let is_collapsed = collapsed[kind.index()];
                                            let (head_rect, head_response) = ui
                                                .allocate_exact_size(
                                                    egui::vec2(row_width, 22.0),
                                                    egui::Sense::click(),
                                                );
                                            let head_hovered = head_response.hovered();
                                            let painter = ui.painter();
                                            painter.rect_filled(
                                                head_rect,
                                                0.0,
                                                tokens.surface.raised,
                                            );
                                            let chevron_rect = egui::Rect::from_min_size(
                                                egui::pos2(
                                                    head_rect.left() + 8.0,
                                                    head_rect.center().y - 5.0,
                                                ),
                                                egui::vec2(10.0, 10.0),
                                            );
                                            let chevron = if is_collapsed {
                                                Icon::ChevronRight
                                            } else {
                                                Icon::ChevronDown
                                            };
                                            chevron.paint(
                                                painter,
                                                chevron_rect,
                                                if head_hovered {
                                                    tokens.text.default
                                                } else {
                                                    tokens.text.muted
                                                },
                                            );
                                            let head_color = if head_hovered {
                                                tokens.text.default
                                            } else {
                                                tokens.text.muted
                                            };
                                            let label_font = egui::FontId::new(
                                                10.0,
                                                egui::FontFamily::Proportional,
                                            );
                                            let label_width = painter
                                                .layout_no_wrap(
                                                    kind.label().to_string(),
                                                    label_font.clone(),
                                                    head_color,
                                                )
                                                .size()
                                                .x;
                                            painter.text(
                                                egui::pos2(
                                                    head_rect.left() + 22.0,
                                                    head_rect.center().y,
                                                ),
                                                egui::Align2::LEFT_CENTER,
                                                kind.label(),
                                                label_font,
                                                head_color,
                                            );
                                            painter.text(
                                                egui::pos2(
                                                    head_rect.left() + 22.0 + label_width + 6.0,
                                                    head_rect.center().y,
                                                ),
                                                egui::Align2::LEFT_CENTER,
                                                group.len().to_string(),
                                                egui::FontId::new(
                                                    10.0,
                                                    egui::FontFamily::Proportional,
                                                ),
                                                faint,
                                            );
                                            if head_response
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                collapsed[kind.index()] = !is_collapsed;
                                            }
                                            if is_collapsed {
                                                continue;
                                            }
                                            for index in group {
                                                let item = &matches[index];
                                                let item_key = object_search_item_key(item);
                                                let is_selected = index == selected
                                                    && preview_target.as_deref()
                                                        == Some(item_key.as_str());
                                                let (rect, response) = ui.allocate_exact_size(
                                                    egui::vec2(row_width, 46.0),
                                                    egui::Sense::click(),
                                                );
                                                let hovered = response.hovered();
                                                let background = if is_selected {
                                                    mix_color(
                                                        tokens.surface.canvas,
                                                        tokens.accent.default,
                                                        0.10,
                                                    )
                                                } else if hovered {
                                                    tokens.surface.raised
                                                } else {
                                                    egui::Color32::TRANSPARENT
                                                };
                                                let painter = ui.painter();
                                                if background.a() > 0 {
                                                    painter.rect_filled(
                                                        rect,
                                                        0.0,
                                                        background,
                                                    );
                                                }
                                                if is_selected {
                                                    painter.rect_filled(
                                                        egui::Rect::from_min_size(
                                                            rect.min,
                                                            egui::vec2(2.0, rect.height()),
                                                        ),
                                                        0.0,
                                                        tokens.accent.default,
                                                    );
                                                }
                                                let icon_rect = egui::Rect::from_min_size(
                                                    egui::pos2(
                                                        rect.left() + 10.0,
                                                        rect.top() + 8.0,
                                                    ),
                                                    egui::vec2(14.0, 14.0),
                                                );
                                                paint_object_kind_icon(
                                                    painter,
                                                    kind,
                                                    icon_rect,
                                                    tokens.accent.default,
                                                );
                                                let badge_font = egui::FontId::new(
                                                    9.5,
                                                    egui::FontFamily::Proportional,
                                                );
                                                let mut badges: Vec<(
                                                    String,
                                                    egui::Color32,
                                                    egui::Color32,
                                                )> = Vec::new();
                                                let item_database =
                                                    object_match_database_name(item, connection_kind);
                                                if scope == ObjectSearchScope::AllDatabases
                                                    && !item_database.is_empty()
                                                    && !item.label.starts_with(&format!(
                                                        "{item_database}."
                                                    ))
                                                {
                                                    badges.push((
                                                        item_database.to_string(),
                                                        tokens.text.muted,
                                                        tokens.border.strong,
                                                    ));
                                                }
                                                if item.name_matched {
                                                    badges.push((
                                                        "名称".into(),
                                                        tokens.accent.default,
                                                        tokens.accent.default,
                                                    ));
                                                }
                                                if item.definition_matched {
                                                    badges.push((
                                                        "定义".into(),
                                                        tokens.accent.default,
                                                        tokens.accent.default,
                                                    ));
                                                }
                                                let badges_width: f32 = badges
                                                    .iter()
                                                    .map(|(text, _, _)| {
                                                        painter
                                                            .layout_no_wrap(
                                                                text.clone(),
                                                                badge_font.clone(),
                                                                tokens.text.default,
                                                            )
                                                            .size()
                                                            .x
                                                            + 14.0
                                                    })
                                                    .sum();
                                                let name_max = (rect.width()
                                                    - 40.0
                                                    - badges_width)
                                                    .max(48.0);
                                                let name_font = egui::FontId::new(
                                                    12.0,
                                                    egui::FontFamily::Monospace,
                                                );
                                                let name_width = paint_elided(
                                                    painter,
                                                    egui::pos2(
                                                        rect.left() + 30.0,
                                                        rect.top() + 6.0,
                                                    ),
                                                    &item.label,
                                                    name_font,
                                                    tokens.text.default,
                                                    name_max,
                                                );
                                                let mut badge_x =
                                                    rect.left() + 30.0 + name_width + 5.0;
                                                for (text, color, border) in badges {
                                                    badge_x += paint_badge(
                                                        painter,
                                                        badge_x,
                                                        rect.top() + 14.0,
                                                        &text,
                                                        color,
                                                        border,
                                                        &badge_font,
                                                    );
                                                }
                                                let detail_font = egui::FontId::new(
                                                    10.0,
                                                    egui::FontFamily::Proportional,
                                                );
                                                let detail_max = (rect.width() - 40.0).max(40.0);
                                                paint_elided(
                                                    painter,
                                                    egui::pos2(
                                                        rect.left() + 30.0,
                                                        rect.top() + 25.0,
                                                    ),
                                                    &item.detail,
                                                    detail_font,
                                                    tokens.text.muted,
                                                    detail_max,
                                                );
                                                let response = response.on_hover_cursor(
                                                    egui::CursorIcon::PointingHand,
                                                );
                                                if response.clicked() {
                                                    selected = index;
                                                    preview_target = Some(item_key.clone());
                                                    ui.ctx().request_repaint();
                                                }
                                                if response.double_clicked() {
                                                    selected = index;
                                                    preview_target = Some(item_key.clone());
                                                    activate = true;
                                                }
                                            }
                                        }
                                    }
                                });
                        },
                    );
                    let (separator, _) =
                        ui.allocate_exact_size(egui::vec2(1.0, body_height), egui::Sense::hover());
                    ui.painter().rect_filled(separator, 0.0, tokens.border.default);
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_width, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(egui::vec2(right_width, body_height));
                            let selected_item = matches.get(selected).cloned();
                            let Some(item) = selected_item else {
                                preview_empty_state(
                                    ui,
                                    ui.available_rect_before_wrap(),
                                    "选择一个结果查看定义。",
                                    "单击结果预览定义，双击打开定义。",
                                    &tokens,
                                );
                                return;
                            };
                            let kind = ObjectSearchKind::of(&item);
                            let key = object_search_item_key(&item);
                            let is_preview_target =
                                preview_target.as_deref() == Some(key.as_str());
                            let preview = if is_preview_target {
                                previews.get(&key)
                            } else {
                                None
                            };
                            egui::Frame::new()
                                .fill(tokens.surface.panel)
                                .inner_margin(egui::Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            let actions_width = match kind {
                                                ObjectSearchKind::Table => 160.0,
                                                ObjectSearchKind::View => 360.0,
                                                ObjectSearchKind::Trigger => 270.0,
                                                ObjectSearchKind::Procedure
                                                | ObjectSearchKind::Function => 360.0,
                                            };
                                            ui.set_max_width(
                                                (right_width - actions_width).max(120.0),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&item.label)
                                                        .monospace()
                                                        .size(12.0)
                                                        .strong()
                                                        .color(tokens.text.default),
                                                )
                                                .truncate(),
                                            );
                                            ui.add_space(2.0);
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "{} · {}",
                                                    kind.label(),
                                                    item.connection_name
                                                ))
                                                .size(10.0)
                                                .color(tokens.text.muted),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                let has_ddl =
                                                    matches!(preview, Some(Ok(_)));
                                                match &item.target {
                                                    SearchTarget::Table(table) => {
                                                        if search_button(
                                                            ui,
                                                            "复制限定名",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            copy_text =
                                                                Some(item.label.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "查看数据",
                                                            SearchButtonStyle::MiniPrimary,
                                                            None,
                                                            supports_table_page(
                                                                item.connection_kind,
                                                            ),
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action =
                                                                Some(SearchAction::TableData(
                                                                    item.connection_id,
                                                                    table.clone(),
                                                                ));
                                                        }
                                                    }
                                                    SearchTarget::View(table) => {
                                                        if search_button(
                                                            ui,
                                                            "复制限定名",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            copy_text =
                                                                Some(item.label.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "复制 DDL",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                            && let Some(Ok(sql)) = preview
                                                        {
                                                            copy_text = Some(sql.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "在编辑器中打开",
                                                            SearchButtonStyle::MiniPrimary,
                                                            None,
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action = Some(
                                                                SearchAction::OpenDefinition(
                                                                    item.connection_id,
                                                                    item.clone(),
                                                                ),
                                                            );
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "查看数据",
                                                            SearchButtonStyle::Mini,
                                                            None,
                                                            supports_table_page(
                                                                item.connection_kind,
                                                            ),
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action =
                                                                Some(SearchAction::TableData(
                                                                    item.connection_id,
                                                                    table.clone(),
                                                                ));
                                                        }
                                                    }
                                                    SearchTarget::Routine(routine) => {
                                                        if search_button(
                                                            ui,
                                                            "复制限定名",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            copy_text =
                                                                Some(item.label.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "复制 DDL",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                            && let Some(Ok(sql)) = preview
                                                        {
                                                            copy_text = Some(sql.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "在编辑器中打开",
                                                            SearchButtonStyle::MiniPrimary,
                                                            None,
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action = Some(
                                                                SearchAction::OpenDefinition(
                                                                    item.connection_id,
                                                                    item.clone(),
                                                                ),
                                                            );
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "生成调用 SQL",
                                                            SearchButtonStyle::Mini,
                                                            None,
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action =
                                                                Some(SearchAction::GenerateCall(
                                                                    item.connection_id,
                                                                    routine.clone(),
                                                                ));
                                                        }
                                                    }
                                                    SearchTarget::Trigger(_, _) => {
                                                        if search_button(
                                                            ui,
                                                            "复制限定名",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            true,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            copy_text =
                                                                Some(item.label.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "复制 DDL",
                                                            SearchButtonStyle::Mini,
                                                            Some(Icon::Copy),
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                            && let Some(Ok(sql)) = preview
                                                        {
                                                            copy_text = Some(sql.clone());
                                                        }
                                                        if search_button(
                                                            ui,
                                                            "在编辑器中打开",
                                                            SearchButtonStyle::MiniPrimary,
                                                            None,
                                                            has_ddl,
                                                            &tokens,
                                                        )
                                                        .clicked()
                                                        {
                                                            action = Some(
                                                                SearchAction::OpenDefinition(
                                                                    item.connection_id,
                                                                    item.clone(),
                                                                ),
                                                            );
                                                        }
                                                    }
                                                }
                                            },
                                        );
                                    });
                                });
                            let (preview_line, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 1.0),
                                egui::Sense::hover(),
                            );
                            ui.painter()
                                .rect_filled(preview_line, 0.0, tokens.border.default);
                            let area = ui.available_rect_before_wrap();
                            if let SearchTarget::Table(table_ref) = &item.target {
                                if !is_preview_target {
                                    preview_empty_state(
                                        ui,
                                        area,
                                        "选择一个结果查看表结构。",
                                        "单击结果预览表结构，双击查看数据。",
                                        &tokens,
                                    );
                                } else if let Some(table) = metadata.find_table(
                                    table_ref.database.as_deref(),
                                    table_ref.schema.as_deref(),
                                    &table_ref.name,
                                ) {
                                    preview_table_structure_state(ui, area, table, &tokens);
                                } else {
                                    preview_empty_state(
                                        ui,
                                        area,
                                        "未找到表结构。",
                                        "请刷新元数据后重试。",
                                        &tokens,
                                    );
                                }
                            } else if !is_preview_target {
                                preview_empty_state(
                                    ui,
                                    area,
                                    "选择一个结果查看定义。",
                                    "单击结果预览定义，双击打开定义。",
                                    &tokens,
                                );
                            } else {
                                match preview {
                                    None => {
                                        ui.ctx().request_repaint();
                                        preview_loading_state(ui, area, &tokens);
                                    }
                                    Some(Ok(sql)) => {
                                        preview_code_state(
                                            ui,
                                            area,
                                            sql,
                                            preview_dialect,
                                            &tokens,
                                            &editor_tokens,
                                        );
                                    }
                                    Some(Err(message)) => {
                                        preview_error_state(ui, area, message, &tokens);
                                    }
                                }
                            }
                            let _ = ui.allocate_rect(area, egui::Sense::hover());
                        },
                    );
                });
                });
            });

        if let Some(response) = window_response {
            finish_floating_window(
                ctx,
                &mut self.object_search_window_pos,
                response.response.rect,
                drag_delta,
            );
        }

        if let Some(text) = copy_text {
            ctx.copy_text(text);
        }
        self.show_object_search = open;
        self.object_search = query.clone();
        self.object_search_selected = selected;
        self.object_search_kinds = kinds;
        self.object_search_collapsed = collapsed;
        self.object_search_preview_target = preview_target;
        self.object_search_scope = scope;
        self.object_search_database = selected_database;
        self.object_search_ignore_case = ignore_case;
        self.object_search_limit = limit;
        self.search_definitions = search_definitions;
        if submit_search {
            let submitted_query = query.trim().to_string();
            let context_key = object_search_context_key(
                &connection,
                scope,
                effective_database.as_deref(),
                &submitted_query,
                ignore_case,
            );
            let should_search_definitions =
                search_definitions && submitted_query.chars().count() >= 2;
            self.object_search_applied = Some(ObjectSearchApplied {
                connection_id: connection.id,
                context_key: context_key.clone(),
                query: submitted_query,
                scope,
                database: effective_database.clone(),
                ignore_case,
                search_definitions,
                limit,
                kinds,
            });
            self.object_search_previews.clear();
            self.definition_search_job = None;
            self.definition_matches.clear();
            self.object_search_selected = 0;
            self.object_search_preview_target = None;
            if should_search_definitions {
                self.start_definition_search(&context_key);
            }
        }
        if !open {
            self.object_search_connection_id = None;
            self.reset_object_search_results();
        }
        if action.is_none()
            && activate
            && let Some(item) = matches.get(selected)
        {
            action = Some(match &item.target {
                SearchTarget::Table(table) => {
                    SearchAction::TableData(item.connection_id, table.clone())
                }
                SearchTarget::View(_)
                | SearchTarget::Routine(_)
                | SearchTarget::Trigger(_, _) => {
                    SearchAction::OpenDefinition(item.connection_id, item.clone())
                }
            });
        }
        let mut performed = false;
        match action {
            Some(SearchAction::TableData(connection_id, table)) => {
                self.open_table(connection_id, table);
                performed = true;
            }
            Some(SearchAction::GenerateCall(connection_id, routine)) => {
                let Some(profile) = self.connections.get(connection_id).cloned() else {
                    return;
                };
                let identifier = |name: &str| quote_identifier_for(profile.kind, name);
                let target = match profile.kind {
                    ConnectionKind::Mssql => match routine.schema.as_deref() {
                        Some(schema) if !schema.is_empty() => {
                            format!("{}.{}", identifier(schema), identifier(&routine.name))
                        }
                        _ => identifier(&routine.name),
                    },
                    ConnectionKind::Mysql => match routine.database.as_deref() {
                        Some(database) if !database.is_empty() => {
                            format!("{}.{}", identifier(database), identifier(&routine.name))
                        }
                        _ => identifier(&routine.name),
                    },
                    ConnectionKind::Sqlite => return,
                };
                let sql = match routine.kind {
                    RoutineKind::Procedure if profile.kind == ConnectionKind::Mssql => {
                        format!("EXEC {target};")
                    }
                    RoutineKind::Procedure => format!("CALL {target}();"),
                    RoutineKind::Function => format!("SELECT {target}();"),
                };
                if let Some(index) = self.create_tab_with_sql(connection_id, sql, false) {
                    if let Some(tab) = self.tabs.get_mut(index) {
                        tab.title = format!("调用 · {}", routine.name);
                    }
                    performed = true;
                }
            }
            Some(SearchAction::OpenDefinition(connection_id, item)) => {
                match self.object_search_definition(&item) {
                    Ok(sql) => {
                        if let Some(index) =
                            self.create_tab_with_sql(connection_id, sql, false)
                        {
                            if let Some(tab) = self.tabs.get_mut(index) {
                                tab.title =
                                    format!("定义 · {}", object_match_object_name(&item));
                            }
                            performed = true;
                        }
                    }
                    Err(message) => {
                        self.status = message;
                    }
                }
            }
            None => {}
        }
        if performed {
            self.show_object_search = false;
            self.object_search_connection_id = None;
            self.reset_object_search_results();
        }
    }

    fn reset_object_search_results(&mut self) {
        self.object_search_applied = None;
        self.definition_search_job = None;
        self.definition_matches.clear();
        self.object_search_previews.clear();
        self.object_search_preview_target = None;
        self.object_search_selected = 0;
    }

    fn object_search_definition(&mut self, item: &ObjectMatch) -> Result<String, String> {
        if matches!(item.target, SearchTarget::Table(_)) {
            return Err("表没有 SQL 定义。".to_string());
        }
        let key = object_search_item_key(item);
        self.ensure_object_preview(item, &key);
        self.object_search_previews
            .get(&key)
            .cloned()
            .unwrap_or_else(|| Err("无法读取对象定义。".to_string()))
    }

    /// Loads the SQL definition shown in the object search preview pane,
    /// caching one result per object. The existing definition actions fill
    /// `ddl_view`, so their output is captured here and any open DDL window
    /// or status message is restored afterwards.
    fn ensure_object_preview(&mut self, item: &ObjectMatch, key: &str) {
        if matches!(item.target, SearchTarget::Table(_))
            || self.object_search_previews.contains_key(key)
        {
            return;
        }
        let saved_ddl = self.ddl_view.take();
        let old_status = self.status.clone();
        match &item.target {
            SearchTarget::View(table) => self.show_ddl(item.connection_id, table),
            SearchTarget::Routine(routine) => {
                self.show_routine_sql(item.connection_id, routine)
            }
            SearchTarget::Trigger(table, trigger) => {
                self.show_trigger_sql(item.connection_id, table, trigger)
            }
            SearchTarget::Table(_) => {}
        }
        let new_status = self.status.clone();
        let result = if let Some(view) = self.ddl_view.take() {
            let sql = view.sql.trim().to_string();
            if sql.is_empty() || sql.eq_ignore_ascii_case("NULL") {
                Err("该对象没有可用的 SQL 定义。".to_string())
            } else {
                Ok(view.sql)
            }
        } else if new_status != old_status && !new_status.is_empty() {
            Err(new_status)
        } else {
            Err("无法读取对象定义。".to_string())
        };
        self.ddl_view = saved_ddl;
        self.status = old_status;
        self.object_search_previews.insert(key.to_string(), result);
    }

    fn object_search_profile(&self) -> Option<ConnectionProfile> {
        if let Some(connection_id) = self.object_search_connection_id
            && let Some(profile) = self.connections.get(connection_id)
        {
            return Some(profile.clone());
        }
        self.active_tab
            .and_then(|index| self.tabs.get(index))
            .and_then(|tab| self.connections.get(tab.connection_id))
            .cloned()
            .or_else(|| self.connections.list().first().cloned())
    }

    fn poll_definition_search(&mut self, context: &str) {
        let Some(job) = &self.definition_search_job else {
            return;
        };
        match job.receiver.try_recv() {
            Ok(matches) => {
                let job_context = job.context.clone();
                self.definition_search_job = None;
                if job_context == context {
                    self.definition_matches = matches;
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.definition_search_job = None;
            }
        }
    }

    fn start_definition_search(&mut self, context: &str) {
        let Some(applied) = self.object_search_applied.clone() else {
            return;
        };
        let Some(profile) = self.connections.get(applied.connection_id).cloned() else {
            return;
        };
        let metadata = self.metadata.get(&profile.id).cloned().unwrap_or_default();
        let visible = object_search_visible_databases(&profile, &metadata);
        let effective = object_search_effective_database(
            applied.scope,
            applied.database.as_deref(),
            &visible,
            metadata.current_database.as_deref(),
        );
        let databases: Vec<String> = match applied.scope {
            ObjectSearchScope::SingleDatabase => effective.into_iter().collect(),
            ObjectSearchScope::AllDatabases => {
                let mut list = visible;
                if let Some(current) = metadata.current_database.as_ref()
                    && let Some(position) = list.iter().position(|database| database == current)
                {
                    let current = list.remove(position);
                    list.insert(0, current);
                }
                list.truncate(100);
                list
            }
        };
        if databases.is_empty() {
            self.definition_matches.clear();
            return;
        }
        let needle = applied.query;
        let ignore_case = applied.ignore_case;
        let config = self.server_configs.get(&profile.id).cloned();
        let targets = vec![(profile.clone(), config, databases)];
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let matches = search_definition_text(&targets, &needle, ignore_case);
            let _ = sender.send(matches);
        });
        self.definition_search_job = Some(DefinitionSearchJob {
            receiver,
            context: context.to_string(),
        });
    }

    fn show_actual_plan_modal(&mut self, ctx: &egui::Context) {
        let Some(index) = self.pending_actual_plan else {
            return;
        };
        let Some(tab) = self.tabs.get(index) else {
            self.pending_actual_plan = None;
            return;
        };
        let statements = {
            let source = plan_sql_source(&tab.editor.text(), &tab.editor.selected_text());
            prepare_plan_statements(&source, tab.dialect).unwrap_or_default()
        };
        let multiple = statements.len() > 1;
        let mut decision = None;

        let tokens = Tokens::of(ctx);
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-actual-plan"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(560.0);
                modal_header(
                    ui,
                    "实际执行计划",
                    "实际计划会真正执行语句，请确认。",
                    &tokens,
                    &mut close,
                );
                modal_body(ui, |ui| {
                    if multiple {
                        ui.label(format!(
                            "实际计划会真正执行当前脚本中的全部 {} 条语句。若包含 INSERT / UPDATE / DELETE / DDL，\
                             数据会被修改且不能自动回滚。建议只对 SELECT 使用。",
                            statements.len()
                        ));
                    } else {
                        ui.label(
                            "实际计划会真正执行当前语句。若语句包含 INSERT / UPDATE / DELETE / DDL，\
                             数据会被修改且不能自动回滚。建议只对 SELECT 使用。",
                        );
                    }
                    ui.add_space(10.0);
                    let preview: String = if multiple {
                        let mut lines = Vec::new();
                        for (index, statement) in statements.iter().enumerate().take(5) {
                            lines.push(format!(
                                "{}. {}",
                                index + 1,
                                sql_preview(statement, 160)
                            ));
                        }
                        if statements.len() > 5 {
                            lines.push(format!("… 以及其余 {} 条语句", statements.len() - 5));
                        }
                        lines.join("\n")
                    } else {
                        statements
                            .first()
                            .map(|statement| sql_preview(statement, 200))
                            .unwrap_or_default()
                    };
                    modal_pre(ui, &preview, &tokens, 220.0);
                    ui.add_space(10.0);
                    modal_note(
                        ui,
                        "确认后语句将真正执行，无法自动回滚。",
                        &tokens,
                    );
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "执行并生成实际计划",
                        PaneButtonKind::Danger,
                        true,
                        &tokens,
                    )
                    .clicked()
                    {
                        decision = Some(true);
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if close && decision.is_none() {
            decision = Some(false);
        }

        match decision {
            Some(true) => {
                self.pending_actual_plan = None;
                self.build_actual_plan(index);
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.result_pane = ResultPane::Plan;
                }
            }
            Some(false) => self.pending_actual_plan = None,
            None => {}
        }
    }

    fn show_cell_viewer_window(&mut self, ctx: &egui::Context) {
        let mut copy = false;
        let mut close = false;
        let tokens = Tokens::of(ctx);
        if let Some(viewer) = self.cell_viewer.as_mut() {
            let response = egui::Modal::new(egui::Id::unique("cell-viewer-modal"))
                .frame(modal_frame(&tokens))
                .show(ctx, |ui| {
                    ui.set_width(760.0);
                    let subtitle = viewer.note.clone();
                    modal_header(ui, &viewer.column, &subtitle, &tokens, &mut close);
                    modal_body(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut viewer.wrap, "自动换行");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} 字符",
                                            viewer.text.chars().count()
                                        ))
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                    );
                                },
                            );
                        });
                        ui.add_space(8.0);
                        egui::Frame::new()
                            .fill(tokens.surface.canvas)
                            .stroke(egui::Stroke::new(1.0, tokens.border.default))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_min_height(300.0);
                                egui::ScrollArea::both()
                                    .id_salt("cell-viewer-scroll")
                                    .max_height(440.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let label = egui::Label::new(
                                            egui::RichText::new(&viewer.text).monospace(),
                                        )
                                        .selectable(true);
                                        let label = if viewer.wrap {
                                            label.wrap()
                                        } else {
                                            label.extend()
                                        };
                                        ui.add(label);
                                    });
                            });
                    });
                    modal_footer(ui, &tokens, "关闭", &mut close, |ui| {
                        if pane_button(
                            ui,
                            "复制内容",
                            PaneButtonKind::Primary,
                            true,
                            &tokens,
                        )
                        .clicked()
                        {
                            copy = true;
                        }
                    });
                });
            if response.should_close() {
                close = true;
            }
        }
        if copy {
            let text = self
                .cell_viewer
                .as_ref()
                .map(|viewer| viewer.text.clone())
                .unwrap_or_default();
            ctx.copy_text(text);
            self.status = "已复制单元格内容".into();
        }
        if close {
            self.cell_viewer = None;
        }
    }

    fn show_server_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.server_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut connect = false;
        let mut cancelled = false;
        let title = format!("{} 连接", draft.kind.label());

        reference_window(title)
            .open(&mut open)
            .default_pos(egui::pos2(300.0, 110.0))
            .default_width(440.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_min_width(400.0);
                server_field(ui, "名称", &mut draft.name, false);
                server_field(ui, "分组", &mut draft.group, false);
                server_field(ui, "主机", &mut draft.host, false);
                server_field(ui, "端口", &mut draft.port, false);
                if draft.kind == ConnectionKind::Mssql {
                    ui.horizontal(|ui| {
                        ui.label("实例");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.instance)
                                .desired_width(260.0)
                                .hint_text("可选，例如 SQLEXPRESS"),
                        );
                    });
                }
                server_field(ui, "用户", &mut draft.user, false);
                server_field(ui, "密码", &mut draft.password, true);
                server_field(ui, "数据库", &mut draft.database, false);
                if draft.kind == ConnectionKind::Mysql {
                    ui.checkbox(&mut draft.tls, "使用 TLS")
                        .on_hover_text("要求加密连接；自签名服务器证书会被接受。");
                }
                ui.checkbox(&mut draft.save_password, "保存密码")
                    .on_hover_text(
                        "使用 Windows DPAPI 按当前用户加密保存在本机；导出连接配置不会包含密码。",
                    );
                if draft.save_password {
                    ui.weak("密码会加密保存在本机，重启后无需重新输入。");
                } else {
                    ui.weak("密码只保存在当前进程内；重启后需要重新输入。");
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("连接").clicked() {
                        connect = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if connect {
            self.connect_server_draft(draft);
        } else if open && !cancelled {
            self.server_dialog = Some(draft);
        }
    }

    fn show_index_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.index_dialog.take() else {
            return;
        };
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let columns = parse_index_columns(&draft.columns);
        let included = parse_index_columns(&draft.included);
        let filter = draft.filter.trim();
        let filter = (!filter.is_empty()).then_some(filter);
        let preview = create_index_sql_with_options(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            &columns,
            draft.unique,
            &included,
            filter,
        )
        .ok();
        let editing = draft.original_name.is_some();
        let title = if editing { "编辑索引" } else { "创建索引" };
        let subtitle = format!("表：{}", draft.table.label());
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let mut create = false;
        let response = egui::Modal::new(egui::Id::unique("index-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(600.0);
                modal_header(ui, title, &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    if let Some(original) = &draft.original_name {
                        modal_note(
                            ui,
                            &format!("原索引 {original}：保存时会删除旧索引后重建。"),
                            &tokens,
                        );
                        ui.add_space(8.0);
                    }
                    modal_field_label(ui, "列（逗号分隔）", &tokens);
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.columns)
                            .desired_width(f32::INFINITY)
                            .hint_text("例如：status, created_at"),
                    );
                    ui.add_space(12.0);
                    modal_field_label(ui, "索引名（可留空自动生成）", &tokens);
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(f32::INFINITY)
                            .hint_text("例如：idx_orders_status"),
                    );
                    if kind == ConnectionKind::Mssql {
                        ui.add_space(12.0);
                        modal_field_label(ui, "INCLUDE（可选）", &tokens);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.included)
                                .desired_width(f32::INFINITY)
                                .hint_text("包含列 col3, col4"),
                        );
                        ui.add_space(12.0);
                        modal_field_label(ui, "筛选条件（可选）", &tokens);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.filter)
                                .desired_width(f32::INFINITY)
                                .hint_text("例如 status = 1"),
                        );
                    }
                    ui.add_space(10.0);
                    ui.checkbox(&mut draft.unique, "唯一索引");
                    ui.add_space(10.0);
                    if let Some(sql) = &preview {
                        modal_pre(ui, sql, &tokens, 220.0);
                        ui.add_space(8.0);
                    }
                    if let Some(error) = &draft.error {
                        modal_error(ui, error, &tokens);
                        ui.add_space(6.0);
                    }
                    modal_note(ui, "DDL 会在当前连接上直接执行。", &tokens);
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        if editing { "保存" } else { "执行" },
                        PaneButtonKind::Primary,
                        true,
                        &tokens,
                    )
                    .clicked()
                    {
                        create = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if create {
            self.create_index(draft);
        } else if !close {
            self.index_dialog = Some(draft);
        }
    }

    fn show_index_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_index_drop.take() else {
            return;
        };
        let tokens = Tokens::of(ctx);
        let mut decision = None;
        let mut close = false;
        let subtitle = format!("表：{}", pending.table.label());
        let response = egui::Modal::new(egui::Id::unique("confirm-drop-index"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(520.0);
                modal_header(ui, "删除索引", &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    ui.label(format!(
                        "将从 {} 删除索引「{}」。",
                        pending.table.label(),
                        pending.index
                    ));
                    ui.add_space(10.0);
                    modal_note(ui, "删除操作不可撤销，建议先备份。", &tokens);
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "确认删除",
                        PaneButtonKind::Danger,
                        true,
                        &tokens,
                    )
                    .clicked()
                    {
                        decision = Some(true);
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if close && decision.is_none() {
            decision = Some(false);
        }
        match decision {
            Some(true) => self.execute_index_drop(pending),
            Some(false) => {}
            None => self.pending_index_drop = Some(pending),
        }
    }

    fn show_add_column_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.add_column_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut add = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = add_column_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            draft.data_type.trim(),
            draft.not_null,
            draft.default_value.trim(),
        )
        .ok();

        reference_window("添加列")
            .open(&mut open)
            .default_width(520.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.horizontal(|ui| {
                    ui.label("列名");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(320.0)
                            .hint_text("column_name"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("类型");
                    data_type_input(
                        ui,
                        egui::Id::unique("add-column-type"),
                        &mut draft.data_type,
                        kind,
                        320.0,
                        22.0,
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("默认值");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.default_value)
                            .desired_width(320.0)
                            .hint_text("留空表示无默认值，例如 0 或 'x'"),
                    );
                });
                ui.checkbox(&mut draft.not_null, "NOT NULL");
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("添加").clicked() {
                        add = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if add {
            self.add_column(draft);
        } else if open && !cancelled {
            self.add_column_dialog = Some(draft);
        }
    }

    fn show_drop_column_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.drop_column_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut drop = false;
        let mut cancelled = false;

        reference_window("删除列")
            .open(&mut open)
            .default_width(460.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                if draft.columns.is_empty() {
                    ui.weak("没有可删除的列信息");
                } else {
                    egui::ComboBox::from_label("列")
                        .selected_text(draft.column.as_deref().unwrap_or("请选择"))
                        .show_ui(ui, |ui| {
                            for column in &draft.columns {
                                ui.selectable_value(
                                    &mut draft.column,
                                    Some(column.clone()),
                                    column,
                                );
                            }
                        });
                }
                ui.colored_label(
                    egui::Color32::from_rgb(230, 170, 70),
                    "删除列会丢失该列数据，且不可撤销。",
                );
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("删除").clicked() {
                        drop = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if drop {
            self.drop_column(draft);
        } else if open && !cancelled {
            self.drop_column_dialog = Some(draft);
        }
    }

    fn show_rename_table_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rename_table_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut rename = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = rename_table_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.new_name.trim(),
        )
        .ok();

        reference_window("重命名表")
            .open(&mut open)
            .default_width(520.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.horizontal(|ui| {
                    ui.label("新名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.new_name)
                            .desired_width(300.0)
                            .hint_text("new_table_name"),
                    );
                });
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("重命名").clicked() {
                        rename = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if rename {
            self.rename_table(draft);
        } else if open && !cancelled {
            self.rename_table_dialog = Some(draft);
        }
    }

    fn show_rebuild_table_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rebuild_table_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut request = false;
        let mut cancelled = false;
        let preview = sqlite_rebuild_preview(&draft.table.name, &draft.body, &draft.suffix);

        reference_window("重建表")
            .open(&mut open)
            .default_width(760.0)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.label(
                    "编辑括号内的列与约束定义：可以修改列类型、外键或 CHECK，删除不需要的约束。\
                     执行时会创建临时表、复制同名数据列、删除旧表并改名，然后重建索引与触发器。",
                );
                egui::CollapsingHeader::new("原始建表语句")
                    .id_salt("rebuild-source-sql")
                    .show(ui, |ui| {
                        let mut source = draft.source_sql.clone();
                        ui.add(
                            egui::TextEdit::multiline(&mut source)
                                .code_editor()
                                .desired_rows(4)
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                    });
                ui.add(
                    egui::TextEdit::multiline(&mut draft.body)
                        .id(egui::Id::unique("rebuild-table-body"))
                        .font(egui::TextStyle::Monospace)
                        .cursor_at_end(false)
                        .desired_rows(10)
                        .desired_width(f32::INFINITY),
                );
                if !draft.suffix.is_empty() {
                    ui.weak(format!("表选项：{}", draft.suffix));
                }
                ui.separator();
                ui.strong("重建脚本预览");
                match &preview {
                    Ok(sql) => {
                        let mut text = sql.clone();
                        ui.add(
                            egui::TextEdit::multiline(&mut text)
                                .code_editor()
                                .desired_rows(7)
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                    }
                    Err(error) => {
                        ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                    }
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(preview.is_ok(), egui::Button::new("重建表…"))
                        .on_disabled_hover_text("先修正列定义")
                        .clicked()
                    {
                        request = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if request {
            self.pending_rebuild = Some(draft);
        } else if open && !cancelled {
            self.rebuild_table_dialog = Some(draft);
        }
    }

    fn show_rebuild_table_modal(&mut self, ctx: &egui::Context) {
        let Some(draft) = self.pending_rebuild.take() else {
            return;
        };
        let preview = sqlite_rebuild_preview(&draft.table.name, &draft.body, &draft.suffix)
            .unwrap_or_default();

        let subtitle = format!("表：{}", draft.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-rebuild-table",
            "确认重建表",
            &subtitle,
            640.0,
            "重建",
            |ui, tokens| {
                ui.label(format!(
                    "将重建表「{}」。应用会在一个事务里创建临时表、复制数据、删除旧表并改名，\
                     索引与触发器按原定义重建。",
                    draft.table.label()
                ));
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("重建期间请勿让其他连接写入该表；失败会整体回滚。")
                        .size(12.0)
                        .color(tokens.status.warning),
                );
                ui.add_space(10.0);
                if !preview.trim().is_empty() {
                    modal_pre(ui, &preview, tokens, 260.0);
                }
            },
        );

        match decision {
            Some(true) => self.rebuild_table(draft),
            Some(false) => {}
            None => self.pending_rebuild = Some(draft),
        }
    }

    fn show_rename_column_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rename_column_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut rename = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = draft.column.as_deref().and_then(|column| {
            rename_column_sql(
                kind,
                draft.table.database.as_deref(),
                draft.table.schema.as_deref(),
                &draft.table.name,
                column,
                draft.new_name.trim(),
            )
            .ok()
        });

        reference_window("重命名列")
            .open(&mut open)
            .default_width(520.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                if draft.columns.is_empty() {
                    ui.weak("没有可重命名的列信息");
                } else {
                    egui::ComboBox::from_label("列")
                        .selected_text(draft.column.as_deref().unwrap_or("请选择"))
                        .show_ui(ui, |ui| {
                            for column in &draft.columns {
                                ui.selectable_value(
                                    &mut draft.column,
                                    Some(column.clone()),
                                    column,
                                );
                            }
                        });
                }
                ui.horizontal(|ui| {
                    ui.label("新名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.new_name)
                            .desired_width(300.0)
                            .hint_text("new_column_name"),
                    );
                });
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("重命名").clicked() {
                        rename = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if rename {
            self.rename_column(draft);
        } else if open && !cancelled {
            self.rename_column_dialog = Some(draft);
        }
    }

    fn show_modify_column_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.modify_column_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut modify = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let selected = draft
            .column
            .as_deref()
            .and_then(|name| draft.columns.iter().find(|column| column.name == name))
            .cloned();
        let preview = selected.as_ref().and_then(|column| {
            modify_column_sql(
                kind,
                draft.table.database.as_deref(),
                draft.table.schema.as_deref(),
                &draft.table.name,
                column,
                draft.data_type.trim(),
            )
            .ok()
        });

        reference_window("修改列类型")
            .open(&mut open)
            .default_width(540.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                if draft.columns.is_empty() {
                    ui.weak("没有可修改的列信息");
                } else {
                    let previous = draft.column.clone();
                    egui::ComboBox::from_label("列")
                        .selected_text(draft.column.as_deref().unwrap_or("请选择"))
                        .show_ui(ui, |ui| {
                            for column in &draft.columns {
                                ui.selectable_value(
                                    &mut draft.column,
                                    Some(column.name.clone()),
                                    &column.name,
                                );
                            }
                        });
                    if draft.column != previous {
                        let data_type = draft
                            .column
                            .as_deref()
                            .and_then(|name| {
                                draft.columns.iter().find(|column| column.name == name)
                            })
                            .map(|column| column.data_type.clone());
                        if let Some(data_type) = data_type {
                            draft.data_type = data_type;
                        }
                    }
                }
                ui.horizontal(|ui| {
                    ui.label("新类型");
                    data_type_input(
                        ui,
                        egui::Id::unique("modify-column-type"),
                        &mut draft.data_type,
                        kind,
                        300.0,
                        22.0,
                    );
                });
                if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 不支持直接修改列类型，请使用「编辑表结构」中的「重建表…」编辑列定义。",
                    );
                }
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let enabled = kind != ConnectionKind::Sqlite && selected.is_some();
                    if ui.add_enabled(enabled, egui::Button::new("修改")).clicked() {
                        modify = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if modify {
            self.modify_column(draft);
        } else if open && !cancelled {
            self.modify_column_dialog = Some(draft);
        }
    }

    fn show_foreign_key_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.foreign_key_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview_columns = parse_index_columns(&draft.columns);
        let preview_referenced = parse_index_columns(&draft.referenced_columns);
        let preview = add_foreign_key_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &ForeignKeySpec {
                name: draft.name.trim(),
                columns: &preview_columns,
                referenced_table: draft.referenced_table.trim(),
                referenced_columns: &preview_referenced,
                on_delete: &draft.on_delete,
                on_update: &draft.on_update,
            },
        )
        .ok();

        let editing = draft.original_name.is_some();
        let title = if editing { "编辑外键" } else { "新建外键" };
        reference_window(title)
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                if let Some(original) = &draft.original_name {
                    ui.weak(format!("原外键 {original}：保存时会删除旧外键后重建"));
                }
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(340.0)
                            .hint_text("fk_orders_user"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("本地列");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.columns)
                            .desired_width(340.0)
                            .hint_text("user_id"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("引用表");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.referenced_table)
                            .desired_width(340.0)
                            .hint_text("db.users 或 users"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("引用列");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.referenced_columns)
                            .desired_width(340.0)
                            .hint_text("id"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("ON DELETE");
                    egui::ComboBox::from_id_salt("fk-on-delete")
                        .selected_text(&draft.on_delete)
                        .show_ui(ui, |ui| {
                            for action in ["NO ACTION", "CASCADE", "SET NULL", "SET DEFAULT"] {
                                ui.selectable_value(
                                    &mut draft.on_delete,
                                    action.to_string(),
                                    action,
                                );
                            }
                        });
                    ui.label("ON UPDATE");
                    egui::ComboBox::from_id_salt("fk-on-update")
                        .selected_text(&draft.on_update)
                        .show_ui(ui, |ui| {
                            for action in ["NO ACTION", "CASCADE", "SET NULL", "SET DEFAULT"] {
                                ui.selectable_value(
                                    &mut draft.on_update,
                                    action.to_string(),
                                    action,
                                );
                            }
                        });
                });
                if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 需要重建表才能添加外键，请使用「编辑表结构」中的「重建表…」。",
                    );
                }
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let enabled = kind != ConnectionKind::Sqlite;
                    let button = if editing { "保存" } else { "创建" };
                    if ui.add_enabled(enabled, egui::Button::new(button)).clicked() {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if create {
            self.add_foreign_key(draft);
        } else if open && !cancelled {
            self.foreign_key_dialog = Some(draft);
        }
    }

    fn perform_result_export(&mut self, draft: &ResultExportDraft) -> Result<bool, String> {
        let sql_script = if draft.format == ExportKind::Sql {
            Some(result_export_insert_sql(draft)?)
        } else {
            None
        };
        let (extension, label) = match draft.format {
            ExportKind::Csv => ("csv", "CSV"),
            ExportKind::Json => ("json", "JSON"),
            ExportKind::Sql => ("sql", "SQL"),
            ExportKind::Xlsx => ("xlsx", "Excel"),
        };
        let default_name = result_export_default_filename(draft);
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter(label, &[extension])
            .set_title("导出结果")
            .save_file()
        else {
            return Ok(true);
        };
        let content: Vec<u8> = match draft.format {
            ExportKind::Csv => {
                let mut csv = to_csv_with_options(
                    &draft.columns,
                    &draft.rows,
                    &draft.delimiter,
                    draft.header,
                    &draft.null_marker,
                );
                csv.insert(0, '\u{feff}');
                csv.into_bytes()
            }
            ExportKind::Json => to_json(&draft.columns, &draft.rows).into_bytes(),
            ExportKind::Sql => sql_script.unwrap_or_default().into_bytes(),
            ExportKind::Xlsx => to_xlsx(&draft.columns, &draft.rows)
                .map_err(|error| format!("导出失败：{error}"))?,
        };
        std::fs::write(&path, content).map_err(|error| format!("导出失败：{error}"))?;
        self.status = format!("已导出 {}", path.display());
        Ok(true)
    }

    fn open_result_sql_in_query(&mut self, draft: &ResultExportDraft) -> Result<(), String> {
        if draft.format != ExportKind::Sql {
            return Err("只有 SQL Insert 支持在查询中打开。".into());
        }
        if draft.rows.is_empty() {
            return Err("没有可导出的数据。".into());
        }
        let sql = result_export_insert_sql(draft)?;
        if self.connections.get(draft.connection_id).is_none() {
            return Err("原连接已不存在，无法在查询中打开。".into());
        }
        let Some(index) =
            self.create_empty_query_tab(draft.connection_id, draft.database.as_deref())
        else {
            return Err(format!("无法在查询中打开：{}", self.status));
        };
        let table = draft.table_name.trim();
        let title = format!("SQL 导出 · {table}");
        let row_count = draft.rows.len();
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.editor.load(&sql);
            tab.title = title;
            tab.summary = format!("已生成 {row_count} 条 INSERT 语句");
            tab.results.clear();
            tab.selected_result = 0;
            tab.error = None;
            tab.current_sql.clear();
            tab.statement_total = 0;
            tab.failed_statement = None;
            tab.plan_blocks.clear();
            tab.plan_error = None;
            tab.plan_actual = false;
            tab.plan_elapsed_ms = 0.0;
            tab.plan_search.clear();
            tab.plan_min_cost = 0.0;
            tab.plan_index_notice = None;
        }
        self.status = format!("已在新查询中打开 {row_count} 条 INSERT 语句");
        Ok(())
    }

    fn open_agent_job_demo(&mut self, connection_id: u64) {
        if self.connections.get(connection_id).is_none() {
            return;
        }
        let sql = mssql_agent_job_demo_sql().to_string();
        let Some(index) = self.create_tab_with_sql(connection_id, sql, false) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.title = "创建作业示例".into();
        }
        self.status = "已在新查询中打开 SQL Server Agent 创建作业示例".into();
    }

    fn open_agent_job_create_sql(&mut self, connection_id: u64, job: &str) {
        match self.load_agent_job_create_script(connection_id, job) {
            Ok(sql) => {
                let Some(index) = self.create_tab_with_sql(connection_id, sql, false) else {
                    return;
                };
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.title = format!("创建作业 · {job}");
                }
                self.status = format!("已生成作业「{job}」的创建 SQL");
            }
            Err(error) => {
                self.status = format!("生成作业创建 SQL 失败：{error}");
            }
        }
    }

    fn load_agent_job_create_script(
        &self,
        connection_id: u64,
        job: &str,
    ) -> Result<String, String> {
        let session = self.connect_mssql_admin(connection_id)?;
        let query = |sql: String| {
            session
                .execute(&sql, 10_000)
                .map_err(|error| error.to_string())
        };
        let definition = query(mssql_agent_job_definition_sql(job))?;
        let info = parse_agent_job_create_info(&definition)
            .ok_or_else(|| format!("未找到作业「{job}」"))?;
        let steps = parse_agent_job_steps(&query(mssql_agent_job_steps_sql(job))?);
        let schedules = parse_agent_job_schedules(&query(mssql_agent_job_schedules_sql(job))?);
        let servers = parse_agent_job_servers(&query(mssql_agent_job_servers_sql(job))?);
        Ok(format_agent_job_create_sql(&info, &steps, &schedules, &servers))
    }

    fn show_result_export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.result_export_dialog.take() else {
            return;
        };
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let mut do_export = false;
        let mut do_open_in_query = false;
        let subtitle = if draft.format == ExportKind::Sql {
            format!(
                "将 {} 行 × {} 列导出为 SQL Insert 文件，或直接在查询中打开；数据以数据库返回值为准。",
                draft.rows.len(),
                draft.columns.len()
            )
        } else {
            format!(
                "将 {} 行 × {} 列导出为文件；数据以数据库返回值为准。",
                draft.rows.len(),
                draft.columns.len()
            )
        };
        let row_count = draft.rows.len();
        let can_export = row_count > 0;
        let response = egui::Modal::new(egui::Id::unique("result-export-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(680.0);
                modal_header(ui, "导出结果", &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    modal_note(
                        ui,
                        "导出文件将包含完整查询结果；如包含密码、令牌或个人数据，请妥善保管并在必要时脱敏。",
                        &tokens,
                    );
                    ui.add_space(12.0);
                    modal_field_label(ui, "格式", &tokens);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(14.0, 6.0);
                        for (fmt, label) in [
                            (ExportKind::Csv, "CSV（Excel 兼容）"),
                            (ExportKind::Json, "JSON"),
                            (ExportKind::Sql, "SQL Insert"),
                            (ExportKind::Xlsx, "Excel（.xlsx）"),
                        ] {
                            if ui.radio_value(&mut draft.format, fmt, label).changed() {
                                draft.error = None;
                            }
                        }
                    });
                    ui.add_space(12.0);
                    if draft.format == ExportKind::Csv {
                        modal_field_label(ui, "CSV 选项", &tokens);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(12.0, 6.0);
                            ui.label("分隔符");
                            let delimiter_label = match draft.delimiter.as_str() {
                                ";" => "分号",
                                "\t" => "Tab",
                                _ => "逗号",
                            };
                            egui::ComboBox::from_id_salt("export-csv-delimiter")
                                .selected_text(delimiter_label)
                                .width(76.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut draft.delimiter,
                                        ",".to_string(),
                                        "逗号",
                                    );
                                    ui.selectable_value(
                                        &mut draft.delimiter,
                                        ";".to_string(),
                                        "分号",
                                    );
                                    ui.selectable_value(
                                        &mut draft.delimiter,
                                        "\t".to_string(),
                                        "Tab",
                                    );
                                });
                            ui.checkbox(&mut draft.header, "包含表头");
                            ui.label("NULL 标记");
                            let null_label = if draft.null_marker.is_empty() {
                                "空字段"
                            } else {
                                "\\N"
                            };
                            egui::ComboBox::from_id_salt("export-csv-null")
                                .selected_text(null_label)
                                .width(82.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut draft.null_marker,
                                        String::new(),
                                        "空字段",
                                    );
                                    ui.selectable_value(
                                        &mut draft.null_marker,
                                        "\\N".to_string(),
                                        "\\N",
                                    );
                                });
                        });
                        ui.add_space(12.0);
                    }
                    if draft.format == ExportKind::Sql {
                        modal_field_label(ui, "目标表名", &tokens);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.table_name)
                                .desired_width(f32::INFINITY)
                                .hint_text("例如：orders"),
                        );
                        ui.add_space(12.0);
                    }
                    modal_note(
                        ui,
                        &format!(
                            "CSV 使用 UTF-8 BOM + CRLF，NULL 按上方选项输出；JSON 区分 null 与空串；SQL Insert 按当前方言转义标识符与字符串；Excel 生成单工作表 .xlsx，数字保持数值、NULL 留空。导出只包含已加载的 {row_count} 行。SQL Insert 还可选择「在查询中打开」直接载入新查询标签，不会自动执行。"
                        ),
                        &tokens,
                    );
                    if let Some(error) = &draft.error {
                        ui.add_space(8.0);
                        modal_error(ui, error, &tokens);
                    }
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "导出",
                        PaneButtonKind::Primary,
                        can_export,
                        &tokens,
                    )
                    .on_hover_text("选择保存位置并导出为文件")
                    .clicked()
                    {
                        do_export = true;
                    }
                    if draft.format == ExportKind::Sql
                        && pane_button(
                            ui,
                            "在查询中打开",
                            PaneButtonKind::Default,
                            can_export,
                            &tokens,
                        )
                        .on_hover_text("生成 SQL Insert 并载入新的查询标签，不会自动执行")
                        .clicked()
                    {
                        do_open_in_query = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if do_open_in_query {
            if let Err(error) = self.open_result_sql_in_query(&draft) {
                draft.error = Some(error);
                self.result_export_dialog = Some(draft);
            }
        } else if do_export {
            match self.perform_result_export(&draft) {
                Ok(true) => {}
                Ok(false) => self.result_export_dialog = Some(draft),
                Err(error) => {
                    draft.error = Some(error);
                    self.result_export_dialog = Some(draft);
                }
            }
        } else if !close {
            self.result_export_dialog = Some(draft);
        }
    }

    fn show_export_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.export_dialog.take() else {
            return;
        };
        let mut export = false;
        let mut close = false;
        let connection = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.name.clone())
            .unwrap_or_default();
        let tokens = Tokens::of(ctx);
        let subtitle = match &draft.database {
            Some(database) => format!("{connection} · {database}"),
            None => connection.clone(),
        };
        let primary_label = match draft.format {
            ExportFormat::Sql => match draft.mode {
                ExportMode::Schema => "导出结构",
                ExportMode::Data => "导出数据",
                ExportMode::SchemaAndData => "导出结构与数据",
            },
            _ => "导出数据",
        };
        let response = egui::Modal::new(egui::Id::unique("database-export-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(760.0);
                modal_header(ui, "导出数据库", &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    modal_field_label(ui, "导出格式", &tokens);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for (fmt, label, hint) in [
                            (ExportFormat::Sql, "SQL 脚本", "INSERT / DDL"),
                            (ExportFormat::Csv, "CSV", "Excel 兼容"),
                            (ExportFormat::Json, "JSON", "数组对象"),
                            (ExportFormat::Xlsx, "Excel", "单工作表"),
                        ] {
                            let active = draft.format == fmt;
                            let label = format!("{label} · {hint}");
                            if pane_button(
                                ui,
                                &label,
                                if active {
                                    PaneButtonKind::Primary
                                } else {
                                    PaneButtonKind::Default
                                },
                                true,
                                &tokens,
                            )
                            .clicked()
                            {
                                draft.format = fmt;
                            }
                        }
                    });
                    ui.add_space(12.0);
                    if draft.format == ExportFormat::Sql {
                        modal_field_label(ui, "导出内容", &tokens);
                        ui.radio_value(
                            &mut draft.mode,
                            ExportMode::Schema,
                            "仅结构（表 / 视图 / 索引 / 触发器 / 例程）",
                        );
                        ui.radio_value(&mut draft.mode, ExportMode::Data, "仅数据（INSERT 语句）");
                        ui.radio_value(
                            &mut draft.mode,
                            ExportMode::SchemaAndData,
                            "结构 + 数据（可恢复完整脚本）",
                        );
                        if draft.mode == ExportMode::Data {
                            ui.add_space(4.0);
                            modal_note(ui, "仅数据脚本假定目标表已经存在。", &tokens);
                        }
                    } else {
                        modal_note(
                            ui,
                            "导出所选表 / 视图的全部数据；单个对象保存为文件，多个对象选择目录并为每个对象写一个文件。",
                            &tokens,
                        );
                    }
                    ui.add_space(10.0);
                    let show_selection = draft.filterable || draft.format != ExportFormat::Sql;
                    if show_selection
                        && (!draft.tables.is_empty()
                            || !draft.views.is_empty()
                            || (draft.format == ExportFormat::Sql
                                && (!draft.routines.is_empty() || !draft.triggers.is_empty())))
                    {
                        modal_field_label(ui, "导出对象", &tokens);
                        modal_note(ui, "取消勾选即排除该对象；表与视图为空时不会导出。", &tokens);
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(tokens.surface.canvas)
                            .stroke(egui::Stroke::new(1.0, tokens.border.default))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .id_salt("export-objects-scroll")
                                    .max_height(300.0)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        show_export_selection(
                                            ui,
                                            "表",
                                            crate::features::db_export::ExportSection::Table,
                                            &draft.tables,
                                            &mut draft.selection,
                                        );
                                        show_export_selection(
                                            ui,
                                            "视图",
                                            crate::features::db_export::ExportSection::View,
                                            &draft.views,
                                            &mut draft.selection,
                                        );
                                        if draft.format == ExportFormat::Sql {
                                            show_export_selection(
                                                ui,
                                                "例程",
                                                crate::features::db_export::ExportSection::Routine,
                                                &draft.routines,
                                                &mut draft.selection,
                                            );
                                            show_export_selection(
                                                ui,
                                                "触发器",
                                                crate::features::db_export::ExportSection::Trigger,
                                                &draft.triggers,
                                                &mut draft.selection,
                                            );
                                        }
                                    });
                            });
                    }
                    ui.add_space(10.0);
                    modal_note(
                        ui,
                        "导出脚本使用当前数据库方言转义标识符与字符串；导出不包含连接密码。",
                        &tokens,
                    );
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(ui, primary_label, PaneButtonKind::Primary, true, &tokens)
                        .clicked()
                    {
                        export = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }

        if export {
            if draft.format == ExportFormat::Sql {
                self.export_database_sql(
                    draft.connection_id,
                    draft.database,
                    draft.mode,
                    draft.selection,
                );
            } else {
                let mut names = Vec::new();
                for name in &draft.tables {
                    if draft
                        .selection
                        .includes(crate::features::db_export::ExportSection::Table, name)
                    {
                        names.push((false, name.clone()));
                    }
                }
                for name in &draft.views {
                    if draft
                        .selection
                        .includes(crate::features::db_export::ExportSection::View, name)
                    {
                        names.push((true, name.clone()));
                    }
                }
                if names.is_empty() {
                    self.status = "请选择至少一个表或视图".into();
                    self.export_dialog = Some(draft);
                    return;
                }
                let tables = self.resolve_data_export_tables(
                    draft.connection_id,
                    draft.database.as_deref(),
                    &names,
                );
                let format = match draft.format {
                    ExportFormat::Csv => crate::features::db_export::DataExportFormat::Csv,
                    ExportFormat::Json => crate::features::db_export::DataExportFormat::Json,
                    _ => crate::features::db_export::DataExportFormat::Xlsx,
                };
                self.export_database_data(draft.connection_id, draft.database, format, tables);
            }
        } else if !close {
            self.export_dialog = Some(draft);
        }
    }

    fn show_trigger_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.trigger_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = create_trigger_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            &draft.timing,
            &draft.event,
            &draft.body,
        )
        .ok();
        if !trigger_timings(kind).contains(&draft.timing.as_str()) {
            draft.timing = trigger_timings(kind)[0].to_string();
        }

        reference_window("新建触发器")
            .open(&mut open)
            .default_width(620.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(300.0)
                            .hint_text("trg_orders_insert"),
                    );
                    ui.label("时机");
                    egui::ComboBox::from_id_salt(("trigger-timing", draft.connection_id))
                        .selected_text(&draft.timing)
                        .show_ui(ui, |ui| {
                            for timing in trigger_timings(kind) {
                                ui.selectable_value(
                                    &mut draft.timing,
                                    timing.to_string(),
                                    *timing,
                                );
                            }
                        });
                    ui.label("事件");
                    egui::ComboBox::from_id_salt(("trigger-event", draft.connection_id))
                        .selected_text(&draft.event)
                        .show_ui(ui, |ui| {
                            for event in ["INSERT", "UPDATE", "DELETE"] {
                                ui.selectable_value(
                                    &mut draft.event,
                                    event.to_string(),
                                    event,
                                );
                            }
                        });
                });
                ui.label("触发器体");
                ui.add(
                    egui::TextEdit::multiline(&mut draft.body)
                        .desired_rows(8)
                        .desired_width(f32::INFINITY)
                        .code_editor()
                        .hint_text("UPDATE orders SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.id;"),
                );
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("创建").clicked() {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if create {
            self.create_trigger(draft);
        } else if open && !cancelled {
            self.trigger_dialog = Some(draft);
        }
    }

    fn show_view_edit_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.view_edit_dialog.take() else {
            return;
        };
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = update_view_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.definition,
        )
        .ok();
        let subtitle = format!("视图：{}", draft.table.label());
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let mut save = false;
        let response = egui::Modal::new(egui::Id::unique("edit-view-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(720.0);
                modal_header(ui, "编辑视图定义", &subtitle, &tokens, &mut close);
                modal_body(ui, |ui| {
                    modal_field_label(ui, "定义（SELECT）", &tokens);
                    ui.add(
                        egui::TextEdit::multiline(&mut draft.definition)
                            .desired_rows(14)
                            .desired_width(f32::INFINITY)
                            .code_editor(),
                    );
                    ui.add_space(12.0);
                    if let Some(sql) = &preview {
                        modal_pre(ui, sql, &tokens, 200.0);
                    }
                    if let Some(error) = &draft.error {
                        ui.add_space(8.0);
                        modal_error(ui, error, &tokens);
                    }
                    ui.add_space(8.0);
                    modal_note(ui, "保存后在当前连接更新视图定义。", &tokens);
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(ui, "保存", PaneButtonKind::Primary, true, &tokens).clicked() {
                        save = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if save {
            self.update_view(draft);
        } else if !close {
            self.view_edit_dialog = Some(draft);
        }
    }

    fn show_view_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.view_dialog.take() else {
            return;
        };
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = create_view_sql(
            kind,
            draft.database.as_deref(),
            draft.schema.as_deref(),
            draft.name.trim(),
            &draft.query,
        )
        .ok();
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let mut create = false;
        let response = egui::Modal::new(egui::Id::unique("create-view-dialog"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(680.0);
                modal_header(
                    ui,
                    "新建视图",
                    "填写视图名与 SELECT 定义，预览后执行。",
                    &tokens,
                    &mut close,
                );
                modal_body(ui, |ui| {
                    if let Some(database) = &draft.database {
                        modal_note(ui, &format!("范围 {database}"), &tokens);
                        ui.add_space(6.0);
                    }
                    modal_field_label(ui, "视图名", &tokens);
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(f32::INFINITY)
                            .hint_text("视图名"),
                    );
                    ui.add_space(12.0);
                    modal_field_label(ui, "视图定义（SELECT / WITH）", &tokens);
                    ui.add(
                        egui::TextEdit::multiline(&mut draft.query)
                            .desired_rows(10)
                            .desired_width(f32::INFINITY)
                            .code_editor(),
                    );
                    ui.add_space(12.0);
                    if let Some(sql) = &preview {
                        modal_pre(ui, sql, &tokens, 220.0);
                    } else if draft.name.trim().is_empty() && draft.query.trim().is_empty() {
                        modal_note(ui, "填写视图名与 SELECT 定义后显示 SQL 预览。", &tokens);
                    }
                    if let Some(error) = &draft.error {
                        ui.add_space(8.0);
                        modal_error(ui, error, &tokens);
                    }
                    ui.add_space(8.0);
                    modal_note(ui, "执行后将在当前连接创建该视图。", &tokens);
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(ui, "执行", PaneButtonKind::Primary, true, &tokens).clicked() {
                        create = true;
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if create {
            self.create_view(draft);
        } else if !close {
            self.view_dialog = Some(draft);
        }
    }

    fn show_check_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.check_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = add_check_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            draft.name.trim(),
            draft.expression.trim(),
        )
        .ok();

        reference_window("新建 CHECK 约束")
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(340.0)
                            .hint_text("chk_users_age"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("表达式");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.expression)
                            .desired_width(340.0)
                            .hint_text("age >= 0"),
                    );
                });
                if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 需要重建表才能添加 CHECK 约束，请使用「编辑表结构」中的「重建表…」。",
                    );
                }
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let enabled = kind != ConnectionKind::Sqlite;
                    if ui.add_enabled(enabled, egui::Button::new("创建")).clicked() {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if create {
            self.add_check(draft);
        } else if open && !cancelled {
            self.check_dialog = Some(draft);
        }
    }

    fn show_check_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_check_drop.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-check",
            "删除 CHECK 约束",
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将从 {} 删除 CHECK 约束「{}」。",
                    pending.table.label(),
                    pending.name
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_check_drop(pending),
            Some(false) => {}
            None => self.pending_check_drop = Some(pending),
        }
    }

    fn show_foreign_key_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_foreign_key_drop.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-foreign-key",
            "删除外键",
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将从 {} 删除外键「{}」。",
                    pending.table.label(),
                    pending.name
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_foreign_key_drop(pending),
            Some(false) => {}
            None => self.pending_foreign_key_drop = Some(pending),
        }
    }

    fn show_trigger_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_trigger_drop.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-trigger",
            "删除触发器",
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将从 {} 删除触发器「{}」。",
                    pending.table.label(),
                    pending.name
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_trigger_drop(pending),
            Some(false) => {}
            None => self.pending_trigger_drop = Some(pending),
        }
    }

    fn show_table_comment_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.table_comment_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancelled = false;
        let kind = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.kind)
            .unwrap_or(ConnectionKind::Sqlite);
        let preview = table_comment_sql(
            kind,
            draft.table.database.as_deref(),
            draft.table.schema.as_deref(),
            &draft.table.name,
            &draft.comment,
        )
        .ok();

        reference_window("表注释")
            .open(&mut open)
            .default_width(560.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                ui.add(
                    egui::TextEdit::multiline(&mut draft.comment)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .hint_text("留空表示删除注释"),
                );
                if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 不支持表注释。",
                    );
                }
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    ui.add(
                        egui::Label::new(egui::RichText::new(sql).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let enabled = kind != ConnectionKind::Sqlite;
                    if ui.add_enabled(enabled, egui::Button::new("保存")).clicked() {
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if save {
            self.apply_table_comment(draft);
        } else if open && !cancelled {
            self.table_comment_dialog = Some(draft);
        }
    }

    fn show_create_table_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.create_table_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut create = false;
        let mut cancelled = false;

        reference_window("新建表")
            .open(&mut open)
            .default_pos(egui::pos2(260.0, 80.0))
            .default_size([760.0, 540.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.set_min_width(680.0);
                ui.horizontal(|ui| {
                    ui.label("表名");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(200.0)
                            .hint_text("table_name"),
                    );
                    if draft.kind == ConnectionKind::Mssql {
                        ui.add_space(12.0);
                        ui.label("Schema");
                        let schema = draft.schema.get_or_insert_with(String::new);
                        ui.add(
                            egui::TextEdit::singleline(schema)
                                .desired_width(160.0)
                                .hint_text("dbo"),
                        );
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.strong("列定义");
                    if ui.button("添加列").clicked() {
                        draft.columns.push(NewColumn {
                            name: next_create_column_name(&draft.columns),
                            data_type: create_table_default_type(draft.kind).into(),
                            primary_key: false,
                            autoincrement: false,
                            not_null: false,
                            default_value: String::new(),
                        });
                    }
                    ui.weak("主键列可勾选自增；复合主键请勾选多列主键。");
                });

                egui::ScrollArea::vertical()
                    .id_salt("create-table-columns")
                    .max_height(180.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [110.0, 20.0],
                                egui::Label::new(egui::RichText::new("列名").strong()),
                            );
                            ui.add_sized(
                                [100.0, 20.0],
                                egui::Label::new(egui::RichText::new("类型").strong()),
                            );
                            ui.add_sized(
                                [52.0, 20.0],
                                egui::Label::new(egui::RichText::new("主键").strong()),
                            );
                            ui.add_sized(
                                [52.0, 20.0],
                                egui::Label::new(egui::RichText::new("自增").strong()),
                            );
                            ui.add_sized(
                                [82.0, 20.0],
                                egui::Label::new(egui::RichText::new("NOT NULL").strong()),
                            );
                            ui.add_sized(
                                [140.0, 20.0],
                                egui::Label::new(egui::RichText::new("默认值").strong()),
                            );
                        });
                        ui.separator();

                        let mut remove = None;
                        for (index, column) in draft.columns.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [110.0, 22.0],
                                    egui::TextEdit::singleline(&mut column.name).hint_text("列名"),
                                );
                                data_type_input(
                                    ui,
                                    ui.make_persistent_id(("create-table-type", index)),
                                    &mut column.data_type,
                                    draft.kind,
                                    100.0,
                                    22.0,
                                );
                                ui.add_sized(
                                    [52.0, 22.0],
                                    egui::Checkbox::new(&mut column.primary_key, ""),
                                );
                                let can_auto = column.primary_key
                                    && column_type_supports_autoincrement(
                                        draft.kind,
                                        &column.data_type,
                                    );
                                if !can_auto {
                                    column.autoincrement = false;
                                }
                                ui.add_enabled_ui(can_auto, |ui| {
                                    ui.add_sized(
                                        [52.0, 22.0],
                                        egui::Checkbox::new(&mut column.autoincrement, ""),
                                    );
                                });
                                ui.add_sized(
                                    [82.0, 22.0],
                                    egui::Checkbox::new(&mut column.not_null, ""),
                                );
                                ui.add_sized(
                                    [140.0, 22.0],
                                    egui::TextEdit::singleline(&mut column.default_value)
                                        .hint_text("SQL 表达式"),
                                );
                                if ui.small_button("×").clicked() {
                                    remove = Some(index);
                                }
                            });
                        }
                        if let Some(index) = remove {
                            draft.columns.remove(index);
                        }
                        if draft
                            .columns
                            .iter()
                            .filter(|column| column.primary_key)
                            .count()
                            > 1
                        {
                            for column in &mut draft.columns {
                                column.autoincrement = false;
                            }
                        }
                    });

                ui.separator();
                let sql = create_table_sql(&draft);
                egui::CollapsingHeader::new("SQL 预览")
                    .default_open(true)
                    .show(ui, |ui| match &sql {
                        Ok(sql) => {
                            let mut preview = sql.clone();
                            ui.add(
                                egui::TextEdit::multiline(&mut preview)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(4)
                                    .interactive(false),
                            );
                        }
                        Err(_) => {
                            ui.weak("修正下方错误后显示 SQL 预览。");
                        }
                    });

                if let Some(error) = sql.as_ref().err() {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                if let Some(error) = &draft.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(sql.is_ok(), egui::Button::new("创建"))
                        .clicked()
                    {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if create {
            self.create_table(draft);
        } else if open && !cancelled {
            self.create_table_dialog = Some(draft);
        }
    }

    fn show_filter_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.filter_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancelled = false;
        let tab_id = draft.tab_id;

        reference_window("筛选条件")
            .open(&mut open)
            .default_pos(egui::pos2(300.0, 100.0))
            .default_width(720.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.weak("多个条件按 AND 组合；上方的原始 WHERE 条件仍然生效。");
                ui.separator();
                let columns = draft.columns.clone();
                let mut remove = None;

                for (index, filter) in draft.filters.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(format!("{}", index + 1));
                        let mut selected = filter.column.clone();
                        egui::ComboBox::from_id_salt(("filter-column", tab_id, index))
                            .selected_text(selected.clone())
                            .show_ui(ui, |ui| {
                                for column in &columns {
                                    if ui
                                        .selectable_label(
                                            filter.column == column.name,
                                            &column.name,
                                        )
                                        .clicked()
                                    {
                                        selected = column.name.clone();
                                    }
                                }
                            });
                        if selected != filter.column {
                            filter.column = selected;
                            if let Some(column) =
                                columns.iter().find(|column| column.name == filter.column)
                            {
                                filter.data_type = column.data_type.clone();
                            }
                        }

                        egui::ComboBox::from_id_salt(("filter-op", tab_id, index))
                            .selected_text(filter.op.label())
                            .show_ui(ui, |ui| {
                                for op in FilterOp::ALL {
                                    ui.selectable_value(&mut filter.op, op, op.label());
                                }
                            });

                        if filter.op.needs_value() {
                            ui.add(
                                egui::TextEdit::singleline(&mut filter.value)
                                    .hint_text("值")
                                    .desired_width(180.0),
                            );
                        } else {
                            ui.weak("—");
                        }
                        if ui.small_button("×").clicked() {
                            remove = Some(index);
                        }
                    });
                }

                if let Some(index) = remove {
                    draft.filters.remove(index);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("添加条件").clicked()
                        && let Some(column) = columns.first()
                    {
                        draft.filters.push(ColumnFilter {
                            column: column.name.clone(),
                            data_type: column.data_type.clone(),
                            op: default_filter_op(&column.data_type),
                            value: String::new(),
                        });
                    }
                    if ui.button("清空条件").clicked() {
                        draft.filters.clear();
                    }
                    ui.separator();
                    if ui.button("应用").clicked() {
                        apply = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if apply {
            self.apply_filter_dialog(draft);
        } else if open && !cancelled {
            self.filter_dialog = Some(draft);
        }
    }

    fn show_insert_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.insert_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancelled = false;

        reference_window(format!("插入行 · {}", draft.table))
            .open(&mut open)
            .default_width(480.0)
            .resizable(false)
            .show(ctx, |ui| {
                if draft.fields.is_empty() {
                    ui.label("该表只有自增主键，将插入一行默认值。");
                } else {
                    egui::Grid::new("insert-fields")
                        .num_columns(3)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            for field in &mut draft.fields {
                                ui.label(&field.name);
                                ui.weak(field.data_type.as_str());
                                let hint = if field.default_value.is_some() {
                                    "留空使用默认值"
                                } else if field.not_null {
                                    "NOT NULL"
                                } else {
                                    "可空；输入 NULL 表示空值"
                                };
                                ui.add(
                                    egui::TextEdit::singleline(&mut field.value)
                                        .hint_text(hint)
                                        .desired_width(260.0),
                                );
                                ui.end_row();
                            }
                        });
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("插入").clicked() {
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if save {
            self.save_insert(draft);
        } else if open && !cancelled {
            self.insert_dialog = Some(draft);
        }
    }

    fn show_delete_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_delete.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table);
        let decision = reference_confirm_modal(
            ctx,
            "confirm-delete",
            "删除行",
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!("将从表 {} 删除 {} 行，是否继续？", pending.table, pending.keys.len()));
                ui.add_space(10.0);
                modal_note(ui, "删除操作提交后不可撤销。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_delete(pending),
            Some(false) => {}
            None => self.pending_delete = Some(pending),
        }
    }

    fn show_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_drop.take() else {
            return;
        };
        let title = if pending.is_view { "删除视图" } else { "删除表" };
        let subtitle = format!("对象：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-drop-object",
            title,
            &subtitle,
            520.0,
            "确认删除",
            |ui, tokens| {
                ui.label(format!(
                    "将永久删除{}「{}」。",
                    if pending.is_view { "视图" } else { "表" },
                    pending.table.label()
                ));
                ui.add_space(10.0);
                modal_note(ui, "删除操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_drop(pending),
            Some(false) => {}
            None => self.pending_drop = Some(pending),
        }
    }

    fn show_truncate_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_truncate.take() else {
            return;
        };
        let subtitle = format!("表：{}", pending.table.label());
        let decision = reference_confirm_modal(
            ctx,
            "confirm-truncate-table",
            "清空表",
            &subtitle,
            520.0,
            "清空",
            |ui, tokens| {
                ui.label(format!(
                    "将删除表「{}」的全部数据，保留表结构。",
                    pending.table.label()
                ));
                ui.add_space(10.0);
                modal_note(ui, "此操作不可撤销，建议先备份。", tokens);
            },
        );

        match decision {
            Some(true) => self.execute_truncate(pending),
            Some(false) => {}
            None => self.pending_truncate = Some(pending),
        }
    }

    fn show_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_run.take() else {
            return;
        };
        let mut decision = None;
        let tokens = Tokens::of(ctx);
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-dangerous"))
            .frame(modal_frame(&tokens))
            .show(ctx, |ui| {
                ui.set_width(680.0);
                modal_header(
                    ui,
                    "确认执行危险语句",
                    "以下语句会修改或删除数据，请确认：",
                    &tokens,
                    &mut close,
                );
                modal_body(ui, |ui| {
                    for warning in &pending.warnings {
                        ui.label(
                            egui::RichText::new(format!("⚠ {warning}"))
                                .size(12.0)
                                .color(tokens.status.warning),
                        );
                    }
                    ui.add_space(8.0);
                    modal_pre(ui, &pending.sql, &tokens, 260.0);
                    ui.add_space(10.0);
                    modal_note(
                        ui,
                        "确认后将按上方 SQL 原样执行，且该操作可能无法撤销。",
                        &tokens,
                    );
                });
                modal_footer(ui, &tokens, "取消", &mut close, |ui| {
                    if pane_button(
                        ui,
                        "仍然执行",
                        PaneButtonKind::Danger,
                        true,
                        &tokens,
                    )
                    .clicked()
                    {
                        decision = Some(true);
                    }
                });
            });
        if response.should_close() {
            close = true;
        }
        if close && decision.is_none() {
            decision = Some(false);
        }

        match decision {
            Some(true) => self.begin_run_by_id(pending.tab_id, pending.sql),
            Some(false) => {}
            None => self.pending_run = Some(pending),
        }
    }
}

impl eframe::App for DbCraftApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_jobs(ctx);
        self.poll_tree_jobs(ctx);
        self.tick_sidebar_state(ctx);
        self.poll_auto_commit(ctx);
        self.poll_export();
        self.poll_import();
        self.poll_update();
        if self.update_job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.open_dropped_files(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame_count += 1;
        if self.smoke || self.screenshot_path.is_some() {
            ui.ctx().request_repaint();
        }
        if self.settings.theme == ThemeMode::System
            && let Some(theme) = ui.ctx().system_theme()
        {
            let dark = theme == egui::Theme::Dark;
            if dark != self.dark {
                self.dark = dark;
                fonts::apply_theme(
                    ui.ctx(),
                    egui::ThemePreference::System,
                    self.settings.editor_font_size,
                    &self.settings.editor_font_family,
                );
            }
        }
        if self.cancel_frame == Some(self.frame_count)
            && let Some(index) = self.active_tab
        {
            self.start_or_cancel(index);
        }
        // While the Settings modal is open (especially while capturing a new
        // shortcut), global shortcuts must not fire behind it.
        let settings_modal = self.show_settings;
        let search_key = !settings_modal
            && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.object_search);
        if search_key {
            self.show_object_search = true;
            self.focus_object_search = true;
        }
        if !settings_modal && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.history) {
            self.show_history = true;
        }
        if !settings_modal
            && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.toggle_results)
            && let Some(index) = self.active_tab
            && let Some(tab) = self.tabs.get_mut(index)
            && tab.table.is_none()
        {
            tab.results_hidden = !tab.results_hidden;
        }

        let mut open_sql_dialog = false;
        let mut save_sql = false;
        let mut save_sql_as = false;
        let mut refresh_all = false;
        let save_key = !settings_modal && shortcut_pressed(ui.ctx(), &self.settings.shortcuts.save);

        let (open_key, save_as_key, close_tab_key) =
            ui.ctx().input(|input| {
                if settings_modal {
                    return (false, false, false);
                }
                let ctrl = input.modifiers.ctrl;
                (
                    ctrl && !input.modifiers.shift && input.key_pressed(egui::Key::O),
                    ctrl && input.modifiers.shift && input.key_pressed(egui::Key::S),
                    ctrl && !input.modifiers.shift && input.key_pressed(egui::Key::W),
                )
            });
        if close_tab_key
            && let Some(index) = self.active_tab
        {
            self.close_tab(index);
        }
        if open_key {
            open_sql_dialog = true;
        }
        if save_as_key {
            save_sql_as = true;
        } else if save_key {
            save_sql = true;
        }

        let tokens = Tokens::of(ui.ctx());
        if self.logo_texture.is_none() {
            self.logo_texture = load_logo_texture(ui.ctx());
        }
        egui::Panel::top("toolbar")
            .exact_size(52.0)
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.overlay)
                    .inner_margin(egui::Margin::symmetric(14, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if let Some(texture) = &self.logo_texture {
                        let image = egui::Image::new((texture.id(), egui::vec2(30.0, 30.0)))
                            .corner_radius(9.0);
                        ui.add(image);
                    }
                    ui.label(
                        egui::RichText::new("DBCraft")
                            .strong()
                            .size(14.0)
                            .color(tokens.text.strong),
                    );
                    ui.add_space(2.0);
                    if toolbar_primary_button(ui, "新建连接", Some(Icon::Plus), &tokens).clicked()
                    {
                        self.show_new_connection_dialog = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if toolbar_icon_button(ui, "设置", false, |p, rect, color| {
                            Icon::Settings.paint(p, rect, color);
                        })
                        .clicked()
                        {
                            self.show_settings = true;
                        }
                        if toolbar_icon_button(ui, "查询历史 (Ctrl+E)", false, |p, rect, color| {
                            // The tooltip keeps the default shortcut; the configured
                            // shortcut is matched above in `ui()`.
                            Icon::History.paint(p, rect, color);
                        })
                        .clicked()
                        {
                            self.show_history = true;
                        }
                        if toolbar_icon_button(
                            ui,
                            "搜索数据库对象 (Ctrl+Shift+F)",
                            false,
                            |p, rect, color| {
                                Icon::Search.paint(p, rect, color);
                            },
                        )
                        .clicked()
                        {
                            self.show_object_search = true;
                            self.focus_object_search = true;
                        }
                        if toolbar_icon_button(
                            ui,
                            "刷新全部连接与对象树",
                            false,
                            paint_refresh_icon,
                        )
                        .clicked()
                        {
                            refresh_all = true;
                        }
                    });
                });
            });
        if refresh_all {
            self.refresh_all_objects();
        }

        egui::Panel::bottom("status")
            .exact_size(26.0)
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.panel)
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| self.show_status(ui));

        let panel = egui::Panel::left(("objects", self.sidebar_epoch))
            .resizable(true)
            .default_size(self.settings.sidebar_width.max(180) as f32)
            .min_size(180.0)
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.panel)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ui, |ui| self.show_object_tree(ui));
        let panel_rect = panel.response.rect;
        let reset_width = ui.ctx().input(|input| {
            input
                .pointer
                .button_double_clicked(egui::PointerButton::Primary)
                && input
                    .pointer
                    .interact_pos()
                    .or_else(|| input.pointer.latest_pos())
                    .is_some_and(|pos| {
                        (pos.x - panel_rect.right()).abs() <= 8.0
                            && pos.y >= panel_rect.top()
                            && pos.y <= panel_rect.bottom()
                    })
        });
        if reset_width {
            self.settings.sidebar_width = 270;
            self.sidebar_epoch = self.sidebar_epoch.wrapping_add(1);
            self.sidebar_width_dirty = false;
            self.save_settings();
            self.status = "已恢复对象树默认宽度".into();
        } else {
            let width = panel.response.rect.width().round() as u32;
            if width != self.settings.sidebar_width {
                self.settings.sidebar_width = width;
                self.sidebar_width_dirty = true;
            }
            if self.sidebar_width_dirty && !ui.ctx().egui_is_using_pointer() {
                self.sidebar_width_dirty = false;
                self.save_settings();
            }
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(tokens.surface.canvas)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ui, |ui| {
                self.show_tabs(ui);
                let area = ui.available_rect_before_wrap();
                if area.height() <= 0.0 {
                    return;
                }
                if self.tabs.is_empty() {
                    ui.allocate_ui_with_layout(
                        egui::vec2(area.width(), area.height()),
                        egui::Layout::top_down(egui::Align::Center),
                        |ui| {
                            ui.add_space((area.height() * 0.32).max(40.0));
                            ui.label(
                                egui::RichText::new("没有打开的标签")
                                    .size(13.0)
                                    .color(tokens.text.muted),
                            );
                            ui.add_space(10.0);
                            let button = egui::Button::new(
                                egui::RichText::new("新建查询")
                                    .strong()
                                    .color(tokens.text.on_accent),
                            )
                            .fill(tokens.accent.default)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(7)
                            .min_size(egui::vec2(92.0, 30.0));
                            if ui.add(button).clicked() {
                                self.new_query();
                            }
                        },
                    );
                    return;
                }
                let is_table_tab = self
                    .active_tab
                    .and_then(|index| self.tabs.get(index))
                    .is_some_and(|tab| tab.table.is_some());
                if is_table_tab {
                    self.show_results(ui);
                    let _ = ui.allocate_rect(area, egui::Sense::hover());
                    return;
                }
                let is_design_tab = self
                    .active_tab
                    .and_then(|index| self.tabs.get(index))
                    .is_some_and(|tab| tab.table_design.is_some());
                if is_design_tab {
                    self.show_table_design_tab(ui);
                    let _ = ui.allocate_rect(area, egui::Sense::hover());
                    return;
                }
                let results_hidden = self
                    .active_tab
                    .and_then(|index| self.tabs.get(index))
                    .is_some_and(|tab| tab.results_hidden);
                if results_hidden {
                    self.show_active_editor(ui);
                    let _ = ui.allocate_rect(area, egui::Sense::hover());
                    return;
                }
                let splitter_height = 7.0;
                let min_editor = 170.0f32.min(area.height() * 0.5);
                let min_results = 120.0f32.min(area.height() - min_editor - splitter_height);
                // The reference defaults to 38% editor / 62% results.
                let auto_results = area.height() * 0.62;
                let mut results_height = if self.results_pane_height > 0.0 {
                    self.results_pane_height
                } else {
                    auto_results
                };
                let max_results = (area.height() - min_editor - splitter_height).max(min_results);
                results_height = results_height.clamp(min_results, max_results);
                let editor_rect = egui::Rect::from_min_max(
                    area.min,
                    egui::pos2(area.max.x, area.max.y - results_height - splitter_height),
                );
                let splitter_rect = egui::Rect::from_min_size(
                    egui::pos2(area.min.x, editor_rect.max.y),
                    egui::vec2(area.width(), splitter_height),
                );
                let results_rect = egui::Rect::from_min_max(
                    egui::pos2(area.min.x, splitter_rect.max.y),
                    area.max,
                );
                let splitter_response = ui.interact(
                    splitter_rect,
                    ui.scope_id().with("results-splitter"),
                    egui::Sense::click_and_drag(),
                );
                if splitter_response.dragged() {
                    let delta = ui.input(|input| input.pointer.delta().y);
                    results_height = (results_height - delta).clamp(min_results, max_results);
                    self.results_pane_height = results_height;
                }
                if splitter_response.double_clicked() {
                    self.results_pane_height = 0.0;
                }
                let splitter_active =
                    splitter_response.hovered() || splitter_response.dragged();
                if splitter_active {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeRow);
                }
                ui.painter()
                    .rect_filled(splitter_rect, 0.0, tokens.surface.canvas);
                ui.painter().hline(
                    splitter_rect.x_range(),
                    splitter_rect.center().y,
                    egui::Stroke::new(
                        2.0,
                        if splitter_active {
                            tokens.accent.default
                        } else {
                            tokens.border.default
                        },
                    ),
                );
                if splitter_active
                    && splitter_response
                        .on_hover_text("拖动调整编辑器与查询结果的高度；双击恢复默认")
                        .hovered()
                {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeRow);
                }
                {
                    let clip = ui.clip_rect().intersect(editor_rect);
                    let mut editor_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(editor_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    editor_ui.set_clip_rect(clip);
                    self.show_active_editor(&mut editor_ui);
                }
                {
                    self.results_pane_current_height = results_height;
                    ui.painter()
                        .rect_filled(results_rect, 0.0, tokens.surface.canvas);
                    let clip = ui.clip_rect().intersect(results_rect);
                    let mut results_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(results_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    results_ui.set_clip_rect(clip);
                    self.show_results(&mut results_ui);
                }
                let _ = ui.allocate_rect(area, egui::Sense::hover());
            });

        if open_sql_dialog {
            self.open_sql_dialog();
        }
        if save_sql {
            self.save_sql(false);
        }
        if save_sql_as {
            self.save_sql(true);
        }

        self.show_new_connection_dialog(ui.ctx());
        self.show_settings_window(ui.ctx());
        self.show_update_window(ui.ctx());
        self.show_history_window(ui.ctx());
        self.show_object_search_window(ui.ctx());
        self.show_ddl_window(ui.ctx());
        self.show_actual_plan_modal(ui.ctx());
        self.show_cell_viewer_window(ui.ctx());
        self.show_filter_window(ui.ctx());
        self.show_create_table_window(ui.ctx());
        self.show_index_window(ui.ctx());
        self.show_add_column_window(ui.ctx());
        self.show_drop_column_window(ui.ctx());
        self.show_rename_column_window(ui.ctx());
        self.show_rename_table_window(ui.ctx());
        self.show_rebuild_table_window(ui.ctx());
        self.show_modify_column_window(ui.ctx());
        self.show_column_attr_window(ui.ctx());
        self.show_foreign_key_window(ui.ctx());
        self.show_check_window(ui.ctx());
        self.show_export_window(ui.ctx());
        self.show_import_window(ui.ctx());
        self.show_result_export_dialog(ui.ctx());
        self.show_trigger_window(ui.ctx());
        self.show_tab_rename_window(ui.ctx());
        self.show_view_window(ui.ctx());
        self.show_rename_routine_window(ui.ctx());
        self.show_routine_drop_modal(ui.ctx());
        self.show_view_edit_window(ui.ctx());
        self.show_table_comment_window(ui.ctx());
        self.show_server_window(ui.ctx());
        self.show_insert_window(ui.ctx());
        self.show_delete_modal(ui.ctx());
        self.show_drop_modal(ui.ctx());
        self.show_truncate_modal(ui.ctx());
        self.show_rebuild_table_modal(ui.ctx());
        self.show_index_drop_modal(ui.ctx());
        self.show_foreign_key_drop_modal(ui.ctx());
        self.show_check_drop_modal(ui.ctx());
        self.show_trigger_drop_modal(ui.ctx());
        self.show_clear_history_modal(ui.ctx());
        self.show_commit_confirm_modal(ui.ctx());
        self.show_confirm_modal(ui.ctx());
        self.show_sidebar_modals(ui.ctx());
        self.show_agent_job_dialog(ui.ctx());
        self.show_agent_log_dialog(ui.ctx());

        if !self.auto_update_checked && self.frame_count >= 30 {
            self.auto_update_checked = true;
            if self.settings.auto_check_updates
                && !self.settings.update_manifest_url.trim().is_empty()
            {
                self.start_update_check(false);
            }
        }
        if self.auto_run && !self.auto_run_done && self.frame_count >= 8 {
            self.auto_run_done = true;
            if let Some(index) = self.active_tab {
                self.start_run(index);
            }
        }
        if self.auto_run_current && !self.auto_run_current_done && self.frame_count >= 8 {
            self.auto_run_current_done = true;
            if let Some(index) = self.active_tab {
                self.start_run_at_cursor(index);
            }
        }
        if self.auto_filter && !self.auto_filter_done && self.frame_count >= 12 {
            self.auto_filter_done = true;
            if let Some(index) = self.active_tab {
                self.open_filter_dialog(index);
            }
        }
        if self.auto_mssql_dialog && !self.auto_mssql_dialog_done && self.frame_count >= 12 {
            self.auto_mssql_dialog_done = true;
            self.open_mssql_dialog();
        }
        if self.auto_mysql_dialog && !self.auto_mysql_dialog_done && self.frame_count >= 12 {
            self.auto_mysql_dialog_done = true;
            self.open_mysql_dialog();
        }
        if self.auto_create_table && !self.auto_create_table_done && self.frame_count >= 12 {
            self.auto_create_table_done = true;
            let connection_id = self
                .active_tab
                .and_then(|index| self.tabs.get(index))
                .map(|tab| tab.connection_id)
                .or_else(|| self.connections.list().first().map(|profile| profile.id));
            if let Some(connection_id) = connection_id {
                self.open_create_table_dialog(connection_id);
            }
        }
        if self.auto_create_table_run && !self.auto_create_table_run_done && self.frame_count >= 20
        {
            self.auto_create_table_run_done = true;
            if let Some(draft) = self.create_table_dialog.take() {
                self.create_table(draft);
            }
        }
        if self.auto_cell && !self.auto_cell_done && self.frame_count >= 20 {
            self.auto_cell_done = true;
            if let Some(index) = self.active_tab
                && let Some(grid) = self.tabs[index].results.first()
            {
                let column = grid.column_names().first().cloned();
                let value = grid.rows().first().and_then(|row| row.first().cloned());
                if let (Some(column), Some(value)) = (column, value) {
                    self.cell_viewer = Some(CellViewer::from_value(column, value));
                }
            }
        }
        if self.auto_plan && !self.auto_plan_done && self.frame_count >= 12 {
            self.auto_plan_done = true;
            if let Some(index) = self.active_tab {
                self.build_plan(index);
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.result_pane = ResultPane::Plan;
                }
            }
        }
        if !self.auto_export_sql_done
            && self.frame_count >= 12
            && let Some(path) = self.auto_export_sql.clone()
        {
            self.auto_export_sql_done = true;
            let connection_id = self
                .active_tab
                .and_then(|index| self.tabs.get(index))
                .map(|tab| tab.connection_id)
                .or_else(|| self.connections.list().first().map(|profile| profile.id));
            if let Some(connection_id) = connection_id {
                let mode = match std::env::var("DBCRAFT_EXPORT_MODE").as_deref() {
                    Ok("schema") => ExportMode::Schema,
                    Ok("data") => ExportMode::Data,
                    _ => ExportMode::SchemaAndData,
                };
                self.start_database_export(
                    connection_id,
                    None,
                    path,
                    mode,
                    crate::features::db_export::ExportSelection::default(),
                );
            }
        }

        if self.frame_count == 40
            && let Some(path) = self.screenshot_path.clone()
            && !self.screenshot_requested
        {
            self.screenshot_requested = true;
            ui.ctx().request_screenshot(move |image| {
                if let Err(error) = crate::platform::screenshot::save_png(&path, &image) {
                    eprintln!("screenshot failed: {error}");
                }
            });
        }

        if self.smoke
            && self.frame_count >= 70
            && self.export_job.is_none()
            && self.import_job.is_none()
        {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.screenshot_path.is_none() {
            self.autosave_drafts(ui.ctx());
        }
    }
}

impl CellViewer {
    fn from_value(column: String, value: DbValue) -> Self {
        const MAX_TEXT_BYTES: usize = 64 * 1024;
        const MAX_BLOB_BYTES: usize = 16 * 1024;

        match value {
            DbValue::Null => Self {
                column,
                text: "NULL".into(),
                note: "NULL".into(),
                wrap: true,
            },
            DbValue::Integer(value) => Self {
                column,
                text: value.to_string(),
                note: "INTEGER".into(),
                wrap: true,
            },
            DbValue::Real(value) => Self {
                column,
                text: value.to_string(),
                note: "REAL".into(),
                wrap: true,
            },
            DbValue::Text(text) => {
                let chars = text.chars().count();
                let bytes = text.len();
                let truncated = bytes > MAX_TEXT_BYTES;
                let mut text = if truncated {
                    let mut end = MAX_TEXT_BYTES;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text[..end].to_string()
                } else {
                    text
                };
                if truncated {
                    text.push_str("\n…（预览已截断）");
                }
                Self {
                    column,
                    text,
                    note: format!(
                        "TEXT · {chars} 字符 / {bytes} 字节{}",
                        if truncated {
                            " · 仅显示前 64 KB"
                        } else {
                            ""
                        }
                    ),
                    wrap: true,
                }
            }
            DbValue::Blob(bytes) => {
                let truncated = bytes.len() > MAX_BLOB_BYTES;
                let shown = &bytes[..bytes.len().min(MAX_BLOB_BYTES)];
                let mut text = String::with_capacity(shown.len() * 4);
                for (offset, chunk) in shown.chunks(16).enumerate() {
                    let mut hex = String::with_capacity(48);
                    let mut ascii = String::with_capacity(16);
                    for byte in chunk {
                        hex.push_str(&format!("{byte:02x} "));
                        ascii.push(if byte.is_ascii_graphic() || *byte == b' ' {
                            *byte as char
                        } else {
                            '.'
                        });
                    }
                    text.push_str(&format!("{:08x}  {hex:<48}  {ascii}\n", offset * 16));
                }
                if truncated {
                    text.push_str("\n…（预览已截断）");
                }
                Self {
                    column,
                    text,
                    note: format!(
                        "BLOB · {} 字节{}",
                        bytes.len(),
                        if truncated {
                            " · 仅显示前 16 KB"
                        } else {
                            ""
                        }
                    ),
                    wrap: false,
                }
            }
        }
    }
}

fn server_field(ui: &mut egui::Ui, label: &str, value: &mut String, password: bool) {
    ui.horizontal(|ui| {
        ui.add_sized([70.0, 20.0], egui::Label::new(egui::RichText::new(label)));
        let edit = egui::TextEdit::singleline(value).desired_width(280.0);
        ui.add(if password { edit.password(true) } else { edit });
    });
    ui.add_space(4.0);
}

fn supports_table_page(kind: ConnectionKind) -> bool {
    matches!(
        kind,
        ConnectionKind::Sqlite | ConnectionKind::Mysql | ConnectionKind::Mssql
    )
}

fn supports_inline_edit(kind: ConnectionKind) -> bool {
    matches!(
        kind,
        ConnectionKind::Sqlite | ConnectionKind::Mysql | ConnectionKind::Mssql
    )
}

#[cfg(test)]
fn supports_ddl(kind: ConnectionKind) -> bool {
    matches!(
        kind,
        ConnectionKind::Sqlite | ConnectionKind::Mysql | ConnectionKind::Mssql
    )
}

fn quote_identifier_for(kind: ConnectionKind, identifier: &str) -> String {
    match kind {
        ConnectionKind::Sqlite => quote_identifier(identifier),
        ConnectionKind::Mysql => format!("`{}`", identifier.replace('`', "``")),
        ConnectionKind::Mssql => format!("[{}]", identifier.replace(']', "]]")),
    }
}

fn quote_qualified_table(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
) -> String {
    let table = quote_identifier_for(kind, table);
    match kind {
        ConnectionKind::Mssql => {
            let database = database.filter(|part| !part.is_empty());
            let schema = schema.filter(|part| !part.is_empty());
            match (database, schema) {
                (Some(database), Some(schema)) => format!(
                    "{}.{}.{table}",
                    quote_identifier_for(kind, database),
                    quote_identifier_for(kind, schema)
                ),
                (Some(database), None) => {
                    format!("{}.{table}", quote_identifier_for(kind, database))
                }
                (None, Some(schema)) => {
                    format!("{}.{table}", quote_identifier_for(kind, schema))
                }
                (None, None) => table,
            }
        }
        _ => match database.filter(|database| !database.is_empty()) {
            Some(database) => format!("{}.{table}", quote_identifier_for(kind, database)),
            None => table,
        },
    }
}

fn quote_table_ref(kind: ConnectionKind, table: &TableRef) -> String {
    quote_qualified_table(
        kind,
        table.database.as_deref(),
        table.schema.as_deref(),
        &table.name,
    )
}

fn select_preview_sql(kind: ConnectionKind, table: &TableRef) -> String {
    let identifier = quote_table_ref(kind, table);
    match kind {
        ConnectionKind::Mssql => format!("SELECT TOP 100 *\nFROM {identifier};\n"),
        _ => format!("SELECT *\nFROM {identifier}\nLIMIT 100;\n"),
    }
}

fn is_sql_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("sql" | "txt")
    )
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("SQL")
        .to_string()
}

fn split_server_target(target: &str, default_port: u16) -> (String, String) {
    match target.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => (host.to_string(), port.to_string()),
        _ => (target.to_string(), default_port.to_string()),
    }
}

fn connection_target_label(profile: &ConnectionProfile) -> String {
    match profile.instance.as_deref().filter(|value| !value.is_empty()) {
        Some(instance) => {
            let default_port = if profile.kind == ConnectionKind::Mysql {
                3306
            } else {
                1433
            };
            let (host, _) = split_server_target(&profile.target, default_port);
            format!("{host}\\{instance}")
        }
        None => profile.target.clone(),
    }
}

fn server_config_from_profile(
    profile: &ConnectionProfile,
    password: String,
) -> Option<ServerConfig> {
    if profile.kind == ConnectionKind::Sqlite {
        return None;
    }
    let default_port = if profile.kind == ConnectionKind::Mysql {
        3306
    } else {
        1433
    };
    let (host, port_text) = split_server_target(&profile.target, default_port);
    let port = port_text.parse::<u16>().ok()?;
    let user = profile.user.clone().unwrap_or_else(|| {
        if profile.kind == ConnectionKind::Mysql {
            "root".into()
        } else {
            "sa".into()
        }
    });
    Some(match profile.kind {
        ConnectionKind::Mysql => ServerConfig::Mysql(MysqlConfig {
            host,
            port,
            user,
            password,
            database: profile.database.clone(),
            tls: profile.tls,
        }),
        ConnectionKind::Mssql => ServerConfig::Mssql(MssqlConfig {
            host,
            port,
            user,
            password,
            database: profile.database.clone(),
            instance: profile.instance.clone(),
        }),
        ConnectionKind::Sqlite => return None,
    })
}

/// Extracts the database name from a standalone `USE` statement.
fn parse_use_database(sql: &str) -> Option<String> {
    let trimmed = sql.trim().trim_end_matches(';').trim();
    let keyword = trimmed.get(..3)?;
    if !keyword.eq_ignore_ascii_case("use") {
        return None;
    }
    let rest = trimmed.get(3..)?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim().trim_end_matches(';').trim();
    if rest.is_empty() {
        return None;
    }
    let name = if rest.len() >= 2
        && ((rest.starts_with('[') && rest.ends_with(']'))
            || (rest.starts_with('`') && rest.ends_with('`'))
            || (rest.starts_with('"') && rest.ends_with('"')))
    {
        &rest[1..rest.len() - 1]
    } else {
        rest
    };
    let name = name
        .replace("]]", "]")
        .replace("``", "`")
        .replace("\"\"", "\"");
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

fn parse_line_col(value: &str) -> Option<(usize, usize)> {
    let (line, col) = value.split_once(':')?;
    Some((line.trim().parse().ok()?, col.trim().parse().ok()?))
}

fn cursor_char_offset(text: &str, line: usize, col: usize) -> usize {
    let mut offset = 0;
    for (index, content) in text.split('\n').enumerate() {
        if index == line {
            return offset + col.min(content.chars().count());
        }
        offset += content.chars().count() + 1;
    }
    text.chars().count()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchButtonStyle {
    Primary,
    MiniPrimary,
    Mini,
}

fn faint_color(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(100, 116, 139)
    } else {
        egui::Color32::from_rgb(91, 103, 123)
    }
}

fn mix_color(base: egui::Color32, overlay: egui::Color32, amount: f32) -> egui::Color32 {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount.clamp(0.0, 1.0)).round() as u8;
    egui::Color32::from_rgb(
        mix(base.r(), overlay.r()),
        mix(base.g(), overlay.g()),
        mix(base.b(), overlay.b()),
    )
}

fn search_target_key(connection_id: u64, target: &SearchTarget) -> String {
    match target {
        SearchTarget::Table(table) => format!(
            "{connection_id}:table:{}:{}:{}",
            table.database.as_deref().unwrap_or(""),
            table.schema.as_deref().unwrap_or(""),
            table.name
        ),
        SearchTarget::View(table) => format!(
            "{connection_id}:view:{}:{}:{}",
            table.database.as_deref().unwrap_or(""),
            table.schema.as_deref().unwrap_or(""),
            table.name
        ),
        SearchTarget::Routine(routine) => format!(
            "{connection_id}:routine:{}:{}:{}:{}",
            routine.kind.label(),
            routine.database.as_deref().unwrap_or(""),
            routine.schema.as_deref().unwrap_or(""),
            routine.name
        ),
        SearchTarget::Trigger(table, trigger) => format!(
            "{connection_id}:trigger:{}:{}:{}:{}",
            table.database.as_deref().unwrap_or(""),
            table.schema.as_deref().unwrap_or(""),
            table.name,
            trigger
        ),
    }
}

fn object_search_item_key(item: &ObjectMatch) -> String {
    search_target_key(item.connection_id, &item.target)
}

fn paint_object_kind_icon(
    painter: &egui::Painter,
    kind: ObjectSearchKind,
    rect: egui::Rect,
    color: egui::Color32,
) {
    match kind {
        ObjectSearchKind::View => Icon::Visible.paint(painter, rect, color),
        ObjectSearchKind::Table => {
            let stroke = egui::Stroke::new((rect.width() / 11.0).max(1.25), color);
            let inner = rect.shrink(rect.width() * 0.06);
            painter.rect_stroke(
                inner,
                1.5,
                stroke,
                egui::StrokeKind::Inside,
            );
            let top = inner.top() + inner.height() * 0.34;
            painter.line_segment(
                [egui::pos2(inner.left(), top), egui::pos2(inner.right(), top)],
                stroke,
            );
            let middle = inner.left() + inner.width() * 0.4;
            painter.line_segment(
                [egui::pos2(middle, top), egui::pos2(middle, inner.bottom())],
                stroke,
            );
        }
        ObjectSearchKind::Procedure
        | ObjectSearchKind::Function
        | ObjectSearchKind::Trigger => {
            Icon::File.paint(painter, rect, color);
        }
    }
}

fn paint_elided(
    painter: &egui::Painter,
    pos: egui::Pos2,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> f32 {
    let full = painter.layout_no_wrap(text.to_string(), font.clone(), color);
    if full.size().x <= max_width {
        let width = full.size().x;
        painter.galley(pos, full, color);
        return width;
    }
    let mut chars: Vec<char> = text.chars().collect();
    loop {
        let candidate: String = chars.iter().collect::<String>() + "…";
        let galley = painter.layout_no_wrap(candidate, font.clone(), color);
        let width = galley.size().x;
        if width <= max_width || chars.is_empty() {
            painter.galley(pos, galley, color);
            return width.min(max_width);
        }
        chars.pop();
    }
}

fn paint_badge(
    painter: &egui::Painter,
    x: f32,
    center_y: f32,
    text: &str,
    color: egui::Color32,
    border: egui::Color32,
    font: &egui::FontId,
) -> f32 {
    let galley = painter.layout_no_wrap(text.to_string(), font.clone(), color);
    let width = galley.size().x + 10.0;
    let height = 15.0;
    let rect = egui::Rect::from_min_size(
        egui::pos2(x, center_y - height / 2.0),
        egui::vec2(width, height),
    );
    painter.rect_stroke(
        rect,
        7.5,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(x + 5.0, center_y - galley.size().y / 2.0),
        galley,
        color,
    );
    width + 4.0
}

fn settings_data_bytes(data_dir: &Path) -> u64 {
    ["settings.json", "history.json", "connections.json", "drafts.json"]
        .iter()
        .filter_map(|name| std::fs::metadata(data_dir.join(name)).ok())
        .map(|metadata| metadata.len())
        .sum()
}

fn settings_select<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    selected: &mut T,
    options: &[(T, &str)],
) {
    let current = options
        .iter()
        .find(|(value, _)| *value == *selected)
        .map(|(_, label)| *label)
        .unwrap_or("");
    egui::ComboBox::from_id_salt(id)
        .selected_text(current)
        .width(width)
        .show_ui(ui, |ui| {
            for (value, label) in options {
                ui.selectable_value(selected, *value, *label);
            }
        });
}

fn snippet_matches_search(snippet: &CustomSnippet, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let haystacks = [
        snippet.prefix.to_lowercase(),
        snippet.name.to_lowercase(),
        snippet.group.to_lowercase(),
        snippet.sql.to_lowercase(),
        snippet.dialect.label().to_lowercase(),
    ];
    query
        .split_whitespace()
        .all(|term| haystacks.iter().any(|haystack| haystack.contains(term)))
}

fn snippet_summary(sql: &str) -> String {
    let first_line = sql
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .replace("$CURSOR$", "");
    let trimmed = first_line.trim();
    let mut summary: String = trimmed.chars().take(80).collect();
    if trimmed.chars().count() > 80 {
        summary.push('…');
    }
    summary
}

fn validate_snippet_draft(
    draft: &CustomSnippet,
    snippets: &[CustomSnippet],
    editing_id: Option<&str>,
) -> Result<(), String> {
    let prefix = draft.prefix.trim();
    if prefix.is_empty()
        || prefix.chars().count() > 32
        || !prefix
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Err("短码需为 1–32 个字母、数字或下划线。".into());
    }
    if draft.sql.trim().is_empty() {
        return Err("SQL 不能为空。".into());
    }
    if draft.sql.chars().count() > 20_000 {
        return Err("SQL 超过 20,000 字符上限。".into());
    }
    if draft.name.trim().chars().count() > 80 {
        return Err("名称不能超过 80 字符。".into());
    }
    if draft.group.trim().chars().count() > 40 {
        return Err("分类不能超过 40 字符。".into());
    }
    let mut candidate = draft.clone();
    candidate.prefix = prefix.to_string();
    if snippets.iter().any(|snippet| {
        Some(snippet.id.as_str()) != editing_id
            && snippet_scopes_conflict(&candidate, snippet)
    }) {
        return Err("该短码在当前方言作用域下已存在；不同方言可以共用同一短码。".into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn show_settings_snippets(
    ui: &mut egui::Ui,
    snippets: &mut Vec<CustomSnippet>,
    tokens: &Tokens,
    editor: &mut Option<SnippetEditState>,
    dialect_filter: &mut Option<SnippetDialect>,
    group_filter: &mut String,
    search: &mut String,
    pending_import: &mut Option<ParsedSnippetFile>,
    message: &mut String,
) {
    if let Some(mut state) = editor.take() {
        let editing = state.editing_id.is_some();
        let mut cancel = false;
        let mut save = false;
        ui.horizontal(|ui| {
            if ui.button("返回列表").clicked() {
                cancel = true;
            }
            ui.add_space(6.0);
            ui.strong(if editing { "编辑片段" } else { "新增片段" });
        });
        ui.add_space(8.0);
        settings_field_label(ui, "短码", tokens);
        ui.add(
            egui::TextEdit::singleline(&mut state.draft.prefix)
                .desired_width(260.0)
                .char_limit(32)
                .hint_text("如 ssf"),
        );
        settings_field_label(ui, "名称", tokens);
        ui.add(
            egui::TextEdit::singleline(&mut state.draft.name)
                .desired_width(360.0)
                .char_limit(80)
                .hint_text("可空，用于补全弹层右侧说明"),
        );
        settings_field_label(ui, "分类", tokens);
        ui.add(
            egui::TextEdit::singleline(&mut state.draft.group)
                .desired_width(260.0)
                .char_limit(40)
                .hint_text("如 查询 / DDL / 自定义"),
        );
        settings_field_label(ui, "方言", tokens);
        let dialect_options = [
            (SnippetDialect::All, "全部方言"),
            (SnippetDialect::MsSql, "MSSQL"),
            (SnippetDialect::MySql, "MySQL 系"),
            (SnippetDialect::Sqlite, "SQLite"),
        ];
        let dialect_text = dialect_options
            .iter()
            .find(|(value, _)| *value == state.draft.dialect)
            .map(|(_, label)| *label)
            .unwrap_or("全部方言");
        egui::ComboBox::from_id_salt("snippet-edit-dialect")
            .selected_text(dialect_text)
            .width(260.0)
            .show_ui(ui, |ui| {
                for (value, label) in dialect_options {
                    ui.selectable_value(&mut state.draft.dialect, value, label);
                }
            });
        ui.add_space(6.0);
        ui.checkbox(&mut state.draft.enabled, "启用（出现在补全中）");
        settings_field_label(ui, "SQL", tokens);
        ui.add(
            egui::TextEdit::multiline(&mut state.draft.sql)
                .desired_rows(8)
                .desired_width(f32::INFINITY)
                .code_editor()
                .hint_text("插入文本；可用 $CURSOR$、$table_name$ 或 ${1:default}"),
        );
        settings_note(
            ui,
            "输入短码后按 Tab 或回车插入。$CURSOR$ 定位最终光标；$name$ 或 ${1:default} 会变成可 Tab 跳转的字段；$SELECTEDTEXT$ 插入当前选区。",
            tokens,
        );
        if !state.error.is_empty() {
            ui.label(
                egui::RichText::new(&state.error)
                    .size(11.0)
                    .color(tokens.status.danger),
            );
        }
        ui.horizontal(|ui| {
            if ui.button("取消").clicked() {
                cancel = true;
            }
            if ui.button("保存片段").clicked() {
                save = true;
            }
        });
        if save {
            match validate_snippet_draft(
                &state.draft,
                snippets,
                state.editing_id.as_deref(),
            ) {
                Ok(()) => {
                    let mut snippet = state.draft.clone();
                    snippet.prefix = snippet.prefix.trim().to_string();
                    snippet.name = snippet.name.trim().to_string();
                    snippet.group = snippet.group.trim().to_string();
                    if let Some(id) = state.editing_id.as_deref() {
                        if let Some(existing) = snippets
                            .iter_mut()
                            .find(|candidate| candidate.id == id)
                        {
                            snippet.id = existing.id.clone();
                            *existing = snippet;
                        }
                    } else {
                        if snippet.id.trim().is_empty() {
                            snippet.id = format!(
                                "snippet-{}-{}",
                                now_millis(),
                                snippet.prefix.to_ascii_lowercase()
                            );
                        }
                        snippets.push(snippet);
                    }
                    *message = "已保存片段（点击设置底部「保存」后生效）。".into();
                    cancel = true;
                }
                Err(error) => state.error = error,
            }
        }
        if !cancel {
            *editor = Some(state);
        }
        return;
    }

    let mut new_clicked = false;
    let mut restore_clicked = false;
    let mut import_clicked = false;
    let mut export_clicked = false;
    ui.horizontal_wrapped(|ui| {
        new_clicked = ui.button("新增片段").clicked();
        restore_clicked = ui.button("恢复默认片段").clicked();
        import_clicked = ui.button("导入 JSON…").clicked();
        export_clicked = ui.button("导出 JSON…").clicked();
    });
    if restore_clicked {
        *snippets = default_snippets();
        *message = "已恢复默认片段（点击设置底部「保存」后生效）。".into();
    }
    if import_clicked
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .set_title("导入 SQL 片段")
            .pick_file()
    {
        match std::fs::read(&path)
            .map_err(|error| format!("读取片段文件失败：{error}"))
            .and_then(|bytes| parse_snippet_file(&bytes))
        {
            Ok(parsed) => {
                if parsed.snippets.is_empty() {
                    *message = if parsed.skipped > 0 {
                        format!(
                            "文件中的 {} 条片段均无效（短码/SQL/方言不合法）。",
                            parsed.skipped
                        )
                    } else {
                        "文件中没有片段。".into()
                    };
                } else {
                    *pending_import = Some(parsed);
                    message.clear();
                }
            }
            Err(error) => *message = error,
        }
    }
    if export_clicked
        && let Some(path) = rfd::FileDialog::new()
            .set_file_name("dbcraft-snippets.json")
            .add_filter("JSON", &["json"])
            .set_title("导出 SQL 片段")
            .save_file()
    {
        let json = serialize_snippets(snippets)
            .unwrap_or_else(|_| "{\"version\":1,\"snippets\":[]}".into());
        match std::fs::write(&path, json) {
            Ok(()) => *message = format!("已导出 {} 条片段到 {}", snippets.len(), path.display()),
            Err(error) => *message = format!("导出失败：{error}"),
        }
    }

    let mut groups: Vec<String> = Vec::new();
    for snippet in snippets.iter() {
        if !snippet.group.is_empty() && !groups.contains(&snippet.group) {
            groups.push(snippet.group.clone());
        }
    }
    groups.sort_by_key(|group| group.to_lowercase());
    ui.horizontal_wrapped(|ui| {
        let dialect_text = match *dialect_filter {
            None => "全部作用域",
            Some(SnippetDialect::All) => "全部方言",
            Some(SnippetDialect::MsSql) => "MSSQL",
            Some(SnippetDialect::MySql) => "MySQL 系",
            Some(SnippetDialect::Sqlite) => "SQLite",
        };
        egui::ComboBox::from_id_salt("snippet-filter-dialect")
            .selected_text(dialect_text)
            .width(120.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(dialect_filter, None, "全部作用域");
                for dialect in SnippetDialect::ALL {
                    ui.selectable_value(dialect_filter, Some(dialect), dialect.label());
                }
            });
        let group_text = match group_filter.as_str() {
            "any" => "全部分类".to_string(),
            "__ungrouped__" => "未分类".to_string(),
            group => group.to_string(),
        };
        egui::ComboBox::from_id_salt("snippet-filter-group")
            .selected_text(group_text)
            .width(140.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(group_filter, "any".to_string(), "全部分类");
                ui.selectable_value(group_filter, "__ungrouped__".to_string(), "未分类");
                for group in &groups {
                    ui.selectable_value(group_filter, group.clone(), group);
                }
            });
        ui.add(
            egui::TextEdit::singleline(search)
                .desired_width(240.0)
                .hint_text("搜索短码 / 名称 / 分类 / SQL…"),
        );
        if !search.is_empty() && ui.small_button("清空").clicked() {
            search.clear();
        }
    });
    settings_note(
        ui,
        "片段会出现在补全列表中；输入短码后按 Tab 或回车插入。默认片段来自内置转换集，可编辑、禁用或删除。另有少量编辑器内置短码（如 join / leftjoin / cte）不在此列表中。",
        tokens,
    );

    if let Some(parsed) = pending_import.take() {
        let count = parsed.snippets.len();
        let skipped = parsed.skipped;
        ui.label(
            egui::RichText::new(format!(
                "将导入 {count} 条，跳过 {skipped} 条无效条目；导入后仍需点设置底部「保存」。"
            ))
            .size(11.0)
            .color(tokens.text.default),
        );
        let mut merge = false;
        let mut overwrite = false;
        let mut cancel_import = false;
        ui.horizontal(|ui| {
            merge = ui.button("合并").clicked();
            overwrite = ui.button("覆盖").clicked();
            cancel_import = ui.button("取消").clicked();
        });
        if merge {
            let (merged, added, conflicts) =
                merge_snippets(snippets, &parsed.snippets);
            *snippets = merged;
            *message = format!(
                "已合并 {added} 条，跳过 {} 条（冲突/无效/达到上限）。",
                conflicts + skipped
            );
        } else if overwrite {
            *snippets = overwrite_with_imported(&parsed.snippets);
            *message = format!(
                "已覆盖为 {} 条，跳过 {} 条无效条目。",
                snippets.len(),
                skipped
            );
        } else if !cancel_import {
            *pending_import = Some(parsed);
        } else {
            *message = "已取消导入。".into();
        }
    }
    if !message.is_empty() {
        ui.label(
            egui::RichText::new(message.as_str())
                .size(11.0)
                .color(tokens.accent.default),
        );
    }

    let search_query = search.trim().to_lowercase();
    let mut visible: Vec<usize> = snippets
        .iter()
        .enumerate()
        .filter(|(_, snippet)| {
            let dialect_ok = dialect_filter
                .map(|dialect| snippet.dialect == dialect)
                .unwrap_or(true);
            let group_ok = match group_filter.as_str() {
                "any" => true,
                "__ungrouped__" => snippet.group.is_empty(),
                group => snippet.group == group,
            };
            dialect_ok && group_ok && snippet_matches_search(snippet, &search_query)
        })
        .map(|(index, _)| index)
        .collect();
    visible.sort_by_key(|&index| {
        let snippet = &snippets[index];
        (
            if snippet.group.is_empty() {
                (1u8, String::new())
            } else {
                (0u8, snippet.group.to_lowercase())
            },
            index,
        )
    });

    if visible.is_empty() {
        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("没有匹配的片段")
                .size(12.0)
                .color(tokens.text.muted),
        );
        return;
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let muted = |text: &'static str| {
            egui::RichText::new(text)
                .size(10.5)
                .color(tokens.text.muted)
        };
        ui.add_sized([32.0, 18.0], egui::Label::new(muted("启用")));
        ui.add_sized([96.0, 18.0], egui::Label::new(muted("短码")));
        ui.add_sized([140.0, 18.0], egui::Label::new(muted("名称")));
        ui.add_sized([78.0, 18.0], egui::Label::new(muted("方言")));
        ui.label(muted("SQL"));
    });

    let mut current_group: Option<String> = None;
    let mut edit_index: Option<usize> = None;
    let mut delete_index: Option<usize> = None;
    for index in visible {
        let snippet = &snippets[index];
        let group = snippet.group.clone();
        if current_group.as_deref() != Some(group.as_str()) {
            current_group = Some(group.clone());
            let count = snippets
                .iter()
                .filter(|candidate| {
                    candidate.group == group
                        && snippet_matches_search(candidate, &search_query)
                        && dialect_filter
                            .map(|dialect| candidate.dialect == dialect)
                            .unwrap_or(true)
                })
                .count();
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!(
                    "{}  ({count})",
                    if group.is_empty() { "未分类" } else { &group }
                ))
                .strong()
                .size(11.0)
                .color(tokens.text.muted),
            );
        }
        let prefix = snippet.prefix.clone();
        let name = if snippet.name.is_empty() {
            "—".to_string()
        } else {
            snippet.name.clone()
        };
        let dialect_label = snippet.dialect.label();
        let summary = snippet_summary(&snippet.sql);
        let full_sql = snippet.sql.clone();
        let mut enabled = snippet.enabled;
        let row_color = if enabled {
            tokens.text.default
        } else {
            tokens.text.muted
        };
        ui.horizontal(|ui| {
            if ui.checkbox(&mut enabled, "").changed() {
                snippets[index].enabled = enabled;
            }
            ui.add_sized(
                [96.0, 20.0],
                egui::Label::new(
                    egui::RichText::new(&prefix)
                        .monospace()
                        .size(12.0)
                        .color(row_color),
                ),
            );
            ui.add_sized(
                [140.0, 20.0],
                egui::Label::new(egui::RichText::new(&name).size(12.0).color(row_color)),
            );
            ui.add_sized(
                [78.0, 20.0],
                egui::Label::new(
                    egui::RichText::new(dialect_label)
                        .size(11.0)
                        .color(tokens.text.muted),
                ),
            );
            let summary_width = (ui.available_width() - 96.0).max(120.0);
            ui.add_sized(
                [summary_width, 20.0],
                egui::Label::new(
                    egui::RichText::new(summary)
                        .size(11.0)
                        .color(tokens.text.muted),
                )
                .truncate(),
            )
            .on_hover_text(full_sql);
            if ui.small_button("编辑").clicked() {
                edit_index = Some(index);
            }
            if ui.small_button("删除").clicked() {
                delete_index = Some(index);
            }
        });
    }
    if let Some(index) = edit_index
        && let Some(snippet) = snippets.get(index)
    {
        *editor = Some(SnippetEditState {
            editing_id: Some(snippet.id.clone()),
            draft: snippet.clone(),
            error: String::new(),
        });
    } else if let Some(index) = delete_index
        && index < snippets.len()
    {
        let removed = snippets.remove(index);
        *message = format!("已删除片段「{}」（点击设置底部「保存」后生效）。", removed.prefix);
    }
}

fn settings_nav_item(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    tokens: &Tokens,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 6.0, tokens.surface.raised);
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())),
            0.0,
            tokens.accent.default,
        );
    } else if hovered {
        painter.rect_filled(rect, 6.0, tokens.surface.raised);
    }
    painter.text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        if selected {
            tokens.accent.default
        } else if hovered {
            tokens.text.default
        } else {
            tokens.text.muted
        },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn settings_field_label(ui: &mut egui::Ui, label: &str, tokens: &Tokens) {
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(label)
            .size(11.0)
            .color(tokens.text.muted),
    );
    ui.add_space(4.0);
}

fn settings_note(ui: &mut egui::Ui, text: &str, tokens: &Tokens) {
    ui.add_space(5.0);
    ui.label(
        egui::RichText::new(text)
            .size(11.0)
            .color(faint_color(ui.visuals().dark_mode)),
    );
    ui.add_space(8.0);
    let _ = tokens;
}

fn status_sep(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(1.0, 11.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, color);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaneButtonKind {
    Default,
    Primary,
    Run,
    Danger,
    Tab,
}

/// Draws a reference-style `.btn` (30px tall, 7px radius) for the query
/// toolbars so they match the Electron app's editor and table toolbars.
fn pane_button(
    ui: &mut egui::Ui,
    label: &str,
    kind: PaneButtonKind,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let text_color = tokens.text.default;
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), text_color);
    let width = (galley.size().x + 20.0).max(28.0);
    let height = if kind == PaneButtonKind::Tab { 26.0 } else { 30.0 };
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), sense);
    let hovered = enabled && (response.hovered() || response.has_focus());
    let (fill, stroke_color, label_color) = match kind {
        PaneButtonKind::Default => (
            if hovered {
                mix_color(tokens.surface.panel, tokens.border.default, 0.55)
            } else {
                tokens.border.default
            },
            if hovered {
                tokens.accent.default
            } else {
                tokens.border.strong
            },
            if hovered {
                tokens.text.strong
            } else {
                tokens.text.default
            },
        ),
        PaneButtonKind::Primary => (
            if hovered {
                mix_color(tokens.accent.active, tokens.accent.hover, 0.18)
            } else {
                tokens.accent.active
            },
            tokens.accent.active,
            tokens.text.on_accent,
        ),
        PaneButtonKind::Run => (
            if hovered {
                egui::Color32::from_rgb(15, 118, 110)
            } else {
                egui::Color32::from_rgb(13, 148, 136)
            },
            if hovered {
                egui::Color32::from_rgb(45, 212, 191)
            } else {
                egui::Color32::from_rgb(15, 118, 110)
            },
            egui::Color32::from_rgb(240, 253, 250),
        ),
        PaneButtonKind::Danger => (
            mix_color(tokens.surface.canvas, tokens.status.danger, 0.16),
            mix_color(tokens.surface.canvas, tokens.status.danger, 0.45),
            mix_color(tokens.status.danger, tokens.text.strong, 0.25),
        ),
        PaneButtonKind::Tab => (
            if hovered && !enabled {
                tokens.border.default
            } else if hovered {
                tokens.border.default
            } else {
                egui::Color32::TRANSPARENT
            },
            if hovered {
                tokens.border.strong
            } else {
                tokens.border.default
            },
            tokens.text.default,
        ),
    };
    let (fill, stroke_color, label_color) = if enabled {
        (fill, stroke_color, label_color)
    } else {
        (
            mix_color(fill, tokens.surface.canvas, 0.55),
            mix_color(stroke_color, tokens.surface.canvas, 0.55),
            mix_color(label_color, tokens.surface.canvas, 0.55),
        )
    };
    if kind == PaneButtonKind::Tab {
        let painter = ui.painter();
        if enabled && hovered {
            painter.rect_filled(rect, 5.0, tokens.surface.raised);
        }
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, label_color);
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
        });
        return response;
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, fill);
    painter.rect_stroke(
        rect,
        7.0,
        egui::Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, label_color);
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response
}

/// The reference editor toolbar's single 执行 / 取消 button with play/stop icon.
fn pane_run_button(
    ui: &mut egui::Ui,
    running: bool,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let label = if running { "取消" } else { "执行" };
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), tokens.text.default);
    let width = (galley.size().x + 13.0 + 6.0 + 22.0).max(62.0);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 30.0),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let (fill, stroke_color, label_color, icon_color) = if running {
        (
            mix_color(tokens.surface.canvas, tokens.status.danger, if hovered { 0.26 } else { 0.16 }),
            mix_color(
                tokens.surface.canvas,
                tokens.status.danger,
                if hovered { 0.6 } else { 0.45 },
            ),
            mix_color(tokens.status.danger, tokens.text.strong, 0.25),
            mix_color(tokens.status.danger, tokens.text.strong, 0.25),
        )
    } else if hovered {
        (
            tokens.accent.active,
            tokens.accent.active,
            tokens.text.on_accent,
            tokens.text.on_accent,
        )
    } else {
        (
            tokens.accent.default,
            tokens.accent.default,
            tokens.text.on_accent,
            tokens.text.on_accent,
        )
    };
    let (fill, stroke_color, label_color, icon_color) = if enabled {
        (fill, stroke_color, label_color, icon_color)
    } else {
        (
            mix_color(fill, tokens.surface.canvas, 0.55),
            mix_color(stroke_color, tokens.surface.canvas, 0.55),
            mix_color(label_color, tokens.surface.canvas, 0.55),
            mix_color(icon_color, tokens.surface.canvas, 0.55),
        )
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, fill);
    painter.rect_stroke(
        rect,
        7.0,
        egui::Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    let content_width = 13.0 + 6.0 + galley.size().x;
    let mut x = rect.center().x - content_width / 2.0;
    let icon_center = egui::pos2(x + 6.5, rect.center().y);
    if running {
        painter.rect_filled(
            egui::Rect::from_center_size(icon_center, egui::vec2(9.5, 9.5)),
            1.5,
            icon_color,
        );
    } else {
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(icon_center.x - 5.0, icon_center.y - 6.5),
                egui::pos2(icon_center.x - 5.0, icon_center.y + 6.5),
                egui::pos2(icon_center.x + 7.0, icon_center.y),
            ],
            icon_color,
            egui::Stroke::NONE,
        ));
    }
    x += 13.0 + 6.0;
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        label_color,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// 执行计划 button including the 估计 / 实际 mode chip.
fn pane_plan_button(
    ui: &mut egui::Ui,
    actual: bool,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let chip_font = egui::FontId::new(9.0, egui::FontFamily::Proportional);
    let chip_label = if actual { "实际" } else { "估计" };
    let galley = ui
        .painter()
        .layout_no_wrap("执行计划".to_string(), font.clone(), tokens.text.default);
    let chip_galley = ui
        .painter()
        .layout_no_wrap(chip_label.to_string(), chip_font.clone(), tokens.text.default);
    let chip_width = chip_galley.size().x + 10.0;
    let width = 10.0 + 13.0 + 6.0 + galley.size().x + 5.0 + chip_width + 10.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 30.0),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let base = if enabled {
        (
            mix_color(
                tokens.surface.canvas,
                tokens.accent.default,
                if hovered { 0.16 } else { 0.09 },
            ),
            if hovered {
                tokens.accent.default
            } else {
                mix_color(tokens.surface.canvas, tokens.accent.default, 0.32)
            },
            tokens.accent.default,
        )
    } else {
        (
            mix_color(
                mix_color(tokens.surface.canvas, tokens.accent.default, 0.09),
                tokens.surface.canvas,
                0.55,
            ),
            mix_color(
                mix_color(tokens.surface.canvas, tokens.accent.default, 0.32),
                tokens.surface.canvas,
                0.55,
            ),
            mix_color(tokens.accent.default, tokens.surface.canvas, 0.55),
        )
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, base.0);
    painter.rect_stroke(
        rect,
        7.0,
        egui::Stroke::new(1.0, base.1),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.left() + 10.0;
    // Small plan glyph: three connected nodes.
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(x, rect.center().y - 6.5),
        egui::vec2(13.0, 13.0),
    );
    let c = icon_rect.center();
    painter.line_segment(
        [egui::pos2(c.x, c.y - 4.0), egui::pos2(c.x, c.y)],
        egui::Stroke::new(1.2, base.2),
    );
    painter.line_segment(
        [egui::pos2(c.x, c.y), egui::pos2(c.x - 4.0, c.y + 4.0)],
        egui::Stroke::new(1.2, base.2),
    );
    painter.line_segment(
        [egui::pos2(c.x, c.y), egui::pos2(c.x + 4.0, c.y + 4.0)],
        egui::Stroke::new(1.2, base.2),
    );
    for point in [
        egui::pos2(c.x, c.y - 4.5),
        egui::pos2(c.x - 4.5, c.y + 4.5),
        egui::pos2(c.x + 4.5, c.y + 4.5),
    ] {
        painter.circle_filled(point, 1.8, base.2);
    }
    x += 13.36 + 6.0;
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "执行计划",
        font,
        base.2,
    );
    x += galley.size().x + 5.44;
    let chip_rect = egui::Rect::from_center_size(
        egui::pos2(x + chip_width / 2.0, rect.center().y),
        egui::vec2(chip_width, 16.5),
    );
    let chip_fill = if actual {
        mix_color(tokens.surface.canvas, tokens.status.warning, 0.18)
    } else {
        mix_color(tokens.surface.canvas, tokens.accent.default, 0.16)
    };
    let chip_text = if actual {
        tokens.status.warning
    } else {
        tokens.accent.default
    };
    let chip_fill = if enabled {
        chip_fill
    } else {
        mix_color(chip_fill, tokens.surface.canvas, 0.55)
    };
    let chip_text = if enabled {
        chip_text
    } else {
        mix_color(chip_text, tokens.surface.canvas, 0.55)
    };
    painter.rect_filled(chip_rect, 8.0, chip_fill);
    painter.galley(
        egui::pos2(
            chip_rect.center().x - chip_galley.size().x / 2.0,
            chip_rect.center().y - chip_galley.size().y / 2.0,
        ),
        chip_galley,
        chip_text,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Result view tab (结果 / 执行计划) from the reference explain.css.
fn result_view_tab(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), tokens.text.default);
    let width = galley.size().x + 20.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 5.0, tokens.surface.raised);
        painter.rect_stroke(
            rect,
            5.0,
            egui::Stroke::new(1.0, tokens.border.default),
            egui::StrokeKind::Inside,
        );
    }
    let color = if active || hovered {
        tokens.text.default
    } else {
        tokens.text.muted
    };
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn compact_badge(ui: &mut egui::Ui, text: &str, color: egui::Color32, tokens: &Tokens) {
    let font = egui::FontId::new(10.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, color);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + 14.0, 18.0),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(
        rect,
        9.0,
        egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 30),
    );
    ui.painter().galley(
        egui::pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    let _ = tokens;
}

fn pane_chip(ui: &mut egui::Ui, label: &str, tokens: &Tokens) -> egui::Response {
    let font = egui::FontId::new(10.0, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, tokens.accent.default);
    let width = galley.size().x + 16.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        999.0,
        mix_color(tokens.surface.canvas, tokens.accent.default, 0.10),
    );
    painter.rect_stroke(
        rect,
        999.0,
        egui::Stroke::new(
            1.0,
            mix_color(tokens.border.default, tokens.accent.default, 0.20),
        ),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
        galley,
        tokens.accent.default,
    );
    response
}

fn search_chip(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font = egui::FontId::new(11.0, egui::FontFamily::Proportional);
    let width = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), tokens.text.default)
        .size()
        .x
        + 18.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 24.0),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let border = if !enabled {
        tokens.border.default
    } else if active || hovered {
        tokens.accent.default
    } else {
        tokens.border.strong
    };
    let fill = if active && enabled {
        egui::Color32::from_rgba_unmultiplied(
            tokens.accent.default.r(),
            tokens.accent.default.g(),
            tokens.accent.default.b(),
            46,
        )
    } else {
        egui::Color32::TRANSPARENT
    };
    let text_color = if !enabled {
        tokens.text.muted
    } else if active || hovered {
        tokens.text.default
    } else {
        tokens.text.muted
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 12.0, fill);
    painter.rect_stroke(
        rect,
        12.0,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        text_color,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

fn search_button(
    ui: &mut egui::Ui,
    label: &str,
    style: SearchButtonStyle,
    icon: Option<Icon>,
    enabled: bool,
    tokens: &Tokens,
) -> egui::Response {
    let font_size = if style == SearchButtonStyle::Primary {
        12.0
    } else {
        11.0
    };
    let height = if style == SearchButtonStyle::Primary {
        28.0
    } else {
        22.0
    };
    let padding = if style == SearchButtonStyle::Primary {
        10.0
    } else {
        6.0
    };
    let icon_side = if style == SearchButtonStyle::Primary {
        13.0
    } else {
        12.0
    };
    let font = egui::FontId::new(font_size, egui::FontFamily::Proportional);
    let text_color = if !enabled {
        tokens.text.muted
    } else if matches!(
        style,
        SearchButtonStyle::Primary | SearchButtonStyle::MiniPrimary
    ) {
        tokens.text.on_accent
    } else {
        tokens.text.default
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), text_color);
    let content_width = galley.size().x + icon.map_or(0.0, |_| icon_side + 5.0);
    let width = (content_width + padding * 2.0).max(height);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, height),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let (fill, stroke, stroke_color) = match style {
        SearchButtonStyle::Primary | SearchButtonStyle::MiniPrimary => {
            if !enabled {
                (tokens.border.default, false, egui::Color32::TRANSPARENT)
            } else if hovered {
                (
                    mix_color(tokens.accent.active, tokens.accent.hover, 0.18),
                    false,
                    egui::Color32::TRANSPARENT,
                )
            } else {
                (tokens.accent.active, false, egui::Color32::TRANSPARENT)
            }
        }
        SearchButtonStyle::Mini => {
            if !enabled {
                (tokens.surface.panel, true, tokens.border.default)
            } else if hovered {
                (tokens.surface.hover, true, tokens.accent.default)
            } else {
                (tokens.border.default, true, tokens.border.strong)
            }
        }
    };
    let text_color = if hovered && style == SearchButtonStyle::Mini {
        tokens.text.strong
    } else {
        text_color
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, fill);
    if stroke {
        painter.rect_stroke(
            rect,
            6.0,
            egui::Stroke::new(1.0, stroke_color),
            egui::StrokeKind::Inside,
        );
    }
    let mut x = rect.center().x - content_width / 2.0;
    if let Some(icon) = icon {
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(x, rect.center().y - icon_side / 2.0),
            egui::vec2(icon_side, icon_side),
        );
        icon.paint(painter, icon_rect, text_color);
        x += icon_side + 5.0;
    }
    painter.text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        text_color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
    });
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

fn search_empty_state(ui: &mut egui::Ui, title: &str, hint: &str, tokens: &Tokens) {
    ui.add_space(42.0);
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(title).size(12.0).color(tokens.text.default));
        ui.add_space(5.0);
        ui.label(egui::RichText::new(hint).size(11.0).color(tokens.text.muted));
    });
}

fn preview_empty_state(
    ui: &mut egui::Ui,
    area: egui::Rect,
    title: &str,
    hint: &str,
    tokens: &Tokens,
) {
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    child.set_clip_rect(clip);
    child.add_space((area.height() * 0.28).max(24.0));
    let (icon_rect, _) = child.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
    Icon::File.paint(child.painter(), icon_rect, tokens.text.muted);
    child.add_space(6.0);
    child.label(egui::RichText::new(title).color(tokens.text.default));
    child.add_space(4.0);
    child.label(egui::RichText::new(hint).size(11.0).color(tokens.text.muted));
}

fn preview_loading_state(ui: &mut egui::Ui, area: egui::Rect, tokens: &Tokens) {
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    child.set_clip_rect(clip);
    child.add_space((area.height() * 0.30).max(24.0));
    child.spinner();
    child.add_space(6.0);
    child.label(egui::RichText::new("正在读取定义…").size(11.0).color(tokens.text.muted));
}

fn preview_code_state(
    ui: &mut egui::Ui,
    area: egui::Rect,
    sql: &str,
    dialect: Dialect,
    tokens: &Tokens,
    editor_tokens: &EditorTokens,
) {
    ui.painter().rect_filled(area, 0.0, tokens.surface.overlay);
    let inner = area.shrink2(egui::vec2(14.0, 12.0));
    if inner.width() <= 40.0 || inner.height() <= 20.0 {
        return;
    }
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(clip);
    let mut truncated = false;
    let preview_text: String = if sql.chars().count() > 120_000 {
        truncated = true;
        sql.chars().take(120_000).collect()
    } else {
        sql.to_string()
    };
    if truncated {
        child.label(
            egui::RichText::new("定义较长，已截断预览；查看定义可查看完整内容。")
                .size(11.0)
                .color(tokens.status.warning),
        );
        child.add_space(6.0);
    }
    let mut font = egui::TextStyle::Monospace.resolve(child.style());
    font.size = 12.0;
    let wrap_width = (inner.width() - 18.0).max(120.0);
    let job = sql_preview_job(&preview_text, dialect, font, editor_tokens, wrap_width, None);
    let max_height = child.available_height().max(60.0);
    egui::ScrollArea::vertical()
        .id_salt("object-search-preview-code")
        .max_height(max_height)
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(job).selectable(true));
        });
}

fn preview_table_structure_state(
    ui: &mut egui::Ui,
    area: egui::Rect,
    table: &TableMeta,
    tokens: &Tokens,
) {
    ui.painter().rect_filled(area, 0.0, tokens.surface.overlay);
    let inner = area.shrink2(egui::vec2(14.0, 12.0));
    if inner.width() <= 40.0 || inner.height() <= 20.0 {
        return;
    }
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(clip);
    child.set_width(inner.width());
    egui::ScrollArea::vertical()
        .id_salt("object-search-preview-table-structure")
        .max_height(inner.height())
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    egui::RichText::new("表结构")
                        .strong()
                        .size(12.0)
                        .color(tokens.text.default),
                );
                ui.label(
                    egui::RichText::new(format!("{} 列", table.columns.len()))
                        .size(11.0)
                        .color(tokens.text.muted),
                );
                if let Some(comment) = table
                    .comment
                    .as_deref()
                    .map(str::trim)
                    .filter(|comment| !comment.is_empty())
                {
                    ui.label(
                        egui::RichText::new(comment)
                            .size(11.0)
                            .color(tokens.text.muted),
                    );
                }
            });

            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!("列 ({})", table.columns.len()))
                    .strong()
                    .size(11.0)
                    .color(tokens.text.default),
            );
            if table.columns.is_empty() {
                ui.label(
                    egui::RichText::new("未读取到列信息")
                        .size(11.0)
                        .color(tokens.text.muted),
                );
            }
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
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        egui::RichText::new(&column.name)
                            .monospace()
                            .size(11.5)
                            .strong()
                            .color(tokens.text.default),
                    );
                    ui.label(
                        egui::RichText::new(&column.data_type)
                            .monospace()
                            .size(11.0)
                            .color(tokens.accent.default),
                    );
                    if !tags.is_empty() {
                        ui.label(
                            egui::RichText::new(tags.join(" · "))
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                    if let Some(default) = column
                        .default_value
                        .as_deref()
                        .map(str::trim)
                        .filter(|default| !default.is_empty())
                    {
                        ui.label(
                            egui::RichText::new(format!("DEFAULT {default}"))
                                .monospace()
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                    if let Some(computed) = column
                        .computed
                        .as_deref()
                        .map(str::trim)
                        .filter(|computed| !computed.is_empty())
                    {
                        let persisted = if column.persisted { " PERSISTED" } else { "" };
                        ui.label(
                            egui::RichText::new(format!("AS {computed}{persisted}"))
                                .monospace()
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                    if let Some(collation) = column
                        .collation
                        .as_deref()
                        .map(str::trim)
                        .filter(|collation| !collation.is_empty())
                    {
                        ui.label(
                            egui::RichText::new(format!("COLLATE {collation}"))
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                    if let Some(comment) = column
                        .comment
                        .as_deref()
                        .map(str::trim)
                        .filter(|comment| !comment.is_empty())
                    {
                        ui.label(
                            egui::RichText::new(comment)
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    }
                });
            }

            if !table.indexes.is_empty() {
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(format!("索引 ({})", table.indexes.len()))
                        .strong()
                        .size(11.0)
                        .color(tokens.text.default),
                );
                for index in &table.indexes {
                    let tag = if index.primary {
                        "PK"
                    } else if index.unique {
                        "UNIQUE"
                    } else {
                        "INDEX"
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(&index.name)
                                .monospace()
                                .size(11.0)
                                .color(tokens.text.default),
                        );
                        ui.label(
                            egui::RichText::new(tag)
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                        ui.label(
                            egui::RichText::new(index.columns.join(", "))
                                .monospace()
                                .size(10.5)
                                .color(tokens.text.muted),
                        );
                        if !index.included.is_empty() {
                            ui.label(
                                egui::RichText::new(format!(
                                    "INCLUDE ({})",
                                    index.included.join(", ")
                                ))
                                .size(10.0)
                                .color(tokens.text.muted),
                            );
                        }
                        if let Some(filter) = index
                            .filter
                            .as_deref()
                            .map(str::trim)
                            .filter(|filter| !filter.is_empty())
                        {
                            ui.label(
                                egui::RichText::new(format!("WHERE {filter}"))
                                    .monospace()
                                    .size(10.0)
                                    .color(tokens.text.muted),
                            );
                        }
                    });
                }
            }

            if !table.foreign_keys.is_empty() {
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(format!("外键 ({})", table.foreign_keys.len()))
                        .strong()
                        .size(11.0)
                        .color(tokens.text.default),
                );
                for fk in &table.foreign_keys {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(&fk.name)
                                .monospace()
                                .size(11.0)
                                .color(tokens.text.default),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "({}) → {}({}) ON DELETE {} ON UPDATE {}",
                                fk.columns.join(", "),
                                fk.referenced_table,
                                fk.referenced_columns.join(", "),
                                fk.on_delete,
                                fk.on_update
                            ))
                            .size(10.0)
                            .color(tokens.text.muted),
                        );
                    });
                }
            }

            if !table.check_constraints.is_empty() {
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(format!("CHECK 约束 ({})", table.check_constraints.len()))
                        .strong()
                        .size(11.0)
                        .color(tokens.text.default),
                );
                for check in &table.check_constraints {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(&check.name)
                                .monospace()
                                .size(11.0)
                                .color(tokens.text.default),
                        );
                        ui.label(
                            egui::RichText::new(&check.expression)
                                .monospace()
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                    });
                }
            }

            if !table.triggers.is_empty() {
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(format!("触发器 ({})", table.triggers.len()))
                        .strong()
                        .size(11.0)
                        .color(tokens.text.default),
                );
                for trigger in &table.triggers {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            egui::RichText::new(&trigger.name)
                                .monospace()
                                .size(11.0)
                                .color(tokens.text.default),
                        );
                        ui.label(
                            egui::RichText::new(format!("{} {}", trigger.timing, trigger.events))
                                .size(10.0)
                                .color(tokens.text.muted),
                        );
                        if trigger.disabled {
                            ui.label(
                                egui::RichText::new("禁用")
                                    .size(10.0)
                                    .color(tokens.status.warning),
                            );
                        }
                    });
                }
            }
        });
}

fn preview_error_state(
    ui: &mut egui::Ui,
    area: egui::Rect,
    message: &str,
    tokens: &Tokens,
) {
    let inner = area.shrink2(egui::vec2(12.0, 12.0));
    if inner.width() <= 40.0 || inner.height() <= 20.0 {
        return;
    }
    let clip = ui.clip_rect().intersect(area);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(clip);
    child.set_width(inner.width());
    egui::Frame::new()
        .fill(mix_color(tokens.surface.canvas, tokens.status.danger, 0.08))
        .stroke(egui::Stroke::new(
            1.0,
            mix_color(tokens.border.default, tokens.status.danger, 0.45),
        ))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::same(10))
        .show(&mut child, |ui| {
            ui.set_max_width((inner.width() - 22.0).max(80.0));
            ui.label(egui::RichText::new(message).size(12.0).color(tokens.status.danger));
        });
}

fn object_search_visible_databases(
    connection: &ConnectionProfile,
    metadata: &Metadata,
) -> Vec<String> {
    let mut databases = metadata.databases.clone();
    if connection.kind == ConnectionKind::Sqlite && !databases.iter().any(|db| db == "main") {
        databases.insert(0, "main".to_string());
    }
    if databases.is_empty() {
        if let Some(current) = metadata.current_database.clone() {
            databases.push(current);
        } else if connection.kind != ConnectionKind::Sqlite
            && let Some(database) = connection.database.clone()
        {
            databases.push(database);
        }
    }
    databases.retain(|database| !is_system_database(connection.kind, database));
    databases
}

fn object_search_effective_database(
    scope: ObjectSearchScope,
    selected: Option<&str>,
    visible: &[String],
    current: Option<&str>,
) -> Option<String> {
    if scope != ObjectSearchScope::SingleDatabase {
        return None;
    }
    if let Some(selected) = selected.filter(|value| !value.is_empty())
        && visible.iter().any(|database| database == selected)
    {
        return Some(selected.to_string());
    }
    if let Some(current) = current.filter(|value| !value.is_empty())
        && visible.iter().any(|database| database == current)
    {
        return Some(current.to_string());
    }
    visible.first().cloned()
}

fn object_search_context_key(
    connection: &ConnectionProfile,
    scope: ObjectSearchScope,
    database: Option<&str>,
    query: &str,
    ignore_case: bool,
) -> String {
    format!(
        "{}|{:?}|{}|{}|{}",
        connection.id,
        scope,
        database.unwrap_or(""),
        query,
        ignore_case
    )
}

fn object_match_database(item: &ObjectMatch) -> Option<&str> {
    match &item.target {
        SearchTarget::Table(table) | SearchTarget::View(table) => table.database.as_deref(),
        SearchTarget::Routine(routine) => routine.database.as_deref(),
        SearchTarget::Trigger(table, _) => table.database.as_deref(),
    }
}

fn object_match_schema(item: &ObjectMatch) -> Option<&str> {
    match &item.target {
        SearchTarget::Table(table) | SearchTarget::View(table) => table.schema.as_deref(),
        SearchTarget::Routine(routine) => routine.schema.as_deref(),
        SearchTarget::Trigger(table, _) => table.schema.as_deref(),
    }
}

fn object_match_object_name(item: &ObjectMatch) -> &str {
    match &item.target {
        SearchTarget::Table(table) | SearchTarget::View(table) => &table.name,
        SearchTarget::Routine(routine) => &routine.name,
        SearchTarget::Trigger(_, trigger) => trigger,
    }
}

fn object_match_database_name(item: &ObjectMatch, kind: ConnectionKind) -> &str {
    match object_match_database(item) {
        Some(database) => database,
        None if kind == ConnectionKind::Sqlite => "main",
        None => "",
    }
}

fn is_system_database(kind: ConnectionKind, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match kind {
        ConnectionKind::Sqlite => lower == "temp" || lower.starts_with("sqlite_"),
        ConnectionKind::Mysql => matches!(
            lower.as_str(),
            "information_schema" | "mysql" | "performance_schema" | "sys"
        ),
        ConnectionKind::Mssql => {
            matches!(lower.as_str(), "master" | "tempdb" | "model" | "msdb")
        }
    }
}

fn object_match_is_system(item: &ObjectMatch, kind: ConnectionKind) -> bool {
    if let Some(database) = object_match_database(item)
        && is_system_database(kind, database)
    {
        return true;
    }
    if let Some(schema) = object_match_schema(item) {
        let lower = schema.to_ascii_lowercase();
        if lower == "sys" || lower == "information_schema" {
            return true;
        }
    }
    if kind == ConnectionKind::Sqlite
        && object_match_object_name(item)
            .to_ascii_lowercase()
            .starts_with("sqlite_")
    {
        return true;
    }
    false
}

fn object_match_rank(item: &ObjectMatch, needle: &str, ignore_case: bool) -> u8 {
    if needle.is_empty() {
        return 0;
    }
    if !item.name_matched {
        return 4;
    }
    let name = object_match_object_name(item);
    let (name, needle) = if ignore_case {
        (name.to_lowercase(), needle.to_lowercase())
    } else {
        (name.to_string(), needle.to_string())
    };
    if name == needle {
        0
    } else if name.starts_with(&needle) {
        1
    } else if name.contains(&needle) {
        2
    } else {
        3
    }
}

pub(crate) fn sql_preview_job(
    text: &str,
    dialect: Dialect,
    font: egui::FontId,
    editor_tokens: &EditorTokens,
    wrap_width: f32,
    highlight: Option<&str>,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width.max(80.0);
    let highlight = highlight.map(str::trim).filter(|value| !value.is_empty());
    for token in dbcraft_sql::highlight_sql(text, dialect) {
        let format = egui::TextFormat {
            font_id: font.clone(),
            color: editor_tokens.kind(egui_kind(token.kind)),
            line_height: Some(20.0),
            italics: token.kind == HighlightKind::Comment,
            ..Default::default()
        };
        append_highlighted(&mut job, &text[token.bytes], &format, highlight);
    }
    job
}

fn append_highlighted(
    job: &mut egui::text::LayoutJob,
    segment: &str,
    base: &egui::TextFormat,
    highlight: Option<&str>,
) {
    let Some(needle) = highlight else {
        job.append(segment, 0.0, base.clone());
        return;
    };
    let lower_segment = segment.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_needle.is_empty() {
        job.append(segment, 0.0, base.clone());
        return;
    }
    let mut cursor = 0;
    while cursor < segment.len() {
        let Some(position) = lower_segment[cursor..].find(&lower_needle) else {
            job.append(&segment[cursor..], 0.0, base.clone());
            return;
        };
        let begin = cursor + position;
        let finish = begin + lower_needle.len();
        if !segment.is_char_boundary(begin) || !segment.is_char_boundary(finish) {
            job.append(&segment[cursor..], 0.0, base.clone());
            return;
        }
        if begin > cursor {
            job.append(&segment[cursor..begin], 0.0, base.clone());
        }
        let mut matched = base.clone();
        matched.background = egui::Color32::from_rgba_unmultiplied(250, 204, 21, 72);
        job.append(&segment[begin..finish], 0.0, matched);
        cursor = finish;
    }
}


fn history_entries_filtered(
    store: &HistoryStore,
    search: &str,
    status: Option<bool>,
    dialect: Option<&str>,
    source: Option<&str>,
    connection_id: Option<u64>,
    database: &str,
    sort: HistorySort,
    time_range: HistoryTimeRange,
) -> Vec<HistoryEntry> {
    let needle = search.trim().to_lowercase();
    let database_needle = database.trim().to_lowercase();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    let cutoff = time_range.cutoff_ms(now_ms);
    let mut results: Vec<HistoryEntry> = store
        .entries()
        .iter()
        .filter(|entry| {
            if !needle.is_empty() && !entry.sql.to_lowercase().contains(&needle) {
                return false;
            }
            if let Some(status) = status
                && entry.success != status
            {
                return false;
            }
            if let Some(dialect) = dialect
                && !entry.dialect.eq_ignore_ascii_case(dialect)
            {
                return false;
            }
            if let Some(source) = source
                && !entry.source.eq_ignore_ascii_case(source)
            {
                return false;
            }
            if let Some(connection_id) = connection_id
                && entry.connection_id != Some(connection_id)
            {
                return false;
            }
            if !database_needle.is_empty()
                && !entry
                    .database_name
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&database_needle)
            {
                return false;
            }
            if let Some(cutoff) = cutoff
                && entry.executed_at_ms < cutoff
            {
                return false;
            }
            true
        })
        .cloned()
        .collect();
    match sort {
        HistorySort::TimeDesc => results.sort_by(|left, right| {
            right
                .executed_at_ms
                .cmp(&left.executed_at_ms)
                .then_with(|| right.id.cmp(&left.id))
        }),
        HistorySort::TimeAsc => results.sort_by(|left, right| {
            left.executed_at_ms
                .cmp(&right.executed_at_ms)
                .then_with(|| left.id.cmp(&right.id))
        }),
        HistorySort::DurationDesc => results.sort_by(|left, right| {
            right
                .duration_ms
                .cmp(&left.duration_ms)
                .then_with(|| right.executed_at_ms.cmp(&left.executed_at_ms))
        }),
        HistorySort::DurationAsc => results.sort_by(|left, right| {
            left.duration_ms
                .cmp(&right.duration_ms)
                .then_with(|| right.executed_at_ms.cmp(&left.executed_at_ms))
        }),
    }
    results
}

fn format_history_time(ms: u64) -> String {
    let total_seconds = ms / 1000;
    let days = (total_seconds / 86_400) as i64;
    let remaining = total_seconds % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        remaining / 3600,
        (remaining % 3600) / 60,
        remaining % 60
    )
}

fn history_snippet(sql: &str, query: &str, max_chars: usize) -> String {
    let collapsed = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let needle = query.trim();
    if !needle.is_empty() {
        let lower = collapsed.to_lowercase();
        let lower_needle = needle.to_lowercase();
        if let Some(byte_pos) = lower.find(&lower_needle) {
            let char_pos = lower[..byte_pos].chars().count();
            let needle_chars = needle.chars().count();
            let chars: Vec<char> = collapsed.chars().collect();
            let start = char_pos.saturating_sub(30);
            let end = (char_pos + needle_chars + 70).min(chars.len());
            let mut text: String = chars[start..end].iter().collect();
            if start > 0 {
                text.insert(0, '…');
            }
            if end < chars.len() {
                text.push('…');
            }
            return text;
        }
    }
    if collapsed.chars().count() > max_chars {
        let mut text: String = collapsed.chars().take(max_chars).collect();
        text.push('…');
        text
    } else {
        collapsed
    }
}

fn mask_sensitive_sql(sql: &str) -> String {
    const SENSITIVE: &[&str] = &[
        "password",
        "passwd",
        "pwd",
        "token",
        "secret",
        "access_token",
        "api_key",
        "apikey",
        "authorization",
    ];
    let chars: Vec<char> = sql.chars().collect();
    let mut output = String::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_alphabetic() || ch == '_' {
            let start = index;
            while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_') {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            output.push_str(&word);
            if SENSITIVE.contains(&word.to_lowercase().as_str()) {
                let mut look = index;
                while look < chars.len() && chars[look].is_whitespace() {
                    look += 1;
                }
                if look < chars.len()
                    && chars[look] == '='
                    && chars.get(look + 1) != Some(&'=')
                {
                    while index < look {
                        output.push(chars[index]);
                        index += 1;
                    }
                    output.push('=');
                    index += 1;
                    let mut value_start = index;
                    while value_start < chars.len() && chars[value_start].is_whitespace() {
                        value_start += 1;
                    }
                    while index < value_start {
                        output.push(chars[index]);
                        index += 1;
                    }
                    if index < chars.len() {
                        let first = chars[index];
                        if first == '\'' || first == '"' {
                            let quote = first;
                            index += 1;
                            while index < chars.len() {
                                let current = chars[index];
                                index += 1;
                                if current == quote {
                                    if index < chars.len() && chars[index] == quote {
                                        index += 1;
                                        continue;
                                    }
                                    break;
                                } else if current == '\\' && index < chars.len() {
                                    index += 1;
                                }
                            }
                            output.push_str("'***'");
                            continue;
                        } else if first.is_alphanumeric()
                            || matches!(first, '-' | '_' | '.' | '@' | '$' | ':')
                        {
                            while index < chars.len()
                                && !chars[index].is_whitespace()
                                && !matches!(chars[index], ',' | ';' | ')')
                            {
                                index += 1;
                            }
                            output.push_str("'***'");
                            continue;
                        }
                    }
                }
            }
            continue;
        }
        output.push(ch);
        index += 1;
    }
    output
}

fn history_export_contents(entries: &[HistoryEntry], format: &str) -> String {
    match format {
        "json" => serde_json::to_string_pretty(entries).unwrap_or_default(),
        "sql" => {
            let mut output = String::new();
            for entry in entries {
                output.push_str(&format!(
                    "-- {} · {} · {} ms\n{}\n\n",
                    format_history_time(entry.executed_at_ms),
                    if entry.success { "成功" } else { "失败" },
                    entry.duration_ms,
                    if entry.sql.trim_end().ends_with(';') {
                        entry.sql.clone()
                    } else {
                        format!("{};", entry.sql)
                    }
                ));
            }
            output
        }
        _ => {
            let mut output = String::from(
                "id,executed_at,status,duration_ms,dialect,source,connection,database,sql\n",
            );
            let escape = |value: &str| format!("\"{}\"", value.replace('"', "\"\""));
            for entry in entries {
                output.push_str(&format!(
                    "{},{},{},{},{},{},{},{},{}\n",
                    entry.id,
                    escape(&format_history_time(entry.executed_at_ms)),
                    if entry.success { "success" } else { "failed" },
                    entry.duration_ms,
                    escape(&entry.dialect),
                    escape(&entry.source),
                    escape(&entry.connection_name),
                    escape(entry.database_name.as_deref().unwrap_or("")),
                    escape(&entry.sql),
                ));
            }
            output
        }
    }
}

fn history_connection_id(app: &DbCraftApp, entry: &HistoryEntry) -> Option<u64> {
    entry
        .connection_id
        .filter(|id| app.connections.get(*id).is_some())
        .or_else(|| {
            app.active_tab
                .and_then(|index| app.tabs.get(index))
                .map(|tab| tab.connection_id)
        })
        .or_else(|| app.connections.list().first().map(|profile| profile.id))
}

/// Tabs of SQL editors are prefixed with the connection name so several
/// query tabs can be told apart at a glance.
fn tab_connection_prefix(tab: &QueryTab) -> Option<&str> {
    if tab.table.is_some() || tab.table_design.is_some() {
        return None;
    }
    let name = tab.connection_name.trim();
    (!name.is_empty()).then_some(name)
}

fn tab_title(tab: &QueryTab) -> String {
    let mut title = tab
        .file_path
        .as_ref()
        .map(|path| file_label(path))
        .unwrap_or_else(|| tab.title.clone());
    if tab.file_path.is_some() && tab.editor.is_dirty() {
        title.push('*');
    }
    match tab_connection_prefix(tab) {
        Some(connection) if title.is_empty() => connection.to_string(),
        Some(connection) => format!("{connection} {title}"),
        None => title,
    }
}

fn filters_from_env(columns: &[ColumnMeta]) -> Vec<ColumnFilter> {
    let Ok(value) = std::env::var("DBCRAFT_TABLE_FILTER") else {
        return Vec::new();
    };
    value
        .split(',')
        .filter_map(|part| {
            let mut pieces = part.splitn(3, ':');
            let column_name = pieces.next()?.trim();
            let op = parse_filter_op(pieces.next()?.trim())?;
            let value = pieces.next().unwrap_or("").to_string();
            let column = columns
                .iter()
                .find(|column| column.name.eq_ignore_ascii_case(column_name))?;
            Some(ColumnFilter {
                column: column.name.clone(),
                data_type: column.data_type.clone(),
                op,
                value,
            })
        })
        .collect()
}

fn parse_filter_op(value: &str) -> Option<FilterOp> {
    match value.to_ascii_lowercase().as_str() {
        "contains" | "like" => Some(FilterOp::Contains),
        "eq" | "equals" => Some(FilterOp::Equals),
        "ne" | "not-equals" => Some(FilterOp::NotEquals),
        "gt" => Some(FilterOp::Greater),
        "ge" | "gte" => Some(FilterOp::GreaterEqual),
        "lt" => Some(FilterOp::Less),
        "le" | "lte" => Some(FilterOp::LessEqual),
        "null" | "is-null" => Some(FilterOp::IsNull),
        "not-null" | "is-not-null" => Some(FilterOp::IsNotNull),
        _ => None,
    }
}

fn sort_from_env() -> Vec<SortSpec> {
    let Ok(value) = std::env::var("DBCRAFT_TABLE_SORT") else {
        return Vec::new();
    };
    value
        .split(',')
        .filter_map(|part| {
            let mut pieces = part.split(':');
            let column = pieces.next()?.trim();
            if column.is_empty() {
                return None;
            }
            Some(SortSpec {
                column: column.to_string(),
                descending: pieces
                    .next()
                    .is_some_and(|direction| direction.eq_ignore_ascii_case("desc")),
            })
        })
        .collect()
}

fn sql_preview(sql: &str, max_chars: usize) -> String {
    // Statements after a separator inherit the previous line's trailing
    // comment as leading comment-only lines; hide them in compact previews.
    let mut start = 0usize;
    for line in sql.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("--") || trimmed.starts_with('#') {
            start += line.len();
            continue;
        }
        break;
    }
    let sql = if sql[start..].trim().is_empty() {
        sql
    } else {
        &sql[start..]
    };
    let collapsed = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut preview = collapsed.chars().take(max_chars).collect::<String>();
    if collapsed.chars().count() > max_chars {
        preview.push('…');
    }
    preview
}

/// Groups connections by their optional group name. Named groups sort
/// alphabetically before the ungrouped section, and members keep their input
/// order (recently used first).
/// Searches object definition bodies for the selected database(s) of one
/// connection. Runs on a background thread because it opens a short-lived
/// session and queries one database at a time.
fn search_definition_text(
    connections: &[(ConnectionProfile, Option<ServerConfig>, Vec<String>)],
    needle: &str,
    ignore_case: bool,
) -> Vec<ObjectMatch> {
    let pattern = format!("%{}%", needle.to_lowercase());
    let mut matches = Vec::new();
    for (profile, config, databases) in connections {
        if matches.len() >= 1000 {
            break;
        }
        match profile.kind {
            ConnectionKind::Sqlite => {
                let Ok(session) = SqliteSession::open(&profile.target) else {
                    continue;
                };
                let Ok(result) = session.query_params(
                    "SELECT type, name, tbl_name, sql FROM sqlite_schema \
                     WHERE sql IS NOT NULL AND type IN ('table','view','trigger') \
                       AND LOWER(sql) LIKE ?1 LIMIT 60",
                    &[DbValue::Text(pattern.clone())],
                    100,
                ) else {
                    continue;
                };
                for row in result.rows {
                    let (Some(kind), Some(name), Some(sql)) = (
                        definition_text(&row, 0),
                        definition_text(&row, 1),
                        definition_text(&row, 3),
                    ) else {
                        continue;
                    };
                    if !definition_contains(&sql, needle, ignore_case) {
                        continue;
                    }
                    let table = definition_text(&row, 2).unwrap_or_else(|| name.clone());
                    let (label, target) = match kind.as_str() {
                        "table" => (
                            name.clone(),
                            SearchTarget::Table(TableRef {
                                database: None,
                                schema: None,
                                name,
                            }),
                        ),
                        "view" => (
                            name.clone(),
                            SearchTarget::View(TableRef {
                                database: None,
                                schema: None,
                                name,
                            }),
                        ),
                        "trigger" => (
                            format!("{table}.{name}"),
                            SearchTarget::Trigger(
                                TableRef {
                                    database: None,
                                    schema: None,
                                    name: table,
                                },
                                name,
                            ),
                        ),
                        _ => continue,
                    };
                    matches.push(definition_match(profile, label, &sql, needle, target));
                }
            }
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) = config else {
                    continue;
                };
                let Ok(session) = MysqlSession::connect(config.clone()) else {
                    continue;
                };
                for database in databases {
                    if matches.len() >= 1000 {
                        break;
                    }
                    let params = [
                        DbValue::Text(database.clone()),
                        DbValue::Text(pattern.clone()),
                    ];
                    if let Ok(result) = session.query_params(
                        "SELECT TABLE_SCHEMA, TABLE_NAME, VIEW_DEFINITION FROM information_schema.VIEWS \
                         WHERE TABLE_SCHEMA = ? AND LOWER(VIEW_DEFINITION) LIKE ? LIMIT 50",
                        &params,
                        100,
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(name), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 2),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            matches.push(definition_match(
                                profile,
                                format!("{schema}.{name}"),
                                &definition,
                                needle,
                                SearchTarget::View(TableRef {
                                    database: Some(schema),
                                    schema: None,
                                    name,
                                }),
                            ));
                        }
                    }
                    if let Ok(result) = session.query_params(
                        "SELECT ROUTINE_SCHEMA, ROUTINE_NAME, ROUTINE_TYPE, ROUTINE_DEFINITION \
                         FROM information_schema.ROUTINES \
                         WHERE ROUTINE_SCHEMA = ? AND LOWER(ROUTINE_DEFINITION) LIKE ? LIMIT 50",
                        &params,
                        100,
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(name), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 3),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            let kind = if definition_text(&row, 2)
                                .is_some_and(|kind| kind.eq_ignore_ascii_case("FUNCTION"))
                            {
                                RoutineKind::Function
                            } else {
                                RoutineKind::Procedure
                            };
                            matches.push(definition_match(
                                profile,
                                format!("{schema}.{name}"),
                                &definition,
                                needle,
                                SearchTarget::Routine(RoutineRef {
                                    database: Some(schema),
                                    schema: None,
                                    name,
                                    kind,
                                }),
                            ));
                        }
                    }
                    if let Ok(result) = session.query_params(
                        "SELECT TRIGGER_SCHEMA, TRIGGER_NAME, EVENT_OBJECT_TABLE, ACTION_STATEMENT \
                         FROM information_schema.TRIGGERS \
                         WHERE TRIGGER_SCHEMA = ? AND LOWER(ACTION_STATEMENT) LIKE ? LIMIT 50",
                        &params,
                        100,
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(name), Some(table), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 2),
                                definition_text(&row, 3),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            matches.push(definition_match(
                                profile,
                                format!("{schema}.{table}.{name}"),
                                &definition,
                                needle,
                                SearchTarget::Trigger(
                                    TableRef {
                                        database: Some(schema),
                                        schema: None,
                                        name: table,
                                    },
                                    name,
                                ),
                            ));
                        }
                    }
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) = config else {
                    continue;
                };
                let Ok(session) = MssqlSession::connect(config.clone()) else {
                    continue;
                };
                for database in databases {
                    if matches.len() >= 1000 {
                        break;
                    }
                    if session
                        .execute(
                            &format!("USE {}", dbcraft_schema::quote_mssql(database)),
                            1,
                        )
                        .is_err()
                    {
                        continue;
                    }
                    if let Ok(result) = session.execute_params(
                        "SELECT OBJECT_SCHEMA_NAME(o.object_id), o.name, o.type, m.definition \
                         FROM sys.sql_modules m JOIN sys.objects o ON o.object_id = m.object_id \
                         WHERE o.is_ms_shipped = 0 AND o.type IN ('V','P','FN','IF','TF','FS','FT') \
                           AND LOWER(m.definition) LIKE ?",
                        &[DbValue::Text(pattern.clone())],
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(name), Some(kind), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 2),
                                definition_text(&row, 3),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            let label = format!("{database}.{schema}.{name}");
                            let target = match kind.trim().to_ascii_uppercase().as_str() {
                                "V" => SearchTarget::View(TableRef {
                                    database: Some(database.clone()),
                                    schema: Some(schema),
                                    name,
                                }),
                                "P" => SearchTarget::Routine(RoutineRef {
                                    database: Some(database.clone()),
                                    schema: Some(schema),
                                    name,
                                    kind: RoutineKind::Procedure,
                                }),
                                _ => SearchTarget::Routine(RoutineRef {
                                    database: Some(database.clone()),
                                    schema: Some(schema),
                                    name,
                                    kind: RoutineKind::Function,
                                }),
                            };
                            matches.push(definition_match(
                                profile,
                                label,
                                &definition,
                                needle,
                                target,
                            ));
                        }
                    }
                    if let Ok(result) = session.execute_params(
                        "SELECT OBJECT_SCHEMA_NAME(t.parent_id), OBJECT_NAME(t.parent_id), t.name, m.definition \
                         FROM sys.triggers t JOIN sys.sql_modules m ON m.object_id = t.object_id \
                         WHERE t.is_ms_shipped = 0 AND LOWER(m.definition) LIKE ?",
                        &[DbValue::Text(pattern.clone())],
                    ) {
                        for row in result.rows {
                            let (Some(schema), Some(table), Some(name), Some(definition)) = (
                                definition_text(&row, 0),
                                definition_text(&row, 1),
                                definition_text(&row, 2),
                                definition_text(&row, 3),
                            ) else {
                                continue;
                            };
                            if !definition_contains(&definition, needle, ignore_case) {
                                continue;
                            }
                            matches.push(definition_match(
                                profile,
                                format!("{database}.{schema}.{table}.{name}"),
                                &definition,
                                needle,
                                SearchTarget::Trigger(
                                    TableRef {
                                        database: Some(database.clone()),
                                        schema: Some(schema),
                                        name: table,
                                    },
                                    name,
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }
    matches
}

fn definition_contains(text: &str, needle: &str, ignore_case: bool) -> bool {
    if needle.is_empty() {
        return true;
    }
    if ignore_case {
        text.to_lowercase().contains(&needle.to_lowercase())
    } else {
        text.contains(needle)
    }
}

fn definition_match(
    profile: &ConnectionProfile,
    label: String,
    definition: &str,
    needle: &str,
    target: SearchTarget,
) -> ObjectMatch {
    ObjectMatch {
        connection_id: profile.id,
        connection_kind: profile.kind,
        connection_name: profile.name.clone(),
        label,
        detail: format!("定义 · {}", definition_snippet(definition, needle)),
        target,
        name_matched: false,
        definition_matched: true,
    }
}

fn definition_text(row: &[DbValue], index: usize) -> Option<String> {
    row.get(index).map(DbValue::display).filter(|text| !text.is_empty())
}

/// A one-line excerpt around the first case-insensitive hit.
fn definition_snippet(text: &str, needle: &str) -> String {
    if needle.is_empty() {
        return "定义命中".into();
    }
    let hay: Vec<char> = text.chars().collect();
    let lower: Vec<char> = hay.iter().map(|c| c.to_ascii_lowercase()).collect();
    let needle: Vec<char> = needle.chars().map(|c| c.to_ascii_lowercase()).collect();
    let position = lower
        .windows(needle.len())
        .position(|window| window == needle.as_slice());
    let Some(position) = position else {
        return "定义命中".into();
    };
    let start = position.saturating_sub(30);
    let end = (position + needle.len() + 70).min(hay.len());
    let mut snippet: String = hay[start..end].iter().collect();
    snippet = snippet.replace(['\r', '\n', '\t'], " ");
    if start > 0 {
        snippet.insert(0, '…');
    }
    if end < hay.len() {
        snippet.push('…');
    }
    snippet
}

#[cfg(test)]
fn push_object_match(
    matches: &mut Vec<ObjectMatch>,
    profile: &ConnectionProfile,
    needle: &str,
    label: String,
    detail: String,
    target: SearchTarget,
) {
    push_object_match_with(matches, profile, needle, true, label, detail, target);
}

fn push_object_match_with(
    matches: &mut Vec<ObjectMatch>,
    profile: &ConnectionProfile,
    needle: &str,
    ignore_case: bool,
    label: String,
    detail: String,
    target: SearchTarget,
) {
    let matches_text = |text: &str| {
        if needle.is_empty() {
            return true;
        }
        if ignore_case {
            text.to_lowercase().contains(&needle.to_lowercase())
        } else {
            text.contains(needle)
        }
    };
    if matches_text(&label)
        || matches_text(&detail)
        || matches_text(&profile.name)
        || matches_text(profile.kind.label())
    {
        matches.push(ObjectMatch {
            connection_id: profile.id,
            connection_kind: profile.kind,
            connection_name: profile.name.clone(),
            label,
            detail,
            target,
            name_matched: true,
            definition_matched: false,
        });
    }
}

/// One collapsible object section in the export dialog.
fn show_export_selection(
    ui: &mut egui::Ui,
    label: &str,
    section: crate::features::db_export::ExportSection,
    universe: &[String],
    selection: &mut crate::features::db_export::ExportSelection,
) {
    if universe.is_empty() {
        return;
    }
    let selected = selection.selected_count(section, universe);
    egui::CollapsingHeader::new(format!("{label} ({selected}/{})", universe.len()))
        .id_salt(("export-selection", label))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("全选").clicked() {
                    selection.select_all(section);
                }
                if ui.small_button("全不选").clicked() {
                    selection.select_none(section);
                }
            });
            for name in universe {
                let mut checked = selection.includes(section, name);
                if ui.checkbox(&mut checked, name).changed() {
                    selection.set(section, name, checked, universe);
                }
            }
        });
}

fn collapsing_is_open(nodes: &[String], key: &str, default_open: bool) -> bool {
    let collapse_key = format!("-{key}");
    let expand_key = format!("+{key}");
    if nodes.iter().any(|item| item == &expand_key) {
        true
    } else if nodes.iter().any(|item| item == &collapse_key) {
        false
    } else {
        default_open
    }
}

/// Flips the stored open state after a header click and returns whether the
/// settings need saving.
fn record_collapsing_click(nodes: &mut Vec<String>, key: &str, default_open: bool) -> bool {
    let was_open = collapsing_is_open(nodes, key, default_open);
    let collapse_key = format!("-{key}");
    let expand_key = format!("+{key}");
    nodes.retain(|item| item != &collapse_key && item != &expand_key);
    if was_open {
        nodes.push(collapse_key);
    } else {
        nodes.push(expand_key);
    }
    true
}

fn dialect_color(kind: ConnectionKind, dark: bool) -> egui::Color32 {
    match kind {
        ConnectionKind::Sqlite => {
            if dark {
                egui::Color32::from_rgb(56, 189, 248)
            } else {
                egui::Color32::from_rgb(2, 132, 199)
            }
        }
        ConnectionKind::Mysql => {
            if dark {
                egui::Color32::from_rgb(251, 191, 36)
            } else {
                egui::Color32::from_rgb(180, 83, 9)
            }
        }
        ConnectionKind::Mssql => {
            if dark {
                egui::Color32::from_rgb(192, 132, 252)
            } else {
                egui::Color32::from_rgb(126, 34, 206)
            }
        }
    }
}

fn paint_transfer_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let scale = rect.width() / 24.0;
    let at = |x: f32, y: f32| {
        egui::pos2(rect.left() + x * scale, rect.top() + y * scale)
    };
    let stroke = egui::Stroke::new((rect.width() / 11.0).max(1.25), color);
    painter.line(vec![at(8.0, 19.0), at(8.0, 5.0)], stroke);
    painter.line(vec![at(4.0, 9.0), at(8.0, 5.0), at(12.0, 9.0)], stroke);
    painter.line(vec![at(16.0, 5.0), at(16.0, 19.0)], stroke);
    painter.line(vec![at(12.0, 15.0), at(16.0, 19.0), at(20.0, 15.0)], stroke);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DefinitionHint {
    Routine,
    Function,
    Relation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DefinitionObjectKind {
    Table,
    View,
    Procedure,
    Function,
}

struct DefinitionQuery {
    database: Option<String>,
    schema: Option<String>,
    name: String,
}

fn definition_lex_state_blocks(chars: &[char], cursor: usize) -> bool {
    let mut index = 0;
    while index < cursor && index < chars.len() {
        let character = chars[index];
        if character == '\'' {
            let start = index;
            index += 1;
            let mut closed = false;
            while index < chars.len() {
                if chars[index] == '\'' {
                    if index + 1 < chars.len() && chars[index + 1] == '\'' {
                        index += 2;
                        continue;
                    }
                    closed = true;
                    break;
                }
                index += 1;
            }
            let close = if closed { index } else { chars.len() };
            if cursor > start && cursor <= close {
                return true;
            }
            index = if closed {
                index + 1
            } else {
                chars.len()
            };
            continue;
        }
        if character == '-' && chars.get(index + 1) == Some(&'-') {
            index += 2;
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            if cursor <= index {
                return true;
            }
            continue;
        }
        if character == '/' && chars.get(index + 1) == Some(&'*') {
            let mut depth = 1usize;
            index += 2;
            while index < chars.len() && depth > 0 {
                if chars[index] == '/' && chars.get(index + 1) == Some(&'*') {
                    depth += 1;
                    index += 2;
                } else if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            if cursor < index {
                return true;
            }
            continue;
        }
        index += 1;
    }
    false
}

fn definition_bare_char(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '$' | '#' | '@')
}

fn definition_piece_start(character: char) -> bool {
    definition_bare_char(character) || matches!(character, '[' | '"' | '`')
}

fn parse_definition_piece(
    chars: &[char],
    start: usize,
    end: usize,
) -> Option<(String, usize)> {
    let first = *chars.get(start)?;
    if matches!(first, '[' | '"' | '`') {
        let close = if first == '[' { ']' } else { first };
        let mut index = start + 1;
        let mut piece = String::new();
        while index < end {
            if chars[index] == close {
                if index + 1 < end && chars[index + 1] == close {
                    piece.push(close);
                    index += 2;
                    continue;
                }
                return Some((piece, index + 1));
            }
            piece.push(chars[index]);
            index += 1;
        }
        None
    } else if definition_bare_char(first) {
        let mut index = start;
        let mut piece = String::new();
        while index < end && definition_bare_char(chars[index]) {
            piece.push(chars[index]);
            index += 1;
        }
        Some((piece, index))
    } else {
        None
    }
}

fn parse_definition_chain(
    chars: &[char],
    start: usize,
    end: usize,
) -> Option<(usize, usize, Vec<String>)> {
    if start >= end || !definition_piece_start(chars[start]) {
        return None;
    }
    let mut pieces = Vec::new();
    let mut position = start;
    let mut last_end = start;
    loop {
        if position < end && definition_piece_start(chars[position]) {
            let (piece, next) = parse_definition_piece(chars, position, end)?;
            pieces.push(piece);
            last_end = next;
            position = next;
        } else if !pieces.is_empty() {
            // `db..name`: an empty segment between two dots.
            pieces.push(String::new());
            last_end = position;
        } else {
            break;
        }
        let mut look = position;
        while look < end && chars[look].is_whitespace() {
            look += 1;
        }
        if look < end && chars[look] == '.' {
            position = look + 1;
            while position < end && chars[position].is_whitespace() {
                position += 1;
            }
            continue;
        }
        break;
    }
    Some((start, last_end, pieces))
}

fn definition_hint_at(
    chars: &[char],
    line_start: usize,
    chain_start: usize,
    chain_end: usize,
) -> Option<DefinitionHint> {
    let mut before_end = chain_start;
    while before_end > line_start
        && (chars[before_end - 1].is_whitespace() || chars[before_end - 1] == '(')
    {
        before_end -= 1;
    }
    let mut before_start = before_end;
    while before_start > line_start && definition_bare_char(chars[before_start - 1]) {
        before_start -= 1;
    }
    let keyword: String = chars[before_start..before_end]
        .iter()
        .collect::<String>()
        .to_ascii_uppercase();
    if matches!(
        keyword.as_str(),
        "EXEC" | "EXECUTE" | "CALL" | "PROCEDURE" | "PROC" | "FUNCTION"
    ) {
        return Some(DefinitionHint::Routine);
    }
    let mut after = chain_end;
    while after < chars.len() && chars[after].is_whitespace() {
        after += 1;
    }
    if chars.get(after) == Some(&'(') {
        return Some(DefinitionHint::Function);
    }
    if matches!(
        keyword.as_str(),
        "FROM" | "JOIN" | "UPDATE" | "INTO" | "TABLE" | "VIEW" | "TRUNCATE" | "REFERENCES"
    ) {
        return Some(DefinitionHint::Relation);
    }
    None
}

/// Extracts the possibly qualified identifier under the caret, plus a hint
/// from the surrounding SQL (`EXEC dbo.sp_x` → routine, `FROM dbo.t` →
/// relation, `dbo.fn(` → function). Mirrors `extractDefinitionTarget` in the
/// reference renderer.
fn definition_target_at(
    text: &str,
    position: Pos,
) -> Option<(Vec<String>, Option<DefinitionHint>)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let cursor = pos_to_char_index(text, position).min(chars.len());
    if definition_lex_state_blocks(&chars, cursor) {
        return None;
    }
    let mut line_start = cursor;
    while line_start > 0 && chars[line_start - 1] != '\n' {
        line_start -= 1;
    }
    let mut line_end = cursor;
    while line_end < chars.len() && chars[line_end] != '\n' {
        line_end += 1;
    }

    let mut scan = line_start;
    while scan < line_end {
        if definition_piece_start(chars[scan])
            && let Some((start, end, pieces)) = parse_definition_chain(&chars, scan, line_end)
        {
            if cursor >= start && cursor <= end {
                if pieces.is_empty()
                    || pieces.len() > 4
                    || pieces.first().is_some_and(|piece| piece.is_empty())
                    || pieces.last().is_some_and(|piece| piece.is_empty())
                    || pieces
                        .iter()
                        .any(|piece| piece.starts_with('@') || piece.starts_with('#'))
                {
                    return None;
                }
                let hint = definition_hint_at(&chars, line_start, start, end);
                return Some((pieces, hint));
            }
            scan = end.max(scan + 1);
            continue;
        }
        scan += 1;
    }
    None
}

fn resolve_definition_query(
    metadata: &Metadata,
    kind: ConnectionKind,
    parts: &[String],
) -> Option<DefinitionQuery> {
    let (database, schema, name) = match kind {
        ConnectionKind::Mssql => match parts {
            [name] => (metadata.current_database.clone(), None, name.clone()),
            [schema, name] => (
                metadata.current_database.clone(),
                Some(schema.clone()),
                name.clone(),
            ),
            [database, schema, name] => (
                Some(database.clone()),
                Some(if schema.is_empty() {
                    "dbo".to_string()
                } else {
                    schema.clone()
                }),
                name.clone(),
            ),
            _ => return None,
        },
        ConnectionKind::Mysql => match parts {
            [name] => (metadata.current_database.clone(), None, name.clone()),
            [database, name] => (Some(database.clone()), None, name.clone()),
            _ => return None,
        },
        ConnectionKind::Sqlite => {
            let name = parts.last()?.clone();
            (None, None, name)
        }
    };
    if name.is_empty()
        || database.as_deref() == Some("")
        || schema.as_deref() == Some("")
    {
        return None;
    }
    Some(DefinitionQuery {
        database,
        schema,
        name,
    })
}

fn definition_text_matches(actual: Option<&str>, expected: Option<&str>) -> bool {
    match expected {
        Some(expected) => actual.is_some_and(|actual| actual.eq_ignore_ascii_case(expected)),
        None => true,
    }
}

fn definition_rank(hint: Option<DefinitionHint>, kind: DefinitionObjectKind) -> u8 {
    match hint {
        Some(DefinitionHint::Routine) => match kind {
            DefinitionObjectKind::Procedure => 0,
            DefinitionObjectKind::Function => 1,
            DefinitionObjectKind::Table | DefinitionObjectKind::View => 2,
        },
        Some(DefinitionHint::Function) => match kind {
            DefinitionObjectKind::Function => 0,
            DefinitionObjectKind::Procedure => 1,
            DefinitionObjectKind::Table | DefinitionObjectKind::View => 2,
        },
        Some(DefinitionHint::Relation) => match kind {
            DefinitionObjectKind::Table => 0,
            DefinitionObjectKind::View => 1,
            DefinitionObjectKind::Function => 2,
            DefinitionObjectKind::Procedure => 3,
        },
        None => match kind {
            DefinitionObjectKind::Table => 0,
            DefinitionObjectKind::View => 1,
            DefinitionObjectKind::Procedure | DefinitionObjectKind::Function => 2,
        },
    }
}

fn find_definition(
    metadata: &Metadata,
    kind: ConnectionKind,
    parts: &[String],
    hint: Option<DefinitionHint>,
) -> Option<DefinitionTarget> {
    let query = resolve_definition_query(metadata, kind, parts)?;
    let mut candidates: Vec<(u8, bool, DefinitionTarget)> = Vec::new();
    let mut add_table = |table: &TableMeta, object_kind: DefinitionObjectKind| {
        if !table.name.eq_ignore_ascii_case(&query.name)
            || !definition_text_matches(table.database.as_deref(), query.database.as_deref())
            || !definition_text_matches(table.schema.as_deref(), query.schema.as_deref())
        {
            return;
        }
        let is_dbo = kind == ConnectionKind::Mssql
            && table
                .schema
                .as_deref()
                .is_some_and(|schema| schema.eq_ignore_ascii_case("dbo"));
        candidates.push((
            definition_rank(hint, object_kind),
            is_dbo,
            DefinitionTarget::Table(TableRef {
                database: table.database.clone(),
                schema: table.schema.clone(),
                name: table.name.clone(),
            }),
        ));
    };
    for table in &metadata.tables {
        add_table(table, DefinitionObjectKind::Table);
    }
    for view in &metadata.views {
        add_table(view, DefinitionObjectKind::View);
    }
    for routine in &metadata.routines {
        if !routine.name.eq_ignore_ascii_case(&query.name)
            || !definition_text_matches(routine.database.as_deref(), query.database.as_deref())
            || !definition_text_matches(routine.schema.as_deref(), query.schema.as_deref())
        {
            continue;
        }
        let object_kind = match routine.kind {
            RoutineKind::Procedure => DefinitionObjectKind::Procedure,
            RoutineKind::Function => DefinitionObjectKind::Function,
        };
        let is_dbo = kind == ConnectionKind::Mssql
            && routine
                .schema
                .as_deref()
                .is_some_and(|schema| schema.eq_ignore_ascii_case("dbo"));
        candidates.push((
            definition_rank(hint, object_kind),
            is_dbo,
            DefinitionTarget::Routine(RoutineRef {
                database: routine.database.clone(),
                schema: routine.schema.clone(),
                name: routine.name.clone(),
                kind: routine.kind,
            }),
        ));
    }
    candidates.sort_by_key(|(rank, is_dbo, _)| (*rank, !*is_dbo));
    if let Some((_, _, target)) = candidates.into_iter().next() {
        return Some(target);
    }

    if hint == Some(DefinitionHint::Routine) {
        return None;
    }
    // A bare column name resolves to its table, as before.
    let mut tables: Vec<&TableMeta> = metadata
        .tables
        .iter()
        .filter(|table| {
            table
                .columns
                .iter()
                .any(|column| column.name.eq_ignore_ascii_case(&query.name))
        })
        .collect();
    tables.sort_by_key(|table| {
        (
            !definition_text_matches(table.database.as_deref(), query.database.as_deref()),
            !definition_text_matches(table.schema.as_deref(), query.schema.as_deref()),
        )
    });
    tables.first().map(|table| {
        DefinitionTarget::Table(TableRef {
            database: table.database.clone(),
            schema: table.schema.clone(),
            name: table.name.clone(),
        })
    })
}

fn insert_value(text: &str, data_type: &str, not_null: bool) -> DbValue {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("NULL") {
        return DbValue::Null;
    }
    if trimmed.is_empty() && !not_null {
        return DbValue::Null;
    }
    let upper = data_type.to_uppercase();
    if (upper.contains("INT") || upper.contains("BOOL"))
        && let Ok(value) = trimmed.parse::<i64>()
    {
        return DbValue::Integer(value);
    }
    if ["REAL", "FLOA", "DOUB", "NUM", "DEC"]
        .iter()
        .any(|keyword| upper.contains(keyword))
        && let Ok(value) = trimmed.parse::<f64>()
    {
        return DbValue::Real(value);
    }
    DbValue::Text(text.to_string())
}

/// First keyword of a statement, skipping leading whitespace, `--` comments
/// and `/* ... */` blocks.
fn leading_statement_keyword(sql: &str) -> String {
    let mut rest = sql.trim_start();
    loop {
        if let Some(tail) = rest.strip_prefix("--") {
            rest = tail.find('\n').map_or("", |index| &tail[index + 1..]);
            rest = rest.trim_start();
        } else if let Some(tail) = rest.strip_prefix("/*") {
            rest = tail.find("*/").map_or("", |index| &tail[index + 2..]);
            rest = rest.trim_start();
        } else {
            break;
        }
    }
    rest.split(|character: char| {
        character.is_whitespace() || matches!(character, '(' | ';' | '\n' | '\r')
    })
    .next()
    .unwrap_or("")
    .to_ascii_uppercase()
}

const PLAN_SQL_LIMIT_CHARS: usize = 1_000_000;

struct ExplainedPlan {
    statement_text: Option<String>,
    result: Result<PlanView, String>,
}

fn plan_sql_source(text: &str, selected: &str) -> String {
    let selected = selected.trim();
    if selected.is_empty() {
        text.to_string()
    } else {
        selected.to_string()
    }
}

fn prepare_plan_statements(sql: &str, dialect: Dialect) -> Result<Vec<String>, String> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err("SQL 不能为空".into());
    }
    if sql.chars().count() > PLAN_SQL_LIMIT_CHARS {
        return Err("SQL 超过 1 MB，无法分析；请拆分语句或保存为 .sql 文件".into());
    }
    let statements: Vec<String> = split_statements(trimmed, dialect)
        .into_iter()
        .filter(|statement| !leading_statement_keyword(statement).is_empty())
        .collect();
    if statements.is_empty() {
        return Err("没有可分析的语句".into());
    }
    Ok(statements)
}

fn actual_plan_unavailable_reason(
    kind: ConnectionKind,
    read_only: bool,
) -> Option<&'static str> {
    match kind {
        ConnectionKind::Sqlite => Some("实际执行计划目前支持 MySQL / MSSQL（SQLite 不支持）"),
        _ if read_only => Some("当前为只读连接，不支持实际执行计划。"),
        _ => None,
    }
}

fn plan_summary_text(blocks: &[PlanBlock], elapsed_ms: f64) -> String {
    let ok = blocks.iter().filter(|block| block.is_ok()).count();
    let failed = blocks.len() - ok;
    let mut text = format!("{} 条 · 成功 {ok}", blocks.len());
    if failed > 0 {
        text.push_str(&format!(" · 失败 {failed}"));
    }
    text.push_str(&format!(" · {elapsed_ms:.0} ms"));
    text
}

/// Generates the estimated or actual plan(s) for one statement. MSSQL batches
/// can contain several top-level statements without semicolons; those are
/// returned as one `ExplainedPlan` per top-level `StmtSimple`.
fn explain_statement_plans(
    session: &dyn Session,
    kind: ConnectionKind,
    statement: &str,
    actual: bool,
) -> Result<Vec<ExplainedPlan>, String> {
    match kind {
        ConnectionKind::Mssql => {
            let documents = if actual {
                session.actual_plans(statement)
            } else {
                session.estimated_plans(statement)
            }
            .map_err(|error| error.to_string())?;
            if documents.is_empty() {
                return Err(if actual {
                    "SET STATISTICS XML 没有返回 Showplan".into()
                } else {
                    "SET SHOWPLAN_XML 没有返回 Showplan".into()
                });
            }
            let joined = documents.join("\n");
            let parts = PlanView::mssql_statement_plans(&joined);
            if parts.is_empty() {
                return Err("没有返回可解析的 Showplan".into());
            }
            Ok(parts
                .into_iter()
                .map(|part| ExplainedPlan {
                    statement_text: part.statement_text,
                    result: part.result,
                })
                .collect())
        }
        ConnectionKind::Mysql if actual => {
            let text = session
                .actual_plan(statement)
                .map_err(|error| error.to_string())?;
            Ok(vec![ExplainedPlan {
                statement_text: None,
                result: PlanView::from_mysql_analyze(&text),
            }])
        }
        ConnectionKind::Mysql => {
            let explain = format!("EXPLAIN FORMAT=JSON {statement}");
            match session.execute(&explain, 5_000) {
                Ok(result) => {
                    let parsed = result
                        .rows
                        .first()
                        .and_then(|row| row.first())
                        .map(|value| value.display())
                        .ok_or_else(|| "EXPLAIN 没有返回 JSON".to_string())
                        .and_then(|json| PlanView::from_mysql_json(&json));
                    Ok(vec![ExplainedPlan {
                        statement_text: None,
                        result: parsed,
                    }])
                }
                Err(error) => Err(error.to_string()),
            }
        }
        ConnectionKind::Sqlite => {
            if actual {
                return Err("SQLite 没有实际执行计划".into());
            }
            let explain = format!("EXPLAIN QUERY PLAN {statement}");
            match session.execute(&explain, 5_000) {
                Ok(result) => Ok(vec![ExplainedPlan {
                    statement_text: None,
                    result: Ok(PlanView::from_rows(&result.rows)),
                }]),
                Err(error) => Err(error.to_string()),
            }
        }
    }
}

/// Generates an estimated plan for one statement using the engine's EXPLAIN
/// facility.
#[cfg(test)]
fn explain_statement(
    session: &dyn Session,
    kind: ConnectionKind,
    statement: &str,
) -> Result<PlanView, String> {
    explain_statement_plans(session, kind, statement, false)?
        .into_iter()
        .next()
        .ok_or_else(|| "没有返回执行计划".to_string())?
        .result
}

fn collect_plan_blocks_with_statements(
    session: &dyn Session,
    kind: ConnectionKind,
    _dialect: Dialect,
    statements: &[String],
    actual: bool,
    previous_plans: &mut Vec<Option<PlanSnapshot>>,
) -> PlanBuildOutcome {
    let started = Instant::now();
    let mut blocks: Vec<PlanBlock> = Vec::new();
    for statement in statements {
        let index = blocks.len();
        if let Some(reason) = plan_unsupported_reason(kind, statement, actual) {
            blocks.push(PlanBlock {
                index,
                sql: statement.clone(),
                elapsed_ms: 0.0,
                error: Some(reason),
                plan: None,
                collapsed: false,
                notice: None,
            });
            continue;
        }
        let statement_started = Instant::now();
        let explained = explain_statement_plans(session, kind, statement, actual);
        let elapsed_ms = statement_started.elapsed().as_secs_f64() * 1000.0;
        match explained {
            Ok(parts) => {
                if parts.is_empty() {
                    blocks.push(PlanBlock {
                        index,
                        sql: statement.clone(),
                        elapsed_ms,
                        error: Some("数据库没有返回执行计划".into()),
                        plan: None,
                        collapsed: false,
                        notice: None,
                    });
                    continue;
                }
                for part in parts {
                    let index = blocks.len();
                    let sql = part
                        .statement_text
                        .filter(|text| !text.trim().is_empty())
                        .unwrap_or_else(|| statement.clone());
                    match part.result {
                        Ok(mut plan) => {
                            let comparison = previous_plans
                                .get(index)
                                .and_then(|previous| previous.as_ref())
                                .map(|previous| plan.compare(previous));
                            let snapshot = plan.snapshot();
                            if previous_plans.len() <= index {
                                previous_plans.resize(index + 1, None);
                            }
                            previous_plans[index] = Some(snapshot);
                            plan.set_comparison(comparison);
                            blocks.push(PlanBlock {
                                index,
                                sql,
                                elapsed_ms,
                                error: None,
                                plan: Some(plan),
                                collapsed: false,
                                notice: None,
                            });
                        }
                        Err(error) => blocks.push(PlanBlock {
                            index,
                            sql,
                            elapsed_ms,
                            error: Some(error),
                            plan: None,
                            collapsed: false,
                            notice: None,
                        }),
                    }
                }
            }
            Err(error) => blocks.push(PlanBlock {
                index,
                sql: statement.clone(),
                elapsed_ms,
                error: Some(error),
                plan: None,
                collapsed: false,
                notice: None,
            }),
        }
    }
    PlanBuildOutcome {
        blocks,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

#[cfg(test)]
fn collect_plan_blocks(
    session: &dyn Session,
    kind: ConnectionKind,
    dialect: Dialect,
    sql: &str,
    actual: bool,
    previous_plans: &mut Vec<Option<PlanSnapshot>>,
) -> PlanBuildOutcome {
    let statements = prepare_plan_statements(sql, dialect).unwrap_or_default();
    collect_plan_blocks_with_statements(
        session,
        kind,
        dialect,
        &statements,
        actual,
        previous_plans,
    )
}

/// Actual plans really execute the submitted SQL. Only readonly SELECT is
/// accepted: reject WITH / DML / DDL / EXEC and `SELECT ... INTO`,
/// `FOR UPDATE` / `FOR SHARE` / `LOCK IN SHARE MODE`.
fn actual_plan_is_readonly_select(kind: ConnectionKind, statement: &str) -> bool {
    if leading_statement_keyword(statement) != "SELECT" {
        return false;
    }
    let dialect = match kind {
        ConnectionKind::Sqlite => Dialect::Sqlite,
        ConnectionKind::Mysql => Dialect::MySql,
        ConnectionKind::Mssql => Dialect::MsSql,
    };
    let masked = dbcraft_sql::mask_sql(statement, dialect);
    let tokens: Vec<String> = masked
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .filter(|token| !token.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "insert"
                | "update"
                | "delete"
                | "merge"
                | "exec"
                | "execute"
                | "create"
                | "alter"
                | "drop"
                | "truncate"
                | "into"
                | "grant"
                | "revoke"
                | "deny"
        )
    }) {
        return false;
    }
    if tokens
        .windows(2)
        .any(|pair| pair == ["for", "update"] || pair == ["for", "share"])
    {
        return false;
    }
    if tokens
        .windows(4)
        .any(|words| words == ["lock", "in", "share", "mode"])
    {
        return false;
    }
    true
}

/// Explains why a statement cannot be analysed, instead of letting the engine
/// return a generic syntax error. `actual` selects the "actual plan" path,
/// which truly executes the statement on MySQL / MSSQL.
fn plan_unsupported_reason(
    kind: ConnectionKind,
    statement: &str,
    actual: bool,
) -> Option<String> {
    let keyword = leading_statement_keyword(statement);
    if keyword.is_empty() {
        return Some("没有可分析的语句".into());
    }
    if keyword == "EXPLAIN" {
        return Some("语句已经是 EXPLAIN；请直接分析原始 SELECT / DML 语句".into());
    }
    if actual && !actual_plan_is_readonly_select(kind, statement) {
        return Some(
            "实际计划只支持只读 SELECT（不含 WITH / SELECT INTO / FOR UPDATE / FOR SHARE / \
             LOCK IN SHARE MODE 或批内其他写语句）；该语句已跳过。"
                .into(),
        );
    }
    match kind {
        ConnectionKind::Mysql => {
            if ["SELECT", "WITH", "TABLE", "VALUES", "INSERT", "UPDATE", "DELETE", "REPLACE"]
                .contains(&keyword.as_str())
            {
                return None;
            }
            Some(match keyword.as_str() {
                "CALL" | "EXEC" => {
                    "MySQL 的 EXPLAIN 不会展开存储过程内部语句：请打开过程定义，分析其中的 SQL"
                        .into()
                }
                "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" => {
                    format!("MySQL 的 EXPLAIN 不支持 {keyword} 等 DDL 语句")
                }
                "SHOW" | "DESCRIBE" | "DESC" | "USE" | "SET" | "GRANT" | "REVOKE"
                | "ANALYZE" | "OPTIMIZE" | "REPAIR" | "LOCK" | "UNLOCK" => format!(
                    "MySQL 的 EXPLAIN 只支持 SELECT / INSERT / UPDATE / DELETE / REPLACE，不支持 {keyword}"
                ),
                _ => format!("MySQL 的 EXPLAIN 不支持 {keyword} 语句"),
            })
        }
        ConnectionKind::Mssql => {
            if keyword == "SET" || keyword == "USE" || keyword == "GO" {
                return Some(format!(
                    "MSSQL 的执行计划不支持 {keyword}：请分析查询或 DML 语句"
                ));
            }
            if actual && ["CREATE", "ALTER", "DROP", "TRUNCATE"].contains(&keyword.as_str()) {
                return Some(format!(
                    "实际计划会真正执行语句，因此不支持 {keyword} 等 DDL；请改用「执行计划」"
                ));
            }
            None
        }
        ConnectionKind::Sqlite => {
            if ["SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "REPLACE"].contains(&keyword.as_str())
            {
                return None;
            }
            Some(match keyword.as_str() {
                "PRAGMA" | "ATTACH" | "DETACH" | "VACUUM" | "ANALYZE" | "REINDEX" => format!(
                    "SQLite 的 EXPLAIN QUERY PLAN 对 {keyword} 没有可用的计划"
                ),
                "CREATE" | "ALTER" | "DROP" => format!(
                    "SQLite 的 EXPLAIN QUERY PLAN 只分析查询与 DML，不支持 {keyword}"
                ),
                _ => format!("SQLite 的 EXPLAIN QUERY PLAN 不支持 {keyword} 语句"),
            })
        }
    }
}

/// Reads one key combination for the Settings shortcut capture field.
///
/// Returns `Some(Some(accelerator))` when a combination was captured,
/// `Some(None)` when the user cancelled with Escape, and `None` while the
/// field is still waiting for a key.
fn capture_shortcut_key(ctx: &egui::Context) -> Option<Option<String>> {
    let is_modifier_key = |key: egui::Key| {
        matches!(
            key,
            egui::Key::ShiftLeft
                | egui::Key::ShiftRight
                | egui::Key::ControlLeft
                | egui::Key::ControlRight
                | egui::Key::AltLeft
                | egui::Key::AltRight
                | egui::Key::SuperLeft
                | egui::Key::SuperRight
        )
    };
    let mut caught: Option<Option<String>> = None;
    ctx.input_mut(|input| {
        let events = std::mem::take(&mut input.events);
        let mut kept = Vec::with_capacity(events.len());
        for event in events {
            match &event {
                // Swallow typed characters so they do not leak into the app
                // or focus navigation while the shortcut field is listening.
                egui::Event::Text(_) => {}
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if caught.is_none() && !is_modifier_key(*key) => {
                    let plain = !modifiers.ctrl && !modifiers.alt && !modifiers.shift
                        && !modifiers.command;
                    if *key == egui::Key::Escape && plain {
                        caught = Some(None);
                    } else {
                        let mut parts = Vec::new();
                        if modifiers.ctrl || modifiers.command {
                            parts.push("Ctrl");
                        }
                        if modifiers.alt {
                            parts.push("Alt");
                        }
                        if modifiers.shift {
                            parts.push("Shift");
                        }
                        parts.push(key.name());
                        caught = Some(Some(normalize_shortcut(&parts.join("+"))));
                    }
                }
                _ => kept.push(event),
            }
        }
        input.events = kept;
    });
    caught
}

fn shortcut_to_egui(accelerator: &str) -> Option<(egui::Modifiers, egui::Key)> {
    let normalized = normalize_shortcut(accelerator);
    if normalized.is_empty() {
        return None;
    }
    let parts: Vec<&str> = normalized.split('+').collect();
    let key = egui::Key::from_name(parts.last()?)?;
    let mut modifiers = egui::Modifiers::NONE;
    for part in &parts[..parts.len().saturating_sub(1)] {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" => modifiers.ctrl = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            _ => {}
        }
    }
    Some((modifiers, key))
}

fn shortcut_pressed(ctx: &egui::Context, accelerator: &str) -> bool {
    let Some((modifiers, key)) = shortcut_to_egui(accelerator) else {
        return false;
    };
    ctx.input(|input| {
        input.modifiers.ctrl == modifiers.ctrl
            && input.modifiers.alt == modifiers.alt
            && input.modifiers.shift == modifiers.shift
            && input.key_pressed(key)
    })
}

#[cfg(test)]
mod tests;
