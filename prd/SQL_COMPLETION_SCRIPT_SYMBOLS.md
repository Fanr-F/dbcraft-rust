# SQL 补全：脚本符号分析方案（变量、临时表、表变量等）

> 目的：让补全能够提示当前脚本中**之前定义过的变量和临时表**（本地作用域对象），而不只是数据库 Catalog 里的表/列和静态关键字。
>
> 参考对象：Redgate SQL Prompt 的 T-SQL 补全行为。其内部实现未公开，本文的方法是依据其可观察行为归纳出的参考架构，并结合 DBCraft 现有代码给出落地设计。
>
> 相关文档：`prd/SQL_COMPLETION_ROOT_CAUSE.md`、`prd/SQL_COMPLETION_TEST_PLAN.md`、`prd/SQL_COMPLETION_TEST_RESULT.md`。

---

## 1. 结论

采用 **“基于光标前文本的无状态容错符号提取 + 按方言作用域过滤 + 缓存”**：

- 每次补全请求都从“光标之前的脚本文本”重新扫描，**不在编辑器里增量维护符号状态**；
- 用**容错词法分析 + 轻量声明扫描**提取变量、参数、表变量、临时表等，不依赖完整合法的 AST；
- 按方言规则维护**批 / 会话 / 块作用域**，只让光标处可见的符号进入候选；
- 符号作为独立数据（`ScriptSymbols`）并入补全环境，与 `Catalog` 元数据、方言语法候选统一排序；
- 严格 AST 只做可选增强（能解析时用来补充类型/列信息），解析失败或输入不完整时不影响补全。

### 1.1 与三部分补全模型的关系

SQL 补全按信息来源分三层，本文主体是第 3 层，但三层必须共用同一条管线：

| 层 | 内容 | 当前实现 | 本文改动 |
| --- | --- | --- | --- |
| 1 语法 | 关键字、函数、类型、位置约定 | 方言状态机 + clause 表 + `keywords.rs` | 不改状态机，但要求其输出可映射到统一位置槽（`CompletionSlot`） |
| 2 对象 | 用户对象（表/视图/例程/列）+ 系统对象 | `Catalog` / `CatalogProvider` / `system_objects.rs` / `dialects.rs` | 不变，作为统一对象源接入槽过滤 |
| 3 上下文对象 | 脚本变量、参数、临时表、表变量、CTE 等 | 仅 `extras.rs` 的平铺 `VirtualTable`（临时表/表变量） | **本文主体**：`ScriptSymbols` + 作用域 + 光标前扫描 |

目标不是给第 3 层单开一条补全分支，而是：**共享一份光标前文本的容错 token 视图 → 统一判定光标位置期望（`CompletionSlot`）→ 三个候选源（语法 / Catalog 对象 / 脚本符号）并列供给 → 统一过滤、去重、排序**。

这对应上一轮讨论的补全第 1 块（脚本上下文分析）；第 2 块（MySQL/MSSQL 子句状态机）保持不变，只增加符号候选的接入点。

---

## 2. 为什么不用其他方案

### 2.1 为什么不做编辑器内增量状态跟踪

- 编辑器存在撤销、重做、粘贴、删除、移动光标、整段替换等任意编辑路径，状态同步容易遗漏；
- 多标签、草稿恢复、脚本重载会引入额外一致性风险；
- 补全请求本身已经携带完整文本和光标 offset，无状态推导是更可靠的正确性基准；
- 后续如有性能需要，可以加缓存或增量优化，但不应改变“文本是唯一事实来源”。

### 2.2 为什么不用严格 AST 解析器作为主干

- 补全时 SQL 通常是不完整的（`DECLARE @x IN|`、`SELECT * FROM |`），严格解析器直接报错，拿不到节点；
- 通用解析器对 T-SQL 特有语法（`WITH (NOLOCK)`、`OPTION(...)`、`MERGE USING`、`[dbo].[t]`）和 MySQL 特有语法（可执行注释、优化器 hint、`JSON_TABLE`）覆盖不全，误解析会导致整句符号错误；
- 补全需要的是“光标处可见的符号 + 文法期望”，而不是“整句是否合法”；
- 现有 `sqlparser` 在 MSSQL 路径本来就未使用，见 `crates/dbcraft-sql/src/completion/analysis.rs` 与 `crates/dbcraft-sql/src/tsql.rs` 文件头说明。

