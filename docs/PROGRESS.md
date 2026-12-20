# DBCraft 进度

更新日期：2026-12-19

未完成功能与优先级见 [`prd/ROADMAP.md`](../prd/ROADMAP.md)。

当前阶段：**P2**（P0 / P1 已全部完成，P2 功能项已全部完成；仅剩使用自有证书实际签名与可选的 Agent 动作按钮实测；签名脚本已用临时自签名证书验证签名与时间戳流程）。已完成计划窗口多视图 / 搜索与代价阈值 / 对比 / SVG / 缺失索引 / 多语句估计与实际计划 / MSSQL `EXEC` 计划展开 / 节点属性与 DOP / 内存 / 等待；网格列隐藏 / 列固定（冻结窗格）、自适应宽度（含双击列头边界）、框选区域导出、SQLite 无主键 rowid 编辑；草稿恢复、临时表补全、模糊匹配与补全置顶；索引 / 外键 / 列属性编辑、例程新建 / 重命名 / 删除 / 调用、MSSQL 事务面板 / 状态标签 / 系统对象细分 / 高级对象 / 列排序规则与扩展属性 DDL / Agent、MySQL 用户权限与 CSV / JSON / Excel 数据导出；对象树展开状态、侧栏宽度记忆与重置、单击 / 双击分工；内嵌 Noto Sans SC 中文字体子集、基于清单的自动更新与 `scripts/release.ps1` / `scripts/sign.ps1`。已在 MSSQL 2016 与 MySQL 8.4.7 真机复验事务面板、`EXEC` 计划、元数据 / 系统对象、DDL、Agent 读取、例程重命名与用户权限导出。

## 当前状态

SQLite 可日常使用；MySQL 8.4.7 与 MSSQL 2016 已真机验证。MySQL 多库对象树、表数据浏览 / 编辑、SHOW CREATE、EXPLAIN JSON、索引外键、例程查看、含例程 / 触发器的数据库导出已接入；MSSQL 多库对象树（支持命名实例）、表数据浏览 / 编辑、DDL 查看、Showplan 计划图、例程查看、`USE` 同步、含例程 / 触发器的数据库导出已接入；服务器密码可用 Windows DPAPI 加密保存；三种数据库支持重命名表 / 清空表 / F12 转到定义；补全支持 CTE / 派生表 / 跨库 / `sys` / DBCC，片段支持自定义与 Tab 展开，对象搜索支持定义正文；连接支持搜索、最近使用排序、分组与拖拽换组；三种数据库支持新建 / 删除索引、触发器新建 / 查看 / 删除、新建视图，MySQL / MSSQL 支持 CHECK 约束与表注释，数据库导出支持仅结构 / 仅数据 / 结构 + 数据；MariaDB 暂缓。便携单文件 exe 约 19.0 MiB（含内嵌中文字体子集）。

## 已完成（按提交顺序）

