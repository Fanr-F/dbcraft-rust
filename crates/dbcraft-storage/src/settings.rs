use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SqlKeywordCase {
    #[default]
    Upper,
    Lower,
    Preserve,
}

impl SqlKeywordCase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Upper => "大写",
            Self::Lower => "小写",
            Self::Preserve => "保持原样",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SnippetDialect {
    #[default]
    #[serde(rename = "all")]
    All,
    #[serde(rename = "mssql")]
    MsSql,
    #[serde(rename = "mysql")]
    MySql,
    #[serde(rename = "sqlite")]
    Sqlite,
}

impl SnippetDialect {
    pub const ALL: [Self; 4] = [Self::All, Self::MsSql, Self::MySql, Self::Sqlite];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部方言",
            Self::MsSql => "MSSQL",
            Self::MySql => "MySQL 系",
            Self::Sqlite => "SQLite",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::MsSql => "mssql",
            Self::MySql => "mysql",
            Self::Sqlite => "sqlite",
        }
    }
}

fn default_enabled() -> bool {
    true
}

/// A SQL snippet expanded by typing its short name and pressing Tab or
/// accepting it from completion.
///
/// The serialized shape matches the reference Electron app
/// (`id/prefix/name/group/sql/dialect/enabled`). Legacy Rust settings used
/// `{ name, body }`; those are still accepted when deserializing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CustomSnippet {
    pub id: String,
    pub prefix: String,
    pub name: String,
    pub group: String,
    pub sql: String,
    pub dialect: SnippetDialect,
    pub enabled: bool,
}

impl CustomSnippet {
    pub fn new(prefix: impl Into<String>, sql: impl Into<String>) -> Self {
        Self {
            id: String::new(),
            prefix: prefix.into(),
            name: String::new(),
            group: String::new(),
            sql: sql.into(),
            dialect: SnippetDialect::All,
            enabled: true,
        }
    }
}

#[derive(Deserialize)]
struct RawCustomSnippet {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    sql: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    dialect: Option<SnippetDialect>,
    #[serde(default)]
    enabled: Option<bool>,
}