### 2.3 为什么采用无状态文本扫描

- 可以容忍任意残缺输入，只要声明部分本身可识别；
- 不受编辑历史影响，结果只取决于当前文本与光标位置；
- 可复用现有组件：
  - T-SQL 容错词法器 `crates/dbcraft-sql/src/tsql.rs::lex_tsql`（识别 `@var`、`#temp`、`[ident]`、嵌套注释、字符串）；
  - 脚本级临时表提取器 `crates/dbcraft-sql/src/completion/extras.rs`（`CREATE TEMP TABLE`、`DECLARE @t TABLE`、`SELECT ... INTO`，支持从源表推断列）；
  - 掩码扫描 `core.rs::scan_sql` 与 `mysql.rs::mysql_mask_text`，避免把字符串/注释里的声明当代码；
  - 前缀提取 `core.rs::is_completion_prefix_char` 已经包含 `@`、`#`，`@x|` 可直接得到正确 needle。

---

## 3. 参考架构（类似 SQL Prompt 的做法）

```text
编辑中的脚本
   │
   ▼
1. 词法分析（容错）
   │  跳过字符串/注释，识别 [标识符]、@变量、#临时表、关键字
   ▼
2. 声明/结构扫描（容错，允许残缺语句）
   │  按语句、批(GO)、过程体、BEGIN...END 分块
   ▼
3. 脚本符号表 ScriptSymbols
   │  按作用域收集：变量、参数、表变量、临时表、游标
   │  记录类型；临时表/表变量记录列清单
   ▼
4. 与 Catalog 元数据合并
   │  数据库对象来自服务器元数据缓存（已有）
   │  本地脚本符号来自第 3 步
   ▼
5. 光标上下文判定 → 按位置筛选候选 → 匹配排序 → 编辑器弹出
```

SQL Prompt 能提示临时表和变量的关键点不在“关键词列表”，而在于：

1. 自己**解析脚本文本**，因为 `#tmp`、`@t`、`@x` 不在服务器元数据视图里；
2. 维护**作用域**：`@x` 批级、`#t` 会话级、过程参数只在过程体内、别名在子查询内遮蔽外层；
3. 能**推导类型/列**：`SELECT ... INTO #t` 和 `CREATE TABLE #t AS SELECT` 从源表推断列；
4. 补全引擎按**光标处的语法期望位置**决定给什么：`WHERE x = @|` 出变量，`FROM |` 出临时表/表变量/普通表，`#t.|` 出该表列。

DBCraft 需要补齐的是第 2、3 层；第 1、4、5 层已有雏形。

---

## 4. 数据模型

新增统一模块（建议 `crates/dbcraft-sql/src/completion/symbols.rs`，或扩展 `extras.rs`），输出：

```rust
pub struct ScriptSymbols {
    pub variables: Vec<VariableInfo>,
    pub temp_tables: Vec<VirtualTable>, // 复用现有 VirtualTable
    // 预留：cursors / parameters / labels
}

pub struct VariableInfo {
    pub name: String,        // 例如 @x，MySQL 用户变量 @x
    pub data_type: String,   // 例如 INT、VARCHAR(50)；未知时为空串
    pub scope: SymbolScope,  // Batch / Session / Block
    pub is_parameter: bool,
    pub detail: Option<String>,
}

pub enum SymbolScope {
    Session, // T-SQL #临时表、MySQL 用户变量 @x、MySQL 临时表
    Batch,   // T-SQL 局部变量 @x、表变量 @t，遇到 GO 重置
    Block,   // MySQL 存储程序内的局部 DECLARE / 参数
}
```

配套变更：

- `CompletionKind` 增加 `Variable`；
- `CompletionEnvironment` 增加 `variables: Vec<VariableInfo>`（与 `extra_virtual_tables` 并列）；
- 补全结果里变量显示为 `@x · INT (变量)`，临时表/表变量沿用 `detail` 中的“临时表 / 表变量”标记；
- 表状符号（临时表、表变量）映射为现有 `VirtualTable` 放入覆盖层，复用现有列解析、限定符、`INSERT` 列清单路径；标量符号只进入表达式槽；
- 候选需带来源与作用域深度（脚本局部 > 外层脚本 > 用户 Catalog > 系统对象），用于同名去重与排序；
- 位置期望用封闭枚举 `CompletionSlot`（`Expression` / `Relation` / `ColumnName` / `ObjectName` / `DataType` / `KeywordOnly` 等）表达，新增语法走 slot，不继续扩 `clause` 字符串分支。