1. `6e68d91` 初始化 Rust workspace，锁定 egui 0.37，验证编辑器 / 网格 / 执行计划图三块控件
2. `a5175a6` SQLite MVP：连接、对象树、查询标签、编辑器、结果网格、导出、历史、设置、表数据浏览与编辑
3. `ad57a7a` SQL 格式化、多语句结果切换
4. `7861d33` SQLite `EXPLAIN QUERY PLAN` 节点图
5. `ce50c86` 静态 CRT / LTO / strip / 图标，单文件便携 exe
6. `3e6d6e2` XLSX 导出、对象搜索、DDL 查看、默认深色主题
7. `9e450d4` 表数据新增行、删除选中行
8. `f3ee294` clippy 清理
9. `ac0d77f` MSRV 对齐 1.95、系统主题跟随、计划连线测试
10. `cdc25d1` 多语句结果纵向堆叠、单元格查看器、表数据服务端排序、单事务乐观锁
11. `811d7d2` SQL 文件打开 / 保存 / 另存为 / 最近文件、Ctrl+Enter 执行选区或光标语句
12. `bf045ea` 表数据列级类型化筛选，参数化 WHERE，LIKE 转义
13. `b1c837d` SQLite 数据库导出为可恢复 SQL（结构 + 数据 + 索引 / 触发器 / 视图）
14. `2e35ae2` 基础新建表设计器：列编辑、主键 / 自增 / NOT NULL / 默认值、DDL 预览
15. `24b9473` 连接重命名 / 复制 / 测试 / 配置导入导出
16. `f738801` 对象树删除表 / 视图（确认弹窗、刷新元数据、关闭表数据标签）
17. `54ab315` MSSQL 查询接入：tiberius-ng、类型映射、参数化、KILL 取消、连接窗口、每标签方言
18. `600756a` MySQL 查询与当前库对象树接入：mysql crate、可选 TLS、参数化、类型映射、CLIENT_FOUND_ROWS、KILL QUERY 取消、information_schema 元数据、结果网格 ID 隔离
19. `3697b1b` MySQL 表数据浏览与编辑：反引号方言、LIMIT/OFFSET 分页、服务端排序 / 筛选、`<=>` 乐观锁、自增主键与默认值处理、批量事务回滚
20. `ce1dd27` MySQL 查看 SQL：`SHOW CREATE TABLE` / `SHOW CREATE VIEW`，复用 DDL 窗口并标明结构来源
21. `b764144` MySQL 多库对象树：读取所有非系统 schema，按库分组表 / 视图；表数据、预览、DDL、插入、删除、编辑 SQL 全部按库限定
22. `4319048` MySQL `EXPLAIN FORMAT=JSON` 计划图：query_block / table / operation 节点，显示访问方式、索引、扫描行数与代价
23. `8fbfa64` MySQL 索引 / 外键元数据：STATISTICS、KEY_COLUMN_USAGE、REFERENTIAL_CONSTRAINTS，对象树显示索引列、唯一性、外键目标与 ON DELETE / UPDATE 规则
24. `9dcfe46` MSSQL 对象树与只读表数据：INFORMATION_SCHEMA 按 schema 分组表 / 视图 / 列 / 主键，表数据使用 OFFSET / FETCH 分页、服务端排序和筛选
25. `abb1530` MSSQL 表数据编辑：方括号标识符、NULL 安全乐观锁（重复原值参数）、identity 主键省略、`simple_query` 事务控制
26. `40b98e2` MSSQL DDL 查看：从 INFORMATION_SCHEMA 生成 CREATE TABLE，视图使用 OBJECT_DEFINITION，复用 DDL 窗口
27. `45a73f8` MSSQL 索引 / 外键元数据：sys.indexes / index_columns、sys.foreign_keys / foreign_key_columns，对象树显示索引列、唯一性、外键目标与规则
28. `8d57c2b` MSSQL Showplan XML 计划图：`SET SHOWPLAN_XML ON` 走 simple_query，解析 RelOp 层级并显示物理 / 逻辑操作、估算行数和子树代价
29. `651a839` 对象树连接搜索：按连接名称、地址或数据库类型过滤
30. `ef1b2ce` MySQL / MSSQL 新建表：方言化 DDL、AUTO_INCREMENT / IDENTITY、库 / schema 限定、通过连接配置执行并自动打开表数据
31. `591a304` MySQL / MSSQL 删除表 / 视图：方言化带库 / schema 的 `DROP ... IF EXISTS`，按库和名称关闭表数据标签
32. `f8fb749` 连接最近使用排序：打开查询标签时写入 `last_used`，对象树按最近使用降序排列
33. `829b461` 结果 INSERT SQL 按方言导出：SQLite 双引号 / MySQL 反引号 / MSSQL 方括号，MSSQL BLOB 使用 `0x...`
34. `194edda` MSSQL 批作用域语句改走 `simple_query`：`SET IDENTITY_INSERT` 与 `CREATE VIEW` 不再被 `sp_executesql` 截断作用域或拒绝
35. `943f312` MySQL / MSSQL 数据库导出：后台线程 + 临时文件原子替换；MySQL 使用 `SHOW CREATE`、跳过生成列、去掉视图 `DEFINER`、按默认库或对象树指定库导出；MSSQL 保留 IDENTITY、计算列、索引、外键与视图定义
36. `7d845fa` MSSQL 脚本分句：`CREATE / ALTER VIEW / PROCEDURE / FUNCTION / TRIGGER` 定义体内的分号不再拆开，按 `GO` 保持为单个批
37. `40010a3` MySQL / MSSQL 例程与触发器导出：MySQL 使用 `SHOW CREATE FUNCTION / PROCEDURE / TRIGGER` 并以 `DELIMITER ;;` 包裹；MSSQL 从 `sys.objects` 读取函数、存储过程、触发器定义并按函数 → 视图 → 存储过程 → 触发器顺序写出
38. `5650296` 连接分组：`ConnectionProfile` / 连接导出 JSON 增加 `group`；SQLite 右键「分组…」、MySQL / MSSQL 连接窗口增加分组字段；对象树按分组折叠，未分组连接排在最后，搜索也匹配分组名
39. `3e74e00` 索引管理：表右键「新建索引…」实时预览方言化 SQL；索引行右键「删除索引…」二次确认；SQLite 读取 `PRAGMA index_list` 显式索引，主键 / 约束索引标记为不可删除
41. `1e97b20` 列管理：表右键「添加列…」/「删除列…」，方言化 `ALTER TABLE ... ADD / ADD COLUMN` 与 `DROP COLUMN`，默认值原文拼接，执行后刷新对象树
42. `7093c58` 列重命名：表右键「重命名列…」选择列并预览 SQL；SQLite / MySQL 使用 `RENAME COLUMN`，MSSQL 使用 `sp_rename`，执行后刷新对象树并关闭旧数据标签
43. `b45fa17` 修改列类型：表右键「修改列类型…」选择列后自动填入当前类型；MySQL `MODIFY COLUMN` 保留 NOT NULL / 默认值 / AUTO_INCREMENT，MSSQL `ALTER COLUMN`，SQLite 提示需重建表
44. `54bb2a0` 系统数据库开关：设置新增「显示系统数据库（MySQL）」；开启后 `information_schema` / `mysql` / `performance_schema` / `sys` 也进入对象树，切换时自动刷新所有服务器连接元数据
45. `aed4399` 外键管理：表右键「新建外键…」填写名称 / 本地列 / 引用表 / 引用列 / ON DELETE / ON UPDATE 并预览 SQL；外键行右键「删除外键…」；SQLite 通过 `PRAGMA foreign_key_list` 显示外键，编辑提示需重建表
46. `7c8d95b` 表注释：MySQL `ALTER TABLE ... COMMENT`；MSSQL 读取 / 写入 `MS_Description` 扩展属性，存在则更新、否则新增、留空删除；SQLite 提示不支持
40. `baa5a3f` MySQL 事件（EVENT）导出：读取 `information_schema.EVENTS`，`SHOW CREATE EVENT` 取第 4 列定义，去掉 `DEFINER` 并用 `DELIMITER ;;` 包裹
47. 触发器查看与删除：SQLite 读 `sqlite_schema` 并从定义头部解析时机 / 事件，MySQL 读 `information_schema.TRIGGERS`，MSSQL 读 `sys.triggers` / `sys.trigger_events`；对象树表节点下显示「触发器 (n)」，右键「查看定义」用 `sqlite_schema.sql` / `SHOW CREATE TRIGGER` / `OBJECT_DEFINITION` 打开只读 SQL 窗口，「删除触发器…」确认后执行方言化 `DROP TRIGGER`
48. CHECK 约束：MySQL 读 `TABLE_CONSTRAINTS` + `CHECK_CONSTRAINTS`，MSSQL 读 `sys.check_constraints`；对象树显示「CHECK 约束 (n)」与表达式；表右键「新建 CHECK 约束…」实时预览 `ALTER TABLE ... ADD CONSTRAINT ... CHECK (...)`，约束行右键「删除 CHECK 约束…」；MySQL `DROP CHECK`、MSSQL `DROP CONSTRAINT`，SQLite 提示需重建表
49. 新建视图：连接右键「新建视图…」打开名称 + `SELECT` 定义窗口并实时预览；MySQL 库分组右键可在指定库创建；SQLite / MySQL / MSSQL 分别生成 `CREATE VIEW "name" AS ...` / 带库限定 / 带 schema 限定并执行，创建后刷新对象树
50. 新建触发器：表右键「新建触发器…」填写名称、时机（按方言过滤：SQLite BEFORE / AFTER / INSTEAD OF，MySQL BEFORE / AFTER，MSSQL AFTER / INSTEAD OF）、事件和触发器体，实时预览并执行；SQLite 自动包裹 `BEGIN ... END`，MySQL 使用 `FOR EACH ROW`，MSSQL 使用 `AS BEGIN ... END`，创建后刷新对象树
51. 数据库导出模式：连接 / 库分组右键先打开「导出数据库 SQL」选择仅结构、仅数据或结构 + 数据；三种导出器按模式跳过数据或结构段，仅数据保留 `USE`；同时 MSSQL 生成的建表 DDL 补上 `CONSTRAINT ... CHECK (...)`
52. 拖拽换组：连接标题使用 egui 拖拽载荷，拖到分组标题或组内连接上即写入目标分组并保存连接配置；分组标题和连接标题都接受释放
53. 小改进：查询历史双击条目在新标签打开 SQL；表菜单新增「复制限定名」，按方言复制带库 / schema 的标识符
54. 拖入打开 SQL：读取 egui 拖放文件路径，`.sql` / `.txt`（大小写不敏感）直接打开到新标签，其它扩展名忽略
55. 标签重命名：双击标签打开重命名窗口，留空恢复「查询 N」；标题继续随未保存状态显示星号
56. Ctrl+W 关闭当前查询标签，与标签上的 × 走同一关闭流程（取消运行中的任务、修正激活标签）
57. 连接右键新增「复制地址」，直接复制连接目标（SQLite 路径或 `host:port`）
58. 查询历史条目右键新增「复制 SQL」
59. 清空查询历史改为二次确认，确认后写入历史文件并提示状态
60. 对象树连接搜索框按 Esc 清空
61. 例程对象树：`Metadata` 增加 `routines`，MySQL 读取 `information_schema.ROUTINES`，MSSQL 读取 `sys.objects`（P / PC / FN / IF / TF / FS / FT）；MySQL / MSSQL 对象树按库 / schema 显示「存储过程」与「函数」，双击或右键「查看定义」使用 `SHOW CREATE PROCEDURE / FUNCTION`、`OBJECT_DEFINITION` 打开只读 SQL 窗口，并支持复制名称 / 限定名
62. 转到定义：编辑器光标放在表、视图、存储过程、函数、列名上按 F12，按当前库 / schema 优先匹配并打开对应 DDL / 例程定义；找不到时在状态栏提示
63. 重命名表：表右键「重命名表…」实时预览 SQLite `ALTER TABLE ... RENAME TO`、MySQL `RENAME TABLE`、MSSQL `sp_rename`，执行后刷新对象树并关闭旧表数据标签
64. 清空表：表右键「清空表…」二次确认后执行 MySQL / MSSQL `TRUNCATE TABLE`、SQLite `DELETE FROM`，并自动重新加载已打开的表数据页
65. MSSQL 命名实例：`MssqlConfig` 增加 `instance`，启用 tiberius `sql-browser-tokio` 通过 SQL Browser 解析实例端口；连接窗口新增「实例」字段，`ConnectionProfile` / 连接配置导入导出保留实例名
66. MSSQL 多库对象树：读取 `sys.databases` 中在线且 `HAS_DBACCESS` 的数据库（默认排除 `database_id <= 4` 的系统库），逐个 `USE` 加载表、视图、列、索引、外键、CHECK、触发器与例程；对象树按「数据库 → schema → 表 / 视图 / 例程」分组，表数据、预览、DDL、例程与触发器使用数据库 / schema 限定名；跨库表数据页已真机验证
67. MSSQL `USE` 同步：查询线程识别成功的 `USE <db>` 语句，更新连接当前库、配置与对象树，并在状态栏提示
68. 密码持久化：连接窗口新增「保存密码」，使用 Windows DPAPI 按当前用户加密后写入 `connections.json`；启动时解密并装载到 `server_configs`，导出连接配置不包含密码；取消勾选会清除已保存密码
69. 上下文补全：扫描当前语句中的 FROM / JOIN / UPDATE / INTO 引用表，未限定列只从这些表推荐；支持别名、方括号 / 反引号 / 双引号限定名，列候选显示「表 · 类型」
70. SQL 片段：每种方言扩充为 14 条内置片段，覆盖 SELECT / INSERT / UPDATE / DELETE / JOIN / CTE / CASE / 索引 / 视图 / upsert / 事务，MSSQL 使用 TOP，MySQL / SQLite 提供各自的 upsert 模板
71. 对象搜索扩展：跨连接搜索表、视图、存储过程、函数和触发器名称；结果显示方言化限定名与类型，表可查询 / 打开表数据 / 查看 SQL，视图、例程和触发器可查看定义；支持按连接名、类型和限定名过滤
72. 编辑已有视图定义：视图右键「编辑视图定义…」读取当前 DDL 并解析出 SELECT 体；SQLite 在事务中 `DROP + CREATE`，MySQL 使用 `CREATE OR REPLACE VIEW`，MSSQL 使用 `CREATE OR ALTER VIEW` 并切换到视图所在库；保存后刷新对象树
73. 表数据多行粘贴与撤销 / 重做：编辑模式下聚焦单元格后粘贴 Excel / TSV 文本，从当前单元格向右下填充矩形，自动跳过主键与 BLOB 列并提示粘贴单元格数；编辑栈把连续输入按 900ms 合并为一步，粘贴与单元格编辑各成一步，工具栏按钮与 `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` 可撤销 / 重做，撤销只改本地缓冲、不写数据库；「放弃修改」和保存成功会清空撤销栈
74. 实际执行计划：工具栏新增「实际计划」，MySQL 执行 `EXPLAIN ANALYZE` 并把缩进文本解析为节点树，MSSQL 打开 `SET STATISTICS XML ON` 后真正执行语句并从所有结果集中提取 Showplan XML，`RunTimeCountersPerThread` 的真实行数 / 执行时间 / 执行次数附加到对应节点；执行前弹出确认，提示语句会真正执行且不能自动回滚；SQLite 明确提示没有实际计划
75. 导出流式写入、取消与按对象选择：`Session::for_each_row` 为 SQLite / MySQL / MSSQL 提供驱动级逐行读取，导出器每 500 行生成一批 INSERT 并立即写入临时文件；状态栏显示当前对象、对象进度、累计行数与「取消导出」按钮，取消 / 失败时删除临时文件；导出窗口新增表 / 视图 / 例程 / 触发器分组勾选与全选 / 全不选，SQLite 触发器名称从 `sqlite_schema` 读取；连接级导出所有库时保持全量
76. SQLite 重建表：表右键「重建表…」解析 `CREATE TABLE` 的括号内定义与 `WITHOUT ROWID` / `STRICT` 等表选项，允许直接修改列类型、外键、CHECK 或删除约束；执行时在单事务内创建唯一临时表、按同名可复制列 `INSERT ... SELECT`、删除旧表、改名，并按原定义重建索引与触发器；期间关闭外键检查并启用 `legacy_alter_table`，失败整体回滚；保留数据行数会写入状态栏，打开的表数据页会刷新列定义并重新查询
77. 对象搜索键盘导航：通过 Ctrl+Shift+F / 菜单打开时自动聚焦搜索框，↑ / ↓ 移动选中项并在列表中高亮，Enter 查询表 / 视图或打开例程 / 触发器定义，双击结果行执行同一默认动作；鼠标点击结果行也会更新选中项
78. 上下文补全扩展：解析 WITH CTE（显式列名、`*` 与 `table.*` 展开、表达式别名）和 `FROM / JOIN (SELECT ...) alias` 派生表并推断输出列；`db.` / `schema.` 限定符列出命名空间内的表；MSSQL `sys.` 提供系统视图及常用列，`DBCC` 后提供 CHECKDB / CHECKTABLE / FREEPROCCACHE 等命令
79. 自定义 SQL 片段：设置窗口可增删短码与片段体，支持 JSON 数组导入 / 导出；内置片段加入 `{{cursor}}` 跳转点；输入短码按 Tab 展开，`{{selection}}` 插入选中文本，多个 `{{cursor}}` 依次 Tab 跳转，编辑后按文本长度差校正剩余跳转点；完成列表同时包含自定义片段
80. 对象定义正文搜索：对象搜索窗口新增「搜索定义正文」，350ms 防抖后在后台线程按连接查询 SQLite `sqlite_schema`、MySQL `information_schema.VIEWS / ROUTINES / TRIGGERS`、MSSQL `sys.sql_modules / sys.triggers`；结果附命中上下文片段，可直接查询或打开定义
81. 执行计划视图与分析：计划窗口支持节点图 / 树 / 原始 / 表格四种视图；搜索框在节点图中高亮命中、树视图只保留命中及祖先、表格按详情过滤；点击任意节点的标题或表格行显示完整节点文本、代价与占比；可复制原始计划或保存为文件；解析 `cost:` / `cost=` 计算相对代价占比，MSSQL 显示 parallel 标记，实际计划继续显示真实行数 / 时间
82. 查询超时：设置窗口新增「查询超时（秒，0 表示不限）」；`QueryJob` 启动看门狗线程，到点后设置取消标志并调用 `Session::interrupt`（MySQL `KILL QUERY`、MSSQL `KILL`、SQLite interrupt），worker 收到结果后按超时标记返回「查询超时（已取消）」；普通取消仍显示「已取消」
83. 计划缺失索引与不支持语句说明：解析 MSSQL Showplan XML 的 `MissingIndexes`（`MissingIndexGroup Impact`、`Equal` / `Inequality` / `Include` 列），在计划窗口顶部显示表名、预计提升与可复制的 `CREATE NONCLUSTERED INDEX ... INCLUDE (...)` 建议；执行计划 / 实际计划前按关键字识别不支持的语句并给出原因（MySQL CALL / DDL / SHOW、MSSQL SET / USE / EXEC 与实际计划 DDL、SQLite PRAGMA / DDL、已是 EXPLAIN 等）
84. 结果网格列工具与选中行导出：网格顶部新增「列 x/y」菜单可隐藏 / 恢复任意列（编辑模式下禁用，至少保留一列），隐藏与宽度按列名在刷新 / 重跑后保留；「自适应列宽」按钮与表头右键「自适应此列宽」按表头与前 200 行内容计算宽度（50–520 px）；结果块导出菜单新增「导出选中行」，仅导出包含选中单元格的整行（CSV / JSON / INSERT SQL / Excel）
85. 临时表 / 表变量补全：`dbcraft-sql` 解析脚本内 `CREATE TABLE #t (...)`、`CREATE TEMP / TEMPORARY TABLE [IF NOT EXISTS] t (...)`、`SELECT ... INTO #t FROM ...` 与 `DECLARE @t [AS] TABLE (...)`，支持列类型与括号长度、跳过约束、`SELECT INTO` 用输出列推断；`#t.` / `@t.` / 别名限定可补全列，`FROM` 后列出「临时表」/「表变量」候选，表变量插入保持 `@t` 不加引号；标识符扫描支持 `#` / `@` 前缀
86. 草稿自动保存 / 崩溃恢复：打开的非空查询标签在编辑器版本、脏标记、标题或路径变化并静默 500ms 后写入数据目录 `drafts.json`（不保存表数据页）；启动时按原连接 ID（连接已被删除则回退首个连接）、标题、文件路径恢复标签，文件标签保留未保存星号；存储层新增 `DraftStore` / `QueryDraft` 与兼容旧格式的 serde 默认值
87. 计划 SVG 导出与更完整的节点计数器：计划窗口新增「导出 SVG…」，按树层级排布节点框、绘制曲线连线并转义节点文本；MSSQL Showplan 解析 `EstimateCPU` / `EstimateIO`，实际计划计数器补充 `ActualRowsRead`、`ActualCPUms`、`ActualLogicalReads`、`ActualPhysicalReads`，并兼容 `ActualElapsedms` 作为耗时字段
88. 例程管理：连接菜单 / MySQL 库分组菜单新增「新建存储过程…」「新建函数…」，填写名称、参数、返回类型与过程体并预览 MySQL / MSSQL `CREATE PROCEDURE / FUNCTION`；例程右键新增「生成调用 SQL」（MySQL `CALL`、MSSQL `EXEC`，函数生成 `SELECT ... AS result`）与「删除…」二次确认（`DROP PROCEDURE / FUNCTION IF EXISTS`，执行后刷新对象树）；SQLite 明确提示不支持
89. MSSQL 索引高级属性、同义词导出与完整表 DDL：`IndexMeta` 增加 `included` / `filter`，MSSQL 元数据查询读取 `is_included_column` 与 `filter_definition`，导出与「查看 SQL」生成 `INCLUDE (...)` / `WHERE ...`；数据库导出追加 `sys.synonyms` 的 `CREATE SYNONYM ... FOR ...`；MSSQL 表「查看 SQL」组合 `CREATE TABLE`、非主键索引、外键并通过 `OBJECT_DEFINITION` 追加触发器定义
90. 计划对比：`PlanView` 提供 `snapshot` / `compare` / `set_comparison`，每个查询标签保存上一次成功计划的快照；再次生成计划或实际计划时计划窗口顶部显示「与上次计划对比」区块，列出总代价变化、新增 / 删除节点与节点代价变化，结构一致时显示「与上次计划一致」
91. 无主键 SQLite 表 rowid 编辑：打开 SQLite 表时若没有主键，依次探测 `rowid` / `_rowid_` / `oid`（跳过已被同名列占用的名称并验证可查询），表数据 SQL 变为 `SELECT *, <rowid>`，网格通过 `hide_column` 自动隐藏该列并用它作为乐观锁主键与删除键；工具栏提示「无主键：使用隐藏的 rowid 定位行」；重建表后主键出现时清除 rowid 标记
92. 补全候选匹配与使用频率排序：`CompletionEngine` 支持前缀 / 包含 / 单词与驼峰首字母 / 顺序子序列四级匹配，按 `Catalog` 外的词频表在同级同类型内降序排序；应用从查询历史统计标识符词频（`mask_sql` 忽略字符串与注释，最近 20 条权重 ×3），创建查询标签时通过 `SqlAssist::new_with_usage` 注入
93. MSSQL 事务面板：查询标签工具栏为 MSSQL 增加「开始事务」按钮，开启后在当前标签的持久连接上执行 `BEGIN TRANSACTION` 并显示「事务中」及「提交」/「回滚」按钮（分别执行 `COMMIT / ROLLBACK TRANSACTION`）；查询运行中按钮禁用，状态与 `QueryTab::in_transaction` 同步
94. MSSQL 数据库状态展示：`Metadata` 新增 `database_status`，加载 MSSQL 元数据时查询 `sys.databases` + `sys.database_mirroring` + 可用性组 DMV（失败回退到只含基础字段的查询），把镜像角色 / 状态、可用性组与同步状态、只读、非在线状态翻译为「主体，已同步」「可用性组 AG1，同步中」「只读」等标签并显示在对象树数据库标题后
95. 索引编辑：`IndexDraft` 增加 `original_name` / `included` / `filter`，索引右键「编辑索引…」预填名称、列、唯一性与 MSSQL `INCLUDE` / 筛选条件并实时预览；保存时先执行方言化 `DROP INDEX` 再按新定义 `CREATE INDEX`（MSSQL 附加 `INCLUDE (...)` 与 `WHERE ...`），成功后刷新对象树并提示重命名 / 更新
96. 外键编辑：`ForeignKeyDraft` 增加 `original_name`，外键右键「编辑外键…」预填名称、本地列、引用表 / 列与 ON DELETE / UPDATE（元数据中的下划线动作转为空格），保存时先执行方言化删除旧外键再执行 `ALTER TABLE ... ADD CONSTRAINT ... FOREIGN KEY ...`，成功后刷新对象树并提示重命名 / 更新
97. 执行计划节点属性与成本过滤：MSSQL Showplan 扫描器解析 `Predicate` 的 `ScalarString`、`SeekPredicates` 的 `ColumnReference` / `ScalarOperator` 与 `OutputList` 输出列并追加到节点详情；解析 `QueryPlan` 的 DOP / 编译信息、`MemoryGrantInfo`、`QueryTimeStats` 与 `WaitStats` 显示在「计划属性 / 等待」；计划窗口新增「代价 ≥」阈值，树 / 表格隐藏低代价节点、节点图变暗低代价节点
98. 多语句估计计划：`explain_statement` 统一三种引擎的单条语句计划生成，`build_plan` 遍历脚本内全部语句分别生成计划并收集每条错误（单条语句保持原错误文案）；计划窗口多语句时显示「语句」下拉框切换，`previous_plans` 按语句下标保存快照以分别进行计划对比；实际计划仍只针对第一条语句
99. 对象树展开状态与侧栏宽度记忆：设置新增 `collapsed_tree_nodes` 与 `sidebar_width`，连接、分组、数据库、schema 标题点击切换后记录 `-key` / `+key` 覆盖状态并在重启后恢复默认展开；接口宽度拖动结束时保存到 `settings.json`
100. 列属性编辑：`ColumnMeta` 增加 `comment` 字段，MySQL 读取 `COLUMN_COMMENT`、MSSQL 读取列级 `MS_Description`，对象树列后显示注释；列右键「编辑列属性…」修改默认值、注释与 MySQL 位置（第一位 / 指定列之后），实时预览 SQL；MySQL 生成完整 `MODIFY COLUMN`，MSSQL 用动态 SQL 删除 / 重建默认约束并增删改扩展属性，SQLite 提示使用重建表
101. SQL Server Agent：MSSQL 连接菜单新增「SQL Server Agent…」窗口，读取 `msdb.dbo.sysjobs` 作业列表与 `sysjobhistory` 最近 20 条历史，显示描述、启用状态与成功 / 失败等状态译文；支持启停、启用 / 禁用与复制 `sp_update_job` 脚本；SQL 生成、转义与结果解析由单测覆盖，待 MSSQL Agent 真机验收
102. MySQL 用户与权限导出：`db_export::write_mysql_users` 查询 `mysql.user`（跳过 `mysql.sys` / `mysql.session` / `mysql.infoschema` / `debian-sys-maint`），为每个账号执行 `SHOW CREATE USER` 与 `SHOW GRANTS FOR` 并写出带分号的语句和 `FLUSH PRIVILEGES;`；MySQL 连接菜单新增「导出用户与权限…」保存为 SQL 文件
103. 数据库数据导出格式：导出数据库窗口新增 SQL / CSV / JSON / Excel 格式选择；非 SQL 格式复用所选表 / 视图（重新解析 `DataExportTable` 的库 / schema 限定名），单个对象写一个文件、多个对象选择目录并按表名写文件，后台线程执行并复用进度 / 取消状态栏；对象选择在非 SQL 格式下隐藏例程与触发器分组
104. 导出选中区域：结果网格新增 `selected_cells` / `selected_cell_count`，按框选单元格实际所在列与可见列顺序截取数据并跳过隐藏列；结果块导出菜单改为「导出选中区域」，CSV / JSON / INSERT SQL / Excel 只写出框选区域内的行列
105. 例程重命名：例程右键新增「重命名…」，实时预览 SQL；MSSQL 用 `sp_rename` 并切换到例程所在库，MySQL 打开窗口时读取 `SHOW CREATE` 定义、重写定义头中的例程名，执行时先创建新名称例程再删除旧例程（创建失败不会丢失原例程），成功后刷新对象树
106. 多语句实际计划：实际计划确认弹窗列出脚本内全部将真正执行的语句（最多预览 5 条），逐条调用引擎 `actual_plan` 生成计划并按语句分别保存、对比上次快照，单条不支持或失败时继续其余语句并把错误汇总显示在计划窗口
107. MSSQL `EXEC` 存储过程计划展开：`Session` 新增 `estimated_plans` / `actual_plans`，MSSQL 通过 `simple_query` 收集 `SHOWPLAN_XML` / `STATISTICS XML` 全部结果集中的 Showplan XML 文档；估计与实际计划把 `EXEC` / `EXECUTE` 存储过程内部语句的多个 Showplan 合并解析为多个根节点，不再直接拒绝 `EXEC`；MySQL `CALL` 仍提示需分析过程内 SQL
108. MSSQL 系统对象细分：关闭「显示系统数据库」时，MSSQL 对象查询排除 `sys` schema 的表 / 视图（`TABLE_SCHEMA <> 'sys'`）与例程（`o.is_ms_shipped = 0 AND s.name <> 'sys'`），加载后再从结果剔除 `sys` schema；开启开关时系统库与 `sys` 对象一并显示
109. MSSQL 列排序规则与扩展属性 DDL：`ColumnMeta` 新增 `collation` 并读取 `COLLATION_NAME`，建表 DDL 输出 `COLLATE`；`mssql_extended_property_ddl` 将表 / 列 `MS_Description` 注释生成为 `EXEC sys.sp_addextendedproperty` 语句并加入「查看 SQL」与数据库导出
110. 补全置顶：设置新增 `pinned_completions` 与「补全置顶」列表，可增删 / 编辑名称；`CompletionEngine` 新增 `set_pinned`，置顶候选（忽略大小写）排序优先于匹配分级、类型与词频，保存后对新标签的补全生效
111. 对象树单击 / 双击分工与宽度重置：表 / 视图行使用 `CollapsingState` 自定义表头，展开箭头独立切换子对象；单击表名打开查询预览、单击视图名打开 `查看 SQL` 定义窗口、双击表名打开表数据；双击对象树侧栏分隔线恢复默认宽度 270 并把宽度写回设置
112. 双击列头边界自适应列宽：`create_header` 检测表头单元格右边界附近双击并设置 `ColumnAction::AutoFit`，与按钮和右键菜单共用同一套 200 行采样宽度计算
113. 内嵌中文字体子集：从 Noto Sans SC Regular 生成子集（ASCII、拉丁补充、常用标点 / 箭头、GB2312 符号与 6763 个汉字、源码中全部非 ASCII 字符，2.2 MB）并附 OFL 1.1 许可；`fonts.rs` 用 `include_bytes!` 内嵌并优先注册，Windows 上如存在 Deng / SimHei / SimSun 仍作为扩展字符回退
114. 自动更新：新增 `update.rs`（URL 解析、语义版本比较、JSON 清单解析、WinHTTP 下载、PowerShell 自替换脚本）；设置新增「更新清单地址」与「启动时自动检查更新」，帮助菜单与设置提供「检查更新…」窗口展示最新版本、更新说明与发布页，可后台下载新 exe 到 `updates/` 并「安装并重启」；本地 HTTP 清单与下载逻辑有单测覆盖
115. 发布与签名脚本：新增 `scripts/sign.ps1`（查找 signtool.exe，支持 PFX 或证书指纹，SHA256 时间戳签名并 verify）与 `scripts/release.ps1`（构建 release、按环境变量自动签名、输出大小与 SHA256）；未配置证书时给出警告并继续输出便携 exe
116. 结果网格列固定：将 `egui-selectable-table` 仓库内分叉到 `vendor/egui-selectable-table` 并新增 `show_ui_with` / `frozen_columns` / `frozen_width`，左侧冻结窗格不参与横向滚动、隐藏其滚动条并与右侧滚动窗格同步垂直偏移；网格工具条新增「固定前 N 列」控件（0 到可见列数减一），冻结状态在重跑 / 隐藏列后保留，隐藏列后自动收紧；数据库表页与结果网格共用同一实现
117. 真机复验与修复：MSSQL 的 `BEGIN / COMMIT / ROLLBACK TRANSACTION` 改走 `simple_query`，修复 `sp_executesql` 触发事务计数错误 266；系统对象开关开启时例程改为查询 `sys.all_objects` 以加载系统例程；Showplan 解析 `Object` 的表 / schema / 索引并附加到节点详情；MySQL 例程重命名与用户权限导出、MSSQL 事务 / EXEC 计划 / 元数据与系统对象 / 排序规则与扩展属性 DDL / Agent 作业与历史读取通过新增的 3 个 ignored 真机测试在 MSSQL 2016 与 MySQL 8.4.7 上验证
118. SQL Server Agent 动作真机测试：新增需同时设置 `DBCRAFT_LIVE_AGENT=1` 的 ignored 测试，在 msdb 创建临时作业并验证 `sp_update_job` 启用 / 禁用后自动删除；启动按钮在测试服务器上因 SQLServerAgent 服务未运行返回预期错误并被跳过，清理确认无残留作业
119. 签名脚本回退：`scripts/sign.ps1` 未找到 `signtool.exe` 时改用 PowerShell `Set-AuthenticodeSignature`（支持 PFX 与证书存储指纹，仍做 SHA256 签名、时间戳与状态校验）；使用临时自签名证书验证 PFX / 指纹两条路径均完成签名并附带时间戳，未受信任根证书按预期被校验拒绝（测试后清理临时证书与签名产物）
120. 开发环境迁移：Rust / Cargo 移至 `D:\Program Files\Rust` 并写入当前用户 `PATH`、`RUSTUP_HOME`，`CARGO_HOME` 仍指向项目 `.toolchain\cargo` 保留依赖缓存；MinGW 链接器加入当前用户 `PATH`；`.cargo/config.toml` 固定 GNU 目标，新终端可直接 `cargo run / test`，`scripts/env.ps1` 与 README 同步更新
121. 项目重命名与迁移：项目、workspace crate、二进制与显示名统一为 DBCraft（`dbcraft-app` / `dbcraft-core` / `dbcraft-export` / `dbcraft-spike` / `dbcraft-sql` / `dbcraft-storage`、`dbcraft.exe`、窗口标题与版本资源、导出头与默认文件名、`DBCRAFT_*` 环境变量及 `.env.example` / `.env.local` 键名、数据回退目录 `%LOCALAPPDATA%\DBCraft`）；项目目录迁移到 `D:\Code\dbcraft-rust`，用户环境变量 `CARGO_HOME` 与 PATH 同步更新；workspace 测试、release 构建与 smoke 启动通过
122.1 开发环境全局化：原项目 `.toolchain` 下的 `cargo`（`CARGO_HOME`）、`msys64`（MinGW GCC）、`7zip` 迁至 `D:\Program Files\Rust`，安装包残留删除；用户环境变量 `CARGO_HOME` 与 `PATH` 改为全局路径；新增机器级 `D:\Program Files\Rust\env.ps1`，项目 `scripts/env.ps1` 改为 dot-source 它并仅保留 `CARGO_TARGET_DIR` / GNU 目标等项目配置，README 与 `.gitignore` 同步更新。
122. UI 主题对齐旧版项目：引入 `egui-pop-core` 安装成对深色 / 浅色主题（`pop-dark` / `pop-light`），用旧项目 `D:\Code\dbcraft` 的 `styles.css` 变量覆盖表面 / 边框 / 文本 / 强调色 / 语义状态色及 SQL 编辑器与语法高亮 token，修复浅色主题下编辑器仍为黑色的问题；中文字体通过 egui-pop 字体注册作为 `sans-serif` / `monospace` 回退；顶栏新增品牌、主按钮「＋ 新建连接」与搜索 / 历史 / 设置快捷按钮，标签页按方言显示彩色圆点，「执行」按钮改为青色主操作，对象树增加系统对象开关，状态栏增加连接状态点
123. 数据库导入（TDD，PRD：`prd/DATABASE_IMPORT.md`）：新增 `dbcraft-import` crate，支持 SQLite / MySQL / MSSQL 导出格式 SQL 脚本导入（方言检测、跳过 `USE` / `CREATE DATABASE`、MySQL 库限定 INSERT 重写、SQLite 触发器体分号保护、失败回滚与 `PRAGMA foreign_keys` 恢复）、CSV / JSON / XLSX 解析与类型推断（BOM、引号 / 换行、NULL 与空串区分、共享字符串 / 布尔 / 混合数值、表头校验）、跨数据库表复制（类型映射矩阵、主键 / NOT NULL / 自增 / 计算列跳过、流式 `for_each_row`、参数化 INSERT、事务回滚、MSSQL `SET IDENTITY_INSERT`）；支持新建表同名报错 / 跳过 / 覆盖重建与追加已有表按列名映射；应用层在连接 / 数据库右键新增「导入数据…」弹窗（文件 / 跨库源表选择、目标库 / schema、模式与选项校验）、后台进度 / 取消与元数据刷新；只读连接阻止导入，MSSQL `USE` 改走 `simple_query`；新增 58 个 `dbcraft-import` 集成测试、app 导入 UI / 调度测试与 SQLite 导出 → 导入闭环测试，`cargo test --workspace` 全部通过

