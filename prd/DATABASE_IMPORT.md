# 数据库导入（Database Import）PRD

| 项目 | 内容 |
|---|---|
| 文档目的 | 定义 DBCraft「数据库导入 / 导入表」功能的范围、交互、格式兼容性、类型映射、测试用例与验收标准 |
| 状态 | 待实现（TDD：先写测试，再实现，最后用测试验证） |
| 输入来源 | 现有数据库导出（`crates/dbcraft-app/src/db_export.rs`、`crates/dbcraft-export`）与旧版需求沟通 |
| 相关模块 | `crates/dbcraft-import`（新增）、`crates/dbcraft-sql`（分句增强）、`crates/dbcraft-app`（侧栏入口、导入弹窗、后台任务） |

---

## 1. 背景与目标

现有 DBCraft 已支持数据库导出：SQLite / MySQL / MSSQL 的 SQL 脚本（结构 / 数据 / 结构 + 数据），以及表数据 CSV / JSON / Excel（XLSX）。但缺少反向的导入能力。

本轮目标：

1. **与数据库导出格式对齐**：能够导入 DBCraft 自身导出的 SQL 脚本、CSV、JSON、XLSX 文件，形成「导出 → 导入」闭环。
2. **跨数据库导入**：从一个已配置的数据库连接（SQLite / MySQL / MSSQL 任意组合）读取表结构与数据，写入另一个连接的目标数据库。
3. **支持新建表与导入已有表**：
   - 目标表不存在时按来源结构 / 文件推断结构建表并写入数据；
   - 目标表已存在时支持「追加到已有表」按列名映射写入；
   - 新建表遇到同名表时可选择报错 / 跳过 / 覆盖重建。
4. **安全与可观测**：后台线程执行、状态栏进度与取消、导入失败时明确报错（表名 / 行号 / 语句序号），事务范围内失败回滚。
5. **测试驱动**：先写完整测试用例，再实现代码，最后以自动化测试验证；核心逻辑放在纯 Rust crate `dbcraft-import`，不依赖 UI，便于单测。

非目标（本轮不做，写入后续扩展）：

- SQL 脚本跨方言翻译（例如把 MySQL dump 直接改写为 SQLite 语法）。跨库需求由「从数据库导入」完成；SQL 脚本要求与目标连接方言一致。
- 跨库导入视图 / 触发器 / 存储过程 / 外键 / CHECK / 索引的高级重建（本轮跨库导入只迁移表结构中的列、主键、NOT NULL、自增与数据；SQL 脚本导入则可原样执行导出文件里的这些对象）。
- MySQL `用户与权限` 导出的反向导入（权限脚本可由 SQL 脚本导入通道执行，但不单独做专用向导）。
- XLSX 多工作表合并 / 公式计算 / 样式；只读取第一个工作表（导出固定为单表 `result`）。
- 增量同步 / 冲突更新（UPSERT）与二进制字段的跨格式无损还原（CSV / JSON / XLSX 中 BLOB 按文本处理，见第 6 节）。

---

## 2. 菜单入口建议（关于「导入 / 导出」是否合并）

**建议：不合并成一个菜单项或一个对话框；在右键菜单中相邻放置两个独立入口「导入数据…」和「导出数据库…」。**

理由：

1. **风险与心理模型不同**：导出只读、安全；导入会写库、建表、可能 DROP 重建表，是需要更明确确认的危险操作。合并入口会弱化这种区分。
2. **对话框状态差异大**：导出弹窗是「格式 + 模式 + 勾选对象」；导入弹窗需要「来源类型 + 文件选择 / 源连接与源表 + 目标表策略（新建 / 追加 / 同名处理）+ 列映射提示」，合并会变成互相无关的两套表单。
3. **操作频率与路径不同**：导出和导入通常不会在同一个连续动作里发生，合并不会减少点击，只是多一层分类或切换。
4. **现有菜单并不拥挤**：连接 / 数据库右键菜单中已有「新建表…」，再增加一项「导入数据…」并放在「导出数据库…」上方（或旁边）即可，必要时加分隔线。

最终菜单顺序建议：

```text
连接右键：
  ...
  新建表…
  导入数据…
  导出数据库…
  ...
数据库右键（MySQL / MSSQL）：
  ...
  新建表…
  新建视图…
  导入数据…
  导出数据库…
  ...
```

后续若菜单继续膨胀，再考虑折叠成「导入 / 导出 ▸」子菜单；本轮保持两个独立顶层入口。

---

## 3. 入口与界面流程

### 3.1 入口

- 连接右键「导入数据…」：目标为该连接当前库（SQLite 为该文件；MySQL / MSSQL 默认使用连接当前数据库，可在弹窗内切换目标数据库）。
- 数据库右键「导入数据…」：目标默认为点击的数据库。
- 只读连接（`ConnectionProfile.read_only = true`）阻止导入并在状态栏提示，行为与其它写操作一致。
- 导入在后台线程执行，同一时间只允许一个导入任务；运行中显示进度条与「取消导入」，状态栏显示当前表 / 对象与已导入行数。