---

## 5. 各方言的作用域与识别规则

扫描范围只取 **光标之前的文本**（`text[..cursor]`），保证光标后面的声明不会提前出现。

### 5.1 T-SQL（MSSQL）

| 符号 | 作用域 | 识别的声明形式 |
| --- | --- | --- |
| 标量变量 `@x` | 批级（`GO` 重置） | `DECLARE @x INT`、`DECLARE @a INT, @b VARCHAR(10) = 'a'` |
| 表变量 `@t` | 批级 | `DECLARE @t TABLE (...)`（列来自括号内定义）、`DECLARE @tv dbo.MyTableType READONLY`（若 Catalog 有类型定义可展开） |
| 游标变量 `@c` | 批级 | `DECLARE @c CURSOR`、`DECLARE c CURSOR` |
| 过程/函数参数 | 过程/函数体内可见 | `CREATE PROC p @a INT, @b VARCHAR(20) AS ...`、`CREATE FUNCTION f(@x INT) ...` |
| 临时表 `#t` / `##t` | 会话级（跨 `GO` 保留） | `CREATE TABLE #t (...)`、`SELECT ... INTO #t FROM ...`（列从 SELECT 列表和源表推断） |

补充规则：

- `GO` 是批边界：重置批级符号，保留会话级 `#t`；
- `DROP TABLE #t` / `DROP TABLE IF EXISTS #t` 之后移除对应临时表；
- `DECLARE @a INT, @b VARCHAR(10) = 'a'` 同句多变量逐个登记；类型解析失败时 `data_type` 为空串；
- `DECLARE @t TABLE (...)` 列来自括号内定义；`DECLARE @tv dbo.MyTableType READONLY` 在 Catalog 有该表类型列定义时展开，否则只登记名和类型名；
- 游标名 `DECLARE c CURSOR` 不带 `@` 也是局部符号；
- 过程/函数参数只在 `CREATE PROC/FUNCTION ... AS` 之后的体内可见，不泄漏到批级；
- `DECLARE @x IN|` 等不完整声明允许先登记变量名，类型暂为空，后续刷新补全类型；
- `SELECT ... INTO #t` 列推断按 SELECT 列表：`expr AS alias`、`alias = expr`、`*` / `t.*` 从源表或 CTE 展开，无法推断时保留可识别列名、类型置空；
- `SET @x = ...`、`SELECT @x = ...` 只作为赋值，不创建新变量，但可用于推断类型（可选增强）；
- 同名遮蔽：内层块/过程参数优先于外层同名声明的变量；同一作用域重复 `DECLARE` 以最后一次声明类型为准；
- 被引用的表别名等仍走现有的语句分析（`tsql.rs`），不在这里重复实现。

### 5.2 MySQL / MariaDB

| 符号 | 作用域 | 识别的声明形式 |
| --- | --- | --- |
| 用户变量 `@x` | 会话级（跨语句保留） | `SET @x = ...`、`SELECT ... INTO @x`（类型通常未知） |
| 局部变量 `x` | 块级（存储程序 `BEGIN...END` 内） | `DECLARE x INT [DEFAULT ...]` |
| 过程/函数参数 | 存储程序体内 | `CREATE PROCEDURE p(IN x INT, OUT y VARCHAR(20))`、`CREATE FUNCTION f(x INT)` |
| 局部临时表 | 会话级（脚本内跨语句保留） | `CREATE TEMPORARY TABLE t (...)`、`CREATE TEMPORARY TABLE t AS SELECT ...` |

补充规则：