## 当前能力（第二批）

- 结果区按语句顺序纵向堆叠，每个结果块独立导出 CSV / JSON / INSERT SQL / XLSX
- INSERT SQL 导出按连接方言引用标识符（`"x"` / `` `x` `` / `[x]`），MSSQL BLOB 使用 `0x...`
- 双击单元格打开查看器：文本支持换行与复制，BLOB 显示 Hex + ASCII，超大内容截断提示
- 表数据列头点击走服务端 `ORDER BY`；Shift+点击追加多列，列头显示方向与序号
- 表数据编辑、删除整批放入一个事务（SQLite / MySQL）；任一行影响 0 行（主键 + 原值乐观锁）或 SQL 错误时整体回滚
- 冲突时保留网格中的输入，可重试或「放弃修改」；成功后重新加载当前页
- 网格用隐藏稳定序号抵消控件内部 HashMap 顺序，默认保持 SQL 返回顺序，并让服务端排序不被客户端排序覆盖
- SQL 文件：打开 / 保存 / 另存为、最近 10 个文件、未保存星号；Ctrl+O / Ctrl+S / Ctrl+Shift+S；拖入 `.sql` / `.txt` 文件直接打开
- Ctrl+Enter 执行选区；无选区时用字符偏移定位光标所在语句，F5 仍执行整个脚本
- 表数据列级筛选：包含 / 等于 / 不等于 / 比较 / NULL，多条件 AND；值按列类型绑定为参数，LIKE 使用 `ESCAPE '!'` 转义 `%` / `_` / `!`
- 表数据查询走 `Session::query_params`，筛选值不拼接进 SQL
- MySQL 表数据页复用分页 / 排序 / 筛选 / 编辑流程，标识符使用反引号；编辑 SQL 使用 `<=>` 做空值安全乐观锁
- MySQL 自增列在新增行时自动省略；有默认值的列留空即从 INSERT 列列表省略，让数据库执行 `DEFAULT`
- 数据库导出：连接右键或文件菜单先选择仅结构 / 仅数据 / 结构 + 数据，再在后台线程写临时文件，成功后原子替换目标；状态栏提示进行中 / 完成 / 失败
  - SQLite：先建表再写数据，最后建索引 / 触发器 / 视图；`table_xinfo` 跳过生成列和隐藏列
  - MySQL：`SHOW CREATE DATABASE / TABLE / VIEW / FUNCTION / PROCEDURE / TRIGGER / EVENT` 保留原始结构；默认导出连接的默认库，未设置默认库时导出全部非系统库；库分组右键可导出指定库；`GENERATION_EXPRESSION` 过滤生成列，视图与例程 / 事件去掉 `DEFINER`；函数 / 存储过程 / 触发器 / 事件使用 `DELIMITER ;;` 包裹，放在数据之后
  - MSSQL：导出当前库；表 DDL 含计算列 `AS (...)` / `PERSISTED`、`IDENTITY(1,1)` 与 CHECK 约束；数据前后使用 `SET IDENTITY_INSERT`；索引跳过主键索引；外键单独 `ALTER TABLE`；视图 / 函数 / 存储过程 / 触发器使用 `OBJECT_DEFINITION`，按函数 → 视图 → 存储过程 → 触发器写出；元数据不完整时拒绝导出
