use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::dialect::Dialect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CompletionKind {
    Keyword,
    Function,
    Type,
    Table,
    Column,
    Schema,
    Snippet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub insert: String,
    pub detail: String,
    pub kind: CompletionKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub tables: Vec<TableInfo>,
    /// User-defined snippets, appended to the dialect's built-ins.
    pub snippets: Vec<SnippetInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetInfo {
    pub name: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableInfo {
    /// MySQL / MSSQL database, when the catalog spans databases.
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: String,
    pub columns: Vec<ColumnInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
}

pub struct CompletionEngine {
    dialect: Dialect,
    catalog: Catalog,
    /// Identifier usage counts (lower-case word -> count), used to rank
    /// candidates that share the same match tier and kind.
    usage: BTreeMap<String, u64>,
    /// User-pinned completion labels (lower-case). Pinned matches sort before
    /// every other candidate.
    pinned: HashSet<String>,
}

impl CompletionEngine {
    pub fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            catalog: Catalog::default(),
            usage: BTreeMap::new(),
            pinned: HashSet::new(),
        }
    }

    pub fn set_usage(&mut self, usage: BTreeMap<String, u64>) {
        self.usage = usage;
    }

    pub fn set_pinned(&mut self, pinned: Vec<String>) {
        self.pinned = pinned
            .into_iter()
            .map(|label| label.trim().to_lowercase())
            .filter(|label| !label.is_empty())
            .collect();
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = catalog;
    }

    /// Completions for the word before `cursor_byte`.
    ///
    /// This is deliberately conservative: it knows keywords, functions, types
    /// and the loaded catalog, plus a handful of snippets. Context analysis is
    /// limited to "after FROM/JOIN we suggest tables, otherwise columns and
    /// keywords"; the full engine will grow from this.
    pub fn complete(&self, sql: &str, cursor_byte: usize) -> Vec<Completion> {
        let cursor = floor_char_boundary(sql, cursor_byte.min(sql.len()));
        let before = &sql[..cursor];
        let (prefix, qualifier) = word_before(before);
        let prefix_lower = prefix.to_lowercase();

        let mut items = Vec::new();
        let (virtual_tables, named_sources) = self.virtual_tables(sql);

        if let Some(qualifier) = qualifier {
            if let Some(table) = self.table_by_qualifier(&qualifier, sql, &virtual_tables) {
                for column in &table.columns {
                    items.push(Completion {
                        label: column.name.clone(),
                        insert: quote_identifier(&column.name, self.dialect),
                        detail: column.data_type.clone(),
                        kind: CompletionKind::Column,
                    });
                }
            } else {
                self.push_tables_in_namespace(&mut items, &qualifier);
                self.push_mssql_system(&mut items, &qualifier);
            }
        } else {
            let context = context_before(before, self.dialect);
            let wants_tables =
                matches!(context, Some("FROM" | "JOIN" | "INTO" | "UPDATE" | "TABLE"));

            if wants_tables {
                self.push_tables(&mut items, &named_sources);
            } else {
                self.push_keywords(&mut items);
                self.push_functions(&mut items);
                self.push_types(&mut items);
                self.push_tables(&mut items, &named_sources);
                let referenced = self.referenced_tables(sql, &virtual_tables);
                self.push_columns(&mut items, &referenced);
                self.push_snippets(&mut items);
                if self.after_dbcc(before) {
                    self.push_dbcc(&mut items);
                }
            }
        }

        let mut seen: BTreeMap<String, (u8, Completion)> = BTreeMap::new();
        for item in items {
            let key = item.label.to_lowercase();
            let Some(tier) = match_tier(&item.label, &prefix_lower) else {
                continue;
            };
            match seen.get(&key) {
                Some((existing, _)) if *existing <= tier => {}
                _ => {
                    seen.insert(key, (tier, item));
                }
            }
        }

        let usage = &self.usage;
        let pinned = &self.pinned;
        let mut items: Vec<(u8, Completion)> = seen.into_values().collect();
        items.sort_by(|(left_tier, left), (right_tier, right)| {
            let left_pinned = pinned.contains(&left.label.to_lowercase());
            let right_pinned = pinned.contains(&right.label.to_lowercase());
            right_pinned
                .cmp(&left_pinned)
                .then_with(|| left_tier.cmp(right_tier))
                .then_with(|| left.kind.cmp(&right.kind))
                .then_with(|| {
                    let left_usage = usage_of(usage, &left.label);
                    let right_usage = usage_of(usage, &right.label);
                    right_usage.cmp(&left_usage)
                })
                .then_with(|| left.label.to_lowercase().cmp(&right.label.to_lowercase()))
        });
        items.truncate(200);
        items.into_iter().map(|(_, item)| item).collect()
    }

    fn push_tables(&self, out: &mut Vec<Completion>, named_sources: &[(String, &'static str)]) {
        for table in &self.catalog.tables {
            out.push(Completion {
                label: table_display_name(table),
                insert: self.table_insert(&table.name),
                detail: "table".into(),
                kind: CompletionKind::Table,
            });
        }
        for (name, detail) in named_sources {
            out.push(Completion {
                label: name.clone(),
                insert: self.table_insert(name),
                detail: (*detail).into(),
                kind: CompletionKind::Table,
            });
        }
    }

    /// Table variables (`@t`) must stay unquoted; other names use the
    /// dialect's identifier quoting when needed.
    fn table_insert(&self, name: &str) -> String {
        if name.starts_with('@') {
            name.to_string()
        } else {
            quote_identifier(name, self.dialect)
        }
    }

    /// After `db.` or `schema.`, lists the tables in that namespace.
    fn push_tables_in_namespace(&self, out: &mut Vec<Completion>, qualifier: &str) {
        for table in &self.catalog.tables {
            let in_database = table
                .database
                .as_deref()
                .is_some_and(|database| database.eq_ignore_ascii_case(qualifier));
            let in_schema = table
                .schema
                .as_deref()
                .is_some_and(|schema| schema.eq_ignore_ascii_case(qualifier));
            if in_database || in_schema {
                out.push(Completion {
                    label: table.name.clone(),
                    insert: quote_identifier(&table.name, self.dialect),
                    detail: "table".into(),
                    kind: CompletionKind::Table,
                });
            }
        }
    }

    fn push_mssql_system(&self, out: &mut Vec<Completion>, qualifier: &str) {
        if self.dialect != Dialect::MsSql {
            return;
        }
        if qualifier.eq_ignore_ascii_case("sys") {
            for (name, columns) in mssql_sys_views() {
                out.push(Completion {
                    label: (*name).to_string(),
                    insert: (*name).to_string(),
                    detail: format!("system view · {} columns", columns.len()),
                    kind: CompletionKind::Table,
                });
            }
        } else if let Some((_, columns)) = mssql_sys_views()
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(qualifier))
        {
            for column in *columns {
                out.push(Completion {
                    label: (*column).to_string(),
                    insert: (*column).to_string(),
                    detail: "sys column".into(),
                    kind: CompletionKind::Column,
                });
            }
        }
    }

    fn push_dbcc(&self, out: &mut Vec<Completion>) {
        for command in [
            "CHECKALLOC",
            "CHECKCATALOG",
            "CHECKCONSTRAINTS",
            "CHECKDB",
            "CHECKFILEGROUP",
            "CHECKIDENT",
            "CHECKTABLE",
            "CLEANTABLE",
            "DROPCLEANBUFFERS",
            "FREEPROCCACHE",
            "HELP",
            "INDEXDEFRAG",
            "INPUTBUFFER",
            "OPENTRAN",
            "REINDEX",
            "SHOWCONTIG",
            "SQLPERF",
            "TRACESTATUS",
            "USEROPTIONS",
        ] {
            out.push(Completion {
                label: command.to_string(),
                insert: format!("{command} "),
                detail: "DBCC command".into(),
                kind: CompletionKind::Keyword,
            });
        }
    }

    fn after_dbcc(&self, before: &str) -> bool {
        if self.dialect != Dialect::MsSql {
            return false;
        }
        let masked = crate::mask::mask_sql(before, self.dialect);
        masked
            .split(|character: char| !character.is_alphanumeric() && character != '_')
            .rfind(|word| !word.is_empty())
            .is_some_and(|word| word.eq_ignore_ascii_case("DBCC"))
    }

    fn push_columns(&self, out: &mut Vec<Completion>, referenced: &[&TableInfo]) {
        let mut seen = std::collections::BTreeSet::new();
        if referenced.is_empty() {
            for table in &self.catalog.tables {
                self.push_table_columns(out, &mut seen, table);
            }
        } else {
            for table in referenced {
                self.push_table_columns(out, &mut seen, table);
            }
        }
    }

    fn push_table_columns(
        &self,
        out: &mut Vec<Completion>,
        seen: &mut std::collections::BTreeSet<String>,
        table: &TableInfo,
    ) {
        for column in &table.columns {
            if seen.insert(column.name.to_lowercase()) {
                out.push(Completion {
                    label: column.name.clone(),
                    insert: quote_identifier(&column.name, self.dialect),
                    detail: format!("{} · {}", table.name, column.data_type),
                    kind: CompletionKind::Column,
                });
            }
        }
    }

    /// Tables mentioned after FROM / JOIN / UPDATE / INTO in the current
    /// statement. Used to keep unqualified column suggestions relevant.
    fn referenced_tables<'a>(
        &'a self,
        sql: &str,
        virtual_tables: &'a [TableInfo],
    ) -> Vec<&'a TableInfo> {
        let names = referenced_table_names(sql, self.dialect);
        let mut tables = Vec::new();
        for name in names {
            for table in self
                .catalog
                .tables
                .iter()
                .chain(virtual_tables.iter())
            {
                if table.name.eq_ignore_ascii_case(&name) && !tables.contains(&table) {
                    tables.push(table);
                }
            }
        }
        tables
    }

    fn push_keywords(&self, out: &mut Vec<Completion>) {
        for keyword in keywords(self.dialect) {
            out.push(Completion {
                label: (*keyword).to_string(),
                insert: (*keyword).to_string(),
                detail: "keyword".into(),
                kind: CompletionKind::Keyword,
            });
        }
    }

    fn push_functions(&self, out: &mut Vec<Completion>) {
        for function in functions(self.dialect) {
            out.push(Completion {
                label: (*function).to_string(),
                insert: format!("{function}("),
                detail: "function".into(),
                kind: CompletionKind::Function,
            });
        }
    }

    fn push_types(&self, out: &mut Vec<Completion>) {
        for ty in types(self.dialect) {
            out.push(Completion {
                label: (*ty).to_string(),
                insert: (*ty).to_string(),
                detail: "type".into(),
                kind: CompletionKind::Type,
            });
        }
    }

    fn push_snippets(&self, out: &mut Vec<Completion>) {
        for (short, body) in snippets(self.dialect) {
            out.push(Completion {
                label: format!("{short} (snippet)"),
                insert: body.replace("{{cursor}}", "").replace("{{selection}}", ""),
                detail: "snippet".into(),
                kind: CompletionKind::Snippet,
            });
        }
        for snippet in &self.catalog.snippets {
            out.push(Completion {
                label: format!("{} (snippet)", snippet.name),
                insert: snippet
                    .body
                    .replace("{{cursor}}", "")
                    .replace("{{selection}}", ""),
                detail: "custom snippet".into(),
                kind: CompletionKind::Snippet,
            });
        }
    }

    fn table_by_qualifier<'a>(
        &'a self,
        qualifier: &str,
        before: &str,
        virtual_tables: &'a [TableInfo],
    ) -> Option<&'a TableInfo> {
        let lower = qualifier.to_lowercase();
        if let Some(table) = self
            .catalog
            .tables
            .iter()
            .chain(virtual_tables.iter())
            .find(|table| table.name.eq_ignore_ascii_case(&lower))
        {
            return Some(table);
        }
        let alias = alias_table(before, &lower, self.dialect)?;
        self.catalog
            .tables
            .iter()
            .chain(virtual_tables.iter())
            .find(|table| table.name.eq_ignore_ascii_case(&alias))
    }

    fn virtual_tables(&self, sql: &str) -> (Vec<TableInfo>, Vec<(String, &'static str)>) {
        if !has_virtual_sources(sql, self.dialect) {
            return (Vec::new(), Vec::new());
        }
        let mut known = self.catalog.tables.clone();
        let mut virtuals = Vec::new();
        let mut named_sources = Vec::new();
        for cte in cte_definitions(sql, self.dialect) {
            let columns = if cte.columns.is_empty() {
                self.infer_columns(&cte.body, &known)
            } else {
                cte.columns
                    .iter()
                    .map(|name| ColumnInfo {
                        name: name.clone(),
                        data_type: "CTE".into(),
                    })
                    .collect()
            };
            let table = TableInfo {
                database: None,
                schema: None,
                name: cte.name.clone(),
                columns,
            };
            known.push(table.clone());
            named_sources.push((cte.name.clone(), "CTE"));
            virtuals.push(table);
        }
        for (name, body) in derived_tables(sql, self.dialect) {
            let columns = self.infer_columns(&body, &known);
            let table = TableInfo {
                database: None,
                schema: None,
                name,
                columns,
            };
            known.push(table.clone());
            virtuals.push(table);
        }
        for table in self.temporary_tables(sql, &known) {
            let detail = if table.name.starts_with('@') {
                "表变量"
            } else {
                "临时表"
            };
            named_sources.push((table.name.clone(), detail));
            known.push(table.clone());
            virtuals.push(table);
        }
        (virtuals, named_sources)
    }

    /// Temporary tables (`CREATE TABLE #t`, `CREATE TEMP/TEMPORARY TABLE t`,
    /// `SELECT ... INTO #t`) and MSSQL table variables
    /// (`DECLARE @t TABLE (...)`) declared in the current script.
    fn temporary_tables(&self, sql: &str, known: &[TableInfo]) -> Vec<TableInfo> {
        let chars: Vec<char> = sql.chars().collect();
        let mut tables = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if let Some(next) = skip_quoted_or_comment(&chars, i, self.dialect) {
                i = next;
                continue;
            }
            if !is_word_start(chars[i]) {
                i += 1;
                continue;
            }
            let end = word_end(&chars, i);
            let word: String = chars[i..end].iter().collect();
            if word.eq_ignore_ascii_case("CREATE") {
                if let Some((table, next)) = self.parse_create_temp(&chars, end, known) {
                    if !table.columns.is_empty() {
                        tables.push(table);
                    }
                    i = next;
                    continue;
                }
            } else if word.eq_ignore_ascii_case("DECLARE") {
                if let Some((table, next)) = self.parse_declare_table(&chars, end) {
                    if !table.columns.is_empty() {
                        tables.push(table);
                    }
                    i = next;
                    continue;
                }
            } else if word.eq_ignore_ascii_case("SELECT")
                && let Some((table, next)) = self.parse_select_into(&chars, i, known)
            {
                if !table.columns.is_empty() {
                    tables.push(table);
                }
                i = next;
                continue;
            }
            i = end;
        }
        tables
    }

    fn parse_create_temp(
        &self,
        chars: &[char],
        start: usize,
        _known: &[TableInfo],
    ) -> Option<(TableInfo, usize)> {
        let mut i = skip_space(chars, start, self.dialect);
        let mut explicit_temp = false;
        if let Some((word, end)) = read_word(chars, i, self.dialect)
            && (word.eq_ignore_ascii_case("TEMP") || word.eq_ignore_ascii_case("TEMPORARY"))
        {
            explicit_temp = true;
            i = skip_space(chars, end, self.dialect);
        }
        let (word, end) = read_word(chars, i, self.dialect)?;
        if !word.eq_ignore_ascii_case("TABLE") {
            return None;
        }
        i = skip_space(chars, end, self.dialect);
        if let Some((word, end)) = read_word(chars, i, self.dialect)
            && word.eq_ignore_ascii_case("IF")
        {
            let mut cursor = skip_space(chars, end, self.dialect);
            if let Some((word, end)) = read_word(chars, cursor, self.dialect)
                && word.eq_ignore_ascii_case("NOT")
            {
                cursor = skip_space(chars, end, self.dialect);
                if let Some((word, end)) = read_word(chars, cursor, self.dialect)
                    && word.eq_ignore_ascii_case("EXISTS")
                {
                    i = skip_space(chars, end, self.dialect);
                } else {
                    return None;
                }
            } else {
                return None;
            }
        }
        let (name, end) = read_word(chars, i, self.dialect)?;
        let is_temp_name = name.starts_with('#');
        if !explicit_temp && !is_temp_name {
            return None;
        }
        if !is_temp_name && self.dialect == Dialect::MsSql {
            return None;
        }
        let open = skip_space(chars, end, self.dialect);
        if chars.get(open) != Some(&'(') {
            return None;
        }
        let close = matching_paren(chars, open, self.dialect)?;
        let list: String = chars[open + 1..close].iter().collect();
        Some((
            TableInfo {
                database: None,
                schema: None,
                name,
                columns: temp_columns(&list, self.dialect),
            },
            close + 1,
        ))
    }

    fn parse_declare_table(&self, chars: &[char], start: usize) -> Option<(TableInfo, usize)> {
        let mut i = skip_space(chars, start, self.dialect);
        let (name, end) = read_word(chars, i, self.dialect)?;
        if !name.starts_with('@') {
            return None;
        }
        i = skip_space(chars, end, self.dialect);
        if let Some((word, end)) = read_word(chars, i, self.dialect)
            && word.eq_ignore_ascii_case("AS")
        {
            i = skip_space(chars, end, self.dialect);
        }
        let (word, end) = read_word(chars, i, self.dialect)?;
        if !word.eq_ignore_ascii_case("TABLE") {
            return None;
        }
        let open = skip_space(chars, end, self.dialect);
        if chars.get(open) != Some(&'(') {
            return None;
        }
        let close = matching_paren(chars, open, self.dialect)?;
        let list: String = chars[open + 1..close].iter().collect();
        Some((
            TableInfo {
                database: None,
                schema: None,
                name,
                columns: temp_columns(&list, self.dialect),
            },
            close + 1,
        ))
    }

    fn parse_select_into(
        &self,
        chars: &[char],
        select_start: usize,
        known: &[TableInfo],
    ) -> Option<(TableInfo, usize)> {
        let mut depth = 0usize;
        let mut i = select_start + 6;
        while i < chars.len() {
            if let Some(next) = skip_quoted_or_comment(chars, i, self.dialect) {
                i = next;
                continue;
            }
            match chars[i] {
                '(' => {
                    depth += 1;
                    i += 1;
                    continue;
                }
                ')' => {
                    if depth == 0 {
                        return None;
                    }
                    depth -= 1;
                    i += 1;
                    continue;
                }
                ';' if depth == 0 => return None,
                _ => {}
            }
            if !is_word_start(chars[i]) {
                i += 1;
                continue;
            }
            let end = word_end(chars, i);
            let word: String = chars[i..end].iter().collect();
            if depth == 0 && word.eq_ignore_ascii_case("FROM") {
                return None;
            }
            if depth == 0 && word.eq_ignore_ascii_case("INTO") {
                let (name, name_end) = read_word(chars, end, self.dialect)?;
                if !name.starts_with('#') {
                    return None;
                }
                let statement_end = find_statement_end(chars, name_end, self.dialect);
                let body: String = chars[select_start..i]
                    .iter()
                    .chain(chars[name_end..statement_end].iter())
                    .collect();
                let columns = self.infer_columns(&body, known);
                return Some((
                    TableInfo {
                        database: None,
                        schema: None,
                        name,
                        columns,
                    },
                    statement_end,
                ));
            }
            i = end;
        }
        None
    }

    /// Infers the output columns of a subquery or CTE body.
    fn infer_columns(&self, body: &str, known: &[TableInfo]) -> Vec<ColumnInfo> {
        let mut known = known.to_vec();
        for cte in cte_definitions(body, self.dialect) {
            let columns = if cte.columns.is_empty() {
                self.infer_columns(&cte.body, &known)
            } else {
                cte.columns
                    .iter()
                    .map(|name| ColumnInfo {
                        name: name.clone(),
                        data_type: "CTE".into(),
                    })
                    .collect()
            };
            known.push(TableInfo {
                database: None,
                schema: None,
                name: cte.name,
                columns,
            });
        }
        let chars: Vec<char> = body.chars().collect();
        let Some(select_start) = find_top_level_word_chars(&chars, "SELECT", self.dialect, 0)
        else {
            return Vec::new();
        };
        let from_start =
            find_top_level_word_chars(&chars, "FROM", self.dialect, select_start + 6)
                .unwrap_or(chars.len());
        let select_list: String = chars[select_start + 6..from_start].iter().collect();
        let mut columns = Vec::new();
        for item in split_top_level(&select_list, self.dialect) {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            if item == "*" {
                for table in referenced_from(body, self.dialect, &known) {
                    columns.extend(table.columns.iter().cloned());
                }
                continue;
            }
            if let Some(prefix) = item.strip_suffix(".*") {
                let prefix = prefix.trim();
                let resolved = self
                    .catalog
                    .tables
                    .iter()
                    .chain(known.iter())
                    .find(|table| table.name.eq_ignore_ascii_case(prefix))
                    .or_else(|| {
                        alias_table(body, prefix, self.dialect)
                            .and_then(|name| {
                                known
                                    .iter()
                                    .find(|table| table.name.eq_ignore_ascii_case(&name))
                            })
                    });
                if let Some(table) = resolved {
                    columns.extend(table.columns.iter().cloned());
                }
                continue;
            }
            let (name, data_type) = select_item_name(item, self.dialect, &known);
            if let Some(name) = name {
                columns.push(ColumnInfo { name, data_type });
            }
        }
        columns
    }
}

