# DBCraft

用 Rust 重写的轻量级 Windows 桌面数据库客户端，目标是替代 `D:\Code\dbcraft`（Electron/TypeScript）。

当前状态：**SQLite、MySQL 与 MSSQL 查询已接入**，三种数据库的表数据浏览与编辑、对象树、新建表、重命名 / 清空表、数据库导出和计划图已可用；MySQL / MSSQL 支持例程查看与 F12 转到定义；MSSQL 支持命名实例、多库对象树与 `USE` 同步。MariaDB 暂缓，完整的旧功能矩阵仍在迁移中。

## 已实现

- 便携数据目录：exe 同目录 `data/`，首次启动自动创建演示数据库
- SQLite 连接：打开 `.db` / `.sqlite` / `.sqlite3`，连接配置持久化，可标记生产连接
- MySQL 连接：主机 / 端口 / 用户 / 密码 / 默认库，可选 TLS；每标签独立连接，支持参数化查询与 `KILL QUERY` 取消
  - 类型映射覆盖整数 / 无符号大整数 / 浮点 / decimal / 文本 / BLOB / VARBINARY / DATETIME / TIME / JSON / NULL
  - 对象树读取所有非系统库的 `information_schema`，按库分组显示表 / 视图 / 列 / 主键 / 自增 / 索引 / 外键 / CHECK 约束 / 触发器，并用于编辑器补全
  - 表数据页支持分页、服务端排序、列级筛选、内联编辑、新增行和删除选中；SQL 使用反引号并按库限定表名，乐观锁使用 `<=>`
  - `EXPLAIN FORMAT=JSON` 转换为节点图，显示 query block、表访问方式、索引、扫描行数和代价
- MSSQL 连接：主机 / 实例（例如 `SQLEXPRESS`）/ 端口 / 用户 / 密码 / 数据库；命名实例通过 SQL Browser 解析端口；每标签独立连接，支持多语句、`GO` 分句、参数化查询与 `KILL` 取消
  - 对象树读取当前库的 `INFORMATION_SCHEMA` 和 `sys`，按 schema 分组显示表 / 视图 / 列 / 主键 / 索引 / 外键 / CHECK 约束 / 触发器；数据库标题附带镜像 / 可用性组 / 只读等状态标签
  - 表数据页支持分页、服务端排序、列级筛选（`OFFSET / FETCH`）、内联编辑、新增行和删除选中；标识符使用方括号，乐观锁比较 NULL
  - 「查看 SQL」从 `INFORMATION_SCHEMA` 生成建表 DDL，视图使用 `OBJECT_DEFINITION`
  - `SET SHOWPLAN_XML ON` 的计划 XML 转换为节点图，显示物理 / 逻辑操作、估算行数和代价
  - 密码可选择保存：使用 Windows DPAPI 按当前用户加密写入 `connections.json`，启动时自动解密；不勾选则只保存在当前进程内
  - 工具栏提供手动事务按钮：MSSQL 标签可「开始事务」并「提交 / 回滚」，状态显示「事务中」
  - 连接菜单「SQL Server Agent…」查看 `msdb` 作业列表与最近历史，启动 / 停止 / 启用 / 禁用作业并复制 `sp_update_job` 脚本