### 3.2 弹窗结构（标题：导入数据）

1. **目标**
   - 目标连接（由入口决定，只读展示连接名与类型）。
   - SQLite：展示目标文件路径。
   - MySQL / MSSQL：目标数据库下拉选择（默认入口数据库 / 连接当前库，必填）；MSSQL 可选 schema（默认元数据当前 schema，否则 `dbo`）。
2. **来源格式**（单选按钮组，与导出格式对应并多一个跨库来源）：
   - `SQL 脚本`
   - `CSV`
   - `JSON`
   - `Excel`
   - `其他数据库`
3. **来源内容**
   - 文件类（SQL / CSV / JSON / Excel）：
     - 「选择文件…」（按类型过滤扩展名，可多选；每个文件按自身文件名导入，单文件可编辑目标表名）。
     - 文件列表展示；支持移除。
     - CSV：选项「空单元格视为 NULL」（默认勾选）。
     - SQL 脚本：说明脚本方言需与目标连接一致；脚本中的 `USE` / `CREATE DATABASE` 会被忽略，数据写入当前目标库。
   - `其他数据库`：
     - 源连接下拉（已有连接列表）。
     - 源数据库下拉（MySQL / MSSQL；SQLite 无）。
     - 源表复选框列表（可全选 / 清空；来自源连接已加载的元数据，未加载时提示先在对象树展开或刷新）。
4. **导入方式**（文件类与跨库来源可用；SQL 脚本按原脚本执行，不显示）：
   - `新建表`
     - 同名表处理：`报错`（默认）/ `跳过` / `覆盖重建（先 DROP 再 CREATE）`。
   - `追加到已有表（按列名映射）`
     - 文件单表：选择 / 输入目标表名；目标表必须存在。
     - 跨库来源：按同名表追加（每个源表查找目标库 / schema 中同名表）。
5. **说明与错误**
   - 底部说明：导入脚本 / 数据会写入目标连接；SQL 脚本按导出格式执行。
   - 校验错误在弹窗内红字展示，不启动后台任务。
6. **底部按钮**：`取消` / `开始导入`。

### 3.3 交互与刷新

- 校验通过后关闭弹窗、后台执行；弹出状态栏进度；失败 / 取消 / 成功写入状态栏提示。
- 成功后刷新目标连接元数据（`refresh_metadata`）。
- 若源连接与目标连接相同：
  - SQLite 禁止（同一文件同时读写无意义且可能锁库）；
  - MySQL / MSSQL 允许同连接不同数据库；同一数据库禁止（提示选择其它源库或目标库）。
- 后台线程为源、目标各打开独立会话；SQLite 源 / 目标文件分别打开；服务器连接克隆配置并指定各自数据库。

---

## 4. 支持的来源与行为

### 4.1 SQL 脚本（对应导出 SQL 格式）

支持 DBCraft 导出的三种脚本：

| 导出方 | 头部标记 | 脚本特征 |
|---|---|---|
| SQLite | `-- DBCraft database export` | `PRAGMA foreign_keys=OFF; BEGIN TRANSACTION; ... COMMIT; PRAGMA foreign_keys=ON;` |
| MySQL | `-- DBCraft MySQL database export` | `SET NAMES utf8mb4; SET FOREIGN_KEY_CHECKS=0; CREATE DATABASE ...; USE ...;`、`DELIMITER ;;` 例程 / 触发器 |
| MSSQL | `-- DBCraft MSSQL database export` | `USE [db]; GO`、`SET NOCOUNT ON;`、`GO` 分批、`SET IDENTITY_INSERT ... ON/OFF` |

处理规则：

1. **方言检测**：优先识别导出头部注释；无头部时按特征（`PRAGMA foreign_keys` / `DELIMITER` / `SET FOREIGN_KEY_CHECKS` / `GO` / `SET NOCOUNT ON` / `[dbo]` 等）判断；仍无法判断时按目标连接方言分句。检测到的方言与目标连接不一致时直接报错，提示使用「从数据库导入」完成跨库迁移。
2. **分句**：复用 `dbcraft_sql::split_statements`；为 SQLite 补充触发器体 `BEGIN ... END` 内分号保护（`CASE ... END` 嵌套不计为触发器结束）。MySQL `DELIMITER`、MSSQL `GO [count]` 沿用现有分句能力。
3. **预处理**：
   - 去除每条语句前的空白与注释用于分类；纯注释 / 空语句跳过；没有任何可执行语句时报错「脚本为空或没有可执行语句」。
   - MySQL：跳过 `USE ...`、`CREATE DATABASE / SCHEMA ...`、`DROP DATABASE / SCHEMA ...`；把 `INSERT INTO \`db\`.\`table\`` / `REPLACE INTO \`db\`.\`table\`` 的库限定前缀去掉，写入目标库；其余 `SET`、建表、视图、例程、触发器、事件保持。
   - MSSQL：跳过 `USE ...`；其余 `SET NOCOUNT ON`、`SET IDENTITY_INSERT`、`GO` 分批后的语句保持。
   - SQLite：保留 `PRAGMA` / `BEGIN` / `COMMIT` / DDL / DML。