struct CteDef {
    name: String,
    columns: Vec<String>,
    body: String,
}

fn usage_of(usage: &BTreeMap<String, u64>, label: &str) -> u64 {
    let lower = label.to_lowercase();
    // Snippet labels end with " (snippet)"; rank by the short name too.
    let short = lower.strip_suffix(" (snippet)").unwrap_or(&lower);
    usage
        .get(&lower)
        .or_else(|| usage.get(short))
        .copied()
        .unwrap_or(0)
}

/// Match tier for a candidate:
/// 0 = prefix, 1 = substring, 2 = word / camel-case initials,
/// 3 = ordered subsequence fuzzy match.
fn match_tier(label: &str, prefix: &str) -> Option<u8> {
    if prefix.is_empty() {
        return Some(0);
    }
    let lower = label.to_lowercase();
    if lower.starts_with(prefix) {
        return Some(0);
    }
    if lower.contains(prefix) {
        return Some(1);
    }
    let initials: String = label
        .chars()
        .filter(|character| character.is_uppercase())
        .collect::<String>()
        .to_lowercase();
    if !initials.is_empty() && initials.starts_with(prefix) {
        return Some(2);
    }
    let words: Vec<&str> = label
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    if words.len() > 1 {
        let word_initials: String = words
            .iter()
            .filter_map(|word| word.chars().next())
            .flat_map(char::to_lowercase)
            .collect();
        if word_initials.starts_with(prefix) {
            return Some(2);
        }
    }
    let mut remaining = lower.chars();
    let mut matched = true;
    for wanted in prefix.chars() {
        if remaining.by_ref().any(|candidate| candidate == wanted) {
            continue;
        }
        matched = false;
        break;
    }
    matched.then_some(3)
}

