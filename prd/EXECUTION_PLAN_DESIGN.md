# DBCraft Rust — SQL 执行计划对齐设计（参考 `D:\Code\dbcraft`，修复多 SQL 只出一个计划）

| 项目 | 内容 |
|---|---|
| 文档状态 | 设计定稿，按本文生成测试并实现 |
| 参考实现 | `D:\Code\dbcraft`：`prd/EXECUTION_PLAN_DESIGN.md`、`src/renderer/src/components/ExplainPlanView.tsx`、`ExplainPlanGraph.tsx`、`PlanCompareView.tsx`、`src/renderer/src/utils/explain-plan.ts`、`plan-layout.ts`、`plan-svg.ts`、`src/main/services/ConnectionManager.ts`、`MssqlSession.ts`、`MysqlSession.ts`、`SqliteSession.ts` |
| 当前实现 | `D:\Code\dbcraft-rust`：`crates/dbcraft-app/src/plan_view.rs`、`crates/dbcraft-app/src/app.rs`、`crates/dbcraft-core/src/{mssql,mysql,sqlite,session}.rs`、`crates/dbcraft-sql/src/split.rs` |
| 创建日期 | 2026-12-19 |
| 关联入口 | `prd/QUERY_RESULT_STYLE_REFERENCE.md`、`prd/UI_ALIGNMENT_DIFFERENCES.md` §2.2 / §3.1、`docs/ARCHITECTURE.md`、`docs/PROGRESS.md` 第 83/97/98/106/107 条 |
| 读者 | 产品、研发、测试 |

> 本文只覆盖**执行计划**部分：入口、取 SQL 规则、多语句结果展示、计划块、视图切换、错误与回归测试。结果网格（非计划）交互见 `prd/GRID_FEATURE_PORT_PLAN.md`。

---

## 0. 一句话方案

沿用参考项目的「在**编辑器入口**触发、在**当前标签结果区**内用『结果 / 执行计划』切换、图形 / 树 / 原始 / 表格四视图、按语句纵向堆叠计划块」方案；同时修复参考项目的已知缺陷：**两条 T-SQL 语句没有分号 / `GO` 时只出现一个计划块**。修复方式不是猜 T-SQL 分句，而是利用 Showplan XML 中真实的顶层 `StmtSimple` 边界，把一个批处理返回的多条计划拆成多个独立计划块；`EXEC 存储过程` 内部的嵌套语句仍作为一个计划块展示。

---

## 1. 背景、目标与参考项目已知缺陷

### 1.1 用户问题

写出一条 SQL 后，用户需要回答：

- 这条 SQL 走全表扫描还是索引？
- 优化器估算多少行、代价多大、有没有隐式转换 / 统计信息缺失？
- 多表 JOIN 的执行顺序是什么，哪一步最贵？
- 改索引或改写 SQL 后，计划有没有变好？
- 脚本中有多条 SQL 时，**每条语句**分别生成什么计划？

参考项目的设计见 `D:\Code\dbcraft\prd\EXECUTION_PLAN_DESIGN.md`，核心原则：

| 原则 | 说明 |
|---|---|
| 默认不执行 | 估计计划只编译、不执行用户 SQL；实际计划是显式的高级选项，执行前二次确认 |
| 沿用标签会话 | 计划请求复用当前标签已经打开的会话，不新建标签 / 物理连接 |
| 方言 SQL 留在数据层 | 渲染层只传 SQL 与模式；`SHOWPLAN_XML` / `EXPLAIN` 方言 SQL 由会话实现生成 |
| 不写历史 / 不记 SQL 日志 | 执行计划不进入查询历史；日志只记录方言、模式、耗时、条数 |
| 不制造假结果 | 权限不足、语句不支持、会话失效都明确报错，不显示空树或推测计划 |
| 原始数据可追溯 | 保留原始 XML / JSON / 文本；解析失败仍可查看原文 |
| 多条语句全部处理 | 按语句顺序逐条分析、纵向堆叠；单条失败不阻塞后续语句 |

### 1.2 参考项目已知缺陷：2 条 SQL 执行计划只出来 1 个

**复现**：在 MSSQL 标签中写两条**没有分号也没有 `GO`** 的 T-SQL 语句（T-SQL 允许同一批处理内多条语句不写分号）：

```sql
SELECT TOP 1 * FROM sys.objects
SELECT TOP 1 * FROM sys.tables
```

执行「执行计划」后只出现**一个**计划块，而不是两个。

**根因**（已在参考项目中用真实 SQL Server 验证）：

