# SQL 补全「总是不到位」根因分析

> 现象：在 MSSQL 查询标签中编写 `create index ix on ` 时，`on ` 后没有弹出表补全；同时其他位置的补全也经常出现「该有的没有」「有时有有时没有」「刷新/切换后一直不对」的情况。
>
> 本文只做根因定位与证据记录，不把问题归因于单一语法规则缺失。结论基于对当前工作树代码的走读和本地探针测试（2026-12-17）。

---

## 1. 结论摘要（按影响从大到小）

| 优先级 | 根因 | 直接影响 |
| --- | --- | --- |
| P0 | 编辑器里的补全 Catalog 是创建编辑器时的一次性快照，对象树元数据加载/刷新/切换数据库/加载表附加信息后不会回灌到已打开的查询标签 | `on ` 后、`from ` 后、列补全、表名补全拿不到真实表/列，表格数据明明在对象树里但补全为空或一直是旧表 |
| P0 | 语句边界只识别 `;`，不识别换行和 `GO`；且 MSSQL 状态机只按「语句第一个关键字」分发 | 在已有语句下方新起一行、`GO` 分隔的多批次脚本、`BEGIN`/`IF`/存储过程/触发器体里写 `CREATE INDEX ... ON`，会回落到旧的通用扫描器，`on ` 后没有表补全 |
| P0 | `create-index-on` 等表名候选只来自 `Catalog` 且按 `active_database` 精确匹配、按查询会话的数据库未对齐 | 右键其他数据库/表新建查询、切换查询数据库、元数据未加载完成或 `active_database` 为空（或不等）时，`ON ` 候选为空 |
| P1 | `sqlparser` 只在完整合法 SQL 上解析成功；输入过程中几乎必然失败并缓存 `None`，回落到能力有限的正则扫描 | 表别名、列补全、`ON` 条件补全、`MERGE`/多表场景经常丢表或认错别名；但这不是 `ON ` 后表补全为空的唯一原因 |
| P1 | 补全候选由三层（新 MSSQL 状态机、旧 `mssql_hint_clause`/`ddl_clause`/`clause_at`、`engine` 对象/列分支）靠一个 `clause` 字符串拼接，兜底逻辑与自动触发白名单容易漏 | 某些上下文落入旧扫描器后给错候选或不弹窗；自动触发依赖关键字表/`opens_on_space` 白名单 |
| P1 | 编辑器弹窗已打开时，字母输入不会重新请求补全，只过滤旧候选；请求是异步的，快速输入会取消前一次请求 | 补全列表滞后、需要再敲一个触发字符才刷新 |
| P2 | 现有测试全部使用人工构造的完整 `Catalog` 和单条大写 SQL，未覆盖 App 的 `Metadata -> SqlAssist -> Editor` 真实链路、多语句/`GO`、数据库切换 | 单元测试全绿，但真实界面仍复现问题 |

---

## 2. P0-1：补全 Catalog 是一次性快照，元数据更新不会回灌编辑器

### 2.1 代码事实

1. `crates/dbcraft-app/src/app.rs:2394` `make_editor` 在创建编辑器时调用 `self.metadata.get(&connection_id).map(Metadata::catalog)`（`app.rs:2403`），把结果按值传给 `SqlAssist::new_with_usage`（`app.rs:2441`）。
2. `crates/dbcraft-app/src/sql_assist.rs:84` `SqlAssist::new_with_usage` 内部 `CompletionEngine::new(dialect)` 后 `engine.set_catalog(catalog)`，此后 `SqlAssist` 里的 `engine` 只存在于该编辑器实例里，没有对外更新接口。
3. `rebuild_all_editors`（`app.rs:2451`）会重新调用 `make_editor`，但整个项目只在两处调用它：
   - `app.rs:7600`：使用 snippet 后；
   - `app.rs:10388`：设置里改了编辑器相关选项。
4. 以下元数据变化路径**都只改 `self.metadata`，不重建编辑器**：
   - `crates/dbcraft-app/src/app/sidebar.rs:528` `TreeJobOutcome::Metadata`：异步对象树加载结果、懒加载数据库对象、刷新对象树后的 `merge_database_objects`；
   - `sidebar.rs` 的 `TreeJobOutcome::TableExtras`：展开表后补上的索引/外键/约束；
   - `app.rs:5101` `refresh_metadata_with_system`：顶部刷新/切库后的 `Metadata::load_mssql`；
   - `app.rs:5667` `switch_tab_database` → `apply_current_database`（`app.rs:5695`）修改 `metadata.current_database` 并 `refresh_metadata`；
   - `app.rs:2578` / `create_tab_with_options` 之外的其他 `Metadata::load_*` 插入路径（`app.rs:6199` 等）。

### 2.2 结果

- 查询标签一旦先于元数据加载完成创建（例如刚连上连接就打开查询、恢复草稿/自动恢复标签、切库请求还在异步执行、右键另一个数据库/表创建查询），编辑器拿到的 `Catalog` 可能是：
  - 空的（`Catalog::default()`，`active_database = None`，`tables = []`）；或
  - 旧的（只有旧数据库/旧对象，没有新加载或刚刷新的表/列）。
- 之后对象树显示的表、展开表得到的列、刷新出来的新表都不会进入该编辑器的补全引擎，直到触发一次「使用 snippet」或「修改编辑器设置」导致 `rebuild_all_editors`。
- 这能直接解释「`create index ix on ` 后面应该出表，却没有任何提示」以及「补全总是不到位」：`create-index-on` 的表/架构候选来自 `environment_for` 里的 `active_schema`（`crates/dbcraft-sql/src/completion/engine.rs:1411`）和 `base_groups`（`engine.rs:1478`），Catalog 为空或旧，候选自然为空或错误。

### 2.3 查询会话数据库未对齐（同一根因的另一面）

- `create_tab_with_options`（`app.rs:2509`）收到 `database_override` 时只把连接配置的 database 改成目标库并建立 session，**没有**把编辑器 Catalog 的 `active_database` 对齐到该库，也没有保证该库对象已加载。
- `make_editor` 生成的 `Catalog.active_database` 始终来自 `Metadata.current_database`（`metadata.rs:2090` 起 `Metadata::catalog`），而不是当前查询标签实际连接/切换到的数据库。
- `switch_tab_database` 切换后虽然调用了 `apply_current_database` 和 `refresh_metadata`，但旧编辑器实例的 Catalog 不会被替换。
- `environment_for`（`engine.rs:1411`）在没有 `active_database` 时用空字符串请求对象；而 `table_matches_database`（`engine.rs:57`）对 `database = Some("db")` 的表要求请求名精确相等，结果匹配不到任何表，补全为空。

---

## 3. P0-2：语句边界只认 `;`，且状态机只认语句首关键字

### 3.1 代码事实

1. `crates/dbcraft-sql/src/completion/core.rs:1906`：扫描器只在 `';'` 处切分语句（`statement_start = index + 1`）。**换行和 `GO` 都不是语句边界**，T-SQL 的 `GO` 批处理分隔符也不被识别（文档 §1.2 明确 `GO` 是批处理分隔符）。
2. `crates/dbcraft-sql/src/completion/mssql/states.rs:26` `top_level_clause` 取 `first_word(tokens)` 后 `match` 关键字分发：
   - 只有语句第一个词是 `CREATE`/`ALTER`/`SET` 等时，才会进入 MSSQL 专属状态机；
   - `CREATE INDEX ...` 若位于第二个语句、下一行、`GO` 之后、`IF ... BEGIN`、存储过程/触发器 `AS` 后的语句体，`first_word` 是 `SELECT`/`USE`/`GO`/`IF`/`CREATE PROCEDURE` 等，直接走 `_ => None`，回落到旧的 `clause_at`。
3. 旧 `clause_at` 没有 `CREATE INDEX ... ON table` 的专用状态，遇到 `ON` 会返回通用 `"on"` 列子句，`relation_kinds_for_clause("on")` 为空 → 不会给表候选。

### 3.2 本地探针结果（`extract_completion_context(..., MsSql)`）

| 输入 SQL | 得到的 `clause` | 结果 |
| --- | --- | --- |
| `create index ix on ` | `create-index-on` | 有表候选（前提 Catalog 有表） |
| `select 1;\ncreate index ix on ` | `create-index-on` | 正常（因为有 `;`） |
| `select 1\ncreate index ix on ` | `on` | 回落旧逻辑，无表候选 |
| `use app\nGO\ncreate index ix on ` | `on` | 回落旧逻辑，无表候选 |
| `-- comment\ncreate index ix on ` | `create-index-on` | 正常（注释被掩码成空格） |

结论：只要用户不是在全新空标签中单独输入这一句，而是写在已有 SQL 下方（省略分号）或用 `GO` 分批，`ON ` 后的表补全就会失效。这正是「时好时坏/总是不到位」的常见触发方式。

### 3.3 同类的上下文边界问题

- `MERGE ... USING <source>`、`DELETE alias FROM ...`、`UPDATE alias SET ...` 等语句中的对象位置，如果状态机没有覆盖或被旧逻辑抢先，也会落到通用 `on`/`from` 分支。
- `IF ... BEGIN ... END`、`CREATE PROCEDURE ... AS BEGIN ...`、触发器 `AS` 后面的语句体，只有「首条语句恰好是 SELECT/WITH」时才能沿用旧的查询扫描逻辑；`CREATE INDEX`、`MERGE`、`ALTER INDEX` 等工具型语句在过程体里补全不完整。

---

## 4. P1-1：`sqlparser`（sqlparse）只是完整 SQL 分析器，不适合作为输入中的主路径

### 4.1 当前用法

- `crates/dbcraft-sql/src/completion/analysis.rs:105` `analyze_statement` 用 `sqlparser` 对整条语句做严格解析；解析失败直接 `return cache_put(key, None)`（`analysis.rs:114-117`），并把 `None` 缓存进 80 条 LRU。
- `core.rs:2890` 用它的结果填充 `context.tables`；失败时回落到正则 `parse_tables`（`core.rs:1942`）。
- `extract_virtual_tables`（`core.rs:1356`）只用它拿 CTE 输出列，失败时同样回落到正则。