fn table_display_name(table: &TableInfo) -> String {
    match (&table.database, &table.schema) {
        (Some(database), Some(schema))
            if !database.is_empty() && !database.eq_ignore_ascii_case(schema) =>
        {
            format!("{database}.{schema}.{}", table.name)
        }
        (_, Some(schema)) if !schema.is_empty() => format!("{schema}.{}", table.name),
        (Some(database), None) if !database.is_empty() => format!("{database}.{}", table.name),
        _ => table.name.clone(),
    }
}

fn mssql_sys_views() -> Vec<(&'static str, &'static [&'static str])> {
    vec![
        (
            "columns",
            &[
                "object_id",
                "name",
                "column_id",
                "system_type_id",
                "user_type_id",
                "max_length",
                "precision",
                "scale",
                "is_nullable",
                "is_identity",
                "is_computed",
            ],
        ),
        (
            "databases",
            &[
                "database_id",
                "name",
                "state_desc",
                "recovery_model_desc",
                "is_read_only",
                "create_date",
            ],
        ),
        (
            "foreign_keys",
            &[
                "object_id",
                "name",
                "parent_object_id",
                "referenced_object_id",
                "delete_referential_action_desc",
                "update_referential_action_desc",
                "is_disabled",
            ],
        ),
        (
            "indexes",
            &[
                "object_id",
                "name",
                "index_id",
                "type",
                "type_desc",
                "is_unique",
                "is_primary_key",
                "is_disabled",
            ],
        ),
        (
            "objects",
            &[
                "object_id",
                "name",
                "schema_id",
                "parent_object_id",
                "type",
                "type_desc",
                "create_date",
                "modify_date",
                "is_ms_shipped",
            ],
        ),
        (
            "procedures",
            &["object_id", "name", "schema_id", "type", "type_desc"],
        ),
        ("schemas", &["schema_id", "name", "principal_id"]),
        ("sql_modules", &["object_id", "definition", "uses_ansi_nulls"]),
        (
            "tables",
            &[
                "object_id",
                "name",
                "schema_id",
                "create_date",
                "modify_date",
                "is_ms_shipped",
            ],
        ),
    ]
}

/// True when the statement contains a CTE, derived table, temporary table or
/// table variable declaration.
fn has_virtual_sources(sql: &str, dialect: Dialect) -> bool {
    if sql.contains('#') || sql.contains('@') {
        return true;
    }
    let chars: Vec<char> = sql.chars().collect();
    if find_top_level_word_chars(&chars, "WITH", dialect, 0).is_some() {
        return true;
    }
    let mut i = 0;
    while i < chars.len() {
        if let Some(next) = skip_quoted_or_comment(&chars, i, dialect) {
            i = next;
            continue;
        }
        if is_word_start(chars[i]) {
            let end = word_end(&chars, i);
            let word: String = chars[i..end].iter().collect();
            if word.eq_ignore_ascii_case("TEMP")
                || word.eq_ignore_ascii_case("TEMPORARY")
                || word.eq_ignore_ascii_case("DECLARE")
            {
                return true;
            }
            if word.eq_ignore_ascii_case("FROM") || word.eq_ignore_ascii_case("JOIN") {
                let next = skip_space(&chars, end, dialect);
                if chars.get(next) == Some(&'(') {
                    return true;
                }
            }
            i = end;
            continue;
        }
        i += 1;
    }
    false
}

fn cte_definitions(sql: &str, dialect: Dialect) -> Vec<CteDef> {
    let chars: Vec<char> = sql.chars().collect();
    let Some(with_position) = find_top_level_word_chars(&chars, "WITH", dialect, 0) else {
        return Vec::new();
    };
    let mut i = skip_space(&chars, with_position + 4, dialect);
    if let Some((word, end)) = read_word(&chars, i, dialect)
        && word.eq_ignore_ascii_case("RECURSIVE")
    {
        i = skip_space(&chars, end, dialect);
    }
    let mut defs = Vec::new();
    while let Some((name, end)) = read_word(&chars, i, dialect) {
        i = skip_space(&chars, end, dialect);
        let mut columns = Vec::new();
        if chars.get(i) == Some(&'(') {
            let Some(close) = matching_paren(&chars, i, dialect) else {
                break;
            };
            let list: String = chars[i + 1..close].iter().collect();
            columns = split_top_level(&list, dialect)
                .iter()
                .map(|column| unquote_identifier(column.trim()))
                .filter(|column| !column.is_empty())
                .collect();
            i = skip_space(&chars, close + 1, dialect);
        }
        let Some((word, end)) = read_word(&chars, i, dialect) else {
            break;
        };
        if !word.eq_ignore_ascii_case("AS") {
            break;
        }
        i = skip_space(&chars, end, dialect);
        if let Some((word, end)) = read_word(&chars, i, dialect) {
            if word.eq_ignore_ascii_case("NOT") {
                if let Some((word, end)) = read_word(&chars, end, dialect)
                    && word.eq_ignore_ascii_case("MATERIALIZED")
                {
                    i = skip_space(&chars, end, dialect);
                }
            } else if word.eq_ignore_ascii_case("MATERIALIZED") {
                i = skip_space(&chars, end, dialect);
            }
        }
        if chars.get(i) != Some(&'(') {
            break;
        }
        let Some(close) = matching_paren(&chars, i, dialect) else {
            break;
        };
        defs.push(CteDef {
            name,
            columns,
            body: chars[i + 1..close].iter().collect(),
        });
        i = skip_space(&chars, close + 1, dialect);
        if chars.get(i) == Some(&',') {
            i = skip_space(&chars, i + 1, dialect);
        } else {
            break;
        }
    }
    defs
}

/// `(alias, body)` for every `FROM (SELECT ...) alias` / `JOIN (...) alias`.
fn derived_tables(sql: &str, dialect: Dialect) -> Vec<(String, String)> {
    let chars: Vec<char> = sql.chars().collect();
    let mut tables = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(next) = skip_quoted_or_comment(&chars, i, dialect) {
            i = next;
            continue;
        }
        if !is_word_start(chars[i]) {
            i += 1;
            continue;
        }
        let end = word_end(&chars, i);
        let word: String = chars[i..end].iter().collect();
        if !word.eq_ignore_ascii_case("FROM") && !word.eq_ignore_ascii_case("JOIN") {
            i = end;
            continue;
        }
        let open = skip_space(&chars, end, dialect);
        if chars.get(open) != Some(&'(') {
            i = open;
            continue;
        }
        let Some(close) = matching_paren(&chars, open, dialect) else {
            i = open + 1;
            continue;
        };
        let mut alias_at = skip_space(&chars, close + 1, dialect);
        if let Some((word, end)) = read_word(&chars, alias_at, dialect)
            && word.eq_ignore_ascii_case("AS")
        {
            alias_at = skip_space(&chars, end, dialect);
        }
        if let Some((alias, _)) = read_word(&chars, alias_at, dialect)
            && !is_reserved_alias(&alias)
        {
            tables.push((alias, chars[open + 1..close].iter().collect()));
            i = close + 1;
            continue;
        }
        i = open + 1;
    }
    tables
}

