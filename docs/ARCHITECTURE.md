# DBCraft 架构

## 目标

- Windows 桌面数据库客户端：SQLite、MySQL、Percona、MariaDB、MSSQL
- 便携单文件 exe，启动快、内存低
- 最终功能对齐旧项目 `D:\Code\dbcraft` 的 `prd/FEATURE_MATRIX.md`
- 所有 egui 系依赖锁定同一小版本，通过适配层隔离，保留整体升级空间

## 分层

```text
dbcraft-app (eframe / egui)
    │
    ├─ dbcraft-sql      纯逻辑：方言、分句、掩码、安全校验、补全
    ├─ dbcraft-storage  便携配置、查询历史
    ├─ dbcraft-export   CSV / JSON / SQL / XLSX
    └─ dbcraft-core     会话 trait、值模型、驱动实现
```

多线程边界：

- UI 线程只做绘制与状态机。
- 每条查询在后台线程执行，通过 channel 把 `QueryResult` / 错误送回 UI。
- `Session::interrupt` 允许 UI 取消正在执行的语句。
- 每个查询标签持有独立物理连接，标签之间互不阻塞（与旧项目一致）。

## MVP 已实现

- `dbcraft-app`：便携数据目录、连接存储、对象树、多标签查询、设置、历史、危险语句确认
- `dbcraft-core`：SQLite / MySQL / MSSQL 会话、结果值模型、`execute` / `execute_params` / `query_params` / `execute_params_batch` / `interrupt`
- `dbcraft-sql`：SQLite/MySQL/MariaDB/MSSQL 分句、注释与字符串掩码、危险语句检测、基础补全
- `dbcraft-export`：CSV / JSON / INSERT SQL / XLSX
- `dbcraft-spike`：egui-pop-editors、egui-selectable-table、egui-snarl 三块控件的技术验证
- 执行计划：SQLite `EXPLAIN QUERY PLAN`、MySQL `EXPLAIN FORMAT=JSON` 与 MSSQL Showplan XML 已接入正式应用，`dbcraft-app/src/plan_view.rs` 用 snarl 渲染节点图
- 结果区：多语句结果纵向堆叠，每块独立导出；每个结果块用独立 egui ID 隔离控件状态，双击单元格打开文本 / BLOB 查看器；表格控件使用 `vendor/egui-selectable-table` 分叉版本，支持左侧冻结列与右侧横向滚动同步垂直滚动
- 数据库导出：`dbcraft-app/src/db_export.rs` 读取 `sqlite_schema` 生成可恢复 SQL；先建表、再写数据，最后建索引 / 触发器 / 视图，避免恢复时触发器重复写入；`table_xinfo` 用于跳过生成列
- 新建表：`create_table_sql` 在内存里校验表名 / 列名 / 类型 / 复合主键 / 自增，并按方言生成 DDL（SQLite `AUTOINCREMENT`、MySQL `AUTO_INCREMENT`、MSSQL `IDENTITY(1,1)`）；确认后用独立会话执行，刷新元数据并打开对应库 / schema 的表数据页
- 删除表 / 视图：确认弹窗后执行方言化、带库 / schema 的 `DROP TABLE/VIEW IF EXISTS`，刷新元数据，并按「连接 + 库 / schema + 名称」关闭对应表数据标签；不依赖当前查询标签的连接
- 连接配置：`ConnectionStore::export_json` 只导出名称 / 类型 / 目标 / 生产标记 / 用户 / 默认库 / TLS，不含本地 ID 和密码；`import_json` 重新分配 ID，并按「名称 + 目标」跳过重复项

查询线程模型：

```text
UI 线程 ──创建 QueryJob──> 后台线程 ──split_statements──> Session::execute
   ▲                                                        │
   └──────── channel(QueryEvent: Statement/Result/Error/Finished) ◄──┘
```

取消通过 `Session::interrupt` + 原子取消标志完成；每个标签持有独立的物理会话。

MSSQL 适配：