4. **执行与错误**：
   - 逐条执行；目标连接开启会话时已选定目标数据库（如调用方传入目标库，先执行 `USE`）。
   - 出错立即停止，错误信息包含语句序号与该语句摘要；SQLite 若处于脚本事务中则执行 `ROLLBACK` 并恢复 `PRAGMA foreign_keys=ON`。
   - 进度：以可执行语句总数为 total，每执行一条更新当前语句；行数统计 DML 的 `affected_rows`。
   - 取消：每条语句前检查取消标志，取消时报「导入已取消」。
5. **已知限制**：`CREATE TABLE` 已存在时会报错（SQL 脚本不提供同名跳过 / 覆盖改写；需要该行为请用跨库导入或文件导入）。

### 4.2 CSV（对应表数据导出）

- 编码 UTF-8，支持 UTF-8 BOM；行尾兼容 CRLF / LF / CR。
- RFC 4180 风格：逗号分隔；双引号包裹字段；字段内 `""` 表示一个 `"`；引号内可含逗号、换行。
- 第一行非空记录为表头：
  - 去掉 BOM；
  - 列名去首尾空白后不得为空；不得重复（不区分大小写）；报错含列名 / 位置信息；
  - 数据行字段数必须与表头一致，否则报错并带行号；
  - 完全空白的行忽略；引号未闭合、闭合引号后有多余字符、未加引号的字段中出现引号均报错并带行号。
- 字段与 NULL：
  - 未加引号的空字段：`空单元格视为 NULL` 勾选时为 `NULL`，未勾选时为 `Text("")`；
  - 显式引号空字段 `""` 始终为 `Text("")`（即使勾选视为 NULL），用于区分「空字符串」与「NULL」。
- 类型推断（逐列；跳过 NULL / 空字段）：
  - 所有非空值都是规范整数（可选负号、十进制数字、禁止前导 0，除非就是 `0`）且能放入 `i64` → `Integer`；
  - 否则所有非空值都是有限数字字面量（允许小数、指数；禁止前导 0 数字串，如 `001`） → `Real`；
  - 否则 → `Text`；
  - 全 NULL 列 → `Text`；
  - 布尔字符串 `true` / `false` 不特殊推断，保持 `Text`。
  - 前导 0 规则用于保护邮编 / 编号 / 电话等列不被转成数字丢失前导 0。
- 值转换：按推断类型转换 `DbValue`（`Integer` / `Real` / `Text` / `Null`）。

### 4.3 JSON（对应表数据导出）

- 输入为 UTF-8 JSON（可带 BOM），顶层必须是对象数组：
  - 解析失败、顶层不是数组、数组为空、元素不是对象 → 明确报错（含元素序号）。
- 列集合：按字段首次出现顺序取所有对象键的并集；对象中缺失的键按 `NULL` 处理。
- 值映射：
  - `null` → `NULL`；
  - 布尔 → `Boolean`（写入时 `Integer(1/0)`）；
  - 数字：整数且在 `i64` 范围内 → `Integer`（超出范围的整数按 `Real`）；小数 → `Real`；
  - 字符串 → `Text`；
  - 嵌套数组 / 对象 → 序列化为紧凑 JSON 文本（该列按 `Text`）。
- 类型推断（逐列）：
  - 存在文本（含嵌套值）或同时存在布尔与数字 → `Text`（数字 / 布尔按文本形式统一转换）；
  - 仅布尔 → `Boolean`；
  - 存在小数（或超范围整数） → `Real`（整数转 `Real`）；
  - 仅整数 → `Integer`；
  - 全 null → `Text`。
- 与导出格式的关系：导出的 `0x...` BLOB 文本在导入后按普通文本列处理（不在 JSON 中猜测十六进制，避免误伤普通文本）。

### 4.4 XLSX（对应 Excel 表数据导出）

- 使用 `zip` 读取工作簿；解析第一个工作表（导出固定生成 `xl/worksheets/sheet1.xml` 与可选 `xl/sharedStrings.xml`）。
- 支持单元格类型：
  - 共享字符串 `t="s"`（含富文本多个 `<t>` 拼接）；
  - 内联字符串 `t="inlineStr"`；
  - 公式字符串 `t="str"`；
  - 数字（整数 → `Integer`，小数 → `Real`）；
  - 布尔 `t="b"`；
  - 错误值 `t="e"` 按文本处理；
  - 缺失单元格 / 空单元格为 `NULL`。
- 第一个非空行为表头：必须为非空文本列名，列名不区分大小写去重；缺失表头（中间空列）报错；空工作簿报错。
- 列类型推断与转换：
  - 全布尔 → `Boolean`；
  - 全整数（或含整数 / 小数混合）→ `Integer` / `Real`（混合时整数转 `Real`）；
  - 其它混合或文本 → `Text`（按可读文本统一转换）；
  - 空行跳过；末尾缺列按 `NULL` 补齐。