- 字符串、反引号标识符、`/*! ... */` 可执行注释按 MySQL 规则处理；普通注释跳过；
- `SET @x = ...` 与 `SET @x := ...` 都登记为用户变量（会话级），同名重复赋值不重复登记；
- `SELECT ... INTO @x, @y` 逐个登记用户变量；`INTO OUTFILE` / `INTO DUMPFILE` 不是符号；
- 局部 `DECLARE` 只在 `BEGIN ... END` 内有效，不泄漏到过程外；可带 `DEFAULT`；`DECLARE ... CONDITION/CURSOR/HANDLER` 不当作标量变量；
- 存储程序参数 `IN/OUT/INOUT` 在 `CREATE PROCEDURE/FUNCTION` 的 `BEGIN ... END` 体内可见，不泄漏到过程外；
- `CREATE TEMPORARY TABLE t (...)`、`CREATE TEMPORARY TABLE t LIKE src`、`CREATE TEMPORARY TABLE t AS SELECT ...` 与 `SELECT ... INTO` 临时表一并纳入；
- `DROP TEMPORARY TABLE [IF EXISTS] t` 后移除；
- 用户变量 `@x` 与列同名不冲突（前缀不同）；无前缀局部变量与列同名的解析优先级按 MySQL 实际规则单独验证并写成测试用例；
- 系统变量 `@@...` 仍走现有静态补全，不在本方案内重复。

### 5.3 SQLite

- 暂无会话级变量概念；继续使用现有临时表/CTE 提取逻辑，不新增符号类型。

---

## 6. 接入补全链路

### 6.1 提取时机

- `CompletionEngine::environment_for`（`engine.rs`）当前调用 `extra_virtual_tables(sql, dialect, catalog)`，传入的是整段 `sql`；改为接收 `cursor_byte` 并内部截取 `before = &sql[..floor_char_boundary(cursor)]`，所有符号/虚拟表提取只接收 `before`（现有传整段 `sql` 的行为视为待修 bug），一次产出 `ScriptSymbols`：
  - 表状符号映射为 `VirtualTable` 进入 `CompletionEnvironment.extra_virtual_tables`，复用现有虚拟表列补全、`SELECT *` 展开等逻辑；
  - 标量符号 `variables` 进入 `CompletionEnvironment.variables`。
- **共享词法与边界**：`ScriptSymbols` 扫描必须复用与子句定位相同的 token 流、掩码和边界判断，不要另写一套正则。当前 MSSQL 有 `tsql::lex_tsql`，MySQL 存在 `mysql::tokenize`（`Tok`）和 `core::scan_sql` 两套；落地前统一为同形 `Token { kind, start, end }`（或适配层），否则 `GO`、`BEGIN...END`、引号、注释、可执行注释的边界会与状态机不一致，导致作用域误判。
- 提取结果按 `(dialect, hash(text_before_cursor))` 缓存（沿用 `analysis.rs` 的 80 条 FIFO 思路）；文本中没有 `@`、`#`、`DECLARE`、`SET`、`CREATE`、`TEMP`、`INTO` 等关键字时走快速返回。缓存键必须包含光标位置对应的 `before`，不能用整段 `sql`。

### 6.2 候选生成位置

光标处是“表达式位置”还是“关系位置”，由现有状态机产出的 `clause` 经一张集中维护的 `clause -> CompletionSlot` 映射表判定；不要在 `engine.rs` 里继续增加散落的 `if context.clause == ...` 分支。下表按位置/槽描述候选：

| 光标位置 | 候选 |
| --- | --- |
| 表达式/列位置：`SELECT`、`WHERE`、`ON`、`HAVING`、`SET` 右侧、函数参数等（`Expression` 槽） | 列 + 变量（`@x`、MySQL `@x`/局部变量）+ 函数 + 关键字 |
| FROM / JOIN / UPDATE / INTO 等关系位置（`Relation` 槽） | 表/视图 + 临时表 + 表变量 + 表值函数 + 别名 |
| 前缀以 `@` 开头 | 只保留变量类（`@x`、`@t`、`@@系统变量`）；MSSQL `@@` 仍走系统变量分支 |
| 前缀以 `#` 开头 | 只保留临时表（MSSQL） |
| `@t.|` / `#t.|` 限定符 | 该表变量/临时表的列清单（现有 `load_columns` 路径） |
| `INSERT INTO #t (|` | `#t` 的列清单（现有 `insert_column_list` 路径） |

### 6.3 排序与同名优先级