impl<'de> Deserialize<'de> for CustomSnippet {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawCustomSnippet::deserialize(deserializer)?;
        let legacy = raw.prefix.is_none() && raw.body.is_some();
        let (prefix, name) = if legacy {
            (raw.name.unwrap_or_default(), String::new())
        } else {
            (
                raw.prefix.unwrap_or_default(),
                raw.name.unwrap_or_default(),
            )
        };
        let sql = raw.sql.or(raw.body).unwrap_or_default();
        Ok(Self {
            id: raw.id.unwrap_or_default(),
            prefix,
            name,
            group: raw.group.unwrap_or_default(),
            sql,
            dialect: raw.dialect.unwrap_or_default(),
            enabled: raw.enabled.unwrap_or_else(default_enabled),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutSettings {
    #[serde(default = "default_shortcut_run")]
    pub run: String,
    #[serde(default = "default_shortcut_complete")]
    pub complete: String,
    #[serde(default = "default_shortcut_definition")]
    pub definition: String,
    #[serde(default = "default_shortcut_format")]
    pub format: String,
    #[serde(default = "default_shortcut_save")]
    pub save: String,
    #[serde(default = "default_shortcut_history")]
    pub history: String,
    #[serde(rename = "toggleResults", default = "default_shortcut_toggle_results")]
    pub toggle_results: String,
    #[serde(rename = "objectSearch", default = "default_shortcut_object_search")]
    pub object_search: String,
    #[serde(default = "default_shortcut_explain")]
    pub explain: String,
}

fn default_shortcut_run() -> String {
    "Ctrl+Enter".into()
}
fn default_shortcut_complete() -> String {
    "Ctrl+Space".into()
}
fn default_shortcut_definition() -> String {
    "F12".into()
}
fn default_shortcut_format() -> String {
    "Shift+Alt+F".into()
}
fn default_shortcut_save() -> String {
    "Ctrl+S".into()
}
fn default_shortcut_history() -> String {
    "Ctrl+E".into()
}
fn default_shortcut_toggle_results() -> String {
    "Ctrl+R".into()
}
fn default_shortcut_object_search() -> String {
    "Ctrl+Shift+F".into()
}
fn default_shortcut_explain() -> String {
    "Ctrl+Shift+E".into()
}

impl Default for ShortcutSettings {
    fn default() -> Self {
        Self {
            run: default_shortcut_run(),
            complete: default_shortcut_complete(),
            definition: default_shortcut_definition(),
            format: default_shortcut_format(),
            save: default_shortcut_save(),
            history: default_shortcut_history(),
            toggle_results: default_shortcut_toggle_results(),
            object_search: default_shortcut_object_search(),
            explain: default_shortcut_explain(),
        }
    }
}

/// One shortcut field as shown in Settings (`key: label, value`).
impl ShortcutSettings {
    pub fn entries(&self) -> [(&'static str, &'static str, &String); 9] {
        [
            ("run", "执行 SQL", &self.run),
            ("complete", "触发补全", &self.complete),
            ("definition", "转到定义", &self.definition),
            ("format", "格式化 SQL", &self.format),
            ("save", "保存 SQL 文件", &self.save),
            ("history", "打开查询历史", &self.history),
            ("toggleResults", "显示 / 隐藏查询结果", &self.toggle_results),
            ("objectSearch", "对象搜索", &self.object_search),
            ("explain", "查看执行计划", &self.explain),
        ]
    }

    pub fn entries_mut(&mut self) -> [(&'static str, &'static str, &mut String); 9] {
        [
            ("run", "执行 SQL", &mut self.run),
            ("complete", "触发补全", &mut self.complete),
            ("definition", "转到定义", &mut self.definition),
            ("format", "格式化 SQL", &mut self.format),
            ("save", "保存 SQL 文件", &mut self.save),
            ("history", "打开查询历史", &mut self.history),
            (
                "toggleResults",
                "显示 / 隐藏查询结果",
                &mut self.toggle_results,
            ),
            ("objectSearch", "对象搜索", &mut self.object_search),
            ("explain", "查看执行计划", &mut self.explain),
        ]
    }

    pub fn normalize(&mut self) {
        for (_, _, value) in self.entries_mut() {
            *value = normalize_shortcut(value);
        }
    }

    /// Normalizes and validates the shortcut map the way the reference app's
    /// settings dialog does (non-empty, <= 40 chars, no duplicates).
    pub fn validated(&self) -> Result<Self, String> {
        let mut normalized = self.clone();
        normalized.normalize();
        let mut seen = HashSet::new();
        for (_, label, value) in normalized.entries() {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Err("快捷键不能为空。".into());
            }
            if trimmed.chars().count() > 40 {
                return Err(format!("「{label}」的快捷键过长（最多 40 个字符）。"));
            }
            if !seen.insert(trimmed.to_ascii_lowercase()) {
                return Err("快捷键存在冲突，请为每个动作设置不同的组合。".into());
            }
        }
        Ok(normalized)
    }
}

fn normalize_key_name(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed == " " || trimmed.eq_ignore_ascii_case("space") {
        return "Space".into();
    }
    if trimmed.eq_ignore_ascii_case("enter") || trimmed.eq_ignore_ascii_case("return") {
        return "Enter".into();
    }
    if trimmed.eq_ignore_ascii_case("esc") || trimmed.eq_ignore_ascii_case("escape") {
        return "Escape".into();
    }
    if trimmed.eq_ignore_ascii_case("tab") {
        return "Tab".into();
    }
    let lower = trimmed.to_ascii_lowercase();
    for (prefix, canonical) in [
        ("arrowup", "ArrowUp"),
        ("arrowdown", "ArrowDown"),
        ("arrowleft", "ArrowLeft"),
        ("arrowright", "ArrowRight"),
        ("up", "ArrowUp"),
        ("down", "ArrowDown"),
        ("left", "ArrowLeft"),
        ("right", "ArrowRight"),
    ] {
        if lower == prefix {
            return canonical.into();
        }
    }
    if let Some(number) = lower.strip_prefix('f')
        && number.parse::<u8>().is_ok_and(|value| (1..=24).contains(&value))
    {
        return format!("F{number}");
    }
    if trimmed.chars().count() == 1 {
        return trimmed.to_ascii_uppercase();
    }
    trimmed.to_string()
}

/// Canonicalizes an accelerator such as `ctrl + enter` into `Ctrl+Enter`.
pub fn normalize_shortcut(accelerator: &str) -> String {
    let parts: Vec<&str> = accelerator
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let Some((key, modifiers)) = parts.split_last() else {
        return String::new();
    };
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    for modifier in modifiers {
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "meta" => ctrl = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            _ => {}
        }
    }
    let mut out = Vec::new();
    if ctrl {
        out.push("Ctrl".to_string());
    }
    if alt {
        out.push("Alt".to_string());
    }
    if shift {
        out.push("Shift".to_string());
    }
    out.push(normalize_key_name(key));
    out.join("+")
}

pub const SNIPPET_FILE_VERSION: u32 = 1;
const MAX_SNIPPETS: usize = 200;
const MAX_SNIPPET_SQL: usize = 20_000;
const MAX_SNIPPET_TOTAL: usize = 200_000;

pub fn snippet_scopes_conflict(left: &CustomSnippet, right: &CustomSnippet) -> bool {
    if !left.prefix.eq_ignore_ascii_case(&right.prefix) {
        return false;
    }
    left.dialect == right.dialect
        || left.dialect == SnippetDialect::All
        || right.dialect == SnippetDialect::All
}

fn valid_snippet_prefix(prefix: &str) -> bool {
    !prefix.is_empty()
        && prefix.chars().count() <= 32
        && prefix
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Filters/normalizes a snippet list, mirroring `normalizeSnippets` in the
/// reference app: invalid entries are dropped and duplicate short-name +
/// dialect scopes are skipped.
pub fn normalize_snippets(raw: Vec<CustomSnippet>) -> Vec<CustomSnippet> {
    let mut result: Vec<CustomSnippet> = Vec::new();
    let mut total_sql_length = 0usize;
    for (index, mut snippet) in raw.into_iter().enumerate() {
        if result.len() >= MAX_SNIPPETS {
            break;
        }
        snippet.prefix = snippet.prefix.trim().to_string();
        if !valid_snippet_prefix(&snippet.prefix)
            || snippet.sql.trim().is_empty()
            || snippet.sql.chars().count() > MAX_SNIPPET_SQL
        {
            continue;
        }
        if total_sql_length + snippet.sql.chars().count() > MAX_SNIPPET_TOTAL {
            continue;
        }
        if result
            .iter()
            .any(|accepted| snippet_scopes_conflict(accepted, &snippet))
        {
            continue;
        }
        snippet.name = snippet.name.trim().chars().take(80).collect();
        snippet.group = snippet.group.trim().chars().take(40).collect();
        snippet.id = snippet.id.trim().chars().take(128).collect();
        if snippet.id.is_empty() {
            snippet.id = format!(
                "snippet-{index}-{}-{}",
                snippet.prefix.to_ascii_lowercase(),
                snippet.dialect.as_str()
            );
        }
        total_sql_length += snippet.sql.chars().count();
        result.push(snippet);
    }
    result
}

fn default_snippets_json() -> &'static str {
    include_str!("default_snippets.json")
}

/// The 70 source snippets converted from the reference app, split by dialect
/// into 102 records. Treated exactly like user snippets once in settings.
pub fn default_snippets() -> Vec<CustomSnippet> {
    static DEFAULTS: OnceLock<Vec<CustomSnippet>> = OnceLock::new();
    DEFAULTS
        .get_or_init(|| {
            serde_json::from_str::<Vec<CustomSnippet>>(default_snippets_json())
                .map(normalize_snippets)
                .unwrap_or_default()
        })
        .clone()
}

#[derive(Serialize)]
struct SnippetFile<'a> {
    version: u32,
    #[serde(rename = "exportedAt")]
    exported_at: String,
    snippets: &'a [CustomSnippet],
}