fn find_statement_end(chars: &[char], start: usize, dialect: Dialect) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < chars.len() {
        if let Some(next) = skip_quoted_or_comment(chars, i, dialect) {
            i = next;
            continue;
        }
        match chars[i] {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    chars.len()
}

/// Parses the parenthesized column list of a temporary table, table variable
/// or `CREATE TABLE` definition. Constraints are skipped.
fn temp_columns(list: &str, dialect: Dialect) -> Vec<ColumnInfo> {
    let mut columns = Vec::new();
    for segment in split_top_level(list, dialect) {
        let trimmed = segment.trim();
        if trimmed.is_empty() {
            continue;
        }
        let chars: Vec<char> = trimmed.chars().collect();
        let start = skip_space(&chars, 0, dialect);
        let end = word_end(&chars, start);
        let first: String = chars[start..end].iter().collect();
        if [
            "CONSTRAINT",
            "PRIMARY",
            "UNIQUE",
            "CHECK",
            "FOREIGN",
            "INDEX",
            "KEY",
            "PERIOD",
        ]
        .iter()
        .any(|keyword| first.eq_ignore_ascii_case(keyword))
        {
            continue;
        }
        let Some((name, name_end)) = read_word(&chars, start, dialect) else {
            continue;
        };
        let rest: String = chars[name_end..].iter().collect();
        let data_type = temp_column_type(&rest, dialect);
        if !name.is_empty() {
            columns.push(ColumnInfo { name, data_type });
        }
    }
    columns
}

fn temp_column_type(rest: &str, dialect: Dialect) -> String {
    let chars: Vec<char> = rest.chars().collect();
    let i = skip_space(&chars, 0, dialect);
    let Some((data_type, end)) = read_word(&chars, i, dialect) else {
        return String::new();
    };
    let mut result = data_type;
    let mut after = skip_space(&chars, end, dialect);
    if chars.get(after) == Some(&'(')
        && let Some(close) = matching_paren(&chars, after, dialect)
    {
        result.push_str(&chars[after..=close].iter().collect::<String>());
        after = skip_space(&chars, close + 1, dialect);
    }
    if let Some((next_word, next_end)) = read_word(&chars, after, dialect)
        && (next_word.eq_ignore_ascii_case("PRECISION")
            || next_word.eq_ignore_ascii_case("VARYING"))
    {
        result.push(' ');
        result.push_str(&next_word);
        let after_paren = skip_space(&chars, next_end, dialect);
        if chars.get(after_paren) == Some(&'(')
            && let Some(close) = matching_paren(&chars, after_paren, dialect)
        {
            result.push_str(&chars[after_paren..=close].iter().collect::<String>());
        }
    }
    result
}

fn referenced_from<'a>(
    body: &str,
    dialect: Dialect,
    known: &'a [TableInfo],
) -> Vec<&'a TableInfo> {
    referenced_table_names(body, dialect)
        .into_iter()
        .filter_map(|name| {
            known
                .iter()
                .find(|table| table.name.eq_ignore_ascii_case(&name))
        })
        .collect()
}

fn select_item_name(
    item: &str,
    dialect: Dialect,
    known: &[TableInfo],
) -> (Option<String>, String) {
    let item = item.trim();
    if item.is_empty() {
        return (None, String::new());
    }
    if let Some((expression, alias)) = split_alias(item, dialect) {
        let alias = unquote_identifier(&alias);
        if !alias.is_empty() {
            let data_type = source_column_type(&expression, known).unwrap_or_else(|| "expression".into());
            return (Some(alias), data_type);
        }
    }
    let simple = unquote_identifier(item);
    if let Some(column) = known
        .iter()
        .flat_map(|table| table.columns.iter())
        .find(|column| column.name.eq_ignore_ascii_case(&simple))
    {
        return (Some(column.name.clone()), column.data_type.clone());
    }
    let last = simple.rsplit('.').next().unwrap_or(&simple).to_string();
    if !last.is_empty() && last.chars().all(is_word_char) {
        (Some(last), "expression".into())
    } else {
        (None, String::new())
    }
}

fn source_column_type(expression: &str, known: &[TableInfo]) -> Option<String> {
    let expression = expression.trim();
    let name = unquote_identifier(expression);
    known
        .iter()
        .flat_map(|table| table.columns.iter())
        .find(|column| column.name.eq_ignore_ascii_case(&name))
        .map(|column| column.data_type.clone())
}