- MSSQL 批量语句：`SET SHOWPLAN_XML`、`SET IDENTITY_INSERT`、`CREATE / ALTER VIEW / PROCEDURE / FUNCTION / TRIGGER` 走 `simple_query`，避免 `sp_executesql` 的批作用域限制
- 新建视图：连接右键「新建视图…」填写名称与 `SELECT` 定义并预览 `CREATE VIEW ... AS ...`；MySQL 库分组右键可在指定库创建；创建后刷新对象树
- 新建表：连接右键「新建表…」，列名 / 类型 / 主键 / 自增 / NOT NULL / 默认值，校验并预览 DDL，创建后刷新对象树并打开表数据
- 新建表支持 SQLite / MySQL / MSSQL：自增语法依次为 `AUTOINCREMENT` / `AUTO_INCREMENT` / `IDENTITY(1,1)`，MySQL / MSSQL 使用带库 / schema 的限定名执行
- 索引管理：表右键「新建索引…」填写名称、逗号分隔列、唯一性并实时预览 SQL；索引行右键「删除索引…」二次确认；SQLite 用 `PRAGMA index_list` / `index_info` 读取显式索引，主键与约束索引标记为不可删除
- 列管理：表右键「添加列…」填写列名、类型、NOT NULL、默认值并预览 `ALTER TABLE ... ADD / ADD COLUMN`；「删除列…」从元数据列下拉选择并确认；「重命名列…」选择列、填写新名称并预览 `RENAME COLUMN` / `sp_rename`；「修改列类型…」选择列和新类型，MySQL 保留 NOT NULL / 默认值 / AUTO_INCREMENT；执行后刷新对象树并关闭该表数据标签
- 外键管理：表右键「新建外键…」填写名称、本地列、引用表 / 列、ON DELETE / UPDATE 并预览 `ALTER TABLE ... ADD CONSTRAINT ... FOREIGN KEY`；外键行右键「删除外键…」（MySQL `DROP FOREIGN KEY`、MSSQL `DROP CONSTRAINT`）；SQLite 用 `PRAGMA foreign_key_list` 显示，编辑需重建表
- 表注释：MySQL `ALTER TABLE ... COMMENT = '...'`；MSSQL 用 `MS_Description` 扩展属性，存在则 `sp_updateextendedproperty`，否则 `sp_addextendedproperty`，留空用 `sp_dropextendedproperty`；元数据读取 MSSQL `sys.extended_properties`；SQLite 不支持
- CHECK 约束：对象树表节点下显示名称与表达式；MySQL 从 `information_schema.TABLE_CONSTRAINTS` / `CHECK_CONSTRAINTS` 读取，MSSQL 从 `sys.check_constraints` 读取；新建使用 `ALTER TABLE ... ADD CONSTRAINT ... CHECK (...)`，删除分别使用 `DROP CHECK` / `DROP CONSTRAINT`；SQLite 提示需重建表
- 新建触发器：表右键「新建触发器…」选择时机 / 事件并填写触发器体，实时预览；SQLite 包裹 `BEGIN ... END`，MySQL 使用 `FOR EACH ROW`，MSSQL 使用 `AS BEGIN ... END`；时机选项按方言过滤
- 触发器：对象树表节点下显示名称、时机（BEFORE / AFTER / INSTEAD OF）与事件；SQLite 从 `sqlite_schema.sql` 头部解析，MySQL 读 `information_schema.TRIGGERS`，MSSQL 读 `sys.triggers` + `sys.trigger_events`（多事件合并为 `INSERT/UPDATE`）；查看定义分别使用 `sqlite_schema.sql`、`SHOW CREATE TRIGGER` 第 3 列、`OBJECT_DEFINITION`；删除使用 `DROP TRIGGER`，MySQL 按库、MSSQL 按 schema 限定
- 连接管理：对象树按名称 / 地址 / 类型 / 分组搜索，并按 `last_used` 最近使用排序；连接可设置分组（服务端连接窗口或右键「分组…」），连接标题可拖到分组标题或组内连接上换组，对象树按分组折叠，未分组连接排在最后；重命名（同步打开标签）、复制、测试、导出 / 导入 JSON；导入重新分配 ID 并按「名称 + 目标」跳过重复项，分组随配置一起导出 / 导入
- 系统数据库：设置中「显示系统数据库（MySQL / MSSQL）」开启后，MySQL 的 `information_schema` / `mysql` / `performance_schema` / `sys` 与 MSSQL 的系统库也显示在对象树；切换时刷新所有服务器元数据
- 表 / 视图删除：三种数据库右键确认后执行方言化、带库 / schema 的 `DROP ... IF EXISTS`，刷新对象树并关闭对应表数据标签
- MSSQL：连接窗口（主机 / 实例 / 端口 / 用户 / 密码 / 数据库）、命名实例通过 SQL Browser 解析端口、每标签独立连接、多语句、`GO` 分句、参数化查询
- MSSQL 类型映射：整数、浮点、布尔、字符串、二进制、decimal、日期时间、GUID、XML；日期时间格式化为可读文本
- MSSQL 取消：控制连接执行 `KILL <spid>`，实测 `WAITFOR DELAY` 在 422 ms 内取消
- MSSQL 密码只在进程内保存，重启后通过「连接设置…」重新输入
- MSSQL 对象树读取所有在线且可访问的数据库，按「数据库 → schema」分组 `INFORMATION_SCHEMA.TABLES` / `COLUMNS` 和主键约束，并通过 `USE` 逐个加载元数据
- MSSQL 表数据页复用分页 / 排序 / 筛选 / 编辑 UI，跨库 SQL 使用 `[database].[schema].[table]`、`ORDER BY (SELECT NULL)` 和 `OFFSET / FETCH`
- MSSQL 编辑 SQL 为 `UPDATE [schema].[table] SET [col] = ? WHERE [pk] = ? AND ([col] = ? OR ([col] IS NULL AND ? IS NULL))`，原值参数重复一次以匹配 NULL
- MSSQL 批量事务改用 `simple_query` 执行 `BEGIN / COMMIT / ROLLBACK TRANSACTION`，避免 `sp_executesql` 返回 BEGIN/COMMIT 计数错误
- MSSQL 查看 SQL：表由元数据生成 `CREATE TABLE`（IDENTITY / NULL / 默认值 / 主键），视图读 `OBJECT_DEFINITION`；生成 DDL 不含索引 / 外键 / 触发器
- MSSQL 对象树读取 `sys.indexes` / `index_columns` 与 `sys.foreign_keys` / `foreign_key_columns`，显示索引列、唯一性、外键目标与 DELETE / UPDATE 规则
- MSSQL 执行计划：`SET SHOWPLAN_XML ON` / `OFF` 必须走 `simple_query`；解析 `RelOp` 层级，节点显示 PhysicalOp / LogicalOp / EstimateRows / EstimatedTotalSubtreeCost
- MySQL：连接窗口（主机 / 端口 / 用户 / 密码 / 默认库 / TLS）、每标签独立连接、参数化查询、`KILL QUERY` 取消
- MySQL 类型映射：整数 / 无符号大整数 / 浮点 / decimal / 文本 / BLOB / VARBINARY / DATE / DATETIME(3) / TIME(6) / JSON / NULL
- MySQL 对象树：读取所有非系统库的 `information_schema.SCHEMATA` / `TABLES` / `COLUMNS` / `STATISTICS` / 外键表，按库分组显示表、视图、列、主键、自增、索引、外键，并供编辑器补全
- MySQL 表引用带库名：预览、表数据、SHOW CREATE、插入 / 删除 / 编辑都使用 `` `db`.`table` ``，同名表不会串库
- MySQL 执行计划：解析 `EXPLAIN FORMAT=JSON` 的 `query_block` / `nested_loop` / `table` / `ordering_operation` 等结构，节点显示访问方式、索引、扫描行数和代价
- MySQL 结果网格：`CLIENT_FOUND_ROWS` 让 UPDATE 的 affected_rows 表示匹配行；多个结果块使用独立 egui ID，避免控件状态串扰
- 取消后的迟到结果统一按「已取消」处理，兼容 MySQL `SLEEP` / `BENCHMARK` 被 KILL 后仍返回一行的情况