/// Serializes snippets using the reference app's transfer envelope:
/// `{ version, exportedAt, snippets }`.
pub fn serialize_snippets(snippets: &[CustomSnippet]) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(&SnippetFile {
        version: SNIPPET_FILE_VERSION,
        exported_at: iso8601_now(),
        snippets,
    })
}

pub struct ParsedSnippetFile {
    pub snippets: Vec<CustomSnippet>,
    /// Entries present in the file that were dropped while normalizing.
    pub skipped: usize,
}

/// Parses either `{ version, exportedAt, snippets }` or a bare array. Also
/// accepts the legacy Rust `{ name, body }` entries through `CustomSnippet`'s
/// deserializer.
pub fn parse_snippet_file(bytes: &[u8]) -> Result<ParsedSnippetFile, String> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| "读取或解析 JSON 失败，请检查文件格式。".to_string())?;
    let list = match value {
        serde_json::Value::Array(list) => list,
        serde_json::Value::Object(mut object) => match object.remove("snippets") {
            Some(serde_json::Value::Array(list)) => list,
            _ => {
                return Err(
                    "JSON 结构无法识别：需要 { snippets: [...] } 或片段数组。".into(),
                );
            }
        },
        _ => {
            return Err("JSON 结构无法识别：需要 { snippets: [...] } 或片段数组。".into());
        }
    };
    let raw_count = list.len();
    let parsed: Vec<CustomSnippet> = list
        .into_iter()
        .filter_map(|item| serde_json::from_value::<CustomSnippet>(item).ok())
        .collect();
    let snippets = normalize_snippets(parsed);
    let skipped = raw_count.saturating_sub(snippets.len());
    Ok(ParsedSnippetFile { snippets, skipped })
}