1. 参考 `src/renderer/src/utils/sql-script.ts` 的 `splitSqlStatements` 只按 `;`、`GO`、MySQL `DELIMITER` 分句；没有分号 / `GO` 的两条 T-SQL 语句被原样当成**一条** `statement`。
2. 这条「语句」交给 `MssqlSession.explain()`，`SET SHOWPLAN_XML ON` 后一次返回**一个** Showplan XML；XML 的
   `<BatchSequence><Batch><Statements>` 中有**两个顶层 `<StmtSimple>`**。
3. 参考 `normalizeExplainScript` 只把 `result.statements[]` 的每一项当作一个计划块，而 `result.statements` 只有一项。
4. `normalizeMssqlShowplan` 发现多个根时会生成一个合成的 `Batch` 根节点承载两个计划（摘要显示「计划数 2」），所以界面上仍只渲染出一个 `.explain-block`，用户看到的就是「只有一个计划」。

实测证据（参考实现 + 真实 SQL Server）：

```text
sql = "SELECT TOP 1 * FROM sys.objects\nSELECT TOP 1 * FROM sys.tables"
splitSqlStatements(sql, 'mssql') -> { ok: true, statements: [整段 SQL] }   // 1 条
MssqlSession.explain(sql)       -> planCount = 1，XML 中 <StmtSimple> 数量 = 2
normalizeMssqlShowplan(...)     -> root = "Batch"，children = [Top, Compute Scalar]
ExplainPlanView                 -> 只有 1 个 explain-block
```

**Rust 当前实现也有同类问题**：

- `app.rs::build_plan` 对 `split_statements` 的结果逐条调用 `explain_statement`；
- `MssqlSession::estimated_plans / actual_plans` 返回该批处理的 Showplan XML（一条 XML 内可能含多个顶层 `StmtSimple`）；
- `explain_statement` 把 XML 合并后交给 `PlanView::from_mssql_showplan_xml`，只生成**一个** `PlanView`（多个根画在同一张图里）；
- 结果区再用下拉框选择一个 `PlanView`，因此两条无分号 T-SQL 同样只看到一个计划。

**本设计要求修复该缺陷**：

- 对 MSSQL，按 Showplan XML 中的**顶层 `StmtSimple`** 拆分计划；每个顶层 `StmtSimple` 生成一个独立计划块（SQL 预览优先取该 `StmtSimple` 的 `StatementText` 属性）。
- `StmtSimple` 的嵌套 `StmtSimple`（例如 `EXEC dbo.proc` 下 `StoredProc/Statements/StmtSimple`）不拆分，仍归属外层那一个计划块。
- 另外，`;` 分隔、`GO` 分隔（含 `GO n` 写法，当前 `dbcraft-sql` 只把它当批分隔、不展开重复批次）继续先由 `split_statements` 分句；Showplan 拆分是第二层兜底。
- SQLite / MySQL 中两条语句没有分隔符本身不是合法的两条语句（MySQL 只有显式分隔符 / `DELIMITER` 才能定义多条），保持由分句器与数据库报错处理，不伪造拆分。

### 1.3 本轮目标

1. 按参考项目对齐执行计划的主路径：编辑器入口（工具栏 / 右键 / 快捷键）、结果区视图切换、图形 / 树 / 原始 / 表格、计划属性、缺失索引、计划对比、SVG 导出等现有能力全部保留。
2. 新增**多语句计划块纵向堆叠**：每条语句一个计划块，按语句顺序显示；每个块有自己的标题、状态、耗时、SQL 预览、折叠、成功计划或错误信息。
3. 修复参考项目的上述多 SQL 缺陷：MSSQL 一个批处理返回多个顶层 `StmtSimple` 时，必须展示为多个计划块。
4. 执行计划的取 SQL 规则与参考一致：**有选区分析选区，无选区分析全文**；空内容 / 仅注释 / 超过 1 MB 明确提示。
5. 为上述行为生成 Rust 自动化测试并通过 `cargo test`。

### 1.4 非目标 / 后续项

以下参考能力不在本轮实现范围内，保持现状或列入后续：

- 执行计划分析异步化、进行中取消按钮、单条超时（当前 Rust 同步生成；后续可复用 `QueryJob` 模型）。
- 查询历史弹窗的「查看执行计划」动作。
- 参考 `PlanCompareView` 的独立对比视图页面（本轮保留当前 `PlanView` 内嵌的「与上次计划对比」区块，按语句分别对比）。
- 参考 `ExplainPlanGraph` 的 DOM 节点卡片重写（本轮保留 `egui-snarl` 图，补全全局视图与计划块外壳）。
- MariaDB（项目已明确暂缓）。
- SQLite 表格计划改为复用结果网格（保留 Rust 现有「SQLite `EXPLAIN QUERY PLAN` 行 → 节点图 / 树 / 表格 / 原始」能力，不回归）。