### 4.2 实测行为

本地探针（`analyze_statement(sql, Some(Dialect::MsSql))`）：

| SQL | sqlparser 结果 | 说明 |
| --- | --- | --- |
| `SELECT * FROM dbo.users WHERE ` | `None` | 输入未完成就失败，补全列/条件时必然走正则回退 |
| `CREATE INDEX ix ON dbo.users (name)` | 解析成功，表 `dbo.users` | 完整语法时可用 |
| `CREATE INDEX ix ON dbo.users (name) WITH (ONLINE = ON)` | `None` | 本仓库 PRD 重点语法（`WITH (...)` 索引选项）无法解析，直接回落 |
| `MERGE INTO dbo.users USING ... WHEN MATCHED THEN UPDATE ...`（完整） | 成功，表 `dbo.users` + `dbo.orders` | 完整时可用 |
| `MERGE ... ON `（输入中） | `None`，正则只得到 `dbo.users`，**丢失 `USING` 后的 `dbo.orders`** | 正在写 `ON` 条件时，源表列/别名丢失 |
| `SELECT * FROM dbo.users OPTION (RECOMPILE)` | 成功，但别名被识别成 **`OPTION`** | T-SQL `OPTION (...)` 被当成表别名，污染别名/列解析 |
| `DELETE u FROM dbo.users u JOIN dbo.orders o ON ...`（完整） | 成功，表与别名正确 | 输入中 `ON ` 时回落正则 |

### 4.3 正则回退的覆盖缺口

`core.rs:1931` `RELATION_RE` 只匹配 `FROM|JOIN|UPDATE|INTO`，`RELATION_STOP_RE` 也不含 `USING`、`WHEN`、`MERGE`、`APPLY`、`PIVOT` 等：

- `MERGE ... USING <源表>` 的源表在输入中丢失；
- `DELETE alias FROM ...`、`UPDATE alias FROM ...` 别名定位弱；
- `FROM t WITH (NOLOCK)`、`OPTION (...)` 等 T-SQL 特有片段会干扰表/别名切分（`OPTION` 已实测被 sqlparser 误当别名）；
- 子查询/CTE/派生表在 sqlparser 失败时只靠正则 CTE 提取，输出列依赖 `select_list_columns` 的正则能力，复杂投影容易漏列。

### 4.4 对「`on ` 后没有表」的关系

需要区分：`create-index-on` 的表候选来自 Catalog 的 `groups.objects`，不是 `context.tables`，所以 **sqlparser 失败本身不是 `ON ` 后无表的直接原因**；但：
- 它让 `context.tables` 在大量输入中的语句里为空或错误，进而影响 `ON`/`WHERE`/`SET` 的列、别名补全；
- 对 `CREATE INDEX ... WITH (...)`、`OPTION (...)`、`MERGE USING` 等本 PRD 覆盖的语法解析失败，使补全要么退化到正则、要么在 `pick_for_clause` 阶段被过滤；
- 每次输入都是新的 SQL 字符串，缓存命中率低，对长脚本还要承担一次失败的完整解析开销，增加补全延迟。

---

## 5. P1-2：补全架构与触发链路的脆弱点

### 5.1 三层解析器并存、靠 `clause` 字符串耦合

`extract_completion_context`（`core.rs:2808` 起）当前的判定顺序：

1. `DBCC` 正则上下文；
2. MSSQL 专属状态机（本轮新增，`mssql/states.rs`）；
3. 旧的 `mssql_hint_clause`；
4. 旧的通用 `ddl_clause`；
5. 旧的 `clause_at` + 末尾 `WITH` 补丁。

问题：
- 新状态机返回 `None` 时立刻落到旧逻辑，而旧逻辑语义与新 PRD 不一致（例如 `ON` 总是被当列子句、`WITH`/`OPTION` 上下文只处理部分位置）；
- 候选生成分散在 `completion_candidates_for_context`（关键字/静态列表）、`complete_with_provider`（对象/列）、`pick_for_clause`（过滤）三处，并且 `pick_for_clause` 对关系子句按 `context_kinds` 过滤；新增混合上下文（例如关键字 + 表）需要逐处特判，漏一个位置就表现为「该有的没有」；
- `mssql_candidates` 在 `core.rs:433` 对所有方言无条件先查询，虽然当前 clause 名唯一，但耦合方式让后续方言扩展容易互相影响。

### 5.2 自动触发条件仍依赖白名单/关键字表

- `should_open_completion_on_input`（`core.rs:3640` 起）在空格触发时依次检查：
  - `clause_expects_keyword_after_identifier` 的硬编码子句表；
  - `opens_on_open_paren` / `opens_on_equals` / `opens_on_comma`（MSSQL 新增）；
  - `opens_on_space`（`mssql/states.rs` 里 `clause.starts_with("mssql-")` 或显式子句列表）；
  - `should_auto_trigger_completion_for`（`core.rs:3601`）：要求空格前的最后一个词在方言关键字表中。
- 这意味着：
  - 新状态如果命名不以 `mssql-` 开头、又漏写进列表，空格后不会自动弹窗；
  - 旧子句（`create-index-on`、`create-table-name`、`order by` 等）是否触发取决于 `ON`/`ORDER` 等是否在关键字表里、以及是否被列入 `clause_expects...`，很容易出现「同样是空格，有的位置弹有的不弹」；
  - 引号/字符串内部（例如 `USE HINT ('...')`、`LABEL = '...'`、`N'...'`）被 `in_literal` 直接拦截，用户输入到字符串里就没有补全（目前只能在输入左括号后、引号前给出带引号候选）。

### 5.3 弹窗生命周期（`vendor/egui-pop-editors`）

- `assist_ui.rs:246-253`：只有当前字符在 `trigger_characters` 里才重新发 `Complete` 请求；`sql_assist.rs:111` 把 A-Z/a-z/0-9、`_`、`$`、`.`、`,`、空格、`(` 全部加入触发字符，因此在本项目的 `SqlAssist` 下每个字符输入都会发起请求（`else if word && while_typing && !popup` 分支基本不会命中 `SqlAssist`）。
- 但 `poll` 会用 `version`/`head` 丢弃过期异步回复；空结果会直接关闭弹窗（`items.is_empty()`）。如果某次请求因为 Catalog 为空或语句边界失败返回空，用户继续输入但上下文仍未修复时就会持续没有候选；快速输入时请求被取消也会表现为「偶尔弹、经常不弹」。

### 5.4 字符串字面量限制

- `extract_completion_context` 中 `in_literal` 为真时，`engine.complete_with_config` 直接返回空列表（`engine.rs` `complete_with_config` 开头检查），`should_open_completion_on_input` 也会在 `in_literal` 时返回 false。因此 `USE HINT ('FORCE...')`、`LABEL = '...'`、`STOPAT = '...'` 等进入引号后的提示需要专门的白名单或上下文例外，否则永远没有候选。

---

## 6. P2：为什么自动化测试没有暴露这些问题

1. 本轮新增测试 `crates/dbcraft-sql/tests/mssql_syntax_completion.rs`（13 个）以及原有 `completion_reference.rs`（33 个）都是：
   - 直接构造 `Catalog { tables, views, routines, databases, active_database, active_schema }`，**不经过** `Metadata::catalog()`、`make_editor`、`SqlAssist`、异步对象树刷新；
   - SQL 全部是单条语句、以 `CREATE ...`/`SELECT ...` 开头，**没有**多语句换行、`GO`、`BEGIN` 包裹、过程/触发器体内的补全；
   - 在 MSSQL 单测中，`create index ix on `（带 Catalog）确实返回 `dbo.users` 等表，且 `should_open_completion_on_input` 返回 `true`（本地探针已验证），所以单测全绿。
2. 没有 App 级集成测试验证：
   - 创建查询标签后对象树元数据才返回时，补全能否拿到表/列；
   - 刷新元数据、切换数据库、展开表加载列后，已打开标签的补全是否更新；
   - 右键表/数据库（`database_override`）创建查询时，补全的 `active_database` 是否与查询会话一致。
3. 没有针对 SQL 输入过程的上下文回归测试矩阵（换行/`GO`/无分号/小写/注释/字符串字面量/嵌套 `()`）。
4. 对 `sqlparser` 失败路径没有断言（只测了少数完整 SQL 的 AST 结果），也没有对 `OPTION` 被误识别为别名的回归测试。

---

## 7. 复现与验证记录

本地运行方式：在 `crates/dbcraft-sql` 添加临时探针测试（已删除），调用公开 API：

```text
探针 1：带完整 Catalog 的 CompletionEngine(MsSql)
  sql = "create index ix on "
  context.clause = "create-index-on"
  should_open_completion_on_input = true
  items = ["dbo.users", "dbo", "INFORMATION_SCHEMA", "sys", "app"]

探针 2：数据库为空/旧 Catalog 时
  sql = "create index ix on "
  items = []  -> 弹窗不显示（真实 App 中 Catalog 快照不更新时即此状态）

探针 3：语句边界
  "create index ix on "                      -> clause "create-index-on"
  "select 1;\ncreate index ix on "           -> clause "create-index-on"
  "select 1\ncreate index ix on "            -> clause "on"          （回落旧逻辑，无表）
  "use app\nGO\ncreate index ix on "         -> clause "on"          （回落旧逻辑，无表）

探针 4：sqlparser 分析
  "SELECT * FROM dbo.users WHERE "           -> None
  "CREATE INDEX ix ON dbo.users (name) WITH (ONLINE = ON)" -> None
  "SELECT * FROM dbo.users OPTION (RECOMPILE)" -> 表 dbo.users，别名 "OPTION"（误识别）
  "MERGE INTO dbo.users USING dbo.orders ON " -> 仅 dbo.users（源表 dbo.orders 丢失）
```