## 验证情况

- `cargo test --workspace`：186 个测试全部通过
- `cargo clippy --workspace --all-targets -- -D warnings`：零警告
- MySQL 8.4.7 真机（`192.168.50.142`，`root@%`）：
  - 连接、版本 / 当前用户 / 当前库查询、`dbcraft_test` 建库建表、参数化 INSERT / SELECT
  - 类型矩阵：`UNSIGNED BIGINT` 超 i64 保持文本、DECIMAL 保持文本、BLOB / VARBINARY、DATETIME(3)、TIME(6)、JSON、NULL 均正确
  - 取消：`SLEEP(15)` / `BENCHMARK` 在约 711 ms 返回（MySQL 被 KILL 后会返回一行而不是报错，应用层统一标记为已取消）
  - 对象树读取当前默认库 `dbcraft_test`，显示 `dbcraft_probe` 及列；编辑器可取得表 / 列补全目录
  - 表数据：反引号 UPDATE 首次 affected=1，原值过期 affected=0；两行批量事务第二行冲突时整体回滚；`INSERT INTO ... () VALUES ()` 正确生成自增行
  - 多库对象树列出 `dbcraft_test` / `fanr` / `iptv` 等非系统库；打开 `dbcraft_test.dbcraft_probe` 时 SQL 和结果均为带库限定查询
  - 开启「显示系统数据库」后对象树出现 `information_schema` / `mysql` / `performance_schema` / `sys`（`system-objects.png`）
  - 索引 / 外键元数据查询在真机成功执行，对象树加载 `dbcraft_probe` 的 PRIMARY 索引
  - `EXPLAIN FORMAT=JSON` 对 `WHERE id = 4` 生成 2 个节点：query_block（cost 1.00）与 table dbcraft_probe（access const、key PRIMARY）
  - 数据库导出：`dbcraft_test` 生成 3 个表、1 行 `dbcraft_probe` 数据与视图脚本；改库名后在临时库恢复，表数 / 视图数 / 行数一致，随后删除临时库
  - 例程 / 触发器导出：创建 `dbcraft_fn_double`、`dbcraft_proc_noop` 与 `dbcraft_trg_auto` 后导出，脚本含 `DELIMITER ;;` 且无 `DEFINER`；恢复后函数 / 存储过程 2 个、触发器 1 个、数据行数与源库一致
  - 索引 SQL：`CREATE UNIQUE INDEX ... ON \`dbcraft_test\`.\`dbcraft_idx_probe\`` 与 `DROP INDEX ... ON ...` 真机执行成功，`information_schema.STATISTICS` 计数 1 → 0
  - 列 SQL：`ALTER TABLE ... ADD COLUMN` / `DROP COLUMN` 在 `dbcraft_test.new_table` 执行成功，`information_schema.COLUMNS` 计数 1 → 0
  - 重命名列：`ALTER TABLE ... RENAME COLUMN` 在临时表执行成功，`information_schema.COLUMNS` 中出现新列名
  - 修改列类型：`MODIFY COLUMN v BIGINT NOT NULL DEFAULT 0` 执行成功，`COLUMN_TYPE` 为 `bigint`
  - 外键：临时父子表上 `ADD CONSTRAINT ... FOREIGN KEY ... ON DELETE CASCADE` 与 `DROP FOREIGN KEY` 执行成功，`information_schema.TABLE_CONSTRAINTS` 计数 1 → 0
  - 表注释：`ALTER TABLE dbcraft_auto COMMENT = 'probe comment'` 后 `TABLE_COMMENT` 读取正确，随后清空
  - 事件导出：创建 `dbcraft_ev_probe` 后导出，生成 `DELIMITER ;;` 包裹的 `CREATE EVENT`，无 `DEFINER`，事件体完整
  - 触发器：在 `dbcraft_auto` 创建 `trg_dbcraft_probe` 后对象树显示「触发器 (1) · AFTER INSERT」（`mysql-triggers-tree.png`）；`SHOW CREATE TRIGGER` 窗口显示完整定义（`mysql-trigger.png`）
  - 导出模式：仅数据导出只含 `USE` 与 `INSERT`；仅结构导出含 `CREATE DATABASE / TABLE / VIEW / TRIGGER` 且无 `INSERT`（`mysql-data.sql` / `mysql-schema.sql`）
  - CHECK 约束：`dbcraft_probe` 添加 `chk_dbcraft_probe CHECK (name <> '')` 后对象树显示「CHECK 约束 (1)」及表达式（`mysql-checks-tree.png`）；新建窗口可预览名称与表达式（`mysql-check-dialog.png`）
  - 新建视图：创建 `v_dbcraft_probe` 后对象树出现视图节点，「查看 SQL」通过 `SHOW CREATE VIEW` 显示定义（`mysql-view-ddl.png`）；新建视图窗口含名称、定义与预览（`mysql-create-view-dialog.png`）
  - 新建触发器：按对话框生成的 `CREATE TRIGGER ... BEFORE UPDATE ... FOR EACH ROW` 创建 `trg_dbcraft_new`，对象树「触发器 (2)」显示 BEFORE UPDATE / AFTER INSERT（`mysql-trigger-new-tree.png`）；新建触发器窗口含时机 / 事件下拉与触发器体（`mysql-trigger-dialog.png`）
  - 例程：`fanr` 库对象树显示「存储过程 (1) · usp_aaa」，`SHOW CREATE PROCEDURE \`fanr\`.\`usp_aaa\`` 返回 6 列且第 3 列为定义（`routines-mysql.png` / `routine-def-mysql.png`）
  - MSSQL `sys.objects` 例程查询在 `fanr` 库执行成功（当前库没有例程，定义查看待有例程的库验收）
  - 重命名表 / 清空表：SQLite 内存库执行 `ALTER TABLE ... RENAME TO` 与 `DELETE FROM`，数据保留与清空结果均正确
  - MSSQL 多库：连接 `fanr` 后对象树同时显示 `fanr` 与 `dbcraft_test`；跨库打开 `dbcraft_test.dbo.dbcraft_auto` 生成 `SELECT * FROM [dbcraft_test].[dbo].[dbcraft_auto]` 并返回结果（`mssql-multidb.png` / `mssql-crossdb-table.png`）
  - MSSQL `USE` 同步：执行 `USE dbcraft_test; SELECT DB_NAME()` 后状态栏显示「当前库已切换为 dbcraft_test」，对象树刷新（`mssql-use-sync.png`）
  - MSSQL 命名实例：连接表单、配置结构与 SQL Browser 解析已接入；当前环境没有命名实例服务器，待真机验收
  - 密码持久化：`secrets` 单测验证 DPAPI 加解密往返；连接配置导出测试确认不包含 `encrypted_password`；`server_config_from_profile` 单测覆盖 MySQL / MSSQL 的主机、端口、实例与默认用户
  - 补全：单测覆盖 FROM / JOIN 表限定列、别名、方括号限定名与无 FROM 时回退全部列；片段单测覆盖三种方言的常用模板与各自 upsert 语法
  - 对象搜索：MySQL 真机按 `usp` 找到 `fanr.usp_aaa` 存储过程并显示「查看定义」，按 `trg` 找到两个触发器（`object-search-routines.png` / `object-search-triggers.png`）
  - 编辑视图：MySQL `dbcraft_test.v_dbcraft_probe` 读取 `SHOW CREATE VIEW`，解析出 SELECT 体并预览 `CREATE OR REPLACE VIEW`（`mysql-edit-view.png`）；SQLite 内存库验证事务内 DROP + CREATE 后定义更新
  - 多行粘贴 / 撤销：网格单测覆盖 Excel CRLF TSV 解析、2×2 矩形粘贴、主键列跳过、粘贴后撤销 / 重做，以及连续输入合并为一步撤销；应用 smoke 启动通过
  - 实际计划：单测覆盖 MySQL `EXPLAIN ANALYZE` 缩进文本的 4 节点 / 3 连线解析，以及 MSSQL `RunTimeCountersPerThread` 的 actual rows / time 附加；当前没有运行中的 MySQL / MSSQL 实例，引擎端实际执行待下一轮真机复验
  - 流式导出：单测覆盖 SQLite / MySQL 按对象过滤（排除表后结构与数据都不出现、视图仍按选择导出）以及取消后返回「导出已取消」；SQLite 恢复测试仍覆盖表、索引、触发器、视图与生成列
  - SQLite 重建表：单测覆盖带引号表名 / 括号的 DDL 解析、`WITHOUT ROWID` 选项、生成列与表约束跳过；内存库真实执行重建，把 TEXT 年龄列改为 INTEGER 后数据仍在、`typeof` 变为 integer、索引与触发器均恢复、临时表被清理
  - 补全：单测覆盖 CTE SELECT 列、`*` 展开、显式 CTE 列名、派生表别名、`db.` 命名空间表、MSSQL `sys.` 视图 / 列与 `DBCC` 命令
  - 片段：单测覆盖自定义片段进入补全、`{{selection}}` / 多个 `{{cursor}}` 展开、短码识别、内置与自定义片段查找；设置结构单测覆盖片段持久化
  - 定义搜索：单测在临时 SQLite 库创建 `needle_table` / `needle_view` 并按定义正文命中，大小写不敏感且结果带单行摘要
  - 计划视图：单测覆盖 `cost:` / `cost=` 解析、搜索命中节点与树视图祖先保留、MySQL JSON / ANALYZE 与 MSSQL Showplan 节点、真实计数器与 parallel 标记；SQLite 演示库截图确认视图切换、搜索、复制 / 保存按钮与节点图（`plan-view-modes.png`）
  - 查询超时：单测用 200ms 慢会话 + 30ms 超时，确认看门狗触发后返回「查询超时（已取消）」并结束任务；设置结构测试覆盖超时字段持久化
  - 缺失索引：单测覆盖 Showplan `MissingIndexes` 解析（数据库 / schema / 表、EQUALITY / INEQUALITY / INCLUDE 列顺序、Impact、生成的 CREATE INDEX 语句）以及无键列建议被忽略；不支持的语句说明单测覆盖 MySQL CALL / DDL、SQLite PRAGMA、MSSQL SET / 实际计划 DDL、注释前缀与 WITH 语句
  - 网格列工具与选中行：单测覆盖隐藏列在 `set_result` 刷新后按列名保留、隐藏后重建保留行与编辑缓冲、仅导出选中行；演示库截图确认列菜单按钮、「自适应列宽」与「导出选中行」入口（`grid-columns.png`）
  - 临时表 / 表变量补全：单测覆盖 MSSQL `CREATE TABLE #tmp` 的限定列与无条件列、`#tmp` 候选与 `[#tmp]` 插入、`DECLARE @t TABLE`（含 `AS`、`DECIMAL(10, 2)` 类型与不加引号插入）、`SELECT ... INTO #copy` 列推断、MySQL `CREATE TEMPORARY TABLE IF NOT EXISTS` 与跳过 `UNIQUE KEY`
  - 草稿恢复：存储单测覆盖 `drafts.json` 往返与缺少可选字段的旧格式；smoke 运行确认数据目录生成 `drafts.json`，再次启动加载恢复不报错
  - 计划 SVG 与计数器：单测覆盖 SVG 文档结构、节点文本 XML 转义、连线与代价显示，以及 MSSQL `EstimateCPU` / `EstimateIO`、`ActualRowsRead` / `ActualElapsedms` / `ActualCPUms` / 逻辑与物理读取解析
  - 例程管理：单测覆盖 MySQL / MSSQL 过程与函数的调用 SQL、删除 SQL、新建 DDL（含参数、返回类型、SQLite 拒绝与空名称校验）
  - MSSQL 高级对象：导出单测覆盖索引 `INCLUDE` / `WHERE` 与 `CREATE SYNONYM`；应用单测覆盖「查看 SQL」组合建表、索引、外键与触发器定义
  - 计划对比：单测覆盖相同计划判定、总代价变化、新增 / 删除节点（忽略 `(cost=...)` 后缀按操作匹配）与节点代价变化
  - 无主键 rowid 编辑：单测覆盖 `SELECT *, rowid` 查询生成、隐藏 rowid 列后网格数据仍完整，以及内存 SQLite 表通过 rowid 更新指定行且不影响其他行
  - 补全排序：单测覆盖历史词频提升同类型候选顺序、`contains` / 驼峰首字母 / 子序列匹配与不匹配过滤；应用单测覆盖历史词频统计忽略字符串字面量并加权最近条目
  - MSSQL 事务面板：单测覆盖 `BEGIN / COMMIT / ROLLBACK TRANSACTION` 语句映射与按钮文案；实际事务行为依赖 MSSQL 连接，待在真机复验
  - MSSQL 数据库状态：元数据单测用假会话覆盖镜像「主体，已同步」与可用性组「可用性组 AG1，同步中」标签解析
  - 索引编辑：单测覆盖 MSSQL `INCLUDE` / `WHERE` 生成、MySQL 忽略这些选项，以及原有各方言索引 SQL 断言
  - 外键编辑：复用既有各方言外键添加 / 删除 SQL 单测，编辑对话框与保存流程在应用层组合删除旧外键与新建外键
  - 计划节点属性：单测覆盖 Showplan 谓词 / Seek / 输出列提取，DOP、内存授予、编译信息、查询时间与等待统计解析，以及代价阈值隐藏 / 变暗判定
  - 多语句计划：单测在内存 SQLite 上分别解析两条语句得到包含表名与 `SELECT 1` 的独立计划；计划窗口下拉切换逻辑由 UI 代码直接渲染
  - 对象树状态：单测覆盖默认展开 / 默认折叠（数据库组）、点击后 `-key` / `+key` 状态翻转与恢复；设置结构测试覆盖旧配置缺省宽度 270 与空状态列表
  - 列属性编辑：单测覆盖 MySQL `MODIFY COLUMN`（默认值 / 注释 / `FIRST` / `AFTER` / 清除默认值）、MSSQL 默认约束动态删除与重建、列注释扩展属性增删改与引号转义、无修改与 SQLite 报错
  - SQL Server Agent：单测覆盖作业 / 历史查询 SQL、作业名引号转义、`sp_start_job` / `sp_stop_job` / `sp_update_job` 语句、脚本拼接，以及作业与历史结果解析（状态 0/1/2/3/4 译文）
  - MySQL 用户导出：假会话单测覆盖账号列表、`SHOW CREATE USER` / `SHOW GRANTS FOR` 输出与 `FLUSH PRIVILEGES` 结尾
  - 数据导出格式：内存 SQLite 单测覆盖单表 CSV（BOM / 逗号转义 / 中文）、多表 JSON 目录输出（`notes.json` / `tags.json`）与 XLSX 文件头 / 行数进度统计
  - SQLite 索引 SQL：单元测试在内存库执行创建 / 删除并通过 `PRAGMA index_list` 校验