---

## 2. 方言与能力矩阵

| 方言 | 估计计划 | 实际计划 | 说明 |
|---|---|---|---|
| SQLite | `EXPLAIN QUERY PLAN <sql>` | 不支持（入口禁用并提示） | 不执行用户 SQL；行数据由 `PlanView::from_rows` 归一化为节点树；实际计划请求 `plan_actual` 不可用 |
| MySQL / Percona | `EXPLAIN FORMAT=JSON <sql>` | `EXPLAIN ANALYZE <sql>`（MySQL 8.0.18+ 等） | 估计不执行；实际会真正执行 SELECT；MySQL 分句支持 `;` 与 `DELIMITER` |
| MSSQL | `SET SHOWPLAN_XML ON` → SQL → `OFF` | `SET STATISTICS XML ON` → SQL → `OFF` | ON / SQL / OFF 必须走 `simple_query` 原子队列表；估计不执行；实际会执行，仅允许只读 SELECT |
| MariaDB | 暂缓 | 暂缓 | 不新增 |

估计计划与不支持语句的客户端预检（保留现有规则）：

- 空语句 / 关键字为空：错误块「没有可分析的语句」。
- 已是 `EXPLAIN`：错误块「语句已经是 EXPLAIN；请直接分析原始 SELECT / DML 语句」。
- MySQL：支持 `SELECT / WITH / TABLE / VALUES / INSERT / UPDATE / DELETE / REPLACE`；`CALL/EXEC`、DDL、`SHOW/USE/SET/...` 给出可读错误块。
- SQLite：支持 `SELECT / WITH / INSERT / UPDATE / DELETE / REPLACE`；`PRAGMA/ATTACH/VACUUM/...`、DDL 给出可读错误块。
- MSSQL：`SET / USE / GO` 给出可读错误块；实际计划额外拒绝 `CREATE / ALTER / DROP / TRUNCATE`；`EXEC 存储过程` 允许并展开内部计划。
- 实际计划仅允许只读 `SELECT`（不接受 `WITH`、`SELECT ... INTO`、`FOR UPDATE` / `LOCK IN SHARE MODE` 等）；MySQL / MSSQL 中不符合的语句逐条生成错误块并继续后续语句。

---

## 3. 交互设计

### 3.1 入口（只在查询编辑器）

| 入口 | 行为 |
|---|---|
| 编辑器工具栏「执行计划」按钮 + 估计/实际胶囊 | 点击打开菜单：「估计执行计划（不执行）」「实际执行计划（会执行 SELECT）」；菜单项按方言 / 只读 / 运行状态启用或禁用 |
| 编辑器右键菜单「查看执行计划」 | 生成估计计划（与参考一致；使用当前编辑器选区或全文） |
| 快捷键 `Ctrl+Shift+E`（可在设置中改键） | 使用上次选择的模式生成计划；有选区分析选区，无选区分析全文 |
| 运行中 | 正在执行查询时禁用执行计划按钮与入口；生成计划后结果区切到「执行计划」视图；重新执行普通查询时切回「结果」视图 |

**取 SQL 规则**：

1. 编辑器有选区：分析选区内容；选区可以包含多条语句。
2. 无选区：分析编辑器全文。
3. 选区仅空白时按「无选区」处理（使用全文）。
4. 内容为空 / 仅空白：不发起请求，提示「SQL 不能为空」。
5. 仅注释、按方言分句后没有有效语句：提示「没有可分析的语句」。
6. 内容超过 1,000,000 字符：提示「SQL 超过 1 MB，无法分析；请拆分语句或保存为 .sql 文件」。
7. 实际计划确认弹窗预览的语句列表必须与真正分析的选 SQL 规则一致（有选区时只看选区）。

**拆分规则**：

- 复用 `dbcraft_sql::split_statements(sql, dialect)`：
  - SQLite / MySQL / MSSQL 按 `;` 拆分（忽略字符串、注释、引用标识符内的分号）；
  - MSSQL 支持独占一行的 `GO`（含 `GO n` 写法作为批分隔；当前 `dbcraft-sql` 不展开重复批次），`CREATE / ALTER ... PROCEDURE / FUNCTION / VIEW / TRIGGER` 定义体内的分号不拆；
  - MySQL 支持 `DELIMITER` 行指令。
- 分句结果按原顺序遍历；每条语句独立分析，单条错误/不支持不阻止后续语句。
- MSSQL 在单条「语句」实际包含无分号多语句时，由 Showplan 顶层 `StmtSimple` 继续拆成多个计划块（见 §4.2）。