- 连接管理：对象树内按名称 / 地址 / 类型 / 分组搜索，并按最近使用时间排序；连接可设置分组，对象树按分组折叠显示，连接标题可直接拖到分组标题（或组内连接）上换组；重命名、复制连接、测试连接、导出 / 导入连接配置 JSON（不含 ID 和密码）；密码可用 Windows DPAPI 加密保存在本机
- 对象树：SQLite 显示库、表、视图、列、主键、显式索引、外键、触发器；MySQL 显示所有非系统库，并按库分组表、视图、列、主键、自增、索引、外键、CHECK 约束、触发器；MSSQL 显示所有可访问数据库，按「数据库 → schema」分组表、视图、列、主键、索引、外键、CHECK 约束、触发器，并显示存储过程与函数；连接 / 分组 / 数据库 / schema 的展开状态与侧栏宽度会记住并在下次启动恢复，双击侧栏分隔线可恢复默认宽度；表 / 视图使用独立展开箭头，单击表名打开查询预览、单击视图名查看定义、双击表名打开表数据
- 例程：MySQL / MSSQL 对象树按库 / schema 显示「存储过程」与「函数」；双击或右键「查看定义」打开只读 SQL 窗口（MySQL `SHOW CREATE PROCEDURE / FUNCTION`，MSSQL `OBJECT_DEFINITION`），可复制名称或方言化限定名；右键「生成调用 SQL」生成 `CALL` / `EXEC` / `SELECT` 模板，「重命名…」支持 MSSQL `sp_rename` 与 MySQL 按原定义重建后删除旧例程，「删除…」确认后执行 `DROP ... IF EXISTS`；连接或 MySQL 库菜单可「新建存储过程… / 新建函数…」并实时预览 DDL
- 对象操作：新建查询 / 预览前 100 行 / 刷新 / 移除；三种数据库均支持表数据、查看 SQL、新建表、新建视图和删除表 / 视图；表菜单可复制名称或方言化限定名
- 表操作：表右键「重命名表…」实时预览并执行方言化重命名（SQLite `ALTER TABLE ... RENAME TO`、MySQL `RENAME TABLE`、MSSQL `sp_rename`）；「清空表…」二次确认后执行 `TRUNCATE TABLE`（SQLite 使用 `DELETE FROM`），并自动刷新已打开的表数据页
- SQLite 重建表：表右键「重建表…」直接编辑 `CREATE TABLE` 括号内的列 / 约束定义，自动生成「建临时表 → 复制同名数据列 → 删除旧表 → 改名 → 重建索引 / 触发器」脚本，在单事务内执行；可借此修改列类型、编辑外键 / CHECK 或删除约束，失败整体回滚
- 索引管理：表右键「新建索引…」填写名称、逗号分隔的列、唯一性和（MSSQL）`INCLUDE` 列 / 筛选条件，实时预览方言化 SQL；索引节点右键「编辑索引…」修改定义（先删旧索引再重建），「删除索引…」确认后删除；SQLite 只把 `CREATE INDEX` 创建的索引标记为可删除，MSSQL 主键 / 唯一约束索引不可直接删除
- 列管理：表右键「添加列…」填写列名、类型、NOT NULL 和默认值，实时预览 `ALTER TABLE ... ADD COLUMN`；「删除列…」选择列并确认后执行 `DROP COLUMN`；「重命名列…」选择列、填写新名称并预览方言化 SQL（MSSQL 使用 `sp_rename`）；「修改列类型…」选择列和新类型，MySQL 保留 NOT NULL / 默认值 / AUTO_INCREMENT，MSSQL 使用 `ALTER COLUMN`，SQLite 提示使用「重建表…」向导；列右键「编辑列属性…」修改默认值、注释与（MySQL）列顺序，对象树列后显示列注释；执行后刷新对象树并关闭该表的旧数据标签
- 外键管理：表右键「新建外键…」填写名称、本地列、引用表 / 列和 ON DELETE / UPDATE 动作并预览 SQL；外键行右键「编辑外键…」预填原定义，保存时先删旧外键再重建，「删除外键…」二次确认；MySQL 使用 `DROP FOREIGN KEY`，MSSQL 使用 `DROP CONSTRAINT`，SQLite 显示外键，编辑需使用「重建表…」向导
- 表注释：MySQL 使用 `ALTER TABLE ... COMMENT`；MSSQL 通过 `MS_Description` 扩展属性增删改（`sp_addextendedproperty` / `sp_updateextendedproperty` / `sp_dropextendedproperty`）；留空即删除注释；SQLite 不支持
- CHECK 约束：MySQL 读取 `TABLE_CONSTRAINTS` + `CHECK_CONSTRAINTS`，MSSQL 读取 `sys.check_constraints`；表右键「新建 CHECK 约束…」填写名称与表达式并预览 `ALTER TABLE ... ADD CONSTRAINT ... CHECK (...)`；约束行右键「删除 CHECK 约束…」，MySQL 使用 `DROP CHECK`、MSSQL 使用 `DROP CONSTRAINT`；SQLite 编辑 / 删除 CHECK 需使用「重建表…」向导
- 触发器：表节点下按触发器分组显示名称、时机（BEFORE / AFTER / INSTEAD OF）与事件（INSERT / UPDATE / DELETE）；右键「查看定义」用 SQLite `sqlite_schema.sql`、MySQL `SHOW CREATE TRIGGER`、MSSQL `OBJECT_DEFINITION` 打开只读 SQL 窗口；「删除触发器…」二次确认后执行方言化 `DROP TRIGGER`（MySQL 按库、MSSQL 按 schema 限定）；表右键「新建触发器…」选择时机 / 事件并填写触发器体，实时预览 SQLite `BEGIN ... END`、MySQL `FOR EACH ROW`、MSSQL `AS BEGIN ... END` 模板
- 新建视图：连接右键「新建视图…」打开名称 + `SELECT` 定义窗口，实时预览 `CREATE VIEW ... AS ...`；MySQL 库分组右键可在指定库创建；创建后刷新对象树
- 编辑视图定义：视图右键「编辑视图定义…」读取当前 DDL，自动解析出 `SELECT` 体供修改；SQLite 在事务中删除并重建视图，MySQL 使用 `CREATE OR REPLACE VIEW`，MSSQL 切换到目标库后使用 `CREATE OR ALTER VIEW`；保存后刷新对象树
- 新建表：列名 / 类型 / 主键 / 自增 / NOT NULL / 默认值，实时 SQL 预览，创建后自动刷新并打开表数据
  - 方言化 DDL：SQLite `AUTOINCREMENT`、MySQL `AUTO_INCREMENT`、MSSQL `IDENTITY(1,1)`；MySQL / MSSQL 使用库 / schema 限定名
