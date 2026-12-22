# SQL 补全上下文统一与请求效率改进 PRD

> 状态：已完成
> 日期：2026-12-22
> 范围：`dbcraft-sql` 补全上下文提取、补全引擎请求接口、静态候选缓存

## 1. 背景

当前补全上下文提取集中在 `crates/dbcraft-sql/src/completion/core.rs` 的 `extract_completion_context`。普通关键字（`SELECT` / `FROM` / `WHERE` 等）走通用 clause 状态机，会先剔除当前正在输入的 identifier fragment；而部分特殊上下文在进入通用 clause 判断前，使用正则或字符串检查直接匹配包含当前 fragment 的 `raw_before` / `masked_before`。

典型例子：

- 输入 `select`：当前 fragment 被排除，`clause` 不切走，通用候选池中仍能匹配到 `SELECT`，补全弹窗保留。
- 输入 `dbcc`：`DBCC_COMMAND_CONTEXT_RE` 直接匹配包含 `dbcc` 的 `masked_before`，`clause` 立即切到 `dbcc`，候选池只剩 DBCC 子命令（`CHECKDB` 等），匹配不到 `dbcc`，引擎返回空列表，弹窗关闭。
- 同类问题还影响 `DBCC CHECKDB WITH`、`FOR SYSTEM_TIME ALL`、`MERGE ... UPDATE SET col = val` 等使用 `raw_before` 完整语法正则的上下文。

此外，每次补全请求存在重复工作：

1. `SqlAssist::complete` 先调用一次 `extract_completion_context`；
2. `CompletionEngine::complete_with_config` 内部再次调用 `extract_completion_context`；
3. `base_groups` 每次按键都重新构造关键字 `Vec<String>` 和函数 `Vec<String>`。

## 2. 目标

1. **统一当前 fragment 边界规则**：clause / 上下文检测只基于“当前 fragment 之前的已完成文本”；当前 fragment 只用于候选匹配和替换范围计算。
2. **一次请求只提取一次上下文**：`SqlAssist` 把已提取的 `CompletionContext` 传给 `CompletionEngine`，避免重复解析。
3. **静态候选池缓存**：按方言和服务端版本缓存关键字候选，按方言缓存函数候选，重复补全请求不再重复分配 `String` 列表。
4. **新增回归测试**：覆盖逐字符输入、关键字完成瞬间、分隔符之后切换、预计算上下文接口和版本过滤。

## 3. 非目标

- 本轮不把全部 `clause: String` 重构成类型化枚举或完整 token 状态机（作为后续阶段）。
- 不改变 MySQL / MSSQL 语法文档定义的候选全集。
- 不涉及 App 元数据加载或对象树同步逻辑（上一轮已由 `fix(app): preserve SQL snippets when syncing completion catalogs` 处理）。

## 4. 详细设计

### 4.1 统一 fragment 边界

在 `extract_completion_context` 中，将以下计算提前到所有上下文判断之前：

```text
fragment_end     = start - scan.statement_start (限制在 masked_before 长度内)
clause_source    = masked_before[..fragment_end]
raw_clause_source = raw_before[..fragment_end]
completed_before = scan.masked[statement_start..cursor] 去掉当前 fragment 后的文本
```

以下上下文判断改用 `clause_source` / `raw_clause_source`：

| 上下文 | 原输入 | 新输入 | 行为变化 |
| --- | --- | --- | --- |
| DBCC 命令上下文 `dbcc_context` | `masked_before` | `clause_source` | 输入完整 `DBCC` 时保持关键字提示，空格后才列出 `CHECKDB` 等子命令 |
| DBCC WITH 上下文 `dbcc_with_context` | `masked_before` | `clause_source` | 输入完整 `WITH` 时保留 `WITH` 关键字提示，空格后才列出 DBCC 选项 |
| MSSQL `FOR SYSTEM_TIME ...` 完成判断 | `raw_before` | `raw_clause_source` | 完整 `ALL` 输入瞬间不提前切换，空格后再切换 |
| MSSQL `MERGE ... UPDATE SET ... = value` 完成判断 | `raw_before` | `raw_clause_source` | 完整值输入瞬间不提前切换，空格后再切换 |

保留基于完整文本的结构性/状态性检测（它们依赖分隔符、符号或整行语义）：

- 字符串/注释扫描 `scan_sql`、`mysql_in_line_comment`、`mysql_in_executable_comment`
- MySQL `SHOW VARIABLES LIKE '...'`、`/*+ ... */` optimizer hint、`@@` 系统变量
- MSSQL `@@` 系统变量、`G` / `GO` 批处理行
- 通配符 `*`、方括号/反引号标识符、`INSERT INTO t (` 列清单
- MSSQL `WITH (...)` / `OPTION (...)` hint 括号扫描