fn import_stamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| format!("{:x}", duration.as_millis()))
        .unwrap_or_else(|_| "0".into())
}

/// Merges imported snippets into the existing list, skipping short-name +
/// dialect conflicts and reassigning import IDs, like the reference dialog.
pub fn merge_snippets(
    existing: &[CustomSnippet],
    imported: &[CustomSnippet],
) -> (Vec<CustomSnippet>, usize, usize) {
    let stamp = import_stamp();
    let mut result = existing.to_vec();
    let mut added = 0usize;
    let mut skipped = 0usize;
    for (index, snippet) in imported.iter().enumerate() {
        if result.len() >= MAX_SNIPPETS
            || result
                .iter()
                .any(|item| snippet_scopes_conflict(item, snippet))
        {
            skipped += 1;
            continue;
        }
        let mut added_snippet = snippet.clone();
        added_snippet.id = format!(
            "import-{stamp}-{index}-{}-{}",
            snippet.prefix,
            snippet.dialect.as_str()
        );
        result.push(added_snippet);
        added += 1;
    }
    (result, added, skipped)
}

/// Replaces the current list with imported snippets, reassigning import IDs.
pub fn overwrite_with_imported(imported: &[CustomSnippet]) -> Vec<CustomSnippet> {
    let stamp = import_stamp();
    imported
        .iter()
        .enumerate()
        .map(|(index, snippet)| {
            let mut snippet = snippet.clone();
            snippet.id = format!(
                "import-{stamp}-{index}-{}-{}",
                snippet.prefix,
                snippet.dialect.as_str()
            );
            snippet
        })
        .collect()
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

pub fn iso8601_now() -> String {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_seconds = elapsed.as_secs() as i64;
    let days = total_seconds.div_euclid(86_400);
    let seconds_of_day = total_seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{:03}Z",
        elapsed.subsec_millis()
    )
}