- 删除表 / 视图：对象树右键确认删除，使用方言化、带库 / schema 的 `DROP ... IF EXISTS`，刷新对象树并关闭对应表数据标签
- 数据库导出：连接右键 / 库分组右键「导出数据库 SQL…」先选择导出格式（SQL 脚本 / CSV / JSON / Excel）与内容（仅结构 / 仅数据 / 结构 + 数据）及具体对象（表 / 视图 / 例程 / 触发器），再在后台线程生成文件；非 SQL 格式导出所选表 / 视图的全部数据，单个对象保存为文件、多个对象选择目录逐表写出
  - 逐表流式读取，每 500 行写入一批 INSERT，不会把整库读进内存
  - 状态栏显示当前对象、对象进度和累计行数，可随时取消；先写临时文件，成功后再原子替换，失败 / 取消会删除临时文件
  - SQLite：表、数据、索引、触发器、视图；跳过生成列与 `sqlite_` 内部表
  - MySQL：`SHOW CREATE TABLE / VIEW` 保留原始结构；默认只导出连接的默认库，未设置默认库时导出全部非系统库；库分组右键可导出指定库；跳过生成列，视图 / 函数 / 存储过程 / 触发器 / 事件去掉 `DEFINER`；函数、存储过程、触发器与事件用 `DELIMITER ;;` 包裹
  - MSSQL：导出当前库，保留 IDENTITY 值（`SET IDENTITY_INSERT`）、计算列、索引（含 `INCLUDE` 与筛选条件）、外键、CHECK 约束和同义词（`CREATE SYNONYM`）；视图、函数、存储过程与触发器使用 `OBJECT_DEFINITION`
  - 「查看 SQL」对 MSSQL 表输出建表语句、非主键索引、外键与触发器定义
  - 导出期间状态栏显示进行中，完成后提示路径；失败会删除临时文件
- 对象搜索：跨连接按名称搜索表、视图、存储过程、函数和触发器；可勾选「搜索定义正文」，后台查询 SQLite / MySQL / MSSQL 的定义并显示命中片段；表可直接查询 / 打开表数据 / 查看 SQL，视图、例程和触发器可查看定义（Ctrl+Shift+F）；打开时自动聚焦搜索框，↑ / ↓ 选择、Enter 打开、双击打开
- 多查询标签：每个标签独立物理连接，查询与取消互不阻塞；双击标签可重命名（留空恢复默认），Ctrl+W 关闭当前标签
- SQL 编辑器：egui-pop-editors、SQL 高亮、行号、中文注释、关键字 / 函数 / 表 / 列补全、hover
  - 未限定列按当前语句 FROM / JOIN 的表推荐，支持别名与方括号 / 反引号 / 双引号限定名
  - 解析 CTE（显式列名、`*` / `table.*` 展开、表达式别名）和派生表并补全其输出列；`db.` / `schema.` 列出对应库表；MSSQL 支持 `sys.` 系统视图 / 常用列和 `DBCC` 命令
  - 补全脚本内声明的临时表（`CREATE TABLE #t`、`CREATE TEMP / TEMPORARY TABLE`、`SELECT ... INTO #t`）与 MSSQL 表变量（`DECLARE @t TABLE (...)`）的列，`FROM` 后也会列出临时表 / 表变量
  - 每种方言 14 条内置片段，设置窗口可增删自定义片段并导入 / 导出 JSON；输入短码按 Tab 展开，`{{selection}}` 插入选中文本，多个 `{{cursor}}` 依次 Tab 跳转
  - 补全支持前缀 / 包含 / 驼峰首字母 / 子序列匹配，并按查询历史词频（最近 20 条加权）排序候选；可在设置中维护「补全置顶」列表让常用名称始终排在最前
- 草稿自动保存 / 崩溃恢复：打开的查询标签在编辑停止 500ms 后自动写入 `drafts.json`，重启或异常退出后按原连接、标题与文件路径恢复（表数据页不写入草稿）
- 转到定义：光标放在表、视图、存储过程、函数或列名上按 F12，打开对应 DDL / 例程定义
- SQL 文件：打开 / 保存 / 另存为、最近文件、未保存星号标记（Ctrl+O / Ctrl+S / Ctrl+Shift+S）；把 `.sql` / `.txt` 文件拖进窗口即可打开
- 执行：多语句按 `;` 拆分，遇错停止，F5 执行 / 取消，危险语句确认；可在设置中配置查询超时，到点通过驱动中断并显示「查询超时（已取消）」
  - 执行成功的 `USE <db>` 会同步连接当前库、刷新对象树，并在状态栏提示
  - Ctrl+Enter 执行选区；没有选区时执行光标所在语句