/// Returns `(expression, alias)` for `expr AS alias` or `expr alias`.
fn split_alias(item: &str, dialect: Dialect) -> Option<(String, String)> {
    let chars: Vec<char> = item.chars().collect();
    let mut depth = 0usize;
    let mut quote = None;
    let mut as_at = None;
    let mut i = 0;
    while i < chars.len() {
        let current = chars[i];
        if let Some(expected) = quote {
            if current == expected {
                quote = None;
            }
            i += 1;
            continue;
        }
        match current {
            '\'' | '"' | '`' => quote = Some(current),
            '[' => quote = Some(']'),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 && is_word_start(current) => {
                let end = word_end(&chars, i);
                let word: String = chars[i..end].iter().collect();
                if word.eq_ignore_ascii_case("AS") {
                    as_at = Some((i, end));
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    if let Some((start, end)) = as_at {
        let expression: String = chars[..start].iter().collect();
        let alias: String = chars[end..].iter().collect();
        return Some((expression.trim().to_string(), alias.trim().to_string()));
    }
    // Implicit alias: `COUNT(*) total`, but not `users.id`.
    let last_end = chars.len();
    let mut last_start = last_end;
    while last_start > 0 && is_word_char(chars[last_start - 1]) {
        last_start -= 1;
    }
    if last_start == last_end || last_start == 0 || !chars[last_start - 1].is_whitespace() {
        return None;
    }
    let alias: String = chars[last_start..last_end].iter().collect();
    if is_reserved_alias(&alias) {
        return None;
    }
    let expression: String = chars[..last_start].iter().collect();
    if expression.trim().is_empty() {
        return None;
    }
    let _ = dialect;
    Some((expression.trim().to_string(), alias))
}

fn unquote_identifier(value: &str) -> String {
    let value = value.trim();
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let close = match first {
        '"' | '`' => first,
        '[' => ']',
        _ => return value.to_string(),
    };
    if !value.ends_with(close) || value.len() < 2 {
        return value.to_string();
    }
    let inner = &value[first.len_utf8()..value.len() - close.len_utf8()];
    inner.replace(close, &close.to_string())
}

fn is_reserved_alias(word: &str) -> bool {
    matches!(
        word.to_ascii_uppercase().as_str(),
        "AS" | "FROM"
            | "WHERE"
            | "JOIN"
            | "INNER"
            | "LEFT"
            | "RIGHT"
            | "FULL"
            | "CROSS"
            | "OUTER"
            | "ON"
            | "GROUP"
            | "ORDER"
            | "HAVING"
            | "LIMIT"
            | "OFFSET"
            | "UNION"
            | "EXCEPT"
            | "INTERSECT"
            | "SELECT"
            | "VALUES"
            | "SET"
            | "USING"
            | "AND"
            | "OR"
            | "NOT"
            | "NULL"
    )
}

fn split_top_level(text: &str, dialect: Dialect) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut items = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote = None;
    let mut i = 0;
    while i < chars.len() {
        let character = chars[i];
        if let Some(expected) = quote {
            current.push(character);
            if character == expected {
                quote = None;
            }
            i += 1;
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
                items.push(std::mem::take(&mut current));
            }
            _ => current.push(character),
        }
        let _ = dialect;
        i += 1;
    }
    if !current.trim().is_empty() {
        items.push(current);
    }
    items
}

fn find_top_level_word_chars(
    chars: &[char],
    word: &str,
    dialect: Dialect,
    start: usize,
) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = start;
    while i < chars.len() {
        if let Some(next) = skip_quoted_or_comment(chars, i, dialect) {
            i = next;
            continue;
        }
        match chars[i] {
            '(' => {
                depth += 1;
                i += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            character if depth == 0 && is_word_start(character) => {
                let end = word_end(chars, i);
                let candidate: String = chars[i..end].iter().collect();
                if candidate.eq_ignore_ascii_case(word) {
                    return Some(i);
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    None
}

/// If `i` starts a quoted identifier / string or a comment, returns the index
/// after it.
fn skip_quoted_or_comment(chars: &[char], i: usize, dialect: Dialect) -> Option<usize> {
    let current = *chars.get(i)?;
    if current == '-' && chars.get(i + 1) == Some(&'-') {
        let mut j = i + 2;
        while j < chars.len() && chars[j] != '\n' {
            j += 1;
        }
        return Some(j);
    }
    if current == '/' && chars.get(i + 1) == Some(&'*') {
        let mut j = i + 2;
        while j + 1 < chars.len() {
            if chars[j] == '*' && chars[j + 1] == '/' {
                return Some(j + 2);
            }
            j += 1;
        }
        return Some(chars.len());
    }
    if current == '#' && dialect.is_mysql_family() {
        let mut j = i + 1;
        while j < chars.len() && chars[j] != '\n' {
            j += 1;
        }
        return Some(j);
    }
    let close = match current {
        '\'' | '"' | '`' => current,
        '[' => ']',
        _ => return None,
    };
    let mut j = i + 1;
    while j < chars.len() {
        if chars[j] == close {
            if chars.get(j + 1) == Some(&close) {
                j += 2;
                continue;
            }
            return Some(j + 1);
        }
        j += 1;
    }
    Some(chars.len())
}

fn skip_space(chars: &[char], mut i: usize, dialect: Dialect) -> usize {
    loop {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if let Some(next) = skip_quoted_or_comment(chars, i, dialect) {
            // Only whitespace-like comments advance; a quoted literal is a
            // token and must be returned to the caller.
            let is_comment = chars
                .get(i)
                .is_some_and(|character| *character == '-' || *character == '/' || *character == '#');
            if is_comment {
                i = next;
                continue;
            }
        }
        return i;
    }
}

fn read_word(chars: &[char], i: usize, dialect: Dialect) -> Option<(String, usize)> {
    let i = skip_space(chars, i, dialect);
    let first = *chars.get(i)?;
    let close = match first {
        '"' | '`' => Some(first),
        '[' => Some(']'),
        _ => None,
    };
    if let Some(close) = close {
        let mut value = String::new();
        let mut j = i + 1;
        while j < chars.len() {
            if chars[j] == close {
                if chars.get(j + 1) == Some(&close) {
                    value.push(close);
                    j += 2;
                    continue;
                }
                return Some((value, j + 1));
            }
            value.push(chars[j]);
            j += 1;
        }
        return None;
    }
    if !is_word_start(first) {
        return None;
    }
    let end = word_end(chars, i);
    Some((chars[i..end].iter().collect(), end))
}

fn matching_paren(chars: &[char], open: usize, dialect: Dialect) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < chars.len() {
        if let Some(next) = skip_quoted_or_comment(chars, i, dialect) {
            i = next;
            continue;
        }
        match chars[i] {
            '(' => {
                depth += 1;
                i += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn is_word_start(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '$' | '#' | '@')
}

fn word_end(chars: &[char], start: usize) -> usize {
    let mut end = start;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    end
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ScanToken {
    Word(String),
    Dot,
    OpenParen,
}

fn scan_tokens(sql: &str, dialect: Dialect) -> Vec<ScanToken> {
    let chars: Vec<char> = sql.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let current = chars[i];
        if current.is_whitespace() {
            i += 1;
            continue;
        }
        if current == '-' && chars.get(i + 1) == Some(&'-') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if current == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if current == '#' && dialect.is_mysql_family() {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if current == '\'' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && dialect.is_mysql_family() {
                    i += 2;
                    continue;
                }
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if current == '"' || current == '`' || (current == '[' && dialect.is_mssql()) {
            let close = if current == '[' { ']' } else { current };
            i += 1;
            let mut word = String::new();
            while i < chars.len() {
                if chars[i] == close {
                    if chars.get(i + 1) == Some(&close) {
                        word.push(close);
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                word.push(chars[i]);
                i += 1;
            }
            tokens.push(ScanToken::Word(word));
            continue;
        }
        if current.is_alphanumeric() || matches!(current, '_' | '$' | '#' | '@') {
            let start = i;
            while i < chars.len() && is_word_char(chars[i]) {
                i += 1;
            }
            tokens.push(ScanToken::Word(chars[start..i].iter().collect()));
            continue;
        }
        match current {
            '.' => tokens.push(ScanToken::Dot),
            '(' => tokens.push(ScanToken::OpenParen),
            _ => {}
        }
        i += 1;
    }
    tokens
}

fn referenced_table_names(sql: &str, dialect: Dialect) -> Vec<String> {
    let tokens = scan_tokens(sql, dialect);
    let mut names = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let ScanToken::Word(word) = token else {
            continue;
        };
        if !matches!(
            word.to_ascii_uppercase().as_str(),
            "FROM" | "JOIN" | "UPDATE" | "INTO"
        ) {
            continue;
        }
        let mut next = index + 1;
        if let Some(ScanToken::Word(word)) = tokens.get(next)
            && word.eq_ignore_ascii_case("ONLY")
        {
            next += 1;
        }
        let Some(ScanToken::Word(mut name)) = tokens.get(next).cloned() else {
            continue;
        };
        while matches!(tokens.get(next + 1), Some(ScanToken::Dot)) {
            let Some(ScanToken::Word(part)) = tokens.get(next + 2) else {
                break;
            };
            name = part.clone();
            next += 2;
        }
        names.push(name);
    }
    names
}

fn word_before(before: &str) -> (String, Option<String>) {
    let chars: Vec<char> = before.chars().collect();
    let end = chars.len();

    // `table.` at the cursor: the prefix is still empty, but the table is known.
    if end > 0 && chars[end - 1] == '.' {
        let dot = end - 1;
        let mut start = dot;
        while start > 0 && is_word_char(chars[start - 1]) {
            start -= 1;
        }
        let qualifier = if start < dot {
            Some(chars[start..dot].iter().collect())
        } else {
            None
        };
        return (String::new(), qualifier);
    }

    // Only the contiguous word touching the cursor counts. Space before the
    // cursor means "no prefix yet", which is what completion after SELECT
    // expects.
    if end == 0 || !is_word_char(chars[end - 1]) {
        return (String::new(), None);
    }

    let mut start = end;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let prefix: String = chars[start..end].iter().collect();

    let qualifier = if start > 0 && chars[start - 1] == '.' {
        let dot = start - 1;
        let mut qualifier_start = dot;
        while qualifier_start > 0 && is_word_char(chars[qualifier_start - 1]) {
            qualifier_start -= 1;
        }
        if qualifier_start < dot {
            Some(chars[qualifier_start..dot].iter().collect())
        } else {
            None
        }
    } else {
        None
    };

    (prefix, qualifier)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#' | '@')
}

fn context_before(before: &str, dialect: Dialect) -> Option<&'static str> {
    let masked = crate::mask::mask_sql(before, dialect);
    let upper = masked.to_ascii_uppercase();
    let word = upper
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .rfind(|word| !word.is_empty())?;
    Some(match word {
        "FROM" => "FROM",
        "JOIN" => "JOIN",
        "INTO" => "INTO",
        "UPDATE" => "UPDATE",
        "TABLE" => "TABLE",
        _ => "OTHER",
    })
}

fn alias_table(before: &str, alias: &str, dialect: Dialect) -> Option<String> {
    let masked = crate::mask::mask_sql(before, dialect);
    let tokens: Vec<&str> = masked
        .split(|c: char| {
            !(c.is_alphanumeric() || matches!(c, '_' | '.' | '#' | '@'))
        })
        .filter(|token| !token.is_empty())
        .collect();
    for (index, token) in tokens.iter().enumerate() {
        if token.eq_ignore_ascii_case("FROM") || token.eq_ignore_ascii_case("JOIN") {
            let table = tokens.get(index + 1)?;
            let table = table.rsplit('.').next().unwrap_or(table);
            let candidate = tokens.get(index + 2).copied();
            let candidate = if candidate.is_some_and(|word| word.eq_ignore_ascii_case("AS")) {
                tokens.get(index + 3).copied()
            } else {
                candidate
            };
            if candidate.is_some_and(|word| word.eq_ignore_ascii_case(alias)) {
                return Some(table.to_string());
            }
        }
    }
    None
}

fn quote_identifier(name: &str, dialect: Dialect) -> String {
    let needs_quote = name.is_empty()
        || name.chars().next().is_some_and(|c| c.is_ascii_digit())
        || name
            .chars()
            .any(|c| !(c.is_alphanumeric() || c == '_' || c == '$'));
    if !needs_quote {
        return name.to_string();
    }
    match dialect {
        Dialect::MsSql => format!("[{}]", name.replace(']', "]]")),
        Dialect::MySql | Dialect::MariaDb => format!("`{}`", name.replace('`', "``")),
        Dialect::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

fn keywords(dialect: Dialect) -> Vec<&'static str> {
    const COMMON: &[&str] = &[
        "ADD",
        "ALL",
        "ALTER",
        "AND",
        "AS",
        "ASC",
        "BEGIN",
        "BETWEEN",
        "BY",
        "CASE",
        "CAST",
        "CHECK",
        "COLUMN",
        "COMMIT",
        "CONSTRAINT",
        "CREATE",
        "CROSS",
        "DEFAULT",
        "DELETE",
        "DESC",
        "DISTINCT",
        "DROP",
        "ELSE",
        "END",
        "EXISTS",
        "EXPLAIN",
        "FALSE",
        "FOREIGN",
        "FROM",
        "FULL",
        "GROUP",
        "HAVING",
        "IN",
        "INDEX",
        "INNER",
        "INSERT",
        "INTO",
        "IS",
        "JOIN",
        "KEY",
        "LEFT",
        "LIKE",
        "LIMIT",
        "NOT",
        "NULL",
        "OFFSET",
        "ON",
        "OR",
        "ORDER",
        "OUTER",
        "PRIMARY",
        "REFERENCES",
        "RIGHT",
        "ROLLBACK",
        "SELECT",
        "SET",
        "TABLE",
        "THEN",
        "TRANSACTION",
        "TRUE",
        "UNION",
        "UNIQUE",
        "UPDATE",
        "VALUES",
        "VIEW",
        "WHEN",
        "WHERE",
        "WITH",
    ];
    const MYSQL: &[&str] = &[
        "AUTO_INCREMENT",
        "CHANGE",
        "DELIMITER",
        "ENGINE",
        "FORCE",
        "IGNORE",
        "LOCK",
        "MODIFY",
        "RENAME",
        "REPLACE",
        "SHOW",
        "TRUNCATE",
        "USE",
    ];
    const MARIADB: &[&str] = &[
        "AUTO_INCREMENT",
        "DELIMITER",
        "ENGINE",
        "REPLACE",
        "SHOW",
        "TRUNCATE",
        "USE",
    ];
    const MSSQL: &[&str] = &[
        "APPLY",
        "CATCH",
        "CLUSTERED",
        "DBCC",
        "GO",
        "IDENTITY",
        "IF",
        "MERGE",
        "NOLOCK",
        "OUTPUT",
        "PIVOT",
        "PROC",
        "RAISERROR",
        "TOP",
        "TRAN",
        "TRY",
        "UNPIVOT",
        "USE",
        "WAITFOR",
    ];
    const SQLITE: &[&str] = &[
        "AUTOINCREMENT",
        "ATTACH",
        "DETACH",
        "GLOB",
        "PRAGMA",
        "REINDEX",
        "REPLACE",
        "VACUUM",
        "WITHOUT",
    ];

    let specific = match dialect {
        Dialect::Sqlite => SQLITE,
        Dialect::MySql => MYSQL,
        Dialect::MariaDb => MARIADB,
        Dialect::MsSql => MSSQL,
    };
    let mut list: Vec<&'static str> = specific.iter().chain(COMMON.iter()).copied().collect();
    list.sort_unstable();
    list.dedup();
    list
}

fn functions(dialect: Dialect) -> Vec<&'static str> {
    let mut list = vec![
        "ABS",
        "AVG",
        "CAST",
        "COALESCE",
        "CONCAT",
        "COUNT",
        "CURRENT_DATE",
        "CURRENT_TIME",
        "CURRENT_TIMESTAMP",
        "DATE",
        "IFNULL",
        "LENGTH",
        "LOWER",
        "MAX",
        "MIN",
        "NULLIF",
        "REPLACE",
        "ROUND",
        "SUBSTR",
        "SUBSTRING",
        "SUM",
        "TRIM",
        "UPPER",
    ];
    match dialect {
        Dialect::MsSql => list.extend([
            "CHARINDEX",
            "CONVERT",
            "DATEADD",
            "DATEDIFF",
            "DATENAME",
            "DATEPART",
            "FORMAT",
            "GETDATE",
            "GETUTCDATE",
            "IIF",
            "ISNULL",
            "LEN",
            "NEWID",
            "ROW_NUMBER",
            "STRING_AGG",
            "TRY_CONVERT",
        ]),
        Dialect::MySql | Dialect::MariaDb => list.extend([
            "DATE_FORMAT",
            "DATEDIFF",
            "GROUP_CONCAT",
            "JSON_EXTRACT",
            "JSON_OBJECT",
            "NOW",
            "REGEXP_REPLACE",
            "STR_TO_DATE",
            "TIMESTAMPDIFF",
        ]),
        Dialect::Sqlite => list.extend([
            "CHANGES",
            "DATETIME",
            "GROUP_CONCAT",
            "JSON",
            "JSON_ARRAY",
            "JSON_EXTRACT",
            "JULIANDAY",
            "PRINTF",
            "STRFTIME",
            "TOTAL_CHANGES",
            "TYPEOF",
        ]),
    }
    list.sort_unstable();
    list.dedup();
    list
}

fn types(dialect: Dialect) -> Vec<&'static str> {
    let mut list = vec![
        "BIGINT",
        "BLOB",
        "BOOLEAN",
        "CHAR",
        "DATE",
        "DATETIME",
        "DECIMAL",
        "DOUBLE",
        "FLOAT",
        "INT",
        "INTEGER",
        "NUMERIC",
        "REAL",
        "SMALLINT",
        "TEXT",
        "TIME",
        "TIMESTAMP",
        "TINYINT",
        "VARCHAR",
        "XML",
    ];
    match dialect {
        Dialect::MsSql => list.extend([
            "BINARY",
            "BIT",
            "DATETIME2",
            "DATETIMEOFFSET",
            "IMAGE",
            "MONEY",
            "NCHAR",
            "NTEXT",
            "NVARCHAR",
            "ROWVERSION",
            "SMALLDATETIME",
            "SMALLMONEY",
            "UNIQUEIDENTIFIER",
            "VARBINARY",
        ]),
        Dialect::MySql | Dialect::MariaDb => list.extend([
            "DATETIME",
            "ENUM",
            "JSON",
            "LONGBLOB",
            "LONGTEXT",
            "MEDIUMINT",
            "MEDIUMTEXT",
            "SET",
            "TINYTEXT",
            "YEAR",
        ]),
        Dialect::Sqlite => list.extend(["ANY", "INT2", "INT8", "VARYING CHARACTER"]),
    }
    list.sort_unstable();
    list.dedup();
    list
}

/// Returns the body of a built-in snippet by short name.
pub fn builtin_snippet(dialect: Dialect, name: &str) -> Option<&'static str> {
    snippets(dialect)
        .iter()
        .find(|(short, _)| short.eq_ignore_ascii_case(name))
        .map(|(_, body)| *body)
}

fn snippets(dialect: Dialect) -> &'static [(&'static str, &'static str)] {
    match dialect {
        Dialect::MsSql => &[
            ("sel", "SELECT TOP (100) *\nFROM {{cursor}}{{cursor}}"),
            ("selc", "SELECT COUNT(*)\nFROM {{cursor}}\nWHERE {{cursor}};"),
            ("ins", "INSERT INTO {{cursor}} ()\nVALUES ({{cursor}});"),
            ("insel", "INSERT INTO  ()\nSELECT \nFROM ;"),
            ("upd", "UPDATE {{cursor}} SET \nWHERE {{cursor}};"),
            ("del", "DELETE FROM {{cursor}}\nWHERE {{cursor}};"),
            ("join", "SELECT *\nFROM a\nJOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            ("leftjoin", "SELECT *\nFROM a\nLEFT JOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
            ("case", "CASE\n    WHEN  THEN \n    ELSE \nEND"),
            ("idx", "CREATE INDEX {{cursor}} ON {{cursor}} ();"),
            ("view", "CREATE VIEW {{cursor}} AS\nSELECT *\nFROM {{cursor}};"),
            (
                "upsert",
                "MERGE INTO  AS target\nUSING  AS source ON target.id = source.id\nWHEN MATCHED THEN UPDATE SET \nWHEN NOT MATCHED THEN INSERT () VALUES ();",
            ),
            ("tran", "BEGIN TRANSACTION;\n\nCOMMIT TRANSACTION;"),
        ],
        Dialect::MySql | Dialect::MariaDb => &[
            ("sel", "SELECT *\nFROM {{cursor}}\nLIMIT 100;"),
            ("selc", "SELECT COUNT(*)\nFROM {{cursor}}\nWHERE {{cursor}};"),
            ("ins", "INSERT INTO {{cursor}} ()\nVALUES ({{cursor}});"),
            ("insel", "INSERT INTO  ()\nSELECT \nFROM ;"),
            ("upd", "UPDATE {{cursor}} SET \nWHERE {{cursor}};"),
            ("del", "DELETE FROM {{cursor}}\nWHERE {{cursor}};"),
            ("join", "SELECT *\nFROM a\nJOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            ("leftjoin", "SELECT *\nFROM a\nLEFT JOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
            ("case", "CASE\n    WHEN  THEN \n    ELSE \nEND"),
            ("idx", "CREATE INDEX {{cursor}} ON {{cursor}} ();"),
            ("view", "CREATE VIEW {{cursor}} AS\nSELECT *\nFROM {{cursor}};"),
            (
                "upsert",
                "INSERT INTO  ()\nVALUES ()\nON DUPLICATE KEY UPDATE ;",
            ),
            ("tran", "START TRANSACTION;\n\nCOMMIT;"),
        ],
        Dialect::Sqlite => &[
            ("sel", "SELECT *\nFROM {{cursor}}\nLIMIT 100;"),
            ("selc", "SELECT COUNT(*)\nFROM {{cursor}}\nWHERE {{cursor}};"),
            ("ins", "INSERT INTO {{cursor}} ()\nVALUES ({{cursor}});"),
            ("insel", "INSERT INTO  ()\nSELECT \nFROM ;"),
            ("upd", "UPDATE {{cursor}} SET \nWHERE {{cursor}};"),
            ("del", "DELETE FROM {{cursor}}\nWHERE {{cursor}};"),
            ("join", "SELECT *\nFROM a\nJOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            ("leftjoin", "SELECT *\nFROM a\nLEFT JOIN b ON a.id = b.a_id\nWHERE {{cursor}};"),
            (
                "cte",
                "WITH cte AS (\n    SELECT *\n    FROM \n)\nSELECT * FROM cte;",
            ),
            ("case", "CASE\n    WHEN  THEN \n    ELSE \nEND"),
            ("idx", "CREATE INDEX {{cursor}} ON {{cursor}} ();"),
            ("view", "CREATE VIEW {{cursor}} AS\nSELECT *\nFROM {{cursor}};"),
            (
                "upsert",
                "INSERT INTO  ()\nVALUES ()\nON CONFLICT (id) DO UPDATE SET ;",
            ),
            ("tran", "BEGIN;\n\nCOMMIT;"),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> CompletionEngine {
        let mut engine = CompletionEngine::new(Dialect::Sqlite);
        engine.set_catalog(Catalog {
            snippets: Vec::new(),
            tables: vec![
                TableInfo {
                    database: None,
                    schema: None,
                    name: "users".into(),
                    columns: vec![
                        ColumnInfo {
                            name: "id".into(),
                            data_type: "INTEGER".into(),
                        },
                        ColumnInfo {
                            name: "name".into(),
                            data_type: "TEXT".into(),
                        },
                    ],
                },
                TableInfo {
                    database: None,
                    schema: None,
                    name: "orders".into(),
                    columns: vec![
                        ColumnInfo {
                            name: "id".into(),
                            data_type: "INTEGER".into(),
                        },
                        ColumnInfo {
                            name: "total".into(),
                            data_type: "DECIMAL".into(),
                        },
                    ],
                },
            ],
        });
        engine
    }

    #[test]
    fn ranks_frequently_used_candidates_first() {
        let mut engine = CompletionEngine::new(Dialect::Sqlite);
        engine.set_catalog(Catalog {
            snippets: Vec::new(),
            tables: vec![
                TableInfo {
                    database: None,
                    schema: None,
                    name: "orders".into(),
                    columns: Vec::new(),
                },
                TableInfo {
                    database: None,
                    schema: None,
                    name: "users".into(),
                    columns: Vec::new(),
                },
            ],
        });
        let alphabetically = engine.complete("SELECT * FROM ", 14);
        let position = |items: &[Completion], label: &str| {
            items.iter().position(|item| item.label == label).unwrap()
        };
        assert!(position(&alphabetically, "orders") < position(&alphabetically, "users"));
        let mut usage = BTreeMap::new();
        usage.insert("users".to_string(), 12);
        engine.set_usage(usage);
        let ranked = engine.complete("SELECT * FROM ", 14);
        assert!(position(&ranked, "users") < position(&ranked, "orders"));
        engine.set_pinned(vec!["orders".into()]);
        let pinned = engine.complete("SELECT * FROM ", 14);
        assert!(position(&pinned, "orders") < position(&pinned, "users"));
    }

    #[test]
    fn matches_contains_camel_and_fuzzy_candidates() {
        assert_eq!(match_tier("users", "sers"), Some(1));
        assert_eq!(match_tier("UserAccounts", "ua"), Some(2));
        assert_eq!(match_tier("SELECT", "slct"), Some(3));
        assert_eq!(match_tier("SELECT", "xyz"), None);
        let mut camel_engine = CompletionEngine::new(Dialect::Sqlite);
        camel_engine.set_catalog(Catalog {
            snippets: Vec::new(),
            tables: vec![TableInfo {
                database: None,
                schema: None,
                name: "UserAccounts".into(),
                columns: Vec::new(),
            }],
        });
        let camel = camel_engine.complete("SELECT * FROM ua", 16);
        assert!(camel.iter().any(|item| item.label == "UserAccounts"));
        let contains = engine().complete("SELECT * FROM sers", 18);
        assert!(contains.iter().any(|item| item.label == "users"));
        let fuzzy = camel_engine.complete("sel", 3);
        assert!(fuzzy.iter().any(|item| item.label == "SELECT"));
    }

    #[test]
    fn completes_keywords_by_prefix() {
        let items = engine().complete("SEL", 3);
        assert!(items.iter().any(|item| item.label == "SELECT"));
    }

    #[test]
    fn completes_tables_after_from() {
        let items = engine().complete("SELECT * FROM us", 16);
        assert!(items.iter().any(|item| item.label == "users"));
    }

    #[test]
    fn completes_columns_after_qualifier() {
        let items = engine().complete("SELECT u. FROM users u", 9);
        assert!(items.iter().any(|item| item.label == "id"));
        assert!(items.iter().any(|item| item.label == "name"));
    }

    #[test]
    fn scopes_columns_to_referenced_tables() {
        let items = engine().complete("SELECT  FROM orders", 7);
        assert!(items.iter().any(|item| item.label == "total"));
        assert!(!items.iter().any(|item| item.label == "name"));
    }

    #[test]
    fn scopes_columns_through_qualified_and_quoted_names() {
        let mut engine = CompletionEngine::new(Dialect::MsSql);
        engine.set_catalog(Catalog {
            snippets: Vec::new(),
            tables: vec![TableInfo {
                database: None,
                schema: Some("dbo".into()),
                name: "orders".into(),
                columns: vec![ColumnInfo {
                    name: "total".into(),
                    data_type: "DECIMAL".into(),
                }],
            }],
        });
        let items = engine.complete("SELECT  FROM [dbo].[orders]", 7);
        assert!(items.iter().any(|item| item.label == "total"));
        assert!(engine.complete("SELECT  FROM", 7).iter().any(|item| item.label == "total"));
    }

    #[test]
    fn completes_cte_columns_from_the_select_list() {
        let engine = engine();
        let sql = "WITH recent AS (SELECT id, name FROM users) SELECT recent. FROM recent";
        let cursor = sql.find("recent. FROM").unwrap() + "recent.".len();
        let items = engine.complete(sql, cursor);
        assert!(items.iter().any(|item| item.label == "id"));
        assert!(items.iter().any(|item| item.label == "name"));
        assert!(!items.iter().any(|item| item.label == "total"));
    }

    #[test]
    fn expands_wildcards_when_inferring_cte_columns() {
        let engine = engine();
        let sql = "WITH all_users AS (SELECT * FROM users) SELECT all_users. FROM all_users";
        let cursor = sql.find("all_users. FROM").unwrap() + "all_users.".len();
        let items = engine.complete(sql, cursor);
        assert!(items.iter().any(|item| item.label == "id"));
        assert!(items.iter().any(|item| item.label == "name"));
        assert!(!items.iter().any(|item| item.label == "total"));
    }

    #[test]
    fn honours_explicit_cte_column_names() {
        let engine = engine();
        let sql = "WITH cte(a, b) AS (SELECT id, name FROM users) SELECT cte. FROM cte";
        let cursor = sql.find("cte. FROM").unwrap() + "cte.".len();
        let items = engine.complete(sql, cursor);
        assert!(items.iter().any(|item| item.label == "a"));
        assert!(items.iter().any(|item| item.label == "b"));
        assert!(!items.iter().any(|item| item.label == "id"));
    }

    #[test]
    fn completes_derived_table_columns() {
        let engine = engine();
        let sql = "SELECT x. FROM (SELECT id, name FROM users) AS x";
        let cursor = sql.find("x. FROM").unwrap() + "x.".len();
        let items = engine.complete(sql, cursor);
        assert!(items.iter().any(|item| item.label == "id"));
        assert!(items.iter().any(|item| item.label == "name"));
    }

    #[test]
    fn lists_tables_after_a_database_qualifier() {
        let mut engine = engine();
        engine.catalog.tables.push(TableInfo {
            database: Some("sales".into()),
            schema: Some("sales".into()),
            name: "orders_history".into(),
            columns: vec![ColumnInfo {
                name: "total".into(),
                data_type: "DECIMAL".into(),
            }],
        });
        let sql = "SELECT * FROM sales.";
        let items = engine.complete(sql, sql.len());
        assert!(items.iter().any(|item| item.label == "orders_history"));
    }

    #[test]
    fn suggests_mssql_system_views_and_their_columns() {
        let mut engine = CompletionEngine::new(Dialect::MsSql);
        engine.set_catalog(Catalog::default());
        let items = engine.complete("SELECT * FROM sys.", 18);
        assert!(items.iter().any(|item| item.label == "objects"));
        assert!(items.iter().any(|item| item.label == "tables"));
        let items = engine.complete("SELECT sys.objects.", 19);
        assert!(items.iter().any(|item| item.label == "object_id"));
        assert!(items.iter().any(|item| item.label == "name"));
    }

    #[test]
    fn suggests_dbcc_commands_after_dbcc() {
        let mut engine = CompletionEngine::new(Dialect::MsSql);
        engine.set_catalog(Catalog::default());
        let items = engine.complete("DBCC ", 5);
        assert!(items.iter().any(|item| item.label == "CHECKDB"));
        assert!(items.iter().any(|item| item.label == "FREEPROCCACHE"));
    }

    #[test]
    fn snippets_cover_common_statements_per_dialect() {
        for dialect in [Dialect::Sqlite, Dialect::MySql, Dialect::MsSql] {
            let snippets = snippets(dialect);
            for short in ["sel", "ins", "upd", "del", "join", "cte", "view"] {
                assert!(
                    snippets.iter().any(|(name, _)| *name == short),
                    "{dialect:?} is missing snippet {short}"
                );
            }
        }
        assert!(
            snippets(Dialect::MsSql)
                .iter()
                .any(|(name, body)| *name == "sel" && body.contains("TOP"))
        );
        assert!(
            snippets(Dialect::MySql)
                .iter()
                .any(|(name, body)| *name == "upsert" && body.contains("ON DUPLICATE KEY"))
        );
        assert!(
            snippets(Dialect::Sqlite)
                .iter()
                .any(|(name, body)| *name == "upsert" && body.contains("ON CONFLICT"))
        );
    }

    #[test]
    fn includes_custom_snippets_in_completion() {
        let mut engine = engine();
        engine.catalog.snippets.push(SnippetInfo {
            name: "my_sel".into(),
            body: "SELECT {{cursor}};".into(),
        });
        let items = engine.complete("my_sel", 6);
        let snippet = items
            .iter()
            .find(|item| item.label == "my_sel (snippet)")
            .unwrap();
        assert_eq!(snippet.insert, "SELECT ;");
    }

    #[test]
    fn completes_columns_of_a_mssql_temp_table() {
        let engine = CompletionEngine::new(Dialect::MsSql);
        let sql = "CREATE TABLE #tmp (id INT, name NVARCHAR(50), PRIMARY KEY (id));\nSELECT * FROM #tmp WHERE ";
        let items = engine.complete(sql, sql.len());
        let names: Vec<&str> = items
            .iter()
            .filter(|item| item.kind == CompletionKind::Column)
            .map(|item| item.label.as_str())
            .collect();
        assert!(names.contains(&"id"));
        assert!(names.contains(&"name"));
        assert!(items.iter().any(|item| item.detail == "#tmp · NVARCHAR(50)"));

        let sql = "CREATE TABLE #tmp (id INT, name NVARCHAR(50));\nSELECT #tmp. FROM #tmp";
        let cursor = sql.find("#tmp.").unwrap() + "#tmp.".len();
        let items = engine.complete(sql, cursor);
        assert!(items.iter().any(|item| item.label == "id" && item.detail == "INT"));
        assert!(
            items
                .iter()
                .any(|item| item.label == "name" && item.detail == "NVARCHAR(50)")
        );

        let sql = "CREATE TABLE #tmp (id INT);\nSELECT * FROM ";
        let items = engine.complete(sql, sql.len());
        assert!(
            items
                .iter()
                .any(|item| item.label == "#tmp"
                    && item.detail == "临时表"
                    && item.insert == "[#tmp]")
        );
    }

    #[test]
    fn completes_table_variable_columns_and_inserts_unquoted() {
        let engine = CompletionEngine::new(Dialect::MsSql);
        let sql = "DECLARE @t TABLE (id INT, total DECIMAL(10, 2));\nSELECT t. FROM @t t";
        let cursor = sql.find("t.").unwrap() + 2;
        let items = engine.complete(sql, cursor);
        assert!(
            items
                .iter()
                .any(|item| item.label == "id" && item.detail == "INT")
        );
        assert!(
            items
                .iter()
                .any(|item| item.label == "total" && item.detail == "DECIMAL(10, 2)")
        );

        let sql = "DECLARE @t AS TABLE (id INT);\nSELECT * FROM ";
        let items = engine.complete(sql, sql.len());
        assert!(
            items
                .iter()
                .any(|item| item.label == "@t" && item.detail == "表变量" && item.insert == "@t")
        );
    }

    #[test]
    fn infers_columns_of_select_into_temp_table() {
        let engine = CompletionEngine::new(Dialect::MsSql);
        let sql = "SELECT 1 AS a, 'x' AS b INTO #copy FROM users;\nSELECT #copy. FROM #copy";
        let cursor = sql.find("#copy.").unwrap() + "#copy.".len();
        let items = engine.complete(sql, cursor);
        assert!(items.iter().any(|item| item.label == "a"));
        assert!(items.iter().any(|item| item.label == "b"));
    }

    #[test]
    fn completes_mysql_temporary_table() {
        let mut engine = CompletionEngine::new(Dialect::MySql);
        engine.set_catalog(Catalog::default());
        let sql = "CREATE TEMPORARY TABLE IF NOT EXISTS tmp (id INT, label VARCHAR(20), UNIQUE KEY uk_label (label));\nSELECT tmp. FROM tmp";
        let cursor = sql.find("tmp.").unwrap() + "tmp.".len();
        let items = engine.complete(sql, cursor);
        assert!(items.iter().any(|item| item.label == "id" && item.detail == "INT"));
        assert!(
            items
                .iter()
                .any(|item| item.label == "label" && item.detail == "VARCHAR(20)")
        );
        assert!(!items.iter().any(|item| item.label == "UNIQUE"));
    }

    #[test]
    fn quotes_identifiers_when_needed() {
        assert_eq!(quote_identifier("odd name", Dialect::MsSql), "[odd name]");
        assert_eq!(quote_identifier("odd name", Dialect::MySql), "`odd name`");
    }
}