- 变量候选在表达式位置享受与列相近的上下文权重（类似 `context_score` 对 `Column` 的处理）；
- 临时表在关系位置享受与 `Table` 相近的权重；
- 前缀以 `@` / `#` 开头时变量/临时表自然排在前面；
- 同名优先级从高到低：**当前脚本作用域（内层块/最近声明）> 外层脚本作用域 > 用户 Catalog 对象 > 系统对象**；同一身份只保留一条候选，来源保留在内部字段/detail 中便于排查；
- CTE 与临时表同名：当前语句内 CTE 优先（CTE 是语句级绑定），临时表在后续语句仍可见；
- 用户变量 `@x` 不与普通列冲突；`#t` 与 Catalog 普通表同名时脚本临时表优先；
- 无前缀局部变量与列同名时的优先级按方言规则处理并在测试中固定。

### 6.4 不改变的部分

- 现有方言子句状态机（`mysql.rs`、`mssql.rs` 及子文件）继续负责“光标在哪个子句”；
- 现有 `Catalog` 元数据加载与刷新链路（`metadata.rs`、`SharedCatalog`）不变；
- 现有匹配排序框架 `rank_completions` 不变，只扩展候选来源与权重。

---

## 7. 与现有代码的对应关系

| 参考架构层 | 现有实现 | 本方案改动 |
| --- | --- | --- |
| 1. 词法分析 | `tsql.rs::lex_tsql`（MSSQL）；`mysql.rs::tokenize` + `core.rs::scan_sql` 掩码（MySQL） | 统一为同形 `Token { kind, start, end }` 视图，状态机与符号扫描共用 |
| 2. 语法/结构扫描 | `mssql/states.rs`、`mysql/states.rs`、`analysis.rs`（sqlparser）、`completion/extras.rs` | 增加批/块作用域与声明扫描，输出 `CompletionSlot` 与 `ScriptSymbols` |
| 3. 作用域符号表 | 无，仅有平铺的 `VirtualTable` 列表（仅临时表/表变量） | 新增 `ScriptSymbols` / `VariableInfo` / `SymbolScope`；表状符号并入虚拟表覆盖层 |
| 4. 元数据合并 | `Catalog` + `CatalogProvider` + `SharedCatalog` | 不变，作为统一对象源按 slot 供给 |
| 5. 补全候选与排序 | `engine.rs::complete_with_config`、`core.rs::rank_completions`、`core.rs::completion_expectation` | 表达式/关系槽并入变量与临时表、`@`/`#` 前缀过滤、来源优先级；`CompletionKind::Variable` |
| 子句定位 | `core.rs::extract_completion_context` + MySQL/MSSQL 状态机 | 不改状态机；输出经 `clause -> CompletionSlot` 映射集中判定位置期望 |

---

## 8. 分阶段实施建议

0. **阶段 0：光标前文本、共享 token 与槽位骨架**
   - `environment_for` 接收 `cursor_byte`，所有符号/虚拟表提取只接收 `before`；修正 `extras.rs` 传整段 `sql` 的现状；
   - 统一 MySQL token 视图（与 `scan_sql` 掩码一致），MSSQL 复用 `lex_tsql`；
   - 定义 `ScriptSymbols` / `VariableInfo` / `SymbolScope` / `CompletionSlot`，加 `CompletionKind::Variable` 与 `CompletionEnvironment.variables`；
   - 建立 `clause -> CompletionSlot` 映射表（先覆盖表达式槽与关系槽）。
1. **阶段 1：T-SQL 变量与临时表**
   - 复用 `lex_tsql`，在光标前按 `GO` 分批扫描 `DECLARE @x`、表变量、`CREATE TABLE #t`、`SELECT ... INTO #t`、过程参数；
   - `CompletionKind::Variable` + `ScriptSymbols` + `CompletionEnvironment.variables`；
   - 表达式位置输出变量候选，`@` 前缀触发变量列表。
2. **阶段 2：MySQL 用户变量/临时表/存储程序局部变量**
   - 补 MySQL 容错词法与声明扫描；
   - `CREATE TEMPORARY TABLE`、`SET @x`、`SELECT ... INTO @x`、`DECLARE`、过程参数；
   - 处理 `BEGIN...END` 块作用域与 `DROP` 移除。