结论：`create index ix on ` 的候选逻辑在「Catalog 正确 + 单条语句」条件下是工作的，但真实 App 中 **Catalog 快照不刷新/未对齐** 与 **语句边界识别失败** 是导致用户侧「没有任何提示」的两个主要现实原因；`sqlparser` 解析失败与正则回退缺口则是列/别名/条件补全长期「不到位」的系统性原因。

---

## 8. 建议修复方向（供后续迭代）

1. **补全 Catalog 改成实时数据源，而不是编辑器创建时的拷贝**：
   - `SqlAssist` 内的 Catalog 用 `Arc<RwLock<Catalog>>`（或 `Arc<dyn CatalogSource>`）持有，由 App 在 `metadata` 任何变更点（`TreeJobOutcome::Metadata`、`TableExtras`、`refresh_metadata*`、`apply_current_database`、`merge_database_objects`）推送更新，而不是只重建编辑器；
   - `rebuild_all_editors` 只作为兜底。
2. **让编辑器 Catalog 与查询标签实际数据库对齐**：
   - `make_editor` 接收查询标签的 `database`/`database_override`，`Catalog.active_database` 取该值；
   - 打开其他库查询、切库时同步加载/切换该库对象；`active_database` 缺失时不要把候选清空，可按「当前所有已加载对象 + 数据库候选」降级并提示。
3. **重做语句边界切分**：
   - 在 `scan_sql` 中把 `GO`（单独成行、大小写不敏感）识别为批处理边界；支持换行后新语句的识别（结合「语句未以操作符/括号结束」的启发式，或至少 `GO` + `;` + `CREATE/ALTER/DROP/...` 等强起始词）；
   - 状态机不再只看 `first_word`，而是支持在 `BEGIN/IF/ELSE/WHILE/TRY/CATCH`、过程/触发器/函数体以及批处理内查找「最近一个未被括号包裹的语句起始关键字」。
4. **把 sqlparser 降级为辅助分析**：
   - 不再依赖「整条 SQL 解析成功」才能拿到表/别名；对输入中的 SQL 优先用 T-SQL 词法级扫描（支持 `USING`、`APPLY`、`PIVOT`、`OUTPUT INTO`、表提示、`OPTION`、`MERGE`、`DELETE alias FROM` 等）；
   - 修正 `sqlparser` 结果：过滤把 `OPTION`/`WITH`/`ON`/`USING` 等保留字误当别名的情况；
   - 缓存解析失败时不要阻塞或拖慢每次补全（可只对较长/已稳定语句尝试 AST）。
5. **状态机与候选/触发集中化**：
   - 每个 MSSQL 状态显式声明 `clause`、候选来源（关键字/静态/表/列）、空格/`(`/`)`/`,`/`=` 是否触发，避免白名单散落三处；
   - 合并旧 `mssql_hint_clause`/`ddl_clause`/`clause_at` 中与 T-SQL 状态机重复且语义冲突的分支，或明确标注仅作为非 MSSQL/最后兜底；
   - 字符串字面量上下文（`USE HINT ('...')` 等）提供 `in_literal` 例外白名单。
6. **补充测试矩阵**：
   - App 级测试：Metadata 异步返回/刷新后编辑器补全 Catalog 是否更新；`database_override` 与切库后 `ON`/`FROM` 候选是否对应正确数据库；
   - 上下文测试：无分号换行、`GO`、多语句、过程/触发器/IF 体内、大小写混合、注释、字符串字面量、嵌套括号；
   - 回归测试：`OPTION (...)`、`WITH (NOLOCK)`、`CREATE INDEX ... WITH (...)`、`MERGE ... ON ` 输入中的表/别名/列。

---

## 9. 相关文件索引

| 路径 | 作用 |
| --- | --- |
| `crates/dbcraft-app/src/app.rs:2394` | `make_editor` 生成一次性 Catalog 快照 |
| `crates/dbcraft-app/src/app.rs:2451` | `rebuild_all_editors`（只在 snippet/设置变更时调用） |
| `crates/dbcraft-app/src/app.rs:5101` | `refresh_metadata_with_system`（更新 metadata，不更新编辑器） |
| `crates/dbcraft-app/src/app.rs:5667` / `5695` | `switch_tab_database` / `apply_current_database` |
| `crates/dbcraft-app/src/app.rs:2509` | `create_tab_with_options`（`database_override` 未同步到 Catalog） |
| `crates/dbcraft-app/src/app/sidebar.rs:528` | `TreeJobOutcome::Metadata` 合并对象树元数据 |
| `crates/dbcraft-app/src/sql_assist.rs:84` | `SqlAssist` 构造，持有 `CompletionEngine` |
| `crates/dbcraft-sql/src/completion/core.rs:1906` | 语句边界仅识别 `;` |
| `crates/dbcraft-sql/src/completion/core.rs:1942` | 正则 `parse_tables`（回退表提取） |
| `crates/dbcraft-sql/src/completion/core.rs:2808` | `extract_completion_context` 的上下文/子句判定顺序 |
| `crates/dbcraft-sql/src/completion/mssql/states.rs:26` | MSSQL 顶层状态机（按首关键字分发） |
| `crates/dbcraft-sql/src/completion/analysis.rs:105` | `sqlparser` 分析入口与失败缓存 |
| `crates/dbcraft-sql/src/completion/engine.rs:1411` / `1478` | `environment_for` / `base_groups`（对象与 schema 候选来源） |
| `vendor/egui-pop-editors/src/assist_ui.rs:218` | 输入触发补全逻辑（弹窗打开时字母不重新请求） |


---

## 10. 本次已落地的修复（2026-12-17）

对应上面的 P0/P1 根因，本次提交做了以下改动：

1. **补全 Catalog 实时化（解决 P0-1）**
   - `crates/dbcraft-app/src/sql_assist.rs` 新增 `SharedCatalog`（`Arc<RwLock<Catalog>>` + revision）；`SqlAssist` 持有共享句柄，在 `complete`/`hover` 前按 revision 自动 `engine.set_catalog(...)`，不需要重建编辑器。
   - `crates/dbcraft-app/src/app.rs`：`QueryTab` 新增 `completion_database` 与 `completion_catalog`；`make_editor` 创建并返回 `SharedCatalog`；新增 `completion_catalog_for` 与 `sync_completion_catalogs`。
   - 以下路径都会调用 `sync_completion_catalogs()` 或通过新的共享句柄读取最新元数据：
     - `sidebar.rs` 的 `TreeJobOutcome::Metadata`（对象树/懒加载数据库对象/刷新结果合并后）；
     - `sidebar.rs` 的 `TreeJobOutcome::TableExtras`（展开表加载索引/外键等之后）；
     - `sidebar.rs::set_tree_current_database`（对象树切换当前库）；
     - `app.rs::refresh_metadata_with_system`（顶部刷新/连接配置重载）；
     - `app.rs::apply_current_database` / `switch_tab_database`（查询标签切换数据库）；
     - `app.rs::create_tab_with_options` 在 `database_override` 指向的数据库尚无对象时同步加载该库对象。
2. **数据库对齐（解决 P0-3）**
   - `QueryTab.completion_database` 记录数据库覆盖值，`make_editor`/`completion_catalog_for` 用其覆盖 `Catalog.active_database`；`active_database` 缺失时回退到连接配置的 database 或 `Catalog.databases` 的第一个库，避免对象候选因空字符串请求而全部丢失。
   - `switch_tab_database` 同步更新当前标签的 `completion_database`。
   - `CompletionConfig` 新增 `database_override`，`sql_assist.rs::script_database_at` 解析光标前脚本里最后一个 `USE <db>`（支持 `;`、`GO`、换行分隔，以及 `[db]`/`` `db` ``/`"db"` 引用），使脚本内 `USE app GO create index ix on ` 使用 `app` 库的表做补全，而不是连接默认库。
3. **语句边界（解决 P0-2）**
   - `core.rs::scan_sql` 增加 `refine_statement_bounds`：在掩码文本上识别单独成行的 `GO`（支持 `GO 2` 形式的计数）以及行首强语句关键字（`CREATE/ALTER/DROP/TRUNCATE/MERGE/...`），并用上一行结尾字符/连接词（`, ( = UNION INTO AS WITH` 等）作为续行保护，避免拆断多行语句。
   - 覆盖场景：无分号换行、`GO` 分批、过程/触发器/`BEGIN` 体内新起行的 `CREATE INDEX ... ON`，均能恢复 `create-index-on` 上下文并弹出表候选。
4. **sqlparser 回退与别名清洗（缓解 P1-1）**
   - `analysis.rs` 对 sqlparser 给出的表别名过滤 SQL 保留/子句词（修复 `OPTION (RECOMPILE)` 被识别为表别名的问题）。
   - `core.rs::parse_tables` 的 `RELATION_RE` 增加 `USING`，`RELATION_STOP_RE` 增加 `USING/WITH/WHEN/INCLUDE/PIVOT/UNPIVOT/TABLESAMPLE` 等，输入中的 `MERGE ... USING ... ON` 不再丢失源表，`FROM t WITH (NOLOCK) WHERE` 也能正确提取表且不污染别名；`RESERVED_KEYWORDS` 增补 `OPTION/OUTPUT/APPLY/PIVOT/UNPIVOT/FOR/INCLUDE` 等。
5. **新增回归测试**
   - `crates/dbcraft-sql/tests/mssql_syntax_completion.rs` 增加：
     - `mssql_scripts_without_semicolons_and_go_batches_keep_context`（换行/`GO`/过程体/多行 UPDATE/GO 后 SELECT）；
     - `mssql_table_fallback_survives_incomplete_sql_and_aliases`（`WITH (NOLOCK) WHERE`、`MERGE USING` 输入中、`OPTION` 别名清洗、列补全）。
   - `crates/dbcraft-app/src/sql_assist.rs` 增加 `live_catalog_updates_reach_existing_editor`，验证 `SharedCatalog.replace` 后已存在编辑器无需重建即可拿到新表候选；
   - 增加 `script_use_database_drives_completion_after_go`，验证脚本 `USE app` + `GO` 后的 `create index ix on ` 能拿到 `app` 库的表。