- 非 ZIP / 损坏 / 缺少工作表 XML → 报错「不是有效的 XLSX 文件」。

### 4.5 其他数据库（跨数据库导入）

- 源连接类型：SQLite / MySQL / MSSQL；目标连接类型：SQLite / MySQL / MSSQL；任意组合。
- 源表列表来自源连接已加载的元数据（`Metadata.tables`）；读取源行时按源方言限定名与列名生成 `SELECT`：
  - SQLite：`"table"`；
  - MySQL：`` `db`.`table` ``（有库时）；
  - MSSQL：`[db].[schema].[table]`（按已有部分限定）。
- 只读取 / 迁移表（不迁移视图、例程、触发器、外键、索引、CHECK、默认值、注释、排序规则、计算列表达式）。
- 源表计算列（`ColumnMeta.computed.is_some()`）从建表、SELECT、INSERT 中跳过。
- 流式读取：`Session::for_each_row` 逐行读取源表，逐行参数化写入目标表（`Session::execute_params`），不把整表载入内存。
- 目标表策略：
  - `新建表`：按源列类型映射生成 `CREATE TABLE`，保留列、NOT NULL、主键、自增；同名表按 `OnTableExists`（Fail / Skip / Replace）处理。
  - `追加到已有表`：源表名匹配目标库 / schema 中同名表，列按名称（不区分大小写）映射；规则同 4.6。
- 错误信息包含源表名、源读取或目标写入错误；目标为 MSSQL 且插入自增列时自动执行 `SET IDENTITY_INSERT <table> ON/OFF`。

### 4.6 导入到已有表（追加）规则

适用于文件导入（CSV / JSON / XLSX）append 模式与跨库导入 append 模式：

1. 源列与目标列按列名不区分大小写映射；按目标表实际列名生成 `INSERT`。
2. 源列在目标表中不存在：忽略该源列并记录 warning（在导入结果 / 状态中可提示）。
3. 目标表计算列：跳过，不写入。
4. 目标表中未由源数据提供的列：
   - 可空、有默认值、自增、计算列 → 省略，由数据库填默认 / NULL / 自增 / 计算值；
   - NOT NULL 且无默认值且非自增 → **导入前直接报错**，不写入任何行。
5. 若最终没有任何可映射的可写列 → 报错。
6. 追加写入在一个事务中完成；任意一行失败则整表回滚（SQLite / MySQL / MSSQL DML 事务一致）。行错误信息包含表名与从 1 开始的行号。
7. 目标 MSSQL 表被映射的列含自增列且源数据显式提供该列 → 开启 `SET IDENTITY_INSERT`，结束后无论成功失败都关闭。

### 4.7 新建表时同名表策略

| 策略 | 行为 |
|---|---|
| `报错`（Fail，默认） | 返回错误「目标表已存在：表名」，不修改已有表 |
| `跳过`（Skip） | 不读取 / 不写入该表，结果记录 `skipped = true`，进度计入完成 |
| `覆盖重建`（Replace） | 执行 `DROP TABLE IF EXISTS <限定名>` 后按来源新建并写入；若原表有外键引用等导致 DROP / CREATE 失败则报错（此时旧表可能已删除，UI 说明覆盖重建有风险） |

文件导入 `on_exists` 作用于每个文件对应的目标表；跨库导入作用于每个源表对应的目标表。

---

## 5. 类型映射与 DDL 生成

### 5.1 文件推断类型 → 目标方言类型

| 逻辑类型 | SQLite | MySQL | MSSQL |
|---|---|---|---|
| `Integer` | `INTEGER` | `BIGINT` | `BIGINT` |
| `Real` | `REAL` | `DOUBLE` | `FLOAT` |
| `Text` | `TEXT` | `LONGTEXT` | `NVARCHAR(MAX)` |
| `Boolean` | `INTEGER` | `TINYINT(1)` | `BIT` |

### 5.2 跨库列类型映射（`map_column_type`）

基础规则（源类型去掉参数、大小写归一后匹配）：

