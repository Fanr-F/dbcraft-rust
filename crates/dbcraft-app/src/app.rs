use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dbcraft_core::{
    DbError, DbValue, MssqlConfig, MssqlSession, MysqlConfig, MysqlSession, ParamStatement,
    Session, SqliteSession,
};
use dbcraft_export::{InsertDialect, to_csv, to_insert_sql_dialect, to_json, to_xlsx};
use dbcraft_sql::{Dialect, check_statement, split_statements, statement_at};
use dbcraft_storage::{
    AppSettings, ConnectionKind, ConnectionProfile, ConnectionStore, CustomSnippet, DraftStore,
    HistoryStore, QueryDraft, ThemeMode,
};
use eframe::egui;
use egui_pop_core::icon::Icon;
use egui_pop_core::theme::Tokens;
use egui_pop_editors::buffer::Pos;
use egui_pop_editors::highlight::Kind;
use egui_pop_editors::history::EditKind;
use egui_pop_editors::selection::Selection;
use egui_pop_editors::tokens::EditorTokens;
use egui_pop_editors::{CodeEditor, EditorState};

use crate::db_export::ExportMode;
use crate::fonts;
use crate::metadata::{
    ColumnMeta, Metadata, RoutineKind, RoutineMeta, TableMeta, mssql_create_table_ddl,
    quote_identifier,
};
use crate::paths;
use crate::plan_view::{PlanSnapshot, PlanView};
use crate::query::{QueryEvent, QueryJob};
use crate::result_grid::{ResultGrid, SortSpec};
use crate::sql_assist::SqlAssist;
use crate::update;

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct DbCraftApp {
    ctx: egui::Context,
    data_dir: PathBuf,
    settings: AppSettings,
    history: HistoryStore,
    connections: ConnectionStore,
    server_configs: HashMap<u64, ServerConfig>,
    metadata: HashMap<u64, Metadata>,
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
    show_settings: bool,
    show_history: bool,
    confirm_clear_history: bool,
    show_object_search: bool,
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
    object_search_include_system: bool,
    object_search_limit: usize,
    search_definitions: bool,
    definition_search_job: Option<DefinitionSearchJob>,
    definition_search_due: Option<(String, Instant)>,
    definition_matches: Vec<ObjectMatch>,
    connection_search: String,
    ddl_view: Option<DdlView>,
    history_search: String,
    pending_run: Option<PendingRun>,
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
    agent_window: Option<AgentWindowState>,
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
    routine_dialog: Option<RoutineDraft>,
    rename_routine_dialog: Option<RenameRoutineDraft>,
    pending_routine_drop: Option<(u64, RoutineRef)>,
    pending_trigger_drop: Option<PendingTriggerDrop>,
    trigger_dialog: Option<TriggerDraft>,
    tab_rename_dialog: Option<TabRenameDraft>,
    table_comment_dialog: Option<TableCommentDraft>,
    rename_dialog: Option<RenameDraft>,
    group_dialog: Option<GroupDraft>,
    server_dialog: Option<ServerDraft>,
    export_job: Option<ExportJob>,
    export_dialog: Option<ExportDraft>,
    cell_viewer: Option<CellViewer>,
    show_plan: bool,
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

struct QueryTab {
    id: u64,
    title: String,
    file_path: Option<PathBuf>,
    connection_id: u64,
    connection_name: String,
    kind: ConnectionKind,
    dialect: Dialect,
    session: Arc<dyn Session>,
    editor: EditorState,
    job: Option<QueryJob>,
    results: Vec<ResultGrid>,
    selected_result: usize,
    summary: String,
    error: Option<String>,
    current_sql: String,
    statement_total: usize,
    last_run_ms: f64,
    table: Option<TableData>,
    plans: Vec<PlanView>,
    plan_labels: Vec<String>,
    plan_selected: usize,
    plan_error: Option<String>,
    plan_actual: bool,
    /// Snapshots of the last successful plan per statement index, for
    /// comparison.
    previous_plans: Vec<Option<PlanSnapshot>>,
    /// True while a manual `BEGIN TRANSACTION` is open on this MSSQL tab.
    in_transaction: bool,
    /// Remaining `{{cursor}}` stops from the last expanded snippet, as
    /// absolute character offsets.
    snippet_jumps: Vec<usize>,
    snippet_text_len: usize,
}

struct PendingRun {
    tab_id: u64,
    sql: String,
    warnings: Vec<String>,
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
}

struct AgentWindowState {
    connection_id: u64,
    jobs: Vec<AgentJob>,
    selected: Option<usize>,
    history_for: Option<String>,
    history: Vec<String>,
    message: Option<String>,
    error: Option<String>,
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

struct RoutineDraft {
    connection_id: u64,
    database: Option<String>,
    schema: Option<String>,
    kind: RoutineKind,
    name: String,
    params: String,
    returns: String,
    body: String,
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

enum TreeAction {
    OpenFile,
    OpenServer(ConnectionKind),
    NewTab(u64),
    Refresh(u64),
    Remove(u64),
    ToggleProduction(u64),
    QueryTable(u64, TableRef),
    TableData(u64, TableRef),
    ShowDdl(u64, TableRef),
    ExportDatabase(u64, Option<String>),
    ExportMysqlUsers(u64),
    CreateTable(u64),
    CreateIndex(u64, TableRef),
    EditIndex(u64, TableRef, crate::metadata::IndexMeta),
    DropIndex(u64, TableRef, String),
    AddColumn(u64, TableRef),
    DropColumn(u64, TableRef),
    RenameColumn(u64, TableRef),
    ModifyColumn(u64, TableRef),
    EditColumn(u64, TableRef, ColumnMeta),
    AddForeignKey(u64, TableRef),
    EditForeignKey(u64, TableRef, crate::metadata::ForeignKeyMeta),
    DropForeignKey(u64, TableRef, String),
    AddCheck(u64, TableRef),
    DropCheck(u64, TableRef, String),
    CreateView(u64, Option<String>),
    EditView(u64, TableRef),
    CreateRoutine(u64, Option<String>, Option<String>, RoutineKind),
    CallRoutine(u64, RoutineRef),
    RenameRoutine(u64, RoutineRef),
    DropRoutine(u64, RoutineRef),
    MoveToGroup(u64, Option<String>),
    ShowTrigger(u64, TableRef, String),
    DropTrigger(u64, TableRef, String),
    CreateTrigger(u64, TableRef),
    ShowRoutine(u64, RoutineRef),
    ShowAgent(u64),
    RenameTable(u64, TableRef),
    RebuildTable(u64, TableRef),
    TruncateTable(u64, TableRef),
    EditTableComment(u64, TableRef),
    Rename(u64),
    Group(u64),
    EditServer(u64),
    Duplicate(u64),
    TestConnection(u64),
    ExportConnections,
    DropObject(u64, TableRef, bool),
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

struct RenameDraft {
    connection_id: u64,
    name: String,
}

struct GroupDraft {
    connection_id: u64,
    group: String,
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
    selection: crate::db_export::ExportSelection,
    filterable: bool,
}

struct ExportJob {
    receiver: std::sync::mpsc::Receiver<Result<(), String>>,
    reporter: std::sync::Arc<crate::db_export::ExportReporter>,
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
    host: String,
    port: String,
    instance: String,
    user: String,
    password: String,
    database: String,
    tls: bool,
    save_password: bool,
    error: Option<String>,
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

#[derive(Clone, Copy)]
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

struct ExportRequest {
    kind: ExportKind,
    connection_kind: ConnectionKind,
    columns: Vec<String>,
    rows: Vec<Vec<DbValue>>,
    default_name: String,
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
        let data_dir = paths::data_dir();
        let _ = std::fs::create_dir_all(&data_dir);

        let mut settings = AppSettings::load_or_default(paths::settings_path(&data_dir));
        if std::env::var_os("DBCRAFT_SHOW_SYSTEM").is_some() {
            settings.show_system_objects = true;
        }
        let history = HistoryStore::load_or_default(paths::history_path(&data_dir));
        let connections = ConnectionStore::load_or_default(paths::connections_path(&data_dir));

        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            data_dir,
            settings,
            history,
            connections,
            server_configs: HashMap::new(),
            metadata: HashMap::new(),
            tabs: Vec::new(),
            active_tab: None,
            next_tab_id: 0,
            draft_signature: Vec::new(),
            draft_dirty_since: None,
            sidebar_width_dirty: false,
            sidebar_epoch: 0,
            show_settings: std::env::var_os("DBCRAFT_SHOW_SETTINGS").is_some(),
            show_history: std::env::var_os("DBCRAFT_SHOW_HISTORY").is_some(),
            confirm_clear_history: false,
            show_object_search: std::env::var_os("DBCRAFT_SHOW_SEARCH").is_some(),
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
            object_search_include_system: false,
            object_search_limit: 200,
            search_definitions: true,
            definition_search_job: None,
            definition_search_due: None,
            definition_matches: Vec::new(),
            connection_search: String::new(),
            ddl_view: None,
            history_search: String::new(),
            pending_run: None,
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
            agent_window: None,
            rename_table_dialog: None,
            rebuild_table_dialog: None,
            pending_rebuild: None,
            foreign_key_dialog: None,
            pending_foreign_key_drop: None,
            check_dialog: None,
            pending_check_drop: None,
            view_dialog: None,
            view_edit_dialog: None,
            routine_dialog: None,
            rename_routine_dialog: None,
            pending_routine_drop: None,
            pending_trigger_drop: None,
            trigger_dialog: None,
            tab_rename_dialog: None,
            table_comment_dialog: None,
            rename_dialog: None,
            group_dialog: None,
            server_dialog: None,
            export_job: None,
            export_dialog: None,
            cell_viewer: None,
            show_plan: false,
            dark: true,
            status: "就绪".into(),
            frame_count: 0,
            screenshot_path: std::env::var_os("DBCRAFT_SCREENSHOT").map(PathBuf::from),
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
                app.open_drop_column_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_RENAME_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_rename_column_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_REBUILD") {
                let table = app.table_ref(first, &table);
                app.open_rebuild_table_dialog(first, table);
            }
            if let Ok(table) = std::env::var("DBCRAFT_SHOW_MODIFY_COLUMN") {
                let table = app.table_ref(first, &table);
                app.open_modify_column_dialog(first, table);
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
        fonts::apply_theme(&self.ctx, preference);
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
            let Ok(password) = crate::secrets::unprotect(token) else {
                continue;
            };
            let Some(config) = server_config_from_profile(&profile, password) else {
                continue;
            };
            self.server_configs.insert(profile.id, config);
        }
    }

    fn open_sqlite_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("SQLite 数据库", &["db", "sqlite", "sqlite3"])
            .set_title("打开 SQLite 数据库")
            .pick_file()
        {
            self.open_sqlite_path(path);
        }
    }

    fn open_mysql_dialog(&mut self) {
        self.open_server_dialog(ConnectionKind::Mysql);
    }

    fn open_mssql_dialog(&mut self) {
        self.open_server_dialog(ConnectionKind::Mssql);
    }

    fn open_server_dialog(&mut self, kind: ConnectionKind) {
        let (name, host, port, user, password, database, instance) = match kind {
            ConnectionKind::Mysql => (
                "MySQL",
                std::env::var("DBCRAFT_MYSQL_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
                std::env::var("DBCRAFT_MYSQL_PORT").unwrap_or_else(|_| "3306".into()),
                std::env::var("DBCRAFT_MYSQL_USER").unwrap_or_else(|_| "root".into()),
                std::env::var("DBCRAFT_MYSQL_PASSWORD").unwrap_or_default(),
                std::env::var("DBCRAFT_MYSQL_DATABASE").unwrap_or_default(),
                String::new(),
            ),
            ConnectionKind::Mssql => (
                "MSSQL",
                std::env::var("DBCRAFT_MSSQL_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
                std::env::var("DBCRAFT_MSSQL_PORT").unwrap_or_else(|_| "1433".into()),
                std::env::var("DBCRAFT_MSSQL_USER").unwrap_or_else(|_| "sa".into()),
                std::env::var("DBCRAFT_MSSQL_PASSWORD").unwrap_or_default(),
                std::env::var("DBCRAFT_MSSQL_DATABASE").unwrap_or_else(|_| "master".into()),
                std::env::var("DBCRAFT_MSSQL_INSTANCE").unwrap_or_default(),
            ),
            ConnectionKind::Sqlite => return,
        };
        let tls = kind == ConnectionKind::Mysql
            && std::env::var("DBCRAFT_MYSQL_TLS")
                .map(|value| matches!(value.as_str(), "1" | "true" | "yes"))
                .unwrap_or(false);
        self.server_dialog = Some(ServerDraft {
            connection_id: None,
            kind,
            name: name.into(),
            group: String::new(),
            host,
            port,
            instance,
            user,
            password,
            database,
            tls,
            save_password: true,
            error: None,
        });
    }

    fn open_server_for_profile(&mut self, id: u64) {
        let Some(profile) = self.connections.get(id) else {
            return;
        };
        if matches!(profile.kind, ConnectionKind::Sqlite) {
            return;
        }
        let default_port = match profile.kind {
            ConnectionKind::Mysql => 3306,
            _ => 1433,
        };
        let (host, port) = split_server_target(&profile.target, default_port);
        let default_user = match profile.kind {
            ConnectionKind::Mysql => "root",
            _ => "sa",
        };
        let password = self
            .server_configs
            .get(&id)
            .map(|config| match config {
                ServerConfig::Mysql(config) => config.password.clone(),
                ServerConfig::Mssql(config) => config.password.clone(),
            })
            .or_else(|| {
                profile
                    .encrypted_password
                    .as_deref()
                    .and_then(|token| crate::secrets::unprotect(token).ok())
            })
            .unwrap_or_default();
        self.server_dialog = Some(ServerDraft {
            connection_id: Some(id),
            kind: profile.kind,
            name: profile.name.clone(),
            group: profile.group.clone().unwrap_or_default(),
            host,
            port,
            instance: profile.instance.clone().unwrap_or_default(),
            user: profile.user.clone().unwrap_or_else(|| default_user.into()),
            password,
            database: profile.database.clone().unwrap_or_default(),
            tls: profile.tls,
            save_password: profile.encrypted_password.is_some(),
            error: None,
        });
    }

    fn connect_server_draft(&mut self, mut draft: ServerDraft) {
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
                    }
                    id
                };
                let encrypted_password = if draft.save_password {
                    crate::secrets::protect(&draft.password).ok()
                } else {
                    None
                };
                if let Some(profile) = self.connections.get_mut(id) {
                    profile.encrypted_password = encrypted_password;
                }
                self.server_configs.insert(id, config);
                self.metadata.remove(&id);
                self.save_connections();
                self.server_dialog = None;
                self.status = format!("已连接 {display_name}");
                self.create_tab(id);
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

    fn open_sqlite_path(&mut self, path: PathBuf) {
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        let target = path.to_string_lossy().to_string();

        if let Some(profile) = self
            .connections
            .list()
            .iter()
            .find(|profile| profile.target.eq_ignore_ascii_case(&target))
        {
            let id = profile.id;
            self.create_tab(id);
            return;
        }

        let name = unique_connection_name(
            self.connections.list(),
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("SQLite"),
        );
        let id = self.connections.add(name, ConnectionKind::Sqlite, &target);
        self.metadata.insert(id, Metadata::load(&target));
        self.save_connections();
        self.create_tab(id);
        self.status = format!("已打开 {target}");
    }

    fn create_tab(&mut self, connection_id: u64) -> Option<usize> {
        let profile = self.connections.get(connection_id)?.clone();
        let session: Arc<dyn Session> = match profile.kind {
            ConnectionKind::Sqlite => match SqliteSession::open(&profile.target) {
                Ok(session) => Arc::new(session),
                Err(error) => {
                    self.status = format!("无法打开 {}：{error}", profile.target);
                    return None;
                }
            },
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return None;
                };
                match MysqlSession::connect(config) {
                    Ok(session) => Arc::new(session),
                    Err(error) => {
                        self.status = format!("无法连接 {}：{error}", profile.name);
                        return None;
                    }
                }
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) =
                    self.server_configs.get(&connection_id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return None;
                };
                match MssqlSession::connect(config) {
                    Ok(session) => Arc::new(session),
                    Err(error) => {
                        self.status = format!("无法连接 {}：{error}", profile.name);
                        return None;
                    }
                }
            }
        };

        if matches!(profile.kind, ConnectionKind::Mysql | ConnectionKind::Mssql)
            && !self.metadata.contains_key(&connection_id)
        {
            let metadata = match profile.kind {
                ConnectionKind::Mysql => {
                    Metadata::load_mysql(session.as_ref(), self.settings.show_system_objects)
                }
                ConnectionKind::Mssql => {
                    Metadata::load_mssql(session.as_ref(), self.settings.show_system_objects)
                }
                ConnectionKind::Sqlite => Metadata::default(),
            };
            self.metadata.insert(connection_id, metadata);
        }

        self.connections.mark_used(connection_id, now_millis());
        self.save_connections();

        let usage = completion_usage(&self.history);
        let mut catalog = self
            .metadata
            .get(&connection_id)
            .map(Metadata::catalog)
            .unwrap_or_default();
        catalog.snippets = self
            .settings
            .custom_snippets
            .iter()
            .map(|snippet| dbcraft_sql::SnippetInfo {
                name: snippet.name.clone(),
                body: snippet.body.clone(),
            })
            .collect();
        let default_table = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.tables.first())
            .map(|table| TableRef {
                database: table.database.clone(),
                schema: table.schema.clone(),
                name: table.name.clone(),
            });
        let sql = std::env::var("DBCRAFT_SQL").unwrap_or_else(|_| match default_table {
            Some(table) => format!(
                "-- {} · Ctrl+Space 补全，F5 执行\n{}",
                profile.name,
                select_preview_sql(profile.kind, &table)
            ),
            None => format!("-- {} · 还没有表\nSELECT 1;\n", profile.name),
        });

        self.next_tab_id += 1;
        let id = self.next_tab_id;
        let editor = EditorState::new(format!("query-{id}"), &sql)
            .language("sql")
            .assist(Box::new(SqlAssist::new_with_usage(
                catalog,
                usage,
                self.settings.pinned_completions.clone(),
            )));

        let dialect = match profile.kind {
            ConnectionKind::Sqlite => Dialect::Sqlite,
            ConnectionKind::Mysql => Dialect::MySql,
            ConnectionKind::Mssql => Dialect::MsSql,
        };
        self.tabs.push(QueryTab {
            id,
            title: format!("查询 {id}"),
            file_path: None,
            connection_id,
            connection_name: profile.name,
            kind: profile.kind,
            dialect,
            session,
            editor,
            job: None,
            results: Vec::new(),
            selected_result: 0,
            summary: "尚未执行".into(),
            error: None,
            current_sql: String::new(),
            statement_total: 0,
            last_run_ms: 0.0,
            table: None,
            plans: Vec::new(),
            plan_labels: Vec::new(),
            plan_selected: 0,
            plan_error: None,
            plan_actual: false,
            previous_plans: Vec::new(),
            in_transaction: false,
            snippet_jumps: Vec::new(),
            snippet_text_len: 0,
        });
        self.active_tab = Some(self.tabs.len() - 1);
        Some(self.tabs.len() - 1)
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
                editing: std::env::var_os("DBCRAFT_AUTO_EDIT").is_some(),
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
        let session = self.tabs[index].session.clone();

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
        let (id_type, name_type) = match profile.kind {
            ConnectionKind::Sqlite => ("INTEGER", "TEXT"),
            ConnectionKind::Mysql => ("BIGINT", "VARCHAR(255)"),
            ConnectionKind::Mssql => ("INT", "NVARCHAR(255)"),
        };
        let database = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.current_database.clone());
        let schema = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| metadata.current_schema.clone());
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
        index: crate::metadata::IndexMeta,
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

    fn open_drop_column_dialog(&mut self, connection_id: u64, table: TableRef) {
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
        self.drop_column_dialog = Some(DropColumnDraft {
            connection_id,
            table,
            columns,
            column: None,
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

    fn open_rename_column_dialog(&mut self, connection_id: u64, table: TableRef) {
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
        self.rename_column_dialog = Some(RenameColumnDraft {
            connection_id,
            table,
            columns,
            column: None,
            new_name: String::new(),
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

    fn open_modify_column_dialog(&mut self, connection_id: u64, table: TableRef) {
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
        self.modify_column_dialog = Some(ModifyColumnDraft {
            connection_id,
            table,
            columns,
            column: None,
            data_type: String::new(),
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

        egui::Window::new(format!("列属性 · {}", draft.column.name))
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
                        "SQLite 不支持直接修改列属性，请使用表右键「重建表…」编辑列定义。",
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
        foreign_key: crate::metadata::ForeignKeyMeta,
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
        let session = self.tabs[index].session.clone();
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
        let session = self.tabs[index].session.clone();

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

    fn remove_connection(&mut self, id: u64) {
        if self.connections.remove(id).is_none() {
            return;
        }
        self.metadata.remove(&id);
        self.server_configs.remove(&id);
        self.save_connections();

        let mut index = self.tabs.len();
        while index > 0 {
            index -= 1;
            if self.tabs[index].connection_id == id {
                self.close_tab(index);
            }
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
    }

    fn toggle_production(&mut self, id: u64) {
        if let Some(profile) = self.connections.get_mut(id) {
            profile.production = !profile.production;
            let production = profile.production;
            self.save_connections();
            self.status = if production {
                "已标记为生产连接"
            } else {
                "已取消生产标记"
            }
            .into();
        }
    }

    fn rename_connection(&mut self, id: u64) {
        let Some(profile) = self.connections.get(id) else {
            return;
        };
        self.rename_dialog = Some(RenameDraft {
            connection_id: id,
            name: profile.name.clone(),
        });
    }

    fn group_connection(&mut self, id: u64) {
        let Some(profile) = self.connections.get(id) else {
            return;
        };
        self.group_dialog = Some(GroupDraft {
            connection_id: id,
            group: profile.group.clone().unwrap_or_default(),
        });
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

    fn apply_group(&mut self, draft: GroupDraft) {
        let group = {
            let value = draft.group.trim();
            if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            }
        };
        if let Some(profile) = self.connections.get_mut(draft.connection_id) {
            profile.group = group.clone();
        }
        self.save_connections();
        self.status = match group {
            Some(name) => format!("已移动到分组 {name}"),
            None => "已移出分组".into(),
        };
        self.group_dialog = None;
    }

    fn apply_rename(&mut self, draft: RenameDraft) {
        let name = draft.name.trim();
        if name.is_empty() {
            self.rename_dialog = Some(draft);
            return;
        }
        if let Some(profile) = self.connections.get_mut(draft.connection_id) {
            profile.name = name.to_string();
        }
        for tab in &mut self.tabs {
            if tab.connection_id == draft.connection_id {
                tab.connection_name = name.to_string();
            }
        }
        self.save_connections();
        self.status = format!("已重命名为 {name}");
        self.rename_dialog = None;
    }

    fn duplicate_connection(&mut self, id: u64) {
        let Some(profile) = self.connections.get(id).cloned() else {
            return;
        };
        let name =
            unique_connection_name(self.connections.list(), &format!("{} 副本", profile.name));
        let new_id = self
            .connections
            .add(name.clone(), profile.kind, profile.target.clone());
        if let Some(copy) = self.connections.get_mut(new_id) {
            copy.production = profile.production;
            copy.instance = profile.instance.clone();
            copy.encrypted_password = profile.encrypted_password.clone();
            copy.user = profile.user.clone();
            copy.database = profile.database.clone();
            copy.tls = profile.tls;
            copy.group = profile.group.clone();
        }
        if let Some(config) = self.server_configs.get(&id).cloned() {
            self.server_configs.insert(new_id, config);
        }
        if matches!(profile.kind, ConnectionKind::Sqlite) {
            self.metadata
                .insert(new_id, Metadata::load(&profile.target));
        }
        self.save_connections();
        self.status = format!("已复制连接为 {name}");
    }

    fn test_connection(&mut self, id: u64) {
        let Some(profile) = self.connections.get(id).cloned() else {
            return;
        };
        let result = match profile.kind {
            ConnectionKind::Sqlite => SqliteSession::open(&profile.target)
                .and_then(|session| session.execute("SELECT 1", 1))
                .map(|_| ()),
            ConnectionKind::Mysql => {
                let Some(ServerConfig::Mysql(config)) = self.server_configs.get(&id).cloned()
                else {
                    self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MysqlSession::connect(config)
                    .and_then(|session| session.execute("SELECT 1", 1))
                    .map(|_| ())
            }
            ConnectionKind::Mssql => {
                let Some(ServerConfig::Mssql(config)) = self.server_configs.get(&id).cloned()
                else {
                    self.status = "该 MSSQL 连接缺少密码，请重新编辑连接".into();
                    return;
                };
                MssqlSession::connect(config)
                    .and_then(|session| session.execute("SELECT 1", 1))
                    .map(|_| ())
            }
        };
        match result {
            Ok(()) => self.status = format!("连接正常：{}", profile.name),
            Err(error) => self.status = format!("连接失败：{error}"),
        }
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
        self.start_run(index);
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

    /// Executes the selected text, or the statement that contains the caret.
    fn goto_definition(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let connection_id = tab.connection_id;
        let selection = tab.editor.selection();
        let text = tab.editor.text();
        let Some(word) = crate::sql_assist::word_at(&text, selection.head) else {
            self.status = "光标不在对象名上".into();
            return;
        };

        let target = self
            .metadata
            .get(&connection_id)
            .and_then(|metadata| find_definition(metadata, &word));

        match target {
            Some(DefinitionTarget::Table(table)) => self.show_ddl(connection_id, &table),
            Some(DefinitionTarget::Routine(routine)) => {
                self.show_routine_sql(connection_id, &routine)
            }
            None => self.status = format!("没有找到「{word}」的定义"),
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
            if !selection.is_empty() {
                tab.editor.selected_text()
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
            warnings.extend(
                check_statement(&statement, dialect)
                    .into_iter()
                    .map(|issue| issue.message),
            );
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
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if tab.job.is_some() {
            return;
        }
        let session: Arc<dyn Session> = tab.session.clone();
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
        let mut history_events: Vec<(String, u64, bool)> = Vec::new();
        let mut use_events: Vec<(u64, String)> = Vec::new();
        let mut any_running = false;

        for index in 0..self.tabs.len() {
            let Some(job) = self.tabs[index].job.take() else {
                continue;
            };
            let mut keep = true;
            let connection_id = self.tabs[index].connection_id;
            let tab_kind = self.tabs[index].kind;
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
                            result,
                        } => {
                            if use_candidate
                                .as_ref()
                                .is_some_and(|(index, _)| *index == statement)
                            {
                                applied_use = use_candidate.take().map(|(_, database)| database);
                            }
                            let duration = result.elapsed.as_millis() as u64;
                            let mut grid = ResultGrid::default();
                            if let Some(table) = &tab.table
                                && supports_inline_edit(table.kind)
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
                                if let Some(rowid) = &table.rowid {
                                    grid.hide_column(rowid);
                                }
                                grid.set_server_sort(&table.sort);
                            }
                            tab.results.push(grid);
                            tab.selected_result = tab.results.len() - 1;
                            tab.summary = format!(
                                "第 {}/{} 条完成",
                                statement + 1,
                                tab.statement_total.max(1)
                            );
                            history_events.push((tab.current_sql.clone(), duration, true));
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
                            history_events.push((tab.current_sql.clone(), 0, false));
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
                                    use_events.push((connection_id, database));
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

        if !history_events.is_empty() {
            for (sql, duration_ms, success) in history_events {
                if sql.trim().is_empty() {
                    continue;
                }
                self.history.add(sql, duration_ms, success);
            }
            self.history.trim_to(self.settings.history_limit);
            self.save_history();
        }

        for (connection_id, database) in use_events {
            self.apply_current_database(connection_id, database);
        }

        if any_running {
            ctx.request_repaint_after(Duration::from_millis(50));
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
        self.status = format!("{name} 当前库已切换为 {database}");
    }

    fn export(&mut self, request: ExportRequest) {
        let (extension, label) = match request.kind {
            ExportKind::Csv => ("csv", "CSV"),
            ExportKind::Json => ("json", "JSON"),
            ExportKind::Sql => ("sql", "SQL"),
            ExportKind::Xlsx => ("xlsx", "Excel"),
        };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&request.default_name)
            .add_filter(label, &[extension])
            .save_file()
        else {
            return;
        };

        let content: Vec<u8> = match request.kind {
            ExportKind::Csv => {
                let mut csv = to_csv(&request.columns, &request.rows);
                csv.insert(0, '\u{feff}');
                csv.into_bytes()
            }
            ExportKind::Json => to_json(&request.columns, &request.rows).into_bytes(),
            ExportKind::Sql => {
                let table = request.default_name.split('.').next().unwrap_or("result");
                let dialect = match request.connection_kind {
                    ConnectionKind::Sqlite => InsertDialect::Sqlite,
                    ConnectionKind::Mysql => InsertDialect::Mysql,
                    ConnectionKind::Mssql => InsertDialect::Mssql,
                };
                to_insert_sql_dialect(table, &request.columns, &request.rows, dialect).into_bytes()
            }
            ExportKind::Xlsx => match to_xlsx(&request.columns, &request.rows) {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.status = format!("导出失败：{error}");
                    return;
                }
            },
        };

        match std::fs::write(&path, content) {
            Ok(()) => self.status = format!("已导出 {}", path.display()),
            Err(error) => self.status = format!("导出失败：{error}"),
        }
    }

    fn export_mysql_users(&mut self, connection_id: u64) {
        let Some(profile) = self.connections.get(connection_id).cloned() else {
            return;
        };
        if profile.kind != ConnectionKind::Mysql {
            self.status = "用户与权限导出仅支持 MySQL".into();
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_file_name("mysql_users.sql")
            .add_filter("SQL", &["sql"])
            .set_title("导出 MySQL 用户与权限")
            .save_file()
        else {
            return;
        };
        let Some(ServerConfig::Mysql(config)) = self.server_configs.get(&connection_id).cloned()
        else {
            self.status = "该 MySQL 连接缺少密码，请重新编辑连接".into();
            return;
        };
        let outcome: Result<(), String> = (|| {
            let session = MysqlSession::connect(config).map_err(|error| error.to_string())?;
            let mut bytes = Vec::new();
            crate::db_export::write_mysql_users(&session, &mut bytes)?;
            std::fs::write(&path, bytes).map_err(|error| error.to_string())
        })();
        match outcome {
            Ok(()) => self.status = format!("已导出 MySQL 用户与权限到 {}", path.display()),
            Err(error) => self.status = format!("导出用户与权限失败：{error}"),
        }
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
            selection: crate::db_export::ExportSelection::default(),
            filterable,
        });
    }

    fn export_database_sql(
        &mut self,
        connection_id: u64,
        database: Option<String>,
        mode: ExportMode,
        selection: crate::db_export::ExportSelection,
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
        let stem = crate::db_export::safe_file_stem(&stem);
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
    ) -> Vec<crate::db_export::DataExportTable> {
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
                    Some(table) => crate::db_export::DataExportTable {
                        database: table.database.clone(),
                        schema: table.schema.clone(),
                        name: table.name.clone(),
                    },
                    None => crate::db_export::DataExportTable {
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
        format: crate::db_export::DataExportFormat,
        tables: Vec<crate::db_export::DataExportTable>,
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
            let stem = crate::db_export::safe_file_stem(&tables[0].name);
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
        let reporter = std::sync::Arc::new(crate::db_export::ExportReporter::new());
        let thread_reporter = reporter.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                match kind {
                    ConnectionKind::Sqlite => {
                        let session =
                            SqliteSession::open(&target).map_err(|error| error.to_string())?;
                        crate::db_export::write_table_data_files(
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
                        crate::db_export::write_table_data_files(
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
                        crate::db_export::write_table_data_files(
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
        selection: crate::db_export::ExportSelection,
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
        let reporter = std::sync::Arc::new(crate::db_export::ExportReporter::new());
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
                        crate::db_export::write_sqlite_database(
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
                        crate::db_export::write_mysql_database(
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
                        crate::db_export::write_mssql_database(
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

        egui::Window::new("检查更新")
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

    fn show_object_tree(&mut self, ui: &mut egui::Ui) {
        let mut action = None;

        ui.horizontal(|ui| {
            let tokens = egui_pop_core::theme::Tokens::of(ui.ctx());
            ui.label(
                egui::RichText::new("连接")
                    .strong()
                    .size(15.0)
                    .color(tokens.text.strong),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("＋ 打开…", |ui| {
                    if ui.button("SQLite 数据库…").clicked() {
                        action = Some(TreeAction::OpenFile);
                        ui.close();
                    }
                    if ui.button("MySQL 连接…").clicked() {
                        action = Some(TreeAction::OpenServer(ConnectionKind::Mysql));
                        ui.close();
                    }
                    if ui.button("MSSQL 连接…").clicked() {
                        action = Some(TreeAction::OpenServer(ConnectionKind::Mssql));
                        ui.close();
                    }
                })
                .response
                .on_hover_text("新建连接 / 打开数据库");
            });
        });
        ui.horizontal(|ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.connection_search)
                    .hint_text("搜索连接名称、地址或分组")
                    .desired_width(f32::INFINITY),
            );
            if response.has_focus()
                && ui.input(|input| input.key_pressed(egui::Key::Escape))
            {
                self.connection_search.clear();
            }
            if !self.connection_search.is_empty() && ui.small_button("×").clicked() {
                self.connection_search.clear();
            }
        });
        let mut show_system_objects = self.settings.show_system_objects;
        if ui
            .checkbox(&mut show_system_objects, "显示系统对象")
            .on_hover_text("显示 MySQL / MSSQL 的系统数据库与 sys 对象")
            .changed()
        {
            self.settings.show_system_objects = show_system_objects;
            self.save_settings();
            self.refresh_all_metadata();
        }
        ui.separator();

        let needle = self.connection_search.trim().to_lowercase();
        let mut profiles = self
            .connections
            .list()
            .iter()
            .filter(|profile| {
                needle.is_empty()
                    || profile.name.to_lowercase().contains(&needle)
                    || profile.target.to_lowercase().contains(&needle)
                    || profile.kind.label().to_lowercase().contains(&needle)
                    || profile
                        .group
                        .as_deref()
                        .is_some_and(|group| group.to_lowercase().contains(&needle))
            })
            .cloned()
            .collect::<Vec<_>>();
        profiles.sort_by(|left, right| {
            right
                .last_used
                .cmp(&left.last_used)
                .then_with(|| left.id.cmp(&right.id))
        });
        if profiles.is_empty() && !needle.is_empty() {
            ui.weak("没有匹配的连接");
        }
        let groups = group_connections(&profiles);
        let metadata = &self.metadata;
        let collapsed_nodes = &mut self.settings.collapsed_tree_nodes;
        let mut tree_changed = false;
        for (group, members) in groups {
            match group {
                Some(name) => {
                    let group_key = format!("group:{name}");
                    let default_open = true;
                    let open = collapsing_is_open(collapsed_nodes, &group_key, default_open);
                    let group_response =
                        egui::CollapsingHeader::new(format!("{name} ({})", members.len()))
                            .id_salt(("connection-group", &name))
                            .default_open(open)
                            .show(ui, |ui| {
                                for profile in members {
                                    show_connection_entry(
                                        ui,
                                        profile,
                                        metadata.get(&profile.id),
                                        &mut action,
                                        collapsed_nodes,
                                        &mut tree_changed,
                                    );
                                }
                            });
                    if group_response.header_response.clicked() {
                        tree_changed |=
                            record_collapsing_click(collapsed_nodes, &group_key, default_open);
                    }
                    if let Some(id) =
                        group_response.header_response.dnd_release_payload::<u64>()
                    {
                        action = Some(TreeAction::MoveToGroup(*id, Some(name.clone())));
                    }
                }
                None => {
                    for profile in members {
                        show_connection_entry(
                            ui,
                            profile,
                            metadata.get(&profile.id),
                            &mut action,
                            collapsed_nodes,
                            &mut tree_changed,
                        );
                    }
                }
            }
        }
        if tree_changed {
            self.save_settings();
        }

        match action {
            Some(TreeAction::OpenFile) => self.open_sqlite_dialog(),
            Some(TreeAction::OpenServer(kind)) => self.open_server_dialog(kind),
            Some(TreeAction::NewTab(id)) => {
                self.create_tab(id);
            }
            Some(TreeAction::Refresh(id)) => self.refresh_metadata(id),
            Some(TreeAction::Remove(id)) => self.remove_connection(id),
            Some(TreeAction::ToggleProduction(id)) => self.toggle_production(id),
            Some(TreeAction::QueryTable(id, table)) => {
                let kind = self
                    .connections
                    .get(id)
                    .map(|profile| profile.kind)
                    .unwrap_or(ConnectionKind::Sqlite);
                let sql = select_preview_sql(kind, &table);
                self.create_tab_with_sql(id, sql, true);
            }
            Some(TreeAction::TableData(id, table)) => {
                self.open_table(id, table);
            }
            Some(TreeAction::ShowDdl(id, name)) => {
                self.show_ddl(id, &name);
            }
            Some(TreeAction::ExportDatabase(id, database)) => {
                self.open_export_dialog(id, database);
            }
            Some(TreeAction::ExportMysqlUsers(id)) => {
                self.export_mysql_users(id);
            }
            Some(TreeAction::CreateTable(id)) => {
                self.open_create_table_dialog(id);
            }
            Some(TreeAction::CreateIndex(id, table)) => {
                self.open_index_dialog(id, table);
            }
            Some(TreeAction::EditIndex(id, table, index)) => {
                self.open_index_edit_dialog(id, table, index);
            }
            Some(TreeAction::DropIndex(id, table, index)) => {
                self.pending_index_drop = Some(PendingIndexDrop {
                    connection_id: id,
                    table,
                    index,
                });
            }
            Some(TreeAction::AddColumn(id, table)) => {
                self.open_add_column_dialog(id, table);
            }
            Some(TreeAction::DropColumn(id, table)) => {
                self.open_drop_column_dialog(id, table);
            }
            Some(TreeAction::RenameColumn(id, table)) => {
                self.open_rename_column_dialog(id, table);
            }
            Some(TreeAction::ModifyColumn(id, table)) => {
                self.open_modify_column_dialog(id, table);
            }
            Some(TreeAction::EditColumn(id, table, column)) => {
                self.open_column_attr_dialog(id, table, column);
            }
            Some(TreeAction::AddForeignKey(id, table)) => {
                self.open_foreign_key_dialog(id, table);
            }
            Some(TreeAction::EditForeignKey(id, table, foreign_key)) => {
                self.open_foreign_key_edit_dialog(id, table, foreign_key);
            }
            Some(TreeAction::DropForeignKey(id, table, name)) => {
                self.pending_foreign_key_drop = Some(PendingForeignKeyDrop {
                    connection_id: id,
                    table,
                    name,
                });
            }
            Some(TreeAction::AddCheck(id, table)) => {
                self.open_check_dialog(id, table);
            }
            Some(TreeAction::DropCheck(id, table, name)) => {
                self.pending_check_drop = Some(PendingCheckDrop {
                    connection_id: id,
                    table,
                    name,
                });
            }
            Some(TreeAction::CreateView(id, database)) => {
                self.open_view_dialog(id, database);
            }
            Some(TreeAction::EditView(id, table)) => {
                self.open_view_edit_dialog(id, table);
            }
            Some(TreeAction::CreateRoutine(id, database, schema, kind)) => {
                self.open_routine_dialog(id, database, schema, kind);
            }
            Some(TreeAction::CallRoutine(id, routine)) => {
                self.open_routine_call(id, &routine);
            }
            Some(TreeAction::RenameRoutine(id, routine)) => {
                self.open_rename_routine_dialog(id, routine);
            }
            Some(TreeAction::DropRoutine(id, routine)) => {
                self.pending_routine_drop = Some((id, routine));
            }
            Some(TreeAction::MoveToGroup(id, group)) => {
                self.move_to_group(id, group);
            }
            Some(TreeAction::ShowTrigger(id, table, trigger)) => {
                self.show_trigger_sql(id, &table, &trigger);
            }
            Some(TreeAction::ShowRoutine(id, routine)) => {
                self.show_routine_sql(id, &routine);
            }
            Some(TreeAction::ShowAgent(id)) => {
                self.open_agent_window(id);
            }
            Some(TreeAction::RenameTable(id, table)) => {
                self.open_rename_table_dialog(id, table);
            }
            Some(TreeAction::RebuildTable(id, table)) => {
                self.open_rebuild_table_dialog(id, table);
            }
            Some(TreeAction::TruncateTable(id, table)) => {
                self.pending_truncate = Some(PendingTruncate {
                    connection_id: id,
                    table,
                });
            }
            Some(TreeAction::CreateTrigger(id, table)) => {
                self.open_trigger_dialog(id, table);
            }
            Some(TreeAction::DropTrigger(id, table, trigger)) => {
                self.pending_trigger_drop = Some(PendingTriggerDrop {
                    connection_id: id,
                    table,
                    name: trigger,
                });
            }
            Some(TreeAction::EditTableComment(id, table)) => {
                self.open_table_comment_dialog(id, table);
            }
            Some(TreeAction::Rename(id)) => self.rename_connection(id),
            Some(TreeAction::Group(id)) => self.group_connection(id),
            Some(TreeAction::EditServer(id)) => self.open_server_for_profile(id),
            Some(TreeAction::Duplicate(id)) => self.duplicate_connection(id),
            Some(TreeAction::TestConnection(id)) => self.test_connection(id),
            Some(TreeAction::ExportConnections) => self.export_connections_dialog(),
            Some(TreeAction::DropObject(id, table, is_view)) => {
                self.pending_drop = Some(PendingDrop {
                    connection_id: id,
                    table,
                    is_view,
                });
            }
            None => {}
        }
    }

    fn show_tabs(&mut self, ui: &mut egui::Ui) {
        let mut activate = None;
        let mut close = None;
        let mut new_tab = false;
        let mut rename_tab = None;

        ui.horizontal(|ui| {
            egui::ScrollArea::horizontal()
                .id_salt("query-tabs")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let tokens = egui_pop_core::theme::Tokens::of(ui.ctx());
                        for (index, tab) in self.tabs.iter().enumerate() {
                            let selected = self.active_tab == Some(index);
                            let dialect_color = match tab.kind {
                                ConnectionKind::Sqlite => {
                                    if self.dark {
                                        egui::Color32::from_rgb(56, 189, 248)
                                    } else {
                                        egui::Color32::from_rgb(2, 132, 199)
                                    }
                                }
                                ConnectionKind::Mysql => {
                                    if self.dark {
                                        egui::Color32::from_rgb(251, 191, 36)
                                    } else {
                                        egui::Color32::from_rgb(180, 83, 9)
                                    }
                                }
                                ConnectionKind::Mssql => {
                                    if self.dark {
                                        egui::Color32::from_rgb(192, 132, 252)
                                    } else {
                                        egui::Color32::from_rgb(126, 34, 206)
                                    }
                                }
                            };
                            ui.label(
                                egui::RichText::new("●")
                                    .size(9.0)
                                    .color(dialect_color),
                            );
                            let text = egui::RichText::new(tab_title(tab)).color(if selected {
                                tokens.text.strong
                            } else {
                                tokens.text.muted
                            });
                            let response = ui
                                .add(egui::Button::new(text).selected(selected).corner_radius(6));
                            if response.clicked() {
                                activate = Some(index);
                            }
                            if response.double_clicked() {
                                rename_tab = Some(TabRenameDraft {
                                    tab_id: tab.id,
                                    name: tab.title.clone(),
                                });
                            }
                            if ui.small_button("×").clicked() {
                                close = Some(index);
                            }
                            ui.add_space(2.0);
                        }
                        let new_query_button = egui::Button::new(
                            egui::RichText::new("+ 新查询")
                                .strong()
                                .color(egui::Color32::from_rgb(248, 250, 252)),
                        )
                        .fill(egui::Color32::from_rgb(2, 132, 199))
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(6);
                        if ui.add(new_query_button).clicked() {
                            new_tab = true;
                        }
                    });
                });
        });
        ui.separator();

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
        egui::Window::new("重命名标签")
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
        let mut open_history = false;
        let mut reload_table = false;
        let mut save_edits = false;
        let mut format = false;
        let mut build_plan = false;
        let mut actual_plan = false;
        let mut open_insert = false;
        let mut open_filter = false;
        let mut delete_rows = false;
        let mut run_current = false;
        let mut goto_definition = false;
        let mut tx_action: Option<MssqlTxAction> = None;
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
                        if ui.button("新增行").clicked() {
                            open_insert = true;
                        }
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

            ui.horizontal(|ui| {
                let run_label = if running { "取消 (F5)" } else { "执行 (F5)" };
                let (run_fill, run_stroke) = if running {
                    (
                        egui::Color32::from_rgb(185, 28, 28),
                        egui::Color32::from_rgb(248, 113, 113),
                    )
                } else {
                    (
                        egui::Color32::from_rgb(13, 148, 136),
                        egui::Color32::from_rgb(45, 212, 191),
                    )
                };
                let run_button = egui::Button::new(
                    egui::RichText::new(run_label)
                        .strong()
                        .color(egui::Color32::from_rgb(240, 253, 250)),
                )
                .fill(run_fill)
                .stroke(egui::Stroke::new(1.0, run_stroke))
                .corner_radius(6);
                if ui.add(run_button).clicked() {
                    toggle_run = true;
                }
                if ui
                    .add_enabled(!running, egui::Button::new("格式化"))
                    .clicked()
                {
                    format = true;
                }
                let can_plan = matches!(
                    tab.dialect,
                    Dialect::Sqlite | Dialect::MySql | Dialect::MsSql
                );
                if ui
                    .add_enabled(!running && can_plan, egui::Button::new("执行计划"))
                    .on_disabled_hover_text("执行计划目前支持 SQLite / MySQL / MSSQL")
                    .clicked()
                {
                    build_plan = true;
                }
                let can_actual_plan = matches!(
                    tab.kind,
                    ConnectionKind::Mysql | ConnectionKind::Mssql
                );
                if ui
                    .add_enabled(!running && can_actual_plan, egui::Button::new("实际计划"))
                    .on_hover_text("真正执行当前语句后生成计划")
                    .on_disabled_hover_text("SQLite 没有实际执行计划；MySQL / MSSQL 可用")
                    .clicked()
                {
                    actual_plan = true;
                }
                if ui.button("历史").clicked() {
                    open_history = true;
                }
                if tab.kind == ConnectionKind::Mssql {
                    ui.separator();
                    if tab.in_transaction {
                        ui.colored_label(egui::Color32::from_rgb(230, 170, 70), "事务中");
                        if ui
                            .add_enabled(!running, egui::Button::new("提交"))
                            .on_hover_text("COMMIT TRANSACTION")
                            .clicked()
                        {
                            tx_action = Some(MssqlTxAction::Commit);
                        }
                        if ui
                            .add_enabled(!running, egui::Button::new("回滚"))
                            .on_hover_text("ROLLBACK TRANSACTION")
                            .clicked()
                        {
                            tx_action = Some(MssqlTxAction::Rollback);
                        }
                    } else if ui
                        .add_enabled(!running, egui::Button::new("开始事务"))
                        .on_hover_text("在当前标签的 MSSQL 连接上执行 BEGIN TRANSACTION")
                        .clicked()
                    {
                        tx_action = Some(MssqlTxAction::Begin);
                    }
                }
                ui.separator();
                ui.weak(&tab.connection_name);
                ui.separator();
                if let Some(error) = &tab.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                } else {
                    ui.label(&tab.summary);
                }
                if tab.last_run_ms > 0.0 {
                    ui.weak(format!("{:.1} ms", tab.last_run_ms));
                }
            });
            ui.separator();

            let (f5, format_key, plan_key, ctrl_enter, f12) = ui.ctx().input(|input| {
                (
                    input.key_pressed(egui::Key::F5),
                    input.modifiers.shift && input.modifiers.alt && input.key_pressed(egui::Key::F),
                    input.modifiers.ctrl
                        && input.modifiers.shift
                        && input.key_pressed(egui::Key::E),
                    input.modifiers.ctrl && input.key_pressed(egui::Key::Enter),
                    input.key_pressed(egui::Key::F12),
                )
            });
            if f5 {
                toggle_run = true;
            }
            if ctrl_enter {
                run_current = true;
            }
            if format_key {
                format = true;
            }
            if plan_key {
                build_plan = true;
            }
            if f12 {
                goto_definition = true;
            }

            let editor_id = egui::Id::unique(("egui_pop_editors", tab.editor.id()));
            let editor_focused = ui.memory(|memory| memory.has_focus(editor_id));
            let tab_pressed = editor_focused
                && ui.input(|input| {
                    input.key_pressed(egui::Key::Tab) && !input.modifiers.any()
                });
            if tab_pressed {
                let expansion = snippet_word(&tab.editor).and_then(|(replace, selected, word)| {
                    find_snippet(&self.settings.custom_snippets, tab.dialect, &word)
                        .map(|body| (replace, selected, body))
                });
                if let Some((replace, selected, body)) = expansion {
                    ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
                    });
                    let (insert, cursors) = expand_snippet(body, &selected);
                    let start = pos_to_char_index(&tab.editor.text(), replace.span().start);
                    tab.editor.set_selection(replace);
                    let _ = tab.editor.insert(None, &insert, EditKind::Completion, "snippet");
                    let text = tab.editor.text();
                    let stops: Vec<usize> = cursors.iter().map(|cursor| start + cursor).collect();
                    tab.snippet_text_len = text.chars().count();
                    if let Some(first) = stops.first() {
                        tab.editor.set_selection(Selection::caret(char_index_to_pos(
                            &text,
                            (*first).min(tab.snippet_text_len),
                        )));
                    }
                    tab.snippet_jumps = stops.into_iter().skip(1).collect();
                } else if !tab.snippet_jumps.is_empty() {
                    ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
                    });
                    let text = tab.editor.text();
                    let length = text.chars().count();
                    let delta = length as isize - tab.snippet_text_len as isize;
                    for stop in &mut tab.snippet_jumps {
                        *stop = (*stop as isize + delta).max(0) as usize;
                    }
                    let next = tab.snippet_jumps.remove(0);
                    tab.editor
                        .set_selection(Selection::caret(char_index_to_pos(&text, next.min(length))));
                    tab.snippet_text_len = length;
                }
            }

            let height = ui.available_height().max(220.0);
            let _ = CodeEditor::new()
                .label(&tab.title)
                .height(height)
                .show(ui, &tab.editor);
        }

        if run_current && self.tabs[index].job.is_none() {
            self.start_run_at_cursor(index);
        } else if format && self.tabs[index].job.is_none() {
            self.format_tab(index);
        }
        if build_plan && self.tabs[index].job.is_none() {
            self.build_plan(index);
            self.show_plan = true;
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
        if open_insert {
            self.open_insert_dialog(index);
        }
        if open_filter {
            self.open_filter_dialog(index);
        }
        if delete_rows {
            self.request_delete(index);
        }
        if save_edits {
            self.save_table_edits(index);
        } else if reload_table {
            self.run_table_query(index);
        } else if toggle_run {
            self.start_or_cancel(index);
        }
        if open_history {
            self.show_history = true;
        }
    }

    fn run_mssql_tx_action(&mut self, index: usize, action: MssqlTxAction) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if tab.kind != ConnectionKind::Mssql || tab.job.is_some() {
            return;
        }
        let session = tab.session.clone();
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
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if !matches!(
            tab.kind,
            ConnectionKind::Sqlite | ConnectionKind::Mysql | ConnectionKind::Mssql
        ) {
            tab.plans.clear();
            tab.plan_labels.clear();
            tab.plan_selected = 0;
            tab.plan_error = Some("执行计划目前支持 SQLite / MySQL / MSSQL".into());
            return;
        }
        let sql = tab.editor.text();
        let statements = split_statements(&sql, tab.dialect);
        if statements.is_empty() {
            tab.plans.clear();
            tab.plan_labels.clear();
            tab.plan_selected = 0;
            tab.plan_error = Some("没有可分析的语句".into());
            tab.plan_actual = false;
            return;
        }
        let multiple = statements.len() > 1;
        let mut plans = Vec::new();
        let mut labels = Vec::new();
        let mut errors = Vec::new();
        for (statement_index, statement) in statements.iter().enumerate() {
            let label = if multiple {
                format!(
                    "{}. {}",
                    statement_index + 1,
                    sql_preview(statement, 60)
                )
            } else {
                "1".to_string()
            };
            if let Some(reason) = plan_unsupported_reason(tab.kind, statement, false) {
                errors.push(if multiple {
                    format!("第 {} 条：{reason}", statement_index + 1)
                } else {
                    reason
                });
                continue;
            }
            match explain_statement(tab.session.as_ref(), tab.kind, statement) {
                Ok(mut plan) => {
                    let comparison = tab
                        .previous_plans
                        .get(statement_index)
                        .and_then(|previous| previous.as_ref())
                        .map(|previous| plan.compare(previous));
                    let snapshot = plan.snapshot();
                    if tab.previous_plans.len() <= statement_index {
                        tab.previous_plans.resize(statement_index + 1, None);
                    }
                    tab.previous_plans[statement_index] = Some(snapshot);
                    plan.set_comparison(comparison);
                    plans.push(plan);
                    labels.push(label);
                }
                Err(error) => errors.push(if multiple {
                    format!("第 {} 条：{error}", statement_index + 1)
                } else {
                    error
                }),
            }
        }
        tab.plan_actual = false;
        tab.plan_selected = 0;
        tab.plans = plans;
        tab.plan_labels = labels;
        tab.plan_error = if errors.is_empty() {
            None
        } else {
            Some(errors.join("\n"))
        };
    }

    /// Runs the statement for real and builds a plan from the engine's
    /// actual-execution output. The caller confirms with the user first.
    fn build_actual_plan(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if tab.job.is_some() {
            return;
        }
        if !matches!(tab.kind, ConnectionKind::Mysql | ConnectionKind::Mssql) {
            tab.plans.clear();
            tab.plan_labels.clear();
            tab.plan_selected = 0;
            tab.plan_error = Some("实际执行计划目前支持 MySQL / MSSQL".into());
            tab.plan_actual = false;
            return;
        }
        let sql = tab.editor.text();
        let statements = split_statements(&sql, tab.dialect);
        if statements.is_empty() {
            tab.plans.clear();
            tab.plan_labels.clear();
            tab.plan_selected = 0;
            tab.plan_error = Some("没有可分析的语句".into());
            tab.plan_actual = false;
            return;
        }
        let multiple = statements.len() > 1;
        let mut plans = Vec::new();
        let mut labels = Vec::new();
        let mut errors = Vec::new();
        for (statement_index, statement) in statements.iter().enumerate() {
            if let Some(reason) = plan_unsupported_reason(tab.kind, statement, true) {
                errors.push(if multiple {
                    format!("第 {} 条：{reason}", statement_index + 1)
                } else {
                    reason
                });
                continue;
            }
            let plan = tab
                .session
                .actual_plan(statement)
                .and_then(|text| {
                    let view = match tab.kind {
                        ConnectionKind::Mssql => PlanView::from_mssql_showplan_xml(&text),
                        _ => PlanView::from_mysql_analyze(&text),
                    };
                    view.map_err(DbError::Other)
                });
            match plan {
                Ok(mut plan) => {
                    let comparison = tab
                        .previous_plans
                        .get(statement_index)
                        .and_then(|previous| previous.as_ref())
                        .map(|previous| plan.compare(previous));
                    let snapshot = plan.snapshot();
                    if tab.previous_plans.len() <= statement_index {
                        tab.previous_plans.resize(statement_index + 1, None);
                    }
                    tab.previous_plans[statement_index] = Some(snapshot);
                    plan.set_comparison(comparison);
                    plans.push(plan);
                    labels.push(if multiple {
                        format!("{}. {}", statement_index + 1, sql_preview(statement, 60))
                    } else {
                        format!("1. {}", sql_preview(statement, 60))
                    });
                }
                Err(error) => errors.push(if multiple {
                    format!("第 {} 条实际计划失败：{error}", statement_index + 1)
                } else {
                    format!("实际计划失败：{error}")
                }),
            }
        }
        tab.plans = plans;
        tab.plan_labels = labels;
        tab.plan_selected = 0;
        tab.plan_error = (!errors.is_empty()).then(|| errors.join("\n"));
        tab.plan_actual = true;
        self.status = if tab.plan_error.is_some() {
            "实际执行计划生成失败".into()
        } else {
            "已生成实际执行计划（语句已真正执行）".into()
        };
    }

    fn format_tab(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let sql = tab.editor.text();
        if sql.trim().is_empty() {
            return;
        }
        let formatted = format_sql(&sql);
        let _ = tab.editor.set_text(None, &formatted, "format");
        tab.summary = "已格式化".into();
    }

    fn show_results(&mut self, ui: &mut egui::Ui) {
        let mut export = None;
        let mut activated_cell = None;
        let mut sort_request = None;

        if let Some(index) = self.active_tab {
            if index >= self.tabs.len() {
                self.active_tab = None;
                return;
            }

            {
                let tab = &mut self.tabs[index];
                ui.horizontal(|ui| {
                    ui.strong("结果");
                    ui.separator();
                    ui.label(&tab.summary);
                    if tab.last_run_ms > 0.0 {
                        ui.weak(format!("{:.1} ms", tab.last_run_ms));
                    }
                    if !tab.results.is_empty() {
                        ui.separator();
                        ui.weak(format!("{} 个结果", tab.results.len()));
                    }
                    if tab.job.is_some() {
                        ui.spinner();
                    }
                });
                if let Some(error) = &tab.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                ui.separator();

                if tab.results.is_empty() {
                    if tab.job.is_some() {
                        ui.weak("执行中…");
                    } else {
                        ui.weak("执行查询后显示结果");
                    }
                } else {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let tab_id = tab.id;
                            for result_index in 0..tab.results.len() {
                                let _ = ui.push_id(("result-block", tab_id, result_index), |ui| {
                                    let statement =
                                        tab.results[result_index].statement().to_string();
                                    let summary = tab.results[result_index].summary().to_string();
                                    let has_columns = tab.results[result_index].has_columns();
                                    let rows = tab.results[result_index].row_count();

                                    ui.horizontal(|ui| {
                                        ui.strong(format!("结果 {}", result_index + 1));
                                        if !statement.is_empty() {
                                            ui.weak(sql_preview(&statement, 90));
                                        }
                                        ui.separator();
                                        ui.weak(&summary);
                                        if has_columns {
                                            let selected_count = tab.results[result_index]
                                                .selected_cell_count();
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.menu_button("导出", |ui| {
                                                        for (kind, label) in [
                                                            (ExportKind::Csv, "CSV"),
                                                            (ExportKind::Json, "JSON"),
                                                            (ExportKind::Sql, "INSERT SQL"),
                                                            (ExportKind::Xlsx, "Excel"),
                                                        ] {
                                                            if ui.button(label).clicked() {
                                                                export = export_request(
                                                                    tab,
                                                                    result_index,
                                                                    kind,
                                                                    false,
                                                                );
                                                                ui.close();
                                                            }
                                                        }
                                                    });
                                                    ui.add_enabled_ui(selected_count > 0, |ui| {
                                                        ui.menu_button(
                                                            format!(
                                                                "导出选中区域 ({selected_count} 格)"
                                                            ),
                                                            |ui| {
                                                                for (kind, label) in [
                                                                    (ExportKind::Csv, "CSV"),
                                                                    (ExportKind::Json, "JSON"),
                                                                    (
                                                                        ExportKind::Sql,
                                                                        "INSERT SQL",
                                                                    ),
                                                                    (ExportKind::Xlsx, "Excel"),
                                                                ] {
                                                                    if ui.button(label).clicked() {
                                                                        export = export_request(
                                                                            tab,
                                                                            result_index,
                                                                            kind,
                                                                            true,
                                                                        );
                                                                        ui.close();
                                                                    }
                                                                }
                                                            },
                                                        );
                                                    });
                                                },
                                            );
                                        }
                                    });

                                    if has_columns {
                                        let height = result_block_height(rows);
                                        tab.results[result_index].show_sized(ui, height);
                                        if let Some((column, value)) =
                                            tab.results[result_index].take_activated_cell()
                                        {
                                            activated_cell = Some((column, value));
                                        }
                                        if let Some((column, shift)) =
                                            tab.results[result_index].take_sort_request()
                                        {
                                            sort_request = Some((result_index, column, shift));
                                        }
                                    }
                                    ui.add_space(10.0);
                                });
                            }
                        });
                }
            }

            if let Some(request) = export {
                self.export(request);
            }
            if let Some((column, value)) = activated_cell {
                self.cell_viewer = Some(CellViewer::from_value(column, value));
            }
            if let Some((result_index, column, shift)) = sort_request {
                self.handle_sort_request(index, result_index, column, shift);
            }
        } else {
            ui.weak("没有打开的查询");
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
        ui.horizontal(|ui| {
            let tokens = egui_pop_core::theme::Tokens::of(ui.ctx());
            if let Some(index) = self.active_tab {
                if let Some(tab) = self.tabs.get(index) {
                    let dot_color = if tab.job.is_some() {
                        tokens.accent.default
                    } else {
                        tokens.status.success
                    };
                    ui.label(egui::RichText::new("●").size(9.0).color(dot_color));
                    ui.label(&tab.connection_name);
                    ui.separator();
                    ui.label(&tab.summary);
                    if let Some(grid) = tab.results.get(tab.selected_result)
                        && grid.has_result()
                    {
                        ui.weak(format!("{} 行", grid.row_count()));
                    }
                    if tab.job.is_some() {
                        ui.spinner();
                    }
                }
            } else {
                ui.label("就绪");
            }
            if let Some(job) = &self.export_job {
                ui.separator();
                let progress = job.reporter.progress();
                let fraction = if progress.total == 0 {
                    0.0
                } else {
                    progress.done.min(progress.total) as f32 / progress.total as f32
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(120.0)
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
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(format!("DBCraft {VERSION}"));
                ui.separator();
                ui.weak(&self.status);
            });
        });
    }

    fn show_settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let mut open = self.show_settings;
        let mut draft = self.settings.clone();
        let data_dir = self.data_dir.clone();
        let mut snippet_message: Option<String> = None;
        let mut check_update = false;

        egui::Window::new("设置")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.heading("外观");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut draft.theme, ThemeMode::Dark, "深色");
                    ui.selectable_value(&mut draft.theme, ThemeMode::Light, "浅色");
                    ui.selectable_value(&mut draft.theme, ThemeMode::System, "跟随系统");
                });
                ui.add_space(8.0);
                ui.heading("查询");
                ui.horizontal(|ui| {
                    ui.label("结果最大行数");
                    ui.add(
                        egui::DragValue::new(&mut draft.max_result_rows)
                            .range(100..=1_000_000)
                            .speed(100.0),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("历史保留条数");
                    ui.add(
                        egui::DragValue::new(&mut draft.history_limit)
                            .range(20..=5_000)
                            .speed(10.0),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("查询超时（秒，0 表示不限）");
                    ui.add(
                        egui::DragValue::new(&mut draft.query_timeout_secs)
                            .range(0..=3_600)
                            .speed(1.0),
                    );
                });
                ui.add_space(8.0);
                ui.heading("SQL 片段");
                ui.weak(
                    "输入短码后按 Tab 展开；{{cursor}} 定位光标，{{selection}} 插入选中的文本。\
                     保存后对当前标签的 Tab 展开立即生效，补全列表对新标签生效。",
                );
                let mut remove_snippet = None;
                for (index, snippet) in draft.custom_snippets.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut snippet.name)
                                .desired_width(90.0)
                                .hint_text("短码"),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut snippet.body)
                                .desired_width(360.0)
                                .hint_text("SELECT {{cursor}};"),
                        );
                        if ui.small_button("删除").clicked() {
                            remove_snippet = Some(index);
                        }
                    });
                }
                if let Some(index) = remove_snippet {
                    draft.custom_snippets.remove(index);
                }
                if ui.button("添加片段").clicked() {
                    draft.custom_snippets.push(CustomSnippet {
                        name: format!("snip{}", draft.custom_snippets.len() + 1),
                        body: "SELECT {{cursor}};".into(),
                    });
                }
                ui.horizontal(|ui| {
                    if ui.button("导入 JSON…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("JSON", &["json"])
                            .set_title("导入 SQL 片段")
                            .pick_file()
                    {
                        match std::fs::read(&path)
                            .map_err(|error| error.to_string())
                            .and_then(|bytes| {
                                serde_json::from_slice::<Vec<CustomSnippet>>(&bytes)
                                    .map_err(|error| error.to_string())
                            }) {
                            Ok(snippets) => {
                                draft.custom_snippets = snippets;
                                snippet_message = Some(format!(
                                    "已导入 {} 个片段",
                                    draft.custom_snippets.len()
                                ));
                            }
                            Err(error) => snippet_message = Some(format!("导入失败：{error}")),
                        }
                    }
                    if ui.button("导出 JSON…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_file_name("dbcraft-snippets.json")
                            .add_filter("JSON", &["json"])
                            .set_title("导出 SQL 片段")
                            .save_file()
                    {
                        let bytes = serde_json::to_vec_pretty(&draft.custom_snippets)
                            .unwrap_or_else(|_| b"[]".to_vec());
                        match std::fs::write(&path, bytes) {
                            Ok(()) => {
                                snippet_message = Some(format!("已导出 {}", path.display()))
                            }
                            Err(error) => snippet_message = Some(format!("导出失败：{error}")),
                        }
                    }
                });
                if let Some(message) = &snippet_message {
                    ui.weak(message);
                }
                ui.add_space(8.0);
                ui.heading("补全置顶");
                ui.weak("置顶名称在补全候选中始终排在最前（不区分大小写），保存后对新标签生效。");
                let mut remove_pin = None;
                for (index, label) in draft.pinned_completions.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(label)
                                .desired_width(200.0)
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
                ui.add_space(8.0);
                ui.heading("对象树");
                ui.checkbox(
                    &mut draft.show_system_objects,
                    "显示系统数据库（MySQL / MSSQL）",
                )
                    .on_hover_text(
                        "显示 information_schema、mysql、performance_schema、sys 中的对象。",
                    );
                ui.add_space(8.0);
                ui.heading("更新");
                ui.horizontal(|ui| {
                    ui.label("更新清单地址");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.update_manifest_url)
                            .desired_width(360.0)
                            .hint_text("https://example.com/dbcraft-update.json"),
                    );
                });
                ui.weak(
                    "清单 JSON 字段：version、url（更新程序下载地址）、notes、page_url。",
                );
                ui.checkbox(&mut draft.auto_check_updates, "启动时自动检查更新");
                if ui.button("检查更新…").clicked() {
                    check_update = true;
                }
                ui.add_space(8.0);
                ui.heading("数据目录");
                ui.label(data_dir.display().to_string());
                if ui.button("打开数据目录").clicked() {
                    let _ = std::process::Command::new("explorer")
                        .arg(&data_dir)
                        .spawn();
                }
            });

        let refresh_metadata = draft.show_system_objects != self.settings.show_system_objects;
        self.show_settings = open;
        if draft != self.settings {
            self.settings = draft;
            self.save_settings();
            self.apply_theme();
        }
        if refresh_metadata {
            self.refresh_all_metadata();
        }
        if check_update {
            self.start_update_check(true);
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

    fn show_history_window(&mut self, ctx: &egui::Context) {
        if !self.show_history {
            return;
        }
        let mut open = self.show_history;
        let mut search = self.history_search.clone();
        let entries: Vec<_> = self
            .history
            .search(&search)
            .into_iter()
            .take(200)
            .cloned()
            .collect();
        let mut insert_sql = None;
        let mut new_tab_sql = None;
        let mut clear = false;

        egui::Window::new("查询历史")
            .open(&mut open)
            .default_width(620.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("搜索");
                    ui.text_edit_singleline(&mut search);
                    if ui.button("清空历史").clicked() {
                        clear = true;
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(420.0)
                    .show(ui, |ui| {
                        if entries.is_empty() {
                            ui.weak("没有匹配的历史记录");
                        }
                        for entry in &entries {
                            ui.horizontal(|ui| {
                                ui.weak(if entry.success { "成功" } else { "失败" });
                                ui.weak(format!("{} ms", entry.duration_ms));
                                let preview: String = entry
                                    .sql
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ")
                                    .chars()
                                    .take(100)
                                    .collect();
                                let response = ui.add(egui::Label::new(preview).truncate());
                                if response.double_clicked() {
                                    new_tab_sql = Some(entry.sql.clone());
                                }
                                response.clone().context_menu(|ui| {
                                    if ui.button("复制 SQL").clicked() {
                                        ui.ctx().copy_text(entry.sql.clone());
                                        ui.close();
                                    }
                                });
                                response.on_hover_text(&entry.sql);
                                if ui.small_button("插入").clicked() {
                                    insert_sql = Some(entry.sql.clone());
                                }
                            });
                        }
                    });
            });

        self.show_history = open;
        self.history_search = search;
        if clear {
            self.confirm_clear_history = true;
        }
        if let Some(sql) = new_tab_sql {
            let connection_id = self
                .active_tab
                .and_then(|index| self.tabs.get(index))
                .map(|tab| tab.connection_id)
                .or_else(|| self.connections.list().first().map(|profile| profile.id));
            if let Some(connection_id) = connection_id {
                self.create_tab_with_sql(connection_id, sql, false);
            } else {
                self.status = "请先打开一个数据库".into();
            }
        } else if let Some(sql) = insert_sql
            && let Some(index) = self.active_tab
            && let Some(tab) = self.tabs.get(index)
        {
            let _ = tab.editor.set_text(None, &sql, "history");
        }
    }

    fn show_clear_history_modal(&mut self, ctx: &egui::Context) {
        if !self.confirm_clear_history {
            return;
        }
        let mut decision = None;
        egui::Modal::new(egui::Id::unique("confirm-clear-history")).show(ctx, |ui| {
            ui.heading("清空查询历史");
            ui.label("将删除全部查询历史，此操作不可撤销。");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("清空").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });
        match decision {
            Some(true) => {
                self.history = HistoryStore::default();
                self.save_history();
                self.status = "已清空查询历史".into();
                self.confirm_clear_history = false;
            }
            Some(false) => self.confirm_clear_history = false,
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

    fn open_routine_dialog(
        &mut self,
        connection_id: u64,
        database: Option<String>,
        schema: Option<String>,
        kind: RoutineKind,
    ) {
        let Some(profile) = self.connections.get(connection_id) else {
            return;
        };
        if profile.kind == ConnectionKind::Sqlite {
            self.status = "SQLite 不支持存储过程或函数".into();
            return;
        }
        let body = match (profile.kind, kind) {
            (ConnectionKind::Mssql, RoutineKind::Procedure) => "    SELECT 1;".to_string(),
            (ConnectionKind::Mssql, RoutineKind::Function) => "    RETURN 1;".to_string(),
            (_, RoutineKind::Procedure) => "  SELECT 1;".to_string(),
            (_, RoutineKind::Function) => "  RETURN 1;".to_string(),
        };
        self.routine_dialog = Some(RoutineDraft {
            connection_id,
            database,
            schema,
            kind,
            name: String::new(),
            params: String::new(),
            returns: if kind == RoutineKind::Function {
                "INT".into()
            } else {
                String::new()
            },
            body,
            error: None,
        });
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

    fn create_routine(&mut self, mut draft: RoutineDraft) {
        let Some(profile) = self.connections.get(draft.connection_id).cloned() else {
            return;
        };
        let sql = match create_routine_sql(profile.kind, &draft) {
            Ok(sql) => sql,
            Err(error) => {
                draft.error = Some(error);
                self.routine_dialog = Some(draft);
                return;
            }
        };
        match self.run_admin_sql(draft.connection_id, &sql) {
            Ok(()) => {
                self.refresh_metadata(draft.connection_id);
                self.status = format!(
                    "已创建{} {}",
                    draft.kind.label(),
                    draft.name.trim()
                );
                self.routine_dialog = None;
            }
            Err(error) => {
                draft.error = Some(error);
                self.routine_dialog = Some(draft);
            }
        }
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
        egui::Window::new(title)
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

    fn show_routine_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.routine_dialog.take() else {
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
        let preview = create_routine_sql(kind, &draft).ok();
        let title = format!("新建{}", draft.kind.label());
        let params_hint = match kind {
            ConnectionKind::Mssql => "@p_id INT",
            _ => "IN p_id INT",
        };
        egui::Window::new(title)
            .open(&mut open)
            .default_width(640.0)
            .resizable(true)
            .show(ctx, |ui| {
                let mut scope = Vec::new();
                if let Some(database) = &draft.database {
                    scope.push(database.clone());
                }
                if let Some(schema) = &draft.schema {
                    scope.push(schema.clone());
                }
                if !scope.is_empty() {
                    ui.weak(format!("范围 {}", scope.join(".")));
                }
                ui.horizontal(|ui| {
                    ui.label("类型");
                    for kind_option in [RoutineKind::Procedure, RoutineKind::Function] {
                        ui.selectable_value(
                            &mut draft.kind,
                            kind_option,
                            kind_option.label(),
                        );
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(360.0)
                            .hint_text("usp_get_user"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("参数");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.params)
                            .desired_width(420.0)
                            .hint_text(params_hint),
                    );
                });
                if draft.kind == RoutineKind::Function {
                    ui.horizontal(|ui| {
                        ui.label("返回类型");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.returns)
                                .desired_width(200.0)
                                .hint_text("INT"),
                        );
                    });
                }
                ui.label("过程体 / 函数体");
                ui.add(
                    egui::TextEdit::multiline(&mut draft.body)
                        .desired_rows(8)
                        .desired_width(f32::INFINITY)
                        .code_editor(),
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
            self.create_routine(draft);
        } else if open && !cancelled {
            self.routine_dialog = Some(draft);
        }
    }

    fn show_routine_drop_modal(&mut self, ctx: &egui::Context) {
        let Some((connection_id, routine)) = self.pending_routine_drop.take() else {
            return;
        };
        let mut decision = None;
        egui::Modal::new(egui::Id::unique("confirm-drop-routine")).show(ctx, |ui| {
            ui.heading(format!("删除{}", routine.kind.label()));
            ui.label(format!(
                "将删除{}「{}」，此操作不可撤销。",
                routine.kind.label(),
                routine.label()
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("删除").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });
        match decision {
            Some(true) => self.execute_routine_drop(connection_id, routine),
            Some(false) => {}
            None => self.pending_routine_drop = Some((connection_id, routine)),
        }
    }

    fn open_agent_window(&mut self, connection_id: u64) {
        let (jobs, error) = match self.load_agent_jobs(connection_id) {
            Ok(jobs) => (jobs, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        self.agent_window = Some(AgentWindowState {
            connection_id,
            selected: (!jobs.is_empty()).then_some(0),
            jobs,
            history_for: None,
            history: Vec::new(),
            message: None,
            error,
        });
    }

    fn connect_mssql_admin(&self, connection_id: u64) -> Result<MssqlSession, String> {
        let Some(ServerConfig::Mssql(config)) = self.server_configs.get(&connection_id).cloned()
        else {
            return Err("该 MSSQL 连接缺少密码，请重新编辑连接".into());
        };
        MssqlSession::connect(config).map_err(|error| error.to_string())
    }

    fn load_agent_jobs(&self, connection_id: u64) -> Result<Vec<AgentJob>, String> {
        let session = self.connect_mssql_admin(connection_id)?;
        let result = session
            .execute(mssql_agent_jobs_sql(), 10_000)
            .map_err(|error| error.to_string())?;
        Ok(parse_agent_jobs(&result))
    }

    fn load_agent_history(&self, connection_id: u64, job: &str) -> Result<Vec<String>, String> {
        let session = self.connect_mssql_admin(connection_id)?;
        let result = session
            .execute(&mssql_agent_history_sql(job), 100)
            .map_err(|error| error.to_string())?;
        Ok(parse_agent_history(&result))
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

    fn show_agent_window(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.agent_window.take() else {
            return;
        };
        let mut open = true;
        let mut pending: Option<(AgentAction, String)> = None;
        let mut refresh = false;
        let mut copy_script: Option<String> = None;
        let mut load_history_for: Option<String> = None;

        egui::Window::new("SQL Server Agent")
            .open(&mut open)
            .default_size([760.0, 520.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("刷新").clicked() {
                        refresh = true;
                    }
                    ui.weak("作业列表来自 msdb.dbo.sysjobs");
                });
                if let Some(error) = &state.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                if let Some(message) = &state.message {
                    ui.weak(message);
                }
                ui.separator();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.strong("作业");
                        if state.jobs.is_empty() {
                            ui.weak("没有作业或无法读取 msdb");
                        }
                        egui::ScrollArea::vertical()
                            .max_height(380.0)
                            .show(ui, |ui| {
                                for (index, job) in state.jobs.iter().enumerate() {
                                    let label = if job.enabled {
                                        job.name.clone()
                                    } else {
                                        format!("{}（已禁用）", job.name)
                                    };
                                    if ui
                                        .selectable_label(state.selected == Some(index), label)
                                        .clicked()
                                    {
                                        state.selected = Some(index);
                                    }
                                }
                            });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        let Some(job) = state.selected.and_then(|index| state.jobs.get(index))
                        else {
                            ui.weak("请选择一个作业");
                            return;
                        };
                        ui.strong(&job.name);
                        ui.label(if job.enabled { "已启用" } else { "已禁用" });
                        if !job.description.trim().is_empty() {
                            ui.weak(job.description.trim());
                        }
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("启动").clicked() {
                                pending = Some((AgentAction::Start, job.name.clone()));
                            }
                            if ui.button("停止").clicked() {
                                pending = Some((AgentAction::Stop, job.name.clone()));
                            }
                            if !job.enabled && ui.button("启用").clicked() {
                                pending = Some((AgentAction::Enable, job.name.clone()));
                            }
                            if job.enabled && ui.button("禁用").clicked() {
                                pending = Some((AgentAction::Disable, job.name.clone()));
                            }
                            if ui.button("复制 sp_update_job 脚本").clicked() {
                                copy_script = Some(mssql_agent_update_script(&job.name));
                            }
                        });
                        ui.separator();
                        ui.strong("最近历史");
                        if state.history_for.as_deref() != Some(job.name.as_str()) {
                            load_history_for = Some(job.name.clone());
                        }
                        if state.history.is_empty() {
                            ui.weak("暂无历史记录");
                        } else {
                            egui::ScrollArea::vertical()
                                .max_height(240.0)
                                .show(ui, |ui| {
                                    for line in &state.history {
                                        ui.label(line);
                                    }
                                });
                        }
                    });
                });
            });

        if let Some(script) = copy_script {
            ctx.copy_text(script);
            state.message = Some("已复制 sp_update_job 脚本".into());
        }
        if let Some((action, job)) = pending {
            match self.run_agent_action(state.connection_id, action, &job) {
                Ok(()) => {
                    state.message = Some(format!("{}：{job}（已提交）", action.label()));
                    state.error = None;
                    refresh = true;
                }
                Err(error) => {
                    state.error = Some(format!("{}失败：{error}", action.label()));
                }
            }
        }
        if refresh {
            let selected_name = state
                .selected
                .and_then(|index| state.jobs.get(index))
                .map(|job| job.name.clone());
            match self.load_agent_jobs(state.connection_id) {
                Ok(jobs) => {
                    state.selected = selected_name
                        .as_deref()
                        .and_then(|name| jobs.iter().position(|job| job.name == name))
                        .or((!jobs.is_empty()).then_some(0));
                    state.jobs = jobs;
                    state.history_for = None;
                    state.history.clear();
                    state.error = None;
                }
                Err(error) => {
                    state.error = Some(error);
                }
            }
        }
        if let Some(job) = load_history_for
            && state.history_for.as_deref() != Some(job.as_str())
        {
            match self.load_agent_history(state.connection_id, &job) {
                Ok(lines) => {
                    state.history = lines;
                    state.history_for = Some(job);
                }
                Err(error) => {
                    state.history.clear();
                    state.history_for = Some(job);
                    state.error = Some(format!("读取作业历史失败：{error}"));
                }
            }
        }
        if open {
            self.agent_window = Some(state);
        }
    }

    fn show_ddl_window(&mut self, ctx: &egui::Context) {
        let Some(view) = self.ddl_view.take() else {
            return;
        };
        let mut open = true;
        let sql = view.sql.clone();
        let source = view.source.clone();
        egui::Window::new(format!("SQL · {}", view.title))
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
            let mut empty_open = self.show_object_search;
            let tokens = Tokens::of(ctx);
            let global_style = ctx.global_style();
            let window_frame = egui::Frame::window(&global_style)
                .fill(tokens.surface.canvas)
                .inner_margin(egui::Margin::same(0));
            egui::Window::new("对象搜索")
                .open(&mut empty_open)
                .default_size([520.0, 180.0])
                .resizable(false)
                .collapsible(false)
                .frame(window_frame)
                .show(ctx, |ui| {
                    ui.add_space(18.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("请先打开一个数据库连接")
                                .color(tokens.text.default),
                        );
                    });
                });
            self.show_object_search = empty_open;
            return;
        };
        let metadata = self.metadata.get(&connection.id).cloned().unwrap_or_default();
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
        let mut include_system = self.object_search_include_system;
        let mut limit = self.object_search_limit;
        let mut context_changed = false;
        let mut include_system_changed = false;

        let mut open = self.show_object_search;
        let mut query = self.object_search.clone();
        let mut action: Option<SearchAction> = None;
        let mut copy_text: Option<String> = None;
        let mut force_search = false;
        let mut definitions_changed = false;
        let mut preview_target = self.object_search_preview_target.clone();
        let mut kinds = self.object_search_kinds;
        let mut collapsed = self.object_search_collapsed;
        let query_trim = query.trim().to_string();
        let mut search_definitions = self.search_definitions;
        let context_key = object_search_context_key(
            &connection,
            scope,
            effective_database.as_deref(),
            &query_trim,
            ignore_case,
            include_system,
        );
        self.poll_definition_search(&context_key);
        if search_definitions {
            self.schedule_definition_search(&context_key);
        } else {
            self.definition_matches.clear();
            self.definition_search_due = None;
        }
        let defining = self
            .definition_search_job
            .as_ref()
            .is_some_and(|job| job.context == context_key);

        let mut matches = Vec::new();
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
                &query_trim,
                ignore_case,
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
                &query_trim,
                ignore_case,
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
                &query_trim,
                ignore_case,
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
                    &query_trim,
                    ignore_case,
                    label,
                    detail,
                    SearchTarget::Trigger(table_ref.clone(), trigger.name.clone()),
                );
            }
        }
        if search_definitions {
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
            if !kinds[ObjectSearchKind::of(item).index()] {
                return false;
            }
            match scope {
                ObjectSearchScope::SingleDatabase => effective_database.as_deref().is_some_and(
                    |database| {
                        object_match_database_name(item, connection.kind) == database
                    },
                ),
                ObjectSearchScope::AllDatabases => {
                    include_system || !object_match_is_system(item, connection.kind)
                }
            }
        });
        matches.sort_by(|left, right| {
            ObjectSearchKind::of(left)
                .index()
                .cmp(&ObjectSearchKind::of(right).index())
                .then_with(|| {
                    object_match_rank(left, &query_trim, ignore_case)
                        .cmp(&object_match_rank(right, &query_trim, ignore_case))
                })
                .then_with(|| {
                    object_match_database_name(left, connection.kind)
                        .to_lowercase()
                        .cmp(&object_match_database_name(right, connection.kind).to_lowercase())
                })
                .then_with(|| {
                    object_match_schema(left)
                        .unwrap_or("")
                        .to_lowercase()
                        .cmp(&object_match_schema(right).unwrap_or("").to_lowercase())
                })
                .then_with(|| left.label.to_lowercase().cmp(&right.label.to_lowercase()))
        });
        let total_matches = matches.len();
        let truncated = total_matches > limit;
        matches.truncate(limit);

        let search_id = egui::Id::unique("object-search-input");
        if self.focus_object_search {
            ctx.memory_mut(|memory| memory.request_focus(search_id));
            self.focus_object_search = false;
        }
        let mut selected = self.object_search_selected.min(matches.len().saturating_sub(1));
        let mut activate = false;
        let input_focused = ctx.memory(|memory| memory.has_focus(search_id));
        if input_focused && !matches.is_empty() {
            let (down, up, enter) = ctx.input_mut(|input| {
                (
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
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
            activate = enter;
        }
        if preview_target.is_none()
            && !input_focused
            && !query.trim().is_empty()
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
        let previews = &self.object_search_previews;
        let editor_tokens = EditorTokens::of(ctx);
        let global_style = ctx.global_style();
        let window_frame = egui::Frame::window(&global_style)
            .fill(tokens.surface.canvas)
            .inner_margin(egui::Margin::same(0));

        egui::Window::new("对象搜索")
            .open(&mut open)
            .default_size([1120.0, 720.0])
            .min_size([820.0, 520.0])
            .resizable(true)
            .collapsible(false)
            .frame(window_frame)
            .show(ctx, |ui| {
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
                                context_changed = true;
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
                                    context_changed = true;
                                }
                            }
                            if ui
                                .checkbox(
                                    &mut ignore_case,
                                    egui::RichText::new("忽略大小写")
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                )
                                .changed()
                            {
                                context_changed = true;
                            }
                            if ui
                                .checkbox(
                                    &mut include_system,
                                    egui::RichText::new("包含系统对象")
                                        .size(11.0)
                                        .color(tokens.text.muted),
                                )
                                .changed()
                            {
                                context_changed = true;
                                include_system_changed = true;
                            }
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
                                        "输入对象名、表名、字段名或 SQL 片段（至少 2 个字符）",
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
                                force_search = true;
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
                                definitions_changed = true;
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
                                        let heading = if query.trim().is_empty() {
                                            "搜索结果".to_string()
                                        } else if search_definitions && defining {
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
                                                "结果已达到上限 {limit} 条，请补充关键字或缩小范围。"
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
                                    if query.trim().is_empty() {
                                        search_empty_state(
                                            ui,
                                            "按名称或定义搜索当前连接中的数据库对象。",
                                            "定义搜索可以按表名、字段名或业务关键字定位存储过程、函数、视图和触发器。",
                                            &tokens,
                                        );
                                    } else if scope == ObjectSearchScope::SingleDatabase
                                        && effective_database.is_none()
                                    {
                                        search_empty_state(
                                            ui,
                                            "请选择数据库。",
                                            "当前连接没有可搜索的数据库，或元数据尚未加载。",
                                            &tokens,
                                        );
                                    } else if matches.is_empty() {
                                        if search_definitions && defining {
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
                                    "单击结果预览定义，双击或 Enter 打开定义。",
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
                            if matches!(item.target, SearchTarget::Table(_)) {
                                preview_empty_state(
                                    ui,
                                    area,
                                    "表没有 SQL 定义。",
                                    "可查看数据，或在对象树/编辑器中查看表结构。",
                                    &tokens,
                                );
                            } else if !is_preview_target {
                                preview_empty_state(
                                    ui,
                                    area,
                                    "选择一个结果查看定义。",
                                    "单击结果预览定义，双击或 Enter 打开定义。",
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

        if let Some(text) = copy_text {
            ctx.copy_text(text);
        }
        self.show_object_search = open;
        self.object_search = query;
        if context_changed {
            selected = 0;
            preview_target = None;
            self.definition_search_due = None;
            self.definition_matches.clear();
        }
        self.object_search_selected = selected;
        self.object_search_kinds = kinds;
        self.object_search_collapsed = collapsed;
        self.object_search_preview_target = preview_target;
        self.object_search_scope = scope;
        self.object_search_database = selected_database;
        self.object_search_ignore_case = ignore_case;
        self.object_search_include_system = include_system;
        self.object_search_limit = limit;
        self.search_definitions = search_definitions;
        if definitions_changed {
            self.definition_search_due = None;
            self.definition_matches.clear();
        }
        if include_system_changed {
            let include = include_system || self.settings.show_system_objects;
            self.refresh_metadata_with_system(connection.id, include);
        }
        if force_search {
            self.object_search_previews.clear();
            if search_definitions {
                self.definition_search_job = None;
                self.definition_matches.clear();
                if let Some(key) = self.object_search_context_key() {
                    self.definition_search_due = Some((key, Instant::now()));
                }
            }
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
        }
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
        self.active_tab
            .and_then(|index| self.tabs.get(index))
            .and_then(|tab| self.connections.get(tab.connection_id))
            .cloned()
            .or_else(|| self.connections.list().first().cloned())
    }

    fn object_search_context_key(&self) -> Option<String> {
        let profile = self.object_search_profile()?;
        let metadata = self.metadata.get(&profile.id).cloned().unwrap_or_default();
        let visible = object_search_visible_databases(&profile, &metadata);
        let effective = object_search_effective_database(
            self.object_search_scope,
            self.object_search_database.as_deref(),
            &visible,
            metadata.current_database.as_deref(),
        );
        Some(object_search_context_key(
            &profile,
            self.object_search_scope,
            effective.as_deref(),
            self.object_search.trim(),
            self.object_search_ignore_case,
            self.object_search_include_system,
        ))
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

    fn schedule_definition_search(&mut self, context: &str) {
        if self.object_search.trim().chars().count() < 2 {
            self.definition_matches.clear();
            self.definition_search_due = None;
            return;
        }
        if self.definition_search_job.is_some() {
            return;
        }
        let now = Instant::now();
        match &self.definition_search_due {
            Some((due_context, at)) if due_context == context => {
                if now >= *at {
                    self.definition_search_due = None;
                    self.start_definition_search(context);
                }
            }
            Some(_) => {
                self.definition_matches.clear();
                self.definition_search_due =
                    Some((context.to_string(), now + Duration::from_millis(350)));
            }
            None => {
                self.definition_search_due =
                    Some((context.to_string(), now + Duration::from_millis(350)));
            }
        }
    }

    fn start_definition_search(&mut self, context: &str) {
        let Some(profile) = self.object_search_profile() else {
            return;
        };
        let metadata = self.metadata.get(&profile.id).cloned().unwrap_or_default();
        let visible = object_search_visible_databases(&profile, &metadata);
        let effective = object_search_effective_database(
            self.object_search_scope,
            self.object_search_database.as_deref(),
            &visible,
            metadata.current_database.as_deref(),
        );
        let databases: Vec<String> = match self.object_search_scope {
            ObjectSearchScope::SingleDatabase => effective.into_iter().collect(),
            ObjectSearchScope::AllDatabases => {
                let mut list: Vec<String> = visible
                    .iter()
                    .filter(|database| {
                        self.object_search_include_system
                            || !is_system_database(profile.kind, database)
                    })
                    .cloned()
                    .collect();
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
        let needle = self.object_search.trim().to_string();
        let ignore_case = self.object_search_ignore_case;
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

    fn show_plan_window(&mut self, ctx: &egui::Context) {
        if !self.show_plan {
            return;
        }
        let mut open = self.show_plan;
        let active = self.active_tab;
        let title = active
            .and_then(|index| self.tabs.get(index))
            .map(|tab| {
                if tab.plan_actual {
                    "执行计划（实际）"
                } else {
                    "执行计划（估计）"
                }
            })
            .unwrap_or("执行计划");

        egui::Window::new(title)
            .open(&mut open)
            .default_size([960.0, 620.0])
            .show(ctx, |ui| {
                let Some(index) = active else {
                    ui.weak("没有活动查询");
                    return;
                };
                let Some(tab) = self.tabs.get_mut(index) else {
                    return;
                };
                if tab.plans.len() > 1 {
                    ui.horizontal(|ui| {
                        ui.label("语句");
                        let selected_label = tab
                            .plan_labels
                            .get(tab.plan_selected)
                            .cloned()
                            .unwrap_or_else(|| "?".into());
                        egui::ComboBox::from_id_salt(("plan-statement", tab.id))
                            .selected_text(selected_label)
                            .width(520.0)
                            .show_ui(ui, |ui| {
                                for (index, label) in tab.plan_labels.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut tab.plan_selected,
                                        index,
                                        label,
                                    );
                                }
                            });
                    });
                    ui.separator();
                }
                if tab.plan_actual {
                    ui.weak("该计划来自实际执行，已包含真实行数 / 时间");
                    ui.separator();
                }
                if let Some(error) = &tab.plan_error {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                }
                if let Some(plan) = tab.plans.get_mut(tab.plan_selected) {
                    plan.show(ui);
                } else if tab.plan_error.is_none() {
                    ui.weak("点击工具栏「执行计划」生成估计计划，或「实际计划」真正执行后生成实际计划");
                }
            });

        self.show_plan = open;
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
            let sql = tab.editor.text();
            split_statements(&sql, tab.dialect)
        };
        let multiple = statements.len() > 1;
        let mut decision = None;

        egui::Modal::new(egui::Id::unique("confirm-actual-plan")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading("实际执行计划");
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
            ui.add_space(6.0);
            if multiple {
                for (index, statement) in statements.iter().enumerate().take(5) {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}. {}",
                            index + 1,
                            sql_preview(statement, 160)
                        ))
                        .monospace(),
                    );
                }
                if statements.len() > 5 {
                    ui.weak(format!("… 以及其余 {} 条语句", statements.len() - 5));
                }
            } else {
                let statement = statements.first().map(String::as_str).unwrap_or("");
                ui.label(egui::RichText::new(sql_preview(statement, 160)).monospace());
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("执行并生成实际计划").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

        match decision {
            Some(true) => {
                self.pending_actual_plan = None;
                self.build_actual_plan(index);
                self.show_plan = true;
            }
            Some(false) => self.pending_actual_plan = None,
            None => {}
        }
    }

    fn show_cell_viewer_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut copy = false;
        if let Some(viewer) = self.cell_viewer.as_mut() {
            egui::Window::new(format!("单元格 · {}", viewer.column))
                .open(&mut open)
                .default_pos(egui::pos2(360.0, 120.0))
                .default_size([720.0, 480.0])
                .resizable(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.weak(&viewer.note);
                        if ui.button("复制").clicked() {
                            copy = true;
                        }
                        ui.checkbox(&mut viewer.wrap, "自动换行");
                    });
                    ui.separator();
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let label =
                                egui::Label::new(egui::RichText::new(&viewer.text).monospace())
                                    .selectable(true);
                            let label = if viewer.wrap {
                                label.wrap()
                            } else {
                                label.extend()
                            };
                            ui.add(label);
                        });
                });
        }
        if copy {
            let text = self
                .cell_viewer
                .as_ref()
                .map(|viewer| viewer.text.clone())
                .unwrap_or_default();
            ctx.copy_text(text);
        }
        if !open {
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

        egui::Window::new(title)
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

    fn show_rename_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rename_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancelled = false;

        egui::Window::new("重命名连接")
            .open(&mut open)
            .default_width(420.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(260.0)
                            .hint_text("连接名称"),
                    );
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!draft.name.trim().is_empty(), egui::Button::new("保存"))
                        .clicked()
                    {
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if save {
            self.apply_rename(draft);
        } else if open && !cancelled {
            self.rename_dialog = Some(draft);
        }
    }

    fn show_group_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.group_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancelled = false;

        egui::Window::new("连接分组")
            .open(&mut open)
            .default_width(420.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("分组");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.group)
                            .desired_width(260.0)
                            .hint_text("留空表示不分组"),
                    );
                });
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
            self.apply_group(draft);
        } else if open && !cancelled {
            self.group_dialog = Some(draft);
        }
    }

    fn show_index_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.index_dialog.take() else {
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
        let title = if editing { "编辑索引" } else { "新建索引" };

        egui::Window::new(title)
            .open(&mut open)
            .default_width(520.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(format!("表 {}", draft.table.label()));
                if let Some(original) = &draft.original_name {
                    ui.weak(format!("原索引 {original}：保存时会删除旧索引后重建"));
                }
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(320.0)
                            .hint_text("idx_table_column"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("列");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.columns)
                            .desired_width(320.0)
                            .hint_text("col1, col2"),
                    );
                });
                if kind == ConnectionKind::Mssql {
                    ui.horizontal(|ui| {
                        ui.label("INCLUDE");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.included)
                                .desired_width(320.0)
                                .hint_text("可选，包含列 col3, col4"),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("筛选条件");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.filter)
                                .desired_width(320.0)
                                .hint_text("可选，例如 status = 1"),
                        );
                    });
                }
                ui.checkbox(&mut draft.unique, "唯一索引");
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
                    if ui.button(if editing { "保存" } else { "创建" }).clicked() {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if create {
            self.create_index(draft);
        } else if open && !cancelled {
            self.index_dialog = Some(draft);
        }
    }

    fn show_index_drop_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_index_drop.take() else {
            return;
        };
        let mut decision = None;

        egui::Modal::new(egui::Id::unique("confirm-drop-index")).show(ctx, |ui| {
            ui.heading("删除索引");
            ui.label(format!(
                "将从 {} 删除索引「{}」，此操作不可撤销。",
                pending.table.label(),
                pending.index
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("删除").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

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

        egui::Window::new("添加列")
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
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.data_type)
                            .desired_width(320.0)
                            .hint_text("TEXT"),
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

        egui::Window::new("删除列")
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

        egui::Window::new("重命名表")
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

        egui::Window::new("重建表")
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
        let mut decision = None;
        let preview = sqlite_rebuild_preview(&draft.table.name, &draft.body, &draft.suffix)
            .unwrap_or_default();

        egui::Modal::new(egui::Id::unique("confirm-rebuild-table")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading("确认重建表");
            ui.label(format!(
                "将重建表「{}」。应用会在一个事务里创建临时表、复制数据、删除旧表并改名，\
                 索引与触发器按原定义重建。",
                draft.table.label()
            ));
            ui.colored_label(
                egui::Color32::from_rgb(230, 170, 70),
                "重建期间请勿让其他连接写入该表；失败会整体回滚。",
            );
            ui.add_space(6.0);
            ui.weak(preview);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("重建").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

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

        egui::Window::new("重命名列")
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

        egui::Window::new("修改列类型")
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
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.data_type)
                            .desired_width(300.0)
                            .hint_text("VARCHAR(100)"),
                    );
                });
                if kind == ConnectionKind::Sqlite {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 170, 70),
                        "SQLite 不支持直接修改列类型，请使用表右键「重建表…」编辑列定义。",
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
        egui::Window::new(title)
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
                        "SQLite 需要重建表才能添加外键，请使用表右键「重建表…」。",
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

    fn show_export_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.export_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut export = false;
        let mut cancelled = false;
        let connection = self
            .connections
            .get(draft.connection_id)
            .map(|profile| profile.name.clone())
            .unwrap_or_default();

        egui::Window::new("导出数据库")
            .open(&mut open)
            .default_width(480.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.weak(match &draft.database {
                    Some(database) => format!("{connection} · {database}"),
                    None => connection.clone(),
                });
                ui.horizontal(|ui| {
                    ui.label("导出格式");
                    for (format, label) in [
                        (ExportFormat::Sql, "SQL 脚本"),
                        (ExportFormat::Csv, "CSV"),
                        (ExportFormat::Json, "JSON"),
                        (ExportFormat::Xlsx, "Excel"),
                    ] {
                        ui.selectable_value(&mut draft.format, format, label);
                    }
                });
                ui.separator();
                if draft.format == ExportFormat::Sql {
                    ui.label("导出内容");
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
                        ui.weak("仅数据脚本假定目标表已经存在。");
                    }
                } else {
                    ui.weak(
                        "导出所选表 / 视图的全部数据；单个对象保存为文件，多个对象选择目录并为每个对象写一个文件。",
                    );
                }
                let show_selection = draft.filterable || draft.format != ExportFormat::Sql;
                if show_selection
                    && (!draft.tables.is_empty()
                        || !draft.views.is_empty()
                        || (draft.format == ExportFormat::Sql
                            && (!draft.routines.is_empty() || !draft.triggers.is_empty())))
                {
                    ui.separator();
                    ui.strong("导出对象");
                    ui.weak("取消勾选即排除该对象；表与视图为空时不会导出。");
                    egui::ScrollArea::vertical()
                        .max_height(220.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            show_export_selection(
                                ui,
                                "表",
                                crate::db_export::ExportSection::Table,
                                &draft.tables,
                                &mut draft.selection,
                            );
                            show_export_selection(
                                ui,
                                "视图",
                                crate::db_export::ExportSection::View,
                                &draft.views,
                                &mut draft.selection,
                            );
                            if draft.format == ExportFormat::Sql {
                                show_export_selection(
                                    ui,
                                    "例程",
                                    crate::db_export::ExportSection::Routine,
                                    &draft.routines,
                                    &mut draft.selection,
                                );
                                show_export_selection(
                                    ui,
                                    "触发器",
                                    crate::db_export::ExportSection::Trigger,
                                    &draft.triggers,
                                    &mut draft.selection,
                                );
                            }
                        });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("选择文件并导出").clicked() {
                        export = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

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
                        .includes(crate::db_export::ExportSection::Table, name)
                    {
                        names.push((false, name.clone()));
                    }
                }
                for name in &draft.views {
                    if draft
                        .selection
                        .includes(crate::db_export::ExportSection::View, name)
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
                    ExportFormat::Csv => crate::db_export::DataExportFormat::Csv,
                    ExportFormat::Json => crate::db_export::DataExportFormat::Json,
                    _ => crate::db_export::DataExportFormat::Xlsx,
                };
                self.export_database_data(draft.connection_id, draft.database, format, tables);
            }
        } else if open && !cancelled {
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

        egui::Window::new("新建触发器")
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
        let mut open = true;
        let mut save = false;
        let mut cancelled = false;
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

        egui::Window::new("编辑视图定义")
            .open(&mut open)
            .default_width(760.0)
            .default_height(560.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.weak(format!("视图 {}", draft.table.label()));
                ui.label("定义（SELECT）");
                ui.add(
                    egui::TextEdit::multiline(&mut draft.definition)
                        .desired_rows(12)
                        .desired_width(f32::INFINITY)
                        .code_editor(),
                );
                if let Some(sql) = &preview {
                    ui.separator();
                    ui.weak("SQL 预览");
                    egui::ScrollArea::vertical()
                        .max_height(120.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(sql).monospace(),
                                )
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
                    if ui.button("保存").clicked() {
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        cancelled = true;
                    }
                });
            });

        if save {
            self.update_view(draft);
        } else if open && !cancelled {
            self.view_edit_dialog = Some(draft);
        }
    }

    fn show_view_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.view_dialog.take() else {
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
        let preview = create_view_sql(
            kind,
            draft.database.as_deref(),
            draft.schema.as_deref(),
            draft.name.trim(),
            &draft.query,
        )
        .ok();

        egui::Window::new("新建视图")
            .open(&mut open)
            .default_width(620.0)
            .resizable(true)
            .show(ctx, |ui| {
                if let Some(database) = &draft.database {
                    ui.weak(format!("范围 {database}"));
                }
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .desired_width(360.0)
                            .hint_text("active_users"),
                    );
                });
                ui.label("定义（SELECT）");
                ui.add(
                    egui::TextEdit::multiline(&mut draft.query)
                        .desired_rows(8)
                        .desired_width(f32::INFINITY)
                        .code_editor(),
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
            self.create_view(draft);
        } else if open && !cancelled {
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

        egui::Window::new("新建 CHECK 约束")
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
                        "SQLite 需要重建表才能添加 CHECK 约束，请使用表右键「重建表…」。",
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
        let mut decision = None;

        egui::Modal::new(egui::Id::unique("confirm-drop-check")).show(ctx, |ui| {
            ui.heading("删除 CHECK 约束");
            ui.label(format!(
                "将从 {} 删除 CHECK 约束「{}」，此操作不可撤销。",
                pending.table.label(),
                pending.name
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("删除").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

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
        let mut decision = None;

        egui::Modal::new(egui::Id::unique("confirm-drop-foreign-key")).show(ctx, |ui| {
            ui.heading("删除外键");
            ui.label(format!(
                "将从 {} 删除外键「{}」，此操作不可撤销。",
                pending.table.label(),
                pending.name
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("删除").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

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
        let mut decision = None;

        egui::Modal::new(egui::Id::unique("confirm-drop-trigger")).show(ctx, |ui| {
            ui.heading("删除触发器");
            ui.label(format!(
                "将从 {} 删除触发器「{}」，此操作不可撤销。",
                pending.table.label(),
                pending.name
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("删除").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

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

        egui::Window::new("表注释")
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

        egui::Window::new("新建表")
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
                            .desired_width(240.0)
                            .hint_text("table_name"),
                    );
                });
                ui.separator();

                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .auto_shrink([false, false])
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
                                ui.add_sized(
                                    [100.0, 22.0],
                                    egui::TextEdit::singleline(&mut column.data_type)
                                        .hint_text("TEXT"),
                                );
                                ui.add_sized(
                                    [52.0, 22.0],
                                    egui::Checkbox::new(&mut column.primary_key, ""),
                                );
                                let can_auto = column.primary_key
                                    && column.data_type.trim().eq_ignore_ascii_case("INTEGER");
                                if !can_auto {
                                    column.autoincrement = false;
                                }
                                ui.add_sized(
                                    [52.0, 22.0],
                                    egui::Checkbox::new(&mut column.autoincrement, ""),
                                );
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
                    });

                ui.horizontal(|ui| {
                    if ui.button("添加列").clicked() {
                        let next = draft.columns.len() + 1;
                        draft.columns.push(NewColumn {
                            name: format!("column_{next}"),
                            data_type: "TEXT".into(),
                            primary_key: false,
                            autoincrement: false,
                            not_null: false,
                            default_value: String::new(),
                        });
                    }
                    ui.weak("主键列可勾选自增；复合主键请勾选多列主键。");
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
                                    .desired_rows(7)
                                    .interactive(false),
                            );
                        }
                        Err(error) => {
                            ui.colored_label(egui::Color32::from_rgb(220, 90, 90), error);
                        }
                    });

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

        egui::Window::new("筛选条件")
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

        egui::Window::new(format!("插入行 · {}", draft.table))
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
        let mut decision = None;

        egui::Modal::new(egui::Id::unique("confirm-delete")).show(ctx, |ui| {
            ui.heading("删除行");
            ui.label(format!(
                "将从表 {} 删除 {} 行，是否继续？",
                pending.table,
                pending.keys.len()
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("删除").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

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
        let mut decision = None;

        egui::Modal::new(egui::Id::unique("confirm-drop-object")).show(ctx, |ui| {
            ui.heading(if pending.is_view {
                "删除视图"
            } else {
                "删除表"
            });
            ui.label(format!(
                "将永久删除{}「{}」，此操作不可撤销。",
                if pending.is_view { "视图" } else { "表" },
                pending.table.label()
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("删除").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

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
        let mut decision = None;

        egui::Modal::new(egui::Id::unique("confirm-truncate-table")).show(ctx, |ui| {
            ui.heading("清空表");
            ui.label(format!(
                "将删除表「{}」的全部数据，保留表结构，此操作不可撤销。",
                pending.table.label()
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("清空").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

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

        egui::Modal::new(egui::Id::unique("confirm-dangerous")).show(ctx, |ui| {
            ui.heading("确认执行危险语句");
            ui.label("以下语句会修改或删除数据，请确认：");
            for warning in &pending.warnings {
                ui.colored_label(egui::Color32::from_rgb(230, 170, 70), warning);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("仍然执行").clicked() {
                    decision = Some(true);
                }
                if ui.button("取消").clicked() {
                    decision = Some(false);
                }
            });
        });

        match decision {
            Some(true) => self.begin_run_by_id(pending.tab_id, pending.sql),
            Some(false) => {}
            None => self.pending_run = Some(pending),
        }
    }
}

/// Icon-only top-bar button styled after the reference project's
/// `.icon-btn`: 28×28, transparent until hovered, muted icon turning to
/// the text colour on hover.
fn toolbar_icon_button(
    ui: &mut egui::Ui,
    tooltip: &str,
    selected: bool,
    paint: impl FnOnce(&egui::Painter, egui::Rect, egui::Color32),
) -> egui::Response {
    let tokens = egui_pop_core::theme::Tokens::of(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
    let hovered = response.hovered() || response.has_focus();
    let color = if selected {
        tokens.accent.default
    } else if hovered {
        tokens.text.default
    } else {
        tokens.text.muted
    };
    if selected {
        ui.painter().rect_filled(rect, 7.0, tokens.accent.subtle);
    } else if hovered {
        ui.painter().rect_filled(rect, 7.0, tokens.surface.hover);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            7.0,
            egui::Stroke::new(1.0, tokens.focus_ring),
            egui::StrokeKind::Inside,
        );
    }
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(18.0, 18.0));
    paint(ui.painter(), icon_rect, color);
    response.on_hover_text(tooltip)
}

/// Lucide `refresh-cw`-style icon: two circular arrows.
fn paint_refresh_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    use std::f32::consts::PI;

    let k = rect.width() / 24.0;
    let at = |x: f32, y: f32| egui::pos2(rect.left() + x * k, rect.top() + y * k);
    let stroke = egui::Stroke::new((rect.width() / 11.0).max(1.25), color);
    let arc = |cx: f32, cy: f32, radius: f32, from: f32, to: f32| -> Vec<egui::Pos2> {
        let steps = 12;
        (0..=steps)
            .map(|i| {
                let angle = from + (to - from) * i as f32 / steps as f32;
                at(cx + radius * angle.cos(), cy + radius * angle.sin())
            })
            .collect()
    };
    // Upper-left arc from (3, 12) to (12, 3), its short bend and arrow
    // corner at (21, 8).
    painter.add(egui::Shape::line(
        arc(12.0, 12.0, 9.0, PI, PI * 1.5),
        stroke,
    ));
    painter.add(egui::Shape::line(
        arc(12.0, 12.75, 9.75, -PI / 2.0, (-46.1f32).to_radians()),
        stroke,
    ));
    painter.line(vec![at(18.74, 5.74), at(21.0, 8.0)], stroke);
    painter.line(vec![at(21.0, 3.0), at(21.0, 8.0), at(16.0, 8.0)], stroke);
    // Lower-right arc from (21, 12) to (12, 21), its short bend and arrow
    // corner at (3, 16).
    painter.add(egui::Shape::line(
        arc(12.0, 12.0, 9.0, 0.0, PI / 2.0),
        stroke,
    ));
    painter.add(egui::Shape::line(
        arc(12.0, 11.25, 9.75, PI / 2.0, (133.9f32).to_radians()),
        stroke,
    ));
    painter.line(vec![at(5.26, 18.26), at(3.0, 16.0)], stroke);
    painter.line(vec![at(8.0, 16.0), at(3.0, 16.0), at(3.0, 21.0)], stroke);
}

impl eframe::App for DbCraftApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_jobs(ctx);
        self.poll_export();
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
                fonts::apply_theme(ui.ctx(), egui::ThemePreference::System);
            }
        }
        if self.cancel_frame == Some(self.frame_count)
            && let Some(index) = self.active_tab
        {
            self.start_or_cancel(index);
        }
        let search_key = ui.ctx().input(|input| {
            input.modifiers.ctrl && input.modifiers.shift && input.key_pressed(egui::Key::F)
        });
        if search_key {
            self.show_object_search = true;
            self.focus_object_search = true;
        }

        let mut open_file = false;
        let mut open_mysql = false;
        let mut open_mssql = false;
        let mut import_connections = false;
        let mut export_database = false;
        let mut open_sql_dialog = false;
        let mut save_sql = false;
        let mut save_sql_as = false;
        let mut open_recent_sql = None;
        let mut new_query = false;
        let mut quit = false;
        let mut toggle_theme = false;
        let mut refresh_all = false;
        let mut check_update = false;

        let (open_key, save_key, save_as_key, close_tab_key) = ui.ctx().input(|input| {
            let ctrl = input.modifiers.ctrl;
            (
                ctrl && !input.modifiers.shift && input.key_pressed(egui::Key::O),
                ctrl && !input.modifiers.shift && input.key_pressed(egui::Key::S),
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

        let recent_sql = self.settings.recent_sql_files.clone();
        egui::Panel::top("menu")
            .frame(
                egui::Frame::new()
                    .fill(egui_pop_core::theme::Tokens::of(ui.ctx()).surface.overlay)
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                let tokens = egui_pop_core::theme::Tokens::of(ui.ctx());
                ui.label(
                    egui::RichText::new("DBCraft")
                        .strong()
                        .size(16.0)
                        .color(tokens.accent.default),
                );
                ui.add_space(4.0);
                ui.menu_button("＋ 新建连接", |ui| {
                    if ui.button("SQLite 数据库…").clicked() {
                        open_file = true;
                        ui.close();
                    }
                    if ui.button("MySQL 连接…").clicked() {
                        open_mysql = true;
                        ui.close();
                    }
                    if ui.button("MSSQL 连接…").clicked() {
                        open_mssql = true;
                        ui.close();
                    }
                });
                ui.separator();
                ui.menu_button("文件", |ui| {
                    if ui.button("打开 SQLite 数据库…").clicked() {
                        open_file = true;
                        ui.close();
                    }
                    if ui.button("打开 MySQL 连接…").clicked() {
                        open_mysql = true;
                        ui.close();
                    }
                    if ui.button("打开 MSSQL 连接…").clicked() {
                        open_mssql = true;
                        ui.close();
                    }
                    if ui.button("导入连接配置…").clicked() {
                        import_connections = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("打开 SQL 文件… (Ctrl+O)").clicked() {
                        open_sql_dialog = true;
                        ui.close();
                    }
                    if ui.button("导出当前数据库 SQL…").clicked() {
                        export_database = true;
                        ui.close();
                    }
                    ui.menu_button("最近 SQL 文件", |ui| {
                        if recent_sql.is_empty() {
                            ui.weak("暂无最近文件");
                        }
                        for path in &recent_sql {
                            if ui
                                .button(file_label(Path::new(path)))
                                .on_hover_text(path)
                                .clicked()
                            {
                                open_recent_sql = Some(PathBuf::from(path));
                                ui.close();
                            }
                        }
                    });
                    if ui.button("保存 SQL 文件 (Ctrl+S)").clicked() {
                        save_sql = true;
                        ui.close();
                    }
                    if ui.button("SQL 文件另存为… (Ctrl+Shift+S)").clicked() {
                        save_sql_as = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("新建查询").clicked() {
                        new_query = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("设置").clicked() {
                        self.show_settings = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("退出").clicked() {
                        quit = true;
                        ui.close();
                    }
                });
                ui.menu_button("查询", |ui| {
                    let running = self
                        .active_tab
                        .and_then(|index| self.tabs.get(index))
                        .is_some_and(|tab| tab.job.is_some());
                    if ui.button(if running { "取消" } else { "执行" }).clicked() {
                        if let Some(index) = self.active_tab {
                            self.start_or_cancel(index);
                        }
                        ui.close();
                    }
                    if ui.button("查询历史").clicked() {
                        self.show_history = true;
                        ui.close();
                    }
                    if ui.button("对象搜索").clicked() {
                        self.show_object_search = true;
                        self.focus_object_search = true;
                        ui.close();
                    }
                });
                ui.menu_button("帮助", |ui| {
                    ui.label(format!("DBCraft {VERSION}"));
                    ui.label("Rust + egui 重写版");
                    ui.separator();
                    if ui.button("检查更新…").clicked() {
                        check_update = true;
                        ui.close();
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    use egui_pop_core::icon::Icon;
                    if toolbar_icon_button(ui, "设置", false, |p, rect, color| {
                        Icon::Settings.paint(p, rect, color);
                    })
                    .clicked()
                    {
                        self.show_settings = true;
                    }
                    if toolbar_icon_button(ui, "查询历史 (Ctrl+E)", false, |p, rect, color| {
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
                    if toolbar_icon_button(ui, "刷新全部连接与对象树", false, paint_refresh_icon).clicked()
                    {
                        refresh_all = true;
                    }
                    if toolbar_icon_button(ui, "切换深色 / 浅色主题", false, |p, rect, color| {
                        Icon::Theme.paint(p, rect, color);
                    })
                    .clicked()
                    {
                        toggle_theme = true;
                    }
                });
            });
        });
        if refresh_all {
            self.refresh_all_objects();
        }
        if check_update {
            self.start_update_check(true);
        }

        egui::Panel::bottom("status").show(ui, |ui| self.show_status(ui));

        egui::Panel::bottom("results")
            .resizable(true)
            .default_size(360.0)
            .min_size(260.0)
            .show(ui, |ui| self.show_results(ui));

        let panel = egui::Panel::left(("objects", self.sidebar_epoch))
            .resizable(true)
            .default_size(self.settings.sidebar_width.max(180) as f32)
            .min_size(180.0)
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

        egui::CentralPanel::default().show(ui, |ui| {
            self.show_tabs(ui);
            self.show_active_editor(ui);
        });

        if open_file {
            self.open_sqlite_dialog();
        }
        if open_mysql {
            self.open_mysql_dialog();
        }
        if open_mssql {
            self.open_mssql_dialog();
        }
        if import_connections {
            self.import_connections_dialog();
        }
        if export_database {
            let connection_id = self
                .active_tab
                .and_then(|index| self.tabs.get(index))
                .map(|tab| tab.connection_id)
                .or_else(|| self.connections.list().first().map(|profile| profile.id));
            if let Some(connection_id) = connection_id {
                self.open_export_dialog(connection_id, None);
            } else {
                self.status = "请先打开一个数据库".into();
            }
        }
        if open_sql_dialog {
            self.open_sql_dialog();
        }
        if let Some(path) = open_recent_sql {
            self.open_sql_path(path);
        }
        if save_sql {
            self.save_sql(false);
        }
        if save_sql_as {
            self.save_sql(true);
        }
        if new_query {
            self.new_query();
        }
        if toggle_theme {
            self.settings.theme = if self.dark {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
            self.save_settings();
            self.apply_theme();
        }
        if quit {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }

        self.show_settings_window(ui.ctx());
        self.show_update_window(ui.ctx());
        self.show_history_window(ui.ctx());
        self.show_object_search_window(ui.ctx());
        self.show_ddl_window(ui.ctx());
        self.show_plan_window(ui.ctx());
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
        self.show_agent_window(ui.ctx());
        self.show_foreign_key_window(ui.ctx());
        self.show_check_window(ui.ctx());
        self.show_export_window(ui.ctx());
        self.show_trigger_window(ui.ctx());
        self.show_tab_rename_window(ui.ctx());
        self.show_view_window(ui.ctx());
        self.show_routine_window(ui.ctx());
        self.show_rename_routine_window(ui.ctx());
        self.show_routine_drop_modal(ui.ctx());
        self.show_view_edit_window(ui.ctx());
        self.show_table_comment_window(ui.ctx());
        self.show_rename_window(ui.ctx());
        self.show_group_window(ui.ctx());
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
        self.show_confirm_modal(ui.ctx());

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
                self.show_plan = true;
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
                    crate::db_export::ExportSelection::default(),
                );
            }
        }

        if self.frame_count == 40
            && let Some(path) = self.screenshot_path.clone()
            && !self.screenshot_requested
        {
            self.screenshot_requested = true;
            ui.ctx().request_screenshot(move |image| {
                if let Err(error) = crate::screenshot::save_png(&path, &image) {
                    eprintln!("screenshot failed: {error}");
                }
            });
        }

        if self.smoke && self.frame_count >= 70 && self.export_job.is_none() {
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
    let job = sql_preview_job(&preview_text, font, editor_tokens, wrap_width);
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
    include_system: bool,
) -> String {
    format!(
        "{}|{:?}|{}|{}|{}|{}",
        connection.id,
        scope,
        database.unwrap_or(""),
        query,
        ignore_case,
        include_system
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

fn is_sql_keyword(word: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "ADD", "AFTER", "ALL", "ALTER", "AND", "AS", "ASC", "BEGIN", "BETWEEN", "BY", "CALL",
        "CASCADE", "CASE", "CHECK", "COLLATE", "COLUMN", "COMMIT", "CONSTRAINT", "CREATE",
        "CROSS", "DECLARE", "DEFAULT", "DELETE", "DESC", "DISTINCT", "DROP", "ELSE", "END",
        "EXEC", "EXECUTE", "EXISTS", "FOREIGN", "FROM", "FULL", "FUNCTION", "GO", "GROUP",
        "HAVING", "IF", "IN", "INDEX", "INNER", "INSERT", "INTO", "IS", "JOIN", "KEY",
        "LANGUAGE", "LEFT", "LIKE", "LIMIT", "NOT", "NULL", "OFFSET", "ON", "OR", "ORDER",
        "OUTER", "OUTPUT", "PRIMARY", "PROCEDURE", "REFERENCES", "RETURN", "RETURNS", "RIGHT",
        "ROLLBACK", "SELECT", "SET", "TABLE", "THEN", "TOP", "TRANSACTION", "TRIGGER", "UNION",
        "UNIQUE", "UPDATE", "USE", "VALUES", "VIEW", "WHEN", "WHERE", "WHILE", "WITH",
        "BIT", "INT", "INTEGER", "BIGINT", "SMALLINT", "TINYINT", "DECIMAL", "NUMERIC",
        "FLOAT", "REAL", "DATE", "DATETIME", "TIME", "TIMESTAMP", "VARCHAR", "NVARCHAR",
        "CHAR", "NCHAR", "TEXT", "VARBINARY", "BINARY", "BOOLEAN", "BOOL", "JSON", "XML",
    ];
    let upper = word.to_ascii_uppercase();
    KEYWORDS.contains(&upper.as_str())
}

fn sql_preview_job(
    text: &str,
    font: egui::FontId,
    editor_tokens: &EditorTokens,
    wrap_width: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width.max(80.0);
    let format = |kind: Kind, italics: bool| egui::TextFormat {
        font_id: font.clone(),
        color: editor_tokens.kind(kind),
        line_height: Some(20.0),
        italics,
        ..Default::default()
    };
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        let rest = &text[index..];
        let ch = rest.chars().next().unwrap();
        let (kind, italics) = if rest.starts_with("--") {
            index = text[index..]
                .find('\n')
                .map(|offset| index + offset)
                .unwrap_or(bytes.len());
            (Kind::Comment, true)
        } else if rest.starts_with("/*") {
            index = text[index + 2..]
                .find("*/")
                .map(|offset| index + 2 + offset + 2)
                .unwrap_or(bytes.len());
            (Kind::Comment, true)
        } else if ch == '\'' || ch == '"' {
            let quote = ch;
            index += ch.len_utf8();
            while index < bytes.len() {
                let current = text[index..].chars().next().unwrap();
                index += current.len_utf8();
                if current == quote {
                    if index < bytes.len() && text[index..].starts_with(quote) {
                        index += quote.len_utf8();
                    } else {
                        break;
                    }
                } else if current == '\\' && quote == '\'' && index < bytes.len() {
                    let escaped = text[index..].chars().next().unwrap();
                    index += escaped.len_utf8();
                }
            }
            (Kind::String, false)
        } else if ch.is_alphabetic() || ch == '_' || ch == '@' || ch == '#' {
            index += ch.len_utf8();
            while index < bytes.len() {
                let current = text[index..].chars().next().unwrap();
                if current.is_alphanumeric()
                    || current == '_'
                    || current == '$'
                    || current == '@'
                    || current == '#'
                {
                    index += current.len_utf8();
                } else {
                    break;
                }
            }
            let word = &text[start..index];
            let mut look = index;
            while look < bytes.len() && text[look..].starts_with(' ') {
                look += 1;
            }
            let is_call = look < bytes.len() && text[look..].starts_with('(');
            if is_sql_keyword(word) {
                (Kind::Keyword, false)
            } else if is_call {
                (Kind::Function, false)
            } else {
                (Kind::Plain, false)
            }
        } else if ch.is_ascii_digit() {
            index += ch.len_utf8();
            while index < bytes.len() {
                let current = text[index..].chars().next().unwrap();
                if current.is_ascii_alphanumeric() || current == '.' || current == '_' {
                    index += current.len_utf8();
                } else {
                    break;
                }
            }
            (Kind::Number, false)
        } else if "()[],;.".contains(ch) {
            index += ch.len_utf8();
            (Kind::Punctuation, false)
        } else if "+-*/%=<>!|&^~:".contains(ch) {
            index += ch.len_utf8();
            (Kind::Operator, false)
        } else if ch.is_whitespace() {
            index += ch.len_utf8();
            while index < bytes.len() {
                let current = text[index..].chars().next().unwrap();
                if current.is_whitespace() {
                    index += current.len_utf8();
                } else {
                    break;
                }
            }
            (Kind::Plain, false)
        } else {
            index += ch.len_utf8();
            (Kind::Plain, false)
        };
        job.append(&text[start..index], 0.0, format(kind, italics));
    }
    job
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
    title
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

fn result_block_height(rows: usize) -> f32 {
    (rows as f32 * 24.0 + 40.0).clamp(80.0, 300.0)
}

fn sql_preview(sql: &str, max_chars: usize) -> String {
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
fn group_connections(
    profiles: &[ConnectionProfile],
) -> Vec<(Option<String>, Vec<&ConnectionProfile>)> {
    let mut groups: Vec<(Option<String>, Vec<&ConnectionProfile>)> = Vec::new();
    for profile in profiles {
        let key = profile.group.clone().filter(|group| !group.is_empty());
        if let Some((_, members)) = groups.iter_mut().find(|(group, _)| *group == key) {
            members.push(profile);
        } else {
            groups.push((key, vec![profile]));
        }
    }
    groups.sort_by(|(left, _), (right, _)| match (left, right) {
        (Some(left), Some(right)) => left.to_lowercase().cmp(&right.to_lowercase()),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    groups
}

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
                            &format!("USE {}", crate::metadata::quote_mssql(database)),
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
    section: crate::db_export::ExportSection,
    universe: &[String],
    selection: &mut crate::db_export::ExportSelection,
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

fn show_connection_entry(
    ui: &mut egui::Ui,
    profile: &ConnectionProfile,
    metadata: Option<&Metadata>,
    action: &mut Option<TreeAction>,
    collapsed_nodes: &mut Vec<String>,
    tree_changed: &mut bool,
) {
    let header = format!("{}  ·  {}", profile.name, profile.kind.label());
    let connection_key = format!("connection:{}", profile.id);
    let connection_open = collapsing_is_open(collapsed_nodes, &connection_key, true);
    let tokens = egui_pop_core::theme::Tokens::of(ui.ctx());
    let response = egui::CollapsingHeader::new(header)
        .id_salt(("connection", profile.id))
        .default_open(connection_open)
        .show(ui, |ui| {
            ui.add(egui::Label::new(
                egui::RichText::new(connection_target_label(profile))
                    .weak()
                    .small(),
            ));
            if profile.production {
                ui.colored_label(
                    tokens.status.warning,
                    egui::RichText::new("生产连接").small(),
                );
            }
            ui.add_space(4.0);

            match metadata {
                Some(metadata) => {
                    if let Some(error) = &metadata.error {
                        ui.colored_label(tokens.status.danger, error);
                    }
                    if matches!(profile.kind, ConnectionKind::Mysql | ConnectionKind::Mssql)
                        && !metadata.databases.is_empty()
                    {
                        for database in &metadata.databases {
                            let database = database.as_str();
                            let in_database =
                                |database_name: Option<&str>| database_name == Some(database);
                            let tables = metadata
                                .tables
                                .iter()
                                .filter(|table| in_database(table.database.as_deref()));
                            let views = metadata
                                .views
                                .iter()
                                .filter(|view| in_database(view.database.as_deref()));
                            let header = match metadata.database_status.get(database) {
                                Some(status) if !status.is_empty() => {
                                    format!("{database}  ·  {status}")
                                }
                                _ => database.to_string(),
                            };
                            let database_key = format!("database:{}:{}", profile.id, database);
                            let database_default_open =
                                metadata.current_database.as_deref() == Some(database);
                            let database_open = collapsing_is_open(
                                collapsed_nodes,
                                &database_key,
                                database_default_open,
                            );
                            let group = egui::CollapsingHeader::new(header)
                                .id_salt(("database-group", profile.id, database))
                                .default_open(database_open)
                                .show(ui, |ui| {
                                    if profile.kind == ConnectionKind::Mssql {
                                        let mut schemas = std::collections::BTreeSet::new();
                                        for table in metadata
                                            .tables
                                            .iter()
                                            .chain(metadata.views.iter())
                                            .filter(|table| {
                                                in_database(table.database.as_deref())
                                            })
                                        {
                                            if let Some(schema) = &table.schema {
                                                schemas.insert(schema.clone());
                                            }
                                        }
                                        for routine in metadata.routines.iter().filter(|routine| {
                                            in_database(routine.database.as_deref())
                                        }) {
                                            if let Some(schema) = &routine.schema {
                                                schemas.insert(schema.clone());
                                            }
                                        }
                                        let can_edit =
                                            metadata.current_database.as_deref()
                                                == Some(database);
                                        for schema in schemas {
                                            let schema_key = format!(
                                                "schema:{}:{}:{}",
                                                profile.id, database, schema
                                            );
                                            let schema_open = collapsing_is_open(
                                                collapsed_nodes,
                                                &schema_key,
                                                can_edit,
                                            );
                                            let schema_response =
                                                egui::CollapsingHeader::new(&schema)
                                                .id_salt((
                                                    "schema-group",
                                                    profile.id,
                                                    database,
                                                    &schema,
                                                ))
                                                .default_open(schema_open)
                                                .show(ui, |ui| {
                                                    show_table_group(
                                                        ui,
                                                        &TableGroup {
                                                            connection_id: profile.id,
                                                            kind: profile.kind,
                                                            database: Some(database),
                                                            schema: Some(&schema),
                                                            can_edit,
                                                            label: "表",
                                                            is_view: false,
                                                        },
                                                        metadata
                                                            .tables
                                                            .iter()
                                                            .filter(|table| {
                                                                in_database(
                                                                    table.database.as_deref(),
                                                                ) && table.schema.as_deref()
                                                                    == Some(schema.as_str())
                                                            }),
                                                        action,
                                                    );
                                                    show_table_group(
                                                        ui,
                                                        &TableGroup {
                                                            connection_id: profile.id,
                                                            kind: profile.kind,
                                                            database: Some(database),
                                                            schema: Some(&schema),
                                                            can_edit,
                                                            label: "视图",
                                                            is_view: true,
                                                        },
                                                        metadata
                                                            .views
                                                            .iter()
                                                            .filter(|view| {
                                                                in_database(
                                                                    view.database.as_deref(),
                                                                ) && view.schema.as_deref()
                                                                    == Some(schema.as_str())
                                                            }),
                                                        action,
                                                    );
                                                    show_routine_groups(
                                                        ui,
                                                        profile.id,
                                                        profile.kind,
                                                        Some(database),
                                                        Some(&schema),
                                                        metadata.routines.iter(),
                                                        action,
                                                    );
                                                });
                                            if schema_response.header_response.clicked() {
                                                *tree_changed |= record_collapsing_click(
                                                    collapsed_nodes,
                                                    &schema_key,
                                                    can_edit,
                                                );
                                            }
                                        }
                                        if metadata.tables.iter().all(|table| {
                                            !in_database(table.database.as_deref())
                                        }) && metadata.views.iter().all(|view| {
                                            !in_database(view.database.as_deref())
                                        }) && metadata.routines.iter().all(|routine| {
                                            !in_database(routine.database.as_deref())
                                        }) {
                                            ui.weak("没有表或视图");
                                        }
                                    } else {
                                        show_table_group(
                                            ui,
                                            &TableGroup {
                                                connection_id: profile.id,
                                                kind: profile.kind,
                                                database: Some(database),
                                                schema: None,
                                                can_edit: true,
                                                label: "表",
                                                is_view: false,
                                            },
                                            tables,
                                            action,
                                        );
                                        show_table_group(
                                            ui,
                                            &TableGroup {
                                                connection_id: profile.id,
                                                kind: profile.kind,
                                                database: Some(database),
                                                schema: None,
                                                can_edit: true,
                                                label: "视图",
                                                is_view: true,
                                            },
                                            views,
                                            action,
                                        );
                                        show_routine_groups(
                                            ui,
                                            profile.id,
                                            profile.kind,
                                            Some(database),
                                            None,
                                            metadata.routines.iter(),
                                            action,
                                        );
                                    }
                                });
                            if group.header_response.clicked() {
                                *tree_changed |= record_collapsing_click(
                                    collapsed_nodes,
                                    &database_key,
                                    database_default_open,
                                );
                            }
                            group.header_response.context_menu(|ui| {
                                if profile.kind == ConnectionKind::Mysql
                                    && ui.button("新建视图…").clicked()
                                {
                                    *action = Some(TreeAction::CreateView(
                                        profile.id,
                                        Some(database.to_string()),
                                    ));
                                    ui.close();
                                }
                                if profile.kind == ConnectionKind::Mysql
                                    && ui.button("新建存储过程…").clicked()
                                {
                                    *action = Some(TreeAction::CreateRoutine(
                                        profile.id,
                                        Some(database.to_string()),
                                        None,
                                        RoutineKind::Procedure,
                                    ));
                                    ui.close();
                                }
                                if profile.kind == ConnectionKind::Mysql
                                    && ui.button("新建函数…").clicked()
                                {
                                    *action = Some(TreeAction::CreateRoutine(
                                        profile.id,
                                        Some(database.to_string()),
                                        None,
                                        RoutineKind::Function,
                                    ));
                                    ui.close();
                                }
                                if ui.button("导出此库 SQL…").clicked() {
                                    *action = Some(TreeAction::ExportDatabase(
                                        profile.id,
                                        Some(database.to_string()),
                                    ));
                                    ui.close();
                                }
                            });
                        }
                    } else {
                        show_table_group(
                            ui,
                            &TableGroup {
                                connection_id: profile.id,
                                kind: profile.kind,
                                database: None,
                                schema: None,
                                can_edit: true,
                                label: "表",
                                is_view: false,
                            },
                            metadata.tables.iter(),
                            action,
                        );
                        show_table_group(
                            ui,
                            &TableGroup {
                                connection_id: profile.id,
                                kind: profile.kind,
                                database: None,
                                schema: None,
                                can_edit: true,
                                label: "视图",
                                is_view: true,
                            },
                            metadata.views.iter(),
                            action,
                        );
                        if metadata.tables.is_empty()
                            && metadata.views.is_empty()
                            && metadata.error.is_none()
                        {
                            ui.weak("没有表或视图");
                        }
                    }
                }
                None if matches!(
                    profile.kind,
                    ConnectionKind::Mysql | ConnectionKind::Mssql
                ) =>
                {
                    ui.weak(format!("{} 查询已可用；对象树待接入", profile.kind.label()));
                }
                None => {
                    ui.weak("元数据加载中…");
                }
            }
        });
    if response.header_response.clicked() {
        *tree_changed |= record_collapsing_click(collapsed_nodes, &connection_key, true);
    }

    response.header_response.context_menu(|ui| {
        if ui.button("新建查询").clicked() {
            *action = Some(TreeAction::NewTab(profile.id));
            ui.close();
        }
        if ui.button("新建表…").clicked() {
            *action = Some(TreeAction::CreateTable(profile.id));
            ui.close();
        }
        if ui.button("新建视图…").clicked() {
            let database = metadata.and_then(|metadata| metadata.current_database.clone());
            *action = Some(TreeAction::CreateView(profile.id, database));
            ui.close();
        }
        if matches!(profile.kind, ConnectionKind::Mysql | ConnectionKind::Mssql) {
            if ui.button("新建存储过程…").clicked() {
                let database = metadata.and_then(|metadata| metadata.current_database.clone());
                let schema = metadata.and_then(|metadata| metadata.current_schema.clone());
                *action = Some(TreeAction::CreateRoutine(
                    profile.id,
                    database,
                    schema,
                    RoutineKind::Procedure,
                ));
                ui.close();
            }
            if ui.button("新建函数…").clicked() {
                let database = metadata.and_then(|metadata| metadata.current_database.clone());
                let schema = metadata.and_then(|metadata| metadata.current_schema.clone());
                *action = Some(TreeAction::CreateRoutine(
                    profile.id,
                    database,
                    schema,
                    RoutineKind::Function,
                ));
                ui.close();
            }
        }
        if ui.button("刷新对象树").clicked() {
            *action = Some(TreeAction::Refresh(profile.id));
            ui.close();
        }
        if ui.button("导出数据库 SQL…").clicked() {
            *action = Some(TreeAction::ExportDatabase(profile.id, None));
            ui.close();
        }
        if profile.kind == ConnectionKind::Mysql && ui.button("导出用户与权限…").clicked() {
            *action = Some(TreeAction::ExportMysqlUsers(profile.id));
            ui.close();
        }
        ui.separator();
        if ui.button("重命名…").clicked() {
            *action = Some(TreeAction::Rename(profile.id));
            ui.close();
        }
        if ui.button("分组…").clicked() {
            *action = Some(TreeAction::Group(profile.id));
            ui.close();
        }
        if matches!(profile.kind, ConnectionKind::Mysql | ConnectionKind::Mssql)
            && ui.button("连接设置…").clicked()
        {
            *action = Some(TreeAction::EditServer(profile.id));
            ui.close();
        }
        if profile.kind == ConnectionKind::Mssql && ui.button("SQL Server Agent…").clicked() {
            *action = Some(TreeAction::ShowAgent(profile.id));
            ui.close();
        }
        if ui.button("复制连接").clicked() {
            *action = Some(TreeAction::Duplicate(profile.id));
            ui.close();
        }
        if ui.button("复制地址").clicked() {
            ui.ctx().copy_text(connection_target_label(profile));
            ui.close();
        }
        if ui.button("测试连接").clicked() {
            *action = Some(TreeAction::TestConnection(profile.id));
            ui.close();
        }
        if ui.button("导出连接配置…").clicked() {
            *action = Some(TreeAction::ExportConnections);
            ui.close();
        }
        ui.separator();
        if ui
            .button(if profile.production {
                "取消生产标记"
            } else {
                "标记为生产连接"
            })
            .clicked()
        {
            *action = Some(TreeAction::ToggleProduction(profile.id));
            ui.close();
        }
        if ui.button("移除连接").clicked() {
            *action = Some(TreeAction::Remove(profile.id));
            ui.close();
        }
    });

    let header = &response.header_response;
    header.dnd_set_drag_payload(profile.id);
    if let Some(id) = header.dnd_release_payload::<u64>() {
        *action = Some(TreeAction::MoveToGroup(*id, profile.group.clone()));
    }
}

struct TableGroup<'a> {
    connection_id: u64,
    kind: ConnectionKind,
    database: Option<&'a str>,
    schema: Option<&'a str>,
    /// MSSQL structural actions are limited to the current database.
    can_edit: bool,
    label: &'a str,
    is_view: bool,
}

fn show_table_group<'a, I>(
    ui: &mut egui::Ui,
    group: &TableGroup<'_>,
    tables: I,
    action: &mut Option<TreeAction>,
) where
    I: IntoIterator<Item = &'a TableMeta>,
{
    let tables = tables.into_iter().collect::<Vec<_>>();
    if tables.is_empty() {
        return;
    }
    let TableGroup {
        connection_id,
        kind,
        database,
        schema,
        can_edit,
        label,
        is_view,
    } = *group;
    egui::CollapsingHeader::new(format!("{label} ({})", tables.len()))
        .id_salt((connection_id, database, schema, label))
        .default_open(true)
        .show(ui, |ui| {
            for table in tables {
                let table_ref = TableRef {
                    database: table.database.clone(),
                    schema: table.schema.clone(),
                    name: table.name.clone(),
                };
                let table_id = ui.make_persistent_id((
                    connection_id,
                    database,
                    schema,
                    label,
                    &table.name,
                ));
                let (_, label_response, _) =
                    egui::collapsing_header::CollapsingState::load_with_default_open(
                        ui.ctx(),
                        table_id,
                        std::env::var_os("DBCRAFT_EXPAND_TABLES").is_some(),
                    )
                    .show_header(ui, |ui| {
                        ui.add(egui::Label::new(&table.name).sense(egui::Sense::click()))
                    })
                    .body(|ui| {
                        for column in &table.columns {
                            let column_row = ui.horizontal(|ui| {
                                if column.primary_key {
                                    ui.weak("PK");
                                }
                                if column.auto_increment {
                                    ui.weak("AUTO");
                                }
                                ui.label(&column.name);
                                ui.weak(&column.data_type);
                                if let Some(comment) = &column.comment {
                                    ui.weak(format!("· {comment}"));
                                }
                            });
                            if can_edit {
                                column_row.response.context_menu(|ui| {
                                    if ui.button("编辑列属性…").clicked() {
                                        *action = Some(TreeAction::EditColumn(
                                            connection_id,
                                            table_ref.clone(),
                                            column.clone(),
                                        ));
                                        ui.close();
                                    }
                                });
                            }
                        }
                        if !table.indexes.is_empty() {
                            egui::CollapsingHeader::new(format!("索引 ({})", table.indexes.len()))
                                .id_salt((
                                    connection_id,
                                    database,
                                    schema,
                                    label,
                                    &table.name,
                                    "indexes",
                                ))
                                .show(ui, |ui| {
                                    for index in &table.indexes {
                                        let row = ui.horizontal(|ui| {
                                            if index.unique {
                                                ui.weak("UNIQUE");
                                            }
                                            ui.label(&index.name);
                                            ui.weak(index.columns.join(", "));
                                            if index.primary {
                                                ui.weak("PK");
                                            }
                                        });
                                        if can_edit && index.droppable {
                                            row.response.context_menu(|ui| {
                                                if ui.button("编辑索引…").clicked() {
                                                    *action = Some(TreeAction::EditIndex(
                                                        connection_id,
                                                        table_ref.clone(),
                                                        index.clone(),
                                                    ));
                                                    ui.close();
                                                }
                                                if ui.button("删除索引…").clicked() {
                                                    *action = Some(TreeAction::DropIndex(
                                                        connection_id,
                                                        table_ref.clone(),
                                                        index.name.clone(),
                                                    ));
                                                    ui.close();
                                                }
                                            });
                                        }
                                    }
                                });
                        }
                        if !table.foreign_keys.is_empty() {
                            egui::CollapsingHeader::new(format!(
                                "外键 ({})",
                                table.foreign_keys.len()
                            ))
                            .id_salt((
                                connection_id,
                                database,
                                schema,
                                label,
                                &table.name,
                                "foreign-keys",
                            ))
                            .show(ui, |ui| {
                                for foreign_key in &table.foreign_keys {
                                    let row = ui.horizontal(|ui| {
                                        ui.label(&foreign_key.name);
                                        ui.weak(format!(
                                            "({}) → {}({})",
                                            foreign_key.columns.join(", "),
                                            foreign_key.referenced_table,
                                            foreign_key.referenced_columns.join(", ")
                                        ));
                                    });
                                    if can_edit && kind != ConnectionKind::Sqlite {
                                        row.response.context_menu(|ui| {
                                            if ui.button("编辑外键…").clicked() {
                                                *action = Some(TreeAction::EditForeignKey(
                                                    connection_id,
                                                    table_ref.clone(),
                                                    foreign_key.clone(),
                                                ));
                                                ui.close();
                                            }
                                            if ui.button("删除外键…").clicked() {
                                                *action = Some(TreeAction::DropForeignKey(
                                                    connection_id,
                                                    table_ref.clone(),
                                                    foreign_key.name.clone(),
                                                ));
                                                ui.close();
                                            }
                                        });
                                    }
                                    ui.weak(format!(
                                        "ON DELETE {} · ON UPDATE {}",
                                        foreign_key.on_delete, foreign_key.on_update
                                    ));
                                }
                            });
                        }
                        if !table.check_constraints.is_empty() {
                            egui::CollapsingHeader::new(format!(
                                "CHECK 约束 ({})",
                                table.check_constraints.len()
                            ))
                            .id_salt((
                                connection_id,
                                database,
                                schema,
                                label,
                                &table.name,
                                "checks",
                            ))
                            .default_open(std::env::var_os("DBCRAFT_EXPAND_TABLES").is_some())
                            .show(ui, |ui| {
                                for check in &table.check_constraints {
                                    let row = ui.horizontal(|ui| {
                                        ui.label(&check.name);
                                        ui.weak(&check.expression);
                                    });
                                    if can_edit && kind != ConnectionKind::Sqlite {
                                        row.response.context_menu(|ui| {
                                            if ui.button("删除 CHECK 约束…").clicked() {
                                                *action = Some(TreeAction::DropCheck(
                                                    connection_id,
                                                    table_ref.clone(),
                                                    check.name.clone(),
                                                ));
                                                ui.close();
                                            }
                                        });
                                    }
                                }
                            });
                        }
                        if !table.triggers.is_empty() {
                            egui::CollapsingHeader::new(format!(
                                "触发器 ({})",
                                table.triggers.len()
                            ))
                            .id_salt((
                                connection_id,
                                database,
                                schema,
                                label,
                                &table.name,
                                "triggers",
                            ))
                            .default_open(std::env::var_os("DBCRAFT_EXPAND_TABLES").is_some())
                            .show(ui, |ui| {
                                for trigger in &table.triggers {
                                    let summary =
                                        format!("{} {}", trigger.timing, trigger.events);
                                    let row = ui.horizontal(|ui| {
                                        ui.label(&trigger.name);
                                        ui.weak(summary.trim());
                                    });
                                    row.response.context_menu(|ui| {
                                        if ui.button("查看定义").clicked() {
                                            *action = Some(TreeAction::ShowTrigger(
                                                connection_id,
                                                table_ref.clone(),
                                                trigger.name.clone(),
                                            ));
                                            ui.close();
                                        }
                                        if can_edit && ui.button("删除触发器…").clicked() {
                                            *action = Some(TreeAction::DropTrigger(
                                                connection_id,
                                                table_ref.clone(),
                                                trigger.name.clone(),
                                            ));
                                            ui.close();
                                        }
                                    });
                                }
                            });
                        }
                    });
                let response = label_response.inner;
                response.clone().context_menu(|ui| {
                    if supports_table_page(kind) && ui.button("查看表数据").clicked() {
                        *action = Some(TreeAction::TableData(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if ui.button("查询前 100 行").clicked() {
                        *action = Some(TreeAction::QueryTable(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if supports_ddl(kind) && ui.button("查看 SQL").clicked() {
                        *action = Some(TreeAction::ShowDdl(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if is_view && ui.button("编辑视图定义…").clicked() {
                        *action = Some(TreeAction::EditView(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("新建索引…").clicked() {
                        *action = Some(TreeAction::CreateIndex(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("添加列…").clicked() {
                        *action = Some(TreeAction::AddColumn(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("删除列…").clicked() {
                        *action = Some(TreeAction::DropColumn(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("重命名列…").clicked() {
                        *action = Some(TreeAction::RenameColumn(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("修改列类型…").clicked() {
                        *action = Some(TreeAction::ModifyColumn(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("新建外键…").clicked() {
                        *action = Some(TreeAction::AddForeignKey(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("新建 CHECK 约束…").clicked() {
                        *action = Some(TreeAction::AddCheck(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("新建触发器…").clicked() {
                        *action = Some(TreeAction::CreateTrigger(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view
                        && kind != ConnectionKind::Sqlite
                        && ui.button("编辑表注释…").clicked()
                    {
                        *action = Some(TreeAction::EditTableComment(
                            connection_id,
                            table_ref.clone(),
                        ));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("重命名表…").clicked() {
                        *action = Some(TreeAction::RenameTable(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit
                        && !is_view
                        && kind == ConnectionKind::Sqlite
                        && ui.button("重建表…").clicked()
                    {
                        *action = Some(TreeAction::RebuildTable(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if can_edit && !is_view && ui.button("清空表…").clicked() {
                        *action = Some(TreeAction::TruncateTable(connection_id, table_ref.clone()));
                        ui.close();
                    }
                    if ui.button("复制名称").clicked() {
                        ui.ctx().copy_text(table.name.clone());
                        ui.close();
                    }
                    if ui.button("复制限定名").clicked() {
                        ui.ctx().copy_text(quote_qualified_table(
                            kind,
                            table.database.as_deref(),
                            table.schema.as_deref(),
                            &table.name,
                        ));
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(if is_view {
                            "删除视图…"
                        } else {
                            "删除表…"
                        })
                        .clicked()
                    {
                        *action = Some(TreeAction::DropObject(
                            connection_id,
                            table_ref.clone(),
                            is_view,
                        ));
                        ui.close();
                    }
                });
                if response.double_clicked() {
                    *action = Some(if is_view {
                        TreeAction::ShowDdl(connection_id, table_ref.clone())
                    } else if supports_table_page(kind) {
                        TreeAction::TableData(connection_id, table_ref.clone())
                    } else {
                        TreeAction::QueryTable(connection_id, table_ref.clone())
                    });
                } else if response.clicked() {
                    *action = Some(if is_view {
                        TreeAction::ShowDdl(connection_id, table_ref.clone())
                    } else {
                        TreeAction::QueryTable(connection_id, table_ref.clone())
                    });
                }
            }
        });
}

fn show_routine_groups<'a, I>(
    ui: &mut egui::Ui,
    connection_id: u64,
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    routines: I,
    action: &mut Option<TreeAction>,
) where
    I: IntoIterator<Item = &'a RoutineMeta>,
{
    let routines: Vec<&RoutineMeta> = routines
        .into_iter()
        .filter(|routine| {
            routine.database.as_deref() == database && routine.schema.as_deref() == schema
        })
        .collect();
    for routine_kind in [RoutineKind::Procedure, RoutineKind::Function] {
        let entries: Vec<&RoutineMeta> = routines
            .iter()
            .copied()
            .filter(|routine| routine.kind == routine_kind)
            .collect();
        if entries.is_empty() {
            continue;
        }
        egui::CollapsingHeader::new(format!("{} ({})", routine_kind.label(), entries.len()))
            .id_salt((connection_id, database, schema, "routines", routine_kind.label()))
            .default_open(std::env::var_os("DBCRAFT_EXPAND_ROUTINES").is_some())
            .show(ui, |ui| {
                for routine in entries {
                    let routine_ref = RoutineRef {
                        database: routine.database.clone(),
                        schema: routine.schema.clone(),
                        name: routine.name.clone(),
                        kind: routine.kind,
                    };
                    let response = ui.label(&routine.name);
                    response.clone().context_menu(|ui| {
                        if ui.button("查看定义").clicked() {
                            *action = Some(TreeAction::ShowRoutine(
                                connection_id,
                                routine_ref.clone(),
                            ));
                            ui.close();
                        }
                        if ui.button("生成调用 SQL").clicked() {
                            *action = Some(TreeAction::CallRoutine(
                                connection_id,
                                routine_ref.clone(),
                            ));
                            ui.close();
                        }
                        if ui.button("重命名…").clicked() {
                            *action = Some(TreeAction::RenameRoutine(
                                connection_id,
                                routine_ref.clone(),
                            ));
                            ui.close();
                        }
                        if ui.button("复制名称").clicked() {
                            ui.ctx().copy_text(routine.name.clone());
                            ui.close();
                        }
                        if ui.button("复制限定名").clicked() {
                            ui.ctx().copy_text(quote_qualified_table(
                                kind,
                                routine.database.as_deref(),
                                routine.schema.as_deref(),
                                &routine.name,
                            ));
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .button(egui::RichText::new("删除…").color(egui::Color32::from_rgb(230, 120, 120)))
                            .clicked()
                        {
                            *action = Some(TreeAction::DropRoutine(
                                connection_id,
                                routine_ref.clone(),
                            ));
                            ui.close();
                        }
                    });
                    if response.double_clicked() {
                        *action = Some(TreeAction::ShowRoutine(
                            connection_id,
                            routine_ref,
                        ));
                    }
                }
            });
    }
}

fn find_definition(metadata: &Metadata, word: &str) -> Option<DefinitionTarget> {
    let current = metadata.current_database.as_deref();
    let table = metadata
        .tables
        .iter()
        .chain(metadata.views.iter())
        .find(|table| {
            table.name.eq_ignore_ascii_case(word) && table.database.as_deref() == current
        })
        .or_else(|| {
            metadata
                .tables
                .iter()
                .chain(metadata.views.iter())
                .find(|table| table.name.eq_ignore_ascii_case(word))
        })
        .or_else(|| {
            metadata
                .tables
                .iter()
                .find(|table| {
                    table.database.as_deref() == current
                        && table
                            .columns
                            .iter()
                            .any(|column| column.name.eq_ignore_ascii_case(word))
                })
                .or_else(|| {
                    metadata.tables.iter().find(|table| {
                        table
                            .columns
                            .iter()
                            .any(|column| column.name.eq_ignore_ascii_case(word))
                    })
                })
        });
    if let Some(table) = table {
        return Some(DefinitionTarget::Table(TableRef {
            database: table.database.clone(),
            schema: table.schema.clone(),
            name: table.name.clone(),
        }));
    }

    metadata
        .find_routine(
            metadata.current_database.as_deref(),
            metadata.current_schema.as_deref(),
            word,
        )
        .or_else(|| {
            metadata.routines.iter().find(|routine| {
                routine.name.eq_ignore_ascii_case(word)
                    && routine.database.as_deref() == current
            })
        })
        .or_else(|| {
            metadata
                .routines
                .iter()
                .find(|routine| routine.name.eq_ignore_ascii_case(word))
        })
        .map(|routine| {
            DefinitionTarget::Routine(RoutineRef {
                database: routine.database.clone(),
                schema: routine.schema.clone(),
                name: routine.name.clone(),
                kind: routine.kind,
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

/// Generates an estimated plan for one statement using the engine's EXPLAIN
/// facility.
fn explain_statement(
    session: &dyn Session,
    kind: ConnectionKind,
    statement: &str,
) -> Result<PlanView, String> {
    if kind == ConnectionKind::Mssql {
        return match session.estimated_plans(statement) {
            Ok(plans) => {
                let xml = plans.join("\n");
                PlanView::from_mssql_showplan_xml(&xml)
            }
            Err(error) => Err(error.to_string()),
        };
    }
    let explain = match kind {
        ConnectionKind::Mysql => format!("EXPLAIN FORMAT=JSON {statement}"),
        _ => format!("EXPLAIN QUERY PLAN {statement}"),
    };
    match session.execute(&explain, 5_000) {
        Ok(result) => {
            if kind == ConnectionKind::Mysql {
                result
                    .rows
                    .first()
                    .and_then(|row| row.first())
                    .map(|value| value.display())
                    .ok_or_else(|| "EXPLAIN 没有返回 JSON".to_string())
                    .and_then(|json| PlanView::from_mysql_json(&json))
            } else {
                Ok(PlanView::from_rows(&result.rows))
            }
        }
        Err(error) => Err(error.to_string()),
    }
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

fn format_sql(sql: &str) -> String {
    let options = sqlformat::FormatOptions {
        indent: sqlformat::Indent::Spaces(4),
        uppercase: Some(true),
        dialect: sqlformat::Dialect::Generic,
        ..Default::default()
    };
    sqlformat::format(sql, &sqlformat::QueryParams::None, &options)
}

fn sqlite_rowid_column(target: &str, table: &TableRef, columns: &[ColumnMeta]) -> Option<String> {
    let session = SqliteSession::open(target).ok()?;
    let qualified = quote_qualified_table(
        ConnectionKind::Sqlite,
        table.database.as_deref(),
        None,
        &table.name,
    );
    for candidate in ["rowid", "_rowid_", "oid"] {
        if columns
            .iter()
            .any(|column| column.name.eq_ignore_ascii_case(candidate))
        {
            continue;
        }
        if session
            .execute(&format!("SELECT {candidate} FROM {qualified} LIMIT 0"), 1)
            .is_ok()
        {
            return Some(candidate.to_string());
        }
    }
    None
}

#[cfg(test)]
fn table_sql(
    kind: ConnectionKind,
    table: &TableRef,
    page: usize,
    page_size: usize,
    raw_filter: &str,
    filters: &[ColumnFilter],
    sort: &[SortSpec],
) -> (String, Vec<DbValue>) {
    table_sql_with_rowid(
        kind,
        table,
        page,
        page_size,
        raw_filter,
        filters,
        sort,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn table_sql_with_rowid(
    kind: ConnectionKind,
    table: &TableRef,
    page: usize,
    page_size: usize,
    raw_filter: &str,
    filters: &[ColumnFilter],
    sort: &[SortSpec],
    rowid: Option<&str>,
) -> (String, Vec<DbValue>) {
    let mut conditions = Vec::new();
    let mut params = Vec::new();

    if !raw_filter.trim().is_empty() {
        conditions.push(format!("({})", raw_filter.trim()));
    }
    for filter in filters {
        let column = quote_identifier_for(kind, &filter.column);
        if filter.op.needs_value() {
            if filter.value.trim().is_empty() && is_numeric_type(&filter.data_type) {
                continue;
            }
            let value = if filter.op == FilterOp::Contains {
                DbValue::Text(like_pattern(&filter.value))
            } else {
                parse_filter_value(&filter.value, &filter.data_type)
            };
            params.push(value);
        }
        conditions.push(filter.op.sql(&column));
    }

    let mut sql = match rowid {
        Some(column) => format!(
            "SELECT *, {column}\nFROM {}\n",
            quote_table_ref(kind, table)
        ),
        None => format!("SELECT *\nFROM {}\n", quote_table_ref(kind, table)),
    };
    if !conditions.is_empty() {
        sql.push_str("WHERE ");
        sql.push_str(&conditions.join(" AND "));
        sql.push('\n');
    }
    if !sort.is_empty() {
        sql.push_str("ORDER BY ");
        for (index, spec) in sort.iter().enumerate() {
            if index > 0 {
                sql.push_str(", ");
            }
            sql.push_str(&quote_identifier_for(kind, &spec.column));
            if spec.descending {
                sql.push_str(" DESC");
            }
        }
        sql.push('\n');
    }
    match kind {
        ConnectionKind::Mssql => {
            if sort.is_empty() {
                sql.push_str("ORDER BY (SELECT NULL)\n");
            }
            sql.push_str(&format!(
                "OFFSET {} ROWS\nFETCH NEXT {} ROWS ONLY;\n",
                page * page_size,
                page_size
            ));
        }
        _ => sql.push_str(&format!(
            "LIMIT {} OFFSET {};\n",
            page_size,
            page * page_size
        )),
    }
    (sql, params)
}

fn parse_index_columns(input: &str) -> Vec<String> {
    input
        .split(',')
        .map(|column| {
            column
                .trim()
                .trim_matches(|character| matches!(character, '"' | '`' | '[' | ']'))
                .trim()
                .to_string()
        })
        .filter(|column| !column.is_empty())
        .collect()
}

#[cfg(test)]
fn create_index_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    columns: &[String],
    unique: bool,
) -> Result<String, String> {
    create_index_sql_with_options(
        kind, database, schema, table, name, columns, unique, &[], None,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_index_sql_with_options(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    columns: &[String],
    unique: bool,
    included: &[String],
    filter: Option<&str>,
) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("索引名不能为空".into());
    }
    if columns.is_empty() {
        return Err("至少需要一列".into());
    }
    let mut sql = format!(
        "CREATE {}INDEX {} ON {} ({})",
        if unique { "UNIQUE " } else { "" },
        quote_identifier_for(kind, name.trim()),
        quote_qualified_table(kind, database, schema, table),
        columns
            .iter()
            .map(|column| quote_identifier_for(kind, column))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if kind == ConnectionKind::Mssql {
        if !included.is_empty() {
            sql.push_str(" INCLUDE (");
            sql.push_str(
                &included
                    .iter()
                    .map(|column| quote_identifier_for(kind, column))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            sql.push(')');
        }
        if let Some(filter) = filter.map(str::trim).filter(|filter| !filter.is_empty()) {
            sql.push_str(" WHERE ");
            sql.push_str(filter);
        }
    }
    sql.push(';');
    Ok(sql)
}

fn drop_index_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
) -> String {
    let index = quote_identifier_for(kind, name);
    match kind {
        ConnectionKind::Sqlite => format!("DROP INDEX IF EXISTS {index};"),
        ConnectionKind::Mysql => {
            format!(
                "DROP INDEX {index} ON {};",
                quote_qualified_table(kind, database, schema, table)
            )
        }
        ConnectionKind::Mssql => format!(
            "DROP INDEX IF EXISTS {index} ON {};",
            quote_qualified_table(kind, database, schema, table)
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn add_column_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    data_type: &str,
    not_null: bool,
    default_value: &str,
) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("列名不能为空".into());
    }
    if data_type.trim().is_empty() {
        return Err("列类型不能为空".into());
    }
    let action = if kind == ConnectionKind::Mssql {
        "ADD"
    } else {
        "ADD COLUMN"
    };
    let mut sql = format!(
        "ALTER TABLE {} {action} {} {}",
        quote_qualified_table(kind, database, schema, table),
        quote_identifier_for(kind, name.trim()),
        data_type.trim()
    );
    if not_null {
        sql.push_str(" NOT NULL");
    }
    if !default_value.trim().is_empty() {
        sql.push_str(" DEFAULT ");
        sql.push_str(default_value.trim());
    }
    sql.push(';');
    Ok(sql)
}

/// Returns the snippet short name before the cursor, the selection to replace
/// and the text currently selected.
fn snippet_word(editor: &EditorState) -> Option<(Selection, String, String)> {
    let selection = editor.selection();
    let text = editor.text();
    let line = text.split('\n').nth(selection.head.line)?;
    let chars: Vec<char> = line.chars().collect();
    let col = selection.head.col.min(chars.len());
    let mut start = col;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    if start == col {
        return None;
    }
    if start > 0 && chars[start - 1] == '.' {
        return None;
    }
    let word: String = chars[start..col].iter().collect();
    let selected = if selection.is_empty() {
        String::new()
    } else {
        editor.selected_text()
    };
    let replace = if selection.is_empty() {
        Selection::new(Pos::new(selection.head.line, start), selection.head)
    } else {
        selection
    };
    Some((replace, selected, word))
}

fn find_snippet<'a>(
    custom: &'a [CustomSnippet],
    dialect: Dialect,
    name: &str,
) -> Option<&'a str> {
    custom
        .iter()
        .find(|snippet| snippet.name.eq_ignore_ascii_case(name))
        .map(|snippet| snippet.body.as_str())
        .or_else(|| dbcraft_sql::builtin_snippet(dialect, name))
}

/// Expands `{{selection}}` and returns the text plus every `{{cursor}}`
/// position (as character offsets in the cleaned text).
fn expand_snippet(body: &str, selected: &str) -> (String, Vec<usize>) {
    let expanded = body.replace("{{selection}}", selected);
    let mut cleaned = String::new();
    let mut cursors = Vec::new();
    let mut rest = expanded.as_str();
    while let Some(position) = rest.find("{{cursor}}") {
        cleaned.push_str(&rest[..position]);
        cursors.push(cleaned.chars().count());
        rest = &rest[position + "{{cursor}}".len()..];
    }
    cleaned.push_str(rest);
    (cleaned, cursors)
}

fn pos_to_char_index(text: &str, position: Pos) -> usize {
    let mut index = 0;
    for (line_number, line) in text.split('\n').enumerate() {
        if line_number == position.line {
            return index + position.col.min(line.chars().count());
        }
        index += line.chars().count() + 1;
    }
    index
}

fn char_index_to_pos(text: &str, target: usize) -> Pos {
    let mut line = 0;
    let mut column = 0;
    for (index, character) in text.chars().enumerate() {
        if index >= target {
            return Pos::new(line, column);
        }
        if character == '\n' {
            line += 1;
            column = 0;
        } else {
            column += 1;
        }
    }
    Pos::new(line, column)
}

fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

struct SqliteRebuildPlan {
    statements: Vec<String>,
    copy_columns: Vec<String>,
    temp_table: String,
}

/// Splits a SQLite `CREATE TABLE` into the body inside the outer parentheses
/// and any table options after it (`WITHOUT ROWID`, `STRICT`).
fn sqlite_create_table_parts(sql: &str) -> Option<(String, String)> {
    let trimmed = sql.trim();
    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("CREATE VIRTUAL TABLE") {
        return None;
    }
    let open = find_unquoted_open_paren(trimmed)?;
    if upper[..open].contains(" AS SELECT") || upper[..open].contains(" AS WITH") {
        return None;
    }
    let mut depth = 0usize;
    let mut quote = None;
    let mut close = None;
    for (offset, character) in trimmed[open..].char_indices() {
        if let Some(expected) = quote {
            if character == expected {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' | '`' => quote = Some(character),
            '[' => quote = Some(']'),
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let body = trimmed[open + 1..close].trim().to_string();
    let suffix = trimmed[close + 1..]
        .trim()
        .trim_end_matches(';')
        .trim()
        .to_string();
    Some((body, suffix))
}

fn find_unquoted_open_paren(sql: &str) -> Option<usize> {
    let mut quote = None;
    for (index, character) in sql.char_indices() {
        if let Some(expected) = quote {
            if character == expected {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' | '`' => quote = Some(character),
            '[' => quote = Some(']'),
            '(' => return Some(index),
            _ => {}
        }
    }
    None
}

/// Splits the column / constraint list on commas that are not inside a
/// parenthesis, a string literal or a quoted identifier.
fn sqlite_definition_segments(body: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote = None;
    for character in body.chars() {
        if let Some(expected) = quote {
            current.push(character);
            if character == expected {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' | '`' => {
                quote = Some(character);
                current.push(character);
            }
            '[' => {
                quote = Some(']');
                current.push(character);
            }
            '(' => {
                depth += 1;
                current.push(character);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            ',' if depth == 0 => {
                segments.push(std::mem::take(&mut current).trim().to_string());
            }
            _ => current.push(character),
        }
    }
    if !current.trim().is_empty() {
        segments.push(current.trim().to_string());
    }
    segments
}

/// Returns the column name of one definition segment, or `None` for table
/// constraints, generated columns and anything else that cannot be copied by
/// a plain `INSERT ... SELECT`.
fn sqlite_column_name(segment: &str) -> Option<String> {
    let trimmed = segment.trim_start();
    let upper = trimmed.to_ascii_uppercase();
    if ["CONSTRAINT ", "PRIMARY ", "UNIQUE ", "CHECK ", "FOREIGN "]
        .iter()
        .any(|keyword| upper.starts_with(keyword))
    {
        return None;
    }
    if upper.contains("GENERATED") || upper.contains(" AS ") {
        return None;
    }
    let first = trimmed.chars().next()?;
    if matches!(first, '"' | '\'' | '`' | '[') {
        let close = if first == '[' { ']' } else { first };
        let rest = &trimmed[first.len_utf8()..];
        let end = rest.find(close)?;
        Some(rest[..end].to_string())
    } else {
        trimmed
            .split_whitespace()
            .next()
            .map(|name| name.trim_end_matches('(').to_string())
    }
}

fn sqlite_copy_columns(body: &str) -> Vec<String> {
    sqlite_definition_segments(body)
        .iter()
        .filter_map(|segment| sqlite_column_name(segment))
        .collect()
}

fn sqlite_rebuild_preview(table: &str, body: &str, suffix: &str) -> Result<String, String> {
    let columns = sqlite_copy_columns(body);
    if body.trim().is_empty() {
        return Err("列定义不能为空".into());
    }
    if columns.is_empty() {
        return Err("新表没有可识别的列".into());
    }
    let temp = format!("__dbcraft_rebuild_{table}");
    let mut create = format!("CREATE TABLE {} ({})", quote_identifier(&temp), body.trim());
    if !suffix.is_empty() {
        create.push(' ');
        create.push_str(suffix.trim());
    }
    let list = columns
        .iter()
        .map(|column| quote_identifier(column))
        .collect::<Vec<_>>()
        .join(", ");
    Ok([
        create,
        format!(
            "INSERT INTO {} ({list}) SELECT {list} FROM {};",
            quote_identifier(&temp),
            quote_identifier(table)
        ),
        format!("DROP TABLE {};", quote_identifier(table)),
        format!(
            "ALTER TABLE {} RENAME TO {};",
            quote_identifier(&temp),
            quote_identifier(table)
        ),
        "-- 索引与触发器按原定义重建".to_string(),
    ]
    .join("\n"))
}

/// Builds the statements for SQLite's recommended table-rebuild sequence:
/// create a new table, copy the shared columns, drop the old table, rename the
/// new one, then recreate its indexes and triggers.
fn sqlite_rebuild_plan(
    session: &dyn Session,
    table: &str,
    body: &str,
    suffix: &str,
) -> Result<SqliteRebuildPlan, String> {
    let new_columns = sqlite_copy_columns(body);
    if new_columns.is_empty() {
        return Err("新表没有可识别的列".into());
    }
    let source = session
        .query_params(
            "SELECT name FROM pragma_table_info(?1)",
            &[DbValue::Text(table.to_string())],
            10_000,
        )
        .map_err(|error| error.to_string())?;
    let source: Vec<String> = source
        .rows
        .iter()
        .filter_map(|row| match row.first() {
            Some(DbValue::Text(name)) => Some(name.clone()),
            _ => None,
        })
        .collect();
    if source.is_empty() {
        return Err("无法读取原表列信息".into());
    }
    let copy_columns: Vec<String> = new_columns
        .into_iter()
        .filter(|column| {
            source
                .iter()
                .any(|source| source.eq_ignore_ascii_case(column))
        })
        .collect();
    if copy_columns.is_empty() {
        return Err("新旧表没有同名可复制的列，重建会丢失数据".into());
    }

    let mut temp_table = format!("__dbcraft_rebuild_{table}");
    let mut attempt = 0;
    while !session
        .query_params(
            "SELECT 1 FROM sqlite_schema WHERE name = ?1",
            &[DbValue::Text(temp_table.clone())],
            1,
        )
        .map_err(|error| error.to_string())?
        .rows
        .is_empty()
    {
        attempt += 1;
        temp_table = format!("__dbcraft_rebuild_{table}_{attempt}");
    }

    let mut create = format!(
        "CREATE TABLE {} ({}) ",
        quote_identifier(&temp_table),
        body.trim()
    );
    create = create.trim_end().to_string();
    if !suffix.is_empty() {
        create.push(' ');
        create.push_str(suffix.trim());
    }
    let mut statements = vec![create];
    let list = copy_columns
        .iter()
        .map(|column| quote_identifier(column))
        .collect::<Vec<_>>()
        .join(", ");
    statements.push(format!(
        "INSERT INTO {} ({list}) SELECT {list} FROM {}",
        quote_identifier(&temp_table),
        quote_identifier(table)
    ));
    statements.push(format!("DROP TABLE {}", quote_identifier(table)));
    statements.push(format!(
        "ALTER TABLE {} RENAME TO {}",
        quote_identifier(&temp_table),
        quote_identifier(table)
    ));

    let dependents = session
        .query_params(
            "SELECT sql FROM sqlite_schema \
             WHERE type IN ('index','trigger') AND tbl_name = ?1 AND sql IS NOT NULL \
             ORDER BY type, name",
            &[DbValue::Text(table.to_string())],
            10_000,
        )
        .map_err(|error| error.to_string())?;
    for row in dependents.rows {
        if let Some(DbValue::Text(sql)) = row.first() {
            let sql = sql.trim().trim_end_matches(';').trim();
            if !sql.is_empty() {
                statements.push(sql.to_string());
            }
        }
    }

    Ok(SqliteRebuildPlan {
        statements,
        copy_columns,
        temp_table,
    })
}

fn rename_table_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    new_name: &str,
) -> Result<String, String> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err("新表名不能为空".into());
    }
    if new_name.eq_ignore_ascii_case(table) {
        return Err("新表名与原名称相同".into());
    }
    Ok(match kind {
        ConnectionKind::Sqlite => format!(
            "ALTER TABLE {} RENAME TO {};",
            quote_qualified_table(kind, database, schema, table),
            quote_identifier_for(kind, new_name)
        ),
        ConnectionKind::Mysql => format!(
            "RENAME TABLE {} TO {};",
            quote_qualified_table(kind, database, schema, table),
            quote_qualified_table(kind, database, schema, new_name)
        ),
        ConnectionKind::Mssql => {
            let object = quote_qualified_table(kind, None, schema, table);
            format!(
                "EXEC sp_rename N{}, N{}, N'OBJECT';",
                sql_string_literal(&object),
                sql_string_literal(new_name)
            )
        }
    })
}

fn truncate_table_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
) -> String {
    match kind {
        ConnectionKind::Sqlite => format!(
            "DELETE FROM {};",
            quote_qualified_table(kind, database, schema, table)
        ),
        ConnectionKind::Mysql | ConnectionKind::Mssql => format!(
            "TRUNCATE TABLE {};",
            quote_qualified_table(kind, database, schema, table)
        ),
    }
}

fn rename_column_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    column: &str,
    new_name: &str,
) -> Result<String, String> {
    if new_name.trim().is_empty() {
        return Err("新列名不能为空".into());
    }
    Ok(match kind {
        ConnectionKind::Sqlite | ConnectionKind::Mysql => format!(
            "ALTER TABLE {} RENAME COLUMN {} TO {};",
            quote_qualified_table(kind, database, schema, table),
            quote_identifier_for(kind, column),
            quote_identifier_for(kind, new_name.trim())
        ),
        ConnectionKind::Mssql => {
            let object = format!(
                "{}.{}",
                quote_qualified_table(kind, None, schema, table),
                quote_identifier_for(kind, column)
            );
            format!(
                "EXEC sp_rename N{}, N{}, N'COLUMN';",
                sql_string_literal(&object),
                sql_string_literal(new_name.trim())
            )
        }
    })
}

fn modify_column_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    column: &ColumnMeta,
    new_type: &str,
) -> Result<String, String> {
    if new_type.trim().is_empty() {
        return Err("列类型不能为空".into());
    }
    let qualified = quote_qualified_table(kind, database, schema, table);
    let name = quote_identifier_for(kind, &column.name);
    match kind {
        ConnectionKind::Sqlite => {
            Err("SQLite 不支持修改列类型，请使用表右键「重建表…」".into())
        }
        ConnectionKind::Mysql => {
            let mut sql = format!(
                "ALTER TABLE {qualified} MODIFY COLUMN {name} {}",
                new_type.trim()
            );
            sql.push_str(if column.not_null {
                " NOT NULL"
            } else {
                " NULL"
            });
            if let Some(default) = &column.default_value {
                sql.push_str(&format!(" DEFAULT {default}"));
            }
            if column.auto_increment {
                sql.push_str(" AUTO_INCREMENT");
            }
            sql.push(';');
            Ok(sql)
        }
        ConnectionKind::Mssql => {
            let mut sql = format!(
                "ALTER TABLE {qualified} ALTER COLUMN {name} {}",
                new_type.trim()
            );
            sql.push_str(if column.not_null {
                " NOT NULL"
            } else {
                " NULL"
            });
            sql.push(';');
            Ok(sql)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn column_attr_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    column: &ColumnMeta,
    new_default: &str,
    new_comment: &str,
    position: &str,
) -> Result<Vec<String>, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 不支持直接修改列属性，请使用表右键「重建表…」".into());
    }
    let old_default = column.default_value.as_deref().unwrap_or("").trim();
    let new_default = new_default.trim();
    let old_comment = column.comment.as_deref().unwrap_or("").trim();
    let new_comment = new_comment.trim();
    let default_changed = old_default != new_default;
    let comment_changed = old_comment != new_comment;
    let move_changed = kind == ConnectionKind::Mysql && !position.trim().is_empty();
    if !default_changed && !comment_changed && !move_changed {
        return Err("没有需要修改的列属性".into());
    }
    let qualified = quote_qualified_table(kind, database, schema, table);
    let column_name = quote_identifier_for(kind, &column.name);
    match kind {
        ConnectionKind::Mysql => {
            let mut sql = format!(
                "ALTER TABLE {qualified} MODIFY COLUMN {column_name} {}",
                column.data_type
            );
            sql.push_str(if column.not_null {
                " NOT NULL"
            } else {
                " NULL"
            });
            if !new_default.is_empty() {
                sql.push_str(&format!(" DEFAULT {new_default}"));
            }
            if column.auto_increment {
                sql.push_str(" AUTO_INCREMENT");
            }
            if !new_comment.is_empty() || column.comment.is_some() {
                sql.push_str(&format!(" COMMENT {}", sql_string_literal(new_comment)));
            }
            if move_changed {
                let position = position.trim();
                if position == "__first__" {
                    sql.push_str(" FIRST");
                } else {
                    sql.push_str(&format!(
                        " AFTER {}",
                        quote_identifier_for(kind, position)
                    ));
                }
            }
            sql.push(';');
            Ok(vec![sql])
        }
        ConnectionKind::Mssql => {
            let schema_name = schema.filter(|value| !value.is_empty()).unwrap_or("dbo");
            let object = format!(
                "{}.{}",
                quote_identifier_for(kind, schema_name),
                quote_identifier_for(kind, table)
            );
            let object_literal = sql_string_literal(&object);
            let column_literal = sql_string_literal(&column.name);
            let mut statements = Vec::new();
            if default_changed {
                let drop_prefix = sql_string_literal(&format!(
                    "ALTER TABLE {qualified} DROP CONSTRAINT "
                ));
                statements.push(format!(
                    "DECLARE @dbcraft_default sysname, @dbcraft_sql nvarchar(max); \
                     SELECT @dbcraft_default = dc.name FROM sys.default_constraints dc \
                     JOIN sys.columns c \
                       ON c.object_id = dc.parent_object_id AND c.column_id = dc.parent_column_id \
                     WHERE dc.parent_object_id = OBJECT_ID(N{object_literal}) \
                       AND c.name = N{column_literal}; \
                     IF @dbcraft_default IS NOT NULL BEGIN \
                       SET @dbcraft_sql = {drop_prefix} + QUOTENAME(@dbcraft_default); \
                       EXEC(@dbcraft_sql); \
                     END;"
                ));
                if !new_default.is_empty() {
                    statements.push(format!(
                        "ALTER TABLE {qualified} ADD DEFAULT {new_default} FOR {column_name};"
                    ));
                }
            }
            if comment_changed {
                let check = format!(
                    "SELECT 1 FROM sys.extended_properties \
                     WHERE major_id = OBJECT_ID(N{object_literal}) \
                       AND minor_id = COLUMNPROPERTY(OBJECT_ID(N{object_literal}), \
                                                     N{column_literal}, 'ColumnId') \
                       AND name = N'MS_Description'"
                );
                let level0 = format!(
                    "@level0type=N'SCHEMA', @level0name=N{}",
                    sql_string_literal(schema_name)
                );
                let level1 = format!(
                    "@level1type=N'TABLE', @level1name=N{}",
                    sql_string_literal(table)
                );
                let level2 = format!(
                    "@level2type=N'COLUMN', @level2name=N{column_literal}"
                );
                if new_comment.is_empty() {
                    statements.push(format!(
                        "IF EXISTS ({check}) EXEC sp_dropextendedproperty \
                         @name=N'MS_Description', {level0}, {level1}, {level2};"
                    ));
                } else {
                    let value = format!(
                        "@name=N'MS_Description', @value=N{}, {level0}, {level1}, {level2}",
                        sql_string_literal(new_comment)
                    );
                    statements.push(format!(
                        "IF EXISTS ({check}) EXEC sp_updateextendedproperty {value}; \
                         ELSE EXEC sp_addextendedproperty {value};"
                    ));
                }
            }
            Ok(statements)
        }
        ConnectionKind::Sqlite => unreachable!(),
    }
}

struct ForeignKeySpec<'a> {
    name: &'a str,
    columns: &'a [String],
    referenced_table: &'a str,
    referenced_columns: &'a [String],
    on_delete: &'a str,
    on_update: &'a str,
}

fn add_foreign_key_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    spec: &ForeignKeySpec<'_>,
) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 需要重建表才能添加外键，请使用表右键「重建表…」".into());
    }
    if spec.name.trim().is_empty() {
        return Err("外键名不能为空".into());
    }
    if spec.columns.is_empty() || spec.referenced_columns.is_empty() {
        return Err("本地列和引用列都不能为空".into());
    }
    if spec.referenced_table.trim().is_empty() {
        return Err("引用表不能为空".into());
    }
    let referenced = quote_reference(kind, database, schema, spec.referenced_table.trim())?;
    let mut sql = format!(
        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {referenced} ({})",
        quote_qualified_table(kind, database, schema, table),
        quote_identifier_for(kind, spec.name.trim()),
        spec.columns
            .iter()
            .map(|column| quote_identifier_for(kind, column))
            .collect::<Vec<_>>()
            .join(", "),
        spec.referenced_columns
            .iter()
            .map(|column| quote_identifier_for(kind, column))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for (clause, action) in [("DELETE", spec.on_delete), ("UPDATE", spec.on_update)] {
        let action = action.trim().to_ascii_uppercase();
        if action.is_empty() || action == "NO ACTION" {
            continue;
        }
        sql.push_str(&format!(" ON {clause} {action}"));
    }
    sql.push(';');
    Ok(sql)
}

fn quote_reference(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    reference: &str,
) -> Result<String, String> {
    let parts: Vec<&str> = reference
        .split('.')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    match parts.as_slice() {
        [table] => Ok(quote_qualified_table(kind, database, schema, table)),
        [reference_schema, table] if kind == ConnectionKind::Mssql => Ok(
            quote_qualified_table(kind, database, Some(reference_schema), table),
        ),
        [reference_schema, table] => Ok(format!(
            "{}.{}",
            quote_identifier_for(kind, reference_schema),
            quote_identifier_for(kind, table)
        )),
        _ => Err("引用表应写成 table 或 schema.table".into()),
    }
}

fn trigger_timings(kind: ConnectionKind) -> &'static [&'static str] {
    match kind {
        ConnectionKind::Sqlite => &["BEFORE", "AFTER", "INSTEAD OF"],
        ConnectionKind::Mysql => &["BEFORE", "AFTER"],
        ConnectionKind::Mssql => &["AFTER", "INSTEAD OF"],
    }
}

#[allow(clippy::too_many_arguments)]
fn create_trigger_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    timing: &str,
    event: &str,
    body: &str,
) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("触发器名不能为空".into());
    }
    let timing = timing.trim().to_ascii_uppercase();
    if !trigger_timings(kind).contains(&timing.as_str()) {
        return Err(format!("{} 不支持 {timing} 触发器", kind.label()));
    }
    let event = event.trim().to_ascii_uppercase();
    if !matches!(event.as_str(), "INSERT" | "UPDATE" | "DELETE") {
        return Err(format!("不支持的事件：{event}"));
    }
    let body = body.trim();
    if body.is_empty() {
        return Err("触发器体不能为空".into());
    }
    let target = if kind == ConnectionKind::Mssql {
        quote_qualified_table(kind, None, schema, table)
    } else {
        quote_qualified_table(kind, database, schema, table)
    };
    match kind {
        ConnectionKind::Sqlite => {
            let body = if body.ends_with(';') {
                body.to_string()
            } else {
                format!("{body};")
            };
            Ok(format!(
                "CREATE TRIGGER {} {timing} {event} ON {target}\nBEGIN\n{body}\nEND;",
                quote_identifier_for(kind, name.trim())
            ))
        }
        ConnectionKind::Mysql => Ok(format!(
            "CREATE TRIGGER {} {timing} {event} ON {target} FOR EACH ROW\n{body}",
            quote_qualified_table(kind, database, None, name.trim())
        )),
        ConnectionKind::Mssql => Ok(format!(
            "CREATE TRIGGER {} ON {target} {timing} {event} AS\nBEGIN\n{body}\nEND;",
            quote_qualified_table(kind, None, schema, name.trim())
        )),
    }
}

/// Full MSSQL table script for「查看 SQL」: CREATE TABLE plus non-primary
/// indexes (including included columns / filters), foreign keys and trigger
/// definitions fetched with `OBJECT_DEFINITION`.
fn mssql_table_view_ddl(table: &TableMeta, trigger_ddls: &[String]) -> String {
    let mut sql = mssql_create_table_ddl(table);
    for index in table.indexes.iter().filter(|index| !index.primary) {
        sql.push_str("\n\n");
        sql.push_str(&crate::db_export::mssql_index_ddl(table, index));
    }
    for foreign_key in &table.foreign_keys {
        sql.push_str("\n\n");
        sql.push_str(&crate::db_export::mssql_foreign_key_ddl(table, foreign_key));
    }
    for statement in crate::metadata::mssql_extended_property_ddl(table) {
        sql.push_str("\n\n");
        sql.push_str(&statement);
    }
    for ddl in trigger_ddls {
        let ddl = ddl.trim();
        if ddl.is_empty() {
            continue;
        }
        sql.push_str("\n\n");
        sql.push_str(ddl);
        if !ddl.ends_with(';') {
            sql.push(';');
        }
    }
    sql
}

fn routine_call_sql(kind: ConnectionKind, routine: &RoutineRef) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 不支持存储过程或函数".into());
    }
    let qualified = quote_qualified_table(
        kind,
        routine.database.as_deref(),
        routine.schema.as_deref(),
        &routine.name,
    );
    Ok(match (kind, routine.kind) {
        (ConnectionKind::Mysql, RoutineKind::Procedure) => {
            format!("CALL {qualified}(/* 参数 */);")
        }
        (ConnectionKind::Mssql, RoutineKind::Procedure) => {
            format!("EXEC {qualified} /* 参数 */;")
        }
        (_, RoutineKind::Function) => {
            format!("SELECT {qualified}(/* 参数 */) AS result;")
        }
        (ConnectionKind::Sqlite, RoutineKind::Procedure) => unreachable!(),
    })
}

/// Builds the SQL preview for renaming a routine. MSSQL uses `sp_rename`;
/// MySQL has no rename statement, so the original `SHOW CREATE` definition is
/// re-targeted to the new name and executed before dropping the old routine.
fn rename_routine_sql(
    kind: ConnectionKind,
    routine: &RoutineRef,
    new_name: &str,
    mysql_definition: Option<&str>,
) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 不支持存储过程或函数".into());
    }
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err("新名称不能为空".into());
    }
    if new_name.eq_ignore_ascii_case(&routine.name) {
        return Err("新名称与原名称相同".into());
    }
    match kind {
        ConnectionKind::Mysql => {
            let definition = mysql_definition
                .ok_or_else(|| "缺少例程定义，无法生成重命名 SQL".to_string())?;
            let renamed = rename_mysql_routine_definition(definition, routine.kind, new_name)?;
            let drop = drop_routine_sql(kind, routine)?;
            Ok(format!("{renamed};\n{drop}"))
        }
        ConnectionKind::Mssql => {
            let object =
                quote_qualified_table(kind, None, routine.schema.as_deref(), &routine.name);
            Ok(format!(
                "EXEC sp_rename N{}, N{}, N'OBJECT';",
                sql_string_literal(&object),
                sql_string_literal(new_name)
            ))
        }
        ConnectionKind::Sqlite => unreachable!(),
    }
}

/// Rewrites the routine identifier in a MySQL `SHOW CREATE` definition.
fn rename_mysql_routine_definition(
    definition: &str,
    kind: RoutineKind,
    new_name: &str,
) -> Result<String, String> {
    let source = definition.trim_end().trim_end_matches(';').trim_end();
    let keyword = kind.sql_keyword();
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut keyword_end = None;
    while index < bytes.len() {
        match bytes[index] {
            b'`' | b'\'' | b'"' => {
                let quote = bytes[index];
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == quote {
                        if index + 1 < bytes.len() && bytes[index + 1] == quote {
                            index += 2;
                            continue;
                        }
                        index += 1;
                        break;
                    }
                    index += 1;
                }
            }
            _ => {
                let rest = &bytes[index..];
                let keyword_bytes = keyword.as_bytes();
                if rest.len() >= keyword_bytes.len()
                    && rest[..keyword_bytes.len()].eq_ignore_ascii_case(keyword_bytes)
                    && (index == 0 || !is_mysql_word_byte(bytes[index - 1]))
                    && (index + keyword_bytes.len() == bytes.len()
                        || !is_mysql_word_byte(bytes[index + keyword_bytes.len()]))
                {
                    keyword_end = Some(index + keyword_bytes.len());
                    break;
                }
                index += 1;
            }
        }
    }
    let mut pos = keyword_end
        .ok_or_else(|| format!("定义中找不到 {} 关键字", kind.label()))?;
    let mut token = parse_mysql_identifier(source, pos)
        .ok_or_else(|| "定义中找不到例程名称".to_string())?;
    pos = token.1;
    loop {
        let next = skip_ascii_whitespace(bytes, pos);
        if next < bytes.len() && bytes[next] == b'.' {
            let after_dot = skip_ascii_whitespace(bytes, next + 1);
            let Some(next_token) = parse_mysql_identifier(source, after_dot) else {
                break;
            };
            token = next_token;
            pos = token.1;
        } else {
            break;
        }
    }
    let escaped = new_name.replace('`', "``");
    Ok(format!(
        "{}`{}`{}",
        &source[..token.0],
        escaped,
        &source[token.1..]
    ))
}

fn is_mysql_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

fn skip_ascii_whitespace(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

/// Returns the byte range of one (possibly backtick-quoted) identifier.
fn parse_mysql_identifier(source: &str, start: usize) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let start = skip_ascii_whitespace(bytes, start);
    if start >= bytes.len() {
        return None;
    }
    if bytes[start] == b'`' {
        let mut pos = start + 1;
        while pos < bytes.len() {
            if bytes[pos] == b'`' {
                if pos + 1 < bytes.len() && bytes[pos + 1] == b'`' {
                    pos += 2;
                    continue;
                }
                return Some((start, pos + 1));
            }
            pos += 1;
        }
        None
    } else {
        let mut pos = start;
        while pos < bytes.len() && is_mysql_word_byte(bytes[pos]) {
            pos += 1;
        }
        (pos > start).then_some((start, pos))
    }
}

fn drop_routine_sql(kind: ConnectionKind, routine: &RoutineRef) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 不支持存储过程或函数".into());
    }
    let qualified = quote_qualified_table(
        kind,
        routine.database.as_deref(),
        routine.schema.as_deref(),
        &routine.name,
    );
    Ok(format!(
        "DROP {} IF EXISTS {qualified};",
        routine.kind.sql_keyword()
    ))
}

fn create_routine_sql(kind: ConnectionKind, draft: &RoutineDraft) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 不支持存储过程或函数".into());
    }
    let name = draft.name.trim();
    if name.is_empty() {
        return Err(format!("{}名不能为空", draft.kind.label()));
    }
    let params = draft.params.trim();
    let body = draft.body.trim();
    if body.is_empty() {
        return Err("过程体 / 函数体不能为空".into());
    }
    let returns = draft.returns.trim();
    if draft.kind == RoutineKind::Function && returns.is_empty() {
        return Err("函数返回类型不能为空".into());
    }
    Ok(match (kind, draft.kind) {
        (ConnectionKind::Mysql, RoutineKind::Procedure) => {
            let qualified = quote_qualified_table(
                ConnectionKind::Mysql,
                draft.database.as_deref(),
                None,
                name,
            );
            format!("CREATE PROCEDURE {qualified}({params})\nBEGIN\n{body}\nEND;")
        }
        (ConnectionKind::Mysql, RoutineKind::Function) => {
            let qualified = quote_qualified_table(
                ConnectionKind::Mysql,
                draft.database.as_deref(),
                None,
                name,
            );
            format!(
                "CREATE FUNCTION {qualified}({params}) RETURNS {returns}\nBEGIN\n{body}\nEND;"
            )
        }
        (ConnectionKind::Mssql, RoutineKind::Procedure) => {
            let qualified = quote_qualified_table(
                ConnectionKind::Mssql,
                draft.database.as_deref(),
                draft.schema.as_deref(),
                name,
            );
            if params.is_empty() {
                format!(
                    "CREATE PROCEDURE {qualified}\nAS\nBEGIN\n    SET NOCOUNT ON;\n{body}\nEND;"
                )
            } else {
                format!(
                    "CREATE PROCEDURE {qualified}\n    {params}\nAS\nBEGIN\n    SET NOCOUNT ON;\n{body}\nEND;"
                )
            }
        }
        (ConnectionKind::Mssql, RoutineKind::Function) => {
            let qualified = quote_qualified_table(
                ConnectionKind::Mssql,
                draft.database.as_deref(),
                draft.schema.as_deref(),
                name,
            );
            format!(
                "CREATE FUNCTION {qualified}({params})\nRETURNS {returns}\nAS\nBEGIN\n{body}\nEND;"
            )
        }
        (ConnectionKind::Sqlite, _) => unreachable!(),
    })
}

fn create_view_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    name: &str,
    query: &str,
) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("视图名不能为空".into());
    }
    let query = query.trim().trim_end_matches(';').trim();
    if query.is_empty() {
        return Err("视图定义不能为空".into());
    }
    Ok(format!(
        "CREATE VIEW {} AS\n{query};",
        quote_qualified_table(
            kind,
            if kind == ConnectionKind::Mssql {
                None
            } else {
                database
            },
            if kind == ConnectionKind::Mssql {
                schema
            } else {
                None
            },
            name.trim()
        )
    ))
}

fn update_view_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    name: &str,
    query: &str,
) -> Result<String, String> {
    let query = query.trim().trim_end_matches(';').trim();
    if query.is_empty() {
        return Err("视图定义不能为空".into());
    }
    let qualified = quote_qualified_table(kind, database, schema, name);
    Ok(match kind {
        ConnectionKind::Sqlite => format!(
            "DROP VIEW IF EXISTS {qualified};\nCREATE VIEW {qualified} AS\n{query};"
        ),
        ConnectionKind::Mysql => {
            format!("CREATE OR REPLACE VIEW {qualified} AS\n{query};")
        }
        ConnectionKind::Mssql => {
            let target = quote_qualified_table(kind, None, schema, name);
            format!("CREATE OR ALTER VIEW {target} AS\n{query};")
        }
    })
}

/// Drops the `CREATE ... VIEW ... AS` prefix so the user can edit the query
/// body. The first top-level `AS` is used, so aliases and string literals in
/// the body are left alone.
fn view_select_body(definition: &str) -> Option<String> {
    let chars: Vec<char> = definition.chars().collect();
    let mut index = 0;
    let mut depth = 0usize;
    let mut quote = None;
    while index < chars.len() {
        let current = chars[index];
        if let Some(close) = quote {
            if current == close {
                if chars.get(index + 1) == Some(&close) {
                    index += 2;
                    continue;
                }
                quote = None;
            }
            index += 1;
            continue;
        }
        match current {
            '\'' | '"' | '`' => {
                quote = Some(current);
                index += 1;
            }
            '[' => {
                quote = Some(']');
                index += 1;
            }
            '(' => {
                depth += 1;
                index += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            'a' | 'A'
                if depth == 0
                    && chars
                        .get(index + 1)
                        .is_some_and(|next| matches!(next, 's' | 'S'))
                    && (index == 0 || !is_identifier_char(chars[index - 1]))
                    && chars
                        .get(index + 2)
                        .is_none_or(|next| !is_identifier_char(*next)) =>
            {
                let byte = definition
                    .char_indices()
                    .nth(index + 2)
                    .map(|(byte, _)| byte)
                    .unwrap_or(definition.len());
                let body = definition[byte..].trim().trim_end_matches(';').trim();
                return (!body.is_empty()).then(|| body.to_string());
            }
            _ => index += 1,
        }
    }
    None
}

fn is_identifier_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

fn add_check_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
    expression: &str,
) -> Result<String, String> {
    if kind == ConnectionKind::Sqlite {
        return Err("SQLite 需要重建表才能添加 CHECK 约束，请使用表右键「重建表…」".into());
    }
    if name.trim().is_empty() {
        return Err("约束名不能为空".into());
    }
    if expression.trim().is_empty() {
        return Err("CHECK 表达式不能为空".into());
    }
    Ok(format!(
        "ALTER TABLE {} ADD CONSTRAINT {} CHECK ({});",
        quote_qualified_table(kind, database, schema, table),
        quote_identifier_for(kind, name.trim()),
        expression.trim()
    ))
}

fn drop_check_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
) -> Result<String, String> {
    let table = quote_qualified_table(kind, database, schema, table);
    let name = quote_identifier_for(kind, name);
    match kind {
        ConnectionKind::Sqlite => {
            Err("SQLite 需要重建表才能删除 CHECK 约束，请使用表右键「重建表…」".into())
        }
        ConnectionKind::Mysql => Ok(format!("ALTER TABLE {table} DROP CHECK {name};")),
        ConnectionKind::Mssql => Ok(format!("ALTER TABLE {table} DROP CONSTRAINT {name};")),
    }
}

fn drop_trigger_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    trigger: &str,
) -> String {
    match kind {
        ConnectionKind::Sqlite => {
            format!("DROP TRIGGER {};", quote_identifier_for(kind, trigger))
        }
        ConnectionKind::Mysql => format!(
            "DROP TRIGGER {};",
            quote_qualified_table(kind, database, None, trigger)
        ),
        ConnectionKind::Mssql => format!(
            "DROP TRIGGER {};",
            quote_qualified_table(kind, None, schema, trigger)
        ),
    }
}

fn drop_foreign_key_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    name: &str,
) -> Result<String, String> {
    let table = quote_qualified_table(kind, database, schema, table);
    let name = quote_identifier_for(kind, name);
    match kind {
        ConnectionKind::Sqlite => {
            Err("SQLite 需要重建表才能删除外键，请使用表右键「重建表…」".into())
        }
        ConnectionKind::Mysql => Ok(format!("ALTER TABLE {table} DROP FOREIGN KEY {name};")),
        ConnectionKind::Mssql => Ok(format!("ALTER TABLE {table} DROP CONSTRAINT {name};")),
    }
}

fn table_comment_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    comment: &str,
) -> Result<String, String> {
    match kind {
        ConnectionKind::Sqlite => Err("SQLite 不支持表注释".into()),
        ConnectionKind::Mysql => Ok(format!(
            "ALTER TABLE {} COMMENT = {};",
            quote_qualified_table(kind, database, schema, table),
            sql_string_literal(comment)
        )),
        ConnectionKind::Mssql => {
            let schema = schema.filter(|schema| !schema.is_empty()).unwrap_or("dbo");
            let object = format!(
                "{}.{}",
                quote_identifier_for(kind, schema),
                quote_identifier_for(kind, table)
            );
            let check = format!(
                "SELECT 1 FROM sys.extended_properties \
                 WHERE major_id = OBJECT_ID(N{}) AND minor_id = 0 AND name = N'MS_Description'",
                sql_string_literal(&object)
            );
            let level0 = format!(
                "@level0type=N'SCHEMA', @level0name=N{}",
                sql_string_literal(schema)
            );
            if comment.trim().is_empty() {
                Ok(format!(
                    "IF EXISTS ({check}) EXEC sp_dropextendedproperty \
                     @name=N'MS_Description', {level0}, \
                     @level1type=N'TABLE', @level1name=N{};",
                    sql_string_literal(table)
                ))
            } else {
                let value = format!(
                    "@name=N'MS_Description', @value=N{}, {level0}, \
                     @level1type=N'TABLE', @level1name=N{}",
                    sql_string_literal(comment),
                    sql_string_literal(table)
                );
                Ok(format!(
                    "IF EXISTS ({check}) EXEC sp_updateextendedproperty {value}; \
                     ELSE EXEC sp_addextendedproperty {value};"
                ))
            }
        }
    }
}

fn sql_string_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn drop_column_sql(
    kind: ConnectionKind,
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
    column: &str,
) -> String {
    format!(
        "ALTER TABLE {} DROP COLUMN {};",
        quote_qualified_table(kind, database, schema, table),
        quote_identifier_for(kind, column)
    )
}

fn create_table_sql(draft: &CreateTableDraft) -> Result<String, String> {
    let table = draft.name.trim();
    if table.is_empty() {
        return Err("表名不能为空".into());
    }
    if draft.columns.is_empty() {
        return Err("至少需要一列".into());
    }

    let kind = draft.kind;
    let primary_keys = draft
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .count();
    let mut seen = Vec::new();
    let mut definitions = Vec::new();
    for column in &draft.columns {
        let name = column.name.trim();
        if name.is_empty() {
            return Err("列名不能为空".into());
        }
        let key = name.to_ascii_lowercase();
        if seen.contains(&key) {
            return Err(format!("列名重复：{name}"));
        }
        seen.push(key);

        let data_type = column.data_type.trim();
        if data_type.is_empty() {
            return Err(format!("列 {name} 缺少类型"));
        }
        if column.autoincrement && !column.primary_key {
            return Err("自增只能用于主键列".into());
        }
        if column.autoincrement && !data_type.to_ascii_uppercase().contains("INT") {
            return Err("自增只能用于整数主键".into());
        }
        if column.autoincrement && primary_keys > 1 {
            return Err("复合主键不支持自增".into());
        }

        let mut definition = format!("    {} {data_type}", quote_identifier_for(kind, name));
        if column.autoincrement {
            match kind {
                ConnectionKind::Sqlite => definition.push_str(" PRIMARY KEY AUTOINCREMENT"),
                ConnectionKind::Mysql => definition.push_str(" AUTO_INCREMENT"),
                ConnectionKind::Mssql => definition.push_str(" IDENTITY(1,1)"),
            }
        } else if column.primary_key && primary_keys == 1 && kind == ConnectionKind::Sqlite {
            definition.push_str(" PRIMARY KEY");
        }
        if column.not_null {
            definition.push_str(" NOT NULL");
        }
        if !column.default_value.trim().is_empty() {
            definition.push_str(" DEFAULT ");
            definition.push_str(column.default_value.trim());
        }
        definitions.push(definition);
    }

    let needs_table_primary_key = match kind {
        ConnectionKind::Sqlite => primary_keys > 1,
        _ => primary_keys > 0,
    };
    if needs_table_primary_key {
        let keys = draft
            .columns
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| quote_identifier_for(kind, column.name.trim()))
            .collect::<Vec<_>>()
            .join(", ");
        definitions.push(format!("    PRIMARY KEY ({keys})"));
    }

    Ok(format!(
        "CREATE TABLE {} (\n{}\n);",
        quote_qualified_table(kind, draft.database.as_deref(), draft.schema.as_deref(), table),
        definitions.join(",\n")
    ))
}

fn default_filter_op(data_type: &str) -> FilterOp {
    if is_numeric_type(data_type) {
        FilterOp::Equals
    } else {
        FilterOp::Contains
    }
}

fn is_numeric_type(data_type: &str) -> bool {
    let data_type = data_type.to_ascii_uppercase();
    data_type.contains("INT")
        || data_type.contains("REAL")
        || data_type.contains("FLOA")
        || data_type.contains("DOUB")
        || data_type.contains("DEC")
        || data_type.contains("NUM")
}

fn parse_filter_value(text: &str, data_type: &str) -> DbValue {
    let trimmed = text.trim();
    let data_type = data_type.to_ascii_uppercase();
    if data_type.contains("INT")
        && let Ok(value) = trimmed.parse::<i64>()
    {
        return DbValue::Integer(value);
    }
    if (data_type.contains("REAL") || data_type.contains("FLOA") || data_type.contains("DOUB"))
        && let Ok(value) = trimmed.parse::<f64>()
    {
        return DbValue::Real(value);
    }
    DbValue::Text(text.to_string())
}

fn like_pattern(value: &str) -> String {
    let mut pattern = String::with_capacity(value.len() + 2);
    pattern.push('%');
    for character in value.chars() {
        if matches!(character, '!' | '%' | '_') {
            pattern.push('!');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

fn export_request(
    tab: &mut QueryTab,
    selected: usize,
    kind: ExportKind,
    selected_only: bool,
) -> Option<ExportRequest> {
    let result_count = tab.results.len();
    let grid = tab.results.get_mut(selected)?;
    if !grid.has_result() {
        return None;
    }
    let extension = match kind {
        ExportKind::Csv => "csv",
        ExportKind::Json => "json",
        ExportKind::Sql => "sql",
        ExportKind::Xlsx => "xlsx",
    };
    let suffix = if result_count > 1 {
        format!("_{}", selected + 1)
    } else {
        String::new()
    };
    let suffix = if selected_only {
        format!("{suffix}_selection")
    } else {
        suffix
    };
    let (columns, rows) = if selected_only {
        grid.selected_cells()?
    } else {
        (grid.column_names(), grid.rows())
    };
    Some(ExportRequest {
        kind,
        connection_kind: tab.kind,
        columns,
        rows,
        default_name: format!("{}{}.{}", tab.title.replace(' ', "_"), suffix, extension),
    })
}

/// Word frequencies from query history, used to rank completion candidates.
/// The 20 most recent entries are weighted three times.
fn completion_usage(history: &HistoryStore) -> BTreeMap<String, u64> {
    let mut usage = BTreeMap::new();
    let entries = history.entries();
    let total = entries.len();
    for (index, entry) in entries.iter().enumerate() {
        let weight = if index + 20 >= total { 3 } else { 1 };
        let masked = dbcraft_sql::mask_sql(&entry.sql, Dialect::Sqlite);
        for word in masked.split(|character: char| {
            !(character.is_alphanumeric() || matches!(character, '_' | '$'))
        }) {
            if word.chars().count() < 2 {
                continue;
            }
            *usage.entry(word.to_lowercase()).or_insert(0) += weight;
        }
    }
    usage
}

#[derive(Clone, Copy)]
enum AgentAction {
    Start,
    Stop,
    Enable,
    Disable,
}

impl AgentAction {
    fn label(self) -> &'static str {
        match self {
            Self::Start => "启动作业",
            Self::Stop => "停止作业",
            Self::Enable => "启用作业",
            Self::Disable => "禁用作业",
        }
    }
}

fn mssql_agent_jobs_sql() -> &'static str {
    "SELECT j.name, j.enabled, ISNULL(j.description, N'') \
     FROM msdb.dbo.sysjobs j \
     ORDER BY j.name"
}

fn mssql_agent_history_sql(job: &str) -> String {
    format!(
        "SELECT TOP (20) CONVERT(varchar(8), h.run_date), h.run_time, h.step_id, \
                h.step_name, h.run_status, ISNULL(h.message, N'') \
         FROM msdb.dbo.sysjobhistory h \
         JOIN msdb.dbo.sysjobs j ON j.job_id = h.job_id \
         WHERE j.name = N{} \
         ORDER BY h.run_date DESC, h.run_time DESC, h.step_id DESC",
        sql_string_literal(job)
    )
}

fn mssql_agent_action_sql(action: AgentAction, job: &str) -> String {
    let job = sql_string_literal(job);
    match action {
        AgentAction::Start => format!("EXEC msdb.dbo.sp_start_job @job_name = N{job};"),
        AgentAction::Stop => format!("EXEC msdb.dbo.sp_stop_job @job_name = N{job};"),
        AgentAction::Enable => {
            format!("EXEC msdb.dbo.sp_update_job @job_name = N{job}, @enabled = 1;")
        }
        AgentAction::Disable => {
            format!("EXEC msdb.dbo.sp_update_job @job_name = N{job}, @enabled = 0;")
        }
    }
}

fn mssql_agent_update_script(job: &str) -> String {
    format!(
        "{}\n{}",
        mssql_agent_action_sql(AgentAction::Enable, job),
        mssql_agent_action_sql(AgentAction::Disable, job)
    )
}

fn parse_agent_jobs(result: &dbcraft_core::QueryResult) -> Vec<AgentJob> {
    result
        .rows
        .iter()
        .filter_map(|row| {
            let name = row.first()?.display();
            if name.trim().is_empty() {
                return None;
            }
            let enabled = match row.get(1) {
                Some(DbValue::Integer(value)) => *value != 0,
                Some(DbValue::Text(value)) => {
                    value == "1" || value.eq_ignore_ascii_case("true")
                }
                _ => false,
            };
            let description = row.get(2).map(DbValue::display).unwrap_or_default();
            Some(AgentJob {
                name,
                enabled,
                description,
            })
        })
        .collect()
}

fn parse_agent_history(result: &dbcraft_core::QueryResult) -> Vec<String> {
    result
        .rows
        .iter()
        .map(|row| {
            let date = row.first().map(DbValue::display).unwrap_or_default();
            let time = row.get(1).map(DbValue::display).unwrap_or_default();
            let step_id = row.get(2).map(DbValue::display).unwrap_or_default();
            let step_name = row.get(3).map(DbValue::display).unwrap_or_default();
            let status_raw = row.get(4).map(DbValue::display).unwrap_or_default();
            let status = match status_raw.as_str() {
                "0" => "失败",
                "1" => "成功",
                "2" => "重试",
                "3" => "已取消",
                "4" => "执行中",
                other => other,
            };
            let mut line = format!("{date} {time} · 步骤 {step_id} {step_name} · {status}");
            let message = row.get(5).map(DbValue::display).unwrap_or_default();
            let message = message.trim();
            if !message.is_empty() {
                line.push_str(" · ");
                line.push_str(message);
            }
            line
        })
        .collect()
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn unique_connection_name(profiles: &[dbcraft_storage::ConnectionProfile], base: &str) -> String {
    if !profiles.iter().any(|profile| profile.name == base) {
        return base.to_string();
    }
    let mut index = 2;
    loop {
        let candidate = format!("{base} ({index})");
        if !profiles.iter().any(|profile| profile.name == candidate) {
            return candidate;
        }
        index += 1;
    }
}

const DEMO_SQL: &str = "
CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    email TEXT,
    status TEXT,
    created_at TEXT
);
CREATE TABLE orders (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL,
    total REAL NOT NULL,
    created_at TEXT,
    FOREIGN KEY (user_id) REFERENCES users(id)
);
WITH RECURSIVE n(x) AS (
    SELECT 1
    UNION ALL
    SELECT x + 1 FROM n WHERE x < 200
)
INSERT INTO users (id, name, email, status, created_at)
SELECT
    x,
    '用户' || x,
    'user' || x || '@example.com',
    CASE WHEN x % 3 = 0 THEN 'active' ELSE 'paused' END,
    datetime('now', '-' || (x % 30) || ' days')
FROM n;
WITH RECURSIVE n(x) AS (
    SELECT 1
    UNION ALL
    SELECT x + 1 FROM n WHERE x < 500
)
INSERT INTO orders (id, user_id, total, created_at)
SELECT
    x,
    (x % 200) + 1,
    x * 7.5,
    datetime('now', '-' || (x % 60) || ' days')
FROM n;
";

#[cfg(test)]
mod app_tests {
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
            user: None,
            database: None,
            tls: false,
            group: group.map(str::to_string),
            last_used: 0,
        }
    }

    #[test]
    fn explains_unsupported_plan_statements() {
        assert!(plan_unsupported_reason(
            ConnectionKind::Mysql,
            "CALL refresh_stats()",
            false
        )
        .is_some_and(|reason| reason.contains("存储过程")));
        assert!(plan_unsupported_reason(
            ConnectionKind::Mysql,
            "CREATE TABLE t (id INT)",
            false
        )
        .is_some_and(|reason| reason.contains("DDL")));
        assert_eq!(
            plan_unsupported_reason(ConnectionKind::Mysql, "SELECT 1", false),
            None
        );
        assert!(plan_unsupported_reason(
            ConnectionKind::Sqlite,
            "PRAGMA table_info(users)",
            false
        )
        .is_some_and(|reason| reason.contains("PRAGMA")));
        assert!(plan_unsupported_reason(
            ConnectionKind::Mssql,
            "SET NOCOUNT ON",
            false
        )
        .is_some_and(|reason| reason.contains("SET")));
        assert!(plan_unsupported_reason(
            ConnectionKind::Mssql,
            "DROP TABLE t",
            true
        )
        .is_some_and(|reason| reason.contains("实际计划")));
        // MSSQL expands EXEC stored procedure plans; MySQL CALL stays unsupported.
        assert_eq!(
            plan_unsupported_reason(ConnectionKind::Mssql, "EXEC dbo.usp_run 1", false),
            None
        );
        assert_eq!(
            plan_unsupported_reason(ConnectionKind::Mssql, "EXECUTE dbo.usp_run", true),
            None
        );
        assert_eq!(
            plan_unsupported_reason(ConnectionKind::Sqlite, "-- note\nWITH x AS (SELECT 1) SELECT * FROM x", false),
            None
        );
    }

    #[test]
    fn completion_usage_counts_history_words_and_ignores_strings() {
        let mut history = HistoryStore::default();
        history.add("SELECT * FROM users WHERE name = 'orders'", 1, true);
        history.add("select id from orders", 1, true);
        let usage = completion_usage(&history);
        assert_eq!(usage.get("users"), Some(&3));
        assert_eq!(usage.get("orders"), Some(&3));
        assert_eq!(usage.get("select"), Some(&6));
    }

    #[test]
    fn remembers_collapsed_tree_nodes() {
        let mut nodes = Vec::new();
        assert!(collapsing_is_open(&nodes, "connection:1", true));
        assert!(!collapsing_is_open(&nodes, "database:1:sales", false));
        assert!(record_collapsing_click(&mut nodes, "connection:1", true));
        assert!(!collapsing_is_open(&nodes, "connection:1", true));
        assert!(nodes.contains(&"-connection:1".to_string()));
        assert!(record_collapsing_click(&mut nodes, "connection:1", true));
        assert!(collapsing_is_open(&nodes, "connection:1", true));
        assert!(nodes.contains(&"+connection:1".to_string()));
        assert!(!nodes.contains(&"-connection:1".to_string()));
        assert!(record_collapsing_click(&mut nodes, "database:1:sales", false));
        assert!(collapsing_is_open(&nodes, "database:1:sales", false));
        assert!(nodes.contains(&"+database:1:sales".to_string()));
    }

    #[test]
    fn groups_connections_by_name() {
        let profiles = vec![
            profile(1, "a", None),
            profile(2, "b", Some("工作")),
            profile(3, "c", Some("本地")),
            profile(4, "d", Some("工作")),
        ];
        let groups = group_connections(&profiles);
        let summary = groups
            .iter()
            .map(|(group, members)| {
                (
                    group.as_deref(),
                    members
                        .iter()
                        .map(|profile| profile.name.as_str())
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            summary,
            vec![
                (Some("工作"), vec!["b", "d"]),
                (Some("本地"), vec!["c"]),
                (None, vec!["a"]),
            ]
        );
    }

    #[test]
    fn filters_object_search_matches_by_name_detail_and_connection() {
        let profile = profile(1, "本地", None);
        let mut matches = Vec::new();
        push_object_match(
            &mut matches,
            &profile,
            "orders",
            "dbo.orders".into(),
            "表 · 3 列".into(),
            SearchTarget::Table(TableRef {
                database: Some("fanr".into()),
                schema: Some("dbo".into()),
                name: "orders".into(),
            }),
        );
        assert_eq!(matches.len(), 1);

        push_object_match(
            &mut matches,
            &profile,
            "触发器",
            "dbo.users.trg_users".into(),
            "触发器 · AFTER INSERT".into(),
            SearchTarget::Trigger(
                TableRef {
                    database: Some("fanr".into()),
                    schema: Some("dbo".into()),
                    name: "users".into(),
                },
                "trg_users".into(),
            ),
        );
        assert_eq!(matches.len(), 2);

        push_object_match(
            &mut matches,
            &profile,
            "zzz",
            "dbo.users".into(),
            "表 · 1 列".into(),
            SearchTarget::Table(TableRef {
                database: Some("fanr".into()),
                schema: Some("dbo".into()),
                name: "users".into(),
            }),
        );
        assert_eq!(matches.len(), 2);
    }

    #[test]
    fn builds_index_sql_for_each_dialect() {
        let columns = vec!["name".to_string(), "created_at".to_string()];
        let sqlite = create_index_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "idx_users_name",
            &columns,
            true,
        )
        .unwrap();
        assert_eq!(
            sqlite,
            "CREATE UNIQUE INDEX \"idx_users_name\" ON \"users\" (\"name\", \"created_at\");"
        );
        let mysql = create_index_sql(
            ConnectionKind::Mysql,
            Some("dbcraft_test"),
            None,
            "users",
            "idx_users_name",
            &columns,
            false,
        )
        .unwrap();
        assert_eq!(
            mysql,
            "CREATE INDEX `idx_users_name` ON `dbcraft_test`.`users` (`name`, `created_at`);"
        );
        let mssql = create_index_sql(
            ConnectionKind::Mssql,
            Some("dbo"),
            None,
            "users",
            "idx_users_name",
            &columns,
            true,
        )
        .unwrap();
        assert_eq!(
            mssql,
            "CREATE UNIQUE INDEX [idx_users_name] ON [dbo].[users] ([name], [created_at]);"
        );
        let filtered = create_index_sql_with_options(
            ConnectionKind::Mssql,
            Some("fanr"),
            Some("dbo"),
            "orders",
            "ix_orders_active",
            &["user_id".into()],
            false,
            &["total".into(), "created_at".into()],
            Some("status = 1"),
        )
        .unwrap();
        assert_eq!(
            filtered,
            "CREATE INDEX [ix_orders_active] ON [fanr].[dbo].[orders] ([user_id]) INCLUDE ([total], [created_at]) WHERE status = 1;"
        );
        let mysql_ignores_options = create_index_sql_with_options(
            ConnectionKind::Mysql,
            Some("db"),
            None,
            "orders",
            "ix_orders",
            &["user_id".into()],
            false,
            &["total".into()],
            Some("status = 1"),
        )
        .unwrap();
        assert_eq!(
            mysql_ignores_options,
            "CREATE INDEX `ix_orders` ON `db`.`orders` (`user_id`);"
        );
        assert!(create_index_sql(ConnectionKind::Sqlite, None,
            None, "users", "", &columns, false).is_err());
        assert!(create_index_sql(ConnectionKind::Sqlite, None,
            None, "users", "idx", &[], false).is_err());
    }

    #[test]
    fn builds_drop_index_sql_for_each_dialect() {
        assert_eq!(
            drop_index_sql(ConnectionKind::Sqlite, None,
                None, "users", "idx"),
            "DROP INDEX IF EXISTS \"idx\";"
        );
        assert_eq!(
            drop_index_sql(ConnectionKind::Mysql, Some("db"),
                None, "users", "idx"),
            "DROP INDEX `idx` ON `db`.`users`;"
        );
        assert_eq!(
            drop_index_sql(ConnectionKind::Mssql, Some("dbo"),
                None, "users", "idx"),
            "DROP INDEX IF EXISTS [idx] ON [dbo].[users];"
        );
    }

    #[test]
    fn creates_and_drops_sqlite_indexes() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);",
                )?;
                Ok(())
            })
            .unwrap();
        let create = create_index_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "idx_users_name",
            &["name".into()],
            true,
        )
        .unwrap();
        session.execute(&create, 10).unwrap();
        let listed = session.execute("PRAGMA index_list(users)", 10).unwrap();
        assert!(listed.rows.iter().any(|row| {
            row.get(1) == Some(&DbValue::Text("idx_users_name".into()))
        }));

        let drop = drop_index_sql(ConnectionKind::Sqlite, None,
            None, "users", "idx_users_name");
        session.execute(&drop, 10).unwrap();
        let listed = session.execute("PRAGMA index_list(users)", 10).unwrap();
        assert!(!listed.rows.iter().any(|row| {
            row.get(1) == Some(&DbValue::Text("idx_users_name".into()))
        }));
    }

    #[test]
    fn builds_add_and_drop_column_sql() {
        assert_eq!(
            add_column_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "users",
                "age",
                "INTEGER",
                true,
                "0"
            )
            .unwrap(),
            "ALTER TABLE \"users\" ADD COLUMN \"age\" INTEGER NOT NULL DEFAULT 0;"
        );
        assert_eq!(
            add_column_sql(
                ConnectionKind::Mysql,
                Some("db"),
                None,
                "users",
                "age",
                "INT",
                false,
                ""
            )
            .unwrap(),
            "ALTER TABLE `db`.`users` ADD COLUMN `age` INT;"
        );
        assert_eq!(
            add_column_sql(
                ConnectionKind::Mssql,
                Some("dbo"),
                None,
                "users",
                "age",
                "INT",
                false,
                ""
            )
            .unwrap(),
            "ALTER TABLE [dbo].[users] ADD [age] INT;"
        );
        assert!(add_column_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "",
            "INT",
            false,
            ""
        )
        .is_err());
        assert!(add_column_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "age",
            "",
            false,
            ""
        )
        .is_err());

        assert_eq!(
            drop_column_sql(ConnectionKind::Sqlite, None,
                None, "users", "age"),
            "ALTER TABLE \"users\" DROP COLUMN \"age\";"
        );
        assert_eq!(
            drop_column_sql(ConnectionKind::Mysql, Some("db"),
                None, "users", "age"),
            "ALTER TABLE `db`.`users` DROP COLUMN `age`;"
        );
        assert_eq!(
            drop_column_sql(ConnectionKind::Mssql, Some("dbo"),
                None, "users", "age"),
            "ALTER TABLE [dbo].[users] DROP COLUMN [age];"
        );
    }

    #[test]
    fn builds_rename_column_sql() {
        assert_eq!(
            rename_column_sql(ConnectionKind::Sqlite, None,
                None, "users", "old", "new").unwrap(),
            "ALTER TABLE \"users\" RENAME COLUMN \"old\" TO \"new\";"
        );
        assert_eq!(
            rename_column_sql(ConnectionKind::Mysql, Some("db"),
                None, "users", "old", "new").unwrap(),
            "ALTER TABLE `db`.`users` RENAME COLUMN `old` TO `new`;"
        );
        assert_eq!(
            rename_column_sql(ConnectionKind::Mssql, None,
                Some("dbo"), "users", "old", "new").unwrap(),
            "EXEC sp_rename N'[dbo].[users].[old]', N'new', N'COLUMN';"
        );
        assert!(rename_column_sql(ConnectionKind::Sqlite, None,
            None, "users", "old", "").is_err());
    }

    #[test]
    fn builds_rename_table_sql() {
        assert_eq!(
            rename_table_sql(ConnectionKind::Sqlite, None, None, "users", "members").unwrap(),
            "ALTER TABLE \"users\" RENAME TO \"members\";"
        );
        assert_eq!(
            rename_table_sql(ConnectionKind::Mysql, Some("db"), None, "users", "members").unwrap(),
            "RENAME TABLE `db`.`users` TO `db`.`members`;"
        );
        assert_eq!(
            rename_table_sql(ConnectionKind::Mssql, None, Some("dbo"), "users", "members")
                .unwrap(),
            "EXEC sp_rename N'[dbo].[users]', N'members', N'OBJECT';"
        );
        assert!(rename_table_sql(ConnectionKind::Sqlite, None, None, "users", "").is_err());
        assert!(rename_table_sql(ConnectionKind::Sqlite, None, None, "users", "USERS").is_err());
    }

    #[test]
    fn builds_truncate_table_sql() {
        assert_eq!(
            truncate_table_sql(ConnectionKind::Sqlite, None, None, "users"),
            "DELETE FROM \"users\";"
        );
        assert_eq!(
            truncate_table_sql(ConnectionKind::Mysql, Some("db"), None, "users"),
            "TRUNCATE TABLE `db`.`users`;"
        );
        assert_eq!(
            truncate_table_sql(ConnectionKind::Mssql, None, Some("dbo"), "users"),
            "TRUNCATE TABLE [dbo].[users];"
        );
    }

    #[test]
    fn quotes_mssql_three_part_names() {
        assert_eq!(
            quote_qualified_table(
                ConnectionKind::Mssql,
                Some("fanr"),
                Some("dbo"),
                "users"
            ),
            "[fanr].[dbo].[users]"
        );
        assert_eq!(
            quote_qualified_table(ConnectionKind::Mssql, Some("fanr"), None, "users"),
            "[fanr].[users]"
        );
        let table = TableRef {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
        };
        assert_eq!(table.label(), "fanr.dbo.users");
    }

    #[test]
    fn builds_server_configs_from_saved_profiles() {
        let mut mysql = profile(1, "mysql", None);
        mysql.kind = ConnectionKind::Mysql;
        mysql.target = "db.example:3307".into();
        mysql.user = Some("app_user".into());
        mysql.database = Some("shop".into());
        mysql.tls = true;
        match server_config_from_profile(&mysql, "pw".into()).unwrap() {
            ServerConfig::Mysql(config) => {
                assert_eq!(config.host, "db.example");
                assert_eq!(config.port, 3307);
                assert_eq!(config.user, "app_user");
                assert_eq!(config.password, "pw");
                assert_eq!(config.database.as_deref(), Some("shop"));
                assert!(config.tls);
            }
            ServerConfig::Mssql(_) => panic!("expected MySQL config"),
        }

        let mut mssql = profile(2, "mssql", None);
        mssql.kind = ConnectionKind::Mssql;
        mssql.target = "db.example:1433".into();
        mssql.database = Some("fanr".into());
        mssql.instance = Some("SQLEXPRESS".into());
        match server_config_from_profile(&mssql, "pw".into()).unwrap() {
            ServerConfig::Mssql(config) => {
                assert_eq!(config.host, "db.example");
                assert_eq!(config.port, 1433);
                assert_eq!(config.user, "sa");
                assert_eq!(config.database.as_deref(), Some("fanr"));
                assert_eq!(config.instance.as_deref(), Some("SQLEXPRESS"));
            }
            ServerConfig::Mysql(_) => panic!("expected MSSQL config"),
        }

        let sqlite = profile(3, "sqlite", None);
        assert!(server_config_from_profile(&sqlite, "pw".into()).is_none());
    }

    #[test]
    fn parses_use_statements() {
        assert_eq!(parse_use_database("USE [fanr];"), Some("fanr".into()));
        assert_eq!(parse_use_database("  use `db`"), Some("db".into()));
        assert_eq!(parse_use_database("USE \"my db\""), Some("my db".into()));
        assert_eq!(parse_use_database("USE fanr"), Some("fanr".into()));
        assert_eq!(parse_use_database("SELECT 1"), None);
        assert_eq!(parse_use_database("user"), None);
        assert_eq!(parse_use_database("USE "), None);
    }

    #[test]
    fn labels_named_instances_without_the_ignored_port() {
        let mut mssql = profile(1, "mssql", None);
        mssql.kind = ConnectionKind::Mssql;
        mssql.target = "db.example:1433".into();
        mssql.instance = Some("SQLEXPRESS".into());
        assert_eq!(connection_target_label(&mssql), "db.example\\SQLEXPRESS");
        mssql.instance = None;
        assert_eq!(connection_target_label(&mssql), "db.example:1433");
        let sqlite = profile(2, "sqlite", None);
        assert_eq!(connection_target_label(&sqlite), "sqlite.db");
    }

    fn table_meta(database: &str, schema: Option<&str>, name: &str, columns: &[(&str, &str)]) -> TableMeta {
        TableMeta {
            database: Some(database.into()),
            schema: schema.map(str::to_string),
            name: name.into(),
            comment: None,
            columns: columns
                .iter()
                .map(|(name, data_type)| ColumnMeta {
                    name: (*name).into(),
                    data_type: (*data_type).into(),
                    primary_key: false,
                    not_null: false,
                    auto_increment: false,
                    default_value: None,
                    computed: None,
                    comment: None,
                    collation: None,
                    persisted: false,
                })
                .collect(),
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            check_constraints: Vec::new(),
            triggers: Vec::new(),
        }
    }

    #[test]
    fn resolves_definition_targets() {
        let mut metadata = Metadata {
            current_database: Some("db".into()),
            ..Metadata::default()
        };
        metadata
            .tables
            .push(table_meta("other", None, "users", &[("id", "bigint")]));
        metadata
            .tables
            .push(table_meta("db", None, "users", &[("id", "bigint")]));
        metadata
            .tables
            .push(table_meta("other", None, "orders", &[("amount", "decimal")]));
        metadata.routines.push(RoutineMeta {
            database: Some("db".into()),
            schema: None,
            name: "fn_double".into(),
            kind: RoutineKind::Function,
        });

        match find_definition(&metadata, "users") {
            Some(DefinitionTarget::Table(table)) => {
                assert_eq!(table.database.as_deref(), Some("db"));
            }
            _ => panic!("users should resolve to the current database table"),
        }
        match find_definition(&metadata, "amount") {
            Some(DefinitionTarget::Table(table)) => assert_eq!(table.name, "orders"),
            _ => panic!("a unique column should resolve to its table"),
        }
        match find_definition(&metadata, "fn_double") {
            Some(DefinitionTarget::Routine(routine)) => {
                assert_eq!(routine.kind, RoutineKind::Function);
                assert_eq!(routine.database.as_deref(), Some("db"));
            }
            _ => panic!("fn_double should resolve to a routine"),
        }
        assert!(find_definition(&metadata, "missing").is_none());
    }

    #[test]
    fn renames_and_truncates_sqlite_tables() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                     INSERT INTO users (name) VALUES ('a');",
                )?;
                Ok(())
            })
            .unwrap();
        let sql = rename_table_sql(ConnectionKind::Sqlite, None, None, "users", "members")
            .unwrap();
        session.execute(&sql, 10).unwrap();
        let rows = session.execute("SELECT name FROM members", 10).unwrap();
        assert_eq!(rows.rows[0][0], DbValue::Text("a".into()));

        let sql = truncate_table_sql(ConnectionKind::Sqlite, None, None, "members");
        session.execute(&sql, 10).unwrap();
        let rows = session.execute("SELECT COUNT(*) FROM members", 10).unwrap();
        assert_eq!(rows.rows[0][0], DbValue::Integer(0));
        let info = session.execute("PRAGMA table_info(members)", 10).unwrap();
        assert_eq!(info.rows.len(), 2);
    }

    #[test]
    fn extracts_and_updates_view_definitions() {
        assert_eq!(
            view_select_body("CREATE VIEW v AS SELECT a AS b FROM t").as_deref(),
            Some("SELECT a AS b FROM t")
        );
        assert_eq!(
            view_select_body(
                "CREATE ALGORITHM=UNDEFINED DEFINER=`root`@`%` SQL SECURITY DEFINER VIEW `v` AS select 1"
            )
            .as_deref(),
            Some("select 1")
        );
        assert_eq!(
            view_select_body(
                "CREATE VIEW [dbo].[v] WITH SCHEMABINDING AS SELECT CASE WHEN 1 THEN 'AS' END"
            )
            .as_deref(),
            Some("SELECT CASE WHEN 1 THEN 'AS' END")
        );
        assert!(view_select_body("SELECT 1").is_none());

        assert_eq!(
            update_view_sql(ConnectionKind::Sqlite, None, None, "v", "SELECT 2").unwrap(),
            "DROP VIEW IF EXISTS \"v\";\nCREATE VIEW \"v\" AS\nSELECT 2;"
        );
        assert_eq!(
            update_view_sql(ConnectionKind::Mysql, Some("db"), None, "v", "SELECT 2").unwrap(),
            "CREATE OR REPLACE VIEW `db`.`v` AS\nSELECT 2;"
        );
        assert_eq!(
            update_view_sql(
                ConnectionKind::Mssql,
                Some("fanr"),
                Some("dbo"),
                "v",
                "SELECT 2"
            )
            .unwrap(),
            "CREATE OR ALTER VIEW [dbo].[v] AS\nSELECT 2;"
        );
        assert!(update_view_sql(ConnectionKind::Sqlite, None, None, "v", " ").is_err());
    }

    #[test]
    fn updates_sqlite_view_in_a_transaction() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute("CREATE TABLE t (id INTEGER)", 10)
            .unwrap();
        session
            .execute("CREATE VIEW v AS SELECT id FROM t", 10)
            .unwrap();
        let sql = update_view_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "v",
            "SELECT id + 1 AS id FROM t",
        )
        .unwrap();
        session
            .with_connection(|connection| {
                let transaction = connection.unchecked_transaction()?;
                transaction.execute_batch(&sql)?;
                transaction.commit()?;
                Ok(())
            })
            .unwrap();
        let rows = session
            .execute(
                "SELECT sql FROM sqlite_schema WHERE type = 'view' AND name = 'v'",
                10,
            )
            .unwrap();
        let definition = rows.rows[0][0].display();
        assert!(definition.contains("id + 1"));
    }

    #[test]
    fn builds_table_comment_sql() {
        assert_eq!(
            table_comment_sql(ConnectionKind::Mysql, Some("db"),
                None, "users", "hello").unwrap(),
            "ALTER TABLE `db`.`users` COMMENT = 'hello';"
        );
        assert!(
            table_comment_sql(ConnectionKind::Sqlite, None,
                None, "users", "hello").is_err()
        );

        let add = table_comment_sql(ConnectionKind::Mssql, Some("dbo"),
            None, "users", "hello").unwrap();
        assert!(add.contains("sp_updateextendedproperty"));
        assert!(add.contains("sp_addextendedproperty"));
        assert!(add.contains("OBJECT_ID(N'[dbo].[users]')"));
        assert!(add.contains("@value=N'hello'"));

        let drop = table_comment_sql(ConnectionKind::Mssql, Some("dbo"),
            None, "users", "").unwrap();
        assert!(drop.contains("sp_dropextendedproperty"));
        assert!(!drop.contains("sp_addextendedproperty"));
    }

    #[test]
    fn builds_foreign_key_sql() {
        let columns = vec!["user_id".to_string()];
        let referenced = vec!["id".to_string()];
        assert_eq!(
            add_foreign_key_sql(
                ConnectionKind::Mysql,
                Some("db"),
                None,
                "orders",
                &ForeignKeySpec {
                    name: "fk_user",
                    columns: &columns,
                    referenced_table: "users",
                    referenced_columns: &referenced,
                    on_delete: "CASCADE",
                    on_update: "NO ACTION",
                },
            )
            .unwrap(),
            "ALTER TABLE `db`.`orders` ADD CONSTRAINT `fk_user` FOREIGN KEY (`user_id`) \
             REFERENCES `db`.`users` (`id`) ON DELETE CASCADE;"
        );
        assert_eq!(
            add_foreign_key_sql(
                ConnectionKind::Mssql,
                None,
                Some("dbo"),
                "orders",
                &ForeignKeySpec {
                    name: "fk_user",
                    columns: &columns,
                    referenced_table: "dbo.users",
                    referenced_columns: &referenced,
                    on_delete: "NO ACTION",
                    on_update: "SET NULL",
                },
            )
            .unwrap(),
            "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [fk_user] FOREIGN KEY ([user_id]) \
             REFERENCES [dbo].[users] ([id]) ON UPDATE SET NULL;"
        );
        assert!(
            add_foreign_key_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "orders",
                &ForeignKeySpec {
                    name: "fk_user",
                    columns: &columns,
                    referenced_table: "users",
                    referenced_columns: &referenced,
                    on_delete: "NO ACTION",
                    on_update: "NO ACTION",
                },
            )
            .is_err()
        );
        assert_eq!(
            drop_foreign_key_sql(ConnectionKind::Mysql, Some("db"),
                None, "orders", "fk_user")
                .unwrap(),
            "ALTER TABLE `db`.`orders` DROP FOREIGN KEY `fk_user`;"
        );
        assert_eq!(
            drop_foreign_key_sql(ConnectionKind::Mssql,
                None, Some("dbo"), "orders", "fk_user")
                .unwrap(),
            "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [fk_user];"
        );
        assert!(drop_foreign_key_sql(ConnectionKind::Sqlite, None,
            None, "orders", "fk_user").is_err());
    }

    #[test]
    fn accepts_sql_and_text_drops_only() {
        assert!(is_sql_path(Path::new("query.sql")));
        assert!(is_sql_path(Path::new("QUERY.SQL")));
        assert!(is_sql_path(Path::new("notes.txt")));
        assert!(!is_sql_path(Path::new("database.db")));
        assert!(!is_sql_path(Path::new("query.sql.bak")));
        assert!(!is_sql_path(Path::new("query")));
    }

    #[test]
    fn builds_and_runs_create_trigger_sql() {
        assert_eq!(
            create_trigger_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "users",
                "trg_users",
                "AFTER",
                "INSERT",
                "SELECT 1"
            )
            .unwrap(),
            "CREATE TRIGGER \"trg_users\" AFTER INSERT ON \"users\"\nBEGIN\nSELECT 1;\nEND;"
        );
        assert_eq!(
            create_trigger_sql(
                ConnectionKind::Mysql,
                Some("db"),
                None,
                "users",
                "trg_users",
                "BEFORE",
                "UPDATE",
                "SET @x = 1;"
            )
            .unwrap(),
            "CREATE TRIGGER `db`.`trg_users` BEFORE UPDATE ON `db`.`users` FOR EACH ROW\nSET @x = 1;"
        );
        assert_eq!(
            create_trigger_sql(
                ConnectionKind::Mssql,
                None,
                Some("dbo"),
                "users",
                "trg_users",
                "AFTER",
                "DELETE",
                "SELECT 1"
            )
            .unwrap(),
            "CREATE TRIGGER [dbo].[trg_users] ON [dbo].[users] AFTER DELETE AS\nBEGIN\nSELECT 1\nEND;"
        );
        assert!(
            create_trigger_sql(
                ConnectionKind::Mysql,
                Some("db"),
                None,
                "users",
                "trg_users",
                "INSTEAD OF",
                "INSERT",
                "SET @x = 1"
            )
            .is_err()
        );
        assert!(
            create_trigger_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "users",
                "",
                "AFTER",
                "INSERT",
                "SELECT 1"
            )
            .is_err()
        );
        assert!(
            create_trigger_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "users",
                "trg_users",
                "AFTER",
                "INSERT",
                " "
            )
            .is_err()
        );

        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch("CREATE TABLE users (id INTEGER PRIMARY KEY);")?;
                Ok(())
            })
            .unwrap();
        session
            .execute(
                &create_trigger_sql(
                    ConnectionKind::Sqlite,
                    None,
                    None,
                    "users",
                    "trg_users",
                    "AFTER",
                    "INSERT",
                    "SELECT 1",
                )
                .unwrap(),
                10,
            )
            .unwrap();
        let created = session
            .execute(
                "SELECT count(*) FROM sqlite_schema \
                 WHERE type = 'trigger' AND name = 'trg_users'",
                10,
            )
            .unwrap();
        assert_eq!(created.rows[0][0].display(), "1");
    }

    #[test]
    fn explains_each_sqlite_statement_independently() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                     CREATE INDEX idx_users_name ON users(name);",
                )?;
                Ok(())
            })
            .unwrap();
        let first = explain_statement(
            &session,
            ConnectionKind::Sqlite,
            "SELECT * FROM users WHERE id = 1",
        )
        .unwrap();
        let second = explain_statement(&session, ConnectionKind::Sqlite, "SELECT 1")
            .unwrap();
        let first_svg = first.to_svg();
        let second_svg = second.to_svg();
        assert!(first_svg.contains("users"));
        assert!(!second_svg.contains("users"));
    }

    #[test]
    fn mssql_transaction_actions_map_to_batches() {
        assert_eq!(mssql_tx_sql(MssqlTxAction::Begin), "BEGIN TRANSACTION");
        assert_eq!(mssql_tx_sql(MssqlTxAction::Commit), "COMMIT TRANSACTION");
        assert_eq!(
            mssql_tx_sql(MssqlTxAction::Rollback),
            "ROLLBACK TRANSACTION"
        );
        assert_eq!(MssqlTxAction::Begin.label(), "开始事务");
        assert_eq!(MssqlTxAction::Rollback.label(), "回滚事务");
    }

    #[test]
    fn builds_routine_call_drop_and_create_sql() {
        let procedure = RoutineRef {
            database: Some("db".into()),
            schema: None,
            name: "refresh".into(),
            kind: RoutineKind::Procedure,
        };
        assert_eq!(
            routine_call_sql(ConnectionKind::Mysql, &procedure).unwrap(),
            "CALL `db`.`refresh`(/* 参数 */);"
        );
        let mssql_procedure = RoutineRef {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "usp_aaa".into(),
            kind: RoutineKind::Procedure,
        };
        assert_eq!(
            routine_call_sql(ConnectionKind::Mssql, &mssql_procedure).unwrap(),
            "EXEC [fanr].[dbo].[usp_aaa] /* 参数 */;"
        );
        let function = RoutineRef {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "fn_double".into(),
            kind: RoutineKind::Function,
        };
        assert_eq!(
            routine_call_sql(ConnectionKind::Mssql, &function).unwrap(),
            "SELECT [fanr].[dbo].[fn_double](/* 参数 */) AS result;"
        );
        assert!(routine_call_sql(ConnectionKind::Sqlite, &procedure).is_err());
        assert_eq!(
            drop_routine_sql(ConnectionKind::Mysql, &procedure).unwrap(),
            "DROP PROCEDURE IF EXISTS `db`.`refresh`;"
        );
        assert_eq!(
            drop_routine_sql(ConnectionKind::Mssql, &function).unwrap(),
            "DROP FUNCTION IF EXISTS [fanr].[dbo].[fn_double];"
        );

        let mut draft = RoutineDraft {
            connection_id: 1,
            database: Some("db".into()),
            schema: None,
            kind: RoutineKind::Procedure,
            name: " refresh ".into(),
            params: "IN p_id INT".into(),
            returns: String::new(),
            body: "SELECT p_id;".into(),
            error: None,
        };
        assert_eq!(
            create_routine_sql(ConnectionKind::Mysql, &draft).unwrap(),
            "CREATE PROCEDURE `db`.`refresh`(IN p_id INT)\nBEGIN\nSELECT p_id;\nEND;"
        );
        draft.kind = RoutineKind::Function;
        draft.returns = "INT".into();
        draft.body = "RETURN p_id * 2;".into();
        assert_eq!(
            create_routine_sql(ConnectionKind::Mysql, &draft).unwrap(),
            "CREATE FUNCTION `db`.`refresh`(IN p_id INT) RETURNS INT\nBEGIN\nRETURN p_id * 2;\nEND;"
        );
        draft.database = Some("fanr".into());
        draft.schema = Some("dbo".into());
        draft.name = "fn_double".into();
        draft.params = "@p_id INT".into();
        assert_eq!(
            create_routine_sql(ConnectionKind::Mssql, &draft).unwrap(),
            "CREATE FUNCTION [fanr].[dbo].[fn_double](@p_id INT)\nRETURNS INT\nAS\nBEGIN\nRETURN p_id * 2;\nEND;"
        );
        draft.kind = RoutineKind::Procedure;
        draft.name = "usp_do".into();
        draft.params = String::new();
        draft.returns = String::new();
        assert_eq!(
            create_routine_sql(ConnectionKind::Mssql, &draft).unwrap(),
            "CREATE PROCEDURE [fanr].[dbo].[usp_do]\nAS\nBEGIN\n    SET NOCOUNT ON;\nRETURN p_id * 2;\nEND;"
        );
        draft.name = " ".into();
        assert!(create_routine_sql(ConnectionKind::Mysql, &draft).is_err());
    }

    #[test]
    fn builds_routine_rename_sql() {
        let mysql_procedure = RoutineRef {
            database: Some("db".into()),
            schema: None,
            name: "refresh".into(),
            kind: RoutineKind::Procedure,
        };
        let definition = "CREATE DEFINER=`root`@`%` PROCEDURE `db`.`refresh`(IN p_id INT)\nBEGIN\nSELECT p_id;\nEND";
        assert_eq!(
            rename_routine_sql(
                ConnectionKind::Mysql,
                &mysql_procedure,
                "rebuild",
                Some(definition)
            )
            .unwrap(),
            "CREATE DEFINER=`root`@`%` PROCEDURE `db`.`rebuild`(IN p_id INT)\nBEGIN\nSELECT p_id;\nEND;\nDROP PROCEDURE IF EXISTS `db`.`refresh`;"
        );
        assert_eq!(
            rename_mysql_routine_definition(definition, RoutineKind::Procedure, "rebuild")
                .unwrap(),
            "CREATE DEFINER=`root`@`%` PROCEDURE `db`.`rebuild`(IN p_id INT)\nBEGIN\nSELECT p_id;\nEND"
        );
        // The keyword inside the DEFINER user name must not be touched.
        let tricky = "CREATE DEFINER=`function`@`%` FUNCTION `double`(x INT) RETURNS INT DETERMINISTIC RETURN x * 2";
        assert_eq!(
            rename_mysql_routine_definition(tricky, RoutineKind::Function, "triple").unwrap(),
            "CREATE DEFINER=`function`@`%` FUNCTION `triple`(x INT) RETURNS INT DETERMINISTIC RETURN x * 2"
        );
        assert!(
            rename_routine_sql(ConnectionKind::Mysql, &mysql_procedure, "rebuild", None).is_err()
        );
        let mssql_function = RoutineRef {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "fn_double".into(),
            kind: RoutineKind::Function,
        };
        assert_eq!(
            rename_routine_sql(ConnectionKind::Mssql, &mssql_function, "fn_triple", None)
                .unwrap(),
            "EXEC sp_rename N'[dbo].[fn_double]', N'fn_triple', N'OBJECT';"
        );
        assert!(
            rename_routine_sql(ConnectionKind::Mssql, &mssql_function, "FN_DOUBLE", None)
                .is_err()
        );
        assert!(
            rename_routine_sql(ConnectionKind::Mssql, &mssql_function, " ", None).is_err()
        );
        assert!(rename_routine_sql(ConnectionKind::Sqlite, &mssql_function, "x", None).is_err());
    }

    #[test]
    fn builds_full_mssql_table_view_ddl() {
        let table = TableMeta {
            database: Some("fanr".into()),
            schema: Some("dbo".into()),
            name: "users".into(),
            comment: None,
            columns: vec![ColumnMeta {
                name: "id".into(),
                data_type: "int".into(),
                primary_key: true,
                not_null: true,
                auto_increment: false,
                default_value: None,
                computed: None,
                comment: None,
                collation: None,
                persisted: false,
            }],
            indexes: vec![
                crate::metadata::IndexMeta {
                    name: "PK_users".into(),
                    unique: true,
                    primary: true,
                    droppable: false,
                    columns: vec!["id".into()],
                    included: Vec::new(),
                    filter: None,
                },
                crate::metadata::IndexMeta {
                    name: "IX_users_active".into(),
                    unique: false,
                    primary: false,
                    droppable: true,
                    columns: vec!["id".into()],
                    included: vec!["name".into()],
                    filter: Some("([active]=(1))".into()),
                },
            ],
            foreign_keys: vec![crate::metadata::ForeignKeyMeta {
                name: "FK_users_role".into(),
                columns: vec!["id".into()],
                referenced_table: "dbo.roles".into(),
                referenced_columns: vec!["id".into()],
                on_delete: "CASCADE".into(),
                on_update: "NO_ACTION".into(),
            }],
            check_constraints: Vec::new(),
            triggers: vec![crate::metadata::TriggerMeta {
                name: "trg_users".into(),
                timing: "AFTER".into(),
                events: "INSERT".into(),
            }],
        };
        let ddl = mssql_table_view_ddl(
            &table,
            &["CREATE TRIGGER [dbo].[trg_users] ON [dbo].[users] AFTER INSERT AS SELECT 1".into()],
        );
        assert!(ddl.contains("CREATE TABLE [dbo].[users]"));
        assert!(ddl.contains(
            "CREATE INDEX [IX_users_active] ON [dbo].[users] ([id]) INCLUDE ([name]) WHERE ([active]=(1));"
        ));
        assert!(!ddl.contains("CREATE INDEX [PK_users]"));
        assert!(ddl.contains(
            "ALTER TABLE [dbo].[users] ADD CONSTRAINT [FK_users_role] FOREIGN KEY ([id]) REFERENCES [dbo].[roles] ([id]) ON DELETE CASCADE;"
        ));
        assert!(ddl.contains(
            "CREATE TRIGGER [dbo].[trg_users] ON [dbo].[users] AFTER INSERT AS SELECT 1;"
        ));
    }

    #[test]
    fn builds_and_runs_create_view_sql() {
        assert_eq!(
            create_view_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "active_users",
                "SELECT * FROM users;"
            )
            .unwrap(),
            "CREATE VIEW \"active_users\" AS\nSELECT * FROM users;"
        );
        assert_eq!(
            create_view_sql(ConnectionKind::Mysql, Some("db"),
                None, "active_users", "SELECT 1")
                .unwrap(),
            "CREATE VIEW `db`.`active_users` AS\nSELECT 1;"
        );
        assert_eq!(
            create_view_sql(ConnectionKind::Mssql, None,
                Some("dbo"), "active_users", "SELECT 1")
                .unwrap(),
            "CREATE VIEW [dbo].[active_users] AS\nSELECT 1;"
        );
        assert!(create_view_sql(ConnectionKind::Sqlite, None,
            None, "", "SELECT 1").is_err());
        assert!(create_view_sql(ConnectionKind::Sqlite, None,
            None, "v", " ; ").is_err());

        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch("CREATE TABLE users (id INTEGER PRIMARY KEY);")?;
                Ok(())
            })
            .unwrap();
        session
            .execute(
                &create_view_sql(
                    ConnectionKind::Sqlite,
                    None,
                    None,
                    "active_users",
                    "SELECT * FROM users",
                )
                .unwrap(),
                10,
            )
            .unwrap();
        let created = session
            .execute(
                "SELECT count(*) FROM sqlite_schema \
                 WHERE type = 'view' AND name = 'active_users'",
                10,
            )
            .unwrap();
        assert_eq!(created.rows[0][0].display(), "1");
    }

    #[test]
    fn builds_check_constraint_sql() {
        assert_eq!(
            add_check_sql(ConnectionKind::Mysql, Some("db"),
                None, "users", "chk_age", "age >= 0")
                .unwrap(),
            "ALTER TABLE `db`.`users` ADD CONSTRAINT `chk_age` CHECK (age >= 0);"
        );
        assert_eq!(
            add_check_sql(
                ConnectionKind::Mssql,
                Some("dbo"),
                None,
                "users",
                "chk_age",
                "age >= 0"
            )
            .unwrap(),
            "ALTER TABLE [dbo].[users] ADD CONSTRAINT [chk_age] CHECK (age >= 0);"
        );
        assert!(
            add_check_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "users",
                "chk_age",
                "age >= 0"
            )
            .is_err()
        );
        assert!(
            add_check_sql(ConnectionKind::Mysql, None,
                None, "users", "", "age >= 0").is_err()
        );
        assert!(add_check_sql(ConnectionKind::Mysql, None,
            None, "users", "chk_age", " ").is_err());
        assert_eq!(
            drop_check_sql(ConnectionKind::Mysql, Some("db"),
                None, "users", "chk_age").unwrap(),
            "ALTER TABLE `db`.`users` DROP CHECK `chk_age`;"
        );
        assert_eq!(
            drop_check_sql(ConnectionKind::Mssql, Some("dbo"),
                None, "users", "chk_age").unwrap(),
            "ALTER TABLE [dbo].[users] DROP CONSTRAINT [chk_age];"
        );
        assert!(drop_check_sql(ConnectionKind::Sqlite, None,
            None, "users", "chk_age").is_err());
    }

    #[test]
    fn builds_and_runs_drop_trigger_sql() {
        assert_eq!(
            drop_trigger_sql(ConnectionKind::Sqlite, None,
                None, "trg_users_ai"),
            "DROP TRIGGER \"trg_users_ai\";"
        );
        assert_eq!(
            drop_trigger_sql(ConnectionKind::Mysql, Some("db"),
                None, "trg_users_ai"),
            "DROP TRIGGER `db`.`trg_users_ai`;"
        );
        assert_eq!(
            drop_trigger_sql(ConnectionKind::Mssql, None,
                Some("dbo"), "trg_users_ai"),
            "DROP TRIGGER [dbo].[trg_users_ai];"
        );

        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY);\
                     CREATE TRIGGER trg_users_ai AFTER INSERT ON users \
                         BEGIN SELECT 1; END;",
                )?;
                Ok(())
            })
            .unwrap();
        session
            .execute(
                &drop_trigger_sql(ConnectionKind::Sqlite, None,
                    None, "trg_users_ai"),
                10,
            )
            .unwrap();
        let remaining = session
            .execute(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'trigger'",
                10,
            )
            .unwrap();
        assert_eq!(remaining.rows[0][0].display(), "0");
    }

    #[test]
    fn builds_modify_column_sql() {
        let column = ColumnMeta {
            name: "age".into(),
            data_type: "INT".into(),
            primary_key: false,
            not_null: true,
            auto_increment: false,
            default_value: Some("0".into()),
            computed: None,
            comment: None,
            collation: None,
            persisted: false,
        };
        assert_eq!(
            modify_column_sql(ConnectionKind::Mysql, Some("db"),
                None, "users", &column, "BIGINT")
                .unwrap(),
            "ALTER TABLE `db`.`users` MODIFY COLUMN `age` BIGINT NOT NULL DEFAULT 0;"
        );
        assert_eq!(
            modify_column_sql(ConnectionKind::Mssql, Some("dbo"),
                None, "users", &column, "BIGINT")
                .unwrap(),
            "ALTER TABLE [dbo].[users] ALTER COLUMN [age] BIGINT NOT NULL;"
        );
        assert!(
            modify_column_sql(ConnectionKind::Sqlite, None,
                None, "users", &column, "BIGINT").is_err()
        );

        let identity = ColumnMeta {
            name: "id".into(),
            data_type: "INT".into(),
            primary_key: true,
            not_null: true,
            auto_increment: true,
            default_value: None,
            computed: None,
            comment: None,
            collation: None,
            persisted: false,
        };
        assert_eq!(
            modify_column_sql(ConnectionKind::Mysql, Some("db"),
                None, "users", &identity, "BIGINT")
                .unwrap(),
            "ALTER TABLE `db`.`users` MODIFY COLUMN `id` BIGINT NOT NULL AUTO_INCREMENT;"
        );
    }

    #[test]
    fn builds_and_parses_mssql_agent_jobs() {
        assert!(mssql_agent_jobs_sql().contains("msdb.dbo.sysjobs"));
        assert_eq!(
            mssql_agent_action_sql(AgentAction::Start, "nightly's"),
            "EXEC msdb.dbo.sp_start_job @job_name = N'nightly''s';"
        );
        assert_eq!(
            mssql_agent_action_sql(AgentAction::Stop, "nightly"),
            "EXEC msdb.dbo.sp_stop_job @job_name = N'nightly';"
        );
        assert_eq!(
            mssql_agent_action_sql(AgentAction::Enable, "nightly"),
            "EXEC msdb.dbo.sp_update_job @job_name = N'nightly', @enabled = 1;"
        );
        assert_eq!(
            mssql_agent_action_sql(AgentAction::Disable, "nightly"),
            "EXEC msdb.dbo.sp_update_job @job_name = N'nightly', @enabled = 0;"
        );
        assert!(mssql_agent_history_sql("nightly").contains("j.name = N'nightly'"));
        let script = mssql_agent_update_script("nightly");
        assert!(script.contains("@enabled = 1"));
        assert!(script.contains("@enabled = 0"));

        let result = dbcraft_core::QueryResult {
            columns: Vec::new(),
            rows: vec![
                vec![
                    DbValue::Text("backup".into()),
                    DbValue::Integer(1),
                    DbValue::Text("每日备份".into()),
                ],
                vec![
                    DbValue::Text("cleanup".into()),
                    DbValue::Integer(0),
                    DbValue::Text(String::new()),
                ],
            ],
            affected_rows: None,
            elapsed: Duration::ZERO,
            truncated: false,
        };
        let jobs = parse_agent_jobs(&result);
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].name, "backup");
        assert!(jobs[0].enabled);
        assert_eq!(jobs[0].description, "每日备份");
        assert!(!jobs[1].enabled);

        let history = dbcraft_core::QueryResult {
            columns: Vec::new(),
            rows: vec![vec![
                DbValue::Text("20261214".into()),
                DbValue::Integer(230000),
                DbValue::Integer(0),
                DbValue::Text("(作业结果)".into()),
                DbValue::Integer(1),
                DbValue::Text("完成".into()),
            ]],
            affected_rows: None,
            elapsed: Duration::ZERO,
            truncated: false,
        };
        let lines = parse_agent_history(&history);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("20261214 230000"));
        assert!(lines[0].contains("成功"));
        assert!(lines[0].contains("完成"));
    }

    #[test]
    fn builds_column_attribute_sql() {
        let column = ColumnMeta {
            name: "age".into(),
            data_type: "INT".into(),
            primary_key: false,
            not_null: true,
            auto_increment: false,
            default_value: Some("0".into()),
            computed: None,
            comment: None,
            collation: None,
            persisted: false,
        };
        assert_eq!(
            column_attr_sql(
                ConnectionKind::Mysql,
                Some("db"),
                None,
                "users",
                &column,
                "7",
                "年龄",
                "id",
            )
            .unwrap(),
            vec![
                "ALTER TABLE `db`.`users` MODIFY COLUMN `age` INT NOT NULL DEFAULT 7 COMMENT '年龄' AFTER `id`;"
                    .to_string()
            ]
        );
        assert_eq!(
            column_attr_sql(
                ConnectionKind::Mysql,
                Some("db"),
                None,
                "users",
                &column,
                "",
                "",
                "__first__",
            )
            .unwrap(),
            vec![
                "ALTER TABLE `db`.`users` MODIFY COLUMN `age` INT NOT NULL FIRST;".to_string()
            ]
        );
        assert!(
            column_attr_sql(
                ConnectionKind::Mysql,
                Some("db"),
                None,
                "users",
                &column,
                "0",
                "",
                "",
            )
            .is_err()
        );
        assert!(
            column_attr_sql(
                ConnectionKind::Sqlite,
                None,
                None,
                "users",
                &column,
                "7",
                "x",
                "",
            )
            .is_err()
        );

        let mssql_column = ColumnMeta {
            name: "age".into(),
            data_type: "int".into(),
            primary_key: false,
            not_null: true,
            auto_increment: false,
            default_value: Some("((0))".into()),
            computed: None,
            comment: Some("old".into()),
            collation: None,
            persisted: false,
        };
        let statements = column_attr_sql(
            ConnectionKind::Mssql,
            Some("db"),
            Some("dbo"),
            "users",
            &mssql_column,
            "(5)",
            "new 'comment'",
            "",
        )
        .unwrap();
        assert_eq!(statements.len(), 3);
        assert!(statements[0].contains("sys.default_constraints"));
        assert!(statements[0].contains("DROP CONSTRAINT"));
        assert_eq!(
            statements[1],
            "ALTER TABLE [db].[dbo].[users] ADD DEFAULT (5) FOR [age];"
        );
        assert!(statements[2].contains("sp_updateextendedproperty"));
        assert!(statements[2].contains("sp_addextendedproperty"));
        assert!(statements[2].contains("@value=N'new ''comment'''"));
        let clear = column_attr_sql(
            ConnectionKind::Mssql,
            Some("db"),
            Some("dbo"),
            "users",
            &mssql_column,
            "((0))",
            "",
            "",
        )
        .unwrap();
        assert_eq!(clear.len(), 1);
        assert!(clear[0].contains("sp_dropextendedproperty"));
        assert!(
            column_attr_sql(
                ConnectionKind::Mssql,
                Some("db"),
                Some("dbo"),
                "users",
                &mssql_column,
                "((0))",
                "old",
                "",
            )
            .is_err()
        );
    }

    #[test]
    fn renames_sqlite_columns() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, note TEXT);\
                     INSERT INTO users (note) VALUES ('a');",
                )?;
                Ok(())
            })
            .unwrap();
        let sql = rename_column_sql(ConnectionKind::Sqlite, None,
            None, "users", "note", "label").unwrap();
        session.execute(&sql, 10).unwrap();
        let rows = session.execute("SELECT label FROM users", 10).unwrap();
        assert_eq!(rows.rows[0][0], DbValue::Text("a".into()));
        let info = session.execute("PRAGMA table_info(users)", 10).unwrap();
        assert!(info.rows.iter().any(|row| {
            row.get(1) == Some(&DbValue::Text("label".into()))
        }));
    }

    #[test]
    fn adds_and_drops_sqlite_columns() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\
                     INSERT INTO users (name) VALUES ('a');",
                )?;
                Ok(())
            })
            .unwrap();
        let add = add_column_sql(
            ConnectionKind::Sqlite,
            None,
            None,
            "users",
            "age",
            "INTEGER",
            false,
            "7",
        )
        .unwrap();
        session.execute(&add, 10).unwrap();
        let rows = session.execute("SELECT age FROM users", 10).unwrap();
        assert_eq!(rows.rows[0][0], DbValue::Integer(7));

        let drop = drop_column_sql(ConnectionKind::Sqlite, None,
            None, "users", "age");
        session.execute(&drop, 10).unwrap();
        let info = session.execute("PRAGMA table_info(users)", 10).unwrap();
        assert!(!info.rows.iter().any(|row| {
            row.get(1) == Some(&DbValue::Text("age".into()))
        }));
    }

    #[test]
    fn parses_index_column_lists() {
        assert_eq!(
            parse_index_columns(" `a` , \"b\", [c], , "),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn quotes_server_identifiers_for_preview_queries() {
        assert_eq!(quote_identifier_for(ConnectionKind::Mysql, "a`b"), "`a``b`");
        assert_eq!(quote_identifier_for(ConnectionKind::Mssql, "a]b"), "[a]]b]");
        let users = TableRef {
            database: None,
            schema: None,
            name: "users".into(),
        };
        assert!(select_preview_sql(ConnectionKind::Mysql, &users).contains("LIMIT 100"));
        assert!(select_preview_sql(ConnectionKind::Mssql, &users).contains("TOP 100"));
        let qualified = TableRef {
            database: Some("shop".into()),
            schema: None,
            name: "users".into(),
        };
        assert!(
            select_preview_sql(ConnectionKind::Mysql, &qualified).contains("FROM `shop`.`users`")
        );
    }

    #[test]
    fn mysql_table_query_uses_backticks_and_limit() {
        let (sql, params) = table_sql(
            ConnectionKind::Mysql,
            &TableRef {
                database: Some("shop".into()),
                schema: None,
                name: "a`b".into(),
            },
            1,
            20,
            "",
            &[ColumnFilter {
                column: "na`me".into(),
                data_type: "VARCHAR(50)".into(),
                op: FilterOp::Contains,
                value: "50%_off".into(),
            }],
            &[SortSpec {
                column: "id".into(),
                descending: true,
            }],
        );
        assert!(sql.contains("FROM `shop`.`a``b`"));
        assert!(sql.contains("WHERE `na``me` LIKE ? ESCAPE '!'"));
        assert!(sql.contains("ORDER BY `id` DESC"));
        assert!(sql.contains("LIMIT 20 OFFSET 20;"));
        assert_eq!(params, vec![DbValue::Text("%50!%!_off%".into())]);
    }

    #[test]
    fn server_table_pages_support_expected_actions() {
        assert!(supports_table_page(ConnectionKind::Mysql));
        assert!(supports_inline_edit(ConnectionKind::Mysql));
        assert!(supports_inline_edit(ConnectionKind::Sqlite));
        assert!(supports_table_page(ConnectionKind::Mssql));
        assert!(supports_inline_edit(ConnectionKind::Mssql));
        assert!(supports_ddl(ConnectionKind::Mssql));
    }

    #[test]
    fn builds_mssql_create_table_ddl() {
        let table = TableMeta {
            database: None,
            schema: Some("dbo".into()),
            name: "users".into(),
            comment: None,
            columns: vec![
                ColumnMeta {
                    name: "id".into(),
                    data_type: "int".into(),
                    primary_key: true,
                    not_null: true,
                    auto_increment: true,
                    default_value: None,
                    computed: None,
                    comment: None,
                    collation: None,
                    persisted: false,
                },
                ColumnMeta {
                    name: "name".into(),
                    data_type: "nvarchar(100)".into(),
                    primary_key: false,
                    not_null: true,
                    auto_increment: false,
                    default_value: Some("('')".into()),
                    computed: None,
                    comment: None,
                    collation: None,
                    persisted: false,
                },
            ],
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            check_constraints: vec![crate::metadata::CheckMeta {
                name: "CK_users_name".into(),
                expression: "([name]<>'')".into(),
            }],
            triggers: Vec::new(),
        };
        let ddl = mssql_create_table_ddl(&table);
        assert!(ddl.contains("CREATE TABLE [dbo].[users]"));
        assert!(ddl.contains("[id] int IDENTITY(1,1) NOT NULL"));
        assert!(ddl.contains("[name] nvarchar(100) NOT NULL DEFAULT ('')"));
        assert!(ddl.contains("PRIMARY KEY ([id])"));
        assert!(ddl.contains("CONSTRAINT [CK_users_name] CHECK ([name]<>'')"));
    }

    #[test]
    fn selects_rowid_for_sqlite_tables_without_primary_key() {
        let table = TableRef {
            database: None,
            schema: None,
            name: "notes".into(),
        };
        let (sql, params) = table_sql_with_rowid(
            ConnectionKind::Sqlite,
            &table,
            0,
            50,
            "",
            &[],
            &[],
            Some("rowid"),
        );
        assert!(params.is_empty());
        assert!(sql.starts_with("SELECT *, rowid\nFROM \"notes\"\n"));
        let plain = table_sql_with_rowid(
            ConnectionKind::Sqlite,
            &table,
            0,
            50,
            "",
            &[],
            &[],
            None,
        );
        assert!(plain.0.starts_with("SELECT *\nFROM \"notes\"\n"));
    }

    #[test]
    fn mssql_table_query_uses_schema_and_offset_fetch() {
        let table = TableRef {
            database: None,
            schema: Some("dbo".into()),
            name: "users".into(),
        };
        let (sql, params) = table_sql(ConnectionKind::Mssql, &table, 2, 50, "", &[], &[]);
        assert!(params.is_empty());
        assert!(sql.contains("FROM [dbo].[users]"));
        assert!(sql.contains("ORDER BY (SELECT NULL)"));
        assert!(sql.contains("OFFSET 100 ROWS\nFETCH NEXT 50 ROWS ONLY;"));
        assert!(!sql.contains("LIMIT"));

        let sorted = table_sql(
            ConnectionKind::Mssql,
            &table,
            0,
            20,
            "",
            &[],
            &[SortSpec {
                column: "name".into(),
                descending: true,
            }],
        )
        .0;
        assert!(sorted.contains("ORDER BY [name] DESC\nOFFSET 0 ROWS"));
        assert!(!sorted.contains("(SELECT NULL)"));
    }

    #[test]
    fn splits_server_targets_and_uses_default_ports() {
        assert_eq!(
            split_server_target("db.example:3307", 3306),
            ("db.example".into(), "3307".into())
        );
        assert_eq!(
            split_server_target("db.example", 3306),
            ("db.example".into(), "3306".into())
        );
        assert_eq!(
            split_server_target("[::1]:1433", 3306),
            ("[::1]".into(), "1433".into())
        );
    }

    #[test]
    fn table_query_places_multi_column_sort_before_limit() {
        let (sql, params) = table_sql(
            ConnectionKind::Sqlite,
            &TableRef {
                database: None,
                schema: None,
                name: "users".into(),
            },
            2,
            50,
            "id > 0",
            &[],
            &[
                SortSpec {
                    column: "name".into(),
                    descending: false,
                },
                SortSpec {
                    column: "id".into(),
                    descending: true,
                },
            ],
        );
        assert!(params.is_empty());
        assert!(
            sql.contains("WHERE (id > 0)\nORDER BY \"name\", \"id\" DESC\nLIMIT 50 OFFSET 100;")
        );
    }

    #[test]
    fn table_filters_bind_typed_values_and_escape_like() {
        let (sql, params) = table_sql(
            ConnectionKind::Sqlite,
            &TableRef {
                database: None,
                schema: None,
                name: "users".into(),
            },
            0,
            50,
            "",
            &[
                ColumnFilter {
                    column: "name".into(),
                    data_type: "TEXT".into(),
                    op: FilterOp::Contains,
                    value: "50%_off".into(),
                },
                ColumnFilter {
                    column: "id".into(),
                    data_type: "INTEGER".into(),
                    op: FilterOp::GreaterEqual,
                    value: "10".into(),
                },
                ColumnFilter {
                    column: "email".into(),
                    data_type: "TEXT".into(),
                    op: FilterOp::IsNull,
                    value: String::new(),
                },
            ],
            &[],
        );
        assert!(
            sql.contains(
                "WHERE \"name\" LIKE ? ESCAPE '!' AND \"id\" >= ? AND \"email\" IS NULL\n"
            )
        );
        assert_eq!(
            params,
            vec![DbValue::Text("%50!%!_off%".into()), DbValue::Integer(10)]
        );
    }

    #[test]
    fn empty_numeric_filters_are_ignored() {
        let (sql, params) = table_sql(
            ConnectionKind::Sqlite,
            &TableRef {
                database: None,
                schema: None,
                name: "users".into(),
            },
            0,
            50,
            "",
            &[ColumnFilter {
                column: "id".into(),
                data_type: "INTEGER".into(),
                op: FilterOp::Equals,
                value: String::new(),
            }],
            &[],
        );
        assert!(!sql.contains("WHERE"));
        assert!(params.is_empty());
    }

    fn test_column(name: &str, data_type: &str, primary_key: bool) -> NewColumn {
        NewColumn {
            name: name.into(),
            data_type: data_type.into(),
            primary_key,
            autoincrement: false,
            not_null: primary_key,
            default_value: String::new(),
        }
    }

    #[test]
    fn builds_create_table_sql() {
        let mut id = test_column("id", "INTEGER", true);
        id.autoincrement = true;
        let draft = CreateTableDraft {
            connection_id: 1,
            kind: ConnectionKind::Sqlite,
            database: None,
            schema: None,
            name: "users".into(),
            columns: vec![id, test_column("name", "TEXT", false)],
            error: None,
        };
        let sql = create_table_sql(&draft).unwrap();
        assert!(sql.starts_with("CREATE TABLE \"users\" ("));
        assert!(sql.contains("\"id\" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL"));
        assert!(sql.ends_with(");"));
    }

    #[test]
    fn builds_mysql_create_table_sql() {
        let mut id = test_column("id", "BIGINT", true);
        id.autoincrement = true;
        let draft = CreateTableDraft {
            connection_id: 1,
            kind: ConnectionKind::Mysql,
            database: Some("shop".into()),
            schema: None,
            name: "users".into(),
            columns: vec![id, test_column("name", "VARCHAR(255)", false)],
            error: None,
        };
        let sql = create_table_sql(&draft).unwrap();
        assert!(sql.starts_with("CREATE TABLE `shop`.`users` ("));
        assert!(sql.contains("`id` BIGINT AUTO_INCREMENT NOT NULL"));
        assert!(sql.contains("PRIMARY KEY (`id`)"));
    }

    #[test]
    fn builds_mssql_create_table_sql() {
        let mut id = test_column("id", "INT", true);
        id.autoincrement = true;
        let draft = CreateTableDraft {
            connection_id: 1,
            kind: ConnectionKind::Mssql,
            database: None,
            schema: Some("dbo".into()),
            name: "users".into(),
            columns: vec![id, test_column("name", "NVARCHAR(255)", false)],
            error: None,
        };
        let sql = create_table_sql(&draft).unwrap();
        assert!(sql.starts_with("CREATE TABLE [dbo].[users] ("));
        assert!(sql.contains("[id] INT IDENTITY(1,1) NOT NULL"));
        assert!(sql.contains("PRIMARY KEY ([id])"));
    }

    #[test]
    fn builds_composite_primary_key() {
        let draft = CreateTableDraft {
            connection_id: 1,
            kind: ConnectionKind::Sqlite,
            database: None,
            schema: None,
            name: "members".into(),
            columns: vec![
                test_column("team_id", "INTEGER", true),
                test_column("user_id", "INTEGER", true),
            ],
            error: None,
        };
        let sql = create_table_sql(&draft).unwrap();
        assert!(sql.contains("PRIMARY KEY (\"team_id\", \"user_id\")"));
        assert!(!sql.contains("\"team_id\" INTEGER PRIMARY KEY"));
    }

    #[test]
    fn rejects_duplicate_column_names() {
        let draft = CreateTableDraft {
            connection_id: 1,
            kind: ConnectionKind::Sqlite,
            database: None,
            schema: None,
            name: "bad".into(),
            columns: vec![
                test_column("id", "INTEGER", true),
                test_column("ID", "TEXT", false),
            ],
            error: None,
        };
        assert!(create_table_sql(&draft).is_err());
    }

    #[test]
    fn maps_editor_positions_to_character_offsets() {
        let text = "SELECT 1;\nSELECT '汉字';\n";
        assert_eq!(cursor_char_offset(text, 0, 7), 7);
        assert_eq!(cursor_char_offset(text, 1, 8), 18);
        assert_eq!(cursor_char_offset(text, 99, 0), text.chars().count());
    }

    #[test]
    fn parses_insert_values_by_declared_type() {
        assert_eq!(insert_value("42", "INTEGER", true), DbValue::Integer(42));
        assert_eq!(insert_value("1.5", "REAL", true), DbValue::Real(1.5));
        assert_eq!(
            insert_value("hello", "TEXT", true),
            DbValue::Text("hello".into())
        );
        assert_eq!(insert_value("NULL", "TEXT", true), DbValue::Null);
        assert_eq!(insert_value("", "TEXT", false), DbValue::Null);
        assert_eq!(insert_value("", "TEXT", true), DbValue::Text(String::new()));
    }

    #[test]
    fn definition_snippets_are_case_insensitive_and_trimmed() {
        let text = "CREATE VIEW v AS\nSELECT * FROM users WHERE name = 'NEEDLE'";
        let snippet = definition_snippet(text, "needle");
        assert!(snippet.contains("NEEDLE"));
        assert!(!snippet.contains('\n'));
    }

    #[test]
    fn searches_sqlite_definition_bodies() {
        let path = std::env::temp_dir().join(format!(
            "dbcraft-def-search-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let session = SqliteSession::open(&path).unwrap();
            session
                .with_connection(|connection| {
                    connection.execute_batch(
                        "CREATE TABLE needle_table (id INTEGER, note TEXT);\
                         CREATE VIEW needle_view AS SELECT id, note FROM needle_table;",
                    )?;
                    Ok(())
                })
                .unwrap();
        }
        let mut connection = profile(7, "local", None);
        connection.target = path.to_string_lossy().to_string();
        let matches = search_definition_text(
            &[(connection, None, vec!["main".to_string()])],
            "needle",
            true,
        );
        assert!(matches.iter().any(|item| item.label == "needle_table"));
        assert!(matches.iter().any(|item| item.label == "needle_view"));
        assert!(matches.iter().all(|item| item.detail.starts_with("定义 · ")));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn expands_snippet_placeholders() {
        let (text, cursors) =
            expand_snippet("SELECT {{selection}} FROM {{cursor}} WHERE {{cursor}}", "name");
        assert_eq!(text, "SELECT name FROM  WHERE ");
        assert_eq!(
            cursors,
            vec![
                "SELECT name FROM ".chars().count(),
                "SELECT name FROM  WHERE ".chars().count()
            ]
        );
    }

    #[test]
    fn reads_the_snippet_word_before_the_cursor() {
        let editor = EditorState::new("snippet-test", "SELECT sel");
        editor.set_selection(Selection::caret(Pos::new(0, 10)));
        let (replace, selected, word) = snippet_word(&editor).unwrap();
        assert_eq!(word, "sel");
        assert!(selected.is_empty());
        assert_eq!(replace.span().start, Pos::new(0, 7));
    }

    #[test]
    fn finds_builtin_and_custom_snippets() {
        let custom = vec![CustomSnippet {
            name: "my".into(),
            body: "SELECT 1;".into(),
        }];
        assert_eq!(
            find_snippet(&custom, Dialect::Sqlite, "my"),
            Some("SELECT 1;")
        );
        assert!(find_snippet(&custom, Dialect::Sqlite, "sel").is_some());
    }

    #[test]
    fn parses_sqlite_create_table_body_and_options() {
        let sql = "CREATE TABLE \"weird(name)\" (\n  \"id\" INTEGER PRIMARY KEY,\n  \
                   [label] TEXT CHECK (label <> 'a,b'),\n  amount REAL\n) WITHOUT ROWID";
        let (body, suffix) = sqlite_create_table_parts(sql).unwrap();
        assert!(body.contains("\"id\" INTEGER"));
        assert_eq!(suffix, "WITHOUT ROWID");
        assert_eq!(sqlite_copy_columns(&body), vec!["id", "label", "amount"]);
    }

    #[test]
    fn skips_generated_columns_and_table_constraints() {
        let body = "a INTEGER, b INTEGER GENERATED ALWAYS AS (a * 2) STORED, \
                    c AS (a + 1), PRIMARY KEY (a), CHECK (a > 0)";
        assert_eq!(sqlite_copy_columns(body), vec!["a"]);
    }

    #[test]
    fn rebuilds_a_sqlite_table_and_preserves_data_indexes_and_triggers() {
        let session = SqliteSession::open_in_memory().unwrap();
        session
            .execute(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, age TEXT)",
                10,
            )
            .unwrap();
        session
            .execute("CREATE INDEX idx_users_name ON users(name)", 10)
            .unwrap();
        session
            .execute(
                "CREATE TRIGGER users_ai AFTER INSERT ON users BEGIN SELECT 1; END",
                10,
            )
            .unwrap();
        session
            .execute(
                "INSERT INTO users (id, name, age) VALUES (1, 'a', '1'), (2, 'b', '2')",
                10,
            )
            .unwrap();

        let plan = sqlite_rebuild_plan(
            &session,
            "users",
            "id INTEGER PRIMARY KEY, name TEXT NOT NULL, age INTEGER",
            "",
        )
        .unwrap();
        assert_eq!(plan.copy_columns, vec!["id", "name", "age"]);
        assert!(plan.temp_table.starts_with("__dbcraft_rebuild_users"));

        session.execute("PRAGMA foreign_keys = OFF", 1).unwrap();
        session.execute("PRAGMA legacy_alter_table = ON", 1).unwrap();
        let statements = plan
            .statements
            .iter()
            .map(|sql| ParamStatement::new(sql.clone(), Vec::new()))
            .collect::<Vec<_>>();
        session.execute_params_batch(&statements).unwrap();
        session.execute("PRAGMA legacy_alter_table = OFF", 1).unwrap();
        session.execute("PRAGMA foreign_keys = ON", 1).unwrap();

        let rows = session
            .execute(
                "SELECT id, name, age, typeof(age) FROM users ORDER BY id",
                10,
            )
            .unwrap();
        assert_eq!(rows.rows.len(), 2);
        assert_eq!(rows.rows[1][1], DbValue::Text("b".into()));
        assert_eq!(rows.rows[0][2], DbValue::Integer(1));
        assert_eq!(rows.rows[0][3], DbValue::Text("integer".into()));

        let index = session
            .execute(
                "SELECT name FROM sqlite_schema WHERE type = 'index' AND name = 'idx_users_name'",
                10,
            )
            .unwrap();
        assert_eq!(index.rows.len(), 1);
        let trigger = session
            .execute(
                "SELECT name FROM sqlite_schema WHERE type = 'trigger' AND name = 'users_ai'",
                10,
            )
            .unwrap();
        assert_eq!(trigger.rows.len(), 1);
        let temp = session
            .execute(
                "SELECT name FROM sqlite_schema WHERE name LIKE '__dbcraft_rebuild%'",
                10,
            )
            .unwrap();
        assert!(temp.rows.is_empty());
    }

    fn live_env(name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|value| !value.trim().is_empty())
    }

    fn live_mssql_session() -> Option<MssqlSession> {
        let host = live_env("DBCRAFT_MSSQL_HOST")?;
        let config = MssqlConfig {
            host,
            port: live_env("DBCRAFT_MSSQL_PORT")
                .and_then(|value| value.parse().ok())
                .unwrap_or(1433),
            user: live_env("DBCRAFT_MSSQL_USER")?,
            password: live_env("DBCRAFT_MSSQL_PASSWORD").unwrap_or_default(),
            database: live_env("DBCRAFT_MSSQL_DATABASE"),
            instance: live_env("DBCRAFT_MSSQL_INSTANCE"),
        };
        Some(MssqlSession::connect(config).expect("connect to live MSSQL"))
    }

    fn live_mysql_session() -> Option<MysqlSession> {
        let host = live_env("DBCRAFT_MYSQL_HOST")?;
        let config = MysqlConfig {
            host,
            port: live_env("DBCRAFT_MYSQL_PORT")
                .and_then(|value| value.parse().ok())
                .unwrap_or(3306),
            user: live_env("DBCRAFT_MYSQL_USER")?,
            password: live_env("DBCRAFT_MYSQL_PASSWORD").unwrap_or_default(),
            database: live_env("DBCRAFT_MYSQL_DATABASE"),
            tls: live_env("DBCRAFT_MYSQL_TLS")
                .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true")),
        };
        Some(MysqlSession::connect(config).expect("connect to live MySQL"))
    }

    #[test]
    #[ignore = "requires DBCRAFT_MSSQL_* environment variables"]
    fn live_mssql_metadata_ddl_agent_and_system_toggle() {
        let Some(session) = live_mssql_session() else {
            return;
        };
        let _ = session.execute(
            "IF OBJECT_ID('dbo.dbcraft_verify_meta', 'U') IS NOT NULL \
             DROP TABLE dbo.dbcraft_verify_meta",
            10,
        );
        session
            .execute(
                "CREATE TABLE dbo.dbcraft_verify_meta (\
                   id INT IDENTITY(1,1) PRIMARY KEY, \
                   name NVARCHAR(50) COLLATE Chinese_PRC_CI_AS NOT NULL DEFAULT (N''), \
                   amount INT NOT NULL, \
                   CONSTRAINT CK_dbcraft_verify_amount CHECK (amount >= 0))",
                10,
            )
            .unwrap();
        session
            .execute(
                "CREATE INDEX IX_dbcraft_verify_name ON dbo.dbcraft_verify_meta(name) \
                 INCLUDE (amount) WHERE amount > 0",
                10,
            )
            .unwrap();
        session
            .execute(
                "EXEC sp_addextendedproperty @name=N'MS_Description', @value=N'verify table', \
                 @level0type=N'SCHEMA', @level0name=N'dbo', \
                 @level1type=N'TABLE', @level1name=N'dbcraft_verify_meta'",
                10,
            )
            .unwrap();
        session
            .execute(
                "EXEC sp_addextendedproperty @name=N'MS_Description', @value=N'名称', \
                 @level0type=N'SCHEMA', @level0name=N'dbo', \
                 @level1type=N'TABLE', @level1name=N'dbcraft_verify_meta', \
                 @level2type=N'COLUMN', @level2name=N'name'",
                10,
            )
            .unwrap();

        let metadata = Metadata::load_mssql(&session, false);
        assert_eq!(metadata.error, None);
        let current_database = metadata.current_database.clone().unwrap();
        let table = metadata
            .find_table(Some(&current_database), Some("dbo"), "dbcraft_verify_meta")
            .expect("verify table in metadata");
        assert_eq!(table.comment.as_deref(), Some("verify table"));
        assert_eq!(
            table.columns[1].collation.as_deref(),
            Some("Chinese_PRC_CI_AS")
        );
        assert_eq!(table.columns[1].comment.as_deref(), Some("名称"));
        assert!(table.columns[0].auto_increment);
        assert_eq!(table.check_constraints.len(), 1);
        let index = table
            .indexes
            .iter()
            .find(|index| index.name == "IX_dbcraft_verify_name")
            .expect("verify index");
        assert_eq!(index.included, vec!["amount".to_string()]);
        assert!(
            index
                .filter
                .as_deref()
                .is_some_and(|filter| filter.contains("amount"))
        );
        let ddl = mssql_table_view_ddl(table, &[]);
        assert!(ddl.contains("COLLATE Chinese_PRC_CI_AS"));
        assert!(ddl.contains("INCLUDE ([amount])"));
        assert!(ddl.contains("sp_addextendedproperty"));
        assert!(ddl.contains("@value=N'verify table'"));
        assert!(ddl.contains("@level2name=N'name'"));

        let jobs = parse_agent_jobs(&session.execute(mssql_agent_jobs_sql(), 100).unwrap());
        if let Some(job) = jobs.first() {
            let history_result = session
                .execute(&mssql_agent_history_sql(&job.name), 100)
                .unwrap();
            let lines = parse_agent_history(&history_result);
            if !history_result.rows.is_empty() {
                assert!(!lines.is_empty());
                assert!(lines[0].contains("步骤"));
            }
            assert_eq!(
                mssql_agent_update_script(&job.name)
                    .matches("sp_update_job")
                    .count(),
                2
            );
        }

        let all = Metadata::load_mssql(&session, true);
        assert!(all.databases.iter().any(|database| database == "master"));
        assert!(
            all.routines
                .iter()
                .any(|routine| routine.schema.as_deref() == Some("sys"))
        );

        session
            .execute("DROP TABLE dbo.dbcraft_verify_meta", 10)
            .unwrap();
        let metadata = Metadata::load_mssql(&session, false);
        assert!(
            metadata
                .find_table(Some(&current_database), Some("dbo"), "dbcraft_verify_meta")
                .is_none()
        );
    }

    #[test]
    #[ignore = "requires DBCRAFT_MSSQL_* environment variables"]
    fn live_mssql_transactions_and_exec_plans() {
        let Some(session) = live_mssql_session() else {
            return;
        };
        session
            .execute(mssql_tx_sql(MssqlTxAction::Begin), 1)
            .unwrap();
        let count = session.execute("SELECT @@TRANCOUNT", 10).unwrap();
        assert_eq!(count.rows[0][0].display(), "1");
        session
            .execute(mssql_tx_sql(MssqlTxAction::Rollback), 1)
            .unwrap();
        let count = session.execute("SELECT @@TRANCOUNT", 10).unwrap();
        assert_eq!(count.rows[0][0].display(), "0");

        session
            .execute(
                "IF OBJECT_ID('dbo.dbcraft_verify_plan_proc', 'P') IS NOT NULL \
                 DROP PROCEDURE dbo.dbcraft_verify_plan_proc",
                10,
            )
            .unwrap();
        session
            .execute(
                "IF OBJECT_ID('dbo.dbcraft_verify_plan_table', 'U') IS NOT NULL \
                 DROP TABLE dbo.dbcraft_verify_plan_table",
                10,
            )
            .unwrap();
        session
            .execute(
                "CREATE TABLE dbo.dbcraft_verify_plan_table (\
                   id INT PRIMARY KEY, note NVARCHAR(50)); \
                 INSERT INTO dbo.dbcraft_verify_plan_table VALUES (1, N'a'), (2, N'b');",
                10,
            )
            .unwrap();
        session
            .execute(
                "CREATE PROCEDURE dbo.dbcraft_verify_plan_proc AS \
                 BEGIN SET NOCOUNT ON; \
                   SELECT * FROM dbo.dbcraft_verify_plan_table; \
                   SELECT TOP 1 * FROM dbo.dbcraft_verify_plan_table ORDER BY id DESC; \
                 END",
                10,
            )
            .unwrap();

        let estimated = session
            .estimated_plans("EXEC dbo.dbcraft_verify_plan_proc")
            .unwrap();
        let estimated_xml = estimated.join("\n");
        assert!(estimated_xml.matches("<RelOp").count() >= 2);
        let estimated_view = PlanView::from_mssql_showplan_xml(&estimated_xml).unwrap();
        assert!(estimated_view.to_svg().contains("Clustered Index Scan"));
        assert!(estimated_xml.contains("dbcraft_verify_plan_table"));

        let actual = session
            .actual_plan("EXEC dbo.dbcraft_verify_plan_proc")
            .unwrap();
        assert!(actual.matches("<RelOp").count() >= 2);
        let actual_view = PlanView::from_mssql_showplan_xml(&actual).unwrap();
        let actual_svg = actual_view.to_svg();
        assert!(actual_svg.contains("Clustered Index Scan"));
        assert!(actual.contains("ActualRows"));

        session
            .execute("DROP PROCEDURE dbo.dbcraft_verify_plan_proc", 10)
            .unwrap();
        session
            .execute("DROP TABLE dbo.dbcraft_verify_plan_table", 10)
            .unwrap();
    }

    #[test]
    #[ignore = "requires DBCRAFT_MYSQL_* environment variables"]
    fn live_mysql_routine_rename_and_user_export() {
        let Some(session) = live_mysql_session() else {
            return;
        };
        let _ = session.execute(
            "DROP PROCEDURE IF EXISTS `dbcraft_verify_rename_old`",
            10,
        );
        let _ = session.execute(
            "DROP PROCEDURE IF EXISTS `dbcraft_verify_rename_new`",
            10,
        );
        session
            .execute(
                "CREATE PROCEDURE `dbcraft_verify_rename_old`(IN p_id INT) BEGIN SELECT p_id; END",
                10,
            )
            .unwrap();
        let shown = session
            .execute("SHOW CREATE PROCEDURE `dbcraft_verify_rename_old`", 10)
            .unwrap();
        let definition = shown.rows[0][2].display();
        let renamed =
            rename_mysql_routine_definition(&definition, RoutineKind::Procedure, "dbcraft_verify_rename_new")
                .unwrap();
        assert!(renamed.contains("dbcraft_verify_rename_new"));
        assert!(!renamed.contains("dbcraft_verify_rename_old"));
        session.execute(&renamed, 10).unwrap();
        session
            .execute("DROP PROCEDURE `dbcraft_verify_rename_old`", 10)
            .unwrap();
        let routines = session
            .execute(
                "SELECT ROUTINE_NAME FROM information_schema.ROUTINES \
                 WHERE ROUTINE_SCHEMA = DATABASE() \
                   AND ROUTINE_NAME IN ('dbcraft_verify_rename_old', 'dbcraft_verify_rename_new')",
                10,
            )
            .unwrap();
        assert_eq!(routines.rows.len(), 1);
        assert_eq!(routines.rows[0][0].display(), "dbcraft_verify_rename_new");
        session
            .execute("DROP PROCEDURE `dbcraft_verify_rename_new`", 10)
            .unwrap();

        let mut export = Vec::new();
        crate::db_export::write_mysql_users(&session, &mut export)
            .expect("export MySQL users and privileges");
        let text = String::from_utf8(export).unwrap();
        assert!(text.contains("CREATE USER"));
        assert!(text.contains("GRANT "));
        assert!(text.contains("FLUSH PRIVILEGES;"));
    }

    #[test]
    #[ignore = "requires DBCRAFT_MSSQL_* and DBCRAFT_LIVE_AGENT=1 (creates and deletes a temp msdb job)"]
    fn live_mssql_agent_actions() {
        if live_env("DBCRAFT_LIVE_AGENT").as_deref() != Some("1") {
            return;
        }
        let Some(session) = live_mssql_session() else {
            return;
        };
        const JOB: &str = "dbcraft_verify_agent_job";
        let job_sql = format!("N{}", sql_string_literal(JOB));
        let cleanup = |session: &MssqlSession| {
            let _ = session.execute(
                &format!(
                    "IF EXISTS (SELECT 1 FROM msdb.dbo.sysjobs WHERE name = {job_sql}) \
                     EXEC msdb.dbo.sp_delete_job @job_name = {job_sql}, \
                          @delete_unused_schedule = 1"
                ),
                10,
            );
        };
        cleanup(&session);
        session
            .execute(
                &format!(
                    "EXEC msdb.dbo.sp_add_job @job_name = {job_sql}, @enabled = 0, \
                     @description = N'DBCraft temporary verification job'"
                ),
                10,
            )
            .unwrap();
        session
            .execute(
                &format!(
                    "EXEC msdb.dbo.sp_add_jobstep @job_name = {job_sql}, @step_id = 1, \
                     @step_name = N'wait', @subsystem = N'TSQL', \
                     @command = N'WAITFOR DELAY ''00:00:20''', @database_name = N'master'"
                ),
                10,
            )
            .unwrap();
        let server = session
            .execute(
                "SELECT CAST(SERVERPROPERTY('ServerName') AS nvarchar(128))",
                10,
            )
            .unwrap()
            .rows
            .first()
            .and_then(|row| row.first())
            .map(DbValue::display)
            .expect("server name");
        session
            .execute(
                &format!(
                    "EXEC msdb.dbo.sp_add_jobserver @job_name = {job_sql}, \
                     @server_name = N{}",
                    sql_string_literal(&server)
                ),
                10,
            )
            .unwrap();
        let enabled = |session: &MssqlSession| -> bool {
            let result = session
                .execute(
                    &format!(
                        "SELECT enabled FROM msdb.dbo.sysjobs WHERE name = {job_sql}"
                    ),
                    10,
                )
                .unwrap();
            matches!(result.rows.first().and_then(|row| row.first()), Some(DbValue::Integer(1)))
        };
        session
            .execute(&mssql_agent_action_sql(AgentAction::Enable, JOB), 10)
            .unwrap();
        assert!(enabled(&session));
        session
            .execute(&mssql_agent_action_sql(AgentAction::Disable, JOB), 10)
            .unwrap();
        assert!(!enabled(&session));
        session
            .execute(&mssql_agent_action_sql(AgentAction::Enable, JOB), 10)
            .unwrap();
        assert!(enabled(&session));

        match session.execute(&mssql_agent_action_sql(AgentAction::Start, JOB), 10) {
            Ok(_) => {
                std::thread::sleep(std::time::Duration::from_millis(800));
                let stop = session.execute(&mssql_agent_action_sql(AgentAction::Stop, JOB), 10);
                let _ = stop;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(error) => {
                println!("SQL Server Agent start skipped: {error}");
            }
        }
        cleanup(&session);
        let remaining = session
            .execute(
                &format!("SELECT COUNT(*) FROM msdb.dbo.sysjobs WHERE name = {job_sql}"),
                10,
            )
            .unwrap();
        assert_eq!(
            remaining.rows.first().and_then(|row| row.first()).map(DbValue::display).as_deref(),
            Some("0")
        );
    }
}