仍未做（后续可继续）：
- `in_literal` 下的 `USE HINT ('...')`/`LABEL = '...'` 等字符串内提示例外；
- 更完整的嵌套语句/控制流体专用状态（如 `IF ... BEGIN` 内非行首的 DDL 语句）；
- 把状态机与旧 `clause_at`/`ddl_clause` 彻底合并，减少双路径。


---

## 11. 补充：`create index ix on [dbo].[aaa_rename](id)` 字段无提示的根因（2026-12-17）

### 11.1 结论：不是 sqlparser 的问题

该场景的表/列表候选链路上，sqlparser 不是直接原因：
- `context.tables` 对 `CREATE INDEX` 字段补全原本来自 `index_target_table` 正则（而非 sqlparser AST）；`INCLUDE (` 场景实测正则能正确拿到 `[dbo].[aaa_rename]` 并补出列，说明表名/列数据本身没有丢。
- 真正失败的是 **方括号标识符在掩码与 MSSQL 词法层被拆碎**：
  1. `core.rs::scan_sql` 在 Normal 态遇到 `[` 时调用 `blank_char` 把 `[` 替换成空格，但保留内容与 `]`，掩码结果类似 ` dbo]. aaa_rename](...`。
  2. `completion/mssql.rs::tokenize` 当时只把字母/数字/`_@#$` 当 Word，`]` 被拆成 `Tok::Other(']')`；`[dbo].[aaa_rename]` 变成 `Word("DBO") + Other(']') + Dot + Word("AAA_RENAME") + Other(']')`。
  3. `skip_identifier` 期望 `Word (Dot Word)*`，走到 `]` 就停止，因此：
     - `create_index_clause` 无法把目标识别为 `ON <table>`，`index_tail_clause` 无法认出后面的 `(` 列列表，`mssql_clause` 返回 `None`；
     - `(` 内的 `base_owner` 无法匹配 `skip_identifier(on_pos + 1) == open`，paren owner 不是 `IndexColumns`；
     - 最终回落到旧的 `ddl_clause`，返回 `create-index-column-list` / `create-index-columns`，而这两个 clause 不在 engine 的列子句列表中，列候选为空。
  4. `INCLUDE (` 之所以碰巧能出列，是因为它的 owner 只依赖前面的 `INCLUDE` 关键字和语句类型，不依赖目标表 token 链，且 `index_target_table` 正则直接在原 SQL 上工作。

### 11.2 已落地的修复：自研 T-SQL 词法 + 容错 AST 解析器

新增 `crates/dbcraft-sql/src/tsql.rs`（crate 根重新导出 `lex_tsql`、`analyze_tsql_statement`、`TsqlAnalysis` 等）：

- **词法（`lex_tsql`）**：按 T-SQL 词法处理 `[...]`（含 `]]` 转义与空格）、`"..."`、`` `...` `` 引号标识符、`N'...'` / `'...'`（`''` 转义）、嵌套 `/* */`、`--` 注释、`@变量`、`#临时表`、数字/十六进制/小数、运算符与分号；引号标识符保持为单个 `QuotedIdentifier` token，不会被当成关键字。
- **容错 AST 分析（`analyze_statement`）**：不要求语句完整，逐 token 收集：
  - 表引用、别名与角色：`FROM`、逗号列表、`JOIN`、`CROSS/OUTER APPLY`、`UPDATE`、`DELETE`、`INSERT/MERGE INTO`、`MERGE USING`、`CREATE/ALTER INDEX/DROP/TRUNCATE` 目标、`CREATE STATISTICS` 目标；
  - `WITH (...)` 表提示、`TABLESAMPLE`、`FOR SYSTEM_TIME`；
  - CTE 定义及声明列/投影推导列（`WITH x(id,name) AS (...)`）；
  - 派生表 `(SELECT ...) AS alias [ (cols) ]` 的列；
  - 正确跳过 `OPTION (...)`（不再被当成表别名）、字符串/注释内的伪关键字。
- **接入方式**：
  - `completion/analysis.rs::analyze_statement` 对 MSSQL 改走 `tsql::analyze_statement`（sqlparser 仅保留给 MySQL/SQLite）；
  - `completion/core.rs::extract_virtual_tables` 对 MSSQL 使用自研解析器的 CTE/派生表结果；
  - `scan_sql` 保留引号起始符，`completion/mssql.rs::tokenize` 把 `[...]` / `"..."` / `` `...` `` 作为单个 token（带引号，避免 `[ON]` 被当关键字）；
  - 索引列/INCLUDE 列的基础候选中移除函数/关键字噪音，只保留引擎返回的列。
- **新增测试**：
  - `mssql_bracketed_identifiers_complete_index_columns`：`[dbo].[aaa_rename] (`、`dbo.[aaa_rename] (`、`[aaa_rename] (`、`(id`、`(id) INCLUDE (`、`ALTER TABLE [dbo].[aaa_rename]`、带别名的 `SELECT ... FROM [dbo].[aaa_rename] u WHERE`；
  - `tsql_parser_extracts_tables_ctes_and_derived_columns`：方括号/转义标识符词法、JOIN + 表提示、`MERGE ... USING`、`CREATE INDEX ... ON ... WITH (ONLINE = ON)`、`OPTION (RECOMPILE)` 别名清洗、CTE / 派生表列推导。

至此，`create index ix on` / `create index ix on [dbo].[xxx] (id)` 这类补全的 SQL 词法、语句边界、Catalog 刷新与列候选链路均已覆盖。

---

## 12. 补充：`WHERE addtime` 与 `WITH (NOLOCK, INDEX = ...)` 补全（2026-12-17）

### 12.1 `WHERE addtime` / 条件表达式补全

- 引擎本身在 `SELECT * FROM [dbo].[aaa_rename] WHERE addtime`、带 `WITH (NOLOCK)`、多行 SQL、`GO` 分批等其他语句之后都能正确给出 `addtime`；问题集中在两个边界：
  1. `WHERE/ON/HAVING` 后补全一个完整列名再输入空格时，`should_open_completion_on_input` 原本返回 false（`should_auto_trigger_completion_for` 只认关键字），弹窗被关闭；
  2. 输入 `=` 不在可触发补全的字符集合里，`WHERE addtime=` / `INDEX=` 不会请求补全。
- 修复：
  - `core.rs::should_open_completion_on_input`：`where` / `on` / `having` 子句中空格后也允许打开补全；
  - `mssql/states.rs::opens_on_equals` 允许 `where` / `on` / `having` 在输入 `=` 后打开补全；
  - `sql_assist.rs::trigger_characters` 增加 `=`。

### 12.2 表提示 `WITH (NOLOCK, INDEX = ...)` / `FORCESEEK`

- 根因：
  1. `mssql.rs::table_hint_paren` 之前只看当前项的首个关键字，且 `INDEX` / `FORCESEEK` / `SPATIAL_WINDOW_MAX_CELLS` 直接返回 `mssql-no-suggest`；
  2. `Catalog` 的 `TableInfo` 未携带索引信息，`Metadata::catalog()` 丢弃了 `TableMeta.indexes`；
  3. `load_mssql_database` 懒加载数据库对象时 `include_extras=false`，索引要等展开表后才加载，表提示补全拿不到索引名。
- 修复：
  - `TableInfo` 新增 `IndexInfo { name, columns, included, unique, primary }`；`Metadata::catalog()` 映射索引；`load_mssql_current_ext` 的索引查询不再受 `include_extras` 限制（列/索引随库对象加载即可用）；
  - `CompletionMetadataProvider::load_indexes` 默认空实现，`CatalogProvider` 从 Catalog 表读取索引；
  - `mssql.rs`/`states.rs` 完整处理表提示当前逗号项：
    - `INDEX =` / `INDEX (` / `INDEX (` 多索引列表：提示表上的真实索引名 + `0`（旧写法 `INDEX = 0` 强制表扫描）；
    - `INDEX ` 空格形式：提供 `=`、`(` 与带 `= 索引名` 插入文本的索引候选项，接受后保持 `INDEX = ix` 合法语法；
    - `FORCESEEK (`：提示索引名；嵌套 `FORCESEEK (ix (`：提示表列；
    - `SPATIAL_WINDOW_MAX_CELLS =`：提示常用网格值；
    - `WITH (NOLOCK, ` 后继续提示下一个表提示，`NOLOCK, ind` 等前缀匹配 `INDEX`。
  - `CompletionKind::Index` 渲染为“索引”并带 `(列)` / `INCLUDE (列)` 详情。
- 回归测试：
  - `mssql_where_columns_and_table_hint_index_complete`（`WHERE addtime` 前缀/空格/带表提示/多语句，`with(NOLOCK,index=`/`index=IX_`/`INDEX(`/`FORCESEEK(`/`FORCESEEK (ix (`、逗号后继续提示）；
  - `sql_assist::tests::mssql_where_and_table_hint_index_complete`（App 层 `SqlAssist` + 自动触发字符验证）。

---

## 13. 按 `prd/MSSQL_SYNTAX.md` 全面补齐补全覆盖（2026-12-17）

对照 PRD 第 3～9 节逐项检查状态机与候选表，补齐以下此前缺失或返回错误子句的位置：

### 13.1 查询（PRD 第 3 节）
- `SELECT TOP (n)` / `TOP n PERCENT`：括号/数字/PERCENT 后的列表补全自动打开；
- `ORDER BY` / `OFFSET` / `FETCH`：`ASC/DESC/OFFSET` → `ROW/ROWS` → `FETCH` → `FIRST/NEXT` → `ROW/ROWS` → `ONLY` → `OPTION` 全链路；
- `GROUP BY`：`GROUPING SETS (` / `CUBE (` / `ROLLUP (` 内列补全自动打开，`GROUPING` → `SETS`，`WITH` → `ROLLUP/CUBE`；
- 集合运算：`UNION` → `ALL/SELECT`，`UNION ALL` / `INTERSECT` / `EXCEPT` → `SELECT`；
- `FOR SYSTEM_TIME`：`AS OF` / `FROM` / `BETWEEN` / `CONTAINED IN` / `ALL`，以及 `AS` → `OF`、`CONTAINED` → `IN`；
- `PIVOT (` / `UNPIVOT (`：聚合函数/列，`FOR` 后列，`SUM(` 内列；
- 派生表：`(VALUES (...)) AS t(cols...)` 与 `(SELECT ...) AS d` 的别名进入 `context.tables`，可在 `WHERE` 等子句按别名补列（自研 T-SQL 分析器同步补 `VALUES` 派生列）。