- `MssqlSession` 内部持有一个小型 Tokio runtime 和 `tiberius-ng` 客户端，对外仍是同步 `Session`；查询线程用 `block_on` 驱动 TDS 请求。
- 参数化 SQL 的 `?` 由 `dbcraft-sql::mssql_placeholders` 转成 `@P1...`，只替换字符串 / 注释 / 方括号标识符之外的占位符。
- 取消时用同一账号新建短连接并执行 `KILL <spid>`；取消后客户端查询返回错误，UI 标记为「已取消」。
- TDS 类型映射到 `DbValue`：整数 / 浮点 / 布尔 / 字符串 / 二进制 / decimal / 日期时间 / GUID / XML；日期时间在驱动层格式化为可读文本。
- 对象树读取当前库的 `INFORMATION_SCHEMA.TABLES` / `COLUMNS` / 主键约束，以及 `sys.indexes` / `sys.foreign_keys` 的索引和外键，按 schema 分组；表数据页使用 `ORDER BY ... OFFSET ... FETCH NEXT`，无排序时用 `ORDER BY (SELECT NULL)`。
- MSSQL 表数据支持浏览、排序、筛选、编辑、新增和删除；编辑 SQL 使用方括号标识符，批量事务控制走 `simple_query` 避免 `sp_executesql` 的 BEGIN/COMMIT 计数错误。
- 「查看 SQL」对表从 `INFORMATION_SCHEMA` 元数据生成 `CREATE TABLE`（列、类型、IDENTITY、NULL、默认值、主键），对视图执行 `OBJECT_DEFINITION(OBJECT_ID(?))`。
- 执行计划：先执行 `SET SHOWPLAN_XML ON`，再运行编辑器第一条语句取回 XML，最后 `SET SHOWPLAN_XML OFF`；这两个 SET 必须走 `simple_query`，否则 `sp_executesql` 结束后设置会失效。Showplan 解析只提取 `RelOp` 层级和物理 / 逻辑操作、估算行数、子树代价。
- MSSQL 数据库导出待接入；生成的建表 DDL 不包含索引、外键和触发器。

MySQL / Percona 适配（MariaDB 暂缓）：

- `MysqlSession` 持有一个同步 `mysql::Conn`，用 `Mutex` 串行化同一标签的查询；查询线程直接调用，不引入额外 runtime。
- 参数化 SQL 直接使用 MySQL 原生 `?` 和 `mysql::Params::Positional`；值通过 `mysql::Value` 绑定，不拼接到 SQL。
- 文本协议返回的 `Value::Bytes` 按列类型转换：整数 / 浮点解析成 `DbValue` 数字，`DECIMAL` 保持文本，字符集 63（binary）的字符串类型映射为 BLOB，其余 TEXT / JSON 映射为文本。
- 二进制协议（`exec_iter`）的 `Date` / `Time` 在驱动层格式化；小数秒宽度取列 `decimals`，`TIME` 保留超过 24 小时和负值。
- 取消用短连接执行 `KILL QUERY <connection_id>`，保留查询标签的物理连接；控制线程不阻塞 UI。
- 连接设置可选 TLS（当前接受自签名证书，适合内网测试）；密码只保存在进程内。
- 对象树读取 `information_schema.SCHEMATA` / `TABLES` / `COLUMNS` / `STATISTICS` / `KEY_COLUMN_USAGE` + `REFERENTIAL_CONSTRAINTS`，按库分组显示表、视图、列、主键、自增、索引和外键；元数据同时供编辑器补全使用。
- 表数据页复用 SQLite 的分页 / 排序 / 筛选 / 编辑流程，但标识符改用反引号，表名按库限定，乐观锁使用 MySQL 空值安全比较 `<=>`。
- MySQL 有默认值的列在新增行时留空即从 `INSERT` 列列表中省略，让数据库执行 `DEFAULT`（避免把 `CURRENT_TIMESTAMP(3)` 当成字符串写入）。
- 「查看 SQL」对表执行 `SHOW CREATE TABLE`，对视图执行 `SHOW CREATE VIEW`，提取 DDL 列显示；无需切换当前查询标签。
- `EXPLAIN FORMAT=JSON` 解析为 query block / table / operation 节点，显示访问方式、索引、扫描行数和代价；Showplan 仍待接入。

表数据编辑（SQLite / MySQL / MSSQL）：