fn default_true() -> bool {
    true
}
fn default_editor_font_size() -> u32 {
    13
}
fn default_editor_font_family() -> String {
    "default".into()
}
fn default_editor_tab_size() -> u32 {
    2
}
fn default_connect_timeout_ms() -> u32 {
    8_000
}
fn default_sidebar_width() -> u32 {
    270
}
fn default_query_timeout_secs() -> u64 {
    30
}
fn default_history_limit() -> usize {
    10_000
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetUsage {
    #[serde(default)]
    pub count: u64,
    #[serde(default)]
    pub last_used_ms: u64,
}

pub fn snippet_usage_boost(usage: &BTreeMap<String, SnippetUsage>, id: &str, now_ms: u64) -> i32 {
    let Some(entry) = usage.get(id) else {
        return 0;
    };
    let age = now_ms.saturating_sub(entry.last_used_ms);
    let recency = if entry.last_used_ms == 0 || age >= 30 * 86_400_000 {
        0
    } else if age >= 7 * 86_400_000 {
        2
    } else if age >= 86_400_000 {
        6
    } else {
        12
    };
    (entry.count.min(20) as i32) * 2 + recency
}

pub fn record_snippet_usage(usage: &mut BTreeMap<String, SnippetUsage>, id: &str, now_ms: u64) {
    if id.is_empty() {
        return;
    }
    let entry = usage.entry(id.to_string()).or_default();
    entry.count = (entry.count + 1).min(1_000_000);
    entry.last_used_ms = now_ms;
    if usage.len() > 500 {
        let mut entries: Vec<(String, u64)> = usage
            .iter()
            .map(|(key, value)| (key.clone(), value.last_used_ms))
            .collect();
        entries.sort_by(|a, b| b.1.cmp(&a.1));
        for (key, _) in entries.into_iter().skip(500) {
            usage.remove(&key);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GridLayoutSettings {
    #[serde(default)]
    pub widths: BTreeMap<String, f32>,
    #[serde(default)]
    pub hidden: Vec<String>,
    #[serde(default)]
    pub pinned: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    pub theme: ThemeMode,
    pub max_result_rows: usize,
    #[serde(default = "default_history_limit")]
    pub history_limit: usize,
    #[serde(default)]
    pub recent_sql_files: Vec<String>,
    #[serde(default)]
    pub show_system_objects: bool,
    #[serde(
        default = "default_snippets",
        rename = "snippets",
        alias = "custom_snippets"
    )]
    pub custom_snippets: Vec<CustomSnippet>,
    /// Cancels a running query after this many seconds. `0` disables it.
    #[serde(default = "default_query_timeout_secs")]
    pub query_timeout_secs: u64,
    /// Tree node open/closed overrides (`-key` collapsed, `+key` expanded).
    #[serde(default)]
    pub collapsed_tree_nodes: Vec<String>,
    /// Remembered width of the object-tree side panel, in logical pixels.
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: u32,
    /// Per-table grid layout memory: key is `connectionId:database:table`.
    #[serde(default)]
    pub grid_layouts: BTreeMap<String, GridLayoutSettings>,
    /// Completion labels pinned to the top by the user.
    #[serde(default)]
    pub pinned_completions: Vec<String>,
    /// URL of the JSON update manifest. Empty disables update checks.
    #[serde(default)]
    pub update_manifest_url: String,
    /// Check the update manifest automatically on startup.
    #[serde(default)]
    pub auto_check_updates: bool,
    #[serde(default = "default_editor_font_size")]
    pub editor_font_size: u32,
    #[serde(default = "default_editor_font_family")]
    pub editor_font_family: String,
    #[serde(default = "default_editor_tab_size")]
    pub editor_tab_size: u32,
    #[serde(default)]
    pub sql_keyword_case: SqlKeywordCase,
    #[serde(default = "default_true")]
    pub completion_enabled: bool,
    #[serde(default = "default_true")]
    pub completion_auto_trigger: bool,
    #[serde(default)]
    pub completion_table_alias: bool,
    #[serde(default)]
    pub completion_delay_ms: u32,
    #[serde(default = "default_true")]
    pub history_enabled: bool,
    #[serde(default = "default_true")]
    pub history_dedupe: bool,
    #[serde(default = "default_true")]
    pub history_mask: bool,
    #[serde(default)]
    pub grid_auto_commit: bool,
    #[serde(default)]
    pub grid_confirm_commit: bool,
    #[serde(default = "default_connect_timeout_ms")]
    pub connect_timeout_ms: u32,
    #[serde(default)]
    pub shortcuts: ShortcutSettings,
    /// 0 means settings written before snippet defaults were bundled; on first
    /// load they are seeded with the reference default set.
    #[serde(default)]
    pub snippet_defaults_version: u32,
    #[serde(default)]
    pub snippet_usage: BTreeMap<String, SnippetUsage>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            max_result_rows: 10_000,
            history_limit: default_history_limit(),
            recent_sql_files: Vec::new(),
            show_system_objects: false,
            custom_snippets: default_snippets(),
            query_timeout_secs: default_query_timeout_secs(),
            collapsed_tree_nodes: Vec::new(),
            sidebar_width: default_sidebar_width(),
            grid_layouts: BTreeMap::new(),
            pinned_completions: Vec::new(),
            update_manifest_url: String::new(),
            auto_check_updates: false,
            editor_font_size: default_editor_font_size(),
            editor_font_family: default_editor_font_family(),
            editor_tab_size: default_editor_tab_size(),
            sql_keyword_case: SqlKeywordCase::default(),
            completion_enabled: true,
            completion_auto_trigger: true,
            completion_table_alias: false,
            completion_delay_ms: 0,
            history_enabled: true,
            history_dedupe: true,
            history_mask: true,
            grid_auto_commit: false,
            grid_confirm_commit: false,
            connect_timeout_ms: default_connect_timeout_ms(),
            shortcuts: ShortcutSettings::default(),
            snippet_defaults_version: 1,
            snippet_usage: BTreeMap::new(),
        }
    }
}