### 13.2 DML（PRD 第 4 节）
- `INSERT/UPDATE/DELETE TOP (...)` 后的目标表补全自动打开；
- `UPDATE ... SET col ` / `SET col = ` / `SET col += ` 空格与 `=` 后保持列/表达式补全；
- `VALUES (` 自动打开 `DEFAULT/NULL`；
- `MERGE`: `WHEN NOT MATCHED THEN INSERT (` 走目标表列补全（`mssql-merge-insert-columns`），列列表闭合后提示 `VALUES/DEFAULT`，`OUTPUT` 子句补 `INSERTED.*/DELETED.*/$action`；
- `BULK INSERT ... WITH (ORDER (` 走目标表列补全。

### 13.3 DDL（PRD 第 5 节）
- 数据库：`ON PRIMARY (` / `LOG ON (` / `MODIFY FILE (` / `ADD LOG FILE (` 的文件参数 `NAME/FILENAME/SIZE/MAXSIZE/FILEGROWTH`；`COLLATE` 常用排序规则；`CATALOG_COLLATION =` / `CONTAINMENT =` 值；
- 表定义：`PRIMARY KEY (`, `UNIQUE (`, `FOREIGN KEY (`, `CHECK (`, `PERIOD FOR SYSTEM_TIME (`, 表级 `INDEX ix (`，`REFERENCES table (`，以及 `CREATE TYPE ... AS TABLE (` 内约束列；新表尚未入 Catalog 时从当前 `CREATE TABLE` 文本解析列名；标量 `REFERENCES table (` 走被引用表列；计算列 `c AS ` / `AS (` 走表达式列 + 函数补全；约束/表级 `WITH (` 走索引选项；
- `ALTER TABLE`：`ALTER COLUMN` / `DROP COLUMN [IF EXISTS]` 补目标表列；`DROP CONSTRAINT [IF EXISTS]` 与 `CHECK/NOCHECK CONSTRAINT` 补约束名 + `ALL`；`SWITCH ... TO` 补目标表；`ENABLE/DISABLE TRIGGER` 补 `ALL` + 触发器名，`TRIGGER ... ON` 补表；`ENABLE CHANGE_DATA_CAPTURE (` 补 `TRACK_COLUMNS_UPDATED`；`REBUILD WITH (` 改走索引选项；
- 索引：`CREATE INDEX ... WHERE` 过滤谓词按列/表达式补全；`ON` / `TEXTIMAGE_ON` / `FILESTREAM_ON` 存储目标；空间索引 `WITH (` 补 `BOUNDING_BOX/GRIDS/CELLS_PER_OBJECT/PADDING`；`ALTER INDEX` / `DROP INDEX` 补索引名（`ALL` / `IF`）；
- 视图/过程/函数/触发器：`CREATE VIEW ... WITH CHECK` → `OPTION`；过程顶层参数（无括号）`@id ` 补数据类型、类型后补 `OUTPUT/OUT/READONLY/VARYING/DEFAULT/WITH/AS/FOR`，函数括号参数同样支持；`ENABLE/DISABLE TRIGGER`、`DROP TRIGGER [IF EXISTS]` 补触发器名；
- 其它对象：`CREATE ROLE` → `AUTHORIZATION`；`CREATE LOGIN` → `WITH/FROM`、`FROM` → `WINDOWS`、`WITH` 选项与逗号续项；`CREATE SYNONYM ... FOR` 补对象；`CREATE TYPE ... FROM type` → `NULL/NOT`；`CREATE DATABASE ... WITH CATALOG_COLLATION =`；分区函数 `AS` → `RANGE` → `LEFT/RIGHT` → `FOR` → `VALUES`，分区方案 `AS PARTITION ...` → `TO` → `(` 文件组；`UPDATE STATISTICS`（表、`(index|ALL)`、`WITH` 选项）；`CREATE ASSEMBLY` → `FROM/WITH`；`UPDATE STATISTICS` 不再被误判为 DML `UPDATE`。

### 13.4 权限 / 事务 / 会话 / 控制流 / 管理（PRD 第 6～9 节）
- `GRANT/DENY/REVOKE`：权限后可跟 `ON/TO/FROM`，`ON` 后可补安全对象类与 `OBJECT::` 对象 / `SCHEMA::` 架构 / `DATABASE::` 数据库；`TO/FROM` 后补常见主体，主体后 `WITH GRANT OPTION` / `CASCADE` / `AS`；
- 事务：`BEGIN TRAN [name]` → `WITH`，`WITH` → `MARK`；`COMMIT TRAN WITH (` → `DELAYED_DURABILITY` → `ON/OFF`；`SAVE TRANSACTION` 保存点名不再产生函数噪音；
- 会话：`SET ` 选项列表、`SET DATEFIRST ` 1–7、`SET @cur = CURSOR` 游标选项与 `FOR SELECT`；
- 游标/控制流：`DECLARE @cur CURSOR [options]` 续项、`FOR` → `SELECT`；`FETCH` → 方向 → `FROM` → `INTO`；`ELSE` / `BEGIN TRY` / `BEGIN CATCH` → 语句起始关键字；`WAITFOR` → `DELAY/TIME`；
- `EXEC`：存储过程名后不再重复刷过程列表（`mssql-exec-params`），`WITH` → `RECOMPILE/RESULT SETS`；
- 管理：`BACKUP/RESTORE ... WITH (` 正确走备份选项（不再误判为表提示），多设备逗号后补 `DISK/TAPE`，设备后补 `WITH`；`SHUTDOWN` → `WITH` → `NOWAIT`；`RECONFIGURE` → `WITH` → `OVERRIDE`；`KILL id` → `WITH` → `STATUSONLY`；`DBCC CHECKDB (` / `RAISERROR (` / `CHECKPOINT` 不再落入通用函数候选；
- 元数据：`Catalog` 新增 `IndexInfo`/`TriggerInfo`/`constraints`；MSSQL 懒加载数据库对象时索引与触发器一并加载并在 `Metadata::catalog()` 映射，供表提示、索引名、约束名、触发器名补全使用。

回归测试集中在 `crates/dbcraft-sql/tests/mssql_syntax_completion.rs` 的
`mssql_query_clause_syntax_follows_prd`、`mssql_dml_and_merge_syntax_follows_prd`、
`mssql_ddl_syntax_phases_follow_prd`、`mssql_security_cursor_and_admin_syntax_follow_prd`。

---

## 14. 补充：JOIN 关键字与 ON 补全（2026-12-17）

此前 `SELECT * FROM users INNER ` 会落入 `from` 子句只提示表/架构，缺少 JOIN 关键字；`INNER JOIN orders ` 也继续提示表而不是 `ON`。

已补齐：

- `INNER ` → `JOIN / LOOP / HASH / MERGE / REMOTE`
- `LEFT | RIGHT | FULL ` → `OUTER / JOIN / LOOP / HASH / MERGE / REMOTE`
- `LEFT | RIGHT | FULL OUTER ` → `JOIN / LOOP / HASH / MERGE / REMOTE`
- `CROSS ` → `JOIN / APPLY`
- 独立 `OUTER ` → `APPLY`
- `INNER LOOP | HASH | MERGE | REMOTE ` → `JOIN`
- `JOIN ` / `INNER JOIN ` 后仍补表；表源（含别名、`WITH (NOLOCK)` 等表提示）完成后，限定 JOIN 自动提示 `ON`，`ON ` 后按连接表补列；
- `CROSS JOIN <table> ` / `APPLY <table> ` 后提示后续 JOIN / WHERE / GROUP BY / ORDER BY / OPTION；
- 仅在实际存在 `FROM/JOIN` 的上下文中触发，避免 `CREATE PARTITION ... AS RANGE LEFT` 等 DDL 被误判。
- 回归测试：`mssql_join_keyword_and_on_completion`。

---

## 15. 第二轮全量扫描：JOIN 同类位置修复汇总（2026-12-17）

对 PRD 第 3～9 节再做一轮边界位置扫描（约 100 个输入位置），继续修复了以下同类问题：

- FROM 表源后：`SELECT * FROM users ` / `... users u ` 不再重复提示表，改为提示 `JOIN/INNER/LEFT/RIGHT/FULL/CROSS/OUTER/WHERE/GROUP BY/ORDER BY/...`；`FROM users WITH ` 提示 `(`；`TABLESAMPLE (`、`FOR SYSTEM_TIME CONTAINED IN (`、`PIVOT ... IN (` 不再误弹表/列。
- 查询尾部：`GROUP BY ... HAVING ` 正确进入 `having` 列补全；`SELECT TOP n WITH ` → `TIES`。
- OUTPUT：`OUTPUT INSERTED.` / `OUTPUT DELETED.` 按目标表补列；`OUTPUT col, ` 继续补输出项。
- DML：`INSERT INTO t EXEC ` 进入存储过程补全；`DELETE TOP (n) ` 补表；`MERGE ... WHEN MATCHED AND ` 按条件列/函数补全。
- 数据库/表定义：`CREATE DATABASE ... ON PRIMARY ` / `LOG ON ` → `(`；列约束 `PRIMARY KEY / UNIQUE ` → `CLUSTERED/NONCLUSTERED`；`COLLATE` 排序规则；`MASKED WITH (` → `FUNCTION`；`ENCRYPTED WITH (` 加密选项；`PRIMARY KEY CLUSTERED (` / `UNIQUE CLUSTERED (` / `ALTER TABLE ADD ... CLUSTERED (` 列列表；外键 `ON ` → `DELETE/UPDATE` → `NO ACTION/CASCADE/SET NULL/SET DEFAULT`；`DEFAULT expr FOR ` → 表列。
- ALTER TABLE / INDEX：`SWITCH PARTITION n ` → `TO` → 目标表 → `PARTITION/WITH`；`REBUILD PARTITION = ALL ` → `WITH`；`ENABLE CHANGE_TRACKING` 不再弹无关项；`ALTER INDEX ... ENABLE (` 补列；空间索引 `GRIDS =` 补网格级别；`BULK ... ORDER (col ` 补 `ASC/DESC`。
- 函数/安全/管理：内联表值函数 `RETURNS TABLE AS ` 仅提示 `RETURN`；`DENY ... CASCADE ` → `AS`；`BEGIN DISTRIBUTED TRAN name ` 无噪音；`DBCC CHECKDB (...)` 后补 `WITH`；`WITH ` 类片段在需要括号时提示 `(`。