| 源基础类型族 | 归一语义 | SQLite | MySQL | MSSQL |
|---|---|---|---|---|
| `BOOL` / `BOOLEAN` / `BIT` | Boolean | `INTEGER` | `TINYINT(1)` | `BIT` |
| `TINYINT` / `SMALLINT` / `MEDIUMINT` / `INT` / `INTEGER` / `BIGINT` / `INT2/4/8` / `SERIAL` / `BIGSERIAL` / `YEAR` | Integer | `INTEGER` | `BIGINT` | `BIGINT`（MySQL 源 `TINYINT(1)` 例外：视为 Boolean，映射为 SQLite `INTEGER` / MSSQL `BIT`，保持布尔往返） |
| `DECIMAL` / `NUMERIC` / `MONEY` / `SMALLMONEY` / `NUMBER` | Decimal | `NUMERIC` | `DECIMAL(p,s)`（源参数合法时保留，否则 `DECIMAL(38,10)`） | 同 MySQL，精度上限 38 |
| `FLOAT` / `REAL` / `DOUBLE` / `DOUBLE PRECISION` / `FLOAT4/8` | Real | `REAL` | `DOUBLE` | `FLOAT` |
| `CHAR` / `NCHAR` / `VARCHAR` / `NVARCHAR` / `CHARACTER VARYING`（保留长度） | Text(len) | `TEXT` | `VARCHAR(n)`（n ≤ 16383，否则 `LONGTEXT`） | `NVARCHAR(n)`（n ≤ 4000，否则 `NVARCHAR(MAX)`） |
| `TEXT` / `TINYTEXT` / `MEDIUMTEXT` / `LONGTEXT` / `NTEXT` / `CLOB` / `NCLOB` / `ENUM` / `SET` | Text | `TEXT` | `LONGTEXT` | `NVARCHAR(MAX)` |
| `JSON` / `JSONB` | Json | `TEXT` | `JSON` | `NVARCHAR(MAX)` |
| `XML` | Xml | `TEXT` | `LONGTEXT` | `XML` |
| `DATE` | Date | `TEXT` | `DATE` | `DATE` |
| `TIME` | Time | `TEXT` | `TIME` | `TIME` |
| `DATETIME` / `DATETIME2` / `SMALLDATETIME` / `TIMESTAMP` / `TIMESTAMP WITH/WITHOUT TIME ZONE` / `DATETIMEOFFSET` | DateTime | `TEXT` | `DATETIME` | `DATETIME2` |
| `UUID` / `UNIQUEIDENTIFIER` / `GUID` | Uuid | `TEXT` | `CHAR(36)` | `UNIQUEIDENTIFIER` |
| `BLOB` / `TINYBLOB` / `MEDIUMBLOB` / `LONGBLOB` / `BINARY` / `VARBINARY` / `IMAGE` / `BYTEA` / `RAW` | Binary | `BLOB` | `LONGBLOB` | `VARBINARY(MAX)` |
| 空类型或未知类型 | 回退 Text | `TEXT` | `LONGTEXT` | `NVARCHAR(MAX)` |

未知类型再按名称包含关系做亲和性兜底（含 `INT` → Integer；含 `CHAR` / `TEXT` / `CLOB` → Text；含 `BLOB` / `BIN` → Binary；含 `REAL` / `FLOA` / `DOUB` → Real；含 `DEC` / `NUM` → Decimal；含 `DATE` / `TIME` → DateTime）。

### 5.3 新建表 DDL

- 标识符转义：SQLite `"a""b"`，MySQL `` `a``b` ``，MSSQL `[a]]b]`。
- 目标限定名：
  - SQLite：`"table"`（忽略 database / schema）；
  - MySQL：有目标库时 `` `db`.`table` ``，否则 `` `table` ``；
  - MSSQL：按 `[db].[schema].[table]` 组合已有部分。
- 列定义：`<标识符> <映射类型>`；非自增列按 `nullable == false` 或属于主键追加 `NOT NULL`。
- 主键：以表级 `PRIMARY KEY (...)` 输出；自增：
  - SQLite：单一主键自增列生成 `INTEGER PRIMARY KEY AUTOINCREMENT`（不再输出单独主键约束和类型映射的前缀）；若自增列不是唯一主键则报错；
  - MySQL：`<类型> NOT NULL AUTO_INCREMENT` + 表级主键；
  - MSSQL：`<类型> IDENTITY(1,1) NOT NULL` + 表级主键；
  - 多个自增列报错。
- 文件推断列建表全部可空（无主键、无 NOT NULL）。
- 计算列不进入 DDL。
- 跨库源列默认值不迁移（方言表达式差异大，按目标可空 / 非空约束处理）。

---

## 6. 数据库写入模型

- 插入使用参数化语句：`INSERT INTO <目标限定名> (<列...>) VALUES (?, ...)`，调用 `Session::execute_params`，不拼接数据值（MSSQL 的 `?` 由现有驱动层转换为 `@P1...`）。
- 每张表的写入包在显式事务中：
  - SQLite：`BEGIN IMMEDIATE` / `COMMIT` / `ROLLBACK`；
  - MySQL：`START TRANSACTION` / `COMMIT` / `ROLLBACK`；
  - MSSQL：`BEGIN TRANSACTION` / `COMMIT TRANSACTION` / `ROLLBACK TRANSACTION`。
- 失败处理：
  - 追加已有表：回滚，目标表保持导入前状态；
  - 新建表 / 覆盖重建：回滚并 best-effort `DROP TABLE` 清理本轮创建的表（覆盖重建无法恢复旧表，文档与 UI 提示）；
  - DDL 创建失败直接报错；跳过策略不算失败。
- 行读取与写入流式配对：源 `for_each_row` 每读到一行立即映射并写入目标，目标写入错误会中止源读取并回滚目标事务。
- 取消检查：每个对象开始前、每行写入前检查取消标志；已取消返回「导入已取消」。