impl AppSettings {
    /// Applies the reference app's whitelist/range normalization and migrates
    /// settings written by earlier Rust builds.
    pub fn normalize(&mut self) {
        if ![12, 13, 14, 16].contains(&self.editor_font_size) {
            self.editor_font_size = default_editor_font_size();
        }
        if !["default", "consolas", "cascadia", "jetbrains"]
            .contains(&self.editor_font_family.as_str())
        {
            self.editor_font_family = default_editor_font_family();
        }
        if ![2, 4, 8].contains(&self.editor_tab_size) {
            self.editor_tab_size = default_editor_tab_size();
        }
        if ![1000, 5000, 10_000, 50_000, 0].contains(&self.history_limit) {
            self.history_limit = default_history_limit();
        }
        if ![0, 10, 30, 60, 120].contains(&self.query_timeout_secs) {
            self.query_timeout_secs = default_query_timeout_secs();
        }
        if ![3_000, 5_000, 8_000, 10_000, 30_000].contains(&self.connect_timeout_ms) {
            self.connect_timeout_ms = default_connect_timeout_ms();
        }
        if ![0, 100, 300, 500].contains(&self.completion_delay_ms) {
            self.completion_delay_ms = 0;
        }
        self.collapsed_tree_nodes.retain(|item| !item.is_empty());
        if self.snippet_defaults_version == 0 {
            if self.custom_snippets.is_empty() {
                self.custom_snippets = default_snippets();
            }
            self.snippet_defaults_version = 1;
        }
        self.custom_snippets = normalize_snippets(std::mem::take(&mut self.custom_snippets));
        let defaults = ShortcutSettings::default();
        let default_entries = [
            defaults.run.as_str(),
            defaults.complete.as_str(),
            defaults.definition.as_str(),
            defaults.format.as_str(),
            defaults.save.as_str(),
            defaults.history.as_str(),
            defaults.toggle_results.as_str(),
            defaults.object_search.as_str(),
            defaults.explain.as_str(),
        ];
        for ((_, _, value), fallback) in self
            .shortcuts
            .entries_mut()
            .into_iter()
            .zip(default_entries)
        {
            let normalized = normalize_shortcut(value);
            *value = if normalized.is_empty() || normalized.chars().count() > 40 {
                fallback.to_string()
            } else {
                normalized
            };
        }
    }

    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        let mut settings: Self = serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        settings.normalize();
        Ok(settings)
    }

    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        Self::load(path).unwrap_or_default()
    }

    pub fn save(&self, path: impl AsRef<Path>) -> io::Result<()> {
        if let Some(parent) = path.as_ref().parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        fs::write(path, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_settings_written_before_new_fields_existed() {
        let json = br#"{"theme":"Dark","max_result_rows":100,"history_limit":10}"#;
        let mut settings: AppSettings = serde_json::from_slice(json).unwrap();
        assert!(settings.recent_sql_files.is_empty());
        assert!(!settings.show_system_objects);
        assert_eq!(settings.custom_snippets.len(), 102);
        assert_eq!(settings.query_timeout_secs, 30);
        assert!(settings.collapsed_tree_nodes.is_empty());
        assert_eq!(settings.sidebar_width, 270);
        assert!(settings.pinned_completions.is_empty());
        assert!(settings.update_manifest_url.is_empty());
        assert!(!settings.auto_check_updates);
        assert_eq!(settings.editor_font_size, 13);
        assert_eq!(settings.editor_tab_size, 2);
        assert!(settings.completion_enabled);
        assert!(settings.history_enabled);
        assert_eq!(settings.shortcuts.definition, "F12");
        settings.normalize();
        assert_eq!(settings.history_limit, 10_000);
    }

    #[test]
    fn stores_custom_snippets_from_both_formats() {
        let legacy = br#"{"theme":"Dark","max_result_rows":100,"history_limit":10,
            "custom_snippets":[{"name":"sel1","body":"SELECT {{cursor}};"}]}"#;
        let settings: AppSettings = serde_json::from_slice(legacy).unwrap();
        assert_eq!(settings.custom_snippets.len(), 1);
        assert_eq!(settings.custom_snippets[0].prefix, "sel1");
        assert_eq!(settings.custom_snippets[0].sql, "SELECT {{cursor}};");
        assert_eq!(settings.custom_snippets[0].dialect, SnippetDialect::All);
        assert!(settings.custom_snippets[0].enabled);

        let reference = r#"{"theme":"Dark","max_result_rows":100,"history_limit":10000,
            "snippets":[{"id":"x","prefix":"st","name":"Top","group":"查询","sql":"SELECT TOP 10 * FROM ","dialect":"mssql","enabled":false}]}"#
            .as_bytes();
        let settings: AppSettings = serde_json::from_slice(reference).unwrap();
        assert_eq!(settings.custom_snippets.len(), 1);
        assert_eq!(settings.custom_snippets[0].prefix, "st");
        assert_eq!(settings.custom_snippets[0].name, "Top");
        assert_eq!(settings.custom_snippets[0].group, "查询");
        assert_eq!(settings.custom_snippets[0].dialect, SnippetDialect::MsSql);
        assert!(!settings.custom_snippets[0].enabled);
    }

    #[test]
    fn parses_reference_snippet_exports_and_merges() {
        let json = r#"{
            "version": 1,
            "exportedAt": "2026-01-01T00:00:00.000Z",
            "snippets": [
                {"id":"a","prefix":"fld","name":"Field","group":"自定义","sql":"SELECT $CURSOR$;","dialect":"sqlite","enabled":true},
                {"id":"b","prefix":"bad prefix!","name":"","group":"","sql":"SELECT 1;","dialect":"all","enabled":true}
            ]
        }"#
        .as_bytes();
        let parsed = parse_snippet_file(json).unwrap();
        assert_eq!(parsed.snippets.len(), 1);
        assert_eq!(parsed.skipped, 1);
        assert_eq!(parsed.snippets[0].prefix, "fld");
        assert_eq!(parsed.snippets[0].dialect, SnippetDialect::Sqlite);

        let existing = vec![CustomSnippet::new("ssf", "SELECT * FROM ")];
        let (merged, added, skipped) = merge_snippets(&existing, &parsed.snippets);
        assert_eq!(merged.len(), 2);
        assert_eq!(added, 1);
        assert_eq!(skipped, 0);

        let conflict = vec![CustomSnippet::new("FLD", "SELECT 1;")];
        let (merged, added, skipped) = merge_snippets(&conflict, &parsed.snippets);
        assert_eq!(merged.len(), 1);
        assert_eq!(added, 0);
        assert_eq!(skipped, 1);

        let exported: serde_json::Value =
            serde_json::from_str(&serialize_snippets(&parsed.snippets).unwrap()).unwrap();
        assert_eq!(exported["version"], 1);
        assert!(exported["exportedAt"].as_str().is_some());
        assert_eq!(exported["snippets"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn normalizes_and_validates_shortcuts() {
        let mut shortcuts = ShortcutSettings::default();
        assert_eq!(normalize_shortcut("ctrl + shift + f"), "Ctrl+Shift+F");
        assert_eq!(normalize_shortcut("shift+alt+f"), "Alt+Shift+F");
        shortcuts.run = "ctrl+enter".into();
        let validated = shortcuts.validated().unwrap();
        assert_eq!(validated.run, "Ctrl+Enter");
        shortcuts.format = "Ctrl+Enter".into();
        assert!(shortcuts.validated().is_err());
        shortcuts.format.clear();
        assert!(shortcuts.validated().is_err());
    }

    #[test]
    fn default_snippets_match_the_reference_split() {
        let snippets = default_snippets();
        assert_eq!(snippets.len(), 102);
        assert!(snippets.iter().any(|snippet| {
            snippet.prefix == "st100" && snippet.dialect == SnippetDialect::MsSql
        }));
        assert!(snippets.iter().any(|snippet| {
            snippet.prefix == "st100" && snippet.dialect == SnippetDialect::MySql
        }));
    }
}