仍未做（都属于字面量/数字/非法组合而非“该弹不弹”）：
- 纯数字/字符串取值位置（如 `IDENTITY (`、`FILLFACTOR =`、`MAX_DURATION =`、`ON PARTITIONS (`、`TABLESAMPLE (` 的参数）按语法不提供标识符候选；
- `BULK INSERT ... FROM 'file' ` 因字符串在扫描阶段被掩码，无法区分刚输入 `FROM ` 还是已输入文件路径，未额外提示 `WITH`；
- `IF ` / `WHILE ` / `PRINT ` 等控制流表达式目前保留函数/关键字候选，未做列作用域推导。

回归测试：`mssql_edge_positions_avoid_wrong_or_noisy_candidates`（24 个 MSSQL 语法用例全部通过）。

---

## 16. MySQL / MariaDB 补全（参考 prd/MySQL_SYNTAX.md，2026-12-17）

做法与 MSSQL 相同：新增 `crates/dbcraft-sql/src/completion/mysql.rs` 与 `mysql/{states,ddl,dml,admin}.rs`，用独立的 MySQL 词法/状态机覆盖第 1～12 节语法，而不是继续依赖通用 `ddl_clause` 的少量关键字分支。

- 词法：MySQL tokenizer 识别 `#` 行注释、`-- ` 注释、`/* */` / `/*! */` 可执行注释（跳过）、反引号标识符、单/双引号字符串；`/*+ ... */` 优化器提示单独识别并在未闭合时补全提示名（`SET_VAR(` 内补系统变量）。MySQL 回退 `clause_at` / `parse_tables` 使用 `mysql_mask_text` 屏蔽双引号字符串与注释，避免字符串中的关键字被误判。
- 查询：SELECT 修饰词与列/函数；FROM/JOIN 关键字（INNER/CROSS/LEFT/RIGHT/NATURAL/STRAIGHT_JOIN，无 FULL OUTER / APPLY）、表源完成后补 `ON/USING`、`USING (` 补列；索引提示 `USE/IGNORE/FORCE INDEX|KEY [FOR JOIN|ORDER BY|GROUP BY] (...)` 补当前表索引名（`CompletionKind::Index`）；WHERE/GROUP BY/HAVING/ORDER BY/LIMIT/FOR UPDATE/FOR SHARE/OF/NOWAIT/SKIP LOCKED/LOCK IN SHARE MODE；`INTO OUTFILE|DUMPFILE` 与 FIELDS/LINES 选项；UNION/INTERSECT/EXCEPT、CTE/派生表限定名、窗口 `OVER (...)`/WINDOW 定义、`TABLE t`、`VALUES ROW(...)`。
- DML：INSERT/REPLACE 修饰词、目标表、列清单、`VALUES` 元组、行别名、`ON DUPLICATE KEY UPDATE`、`INSERT ... SET/SELECT`；UPDATE 单表/多表 SET 赋值、复合运算符、WHERE/ORDER BY/LIMIT；DELETE 单表/多表 + USING；LOAD DATA/XML 全流程（INFILE、INTO TABLE、CHARACTER SET、FIELDS/COLUMNS、LINES、IGNORE n LINES、ROWS IDENTIFIED BY、列清单、SET）；CALL、HANDLER。
- DDL：CREATE/ALTER/DROP/RENAME/TRUNCATE；CREATE TABLE 列定义/数据类型/列选项、约束与索引、外键引用表与列及 MATCH/ON DELETE/UPDATE、生成列、CHECK、表选项（ENGINE/CHARSET/COLLATE/ROW_FORMAT/ENCRYPTION/...）、`CREATE TABLE ... AS SELECT`、分区选项与分区操作；CREATE INDEX 名称安静、`USING BTREE|HASH ON`、表列/前缀长度/函数索引表达式、索引选项、`ALGORITHM/LOCK`、DROP INDEX；ALTER TABLE ADD/ALTER/CHANGE/MODIFY/DROP/RENAME/ENGINE/ALGORITHM/LOCK/ORDER BY/CONVERT/PARTITION 全部分支及目标表列/索引/约束补全；视图、存储过程/函数（参数、RETURNS、characteristics、复合语句体）、触发器（时机/事件/ON 表/FOR EACH ROW/FOLLOWS/PRECEDES/触发器体及 NEW./OLD. 列）、事件（ON SCHEDULE/AT/EVERY/间隔单位/ON COMPLETION/ENABLE/DISABLE ON REPLICA/DO）、用户/角色/GRANT/REVOKE。
- 会话/权限/管理/存储程序：SET 作用域/变量/NAMES/CHARACTER SET/TRANSACTION 隔离级别/ROLE/PASSWORD/RESOURCE GROUP；START TRANSACTION/COMMIT/ROLLBACK/SAVEPOINT/RELEASE/LOCK TABLES/UNLOCK/XA；SHOW 全部对象与 SHOW CREATE/TABLES/COLUMNS/INDEX/GRANTS/ENGINE 等；DESCRIBE/DESC/EXPLAIN [FORMAT=|ANALYZE|FOR CONNECTION]；ANALYZE/CHECK/CHECKSUM/OPTIMIZE/REPAIR TABLE、FLUSH、KILL、RESET、PURGE；DECLARE 处理器/变量/条件/游标、IF/CASE/LOOP/REPEAT/WHILE/LEAVE/ITERATE/RETURN/SIGNAL/RESIGNAL/GET DIAGNOSTICS/FETCH/OPEN/CLOSE；MariaDB 的 RETURNING/SEQUENCE/CREATE OR REPLACE 等差异按方言开关处理。
- 元数据：MySQL 懒加载数据库对象时同步加载索引/外键/CHECK/触发器（`load_mysql_database`），`Catalog` 中的索引、触发器、约束可用于补全；引擎新增 MySQL 专用分支解析索引目标表、ALTER 目标表、REFERENCES 表、LOAD 目标表、`NEW/OLD` 触发器限定名。
- 自动弹出：`should_open_completion_on_input` 接入 MySQL 的括号/逗号/等号/空格状态（WHERE/ON/HAVING/SET 等号、索引提示括号、表定义/索引列括号、USING 括号、LEFT JOIN 等）。

回归测试：`crates/dbcraft-sql/tests/mysql_syntax_completion.rs`（9 组用例，覆盖 PRD 第 1～12 节语法与边界位置）；原有测试按 PRD 调整了 MySQL 的 `CREATE INDEX idx `（`USING/ON`）、`CREATE VIEW ... AS`（`SELECT/WITH/TABLE/VALUES`）及 `DROP TABLE/VIEW/PROCEDURE`（支持 `IF EXISTS` 同时保留对象提示）预期。

---

## 17. MySQL P0 缺口修复（2026-12-17）

按排查结果先修复 P0 核心查询与表达式缺口，回归测试新增 `mysql_p0_gaps_are_covered`：

- CTE：重写 `with_clause` 顺序解析 `cte_name [(columns)] AS (body) [, ...]`，支持多 CTE、CTE 列清单、`AS (` 后续状态；`WITH cte (col, ...` 括号内保持安静。
- 表达式：新增 `mysql_expression_clause` 在通用 clause 回退前识别：
  - `CAST(expr AS type)` 补 CAST 类型 / `CHAR CHARACTER SET` 字符集；
  - `CONVERT(expr USING charset)` 补字符集、`CONVERT(expr, type)` 补类型；
  - `EXTRACT(unit FROM expr)` 补单位与 `FROM`；
  - `INTERVAL expr unit`（表达式及 `DATE_ADD` 等函数参数内）补单位；
  - `CASE [x] WHEN ... THEN ... ELSE ... END` 补 `WHEN/THEN/ELSE/END`；
  - MySQL/MariaDB 函数表扩充到 PRD 10.2 的聚合/窗口/字符串/日期/数学/条件/JSON/系统/空间函数；SELECT 修饰词增加上下文加权，避免被长函数表挤出 200 条上限。
- 窗口：`ROWS/RANGE` 帧状态拆分为 `BETWEEN`、帧起点、`AND`、帧终点、`EXCLUDE` 与偏移量单位；命名窗口 `WINDOW w AS (...)` 结束后改为查询尾部候选（不再混入集合运算关键字）。
- 锁定读：`FOR [UPDATE|SHARE]` 状态机重写，支持 `OF tbl [, ...]` 列表、`NOWAIT`、`SKIP LOCKED`（`SKIP ` → `LOCKED`），且 `NEXT/PREVIOUS VALUE FOR` 不再误判为锁子句。
- 索引提示：闭合括号后的逗号继续提示下一个 `USE/IGNORE/FORCE` 提示。
- 优化器提示：按最近提示函数名区分参数类型，表参数（`NO_MERGE`/`BKA`/`JOIN_ORDER` 等）补表名；`SET_VAR(var ` 提示 `=`，`SET_VAR` 变量列表补充 `sort_buffer_size`。
- 派生表/表值函数：`LATERAL (SELECT ...) alias` 识别虚拟表列；新增 `JSON_TABLE(... COLUMNS (...)) AS alias` 虚拟表列提取，`jt.` 可补 JSON_TABLE 列名；`JOIN ... USING (...)` 闭合后回到 JOIN 尾部。
- 词法修正：
  - `/*!80000 ... */` 可执行注释按 SQL 内容参与补全与表解析，未闭合时清除字面量状态；
  - `mysql_mask_text` / tokenizer / 行注释检测统一遵循 MySQL `--` 后必须为空白/控制字符；
  - `PROCEDURE ANALYSE (` 不再误判为存储过程参数；
  - `VALUES ROW(...), ROW(` 第二组元组保持值表达式补全。