---

## 7. 测试用例（TDD 清单）

> 约定：测试先行。下列 ID 与自动化测试对应；集成测试位于 `crates/dbcraft-import/tests/`，app / sql 层用例位于对应 crate 的测试模块。全部用例不依赖真实 MySQL / MSSQL 服务器（用内存 SQLite、Fake `Session` 记录 SQL / 返回行数据）；真实服务器验证留作后续人工验收（见第 9 节）。

### 7.1 SQL 脚本导入（`tests/sql_script_import.rs` + `dbcraft-sql` + `dbcraft-app`）

| ID | 场景 | 期望 |
|---|---|---|
| SQL-01 | 方言检测：三种导出头部标记 | 分别识别为 SQLite / MySQL / MSSQL |
| SQL-02 | 方言检测：无头部特征（PRAGMA / DELIMITER / GO）与无法判断 | 识别正确或返回 None |
| SQL-03 | SQLite 完整脚本导入（表 / 索引 / 触发器 / 视图 / 中文 / 引号 / BLOB / 计算列） | 目标库对象与数据完整，触发器生效 |
| SQL-04 | 导出 → 导入闭环（app `write_sqlite_database` 输出交给 `import_sql_script`） | 源库与目标库表结构、数据、索引、触发器、视图一致 |
| SQL-05 | SQLite 触发器体内分号、`CASE ... END`（分句增强） | 触发器保持为单条完整语句 |
| SQL-06 | SQLite 脚本执行失败（事务内） | 返回含语句序号的错误，事务回滚，已建表不存在，`foreign_keys` 恢复 ON |
| SQL-07 | 方言不匹配（MySQL 脚本导入 SQLite 目标） | 报错提示方言不一致 |
| SQL-08 | MySQL 脚本预处理：跳过 CREATE DATABASE / USE，移除 INSERT 库限定，DELIMITER 触发器保持完整 | FakeSession 记录的 SQL 序列符合预期 |
| SQL-09 | MSSQL 脚本预处理：跳过 USE，GO 分批，触发器 / 视图定义保持；IDENTITY_INSERT 保留 | FakeSession 记录的 SQL 序列符合预期 |
| SQL-10 | 空脚本 / 仅注释 | 报错「SQL 脚本为空或没有可执行语句」 |
| SQL-11 | 取消：预先取消的 reporter | 报错包含「已取消」，不执行 SQL |
| SQL-12 | 目标数据库参数：MySQL / MSSQL 传入目标库时先切换 USE（或不依赖脚本内 USE） | 执行首条为对应方言 `USE`；SQLite 忽略 |
| SQL-13 | 进度与行数统计 | `done == total == 可执行语句数`，DML `rows` 累加 affected rows |

### 7.2 文件格式解析（`tests/file_formats.rs`）

| ID | 场景 | 期望 |
|---|---|---|
| CSV-01 | BOM、CRLF、引号内逗号 / 引号 / 换行，中文 | 字段与换行正确还原，表头去 BOM |
| CSV-02 | 空单元格 vs 引号空串 `""`（`empty_as_null=true/false`） | 四种组合符合 4.2 规则 |
| CSV-03 | 类型推断：负整数、普通整数、前导 0、混合小数、混合文本、全空 | 推断类型与值正确，`001` 保持 Text |
| CSV-04 | 非法输入：空文件、空表头、重复表头、列数不一致、未闭合引号、闭合引号后多余字符 | 均返回带行号 / 列名的明确错误 |
| CSV-05 | 忽略完全空白行；仅表头无数据 | 空行不生成记录；仅表头返回 0 行且列类型 Text |
| JSON-01 | 对象数组类型保留（int / real / bool / null / string / 嵌套对象数组） | 列取并集、缺键为 NULL、类型与值按 4.3 |
| JSON-02 | 混合类型列：int+real、int+string、bool+number、全 null、超 i64 整数 | 类型与转换符合 4.3 |
| JSON-03 | 非法输入：坏 JSON、顶层非数组、空数组、元素非对象 | 明确错误（含元素序号） |
| XLSX-01 | `dbcraft_export::to_xlsx` 导出 → `parse_xlsx` 导入 | 表头、整数 / 小数 / 中文 / NULL 还原正确（覆盖共享字符串与数字单元格） |
| XLSX-02 | 含布尔单元格、混合整数 / 小数、内联字符串 | 类型推断与值转换正确 |
| XLSX-03 | 非 ZIP 字节 / 损坏压缩包 | 报错「不是有效的 XLSX 文件」 |
| XLSX-04 | 空工作簿 / 中间空表头 / 重复表头 | 明确报错 |

### 7.3 类型映射与 DDL（`tests/table_import.rs`）