### 3.2 结果区与视图状态

- 沿用 Rust 现有结构：结果区顶部有 `结果 / 响应 / 执行计划` 三个视图页签（`ResultPane::Results / Responses / Plan`），状态按**标签**保存，切换标签不丢失；关闭标签时一并清理。
- 普通查询执行后（`begin_run`）该标签回到 `结果` 视图；执行计划生成后切到 `执行计划` 视图。
- 执行普通查询不清空已有计划块 / 对比快照；生成计划也**不清空**已有查询结果。
- 执行计划请求级错误（如空 SQL、方言不支持、只读连接实际计划）显示在计划区顶部 / 结果区错误条，不伪造计划块。
- 实际计划模式在计划区顶部显示「实际计划 · 已执行 SQL」徽标；估计计划显示「估计计划」徽标。

### 3.3 计划区工具栏（全局）

位于计划区顶部、所有计划块共用：

```text
┌ 执行计划区 ───────────────────────────────────────────────────────────────┐
│ [图形] [树] [原始] [表格]   搜索 [节点 / 对象]  代价 ≥ [全部节点 ▾]        │
│                                    [估计计划]  2 条 · 成功 1 · 失败 1 · 12 ms │
├──────────────────────────────────────────────────────────────────────────┤
│ 缺失索引建议（跨所有语句聚合去重，复用现有复制 SQL 区块）                    │
├──────────────────────────────────────────────────────────────────────────┤
│ ▾ 语句 1   [成功]  4 ms        SELECT TOP 1 ...          [导出 SVG]       │
│   （当前全局视图渲染本条计划）                                              │
├──────────────────────────────────────────────────────────────────────────┤
│ ▾ 语句 2   [失败]  2 ms        SELECT * FROM missing...                   │
│   （错误文本 / 错误码与建议）                                               │
└──────────────────────────────────────────────────────────────────────────┘
```

- **视图切换全局化**：`图形 / 树 / 原始 / 表格` 是计划区级状态，作用于全部计划块；不再在单个计划内重复一套工具栏。
- **搜索与代价过滤全局化**：搜索框与「代价 ≥」阈值作用于所有块的图形 / 树 / 表格视图（大计划默认折叠属于后续）。
- **状态摘要**：`{块数} 条 · 成功 {ok}[ · 失败 {failed}] · {elapsed} ms`；请求级失败显示「执行计划失败」徽标；未生成时显示「尚未生成执行计划」。
- **缺失索引**：汇总所有块中解析出的 `MissingIndex`，按表 + 建议 SQL 去重后在顶部统一显示。

### 3.4 计划块（多语句纵向堆叠）

**每个计划块**（单条语句也显示块头）包含：

| 区域 | 内容与行为 |
|---|---|
| 折叠按钮 | 点击展开 / 折叠块体（默认展开） |
| 编号 | 按展示顺序 `语句 1`、`语句 2`…（MSSQL 顶层 StmtSimple 拆分后连续编号） |
| 状态徽标 | 成功 / 失败；失败块只显示错误，不绘制空图 |
| 耗时 | 该语句生成计划耗时（ms） |
| SQL 预览 | `sql_preview(sql, 180)` 单行省略，鼠标悬停显示完整 SQL；无 `StatementText` 时取提交给该条分析的 SQL |
| 操作 | 有成功计划时显示「导出 SVG」按钮（导出该块完整计划）；导出/复制提示显示在块头或块内 |
| 块体 | 成功：按全局视图渲染当前计划（含与上次计划对比、计划属性、节点详情）；失败：显示错误文本、错误码 / 建议（如有） |
| 独立 widget ID | 每个块用 `ui.push_id(("plan-block", tab_id, block.index))` 包裹，块内节点图 `SnarlWidget`、树折叠头、属性折叠头、节点表格等显式 `id_salt` 在多个堆叠块间不会触发 egui ID 冲突 |

规则：

- 计划块按语句顺序纵向排列，不提供下拉框替代堆叠。
- `MSSQL` 一个批处理内多个顶层 `StmtSimple` → 每一条生成一个计划块；不能包成一个 `Batch` 计划块。
- `MSSQL EXEC 存储过程` → 外层 `StmtSimple` 是一块；内部 `StoredProc/Statements/StmtSimple` 的计划归属这一块，块内展示全部内部计划节点（保持现有「EXEC 展开」能力）。
- 单条语句失败 / 不支持 → 仍生成一个块（状态失败），后续语句继续分析并生成各自的块。
- 单条语句返回的 Showplan 无 `RelOp`（如 `SELECT WITHOUT QUERY`）→ 该块给出可读错误，不伪造节点。