测试：`mysql_syntax_completion.rs` 共 10 组用例；`dbcraft-sql` 全部测试通过。

---

## 18. MySQL P1 DDL 缺口修复（2026-12-17）

新增回归测试 `mysql_p1_ddl_gaps_are_covered`：

- CREATE TABLE 列定义：列级 `PRIMARY KEY` / `UNIQUE [KEY]` 结束约束后回到列选项（`mysql-column-after-unique`），`CHARACTER SET` 补字符集；`PRIMARY KEY USING` / `INDEX idx USING HASH` 补索引类型与 `(`；`DEFAULT CHARACTER SET =` 补字符集。
- 外键：`FOREIGN KEY (cols) ` 补 `REFERENCES`；`FOREIGN KEY ... REFERENCES tbl (cols)` 后补 `MATCH/ON`；`ON DELETE/UPDATE` 补动作、`SET` → `NULL/DEFAULT`、`NO` → `ACTION`；DELETE 动作完成后补 `ON`（UPDATE），UPDATE 动作完成后安静。
- 分区：新增分区定义状态机（`PARTITION p0 ` 选项、`VALUES` → `LESS THAN/IN`、`LESS` → `THAN`、`THAN` → `MAXVALUE/(`、`ENGINE`/`STORAGE ENGINE`/`COMMENT`/`MAX_ROWS`/`TABLESPACE`、逗号后下一个 `PARTITION`、`ENGINE =` 引擎列表）；`PARTITION BY HASH/RANGE (expr)` 补 CREATE/ALTER 目标表定义列 + 函数；`ALTER TABLE ADD PARTITION (`、`REORGANIZE ... INTO (` 复用分区定义状态；`REORGANIZE PARTITION p0 ` → `INTO`、`EXCHANGE PARTITION p0 ` → `WITH`。
- ALTER TABLE：`ALTER COLUMN name ` → `SET/DROP`；`DROP DEFAULT` 后回 alter 尾部；`DEFAULT COLLATE` 补排序规则；`CONVERT TO CHARACTER SET charset ` → `COLLATE`（不再重复 `TO`），`COLLATE collation ` 后回尾部；`ALGORITHM = INPLACE LOCK = ` 补锁值、`ALGORITHM = INPLACE, ` → `ALGORITHM/LOCK`；`ORDER BY name ASC, ` 继续补列、后续列补 `ASC/DESC`；`ADD [COLUMN] (` 多列定义状态（列名后补数据类型）。
- CREATE INDEX：函数索引表达式内 (`((LOWER(`) 补目标表列 + 函数。
- 视图：新增视图头部解析 `[ALGORITHM] [DEFINER] [SQL SECURITY] VIEW`，`CREATE/ALTER ALGORITHM` 使用 `UNDEFINED/MERGE/TEMPTABLE`，支持头部各阶段后续关键字；`WITH CHECK ` 补 `OPTION`，完整 `WITH [CASCADED|LOCAL] CHECK OPTION` 后安静；完整视图查询回退到 SELECT 子句解析。
- 其他 DDL：`DROP DATABASE ` 同时补 `IF` 与数据库名；`SPATIAL REFERENCE SYSTEM` 的 CREATE/DROP 状态修正；`CREATE/ALTER SERVER ... OPTIONS (` 补服务器选项名；`ALTER TABLESPACE`、`ALTER SERVER`、`ALTER/DROP LOGFILE GROUP` 基础选项状态（新增 `(DATAFILE|UNDOFILE|ENGINE|RENAME TO|WAIT|...`）。

## 19. MySQL P2 存储程序 / HANDLER / 管理语句缺口修复（2026-12-17）

新增回归测试 `mysql_p2_program_admin_gaps_are_covered` 与 `mysql_p2_auto_open_covers_new_states`：

- DECLARE：变量名后补数据类型 + `CURSOR`/`CONDITION`；HANDLER `FOR` 条件列表支持多条件逗号续写、`NOT FOUND` 与 `SQLSTATE`，条件完成后把剩余 token 交给处理语句解析（`... FOR NOT FOUND SELECT ... WHERE ` 恢复列补全）。
- SIGNAL/RESIGNAL：条件名后补 `SET`；`SET` 信息项列表支持逗号续写、`MESSAGE_TEXT ` 补 `=`、`= ` 补表达式。
- GET DIAGNOSTICS：`GET CURRENT/STACKED DIAGNOSTICS CONDITION n ` 等待变量，变量后补 `=`，`= ` 补诊断项列表（`NUMBER/MORE/ROW_COUNT/.../MESSAGE_TEXT/MYSQL_ERRNO/...`），逗号后进入下一个目标变量。
- 存储函数/过程：`RETURN ` 及 `RETURN (` 表达式补全（含 `DETERMINISTIC RETURN`、`BEGIN RETURN`）；`COMMENT '...' ` 后回到 routine/event 属性；程序体内带标签语句（`lbl: LOOP ...`）剥离标签后正常解析分支语句。
- 事件：`ON SCHEDULE AT/STARTS/ENDS ` 补表达式；`COMMENT '...' ` 后回事件尾部；`DO ` 体统一委托存储程序解析（`DO BEGIN IF ... SELECT ... WHERE ` 恢复列补全）。
- HANDLER：`READ ` 补目标表索引名（引擎按 HANDLER 目标表加载索引）；索引名后补读取模式；`= / <= / >= / < / > ` 补 `(`；值列表括号为表达式状态；闭合后 / `FIRST|NEXT|...` 后补 `WHERE/LIMIT`；`WHERE ` 按 HANDLER 目标表补列；`LIMIT ` 安静；`OPEN AS alias`/`CLOSE` 安静。
- EXPLAIN/DESCRIBE：`DESC/DESCRIBE SELECT/INSERT/...` 与 `DESCRIBE FORMAT = ...` 走 EXPLAIN 解析；括号 delegate 给被包裹语句；`EXPLAIN INSERT/REPLACE INTO tbl (` 正确补列；`EXPLAIN FOR CONNECTION id ` 补 `FORMAT`；`FORMAT =` 补格式。
- SET / 系统变量：核心上下文识别 `@@`、`@@session.`、`@@global.`、`@@local.` 与变量片段（`SELECT @@version` 等），生成系统变量候选（补充 version/hostname/port/datadir 等常用变量）；`SET @x := ` 正确进入表达式。
- 事务/锁/管理：`LOCK TABLES tbl [AS] alias ` 补 `READ/WRITE`；`SHOW PROFILE ` 补分析类型/`FOR/LIMIT`；`FLUSH BINARY/ENGINE/ERROR/GENERAL/SLOW/RELAY ` 补 `LOGS`，`FLUSH TABLES ` 补 `WITH`+表名，`WITH READ ` 补 `LOCK`，`FLUSH TABLES users` 补表；`RESET PERSIST/PERSIST_ONLY` 补系统变量，`IF ` 补 `EXISTS`。
- 账号/权限：`REQUIRE SSL/X509/NONE ` 续补 `AND/CIPHER/ISSUER/SUBJECT/...`，`REQUIRE CIPHER 'x' ` 回 require 尾部；`PASSWORD HISTORY`→`DEFAULT/MAX`、`PASSWORD REUSE`→`INTERVAL`、`PASSWORD REQUIRE`→`CURRENT/DEFAULT`（CREATE/ALTER USER）；`GRANT ... AS user WITH ` 补 `ROLE`。

## 20. MySQL P4 元数据依赖补全（2026-12-17）

新增回归测试 `mysql_p4_metadata_dependent_completions`，并把以下元数据接入 `Catalog` / `CompletionMetadataProvider`（provider 默认实现为空，不影响其他方言与自定义 provider）：

- 分区：`TableInfo.partitions` / `TableMeta.partitions`，从 `information_schema.PARTITIONS` 按 `PARTITION_ORDINAL_POSITION` 加载；补全覆盖 `SELECT/INSERT/REPLACE/DELETE/LOAD DATA|XML/ANALYZE TABLE ... PARTITION (...)` 的括号内分区名列表，以及 `ALTER TABLE ... DROP/TRUNCATE/ANALYZE/REORGANIZE/EXCHANGE PARTITION` 的已有分区名（`TRUNCATE/ANALYZE ... PARTITION` 同时保留 `ALL`）。`PARTITION` 目标表通过 `mysql_partition_target_table` 从 ALTER/LOAD/FROM/INTO/UPDATE/TABLE/JOIN 语句解析。`COALESCE ` 补 `PARTITION` 关键字（修复原先把该位置误映射为分区名的状态）。
- 事件：`Catalog.events`（`EventInfo { database, name }`）从 `information_schema.EVENTS` 加载；按当前/活动数据库过滤 `ALTER EVENT`、`DROP [EVENT] [IF EXISTS]`、`SHOW CREATE EVENT` 的已有事件名；`CREATE EVENT` 的新事件名保持安静，`DROP EVENT` 同时保留 `IF`。
- 用户与角色：`Catalog.users` / `Catalog.roles` 从 `mysql.user` 和 `mysql.role_edges` 以 `'user'@'host'` 形式加载。已有账号位补全覆盖 `ALTER USER`、`DROP USER`、`SET PASSWORD FOR`、`SHOW CREATE USER`、`SHOW GRANTS FOR`、`GRANT/REVOKE ... TO/FROM`、`GRANT ... AS`、`RENAME USER` 的旧账号（新账号名保持安静）；已有角色位覆盖 `ALTER/DROP ROLE`、`SET ROLE` / `ALL EXCEPT` 角色列表、`SET DEFAULT ROLE` 角色与 `TO` 用户列表、`SHOW GRANTS ... USING`、`GRANT/REVOKE` 角色列表与 `WITH ROLE` 角色列表。`CREATE USER` / `CREATE ROLE` 仍只提示创建选项/保持安静。
- 表空间/服务器/日志文件组：`Catalog.tablespaces`（`information_schema.INNODB_TABLESPACES` 用户表空间）、`Catalog.servers`（`mysql.servers`）、`Catalog.logfile_groups`（`information_schema.FILES.LOGFILE_GROUP_NAME`）分别用于 `ALTER/DROP TABLESPACE`、`ALTER/DROP SERVER`、`ALTER/DROP LOGFILE GROUP` 的已有对象名；`CREATE ...` 新对象名保持安静。
- 元数据加载：`dbcraft-app` 的 `Metadata` 新增 `events/users/roles/tablespaces/servers/logfile_groups` 字段，`Metadata::catalog()` 映射到 `Catalog`；`merge_database_objects` 按数据库合并事件并更新全局账号/对象列表。所有 P4 可选元数据查询均采用 `if let Ok(...)` 静默降级，权限不足或版本缺少对应系统表不影响主元数据加载与补全。