- 格式化：sqlformat，按钮或 Shift+Alt+F
- 执行计划：SQLite `EXPLAIN QUERY PLAN` / MySQL `EXPLAIN FORMAT=JSON` / MSSQL `SET SHOWPLAN_XML ON`，节点图 + 缩放平移，Ctrl+Shift+E；有选区分析选区、无选区分析全文，按语句顺序纵向堆叠计划块（单条失败不影响后续）；MSSQL 一个批处理内多条无分号语句按 Showplan 顶层 `StmtSimple` 拆成独立计划块，`EXEC` 存储过程内部语句仍归属一个计划块
  - 「实际计划」按钮对 MySQL 使用 `EXPLAIN ANALYZE`、对 MSSQL 使用 `SET STATISTICS XML ON`；执行前二次确认，节点显示真实行数 / 时间，SQLite 不提供实际计划
  - 计划窗口支持节点图 / 树 / 原始 / 表格四种视图；MSSQL 单条语句自动补 `SELECT` 等语句根节点（`EXEC` 存储过程仍展开内部语句，不额外包根）；节点图首次打开即自动适配并居中，支持子树折叠；普通滚轮滚动计划块列表，Ctrl + 滚轮缩放节点图；搜索框高亮或过滤命中节点并显示「N 个匹配」；图 / 树节点展示操作、逻辑操作、对象、占比、行数与并行 / 警告标记，点击节点在右侧「节点详情」面板查看完整属性；可复制原始计划、保存原始文件或导出左到右卡片式 SVG；再次生成计划时与上一次计划对比总代价、新增 / 删除节点与代价变化
  - 工具栏下方显示计划摘要（语句类型、总代价、估算行数、警告、执行耗时 / CPU、内存授予 / 峰值、等待、并行计划 / 并行度 / 并行节点、缺失索引与节点数）；节点图按从左到右布局，首次自动适配视图，支持折叠子树，大计划自动折叠深层节点；MSSQL 单条语句生成 `SELECT` 等语句根节点；MSSQL 解析 `Warnings` 并将隐式转换 / 统计信息缺失 / 溢出等映射为中文警告
  - 节点显示绝对代价与代价占比（MSSQL 按运算符自身代价 / 语句总代价，与 SSMS 成本 % 一致；其他方言按子树代价归一化），实际计划附带实际行数（并行线程合计）、耗时、CPU、读取行数 / 逻辑 / 物理读取；解析 DOP、内存授予、编译信息与等待统计，提取谓词 / Seek / 输出列；缺失索引以 `CREATE NONCLUSTERED INDEX` 建议呈现并展示 EQUALITY / INEQUALITY / INCLUDE 列组，不支持的语句在执行前说明原因
  - 计划窗口支持搜索与「代价 ≥」阈值过滤（按节点代价占比，树 / 表格隐藏低代价节点，节点图变暗，选中节点豁免）
- 结果网格：虚拟滚动、客户端排序、框选、Ctrl+C、列宽调整、长文本 hover
  - 顶部「列 x/y」菜单可隐藏 / 恢复列（编辑模式外），刷新后保留；「自适应列宽」、表头右键或双击列头边界按内容自动调宽
  - 列工具条可设置「固定前 N 列」，冻结最左侧 N 个可见列；横向滚动其余列时冻结列保持可见，垂直滚动与右侧同步
  - 多语句结果按语句顺序纵向堆叠，每块独立导出，并支持只导出框选的单元格区域（按可见列，跳过隐藏列）
  - 双击单元格打开完整内容查看器：文本 / JSON 支持换行与复制，BLOB 显示 Hex + ASCII
- 导出：CSV（带 BOM）、JSON、INSERT SQL（按当前数据库方言引用标识符和 BLOB）、XLSX（rust_xlsxwriter）；MySQL 连接菜单可单独导出用户与权限脚本（`CREATE USER` / `GRANT`）
- 表数据页（SQLite / MySQL / MSSQL）：分页（50/200/500）、WHERE 条件、列级筛选、服务端多列排序、内联编辑、新增行、删除选中行；MSSQL 跨库表使用 `[database].[schema].[table]` 三段式名称
  - 列级筛选支持包含 / 等于 / 不等于 / 比较 / NULL，多条件 AND，值走参数绑定；LIKE 使用 `ESCAPE '!'` 转义 `%` / `_` / `!`
  - 列头点击排序；Shift+点击追加多列，列头显示方向与序号；可一键清除排序
  - 标识符按方言引用：SQLite `"x"`、MySQL `` `x` ``、MSSQL `[x]`
  - 编辑与删除使用参数化 SQL；主键列只读
  - 编辑模式支持从 Excel / 表格一次粘贴多行多列（Tab / 换行分隔），从当前单元格向右下填充，自动跳过主键与 BLOB 列
  - 表数据编辑有独立撤销栈：工具栏「撤销 / 重做」或 `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z`；连续输入合并为一步，粘贴整体作为一步
  - 所有修改在单个事务中提交，任一行冲突或失败则整体回滚；可「放弃修改」
  - 乐观锁按「主键 + 被修改列原值」匹配，避免覆盖其他会话的更新；SQLite 用 `IS ?`，MySQL 用 `<=> ?`，MSSQL 用 `col = ? OR (col IS NULL AND ? IS NULL)`
  - SQLite 无主键表自动使用隐藏的 `rowid` / `_rowid_` / `oid` 定位行，同样支持编辑与删除
  - 自增主键在新增时自动省略；MySQL 有默认值的列留空即使用数据库默认值
- 自动更新：设置中填写 JSON 更新清单地址（`version` / `url` / `notes` / `page_url`）并可勾选启动时自动检查；帮助菜单「检查更新…」在后台通过 WinHTTP 获取清单、比较版本、查看说明与发布页，下载新 exe 后可一键安装并重启
- 查询历史：搜索、插入编辑器、双击在新标签打开、右键复制 SQL、清空
- 设置：深色 / 浅色 / 跟随系统、结果行数上限、历史条数、查询超时秒数（0 为不限）、是否显示系统数据库与 MSSQL `sys` 系统对象（MySQL / MSSQL）、补全置顶、更新清单与自动检查、自定义 SQL 片段与 JSON 导入导出
- 主题与中文字体：内嵌 Noto Sans SC 中文子集（常用 GB2312 汉字与界面符号），Windows 中文字体作为扩展字符回退

## 选型（锁定 egui 0.37）