- MSSQL 2016（`192.168.0.52`，`fanr` 库）：
  - 对象树显示 `dbo` 下 4 个表与 1 个视图，列类型包含 `nvarchar(100)` 等
  - 表数据页 `SELECT * FROM [dbo].[aaa_rename] ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 200 ROWS ONLY` 返回 4 行
  - 列级筛选 `[cc] LIKE ? ESCAPE '!'` 与 `ORDER BY [id] DESC` 在真机执行成功
  - 编辑：首次更新 affected=1，原值过期 affected=0；批量事务第二行冲突时返回 `Conflict` 且第一行回滚；`DEFAULT VALUES` 插入 identity 行成功
  - DDL：`aaa_rename` 生成 CREATE TABLE，`v_aaa` 通过 OBJECT_DEFINITION 返回 CREATE VIEW 文本
  - 索引 / 外键元数据查询在真机成功执行，对象树加载 `fanr` 的索引信息
  - Showplan：`SELECT * FROM dbo.aaa_rename WHERE id = 4` 返回 1 个 Table Scan 节点（估算 1 行、子树代价 0.0032864）
  - 自动新建表：在 `dbcraft_test` 创建 `new_table`，对象树刷新并自动打开 `dbcraft_test.new_table` 数据页
  - 自动新建表：在 `fanr` 的 `dbo` 创建 `new_table`，带 `INT IDENTITY(1,1)` 与主键，自动打开表数据页
  - 数据库导出：`fanr` 生成 5 个表、`test` 2537 行、`aaa_rename` 4 行、1 个视图的脚本；恢复到临时库后表数 / 行数 / 视图数一致，随后删除临时库
  - 计算列导出：`computed_probe` 的 DDL 为 `[b] AS ([a]*(2)) PERSISTED`，数据 INSERT 不含 `b`，恢复后 identity 值与计算值正确
  - 例程 / 触发器导出：创建函数、存储过程与 `AFTER INSERT` 触发器后导出，脚本按函数 → 存储过程 → 触发器排列；恢复后 3 个模块与表数据均一致
  - 索引 SQL：`CREATE UNIQUE INDEX [idx_name] ON [dbo].[dbcraft_idx_probe]` 与 `DROP INDEX IF EXISTS ... ON ...` 在 SQL Server 2016 执行成功，`sys.indexes` 计数 1 → 0
  - 列 SQL：`ALTER TABLE [dbo].[dbcraft_col_probe] ADD [probe_col]` / `DROP COLUMN` 执行成功，`INFORMATION_SCHEMA.COLUMNS` 计数 1 → 0
  - 重命名列：`EXEC sp_rename N'[dbo].[dbcraft_rename_probe].[old_name]', N'new_name', N'COLUMN'` 执行成功，新列名存在
  - 修改列类型：`ALTER TABLE ... ALTER COLUMN [v] BIGINT NOT NULL` 执行成功，`DATA_TYPE` 为 `bigint`
  - 外键：临时父子表上 `ADD CONSTRAINT [fk_parent] FOREIGN KEY ... ON DELETE CASCADE` 与 `DROP CONSTRAINT` 执行成功，`sys.foreign_keys` 计数 1 → 0
  - 表注释：`sp_addextendedproperty` / `sp_updateextendedproperty` 写入 `MS_Description`，`sys.extended_properties` 读取为 `probe comment`
  - 触发器：在 `dbo.dbcraft_auto` 创建 `trg_dbcraft_probe` 后对象树显示「触发器 (1) · AFTER INSERT」（`mssql-triggers-tree.png`）；定义窗口通过 `OBJECT_DEFINITION` 显示 `CREATE TRIGGER`（`mssql-trigger.png`）
  - CHECK 约束：`dbo.dbcraft_auto` 添加 `CK_dbcraft_probe CHECK (note IS NULL OR note <> '')` 后对象树显示「CHECK 约束 (1)」及定义（`mssql-checks-tree.png`）
  - 新建视图：`CREATE OR ALTER VIEW dbo.v_dbcraft_probe` 成功，对象树出现视图节点，`OBJECT_DEFINITION` 返回 `CREATE VIEW` 文本（`mssql-view-ddl2.png`）
  - 新建触发器：按对话框模板生成 `CREATE TRIGGER [dbo].[trg_dbcraft_new] ... AS BEGIN ... END` 并创建成功，对象树「触发器 (2)」显示 AFTER DELETE / AFTER INSERT（`mssql-trigger-new-tree.png`）
  - 导出模式：仅结构导出含 `CREATE TABLE`、`CONSTRAINT [CK_dbcraft_probe] CHECK (...)`、视图与触发器且无 `INSERT`；仅数据导出不含结构（`mssql-schema.sql` / `mssql-data.sql`）