- SQLite / MySQL / MSSQL 均只对含主键的表启用；主键列只读。
- 单元格用文本编辑，整数 / 实数按原类型解析，"NULL" 转为 NULL，BLOB 只读。
- 保存时生成方言化 SQL：SQLite `UPDATE "table" SET "col" = ? WHERE "pk" = ? AND "col" IS ?`，MySQL ``UPDATE `db`.`table` SET `col` = ? WHERE `pk` = ? AND `col` <=> ?``，MSSQL `UPDATE [schema].[table] SET [col] = ? WHERE [pk] = ? AND ([col] = ? OR ([col] IS NULL AND ? IS NULL))`；通过 `execute_params_batch` 绑定，不拼接值。
- 乐观锁同时匹配主键和被修改列的原值；任一行影响 0 行即返回 `DbError::Conflict`。MySQL 连接开启 `CLIENT_FOUND_ROWS`，保证值未变化时仍按匹配行计数。
- 一批编辑在一个事务中执行，任何冲突或 SQL 错误都会整体回滚，输入内容保留在网格中以便重试或放弃；MySQL 用 `START TRANSACTION` / `COMMIT` / `ROLLBACK`，MSSQL 用 `BEGIN / COMMIT / ROLLBACK TRANSACTION`。
- 新增行通过 `INSERT INTO ... VALUES (?, ...)`，自增 / identity 主键自动省略；SQLite / MSSQL 只有自增列时执行 `DEFAULT VALUES`，MySQL 为 `INSERT INTO ... () VALUES ()`。
- MySQL 有默认值的列在留空时从列列表省略，使用数据库默认值；其余可空列留空按 NULL 写入。
- 删除选中行通过主键 `DELETE FROM ... WHERE pk = ?`，整批放入同一事务，删除前弹确认框。
- 表数据页排序由服务端 `ORDER BY` 完成；网格列头只负责收集排序请求，不做当前页的客户端排序。
- 列级筛选在 `dbcraft-app` 生成带 `?` 的 `WHERE` 条件，按声明类型绑定值；`QueryJob::start_with_params` 调用 `Session::query_params`，所以筛选值不会拼接进 SQL。LIKE 的 `%` / `_` / `!` 会转义并使用 `ESCAPE '!'`，避免 MySQL 的默认反斜杠转义差异。

## 驱动

| 数据库 | crate | 备注 |
| --- | --- | --- |
| SQLite | rusqlite (bundled) | 已接入 MVP |
| MySQL / Percona | mysql | 查询、参数化、取消、可选 TLS、多库对象树、表数据浏览 / 编辑、SHOW CREATE、EXPLAIN JSON 已接入 |
| MariaDB | mysql | 暂缓适配（用户要求先不做） |
| MSSQL | tiberius-ng (native-tls/schannel) | 查询、取消、当前库对象树、表数据浏览 / 编辑、DDL 查看、Showplan 已接入；命名实例、多库待补 |

## UI 控件边界

- 编辑器：`egui-pop-editors` 的 `AssistProvider` 是我们的 SQL 补全入口。补全内核在 `dbcraft-sql`，不依赖 egui，便于单测和移植旧引擎。
- 执行入口：F5 执行整个编辑器脚本；Ctrl+Enter 优先执行选区，没有选区时用 `dbcraft-sql::statement_at` 按光标字符偏移定位语句。
- SQL 文件：文件路径保存在 `QueryTab.file_path`，最近文件保存在 `settings.json` 的 `recent_sql_files`（最多 10 条，不含内容）。
- 网格：`egui-selectable-table` 负责虚拟滚动、选择、复制；单元格编辑、类型校验、乐观锁提交由 `dbcraft-app` 的表格层实现。行数据第 0 列是隐藏的稳定序号，用于抵消控件内部 `HashMap` 迭代顺序，保证默认按 SQL 返回顺序展示，同时让服务端排序不会被客户端排序覆盖。
- 执行计划：`egui-snarl` 负责画布与节点 UI；`plan_view.rs` 把 SQLite 行、MySQL JSON 和 MSSQL Showplan XML 转成同一棵树。更细的成本分析和缺失索引分析在 `dbcraft-plan`（待建）。

## 版本策略

`egui 0.37` 是当前控件矩阵的交汇点：

- 0.38：egui-pop-editors 0.24 不兼容（需要 0.37），egui-snarl 也未跟上
- 0.37：编辑器、网格、节点图全部可用

升级流程：

1. 在 `Cargo.toml` 的 `[workspace.dependencies]` 统一改版本
2. 优先升级适配层 crate
3. 跑 `cargo test` 与 spike 的指标页
4. 记录 egui 破坏性变更到本文件

## 便携数据目录

运行时数据（连接配置、历史、设置）默认放在 exe 同目录的 `data/`。若目录不可写，回退到 `%LOCALAPPDATA%\DBCraft`。不写注册表；内置 Noto Sans SC 中文子集字体，不依赖系统字体也能显示中文，Windows 系统字体仅作为扩展字符回退。

## 待定

- 是否保留旧项目的对象树虚拟化方案
- MSSQL 驱动最终选型
- XLSX 导出使用 rust_xlsxwriter
- SQL 格式化：sqlformat 的 T-SQL 覆盖度需要验证，必要时移植 `sql-formatter` 的方言规则