| 用途 | 组件 | 版本 | 许可 |
| --- | --- | --- | --- |
| UI 框架 | egui + eframe | 0.37 | MIT/Apache |
| SQL 编辑器 | egui-pop-editors | 0.24 | MIT/Apache |
| 结果网格 | egui-selectable-table（内置分叉，支持冻结列） | 0.9 | MIT |
| 执行计划图（spike） | egui-snarl | 0.13 | MIT/Apache |
| SQLite | rusqlite (bundled) | 0.44 | MIT |
| MySQL / Percona | mysql | 28 | MIT/Apache |
| MSSQL | tiberius-ng | 0.13 | MIT/Apache |
| 文件对话框 | rfd | 0.18 | MIT/Apache |

0.37 是能同时拿到编辑器、网格、节点图全套的版本。所有 egui 系依赖必须在同一个 0.37 小版本上升级；控件通过适配层隔离，后续可整体升到 0.38。

## 目录

```text
crates/
├─ dbcraft-app/      # 正式应用：连接、对象树、标签、编辑器、结果网格、表数据
├─ dbcraft-core/     # 会话 trait、值模型、SQLite / MySQL / MSSQL 实现
├─ dbcraft-sql/      # 分句、掩码、安全校验、补全内核
├─ dbcraft-storage/  # 便携连接配置、设置与查询历史
├─ dbcraft-export/   # CSV / JSON / INSERT 导出
└─ dbcraft-spike/    # 控件与执行计划的技术验证程序
vendor/
└─ egui-selectable-table/  # 结果表格控件分叉（支持冻结列）
```

## 开发环境（Rust 在 D:\Program Files，全局共享）

本机没有管理员权限，工具链都放在 D 盘，且为所有 Rust 项目共用：

- `D:\Program Files\Rust`：Rust 1.100.1 / Cargo（`bin` 已加入当前用户 `PATH`，`RUSTUP_HOME` 指向 `D:\Program Files\Rust\rustup`，目标为 `x86_64-pc-windows-gnu`）
- `D:\Program Files\Rust\cargo`：全局 `CARGO_HOME`，保存所有项目共用的 crate registry 缓存
- `D:\Program Files\Rust\msys64\ucrt64`：GCC 16.2（MinGW-w64 UCRT，已加入当前用户 `PATH` 作为链接器）
- `D:\Program Files\Rust\env.ps1`：机器级共享环境脚本，其他 Rust 项目可直接 dot-source
- `target`：构建产物（`target`、`artifacts` 均已 gitignore）

在新终端中可以直接运行（`scripts\env.ps1` 会为当前会话补齐同样的环境）：

```powershell
cargo run -p dbcraft-app
cargo test --workspace
```

也可以继续使用脚本：

```powershell
.\scripts\cargo.ps1 test
.\scripts\cargo.ps1 build --release -p dbcraft-app
.\scripts\app.ps1
.\scripts\spike.ps1
```

设置 `DBCRAFT_MSSQL_*` / `DBCRAFT_MYSQL_*` 环境变量后，可运行会真正连接服务器的 ignored 真机测试（会创建并清理临时表 / 例程）：

```powershell
.\scripts\cargo.ps1 test -p dbcraft-app live_ --% -- --ignored --nocapture --test-threads=1
```

Agent 动作测试会临时创建 / 删除 msdb 作业，需额外设置 `DBCRAFT_LIVE_AGENT=1` 才会执行。

`scripts/env.ps1` 会 dot-source 全局 `D:\Program Files\Rust\env.ps1`（设置 `RUSTUP_HOME`、`CARGO_HOME`、`CC`、`PATH`），再设置项目专用的 `CARGO_TARGET_DIR` 与 GNU 目标；其他 Rust 项目可直接 dot-source 全局脚本。直接运行 `cargo` 前需要先 dot-source 项目脚本。

## 便携打包

```powershell
.\scripts\cargo.ps1 build --release -p dbcraft-app
```

产物：`target/x86_64-pc-windows-gnu/release/dbcraft.exe`

也可以使用发布脚本一次完成构建、可选签名与 SHA256 输出：

```powershell
.\scripts\release.ps1
# 使用 PFX 证书签名
$env:DBCRAFT_SIGN_PFX = "C:\certs\dbcraft.pfx"
$env:DBCRAFT_SIGN_PASSWORD = "..."
.\scripts\release.ps1
# 或使用证书存储中的指纹
$env:DBCRAFT_SIGN_THUMBPRINT = "ABCDEF..."
.\scripts\release.ps1
```

`scripts/sign.ps1` 会自动查找 Windows SDK 的 `signtool.exe`，执行 SHA256 签名 + 时间戳并校验签名；如果系统未安装 Windows SDK，则回退到 PowerShell `Set-AuthenticodeSignature`（同样支持 PFX 与证书指纹，并校验签名状态）。未配置证书时输出未签名提示与文件 SHA256。签名与时间戳流程已用临时自签名证书验证，未受信任根证书会被正确拦截；正式发布仍需使用受信任的代码签名证书。

- 约 **19.0 MB** 单文件（含内嵌中文字体子集），无需安装、不写注册表
- 静态 CRT、LTO、strip、`panic=abort`
- exe 图标与窗口图标已嵌入
- 外部依赖只有 Windows 系统 DLL（UCRT、kernel32、user32、opengl32 等）
- 数据目录在 exe 同目录的 `data/`