- 实际截图验证（`artifacts/`，已 gitignore）：
  - 主界面、查询结果、多语句纵向堆叠、格式化
  - 连接分组：`本地 (1)` / `生产 (2)` 折叠分组，未分组连接排在最后（`groups.png`）
  - 系统数据库开关：对象树显示 `information_schema` / `mysql` 等库（`system-objects.png`）
  - 新建索引窗口：表名、名称、列、唯一性与 SQL 预览（`index-dialog.png`）
  - 添加列窗口、删除列窗口、重命名列窗口、修改列类型窗口（`add-column.png` / `drop-column.png` / `rename-column.png` / `modify-column.png`）
  - 单元格查看器：文本 / BLOB Hex
  - 表数据分页、编辑模式、新增行对话框、服务端多列排序、主键只读
  - SQL 文件打开、最近文件、Ctrl+Enter 只执行光标所在语句
  - 表数据列级筛选窗口、多条件 AND、筛选结果 SQL
  - 新建表窗口、SQL 预览、创建后自动打开 `new_table` 数据页（`mysql-create.png` / `mssql-create.png`）
  - MSSQL 连接窗口、查询结果、`KILL` 取消（`mssql-dialog.png` / `mssql-query2.png` / `mssql-cancel.png`）
  - MySQL 连接窗口、对象树、两段 SQL 堆叠结果、类型值、取消（`mysql-dialog.png` / `mysql-real2.png` / `mysql-cancel.png`）
  - MySQL 表数据页、编辑模式、主键提示与新增行窗口（`mysql-table2.png` / `mysql-edit.png` / `mysql-insert.png`）
  - MySQL `SHOW CREATE TABLE` DDL 窗口（`mysql-ddl.png`）
  - MySQL 多库对象树与带库限定的表数据页（`mysql-multidb.png`）
  - MySQL `EXPLAIN FORMAT=JSON` 节点图（`mysql-plan.png`）
  - MySQL 多库对象树加载索引元数据（`mysql-index.png`）
  - MySQL 触发器元数据与定义窗口（`mysql-triggers-tree.png` / `mysql-trigger.png`）
  - MSSQL 触发器元数据与定义窗口（`mssql-triggers-tree.png` / `mssql-trigger.png`）
  - MySQL / MSSQL CHECK 约束元数据与新建窗口（`mysql-checks-tree.png` / `mysql-check-dialog.png` / `mssql-checks-tree.png`）
  - 新建视图窗口与 MySQL / MSSQL 视图 DDL（`mysql-create-view-dialog.png` / `mysql-view-ddl.png` / `mssql-view-ddl2.png`）
  - 新建触发器窗口与 MySQL / MSSQL 触发器结果（`mysql-trigger-dialog.png` / `mysql-trigger-new-tree.png` / `mssql-trigger-new-tree.png`）
  - MySQL 例程对象树与 `SHOW CREATE PROCEDURE` 结果（`routines-mysql.png` / `routine-def-mysql.png`）
  - MSSQL 例程查询（当前库无例程，`routines-mssql-query.png`）
  - MSSQL 多库对象树、跨库表数据与 `USE` 同步（`mssql-multidb.png` / `mssql-crossdb-table.png` / `mssql-use-sync.png`）
  - 对象搜索命中存储过程与触发器（`object-search-routines.png` / `object-search-triggers.png`）
  - MySQL 视图定义编辑窗口（`mysql-edit-view.png`）
  - SQLite 重建表窗口：原始建表语句、可编辑列定义与重建脚本预览（`sqlite-rebuild.png`）
  - 计划窗口多视图：节点图 / 树 / 原始 / 表格切换、搜索、复制与保存原始计划（`plan-view-modes.png`）
  - 结果网格列工具与导出选中行入口（`grid-columns.png`）
  - 导出内容选择窗口：仅结构 / 仅数据 / 结构 + 数据（`mysql-export-dialog.png`）
  - MSSQL 对象树、表数据、筛选与服务端排序（`mssql-fanr.png` / `mssql-table.png` / `mssql-filter.png`）
  - MSSQL 建表 DDL 与视图 DDL（`mssql-ddl.png` / `mssql-view-ddl.png`）
  - MSSQL 对象树加载索引 / 外键元数据（`mssql-index.png`）
  - MSSQL Showplan 计划图（`mssql-plan2.png`）
  - 危险语句确认、取消执行、设置、历史、对象搜索、DDL
  - SQLite 执行计划节点图
  - 静态 release exe 启动与截图