### 3.5 四种视图（保留并统一到全局切换）

| 视图 | 行为 |
|---|---|
| 图形 | 复用 `egui-snarl` 节点图：节点标题 / 操作 / 代价与占比、搜索高亮、代价阈值变暗、点击节点选中；节点详情显示在块体下方 |
| 树 | 与图形共用同一计划树，按层级折叠显示；搜索只显示命中及祖先，代价阈值隐藏低代价节点；点击节点选中 |
| 原始 | 显示原始 Showplan XML / MySQL JSON / EXPLAIN ANALYZE 文本 / SQLite 行文本；提供「复制原始计划」「保存原始计划…」，保存默认扩展名按格式：MSSQL `.sqlplan`、MySQL JSON `.json`、其余 `.txt` |
| 表格 | 节点 / 父节点 / 代价 / 占比 / 详情表格；支持搜索与代价阈值过滤，点击行选中节点 |

- 实际计划节点/摘要继续显示真实行数、耗时、CPU、读取次数等现有字段。
- 计划块当前选中的节点详情显示节点完整属性、代价与占比（保留现有实现）。
- 视图切换不应重置搜索、代价阈值以外的计划数据；新一次计划生成后清理上一轮的选中 / 搜索 / 折叠状态（搜索框清空、阈值归零、块恢复展开）。

### 3.6 实际执行计划

- 仅 MySQL / MSSQL 可用；SQLite 菜单项禁用并提示「实际执行计划（SQLite 不支持）」。
- 只读连接：实际计划入口禁用 / 直接返回「当前为只读连接，不支持实际执行计划。」；估计计划仍允许。
- 执行前必须弹出确认模态，列出将真正执行的语句（按选区 / 全文规则、最多预览 5 条 + 剩余条数），确认按钮为危险样式。
- 实际计划会真正执行 SQL：MSSQL `SET STATISTICS XML ON`（只保留 Showplan XML 行，丢弃查询结果集），MySQL `EXPLAIN ANALYZE`；只允许只读 SELECT，不符合的语句生成错误块并继续后续。
- 实际计划块同样按顶层 `StmtSimple` 拆分；计划区展示「实际计划 · 已执行 SQL」徽标。

### 3.7 失败与空状态

| 场景 | 交互 |
|---|---|
| 无活动标签 / 未选连接 | 显示未连接或错误提示，不生成计划块 |
| 空 SQL / 选区空白且全文为空 | 提示「SQL 不能为空」 |
| 仅注释 / 全是空语句 | 请求级错误「没有可分析的语句」 |
| SQL > 1 MB | 提示「SQL 超过 1 MB，无法分析；请拆分语句或保存为 .sql 文件」 |
| 某条语句不支持 | 该条生成失败块，后续语句继续 |
| 某条语句数据库编译 / 权限错误 | 该条生成失败块并保留错误文本，后续语句继续 |
| 方言不支持 | 提示执行计划目前支持 SQLite / MySQL / MSSQL |
| 计划解析失败 | 该条失败块显示解析错误；若保留原文可在原始视图查看（现有 PlanView 解析失败即返回错误块） |
| 取消 / 超时 | 本轮同步生成不支持取消；后续异步化时保留「已取消 / 超时」状态块 |

---

## 4. 数据流与实现设计

### 4.1 主流程

```text
编辑器事件（工具栏 / 右键 / 快捷键）
  └─ build_plan(index) / build_actual_plan(index)
       ├─ plan_sql_source(editor.text(), editor.selected_text())
       ├─ validate + split_statements(sql, dialect)        // prepare_plan_statements
       ├─ collect_plan_blocks(session, kind, dialect, sql, actual, &mut previous_plans)
       │    ├─ per statement: plan_unsupported_reason(...)
       │    ├─ MSSQL:
       │    │    estimated_plans / actual_plans -> XML documents
       │    │    PlanView::mssql_statement_plans(xml)
       │    │      └─ split top-level <StmtSimple> (nested StmtSimple stays inside outer)
       │    │      └─ each part: StatementText + PlanView (or parse error)
       │    ├─ MySQL / SQLite: single PlanView (or error)
       │    └─ per block: compare with previous snapshot, store block (ok plan | error)
       └─ tab.plan_blocks / plan_elapsed_ms / plan_actual / result_pane = Plan
渲染：
  show_results -> render_plan_inline
    ├─ 全局工具栏（视图 / 搜索 / 代价 / 徽标 / 摘要）
    ├─ 缺失索引聚合
    └─ for block in plan_blocks:
         ├─ 块头（折叠 / 语句 N / 状态 / 耗时 / SQL 预览 / 导出 SVG）
         └─ 块体：plan.show_block(ui, mode, search, min_cost) 或错误文本
```