## 常用快捷键

| 快捷键 | 功能 |
| --- | --- |
| `F5` | 执行 / 取消当前查询 |
| `Ctrl+Enter` | 执行选区；无选区时执行光标所在语句 |
| `Ctrl+O` | 打开 SQL 文件 |
| `Ctrl+S` / `Ctrl+Shift+S` | 保存 / 另存 SQL 文件 |
| `Shift+Alt+F` | 格式化 SQL |
| `Ctrl+Shift+E` | 查看 SQLite / MySQL / MSSQL 执行计划 |
| `Ctrl+Shift+F` | 对象搜索（可搜索定义正文） |
| `Tab` | 编辑器内展开片段短码 / 跳到下一个 `{{cursor}}` |
| `F12` | 转到表 / 视图 / 例程 / 列定义 |
| `Ctrl+Space` | 编辑器手动补全 |
| `Ctrl+C` / `Ctrl+A` | 网格复制 / 全选行 |
| `Ctrl+V` | 表数据编辑模式粘贴多行多列（Excel / TSV） |
| `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` | 表数据编辑撤销 / 重做 |

## 数据目录

默认是 exe 同目录的 `data/`；目录不可写时回退到 `%LOCALAPPDATA%\DBCraft`：

- `connections.json`：连接配置（保存的密码为当前 Windows 用户的 DPAPI 密文）
- `settings.json`：界面与查询设置
- `history.json`：查询历史
- `drafts.json`：自动保存的查询标签草稿
- `demo.db`：首次启动生成的演示数据库

开发时 exe 在 `target/x86_64-pc-windows-gnu/release/`，数据目录就在它旁边。可用 `DBCRAFT_DATA_DIR` 覆盖。

## 调试开关

仅用于开发与自动截图：