### 4.2 请求级上下文复用

新增：

```rust
impl CompletionEngine {
    pub fn complete_with_context(
        &self,
        sql: &str,
        cursor_byte: usize,
        context: &CompletionContext,
        config: CompletionConfig,
    ) -> Vec<Completion>
}
```

- `complete` / `complete_with_config` 保持原 API：内部提取一次 context 后调用 `complete_with_context`。
- `SqlAssist::complete` 使用已经提取的 `context` 调用 `complete_with_context`，不再二次提取。

### 4.3 静态候选缓存

- `CompletionGroups.keywords` 和 `CompletionGroups.functions` 改为 `Arc<[String]>`，支持 O(1) 共享克隆。
- 新增内部缓存：
  - `keyword_completions_arc(dialect, version)`：缓存键为 `(dialect, parse_server_version(version))`，保证版本过滤结果与 `keyword_completions` 一致。
  - `function_completions_arc(dialect)`：每个方言只构造一次。
- 对外 `keyword_completions(...) -> Vec<String>` 与 `function_completions(...) -> &'static [&'static str]` 签名保持不变。

## 5. 测试用例

新增测试文件：`crates/dbcraft-sql/tests/completion_context_improvement.rs`。

| ID | 场景 | 断言 |
| --- | --- | --- |
| TC-01 | MSSQL 逐字符输入 `d` / `db` / `dbc` / `dbcc` | 每个前缀补全结果非空；`dbcc` 结果包含 `DBCC`；`should_open_completion_on_input` 为 true |
| TC-02 | MSSQL `DBCC ` | 包含 `CHECKDB`、`CHECKALLOC`、`CHECKTABLE` |
| TC-03 | MSSQL `DBCC CHECKDB WITH`（无尾随空格） | 补全结果非空且包含 `WITH`；clause 不是 `dbcc-with` |
| TC-04 | MSSQL `DBCC CHECKDB WITH `（有空格） | clause 为 `dbcc-with`，包含 `NO_INFOMSGS` |
| TC-05 | MSSQL `SELECT * FROM t FOR SYSTEM_TIME ALL` 与带空格版本 | 无空格时 clause 不是 `mssql-from-after-source`；带空格时为 `mssql-from-after-source` |
| TC-06 | MSSQL MERGE `... UPDATE SET t.x = s.x` 与带空格版本 | 无空格时 clause 不是 `mssql-merge-after-action`；带空格时为 `mssql-merge-after-action` |
| TC-07 | `complete_with_context` 与 `complete_with_config` 对比 | MySQL / MSSQL / SQLite 代表输入得到相同补全标签、种类、替换范围；传入修改过 `needle` 的 context 时按传入 context 生效 |
| TC-08 | 关键字缓存版本过滤 | MySQL 5.7 不含 `WITH`、8.0 含 `WITH`；MSSQL 含 `TOP`、`DBCC`；SQLite 3.35 含 `RETURNING`、3.34 不含 |
| TC-09 | 原有行为回归 | `SELECT` 完整输入不消失；`ssf` 片段在三个方言下均能补全；`completion_reference` 中 DBCC 上下文用例按新规则更新 |

## 6. 验收标准

1. 新增测试文件全部通过。
2. `cargo test -p dbcraft-sql` 全部通过。
3. `cargo check -p dbcraft-app` 通过。

## 7. 实现与验证结果

- 新增测试：`crates/dbcraft-sql/tests/completion_context_improvement.rs`，9 个用例全部通过。
- `cargo test -p dbcraft-sql`：全部测试通过（26 + 9 + 34 + 25 + 12 + 17 + 21 + 16 = 160 个测试）。
- `cargo check -p dbcraft-app`：通过（exit code 0）。
- 代码改动：
  - `crates/dbcraft-sql/src/completion/core.rs`：统一提前计算 `fragment_end` / `clause_source` / `raw_clause_source`；DBCC、DBCC WITH、`FOR SYSTEM_TIME`、`MERGE ... UPDATE SET` 改用已完成文本判断；新增关键字/函数候选缓存。
  - `crates/dbcraft-sql/src/completion/mod.rs`：`CompletionGroups.keywords` / `functions` 改为 `Arc<[String]>`。
  - `crates/dbcraft-sql/src/completion/engine.rs`：新增 `complete_with_context`，`complete_with_config` 提取上下文后委托给它。
  - `crates/dbcraft-app/src/sql_assist.rs`：复用已提取的 `context` 调用 `complete_with_context`，消除重复解析。
  - `crates/dbcraft-sql/tests/completion_reference.rs`：同步 DBCC WITH 上下文测试到新规则。