### 4.2 MSSQL 顶层 `StmtSimple` 拆分算法（`plan_view.rs`）

新增公开结果类型与入口：

```rust
pub struct MssqlStatementPlan {
    pub statement_text: Option<String>,
    pub result: Result<PlanView, String>,
}

impl PlanView {
    /// 把若干 Showplan XML 文档拆成顶层语句，每个顶层 <StmtSimple> 一段。
    /// 嵌套在 StoredProc/Statements 下的 <StmtSimple> 属于外层语句，不拆开。
    pub fn mssql_statement_plans(xml: &str) -> Vec<MssqlStatementPlan>;
}
```

实现要点：

1. 线性扫描 XML 标签（跳过 `<?xml ...?>`、注释）；维护 `stmt_depth`。
2. 遇到开头 `<StmtSimple ...>`（非自闭合）：
   - `stmt_depth == 0` 时记录该段起点；读取 `StatementText` 属性作为 SQL 预览（反转义 XML 实体）。
   - `stmt_depth += 1`。
   - 若自闭合且 `stmt_depth == 0`，直接作为一段（通常无 QueryPlan → 解析错误块）。
3. 遇到 `</StmtSimple>`：`stmt_depth -= 1`；归零时收集 `start..end` 片段。
4. 处理多份 `<ShowPlanXML>` 文档（连接后的多个文档同样扫描）。
5. 没有任何顶层 `StmtSimple`（异常 XML）时回退：整段作为一个解析错误（不静默丢弃）。
6. 每个片段调用现有 `from_mssql_showplan_xml(片段)` 得到 `PlanView`；解析失败返回 `Err` 放进该片段结果，不影响其他片段。
7. 现有 `PlanView::from_mssql_showplan_xml(整段)` 行为保留（扫描全部 RelOp；用于兼容旧测试与 `EXEC` 整树合并）；`app.rs` 改为使用 `mssql_statement_plans`。

### 4.3 计划块数据模型（`app.rs`）

```rust
pub(crate) struct PlanBlock {
    index: usize,              // 0 基展示序号
    sql: String,               // SQL 预览 / hover 全文
    elapsed_ms: f64,
    error: Option<String>,     // Some => 失败块，不显示计划
    plan: Option<PlanView>,    // Some => 成功块
    collapsed: bool,
    notice: Option<String>,    // 导出 SVG / 原始计划保存提示
}

pub(crate) struct PlanBuildOutcome {
    pub blocks: Vec<PlanBlock>,
    pub elapsed_ms: f64,
}
```

`QueryTab` 替换原 `plans / plan_labels / plan_selected / plan_error` 为：

```rust
plan_blocks: Vec<PlanBlock>,
plan_actual: bool,
plan_error: Option<String>,    // 请求级错误（空 SQL / 方言不支持等）
plan_elapsed_ms: f64,
plan_view_mode: PlanMode,      // 全局视图：Graph / Tree / Raw / Table
plan_search: String,           // 全局搜索
plan_min_cost: f64,            // 全局代价阈值
previous_plans: Vec<Option<PlanSnapshot>>, // 按计划块顺序保存上一轮成功快照
```

- `collect_plan_blocks` 是纯逻辑（依赖 `&dyn Session`），可单测：
  - 遍历 `split_statements` 的结果；
  - `plan_unsupported_reason` 命中 → 失败块（`elapsed_ms = 0`），继续下一条；
  - MSSQL 调用 `estimated_plans` / `actual_plans`，把每份 XML 交给 `PlanView::mssql_statement_plans`，每个 part 生成一个块：`sql` 取 `statement_text` 若为非空，否则取原语句；解析成功 `Ok` → 成功块并应用上一轮对比，解析失败 → 失败块；
  - MySQL / SQLite 每条语句一个块；
  - 单条失败不中断循环；
  - 成功块按展示序号读取 `previous_plans[index]` 生成对比并写回新快照。
- `build_plan` / `build_actual_plan` 清理上一轮块与请求级错误、重置搜索 / 阈值 / 折叠状态，保留 `plan_view_mode`（新标签默认 `Graph`）。
- `build_actual_plan` 额外校验：SQLite / 只读连接直接生成请求级错误；确认弹窗与执行使用同一份选区 / 全文 SQL。

### 4.4 计划区 UI（`app.rs`）