- `DBCRAFT_SCREENSHOT=<png>`：在第 40 帧截图
- `DBCRAFT_SMOKE=1`：第 70 帧自动退出
- `DBCRAFT_AUTO_RUN=1`：第 8 帧执行当前标签
- `DBCRAFT_SQL=<sql>`：覆盖新标签的默认 SQL
- `DBCRAFT_OPEN_MYSQL=1`：用 `DBCRAFT_MYSQL_*` 环境变量创建并打开 MySQL 标签
- `DBCRAFT_OPEN_MYSQL_TABLE=<table>`：启动时打开 MySQL 表数据页（需配合 `DBCRAFT_OPEN_MYSQL=1`）
- `DBCRAFT_SHOW_MYSQL_DDL=<table>`：启动时打开 MySQL 表的 `SHOW CREATE` 窗口（需配合 `DBCRAFT_OPEN_MYSQL=1`）
- `DBCRAFT_SHOW_MYSQL_DIALOG=1`：启动时打开 MySQL 连接窗口
- `DBCRAFT_SHOW_MYSQL_INDEX=<table>`：启动时打开 MySQL 表的新建索引窗口（需配合 `DBCRAFT_OPEN_MYSQL=1`）
- `DBCRAFT_SHOW_MYSQL_TRIGGER=<table>|<trigger>`：启动时打开 MySQL 触发器定义窗口（需配合 `DBCRAFT_OPEN_MYSQL=1`）
- `DBCRAFT_SHOW_MYSQL_CHECK=<table>`：启动时打开 MySQL 表的新建 CHECK 约束窗口（需配合 `DBCRAFT_OPEN_MYSQL=1`）
- `DBCRAFT_SHOW_MYSQL_TRIGGER_DIALOG=<table>`：启动时打开 MySQL 表的新建触发器窗口（需配合 `DBCRAFT_OPEN_MYSQL=1`）
- `DBCRAFT_SHOW_MYSQL_CREATE_VIEW=1`：启动时打开 MySQL 的新建视图窗口（需配合 `DBCRAFT_OPEN_MYSQL=1`）
- `DBCRAFT_SHOW_MYSQL_EDIT_VIEW=<view>`：启动时打开 MySQL 视图定义编辑窗口（需配合 `DBCRAFT_OPEN_MYSQL=1`）
- `DBCRAFT_OPEN_MSSQL=1`：用 `DBCRAFT_MSSQL_*` 环境变量创建并打开 MSSQL 标签
- `DBCRAFT_MSSQL_INSTANCE=<name>`：配合 `DBCRAFT_OPEN_MSSQL=1` 使用 SQL Server 命名实例
- `DBCRAFT_OPEN_MSSQL_TABLE=<table>`：启动时打开 MSSQL 表数据页（需配合 `DBCRAFT_OPEN_MSSQL=1`）
- `DBCRAFT_SHOW_MSSQL_DDL=<table>`：启动时打开 MSSQL 表 / 视图 DDL 窗口（需配合 `DBCRAFT_OPEN_MSSQL=1`）
- `DBCRAFT_SHOW_MSSQL_DIALOG=1`：启动时打开 MSSQL 连接窗口
- `DBCRAFT_SHOW_MSSQL_INDEX=<table>`：启动时打开 MSSQL 表的新建索引窗口（需配合 `DBCRAFT_OPEN_MSSQL=1`）
- `DBCRAFT_SHOW_MSSQL_TRIGGER=<table>|<trigger>`：启动时打开 MSSQL 触发器定义窗口（需配合 `DBCRAFT_OPEN_MSSQL=1`）
- `DBCRAFT_SHOW_MSSQL_CHECK=<table>`：启动时打开 MSSQL 表的新建 CHECK 约束窗口（需配合 `DBCRAFT_OPEN_MSSQL=1`）
- `DBCRAFT_SHOW_MSSQL_TRIGGER_DIALOG=<table>`：启动时打开 MSSQL 表的新建触发器窗口（需配合 `DBCRAFT_OPEN_MSSQL=1`）
- `DBCRAFT_SHOW_MSSQL_CREATE_VIEW=1`：启动时打开 MSSQL 的新建视图窗口（需配合 `DBCRAFT_OPEN_MSSQL=1`）
- `DBCRAFT_SHOW_MSSQL_EDIT_VIEW=<view>`：启动时打开 MSSQL 视图定义编辑窗口（需配合 `DBCRAFT_OPEN_MSSQL=1`）
- `DBCRAFT_SHOW_INDEX=<table>`：启动时打开 SQLite 表的新建索引窗口
- `DBCRAFT_SHOW_ADD_COLUMN=<table>` / `DBCRAFT_SHOW_DROP_COLUMN=<table>` / `DBCRAFT_SHOW_RENAME_COLUMN=<table>` / `DBCRAFT_SHOW_MODIFY_COLUMN=<table>`：启动时打开 SQLite 表的添加 / 删除 / 重命名 / 修改列类型窗口
- `DBCRAFT_SHOW_REBUILD=<table>`：启动时打开 SQLite 表的重建表窗口
- `DBCRAFT_SHOW_FOREIGN_KEY=<table>`：启动时打开 SQLite 表的新建外键窗口
- `DBCRAFT_SHOW_TABLE_COMMENT=<table>`：启动时打开 SQLite 表的注释窗口
- `DBCRAFT_SHOW_CHECK=<table>`：启动时打开 SQLite 表的新建 CHECK 约束窗口
- `DBCRAFT_SHOW_TRIGGER_DIALOG=<table>`：启动时打开 SQLite 表的新建触发器窗口
- `DBCRAFT_SHOW_CREATE_VIEW=1`：启动时打开 SQLite 的新建视图窗口
- `DBCRAFT_EXPAND_TABLES=1`：对象树默认展开所有表（用于截图检查列 / 索引 / 外键 / 触发器）
- `DBCRAFT_EXPAND_ROUTINES=1`：对象树默认展开存储过程 / 函数（用于截图检查例程）
- `DBCRAFT_OPEN_SQL=<path>`：启动时打开 SQL 文件
- `DBCRAFT_CURSOR=<line>:<col>`：启动时设置编辑器光标（0 基）
- `DBCRAFT_AUTO_RUN_CURRENT=1`：第 8 帧执行选区 / 光标所在语句
- `DBCRAFT_OPEN_TABLE=<table>`：启动时打开表数据页
- `DBCRAFT_AUTO_EDIT=1`：表数据页自动进入编辑模式
- `DBCRAFT_TABLE_SORT=<col>[,<col>:desc]`：表数据页启动时设置服务端排序
- `DBCRAFT_TABLE_FILTER=<col>:<op>:<value>[,...]`：表数据页启动时设置列筛选
- `DBCRAFT_SHOW_FILTER=1`：启动时打开筛选条件窗口
- `DBCRAFT_SHOW_CREATE_TABLE=1`：启动时打开新建表窗口
- `DBCRAFT_AUTO_CREATE_TABLE=1`：第 20 帧用当前新建表草稿执行创建
- `DBCRAFT_AUTO_CELL=1`：第 20 帧打开第一个结果的首个单元格查看器
- `DBCRAFT_FROZEN_COLUMNS=<n>`：启动时把结果网格的前 n 列设为冻结列（用于截图检查）
- `DBCRAFT_SHOW_SETTINGS=1` / `DBCRAFT_SHOW_HISTORY=1`：启动时打开对应窗口
- `DBCRAFT_SHOW_SEARCH=1`：启动时打开对象搜索窗口
- `DBCRAFT_SEARCH=<text>`：设置对象搜索的初始关键词
- `DBCRAFT_SHOW_SYSTEM=1`：启动时临时开启「显示系统数据库」
- `DBCRAFT_CANCEL_FRAME=<n>`：第 n 帧取消当前查询
- `DBCRAFT_AUTO_EXPORT_SQL=<path>`：第 12 帧把当前连接导出到指定 SQL 文件（用于导出冒烟测试）
- `DBCRAFT_EXPORT_MODE=schema|data|both`：配合自动导出选择仅结构 / 仅数据 / 结构 + 数据（默认 both）
- `DBCRAFT_SHOW_EXPORT=1` / `DBCRAFT_SHOW_MYSQL_EXPORT=1` / `DBCRAFT_SHOW_MSSQL_EXPORT=1`：启动时打开导出内容窗口

## Spike 结果

见 `docs/SPIKE.md`：编辑器、10 万行网格、执行计划节点图均已实际渲染并测量。

## 已知限制 / 下一步

完整、按优先级整理的未完成清单见 [`prd/ROADMAP.md`](prd/ROADMAP.md)。