## 21. P0/P1/P2/P4 复核与补漏（2026-12-17）

再次按 `prd/MySQL_SYNTAX.md` 全量探测补全位置，补齐以下剩余缺口（新增回归测试 `mysql_followup_scope_gaps_are_covered`）：

- P0 查询/表达式：JOIN `ON` 条件完成后回到 JOIN 尾部（`WHERE/JOIN/...`）、条件表达式未完成（含 `IN (SELECT ...) AND`）正确进入列/表达式上下文；`EXISTS (` 进入子查询起始；`LATERAL (` 分支；`ANY/SOME/ALL (` 量化子查询括号；表子查询/表别名后的列别名列表保持安静；`GROUP_CONCAT` 的 `ORDER BY`/`SEPARATOR` 与 `CAST(... AS DECIMAL(` 类型参数状态；优化器提示 `SEMIJOIN`/`SUBQUERY` 策略参数。
- P1 DDL：CREATE/ALTER TABLE 表选项补全（`DATA/INDEX DIRECTORY`、`COMPRESSION`、`TABLESPACE`、`UNION = (tables)`、`STATS_*`、`PACK_KEYS`、`CHECKSUM`、`INSERT_METHOD`、`DELAY_KEY_WRITE`、`ENGINE_ATTRIBUTE`/`SECONDARY_ENGINE_ATTRIBUTE` 等）并完成选项值后的尾部回退；`ALTER ... FIRST` 按语法回表选项尾部（`AFTER` 仍补列名）；表定义内索引属性的 `ENGINE_ATTRIBUTE`；`CREATE TABLESPACE`、`CREATE SERVER FOREIGN DATA WRAPPER`、`CREATE/ALTER LOGFILE GROUP` 的完整选项链；触发器 `FOLLOWS/PRECEDES other` 后直接进入触发器体。
- P2 存储程序/管理：`CREATE/ALTER PROCEDURE/FUNCTION` 分别使用过程/函数特性列表，修复 `LANGUAGE SQL` 后的错误状态、`SQL SECURITY` 起始状态与 `ALTER` 特性列表（不含 `RETURNS`）；`CREATE ROLE IF NOT EXISTS` 状态；`ALTER USER ... ,` 继续补已有用户；`GRANT ... WITH GRANT OPTION` 后不重复自身并补 `AS`；`REVOKE GRANT OPTION FOR` 补权限、`REVOKE ADMIN OPTION FOR` 补角色/`FROM`；`INSERT ... SET` 的 `AS`/`ON DUPLICATE KEY UPDATE`；`INSERT` 行别名列清单与 `REPLACE VALUES` 尾部；`LOAD ... IGNORE n LINES` 后续选项；`DELETE FROM t PARTITION (...)` 尾部；`SET PASSWORD` 值完成后的安静状态；`SHOW ... WHERE` 按 SHOW 对象提供列（TABLES/COLUMNS/INDEX/TABLE STATUS/VARIABLES/TRIGGERS/EVENTS/STATUS/OPEN TABLES/COLLATION/CHARACTER SET），`LIKE/WHERE` 条件完成后不再重复提示；`SHOW BUDGET_SPILL` 关键字；`DROP ... IF EXISTS` 后不再重复提示 `IF`；`COMMIT WORK AND NO CHAIN`/`ROLLBACK TO SAVEPOINT name` 尾部；`DECLARE CURSOR` 的 `INSENSITIVE/SCROLL` 组合状态；`ANALYZE NO_WRITE_TO_BINLOG` 只补 `TABLE`。
- P4 元数据：补充 `CREATE/ALTER TABLE ... TABLESPACE [=] name` 与分区定义 `TABLESPACE [=] name` 的已有表空间补全（仍使用 `Catalog.tablespaces` 与 `mysql-tablespace-option-name`）。

## 22. MySQL 全量语法复核第二轮（2026-12-18）

针对 `SELECT * FROM table alias ` 等表源位置重新核对 `prd/MySQL_SYNTAX.md`，补齐并回归测试以下问题（新增 `mysql_partition_alias_and_full_syntax_audit_fixes_are_covered`）：

- 表源尾部：`mysql-from-after-source` 现在在 `FROM table [alias] ` 提供 `PARTITION`、`USE INDEX`、`IGNORE INDEX`、`FORCE INDEX`（此前只有 JOIN/WHERE 尾部，导致 `SELECT * FROM gp_test p ` 看不到 `PARTITION`）；`PARTITION ` 进入 `(` 状态（`mysql-partition-open`），支持 `table PARTITION (...)` 与 `table alias PARTITION (...)` 两种位置；`UPDATE table ` 同样补 `PARTITION`/索引提示并接受 `PARTITION (...)`；`DELETE FROM table [alias] ` 与 `DELETE ... USING table JOIN ...` 修正 alias/`USING`/join condition 状态。
- 查询与表达式：`GROUP ` / `ORDER ` 在表源后补 `BY`；`IN `、`NOT IN `、`EXISTS `、`NOT EXISTS ` 进入 `(` 状态（同时避免误伤 `DROP ... IF EXISTS`、`CREATE ... IF NOT EXISTS`、`LOCK IN`）；`SELECT expr AS ` 安静；`PROCEDURE ANALYSE` 的 `ANALYSE`、`(`、闭合后尾部状态；`SHOW WARNINGS/ERRORS ` 补 `LIMIT`。
- DML/DDL/管理：`INSERT/REPLACE ... PARTITION (p0) ` 在分区列表后回到列清单/`VALUES`/`SET`/`SELECT` 候选，`PARTITION (p0) (` 正确按列清单补列（扩展 `INSERT_COLUMN_RE` 并修复 paren owner）；`INSERT ... SELECT ... ON DUPLICATE KEY UPDATE` 进入赋值列/表达式状态；列定义/索引定义中 `COMMENT '...'`、`ENGINE_ATTRIBUTE = '...'` 完成后回到列/索引选项；`CREATE EVENT ... AT/STARTS/ENDS '...' ` 回到事件尾部；`ANALYZE/CHECK 等 TABLE ... PARTITION (...)` 完成后回维护尾部而非重新提示 `(`；`ALTER TABLE ... DROP/TRUNCATE/REORGANIZE ... PARTITION p0, ` 继续补分区名；`DROP TABLESPACE/LOGFILE GROUP IF EXISTS ` 支持已有对象名；`HANDLER ` 补表名；`CREATE USER ... IDENTIFIED WITH ` 补常用认证插件；`SUBPARTITION [BY]` 只补 `BY` / `HASH|KEY|LINEAR`。
- 系统变量取值：`SET autocommit =` 等布尔变量补 `ON/OFF/0/1/DEFAULT`，`sql_mode` 补常用模式枚举，`transaction_isolation`、`binlog_format`、`gtid_mode` 补枚举值，`default_storage_engine` 补引擎列表；`SET @user_var =` 仍保持表达式补全。
- 测试：`cargo test -p dbcraft-sql`（lib 14 + completion_reference 33 + mssql 24 + mysql 16）、`cargo test -p dbcraft-app --bin dbcraft`（147 passed, 4 ignored）全部通过。

## 23. MySQL 语法扫描第三轮（2026-12-18）

再次按 `prd/MySQL_SYNTAX.md` 扫描补全覆盖，补齐以下剩余细节并加入回归断言：

- 存储程序体：`routine_body_clause` 在 `DECLARE`、`BEGIN`、`SELECT` 等语句起始词出现后直接交给程序/查询解析，修复 `BEGIN DECLARE a, ` 被误判回 routine 特性列表的问题；`DECLARE a, b ` 正确进入数据类型。
- 索引/表空间：`UNIQUE KEY ... (id) USING BTREE `、`KEY_BLOCK_SIZE = 8 ` 等索引选项值完成后回到索引选项；`ALTER TABLESPACE ... DROP/ADD DATAFILE 'f' ` 完成后安静。
- 权限对象：`GRANT/REVOKE ... ON FUNCTION db.`、`ON PROCEDURE db.` 支持限定名后的例程补全。
- 查询：`SELECT EXTRACT(YEAR FROM NOW()) ` 等完整表达式不再被通用扫描器按函数括号内的 FROM 误判为 FROM 表补全；`WHERE ... COLLATE ` 补排序规则；`SELECT ... INTO ` 候选增加 `@`（用户变量）；`UNION/INTERSECT/EXCEPT ALL|DISTINCT ` 后不再重复提示 ALL/DISTINCT。
- 事件/实例：`CREATE EVENT ... AT/STARTS ... + ` 补 `INTERVAL`，`+ INTERVAL ` 进入表达式/数量位置；新增 `ALTER INSTANCE ENABLE` 对称支持（`ENABLE INNODB REDO_LOG`）。
- 管理/账号：`SET RESOURCE GROUP group ` 只提示 `FOR`，`FOR ` 后等待线程 ID；`ALTER USER ... PASSWORD EXPIRE INTERVAL ` 后安静，不再回退到账号选项列表。
