# DBCraft

![DBCraft 执行计划界面](screenshots/execution-plan.png)

## 功能

- 数据库连接：支持 SQLite（`.db` / `.sqlite` / `.sqlite3`）、MySQL / Percona、MSSQL；支持 MySQL TLS、MSSQL 命名实例、每标签独立连接、参数化查询与取消查询。
- 连接管理：对象树内按名称 / 地址 / 类型 / 分组搜索并按最近使用排序，支持分组折叠、拖拽换组、重命名、复制、测试连接、导入 / 导出连接配置 JSON；密码可选 Windows DPAPI 加密保存，连接可标记只读。
- 对象树：显示数据库、schema、表、视图、列、主键、自增、索引、外键、CHECK 约束、触发器，以及存储过程与函数；记住展开状态与侧栏宽度，表单击预览、视图单击查看定义、双击表名打开表数据。
- 对象操作：新建查询、预览前 100 行、刷新、移除；Drop 表 / 视图带二次确认并自动刷新对象树；支持复制名称与方言化限定名。
- 对象搜索：跨连接按名称搜索表、视图、存储过程、函数和触发器，可勾选「搜索定义正文」并显示命中片段；支持直接查询表、打开表数据、查看 SQL 与定义（`Ctrl+Shift+F`）。
- SQL 编辑器：SQL 高亮、行号、中文注释、关键字 / 函数 / 表 / 列补全与 hover；未限定列按当前 FROM / JOIN 作用域补全，支持别名、CTE、派生表、临时表、MSSQL 表变量、跨库命名空间、`sys.` 对象与 `DBCC`；补全支持前缀 / 包含 / 驼峰 / 子序列匹配、历史词频排序与补全置顶。
- 代码片段：内置每方言 14 条片段，支持自定义片段增删与 JSON 导入导出，短码 `Tab` 展开，`{{selection}}` 插入选区，多 `{{cursor}}` 依次跳转。
- 草稿与文件：查询标签停止编辑 500ms 自动保存草稿，重启 / 崩溃后恢复连接、标题与文件路径；SQL 文件支持打开、保存、另存为、最近文件、未保存标记和拖入打开。
- 执行与事务：SQLite / MySQL 多语句按 `;` 拆分，MSSQL 将选区（无选区时为整个编辑器 SQL）作为一个批次执行，仅 `GO` 分行分隔批次（保留临时表、变量与 `IF ... ELSE` 同一批次）、遇错停止、`F5` 执行 / 取消、`Ctrl+Enter` 执行选区或整段 SQL、危险语句确认、查询超时自动中断；`USE <db>` 同步连接当前库并刷新对象树；MSSQL 支持工具栏开始 / 提交 / 回滚事务。
- 转到定义：光标放在表、视图、存储过程、函数或列名上按 `F12` 打开对应 DDL / 例程定义。
- SQL 格式化：按钮或 `Shift+Alt+F`。
- 执行计划：支持 SQLite `EXPLAIN QUERY PLAN`、MySQL `EXPLAIN FORMAT=JSON`、MSSQL `SET SHOWPLAN_XML ON`；有选区分析选区、无选区分析全文；按语句纵向堆叠计划块，单条失败不影响后续；MSSQL 无分号多语句按 Showplan 顶层 `StmtSimple` 拆成独立计划块，`EXEC` 存储过程内部语句归属一个计划块。
- 实际执行计划：MySQL 使用 `EXPLAIN ANALYZE`、MSSQL 使用 `SET STATISTICS XML ON`，执行前二次确认并展示真实行数、耗时、CPU 与读取统计；仅允许只读 `SELECT`，SQLite 与只读连接不提供实际计划。
- 执行计划视图：图形 / 树 / 原始 / 表格四种视图；MSSQL 单条语句补 `SELECT` 等语句根节点，`EXEC` 存储过程保留内部语句展开；节点图左到右布局，首次打开自动适配并居中，支持子树折叠与大计划深层节点自动折叠，普通滚轮滚动计划块列表、`Ctrl + 滚轮` 缩放节点图、拖拽空白平移、双击适配视图。
- 计划分析：工具栏摘要展示语句类型、总代价、估算行数、警告、执行耗时 / CPU、内存授予 / 峰值、等待、并行计划 / 并行度 / 并行节点、缺失索引与节点数；节点展示操作 / 逻辑操作 / 对象 / 占比 / 行数与并行、警告标记，代价占比按运算符自身代价计算；搜索高亮 / 过滤并显示匹配数，支持「代价 ≥」百分比阈值过滤与右侧节点详情面板；缺失索引聚合展示 `CREATE NONCLUSTERED INDEX` 建议与 EQUALITY / INEQUALITY / INCLUDE 列组；支持计划对比、复制原始计划、保存原始文件与左到右 SVG 导出。
- 结果网格：虚拟滚动、客户端排序、框选、`Ctrl+C`、列宽调整、长文本 hover、列隐藏 / 恢复、自适应列宽、固定前 N 列、多语句结果纵向堆叠并支持按块或框选区域导出；双击单元格打开完整内容查看器（文本 / JSON 换行与复制，BLOB 显示 Hex + ASCII）。
- 导出：结果网格与数据库导出支持 CSV（带 BOM）、JSON、INSERT SQL（按方言引用标识符和 BLOB）、XLSX；MySQL 连接菜单可单独导出用户与权限脚本。
- 表数据页：SQLite / MySQL / MSSQL 支持分页、WHERE 条件、列级筛选（包含 / 等于 / 不等于 / 比较 / NULL，多条件 AND，参数绑定）、服务端多列排序、内联编辑、新增行、删除选中行、撤销 / 重做（`Ctrl+Z` / `Ctrl+Y`）、Excel / 表格多行多列粘贴、从单元格向右下填充；修改在单事务中提交，按主键 + 原值乐观锁匹配，SQLite 无主键表自动使用 rowid 编辑。
- 表结构管理：新建表、新建视图、编辑视图定义、删除表 / 视图、重命名表、清空表、查看 SQL、新建 / 编辑 / 删除索引（含 MSSQL `INCLUDE` 列与筛选条件）、添加 / 删除 / 重命名 / 修改列类型、列属性与注释、新建 / 编辑 / 删除外键（含 ON DELETE / UPDATE）、CHECK 约束、表注释；SQLite 通过「重建表…」向导修改列类型 / 约束。
- 例程管理：MySQL / MSSQL 按库 / schema 显示存储过程与函数，支持查看定义、生成调用 SQL、新建、重命名、删除；MSSQL 支持 `sp_rename` 与 `OBJECT_DEFINITION`。
- 触发器管理：按时机与事件显示触发器，支持查看定义、新建与删除（SQLite / MySQL / MSSQL 方言化 SQL）。
- 数据库导出：支持 SQL 脚本 / CSV / JSON / Excel，可选仅结构 / 仅数据 / 结构 + 数据，勾选表 / 视图 / 例程 / 触发器；逐表流式读取、每 500 行批量写入、后台进度与取消；覆盖索引、外键、CHECK 约束、触发器、注释、同义词（MSSQL）、IDENTITY、计算列与视图 / 例程定义。
- 数据库导入：连接 / 数据库右键「导入数据…」支持 SQL 脚本（与导出格式一致的 SQLite / MySQL / MSSQL 脚本）、CSV / JSON / XLSX 文件（类型推断、BOM / 引号 / 空值区分）以及「其他数据库」跨连接导入（SQLite / MySQL / MSSQL 任意组合）；可新建表（同名报错 / 跳过 / 覆盖重建）或追加到已有表（按列名映射、多余列提示、事务回滚），参数化写入、MSSQL `IDENTITY_INSERT`、后台进度与取消。
- 查询历史：本地 SQLite 持久化（`history.db`，旧版 `history.json` 首次启动自动迁移），FTS5 全文搜索与相关度排序，按时间 / 方言 / 来源 / 连接 / 数据库筛选，插入编辑器、双击在新标签打开、右键复制 SQL、清空。
- 设置：深色 / 浅色 / 跟随系统主题、结果行数上限、历史条数、查询超时、系统数据库与系统对象显示、补全置顶、更新清单、自定义 SQL 片段、自动更新检查。
- 外观与更新：内嵌 Noto Sans SC 中文字体子集；帮助菜单检查更新并下载安装包。

## 编译

环境要求：

- Windows
- Rust 1.95 及以上（`x86_64-pc-windows-gnu` 工具链）
- MinGW-w64 GCC（`gcc` 需要在 `PATH` 中）

调试构建：

```powershell
cargo build -p dbcraft-app --target x86_64-pc-windows-gnu
```

发布构建：

```powershell
cargo build --release -p dbcraft-app --target x86_64-pc-windows-gnu
```

发布产物：`target/x86_64-pc-windows-gnu/release/dbcraft.exe`