- MariaDB 暂缓适配；MySQL 已支持多库对象树、表数据编辑、SHOW CREATE 和 EXPLAIN JSON；MSSQL 已支持命名实例、多库对象树、`USE` 同步、表数据编辑、DDL 查看和 Showplan；命名实例仍需在有实例的服务器上做最终验收
- 保存的密码由 Windows DPAPI 按当前用户加密；换 Windows 用户或换机器后无法解密，需要重新输入
- MySQL 已在 8.4.7 真机验证查询、取消、类型映射、多库对象树、表数据编辑、批量回滚、`EXPLAIN FORMAT=JSON`、例程重命名与用户权限导出
- MSSQL 已在 2016 真机验证事务面板（`@@TRANCOUNT`）、`EXEC` 估计 / 实际计划、系统对象开关、列排序规则与扩展属性 DDL、Agent 作业 / 历史读取及临时作业启用 / 禁用；启动按钮因测试服务器 SQLServerAgent 未运行跳过，停止按钮未实测
- 补全已覆盖 FROM / JOIN 列作用域、别名、CTE / 派生表、临时表 / 表变量、跨库命名空间、MSSQL `sys.` / `DBCC`、通配符展开，并支持模糊匹配、历史词频排序与设置中的补全置顶；转到定义已支持表 / 视图 / 例程 / 列名（F12）
- SQL 文件支持打开 / 保存 / 拖入，查询标签具备 500ms 防抖的草稿自动保存与启动恢复；最近文件的跨设备同步不做
- 列隐藏 / 恢复、列固定、自适应列宽、框选区域导出与 SQLite 无主键表 rowid 编辑均已支持
- 执行计划支持 SQLite `EXPLAIN QUERY PLAN` / MySQL `EXPLAIN FORMAT=JSON` / MSSQL Showplan XML，估计计划按选区或全文拆分后逐条生成，结果区按语句纵向堆叠计划块（失败块只显示错误，后续语句继续）；MSSQL 单批无分号多语句按 Showplan 顶层 `StmtSimple` 拆成多个计划块，`EXEC` 存储过程仍合并为一个计划块；MySQL / MSSQL 另有实际计划（`EXPLAIN ANALYZE` / `SET STATISTICS XML ON`），需要二次确认并会真正执行语句，只读连接与 SQLite 禁用实际计划；计划区已有全局图 / 树 / 原始 / 表格视图、搜索与「N 个匹配」反馈、按节点代价占比的阈值过滤、左到右紧凑节点卡片与子树折叠、右侧结构化节点详情、计划摘要与并行徽标、节点警告、缺失索引聚合与列组提示、计划对比与每块 SVG 导出（详见 `prd/EXECUTION_PLAN_UI_ALIGNMENT.md`），估计计划中 MSSQL `EXEC` 存储过程会展开内部各语句的计划（实际计划入口仅允许只读 SELECT）；MySQL `CALL` 仍提示需打开过程定义分析内部 SQL
- 数据库导出支持「仅结构 / 仅数据 / 结构 + 数据」三种模式、按表 / 视图 / 例程 / 触发器勾选、逐表进度与取消；行数据按 500 行一批流式写入，单表内存占用有上限；MySQL 用户与权限可通过连接菜单单独导出
- 数据库导出支持 SQL / 以及表 / 视图数据的 CSV / JSON / Excel 导出（CSV / JSON / Excel 多表时按表逐文件写入所选目录）；结果网格可对每条查询结果单独导出这些格式；MSSQL 导出已包含同义词、包含列索引与筛选索引；MSSQL「查看 SQL」与导出包含列排序规则（`COLLATE`）、索引、外键、触发器以及表 / 列注释扩展属性
- 表结构目前支持新建表、新建视图、编辑视图定义、删除表 / 视图、重命名表、清空表、查看 SQL、新建 / 删除索引、添加 / 删除 / 重命名 / 修改列类型、外键新建 / 删除、CHECK 约束新建 / 删除（MySQL / MSSQL）、表注释（MySQL / MSSQL）、触发器新建 / 查看 / 删除（三种数据库）；SQLite 修改列类型 / 外键 / CHECK 约束编辑通过「重建表…」向导完成
- 对象搜索支持名称与定义正文；定义搜索按连接的后台查询执行，库很大时可能较慢；例程支持查看定义、新建、重命名、删除与生成调用 SQL
- MSSQL 结构修改（加列、索引、外键、CHECK、触发器、重命名 / 清空表）只在当前库可用；跨库浏览、查询、表数据与 DDL 查看不受限；手动事务按钮只跟踪通过按钮开启的事务，编辑器内手写的 `BEGIN / COMMIT` 不会更新面板状态
- MSSQL 刷新对象树会逐个加载所有可访问数据库，库很多或网络较慢时刷新会变慢；开启「显示系统数据库」后还会通过 `sys.all_objects` 加载系统例程，元数据量明显增加
- 中文字体已内嵌 Noto Sans SC 子集（OFL 1.1），非中文系统无需额外字体；子集之外的罕见汉字在无中文字体的系统上可能缺字
- 自动更新需要自行提供更新清单地址；签名流程已提供（`scripts/release.ps1` / `scripts/sign.ps1`），但需要自备代码签名证书才能消除 SmartScreen 未知发布者提示