- `render_plan_inline(ui, tab, tokens)`：
  - 绘制全局工具栏（`PlanMode` 子标签、搜索框、代价阈值下拉、模式徽标、摘要）。
  - 收集所有成功块的 `missing_indexes()`，按表名 + 建议 SQL 去重后调用 `PlanView::show_missing_indexes`。
  - 逐个绘制 `PlanBlock` 卡片：块头 + 可折叠块体；成功块调用 `plan.show_block(ui, mode, &search, min_cost)`；失败块调用 `render_result_error` 显示错误。
  - 导出 SVG：保存 `plan.to_svg()`；失败提示写入 `block.notice`。
- `PlanView` 新增 `show_block`（不带自身工具栏）并保留已有 `show` 以兼容调试 / 旧调用；拆分内部 `show_body / show_selected_detail / show_info_section / show_missing_indexes` 公共方法；`raw_extension` 按来源保存默认扩展名。
- 结果区工具栏计划摘要改用 `plan_summary_text(&tab.plan_blocks, tab.plan_elapsed_ms)`。

### 4.5 测试辅助函数（`app.rs` 纯逻辑）

为避免测试依赖 egui 交互，抽出以下可测函数：

- `plan_sql_source(text: &str, selected: &str) -> String`：选区非空白用选区，否则全文。
- `prepare_plan_statements(sql: &str, dialect: Dialect) -> Result<Vec<String>, String>`：去空白 / 1 MB 限制 / 拆分 / 过滤仅注释语句。
- `actual_plan_unavailable_reason(kind: ConnectionKind, read_only: bool) -> Option<&'static str>`：SQLite / 只读连接原因。
- `plan_summary_text(blocks: &[PlanBlock], elapsed_ms: f64) -> String`：`N 条 · 成功 X [· 失败 Y] · T ms`。
- `collect_plan_blocks(session, kind, dialect, sql, actual, previous_plans) -> PlanBuildOutcome`。

---

## 5. 测试与验收

### 5.1 自动化测试（本轮必须通过）

**测试文件 / 位置**：

- `crates/dbcraft-app/src/plan_view.rs` 单元测试
- `crates/dbcraft-app/src/app.rs` 单元测试

| 用例 | 断言 |
|---|---|
| `splits_mssql_batch_statements_without_semicolons` | 一份 XML 含 2 个顶层 `StmtSimple` → `mssql_statement_plans` 返回 2 项；每项 `statement_text` 正确；各自只有一个计划根 / 一个 RelOp 节点，不再合并为单个 Batch 计划 |
| `keeps_mssql_stored_procedure_inner_statements_in_one_plan` | `EXEC` 外层 `StmtSimple` 内嵌 2 个 `StoredProc/Statements/StmtSimple` → 只返回 1 项，解析后包含内部两个计划节点；`statement_text` 为 `EXEC ...` |
| `splits_multiple_mssql_showplan_documents` | 两份 `<ShowPlanXML>` 拼接 → 2 项（或 2 顶层语句），均解析成功 |
| `decodes_xml_entities_in_mssql_statement_text` | `StatementText` 中的 `&#xa;`（前导换行）、`&lt;` / `&gt;` / `&amp;` 在拆分预览前正确解码，不把实体字符串显示给用户 |
| `preserves_missing_indexes_on_split_batch_statements` | 两个顶层 `StmtSimple` 各带 `MissingIndexes` → 拆分后各自 `missing_indexes` 数量正确 |
| `collects_plan_blocks_for_each_sqlite_statement` | 真实内存 SQLite 执行 `SELECT ...; SELECT * FROM missing; SELECT ...;` → 3 个计划块，成功 / 失败 / 成功按顺序；失败块无 plan 有错误；后续块仍生成计划 |
| `actual_plan_only_allows_read_only_select` | 实际计划允许只读 `SELECT`（字符串里的 `into` / `for update` 不误判）；拒绝 `SELECT INTO`、`FOR UPDATE` / `FOR SHARE` / `LOCK IN SHARE MODE`、`WITH`、`UPDATE` / `DELETE` / `EXEC` / DDL 与批内写语句 |
| `collects_blocks_for_unsupported_statements_and_continues` | `PRAGMA table_info(x); SELECT 1;` → 2 块，第一块失败且错误含 `PRAGMA`，第二块成功 |
| `expands_mssql_batch_statements_without_semicolons_into_separate_blocks` | mock MSSQL 会话对无分号两语句返回一份含 2 个顶层 `StmtSimple` 的 Showplan XML → `split_statements` 只有 1 条文本，但 `collect_plan_blocks` 产出 **2 个**成功计划块；块 SQL 取各自 `StatementText`；每个块含自己的计划节点 |
| `collects_mssql_semicolon_statements_as_multiple_blocks` | `SELECT 1; SELECT 2;` mock 每句返回一份 XML → 2 块，顺序正确 |
| `plan_sql_source_prefers_selection_and_falls_back_to_full_text` | 选区非空用选区；选区空白用全文；选区多条语句可被拆分 |
| `prepare_plan_statements_rejects_empty_comment_only_and_oversized` | 空 → `SQL 不能为空`；只有注释 → `没有可分析的语句`；超 1 MB → 含 `1 MB`；`GO` / `;` 正常拆分并保序 |
| `actual_plan_unavailable_reason_checks_dialect_and_read_only` | SQLite → 不支持；只读 MySQL/MSSQL → 只读提示；普通 MySQL/MSSQL → None |
| `builds_and_renders_stacked_plan_blocks_in_app` | 演示 SQLite 标签写入 3 条语句（中间一条缺表）→ `build_plan` 生成 3 个计划块（成功 / 失败 / 成功）并可渲染；成功块各暴露一个「导出 SVG」操作，全局视图切换（图形 / 原始 / 表格）存在 |
| `stacked_plan_blocks_render_without_egui_id_clashes` | 2 个多节点成功计划块 + 1 个失败块，依次在图形 / 树 / 原始 / 表格模式渲染两帧，所有绘制文本不含「First/Second use of widget ID」或「ID clashes」 |
| `plan_summary_counts_success_and_failure` | 2 块（1 成功 1 失败）→ `2 条 · 成功 1 · 失败 1 · 12 ms`；全成功无失败段 |
| 现有执行计划测试 | `plan_view.rs` 原有 MissingIndex / Showplan / MySQL JSON / MySQL Analyze / 对比 / 搜索 / SVG / SQLite 行 / `explains_each_sqlite_statement_independently` / `explains_unsupported_plan_statements` 全部保持通过 |
| 真机回归（ignored） | `live_mssql_transactions_and_exec_plans` 追加断言：SQL Server 2016 对无分号两语句批处理返回的一份 Showplan XML 由 `mssql_statement_plans` 拆为 2 个成功计划，`statement_text` 分别为两条 SQL |
| 真机手工回归（2026-12-19） | 连接 `192.168.0.52` 的 `fanr` 库执行无分号两语句 `SELECT * FROM [dbo].[aaa_rename]` / `SELECT * FROM [dbo].ccc`：生成 2 个计划块、`sql` 精确等于各自语句；图形 / 树 / 原始 / 表格模式连续两帧渲染无 egui ID 冲突 |