| ID | 场景 | 期望 |
|---|---|---|
| MAP-01 | SQLite 常见类型 → MySQL / MSSQL | 按 5.2 矩阵断言 |
| MAP-02 | MySQL 常见类型（含 varchar 长度、decimal 精度、tinyint(1)、json、blob）→ SQLite / MSSQL | 按矩阵断言 |
| MAP-03 | MSSQL 常见类型（nvarchar(n/MAX)、datetime2、bit、uniqueidentifier、varbinary）→ SQLite / MySQL | 按矩阵断言 |
| MAP-04 | 未知 / 空类型、超长 varchar、非法 precision 回退 | 回退值符合 5.2 |
| DDL-01 | 推断类型建表 SQLite / MySQL / MSSQL（含限定名） | 类型、标识符转义、列顺序正确 |
| DDL-02 | 跨库建表：复合主键、NOT NULL、SQLite 自增、MySQL 自增、MSSQL IDENTITY | DDL 符合 5.3 |
| DDL-03 | 特殊字符标识符（`a"b` / ``a`b`` / `a]b`） | 正确转义 |
| DDL-04 | 自增列校验：多自增、SQLite 复合主键自增 | 返回错误 |
| DDL-05 | 计算列被排除在 DDL 之外 | 不包含计算列 |

### 7.4 文件导入到数据库（`tests/table_import.rs`，SQLite 真实执行 + Fake 方言验证）

| ID | 场景 | 期望 |
|---|---|---|
| FILE-01 | CSV 新建表导入 SQLite（含特殊列名 / 空格 / 关键字 / 中文） | 表创建、行数、值与类型 / NULL 正确 |
| FILE-02 | JSON 新建表导入 SQLite | 类型与 NULL / 布尔 / 嵌套文本正确 |
| FILE-03 | XLSX 新建表导入 SQLite（导出闭环） | 数据一致 |
| FILE-04 | `on_exists`：Fail / Skip / Replace | Fail 报错且旧表不变；Skip 跳过且旧表不变；Replace 重建并替换为导入数据 |
| FILE-05 | 追加已有表：乱序 / 大小写不同列名、源多出列忽略 warning、目标多出可空列使用默认值、计算列跳过 | 插入值与 warning 正确，默认值生效 |
| FILE-06 | 追加已有表：目标缺少 NOT NULL 无默认列；无可映射列 | 写入前报错，目标表数据未变化 |
| FILE-07 | 参数化写入：含引号 / 分号 / BLOB / 中文的值 | 值原样落库（不发生 SQL 注入 / 转义错误） |
| FILE-08 | 事务回滚：追加时第 2 行主键冲突；新建表写入中途失败 | 追加表无新增行；新建失败后不残留半成品表 |
| FILE-09 | 取消（预先取消 / 空文件校验） | 报错包含「已取消」，不产生表或行 |
| FILE-10 | 进度 reporter | `done` / `total` / `rows` 与导入结果一致 |
| FILE-11 | 大量行（如 1200 行 CSV） | 全部导入，行数正确 |

### 7.5 跨数据库导入（`tests/database_import.rs`）

| ID | 场景 | 期望 |
|---|---|---|
| DB-01 | SQLite → SQLite 复制多表（主键、NOT NULL、中文、NULL、BLOB、小数） | 表结构、行数、数据一致，`outcome.rows` 正确 |
| DB-02 | 源表计算列跳过（select 与建表 / insert 都不包含） | 目标表无计算列，其余数据正确 |
| DB-03 | 源 MySQL 类型（Fake 源行）→ SQLite 目标（真实执行） | 列类型按映射建表，行数据写入正确 |
| DB-04 | SQLite 源 → Fake MySQL 目标 | CREATE TABLE 含反引号限定名、AUTO_INCREMENT、映射类型；INSERT 参数化；事务 SQL 正确 |
| DB-05 | SQLite 源 → Fake MSSQL 目标（含自增列） | DDL 含 `[...]`、`IDENTITY(1,1)`；执行 `SET IDENTITY_INSERT ... ON/OFF` 且关闭 |
| DB-06 | 新建模式 `on_exists`：Fail / Skip / Replace（多表时 Skip 跳过单表继续其它表） | 行为符合 4.7，outcome 标记 skipped 与行数 |
| DB-07 | 追加已有表模式：同名表列映射、忽略多余列、缺 NOT NULL 报错、目标表不存在报错 | 符合 4.6 / 4.5 |
| DB-08 | 目标写入第 2 行失败 | 目标事务回滚，第 1 行未提交；错误含表名与行号 |
| DB-09 | 源读取失败 / 源表选择为空 | 明确错误；空选择不执行任何写入 |
| DB-10 | 空表复制（0 行）与 1200 行表 | 建表成功，行数分别为 0 / 1200 |
| DB-11 | 取消 | 报错包含「已取消」，无写入或已回滚 |
| DB-12 | 自增 / 主键保留：SQLite 源自增主键复制后继续插入新行自动递增 | 主键值与后续自增正常 |

### 7.6 UI 与入口（`crates/dbcraft-app` 测试）

| ID | 场景 | 期望 |
|---|---|---|
| UI-01 | 只读连接阻止 `ImportDatabase` | `tree_action_write_connection` 返回连接 ID，与其它写操作一致 |
| UI-02 | `TreeAction::ImportDatabase(id, Some(db))` 打开导入弹窗 | `import_dialog` 初始化目标连接 / 数据库，默认来源 SQL 脚本 / 新建表 / 报错 |
| UI-03 | 导入弹窗渲染 | 显示标题「导入数据」、来源格式按钮、目标连接信息、开始导入 / 取消 |
| UI-04 | 校验：未选择文件、跨库未选源连接 / 源表、同 SQLite 源目标、同库同连接、SQL 文件为空 | 弹窗保留错误提示，不启动任务 |
| UI-05 | 应用级 SQLite CSV 导入调度：构造 draft 并执行请求（或启动后台任务后轮询完成） | 目标库出现表和行，元数据刷新，状态栏成功提示 |
| UI-06 | 状态栏进度 / 取消按钮存在（逻辑方法 `poll_import` 取消后状态提示） | 取消后任务清理并提示「已取消导入」 |

### 7.7 编译与回归

- `cargo test -p dbcraft-sql`（含新增分句用例与原有补全 / 语法用例）
- `cargo test -p dbcraft-import`
- `cargo test -p dbcraft-app`（含原有导出一致性 / 弹窗交互测试与新增导入测试）
- `cargo test --workspace`
- `cargo clippy --workspace --all-targets`（无新增 warning）

---

## 8. 实现拆分

1. **新增 `crates/dbcraft-import`**
   - `src/lib.rs`：公共类型（`DatabaseKind`、`LogicalType`、`TableData`、`ColumnSpec`、`ImportTable`、`ImportOptions`、`OnTableExists`、`ImportedTable`、`ImportOutcome`）、类型映射、标识符转义、限定名。
   - `src/reporter.rs`：`ImportReporter` / `ImportProgress`（取消、进度、行数）。
   - `src/csv.rs`、`src/json.rs`、`src/xlsx.rs`：解析与推断。
   - `src/script.rs`：方言检测、SQL 脚本预处理、`import_sql_script`。
   - `src/engine.rs`：文件表导入、跨库表导入、append 列映射、事务、IDENTITY_INSERT、DDL 构建。
2. **`crates/dbcraft-sql`**：`split.rs` 增加 SQLite 触发器体分号保护，并补单测。
3. **`crates/dbcraft-app`**
   - `Cargo.toml` 增加 `dbcraft-import` 依赖。
   - `src/app/import.rs`（新增子模块）：`ImportDraft`、`ImportJob`、`show_import_window`、`poll_import`、校验、后台线程执行、`TableMeta -> ImportTable` 转换、目标已有表查找。
   - `src/app.rs`：模块声明、状态字段、`logic` 调用 `poll_import`、`ui` 调用 `show_import_window`、状态栏导入进度与「取消导入」。
   - `src/app/sidebar.rs`：`TreeAction::ImportDatabase(id, database)`，连接 / 数据库右键新增「导入数据…」，只读写操作拦截。
   - `src/db_export.rs` 测试：导出 → 导入闭环用例。
4. **文档**：本 PRD；同步更新 `docs/PROGRESS.md` 与 `README.md` 的已实现列表。

---

## 9. 验收标准

1. 上述 7.1 ~ 7.6 全部自动化测试通过；`cargo test --workspace` 通过。
2. 能从连接 / 数据库右键打开「导入数据…」，完成：
   - 导入 DBCraft 导出的 SQLite SQL 脚本（结构 + 数据 + 索引 / 触发器 / 视图）；
   - 导入 CSV / JSON / XLSX 文件到新表；
   - 导入 CSV / JSON / XLSX 到已有表（按列名映射，事务回滚）；
   - 从另一个 SQLite / MySQL / MSSQL 连接（任意目标组合）选择表新建或追加导入。
3. 同名表处理（报错 / 跳过 / 覆盖重建）、只读连接拦截、取消、进度、失败回滚与状态栏提示符合本文。
4. 不引入新的外部服务依赖；MySQL / MSSQL 真机人工验收项：
   - MySQL：CSV 新建 / 追加、SQL 脚本恢复、自增列复制；
   - MSSQL：CSV 新建 / 追加、SQL 脚本恢复（GO / IDENTITY_INSERT）、自增列与 `SET IDENTITY_INSERT`。
   （自动化测试以 FakeSession 校验 MySQL / MSSQL SQL 生成与预处理；真机环境按项目惯例记录到 README。）

---

## 10. 后续扩展

- SQL 脚本跨方言翻译（类型 / 语法重写）。
- 跨库迁移索引、外键、视图、触发器、例程、默认值、注释。
- XLSX 多工作表选择、CSV 自定义分隔符 / 编码、JSON Lines（NDJSON）。
- 导入前预览（列映射表、类型推断结果编辑、前 100 行预览）。
- 大表导入的批量 prepared statement 优化与断点续传。
- 导入记录 / 历史与一键重试。