- 便携 exe 依赖检查：只导入 Windows 系统 DLL（UCRT / kernel32 / user32 / opengl32 等）
- 数据库导出单测覆盖：从导出 SQL 恢复到新库，校验数据、生成列、视图、触发器和索引

## 未验证 / 需要环境

- MSSQL 2016 SP2 真机已验证查询 / 取消 / 类型映射 / 多库对象树 / `USE` 同步 / 跨库表数据 / 索引外键与 CHECK 约束元数据 / 触发器查看 / 表数据编辑 / DDL 查看 / Showplan / 含例程与触发器的数据库导出；命名实例缺少可用服务器，待最终验收
- MySQL 已验证查询 / 取消 / 类型映射 / 多库对象树 / 索引外键与 CHECK 约束元数据 / 触发器查看 / 表数据编辑 / SHOW CREATE / `EXPLAIN FORMAT=JSON` / 含例程与触发器的数据库导出；Showplan 尚未接入
- MySQL 导出暂不含用户与权限；MSSQL 导出暂不含同义词、包含列与筛选索引
- MariaDB 暂缓（用户要求先不做）；Percona 还没有单独测试实例
- 真实前台窗口下的启动时间、滚动帧率、内存
- 中文 IME、125%/150% DPI、多显示器
- Excel / WPS 打开导出的 XLSX

## 建议的下一步

1. **MySQL 收尾**：表设计器、外键 / 约束编辑 UI；多库对象树、表数据、SHOW CREATE、EXPLAIN JSON、索引外键展示、含例程 / 触发器 / 事件的数据库导出已完成；MariaDB 暂缓。
2. **MSSQL 收尾**：多库；代价 / 缺失索引分析；命名实例；索引 / 外键编辑 UI；同义词 / 包含列索引导出。
3. **连接管理收尾**：拖拽排序（拖拽换组已完成）。
4. **SQLite 打磨**：列隐藏 / 固定、列宽自适应、事务面板、无主键表 rowid 编辑。
5. **表设计器**：已有三种数据库的新建表、新建视图、删除表 / 视图、新建 / 删除索引、添加 / 删除 / 重命名 / 修改列类型、外键新建 / 删除、CHECK 约束新建 / 删除、表注释、触发器新建 / 查看 / 删除；继续补已有视图定义编辑、SQLite 整表重建。
6. **编辑器**：草稿自动保存 / 崩溃恢复、候选使用频率排序、临时表 / 表变量补全。
7. **分发**：CJK 字体子集、代码签名、自动更新 / 安装包。

## 约束

- 项目没有 git remote；所有提交只在本地 `D:\Code\dbcraft-rust`。
- 工具链全部在 `D:\Program Files\Rust`（全局共享），不写 C 盘；项目内只保留 `target`。
- egui 系依赖统一 0.37；升级时一起升。