### 5.2 验收标准

1. 编辑器写两条 MSSQL 语句（无论用 `;`、`GO`，还是 T-SQL 允许的换行无分号写法），执行计划后都出现**两个**计划块，各自带 SQL 预览和「语句 1 / 语句 2」编号。
2. `EXEC 存储过程` 仍只占一个计划块，块内展示过程内部多条语句的计划。
3. SQLite 真实数据库脚本 `SELECT 1; SELECT * FROM missing_plan_table; SELECT 2;` 执行计划后出现 3 个块：成功 / 失败 / 成功，失败块只显示错误，第三块仍正常。
4. 视图切换（图形 / 树 / 原始 / 表格）、搜索、代价阈值对全部计划块同时生效；每个成功块标题的「导出 SVG」能导出各自计划。
5. 有选区时只分析选区；无选区分析全文；只读连接不能生成实际计划；SQLite 实际计划入口禁用。
6. `cargo test -p dbcraft-app`（至少执行计划相关测试）与 `cargo test --workspace` 通过。

---

## 6. 已知边界与后续

| 场景 | 行为 |
|---|---|
| `SELECT 1` 等无表访问语句 | MSSQL Showplan 返回 `SELECT WITHOUT QUERY` 无 RelOp → 该块显示解析错误「没有可绘制执行计划」，不伪造空图 |
| `CREATE PROCEDURE` 等定义语句 | MSSQL 估计计划不支持返回可读错误（`plan_unsupported_reason` 或服务器错误） |
| 前一条 DDL 后一条 SELECT | 估计计划不执行前一条，后续语句可能因对象不存在失败，失败块保留原错误 |
| `GO n` | 当前 `dbcraft-sql` 把独占一行的 `GO n` 当批分隔（不展开重复）；计划块按实际分出的语句顺序生成 |
| MySQL `CALL` / 存储过程 | 客户端预检拒绝并提示分析过程内 SQL（不展开） |
| 大计划 1000+ 节点 / >5 MB 原始计划 | 本轮沿用现有渲染与原文；自动折叠与 1 MB 截断提示列为后续优化 |
| 异步取消 / 超时 | 本轮同步生成；后续复用 `QueryJob` 增加进行中状态与取消 |