3. **阶段 3：类型/列推导增强**
   - `SELECT ... INTO #t` 补齐列类型推断（当前 `extras.rs` 已有原型）；
   - 过程/函数参数类型；用户定义表类型（Catalog 可用时展开）；
   - 可选：完整语句解析成功时用 AST 校正类型和作用域。
4. **阶段 4：性能与体验**
   - 提取结果缓存；更新 `detail` 文案；补充测试与文档。

---

## 9. 测试要点

测试放在 `crates/dbcraft-sql/tests/` 或模块内单元测试，覆盖：

- T-SQL：`DECLARE @x INT` 后 `SELECT @|` 出现 `@x`；同句多变量 `DECLARE @a INT, @b VARCHAR(10)`；`GO` 后 `@x` 不再出现；`#t` 跨 `GO` 仍出现；`DROP TABLE #t` 与 `DROP TABLE IF EXISTS #t` 后消失；`DECLARE @t TABLE(...)` 后 `FROM @t` 可补、`@t.|` 出列；过程参数只在过程体内可见；内层/外层层遮蔽；不完整 `DECLARE @x IN|` 不崩溃；
- T-SQL `SELECT ... INTO #t` 列推断：`expr AS alias`、`alias = expr`、`*`/`t.*` 展开；`DECLARE c CURSOR` 游标名可见；
- MySQL：`SET @x = 1` 与 `SET @x := 1` 后 `SELECT @|` 出现 `@x`；`SELECT 1 INTO @x` 出现 `@x`；`INTO OUTFILE` 不误登记；局部变量与列同名时有确定优先级；`CREATE TEMPORARY TABLE t(...)` / `LIKE src` / `AS SELECT` 后 `FROM t` 可补；过程体内 `DECLARE x INT [DEFAULT ...]` 局部变量可见、过程外不可见；`DECLARE ... HANDLER/CONDITION/CURSOR` 不误登记；`DROP TEMPORARY TABLE [IF EXISTS]` 后消失；
- 光标位置：光标之后的声明不进入候选；单引号字符串/注释/MySQL 可执行注释里的 `DECLARE @x` 不进入候选；`@` 前缀只出变量（含 `@@` 系统变量），`#` 前缀只出临时表；
- 优先级与边界：CTE 与临时表同名时当前语句 CTE 优先；`#t` 与 Catalog 普通表同名时临时表优先；`GO`/`BEGIN...END` 边界与状态机一致；
- 缓存：同文本不同光标位置、不同方言的缓存键互不命中；
- 回归：现有 `completion_reference.rs`、`mysql_syntax_completion.rs`、`mysql_syntax_sweep.rs`、`mssql_syntax_completion.rs`、`mssql_syntax_sweep.rs` 全部保持通过；
- 性能：大脚本（数万行）单次补全请求无可感知卡顿，命中快速路径或缓存。

---

## 10. 风险与边界

- **不完整声明的解释**：输入到一半的 `DECLARE` 可能得到错误类型或空类型，补全只做尽力而为，不阻塞；
- **动态 SQL / 拼接字符串**：字符串内的声明不会被识别（掩码处理），这是预期行为；
- **嵌套过程/触发器体**：需要正确识别 `CREATE ... AS BEGIN ... END` 范围，避免把内部变量泄漏到批级；
- **多套词法边界不一致**：状态机与符号扫描必须共享 token 视图，否则 `GO`/块/注释/可执行注释边界漂移，作用域会误判；
- **`clause` 字符串膨胀**：新语法和符号接入统一走 `CompletionSlot` 映射，不在 `engine.rs` 继续新增 `if clause == ...` 特判；
- **虚拟表/CTE 提取职责重叠**：`core.rs::extract_virtual_tables` 与 `extras.rs::extra_virtual_tables` 已有重复，整合时明确唯一来源和去重顺序，避免同名表两条候选；
- **无前缀局部变量与列同名**：按方言实际优先级处理并用测试固定，不能凭直觉统一；
- **方言差异**：不要用统一规则硬套 T-SQL 与 MySQL，作用域差异集中在方言配置/模块中；
- **与严格 AST 的关系**：本方案不升级/替换现有 `analysis.rs` 的解析路径；AST 仅作为可选的类型补充来源，失败时一律退回容错扫描。
